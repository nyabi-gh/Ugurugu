// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Writes a document as `.ugurugu`.
//!
//! The output depends only on the document: entries come in a fixed order
//! with a fixed timestamp, and stored data is written in id order. Only data
//! that operations refer to is written; the rest is kept in memory for undo.

use std::collections::BTreeSet;
use std::io::{self, Seek, Write};

use ugu_core::document::{Document, FilterLayer, Layer, LayerId, LayerKind};
use ugu_core::filter::{Dither, Effect, Quantize, ToneShape};
use ugu_core::gradient::{Shape, Spread};
use ugu_core::keys::{Ease, Keys};
use ugu_core::ops::{
    AssetId, Blend, BlendBrushMode, MaskId, MotionStyle, Op, Sampling, StrokeId, Wobble,
};
use ugu_core::pattern::Pattern;
use ugu_core::store::{BrushEngine, Mask, Point, Store, TipShape};
use zip::CompressionMethod;
use zip::write::{SimpleFileOptions, ZipWriter};

use crate::format::*;
use crate::read::limits;

#[derive(Debug)]
pub enum WriteError {
    Io(std::io::Error),
    Zip(zip::result::ZipError),
    Json(serde_json::Error),
    TooLarge(String),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "cannot write the file: {error}"),
            Self::Zip(error) => write!(f, "cannot write the file: {error}"),
            Self::Json(error) => write!(f, "cannot encode the document: {error}"),
            Self::TooLarge(what) => write!(f, "the document is too large: {what}"),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<std::io::Error> for WriteError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<zip::result::ZipError> for WriteError {
    fn from(error: zip::result::ZipError) -> Self {
        Self::Zip(error)
    }
}

/// The features `document` uses that older readers lack.
fn required(document: &Document, used: &Used) -> Vec<String> {
    let (keyed, folders) = document.is_animated();
    let long = document.frames > ugu_core::document::limits::FRAMES_BEFORE_3_3;
    [
        (
            has_wobble(document, |w| w.motion.classic_poses.is_some()),
            CLASSIC_POSES_FEATURE,
        ),
        (
            has_wobble(document, |w| w.image.is_some()),
            IMAGE_WOBBLE_FEATURE,
        ),
        (used.alpha_lock, ALPHA_LOCK_FEATURE),
        (used.moving_fill, MOVING_FILL_FEATURE),
        (keyed, KEYS_FEATURE),
        (folders, CELS_FEATURE),
        (long, FRAMES_FEATURE),
        (document.fades(), KEY_OPACITY_FEATURE),
        (fills_behind(&document.layers), FILL_BEHIND_FEATURE),
        (
            used.strokes
                .iter()
                .any(|id| document.store.strokes[id].brush.fade > 0.0),
            BRUSH_FADE_FEATURE,
        ),
        (
            paint_has(&document.layers, |p| p.outline.is_some()),
            LAYER_OUTLINE_FEATURE,
        ),
        (
            paint_has(&document.layers, |p| p.layer_color.is_some()),
            LAYER_COLOR_FEATURE,
        ),
        (locks(&document.layers), LAYER_LOCK_FEATURE),
        (
            used.strokes
                .iter()
                .any(|id| document.store.strokes[id].brush.tip_image().is_some()),
            IMAGE_TIP_FEATURE,
        ),
        (filters(&document.layers), FILTER_LAYER_FEATURE),
        (gradients(&document.layers), GRADIENT_OP_FEATURE),
        (
            used.strokes
                .iter()
                .any(|id| document.store.strokes[id].pattern.is_some())
                || patterned_fills(&document.layers),
            PATTERN_FEATURE,
        ),
        (extended_blends(&document.layers), EXTENDED_BLEND_FEATURE),
        (extended_filters(&document.layers), EXTENDED_FILTER_FEATURE),
        (used.blend_stroke, BLEND_STROKE_FEATURE),
        (used.free_transform, FREE_TRANSFORM_FEATURE),
        (
            used.strokes.iter().any(|id| {
                let b = &document.store.strokes[id].brush;
                b.taper_start > 0.0 || b.taper_end > 0.0
            }),
            BRUSH_TAPER_FEATURE,
        ),
        (used.orient_canvas, ORIENT_CANVAS_FEATURE),
        (used.layer_mask, LAYER_MASK_FEATURE),
    ]
    .into_iter()
    .filter(|(used, _)| *used)
    .map(|(_, name)| name.to_owned())
    .collect()
}

