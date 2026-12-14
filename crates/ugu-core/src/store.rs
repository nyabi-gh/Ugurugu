// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Stroke points, masks and raster assets, stored once and referenced by id
//! from layer operations. Large arrays are shared, so copying a document or
//! keeping an undo state does not copy them.

use std::collections::HashMap;
use std::sync::Arc;

use crate::ops::{AssetId, MaskId, Rgba8, StrokeId};

pub mod limits {
    pub const POINTS_PER_STROKE: usize = 200_000;
    pub const POINTS: usize = 250_000;
    /// Stored coordinates, in document pixels.
    pub const COORDINATE: f32 = 32_767.0;
    pub const STROKE_WIDTH: std::ops::RangeInclusive<f32> = 0.25..=512.0;
    pub const WOBBLE_SCALE: std::ops::RangeInclusive<f32> = 0.0..=2.0;
    /// Dab spacing, in brush widths.
    pub const SPACING: std::ops::RangeInclusive<f32> = 0.02..=2.0;
    /// How far spray particles land from the stroke, in brush widths.
    pub const SCATTER: std::ops::RangeInclusive<f32> = 0.0..=2.0;
    /// Spray particle size, in brush widths.
    pub const PARTICLE_SIZE: std::ops::RangeInclusive<f32> = 0.01..=1.0;
    /// Spray particles per sample, in sixes.
    pub const DENSITY: std::ops::RangeInclusive<f32> = 0.05..=4.0;
    /// A stroke's fade length in pixels; 0 is none.
    pub const FADE: std::ops::RangeInclusive<f32> = 0.0..=2000.0;
    /// Starting / ending taper length in pixels; 0 is none.
    pub const TAPER: std::ops::RangeInclusive<f32> = 0.0..=500.0;
    /// An image tip's turn, in degrees clockwise.
    pub const TIP_ANGLE: std::ops::Range<f32> = 0.0..360.0;
    pub const ASSET_PIXELS: u64 = 4096 * 4096;
    /// All images together. Opening a file decodes each in full to check
    /// it, so this bounds that work; the byte limit alone admits thousands
    /// of flat images that compress to almost nothing.
    pub const IMAGE_PIXELS: u64 = 64 * ASSET_PIXELS;
    /// Everything the store holds, as stored.
    pub const BYTES: u64 = 128 * 1024 * 1024;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
    /// 0 to 1.
    pub pressure: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrushEngine {
    Line,
    Airbrush,
    Spray,
    /// Whole pixels: the points' pixels joined cell by cell, without
    /// doubled corners, each the tip's block of `width` pixels, moved by
    /// the wobble in whole pixels, with no pressure and no antialiasing
    /// (decisions.md, pixel mode).
    Pixel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TipShape {
    Round,
    /// Square ends and mitred corners for lines, square dabs and particles.
    Square,
    /// Airbrush dabs shaped by an image's alpha, its longer side the
    /// stroke's width (decisions.md section 6).
    Image {
        asset: AssetId,
        /// See `limits::TIP_ANGLE`.
        angle: f32,
        /// Turned further by the stroke's direction at each dab.
        follow: bool,
    },
}

/// The brush a stroke was drawn with: 2.2.13's `BrushSettings`, with its
/// defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    pub engine: BrushEngine,
    pub tip: TipShape,
    pub opacity: f32,
    /// Each airbrush dab's and spray particle's share of `opacity`.
    pub flow: f32,
    /// How much of an airbrush dab's radius is solid before it fades.
    pub hardness: f32,
    /// See `limits::SPACING`.
    pub spacing: f32,
    /// See `limits::SCATTER`.
    pub scatter: f32,
    /// See `limits::PARTICLE_SIZE`.
    pub particle_size: f32,
    /// See `limits::DENSITY`.
    pub density: f32,
    /// How much pressure narrows the stroke: the width is scaled by
    /// `1 - size_dynamics + pressure * size_dynamics`.
    pub size_dynamics: f32,
    /// How much pressure fades the stroke, in the same way.
    pub opacity_dynamics: f32,
    /// How much spray particle sizes vary.
    pub size_jitter: f32,
    /// Spray particles land elsewhere on every frame.
    pub animated_jitter: bool,
    /// Multiplies the layer's wobble amount for this stroke.
    pub wobble_scale: f32,
    pub antialias: bool,
    /// Over how many pixels from its start the stroke narrows to nothing,
    /// and ends; 0 for a stroke that does not. See `limits::FADE`.
    pub fade: f32,
    /// Smoothly narrows the start of the stroke over this many pixels; 0 is off.
    pub taper_start: f32,
    /// Smoothly narrows the end of the stroke over this many pixels; 0 is off.
    pub taper_end: f32,
}

impl Brush {
    pub const DEFAULT: Self = Self {
        engine: BrushEngine::Line,
        tip: TipShape::Round,
        opacity: 1.0,
        flow: 1.0,
        hardness: 1.0,
        spacing: 0.15,
        scatter: 0.0,
        particle_size: 0.08,
        density: 1.0,
        size_dynamics: 0.8,
        opacity_dynamics: 0.0,
        size_jitter: 0.0,
        animated_jitter: false,
        wobble_scale: 1.0,
        antialias: false,
        fade: 0.0,
        taper_start: 0.0,
        taper_end: 0.0,
    };

