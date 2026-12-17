// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Pure-Rust Adobe Photoshop PSD (v1, 8-bit RGB/RGBA) export and import.
//!
//! Uses folders (`lsct`), Unicode names (`luni`), pixel masks and PackBits
//! channel compression. Private tags retain distinctions such as Add versus
//! Add (Glow) when reopening an export in Ugurugu.

use std::io::{self, Write};

use ugu_core::document::{Document, Group, Layer, LayerId, LayerKind, LayerMask, limits};
use ugu_core::keys::Keys;
use ugu_core::ops::{Affine, Blend, Op, PaintLayer, Rgba8, Sampling};

/// Share the file limit with the desktop reader.
pub const FILE_BYTES: u64 = crate::read::limits::FILE_BYTES;

/// One entry in a bottom-to-top PSD layer stack for export.
pub struct PsdLayer {
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub blend: Blend,
    pub clipped: bool,
    pub kind: PsdLayerKind,
    pub mask: Option<PsdMask>,
}

/// Full-canvas user mask. Alpha is stored before the inversion setting.
pub struct PsdMask {
    pub alpha: Vec<u8>,
    pub enabled: bool,
    pub inverted: bool,
}

pub enum PsdLayerKind {
    /// Straight (unpremultiplied) RGBA bytes for the full canvas (`w * h * 4`).
    Raster(Vec<u8>),
    /// A regular bottom raster for other readers, restored to the document
    /// background on import only when its pixels are unchanged.
    Background(Rgba8),
    /// Opening (top) marker of a folder group (`lsct` type 1).
    GroupStart,
    /// Closing (bottom) bounding divider of a folder group (`lsct` type 3).
    GroupEnd,
}

#[derive(Debug)]
pub enum PsdError {
    Io(io::Error),
    Format(String),
    Import(crate::import::ImportError),
}

impl std::fmt::Display for PsdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => e.fmt(f),
            Self::Format(msg) => f.write_str(msg),
            Self::Import(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for PsdError {}

impl From<io::Error> for PsdError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<crate::import::ImportError> for PsdError {
    fn from(e: crate::import::ImportError) -> Self {
        Self::Import(e)
    }
}

fn blend_to_key(blend: Blend) -> [u8; 4] {
    match blend {
        Blend::Normal => *b"norm",
        Blend::Darken => *b"dark",
        Blend::Multiply => *b"mul ",
        Blend::ColorBurn => *b"idiv",
        Blend::LinearBurn => *b"lbrn",
        Blend::Lighten => *b"lite",
        Blend::Screen => *b"scrn",
        Blend::ColorDodge => *b"div ",
        Blend::Add | Blend::AddGlow => *b"lddg",
        Blend::Overlay => *b"over",
        Blend::SoftLight => *b"sLit",
        Blend::HardLight => *b"hLit",
        Blend::Hue => *b"hue ",
        Blend::Saturation => *b"sat ",
        Blend::Color => *b"colr",
        Blend::Luminosity => *b"lum ",
        Blend::Through => *b"pass",
    }
}

fn key_to_blend(key: [u8; 4], is_group: bool) -> Blend {
    match &key {
        b"norm" => Blend::Normal,
        b"dark" => Blend::Darken,
        b"mul " => Blend::Multiply,
        b"idiv" => Blend::ColorBurn,
        b"lbrn" => Blend::LinearBurn,
        b"lite" => Blend::Lighten,
        b"scrn" => Blend::Screen,
        b"div " => Blend::ColorDodge,
        b"lddg" => Blend::AddGlow,
        b"over" => Blend::Overlay,
        b"sLit" => Blend::SoftLight,
        b"hLit" => Blend::HardLight,
        b"hue " => Blend::Hue,
        b"sat " => Blend::Saturation,
        b"colr" => Blend::Color,
        b"lum " => Blend::Luminosity,
        b"pass" if is_group => Blend::Through,
        _ => Blend::Normal,
    }
}

/// Encodes one scanline with Adobe PackBits RLE.
fn packbits_encode(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    let n = row.len();
    while i < n {
        // Check for a run of >= 3 identical bytes.
        let mut run = 1;
        while i + run < n && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((257 - run) as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        // Literal span up to 128 bytes, stopping before a run of >= 3.
        let start = i;
        let mut lit = 0;
        while i < n && lit < 128 {
            if i + 2 < n && row[i] == row[i + 1] && row[i] == row[i + 2] && lit > 0 {
                break;
            }
            i += 1;
            lit += 1;
        }
        out.push((lit - 1) as u8);
        out.extend_from_slice(&row[start..start + lit]);
    }
}

fn packbits_decode(src: &[u8], expected: usize) -> Result<Vec<u8>, PsdError> {
    let mut out = Vec::with_capacity(expected);
    let mut i = 0;
    while i < src.len() {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = (header as usize) + 1;
            if i + count > src.len() {
                return Err(PsdError::Format("truncated PackBits literal".into()));
            }
            if count > expected - out.len() {
                return Err(PsdError::Format(
                    "PackBits literal exceeds row width".into(),
                ));
            }
            out.extend_from_slice(&src[i..i + count]);
            i += count;
        } else if header != -128 {
            let count = (1 - i32::from(header)) as usize;
            if i >= src.len() {
                return Err(PsdError::Format("truncated PackBits repeat".into()));
            }
            let byte = src[i];
            i += 1;
            if count > expected - out.len() {
                return Err(PsdError::Format("PackBits repeat exceeds row width".into()));
            }
            out.resize(out.len() + count, byte);
        }
    }
    if out.len() < expected {
        return Err(PsdError::Format("incomplete PackBits row".into()));
    }
    Ok(out)
}

// The canvas edge limit keeps even a literal-only PackBits row below u16::MAX.
fn encode_rle(width: usize, rows: usize, mut fill: impl FnMut(usize, &mut [u8])) -> Vec<u8> {
    let mut out = vec![0; 2 + 2 * rows];
    out[..2].copy_from_slice(&1u16.to_be_bytes());
    let mut row = vec![0; width];
    for i in 0..rows {
        fill(i, &mut row);
        let start = out.len();
        packbits_encode(&row, &mut out);
        let len = u16::try_from(out.len() - start).expect("bounded canvas width");
        out[2 + 2 * i..4 + 2 * i].copy_from_slice(&len.to_be_bytes());
    }
    out
}

fn rgba_channels(width: usize, height: usize, rgba: &[u8], channels: &[usize]) -> Vec<u8> {
    let pixels = rgba.as_chunks::<4>().0;
    encode_rle(width, channels.len() * height, |i, row| {
        let channel = channels[i / height];
        let start = (i % height) * width;
        for (value, pixel) in row.iter_mut().zip(&pixels[start..]) {
            *value = pixel[channel];
        }
    })
}

fn encode_pascal_name(name: &str) -> Vec<u8> {
    let ascii: Vec<u8> = name
        .chars()
        .take(255)
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .collect();
    let mut buf = Vec::with_capacity(ascii.len() + 4);
    buf.push(ascii.len() as u8);
    buf.extend_from_slice(&ascii);
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
    buf
}

fn encode_luni_block(name: &str) -> Vec<u8> {
    let utf16: Vec<u16> = name.encode_utf16().collect();
    let mut payload = Vec::with_capacity(4 + utf16.len() * 2 + 2);
    payload.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
    for unit in utf16 {
        payload.extend_from_slice(&unit.to_be_bytes());
    }
    if payload.len() % 4 != 0 {
        payload.resize((payload.len() + 3) & !3, 0);
    }
    let mut block = Vec::with_capacity(12 + payload.len());
    block.extend_from_slice(b"8BIMluni");
    block.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    block.extend_from_slice(&payload);
    block
}

fn encode_lsct_block(section_type: u32, blend: Option<Blend>) -> Vec<u8> {
    let mut payload = Vec::with_capacity(12);
    payload.extend_from_slice(&section_type.to_be_bytes());
    if let Some(blend) = blend {
        payload.extend_from_slice(b"8BIM");
        payload.extend_from_slice(&blend_to_key(blend));
    }
    let mut block = Vec::with_capacity(12 + payload.len());
    block.extend_from_slice(b"8BIMlsct");
    block.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    block.extend_from_slice(&payload);
    block
}

/// Encodes a multi-layer PSD file (v1, 8-bit RGBA).
/// `composite_rgba` must hold straight RGBA bytes of size `w * h * 4`.
/// `layers` are ordered bottom-to-top (matching `Document::layers`).
pub fn encode_psd(
    canvas: [u32; 2],
    composite_rgba: &[u8],
    layers: &[PsdLayer],
    out: &mut impl Write,
) -> io::Result<()> {
    let mut encoded = PsdLayers::new(canvas)?;
    for layer in layers {
        encoded.push(layer)?;
    }
    encoded.write(composite_rgba, out)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, reason)
}