fn has_wobble(document: &Document, custom: fn(Wobble) -> bool) -> bool {
    fn nested(ops: &[Op], custom: fn(Wobble) -> bool) -> bool {
        ops.iter().any(|op| matches!(op, Op::Isolated(section) if section.wobble.is_some_and(custom) || nested(&section.ops, custom)))
    }
    fn layers(items: &[Layer], custom: fn(Wobble) -> bool) -> bool {
        items.iter().any(|layer| {
            layer
                .mask
                .as_ref()
                .is_some_and(|mask| nested(&mask.ops, custom))
                || match &layer.kind {
                    LayerKind::Paint(paint) => {
                        paint.wobble.is_some_and(custom) || nested(&paint.ops, custom)
                    }
                    LayerKind::Group(group) => layers(&group.children, custom),
                    LayerKind::Filter(_) => false,
                }
        })
    }
    custom(document.wobble) || layers(&document.layers, custom)
}

/// Whether a layer in `layers`, inside groups too, is locked.
fn locks(layers: &[ugu_core::document::Layer]) -> bool {
    layers.iter().any(|layer| {
        layer.locked
            || match &layer.kind {
                LayerKind::Paint(_) | LayerKind::Filter(_) => false,
                LayerKind::Group(group) => locks(&group.children),
            }
    })
}

fn paint_has(
    layers: &[ugu_core::document::Layer],
    has: fn(&ugu_core::ops::PaintLayer) -> bool,
) -> bool {
    layers.iter().any(|layer| match &layer.kind {
        LayerKind::Paint(paint) => has(paint),
        LayerKind::Group(group) => paint_has(&group.children, has),
        LayerKind::Filter(_) => false,
    })
}

/// Whether a layer in `layers`, inside groups too, is a filter.
fn filters(layers: &[ugu_core::document::Layer]) -> bool {
    layers.iter().any(|layer| match &layer.kind {
        LayerKind::Paint(_) => false,
        LayerKind::Group(group) => filters(&group.children),
        LayerKind::Filter(_) => true,
    })
}

fn extended_blends(layers: &[ugu_core::document::Layer]) -> bool {
    layers.iter().any(|layer| {
        layer.blend().is_extended()
            || match &layer.kind {
                LayerKind::Group(group) => extended_blends(&group.children),
                LayerKind::Paint(_) | LayerKind::Filter(_) => false,
            }
    })
}

fn extended_filters(layers: &[ugu_core::document::Layer]) -> bool {
    layers.iter().any(|layer| match &layer.kind {
        LayerKind::Paint(_) => false,
        LayerKind::Group(group) => extended_filters(&group.children),
        LayerKind::Filter(filter) => filter.effect.is_extended(),
    })
}

/// Whether `layers`, inside groups and merged sections too, hold a
/// gradient.
fn gradients(layers: &[ugu_core::document::Layer]) -> bool {
    fn ops_gradient(ops: &[Op]) -> bool {
        ops.iter().any(|op| match op {
            Op::Gradient { .. } => true,
            Op::Isolated(section) => ops_gradient(&section.ops),
            _ => false,
        })
    }
    layers.iter().any(|layer| match &layer.kind {
        LayerKind::Paint(paint) => ops_gradient(&paint.ops),
        LayerKind::Group(group) => gradients(&group.children),
        LayerKind::Filter(_) => false,
    })
}

/// Whether `layers`, inside groups and merged sections too, hold a fill
/// with a pattern.
fn patterned_fills(layers: &[ugu_core::document::Layer]) -> bool {
    fn ops_patterned(ops: &[Op]) -> bool {
        ops.iter().any(|op| match op {
            Op::Fill { pattern, .. } => pattern.is_some(),
            Op::Isolated(section) => ops_patterned(&section.ops),
            _ => false,
        })
    }
    layers.iter().any(|layer| match &layer.kind {
        LayerKind::Paint(paint) => ops_patterned(&paint.ops),
        LayerKind::Group(group) => patterned_fills(&group.children),
        LayerKind::Filter(_) => false,
    })
}

