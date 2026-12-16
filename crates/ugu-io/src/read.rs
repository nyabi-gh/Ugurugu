// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Reads a `.ugurugu` file without trusting it.
//!
//! The entry count is checked before any entry is opened, every entry is
//! read through a limit on what it actually inflates to, and so is the total.
//! Declared sizes are never used for allocation. The document is fully
//! validated before it is returned.

use std::collections::{BTreeMap, HashSet};
use std::io::{Read, Seek};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use ugu_core::document::{Document, DocumentError, FilterLayer, Group, Layer, LayerId, LayerKind};
use ugu_core::filter::{
    BrightnessContrast, ColorBalance, Dither, Effect, Gradient, HueSaturation, LevelCorrection,
    Quantize, Screentone, Stop, ToneCurve, ToneShape,
};
use ugu_core::gradient::{GradientFill, Shape, Spread};
use ugu_core::keys::{Ease, Exposure, Key, Keys, Pose};
use ugu_core::ops::{
    Affine, AssetId, Blend, BlendBrushMode, MaskId, Motion, MotionStyle, Op, Outline, PaintLayer,
    Rgba8, Sampling, Section, StrokeId, Wobble,
};
use ugu_core::pattern::Pattern;
use ugu_core::store::{self, Asset, Brush, BrushEngine, Mask, Point, Store, Stroke, TipShape};
use zip::ZipArchive;

use crate::format::*;

pub mod limits {
    /// Manifest, document, and the stored data a document can refer to.
    pub const ENTRIES: usize = 2 + 3 * ugu_core::document::limits::OPERATIONS;
    pub const MANIFEST_BYTES: u64 = 64 * 1024;
    pub const DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;
    /// Header, then id and count per stroke, then 12 bytes per point.
    pub const STROKES_BYTES: u64 = 12
        + 8 * ugu_core::document::limits::OPERATIONS as u64
        + 12 * ugu_core::store::limits::POINTS as u64;
    /// Header, then id and bounds per mask, then the bits the store may hold.
    pub const MASKS_BYTES: u64 = 12 + 20 * MASKS as u64 + ugu_core::store::limits::BYTES;
    /// All entries together, inflated.
    pub const TOTAL_BYTES: u64 = DOCUMENT_BYTES + ugu_core::store::limits::BYTES + 1024 * 1024;
    /// The file: every entry stored or barely grown by Deflate, and each
    /// entry's headers and name. The ZIP directory is parsed before its
    /// entry count can be checked, so this bounds that work.
    pub const FILE_BYTES: u64 = TOTAL_BYTES + TOTAL_BYTES / 256 + 512 * ENTRIES as u64;
    pub const STROKES: usize = ugu_core::document::limits::OPERATIONS;
    /// A paint, erase or fill refers to two masks at most.
    pub const MASKS: usize = 2 * ugu_core::document::limits::OPERATIONS;
    pub const IMAGES: usize = ugu_core::document::limits::OPERATIONS;
}

