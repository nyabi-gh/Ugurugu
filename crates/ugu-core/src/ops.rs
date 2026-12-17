// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Ordered layer operations. A paint layer is evaluated per frame by applying
//! its operations in order to a transparent surface, so each operation acts on
//! the result of the ones before it and never on later ones.

use crate::store::Store;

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

/// Bounds `[left, top, right, bottom]` of the 4 destination corners.
pub fn quad_bounds(corners: [[f64; 2]; 4]) -> [f64; 4] {
    let mut left = f64::INFINITY;
    let mut top = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    for [x, y] in corners {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    [left, top, right, bottom]
}

/// Row-major 3×3 projective transform (homography) mapping `[x, y, 1]` to
/// `[x'/w, y'/w]`, used by [`Op::FreeTransform`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Homography(pub [f64; 9]);

impl Homography {
    /// Maps the 4 corners of `rect` (`[left, top, right, bottom]`, ordered
    /// top-left, top-right, bottom-right, bottom-left) onto `corners`.
    /// Returns `None` if `rect` is empty or the mapping is degenerate.
    pub fn from_rect_to_quad(rect: [f64; 4], corners: [[f64; 2]; 4]) -> Option<Self> {
        // Require a strictly convex quad (allowing flipped winding) so the
        // projective horizon never crosses the source rectangle.
        let mut winding = 0.0_f64;
        for i in 0..4 {
            let a = corners[i];
            let b = corners[(i + 1) % 4];
            let c = corners[(i + 2) % 4];
            let cross = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
            if !cross.is_finite() || cross.abs() < 1e-12 {
                return None;
            }
            if winding == 0.0 {
                winding = cross;
            } else if winding * cross <= 0.0 {
                return None;
            }
        }
        Self::solve(rect, corners, true)
    }

    /// Earlier 3.10 development builds allowed invertible quads crossing the horizon.
    /// Only use this to validate and replay operations already in a document.
    pub fn from_stored_quad(rect: [f64; 4], corners: [[f64; 2]; 4]) -> Option<Self> {
        Self::solve(rect, corners, false)
    }

    fn solve(rect: [f64; 4], corners: [[f64; 2]; 4], require_positive: bool) -> Option<Self> {
        let [left, top, right, bottom] = rect;
        let (w, h) = (right - left, bottom - top);
        if w <= 0.0 || h <= 0.0 || !rect.iter().all(|v| v.is_finite()) {
            return None;
        }
        if !corners.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        // First map unit square [0,1]^2 -> corners via closed-form formula.
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = corners;
        let dx1 = x1 - x2;
        let dx2 = x3 - x2;
        let dx3 = x0 - x1 + x2 - x3;
        let dy1 = y1 - y2;
        let dy2 = y3 - y2;
        let dy3 = y0 - y1 + y2 - y3;
        let det = dx1 * dy2 - dx2 * dy1;
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let g = (dx3 * dy2 - dx2 * dy3) / det;
        let h_coeff = (dx1 * dy3 - dx3 * dy1) / det;
        if require_positive
            && ((1.0 + g) <= 1e-9 || (1.0 + h_coeff) <= 1e-9 || (1.0 + g + h_coeff) <= 1e-9)
        {
            return None;
        }
        let a = x1 - x0 + g * x1;
        let b = x3 - x0 + h_coeff * x3;
        let c = x0;
        let d = y1 - y0 + g * y1;
        let e = y3 - y0 + h_coeff * y3;
        let f = y0;
        // Compose with rect -> unit square: u = (x - left)/w, v = (y - top)/h.
        let sx = 1.0 / w;
        let sy = 1.0 / h;
        let tx = -left * sx;
        let ty = -top * sy;
        let m = [
            a * sx,
            b * sy,
            a * tx + b * ty + c,
            d * sx,
            e * sy,
            d * tx + e * ty + f,
            g * sx,
            h_coeff * sy,
            g * tx + h_coeff * ty + 1.0,
        ];
        if !m.iter().all(|v| v.is_finite()) {
            return None;
        }
        let homography = Self(m);
        // Reject singular or nearly-singular matrices.
        homography.inverse()?;
        Some(homography)
    }

    /// 3×3 matrix inverse, or `None` when singular or non-finite.
    pub fn inverse(&self) -> Option<Self> {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.0;
        let c00 = m4 * m8 - m5 * m7;
        let c01 = -(m3 * m8 - m5 * m6);
        let c02 = m3 * m7 - m4 * m6;
        let c10 = -(m1 * m8 - m2 * m7);
        let c11 = m0 * m8 - m2 * m6;
        let c12 = -(m0 * m7 - m1 * m6);
        let c20 = m1 * m5 - m2 * m4;
        let c21 = -(m0 * m5 - m2 * m3);
        let c22 = m0 * m4 - m1 * m3;
        let det = m0 * c00 + m1 * c01 + m2 * c02;
        if det.abs() < 1e-18 || !det.is_finite() {
            return None;
        }
        let inv = [
            c00 / det,
            c10 / det,
            c20 / det,
            c01 / det,
            c11 / det,
            c21 / det,
            c02 / det,
            c12 / det,
            c22 / det,
        ];
        inv.iter().all(|v| v.is_finite()).then_some(Self(inv))
    }

    /// Maps `[x, y]` through the projective transform, or `None` on the line at infinity.
    pub fn apply(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.0;
        let w = m6 * x + m7 * y + m8;
        if w.abs() < 1e-12 || !w.is_finite() {
            return None;
        }
        let out = [(m0 * x + m1 * y + m2) / w, (m3 * x + m4 * y + m5) / w];
        (out[0].is_finite() && out[1].is_finite()).then_some(out)
    }

    /// Maps `[x, y]` only on the positive side of the projective horizon (`w > 0`).
    pub fn apply_positive(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let [m0, m1, m2, m3, m4, m5, m6, m7, m8] = self.0;
        let w = m6 * x + m7 * y + m8;
        if !(w > 1e-12 && w.is_finite()) {
            return None;
        }
        let out = [(m0 * x + m1 * y + m2) / w, (m3 * x + m4 * y + m5) / w];
        (out[0].is_finite() && out[1].is_finite()).then_some(out)
    }
}

/// Lossless 90-degree rotation or mirror of the whole canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    FlipHorizontal,
    FlipVertical,
    RotateCw90,
    RotateCcw90,
    Rotate180,
}

