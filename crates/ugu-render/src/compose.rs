// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The canvas while it is edited: the frame's render plan and every layer's
//! own surface, kept so that a stroke changes one surface and the shown
//! image is put together again only where it changed, by the same
//! compositor as a full render.
//!
//! Pixel arithmetic follows Vello's u8 pipeline (`(a·b + 255) >> 8` for a
//! normalised product), so a stroke added to a surface is within one level
//! of what drawing that layer again gives.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use ugu_core::document::{Document, LayerId, LayerKind};
use ugu_core::history::LayerRevisions;
use ugu_core::ops::Wobble;
use ugu_core::pattern::Pattern;
use ugu_core::store::{BrushEngine, Mask, Stroke};
use vello_common::geometry::RectU16;
use vello_common::strip::{StripFillSegment, visit_strip_fill_segments};
use vello_common::strip_generator::{StripGenerator, StripStorage};
use vello_common::tile::Tile;
use vello_cpu::color::AlphaColor;
use vello_cpu::kurbo::Affine;
use vello_cpu::peniko::Fill;
use vello_cpu::{Pixmap, RasterizerSettings, RenderContext, RenderSettings, Resources};

use crate::composite::{self, Overlay, Put, Source};
use crate::dab::{self, Assets, Dab};
use crate::document::{DocumentRenderer, Purpose, drawn_from, tiles_reached};
use crate::live::LiveStroke;
use crate::mask::Runs;
use crate::outline::{Look, Scratch};
use crate::patterned::paints;
use crate::pixel;
use crate::plan::{RenderPlan, SourceKind};
use crate::raster::{PixelRect, document_level};
use crate::stream::Held;
use crate::stroke::{self, Pen, Resampler};
use crate::tile::{Coverage, TiledSurface};
use crate::transform::Moved;

/// `a·b/255` as Vello's u8 pipeline rounds it.
fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 255) >> 8) as u8
}

/// Source atop the original pixel. Round the sum once so the destination
/// alpha is exact even after repeated strokes on a translucent edge.
pub(crate) fn atop(base: &[u8], source: &[u8]) -> [u8; 4] {
    let mut result = [0, 0, 0, base[3]];
    for c in 0..3 {
        let sum = u32::from(source[c]) * u32::from(base[3])
            + u32::from(base[c]) * u32::from(255 - source[3]);
        result[c] = ((sum + 127) / 255) as u8;
    }
    result
}

pub(crate) fn recolor(pixel: &mut [u8; 4], locked: bool, apply: impl FnOnce(&mut [u8; 4])) {
    if !locked {
        apply(pixel);
    } else if pixel[3] != 0 {
        let mut source = [0; 4];
        apply(&mut source);
        *pixel = atop(pixel, &source);
    }
}

/// Premultiplied `source` over `target`.
pub fn src_over(target: &mut [u8], source: &[u8]) {
    let keep = 255 - source[3];
    for channel in 0..4 {
        target[channel] = source[channel] + mul(keep, target[channel]);
    }
}

/// Premultiplied `source` behind `target`.
pub fn dest_over(target: &mut [u8], source: [u8; 4]) {
    let keep = 255 - target[3];
    for channel in 0..4 {
        target[channel] = target[channel].saturating_add(mul(keep, source[channel]));
    }
}

/// Removes `alpha` of `target`.
pub fn dest_out(target: &mut [u8], alpha: u8) {
    let keep = 255 - alpha;
    for value in target.iter_mut().take(4) {
        *value = mul(keep, *value);
    }
}

/// Paints premultiplied `color` over `target` where a shape covers `cover`
/// of the pixel, with Vello's formula for antialiased edges. Vello fills
/// spans it knows are fully covered with plain `src_over`, which can round
/// one level differently; which pixels those are depends on its tiling.
pub fn paint(target: &mut [u8], color: [u8; 4], cover: u8) {
    if cover == 255 {
        src_over(target, &color);
        return;
    }
    let keep = u16::from(255 - mul(color[3], cover));
    for channel in 0..4 {
        let mixed =
            u16::from(target[channel]) * keep + u16::from(color[channel]) * u16::from(cover);
        target[channel] = ((mixed + 255) >> 8) as u8;
    }
}

/// Erases with premultiplied `color`'s alpha where a shape covers `cover`.
pub fn erase(target: &mut [u8], color: [u8; 4], cover: u8) {
    dest_out(target, mul(cover, color[3]));
}

/// Whether a stroke cut to `clip` reaches the pixel at `x`, `y`.
pub fn inside(clip: Option<&Mask>, x: usize, y: usize) -> bool {
    clip.is_none_or(|clip| clip.contains(x as i32, y as i32))
}

/// Vello's premultiplied bytes for a straight colour.
// Called for every pixel of a decoded image, which took 70% longer to decode
// without the hint once this module grew (evidence.md section 92).
#[inline]
pub fn premultiplied([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let color = AlphaColor::<vello_cpu::color::Srgb>::from_rgba8(r, g, b, a)
        .premultiply()
        .to_rgba8();
    [color.r, color.g, color.b, color.a]
}

pub(crate) fn union_rect(a: PixelRect, b: PixelRect) -> PixelRect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Split long diagonals into cells that fit a single composite job.
/// Disjoint strokes inside the same cell still have independent bounds.
#[derive(Default)]
struct BlendDamage {
    cells: std::collections::BTreeMap<(u32, u32), Vec<PixelRect>>,
}

impl BlendDamage {
    fn add(&mut self, [l, t, r, b]: PixelRect) {
        const EDGE: u32 = 256;
        for y in t / EDGE..b.div_ceil(EDGE) {
            for x in l / EDGE..r.div_ceil(EDGE) {
                let mut part = [
                    l.max(x * EDGE),
                    t.max(y * EDGE),
                    r.min((x + 1) * EDGE),
                    b.min((y + 1) * EDGE),
                ];
                let cell = self.cells.entry((y, x)).or_default();
                // A union can reach a rectangle skipped earlier in the same cell.
                loop {
                    let before = cell.len();
                    cell.retain(|&other| {
                        let separate = other[2] < part[0]
                            || part[2] < other[0]
                            || other[3] < part[1]
                            || part[3] < other[1];
                        if !separate {
                            part = union_rect(part, other);
                        }
                        separate
                    });
                    if cell.len() == before {
                        break;
                    }
                }
                cell.push(part);
            }
        }
    }

    fn rects(&self) -> impl Iterator<Item = PixelRect> + '_ {
        self.cells.values().flatten().copied()
    }
}

/// Snapshot of the edited layer's tiles taken before a live blend drag.
pub struct Blending {
    original: Arc<TiledSurface>,
    mirrored: BlendDamage,
    shown: Option<PixelRect>,
}

pub struct Split {
    canvas: [u32; 2],
    pub(crate) alpha_locked: bool,
    on_mask: bool,
    pub layer: LayerId,
    cycle: u32,
    wobble: bool,
    /// Stroke sampling frame, independent of the selected cel.
    pub frame: u32,
    /// How the shown image is put together.
    pub puts: Vec<Put>,
    /// Premultiplied; `None` when the first step lays the background.
    pub background: Option<[u8; 4]>,
    /// One per step that takes a source, in order.
    pub sources: Vec<Held>,
    /// The edited layer among the sources; `None` when it is not shown.
    pub edited: Option<usize>,
    /// What each entry of `sources` holds (`Layer` or `Mask`), when every
    /// source is kept apart; `None` when sources below were put together
    /// ahead of time.
    pub layers: Option<Vec<crate::plan::SourceKind>>,
    /// Where the edited layer's pixels are shown on this frame; `None`
    /// where they are drawn.
    pub moved: Option<Moved>,
    /// The tiles a full render draws the edited layer's pixels on (left,
    /// top, right, bottom); `None` while nothing of it is drawn. Lines are
    /// stamped as drawn from their corner, as Vello rounds a line's edge by
    /// where it is drawn from, and at the aliasing threshold that turns a
    /// whole pixel.
    pub reached: Option<[u32; 4]>,
    /// Something stamped reached tiles left of or above `reached`, so a
    /// full render now draws what was there before from elsewhere, which
    /// can round apart: the split is to be drawn again.
    pub redraw: bool,
    /// The edited layer as it is shown, when it has an outline.
    outline: Option<EditedOutline>,
    /// Non-transparent bounds per source in its own pixels, worked out when
    /// asked and cleared when the edited layer changes.
    painted: Vec<OnceLock<Option<[u32; 4]>>>,
    /// What the paint layers not held on their own cover, when sources were
    /// put together ahead of time.
    coverage: HashMap<SourceKind, Coverage>,
    placements: HashMap<LayerId, Moved>,
}

/// The edited layer over its outline, kept up to date by
/// `Split::refresh_outline`.
struct EditedOutline {
    look: Look,
    surface: TiledSurface,
    scratch: Scratch,
    threads: usize,
}

impl Split {
    /// Reuse the current frame when the only change is one blank paint
    /// layer. A reduced split may already have combined its neighbours.
    pub fn with_blank_layer(
        &self,
        document: &Document,
        plan: &RenderPlan,
        layer: LayerId,
    ) -> Option<Self> {
        let inserted = document.layer(layer)?;
        let LayerKind::Paint(paint) = &inserted.kind else {
            return None;
        };
        if self.redraw
            || self.on_mask
            || self.has_outline()
            || self.cycle != plan.frame
            || self.wobble != plan.stroke_frame(plan.frame).is_some()
            || self.edited_size() != Some(document.canvas)
            || paint.initial_size != document.canvas
            || !paint.ops.is_empty()
            || paint.outline.is_some()
            || paint.layer_color.is_some()
            || inserted.mask.is_some()
            || !paint.keys.is_empty()
            || document.alpha_locked(layer)
        {
            return None;
        }
        let old = self.layers.as_ref()?;
        let order = plan.source_order();
        let at = order
            .iter()
            .position(|&kind| kind == SourceKind::Layer(layer))?;
        if order.len() != old.len() + 1 || old[..at] != order[..at] || old[at..] != order[at + 1..]
        {
            return None;
        }
        let moved = plan.steps.iter().find_map(|step| match step {
            crate::plan::Step::Paint(id, composite) if *id == layer => composite.moved,
            _ => None,
        });
        let mut placements = self.placements.clone();
        if let Some(m) = moved {
            placements.insert(layer, m);
        }
        let mut sources = self.sources.clone();
        sources.insert(
            at,
            Held::Tiles(Arc::new(TiledSurface::new(
                document.canvas,
                crate::document::TILE_EDGE,
            ))),
        );
        Some(Self {
            canvas: document.canvas,
            alpha_locked: false,
            on_mask: false,
            layer,
            cycle: self.cycle,
            wobble: self.wobble,
            frame: self.frame,
            puts: composite::program(plan),
            background: Some(plan.background(document)),
            painted: (0..sources.len()).map(|_| OnceLock::new()).collect(),
            sources,
            edited: Some(at),
            layers: Some(order),
            moved,
            reached: None,
            redraw: false,
            outline: None,
            coverage: HashMap::new(),
            placements,
        })
    }

    /// Change only the edited paint source's placement, keeping the program,
    /// dirty rectangles and layer hit testing in the same coordinates.
    pub fn set_edited_moved(&mut self, moved: Option<Moved>) -> bool {
        let Some(edited) = self.edited else {
            return false;
        };
        let mut sources = self.puts.iter_mut().filter(|put| {
            matches!(
                put,
                Put::Over(_)
                    | Put::Backdrop
                    | Put::Base(_)
                    | Put::Mask(_)
                    | Put::MaskedFilter(..)
                    | Put::EndThrough(Some(_))
            )
        });
        let Some(Put::Over(composite)) = sources.nth(edited) else {
            return false;
        };
        composite.moved = moved;
        self.moved = moved;
        if let Some(moved) = moved {
            self.placements.insert(self.layer, moved);
        } else {
            self.placements.remove(&self.layer);
        }
        true
    }

    pub fn editing_mask(&self) -> bool {
        self.on_mask
    }

    pub fn set_alpha_locked(&mut self, locked: bool) {
        self.alpha_locked = !self.on_mask && locked;
    }

    /// Whether the edited layer has an outline, so changes to it are shown
    /// through `refresh_outline`, once per frame as it is costly.
    pub fn has_outline(&self) -> bool {
        self.outline.is_some()
    }

    /// Brings the edited layer's outline up to date after the pixels `dirty`
    /// changed, with `live` drawn on the layer and `gradient` laid over it.
    /// Returns the pixels of the layer whose outlined look may differ.
    pub fn refresh_outline(
        &mut self,
        live: &[&LiveStroke],
        gradient: Option<&GradientPreview>,
        dirty: PixelRect,
    ) -> PixelRect {
        let (Some(line), Some(edited)) = (self.outline.as_mut(), self.edited) else {
            return dirty;
        };
        let Held::Tiles(surface) = &self.sources[edited] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let source = Source::Tiles(surface);
        let paintings: Vec<_> = live.iter().map(|live| live.painting()).collect();
        let read = |y: usize, left: usize, row: &mut [[u8; 4]]| {
            source.parts_into(y, left, row);
            for painting in &paintings {
                let locked = self.alpha_locked && !painting.is_erase();
                for (index, pixel) in row.iter_mut().enumerate() {
                    recolor(pixel, locked, |pixel| {
                        painting.apply(left + index, y, pixel)
                    });
                }
            }
            if let Some(gradient) = gradient {
                for (index, pixel) in row.iter_mut().enumerate() {
                    recolor(pixel, self.alpha_locked, |pixel| {
                        gradient.apply(left + index, y, pixel)
                    });
                }
            }
        };
        let changed = crate::outline::redraw(
            &read,
            &mut line.surface,
            dirty,
            &line.look,
            line.threads,
            &mut line.scratch,
        );
        self.clear_edited_painted();
        changed
    }

    pub(crate) fn clear_edited_painted(&mut self) {
        if let Some(edited) = self.edited {
            self.painted[edited] = OnceLock::new();
        }
    }

    fn source_index(&self, layer: LayerId) -> Option<usize> {
        if self.layer == layer && !self.on_mask {
            return self.edited;
        }
        self.layers
            .as_ref()?
            .iter()
            .position(|each| *each == crate::plan::SourceKind::Layer(layer))
    }

    /// Premultiplied pixel of paint layer `layer` at `(x, y)` in document
    /// pixels, if this split holds its tiles. Used by the current-layer
    /// eyedropper mode.
    pub fn layer_pixel(&self, layer: LayerId, x: u32, y: u32) -> Option<[u8; 4]> {
        let index = self.source_index(layer)?;
        let surface = self.shown_tiles(index)?;
        let [width, height] = surface.size();
        if x >= width || y >= height {
            return Some([0; 4]);
        }
        if let Some(moved) = self.placements.get(&layer) {
            let x = x as usize;
            return Some(
                crate::transform::row(Source::Tiles(surface), moved, y as usize, x, x + 1, None)[0],
            );
        }
        Some(surface.pixel(x, y))
    }

    /// Mask coverage is in canvas coordinates, after any key transform.
    pub fn mask_allows(&self, layer: &ugu_core::document::Layer, point: [f64; 2]) -> bool {
        let Some(mask) = layer.mask.as_ref().filter(|mask| mask.enabled) else {
            return true;
        };
        let [width, height] = self.canvas;
        if !(0.0..f64::from(width)).contains(&point[0])
            || !(0.0..f64::from(height)).contains(&point[1])
        {
            return false;
        }
        let [x, y] = point.map(|v| v.floor() as u32);
        let kind = SourceKind::Mask(layer.id);
        let edited = self.on_mask && self.layer == layer.id;
        let index = if edited {
            self.edited
        } else {
            self.layers
                .as_ref()
                .and_then(|order| order.iter().position(|k| *k == kind))
        };
        if let Some(Held::Tiles(surface)) = index.map(|at| &self.sources[at]) {
            let [w, h] = surface.size();
            return x < w && y < h && surface.pixel(x, y)[3] != if mask.inverted { 255 } else { 0 };
        }
        if mask.reveal_all && mask.ops.is_empty() && !mask.inverted {
            return true;
        }
        self.coverage.get(&kind).is_some_and(|c| c.covers(x, y)) != mask.inverted
    }

    /// The surface holding `layer`'s shown pixels, with its outline when it
    /// has one.
    fn shown_tiles(&self, index: usize) -> Option<&TiledSurface> {
        if Some(index) == self.edited
            && let Some(line) = &self.outline
        {
            return Some(&line.surface);
        }
        match &self.sources[index] {
            Held::Tiles(surface) => Some(surface),
            Held::Whole(_) => None,
        }
    }

    /// Non-transparent pixels of `layer` in its own pixels (left, top, right,
    /// bottom), cached on this split. `None` when the split does not hold its
    /// tiles or nothing is drawn on it.
    pub fn painted(&self, layer: LayerId) -> Option<[u32; 4]> {
        let Some(index) = self.source_index(layer) else {
            return self
                .coverage
                .get(&SourceKind::Layer(layer))
                .map(Coverage::bounds);
        };
        *self.painted[index].get_or_init(|| self.shown_tiles(index).and_then(TiledSurface::painted))
    }

    /// Whether paint layer `layer` shows anything at its own pixel `(x, y)`,
    /// when this split knows its pixels.
    pub fn covers(&self, layer: LayerId, x: u32, y: u32) -> Option<bool> {
        let Some(index) = self.source_index(layer) else {
            return self
                .coverage
                .get(&SourceKind::Layer(layer))
                .map(|covered| covered.covers(x, y));
        };
        let surface = self.shown_tiles(index)?;
        let [width, height] = surface.size();
        if x >= width || y >= height {
            return Some(false);
        }
        Some(surface.pixel(x, y)[3] != 0)
    }

    /// Bytes of the pixels it holds, and of what its layers cover.
    pub fn held_bytes(&self) -> usize {
        self.sources
            .iter()
            .map(|held| match held {
                Held::Tiles(surface) => surface.bytes(),
                Held::Whole(pixmap) => {
                    usize::from(pixmap.width()) * usize::from(pixmap.height()) * 4
                }
            })
            .sum::<usize>()
            + self.outline.as_ref().map_or(0, |line| line.surface.bytes())
            + self.coverage.values().map(Coverage::bytes).sum::<usize>()
    }

    /// Adds a committed stroke to the edited layer as drawing it again would:
    /// painted over, or erased from, what is there. `assets` holds the image
    /// its tip is, if it is one. Returns the pixels it changed.
    #[allow(clippy::too_many_arguments)]
    pub fn stamp(
        &mut self,
        stamp: &mut Stamp,
        stroke: &Stroke,
        erase: bool,
        wobble: Wobble,
        frames: u32,
        clip: Option<&Mask>,
        assets: &Assets,
    ) -> Option<PixelRect> {
        let pen = Pen::new(stroke, wobble, frames);
        if !erase {
            self.reaches(stroke::bounds(&stroke.points, &pen));
        }
        let drawn = self.drawn()?;
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        let changed = stamp.apply_stroke(
            surface,
            stroke,
            erase,
            self.alpha_locked,
            &pen,
            self.frame,
            clip,
            drawn,
            1,
            assets,
        );
        if changed.is_some() {
            self.clear_edited_painted();
        }
        changed
    }

    /// Takes note that a full render of the edited layer draws what lies in
    /// `bounds` (document pixels).
    pub(crate) fn reaches(&mut self, bounds: [f64; 4]) {
        let Some(Held::Tiles(surface)) = self.edited.map(|at| &self.sources[at]) else {
            return;
        };
        let Some([left, top, right, bottom]) = tiles_reached(bounds, 1, surface) else {
            return;
        };
        self.reached = Some(match self.reached {
            Some(was) => {
                self.redraw |= left < was[0] || top < was[1];
                [
                    was[0].min(left),
                    was[1].min(top),
                    was[2].max(right),
                    was[3].max(bottom),
                ]
            }
            None => [left, top, right, bottom],
        });
    }

    /// The pixels a full render draws the edited layer in; `None` while it
    /// draws none, so an eraser has nothing to take away.
    fn drawn(&self) -> Option<PixelRect> {
        Some(drawn_in(self.edited_tiles()?, self.reached?))
    }

    fn edited_tiles(&self) -> Option<&TiledSurface> {
        let Held::Tiles(surface) = &self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        Some(surface)
    }

