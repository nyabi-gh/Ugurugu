// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A pending transform shown on the edited layer before it is in the
//! document. The moved part is drawn with the steps the renderer draws
//! `TransformSelection` with, over the layer as it was when the transform
//! began, and only where the shown result changes, so a drag redraws the
//! selection rather than the layer. While it is dragged, a `Glance` shows it
//! only where it is seen and no larger than it is seen.

use std::sync::Arc;

use ugu_core::ops::{self, Sampling};
use ugu_core::store::Mask;
use vello_cpu::color::{AlphaColor, Srgb};
use vello_cpu::kurbo::{Affine, BezPath, Rect};
use vello_cpu::peniko::{ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, Pixmap, RasterizerSettings, RenderContext, Resources};

use crate::compose::{Split, clamp, paint};
use crate::composite::{self, Put, Source};
use crate::document::{affine, moved_bounds, quality};
use crate::mask::Runs;
use crate::raster::{PixelRect, document_level};
use crate::stream::Held;
use crate::tile::{Pixel, TiledSurface};

/// The first operation of a duplicate: cancel restores the old tiles,
/// apply extends the layer's render extent to include this copy too.
struct Pin {
    original: Arc<TiledSurface>,
    reached: Option<[f64; 4]>,
}

pub struct Moving {
    original: Arc<TiledSurface>,
    pin: Option<Pin>,
    mask: Mask,
    runs: Runs,
    area: BezPath,
    /// Left, top, right, bottom of the selected pixels.
    bounds: [f64; 4],
    /// Isolated samples of the original layer, reused for the whole drag.
    source: Option<(Arc<Pixmap>, Affine)>,
    /// The moved pixels, premultiplied, and how much of each the moved
    /// selection covers, in its alpha.
    moved: Pixmap,
    cover: Pixmap,
    /// What differs from `original` now.
    shown: Option<PixelRect>,
    /// Document bounds reached by the shown transform (affine or free), if any.
    reached_bounds: Option<[f64; 4]>,
    threads: u16,
    context: RenderContext,
    resources: Resources,
}

fn union(a: Option<PixelRect>, b: Option<PixelRect>) -> Option<PixelRect> {
    match (a, b) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (a, None) => a,
        (None, b) => b,
    }
}

fn update_rows(
    surface: &mut TiledSurface,
    rect: PixelRect,
    threads: u16,
    put: impl Fn(u32, &mut [Pixel]) + Sync,
) {
    let [left, top, right, bottom] = rect;
    if threads <= 1 || (right - left) * (bottom - top) <= 65_536 {
        for (y, line) in surface.rows_mut(rect) {
            put(y, line);
        }
        return;
    }
    let mut rows: Vec<_> = surface.rows_mut(rect).collect();
    let chunk = rows.len().div_ceil(usize::from(threads));
    std::thread::scope(|scope| {
        for part in rows.chunks_mut(chunk) {
            scope.spawn(|| {
                for (y, line) in part {
                    put(*y, line);
                }
            });
        }
    });
}

impl Moving {
    pub fn mask(&self) -> &Mask {
        &self.mask
    }

