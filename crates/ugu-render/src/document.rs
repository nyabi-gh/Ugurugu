// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Draws one frame of a document with Vello CPU.
//!
//! Each paint layer and isolated section is a Vello layer: its operations
//! draw on a transparent surface in order, so an eraser removes only what is
//! below it in the same surface, and the surface is then drawn over what is
//! beneath with its opacity. This is the meaning `ugu_core::semantics` pins.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ugu_core::document::{Document, Layer, LayerId, LayerKind, LayerMask};
use ugu_core::history::LayerRevisions;
use ugu_core::motion::frame_in_cycle;
use ugu_core::ops::{self, AssetId, MaskId, Op, PaintLayer, Sampling, Wobble};
use ugu_core::pattern::Pattern;
use ugu_core::store::{BrushEngine, Mask, Stroke};
use vello_cpu::kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};
use vello_cpu::peniko::{BlendMode, Compose, ImageQuality, ImageSampler, Mix};
use vello_cpu::{Image, ImageSource, Pixmap, RasterizerSettings, RenderContext, Resources};

use crate::composite::{self, Source};
use crate::dab::{self, Dab};
use crate::mask::Runs;
use crate::outline;
use crate::patterned;
use crate::pixel;
use crate::plan::RenderPlan;
use crate::raster::document_level;
use crate::stroke::{self, Pen, Resampler};
use crate::tile::TiledSurface;

/// Which layers a frame shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Everything visible, reference layers included.
    Display,
    /// Visible layers except reference layers.
    Export,
    /// What a tool that reads the frame sees (`RenderPlan::reference`),
    /// over transparency instead of the background.
    Reference,
}

pub struct DocumentRenderer {
    /// Draws one layer at a time with every thread.
    main: Raster,
    /// One single-threaded rasterizer per thread, to draw several layers at
    /// once.
    singles: Vec<Raster>,
    level: vello_cpu::Level,
    /// What `main` was made with; 0 draws on the calling thread.
    main_threads: u16,
    threads: usize,
    /// The paint layers' own surfaces of the last render, kept for reuse.
    cache: HashMap<LayerId, Cached>,
    /// Non-destructive layer mask surfaces of the last render, kept for reuse.
    mask_cache: HashMap<LayerId, Cached>,
    /// Layers the last render drew.
    drawn: usize,
    stop: Option<Arc<AtomicBool>>,
    /// Bytes the layers' own surfaces may take; beyond it, frames are put
    /// together one layer at a time.
    surface_budget: usize,
    tile_edge: u32,
    /// Stroke sample spacing in sixteenths of the full detail; see
    /// `set_detail`.
    detail: u32,
    timings: Timings,
    masks: DrawCache,
    outline_scratch: outline::Scratch,
}

/// Full detail for `DocumentRenderer::set_detail`.
pub const FULL_DETAIL: u32 = 16;

/// A layer's own pixels and what they were drawn from.
struct Cached {
    /// `None` when drawn without revisions, so never reused.
    revision: Option<u64>,
    /// The frame within the cycle, or `None` for a layer that does not move.
    frame: Option<u32>,
    detail: u32,
    surface: Arc<TiledSurface>,
    /// `surface` over this outline, when the layer has one.
    outlined: Option<(outline::Look, Arc<TiledSurface>)>,
}

impl Cached {
    /// What the layer shows.
    fn shown(&self) -> &Arc<TiledSurface> {
        self.outlined
            .as_ref()
            .map_or(&self.surface, |(_, outlined)| outlined)
    }
}

/// A layer to draw, and the surface to draw it on.
struct Work<'a> {
    id: LayerId,
    paint: &'a PaintLayer,
    revision: Option<u64>,
    /// `None` when the layer does not move.
    frame: Option<u32>,
    surface: TiledSurface,
    /// Whether it was drawn before a stop.
    drawn: bool,
}

/// Where the last render spent its time. With layers drawn at once, the
/// layer stages add up the time of every thread.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    pub outlines: std::time::Duration,
    /// Handing paths to Vello, up to and including its flush.
    pub encode: std::time::Duration,
    pub rasterize: std::time::Duration,
    /// Putting the layer surfaces together.
    pub composite: std::time::Duration,
    /// Drawing the lines around layers that have one.
    pub layer_outlines: std::time::Duration,
}

impl std::ops::AddAssign for Timings {
    fn add_assign(&mut self, other: Self) {
        self.outlines += other.outlines;
        self.encode += other.encode;
        self.rasterize += other.rasterize;
        self.composite += other.composite;
        self.layer_outlines += other.layer_outlines;
    }
}

/// What every layer of one frame is drawn with.
#[derive(Clone, Copy)]
struct Frame<'a> {
    document: &'a Document,
    frame: Option<u32>,
    shrink: u32,
    detail: u32,
    masks: &'a DrawCache,
}

/// A Vello context and the threads that make stroke outlines for it.
struct Raster {
    context: RenderContext,
    resources: Resources,
    threads: usize,
    /// The outlines of the last layer drawn, one per stroke, refilled for
    /// the next so that their memory is not given back and taken again.
    paths: Vec<BezPath>,
    /// Likewise the dabs of airbrush and spray strokes, one list per stroke.
    dabs: Vec<Vec<Dab>>,
    /// One for each thread.
    painters: Vec<dab::Painter>,
    /// Dab strokes' dabs in target pixels.
    placed: Vec<Vec<Dab>>,
    /// The buffers dab strokes are painted into, the first `used` of them
    /// handed to Vello for the run being drawn; the rest are kept for later
    /// runs.
    buffers: Vec<Arc<Pixmap>>,
    used: usize,
    /// Dab strokes painted ahead of drawing, by their place among the
    /// layer's strokes; `None` when one paints nothing on the target.
    ready: std::collections::VecDeque<(usize, Option<Painted>)>,
    /// Bytes of `buffers` the run holds, and how many it may hold before
    /// the run is drawn and the next goes on over it.
    held: usize,
    dab_budget: usize,
}

/// Bytes of dab stroke buffers a run may hold; Vello keeps them all until
/// it draws the run.
const DAB_BUDGET: usize = 256 * 1024 * 1024;

/// A dab stroke painted into a buffer whose top left is at `origin` on the
/// target.
struct Painted {
    origin: [u16; 2],
    buffer: Arc<Pixmap>,
}

/// Bytes the layers' own surfaces may take until `set_surface_budget`; the
/// app sets it from the memory of the PC.
pub const SURFACE_BUDGET: usize = 512 * 1024 * 1024;

/// The size a canvas of `size` is drawn at with `shrink`.
pub fn scaled_size(size: [u32; 2], shrink: u32) -> [u32; 2] {
    size.map(|edge| edge.div_ceil(shrink))
}

/// Pixels along a side of a layer surface tile.
pub const TILE_EDGE: u32 = 128;

/// One thing to draw, in document order.
enum Step<'a> {
    /// Starts a surface: a layer or an isolated section.
    Push(f32),
    Alpha(bool),
    Pop,
    Draw {
        stroke: &'a Stroke,
        pen: Pen,
        erase: bool,
        /// The image the stroke's tip is, if it is one.
        tip: Option<&'a ugu_core::store::Asset>,
        /// The selection the stroke was drawn in.
        clip: Option<Arc<Ready>>,
    },
    /// Puts `color` in place of what is in the area, and when the fill is
    /// antialiased, behind what is in the fringe (2.2.13 `applyFillStroke`);
    /// with `behind`, the area goes behind too.
    Fill {
        color: [u8; 4],
        ready: Arc<Ready>,
        behind: bool,
        /// Only the pixels it paints change.
        pattern: Option<Pattern>,
    },
    /// Removes what is in the area.
    Clear {
        ready: Arc<Ready>,
    },
    /// Lays a gradient over the canvas of `size` within `clip`.
    Gradient {
        fill: &'a ugu_core::gradient::GradientFill,
        size: [u32; 2],
        clip: Option<Arc<Ready>>,
    },
    /// Draws `image` placed by `transform`, in document pixels.
    Image {
        image: Arc<Pixmap>,
        wobble: Option<Wobble>,
        transform: Affine,
        quality: ImageQuality,
    },
    /// Cuts what is drawn so far within the mask, clears it unless
    /// `keep_source`, and draws it moved by `transform` on top. It needs the
    /// pixels drawn so far, so drawing stops and starts again here.
    Move {
        ready: Arc<Ready>,
        transform: Affine,
        quality: ImageQuality,
        keep_source: bool,
    },
    /// Projective free transform of what is drawn so far within `mask`.
    FreeMove {
        mask: &'a ugu_core::store::Mask,
        corners: [[f64; 2]; 4],
        sampling: ops::Sampling,
        keep_source: bool,
    },
    /// Blends, blurs or smears pixels drawn so far along a wobbled stroke.
    Blend {
        stroke: &'a Stroke,
        pen: Pen,
        clip: Option<&'a ugu_core::store::Mask>,
        mode: ops::BlendBrushMode,
        alpha_locked: bool,
        strength: f32,
        stretch: f32,
    },
    /// An isolated section that moves a selection, drawn on its own and
    /// then put over what is there at `opacity`.
    Section {
        steps: Vec<Step<'a>>,
        opacity: f32,
    },
    /// Fills the initial canvas opaque white (for `reveal_all` layer masks).
    FillWhite([u32; 2]),
    /// Carries what is drawn so far to the next canvas, where the steps after
    /// it draw. Drawing stops and starts again at a resample.
    Canvas(Reframe),
}

/// A crop or resample.
#[derive(Clone, Copy, Debug)]
struct Reframe {
    /// The canvas before and after.
    from: [u32; 2],
    to: [u32; 2],
    /// From the canvas before to the canvas after, in document pixels.
    map: Affine,
    quality: ImageQuality,
    /// Requires a separate input canvas, even for an integer crop after a pixel read.
    separate: bool,
}

impl Reframe {
    fn of(op: &Op, from: [u32; 2]) -> Option<Self> {
        let (map, quality, separate, to) = match *op {
            Op::Crop { offset, size } => (
                Affine::translate((f64::from(offset[0]), f64::from(offset[1]))),
                // Integer crops become fractional in a reduced preview.
                ImageQuality::Medium,
                false,
                size,
            ),
            Op::Resample { size, sampling } => (
                Affine::scale_non_uniform(
                    f64::from(size[0]) / f64::from(from[0]),
                    f64::from(size[1]) / f64::from(from[1]),
                ),
                match sampling {
                    Sampling::Nearest => ImageQuality::Low,
                    Sampling::Smooth => ImageQuality::Medium,
                },
                true,
                size,
            ),
            Op::OrientCanvas(orientation) => {
                let map = affine(orientation.affine(from));
                (map, ImageQuality::Low, true, orientation.new_size(from))
            }
            _ => return None,
        };
        Some(Self {
            from,
            to,
            map,
            quality,
            separate,
        })
    }

    /// Where what lies in `bounds` on the canvas before is on the canvas
    /// after; `None` when it is outside the canvas before.
    fn carry(&self, [left, top, right, bottom]: [f64; 4]) -> Option<[f64; 4]> {
        let [width, height] = self.from.map(f64::from);
        let mut kept = [
            left.max(0.0),
            top.max(0.0),
            right.min(width),
            bottom.min(height),
        ];
        if kept[0] >= kept[2] || kept[1] >= kept[3] {
            return None;
        }
        if self.separate {
            // Smooth sampling spreads a pixel into its neighbours.
            kept = [kept[0] - 1.0, kept[1] - 1.0, kept[2] + 1.0, kept[3] + 1.0];
        }
        Some(moved_bounds(kept, self.map))
    }
}

/// How the crops before a resample, or before the end, are drawn: without
/// stopping, each part moved by the crops after it onto the last canvas.
struct Crops {
    /// From the canvas of each part, before each crop and after the last,
    /// to the last canvas.
    shifts: Vec<Affine>,
    /// The canvas before each crop on the last canvas, where it cuts away
    /// some of the last canvas; outside it nothing drawn before is kept.
    clips: Vec<Option<BezPath>>,
}