    /// The coverage of line `stroke` as `stamp` would lay it once committed
    /// on the edited layer, in the alpha of the pixmap given back with where
    /// it lies. Changes nothing: for a line shown before it is committed,
    /// whose aliased edge rounds by where a full render draws the layer from.
    pub fn line_shown<'a>(
        &self,
        stamp: &'a mut Stamp,
        stroke: &Stroke,
        wobble: Wobble,
        frames: u32,
    ) -> Option<(PixelRect, &'a Pixmap)> {
        let surface = self.edited_tiles()?;
        let pen = Pen::new(stroke, wobble, frames);
        let with = tiles_reached(stroke::bounds(&stroke.points, &pen), 1, surface);
        let reached = match (self.reached, with) {
            (Some(was), Some(new)) => [
                was[0].min(new[0]),
                was[1].min(new[1]),
                was[2].max(new[2]),
                was[3].max(new[3]),
            ],
            (was, new) => was.or(new)?,
        };
        let drawn = drawn_in(surface, reached);
        let rect = stamp.line_coverage(stroke, &pen, self.frame, surface.size(), drawn)?;
        Some((rect, &stamp.piece))
    }

    /// `stamp` for `strokes` in order, each with whether it erases and its
    /// clip. Line strokes are drawn on up to `threads` threads at once, one
    /// of `helpers` each (added to as needed and kept for next time, as a
    /// new one is slow to draw its first large stroke), and laid in order,
    /// as the symmetry ruler commits several together.
    #[allow(clippy::too_many_arguments)]
    pub fn stamp_strokes(
        &mut self,
        stamp: &mut Stamp,
        helpers: &mut Vec<Stamp>,
        strokes: &[(&Stroke, bool, Option<&Mask>)],
        wobble: Wobble,
        frames: u32,
        threads: usize,
        assets: &Assets,
    ) -> Option<PixelRect> {
        let pens: Vec<Pen> = strokes
            .iter()
            .map(|(stroke, ..)| Pen::new(stroke, wobble, frames))
            .collect();
        // A full render draws them all from where the last one leaves the
        // layer's pixels.
        for ((stroke, erase, _), pen) in strokes.iter().zip(&pens) {
            if !erase {
                self.reaches(stroke::bounds(&stroke.points, pen));
            }
        }
        let area = self.drawn()?;
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        let size = surface.size();
        let frame = self.frame;
        let lines: Vec<usize> = (0..strokes.len())
            .filter(|&index| strokes[index].0.brush.engine == BrushEngine::Line)
            .collect();
        let dab_threads = threads.max(1);
        let threads = threads.clamp(1, lines.len().max(1));
        let mut drawn: Vec<Option<(PixelRect, Pixmap)>> = vec![None; strokes.len()];
        if threads > 1 {
            if helpers.len() < threads {
                helpers.resize_with(threads, Stamp::default);
            }
            let parts: Vec<Vec<(usize, PixelRect, Pixmap)>> = std::thread::scope(|scope| {
                let workers: Vec<_> = helpers[..threads]
                    .iter_mut()
                    .enumerate()
                    .map(|(worker, stamp)| {
                        let (lines, pens) = (&lines, &pens);
                        scope.spawn(move || {
                            lines
                                .iter()
                                .skip(worker)
                                .step_by(threads)
                                .filter_map(|&index| {
                                    let rect = stamp.line_coverage(
                                        strokes[index].0,
                                        &pens[index],
                                        frame,
                                        size,
                                        area,
                                    )?;
                                    let coverage =
                                        std::mem::replace(&mut stamp.piece, Pixmap::new(0, 0));
                                    Some((index, rect, coverage))
                                })
                                .collect()
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .map(|worker| worker.join().expect("drawing a stroke does not panic"))
                    .collect()
            });
            for (index, rect, coverage) in parts.into_iter().flatten() {
                drawn[index] = Some((rect, coverage));
            }
        }
        let mut changed: Option<PixelRect> = None;
        // Line strokes drawn ahead are laid a run at a time, the run's rows
        // shared out among the threads; other strokes go between runs.
        let mut run = Vec::new();
        for (index, &(stroke, erase, clip)) in strokes.iter().enumerate() {
            let rect = if threads > 1 && stroke.brush.engine == BrushEngine::Line {
                drawn[index].as_ref().map(|(rect, coverage)| {
                    run.push(Laid {
                        rect: *rect,
                        locked: self.alpha_locked,
                        coverage,
                        color: premultiplied(stroke_color(stroke, erase)),
                        erase,
                        clip,
                        pattern: stroke_pattern(stroke, erase),
                    });
                    *rect
                })
            } else {
                lay_lines(surface, &run, threads);
                run.clear();
                stamp.apply_stroke(
                    surface,
                    stroke,
                    erase,
                    self.alpha_locked,
                    &pens[index],
                    frame,
                    clip,
                    area,
                    dab_threads,
                    assets,
                )
            };
            changed = match (changed, rect) {
                (Some(a), Some(b)) => Some([
                    a[0].min(b[0]),
                    a[1].min(b[1]),
                    a[2].max(b[2]),
                    a[3].max(b[3]),
                ]),
                (a, b) => a.or(b),
            };
        }
        lay_lines(surface, &run, threads);
        drop(run);
        let mut laid: Vec<Pixmap> = drawn
            .into_iter()
            .flatten()
            .map(|(_, coverage)| coverage)
            .collect();
        // The helpers keep the largest pixmaps to draw into next time.
        laid.sort_by_key(|coverage| usize::from(coverage.width()) * usize::from(coverage.height()));
        for helper in helpers.iter_mut() {
            if helper.piece.width() == 0
                && let Some(coverage) = laid.pop()
            {
                helper.piece = coverage;
            }
        }
        if changed.is_some() {
            self.clear_edited_painted();
        }
        changed
    }

    /// Puts `plan`'s layers (`RenderPlan::reference`) together into `out`,
    /// which must have the canvas size, from the surfaces held: what a full
    /// render of the plan gives. `false` when the plan has no layers, this
    /// split does not hold one of them apart (a hidden layer, or sources put
    /// together ahead of time) or is to be drawn again; the caller then
    /// renders the plan.
    pub fn reference(&self, plan: &RenderPlan, out: &mut Pixmap, threads: usize) -> bool {
        let Some(layers) = self.layers.as_ref().filter(|_| !self.redraw) else {
            return false;
        };
        let sources = self.sources();
        let Some(read) = plan
            .source_order()
            .into_iter()
            .map(|kind| {
                layers
                    .iter()
                    .position(|each| *each == kind)
                    .map(|at| sources[at])
            })
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let rect = [0, 0, u32::from(out.width()), u32::from(out.height())];
        !read.is_empty()
            && composite::evaluate(
                &composite::program(plan),
                None,
                &read,
                rect,
                out,
                threads,
                None,
            )
    }

    /// Adds a committed fill to the edited layer as drawing it again at
    /// full size does: the covered pixels become `color` (straight), the
    /// fringe goes behind what is there, only where `pattern` paints.
    /// Returns the pixels it changed.
    pub fn stamp_fill(
        &mut self,
        coverage: &Mask,
        clip: Option<&Mask>,
        antialias: bool,
        color: [u8; 4],
        behind: bool,
        pattern: Option<Pattern>,
    ) -> Option<PixelRect> {
        let (area, fringe) = Runs::fill(coverage, clip, antialias);
        let bounds = [area.bounds(), fringe.as_ref().and_then(Runs::bounds)]
            .into_iter()
            .flatten()
            .reduce(|[l, t, r, b], [l2, t2, r2, b2]| {
                [l.min(l2), t.min(t2), r.max(r2), b.max(b2)]
            })?;
        self.reaches(bounds.map(f64::from));
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        let size = surface.size().map(|edge| edge as i32);
        let [left, top, right, bottom] = bounds;
        let rect = [
            left.max(0),
            top.max(0),
            right.min(size[0]),
            bottom.min(size[1]),
        ];
        if rect[0] >= rect[2] || rect[1] >= rect[3] {
            return None;
        }
        let rect = rect.map(|edge| edge as u32);
        let color = premultiplied(color);
        surface.ensure(rect);
        for (y, line) in surface.rows_mut(rect) {
            let y = y as i32;
            let [left, right] = [rect[0] as i32, rect[2] as i32];
            let span = |&[from, to]: &[i32; 2]| {
                (from.clamp(left, right) - left) as usize..(to.clamp(left, right) - left) as usize
            };
            let painted = |x: usize| paints(pattern, left + x as i32, y);
            for run in area.row(y) {
                let span = span(run);
                let from = span.start;
                for (x, target) in line[span].iter_mut().enumerate() {
                    if !painted(from + x) {
                    } else if self.alpha_locked {
                        *target = atop(target, &color);
                    } else if behind {
                        dest_over(target, color);
                    } else {
                        *target = color;
                    }
                }
            }
            for run in fringe.iter().flat_map(|fringe| fringe.row(y)) {
                let span = span(run);
                let from = span.start;
                for (x, target) in line[span].iter_mut().enumerate() {
                    if painted(from + x) {
                        recolor(target, self.alpha_locked, |target| dest_over(target, color));
                    }
                }
            }
        }
        self.clear_edited_painted();
        Some(rect)
    }

    /// The size of the edited layer's own pixels, if it is shown.
    pub fn edited_size(&self) -> Option<[u32; 2]> {
        self.edited_tiles().map(TiledSurface::size)
    }

    /// Adds a committed gradient to the edited layer as a full render
    /// draws it. Returns the pixels it changed.
    pub fn stamp_gradient(&mut self, gradient: &GradientPreview) -> Option<PixelRect> {
        let rect = gradient.rect?;
        self.reaches(rect.map(f64::from));
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let surface = Arc::make_mut(surface);
        surface.ensure(rect);
        for (y, line) in surface.rows_mut(rect) {
            for (offset, target) in line.iter_mut().enumerate() {
                recolor(target, self.alpha_locked, |target| {
                    gradient.apply(rect[0] as usize + offset, y as usize, target)
                });
            }
        }
        self.clear_edited_painted();
        Some(rect)
    }

    /// Applies a blend stroke directly onto the edited layer surface within its
    /// bounds. Returns the pixels it changed.
    #[allow(clippy::too_many_arguments)]
    pub fn stamp_blend(
        &mut self,
        stroke: &ugu_core::store::Stroke,
        clip: Option<&ugu_core::store::Mask>,
        mode: ugu_core::ops::BlendBrushMode,
        strength: f32,
        stretch: f32,
    ) -> Option<PixelRect> {
        let (rect, bounds) = self.apply_blend(
            stroke,
            &stroke.points,
            clip,
            (mode, strength, stretch),
            |_| {},
        )?;
        self.reaches(bounds);
        Some(rect)
    }

    fn apply_blend(
        &mut self,
        template: &Stroke,
        points: &[ugu_core::store::Point],
        clip: Option<&Mask>,
        settings: (ugu_core::ops::BlendBrushMode, f32, f32),
        touched: impl FnMut(PixelRect),
    ) -> Option<(PixelRect, [f64; 4])> {
        let pen = Pen::new(template, Wobble::classic(0.), 1);
        let bounds = crate::blend_stroke::bounds(points, &pen);
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            unreachable!("a paint layer's pixels are tiles");
        };
        let rect = clamp(bounds, surface.size())?;
        let target = crate::blend_stroke::BlendTarget::layer(Arc::make_mut(surface), rect);
        crate::blend_stroke::apply_on_region(
            target,
            points,
            &pen,
            self.frame,
            clip,
            self.alpha_locked,
            settings,
            touched,
        );
        self.clear_edited_painted();
        Some((rect, bounds))
    }

    /// Snapshots the edited layer surface before a live blend drag so the
    /// original pixels can be restored on cancel or before final commit.
    pub fn begin_blend(&self) -> Option<Blending> {
        let Held::Tiles(surface) = &self.sources[self.edited?] else {
            return None;
        };
        Some(Blending {
            original: surface.clone(),
            mirrored: BlendDamage::default(),
            shown: None,
        })
    }

    /// Mirror paths can read each other's writes. Replay in commit order from
    /// the original pixels, restoring only the previous paths' footprints.
    pub fn preview_mirrored_blend<'a>(
        &mut self,
        blending: &mut Blending,
        paths: impl Iterator<Item = (&'a ugu_core::store::Stroke, &'a [ugu_core::store::Point])>,
        clip: Option<&ugu_core::store::Mask>,
        (mode, strength, stretch): (ugu_core::ops::BlendBrushMode, f32, f32),
    ) -> Vec<PixelRect> {
        let mut changed = std::mem::take(&mut blending.mirrored);
        if !changed.cells.is_empty() {
            let Held::Tiles(surface) = &mut self.sources[self.edited.expect("blend layer")] else {
                unreachable!("a paint layer's pixels are tiles");
            };
            let surface = Arc::make_mut(surface);
            for rect in changed.rects() {
                for (y, line) in surface.rows_mut(rect) {
                    line.fill([0; 4]);
                    for (x, part) in blending.original.row(y, rect[0], rect[2]) {
                        let offset = (x - rect[0]) as usize;
                        line[offset..offset + part.len()].copy_from_slice(part);
                    }
                }
            }
            self.clear_edited_painted();
        }
        for (template, points) in paths {
            self.apply_blend(template, points, clip, (mode, strength, stretch), |rect| {
                blending.mirrored.add(rect)
            });
        }
        for rect in blending.mirrored.rects() {
            changed.add(rect);
        }
        changed.rects().collect()
    }

    /// Steps a live blend tracker onto the edited layer surface, returning the
    /// pixel rectangle changed by this step.
    pub fn step_blend(
        &mut self,
        blending: &mut Blending,
        tracker: &mut crate::blend_stroke::BlendTracker,
        points: &[ugu_core::store::Point],
    ) -> Option<PixelRect> {
        let alpha_locked = self.alpha_locked;
        let Held::Tiles(surface) = &mut self.sources[self.edited?] else {
            return None;
        };
        let surface = Arc::make_mut(surface);
        let changed = tracker.step(surface, points, alpha_locked)?;
        blending.shown = Some(
            blending
                .shown
                .map_or(changed, |old| union_rect(old, changed)),
        );
        self.clear_edited_painted();
        Some(changed)
    }

    /// Restores the edited layer surface to how it was before the live blend
    /// drag began. Returns the pixels that had been modified during the drag.
    pub fn end_blend(&mut self, blending: Blending) -> Option<PixelRect> {
        let edited = self.edited?;
        self.sources[edited] = Held::Tiles(blending.original);
        self.clear_edited_painted();
        blending
            .shown
            .or_else(|| blending.mirrored.rects().reduce(union_rect))
    }

    /// The pixels of the shown image that a change to the edited layer
    /// within `rect` can reach, in a canvas of `size`.
    pub fn shown(&self, rect: PixelRect, size: [u32; 2]) -> Option<PixelRect> {
        let changed = match &self.moved {
            Some(moved) => moved.reach(rect, size)?,
            None => rect,
        };
        Some(composite::expanded(&self.puts, changed, size, 1))
    }

    fn sources(&self) -> Vec<Source<'_>> {
        self.sources
            .iter()
            .enumerate()
            .map(|(index, held)| match (held, &self.outline) {
                (_, Some(line)) if Some(index) == self.edited => Source::Tiles(&line.surface),
                (Held::Tiles(surface), _) => Source::Tiles(surface),
                (Held::Whole(pixmap), _) => Source::Whole(pixmap),
            })
            .collect()
    }
}

/// The colour and outline of paint layer `layer`, if it has one.
fn look_of(document: &Document, layer: LayerId) -> Option<Look> {
    match &document.layer(layer)?.kind {
        LayerKind::Paint(paint) => Look::of(paint, 1),
        LayerKind::Group(_) | LayerKind::Filter(_) => None,
    }
}

impl DocumentRenderer {
    fn edited_outline(&self, look: Look, surface: TiledSurface) -> EditedOutline {
        EditedOutline {
            look,
            surface,
            scratch: Scratch::default(),
            threads: self.thread_count(),
        }
    }

    /// Draws `frame` into `display`, which must have the canvas size, and
    /// keeps what it was made from for editing `layer`. With `revisions`,
    /// layers drawn before are reused. When the layers' own surfaces would
    /// take more than the budget, what is below `layer` is put together ahead
    /// of time instead, and what is above it is kept apart, so the display
    /// has the bytes of a full render. `None` when the stop flag ended it.
    pub fn split(
        &mut self,
        document: &Document,
        layer: LayerId,
        frame: i64,
        revisions: Option<&LayerRevisions>,
        display: &mut Pixmap,
    ) -> Option<Split> {
        let plan = RenderPlan::new(document, Purpose::Display, frame);
        self.split_plan(document, layer, plan, revisions, display)
    }

    pub fn split_plan(
        &mut self,
        document: &Document,
        layer: LayerId,
        plan: RenderPlan,
        revisions: Option<&LayerRevisions>,
        display: &mut Pixmap,
    ) -> Option<Split> {
        let on_mask = plan.mask_target == Some(layer);
        let target = if on_mask {
            SourceKind::Mask(layer)
        } else {
            SourceKind::Layer(layer)
        };
        let cycle = plan.frame;
        let frame = i64::from(cycle);
        let stroke_frame = plan.stroke_frame(cycle).unwrap_or(0);
        let placements: HashMap<_, _> = plan
            .steps
            .iter()
            .filter_map(|step| match step {
                crate::plan::Step::Paint(id, composite) => composite.moved.map(|m| (*id, m)),
                _ => None,
            })
            .collect();
        let moved = placements.get(&layer).copied().filter(|_| !on_mask);
        if self.over_budget(document, &plan, 1) {
            self.clear_surfaces();
            let program = self.reduced(document, &plan, cycle, target)?;
            let edited_line = if on_mask {
                None
            } else {
                look_of(document, layer)
            };
            let outline = match (program.edited, edited_line) {
                (Some(at), Some(line)) => {
                    let Held::Tiles(surface) = &program.sources[at] else {
                        unreachable!("a paint layer's pixels are tiles");
                    };
                    let surface = self.outlined(surface, &line);
                    Some(self.edited_outline(line, surface))
                }
                _ => None,
            };
            let painted = (0..program.sources.len())
                .map(|_| OnceLock::new())
                .collect();
            let split = Split {
                canvas: document.canvas,
                moved,
                layer,
                cycle,
                wobble: plan.stroke_frame(cycle).is_some(),
                frame: stroke_frame,
                on_mask,
                alpha_locked: !on_mask && document.alpha_locked(layer),
                puts: program.puts,
                background: None,
                reached: reached(&program.sources, program.edited),
                sources: program.sources,
                edited: program.edited,
                layers: None,
                redraw: false,
                outline,
                painted,
                coverage: program.coverage,
                placements,
            };
            let rect = [
                0,
                0,
                u32::from(display.width()),
                u32::from(display.height()),
            ];
            composite::evaluate(
                &split.puts,
                None,
                &split.sources(),
                rect,
                display,
                self.thread_count(),
                None,
            );
            return Some(split);
        }
        if !self.render_plan(document, &plan, frame, revisions, display) {
            return None;
        }
        let order = plan.source_order();
        let sources: Vec<Held> = order
            .iter()
            .map(|&kind| match kind {
                crate::plan::SourceKind::Layer(id) => {
                    let surface = if id == layer && !on_mask {
                        self.surface(id)
                    } else {
                        self.shown_surface(id)
                    };
                    Held::Tiles(surface.expect("just drawn"))
                }
                crate::plan::SourceKind::Mask(id) => {
                    Held::Tiles(self.mask_surface(id).expect("mask just drawn"))
                }
            })
            .collect();
        let edited = order.iter().position(|&kind| kind == target);
        let shown = edited
            .filter(|_| !on_mask)
            .and_then(|_| self.shown_surface(layer));
        // The edited layer's pixels change in place from now on, so this
        // renderer does not keep a share of them.
        self.forget(layer);
        let outline = look_of(document, layer).zip(shown).map(|(line, shown)| {
            let surface = Arc::try_unwrap(shown).unwrap_or_else(|shared| (*shared).clone());
            self.edited_outline(line, surface)
        });
        let painted = (0..sources.len()).map(|_| OnceLock::new()).collect();
        Some(Split {
            canvas: document.canvas,
            moved,
            layer,
            cycle,
            wobble: plan.stroke_frame(cycle).is_some(),
            frame: stroke_frame,
            on_mask,
            alpha_locked: !on_mask && document.alpha_locked(layer),
            edited,
            puts: composite::program(&plan),
            background: Some(plan.background(document)),
            reached: reached(&sources, edited),
            sources,
            layers: Some(order),
            redraw: false,
            outline,
            painted,
            coverage: HashMap::new(),
            placements,
        })
    }
}

/// The tiles the `edited` one of `sources`, just drawn, covers.
fn reached(sources: &[Held], edited: Option<usize>) -> Option<[u32; 4]> {
    match &sources[edited?] {
        Held::Tiles(surface) => surface.span(),
        Held::Whole(_) => unreachable!("a paint layer's pixels are tiles"),
    }
}

/// Puts the shown image together within `rect`, drawing `live` (the
/// strokes being drawn, in the order they are committed) on the edited layer
/// first.
pub fn composite(split: &Split, live: &[&LiveStroke], rect: PixelRect, out: &mut Pixmap) {
    let sources = split.sources();
    let [left, top, right, bottom] = rect;
    // Thread start-up outweighs the work below about this many pixels.
    let threads = if (right - left) * (bottom - top) > 65_536 {
        std::thread::available_parallelism().map_or(1, |count| count.get().min(8))
    } else {
        1
    };
    // Strokes are in layer coordinates. Account for neighbouring pixels
    // read by blurs before mapping the output rectangle back to the layer.
    let samples = if live.is_empty() {
        None
    } else {
        let area = composite::expanded(&split.puts, rect, split.canvas, 1);
        match &split.moved {
            Some(moved) => moved.source_rect(area, split.canvas),
            None => Some(area),
        }
    };
    let paintings: Vec<_> = live
        .iter()
        .map(|live| live.painting())
        .filter(|painting| samples.is_some_and(|area| painting.reaches(area)))
        .collect();
    match split.edited {
        // With an outline, the strokes being drawn are in its surface.
        Some(source) if !paintings.is_empty() && !split.has_outline() => {
            let apply = |x: usize, y: usize, pixel: &mut [u8; 4]| {
                for painting in &paintings {
                    let locked = split.alpha_locked && !painting.is_erase();
                    recolor(pixel, locked, |pixel| painting.apply(x, y, pixel));
                }
            };
            let overlay = Overlay {
                source,
                apply: &apply,
            };
            composite::evaluate_with(
                &split.puts,
                split.background,
                &sources,
                rect,
                out,
                threads,
                &overlay,
            );
        }
        _ => {
            composite::evaluate(
                &split.puts,
                split.background,
                &sources,
                rect,
                out,
                threads,
                None,
            );
        }
    }
}

/// A gradient on the edited layer's own pixels: shown over them while it
/// is dragged and stamped on them once committed, as a full render lays
/// `Op::Gradient`.
pub struct GradientPreview {
    fill: ugu_core::gradient::GradientFill,
    replace: bool,
    width: usize,
    /// Premultiplied, rows first.
    pixels: Vec<[u8; 4]>,
    clip: Option<Mask>,
    /// What it covers; `None` when nothing.
    rect: Option<PixelRect>,
}

impl GradientPreview {
    /// `fill` over a layer whose pixels are `size`, cut to `clip`, worked
    /// out on up to `threads` threads.
    pub fn new(
        fill: &ugu_core::gradient::GradientFill,
        clip: Option<&Mask>,
        size: [u32; 2],
        threads: usize,
    ) -> Self {
        let mut rect = Some([0, 0, size[0], size[1]]);
        if let Some(clip) = clip {
            let [left, top, width, height] = clip.bounds;
            rect = clamp([left, top, left + width, top + height].map(f64::from), size);
        }
        Self {
            fill: fill.clone(),
            replace: false,
            width: size[0] as usize,
            pixels: fill.pixels(size, 1, threads),
            clip: clip.cloned(),
            rect,
        }
    }