    /// Draws the selected part of `original` moved by `transform` into
    /// `self.moved` and how much of each pixel the moved selection covers
    /// into `self.cover`, both then covering `rect`; `false` when no pixel of
    /// the layer lands there. They stay apart because Vello mixes a clip's
    /// edge with what is below in one step.
    fn draw(&mut self, transform: Affine, quality: ImageQuality, rect: PixelRect) -> bool {
        let size = self.original.size();
        if self.source.is_none() && clamp(self.bounds, size).is_none() {
            return false;
        }
        let (source, offset) = self.source.get_or_insert_with(|| {
            let mut samples =
                self.runs
                    .isolated_with(size.map(|edge| edge as u16), [0, 0], 1, |x, y, dst| {
                        dst.fill([0; 4]);
                        let right = (x + dst.len()) as u32;
                        for (left, pixels) in self.original.row(y as u32, x as u32, right) {
                            let from = left as usize - x;
                            dst[from..from + pixels.len()].copy_from_slice(pixels);
                        }
                    });
            let offset = crate::mask::trim_samples(&mut samples);
            (Arc::new(samples), offset)
        });
        let [width, height] = [rect[2] - rect[0], rect[3] - rect[1]].map(|edge| edge as u16);
        let moved = Affine::translate((-f64::from(rect[0]), -f64::from(rect[1]))) * transform;
        let image = Image {
            image: ImageSource::Pixmap(source.clone()),
            sampler: ImageSampler {
                quality,
                ..ImageSampler::default()
            },
        };
        let image_rect = Rect::new(
            0.0,
            0.0,
            f64::from(source.width()),
            f64::from(source.height()),
        );
        self.moved.resize(width, height);
        self.cover.resize(width, height);
        self.context.reset_and_resize(width, height);
        self.context.set_transform(moved * *offset);
        self.context.set_paint(image);
        self.context.fill_rect(&image_rect);
        self.context.flush();
        self.context.render_with(
            &mut self.moved,
            &mut self.resources,
            RasterizerSettings::default(),
        );
        self.context.reset_and_resize(width, height);
        self.context.set_transform(moved);
        self.context.set_paint(AlphaColor::<Srgb>::WHITE);
        self.context.fill_path(&self.area);
        self.context.flush();
        self.context.render_with(
            &mut self.cover,
            &mut self.resources,
            RasterizerSettings::default(),
        );
        true
    }
}

impl Split {
    /// Starts showing a transform of `mask`'s part of the edited layer;
    /// `None` when the layer is not shown or the mask is empty.
    pub fn begin_move(&self, mask: &Mask, threads: u16) -> Option<Moving> {
        let Held::Tiles(surface) = &self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let runs = Runs::from_mask(mask);
        let bounds = runs.bounds()?.map(f64::from);
        Some(Moving {
            original: surface.clone(),
            pin: None,
            mask: mask.clone(),
            area: runs.path(),
            runs,
            bounds,
            source: None,
            moved: Pixmap::new(1, 1),
            cover: Pixmap::new(1, 1),
            shown: None,
            reached_bounds: None,
            context: crate::raster::context(document_level(), threads),
            threads,
            resources: Resources::new(),
        })
    }

    /// Pin the original with the same first operation as commit. The new
    /// move samples that result, but cancellation restores the unpinned tiles.
    pub fn begin_baked_move(
        &mut self,
        own: ops::Affine,
        sampling: Sampling,
        mask: &Mask,
        threads: u16,
    ) -> Option<Moving> {
        let Held::Tiles(surface) = &self.sources[self.edited?] else {
            return None;
        };
        let all = ugu_core::selection::Selection::all(surface.size())?;
        let mut pin = self.begin_move(all.mask(), threads)?;
        self.show_move(&mut pin, own, sampling, false);
        let Some(mut moving) = self.begin_move(mask, threads) else {
            self.end_move(pin, false);
            return None;
        };
        moving.pin = Some(Pin {
            original: pin.original,
            reached: pin.reached_bounds,
        });
        Some(moving)
    }

