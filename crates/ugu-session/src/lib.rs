// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! One open document and what the user is doing with it: the stroke being
//! drawn, the current layer and frame, and the history that every change
//! goes through. The tools are the window's, handed in when an edit starts.
//!
//! Input reaches the session in document pixels; what is drawn goes into the
//! current layer's own pixels, taken back through its move on the frame
//! shown. A stroke is held here until the pen lifts and is then committed as
//! one edit; a cancelled stroke leaves nothing behind.

mod animating;
mod clipboard;
mod filling;
mod gradienting;
mod placing;
mod restyling;
mod selecting;
mod shaping;
pub mod stabilizer;
mod symmetry;
mod tools;
mod transforming;

use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;

use ugu_core::brush::{self, Preset};
use ugu_core::command;
use ugu_core::document::{Document, Layer, LayerId, LayerKind, LayerMask, limits};
use ugu_core::edit::Change;
use ugu_core::edit::{EditError, Outcome};
use ugu_core::filter::Effect;
use ugu_core::history::{History, LayerRevisions, StateId};
use ugu_core::ops::{Affine, AssetId, Rgba8, Sampling, Wobble};
use ugu_core::store::{self, Asset, Brush, BrushEngine, Point, Stroke};

use crate::animating::OnCel;
pub use crate::animating::Posing;
pub use crate::filling::{FillError, FillSettings, Reads};
pub use crate::gradienting::{
    GRADIENT_PRESETS, GradientBackdrop, GradientPreset, GradientSettings, SavedGradient,
};
pub use crate::placing::{Placed, TextDrawing, TextSettings, TextStyle};
pub use crate::selecting::{Lasso, ShapeKind};
pub use crate::shaping::{Drag, Shape, ShapeFill, ShapePaint, ShapeSettings, outline};
use crate::stabilizer::Stabilizer;
pub use crate::symmetry::Symmetry;
pub use crate::tools::{
    BlendSettings, Brushes, ColorHistory, Kept, MyBrush, PickSource, PressureCurve, Tools, is_pixel,
};
pub use crate::transforming::{Bake, Ended, Pending, PixelMove, PixelTransform};
use ugu_core::selection::Selection;

/// Points closer than this to the last kept one are dropped, as in 2.2.13.
const MIN_POINT_DISTANCE: f64 = 0.75;

/// What an added layer is, for its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named {
    Layer,
    Group,
    AnimationFolder,
    Cel,
    GradientLayer,
    GradientMap,
    Screentone,
    HueSaturation,
    BrightnessContrast,
    LevelCorrection,
    ToneCurve,
    ColorBalance,
    GaussianBlur,
}

/// Names an added layer, group, animation folder or cel by its number, in
/// the window's language: 2.2.13 named them in the interface's.
pub type Namer = fn(Named, u32) -> String;

/// The English names, as "Layer 2", until the window gives its own.
pub fn english(named: Named, number: u32) -> String {
    let word = match named {
        Named::Layer => "Layer",
        Named::Group => "Group",
        Named::AnimationFolder => "Animation",
        Named::Cel => "Cel",
        Named::GradientLayer => "Gradient",
        Named::GradientMap => "Gradient map",
        Named::Screentone => "Screentone",
        Named::HueSaturation => "Hue/Saturation",
        Named::BrightnessContrast => "Brightness/Contrast",
        Named::LevelCorrection => "Level correction",
        Named::ToneCurve => "Tone curve",
        Named::ColorBalance => "Color balance",
        Named::GaussianBlur => "Gaussian blur",
    };
    format!("{word} {number}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Eraser,
    /// Blends, blurs or smears existing pixels along a wobbled stroke (`J`).
    Blend,
    Select,
    Wand,
    Fill,
    /// Lays a gradient dragged from one end to the other.
    Gradient,
    Text,
    Eyedropper,
    Shape,
    /// Moves, turns and scales the current layer on the frame shown.
    Move,
    /// Places the symmetry ruler on the canvas.
    Symmetry,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolSettings {
    pub width: f32,
    /// The brush tool's own setting, which its presets follow; an eraser
    /// takes its preset's.
    pub antialias: bool,
    /// 0 (off) to 1.
    pub stabilizer: f32,
    /// How opaque the whole stroke is, in place of its preset's; a pixel
    /// brush draws opaque whatever it is.
    pub opacity: f32,
    /// The brush tool's fade length, 0 for none; see `Brush::fade`.
    pub fade: f32,
    /// What the stroke is drawn with.
    pub preset: Preset,
}

impl ToolSettings {
    /// 2.2.13's ink pen: width 6, aliased.
    pub const PEN: Self = Self {
        width: 6.0,
        antialias: false,
        stabilizer: 0.0,
        opacity: brush::BRUSHES[0].brush.opacity,
        fade: 0.0,
        preset: brush::BRUSHES[0],
    };
    /// 2.2.13's hard eraser.
    pub const ERASER: Self = Self {
        width: 6.0,
        antialias: true,
        stabilizer: 0.0,
        opacity: brush::ERASERS[0].brush.opacity,
        fade: 0.0,
        preset: brush::ERASERS[0],
    };
}

/// One pointer sample in document pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InputPoint {
    pub position: [f64; 2],
    /// `None` for devices without pressure, such as a mouse.
    pub pressure: Option<f32>,
    /// Milliseconds on any steady clock.
    pub time: f64,
}

/// Why a stroke cannot start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeRefused {
    NoLayer,
    MaskTarget,
    DisabledMask,
    HiddenLayer,
    /// The current layer, or a group holding it, is locked.
    LockedLayer,
    /// The pending transform or placed text cannot be applied first.
    Pending,
    /// The selection covers none of the current layer's own pixels on this
    /// frame.
    OutsideSelection,
    /// The tool cannot be used in pixel mode.
    PixelMode,
    /// Where it begins is past the farthest of the layer's own pixels a
    /// point can be stored at, as on a layer shrunk far.
    OutOfReach,
}

/// The stroke being drawn.
#[derive(Clone, Debug)]
pub struct LiveStroke {
    pub layer: LayerId,
    pub erase: bool,
    /// True when drawing/erasing onto the layer's non-destructive mask.
    pub on_mask: bool,
    /// When `Some`, commits as [`ugu_core::ops::Op::Blend`] (`mode, strength, stretch`).
    pub blend: Option<(ugu_core::ops::BlendBrushMode, f32, f32)>,
    /// Everything of the stroke but its points.
    pub template: Stroke,
    /// In the layer's own pixels.
    pub points: Vec<Point>,
    /// Set when the last point was replaced rather than added, so a display
    /// that drew it must draw from the point before.
    pub replaced_last: bool,
    /// The selection the stroke is cut to, in the layer's own pixels.
    pub clip: Option<Arc<Selection>>,
    /// From document pixels to the layer's, as when the stroke began.
    to_layer: Option<Affine>,
    stabilizer: Stabilizer,
    /// The pressure setting when the stroke began, which it keeps.
    uses_pressure: bool,
    pressure_curve: PressureCurve,
    /// The shape dragged out, for a stroke the shape tool draws.
    shaping: Option<shaping::Shaping>,
    /// Whether the stroke itself is drawn; a shape that is only filled
    /// draws none.
    pub outlined: bool,
    /// The area a shape fills, in the layer's own pixels.
    pub fill: Option<Vec<[f64; 2]>>,
    /// The strokes the symmetry ruler draws with this one, drawn after it.
    pub copies: Vec<CopiedStroke>,
    /// The image the stroke's tip is, when the document does not hold it
    /// yet; it goes in with the stroke.
    pub tip: Option<(AssetId, Asset)>,
}

/// A stroke the symmetry ruler repeats as the one drawn by hand goes.
#[derive(Clone, Debug)]
pub struct CopiedStroke {
    /// Its own seed, so that it wobbles as a stroke of its own.
    pub template: Stroke,
    /// The hand-drawn stroke's points moved, in the layer's own pixels.
    pub points: Vec<Point>,
    /// From the hand-drawn stroke's layer pixels to this one's.
    transform: Affine,
}

