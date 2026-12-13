// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Ordered layer operations. A paint layer is evaluated per frame by applying
//! its operations in order to a transparent surface, so each operation acts on
//! the result of the ones before it and never on later ones.

/// A stroke's points, brush and seed, stored once and referenced by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StrokeId(pub u32);

/// A binary mask with bounds, stored once and referenced by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MaskId(pub u32);

/// A raster asset, named by the SHA-256 of its normalized PNG.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(pub [u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    Nearest,
    Smooth,
}

/// Row-major 2×3 affine transform in document pixels: x' = a·x + b·y + c,
/// y' = d·x + e·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f64; 6]);

impl Affine {
    pub const IDENTITY: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);

    pub fn translation(x: f64, y: f64) -> Self {
        Self([1.0, 0.0, x, 0.0, 1.0, y])
    }

    /// Scales by `scale` (horizontal, vertical) about `centre`.
    pub fn scaling_about(scale: [f64; 2], centre: [f64; 2]) -> Self {
        let [sx, sy] = scale;
        Self([
            sx,
            0.0,
            centre[0] * (1.0 - sx),
            0.0,
            sy,
            centre[1] * (1.0 - sy),
        ])
    }

    /// Turns by `radians` about `centre`, clockwise on screen (y down).
    pub fn rotation_about(radians: f64, centre: [f64; 2]) -> Self {
        let (sin, cos) = radians.sin_cos();
        let [x, y] = centre;
        Self([
            cos,
            -sin,
            x - cos * x + sin * y,
            sin,
            cos,
            y - sin * x - cos * y,
        ])
    }

    pub fn apply(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + b * y + c, d * x + e * y + f]
    }

    /// This transform, then `next`.
    pub fn then(&self, next: Self) -> Self {
        let [a, b, c, d, e, f] = self.0;
        let [p, q, r, s, t, u] = next.0;
        Self([
            p * a + q * d,
            p * b + q * e,
            p * c + q * f + r,
            s * a + t * d,
            s * b + t * e,
            s * c + t * f + u,
        ])
    }

    /// `None` when it flattens the plane, or it or its inverse is not finite.
    pub fn inverse(&self) -> Option<Self> {
        let [a, b, c, d, e, f] = self.0;
        let determinant = a * e - b * d;
        if !determinant.is_normal() || !self.0.iter().all(|value| value.is_finite()) {
            return None;
        }
        let [ia, ib, id, ie] = [e, -b, -d, a].map(|value| value / determinant);
        let inverse = [ia, ib, -(ia * c + ib * f), id, ie, -(id * c + ie * f)];
        inverse
            .iter()
            .all(|value| value.is_finite())
            .then_some(Self(inverse))
    }
}

/// Straight-alpha sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba8(pub [u8; 4]);

impl Rgba8 {
    /// A premultiplied pixel as straight alpha, rounded as Qt's
    /// `qUnpremultiply`.
    pub fn from_premultiplied(pixel: [u8; 4]) -> Self {
        let alpha = u32::from(pixel[3]);
        Self(match alpha {
            255 => pixel,
            0 => [0; 4],
            _ => {
                let inverse = 0x00ff_00ff / alpha;
                let channel = |value: u8| ((u32::from(value) * inverse + 0x8000) >> 16) as u8;
                [
                    channel(pixel[0]),
                    channel(pixel[1]),
                    channel(pixel[2]),
                    pixel[3],
                ]
            }
        })
    }
}

/// How strokes move from frame to frame; `crate::motion` evaluates it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionStyle {
    /// Every frame is its own pose.
    Classic,
    /// A loop of poses, each blending into the next and the last into the
    /// first.
    Smooth,
    /// A loop of poses, each held for its share of the frames.
    Stepped,
}

/// How strokes move, besides how far. Every field is kept whatever the
/// style, so switching styles loses nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub style: MotionStyle,
    /// Poses in a loop, for Smooth and Stepped. A loop has at most one pose
    /// per frame, so only that many are used.
    pub poses: u32,
    /// None follows the loop length, as in older Classic documents.
    pub classic_poses: Option<u32>,
    /// From 1, long bends, to 24, short ones; for Smooth and Stepped.
    pub detail: u32,
    /// From 0, every stroke moving its own way, to 1, all moving alike.
    pub linked: f32,
    /// From 0, smooth bends, to 1, each sample moving on its own.
    pub randomness: f32,
    /// Hides pieces of each stroke, other pieces on each pose.
    pub broken: bool,
    /// The share of pieces hidden, from 0 to 1.
    pub break_amount: f32,
    /// The length of a piece along the stroke, in pixels.
    pub break_range: f32,
}

impl Motion {
    /// 2.2.13's defaults.
    pub const DEFAULT: Self = Self {
        style: MotionStyle::Classic,
        poses: 8,
        classic_poses: None,
        detail: 12,
        linked: 1.0,
        randomness: 0.0,
        broken: false,
        break_amount: 0.35,
        break_range: 24.0,
    };
}