    /// Starts showing `moving` within `rect` of the canvas at 1/`shrink` of
    /// its size; `None` when the edited layer is not shown or `rect` is
    /// empty.
    pub fn glance(
        &self,
        moving: &Moving,
        rect: PixelRect,
        shrink: u32,
        threads: u16,
    ) -> Option<Glance> {
        let edited = self.edited?;
        let size = moving.original.size();
        let puts: Vec<_> = self
            .puts
            .iter()
            .map(|put| match put {
                Put::Over(composite) => Put::Over(crate::plan::Composite {
                    moved: None,
                    ..*composite
                }),
                Put::Filter(kernel, composite) => {
                    Put::Filter(Arc::new(kernel.shrunk(shrink)), *composite)
                }
                Put::MaskedFilter(kernel, composite, inverted) => {
                    Put::MaskedFilter(Arc::new(kernel.shrunk(shrink)), *composite, *inverted)
                }
                put => put.clone(),
            })
            .collect();
        let view = aligned(rect, shrink, size)?;
        let rect = composite::expanded(&puts, view, size, shrink);
        // Include the repeated edge samples and a transparent tap beyond
        // them, matching the full-size transform before trimming.
        let [l, t, r, b] = moving.bounds;
        let selected = aligned(
            clamp([l - 1.0, t - 1.0, r + 1.0, b + 1.0], size)?,
            shrink,
            size,
        )?;
        let count = usize::from(threads.max(1));
        let [left, right] = [rect[0], rect[2]];
        let mut moved_by_source = vec![None; self.sources.len()];
        let mut source_index = 0;
        for put in &self.puts {
            match put {
                Put::Over(composite) => {
                    if let Some(slot) = moved_by_source.get_mut(source_index) {
                        *slot = composite.moved;
                    }
                    source_index += 1;
                }
                Put::Backdrop
                | Put::Base(_)
                | Put::Mask(_)
                | Put::EndThrough(Some(_))
                | Put::MaskedFilter(..) => source_index += 1,
                Put::Begin
                | Put::BeginThrough
                | Put::EndThrough(None)
                | Put::End(_)
                | Put::Filter(..) => {}
            }
        }
        if moved_by_source[edited].is_some() {
            return None;
        }
        let (original, runs) = (&moving.original, &moving.runs);
        let sources = self
            .sources
            .iter()
            .enumerate()
            .map(|(index, held)| {
                if index == edited {
                    return Pixmap::new(1, 1);
                }
                let moved = moved_by_source[index];
                reduce(rect, shrink, count, |y, line| {
                    if let Some(moved) = moved {
                        let source = match held {
                            Held::Tiles(surface) => Source::Tiles(surface),
                            Held::Whole(pixmap) => Source::Whole(pixmap),
                        };
                        let row = crate::transform::row(
                            source,
                            &moved,
                            y as usize,
                            left as usize,
                            right as usize,
                            None,
                        );
                        line.copy_from_slice(&row);
                        return;
                    }
                    match held {
                        Held::Tiles(surface) => tiles_row(surface, y, left, line),
                        Held::Whole(pixmap) => {
                            let width = usize::from(pixmap.width());
                            let from = y as usize * width + left as usize;
                            let pixels = pixmap.data_as_u8_slice().as_chunks::<4>().0;
                            line.copy_from_slice(&pixels[from..from + (right - left) as usize]);
                        }
                    }
                })
            })
            .collect();
        let kept = reduce(rect, shrink, count, |y, line| {
            tiles_row(original, y, left, line);
        });
        let cleared = reduce(rect, shrink, count, |y, line| {
            tiles_row(original, y, left, line);
            for &[from, to] in runs.row(y as i32) {
                let span =
                    |edge: i32| (edge.clamp(left as i32, right as i32) - left as i32) as usize;
                line[span(from)..span(to)].fill([0; 4]);
            }
        });
        let mask = &moving.mask;
        let mut source = reduce(selected, shrink, count, |y, line| {
            tiles_row(original, y, selected[0], line);
            for (offset, px) in line.iter_mut().enumerate() {
                let x = selected[0] as i32 + offset as i32;
                let y = y as i32;
                if !mask.contains(x, y) {
                    *px = crate::mask::edge_sample(|u, v| mask.contains(u, v), x, y)
                        .filter(|&[u, v]| {
                            (0..size[0] as i32).contains(&u) && (0..size[1] as i32).contains(&v)
                        })
                        .map_or([0; 4], |[u, v]| original.pixel(u as u32, v as u32));
                }
            }
        });
        let from_source = Affine::translate((f64::from(selected[0]), f64::from(selected[1])))
            * Affine::scale(f64::from(shrink))
            * crate::mask::trim_samples(&mut source);
        let out = Pixmap::new(kept.width(), kept.height());
        Some(Glance {
            view,
            rect,
            shrink,
            puts,
            background: self.background,
            sources,
            edited,
            kept,
            cleared,
            source: Arc::new(source),
            from_source,
            area: moving.area.clone(),
            bounds: moving.bounds,
            shown: None,
            moved: Pixmap::new(1, 1),
            cover: Pixmap::new(1, 1),
            context: crate::raster::context(document_level(), threads),
            resources: Resources::new(),
            threads: count,
            out,
        })
    }