impl LiveStroke {
    /// Brings the copies' points up to the stroke's own after its last
    /// point was added or replaced.
    fn copy_last(&mut self) {
        let last = *self.points.last().expect("a stroke starts with a point");
        let kept = self.points.len() - 1;
        for copy in &mut self.copies {
            copy.points.truncate(kept);
            let moved = copy.transform.apply([f64::from(last.x), f64::from(last.y)]);
            copy.points.push(point(moved, last.pressure));
        }
    }

    /// Puts a straight line from `from` (layer pixels) before the stroke's
    /// only point, all at that point's pressure. Its points are as far apart
    /// as a shape's outline, so that the line wobbles along its length.
    fn join_from(&mut self, from: [f64; 2]) {
        let [first] = self.points[..] else {
            unreachable!("joined as it begins");
        };
        let to = [f64::from(first.x), f64::from(first.y)];
        if distance(from, &first) < MIN_POINT_DISTANCE {
            return;
        }
        let mut line = shaping::dense(&[from, to]);
        line.pop();
        self.points = line
            .into_iter()
            .map(|position| point(position, first.pressure))
            .chain(std::iter::once(first))
            .collect();
        for copy in &mut self.copies {
            copy.points = self
                .points
                .iter()
                .map(|kept| {
                    let moved = copy.transform.apply([f64::from(kept.x), f64::from(kept.y)]);
                    point(moved, kept.pressure)
                })
                .collect();
        }
    }

    fn last_pressure(&self) -> f32 {
        self.points
            .last()
            .expect("a stroke starts with a point")
            .pressure
    }

    /// Continue along the filtered tangent, bending toward the actual lift
    /// without delaying the commit or modifying the previewed points.
    fn finish_curve(&mut self, end: [f64; 2], pressure: f32) {
        if !end.iter().all(|v| v.is_finite()) {
            return;
        }
        let Some(control) = self.stabilizer.lift_control() else {
            return;
        };
        let last = self.points.last().expect("a stroke starts with a point");
        let start = [f64::from(last.x), f64::from(last.y)];
        let longest = distance(control, last).max((end[0] - control[0]).hypot(end[1] - control[1]));
        // The maximum derivative of a quadratic is twice the longer control edge.
        let steps = (2. * longest / 4.).ceil() as usize;
        let steps = steps
            .min(32)
            .min(store::limits::POINTS_PER_STROKE.saturating_sub(self.points.len()));
        for step in 1..steps {
            let t = step as f64 / steps as f64;
            let u = 1. - t;
            let pos = std::array::from_fn(|i| {
                u * u * start[i] + 2. * u * t * control[i] + t * t * end[i]
            });
            if distance(pos, self.points.last().unwrap()) >= MIN_POINT_DISTANCE {
                self.points.push(point(pos, pressure));
                self.copy_last();
            }
        }
    }

    /// Puts the end on the raw lift position rather than the smoothed one:
    /// replaces the last point when it is close or the stroke is full,
    /// otherwise adds one.
    pub fn finish(&mut self, position: [f64; 2], pressure: f32) {
        if !position.iter().all(|v| v.is_finite()) {
            return;
        }
        let end = point(position, pressure);
        let last = *self.points.last().expect("a stroke starts with a point");
        if self.points.len() >= store::limits::POINTS_PER_STROKE
            || distance(position, &last) < MIN_POINT_DISTANCE
        {
            let last = self.points.last_mut().expect("not empty");
            self.replaced_last = *last != end;
            *last = end;
        } else {
            self.replaced_last = false;
            self.points.push(end);
        }
        self.copy_last();
    }
}

pub struct Session {
    history: History,
    layer: LayerId,
    /// All selected layers, always holding `self.layer` when it exists.
    selected_layers: Vec<LayerId>,
    /// Where a Shift range selection in the layer list starts from.
    layer_anchor: LayerId,
    frame: i64,
    live: Option<LiveStroke>,
    pending: Option<Pending>,
    /// The text the text tool places.
    pub text_content: String,
    placed: Option<Placed>,
    /// How the pending transform and placed text are applied.
    style: Style,
    /// The colours drawn, filled and written with since last taken.
    used: Vec<Rgba8>,
    ended: Option<Ended>,
    lasso: Option<Lasso>,
    seeds: RandomState,
    strokes_started: u64,
    /// Where the last stroke drawn by hand lifted, in document pixels, for
    /// `begin_joined_stroke`.
    stroke_end: Option<[f64; 2]>,
    posing: Vec<Posing>,
    /// The folder the stroke or fill under way draws through.
    on_cel: Option<OnCel>,
    /// The symmetry ruler, set for a canvas of `symmetry_canvas`.
    symmetry: Symmetry,
    symmetry_canvas: [u32; 2],
    namer: Namer,
    /// When true, strokes target the current layer's non-destructive mask.
    editing_mask: bool,
}

/// The window's tools as last handed in with `Session::use_tools`, for the
/// work that waits: a pending transform and placed text.
#[derive(Clone, Debug, PartialEq)]
struct Style {
    sampling: Sampling,
    text: TextStyle,
}

impl Session {
    /// Opens `document` with its top layer current; `saved` is whether it is
    /// already on disk as it is.
    pub fn new(document: Document, saved: bool) -> Self {
        let layer = top_paint_layer(&document.layers).unwrap_or(LayerId(0));
        let canvas = document.canvas;
        let mut session = Self {
            history: History::new(document, saved),
            layer,
            selected_layers: vec![layer],
            layer_anchor: layer,
            frame: 0,
            live: None,
            pending: None,
            text_content: String::new(),
            placed: None,
            style: Style {
                sampling: Sampling::Smooth,
                text: TextStyle::of(&Tools::default(), false),
            },
            used: Vec::new(),
            ended: None,
            lasso: None,
            seeds: RandomState::new(),
            strokes_started: 0,
            stroke_end: None,
            posing: Vec::new(),
            on_cel: None,
            symmetry: Symmetry::new(canvas),
            symmetry_canvas: canvas,
            namer: english,
            editing_mask: false,
        };
        session.use_tools(&Tools::default());
        session
    }

    /// Names what is added from now on with `namer`.
    pub fn set_namer(&mut self, namer: Namer) {
        self.namer = namer;
    }

    fn name_of(&self, kind: Named, number: u32) -> String {
        (self.namer)(kind, number)
    }

    /// The name for `kind` with the lowest number no layer has.
    fn first_free_name(&self, kind: Named) -> String {
        (1..)
            .map(|number| self.name_of(kind, number))
            .find(|name| !named(&self.document().layers, name))
            .expect("fewer layers than numbers")
    }

    /// The symmetry ruler. Its centre keeps its place on the canvas, as a
    /// share of each side, when the canvas changes size, undone or not.
    pub fn symmetry(&self) -> Symmetry {
        let canvas = self.document().canvas;
        if canvas == self.symmetry_canvas {
            return self.symmetry;
        }
        let mut symmetry = self.symmetry;
        for ((centre, now), then) in symmetry
            .centre
            .iter_mut()
            .zip(canvas)
            .zip(self.symmetry_canvas)
        {
            *centre *= f64::from(now) / f64::from(then);
        }
        symmetry
    }

    /// Sets the symmetry ruler, which applies from the next stroke. It is
    /// the window's and no edit of the document.
    pub fn set_symmetry(&mut self, symmetry: Symmetry) {
        self.symmetry = symmetry;
        self.symmetry_canvas = self.document().canvas;
    }

    pub fn document(&self) -> &Document {
        self.history.document()
    }

    /// Takes the window's `tools` as what a pending transform and placed
    /// text are applied with. Called whenever they may have changed.
    pub fn use_tools(&mut self, tools: &Tools) {
        self.style = Style {
            sampling: tools.transform_sampling,
            text: TextStyle::of(tools, self.pixel_mode()),
        };
    }