impl Orientation {
    /// Canvas dimensions after applying this orientation to `[width, height]`.
    pub fn new_size(self, [w, h]: [u32; 2]) -> [u32; 2] {
        match self {
            Self::FlipHorizontal | Self::FlipVertical | Self::Rotate180 => [w, h],
            Self::RotateCw90 | Self::RotateCcw90 => [h, w],
        }
    }

    /// The same pixel mapping for selection, editing and rasterization.
    pub fn affine(self, size: [u32; 2]) -> Affine {
        let [a, d] = self.map_offset([1., 0.]);
        let [b, e] = self.map_offset([0., 1.]);
        let [x, y] = self.map_point([0., 0.], size);
        Affine([a, b, x, d, e, y])
    }

    /// Maps a point in `[0..w, 0..h]` to the oriented canvas.
    pub fn map_point(self, [x, y]: [f64; 2], [w, h]: [u32; 2]) -> [f64; 2] {
        let (wf, hf) = (f64::from(w), f64::from(h));
        match self {
            Self::FlipHorizontal => [wf - x, y],
            Self::FlipVertical => [x, hf - y],
            Self::RotateCw90 => [hf - y, x],
            Self::RotateCcw90 => [y, wf - x],
            Self::Rotate180 => [wf - x, hf - y],
        }
    }

    /// Maps a displacement vector `[dx, dy]` under this orientation.
    pub fn map_offset(self, [dx, dy]: [f64; 2]) -> [f64; 2] {
        match self {
            Self::FlipHorizontal => [-dx, dy],
            Self::FlipVertical => [dx, -dy],
            Self::RotateCw90 => [-dy, dx],
            Self::RotateCcw90 => [dy, -dx],
            Self::Rotate180 => [-dx, -dy],
        }
    }
}