// The reader turns each nonempty raster or nonconstant mask into a PNG.
// Retain indices into the already compressed channels, not a second PSD.
struct ReopenAsset {
    size: [u32; 2],
    first: usize,
    mask_inverted: Option<bool>,
}

impl ReopenAsset {
    fn pixels(&self) -> u64 {
        u64::from(self.size[0]) * u64::from(self.size[1])
    }

    // Allow 50% over the filtered RGBA scanlines for DEFLATE block overhead
    // and 1 KiB for the PNG and zlib headers (import::from_rgba writes no
    // metadata). The pinned encoder stores incompressible blocks verbatim.
    fn png_bound(&self) -> u64 {
        6 * self.pixels() + 2 * u64::from(self.size[1]) + 1024
    }

    fn measure(
        &self,
        channels: &[Vec<u8>],
    ) -> Result<Option<(ugu_core::ops::AssetId, u64)>, PsdError> {
        let [w, h] = self.size.map(|n| n as usize);
        let plane = |i: usize| decode_channel_data(&channels[self.first + i], w, h);
        let rgba = if let Some(inverted) = self.mask_inverted {
            let alpha = plane(0usize)?;
            if alpha.iter().all(|&a| a == 0) || alpha.iter().all(|&a| a == 255) {
                return Ok(None);
            }
            alpha
                .into_iter()
                .flat_map(|a| [255, 255, 255, if inverted { 255 - a } else { a }])
                .collect()
        } else {
            let mut pixels = vec![[0; 4]; w * h];
            for (index, channel) in [3, 0, 1, 2].into_iter().enumerate() {
                for (p, v) in pixels.iter_mut().zip(plane(index)?) {
                    p[channel] = v;
                }
            }
            pixels.into_flattened()
        };
        let (id, asset) = crate::import::from_rgba(self.size, rgba, self.size)?;
        Ok(Some((id, asset.png.len() as u64)))
    }
}

/// Compressed, bottom-to-top layers. PSD places all records before the channel
/// data, so retain only the encoded bytes between successive layer renders.
pub struct PsdLayers {
    canvas: [u32; 2],
    count: i16,
    records: Vec<u8>,
    channels: Vec<Vec<u8>>,
    info_bytes: u32,
    assets: Vec<ReopenAsset>,
    layer_count: usize,
    depth: usize,
}

// The two enclosing u32 lengths include alignment to an even byte. The outer
// section also holds the inner length and an empty global mask length.
fn section_lengths(bytes: u64) -> io::Result<(u32, u32)> {
    let inner = u32::try_from(bytes)
        .ok()
        .and_then(|length| length.checked_add(length % 2))
        .filter(|&length| length <= u32::MAX - 8)
        .ok_or_else(|| invalid("layers exceed the PSD section size limit"))?;
    Ok((inner, inner + 8))
}

fn check_file_size(section: u32, composite: usize) -> io::Result<()> {
    // Header, two empty sections and the outer layer section length.
    if 38 + u64::from(section) + composite as u64 > FILE_BYTES {
        return Err(invalid("PSD exceeds the file size limit for reopening"));
    }
    Ok(())
}