    /// The colours drawn, filled and written with since last asked, oldest
    /// first, for the colour history.
    pub fn take_used_colors(&mut self) -> Vec<Rgba8> {
        std::mem::take(&mut self.used)
    }

    /// The history, with a pending transform applied first.
    fn history_mut(&mut self) -> Result<&mut History, EditError> {
        self.settle()?;
        Ok(&mut self.history)
    }

    /// Goes up on every change, undo and redo included.
    pub fn revision(&self) -> u64 {
        self.history.revision()
    }

    /// What each layer's own pixels are made from.
    pub fn layer_revisions(&self) -> &LayerRevisions {
        self.history.layer_revisions()
    }

    pub fn state(&self) -> StateId {
        self.history.state()
    }

    /// A pending transform or placed text counts as an unsaved change.
    pub fn is_dirty(&self) -> bool {
        self.history.is_dirty() || self.pending.is_some() || self.placed.is_some()
    }

    pub fn mark_saved(&mut self, state: StateId) {
        self.history.mark_saved(state);
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.history.undo_label()
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.history.redo_label()
    }

    pub fn current_layer(&self) -> LayerId {
        self.layer
    }

    /// All selected layers, always including `current_layer` when valid.
    pub fn selected_layers(&self) -> &[LayerId] {
        &self.selected_layers
    }

    pub fn is_layer_selected(&self, id: LayerId) -> bool {
        self.selected_layers.contains(&id)
    }

    /// Selected layers in bottom-to-top document order, leaving out any whose
    /// ancestor group is also selected.
    pub fn top_selected_layers(&self) -> Vec<LayerId> {
        fn collect(layers: &[Layer], selected: &[LayerId], out: &mut Vec<LayerId>) {
            for layer in layers {
                if selected.contains(&layer.id) {
                    out.push(layer.id);
                    continue;
                }
                if let LayerKind::Group(group) = &layer.kind {
                    collect(&group.children, selected, out);
                }
            }
        }
        let mut out = Vec::new();
        collect(&self.document().layers, &self.selected_layers, &mut out);
        out
    }

    pub(crate) fn set_single_layer(&mut self, id: LayerId) {
        if self.layer != id {
            self.editing_mask = false;
        }
        self.layer = id;
        self.selected_layers.clear();
        self.selected_layers.push(id);
        self.layer_anchor = id;
    }

    fn target_mask(&self) -> Option<&LayerMask> {
        if !self.editing_mask {
            return None;
        }
        self.document().layer(self.layer)?.mask.as_ref()
    }

    pub fn editing_mask(&self) -> bool {
        self.target_mask().is_some()
    }

    pub fn set_editing_mask(&mut self, on: bool) {
        if on != self.editing_mask() {
            self.drop_live();
            self.lasso = None;
        }
        self.editing_mask = on
            && self
                .document()
                .layer(self.layer)
                .is_some_and(|l| l.mask.is_some());
    }

    pub fn select_layer(&mut self, id: LayerId) -> Result<(), EditError> {
        if self.document().layer(id).is_some()
            && (id != self.layer || self.selected_layers.len() != 1)
        {
            if id != self.layer {
                self.settle()?;
            }
            self.set_single_layer(id);
        }
        Ok(())
    }

    /// Selects every layer between the anchor and `target` in `visible_order`,
    /// keeping the anchor so further Shift-clicks extend or shrink from it.
    pub fn select_layer_range(
        &mut self,
        target: LayerId,
        visible_order: &[LayerId],
    ) -> Result<(), EditError> {
        if self.document().layer(target).is_none() {
            return Ok(());
        }
        if target != self.layer {
            self.settle()?;
        }
        let anchor = visible_order.iter().position(|id| *id == self.layer_anchor);
        let end = visible_order.iter().position(|id| *id == target);
        if let (Some(anchor), Some(end)) = (anchor, end) {
            let (from, to) = (anchor.min(end), anchor.max(end));
            let picked: Vec<LayerId> = visible_order[from..=to]
                .iter()
                .copied()
                .filter(|id| self.document().layer(*id).is_some())
                .collect();
            if !picked.is_empty() {
                self.editing_mask &= self.layer == target;
                self.selected_layers = picked;
                self.layer = target;
                return Ok(());
            }
        }
        self.set_single_layer(target);
        Ok(())
    }

    /// Adds `id` to the selected layers or removes it, always keeping at
    /// least one layer selected.
    pub fn toggle_layer_selected(&mut self, id: LayerId) -> Result<(), EditError> {
        if self.document().layer(id).is_none() {
            return Ok(());
        }
        if let Some(at) = self.selected_layers.iter().position(|each| *each == id) {
            if self.selected_layers.len() == 1 {
                return Ok(());
            }
            if id == self.layer {
                self.settle()?;
            }
            self.selected_layers.remove(at);
            if self.layer == id {
                self.editing_mask = false;
                self.layer = *self.selected_layers.last().expect("at least one");
            }
            self.layer_anchor = self.layer;
        } else {
            self.settle()?;
            self.selected_layers.push(id);
            self.editing_mask = false;
            self.layer = id;
            self.layer_anchor = id;
        }
        Ok(())
    }

    pub fn frame(&self) -> i64 {
        self.frame
    }

    /// Any frame number; the document's frames repeat. A cel being edited
    /// gives way to the one its folder shows on the new frame.
    pub fn set_frame(&mut self, frame: i64) -> Result<(), EditError> {
        if frame != self.frame {
            self.settle()?;
            self.posing.clear();
        }
        self.frame = frame;
        self.follow_cel();
        Ok(())
    }

    pub fn live(&self) -> Option<&LiveStroke> {
        self.live.as_ref()
    }

    /// Refuses changing what `id` shows, or where, while it is locked.
    pub(crate) fn unlocked(&self, id: LayerId) -> Result<(), EditError> {
        if self.document().locked(id) {
            return Err(EditError::Locked(id));
        }
        Ok(())
    }

