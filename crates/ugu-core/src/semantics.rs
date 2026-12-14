// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The meaning of layer operations, pinned by a reference evaluator.
//!
//! Strokes are rectangles and motion moves a stroke right by its wobble
//! amount on odd frames. That is enough to tell an operation that acts on each
//! frame's result from one that acts on a frozen raster. The real renderer
//! must agree with these results; it is not this code.

use crate::document::{Group, Layer, LayerId, LayerKind};
use crate::ops::*;
use std::collections::HashMap;

const DOCUMENT_WOBBLE: Wobble = Wobble::classic(1.0);
const STILL: Wobble = Wobble::classic(0.0);
const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
const CLEAR: [f32; 4] = [0.0; 4];
/// Frames that keys loop over.
const LOOP: u32 = 8;

/// Premultiplied pixels, row-major.
#[derive(Clone, Debug, PartialEq)]
struct Surface {
    size: [u32; 2],
    pixels: Vec<[f32; 4]>,
}

impl Surface {
    fn new(size: [u32; 2]) -> Self {
        Self {
            size,
            pixels: vec![CLEAR; (size[0] * size[1]) as usize],
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let inside = x >= 0 && y >= 0 && (x as u32) < self.size[0] && (y as u32) < self.size[1];
        inside.then(|| (y as u32 * self.size[0] + x as u32) as usize)
    }

    fn at(&self, x: i32, y: i32) -> [f32; 4] {
        self.index(x, y).map_or(CLEAR, |index| self.pixels[index])
    }

    fn over(&mut self, x: i32, y: i32, source: [f32; 4]) {
        if let Some(index) = self.index(x, y) {
            let below = self.pixels[index];
            self.pixels[index] = std::array::from_fn(|c| source[c] + below[c] * (1.0 - source[3]));
        }
    }

    /// `source` behind what is at `x`, `y`.
    fn under(&mut self, x: i32, y: i32, source: [f32; 4]) {
        if let Some(index) = self.index(x, y) {
            let above = self.pixels[index];
            self.pixels[index] = std::array::from_fn(|c| above[c] + source[c] * (1.0 - above[3]));
        }
    }

    fn set(&mut self, x: i32, y: i32, value: [f32; 4]) {
        if let Some(index) = self.index(x, y) {
            self.pixels[index] = value;
        }
    }

    /// Moved right and down by `by`, transparent where nothing moves in.
    fn shifted(&self, by: [i32; 2]) -> Self {
        let mut moved = Self::new(self.size);
        for y in 0..self.size[1] as i32 {
            for x in 0..self.size[0] as i32 {
                moved.set(x, y, self.at(x - by[0], y - by[1]));
            }
        }
        moved
    }

    fn draw(&mut self, other: &Surface, opacity: f32) {
        for y in 0..self.size[1] as i32 {
            for x in 0..self.size[0] as i32 {
                let source = other.at(x, y);
                self.over(x, y, source.map(|c| c * opacity));
            }
        }
    }

    fn assert_near(&self, other: &Surface) {
        assert_eq!(self.size, other.size);
        for (index, (a, b)) in self.pixels.iter().zip(&other.pixels).enumerate() {
            let close = a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
            assert!(close, "pixel {index}: {a:?} != {b:?}");
        }
    }
}

/// Covers x0..x1, y0..y1.
struct Rect([i32; 4]);

impl Rect {
    fn cells(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        let [x0, y0, x1, y1] = self.0;
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| (x, y)))
    }
}

#[derive(Default)]
struct World {
    strokes: HashMap<StrokeId, (Rect, [f32; 4])>,
    masks: HashMap<MaskId, Rect>,
    /// Each image's width and premultiplied pixels, row by row.
    images: HashMap<AssetId, (i32, Vec<[f32; 4]>)>,
}

impl World {
    fn stroke(&mut self, rect: [i32; 4], color: [f32; 4]) -> StrokeId {
        let id = StrokeId(self.strokes.len() as u32);
        self.strokes.insert(id, (Rect(rect), color));
        id
    }

    fn image(&mut self, width: i32, pixels: Vec<[f32; 4]>) -> AssetId {
        let id = AssetId([self.images.len() as u8; 32]);
        self.images.insert(id, (width, pixels));
        id
    }

    fn mask(&mut self, rect: [i32; 4]) -> MaskId {
        let id = MaskId(self.masks.len() as u32);
        self.masks.insert(id, Rect(rect));
        id
    }

    fn masked(&self, clip: Option<MaskId>, x: i32, y: i32) -> bool {
        clip.is_none_or(|mask| self.masks[&mask].cells().any(|cell| cell == (x, y)))
    }