fn pattern(pattern: Pattern) -> PatternDto {
    PatternDto {
        width: pattern.width,
        height: pattern.height,
        rows: pattern.rows[..usize::from(pattern.height)].to_vec(),
    }
}

/// Whether a fill in `layers`, inside groups and merged sections too, is
/// laid behind.
fn fills_behind(layers: &[ugu_core::document::Layer]) -> bool {
    fn ops_behind(ops: &[Op]) -> bool {
        ops.iter().any(|op| match op {
            Op::Fill { behind, .. } => *behind,
            Op::Isolated(section) => ops_behind(&section.ops),
            _ => false,
        })
    }
    layers.iter().any(|layer| match &layer.kind {
        ugu_core::document::LayerKind::Paint(paint) => ops_behind(&paint.ops),
        ugu_core::document::LayerKind::Group(group) => fills_behind(&group.children),
        ugu_core::document::LayerKind::Filter(_) => false,
    })
}

fn keys(keys: &Keys) -> Option<KeysDto> {
    (!keys.is_empty()).then(|| KeysDto {
        pivot: keys.pivot,
        keys: keys
            .keys
            .iter()
            .map(|key| KeyDto {
                frame: key.frame,
                offset: key.pose.offset,
                rotation: key.pose.rotation,
                scale: key.pose.scale,
                flip: key.pose.flip,
                opacity: key.pose.opacity,
                ease: match key.ease {
                    Ease::Linear => EaseDto::Linear,
                    Ease::Smooth => EaseDto::Smooth,
                    Ease::Hold => EaseDto::Hold,
                },
            })
            .collect(),
    })
}

/// Stop serialization at the reader's limit rather than allocating the
/// whole JSON only to reject it.
struct LimitedJson {
    bytes: Vec<u8>,
    limit: u64,
}

impl Write for LimitedJson {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.limit - self.bytes.len() as u64 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.bytes.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn json_bytes(
    name: &str,
    value: &impl serde::Serialize,
    limit: u64,
) -> Result<Vec<u8>, WriteError> {
    let mut out = LimitedJson {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut out, value).map_err(|error| {
        if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
            WriteError::TooLarge(name.to_owned())
        } else {
            WriteError::Json(error)
        }
    })?;
    Ok(out.bytes)
}

fn add_bytes(total: u64, bytes: u64, limit: u64, name: &str) -> Result<u64, WriteError> {
    total
        .checked_add(bytes)
        .filter(|&sum| sum <= limit)
        .ok_or_else(|| WriteError::TooLarge(name.to_owned()))
}

/// Writes `document` to `out` and returns `out`. `document_id` names the
/// document across saves, for recovery.
pub fn write<W: Write + Seek>(
    document: &Document,
    document_id: [u8; 16],
    out: W,
) -> Result<W, WriteError> {
    write_with(document, document_id, None, out)
}