    pub fn set_alpha_lock(&mut self, enabled: bool) -> Result<Outcome, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let layer = self.layer;
        self.unlocked(layer)?;
        let Some(LayerKind::Paint(paint)) = self.document().layer(layer).map(|l| &l.kind) else {
            return Err(EditError::NotPaintLayer(layer));
        };
        if paint.alpha_locked() == enabled {
            return Ok(Outcome::NoChange);
        }
        let index = paint.ops.len();
        self.history_mut()?.edit("Lock transparent pixels", |_| {
            vec![ugu_core::edit::Change::InsertOp {
                layer,
                index,
                op: ugu_core::ops::Op::AlphaLock(enabled),
            }]
        })
    }

    /// Whether the current layer can be drawn on.
    fn can_paint(&self) -> Result<(), StrokeRefused> {
        if let Some(mask) = self.target_mask() {
            self.check_visible_unlocked(self.layer)?;
            if !mask.enabled {
                return Err(StrokeRefused::DisabledMask);
            }
            return Ok(());
        }
        self.can_paint_layer(self.layer)
    }

    fn can_paint_layer(&self, id: LayerId) -> Result<(), StrokeRefused> {
        if !matches!(
            self.document().layer(id).map(|layer| &layer.kind),
            Some(LayerKind::Paint(_))
        ) {
            return Err(StrokeRefused::NoLayer);
        }
        self.check_visible_unlocked(id)
    }

    fn check_visible_unlocked(&self, id: LayerId) -> Result<(), StrokeRefused> {
        if !shown(&self.document().layers, id) {
            return Err(StrokeRefused::HiddenLayer);
        }
        if self.document().locked(id) {
            return Err(StrokeRefused::LockedLayer);
        }
        Ok(())
    }

    /// Whether the current layer can be drawn on directly, or through an
    /// animation folder that targets its exposed cel or auto-creates one.
    pub fn can_paint_here(&self) -> bool {
        let allowed = self.can_paint().is_ok();
        if allowed || self.editing_mask() {
            return allowed;
        }
        let Some(folder) = self.folder().filter(|&folder| folder == self.layer) else {
            return false;
        };
        if !shown(&self.document().layers, folder) || self.document().locked(folder) {
            return false;
        }
        match self.exposed(folder) {
            Some(cel) => self.can_paint_layer(cel).is_ok(),
            None => true,
        }
    }

    /// Starts a stroke with the current tool of `tools`: the eraser, else
    /// the brush, of the brushes for the document's mode; the brush erases
    /// too while the colour is the transparent one. Applies a pending
    /// transform or placed text first, so the stroke is cut to the selection
    /// as they leave it.
    pub fn begin_stroke(&mut self, tools: &Tools, input: InputPoint) -> Result<(), StrokeRefused> {
        self.start_stroke(tools, input, true)
    }

    /// `begin_stroke`, starting with a straight line from where the last
    /// stroke drawn by hand lifted, as Shift and a press do in Photoshop.
    /// Without such a stroke it is `begin_stroke`.
    pub fn begin_joined_stroke(
        &mut self,
        tools: &Tools,
        input: InputPoint,
    ) -> Result<(), StrokeRefused> {
        let from = self.stroke_end;
        self.start_stroke(tools, input, true)?;
        if let Some(from) = from {
            let from = into(self.live.as_ref().expect("just begun").to_layer, from);
            if !within_reach(from) {
                self.drop_live();
                return Err(StrokeRefused::OutOfReach);
            }
            self.live.as_mut().expect("just begun").join_from(from);
        }
        Ok(())
    }

    /// Where `begin_joined_stroke` would start its line, in document
    /// pixels.
    pub fn stroke_end(&self) -> Option<[f64; 2]> {
        self.stroke_end
    }

    /// `begin_stroke`, with the symmetry ruler's copies when `repeated`.
    pub(crate) fn start_stroke(
        &mut self,
        tools: &Tools,
        input: InputPoint,
        repeated: bool,
    ) -> Result<(), StrokeRefused> {
        self.drop_live();
        self.lasso = None;
        let on_mask = self.editing_mask();
        if on_mask {
            self.can_paint()?;
            if tools.tool == Tool::Blend {
                return Err(StrokeRefused::MaskTarget);
            }
            self.settle().map_err(|_| StrokeRefused::Pending)?;
        } else {
            if tools.tool == Tool::Blend && self.pixel_mode() {
                return Err(StrokeRefused::PixelMode);
            }
            // A folder draws on its cel, which may not be there yet.
            if self.folder() != Some(self.layer) {
                self.can_paint()?;
            } else if self
                .document()
                .locked(self.exposed(self.layer).unwrap_or(self.layer))
            {
                return Err(StrokeRefused::LockedLayer);
            }
            self.settle().map_err(|_| StrokeRefused::Pending)?;
            self.draw_on_cel().map_err(|_| StrokeRefused::NoLayer)?;
        }
        let clip = self.stroke_clip();
        if clip.is_err() {
            self.drop_cel();
        }
        let clip = clip?;
        let to_layer = if on_mask {
            None
        } else {
            self.layer_transform()
                .and_then(|transform| transform.inverse())
        };
        let settings = *tools.stroke(self.pixel_mode());
        let is_blend = !on_mask && tools.tool == Tool::Blend;
        let erase = !is_blend && (tools.tool == Tool::Eraser || tools.transparent);
        if !on_mask && erase && self.document().alpha_locked(self.layer) {
            self.drop_cel();
            return Err(StrokeRefused::LockedLayer);
        }
        self.strokes_started += 1;
        // A pixel brush draws whole pixels, a whole number of them wide.
        let pixel = !is_blend && settings.preset.brush.engine == BrushEngine::Pixel;
        let width = if is_blend {
            tools.blend.width
        } else if pixel {
            settings.width.round()
        } else {
            settings.width
        };
        let template = Stroke {
            // The shape tool's outlines and erasing keep their own shapes.
            pattern: tools
                .pattern
                .filter(|_| !on_mask && tools.tool == Tool::Pen && !erase),
            points: Arc::from([]),
            color: if on_mask {
                Rgba8([255, 255, 255, 255])
            } else if erase || is_blend {
                Rgba8([0, 0, 0, 255])
            } else {
                tools.color
            },
            width: width.clamp(
                *store::limits::STROKE_WIDTH.start(),
                *store::limits::STROKE_WIDTH.end(),
            ),
            brush: if is_blend {
                Brush {
                    engine: BrushEngine::Airbrush,
                    hardness: tools.blend.hardness,
                    spacing: tools.blend.spacing,
                    size_dynamics: tools.blend.size_dynamics,
                    opacity_dynamics: tools.blend.opacity_dynamics,
                    antialias: true,
                    ..Brush::DEFAULT
                }
            } else {
                Brush {
                    antialias: settings.antialias && !pixel,
                    opacity: if pixel {
                        settings.preset.brush.opacity
                    } else {
                        settings.opacity.clamp(0.01, 1.0)
                    },
                    // Drawn by hand alone: a shape or an eraser stroke stays whole.
                    fade: if tools.tool == Tool::Pen && !pixel {
                        settings.fade
                    } else {
                        0.0
                    },
                    taper_start: if tools.tool == Tool::Pen && !pixel {
                        settings.preset.brush.taper_start
                    } else {
                        0.0
                    },
                    taper_end: if tools.tool == Tool::Pen && !pixel {
                        settings.preset.brush.taper_end
                    } else {
                        0.0
                    },
                    ..settings.preset.brush
                }
            },
            seed: self.seeds.hash_one(self.strokes_started),
        };
        let blend =
            is_blend.then_some((tools.blend.mode, tools.blend.strength, tools.blend.stretch));
        let stab = if is_blend {
            tools.blend.stabilizer
        } else {
            settings.stabilizer
        };
        let position = into(to_layer, input.position);
        if !within_reach(position) {
            self.drop_cel();
            return Err(StrokeRefused::OutOfReach);
        }
        // The ruler is on the canvas as shown; the copies are found in the
        // layer's own pixels by way of it.
        let from_layer = self.layer_transform().filter(|_| to_layer.is_some());
        let ruler = if repeated {
            self.symmetry().copies()
        } else {
            Vec::new()
        };
        let copies = ruler
            .into_iter()
            .map(|copy| {
                let transform = from_layer
                    .unwrap_or(Affine::IDENTITY)
                    .then(copy)
                    .then(to_layer.unwrap_or(Affine::IDENTITY));
                self.strokes_started += 1;
                CopiedStroke {
                    template: Stroke {
                        seed: self.seeds.hash_one(self.strokes_started),
                        ..template.clone()
                    },
                    points: Vec::new(),
                    transform,
                }
            })
            .collect();
        let tip = template
            .brush
            .tip_image()
            .filter(|id| !self.document().store.assets.contains_key(id))
            .and_then(|id| tools.tip(id).map(|asset| (id, asset.clone())));
        let mut live = LiveStroke {
            layer: self.layer,
            erase,
            on_mask,
            blend,
            template,
            points: vec![point(
                position,
                pressure_with_curve(input.pressure, tools.uses_pressure, tools.pressure_curve),
            )],
            replaced_last: false,
            clip,
            to_layer,
            stabilizer: Stabilizer::new(stab, position, input.time)
                .adjust_by_speed(tools.stabilize_by_speed),
            uses_pressure: tools.uses_pressure,
            pressure_curve: tools.pressure_curve,
            shaping: None,
            outlined: true,
            fill: None,
            copies,
            tip,
        };
        live.copy_last();
        self.live = Some(live);
        Ok(())
    }

    /// The selection a stroke on the current layer is cut to, in its own
    /// pixels.
    fn stroke_clip(&self) -> Result<Option<Arc<Selection>>, StrokeRefused> {
        self.can_paint()?;
        if self.editing_mask() {
            return Ok(self.clip());
        }
        match self.clip() {
            Some(selection) => self
                .in_layer(&selection)
                .map(Some)
                .ok_or(StrokeRefused::OutsideSelection),
            None => Ok(None),
        }
    }

    /// Returns whether the point was kept.
    pub fn extend_stroke(&mut self, input: InputPoint) -> bool {
        if !input.position.iter().all(|v| v.is_finite()) {
            return false;
        }
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        live.replaced_last = false;
        if live.points.len() >= store::limits::POINTS_PER_STROKE {
            return false;
        }
        let local = into(live.to_layer, input.position);
        if !local.iter().all(|v| v.is_finite()) {
            return false;
        }
        let position = live.stabilizer.update(local, input.time);
        let last = live.points.last().expect("a stroke starts with a point");
        let step = distance(position, last);
        if !position.iter().all(|v| v.is_finite()) || !step.is_finite() || step < MIN_POINT_DISTANCE
        {
            return false;
        }
        live.points.push(point(
            position,
            pressure_with_curve(input.pressure, live.uses_pressure, live.pressure_curve),
        ));
        live.copy_last();
        true
    }

    /// Ends the stroke where the pen lifted and commits it. The lift reports
    /// no useful pressure, so the last sampled one carries on.
    pub fn end_stroke(&mut self, input: InputPoint) -> Result<Outcome, EditError> {
        let Some(mut live) = self.live.take() else {
            return Ok(Outcome::NoChange);
        };
        let carried = live.last_pressure();
        let end = into(live.to_layer, input.position);
        if end.iter().all(|v| v.is_finite()) {
            live.finish_curve(end, carried);
            live.finish(end, carried);
        }
        let outcome = self.commit(live);
        if let Ok(Outcome::Committed(_)) = outcome
            && input.position.iter().all(|v| v.is_finite())
        {
            self.stroke_end = Some(input.position);
        }
        outcome
    }

    /// Commits `live`, and the symmetry ruler's copies after it, as one
    /// edit.
    fn commit(&mut self, live: LiveStroke) -> Result<Outcome, EditError> {
        let color = live.template.color;
        let strokes: Vec<Stroke> = std::iter::once(Stroke {
            points: Arc::from(live.points),
            ..live.template
        })
        .chain(live.copies.into_iter().map(|copy| Stroke {
            points: Arc::from(copy.points),
            ..copy.template
        }))
        .collect();
        let label = if live.on_mask {
            if live.erase {
                "Erase mask"
            } else {
                "Paint mask"
            }
        } else if live.blend.is_some() {
            "Blend"
        } else if live.erase {
            "Erase"
        } else {
            "Draw"
        };
        let outcome = self.with_cel(|session| {
            session.history_mut()?.group(label, |group| {
                let clip = match &live.clip {
                    Some(selection) => Some(selecting::stored_mask(group, selection)?),
                    None => None,
                };
                insert_tip(group, live.tip)?;
                for stroke in strokes {
                    if live.on_mask {
                        let (_, changes) = command::draw_mask_stroke(
                            group.document(),
                            live.layer,
                            stroke,
                            live.erase,
                            clip,
                        )?;
                        group.apply(|_| changes)?;
                    } else if let Some((mode, strength, stretch)) = live.blend {
                        group.apply(|document| {
                            command::blend_stroke(
                                document, live.layer, stroke, clip, mode, strength, stretch,
                            )
                        })?;
                    } else {
                        group.apply(|document| {
                            command::draw(document, live.layer, stroke, live.erase, clip)
                        })?;
                    }
                }
                Ok(())
            })
        })?;
        if !live.on_mask
            && !live.erase
            && live.blend.is_none()
            && matches!(outcome, Outcome::Committed(_))
        {
            self.used.push(color);
        }
        Ok(outcome)
    }

    pub fn cancel_stroke(&mut self) {
        self.drop_live();
    }

    /// Ends the stroke under way without it, and the cel added for it.
    pub(crate) fn drop_live(&mut self) {
        self.live = None;
        self.drop_cel();
    }

    /// Cancels a pending transform or placed text, else undoes the last
    /// change.
    pub fn undo(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        self.posing.clear();
        if self.cancel_transform() || self.cancel_text() {
            return Ok(true);
        }
        let focus = self.history.undo_layer();
        let undone = self.history.undo()?;
        if let Some(layer) = focus {
            self.set_single_layer(layer);
            self.follow_cel();
        }
        self.keep_layer_valid();
        // The stroke it lifted from may be gone.
        self.stroke_end = None;
        Ok(undone)
    }

    /// Cancels a pending transform or placed text, else redoes the last
    /// change undone.
    pub fn redo(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        self.posing.clear();
        if self.cancel_transform() || self.cancel_text() {
            return Ok(true);
        }
        let focus = self.history.redo_layer();
        let redone = self.history.redo()?;
        if let Some(layer) = focus {
            self.set_single_layer(layer);
            self.follow_cel();
        }
        self.keep_layer_valid();
        self.stroke_end = None;
        Ok(redone)
    }

    pub fn undo_labels(&self) -> Vec<&str> {
        self.history.undo_labels()
    }

    pub fn redo_labels(&self) -> Vec<&str> {
        self.history.redo_labels()
    }

    pub fn history_trimmed(&self) -> bool {
        self.history.trimmed()
    }

    /// A pending edit has no history row, so discard it independently of
    /// the number of recorded steps between the current and requested rows.
    pub fn jump_history(&mut self, target_undo_len: usize) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        self.posing.clear();
        let mut changed = self.cancel_transform();
        changed |= self.cancel_text();
        let current = self.history.undo_len();
        for _ in 0..current.abs_diff(target_undo_len) {
            let applied = if target_undo_len < current {
                self.undo()?
            } else {
                self.redo()?
            };
            if !applied {
                break;
            }
            changed = true;
        }
        Ok(changed)
    }

    /// Attaches a non-destructive layer mask to the current layer.
    pub fn create_layer_mask(
        &mut self,
        reveal_all: bool,
        from_selection: bool,
    ) -> Result<Outcome, EditError> {
        self.settle()?;
        let id = self.layer;
        let initial = if from_selection {
            self.selection().map(|sel| {
                let mask_id =
                    ugu_core::ops::MaskId(command::free_mask_ids(&self.document().store).take());
                (mask_id, sel.mask().clone())
            })
        } else {
            None
        };
        let outcome = self.history_mut()?.group("Add layer mask", |group| {
            let changes = command::create_layer_mask(group.document(), id, reveal_all, initial)?;
            group.apply(|_| changes)?;
            Ok(())
        })?;
        if matches!(outcome, Outcome::Committed(_)) {
            self.editing_mask = true;
        }
        Ok(outcome)
    }

    /// Removes the non-destructive layer mask from the current layer.
    pub fn delete_layer_mask(&mut self) -> Result<Outcome, EditError> {
        self.settle()?;
        let id = self.layer;
        let outcome = self.history_mut()?.group("Delete layer mask", |group| {
            let changes = command::delete_layer_mask(group.document(), id)?;
            group.apply(|_| changes)?;
            Ok(())
        })?;
        self.editing_mask = false;
        Ok(outcome)
    }

    /// Enables or disables the current layer's mask without deleting it.
    pub fn toggle_layer_mask(&mut self) -> Result<Outcome, EditError> {
        let id = self.layer;
        self.update_layer(id, "Toggle layer mask", |layer| {
            if let Some(mask) = &mut layer.mask {
                mask.enabled = !mask.enabled;
            }
        })
    }

    /// Inverts the current layer's mask.
    pub fn invert_layer_mask(&mut self) -> Result<Outcome, EditError> {
        let id = self.layer;
        self.update_layer(id, "Invert layer mask", |layer| {
            if let Some(mask) = &mut layer.mask {
                mask.inverted = !mask.inverted;
            }
        })
    }

    /// Drop previews and the Shift anchor in the old canvas coordinates.
    fn clear_canvas_gestures(&mut self) {
        self.drop_live();
        self.posing.clear();
        self.lasso = None;
        self.stroke_end = None;
    }

    /// Lossless document-wide flip or 90-degree rotation.
    pub fn orient_canvas(
        &mut self,
        orientation: ugu_core::ops::Orientation,
    ) -> Result<Outcome, EditError> {
        self.clear_canvas_gestures();
        let label = match orientation {
            ugu_core::ops::Orientation::FlipHorizontal => "Flip canvas horizontally",
            ugu_core::ops::Orientation::FlipVertical => "Flip canvas vertically",
            ugu_core::ops::Orientation::RotateCw90 => "Rotate canvas 90° CW",
            ugu_core::ops::Orientation::RotateCcw90 => "Rotate canvas 90° CCW",
            ugu_core::ops::Orientation::Rotate180 => "Rotate canvas 180°",
        };
        self.history_mut()?.group(label, |group| {
            group.select(None);
            let changes = command::orient_canvas(group.document(), orientation);
            group.apply(|_| changes)?;
            Ok(())
        })
    }

    /// Cancel a provisional cel before choosing the sibling to insert above.
    /// Only an explicitly exposed cel belongs directly in an animation folder.
    fn layer_insertion(&mut self) -> Result<(Option<LayerId>, usize), EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let document = self.document();
        let (parent, index) = document
            .position(self.outside_animation_folders())
            .map_or((None, document.layers.len()), |(parent, index)| {
                (parent, index + 1)
            });
        if let Some(parent) = parent {
            self.unlocked(parent)?;
        }
        Ok((parent, index))
    }

    /// Adds an empty layer above the current layer or its animation folder.
    pub fn add_layer(&mut self) -> Result<Outcome, EditError> {
        let (parent, index) = self.layer_insertion()?;
        let name = self.name_of(Named::Layer, command::next_layer_id(self.document()).0);
        let (id, changes) = command::add_paint_layer(self.document(), parent, index, name);
        let outcome = self.history.edit("Add layer", |_| changes)?;
        if let Outcome::Committed(_) = outcome {
            self.set_single_layer(id);
        }
        Ok(outcome)
    }

    /// Adds a filter layer with `effect` above the current layer, or above
    /// the animation folder when that layer is one of its cels, and makes
    /// it current.
    pub fn add_filter_layer(&mut self, effect: Effect) -> Result<Outcome, EditError> {
        let (parent, index) = self.layer_insertion()?;
        let name = self.first_free_name(match effect {
            Effect::GradientMap { .. } => Named::GradientMap,
            Effect::Screentone(_) => Named::Screentone,
            Effect::HueSaturation(_) => Named::HueSaturation,
            Effect::BrightnessContrast(_) => Named::BrightnessContrast,
            Effect::LevelCorrection(_) => Named::LevelCorrection,
            Effect::ToneCurve(_) => Named::ToneCurve,
            Effect::ColorBalance(_) => Named::ColorBalance,
            Effect::GaussianBlur { .. } => Named::GaussianBlur,
        });
        let mut added = None;
        let outcome = self.history_mut()?.edit("Add filter layer", |document| {
            let (id, changes) = command::add_filter_layer(document, parent, index, name, effect);
            added = Some(id);
            changes
        })?;
        if let (Outcome::Committed(_), Some(id)) = (&outcome, added) {
            self.set_single_layer(id);
        }
        Ok(outcome)
    }

    /// Gives filter layer `id` `effect`, unless it is locked.
    pub fn set_filter_effect(&mut self, id: LayerId, effect: Effect) -> Result<Outcome, EditError> {
        match self.document().layer(id).map(|layer| &layer.kind) {
            Some(LayerKind::Filter(_)) => {}
            Some(_) => return Err(EditError::NotFilterLayer(id)),
            None => return Err(EditError::NoSuchLayer(id)),
        }
        self.unlocked(id)?;
        self.update_layer(id, "Change filter", |layer| {
            if let LayerKind::Filter(filter) = &mut layer.kind {
                filter.effect = effect;
            }
        })
    }

    pub fn can_remove_layer(&self) -> bool {
        paint_outside_all(&self.document().layers, &self.selected_layers)
    }

    /// Removes the selected layers, with what they hold, unless no paint
    /// layer would be left.
    pub fn remove_layer(&mut self) -> Result<Outcome, EditError> {
        if !self.can_remove_layer() {
            return Ok(Outcome::NoChange);
        }
        let targets = self.top_selected_layers();
        if targets.len() <= 1 {
            let id = targets.first().copied().unwrap_or(self.layer);
            let outcome = self.history_mut()?.edit("Delete layer", |document| {
                command::remove_layer(document, id)
            })?;
            self.keep_layer_valid();
            return Ok(outcome);
        }
        self.settle()?;
        let outcome = self.history_mut()?.group("Delete layers", |group| {
            for id in targets {
                group.apply(|document| command::remove_layer(document, id))?;
            }
            Ok(())
        })?;
        self.keep_layer_valid();
        Ok(outcome)
    }

    pub fn can_duplicate_layer(&self) -> bool {
        self.document().layer(self.layer).is_some()
    }

    /// Copies the current layer (Paint, Filter or Group), pending edits
    /// applied, right above it and makes the copy current. `name` makes the
    /// copy's name from the original's.
    pub fn duplicate_layer(
        &mut self,
        name: impl FnOnce(&str) -> String,
    ) -> Result<Outcome, EditError> {
        if !self.can_duplicate_layer() {
            return Ok(Outcome::NoChange);
        }
        self.settle()?;
        let source = self.layer;
        let original = self
            .document()
            .layer(source)
            .map_or("", |layer| &layer.name);
        let name: String = name(original)
            .chars()
            .take(limits::LAYER_NAME_CHARS)
            .collect();
        let (copy, changes) = command::duplicate_layer(self.document(), source, name)?;
        let outcome = self.history_mut()?.edit("Duplicate layer", |_| changes)?;
        if let Outcome::Committed(_) = outcome {
            self.set_single_layer(copy);
        }
        Ok(outcome)
    }

    /// Places a flattened image `asset` as a new paint layer at `(parent, index)`,
    /// removing `remove` layers in the same undo step (for Merge Visible /
    /// Merge Visible to New Layer / Merge Selected).
    #[allow(clippy::too_many_arguments)]
    pub fn merge_into_image_layer(
        &mut self,
        remove: &[LayerId],
        parent: Option<LayerId>,
        index: usize,
        name: String,
        asset_id: AssetId,
        asset: Asset,
    ) -> Result<Outcome, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        if !remove.is_empty()
            && command::raster_merge_position(self.document(), remove)? != (parent, index)
        {
            return Err(EditError::Merge(ugu_core::ops::MergeRefusal::Position));
        }
        let mut added = None;
        let outcome = self.history_mut()?.edit("Merge layers", |document| {
            let (id, changes) = command::merge_into_image_layer(
                document, remove, parent, index, name, asset_id, asset,
            );
            added = Some(id);
            changes
        })?;
        if let (Outcome::Committed(_), Some(id)) = (&outcome, added) {
            self.set_single_layer(id);
        }
        Ok(outcome)
    }

    /// Whether the selected layers can move `by` (`1` up, `-1` down) among
    /// their siblings. Multi-selection requires all top selected layers to
    /// share the same parent.
    pub fn can_move_layer(&self, by: isize) -> bool {
        let targets = self.top_selected_layers();
        let Some(&first) = targets.first() else {
            return false;
        };
        let document = self.document();
        let Some((parent, _)) = document.position(first) else {
            return false;
        };
        let mut indices = Vec::with_capacity(targets.len());
        for id in targets {
            let Some((each_parent, index)) = document.position(id) else {
                return false;
            };
            if each_parent != parent {
                return false;
            }
            indices.push(index);
        }
        let count = command::siblings(document, parent).map_or(0, <[Layer]>::len);
        if by > 0 {
            indices
                .last()
                .is_some_and(|&top| top.checked_add_signed(by).is_some_and(|to| to < count))
        } else if by < 0 {
            indices
                .first()
                .is_some_and(|&bottom| bottom.checked_add_signed(by).is_some())
        } else {
            false
        }
    }

    /// Moves the selected layer(s) up (`1`) or down (`-1`) among their
    /// siblings as one undo step.
    pub fn move_layer(&mut self, by: isize) -> Result<Outcome, EditError> {
        self.settle()?;
        let targets = self.top_selected_layers();
        if targets.len() <= 1 {
            let id = targets.first().copied().unwrap_or(self.layer);
            let Some((parent, index)) = self.document().position(id) else {
                return Ok(Outcome::NoChange);
            };
            let Some(to) = index.checked_add_signed(by) else {
                return Ok(Outcome::NoChange);
            };
            let count = command::siblings(self.document(), parent).map_or(0, <[Layer]>::len);
            if to >= count {
                return Ok(Outcome::NoChange);
            }
            let changes = command::move_layer(self.document(), id, parent, to)?;
            return self.history_mut()?.edit("Move layer", |_| changes);
        }
        if !self.can_move_layer(by) {
            return Ok(Outcome::NoChange);
        }
        let Some((parent, _)) = self.document().position(targets[0]) else {
            return Ok(Outcome::NoChange);
        };
        let ordered: Vec<LayerId> = if by > 0 {
            targets.into_iter().rev().collect()
        } else {
            targets
        };
        self.history_mut()?.group("Move layers", |group| {
            for id in ordered {
                let changes = match group.document().position(id) {
                    Some((_, index)) => match index.checked_add_signed(by) {
                        Some(to) => command::move_layer(group.document(), id, parent, to)?,
                        None => Vec::new(),
                    },
                    None => Vec::new(),
                };
                if !changes.is_empty() {
                    group.apply(|_| changes)?;
                }
            }
            Ok(())
        })
    }

    /// Moves `id` to `index` in `parent` (`None` for the top level),
    /// counted after it is taken out.
    pub fn move_layer_to(
        &mut self,
        id: LayerId,
        parent: Option<LayerId>,
        index: usize,
    ) -> Result<Outcome, EditError> {
        self.settle()?;
        let changes = command::move_layer(self.document(), id, parent, index)?;
        self.history_mut()?.edit("Move layer", |_| changes)
    }

    /// Moves `ids` (bottom first, none inside another) to `index` in `parent`,
    /// counted after all of them are taken out, as one undo step.
    pub fn move_layers_to(
        &mut self,
        ids: &[LayerId],
        parent: Option<LayerId>,
        index: usize,
    ) -> Result<Outcome, EditError> {
        if ids.is_empty() {
            return Ok(Outcome::NoChange);
        }
        if ids.len() == 1 {
            return self.move_layer_to(ids[0], parent, index);
        }
        if let Some(target_parent) = parent {
            if ids.contains(&target_parent) {
                return Ok(Outcome::NoChange);
            }
            if let Some(ancestors) = self.document().ancestors(target_parent)
                && ancestors.iter().any(|group| ids.contains(&group.id))
            {
                return Ok(Outcome::NoChange);
            }
        }
        if ids
            .iter()
            .enumerate()
            .all(|(offset, &id)| self.document().position(id) == Some((parent, index + offset)))
        {
            return Ok(Outcome::NoChange);
        }
        self.settle()?;
        let changes = command::move_layers(self.document(), ids, parent, index)?;
        self.history_mut()?.edit("Move layers", |_| changes)
    }

    /// Whether the selected layer(s) can be wrapped in a new group.
    pub fn can_add_group(&self) -> bool {
        let targets = self.top_selected_layers();
        !targets.is_empty()
            && targets.iter().any(|id| {
                !matches!(
                    self.document().layer(*id).map(|layer| &layer.kind),
                    Some(LayerKind::Filter(_))
                )
            })
    }

    /// Puts the selected layer(s) in a new group.
    pub fn add_group(&mut self) -> Result<Outcome, EditError> {
        self.settle()?;
        let targets = self.top_selected_layers();
        let name = self.first_free_name(Named::Group);
        if targets.len() <= 1 {
            let id = targets.first().copied().unwrap_or(self.layer);
            let (_, changes) = command::wrap_in_group(self.document(), id, name)?;
            return self.history_mut()?.edit("Add layer group", |_| changes);
        }
        let (group_id, changes) = command::wrap_layers_in_group(self.document(), &targets, name)?;
        let outcome = self.history_mut()?.edit("Add layer group", |_| changes)?;
        if let Outcome::Committed(_) = outcome {
            self.set_single_layer(group_id);
        }
        Ok(outcome)
    }

    /// Puts the children of the current group in its place; the top one
    /// becomes current.
    pub fn ungroup(&mut self) -> Result<Outcome, EditError> {
        self.settle()?;
        let group = self.layer;
        let Some(LayerKind::Group(content)) = self.document().layer(group).map(|layer| &layer.kind)
        else {
            return Ok(Outcome::NoChange);
        };
        let top = content.children.last().map(|child| child.id);
        let changes = command::ungroup(self.document(), group)?;
        let outcome = self.history_mut()?.edit("Ungroup", |_| changes)?;
        if let (Outcome::Committed(_), Some(top)) = (&outcome, top) {
            self.set_single_layer(top);
        }
        self.keep_layer_valid();
        Ok(outcome)
    }

    /// Moves the current layer to the top of `group`, or out to the top level
    /// with `None`.
    pub fn move_to_group(&mut self, group: Option<LayerId>) -> Result<Outcome, EditError> {
        self.settle()?;
        let changes = command::move_to_group(self.document(), self.layer, group)?;
        let label = match group {
            Some(_) => "Move layer into group",
            None => "Move layer out of groups",
        };
        self.history_mut()?.edit(label, |_| changes)
    }

    /// Changes one of a layer's own properties.
    pub fn update_layer(
        &mut self,
        id: LayerId,
        label: &str,
        update: impl FnOnce(&mut Layer),
    ) -> Result<Outcome, EditError> {
        self.settle()?;
        let changes = command::update_layer(self.document(), id, update)?;
        let unchanged = changes.iter().all(|change| match change {
            ugu_core::edit::Change::ReplaceLayer(layer) => {
                self.document().layer(layer.id) == Some(layer)
            }
            _ => false,
        });
        if unchanged {
            return Ok(Outcome::NoChange);
        }
        self.history_mut()?.edit(label, |_| changes)
    }

    /// Changes one property on each of `ids` as a single undo step.
    pub fn update_layers(
        &mut self,
        ids: &[LayerId],
        label: &str,
        mut update: impl FnMut(&mut Layer),
    ) -> Result<Outcome, EditError> {
        if ids.is_empty() {
            return Ok(Outcome::NoChange);
        }
        if ids.len() == 1 {
            return self.update_layer(ids[0], label, update);
        }
        self.settle()?;
        self.history_mut()?.group(label, |group| {
            for &id in ids {
                let one = command::update_layer(group.document(), id, &mut update)?;
                let unchanged = one.iter().all(|change| match change {
                    ugu_core::edit::Change::ReplaceLayer(layer) => {
                        group.document().layer(layer.id) == Some(layer)
                    }
                    _ => false,
                });
                if !unchanged {
                    group.apply(|_| one)?;
                }
            }
            Ok(())
        })
    }

    /// Merges the current layer into the one below, which becomes current.
    pub fn merge_down(&mut self) -> Result<Outcome, EditError> {
        self.settle()?;
        let above = self.layer;
        let below = self.document().position(above).and_then(|(parent, index)| {
            let siblings = command::siblings(self.document(), parent)?;
            Some(siblings.get(index.checked_sub(1)?)?.id)
        });
        let changes = command::merge_down(self.document(), above)?;
        let outcome = self.history_mut()?.edit("Merge down", |_| changes)?;
        if let Some(below) = below {
            self.set_single_layer(below);
        }
        Ok(outcome)
    }

    /// Changes the canvas size; what is drawn keeps its pixels and moves by
    /// `offset`.
    pub fn crop_canvas(&mut self, offset: [i32; 2], size: [u32; 2]) -> Result<Outcome, EditError> {
        if offset == [0, 0] && size == self.document().canvas {
            return Ok(Outcome::NoChange);
        }
        self.clear_canvas_gestures();
        self.history_mut()?.group("Canvas size", |group| {
            group.apply(|document| command::crop_canvas(document, offset, size))?;
            let moved = group
                .selection()
                .and_then(|selection| selection.cropped(offset, size));
            group.select(moved);
            Ok(())
        })
    }

    /// Resizes the image: everything drawn so far is resampled to `size`.
    pub fn resample_image(
        &mut self,
        size: [u32; 2],
        sampling: Sampling,
    ) -> Result<Outcome, EditError> {
        if size == self.document().canvas {
            return Ok(Outcome::NoChange);
        }
        self.clear_canvas_gestures();
        let sampling = if self.pixel_mode() {
            Sampling::Nearest
        } else {
            sampling
        };
        self.history_mut()?.group("Image size", |group| {
            group.apply(|document| command::resample_image(document, size, sampling))?;
            let scaled = group
                .selection()
                .and_then(|selection| selection.resampled(size));
            group.select(scaled);
            Ok(())
        })
    }

    /// Whether the document is in pixel mode: strokes take the window's
    /// pixel brushes, fills and text have hard edges and transforms move
    /// whole pixels.
    pub fn pixel_mode(&self) -> bool {
        self.document().pixel
    }

    /// Turns pixel mode on or off as one step.
    pub fn set_pixel_mode(&mut self, on: bool) -> Result<Outcome, EditError> {
        let mut settings = self.document().settings();
        if settings.pixel == on {
            return Ok(Outcome::NoChange);
        }
        settings.pixel = on;
        self.history_mut()?.edit("Pixel mode", |_| {
            vec![ugu_core::edit::Change::SetSettings(settings)]
        })
    }

    /// Changes the paper under the layers as one step; a background with
    /// alpha below 255 is transparent there.
    pub fn set_background(&mut self, background: Rgba8) -> Result<Outcome, EditError> {
        let mut settings = self.document().settings();
        if settings.background == background {
            return Ok(Outcome::NoChange);
        }
        settings.background = background;
        self.history_mut()?.edit("Canvas background", |_| {
            vec![ugu_core::edit::Change::SetSettings(settings)]
        })
    }

    /// How a transform resamples: whole pixels in pixel mode, otherwise as
    /// `chosen`.
    pub fn sampling(&self, chosen: Sampling) -> Sampling {
        if self.pixel_mode() {
            Sampling::Nearest
        } else {
            chosen
        }
    }

    /// Changes the frame count, playback speed and wobble together.
    pub fn set_animation(
        &mut self,
        frames: u32,
        frames_per_second: f32,
        wobble: Wobble,
    ) -> Result<Outcome, EditError> {
        let mut settings = self.document().settings();
        settings.frames = frames.clamp(*limits::FRAMES.start(), *limits::FRAMES.end());
        settings.frames_per_second = frames_per_second;
        settings.wobble = wobble;
        if settings == self.document().settings() {
            return Ok(Outcome::NoChange);
        }
        let outcome = self.history_mut()?.edit("Animation settings", |document| {
            command::set_settings(document, settings)
        })?;
        self.follow_cel();
        Ok(outcome)
    }

    /// After undo, redo or removal selected layers may be gone.
    fn keep_layer_valid(&mut self) {
        let document = self.history.document();
        self.selected_layers
            .retain(|id| document.layer(*id).is_some());
        let current = document.layer(self.layer);
        self.editing_mask &= current.is_some_and(|layer| layer.mask.is_some());
        if current.is_none() {
            self.layer = self
                .selected_layers
                .first()
                .copied()
                .or_else(|| top_paint_layer(&document.layers))
                .unwrap_or(LayerId(0));
        }
        if document.layer(self.layer).is_some() && !self.selected_layers.contains(&self.layer) {
            self.selected_layers.push(self.layer);
        }
        if document.layer(self.layer_anchor).is_none() {
            self.layer_anchor = self.layer;
        }
    }
}