    fn apply(&self, ops: &[Op], surface: &mut Surface, frame: u32, wobble: Wobble) {
        let mut locked = false;
        for op in ops {
            if locked && matches!(op, Op::Paint { .. } | Op::Fill { .. } | Op::Gradient { .. }) {
                let mut source = Surface::new(surface.size);
                self.apply(std::slice::from_ref(op), &mut source, frame, wobble);
                for (base, ink) in surface.pixels.iter_mut().zip(source.pixels) {
                    *base = std::array::from_fn(|c| ink[c] * base[3] + base[c] * (1.0 - ink[3]));
                }
                continue;
            }
            match op {
                Op::AlphaLock(enabled) => locked = *enabled,
                Op::Paint { stroke, clip } | Op::Erase { stroke, clip } => {
                    let (rect, color) = &self.strokes[stroke];
                    let shift = if frame % 2 == 1 {
                        wobble.amount as i32
                    } else {
                        0
                    };
                    for (x, y) in rect.cells().map(|(x, y)| (x + shift, y)) {
                        if !self.masked(*clip, x, y) {
                            continue;
                        }
                        if matches!(op, Op::Paint { .. }) {
                            surface.over(x, y, *color);
                        } else {
                            surface.set(x, y, CLEAR);
                        }
                    }
                }
                // As 2.2.13 `applyFillStroke`: the colour replaces what the
                // coverage holds, and an antialiased fill goes behind the
                // pixels just outside it, within the clip.
                // A pattern leaves the pixels it does not paint as they were.
                Op::Fill {
                    coverage,
                    color,
                    antialias,
                    clip,
                    behind,
                    pattern,
                    ..
                } => {
                    let [r, g, b, a] = color.0.map(|c| f32::from(c) / 255.0);
                    let color = [r * a, g * a, b * a, a];
                    let reaches = |x: i32, y: i32| {
                        self.masked(*clip, x, y)
                            && pattern.is_none_or(|pattern| pattern.paints(x, y))
                    };
                    let covered: Vec<_> = self.masks[coverage].cells().collect();
                    for &(x, y) in &covered {
                        if !reaches(x, y) {
                            continue;
                        }
                        if *behind {
                            surface.under(x, y, color);
                        } else {
                            surface.set(x, y, color);
                        }
                    }
                    if *antialias {
                        let mut fringe: Vec<_> = covered
                            .iter()
                            .flat_map(|&(x, y)| [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)])
                            .filter(|cell| !covered.contains(cell))
                            .collect();
                        fringe.sort_unstable();
                        fringe.dedup();
                        for (x, y) in fringe {
                            if reaches(x, y) {
                                surface.under(x, y, color);
                            }
                        }
                    }
                }
                // Over what is there within the clip, fixed to the pixel
                // grid; it does not move with motion.
                Op::Gradient { fill, clip } => {
                    let pixels = fill.pixels(surface.size, 1, 1);
                    for (index, pixel) in pixels.into_iter().enumerate() {
                        let width = surface.size[0] as usize;
                        let (x, y) = ((index % width) as i32, (index / width) as i32);
                        if self.masked(*clip, x, y) {
                            surface.over(x, y, pixel.map(|c| f32::from(c) / 255.0));
                        }
                    }
                }
                // Placed by whole pixels, over what is there; it does not
                // move with motion.
                Op::PlaceImage {
                    asset, transform, ..
                } => {
                    let [1.0, 0.0, dx, 0.0, 1.0, dy] = transform.0 else {
                        unreachable!("these tests only translate by whole pixels")
                    };
                    let (width, pixels) = &self.images[asset];
                    for (index, pixel) in pixels.iter().enumerate() {
                        let (x, y) = (index as i32 % width, index as i32 / width);
                        surface.over(x + dx as i32, y + dy as i32, *pixel);
                    }
                }
                Op::TransformSelection {
                    mask,
                    transform,
                    keep_source,
                    ..
                } => {
                    let [1.0, 0.0, dx, 0.0, 1.0, dy] = transform.0 else {
                        unreachable!("these tests only translate by whole pixels")
                    };
                    let cut: Vec<_> = self.masks[mask]
                        .cells()
                        .map(|(x, y)| (x, y, surface.at(x, y)))
                        .collect();
                    if !keep_source {
                        cut.iter().for_each(|&(x, y, _)| surface.set(x, y, CLEAR));
                    }
                    for (x, y, pixel) in cut {
                        surface.over(x + dx as i32, y + dy as i32, pixel);
                    }
                }
                Op::Blend { .. } | Op::FreeTransform { .. } => {}
                Op::ClearSelection { mask } => {
                    self.masks[mask]
                        .cells()
                        .for_each(|(x, y)| surface.set(x, y, CLEAR));
                }
                Op::Crop { offset, size } => {
                    let mut cropped = Surface::new(*size);
                    for y in 0..surface.size[1] as i32 {
                        for x in 0..surface.size[0] as i32 {
                            cropped.set(x + offset[0], y + offset[1], surface.at(x, y));
                        }
                    }
                    *surface = cropped;
                }
                // Nearest by pixel centres, as 2.2.13's `ImageResampler`.
                Op::Resample { size, .. } => {
                    let mut resampled = Surface::new(*size);
                    for y in 0..size[1] {
                        for x in 0..size[0] {
                            let from_x = (2 * x + 1) * surface.size[0] / (2 * size[0]);
                            let from_y = (2 * y + 1) * surface.size[1] / (2 * size[1]);
                            resampled.set(
                                x as i32,
                                y as i32,
                                surface.at(from_x as i32, from_y as i32),
                            );
                        }
                    }
                    *surface = resampled;
                }
                Op::OrientCanvas(orientation) => {
                    let [w, h] = surface.size;
                    let next = orientation.new_size(surface.size);
                    let mut out = Surface::new(next);
                    for y in 0..h {
                        for x in 0..w {
                            let (nx, ny) = match orientation {
                                crate::ops::Orientation::FlipHorizontal => (w - 1 - x, y),
                                crate::ops::Orientation::FlipVertical => (x, h - 1 - y),
                                crate::ops::Orientation::RotateCw90 => (h - 1 - y, x),
                                crate::ops::Orientation::RotateCcw90 => (y, w - 1 - x),
                                crate::ops::Orientation::Rotate180 => (w - 1 - x, h - 1 - y),
                            };
                            out.set(nx as i32, ny as i32, surface.at(x as i32, y as i32));
                        }
                    }
                    *surface = out;
                }
                Op::Isolated(section) => {
                    let mut isolated = Surface::new(surface.size);
                    self.apply(
                        &section.ops,
                        &mut isolated,
                        frame,
                        section.wobble.unwrap_or(DOCUMENT_WOBBLE),
                    );
                    assert_eq!(isolated.size, surface.size, "a section changed the canvas");
                    surface.draw(&isolated, section.opacity);
                }
            }
        }
    }

    fn layer(&self, layer: &PaintLayer, frame: u32) -> Surface {
        let mut surface = Surface::new(layer.initial_size);
        self.apply(
            &layer.ops,
            &mut surface,
            frame,
            layer.wobble.unwrap_or(DOCUMENT_WOBBLE),
        );
        surface
    }

    /// Normal layers only, bottom first.
    fn document(&self, layers: &[&PaintLayer], frame: u32) -> Surface {
        let mut document = Surface::new(layers[0].final_size());
        for layer in layers {
            assert_eq!(layer.blend, Blend::Normal);
            document.draw(&self.layer(layer, frame), layer.opacity);
        }
        document
    }

    /// A layer tree over `background`, walked the way 2.2.13 composites it:
    /// each group on its own surface, each unclipped shown layer becoming
    /// the base that the clipped layers after it are cut to.
    fn tree(&self, layers: &[Layer], frame: u32, background: [f32; 4]) -> Surface {
        let size = self.size_of(layers);
        let mut result = Surface::new(size);
        result.pixels.fill(background);
        self.children(layers, frame, [0, 0], &mut result);
        result
    }

    fn size_of(&self, layers: &[Layer]) -> [u32; 2] {
        match &layers.first().expect("a layer").kind {
            LayerKind::Paint(paint) => paint.final_size(),
            LayerKind::Group(group) => self.size_of(&group.children),
            LayerKind::Filter(_) => self.size_of(&layers[1..]),
        }
    }

    /// `shift` is how far the groups holding `layers` move them on `frame`;
    /// keys here only move by whole pixels.
    fn children(&self, layers: &[Layer], frame: u32, shift: [i32; 2], result: &mut Surface) {
        let mut base: Option<(Surface, f32)> = None;
        for layer in layers {
            let (blend, opacity, clipped) = (layer.blend(), layer.opacity(), layer.clip_to_below());
            if let LayerKind::Filter(filter) = &layer.kind {
                if layer.visible && opacity > 0.0 {
                    let cut = match (&base, clipped) {
                        (_, false) => None,
                        (Some(base), true) => Some(base),
                        (None, true) => continue,
                    };
                    filtered(&filter.effect, blend, opacity, cut, result);
                }
                // Not a base: what is clipped after it is cut to the base
                // below it.
                continue;
            }
            if !layer.visible || opacity <= 0.0 {
                if !clipped {
                    base = None;
                }
                continue;
            }
            let own = layer
                .keys()
                .pose(frame, LOOP)
                .map_or([0, 0], |pose| pose.offset.map(|value| value as i32));
            let shift = [shift[0] + own[0], shift[1] + own[1]];
            let mut image = match &layer.kind {
                LayerKind::Paint(paint) => self.layer(paint, frame).shifted(shift),
                LayerKind::Group(group) => {
                    let mut surface = Surface::new(result.size);
                    let shown: Vec<Layer> = group
                        .children
                        .iter()
                        .filter(|child| group.shows(child.id, frame))
                        .cloned()
                        .collect();
                    self.children(&shown, frame, shift, &mut surface);
                    surface
                }
                LayerKind::Filter(_) => unreachable!("handled above"),
            };
            if clipped {
                let Some((base, base_opacity)) = &base else {
                    continue;
                };
                for (pixel, below) in image.pixels.iter_mut().zip(&base.pixels) {
                    *pixel = pixel.map(|c| c * below[3] * base_opacity);
                }
            }
            for (target, source) in result.pixels.iter_mut().zip(&image.pixels) {
                *target = blend_over(blend, source.map(|c| c * opacity), *target);
            }
            if !clipped {
                base = Some((image, opacity));
            }
        }
    }
}