impl PsdLayers {
    pub fn new(canvas: [u32; 2]) -> io::Result<Self> {
        if !canvas.iter().all(|edge| limits::CANVAS_EDGE.contains(edge)) {
            return Err(invalid("invalid PSD canvas dimensions"));
        }
        Ok(Self {
            canvas,
            count: 0,
            records: Vec::new(),
            channels: Vec::new(),
            assets: Vec::new(),
            layer_count: 0,
            depth: 0,
            info_bytes: 2, // Layer count.
        })
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Compress one layer so the caller can immediately release its pixels.
    pub fn push(&mut self, layer: &PsdLayer) -> io::Result<()> {
        let count = self
            .count
            .checked_add(1)
            .ok_or_else(|| invalid("too many PSD layers"))?;
        let [w, h] = self.canvas;
        let [wu, hu] = self.canvas.map(|edge| edge as usize);
        if layer
            .mask
            .as_ref()
            .is_some_and(|m| m.alpha.len() != wu * hu)
        {
            return Err(invalid("invalid PSD mask dimensions"));
        }
        let (rect, mut blobs): (_, Vec<Vec<u8>>) = match &layer.kind {
            PsdLayerKind::Background(Rgba8([r, g, b, a])) => {
                let encoded = [a, r, g, b].map(|v| encode_rle(wu, hu, |_, row| row.fill(*v)));
                ([0, 0, h, w], encoded.into())
            }
            PsdLayerKind::Raster(rgba) => {
                if rgba.len() != wu * hu * 4 {
                    return Err(invalid("invalid PSD raster dimensions"));
                }
                // Only allocate a placed asset for the painted rectangle on
                // reimport. Masks retain independent full-canvas coordinates.
                let pixels = rgba.as_chunks::<4>().0;
                let (mut left, mut top, mut right, mut bottom) = (wu, hu, 0, 0);
                for (y, row) in pixels.chunks_exact(wu).enumerate() {
                    if let Some(x) = row.iter().position(|p| p[3] != 0) {
                        left = left.min(x);
                        top = top.min(y);
                        right = right.max(row.iter().rposition(|p| p[3] != 0).unwrap() + 1);
                        bottom = y + 1;
                    }
                }
                if bottom == 0 {
                    ([0; 4], vec![vec![0; 2]; 4])
                } else {
                    let encoded = [3, 0, 1, 2].map(|c| {
                        encode_rle(right - left, bottom - top, |y, row| {
                            let start = (top + y) * wu + left;
                            for (v, p) in row.iter_mut().zip(&pixels[start..]) {
                                *v = p[c];
                            }
                        })
                    });
                    ([top, left, bottom, right].map(|v| v as u32), encoded.into())
                }
            }
            PsdLayerKind::GroupStart | PsdLayerKind::GroupEnd => ([0; 4], vec![vec![0; 2]; 4]),
        };
        if let Some(mask) = &layer.mask {
            // The standard mask stores effective alpha. Its inversion flag is obsolete.
            blobs.push(encode_rle(wu, hu, |y, row| {
                row.copy_from_slice(&mask.alpha[y * wu..(y + 1) * wu]);
                if mask.inverted {
                    for value in row {
                        *value = 255 - *value;
                    }
                }
            }));
        }
        let mut record = Vec::new();
        for edge in rect {
            record.extend_from_slice(&edge.to_be_bytes());
        }
        record.extend_from_slice(&(blobs.len() as u16).to_be_bytes());
        for (ch_id, blob) in [-1i16, 0, 1, 2, -2].into_iter().zip(&blobs) {
            record.extend_from_slice(&ch_id.to_be_bytes());
            record.extend_from_slice(&(blob.len() as u32).to_be_bytes());
        }
        record.extend_from_slice(b"8BIM");
        let rec_blend = match layer.kind {
            PsdLayerKind::GroupStart => Blend::Normal,
            _ => layer.blend,
        };
        record.extend_from_slice(&blend_to_key(rec_blend));
        record.push(layer.opacity);
        record.push(u8::from(layer.clipped));
        let mut flags = 0u8;
        if !layer.visible {
            flags |= 0x02;
        }
        record.push(flags);
        record.push(0); // Filler

        let mut extra = Vec::new();
        if let Some(mask) = &layer.mask {
            extra.extend_from_slice(&20u32.to_be_bytes());
            for edge in [0, 0, h, w] {
                extra.extend_from_slice(&edge.to_be_bytes());
            }
            extra.extend_from_slice(&[0, if mask.enabled { 0 } else { 2 }, 0, 0]);
        } else {
            extra.extend_from_slice(&0u32.to_be_bytes());
        }
        extra.extend_from_slice(&0u32.to_be_bytes()); // Blending ranges (0)
        extra.extend_from_slice(&encode_pascal_name(&layer.name));
        extra.extend_from_slice(&encode_luni_block(&layer.name));
        match layer.kind {
            PsdLayerKind::GroupStart => {
                extra.extend_from_slice(&encode_lsct_block(1, Some(layer.blend)));
            }
            PsdLayerKind::GroupEnd => {
                extra.extend_from_slice(&encode_lsct_block(3, None));
            }
            PsdLayerKind::Raster(_) | PsdLayerKind::Background(_) => {}
        }
        // Standard PSD readers see Linear Dodge and effective mask alpha.
        // Tagged data preserves the distinctions needed by Ugurugu.
        let mut tag = |key: &[u8; 4], value: &[u8; 4]| {
            extra.extend_from_slice(b"8BIM");
            extra.extend_from_slice(key);
            extra.extend_from_slice(&4u32.to_be_bytes());
            extra.extend_from_slice(value);
        };
        if layer.blend == Blend::Add {
            tag(b"ugAd", b"add ");
        }
        if layer.mask.as_ref().is_some_and(|m| m.inverted) {
            tag(b"ugIv", b"inv ");
        }
        if let PsdLayerKind::Background(color) = layer.kind {
            tag(b"ugBg", &color.0);
        }
        record.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        record.extend_from_slice(&extra);
        let bytes = u64::from(self.info_bytes)
            + record.len() as u64
            + blobs.iter().map(|blob| blob.len() as u64).sum::<u64>();
        let (_, section) = section_lengths(bytes)?;
        check_file_size(section, 0)?;
        // The reader restores a plain bottom background without an asset.
        let background = self.count == 0
            && matches!(layer.kind, PsdLayerKind::Background(_))
            && layer.visible
            && layer.opacity == 255
            && !layer.clipped
            && layer.mask.is_none()
            && layer.blend == Blend::Normal;
        match layer.kind {
            PsdLayerKind::GroupEnd => {
                if self.depth >= limits::LAYER_DEPTH {
                    return Err(invalid("PSD folders nested too deeply"));
                }
                self.depth += 1;
            }
            PsdLayerKind::GroupStart => {
                self.depth = self
                    .depth
                    .checked_sub(1)
                    .ok_or_else(|| invalid("missing PSD folder divider"))?;
                self.layer_count += 1;
            }
            _ if !background => {
                self.layer_count += 1;
                if rect[2] > rect[0] && rect[3] > rect[1] {
                    self.assets.push(ReopenAsset {
                        size: [rect[3] - rect[1], rect[2] - rect[0]],
                        first: self.channels.len(),
                        mask_inverted: None,
                    });
                }
            }
            _ => {}
        }
        if let Some(mask) = &layer.mask
            && !matches!(layer.kind, PsdLayerKind::GroupEnd)
        {
            self.assets.push(ReopenAsset {
                size: self.canvas,
                first: self.channels.len() + 4,
                mask_inverted: Some(mask.inverted),
            });
        }
        self.info_bytes = bytes as u32;
        self.count = count;
        self.records.extend_from_slice(&record);
        self.channels.extend(blobs);
        Ok(())
    }

    // Prove the stack fits before emitting any bytes. Only if upper bounds
    // exceed a limit, measure one asset at a time, deduplicating as on import.
    fn check_reopen(&self, byte_limit: u64, pixel_limit: u64) -> io::Result<()> {
        if self.layer_count > limits::LAYERS || self.depth != 0 {
            return Err(invalid("invalid PSD layer count or folder nesting"));
        }
        let mut bytes: u64 = self.assets.iter().map(ReopenAsset::png_bound).sum();
        let mut pixels: u64 = self.assets.iter().map(ReopenAsset::pixels).sum();
        let mut ids = std::collections::HashSet::new();
        for asset in &self.assets {
            if bytes <= byte_limit && pixels <= pixel_limit {
                return Ok(());
            }
            bytes -= asset.png_bound();
            pixels -= asset.pixels();
            if let Some((id, len)) = asset
                .measure(&self.channels)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e.to_string()))?
                && ids.insert(id)
            {
                bytes += len;
                pixels += asset.pixels();
            }
        }
        if bytes > byte_limit || pixels > pixel_limit {
            return Err(invalid("PSD images exceed document limits"));
        }
        Ok(())
    }

    /// Write the file and propagate any final buffered error to the caller.
    pub fn write(self, composite_rgba: &[u8], out: &mut impl Write) -> io::Result<()> {
        let [wu, hu] = self.canvas.map(|edge| edge as usize);
        if composite_rgba.len() != wu * hu * 4 {
            return Err(invalid("invalid PSD composite dimensions"));
        }
        let (info_len, section_len) = section_lengths(u64::from(self.info_bytes))?;
        let composite = rgba_channels(wu, hu, composite_rgba, &[0, 1, 2, 3]);
        check_file_size(section_len, composite.len())?;
        self.check_reopen(
            ugu_core::store::limits::BYTES,
            ugu_core::store::limits::IMAGE_PIXELS,
        )?;
        self.emit(&composite, info_len, section_len, out)
    }

    fn emit(
        self,
        composite: &[u8],
        info_len: u32,
        section_len: u32,
        out: &mut impl Write,
    ) -> io::Result<()> {
        let [w, h] = self.canvas;
        // 1. File Header (26 bytes).
        out.write_all(b"8BPS")?;
        out.write_all(&1u16.to_be_bytes())?; // Version 1
        out.write_all(&[0u8; 6])?; // Reserved
        out.write_all(&4u16.to_be_bytes())?; // 4 channels (R, G, B, A)
        out.write_all(&h.to_be_bytes())?;
        out.write_all(&w.to_be_bytes())?;
        out.write_all(&8u16.to_be_bytes())?; // 8 bits per channel
        out.write_all(&3u16.to_be_bytes())?; // RGB Color mode

        // 2. Color Mode Data (empty).
        out.write_all(&0u32.to_be_bytes())?;

        // 3. Image Resources (empty).
        out.write_all(&0u32.to_be_bytes())?;

        out.write_all(&section_len.to_be_bytes())?;
        out.write_all(&info_len.to_be_bytes())?;
        // Negative count identifies the fourth merged channel as transparency.
        out.write_all(&(-self.count).to_be_bytes())?;
        out.write_all(&self.records)?;
        for blob in self.channels {
            out.write_all(&blob)?;
        }
        if info_len != self.info_bytes {
            out.write_all(&[0])?;
        }
        out.write_all(&0u32.to_be_bytes())?; // Global mask.
        out.write_all(composite)?;
        out.flush()
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], PsdError> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| PsdError::Format("offset overflow".into()))?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| PsdError::Format("unexpected end of PSD file".into()))?;
        self.pos = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, PsdError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PsdError> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn i16(&mut self) -> Result<i16, PsdError> {
        Ok(i16::from_be_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, PsdError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn i32(&mut self) -> Result<i32, PsdError> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
}

/// Maximum pixel count per decoded PSD channel plane (64M pixels = 64 MiB),
/// preventing single-layer memory exhaustion while allowing overhanging layers
/// that are clipped to the canvas when they exceed `limits::ASSET_PIXELS`.
const MAX_CHANNEL_PIXELS: u64 = 64 * 1024 * 1024;

/// A layer and its user mask can have different origins and extents.
fn dimensions([top, left, bottom, right]: [i32; 4]) -> Result<[usize; 2], PsdError> {
    let width = right.checked_sub(left);
    let height = bottom.checked_sub(top);
    let edge = |n: Option<i32>| {
        n.and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v <= crate::import::EDGE)
            .map(|v| v as usize)
            .ok_or_else(|| PsdError::Format("invalid PSD channel bounds".into()))
    };
    let [w, h] = [edge(width)?, edge(height)?];
    if (w as u64).saturating_mul(h as u64) > MAX_CHANNEL_PIXELS {
        return Err(PsdError::Format("PSD layer exceeds decoding limits".into()));
    }
    Ok([w, h])
}