/// Whether `id` and every group holding it are visible.
fn shown(layers: &[Layer], id: LayerId) -> bool {
    layers.iter().any(|layer| {
        layer.visible
            && (layer.id == id
                || matches!(&layer.kind, LayerKind::Group(group) if shown(&group.children, id)))
    })
}

/// Whether a paint layer is left when all `ids` and what they hold are taken
/// out.
fn paint_outside_all(layers: &[Layer], ids: &[LayerId]) -> bool {
    layers.iter().any(|layer| {
        !ids.contains(&layer.id)
            && match &layer.kind {
                LayerKind::Paint(_) => true,
                LayerKind::Group(group) => paint_outside_all(&group.children, ids),
                LayerKind::Filter(_) => false,
            }
    })
}

/// Whether a layer is called `name`, inside groups too.
fn named(layers: &[Layer], name: &str) -> bool {
    layers.iter().any(|layer| {
        layer.name == name
            || matches!(&layer.kind, LayerKind::Group(group) if named(&group.children, name))
    })
}

/// The paint layer drawn last, inside groups too.
fn top_paint_layer(layers: &[Layer]) -> Option<LayerId> {
    layers.iter().rev().find_map(|layer| match &layer.kind {
        LayerKind::Paint(_) => Some(layer.id),
        LayerKind::Group(group) => top_paint_layer(&group.children),
        LayerKind::Filter(_) => None,
    })
}