    /// Shows the edited layer as `TransformSelection` with these values
    /// would draw it. Returns the pixels it changed.
    pub fn show_move(
        &mut self,
        moving: &mut Moving,
        transform: ops::Affine,
        sampling: Sampling,
        keep_source: bool,
    ) -> Option<PixelRect> {
        let size = moving.original.size();
        let transformed = transform != ops::Affine::IDENTITY;
        moving.reached_bounds = transformed.then(|| moved_bounds(moving.bounds, affine(transform)));
        // Where the part lands on the canvas; nowhere when it is moved off it.
        let moved = transformed
            .then(|| {
                let kurbo = affine(transform);
                let rect = clamp(moved_bounds(moving.bounds, kurbo), size)?;
                moving
                    .draw(kurbo, quality(sampling, transform), rect)
                    .then_some(rect)
            })
            .flatten();
        let cleared = (transformed && !keep_source)
            .then(|| clamp(moving.bounds, size))
            .flatten();
        let now = union(moved, cleared);
        let rect = union(moving.shown, now)?;
        moving.shown = now;
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        surface.ensure(rect);
        let [left, _, right, _] = rect;
        let moved_width = usize::from(moving.moved.width());
        let moved_pixels = moving.moved.data_as_u8_slice().as_chunks::<4>().0;
        let cover = moving.cover.data_as_u8_slice().as_chunks::<4>().0;
        let (original, runs) = (&moving.original, &moving.runs);
        let put = |y: u32, line: &mut [[u8; 4]]| {
            line.fill([0; 4]);
            for (x, part) in original.row(y, left, right) {
                let from = (x - left) as usize;
                line[from..from + part.len()].copy_from_slice(part);
            }
            if !transformed {
                return;
            }
            if !keep_source {
                for &[from, to] in runs.row(y as i32) {
                    let span =
                        |edge: i32| (edge.clamp(left as i32, right as i32) - left as i32) as usize;
                    line[span(from)..span(to)].fill([0; 4]);
                }
            }
            if let Some(moved) = moved
                && (moved[1]..moved[3]).contains(&y)
            {
                let row = (y - moved[1]) as usize * moved_width;
                let span = row..row + (moved[2] - moved[0]) as usize;
                let target = &mut line[(moved[0] - left) as usize..(moved[2] - left) as usize];
                for (target, (source, cover)) in target
                    .iter_mut()
                    .zip(moved_pixels[span.clone()].iter().zip(&cover[span]))
                {
                    if cover[3] != 0 {
                        paint(target, *source, cover[3]);
                    }
                }
            }
        };
        update_rows(surface, rect, moving.threads, put);
        self.clear_edited_painted();
        Some(rect)
    }

    /// Shows the edited layer as [`ugu_core::ops::Op::FreeTransform`] with
    /// `corners` (`[TL, TR, BR, BL]`). Returns the pixels it changed.
    pub fn show_free_move(
        &mut self,
        moving: &mut Moving,
        corners: [[f64; 2]; 4],
        sampling: Sampling,
        keep_source: bool,
    ) -> Option<PixelRect> {
        let size = moving.original.size();
        let moved = clamp(ops::quad_bounds(corners), size);
        let cleared = (!keep_source).then(|| clamp(moving.bounds, size)).flatten();
        let now = union(moved, cleared);
        let rect = union(moving.shown, now)?;
        moving.shown = now;
        moving.reached_bounds = Some(ops::quad_bounds(corners));
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        surface.ensure(rect);
        let [left, _, right, _] = rect;
        let original = &moving.original;
        let warp = crate::free_warp::warp_rows(
            size.map(|v| v as usize),
            [0, 0],
            1,
            &moving.mask,
            crate::free_warp::Warp::Preview(corners),
            sampling,
            keep_source,
            |x, y| original.pixel(x as u32, y as u32),
        );
        update_rows(surface, rect, moving.threads, |y, line| {
            line.fill([0; 4]);
            for (x, part) in original.row(y, left, right) {
                let start = (x - left) as usize;
                line[start..start + part.len()].copy_from_slice(part);
            }
            warp(y as usize, left as usize, line);
        });
        self.clear_edited_painted();
        Some(rect)
    }