/// How much and how a layer's or section's strokes move.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wobble {
    pub amount: f32,
    pub motion: Motion,
}

impl Wobble {
    pub const fn classic(amount: f32) -> Self {
        Self {
            amount,
            motion: Motion::DEFAULT,
        }
    }
}

/// Paint operations in drawing order, including those inside merged sections.
/// A local reference follows the owning layer through duplicate and paste.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InkRange {
    pub layer: Option<crate::document::LayerId>,
    pub start: u32,
    pub end: u32,
    pub last_seed: u64,
}

pub fn visit_ink(ops: &[Op], visit: &mut impl FnMut(StrokeId)) {
    for op in ops {
        match op {
            Op::Paint { stroke, .. } => visit(*stroke),
            Op::Isolated(section) => visit_ink(&section.ops, visit),
            _ => {}
        }
    }
}

/// The ink that moves a fill boundary during playback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FillMotion {
    /// The outline stored directly after a shape's fill.
    Outline,
    Current,
    Marked,
    Visible,
    Ranges {
        marked: bool,
        ink: std::sync::Arc<[InkRange]>,
    },
    /// Seed-only snapshots from earlier development builds.
    Sources {
        marked: bool,
        seeds: std::sync::Arc<[u64]>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Op {
    /// Subsequent paint on this surface preserves its destination alpha.
    AlphaLock(bool),
    /// Draws a stroke, moved by the frame's motion.
    Paint {
        stroke: StrokeId,
        clip: Option<MaskId>,
    },
    /// Removes coverage under a stroke from what is already there. Strokes
    /// drawn later are not affected.
    Erase {
        stroke: StrokeId,
        clip: Option<MaskId>,
    },
    /// The original coverage is always used for editing and still images.
    Fill {
        follow: Option<FillMotion>,
        coverage: MaskId,
        color: Rgba8,
        antialias: bool,
        clip: Option<MaskId>,
        /// Laid behind what the layer holds instead of replacing it: a
        /// bucket that stops at lines, whose coverage reaches under them.
        behind: bool,
        /// Fills only the pattern's pixels, leaving the rest as they were.
        pattern: Option<crate::pattern::Pattern>,
    },
    /// Lays a gradient over what the layer holds, within `clip`, fixed to
    /// the pixels when it was made: it does not move with motion.
    Gradient {
        fill: Box<crate::gradient::GradientFill>,
        clip: Option<MaskId>,
    },
    PlaceImage {
        asset: AssetId,
        transform: Affine,
        sampling: Sampling,
    },
    /// Cuts the masked part of this frame's result so far and draws it
    /// transformed on top. Leaves the source in place when `keep_source`.
    TransformSelection {
        mask: MaskId,
        transform: Affine,
        sampling: Sampling,
        keep_source: bool,
    },
    /// Clears the masked part of this frame's result so far.
    ClearSelection { mask: MaskId },
    /// Changes the canvas: content keeps its pixels and moves by `offset`.
    Crop { offset: [i32; 2], size: [u32; 2] },
    /// Resizes the image: content so far is resampled to `size`.
    Resample { size: [u32; 2], sampling: Sampling },
    /// Evaluates its operations on a fresh transparent surface and draws the
    /// result over what is there. Merging makes these, so an eraser from a
    /// merged layer reaches only its own section. A section never changes the
    /// canvas.
    Isolated(Box<Section>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub ops: Vec<Op>,
    pub opacity: f32,
    /// The wobble of strokes in this section. Like a layer's, `None` follows
    /// the document, so a merged layer keeps moving as it did.
    pub wobble: Option<Wobble>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
}

/// A line of `color` around the outside of a paint layer's pixels, as wide
/// as `width` document pixels (`limits::OUTLINE_WIDTH`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub width: f32,
    pub color: Rgba8,
}

/// Opaque RGB endpoints for black and white, in that order.
pub type LayerColor = [[u8; 3]; 2];

#[derive(Clone, Debug, PartialEq)]
pub struct PaintLayer {
    pub ops: Vec<Op>,
    /// A line around what the layer shows; see [`Outline`].
    pub outline: Option<Outline>,
    pub layer_color: Option<LayerColor>,
    pub opacity: f32,
    pub blend: Blend,
    pub clip_to_below: bool,
    pub wobble: Option<Wobble>,
    /// The canvas size before the first operation.
    pub initial_size: [u32; 2],
    pub keys: crate::keys::Keys,
}

impl PaintLayer {
    pub fn alpha_locked(&self) -> bool {
        self.ops
            .iter()
            .rev()
            .find_map(|op| match op {
                Op::AlphaLock(enabled) => Some(*enabled),
                _ => None,
            })
            .unwrap_or(false)
    }

    /// The canvas size after the last operation.
    pub fn final_size(&self) -> [u32; 2] {
        final_size(&self.ops, self.initial_size)
    }
}

fn final_size(ops: &[Op], mut size: [u32; 2]) -> [u32; 2] {
    for op in ops {
        match op {
            Op::Crop { size: next, .. } | Op::Resample { size: next, .. } => size = *next,
            _ => {}
        }
    }
    size
}

fn changes_canvas(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Crop { .. } | Op::Resample { .. } => true,
        Op::Isolated(section) => changes_canvas(&section.ops),
        _ => false,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeRefusal {
    /// Blend modes other than Normal act on the layers below, which the merged
    /// layer would no longer see separately.
    Blend,
    /// A clipping relation would change what is clipped.
    Clipping,
    /// A layer colour or outline applies to just one layer.
    Outline,
    /// The upper layer starts on a different canvas than the lower one ends.
    CanvasEpoch,
    /// A crop or resample in the upper layer would also move the lower layer.
    CanvasChange,
    /// Either layer moves from frame to frame, both are cels of an
    /// animation folder, or keys put a layer in one place inside a group
    /// that keys move too: before the merge the two moves are one, taken
    /// from the pixels once, and baking the layer's own would take them
    /// twice.
    Animated,
}

/// Where `keys` put the layer on every frame, when that is one place:
/// `None` where it stays, and `Animated` when it moves between frames.
pub fn fixed_move(keys: &crate::keys::Keys) -> Result<Option<Affine>, MergeRefusal> {
    let Some(first) = keys.keys.first() else {
        return Ok(None);
    };
    if keys.keys.iter().any(|key| key.pose != first.pose) {
        return Err(MergeRefusal::Animated);
    }
    Ok(first.pose.transform(keys.pivot))
}

/// Merges `above` into `below`, keeping the appearance of every frame.
///
/// Each layer becomes an isolated section that keeps its opacity and wobble,
/// and the merged layer is opaque Normal. Operations added after the merge
/// act on both sections' result. A layer that keys put in one place has
/// that move as its section's last operation, moving everything selected
/// by `all`, the whole canvas; `pixel` moves whole pixels as keys do there.
/// Off whole pixels and quarter turns, an edge pixel can come out a level
/// apart (docs/rust/evidence.md section 63).
pub fn merge_down(
    below: &PaintLayer,
    above: &PaintLayer,
    all: MaskId,
    pixel: bool,
) -> Result<PaintLayer, MergeRefusal> {
    let moves = [fixed_move(&below.keys)?, fixed_move(&above.keys)?];
    // A key that fades the layer in one place fades its section alike.
    let shown = |layer: &PaintLayer| {
        layer.opacity
            * layer
                .keys
                .keys
                .first()
                .map_or(1.0, |key| key.pose.opacity as f32)
    };
    if below.blend != Blend::Normal || above.blend != Blend::Normal {
        return Err(MergeRefusal::Blend);
    }
    if below.clip_to_below || above.clip_to_below {
        return Err(MergeRefusal::Clipping);
    }
    if [below, above]
        .iter()
        .any(|p| p.outline.is_some() || p.layer_color.is_some())
    {
        return Err(MergeRefusal::Outline);
    }
    if below.final_size() != above.initial_size {
        return Err(MergeRefusal::CanvasEpoch);
    }
    if changes_canvas(&above.ops) || (shown(below) != 1.0 && changes_canvas(&below.ops)) {
        return Err(MergeRefusal::CanvasChange);
    }
    let baked = |layer: &PaintLayer, moved: Option<Affine>| {
        let mut ops = layer.ops.clone();
        ops.extend(moved.map(|transform| Op::TransformSelection {
            mask: all,
            transform,
            sampling: if pixel {
                Sampling::Nearest
            } else {
                Sampling::Smooth
            },
            keep_source: false,
        }));
        ops
    };
    let section = |layer: &PaintLayer, moved: Option<Affine>| {
        Op::Isolated(Box::new(Section {
            ops: baked(layer, moved),
            opacity: shown(layer),
            wobble: layer.wobble,
        }))
    };
    // An opaque lower layer needs no section; its operations stay as they are,
    // canvas changes included.
    let mut ops = if shown(below) == 1.0 {
        baked(below, moves[0])
    } else {
        vec![section(below, moves[0])]
    };
    ops.push(section(above, moves[1]));
    if shown(below) != 1.0 && below.alpha_locked() {
        ops.push(Op::AlphaLock(true));
    }
    Ok(PaintLayer {
        layer_color: None,
        outline: None,
        ops,
        opacity: 1.0,
        blend: Blend::Normal,
        clip_to_below: false,
        wobble: below.wobble,
        initial_size: below.initial_size,
        keys: crate::keys::Keys::default(),
    })
}
