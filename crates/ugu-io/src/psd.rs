// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Pure-Rust Adobe Photoshop PSD (v1, 8-bit RGB/RGBA) export and import.
//!
//! Preserves layer hierarchy (folders via `lsct`), all 18 Ugurugu blend modes,
//! opacity, visibility, clipping, and UTF-16BE Unicode layer names (`luni`)
//! with PackBits RLE channel compression and zero external native dependencies.

use std::io::{self, Write};

use ugu_core::document::{Document, Group, Layer, LayerId, LayerKind, limits};
use ugu_core::keys::Keys;
use ugu_core::ops::{Affine, Blend, Op, PaintLayer, Sampling};

/// One entry in a bottom-to-top PSD layer stack for export.
pub struct PsdLayer {
    pub name: String,
    pub visible: bool,
    pub opacity: u8,
    pub blend: Blend,
    pub clipped: bool,
    pub kind: PsdLayerKind,
}

pub enum PsdLayerKind {
    /// Straight (unpremultiplied) RGBA bytes for the full canvas (`w * h * 4`).
    Raster(Vec<u8>),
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
    while i < src.len() && out.len() < expected {
        let header = src[i] as i8;
        i += 1;
        if header >= 0 {
            let count = (header as usize) + 1;
            if i + count > src.len() {
                return Err(PsdError::Format("truncated PackBits literal".into()));
            }
            let take = count.min(expected - out.len());
            out.extend_from_slice(&src[i..i + take]);
            i += count;
        } else if header != -128 {
            let count = (1 - i32::from(header)) as usize;
            if i >= src.len() {
                return Err(PsdError::Format("truncated PackBits repeat".into()));
            }
            let byte = src[i];
            i += 1;
            let take = count.min(expected - out.len());
            out.resize(out.len() + take, byte);
        }
    }
    if out.len() < expected {
        out.resize(expected, 0);
    }
    Ok(out)
}