#[derive(Debug)]
pub enum ReadError {
    Io(std::io::Error),
    /// Not a ZIP file, or a broken one.
    NotAnArchive(String),
    /// A file from Ugurugu 2.x or earlier, which 3.0 does not open.
    Legacy(Legacy),
    /// Made by a newer version: an unknown schema, render revision or
    /// required feature.
    Newer(String),
    /// Damaged or not a `.ugurugu` file.
    Corrupt(String),
    /// Over a size limit.
    TooLarge(String),
    Invalid(DocumentError),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot read the file: {error}"),
            Self::NotAnArchive(reason) => write!(f, "not a Ugurugu document: {reason}"),
            Self::Legacy(kind) => write!(
                f,
                "{kind:?} files from Ugurugu 2.x or earlier cannot be opened"
            ),
            Self::Newer(what) => write!(f, "made by a newer version of Ugurugu ({what})"),
            Self::Corrupt(reason) => write!(f, "the document is damaged: {reason}"),
            Self::TooLarge(what) => write!(f, "the document is too large: {what}"),
            Self::Invalid(error) => write!(f, "the document is invalid: {error}"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Whether `png` decodes in full to 8-bit RGBA of `size`, as the renderer
/// draws images; read a row at a time, so it holds no image.
fn draws_as(png: &[u8], size: [u32; 2]) -> bool {
    let Ok(mut reader) = png::Decoder::new(std::io::Cursor::new(png)).read_info() else {
        return false;
    };
    let info = reader.info();
    if [info.width, info.height] != size
        || size[0] > u32::from(u16::MAX)
        || size[1] > u32::from(u16::MAX)
        || (info.color_type, info.bit_depth) != (png::ColorType::Rgba, png::BitDepth::Eight)
        || info.interlaced
    {
        return false;
    }
    let mut rows = 0;
    loop {
        match reader.next_row() {
            Ok(Some(_)) => rows += 1,
            Ok(None) => return rows == size[1],
            Err(_) => return false,
        }
    }
}

/// A pattern's rows, one for each of its height; the rest is checked with
/// the document.
fn pattern(dto: &PatternDto) -> Result<Pattern, ReadError> {
    let mut rows = [0; 8];
    if dto.rows.len() != usize::from(dto.height) || dto.rows.len() > rows.len() {
        return Err(corrupt("a pattern's rows do not match its height"));
    }
    rows[..dto.rows.len()].copy_from_slice(&dto.rows);
    Ok(Pattern::new(dto.width, dto.height, rows))
}

fn corrupt(reason: impl Into<String>) -> ReadError {
    ReadError::Corrupt(reason.into())
}

/// Formats of earlier versions, recognised only to say so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Legacy {
    /// JSON: `.ugu`, `.wagle`, `.wobble`, web `.wawa` and `.wwpreset`.
    Json,
    /// Native `.wawa`.
    Wawa,
}

/// Recognises an earlier format from the first bytes of a file.
pub fn legacy(start: &[u8]) -> Option<Legacy> {
    let text = start.strip_prefix(b"\xef\xbb\xbf").unwrap_or(start);
    if text.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{') {
        return Some(Legacy::Json);
    }
    // A .NET length-prefixed string: length 4, then the magic.
    start.starts_with(b"\x04WAWA").then_some(Legacy::Wawa)
}

/// Reads a document and its id.
pub fn read<R: Read + Seek>(input: R) -> Result<(Document, [u8; 16]), ReadError> {
    read_with(input).map(|(document, id, _)| (document, id))
}

/// [`read`] with the paint layer that was being edited, if it was saved and
/// is still one.
pub fn read_with<R: Read + Seek>(
    mut input: R,
) -> Result<(Document, [u8; 16], Option<LayerId>), ReadError> {
    let file_bytes = input
        .seek(std::io::SeekFrom::End(0))
        .map_err(ReadError::Io)?;
    input.rewind().map_err(ReadError::Io)?;
    let mut start = [0u8; 64];
    let length = read_up_to(&mut input, &mut start).map_err(ReadError::Io)?;
    input.rewind().map_err(ReadError::Io)?;
    if !start.starts_with(b"PK")
        && let Some(kind) = legacy(&start[..length])
    {
        return Err(ReadError::Legacy(kind));
    }
    if file_bytes > limits::FILE_BYTES {
        return Err(ReadError::TooLarge(format!("{file_bytes} bytes")));
    }
    // The ZIP reader takes in the whole central directory before it can be
    // counted: 3.5 million entries took 8 s and 1.9 GiB to refuse
    // (docs/rust/evidence.md section 65).
    if let Some(entries) = declared_entries(&mut input, file_bytes).map_err(ReadError::Io)?
        && entries > limits::ENTRIES as u64
    {
        return Err(ReadError::TooLarge(format!("{entries} entries")));
    }
    input.rewind().map_err(ReadError::Io)?;
    let archive =
        ZipArchive::new(input).map_err(|error| ReadError::NotAnArchive(error.to_string()))?;
    if archive.len() > limits::ENTRIES {
        return Err(ReadError::TooLarge(format!("{} entries", archive.len())));
    }
    let mut entries = Entries {
        archive,
        listed: Vec::new(),
        names: HashSet::new(),
        total: 0,
    };
    entries.check_names()?;

    let manifest: Manifest =
        serde_json::from_slice(&entries.read(MANIFEST, limits::MANIFEST_BYTES)?)
            .map_err(|error| corrupt(format!("manifest: {error}")))?;
    if manifest.format != FORMAT {
        return Err(corrupt("not a Ugurugu document"));
    }
    if manifest.schema != SCHEMA {
        return Err(ReadError::Newer(format!("schema {}", manifest.schema)));
    }
    if manifest.render_revision != RENDER_REVISION {
        return Err(ReadError::Newer(format!(
            "render revision {}",
            manifest.render_revision
        )));
    }
    if let Some(feature) = manifest
        .required
        .iter()
        .find(|feature| !FEATURES.contains(&feature.as_str()))
    {
        return Err(ReadError::Newer(format!("feature {feature}")));
    }
    let id = parse_hex::<16>(&manifest.document_id).ok_or_else(|| corrupt("document id"))?;

    let dto: DocumentDto = serde_json::from_slice(&entries.read(DOCUMENT, limits::DOCUMENT_BYTES)?)
        .map_err(|error| corrupt(format!("document: {error}")))?;
    let store = entries.store(&dto)?;
    if let Some(stray) = entries.unread().next() {
        return Err(corrupt(format!("unexpected entry {stray}")));
    }
    let document = Document {
        canvas: dto.canvas,
        background: Rgba8(
            parse_color(&dto.background).ok_or_else(|| corrupt("background colour"))?,
        ),
        frames: dto.frames,
        frames_per_second: dto.frames_per_second,
        wobble: wobble(&dto.wobble),
        pixel: dto.pixel,
        layers: dto.layers.iter().map(layer).collect::<Result<_, _>>()?,
        store,
    };
    document.validate().map_err(ReadError::Invalid)?;
    let active = dto.active_layer.map(LayerId).filter(|id| {
        matches!(
            document.layer(*id).map(|layer| &layer.kind),
            Some(LayerKind::Paint(_))
        )
    });
    Ok((document, id, active))
}

/// The most entries any end of the central directory in the last 64 KiB
/// says the archive has, ZIP64's count when one defers to it; `None` when
/// no end is found, for the ZIP reader to refuse. The ZIP reader passes over
/// an end it cannot use and reads one before it, so a false end after the
/// real one must not lower the count.
pub(crate) fn declared_entries<R: Read + Seek>(
    input: &mut R,
    file_bytes: u64,
) -> std::io::Result<Option<u64>> {
    use std::io::SeekFrom;
    const END: u32 = 0x0605_4b50;
    const LOCATOR: u32 = 0x0706_4b50;
    const END64: u32 = 0x0606_4b50;
    // The end record is 22 bytes and a comment of at most 65,535; ZIP64's
    // locator is the 20 bytes before it.
    let tail = file_bytes.min(22 + 65_535 + 20);
    input.seek(SeekFrom::Start(file_bytes - tail))?;
    let mut bytes = vec![0; tail as usize];
    input.read_exact(&mut bytes)?;
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
    let mut most = None;
    for end in (0..bytes.len().saturating_sub(21)).filter(|&at| word(at) == END) {
        let entries = u16::from_le_bytes([bytes[end + 10], bytes[end + 11]]);
        let count = if entries != u16::MAX {
            Some(u64::from(entries))
        } else if end < 20 || word(end - 20) != LOCATOR {
            None
        } else {
            let at = u64::from_le_bytes(bytes[end - 12..end - 4].try_into().expect("8 bytes"));
            if at.checked_add(56).is_none_or(|last| last > file_bytes) {
                None
            } else {
                input.seek(SeekFrom::Start(at))?;
                let mut record = [0; 56];
                input.read_exact(&mut record)?;
                (u32::from_le_bytes(record[..4].try_into().expect("4 bytes")) == END64)
                    .then(|| u64::from_le_bytes(record[32..40].try_into().expect("8 bytes")))
            }
        };
        most = most.max(count);
    }
    Ok(most)
}

fn read_up_to(input: &mut impl Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buffer.len() {
        match input.read(&mut buffer[filled..])? {
            0 => break,
            count => filled += count,
        }
    }
    Ok(filled)
}

struct Entries<R> {
    archive: ZipArchive<R>,
    /// Names in the central directory, in its order.
    listed: Vec<String>,
    /// Names read so far.
    names: HashSet<String>,
    /// Bytes inflated so far.
    total: u64,
}

impl<R: Read + Seek> Entries<R> {
    fn check_names(&mut self) -> Result<(), ReadError> {
        for index in 0..self.archive.len() {
            let entry = self
                .archive
                .by_index_raw(index)
                .map_err(|error| corrupt(error.to_string()))?;
            let name = entry
                .name()
                .map_err(|error| corrupt(error.to_string()))?
                .into_owned();
            if entry.is_dir() || entry.encrypted() || !known_name(&name) {
                return Err(corrupt(format!("unexpected entry {name}")));
            }
            if !matches!(
                entry.compression(),
                zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
            ) {
                return Err(corrupt(format!("{name} uses an unsupported compression")));
            }
            self.listed.push(name);
        }
        // Entries are found through the central directory alone, so a name
        // listed twice or a local header that says otherwise would show
        // other tools a different document (GHSA-m665-v7pm-7grj).
        self.archive
            .validate_header_consistency()
            .map_err(|error| corrupt(error.to_string()))
    }