/// `position` through `transform`, if there is one.
fn append_mask_op(
    group: &mut ugu_core::history::Group<'_>,
    layer: LayerId,
    op: ugu_core::ops::Op,
) -> Result<(), EditError> {
    let change = command::mask_op(group.document(), layer, op)?;
    group.apply(|_| vec![change])
}

fn into(transform: Option<Affine>, position: [f64; 2]) -> [f64; 2] {
    transform.map_or(position, |transform| transform.apply(position))
}

/// Puts the image a stroke's tip reads into the document before the
/// stroke, unless it is there already.
fn insert_tip(
    group: &mut ugu_core::history::Group<'_>,
    tip: Option<(AssetId, Asset)>,
) -> Result<(), EditError> {
    let Some((id, asset)) = tip else {
        return Ok(());
    };
    group.apply(|document| {
        if document.store.assets.contains_key(&id) {
            Vec::new()
        } else {
            vec![Change::InsertAsset(id, asset)]
        }
    })
}

/// Whether a point at `position`, in a layer's own pixels, can be stored.
/// A stroke that reaches past it is refused as it is committed rather than
/// moved, which would draw it elsewhere.
fn within_reach(position: [f64; 2]) -> bool {
    let limit = f64::from(store::limits::COORDINATE);
    position.iter().all(|value| value.abs() <= limit)
}

/// Devices without pressure, and any with pressure not `used`, draw at full
/// pressure; a pen's light touch never reaches zero width.
fn pressure_with_curve(pressure: Option<f32>, used: bool, curve: PressureCurve) -> f32 {
    match pressure {
        Some(pressure) if used && pressure.is_finite() => curve.eval(pressure),
        _ => 1.0,
    }
}

fn point(position: [f64; 2], pressure: f32) -> Point {
    Point {
        x: position[0] as f32,
        y: position[1] as f32,
        pressure,
    }
}

fn distance(position: [f64; 2], point: &Point) -> f64 {
    (position[0] - f64::from(point.x)).hypot(position[1] - f64::from(point.y))
}

#[cfg(test)]
mod tests;