    /// Reuse preview pixels only for the exact same committed operation.
    pub fn matches(
        &self,
        fill: &ugu_core::gradient::GradientFill,
        clip: Option<&Mask>,
        size: [u32; 2],
        replace: bool,
    ) -> bool {
        self.replace == replace
            && self.width == size[0] as usize
            && self.pixels.len() == self.width * size[1] as usize
            && self.fill == *fill
            && self.clip.as_ref() == clip
    }

    /// On a mask each stop sets absolute coverage after the selection is cleared.
    pub fn replacing(mut self, replace: bool) -> Self {
        self.replace = replace;
        self
    }

    /// Lays the gradient over the layer pixel at `x`, `y`.
    pub fn apply(&self, x: usize, y: usize, pixel: &mut [u8; 4]) {
        let Some([left, top, right, bottom]) = self.rect else {
            return;
        };
        let (x32, y32) = (x as u32, y as u32);
        if (left..right).contains(&x32)
            && (top..bottom).contains(&y32)
            && inside(self.clip.as_ref(), x, y)
        {
            if self.replace {
                *pixel = self.pixels[y * self.width + x];
            } else {
                src_over(pixel, &self.pixels[y * self.width + x]);
            }
        }
    }
}

/// Puts the shown image together within `rect` with `gradient` laid over
/// the edited layer, as it is once stamped; on a layer with an outline,
/// `Split::refresh_outline` lays it.
pub fn composite_gradient(
    split: &Split,
    gradient: &GradientPreview,
    rect: PixelRect,
    out: &mut Pixmap,
) {
    let sources = split.sources();
    let [left, top, right, bottom] = rect;
    let threads = if (right - left) * (bottom - top) > 65_536 {
        std::thread::available_parallelism().map_or(1, |count| count.get().min(8))
    } else {
        1
    };
    // With an outline, the gradient is in its surface.
    let Some(source) = split.edited.filter(|_| !split.has_outline()) else {
        composite::evaluate(
            &split.puts,
            split.background,
            &sources,
            rect,
            out,
            threads,
            None,
        );
        return;
    };
    let apply = |x: usize, y: usize, pixel: &mut [u8; 4]| {
        recolor(pixel, split.alpha_locked, |pixel| {
            gradient.apply(x, y, pixel)
        })
    };
    let overlay = Overlay {
        source,
        apply: &apply,
    };
    composite::evaluate_with(
        &split.puts,
        split.background,
        &sources,
        rect,
        out,
        threads,
        &overlay,
    );
}

/// The pixels a full render draws a layer of `surface` in, when its
/// strokes reach the tiles `reached`.
fn drawn_in(surface: &TiledSurface, reached: [u32; 4]) -> PixelRect {
    let (origin, extent) = surface.area(reached);
    [
        origin[0],
        origin[1],
        origin[0] + u32::from(extent[0]),
        origin[1] + u32::from(extent[1]),
    ]
}

/// Draws one stroke into a pixel rectangle on the calling thread.
pub struct Stamp {
    context: RenderContext,
    resources: Resources,
    /// Vello's own strips of a line, as its renderer makes them.
    strips: StripGenerator,
    storage: StripStorage,
    painter: dab::Painter,
    dabs: Vec<Dab>,
    /// A dab stroke's pixels, premultiplied.
    buffer: Vec<u8>,
    /// What `draw` drew last. Kept for the next: a new pixmap the size of a
    /// large shape takes longer to allocate than to draw into.
    piece: Pixmap,
}

impl Default for Stamp {
    fn default() -> Self {
        Self {
            context: RenderContext::new_with(
                1,
                1,
                RenderSettings {
                    level: document_level(),
                    num_threads: 0,
                },
            ),
            resources: Resources::new(),
            strips: StripGenerator::new(0, 0, document_level()),
            storage: StripStorage::default(),
            painter: dab::Painter::default(),
            dabs: Vec::new(),
            buffer: Vec::new(),
            piece: Pixmap::new(0, 0),
        }
    }
}

impl Stamp {
    /// Adds a committed stroke to `surface`, of which a full render draws
    /// the pixels in `drawn`, as drawing the layer again would: painted
    /// over, or erased from, what is there, only inside `clip` when there is
    /// one. Returns the pixels it may have changed. An airbrush or spray
    /// stroke is painted on up to `threads` threads.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_stroke(
        &mut self,
        surface: &mut TiledSurface,
        stroke: &Stroke,
        erase: bool,
        locked: bool,
        pen: &Pen,
        frame: u32,
        clip: Option<&Mask>,
        drawn: PixelRect,
        threads: usize,
        assets: &Assets,
    ) -> Option<PixelRect> {
        match stroke.brush.engine {
            BrushEngine::Line => {}
            BrushEngine::Pixel => {
                return apply_pixels(surface, stroke, erase, locked, pen, frame, clip);
            }
            BrushEngine::Airbrush | BrushEngine::Spray => {
                let look = dab::look(&stroke.brush, dab::stored_tip(&stroke.brush, assets));
                return self.apply_dabs(
                    surface, stroke, erase, locked, pen, frame, clip, threads, &look,
                );
            }
        }
        let rect = self.line_coverage(stroke, pen, frame, surface.size(), drawn)?;
        lay_line(surface, rect, &self.piece, stroke, erase, locked, clip);
        Some(rect)
    }

    /// A line stroke's coverage as a full render drawing the pixels in
    /// `drawn` gives it, into the alpha of `self.piece`; returns where it
    /// lies.
    fn line_coverage(
        &mut self,
        stroke: &Stroke,
        pen: &Pen,
        frame: u32,
        size: [u32; 2],
        drawn: PixelRect,
    ) -> Option<PixelRect> {
        let rect = clamp(stroke::bounds(&stroke.points, pen), size)?;
        let samples = Resampler::faded(
            &stroke.points,
            stroke::spacing(stroke.width),
            stroke.brush.fade,
        );
        let path = stroke::outline(&samples, pen, frame)?;
        let [left, top, right, bottom] = rect;
        let width = (right - left) as usize;
        self.piece.resize(width as u16, (bottom - top) as u16);
        let mut piece = self.piece.data_as_u8_slice_mut();
        piece.fill(0);
        // An eraser can reach past what is drawn, where it has nothing to
        // take away.
        let [from_x, from_y] = [left.max(drawn[0]), top.max(drawn[1])];
        let [to_x, to_y] = [right.min(drawn[2]), bottom.min(drawn[3])];
        if from_x >= to_x || from_y >= to_y {
            return Some(rect);
        }
        // The strips Vello's renderer makes of the outline as it draws the
        // layer from the corner of `drawn`, laid as its coarse pass lays
        // them: alphas a column at a time where the outline's edges are,
        // the whole pixel between them.
        let [x0, y0] = [drawn[0], drawn[1]];
        self.strips
            .reset((drawn[2] - x0) as u16, (drawn[3] - y0) as u16);
        self.storage.clear();
        self.strips.generate_filled_path(
            &path,
            Fill::NonZero,
            drawn_from([x0, y0], 1),
            (!stroke.brush.antialias).then_some(128),
            &mut self.storage,
            None,
        );
        let [tile_width, tile_height] = [Tile::WIDTH, Tile::HEIGHT].map(u32::from);
        let tiles = RectU16::new(
            ((from_x - x0) / tile_width) as u16,
            ((from_y - y0) / tile_height) as u16,
            (to_x - x0).div_ceil(tile_width) as u16,
            (to_y - y0).div_ceil(tile_height) as u16,
        );
        let alphas = &self.storage.alphas;
        let lay = |piece: &mut [u8], segment: StripFillSegment, alpha_idx: Option<u32>| {
            let [x, y] = [segment.x0(), segment.y()].map(u32::from);
            let columns = (x + x0).max(from_x)..(u32::from(segment.x1()) + x0).min(to_x);
            for row in (y + y0).max(from_y)..(y + y0 + tile_height).min(to_y) {
                let line = (row - top) as usize * width;
                for column in columns.clone() {
                    piece[(line + (column - left) as usize) * 4 + 3] =
                        alpha_idx.map_or(255, |at| {
                            let offset = (column - x0 - x) * tile_height + row - y0 - y;
                            alphas[(at + offset) as usize]
                        });
                }
            }
        };
        visit_strip_fill_segments(
            &self.storage.strips,
            tiles,
            &mut piece,
            |piece, segment| lay(piece, segment.fill, Some(segment.alpha_idx)),
            |piece, segment| lay(piece, segment, None),
        );
        Some(rect)
    }

    /// `apply_stroke` for an airbrush or spray: its dabs painted over each
    /// other, then over, or erased from, what is there, as the renderer lays
    /// them.
    #[allow(clippy::too_many_arguments)]
    fn apply_dabs(
        &mut self,
        surface: &mut TiledSurface,
        stroke: &Stroke,
        erase: bool,
        locked: bool,
        pen: &Pen,
        frame: u32,
        clip: Option<&Mask>,
        threads: usize,
        look: &dab::Look,
    ) -> Option<PixelRect> {
        dab::stroke_dabs(
            &stroke.points,
            pen,
            frame,
            stroke.color.0[3],
            &mut self.dabs,
        );
        let rect = clamp(dab::bounds(&self.dabs), surface.size())?;
        let [left, top, right, _] = rect;
        let width = (right - left) as usize;
        for dab in &mut self.dabs {
            dab.center = [
                dab.center[0] - f64::from(left),
                dab.center[1] - f64::from(top),
            ];
        }
        self.buffer.clear();
        self.buffer.resize(width * (rect[3] - top) as usize * 4, 0);
        let [r, g, b, _] = if erase { [0; 4] } else { stroke.color.0 };
        self.painter.paint(
            &mut self.buffer,
            width,
            &self.dabs,
            look,
            [r, g, b],
            threads,
        );
        surface.ensure(rect);
        let buffer = &self.buffer;
        let pattern = stroke_pattern(stroke, erase);
        let lay = |rows: &mut [(u32, &mut [[u8; 4]])]| {
            for (y, line) in rows {
                let from = (*y - top) as usize * width;
                for (x, target) in line.iter_mut().enumerate() {
                    let source = &buffer[(from + x) * 4..(from + x) * 4 + 4];
                    let at = [left as usize + x, *y as usize];
                    if source[3] == 0
                        || !inside(clip, at[0], at[1])
                        || !paints(pattern, at[0] as i32, at[1] as i32)
                    {
                        continue;
                    }
                    if erase {
                        dest_out(target, source[3]);
                    } else {
                        recolor(target, locked, |target| src_over(target, source));
                    }
                }
            }
        };
        let mut rows: Vec<(u32, &mut [[u8; 4]])> = surface.rows_mut(rect).collect();
        // Thread start-up outweighs laying about this many pixels, as for
        // `lay_lines`.
        if threads <= 1 || buffer.len() / 4 <= 65_536 {
            lay(&mut rows);
        } else {
            let per_thread = rows.len().div_ceil(threads).max(1);
            std::thread::scope(|scope| {
                for part in rows.chunks_mut(per_thread) {
                    scope.spawn(|| lay(part));
                }
            });
        }
        Some(rect)
    }

    /// Fills `draw` in a fresh transparent pixmap covering `rect`.
    pub fn draw(&mut self, rect: PixelRect, draw: impl FnOnce(&mut RenderContext)) -> &Pixmap {
        let [left, top, right, bottom] = rect.map(|value| value as u16);
        let (width, height) = (right - left, bottom - top);
        self.context.reset_and_resize(width, height);
        self.context
            .set_transform(Affine::translate((-f64::from(left), -f64::from(top))));
        draw(&mut self.context);
        self.context.flush();
        // Drawing the whole of a pixmap its size writes every pixel, so what
        // the last drawing left is not cleared first.
        self.piece.resize(width, height);
        self.context.render_with(
            &mut self.piece,
            &mut self.resources,
            RasterizerSettings::default(),
        );
        &self.piece
    }
}

/// Paints, or erases, a line stroke's `coverage` lying at `rect`.
fn lay_line(
    surface: &mut TiledSurface,
    rect: PixelRect,
    coverage: &Pixmap,
    stroke: &Stroke,
    erase: bool,
    locked: bool,
    clip: Option<&Mask>,
) {
    let line = Laid {
        locked,
        rect,
        coverage,
        color: premultiplied(stroke_color(stroke, erase)),
        erase,
        clip,
        pattern: stroke_pattern(stroke, erase),
    };
    lay_lines(surface, std::slice::from_ref(&line), 1);
}

/// A line stroke's coverage drawn ahead, and how it is laid.
struct Laid<'a> {
    locked: bool,
    rect: PixelRect,
    coverage: &'a Pixmap,
    /// Premultiplied.
    color: [u8; 4],
    erase: bool,
    clip: Option<&'a Mask>,
    pattern: Option<Pattern>,
}

impl Laid<'_> {
    /// Lays the stroke on pixel row `y`, of which `line` starts at `left`.
    fn lay_row(&self, y: u32, left: u32, line: &mut [[u8; 4]]) {
        let [from_x, top, to_x, bottom] = self.rect;
        if !(top..bottom).contains(&y) {
            return;
        }
        let right = left + line.len() as u32;
        let (start, end) = (from_x.max(left), to_x.min(right));
        if start >= end {
            return;
        }
        let width = usize::from(self.coverage.width());
        let source = self.coverage.data_as_u8_slice();
        let row = (y - top) as usize * width;
        for x in start..end {
            let cover = source[(row + (x - from_x) as usize) * 4 + 3];
            if cover == 0
                || !inside(self.clip, x as usize, y as usize)
                || !paints(self.pattern, x as i32, y as i32)
            {
                continue;
            }
            let target = &mut line[(x - left) as usize];
            if self.erase {
                erase(target, self.color, cover);
            } else {
                recolor(target, self.locked, |target| {
                    paint(target, self.color, cover)
                });
            }
        }
    }
}

/// Lays `lines` in order, the rows they reach shared out among `threads`.
fn lay_lines(surface: &mut TiledSurface, lines: &[Laid], threads: usize) {
    let Some(rect) = lines.iter().map(|line| line.rect).reduce(|a, b| {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    }) else {
        return;
    };
    for line in lines {
        surface.ensure(line.rect);
    }
    let mut rows: Vec<(u32, &mut [[u8; 4]])> = surface.rows_mut(rect).collect();
    let lay = |rows: &mut [(u32, &mut [[u8; 4]])]| {
        for (y, row) in rows {
            for line in lines {
                line.lay_row(*y, rect[0], row);
            }
        }
    };
    // Thread start-up outweighs laying about this many pixels.
    let reach: u64 = lines
        .iter()
        .map(|line| u64::from(line.rect[2] - line.rect[0]) * u64::from(line.rect[3] - line.rect[1]))
        .sum();
    if threads <= 1 || reach <= 65_536 {
        return lay(&mut rows);
    }
    let per_thread = rows.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for part in rows.chunks_mut(per_thread) {
            scope.spawn(|| lay(part));
        }
    });
}

/// `Stamp::apply_stroke` for a pixel brush: its pixels at full coverage.
fn apply_pixels(
    surface: &mut TiledSurface,
    stroke: &Stroke,
    erase: bool,
    locked: bool,
    pen: &Pen,
    frame: u32,
    clip: Option<&Mask>,
) -> Option<PixelRect> {
    let cells = pixel::cells(&stroke.points, pen, frame);
    let rect = pixel_rect(&cells, surface.size())?;
    let color = premultiplied(stroke_color(stroke, erase));
    let pattern = stroke_pattern(stroke, erase);
    surface.ensure(rect);
    let runs = cells.runs();
    let mut next = 0;
    for (y, line) in surface.rows_mut(rect) {
        let y = y as i32;
        while next < runs.len() && runs[next][0] < y {
            next += 1;
        }
        while next < runs.len() && runs[next][0] == y {
            let [_, from, to] = runs[next];
            let from = from.max(rect[0] as i32);
            let to = to.min(rect[2] as i32);
            for x in from..to {
                if !inside(clip, x as usize, y as usize) || !paints(pattern, x, y) {
                    continue;
                }
                let target = &mut line[(x - rect[0] as i32) as usize];
                if erase {
                    self::erase(target, color, 255);
                } else {
                    recolor(target, locked, |target| paint(target, color, 255));
                }
            }
            next += 1;
        }
    }
    Some(rect)
}