struct MaskRecord {
    rect: [i32; 4],
    outside: u8,
    flags: u8,
}

impl MaskRecord {
    fn read(bytes: &[u8]) -> Result<Option<Self>, PsdError> {
        if bytes.is_empty() {
            return Ok(None);
        }
        let mut c = Cursor::new(bytes);
        Ok(Some(Self {
            rect: [c.i32()?, c.i32()?, c.i32()?, c.i32()?],
            outside: c.u8()?,
            flags: c.u8()?,
        }))
    }

    fn decode(
        &self,
        blob: &[u8],
        document: &mut Document,
        restore_inversion: bool,
    ) -> Result<LayerMask, PsdError> {
        let [width, height] = dimensions(self.rect)?;
        let plane = decode_channel_data(blob, width, height)?;
        let [top, left, _, _] = self.rect.map(i64::from);
        let [w, h] = document.canvas.map(|v| v as usize);
        let mut alpha = vec![self.outside; w * h];
        let x0 = left.clamp(0, w as i64) as usize;
        let x1 = (left + width as i64).clamp(0, w as i64) as usize;
        if x0 < x1 {
            for (y, row) in alpha.chunks_exact_mut(w).enumerate() {
                let sy = (y as i64) - top;
                if (0..height as i64).contains(&sy) {
                    let from = sy as usize * width + (x0 as i64 - left) as usize;
                    row[x0..x1].copy_from_slice(&plane[from..from + x1 - x0]);
                }
            }
        }
        let mut mask = LayerMask::hide_all(document.canvas);
        mask.enabled = self.flags & 2 == 0;
        mask.inverted = restore_inversion != (self.flags & 4 != 0);
        if restore_inversion {
            for v in &mut alpha {
                *v = 255 - *v;
            }
        }
        if alpha.iter().all(|a| *a == 255) {
            mask.reveal_all = true;
        } else if alpha.iter().any(|a| *a != 0) {
            let rgba = alpha.into_iter().flat_map(|a| [255, 255, 255, a]).collect();
            mask.ops
                .push(place(document, document.canvas, rgba, [0, 0])?);
        }
        Ok(mask)
    }
}

fn place(
    document: &mut Document,
    size: [u32; 2],
    rgba: Vec<u8>,
    at: [i32; 2],
) -> Result<Op, PsdError> {
    let (asset, image) = crate::import::from_rgba(size, rgba, size)?;
    document.store.assets.entry(asset).or_insert(image);
    Ok(Op::PlaceImage {
        asset,
        transform: Affine::translation(f64::from(at[0]), f64::from(at[1])),
        sampling: Sampling::Nearest,
    })
}