/// How [`Op::Blend`] mixes existing pixels along a stroke.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendBrushMode {
    /// Picks up and blends existing colours smoothly along the stroke.
    Mix,
    /// Softens existing pixels inside each dab radius.
    Blur,
    /// Drags/smudges pixels from behind the dab forward along the stroke.
    Smear,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageStyle {
    Hand,
    Jelly,
    Squirm,
    Tremble,
    Wave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageMotion {
    pub style: ImageStyle,
    pub include_strokes: bool,
    pub pin_edges: bool,
}

impl Default for ImageMotion {
    fn default() -> Self {
        Self {
            style: ImageStyle::Hand,
            include_strokes: false,
            pin_edges: true,
        }
    }
}

/// None for image motion preserves the original strokes-only behaviour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wobble {
    pub image: Option<ImageMotion>,
    pub amount: f32,
    pub motion: Motion,
}

impl Wobble {
    /// Imported mask pixels define coverage and do not inherit image displacement.
    pub fn for_mask(self) -> Self {
        if self.strokes() {
            Self {
                image: None,
                ..self
            }
        } else {
            // Keep strokes disabled, including spray jitter.
            Self {
                amount: 0.0,
                ..self
            }
        }
    }

    pub fn strokes(self) -> bool {
        self.image.is_none_or(|image| image.include_strokes)
    }

    pub const fn classic(amount: f32) -> Self {
        Self {
            amount,
            image: None,
            motion: Motion::DEFAULT,
        }
    }
}