/// `result` changed by `effect`: its colour blended over each pixel with
/// `mode`, then mixed in by `opacity` (times the base's alpha and opacity
/// when cut to `base`), keeping each pixel's alpha. The effect covers each
/// pixel exactly as the pixel does, so their straight colours blend as if
/// both were opaque.
fn filtered(
    effect: &crate::filter::Effect,
    mode: Blend,
    opacity: f32,
    base: Option<&(Surface, f32)>,
    result: &mut Surface,
) {
    let kernel = effect.kernel(1);
    let width = result.size[0];
    for (index, pixel) in result.pixels.iter_mut().enumerate() {
        let (x, y) = (index as u32 % width, index as u32 / width);
        let bytes = pixel.map(|c| (c * 255.0).round() as u8);
        let Some(made) = kernel.made(x, y, bytes) else {
            continue;
        };
        let made = made.map(|c| c as f32 / 65_025.0);
        let straight = [0, 1, 2].map(|c| pixel[c] / pixel[3]);
        let opaque = blend_over(
            mode,
            [made[0], made[1], made[2], 1.0],
            [straight[0], straight[1], straight[2], 1.0],
        );
        let mut changed = opaque.map(|c| c * pixel[3]);
        changed[3] = pixel[3];
        let share = opacity
            * base.map_or(1.0, |(base, base_opacity)| {
                base.pixels[index][3] * base_opacity
            });
        *pixel =
            std::array::from_fn(|c| pixel[c] + (changed[c].min(changed[3]) - pixel[c]) * share);
    }
}