    /// Ends showing a transform: when it is applied the shown pixels stay,
    /// otherwise the layer as it was comes back. Returns the pixels changed.
    pub fn end_move(&mut self, moving: Moving, applied: bool) -> Option<PixelRect> {
        if applied {
            if let Some(bounds) = moving.pin.and_then(|pin| pin.reached) {
                self.reaches(bounds);
            }
            if let Some(bounds) = moving.reached_bounds {
                self.reaches(bounds);
            }
            self.clear_edited_painted();
            return None;
        }
        let edited = self.edited?;
        let changed = if let Some(pin) = moving.pin {
            let [w, h] = pin.original.size();
            self.sources[edited] = Held::Tiles(pin.original);
            Some([0, 0, w, h])
        } else {
            self.sources[edited] = Held::Tiles(moving.original);
            moving.shown
        };
        self.clear_edited_painted();
        changed
    }
}

/// A pending transform while it is dragged: the split within `rect` of the
/// canvas, each `shrink`² pixels averaged into one, put together the same
/// way with the moved part drawn as small. The edited layer itself is left
/// for `show_move` when the drag ends; averaging before blending makes this
/// differ from the full image made smaller by a level or so.
pub struct Glance {
    /// The requested view, and its input including the filter halo.
    view: PixelRect,
    rect: PixelRect,
    shrink: u32,
    puts: Vec<Put>,
    background: Option<Pixel>,
    sources: Vec<Pixmap>,
    edited: usize,
    /// The edited layer as the transform began, and without the selected
    /// part.
    kept: Pixmap,
    cleared: Pixmap,
    /// The edited layer around the selection, and where it starts on the
    /// canvas.
    source: Arc<Pixmap>,
    from_source: Affine,
    area: BezPath,
    bounds: [f64; 4],
    /// Where the moved part was last drawn, and whether the selected part
    /// also stayed.
    shown: Option<(Option<PixelRect>, bool)>,
    moved: Pixmap,
    cover: Pixmap,
    context: RenderContext,
    resources: Resources,
    threads: usize,
    out: Pixmap,
}

impl Glance {
    /// The pixels shown.
    pub fn pixels(&self) -> &Pixmap {
        &self.out
    }

    /// Where the pixels start on the canvas.
    pub fn origin(&self) -> [u32; 2] {
        [self.rect[0], self.rect[1]]
    }

    /// How many canvas pixels each pixel shown spans each way.
    pub fn shrink(&self) -> u32 {
        self.shrink
    }

    /// The canvas rectangle and shrink it was made for.
    pub fn view(&self) -> (PixelRect, u32) {
        (self.view, self.shrink)
    }