    /// The stored image the tip is, if it is one.
    pub fn tip_image(&self) -> Option<AssetId> {
        match self.tip {
            TipShape::Image { asset, .. } => Some(asset),
            TipShape::Round | TipShape::Square => None,
        }
    }

    /// Whether spray particles land elsewhere on each frame.
    pub fn scatters_each_frame(&self) -> bool {
        self.engine == BrushEngine::Spray && self.animated_jitter && self.wobble_scale > 0.0
    }
}

impl Default for Brush {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stroke {
    pub points: Arc<[Point]>,
    pub color: Rgba8,
    pub width: f32,
    pub brush: Brush,
    /// Fixes the stroke's motion; never changes once drawn.
    pub seed: u64,
    /// Painting it paints only the pattern's pixels. Erasing with it
    /// ignores the pattern.
    pub pattern: Option<crate::pattern::Pattern>,
}

/// One bit per pixel inside `bounds`, rows padded to whole bytes, the
/// leftmost pixel in the highest bit.
#[derive(Clone, Debug, PartialEq)]
pub struct Mask {
    /// Left, top, width, height in document pixels.
    pub bounds: [i32; 4],
    pub bits: Arc<[u8]>,
}

impl Mask {
    /// The inverse used to sample a free transform, in document coordinates.
    pub fn inverse_warp(&self, corners: [[f64; 2]; 4]) -> Option<crate::ops::Homography> {
        let [l, t, w, h] = self.bounds.map(f64::from);
        crate::ops::Homography::from_rect_to_quad([l, t, l + w, t + h], corners)?.inverse()
    }

    pub fn row_bytes(width: i32) -> usize {
        (width.max(0) as usize).div_ceil(8)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        let [left, top, width, height] = self.bounds.map(i64::from);
        let (column, row) = (i64::from(x) - left, i64::from(y) - top);
        if column < 0 || row < 0 || column >= width || row >= height {
            return false;
        }
        let byte = self.bits[row as usize * Self::row_bytes(width as i32) + column as usize / 8];
        byte & (0x80 >> (column % 8)) != 0
    }