/// [`write`] with the layer being edited, to choose again when opened.
pub fn write_with<W: Write + Seek>(
    document: &Document,
    document_id: [u8; 16],
    active_layer: Option<LayerId>,
    out: W,
) -> Result<W, WriteError> {
    let mut used = Used::default();
    used.layers(&document.layers);
    used.tips(&document.store);
    for (count, limit, what) in [
        (used.strokes.len(), limits::STROKES, "strokes"),
        (used.masks.len(), limits::MASKS, "masks"),
        (used.assets.len(), limits::IMAGES, "images"),
        (4 + used.assets.len(), limits::ENTRIES, "entries"),
    ] {
        if count > limit {
            return Err(WriteError::TooLarge(format!("{count} {what}")));
        }
    }
    // Shared seed lists are copied into the DTO once per fill. Even a
    // one-digit seed needs two bytes with its separator or closing bracket.
    if used.seeds > limits::DOCUMENT_BYTES / 2 {
        return Err(WriteError::TooLarge(DOCUMENT.to_owned()));
    }

    let manifest = Manifest {
        format: FORMAT.to_owned(),
        schema: SCHEMA,
        render_revision: RENDER_REVISION,
        document_id: hex(&document_id),
        required: required(document, &used),
    };
    let dto = DocumentDto {
        canvas: document.canvas,
        background: color_hex(document.background.0),
        frames: document.frames,
        frames_per_second: document.frames_per_second,
        wobble: wobble(document.wobble),
        pixel: document.pixel,
        layers: document.layers.iter().map(layer).collect(),
        strokes: used
            .strokes
            .iter()
            .map(|id| {
                let stroke = &document.store.strokes[id];
                StrokeDto {
                    id: id.0,
                    color: color_hex(stroke.color.0),
                    width: stroke.width,
                    brush: BrushDto {
                        engine: match stroke.brush.engine {
                            BrushEngine::Line => EngineDto::Line,
                            BrushEngine::Airbrush => EngineDto::Airbrush,
                            BrushEngine::Spray => EngineDto::Spray,
                            BrushEngine::Pixel => EngineDto::Pixel,
                        },
                        tip: match stroke.brush.tip {
                            TipShape::Round => TipDto::Round,
                            TipShape::Square => TipDto::Square,
                            TipShape::Image {
                                asset,
                                angle,
                                follow,
                            } => TipDto::Image(ImageTipDto {
                                image: hex(&asset.0),
                                angle,
                                follow,
                            }),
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
                    seed: format!("{:016x}", stroke.seed),
                    pattern: stroke.pattern.map(pattern),
                }
            })
            .collect(),
        masks: used.masks.iter().map(|id| MaskDto { id: id.0 }).collect(),
        images: used
            .assets
            .iter()
            .map(|id| ImageDto {
                id: hex(&id.0),
                size: document.store.assets[id].size,
            })
            .collect(),
        active_layer: active_layer.map(|id| id.0),
    };

    let manifest = json_bytes(MANIFEST, &manifest, limits::MANIFEST_BYTES)?;
    let json = json_bytes(DOCUMENT, &dto, limits::DOCUMENT_BYTES)?;
    drop(dto);
    // Count the binary headers and records before allocating either entry.
    let strokes = used.strokes.iter().try_fold(12, |bytes, id| {
        let points = document.store.strokes[id].points.len() as u64;
        add_bytes(bytes, 8 + 12 * points, limits::STROKES_BYTES, STROKES)
    })?;
    let masks = used.masks.iter().try_fold(12, |bytes, id| {
        let bits = document.store.masks[id].bits.len() as u64;
        add_bytes(bytes, 20 + bits, limits::MASKS_BYTES, MASKS)
    })?;
    let mut total = 0;
    for bytes in [manifest.len() as u64, json.len() as u64, strokes, masks] {
        total = add_bytes(total, bytes, limits::TOTAL_BYTES, "uncompressed entries")?;
    }
    for id in &used.assets {
        let bytes = document.store.assets[id].png.len() as u64;
        if bytes > ugu_core::store::limits::BYTES {
            return Err(WriteError::TooLarge(image_entry(&hex(&id.0))));
        }
        total = add_bytes(total, bytes, limits::TOTAL_BYTES, "uncompressed entries")?;
    }

    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // PNG is already compressed.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut zip = ZipWriter::new(out);
    zip.start_file(MANIFEST, deflated)?;
    zip.write_all(&manifest)?;
    zip.start_file(DOCUMENT, deflated)?;
    zip.write_all(&json)?;
    drop(json);
    zip.start_file(STROKES, deflated)?;
    zip.write_all(&strokes_bytes(
        used.strokes
            .iter()
            .map(|id| (*id, &*document.store.strokes[id].points)),
    ))?;
    zip.start_file(MASKS, deflated)?;
    zip.write_all(&masks_bytes(
        used.masks.iter().map(|id| (*id, &document.store.masks[id])),
    ))?;
    for id in &used.assets {
        zip.start_file(image_entry(&hex(&id.0)), stored)?;
        zip.write_all(&document.store.assets[id].png)?;
    }
    Ok(zip.finish()?)
}

fn header(magic: [u8; 4], count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&magic);
    bytes.extend_from_slice(&BINARY_VERSION.to_le_bytes());
    bytes.extend_from_slice(&0u16.to_le_bytes());
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    bytes
}

/// `"UGS\0"`, version, flags, stroke count, then for each stroke in id
/// order its id, point count and x, y, pressure per point; little-endian.
pub fn strokes_bytes<'a>(
    strokes: impl ExactSizeIterator<Item = (StrokeId, &'a [Point])>,
) -> Vec<u8> {
    let mut bytes = header(STROKE_MAGIC, strokes.len());
    for (id, points) in strokes {
        bytes.extend_from_slice(&id.0.to_le_bytes());
        bytes.extend_from_slice(&(points.len() as u32).to_le_bytes());
        for point in points {
            bytes.extend_from_slice(&point.x.to_le_bytes());
            bytes.extend_from_slice(&point.y.to_le_bytes());
            bytes.extend_from_slice(&point.pressure.to_le_bytes());
        }
    }
    bytes
}

/// `"UGM\0"`, version, flags, mask count, then for each mask in id order
/// its id, left, top, width, height and rows of bits (the leftmost pixel in
/// the highest bit, each row padded to whole bytes); little-endian.
pub fn masks_bytes<'a>(masks: impl ExactSizeIterator<Item = (MaskId, &'a Mask)>) -> Vec<u8> {
    let mut bytes = header(MASK_MAGIC, masks.len());
    for (id, mask) in masks {
        bytes.extend_from_slice(&id.0.to_le_bytes());
        for value in mask.bounds {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&mask.bits);
    }
    bytes
}