    /// Shows the transform as `show_move` would, smaller. Returns the
    /// pixels shown that changed.
    pub fn show(
        &mut self,
        transform: ops::Affine,
        sampling: Sampling,
        keep_source: bool,
    ) -> Option<PixelRect> {
        let size = [self.out.width(), self.out.height()].map(u32::from);
        let shrink = f64::from(self.shrink);
        let view = Affine::scale(1.0 / shrink)
            * Affine::translate((-f64::from(self.rect[0]), -f64::from(self.rect[1])));
        let moving = transform != ops::Affine::IDENTITY;
        let keep = keep_source || !moving;
        let kurbo = view * affine(transform);
        let moved = moving
            .then(|| clamp(moved_bounds(self.bounds, kurbo), size))
            .flatten();
        // Start at the same canvas tile even if the viewport clips a
        // move. Vello interpolation rounds differently when panning would
        // change where a scanline starts.
        let bounds = moved_bounds(self.bounds, kurbo);
        let [dx, dy] = std::array::from_fn(|axis| {
            let available = self.origin()[axis] / self.shrink % crate::document::TILE_EDGE;
            let before_view = (1.0 - bounds[axis].floor()).max(0.) as u32;
            available.min(before_view)
        });
        let moved = moved.filter(|&[l, t, r, b]| {
            let shifted = Affine::translate((f64::from(dx), f64::from(dy))) * kurbo;
            self.draw(
                shifted,
                quality(sampling, transform),
                [l, t, r + dx, b + dy],
            )
        });
        let changed = match self.shown {
            Some((before, kept)) if kept == keep => union(before, moved),
            _ => Some([0, 0, size[0], size[1]]),
        };
        self.shown = Some((moved, keep));
        let rect = changed?;
        let [left, top, right, bottom] = rect.map(|edge| edge as usize);
        let width = size[0] as usize;
        let edited = &mut self.sources[self.edited];
        if [edited.width(), edited.height()] != [self.out.width(), self.out.height()] {
            *edited = Pixmap::new(self.out.width(), self.out.height());
        }
        let base = if keep { &self.kept } else { &self.cleared };
        let base = base.data_as_u8_slice().as_chunks::<4>().0;
        let moved_width = usize::from(self.moved.width());
        let moved_pixels = self.moved.data_as_u8_slice().as_chunks::<4>().0;
        let cover = self.cover.data_as_u8_slice().as_chunks::<4>().0;
        let rows = edited.data_as_u8_slice_mut().as_chunks_mut::<4>().0
            [top * width..bottom * width]
            .chunks_exact_mut(width);
        let put = |y: usize, line: &mut [Pixel]| {
            line[left..right].copy_from_slice(&base[y * width + left..y * width + right]);
            let Some([from, high, to, low]) = moved.map(|rect| rect.map(|edge| edge as usize))
            else {
                return;
            };
            if (high..low).contains(&y) {
                let row = (y - high + dy as usize) * moved_width + dx as usize;
                for (target, (source, cover)) in line[from..to].iter_mut().zip(
                    moved_pixels[row..row + to - from]
                        .iter()
                        .zip(&cover[row..row + to - from]),
                ) {
                    if cover[3] != 0 {
                        paint(target, *source, cover[3]);
                    }
                }
            }
        };
        let mut rows: Vec<_> = rows.enumerate().collect();
        let chunk = rows.len().div_ceil(self.threads).max(1);
        std::thread::scope(|scope| {
            for part in rows.chunks_mut(chunk) {
                scope.spawn(|| {
                    for (row, line) in part {
                        put(top + *row, line);
                    }
                });
            }
        });
        let sources: Vec<Source<'_>> = self.sources.iter().map(Source::Whole).collect();
        let rect = composite::expanded(&self.puts, rect, size, 1);
        composite::evaluate_at(
            &self.puts,
            self.background,
            &sources,
            rect,
            &mut self.out,
            self.threads,
            [self.rect[0], self.rect[1]].map(|edge| edge / self.shrink),
        );
        Some(rect)
    }