/// Premultiplied `source` over `backdrop` with a separable W3C blend mode.
fn blend_over(mode: Blend, source: [f32; 4], backdrop: [f32; 4]) -> [f32; 4] {
    let (sa, ba) = (source[3], backdrop[3]);
    let mixed = |s: f32, b: f32| match mode {
        Blend::Normal | Blend::Through => s * ba,
        Blend::Multiply => s * b,
        Blend::Screen => s * ba + b * sa - s * b,
        Blend::Overlay if 2.0 * b <= ba => 2.0 * s * b,
        Blend::Overlay => sa * ba - 2.0 * (ba - b) * (sa - s),
        Blend::Darken => (s * ba).min(b * sa),
        Blend::Lighten => (s * ba).max(b * sa),
        Blend::Add | Blend::AddGlow => (s * ba + b * sa).min(sa * ba),
        _ => s * ba,
    };
    let mut out = [0.0; 4];
    for c in 0..3 {
        out[c] = source[c] * (1.0 - ba) + backdrop[c] * (1.0 - sa) + mixed(source[c], backdrop[c]);
    }
    out[3] = sa + ba - sa * ba;
    out
}

fn layer(ops: Vec<Op>, size: [u32; 2]) -> PaintLayer {
    PaintLayer {
        layer_color: None,
        outline: None,
        ops,
        opacity: 1.0,
        blend: Blend::Normal,
        clip_to_below: false,
        wobble: Some(STILL),
        initial_size: size,
        keys: Default::default(),
    }
}

fn paint(stroke: StrokeId) -> Op {
    Op::Paint { stroke, clip: None }
}

fn erase(stroke: StrokeId) -> Op {
    Op::Erase { stroke, clip: None }
}

#[test]
fn an_eraser_reaches_only_what_came_before_it() {
    let mut world = World::default();
    let before = world.stroke([0, 0, 4, 1], RED);
    let eraser = world.stroke([0, 0, 4, 1], CLEAR);
    let after = world.stroke([2, 0, 4, 1], BLUE);
    let result = world.layer(
        &layer(vec![paint(before), erase(eraser), paint(after)], [4, 1]),
        0,
    );
    assert_eq!(result.at(0, 0), CLEAR);
    assert_eq!(result.at(2, 0), BLUE);
}

#[test]
fn merging_keeps_every_frame_and_each_eraser_in_its_own_layer() {
    let mut world = World::default();
    let lower_line = world.stroke([0, 0, 6, 2], RED);
    let lower_eraser = world.stroke([0, 0, 1, 2], CLEAR);
    let upper_line = world.stroke([2, 1, 5, 3], BLUE);
    // Without isolation this would also erase the lower layer's red.
    let upper_eraser = world.stroke([3, 0, 5, 3], CLEAR);
    let mut below = layer(vec![paint(lower_line), erase(lower_eraser)], [6, 3]);
    below.opacity = 0.5;
    below.wobble = None;
    let mut above = layer(vec![paint(upper_line), erase(upper_eraser)], [6, 3]);
    above.opacity = 0.75;
    above.wobble = Some(Wobble::classic(2.0));

    let merged = merge_down(&below, &above, MaskId(999), false).unwrap();
    for frame in 0..4 {
        world
            .document(&[&merged], frame)
            .assert_near(&world.document(&[&below, &above], frame));
    }
    assert_eq!(world.layer(&merged, 0).at(3, 0), RED.map(|c| c * 0.5));
}

#[test]
fn an_eraser_added_after_a_merge_reaches_both_layers() {
    let mut world = World::default();
    let lower_line = world.stroke([0, 0, 4, 1], RED);
    let upper_line = world.stroke([0, 1, 4, 2], BLUE);
    let eraser = world.stroke([0, 0, 2, 2], CLEAR);
    let below = layer(vec![paint(lower_line)], [4, 2]);
    let above = layer(vec![paint(upper_line)], [4, 2]);
    let mut merged = merge_down(&below, &above, MaskId(999), false).unwrap();
    merged.ops.push(erase(eraser));
    let result = world.layer(&merged, 0);
    assert_eq!([result.at(0, 0), result.at(0, 1)], [CLEAR, CLEAR]);
    assert_eq!([result.at(3, 0), result.at(3, 1)], [RED, BLUE]);
}

#[test]
fn merging_refuses_what_it_cannot_keep() {
    let below = layer(vec![], [4, 4]);
    let mut multiply = below.clone();
    multiply.blend = Blend::Multiply;
    assert_eq!(
        merge_down(&below, &multiply, MaskId(999), false),
        Err(MergeRefusal::Blend)
    );
    let mut clipped = below.clone();
    clipped.clip_to_below = true;
    assert_eq!(
        merge_down(&below, &clipped, MaskId(999), false),
        Err(MergeRefusal::Clipping)
    );
    let other_canvas = layer(vec![], [8, 8]);
    assert_eq!(
        merge_down(&below, &other_canvas, MaskId(999), false),
        Err(MergeRefusal::CanvasEpoch)
    );
    let cropping = layer(
        vec![Op::Crop {
            offset: [0, 0],
            size: [4, 4],
        }],
        [4, 4],
    );
    assert_eq!(
        merge_down(&below, &cropping, MaskId(999), false),
        Err(MergeRefusal::CanvasChange)
    );
    let mut translucent_cropping = cropping.clone();
    translucent_cropping.opacity = 0.5;
    assert_eq!(
        merge_down(&translucent_cropping, &below, MaskId(999), false),
        Err(MergeRefusal::CanvasChange)
    );
    assert!(merge_down(&cropping, &below, MaskId(999), false).is_ok());
}