fn encode_rle_channel(width: usize, height: usize, plane: &[u8]) -> Vec<u8> {
    let mut counts = Vec::with_capacity(height);
    let mut body = Vec::new();
    for y in 0..height {
        let before = body.len();
        packbits_encode(&plane[y * width..(y + 1) * width], &mut body);
        counts.push((body.len() - before) as u16);
    }
    let mut out = Vec::with_capacity(2 + height * 2 + body.len());
    out.extend_from_slice(&1u16.to_be_bytes()); // RLE compression
    for c in counts {
        out.extend_from_slice(&c.to_be_bytes());
    }
    out.extend_from_slice(&body);
    out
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
    let [w, h] = canvas;
    let (wu, hu) = (w as usize, h as usize);
    debug_assert_eq!(composite_rgba.len(), wu * hu * 4);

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

    // 4. Layer and Mask Information Section.
    let mut layer_info = Vec::new();
    let count = i16::try_from(layers.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "too many PSD layers"))?;
    layer_info.extend_from_slice(&count.to_be_bytes());

    let mut channel_blobs: Vec<Vec<Vec<u8>>> = Vec::with_capacity(layers.len());
    for layer in layers {
        let (rect, blobs) = match &layer.kind {
            PsdLayerKind::Raster(rgba) => {
                let mut planes = [
                    vec![0u8; wu * hu], // A (-1)
                    vec![0u8; wu * hu], // R (0)
                    vec![0u8; wu * hu], // G (1)
                    vec![0u8; wu * hu], // B (2)
                ];
                for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
                    planes[0][i] = px[3];
                    planes[1][i] = px[0];
                    planes[2][i] = px[1];
                    planes[3][i] = px[2];
                }
                let encoded: Vec<Vec<u8>> = planes
                    .iter()
                    .map(|p| encode_rle_channel(wu, hu, p))
                    .collect();
                ([0u32, 0, h, w], encoded)
            }
            PsdLayerKind::GroupStart | PsdLayerKind::GroupEnd => {
                // Empty 0x0 layer with raw compression header (2 bytes per channel).
                let empty = vec![0u8, 0u8];
                (
                    [0u32, 0, 0, 0],
                    vec![empty.clone(), empty.clone(), empty.clone(), empty],
                )
            }
        };
        for edge in rect {
            layer_info.extend_from_slice(&edge.to_be_bytes());
        }
        layer_info.extend_from_slice(&4u16.to_be_bytes());
        for (ch_id, blob) in [
            (-1i16, &blobs[0]),
            (0, &blobs[1]),
            (1, &blobs[2]),
            (2, &blobs[3]),
        ] {
            layer_info.extend_from_slice(&ch_id.to_be_bytes());
            layer_info.extend_from_slice(&(blob.len() as u32).to_be_bytes());
        }
        layer_info.extend_from_slice(b"8BIM");
        let rec_blend = match layer.kind {
            PsdLayerKind::GroupStart => Blend::Normal,
            _ => layer.blend,
        };
        layer_info.extend_from_slice(&blend_to_key(rec_blend));
        layer_info.push(layer.opacity);
        layer_info.push(u8::from(layer.clipped));
        let mut flags = 0u8;
        if !layer.visible {
            flags |= 0x02;
        }
        layer_info.push(flags);
        layer_info.push(0); // Filler

        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes()); // Layer mask data (0)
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
            PsdLayerKind::Raster(_) => {}
        }
        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);
        channel_blobs.push(blobs);
    }
    for blobs in channel_blobs {
        for blob in blobs {
            layer_info.extend_from_slice(&blob);
        }
    }
    if layer_info.len() % 2 != 0 {
        layer_info.push(0);
    }
    let mut layer_and_mask = Vec::with_capacity(layer_info.len() + 8);
    layer_and_mask.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_and_mask.extend_from_slice(&layer_info);
    layer_and_mask.extend_from_slice(&0u32.to_be_bytes()); // Global layer mask info (0)
    out.write_all(&(layer_and_mask.len() as u32).to_be_bytes())?;
    out.write_all(&layer_and_mask)?;

    // 5. Merged Composite Image Data (PackBits RLE, planar R, G, B, A).
    let mut planes = [
        vec![0u8; wu * hu],
        vec![0u8; wu * hu],
        vec![0u8; wu * hu],
        vec![0u8; wu * hu],
    ];
    for (i, px) in composite_rgba.as_chunks::<4>().0.iter().enumerate() {
        planes[0][i] = px[0];
        planes[1][i] = px[1];
        planes[2][i] = px[2];
        planes[3][i] = px[3];
    }
    let mut row_counts = Vec::with_capacity(4 * hu);
    let mut packed = Vec::new();
    for plane in &planes {
        for y in 0..hu {
            let before = packed.len();
            packbits_encode(&plane[y * wu..(y + 1) * wu], &mut packed);
            row_counts.push((packed.len() - before) as u16);
        }
    }
    out.write_all(&1u16.to_be_bytes())?;
    for c in row_counts {
        out.write_all(&c.to_be_bytes())?;
    }
    out.write_all(&packed)?;
    out.flush()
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