    /// The edges between selected and other pixels as closed loops of pixel
    /// corners, the selection on the right of each step; straight runs are
    /// one step. Pixels touching only at a corner are kept apart.
    pub fn outline(&self) -> Vec<Vec<[i32; 2]>> {
        let [left, top, width, height] = self.bounds;
        let [width, height] = [width as usize, height as usize];
        let row_bytes = Self::row_bytes(width as i32);
        let bits = &self.bits;
        let set = |x: usize, y: usize| {
            // Corners sit between pixels, so neighbours go one past either
            // side; those wrap to large values and read as unset.
            x < width && y < height && bits[y * row_bytes + x / 8] & (0x80 >> (x % 8)) != 0
        };
        // Whether each edge along a row (the top edges of rows 0..=height)
        // was traced; loops are started only from those.
        let mut traced = vec![false; (height + 1) * width];
        let empty = vec![0u8; row_bytes];
        let row = |y: usize| {
            if y < height {
                &bits[y * row_bytes..(y + 1) * row_bytes]
            } else {
                &empty[..]
            }
        };
        let mut loops = Vec::new();
        // Every loop has an edge along a row, found a byte at a time.
        for y in 0..=height {
            let (above, below) = (row(y.wrapping_sub(1)), row(y));
            for (byte, (&a, &b)) in above.iter().zip(below).enumerate() {
                let mut changed = a ^ b;
                while changed != 0 {
                    let bit = changed.leading_zeros() as usize;
                    changed &= !(0x80 >> bit);
                    let x = byte * 8 + bit;
                    if x >= width || traced[y * width + x] {
                        continue;
                    }
                    let (start, direction) = if b & (0x80 >> bit) != 0 {
                        ([x, y], RIGHT)
                    } else {
                        ([x + 1, y], LEFT)
                    };
                    let mut corners = Vec::new();
                    let (mut at, mut going) = (start, direction);
                    loop {
                        match going {
                            RIGHT => traced[at[1] * width + at[0]] = true,
                            LEFT => traced[at[1] * width + at[0] - 1] = true,
                            _ => {}
                        }
                        at = [
                            (at[0] as isize + STEP[going][0]) as usize,
                            (at[1] as isize + STEP[going][1]) as usize,
                        ];
                        let [x, y] = at;
                        let [top_left, top_right, bottom_left, bottom_right] = [
                            set(x.wrapping_sub(1), y.wrapping_sub(1)),
                            set(x, y.wrapping_sub(1)),
                            set(x.wrapping_sub(1), y),
                            set(x, y),
                        ];
                        let leaves = [
                            bottom_right && !top_right,
                            bottom_left && !bottom_right,
                            top_left && !bottom_left,
                            top_right && !top_left,
                        ];
                        // A right turn first keeps pixels that meet at a
                        // corner in loops of their own.
                        let turned = [1, 0, 3]
                            .map(|turn| (going + turn) % 4)
                            .into_iter()
                            .find(|&next| leaves[next])
                            .expect("an edge leaves every corner reached");
                        if turned != going {
                            corners.push([left + x as i32, top + y as i32]);
                        }
                        going = turned;
                        if at == start && going == direction {
                            break;
                        }
                    }
                    loops.push(corners);
                }
            }
        }
        loops
    }
}

/// Directions along pixel edges, clockwise on screen (y down), and the step
/// each takes.
const RIGHT: usize = 0;
const LEFT: usize = 2;
const STEP: [[isize; 2]; 4] = [[1, 0], [0, 1], [-1, 0], [0, -1]];

/// A raster image as normalized PNG bytes; decoding is the renderer's job.
#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub size: [u32; 2],
    pub png: Arc<[u8]>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Store {
    pub strokes: HashMap<StrokeId, Stroke>,
    pub masks: HashMap<MaskId, Mask>,
    pub assets: HashMap<AssetId, Asset>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StoreError {
    StrokePoints(StrokeId),
    StrokePoint(StrokeId),
    StrokeWidth(StrokeId),
    StrokeBrush(StrokeId),
    /// The stroke's tip is an image the store does not hold.
    StrokeTip(StrokeId),
    StrokePattern(StrokeId),
    TooManyPoints(usize),
    MaskSize(MaskId),
    MaskBounds(MaskId),
    AssetSize(AssetId),
    TooManyBytes(u64),
    TooManyPixels(u64),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StrokePoints(id) => write!(f, "stroke {} has no points or too many", id.0),
            Self::StrokePoint(id) => write!(f, "stroke {} has a point out of range", id.0),
            Self::StrokeWidth(id) => write!(f, "stroke {} has an invalid width", id.0),
            Self::StrokeBrush(id) => write!(f, "stroke {} has a brush setting out of range", id.0),
            Self::StrokeTip(id) => write!(f, "stroke {} has a missing brush tip image", id.0),
            Self::StrokePattern(id) => write!(f, "stroke {} has an invalid pattern", id.0),
            Self::TooManyPoints(count) => write!(f, "{count} points is over the limit"),
            Self::MaskSize(id) => write!(f, "mask {} does not match its bounds", id.0),
            Self::MaskBounds(id) => write!(f, "mask {} lies outside the largest canvas", id.0),
            Self::AssetSize(_) => write!(f, "an image is empty or over the size limit"),
            Self::TooManyBytes(bytes) => write!(f, "{bytes} bytes of data is over the limit"),
            Self::TooManyPixels(pixels) => write!(f, "{pixels} image pixels is over the limit"),
        }
    }
}

impl std::error::Error for StoreError {}

impl Store {
    /// Bytes held, as stored: 12 per point, mask bits, PNG bytes.
    pub fn bytes(&self) -> u64 {
        let points: usize = self
            .strokes
            .values()
            .map(|stroke| stroke.points.len())
            .sum();
        let masks: usize = self.masks.values().map(|mask| mask.bits.len()).sum();
        let assets: usize = self.assets.values().map(|asset| asset.png.len()).sum();
        (points * 12 + masks + assets) as u64
    }