#[test]
fn a_selection_transform_moves_each_frames_own_result() {
    let mut world = World::default();
    let moving = world.stroke([1, 0, 3, 1], RED);
    let later = world.stroke([0, 0, 1, 1], BLUE);
    let row = world.mask([0, 0, 6, 1]);
    let mut moved = layer(
        vec![
            paint(moving),
            Op::TransformSelection {
                mask: row,
                transform: Affine::translation(0.0, 2.0),
                sampling: Sampling::Nearest,
                keep_source: false,
            },
            paint(later),
        ],
        [6, 3],
    );
    moved.wobble = Some(Wobble::classic(1.0));
    let even = world.layer(&moved, 0);
    let odd = world.layer(&moved, 1);
    // Frame 1's stroke sits one pixel right, and the moved copy follows it
    // rather than repeating frame 0's raster.
    assert_eq!(
        [even.at(1, 2), even.at(2, 2), even.at(3, 2)],
        [RED, RED, CLEAR]
    );
    assert_eq!(
        [odd.at(1, 2), odd.at(2, 2), odd.at(3, 2)],
        [CLEAR, RED, RED]
    );
    // A stroke after the transform is not moved by it.
    assert_eq!(even.at(0, 0), BLUE);
    assert_eq!(even.at(1, 0), CLEAR);
}

#[test]
fn a_fill_keeps_its_coverage_while_lines_move() {
    let mut world = World::default();
    let outline = world.stroke([0, 0, 1, 3], BLUE);
    let inside = world.mask([1, 0, 3, 3]);
    let fill = Op::Fill {
        follow: None,
        pattern: None,
        coverage: inside,
        color: Rgba8([0, 255, 0, 255]),
        antialias: false,
        clip: None,
        behind: false,
    };
    let mut filled = layer(vec![fill, paint(outline)], [4, 3]);
    filled.wobble = Some(Wobble::classic(1.0));
    let even = world.layer(&filled, 0);
    let odd = world.layer(&filled, 1);
    assert_eq!(
        [even.at(0, 1), even.at(1, 1), even.at(2, 1)],
        [BLUE, GREEN, GREEN]
    );
    // The outline moved over the fill; the fill did not move or refill.
    assert_eq!(
        [odd.at(0, 1), odd.at(1, 1), odd.at(2, 1), odd.at(3, 1)],
        [CLEAR, BLUE, GREEN, CLEAR]
    );
}

#[test]
fn a_gradient_lies_over_the_layer_within_its_clip_and_stays_put() {
    use crate::filter::{Dither, Gradient, Quantize, Stop, UNIT};
    use crate::gradient::{GradientFill, SUBPIXEL, Shape, Spread};
    let mut world = World::default();
    let under = world.stroke([0, 0, 5, 1], RED);
    let inside = world.mask([1, 0, 4, 1]);
    // Clear to opaque blue, from the left edge to x = 5.
    let fill = GradientFill {
        gradient: Gradient {
            stops: vec![
                Stop {
                    at: 0,
                    color: Rgba8([0, 0, 255, 0]),
                },
                Stop {
                    at: UNIT,
                    color: Rgba8([0, 0, 255, 255]),
                },
            ],
        },
        shape: Shape::Linear,
        from: [0, 0],
        to: [5 * SUBPIXEL, 0],
        quantize: Quantize::Smooth,
        spread: Spread::Ordered(Dither::None),
    };
    let pixels = fill.pixels([6, 1], 1, 1);
    let gradient = Op::Gradient {
        fill: Box::new(fill),
        clip: Some(inside),
    };
    let mut layered = layer(vec![paint(under), gradient], [6, 1]);
    layered.wobble = Some(Wobble::classic(1.0));
    for frame in [0, 1] {
        let result = world.layer(&layered, frame);
        let shift = frame as i32;
        for x in 1..4 {
            let [r, g, b, a] = pixels[x as usize].map(|c| f32::from(c) / 255.0);
            let red = if (shift..5 + shift).contains(&x) {
                1.0 - a
            } else {
                0.0
            };
            let expected = [r + red, g, b, a + red];
            let got = result.at(x, 0);
            assert!(
                got.iter()
                    .zip(expected)
                    .all(|(got, want)| (got - want).abs() < 1e-6),
                "frame {frame}, x {x}: {got:?} {expected:?}"
            );
        }
        // Outside the clip, the red alone, moving as strokes do.
        assert_eq!(result.at(4, 0), RED);
        assert_eq!(result.at(0, 0), if shift == 0 { RED } else { CLEAR });
    }
}

#[test]
fn a_fill_replaces_what_it_covers_and_goes_behind_its_edge() {
    let mut world = World::default();
    let under = world.stroke([0, 0, 5, 1], RED);
    let inside = world.mask([1, 0, 3, 1]);
    let half_green = Rgba8([0, 255, 0, 128]);
    let fill = |antialias| Op::Fill {
        follow: None,
        pattern: None,
        coverage: inside,
        color: half_green,
        antialias,
        clip: None,
        behind: false,
    };
    let green = [0.0, 128.0 / 255.0, 0.0, 128.0 / 255.0];
    let plain = world.layer(&layer(vec![paint(under), fill(false)], [6, 1]), 0);
    // Replaced, not put over the red.
    assert_eq!(
        [
            plain.at(0, 0),
            plain.at(1, 0),
            plain.at(2, 0),
            plain.at(3, 0)
        ],
        [RED, green, green, RED]
    );
    let smooth = world.layer(&layer(vec![paint(under), fill(true)], [6, 1]), 0);
    // Behind the opaque red next to it, and alone where nothing was.
    assert_eq!(
        [smooth.at(0, 0), smooth.at(3, 0), smooth.at(5, 0)],
        [RED, RED, CLEAR]
    );
    let lone = world.layer(&layer(vec![fill(true)], [6, 1]), 0);
    assert_eq!(
        [lone.at(0, 0), lone.at(3, 0), lone.at(4, 0)],
        [green, green, CLEAR]
    );
}