#[derive(Default)]
struct Used {
    alpha_lock: bool,
    moving_fill: bool,
    seeds: u64,
    blend_stroke: bool,
    free_transform: bool,
    orient_canvas: bool,
    layer_mask: bool,
    strokes: BTreeSet<StrokeId>,
    masks: BTreeSet<MaskId>,
    assets: BTreeSet<AssetId>,
}

impl Used {
    /// The images the tips of the strokes used are.
    fn tips(&mut self, store: &Store) {
        let tips = self
            .strokes
            .iter()
            .filter_map(|id| store.strokes[id].brush.tip_image());
        self.assets.extend(tips);
    }

    fn layers(&mut self, layers: &[Layer]) {
        for layer in layers {
            if let Some(mask) = &layer.mask {
                self.layer_mask = true;
                self.ops(&mask.ops);
            }
            match &layer.kind {
                LayerKind::Paint(paint) => self.ops(&paint.ops),
                LayerKind::Group(group) => self.layers(&group.children),
                LayerKind::Filter(_) => {}
            }
        }
    }

    fn ops(&mut self, ops: &[Op]) {
        for op in ops {
            match op {
                Op::AlphaLock(_) => self.alpha_lock = true,
                Op::Paint { stroke, clip } | Op::Erase { stroke, clip } => {
                    self.strokes.insert(*stroke);
                    self.masks.extend(clip);
                }
                Op::Blend { stroke, clip, .. } => {
                    self.blend_stroke = true;
                    self.strokes.insert(*stroke);
                    self.masks.extend(clip);
                }
                Op::Fill {
                    coverage,
                    clip,
                    follow,
                    ..
                } => {
                    self.moving_fill |= follow.is_some();
                    if let Some(ugu_core::ops::FillMotion::Sources { seeds, .. }) = follow {
                        self.seeds += seeds.len() as u64;
                    }
                    self.masks.insert(*coverage);
                    self.masks.extend(clip);
                }
                Op::Gradient { clip, .. } => self.masks.extend(clip),
                Op::PlaceImage { asset, .. } => {
                    self.assets.insert(*asset);
                }
                Op::TransformSelection { mask, .. } | Op::ClearSelection { mask } => {
                    self.masks.insert(*mask);
                }
                Op::FreeTransform { mask, .. } => {
                    self.free_transform = true;
                    self.masks.insert(*mask);
                }
                Op::Crop { .. } | Op::Resample { .. } => {}
                Op::OrientCanvas(_) => self.orient_canvas = true,
                Op::Isolated(section) => self.ops(&section.ops),
            }
        }
    }
}

fn wobble(wobble: Wobble) -> WobbleDto {
    let motion = wobble.motion;
    WobbleDto {
        image: wobble.image.map(Into::into),
        amount: wobble.amount,
        style: match motion.style {
            MotionStyle::Classic => MotionStyleDto::Classic,
            MotionStyle::Smooth => MotionStyleDto::Smooth,
            MotionStyle::Stepped => MotionStyleDto::Stepped,
        },
        poses: motion.poses,
        classic_poses: motion.classic_poses,
        detail: motion.detail,
        linked: motion.linked,
        randomness: motion.randomness,
        broken: motion.broken,
        break_amount: motion.break_amount,
        break_range: motion.break_range,
    }
}