struct ParsedRecord {
    rect: [i32; 4], // top, left, bottom, right
    channels: Vec<(i16, usize)>,
    blend_key: [u8; 4],
    opacity: u8,
    clipped: bool,
    visible: bool,
    name: String,
    section: Option<(u32, Option<[u8; 4]>)>,
    mask: Option<MaskRecord>,
    restore_inversion: bool,
    add: bool,
    background: Option<Rgba8>,
}

impl ParsedRecord {
    fn blend(&self, group: bool) -> Blend {
        let key = self
            .section
            .and_then(|(_, key)| key)
            .unwrap_or(self.blend_key);
        if self.add && key == *b"lddg" {
            Blend::Add
        } else {
            key_to_blend(key, group)
        }
    }
}

fn decode_channel_data(bytes: &[u8], width: usize, height: usize) -> Result<Vec<u8>, PsdError> {
    if width == 0 || height == 0 {
        return Ok(Vec::new());
    }
    let mut cur = Cursor::new(bytes);
    let compression = cur.u16()?;
    let expected = width * height;
    match compression {
        0 => {
            let raw = cur.take(expected)?;
            Ok(raw.to_vec())
        }
        1 => {
            let mut lengths = Vec::with_capacity(height);
            for _ in 0..height {
                lengths.push(usize::from(cur.u16()?));
            }
            let mut plane = Vec::with_capacity(expected);
            for len in lengths {
                let row = cur.take(len)?;
                plane.extend_from_slice(&packbits_decode(row, width)?);
            }
            Ok(plane)
        }
        other => Err(PsdError::Format(format!(
            "unsupported PSD channel compression {other}"
        ))),
    }
}

// Records precede all the channel data. Turn each layer into a document
// asset as soon as its channels are decoded, then reuse the working space.
fn read_layers(
    document: &mut Document,
    records: Vec<ParsedRecord>,
    data: &mut Cursor<'_>,
) -> Result<(), PsdError> {
    let [width, height] = document.canvas;
    let mut stack: Vec<Vec<Layer>> = vec![Vec::new()];
    let mut next_id = 1u32;
    for (index, rec) in records.into_iter().enumerate() {
        let section = rec.section.map(|(kind, _)| kind);
        let folder = matches!(section, Some(1 | 2));
        let [lw, lh] = dimensions(rec.rect)?;
        let [top, left, bottom, right] = rec.rect;
        let clip_to_canvas = top < 0 || left < 0 || bottom > height as i32 || right > width as i32;
        let (dst_at, dst_w, dst_h) = if clip_to_canvas {
            let [top, left, bottom, right] = rec.rect.map(i64::from);
            let x0 = left.clamp(0, i64::from(width));
            let y0 = top.clamp(0, i64::from(height));
            let x1 = right.clamp(0, i64::from(width));
            let y1 = bottom.clamp(0, i64::from(height));
            if x1 > x0 && y1 > y0 {
                (
                    [x0 as i32, y0 as i32],
                    (x1 - x0) as usize,
                    (y1 - y0) as usize,
                )
            } else {
                ([0, 0], 0, 0)
            }
        } else {
            ([rec.rect[1], rec.rect[0]], lw, lh)
        };
        let mut mask = None;
        let mut rgba = None;
        for &(ch_id, ch_len) in &rec.channels {
            let blob = data.take(ch_len)?;
            if section == Some(3) {
                continue;
            }
            if ch_id == -2 {
                if let Some(desc) = &rec.mask {
                    mask = Some(desc.decode(blob, document, rec.restore_inversion)?);
                }
                continue;
            }
            if folder || !(-1..=2).contains(&ch_id) || lw == 0 || lh == 0 {
                continue;
            }
            let channel = if ch_id == -1 { 3 } else { ch_id as usize };
            let values = decode_channel_data(blob, lw, lh)?;
            if dst_w == 0 || dst_h == 0 {
                continue;
            }
            let pixels = rgba.get_or_insert_with(|| vec![[0, 0, 0, 255]; dst_w * dst_h]);
            if clip_to_canvas {
                let src_x0 = (i64::from(dst_at[0]) - i64::from(rec.rect[1])) as usize;
                let src_y0 = (i64::from(dst_at[1]) - i64::from(rec.rect[0])) as usize;
                for y in 0..dst_h {
                    let src_row =
                        &values[(src_y0 + y) * lw + src_x0..(src_y0 + y) * lw + src_x0 + dst_w];
                    let dst_row = &mut pixels[y * dst_w..(y + 1) * dst_w];
                    for (pixel, &value) in dst_row.iter_mut().zip(src_row) {
                        pixel[channel] = value;
                    }
                }
            } else {
                for (pixel, value) in pixels.iter_mut().zip(values) {
                    pixel[channel] = value;
                }
            }
        }
        if section == Some(3) {
            if stack.len() > limits::LAYER_DEPTH {
                return Err(PsdError::Format("PSD folders are nested too deeply".into()));
            }
            stack.push(Vec::new());
            continue;
        }
        if index == 0
            && rec.visible
            && rec.opacity == 255
            && !rec.clipped
            && rec.section.is_none()
            && mask.is_none()
            && rec.blend(false) == Blend::Normal
            && rec.rect == [0, 0, height as i32, width as i32]
            && let Some(color) = rec.background
            && rgba
                .as_ref()
                .is_some_and(|data| data.iter().all(|p| *p == color.0))
        {
            document.background = color;
            continue;
        }

        if next_id as usize > limits::LAYERS {
            return Err(PsdError::Format("too many PSD layers".into()));
        }
        let id = LayerId(next_id);
        next_id += 1;
        let name = if rec.name.is_empty() {
            let label = if folder { "Group" } else { "Layer" };
            format!("{label} {}", id.0)
        } else {
            rec.name.chars().take(limits::LAYER_NAME_CHARS).collect()
        };
        let opacity = f32::from(rec.opacity) / 255.0;
        let blend = rec.blend(folder);
        let kind = if folder {
            if stack.len() < 2 {
                return Err(PsdError::Format("missing PSD folder divider".into()));
            }
            LayerKind::Group(Group {
                opacity,
                blend,
                clip_to_below: rec.clipped,
                children: stack.pop().unwrap(),
                keys: Keys::default(),
                cels: None,
            })
        } else {
            let mut ops = Vec::new();
            if let Some(pixels) = rgba {
                ops.push(place(
                    document,
                    [dst_w as u32, dst_h as u32],
                    pixels.into_flattened(),
                    dst_at,
                )?);
            }
            LayerKind::Paint(PaintLayer {
                ops,
                outline: None,
                layer_color: None,
                opacity,
                blend,
                clip_to_below: rec.clipped,
                wobble: None,
                initial_size: document.canvas,
                keys: Keys::default(),
            })
        };
        stack.last_mut().unwrap().push(Layer {
            id,
            name,
            visible: rec.visible,
            reference: false,
            locked: false,
            mask,
            kind,
        });
        document.store.check_totals().map_err(|err| {
            PsdError::Format(format!("PSD images exceed document limits: {err:?}"))
        })?;
    }
    if stack.len() != 1 {
        return Err(PsdError::Format("missing PSD folder header".into()));
    }
    document.layers = stack.pop().unwrap();
    Ok(())
}