struct ParsedRecord {
    rect: [i32; 4], // top, left, bottom, right
    channels: Vec<(i16, usize)>,
    blend_key: [u8; 4],
    opacity: u8,
    clipped: bool,
    visible: bool,
    name: String,
    section: Option<(u32, Option<[u8; 4]>)>,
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

/// Imports an 8-bit RGB/RGBA PSD file as an Ugurugu [`Document`].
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
    if depth != 8 || mode != 3 {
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
    let mut next_id = 1u32;
    let mut parsed_layers: Vec<(ParsedRecord, Option<Vec<u8>>)> = Vec::new();

    if lmi_len >= 4 {
        let mut lmi = Cursor::new(lmi_bytes);
        let layer_info_len = lmi.u32()? as usize;
        if layer_info_len >= 2 {
            let layer_info_bytes = lmi.take(layer_info_len)?;
            let mut li = Cursor::new(layer_info_bytes);
            let raw_count = li.i16()?;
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
                ex.take(mask_len)?;
                let blend_ranges_len = ex.u32()? as usize;
                ex.take(blend_ranges_len)?;
                let name_len = usize::from(ex.u8()?);
                let pascal_bytes = ex.take(name_len)?;
                let mut name = String::from_utf8_lossy(pascal_bytes).into_owned();
                let padded = (1 + name_len + 3) & !3;
                ex.take(padded - (1 + name_len))?;

                let mut section = None;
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
                    if key == b"luni" && blk_data.len() >= 4 {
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
                });
            }

            for rec in records {
                let lw = (rec.rect[3] - rec.rect[1]).max(0) as usize;
                let lh = (rec.rect[2] - rec.rect[0]).max(0) as usize;
                let mut r_plane = None;
                let mut g_plane = None;
                let mut b_plane = None;
                let mut a_plane = None;
                for &(ch_id, ch_len) in &rec.channels {
                    let blob = li.take(ch_len)?;
                    if lw == 0 || lh == 0 {
                        continue;
                    }
                    let decoded = decode_channel_data(blob, lw, lh)?;
                    match ch_id {
                        0 => r_plane = Some(decoded),
                        1 => g_plane = Some(decoded),
                        2 => b_plane = Some(decoded),
                        -1 => a_plane = Some(decoded),
                        _ => {}
                    }
                }
                let rgba = if lw > 0 && lh > 0 {
                    let pixels = lw * lh;
                    let mut out = vec![255u8; pixels * 4];
                    for i in 0..pixels {
                        out[i * 4] = r_plane.as_ref().map_or(0, |p| p[i]);
                        out[i * 4 + 1] = g_plane.as_ref().map_or(0, |p| p[i]);
                        out[i * 4 + 2] = b_plane.as_ref().map_or(0, |p| p[i]);
                        out[i * 4 + 3] = a_plane.as_ref().map_or(255, |p| p[i]);
                    }
                    Some(out)
                } else {
                    None
                };
                parsed_layers.push((rec, rgba));
            }
        }
    }

    // Reconstruct Ugurugu layer tree from bottom-to-top PSD records.
    if !parsed_layers.is_empty() {
        let mut stack: Vec<Vec<Layer>> = vec![Vec::new()];
        for (rec, rgba) in parsed_layers {
            match rec.section.map(|(k, _)| k) {
                Some(3) => {
                    // Bounding section divider (bottom of a folder): open child list.
                    if stack.len() < limits::LAYER_DEPTH {
                        stack.push(Vec::new());
                    }
                }
                Some(1 | 2) => {
                    // Folder header (top of a folder): pop children into a Group.
                    let children = if stack.len() > 1 {
                        stack.pop().unwrap()
                    } else {
                        Vec::new()
                    };
                    let blend_key = rec.section.and_then(|(_, b)| b).unwrap_or(rec.blend_key);
                    let id = LayerId(next_id);
                    next_id += 1;
                    let name = if rec.name.is_empty() {
                        format!("Group {}", id.0)
                    } else {
                        rec.name.chars().take(limits::LAYER_NAME_CHARS).collect()
                    };
                    stack.last_mut().unwrap().push(Layer {
                        id,
                        name,
                        visible: rec.visible,
                        reference: false,
                        locked: false,
                        mask: None,
                        kind: LayerKind::Group(Group {
                            opacity: f32::from(rec.opacity) / 255.0,
                            blend: key_to_blend(blend_key, true),
                            clip_to_below: rec.clipped,
                            children,
                            keys: Keys::default(),
                            cels: None,
                        }),
                    });
                }
                _ => {
                    let id = LayerId(next_id);
                    next_id += 1;
                    let name = if rec.name.is_empty() {
                        format!("Layer {}", id.0)
                    } else {
                        rec.name.chars().take(limits::LAYER_NAME_CHARS).collect()
                    };
                    let mut ops = Vec::new();
                    if let Some(rgba) = rgba {
                        let lw = (rec.rect[3] - rec.rect[1]) as u32;
                        let lh = (rec.rect[2] - rec.rect[0]) as u32;
                        let (asset_id, asset) = crate::import::from_rgba([lw, lh], rgba, [lw, lh])?;
                        document.store.assets.entry(asset_id).or_insert(asset);
                        ops.push(Op::PlaceImage {
                            asset: asset_id,
                            transform: Affine::translation(
                                f64::from(rec.rect[1]),
                                f64::from(rec.rect[0]),
                            ),
                            sampling: Sampling::Nearest,
                        });
                    }
                    stack.last_mut().unwrap().push(Layer {
                        id,
                        name,
                        visible: rec.visible,
                        reference: false,
                        locked: false,
                        mask: None,
                        kind: LayerKind::Paint(PaintLayer {
                            ops,
                            outline: None,
                            layer_color: None,
                            opacity: f32::from(rec.opacity) / 255.0,
                            blend: key_to_blend(rec.blend_key, false),
                            clip_to_below: rec.clipped,
                            wobble: None,
                            initial_size: [width, height],
                            keys: Keys::default(),
                        }),
                    });
                }
            }
        }
        while stack.len() > 1 {
            let orphan = stack.pop().unwrap();
            stack.last_mut().unwrap().extend(orphan);
        }
        document.layers = stack.pop().unwrap();
    } else if cur.pos + 2 <= cur.data.len() {
        // Fallback: read merged composite image data.
        let comp = cur.u16()?;
        let (wu, hu) = (width as usize, height as usize);
        let ch_count = usize::from(doc_channels).min(4);
        let mut planes = vec![vec![0u8; wu * hu]; ch_count];
        match comp {
            0 => {
                for plane in &mut planes {
                    plane.copy_from_slice(cur.take(wu * hu)?);
                }
            }
            1 => {
                let mut lengths = Vec::with_capacity(ch_count * hu);
                for _ in 0..ch_count * hu {
                    lengths.push(usize::from(cur.u16()?));
                }
                for (c, plane) in planes.iter_mut().enumerate() {
                    plane.clear();
                    for y in 0..hu {
                        let row = cur.take(lengths[c * hu + y])?;
                        plane.extend_from_slice(&packbits_decode(row, wu)?);
                    }
                }
            }
            other => {
                return Err(PsdError::Format(format!(
                    "unsupported PSD composite compression {other}"
                )));
            }
        }
        let mut rgba = vec![255u8; wu * hu * 4];
        for i in 0..wu * hu {
            rgba[i * 4] = planes[0][i];
            rgba[i * 4 + 1] = planes.get(1).map_or(planes[0][i], |p| p[i]);
            rgba[i * 4 + 2] = planes.get(2).map_or(planes[0][i], |p| p[i]);
            rgba[i * 4 + 3] = planes.get(3).map_or(255, |p| p[i]);
        }
        let (asset_id, asset) = crate::import::from_rgba([width, height], rgba, [width, height])?;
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
        document = Document::new([width, height]);
    }
    document
        .check_structure()
        .map_err(|e| PsdError::Format(format!("imported PSD failed validation: {e:?}")))?;
    Ok(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psd_propagates_a_buffered_write_failure_before_replacing_the_destination() {
        let mut bytes = [0; 64];
        let mut buffered = io::BufWriter::new(&mut bytes[..]);
        let result = encode_psd([16, 8], &[0; 16 * 8 * 4], &[], &mut buffered);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::WriteZero);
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
                kind: PsdLayerKind::Raster(base.clone()),
            },
            PsdLayer {
                name: "</Layer group>".to_owned(),
                visible: true,
                opacity: 255,
                blend: Blend::Normal,
                clipped: false,
                kind: PsdLayerKind::GroupEnd,
            },
            PsdLayer {
                name: "그림자".to_owned(),
                visible: false,
                opacity: 180,
                blend: Blend::Multiply,
                clipped: true,
                kind: PsdLayerKind::Raster(top),
            },
            PsdLayer {
                name: "채색 폴더".to_owned(),
                visible: true,
                opacity: 230,
                blend: Blend::Through,
                clipped: false,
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
}