fn blend(blend: Blend) -> BlendDto {
    match blend {
        Blend::Normal => BlendDto::Normal,
        Blend::Darken => BlendDto::Darken,
        Blend::Multiply => BlendDto::Multiply,
        Blend::ColorBurn => BlendDto::ColorBurn,
        Blend::LinearBurn => BlendDto::LinearBurn,
        Blend::Lighten => BlendDto::Lighten,
        Blend::Screen => BlendDto::Screen,
        Blend::ColorDodge => BlendDto::ColorDodge,
        Blend::Add => BlendDto::Add,
        Blend::AddGlow => BlendDto::AddGlow,
        Blend::Overlay => BlendDto::Overlay,
        Blend::SoftLight => BlendDto::SoftLight,
        Blend::HardLight => BlendDto::HardLight,
        Blend::Hue => BlendDto::Hue,
        Blend::Saturation => BlendDto::Saturation,
        Blend::Color => BlendDto::Color,
        Blend::Luminosity => BlendDto::Luminosity,
        Blend::Through => BlendDto::Through,
    }
}

fn sampling(sampling: Sampling) -> SamplingDto {
    match sampling {
        Sampling::Nearest => SamplingDto::Nearest,
        Sampling::Smooth => SamplingDto::Smooth,
    }
}

fn layer(layer: &Layer) -> LayerDto {
    let mut dto = LayerDto {
        id: layer.id.0,
        name: layer.name.clone(),
        visible: layer.visible,
        reference: layer.reference,
        locked: layer.locked,
        mask: layer.mask.as_ref().map(|mask| LayerMaskDto {
            enabled: mask.enabled,
            inverted: mask.inverted,
            reveal_all: mask.reveal_all,
            initial_size: mask.initial_size,
            ops: mask.ops.iter().map(op).collect(),
        }),
        paint: None,
        group: None,
        filter: None,
    };
    match &layer.kind {
        LayerKind::Paint(paint) => {
            dto.paint = Some(PaintDto {
                opacity: paint.opacity,
                blend: blend(paint.blend),
                clip_to_below: paint.clip_to_below,
                wobble: paint.wobble.map(wobble),
                initial_size: paint.initial_size,
                ops: paint.ops.iter().map(op).collect(),
                keys: keys(&paint.keys),
                layer_color: paint.layer_color,
                outline: paint.outline.map(|outline| OutlineDto {
                    width: outline.width,
                    color: color_hex(outline.color.0),
                }),
            });
        }
        LayerKind::Group(group) => {
            dto.group = Some(GroupDto {
                opacity: group.opacity,
                blend: blend(group.blend),
                clip_to_below: group.clip_to_below,
                children: group.children.iter().map(self::layer).collect(),
                keys: keys(&group.keys),
                cels: group.cels.as_ref().map(|cels| {
                    cels.iter()
                        .map(|exposure| ExposureDto {
                            frame: exposure.frame,
                            cel: exposure.cel.map(|id| id.0),
                        })
                        .collect()
                }),
            });
        }
        LayerKind::Filter(own) => dto.filter = Some(filter(own)),
    }
    dto
}