/// Imports an 8-bit RGB/RGBA PSD file as a Ugurugu [`Document`].
pub fn import_psd(bytes: &[u8]) -> Result<Document, PsdError> {
    let mut cur = Cursor::new(bytes);
    if cur.take(4)? != b"8BPS" {
        return Err(PsdError::Format("not a PSD file".into()));
    }
    let version = cur.u16()?;
    if version != 1 {
        return Err(PsdError::Format(format!(
            "unsupported PSD version {version} (PSB is not supported)"
        )));
    }
    cur.take(6)?; // reserved
    let doc_channels = cur.u16()?;
    let height = cur.u32()?;
    let width = cur.u32()?;
    let depth = cur.u16()?;
    let mode = cur.u16()?;
    if doc_channels < 3 || depth != 8 || mode != 3 {
        return Err(PsdError::Format(format!(
            "only 8-bit RGB PSD files are supported (got {depth}-bit mode {mode})"
        )));
    }
    if !limits::CANVAS_EDGE.contains(&width) || !limits::CANVAS_EDGE.contains(&height) {
        return Err(PsdError::Format(format!(
            "canvas size {width}x{height} is outside supported limits"
        )));
    }

    // Skip Color Mode Data & Image Resources.
    let color_len = cur.u32()? as usize;
    cur.take(color_len)?;
    let res_len = cur.u32()? as usize;
    cur.take(res_len)?;

    // Layer and Mask Information Section.
    let lmi_len = cur.u32()? as usize;
    let lmi_bytes = cur.take(lmi_len)?;

    let mut document = Document::new([width, height]);
    document.layers.clear();
    let mut has_records = false;

    if lmi_len >= 4 {
        let mut lmi = Cursor::new(lmi_bytes);
        let layer_info_len = lmi.u32()? as usize;
        if layer_info_len >= 2 {
            let layer_info_bytes = lmi.take(layer_info_len)?;
            let mut li = Cursor::new(layer_info_bytes);
            let raw_count = li.i16()?;
            if raw_count < 0 {
                document.background = Rgba8([0; 4]);
            }
            let count = raw_count.unsigned_abs() as usize;
            let mut records = Vec::with_capacity(count);
            for _ in 0..count {
                let top = li.i32()?;
                let left = li.i32()?;
                let bottom = li.i32()?;
                let right = li.i32()?;
                let ch_count = usize::from(li.u16()?);
                let mut channels = Vec::with_capacity(ch_count);
                for _ in 0..ch_count {
                    let id = li.i16()?;
                    let len = li.u32()? as usize;
                    channels.push((id, len));
                }
                if li.take(4)? != b"8BIM" {
                    return Err(PsdError::Format("invalid layer blend signature".into()));
                }
                let blend_key: [u8; 4] = li.take(4)?.try_into().unwrap();
                let opacity = li.u8()?;
                let clipped = li.u8()? != 0;
                let flags = li.u8()?;
                let visible = (flags & 0x02) == 0;
                let _filler = li.u8()?;
                let extra_len = li.u32()? as usize;
                let extra_bytes = li.take(extra_len)?;
                let mut ex = Cursor::new(extra_bytes);
                let mask_len = ex.u32()? as usize;
                let mask = MaskRecord::read(ex.take(mask_len)?)?;
                let blend_ranges_len = ex.u32()? as usize;
                ex.take(blend_ranges_len)?;
                let name_len = usize::from(ex.u8()?);
                let pascal_bytes = ex.take(name_len)?;
                let mut name = String::from_utf8_lossy(pascal_bytes).into_owned();
                let padded = (1 + name_len + 3) & !3;
                ex.take(padded - (1 + name_len))?;

                let mut section = None;
                let mut add = false;
                let mut restore_inversion = false;
                let mut background = None;
                while ex.pos + 12 <= ex.data.len() {
                    let sig = ex.take(4)?;
                    if sig != b"8BIM" && sig != b"8B64" {
                        break;
                    }
                    let key = ex.take(4)?;
                    let blk_len = ex.u32()? as usize;
                    let padded_len = (blk_len + 1) & !1;
                    let blk_data = ex.take(blk_len.min(ex.data.len() - ex.pos))?;
                    if padded_len > blk_len && ex.pos < ex.data.len() {
                        let _ = ex.take(1);
                    }
                    if key == b"ugAd" && blk_data == b"add " {
                        add = true;
                    } else if key == b"ugIv" && blk_data == b"inv " {
                        restore_inversion = true;
                    } else if key == b"ugBg" && blk_data.len() == 4 {
                        background = Some(Rgba8(blk_data.try_into().unwrap()));
                    } else if key == b"luni" && blk_data.len() >= 4 {
                        let chars = u32::from_be_bytes(blk_data[0..4].try_into().unwrap()) as usize;
                        if 4 + chars * 2 <= blk_data.len() {
                            let units: Vec<u16> = blk_data[4..4 + chars * 2]
                                .as_chunks::<2>()
                                .0
                                .iter()
                                .map(|&c| u16::from_be_bytes(c))
                                .collect();
                            let decoded = String::from_utf16_lossy(&units)
                                .trim_end_matches('\0')
                                .to_owned();
                            if !decoded.is_empty() {
                                name = decoded;
                            }
                        }
                    } else if (key == b"lsct" || key == b"lsdk") && blk_data.len() >= 4 {
                        let kind = u32::from_be_bytes(blk_data[0..4].try_into().unwrap());
                        let sub_blend = if blk_data.len() >= 12 && &blk_data[4..8] == b"8BIM" {
                            Some(blk_data[8..12].try_into().unwrap())
                        } else {
                            None
                        };
                        section = Some((kind, sub_blend));
                    }
                }
                records.push(ParsedRecord {
                    rect: [top, left, bottom, right],
                    channels,
                    blend_key,
                    opacity,
                    clipped,
                    visible,
                    name,
                    section,
                    mask,
                    restore_inversion,
                    add,
                    background,
                });
            }

            has_records = !records.is_empty();
            read_layers(&mut document, records, &mut li)?;
        }
    }

    if !has_records {
        // Without layer records the merged image is the only source of pixels.
        if doc_channels >= 4 {
            document.background = Rgba8([0; 4]);
        }
        let comp = cur.u16()?;
        let (wu, hu) = (width as usize, height as usize);
        let channels = usize::from(doc_channels);
        let mut rgba = vec![[255u8; 4]; wu * hu];
        match comp {
            0 => {
                for c in 0..channels {
                    let plane = cur.take(wu * hu)?;
                    if c < 4 {
                        for (pixel, value) in rgba.iter_mut().zip(plane) {
                            pixel[c] = *value;
                        }
                    }
                }
            }
            1 => {
                // Every channel contributes to the table before the first row,
                // including extra channels that have no place in RGBA.
                let mut lengths = Cursor::new(cur.take(2 * channels * hu)?);
                for c in 0..channels {
                    for pixels in rgba.chunks_exact_mut(wu) {
                        let row = cur.take(usize::from(lengths.u16()?))?;
                        if c < 4 {
                            for (pixel, value) in pixels.iter_mut().zip(packbits_decode(row, wu)?) {
                                pixel[c] = value;
                            }
                        }
                    }
                }
            }
            other => {
                return Err(PsdError::Format(format!(
                    "unsupported PSD composite compression {other}"
                )));
            }
        }
        let (asset_id, asset) =
            crate::import::from_rgba([width, height], rgba.into_flattened(), [width, height])?;
        document.store.assets.insert(asset_id, asset);
        document.layers.push(Layer {
            id: LayerId(1),
            name: "Background".to_owned(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Paint(PaintLayer {
                ops: vec![Op::PlaceImage {
                    asset: asset_id,
                    transform: Affine::IDENTITY,
                    sampling: Sampling::Nearest,
                }],
                outline: None,
                layer_color: None,
                opacity: 1.0,
                blend: Blend::Normal,
                clip_to_below: false,
                wobble: None,
                initial_size: [width, height],
                keys: Keys::default(),
            }),
        });
    }

    if document.layers.is_empty() {
        document.layers = Document::new([width, height]).layers;
    }
    document
        .validate()
        .map_err(|e| PsdError::Format(format!("imported PSD failed validation: {e:?}")))?;
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reopen_budget_counts_unique_cropped_rasters_and_restored_masks() {
        let mut stack = PsdLayers::new([3, 2]).unwrap();
        let mut rgba = vec![0; 24];
        rgba[4..8].copy_from_slice(&[1, 2, 3, 255]);
        let layer = PsdLayer {
            name: "Ink".into(),
            visible: true,
            opacity: 255,
            blend: Blend::Normal,
            clipped: false,
            mask: Some(PsdMask {
                alpha: vec![0, 1, 2, 3, 4, 5],
                enabled: true,
                inverted: true,
            }),
            kind: PsdLayerKind::Raster(rgba),
        };
        stack.push(&layer).unwrap();
        stack.push(&layer).unwrap();
        let mut data = Vec::new();
        let mut copy = PsdLayers::new([3, 2]).unwrap();
        copy.push(&layer).unwrap();
        copy.write(&[0; 24], &mut data).unwrap();
        let bytes = import_psd(&data).unwrap().store.bytes();
        stack.check_reopen(bytes, 7).unwrap();
        assert!(stack.check_reopen(bytes - 1, 7).is_err());
        assert!(stack.check_reopen(bytes, 6).is_err());
    }

    #[test]
    fn psd_empty_folders_keep_their_depth_at_the_limit() {
        let mut layers = PsdLayers::new([1, 1]).unwrap();
        let marker = |kind| PsdLayer {
            name: "folder".into(),
            visible: true,
            opacity: 255,
            blend: Blend::Normal,
            clipped: false,
            kind,
            mask: None,
        };
        for kind in [PsdLayerKind::GroupEnd, PsdLayerKind::GroupStart] {
            let entry = marker(kind);
            for _ in 0..limits::LAYER_DEPTH {
                layers.push(&entry).unwrap();
            }
        }
        let mut bytes = Vec::new();
        layers.write(&[0; 4], &mut bytes).unwrap();
        let doc = import_psd(&bytes).unwrap();
        let mut stack = &doc.layers;
        for _ in 0..limits::LAYER_DEPTH {
            assert_eq!(stack.len(), 1);
            let LayerKind::Group(group) = &stack[0].kind else {
                panic!()
            };
            stack = &group.children;
        }
        assert!(stack.is_empty());
    }

    #[test]
    fn psd_file_limit_includes_header_and_composite() {
        assert!(check_file_size(1024, FILE_BYTES as usize - 38 - 1024).is_ok());
        assert!(check_file_size(1024, FILE_BYTES as usize - 37 - 1024).is_err());
    }

    #[test]
    fn psd_section_must_fit_with_padding_and_global_mask() {
        let max = u32::MAX - 9;
        for length in [max - 1, max] {
            assert_eq!(section_lengths(u64::from(length)).unwrap(), (max, max + 8));
        }
        for length in [u64::from(max) + 1, u64::from(u32::MAX), 1 << 32] {
            assert_eq!(
                section_lengths(length).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }

    #[test]
    fn psd_rejects_invalid_channels_before_writing_the_header() {
        let mut out = Vec::new();
        let layer = PsdLayer {
            name: "layer".into(),
            visible: true,
            opacity: 255,
            blend: Blend::Normal,
            clipped: false,
            kind: PsdLayerKind::Raster(vec![0; 8 * 4 * 4]),
            mask: Some(PsdMask {
                alpha: vec![0; 31],
                enabled: true,
                inverted: false,
            }),
        };
        let error = encode_psd([8, 4], &[100; 8 * 4 * 4], &[layer], &mut out).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(out.is_empty());
    }

    #[test]
    fn psd_missing_composite_is_not_a_blank_document() {
        let mut bytes = Vec::new();
        encode_psd([8, 4], &[100; 8 * 4 * 4], &[], &mut bytes).unwrap();
        let end = 38 + u32::from_be_bytes(bytes[34..38].try_into().unwrap()) as usize;
        assert!(import_psd(&bytes).is_ok());
        for n in [end, end + 1] {
            assert!(import_psd(&bytes[..n]).is_err(), "length {n}");
        }
    }

    fn flattened_psd(width: u32, height: u32, channels: u16, rle: bool) -> Vec<u8> {
        let mut bytes = b"8BPS\0\x01\0\0\0\0\0\0".to_vec();
        bytes.extend(channels.to_be_bytes());
        bytes.extend(height.to_be_bytes());
        bytes.extend(width.to_be_bytes());
        bytes.extend([0, 8, 0, 3]);
        bytes.extend([0; 12]); // No color data, resources, or layer records.
        bytes.extend(u16::from(rle).to_be_bytes());
        if rle {
            for _ in 0..u32::from(channels) * height {
                bytes.extend((width as u16 + 1).to_be_bytes());
            }
        }
        for &start in &[180u8, 50, 255, 91, 77][..usize::from(channels)] {
            for y in 0..height {
                if rle {
                    bytes.push((width - 1) as u8);
                }
                bytes.extend((0..width).map(|x| start - (y * width + x) as u8));
            }
        }
        bytes
    }

    #[test]
    fn psd_composite_rle_counts_every_channel_before_reading_pixels() {
        for channels in [3, 4, 5] {
            for [w, h] in [[1, 1], [3, 1], [3, 2]] {
                let decode = |rle| {
                    let doc = import_psd(&flattened_psd(w, h, channels, rle)).unwrap();
                    let asset = doc.store.assets.values().next().unwrap();
                    image::load_from_memory(&asset.png).unwrap().into_rgba8()
                };
                let raw = decode(false);
                let rle = decode(true);
                assert_eq!(raw.as_raw(), rle.as_raw(), "{channels} channels, {w}x{h}");
                let alpha = if channels == 3 { 255 } else { 91 };
                assert_eq!(rle.get_pixel(0, 0).0, [180, 50, 255, alpha]);
            }
        }
    }

    #[test]
    fn psd_composite_rejects_truncated_channels_and_row_tables() {
        for channels in [3, 4, 5] {
            for rle in [false, true] {
                let bytes = flattened_psd(3, 2, channels, rle);
                for len in 40..bytes.len() {
                    assert!(
                        import_psd(&bytes[..len]).is_err(),
                        "{channels}, {rle}, {len}"
                    );
                }
            }
        }
    }

    #[test]
    fn psd_scanlines_must_produce_exactly_the_declared_width() {
        assert_eq!(
            packbits_decode(&[128, 0, 3, 255, 5, 128], 3).unwrap(),
            [3, 5, 5]
        );
        assert!(packbits_decode(&[0, 3], 3).is_err());
        assert!(packbits_decode(&[253, 3], 3).is_err());
        assert!(packbits_decode(&[3, 1, 2, 3, 4], 3).is_err());
        assert!(packbits_decode(&[254, 5, 0, 6], 3).is_err());
    }

    #[test]
    fn psd_propagates_a_buffered_write_failure_before_replacing_the_destination() {
        let mut bytes = [0; 64];
        let mut buffered = io::BufWriter::new(&mut bytes[..]);
        let result = encode_psd([16, 8], &[0; 16 * 8 * 4], &[], &mut buffered);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WriteZero);
    }

    #[test]
    fn regression_sparse_psd_and_clipped_import() {
        let mut rgba = vec![0; 16 * 16 * 4];
        rgba[4..12].fill(255);
        let layer = PsdLayer {
            name: "ink".into(),
            visible: true,
            opacity: 255,
            blend: Blend::Normal,
            clipped: false,
            mask: None,
            kind: PsdLayerKind::Raster(rgba.clone()),
        };
        let mut bytes = Vec::new();
        encode_psd([16, 16], &rgba, &[layer], &mut bytes).unwrap();
        let size = |bytes: &[u8]| {
            import_psd(bytes)
                .unwrap()
                .store
                .assets
                .values()
                .next()
                .unwrap()
                .size
        };
        assert_eq!(size(&bytes), [2, 1]);
        // First record starts after the header, section lengths and layer count.
        bytes[48..52].copy_from_slice(&(-1i32).to_be_bytes());
        bytes[56..60].copy_from_slice(&1i32.to_be_bytes());
        assert_eq!(size(&bytes), [1, 1]);
    }

    #[test]
    fn psd_round_trip_preserves_layers_folders_unicode_and_blends() {
        let [w, h] = [16u32, 12u32];
        let mut base = vec![0u8; (w * h * 4) as usize];
        for px in base.as_chunks_mut::<4>().0 {
            *px = [200, 100, 50, 255];
        }
        let mut top = vec![0u8; (w * h * 4) as usize];
        top[0..4].copy_from_slice(&[10, 20, 240, 128]);

        let layers = vec![
            PsdLayer {
                name: "밑색 레이어".to_owned(),
                visible: true,
                opacity: 255,
                blend: Blend::Normal,
                clipped: false,
                mask: None,
                kind: PsdLayerKind::Raster(base.clone()),
            },
            PsdLayer {
                name: "</Layer group>".to_owned(),
                visible: true,
                opacity: 255,
                blend: Blend::Normal,
                clipped: false,
                mask: None,
                kind: PsdLayerKind::GroupEnd,
            },
            PsdLayer {
                name: "그림자".to_owned(),
                visible: false,
                opacity: 180,
                blend: Blend::Multiply,
                clipped: true,
                mask: None,
                kind: PsdLayerKind::Raster(top),
            },
            PsdLayer {
                name: "채색 폴더".to_owned(),
                visible: true,
                opacity: 230,
                blend: Blend::Through,
                clipped: false,
                mask: None,
                kind: PsdLayerKind::GroupStart,
            },
        ];

        let mut bytes = Vec::new();
        encode_psd([w, h], &base, &layers, &mut bytes).unwrap();
        let doc = import_psd(&bytes).unwrap();
        assert_eq!(doc.canvas, [w, h]);
        assert_eq!(doc.layers.len(), 2);
        assert_eq!(doc.layers[0].name, "밑색 레이어");
        assert_eq!(doc.layers[1].name, "채색 폴더");
        assert_eq!(doc.layers[1].blend(), Blend::Through);
        let LayerKind::Group(group) = &doc.layers[1].kind else {
            panic!("expected folder group");
        };
        assert_eq!(group.children.len(), 1);
        assert_eq!(group.children[0].name, "그림자");
        assert!(!group.children[0].visible);
        assert!(group.children[0].clip_to_below());
        assert_eq!(group.children[0].blend(), Blend::Multiply);
    }

    #[test]
    fn psd_dimensions_reject_oversized_channel_planes() {
        assert!(dimensions([0, 0, 16_384, 16_384]).is_err());
        assert!(dimensions([0, 0, 4096, 4096]).is_ok());
    }

    #[test]
    #[ignore = "manual 2048px PSD export benchmark"]
    fn benchmark_psd_stack() {
        let rgba = vec![255; 2048 * 2048 * 4];
        let n = 5;
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let mut layers = PsdLayers::new([2048, 2048]).unwrap();
            for i in 0..n {
                let mut color = rgba.clone();
                for pixel in color.as_chunks_mut::<4>().0 {
                    pixel[0] = i * 20;
                }
                layers
                    .push(&PsdLayer {
                        name: format!("Layer {i}"),
                        visible: true,
                        opacity: 255,
                        blend: Blend::Normal,
                        clipped: false,
                        kind: PsdLayerKind::Raster(color),
                        mask: None,
                    })
                    .unwrap();
            }
            let now = std::time::Instant::now();
            layers.write(&rgba, &mut std::io::sink()).unwrap();
            println!(
                "PSD {n} layers write {:?} total {:?}",
                now.elapsed(),
                started.elapsed()
            );
        }
    }
}