    /// Checks every item and the totals; for a document just read.
    pub fn validate(&self) -> Result<(), StoreError> {
        for (&id, stroke) in &self.strokes {
            check_stroke(id, stroke)?;
            self.check_tip(id, stroke)?;
        }
        for (&id, mask) in &self.masks {
            check_mask(id, mask)?;
        }
        for (&id, asset) in &self.assets {
            check_asset(id, asset)?;
        }
        self.check_totals()
    }

    /// Whether the image `stroke`'s tip is, if any, is held.
    pub fn check_tip(&self, id: StrokeId, stroke: &Stroke) -> Result<(), StoreError> {
        match stroke.brush.tip_image() {
            Some(asset) if !self.assets.contains_key(&asset) => Err(StoreError::StrokeTip(id)),
            _ => Ok(()),
        }
    }

    /// Checks the totals only, for a store whose items were checked as they
    /// were added.
    pub fn check_totals(&self) -> Result<(), StoreError> {
        let points: usize = self
            .strokes
            .values()
            .map(|stroke| stroke.points.len())
            .sum();
        if points > limits::POINTS {
            return Err(StoreError::TooManyPoints(points));
        }
        let bytes = self.bytes();
        if bytes > limits::BYTES {
            return Err(StoreError::TooManyBytes(bytes));
        }
        check_image_pixels(self.assets.values().map(|asset| asset.size))
    }
}

/// Checks the pixels of images of `sizes` together.
pub fn check_image_pixels(sizes: impl IntoIterator<Item = [u32; 2]>) -> Result<(), StoreError> {
    let pixels = sizes
        .into_iter()
        .map(|[width, height]| u64::from(width) * u64::from(height))
        .fold(0u64, u64::saturating_add);
    if pixels > limits::IMAGE_PIXELS {
        return Err(StoreError::TooManyPixels(pixels));
    }
    Ok(())
}

pub fn check_stroke(id: StrokeId, stroke: &Stroke) -> Result<(), StoreError> {
    if stroke.points.is_empty() || stroke.points.len() > limits::POINTS_PER_STROKE {
        return Err(StoreError::StrokePoints(id));
    }
    let in_range = |value: f32| value.abs() <= limits::COORDINATE;
    if !stroke.points.iter().all(|point| {
        in_range(point.x) && in_range(point.y) && (0.0..=1.0).contains(&point.pressure)
    }) {
        return Err(StoreError::StrokePoint(id));
    }
    if !limits::STROKE_WIDTH.contains(&stroke.width) {
        return Err(StoreError::StrokeWidth(id));
    }
    if !brush_in_range(&stroke.brush) {
        return Err(StoreError::StrokeBrush(id));
    }
    if stroke.pattern.is_some_and(|pattern| !pattern.is_valid()) {
        return Err(StoreError::StrokePattern(id));
    }
    Ok(())
}

/// 2.2.13's `isValidBrushSettings`.
pub fn brush_in_range(brush: &Brush) -> bool {
    let unit = 0.0..=1.0;
    unit.contains(&brush.opacity)
        && brush.flow > 0.0
        && brush.flow <= 1.0
        && unit.contains(&brush.hardness)
        && limits::SPACING.contains(&brush.spacing)
        && limits::SCATTER.contains(&brush.scatter)
        && limits::PARTICLE_SIZE.contains(&brush.particle_size)
        && limits::DENSITY.contains(&brush.density)
        && unit.contains(&brush.size_dynamics)
        && unit.contains(&brush.opacity_dynamics)
        && unit.contains(&brush.size_jitter)
        && limits::WOBBLE_SCALE.contains(&brush.wobble_scale)
        && limits::FADE.contains(&brush.fade)
        && limits::TAPER.contains(&brush.taper_start)
        && limits::TAPER.contains(&brush.taper_end)
        // Its blocks are one size along the stroke, so it could only stop.
        && (brush.engine != BrushEngine::Pixel
            || (brush.fade == 0.0 && brush.taper_start == 0.0 && brush.taper_end == 0.0))
        && match brush.tip {
            TipShape::Round | TipShape::Square => true,
            TipShape::Image { angle, .. } => {
                brush.engine == BrushEngine::Airbrush && limits::TIP_ANGLE.contains(&angle)
            }
        }
}

/// Every mask is a selection of the canvas it was made on, so it lies
/// inside the largest canvas; arithmetic on its bounds cannot overflow.
pub fn check_mask(id: MaskId, mask: &Mask) -> Result<(), StoreError> {
    if !mask_bounds_valid(mask.bounds) {
        return Err(StoreError::MaskBounds(id));
    }
    let [_, _, width, height] = mask.bounds;
    if height as usize * Mask::row_bytes(width) != mask.bits.len() {
        return Err(StoreError::MaskSize(id));
    }
    Ok(())
}

/// Whether `bounds` is a non-empty rectangle inside the largest canvas.
pub fn mask_bounds_valid([left, top, width, height]: [i32; 4]) -> bool {
    let edge = *crate::document::limits::CANVAS_EDGE.end() as i32;
    let within = |start: i32, length: i32| {
        start >= 0 && length > 0 && start.checked_add(length).is_some_and(|end| end <= edge)
    };
    within(left, width) && within(top, height)
}

/// Ids not in use, for new stored data or layers: counting up from past the
/// largest, as ids have always been given, and only if that reaches
/// `u32::MAX`, the gaps below it. The limits keep far fewer ids in use than
/// there are, so there is always one.
pub struct FreeIds<I> {
    used: I,
    next: Option<u32>,
    taken: Vec<u32>,
    /// `used` and `taken` in order, made only once the count runs out.
    sorted: Option<Vec<u32>>,
    gap: u32,
}

impl<I: Iterator<Item = u32> + Clone> FreeIds<I> {
    pub fn new(used: I) -> Self {
        let next = used.clone().max().map_or(Some(0), |max| max.checked_add(1));
        Self {
            used,
            next,
            taken: Vec::new(),
            sorted: None,
            gap: 0,
        }
    }