    /// Reads an entry, stopping at `limit` bytes of actual output.
    fn read(&mut self, name: &str, limit: u64) -> Result<Vec<u8>, ReadError> {
        let entry = self
            .archive
            .by_name(name)
            .map_err(|_| corrupt(format!("{name} is missing")))?;
        let remaining = limits::TOTAL_BYTES - self.total;
        let cap = limit.min(remaining);
        let mut bytes = Vec::new();
        entry
            .take(cap + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| corrupt(format!("{name}: {error}")))?;
        if bytes.len() as u64 > cap {
            return Err(ReadError::TooLarge(name.to_owned()));
        }
        self.total += bytes.len() as u64;
        self.names.insert(name.to_owned());
        Ok(bytes)
    }

    fn unread(&self) -> impl Iterator<Item = &str> {
        self.listed
            .iter()
            .map(String::as_str)
            .filter(|name| !self.names.contains(*name))
    }

    fn store(&mut self, dto: &DocumentDto) -> Result<Store, ReadError> {
        // Only what operations refer to is written, so these bound every
        // file the app saved.
        for (count, limit, what) in [
            (dto.strokes.len(), limits::STROKES, "strokes"),
            (dto.masks.len(), limits::MASKS, "masks"),
            (dto.images.len(), limits::IMAGES, "images"),
        ] {
            if count > limit {
                return Err(ReadError::TooLarge(format!("{count} {what}")));
            }
        }
        // Checking an image decodes it, so its size is checked first.
        for image in &dto.images {
            let pixels = u64::from(image.size[0]) * u64::from(image.size[1]);
            if pixels == 0 || pixels > store::limits::ASSET_PIXELS {
                return Err(corrupt(format!("image {} has an invalid size", image.id)));
            }
        }
        store::check_image_pixels(dto.images.iter().map(|image| image.size))
            .map_err(|error| ReadError::TooLarge(error.to_string()))?;
        let mut store = Store::default();
        let mut points = parse_strokes(
            &self.read(STROKES, limits::STROKES_BYTES)?,
            dto.strokes.len(),
        )
        .ok_or_else(|| corrupt("stroke points do not match the strokes"))?;
        for stroke in &dto.strokes {
            let id = StrokeId(stroke.id);
            let points = points
                .remove(&stroke.id)
                .ok_or_else(|| corrupt(format!("stroke {} has no points", stroke.id)))?;
            let seed = parse_hex::<8>(&stroke.seed)
                .ok_or_else(|| corrupt(format!("stroke {} seed", stroke.id)))?;
            let value = Stroke {
                pattern: stroke.pattern.as_ref().map(pattern).transpose()?,
                points: points.into(),
                color: Rgba8(parse_color(&stroke.color).ok_or_else(|| corrupt("stroke colour"))?),
                width: stroke.width,
                brush: Brush {
                    engine: match stroke.brush.engine {
                        EngineDto::Line => BrushEngine::Line,
                        EngineDto::Airbrush => BrushEngine::Airbrush,
                        EngineDto::Spray => BrushEngine::Spray,
                        EngineDto::Pixel => BrushEngine::Pixel,
                    },
                    tip: match &stroke.brush.tip {
                        TipDto::Round => TipShape::Round,
                        TipDto::Square => TipShape::Square,
                        TipDto::Image(tip) => TipShape::Image {
                            asset: AssetId(
                                parse_hex::<32>(&tip.image)
                                    .ok_or_else(|| corrupt("brush tip image id"))?,
                            ),
                            angle: tip.angle,
                            follow: tip.follow,
                        },
                    },
                    opacity: stroke.brush.opacity,
                    flow: stroke.brush.flow,
                    hardness: stroke.brush.hardness,
                    spacing: stroke.brush.spacing,
                    scatter: stroke.brush.scatter,
                    particle_size: stroke.brush.particle_size,
                    density: stroke.brush.density,
                    size_dynamics: stroke.brush.size_dynamics,
                    opacity_dynamics: stroke.brush.opacity_dynamics,
                    size_jitter: stroke.brush.size_jitter,
                    animated_jitter: stroke.brush.animated_jitter,
                    wobble_scale: stroke.brush.wobble_scale,
                    antialias: stroke.brush.antialias,
                    fade: stroke.brush.fade,
                    taper_start: stroke.brush.taper_start,
                    taper_end: stroke.brush.taper_end,
                },
                seed: u64::from_be_bytes(seed),
            };
            if store.strokes.insert(id, value).is_some() {
                return Err(corrupt(format!("stroke {} appears twice", stroke.id)));
            }
        }
        let mut masks = parse_masks(&self.read(MASKS, limits::MASKS_BYTES)?, dto.masks.len())
            .ok_or_else(|| corrupt("mask bits do not match the masks"))?;
        for mask in &dto.masks {
            let value = masks
                .remove(&mask.id)
                .ok_or_else(|| corrupt(format!("mask {} has no bits", mask.id)))?;
            if store.masks.insert(MaskId(mask.id), value).is_some() {
                return Err(corrupt(format!("mask {} appears twice", mask.id)));
            }
        }
        for image in &dto.images {
            let id = parse_hex::<32>(&image.id).ok_or_else(|| corrupt("image id"))?;
            let png = self.read(&image_entry(&image.id), store::limits::BYTES)?;
            if <[u8; 32]>::from(Sha256::digest(&png)) != id {
                return Err(corrupt(format!(
                    "image {} does not match its name",
                    image.id
                )));
            }
            if !draws_as(&png, image.size) {
                return Err(corrupt(format!(
                    "image {} is not an 8-bit RGBA PNG of its size",
                    image.id
                )));
            }
            let value = Asset {
                size: image.size,
                png: png.into(),
            };
            if store.assets.insert(AssetId(id), value).is_some() {
                return Err(corrupt(format!("image {} appears twice", image.id)));
            }
        }
        Ok(store)
    }
}

fn known_name(name: &str) -> bool {
    [MANIFEST, DOCUMENT, STROKES, MASKS].contains(&name)
        || name
            .strip_prefix("images/")
            .and_then(|rest| rest.strip_suffix(".png"))
            .is_some_and(|hex| parse_hex::<32>(hex).is_some())
}

/// Reads the shared header and returns the record count and the rest.
fn header(bytes: &[u8], magic: [u8; 4]) -> Option<(usize, &[u8])> {
    let rest = bytes.strip_prefix(&magic)?;
    let [v0, v1, f0, f1, c0, c1, c2, c3] = *rest.first_chunk::<8>()?;
    let version = u16::from_le_bytes([v0, v1]);
    let flags = u16::from_le_bytes([f0, f1]);
    let count = u32::from_le_bytes([c0, c1, c2, c3]) as usize;
    (version == BINARY_VERSION && flags == 0).then(|| (count, &rest[8..]))
}

/// Takes a little-endian u32 or i32 off the front.
fn take_u32(bytes: &mut &[u8]) -> Option<u32> {
    let (value, rest) = bytes.split_first_chunk::<4>()?;
    *bytes = rest;
    Some(u32::from_le_bytes(*value))
}

/// `expected` records in strictly increasing id order, covering the entry
/// exactly.
fn parse_strokes(bytes: &[u8], expected: usize) -> Option<BTreeMap<u32, Vec<Point>>> {
    let (count, mut rest) = header(bytes, STROKE_MAGIC)?;
    if count != expected {
        return None;
    }
    let mut strokes = BTreeMap::new();
    for _ in 0..count {
        let id = take_u32(&mut rest)?;
        let points = take_u32(&mut rest)? as usize;
        let length = points.checked_mul(12)?;
        if length > rest.len()
            || strokes
                .last_key_value()
                .is_some_and(|(last, _)| *last >= id)
        {
            return None;
        }
        let (data, after) = rest.split_at(length);
        rest = after;
        let (chunks, _) = data.as_chunks::<12>();
        let parsed = chunks
            .iter()
            .map(|point| {
                let [x, y, pressure] = [0, 4, 8].map(|at| {
                    f32::from_le_bytes([point[at], point[at + 1], point[at + 2], point[at + 3]])
                });
                Point { x, y, pressure }
            })
            .collect();
        strokes.insert(id, parsed);
    }
    rest.is_empty().then_some(strokes)
}

/// `expected` records in strictly increasing id order, each inside the
/// largest canvas, covering the entry exactly.
fn parse_masks(bytes: &[u8], expected: usize) -> Option<BTreeMap<u32, Mask>> {
    let (count, mut rest) = header(bytes, MASK_MAGIC)?;
    if count != expected {
        return None;
    }
    let mut masks = BTreeMap::new();
    for _ in 0..count {
        let id = take_u32(&mut rest)?;
        let mut bounds = [0i32; 4];
        for value in &mut bounds {
            *value = take_u32(&mut rest)? as i32;
        }
        let [_, _, width, height] = bounds;
        if !store::mask_bounds_valid(bounds)
            || masks.last_key_value().is_some_and(|(last, _)| *last >= id)
        {
            return None;
        }
        let length = height as usize * Mask::row_bytes(width);
        if length > rest.len() {
            return None;
        }
        let (bits, after) = rest.split_at(length);
        rest = after;
        masks.insert(
            id,
            Mask {
                bounds,
                bits: Arc::from(bits),
            },
        );
    }
    rest.is_empty().then_some(masks)
}

fn wobble(dto: &WobbleDto) -> Wobble {
    Wobble {
        image: dto.image.map(Into::into),
        amount: dto.amount,
        motion: Motion {
            style: match dto.style {
                MotionStyleDto::Classic => MotionStyle::Classic,
                MotionStyleDto::Smooth => MotionStyle::Smooth,
                MotionStyleDto::Stepped => MotionStyle::Stepped,
            },
            poses: dto.poses,
            classic_poses: dto.classic_poses,
            detail: dto.detail,
            linked: dto.linked,
            randomness: dto.randomness,
            broken: dto.broken,
            break_amount: dto.break_amount,
            break_range: dto.break_range,
        },
    }
}

fn blend(dto: BlendDto) -> Blend {
    match dto {
        BlendDto::Normal => Blend::Normal,
        BlendDto::Darken => Blend::Darken,
        BlendDto::Multiply => Blend::Multiply,
        BlendDto::ColorBurn => Blend::ColorBurn,
        BlendDto::LinearBurn => Blend::LinearBurn,
        BlendDto::Lighten => Blend::Lighten,
        BlendDto::Screen => Blend::Screen,
        BlendDto::ColorDodge => Blend::ColorDodge,
        BlendDto::Add => Blend::Add,
        BlendDto::AddGlow => Blend::AddGlow,
        BlendDto::Overlay => Blend::Overlay,
        BlendDto::SoftLight => Blend::SoftLight,
        BlendDto::HardLight => Blend::HardLight,
        BlendDto::Hue => Blend::Hue,
        BlendDto::Saturation => Blend::Saturation,
        BlendDto::Color => Blend::Color,
        BlendDto::Luminosity => Blend::Luminosity,
        BlendDto::Through => Blend::Through,
    }
}

fn sampling(dto: SamplingDto) -> Sampling {
    match dto {
        SamplingDto::Nearest => Sampling::Nearest,
        SamplingDto::Smooth => Sampling::Smooth,
    }
}

fn keys(dto: Option<&KeysDto>) -> Keys {
    dto.map_or_else(Keys::default, |dto| Keys {
        pivot: dto.pivot,
        keys: dto
            .keys
            .iter()
            .map(|key| Key {
                frame: key.frame,
                pose: Pose {
                    offset: key.offset,
                    rotation: key.rotation,
                    scale: key.scale,
                    flip: key.flip,
                    opacity: key.opacity,
                },
                ease: match key.ease {
                    EaseDto::Linear => Ease::Linear,
                    EaseDto::Smooth => Ease::Smooth,
                    EaseDto::Hold => Ease::Hold,
                },
            })
            .collect(),
    })
}

fn outline(dto: &OutlineDto) -> Result<Outline, ReadError> {
    Ok(Outline {
        width: dto.width,
        color: Rgba8(parse_color(&dto.color).ok_or_else(|| corrupt("outline colour"))?),
    })
}

fn layer(dto: &LayerDto) -> Result<Layer, ReadError> {
    let kind = match (&dto.paint, &dto.group, &dto.filter) {
        (Some(paint), None, None) => LayerKind::Paint(PaintLayer {
            ops: paint.ops.iter().map(op).collect::<Result<_, _>>()?,
            layer_color: paint.layer_color,
            outline: paint.outline.as_ref().map(outline).transpose()?,
            opacity: paint.opacity,
            blend: blend(paint.blend),
            clip_to_below: paint.clip_to_below,
            wobble: paint.wobble.as_ref().map(wobble),
            initial_size: paint.initial_size,
            keys: keys(paint.keys.as_ref()),
        }),
        (None, Some(group), None) => LayerKind::Group(Group {
            opacity: group.opacity,
            blend: blend(group.blend),
            clip_to_below: group.clip_to_below,
            children: group.children.iter().map(layer).collect::<Result<_, _>>()?,
            keys: keys(group.keys.as_ref()),
            cels: group.cels.as_ref().map(|cels| {
                cels.iter()
                    .map(|exposure| Exposure {
                        frame: exposure.frame,
                        cel: exposure.cel.map(LayerId),
                    })
                    .collect()
            }),
        }),
        (None, None, Some(filter)) => LayerKind::Filter(self::filter(filter)?),
        _ => {
            return Err(corrupt(format!(
                "layer {} must be one of paint, group and filter",
                dto.id
            )));
        }
    };
    let mask = dto
        .mask
        .as_ref()
        .map(|m| {
            Ok::<_, ReadError>(ugu_core::document::LayerMask {
                enabled: m.enabled,
                inverted: m.inverted,
                reveal_all: m.reveal_all,
                initial_size: m.initial_size,
                ops: m.ops.iter().map(op).collect::<Result<_, _>>()?,
            })
        })
        .transpose()?;
    Ok(Layer {
        id: LayerId(dto.id),
        name: dto.name.clone(),
        visible: dto.visible,
        reference: dto.reference,
        locked: dto.locked,
        mask,
        kind,
    })
}

fn filter(dto: &FilterDto) -> Result<FilterLayer, ReadError> {
    let color = |hex: &str| {
        parse_color(hex)
            .map(Rgba8)
            .ok_or_else(|| corrupt("filter colour"))
    };
    let effect = match (
        &dto.gradient_map,
        &dto.screentone,
        &dto.hue_saturation,
        &dto.brightness_contrast,
        &dto.level_correction,
        &dto.tone_curve,
        &dto.color_balance,
        &dto.gaussian_blur,
    ) {
        (Some(map), None, None, None, None, None, None, None) => Effect::GradientMap {
            gradient: gradient(&map.stops)?,
            quantize: quantize(map.quantize),
            dither: match map.dither {
                DitherDto::None => Dither::None,
                DitherDto::Checker => Dither::Checker,
                DitherDto::Lines => Dither::Lines,
                DitherDto::Diagonal => Dither::Diagonal,
                DitherDto::Crosshatch => Dither::Crosshatch,
                DitherDto::Halftone => Dither::Halftone,
                DitherDto::Bayer2 => Dither::Bayer2,
                DitherDto::Bayer4 => Dither::Bayer4,
                DitherDto::Bayer8 => Dither::Bayer8,
            },
        },
        (None, Some(tone), None, None, None, None, None, None) => Effect::Screentone(Screentone {
            shape: match tone.shape {
                ToneShapeDto::Dot => ToneShape::Dot,
                ToneShapeDto::Square => ToneShape::Square,
                ToneShapeDto::Line => ToneShape::Line,
                ToneShapeDto::Cross => ToneShape::Cross,
                ToneShapeDto::Bayer => ToneShape::Bayer,
            },
            size: tone.size,
            angle: tone.angle,
            ink: color(&tone.ink)?,
            paper: tone.paper.as_deref().map(color).transpose()?,
        }),
        (None, None, Some(hsl), None, None, None, None, None) => {
            Effect::HueSaturation(HueSaturation {
                hue: hsl.hue,
                saturation: hsl.saturation,
                luminosity: hsl.luminosity,
            })
        }
        (None, None, None, Some(bc), None, None, None, None) => {
            Effect::BrightnessContrast(BrightnessContrast {
                brightness: bc.brightness,
                contrast: bc.contrast,
            })
        }
        (None, None, None, None, Some(lv), None, None, None) => {
            Effect::LevelCorrection(LevelCorrection {
                in_black: lv.in_black,
                in_white: lv.in_white,
                gamma: lv.gamma,
                out_black: lv.out_black,
                out_white: lv.out_white,
            })
        }
        (None, None, None, None, None, Some(tc), None, None) => Effect::ToneCurve(ToneCurve {
            master: tc.master.clone(),
            red: tc.red.clone(),
            green: tc.green.clone(),
            blue: tc.blue.clone(),
        }),
        (None, None, None, None, None, None, Some(cb), None) => {
            Effect::ColorBalance(ColorBalance {
                shadows: cb.shadows,
                midtones: cb.midtones,
                highlights: cb.highlights,
                preserve_luminosity: cb.preserve_luminosity,
            })
        }
        (None, None, None, None, None, None, None, Some(blur)) => Effect::GaussianBlur {
            radius: blur.radius,
        },
        _ => {
            return Err(corrupt("a filter must specify exactly one effect"));
        }
    };
    Ok(FilterLayer {
        opacity: dto.opacity,
        blend: blend(dto.blend),
        clip_to_below: dto.clip_to_below,
        keys: keys(dto.keys.as_ref()),
        effect,
    })
}

fn gradient(stops: &[StopDto]) -> Result<Gradient, ReadError> {
    Ok(Gradient {
        stops: stops
            .iter()
            .map(|stop| {
                Ok(Stop {
                    at: stop.at,
                    color: Rgba8(
                        parse_color(&stop.color).ok_or_else(|| corrupt("gradient colour"))?,
                    ),
                })
            })
            .collect::<Result<_, ReadError>>()?,
    })
}

fn quantize(dto: QuantizeDto) -> Quantize {
    match dto {
        QuantizeDto::Smooth => Quantize::Smooth,
        QuantizeDto::Overall(levels) => Quantize::Overall(levels),
        QuantizeDto::PerSegment(steps) => Quantize::PerSegment(steps),
    }
}

fn spread(dto: SpreadDto) -> Spread {
    match dto {
        SpreadDto::None => Spread::Ordered(Dither::None),
        SpreadDto::Checker => Spread::Ordered(Dither::Checker),
        SpreadDto::Lines => Spread::Ordered(Dither::Lines),
        SpreadDto::Diagonal => Spread::Ordered(Dither::Diagonal),
        SpreadDto::Crosshatch => Spread::Ordered(Dither::Crosshatch),
        SpreadDto::Halftone => Spread::Ordered(Dither::Halftone),
        SpreadDto::Bayer2 => Spread::Ordered(Dither::Bayer2),
        SpreadDto::Bayer4 => Spread::Ordered(Dither::Bayer4),
        SpreadDto::Bayer8 => Spread::Ordered(Dither::Bayer8),
        SpreadDto::FloydSteinberg => Spread::FloydSteinberg,
        SpreadDto::Atkinson => Spread::Atkinson,
    }
}

fn op(dto: &OpDto) -> Result<Op, ReadError> {
    let clip = |mask: &Option<u32>| mask.map(MaskId);
    Ok(match dto {
        OpDto::AlphaLock { enabled } => Op::AlphaLock(*enabled),
        OpDto::Gradient {
            shape,
            from,
            to,
            stops,
            quantize: banding,
            dither,
            clip: mask,
        } => Op::Gradient {
            fill: Box::new(GradientFill {
                gradient: gradient(stops)?,
                shape: match shape {
                    ShapeDto::Linear => Shape::Linear,
                    ShapeDto::Radial => Shape::Radial,
                },
                from: *from,
                to: *to,
                quantize: quantize(*banding),
                spread: spread(*dither),
            }),
            clip: clip(mask),
        },
        OpDto::Paint { stroke, clip: mask } => Op::Paint {
            stroke: StrokeId(*stroke),
            clip: clip(mask),
        },
        OpDto::Erase { stroke, clip: mask } => Op::Erase {
            stroke: StrokeId(*stroke),
            clip: clip(mask),
        },
        OpDto::Blend {
            stroke,
            clip: mask,
            mode,
            strength,
            stretch,
        } => Op::Blend {
            stroke: StrokeId(*stroke),
            clip: clip(mask),
            mode: match mode {
                BlendBrushModeDto::Mix => BlendBrushMode::Mix,
                BlendBrushModeDto::Blur => BlendBrushMode::Blur,
                BlendBrushModeDto::Smear => BlendBrushMode::Smear,
            },
            strength: *strength,
            stretch: *stretch,
        },
        OpDto::Fill {
            coverage,
            color,
            antialias,
            clip: mask,
            behind,
            pattern: tile,
            follow,
        } => Op::Fill {
            follow: follow.as_ref().map(|kind| match kind {
                FillMotionDto::Ranges { marked, ink } => ugu_core::ops::FillMotion::Ranges {
                    marked: *marked,
                    ink: ink
                        .iter()
                        .map(|&(id, start, end, last_seed)| ugu_core::ops::InkRange {
                            layer: id.map(ugu_core::document::LayerId),
                            start,
                            end,
                            last_seed,
                        })
                        .collect(),
                },
                FillMotionDto::Sources { marked, seeds } => {
                    let mut sorted = seeds.clone();
                    sorted.sort_unstable();
                    sorted.dedup();
                    ugu_core::ops::FillMotion::Sources {
                        marked: *marked,
                        seeds: sorted.into(),
                    }
                }
                FillMotionDto::Outline => ugu_core::ops::FillMotion::Outline,
                FillMotionDto::Current => ugu_core::ops::FillMotion::Current,
                FillMotionDto::Marked => ugu_core::ops::FillMotion::Marked,
                FillMotionDto::Visible => ugu_core::ops::FillMotion::Visible,
            }),
            pattern: tile.as_ref().map(pattern).transpose()?,
            coverage: MaskId(*coverage),
            color: Rgba8(parse_color(color).ok_or_else(|| corrupt("fill colour"))?),
            antialias: *antialias,
            clip: clip(mask),
            behind: *behind,
        },
        OpDto::Image {
            image,
            transform,
            sampling: how,
        } => Op::PlaceImage {
            asset: AssetId(parse_hex::<32>(image).ok_or_else(|| corrupt("image id"))?),
            transform: finite(transform)?,
            sampling: sampling(*how),
        },
        OpDto::TransformSelection {
            mask,
            transform,
            sampling: how,
            keep_source,
        } => Op::TransformSelection {
            mask: MaskId(*mask),
            transform: finite(transform)?,
            sampling: sampling(*how),
            keep_source: *keep_source,
        },
        OpDto::FreeTransform {
            mask,
            corners,
            sampling: how,
            keep_source,
        } => Op::FreeTransform {
            mask: MaskId(*mask),
            corners: *corners,
            sampling: sampling(*how),
            keep_source: *keep_source,
        },
        OpDto::ClearSelection { mask } => Op::ClearSelection {
            mask: MaskId(*mask),
        },
        OpDto::Crop { offset, size } => Op::Crop {
            offset: *offset,
            size: *size,
        },
        OpDto::Resample {
            size,
            sampling: how,
        } => Op::Resample {
            size: *size,
            sampling: sampling(*how),
        },
        OpDto::OrientCanvas { orientation } => Op::OrientCanvas(match orientation {
            OrientationDto::FlipHorizontal => ugu_core::ops::Orientation::FlipHorizontal,
            OrientationDto::FlipVertical => ugu_core::ops::Orientation::FlipVertical,
            OrientationDto::RotateCw90 => ugu_core::ops::Orientation::RotateCw90,
            OrientationDto::RotateCcw90 => ugu_core::ops::Orientation::RotateCcw90,
            OrientationDto::Rotate180 => ugu_core::ops::Orientation::Rotate180,
        }),
        OpDto::Isolated {
            opacity,
            wobble: w,
            ops,
        } => Op::Isolated(Box::new(Section {
            ops: ops.iter().map(op).collect::<Result<_, _>>()?,
            opacity: *opacity,
            wobble: w.as_ref().map(wobble),
        })),
    })
}

fn finite(transform: &[f64; 6]) -> Result<Affine, ReadError> {
    if transform.iter().all(|value| value.is_finite()) {
        Ok(Affine(*transform))
    } else {
        Err(corrupt("transform is not finite"))
    }
}