    /// Draws the selected part moved by `transform` (canvas to shown
    /// pixels) into `self.moved` and its cover into `self.cover`, both then
    /// covering `rect`, as `Moving::draw` does; `false` when nothing lands
    /// there.
    fn draw(&mut self, transform: Affine, quality: ImageQuality, rect: PixelRect) -> bool {
        let [width, height] = [rect[2] - rect[0], rect[3] - rect[1]].map(|edge| edge as u16);
        if width == 0 || height == 0 {
            return false;
        }
        let shift = Affine::translate((-f64::from(rect[0]), -f64::from(rect[1])));
        let placed = shift * transform * self.from_source;
        let image = Image {
            image: ImageSource::Pixmap(self.source.clone()),
            sampler: ImageSampler {
                quality,
                ..ImageSampler::default()
            },
        };
        let image_rect = Rect::new(
            0.0,
            0.0,
            f64::from(self.source.width()),
            f64::from(self.source.height()),
        );
        self.moved.resize(width, height);
        self.cover.resize(width, height);
        self.context.reset_and_resize(width, height);
        self.context.set_transform(placed);
        self.context.set_paint(image);
        self.context.fill_rect(&image_rect);
        self.context.flush();
        self.context.render_with(
            &mut self.moved,
            &mut self.resources,
            RasterizerSettings::default(),
        );
        self.context.reset_and_resize(width, height);
        self.context.set_transform(shift * transform);
        self.context.set_paint(AlphaColor::<Srgb>::WHITE);
        self.context.fill_path(&self.area);
        self.context.flush();
        self.context.render_with(
            &mut self.cover,
            &mut self.resources,
            RasterizerSettings::default(),
        );
        true
    }
}

/// `rect` with its left and top moved out to a multiple of `shrink`, within
/// a canvas of `size`; `None` when empty.
fn aligned(rect: PixelRect, shrink: u32, size: [u32; 2]) -> Option<PixelRect> {
    let rect = [
        rect[0] / shrink * shrink,
        rect[1] / shrink * shrink,
        rect[2].min(size[0]),
        rect[3].min(size[1]),
    ];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

/// Row `y` of `surface` from `left` into `line`, transparent where nothing
/// is drawn.
fn tiles_row(surface: &TiledSurface, y: u32, left: u32, line: &mut [Pixel]) {
    line.fill([0; 4]);
    let right = left + line.len() as u32;
    for (x, part) in surface.row(y, left, right) {
        let from = (x - left) as usize;
        line[from..from + part.len()].copy_from_slice(part);
    }
}

/// `rect` of a canvas with each `shrink`² block of premultiplied pixels
/// averaged into one; a block cut by the canvas edge averages the pixels it
/// has. `row` fills a canvas row of `rect` given its y.
fn reduce(
    rect: PixelRect,
    shrink: u32,
    threads: usize,
    row: impl Fn(u32, &mut [Pixel]) + Sync,
) -> Pixmap {
    let [left, top, right, bottom] = rect;
    let span = (right - left) as usize;
    let block = shrink as usize;
    let width = span.div_ceil(block);
    let height = (bottom - top).div_ceil(shrink) as usize;
    let mut out = Pixmap::new(width as u16, height as u16);
    let lines = out.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    let per = height.div_ceil(threads.max(1)).max(1);
    let row = &row;
    std::thread::scope(|scope| {
        for (part, chunk) in lines.chunks_mut(per * width).enumerate() {
            scope.spawn(move || {
                let mut line = vec![[0; 4]; span];
                let mut sums = vec![[0u32; 4]; width];
                for (index, target) in chunk.chunks_exact_mut(width).enumerate() {
                    let first = top + ((part * per + index) * block) as u32;
                    let last = (first + shrink).min(bottom);
                    sums.fill([0; 4]);
                    for y in first..last {
                        row(y, &mut line);
                        if block == 1 {
                            target.copy_from_slice(&line);
                            continue;
                        }
                        for (sum, pixels) in sums.iter_mut().zip(line.chunks(block)) {
                            for pixel in pixels {
                                for channel in 0..4 {
                                    sum[channel] += u32::from(pixel[channel]);
                                }
                            }
                        }
                    }
                    if block == 1 {
                        continue;
                    }
                    let rows = last - first;
                    for (x, (target, sum)) in target.iter_mut().zip(&sums).enumerate() {
                        let count = rows * (span - x * block).min(block) as u32;
                        *target = sum.map(|value| ((value + count / 2) / count) as u8);
                    }
                }
            });
        }
    });
    out
}