    pub fn take(&mut self) -> u32 {
        if let Some(id) = self.next {
            self.next = id.checked_add(1);
            self.taken.push(id);
            return id;
        }
        let sorted = self.sorted.get_or_insert_with(|| {
            let mut all: Vec<u32> = self.used.clone().chain(self.taken.drain(..)).collect();
            all.sort_unstable();
            all
        });
        while sorted.binary_search(&self.gap).is_ok() {
            self.gap = self.gap.checked_add(1).expect("the limits leave ids free");
        }
        let id = self.gap;
        sorted.insert(sorted.partition_point(|&used| used < id), id);
        id
    }
}

pub fn check_asset(id: AssetId, asset: &Asset) -> Result<(), StoreError> {
    let pixels = u64::from(asset.size[0]) * u64::from(asset.size[1]);
    if pixels == 0
        || pixels > limits::ASSET_PIXELS
        || asset.size[0] > u32::from(u16::MAX)
        || asset.size[1] > u32::from(u16::MAX)
        || asset.png.is_empty()
    {
        return Err(StoreError::AssetSize(id));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(points: Vec<Point>) -> Stroke {
        Stroke {
            pattern: None,
            points: points.into(),
            color: Rgba8([0, 0, 0, 255]),
            width: 6.0,
            brush: Brush::default(),
            seed: 7,
        }
    }

    fn point(x: f32, y: f32) -> Point {
        Point {
            x,
            y,
            pressure: 0.5,
        }
    }

    #[test]
    fn copying_a_store_shares_its_arrays() {
        let mut store = Store::default();
        store
            .strokes
            .insert(StrokeId(1), stroke(vec![point(1.0, 2.0); 1000]));
        let copy = store.clone();
        assert!(Arc::ptr_eq(
            &store.strokes[&StrokeId(1)].points,
            &copy.strokes[&StrokeId(1)].points
        ));
        assert_eq!(store.bytes(), 12_000);
    }

    #[test]
    fn points_must_be_finite_and_in_range() {
        for bad in [
            point(f32::NAN, 0.0),
            point(40_000.0, 0.0),
            Point {
                x: 0.0,
                y: 0.0,
                pressure: 1.5,
            },
        ] {
            let mut store = Store::default();
            store
                .strokes
                .insert(StrokeId(1), stroke(vec![point(0.0, 0.0), bad]));
            assert_eq!(store.validate(), Err(StoreError::StrokePoint(StrokeId(1))));
        }
        let mut empty = Store::default();
        empty.strokes.insert(StrokeId(1), stroke(vec![]));
        assert_eq!(empty.validate(), Err(StoreError::StrokePoints(StrokeId(1))));
    }

    #[test]
    fn points_are_limited_per_stroke_and_in_total() {
        let mut store = Store::default();
        store.strokes.insert(
            StrokeId(1),
            stroke(vec![point(0.0, 0.0); limits::POINTS_PER_STROKE]),
        );
        assert_eq!(store.validate(), Ok(()));
        store
            .strokes
            .insert(StrokeId(2), stroke(vec![point(0.0, 0.0); 60_000]));
        assert_eq!(store.validate(), Err(StoreError::TooManyPoints(260_000)));
    }

    #[test]
    fn mask_bits_follow_the_bounds() {
        // 10 wide: two bytes a row; pixel 1 of row 0 and pixel 9 of row 1.
        let mask = Mask {
            bounds: [5, 5, 10, 2],
            bits: vec![0b0100_0000, 0, 0, 0b0100_0000].into(),
        };
        assert!(mask.contains(6, 5));
        assert!(mask.contains(14, 6));
        assert!(!mask.contains(5, 5));
        assert!(!mask.contains(15, 6));
        let mut store = Store::default();
        store.masks.insert(MaskId(1), mask);
        assert_eq!(store.validate(), Ok(()));
        store.masks.insert(
            MaskId(2),
            Mask {
                bounds: [0, 0, 10, 2],
                bits: vec![0; 3].into(),
            },
        );
        assert_eq!(store.validate(), Err(StoreError::MaskSize(MaskId(2))));
    }

    #[test]
    fn masks_lie_inside_the_largest_canvas() {
        let edge = 4096;
        let mask = |bounds: [i32; 4]| Mask {
            bounds,
            bits: vec![0; bounds[3].max(0) as usize * Mask::row_bytes(bounds[2])].into(),
        };
        for good in [[0, 0, 8, 1], [edge - 8, edge - 1, 8, 1], [0, 0, edge, edge]] {
            assert_eq!(check_mask(MaskId(1), &mask(good)), Ok(()), "{good:?}");
        }
        for bad in [
            [-1, 0, 8, 1],
            [0, -1, 8, 1],
            [edge - 7, 0, 8, 1],
            [0, edge, 8, 1],
            [i32::MAX - 3, 0, 8, 2],
            [0, i32::MAX, 8, 1],
            [0, 0, 0, 1],
        ] {
            assert_eq!(
                check_mask(MaskId(1), &mask(bad)),
                Err(StoreError::MaskBounds(MaskId(1))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn free_ids_count_up_and_then_fill_gaps() {
        let mut ids = FreeIds::new([3, 1].into_iter());
        assert_eq!([ids.take(), ids.take()], [4, 5]);
        let mut ids = FreeIds::new(std::iter::empty());
        assert_eq!(ids.take(), 0);
        let mut ids = FreeIds::new([u32::MAX - 1, 0, 2].into_iter());
        assert_eq!(
            [ids.take(), ids.take(), ids.take(), ids.take()],
            [u32::MAX, 1, 3, 4]
        );
        let mut ids = FreeIds::new([u32::MAX].into_iter());
        assert_eq!([ids.take(), ids.take()], [0, 1]);
    }

    #[test]
    fn images_are_limited_in_pixels_together() {
        let mut store = Store::default();
        let full = (limits::IMAGE_PIXELS / limits::ASSET_PIXELS) as u8;
        for index in 0..=full {
            store.assets.insert(
                AssetId([index; 32]),
                Asset {
                    size: [4096, 4096],
                    png: vec![1].into(),
                },
            );
            let expected = if index < full {
                Ok(())
            } else {
                Err(StoreError::TooManyPixels(
                    limits::IMAGE_PIXELS + limits::ASSET_PIXELS,
                ))
            };
            assert_eq!(store.check_totals(), expected);
        }
    }

    #[test]
    fn assets_are_limited_in_pixels() {
        let mut store = Store::default();
        let id = AssetId([1; 32]);
        store.assets.insert(
            id,
            Asset {
                size: [4097, 4096],
                png: vec![1].into(),
            },
        );
        assert_eq!(store.validate(), Err(StoreError::AssetSize(id)));
    }
}

#[cfg(test)]
mod image_tips {
    use super::*;

    fn tipped(engine: BrushEngine, angle: f32) -> Stroke {
        Stroke {
            pattern: None,
            points: vec![Point {
                x: 1.0,
                y: 1.0,
                pressure: 1.0,
            }]
            .into(),
            color: Rgba8([0, 0, 0, 255]),
            width: 6.0,
            brush: Brush {
                engine,
                tip: TipShape::Image {
                    asset: AssetId([9; 32]),
                    angle,
                    follow: false,
                },
                ..Brush::DEFAULT
            },
            seed: 1,
        }
    }

    #[test]
    fn an_image_tip_is_an_airbrush_s_turned_less_than_a_full_turn() {
        let ok = |engine, angle| brush_in_range(&tipped(engine, angle).brush);
        assert!(ok(BrushEngine::Airbrush, 0.0));
        assert!(ok(BrushEngine::Airbrush, 359.5));
        assert!(!ok(BrushEngine::Airbrush, 360.0));
        assert!(!ok(BrushEngine::Airbrush, -1.0));
        assert!(!ok(BrushEngine::Airbrush, f32::NAN));
        for engine in [BrushEngine::Line, BrushEngine::Spray, BrushEngine::Pixel] {
            assert!(!ok(engine, 0.0), "{engine:?}");
        }
    }

    #[test]
    fn a_stroke_s_tip_image_must_be_stored() {
        let mut store = Store::default();
        store
            .strokes
            .insert(StrokeId(1), tipped(BrushEngine::Airbrush, 0.0));
        assert_eq!(store.validate(), Err(StoreError::StrokeTip(StrokeId(1))));
        store.assets.insert(
            AssetId([9; 32]),
            Asset {
                size: [2, 2],
                png: vec![1].into(),
            },
        );
        assert_eq!(store.validate(), Ok(()));
    }
}

#[cfg(test)]
mod fade_range {
    use super::*;

    #[test]
    fn a_fade_is_in_range_and_never_on_a_pixel_brush() {
        let with = |engine, fade| Brush {
            engine,
            fade,
            ..Brush::DEFAULT
        };
        assert!(brush_in_range(&with(BrushEngine::Line, 0.0)));
        assert!(brush_in_range(&with(BrushEngine::Line, 2000.0)));
        assert!(!brush_in_range(&with(BrushEngine::Line, 2000.5)));
        assert!(!brush_in_range(&with(BrushEngine::Line, -1.0)));
        assert!(!brush_in_range(&with(BrushEngine::Line, f32::NAN)));
        assert!(brush_in_range(&with(BrushEngine::Pixel, 0.0)));
        assert!(!brush_in_range(&with(BrushEngine::Pixel, 10.0)));
    }
}