#[test]
fn an_image_goes_over_what_came_before_and_under_what_follows() {
    let mut world = World::default();
    let under = world.stroke([0, 0, 4, 1], RED);
    let over = world.stroke([3, 0, 4, 1], BLUE);
    let half = [0.0, 0.5, 0.0, 0.5];
    let image = world.image(2, vec![GREEN, half]);
    let placed = Op::PlaceImage {
        asset: image,
        transform: Affine::translation(1.0, 0.0),
        sampling: Sampling::Nearest,
    };
    let mut ops = layer(vec![paint(under), placed, paint(over)], [5, 1]);
    ops.wobble = Some(Wobble::classic(1.0));
    let even = world.layer(&ops, 0);
    let odd = world.layer(&ops, 1);
    let red_under_half = [0.5, 0.5, 0.0, 1.0];
    assert_eq!(
        [even.at(0, 0), even.at(1, 0), even.at(2, 0), even.at(3, 0)],
        [RED, GREEN, red_under_half, BLUE]
    );
    // The strokes moved; the image stayed where it was placed.
    assert_eq!(
        [odd.at(1, 0), odd.at(2, 0), odd.at(4, 0)],
        [GREEN, red_under_half, BLUE]
    );
}

#[test]
fn a_crop_moves_the_canvas_and_a_resample_scales_what_came_before() {
    let mut world = World::default();
    let first = world.stroke([0, 0, 2, 2], RED);
    let after_crop = world.stroke([0, 0, 2, 2], BLUE);
    let after_resample = world.stroke([2, 2, 3, 3], GREEN);
    let ops = vec![
        paint(first),
        Op::Crop {
            offset: [2, 2],
            size: [6, 6],
        },
        paint(after_crop),
        Op::Resample {
            size: [3, 3],
            sampling: Sampling::Nearest,
        },
        paint(after_resample),
    ];
    let edited = layer(ops, [4, 4]);
    assert_eq!(edited.final_size(), [3, 3]);
    let result = world.layer(&edited, 0);
    // Red was at 2..4 after the crop and lands on pixel 1 at half size; blue
    // was drawn in the cropped canvas's coordinates; green after the resample.
    assert_eq!(
        [result.at(0, 0), result.at(1, 1), result.at(2, 2)],
        [BLUE, RED, GREEN]
    );
}

/// A shown paint layer in a tree, drawing `strokes`.
fn shown(id: u32, strokes: &[StrokeId], size: [u32; 2]) -> Layer {
    Layer {
        id: LayerId(id),
        name: String::new(),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Paint(layer(strokes.iter().copied().map(paint).collect(), size)),
    }
}

fn with(mut layer: Layer, update: impl FnOnce(&mut PaintLayer)) -> Layer {
    if let LayerKind::Paint(paint) = &mut layer.kind {
        update(paint);
    }
    layer
}

fn clipped(layer: Layer) -> Layer {
    with(layer, |paint| paint.clip_to_below = true)
}

#[test]
fn a_clipped_layer_shows_only_where_its_base_is() {
    let mut world = World::default();
    let base = world.stroke([0, 0, 2, 1], RED);
    let over = world.stroke([0, 0, 4, 1], BLUE);
    let layers = [
        with(shown(1, &[base], [4, 1]), |paint| paint.opacity = 0.5),
        clipped(shown(2, &[over], [4, 1])),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    // Blue is cut to the base's alpha times its opacity, then goes over it.
    assert_eq!(result.at(0, 0), [0.25, 0.0, 0.5, 0.75]);
    assert_eq!(result.at(2, 0), CLEAR);
}

#[test]
fn clipped_layers_in_a_row_share_one_base() {
    let mut world = World::default();
    let base = world.stroke([0, 0, 2, 1], RED);
    let first = world.stroke([0, 0, 1, 1], BLUE);
    let second = world.stroke([1, 0, 3, 1], GREEN);
    let mut hidden = clipped(shown(3, &[first], [3, 1]));
    hidden.visible = false;
    let layers = [
        shown(1, &[base], [3, 1]),
        clipped(shown(2, &[first], [3, 1])),
        hidden,
        clipped(shown(4, &[second], [3, 1])),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    // The second is cut to the red base, not to the blue layer below it.
    assert_eq!(
        [result.at(0, 0), result.at(1, 0), result.at(2, 0)],
        [BLUE, GREEN, CLEAR]
    );
}

#[test]
fn a_hidden_or_empty_base_hides_what_is_clipped_to_it() {
    let mut world = World::default();
    let under = world.stroke([0, 0, 2, 1], GREEN);
    let base = world.stroke([0, 0, 2, 1], RED);
    let over = world.stroke([0, 0, 2, 1], BLUE);
    let mut hidden = shown(2, &[base], [2, 1]);
    hidden.visible = false;
    let bases = [
        hidden,
        with(shown(2, &[base], [2, 1]), |paint| paint.opacity = 0.0),
        shown(2, &[], [2, 1]),
    ];
    for base in bases {
        let layers = [
            shown(1, &[under], [2, 1]),
            base,
            clipped(shown(3, &[over], [2, 1])),
        ];
        let result = world.tree(&layers, 0, CLEAR);
        assert_eq!([result.at(0, 0), result.at(1, 0)], [GREEN, GREEN]);
    }
}

#[test]
fn a_group_is_drawn_on_its_own_surface() {
    let mut world = World::default();
    let red = world.stroke([0, 0, 2, 1], RED);
    let blue = world.stroke([1, 0, 2, 1], BLUE);
    let green = world.stroke([0, 0, 2, 1], GREEN);
    let group = |blend| Layer {
        id: LayerId(10),
        name: String::new(),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 1.0,
            blend,
            clip_to_below: false,
            children: vec![
                shown(2, &[blue], [2, 1]),
                with(shown(3, &[green], [2, 1]), |paint| {
                    paint.blend = Blend::Multiply
                }),
            ],
            cels: None,
            keys: Default::default(),
        }),
    };
    let black = [0.0, 0.0, 0.0, 1.0];
    // The Multiply layer multiplies only the blue inside the group; where the
    // group is empty, green goes over the red below unchanged.
    let normal = world.tree(&[shown(1, &[red], [2, 1]), group(Blend::Normal)], 0, CLEAR);
    assert_eq!([normal.at(0, 0), normal.at(1, 0)], [GREEN, black]);
    // The group's own blend mode is what reaches the layers below.
    let multiplied = world.tree(
        &[shown(1, &[red], [2, 1]), group(Blend::Multiply)],
        0,
        CLEAR,
    );
    assert_eq!([multiplied.at(0, 0), multiplied.at(1, 0)], [black, black]);
}