/// The canvas pixels of `cells` on a canvas of `size`.
pub fn pixel_rect(cells: &pixel::Cells, size: [u32; 2]) -> Option<PixelRect> {
    let [left, top, right, bottom] = cells.bounds()?;
    let clamp = |value: i32, most: u32| value.clamp(0, most as i32) as u32;
    let rect = [
        clamp(left, size[0]),
        clamp(top, size[1]),
        clamp(right, size[0]),
        clamp(bottom, size[1]),
    ];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

/// The whole pixels `bounds` (left, top, right, bottom) touches on a canvas
/// of `size`, with one more each way for antialiasing.
pub fn clamp([left, top, right, bottom]: [f64; 4], size: [u32; 2]) -> Option<PixelRect> {
    let size = size.map(f64::from);
    let rect = [
        (left.floor() - 1.0).clamp(0.0, size[0]) as u32,
        (top.floor() - 1.0).clamp(0.0, size[1]) as u32,
        (right.ceil() + 1.0).clamp(0.0, size[0]) as u32,
        (bottom.ceil() + 1.0).clamp(0.0, size[1]) as u32,
    ];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

/// The straight colour a pen or marker stroke is drawn in: an eraser's is
/// black, and the alpha is `stroke::line_alpha`.
/// The pattern a stroke paints through; erasing ignores it.
pub fn stroke_pattern(stroke: &Stroke, erase: bool) -> Option<Pattern> {
    stroke.pattern.filter(|_| !erase)
}

pub fn stroke_color(stroke: &Stroke, erase: bool) -> [u8; 4] {
    let [r, g, b, _] = if erase { [0; 4] } else { stroke.color.0 };
    [r, g, b, stroke::line_alpha(stroke)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::command;
    use ugu_core::document::LayerKind;
    use ugu_core::edit::Change;
    use ugu_core::history::History;
    use ugu_core::keys::{Ease, Key, Pose};
    use ugu_core::ops::{Blend, Motion, MotionStyle, Rgba8, Wobble};
    use ugu_core::selection::{Combine, Selection, Shape};
    use ugu_core::store::{Brush, BrushEngine, Point};

    fn stroke(from: [f32; 2], to: [f32; 2], color: [u8; 4], seed: u64) -> Stroke {
        Stroke {
            pattern: None,
            points: Arc::from(
                (0..=30)
                    .map(|step| {
                        let t = step as f32 / 30.0;
                        Point {
                            x: from[0] + (to[0] - from[0]) * t,
                            y: from[1] + (to[1] - from[1]) * t + (t * 9.0).sin() * 6.0,
                            pressure: 0.3 + 0.7 * t,
                        }
                    })
                    .collect::<Vec<_>>(),
            ),
            color: Rgba8(color),
            width: 9.0,
            brush: Brush {
                engine: BrushEngine::Line,
                opacity: 0.8,
                hardness: 1.0,
                antialias: true,
                size_dynamics: 0.8,
                wobble_scale: 1.0,
                ..Brush::default()
            },
            seed,
        }
    }

    /// Layers with strokes and an eraser: a translucent Multiply layer, a
    /// layer clipped to it, and a Screen group holding the top layer.
    fn history() -> History {
        let mut document = Document::new([120, 80]);
        document.background = Rgba8([250, 245, 235, 255]);
        document.wobble = Wobble::classic(2.0);
        let mut history = History::new(document, false);
        let first = LayerId(1);
        let draw = |history: &mut History, layer, stroke, erase| {
            history
                .edit("Draw", |document| {
                    command::draw(document, layer, stroke, erase, None)
                })
                .unwrap();
        };
        draw(
            &mut history,
            first,
            stroke([5.0, 10.0], [110.0, 60.0], [200, 40, 40, 255], 1),
            false,
        );
        for (index, color) in [[40, 160, 60, 200], [30, 60, 200, 255], [200, 200, 30, 255]]
            .into_iter()
            .enumerate()
        {
            let mut added = LayerId(0);
            history
                .edit("Add", |document| {
                    let (id, changes) =
                        command::add_paint_layer(document, None, index + 1, format!("{index}"));
                    added = id;
                    changes
                })
                .unwrap();
            draw(
                &mut history,
                added,
                stroke(
                    [10.0, 70.0 - index as f32 * 20.0],
                    [115.0, 15.0],
                    color,
                    10 + index as u64,
                ),
                false,
            );
        }
        let [_, middle, clipped, top] =
            [0, 1, 2, 3].map(|index| history.document().layers[index].id);
        draw(
            &mut history,
            middle,
            stroke([60.0, 0.0], [60.0, 80.0], [0, 0, 0, 255], 99),
            true,
        );
        // Two layers move their own ways, as broken lines.
        for (layer, style) in [(clipped, MotionStyle::Stepped), (top, MotionStyle::Smooth)] {
            let motion = Motion {
                style,
                broken: true,
                break_amount: 0.4,
                break_range: 10.0,
                ..Motion::DEFAULT
            };
            history
                .edit("Wobble", |document| {
                    command::update_layer(document, layer, |layer| match &mut layer.kind {
                        LayerKind::Paint(paint) => {
                            paint.wobble = Some(Wobble {
                                image: None,
                                amount: 3.0,
                                motion,
                            });
                        }
                        LayerKind::Group(_) | LayerKind::Filter(_) => {
                            unreachable!("a paint layer")
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        }
        // A selection: a fill in it under the first layer's stroke's end,
        // and a clear in it on the Multiply layer.
        let [width, height] = [70, 50];
        let row_bytes = ugu_core::store::Mask::row_bytes(width);
        let mut bits = vec![0u8; row_bytes * height as usize];
        for y in 0..height {
            for x in 0..width {
                if (x - 35) * (x - 35) + (y - 25) * (y - 25) < 500 && (x + y) % 11 != 0 {
                    bits[y as usize * row_bytes + x as usize / 8] |= 0x80 >> (x % 8);
                }
            }
        }
        let mask = ugu_core::ops::MaskId(0);
        history
            .edit("Fill", |document| {
                let index = match document.layer(first).map(|layer| &layer.kind) {
                    Some(LayerKind::Paint(paint)) => paint.ops.len(),
                    _ => unreachable!(),
                };
                let selection = ugu_core::store::Mask {
                    bounds: [30, 20, width, height],
                    bits: bits.into(),
                };
                let fill = ugu_core::ops::Op::Fill {
                    follow: None,
                    pattern: None,
                    coverage: mask,
                    color: Rgba8([20, 120, 220, 170]),
                    antialias: true,
                    clip: Some(mask),
                    behind: false,
                };
                vec![
                    Change::InsertMask(mask, selection),
                    Change::InsertOp {
                        layer: first,
                        index,
                        op: fill,
                    },
                ]
            })
            .unwrap();
        history
            .edit("Clear", |document| {
                let index = match document.layer(middle).map(|layer| &layer.kind) {
                    Some(LayerKind::Paint(paint)) => paint.ops.len(),
                    _ => unreachable!(),
                };
                vec![Change::InsertOp {
                    layer: middle,
                    index,
                    op: ugu_core::ops::Op::ClearSelection { mask },
                }]
            })
            .unwrap();
        // The selection moved half a pixel on the first layer, and an image
        // placed turned over it.
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, 6, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let pixels: Vec<u8> = (0..24u8)
            .flat_map(|index| [index * 10, 255 - index * 10, 90, 150 + index * 4])
            .collect();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        let asset = ugu_core::ops::AssetId([7; 32]);
        history
            .edit("Move and place", |document| {
                let index = match document.layer(first).map(|layer| &layer.kind) {
                    Some(LayerKind::Paint(paint)) => paint.ops.len(),
                    _ => unreachable!(),
                };
                let moved = ugu_core::ops::Op::TransformSelection {
                    mask,
                    transform: ugu_core::ops::Affine([1.0, 0.0, 12.5, 0.0, 1.0, -6.0]),
                    sampling: ugu_core::ops::Sampling::Smooth,
                    keep_source: false,
                };
                let placed = ugu_core::ops::Op::PlaceImage {
                    asset,
                    transform: ugu_core::ops::Affine([0.0, -3.0, 70.0, 3.0, 0.0, 30.0]),
                    sampling: ugu_core::ops::Sampling::Smooth,
                };
                let image = ugu_core::store::Asset {
                    size: [6, 4],
                    png: png.as_slice().into(),
                };
                vec![
                    Change::InsertAsset(asset, image),
                    Change::InsertOp {
                        layer: first,
                        index,
                        op: moved,
                    },
                    Change::InsertOp {
                        layer: first,
                        index: index + 1,
                        op: placed,
                    },
                ]
            })
            .unwrap();
        let set = |history: &mut History, id, update: &dyn Fn(&mut ugu_core::ops::PaintLayer)| {
            history
                .edit("Set", |document| {
                    command::update_layer(document, id, |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            update(paint);
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        };
        set(&mut history, middle, &|paint| {
            paint.opacity = 0.6;
            paint.blend = Blend::Multiply;
        });
        set(&mut history, clipped, &|paint| paint.clip_to_below = true);
        let mut group = history.document().layer(top).unwrap().clone();
        group.id = LayerId(50);
        group.kind = LayerKind::Group(ugu_core::document::Group {
            opacity: 0.9,
            blend: Blend::Screen,
            clip_to_below: false,
            children: vec![history.document().layer(top).unwrap().clone()],
            cels: None,
            keys: Default::default(),
        });
        history
            .edit("Group", |_| {
                vec![
                    ugu_core::edit::Change::RemoveLayer(top),
                    ugu_core::edit::Change::InsertLayer {
                        parent: None,
                        index: 3,
                        layer: group,
                    },
                ]
            })
            .unwrap();
        history
    }

    /// `history`, and the same cropped narrower and taller, drawn on, and
    /// resampled larger.
    fn histories() -> [History; 2] {
        let mut reframed = history();
        reframed
            .edit("Crop", |document| {
                command::crop_canvas(document, [-10, 6], [104, 90])
            })
            .unwrap();
        let first = LayerId(1);
        reframed
            .edit("Draw", |document| {
                let new = stroke([0.0, 85.0], [100.0, 5.0], [10, 140, 140, 230], 70);
                command::draw(document, first, new, false, None)
            })
            .unwrap();
        reframed
            .edit("Resample", |document| {
                command::resample_image(document, [130, 100], ugu_core::ops::Sampling::Smooth)
            })
            .unwrap();
        [history(), reframed]
    }

    fn layer_wobble(document: &Document, layer: LayerId) -> Wobble {
        match document.layer(layer).map(|layer| &layer.kind) {
            Some(LayerKind::Paint(paint)) => paint.wobble.unwrap_or(document.wobble),
            _ => document.wobble,
        }
    }

    fn canvas(document: &Document) -> Pixmap {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        Pixmap::new(width, height)
    }

    fn whole(document: &Document) -> [u32; 4] {
        [0, 0, document.canvas[0], document.canvas[1]]
    }

    fn render(document: &Document, frame: i64) -> Pixmap {
        let mut pixmap = canvas(document);
        DocumentRenderer::new(0).render(document, frame, Purpose::Display, &mut pixmap);
        pixmap
    }

    fn split(history: &History, layer: LayerId, frame: i64) -> (Split, Pixmap) {
        let mut display = canvas(history.document());
        let split = DocumentRenderer::new(0)
            .split(
                history.document(),
                layer,
                frame,
                Some(history.layer_revisions()),
                &mut display,
            )
            .expect("nothing stops it");
        (split, display)
    }

    fn max_difference(a: &Pixmap, b: &Pixmap) -> u8 {
        a.data_as_u8_slice()
            .iter()
            .zip(b.data_as_u8_slice())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap()
    }

    fn paint_layers(history: &History) -> Vec<LayerId> {
        RenderPlan::new(history.document(), Purpose::Display, 0)
            .layers
            .iter()
            .map(|(id, _)| *id)
            .collect()
    }

    #[test]
    fn a_reference_put_together_from_the_split_is_the_reference_drawn() {
        use crate::plan::Reference;
        let mut history = history();
        let ids = paint_layers(&history);
        let (marked, hidden) = (ids[1], ids[2]);
        let change = |history: &mut History, id, change: fn(&mut ugu_core::document::Layer)| {
            history
                .edit("Change", |document| {
                    command::update_layer(document, id, change).unwrap()
                })
                .unwrap();
        };
        change(&mut history, marked, |layer| layer.reference = true);
        change(&mut history, hidden, |layer| layer.visible = false);
        let document = history.document();
        for frame in [0, 3] {
            let (split, _) = split(&history, ids[0], frame);
            let references = ids.iter().map(|id| Reference::Layer(*id));
            for reference in references.chain([Reference::Marked, Reference::Visible]) {
                let plan = RenderPlan::reference(document, reference, 0);
                let mut drawn = canvas(document);
                DocumentRenderer::new(0).render_plan(document, &plan, frame, None, &mut drawn);
                let mut read = canvas(document);
                if split.reference(&plan, &mut read, 2) {
                    assert_eq!(
                        read.data_as_u8_slice(),
                        drawn.data_as_u8_slice(),
                        "{reference:?}, frame {frame}"
                    );
                } else {
                    // A hidden layer is drawn for its own reference only.
                    assert_eq!(reference, Reference::Layer(hidden));
                    assert!(drawn.data_as_u8_slice().chunks(4).any(|pixel| pixel[3] > 0));
                }
            }
        }
        // The background is left out, and nothing marked reads as nothing.
        let mut marked_only = canvas(document);
        let plan = RenderPlan::reference(document, Reference::Marked, 0);
        DocumentRenderer::new(0).render_plan(document, &plan, 0, None, &mut marked_only);
        assert_eq!(&marked_only.data_as_u8_slice()[..4], &[0; 4]);
        change(&mut history, marked, |layer| layer.reference = false);
        assert!(
            RenderPlan::reference(history.document(), Reference::Marked, 0)
                .layers
                .is_empty()
        );
    }

    fn blend_fixture(size: u32) -> (Split, Pixmap) {
        let doc = Document::new([size, size]);
        let mut display = canvas(&doc);
        let mut split = DocumentRenderer::new(8)
            .split(&doc, LayerId(1), 0, None, &mut display)
            .unwrap();
        let Held::Tiles(surface) = &mut split.sources[split.edited.unwrap()] else {
            unreachable!()
        };
        let surface = Arc::make_mut(surface);
        let rect = whole(&doc);
        surface.ensure(rect);
        for (y, row) in surface.rows_mut(rect) {
            for (x, px) in row.iter_mut().enumerate() {
                let v = (x as u32 * 13 + y * 7) as u8;
                *px = [v, 255 - v, v / 2, 255];
            }
        }
        composite(&split, &[], rect, &mut display);
        (split, display)
    }

    fn radial_blends(size: u32, count: usize) -> Vec<Stroke> {
        let mid = size as f32 / 2.;
        (0..count)
            .map(|i| {
                let angle =
                    std::f32::consts::FRAC_PI_4 + std::f32::consts::TAU * i as f32 / count as f32;
                let (sin, cos) = angle.sin_cos();
                let mut path = stroke([0.; 2], [1.; 2], [255; 4], i as u64);
                path.width = 24.;
                path.brush.spacing = 0.25;
                path.brush.size_dynamics = 0.;
                path.points = (0..=256)
                    .map(|k| {
                        let t = mid * (k as f32 / 128. - 1.) * 0.94;
                        Point {
                            x: mid + cos * t,
                            y: mid + sin * t,
                            pressure: 1.,
                        }
                    })
                    .collect();
                path
            })
            .collect()
    }

    fn preview_paths(
        split: &mut Split,
        b: &mut Blending,
        strokes: &[Stroke],
        n: usize,
        mode: ugu_core::ops::BlendBrushMode,
    ) -> Vec<PixelRect> {
        split.preview_mirrored_blend(
            b,
            strokes.iter().map(|s| (s, &s.points[..n])),
            None,
            (mode, 0.8, 0.6),
        )
    }

    #[test]
    #[ignore = "4096px mirrored Blend timing probe"]
    fn mirrored_blend_benchmark() {
        use std::time::Instant;
        use ugu_core::ops::BlendBrushMode::{Blur, Mix, Smear};
        for (count, mode) in [(2, Mix), (8, Mix), (8, Smear), (8, Blur)] {
            let (mut split, mut display) = blend_fixture(4096);
            let strokes = radial_blends(4096, count);
            let mut samples = Vec::new();
            let mut b = split.begin_blend().unwrap();
            for n in (177..=257).step_by(4) {
                let start = Instant::now();
                let rects = preview_paths(&mut split, &mut b, &strokes, n, mode);
                let preview = start.elapsed();
                for &r in &rects {
                    composite(
                        &split,
                        &[],
                        split.shown(r, [4096; 2]).unwrap(),
                        &mut display,
                    );
                }
                let total = start.elapsed();
                if n > 177 {
                    let area: u64 = rects
                        .iter()
                        .map(|r| u64::from((r[2] - r[0]) * (r[3] - r[1])))
                        .sum();
                    samples.push([
                        preview.as_secs_f64() * 1000.,
                        (total - preview).as_secs_f64() * 1000.,
                        total.as_secs_f64() * 1000.,
                        area as f64 / 1e6,
                    ]);
                }
            }
            let median = |i: usize| {
                let mut v: Vec<_> = samples.iter().map(|r| r[i]).collect();
                v.sort_by(f64::total_cmp);
                let mid = v.len() / 2;
                (v[mid - 1] + v[mid]) * 0.5
            };
            let mut expected = Pixmap::new(4096, 4096);
            split.end_blend(b);
            for s in &strokes {
                split.stamp_blend(s, None, mode, 0.8, 0.6).unwrap();
            }
            composite(&split, &[], [0, 0, 4096, 4096], &mut expected);
            assert!(expected.data_as_u8_slice() == display.data_as_u8_slice());
            let hash = display
                .data_as_u8_slice()
                .iter()
                .fold(0u64, |v, &b| v.wrapping_mul(31).wrapping_add(u64::from(b)));
            println!(
                "paths={count} {mode:?} blend={:.3} composite={:.3} total={:.3} MP={:.3} hash={hash:x}",
                median(0),
                median(1),
                median(2),
                median(3)
            );
        }
    }

    #[test]
    fn mirrored_diagonals_only_redraw_near_dabs_and_match_commit() {
        use ugu_core::ops::BlendBrushMode::{Blur, Mix, Smear};
        for mode in [Mix, Smear, Blur] {
            let (mut split, mut display) = blend_fixture(1024);
            let strokes = radial_blends(1024, 4);
            let mut b = split.begin_blend().unwrap();
            for n in [61, 177, 257] {
                let rects = preview_paths(&mut split, &mut b, &strokes, n, mode);
                assert!(
                    !rects
                        .iter()
                        .any(|&[l, t, r, b]| l <= 512 && r > 512 && t <= 195 && b > 195),
                    "unchanged space between diagonals"
                );
                for r in rects {
                    composite(&split, &[], r, &mut display);
                }
            }
            split.end_blend(b);
            let mut expected = canvas(&Document::new([1024, 1024]));
            for s in &strokes {
                split.stamp_blend(s, None, mode, 0.8, 0.6).unwrap();
            }
            composite(&split, &[], [0, 0, 1024, 1024], &mut expected);
            assert!(
                display.data_as_u8_slice() == expected.data_as_u8_slice(),
                "{mode:?}"
            );
        }
    }

    #[test]
    fn mirrored_preview_restores_disappearing_paths_in_the_same_cell() {
        let (mut split, mut display) = blend_fixture(256);
        let original = display.clone();
        let left = stroke([10., 80.], [60., 80.], [255; 4], 1);
        let right = stroke([190., 80.], [235., 80.], [255; 4], 2);
        let mut b = split.begin_blend().unwrap();
        let mode = ugu_core::ops::BlendBrushMode::Mix;
        let paths = [left, right];
        let changed = preview_paths(&mut split, &mut b, &paths, paths[0].points.len(), mode);
        assert_eq!(changed.len(), 2);
        for rect in changed {
            composite(&split, &[], rect, &mut display);
        }
        assert!(display.data_as_u8_slice() != original.data_as_u8_slice());
        for rect in preview_paths(&mut split, &mut b, &[], 0, mode) {
            composite(&split, &[], rect, &mut display);
        }
        assert!(display.data_as_u8_slice() == original.data_as_u8_slice());
    }

    #[test]
    fn merged_damage_rechecks_earlier_rectangles() {
        let mut damage = BlendDamage::default();
        for rect in [[1, 1, 3, 3], [0, 5, 8, 8], [5, 0, 8, 6]] {
            damage.add(rect);
        }
        assert_eq!(damage.rects().collect::<Vec<_>>(), [[0, 0, 8, 8]]);
    }

    #[test]
    fn a_baked_duplicate_commits_the_reach_of_both_copies_only_on_apply() {
        use ugu_core::ops::{Affine, Sampling};
        let mut history = History::new(Document::new([1024, 256]), false);
        let layer = LayerId(1);
        let ink = stroke([850., 100.], [900., 100.], [255; 4], 1);
        history
            .edit("Draw", |d| command::draw(d, layer, ink, false, None))
            .unwrap();
        let (mut split, _) = split(&history, layer, 0);
        let before = (split.reached, split.redraw);
        let original = split.edited_tiles().unwrap().to_pixmap();
        let area = ugu_core::selection::Selection::rect([40, 60, 140, 140], [1024, 256]).unwrap();
        for apply in [false, true] {
            let mut moving = split
                .begin_baked_move(
                    Affine::translation(-800., 0.),
                    Sampling::Nearest,
                    area.mask(),
                    2,
                )
                .unwrap();
            split.show_move(
                &mut moving,
                Affine::translation(800., 0.),
                Sampling::Nearest,
                true,
            );
            assert_eq!((split.reached, split.redraw), before);
            split.end_move(moving, apply);
            if !apply {
                assert_eq!((split.reached, split.redraw), before);
                assert!(
                    split.edited_tiles().unwrap().to_pixmap().data_as_u8_slice()
                        == original.data_as_u8_slice()
                );
            }
        }
        assert_eq!(split.drawn().unwrap()[0], 0);
        assert!(split.redraw);
    }

    #[test]
    fn mirrored_preview_preserves_render_extent_until_commit() {
        let mut history = History::new(Document::new([1024, 256]), false);
        let layer = LayerId(1);
        let right = stroke([850., 100.], [900., 100.], [255; 4], 1);
        history
            .edit("Draw", |d| {
                command::draw(d, layer, right.clone(), false, None)
            })
            .unwrap();
        let (mut split, _) = split(&history, layer, 0);
        let before = (split.reached, split.redraw);
        let mut b = split.begin_blend().unwrap();
        let left = stroke([50., 100.], [100., 100.], [255; 4], 2);
        let mode = ugu_core::ops::BlendBrushMode::Blur;
        let paths = [&left, &right].into_iter().map(|s| (s, s.points.as_ref()));
        split.preview_mirrored_blend(&mut b, paths, None, (mode, 1., 0.));
        assert_eq!((split.reached, split.redraw), before);
        assert!(split.end_blend(b).is_some());
        assert_eq!((split.reached, split.redraw), before);
        split.stamp_blend(&left, None, mode, 1., 0.).unwrap();
        assert_ne!(split.reached, before.0);
        assert!(split.redraw);
    }

    #[test]
    fn mirrored_preview_keeps_paths_separate_on_canvas_entry() {
        let history = History::new(Document::new([512, 256]), false);
        let (mut split, _) = split(&history, LayerId(1), 0);
        let mut b = split.begin_blend().unwrap();
        let left = stroke([-80., 100.], [50., 100.], [255; 4], 1);
        let right = stroke([480., 100.], [350., 100.], [255; 4], 2);
        let mut show = |n: usize| {
            let paths = [&left, &right].into_iter().map(|s| (s, &s.points[..n]));
            split.preview_mirrored_blend(
                &mut b,
                paths,
                None,
                (ugu_core::ops::BlendBrushMode::Mix, 1., 0.),
            )
        };
        let first = show(5);
        assert_eq!(first.len(), 1);
        let next = show(left.points.len());
        assert_eq!(next.len(), 2);
        assert!(next[0][2] < next[1][0], "{next:?}");
        assert!(next[1][2] >= first[0][2]);
    }

    #[test]
    fn the_split_puts_back_the_full_frame() {
        for history in histories() {
            let full = render(history.document(), 3);
            let layers = paint_layers(&history);
            assert_eq!(layers.len(), 4);
            for layer in layers {
                let (split, display) = split(&history, layer, 3);
                assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
                let mut shown = canvas(history.document());
                composite(&split, &[], whole(history.document()), &mut shown);
                assert!(
                    shown.data_as_u8_slice() == full.data_as_u8_slice(),
                    "layer {layer:?}"
                );
            }
        }
    }

    #[test]
    fn a_committed_stroke_stamped_on_any_layer_is_within_a_level_of_a_full_render() {
        let pen = stroke([0.0; 2], [1.0; 2], [0; 4], 0).brush;
        let fading = Brush {
            opacity_dynamics: 0.7,
            ..pen
        };
        let find = |id| ugu_core::brush::find(id).unwrap().brush;
        let tapered = |brush: Brush| Brush {
            fade: 70.0,
            ..brush
        };
        let (tip, tip_image) = crate::tip::tests::sample_asset();
        let image_tip = Brush {
            tip: ugu_core::store::TipShape::Image {
                asset: tip,
                angle: 20.0,
                follow: true,
            },
            ..find("soft-airbrush")
        };
        let brushes = [
            image_tip,
            pen,
            fading,
            find("soft-airbrush"),
            find("rough-spray"),
            find("pixel-pencil"),
            tapered(pen),
            tapered(find("soft-airbrush")),
            tapered(find("rough-spray")),
        ];
        for (mut history, brush) in brushes
            .into_iter()
            .flat_map(|brush| histories().map(|history| (history, brush)))
        {
            history
                .edit("Tip", |_| {
                    vec![ugu_core::edit::Change::InsertAsset(tip, tip_image.clone())]
                })
                .unwrap();
            for layer in paint_layers(&history) {
                // Drawn plainly and cut to the selection `history` keeps.
                let selection = ugu_core::ops::MaskId(0);
                for (erase, seed, clip) in [
                    (false, 500, None),
                    (true, 501, None),
                    (false, 502, Some(selection)),
                    (true, 503, Some(selection)),
                ] {
                    let (mut split, _) = split(&history, layer, 4);
                    let mut new = stroke([0.0, 40.0], [120.0, 35.0], [90, 20, 150, 180], seed);
                    new.brush = brush;
                    let document = history.document();
                    let rect = split
                        .stamp(
                            &mut Stamp::default(),
                            &new,
                            erase,
                            layer_wobble(document, layer),
                            document.frames,
                            clip.and_then(|id| document.store.masks.get(&id)),
                            &document.store.assets,
                        )
                        .unwrap();
                    let mut shown = canvas(history.document());
                    composite(&split, &[], whole(history.document()), &mut shown);
                    history
                        .edit("Draw", |document| {
                            command::draw(document, layer, new, erase, clip)
                        })
                        .unwrap();
                    let mut renderer = DocumentRenderer::new(0);
                    let mut full = canvas(history.document());
                    let plan = RenderPlan::new(history.document(), Purpose::Display, 0);
                    renderer.render_plan(history.document(), &plan, 4, None, &mut full);
                    let Held::Tiles(stamped) = &split.sources[split.edited.unwrap()] else {
                        unreachable!("a paint layer's pixels are tiles");
                    };
                    let drawn = renderer.surface(layer).unwrap().to_pixmap();
                    let most = max_difference(&stamped.to_pixmap(), &drawn);
                    assert!(
                        most <= 1,
                        "{layer:?} {:?} erase {erase}: differs by {most}",
                        brush.engine
                    );
                    // A level in a layer can round to two through the layers
                    // over it.
                    let most = max_difference(&shown, &full);
                    assert!(
                        most <= 2,
                        "{layer:?} erase {erase}: shown differs by {most}"
                    );
                    assert!(rect[2] > rect[0]);
                }
            }
        }
    }

    #[test]
    fn the_widest_stroke_drawn_and_committed_is_within_a_level_of_a_full_render() {
        let find = |id| ugu_core::brush::find(id).unwrap().brush;
        let smooth = Brush {
            antialias: true,
            ..find("ink-pen")
        };
        let brushes = [
            ("ink-pen", find("ink-pen")),
            ("antialiased pen", smooth),
            ("opaque-marker", find("opaque-marker")),
            ("soft-airbrush", find("soft-airbrush")),
            ("rough-spray", find("rough-spray")),
        ];
        let frame = 4;
        for (name, brush) in brushes {
            let mut history = History::new(Document::new([900, 760]), true);
            let layer = paint_layers(&history)[0];
            let mut wide = stroke([230.0, 370.0], [680.0, 400.0], [90, 20, 150, 255], 31);
            wide.width = *ugu_core::store::limits::STROKE_WIDTH.end();
            wide.brush = brush;
            let document = history.document();
            let wobble = layer_wobble(document, layer);
            let (mut split, _) = split(&history, layer, frame);
            let pen = crate::stroke::Pen::new(&wide, wobble, document.frames);
            let mut live = LiveStroke::new(
                [900, 760],
                pen,
                split.frame,
                wide.color.0,
                false,
                None,
                None,
            );
            for seen in 1..=wide.points.len() {
                live.update(&wide.points[..seen]);
            }
            let mut drawing = canvas(document);
            composite(&split, &[&live], whole(document), &mut drawing);
            split
                .stamp(
                    &mut Stamp::default(),
                    &wide,
                    false,
                    wobble,
                    document.frames,
                    None,
                    &Default::default(),
                )
                .unwrap();
            let mut committed = canvas(document);
            composite(&split, &[], whole(document), &mut committed);
            history
                .edit("Draw", |document| {
                    command::draw(document, layer, wide, false, None)
                })
                .unwrap();
            let full = render(history.document(), frame);
            let inked_rows = full
                .data_as_u8_slice()
                .chunks(900 * 4)
                .filter(|row| row.chunks(4).any(|pixel| pixel[..3] != [255; 3]))
                .count();
            assert!(inked_rows > 400, "{name}: {inked_rows} rows drawn on");
            let most = max_difference(&committed, &full);
            assert!(most <= 1, "{name}: committed differs by {most}");
            // An aliased line is shown from antialiased coverage cut at the
            // threshold while it is drawn, which rounds some edge pixels
            // the other way at any width (`LiveStroke::line`).
            if brush.engine != BrushEngine::Line || brush.antialias {
                let most = max_difference(&drawing, &full);
                assert!(most <= 1, "{name}: while drawn differs by {most}");
            }
        }
    }

    /// The pen of a fresh install, aliased and 6 wide, in a wave across a
    /// 390×300 canvas as `files::end_to_end` draws it.
    fn ink(seed: u64) -> Stroke {
        Stroke {
            pattern: None,
            points: Arc::from(
                (0..=40)
                    .map(|step| Point {
                        x: 20.0 + step as f32 * 7.0,
                        y: 200.0 + (step as f32 * 0.3 + 2.0).sin() * 25.0,
                        pressure: 1.0,
                    })
                    .collect::<Vec<_>>(),
            ),
            color: Rgba8([0, 0, 0, 255]),
            width: 6.0,
            brush: Brush {
                antialias: false,
                ..ugu_core::brush::BRUSHES[0].brush
            },
            seed,
        }
    }

    #[test]
    fn an_aliased_stroke_stamped_lays_the_pixels_a_full_render_draws() {
        let draw = |history: &mut History, stroke| {
            history
                .edit("Draw", |document| {
                    command::draw(document, LayerId(1), stroke, false, None)
                })
                .unwrap();
        };
        let empty = || History::new(Document::new([390, 300]), false);
        // Drawn from the canvas's corner.
        let covered = || {
            let mut history = empty();
            let mut across = stroke([2.0, 3.0], [388.0, 296.0], [200, 40, 40, 255], 7);
            across.width = 2.0;
            draw(&mut history, across);
            history
        };
        // Drawn in runs, the last from the corner.
        let resampled = || {
            let mut history = History::new(Document::new([320, 200]), false);
            draw(
                &mut history,
                stroke([20.0, 60.0], [300.0, 100.0], [0, 0, 0, 255], 8),
            );
            history
                .edit("Crop", |document| {
                    command::crop_canvas(document, [-30, 20], [260, 240])
                })
                .unwrap();
            draw(
                &mut history,
                stroke([20.0, 210.0], [250.0, 190.0], [0, 0, 0, 255], 9),
            );
            history
                .edit("Resample", |document| {
                    command::resample_image(document, [390, 300], ugu_core::ops::Sampling::Smooth)
                })
                .unwrap();
            history
        };
        // Stamped from the corner of their own pixels, these rounded a
        // pixel at the aliasing threshold apart from a full render.
        for seed in [
            0xae07_639b_28ff_77c5,
            0x25cc_0505_34bf_eed6,
            0x7276_51ff_a42c_c2cc,
            0x9023_5386_c91a_06c7,
        ] {
            for (name, mut history) in [
                ("empty", empty()),
                ("covered", covered()),
                ("resampled", resampled()),
            ] {
                let layer = LayerId(1);
                let (mut split, _) = split(&history, layer, 0);
                let document = history.document();
                split.stamp(
                    &mut Stamp::default(),
                    &ink(seed),
                    false,
                    layer_wobble(document, layer),
                    document.frames,
                    None,
                    &Default::default(),
                );
                let mut shown = canvas(document);
                composite(&split, &[], whole(document), &mut shown);
                draw(&mut history, ink(seed));
                let mut renderer = DocumentRenderer::new(0);
                let mut full = canvas(history.document());
                let plan = RenderPlan::new(history.document(), Purpose::Display, 0);
                renderer.render_plan(history.document(), &plan, 0, None, &mut full);
                let Held::Tiles(stamped) = &split.sources[split.edited.unwrap()] else {
                    unreachable!("a paint layer's pixels are tiles");
                };
                let drawn = renderer.surface(layer).unwrap().to_pixmap();
                assert!(
                    stamped.to_pixmap().data_as_u8_slice() == drawn.data_as_u8_slice(),
                    "{name} layer, seed {seed:#x}"
                );
                assert!(
                    shown.data_as_u8_slice() == full.data_as_u8_slice(),
                    "{name} canvas, seed {seed:#x}"
                );
            }
        }
    }

    #[test]
    fn a_fill_stamped_on_any_layer_is_within_a_level_of_a_full_render() {
        // A ring of a fill, so the fringe falls inside and outside it.
        let ring = Selection::combine(
            Selection::of_shape(&Shape::Ellipse([20.0, 10.0], [100.0, 70.0]), [120, 80]).as_ref(),
            Selection::of_shape(&Shape::Rectangle([45.0, 30.0], [75.0, 50.0]), [120, 80]),
            Combine::Subtract,
        )
        .unwrap();
        let coverage = ugu_core::ops::MaskId(40);
        let selection = ugu_core::ops::MaskId(0);
        for mut history in histories() {
            if history.document().canvas != [120, 80] {
                continue;
            }
            for layer in paint_layers(&history) {
                for (antialias, clip, behind) in [
                    (true, None, false),
                    (false, None, false),
                    (true, Some(selection), false),
                    (true, None, true),
                ] {
                    let (mut split, _) = split(&history, layer, 4);
                    let document = history.document();
                    let color = [30, 140, 90, 200];
                    let rect = split
                        .stamp_fill(
                            ring.mask(),
                            clip.and_then(|id| document.store.masks.get(&id)),
                            antialias,
                            color,
                            behind,
                            None,
                        )
                        .unwrap();
                    assert!(rect[2] > rect[0]);
                    let mut shown = canvas(document);
                    composite(&split, &[], whole(document), &mut shown);
                    history
                        .group("Fill", |group| {
                            if !group.document().store.masks.contains_key(&coverage) {
                                group.apply(|_| {
                                    vec![Change::InsertMask(coverage, ring.mask().clone())]
                                })?;
                            }
                            group.apply(|document| {
                                command::fill(
                                    document,
                                    layer,
                                    coverage,
                                    Rgba8(color),
                                    antialias,
                                    clip,
                                    behind,
                                    None,
                                )
                            })
                        })
                        .unwrap();
                    let mut renderer = DocumentRenderer::new(0);
                    let mut full = canvas(history.document());
                    let plan = RenderPlan::new(history.document(), Purpose::Display, 0);
                    renderer.render_plan(history.document(), &plan, 4, None, &mut full);
                    let Held::Tiles(stamped) = &split.sources[split.edited.unwrap()] else {
                        unreachable!("a paint layer's pixels are tiles");
                    };
                    let drawn = renderer.surface(layer).unwrap().to_pixmap();
                    let most = max_difference(&stamped.to_pixmap(), &drawn);
                    assert!(
                        most <= 1,
                        "{layer:?} antialias {antialias} clip {clip:?}: differs by {most}"
                    );
                    let most = max_difference(&shown, &full);
                    assert!(most <= 2, "{layer:?}: shown differs by {most}");
                }
            }
        }
    }

    fn gradient_fills() -> Vec<ugu_core::gradient::GradientFill> {
        use ugu_core::filter::{Dither, Gradient, Quantize, Stop, UNIT};
        use ugu_core::gradient::{GradientFill, SUBPIXEL, Shape, Spread};
        let stops = |colors: [[u8; 4]; 3]| Gradient {
            stops: [0, UNIT / 3, UNIT]
                .into_iter()
                .zip(colors)
                .map(|(at, color)| Stop {
                    at,
                    color: Rgba8(color),
                })
                .collect(),
        };
        vec![
            GradientFill {
                gradient: stops([[255, 0, 0, 0], [20, 200, 90, 160], [0, 0, 255, 255]]),
                shape: Shape::Linear,
                from: [10 * SUBPIXEL, 7 * SUBPIXEL + 30],
                to: [90 * SUBPIXEL + 5, 60 * SUBPIXEL],
                quantize: Quantize::Smooth,
                spread: Spread::Ordered(Dither::None),
            },
            GradientFill {
                gradient: stops([[0, 0, 0, 255], [250, 250, 0, 200], [255, 255, 255, 40]]),
                shape: Shape::Radial,
                from: [60 * SUBPIXEL, 40 * SUBPIXEL],
                to: [20 * SUBPIXEL, 20 * SUBPIXEL],
                quantize: Quantize::Overall(5),
                spread: Spread::FloydSteinberg,
            },
            GradientFill {
                gradient: stops([[90, 0, 90, 255], [0, 90, 90, 255], [200, 200, 0, 255]]),
                shape: Shape::Linear,
                from: [-20 * SUBPIXEL, 0],
                to: [40 * SUBPIXEL, 70 * SUBPIXEL],
                quantize: Quantize::PerSegment(2),
                spread: Spread::Ordered(Dither::Bayer4),
            },
        ]
    }

    #[test]
    fn gradient_reuse_checks_placement_sampling_and_replacement() {
        let mut h = History::new(Document::new([120, 80]), false);
        let (base, _) = split(&h, LayerId(1), 0);
        let (fresh, changes) = command::add_paint_layer(h.document(), None, 1, "Fresh".into());
        h.edit("Add layer", |_| changes).unwrap();
        let doc = h.document();
        let plan = RenderPlan::new(doc, Purpose::Display, 0);
        assert!(base.with_blank_layer(doc, &plan, fresh).is_some());
        assert!(
            base.with_blank_layer(doc, &RenderPlan::new(doc, Purpose::Display, 1), fresh)
                .is_none()
        );
        assert!(
            base.with_blank_layer(doc, &plan.without_wobble(), fresh)
                .is_none()
        );
        let fill = gradient_fills().remove(0);
        let preview = GradientPreview::new(&fill, None, doc.canvas, 1).replacing(true);
        assert!(preview.matches(&fill, None, doc.canvas, true));
        assert!(!preview.matches(&fill, None, doc.canvas, false));
    }

    #[test]
    fn a_gradient_shown_stamped_and_drawn_again_is_the_same() {
        let selection = ugu_core::ops::MaskId(0);
        for mut history in histories() {
            // A layer of its own, which a full render draws from where the
            // gradient starts.
            let (fresh, changes) = command::add_paint_layer(
                history.document(),
                None,
                history.document().layers.len(),
                "Fresh".to_owned(),
            );
            history.edit("Add layer", |_| changes).unwrap();
            for layer in paint_layers(&history) {
                for (index, fill) in gradient_fills().into_iter().enumerate() {
                    let clip = (index == 1).then_some(selection);
                    let (mut split, _) = split(&history, layer, 4);
                    let document = history.document();
                    let preview = GradientPreview::new(
                        &fill,
                        clip.and_then(|id| document.store.masks.get(&id)),
                        split.edited_size().expect("a paint layer"),
                        4,
                    );
                    let mut dragged = canvas(document);
                    composite_gradient(&split, &preview, whole(document), &mut dragged);
                    let rect = split.stamp_gradient(&preview).expect("it covers pixels");
                    assert!(rect[2] > rect[0] && rect[3] > rect[1]);
                    let mut shown = canvas(document);
                    composite(&split, &[], whole(document), &mut shown);
                    assert!(
                        dragged.data_as_u8_slice() == shown.data_as_u8_slice(),
                        "{layer:?} gradient {index}: shown while dragged"
                    );
                    history
                        .edit("Gradient", |document| {
                            command::gradient(document, layer, fill.clone(), clip)
                        })
                        .unwrap();
                    let mut renderer = DocumentRenderer::new(0);
                    let mut full = canvas(history.document());
                    let plan = RenderPlan::new(history.document(), Purpose::Display, 0);
                    renderer.render_plan(history.document(), &plan, 4, None, &mut full);
                    let Held::Tiles(stamped) = &split.sources[split.edited.unwrap()] else {
                        unreachable!("a paint layer's pixels are tiles");
                    };
                    let drawn = renderer.surface(layer).unwrap().to_pixmap();
                    let most = max_difference(&stamped.to_pixmap(), &drawn);
                    // Over nothing it is the same; over pixels Vello rounds
                    // an image laid over them within a level of `src_over`,
                    // as it does a fill's edge.
                    if layer == fresh && index == 0 {
                        assert_eq!(most, 0, "gradient {index} on a fresh layer");
                    }
                    assert!(most <= 1, "{layer:?} gradient {index}: differs by {most}");
                    let most = max_difference(&shown, &full);
                    assert!(
                        most <= 2,
                        "{layer:?} gradient {index}: shown differs by {most}"
                    );
                }
            }
        }
    }

    /// Eight translucent fills of the whole canvas, one on each layer, which
    /// layers put together ahead of time round differently from one by one.
    fn translucent_fills() -> Document {
        let mut document = Document::new([8, 8]);
        let all = Selection::of_shape(&Shape::Rectangle([0.0, 0.0], [8.0, 8.0]), [8, 8]).unwrap();
        let mask = ugu_core::ops::MaskId(1);
        ugu_core::edit::commit(
            &mut document,
            vec![Change::InsertMask(mask, all.mask().clone())],
        )
        .unwrap();
        for index in 1..8 {
            let (_, changes) =
                command::add_paint_layer(&document, None, index, format!("L{index}"));
            ugu_core::edit::commit(&mut document, changes).unwrap();
        }
        let layers: Vec<LayerId> = document.layers.iter().map(|layer| layer.id).collect();
        for (i, id) in layers.into_iter().enumerate() {
            let i = i as u8;
            let changes = command::update_layer(&document, id, |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.opacity = 0.53 + 0.05 * f32::from(i);
                }
            })
            .unwrap();
            ugu_core::edit::commit(&mut document, changes).unwrap();
            let color = Rgba8([30 + 20 * i, 130 - 5 * i, 57 + 14 * i, 100 + 11 * i]);
            let changes = command::fill(&document, id, mask, color, true, None, false, None);
            ugu_core::edit::commit(&mut document, changes).unwrap();
        }
        document
    }

    #[test]
    fn over_the_budget_the_split_shows_the_bytes_of_a_full_render() {
        let document = translucent_fills();
        let layers: Vec<LayerId> = document.layers.iter().map(|layer| layer.id).collect();
        let mut full = canvas(&document);
        DocumentRenderer::new(8).render(&document, 0, Purpose::Display, &mut full);
        for layer in layers {
            for budget in [usize::MAX, 0] {
                let mut renderer = DocumentRenderer::new(8);
                renderer.set_surface_budget(budget);
                let mut display = canvas(&document);
                renderer
                    .split(&document, layer, 0, None, &mut display)
                    .expect("nothing stops it");
                assert!(
                    display.data_as_u8_slice() == full.data_as_u8_slice(),
                    "{layer:?} at budget {budget}: differs by {}",
                    max_difference(&display, &full)
                );
            }
        }
    }

    #[test]
    fn over_the_budget_the_split_keeps_every_layer_editable() {
        for history in histories().into_iter().chain(animated_histories()) {
            over_the_budget(history, 0);
        }
    }

    #[test]
    fn over_the_budget_the_split_knows_where_every_layer_is_drawn() {
        for history in histories().into_iter().chain(animated_histories()) {
            let document = history.document();
            let shown: Vec<LayerId> = RenderPlan::new(document, Purpose::Display, 4)
                .layers
                .iter()
                .map(|(id, _)| *id)
                .collect();
            let [width, height] = document.canvas;
            for &edited in &shown {
                let split = |budget| {
                    let mut renderer = DocumentRenderer::new(4);
                    renderer.set_surface_budget(budget);
                    renderer
                        .split(document, edited, 4, None, &mut canvas(document))
                        .expect("nothing stops it")
                };
                let (full, reduced) = (split(usize::MAX), split(0));
                assert!(reduced.layers.is_none(), "{edited:?}: not over the budget");
                for &layer in &shown {
                    assert!(full.painted(layer).is_some(), "{layer:?} draws nothing");
                    assert_eq!(reduced.painted(layer), full.painted(layer), "{layer:?}");
                    for y in 0..height {
                        for x in 0..width {
                            assert_eq!(
                                reduced.covers(layer, x, y),
                                full.covers(layer, x, y),
                                "{layer:?} at {x}, {y} editing {edited:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// Checks editing each layer of `history` over the budget; after a
    /// stroke is stamped, `crossing` pixels in a thousand may differ by more
    /// than a level.
    fn over_the_budget(mut history: History, crossing: usize) {
        // The layers shown on the frame edited.
        let shown: Vec<LayerId> = RenderPlan::new(history.document(), Purpose::Display, 4)
            .layers
            .iter()
            .map(|(id, _)| *id)
            .collect();
        for layer in shown {
            let mut display = canvas(history.document());
            let mut renderer = DocumentRenderer::new(4);
            renderer.set_surface_budget(0);
            let mut split = renderer
                .split(history.document(), layer, 4, None, &mut display)
                .expect("nothing stops it");
            // Put together ahead of time where nothing changes, and laid
            // in the order a full render lays it: the same bytes, as are
            // those drawn one step at a time over the budget.
            let full = render(history.document(), 4);
            assert!(
                display.data_as_u8_slice() == full.data_as_u8_slice(),
                "{layer:?}: differs by {}",
                max_difference(&display, &full)
            );
            let plan = RenderPlan::new(history.document(), Purpose::Display, 4);
            let cycle = ugu_core::motion::frame_in_cycle(4, history.document().frames);
            let mut streamed = canvas(history.document());
            assert!(renderer.render_streamed(history.document(), &plan, cycle, 1, &mut streamed));
            assert!(streamed.data_as_u8_slice() == full.data_as_u8_slice());
            assert!(split.edited.is_some());
            assert!(split.sources.len() < 6);

            let new = stroke([0.0, 40.0], [120.0, 35.0], [90, 20, 150, 180], 600);
            let document = history.document();
            split
                .stamp(
                    &mut Stamp::default(),
                    &new,
                    false,
                    layer_wobble(document, layer),
                    document.frames,
                    None,
                    &Default::default(),
                )
                .unwrap();
            let mut shown = canvas(history.document());
            composite(&split, &[], whole(history.document()), &mut shown);
            history
                .edit("Draw", |document| {
                    command::draw(document, layer, new, false, None)
                })
                .unwrap();
            // A stamped stroke is within a level, as within the budget.
            let full = render(history.document(), 4);
            let pixels = (full.width() as usize) * (full.height() as usize);
            let off = shown
                .data_as_u8_slice()
                .chunks(4)
                .zip(full.data_as_u8_slice().chunks(4))
                .filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 1))
                .count();
            assert!(
                off * 1000 <= pixels * crossing,
                "{layer:?} after a stroke: {off} pixels differ by more than a level, \
                 most by {}",
                max_difference(&shown, &full)
            );
        }
    }

    #[test]
    fn free_drag_spans_match_full_warps_across_tiles() {
        use crate::free_warp::{Warp, warp_on_pixmap};
        use ugu_core::ops::Sampling;
        let mut history = History::new(Document::new([640, 480]), false);
        let layer = LayerId(1);
        history
            .edit("Draw", |d| {
                command::draw(
                    d,
                    layer,
                    stroke([50., 50.], [500., 370.], [255, 40, 110, 200], 1),
                    false,
                    None,
                )
            })
            .unwrap();
        let (mut split, _) = split(&history, layer, 0);
        let original = split.edited_tiles().unwrap().to_pixmap();
        let mask = ugu_core::store::Mask {
            bounds: [64, 48, 320, 256],
            bits: vec![0xf7; 40 * 256].into(),
        };
        let mut moving = split.begin_move(&mask, 8).unwrap();
        let mut expected = Pixmap::new(640, 480);
        for (corners, sampling, keep) in [
            (
                [[210., 70.], [610., 95.], [550., 380.], [220., 360.]],
                Sampling::Smooth,
                false,
            ),
            (
                [[-65., -42.], [220., 5.], [200., 270.], [-30., 250.]],
                Sampling::Nearest,
                true,
            ),
            (
                [[80., 80.], [120., 80.], [120., 110.], [80., 110.]],
                Sampling::Smooth,
                true,
            ),
            ([[10., 10.]; 4], Sampling::Nearest, false),
        ] {
            split.show_free_move(&mut moving, corners, sampling, keep);
            warp_on_pixmap(
                &original,
                &mut expected,
                [0, 0],
                1,
                &mask,
                Warp::Preview(corners),
                sampling,
                keep,
            );
            assert_eq!(
                max_difference(&split.edited_tiles().unwrap().to_pixmap(), &expected),
                0
            );
        }
    }

    #[test]
    fn a_pending_transform_shown_on_any_layer_is_within_a_level_of_a_full_render() {
        use ugu_core::ops::{Affine as Transform, Sampling};
        let centre = [65.0, 45.0];
        // The first and the fourth leave the canvas altogether.
        let transforms = [
            (Transform::translation(500.0, 0.0), Sampling::Smooth),
            (Transform::translation(7.5, -3.25), Sampling::Smooth),
            (Transform::translation(-12.0, 5.0), Sampling::Smooth),
            (Transform::translation(0.0, -500.0), Sampling::Nearest),
            (Transform::rotation_about(0.52, centre), Sampling::Smooth),
            (
                Transform::scaling_about([0.3, 0.4], centre),
                Sampling::Smooth,
            ),
            (
                Transform::scaling_about([-1.7, 1.3], centre),
                Sampling::Nearest,
            ),
            (Transform::rotation_about(-0.3, centre), Sampling::Nearest),
        ];
        let mask = ugu_core::ops::MaskId(0);
        for history in histories() {
            if history.document().canvas != [120, 80] {
                continue;
            }
            for layer in paint_layers(&history) {
                for keep_source in [false, true] {
                    let (mut split, _) = split(&history, layer, 4);
                    let document = history.document();
                    let selection = document.store.masks.get(&mask).unwrap();
                    let mut moving = split.begin_move(selection, 2).unwrap();
                    // One after another, as a drag shows them.
                    for (transform, sampling) in transforms {
                        split.show_move(&mut moving, transform, sampling, keep_source);
                        let mut moved = History::new(document.clone(), false);
                        moved
                            .edit("Transform", |document| {
                                command::transform_selection(
                                    document,
                                    layer,
                                    mask,
                                    transform,
                                    sampling,
                                    keep_source,
                                )
                            })
                            .unwrap();
                        let mut renderer = DocumentRenderer::new(0);
                        let mut full = canvas(moved.document());
                        let plan = RenderPlan::new(moved.document(), Purpose::Display, 0);
                        renderer.render_plan(moved.document(), &plan, 4, None, &mut full);
                        let Held::Tiles(shown_layer) = &split.sources[split.edited.unwrap()] else {
                            unreachable!("a paint layer's pixels are tiles");
                        };
                        let drawn = renderer.surface(layer).unwrap().to_pixmap();
                        let most = max_difference(&shown_layer.to_pixmap(), &drawn);
                        assert!(
                            most <= 1,
                            "{layer:?} {transform:?} keep {keep_source}: differs by {most}"
                        );
                        let mut shown = canvas(document);
                        composite(&split, &[], whole(document), &mut shown);
                        let most = max_difference(&shown, &full);
                        assert!(
                            most <= 2,
                            "{layer:?} {transform:?}: shown differs by {most}"
                        );
                    }
                    split.show_move(
                        &mut moving,
                        Transform::IDENTITY,
                        Sampling::Smooth,
                        keep_source,
                    );
                    let mut shown = canvas(document);
                    composite(&split, &[], whole(document), &mut shown);
                    assert!(shown.data_as_u8_slice() == render(document, 4).data_as_u8_slice());
                    split.show_move(&mut moving, transforms[4].0, Sampling::Smooth, keep_source);
                    split.end_move(moving, false);
                    composite(&split, &[], whole(document), &mut shown);
                    assert!(shown.data_as_u8_slice() == render(document, 4).data_as_u8_slice());
                }
            }
        }
    }

    #[test]
    fn a_dragged_transform_glanced_at_matches_the_shown_one() {
        use ugu_core::ops::{Affine as Transform, Sampling};
        let centre = [65.0, 45.0];
        let transforms = [
            Transform::translation(8.0, -4.0),
            Transform::rotation_about(0.52, centre),
            Transform::scaling_about([-1.7, 1.3], centre),
            Transform::translation(-12.0, 5.0),
        ];
        let mask = ugu_core::ops::MaskId(0);
        for history in histories() {
            if history.document().canvas != [120, 80] {
                continue;
            }
            let document = history.document();
            let selection = document.store.masks.get(&mask).unwrap();
            for layer in paint_layers(&history) {
                for keep_source in [false, true] {
                    let (mut split, _) = split(&history, layer, 4);
                    let mut moving = split.begin_move(selection, 2).unwrap();
                    let mut same = split.glance(&moving, whole(document), 1, 2).unwrap();
                    let mut corner = split.glance(&moving, [37, 21, 120, 80], 1, 2).unwrap();
                    let mut small = split.glance(&moving, whole(document), 2, 2).unwrap();
                    assert_eq!(corner.origin(), [37, 21]);
                    assert_eq!(small.pixels().width(), 60);
                    small.show(Transform::IDENTITY, Sampling::Smooth, keep_source);
                    let (_, mean) = differences(small.pixels(), &halved(&render(document, 4)));
                    assert!(mean < 0.1, "{layer:?} unmoved: {mean}");
                    for transform in transforms {
                        for glance in [&mut same, &mut corner, &mut small] {
                            glance.show(transform, Sampling::Smooth, keep_source);
                        }
                        split.show_move(&mut moving, transform, Sampling::Smooth, keep_source);
                        let mut shown = canvas(document);
                        composite(&split, &[], whole(document), &mut shown);
                        let most = max_difference(same.pixels(), &shown);
                        assert!(most <= 2, "{layer:?} {transform:?}: differs by {most}");
                        let crop = cropped(&shown, [37, 21, 120, 80]);
                        assert!(max_difference(corner.pixels(), &crop) <= 2);
                        // Averaging before blending, and sampling the smaller
                        // pixels, blur edges, but the picture is in place.
                        let (most, mean) = differences(small.pixels(), &halved(&shown));
                        assert!(
                            mean < 1.5,
                            "{layer:?} {transform:?}: mean {mean}, most {most}"
                        );
                    }
                    for glance in [&mut same, &mut small] {
                        glance.show(Transform::IDENTITY, Sampling::Smooth, keep_source);
                    }
                    assert!(
                        same.pixels().data_as_u8_slice() == render(document, 4).data_as_u8_slice()
                    );
                }
            }
        }
    }

    #[test]
    fn mask_hits_stop_at_the_canvas_even_with_reduced_sources() {
        use ugu_core::document::LayerMask;
        let mut doc = history().document().clone();
        let id = doc.layers[0].id;
        for inverted in [true, false] {
            let mut mask = LayerMask::reveal_all(doc.canvas);
            mask.inverted = inverted;
            doc.layers[0].mask = Some(mask);
            for budget in [usize::MAX, 0] {
                let mut renderer = DocumentRenderer::new(0);
                renderer.set_surface_budget(budget);
                let split = renderer
                    .split(&doc, id, 0, None, &mut canvas(&doc))
                    .unwrap();
                assert_eq!(split.layers.is_none(), budget == 0);
                let hit = |p| split.mask_allows(&doc.layers[0], p);
                assert_eq!(hit([119.5, 79.5]), !inverted);
                for point in [[-1., 0.], [120., 0.], [0., 80.]] {
                    assert!(
                        !hit(point),
                        "{point:?}, inverted={inverted}, budget={budget}"
                    );
                }
            }
        }
    }

    #[test]
    fn editing_a_reveal_all_mask_preserves_a_pass_through_group() {
        use ugu_core::document::LayerMask;
        let mut history = history();
        let (group, changes) =
            command::wrap_in_group(history.document(), LayerId(1), "pass".into()).unwrap();
        history.edit("Group", |_| changes).unwrap();
        let mut doc = history.document().clone();
        let LayerKind::Group(g) = &mut doc.layers[0].kind else {
            unreachable!()
        };
        g.blend = Blend::Through;
        let LayerKind::Paint(p) = &mut g.children[0].kind else {
            unreachable!()
        };
        p.blend = Blend::Multiply;
        let original = render(&doc, 4);
        doc.layers[0].mask = Some(LayerMask::reveal_all(doc.canvas));
        assert_eq!(max_difference(&original, &render(&doc, 4)), 0);
        for budget in [usize::MAX, 0] {
            let mut renderer = DocumentRenderer::new(0);
            renderer.set_surface_budget(budget);
            let mut shown = canvas(&doc);
            let plan = RenderPlan::editing_mask(&doc, group, 4);
            let split = renderer
                .split_plan(&doc, group, plan, None, &mut shown)
                .unwrap();
            assert!(split.edited.is_some());
            assert_eq!(max_difference(&shown, &original), 0, "budget {budget}");
        }
    }

    #[test]
    fn a_clipped_sibling_keeps_the_nested_groups_coverage_over_an_opaque_backdrop() {
        use ugu_core::document::LayerMask;
        let mut h = history();
        // The clipped layer reads a partially opaque Multiply layer. An
        // empty sibling and a pair of pass-through wrappers must be inert.
        let original = render(h.document(), 4);
        let (inner, changes) =
            command::wrap_in_group(h.document(), LayerId(2), "inner".into()).unwrap();
        h.edit("Group", |_| changes).unwrap();
        let (outer, changes) = command::wrap_in_group(h.document(), inner, "outer".into()).unwrap();
        h.edit("Group", |_| changes).unwrap();
        let (blank, changes) =
            command::add_paint_layer(h.document(), Some(outer), 1, "empty".into());
        h.edit("Add", |_| changes).unwrap();
        let mut doc = h.document().clone();
        let LayerKind::Group(g) = &mut doc.layers[1].kind else {
            unreachable!()
        };
        g.blend = Blend::Through;
        let LayerKind::Group(nested) = &mut g.children[0].kind else {
            unreachable!()
        };
        nested.blend = Blend::Through;
        assert_eq!(max_difference(&original, &render(&doc, 4)), 0);
        // An inverted empty mask still goes through the masked group path.
        let mut reveal = LayerMask::hide_all(doc.canvas);
        reveal.inverted = true;
        doc.layers[1].mask = Some(reveal.clone());
        let LayerKind::Group(g) = &mut doc.layers[1].kind else {
            unreachable!()
        };
        g.children[0].mask = Some(reveal);
        doc.validate().unwrap();
        for budget in [0, usize::MAX] {
            let mut renderer = DocumentRenderer::new(8);
            renderer.set_surface_budget(budget);
            let mut pix = canvas(&doc);
            renderer.render(&doc, 4, Purpose::Export, &mut pix);
            assert_eq!(max_difference(&original, &pix), 0);
            for id in [LayerId(1), LayerId(2), LayerId(3), blank, outer, inner] {
                let plan = if id == outer || id == inner {
                    RenderPlan::editing_mask(&doc, id, 4)
                } else {
                    RenderPlan::new(&doc, Purpose::Display, 4)
                };
                let split = renderer.split_plan(&doc, id, plan, None, &mut pix).unwrap();
                assert!(split.edited.is_some());
                composite(&split, &[], whole(&doc), &mut pix);
                assert_eq!(
                    max_difference(&original, &pix),
                    0,
                    "{id:?}, budget={budget}"
                );
            }
        }
    }

    #[test]
    fn masked_pass_through_and_its_clipped_sibling_agree_on_all_render_paths() {
        use ugu_core::document::LayerMask;
        use ugu_core::ops::{MaskId, Op};
        let mut h = history();
        let (group, changes) =
            command::wrap_in_group(h.document(), LayerId(2), "pass".into()).unwrap();
        h.edit("Group", |_| changes).unwrap();
        let mut doc = h.document().clone();
        let LayerKind::Group(g) = &mut doc.layers[1].kind else {
            unreachable!()
        };
        g.blend = Blend::Through;
        for blur in [false, true] {
            if blur {
                let (_, edits) = command::add_filter_layer(
                    &doc,
                    None,
                    doc.layers.len(),
                    "blur".into(),
                    ugu_core::filter::Effect::new_gaussian_blur(),
                );
                ugu_core::edit::commit(&mut doc, edits).unwrap();
            }
            for inverted in [false, true] {
                let mut mask = LayerMask::hide_all(doc.canvas);
                mask.inverted = inverted;
                mask.ops.push(Op::Fill {
                    coverage: MaskId(0),
                    color: Rgba8([255, 255, 255, 128]),
                    antialias: false,
                    clip: None,
                    behind: false,
                    follow: None,
                    pattern: None,
                });
                doc.layers[1].mask = Some(mask);
                let full = render(&doc, 4);
                for budget in [0, usize::MAX] {
                    let mut renderer = DocumentRenderer::new(0);
                    renderer.set_surface_budget(budget);
                    let mut pix = canvas(&doc);
                    renderer.render(&doc, 4, Purpose::Display, &mut pix);
                    assert_eq!(
                        max_difference(&full, &pix),
                        0,
                        "frame, blur={blur}, budget={budget}"
                    );
                    for id in [LayerId(1), LayerId(2), LayerId(3), LayerId(4), group] {
                        let plan = if id == group {
                            RenderPlan::editing_mask(&doc, id, 4)
                        } else {
                            RenderPlan::new(&doc, Purpose::Display, 4)
                        };
                        let split = renderer.split_plan(&doc, id, plan, None, &mut pix).unwrap();
                        assert!(split.edited.is_some(), "{id:?}");
                        composite(&split, &[], whole(&doc), &mut pix);
                        assert_eq!(
                            max_difference(&full, &pix),
                            0,
                            "{id:?} blur={blur} budget={budget}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_under_a_blur_updates_the_entire_filtered_footprint() {
        use ugu_core::ops::{Affine as Transform, Sampling};
        let mut history = history();
        for _ in 0..2 {
            history
                .edit("Blur", |document| {
                    command::add_filter_layer(
                        document,
                        None,
                        document.layers.len(),
                        "blur".into(),
                        ugu_core::filter::Effect::new_gaussian_blur(),
                    )
                    .1
                })
                .unwrap();
        }
        let document = history.document();
        let selection = &document.store.masks[&ugu_core::ops::MaskId(0)];
        let (split, _) = split(&history, LayerId(1), 4);
        let moving = split.begin_move(selection, 2).unwrap();
        for shrink in [1, 2] {
            let glance = || split.glance(&moving, whole(document), shrink, 2).unwrap();
            let mut drag = glance();
            let at = Transform::translation(-22., -6.);
            drag.show(Transform::translation(25., 3.), Sampling::Smooth, false);
            drag.show(at, Sampling::Smooth, false);
            let mut expected = glance();
            expected.show(at, Sampling::Smooth, false);
            let [left, top, right, bottom] = [40, 20, 96, 66];
            let mut corner = split
                .glance(&moving, [left, top, right, bottom], shrink, 2)
                .unwrap();
            corner.show(at, Sampling::Smooth, false);
            let [x, y] = corner.origin();
            let observed = cropped(
                corner.pixels(),
                [left - x, top - y, right - x, bottom - y].map(|v| v / shrink),
            );
            let wanted = cropped(
                expected.pixels(),
                [left, top, right, bottom].map(|v| v / shrink),
            );
            assert_eq!(
                max_difference(&observed, &wanted),
                0,
                "viewport at 1/{shrink}"
            );
            assert_eq!(
                max_difference(drag.pixels(), expected.pixels()),
                0,
                "shrink {shrink}"
            );
        }
    }

    #[test]
    fn a_transform_glanced_at_lays_filters_where_the_canvas_does() {
        use ugu_core::ops::{Affine as Transform, Sampling};
        let history = filtered(history());
        let document = history.document();
        let selection = document.store.masks.get(&ugu_core::ops::MaskId(0)).unwrap();
        for layer in paint_layers(&history) {
            let (split, _) = split(&history, layer, 4);
            let moving = split.begin_move(selection, 2).unwrap();
            let corner_rect = [37, 21, 120, 80];
            let mut corner = split.glance(&moving, corner_rect, 1, 2).unwrap();
            corner.show(Transform::IDENTITY, Sampling::Smooth, false);
            let full = render(document, 4);
            assert!(
                corner.pixels().data_as_u8_slice()
                    == cropped(&full, corner_rect).data_as_u8_slice(),
                "{layer:?} in a corner"
            );
            let mut small = split.glance(&moving, [38, 22, 120, 80], 2, 2).unwrap();
            small.show(Transform::IDENTITY, Sampling::Smooth, false);
            let plan = RenderPlan::new(document, Purpose::Display, 4);
            let mut scaled = Pixmap::new(60, 40);
            DocumentRenderer::new(0).render_scaled(document, &plan, 4, None, 2, &mut scaled);
            // Bands and tone edges flip on pixels averaged before the
            // filter; tones laid at their full size or from the corner of
            // the glance differ by about ten times as much.
            let (_, mean) = differences(small.pixels(), &cropped(&scaled, [19, 11, 60, 40]));
            assert!(mean < 3.0, "{layer:?} smaller: {mean}");
        }
    }

    fn cropped(pixmap: &Pixmap, [left, top, right, bottom]: PixelRect) -> Pixmap {
        let mut out = Pixmap::new((right - left) as u16, (bottom - top) as u16);
        let width = usize::from(pixmap.width());
        let from = pixmap.data_as_u8_slice().as_chunks::<4>().0;
        for (row, line) in out
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut((right - left) as usize)
            .enumerate()
        {
            let at = (top as usize + row) * width + left as usize;
            line.copy_from_slice(&from[at..at + line.len()]);
        }
        out
    }

    fn halved(pixmap: &Pixmap) -> Pixmap {
        let [width, height] = [pixmap.width(), pixmap.height()].map(usize::from);
        let from = pixmap.data_as_u8_slice().as_chunks::<4>().0;
        let mut out = Pixmap::new(width.div_ceil(2) as u16, height.div_ceil(2) as u16);
        let out_width = usize::from(out.width());
        for (index, pixel) in out
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let [x, y] = [index % out_width * 2, index / out_width * 2];
            let mut sum = [0u32; 4];
            let mut count = 0;
            for [dx, dy] in [[0, 0], [1, 0], [0, 1], [1, 1]] {
                if x + dx < width && y + dy < height {
                    count += 1;
                    for channel in 0..4 {
                        sum[channel] += u32::from(from[(y + dy) * width + x + dx][channel]);
                    }
                }
            }
            *pixel = sum.map(|value| ((value + count / 2) / count) as u8);
        }
        out
    }

    /// The largest and the mean difference of any channel.
    fn differences(a: &Pixmap, b: &Pixmap) -> (u8, f64) {
        let (a, b) = (a.data_as_u8_slice(), b.data_as_u8_slice());
        assert_eq!(a.len(), b.len());
        let most = a
            .iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        let sum: u64 = a
            .iter()
            .zip(b)
            .map(|(a, b)| u64::from(a.abs_diff(*b)))
            .sum();
        (most, sum as f64 / a.len() as f64)
    }

    fn pose(frame: u32, offset: [f64; 2], rotation: f64, scale: f64, flip: bool) -> Key {
        Key {
            frame,
            pose: Pose {
                offset,
                rotation,
                scale,
                flip,
                opacity: 1.0,
            },
            ease: Ease::Linear,
        }
    }

    fn set_keys(history: &mut History, id: LayerId, pivot: [f64; 2], keys: &[Key]) {
        history
            .edit("Keys", |document| {
                command::update_layer(document, id, |layer| {
                    layer.keys_mut().pivot = pivot;
                    for key in keys {
                        layer.keys_mut().set(*key);
                    }
                })
                .unwrap()
            })
            .unwrap();
    }

    /// `history` with keys on every kind of layer: the first layer turns and
    /// moves by fractions of a pixel, the Multiply base moves by whole
    /// pixels under the layer clipped to it, and the Screen group flips and
    /// scales. The group's layer goes into an animation folder with a second
    /// cel shown from frame 2.
    fn animated(mut history: History) -> History {
        let ids: Vec<LayerId> = history
            .document()
            .layers
            .iter()
            .map(|layer| layer.id)
            .collect();
        let (first, middle, group) = (ids[0], ids[1], ids[3]);
        set_keys(
            &mut history,
            first,
            [60.0, 40.0],
            &[
                pose(0, [0.0, 0.0], 0.0, 1.0, false),
                pose(4, [7.3, -2.6], 23.0, 1.1, false),
            ],
        );
        set_keys(
            &mut history,
            middle,
            [0.0, 0.0],
            &[
                pose(1, [6.0, -3.0], 0.0, 1.0, false),
                pose(5, [-4.0, 2.0], 90.0, 1.0, false),
            ],
        );
        set_keys(
            &mut history,
            group,
            [50.0, 30.0],
            &[
                pose(0, [0.0, 0.0], 0.0, 1.0, true),
                pose(3, [3.0, 1.5], -10.0, 0.8, false),
            ],
        );
        let LayerKind::Group(content) = &history.document().layer(group).unwrap().kind else {
            unreachable!("the fixture's group")
        };
        let top = content.children[0].id;
        let mut folder = LayerId(0);
        history
            .edit("Folder", |document| {
                let (id, changes) =
                    command::make_animation_folder(document, top, "Walk".to_owned()).unwrap();
                folder = id;
                changes
            })
            .unwrap();
        let mut cel = LayerId(0);
        history
            .edit("Cel", |document| {
                let (id, changes) =
                    command::new_cel(document, folder, 2, "Cel".to_owned()).unwrap();
                cel = id;
                changes
            })
            .unwrap();
        history
            .edit("Draw", |document| {
                let line = stroke([20.0, 10.0], [90.0, 70.0], [250, 120, 0, 255], 7);
                command::draw(document, cel, line, false, None)
            })
            .unwrap();
        history
    }

    fn animated_histories() -> Vec<History> {
        histories().into_iter().map(animated).collect()
    }

    /// `history` with filter layers: a dithered gradient map low down, a
    /// tone clipped to the layer the third layer is clipped to, one in the
    /// top group if there is one, and a faded tone without paper on top.
    fn filtered(mut history: History) -> History {
        use ugu_core::filter::{
            Dither, Effect, Gradient, Quantize, Screentone, Stop, ToneShape, UNIT,
        };
        let map = Effect::GradientMap {
            gradient: Gradient {
                stops: vec![
                    Stop {
                        at: 0,
                        color: Rgba8([20, 10, 60, 255]),
                    },
                    Stop {
                        at: UNIT / 2,
                        color: Rgba8([220, 60, 40, 160]),
                    },
                    Stop {
                        at: UNIT,
                        color: Rgba8([255, 250, 200, 255]),
                    },
                ],
            },
            quantize: Quantize::Overall(4),
            dither: Dither::Bayer4,
        };
        let tone = |shape, angle, paper| {
            Effect::Screentone(Screentone {
                shape,
                size: 6,
                angle,
                ink: Rgba8([10, 10, 40, 255]),
                paper,
            })
        };
        let add = |history: &mut History,
                   parent: Option<LayerId>,
                   index: usize,
                   effect: Effect,
                   change: &dyn Fn(&mut ugu_core::document::FilterLayer)| {
            let mut added = LayerId(0);
            history
                .edit("Add filter", |document| {
                    let (id, changes) =
                        command::add_filter_layer(document, parent, index, "f".into(), effect);
                    added = id;
                    changes
                })
                .unwrap();
            history
                .edit("Change filter", |document| {
                    command::update_layer(document, added, |layer| {
                        if let LayerKind::Filter(filter) = &mut layer.kind {
                            change(filter);
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        };
        let top = history.document().layers.len();
        let group = history
            .document()
            .layers
            .iter()
            .rfind(|layer| matches!(layer.kind, LayerKind::Group(_)))
            .map(|layer| layer.id);
        add(
            &mut history,
            None,
            top,
            tone(ToneShape::Dot, 30, None),
            &|filter| filter.opacity = 0.6,
        );
        if let Some(group) = group {
            add(
                &mut history,
                Some(group),
                1,
                tone(ToneShape::Line, -45, Some(Rgba8([240, 240, 255, 255]))),
                &|filter| filter.blend = Blend::Multiply,
            );
        }
        add(
            &mut history,
            None,
            3,
            tone(ToneShape::Cross, 0, Some(Rgba8([255, 255, 255, 128]))),
            &|filter| {
                filter.clip_to_below = true;
                filter.blend = Blend::Screen;
            },
        );
        add(&mut history, None, 1, map, &|filter| filter.opacity = 0.8);
        history
    }

    fn filtered_histories() -> Vec<History> {
        histories()
            .into_iter()
            .chain(animated_histories())
            .map(filtered)
            .collect()
    }

    #[test]
    fn filter_layers_draw_alike_on_every_path_and_thread_count() {
        for (history, plain) in filtered_histories()
            .into_iter()
            .zip(histories().into_iter().chain(animated_histories()))
        {
            let document = history.document();
            for frame in [0, 3] {
                let full = render(document, frame);
                assert!(
                    full.data_as_u8_slice() != render(plain.document(), frame).data_as_u8_slice(),
                    "the filters change the frame"
                );
                let mut threaded = canvas(document);
                DocumentRenderer::new(8).render(document, frame, Purpose::Display, &mut threaded);
                assert!(threaded.data_as_u8_slice() == full.data_as_u8_slice());
                let mut streamed = canvas(document);
                let mut renderer = DocumentRenderer::new(4);
                renderer.set_surface_budget(0);
                renderer.render(document, frame, Purpose::Display, &mut streamed);
                assert!(
                    streamed.data_as_u8_slice() == full.data_as_u8_slice(),
                    "frame {frame} streamed: differs by {}",
                    max_difference(&streamed, &full)
                );
                let mut exported = canvas(document);
                DocumentRenderer::new(2).render(document, frame, Purpose::Export, &mut exported);
                assert!(exported.data_as_u8_slice() == full.data_as_u8_slice());
                for layer in RenderPlan::new(document, Purpose::Display, frame)
                    .layers
                    .iter()
                    .map(|(id, _)| *id)
                {
                    let (split, display) = split(&history, layer, frame);
                    assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
                    let mut pieces = canvas(document);
                    let [w, h] = document.canvas;
                    for rect in [[0, 0, w, h / 3], [0, h / 3, w / 2, h], [w / 2, h / 3, w, h]] {
                        composite(&split, &[], rect, &mut pieces);
                    }
                    assert!(
                        pieces.data_as_u8_slice() == full.data_as_u8_slice(),
                        "{layer:?} frame {frame}: differs by {}",
                        max_difference(&pieces, &full)
                    );
                }
            }
        }
    }

    /// `history` with a gradient laid on each paint layer, the first cut to
    /// the selection mask.
    fn with_gradients(mut history: History) -> History {
        let fills = gradient_fills();
        for (index, layer) in paint_layers(&history).into_iter().enumerate() {
            let fill = fills[index % fills.len()].clone();
            let clip = (index == 0).then_some(ugu_core::ops::MaskId(0));
            history
                .edit("Gradient", |document| {
                    command::gradient(document, layer, fill, clip)
                })
                .unwrap();
        }
        history
    }

    #[test]
    fn gradients_draw_alike_on_every_path_and_thread_count() {
        for (history, plain) in histories()
            .into_iter()
            .chain(animated_histories())
            .map(with_gradients)
            .zip(histories().into_iter().chain(animated_histories()))
        {
            let document = history.document();
            for frame in [0, 3] {
                let full = render(document, frame);
                assert!(
                    full.data_as_u8_slice() != render(plain.document(), frame).data_as_u8_slice(),
                    "the gradients change the frame"
                );
                let mut threaded = canvas(document);
                DocumentRenderer::new(8).render(document, frame, Purpose::Display, &mut threaded);
                assert!(threaded.data_as_u8_slice() == full.data_as_u8_slice());
                let mut streamed = canvas(document);
                let mut renderer = DocumentRenderer::new(4);
                renderer.set_surface_budget(0);
                renderer.render(document, frame, Purpose::Display, &mut streamed);
                assert!(
                    streamed.data_as_u8_slice() == full.data_as_u8_slice(),
                    "frame {frame} streamed: differs by {}",
                    max_difference(&streamed, &full)
                );
                let mut exported = canvas(document);
                DocumentRenderer::new(2).render(document, frame, Purpose::Export, &mut exported);
                assert!(exported.data_as_u8_slice() == full.data_as_u8_slice());
                for layer in paint_layers(&history) {
                    let (split, display) = split(&history, layer, frame);
                    assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
                    let mut pieces = canvas(document);
                    let [w, h] = document.canvas;
                    for rect in [[0, 0, w, h / 3], [0, h / 3, w / 2, h], [w / 2, h / 3, w, h]] {
                        composite(&split, &[], rect, &mut pieces);
                    }
                    assert!(
                        pieces.data_as_u8_slice() == full.data_as_u8_slice(),
                        "{layer:?} frame {frame}: differs by {}",
                        max_difference(&pieces, &full)
                    );
                }
            }
        }
    }

    #[test]
    fn over_the_budget_the_split_keeps_layers_with_gradients_editable() {
        for history in histories().into_iter().map(with_gradients) {
            over_the_budget(history, 0);
        }
    }

    #[test]
    fn over_the_budget_the_split_keeps_layers_under_filters_editable() {
        // A filter that bands or inks turns a level the stamp is off by
        // into a band where it crosses a threshold, at a few pixels.
        for history in filtered_histories() {
            over_the_budget(history, 1);
        }
    }

    #[test]
    fn keyed_layers_and_cels_draw_alike_on_every_path_and_thread_count() {
        for history in animated_histories() {
            let document = history.document();
            for frame in [0, 1, 2, 3, 6, 29] {
                let full = render(document, frame);
                for threads in [1, 8] {
                    let mut threaded = canvas(document);
                    DocumentRenderer::new(threads).render(
                        document,
                        frame,
                        Purpose::Display,
                        &mut threaded,
                    );
                    assert!(
                        threaded.data_as_u8_slice() == full.data_as_u8_slice(),
                        "frame {frame}, {threads} threads"
                    );
                }
                let mut streamed = canvas(document);
                let mut renderer = DocumentRenderer::new(4);
                renderer.set_surface_budget(0);
                renderer.render(document, frame, Purpose::Display, &mut streamed);
                assert!(
                    streamed.data_as_u8_slice() == full.data_as_u8_slice(),
                    "frame {frame} streamed"
                );
                let mut exported = canvas(document);
                DocumentRenderer::new(2).render(document, frame, Purpose::Export, &mut exported);
                assert!(exported.data_as_u8_slice() == full.data_as_u8_slice());
            }
            // The keys and the folder do move things.
            assert!(
                render(document, 0).data_as_u8_slice() != render(document, 3).data_as_u8_slice()
            );
        }
    }

    #[test]
    fn the_split_of_a_moved_layer_puts_back_the_frame_in_any_pieces() {
        for history in animated_histories() {
            let document = history.document();
            for frame in [0, 2, 3] {
                let full = render(document, frame);
                for layer in RenderPlan::new(document, Purpose::Display, frame)
                    .layers
                    .iter()
                    .map(|(id, _)| *id)
                {
                    let (split, display) = split(&history, layer, frame);
                    assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
                    let mut pieces = canvas(document);
                    let [w, h] = document.canvas;
                    for rect in [[0, 0, w, h / 3], [0, h / 3, w / 2, h], [w / 2, h / 3, w, h]] {
                        composite(&split, &[], rect, &mut pieces);
                    }
                    assert!(
                        pieces.data_as_u8_slice() == full.data_as_u8_slice(),
                        "{layer:?} frame {frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_stroke_on_a_moved_layer_changes_only_what_the_split_says_it_reaches() {
        for history in animated_histories() {
            let mut history = history;
            let first = history.document().layers[0].id;
            let frame = 3;
            let (mut split, mut shown) = split(&history, first, frame);
            assert!(split.moved.is_some());
            let new = stroke([30.0, 30.0], [70.0, 50.0], [20, 20, 220, 255], 77);
            let document = history.document();
            let changed = split
                .stamp(
                    &mut Stamp::default(),
                    &new,
                    false,
                    layer_wobble(document, first),
                    document.frames,
                    None,
                    &Default::default(),
                )
                .unwrap();
            let reach = split.shown(changed, document.canvas).unwrap();
            composite(&split, &[], reach, &mut shown);
            history
                .edit("Draw", |document| {
                    command::draw(document, first, new, false, None)
                })
                .unwrap();
            let full = render(history.document(), frame);
            let most = max_difference(&shown, &full);
            assert!(most <= 2, "differs by {most}");
        }
    }

    #[test]
    fn nearby_live_strokes_keep_both_blur_halos_in_partial_updates() {
        let mut doc = Document::new([120, 80]);
        doc.wobble = Wobble::classic(0.);
        let first = doc.layers[0].id;
        let mut history = History::new(doc, false);
        history
            .edit("Blur", |doc| {
                command::add_filter_layer(
                    doc,
                    None,
                    doc.layers.len(),
                    "Blur".into(),
                    ugu_core::filter::Effect::GaussianBlur { radius: 60 },
                )
                .1
            })
            .unwrap();
        let doc = history.document();
        let (split, mut pieces) = split(&history, first, 0);
        // Their filtered footprints overlap, but each update misses
        // the other stroke's unfiltered pixels.
        let strokes = [35., 59.].map(|x| {
            let mut line = stroke([x, 12.], [x, 64.], [0, 0, 0, 255], 4);
            line.width = 4.;
            let pen = Pen::new(&line, layer_wobble(doc, first), doc.frames);
            let mut live = LiveStroke::new([120, 80], pen, 0, line.color.0, false, None, None);
            let changed = live.update(&line.points).unwrap();
            (live, split.shown(changed, doc.canvas).unwrap())
        });
        let live = [&strokes[0].0, &strokes[1].0];
        let mut full = canvas(doc);
        composite(&split, &live, whole(doc), &mut full);
        for (_, rect) in &strokes {
            composite(&split, &live, *rect, &mut pieces);
        }
        assert_eq!(max_difference(&pieces, &full), 0);
    }

    #[test]
    fn a_live_stroke_on_a_moved_layer_is_shown_alike_in_any_pieces() {
        let history = animated(history());
        let document = history.document();
        let first = document.layers[0].id;
        let (split, _) = split(&history, first, 3);
        let line = stroke([10.0, 10.0], [100.0, 60.0], [0, 0, 0, 255], 5);
        let pen = crate::stroke::Pen::new(&line, layer_wobble(document, first), document.frames);
        let mut live = LiveStroke::new(
            [120, 80],
            pen,
            split.frame,
            [0, 0, 0, 255],
            false,
            None,
            None,
        );
        live.update(&line.points).unwrap();
        let mut whole_shown = canvas(document);
        composite(&split, &[&live], whole(document), &mut whole_shown);
        let mut pieces = canvas(document);
        for rect in [[0, 0, 61, 80], [61, 0, 120, 80]] {
            composite(&split, &[&live], rect, &mut pieces);
        }
        assert!(pieces.data_as_u8_slice() == whole_shown.data_as_u8_slice());
        let (_, without) = self::split(&history, first, 3);
        assert!(without.data_as_u8_slice() != whole_shown.data_as_u8_slice());
    }

    fn with_outlines(mut history: History) -> History {
        for layer in paint_layers(&history) {
            history
                .edit("Outline", |document| {
                    command::update_layer(document, layer, |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            paint.outline = Some(ugu_core::ops::Outline {
                                width: 7.0,
                                color: Rgba8([255, 0, 0, 200]),
                            });
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        }
        history
    }

    fn with_color(mut history: History) -> History {
        for layer in paint_layers(&history) {
            history
                .edit("Layer color", |doc| {
                    command::update_layer(doc, layer, |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            paint.layer_color = Some([[0, 0, 255], [255, 255, 255]]);
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        }
        history
    }

    #[test]
    fn layer_color_changes_display_and_export_but_preserves_original_ink() {
        let mut history = history();
        let original = full(history.document(), 0);
        let n = paint_layers(&history).len();
        history = with_color(history);
        let colored = full(history.document(), 0);
        assert!(colored.data_as_u8_slice() != original.data_as_u8_slice());
        let mut export = canvas(history.document());
        DocumentRenderer::new(8).render(history.document(), 0, Purpose::Export, &mut export);
        assert!(colored.data_as_u8_slice() == export.data_as_u8_slice());
        for _ in 0..n {
            assert!(history.undo().unwrap());
        }
        assert!(full(history.document(), 0).data_as_u8_slice() == original.data_as_u8_slice());
    }

    fn full(document: &Document, frame: i64) -> Pixmap {
        let mut pixmap = canvas(document);
        DocumentRenderer::new(0).render(document, frame, Purpose::Display, &mut pixmap);
        pixmap
    }

    #[test]
    fn an_outlined_layer_is_shown_and_edited_as_a_full_render_draws_it() {
        let makers: [fn() -> History; 4] = [
            || with_color(history()),
            || with_color(with_outlines(animated(history()))),
            || with_outlines(history()),
            || with_outlines(animated(history())),
        ];
        for make in makers {
            let layer = paint_layers(&make())[1];
            for budget in [None, Some(0)] {
                for frame in [0, 3] {
                    let mut history = make();
                    let mut renderer = DocumentRenderer::new(0);
                    if let Some(budget) = budget {
                        renderer.set_surface_budget(budget);
                    }
                    let mut display = canvas(history.document());
                    let mut split = renderer
                        .split(
                            history.document(),
                            layer,
                            frame,
                            Some(history.layer_revisions()),
                            &mut display,
                        )
                        .expect("nothing stops it");
                    assert!(split.has_outline());
                    assert!(
                        display.data_as_u8_slice()
                            == full(history.document(), frame).data_as_u8_slice(),
                        "budget {budget:?}, frame {frame}"
                    );
                    let line = stroke([20.0, 70.0], [100.0, 15.0], [10, 90, 200, 255], 77);
                    let wobble = layer_wobble(history.document(), layer);
                    let frames = history.document().frames;
                    let rect = split
                        .stamp(
                            &mut Stamp::default(),
                            &line,
                            false,
                            wobble,
                            frames,
                            None,
                            &Default::default(),
                        )
                        .expect("it reaches the canvas");
                    let changed = split.refresh_outline(&[], None, rect);
                    let size = history.document().canvas;
                    let shown = split.shown(changed, size).expect("it is shown");
                    composite(&split, &[], shown, &mut display);
                    history
                        .edit("Draw", |document| {
                            command::draw(document, layer, line.clone(), false, None)
                        })
                        .unwrap();
                    let most = max_difference(&display, &full(history.document(), frame));
                    assert!(
                        most <= 2,
                        "budget {budget:?}, frame {frame}: differs by {most}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_gradient_dragged_on_an_outlined_layer_is_outlined_as_once_stamped() {
        let history = with_outlines(history());
        let document = history.document();
        let layer = paint_layers(&history)[1];
        for fill in gradient_fills() {
            let (mut split, _) = split(&history, layer, 4);
            assert!(split.has_outline());
            let size = split.edited_size().expect("a paint layer");
            let preview = GradientPreview::new(&fill, None, size, 4);
            let all = [0, 0, size[0], size[1]];
            split.refresh_outline(&[], Some(&preview), all);
            let mut dragged = canvas(document);
            composite_gradient(&split, &preview, whole(document), &mut dragged);
            let rect = split.stamp_gradient(&preview).expect("it covers pixels");
            split.refresh_outline(&[], None, rect);
            let mut shown = canvas(document);
            composite(&split, &[], whole(document), &mut shown);
            assert!(dragged.data_as_u8_slice() == shown.data_as_u8_slice());
        }
    }

    #[test]
    fn strokes_stamped_together_lay_the_bytes_stamped_one_by_one() {
        let history = history();
        let document = history.document();
        let first = document.layers[0].id;
        let wobble = layer_wobble(document, first);
        let mut spray = stroke([20.0, 70.0], [100.0, 10.0], [10, 120, 40, 255], 9);
        spray.brush.engine = BrushEngine::Spray;
        // Patterns too, which the eraser ignores.
        let patterned = |mut stroke: Stroke, index: usize| {
            stroke.pattern = Some(ugu_core::pattern::PATTERNS[index].pattern);
            stroke
        };
        spray = patterned(spray, 12);
        let strokes = [
            (
                stroke([10.0, 20.0], [110.0, 60.0], [200, 30, 30, 255], 11),
                false,
            ),
            (
                patterned(
                    stroke([110.0, 20.0], [10.0, 60.0], [30, 30, 200, 255], 12),
                    2,
                ),
                false,
            ),
            (spray, false),
            (
                patterned(stroke([10.0, 40.0], [110.0, 40.0], [0, 0, 0, 255], 13), 9),
                true,
            ),
            (
                stroke([60.0, 5.0], [60.0, 75.0], [90, 90, 20, 255], 14),
                false,
            ),
        ];
        let listed: Vec<_> = strokes
            .iter()
            .map(|(stroke, erase)| (stroke, *erase, None))
            .collect();
        let (mut one_by_one, _) = split(&history, first, 2);
        let mut stamp = Stamp::default();
        let mut expected = None;
        for &(stroke, erase, clip) in &listed {
            let rect = one_by_one.stamp(
                &mut stamp,
                stroke,
                erase,
                wobble,
                document.frames,
                clip,
                &Default::default(),
            );
            expected = match (expected, rect) {
                (Some(a), Some(b)) => Some(union(a, b)),
                (a, b) => a.or(b),
            };
        }
        let mut shown = canvas(document);
        composite(&one_by_one, &[], whole(document), &mut shown);
        for threads in [1, 3, 8] {
            let (mut together, _) = split(&history, first, 2);
            let rect = together.stamp_strokes(
                &mut Stamp::default(),
                &mut Vec::new(),
                &listed,
                wobble,
                document.frames,
                threads,
                &Default::default(),
            );
            assert_eq!(rect, expected);
            let mut seen = canvas(document);
            composite(&together, &[], whole(document), &mut seen);
            assert!(
                seen.data_as_u8_slice() == shown.data_as_u8_slice(),
                "{threads}"
            );
        }
    }

    fn union(a: PixelRect, b: PixelRect) -> PixelRect {
        [
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]
    }

    #[test]
    fn alpha_lock_recolors_with_fill_and_gradient_on_both_render_paths() {
        let mut doc = Document::new([120, 80]);
        doc.background = Rgba8([0; 4]);
        let layer = LayerId(1);
        let mut history = History::new(doc, false);
        let mask = ugu_core::ops::MaskId(1);
        let area =
            Selection::of_shape(&Shape::Rectangle([0., 0.], [120., 80.]), [120, 80]).unwrap();
        history
            .edit("Base", |doc| {
                let mut changes = command::draw(
                    doc,
                    layer,
                    stroke([10., 40.], [110., 40.], [200, 30, 30, 150], 1),
                    false,
                    None,
                );
                changes.push(Change::InsertOp {
                    layer,
                    index: 1,
                    op: ugu_core::ops::Op::AlphaLock(true),
                });
                changes.push(Change::InsertMask(mask, area.mask().clone()));
                changes
            })
            .unwrap();
        let (mut split, before) = split(&history, layer, 0);
        let color = Rgba8([0, 0, 255, 255]);
        split
            .stamp_fill(area.mask(), None, false, color.0, true, None)
            .unwrap();
        history
            .edit("Fill", |doc| {
                command::fill(doc, layer, mask, color, false, None, true, None)
            })
            .unwrap();
        let mut previous = before;
        for gradient in [None, Some(gradient_fills().remove(0))] {
            if let Some(fill) = gradient {
                let preview = GradientPreview::new(&fill, None, [120, 80], 1);
                split.stamp_gradient(&preview).unwrap();
                history
                    .edit("Gradient", |doc| command::gradient(doc, layer, fill, None))
                    .unwrap();
            }
            let doc = history.document();
            let mut shown = canvas(doc);
            composite(&split, &[], whole(doc), &mut shown);
            let full = render(doc, 0);
            assert!(max_difference(&previous, &full) > 2);
            assert!(max_difference(&full, &shown) <= 2);
            let mut renderer = DocumentRenderer::new(2);
            renderer.set_surface_budget(0);
            let mut streamed = canvas(doc);
            renderer.render(doc, 0, Purpose::Export, &mut streamed);
            assert_eq!(max_difference(&full, &streamed), 0);
            assert!(
                previous
                    .data_as_u8_slice()
                    .iter()
                    .skip(3)
                    .step_by(4)
                    .eq(full.data_as_u8_slice().iter().skip(3).step_by(4))
            );
            previous = full;
        }
    }

    #[test]
    fn alpha_lock_antialiased_fill_fringe_matches_between_split_and_full_render() {
        for behind in [false, true] {
            let mut doc = Document::new([120, 80]);
            doc.background = Rgba8([0; 4]);
            doc.wobble = Wobble::classic(0.);
            let layer = LayerId(1);
            let mut history = History::new(doc, false);
            let mask = ugu_core::ops::MaskId(1);
            let area =
                Selection::of_shape(&Shape::Rectangle([40., 25.], [80., 55.]), [120, 80]).unwrap();
            let mut base = stroke([10., 40.], [110., 40.], [180, 180, 180, 150], 1);
            base.width = 24.;
            history
                .edit("Base", |doc| {
                    let mut changes = command::draw(doc, layer, base, false, None);
                    changes.push(Change::InsertOp {
                        layer,
                        index: 1,
                        op: ugu_core::ops::Op::AlphaLock(true),
                    });
                    changes.push(Change::InsertMask(mask, area.mask().clone()));
                    changes
                })
                .unwrap();
            let (mut split, before) = split(&history, layer, 0);
            let mut red = stroke([10., 40.], [110., 40.], [255, 0, 0, 255], 2);
            red.width = 30.;
            split
                .stamp(
                    &mut Stamp::default(),
                    &red,
                    false,
                    Wobble::classic(0.),
                    history.document().frames,
                    None,
                    &history.document().store.assets,
                )
                .unwrap();
            history
                .edit("Red", |doc| command::draw(doc, layer, red, false, None))
                .unwrap();
            let blue = Rgba8([0, 0, 255, 255]);
            split
                .stamp_fill(area.mask(), None, true, blue.0, behind, None)
                .unwrap();
            history
                .edit("Fill", |doc| {
                    command::fill(doc, layer, mask, blue, true, None, behind, None)
                })
                .unwrap();
            let doc = history.document();
            let mut shown = canvas(doc);
            composite(&split, &[], whole(doc), &mut shown);
            let full = render(doc, 0);
            let mut renderer = DocumentRenderer::new(2);
            renderer.set_surface_budget(0);
            let mut streamed = canvas(doc);
            renderer.render(doc, 0, Purpose::Export, &mut streamed);
            let fringe_pixel = full.sample(39, 40);
            assert!(
                fringe_pixel.a > 100 && fringe_pixel.b == fringe_pixel.a && fringe_pixel.r == 0,
                "behind={behind}: expected blue fringe, got {fringe_pixel:?}"
            );
            assert!(
                max_difference(&full, &shown) <= 2,
                "behind={behind}: split differs by {}",
                max_difference(&full, &shown)
            );
            assert_eq!(max_difference(&full, &streamed), 0);
            assert!(
                before.data_as_u8_slice().iter().skip(3).step_by(4).eq(full
                    .data_as_u8_slice()
                    .iter()
                    .skip(3)
                    .step_by(4))
            );
        }
    }

    #[test]
    fn alpha_lock_keeps_live_and_stamped_edges_through_a_merge() {
        let mut doc = Document::new([120, 80]);
        doc.background = Rgba8([0; 4]);
        doc.wobble = Wobble::classic(0.);
        let mut history = History::new(doc, false);
        let layer = LayerId(2);
        history
            .edit("Layer", |doc| {
                command::add_paint_layer(doc, None, 1, "Ink".into()).1
            })
            .unwrap();
        let base = stroke([10., 40.], [110., 40.], [200, 30, 30, 150], 1);
        history
            .edit("Base", |doc| command::draw(doc, layer, base, false, None))
            .unwrap();
        history
            .edit("Lock", |_| {
                vec![Change::InsertOp {
                    layer,
                    index: 1,
                    op: ugu_core::ops::Op::AlphaLock(true),
                }]
            })
            .unwrap();
        let (mut split, before) = split(&history, layer, 0);
        let doc = history.document();
        let mut ink = stroke([10., 40.], [110., 40.], [0, 240, 40, 255], 2);
        ink.width = 30.;
        let pen = Pen::new(&ink, doc.wobble, doc.frames);
        let mut live = LiveStroke::new([120, 80], pen, 0, ink.color.0, false, None, None);
        live.update(&ink.points).unwrap();
        let mut preview = canvas(doc);
        composite(&split, &[&live], whole(doc), &mut preview);
        split
            .stamp(
                &mut Stamp::default(),
                &ink,
                false,
                doc.wobble,
                doc.frames,
                None,
                &doc.store.assets,
            )
            .unwrap();
        let mut committed = canvas(doc);
        composite(&split, &[], whole(doc), &mut committed);
        history
            .edit("Recolor", |doc| command::draw(doc, layer, ink, false, None))
            .unwrap();
        let full = render(history.document(), 0);
        history
            .edit("Merge", |doc| command::merge_down(doc, layer).unwrap())
            .unwrap();
        let merged = render(history.document(), 0);
        assert!(max_difference(&before, &full) > 20);
        for image in [&preview, &committed, &full, &merged] {
            assert!(
                before.data_as_u8_slice().iter().skip(3).step_by(4).eq(image
                    .data_as_u8_slice()
                    .iter()
                    .skip(3)
                    .step_by(4))
            );
            let diff = max_difference(&full, image);
            assert!(diff <= 2, "differs by {diff}");
        }
    }

    #[test]
    fn crossing_live_strokes_are_shown_as_they_are_committed_one_after_another() {
        let mut history = history();
        let first = history.document().layers[0].id;
        let (split, _) = split(&history, first, 0);
        // Translucent, so a crossing shows whether they are laid one by one.
        let strokes = [
            stroke([10.0, 20.0], [110.0, 60.0], [200, 30, 30, 255], 11),
            stroke([110.0, 20.0], [10.0, 60.0], [30, 30, 200, 255], 12),
        ];
        let document = history.document();
        let lives: Vec<LiveStroke> = strokes
            .iter()
            .map(|line| {
                let pen =
                    crate::stroke::Pen::new(line, layer_wobble(document, first), document.frames);
                let mut live = LiveStroke::new([120, 80], pen, 0, line.color.0, false, None, None);
                live.update(&line.points).unwrap();
                live
            })
            .collect();
        let mut shown = canvas(document);
        composite(
            &split,
            &lives.iter().collect::<Vec<_>>(),
            whole(document),
            &mut shown,
        );
        let mut first_only = canvas(document);
        composite(&split, &[&lives[0]], whole(document), &mut first_only);
        for line in strokes {
            history
                .edit("Draw", |document| {
                    command::draw(document, first, line, false, None)
                })
                .unwrap();
        }
        let full = render(history.document(), 0);
        let most = max_difference(&shown, &full);
        assert!(most <= 2, "differs by {most}");
        assert!(max_difference(&first_only, &full) > 2, "both strokes show");
    }

    #[test]
    fn cels_and_still_layers_are_drawn_once_over_a_loop() {
        let mut history = animated(history());
        let mut settings = history.document().settings();
        settings.wobble = Wobble::classic(0.0);
        history
            .edit("Still", |_| vec![Change::SetSettings(settings)])
            .unwrap();
        for id in paint_layers(&history) {
            history
                .edit("Still", |document| {
                    command::update_layer(document, id, |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            paint.wobble = None;
                        }
                    })
                    .unwrap()
                })
                .unwrap();
        }
        let document = history.document();
        let mut renderer = DocumentRenderer::new(2);
        let mut drawn = Vec::new();
        for round in 0..2 {
            for frame in 0..document.frames {
                let frame = i64::from(frame);
                let plan = RenderPlan::new(document, Purpose::Display, frame);
                let mut pixmap = canvas(document);
                renderer.render_plan(
                    document,
                    &plan,
                    frame,
                    Some(history.layer_revisions()),
                    &mut pixmap,
                );
                if round == 1 {
                    drawn.push(renderer.layers_drawn());
                }
            }
        }
        assert!(drawn.iter().all(|count| *count == 0), "{drawn:?}");
    }

    #[test]
    #[should_panic(expected = "another frame")]
    fn a_plan_with_keys_is_drawn_only_on_its_frame() {
        let history = animated(history());
        let document = history.document();
        let plan = RenderPlan::new(document, Purpose::Display, 1);
        DocumentRenderer::new(0).render_plan(document, &plan, 2, None, &mut canvas(document));
    }

    #[test]
    fn an_aliased_line_a_pixel_wide_has_a_pixel_in_every_column() {
        // Wobble draws a line up to 2.5% thinner and pressure can thin it
        // more. An aliased line under a pixel wide missed whole columns, a
        // hole the paint bucket leaked through, so it is drawn a pixel wide.
        let mut history = History::new(
            Document {
                wobble: Wobble::classic(1.6),
                ..Document::new([120, 80])
            },
            false,
        );
        // Slope over the line's length, and pressure with size dynamics.
        let lines = [
            (0.6f32, 1.0f32),
            (1.3, 1.0),
            (2.9, 1.0),
            (4.6, 1.0),
            (7.1, 1.0),
            (2.0, 0.4),
        ];
        for (index, (slope, pressure)) in lines.into_iter().enumerate() {
            let y = 8.3 + index as f32 * 12.0;
            let stroke = Stroke {
                pattern: None,
                points: Arc::from(
                    (0..=40)
                        .map(|step| {
                            let t = step as f32 / 40.0;
                            Point {
                                x: 4.2 + 112.0 * t,
                                y: y + slope * t,
                                pressure,
                            }
                        })
                        .collect::<Vec<_>>(),
                ),
                color: Rgba8([0, 0, 0, 255]),
                width: 1.0,
                brush: Brush {
                    engine: BrushEngine::Line,
                    opacity: 1.0,
                    hardness: 1.0,
                    antialias: false,
                    size_dynamics: 1.0,
                    wobble_scale: 1.0,
                    ..Brush::default()
                },
                seed: index as u64,
            };
            history
                .edit("Draw", |document| {
                    command::draw(document, LayerId(1), stroke, false, None)
                })
                .unwrap();
        }
        for frame in 0..history.document().frames {
            let pixmap = render(history.document(), i64::from(frame));
            let pixels = pixmap.data_as_u8_slice();
            for (index, (slope, _)) in lines.into_iter().enumerate() {
                let top = 8 + index * 12;
                let rows = top - 5..top + slope.ceil() as usize + 6;
                let mut before: Option<Vec<usize>> = None;
                for x in 8..112 {
                    let inked: Vec<usize> = rows
                        .clone()
                        .filter(|&y| pixels[(y * 120 + x) * 4] < 128)
                        .collect();
                    assert!(
                        !inked.is_empty(),
                        "frame {frame}, line {index}: no pixel in column {x}"
                    );
                    if let Some(before) = &before {
                        assert!(
                            inked
                                .iter()
                                .any(|y| before.iter().any(|b| y.abs_diff(*b) <= 1)),
                            "frame {frame}, line {index}: column {x} {inked:?} misses {before:?}"
                        );
                    }
                    before = Some(inked);
                }
            }
        }
    }

    /// `history` with, on each paint layer, a fill (behind on every other
    /// layer) and strokes of each kind of brush, each through a pattern;
    /// the first layer's strokes also cut to the selection mask.
    fn with_patterns(mut history: History) -> History {
        use ugu_core::pattern::PATTERNS;
        let find = |id| ugu_core::brush::find(id).unwrap().brush;
        let canvas = history.document().canvas;
        let [w, h] = canvas.map(|edge| edge as f32);
        let disc = Selection::of_shape(
            &Shape::Ellipse(
                [f64::from(w) * 0.2, f64::from(h) * 0.15],
                [f64::from(w) * 0.8, f64::from(h) * 0.85],
            ),
            canvas,
        )
        .unwrap();
        let aliased = Brush {
            antialias: false,
            ..stroke([0.0; 2], [1.0; 2], [0; 4], 0).brush
        };
        let brushes = [
            stroke([0.0; 2], [1.0; 2], [0; 4], 0).brush,
            aliased,
            find("pixel-pencil"),
            find("rough-spray"),
            find("soft-airbrush"),
        ];
        for (index, layer) in paint_layers(&history).into_iter().enumerate() {
            let pattern = |n: usize| Some(PATTERNS[(index * 5 + n) % PATTERNS.len()].pattern);
            let coverage = ugu_core::ops::MaskId(60 + index as u32);
            history
                .edit("Fill", |document| {
                    let mut changes = vec![Change::InsertMask(coverage, disc.mask().clone())];
                    changes.extend(command::fill(
                        document,
                        layer,
                        coverage,
                        Rgba8([20, 160, 90, 200]),
                        true,
                        None,
                        index % 2 == 1,
                        pattern(0),
                    ));
                    changes
                })
                .unwrap();
            for (n, brush) in brushes.into_iter().enumerate() {
                let y = 8.0 + 13.0 * n as f32;
                let mut line = stroke(
                    [4.0, y],
                    [w - 4.0, h - y],
                    [180, 40, 120, 220],
                    900 + n as u64,
                );
                line.brush = brush;
                line.pattern = pattern(n + 1);
                let clip = (index == 0).then_some(ugu_core::ops::MaskId(0));
                history
                    .edit("Draw", |document| {
                        command::draw(document, layer, line, false, clip)
                    })
                    .unwrap();
            }
        }
        history
    }

    #[test]
    fn patterned_strokes_and_fills_draw_alike_on_every_path_and_thread_count() {
        for (history, plain) in histories()
            .into_iter()
            .chain(animated_histories())
            .map(with_patterns)
            .zip(histories().into_iter().chain(animated_histories()))
        {
            let document = history.document();
            for frame in [0, 3] {
                let full = render(document, frame);
                assert!(
                    full.data_as_u8_slice() != render(plain.document(), frame).data_as_u8_slice(),
                    "the patterns change the frame"
                );
                let mut threaded = canvas(document);
                DocumentRenderer::new(8).render(document, frame, Purpose::Display, &mut threaded);
                assert!(threaded.data_as_u8_slice() == full.data_as_u8_slice());
                let mut streamed = canvas(document);
                let mut renderer = DocumentRenderer::new(4);
                renderer.set_surface_budget(0);
                renderer.render(document, frame, Purpose::Display, &mut streamed);
                assert!(
                    streamed.data_as_u8_slice() == full.data_as_u8_slice(),
                    "frame {frame} streamed: differs by {}",
                    max_difference(&streamed, &full)
                );
                let mut exported = canvas(document);
                DocumentRenderer::new(2).render(document, frame, Purpose::Export, &mut exported);
                assert!(exported.data_as_u8_slice() == full.data_as_u8_slice());
                for layer in paint_layers(&history) {
                    let (split, display) = split(&history, layer, frame);
                    assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
                    let mut pieces = canvas(document);
                    let [w, h] = document.canvas;
                    for rect in [[0, 0, w, h / 3], [0, h / 3, w / 2, h], [w / 2, h / 3, w, h]] {
                        composite(&split, &[], rect, &mut pieces);
                    }
                    assert!(
                        pieces.data_as_u8_slice() == full.data_as_u8_slice(),
                        "{layer:?} frame {frame}: differs by {}",
                        max_difference(&pieces, &full)
                    );
                }
            }
        }
    }

    #[test]
    fn a_pattern_paints_only_its_pixels_of_the_layer_grid() {
        use ugu_core::pattern::PATTERNS;
        let find = |id| ugu_core::brush::find(id).unwrap().brush;
        let weave = PATTERNS[14].pattern;
        let disc =
            Selection::of_shape(&Shape::Ellipse([10.0, 8.0], [110.0, 72.0]), [120, 80]).unwrap();
        let coverage = ugu_core::ops::MaskId(70);
        for brush in [
            None,
            Some(find("ink-pen")),
            Some(find("pixel-pencil")),
            Some(find("rough-spray")),
        ] {
            for behind in [false, true] {
                let mut history = history();
                let layer = LayerId(1);
                let before = render(history.document(), 0);
                let drawn_before = {
                    let mut renderer = DocumentRenderer::new(0);
                    renderer.render(
                        history.document(),
                        0,
                        Purpose::Display,
                        &mut canvas(history.document()),
                    );
                    renderer.surface(layer).unwrap().to_pixmap()
                };
                history
                    .edit("Paint", |document| match brush {
                        None => {
                            let mut changes =
                                vec![Change::InsertMask(coverage, disc.mask().clone())];
                            changes.extend(command::fill(
                                document,
                                layer,
                                coverage,
                                Rgba8([20, 160, 90, 255]),
                                true,
                                None,
                                behind,
                                Some(weave),
                            ));
                            changes
                        }
                        Some(brush) => {
                            let mut line =
                                stroke([0.0, 40.0], [120.0, 35.0], [20, 160, 90, 255], 77);
                            line.brush = brush;
                            line.width = 30.0;
                            line.pattern = Some(weave);
                            command::draw(document, layer, line, false, None)
                        }
                    })
                    .unwrap();
                let mut renderer = DocumentRenderer::new(0);
                let after = {
                    let mut pixmap = canvas(history.document());
                    renderer.render(history.document(), 0, Purpose::Display, &mut pixmap);
                    pixmap
                };
                assert!(after.data_as_u8_slice() != before.data_as_u8_slice());
                let drawn = renderer.surface(layer).unwrap().to_pixmap();
                let width = usize::from(drawn.width());
                let [old, new] = [&drawn_before, &drawn].map(Pixmap::data_as_u8_slice);
                for (index, (old, new)) in old.chunks(4).zip(new.chunks(4)).enumerate() {
                    let (x, y) = ((index % width) as i32, (index / width) as i32);
                    if !weave.paints(x, y) {
                        assert_eq!(old, new, "{brush:?} behind {behind}: {x}, {y} changed");
                    }
                }
            }
        }
    }

    #[test]
    fn patterned_strokes_and_fills_stamped_and_shown_live_are_as_without_a_pattern_where_it_paints()
    {
        use ugu_core::pattern::PATTERNS;
        let find = |id| ugu_core::brush::find(id).unwrap().brush;
        let aliased = Brush {
            antialias: false,
            ..stroke([0.0; 2], [1.0; 2], [0; 4], 0).brush
        };
        let brushes = [
            stroke([0.0; 2], [1.0; 2], [0; 4], 0).brush,
            aliased,
            find("pixel-pencil"),
            find("rough-spray"),
            find("soft-airbrush"),
        ];
        let disc =
            Selection::of_shape(&Shape::Ellipse([15.0, 10.0], [105.0, 70.0]), [120, 80]).unwrap();
        let coverage = ugu_core::ops::MaskId(70);
        let selection = ugu_core::ops::MaskId(0);
        for (n, brush) in brushes.into_iter().enumerate() {
            let tile = PATTERNS[(n * 3 + 1) % PATTERNS.len()].pattern;
            for layer in paint_layers(&history()) {
                for clip in [None, Some(selection)] {
                    // How far the live stroke is from the stamped one, and
                    // the stamped stroke and fill from a full render.
                    let errors = |pattern: Option<ugu_core::pattern::Pattern>| {
                        let mut history = history();
                        let (mut split, before) = split(&history, layer, 0);
                        let document = history.document();
                        let mut new = stroke(
                            [0.0, 40.0],
                            [120.0, 35.0],
                            [90, 20, 150, 220],
                            600 + n as u64,
                        );
                        new.brush = brush;
                        new.width = 16.0;
                        new.pattern = pattern;
                        let wobble = layer_wobble(document, layer);
                        let clip_mask = clip.and_then(|id| document.store.masks.get(&id));
                        let pen = crate::stroke::Pen::new(&new, wobble, document.frames);
                        let mut live =
                            LiveStroke::new([120, 80], pen, 0, new.color.0, false, None, None)
                                .with_clip(clip_mask.cloned())
                                .with_pattern(pattern);
                        live.update(&new.points);
                        let mut shown_live = canvas(document);
                        composite(&split, &[&live], whole(document), &mut shown_live);
                        if let Some(tile) = pattern {
                            let width = usize::from(before.width());
                            let pixels = shown_live.data_as_u8_slice().chunks(4);
                            for (index, (shown, was)) in
                                pixels.zip(before.data_as_u8_slice().chunks(4)).enumerate()
                            {
                                let (x, y) = ((index % width) as i32, (index / width) as i32);
                                if !tile.paints(x, y) {
                                    assert_eq!(
                                        shown, was,
                                        "{layer:?} {:?}: live {x}, {y}",
                                        brush.engine
                                    );
                                }
                            }
                        }
                        split.stamp(
                            &mut Stamp::default(),
                            &new,
                            false,
                            wobble,
                            document.frames,
                            clip_mask,
                            &document.store.assets,
                        );
                        let mut shown_stamped = canvas(document);
                        composite(&split, &[], whole(document), &mut shown_stamped);
                        let live_error = max_difference(&shown_live, &shown_stamped);
                        let layer_error = |history: &History, split: &Split| {
                            let mut renderer = DocumentRenderer::new(0);
                            let mut full = canvas(history.document());
                            let plan = RenderPlan::new(history.document(), Purpose::Display, 0);
                            renderer.render_plan(history.document(), &plan, 0, None, &mut full);
                            let Held::Tiles(stamped) = &split.sources[split.edited.unwrap()] else {
                                unreachable!("a paint layer's pixels are tiles");
                            };
                            let drawn = renderer.surface(layer).unwrap().to_pixmap();
                            max_difference(&stamped.to_pixmap(), &drawn)
                        };
                        history
                            .edit("Draw", |document| {
                                command::draw(document, layer, new, false, clip)
                            })
                            .unwrap();
                        let stroke_error = layer_error(&history, &split);

                        let color = [30, 140, 90, 200];
                        let behind = n % 2 == 1;
                        let document = history.document();
                        let clip_mask = clip.and_then(|id| document.store.masks.get(&id));
                        split.stamp_fill(disc.mask(), clip_mask, true, color, behind, pattern);
                        history
                            .edit("Fill", |document| {
                                let mut changes =
                                    vec![Change::InsertMask(coverage, disc.mask().clone())];
                                changes.extend(command::fill(
                                    document,
                                    layer,
                                    coverage,
                                    Rgba8(color),
                                    true,
                                    clip,
                                    behind,
                                    pattern,
                                ));
                                changes
                            })
                            .unwrap();
                        [live_error, stroke_error, layer_error(&history, &split)]
                    };
                    let [live, stroke, fill] = errors(Some(tile));
                    let [plain_live, ..] = errors(None);
                    let name = format!("{layer:?} {:?} clip {clip:?}", brush.engine);
                    assert!(
                        live <= plain_live,
                        "{name}: live {live}, without {plain_live}"
                    );
                    assert!(stroke <= 1, "{name}: stamped stroke differs by {stroke}");
                    assert!(fill <= 1, "{name}: stamped fill differs by {fill}");
                }
            }
        }
    }
}