/// Whether any operation in `ops` moves with the frame.
pub fn moves(ops: &[Op], store: &crate::store::Store, document: Wobble, wobble: Wobble) -> bool {
    ops.iter().any(|op| match op {
        Op::Paint { stroke, .. } | Op::Erase { stroke, .. } | Op::Blend { stroke, .. } => {
            wobble.strokes()
                && store.strokes.get(stroke).is_some_and(|stroke| {
                    wobble.motion.broken
                        || (wobble.amount > 0.0 && stroke.brush.wobble_scale > 0.0)
                        || stroke.brush.scatters_each_frame()
                })
        }
        Op::PlaceImage { .. } => wobble.image.is_some() && wobble.amount > 0.0,
        Op::Fill {
            follow:
                Some(
                    FillMotion::Marked
                    | FillMotion::Visible
                    | FillMotion::Sources { .. }
                    | FillMotion::Ranges { .. },
                ),
            ..
        } => true,
        Op::Isolated(section) => moves(
            &section.ops,
            store,
            document,
            section.wobble.unwrap_or(document),
        ),
        _ => false,
    })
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
    /// Blends, blurs or smears what is already on the layer along a wobbled
    /// stroke path. Evaluated per frame over the pixels drawn so far.
    Blend {
        stroke: StrokeId,
        clip: Option<MaskId>,
        mode: BlendBrushMode,
        /// 0..=1 strength of the mix/blur/smear.
        strength: f32,
        /// 0..=1 how far picked colour carries along the stroke.
        stretch: f32,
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
    /// Cuts the masked part of this frame's result so far and draws it mapped
    /// by the projective transform from the mask's bounding box to `corners`
    /// (`[TL, TR, BR, BL]`). Leaves the source in place when `keep_source`.
    FreeTransform {
        mask: MaskId,
        corners: [[f64; 2]; 4],
        sampling: Sampling,
        keep_source: bool,
    },
    /// Clears the masked part of this frame's result so far.
    ClearSelection { mask: MaskId },
    /// Changes the canvas: content keeps its pixels and moves by `offset`.
    Crop { offset: [i32; 2], size: [u32; 2] },
    /// Resizes the image: content so far is resampled to `size`.
    Resample { size: [u32; 2], sampling: Sampling },
    /// Lossless document-wide flip or 90-degree rotation.
    OrientCanvas(Orientation),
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
    Darken,
    Multiply,
    ColorBurn,
    LinearBurn,
    Lighten,
    Screen,
    ColorDodge,
    Add,
    AddGlow,
    Overlay,
    SoftLight,
    HardLight,
    Hue,
    Saturation,
    Color,
    Luminosity,
    /// Group-only mode: children composite directly onto the parent surface
    /// instead of isolating onto a temporary surface.
    Through,
}

impl Blend {
    /// Blend modes valid on Paint and Filter layers (in CSP-style order).
    pub const LAYER_MODES: [Self; 17] = [
        Self::Normal,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::Add,
        Self::AddGlow,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// Blend modes valid on Group layers.
    pub const GROUP_MODES: [Self; 18] = [
        Self::Through,
        Self::Normal,
        Self::Darken,
        Self::Multiply,
        Self::ColorBurn,
        Self::LinearBurn,
        Self::Lighten,
        Self::Screen,
        Self::ColorDodge,
        Self::Add,
        Self::AddGlow,
        Self::Overlay,
        Self::SoftLight,
        Self::HardLight,
        Self::Hue,
        Self::Saturation,
        Self::Color,
        Self::Luminosity,
    ];

    /// Whether this mode requires the extended-blend format feature (not in 3.9.2).
    pub fn is_extended(self) -> bool {
        !matches!(
            self,
            Self::Normal | Self::Multiply | Self::Screen | Self::Overlay
        )
    }

    /// Whether this mode is only permitted on group layers.
    pub fn is_group_only(self) -> bool {
        self == Self::Through
    }

    /// Resolve pass-through at the frame's opacity, before rounding it to a byte.
    pub fn effective(self, opacity: f32, clipped: bool) -> Self {
        match self {
            Self::Through if clipped || opacity < 1.0 => Self::Normal,
            mode => mode,
        }
    }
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

    /// A conservative union of the ink over the loop, in final canvas
    /// pixels (left, top, exclusive right and bottom). Erasers never add ink.
    pub fn content_bounds(&self, store: &Store, default_wobble: Wobble) -> Option<[i32; 4]> {
        content_bounds(
            &self.ops,
            self.initial_size,
            store,
            self.wobble.unwrap_or(default_wobble),
            default_wobble,
        )
        .and_then(|ink| {
            let [w, h] = self.final_size();
            let margin = self
                .outline
                .map_or(0, |line| (line.width + 0.5).ceil() as i32);
            intersect(expanded(ink, margin), [0, 0, w as i32, h as i32])
        })
    }

    /// The canvas size after the last operation.
    pub fn final_size(&self) -> [u32; 2] {
        final_size(&self.ops, self.initial_size)
    }
}

fn intersect([l, t, r, b]: [i32; 4], [x, y, u, v]: [i32; 4]) -> Option<[i32; 4]> {
    let bounds = [l.max(x), t.max(y), r.min(u), b.min(v)];
    (bounds[0] < bounds[2] && bounds[1] < bounds[3]).then_some(bounds)
}

fn corners([l, t, r, b]: [i32; 4]) -> [[f64; 2]; 4] {
    let [l, t, r, b] = [l, t, r, b].map(f64::from);
    [[l, t], [r, t], [r, b], [l, b]]
}

fn enclosing([l, t, r, b]: [f64; 4]) -> [i32; 4] {
    [
        l.floor() as i32,
        t.floor() as i32,
        r.ceil() as i32,
        b.ceil() as i32,
    ]
}

fn expanded([l, t, r, b]: [i32; 4], by: i32) -> [i32; 4] {
    [
        l.saturating_sub(by),
        t.saturating_sub(by),
        r.saturating_add(by),
        b.saturating_add(by),
    ]
}

fn stroke_bounds(stroke: &crate::store::Stroke, wobble: Wobble) -> Option<[i32; 4]> {
    use crate::store::{BrushEngine, TipShape};
    let brush = &stroke.brush;
    let width = f64::from(stroke.width);
    let amount = f64::from(wobble.amount) * f64::from(brush.wobble_scale);
    let motion = crate::motion::classic::max_displacement(width, amount);
    // Cover width modulation, square mitres, scattered particles and
    // pixel brushes as well as the ordinary round footprint.
    let widest = (width * 1.025).max(1.);
    let radius = match brush.engine {
        BrushEngine::Spray => {
            widest
                * (f64::from(brush.scatter) * 0.5
                    + f64::from(brush.particle_size) * (1. + f64::from(brush.size_jitter)))
        }
        BrushEngine::Pixel => width.round().max(1.) + 1.5,
        BrushEngine::Line if brush.tip == TipShape::Square => widest * 2.,
        _ if brush.tip == TipShape::Round => widest * 0.5,
        _ => widest,
    };
    let mut bounds = [
        f64::INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
    ];
    for p in stroke.points.iter() {
        bounds[0] = bounds[0].min(f64::from(p.x));
        bounds[1] = bounds[1].min(f64::from(p.y));
        bounds[2] = bounds[2].max(f64::from(p.x));
        bounds[3] = bounds[3].max(f64::from(p.y));
    }
    (!stroke.points.is_empty())
        .then(|| expanded(enclosing(bounds), (radius + motion + 2.).ceil() as i32))
}

fn content_bounds(
    ops: &[Op],
    mut size: [u32; 2],
    store: &Store,
    wobble: Wobble,
    default_wobble: Wobble,
) -> Option<[i32; 4]> {
    let mask = |id: &MaskId| {
        let [l, t, w, h] = store.masks.get(id)?.bounds;
        Some([l, t, l + w, t + h])
    };
    let canvas = |[w, h]: [u32; 2]| [0, 0, w as i32, h as i32];
    let mapped =
        |rect, transform: Affine| enclosing(quad_bounds(corners(rect).map(|p| transform.apply(p))));
    // A following fill can track a stroke at the maximum brush wobble
    // scale. Displacement saturates at a stroke width of 40.
    let amount = f64::from(wobble.amount) * f64::from(*crate::store::limits::WOBBLE_SCALE.end());
    let wobble_reach = crate::motion::classic::max_displacement(40., amount).ceil() as i32 + 2;
    let mut ink: Option<[i32; 4]> = None;
    for op in ops {
        let full = canvas(size);
        let clipped = |rect, clip: &Option<MaskId>| {
            intersect(rect, clip.as_ref().and_then(mask).unwrap_or(full))
        };
        let added = match op {
            Op::Paint { stroke, clip } | Op::Blend { stroke, clip, .. } => {
                if ink.is_none() && matches!(op, Op::Blend { .. }) {
                    continue;
                }
                store
                    .strokes
                    .get(stroke)
                    .and_then(|s| stroke_bounds(s, wobble))
                    .and_then(|rect| clipped(rect, clip))
            }
            Op::Fill {
                coverage,
                antialias,
                follow,
                clip,
                ..
            } => {
                // Other layers can have independent wobble and arbitrary
                // placements. Their screen-space reach is not bounded by ours.
                let rect = match follow {
                    None => expanded(mask(coverage)?, i32::from(*antialias)),
                    Some(FillMotion::Current | FillMotion::Outline) => {
                        expanded(mask(coverage)?, wobble_reach + i32::from(*antialias))
                    }
                    Some(_) => full,
                };
                clipped(rect, clip)
            }
            Op::Gradient { clip, .. } => clipped(full, clip),
            Op::PlaceImage {
                asset, transform, ..
            } => store.assets.get(asset).map(|asset| {
                let rect = mapped(canvas(asset.size), *transform);
                if wobble.image.is_some() {
                    expanded(rect, wobble_reach)
                } else {
                    rect
                }
            }),
            // Retain the previous bound too: the mask may have holes, or
            // the operation may keep a copy in its original position.
            Op::TransformSelection {
                mask: id,
                transform,
                sampling,
                ..
            } => ink.and_then(|rect| {
                let area = mask(id)?;
                let source = if *sampling == Sampling::Smooth {
                    expanded(rect, 1)
                } else {
                    rect
                };
                Some(mapped(intersect(source, area)?, *transform))
            }),
            Op::FreeTransform {
                mask: id,
                corners: quad,
                sampling,
                ..
            } => ink.and_then(|rect| {
                let area = mask(id)?;
                let source = if *sampling == Sampling::Smooth {
                    expanded(rect, 1)
                } else {
                    rect
                };
                let part = intersect(source, area)?;
                let Some(map) = Homography::from_stored_quad(area.map(f64::from), *quad) else {
                    return Some(full);
                };
                let mut points = corners(part);
                for p in &mut points {
                    let Some(q) = map.apply_positive(*p) else {
                        return Some(full);
                    };
                    *p = q;
                }
                Some(enclosing(quad_bounds(points)))
            }),
            Op::Crop {
                offset: [x, y],
                size: next,
            } => {
                ink =
                    ink.map(|rect| mapped(rect, Affine::translation(f64::from(*x), f64::from(*y))));
                size = *next;
                None
            }
            Op::Resample {
                size: next,
                sampling,
            } => {
                let scale = [0, 1].map(|i| f64::from(next[i]) / f64::from(size[i]));
                ink = ink.map(|rect| {
                    let source = if *sampling == Sampling::Smooth {
                        expanded(rect, 1)
                    } else {
                        rect
                    };
                    mapped(source, Affine::scaling_about(scale, [0.; 2]))
                });
                size = *next;
                None
            }
            Op::OrientCanvas(o) => {
                ink = ink.map(|rect| mapped(rect, o.affine(size)));
                size = o.new_size(size);
                None
            }
            Op::Isolated(section) => content_bounds(
                &section.ops,
                size,
                store,
                section.wobble.unwrap_or(default_wobble),
                default_wobble,
            ),
            Op::ClearSelection { .. } | Op::Erase { .. } | Op::AlphaLock(_) => continue,
        };
        ink = match (ink, added) {
            (Some([l, t, r, b]), Some([x, y, u, v])) => {
                Some([l.min(x), t.min(y), r.max(u), b.max(v)])
            }
            (a, b) => a.or(b),
        }
        .and_then(|rect| intersect(rect, canvas(size)));
    }
    ink
}

fn final_size(ops: &[Op], mut size: [u32; 2]) -> [u32; 2] {
    for op in ops {
        match op {
            Op::Crop { size: next, .. } | Op::Resample { size: next, .. } => size = *next,
            Op::OrientCanvas(orientation) => size = orientation.new_size(size),
            _ => {}
        }
    }
    size
}

fn changes_canvas(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Crop { .. } | Op::Resample { .. } | Op::OrientCanvas(_) => true,
        Op::Isolated(section) => changes_canvas(&section.ops),
        _ => false,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeRefusal {
    /// Removing a layer would drop its mask or apply it to other content.
    Mask,
    /// A single replacement would move layers across visible siblings.
    Position,
    /// Flattening would silently remove hidden or reference artwork.
    Protected,
    /// A blend or filter acts on layers outside the selection.
    Backdrop,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn layer_with_ink(ops: Vec<Op>) -> PaintLayer {
        let mut doc = crate::document::Document::new([128; 2]);
        let crate::document::LayerKind::Paint(mut paint) = doc.layers.remove(0).kind else {
            unreachable!()
        };
        paint.ops = ops;
        paint
    }

    #[test]
    fn external_motion_respects_the_clip_even_when_our_wobble_is_zero() {
        let mut store = Store::default();
        for (id, edges) in [(1, [10, 20, 16, 32]), (2, [1, 2, 100, 110])] {
            let rect = crate::selection::Selection::rect(edges, [128; 2]).unwrap();
            store.masks.insert(MaskId(id), rect.mask().clone());
        }
        for (clip, expected) in [
            (None, [0, 0, 128, 128]),
            (Some(MaskId(2)), [1, 2, 100, 110]),
        ] {
            let paint = layer_with_ink(vec![Op::Fill {
                coverage: MaskId(1),
                color: Rgba8([255; 4]),
                clip,
                antialias: false,
                follow: Some(FillMotion::Marked),
                behind: false,
                pattern: None,
            }]);
            assert_eq!(
                paint.content_bounds(&store, Wobble::classic(0.)),
                Some(expected)
            );
        }
    }

    #[test]
    fn content_bounds_follow_the_ink_not_the_transform_mask() {
        let mut store = Store::default();
        for (id, edges) in [(1, [10, 20, 16, 32]), (2, [0, 0, 128, 128])] {
            let rect = crate::selection::Selection::rect(edges, [128; 2]).unwrap();
            store.masks.insert(MaskId(id), rect.mask().clone());
        }
        let fill = Op::Fill {
            coverage: MaskId(1),
            color: Rgba8([255; 4]),
            clip: None,
            antialias: false,
            follow: None,
            behind: false,
            pattern: None,
        };
        let mut paint = layer_with_ink(vec![fill]);
        let bounds = |p: &PaintLayer| p.content_bounds(&store, Wobble::classic(0.)).unwrap();
        assert_eq!(bounds(&paint), [10, 20, 16, 32]);
        for op in [
            Op::TransformSelection {
                mask: MaskId(2),
                transform: Affine::translation(6., 4.),
                sampling: Sampling::Nearest,
                keep_source: true,
            },
            Op::FreeTransform {
                mask: MaskId(2),
                corners: [[6., 4.], [134., 4.], [134., 132.], [6., 132.]],
                sampling: Sampling::Nearest,
                keep_source: false,
            },
        ] {
            paint.ops.push(op);
            assert_eq!(bounds(&paint), [10, 20, 22, 36]);
            paint.ops.pop();
        }
        paint.ops.push(Op::Crop {
            offset: [-12, -2],
            size: [64, 48],
        });
        assert_eq!(bounds(&paint), [0, 18, 4, 30]);
        paint.ops.push(Op::Resample {
            size: [128, 96],
            sampling: Sampling::Nearest,
        });
        assert_eq!(bounds(&paint), [0, 36, 8, 60]);
        paint.ops.push(Op::OrientCanvas(Orientation::RotateCw90));
        assert_eq!(bounds(&paint), [36, 0, 60, 8]);
        paint.ops.push(Op::Crop {
            offset: [0, -20],
            size: [64; 2],
        });
        assert_eq!(paint.content_bounds(&store, Wobble::classic(0.)), None);
    }

    #[test]
    fn content_bounds_respect_stroke_clips_sections_and_image_motion() {
        use crate::store::{Asset, Brush, Point, Stroke};
        let mut store = Store::default();
        let id = StrokeId(1);
        store.strokes.insert(
            id,
            Stroke {
                points: vec![Point {
                    x: 60.,
                    y: 60.,
                    pressure: 1.,
                }]
                .into(),
                color: Rgba8([255; 4]),
                width: 10.,
                brush: Brush::DEFAULT,
                seed: 1,
                pattern: None,
            },
        );
        let mask = MaskId(1);
        let area = crate::selection::Selection::rect([59, 59, 63, 63], [128; 2]).unwrap();
        store.masks.insert(mask, area.mask().clone());
        let mut paint = layer_with_ink(vec![Op::Blend {
            stroke: id,
            clip: None,
            mode: BlendBrushMode::Blur,
            strength: 1.,
            stretch: 0.,
        }]);
        let still = Wobble::classic(0.);
        assert_eq!(paint.content_bounds(&store, still), None);
        paint.ops.push(Op::Isolated(Box::new(Section {
            ops: vec![Op::Paint {
                stroke: id,
                clip: Some(mask),
            }],
            opacity: 1.,
            wobble: None,
        })));
        paint.ops.push(Op::Erase {
            stroke: id,
            clip: None,
        });
        paint.ops.push(Op::ClearSelection { mask });
        assert_eq!(paint.content_bounds(&store, still), Some([59, 59, 63, 63]));
        paint.ops.push(Op::Paint {
            stroke: id,
            clip: None,
        });
        let [l, t, r, b] = paint.content_bounds(&store, still).unwrap();
        assert!(l <= 55 && t <= 55 && r >= 65 && b >= 65);
        assert!(paint.content_bounds(&store, Wobble::classic(10.)).unwrap()[0] < l);
        let asset = AssetId([7; 32]);
        store.assets.insert(
            asset,
            Asset {
                size: [10, 20],
                png: vec![].into(),
            },
        );
        paint.ops = vec![Op::PlaceImage {
            asset,
            transform: Affine::translation(100., 110.),
            sampling: Sampling::Nearest,
        }];
        assert_eq!(
            paint.content_bounds(&store, still),
            Some([100, 110, 110, 128])
        );
        paint.wobble = Some(Wobble {
            image: Some(ImageMotion::default()),
            ..Wobble::classic(3.)
        });
        assert!(paint.content_bounds(&store, still).unwrap()[0] < 100);
    }

    #[test]
    fn homography_rejects_concave_and_self_intersecting_quads_and_keeps_flipped() {
        let rect = [0.0, 0.0, 100.0, 100.0];
        let trapezoid = [[20.0, 0.0], [80.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        assert!(Homography::from_rect_to_quad(rect, trapezoid).is_some());
        let flipped = [[80.0, 0.0], [20.0, 0.0], [0.0, 100.0], [100.0, 100.0]];
        let hom = Homography::from_rect_to_quad(rect, flipped).unwrap();
        assert!(
            hom.inverse()
                .unwrap()
                .apply_positive([50.0, 50.0])
                .is_some()
        );
        let concave = [[0.0, 0.0], [100.0, 0.0], [20.0, 20.0], [0.0, 100.0]];
        assert!(Homography::from_rect_to_quad(rect, concave).is_none());
        let bowtie = [[0.0, 0.0], [100.0, 0.0], [0.0, 100.0], [100.0, 100.0]];
        assert!(Homography::from_rect_to_quad(rect, bowtie).is_none());
    }
}