/// A filter layer mapping lightness from black to white over `colors`.
fn map_filter(
    id: u32,
    colors: [[u8; 4]; 2],
    update: impl FnOnce(&mut crate::document::FilterLayer),
) -> Layer {
    use crate::filter::{Dither, Effect, Gradient, Quantize, Stop, UNIT};
    let mut filter = crate::document::FilterLayer {
        opacity: 1.0,
        blend: Blend::Normal,
        clip_to_below: false,
        keys: Default::default(),
        effect: Effect::GradientMap {
            gradient: Gradient {
                stops: vec![
                    Stop {
                        at: 0,
                        color: Rgba8(colors[0]),
                    },
                    Stop {
                        at: UNIT,
                        color: Rgba8(colors[1]),
                    },
                ],
            },
            quantize: Quantize::Smooth,
            dither: Dither::None,
        },
    };
    update(&mut filter);
    Layer {
        id: LayerId(id),
        name: String::new(),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Filter(filter),
    }
}

/// Maps black to red and white to blue.
const RED_TO_BLUE: [[u8; 4]; 2] = [[255, 0, 0, 255], [0, 0, 255, 255]];

#[test]
fn a_filter_changes_what_is_below_it_in_its_group_and_keeps_alpha() {
    let mut world = World::default();
    let white = world.stroke([0, 0, 1, 1], [1.0; 4]);
    let faint = world.stroke([1, 0, 2, 1], [0.0, 0.0, 0.0, 0.5]);
    let after = world.stroke([2, 0, 3, 1], [1.0; 4]);
    let layers = [
        shown(1, &[white, faint], [4, 1]),
        map_filter(2, RED_TO_BLUE, |_| {}),
        shown(3, &[after], [4, 1]),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    assert_eq!(result.at(0, 0), BLUE);
    // Black at half alpha maps to red at half alpha.
    assert_eq!(result.at(1, 0), [0.5, 0.0, 0.0, 0.5]);
    // Above the filter and outside what is drawn, nothing changes.
    assert_eq!(result.at(2, 0), [1.0; 4]);
    assert_eq!(result.at(3, 0), CLEAR);
    // In a group, it reaches only the group's layers.
    let group = Layer {
        id: LayerId(10),
        name: String::new(),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            children: vec![map_filter(2, RED_TO_BLUE, |_| {})],
            cels: None,
            keys: Default::default(),
        }),
    };
    let result = world.tree(&[shown(1, &[white], [4, 1]), group], 0, CLEAR);
    assert_eq!(result.at(0, 0), [1.0; 4]);
}