fn filter(filter: &FilterLayer) -> FilterDto {
    let mut dto = FilterDto {
        opacity: filter.opacity,
        blend: blend(filter.blend),
        clip_to_below: filter.clip_to_below,
        keys: keys(&filter.keys),
        gradient_map: None,
        screentone: None,
        hue_saturation: None,
        brightness_contrast: None,
        level_correction: None,
        tone_curve: None,
        color_balance: None,
        gaussian_blur: None,
    };
    match &filter.effect {
        Effect::GradientMap {
            gradient,
            quantize,
            dither,
        } => {
            dto.gradient_map = Some(GradientMapDto {
                stops: stops(gradient),
                quantize: quantize_dto(*quantize),
                dither: match dither {
                    Dither::None => DitherDto::None,
                    Dither::Checker => DitherDto::Checker,
                    Dither::Lines => DitherDto::Lines,
                    Dither::Diagonal => DitherDto::Diagonal,
                    Dither::Crosshatch => DitherDto::Crosshatch,
                    Dither::Halftone => DitherDto::Halftone,
                    Dither::Bayer2 => DitherDto::Bayer2,
                    Dither::Bayer4 => DitherDto::Bayer4,
                    Dither::Bayer8 => DitherDto::Bayer8,
                },
            });
        }
        Effect::Screentone(tone) => {
            dto.screentone = Some(ScreentoneDto {
                shape: match tone.shape {
                    ToneShape::Dot => ToneShapeDto::Dot,
                    ToneShape::Square => ToneShapeDto::Square,
                    ToneShape::Line => ToneShapeDto::Line,
                    ToneShape::Cross => ToneShapeDto::Cross,
                    ToneShape::Bayer => ToneShapeDto::Bayer,
                },
                size: tone.size,
                angle: tone.angle,
                ink: color_hex(tone.ink.0),
                paper: tone.paper.map(|paper| color_hex(paper.0)),
            });
        }
        Effect::HueSaturation(hsl) => {
            dto.hue_saturation = Some(HueSaturationDto {
                hue: hsl.hue,
                saturation: hsl.saturation,
                luminosity: hsl.luminosity,
            });
        }
        Effect::BrightnessContrast(bc) => {
            dto.brightness_contrast = Some(BrightnessContrastDto {
                brightness: bc.brightness,
                contrast: bc.contrast,
            });
        }
        Effect::LevelCorrection(lv) => {
            dto.level_correction = Some(LevelCorrectionDto {
                in_black: lv.in_black,
                in_white: lv.in_white,
                gamma: lv.gamma,
                out_black: lv.out_black,
                out_white: lv.out_white,
            });
        }
        Effect::ToneCurve(tc) => {
            dto.tone_curve = Some(ToneCurveDto {
                master: tc.master.clone(),
                red: tc.red.clone(),
                green: tc.green.clone(),
                blue: tc.blue.clone(),
            });
        }
        Effect::ColorBalance(cb) => {
            dto.color_balance = Some(ColorBalanceDto {
                shadows: cb.shadows,
                midtones: cb.midtones,
                highlights: cb.highlights,
                preserve_luminosity: cb.preserve_luminosity,
            });
        }
        Effect::GaussianBlur { radius } => {
            dto.gaussian_blur = Some(GaussianBlurDto { radius: *radius });
        }
    }
    dto
}

fn stops(gradient: &ugu_core::filter::Gradient) -> Vec<StopDto> {
    gradient
        .stops
        .iter()
        .map(|stop| StopDto {
            at: stop.at,
            color: color_hex(stop.color.0),
        })
        .collect()
}

fn quantize_dto(quantize: Quantize) -> QuantizeDto {
    match quantize {
        Quantize::Smooth => QuantizeDto::Smooth,
        Quantize::Overall(levels) => QuantizeDto::Overall(levels),
        Quantize::PerSegment(steps) => QuantizeDto::PerSegment(steps),
    }
}

fn spread(spread: Spread) -> SpreadDto {
    match spread {
        Spread::Ordered(Dither::None) => SpreadDto::None,
        Spread::Ordered(Dither::Checker) => SpreadDto::Checker,
        Spread::Ordered(Dither::Lines) => SpreadDto::Lines,
        Spread::Ordered(Dither::Diagonal) => SpreadDto::Diagonal,
        Spread::Ordered(Dither::Crosshatch) => SpreadDto::Crosshatch,
        Spread::Ordered(Dither::Halftone) => SpreadDto::Halftone,
        Spread::Ordered(Dither::Bayer2) => SpreadDto::Bayer2,
        Spread::Ordered(Dither::Bayer4) => SpreadDto::Bayer4,
        Spread::Ordered(Dither::Bayer8) => SpreadDto::Bayer8,
        Spread::FloydSteinberg => SpreadDto::FloydSteinberg,
        Spread::Atkinson => SpreadDto::Atkinson,
    }
}