/// The crops of each canvas `steps` resample to, the first canvas first.
fn crops(steps: &[Step<'_>]) -> Vec<Crops> {
    let mut canvases = vec![Vec::new()];
    for step in steps {
        match step {
            Step::Canvas(reframe) if reframe.separate => canvases.push(Vec::new()),
            Step::Canvas(reframe) => canvases.last_mut().expect("one at least").push(*reframe),
            _ => {}
        }
    }
    canvases
        .into_iter()
        .map(|reframes| {
            let mut shifts = vec![Affine::IDENTITY; reframes.len() + 1];
            let mut clips = vec![None; reframes.len()];
            let Some(last) = reframes.last() else {
                return Crops { shifts, clips };
            };
            let size = last.to.map(f64::from);
            let mut moved = Vec2::ZERO;
            for (index, reframe) in reframes.iter().enumerate().rev() {
                moved += reframe.map.translation();
                shifts[index] = Affine::translate(moved);
                let from = reframe.from.map(f64::from);
                let kept = Rect::new(moved.x, moved.y, moved.x + from[0], moved.y + from[1]);
                let covers =
                    kept.x0 <= 0.0 && kept.y0 <= 0.0 && kept.x1 >= size[0] && kept.y1 >= size[1];
                clips[index] = (!covers).then(|| kept.to_path(0.1));
            }
            Crops { shifts, clips }
        })
        .collect()
}

/// Bounds in `out` carried over `reframe`.
fn carry_all(out: &mut Vec<[f64; 4]>, reframe: &Reframe) {
    *out = std::mem::take(out)
        .into_iter()
        .filter_map(|bounds| reframe.carry(bounds))
        .collect();
}

impl DocumentRenderer {
    /// `threads` 0 draws on the calling thread; the result is the same.
    pub fn new(threads: u16) -> Self {
        Self::with_level(threads, document_level())
    }

    /// Uses the SIMD instructions of `level` instead of the document level.
    pub fn with_level(threads: u16, level: vello_cpu::Level) -> Self {
        Self {
            main: Raster::new(level, threads),
            singles: Vec::new(),
            level,
            main_threads: threads,
            threads: usize::from(threads.max(1)),
            cache: HashMap::new(),
            mask_cache: HashMap::new(),
            drawn: 0,
            stop: None,
            surface_budget: SURFACE_BUDGET,
            tile_edge: TILE_EDGE,
            detail: FULL_DETAIL,
            timings: Timings::default(),
            outline_scratch: outline::Scratch::default(),
            masks: DrawCache {
                spare_count: usize::from(threads.max(1)),
                ..DrawCache::default()
            },
        }
    }

    /// Spaces stroke samples `sixteenths`/16 times as far apart as at full
    /// detail ([`FULL_DETAIL`]). The strokes keep their motion, which follows
    /// the distance along them, and are outlined from fewer samples: for
    /// playback frames shown smaller than the canvas, where the samples would
    /// otherwise be closer together on screen than when editing at 100%.
    /// Editing and export keep full detail.
    pub fn set_detail(&mut self, sixteenths: u32) {
        self.detail = sixteenths.max(FULL_DETAIL);
    }

    /// Lets go of Vello's working memory, which keeps the size of the
    /// largest layer drawn; the next render allocates it again.
    pub fn release_scratch(&mut self) {
        self.main = Raster::new(self.level, self.main_threads);
        self.singles.clear();
        self.masks
            .spare
            .get_mut()
            .expect("no panic while holding it")
            .clear();
        self.masks
            .gradients
            .get_mut()
            .expect("no panic while holding it")
            .clear();
    }

    pub fn timings(&self) -> Timings {
        self.timings
    }

    /// Lets the layers' own surfaces take `bytes` instead of
    /// `SURFACE_BUDGET`.
    pub fn set_surface_budget(&mut self, bytes: usize) {
        self.surface_budget = bytes;
    }

    /// Whether the layer surfaces of `plan` drawn at 1/`shrink` would take
    /// more than the budget.
    pub fn over_budget(&self, document: &Document, plan: &RenderPlan, shrink: u32) -> bool {
        surface_estimate(document, plan, shrink, self.tile_edge) > self.surface_budget
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped()
    }

    pub(crate) fn thread_count(&self) -> usize {
        self.threads
    }

    /// Draws the outlines of the layers of `plan` whose surfaces were just
    /// drawn, or whose outline changed.
    fn outline_layers(&mut self, document: &Document, plan: &RenderPlan, shrink: u32) {
        for (id, _) in &plan.layers {
            let Some(LayerKind::Paint(paint)) = document.layer(*id).map(|layer| &layer.kind) else {
                continue;
            };
            let Some(cached) = self.cache.get_mut(id) else {
                continue;
            };
            let look = outline::Look::of(paint, shrink);
            if cached.outlined.as_ref().map(|(look, _)| *look) == look {
                continue;
            }
            if let Some((_, outlined)) = cached.outlined.take()
                && let Ok(outlined) = Arc::try_unwrap(outlined)
            {
                self.outline_scratch.give_back(outlined);
            }
            if let Some(look) = look {
                let drawn = outline::around(
                    &cached.surface,
                    &look,
                    self.threads,
                    &mut self.outline_scratch,
                );
                cached.outlined = Some((look, Arc::new(drawn)));
            }
        }
        self.outline_scratch.drop_spares();
    }

    /// `surface`, a paint layer's own pixels, with its layer effects.
    pub(crate) fn outlined(
        &mut self,
        surface: &TiledSurface,
        look: &outline::Look,
    ) -> TiledSurface {
        outline::around(surface, look, self.threads, &mut self.outline_scratch)
    }

    /// The mask's own alpha at full resolution before inversion, as drawn
    /// in the editing view and still exports.
    pub fn mask_alpha(&mut self, document: &Document, mask: &LayerMask) -> Vec<u8> {
        let surface = self.draw_mask_alone(document, None, 1, mask);
        let [w, h] = document.canvas;
        let mut alpha = vec![0; (w * h) as usize];
        for (y, row) in alpha.chunks_exact_mut(w as usize).enumerate() {
            for (x, run) in surface.row(y as u32, 0, w) {
                for (to, px) in row[x as usize..].iter_mut().zip(run) {
                    *to = px[3];
                }
            }
        }
        alpha
    }

    /// Renders a layer mask onto a surface of its own, with every thread.
    pub(crate) fn draw_mask_alone(
        &mut self,
        document: &Document,
        frame: Option<u32>,
        shrink: u32,
        mask: &LayerMask,
    ) -> TiledSurface {
        let size = scaled_size(document.canvas, shrink);
        let mut surface = TiledSurface::new(size, self.tile_edge);
        let synthetic = PaintLayer {
            ops: mask.ops.clone(),
            outline: None,
            layer_color: None,
            opacity: 1.0,
            blend: ops::Blend::Normal,
            clip_to_below: false,
            wobble: None,
            initial_size: mask.initial_size,
            keys: ugu_core::keys::Keys::default(),
        };
        self.timings += self.main.draw_layer_with_init(
            &Frame {
                document,
                frame,
                shrink,
                detail: self.detail,
                masks: &self.masks,
            },
            &synthetic,
            Some(mask.reveal_all),
            &mut surface,
        );
        surface
    }

    /// `paint`'s own pixels on a surface of its own, with every thread.
    pub(crate) fn draw_alone(
        &mut self,
        document: &Document,
        frame: Option<u32>,
        shrink: u32,
        paint: &PaintLayer,
    ) -> TiledSurface {
        let size = scaled_size(document.canvas, shrink);
        let mut surface = TiledSurface::new(size, self.tile_edge);
        self.timings += self.main.draw_layer(
            &Frame {
                document,
                frame,
                shrink,
                detail: self.detail,
                masks: &self.masks,
            },
            paint,
            &mut surface,
        );
        surface
    }

    /// Layer `id`'s own pixels on frame 0, drawn smaller by a whole factor
    /// so that they fit in `fit`; `None` for a filter, which has none, or a
    /// missing layer.
    pub fn thumbnail(&mut self, document: &Document, id: LayerId, fit: [u32; 2]) -> Option<Pixmap> {
        let layer = document.layer(id)?;
        let shrink = (0..2)
            .map(|axis| document.canvas[axis].div_ceil(fit[axis].max(1)))
            .max()
            .unwrap_or(1)
            .max(1);
        Some(match &layer.kind {
            LayerKind::Paint(paint) => {
                let own = self.draw_alone(document, None, shrink, paint);
                match outline::Look::of(paint, shrink) {
                    Some(look) => self.outlined(&own, &look).to_pixmap(),
                    None => own.to_pixmap(),
                }
            }
            LayerKind::Group(_) => {
                return self.group_alone(document, layer, shrink.next_power_of_two());
            }
            LayerKind::Filter(_) => return None,
        })
    }

    /// A group as 2.2.13 shows it in the layer list: the document with only
    /// the group, shown, at full opacity and Normal, over transparency, its
    /// children blended and clipped as they are. The surfaces kept for reuse
    /// are left as they were.
    fn group_alone(&mut self, document: &Document, group: &Layer, shrink: u32) -> Option<Pixmap> {
        let plan = RenderPlan::group_thumbnail(document, group);
        self.isolated_scaled(document, &plan, shrink)
    }

    /// Layer `id` alone on `frame` as `RenderPlan::alone` says, over
    /// transparency, with the canvas size; the surfaces kept for reuse are
    /// left as they were. `None` when the stop flag ended it.
    pub fn render_alone(&mut self, document: &Document, id: LayerId, frame: i64) -> Option<Pixmap> {
        let plan = RenderPlan::alone(document, id, frame);
        self.render_isolated(document, &plan)
    }

    /// Renders a preview without replacing the canvas's cached surfaces.
    pub fn render_isolated(&mut self, document: &Document, plan: &RenderPlan) -> Option<Pixmap> {
        self.isolated_scaled(document, plan, 1)
    }

    fn isolated_scaled(
        &mut self,
        document: &Document,
        plan: &RenderPlan,
        shrink: u32,
    ) -> Option<Pixmap> {
        let [width, height] = scaled_size(document.canvas, shrink).map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        if plan.layers.is_empty() {
            return Some(pixmap);
        }
        let kept = std::mem::take(&mut self.cache);
        let kept_masks = std::mem::take(&mut self.mask_cache);
        let finished = self.render_scaled(
            document,
            plan,
            i64::from(plan.frame),
            None,
            shrink,
            &mut pixmap,
        );
        self.cache = kept;
        self.mask_cache = kept_masks;
        finished.then_some(pixmap)
    }

    /// Uses tiles of `edge` pixels, a multiple of 4, instead of `TILE_EDGE`.
    pub fn set_tile_edge(&mut self, edge: u32) {
        self.tile_edge = edge;
    }

    /// Release the previous frame's surfaces before drawing over budget.
    pub(crate) fn clear_surfaces(&mut self) {
        self.cache.clear();
        self.mask_cache.clear();
    }

    /// Bytes held by the paint and mask surfaces kept for reuse.
    pub fn surface_bytes(&self) -> usize {
        self.cache
            .values()
            .map(|cached| {
                cached.surface.bytes()
                    + cached
                        .outlined
                        .as_ref()
                        .map_or(0, |(_, outlined)| outlined.bytes())
            })
            .sum::<usize>()
            + self
                .mask_cache
                .values()
                .map(|cached| cached.surface.bytes())
                .sum::<usize>()
    }

    /// Layers the last render drew rather than reused.
    pub fn layers_drawn(&self) -> usize {
        self.drawn
    }

    /// The surface of `layer` from the last render.
    pub fn surface(&self, layer: LayerId) -> Option<Arc<TiledSurface>> {
        self.cache.get(&layer).map(|cached| cached.surface.clone())
    }

    /// What `layer` showed in the last render: its surface over its
    /// outline, when it has one.
    pub(crate) fn shown_surface(&self, layer: LayerId) -> Option<Arc<TiledSurface>> {
        self.cache.get(&layer).map(|cached| cached.shown().clone())
    }

    /// The surface of `layer`'s mask from the last render.
    pub fn mask_surface(&self, layer: LayerId) -> Option<Arc<TiledSurface>> {
        self.mask_cache
            .get(&layer)
            .map(|cached| cached.surface.clone())
    }

    /// Lets go of the surface of `layer`, so it is drawn again next time.
    pub fn forget(&mut self, layer: LayerId) {
        self.cache.remove(&layer);
        self.mask_cache.remove(&layer);
    }

    /// Draws `frame` of a document that passed `check` into `pixmap`, which
    /// must have the canvas size, as premultiplied RGBA8.
    pub fn render(
        &mut self,
        document: &Document,
        frame: i64,
        purpose: Purpose,
        pixmap: &mut Pixmap,
    ) {
        let plan = RenderPlan::new(document, purpose, frame);
        self.render_plan(document, &plan, frame, None, pixmap);
    }

    /// Draws `frame` as `plan`, made from `document`, says. With `revisions`
    /// of the document, a layer whose pixels are as when it was last drawn
    /// here is reused. Returns `false` when the stop flag ended it early;
    /// `pixmap` is then not finished, and the layers drawn are kept.
    pub fn render_plan(
        &mut self,
        document: &Document,
        plan: &RenderPlan,
        frame: i64,
        revisions: Option<&LayerRevisions>,
        pixmap: &mut Pixmap,
    ) -> bool {
        self.render_scaled(document, plan, frame, revisions, 1, pixmap)
    }

    /// `render_plan` at 1/`shrink` of the canvas size in each direction,
    /// `shrink` a power of two: the same plan and compositing with the
    /// strokes drawn smaller. `pixmap` has the canvas size divided by
    /// `shrink`, rounded up.
    pub fn render_scaled(
        &mut self,
        document: &Document,
        plan: &RenderPlan,
        frame: i64,
        revisions: Option<&LayerRevisions>,
        shrink: u32,
        pixmap: &mut Pixmap,
    ) -> bool {
        let size = scaled_size(document.canvas, shrink);
        let [width, height] = size.map(|edge| edge as u16);
        assert_eq!([pixmap.width(), pixmap.height()], [width, height]);
        let frame = frame_in_cycle(frame, document.frames);
        assert!(
            !plan.animated || plan.frame == frame,
            "the plan was made for another frame"
        );
        let scaled;
        let plan = if shrink == 1 {
            plan
        } else {
            scaled = plan.scaled(shrink);
            &scaled
        };
        self.masks.next_render();
        let edge = self.tile_edge;
        if self.over_budget(document, plan, shrink) {
            self.clear_surfaces();
            self.drawn = plan.layers.len();
            self.timings = Timings::default();
            return self.render_streamed(document, plan, frame, shrink, pixmap);
        }
        let stroke_frame = plan.stroke_frame(frame);
        let detail = self.detail;
        self.cache.retain(|id, cached| {
            (plan.moves(*id).is_some() || plan.cels.contains(id))
                && cached.surface.size() == size
                && cached.surface.edge() == edge
                && cached.detail == detail
        });
        self.mask_cache.retain(|id, cached| {
            plan.masks.iter().any(|(mask_id, _)| mask_id == id)
                && cached.surface.size() == size
                && cached.surface.edge() == edge
                && cached.detail == detail
        });
        let mut work = Vec::new();
        for (id, moves) in &plan.layers {
            let revision = revisions.map(|revisions| revisions.of(*id));
            let at = moves.then_some(frame);
            if self.cache.get(id).is_some_and(|cached| {
                cached.revision.is_some() && cached.revision == revision && cached.frame == at
            }) {
                continue;
            }
            let Some(LayerKind::Paint(paint)) = document.layer(*id).map(|layer| &layer.kind) else {
                panic!("the plan was made from another document");
            };
            // The local revision cannot validate ink on other layers.
            let revision =
                revision.filter(|_| at.is_none() || !crate::follow::reads_other_layers(&paint.ops));
            // A surface still shared elsewhere is left to its other owner.
            let surface = self
                .cache
                .remove(id)
                .and_then(|cached| {
                    if let Some((_, outlined)) = cached.outlined
                        && let Ok(outlined) = Arc::try_unwrap(outlined)
                    {
                        self.outline_scratch.give_back(outlined);
                    }
                    Arc::try_unwrap(cached.surface).ok()
                })
                .unwrap_or_else(|| TiledSurface::new(size, edge));
            work.push(Work {
                id: *id,
                paint,
                revision,
                frame: at,
                surface,
                drawn: false,
            });
        }
        self.drawn = work.len();
        self.timings = Timings::default();
        // A layer drawn in several runs (moved selections, resamples) can
        // take many times longer than the others, so it gets every thread
        // on its own instead of one beside them (docs/rust/decisions.md M6-2).
        work.sort_by_key(|each| !draws_in_runs(&each.paint.ops));
        let alone = work.partition_point(|each| draws_in_runs(&each.paint.ops));
        let together = work.len() - alone;
        if together >= 2 && self.threads > 1 {
            self.draw_one_by_one(document, &mut work[..alone], stroke_frame, shrink);
            if !self.stopped() {
                self.draw_at_once(document, &mut work[alone..], stroke_frame, shrink);
            }
        } else {
            self.draw_one_by_one(document, &mut work, stroke_frame, shrink);
        }
        let complete = work.iter().all(|each| each.drawn);
        for each in work.into_iter().filter(|each| each.drawn) {
            let cached = Cached {
                revision: each.revision,
                frame: each.frame,
                detail,
                surface: Arc::new(each.surface),
                outlined: None,
            };
            self.cache.insert(each.id, cached);
        }
        if !complete {
            return false;
        }
        let started = std::time::Instant::now();
        self.outline_layers(document, plan, shrink);
        self.timings.layer_outlines = started.elapsed();
        for &(id, moves) in &plan.masks {
            let revision = revisions.map(|revisions| revisions.of(id));
            let at = moves.then_some(frame);
            if self.mask_cache.get(&id).is_some_and(|cached| {
                cached.revision.is_some() && cached.revision == revision && cached.frame == at
            }) {
                continue;
            }
            let Some(mask) = document.layer(id).and_then(|layer| layer.mask.as_ref()) else {
                continue;
            };
            if self.stopped() {
                return false;
            }
            let surface = self.draw_mask_alone(document, stroke_frame, shrink, mask);
            self.mask_cache.insert(
                id,
                Cached {
                    revision,
                    frame: at,
                    detail,
                    surface: Arc::new(surface),
                    outlined: None,
                },
            );
        }
        let started = std::time::Instant::now();
        let sources: Vec<Source<'_>> = plan
            .source_order()
            .into_iter()
            .map(|kind| match kind {
                crate::plan::SourceKind::Layer(id) => self
                    .cache
                    .get(&id)
                    .map_or(Source::Empty, |cached| Source::Tiles(cached.shown())),
                crate::plan::SourceKind::Mask(id) => self
                    .mask_cache
                    .get(&id)
                    .map_or(Source::Empty, |cached| Source::Tiles(&cached.surface)),
            })
            .collect();
        let background = plan.background(document);
        let rect = [0, 0, u32::from(width), u32::from(height)];
        let finished = composite::evaluate(
            &composite::program(plan),
            Some(background),
            &sources,
            rect,
            pixmap,
            self.threads,
            self.stop.as_deref(),
        );
        self.timings.composite = started.elapsed();
        finished
    }

    /// Stops renders early, between layers and between rows put together,
    /// once `stop` is set.
    pub fn set_stop(&mut self, stop: Arc<AtomicBool>) {
        self.stop = Some(stop);
    }

    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|stop| stop.load(Ordering::Relaxed))
    }

    /// Draws the layers one after another, each on every thread.
    fn draw_one_by_one(
        &mut self,
        document: &Document,
        work: &mut [Work<'_>],
        frame: Option<u32>,
        shrink: u32,
    ) {
        let detail = self.detail;
        for each in work {
            if self.stopped() {
                break;
            }
            self.timings += self.main.draw_layer(
                &Frame {
                    document,
                    frame,
                    shrink,
                    detail,
                    masks: &self.masks,
                },
                each.paint,
                &mut each.surface,
            );
            each.drawn = true;
        }
    }

    /// Draws each layer on one thread, as many at once as there are threads.
    /// With fewer layers than threads, draws up to `AT_ONCE` at a time and
    /// shares the threads among them: Vello encodes a layer's paths on one
    /// thread, so a layer alone on every thread waits on that, and a layer
    /// on a single thread leaves the others waiting for the slowest
    /// (docs/rust/decisions.md M6-14).
    fn draw_at_once(
        &mut self,
        document: &Document,
        work: &mut [Work<'_>],
        frame: Option<u32>,
        shrink: u32,
    ) {
        let groups = if work.len() >= self.threads {
            self.threads
        } else {
            AT_ONCE.min(work.len())
        };
        let shares: Vec<usize> = (0..groups)
            .map(|index| self.threads / groups + usize::from(index < self.threads % groups))
            .collect();
        if !self
            .singles
            .iter()
            .map(|raster| raster.threads)
            .eq(shares.iter().copied())
        {
            self.singles = shares
                .iter()
                .map(|&share| Raster::new(self.level, if share == 1 { 0 } else { share as u16 }))
                .collect();
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let slots: Vec<std::sync::Mutex<&mut Work<'_>>> =
            work.iter_mut().map(std::sync::Mutex::new).collect();
        let stop = self.stop.as_deref();
        let detail = self.detail;
        let masks = &self.masks;
        let timings = std::thread::scope(|scope| {
            let workers: Vec<_> = self
                .singles
                .iter_mut()
                .map(|raster| {
                    let (next, slots) = (&next, &slots);
                    scope.spawn(move || {
                        let mut timings = Timings::default();
                        loop {
                            if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                                return timings;
                            }
                            let index = next.fetch_add(1, Ordering::Relaxed);
                            let Some(slot) = slots.get(index) else {
                                return timings;
                            };
                            let mut slot = slot.lock().expect("one worker per layer");
                            let each = &mut **slot;
                            timings += raster.draw_layer(
                                &Frame {
                                    document,
                                    frame,
                                    shrink,
                                    detail,
                                    masks,
                                },
                                each.paint,
                                &mut each.surface,
                            );
                            each.drawn = true;
                        }
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().expect("layer worker panicked"))
                .fold(Timings::default(), |mut sum, each| {
                    sum += each;
                    sum
                })
        });
        self.timings += timings;
    }
}

impl Raster {
    fn new(level: vello_cpu::Level, threads: u16) -> Self {
        Self {
            context: crate::raster::context(level, threads),
            resources: Resources::new(),
            threads: usize::from(threads.max(1)),
            paths: Vec::new(),
            dabs: Vec::new(),
            painters: Vec::new(),
            placed: Vec::new(),
            buffers: Vec::new(),
            used: 0,
            ready: std::collections::VecDeque::new(),
            held: 0,
            dab_budget: DAB_BUDGET,
        }
    }

    /// Draws a paint layer's own pixels at 1/`shrink` of their size into the
    /// tiles its strokes reach.
    fn draw_layer(
        &mut self,
        at: &Frame<'_>,
        paint: &PaintLayer,
        surface: &mut TiledSurface,
    ) -> Timings {
        self.draw_layer_with_init(at, paint, None, surface)
    }

    fn draw_layer_with_init(
        &mut self,
        at: &Frame<'_>,
        paint: &PaintLayer,
        mask_base: Option<bool>,
        surface: &mut TiledSurface,
    ) -> Timings {
        let Frame {
            document,
            shrink,
            masks,
            ..
        } = *at;
        let default_wobble = if mask_base.is_some() {
            document.wobble.for_mask()
        } else {
            document.wobble
        };
        let mut steps = layer_steps(document, paint, masks, at.frame, at.detail, default_wobble);
        if mask_base == Some(true) {
            steps.insert(0, Step::FillWhite(paint.initial_size));
        }
        let mut bounds = Vec::new();
        step_bounds(&steps, &mut bounds);
        let (span, reached) = reach(bounds.into_iter(), shrink, surface);
        let reused = surface.clear();
        if span[0] >= span[2] {
            return Timings::default();
        }
        let (origin, extent) = surface.area(span);
        let mut pixmap = match reused {
            Some(pixmap) if [pixmap.width(), pixmap.height()] == extent => pixmap,
            _ => Pixmap::new(extent[0], extent[1]),
        };
        let timings = self.draw_steps(&steps, at, origin, &mut pixmap);
        surface.set(span, pixmap, reached);
        timings
    }

    /// Draws `steps` at 1/`shrink` of their size into `pixmap`, which covers
    /// the scaled last canvas from `origin`. Steps before a resample
    /// draw on the whole of their own canvas.
    fn draw_steps(
        &mut self,
        steps: &[Step<'_>],
        at: &Frame<'_>,
        origin: [u32; 2],
        pixmap: &mut Pixmap,
    ) -> Timings {
        let Frame {
            frame,
            shrink,
            detail,
            masks: cache,
            ..
        } = *at;
        let last = Area {
            origin,
            size: [pixmap.width(), pixmap.height()],
        };
        let areas: Vec<Area> = steps
            .iter()
            .filter_map(|step| match step {
                Step::Canvas(reframe) if reframe.separate => Some(Area {
                    origin: [0, 0],
                    size: scaled_size(reframe.from, shrink).map(|edge| edge as u16),
                }),
                _ => None,
            })
            .chain([last])
            .collect();
        let crops = crops(steps);
        // A scene holds its images through rasterization. Reuse repeated placements
        // without retaining completed runs or sharing across frames.
        let mut warped = HashMap::<_, std::sync::Weak<Pixmap>>::new();
        let mut timings = Timings::default();
        // Sections that move selections are drawn first, each on its own.
        let mut sections = Vec::new();
        let mut canvas = 0;
        for step in steps {
            match step {
                Step::Section { steps, .. } => {
                    let area = areas[canvas];
                    let mut section = Pixmap::new(area.size[0], area.size[1]);
                    timings += self.draw_steps(steps, at, area.origin, &mut section);
                    sections.push(Arc::new(section));
                }
                Step::Canvas(reframe) if reframe.separate => canvas += 1,
                _ => {}
            }
        }
        let mut sections = sections.into_iter();

        let started = std::time::Instant::now();
        let mut paths = std::mem::take(&mut self.paths);
        let mut dabs = std::mem::take(&mut self.dabs);
        self.outlines(steps, frame.unwrap_or(0), detail, &mut paths, &mut dabs);
        timings.outlines += started.elapsed();
        let mut next_draw = 0;

        // A run after a moved selection or a resample draws over what the
        // run before drew, so buffers take turns instead of copying: one
        // drawn into, the other drawn from. Those left over are kept for the
        // next layers.
        let mut free = vec![std::mem::replace(pixmap, Pixmap::new(1, 1))];
        let (mut canvas, mut part) = (0, 0);
        let mut target = take_buffer(&mut free, cache, areas[0].size);
        // What is drawn before the step that starts each run, and what the
        // run before that drew from.
        let mut so_far: Option<Arc<Pixmap>> = None;
        let mut drawn_from: Option<Arc<Pixmap>> = None;
        // The resample that carries `so_far` to this run's canvas.
        let mut carried: Option<Reframe> = None;
        let mut rest = steps;
        let mut locked = false;
        loop {
            let area = areas[canvas];
            let [width, height] = area.size;
            let base = area.base(shrink);
            let started = std::time::Instant::now();
            // Vello lets go of the previous scene's images here.
            self.context.reset_and_resize(width, height);
            (self.used, self.held) = (0, 0);
            debug_assert!(self.ready.is_empty());
            if let Some(used) = drawn_from.take() {
                free.extend(Arc::try_unwrap(used).ok());
            }
            // What is drawn on a canvas a later crop makes smaller and a
            // crop after that larger again stays cut away.
            let cuts = &crops[canvas];
            self.context.set_transform(base);
            for clip in cuts.clips[part..].iter().rev().flatten() {
                self.context.push_layer(Some(clip), None, None, None, None);
            }
            // A selection moved right after a resample moves what was
            // carried, which needs a run of its own first.
            let fresh = carried.is_some();
            if !fresh
                && let Some(Step::Blend {
                    alpha_locked,
                    stroke,
                    pen,
                    clip,
                    mode,
                    strength,
                    stretch,
                }) = rest.first()
            {
                if let Some(source) = &so_far {
                    target
                        .data_as_u8_slice_mut()
                        .copy_from_slice(source.data_as_u8_slice());
                    crate::blend_stroke::apply_on_pixmap(
                        &mut target,
                        area.origin,
                        shrink,
                        stroke,
                        pen,
                        frame.unwrap_or(0),
                        *clip,
                        *alpha_locked,
                        *mode,
                        *strength,
                        *stretch,
                    );
                } else {
                    target.data_as_u8_slice_mut().fill(0);
                }
                rest = &rest[1..];
                if rest.is_empty() && carried.is_none() {
                    break;
                }
                let next = take_buffer(&mut free, cache, areas[canvas].size);
                drawn_from = so_far.replace(Arc::new(std::mem::replace(&mut target, next)));
                continue;
            }
            if !fresh
                && let Some(Step::FreeMove {
                    mask,
                    corners,
                    sampling,
                    keep_source,
                }) = rest.first()
            {
                if let Some(source) = &so_far {
                    crate::free_warp::warp_on_pixmap(
                        source,
                        &mut target,
                        area.origin,
                        shrink,
                        mask,
                        crate::free_warp::Warp::Stored(*corners),
                        *sampling,
                        *keep_source,
                    );
                } else {
                    target.data_as_u8_slice_mut().fill(0);
                }
                rest = &rest[1..];
                if rest.is_empty() && carried.is_none() {
                    break;
                }
                let next = take_buffer(&mut free, cache, areas[canvas].size);
                drawn_from = so_far.replace(Arc::new(std::mem::replace(&mut target, next)));
                continue;
            }
            let preserve = locked;
            let mut here = base * cuts.shifts[part];
            // A move that cuts away every pixel of the run leaves nothing of
            // what was drawn before but what it moves.
            let replaced = !fresh
                && matches!(rest.first(), Some(Step::Move { ready, keep_source: false, .. })
                    if covers(ready, here, area.size));
            if let Some(so_far) = &so_far {
                match carried.take() {
                    Some(reframe) => {
                        let before = areas[canvas - 1].base(shrink);
                        self.context
                            .set_transform(here * reframe.map * before.inverse());
                        self.put_image(so_far, reframe.quality);
                    }
                    None if replaced || preserve => {}
                    None => {
                        self.context.set_transform(Affine::IDENTITY);
                        self.put_image(so_far, ImageQuality::Low);
                    }
                }
            }
            carried = None;
            self.context.set_transform(here);
            let mut taken = 0;
            let mut depth = 0;
            for step in rest {
                if (taken > 0 || fresh)
                    && matches!(
                        step,
                        Step::Move { .. } | Step::FreeMove { .. } | Step::Blend { .. }
                    )
                {
                    break;
                }
                if taken > 0
                    && depth == 0
                    && matches!(step, Step::Draw { .. })
                    && !self.is_ready(next_draw)
                    && self.held + dab_bytes(&dabs[next_draw], here, area.size) > self.dab_budget
                {
                    break;
                }
                taken += 1;
                match step {
                    Step::Alpha(next) => {
                        locked = *next;
                        break;
                    }
                    Step::Push(opacity) => {
                        depth += 1;
                        self.context
                            .push_layer(None, None, Some(*opacity), None, None);
                    }
                    Step::Pop => {
                        depth -= 1;
                        self.context.pop_layer();
                    }
                    Step::Draw {
                        stroke,
                        erase,
                        clip,
                        ..
                    } => {
                        let index = next_draw;
                        next_draw += 1;
                        let clip = clip.as_ref().map(|clip| &clip.area);
                        if !paths[index].is_empty() {
                            self.draw(stroke, *erase, &paths[index], clip);
                        } else if !dabs[index].is_empty() {
                            if !self.is_ready(index) {
                                let ahead = &rest[taken - 1..];
                                self.paint_ahead(ahead, index, &dabs, here, area.size);
                            }
                            let (_, painted) = self.ready.pop_front().expect("painted above");
                            if let Some(painted) = painted {
                                self.lay_dabs(&painted, *erase, clip, here);
                            }
                        }
                    }
                    Step::FillWhite([w, h]) => {
                        self.context.set_paint(vello_cpu::color::AlphaColor::<
                            vello_cpu::color::Srgb,
                        >::from_rgba8(
                            255, 255, 255, 255
                        ));
                        self.context
                            .fill_rect(&Rect::new(0.0, 0.0, f64::from(*w), f64::from(*h)));
                    }
                    Step::Fill {
                        color,
                        ready,
                        behind: true,
                        pattern,
                    } => {
                        let behind = BlendMode::new(Mix::Normal, Compose::DestOver);
                        self.context
                            .push_layer(None, Some(behind), None, None, None);
                        self.context.set_paint(patterned::paint(*color, *pattern));
                        self.context.fill_path(&ready.area);
                        if let Some(fringe) = &ready.fringe {
                            self.context.fill_path(fringe);
                        }
                        self.context.pop_layer();
                    }
                    Step::Fill {
                        color,
                        ready,
                        behind: false,
                        pattern,
                    } => {
                        let paint = patterned::paint(*color, *pattern);
                        if !preserve {
                            self.take_away_through(&ready.area, *pattern);
                        }
                        self.context.set_paint(paint.clone());
                        self.context.fill_path(&ready.area);
                        if let Some(fringe) = &ready.fringe {
                            if preserve {
                                self.context.fill_path(fringe);
                            } else {
                                let behind = BlendMode::new(Mix::Normal, Compose::DestOver);
                                self.context
                                    .push_layer(None, Some(behind), None, None, None);
                                self.context.set_paint(paint);
                                self.context.fill_path(fringe);
                                self.context.pop_layer();
                            }
                        }
                    }
                    Step::Clear { ready } => self.take_away(&ready.area),
                    Step::Gradient { fill, size, clip } => {
                        let image = cache.gradient(fill, *size, shrink, self.threads);
                        if let Some(clip) = clip {
                            self.context
                                .push_layer(Some(&clip.area), None, None, None, None);
                        }
                        self.context
                            .set_transform(here * Affine::scale(f64::from(shrink)));
                        self.put_image(&image, ImageQuality::Low);
                        self.context.set_transform(here);
                        if clip.is_some() {
                            self.context.pop_layer();
                        }
                    }
                    Step::Image {
                        image,
                        wobble,
                        transform,
                        quality,
                    } => {
                        self.context.set_transform(here * *transform);
                        if let (Some(wobble), Some(frame)) = (wobble, frame) {
                            let motion = wobble.motion;
                            let key = (
                                Arc::as_ptr(image),
                                wobble.image,
                                wobble.amount.to_bits(),
                                motion.style,
                                motion.poses,
                                motion.classic_poses,
                                motion.detail,
                            );
                            let moved = warped
                                .get(&key)
                                .and_then(std::sync::Weak::upgrade)
                                .unwrap_or_else(|| {
                                    let pixels = Arc::new(crate::image_wobble::warp(
                                        image,
                                        *wobble,
                                        frame,
                                        at.document.frames,
                                        at.document.pixel,
                                        self.threads,
                                    ));
                                    warped.insert(key, Arc::downgrade(&pixels));
                                    pixels
                                });
                            self.put_image(&moved, *quality);
                        } else {
                            self.put_image(image, *quality);
                        }
                        self.context.set_transform(here);
                    }
                    Step::Move {
                        ready,
                        transform,
                        quality,
                        keep_source,
                    } => {
                        // Nothing is drawn before it, so nothing moves.
                        let Some(source) = &so_far else {
                            continue;
                        };
                        if !keep_source && !(replaced && taken == 1) {
                            self.take_away(&ready.area);
                        }
                        let moved = here * *transform;
                        self.context.set_transform(moved);
                        self.context
                            .push_layer(Some(&ready.area), None, None, None, None);
                        let placed = moved * here.inverse();
                        let mut image = if covers(ready, here, area.size) {
                            (**source).clone()
                        } else {
                            ready.runs.isolated(source, area.origin, shrink)
                        };
                        let offset = crate::mask::trim_samples(&mut image);
                        self.context.set_transform(placed * offset);
                        self.put_image(&Arc::new(image), *quality);
                        self.context.pop_layer();
                        self.context.set_transform(here);
                    }
                    Step::FreeMove { .. } | Step::Blend { .. } => {
                        unreachable!("handled before Vello run")
                    }
                    Step::Section { opacity, .. } => {
                        let section = sections.next().expect("drawn above");
                        self.context.set_transform(Affine::IDENTITY);
                        self.context
                            .push_layer(None, None, Some(*opacity), None, None);
                        self.put_image(&section, ImageQuality::Low);
                        self.context.pop_layer();
                        self.context.set_transform(here);
                    }
                    Step::Canvas(reframe) if reframe.separate => {
                        carried = Some(*reframe);
                        break;
                    }
                    Step::Canvas(_) => {
                        if cuts.clips[part].is_some() {
                            self.context.pop_layer();
                        }
                        part += 1;
                        here = base * cuts.shifts[part];
                        self.context.set_transform(here);
                    }
                }
            }
            for _ in cuts.clips[part..].iter().flatten() {
                self.context.pop_layer();
            }
            let only_changes = rest[..taken]
                .iter()
                .all(|step| matches!(step, Step::Canvas(_)));
            rest = &rest[taken..];
            if carried.is_some() && so_far.is_none() && only_changes {
                // Nothing is drawn on the canvas before, so nothing is carried.
                carried = None;
                (canvas, part) = (canvas + 1, 0);
                let next = take_buffer(&mut free, cache, areas[canvas].size);
                free.push(std::mem::replace(&mut target, next));
                continue;
            }
            self.context.flush();
            let encoded = started.elapsed();
            self.context.render_with(
                &mut target,
                &mut self.resources,
                RasterizerSettings::default(),
            );
            if preserve {
                let pixels = target.data_as_u8_slice_mut();
                if let Some(base) = &so_far {
                    for (dst, src) in base
                        .data_as_u8_slice()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(pixels.as_chunks_mut::<4>().0)
                    {
                        *src = crate::compose::atop(dst, src);
                    }
                } else {
                    pixels.fill(0);
                }
            }
            timings.encode += encoded;
            timings.rasterize += started.elapsed() - encoded;
            if rest.is_empty() && carried.is_none() {
                break;
            }
            if carried.is_some() {
                (canvas, part) = (canvas + 1, 0);
            }
            let next = take_buffer(&mut free, cache, areas[canvas].size);
            drawn_from = so_far.replace(Arc::new(std::mem::replace(&mut target, next)));
        }
        *pixmap = target;
        if so_far.is_some() {
            self.context.reset_and_resize(last.size[0], last.size[1]);
            let left = [so_far, drawn_from].into_iter().flatten();
            free.extend(left.filter_map(|used| Arc::try_unwrap(used).ok()));
        }
        for left in free {
            cache.keep_spare(left);
        }
        self.paths = paths;
        self.dabs = dabs;
        timings
    }

    /// Fills `image`'s rectangle in the current transform with its pixels.
    fn put_image(&mut self, image: &Arc<Pixmap>, quality: ImageQuality) {
        let size = Rect::new(
            0.0,
            0.0,
            f64::from(image.width()),
            f64::from(image.height()),
        );
        self.context.set_paint(Image {
            image: ImageSource::Pixmap(image.clone()),
            sampler: ImageSampler {
                quality,
                ..ImageSampler::default()
            },
        });
        self.context.fill_rect(&size);
    }

    /// The outline of each `Step::Draw` into `paths`, or for an airbrush or
    /// spray its dabs into `dabs`, in order (the other one and both without
    /// samples left empty), made on the worker threads in contiguous runs.
    fn outlines(
        &self,
        steps: &[Step<'_>],
        frame: u32,
        detail: u32,
        paths: &mut Vec<BezPath>,
        dabs: &mut Vec<Vec<Dab>>,
    ) {
        let draws: Vec<(&Stroke, &Pen)> = steps
            .iter()
            .filter_map(|step| match step {
                Step::Draw { stroke, pen, .. } => Some((*stroke, pen)),
                _ => None,
            })
            .collect();
        paths.resize_with(draws.len(), BezPath::new);
        dabs.resize_with(draws.len(), Vec::new);
        let make = |(stroke, pen): &(&Stroke, &Pen), path: &mut BezPath, dabs: &mut Vec<Dab>| {
            if stroke.brush.engine == BrushEngine::Pixel {
                // Whole pixels, filled aliased as a pen's outline is.
                dabs.clear();
                pixel_path(&pixel::cells(&stroke.points, pen, frame), path);
            } else if stroke.brush.engine == BrushEngine::Line {
                dabs.clear();
                let spacing =
                    stroke::spacing(stroke.width) * f64::from(detail) / f64::from(FULL_DETAIL);
                let samples = Resampler::faded(&stroke.points, spacing, stroke.brush.fade);
                stroke::outline_into(&samples, pen, frame, path);
            } else {
                // Spacing is part of how dabs add up, so it keeps full detail.
                path.truncate(0);
                dab::stroke_dabs(&stroke.points, pen, frame, stroke.color.0[3], dabs);
            }
        };
        let run = draws.len().div_ceil(self.threads).max(1);
        if self.threads == 1 || draws.len() < 2 {
            for ((draw, path), dabs) in draws.iter().zip(paths.iter_mut()).zip(dabs.iter_mut()) {
                make(draw, path, dabs);
            }
            return;
        }
        std::thread::scope(|scope| {
            let chunks = draws
                .chunks(run)
                .zip(paths.chunks_mut(run))
                .zip(dabs.chunks_mut(run));
            for ((chunk, paths), dabs) in chunks {
                scope.spawn(move || {
                    for ((draw, path), dabs) in chunk.iter().zip(paths).zip(dabs) {
                        make(draw, path, dabs);
                    }
                });
            }
        });
    }

    /// Draws `stroke` along `path`, inside `clip` when given. A layer takes
    /// the aliasing setting its clip is pushed with, so the clip is pushed
    /// first and stays exact for aliased pens too.
    fn draw(&mut self, stroke: &Stroke, erase: bool, path: &BezPath, clip: Option<&BezPath>) {
        let [r, g, b, _] = stroke.color.0;
        let alpha = stroke::line_alpha(stroke);
        let layer = erase || clip.is_some();
        if layer {
            let mode = erase.then(|| BlendMode::new(Mix::Normal, Compose::DestOut));
            self.context.push_layer(clip, mode, None, None, None);
        }
        self.context
            .set_aliasing_threshold((!stroke.brush.antialias).then_some(128));
        self.context.set_paint(if erase {
            patterned::paint([0, 0, 0, alpha], None)
        } else {
            patterned::paint([r, g, b, alpha], stroke.pattern)
        });
        self.context.fill_path(path);
        self.context.set_aliasing_threshold(None);
        if layer {
            self.context.pop_layer();
        }
    }

    fn is_ready(&self, index: usize) -> bool {
        self.ready.front().is_some_and(|(at, _)| *at == index)
    }

    /// Paints the dab strokes from the one at `first`, the first of
    /// `ahead`, to the next change of canvas or moved selection, while their
    /// buffers fit the budget (the first always does), on as many threads as
    /// this raster has. `here` takes them to the target, which is `size`
    /// pixels.
    fn paint_ahead(
        &mut self,
        ahead: &[Step<'_>],
        first: usize,
        dabs: &[Vec<Dab>],
        here: Affine,
        size: [u16; 2],
    ) {
        let mut jobs = Vec::new();
        let mut index = first;
        for step in ahead {
            match step {
                Step::Draw {
                    stroke, erase, tip, ..
                } => {
                    let list = &dabs[index];
                    if !list.is_empty() {
                        if !jobs.is_empty()
                            && self.held + dab_bytes(list, here, size) > self.dab_budget
                        {
                            break;
                        }
                        let slot = jobs.len();
                        if slot == self.placed.len() {
                            self.placed.push(Vec::new());
                        }
                        let placement = placed(list, here, size, &mut self.placed[slot]);
                        if let Some((_, [width, height])) = placement {
                            self.held += usize::from(width) * usize::from(height) * 4;
                        }
                        let [r, g, b, _] = if *erase { [0; 4] } else { stroke.color.0 };
                        let look = dab::look(&stroke.brush, *tip);
                        let pattern = stroke.pattern.filter(|_| !*erase);
                        jobs.push((index, placement, look, [r, g, b], pattern));
                    }
                    index += 1;
                }
                Step::Move { .. }
                | Step::FreeMove { .. }
                | Step::Blend { .. }
                | Step::Canvas(_)
                | Step::Alpha(_) => break,
                _ => {}
            }
        }
        let painting = jobs.iter().filter(|job| job.1.is_some()).count();
        while self.buffers.len() < self.used + painting {
            self.buffers.push(Arc::new(Pixmap::new(1, 1)));
        }
        let mut buffers = self.buffers[self.used..self.used + painting].iter_mut();
        let mut tasks = Vec::new();
        for (slot, (_, placement, look, rgb, pattern)) in jobs.iter().enumerate() {
            let Some((origin, [width, height])) = placement else {
                continue;
            };
            let buffer = buffers.next().expect("one for each");
            if Arc::get_mut(buffer).is_none() {
                *buffer = Arc::new(Pixmap::new(1, 1));
            }
            let pixels = Arc::get_mut(buffer).expect("just made");
            pixels.resize(*width, *height);
            let cut = pattern.map(|pattern| (pattern, *origin));
            let task = (pixels, &self.placed[slot], look, *rgb, cut);
            tasks.push(std::sync::Mutex::new(task));
        }
        let threads = self.threads.min(tasks.len()).max(1);
        // Fewer strokes than threads share the rest out by rows.
        let per_task = (self.threads / tasks.len().max(1)).max(1);
        self.painters
            .resize_with(threads.max(self.painters.len()), Default::default);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let to_layer = here.inverse();
        let work = |painter: &mut dab::Painter| {
            while let Some(task) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
                let mut task = task.lock().expect("no panic while painting");
                let (pixels, placed, look, rgb, cut) = &mut *task;
                let width = usize::from(pixels.width());
                let bytes = pixels.data_as_u8_slice_mut();
                bytes.fill(0);
                painter.paint(bytes, width, placed, look, *rgb, per_task);
                if let Some((pattern, origin)) = cut {
                    patterned::cut(pixels, *origin, to_layer, *pattern);
                }
            }
        };
        if threads == 1 {
            work(&mut self.painters[0]);
        } else {
            std::thread::scope(|scope| {
                for painter in &mut self.painters[..threads] {
                    scope.spawn(|| work(painter));
                }
            });
        }
        drop(tasks);
        for (index, placement, ..) in jobs {
            let painted = placement.map(|(origin, _)| {
                self.used += 1;
                Painted {
                    origin,
                    buffer: self.buffers[self.used - 1].clone(),
                }
            });
            self.ready.push_back((index, painted));
        }
    }

    /// Lays a painted dab stroke over what is there, or erases it from it,
    /// within `clip`.
    fn lay_dabs(&mut self, painted: &Painted, erase: bool, clip: Option<&BezPath>, here: Affine) {
        let layer = erase || clip.is_some();
        if layer {
            let mode = erase.then(|| BlendMode::new(Mix::Normal, Compose::DestOut));
            self.context.push_layer(clip, mode, None, None, None);
        }
        let [left, top] = painted.origin.map(f64::from);
        self.context.set_transform(Affine::translate((left, top)));
        self.put_image(&painted.buffer, ImageQuality::Low);
        self.context.set_transform(here);
        if layer {
            self.context.pop_layer();
        }
    }

    /// Removes what is under `area`.
    fn take_away(&mut self, area: &BezPath) {
        self.take_away_through(area, None);
    }

    /// Removes what is under the pixels of `area` that `pattern` paints.
    fn take_away_through(&mut self, area: &BezPath, pattern: Option<Pattern>) {
        let mode = BlendMode::new(Mix::Normal, Compose::DestOut);
        self.context.push_layer(None, Some(mode), None, None, None);
        self.context
            .set_paint(patterned::paint([0, 0, 0, 255], pattern));
        self.context.fill_path(area);
        self.context.pop_layer();
    }
}

/// Whether the mask in `ready`, drawn with `transform`, covers every pixel
/// of an area of `size` whole.
fn covers(ready: &Ready, transform: Affine, size: [u16; 2]) -> bool {
    let Some([left, top, right, bottom]) = ready.bounds.filter(|_| ready.rectangle) else {
        return false;
    };
    let [a, b, c, d, _, _] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 || a <= 0.0 || d <= 0.0 {
        return false;
    }
    let from = transform * Point::new(f64::from(left), f64::from(top));
    let to = transform * Point::new(f64::from(right), f64::from(bottom));
    from.x <= 0.0 && from.y <= 0.0 && to.x >= f64::from(size[0]) && to.y >= f64::from(size[1])
}

/// The scaled pixels a run of steps draws into.
#[derive(Clone, Copy)]
struct Area {
    origin: [u32; 2],
    size: [u16; 2],
}

impl Area {
    /// From document pixels to this area's pixels.
    fn base(self, shrink: u32) -> Affine {
        drawn_from(self.origin, shrink)
    }
}

/// From document pixels to those of pixels drawn from `origin` at
/// 1/`shrink`.
pub(crate) fn drawn_from(origin: [u32; 2], shrink: u32) -> Affine {
    Affine::translate((-f64::from(origin[0]), -f64::from(origin[1])))
        * Affine::scale(1.0 / f64::from(shrink))
}

/// A buffer of `size` from `free`, or from those `cache` kept, or a new one.
fn take_buffer(free: &mut Vec<Pixmap>, cache: &DrawCache, size: [u16; 2]) -> Pixmap {
    match free
        .iter()
        .position(|buffer| [buffer.width(), buffer.height()] == size)
    {
        Some(index) => free.swap_remove(index),
        None => cache
            .take_spare(size)
            .unwrap_or_else(|| Pixmap::new(size[0], size[1])),
    }
}

/// What drawing `paint` takes, in order.
fn layer_steps<'a>(
    document: &'a Document,
    paint: &'a PaintLayer,
    masks: &DrawCache,
    frame: Option<u32>,
    detail: u32,
    default_wobble: Wobble,
) -> Vec<Step<'a>> {
    let mut steps = Vec::new();
    let mut size = paint.initial_size;
    let cache = crate::follow::FrameCache::default();
    collect(
        &paint.ops,
        document,
        masks,
        frame.map(|frame| crate::follow::Ink {
            cache: &cache,
            frame,
            detail,
            paint,
            wobble: paint.wobble.unwrap_or(default_wobble),
        }),
        default_wobble,
        &mut size,
        &mut steps,
    );
    // A pixel read needs the original canvas, including pixels that a
    // later crop removes or moves. Finish that run before applying the crop.
    let mut reads_pixels = false;
    for step in &mut steps {
        match step {
            Step::Move { .. }
            | Step::FreeMove { .. }
            | Step::Blend { .. }
            | Step::Section { .. } => reads_pixels = true,
            Step::Canvas(reframe) => {
                reframe.separate |= reads_pixels;
                reads_pixels = false;
            }
            _ => {}
        }
    }
    steps
}

/// Where a gradient over a canvas of `size` lays pixels: all of it, or
/// within `clip`'s bounds (left, top, right, bottom) when it has any.
fn gradient_bounds(size: [u32; 2], clip: Option<Option<[i32; 4]>>) -> Option<[f64; 4]> {
    let whole = [0, 0, size[0] as i32, size[1] as i32];
    let [left, top, right, bottom] = match clip {
        None => whole,
        Some(None) => return None,
        Some(Some(cut)) => [
            cut[0].max(0),
            cut[1].max(0),
            cut[2].min(whole[2]),
            cut[3].min(whole[3]),
        ],
    };
    (left < right && top < bottom).then(|| [left, top, right, bottom].map(f64::from))
}

/// `transform` of the document as Vello's.
pub(crate) fn affine(transform: ops::Affine) -> Affine {
    let [a, b, c, d, e, f] = transform.0;
    Affine::new([a, d, b, e, c, f])
}

/// How a moved selection or placed image is sampled. Like 2.2.13, smooth
/// sampling is dropped where every pixel lands on a whole pixel: turns by a
/// quarter, flips and whole-pixel moves.
pub(crate) fn quality(sampling: Sampling, transform: ops::Affine) -> ImageQuality {
    let [a, b, c, d, e, f] = transform.0;
    let unit = |value: f64| value.abs() == 1.0;
    let square = (unit(a) && b == 0.0 && d == 0.0 && unit(e))
        || (a == 0.0 && unit(b) && unit(d) && e == 0.0);
    match sampling {
        Sampling::Nearest => ImageQuality::Low,
        Sampling::Smooth if square && c.fract() == 0.0 && f.fract() == 0.0 => ImageQuality::Low,
        Sampling::Smooth => ImageQuality::Medium,
    }
}

/// The bounds of `bounds` (left, top, right, bottom) moved by `transform`.
pub(crate) fn moved_bounds(bounds: [f64; 4], transform: Affine) -> [f64; 4] {
    let [left, top, right, bottom] = bounds;
    let corners = [(left, top), (right, top), (left, bottom), (right, bottom)]
        .map(|(x, y)| transform * Point::new(x, y));
    let (xs, ys) = (corners.map(|point| point.x), corners.map(|point| point.y));
    [
        xs.into_iter().fold(f64::INFINITY, f64::min),
        ys.into_iter().fold(f64::INFINITY, f64::min),
        xs.into_iter().fold(f64::NEG_INFINITY, f64::max),
        ys.into_iter().fold(f64::NEG_INFINITY, f64::max),
    ]
}

/// `dabs` taken by `here` into `placed`, in pixels of a target of `size`,
/// with the top left and size of the pixels they can paint there.
fn placed(
    dabs: &[Dab],
    here: Affine,
    size: [u16; 2],
    placed: &mut Vec<Dab>,
) -> Option<([u16; 2], [u16; 2])> {
    // Layers are drawn scaled and moved, never turned.
    let [scale, _, _, _, dx, dy] = here.as_coeffs();
    placed.clear();
    placed.extend(dabs.iter().map(|dab| Dab {
        center: [dab.center[0] * scale + dx, dab.center[1] * scale + dy],
        diameter: dab.diameter * scale,
        ..*dab
    }));
    let [left, top, right, bottom] = dab::bounds(placed);
    let [width, height] = size.map(f64::from);
    let left = left.floor().clamp(0.0, width);
    let top = top.floor().clamp(0.0, height);
    let right = right.ceil().clamp(0.0, width);
    let bottom = bottom.ceil().clamp(0.0, height);
    if right <= left || bottom <= top {
        return None;
    }
    for dab in placed.iter_mut() {
        dab.center = [dab.center[0] - left, dab.center[1] - top];
    }
    Some((
        [left as u16, top as u16],
        [(right - left) as u16, (bottom - top) as u16],
    ))
}

/// Bytes of the buffer the stroke of `dabs` is painted into.
fn dab_bytes(dabs: &[Dab], here: Affine, size: [u16; 2]) -> usize {
    if dabs.is_empty() {
        return 0;
    }
    let [scale, _, _, _, dx, dy] = here.as_coeffs();
    let [left, top, right, bottom] = dab::bounds(dabs);
    let [width, height] = size.map(f64::from);
    let wide =
        ((right * scale + dx).ceil().min(width) - (left * scale + dx).floor().max(0.0)).max(0.0);
    let tall =
        ((bottom * scale + dy).ceil().min(height) - (top * scale + dy).floor().max(0.0)).max(0.0);
    (wide * tall) as usize * 4
}

/// Where the steps that add pixels reach, in document pixels. Erasing and
/// clearing only take away.
fn step_bounds(steps: &[Step<'_>], out: &mut Vec<[f64; 4]>) {
    for step in steps {
        match step {
            Step::Draw {
                stroke,
                pen,
                erase: false,
                ..
            } => out.push(stroke::bounds(&stroke.points, pen)),
            Step::Fill { ready, .. } => {
                out.extend(ready.bounds.map(|bounds| bounds.map(f64::from)))
            }
            Step::Gradient { size, clip, .. } => {
                out.extend(gradient_bounds(
                    *size,
                    clip.as_ref().map(|clip| clip.bounds),
                ));
            }
            Step::Image {
                image, transform, ..
            } => out.push(moved_bounds(
                [
                    0.0,
                    0.0,
                    f64::from(image.width()),
                    f64::from(image.height()),
                ],
                *transform,
            )),
            Step::Move {
                ready, transform, ..
            } => out.extend(
                ready
                    .bounds
                    .map(|bounds| moved_bounds(bounds.map(f64::from), *transform)),
            ),
            Step::FreeMove { corners, .. } => {
                out.push(ops::quad_bounds(*corners));
            }
            Step::Blend { stroke, pen, .. } => {
                out.push(crate::blend_stroke::bounds(&stroke.points, pen));
            }
            Step::Section { steps, .. } => step_bounds(steps, out),
            Step::FillWhite([w, h]) => {
                out.push([0.0, 0.0, f64::from(*w), f64::from(*h)]);
            }
            Step::Canvas(reframe) => carry_all(out, reframe),
            _ => {}
        }
    }
}

/// Conservative layer-local extent across all frames, including moving fills.
pub fn paint_reach(document: &Document, paint: &ops::PaintLayer) -> Option<[u32; 4]> {
    paint_bounds(document, paint)
        .into_iter()
        .filter_map(|rect| crate::compose::clamp(rect, document.canvas))
        .reduce(crate::compose::union_rect)
}

fn paint_bounds(document: &Document, paint: &ops::PaintLayer) -> Vec<[f64; 4]> {
    let mut bounds = Vec::new();
    let mut size = paint.initial_size;
    op_bounds(
        &paint.ops,
        document,
        paint.wobble.unwrap_or(document.wobble),
        &mut size,
        &mut bounds,
    );
    bounds
}

fn mask_bounds(document: &Document, mask: &LayerMask) -> Vec<[f64; 4]> {
    let mut bounds = Vec::new();
    let mut size = mask.initial_size;
    // The initial white fill undergoes the same canvas changes as the ink.
    if mask.reveal_all {
        let [w, h] = size.map(f64::from);
        bounds.push([0.0, 0.0, w, h]);
    }
    op_bounds(
        &mask.ops,
        document,
        document.wobble.for_mask(),
        &mut size,
        &mut bounds,
    );
    bounds
}

/// Where `ops` may add pixels, from stroke bounds and mask bounds alone,
/// without reading mask bits; a fill may cover less.
fn op_bounds(
    ops: &[Op],
    document: &Document,
    wobble: Wobble,
    size: &mut [u32; 2],
    out: &mut Vec<[f64; 4]>,
) {
    let store = &document.store;
    for op in ops {
        match op {
            Op::Paint { stroke, .. } => {
                if let Some(stroke) = store.strokes.get(stroke) {
                    out.push(stroke::bounds(
                        &stroke.points,
                        &Pen::new(stroke, wobble, document.frames),
                    ));
                }
            }
            Op::Fill {
                coverage,
                antialias,
                clip,
                follow,
                ..
            } => {
                if matches!(
                    follow,
                    Some(
                        ugu_core::ops::FillMotion::Marked
                            | ugu_core::ops::FillMotion::Visible
                            | ugu_core::ops::FillMotion::Sources { .. }
                            | ugu_core::ops::FillMotion::Ranges { .. }
                    )
                ) {
                    out.push([0., 0., f64::from(size[0]), f64::from(size[1])]);
                    continue;
                }
                let edges = |id: &MaskId| {
                    store.masks.get(id).map(|mask| {
                        let [left, top, width, height] = mask.bounds;
                        [left, top, left + width, top + height]
                    })
                };
                let Some(mut bounds) = edges(coverage) else {
                    continue;
                };
                if *antialias {
                    bounds = [bounds[0] - 1, bounds[1] - 1, bounds[2] + 1, bounds[3] + 1];
                }
                if let Some(cut) = clip.as_ref().and_then(edges) {
                    bounds = [
                        bounds[0].max(cut[0]),
                        bounds[1].max(cut[1]),
                        bounds[2].min(cut[2]),
                        bounds[3].min(cut[3]),
                    ];
                }
                if bounds[0] < bounds[2] && bounds[1] < bounds[3] {
                    out.push(bounds.map(f64::from));
                }
            }
            Op::Gradient { clip, .. } => {
                let clip = clip.and_then(|id| store.masks.get(&id)).map(|mask| {
                    let [left, top, width, height] = mask.bounds;
                    Some([left, top, left + width, top + height])
                });
                out.extend(gradient_bounds(*size, clip));
            }
            Op::PlaceImage {
                asset, transform, ..
            } => {
                if let Some(asset) = store.assets.get(asset) {
                    let size = asset.size.map(f64::from);
                    out.push(moved_bounds(
                        [0.0, 0.0, size[0], size[1]],
                        affine(*transform),
                    ));
                }
            }
            Op::TransformSelection {
                mask, transform, ..
            } => {
                if let Some(mask) = store.masks.get(mask) {
                    let [left, top, width, height] = mask.bounds.map(f64::from);
                    out.push(moved_bounds(
                        [left, top, left + width, top + height],
                        affine(*transform),
                    ));
                }
            }
            Op::FreeTransform { corners, .. } => {
                out.push(ops::quad_bounds(*corners));
            }
            Op::Blend { stroke, .. } => {
                if let Some(stroke) = store.strokes.get(stroke) {
                    out.push(crate::blend_stroke::bounds(
                        &stroke.points,
                        &Pen::new(stroke, wobble, document.frames),
                    ));
                }
            }
            Op::Isolated(section) => op_bounds(
                &section.ops,
                document,
                section.wobble.unwrap_or(document.wobble),
                size,
                out,
            ),
            Op::Crop { .. } | Op::Resample { .. } | Op::OrientCanvas(_) => {
                if let Some(reframe) = Reframe::of(op, *size) {
                    carry_all(out, &reframe);
                    *size = reframe.to;
                }
            }
            _ => {}
        }
    }
}

/// The tiles of `surface` that what lies in `bounds` (document pixels)
/// reaches when drawn at 1/`shrink`, and the rectangle of tiles around them
/// (left, top, right, bottom; empty when none).
fn reach(
    bounds: impl Iterator<Item = [f64; 4]>,
    shrink: u32,
    surface: &TiledSurface,
) -> ([u32; 4], Vec<bool>) {
    let [columns, rows] = surface.grid();
    let mut reached = vec![false; (columns * rows) as usize];
    for bounds in bounds {
        let Some([left, top, right, bottom]) = tiles_reached(bounds, shrink, surface) else {
            continue;
        };
        for row in top..bottom {
            for column in left..right {
                reached[(row * columns + column) as usize] = true;
            }
        }
    }
    let mut span = [u32::MAX, u32::MAX, 0, 0];
    for (index, _) in reached.iter().enumerate().filter(|(_, reached)| **reached) {
        let [column, row] = [index as u32 % columns, index as u32 / columns];
        span = [
            span[0].min(column),
            span[1].min(row),
            span[2].max(column + 1),
            span[3].max(row + 1),
        ];
    }
    (span, reached)
}

/// The tiles of `surface` around what lies in `bounds` (document pixels)
/// drawn at 1/`shrink`, as `reach` takes them: left, top, right and bottom
/// column and row; `None` when it is off the surface.
pub(crate) fn tiles_reached(
    bounds: [f64; 4],
    shrink: u32,
    surface: &TiledSurface,
) -> Option<[u32; 4]> {
    let [columns, rows] = surface.grid();
    let edge = f64::from(surface.edge());
    let size = surface.size().map(f64::from);
    // One more pixel each way for antialiasing.
    let [left, top, right, bottom] = bounds.map(|value| value / f64::from(shrink));
    let from = [(left - 1.0).max(0.0), (top - 1.0).max(0.0)];
    let to = [(right + 1.0).min(size[0]), (bottom + 1.0).min(size[1])];
    if from[0] >= to[0] || from[1] >= to[1] {
        return None;
    }
    let [first_column, first_row] = from.map(|value| (value / edge) as u32);
    Some([
        first_column,
        first_row,
        ((to[0] / edge).ceil() as u32).min(columns),
        ((to[1] / edge).ceil() as u32).min(rows),
    ])
}

/// Bytes the paint and mask surfaces of `plan` take at most when drawn at
/// 1/`shrink` on tiles of `edge` pixels, with the cels other frames show,
/// which are kept for them.
pub fn surface_estimate(document: &Document, plan: &RenderPlan, shrink: u32, edge: u32) -> usize {
    let empty = TiledSurface::new(scaled_size(document.canvas, shrink), edge);
    let bytes = |bounds: Vec<[f64; 4]>, look: Option<outline::Look>| {
        let (span, _) = reach(bounds.into_iter(), shrink, &empty);
        if span[0] >= span[2] {
            return 0;
        }
        let (_, extent) = empty.area(span);
        let own = usize::from(extent[0]) * usize::from(extent[1]) * 4;
        own + look.map_or(0, |look| look.bytes_around(extent, empty.size()))
    };
    let paint = plan
        .layers
        .iter()
        .map(|(id, _)| id)
        .chain(&plan.cels)
        .filter_map(|id| match document.layer(*id).map(|layer| &layer.kind) {
            Some(LayerKind::Paint(paint)) => Some(paint),
            _ => None,
        })
        .map(|paint| {
            bytes(
                paint_bounds(document, paint),
                outline::Look::of(paint, shrink),
            )
        })
        .sum::<usize>();
    let masks = plan
        .masks
        .iter()
        .filter_map(|(id, _)| document.layer(*id)?.mask.as_ref())
        .map(|mask| bytes(mask_bounds(document, mask), None))
        .sum::<usize>();
    paint + masks
}

/// A mask, or a fill's coverage cut to its clip, ready to draw: its pixels
/// as a path and, for an antialiased fill, the pixels just outside it.
pub(crate) struct Ready {
    area: BezPath,
    runs: Runs,
    fringe: Option<BezPath>,
    /// Left, top, right, bottom of both; `None` when they hold no pixel.
    bounds: Option<[i32; 4]>,
    /// Whether `area` is the rectangle of `bounds` alone.
    rectangle: bool,
}

/// What a `Ready` was made from: the address and bounds of each mask's bits.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum MaskKey {
    Area(usize, [i32; 4]),
    Fill {
        coverage: (usize, [i32; 4]),
        clip: Option<(usize, [i32; 4])>,
        antialias: bool,
    },
}

struct Prepared {
    /// Keeps the bits alive, so their address names no other mask.
    _bits: Vec<Arc<[u8]>>,
    ready: Arc<Ready>,
    /// The render it was last used in.
    used: u64,
}

/// Masks made ready to draw, kept from render to render: reading a mask's
/// bits into a path costs milliseconds for a canvas-sized mask, and stored
/// masks never change.
#[derive(Default)]
pub(crate) struct DrawCache {
    prepared: std::sync::Mutex<HashMap<MaskKey, Prepared>>,
    /// Decoded assets and the render each was last used in; `None` when an
    /// asset cannot be decoded, which validation should have kept out.
    images: std::sync::Mutex<HashMap<AssetId, Decoded>>,
    /// Gradients' pixels by what they are drawn from: the gradient, its
    /// canvas and the shrink.
    gradients: std::sync::Mutex<HashMap<GradientKey, Decoded>>,
    /// Buffers left over from drawing layers that move a selection or
    /// resample, for the next such layers, whichever thread draws them,
    /// until `release_scratch`.
    spare: std::sync::Mutex<Vec<Pixmap>>,
    /// How many `spare` keeps: one per layer drawn at once.
    spare_count: usize,
    render: u64,
}

type GradientKey = (ugu_core::gradient::GradientFill, [u32; 2], u32);

struct Decoded {
    image: Option<Arc<Pixmap>>,
    /// The render it was last used in.
    used: u64,
}

fn mask_key(mask: &Mask) -> (usize, [i32; 4]) {
    (mask.bits.as_ptr() as usize, mask.bounds)
}

impl DrawCache {
    fn get(&self, key: MaskKey, bits: &[&Mask], make: impl FnOnce() -> Ready) -> Arc<Ready> {
        let lock = || self.prepared.lock().expect("no panic while holding it");
        if let Some(prepared) = lock().get_mut(&key) {
            prepared.used = self.render;
            return prepared.ready.clone();
        }
        // Made without the lock, so other layers are not held up.
        let ready = Arc::new(make());
        let prepared = Prepared {
            _bits: bits.iter().map(|mask| mask.bits.clone()).collect(),
            ready: ready.clone(),
            used: self.render,
        };
        lock().insert(key, prepared);
        ready
    }

    fn area(&self, mask: &Mask) -> Arc<Ready> {
        self.get(
            MaskKey::Area(mask_key(mask).0, mask.bounds),
            &[mask],
            || {
                let runs = Runs::from_mask(mask);
                Ready {
                    area: runs.path(),
                    fringe: None,
                    bounds: runs.bounds(),
                    rectangle: runs.is_rectangle(),
                    runs,
                }
            },
        )
    }

    fn fill(&self, coverage: &Mask, clip: Option<&Mask>, antialias: bool) -> Arc<Ready> {
        let key = MaskKey::Fill {
            coverage: mask_key(coverage),
            clip: clip.map(mask_key),
            antialias,
        };
        let bits: Vec<&Mask> = std::iter::once(coverage).chain(clip).collect();
        self.get(key, &bits, || {
            let (area, fringe) = Runs::fill(coverage, clip, antialias);
            let bounds = [area.bounds(), fringe.as_ref().and_then(Runs::bounds)]
                .into_iter()
                .flatten()
                .reduce(|[l, t, r, b], [l2, t2, r2, b2]| {
                    [l.min(l2), t.min(t2), r.max(r2), b.max(b2)]
                });
            Ready {
                area: area.path(),
                runs: area,
                fringe: fringe.map(|fringe| fringe.path()),
                bounds,
                rectangle: false,
            }
        })
    }

    /// `asset`'s pixels; an asset never changes once stored, so its id names
    /// them.
    fn image(&self, id: AssetId, asset: &ugu_core::store::Asset) -> Option<Arc<Pixmap>> {
        let lock = || self.images.lock().expect("no panic while holding it");
        if let Some(decoded) = lock().get_mut(&id) {
            decoded.used = self.render;
            return decoded.image.clone();
        }
        let image = match crate::image::decode(asset) {
            Ok(pixmap) => Some(Arc::new(pixmap)),
            Err(error) => {
                tracing::warn!(%error, "an image is left out");
                None
            }
        };
        let decoded = Decoded {
            image: image.clone(),
            used: self.render,
        };
        lock().insert(id, decoded);
        image
    }

    /// `fill`'s pixels over a canvas of `size` drawn at 1/`shrink`, worked
    /// out on up to `threads` threads the first time.
    fn gradient(
        &self,
        fill: &ugu_core::gradient::GradientFill,
        size: [u32; 2],
        shrink: u32,
        threads: usize,
    ) -> Arc<Pixmap> {
        let lock = || self.gradients.lock().expect("no panic while holding it");
        let key = (fill.clone(), size, shrink);
        if let Some(made) = lock().get_mut(&key) {
            made.used = self.render;
            return made.image.clone().expect("a gradient always draws");
        }
        let [width, height] = scaled_size(size, shrink);
        let mut pixmap = Pixmap::new(width as u16, height as u16);
        for (to, [r, g, b, a]) in
            pixmap
                .data_mut()
                .iter_mut()
                .zip(fill.pixels([width, height], shrink, threads))
        {
            *to = vello_cpu::color::PremulRgba8 { r, g, b, a };
        }
        let image = Arc::new(pixmap);
        let made = Decoded {
            image: Some(image.clone()),
            used: self.render,
        };
        lock().insert(key, made);
        image
    }

    fn take_spare(&self, size: [u16; 2]) -> Option<Pixmap> {
        let mut spare = self.spare.lock().expect("no panic while holding it");
        let index = spare
            .iter()
            .position(|buffer| [buffer.width(), buffer.height()] == size)?;
        Some(spare.swap_remove(index))
    }

    fn keep_spare(&self, pixmap: Pixmap) {
        let mut spare = self.spare.lock().expect("no panic while holding it");
        spare.push(pixmap);
        if spare.len() > self.spare_count {
            spare.remove(0);
        }
    }

    /// Starts a render, letting go of what the one before did not use.
    fn next_render(&mut self) {
        self.render += 1;
        let render = self.render;
        self.prepared
            .get_mut()
            .expect("no panic while holding it")
            .retain(|_, prepared| prepared.used + 1 >= render);
        self.images
            .get_mut()
            .expect("no panic while holding it")
            .retain(|_, decoded| decoded.used + 1 >= render);
        self.gradients
            .get_mut()
            .expect("no panic while holding it")
            .retain(|_, made| made.used + 1 >= render);
    }
}

/// How many layers fewer than the threads are drawn at a time: best or
/// within a few percent of it on 4 to 23 threads for fixtures 2, 3 and 5.
const AT_ONCE: usize = 4;

/// Whether drawing `ops` stops and starts again over what it drew before.
fn draws_in_runs(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::AlphaLock(true)
        | Op::TransformSelection { .. }
        | Op::FreeTransform { .. }
        | Op::Blend { .. }
        | Op::Resample { .. }
        | Op::OrientCanvas(_) => true,
        Op::Isolated(section) => draws_in_runs(&section.ops),
        _ => false,
    })
}

fn collect<'a>(
    ops: &'a [Op],
    document: &'a Document,
    masks: &DrawCache,
    ink: Option<crate::follow::Ink<'_>>,
    default_wobble: Wobble,
    size: &mut [u32; 2],
    steps: &mut Vec<Step<'a>>,
) {
    let store = &document.store;
    let mut locked = false;
    for (index, op) in ops.iter().enumerate() {
        let start = steps.len();
        match op {
            Op::AlphaLock(enabled) => locked = *enabled,
            Op::Paint { stroke, clip } | Op::Erase { stroke, clip } => {
                let Some(stroke) = store.strokes.get(stroke) else {
                    continue;
                };
                // A missing mask cuts nothing away; validation keeps it from
                // happening.
                let clip = clip
                    .and_then(|id| store.masks.get(&id))
                    .map(|mask| masks.area(mask));
                steps.push(Step::Draw {
                    stroke,
                    pen: Pen::new(
                        stroke,
                        ink.map_or(Wobble::classic(0.0), |ink| ink.wobble),
                        document.frames,
                    ),
                    erase: matches!(op, Op::Erase { .. }),
                    tip: dab::stored_tip(&stroke.brush, &store.assets),
                    clip,
                });
            }
            Op::Fill {
                coverage,
                color,
                antialias,
                clip,
                behind,
                pattern,
                follow,
            } => {
                let Some(coverage) = store.masks.get(coverage) else {
                    continue;
                };
                let moving = match (ink, follow) {
                    (Some(ink), Some(kind)) => {
                        ink.coverage(document, ops, index, kind, coverage, *size)
                    }
                    _ => None,
                };
                let coverage = match &moving {
                    Some(Some(area)) => area.mask(),
                    Some(None) => continue,
                    None => coverage,
                };
                let clip = clip.and_then(|id| store.masks.get(&id));
                let ready = masks.fill(coverage, clip, *antialias);
                if ready.bounds.is_some() {
                    steps.push(Step::Fill {
                        color: color.0,
                        ready,
                        behind: *behind && !locked,
                        pattern: *pattern,
                    });
                }
            }
            Op::ClearSelection { mask } => {
                let Some(mask) = store.masks.get(mask) else {
                    continue;
                };
                let ready = masks.area(mask);
                if ready.bounds.is_some() {
                    steps.push(Step::Clear { ready });
                }
            }
            Op::Gradient { fill, clip } => {
                let clip = clip
                    .and_then(|id| store.masks.get(&id))
                    .map(|mask| masks.area(mask));
                if clip.as_ref().is_none_or(|clip| clip.bounds.is_some()) {
                    steps.push(Step::Gradient {
                        fill,
                        size: *size,
                        clip,
                    });
                }
            }
            Op::PlaceImage {
                asset,
                transform,
                sampling,
            } => {
                let image = store
                    .assets
                    .get(asset)
                    .and_then(|stored| masks.image(*asset, stored));
                if let Some(image) = image {
                    steps.push(Step::Image {
                        image,
                        wobble: ink
                            .map(|ink| ink.wobble)
                            .filter(|w| w.image.is_some() && w.amount > 0.),
                        transform: affine(*transform),
                        quality: quality(*sampling, *transform),
                    });
                }
            }
            Op::TransformSelection {
                mask,
                transform,
                sampling,
                keep_source,
            } => {
                let Some(mask) = store.masks.get(mask) else {
                    continue;
                };
                let ready = masks.area(mask);
                if ready.bounds.is_some() {
                    steps.push(Step::Move {
                        ready,
                        transform: affine(*transform),
                        quality: quality(*sampling, *transform),
                        keep_source: *keep_source,
                    });
                }
            }
            Op::FreeTransform {
                mask,
                corners,
                sampling,
                keep_source,
            } => {
                if let Some(mask) = store.masks.get(mask) {
                    steps.push(Step::FreeMove {
                        mask,
                        corners: *corners,
                        sampling: *sampling,
                        keep_source: *keep_source,
                    });
                }
            }
            Op::Blend {
                stroke,
                clip,
                mode,
                strength,
                stretch,
            } => {
                let Some(stroke) = store.strokes.get(stroke) else {
                    continue;
                };
                let clip = clip.and_then(|id| store.masks.get(&id));
                steps.push(Step::Blend {
                    alpha_locked: locked,
                    stroke,
                    pen: Pen::new(
                        stroke,
                        ink.map_or(Wobble::classic(0.0), |ink| ink.wobble),
                        document.frames,
                    ),
                    clip,
                    mode: *mode,
                    strength: *strength,
                    stretch: *stretch,
                });
            }
            Op::Isolated(section) => {
                let ink = ink.map(|ink| crate::follow::Ink {
                    wobble: section.wobble.unwrap_or(default_wobble),
                    ..ink
                });
                if draws_in_runs(&section.ops) {
                    let mut inner = Vec::new();
                    collect(
                        &section.ops,
                        document,
                        masks,
                        ink,
                        default_wobble,
                        size,
                        &mut inner,
                    );
                    steps.push(Step::Section {
                        steps: inner,
                        opacity: section.opacity,
                    });
                } else {
                    steps.push(Step::Push(section.opacity));
                    collect(
                        &section.ops,
                        document,
                        masks,
                        ink,
                        default_wobble,
                        size,
                        steps,
                    );
                    steps.push(Step::Pop);
                }
            }
            Op::Crop { .. } | Op::Resample { .. } | Op::OrientCanvas(_) => {
                if let Some(reframe) = Reframe::of(op, *size) {
                    *size = reframe.to;
                    steps.push(Step::Canvas(reframe));
                }
            }
        }
        if locked
            && steps.len() > start
            && matches!(op, Op::Paint { .. } | Op::Fill { .. } | Op::Gradient { .. })
        {
            // Consecutive locked operations share a transparent run.
            if start > 0 && matches!(steps[start - 1], Step::Alpha(false)) {
                steps.remove(start - 1);
            } else {
                steps.insert(start, Step::Alpha(true));
            }
            steps.push(Step::Alpha(false));
        }
    }
}

/// `cells` as rectangles in document pixels: a run and the same run on the
/// rows under it are one, since the rasteriser's work grows with the edges.
fn pixel_path(cells: &pixel::Cells, path: &mut BezPath) {
    path.truncate(0);
    let mut rect = |[from, to]: [i32; 2], top: i32, bottom: i32| {
        let [from, to, top, bottom] = [from, to, top, bottom].map(f64::from);
        path.move_to((from, top));
        path.line_to((to, top));
        path.line_to((to, bottom));
        path.line_to((from, bottom));
        path.close_path();
    };
    // The previous row's runs, each with the row its rectangle began on.
    let mut open: Vec<([i32; 2], i32)> = Vec::new();
    let mut next: Vec<([i32; 2], i32)> = Vec::new();
    let mut previous = None;
    for row in cells.runs().chunk_by(|a, b| a[0] == b[0]) {
        let y = row[0][0];
        if previous != Some(y - 1) {
            for (span, top) in open.drain(..) {
                rect(span, top, previous.unwrap_or(y) + 1);
            }
        }
        let mut above = open.iter().copied().peekable();
        for &[_, from, to] in row {
            let span = [from, to];
            while let Some((old, top)) = above.next_if(|(old, _)| *old < span) {
                rect(old, top, y);
            }
            match above.next_if(|(old, _)| *old == span) {
                Some((_, top)) => next.push((span, top)),
                None => next.push((span, y)),
            }
        }
        for (old, top) in above {
            rect(old, top, y);
        }
        std::mem::swap(&mut open, &mut next);
        next.clear();
        previous = Some(y);
    }
    if let Some(last) = previous {
        for (span, top) in open {
            rect(span, top, last + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use ugu_core::document::{Group, Layer, LayerId};
    use ugu_core::motion::stepped_pose;
    use ugu_core::ops::{Blend, Motion, MotionStyle, Rgba8, Section, StrokeId, merge_down};
    use ugu_core::store::{Brush, Point};

    const RED: [u8; 4] = [220, 30, 30, 255];
    const BLUE: [u8; 4] = [30, 30, 220, 255];

    fn document() -> Document {
        let mut document = Document::new([96, 48]);
        document.background = Rgba8([0, 0, 0, 0]);
        document
    }

    /// A horizontal line from `from` to `to` at height `y`.
    fn line(
        document: &mut Document,
        from: f32,
        to: f32,
        y: f32,
        color: [u8; 4],
        antialias: bool,
    ) -> StrokeId {
        let id = StrokeId(document.store.strokes.len() as u32);
        let points: Vec<Point> = (0..=20)
            .map(|step| Point {
                x: from + (to - from) * step as f32 / 20.0,
                y,
                pressure: 1.0,
            })
            .collect();
        document.store.strokes.insert(
            id,
            Stroke {
                pattern: None,
                points: Arc::from(points),
                color: Rgba8(color),
                width: 8.0,
                brush: Brush {
                    engine: BrushEngine::Line,
                    opacity: 1.0,
                    hardness: 1.0,
                    antialias,
                    size_dynamics: 0.8,
                    wobble_scale: 1.0,
                    ..Brush::default()
                },
                seed: 0x1234 + u64::from(id.0),
            },
        );
        id
    }

    fn paint_layer(document: &mut Document) -> &mut PaintLayer {
        match &mut document.layers[0].kind {
            LayerKind::Paint(paint) => paint,
            LayerKind::Group(_) | LayerKind::Filter(_) => unreachable!(),
        }
    }

    fn render(document: &Document, frame: i64, threads: u16) -> Pixmap {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        DocumentRenderer::new(threads).render(document, frame, Purpose::Display, &mut pixmap);
        pixmap
    }

    fn at(pixmap: &Pixmap, x: u16, y: u16) -> [u8; 4] {
        let index = (usize::from(y) * usize::from(pixmap.width()) + usize::from(x)) * 4;
        pixmap.data_as_u8_slice()[index..index + 4]
            .try_into()
            .unwrap()
    }

    fn max_difference(a: &Pixmap, b: &Pixmap) -> u8 {
        a.data_as_u8_slice()
            .iter()
            .zip(b.data_as_u8_slice())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap()
    }

    #[test]
    fn an_eraser_reaches_only_what_came_before_it() {
        let mut document = document();
        document.wobble = Wobble::classic(0.0);
        let before = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let eraser = line(&mut document, 8.0, 88.0, 24.0, [0, 0, 0, 255], true);
        let after = line(&mut document, 56.0, 88.0, 24.0, BLUE, true);
        paint_layer(&mut document).ops = vec![
            Op::Paint {
                stroke: before,
                clip: None,
            },
            Op::Erase {
                stroke: eraser,
                clip: None,
            },
            Op::Paint {
                stroke: after,
                clip: None,
            },
        ];
        let result = render(&document, 0, 0);
        assert_eq!(at(&result, 24, 24), [0, 0, 0, 0]);
        assert_eq!(at(&result, 72, 24), BLUE);
    }

    /// Two layers with their own opacity and motion, each with an eraser that
    /// overlaps the other layer's line.
    fn two_layers() -> (Document, PaintLayer, PaintLayer) {
        let mut document = document();
        let lower_line = line(&mut document, 8.0, 88.0, 20.0, RED, true);
        let lower_eraser = line(&mut document, 8.0, 30.0, 26.0, [0, 0, 0, 255], true);
        let upper_line = line(&mut document, 20.0, 80.0, 28.0, BLUE, true);
        let upper_eraser = line(&mut document, 50.0, 70.0, 22.0, [0, 0, 0, 255], true);
        let mut below = paint_layer(&mut document).clone();
        below.ops = vec![
            Op::Paint {
                stroke: lower_line,
                clip: None,
            },
            Op::Erase {
                stroke: lower_eraser,
                clip: None,
            },
        ];
        below.opacity = 0.6;
        let mut above = below.clone();
        above.ops = vec![
            Op::Paint {
                stroke: upper_line,
                clip: None,
            },
            Op::Erase {
                stroke: upper_eraser,
                clip: None,
            },
        ];
        above.opacity = 0.75;
        above.wobble = Some(Wobble::classic(4.0));
        (document, below, above)
    }

    fn with_layers(document: &Document, layers: &[PaintLayer]) -> Document {
        let mut document = document.clone();
        let template = document.layers[0].clone();
        document.layers = layers
            .iter()
            .enumerate()
            .map(|(index, paint)| {
                let mut layer = template.clone();
                layer.id = LayerId(index as u32 + 1);
                layer.kind = LayerKind::Paint(paint.clone());
                layer
            })
            .collect();
        document
    }

    #[test]
    fn merging_keeps_every_frame_and_each_eraser_in_its_own_layer() {
        let (document, below, above) = two_layers();
        let merged = merge_down(&below, &above, ugu_core::ops::MaskId(999), false).unwrap();
        let separate = with_layers(&document, &[below, above]);
        let joined = with_layers(&document, &[merged]);
        for frame in 0..4 {
            let difference =
                max_difference(&render(&separate, frame, 0), &render(&joined, frame, 0));
            // Opacity is applied once per surface either way; only the u8
            // rounding of nested surfaces may differ.
            assert!(difference <= 2, "frame {frame} differs by {difference}");
        }
        // The upper eraser crosses the lower red line without removing it.
        let red = at(&render(&joined, 0, 0), 60, 20);
        assert!(red[0] > 100 && red[3] > 100, "{red:?}");
    }

    #[test]
    fn an_eraser_added_after_a_merge_reaches_both_layers() {
        let (mut document, below, mut above) = two_layers();
        document.wobble = Wobble::classic(0.0);
        above.wobble = None;
        // Covers y 20..28: the lower line's lower half and the upper line's
        // upper half.
        let eraser = line(&mut document, 36.0, 44.0, 24.0, [0, 0, 0, 255], true);
        let mut merged = merge_down(&below, &above, ugu_core::ops::MaskId(999), false).unwrap();
        merged.ops.push(Op::Erase {
            stroke: eraser,
            clip: None,
        });
        let before = render(&with_layers(&document, &[below, above]), 0, 0);
        assert_ne!(at(&before, 40, 21), [0, 0, 0, 0]);
        assert_ne!(at(&before, 40, 26), [0, 0, 0, 0]);
        let result = render(&with_layers(&document, &[merged]), 0, 0);
        assert_eq!(at(&result, 40, 21), [0, 0, 0, 0]);
        assert_eq!(at(&result, 40, 26), [0, 0, 0, 0]);
        assert_ne!(at(&result, 40, 30), [0, 0, 0, 0]);
    }

    #[test]
    fn every_thread_count_draws_the_same_pixels() {
        let (document, below, above) = two_layers();
        let document = with_layers(&document, &[below, above]);
        let single = render(&document, 5, 0);
        for threads in [1, 4, 8] {
            assert!(
                render(&document, 5, threads).data_as_u8_slice() == single.data_as_u8_slice(),
                "{threads} threads differ"
            );
        }
    }

    #[test]
    fn strokes_move_from_frame_to_frame_and_frames_wrap() {
        let (document, below, above) = two_layers();
        let document = with_layers(&document, &[below, above]);
        let first = render(&document, 0, 0);
        assert!(max_difference(&first, &render(&document, 1, 0)) > 0);
        let wrapped = render(&document, i64::from(document.frames), 0);
        assert!(first.data_as_u8_slice() == wrapped.data_as_u8_slice());
    }

    #[test]
    fn stepped_poses_hold_smooth_ones_blend_and_both_break_alike_everywhere() {
        let (document, mut below, above) = two_layers();
        below.wobble = Some(Wobble::classic(0.0));
        for style in [MotionStyle::Stepped, MotionStyle::Smooth] {
            let motion = Motion {
                style,
                poses: 6,
                broken: true,
                break_amount: 0.4,
                break_range: 4.0,
                ..Motion::DEFAULT
            };
            let moving = PaintLayer {
                wobble: Some(Wobble {
                    image: None,
                    amount: 4.0,
                    motion,
                }),
                ..above.clone()
            };
            let under = render(&with_layers(&document, &[below.clone()]), 0, 0);
            let document = with_layers(&document, &[below.clone(), moving]);
            let frames = document.frames;
            let shown: Vec<Pixmap> = (0..frames)
                .map(|frame| render(&document, frame.into(), 0))
                .collect();
            for frame in 0..frames {
                // Some of the broken line shows on every pose.
                assert!(max_difference(&shown[frame as usize], &under) > 0);
                let next = (frame + 1) % frames;
                let same = shown[frame as usize].data_as_u8_slice()
                    == shown[next as usize].data_as_u8_slice();
                let held = style == MotionStyle::Stepped
                    && stepped_pose(frame.into(), frames, 6)
                        == stepped_pose(next.into(), frames, 6);
                assert_eq!(same, held, "{style:?} from frame {frame}");
            }
            let whole = Motion {
                broken: false,
                ..motion
            };
            let unbroken = PaintLayer {
                wobble: Some(Wobble {
                    image: None,
                    amount: 4.0,
                    motion: whole,
                }),
                ..above.clone()
            };
            let unbroken = render(&with_layers(&document, &[below.clone(), unbroken]), 7, 0);
            assert!(max_difference(&unbroken, &shown[7]) > 0);
            for frame in [0, 7] {
                let single = &shown[frame];
                let threads = render(&document, frame as i64, 8);
                assert!(threads.data_as_u8_slice() == single.data_as_u8_slice());
                for edge in [16, 64] {
                    let tiled = render_tiled(&document, frame as i64, edge, 8);
                    assert!(max_difference(&tiled, single) <= 1);
                }
            }
        }
    }

    #[test]
    fn a_pen_without_antialiasing_draws_whole_pixels() {
        let mut document = document();
        let stroke = line(&mut document, 8.0, 88.0, 24.3, RED, false);
        paint_layer(&mut document).ops = vec![Op::Paint { stroke, clip: None }];
        let result = render(&document, 2, 0);
        assert!(
            result
                .data_as_u8_slice()
                .chunks(4)
                .all(|pixel| pixel[3] == 0 || pixel[3] == 255)
        );
    }

    #[test]
    fn a_pixel_stroke_draws_its_pixels_and_nothing_partial_on_every_frame() {
        let mut document = document();
        let id = line(&mut document, 6.3, 80.6, 20.5, RED, false);
        let stroke = document.store.strokes.get_mut(&id).unwrap();
        stroke.brush = ugu_core::brush::find("pixel-pencil").unwrap().brush;
        stroke.width = 3.0;
        let pixel_stroke = stroke.clone();
        paint_layer(&mut document).ops = vec![Op::Paint {
            stroke: id,
            clip: None,
        }];
        paint_layer(&mut document).wobble = Some(Wobble::classic(2.5));
        let wobble = paint_layer(&mut document).wobble.unwrap();
        let mut frames = Vec::new();
        for frame in 0..document.frames {
            let result = render(&document, i64::from(frame), 2);
            let pen = Pen::new(&pixel_stroke, wobble, document.frames);
            let cells = pixel::cells(&pixel_stroke.points, &pen, frame);
            for y in 0..result.height() {
                for x in 0..result.width() {
                    let expected = if cells.contains(i32::from(x), i32::from(y)) {
                        RED
                    } else {
                        [0; 4]
                    };
                    assert_eq!(at(&result, x, y), expected, "frame {frame} at {x}, {y}");
                }
            }
            frames.push(cells);
        }
        assert!(frames.windows(2).any(|pair| pair[0] != pair[1]), "it moves");
    }

    #[test]
    fn hidden_and_reference_layers() {
        let (document, below, above) = two_layers();
        let mut document = with_layers(&document, &[below, above]);
        document.layers[1].visible = false;
        let without_upper = render(&document, 0, 0);
        document.layers[1].visible = true;
        document.layers[1].reference = true;
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut exported = Pixmap::new(width, height);
        DocumentRenderer::new(0).render(&document, 0, Purpose::Export, &mut exported);
        assert!(exported.data_as_u8_slice() == without_upper.data_as_u8_slice());
        assert!(max_difference(&exported, &render(&document, 0, 0)) > 0);
    }

    fn tree_layer(id: u32, ops: Vec<Op>, update: impl FnOnce(&mut PaintLayer)) -> Layer {
        let mut paint = PaintLayer {
            layer_color: None,
            outline: None,
            ops,
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            wobble: Some(Wobble::classic(0.0)),
            initial_size: [96, 48],
            keys: Default::default(),
        };
        update(&mut paint);
        Layer {
            id: LayerId(id),
            name: String::new(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Paint(paint),
        }
    }

    fn tree_group(id: u32, blend: Blend, children: Vec<Layer>) -> Layer {
        Layer {
            id: LayerId(id),
            name: String::new(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Group(ugu_core::document::Group {
                opacity: 1.0,
                blend,
                clip_to_below: false,
                children,
                cels: None,
                keys: Default::default(),
            }),
        }
    }

    fn painting(stroke: StrokeId) -> Vec<Op> {
        vec![Op::Paint { stroke, clip: None }]
    }

    #[test]
    fn a_clipped_layer_shows_only_where_its_base_is() {
        let mut document = document();
        let base = line(&mut document, 8.0, 48.0, 24.0, RED, true);
        let over = line(&mut document, 8.0, 88.0, 24.0, BLUE, true);
        document.layers = vec![
            tree_layer(1, painting(base), |_| {}),
            tree_layer(2, painting(over), |paint| paint.clip_to_below = true),
        ];
        let result = render(&document, 0, 0);
        assert_eq!(at(&result, 24, 24), BLUE);
        assert_eq!(at(&result, 72, 24), [0, 0, 0, 0]);
    }

    #[test]
    fn a_group_keeps_its_blend_modes_inside() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let green = line(&mut document, 8.0, 88.0, 24.0, [30, 220, 30, 255], true);
        let group = |blend| {
            tree_group(
                10,
                blend,
                vec![tree_layer(2, painting(green), |paint| {
                    paint.blend = Blend::Multiply
                })],
            )
        };
        document.layers = vec![tree_layer(1, painting(red), |_| {}), group(Blend::Normal)];
        // Multiplied with the empty group surface, the green stays green.
        assert_eq!(at(&render(&document, 0, 0), 48, 24), [30, 220, 30, 255]);
        document.layers[1] = group(Blend::Multiply);
        let multiplied = at(&render(&document, 0, 0), 48, 24);
        assert!(multiplied[0] < 40 && multiplied[1] < 40, "{multiplied:?}");
    }

    /// Ten layers with erasers, every blend mode, clipping and a group.
    fn many_layers() -> Document {
        let mut document = document();
        let mut layers = Vec::new();
        for index in 0..10u32 {
            let y = 6.0 + index as f32 * 4.0;
            let stroke = line(
                &mut document,
                4.0,
                92.0,
                y,
                [20 * index as u8, 90, 200, 220],
                true,
            );
            let eraser = line(&mut document, 40.0, 50.0, y, [0, 0, 0, 255], true);
            let blend = [
                Blend::Normal,
                Blend::Multiply,
                Blend::Screen,
                Blend::Overlay,
            ][index as usize % 4];
            let ops = vec![
                Op::Paint { stroke, clip: None },
                Op::Erase {
                    stroke: eraser,
                    clip: None,
                },
            ];
            layers.push(tree_layer(index + 1, ops, |paint| {
                paint.blend = blend;
                paint.opacity = 0.7;
                paint.clip_to_below = index % 3 == 2;
                paint.wobble = None;
            }));
        }
        let grouped = layers.split_off(6);
        layers.push(tree_group(20, Blend::Screen, grouped));
        document.layers = layers;
        document
    }

    #[test]
    fn many_layers_draw_the_same_on_any_thread_count() {
        let document = many_layers();
        let single = render(&document, 3, 0);
        for threads in [1, 4, 8, 16] {
            assert!(
                render(&document, 3, threads).data_as_u8_slice() == single.data_as_u8_slice(),
                "{threads} threads differ"
            );
        }
    }

    #[test]
    fn layers_drawn_alone_draw_the_same_as_beside_the_others() {
        let mut document = many_layers();
        let size = document.canvas.map(|edge| edge as i32);
        let all = add_mask(&mut document, [0, 0, size[0], size[1]], |_, _| true);
        let part = add_mask(&mut document, [10, 4, 50, 30], blob);
        for (index, layer) in document.layers.iter_mut().take(4).enumerate() {
            let LayerKind::Paint(paint) = &mut layer.kind else {
                unreachable!()
            };
            let mask = if index % 2 == 0 { all } else { part };
            let shift = 3.37 + index as f64;
            paint.ops.push(moved(
                mask,
                [1.0, 0.0, shift, 0.0, 1.0, 2.71],
                ugu_core::ops::Sampling::Smooth,
                index == 1,
            ));
            paint.ops.push(Op::Paint {
                stroke: StrokeId(0),
                clip: None,
            });
        }
        let single = render(&document, 3, 0);
        for threads in [1, 2, 4, 8, 16] {
            assert!(
                render(&document, 3, threads).data_as_u8_slice() == single.data_as_u8_slice(),
                "{threads} threads differ"
            );
        }
    }

    #[test]
    fn a_move_that_cuts_away_everything_draws_as_one_that_does_not() {
        let base = many_layers();
        let [width, height] = base.canvas.map(|edge| edge as i32);
        let with = |hole: bool| {
            let mut document = base.clone();
            let mask = add_mask(&mut document, [-6, -6, width + 12, height + 12], |x, y| {
                !(hole && x == -3 && y == -3)
            });
            for layer in document.layers.iter_mut().take(3) {
                let LayerKind::Paint(paint) = &mut layer.kind else {
                    unreachable!()
                };
                paint.ops.push(moved(
                    mask,
                    [1.0, 0.0, 5.43, 0.0, 1.0, -2.17],
                    ugu_core::ops::Sampling::Smooth,
                    false,
                ));
                paint.ops.push(Op::Paint {
                    stroke: StrokeId(0),
                    clip: None,
                });
            }
            document
        };
        let (cut, kept) = (with(false), with(true));
        for shrink in [1, 2, 4] {
            let draw = |document: &Document| {
                let plan = RenderPlan::new(document, Purpose::Display, 0);
                let [width, height] = scaled_size(document.canvas, shrink).map(|edge| edge as u16);
                let mut pixmap = Pixmap::new(width, height);
                DocumentRenderer::new(4).render_scaled(
                    document,
                    &plan,
                    2,
                    None,
                    shrink,
                    &mut pixmap,
                );
                pixmap
            };
            assert!(
                draw(&cut).data_as_u8_slice() == draw(&kept).data_as_u8_slice(),
                "1/{shrink} differs"
            );
        }
    }

    /// Adds a mask of the pixels `inside` picks within `bounds`.
    fn add_mask(
        document: &mut Document,
        bounds: [i32; 4],
        inside: impl Fn(i32, i32) -> bool,
    ) -> ugu_core::ops::MaskId {
        let [left, top, width, height] = bounds;
        let row_bytes = ugu_core::store::Mask::row_bytes(width);
        let mut bits = vec![0u8; row_bytes * height as usize];
        for row in 0..height {
            for column in 0..width {
                if inside(left + column, top + row) {
                    bits[row as usize * row_bytes + column as usize / 8] |= 0x80 >> (column % 8);
                }
            }
        }
        let id = ugu_core::ops::MaskId(document.store.masks.len() as u32);
        let mask = ugu_core::store::Mask {
            bounds,
            bits: Arc::from(bits),
        };
        document.store.masks.insert(id, mask);
        id
    }

    /// A blob with a hole and a stray column, so that runs start and end
    /// inside strokes.
    fn blob(x: i32, y: i32) -> bool {
        let d = (x - 40) * (x - 40) + (y - 24) * (y - 24);
        (30..300).contains(&d) || x == 70
    }

    fn with_ops(document: &Document, ops: Vec<Op>) -> Document {
        let mut document = document.clone();
        paint_layer(&mut document).ops = ops;
        document
    }

    /// Each pixel of `cut` is `inside`'s where `mask` covers it and
    /// `outside`'s elsewhere, byte for byte.
    fn assert_cut(cut: &Pixmap, inside: &Pixmap, outside: &Pixmap, mask: &ugu_core::store::Mask) {
        for y in 0..cut.height() {
            for x in 0..cut.width() {
                let expected = if mask.contains(i32::from(x), i32::from(y)) {
                    at(inside, x, y)
                } else {
                    at(outside, x, y)
                };
                assert_eq!(at(cut, x, y), expected, "at {x}, {y}");
            }
        }
    }

    #[test]
    fn clipped_strokes_erasers_and_clears_change_only_the_masked_pixels() {
        for antialias in [true, false] {
            let mut document = document();
            let red = line(&mut document, 8.0, 88.0, 24.0, RED, antialias);
            let blue = line(&mut document, 20.0, 76.0, 22.0, BLUE, antialias);
            let mask = add_mask(&mut document, [10, 4, 70, 40], blob);
            let bits = document.store.masks[&mask].clone();
            let paint = |stroke, clip| Op::Paint { stroke, clip };
            let erase = |stroke, clip| Op::Erase { stroke, clip };
            let empty = render(&with_ops(&document, vec![]), 3, 0);
            let painted = render(&with_ops(&document, vec![paint(red, None)]), 3, 0);
            let clipped = render(&with_ops(&document, vec![paint(red, Some(mask))]), 3, 0);
            assert_cut(&clipped, &painted, &empty, &bits);
            let erased = render(
                &with_ops(&document, vec![paint(red, None), erase(blue, None)]),
                3,
                0,
            );
            let erased_inside = render(
                &with_ops(&document, vec![paint(red, None), erase(blue, Some(mask))]),
                3,
                0,
            );
            assert_cut(&erased_inside, &erased, &painted, &bits);
            let cleared = render(
                &with_ops(
                    &document,
                    vec![paint(red, None), Op::ClearSelection { mask }],
                ),
                3,
                0,
            );
            assert_cut(&cleared, &empty, &painted, &bits);
        }
    }

    #[test]
    fn alpha_lock_preserves_every_edge_on_every_frame_even_after_unlock() {
        let mut doc = document();
        let red = line(&mut doc, 8.0, 88.0, 24.0, [220, 30, 30, 120], true);
        let green = line(&mut doc, 2.0, 94.0, 24.0, [0, 255, 0, 180], true);
        let base = Op::Paint {
            stroke: red,
            clip: None,
        };
        let paint = Op::Paint {
            stroke: green,
            clip: None,
        };
        let before = with_ops(&doc, vec![base.clone()]);
        let after = with_ops(
            &doc,
            vec![base, Op::AlphaLock(true), paint, Op::AlphaLock(false)],
        );
        for frame in 0..4 {
            let a = render(&before, frame, 0);
            let b = render(&after, frame, 0);
            let pixels = |p: &Pixmap| {
                p.data_as_u8_slice()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[3])
                    .collect::<Vec<_>>()
            };
            assert!(pixels(&a).iter().any(|&v| v > 0 && v < 255));
            assert!(pixels(&a) == pixels(&b));
            assert_ne!(a.data_as_u8_slice(), b.data_as_u8_slice());
        }
    }

    fn box_stroke(
        doc: &mut Document,
        [x0, y0, x1, y1]: [f32; 4],
        width: f32,
        color: [u8; 4],
        seed: u64,
    ) -> StrokeId {
        let id = StrokeId(doc.store.strokes.len() as u32 + 1);
        let brush = ugu_core::brush::find("ink-pen").unwrap().brush;
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]];
        let mut points = Vec::new();
        for pair in corners.windows(2) {
            for step in 0..20 {
                let t = step as f32 / 20.0;
                points.push(Point {
                    x: pair[0][0] + (pair[1][0] - pair[0][0]) * t,
                    y: pair[0][1] + (pair[1][1] - pair[0][1]) * t,
                    pressure: 1.0,
                });
            }
        }
        points.push(Point {
            x: x0,
            y: y0,
            pressure: 1.0,
        });
        doc.store.strokes.insert(
            id,
            Stroke {
                points: points.into(),
                color: Rgba8(color),
                width,
                brush,
                seed,
                pattern: None,
            },
        );
        id
    }

    #[test]
    fn merging_down_keeps_moving_visible_fills_attached_in_both_orders() {
        use ugu_core::command;
        use ugu_core::history::History;
        use ugu_core::ops::FillMotion;
        use ugu_core::selection::{Selection, Shape};

        for (ink_above, lower_opacity) in [(true, 1.0), (true, 0.8), (false, 1.0), (false, 0.8)] {
            let mut doc = Document::new([200, 140]);
            doc.wobble = Wobble::classic(8.0);
            let outline = box_stroke(&mut doc, [40., 30., 160., 110.], 4.0, [0, 0, 0, 255], 7);
            let interior =
                Selection::of_shape(&Shape::Rectangle([40., 30.], [160., 110.]), [200, 140])
                    .unwrap();
            let mask = MaskId(1);
            doc.store.masks.insert(mask, interior.mask().clone());
            let fill_op = Op::Fill {
                follow: Some(FillMotion::Visible),
                pattern: None,
                coverage: mask,
                color: Rgba8([0, 90, 220, 255]),
                antialias: false,
                clip: None,
                behind: false,
            };
            let paint_op = Op::Paint {
                stroke: outline,
                clip: None,
            };
            let (lower_op, upper_op) = if ink_above {
                (fill_op, paint_op)
            } else {
                (paint_op, fill_op)
            };
            if let LayerKind::Paint(lower) = &mut doc.layers[0].kind {
                lower.opacity = lower_opacity;
                lower.ops.push(lower_op);
            }
            let mut history = History::new(doc, false);
            let (upper_id, changes) =
                command::add_paint_layer(history.document(), None, 1, "Upper".into());
            history.edit("Add", |_| changes).unwrap();
            history
                .edit("Op", |_| {
                    vec![ugu_core::edit::Change::InsertOp {
                        layer: upper_id,
                        index: 0,
                        op: upper_op,
                    }]
                })
                .unwrap();
            let before_frames: Vec<_> = (0..6)
                .map(|frame| render(history.document(), frame, 0))
                .collect();
            history
                .edit("Merge", |doc| command::merge_down(doc, upper_id).unwrap())
                .unwrap();
            for (frame, before) in before_frames.iter().enumerate() {
                let after = render(history.document(), frame as i64, 0);
                let diff = before
                    .data_as_u8_slice()
                    .iter()
                    .zip(after.data_as_u8_slice())
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(
                    diff <= 2,
                    "ink_above={ink_above} lower_opacity={lower_opacity} frame={frame}: diff {diff}"
                );
            }
        }
    }

    #[test]
    #[ignore = "manual playback benchmark"]
    fn bench_moving_fills() {
        time_grid(fill_grid());
    }

    fn fill_grid() -> Document {
        use ugu_core::selection::{Selection, Shape};
        let mut doc = Document::new([768, 576]);
        doc.wobble = Wobble::classic(6.);
        let mut fills = Vec::new();
        for i in 0..48 {
            let x = (i % 8) as f32 * 96. + 12.;
            let y = (i / 8) as f32 * 96. + 12.;
            for (j, (dx, dy, w)) in [
                (0., 0., 72.),
                (12., 12., 12.),
                (42., 12., 12.),
                (24., 42., 16.),
            ]
            .into_iter()
            .enumerate()
            {
                let id = box_stroke(
                    &mut doc,
                    [x + dx, y + dy, x + dx + w, y + dy + w],
                    4.,
                    [0, 0, 0, 255],
                    u64::from(i) * 4 + j as u64,
                );
                paint_layer(&mut doc).ops.push(paint(id));
            }
            let mask = MaskId(i + 1);
            let area = Selection::of_shape(
                &Shape::Rectangle([x, y].map(f64::from), [x + 72., y + 72.].map(f64::from)),
                doc.canvas,
            )
            .unwrap();
            doc.store.masks.insert(mask, area.mask().clone());
            fills.push(Op::Fill {
                coverage: mask,
                follow: Some(ugu_core::ops::FillMotion::Current),
                antialias: false,
                color: Rgba8(BLUE),
                clip: None,
                pattern: None,
                behind: true,
            });
        }
        paint_layer(&mut doc).ops.extend(fills);
        doc
    }

    #[test]
    #[ignore = "manual size and playback benchmark"]
    fn bench_layered_fills() {
        use std::io::Cursor;
        use ugu_core::ops::{Affine, FillMotion, Sampling};
        for edits in [false, true] {
            let mut doc = fill_grid();
            let ops = std::mem::take(&mut paint_layer(&mut doc).ops);
            for (i, group) in ops[..192].chunks(32).enumerate() {
                let mut layer = doc.layers[0].clone();
                layer.id = LayerId(i as u32 + 2);
                let LayerKind::Paint(p) = &mut layer.kind else {
                    unreachable!()
                };
                p.ops = group.to_vec();
                if edits {
                    for j in 0..3 {
                        let mask = MaskId((i * 8 + j + 1) as u32);
                        p.ops.push(Op::Erase {
                            stroke: StrokeId((i * 32 + j * 4 + 2) as u32),
                            clip: None,
                        });
                        p.ops.push(Op::TransformSelection {
                            mask,
                            transform: Affine::translation(3., 0.),
                            sampling: Sampling::Nearest,
                            keep_source: true,
                        });
                    }
                }
                doc.layers.push(layer);
            }
            let mut history = ugu_core::history::History::new(doc, false);
            for i in 1..=48 {
                history
                    .edit("Fill", |doc| {
                        ugu_core::command::fill_with_motion(
                            doc,
                            LayerId(1),
                            MaskId(i),
                            Rgba8(BLUE),
                            false,
                            None,
                            false,
                            None,
                            Some(FillMotion::Visible),
                            0,
                        )
                    })
                    .unwrap();
            }
            let doc = history.document();
            let bytes = ugu_io::write::write(doc, [1; 16], Cursor::new(Vec::new()))
                .unwrap()
                .into_inner();
            println!("edits={edits} bytes={}", bytes.len());
            let saved = ugu_io::read::read(Cursor::new(bytes)).unwrap().0;
            assert_eq!(&saved, doc);
            time_grid(saved);
        }
    }

    fn time_grid(doc: Document) {
        let mut renderer = DocumentRenderer::new(8);
        let mut out = Pixmap::new(768, 576);
        let mut times = Vec::new();
        for run in 0..6 {
            let start = std::time::Instant::now();
            for frame in 0..12 {
                renderer.render(&doc, frame, Purpose::Display, &mut out);
            }
            if run > 0 {
                times.push(start.elapsed().as_secs_f64() * 1000. / 12.);
            }
        }
        let hash = out
            .data_as_u8_slice()
            .iter()
            .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(*b)));
        println!("ms/frame {times:?} hash {hash:x}");
    }

    #[test]
    fn duplicated_group_follows_its_own_ink_after_reopening() {
        use ugu_core::command;
        let mut history = visible_fill_with_ink();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        let original = history.document().clone();
        let (group, changes) =
            command::wrap_layers_in_group(&original, &[LayerId(1), LayerId(2)], "original".into())
                .unwrap();
        history.edit("group", |_| changes).unwrap();
        let (_, changes) =
            command::duplicate_layer(history.document(), group, "copy".into()).unwrap();
        history.edit("duplicate", |_| changes).unwrap();
        history
            .edit("hide original", |doc| {
                command::update_layer(doc, group, |l| l.visible = false).unwrap()
            })
            .unwrap();
        let bytes = ugu_io::write::write(
            history.document(),
            [1; 16],
            std::io::Cursor::new(Vec::new()),
        )
        .unwrap();
        let reopened = ugu_io::read::read(std::io::Cursor::new(bytes.into_inner()))
            .unwrap()
            .0;
        for frame in 0..6 {
            let expected = render(&original, frame, 0);
            assert_eq!(max_difference(&expected, &render(&reopened, frame, 0)), 0);
        }
    }

    #[test]
    fn regression_fill_tracks_free_warp_and_respects_keep_source() {
        use ugu_core::selection::{Selection, Shape};
        for keep in [true, false] {
            for (x, moves) in [(20., keep), (34., true), (80., true)] {
                let mut history = visible_fill_with_ink();
                history
                    .edit("warp", |doc| {
                        let area = Selection::of_shape(
                            &Shape::Rectangle([10., 5.], [26., 75.]),
                            doc.canvas,
                        )
                        .unwrap();
                        let mask = MaskId(2);
                        let mut changes = vec![ugu_core::edit::Change::InsertMask(
                            mask,
                            area.mask().clone(),
                        )];
                        changes.extend(ugu_core::command::free_transform_selection(
                            doc,
                            LayerId(2),
                            mask,
                            [[24., 5.], [40., 5.], [41., 75.], [23., 75.]],
                            ugu_core::ops::Sampling::Nearest,
                            keep,
                        ));
                        changes
                    })
                    .unwrap();
                fill_box(&mut history, [x, 28.], [x + 9., 52.]);
                assert_eq!(fill_changes(history.document()), moves, "{keep} {x}");
                if x == 34. {
                    let doc = history.document().clone();
                    history.undo().unwrap();
                    history.redo().unwrap();
                    assert_eq!(history.document(), &doc);
                    let bytes =
                        ugu_io::write::write(&doc, [1; 16], std::io::Cursor::new(Vec::new()))
                            .unwrap();
                    let saved = ugu_io::read::read(std::io::Cursor::new(bytes.into_inner()))
                        .unwrap()
                        .0;
                    for frame in 0..6 {
                        let display = render(&doc, frame, 0);
                        let mut export = Pixmap::new(100, 80);
                        DocumentRenderer::new(8).render(
                            &saved,
                            frame,
                            Purpose::Export,
                            &mut export,
                        );
                        assert_eq!(max_difference(&display, &export), 0);
                    }
                }
            }
        }
    }

    #[test]
    fn moving_fill_tracks_only_remaining_parts_of_selected_ink() {
        use ugu_core::ops::{Affine, Sampling};
        use ugu_core::selection::{Selection, Shape};
        for keep in [None, Some(false), Some(true)] {
            let mut history = visible_fill_with_ink();
            history
                .edit("Select left edge", |doc| {
                    let mask = MaskId(2);
                    let area =
                        Selection::of_shape(&Shape::Rectangle([10., 5.], [26., 75.]), doc.canvas)
                            .unwrap();
                    let mut changes = vec![ugu_core::edit::Change::InsertMask(
                        mask,
                        area.mask().clone(),
                    )];
                    changes.extend(match keep {
                        None => ugu_core::command::clear_selection(doc, LayerId(2), mask),
                        Some(copy) => ugu_core::command::transform_selection(
                            doc,
                            LayerId(2),
                            mask,
                            Affine::translation(14., 0.),
                            Sampling::Nearest,
                            copy,
                        ),
                    });
                    changes
                })
                .unwrap();
            for (x, moves) in [
                (20., keep == Some(true)),
                (34., keep.is_some()),
                (80., true),
            ] {
                let mut trial = ugu_core::history::History::new(history.document().clone(), false);
                fill_box(&mut trial, [x, 28.], [x + 9., 52.]);
                let doc = trial.document();
                let fixed = with_static_fill(doc);
                let changed = (0..6).any(|frame| {
                    max_difference(&render(doc, frame, 0), &render(&fixed, frame, 0)) > 0
                });
                assert_eq!(changed, moves, "keep={keep:?} x={x}");
            }
        }
    }

    #[test]
    fn moving_fill_stays_local_at_a_gap_and_ignores_stamps() {
        for preset in ["ink-pen", "soft-airbrush", "pixel-spray"] {
            let mut doc = visible_fill_with_ink().document().clone();
            let line = doc.store.strokes.get_mut(&StrokeId(1)).unwrap();
            line.width = 1.;
            line.points = line.points[..61].into();
            line.brush = ugu_core::brush::find(preset).unwrap().brush;
            let mut history = ugu_core::history::History::new(doc, false);
            fill_box(&mut history, [20., 15.], [80., 65.]);
            let doc = history.document();
            let fixed = with_static_fill(doc);
            let mut changed = false;
            for frame in 0..6 {
                let actual = render(doc, frame, 0);
                let still = render(&fixed, frame, 0);
                changed |= max_difference(&actual, &still) > 0;
                for x in 0..35 {
                    assert_eq!(at(&actual, x, 40), at(&still, x, 40), "gap at {x}");
                }
                let mut export = Pixmap::new(100, 80);
                DocumentRenderer::new(8).render(doc, frame, Purpose::Export, &mut export);
                assert_eq!(max_difference(&actual, &export), 0);
            }
            assert_eq!(changed, preset == "ink-pen", "{preset}");
        }
    }

    #[test]
    fn moving_fill_far_from_the_origin_still_follows_ink() {
        let mut doc = visible_fill_with_ink().document().clone();
        let small = box_stroke(&mut doc, [70., 40., 90., 60.], 4., [0, 0, 0, 255], 33);
        let LayerKind::Paint(layer) = &mut doc.layers[1].kind else {
            unreachable!()
        };
        layer.ops = vec![paint(small)];
        let mut history = ugu_core::history::History::new(doc, false);
        fill_box(&mut history, [70., 40.], [90., 60.]);
        let doc = history.document();
        let fixed = with_static_fill(doc);
        assert!(
            (0..6)
                .any(|frame| max_difference(&render(doc, frame, 0), &render(&fixed, frame, 0)) > 0)
        );
    }

    fn fill_changes(doc: &Document) -> bool {
        let fixed = with_static_fill(doc);
        (0..6).any(|frame| max_difference(&render(doc, frame, 0), &render(&fixed, frame, 0)) > 0)
    }

    #[test]
    fn moving_fill_distinguishes_a_later_duplicate_of_its_source() {
        let mut history = visible_fill_with_ink();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        history
            .edit("Copy", |doc| {
                ugu_core::command::duplicate_layer(doc, LayerId(2), "Copy".into())
                    .unwrap()
                    .1
            })
            .unwrap();
        history
            .edit("Hide original", |doc| {
                ugu_core::command::update_layer(doc, LayerId(2), |l| l.visible = false).unwrap()
            })
            .unwrap();
        assert_fill_stays_fixed(history.document());
        let mut saved = ugu_io::write::write(
            history.document(),
            [1; 16],
            std::io::Cursor::new(Vec::new()),
        )
        .unwrap();
        saved.set_position(0);
        assert_fill_stays_fixed(&ugu_io::read::read(saved).unwrap().0);
        history.undo().unwrap();
        assert!(fill_changes(history.document()));
    }

    #[test]
    fn moving_fill_tracks_external_ink_after_merge_and_undo() {
        use ugu_core::command;
        let mut history = visible_fill_with_ink();
        let (_, changes) = command::add_paint_layer(history.document(), None, 1, "Under".into());
        history.edit("Add", |_| changes).unwrap();
        history
            .edit("Other ink", |doc| {
                let mut ink = doc.store.strokes.get(&StrokeId(1)).unwrap().clone();
                ink.seed = 45;
                ink.points = ink
                    .points
                    .iter()
                    .map(|p| Point { x: p.x + 11., ..*p })
                    .collect();
                command::draw(doc, LayerId(3), ink, false, None)
            })
            .unwrap();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        let before = history.document().clone();
        assert!(fill_changes(&before));
        history
            .edit("Merge sources", |doc| {
                command::merge_down(doc, LayerId(2)).unwrap()
            })
            .unwrap();
        for frame in 0..6 {
            assert_eq!(
                max_difference(
                    &render(&before, frame, 0),
                    &render(history.document(), frame, 0)
                ),
                0
            );
        }
        history.undo().unwrap();
        assert_eq!(&before, history.document());
        history.redo().unwrap();
        assert!(fill_changes(history.document()));
    }

    #[test]
    fn moving_fill_follows_repeated_overlapping_copies() {
        use ugu_core::ops::{Affine, Sampling};
        let mut history = visible_fill_with_ink();
        for i in 0..24 {
            history
                .edit("Copy", |doc| {
                    let mask = MaskId(2);
                    let mut changes = Vec::new();
                    if i == 0 {
                        changes.push(ugu_core::edit::Change::InsertMask(
                            mask,
                            ugu_core::selection::Selection::all(doc.canvas)
                                .unwrap()
                                .mask()
                                .clone(),
                        ));
                    }
                    changes.extend(ugu_core::command::transform_selection(
                        doc,
                        LayerId(2),
                        mask,
                        Affine::translation(1., 0.),
                        Sampling::Nearest,
                        true,
                    ));
                    changes
                })
                .unwrap();
        }
        fill_box(&mut history, [44., 30.], [55., 50.]);
        assert!(fill_changes(history.document()));
    }

    #[test]
    fn moving_fill_tracks_only_the_selected_strip_of_a_wide_line() {
        use ugu_core::ops::{Affine, Sampling};
        use ugu_core::selection::{Selection, Shape};
        let mut doc = visible_fill_with_ink().document().clone();
        doc.store.strokes.get_mut(&StrokeId(1)).unwrap().width = 12.;
        let mut history = ugu_core::history::History::new(doc, false);
        history
            .edit("Move edge", |doc| {
                let mask = MaskId(2);
                let area =
                    Selection::of_shape(&Shape::Rectangle([15., 22.], [19., 58.]), doc.canvas)
                        .unwrap();
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    LayerId(2),
                    mask,
                    Affine::translation(24., 0.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        for (x, moves) in [(16., false), (41., true), (22., true), (31., false)] {
            let mut trial = ugu_core::history::History::new(history.document().clone(), false);
            fill_box(&mut trial, [x, 30.], [x + 1., 50.]);
            assert_eq!(fill_changes(trial.document()), moves, "strip x={x}");
        }
    }

    #[test]
    fn moving_fill_obeys_accumulated_translucent_erasing() {
        for passes in [1, 8] {
            let mut history = visible_fill_with_ink();
            for _ in 0..passes {
                history
                    .edit("Fade", |doc| {
                        let mut eraser = doc.store.strokes.get(&StrokeId(1)).unwrap().clone();
                        eraser.width = 24.;
                        eraser.color.0[3] = 192;
                        ugu_core::command::draw(doc, LayerId(2), eraser, true, None)
                    })
                    .unwrap();
            }
            let mut ink = history.document().clone();
            ink.background = Rgba8([0; 4]);
            ink.wobble = Wobble::classic(0.);
            let alpha = at(&render(&ink, 0, 0), 20, 40)[3];
            assert_eq!(alpha, if passes == 1 { 63 } else { 1 });
            fill_box(&mut history, [20., 15.], [80., 65.]);
            assert_eq!(
                fill_changes(history.document()),
                alpha != 0,
                "passes={passes}"
            );
        }
    }

    #[test]
    fn moving_fill_ignores_erased_ink() {
        let mut history = visible_fill_with_ink();
        history
            .edit("Erase", |doc| {
                let mut eraser = doc.store.strokes.get(&StrokeId(1)).unwrap().clone();
                eraser.width = 24.;
                ugu_core::command::draw(doc, LayerId(2), eraser, true, None)
            })
            .unwrap();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        assert_fill_stays_fixed(history.document());
    }

    #[test]
    fn moving_fill_ignores_later_ink_on_another_layer() {
        let mut history = visible_fill_with_ink();
        fill_box(&mut history, [30., 25.], [70., 55.]);
        history
            .edit("Ink", |doc| {
                let mut line = doc.store.strokes.get(&StrokeId(1)).unwrap().clone();
                line.seed = 77;
                line.width = 22.;
                ugu_core::command::draw(doc, LayerId(2), line, false, None)
            })
            .unwrap();
        assert_fill_stays_fixed(history.document());
    }

    fn visible_fill_with_ink() -> ugu_core::history::History {
        use ugu_core::command;
        let mut doc = Document::new([100, 80]);
        doc.wobble = Wobble::classic(8.);
        let stroke = box_stroke(&mut doc, [20., 15., 80., 65.], 4., [0, 0, 0, 255], 23);
        let mut history = ugu_core::history::History::new(doc, false);
        let (layer, changes) = command::add_paint_layer(history.document(), None, 1, "Ink".into());
        history.edit("Add", |_| changes).unwrap();
        history
            .edit("Ink", |_| {
                vec![ugu_core::edit::Change::InsertOp {
                    layer,
                    index: 0,
                    op: Op::Paint { stroke, clip: None },
                }]
            })
            .unwrap();
        history
    }

    fn fill_box(history: &mut ugu_core::history::History, from: [f64; 2], to: [f64; 2]) {
        use ugu_core::selection::{Selection, Shape};
        history
            .edit("Fill", |doc| {
                let area = Selection::of_shape(&Shape::Rectangle(from, to), doc.canvas).unwrap();
                let mask = MaskId(1);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::fill_with_motion(
                    doc,
                    LayerId(1),
                    mask,
                    Rgba8(BLUE),
                    false,
                    None,
                    false,
                    None,
                    Some(ugu_core::ops::FillMotion::Visible),
                    0,
                ));
                changes
            })
            .unwrap();
    }

    #[test]
    fn moving_fill_merges_fixed_layer_positions() {
        use ugu_core::keys::{Ease, Key, Pose};
        for moved in [LayerId(1), LayerId(2)] {
            let mut history = visible_fill_with_ink();
            history
                .edit("Move", |doc| {
                    ugu_core::command::update_layer(doc, moved, |layer| {
                        let LayerKind::Paint(paint) = &mut layer.kind else {
                            unreachable!()
                        };
                        paint.keys.keys.push(Key {
                            frame: 0,
                            pose: Pose {
                                offset: [12., 0.],
                                rotation: 0.,
                                scale: 1.,
                                flip: false,
                                opacity: 1.,
                            },
                            ease: Ease::Hold,
                        });
                    })
                    .unwrap()
                })
                .unwrap();
            let dx = if moved == LayerId(1) { -12. } else { 12. };
            fill_box(&mut history, [20. + dx, 15.], [80. + dx, 65.]);
            let before = history.document().clone();
            history
                .edit("Merge", |doc| {
                    ugu_core::command::merge_down(doc, LayerId(2)).unwrap()
                })
                .unwrap();
            for frame in 0..6 {
                let diff = max_difference(
                    &render(&before, frame, 0),
                    &render(history.document(), frame, 0),
                );
                assert!(diff <= 2, "{moved:?} frame={frame} diff={diff}");
            }
        }
    }

    fn with_static_fill(doc: &Document) -> Document {
        let mut fixed = doc.clone();
        let LayerKind::Paint(layer) = &mut fixed.layers[0].kind else {
            unreachable!()
        };
        let Some(Op::Fill { follow, .. }) = layer.ops.last_mut() else {
            unreachable!()
        };
        *follow = None;
        fixed
    }

    fn assert_fill_stays_fixed(doc: &Document) {
        let fixed = with_static_fill(doc);
        for frame in 0..6 {
            assert_eq!(
                max_difference(&render(doc, frame, 0), &render(&fixed, frame, 0)),
                0,
                "frame={frame}"
            );
        }
    }

    #[test]
    fn moving_fill_tracks_partial_move_after_whole_canvas_move_or_expand() {
        use ugu_core::ops::{Affine, Sampling};
        use ugu_core::selection::{Selection, Shape};

        // 1. Whole-canvas move left, then partial selection move right past the old right margin.
        let mut doc = Document::new([100, 80]);
        doc.wobble = Wobble::classic(8.);
        let stroke = box_stroke(&mut doc, [60., 20., 90., 60.], 4., [0, 0, 0, 255], 31);
        let mut history = ugu_core::history::History::new(doc, false);
        let (ink, changes) =
            ugu_core::command::add_paint_layer(history.document(), None, 1, "Ink".into());
        history.edit("Add", |_| changes).unwrap();
        history
            .edit("Ink", |_| {
                vec![ugu_core::edit::Change::InsertOp {
                    layer: ink,
                    index: 0,
                    op: Op::Paint { stroke, clip: None },
                }]
            })
            .unwrap();
        history
            .edit("Whole", |doc| {
                let all = Selection::all(doc.canvas).unwrap();
                let mask = MaskId(10);
                let mut changes =
                    vec![ugu_core::edit::Change::InsertMask(mask, all.mask().clone())];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    ink,
                    mask,
                    Affine::translation(-40., 0.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        history
            .edit("Partial", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([15., 15.], [55., 65.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(11);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    ink,
                    mask,
                    Affine::translation(45., 0.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        fill_box(&mut history, [65., 20.], [95., 60.]);
        assert!(
            fill_changes(history.document()),
            "partial move after whole-canvas move should keep moving the fill"
        );

        // 2. Expand canvas left, then move a partial selection into the expanded area.
        let mut history = visible_fill_with_ink();
        history
            .edit("Expand", |doc| {
                ugu_core::command::crop_canvas(doc, [40, 0], [140, 80])
            })
            .unwrap();
        history
            .edit("Partial", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([55., 10.], [125., 70.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(12);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    LayerId(2),
                    mask,
                    Affine::translation(-50., 0.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        fill_box(&mut history, [10., 15.], [70., 65.]);
        assert!(
            fill_changes(history.document()),
            "partial move into left-expanded canvas should keep moving the fill"
        );
    }

    #[test]
    fn post_fill_partial_transform_does_not_detach_same_or_merged_moving_fill() {
        use ugu_core::ops::{Affine, Sampling};
        use ugu_core::selection::{Selection, Shape};

        let fill_moves_after = |doc: &Document| {
            let mut fixed = doc.clone();
            let LayerKind::Paint(paint) = &mut fixed.layers[0].kind else {
                unreachable!()
            };
            for op in &mut paint.ops {
                if let Op::Fill { follow, .. } = op {
                    *follow = None;
                }
            }
            (0..6).any(|frame| {
                render(doc, frame, 0).data_as_u8_slice()
                    != render(&fixed, frame, 0).data_as_u8_slice()
            })
        };

        // 1. Same layer: ink, Visible fill, then partial move of both.
        let mut doc = Document::new([100, 140]);
        doc.wobble = Wobble::classic(8.);
        let stroke = box_stroke(&mut doc, [20., 15., 80., 65.], 4., [0, 0, 0, 255], 37);
        let mut history = ugu_core::history::History::new(doc, false);
        history
            .edit("Ink", |_| {
                vec![ugu_core::edit::Change::InsertOp {
                    layer: LayerId(1),
                    index: 0,
                    op: Op::Paint { stroke, clip: None },
                }]
            })
            .unwrap();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        history
            .edit("Move", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([15., 10.], [85., 70.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(10);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    LayerId(1),
                    mask,
                    Affine::translation(0., 60.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        assert!(
            fill_moves_after(history.document()),
            "same-layer fill should keep following ink when both are moved together"
        );

        // 2. Merged layers: fill on layer 1, ink on layer 2, merge down, then partial move.
        let mut doc = Document::new([100, 140]);
        doc.wobble = Wobble::classic(8.);
        let stroke = box_stroke(&mut doc, [20., 15., 80., 65.], 4., [0, 0, 0, 255], 39);
        let mut history = ugu_core::history::History::new(doc, false);
        let (ink, changes) =
            ugu_core::command::add_paint_layer(history.document(), None, 1, "Ink".into());
        history.edit("Add", |_| changes).unwrap();
        history
            .edit("Ink", |_| {
                vec![ugu_core::edit::Change::InsertOp {
                    layer: ink,
                    index: 0,
                    op: Op::Paint { stroke, clip: None },
                }]
            })
            .unwrap();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        history
            .edit("Merge", |doc| {
                ugu_core::command::merge_down(doc, ink).unwrap()
            })
            .unwrap();
        history
            .edit("Move", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([15., 10.], [85., 70.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(11);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    LayerId(1),
                    mask,
                    Affine::translation(0., 60.),
                    Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        assert!(
            fill_moves_after(history.document()),
            "merged fill should keep following ink when both are moved together"
        );
    }

    #[test]
    fn marked_moving_fill_keeps_following_after_reference_is_unmarked() {
        use ugu_core::selection::{Selection, Shape};

        let mut history = visible_fill_with_ink();
        history
            .edit("Mark", |doc| {
                ugu_core::command::update_layer(doc, LayerId(2), |layer| layer.reference = true)
                    .unwrap()
            })
            .unwrap();
        history
            .edit("Fill", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([20., 15.], [80., 65.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(1);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::fill_with_motion(
                    doc,
                    LayerId(1),
                    mask,
                    Rgba8(BLUE),
                    false,
                    None,
                    false,
                    None,
                    Some(ugu_core::ops::FillMotion::Marked),
                    0,
                ));
                changes
            })
            .unwrap();
        history
            .edit("Unmark", |doc| {
                ugu_core::command::update_layer(doc, LayerId(2), |layer| layer.reference = false)
                    .unwrap()
            })
            .unwrap();
        assert!(
            fill_changes(history.document()),
            "unmarking the reference layer should not freeze fills made from it"
        );
    }

    #[test]
    fn moving_fill_ignores_fully_faded_ink_at_the_fill_frame() {
        use ugu_core::document::{Group, Layer};
        use ugu_core::edit::Change;
        use ugu_core::keys::{Ease, Key, Pose};
        use ugu_core::ops::FillMotion;

        for source in ["paint", "group", "clipping base"] {
            let mut doc = visible_fill_with_ink().into_document();
            let area = ugu_core::selection::Selection::all(doc.canvas).unwrap();
            doc.store.masks.insert(MaskId(1), area.mask().clone());
            let mut ink = doc.layers.pop().unwrap();
            ink.reference = true;
            let mut faded = match source {
                "group" => Layer {
                    id: LayerId(3),
                    name: "Group".into(),
                    visible: true,
                    reference: false,
                    locked: false,
                    mask: None,
                    kind: LayerKind::Group(Group {
                        opacity: 1.,
                        blend: Blend::Normal,
                        clip_to_below: false,
                        children: vec![ink],
                        keys: Default::default(),
                        cels: None,
                    }),
                },
                "clipping base" => {
                    let LayerKind::Paint(paint) = &mut ink.kind else {
                        unreachable!()
                    };
                    paint.clip_to_below = true;
                    doc.layers.push(ink);
                    let mut base = doc.layers[0].clone();
                    base.id = LayerId(3);
                    base.reference = true;
                    let LayerKind::Paint(paint) = &mut base.kind else {
                        unreachable!()
                    };
                    paint.ops.push(Op::Fill {
                        coverage: MaskId(1),
                        color: Rgba8(BLUE),
                        antialias: false,
                        clip: None,
                        behind: false,
                        pattern: None,
                        follow: None,
                    });
                    base
                }
                _ => ink,
            };
            for (frame, opacity) in [(0, 1.), (4, 0.)] {
                faded.keys_mut().set(Key {
                    frame,
                    pose: Pose {
                        opacity,
                        ..Pose::REST
                    },
                    ease: Ease::Linear,
                });
            }
            doc.layers.insert(1, faded);
            for mode in [FillMotion::Visible, FillMotion::Marked] {
                for (frame, visible) in [(4, false), (2, true), (0, true)] {
                    let changes = ugu_core::command::fill_with_motion(
                        &doc,
                        LayerId(1),
                        MaskId(1),
                        Rgba8(BLUE),
                        false,
                        None,
                        false,
                        None,
                        Some(mode.clone()),
                        frame,
                    );
                    let [
                        Change::InsertOp {
                            op: Op::Fill { follow, .. },
                            ..
                        },
                    ] = changes.as_slice()
                    else {
                        panic!("expected a fill")
                    };
                    assert_eq!(
                        follow.is_some(),
                        visible,
                        "{source}, {mode:?}, frame {frame}"
                    );
                }
            }
        }
    }

    #[test]
    fn moving_fill_records_only_the_exposed_cel_of_an_animation_folder() {
        use ugu_core::document::Layer;
        use ugu_core::keys::Exposure;
        use ugu_core::selection::{Selection, Shape};

        let mut doc = Document::new([100, 80]);
        doc.wobble = Wobble::classic(8.);
        let stroke = box_stroke(&mut doc, [20., 15., 80., 65.], 4., [0, 0, 0, 255], 41);
        let LayerKind::Paint(empty) = &doc.layers[0].kind else {
            unreachable!()
        };
        let cel1 = Layer {
            id: LayerId(3),
            name: "Cel 1".into(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Paint(empty.clone()),
        };
        let mut cel2_paint = empty.clone();
        cel2_paint.ops.push(Op::Paint { stroke, clip: None });
        let cel2 = Layer {
            id: LayerId(4),
            name: "Cel 2".into(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Paint(cel2_paint),
        };
        let folder = Layer {
            id: LayerId(2),
            name: "Anim".into(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Group(ugu_core::document::Group {
                opacity: 1.,
                blend: Blend::Normal,
                clip_to_below: false,
                children: vec![cel1, cel2],
                keys: Default::default(),
                cels: Some(vec![
                    Exposure {
                        frame: 0,
                        cel: Some(LayerId(3)),
                    },
                    Exposure {
                        frame: 3,
                        cel: Some(LayerId(4)),
                    },
                ]),
            }),
        };
        doc.layers.push(folder);
        let mut history = ugu_core::history::History::new(doc, false);
        history
            .edit("Fill", |doc| {
                let area =
                    Selection::of_shape(&Shape::Rectangle([20., 15.], [80., 65.]), doc.canvas)
                        .unwrap();
                let mask = MaskId(1);
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    area.mask().clone(),
                )];
                changes.extend(ugu_core::command::fill_with_motion(
                    doc,
                    LayerId(1),
                    mask,
                    Rgba8(BLUE),
                    false,
                    None,
                    false,
                    None,
                    Some(ugu_core::ops::FillMotion::Visible),
                    0,
                ));
                changes
            })
            .unwrap();
        let LayerKind::Paint(paint) = &history.document().layers[0].kind else {
            unreachable!()
        };
        let Some(Op::Fill { follow, .. }) = paint.ops.last() else {
            unreachable!()
        };
        assert_eq!(
            *follow, None,
            "unexposed cel 2 should not be recorded into a fill made on frame 0"
        );
    }

    #[test]
    fn moving_fill_ignores_ink_cropped_away_before_expanding() {
        let mut history = visible_fill_with_ink();
        for size in [[10, 80], [100, 80]] {
            history
                .edit("Crop", |doc| {
                    ugu_core::command::crop_canvas(doc, [0, 0], size)
                })
                .unwrap();
        }
        fill_box(&mut history, [20., 15.], [80., 65.]);
        assert_fill_stays_fixed(history.document());
    }

    #[test]
    fn moving_fill_tracks_only_the_retained_side_of_a_crop() {
        let mut history = visible_fill_with_ink();
        for (size, offset) in [([50, 80], [-50, 0]), ([100, 80], [50, 0])] {
            history
                .edit("Crop", |doc| {
                    ugu_core::command::crop_canvas(doc, offset, size)
                })
                .unwrap();
        }
        fill_box(&mut history, [20., 15.], [80., 65.]);
        let fixed = with_static_fill(history.document());
        let mut changed = false;
        for frame in 0..6 {
            let a = render(history.document(), frame, 0);
            let b = render(&fixed, frame, 0);
            for y in 0..80 {
                for x in 0..100 {
                    let differs = at(&a, x, y) != at(&b, x, y);
                    if x < 35 {
                        assert!(!differs, "cropped side moved at {x},{y}");
                    }
                    if x > 65 {
                        changed |= differs;
                    }
                }
            }
        }
        assert!(changed, "retained ink no longer moves the fill");
    }

    #[test]
    fn moving_fill_ignores_collapsed_ink() {
        let mut history = visible_fill_with_ink();
        history
            .edit("Flatten", |doc| {
                let mask = MaskId(2);
                let all = ugu_core::selection::Selection::all(doc.canvas).unwrap();
                let mut changes =
                    vec![ugu_core::edit::Change::InsertMask(mask, all.mask().clone())];
                changes.extend(ugu_core::command::transform_selection(
                    doc,
                    LayerId(2),
                    mask,
                    ugu_core::ops::Affine::scaling_about([0., 1.], [20., 0.]),
                    ugu_core::ops::Sampling::Nearest,
                    false,
                ));
                changes
            })
            .unwrap();
        fill_box(&mut history, [20., 15.], [80., 65.]);
        assert_fill_stays_fixed(history.document());
    }

    #[test]
    fn moving_fill_respects_each_axis_when_resizing() {
        for (size, from, to) in [
            ([100, 320], [27., 100.], [73., 220.]),
            ([400, 80], [120., 22.], [280., 58.]),
        ] {
            let mut history = visible_fill_with_ink();
            history
                .edit("Resize", |doc| {
                    ugu_core::command::resample_image(doc, size, ugu_core::ops::Sampling::Smooth)
                })
                .unwrap();
            fill_box(&mut history, from, to);
            assert_fill_stays_fixed(history.document());
        }
    }

    #[test]
    fn moving_fill_follows_a_key_scaled_line_layer() {
        use ugu_core::command;
        use ugu_core::history::History;
        use ugu_core::keys::{Ease, Key, Keys, Pose};
        use ugu_core::ops::FillMotion;
        use ugu_core::selection::{Selection, Shape};

        // Ink box in local [70..130, 45..95] with 12px width, scaled 3x about
        // canvas center (100, 70) -> document [10..190, -5..145] with 36px width.
        // The inner edge lies 18px inside the centerline, beyond unscaled radius 7px.
        let mut doc = Document::new([200, 140]);
        doc.wobble = Wobble::classic(8.0);
        let outline = box_stroke(&mut doc, [70., 45., 130., 95.], 12.0, [0, 0, 0, 255], 11);
        let interior =
            Selection::of_shape(&Shape::Rectangle([28., 13.], [172., 127.]), [200, 140]).unwrap();
        let mask = MaskId(1);
        doc.store.masks.insert(mask, interior.mask().clone());
        let mut history = History::new(doc, false);
        let (ink_id, changes) = command::add_paint_layer(history.document(), None, 1, "Ink".into());
        history.edit("Add ink", |_| changes).unwrap();
        history
            .edit("Setup", |doc| {
                let mut ink = doc.layer(ink_id).unwrap().clone();
                if let LayerKind::Paint(paint) = &mut ink.kind {
                    paint.ops.push(Op::Paint {
                        stroke: outline,
                        clip: None,
                    });
                    paint.keys = Keys {
                        pivot: [100.0, 70.0],
                        keys: vec![Key {
                            frame: 0,
                            pose: Pose {
                                offset: [0.0, 0.0],
                                rotation: 0.0,
                                scale: 3.0,
                                flip: false,
                                opacity: 1.0,
                            },
                            ease: Ease::Hold,
                        }],
                    };
                }
                let mut fill_layer = doc.layers[0].clone();
                if let LayerKind::Paint(paint) = &mut fill_layer.kind {
                    paint.ops.push(Op::Fill {
                        follow: Some(FillMotion::Visible),
                        pattern: None,
                        coverage: mask,
                        color: Rgba8([0, 90, 220, 255]),
                        antialias: false,
                        clip: None,
                        behind: false,
                    });
                }
                vec![
                    ugu_core::edit::Change::ReplaceLayer(fill_layer),
                    ugu_core::edit::Change::ReplaceLayer(ink),
                ]
            })
            .unwrap();
        let mut fixed = history.document().clone();
        if let LayerKind::Paint(paint) = &mut fixed.layers[0].kind
            && let Op::Fill { follow, .. } = &mut paint.ops[0]
        {
            *follow = None;
        }
        let moved_any = (0..6).any(|frame| {
            render(history.document(), frame, 0).data_as_u8_slice()
                != render(&fixed, frame, 0).data_as_u8_slice()
        });
        assert!(moved_any, "fill should follow the 3x scaled line layer");
    }

    #[test]
    fn moving_fill_follows_ink_across_crop_and_resample() {
        use ugu_core::command;
        use ugu_core::history::History;
        use ugu_core::ops::{FillMotion, Sampling};
        use ugu_core::selection::{Selection, Shape};

        // 1. Same layer: draw ink, crop with offset, then fill with Current.
        let mut doc = Document::new([120, 100]);
        doc.wobble = Wobble::classic(8.0);
        let outline = box_stroke(&mut doc, [20., 20., 100., 80.], 4.0, [0, 0, 0, 255], 19);
        if let LayerKind::Paint(paint) = &mut doc.layers[0].kind {
            paint.ops.push(Op::Paint {
                stroke: outline,
                clip: None,
            });
        }
        let mut history = History::new(doc, false);
        history
            .edit("Crop", |doc| {
                command::crop_canvas(doc, [50, 40], [220, 180])
            })
            .unwrap();
        let shifted =
            Selection::of_shape(&Shape::Rectangle([70., 60.], [150., 120.]), [220, 180]).unwrap();
        let mask = MaskId(1);
        history
            .edit("Fill", |doc| {
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    shifted.mask().clone(),
                )];
                changes.extend(command::fill_with_motion(
                    doc,
                    LayerId(1),
                    mask,
                    Rgba8([0, 90, 220, 255]),
                    false,
                    None,
                    false,
                    None,
                    Some(FillMotion::Current),
                    0,
                ));
                changes
            })
            .unwrap();
        let mut fixed = history.document().clone();
        if let LayerKind::Paint(paint) = &mut fixed.layers[0].kind {
            for op in &mut paint.ops {
                if let Op::Fill { follow, .. } = op {
                    *follow = None;
                }
            }
        }
        assert!(
            (0..6).any(|frame| {
                render(history.document(), frame, 0).data_as_u8_slice()
                    != render(&fixed, frame, 0).data_as_u8_slice()
            }),
            "Current fill after Crop should follow pre-crop ink"
        );

        // 2. Cross layer: draw ink on layer 2, resample 2x, then Visible fill on layer 1.
        let mut doc = Document::new([100, 80]);
        doc.wobble = Wobble::classic(8.0);
        let outline = box_stroke(&mut doc, [20., 15., 80., 65.], 4.0, [0, 0, 0, 255], 23);
        let mut history = History::new(doc, false);
        let (ink_id, changes) = command::add_paint_layer(history.document(), None, 1, "Ink".into());
        history.edit("Add", |_| changes).unwrap();
        history
            .edit("Paint", |_| {
                vec![ugu_core::edit::Change::InsertOp {
                    layer: ink_id,
                    index: 0,
                    op: Op::Paint {
                        stroke: outline,
                        clip: None,
                    },
                }]
            })
            .unwrap();
        history
            .edit("Resample", |doc| {
                command::resample_image(doc, [200, 160], Sampling::Smooth)
            })
            .unwrap();
        let scaled =
            Selection::of_shape(&Shape::Rectangle([40., 30.], [160., 130.]), [200, 160]).unwrap();
        history
            .edit("Fill", |doc| {
                let mut changes = vec![ugu_core::edit::Change::InsertMask(
                    mask,
                    scaled.mask().clone(),
                )];
                changes.extend(command::fill_with_motion(
                    doc,
                    LayerId(1),
                    mask,
                    Rgba8([0, 90, 220, 255]),
                    false,
                    None,
                    false,
                    None,
                    Some(FillMotion::Visible),
                    0,
                ));
                changes
            })
            .unwrap();
        let mut fixed = history.document().clone();
        if let LayerKind::Paint(paint) = &mut fixed.layers[0].kind {
            for op in &mut paint.ops {
                if let Op::Fill { follow, .. } = op {
                    *follow = None;
                }
            }
        }
        assert!(
            (0..6).any(|frame| {
                render(history.document(), frame, 0).data_as_u8_slice()
                    != render(&fixed, frame, 0).data_as_u8_slice()
            }),
            "Visible fill after Resample should follow pre-resample ink"
        );
    }

    #[test]
    fn a_fill_replaces_what_it_covers_and_goes_behind_its_edge() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, [220, 30, 30, 120], true);
        let coverage = add_mask(&mut document, [10, 4, 70, 40], blob);
        let clip = add_mask(&mut document, [0, 0, 96, 30], |_, _| true);
        let half_green = Rgba8([0, 255, 0, 128]);
        let green = crate::compose::premultiplied(half_green.0);
        let under = render(
            &with_ops(
                &document,
                vec![Op::Paint {
                    stroke: red,
                    clip: None,
                }],
            ),
            0,
            0,
        );
        for clip in [None, Some(clip)] {
            let filled = render(
                &with_ops(
                    &document,
                    vec![
                        Op::Paint {
                            stroke: red,
                            clip: None,
                        },
                        Op::Fill {
                            follow: None,
                            pattern: None,
                            coverage,
                            color: half_green,
                            antialias: true,
                            clip,
                            behind: false,
                        },
                    ],
                ),
                0,
                0,
            );
            let mask = &document.store.masks[&coverage];
            let cut = |y: i32| clip.is_none_or(|_| y < 30);
            for y in 0..filled.height() {
                for x in 0..filled.width() {
                    let (cx, cy) = (i32::from(x), i32::from(y));
                    let below = at(&under, x, y);
                    let got = at(&filled, x, y);
                    let next = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .any(|(dx, dy)| mask.contains(cx + dx, cy + dy));
                    if mask.contains(cx, cy) && cut(cy) {
                        assert_eq!(got, green, "covered at {x}, {y}");
                    } else if next && cut(cy) {
                        let keep = 255 - u16::from(below[3]);
                        let expected: [u8; 4] = std::array::from_fn(|c| {
                            below[c] + ((u16::from(green[c]) * keep + 127) / 255) as u8
                        });
                        let off = (0..4).map(|c| got[c].abs_diff(expected[c])).max().unwrap();
                        assert!(off <= 1, "edge at {x}, {y}: {got:?} against {expected:?}");
                    } else {
                        assert_eq!(got, below, "outside at {x}, {y}");
                    }
                }
            }
        }
    }

    /// A clipped stroke, a clipped fill, a clear and a stroke over them.
    fn masked_work() -> (Document, Op) {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let coverage = add_mask(&mut document, [10, 4, 70, 40], blob);
        let clip = add_mask(&mut document, [0, 0, 60, 48], |x, y| (x + y) % 9 != 0);
        let fill = Op::Fill {
            follow: None,
            pattern: None,
            coverage,
            color: Rgba8([0, 160, 90, 200]),
            antialias: true,
            clip: Some(clip),
            behind: false,
        };
        let mixed = with_ops(
            &document,
            vec![
                Op::Paint {
                    stroke: red,
                    clip: Some(clip),
                },
                fill.clone(),
                Op::ClearSelection { mask: clip },
                Op::Paint {
                    stroke: red,
                    clip: None,
                },
            ],
        );
        (mixed, fill)
    }

    #[test]
    fn a_fill_stays_while_strokes_move_and_draws_alike_everywhere() {
        let (mixed, fill) = masked_work();
        let alone = with_ops(&mixed, vec![fill]);
        assert!(render(&alone, 0, 0).data_as_u8_slice() == render(&alone, 1, 0).data_as_u8_slice());
        for frame in [0, 5] {
            let single = render(&mixed, frame, 0);
            assert!(render(&mixed, frame, 8).data_as_u8_slice() == single.data_as_u8_slice());
            for edge in [16, 64, 4096] {
                assert!(max_difference(&render_tiled(&mixed, frame, edge, 8), &single) <= 1);
            }
        }
    }

    /// Adds an image whose straight-alpha pixel at x, y is `pixel(x, y)`.
    fn add_image(
        document: &mut Document,
        size: [u32; 2],
        pixel: impl Fn(u32, u32) -> [u8; 4],
    ) -> ugu_core::ops::AssetId {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, size[0], size[1]);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let data: Vec<u8> = (0..size[1])
            .flat_map(|y| (0..size[0]).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect();
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();
        let id = ugu_core::ops::AssetId([document.store.assets.len() as u8 + 1; 32]);
        let asset = ugu_core::store::Asset {
            size,
            png: Arc::from(bytes),
        };
        document.store.assets.insert(id, asset);
        id
    }

    fn paint(stroke: StrokeId) -> Op {
        Op::Paint { stroke, clip: None }
    }

    fn moved(
        mask: ugu_core::ops::MaskId,
        transform: [f64; 6],
        sampling: ugu_core::ops::Sampling,
        keep_source: bool,
    ) -> Op {
        Op::TransformSelection {
            mask,
            transform: ugu_core::ops::Affine(transform),
            sampling,
            keep_source,
        }
    }

    /// `source` over `target`, premultiplied, as Vello rounds it to within a
    /// level.
    fn over(source: [u8; 4], target: [u8; 4]) -> [u8; 4] {
        let keep = 255 - u16::from(source[3]);
        std::array::from_fn(|c| source[c] + ((u16::from(target[c]) * keep + 127) / 255) as u8)
    }

    fn near(got: [u8; 4], expected: [u8; 4]) -> bool {
        (0..4).all(|c| got[c].abs_diff(expected[c]) <= 1)
    }

    #[test]
    fn drawing_again_from_the_pixels_so_far_changes_nothing() {
        for antialias in [true, false] {
            let mut document = document();
            let red = line(
                &mut document,
                8.0,
                88.0,
                24.0,
                [220, 30, 30, 150],
                antialias,
            );
            let blue = line(&mut document, 20.0, 76.0, 20.0, BLUE, antialias);
            // A corner nothing is drawn in, moved onto itself.
            let corner = add_mask(&mut document, [90, 0, 6, 4], |_, _| true);
            let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
            let nearest = ugu_core::ops::Sampling::Nearest;
            let plain = with_ops(&document, vec![paint(red), paint(blue)]);
            let broken = with_ops(
                &document,
                vec![
                    paint(red),
                    moved(corner, identity, nearest, true),
                    paint(blue),
                ],
            );
            for frame in [0, 3] {
                assert!(
                    render(&broken, frame, 0).data_as_u8_slice()
                        == render(&plain, frame, 0).data_as_u8_slice(),
                    "antialias {antialias}, frame {frame}"
                );
            }
        }
    }

    #[test]
    fn a_moved_selection_moves_each_frames_own_result() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let blue = line(&mut document, 30.0, 60.0, 30.0, [30, 30, 220, 160], true);
        let mask = add_mask(&mut document, [20, 10, 40, 30], |x, y| {
            (x - 40) * (x - 40) + (y - 24) * (y - 24) < 150
        });
        let bits = document.store.masks[&mask].clone();
        let smooth = ugu_core::ops::Sampling::Smooth;
        let still = with_ops(&document, vec![paint(red), paint(blue)]);
        // Whole-pixel moves and a quarter turn about (40, 24): each pixel
        // lands on a whole pixel, so smooth sampling is not used.
        let cases = [
            ([1.0, 0.0, 17.0, 0.0, 1.0, 9.0], false),
            ([1.0, 0.0, -25.0, 0.0, 1.0, 3.0], true),
            ([0.0, -1.0, 64.0, 1.0, 0.0, -16.0], false),
        ];
        for (transform, keep_source) in cases {
            let [a, b, c, d, e, f] = transform;
            let det = a * e - b * d;
            let back = |x: f64, y: f64| {
                let (x, y) = (x - c, y - f);
                ((e * x - b * y) / det, (a * y - d * x) / det)
            };
            let moving = with_ops(
                &document,
                vec![
                    paint(red),
                    paint(blue),
                    moved(mask, transform, smooth, keep_source),
                ],
            );
            let mut frames = Vec::new();
            for frame in [0, 3] {
                let before = render(&still, frame, 0);
                let got = render(&moving, frame, 0);
                for y in 0..got.height() {
                    for x in 0..got.width() {
                        let (cx, cy) = (i32::from(x), i32::from(y));
                        let base = if !keep_source && bits.contains(cx, cy) {
                            [0; 4]
                        } else {
                            at(&before, x, y)
                        };
                        let (sx, sy) = back(f64::from(x) + 0.5, f64::from(y) + 0.5);
                        let (sx, sy) = (sx.floor() as i32, sy.floor() as i32);
                        let inside = (0..i32::from(got.width())).contains(&sx)
                            && (0..i32::from(got.height())).contains(&sy);
                        let source = if inside && bits.contains(sx, sy) {
                            at(&before, sx as u16, sy as u16)
                        } else {
                            [0; 4]
                        };
                        let expected = over(source, base);
                        let pixel = at(&got, x, y);
                        assert!(
                            near(pixel, expected),
                            "{transform:?} frame {frame} at {x}, {y}: {pixel:?} against {expected:?}"
                        );
                    }
                }
                frames.push(got);
            }
            // The strokes moved between the frames, and so did what was cut.
            assert!(max_difference(&frames[0], &frames[1]) > 0);
        }
    }

    #[test]
    fn image_wobble_does_not_distort_an_imported_layer_mask() {
        let mut doc = document();
        let asset = add_image(&mut doc, [96, 48], |x, y| {
            if (x + y) % 7 < 3 { BLUE } else { [0; 4] }
        });
        let mut mask = ugu_core::document::LayerMask::reveal_all(doc.canvas);
        mask.reveal_all = false;
        mask.ops.push(Op::PlaceImage {
            asset,
            transform: ops::Affine::IDENTITY,
            sampling: Sampling::Nearest,
        });
        doc.layers[0].mask = Some(mask.clone());
        doc.wobble.image = Some(Default::default());
        let plan = RenderPlan::new(&doc, Purpose::Display, 0);
        assert!(!plan.has_motion());
        let mut renderer = DocumentRenderer::new(1);
        let a = renderer.draw_mask_alone(&doc, None, 1, &mask);
        let b = renderer.draw_mask_alone(&doc, Some(3), 1, &mask);
        for y in 0..48 {
            assert_eq!(
                a.row(y, 0, 96).collect::<Vec<_>>(),
                b.row(y, 0, 96).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn image_wobble_reuses_only_matching_placements_across_merged_sections() {
        let mut doc = document();
        let asset = add_image(&mut doc, [32, 48], |x, y| {
            if (x + y) % 7 < 3 { BLUE } else { [0; 4] }
        });
        doc.wobble.image = Some(Default::default());
        let place = |x| Op::PlaceImage {
            asset,
            transform: ops::Affine::translation(x, 0.),
            sampling: Sampling::Smooth,
        };
        let mut wave = doc.wobble;
        wave.image.as_mut().unwrap().style = ops::ImageStyle::Wave;
        let merged = with_ops(
            &doc,
            vec![
                place(0.),
                place(32.),
                Op::Isolated(Box::new(Section {
                    ops: vec![place(64.)],
                    opacity: 1.,
                    wobble: Some(wave),
                })),
            ],
        );
        let mut separate = with_ops(&doc, vec![place(0.)]);
        separate.wobble = wave;
        for frame in [0, 3] {
            let out = render(&merged, frame, 8);
            let expected = render(&separate, frame, 1);
            for y in 0..48 {
                for x in 0..32 {
                    assert_eq!(at(&out, x, y), at(&out, x + 32, y));
                    assert_eq!(at(&out, x + 64, y), at(&expected, x, y));
                }
            }
        }
    }

    #[test]
    fn image_wobble_moves_only_the_requested_content() {
        use ugu_core::ops::{ImageMotion, ImageStyle::*};
        let mut doc = document();
        doc.frames = 12;
        doc.wobble = Wobble::classic(3.);
        let stroke = line(&mut doc, 8., 88., 40., BLUE, true);
        let asset = add_image(&mut doc, [60, 30], |x, y| {
            if (x + y) % 7 < 3 { BLUE } else { [0; 4] }
        });
        let placed = Op::PlaceImage {
            asset,
            transform: ugu_core::ops::Affine::translation(10., 0.),
            sampling: ugu_core::ops::Sampling::Smooth,
        };
        let mut doc = with_ops(&doc, vec![placed, paint(stroke)]);
        let pixels = |p: &Pixmap| p.data_as_u8_slice().to_vec();
        let split = 96 * 32 * 4;
        let original = pixels(&render(&doc, 0, 1));
        assert_eq!(original[..split], pixels(&render(&doc, 3, 1))[..split]);
        for style in [Hand, Jelly, Squirm, Tremble, Wave] {
            doc.wobble.image = Some(ImageMotion {
                style,
                ..Default::default()
            });
            let a = pixels(&render(&doc, 0, 1));
            let b = pixels(&render(&doc, 3, 8));
            assert!(a[..split] != b[..split], "{style:?}");
            assert!(a[split..] == b[split..]);
            assert!(a == pixels(&render(&doc, 12, 8)));
            let mut out = Pixmap::new(96, 48);
            let mut renderer = DocumentRenderer::new(2);
            let plan = RenderPlan::new(&doc, Purpose::Display, 3);
            renderer.render_plan(&doc, &plan.clone().without_wobble(), 3, None, &mut out);
            assert!(pixels(&out)[..split] == original[..split]);
            doc.wobble.image.as_mut().unwrap().include_strokes = true;
            assert!(pixels(&render(&doc, 0, 1))[split..] == original[split..]);
        }
    }

    #[test]
    fn an_image_is_placed_over_what_came_before() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, [220, 30, 30, 200], true);
        let image = add_image(&mut document, [20, 10], |x, y| {
            let alpha = if (x + y) % 3 == 0 { 255 } else { 120 };
            [(x * 12) as u8, (y * 25) as u8, 100, alpha]
        });
        let decoded = crate::image::decode(&document.store.assets[&image]).unwrap();
        let placed = Op::PlaceImage {
            asset: image,
            transform: ugu_core::ops::Affine::translation(30.0, 18.0),
            sampling: ugu_core::ops::Sampling::Smooth,
        };
        for frame in [2, 5] {
            let before = render(&with_ops(&document, vec![paint(red)]), frame, 0);
            let got = render(
                &with_ops(&document, vec![paint(red), placed.clone()]),
                frame,
                0,
            );
            for y in 0..got.height() {
                for x in 0..got.width() {
                    let below = at(&before, x, y);
                    let pixel = at(&got, x, y);
                    if (30..50).contains(&x) && (18..28).contains(&y) {
                        let expected = over(at(&decoded, x - 30, y - 18), below);
                        assert!(near(pixel, expected), "at {x}, {y}");
                    } else {
                        assert_eq!(pixel, below, "outside at {x}, {y}");
                    }
                }
            }
        }
    }

    /// A stroke, a placed image moved half a pixel, a merged section that
    /// moves a selection, and a moved selection taken far outside where
    /// anything was drawn.
    fn moved_work() -> Document {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let blue = line(&mut document, 30.0, 60.0, 14.0, [30, 30, 220, 160], true);
        let mask = add_mask(&mut document, [20, 4, 50, 40], |x, y| {
            (x - 40) * (x - 40) + (y - 20) * (y - 20) < 220
        });
        let image = add_image(&mut document, [16, 12], |x, y| {
            [(x * 15) as u8, 200, (y * 20) as u8, 230]
        });
        let section = Op::Isolated(Box::new(Section {
            ops: vec![
                paint(blue),
                moved(
                    mask,
                    [1.0, 0.0, 9.5, 0.0, 1.0, 4.25],
                    ugu_core::ops::Sampling::Smooth,
                    false,
                ),
            ],
            opacity: 0.6,
            wobble: None,
        }));
        with_ops(
            &document,
            vec![
                paint(red),
                Op::PlaceImage {
                    asset: image,
                    transform: ugu_core::ops::Affine([0.8, 0.3, 50.5, -0.3, 0.8, 10.0]),
                    sampling: ugu_core::ops::Sampling::Smooth,
                },
                section,
                moved(
                    mask,
                    [1.0, 0.0, 40.0, 0.0, 1.0, 20.0],
                    ugu_core::ops::Sampling::Nearest,
                    true,
                ),
            ],
        )
    }

    #[test]
    fn a_merged_section_that_moves_a_selection_draws_as_its_own_layer_would() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let blue = line(&mut document, 30.0, 60.0, 22.0, [30, 30, 220, 160], true);
        let mask = add_mask(&mut document, [20, 10, 40, 30], |x, y| {
            (x - 40) * (x - 40) + (y - 24) * (y - 24) < 150
        });
        let inner = vec![
            paint(blue),
            moved(
                mask,
                [1.0, 0.0, 10.0, 0.0, 1.0, 4.0],
                ugu_core::ops::Sampling::Nearest,
                false,
            ),
        ];
        let merged = with_ops(
            &document,
            vec![
                paint(red),
                Op::Isolated(Box::new(Section {
                    ops: inner.clone(),
                    opacity: 0.6,
                    wobble: None,
                })),
            ],
        );
        let mut below = paint_layer(&mut document).clone();
        below.ops = vec![paint(red)];
        let mut above = below.clone();
        above.ops = inner;
        above.opacity = 0.6;
        let apart = with_layers(&document, &[below, above]);
        for frame in [0, 3] {
            let most = max_difference(&render(&merged, frame, 0), &render(&apart, frame, 0));
            assert!(most <= 1, "frame {frame} differs by {most}");
        }
    }

    #[test]
    fn transparent_selection_margins_do_not_change_transform_sampling() {
        use ugu_core::ops::Sampling;
        let mut doc = Document::new([608, 704]);
        doc.background = Rgba8([0; 4]);
        let mut ink = vec![];
        for x in (425..496).step_by(2) {
            ink.push(solid(&mut doc, [x, 570, 1, 72], RED));
        }
        let small = add_mask(&mut doc, [412, 566, 96, 88], |_, _| true);
        let large = add_mask(&mut doc, [0, 0, 508, 654], |x, y| {
            (x == 0 && y == 0) || (x >= 412 && y >= 566)
        });
        let scale = 0.7717249723927104;
        let transform = [scale, 0., 112.20400395840949, 0., scale, 142.30199673627627];
        let original = with_ops(&doc, ink.clone());
        let mut shown = Pixmap::new(608, 704);
        let preview = |id, shown: &mut Pixmap| {
            let mut split = DocumentRenderer::new(8)
                .split(&original, LayerId(1), 0, None, shown)
                .unwrap();
            let mut moving = split.begin_move(&doc.store.masks[&id], 8).unwrap();
            let rect = [0, 0, 608, 704];
            let mut glance = split.glance(&moving, rect, 1, 8).unwrap();
            glance.show(ops::Affine(transform), Sampling::Smooth, false);
            split.show_move(&mut moving, ops::Affine(transform), Sampling::Smooth, false);
            crate::compose::composite(&split, &[], rect, shown);
            assert_eq!(max_difference(shown, glance.pixels()), 0);
        };
        preview(small, &mut shown);
        let mut extended = Pixmap::new(608, 704);
        preview(large, &mut extended);
        assert_eq!(max_difference(&shown, &extended), 0);
        let empty = solid(&mut doc, [0, 0, 1, 1], [0; 4]);
        for same_origin in [true, false] {
            for keep_source in [true, false] {
                let draw = |mask| {
                    let mut ops = ink.clone();
                    if same_origin {
                        ops.insert(0, empty.clone());
                    }
                    ops.push(moved(mask, transform, Sampling::Smooth, keep_source));
                    render(&with_ops(&doc, ops), 0, 8)
                };
                let a = draw(small);
                let b = draw(large);
                assert!(painted(&a));
                if !keep_source {
                    assert_eq!(max_difference(&shown, &a), 0);
                }
                assert_eq!(
                    max_difference(&a, &b),
                    0,
                    "same_origin={same_origin}, keep_source={keep_source}"
                );
            }
        }
    }

    #[test]
    fn moved_selections_and_images_draw_alike_everywhere() {
        let document = moved_work();
        for frame in [0, 5] {
            let single = render(&document, frame, 0);
            assert!(render(&document, frame, 8).data_as_u8_slice() == single.data_as_u8_slice());
            for edge in [16, 64, 4096] {
                assert!(max_difference(&render_tiled(&document, frame, edge, 8), &single) <= 1);
            }
        }
    }

    /// `document` with its one layer drawing `ops` from a canvas of
    /// `initial`, and the canvas those ops end on.
    fn reframed(document: &Document, initial: [u32; 2], ops: Vec<Op>) -> Document {
        let mut document = with_ops(document, ops);
        let paint = paint_layer(&mut document);
        paint.initial_size = initial;
        document.canvas = paint.final_size();
        document
    }

    fn crop(offset: [i32; 2], size: [u32; 2]) -> Op {
        Op::Crop { offset, size }
    }

    fn resample(size: [u32; 2], sampling: ugu_core::ops::Sampling) -> Op {
        Op::Resample { size, sampling }
    }

    /// `before`'s pixel that a crop by `offset` puts at `x`, `y`.
    fn cropped_at(before: &Pixmap, offset: [i32; 2], x: u16, y: u16) -> [u8; 4] {
        let (from_x, from_y) = (i32::from(x) - offset[0], i32::from(y) - offset[1]);
        let inside = (0..i32::from(before.width())).contains(&from_x)
            && (0..i32::from(before.height())).contains(&from_y);
        if inside {
            at(before, from_x as u16, from_y as u16)
        } else {
            [0; 4]
        }
    }

    /// The pixel 2.2.13's `ImageResampler` makes at `x`, `y` when it resizes
    /// `before` to `size`, in f64.
    fn resampled_at(
        before: &Pixmap,
        size: [u32; 2],
        sampling: ugu_core::ops::Sampling,
        x: u16,
        y: u16,
    ) -> [f64; 4] {
        let from = [before.width(), before.height()].map(f64::from);
        let to = size.map(f64::from);
        let source = [
            (f64::from(x) + 0.5) * from[0] / to[0],
            (f64::from(y) + 0.5) * from[1] / to[1],
        ];
        let tap = |x: f64, y: f64| {
            let x = x.clamp(0.0, from[0] - 1.0) as u16;
            let y = y.clamp(0.0, from[1] - 1.0) as u16;
            at(before, x, y).map(f64::from)
        };
        if sampling == ugu_core::ops::Sampling::Nearest {
            return tap(source[0].floor(), source[1].floor());
        }
        let [sx, sy] = source.map(|value| value - 0.5);
        let (left, top) = (sx.floor(), sy.floor());
        let (across, down) = (sx - left, sy - top);
        let [a, b, c, d] = [
            tap(left, top),
            tap(left + 1.0, top),
            tap(left, top + 1.0),
            tap(left + 1.0, top + 1.0),
        ];
        std::array::from_fn(|channel| {
            let upper = a[channel] * (1.0 - across) + b[channel] * across;
            let lower = c[channel] * (1.0 - across) + d[channel] * across;
            upper * (1.0 - down) + lower * down
        })
    }

    fn solid(document: &mut Document, bounds: [i32; 4], color: [u8; 4]) -> Op {
        Op::Fill {
            coverage: add_mask(document, bounds, |_, _| true),
            color: Rgba8(color),
            antialias: false,
            clip: None,
            behind: false,
            follow: None,
            pattern: None,
        }
    }

    #[test]
    fn locked_blend_strokes_match_the_editing_split_and_keep_alpha() {
        use ugu_core::ops::BlendBrushMode::*;
        for mode in [Mix, Blur, Smear] {
            let mut doc = document();
            doc.wobble.amount = 0.;
            let fill = solid(&mut doc, [0, 0, 48, 48], RED);
            let stroke = line(&mut doc, 40., 58., 24., BLUE, true);
            paint_layer(&mut doc).ops = vec![fill, Op::AlphaLock(true)];
            let mut display = Pixmap::new(96, 48);
            let mut split = DocumentRenderer::new(0)
                .split(&doc, LayerId(1), 0, None, &mut display)
                .unwrap();
            let before = display.clone();
            let changed = split
                .stamp_blend(&doc.store.strokes[&stroke], None, mode, 1., 0.5)
                .unwrap();
            crate::compose::composite(&split, &[], changed, &mut display);
            paint_layer(&mut doc).ops.push(Op::Blend {
                stroke,
                clip: None,
                mode,
                strength: 1.,
                stretch: 0.5,
            });
            let after = render(&doc, 0, 0);
            assert_eq!(max_difference(&display, &after), 0, "{mode:?}");
            assert!(
                after.data_as_u8_slice().iter().skip(3).step_by(4).eq(before
                    .data_as_u8_slice()
                    .iter()
                    .skip(3)
                    .step_by(4))
            );
        }
    }

    #[test]
    fn cropping_carries_the_results_of_blending_and_free_warps_including_offscreen_sources() {
        use ugu_core::ops::{BlendBrushMode::*, Sampling};
        let mut doc = document();
        doc.wobble.amount = 0.;
        let fill = solid(&mut doc, [5, 8, 30, 28], RED);
        let mask = add_mask(&mut doc, [5, 8, 30, 28], |x, y| x != 20 || y < 12);
        let stroke = line(&mut doc, 26., 45., 24., BLUE, true);
        let mut edits = vec![Op::FreeTransform {
            mask,
            corners: [[53., 8.], [83., 8.], [83., 36.], [53., 36.]],
            sampling: Sampling::Nearest,
            keep_source: false,
        }];
        edits.extend([Mix, Blur, Smear].map(|mode| Op::Blend {
            stroke,
            clip: Some(mask),
            mode,
            strength: 1.,
            stretch: 0.5,
        }));
        for edit in edits {
            let mut ops = vec![fill.clone(), edit.clone()];
            let before = render(&with_ops(&doc, ops.clone()), 0, 0);
            for (offset, size) in [([32, 7], [160, 64]), ([-40, 0], [56, 48])] {
                ops.push(crop(offset, size));
                let after = render(&reframed(&doc, doc.canvas, ops.clone()), 0, 0);
                for y in 0..after.height() {
                    for x in 0..after.width() {
                        assert_eq!(
                            at(&after, x, y),
                            cropped_at(&before, offset, x, y),
                            "{edit:?} {x},{y}"
                        );
                    }
                }
                ops.pop();
            }
        }
    }

    #[test]
    fn transformed_selection_holes_never_read_the_surrounding_colour() {
        use ugu_core::ops::Sampling;
        let mut doc = document();
        let hole = |x: i32, y: i32| (x - 19).pow(2) + (y - 24).pow(2) <= 4 * 4;
        let source = add_mask(&mut doc, [6, 10, 26, 28], |x, y| !hole(x, y));
        let colour = solid(&mut doc, [0, 0, 38, 48], [0, 0, 255, 255]);
        let red = Op::Fill {
            coverage: source,
            color: Rgba8([255, 0, 0, 255]),
            antialias: false,
            clip: None,
            behind: false,
            follow: None,
            pattern: None,
        };
        let turn =
            ops::Affine::rotation_about(0.43, [19., 24.]).then(ops::Affine::translation(51., 0.));
        for sampling in [Sampling::Smooth, Sampling::Nearest] {
            let moved = Op::TransformSelection {
                mask: source,
                transform: turn,
                sampling,
                keep_source: true,
            };
            let clear = with_ops(&doc, vec![red.clone(), moved.clone()]);
            let blue = with_ops(&doc, vec![colour.clone(), red.clone(), moved]);
            let (one, two) = (render(&clear, 0, 0), render(&blue, 0, 0));
            for y in 0..48 {
                for x in 45..96 {
                    assert_eq!(at(&one, x, y), at(&two, x, y), "{sampling:?} {x},{y}");
                }
            }
        }
    }

    #[test]
    fn free_transform_edges_do_not_depend_on_where_the_selection_started() {
        let moved = |[x, y]: [i32; 2], [l, t]: [f64; 2]| {
            let mut doc = document();
            let bounds = [x, y, 3, 6];
            let red = solid(&mut doc, bounds, [255, 0, 0, 255]);
            let mask = add_mask(&mut doc, bounds, |_, _| true);
            paint_layer(&mut doc).ops = vec![
                red,
                Op::FreeTransform {
                    mask,
                    corners: [[l, t], [l + 3., t], [l + 3., t + 6.], [l, t + 6.]],
                    sampling: ops::Sampling::Smooth,
                    keep_source: false,
                },
            ];
            render(&doc, 0, 0)
        };
        for (origin, target) in [
            ([0, 4], [20.25, 16.]),
            ([93, 4], [19.75, 16.]),
            ([5, 0], [20., 16.25]),
            ([5, 42], [20., 15.75]),
            ([0, 42], [20.25, 15.75]),
            ([93, 0], [19.75, 16.25]),
        ] {
            let interior = moved([5, 4], target);
            let from_edge = moved(origin, target);
            for y in 16..22 {
                for x in 20..23 {
                    assert_eq!(
                        at(&from_edge, x, y),
                        at(&interior, x, y),
                        "source at {origin:?}, pixel {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn smooth_transforms_do_not_sample_ink_outside_the_selection() {
        use ugu_core::ops::Sampling;
        let mut doc = document();
        let blue = solid(&mut doc, [0, 0, 5, 48], [0, 0, 255, 255]);
        let red = solid(&mut doc, [5, 4, 3, 6], [255, 0, 0, 255]);
        let mask = add_mask(&mut doc, [5, 4, 3, 6], |_, _| true);
        paint_layer(&mut doc).ops = vec![blue, red];
        let transform = ops::Affine::translation(5.25, 0.);
        let corners = [[5., 4.], [8., 4.], [8., 10.], [5., 10.]].map(|p| transform.apply(p));
        for free in [true, false] {
            let mut display = Pixmap::new(96, 48);
            let mut split = DocumentRenderer::new(0)
                .split(&doc, LayerId(1), 0, None, &mut display)
                .unwrap();
            let mut moving = split.begin_move(&doc.store.masks[&mask], 0).unwrap();
            let mut after = doc.clone();
            let op = if free {
                split
                    .show_free_move(&mut moving, corners, Sampling::Smooth, false)
                    .unwrap();
                Op::FreeTransform {
                    mask,
                    corners,
                    sampling: Sampling::Smooth,
                    keep_source: false,
                }
            } else {
                split
                    .show_move(&mut moving, transform, Sampling::Smooth, false)
                    .unwrap();
                Op::TransformSelection {
                    mask,
                    transform,
                    sampling: Sampling::Smooth,
                    keep_source: false,
                }
            };
            crate::compose::composite(&split, &[], [0, 0, 96, 48], &mut display);
            paint_layer(&mut after).ops.push(op);
            let full = render(&after, 0, 0);
            for pixmap in [&full, &display] {
                assert!(at(pixmap, 10, 6)[0] > 0);
                assert_eq!(at(pixmap, 10, 6)[2], 0, "free={free}");
                if !free {
                    // Only the destination clip contributes edge coverage.
                    assert!(at(pixmap, 10, 6)[3].abs_diff(191) <= 1);
                    assert!(at(pixmap, 13, 6)[3].abs_diff(64) <= 1);
                }
            }
            assert!(max_difference(&display, &full) <= 1);
        }
    }

    #[test]
    fn whole_layer_affine_transform_split_matches_full_render() {
        use ugu_core::ops::Sampling;
        let mut doc = document();
        let red = solid(&mut doc, [40, 20, 12, 10], [220, 40, 40, 255]);
        paint_layer(&mut doc).ops = vec![red];
        let all = add_mask(&mut doc, [0, 0, 96, 48], |_, _| true);
        let transform = ops::Affine::translation(0.35, 0.25)
            .then(ops::Affine::rotation_about(0.18, [46.0, 25.0]));
        let mut display = Pixmap::new(96, 48);
        let mut split = DocumentRenderer::new(0)
            .split(&doc, LayerId(1), 0, None, &mut display)
            .unwrap();
        let mut moving = split.begin_move(&doc.store.masks[&all], 0).unwrap();
        split
            .show_move(&mut moving, transform, Sampling::Smooth, false)
            .unwrap();
        split.end_move(moving, true);
        crate::compose::composite(&split, &[], [0, 0, 96, 48], &mut display);

        let mut after = doc.clone();
        paint_layer(&mut after).ops.push(Op::TransformSelection {
            mask: all,
            transform,
            sampling: Sampling::Smooth,
            keep_source: false,
        });
        let full = render(&after, 0, 0);
        assert_eq!(display.data_as_u8_slice(), full.data_as_u8_slice());
    }

    #[test]
    fn free_transform_end_move_records_expanded_tile_reach() {
        use ugu_core::ops::Sampling;
        let mut doc = document();
        doc.wobble = Wobble::classic(0.0);
        doc.canvas = [256, 256];
        paint_layer(&mut doc).initial_size = [256, 256];
        let red = solid(&mut doc, [160, 160, 20, 20], [220, 40, 40, 255]);
        paint_layer(&mut doc).ops = vec![red];
        let mask = add_mask(&mut doc, [160, 160, 20, 20], |_, _| true);
        let corners = [[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]];

        let mut display = Pixmap::new(256, 256);
        let mut split = DocumentRenderer::new(0)
            .split(&doc, LayerId(1), 0, None, &mut display)
            .unwrap();
        assert!(!split.redraw);
        let mut moving = split.begin_move(&doc.store.masks[&mask], 0).unwrap();
        split
            .show_free_move(&mut moving, corners, Sampling::Smooth, false)
            .unwrap();
        split.end_move(moving, true);
        assert!(split.redraw);
    }

    #[test]
    fn paint_ahead_stops_at_blend_and_free_move_with_airbrush_strokes() {
        use ugu_core::ops::{BlendBrushMode, Rgba8, Sampling, StrokeId};
        use ugu_core::store::{Brush, BrushEngine, Point, Stroke};

        let make_airbrush = |y: f32, color: [u8; 4]| Stroke {
            points: Arc::from([
                Point {
                    x: 10.0,
                    y,
                    pressure: 1.0,
                },
                Point {
                    x: 50.0,
                    y,
                    pressure: 1.0,
                },
            ]),
            color: Rgba8(color),
            width: 8.0,
            brush: Brush {
                engine: BrushEngine::Airbrush,
                hardness: 0.5,
                spacing: 0.25,
                ..Brush::DEFAULT
            },
            seed: 1,
            pattern: None,
        };
        let push_stroke = |doc: &mut Document, stroke: Stroke| {
            let id = StrokeId(doc.store.strokes.len() as u32);
            doc.store.strokes.insert(id, stroke);
            id
        };

        // Airbrush -> Blend -> Airbrush
        let mut doc = document();
        let s1 = push_stroke(&mut doc, make_airbrush(16.0, [255, 0, 0, 255]));
        let sb = push_stroke(&mut doc, make_airbrush(16.0, [0, 0, 0, 255]));
        let s2 = push_stroke(&mut doc, make_airbrush(28.0, [0, 0, 255, 255]));
        paint_layer(&mut doc).ops = vec![
            Op::Paint {
                stroke: s1,
                clip: None,
            },
            Op::Blend {
                stroke: sb,
                clip: None,
                mode: BlendBrushMode::Mix,
                strength: 0.5,
                stretch: 0.5,
            },
            Op::Paint {
                stroke: s2,
                clip: None,
            },
        ];
        let out = render(&doc, 0, 8);
        assert!(at(&out, 30, 28)[2] > 0);

        // Airbrush -> FreeTransform -> Airbrush
        let mut doc2 = document();
        let a1 = push_stroke(&mut doc2, make_airbrush(16.0, [255, 0, 0, 255]));
        let mask = add_mask(&mut doc2, [8, 8, 48, 20], |_, _| true);
        let a2 = push_stroke(&mut doc2, make_airbrush(30.0, [0, 255, 0, 255]));
        paint_layer(&mut doc2).ops = vec![
            Op::Paint {
                stroke: a1,
                clip: None,
            },
            Op::FreeTransform {
                mask,
                corners: [[10.0, 8.0], [54.0, 8.0], [56.0, 28.0], [8.0, 28.0]],
                sampling: Sampling::Smooth,
                keep_source: false,
            },
            Op::Paint {
                stroke: a2,
                clip: None,
            },
        ];
        let out2 = render(&doc2, 0, 8);
        assert!(at(&out2, 30, 30)[1] > 0);
    }

    #[test]
    fn small_blend_stroke_split_matches_full_render_and_updates_reach() {
        use ugu_core::ops::{BlendBrushMode, Rgba8, StrokeId};
        use ugu_core::store::{Brush, BrushEngine, Point, Stroke};

        let mut doc = document();
        doc.wobble = Wobble::classic(0.0);
        doc.canvas = [256, 256];
        paint_layer(&mut doc).initial_size = [256, 256];
        let red = solid(&mut doc, [140, 140, 20, 20], [240, 20, 20, 255]);
        let blue = solid(&mut doc, [150, 140, 20, 20], [20, 20, 240, 255]);
        paint_layer(&mut doc).ops = vec![red, blue];

        let blend = Stroke {
            points: Arc::from([
                Point {
                    x: 148.0,
                    y: 150.0,
                    pressure: 1.0,
                },
                Point {
                    x: 152.0,
                    y: 150.0,
                    pressure: 1.0,
                },
            ]),
            color: Rgba8([0, 0, 0, 255]),
            width: 1.0,
            brush: Brush {
                engine: BrushEngine::Airbrush,
                hardness: 0.5,
                spacing: 0.25,
                ..Brush::DEFAULT
            },
            seed: 1,
            pattern: None,
        };
        for mode in [
            BlendBrushMode::Mix,
            BlendBrushMode::Blur,
            BlendBrushMode::Smear,
        ] {
            let mut display = Pixmap::new(256, 256);
            let mut split = DocumentRenderer::new(0)
                .split(&doc, LayerId(1), 0, None, &mut display)
                .unwrap();
            split
                .stamp_blend(&blend, None, mode, 0.8, 0.7)
                .expect("changed");
            crate::compose::composite(&split, &[], [0, 0, 256, 256], &mut display);

            let mut after = doc.clone();
            let id = StrokeId(after.store.strokes.len() as u32);
            after.store.strokes.insert(id, blend.clone());
            paint_layer(&mut after).ops.push(Op::Blend {
                stroke: id,
                clip: None,
                mode,
                strength: 0.8,
                stretch: 0.7,
            });
            let full = render(&after, 0, 0);
            assert_eq!(
                display.data_as_u8_slice(),
                full.data_as_u8_slice(),
                "mode={mode:?}"
            );
        }

        // Expanding to a lower tile via stamp_blend marks redraw.
        let mut display = Pixmap::new(256, 256);
        let mut split = DocumentRenderer::new(0)
            .split(&doc, LayerId(1), 0, None, &mut display)
            .unwrap();
        assert!(!split.redraw);
        let far = Stroke {
            points: Arc::from([Point {
                x: 10.0,
                y: 10.0,
                pressure: 1.0,
            }]),
            ..blend
        };
        split.stamp_blend(&far, None, BlendBrushMode::Mix, 0.5, 0.5);
        assert!(split.redraw);
    }

    #[test]
    fn a_crop_carries_the_pixels_so_far_and_later_strokes_use_the_new_canvas() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, [220, 30, 30, 200], true);
        let blue = line(&mut document, 30.0, 60.0, 30.0, BLUE, false);
        let green = line(&mut document, 4.0, 40.0, 40.0, [30, 200, 30, 180], true);
        let initial = document.canvas;
        // Narrower and taller, moved left and down; then wider and moved
        // right, which shows again where the first crop cut away.
        let cases = [
            vec![crop([-10, 6], [80, 56])],
            vec![crop([-10, 6], [80, 56]), crop([20, 0], [110, 56])],
        ];
        for crops in cases {
            for frame in [0, 3] {
                let mut so_far = render(
                    &with_ops(&document, vec![paint(red), paint(blue)]),
                    frame,
                    0,
                );
                let mut ops = vec![paint(red), paint(blue)];
                for each in &crops {
                    let Op::Crop { offset, size } = *each else {
                        unreachable!()
                    };
                    ops.push(each.clone());
                    let got = render(&reframed(&document, initial, ops.clone()), frame, 0);
                    assert_eq!([got.width(), got.height()].map(u32::from), size);
                    for y in 0..got.height() {
                        for x in 0..got.width() {
                            let expected = cropped_at(&so_far, offset, x, y);
                            assert_eq!(at(&got, x, y), expected, "frame {frame} at {x}, {y}");
                        }
                    }
                    so_far = got;
                }
                ops.push(paint(green));
                let got = render(&reframed(&document, initial, ops), frame, 0);
                let mut alone = document.clone();
                alone.canvas = [u32::from(so_far.width()), u32::from(so_far.height())];
                paint_layer(&mut alone).initial_size = alone.canvas;
                let green_alone = render(&with_ops(&alone, vec![paint(green)]), frame, 0);
                for y in 0..got.height() {
                    for x in 0..got.width() {
                        let expected = over(at(&green_alone, x, y), at(&so_far, x, y));
                        assert!(near(at(&got, x, y), expected), "frame {frame} at {x}, {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_resample_scales_the_pixels_so_far_as_2_2_13_does() {
        use ugu_core::ops::Sampling::{Nearest, Smooth};
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, [220, 30, 30, 200], true);
        let blue = line(&mut document, 30.0, 60.0, 30.0, BLUE, false);
        let green = line(&mut document, 4.0, 40.0, 20.0, [30, 200, 30, 180], true);
        let initial = document.canvas;
        // Nearest at 2/3, where no pixel centre falls on a pixel edge, is
        // exact; smooth both ways larger and smaller, with 8-bit weights like
        // 2.2.13's.
        let cases = [
            ([64, 32], Nearest, 0.0),
            ([120, 70], Smooth, 2.0),
            ([50, 31], Smooth, 2.0),
        ];
        for (size, sampling, limit) in cases {
            for frame in [0, 3] {
                let before = render(
                    &with_ops(&document, vec![paint(red), paint(blue)]),
                    frame,
                    0,
                );
                let ops = vec![paint(red), paint(blue), resample(size, sampling)];
                let got = render(&reframed(&document, initial, ops.clone()), frame, 0);
                assert_eq!([got.width(), got.height()].map(u32::from), size);
                for y in 0..got.height() {
                    for x in 0..got.width() {
                        let expected = resampled_at(&before, size, sampling, x, y);
                        let pixel = at(&got, x, y);
                        let most = (0..4)
                            .map(|c| (f64::from(pixel[c]) - expected[c]).abs())
                            .fold(0.0, f64::max);
                        assert!(
                            most <= limit,
                            "{size:?} frame {frame} at {x}, {y}: {pixel:?} against {expected:?}"
                        );
                    }
                }
                let mut later = ops;
                later.push(paint(green));
                let with_green = render(&reframed(&document, initial, later), frame, 0);
                let mut alone = document.clone();
                alone.canvas = size;
                paint_layer(&mut alone).initial_size = size;
                let green_alone = render(&with_ops(&alone, vec![paint(green)]), frame, 0);
                for y in 0..got.height() {
                    for x in 0..got.width() {
                        let expected = over(at(&green_alone, x, y), at(&got, x, y));
                        // Both sides of the expectation are rounded.
                        let pixel = at(&with_green, x, y);
                        let most = (0..4).map(|c| pixel[c].abs_diff(expected[c])).max();
                        assert!(most <= Some(2), "{size:?} at {x}, {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_selection_moved_right_after_a_crop_moves_the_cropped_pixels() {
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let blue = line(&mut document, 30.0, 60.0, 30.0, [30, 30, 220, 160], true);
        // In the cropped canvas's pixels.
        let mask = add_mask(&mut document, [20, 10, 40, 30], |x, y| {
            (x - 40) * (x - 40) + (y - 24) * (y - 24) < 150
        });
        let bits = document.store.masks[&mask].clone();
        let initial = document.canvas;
        let cropped = vec![paint(red), paint(blue), crop([-6, 4], [90, 52])];
        let mut moving = cropped.clone();
        moving.push(moved(
            mask,
            [1.0, 0.0, 17.0, 0.0, 1.0, 9.0],
            ugu_core::ops::Sampling::Nearest,
            false,
        ));
        for frame in [0, 3] {
            let before = render(&reframed(&document, initial, cropped.clone()), frame, 0);
            let got = render(&reframed(&document, initial, moving.clone()), frame, 0);
            for y in 0..got.height() {
                for x in 0..got.width() {
                    let (cx, cy) = (i32::from(x), i32::from(y));
                    let base = if bits.contains(cx, cy) {
                        [0; 4]
                    } else {
                        at(&before, x, y)
                    };
                    let (sx, sy) = (cx - 17, cy - 9);
                    let source = if sx >= 0 && sy >= 0 && bits.contains(sx, sy) {
                        at(&before, sx as u16, sy as u16)
                    } else {
                        [0; 4]
                    };
                    let expected = over(source, base);
                    assert!(near(at(&got, x, y), expected), "frame {frame} at {x}, {y}");
                }
            }
        }
    }

    /// Strokes, a fill and a moved selection across two crops and, with
    /// `resamples`, two resamples, with an eraser after each change.
    fn reframed_work(resamples: bool) -> Document {
        use ugu_core::ops::Sampling::{Nearest, Smooth};
        let mut document = document();
        let red = line(&mut document, 8.0, 88.0, 24.0, RED, true);
        let blue = line(&mut document, 30.0, 60.0, 14.0, [30, 30, 220, 160], true);
        let green = line(&mut document, 4.0, 70.0, 40.0, [30, 200, 30, 220], true);
        let eraser = line(&mut document, 20.0, 50.0, 30.0, [0, 0, 0, 255], true);
        let mask = add_mask(&mut document, [20, 4, 50, 40], |x, y| {
            (x - 40) * (x - 40) + (y - 20) * (y - 20) < 220
        });
        let fill = Op::Fill {
            follow: None,
            pattern: None,
            coverage: mask,
            color: Rgba8([250, 200, 0, 200]),
            antialias: true,
            clip: None,
            behind: false,
        };
        let erase = Op::Erase {
            stroke: eraser,
            clip: None,
        };
        let initial = document.canvas;
        let mut ops = vec![
            paint(red),
            fill,
            crop([-6, 4], [90, 60]),
            moved(mask, [1.0, 0.0, 9.5, 0.0, 1.0, 4.25], Smooth, false),
            paint(blue),
            erase.clone(),
            resample([140, 84], Smooth),
            paint(green),
            erase.clone(),
            crop([13, -7], [120, 80]),
            paint(red),
            resample([100, 60], Nearest),
            erase,
        ];
        if !resamples {
            ops.retain(|op| !matches!(op, Op::Resample { .. }));
        }
        reframed(&document, initial, ops)
    }

    #[test]
    fn crops_and_resamples_draw_alike_everywhere() {
        for resamples in [false, true] {
            let document = reframed_work(resamples);
            document.validate().unwrap();
            for frame in [0, 5] {
                let single = render(&document, frame, 0);
                assert!(single.data_as_u8_slice().iter().any(|value| *value > 0));
                let threads = render(&document, frame, 8);
                assert!(threads.data_as_u8_slice() == single.data_as_u8_slice());
                for edge in [16, 64, 4096] {
                    assert!(max_difference(&render_tiled(&document, frame, edge, 8), &single) <= 1);
                }
            }
        }
    }

    /// A stroke of `brush` from `points` (x, y, pressure).
    fn brushed(
        document: &mut Document,
        brush: Brush,
        width: f32,
        color: [u8; 4],
        points: &[(f32, f32, f32)],
    ) -> StrokeId {
        let id = StrokeId(document.store.strokes.len() as u32);
        let points: Vec<Point> = points
            .iter()
            .map(|&(x, y, pressure)| Point { x, y, pressure })
            .collect();
        document.store.strokes.insert(
            id,
            Stroke {
                pattern: None,
                points: Arc::from(points),
                color: Rgba8(color),
                width,
                brush,
                seed: 0x1234_5678_9abc_def0,
            },
        );
        id
    }

    fn painted(pixmap: &Pixmap) -> bool {
        pixmap.data_as_u8_slice().iter().any(|value| *value > 0)
    }

    #[test]
    fn every_built_in_brush_and_eraser_draws_alike_everywhere() {
        use ugu_core::brush::{BRUSHES, ERASERS};
        for (preset, erase) in BRUSHES
            .iter()
            .map(|preset| (preset, false))
            .chain(ERASERS.iter().map(|preset| (preset, true)))
        {
            let mut document = Document::new([128, 96]);
            document.background = Rgba8([0, 0, 0, 0]);
            document.wobble = Wobble::classic(1.6);
            let under = line(&mut document, 8.0, 120.0, 48.0, RED, true);
            let width = preset.size.min(64.0);
            let stroke = brushed(
                &mut document,
                preset.brush,
                width,
                [20, 40, 80, 255],
                &[(24.0, 48.0, 0.45), (64.0, 40.0, 0.8), (104.0, 48.0, 1.0)],
            );
            let op = if erase {
                Op::Erase { stroke, clip: None }
            } else {
                Op::Paint { stroke, clip: None }
            };
            let document = with_ops(&document, vec![paint(under), op]);
            let below = render(&with_ops(&document, vec![paint(under)]), 3, 0);
            for frame in [0, 3] {
                let single = render(&document, frame, 0);
                assert!(
                    render(&document, frame, 0).data_as_u8_slice() == single.data_as_u8_slice()
                );
                assert!(
                    render(&document, frame, 8).data_as_u8_slice() == single.data_as_u8_slice(),
                    "{}",
                    preset.id
                );
                for edge in [16, 4096] {
                    let most = max_difference(&render_tiled(&document, frame, edge, 8), &single);
                    assert!(most <= 1, "{} tiles of {edge} differ by {most}", preset.id);
                }
            }
            let drawn = render(&document, 3, 0);
            assert!(painted(&drawn), "{}", preset.id);
            assert!(
                max_difference(&drawn, &below) > 0,
                "{} changes nothing",
                preset.id
            );
        }
    }

    #[test]
    fn straight_strokes_without_wobble_draw_and_erase() {
        let mut document = Document::new([96, 72]);
        document.background = Rgba8([0, 0, 0, 0]);
        document.wobble = Wobble::classic(0.0);
        // Samples between two points lie on one line, all as wide.
        let across = [(8.0, 8.0, 1.0), (88.0, 32.0, 1.0)];
        let under = line(&mut document, 8.0, 88.0, 20.0, RED, true);
        let eraser = ugu_core::brush::find("hard-eraser").unwrap().brush;
        let rub = brushed(&mut document, eraser, 6.0, [0, 0, 0, 255], &across);
        let pen = ugu_core::brush::find("ink-pen").unwrap().brush;
        let drawn = brushed(&mut document, pen, 6.0, BLUE, &across);
        let erase = Op::Erase {
            stroke: rub,
            clip: None,
        };
        let erased = render(&with_ops(&document, vec![paint(under), erase]), 0, 0);
        assert_eq!(at(&erased, 48, 20), [0, 0, 0, 0]);
        assert_eq!(at(&erased, 24, 20), RED);
        let drawn = render(&with_ops(&document, vec![paint(drawn)]), 0, 0);
        assert_eq!(at(&drawn, 48, 20), BLUE);
    }

    #[test]
    fn a_soft_airbrush_fades_from_the_middle() {
        let mut document = Document::new([80, 80]);
        document.background = Rgba8([0, 0, 0, 0]);
        document.wobble = Wobble::classic(0.0);
        let brush = ugu_core::brush::find("soft-airbrush").unwrap().brush;
        let dab = brushed(
            &mut document,
            brush,
            48.0,
            [0, 0, 0, 255],
            &[(40.0, 40.0, 1.0)],
        );
        let result = render(&with_ops(&document, vec![paint(dab)]), 0, 0);
        let [center, middle, edge] = [40, 52, 64].map(|x| at(&result, x, 40)[3]);
        assert!(center > middle && middle > edge, "{center} {middle} {edge}");
        assert!(center > 0 && center < 255);
    }

    #[test]
    fn dab_strokes_past_the_budget_draw_the_same_in_runs() {
        let mut document = Document::new([96, 72]);
        document.wobble = Wobble::classic(1.0);
        let mut ops = Vec::new();
        let hard = Brush {
            engine: BrushEngine::Airbrush,
            antialias: true,
            ..Brush::DEFAULT
        };
        let brushes = [
            ugu_core::brush::find("soft-airbrush").unwrap().brush,
            ugu_core::brush::find("pixel-spray").unwrap().brush,
            hard,
        ];
        for (index, brush) in brushes.into_iter().enumerate() {
            let y = 12.0 + 18.0 * index as f32;
            let color = [200, 40, 60 * index as u8, 255];
            let dabs = brushed(
                &mut document,
                brush,
                20.0,
                color,
                &[(8.0, y, 0.5), (88.0, y, 1.0)],
            );
            let pen = line(&mut document, 8.0, 88.0, y + 6.0, BLUE, true);
            ops.extend([paint(dabs), paint(pen)]);
        }
        let eraser = ugu_core::brush::find("soft-eraser").unwrap().brush;
        let rub = brushed(
            &mut document,
            eraser,
            24.0,
            [0, 0, 0, 255],
            &[(48.0, 4.0, 1.0), (48.0, 68.0, 1.0)],
        );
        ops.push(Op::Erase {
            stroke: rub,
            clip: None,
        });
        let document = with_ops(&document, ops);
        let whole = render(&document, 2, 1);
        let mut runs = Pixmap::new(96, 72);
        let mut renderer = DocumentRenderer::new(1);
        renderer.main.dab_budget = 1;
        renderer.render(&document, 2, Purpose::Display, &mut runs);
        assert!(runs.data_as_u8_slice() == whole.data_as_u8_slice());
        // One layer on many threads paints its dab strokes side by side.
        assert!(render(&document, 2, 8).data_as_u8_slice() == whole.data_as_u8_slice());
    }

    #[test]
    fn still_plans_ignore_merged_motion_and_never_reuse_moving_ink() {
        let (mut base, mut below, mut above) = two_layers();
        base.wobble = Wobble::classic(0.0);
        above.wobble = None;
        base.store.strokes.get_mut(&StrokeId(0)).unwrap().brush =
            ugu_core::brush::find("wobble-spray").unwrap().brush;
        let plain = with_layers(&base, &[below.clone(), above.clone()]);
        let mut expected = Pixmap::new(96, 48);
        DocumentRenderer::new(1).render(&plain, 0, Purpose::Display, &mut expected);
        let mut motion = Wobble::classic(5.0);
        motion.motion.broken = true;
        below.wobble = Some(motion);
        above.ops = vec![Op::Isolated(Box::new(Section {
            ops: above.ops,
            opacity: 1.0,
            wobble: Some(motion),
        }))];
        let doc = with_layers(&base, &[below, above]);
        let revisions = LayerRevisions::default();
        for budget in [usize::MAX, 0] {
            let mut renderer = DocumentRenderer::new(2);
            renderer.set_surface_budget(budget);
            for frame in [0, 7] {
                let playing = RenderPlan::new(&doc, Purpose::Display, frame);
                let still = playing.clone().without_wobble();
                let mut output = Pixmap::new(96, 48);
                for plan in [&playing, &still, &playing, &still] {
                    assert!(renderer.render_plan(&doc, plan, frame, Some(&revisions), &mut output));
                    assert_eq!(
                        output.data_as_u8_slice() == expected.data_as_u8_slice(),
                        plan == &still
                    );
                }
                renderer
                    .split_plan(&doc, LayerId(1), still, Some(&revisions), &mut output)
                    .unwrap();
                assert!(output.data_as_u8_slice() == expected.data_as_u8_slice());
            }
        }
    }

    #[test]
    fn without_wobble_only_an_animated_spray_moves() {
        let frames = |id: &str, wobble_scale: f32| {
            let mut document = Document::new([96, 72]);
            document.wobble = Wobble::classic(0.0);
            let mut brush = ugu_core::brush::find(id).unwrap().brush;
            brush.wobble_scale = wobble_scale;
            let spray = brushed(
                &mut document,
                brush,
                44.0,
                [0, 0, 0, 255],
                &[(18.0, 36.0, 1.0), (78.0, 36.0, 1.0)],
            );
            let document = with_ops(&document, vec![paint(spray)]);
            [render(&document, 0, 0), render(&document, 1, 0)]
        };
        let [a, b] = frames("pixel-spray", 1.0);
        assert!(a.data_as_u8_slice() == b.data_as_u8_slice());
        let [a, b] = frames("wobble-spray", 1.0);
        assert!(a.data_as_u8_slice() != b.data_as_u8_slice());
        let [a, b] = frames("wobble-spray", 0.0);
        assert!(a.data_as_u8_slice() == b.data_as_u8_slice());
    }

    #[test]
    fn strokes_that_move_without_wobble_are_drawn_on_every_frame() {
        let still = Wobble::classic(0.0);
        let broken = Wobble {
            motion: Motion {
                broken: true,
                break_amount: 0.5,
                break_range: 8.0,
                ..Motion::DEFAULT
            },
            ..still
        };
        let mut spray = Document::new([96, 72]);
        spray.wobble = still;
        let brush = ugu_core::brush::find("wobble-spray").unwrap().brush;
        let stroke = brushed(
            &mut spray,
            brush,
            44.0,
            [0, 0, 0, 255],
            &[(18.0, 36.0, 1.0), (78.0, 36.0, 1.0)],
        );
        let spray = with_ops(&spray, vec![paint(stroke)]);
        let mut line = Document::new([96, 72]);
        line.wobble = broken;
        let stroke = self::line(&mut line, 8.0, 88.0, 36.0, BLUE, true);
        line.store
            .strokes
            .get_mut(&stroke)
            .unwrap()
            .brush
            .wobble_scale = 0.0;
        let line = with_ops(&line, vec![paint(stroke)]);
        for document in [spray, line] {
            assert!(
                render(&document, 0, 0).data_as_u8_slice()
                    != render(&document, 1, 0).data_as_u8_slice()
            );
            let revisions = LayerRevisions::default();
            let mut renderer = DocumentRenderer::new(0);
            let drawn: Vec<usize> = (0..4)
                .map(|frame| cached(&mut renderer, &document, frame, &revisions))
                .collect();
            assert_eq!(drawn, [1, 1, 1, 1]);
        }
    }

    #[test]
    fn a_marker_has_square_ends() {
        let mut document = Document::new([96, 48]);
        document.background = Rgba8([0, 0, 0, 0]);
        document.wobble = Wobble::classic(0.0);
        let end = |document: &mut Document, tip| {
            let brush = Brush {
                tip,
                size_dynamics: 0.0,
                ..Brush::default()
            };
            let stroke = brushed(
                document,
                brush,
                20.0,
                [0, 0, 0, 255],
                &[(20.0, 24.0, 1.0), (60.0, 24.0, 1.0)],
            );
            render(&with_ops(document, vec![paint(stroke)]), 0, 0)
        };
        let square = end(&mut document, ugu_core::store::TipShape::Square);
        let round = end(&mut document, ugu_core::store::TipShape::Round);
        // Past the end, near the edge: inside a square end, outside a round one.
        assert_eq!(at(&square, 68, 32)[3], 255);
        assert_eq!(at(&round, 68, 32)[3], 0);
        // Half a width past the end, nothing.
        assert_eq!(at(&square, 71, 24)[3], 0);
        assert_eq!(at(&square, 69, 24)[3], 255);
    }

    fn render_tiled(document: &Document, frame: i64, edge: u32, threads: u16) -> Pixmap {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        let mut renderer = DocumentRenderer::new(threads);
        renderer.set_tile_edge(edge);
        renderer.render(document, frame, Purpose::Display, &mut pixmap);
        pixmap
    }

    #[test]
    fn tiles_keep_the_pixels_within_a_level() {
        let (base, below, above) = two_layers();
        let merged = merge_down(&below, &above, ugu_core::ops::MaskId(999), false).unwrap();
        let merged = with_layers(&base, &[below, above, merged]);
        for document in [merged, many_layers()] {
            for frame in [0, 3] {
                // One tile covers the whole canvas, as before tiles.
                let whole = render_tiled(&document, frame, 4096, 0);
                for edge in [8, 12, 32] {
                    let tiled = render_tiled(&document, frame, edge, 0);
                    // A layer is drawn from where its tiles start, and Vello
                    // rounds moved coordinates to f32 afresh, which can move
                    // an edge pixel's coverage by a level.
                    let most = max_difference(&tiled, &whole);
                    assert!(
                        most <= 1,
                        "{edge}-pixel tiles differ by {most} on frame {frame}"
                    );
                    let threaded = render_tiled(&document, frame, edge, 8);
                    assert!(
                        threaded.data_as_u8_slice() == tiled.data_as_u8_slice(),
                        "{edge}-pixel tiles differ on 8 threads"
                    );
                }
            }
        }
    }

    /// Renders with reuse and checks the result against a fresh render.
    fn cached(
        renderer: &mut DocumentRenderer,
        document: &Document,
        frame: i64,
        revisions: &LayerRevisions,
    ) -> usize {
        let plan = RenderPlan::new(document, Purpose::Display, 0);
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        renderer.render_plan(document, &plan, frame, Some(revisions), &mut pixmap);
        assert!(
            pixmap.data_as_u8_slice() == render(document, frame, 0).data_as_u8_slice(),
            "a reused layer is out of date"
        );
        renderer.layers_drawn()
    }

    #[test]
    fn still_layers_are_drawn_once_for_every_frame() {
        let (document, below, mut above) = two_layers();
        above.wobble = Some(Wobble::classic(0.0));
        let document = with_layers(&document, &[below, above]);
        let revisions = LayerRevisions::default();
        let mut renderer = DocumentRenderer::new(0);
        let drawn: Vec<usize> = (0..4)
            .map(|frame| cached(&mut renderer, &document, frame, &revisions))
            .collect();
        assert_eq!(drawn, [2, 1, 1, 1]);
    }

    #[test]
    fn an_outline_is_drawn_once_for_a_still_layer_and_again_only_when_it_changes() {
        use ugu_core::command;
        use ugu_core::history::History;

        let set = |width| {
            move |document: &Document| {
                command::update_layer(document, LayerId(2), |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.outline = Some(ops::Outline {
                            width,
                            color: ops::Rgba8([0, 200, 0, 255]),
                        });
                    }
                })
                .unwrap()
            }
        };
        let (document, below, mut above) = two_layers();
        above.wobble = Some(Wobble::classic(0.0));
        let mut history = History::new(with_layers(&document, &[below, above]), false);
        history.edit("Outline", set(3.0)).unwrap();
        let mut renderer = DocumentRenderer::new(0);
        cached(
            &mut renderer,
            history.document(),
            0,
            history.layer_revisions(),
        );
        let first = renderer.shown_surface(LayerId(2)).unwrap();
        assert_eq!(
            cached(
                &mut renderer,
                history.document(),
                1,
                history.layer_revisions()
            ),
            1,
            "only the wobbling layer is drawn"
        );
        assert!(Arc::ptr_eq(
            &first,
            &renderer.shown_surface(LayerId(2)).unwrap()
        ));

        history.edit("Outline", set(9.0)).unwrap();
        let drawn = cached(
            &mut renderer,
            history.document(),
            1,
            history.layer_revisions(),
        );
        assert_eq!(drawn, 0, "a new outline needs no new pixels of a layer");
        assert!(!Arc::ptr_eq(
            &first,
            &renderer.shown_surface(LayerId(2)).unwrap()
        ));
    }

    #[test]
    fn only_changed_layers_are_drawn_again() {
        use ugu_core::command;
        use ugu_core::history::History;

        let (document, below, above) = two_layers();
        let mut history = History::new(with_layers(&document, &[below, above]), false);
        let mut renderer = DocumentRenderer::new(0);
        let render_now = |renderer: &mut DocumentRenderer, history: &History| {
            cached(renderer, history.document(), 2, history.layer_revisions())
        };
        assert_eq!(render_now(&mut renderer, &history), 2);
        assert_eq!(render_now(&mut renderer, &history), 0);

        let stroke = document.store.strokes[&StrokeId(0)].clone();
        history
            .edit("Draw", |document| {
                command::draw(document, LayerId(2), stroke, false, None)
            })
            .unwrap();
        assert_eq!(render_now(&mut renderer, &history), 1);

        history
            .edit("Opacity", |document| {
                command::update_layer(document, LayerId(1), |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.opacity = 0.3;
                        paint.blend = Blend::Screen;
                    }
                })
                .unwrap()
            })
            .unwrap();
        assert_eq!(render_now(&mut renderer, &history), 0);

        history.undo().unwrap();
        history.undo().unwrap();
        assert_eq!(render_now(&mut renderer, &history), 1);
    }

    #[test]
    fn a_stopped_render_keeps_nothing_half_drawn() {
        let document = many_layers();
        let revisions = LayerRevisions::default();
        let plan = RenderPlan::new(&document, Purpose::Display, 0);
        for threads in [0, 8] {
            let stop = Arc::new(AtomicBool::new(true));
            let mut renderer = DocumentRenderer::new(threads);
            renderer.set_stop(stop.clone());
            let mut pixmap = Pixmap::new(96, 48);
            assert!(!renderer.render_plan(&document, &plan, 1, Some(&revisions), &mut pixmap));
            assert_eq!(renderer.surface_bytes(), 0);
            stop.store(false, Ordering::Relaxed);
            assert_eq!(
                cached(&mut renderer, &document, 1, &revisions),
                plan.layers.len()
            );
        }
    }

    /// Averages `shrink` × `shrink` blocks of `pixmap`.
    fn box_down(pixmap: &Pixmap, shrink: u32) -> Vec<f32> {
        let [width, height] = [pixmap.width(), pixmap.height()].map(u32::from);
        let size = scaled_size([width, height], shrink);
        let data = pixmap.data_as_u8_slice();
        let mut out = vec![0.0; (size[0] * size[1] * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let to = (((y / shrink) * size[0] + x / shrink) * 4) as usize;
                let from = ((y * width + x) * 4) as usize;
                for channel in 0..4 {
                    out[to + channel] += f32::from(data[from + channel]) / (shrink * shrink) as f32;
                }
            }
        }
        out
    }

    #[test]
    fn a_smaller_render_is_the_full_render_made_smaller() {
        let (base, below, above) = two_layers();
        // Lines 8 pixels wide over each other every 4 pixels: at a quarter
        // size, where edges of several layers share a pixel, their coverage
        // is averaged before it is combined, which a smaller render cannot
        // avoid. A misplaced or missing layer would differ by far more.
        let cases = [
            (with_layers(&base, &[below, above]), 3.0),
            (many_layers(), 20.0),
            (masked_work().0, 3.0),
            (moved_work(), 3.0),
            (reframed_work(false), 3.0),
            // Resampling what is drawn smaller is not resampling what is
            // drawn at full size, as in 2.2.13: 5.4 at 1/2 and 8.5 at 1/4.
            (reframed_work(true), 10.0),
        ];
        for (index, (document, limit)) in cases.into_iter().enumerate() {
            let plan = RenderPlan::new(&document, Purpose::Display, 0);
            let full = render(&document, 2, 0);
            for shrink in [2, 4] {
                let size = scaled_size(document.canvas, shrink).map(|edge| edge as u16);
                let mut small = Pixmap::new(size[0], size[1]);
                let mut renderer = DocumentRenderer::new(4);
                assert!(renderer.render_scaled(&document, &plan, 2, None, shrink, &mut small));
                let expected = box_down(&full, shrink);
                let mean = small
                    .data_as_u8_slice()
                    .iter()
                    .zip(&expected)
                    .map(|(a, b)| (f32::from(*a) - b).abs())
                    .sum::<f32>()
                    / expected.len() as f32;
                assert!(
                    mean < limit,
                    "case {index}, 1/{shrink} differs by {mean} on average"
                );
            }
        }
    }

    #[test]
    fn fewer_samples_keep_a_smaller_frame_within_the_same_limits() {
        let (base, below, above) = two_layers();
        let cases = [
            (with_layers(&base, &[below, above]), 3.0),
            (many_layers(), 20.0),
        ];
        for (document, limit) in cases {
            let plan = RenderPlan::new(&document, Purpose::Display, 0);
            let full = render(&document, 2, 0);
            for shrink in [2, 4] {
                let size = scaled_size(document.canvas, shrink).map(|edge| edge as u16);
                let mut small = Pixmap::new(size[0], size[1]);
                let mut renderer = DocumentRenderer::new(4);
                // Playback asks for less than this: under 2 × `shrink`.
                renderer.set_detail(FULL_DETAIL * 2 * shrink);
                assert!(renderer.render_scaled(&document, &plan, 2, None, shrink, &mut small));
                let expected = box_down(&full, shrink);
                let mean = small
                    .data_as_u8_slice()
                    .iter()
                    .zip(&expected)
                    .map(|(a, b)| (f32::from(*a) - b).abs())
                    .sum::<f32>()
                    / expected.len() as f32;
                assert!(
                    mean < limit,
                    "1/{shrink} with fewer samples differs by {mean} on average"
                );
            }
        }
    }

    #[test]
    fn layers_drawn_with_fewer_samples_are_not_reused_at_full_detail() {
        let (document, below, above) = two_layers();
        let document = with_layers(&document, &[below, above]);
        let revisions = LayerRevisions::default();
        let mut renderer = DocumentRenderer::new(0);
        let plan = RenderPlan::new(&document, Purpose::Display, 0);
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        renderer.set_detail(FULL_DETAIL * 2);
        renderer.render_plan(&document, &plan, 1, Some(&revisions), &mut pixmap);
        renderer.set_detail(FULL_DETAIL);
        assert_eq!(cached(&mut renderer, &document, 1, &revisions), 2);
    }

    #[test]
    fn a_thumbnail_fits_and_shows_the_layer_alone() {
        let document = many_layers();
        let mut renderer = DocumentRenderer::new(0);
        let mut seen = 0;
        for layer in &document.layers {
            if matches!(layer.kind, LayerKind::Group(_)) {
                continue;
            }
            let thumbnail = renderer.thumbnail(&document, layer.id, [48, 32]).unwrap();
            assert!(thumbnail.width() <= 48 && thumbnail.height() <= 32);
            let shrink = document.canvas[0]
                .div_ceil(48)
                .max(document.canvas[1].div_ceil(32));
            assert_eq!(
                [thumbnail.width(), thumbnail.height()].map(u32::from),
                scaled_size(document.canvas, shrink)
            );
            seen += usize::from(
                thumbnail
                    .data_as_u8_slice()
                    .chunks(4)
                    .any(|pixel| pixel[3] > 0),
            );
        }
        assert!(seen > 0);
    }

    #[test]
    fn regression_interrupted_group_has_no_thumbnail() {
        let mut doc = Document::new([16, 16]);
        doc.layers = vec![tree_group(
            10,
            Blend::Normal,
            std::mem::take(&mut doc.layers),
        )];
        let mut renderer = DocumentRenderer::new(0);
        renderer.set_stop(Arc::new(AtomicBool::new(true)));
        assert!(renderer.thumbnail(&doc, LayerId(10), [8, 8]).is_none());
    }

    #[test]
    fn a_group_thumbnail_is_the_group_drawn_alone_and_keeps_the_kept_surfaces() {
        let (mut base, below, mut above) = two_layers();
        // The two original lines only touch. Blend modes need overlapping ink.
        above.ops[0] = Op::Paint {
            stroke: line(&mut base, 20.0, 80.0, 20.0, BLUE, true),
            clip: None,
        };
        above.blend = Blend::Multiply;
        let grouped = |above: &PaintLayer, shown: bool| {
            let mut document = with_layers(&base, &[below.clone(), above.clone()]);
            for child in &mut document.layers {
                child.visible = shown;
            }
            let children = std::mem::take(&mut document.layers);
            document.layers = vec![Layer {
                id: LayerId(10),
                name: "Group".to_owned(),
                visible: false,
                reference: false,
                locked: false,
                mask: None,
                kind: LayerKind::Group(Group {
                    opacity: 0.25,
                    blend: Blend::Screen,
                    clip_to_below: false,
                    children,
                    cels: None,
                    keys: Default::default(),
                }),
            }];
            document
        };
        let document = grouped(&above, true);
        // Surfaces of another document, with the same layer ids, are kept.
        let other = many_layers();
        let mut renderer = DocumentRenderer::new(0);
        let plan = RenderPlan::new(&other, Purpose::Display, 0);
        let revisions = LayerRevisions::default();
        let mut full = Pixmap::new(96, 48);
        renderer.render_plan(&other, &plan, 1, Some(&revisions), &mut full);
        let kept = renderer.surface_bytes();
        assert!(kept > 0);
        let thumbnail = renderer
            .thumbnail(&document, LayerId(10), [48, 24])
            .unwrap();
        assert_eq!(renderer.surface_bytes(), kept);
        renderer.render_plan(&other, &plan, 1, Some(&revisions), &mut full);
        assert_eq!(renderer.layers_drawn(), 0, "the kept surfaces are reused");

        // The children as they are, blended as they are, at the size asked.
        let alone = with_layers(&base, &[below.clone(), above.clone()]);
        let mut expected = Pixmap::new(48, 24);
        DocumentRenderer::new(0).render_scaled(
            &alone,
            &RenderPlan::new(&alone, Purpose::Display, 0).without_wobble(),
            0,
            None,
            2,
            &mut expected,
        );
        assert_eq!(thumbnail.data_as_u8_slice(), expected.data_as_u8_slice());
        let normal = {
            let mut above = above.clone();
            above.blend = Blend::Normal;
            renderer
                .thumbnail(&grouped(&above, true), LayerId(10), [48, 24])
                .unwrap()
        };
        assert_ne!(normal.data_as_u8_slice(), thumbnail.data_as_u8_slice());

        // With every child hidden, nothing shows.
        let hidden = renderer
            .thumbnail(&grouped(&above, false), LayerId(10), [48, 24])
            .unwrap();
        assert!(
            hidden
                .data_as_u8_slice()
                .chunks(4)
                .all(|pixel| pixel[3] == 0)
        );
    }

    #[test]
    fn a_frame_over_the_budget_is_the_same_frame() {
        for document in [many_layers(), reframed_work(true)] {
            over_the_budget(&document);
        }
    }

    fn over_the_budget(document: &Document) {
        let mut opaque = document.clone();
        opaque.background = Rgba8([250, 245, 235, 255]);
        for document in [document, &opaque] {
            let plans = [
                RenderPlan::new(document, Purpose::Display, 0),
                RenderPlan::reference(document, crate::plan::Reference::Visible, 0),
            ];
            for plan in &plans {
                over_the_budget_as(document, plan);
            }
        }
    }

    fn over_the_budget_as(document: &Document, plan: &RenderPlan) {
        for shrink in [1, 2] {
            let size = scaled_size(document.canvas, shrink).map(|edge| edge as u16);
            for frame in [0, 3] {
                let mut kept = Pixmap::new(size[0], size[1]);
                DocumentRenderer::new(0)
                    .render_scaled(document, plan, frame, None, shrink, &mut kept);
                for threads in [0, 8] {
                    let mut renderer = DocumentRenderer::new(threads);
                    renderer.set_surface_budget(0);
                    let mut streamed = Pixmap::new(size[0], size[1]);
                    assert!(renderer.render_scaled(
                        document,
                        plan,
                        frame,
                        None,
                        shrink,
                        &mut streamed
                    ));
                    assert!(
                        streamed.data_as_u8_slice() == kept.data_as_u8_slice(),
                        "{:?} 1/{shrink} frame {frame} on {threads} threads",
                        plan.purpose
                    );
                    assert_eq!(renderer.surface_bytes(), 0);
                }
            }
        }
    }

    // With no paint, all allocated pixels are the mask's.
    fn check_mask_estimate(doc: &Document, editing: bool, shrink: u32, expected: usize) {
        let plan = if editing {
            RenderPlan::editing_mask(doc, LayerId(1), 0)
        } else {
            RenderPlan::new(doc, Purpose::Display, 0)
        };
        let mut renderer = DocumentRenderer::new(0);
        renderer.set_tile_edge(16);
        let [w, h] = scaled_size(doc.canvas, shrink).map(|v| v as u16);
        let mut display = Pixmap::new(w, h);
        assert!(renderer.render_scaled(doc, &plan, 0, None, shrink, &mut display));
        let allocated = renderer.mask_surface(LayerId(1)).map_or(0, |s| s.bytes());
        assert_eq!(allocated, expected, "{:?} at 1/{shrink}", doc.canvas);
        assert_eq!(surface_estimate(doc, &plan, shrink, 16), allocated);
    }

    #[test]
    fn mask_estimates_follow_the_plan_and_clip_the_last_tile_at_each_scale() {
        let mut doc = Document::new([85, 57]);
        doc.layers[0].mask = Some(LayerMask::reveal_all(doc.canvas));
        check_mask_estimate(&doc, false, 1, 0);
        check_mask_estimate(&doc, true, 1, 85 * 57 * 4);
        check_mask_estimate(&doc, true, 2, 43 * 29 * 4);
        doc.layers[0].mask.as_mut().unwrap().inverted = true;
        check_mask_estimate(&doc, false, 1, 85 * 57 * 4);
        doc.layers[0].mask.as_mut().unwrap().enabled = false;
        check_mask_estimate(&doc, false, 1, 0);

        let mut mask = LayerMask::hide_all(doc.canvas);
        mask.ops.push(solid(&mut doc, [68, 36, 4, 4], [255; 4]));
        doc.layers[0].mask = Some(mask);
        check_mask_estimate(&doc, false, 1, 16 * 16 * 4);
        // Inversion changes composition, not the stored mask surface.
        doc.layers[0].mask.as_mut().unwrap().inverted = true;
        check_mask_estimate(&doc, false, 2, 11 * 13 * 4);
    }

    #[test]
    fn mask_estimates_carry_the_initial_white_area_through_canvas_changes() {
        use ugu_core::{command, edit::commit, ops::Orientation};
        let mut doc = Document::new([8, 12]);
        doc.layers[0].mask = Some(LayerMask::reveal_all(doc.canvas));
        let crop = command::crop_canvas(&doc, [6, 6], [40, 32]);
        commit(&mut doc, crop).unwrap();
        check_mask_estimate(&doc, false, 1, 16 * 32 * 4);
        let resize = command::resample_image(&doc, [80, 64], Sampling::Smooth);
        commit(&mut doc, resize).unwrap();
        check_mask_estimate(&doc, false, 1, 32 * 48 * 4);
        let turn = command::orient_canvas(&doc, Orientation::RotateCw90);
        commit(&mut doc, turn).unwrap();
        check_mask_estimate(&doc, false, 1, 48 * 32 * 4);
        // At half size the antialias margin reaches the second tile row.
        check_mask_estimate(&doc, false, 2, 32 * 32 * 4);
    }

    /// Each layer paints within one 16-pixel tile but masks the whole canvas.
    fn small_ink_with_full_masks() -> Document {
        let mut doc = document();
        doc.layers.clear();
        for i in 0..4 {
            let x = 4 + i * 16;
            let fill = solid(&mut doc, [x, 4, 8, 8], RED);
            let mut layer = tree_layer(i as u32 + 1, vec![fill], |_| {});
            let mut mask = LayerMask::reveal_all(doc.canvas);
            mask.ops.push(Op::ClearSelection {
                mask: add_mask(&mut doc, [x, 4, 4, 8], |_, _| true),
            });
            mask.inverted = i % 2 == 1;
            layer.mask = Some(mask);
            doc.layers.push(layer);
        }
        doc.validate().unwrap();
        doc
    }

    #[test]
    fn full_masks_count_towards_the_surface_budget_and_stream_without_changing_pixels() {
        let doc = small_ink_with_full_masks();
        let plan = RenderPlan::new(&doc, Purpose::Display, 0);
        let mut renderer = DocumentRenderer::new(0);
        renderer.set_tile_edge(16);
        let mut full = Pixmap::new(96, 48);
        renderer.render(&doc, 0, Purpose::Display, &mut full);
        assert_eq!(at(&full, 5, 5), [0; 4]);
        assert_eq!(at(&full, 10, 5), RED);
        assert_eq!(at(&full, 21, 5), RED);
        let paint = 4 * 16 * 16 * 4;
        let masks = 4 * 96 * 48 * 4;
        assert_eq!(renderer.surface_bytes(), paint + masks);
        assert_eq!(surface_estimate(&doc, &plan, 1, 16), paint + masks);
        renderer.set_surface_budget(paint + masks);
        assert!(!renderer.over_budget(&doc, &plan, 1));
        let mut export = Pixmap::new(96, 48);
        renderer.render(&doc, 0, Purpose::Export, &mut export);
        assert!(export.data_as_u8_slice() == full.data_as_u8_slice());

        renderer.set_surface_budget(paint);
        assert!(renderer.over_budget(&doc, &plan, 1));
        for purpose in [Purpose::Display, Purpose::Export] {
            let mut out = Pixmap::new(96, 48);
            renderer.render(&doc, 0, purpose, &mut out);
            assert_eq!(renderer.surface_bytes(), 0);
            assert!(out.data_as_u8_slice() == full.data_as_u8_slice());
        }
        let id = LayerId(2);
        for plan in [plan, RenderPlan::editing_mask(&doc, id, 0)] {
            let mut out = Pixmap::new(96, 48);
            let split = renderer.split_plan(&doc, id, plan, None, &mut out).unwrap();
            assert!(split.layers.is_none());
            assert!(out.data_as_u8_slice() == full.data_as_u8_slice());
        }
    }

    #[test]
    fn a_reduced_split_releases_cached_paint_and_mask_surfaces() {
        let doc = small_ink_with_full_masks();
        let mut renderer = DocumentRenderer::new(0);
        let mut display = Pixmap::new(96, 48);
        let split = renderer
            .split(&doc, LayerId(2), 0, None, &mut display)
            .unwrap();
        assert!(split.layers.is_some());
        drop(split);
        assert!(!renderer.cache.is_empty() && !renderer.mask_cache.is_empty());
        let full = display.clone();
        renderer.set_surface_budget(0);
        let reduced = renderer
            .split(&doc, LayerId(2), 0, None, &mut display)
            .unwrap();
        assert!(reduced.layers.is_none());
        assert!(renderer.cache.is_empty() && renderer.mask_cache.is_empty());
        assert!(display.data_as_u8_slice() == full.data_as_u8_slice());
    }

    #[test]
    fn isolated_renders_keep_cached_paint_and_mask_surfaces_even_when_stopped() {
        let doc = small_ink_with_full_masks();
        let plan = RenderPlan::alone(&doc, LayerId(2), 0);
        for stopped in [false, true] {
            let mut renderer = DocumentRenderer::new(0);
            renderer.render(&doc, 0, Purpose::Display, &mut Pixmap::new(96, 48));
            let id = LayerId(1);
            let paint = renderer.surface(id).unwrap();
            let mask = renderer.mask_surface(id).unwrap();
            renderer.set_stop(Arc::new(AtomicBool::new(stopped)));
            assert_eq!(renderer.render_isolated(&doc, &plan).is_none(), stopped);
            assert!(Arc::ptr_eq(&paint, &renderer.surface(id).unwrap()));
            assert!(Arc::ptr_eq(&mask, &renderer.mask_surface(id).unwrap()));
        }
    }

    #[test]
    fn layer_mask_and_orient_canvas_match_across_cached_and_streamed_renders() {
        use ugu_core::ops::Orientation;

        let mut doc = Document::new([32, 24]);
        doc.background = Rgba8([0, 0, 0, 0]);
        let full = ugu_core::selection::Selection::all(doc.canvas).unwrap();
        doc.store.masks.insert(MaskId(1), full.mask().clone());
        let left_half = ugu_core::selection::Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([0.0, 0.0], [16.0, 24.0]),
            doc.canvas,
        )
        .unwrap();
        doc.store.masks.insert(MaskId(2), left_half.mask().clone());

        // Paint layer filled red, masked to left half only.
        if let LayerKind::Paint(paint) = &mut doc.layers[0].kind {
            paint.ops.push(Op::Fill {
                follow: None,
                coverage: MaskId(1),
                color: Rgba8([255, 0, 0, 255]),
                antialias: false,
                clip: None,
                behind: false,
                pattern: None,
            });
        }
        let mut mask = LayerMask::hide_all(doc.canvas);
        mask.ops.push(Op::Fill {
            follow: None,
            coverage: MaskId(2),
            color: Rgba8([255, 255, 255, 255]),
            antialias: false,
            clip: None,
            behind: false,
            pattern: None,
        });
        doc.layers[0].mask = Some(mask);

        let rendered = render(&doc, 0, 0);
        let px = |p: &Pixmap, x: usize, y: usize| {
            p.data_as_u8_slice().as_chunks::<4>().0[y * usize::from(p.width()) + x]
        };
        assert_eq!(px(&rendered, 4, 12), [255, 0, 0, 255]);
        assert_eq!(px(&rendered, 24, 12), [0, 0, 0, 0]);

        // Streamed (over budget) matches cached pixel-for-pixel.
        let plan = RenderPlan::new(&doc, Purpose::Export, 0);
        over_the_budget_as(&doc, &plan);

        // Rotate 90 CW swaps dimensions to 24x32 and rotates masked red region to top half.
        let changes = ugu_core::command::orient_canvas(&doc, Orientation::RotateCw90);
        ugu_core::edit::commit(&mut doc, changes).unwrap();
        assert_eq!(doc.canvas, [24, 32]);
        let rotated = render(&doc, 0, 0);
        assert_eq!([rotated.width(), rotated.height()], [24, 32]);
        assert_eq!(px(&rotated, 12, 4), [255, 0, 0, 255]);
        assert_eq!(px(&rotated, 12, 24), [0, 0, 0, 0]);
    }
}