#[test]
fn a_filter_fades_by_opacity_and_is_cut_but_is_no_base() {
    let mut world = World::default();
    let white = world.stroke([0, 0, 2, 1], [1.0; 4]);
    let base = world.stroke([0, 0, 1, 1], GREEN);
    let over = world.stroke([0, 0, 2, 1], [1.0; 4]);
    let half = world.tree(
        &[
            shown(1, &[white], [2, 1]),
            map_filter(2, RED_TO_BLUE, |filter| filter.opacity = 0.5),
        ],
        0,
        CLEAR,
    );
    assert_eq!(half.at(0, 0), [0.5, 0.5, 1.0, 1.0]);
    // Cut to the green base below it, and the white layer clipped after the
    // filter is cut to that base too.
    let layers = [
        shown(1, &[white], [2, 1]),
        shown(2, &[base], [2, 1]),
        map_filter(3, [[0, 0, 0, 255], [0, 0, 0, 255]], |filter| {
            filter.clip_to_below = true
        }),
        clipped(shown(4, &[over], [2, 1])),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    assert_eq!([result.at(0, 0), result.at(1, 0)], [[1.0; 4], [1.0; 4]]);
    let layers = [
        shown(1, &[white], [2, 1]),
        shown(2, &[base], [2, 1]),
        map_filter(3, [[0, 0, 0, 255], [0, 0, 0, 255]], |filter| {
            filter.clip_to_below = true
        }),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    assert_eq!(
        [result.at(0, 0), result.at(1, 0)],
        [[0.0, 0.0, 0.0, 1.0], [1.0; 4]]
    );
}

#[test]
fn a_filter_blends_its_colour_with_a_half_covered_pixel_as_if_both_were_opaque() {
    let mut world = World::default();
    let faint = world.stroke([0, 0, 1, 1], [0.0, 0.0, 0.0, 0.5]);
    let result = world.tree(
        &[
            shown(1, &[faint], [1, 1]),
            map_filter(2, RED_TO_BLUE, |filter| filter.blend = Blend::Multiply),
        ],
        0,
        CLEAR,
    );
    // Black times red is black, still half covered.
    assert_eq!(result.at(0, 0), [0.0, 0.0, 0.0, 0.5]);
}

#[test]
fn blend_modes_follow_the_w3c_formulas() {
    let backdrop = [0.6, 0.2, 0.4, 1.0];
    let source = [0.5, 0.5, 0.25, 1.0];
    let near = |a: [f32; 4], b: [f32; 4]| {
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6),
            "{a:?} != {b:?}"
        );
    };
    near(blend_over(Blend::Normal, source, backdrop), source);
    near(
        blend_over(Blend::Multiply, source, backdrop),
        [0.3, 0.1, 0.1, 1.0],
    );
    near(
        blend_over(Blend::Screen, source, backdrop),
        [0.8, 0.6, 0.55, 1.0],
    );
    // Overlay multiplies where the backdrop is dark and screens where light.
    near(
        blend_over(Blend::Overlay, source, backdrop),
        [0.6, 0.2, 0.2, 1.0],
    );
    // Half-covered source: the uncovered half shows the backdrop.
    near(
        blend_over(Blend::Multiply, source.map(|c| c * 0.5), backdrop),
        [0.45, 0.15, 0.25, 1.0],
    );
}

fn keyed(mut layer: Layer, keys: &[(u32, i32)]) -> Layer {
    for &(frame, x) in keys {
        layer.keys_mut().set(crate::keys::Key {
            frame,
            pose: crate::keys::Pose {
                offset: [f64::from(x), 0.0],
                ..crate::keys::Pose::REST
            },
            ease: crate::keys::Ease::Hold,
        });
    }
    layer
}

fn group_of(id: u32, children: Vec<Layer>, cels: Option<Vec<crate::keys::Exposure>>) -> Layer {
    Layer {
        id: LayerId(id),
        name: String::new(),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            children,
            keys: Default::default(),
            cels,
        }),
    }
}

#[test]
fn a_key_moves_a_layer_and_a_group_key_moves_each_layer_it_holds() {
    let mut world = World::default();
    let red = world.stroke([0, 0, 1, 1], RED);
    let blue = world.stroke([0, 0, 1, 1], BLUE);
    let group = keyed(
        group_of(
            10,
            vec![
                shown(1, &[red], [6, 1]),
                keyed(shown(2, &[blue], [6, 1]), &[(0, 2)]),
            ],
            None,
        ),
        &[(0, 1), (4, 3)],
    );
    let at = |frame| {
        let result = world.tree(std::slice::from_ref(&group), frame, CLEAR);
        (0..6).map(|x| result.at(x, 0)).collect::<Vec<_>>()
    };
    // Frame 0: the group moves both by 1, the blue layer by 2 more.
    assert_eq!(at(0), [CLEAR, RED, CLEAR, BLUE, CLEAR, CLEAR]);
    // Frame 5 holds the second key: what moves out of the canvas is gone.
    assert_eq!(at(5), [CLEAR, CLEAR, CLEAR, RED, CLEAR, BLUE]);
}

#[test]
fn a_layer_clipped_to_a_moved_base_is_cut_where_the_base_moved_to() {
    let mut world = World::default();
    let red = world.stroke([0, 0, 1, 1], RED);
    let blue = world.stroke([0, 0, 3, 1], BLUE);
    let layers = [
        keyed(shown(1, &[red], [3, 1]), &[(0, 2)]),
        clipped(shown(2, &[blue], [3, 1])),
    ];
    let result = world.tree(&layers, 0, CLEAR);
    assert_eq!(
        [result.at(0, 0), result.at(1, 0), result.at(2, 0)],
        [CLEAR, CLEAR, BLUE]
    );
}

#[test]
fn an_animation_folder_shows_the_cel_exposed_on_each_frame() {
    use crate::keys::Exposure;
    let mut world = World::default();
    let red = world.stroke([0, 0, 1, 1], RED);
    let blue = world.stroke([1, 0, 2, 1], BLUE);
    let exposures = vec![
        Exposure {
            frame: 2,
            cel: Some(LayerId(1)),
        },
        Exposure {
            frame: 4,
            cel: Some(LayerId(2)),
        },
        Exposure {
            frame: 6,
            cel: None,
        },
    ];
    let folder = group_of(
        10,
        vec![shown(1, &[red], [2, 1]), shown(2, &[blue], [2, 1])],
        Some(exposures),
    );
    let at = |frame| {
        let result = world.tree(std::slice::from_ref(&folder), frame, CLEAR);
        [result.at(0, 0), result.at(1, 0)]
    };
    assert_eq!(at(0), [CLEAR, CLEAR]);
    assert_eq!(at(2), [RED, CLEAR]);
    assert_eq!(at(5), [CLEAR, BLUE]);
    assert_eq!(at(7), [CLEAR, CLEAR]);
}