fn op(op: &Op) -> OpDto {
    match op {
        Op::AlphaLock(enabled) => OpDto::AlphaLock { enabled: *enabled },
        Op::Gradient { fill, clip } => OpDto::Gradient {
            shape: match fill.shape {
                Shape::Linear => ShapeDto::Linear,
                Shape::Radial => ShapeDto::Radial,
            },
            from: fill.from,
            to: fill.to,
            stops: stops(&fill.gradient),
            quantize: quantize_dto(fill.quantize),
            dither: spread(fill.spread),
            clip: clip.map(|mask| mask.0),
        },
        Op::Paint { stroke, clip } => OpDto::Paint {
            stroke: stroke.0,
            clip: clip.map(|mask| mask.0),
        },
        Op::Erase { stroke, clip } => OpDto::Erase {
            stroke: stroke.0,
            clip: clip.map(|mask| mask.0),
        },
        Op::Blend {
            stroke,
            clip,
            mode,
            strength,
            stretch,
        } => OpDto::Blend {
            stroke: stroke.0,
            clip: clip.map(|mask| mask.0),
            mode: match mode {
                BlendBrushMode::Mix => BlendBrushModeDto::Mix,
                BlendBrushMode::Blur => BlendBrushModeDto::Blur,
                BlendBrushMode::Smear => BlendBrushModeDto::Smear,
            },
            strength: *strength,
            stretch: *stretch,
        },
        Op::Fill {
            coverage,
            color,
            antialias,
            clip,
            behind,
            pattern: tile,
            follow,
        } => OpDto::Fill {
            follow: follow.as_ref().map(|kind| match kind {
                ugu_core::ops::FillMotion::Ranges { marked, ink } => FillMotionDto::Ranges {
                    marked: *marked,
                    ink: ink
                        .iter()
                        .map(|r| (r.layer.map(|id| id.0), r.start, r.end, r.last_seed))
                        .collect(),
                },
                ugu_core::ops::FillMotion::Sources { marked, seeds } => FillMotionDto::Sources {
                    marked: *marked,
                    seeds: seeds.to_vec(),
                },
                ugu_core::ops::FillMotion::Outline => FillMotionDto::Outline,
                ugu_core::ops::FillMotion::Current => FillMotionDto::Current,
                ugu_core::ops::FillMotion::Marked => FillMotionDto::Marked,
                ugu_core::ops::FillMotion::Visible => FillMotionDto::Visible,
            }),
            coverage: coverage.0,
            color: color_hex(color.0),
            antialias: *antialias,
            clip: clip.map(|mask| mask.0),
            behind: *behind,
            pattern: tile.map(pattern),
        },
        Op::PlaceImage {
            asset,
            transform,
            sampling: how,
        } => OpDto::Image {
            image: hex(&asset.0),
            transform: transform.0,
            sampling: sampling(*how),
        },
        Op::TransformSelection {
            mask,
            transform,
            sampling: how,
            keep_source,
        } => OpDto::TransformSelection {
            mask: mask.0,
            transform: transform.0,
            sampling: sampling(*how),
            keep_source: *keep_source,
        },
        Op::FreeTransform {
            mask,
            corners,
            sampling: how,
            keep_source,
        } => OpDto::FreeTransform {
            mask: mask.0,
            corners: *corners,
            sampling: sampling(*how),
            keep_source: *keep_source,
        },
        Op::ClearSelection { mask } => OpDto::ClearSelection { mask: mask.0 },
        Op::Crop { offset, size } => OpDto::Crop {
            offset: *offset,
            size: *size,
        },
        Op::Resample {
            size,
            sampling: how,
        } => OpDto::Resample {
            size: *size,
            sampling: sampling(*how),
        },
        Op::OrientCanvas(orientation) => OpDto::OrientCanvas {
            orientation: match orientation {
                ugu_core::ops::Orientation::FlipHorizontal => OrientationDto::FlipHorizontal,
                ugu_core::ops::Orientation::FlipVertical => OrientationDto::FlipVertical,
                ugu_core::ops::Orientation::RotateCw90 => OrientationDto::RotateCw90,
                ugu_core::ops::Orientation::RotateCcw90 => OrientationDto::RotateCcw90,
                ugu_core::ops::Orientation::Rotate180 => OrientationDto::Rotate180,
            },
        },
        Op::Isolated(section) => OpDto::Isolated {
            opacity: section.opacity,
            wobble: section.wobble.map(wobble),
            ops: section.ops.iter().map(self::op).collect(),
        },
    }
}
