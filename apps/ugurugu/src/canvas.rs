// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The document on screen: drawing, panning, zooming and turning the view.
//!
//! The image shown is the cached split put together. A stroke being drawn is
//! composited over it within the pixels it changes, and at pen-up the
//! committed stroke is added to the cached layer instead of rendering the
//! frame again. Anything else that changes the document asks the cache
//! worker for a new split and keeps showing the old one until it arrives.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ugu_core::document::DocumentError;
use ugu_core::document::{Document, LayerId, LayerKind};
use ugu_core::edit::{EditError, Outcome};
use ugu_core::motion::frame_in_cycle;
use ugu_core::ops::{MergeRefusal, Op};
use ugu_core::selection::Combine;
use ugu_core::store::StoreError;
use ugu_platform::clock::{self, Ticks};
use ugu_platform::pointer::{PointerKind, PointerSample};
use ugu_render::compose::{Split, Stamp, composite};
use ugu_render::document::{FULL_DETAIL, Purpose, TILE_EDGE, scaled_size, surface_estimate};
use ugu_render::live::{LiveStroke, Spare};
use ugu_render::plan::{Reference, RenderPlan};
use ugu_render::raster::PixelRect;
use ugu_render::stroke::Pen;
use ugu_render::view::Placement;
use ugu_session::{
    Brushes, Drag, FillError, InputPoint, Reads, Session, StrokeRefused, Tool, Tools,
};
use vello_cpu::Pixmap;

use crate::budget::Budget;
use crate::cache::{CacheWorker, Key, Preview, Rendered, Renders, Snapshot, Version};
use crate::i18n::tr;
use crate::input::{CanvasInput, Gesture};

mod brush_size;
pub mod brush_tip;
mod clipboard;
mod cursor;
mod gradient;
pub use gradient::GradientTarget;
mod merge;
mod onion;
mod picking;
mod posing;
mod sizing;
mod symmetry;
mod text;
mod transform;
mod view;

pub use brush_size::BRUSH_SIZES;
pub use clipboard::CopiedPixels;
pub use cursor::BrushCursor;
pub use merge::MergeChoice;
pub use onion::{OnionKey, OnionSettings, tint as tint_onion};
pub use sizing::{CanvasSize, clamp_edge};
pub use symmetry::RulerGrip;
pub use transform::{Grip, HANDLES};
pub use view::TURN_STEP;

const ZOOM_STEP: f64 = 1.25;
/// Up to 6400%, which fits 16×16 pixel art to a window (2.2.13: 1600%).
pub const ZOOM_RANGE: std::ops::RangeInclusive<f64> = 0.05..=64.0;
/// Fitting enlarges a document no larger than this, by a whole number of
/// times so each pixel stays square: pixel art. Larger ones fit at most at
/// 100%, as in 2.2.13, unless they are in pixel mode.
const SMALL_EDGE: f64 = 256.0;

/// Frames play in order, none skipped. A frame not rendered yet holds the
/// one on screen, and the timing starts again from when it arrives, so a
/// cold start plays slowly instead of standing still until frames that were
/// due long ago come round again.
/// A wand or bucket click, or a layer whose drawing is to be selected,
/// waiting for its turn or for the worker to draw what it reads.
struct AreaClick {
    /// Tells the answer to its latest request apart from older ones.
    number: u64,
    /// The document state what it reads was asked for at; once that is no
    /// longer shown, it is read again.
    asked: Option<Key>,
    /// Whether there was anything to read, once the answer came.
    read: Option<bool>,
    /// The layer to select the drawing of, in place of the tool's click at
    /// `point`.
    drawn: Option<LayerId>,
    point: [f64; 2],
    tools: Tools,
    combine: Combine,
    started: Instant,
}

struct Playback {
    /// The next frame to show, as a frame number.
    next: i64,
    /// When it is due.
    due: Instant,
    /// Frames of one document state, by frame within the cycle.
    frames: HashMap<u32, Arc<Pixmap>>,
    version: Version,
    /// How the frames are drawn: smaller than the canvas, and with fewer
    /// stroke samples when shown smaller.
    preview: Preview,
    /// How many frames fit in the budget; 0 before it is worked out.
    ahead: u32,
    /// The frame on screen and how much smaller it is; at first the edited
    /// image, so that its pixels go once the next frame is shown.
    shown: (Arc<Pixmap>, u32),
    /// The first frame of the frames asked for, which run as far as the
    /// budget allows.
    window: Option<u32>,
}

fn axis_locked(start: [f64; 2], mut point: [f64; 2]) -> [f64; 2] {
    let fixed = usize::from((point[0] - start[0]).abs() >= (point[1] - start[1]).abs());
    point[fixed] = start[fixed];
    point
}

enum Interaction {
    Idle,
    PickingLayer(Combine),
    WandPress([f64; 2], PointerKind),
    ShapePress(PointerSample),
    Drawing {
        live: Box<LiveStroke>,
        /// The symmetry ruler's copies of `live`, drawn after it.
        copies: Vec<LiveStroke>,
        rect: Option<PixelRect>,
        /// Dragged out with the shape tool, its points all replaced as it
        /// changes.
        shape: bool,
        /// The session's points changed since `live` last drew them. A
        /// shape is made again once a frame, as only the last drag shows;
        /// a stroke draws the points taken since.
        moved: bool,
        /// Stroke targets the current layer's mask rather than its paint surface.
        on_mask: bool,
    },
    /// Dragging a live Blend tool stroke directly over a copy-on-write snapshot
    /// of the edited layer's tiles.
    Blending {
        tracker: Option<Box<ugu_render::blend_stroke::BlendTracker>>,
        blending: Option<ugu_render::compose::Blending>,
        rect: Option<PixelRect>,
        moved: bool,
    },
    Panning {
        last: [f64; 2],
    },
    /// Dragging a shape with the selection tool; the session holds it.
    Selecting,
    /// Dragging the transform box from `start` (document pixels), which had
    /// `base` (and `base_corners` in Free Transform mode) then.
    Transforming {
        grip: Grip,
        start: [f64; 2],
        base: ugu_core::ops::Affine,
        base_corners: Option<[[f64; 2]; 4]>,
    },
    /// Translating the current layer (or selection) in still-image mode without
    /// creating animation keyframes, committed on release.
    StillMoving {
        start: [f64; 2],
        base: ugu_core::ops::Affine,
        moved: bool,
    },
    /// Dragging placed text from `start` (document pixels), where its top
    /// left was at `base`.
    MovingText {
        start: [f64; 2],
        base: [f64; 2],
    },
    /// Dragging one or more layers' poses with the move tool.
    Posing(Box<posing::PoseDrag>),
    /// Placing the symmetry ruler with its tool from `start` (client
    /// physical pixels), where it was `base`.
    Ruling {
        grip: symmetry::RulerGrip,
        start: [f64; 2],
        base: ugu_session::Symmetry,
    },
    /// Dragging the frame of the canvas being sized from `start` (document
    /// pixels), where it was at `base`.
    Sizing {
        grip: Grip,
        start: [f64; 2],
        base: [i64; 4],
    },
    /// A paint layer sampled during this drag when its tiles aren't available.
    Picking(Option<(Key, bool, Pixmap)>),
    /// Sizing the brush by dragging sideways from `start` (client physical
    /// pixels), where its size was `base`.
    BrushSizing {
        start: [f64; 2],
        base: f32,
    },
    /// Turning the view by dragging sideways from client x `start`, where
    /// it was at `angle`.
    Turning {
        start: f64,
        angle: f64,
    },
    /// Zooming by dragging sideways from `start`, where the view was at
    /// `scale` and showed document point `anchor`.
    Zooming {
        start: [f64; 2],
        scale: f64,
        anchor: [f64; 2],
        zoom_out_click: bool,
        moved: bool,
    },
    /// Dragging a gradient from `from` to `to` (document pixels) with the
    /// gradient tool. `preview` shows it on the edited layer and is made
    /// again once a frame after the drag `moved`.
    Gradient {
        from: [f64; 2],
        to: [f64; 2],
        moved: bool,
        destination: gradient::Destination,
        preview: Option<Box<ugu_render::compose::GradientPreview>>,
    },
    /// Two fingers, last `apart` physical pixels apart about `middle`, at
    /// `angle` degrees.
    Pinching {
        middle: [f64; 2],
        apart: f64,
        angle: f64,
    },
}

/// Samples received while waiting for a layer pick's frame to render.
struct LayerPick {
    key: Key,
    points: Vec<([f64; 2], Combine)>,
}

/// One open document and how it is shown: what each of the window's tabs
/// holds.
struct Tab {
    session: Session,
    /// Where it is kept and what it goes by.
    file: crate::files::DocumentFile,
    cache: CacheWorker,
    split: Option<(Key, Split)>,
    /// Pixels of the split's layer changed since its outline was last drawn.
    outline_changed: Option<PixelRect>,
    /// A pending transform shown on the split's layer.
    preview: Option<transform::Preview>,
    /// Placed text shown on the split's layer.
    text_preview: Option<text::TextPreview>,
    requested: Option<Key>,
    failed_split: Option<Key>,
    /// The edited image; empty from playback until the next split.
    display: Pixmap,
    /// The frame playback stopped on and how much smaller it is, shown
    /// until the split of that frame arrives.
    held: Option<(Arc<Pixmap>, u32)>,
    /// Playback paused for a stroke or a click, to go on once it is over,
    /// as 2.2.13's.
    resume_playback: bool,
    /// Document coordinates awaiting the layer surfaces for this frame.
    layer_pick: Option<LayerPick>,
    /// What the wand and the bucket last read, kept for the next click.
    reference: Option<Pixmap>,
    /// Clicks not ended yet, oldest first, and how many references were
    /// asked for.
    area_clicks: VecDeque<AreaClick>,
    clicks: u64,
    /// Physical pixels per document pixel.
    scale: f64,
    /// The document's top-left corner from the area's, in physical pixels.
    offset: [f64; 2],
    /// The view's turn, clockwise in degrees, and whether it is mirrored.
    angle: f64,
    mirrored: bool,
    placed: bool,
    playback: Option<Playback>,
    /// Tells this document's renders apart from those of the documents
    /// shown before it.
    generation: u64,
    /// The document as last handed to the worker, shared by its jobs.
    snapshot: Option<(u64, Snapshot)>,
    /// Skip a failed layer revision until it changes or the tab reopens.
    failed_thumbnails: HashMap<LayerId, u64>,
    /// Small images of paint layers' own pixels, with the revision each shows.
    thumbnails: HashMap<LayerId, (u64, Arc<Pixmap>)>,
    /// Thumbnails asked for and not yet back.
    thumbnails_asked: bool,
    /// The canvas area when another tab was last shown instead, to move a
    /// placed view by as much as the area has changed since.
    left_area: Option<[i32; 4]>,
    /// Counts the poses dragged out, so each is rendered.
    posed: u64,
    onion: onion::Onion,
}

impl Tab {
    fn new(document: Document, saved: bool, cache: CacheWorker, generation: u64) -> Self {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        Self {
            session: open_session(document, saved),
            file: crate::files::DocumentFile::new(),
            cache,
            split: None,
            outline_changed: None,
            preview: None,
            text_preview: None,
            requested: None,
            failed_split: None,
            display: Pixmap::new(width, height),
            held: None,
            resume_playback: false,
            layer_pick: None,
            reference: None,
            area_clicks: VecDeque::new(),
            clicks: 0,
            scale: 1.0,
            offset: [0.0, 0.0],
            angle: 0.0,
            mirrored: false,
            placed: false,
            playback: None,
            generation,
            snapshot: None,
            failed_thumbnails: HashMap::new(),
            thumbnails: HashMap::new(),
            thumbnails_asked: false,
            left_area: None,
            posed: 0,
            onion: onion::Onion::default(),
        }
    }

    /// Shows `document` instead, with an empty history, keeping the worker
    /// and the view's turn.
    fn reset(&mut self, document: Document, saved: bool, generation: u64) {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        self.session = open_session(document, saved);
        self.generation = generation;
        self.split = None;
        self.outline_changed = None;
        self.preview = None;
        self.text_preview = None;
        self.requested = None;
        self.failed_split = None;
        self.display = Pixmap::new(width, height);
        self.held = None;
        self.resume_playback = false;
        self.layer_pick = None;
        self.reference = None;
        self.area_clicks.clear();
        self.clicks = 0;
        self.playback = None;
        self.snapshot = None;
        self.onion = onion::Onion::default();
        self.failed_thumbnails.clear();
        self.thumbnails.clear();
        self.thumbnails_asked = false;
        self.left_area = None;
        self.posed = 0;
        self.placed = false;
        self.cache.drop_frames();
    }
}

/// What the tab bar shows of a tab.
#[derive(Clone, Debug, PartialEq)]
pub struct TabInfo {
    pub name: String,
    /// Whether it has changes not saved.
    pub dirty: bool,
}

impl TabInfo {
    fn of(tab: &Tab) -> Self {
        Self {
            name: tab.file.display_name(),
            dirty: tab.session.is_dirty(),
        }
    }
}

/// A tool shortcut currently held down so releasing it after holding or
/// using the tool reverts to the previous tool (CSP temporary tool switch).
struct HeldTool {
    key: egui::Key,
    pressed_at: Instant,
    previous_tool: Tool,
    previous_pen: Option<ugu_core::brush::Preset>,
    pixel_mode: bool,
    used: bool,
    /// Key was released while a gesture was in progress; revert once it ends.
    pending_release: bool,
    revert_on_end: bool,
}

pub struct Canvas {
    /// The document shown.
    tab: Tab,
    /// The other tabs, in order, without the one shown.
    others: Vec<Tab>,
    /// Where the tab shown is in the order.
    position: usize,
    /// Gets each tab's finished cache renders, on its worker thread.
    cache_done: Arc<dyn Fn(Rendered) + Send + Sync>,
    /// The window's tools, for whichever document it shows.
    tools: Tools,
    pub gradient_target: GradientTarget,
    gradient_loaded: Option<(u64, LayerId, ugu_core::gradient::GradientFill)>,
    typesetter: text::Typesetter,
    /// Display pixels not yet uploaded.
    upload: Option<PixelRect>,
    /// The size, shrink and origin of the pixels shown when last uploaded.
    uploaded: Option<([u16; 2], u32, [u32; 2])>,
    stamp: Stamp,
    /// What the symmetry ruler's strokes are drawn with side by side.
    helpers: Vec<Stamp>,
    interaction: Interaction,
    /// Shift and Alt.
    modifiers: (bool, bool),
    /// Ctrl (Cmd on macOS).
    command_modifier: bool,
    /// The hand action's key, which pans as Space does while it is down.
    view_key: Option<(egui::Key, Gesture)>,
    /// A tool key currently held for temporary tool switching.
    held_tool: Option<HeldTool>,
    /// Whether animation tools (keyframes/folders) are shown; when off,
    /// `Tool::Move` translates still layers without creating keyframes.
    animation_tools: bool,
    /// User-configured action for plain right-click on the canvas.
    right_click_action: crate::settings::RightClickAction,
    /// User-configured action for Ctrl/Cmd + primary click on the canvas.
    ctrl_click_action: crate::settings::CtrlClickAction,
    pub(crate) clip_studio: bool,
    /// Multiple-layer source restored by 0 or a temporary reference toggle.
    last_reference: Reads,
    /// What the last stroke drew into, for the next stroke.
    spare_coverage: Vec<Spare>,
    /// Canvas area in client physical pixels: left, top, right, bottom.
    area: Option<[i32; 4]>,
    pixels_per_point: f32,
    /// Whether the pen over the canvas shows its eraser end.
    hover_eraser: bool,
    /// Where the canvas's own pointer last was, in client physical pixels.
    drawn_at: Option<[f64; 2]>,
    sample_count: usize,
    notice: Option<String>,
    pending_merge: Option<merge::PendingMerge>,
    /// Off in the settings keeps playback from starting.
    animation_allowed: bool,
    /// Counts documents opened, so renders of an earlier one are told apart.
    generations: u64,
    /// Whether the frames around are shown faintly.
    onion_skin: bool,
    onion_settings: OnionSettings,
    /// A key copied to paste on another frame or layer.
    copied_key: Option<ugu_core::keys::Key>,
    /// The canvas size being changed on the canvas, if it is.
    sizing: Option<sizing::Sizing>,
}

/// A session for a tab, naming the layers it adds in the interface's
/// language.
fn open_session(document: Document, saved: bool) -> Session {
    let mut session = Session::new(document, saved);
    session.set_namer(crate::i18n::new_name);
    session
}

/// A cache worker handing its renders to `done`.
fn worker(done: &Arc<dyn Fn(Rendered) + Send + Sync>) -> std::io::Result<CacheWorker> {
    let done = done.clone();
    CacheWorker::start(move |rendered| done(rendered))
}

fn preview_blend(
    split: &mut Split,
    b: &mut ugu_render::compose::Blending,
    tracker: &mut Option<Box<ugu_render::blend_stroke::BlendTracker>>,
    live: &ugu_session::LiveStroke,
) -> Vec<PixelRect> {
    if let Some(tracker) = tracker {
        return split
            .step_blend(b, tracker, &live.points)
            .into_iter()
            .collect();
    }
    let paths = std::iter::once((&live.template, live.points.as_slice())).chain(
        live.copies
            .iter()
            .map(|c| (&c.template, c.points.as_slice())),
    );
    split.preview_mirrored_blend(
        b,
        paths,
        live.clip.as_ref().map(|s| s.mask()),
        live.blend.expect("blend stroke"),
    )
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

fn millis(ticks: Ticks) -> f64 {
    clock::seconds_since(ticks, Ticks(0)) * 1000.0
}

impl Canvas {
    /// `cache_done` gets each finished cache render, on the worker thread.
    pub fn new(document: Document, cache_done: impl Fn(Rendered) + Send + Sync + 'static) -> Self {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let cache_done: Arc<dyn Fn(Rendered) + Send + Sync> = Arc::new(cache_done);
        Self {
            // Nothing to lose until edited, as in 2.2.13.
            tab: Tab::new(
                document,
                true,
                worker(&cache_done).expect("cannot start the canvas cache thread"),
                0,
            ),
            others: Vec::new(),
            position: 0,
            cache_done,
            tools: Tools::default(),
            gradient_target: GradientTarget::Below,
            gradient_loaded: None,
            typesetter: text::Typesetter::default(),
            upload: Some([0, 0, u32::from(width), u32::from(height)]),
            uploaded: None,
            stamp: Stamp::default(),
            helpers: Vec::new(),
            interaction: Interaction::Idle,
            modifiers: (false, false),
            command_modifier: false,
            view_key: None,
            held_tool: None,
            animation_tools: false,
            right_click_action: crate::settings::RightClickAction::default(),
            clip_studio: true,
            last_reference: Reads::Visible,
            ctrl_click_action: crate::settings::CtrlClickAction::default(),
            spare_coverage: Vec::new(),
            area: None,
            pixels_per_point: 1.0,
            hover_eraser: false,
            drawn_at: None,
            sample_count: 0,
            notice: None,
            pending_merge: None,
            animation_allowed: true,
            generations: 0,
            onion_skin: false,
            onion_settings: OnionSettings::DEFAULT,
            copied_key: None,
            sizing: None,
        }
    }

    /// Where the document shown is kept and what it goes by.
    pub fn file(&self) -> &crate::files::DocumentFile {
        &self.tab.file
    }

    pub fn file_mut(&mut self) -> &mut crate::files::DocumentFile {
        &mut self.tab.file
    }

    pub fn session(&self) -> &Session {
        &self.tab.session
    }

    /// The tools stay as they are from one document to the next, as in
    /// 2.2.13.
    pub fn tools(&self) -> &Tools {
        &self.tools
    }

    /// For settings that start nothing; changing the tool goes through
    /// `set_tool`.
    pub fn tools_mut(&mut self) -> &mut Tools {
        &mut self.tools
    }

    pub fn tool(&self) -> Tool {
        self.tools.tool
    }

    /// Changes the tool; a pending transform or placed text is applied
    /// first, as changing tools ends it.
    pub fn set_tool(&mut self, tool: Tool) -> Result<(), EditError> {
        self.clear_tool_hold();
        if tool != self.tools.tool {
            self.edit(Session::settle)?;
            if tool != Tool::Select {
                self.tab.session.cancel_selection();
            }
            self.tools.tool = tool;
        }
        Ok(())
    }

    /// Cancels any unfinished selection lasso (such as an open polyline).
    pub fn cancel_selection(&mut self) {
        self.tab.session.cancel_selection();
    }

    /// The brush and eraser the document shown draws with: the pixel ones in
    /// pixel mode.
    pub fn brushes(&self) -> &Brushes {
        self.tools.brushes(self.tab.session.pixel_mode())
    }

    pub fn brushes_mut(&mut self) -> &mut Brushes {
        self.tools.brushes_mut(self.tab.session.pixel_mode())
    }

    /// Makes `preset` the brush, or with `Tool::Eraser` the eraser, of the
    /// document's mode.
    pub fn choose_preset(&mut self, tool: Tool, preset: ugu_core::brush::Preset) {
        self.clear_tool_hold();
        let pixel_mode = self.tab.session.pixel_mode();
        self.tools.choose_preset(pixel_mode, tool, preset);
    }

    /// Takes over `tools`, as from the settings or a tool preset file; a
    /// pending transform or placed text is applied first.
    pub fn set_tools(&mut self, tools: Tools) -> Result<(), EditError> {
        self.clear_tool_hold();
        self.edit(Session::settle)?;
        if tools.tool != Tool::Select || tools.selection_shape != self.tools.selection_shape {
            self.tab.session.cancel_selection();
        }
        self.tools = tools;
        Ok(())
    }

    /// Puts `document` in place of the open one, with an empty history;
    /// `saved` when it is on disk as it is.
    pub fn replace(&mut self, document: Document, saved: bool) {
        self.generations += 1;
        self.tab.reset(document, saved, self.generations);
        self.interaction = Interaction::Idle;
        self.notice = None;
        self.sizing = None;
        self.spare_coverage.clear();
        self.helpers.clear();
        self.upload_all();
        if let Some(area) = self.area {
            self.place(area);
        }
    }

    pub fn tab_count(&self) -> usize {
        self.others.len() + 1
    }

    /// Where the tab shown is in the order.
    pub fn tab_position(&self) -> usize {
        self.position
    }

    /// Each tab's name and whether it has unsaved changes, in order. Tabs
    /// of the same name are told apart by a number in the order they were
    /// opened, which stays when they are moved.
    pub fn tab_infos(&self) -> Vec<TabInfo> {
        let tabs: Vec<&Tab> = (0..self.tab_count())
            .map(|index| self.tab_at(index))
            .collect();
        let mut infos: Vec<TabInfo> = tabs.iter().map(|tab| TabInfo::of(tab)).collect();
        let names: Vec<String> = infos.iter().map(|info| info.name.clone()).collect();
        for (index, info) in infos.iter_mut().enumerate() {
            let earlier = (0..tabs.len())
                .filter(|&other| {
                    names[other] == names[index] && tabs[other].generation < tabs[index].generation
                })
                .count();
            if earlier > 0 {
                info.name = format!("{} ({})", info.name, earlier + 1);
            }
        }
        infos
    }

    /// The tab at `index` in the order.
    fn tab_at(&self, index: usize) -> &Tab {
        match index.cmp(&self.position) {
            std::cmp::Ordering::Equal => &self.tab,
            std::cmp::Ordering::Less => &self.others[index],
            std::cmp::Ordering::Greater => &self.others[index - 1],
        }
    }

    /// Whether the tab shown holds nothing to keep: never saved or named,
    /// and with no changes. Opening a document takes its place.
    pub fn is_pristine(&self) -> bool {
        let file = &self.tab.file;
        file.path.is_none() && file.unsaved_name.is_none() && !self.tab.session.is_dirty()
    }

    /// Opens `document` in a new tab after the one shown and shows it;
    /// `saved` when it is on disk as it is. `false`, and no tab, when the
    /// tab shown cannot be left (see `leave_tab`); an error when no thread
    /// could be started to draw it.
    pub fn open_tab(&mut self, document: Document, saved: bool) -> std::io::Result<bool> {
        let worker = worker(&self.cache_done)?;
        if !self.leave_tab() {
            return Ok(false);
        }
        self.generations += 1;
        let tab = Tab::new(document, saved, worker, self.generations);
        let left = std::mem::replace(&mut self.tab, tab);
        self.others.insert(self.position, left);
        self.position += 1;
        self.enter_tab();
        Ok(true)
    }

    /// Shows the tab at `index` in the order; whether it is shown, which it
    /// is not when the tab shown cannot be left (see `leave_tab`).
    #[must_use]
    pub fn show_tab(&mut self, index: usize) -> bool {
        if index == self.position {
            return true;
        }
        if index >= self.tab_count() || !self.leave_tab() {
            return false;
        }
        let (taken, back) = if index < self.position {
            (index, self.position - 1)
        } else {
            (index - 1, self.position)
        };
        let shown = self.others.remove(taken);
        let left = std::mem::replace(&mut self.tab, shown);
        self.others.insert(back, left);
        self.position = index;
        self.enter_tab();
        true
    }

    /// Closes the tab at `index`, dropping its changes. Closing the last
    /// leaves `empty` in it, as a window starts.
    pub fn close_tab(&mut self, index: usize, empty: Document) {
        if index >= self.tab_count() {
            return;
        }
        if index != self.position {
            let taken = if index < self.position {
                self.position -= 1;
                index
            } else {
                index - 1
            };
            self.others.remove(taken);
            return;
        }
        if self.others.is_empty() {
            self.replace(empty, true);
            self.tab.file = crate::files::DocumentFile::new();
            return;
        }
        self.cancel_gesture();
        self.sizing = None;
        // The one after it, or before it when it is the last.
        let next = self.position.min(self.others.len() - 1);
        let shown = self.others.remove(next);
        drop(std::mem::replace(&mut self.tab, shown));
        self.position = next;
        self.enter_tab();
    }

    /// Moves the tab at `from` to `to` in the order.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        let count = self.tab_count();
        if from >= count || to >= count || from == to {
            return;
        }
        let mut order: Vec<usize> = (0..count).collect();
        let moved = order.remove(from);
        order.insert(to, moved);
        let position = self.position;
        let mut old: Vec<Option<Tab>> = std::mem::take(&mut self.others)
            .into_iter()
            .map(Some)
            .collect();
        self.others = order
            .iter()
            .filter(|&&index| index != position)
            .map(|&index| {
                let slot = if index < position { index } else { index - 1 };
                old[slot].take().expect("each tab once")
            })
            .collect();
        self.position = order
            .iter()
            .position(|&index| index == position)
            .expect("the tab shown is in the order");
    }

    /// Each open document's generation and session, in tab order.
    pub fn sessions(&self) -> Vec<(u64, &Session)> {
        (0..self.tab_count())
            .map(|index| {
                let tab = self.tab_at(index);
                (tab.generation, &tab.session)
            })
            .collect()
    }

    /// The session and file of the tab of document `generation`, when it is
    /// not the one shown.
    pub fn hidden_tab(&self, generation: u64) -> Option<(&Session, &crate::files::DocumentFile)> {
        self.others
            .iter()
            .find(|tab| tab.generation == generation)
            .map(|tab| (&tab.session, &tab.file))
    }

    /// The document of a tab not shown as it is now, shared: its last
    /// snapshot while that is current, as for the tab shown.
    pub fn hidden_document(&mut self, generation: u64) -> Option<Arc<Document>> {
        let tab = self
            .others
            .iter_mut()
            .find(|tab| tab.generation == generation)?;
        let revision = tab.session.revision();
        match &tab.snapshot {
            Some((at, snapshot)) if *at == revision => Some(snapshot.document.clone()),
            _ => {
                let snapshot = Snapshot {
                    document: Arc::new(tab.session.document().clone()),
                    layers: Arc::new(tab.session.layer_revisions().clone()),
                };
                let document = snapshot.document.clone();
                tab.snapshot = Some((revision, snapshot));
                Some(document)
            }
        }
    }

    /// Each open document's generation, in tab order.
    pub fn tab_generations(&self) -> Vec<u64> {
        (0..self.tab_count())
            .map(|index| self.tab_at(index).generation)
            .collect()
    }

    /// Where the tab showing the file at `path` is, if one does.
    pub fn tab_with_path(&self, path: &Path) -> Option<usize> {
        (0..self.tab_count()).find(|&index| {
            self.tab_at(index)
                .file
                .path
                .as_deref()
                .is_some_and(|kept| same_file(kept, path))
        })
    }

    /// The first unsaved tab whose current revision has not been discarded.
    pub fn dirty_tab(&self, skipped: &[(u64, u64)]) -> Option<usize> {
        (0..self.tab_count()).find(|&index| {
            let tab = self.tab_at(index);
            tab.session.is_dirty() && !skipped.contains(&(tab.generation, tab.session.revision()))
        })
    }

    /// Records that document `generation`, not shown, was saved to `path`
    /// as it was at `state`.
    pub fn mark_saved_hidden(
        &mut self,
        generation: u64,
        state: ugu_core::history::StateId,
        path: PathBuf,
    ) {
        if let Some(tab) = self
            .others
            .iter_mut()
            .find(|tab| tab.generation == generation)
        {
            tab.session.mark_saved(state);
            tab.file.path = Some(path);
        }
    }

    /// Ends what the tab shown is doing before another is shown: a pending
    /// transform or placed text is applied, as changing tools does, and
    /// playback stops. When the document cannot take what is pending, says
    /// so and returns `false`, and the tab stays shown as it was.
    fn leave_tab(&mut self) -> bool {
        // Before `edit`, which would cut off a gesture without ending it.
        self.cancel_sizing();
        if self.edit(Session::settle).is_err() {
            self.notice = Some(tr("restyle-pending").to_owned());
            return false;
        }
        self.interaction = Interaction::Idle;
        self.tab.playback = None;
        self.tab.cache.drop_frames();
        self.tab.resume_playback = false;
        // Its answer would come while the tab is hidden, and be dropped:
        // it is asked again once the tab is shown.
        if let Some(click) = self.tab.area_clicks.front_mut() {
            click.asked = None;
        }
        self.tab.left_area = self.area;
        true
    }

    /// Shows the tab just made current: its pixels are uploaded again and
    /// what was asked of the worker while it was hidden is asked again.
    fn enter_tab(&mut self) {
        self.interaction = Interaction::Idle;
        // What was refused was the other document's.
        self.notice = None;
        self.spare_coverage.clear();
        self.helpers.clear();
        self.tab.requested = None;
        self.tab.failed_split = None;
        self.tab.onion.asked = None;
        self.tab.onion.failed = None;
        self.tab.failed_thumbnails.clear();
        self.tab.thumbnails_asked = false;
        self.upload_all();
        if let Some(area) = self.area {
            match self.tab.left_area.take() {
                Some(old) if self.tab.placed => {
                    for axis in 0..2 {
                        let grown = (area[axis + 2] - area[axis]) - (old[axis + 2] - old[axis]);
                        self.tab.offset[axis] += f64::from(grown / 2);
                    }
                }
                _ if !self.tab.placed => self.place(area),
                _ => {}
            }
        }
    }

    /// The document as it is now, shared with work off this thread.
    pub fn snapshot_now(&mut self) -> Arc<Document> {
        self.snapshot().document
    }

    pub fn mark_saved(&mut self, state: ugu_core::history::StateId) {
        self.tab.session.mark_saved(state);
    }

    /// Changes the session outside drawing. A stroke or drag under way ends
    /// first without its result, as Esc ends it, since the change may move
    /// or remove what it works on.
    pub fn edit<R>(&mut self, change: impl FnOnce(&mut Session) -> R) -> R {
        self.cancel_gesture();
        let before = self.tab.session.document().canvas;
        let key = self.key();
        self.tab.session.use_tools(&self.tools);
        let result = change(&mut self.tab.session);
        // A transform or text to place is an edit of its own, which the
        // canvas size would apply first.
        let session = &self.tab.session;
        if session.pending().is_some() || session.placed_text().is_some() {
            self.cancel_sizing();
        }
        self.record_colors();
        if self.tab.session.document().canvas != before {
            // A frame is of the canvas before.
            self.sizing = None;
            // The split is of the canvas before; what it shows stays until
            // the split of the new one arrives.
            self.tab.split = None;
            self.tab.outline_changed = None;
            self.tab.reference = None;
            self.spare_coverage.clear();
            self.helpers.clear();
            self.fit();
        } else if let Some((_, split)) = self.tab.split.as_mut() {
            split.set_alpha_locked(self.tab.session.document().alpha_locked(split.layer));
        }
        if self.key() != key {
            self.tab.area_clicks.clear();
        }
        self.follow_transform(key);
        result
    }

    /// Zooms around the middle of the canvas area.
    pub fn zoom_in_place(&mut self, notches: f32) {
        if let Some([left, top, right, bottom]) = self.area {
            let middle = [f64::from(left + right) / 2.0, f64::from(top + bottom) / 2.0];
            self.zoom(middle, ZOOM_STEP.powf(f64::from(notches)));
        }
    }

    /// Zooms to `scale` around the middle of the canvas area.
    pub fn zoom_to(&mut self, scale: f64) {
        let notches = (scale / self.tab.scale).ln() / ZOOM_STEP.ln();
        self.zoom_in_place(notches as f32);
    }

    /// The document point under `position`, in client physical pixels.
    pub fn document_point(&self, position: [f64; 2]) -> [f64; 2] {
        self.to_document(position)
    }

    /// Shows the whole document: at most at 100%, or for a small document as
    /// many whole times as fit.
    pub fn fit(&mut self) {
        if let Some(area) = self.area {
            self.place(area);
        }
    }

    pub fn sample_count(&self) -> usize {
        self.sample_count
    }

    /// Which document is shown, counting each one that replaced another.
    pub fn generation(&self) -> u64 {
        self.tab.generation
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    fn version(&self) -> Version {
        Version {
            document: self.tab.generation,
            revision: self.tab.session.revision(),
            posed: if self.tab.session.posing().is_some() {
                self.tab.posed
            } else {
                0
            },
        }
    }

    pub fn scale(&self) -> f64 {
        self.tab.scale
    }

    fn key(&self) -> Key {
        let document = self.tab.session.document();
        Key {
            version: self.version(),
            layer: self.tab.session.current_layer(),
            on_mask: self.tab.session.editing_mask(),
            frame: frame_in_cycle(self.tab.session.frame(), document.frames),
        }
    }

    pub fn contains(&self, position: [f64; 2]) -> bool {
        self.area.is_some_and(|[left, top, right, bottom]| {
            (f64::from(left)..f64::from(right)).contains(&position[0])
                && (f64::from(top)..f64::from(bottom)).contains(&position[1])
        })
    }

    fn input_point(&self, sample: &PointerSample) -> InputPoint {
        InputPoint {
            position: self.to_document(sample.position),
            pressure: sample.pressure,
            time: millis(sample.time),
        }
    }

    fn snapshot(&mut self) -> Snapshot {
        let revision = self.tab.session.revision();
        // A pose being dragged out is shown; once keyed it is the revision.
        if self.tab.session.posing().is_some() {
            return Snapshot {
                document: Arc::new(self.tab.session.shown_document().into_owned()),
                layers: Arc::new(self.tab.session.layer_revisions().clone()),
            };
        }
        match &self.tab.snapshot {
            Some((at, snapshot)) if *at == revision => snapshot.clone(),
            _ => {
                let snapshot = Snapshot {
                    document: Arc::new(self.tab.session.document().clone()),
                    layers: Arc::new(self.tab.session.layer_revisions().clone()),
                };
                self.tab.snapshot = Some((revision, snapshot.clone()));
                snapshot
            }
        }
    }

    /// Where renders for export go, after the canvas's own.
    pub fn renders(&self) -> Renders {
        self.tab.cache.renders()
    }

    /// The thumbnail of paint layer `id` and the revision it shows.
    pub fn thumbnail(&self, id: LayerId) -> Option<(u64, &Arc<Pixmap>)> {
        self.tab
            .thumbnails
            .get(&id)
            .map(|(revision, pixels)| (*revision, pixels))
    }

    /// Asks for the thumbnails of layers whose pixels changed since theirs
    /// were drawn, unless some are already on their way.
    fn sync_thumbnails(&mut self) {
        if self.tab.thumbnails_asked
            || matches!(
                self.interaction,
                Interaction::Drawing { .. } | Interaction::Blending { .. }
            )
        {
            return;
        }
        let revisions = self.tab.session.layer_revisions();
        let frames = self.tab.session.document().frames;
        let mut stale = Vec::new();
        thumbnail_keys(
            &self.tab.session.document().layers,
            frames,
            revisions,
            &mut |id, key| {
                if self
                    .tab
                    .thumbnails
                    .get(&id)
                    .is_none_or(|(shown, _)| *shown != key)
                    && self.tab.failed_thumbnails.get(&id) != Some(&key)
                {
                    stale.push((id, key));
                }
            },
        );
        if stale.is_empty() {
            return;
        }
        let snapshot = self.snapshot();
        self.tab
            .cache
            .request_thumbnails(self.tab.generation, stale, snapshot.document);
        self.tab.thumbnails_asked = true;
    }

    /// Shows a pending transform as it is now, asks for a new split when the
    /// shown one no longer matches, and for thumbnails that are out of date.
    /// Playback shows whole frames instead of a split.
    pub fn sync(&mut self) {
        self.tab.session.use_tools(&self.tools);
        self.record_colors();
        self.refresh_preview();
        self.refresh_text_preview();
        self.sync_thumbnails();
        self.sync_onion();
        self.end_area_clicks();
        self.finish_layer_pick();
        let key = self.key();
        if self.tab.failed_split != Some(key) {
            self.tab.failed_split = None;
        }
        if self.tab.playback.is_some() || self.tab.failed_split.is_some() {
            return;
        }
        // A split stamped where a full render now draws its layer from
        // elsewhere still shows, and takes strokes, until it is drawn again.
        let shown = self
            .tab
            .split
            .as_ref()
            .filter(|(_, split)| !split.redraw)
            .map(|(shown, _)| *shown);
        if shown != Some(key) && self.tab.requested != Some(key) {
            let budget = Budget::now(self.tab.cache.surface_bytes() as u64);
            self.tab.cache.set_surface_budget(budget.surfaces);
            let snapshot = self.snapshot();
            self.tab.cache.request(key, snapshot);
            self.tab.requested = Some(key);
        }
    }

    /// Whether renders asked for have not come back yet.
    #[cfg(test)]
    pub fn awaits_renders(&self) -> bool {
        self.tab.requested.is_some() || self.tab.thumbnails_asked
    }

    /// Takes a finished render if it is still wanted.
    pub fn adopt(&mut self, rendered: Rendered) {
        match rendered {
            Rendered::Split {
                key,
                split,
                display,
            } => {
                if self.tab.requested == Some(key) {
                    self.tab.requested = None;
                }
                if key != self.key() || self.tab.playback.is_some() {
                    return;
                }
                self.tab.failed_split = None;
                self.tab.held = None;
                self.tab.display = display;
                let [width, height] = self.tab.session.document().canvas;
                self.tab
                    .onion
                    .cover(&mut self.tab.display, [0, 0, width, height]);
                self.tab.split = Some((key, *split));
                self.tab.preview = None;
                self.tab.text_preview = None;
                self.upload_all();
                self.refresh_preview();
                self.refresh_text_preview();
                match &mut self.interaction {
                    Interaction::Drawing { rect, .. } => {
                        let rect = *rect;
                        self.recomposite(rect);
                    }
                    Interaction::Blending {
                        tracker,
                        blending,
                        rect,
                        moved,
                    } => {
                        if let Some(tracker) = tracker {
                            tracker.reset();
                        }
                        *blending = None;
                        *rect = None;
                        *moved = true;
                    }
                    // Its preview is made for the edited layer of the split
                    // shown, which a cel added as the drag began changes.
                    Interaction::Gradient { moved, .. } => *moved = true,
                    _ => {}
                }
            }
            Rendered::SplitFailed(key) => {
                if self.tab.requested == Some(key) {
                    self.tab.requested = None;
                    if key == self.key() {
                        self.tab.failed_split = Some(key);
                    }
                }
            }
            Rendered::Frame {
                version,
                frame,
                preview,
                pixels,
            } => {
                if let Some(playback) = self.tab.playback.as_mut()
                    && playback.version == version
                    && playback.preview == preview
                {
                    playback.frames.insert(frame, pixels);
                }
            }
            Rendered::Onion { key, pixels } => self.adopt_onion(key, Some(pixels)),
            Rendered::OnionFailed(key) => self.adopt_onion(key, None),
            Rendered::Reference {
                document,
                number,
                pixels,
            } => {
                if document != self.tab.generation {
                    return;
                }
                let key = self.key();
                let Some(click) = self
                    .tab
                    .area_clicks
                    .front_mut()
                    .filter(|click| click.number == number && click.asked == Some(key))
                else {
                    return;
                };
                click.read = Some(pixels.is_some());
                if pixels.is_some() {
                    self.tab.reference = pixels;
                }
                self.end_area_clicks();
            }
            Rendered::Thumbnails {
                document,
                failed,
                thumbnails,
            } => {
                if document != self.tab.generation {
                    return;
                }
                self.tab.thumbnails_asked = false;
                if let Some((id, key)) = failed {
                    self.tab.failed_thumbnails.insert(id, key);
                }
                for (id, revision, pixels) in thumbnails {
                    self.tab.failed_thumbnails.remove(&id);
                    self.tab.thumbnails.insert(id, (revision, Arc::new(pixels)));
                }
                let document = self.tab.session.document();
                self.tab
                    .failed_thumbnails
                    .retain(|id, _| document.layer(*id).is_some());
                self.tab
                    .thumbnails
                    .retain(|id, _| document.layer(*id).is_some());
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        self.tab.playback.is_some()
    }

    /// Whether the wobble animation may play, from the settings.
    pub fn animation_allowed(&self) -> bool {
        self.animation_allowed
    }

    /// Allows the wobble animation to play or not; not stops it.
    pub fn allow_animation(&mut self, allowed: bool) {
        let changed = self.animation_allowed != allowed;
        self.animation_allowed = allowed;
        if !allowed {
            self.tab.resume_playback = false;
            if self.is_playing() {
                self.toggle_playback();
            }
        }
        if changed {
            self.sync_onion();
        }
    }

    /// Stops on the frame shown, which stays until the split of it arrives;
    /// false when not playing.
    fn stop_playback(&mut self) -> bool {
        let Some(playback) = self.tab.playback.take() else {
            return false;
        };
        self.tab.cache.drop_frames();
        self.tab.held = Some(playback.shown);
        self.upload_all();
        true
    }

    /// Stops on the frame shown while a stroke is drawn or an area clicked,
    /// and plays on once it is over.
    fn pause_playback(&mut self) {
        if self.stop_playback() {
            self.tab.resume_playback = true;
        }
    }

    /// Plays from the current frame, or stops on the frame shown.
    pub fn toggle_playback(&mut self) {
        // Paused for a stroke, it stays stopped. Stopping changes nothing a
        // drag under way depends on, so the drag goes on.
        if std::mem::take(&mut self.tab.resume_playback) || self.stop_playback() {
            return;
        }
        if !self.animation_allowed {
            return;
        }
        // Playing would end whatever is being dragged, so it waits until
        // that is over, as it does after a stroke that paused it.
        if self.tab.layer_pick.is_some() || !matches!(self.interaction, Interaction::Idle) {
            self.tab.resume_playback = true;
            return;
        }
        self.cancel_sizing();
        // Playing moves through frames, which applies a pending transform or
        // placed text.
        if !self.apply_pending() {
            return;
        }
        // Stopping asks for a split of the frame it stops on. Until then the
        // old one's layer surfaces would only keep the renderer from reusing
        // them for playback.
        self.tab.split = None;
        self.tab.requested = None;
        self.spare_coverage.clear();
        self.helpers.clear();
        let shown = self.tab.held.take().unwrap_or_else(|| {
            let display = std::mem::replace(&mut self.tab.display, Pixmap::new(1, 1));
            (Arc::new(display), 1)
        });
        tracing::debug!("playback started");
        self.tab.playback = Some(Playback {
            next: self.tab.session.frame() + 1,
            due: Instant::now(),
            frames: HashMap::new(),
            version: self.version(),
            preview: preview(self.tab.scale),
            ahead: 0,
            shown,
            window: None,
        });
    }

    /// Shows the next frame if it is due and rendered, and returns when to
    /// look again; `None` when not playing.
    pub fn tick(&mut self, now: Instant) -> Option<Instant> {
        // Playing on would end whatever is being dragged.
        if self.tab.resume_playback
            && matches!(self.interaction, Interaction::Idle)
            && self.tab.area_clicks.is_empty()
            && self.tab.layer_pick.is_none()
        {
            self.tab.resume_playback = false;
            self.toggle_playback();
        }
        let document = self.tab.session.document();
        let (frames, fps) = (document.frames, f64::from(document.frames_per_second));
        let period = Duration::from_secs_f64(1.0 / fps);
        let version = self.version();
        let preview = preview(self.tab.scale);
        let shrink = preview.shrink;
        let playback = self.tab.playback.as_ref()?;
        if playback.version != version || playback.preview != preview || playback.ahead == 0 {
            // The frames held are given back first, so they count as free.
            self.tab.playback.as_mut()?.frames.clear();
            let (ahead, surfaces) = frames_ahead(document, shrink);
            self.tab.cache.set_surface_budget(surfaces);
            let playback = self.tab.playback.as_mut()?;
            playback.version = version;
            playback.preview = preview;
            playback.ahead = ahead;
            playback.window = None;
        }
        let playback = self.tab.playback.as_mut()?;
        let ahead = playback.ahead;
        let cycle = frame_in_cycle(playback.next, frames);
        let covered = playback
            .window
            .is_some_and(|start| (cycle + frames - start) % frames < ahead);
        let mut shown = false;
        if now >= playback.due
            && let Some(pixels) = playback.frames.get(&cycle)
        {
            playback.shown = (pixels.clone(), shrink);
            playback.next += 1;
            // Keep the cadence unless a wait for rendering put it behind.
            playback.due = if now - playback.due < period {
                playback.due + period
            } else {
                now + period
            };
            shown = true;
        }
        let wake = playback.due.max(now + Duration::from_millis(1));

        if !covered {
            // From the next frame onwards, as far as the budget allows;
            // frames outside that window are let go.
            let wanted: Vec<u32> = (0..ahead).map(|offset| (cycle + offset) % frames).collect();
            playback.frames.retain(|at, _| wanted.contains(at));
            let missing: Vec<u32> = wanted
                .into_iter()
                .filter(|at| !playback.frames.contains_key(at))
                .collect();
            playback.window = Some(cycle);
            let snapshot = self.snapshot();
            self.tab
                .cache
                .request_frames(version, &missing, &snapshot, preview);
        }
        if shown {
            let playback = self.tab.playback.as_ref().expect("playing");
            let held: usize = playback
                .frames
                .values()
                .map(|pixels| pixels.data().len() * 4)
                .sum();
            tracing::debug!(
                frame = cycle,
                ahead,
                held_mib = held >> 20,
                surfaces_mib = self.tab.cache.surface_bytes() >> 20,
                "playback frame shown"
            );
            let next = playback.next;
            if self.tab.session.set_frame(next - 1).is_err() {
                self.notice = Some(tr("restyle-pending").to_owned());
                self.stop_playback();
                return None;
            }
            self.upload_all();
        }
        Some(wake)
    }

    /// Puts what the document was drawn, filled and written with in the
    /// colour history.
    fn record_colors(&mut self) {
        for color in self.tab.session.take_used_colors() {
            self.tools.colors.record(color);
        }
    }

    /// Puts back together the part of the display that pixels `rect` of
    /// the split's layer reach where the frame shows it, with the stroke
    /// being drawn and the onion skin.
    fn recomposite(&mut self, rect: Option<PixelRect>) {
        let (Some(rect), Some((_, split))) = (rect, &self.tab.split) else {
            return;
        };
        if split.editing_mask() != self.tab.session.editing_mask() {
            return;
        }
        if split.has_outline() {
            self.tab.outline_changed = union(self.tab.outline_changed, Some(rect));
            return;
        }
        let canvas = self.tab.session.document().canvas;
        let Some(rect) = split.shown(rect, canvas) else {
            return;
        };
        self.recomposite_screen(rect);
    }

    fn recomposite_screen(&mut self, rect: PixelRect) {
        let Some((_, split)) = &self.tab.split else {
            return;
        };
        shown_while(&self.interaction, split, rect, &mut self.tab.display);
        self.tab.onion.cover(&mut self.tab.display, rect);
        self.upload = union(self.upload, Some(rect));
    }

    /// Shows the changes `recomposite` set aside for a layer with an
    /// outline: drawing it for each sample would fall behind the pen
    /// (evidence.md section 112).
    fn show_outline_changes(&mut self) {
        let Some(changed) = self.tab.outline_changed.take() else {
            return;
        };
        let Some((_, split)) = self.tab.split.as_mut() else {
            return;
        };
        let drawn = drawn(&self.interaction);
        let gradient = match &self.interaction {
            Interaction::Gradient {
                destination: gradient::Destination::Current | gradient::Destination::Replace,
                preview: Some(preview),
                ..
            } => Some(preview.as_ref()),
            _ => None,
        };
        let changed = split.refresh_outline(&drawn, gradient, changed);
        let canvas = self.tab.session.document().canvas;
        let Some(rect) = split.shown(changed, canvas) else {
            return;
        };
        self.recomposite_screen(rect);
    }

    // Changing the active layer doesn't change the frame's hit surfaces.
    fn layer_hits_ready(&self, key: Key) -> bool {
        self.tab.split.as_ref().is_some_and(|(shown, split)| {
            shown.version == key.version && shown.frame == key.frame && !split.redraw
        })
    }

    fn request_layer_pick(&mut self, position: [f64; 2], mode: Combine) {
        self.pause_playback();
        // A render may have arrived between pointer messages, before sync.
        self.finish_layer_pick();
        self.pick_layer_at(self.to_document(position), mode);
    }

    fn finish_layer_pick(&mut self) {
        let Some(pick) = self.tab.layer_pick.take() else {
            return;
        };
        if pick.key != self.key() || self.tab.failed_split == Some(pick.key) {
            return;
        }
        if !self.layer_hits_ready(pick.key) {
            self.tab.layer_pick = Some(pick);
            return;
        }
        for (point, mode) in pick.points {
            self.pick_layer_at(point, mode);
        }
    }

    fn pick_layer_at(&mut self, point: [f64; 2], mode: Combine) {
        let key = self.key();
        if !self.layer_hits_ready(key) {
            if self.tab.failed_split != Some(key) {
                let pending = self.tab.layer_pick.get_or_insert_with(|| LayerPick {
                    key,
                    points: Vec::new(),
                });
                if pending.points.last() != Some(&(point, mode)) {
                    pending.points.push((point, mode));
                }
            }
            return;
        }
        if let Some(hit) = self.layer_at_document_point(point, true) {
            let dragging = matches!(self.interaction, Interaction::PickingLayer(_));
            self.edit_settled(|session| match mode {
                Combine::Replace => session.select_layer(hit),
                Combine::Add if !session.is_layer_selected(hit) => {
                    session.toggle_layer_selected(hit)
                }
                Combine::Subtract if session.is_layer_selected(hit) => {
                    session.toggle_layer_selected(hit)
                }
                _ => Ok(()),
            });
            if dragging {
                self.interaction = Interaction::PickingLayer(mode);
            }
        }
    }

    /// How a click or drag with the layer key held changes which layers are
    /// selected.
    fn layer_pick_mode(&self) -> Combine {
        match self.modifiers {
            (true, false) => Combine::Add,
            (false, true) => Combine::Subtract,
            _ => Combine::Replace,
        }
    }

    pub fn apply(&mut self, input: CanvasInput) {
        let finishing = matches!(
            input,
            CanvasInput::End(_) | CanvasInput::Cancel | CanvasInput::PinchEnd
        );
        if let CanvasInput::Begin(gesture, ..) = &input {
            // Adding or removing layers builds on the picks still waiting.
            if *gesture != Gesture::Layer || self.layer_pick_mode() == Combine::Replace {
                self.tab.layer_pick = None;
            }
            if let Some(held) = self.held_tool.as_mut() {
                held.used = true;
            }
        }
        if let CanvasInput::Begin(_, _, sample)
        | CanvasInput::Extend(sample)
        | CanvasInput::End(sample) = &input
        {
            self.drawn_at = Some(sample.position);
        }
        // A click and a drag use different tools. Some devices deliver
        // the first displacement only with the release sample.
        if let CanvasInput::Extend(sample) | CanvasInput::End(sample) = &input {
            let moved = |start: [f64; 2]| {
                (start[0] - sample.position[0]).hypot(start[1] - sample.position[1])
                    >= 3.0 * f64::from(self.pixels_per_point)
            };
            match &self.interaction {
                Interaction::ShapePress(start) if moved(start.position) => {
                    let start = *start;
                    self.interaction = Interaction::Idle;
                    self.begin_shape(&start);
                }
                Interaction::WandPress(start, kind) if moved(*start) => {
                    let (start, kind) = (*start, *kind);
                    self.interaction = Interaction::Idle;
                    // An existing pixel selection travels with the selected ink.
                    if self.moves_with_keys() && self.tab.session.selection().is_none() {
                        self.begin_pose_drag(start, kind);
                    } else {
                        self.begin_still_move_drag(start);
                    }
                }
                _ => {}
            }
        }
        match input {
            CanvasInput::Begin(Gesture::Pan, _, sample) => {
                self.interaction = Interaction::Panning {
                    last: sample.position,
                };
            }
            CanvasInput::Begin(Gesture::Turn, _, sample) => self.begin_turn_drag(sample.position),
            CanvasInput::Begin(Gesture::Zoom, _, sample) => self.begin_zoom_drag(sample.position),
            CanvasInput::Begin(Gesture::ZoomOut, _, sample) => {
                self.begin_zoom_out_drag(sample.position);
            }
            CanvasInput::Begin(Gesture::Pick, _, sample) => match self.right_click_action {
                crate::settings::RightClickAction::Eyedropper => {
                    self.sample_count += 1;
                    self.begin_pick(sample.position);
                }
                crate::settings::RightClickAction::Pan => {
                    self.interaction = Interaction::Panning {
                        last: sample.position,
                    };
                }
                crate::settings::RightClickAction::None => {}
            },
            CanvasInput::Begin(Gesture::BrushSize, _, sample) => {
                self.begin_brush_sizing(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.sizing.is_some() => {
                self.sample_count += 1;
                self.begin_sizing_drag(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample)
                if self.tab.session.pending().is_some() =>
            {
                self.sample_count += 1;
                self.begin_transform_drag(sample.position);
            }
            // The eraser end of a stylus erases regardless of the active tool.
            CanvasInput::Begin(Gesture::Draw, kind, sample)
                if kind == PointerKind::Pen && sample.inverted =>
            {
                self.sample_count += 1;
                self.begin_stroke(kind, &sample);
            }
            CanvasInput::Begin(Gesture::Layer, _, sample) => {
                let mode = self.layer_pick_mode();
                self.interaction = Interaction::PickingLayer(mode);
                self.request_layer_pick(sample.position, mode);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.picks() => {
                self.sample_count += 1;
                self.begin_pick(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, kind, sample) if self.tools.tool == Tool::Move => {
                self.sample_count += 1;
                if self.moves_with_keys() {
                    self.begin_pose_drag(sample.position, kind);
                } else {
                    self.begin_still_move_drag(sample.position);
                }
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.picks_layer_with_modifiers() => {
                self.sample_count += 1;
                self.interaction = Interaction::PickingLayer(Combine::Replace);
                self.request_layer_pick(sample.position, Combine::Replace);
            }
            // Ctrl+Click action (Move Layer / Pick Layer / None).
            CanvasInput::Begin(Gesture::Draw, kind, sample)
                if self.command_modifier
                    && self.modifiers == (false, false)
                    && self.ctrl_click_action != crate::settings::CtrlClickAction::None =>
            {
                self.sample_count += 1;
                match self.ctrl_click_action {
                    crate::settings::CtrlClickAction::MoveLayer => {
                        if self.clip_studio && self.tools.tool == Tool::Wand {
                            self.interaction = Interaction::WandPress(sample.position, kind);
                        } else if self.moves_with_keys() {
                            self.begin_pose_drag(sample.position, kind);
                        } else {
                            self.begin_still_move_drag(sample.position);
                        }
                    }
                    crate::settings::CtrlClickAction::PickLayer => {
                        self.request_layer_pick(sample.position, Combine::Replace);
                    }
                    crate::settings::CtrlClickAction::None => {}
                }
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.tools.tool == Tool::Symmetry => {
                self.sample_count += 1;
                self.begin_ruler_drag(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.tools.tool == Tool::Select => {
                self.sample_count += 1;
                self.notice = None;
                let point = self.to_document(sample.position);
                let combine = if !self.clip_studio
                    && matches!(
                        self.tools.selection_shape,
                        ugu_session::ShapeKind::Pen | ugu_session::ShapeKind::Erase
                    ) {
                    Combine::Replace
                } else {
                    self.combine()
                };
                if self.tools.selection_shape == ugu_session::ShapeKind::Polyline {
                    let close_threshold = 10.0 * f64::from(self.pixels_per_point);
                    let closing = self.tab.session.lasso().and_then(|l| {
                        (l.kind == ugu_session::ShapeKind::Polyline && l.points.len() >= 3)
                            .then(|| l.points[0])
                    });
                    if let Some(first) = closing {
                        let first_client = self.to_client(first);
                        let dist = (sample.position[0] - first_client[0])
                            .hypot(sample.position[1] - first_client[1]);
                        if dist <= close_threshold {
                            self.finish_selection(first);
                            return;
                        }
                    }
                    self.tab.session.add_polyline_vertex(point, combine);
                    self.interaction = Interaction::Selecting;
                } else {
                    self.tab
                        .session
                        .begin_selection(self.tools.selection_shape, point, combine);
                    self.interaction = Interaction::Selecting;
                }
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.tools.tool == Tool::Text => {
                self.sample_count += 1;
                self.press_text(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample)
                if matches!(self.tools.tool, Tool::Wand | Tool::Fill) =>
            {
                self.sample_count += 1;
                let point = self.to_document(sample.position);
                self.click_area(point);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.tools.tool == Tool::Gradient => {
                self.sample_count += 1;
                self.begin_gradient(sample.position);
            }
            CanvasInput::Begin(Gesture::Draw, _, sample) if self.tools.tool == Tool::Shape => {
                self.sample_count += 1;
                if self.clip_studio && self.modifiers.1 {
                    self.interaction = Interaction::ShapePress(sample);
                } else {
                    self.begin_shape(&sample);
                }
            }
            CanvasInput::Begin(Gesture::Draw, kind, sample) => {
                self.sample_count += 1;
                self.begin_stroke(kind, &sample);
            }
            CanvasInput::Extend(sample) => {
                self.sample_count += 1;
                match &mut self.interaction {
                    Interaction::Drawing { shape: true, .. } => self.drag_shape(&sample),
                    Interaction::Drawing { .. } | Interaction::Blending { .. } => {
                        self.extend_stroke(&sample)
                    }
                    Interaction::PickingLayer(mode) => {
                        let mode = *mode;
                        self.request_layer_pick(sample.position, mode);
                    }
                    Interaction::ShapePress(_) | Interaction::WandPress(..) => {}
                    Interaction::Selecting => {
                        let point = self.to_document(sample.position);
                        self.tab.session.extend_selection(point);
                    }
                    Interaction::Transforming { .. } => self.drag_transform(sample.position),
                    Interaction::StillMoving { .. } => self.drag_still_move(sample.position),
                    Interaction::Posing(_) => self.drag_pose(sample.position),
                    Interaction::Ruling { .. } => self.drag_ruler(sample.position),
                    Interaction::Sizing { .. } => self.drag_sizing(sample.position),
                    Interaction::BrushSizing { .. } => self.drag_brush_size(sample.position),
                    Interaction::MovingText { .. } => self.drag_text(sample.position),
                    Interaction::Picking(_) => self.pick(sample.position),
                    Interaction::Gradient { .. } => self.drag_gradient(sample.position),
                    Interaction::Panning { .. }
                    | Interaction::Turning { .. }
                    | Interaction::Zooming { .. } => {
                        self.drag_view(sample.position);
                    }
                    Interaction::Pinching { .. } | Interaction::Idle => {}
                }
            }
            CanvasInput::End(sample) => {
                self.sample_count += 1;
                match std::mem::replace(&mut self.interaction, Interaction::Idle) {
                    Interaction::ShapePress(start) => self.pick(start.position),
                    Interaction::PickingLayer(mode) => {
                        self.request_layer_pick(sample.position, mode);
                    }
                    Interaction::WandPress(start, _) => {
                        self.click_area_with(self.to_document(start), true);
                    }
                    Interaction::Drawing {
                        live,
                        copies,
                        rect,
                        shape,
                        on_mask,
                        ..
                    } => {
                        let before = self.key();
                        let had = (!on_mask)
                            .then(|| layer_ops(self.tab.session.document(), before.layer).len());
                        let point = self.input_point(&sample);
                        let outcome = if shape {
                            let drag = self.shape_drag();
                            self.tab.session.end_shape(point.position, drag)
                        } else {
                            self.tab.session.end_stroke(point)
                        };
                        self.end_drawing(before, had, outcome, live, copies, rect);
                    }
                    Interaction::Blending { blending, rect, .. } => {
                        let restored = blending.and_then(|b| {
                            self.tab
                                .split
                                .as_mut()
                                .and_then(|(_, split)| split.end_blend(b))
                        });
                        let before = self.key();
                        let had = Some(layer_ops(self.tab.session.document(), before.layer).len());
                        let point = self.input_point(&sample);
                        let outcome = self.tab.session.end_stroke(point);
                        self.end_blending(before, had, outcome, union(rect, restored));
                    }
                    Interaction::Selecting => {
                        let is_polyline = self
                            .tab
                            .session
                            .lasso()
                            .is_some_and(|l| l.kind == ugu_session::ShapeKind::Polyline);
                        if !is_polyline {
                            let point = self.to_document(sample.position);
                            self.finish_selection(point);
                        }
                    }
                    dragging @ Interaction::Transforming { .. } => {
                        self.interaction = dragging;
                        self.drag_transform(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    moving @ Interaction::StillMoving { .. } => {
                        self.interaction = moving;
                        self.end_still_move(sample.position);
                    }
                    posing @ Interaction::Posing(_) => {
                        self.interaction = posing;
                        self.end_pose_drag(sample.position);
                    }
                    sizing @ Interaction::Sizing { .. } => {
                        self.interaction = sizing;
                        self.drag_sizing(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    sizing @ Interaction::BrushSizing { .. } => {
                        self.interaction = sizing;
                        self.drag_brush_size(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    ruling @ Interaction::Ruling { .. } => {
                        self.interaction = ruling;
                        self.end_ruler_drag(sample.position);
                    }
                    moving @ Interaction::MovingText { .. } => {
                        self.interaction = moving;
                        self.drag_text(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    picking @ Interaction::Picking(_) => {
                        self.interaction = picking;
                        self.pick(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    gradient @ Interaction::Gradient { .. } => {
                        self.interaction = gradient;
                        self.drag_gradient(sample.position);
                        if let Interaction::Gradient {
                            from,
                            to,
                            destination,
                            preview,
                            ..
                        } = std::mem::replace(&mut self.interaction, Interaction::Idle)
                        {
                            self.end_gradient(from, to, destination, preview);
                        }
                    }
                    view @ (Interaction::Panning { .. } | Interaction::Turning { .. }) => {
                        self.interaction = view;
                        self.drag_view(sample.position);
                        self.interaction = Interaction::Idle;
                    }
                    view @ Interaction::Zooming { .. } => {
                        self.interaction = view;
                        self.end_zoom_drag(sample.position);
                    }
                    Interaction::Pinching { .. } | Interaction::Idle => {}
                }
            }
            CanvasInput::Cancel => {
                self.cancel_gesture();
            }
            CanvasInput::Zoom { position, notches } => {
                self.zoom(position, ZOOM_STEP.powf(f64::from(notches)));
            }
            CanvasInput::Turn { notches } => self.turn_by(TURN_STEP * f64::from(notches)),
            CanvasInput::Scroll { delta: [x, y] } => {
                self.tab.offset[0] += x;
                self.tab.offset[1] += y;
            }
            CanvasInput::Magnify { position, factor } => self.zoom(position, factor),
            CanvasInput::Rotate { degrees } => self.turn_by(degrees),
            CanvasInput::Pinch { fingers, fresh } => self.pinch(fingers, fresh),
            CanvasInput::PinchEnd => {
                if matches!(self.interaction, Interaction::Pinching { .. }) {
                    self.interaction = Interaction::Idle;
                }
            }
        }
        if finishing {
            self.finish_pending_tool_hold();
        }
    }

    /// Ends a drawing, panning or selecting gesture without its result;
    /// returns whether there was one.
    fn cancel_gesture(&mut self) -> bool {
        self.tab.layer_pick = None;
        match std::mem::replace(&mut self.interaction, Interaction::Idle) {
            Interaction::Drawing { rect, .. } => {
                self.tab.session.cancel_stroke();
                self.recomposite(rect);
            }
            Interaction::Blending { blending, rect, .. } => {
                let restored = blending.and_then(|b| {
                    self.tab
                        .split
                        .as_mut()
                        .and_then(|(_, split)| split.end_blend(b))
                });
                self.tab.session.cancel_stroke();
                self.recomposite(union(rect, restored));
            }
            Interaction::Selecting => {
                self.tab.session.cancel_selection();
            }
            Interaction::Gradient { destination, .. } => self.cancel_gradient(destination),
            Interaction::Transforming {
                base, base_corners, ..
            } => {
                if let Some(corners) = base_corners {
                    self.tab.session.set_free_corners(corners);
                } else {
                    self.tab.session.set_transform(base);
                }
                self.refresh_preview();
            }
            Interaction::StillMoving { .. } => {
                self.cancel_transform();
            }
            Interaction::Posing(_) => {
                self.tab.session.cancel_pose();
            }
            Interaction::Sizing { base, .. } => self.undrag_sizing(base),
            Interaction::BrushSizing { base, .. } => self.undrag_brush_size(base),
            Interaction::Ruling { base, .. } => self.set_symmetry(base),
            Interaction::MovingText { base, .. } => {
                if let Some(outline) = self
                    .tab
                    .session
                    .placed_text()
                    .map(|placed| placed.outline.clone())
                {
                    let _ = self.tab.session.place_text(&self.tools, base, outline);
                }
                self.refresh_text_preview();
            }
            Interaction::Panning { .. }
            | Interaction::PickingLayer(_)
            | Interaction::ShapePress(_)
            | Interaction::WandPress(..)
            | Interaction::Picking(_)
            | Interaction::Turning { .. }
            | Interaction::Zooming { .. }
            | Interaction::Pinching { .. } => {}
            Interaction::Idle => return false,
        }
        true
    }

    /// Whether a press on the canvas is being dragged.
    pub fn dragging(&self) -> bool {
        !matches!(self.interaction, Interaction::Idle)
    }

    /// Esc: ends the gesture under way without its result, else stops
    /// sizing the canvas, else deselects.
    pub fn escape(&mut self) {
        if self.cancel_gesture() {
            self.finish_pending_tool_hold();
            return;
        }
        if self.sizing.is_some() {
            self.cancel_sizing();
        } else {
            self.edit(Session::escape);
        }
    }

    /// The modifier keys held, which decide how a dragged shape selects.
    pub fn set_modifiers(&mut self, shift: bool, alt: bool) {
        self.modifiers = (shift, alt);
    }

    pub fn hold_view(&mut self, key: egui::Key, gesture: Gesture) {
        self.view_key = Some((key, gesture));
    }

    pub fn view_key(&self) -> Option<egui::Key> {
        self.view_key.map(|(key, _)| key)
    }

    pub fn clear_view_key(&mut self) {
        self.view_key = None;
    }

    pub fn set_animation_tools(&mut self, on: bool) {
        self.animation_tools = on;
    }

    pub fn animation_tools(&self) -> bool {
        self.animation_tools
    }

    pub fn moves_with_keys(&self) -> bool {
        self.animation_tools() && self.animation_allowed
    }

    pub fn set_modifier_actions(
        &mut self,
        right_click: crate::settings::RightClickAction,
        ctrl_click: crate::settings::CtrlClickAction,
    ) {
        self.right_click_action = right_click;
        self.ctrl_click_action = ctrl_click;
    }

    /// Updates the rubber-band preview vertex for an active polyline selection.
    pub fn preview_polyline(&mut self, client_pos: [f64; 2]) {
        let point = self.to_document(client_pos);
        self.tab.session.preview_polyline(point);
    }

    /// Commits an active polyline selection (e.g. on Enter or double-click).
    pub fn commit_polyline(&mut self) -> bool {
        let Some(first) = self.tab.session.lasso().and_then(|l| {
            (l.kind == ugu_session::ShapeKind::Polyline && l.points.len() >= 3).then(|| l.points[0])
        }) else {
            return false;
        };
        self.finish_selection(first);
        true
    }

    fn finish_selection(&mut self, point: [f64; 2]) {
        let lasso_kind = self.tab.session.lasso().map(|l| l.kind);
        let paints = self.tools.lasso_paints
            && lasso_kind.is_some_and(|kind| {
                !matches!(
                    kind,
                    ugu_session::ShapeKind::Pen | ugu_session::ShapeKind::Erase
                )
            });
        let need_reference = paints && self.tools.fill.enclose_and_fill;
        if need_reference && !self.apply_pending() {
            return;
        }
        let before = self.key();
        let ended = if need_reference {
            let reference = match self.tools.fill.reads {
                Reads::Current => Reference::Layer(self.tab.session.current_layer()),
                Reads::Marked => Reference::Marked,
                Reads::Visible => Reference::Visible,
            };
            let document = self.tab.session.document();
            let frame = self.tab.session.frame();
            let plan = RenderPlan::reference(document, reference, frame).without_wobble();
            let read = !plan.layers.is_empty()
                && (self.reference_from_split(&plan) || {
                    // The shape is committed synchronously. Read the exact same
                    // transparent reference as the bucket, including on a cold cache.
                    let snapshot = self.snapshot_now();
                    self.tab.reference = self.renders().render(snapshot, plan, frame);
                    self.tab.reference.is_some()
                });
            let ref_slice = self
                .tab
                .reference
                .as_ref()
                .filter(|_| read)
                .map(|p| p.data_as_u8_slice().as_chunks::<4>().0);
            self.tab
                .session
                .end_selection_with_reference(&self.tools, point, ref_slice)
        } else {
            self.tab.session.end_selection(&self.tools, point)
        };
        self.record_colors();
        if paints {
            self.after_fill(before, ended);
        }
    }

    /// Document-wide orientation change (flip H/V, rotate 90° CW/CCW/180°).
    pub fn orient_canvas(&mut self, orientation: ugu_core::ops::Orientation) {
        self.notice = None;
        let result = self.edit(|session| session.orient_canvas(orientation));
        self.report(result);
    }

    pub fn rename_layer(&mut self, id: LayerId, name: String) {
        // A thumbnail click can commit the name and select ink in the same
        // frame. Keep the current surfaces usable for that click only when
        // the rename cannot also commit a pending pixel edit.
        let before = self.key();
        let only_name = !self.dragging()
            && self.session().pending().is_none()
            && self.session().placed_text().is_none();
        let result = self.edit(|s| s.update_layer(id, "Rename layer", |layer| layer.name = name));
        let after = self.key();
        if only_name
            && matches!(result, Ok(Outcome::Committed(_)))
            && let Some((shown, _)) = self.tab.split.as_mut()
            && *shown == before
        {
            shown.version.revision = after.version.revision;
        }
        self.report(result);
    }

    pub fn create_layer_mask(&mut self, from_selection: bool) {
        self.notice = None;
        let result = self.edit(|session| session.create_layer_mask(true, from_selection));
        self.report(result);
    }

    pub fn toggle_layer_mask(&mut self) {
        self.notice = None;
        let result = self.edit(Session::toggle_layer_mask);
        self.report(result);
    }

    pub fn invert_layer_mask(&mut self) {
        self.notice = None;
        let result = self.edit(Session::invert_layer_mask);
        self.report(result);
    }

    pub fn delete_layer_mask(&mut self) {
        self.notice = None;
        let result = self.edit(Session::delete_layer_mask);
        self.report(result);
    }

    pub fn set_editing_mask(&mut self, editing: bool) {
        if self.apply_pending() {
            self.edit(|s| s.set_editing_mask(editing));
        }
    }

    /// Records a tool shortcut key pressed so releasing it after holding
    /// (>= 200ms) or performing a stroke/action reverts to the previous tool.
    pub fn begin_tool_hold(
        &mut self,
        key: egui::Key,
        previous_tool: Tool,
        previous_pen: Option<ugu_core::brush::Preset>,
        now: Instant,
    ) {
        if self.held_tool.as_ref().is_some_and(|h| h.key == key) {
            return;
        }
        self.held_tool = Some(HeldTool {
            key,
            pressed_at: now,
            previous_tool,
            previous_pen,
            pixel_mode: self.tab.session.pixel_mode(),
            used: false,
            pending_release: false,
            revert_on_end: false,
        });
    }

    /// Releases a held tool key; if held >= 200ms or used during the hold,
    /// reverts to the tool (and brush preset) that was active before. If a
    /// drag/stroke is under way, defers reverting until the gesture finishes.
    pub fn release_tool_hold(&mut self, key: egui::Key, now: Instant) {
        let Some(held) = self.held_tool.as_ref() else {
            return;
        };
        if held.key != key {
            return;
        }
        let should_revert =
            held.used || now.duration_since(held.pressed_at) >= Duration::from_millis(200);
        if self.dragging() {
            let held = self.held_tool.as_mut().expect("checked");
            held.pending_release = true;
            held.revert_on_end = true;
            return;
        }
        let held = self.held_tool.take().expect("checked");
        if should_revert {
            self.revert_held_tool(held);
        }
    }

    /// Drops a held tool for `key` without reverting (for releases received
    /// while a modal dialog, popup, or text field has focus).
    pub fn drop_tool_hold(&mut self, key: egui::Key) {
        if self.held_tool.as_ref().is_some_and(|h| h.key == key) {
            self.held_tool = None;
        }
    }

    fn revert_held_tool(&mut self, held: HeldTool) {
        if self.choose_tool(held.previous_tool)
            && let Some(preset) = held.previous_pen
            && self.tab.session.pixel_mode() == held.pixel_mode
        {
            // A temporary switch must not reset fill antialiasing or change
            // the preset history as a fresh selection would.
            self.brushes_mut().choose(Tool::Pen, preset);
        }
    }

    fn finish_pending_tool_hold(&mut self) {
        if self.dragging() {
            return;
        }
        if self.held_tool.as_ref().is_some_and(|h| h.pending_release)
            && let Some(held) = self.held_tool.take()
            && held.revert_on_end
        {
            self.revert_held_tool(held);
        }
    }

    pub fn clear_tool_hold(&mut self) {
        self.held_tool = None;
    }

    pub fn view_held(&mut self, down: impl FnOnce(egui::Key) -> bool) -> Option<Gesture> {
        if !self.view_key().is_some_and(down) {
            self.view_key = None;
        }
        self.view_key.map(|(_, gesture)| gesture)
    }

    /// Ctrl (Cmd on macOS) picks a layer or flips move-tool auto-select.
    pub fn set_command(&mut self, command: bool) {
        self.command_modifier = command;
    }

    /// Whether a stroke pressed now starts with a straight line from where
    /// the last one lifted: with Shift, as in Photoshop.
    fn joins(&self) -> bool {
        self.modifiers.0
    }

    fn picks_layer_with_modifiers(&self) -> bool {
        self.command_modifier && self.modifiers == (true, false)
    }

    /// The legacy set replaces when both modifiers are down.
    fn combine(&self) -> Combine {
        match self.modifiers {
            (true, true) if self.clip_studio => Combine::Intersect,
            (true, false) => Combine::Add,
            (false, true) => Combine::Subtract,
            _ => Combine::Replace,
        }
    }

    pub fn set_reference(&mut self, reads: Reads) {
        if reads == Reads::Current && self.tools.fill.reads != Reads::Current {
            self.last_reference = self.tools.fill.reads;
        }
        self.tools.fill.reads = reads;
    }

    fn alternate_reference(&self) -> Reads {
        if self.tools.fill.reads == Reads::Current {
            self.last_reference
        } else {
            Reads::Current
        }
    }

    pub fn toggle_reference(&mut self) {
        self.set_reference(self.alternate_reference());
    }

    /// A click with the wand or the bucket at `point`. It ends after the
    /// clicks before it, on what it reads then: put together from the split
    /// when it can be, else drawn by the worker, so the render thread does
    /// not wait.
    fn click_area(&mut self, point: [f64; 2]) {
        self.click_area_with(
            point,
            self.clip_studio && self.tools.tool == Tool::Fill && self.modifiers.0,
        );
    }

    fn click_area_with(&mut self, point: [f64; 2], toggle_reference: bool) {
        let started = Instant::now();
        self.notice = None;
        self.pause_playback();
        // The area is read from the document as the fill will see it; apply
        // any pending transform/text through `Canvas` so `split` stays in sync.
        if (self.tab.session.pending().is_some() || self.tab.session.placed_text().is_some())
            && !self.apply_pending()
        {
            return;
        }
        let mut tools = self.tools.clone();
        if toggle_reference {
            tools.fill.reads = self.alternate_reference();
        }
        self.tab.area_clicks.push_back(AreaClick {
            number: 0,
            asked: None,
            read: None,
            drawn: None,
            point,
            tools,
            combine: if toggle_reference {
                Combine::Replace
            } else {
                self.combine()
            },
            started,
        });
        self.end_area_clicks();
    }

    /// Selects what the paint layer `layer` shows on this frame, combined
    /// with the selection as `combine` says. It waits its turn and for what
    /// it reads as a wand click does.
    pub fn select_drawn(&mut self, layer: LayerId, combine: Combine) {
        self.notice = None;
        let document = self.tab.session.document();
        if !matches!(
            document.layer(layer).map(|layer| &layer.kind),
            Some(LayerKind::Paint(_))
        ) {
            self.notice = Some(tr("layer-select-drawn-group").to_owned());
            return;
        }
        self.pause_playback();
        if (self.tab.session.pending().is_some() || self.tab.session.placed_text().is_some())
            && !self.apply_pending()
        {
            return;
        }
        self.tab.area_clicks.push_back(AreaClick {
            number: 0,
            asked: None,
            read: None,
            drawn: Some(layer),
            point: [0.0; 2],
            tools: self.tools.clone(),
            combine,
            started: Instant::now(),
        });
        self.end_area_clicks();
    }

    /// Ends the clicks waiting, oldest first, each on the document as it is
    /// when its turn comes. Not while a stroke or a drag is under way, which
    /// a fill would cut off: they end once it is over.
    fn end_area_clicks(&mut self) {
        while matches!(self.interaction, Interaction::Idle) {
            let key = self.key();
            let Some(click) = self.tab.area_clicks.front_mut() else {
                return;
            };
            let read = if click.asked == Some(key) {
                match click.read {
                    Some(read) => read,
                    None => return,
                }
            } else {
                self.tab.clicks += 1;
                click.number = self.tab.clicks;
                click.asked = Some(key);
                click.read = None;
                let reference = match (click.drawn, click.tools.fill.reads) {
                    (Some(layer), _) => Reference::Layer(layer),
                    (None, Reads::Current) => Reference::Layer(self.tab.session.current_layer()),
                    (None, Reads::Marked) => Reference::Marked,
                    (None, Reads::Visible) => Reference::Visible,
                };
                match self.read_reference(self.tab.clicks, reference) {
                    Some(read) => read,
                    None => return,
                }
            };
            let click = self.tab.area_clicks.pop_front().expect("a click waits");
            self.fill_area(click, read);
        }
    }

    /// Ends `click` with the wand or the bucket, on what is in
    /// `self.tab.reference` when `read`.
    fn fill_area(&mut self, click: AreaClick, read: bool) {
        let reference = self
            .tab
            .reference
            .as_ref()
            .filter(|_| read)
            .map(|pixels| pixels.data_as_u8_slice().as_chunks::<4>().0);
        let before = self.key();
        if let Some(layer) = click.drawn {
            // With nothing to read, the layer was removed or made a group
            // while this waited: what was clicked is no longer there.
            if read
                && let Err(error) = self
                    .tab
                    .session
                    .select_drawn(layer, click.combine, reference)
            {
                self.fill_notice(&error);
            }
        } else if click.tools.tool == Tool::Wand {
            if let Err(error) =
                self.tab
                    .session
                    .wand(&click.tools, click.point, click.combine, reference)
            {
                self.fill_notice(&error);
            }
        } else {
            let filled = self
                .tab
                .session
                .bucket(&click.tools, click.point, reference);
            self.record_colors();
            self.after_fill(before, filled.map(committed));
        }
        tracing::debug!(
            ms = click.started.elapsed().as_secs_f64() * 1000.0,
            "area click shown"
        );
    }

    pub fn fill_selection(&mut self) {
        self.paint_selection(None);
    }

    pub fn paint_selection(&mut self, border: Option<ugu_core::selection::Border>) {
        self.notice = None;
        if !self.apply_pending() {
            return;
        }
        self.edit(|_| ());
        let before = self.key();
        let filled = match border {
            Some(border) => self.tab.session.outline_selection(&self.tools, border),
            None => self.tab.session.fill_selection(&self.tools),
        };
        self.record_colors();
        self.after_fill(before, filled.map(committed));
    }

    fn reference_from_split(&mut self, plan: &RenderPlan) -> bool {
        let Some((_, split)) = self
            .tab
            .split
            .as_ref()
            .filter(|(key, split)| *key == self.key() && split.layers.is_some())
        else {
            return false;
        };
        let [w, h] = self.tab.session.document().canvas.map(|edge| edge as u16);
        let pixels = self.tab.reference.get_or_insert_with(|| Pixmap::new(w, h));
        if [pixels.width(), pixels.height()] != [w, h] {
            pixels.resize(w, h);
        }
        split.reference(plan, pixels, usize::from(crate::cache::worker_threads()))
    }

    /// Draws `reference`'s pixels as the wand and the bucket read them into
    /// `self.tab.reference` when the split shows this frame and holds the
    /// layers; `false` when there is nothing to read, `None` when the worker
    /// draws them instead, for click `number`.
    fn read_reference(&mut self, number: u64, reference: Reference) -> Option<bool> {
        let document = self.tab.session.document();
        let frame = self.tab.session.frame();
        let plan = RenderPlan::reference(document, reference, frame).without_wobble();
        if plan.layers.is_empty() {
            return Some(false);
        }
        if self.reference_from_split(&plan) {
            return Some(true);
        }
        let snapshot = self.snapshot();
        self.tab
            .cache
            .request_reference(self.tab.generation, number, snapshot, plan, frame);
        None
    }

    /// Shows a fill just committed (`Ok(true)`), added to the split's layer
    /// when the split was of the state before; reports why there was none.
    fn after_fill(&mut self, before: Key, result: Result<bool, FillError>) {
        match result {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => return self.fill_notice(&error),
        }
        if self.tab.session.editing_mask() {
            // Mask fills modify a different source from the layer's last paint fill.
            return;
        }
        let after = self.key();
        let document = self.tab.session.document();
        let added = match self.tab.split.as_mut() {
            Some((key, split)) if *key == before && after.layer == before.layer => last_fill(
                document,
                after.layer,
            )
            .and_then(|(coverage, clip, antialias, color, behind, pattern)| {
                let changed = split.stamp_fill(coverage, clip, antialias, color, behind, pattern);
                *key = after;
                changed
            }),
            _ => None,
        };
        self.recomposite(added);
    }

    /// Why the current layer cannot be drawn on when it is no paint layer,
    /// in 2.2.13's words.
    fn no_paint_layer(&self) -> &'static str {
        let document = self.tab.session.document();
        match document
            .layer(self.tab.session.current_layer())
            .map(|layer| &layer.kind)
        {
            _ if document.layers.is_empty() => tr("draw-no-layer"),
            Some(LayerKind::Filter(_)) => tr("draw-on-filter"),
            _ => tr("draw-on-group"),
        }
    }

    /// Why the current layer cannot be drawn on when it is not shown: it,
    /// or a group holding it, is hidden.
    fn hidden_layer(&self) -> &'static str {
        let layer = self.tab.session.current_layer();
        if self
            .tab
            .session
            .document()
            .layer(layer)
            .is_some_and(|layer| layer.visible)
        {
            tr("draw-group-hidden")
        } else {
            tr("draw-layer-hidden")
        }
    }

    /// Why the current layer cannot be edited when it, or a group holding
    /// it, is locked.
    fn locked_layer(&self) -> &'static str {
        let session = &self.tab.session;
        let current = session.current_layer();
        // A folder is drawn on through the cel it shows.
        let cel = (session.folder() == Some(current))
            .then(|| session.exposed(current))
            .flatten();
        if [Some(current), cel].into_iter().flatten().any(|layer| {
            session
                .document()
                .layer(layer)
                .is_some_and(|layer| layer.locked)
        }) {
            tr("draw-layer-locked")
        } else if !session.document().locked(cel.unwrap_or(current))
            && session.document().alpha_locked(cel.unwrap_or(current))
        {
            tr("draw-alpha-locked")
        } else {
            tr("draw-group-locked")
        }
    }

    fn fill_notice(&mut self, error: &FillError) {
        let reads = self.tools.fill.reads;
        self.notice = Some(match error {
            FillError::MaskTarget => tr("mask-unsupported").to_owned(),
            FillError::DisabledMask => tr("mask-disabled").to_owned(),
            FillError::NoLayer => self.no_paint_layer().to_owned(),
            FillError::HiddenLayer => self.hidden_layer().to_owned(),
            FillError::LockedLayer => self.locked_layer().to_owned(),
            FillError::NoReference if reads == Reads::Marked => tr("fill-no-reference").to_owned(),
            FillError::NoReference => self.no_paint_layer().to_owned(),
            FillError::NothingThere if self.tools.tool == Tool::Wand => {
                tr("wand-nothing").to_owned()
            }
            FillError::NothingThere => tr("fill-nothing").to_owned(),
            FillError::OutsideSelection => tr("fill-outside").to_owned(),
            FillError::NoSelection => tr("fill-no-selection").to_owned(),
            FillError::Pending => tr("restyle-pending").to_owned(),
            FillError::Edit(error) if self.tools.tool == Tool::Gradient => {
                failed_because(tr("gradient-failed"), error)
            }
            FillError::Edit(error) => failed_because(tr("fill-failed"), error),
        });
    }

    fn begin_stroke(&mut self, kind: PointerKind, sample: &PointerSample) {
        self.notice = None;
        self.pause_playback();
        let point = self.input_point(sample);
        // The eraser end of a pen erases whatever tool is chosen. A pending
        // transform or placed text is applied first, as changing tools does.
        let eraser;
        let tools =
            if kind == PointerKind::Pen && sample.inverted && self.tools.tool != Tool::Eraser {
                eraser = Tools {
                    tool: Tool::Eraser,
                    ..self.tools.clone()
                };
                &eraser
            } else {
                &self.tools
            };
        let begun = if self.joins() {
            self.tab.session.begin_joined_stroke(tools, point)
        } else {
            self.tab.session.begin_stroke(tools, point)
        };
        self.start_drawing(begun, false);
    }

    /// Starts the shape the shape tool drags out.
    fn begin_shape(&mut self, sample: &PointerSample) {
        self.notice = None;
        self.pause_playback();
        let point = self.to_document(sample.position);
        let begun = self.tab.session.begin_shape(&self.tools, point);
        self.start_drawing(begun, true);
    }

    /// The modifier keys' say in how a shape is dragged.
    fn shape_drag(&self) -> Drag {
        Drag {
            constrain: self.modifiers.0,
            centred: self.modifiers.1,
        }
    }

    /// Shows the stroke the session has `begun`, or says why there is none.
    fn start_drawing(&mut self, begun: Result<(), StrokeRefused>, shape: bool) {
        match begun {
            Ok(()) => {}
            Err(StrokeRefused::Pending) => {
                self.notice = Some(tr("restyle-pending").to_owned());
                return;
            }
            Err(StrokeRefused::HiddenLayer) => {
                self.notice = Some(self.hidden_layer().to_owned());
                return;
            }
            Err(StrokeRefused::LockedLayer) => {
                self.notice = Some(self.locked_layer().to_owned());
                return;
            }
            Err(StrokeRefused::DisabledMask) => {
                self.notice = Some(tr("mask-disabled").to_owned());
                return;
            }
            Err(StrokeRefused::MaskTarget) => {
                self.notice = Some(tr("mask-unsupported").to_owned());
                return;
            }
            Err(StrokeRefused::NoLayer) => {
                self.notice = Some(self.no_paint_layer().to_owned());
                return;
            }
            Err(StrokeRefused::OutsideSelection) => {
                self.notice = Some(tr("draw-outside-selection").to_owned());
                return;
            }
            Err(StrokeRefused::PixelMode) => {
                self.notice = Some(tr("blend-pixel-mode").to_owned());
                return;
            }
            Err(StrokeRefused::OutOfReach) => {
                self.notice = Some(tr("draw-out-of-reach").to_owned());
                return;
            }
        }
        if let Some((mode, strength, stretch)) = self.tab.session.live().and_then(|l| l.blend) {
            let key = self.key();
            let document = self.tab.session.document();
            let frames = document.frames;
            let frame = ugu_core::motion::frame_in_cycle(self.tab.session.frame(), frames);
            let live = self.tab.session.live().expect("a stroke has begun");
            let clip = live.clip.as_ref().map(|selection| selection.mask().clone());
            let mut tracker = live.copies.is_empty().then(|| {
                Box::new(ugu_render::blend_stroke::BlendTracker::new(
                    &live.template,
                    frames,
                    frame,
                    mode,
                    strength,
                    stretch,
                    clip,
                ))
            });
            let mut blending = self
                .tab
                .split
                .as_ref()
                .filter(|(k, _)| *k == key)
                .and_then(|(_, split)| split.begin_blend());
            let mut rect = None;
            if let (Some(b), Some((_, split))) = (blending.as_mut(), self.tab.split.as_mut()) {
                let live = self.tab.session.live().expect("a stroke has begun");
                for c in preview_blend(split, b, &mut tracker, live) {
                    rect = union(rect, Some(c));
                }
            }
            self.interaction = Interaction::Blending {
                tracker,
                blending,
                rect,
                moved: false,
            };
            self.recomposite(rect);
            return;
        }
        let spare = self.spare_coverage.pop();
        let mut stroke = self.live_stroke(spare).drawn_whole(shape);
        let live = self.tab.session.live().expect("a stroke has begun");
        let mut rect = stroke.update(&live.points);
        let mut copies = Vec::with_capacity(live.copies.len());
        for (index, copy) in live.copies.iter().enumerate() {
            let spare = self.spare_coverage.pop();
            let mut shown = self.copy_stroke(index, spare);
            rect = union(rect, shown.update(&copy.points));
            copies.push(shown);
        }
        let on_mask = live.on_mask;
        self.interaction = Interaction::Drawing {
            live: Box::new(stroke),
            copies,
            rect,
            shape,
            moved: false,
            on_mask,
        };
        self.recomposite(rect);
    }

    /// The display of the session's stroke, with none of its points drawn.
    fn live_stroke(&self, spare: Option<Spare>) -> LiveStroke {
        let live = self.tab.session.live().expect("a stroke has begun");
        self.shown_stroke(&live.template, spare)
    }

    /// The display of the session stroke's copy `index`, with none of its
    /// points drawn.
    fn copy_stroke(&self, index: usize, spare: Option<Spare>) -> LiveStroke {
        let live = self.tab.session.live().expect("a stroke has begun");
        self.shown_stroke(&live.copies[index].template, spare)
    }

    /// The display of a stroke like `template` on the session stroke's
    /// layer, cut to its selection.
    fn shown_stroke(&self, template: &ugu_core::store::Stroke, spare: Option<Spare>) -> LiveStroke {
        let live = self.tab.session.live().expect("a stroke has begun");
        let document = self.tab.session.document();
        let pen = Pen::new(
            template,
            ugu_core::ops::Wobble::classic(0.0),
            document.frames,
        );
        let size = document.canvas.map(|edge| edge as u16);
        LiveStroke::new(
            size,
            pen,
            0,
            template.color.0,
            live.erase,
            ugu_render::dab::stored_tip(&template.brush, &document.store.assets)
                .or(live.tip.as_ref().map(|(_, asset)| asset)),
            spare,
        )
        .with_clip(live.clip.as_ref().map(|selection| selection.mask().clone()))
        .with_pattern(template.pattern)
    }

    /// Drags the shape to `sample`; the next frame shows it.
    fn drag_shape(&mut self, sample: &PointerSample) {
        let point = self.to_document(sample.position);
        let drag = self.shape_drag();
        if self.tab.session.drag_shape(point, drag)
            && let Interaction::Drawing { moved, .. } = &mut self.interaction
        {
            *moved = true;
        }
    }

    /// Shows the dragged shape anew where it was and is.
    fn show_shape(&mut self) {
        let Interaction::Drawing {
            shape: true,
            moved: true,
            ..
        } = self.interaction
        else {
            return;
        };
        let Interaction::Drawing {
            live: old,
            rect: was,
            ..
        } = std::mem::replace(&mut self.interaction, Interaction::Idle)
        else {
            unreachable!("dragging a shape");
        };
        let mut stroke = self.live_stroke(Some(old.into_spare())).drawn_whole(true);
        let filled = self
            .tab
            .session
            .shape_fill()
            .and_then(|fill| stroke.fill(fill.area.mask(), fill.antialias, fill.color.0));
        let live = self.tab.session.live().expect("dragging");
        let split = self.tab.split.as_ref().map(|(_, split)| split);
        let document = self.tab.session.document();
        let outlined = if !live.outlined {
            None
        } else if let Some((rect, piece)) = committed_line(split, &mut self.stamp, document, live) {
            stroke.line(&live.points, rect, piece)
        } else {
            stroke.update(&live.points)
        };
        let rect = union(filled, outlined);
        self.interaction = Interaction::Drawing {
            live: Box::new(stroke),
            copies: Vec::new(),
            rect,
            shape: true,
            moved: false,
            on_mask: live.on_mask,
        };
        self.recomposite(union(was, rect));
    }

    /// Adds `sample` to the stroke; the next frame shows it.
    fn extend_stroke(&mut self, sample: &PointerSample) {
        let point = self.input_point(sample);
        if self.tab.session.extend_stroke(point) {
            match &mut self.interaction {
                Interaction::Drawing { moved, .. } | Interaction::Blending { moved, .. } => {
                    *moved = true;
                }
                _ => {}
            }
        }
    }

    /// Draws the points the stroke took since the last frame, all at once:
    /// a sample redraws the stroke's end as wide as the brush, and Windows
    /// hands over every sample of a 1000 Hz mouse (evidence.md section 121).
    fn show_stroke(&mut self) {
        let key = self.key();
        if let Interaction::Blending {
            tracker,
            blending,
            rect,
            moved: moved @ true,
        } = &mut self.interaction
        {
            *moved = false;
            let mut changed = Vec::new();
            if let Some((split_key, split)) = self.tab.split.as_mut()
                && *split_key == key
            {
                if blending.is_none() {
                    *blending = split.begin_blend();
                }
                if let (Some(b), Some(session)) = (blending.as_mut(), self.tab.session.live()) {
                    changed = preview_blend(split, b, tracker, session);
                }
            }
            for &c in &changed {
                *rect = union(*rect, Some(c));
            }
            for c in changed {
                self.recomposite(Some(c));
            }
            return;
        }
        let Interaction::Drawing {
            live,
            copies,
            rect,
            shape: false,
            moved: moved @ true,
            ..
        } = &mut self.interaction
        else {
            return;
        };
        *moved = false;
        let session = self.tab.session.live().expect("drawing");
        // The ruler's strokes change pixels far apart: each is put together
        // on its own, not the box around them all.
        let changed: Vec<_> = std::iter::once(live.update(&session.points))
            .chain(
                copies
                    .iter_mut()
                    .zip(&session.copies)
                    .map(|(shown, copy)| shown.update(&copy.points)),
            )
            .flatten()
            .collect();
        for &changed in &changed {
            *rect = union(*rect, Some(changed));
        }
        for changed in changed {
            self.recomposite(Some(changed));
        }
    }

    /// Shows how the stroke the session has ended, from state `before`,
    /// came out.
    /// Shows what a stroke or a shape committed: the operations after the
    /// layer's first `had`, a filled shape's fill under its stroke.
    fn end_blending(
        &mut self,
        before: Key,
        had: Option<usize>,
        outcome: Result<Outcome, ugu_core::edit::EditError>,
        rect: Option<PixelRect>,
    ) {
        let started = Instant::now();
        self.record_colors();
        self.finish_committed_ops(before, had, outcome, rect, started);
    }

    fn end_drawing(
        &mut self,
        before: Key,
        had: Option<usize>,
        outcome: Result<Outcome, ugu_core::edit::EditError>,
        live: Box<LiveStroke>,
        copies: Vec<LiveStroke>,
        rect: Option<PixelRect>,
    ) {
        let started = Instant::now();
        self.record_colors();
        self.spare_coverage.push(live.into_spare());
        self.spare_coverage
            .extend(copies.into_iter().map(LiveStroke::into_spare));
        self.finish_committed_ops(before, had, outcome, rect, started);
    }

    fn finish_committed_ops(
        &mut self,
        before: Key,
        had: Option<usize>,
        outcome: Result<Outcome, ugu_core::edit::EditError>,
        rect: Option<PixelRect>,
        started: Instant,
    ) {
        match outcome {
            Ok(Outcome::Committed(_)) => {}
            Ok(Outcome::NoChange) => return self.recomposite(rect),
            Err(error) => {
                self.notice = Some(if is_point_limit(&error) {
                    tracing::warn!(%error, "the stroke could not be committed");
                    tr("stroke-point-limit").to_owned()
                } else {
                    failed_because(tr("stroke-failed"), &error)
                });
                return self.recomposite(rect);
            }
        }
        let Some(had) = had else {
            // Mask strokes update `layer.mask.ops`, not paint ops; leave split
            // key at `before` so `sync()` renders the updated mask cleanly.
            self.recomposite(rect);
            return;
        };
        let after = self.key();
        let document = self.tab.session.document();
        let added = match self.tab.split.as_mut() {
            Some((key, split)) if *key == before && after.layer == before.layer => {
                let wobble = ugu_core::ops::Wobble::classic(0.0);
                // The symmetry ruler's strokes are drawn side by side.
                let threads = usize::from(crate::cache::worker_threads().min(8));
                let mut changed = None;
                let mut strokes = Vec::new();
                let ops = layer_ops(document, after.layer)
                    .get(had..)
                    .unwrap_or_default();
                for (index, op) in ops.iter().enumerate() {
                    if let Some(stroke) = op_stroke(document, op) {
                        strokes.push(stroke);
                    } else if let Some((coverage, clip, antialias, color, behind, pattern)) =
                        op_fill(document, op)
                    {
                        changed = union(
                            changed,
                            split.stamp_fill(coverage, clip, antialias, color, behind, pattern),
                        );
                    } else if let Some((stroke, clip, mode, strength, stretch)) =
                        op_blend(document, op)
                    {
                        changed = union(
                            changed,
                            split.stamp_blend(stroke, clip, mode, strength, stretch),
                        );
                    }
                    let next_is_stroke = ops
                        .get(index + 1)
                        .is_some_and(|next| op_stroke(document, next).is_some());
                    if !strokes.is_empty() && !next_is_stroke {
                        changed = union(
                            changed,
                            split.stamp_strokes(
                                &mut self.stamp,
                                &mut self.helpers,
                                &strokes,
                                wobble,
                                document.frames,
                                threads,
                                &document.store.assets,
                            ),
                        );
                        strokes.clear();
                    }
                }
                *key = after;
                changed
            }
            _ => None,
        };
        self.recomposite(union(rect, added));
        tracing::debug!(
            ms = started.elapsed().as_secs_f64() * 1000.0,
            "pen-up shown"
        );
    }

    /// Multiplies the zoom by `factor`, keeping `position` in place.
    fn zoom(&mut self, position: [f64; 2], factor: f64) {
        let anchor = self.to_document(position);
        let scale = (self.tab.scale * factor).clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
        self.tab.scale = scale;
        // Keep the document point under the pointer where it is.
        self.tab.offset = [0.0, 0.0];
        let at = self.to_client(anchor);
        self.tab.offset = std::array::from_fn(|axis| (position[axis] - at[axis]).round());
    }

    /// Takes the rest of `ui` and returns the canvas area in client physical
    /// pixels, snapped to whole pixels so that canvas pixels map 1:1.
    pub fn layout(&mut self, ui: &mut egui::Ui) -> [i32; 4] {
        let rect = ui.max_rect();
        let pixels_per_point = ui.ctx().pixels_per_point();
        self.pixels_per_point = pixels_per_point;
        let edge = |value: f32| (value * pixels_per_point).round() as i32;
        let area = [
            edge(rect.left()),
            edge(rect.top()),
            edge(rect.right()),
            edge(rect.bottom()),
        ];
        self.set_area(area);
        area
    }

    /// A placed view keeps the document point at the area's centre there
    /// when the area grows or shrinks, as a resized or maximized window does.
    fn set_area(&mut self, area: [i32; 4]) {
        if let Some(old) = self.area.replace(area)
            && self.tab.placed
        {
            for axis in 0..2 {
                let grown = (area[axis + 2] - area[axis]) - (old[axis + 2] - old[axis]);
                self.tab.offset[axis] += f64::from(grown / 2);
            }
        }
        if !self.tab.placed {
            self.place(area);
        }
        self.place_sizing(area);
    }

    /// 100% if the document fits, otherwise small enough to fit, centred.
    /// A turned view fits the turned document's bounds, as in 2.2.13.
    fn place(&mut self, area: [i32; 4]) {
        let document = self.tab.session.document();
        let pixel_art = document.pixel;
        let size = document.canvas.map(f64::from);
        let room = [f64::from(area[2] - area[0]), f64::from(area[3] - area[1])];
        if room[0] <= 0.0 || room[1] <= 0.0 {
            return;
        }
        let [cos, sin] = self.turn().map(f64::abs);
        let bounds = [size[0] * cos + size[1] * sin, size[0] * sin + size[1] * cos];
        let fits = (room[0] / bounds[0]).min(room[1] / bounds[1]);
        self.tab.scale = if fits >= 2.0 && (pixel_art || size[0].max(size[1]) <= SMALL_EDGE) {
            fits.floor().min(*ZOOM_RANGE.end())
        } else {
            fits.min(1.0)
        };
        self.tab.offset = [0.0, 0.0];
        let middle = self.to_client(self.middle());
        let origin = [f64::from(area[0]), f64::from(area[1])];
        self.tab.offset =
            std::array::from_fn(|axis| (origin[axis] + room[axis] / 2.0 - middle[axis]).round());
        self.tab.placed = true;
    }

    /// Marks the whole display for upload, as a new GPU device needs.
    pub fn upload_all(&mut self) {
        let shown = self.display();
        let [width, height] = [shown.width(), shown.height()];
        self.upload = Some([0, 0, u32::from(width), u32::from(height)]);
    }

    /// The display pixels changed since the last call; all of them when
    /// other pixels are shown than at the last call.
    pub fn take_upload(&mut self) -> Option<PixelRect> {
        self.show_shape();
        self.show_gradient();
        self.show_stroke();
        self.show_outline_changes();
        let (pixels, shrink, origin) = self.shown();
        let size = [pixels.width(), pixels.height()];
        let now = Some((size, shrink, origin));
        let rect = self.upload.take();
        if self.uploaded != now {
            self.uploaded = now;
            return Some([0, 0, u32::from(size[0]), u32::from(size[1])]);
        }
        rect
    }

    /// What the canvas shows: the playback frame, the frame playback
    /// stopped on, or the edited image.
    pub fn display(&self) -> &Pixmap {
        self.shown().0
    }

    /// The pixels shown, how much smaller than the canvas they are, and
    /// where on the canvas they start.
    fn shown(&self) -> (&Pixmap, u32, [u32; 2]) {
        if let Some((pixels, shrink)) = &self.tab.playback.as_ref().map(|playback| &playback.shown)
        {
            return (pixels, *shrink, [0, 0]);
        }
        if let Some(glance) = self
            .tab
            .preview
            .as_ref()
            .and_then(transform::Preview::glance)
        {
            return (glance.pixels(), glance.shrink(), glance.origin());
        }
        match &self.tab.held {
            Some((pixels, shrink)) => (pixels, *shrink, [0, 0]),
            None => (&self.tab.display, 1, [0, 0]),
        }
    }

    /// How much smaller than the canvas the pixels shown are, and where on
    /// the canvas they start.
    pub fn shown_part(&self) -> (u32, [u32; 2]) {
        let (_, shrink, origin) = self.shown();
        (shrink, origin)
    }

    /// Where the pixels shown are drawn: pixels drawn smaller spread over
    /// more screen pixels, and a part of the canvas starts where it is.
    pub fn shown_placement(&self) -> Placement {
        let (_, shrink, origin) = self.shown();
        let document = self.placement();
        let [a, b, _, d, e, _] = document.affine().map(|value| value as f32);
        let [x, y] = origin.map(|value| value as f32);
        Placement {
            offset: [
                document.offset[0] + (x * a + y * b),
                document.offset[1] + (x * d + y * e),
            ],
            scale: document.scale * shrink as f32,
            ..document
        }
    }
}

/// How many playback frames of `document` drawn at 1/`shrink` fit in the
/// budget for memory as it is now beside the layers' own surfaces, which the
/// renderer keeps; at least 2. Also the surfaces' budget.
fn frames_ahead(document: &Document, shrink: u32) -> (u32, usize) {
    let plan = RenderPlan::new(document, Purpose::Display, 0);
    let estimate = surface_estimate(document, &plan, shrink, TILE_EDGE);
    let budget = Budget::now(estimate as u64);
    let surfaces = estimate.min(budget.surfaces);
    let [width, height] = scaled_size(document.canvas, shrink);
    let frame = width as usize * height as usize * 4;
    let fit = (budget.render - surfaces) / frame.max(1);
    (
        fit.clamp(2, document.frames as usize) as u32,
        budget.surfaces,
    )
}

/// How playback frames are drawn at `scale` (screen pixels per document
/// pixel): as small as `preview_shrink` allows, with stroke samples as far
/// apart on screen as when editing at 100%. The spacing is kept in 16ths so
/// that small zoom changes during playback reuse the frames drawn.
fn preview(scale: f64) -> Preview {
    let detail = (f64::from(FULL_DETAIL) / scale).floor();
    Preview {
        shrink: preview_shrink(scale),
        detail: detail.clamp(f64::from(FULL_DETAIL), f64::from(FULL_DETAIL * 64)) as u32,
    }
}

/// How much smaller playback frames can be drawn at `scale` (screen pixels
/// per document pixel) and still have a pixel for every screen pixel: the
/// largest such power of two up to 8.
fn preview_shrink(scale: f64) -> u32 {
    let mut shrink = 1;
    while shrink < 8 && scale * f64::from(shrink * 2) <= 1.0 {
        shrink *= 2;
    }
    shrink
}

/// The coverage the line of shape `live` will have once committed on
/// `split`, which knows where a full render draws its layer from: in the
/// alpha of the pixmap, with where it lies. `None` for a stroke that is not
/// a plain line, or without a split of its layer.
fn committed_line<'a>(
    split: Option<&Split>,
    stamp: &'a mut Stamp,
    document: &Document,
    live: &ugu_session::LiveStroke,
) -> Option<(PixelRect, &'a Pixmap)> {
    let split = split.filter(|split| split.layer == live.layer)?;
    if live.template.brush.engine != ugu_core::store::BrushEngine::Line {
        return None;
    }
    let stroke = ugu_core::store::Stroke {
        points: live.points.clone().into(),
        ..live.template.clone()
    };
    split.line_shown(
        stamp,
        &stroke,
        ugu_core::ops::Wobble::classic(0.0),
        document.frames,
    )
}

/// The stroke the last operation of `layer` draws, and whether it erases.
/// A paint layer's operations; none for any other layer.
fn layer_ops(document: &Document, layer: ugu_core::document::LayerId) -> &[Op] {
    match document.layer(layer).map(|layer| &layer.kind) {
        Some(LayerKind::Paint(paint)) => &paint.ops,
        _ => &[],
    }
}

/// The blend stroke `op` smears with, and its parameters.
fn op_blend<'a>(
    document: &'a Document,
    op: &Op,
) -> Option<(
    &'a ugu_core::store::Stroke,
    Option<&'a ugu_core::store::Mask>,
    ugu_core::ops::BlendBrushMode,
    f32,
    f32,
)> {
    let Op::Blend {
        stroke,
        clip,
        mode,
        strength,
        stretch,
    } = op
    else {
        return None;
    };
    let clip = match clip {
        Some(mask) => Some(document.store.masks.get(mask)?),
        None => None,
    };
    let stroke = document.store.strokes.get(stroke)?;
    Some((stroke, clip, *mode, *strength, *stretch))
}

/// The stroke `op` draws or erases with, and its clip.
fn op_stroke<'a>(
    document: &'a Document,
    op: &Op,
) -> Option<(
    &'a ugu_core::store::Stroke,
    bool,
    Option<&'a ugu_core::store::Mask>,
)> {
    let (id, erase, clip) = match op {
        Op::Paint { stroke, clip } => (stroke, false, clip),
        Op::Erase { stroke, clip } => (stroke, true, clip),
        _ => return None,
    };
    let clip = match clip {
        Some(mask) => Some(document.store.masks.get(mask)?),
        None => None,
    };
    document
        .store
        .strokes
        .get(id)
        .map(|stroke| (stroke, erase, clip))
}

fn committed(outcome: Outcome) -> bool {
    matches!(outcome, Outcome::Committed(_))
}

/// A fill's coverage, clip, antialiasing, colour, whether it goes behind
/// and its pattern.
type FillParts<'a> = (
    &'a ugu_core::store::Mask,
    Option<&'a ugu_core::store::Mask>,
    bool,
    [u8; 4],
    bool,
    Option<ugu_core::pattern::Pattern>,
);

/// The fill on top of `layer`'s operations.
fn last_fill(document: &Document, layer: ugu_core::document::LayerId) -> Option<FillParts<'_>> {
    op_fill(document, layer_ops(document, layer).last()?)
}

/// What a fill `op` fills.
fn op_fill<'a>(document: &'a Document, op: &Op) -> Option<FillParts<'a>> {
    let Op::Fill {
        coverage,
        color,
        antialias,
        clip,
        behind,
        pattern,
        ..
    } = op
    else {
        return None;
    };
    let masks = &document.store.masks;
    let clip = match clip {
        Some(mask) => Some(masks.get(mask)?),
        None => None,
    };
    Some((
        masks.get(coverage)?,
        clip,
        *antialias,
        color.0,
        *behind,
        *pattern,
    ))
}

/// Calls `each` with every layer that has a thumbnail, inside groups too,
/// and what it shows: a paint layer's pixels, or what a group's children are
/// and how they are blended, clipped and shown. A filter has none: its row
/// draws its effect itself, and the renderer makes no thumbnail of it.
fn thumbnail_keys(
    layers: &[ugu_core::document::Layer],
    frames: u32,
    revisions: &ugu_core::history::LayerRevisions,
    each: &mut impl FnMut(LayerId, u64),
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut all = std::collections::hash_map::DefaultHasher::new();
    for layer in layers {
        let key = match &layer.kind {
            LayerKind::Paint(paint) => {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                revisions.of(layer.id).hash(&mut hasher);
                paint.layer_color.hash(&mut hasher);
                paint
                    .outline
                    .map(|outline| (outline.width.to_bits(), outline.color.0))
                    .hash(&mut hasher);
                hasher.finish()
            }
            LayerKind::Filter(_) => revisions.of(layer.id),
            LayerKind::Group(group) => {
                let mut hasher = std::collections::hash_map::DefaultHasher::new();
                revisions.of(layer.id).hash(&mut hasher);
                thumbnail_keys(&group.children, frames, revisions, each).hash(&mut hasher);
                group
                    .cels
                    .as_deref()
                    .map(|cels| ugu_core::keys::exposed(cels, 0).map(|id| id.0))
                    .hash(&mut hasher);
                hasher.finish()
            }
        };
        if !matches!(layer.kind, LayerKind::Filter(_)) {
            each(layer.id, key);
        }
        let (opacity, blend, clip) = (
            layer.opacity_at(0, frames),
            layer.blend(),
            layer.clip_to_below(),
        );
        (
            layer.id.0,
            key,
            layer.visible,
            layer.reference,
            opacity.to_bits(),
            std::mem::discriminant(&blend),
            clip,
        )
            .hash(&mut all);
    }
    all.finish()
}

/// Why an edit was refused, in the interface's words: a limit the user can
/// act on, or else where the details are.
pub(crate) fn edit_reason(error: &EditError) -> &'static str {
    let store = match error {
        EditError::Store(store) | EditError::Document(DocumentError::Store(store)) => Some(store),
        _ => None,
    };
    match (error, store) {
        (
            _,
            Some(
                StoreError::TooManyPoints(_)
                | StoreError::TooManyBytes(_)
                | StoreError::TooManyPixels(_),
            ),
        )
        | (EditError::Document(DocumentError::TooManyOperations(_)), _) => tr("edit-data-limit"),
        (EditError::Document(DocumentError::TooManyLayers(_)), _) => tr("edit-layer-limit"),
        (EditError::Document(DocumentError::TooDeep(_)), _) => tr("edit-too-deep"),
        (_, Some(StoreError::StrokePoint(_) | StoreError::MaskBounds(_))) => {
            tr("draw-out-of-reach")
        }
        (
            EditError::CannotMerge
            | EditError::Merge(MergeRefusal::Outline | MergeRefusal::Blend | MergeRefusal::Clipping),
            _,
        ) => tr("merge-properties"),
        (EditError::Merge(MergeRefusal::Position), _) => tr("merge-position"),
        (EditError::Merge(MergeRefusal::Protected), _) => tr("merge-protected"),
        (EditError::Merge(MergeRefusal::Backdrop), _) => tr("merge-backdrop"),
        (EditError::Merge(MergeRefusal::Mask), _) => tr("merge-mask"),
        (EditError::Merge(MergeRefusal::Animated), _) => tr("merge-animated"),
        (EditError::Merge(MergeRefusal::CanvasChange), _) => tr("merge-canvas-change"),
        (EditError::Merge(MergeRefusal::CanvasEpoch), _) => tr("merge-epoch"),
        (EditError::NestedClipping(_), _) => tr("ungroup-nested-clipping"),
        (EditError::FilterAlone(_), _) => tr("group-filter-alone"),
        (EditError::Locked(_), _) => tr("edit-locked"),
        _ => tr("edit-internal"),
    }
}

impl Canvas {
    /// Says in the status bar why an edit from a menu, panel or dialog was
    /// refused, until the next one goes through.
    pub fn report(&mut self, result: Result<Outcome, EditError>) {
        match result {
            Ok(Outcome::Committed(_)) => self.notice = None,
            Ok(Outcome::NoChange) => {}
            Err(error) => {
                tracing::warn!(%error, "edit refused");
                self.notice = Some(edit_reason(&error).to_owned());
            }
        }
    }
}

/// `failed`, then why; the error itself goes to the log.
pub(crate) fn failed_because(failed: &str, error: &EditError) -> String {
    tracing::warn!(%error, failed, "an edit was refused");
    format!("{failed} {}", edit_reason(error))
}

/// Whether `error` is the project's point limit, which 2.2.13 names.
pub(crate) fn is_point_limit(error: &EditError) -> bool {
    matches!(
        error,
        EditError::Store(StoreError::TooManyPoints(_))
            | EditError::Document(DocumentError::Store(StoreError::TooManyPoints(_)))
    )
}

/// Puts the shown image together within `rect` with what `interaction`
/// draws on the edited layer: strokes being drawn or a gradient dragged.
fn shown_while(interaction: &Interaction, split: &Split, rect: PixelRect, out: &mut Pixmap) {
    match interaction {
        Interaction::Gradient {
            destination,
            preview: Some(preview),
            ..
        } => {
            let target = match destination {
                gradient::Destination::Below { split, .. } => split.as_ref(),
                _ => split,
            };
            ugu_render::compose::composite_gradient(target, preview, rect, out)
        }
        _ => composite(split, &drawn(interaction), rect, out),
    }
}

/// The strokes being drawn, the hand-drawn one first, as they are committed.
fn drawn(interaction: &Interaction) -> Vec<&LiveStroke> {
    match interaction {
        Interaction::Drawing { live, copies, .. } => {
            std::iter::once(live.as_ref()).chain(copies).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether `a` and `b` name the same file, as written or once resolved.
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || std::fs::canonicalize(a)
            .ok()
            .zip(std::fs::canonicalize(b).ok())
            .is_some_and(|(a, b)| a == b)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each tab's width, in order.
    fn widths(canvas: &Canvas) -> Vec<u32> {
        (0..canvas.tab_count())
            .map(|index| canvas.tab_at(index).session.document().canvas[0])
            .collect()
    }

    #[test]
    fn a_locked_mask_edit_gives_a_reason() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let id = canvas.session().current_layer();
        canvas
            .edit(|s| s.update_layer(id, "Lock layer", |l| l.locked = true))
            .unwrap();
        canvas.create_layer_mask(false);
        assert_eq!(canvas.notice(), Some(tr("edit-locked")));
        assert!(
            canvas
                .session()
                .document()
                .layer(id)
                .unwrap()
                .mask
                .is_none()
        );
    }

    #[test]
    fn a_cut_from_a_locked_layer_copies_nothing() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        let tools = canvas.tools().clone();
        let at = |position, time| ugu_session::InputPoint {
            position,
            pressure: None,
            time,
        };
        canvas.edit(|session| {
            session.begin_stroke(&tools, at([10.0, 10.0], 0.0)).unwrap();
            session.end_stroke(at([50.0, 40.0], 50.0)).unwrap();
            session.select_all().unwrap();
            session
                .update_layer(layer, "Lock layer", |layer| layer.locked = true)
                .unwrap();
        });
        let revision = canvas.session().revision();
        assert!(canvas.cut().is_none());
        assert_eq!(canvas.notice(), Some(tr("draw-layer-locked")));
        assert_eq!(canvas.session().revision(), revision);
        canvas
            .edit(|session| session.update_layer(layer, "Lock layer", |layer| layer.locked = false))
            .unwrap();
        canvas.edit(|s| s.set_alpha_lock(true)).unwrap();
        let revision = canvas.session().revision();
        assert!(canvas.cut().is_none());
        assert_eq!(canvas.notice(), Some(tr("draw-alpha-locked")));
        assert_eq!(canvas.session().revision(), revision);
        canvas.edit(|s| s.set_alpha_lock(false)).unwrap();
        let revision = canvas.session().revision();
        assert!(canvas.cut().is_some());
        assert_ne!(canvas.session().revision(), revision);
    }

    #[test]
    fn mask_gradient_and_paint_preview_match_the_committed_mask() {
        for target in ["paint", "group", "filter"] {
            let (mut canvas, renders) = animated_canvas();
            canvas.tools_mut().color = ugu_core::ops::Rgba8([0, 0, 0, 255]);
            canvas.edit(Session::select_all).unwrap();
            canvas.fill_selection();
            canvas.edit(Session::deselect).unwrap();
            canvas.edit(|s| match target {
                "group" => {
                    s.add_group().unwrap();
                    s.select_layer(s.document().layers[0].id).unwrap();
                }
                "filter" => {
                    s.add_filter_layer(ugu_core::filter::Effect::BrightnessContrast(
                        ugu_core::filter::BrightnessContrast {
                            brightness: 70,
                            contrast: 0,
                        },
                    ))
                    .unwrap();
                }
                _ => {}
            });
            canvas.create_layer_mask(false);
            settle(&mut canvas, &renders);
            let at = |c: &Canvas, x| {
                let [x, y] = c.to_client([x, 45.0]);
                press(x, y)
            };
            let a = at(&canvas, 5.0);
            let b = at(&canvas, 115.0);
            for tool in [Tool::Gradient, Tool::Pen, Tool::Eraser] {
                canvas.set_tool(tool).unwrap();
                canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, a));
                canvas.apply(CanvasInput::Extend(b));
                canvas.take_upload();
                let preview = canvas.display().sample(60, 45);
                canvas.apply(CanvasInput::End(b));
                settle(&mut canvas, &renders);
                let rendered = full_render(&canvas);
                assert_eq!(preview, rendered.sample(60, 45), "{target} {tool:?}");
                assert!(
                    canvas.display().data_as_u8_slice() == rendered.data_as_u8_slice(),
                    "{target} {tool:?}"
                );
            }
        }
    }

    #[test]
    fn the_blurred_fringe_updates_when_paint_is_stamped() {
        let (mut canvas, renders) = animated_canvas();
        canvas.edit(|session| {
            session
                .add_filter_layer(ugu_core::filter::Effect::new_gaussian_blur())
                .unwrap();
            session.select_layer(LayerId(1)).unwrap();
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [28., 28.],
                Combine::Replace,
            );
            session
                .end_selection(&Tools::default(), [36., 36.])
                .unwrap();
        });
        settle(&mut canvas, &renders);
        canvas.tools_mut().color = ugu_core::ops::Rgba8([0, 0, 0, 255]);
        canvas.fill_selection();
        canvas.sync();
        let expected = full_render(&canvas);
        let differences = canvas
            .display()
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.data_as_u8_slice().as_chunks::<4>().0)
            .filter(|(a, b)| a != b)
            .count();
        assert_eq!(differences, 0);
    }

    #[test]
    fn alpha_lock_applies_to_live_stroke_before_the_next_split_arrives() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut doc = Document::new([120, 80]);
        doc.background = ugu_core::ops::Rgba8([0; 4]);
        let mut canvas = super::Canvas::new(doc, move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 80]);
        settle(&mut canvas, &renders);
        let at = |canvas: &super::Canvas, p| {
            let [x, y] = canvas.to_client(p);
            press(x, y)
        };
        let (a, b) = (at(&canvas, [15.0, 40.0]), at(&canvas, [35.0, 40.0]));
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, a));
        canvas.apply(CanvasInput::End(b));
        settle(&mut canvas, &renders);

        // Lock alpha and immediately paint on empty pixels without waiting for a new split.
        canvas.edit(|s| s.set_alpha_lock(true)).unwrap();
        canvas.tools_mut().color = ugu_core::ops::Rgba8([0, 200, 0, 255]);
        let (c, d) = (at(&canvas, [70.0, 40.0]), at(&canvas, [100.0, 40.0]));
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, c));
        canvas.apply(CanvasInput::Extend(d));
        canvas.take_upload();
        assert_eq!(canvas.display().sample(85, 40).a, 0);
        canvas.apply(CanvasInput::End(d));
    }

    #[test]
    fn an_edit_refused_from_a_panel_says_why_in_the_status_bar_until_one_goes_through() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        canvas
            .edit(|session| session.update_layer(layer, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        let result = canvas.edit(|session| session.remove_key(layer, 0));
        canvas.report(result);
        assert_eq!(canvas.notice(), Some(tr("edit-locked")));
        let result =
            canvas.edit(|session| session.set_background(ugu_core::ops::Rgba8([0, 0, 0, 255])));
        canvas.report(result);
        assert_eq!(canvas.notice(), None);
    }

    #[test]
    fn a_refusal_is_not_said_over_another_document() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        let refuse = |canvas: &mut Canvas| {
            canvas
                .edit(|session| {
                    session.update_layer(layer, "Lock layer", |layer| layer.locked = true)
                })
                .unwrap();
            let result = canvas.edit(|session| session.remove_key(layer, 0));
            canvas.report(result);
            assert_eq!(canvas.notice(), Some(tr("edit-locked")));
        };
        refuse(&mut canvas);
        canvas.open_tab(Document::new([32, 32]), true).unwrap();
        assert_eq!(canvas.notice(), None, "a new tab");
        assert!(canvas.show_tab(0));
        refuse(&mut canvas);
        assert!(canvas.show_tab(1));
        assert_eq!(canvas.notice(), None, "another tab");
        assert!(canvas.show_tab(0));
        refuse(&mut canvas);
        canvas.replace(Document::new([16, 16]), true);
        assert_eq!(canvas.notice(), None, "a document opened in its place");
    }

    #[test]
    fn drawing_on_a_filter_layer_is_refused_as_on_a_filter_layer() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas
            .edit(|session| session.add_filter_layer(ugu_core::filter::Effect::new_screentone()))
            .unwrap();
        canvas.start_drawing(Err(StrokeRefused::NoLayer), false);
        assert_eq!(canvas.notice(), Some(tr("draw-on-filter")));
    }

    #[test]
    fn a_point_past_the_layer_s_reach_is_named_as_such() {
        let past = EditError::Store(StoreError::StrokePoint(ugu_core::ops::StrokeId(0)));
        assert_eq!(edit_reason(&past), tr("draw-out-of-reach"));
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas.start_drawing(Err(StrokeRefused::OutOfReach), false);
        assert_eq!(canvas.notice(), Some(tr("draw-out-of-reach")));
    }

    #[test]
    fn a_locked_cel_drawn_on_through_its_folder_is_named_as_the_layer_locked() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let cel = canvas.session().current_layer();
        canvas
            .edit(ugu_session::Session::make_animation_folder)
            .unwrap();
        let folder = canvas.session().folder().unwrap();
        canvas
            .edit(|session| session.update_layer(cel, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        canvas.edit(|session| session.select_layer(folder)).unwrap();
        assert_eq!(canvas.session().current_layer(), folder);
        assert_eq!(canvas.locked_layer(), tr("draw-layer-locked"));
        // A layer in a locked group is refused for the group.
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        canvas.edit(ugu_session::Session::add_group).unwrap();
        let (Some(group), _) = canvas.session().document().position(layer).unwrap() else {
            panic!("the layer is put in the group");
        };
        canvas
            .edit(|session| session.update_layer(group, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        assert_eq!(canvas.locked_layer(), tr("draw-group-locked"));
    }

    #[test]
    fn tabs_keep_their_documents_and_changes_apart() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas.open_tab(Document::new([32, 16]), true).unwrap();
        assert_eq!((canvas.tab_count(), canvas.tab_position()), (2, 1));
        assert_eq!(canvas.session().document().canvas, [32, 16]);
        canvas.edit(Session::add_layer).unwrap();
        let edited = canvas.generation();
        let revision = canvas.session().revision();
        assert!(canvas.show_tab(0));
        assert_eq!(canvas.session().document().canvas, [64, 64]);
        assert!(!canvas.session().is_dirty());
        assert_ne!(canvas.generation(), edited);
        assert_eq!(canvas.dirty_tab(&[]), Some(1));
        assert_eq!(canvas.dirty_tab(&[(edited, revision)]), None);
        assert_eq!(canvas.tab_generations()[1], edited);
        assert!(canvas.show_tab(1));
        assert!(canvas.session().is_dirty());
        assert_eq!(canvas.session().document().layers.len(), 2);
    }

    #[test]
    fn a_tab_whose_pending_transform_cannot_be_applied_stays_shown() {
        use ugu_core::ops::{Affine, Op, PaintLayer};
        let mut full = Document::new([8, 8]);
        if let LayerKind::Paint(PaintLayer { ops, .. }) = &mut full.layers[0].kind {
            *ops = vec![
                Op::Crop {
                    offset: [0, 0],
                    size: [8, 8]
                };
                ugu_core::document::limits::OPERATIONS
            ];
        }
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        assert!(canvas.open_tab(full.clone(), true).unwrap());
        canvas.edit(Session::select_all).unwrap();
        canvas.edit(Session::begin_transform).unwrap();
        canvas.edit(|session| session.set_transform(Affine::translation(1.0, 0.0)));
        assert!(!canvas.show_tab(0));
        assert!(!canvas.open_tab(Document::new([4, 4]), true).unwrap());
        assert_eq!((canvas.tab_count(), canvas.tab_position()), (2, 1));
        assert_eq!(canvas.notice(), Some(tr("restyle-pending")));
        assert!(canvas.session().pending().is_some());
        assert_eq!(canvas.session().document(), &full);
        canvas.cancel_transform();
        assert!(canvas.show_tab(0));
    }

    #[test]
    fn tabs_of_the_same_name_are_numbered_in_the_order_opened() {
        let mut canvas = Canvas::new(Document::new([10, 10]), |_| {});
        canvas.open_tab(Document::new([20, 20]), true).unwrap();
        canvas.file_mut().unsaved_name = Some("Cat".to_owned());
        canvas.open_tab(Document::new([30, 30]), true).unwrap();
        canvas.open_tab(Document::new([40, 40]), true).unwrap();
        canvas.file_mut().unsaved_name = Some("Cat".to_owned());
        let names = |canvas: &Canvas| -> Vec<String> {
            canvas
                .tab_infos()
                .into_iter()
                .map(|info| info.name)
                .collect()
        };
        let untitled = crate::i18n::tr("untitled");
        assert_eq!(
            names(&canvas),
            [
                untitled.to_owned(),
                "Cat".to_owned(),
                format!("{untitled} (2)"),
                "Cat (2)".to_owned()
            ]
        );
        canvas.move_tab(3, 0);
        assert_eq!(names(&canvas)[0], "Cat (2)");
        assert_eq!(names(&canvas)[2], "Cat");
    }

    #[test]
    fn moving_and_closing_tabs_keeps_the_order_and_the_one_shown() {
        let mut canvas = Canvas::new(Document::new([10, 10]), |_| {});
        canvas.open_tab(Document::new([20, 20]), true).unwrap();
        canvas.open_tab(Document::new([30, 30]), true).unwrap();
        assert_eq!(widths(&canvas), [10, 20, 30]);
        canvas.move_tab(2, 0);
        assert_eq!(
            (widths(&canvas), canvas.tab_position()),
            (vec![30, 10, 20], 0)
        );
        canvas.move_tab(1, 2);
        assert_eq!(
            (widths(&canvas), canvas.tab_position()),
            (vec![30, 20, 10], 0)
        );
        assert!(canvas.show_tab(2));
        canvas.move_tab(0, 1);
        assert_eq!(
            (widths(&canvas), canvas.tab_position()),
            (vec![20, 30, 10], 2)
        );
        // Closing one not shown keeps the one shown.
        canvas.close_tab(0, Document::new([1, 1]));
        assert_eq!((widths(&canvas), canvas.tab_position()), (vec![30, 10], 1));
        // Closing the last one shows the one before it.
        canvas.close_tab(1, Document::new([1, 1]));
        assert_eq!((widths(&canvas), canvas.tab_position()), (vec![30], 0));
        assert_eq!(canvas.session().document().canvas, [30, 30]);
        // And closing the only one leaves an empty document.
        canvas.close_tab(0, Document::new([5, 5]));
        assert_eq!(widths(&canvas), [5]);
        assert!(canvas.is_pristine());
    }

    #[test]
    fn playback_frames_keep_a_pixel_for_every_screen_pixel() {
        let shrinks = [1.5, 1.0, 0.6, 0.5, 0.3, 0.25, 0.2, 0.05].map(super::preview_shrink);
        assert_eq!(shrinks, [1, 1, 1, 2, 2, 4, 4, 8]);
    }

    #[test]
    fn playback_samples_are_as_far_apart_on_screen_as_at_100_percent() {
        let details = [2.0, 1.0, 0.73, 0.5, 0.3, 0.001].map(|scale| super::preview(scale).detail);
        assert_eq!(details, [16, 16, 21, 32, 53, 1024]);
    }

    #[test]
    fn fitting_enlarges_only_small_documents_by_whole_times() {
        let scale = |canvas: [u32; 2]| {
            let mut canvas = super::Canvas::new(Document::new(canvas), |_| {});
            canvas.set_area([0, 0, 1000, 700]);
            canvas.fit();
            canvas.placement().scale
        };
        assert_eq!(scale([16, 16]), 43.0);
        assert_eq!(scale([8, 8]), 64.0, "no further than the zoom goes");
        assert_eq!(scale([256, 200]), 3.0);
        assert_eq!(scale([300, 200]), 1.0, "a larger one at most at 100%");
        assert_eq!(scale([400, 300]), 1.0);
        assert!(scale([2000, 1000]) < 1.0);
    }

    #[test]
    fn fitting_enlarges_pixel_art_of_any_size_by_whole_times() {
        // Before, pixel art past 256 fitted at 100% at most, where its
        // pixels showed one screen pixel each.
        let scale = |size: [u32; 2]| {
            let document = Document {
                pixel: true,
                ..Document::new(size)
            };
            let mut canvas = super::Canvas::new(document, |_| {});
            canvas.set_area([0, 0, 1000, 700]);
            canvas.fit();
            canvas.placement().scale
        };
        assert_eq!(scale([300, 200]), 3.0);
        assert_eq!(scale([500, 300]), 2.0);
        assert_eq!(scale([600, 400]), 1.0, "under twice, at 100%");
        assert!(scale([2000, 1000]) < 1.0);
    }

    #[test]
    fn a_resized_area_keeps_the_document_point_at_its_centre() {
        let mut canvas = super::Canvas::new(Document::new([320, 200]), |_| {});
        canvas.set_area([0, 0, 400, 300]);
        assert_eq!(canvas.document_point([200.0, 150.0]), [160.0, 100.0]);
        canvas.set_area([40, 30, 1240, 830]);
        assert_eq!(canvas.document_point([640.0, 430.0]), [160.0, 100.0]);
        canvas.set_area([0, 0, 300, 200]);
        assert_eq!(canvas.document_point([150.0, 100.0]), [160.0, 100.0]);
    }

    #[test]
    fn a_playback_frame_drawn_smaller_is_uploaded_whole_and_no_more() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.tab.scale = 0.5;
        canvas.toggle_playback();
        canvas.take_upload();
        let mut now = Instant::now();
        while canvas.display().width() != 160 {
            canvas.tick(now);
            now += Duration::from_millis(500);
            if let Ok(rendered) = renders.recv_timeout(Duration::from_secs(10)) {
                canvas.adopt(rendered);
            }
        }
        assert_eq!(canvas.take_upload(), Some([0, 0, 160, 100]));

        // Stopped, the frame stays until the split of it arrives.
        canvas.toggle_playback();
        assert_eq!(canvas.display().width(), 160);
        assert_eq!(canvas.shown_placement().scale, 1.0);
        canvas.sync();
        while canvas.tab.split.is_none() {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the split renders");
            canvas.adopt(rendered);
        }
        assert_eq!(canvas.display().width(), 320);
        assert_eq!(canvas.shown_placement().scale, 0.5);
    }

    #[test]
    fn drawing_or_filling_pauses_playback_on_the_frame_shown_and_plays_on() {
        for tool in [Tool::Pen, Tool::Fill, Tool::Wand, Tool::Gradient] {
            let (to_test, renders) = std::sync::mpsc::channel();
            let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
                let _ = to_test.send(rendered);
            });
            canvas.tab.scale = 0.5;
            canvas.set_tool(tool).unwrap();
            canvas.toggle_playback();
            let mut now = Instant::now();
            while canvas.display().width() != 160 {
                canvas.tick(now);
                now += Duration::from_millis(500);
                if let Ok(rendered) = renders.recv_timeout(Duration::from_secs(10)) {
                    canvas.adopt(rendered);
                }
            }
            canvas.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Mouse,
                press(60.0, 40.0),
            ));
            assert!(!canvas.is_playing());
            assert_eq!(canvas.display().width(), 160, "{tool:?}");
            assert_eq!(canvas.shown_placement().scale, 1.0, "{tool:?}");
            if tool == Tool::Pen {
                canvas.apply(CanvasInput::Extend(press(90.0, 50.0)));
                canvas.tick(now);
                assert!(!canvas.is_playing(), "still drawing");
            }
            canvas.apply(CanvasInput::End(press(90.0, 50.0)));
            // A click plays on once what it reads has come.
            canvas.tick(now);
            while !canvas.tab.area_clicks.is_empty() {
                assert!(!canvas.is_playing());
                let rendered = renders
                    .recv_timeout(Duration::from_secs(10))
                    .expect("the reference renders");
                canvas.adopt(rendered);
            }
            canvas.tick(now);
            assert!(canvas.is_playing(), "{tool:?}");
        }
    }

    #[test]
    fn refusals_are_told_in_the_interface_language() {
        let mut canvas = super::Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        canvas
            .edit(|session| session.update_layer(layer, "Hide", |layer| layer.visible = false))
            .unwrap();
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(10.0, 10.0),
        ));
        assert_eq!(canvas.notice(), Some(tr("draw-layer-hidden")));

        let limit = EditError::Document(DocumentError::TooManyLayers(1000));
        assert_eq!(super::edit_reason(&limit), tr("edit-layer-limit"));
        let points = EditError::Store(StoreError::TooManyPoints(9));
        assert!(super::is_point_limit(&points));
        assert_eq!(super::edit_reason(&points), tr("edit-data-limit"));
        assert_eq!(
            super::edit_reason(&EditError::NestedClipping(LayerId(4))),
            tr("ungroup-nested-clipping")
        );
        assert_eq!(
            super::edit_reason(&EditError::Merge(MergeRefusal::CanvasEpoch)),
            tr("merge-epoch")
        );
        assert_eq!(
            super::edit_reason(&EditError::NoSuchLayer(LayerId(9))),
            tr("edit-internal")
        );
        assert_eq!(
            super::failed_because(tr("fill-failed"), &limit),
            format!("{} {}", tr("fill-failed"), tr("edit-layer-limit"))
        );
    }

    #[test]
    fn stopping_playback_during_a_stroke_keeps_it_stopped() {
        let mut canvas = super::Canvas::new(Document::new([64, 64]), |_| {});
        canvas.toggle_playback();
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(10.0, 10.0),
        ));
        canvas.toggle_playback();
        canvas.apply(CanvasInput::End(press(20.0, 20.0)));
        canvas.tick(Instant::now());
        assert!(!canvas.is_playing());
        assert_eq!(canvas.session().undo_label(), Some("Draw"));
    }

    #[test]
    fn the_play_key_during_a_stroke_on_a_still_canvas_plays_once_it_is_drawn() {
        let mut canvas = super::Canvas::new(Document::new([64, 64]), |_| {});
        let begin = |canvas: &mut super::Canvas| {
            canvas.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Mouse,
                press(10.0, 10.0),
            ));
        };
        begin(&mut canvas);
        canvas.toggle_playback();
        canvas.tick(Instant::now());
        assert!(!canvas.is_playing());
        canvas.apply(CanvasInput::End(press(20.0, 20.0)));
        assert_eq!(canvas.session().undo_label(), Some("Draw"));
        canvas.tick(Instant::now());
        assert!(canvas.is_playing());
        // Pressed twice during a stroke, it stays as it was.
        canvas.toggle_playback();
        let revision = canvas.session().revision();
        begin(&mut canvas);
        canvas.toggle_playback();
        canvas.toggle_playback();
        canvas.apply(CanvasInput::End(press(30.0, 20.0)));
        canvas.tick(Instant::now());
        assert!(!canvas.is_playing());
        assert!(canvas.session().revision() > revision);
    }

    #[test]
    fn the_wobble_animation_setting_stops_and_blocks_playback() {
        let mut canvas = super::Canvas::new(Document::new([64, 64]), |_| {});
        canvas.toggle_playback();
        assert!(canvas.is_playing());
        canvas.allow_animation(false);
        assert!(!canvas.is_playing());
        canvas.toggle_playback();
        assert!(!canvas.is_playing());
        canvas.allow_animation(true);
        canvas.toggle_playback();
        assert!(canvas.is_playing());
    }

    #[test]
    fn playback_follows_a_canvas_change() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.tab.scale = 0.5;
        canvas.toggle_playback();
        let mut now = Instant::now();
        let mut play_until = |canvas: &mut super::Canvas, width: u16| {
            while canvas.display().width() != width {
                canvas.tick(now);
                now += Duration::from_millis(500);
                if let Ok(rendered) = renders.recv_timeout(Duration::from_secs(10)) {
                    canvas.adopt(rendered);
                }
            }
        };
        play_until(&mut canvas, 160);
        canvas
            .edit(|session| session.crop_canvas([-20, 10], [200, 150]))
            .unwrap();
        canvas.take_upload();
        play_until(&mut canvas, 100);
        assert_eq!(canvas.display().height(), 75);
        assert_eq!(canvas.take_upload(), Some([0, 0, 100, 75]));
        canvas
            .edit(|session| session.resample_image([300, 225], ugu_core::ops::Sampling::Smooth))
            .unwrap();
        play_until(&mut canvas, 150);
        assert_eq!(canvas.display().height(), 113);
    }

    #[test]
    fn regression_group_thumbnail_tracks_mask_only_edits() {
        use ugu_core::{command, history::History};
        let mut history = History::new(Document::new([16, 16]), false);
        let (group, changes) =
            command::wrap_in_group(history.document(), LayerId(1), String::new()).unwrap();
        history.edit("group", |_| changes).unwrap();
        let key = |history: &History| {
            let mut result = None;
            thumbnail_keys(
                &history.document().layers,
                1,
                history.layer_revisions(),
                &mut |id, k| {
                    if id == group {
                        result = Some(k)
                    }
                },
            );
            result.unwrap()
        };
        let before = key(&history);
        history
            .edit("mask", |doc| {
                command::create_layer_mask(doc, group, false, None).unwrap()
            })
            .unwrap();
        assert_ne!(before, key(&history));
    }

    #[test]
    fn a_filter_layer_leaves_no_thumbnail_asked_for_again_and_again() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([64, 64]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 64, 64]);
        let settles = |canvas: &mut super::Canvas| {
            for _ in 0..20 {
                canvas.sync();
                if !canvas.awaits_renders() {
                    return true;
                }
                let rendered = renders
                    .recv_timeout(Duration::from_secs(10))
                    .expect("what was asked for renders");
                canvas.adopt(rendered);
            }
            false
        };
        assert!(settles(&mut canvas));
        canvas
            .edit(|session| session.add_filter_layer(ugu_core::filter::Effect::new_screentone()))
            .unwrap();
        assert!(settles(&mut canvas));
    }

    /// Waits for the split of the state shown.
    fn settle(canvas: &mut super::Canvas, renders: &std::sync::mpsc::Receiver<Rendered>) {
        canvas.sync();
        while canvas.tab.split.as_ref().map(|(key, _)| *key) != Some(canvas.key()) {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the split renders");
            canvas.adopt(rendered);
        }
    }

    #[test]
    fn a_reference_cannot_answer_click_one_in_another_tab_or_replacement_document() {
        for replace in [false, true] {
            let (tx, rx) = std::sync::mpsc::channel();
            let doc = Document::new([16, 16]);
            let mut canvas = Canvas::new(doc.clone(), move |r| tx.send(r).unwrap());
            canvas.set_tool(Tool::Wand).unwrap();
            canvas.tools.fill.reads = Reads::Current;
            canvas.click_area([4., 4.]);
            let old = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(matches!(old, Rendered::Reference { number: 1, .. }));
            if replace {
                canvas.replace(doc, true);
            } else {
                assert!(canvas.open_tab(doc, true).unwrap());
            }
            canvas.click_area([4., 4.]);
            assert_eq!(canvas.tab.area_clicks[0].number, 1);
            canvas.adopt(old);
            assert_eq!(canvas.tab.area_clicks.len(), 1);
            assert!(canvas.tab.reference.is_none());
            assert!(canvas.session().selection().is_none());
            canvas.adopt(rx.recv_timeout(Duration::from_secs(10)).unwrap());
            assert!(canvas.tab.area_clicks.is_empty());
            assert!(canvas.session().selection().is_some());
        }
    }

    #[test]
    fn clip_studio_reference_modifiers_only_change_one_click() {
        for tool in [Tool::Fill, Tool::Wand] {
            for (from, to) in [
                (Reads::Visible, Reads::Current),
                (Reads::Current, Reads::Visible),
                (Reads::Current, Reads::Marked),
            ] {
                let mut c = Canvas::new(Document::new([16, 16]), |_| {});
                c.set_tool(tool).unwrap();
                if to == Reads::Marked {
                    c.edit(|s| {
                        s.update_layer(s.current_layer(), "Reference", |l| l.reference = true)
                    })
                    .unwrap();
                    c.set_reference(Reads::Marked);
                }
                c.set_reference(from);
                c.set_command(tool == Tool::Wand);
                c.set_modifiers(tool == Tool::Fill, false);
                c.apply(CanvasInput::Begin(
                    Gesture::Draw,
                    PointerKind::Mouse,
                    press(4., 4.),
                ));
                c.apply(CanvasInput::End(press(4., 4.)));
                assert_eq!(c.tools.fill.reads, from);
                assert_eq!(c.tab.area_clicks.front().unwrap().tools.fill.reads, to);
            }
        }
    }

    #[test]
    fn a_wand_click_interrupts_but_does_not_lose_the_requested_split() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut canvas = Canvas::new(Document::new([16, 16]), move |r| {
            let _ = tx.send(r);
        });
        canvas.set_tool(Tool::Wand).unwrap();
        canvas.tools.fill.reads = Reads::Current;
        let (started, resume) = canvas.tab.cache.pause_split();
        canvas.sync();
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        let key = canvas.key();
        canvas.click_area([4., 4.]);
        resume.send(()).unwrap();
        // Do not sync again: the worker must resume the split by itself.
        while canvas.tab.requested.is_some() {
            let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            if matches!(result, Rendered::Split { .. }) {
                assert!(canvas.session().selection().is_some());
            }
            canvas.adopt(result);
        }
        assert_eq!(canvas.key(), key);
        assert_eq!(canvas.tab.split.unwrap().0, key);
    }

    #[test]
    fn an_interrupted_split_never_replaces_the_newer_request() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut canvas = Canvas::new(Document::new([16, 16]), move |r| {
            let _ = tx.send(r);
        });
        let (started, resume) = canvas.tab.cache.pause_split();
        canvas.sync();
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        canvas.edit(|s| s.set_frame(1)).unwrap();
        canvas.sync();
        let wanted = canvas.key();
        assert_eq!(canvas.tab.requested, Some(wanted));
        resume.send(()).unwrap();
        loop {
            let rendered = rx.recv_timeout(Duration::from_secs(10)).unwrap();
            if let Rendered::Split { key, .. } = &rendered {
                assert_eq!(*key, wanted);
                canvas.adopt(rendered);
                break;
            }
        }
        assert_eq!(canvas.tab.requested, None);
    }

    #[test]
    fn failed_split_and_onion_wait_for_a_key_change_or_tab_reentry() {
        let doc = Document::new([16, 16]);
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.edit(Session::make_animation_folder).unwrap();
        canvas.set_onion_skin(true);
        canvas.sync();
        for change_key in [true, false] {
            let split = canvas.tab.requested.unwrap();
            let onion = canvas.tab.onion.asked.unwrap();
            canvas.adopt(Rendered::SplitFailed(split));
            canvas.adopt(Rendered::OnionFailed(onion));
            for _ in 0..2 {
                canvas.sync();
                assert_eq!(canvas.tab.requested, None);
                assert_eq!(canvas.tab.onion.asked, None);
                assert_eq!(canvas.tab.failed_split, Some(split));
                assert_eq!(canvas.tab.onion.failed, Some(onion));
            }
            if change_key {
                canvas.edit(|s| s.set_frame(1)).unwrap();
            } else {
                assert!(canvas.open_tab(doc.clone(), true).unwrap());
                assert!(canvas.show_tab(0));
            }
            canvas.sync();
            assert_eq!(canvas.tab.failed_split, None);
            assert_eq!(canvas.tab.onion.failed, None);
            assert_eq!(canvas.tab.requested, Some(canvas.key()));
            assert!(canvas.tab.onion.asked.is_some());
        }

        // Results delivered while the tab is hidden are discarded.
        let asked = canvas.tab.onion.asked;
        assert!(canvas.show_tab(1));
        assert!(canvas.show_tab(0));
        assert_eq!(canvas.tab.onion.asked, None);
        canvas.sync();
        assert_eq!(canvas.tab.onion.asked, asked);
    }

    #[test]
    fn stale_split_and_onion_results_clear_only_the_matching_request() {
        for newer in [false, true] {
            for failed in [false, true] {
                let (tx, rx) = std::sync::mpsc::channel();
                let mut canvas = Canvas::new(Document::new([16, 16]), move |r| {
                    let _ = tx.send(r);
                });
                canvas.edit(Session::make_animation_folder).unwrap();
                canvas.set_onion_skin(true);
                canvas.sync();
                let mut results = Vec::new();
                while results.len() < 2 {
                    let result = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                    results.push(match result {
                        Rendered::Split { key, .. } if failed => Rendered::SplitFailed(key),
                        Rendered::Onion { key, .. } if failed => Rendered::OnionFailed(key),
                        Rendered::Split { .. } | Rendered::Onion { .. } => result,
                        _ => continue,
                    });
                }
                canvas.edit(|s| s.set_frame(1)).unwrap();
                if newer {
                    canvas.sync();
                }
                let split = canvas.tab.requested;
                let onion = canvas.tab.onion.asked;
                for result in results {
                    canvas.adopt(result);
                }
                assert_eq!(canvas.tab.requested, if newer { split } else { None });
                assert_eq!(canvas.tab.onion.asked, if newer { onion } else { None });
                assert!(canvas.tab.split.is_none());
                assert_eq!(canvas.tab.failed_split, None);
                assert_eq!(canvas.tab.onion.failed, None);
            }
        }
    }

    #[test]
    fn a_click_during_playback_reads_before_the_frames_waiting() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([640, 400]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_tool(Tool::Fill).unwrap();
        canvas.toggle_playback();
        canvas.tick(Instant::now());
        let revision = canvas.session().revision();
        canvas.click_area([100.0, 100.0]);
        let mut frames = 0;
        while canvas.session().revision() == revision {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the fill comes in");
            frames += usize::from(matches!(rendered, Rendered::Frame { .. }));
            canvas.adopt(rendered);
        }
        while let Ok(rendered) = renders.recv_timeout(Duration::from_secs(1)) {
            frames += usize::from(matches!(rendered, Rendered::Frame { .. }));
        }
        // At most the one under way when it was clicked: the rest are no
        // longer shown.
        assert!(frames <= 1, "{frames} frames drawn after the click");
        assert!(!canvas.is_playing());
    }

    /// Takes renders until `done`, syncing as the app does each frame.
    fn render_until(
        canvas: &mut super::Canvas,
        renders: &std::sync::mpsc::Receiver<Rendered>,
        done: impl Fn(&super::Canvas) -> bool,
    ) {
        canvas.sync();
        while !done(canvas) {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("a render comes in");
            canvas.adopt(rendered);
            canvas.sync();
        }
    }

    #[test]
    fn a_layer_s_drawing_is_selected_whichever_layer_is_current() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let drawn_on = canvas.session().current_layer();
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |y, time| ugu_session::InputPoint {
                position: [160.0, y],
                pressure: None,
                time,
            };
            session.begin_stroke(&tools, point(40.0, 0.0)).unwrap();
            session.extend_stroke(point(100.0, 8.0));
            session.end_stroke(point(160.0, 16.0)).unwrap();
            session.add_layer().unwrap();
        });
        settle(&mut canvas, &renders);
        let current = canvas.session().current_layer();
        assert_ne!(current, drawn_on);
        let bounds = |canvas: &super::Canvas| {
            canvas
                .session()
                .selection()
                .map(|selection| selection.mask().bounds)
        };
        // Read from the split, then drawn by the worker.
        for split in [true, false] {
            canvas.edit(|session| session.deselect()).unwrap();
            settle(&mut canvas, &renders);
            if !split {
                canvas.tab.split = None;
            }
            canvas.select_drawn(drawn_on, Combine::Replace);
            render_until(&mut canvas, &renders, |canvas| bounds(canvas).is_some());
            let [left, top, width, height] = bounds(&canvas).unwrap();
            assert!(
                (155..=158).contains(&left)
                    && (4..=8).contains(&width)
                    && (35..=40).contains(&top)
                    && (120..=130).contains(&height),
                "{left} {top} {width} {height}, split {split}"
            );
            assert_eq!(canvas.session().current_layer(), current);
        }
        // The empty layer selects nothing, which replaces the selection.
        canvas.select_drawn(current, Combine::Replace);
        render_until(&mut canvas, &renders, |canvas| bounds(canvas).is_none());
        // A group has nothing of its own to read.
        canvas.edit(|session| session.add_group().unwrap());
        settle(&mut canvas, &renders);
        let group = canvas
            .session()
            .document()
            .layers
            .iter()
            .find(|layer| matches!(layer.kind, LayerKind::Group(_)))
            .expect("the group just added")
            .id;
        canvas.select_drawn(group, Combine::Replace);
        assert_eq!(canvas.notice(), Some(tr("layer-select-drawn-group")));
    }

    #[test]
    fn selecting_the_drawing_of_a_layer_removed_meanwhile_does_nothing() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([64, 64]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.edit(|session| session.add_layer()).unwrap();
        settle(&mut canvas, &renders);
        let removed = canvas.session().current_layer();
        // Waiting for the worker to draw the layer.
        canvas.tab.split = None;
        canvas.select_drawn(removed, Combine::Replace);
        assert_eq!(canvas.tab.area_clicks.len(), 1);
        canvas.edit(|session| session.remove_layer()).unwrap();
        settle(&mut canvas, &renders);
        assert!(canvas.tab.area_clicks.is_empty());
        assert_eq!(canvas.notice(), None);
        assert!(canvas.session().selection().is_none());
    }

    #[test]
    fn clicks_that_wait_for_what_they_read_all_fill_in_order() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        // A line from top to bottom parts the canvas in two.
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |y, time| ugu_session::InputPoint {
                position: [160.0, y],
                pressure: None,
                time,
            };
            session.begin_stroke(&tools, point(-10.0, 0.0)).unwrap();
            for step in 1..40 {
                let at = f64::from(step);
                session.extend_stroke(point(-10.0 + at * 5.5, at * 4.0));
            }
            session.end_stroke(point(210.0, 160.0)).unwrap();
        });
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Fill).unwrap();
        let revision = canvas.session().revision();
        let clicks = [
            ([80, 100], [200, 30, 30, 255]),
            ([240, 100], [30, 120, 200, 255]),
        ];
        for (at, color) in clicks {
            // As right after playback stops or an undo: no split to read.
            canvas.tab.split = None;
            canvas.tools.color = ugu_core::ops::Rgba8(color);
            canvas.click_area(at.map(f64::from));
        }
        render_until(&mut canvas, &renders, |canvas| {
            canvas.session().revision() >= revision + 2
        });
        let full = full_render(&canvas);
        for ([x, y], color) in clicks {
            let pixel = full.sample(x, y);
            assert_eq!([pixel.r, pixel.g, pixel.b, pixel.a], color);
        }
    }

    #[test]
    fn a_click_answered_while_drawing_fills_after_the_stroke() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Fill).unwrap();
        let revision = canvas.session().revision();
        canvas.tab.split = None;
        canvas.click_area([100.0, 100.0]);
        canvas.set_tool(Tool::Pen).unwrap();
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(20.0, 20.0),
        ));
        canvas.apply(CanvasInput::Extend(press(60.0, 40.0)));
        loop {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the reference renders");
            let reference = matches!(rendered, Rendered::Reference { .. });
            canvas.adopt(rendered);
            canvas.sync();
            if reference {
                break;
            }
        }
        assert_eq!(canvas.session().revision(), revision, "nothing filled yet");
        canvas.apply(CanvasInput::Extend(press(90.0, 50.0)));
        canvas.apply(CanvasInput::End(press(90.0, 50.0)));
        assert_eq!(canvas.session().revision(), revision + 1, "the stroke");
        render_until(&mut canvas, &renders, |canvas| {
            canvas.session().revision() >= revision + 2
        });
    }

    /// How long a bucket click right after playback stops and right after
    /// an undo holds the render thread, and how long until the fill is in,
    /// on the document at `UGU_FILL_FIXTURE` (`ugu-doc fixture 2`), without
    /// closing gaps and with the gap closed from the start:
    /// `UGU_WORKER_THREADS=8 cargo test --release -p ugurugu fill_wait --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "measurement"]
    fn fill_wait_after_playback_and_undo() {
        let path = std::env::var("UGU_FILL_FIXTURE").expect("UGU_FILL_FIXTURE");
        let file = std::fs::File::open(path).unwrap();
        let (document, _) = ugu_io::read::read(std::io::BufReader::new(file)).unwrap();
        let centre = document.canvas.map(|edge| f64::from(edge) / 2.0);
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(document, move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_tool(Tool::Fill).unwrap();
        let quiet = |canvas: &mut super::Canvas| {
            settle(canvas, &renders);
            while let Ok(rendered) = renders.recv_timeout(Duration::from_millis(500)) {
                canvas.adopt(rendered);
            }
        };
        // Blocked, then until the fill is in.
        let click = |canvas: &mut super::Canvas| {
            let revision = canvas.session().revision();
            let started = Instant::now();
            canvas.click_area(centre);
            let blocked = started.elapsed().as_secs_f64() * 1000.0;
            while canvas.session().revision() == revision && canvas.notice().is_none() {
                let rendered = renders
                    .recv_timeout(Duration::from_secs(60))
                    .expect("the fill comes in");
                canvas.adopt(rendered);
            }
            if let Some(notice) = canvas.notice() {
                println!("notice: {notice}");
            }
            (blocked, started.elapsed().as_secs_f64() * 1000.0)
        };
        let report = |what: &str, mut times: Vec<(f64, f64)>| {
            times.sort_by(|a, b| a.1.total_cmp(&b.1));
            let blocked: Vec<String> = times.iter().map(|t| format!("{:.0}", t.0)).collect();
            let done: Vec<String> = times.iter().map(|t| format!("{:.0}", t.1)).collect();
            println!(
                "{what}: blocked {} ms, filled {} ms",
                blocked.join("/"),
                done.join("/")
            );
        };
        // It reads the current layer, as it does unless set otherwise.
        for gap in [0, canvas.tools().fill.gap] {
            canvas.tools_mut().fill.gap = gap;
            let mut played = Vec::new();
            let mut undone = Vec::new();
            for _ in 0..5 {
                quiet(&mut canvas);
                canvas.toggle_playback();
                let mut now = Instant::now();
                let first = canvas.session().frame();
                while canvas.session().frame() < first + 3 {
                    canvas.tick(now);
                    now += Duration::from_millis(100);
                    if let Ok(rendered) = renders.recv_timeout(Duration::from_millis(100)) {
                        canvas.adopt(rendered);
                    }
                }
                played.push(click(&mut canvas));
                canvas.tab.resume_playback = false;
                canvas.edit(Session::undo).unwrap();

                quiet(&mut canvas);
                click(&mut canvas);
                quiet(&mut canvas);
                canvas.edit(Session::undo).unwrap();
                canvas.sync();
                undone.push(click(&mut canvas));
                canvas.edit(Session::undo).unwrap();
            }
            report(&format!("gap {gap}, after playback"), played);
            report(&format!("gap {gap}, after undo"), undone);
        }
    }

    #[test]
    fn a_bucket_fill_shows_at_once_as_a_full_render_and_the_wand_reads_alike_without_a_split() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        // A closed box of pen strokes.
        let corners = [
            [60.0, 40.0],
            [260.0, 40.0],
            [260.0, 160.0],
            [60.0, 160.0],
            [60.0, 40.0],
        ];
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point(corners[0], 0.0))
                .unwrap();
            let mut time = 0.0;
            for pair in corners.windows(2) {
                for step in 1..=40 {
                    let t = f64::from(step) / 40.0;
                    time += 4.0;
                    let at = [0, 1].map(|axis| pair[0][axis] + (pair[1][axis] - pair[0][axis]) * t);
                    session.extend_stroke(point(at, time));
                }
            }
            session.end_stroke(point(corners[4], time + 4.0)).unwrap();
        });
        settle(&mut canvas, &renders);

        canvas.set_tool(Tool::Wand).unwrap();
        canvas.click_area([160.0, 100.0]);
        let from_split = canvas
            .session()
            .selection()
            .cloned()
            .expect("the box's inside");
        canvas.edit(Session::deselect).unwrap();
        canvas.tab.split = None;
        canvas.click_area([160.0, 100.0]);
        // The worker draws what it reads, and the click ends then.
        assert_eq!(canvas.session().selection(), None);
        while !canvas.tab.area_clicks.is_empty() {
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the reference renders");
            canvas.adopt(rendered);
        }
        assert_eq!(canvas.session().selection(), Some(&from_split));
        canvas.edit(Session::deselect).unwrap();
        settle(&mut canvas, &renders);

        canvas.set_tool(Tool::Fill).unwrap();
        canvas.tools.color = ugu_core::ops::Rgba8([30, 120, 200, 255]);
        canvas.click_area([160.0, 100.0]);
        assert_eq!(canvas.notice(), None);
        // Added to the split, not drawn again.
        assert_eq!(
            canvas.tab.split.as_ref().map(|(key, _)| *key),
            Some(canvas.key())
        );
        let full = full_render(&canvas);
        let most = canvas
            .display()
            .data_as_u8_slice()
            .iter()
            .zip(full.data_as_u8_slice())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap();
        assert!(most <= 2, "shown differs by {most}");
        let middle = (100 * 320 + 160) * 4;
        assert_eq!(
            &full.data_as_u8_slice()[middle..middle + 4],
            &[30, 120, 200, 255]
        );
    }

    /// Fills the inside of a box drawn in black with the pen `width` wide,
    /// and returns over every frame the most pixels of the line the fill
    /// does not show behind, and the most outside the box it changed,
    /// against the same frame before the fill. Behind a black line over
    /// white paper, a line pixel either stays or becomes the fill colour
    /// darkened by as much as the line darkened the paper.
    fn bucket_in_a_box(width: f32, antialias: bool) -> (usize, usize) {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let corners = [
            [60.0, 40.0],
            [260.0, 40.0],
            [260.0, 160.0],
            [60.0, 160.0],
            [60.0, 40.0],
        ];
        let mut tools = canvas.tools().clone();
        tools.plain.pen.width = width;
        tools.plain.pen.antialias = antialias;
        canvas.set_tools(tools.clone()).unwrap();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point(corners[0], 0.0))
                .unwrap();
            let mut time = 0.0;
            for pair in corners.windows(2) {
                for step in 1..=40 {
                    let t = f64::from(step) / 40.0;
                    time += 4.0;
                    let at = [0, 1].map(|axis| pair[0][axis] + (pair[1][axis] - pair[0][axis]) * t);
                    session.extend_stroke(point(at, time));
                }
            }
            session.end_stroke(point(corners[4], time + 4.0)).unwrap();
        });
        settle(&mut canvas, &renders);
        let frames = canvas.session().document().frames as i64;
        let before: Vec<Pixmap> = (0..frames)
            .map(|frame| full_frame(&canvas, frame))
            .collect();
        canvas.set_tool(Tool::Fill).unwrap();
        canvas.tools.color = ugu_core::ops::Rgba8([30, 120, 200, 255]);
        canvas.click_area([160.0, 100.0]);
        assert_eq!(canvas.notice(), None);
        let (mut on_line, mut outside) = (0, 0);
        for frame in 0..frames {
            let after = full_frame(&canvas, frame);
            let (a, b) = (
                after.data_as_u8_slice(),
                before[frame as usize].data_as_u8_slice(),
            );
            let (mut line, mut out) = (0, 0);
            for (index, (a, b)) in a.chunks(4).zip(b.chunks(4)).enumerate() {
                let changed = a.iter().zip(b).any(|(a, b)| a.abs_diff(*b) > 8);
                if !changed {
                    continue;
                }
                let inked = b[..3].iter().any(|&channel| channel < 250);
                let [x, y] = [index % 320, index / 320];
                let beyond = !(50..=270).contains(&x) || !(30..=170).contains(&y);
                let behind =
                    [30u32, 120, 200]
                        .iter()
                        .zip(b)
                        .zip(a)
                        .all(|((&fill, &paper), &shown)| {
                            (fill * u32::from(paper) / 255).abs_diff(u32::from(shown)) <= 12
                        });
                if inked && !behind {
                    line += 1;
                } else if !inked && beyond {
                    out += 1;
                }
            }
            on_line = on_line.max(line);
            outside = outside.max(out);
        }
        (on_line, outside)
    }

    fn full_frame(canvas: &super::Canvas, frame: i64) -> Pixmap {
        let mut full = Pixmap::new(320, 200);
        ugu_render::document::DocumentRenderer::new(0).render(
            canvas.session().document(),
            frame,
            Purpose::Display,
            &mut full,
        );
        full
    }

    #[test]
    fn a_bucket_fill_goes_behind_the_lines_on_every_wobbling_frame() {
        // Before, the fill took the soft inner edge of a line and showed on
        // it, and past it where the line wobbled in. A wobbling aliased 1px
        // line had holes it leaked through.
        for (width, antialias) in [(6.0, false), (6.0, true), (4.0, true), (1.0, false)] {
            assert_eq!(
                bucket_in_a_box(width, antialias),
                (0, 0),
                "a {width} px line, antialiased {antialias}"
            );
        }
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
    fn applying_an_unrefreshed_transform_matches_the_document() {
        let (send, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |frame| {
            let _ = send.send(frame);
        });
        canvas.set_area([0, 0, 320, 200]);
        stroke_through(&mut canvas, &[[40., 40.], [90., 80.]]);
        canvas.edit(|s| s.select_all()).unwrap();
        settle(&mut canvas, &renders);
        canvas.begin_transform();
        canvas.edit(|s| s.set_transform(ugu_core::ops::Affine::translation(10., 0.)));
        assert!(canvas.tab.preview.is_some());
        canvas
            .edit(|s| {
                s.set_transform(ugu_core::ops::Affine::translation(60., 0.));
                s.apply_transform()
            })
            .unwrap();
        settle(&mut canvas, &renders);
        assert_eq!(max_difference(canvas.display(), &full_render(&canvas)), 0);
    }

    #[test]
    fn applying_a_large_drag_matches_the_document_and_preserves_outlines() {
        for outline in [false, true] {
            let (send, renders) = std::sync::mpsc::channel();
            let mut canvas = super::Canvas::new(Document::new([1100, 1024]), move |frame| {
                let _ = send.send(frame);
            });
            canvas.set_area([0, 0, 400, 320]);
            let layer = canvas.session().current_layer();
            if outline {
                canvas
                    .edit(|s| {
                        s.update_layer(layer, "Outline", |l| {
                            if let LayerKind::Paint(p) = &mut l.kind {
                                p.outline = Some(ugu_core::ops::Outline {
                                    width: 4.,
                                    color: ugu_core::ops::Rgba8([255, 0, 0, 255]),
                                });
                            }
                        })
                    })
                    .unwrap();
            }
            stroke_through(&mut canvas, &[[500., 500.], [580., 540.]]);
            canvas.edit(|s| s.select_all()).unwrap();
            settle(&mut canvas, &renders);
            canvas.begin_transform();
            canvas.begin_transform_drag(canvas.to_client([550., 512.]));
            canvas.drag_transform(canvas.to_client([610., 512.]));
            canvas.sync();
            assert_eq!(
                canvas.tab.preview.as_ref().unwrap().glance().is_some(),
                !outline
            );
            let [x, y] = canvas.to_client([630., 512.]);
            canvas.apply(CanvasInput::End(press(x, y)));
            let applied = canvas
                .session()
                .pending()
                .unwrap()
                .transform
                .apply([550., 512.]);
            assert!((applied[0] - 630.).abs() < 1e-6, "released at {applied:?}");
            canvas.apply_transform();
            settle(&mut canvas, &renders);
            assert_eq!(max_difference(canvas.display(), &full_render(&canvas)), 0);
        }
    }

    #[test]
    fn a_dragged_transform_shows_at_once_and_applying_keeps_it_while_cancelling_puts_back() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point([40.0, 40.0], 0.0))
                .unwrap();
            for step in 1..=60 {
                let t = f64::from(step) / 60.0;
                let at = [40.0 + 200.0 * t, 40.0 + 100.0 * t + (t * 12.0).sin() * 20.0];
                session.extend_stroke(point(at, f64::from(step) * 4.0));
            }
            session.end_stroke(point([240.0, 140.0], 250.0)).unwrap();
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [60.0, 50.0],
                Combine::Replace,
            );
            session.extend_selection([180.0, 130.0]);
            session.end_selection(&tools, [180.0, 130.0]).unwrap();
        });
        settle(&mut canvas, &renders);
        let before = canvas.display().clone();

        canvas.begin_transform();
        assert!(canvas.tab.preview.is_none());
        assert_eq!(canvas.grip_at([120.0, 90.0]), Some(Grip::Move));
        assert_eq!(canvas.grip_at([180.0, 130.0]), Some(Grip::Scale([1, 1])));
        assert_eq!(canvas.grip_at([300.0, 10.0]), Some(Grip::Rotate));
        canvas.begin_transform_drag([120.0, 90.0]);
        canvas.drag_transform([150.5, 97.25]);
        canvas.sync();
        assert!(canvas.tab.preview.is_some());
        canvas.interaction = Interaction::Idle;
        canvas.begin_transform_drag([300.0, 10.0]);
        canvas.drag_transform([310.0, 40.0]);
        canvas.sync();
        canvas.interaction = Interaction::Idle;
        assert_ne!(
            canvas.display().data_as_u8_slice(),
            before.data_as_u8_slice()
        );
        let key = canvas.key();
        canvas.apply_transform();
        assert!(canvas.session().pending().is_none());
        // Kept, not drawn again.
        assert_ne!(canvas.key(), key);
        assert_eq!(
            canvas.tab.split.as_ref().map(|(key, _)| *key),
            Some(canvas.key())
        );
        let full = full_render(&canvas);
        let most = max_difference(canvas.display(), &full);
        assert!(most <= 2, "shown differs by {most}");

        let applied = canvas.display().clone();
        canvas.begin_transform();
        canvas.begin_transform_drag([150.0, 100.0]);
        canvas.drag_transform([100.0, 60.0]);
        canvas.sync();
        canvas.interaction = Interaction::Idle;
        assert_ne!(
            canvas.display().data_as_u8_slice(),
            applied.data_as_u8_slice()
        );
        canvas.escape();
        assert!(canvas.session().pending().is_none());
        assert!(canvas.session().selection().is_some());
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            applied.data_as_u8_slice()
        );
    }

    #[test]
    fn strokes_after_a_selection_moved_left_and_up_end_as_a_full_render_draws_them() {
        // Moved past the tiles the layer reached, the layer is drawn from
        // further left and up, and an aliased line's edge rounds by that.
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([400, 300]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.brushes_mut().pen.antialias = false;
        canvas.brushes_mut().pen.width = 8.0;
        stroke_through(
            &mut canvas,
            &[[300.0, 200.0], [340.0, 260.0], [390.0, 220.0]],
        );
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [280.0, 180.0],
                Combine::Replace,
            );
            session.extend_selection([400.0, 300.0]);
            session.end_selection(&tools, [400.0, 300.0]).unwrap();
        });
        settle(&mut canvas, &renders);
        let at = |canvas: &super::Canvas, x: f64, y: f64| canvas.to_client([x, y]);
        canvas.begin_transform();
        canvas.begin_transform_drag(at(&canvas, 340.0, 240.0));
        canvas.drag_transform(at(&canvas, 90.0, 60.0));
        canvas.sync();
        canvas.interaction = Interaction::Idle;
        canvas.apply_transform();
        assert!(canvas.session().pending().is_none());
        canvas.sync();
        assert_eq!(canvas.tab.requested, Some(canvas.key()), "drawn again");
        render_until(&mut canvas, &renders, |canvas| {
            canvas.tab.requested.is_none()
        });
        assert!(
            canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice(),
            "applied: {} apart",
            max_difference(canvas.display(), &full_render(&canvas))
        );
        canvas.edit(Session::deselect).unwrap();
        // Within the tiles reached before, and then out to the left and up.
        for points in [
            [[262.5, 171.25], [330.0, 290.0], [398.0, 205.5]],
            [[20.5, 30.25], [60.0, 80.0], [110.0, 40.0]],
            [[5.0, 290.0], [200.0, 10.5], [395.0, 150.0]],
        ] {
            stroke_through(&mut canvas, &points);
            render_until(&mut canvas, &renders, |canvas| {
                canvas.tab.requested.is_none()
            });
            assert!(
                canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice(),
                "a stroke after: {} apart",
                max_difference(canvas.display(), &full_render(&canvas))
            );
        }
    }

    #[test]
    fn a_canvas_change_during_a_shown_transform_applies_it_and_shows_the_new_canvas() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point([40.0, 40.0], 0.0))
                .unwrap();
            for step in 1..=60 {
                let t = f64::from(step) / 60.0;
                session.extend_stroke(point([40.0 + 200.0 * t, 40.0 + 100.0 * t], t * 250.0));
            }
            session.end_stroke(point([240.0, 140.0], 250.0)).unwrap();
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [60.0, 50.0],
                Combine::Replace,
            );
            session.end_selection(&tools, [180.0, 130.0]).unwrap();
        });
        settle(&mut canvas, &renders);
        for change in 0..2 {
            canvas.begin_transform();
            canvas.begin_transform_drag([120.0, 90.0]);
            canvas.drag_transform([150.0, 100.0]);
            canvas.sync();
            canvas.interaction = Interaction::Idle;
            assert!(canvas.tab.preview.is_some());
            if change == 0 {
                canvas
                    .edit(|session| session.crop_canvas([-20, 10], [300, 220]))
                    .unwrap();
            } else {
                canvas
                    .edit(|session| {
                        session.resample_image([150, 110], ugu_core::ops::Sampling::Smooth)
                    })
                    .unwrap();
            }
            assert!(canvas.tab.preview.is_none() && canvas.session().pending().is_none());
            settle(&mut canvas, &renders);
            let most = max_difference(canvas.display(), &full_render(&canvas));
            assert!(most <= 2, "shown differs by {most}");
        }
        for _ in 0..4 {
            canvas.edit(Session::undo).unwrap();
            settle(&mut canvas, &renders);
            let most = max_difference(canvas.display(), &full_render(&canvas));
            assert!(most <= 2, "shown differs by {most} after undo");
        }
        assert_eq!(canvas.session().document().canvas, [320, 200]);
    }

    #[test]
    fn placed_text_shows_as_applying_it_draws_and_cancelling_puts_back() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point([20.0, 150.0], 0.0))
                .unwrap();
            session.end_stroke(point([300.0, 60.0], 100.0)).unwrap();
        });
        canvas.set_tool(Tool::Text).unwrap();
        canvas.brushes_mut().pen.width = 3.0;
        canvas.set_text(|text, settings| {
            *text = "Ug\n우글".to_owned();
            settings.size = 64.0;
            settings.filled = true;
        });
        settle(&mut canvas, &renders);
        let before = canvas.display().clone();

        canvas.press_text([40.0, 30.0]);
        canvas.drag_text([60.0, 40.0]);
        canvas.interaction = Interaction::Idle;
        canvas.sync();
        assert!(canvas.tab.text_preview.is_some());
        assert_eq!(canvas.session().placed_text().unwrap().at, [60.0, 40.0]);
        assert_ne!(
            canvas.display().data_as_u8_slice(),
            before.data_as_u8_slice()
        );
        // A press on the text moves it rather than placing it anew.
        canvas.press_text([70.0, 50.0]);
        assert!(matches!(canvas.interaction, Interaction::MovingText { .. }));
        canvas.interaction = Interaction::Idle;
        canvas.cancel_text();
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            before.data_as_u8_slice()
        );

        canvas.press_text([40.0, 30.0]);
        canvas.interaction = Interaction::Idle;
        canvas.sync();
        let key = canvas.key();
        canvas.apply_text();
        assert!(canvas.session().placed_text().is_none());
        // Kept, not drawn again.
        assert_ne!(canvas.key(), key);
        assert_eq!(
            canvas.tab.split.as_ref().map(|(key, _)| *key),
            Some(canvas.key())
        );
        let most = max_difference(canvas.display(), &full_render(&canvas));
        assert!(most <= 2, "shown differs by {most}");
        canvas.edit(Session::undo).unwrap();
        settle(&mut canvas, &renders);
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            before.data_as_u8_slice()
        );
    }

    fn layer_render(document: &Document, layer: LayerId, frame: i64) -> Pixmap {
        let plan = RenderPlan::reference(document, Reference::Layer(layer), frame);
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixels = Pixmap::new(width, height);
        ugu_render::document::DocumentRenderer::new(0).render_plan(
            document,
            &plan,
            frame,
            None,
            &mut pixels,
        );
        pixels
    }

    #[test]
    fn extracting_or_pasting_a_keyed_cel_keeps_its_pixels_after_escape_and_reopen() {
        use ugu_core::keys::Pose;
        for nested in [false, true] {
            for action in ["cut", "copy", "paste"] {
                let mut doc = Document::new([128, 128]);
                doc.background = ugu_core::ops::Rgba8([0; 4]);
                doc.pixel = true;
                let (tx, rx) = std::sync::mpsc::channel();
                let mut c = Canvas::new(doc, move |r| {
                    let _ = tx.send(r);
                });
                let cel = c.session().current_layer();
                let pivot = [64., 64.];
                let (folder, parent) = c.edit(|s| {
                    colored_rect(s, [52., 52.], [60., 58.], [220, 30, 10, 255]);
                    s.make_animation_folder().unwrap();
                    let inner = s.folder().unwrap();
                    s.set_pose(
                        inner,
                        Pose {
                            rotation: 90.,
                            scale: 2.,
                            offset: [4., 6.],
                            ..Pose::REST
                        },
                        pivot,
                    )
                    .unwrap();
                    let mut folder = inner;
                    let mut parent = None;
                    if nested {
                        s.set_pose(
                            cel,
                            Pose {
                                rotation: 90.,
                                offset: [3., 4.],
                                ..Pose::REST
                            },
                            pivot,
                        )
                        .unwrap();
                        s.select_layer(inner).unwrap();
                        s.make_animation_folder().unwrap();
                        folder = s.document().position(inner).unwrap().0.unwrap();
                        s.set_pose(
                            folder,
                            Pose {
                                flip: true,
                                offset: [2., 0.],
                                ..Pose::REST
                            },
                            pivot,
                        )
                        .unwrap();
                        s.select_layer(folder).unwrap();
                        s.add_group().unwrap();
                        parent = s.document().position(folder).unwrap().0;
                        s.set_pose(
                            parent.unwrap(),
                            Pose {
                                rotation: -90.,
                                offset: [1., 2.],
                                ..Pose::REST
                            },
                            pivot,
                        )
                        .unwrap();
                        s.select_layer(cel).unwrap();
                    }
                    let shown = s.layer_transform().unwrap();
                    s.begin_selection(
                        ugu_session::ShapeKind::Rectangle,
                        shown.apply([50., 50.]),
                        Combine::Replace,
                    );
                    s.end_selection(&Tools::default(), shown.apply([62., 60.]))
                        .unwrap();
                    (folder, parent)
                });
                let selection = c.session().selection().cloned().unwrap();
                let before = c.session().document().clone();
                let full = full_render(&c);
                assert!(full.data_as_u8_slice().iter().any(|&v| v != 0));
                if action == "paste" {
                    let (clip, _) = c.copy().unwrap();
                    c.paste(&clip);
                } else {
                    c.edit(|s| s.extract_selection(action == "cut")).unwrap();
                }
                let id = c.session().current_layer();
                let doc = c.session().document();
                assert_eq!(doc.position(folder), Some((parent, 0)));
                assert_eq!(doc.position(id), Some((parent, 1)));
                assert_eq!(c.session().selection(), Some(&selection));
                assert!(c.session().pending().is_some());
                settle(&mut c, &rx);
                assert!(c.display().data_as_u8_slice() == full.data_as_u8_slice());
                c.escape();
                assert!(c.session().pending().is_none());
                let placed = c.session().document().clone();
                let original = layer_render(&placed, cel, 0);
                assert_eq!(
                    original.data_as_u8_slice().iter().all(|&v| v == 0),
                    action == "cut"
                );
                let check = |doc: &Document| {
                    let mut out = Pixmap::new(128, 128);
                    for purpose in [Purpose::Display, Purpose::Export] {
                        ugu_render::document::DocumentRenderer::new(0)
                            .render(doc, 0, purpose, &mut out);
                        assert!(
                            out.data_as_u8_slice() == full.data_as_u8_slice(),
                            "{action} nested={nested} {purpose:?}"
                        );
                    }
                };
                check(&placed);
                // The pasted layer itself must carry the ink, not just the old cel.
                let mut alone = placed.clone();
                let hide =
                    ugu_core::command::update_layer(&alone, folder, |l| l.visible = false).unwrap();
                ugu_core::edit::commit(&mut alone, hide).unwrap();
                check(&alone);
                c.edit(Session::undo).unwrap();
                assert_eq!(c.session().current_layer(), cel);
                assert_eq!(c.session().selection(), Some(&selection));
                assert_eq!(c.session().document(), &before);
                check(c.session().document());
                c.edit(Session::redo).unwrap();
                assert_eq!(c.session().current_layer(), id);
                assert_eq!(c.session().selection(), Some(&selection));
                assert_eq!(c.session().document(), &placed);
                check(c.session().document());
                let bytes =
                    ugu_io::write::write(&placed, [3; 16], std::io::Cursor::new(Vec::new()))
                        .unwrap();
                let (reopened, _) = ugu_io::read::read(bytes).unwrap();
                check(&reopened);
            }
        }
    }

    mod cel_paste {
        use super::*;
        use ugu_core::keys::Pose;
        use ugu_core::ops::{Affine, Rgba8};
        use ugu_render::document::DocumentRenderer;

        fn document(edge: u32) -> Document {
            let mut doc = Document::new([edge; 2]);
            doc.pixel = true;
            doc.background = Rgba8([0; 4]);
            doc
        }

        fn render(doc: &Document, frame: i64, purpose: Purpose) -> Pixmap {
            let [w, h] = doc.canvas.map(|v| v as u16);
            let mut out = Pixmap::new(w, h);
            DocumentRenderer::new(0).render(doc, frame, purpose, &mut out);
            out
        }

        fn reopen(doc: &Document) -> Document {
            let bytes =
                ugu_io::write::write(doc, [3; 16], std::io::Cursor::new(Vec::new())).unwrap();
            ugu_io::read::read(bytes).unwrap().0
        }

        fn check(doc: &Document, frame: i64, expected: &Pixmap) {
            for purpose in [Purpose::Display, Purpose::Export] {
                let actual = render(doc, frame, purpose);
                assert!(
                    actual.data_as_u8_slice() == expected.data_as_u8_slice(),
                    "frame {frame} {purpose:?}"
                );
            }
        }

        fn count(image: &Pixmap) -> usize {
            image
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count()
        }

        fn on_canvas(
            doc: Document,
            edit: impl FnOnce(&mut Session),
        ) -> (Canvas, std::sync::mpsc::Receiver<Rendered>) {
            let (tx, rx) = std::sync::mpsc::channel();
            let mut c = Canvas::new(doc, move |r| {
                let _ = tx.send(r);
            });
            c.edit(edit);
            settle(&mut c, &rx);
            (c, rx)
        }

        fn move_eight(c: &mut Canvas) {
            c.begin_transform_drag([64.; 2]);
            c.drag_transform([72., 64.]);
            c.sync();
            c.interaction = Interaction::Idle;
            assert_eq!(
                c.session().pending().unwrap().transform,
                Affine::translation(8., 0.)
            );
        }

        fn cut_line(x: f64) -> (Canvas, std::sync::mpsc::Receiver<Rendered>) {
            on_canvas(document(128), |s| {
                colored_rect(s, [x, 56.], [x + 1., 72.], [255, 0, 0, 255]);
                let id = s.current_layer();
                s.add_group().unwrap();
                let parent = s.document().position(id).unwrap().0.unwrap();
                for (layer, scale) in [(parent, 2.), (id, 0.5)] {
                    s.set_pose(
                        layer,
                        Pose {
                            scale,
                            ..Pose::REST
                        },
                        [64.; 2],
                    )
                    .unwrap();
                }
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            })
        }

        fn moved_line(x: f64, duplicate: bool, warp: bool) {
            let (mut c, rx) = cut_line(x);
            let original = c.display().clone();
            assert_eq!(count(&original), 16);
            move_eight(&mut c);
            let moved = c.display().clone();
            assert_eq!(count(&moved), 16);
            if duplicate {
                c.set_duplicate(true);
            } else {
                c.begin_free_transform();
                if warp {
                    assert!(c.edit(|s| s.set_free_corner(0, [8.25, 0.])));
                }
            }
            let shown = c.display().clone();
            assert_eq!(count(&shown), if duplicate { 32 } else { 16 });
            for y in 56..72 {
                assert_eq!(shown.sample(x as u16 + 8, y).a, 255);
                assert_eq!(shown.sample(x as u16, y).a, if duplicate { 255 } else { 0 });
            }
            check(&c.session().settled_document().unwrap().unwrap(), 0, &shown);
            assert!(c.apply_transform());
            assert!(shown.data_as_u8_slice() == c.display().data_as_u8_slice());
            check(c.session().document(), 0, &shown);
            check(&reopen(c.session().document()), 0, &shown);
            c.edit(Session::undo).unwrap();
            settle(&mut c, &rx);
            check(c.session().document(), 0, &original);
            c.edit(Session::redo).unwrap();
            settle(&mut c, &rx);
            check(c.session().document(), 0, &shown);
        }

        #[test]
        fn free_move_preserves_even_column_inside_a_zoomed_group() {
            moved_line(60., false, false);
        }

        #[test]
        fn free_move_preserves_odd_column_inside_a_zoomed_group() {
            moved_line(61., false, false);
        }

        #[test]
        fn duplicate_preserves_both_columns_inside_a_zoomed_group() {
            moved_line(60., true, false);
        }

        #[test]
        fn perspective_move_does_not_downsample_before_group_zoom() {
            moved_line(60., false, true);
        }

        fn check_loop(doc: &Document, expected: &Document) {
            for f in 0..30 {
                check(doc, f, &render(expected, f, Purpose::Display));
            }
        }

        fn paste_into_zoomed_group(
            left: f64,
            right: f64,
            pose: Pose,
            pixel: bool,
            sample: [u16; 2],
            alpha: u8,
        ) {
            let mut source = document(128);
            source.pixel = pixel;
            let mut src = Session::new(source, false);
            colored_rect(&mut src, [left, 30.], [right, 40.], [255, 0, 0, 255]);
            src.make_animation_folder().unwrap();
            src.set_pose(src.folder().unwrap(), pose, [0.; 2]).unwrap();
            src.select_all().unwrap();
            let clip = src.copy().unwrap();
            let mut target = document(64);
            target.pixel = pixel;
            let (mut c, rx) = on_canvas(target, |s| {
                let layer = s.current_layer();
                s.add_group().unwrap();
                let parent = s.document().position(layer).unwrap().0.unwrap();
                s.set_pose(
                    parent,
                    Pose {
                        scale: 2.,
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
                s.paste(&clip).unwrap();
            });
            assert_eq!(c.display().sample(sample[0], sample[1]).a, alpha);
            assert!(
                !layer_ops(c.session().document(), c.session().current_layer())
                    .iter()
                    .any(|op| matches!(op, Op::TransformSelection { .. }))
            );
            if pose.scale == 0.5 {
                assert_eq!(count(c.display()), if left == 91. { 5 } else { 25 });
            }
            let [width, height] = pose
                .offset
                .map(|offset| (offset + 128. * pose.scale).ceil() as i32);
            assert_eq!(
                c.session().selection().unwrap().mask().bounds,
                [0, 0, width, height]
            );
            check(c.session().document(), 0, c.display());
            check_smaller_loop(&src, c.session());
            let settled = c.session().settled_document().unwrap().unwrap();
            assert!(c.apply_transform());
            assert_eq!(c.session().document(), &settled);
            check_loop(c.session().document(), &settled);
            c.edit(Session::undo).unwrap();
            settle(&mut c, &rx);
            assert_eq!(count(c.display()), 0);
            c.edit(Session::redo).unwrap();
            settle(&mut c, &rx);
            check_loop(c.session().document(), &settled);
        }

        #[test]
        fn smaller_paste_samples_a_thin_line_only_once_before_group_zoom() {
            paste_into_zoomed_group(
                91.,
                92.,
                Pose {
                    scale: 0.5,
                    ..Pose::REST
                },
                true,
                [45, 15],
                255,
            );
        }

        #[test]
        fn smaller_paste_samples_a_rectangle_only_once_before_group_zoom() {
            paste_into_zoomed_group(
                90.,
                100.,
                Pose {
                    scale: 0.5,
                    ..Pose::REST
                },
                true,
                [45, 15],
                255,
            );
        }

        #[test]
        fn quarter_size_paste_keeps_nearest_sample_edges() {
            paste_into_zoomed_group(
                90.,
                100.,
                Pose {
                    scale: 0.25,
                    ..Pose::REST
                },
                true,
                [22, 7],
                255,
            );
        }

        #[test]
        fn fractional_paste_keeps_nearest_sample_edges() {
            paste_into_zoomed_group(
                90.,
                100.,
                Pose {
                    scale: 0.45,
                    offset: [0.7, 0.],
                    ..Pose::REST
                },
                true,
                [41, 13],
                255,
            );
        }

        #[test]
        fn fractional_paste_keeps_smooth_sample_edges() {
            paste_into_zoomed_group(
                90.,
                100.,
                Pose {
                    scale: 0.45,
                    offset: [0.7, 0.],
                    ..Pose::REST
                },
                false,
                [41, 13],
                128,
            );
        }

        #[test]
        fn smaller_paste_refuses_lossy_baking_of_widely_spaced_ink() {
            let mut src = Session::new(document(128), false);
            for x in [0., 124.] {
                colored_rect(&mut src, [x, x], [x + 4., x + 4.], [255, 0, 0, 255]);
            }
            src.make_animation_folder().unwrap();
            src.set_pose(
                src.folder().unwrap(),
                Pose {
                    scale: 0.5,
                    ..Pose::REST
                },
                [0.; 2],
            )
            .unwrap();
            src.select_all().unwrap();
            refused_on_small_canvas(&mut src);
        }

        fn duplicate_ink(
            pixel: bool,
            setup: impl FnOnce(&mut Session),
            verify: impl Fn(&Pixmap),
        ) -> Document {
            let mut doc = document(128);
            doc.pixel = pixel;
            let (mut c, rx) = on_canvas(doc, |s| {
                setup(s);
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            });
            let original = c.display().clone();
            assert!(c.edit(|s| s.set_transform(Affine::translation(8., 0.))));
            c.set_duplicate(true);
            let preview = c.display().clone();
            verify(&preview);
            assert!(c.session().pending_pixel_move().unwrap().bake.is_none());
            assert_eq!(count(&preview), 2 * count(&original));
            let settled = c.session().settled_document().unwrap().unwrap();
            check(&settled, 0, &preview);
            assert!(c.apply_transform());
            check(c.session().document(), 0, &preview);
            let saved = reopen(c.session().document());
            check(&saved, 0, &preview);
            c.edit(Session::undo).unwrap();
            settle(&mut c, &rx);
            check(c.session().document(), 0, &original);
            c.edit(Session::redo).unwrap();
            settle(&mut c, &rx);
            check(c.session().document(), 0, &preview);
            check_loop(&saved, &settled);
            check_loop(c.session().document(), &settled);
            saved
        }

        #[test]
        fn unsafe_duplicate_pins_are_refused_without_touching_the_original() {
            for (parent_scale, offset) in [(0.5, 0.), (1., 0.7)] {
                let (mut c, _rx) = on_canvas(document(128), |s| {
                    colored_rect(s, [120., 56.], [124., 72.], [255, 0, 0, 255]);
                    let id = s.current_layer();
                    s.add_group().unwrap();
                    let parent = s.document().position(id).unwrap().0.unwrap();
                    s.set_pose(
                        parent,
                        Pose {
                            scale: parent_scale,
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                    s.set_pose(
                        id,
                        Pose {
                            scale: 0.5,
                            offset: [offset, 0.],
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                    s.select_all().unwrap();
                    s.extract_selection(true).unwrap();
                });
                let before = c.session().document().clone();
                let selection = c.session().selection().cloned();
                let steps = c.session().undo_labels().len();
                let original = c.display().clone();
                c.edit(|s| s.set_transform(Affine::translation(8., 0.)));
                c.set_duplicate(true);
                assert!(c.session().settled_document().is_err());
                assert!(!c.apply_transform());
                assert_eq!(c.session().document(), &before);
                assert_eq!(c.session().selection(), selection.as_ref());
                assert_eq!(c.session().undo_labels().len(), steps);
                c.escape();
                assert!(c.display().data_as_u8_slice() == original.data_as_u8_slice());
            }
        }

        #[test]
        fn duplicate_inside_two_shrinking_layers_samples_once() {
            duplicate_ink(
                true,
                |s| {
                    colored_rect(s, [90., 30.], [91., 40.], [255, 0, 0, 255]);
                    let id = s.current_layer();
                    s.add_group().unwrap();
                    let parent = s.document().position(id).unwrap().0.unwrap();
                    for layer in [id, parent] {
                        s.set_pose(
                            layer,
                            Pose {
                                scale: 0.5,
                                ..Pose::REST
                            },
                            [0.; 2],
                        )
                        .unwrap();
                    }
                },
                |shown| {
                    assert_eq!(count(shown), 6);
                    for y in 7..10 {
                        for x in [22, 30] {
                            assert_eq!(shown.sample(x, y).a, 255);
                        }
                    }
                },
            );
        }

        #[test]
        fn duplicate_keeps_lines_that_the_parent_will_magnify() {
            let saved = duplicate_ink(
                true,
                |s| {
                    for x in [60., 75.] {
                        colored_rect(s, [x, 56.], [x + 1., 72.], [255, 0, 0, 255]);
                    }
                    let id = s.current_layer();
                    s.add_group().unwrap();
                    let parent = s.document().position(id).unwrap().0.unwrap();
                    s.set_pose(
                        id,
                        Pose {
                            scale: 0.5,
                            ..Pose::REST
                        },
                        [64.; 2],
                    )
                    .unwrap();
                    for (f, scale) in [(0, 1.), (8, 2.)] {
                        s.set_frame(f).unwrap();
                        s.set_pose(
                            parent,
                            Pose {
                                scale,
                                ..Pose::REST
                            },
                            [64.; 2],
                        )
                        .unwrap();
                    }
                    s.set_frame(0).unwrap();
                },
                |shown| {
                    for x in [69, 77] {
                        assert_eq!(shown.sample(x, 60).a, 255);
                    }
                },
            );
            let eight = render(&saved, 8, Purpose::Display);
            for x in [60, 75, 76, 91] {
                assert_eq!(eight.sample(x, 56).a, 255, "column {x}");
            }
            assert_eq!(count(&eight), 64);
        }

        #[test]
        fn duplicate_preserves_subpixel_alpha_on_both_copies() {
            duplicate_ink(
                false,
                |s| {
                    colored_rect(s, [90., 30.], [100., 40.], [255, 0, 0, 255]);
                    s.make_animation_folder().unwrap();
                    s.set_pose(
                        s.folder().unwrap(),
                        Pose {
                            scale: 0.5,
                            offset: [0.7, 0.],
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                },
                |shown| {
                    for x in [45, 53] {
                        assert_eq!(shown.sample(x, 15).a, 26);
                    }
                },
            );
        }

        fn moving_pair(s: &mut Session, start: f64, shift: f64) {
            for x in [100., 120.] {
                colored_rect(s, [x, 56.], [x + 4., 72.], [255, 0, 0, 255]);
            }
            let id = s.current_layer();
            s.make_animation_folder().unwrap();
            for (f, x) in [(0, start), (8, -48.)] {
                s.set_frame(f).unwrap();
                s.set_pose(
                    id,
                    Pose {
                        offset: [x + shift, 0.],
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
            }
            s.set_frame(0).unwrap();
        }

        fn drag_pair(start: f64) -> (Canvas, std::sync::mpsc::Receiver<Rendered>) {
            let (mut c, rx) = on_canvas(document(128), |s| {
                moving_pair(s, start, 0.);
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            });
            move_eight(&mut c);
            (c, rx)
        }

        fn check_pair(start: f64, free: bool) {
            let (mut c, _rx) = drag_pair(start);
            if free {
                c.begin_free_transform();
            }
            let mut expected = Session::new(document(128), false);
            moving_pair(&mut expected, start, 8.);
            check(expected.document(), 0, c.display());
            let settled = c.session().settled_document().unwrap().unwrap();
            assert!(c.apply_transform());
            let doc = c.session().document();
            let eight = render(doc, 8, Purpose::Display);
            assert_eq!(count(&eight), 128);
            assert_eq!(eight.sample(80, 60).a, 255);
            check_loop(&settled, expected.document());
            check_loop(doc, expected.document());
            check_loop(&reopen(doc), expected.document());
        }

        #[test]
        fn identity_first_key_does_not_clip_later_frames_of_a_paste() {
            check_pair(0., false);
        }

        #[test]
        fn affine_free_move_does_not_clip_later_frames_of_a_paste() {
            check_pair(4., true);
        }

        #[test]
        fn duplicate_rejects_clipping_that_is_only_visible_on_later_frames() {
            let (mut c, _rx) = drag_pair(4.);
            let before = c.session().document().clone();
            let state = c.session().state();
            let selection = c.session().selection().cloned();
            let steps = c.session().undo_labels().len();
            c.set_duplicate(true);
            assert!(c.session().settled_document().is_err());
            assert!(!c.apply_transform());
            assert!(c.session().pending().is_some());
            assert_eq!(c.session().document(), &before);
            assert_eq!(c.session().selection(), selection.as_ref());
            assert_eq!(c.session().state(), state);
            assert_eq!(c.session().undo_labels().len(), steps);
        }

        fn check_identity(c: &mut Canvas, before: &Pixmap) {
            assert!(before.data_as_u8_slice() == c.display().data_as_u8_slice());
            check(&c.session().settled_document().unwrap().unwrap(), 0, before);
            let state = c.session().state();
            assert!(c.apply_transform());
            assert_eq!(c.session().state(), state);
            check(c.session().document(), 0, before);
        }

        #[test]
        fn identity_free_transform_keeps_a_thin_column() {
            let (mut c, _rx) = cut_line(60.);
            let original = c.display().clone();
            c.begin_free_transform();
            assert_eq!(count(c.display()), 16);
            let base = c.session().pending().unwrap().base_corners();
            let translated = base.map(|[x, y]| [x + 8., y]);
            assert!(c.edit(|s| s.set_free_corners(translated)));
            assert_eq!(c.display().sample(68, 60).a, 255);
            assert!(c.edit(|s| s.set_free_corners(base)));
            check_identity(&mut c, &original);
        }

        #[test]
        fn identity_duplicate_keeps_subpixel_alpha() {
            let mut doc = document(128);
            doc.pixel = false;
            let (mut c, _rx) = on_canvas(doc, |s| {
                colored_rect(s, [90., 30.], [100., 40.], [255, 0, 0, 255]);
                s.make_animation_folder().unwrap();
                s.set_pose(
                    s.folder().unwrap(),
                    Pose {
                        scale: 0.5,
                        offset: [0.7, 0.],
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            });
            let original = c.display().clone();
            assert_eq!(original.sample(45, 15).a, 26);
            c.set_duplicate(true);
            assert_eq!(c.display().sample(45, 15).a, 26);
            assert!(c.edit(|s| s.set_transform(Affine::translation(8., 0.))));
            assert!(c.tab.preview.is_some());
            assert!(c.edit(|s| s.set_transform(Affine::IDENTITY)));
            check_identity(&mut c, &original);
        }

        fn cut_fading_cel(at: i64, color: [u8; 4], cropped: bool) {
            let mut src = Session::new(document(128), false);
            if cropped {
                src.crop_canvas([0, 0], [129, 128]).unwrap();
            }
            colored_rect(&mut src, [90., 30.], [100., 40.], color);
            let id = src.current_layer();
            src.make_animation_folder().unwrap();
            src.update_layer(src.folder().unwrap(), "Fade", |l| {
                let LayerKind::Group(group) = &mut l.kind else {
                    unreachable!()
                };
                group.opacity = 0.5;
            })
            .unwrap();
            for (f, opacity) in if cropped {
                [(0, 0.6), (8, 0.6)]
            } else {
                [(0, 0.5), (8, 1.)]
            } {
                src.set_frame(f).unwrap();
                src.set_pose(
                    id,
                    Pose {
                        opacity,
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
            }
            let before = src.document();
            let (mut c, rx) = on_canvas(before.clone(), |s| {
                s.set_frame(at).unwrap();
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            });
            let settled = c.session().settled_document().unwrap().unwrap();
            let points: &[(i64, u8)] = if cropped {
                &[(0, 30), (16, 30)]
            } else if color[0] == 127 || color[3] == 127 {
                &[(9, 62), (16, 52)]
            } else {
                &[(16, 105), (17, 102), (26, 76), (27, 73)]
            };
            for &(frame, red) in points {
                for doc in [before, &settled] {
                    let p = render(doc, frame, Purpose::Display).sample(90, 30);
                    assert_eq!(p.r, red, "frame {frame}");
                    if color[3] < 255 {
                        assert_eq!(p.a, red);
                    }
                }
            }
            check(before, at, c.display());
            check_loop(&settled, before);
            assert!(c.apply_transform());
            check_loop(c.session().document(), before);
            check_loop(&reopen(c.session().document()), before);
            c.edit(Session::undo).unwrap();
            settle(&mut c, &rx);
            check_loop(c.session().document(), before);
            c.edit(Session::redo).unwrap();
            settle(&mut c, &rx);
            check_loop(c.session().document(), before);
        }

        #[test]
        fn cut_keeps_group_and_key_quantization_at_frame_zero() {
            cut_fading_cel(0, [255, 0, 0, 255], false);
        }

        #[test]
        fn cut_keeps_group_and_key_quantization_between_keys() {
            cut_fading_cel(16, [255, 0, 0, 255], false);
        }

        #[test]
        fn group_fades_after_translucent_cel_alpha() {
            cut_fading_cel(0, [255, 0, 0, 127], false);
        }

        #[test]
        fn group_fades_after_dark_cel_channels() {
            cut_fading_cel(0, [127, 0, 0, 255], false);
        }

        #[test]
        fn group_fades_after_cropped_cel_alpha() {
            cut_fading_cel(0, [255, 0, 0, 100], true);
        }

        #[test]
        fn adding_a_key_to_a_dragged_paste_keeps_the_preview() {
            // The paste has a key at zero. Add the next key before
            // pressing Enter to commit its new position.
            let (mut c, rx) = edge_with(true, |s| s.set_frame(1).unwrap());
            let id = c.session().current_layer();
            assert!(c.session().key_here(id).is_none());
            move_eight(&mut c);
            let expected = c.display().clone();
            assert_eq!(expected.sample(100, 60).a, 255);
            c.toggle_key();
            settle(&mut c, &rx);
            assert!(c.session().pending().is_none());
            assert!(c.session().key_here(id).is_some());
            check(c.session().document(), 1, &expected);
            check(&reopen(c.session().document()), 1, &expected);
            assert!(c.edit(Session::undo).unwrap());
            assert!(c.session().key_here(id).is_none());
            check(c.session().document(), 1, &expected);
            assert!(c.edit(Session::redo).unwrap());
            check(c.session().document(), 1, &expected);
        }

        fn near_edge() -> (Canvas, std::sync::mpsc::Receiver<Rendered>) {
            edge_with(true, |_| {})
        }

        fn edge_with(
            pixel: bool,
            setup: impl FnOnce(&mut Session),
        ) -> (Canvas, std::sync::mpsc::Receiver<Rendered>) {
            let mut doc = document(128);
            doc.pixel = pixel;
            on_canvas(doc, |s| {
                colored_rect(s, [120., 56.], [124., 72.], [255, 0, 0, 255]);
                setup(s);
                s.make_animation_folder().unwrap();
                s.set_pose(
                    s.folder().unwrap(),
                    Pose {
                        scale: 0.5,
                        ..Pose::REST
                    },
                    [64.; 2],
                )
                .unwrap();
                s.select_all().unwrap();
                s.extract_selection(true).unwrap();
            })
        }

        fn drag_right(c: &mut Canvas) {
            c.begin_transform_drag([64., 64.]);
            c.drag_transform([72., 64.]);
            c.sync();
            assert_eq!(c.display().sample(100, 60).a, 255);
        }

        #[test]
        fn enter_during_drag_commits_the_preview_but_escape_restores_the_base() {
            let (mut c, _rx) = near_edge();
            drag_right(&mut c);
            c.escape();
            assert_eq!(c.display().sample(92, 60).a, 255);
            drag_right(&mut c);
            let expected = c.display().clone();
            assert!(c.apply_transform());
            assert_eq!(c.display().sample(100, 60).a, 255);
            assert_eq!(c.display().sample(92, 60).a, 0);
            check(c.session().document(), 0, &expected);
            check(&reopen(c.session().document()), 0, &expected);
        }

        fn switch_at_edge(mode: &str, pixels: usize) {
            for cancel in [true, false] {
                let (mut c, rx) = near_edge();
                let original = c.display().clone();
                drag_right(&mut c);
                c.interaction = Interaction::Idle;
                match mode {
                    "free" => c.begin_free_transform(),
                    "stretch" => assert!(c.edit(|s| {
                        s.set_transform(
                            Affine::translation(8., 0.)
                                .then(Affine::scaling_about([1., 1.25], [64.; 2])),
                        )
                    })),
                    _ => {
                        c.set_duplicate(true);
                        assert_eq!(count(c.display()), 32);
                        if mode == "toggle" {
                            c.set_duplicate(false);
                        }
                        if mode == "free copy" {
                            c.begin_free_transform();
                        }
                    }
                }
                let preview = c.display().clone();
                assert_eq!(count(&preview), pixels, "{mode}");
                assert_eq!(preview.sample(100, 60).a, 255);
                check(
                    &c.session().settled_document().unwrap().unwrap(),
                    0,
                    &preview,
                );
                if cancel {
                    c.escape();
                    assert!(original.data_as_u8_slice() == c.display().data_as_u8_slice());
                } else {
                    assert!(c.apply_transform());
                    assert!(preview.data_as_u8_slice() == c.display().data_as_u8_slice());
                    check(c.session().document(), 0, &preview);
                    check(&reopen(c.session().document()), 0, &preview);
                    c.edit(Session::undo).unwrap();
                    settle(&mut c, &rx);
                    assert!(original.data_as_u8_slice() == c.display().data_as_u8_slice());
                }
            }
        }

        #[test]
        fn free_drag_outside_the_local_canvas() {
            switch_at_edge("free", 16);
        }

        #[test]
        fn stretch_drag_outside_the_local_canvas() {
            switch_at_edge("stretch", 20);
        }

        #[test]
        fn duplicate_drag_outside_the_local_canvas() {
            switch_at_edge("copy", 32);
            switch_at_edge("free copy", 32);
            switch_at_edge("toggle", 16);
        }

        #[test]
        fn still_move_enter_keeps_the_current_preview() {
            let (mut c, _rx) = near_edge();
            c.begin_still_move_drag([64., 64.]);
            c.drag_still_move([72., 64.]);
            c.sync();
            let expected = c.display().clone();
            assert_eq!(expected.sample(100, 60).a, 255);
            assert!(c.apply_pending());
            assert!(matches!(c.interaction, Interaction::Idle));
            check(c.session().document(), 0, &expected);
        }

        #[test]
        fn duplicate_resamples_on_sampling_change_and_refuses_a_lossy_pin() {
            use ugu_core::ops::Sampling;
            let (mut c, _rx) = edge_with(false, |s| {
                s.set_pose(
                    s.current_layer(),
                    Pose {
                        offset: [0.7, 0.],
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
            });
            let original = c.display().clone();
            c.edit(|s| s.set_transform(Affine::translation(8., 0.)));
            c.set_duplicate(true);
            c.begin_free_transform();
            assert!(c.session().settled_document().is_err());
            assert!(!c.apply_transform());
            // Moving inward instead does not clip or require a pin.
            let base = c.session().pending().unwrap().base_corners();
            assert!(c.edit(|s| s.set_free_corners(base.map(|[x, y]| [x - 7.3, y]))));
            let mut first = None;
            for sampling in [Sampling::Nearest, Sampling::Smooth, Sampling::Nearest] {
                c.set_transform_sampling(sampling);
                let shown = c.display();
                check(&c.session().settled_document().unwrap().unwrap(), 0, shown);
                if let Some(ref bytes) = first {
                    assert_eq!(
                        bytes == shown.data_as_u8_slice(),
                        sampling == Sampling::Nearest
                    );
                } else {
                    first = Some(shown.data_as_u8_slice().to_vec());
                }
            }
            c.escape();
            assert!(original.data_as_u8_slice() == c.display().data_as_u8_slice());
        }

        #[test]
        fn animated_geometry_refuses_a_clipped_pixel_move_without_losing_the_pending_edit() {
            for free in [true, false] {
                let (mut c, _rx) = edge_with(true, |s| {
                    let id = s.current_layer();
                    s.set_pose(id, Pose::REST, [0.; 2]).unwrap();
                    s.set_frame(8).unwrap();
                    s.set_pose(
                        id,
                        Pose {
                            offset: [-8., 0.],
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                    s.set_frame(0).unwrap();
                });
                let original = c.display().clone();
                let before = c.session().document().clone();
                let state = c.session().state();
                let steps = c.session().undo_labels().len();
                let selection = c.session().selection().cloned();
                drag_right(&mut c);
                c.interaction = Interaction::Idle;
                if free {
                    c.begin_free_transform();
                    assert!(c.edit(|s| s.set_free_corner(0, [40.25, 32.])));
                } else {
                    c.set_duplicate(true);
                }
                assert!(c.session().settled_document().is_err());
                assert!(!c.apply_transform());
                assert_eq!(c.session().state(), state);
                assert_eq!(c.session().undo_labels().len(), steps);
                assert_eq!(c.session().document(), &before);
                assert_eq!(c.session().selection(), selection.as_ref());
                assert!(c.session().pending().is_some());
                c.escape();
                assert!(original.data_as_u8_slice() == c.display().data_as_u8_slice());
            }
        }

        #[test]
        fn parent_space_free_move_retains_opacity_keys_over_the_loop() {
            let (mut c, _rx) = edge_with(true, |s| {
                let id = s.current_layer();
                for (frame, opacity) in [(0, 1.), (8, 0.5)] {
                    s.set_frame(frame).unwrap();
                    s.set_pose(
                        id,
                        Pose {
                            opacity,
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                }
                s.set_ease(id, 0, ugu_core::keys::Ease::Smooth).unwrap();
                s.set_frame(0).unwrap();
            });
            drag_right(&mut c);
            c.interaction = Interaction::Idle;
            let expected = c.session().settled_document().unwrap().unwrap();
            c.begin_free_transform();
            assert!(c.apply_transform());
            let doc = c.session().document();
            let saved = reopen(doc);
            for f in 0..30 {
                let frame = render(&expected, f, Purpose::Display);
                check(doc, f, &frame);
                check(&saved, f, &frame);
            }
        }

        fn small_source() -> Session {
            let mut s = Session::new(document(128), false);
            colored_rect(&mut s, [90., 30.], [100., 40.], [255, 0, 0, 255]);
            s
        }

        fn refused_on_small_canvas(src: &mut Session) {
            let mut dst = Session::new(document(64), false);
            dst.select_all().unwrap();
            let before = dst.document().clone();
            let selection = dst.selection().cloned();
            let state = dst.state();
            let steps = dst.undo_labels().len();
            assert!(dst.paste(&src.copy().unwrap()).is_err());
            assert_eq!(dst.document(), &before);
            assert_eq!(dst.selection(), selection.as_ref());
            assert_eq!(dst.state(), state);
            assert_eq!(dst.undo_labels().len(), steps);
            assert!(dst.pending().is_none());
        }

        #[test]
        fn a_smaller_canvas_checks_own_keys_and_equal_parent_placements() {
            for same in [false, true] {
                let mut src = small_source();
                let mut dst = Session::new(document(64), false);
                let half = Pose {
                    scale: 0.5,
                    ..Pose::REST
                };
                let id = if same {
                    src.make_animation_folder().unwrap();
                    let layer = dst.current_layer();
                    dst.add_group().unwrap();
                    let parent = dst.document().position(layer).unwrap().0.unwrap();
                    dst.set_pose(parent, half, [0.; 2]).unwrap();
                    src.folder().unwrap()
                } else {
                    src.current_layer()
                };
                src.set_pose(id, half, [0.; 2]).unwrap();
                src.select_all().unwrap();
                dst.paste(&src.copy().unwrap()).unwrap();
                let placed = render(dst.document(), 0, Purpose::Display);
                assert_eq!(count(&placed), 25, "same parent: {same}");
                assert_eq!(placed.sample(45, 15).a, 255);
                assert!(dst.selection().unwrap().covers_canvas());
                check(&reopen(dst.document()), 0, &placed);
            }
        }

        #[test]
        fn a_smaller_canvas_centers_an_offscreen_untransformed_selection() {
            let mut src = small_source();
            src.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [90., 30.],
                Combine::Replace,
            );
            src.end_selection(&Tools::default(), [100., 40.]).unwrap();
            let mut dst = Session::new(document(64), false);
            let before = dst.document().clone();
            dst.paste(&src.copy().unwrap()).unwrap();
            assert_eq!(dst.selection().unwrap().mask().bounds, [27, 27, 10, 10]);
            let placed = render(dst.document(), 0, Purpose::Display);
            assert_eq!(count(&placed), 100);
            assert_eq!(placed.sample(27, 27).a, 255);
            dst.apply_transform().unwrap();
            check(&reopen(dst.document()), 0, &placed);
            assert!(dst.undo().unwrap());
            assert_eq!(dst.document(), &before);
            assert!(dst.redo().unwrap());
            check(dst.document(), 0, &placed);
        }

        fn check_smaller_loop(src: &Session, dst: &Session) {
            let reopened = reopen(dst.document());
            for frame in 0..30 {
                let full = render(src.document(), frame, Purpose::Display);
                let expected = render(dst.document(), frame, Purpose::Display);
                for (a, b) in full
                    .data_as_u8_slice()
                    .chunks(128 * 4)
                    .zip(expected.data_as_u8_slice().chunks(64 * 4))
                {
                    assert!(&a[..b.len()] == b, "frame {frame}");
                }
                check(&reopened, frame, &expected);
            }
        }

        #[test]
        fn sliding_the_crop_keeps_the_opacity_curve() {
            let mut src = small_source();
            let layer = src.current_layer();
            src.make_animation_folder().unwrap();
            src.set_pose(
                src.folder().unwrap(),
                Pose {
                    scale: 0.5,
                    ..Pose::REST
                },
                [0.; 2],
            )
            .unwrap();
            for (frame, opacity) in [(0, 0.5), (8, 1.)] {
                src.set_frame(frame).unwrap();
                src.set_pose(
                    layer,
                    Pose {
                        opacity,
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
            }
            src.set_ease(layer, 0, ugu_core::keys::Ease::Smooth)
                .unwrap();
            src.set_frame(0).unwrap();
            src.select_all().unwrap();
            let mut dst = Session::new(document(64), false);
            dst.paste(&src.copy().unwrap()).unwrap();
            let keys = dst.document().layer(dst.current_layer()).unwrap().keys();
            let original = src.document().layer(layer).unwrap().keys();
            assert_eq!(keys.keys.len(), original.keys.len());
            for (a, b) in keys.keys.iter().zip(&original.keys) {
                assert_eq!(
                    (a.frame, a.ease, a.pose.opacity),
                    (b.frame, b.ease, b.pose.opacity)
                );
            }
            assert!(
                !layer_ops(dst.document(), dst.current_layer())
                    .iter()
                    .any(|op| matches!(op, Op::TransformSelection { .. }))
            );
            assert_eq!(
                render(dst.document(), 0, Purpose::Display).sample(45, 15).a,
                128
            );
            assert_eq!(
                render(dst.document(), 8, Purpose::Display).sample(45, 15).a,
                255
            );
            check_smaller_loop(&src, &dst);
        }

        #[test]
        fn a_smaller_crop_must_fit_the_entire_motion() {
            for fits in [false, true] {
                let mut src = Session::new(document(128), false);
                let layer = src.current_layer();
                // At x=76 only the union, not frame 0's crop, reaches x=84.
                let x = if fits { 76. } else { 90. };
                for left in [20., x] {
                    colored_rect(&mut src, [left, 32.], [left + 8., 40.], [255, 0, 0, 255]);
                }
                src.make_animation_folder().unwrap();
                let shifted = |x| Pose {
                    offset: [x, 0.],
                    ..Pose::REST
                };
                src.set_pose(src.folder().unwrap(), shifted(-8.), [0.; 2])
                    .unwrap();
                src.set_pose(layer, Pose::REST, [0.; 2]).unwrap();
                src.set_frame(8).unwrap();
                src.set_pose(layer, shifted(-48.), [0.; 2]).unwrap();
                src.set_frame(0).unwrap();
                src.begin_selection(
                    ugu_session::ShapeKind::Rectangle,
                    [12., 32.],
                    Combine::Replace,
                );
                src.end_selection(&Tools::default(), [x, 40.]).unwrap();
                if fits {
                    let mut dst = Session::new(document(64), false);
                    dst.paste(&src.copy().unwrap()).unwrap();
                    check_smaller_loop(&src, &dst);
                } else {
                    refused_on_small_canvas(&mut src);
                }
            }
        }

        #[test]
        fn a_reused_group_id_is_not_a_shared_ancestor() {
            for replace in [false, true] {
                let mut s = small_source();
                let id = s.current_layer();
                s.add_group().unwrap();
                let parent = s.document().position(id).unwrap().0.unwrap();
                s.update_layer(parent, "Fade", |layer| {
                    let ugu_core::document::LayerKind::Group(g) = &mut layer.kind else {
                        unreachable!()
                    };
                    g.opacity = 0.5;
                })
                .unwrap();
                s.select_all().unwrap();
                let clip = s.copy().unwrap();
                s.select_layer(parent).unwrap();
                s.ungroup().unwrap();
                if !replace {
                    s.undo().unwrap();
                }
                s.select_layer(id).unwrap();
                s.update_layer(id, "Hide", |l| l.visible = false).unwrap();
                if replace {
                    s.add_group().unwrap();
                    s.undo().unwrap();
                    s.redo().unwrap();
                }
                assert_eq!(s.document().position(id).unwrap().0, Some(parent));
                s.paste(&clip).unwrap();
                let shown = render(s.document(), 0, Purpose::Display);
                assert_eq!(shown.sample(90, 30).a, 128, "replace={replace}");
                s.cancel_transform();
                s.undo().unwrap();
                assert_eq!(count(&render(s.document(), 0, Purpose::Display)), 0);
                s.redo().unwrap();
                check(s.document(), 0, &shown);
                check(&reopen(s.document()), 0, &shown);
            }
        }

        #[test]
        fn dragging_a_paste_preserves_ink_beyond_the_local_canvas() {
            for cancel in [true, false] {
                let (mut c, rx) = near_edge();
                let before = c.display().clone();
                assert_eq!(count(&before), 16);
                let mut expected = Session::new(document(128), false);
                colored_rect(&mut expected, [100., 60.], [102., 68.], [255, 0, 0, 255]);
                let moved = render(expected.document(), 0, Purpose::Display);
                c.begin_transform_drag([64., 64.]);
                c.drag_transform([72., 64.]);
                c.sync();
                c.interaction = Interaction::Idle;
                assert_eq!(count(c.display()), 16);
                assert!(c.display().data_as_u8_slice() == moved.data_as_u8_slice());
                check(&c.session().settled_document().unwrap().unwrap(), 0, &moved);
                if cancel {
                    c.escape();
                    assert!(c.display().data_as_u8_slice() == before.data_as_u8_slice());
                    continue;
                }
                assert!(c.apply_transform());
                assert_eq!(c.tab.split.as_ref().unwrap().0, c.key());
                assert!(c.display().data_as_u8_slice() == moved.data_as_u8_slice());
                check(c.session().document(), 0, &moved);
                check(&reopen(c.session().document()), 0, &moved);
                c.edit(Session::undo).unwrap();
                settle(&mut c, &rx);
                assert!(c.display().data_as_u8_slice() == before.data_as_u8_slice());
                c.edit(Session::redo).unwrap();
                settle(&mut c, &rx);
                assert!(c.display().data_as_u8_slice() == moved.data_as_u8_slice());
            }
        }

        #[test]
        fn placement_switches_back_to_pixel_transforms_without_stale_ink() {
            for mode in ["stretch", "free", "duplicate"] {
                let (mut c, _rx) = near_edge();
                let before = c.display().clone();
                c.edit(|s| s.set_transform(Affine::translation(-12., 0.)));
                c.edit(|s| match mode {
                    "stretch" => {
                        assert!(s.set_transform(Affine::scaling_about([0.75, 1.], [64.; 2])))
                    }
                    "free" => {
                        s.begin_free_transform().unwrap();
                        assert!(s.set_free_corner(0, [20.25, 32.]));
                    }
                    _ => s.set_keep_source(true),
                });
                let settled = c.session().settled_document().unwrap().unwrap();
                check(&settled, 0, c.display());
                assert!(matches!(
                    layer_ops(&settled, c.session().current_layer()).last(),
                    Some(
                        ugu_core::ops::Op::TransformSelection { .. }
                            | ugu_core::ops::Op::FreeTransform { .. }
                    )
                ));
                if mode != "free" {
                    c.edit(|s| {
                        s.set_keep_source(false);
                        s.set_transform(Affine::translation(8., 0.));
                    });
                    assert_eq!(count(c.display()), 16);
                    check(
                        &c.session().settled_document().unwrap().unwrap(),
                        0,
                        c.display(),
                    );
                }
                c.escape();
                assert!(c.display().data_as_u8_slice() == before.data_as_u8_slice());
            }
        }

        #[test]
        fn scaled_paste_preserves_outline_pixels_and_selection_extent() {
            for scale in [0.5, 0.25] {
                let mut src = small_source();
                src.update_layer(src.current_layer(), "Outline", |l| {
                    if let LayerKind::Paint(p) = &mut l.kind {
                        p.outline = Some(ugu_core::ops::Outline {
                            width: 10.,
                            color: Rgba8([0, 0, 255, 255]),
                        })
                    }
                })
                .unwrap();
                src.make_animation_folder().unwrap();
                src.set_pose(
                    src.folder().unwrap(),
                    Pose {
                        scale,
                        ..Pose::REST
                    },
                    [0.; 2],
                )
                .unwrap();
                src.select_all().unwrap();
                let mut dst = Session::new(document(64), false);
                dst.paste(&src.copy().unwrap()).unwrap();
                let expected = render(src.document(), 0, Purpose::Display);
                let got = render(dst.document(), 0, Purpose::Display);
                for (a, b) in expected
                    .data_as_u8_slice()
                    .as_chunks::<{ 128 * 4 }>()
                    .0
                    .iter()
                    .zip(got.data_as_u8_slice().as_chunks::<{ 64 * 4 }>().0)
                {
                    assert!(a[..b.len()] == *b, "scale {scale}");
                }
                let edge = (128. * scale) as i32;
                assert_eq!(dst.selection().unwrap().mask().bounds, [0, 0, edge, edge]);
            }
        }

        #[test]
        fn a_full_selection_shrunk_onto_a_smaller_canvas_keeps_all_visible_pixels() {
            let mut src = Session::new(document(128), false);
            colored_rect(&mut src, [90., 30.], [100., 40.], [255, 0, 0, 255]);
            src.make_animation_folder().unwrap();
            src.set_pose(
                src.folder().unwrap(),
                Pose {
                    scale: 0.5,
                    ..Pose::REST
                },
                [0.; 2],
            )
            .unwrap();
            src.select_all().unwrap();
            let mut clip = (*src.copy().unwrap()).clone();
            let mut expected = Session::new(document(64), false);
            colored_rect(&mut expected, [45., 15.], [50., 20.], [255, 0, 0, 255]);
            let expected = render(expected.document(), 0, Purpose::Display);
            for shift in [0., 12., -12., 31., -31.] {
                let mut dst = Session::new(document(64), false);
                if shift != 0. {
                    let id = dst.current_layer();
                    dst.add_group().unwrap();
                    let parent = dst.document().position(id).unwrap().0.unwrap();
                    dst.set_pose(
                        parent,
                        Pose {
                            offset: [shift, 0.],
                            ..Pose::REST
                        },
                        [0.; 2],
                    )
                    .unwrap();
                }
                dst.paste(&clip).unwrap();
                assert_eq!(count(&render(dst.document(), 0, Purpose::Display)), 25);
                assert!(dst.selection().unwrap().covers_canvas());
                let reopened = reopen(dst.document());
                for f in 0..30 {
                    check(dst.document(), f, &expected);
                    check(&reopened, f, &expected);
                }
            }
            let mut dst = Session::new(document(64), false);
            let before = dst.document().clone();
            clip.ancestor_transform = Some(Affine::translation(128., 0.));
            assert!(dst.paste(&clip).is_err());
            assert_eq!(dst.document(), &before);
            assert!(dst.undo_labels().is_empty());
        }

        #[test]
        fn rotation_across_180_keeps_the_full_loop() {
            for at in [0, 4] {
                let mut s = Session::new(document(128), false);
                let cel = s.current_layer();
                colored_rect(&mut s, [72., 50.], [81., 69.], [255, 0, 0, 255]);
                s.make_animation_folder().unwrap();
                s.set_pose(
                    s.folder().unwrap(),
                    Pose {
                        rotation: 30.,
                        ..Pose::REST
                    },
                    [64.; 2],
                )
                .unwrap();
                for (frame, rotation, opacity) in [(0, 140., 0.5), (8, 160., 0.9)] {
                    s.set_frame(frame).unwrap();
                    s.set_pose(
                        cel,
                        Pose {
                            rotation,
                            opacity,
                            ..Pose::REST
                        },
                        [64.; 2],
                    )
                    .unwrap();
                }
                s.set_frame(at).unwrap();
                s.select_all().unwrap();
                let before = s.document().clone();
                s.extract_selection(true).unwrap();
                s.cancel_transform();
                let id = s.current_layer();
                let reopened = reopen(s.document());
                for frame in 0..30 {
                    let want = before.transform(cel, frame).unwrap();
                    let pixels = render(&before, frame.into(), Purpose::Display);
                    for doc in [s.document(), &reopened] {
                        let actual = doc.transform(id, frame).unwrap();
                        assert!(
                            actual
                                .0
                                .iter()
                                .zip(want.0)
                                .all(|(a, b)| (a - b).abs() < 1e-9),
                            "frame {frame}"
                        );
                        let keys = doc.layer(id).unwrap().keys();
                        assert_eq!(keys.keys.len(), 2);
                        assert_eq!(
                            keys.opacity(frame, 30),
                            before.layer(cel).unwrap().keys().opacity(frame, 30)
                        );
                        check(doc, frame.into(), &pixels);
                    }
                }
            }
        }

        #[test]
        fn only_removed_ancestors_contribute_to_pasted_opacity() {
            for mode in ["scaled", "opacity", "shared"] {
                let mut s = Session::new(document(128), false);
                let cel = s.current_layer();
                colored_rect(&mut s, [60., 56.], [61., 72.], [255, 0, 0, 255]);
                s.make_animation_folder().unwrap();
                let folder = s.folder().unwrap();
                if mode == "scaled" {
                    s.set_pose(
                        cel,
                        Pose {
                            scale: 2.,
                            ..Pose::REST
                        },
                        [64.; 2],
                    )
                    .unwrap();
                    s.set_pose(
                        folder,
                        Pose {
                            scale: 0.5,
                            opacity: 0.5,
                            ..Pose::REST
                        },
                        [64.; 2],
                    )
                    .unwrap();
                } else {
                    let group = if mode == "shared" {
                        s.select_layer(folder).unwrap();
                        s.add_group().unwrap();
                        s.select_layer(cel).unwrap();
                        s.document().position(folder).unwrap().0.unwrap()
                    } else {
                        folder
                    };
                    s.update_layer(group, "Fade", |l| {
                        let ugu_core::document::LayerKind::Group(g) = &mut l.kind else {
                            unreachable!()
                        };
                        g.opacity = 0.5;
                    })
                    .unwrap();
                }
                s.select_all().unwrap();
                let before = render(s.document(), 0, Purpose::Display);
                assert_eq!(before.sample(60, 56).a, 128);
                s.extract_selection(true).unwrap();
                s.cancel_transform();
                let after = render(s.document(), 0, Purpose::Display);
                assert_eq!(after.sample(60, 56).a, 128, "{mode}");
                check(s.document(), 0, &before);
                check(&reopen(s.document()), 0, &before);
            }
        }
    }

    fn check_cel_cut(
        c: &mut Canvas,
        renders: &std::sync::mpsc::Receiver<Rendered>,
        expected_pixels: Option<usize>,
    ) {
        let before = c.session().document().clone();
        let frame = c.session().frame();
        let full = full_render(c);
        let count = |image: &Pixmap| {
            image
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count()
        };
        assert!(count(&full) > 0);
        if let Some(n) = expected_pixels {
            assert_eq!(count(&full), n);
        }
        let check = |image: &Pixmap| {
            assert_eq!(count(image), count(&full));
            assert!(image.data_as_u8_slice() == full.data_as_u8_slice());
        };
        c.edit(|s| s.extract_selection(true)).unwrap();
        settle(c, renders);
        check(c.display());
        c.escape();
        assert!(c.session().pending().is_none());
        let placed = c.session().document().clone();
        let layer = placed.layer(c.session().current_layer()).unwrap();
        let ugu_core::document::LayerKind::Paint(paint) = &layer.kind else {
            panic!("pasted paint layer");
        };
        assert!(
            !paint
                .ops
                .iter()
                .any(|op| matches!(op, ugu_core::ops::Op::TransformSelection { .. }))
        );
        if expected_pixels.is_some() {
            assert!(layer.keys().is_empty());
        } else if frame != 0 {
            assert_eq!(layer.keys().keys.len(), 2);
            assert!(layer.keys().key(frame as u32).is_none());
            assert!((layer.keys().opacity(frame as u32, placed.frames) - 0.7).abs() < 1e-12);
        }
        let bytes =
            ugu_io::write::write(&placed, [3; 16], std::io::Cursor::new(Vec::new())).unwrap();
        let (reopened, _) = ugu_io::read::read(bytes).unwrap();
        for doc in [&placed, &reopened] {
            for purpose in [Purpose::Display, Purpose::Export] {
                let mut out = Pixmap::new(128, 128);
                ugu_render::document::DocumentRenderer::new(0)
                    .render(doc, frame, purpose, &mut out);
                check(&out);
            }
        }
        c.edit(Session::undo).unwrap();
        assert_eq!(c.session().document(), &before);
        check(&full_render(c));
        c.edit(Session::redo).unwrap();
        assert_eq!(c.session().document(), &placed);
        check(&full_render(c));
    }

    fn cut_one_pixel_line(x: f64) {
        use ugu_core::keys::Pose;
        let mut doc = Document::new([128, 128]);
        doc.pixel = true;
        doc.background = ugu_core::ops::Rgba8([0; 4]);
        let (tx, rx) = std::sync::mpsc::channel();
        let mut c = Canvas::new(doc, move |r| {
            let _ = tx.send(r);
        });
        c.edit(|s| {
            colored_rect(s, [x, 56.], [x + 1., 72.], [220, 30, 10, 255]);
            s.make_animation_folder().unwrap();
            for (id, scale) in [(s.current_layer(), 2.), (s.folder().unwrap(), 0.5)] {
                s.set_pose(
                    id,
                    Pose {
                        scale,
                        ..Pose::REST
                    },
                    [64.; 2],
                )
                .unwrap();
            }
            s.select_all().unwrap();
        });
        check_cel_cut(&mut c, &rx, Some(16));
    }

    #[test]
    fn cutting_a_cel_preserves_an_even_column_under_cancelling_scales() {
        cut_one_pixel_line(60.);
    }

    #[test]
    fn cutting_a_cel_preserves_an_odd_column_under_cancelling_scales() {
        cut_one_pixel_line(61.);
    }

    #[test]
    fn cutting_a_cel_composes_a_reflected_folder_at_and_between_keys() {
        use ugu_core::keys::Pose;
        for between in [false, true] {
            let mut doc = Document::new([128, 128]);
            doc.pixel = true;
            doc.background = ugu_core::ops::Rgba8([0; 4]);
            let (tx, rx) = std::sync::mpsc::channel();
            let mut c = Canvas::new(doc, move |r| {
                let _ = tx.send(r);
            });
            c.edit(|s| {
                let cel = s.current_layer();
                colored_rect(s, [50., 56.], [76., 69.], [220, 30, 10, 255]);
                s.make_animation_folder().unwrap();
                s.set_pose(
                    s.folder().unwrap(),
                    Pose {
                        offset: [6., -3.],
                        rotation: 45.,
                        scale: 0.7,
                        flip: true,
                        ..Pose::REST
                    },
                    [64.; 2],
                )
                .unwrap();
                let pose = Pose {
                    rotation: -150.,
                    scale: 1.25,
                    opacity: 0.5,
                    ..Pose::REST
                };
                s.set_pose(cel, pose, [60., 65.]).unwrap();
                if between {
                    // The reflected angles straddle the +/-180 degree wrap.
                    s.set_frame(8).unwrap();
                    s.set_pose(
                        cel,
                        Pose {
                            rotation: -110.,
                            opacity: 0.9,
                            ..pose
                        },
                        [60., 65.],
                    )
                    .unwrap();
                    s.set_frame(4).unwrap();
                }
                s.select_all().unwrap();
            });
            check_cel_cut(&mut c, &rx, None);
        }
    }

    #[test]
    fn cutting_a_rotated_and_scaled_cel_preserves_its_visible_pixels() {
        for scale in [1., 0.7] {
            let mut doc = Document::new([128, 128]);
            doc.pixel = true;
            doc.background = ugu_core::ops::Rgba8([0; 4]);
            let mut c = Canvas::new(doc, |_| {});
            let cel = c.session().current_layer();
            c.edit(|s| {
                colored_rect(s, [50., 56.], [76., 69.], [220, 30, 10, 255]);
                s.make_animation_folder().unwrap();
                let pose = ugu_core::keys::Pose {
                    rotation: 45.,
                    scale,
                    ..ugu_core::keys::Pose::REST
                };
                s.set_pose(s.folder().unwrap(), pose, [64., 64.]).unwrap();
                s.begin_selection(
                    ugu_session::ShapeKind::Rectangle,
                    [44., 44.],
                    Combine::Replace,
                );
                s.end_selection(&Tools::default(), [84., 84.]).unwrap();
            });
            let before = full_render(&c);
            assert!(before.data_as_u8_slice().iter().any(|&v| v != 0));
            c.edit(|s| s.extract_selection(true)).unwrap();
            c.escape();
            let doc = c.session().document();
            assert!(
                layer_render(doc, cel, 0)
                    .data_as_u8_slice()
                    .iter()
                    .all(|&v| v == 0)
            );
            assert!(
                full_render(&c).data_as_u8_slice() == before.data_as_u8_slice(),
                "scale={scale}"
            );
            let mut export = Pixmap::new(128, 128);
            ugu_render::document::DocumentRenderer::new(0).render(
                doc,
                0,
                Purpose::Export,
                &mut export,
            );
            assert!(
                export.data_as_u8_slice() == before.data_as_u8_slice(),
                "scale={scale}"
            );
        }
    }

    #[test]
    fn placing_an_image_beside_a_cel_centres_it_in_the_destination_parent() {
        let mut c = Canvas::new(Document::new([80, 60]), |_| {});
        let cel = c.session().current_layer();
        let parent = c.edit(|s| {
            s.make_animation_folder().unwrap();
            let folder = s.folder().unwrap();
            let shift = |x| ugu_core::keys::Pose {
                offset: [x, 0.],
                ..ugu_core::keys::Pose::REST
            };
            s.set_pose(folder, shift(-20.), [0.; 2]).unwrap();
            s.select_layer(folder).unwrap();
            s.add_group().unwrap();
            let parent = s.document().position(folder).unwrap().0.unwrap();
            s.set_pose(parent, shift(10.), [0.; 2]).unwrap();
            s.select_layer(cel).unwrap();
            parent
        });
        // A plain layer created from the cel is immediately drawable too.
        c.edit(|s| {
            s.add_layer().unwrap();
            colored_rect(s, [16., 16.], [22., 22.], [255, 0, 0, 255]);
            s.select_layer(cel).unwrap();
        });
        assert_eq!(full_render(&c).sample(19, 19).g, 0);
        let mut png = Vec::new();
        let size = [8, 4];
        ugu_io::image::encode_png(&[255, 0, 0, 255].repeat(32), size, &mut png).unwrap();
        c.place_image(
            ugu_io::import::asset_id(&png),
            ugu_core::store::Asset {
                size,
                png: png.into(),
            },
        );
        let s = c.session();
        assert_eq!(
            s.document().position(s.current_layer()),
            Some((Some(parent), 1))
        );
        assert_eq!(s.selection().unwrap().mask().bounds, [46, 28, 8, 4]);
        c.escape();
        let full = full_render(&c);
        for y in 0..60 {
            for x in 0..80 {
                let inside = ((46..54).contains(&x) && (28..32).contains(&y))
                    || ((16..22).contains(&x) && (16..22).contains(&y));
                assert_eq!(full.sample(x, y).g, if inside { 0 } else { 255 });
            }
        }
    }

    #[test]
    fn pasting_a_moved_cel_on_a_smaller_canvas_moves_before_cropping() {
        let mut c = Canvas::new(Document::new([120, 80]), |_| {});
        c.edit(|s| {
            colored_rect(s, [90., 30.], [100., 40.], [255, 0, 0, 255]);
            s.make_animation_folder().unwrap();
            let pose = ugu_core::keys::Pose {
                offset: [-80., 0.],
                ..ugu_core::keys::Pose::REST
            };
            s.set_pose(s.folder().unwrap(), pose, [0.; 2]).unwrap();
            s.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [10., 30.],
                Combine::Replace,
            );
            s.end_selection(&Tools::default(), [20., 40.]).unwrap();
        });
        let (clip, _) = c.copy().unwrap();
        for size in [[50, 60], [50, 100], [150, 100]] {
            c.replace(Document::new(size), false);
            c.paste(&clip);
            assert_eq!(
                c.session().selection().unwrap().mask().bounds,
                [10, 30, 10, 10]
            );
            c.escape();
            let full = full_render(&c);
            assert_eq!(full.sample(15, 35).g, 0);
            assert_eq!(full.sample(25, 35).g, 255);
        }
    }

    #[test]
    fn pasted_strokes_keep_moving_inside_the_selection_on_any_canvas() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([200, 120]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| ugu_session::InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point([10.0, 60.0], 0.0))
                .unwrap();
            for step in 1..=60 {
                let x = 10.0 + 3.0 * f64::from(step);
                session.extend_stroke(point(
                    [x, 60.0 + (x / 9.0).sin() * 20.0],
                    f64::from(step) * 4.0,
                ));
            }
            session.end_stroke(point([190.0, 60.0], 250.0)).unwrap();
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [50.0, 20.0],
                Combine::Replace,
            );
            session.extend_selection([120.0, 100.0]);
            session.end_selection(&tools, [120.0, 100.0]).unwrap();
        });
        settle(&mut canvas, &renders);
        let source = canvas.session().current_layer();
        let (clip, pixels) = canvas.copy().expect("copied");
        // Drawn later, as on the clipboard thread, from the copied state.
        canvas.delete_selected();
        let image = pixels.image();
        canvas.edit(Session::undo).unwrap();
        assert_eq!(image.size, [70, 80]);
        assert_eq!(image.straight.len(), 70 * 80 * 4);
        assert!(image.straight.chunks(4).any(|pixel| pixel[3] == 255));

        canvas.paste(&clip);
        let pasted = canvas.session().current_layer();
        assert_ne!(pasted, source);
        assert!(canvas.session().pending().is_some());
        canvas.apply_transform();
        let document = canvas.session().document();
        let inside = |x: usize, y: usize| (50..120).contains(&x) && (20..100).contains(&y);
        let mut frames = Vec::new();
        for frame in [0, 3] {
            let original = layer_render(document, source, frame);
            let copy = layer_render(document, pasted, frame);
            for (index, (a, b)) in original
                .data_as_u8_slice()
                .chunks(4)
                .zip(copy.data_as_u8_slice().chunks(4))
                .enumerate()
            {
                let (x, y) = (index % 200, index / 200);
                if inside(x, y) {
                    assert_eq!(a, b, "frame {frame} at {x}, {y}");
                } else {
                    assert_eq!(b, [0; 4], "frame {frame} outside at {x}, {y}");
                }
            }
            frames.push(copy);
        }
        assert_ne!(
            frames[0].data_as_u8_slice(),
            frames[1].data_as_u8_slice(),
            "the pasted strokes move"
        );

        // Into a larger document: the strokes stay where they were.
        canvas.replace(Document::new([300, 200]), false);
        canvas.paste(&clip);
        canvas.apply_transform();
        let document = canvas.session().document();
        assert!(document.validate().is_ok());
        let wider = layer_render(document, canvas.session().current_layer(), 0);
        let shown = |pixels: &Pixmap, width: usize| {
            pixels
                .data_as_u8_slice()
                .chunks(4)
                .enumerate()
                .filter(|(_, pixel)| pixel[3] > 0)
                .map(|(index, _)| (index % width, index / width))
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(&wider, 300), shown(&frames[0], 200));
    }

    fn press(x: f64, y: f64) -> PointerSample {
        PointerSample {
            position: [x, y],
            pressure: None,
            tilt: None,
            twist: None,
            buttons: ugu_platform::pointer::Buttons::empty(),
            in_contact: true,
            inverted: false,
            time: Ticks(0),
            frame_id: 0,
        }
    }

    #[test]
    fn the_ruler_tool_lays_a_line_where_dragged_and_moves_by_its_centre() {
        let (to_test, _renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        canvas.set_tool(Tool::Symmetry).unwrap();
        let revision = canvas.session().revision();
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let drag = |canvas: &mut super::Canvas, from: [f64; 2], to: [f64; 2]| {
            let begin = at(canvas, from[0], from[1]);
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
            let end = at(canvas, to[0], to[1]);
            canvas.apply(CanvasInput::Extend(end));
            canvas.apply(CanvasInput::End(end));
        };
        // A new line from where the drag starts, on a half pixel, towards
        // where it ends: to the right is 90° from upright.
        drag(&mut canvas, [30.2, 40.7], [70.0, 40.7]);
        let ruler = canvas.symmetry();
        assert!(ruler.on);
        assert_eq!(ruler.centre, [30.0, 40.5]);
        assert!((ruler.angle - 90.0).abs() < 0.1, "{}", ruler.angle);
        // From the centre it moves, keeping its angle.
        drag(&mut canvas, [30.0, 40.5], [50.0, 50.5]);
        let ruler = canvas.symmetry();
        assert_eq!(ruler.centre, [50.0, 50.5]);
        assert!((ruler.angle - 90.0).abs() < 0.1, "{}", ruler.angle);
        // With Shift the line snaps to 15° steps.
        canvas.set_modifiers(true, false);
        drag(&mut canvas, [80.0, 60.0], [90.0, 71.0]);
        canvas.set_modifiers(false, false);
        assert_eq!(canvas.symmetry().angle, 135.0);
        // Not past the canvas, where its lines would not show.
        drag(&mut canvas, [80.0, 60.0], [80.0, 60.0]);
        drag(&mut canvas, [80.0, 60.0], [200.0, 300.0]);
        assert_eq!(canvas.symmetry().centre, [120.0, 90.0]);
        // Esc during a drag leaves it where it was.
        let before = canvas.symmetry();
        let begin = at(&canvas, 20.0, 20.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.apply(CanvasInput::Extend(at(&canvas, 60.0, 30.0)));
        canvas.escape();
        assert_eq!(canvas.symmetry(), before);
        // Placing the ruler draws nothing and is not an edit.
        assert_eq!(canvas.session().revision(), revision);
    }

    #[test]
    fn a_dragged_shape_shows_as_it_goes_and_ends_as_the_export_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        let blank = canvas.display().clone();
        canvas.set_tool(Tool::Shape).unwrap();
        canvas.tools_mut().shape.shape = ugu_session::Shape::Ellipse;
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let begin = at(&canvas, 10.0, 10.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        let begun = canvas.display().clone();
        // Drags between two frames are drawn once, at the frame (issue #51).
        for x in [60.0, 90.0, 110.0] {
            let sample = at(&canvas, x, 80.0);
            canvas.apply(CanvasInput::Extend(sample));
        }
        assert!(canvas.display().data_as_u8_slice() == begun.data_as_u8_slice());
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() != begun.data_as_u8_slice());
        // Shrunk, it leaves nothing where it was.
        let near = at(&canvas, 40.0, 30.0);
        canvas.apply(CanvasInput::Extend(near));
        canvas.take_upload();
        let shown = canvas.display();
        for y in 50..90u16 {
            for x in 60..120u16 {
                let index = (usize::from(y) * 120 + usize::from(x)) * 4;
                assert_eq!(
                    shown.data_as_u8_slice()[index..index + 4],
                    blank.data_as_u8_slice()[index..index + 4],
                    "{x}, {y}"
                );
            }
        }
        canvas.set_modifiers(true, false);
        canvas.apply(CanvasInput::End(near));
        canvas.set_modifiers(false, false);
        let layer = canvas.session().current_layer();
        let LayerKind::Paint(paint) = &canvas.session().document().layer(layer).unwrap().kind
        else {
            panic!("a paint layer");
        };
        assert_eq!(paint.ops.len(), 1);
        assert_eq!(canvas.session().undo_label(), Some("Draw"));
        let full = full_render(&canvas);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());
    }

    #[test]
    fn gradient_preview_survives_onion_refresh_and_cancel() {
        let (mut canvas, rx) = animated_canvas();
        canvas.edit(Session::make_animation_folder).unwrap();
        canvas.set_tool(Tool::Gradient).unwrap();
        settle(&mut canvas, &rx);
        let before = full_render(&canvas);
        canvas.set_onion_skin(true);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(5., 5.),
        ));
        canvas.apply(CanvasInput::Extend(press(100., 50.)));
        canvas.take_upload();
        let preview = canvas.display().clone();
        assert!(preview.data_as_u8_slice() != before.data_as_u8_slice());
        loop {
            let rendered = rx
                .recv_timeout(Duration::from_secs(10))
                .expect("onion render");
            let onion = matches!(rendered, Rendered::Onion { .. });
            canvas.adopt(rendered);
            if onion {
                break;
            }
        }
        canvas.set_onion_skin(false);
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() == preview.data_as_u8_slice());
        canvas.escape();
        assert!(canvas.display().data_as_u8_slice() == before.data_as_u8_slice());
    }

    #[test]
    fn gradient_during_resize_uses_the_new_canvas_extent() {
        let (mut canvas, _rx) = animated_canvas();
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.edit(|s| s.crop_canvas([0, 0], [144, 96])).unwrap();
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(5., 5.),
        ));
        canvas.apply(CanvasInput::Extend(press(100., 50.)));
        canvas.take_upload();
        assert_eq!(
            [canvas.display().width(), canvas.display().height()],
            [144, 96]
        );
        canvas.escape();
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn gradient_after_playback_shows_before_the_next_worker_render() {
        let (mut canvas, _rx) = animated_canvas();
        canvas.set_tool(Tool::Gradient).unwrap();
        let before = full_render(&canvas);
        canvas.toggle_playback();
        canvas.toggle_playback();
        let end = press(100., 50.);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(5., 5.),
        ));
        canvas.apply(CanvasInput::Extend(end));
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() != before.data_as_u8_slice());
        canvas.sync();
        canvas.apply(CanvasInput::End(end));
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
        assert!(canvas.tab.requested.is_none());
    }

    #[test]
    fn gradient_draft_survives_frame_and_name_changes_but_tracks_undo() {
        let (mut canvas, _rx) = animated_canvas();
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.gradient_target = GradientTarget::Editable;
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(5., 5.),
        ));
        canvas.apply(CanvasInput::End(press(100., 50.)));
        assert!(canvas.load_gradient_layer());
        let original = canvas.tools.gradient.clone();
        let sunset = ugu_session::GRADIENT_PRESETS[4].gradient();
        canvas.tools.gradient.gradient = sunset.clone();
        canvas.edit(|s| s.set_frame(1)).unwrap();
        assert!(canvas.load_gradient_layer());
        assert_eq!(canvas.tools.gradient.gradient, sunset);
        let id = canvas.session().current_layer();
        canvas
            .edit(|s| s.update_layer(id, "Rename", |l| l.name = "Sky".into()))
            .unwrap();
        canvas.apply_gradient_settings();
        assert_eq!(
            canvas.session().editable_gradient().unwrap().0.gradient,
            sunset
        );
        canvas.edit(Session::undo).unwrap();
        assert!(canvas.load_gradient_layer());
        assert_eq!(canvas.tools.gradient, original);
        canvas.edit(Session::redo).unwrap();
        assert!(canvas.load_gradient_layer());
        assert_eq!(canvas.tools.gradient.gradient, sunset);
    }

    #[test]
    #[ignore = "manual large gradient latency benchmark"]
    fn bench_gradient_gesture() {
        let mut times = Vec::new();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut canvas = Canvas::new(Document::new([2048, 2048]), move |r| {
            let _ = tx.send(r);
        });
        canvas.set_area([0, 0, 2048, 2048]);
        canvas.set_tool(Tool::Gradient).unwrap();
        for i in 0..13 {
            settle(&mut canvas, &rx);
            let now = std::time::Instant::now();
            canvas.begin_gradient([10., 20.]);
            let begin = now.elapsed().as_micros();
            canvas.drag_gradient([1800., 1800.]);
            canvas.show_gradient();
            let drag = now.elapsed().as_micros();
            canvas.apply(CanvasInput::End(press(1800., 1800.)));
            let end = now.elapsed().as_micros();
            assert_eq!(canvas.session().document().layers.len(), 2);
            if i >= 2 {
                times.push([begin, drag - begin, end - drag]);
            }
            canvas.edit(Session::undo).unwrap();
        }
        for i in 0..3 {
            times.sort_unstable_by_key(|t| t[i]);
            println!("gradient phase {i} median={}us", times[5][i]);
        }
    }

    #[test]
    fn default_gradient_preserves_ink_during_drag_and_after_undo_redo() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut canvas = Canvas::new(Document::new([64, 64]), move |rendered| {
            let _ = tx.send(rendered);
        });
        canvas.set_area([0, 0, 64, 64]);
        canvas.edit(|session| colored_rect(session, [8., 8.], [32., 32.], [255, 0, 0, 255]));
        canvas.set_tool(Tool::Gradient).unwrap();
        settle(&mut canvas, &rx);
        let ink = canvas.session().current_layer();
        let before = full_render(&canvas);
        let at = |point| {
            let [x, y] = canvas.to_client(point);
            press(x, y)
        };
        let start = at([0., 0.]);
        let end = at([60., 60.]);
        for streamed in [false, true] {
            force_split(&mut canvas, streamed);
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
            canvas.apply(CanvasInput::Extend(end));
            canvas.take_upload();
            canvas.escape();
            canvas.take_upload();
            assert_eq!(canvas.session().document().layers.len(), 1);
            assert!(before.data_as_u8_slice() == canvas.display().data_as_u8_slice());
        }
        force_split(&mut canvas, false);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
        canvas.apply(CanvasInput::Extend(end));
        canvas.take_upload();
        let preview = canvas.display().clone();
        let pixel = (16 * 64 + 16) * 4;
        assert_eq!(
            &preview.data_as_u8_slice()[pixel..pixel + 4],
            &[255, 0, 0, 255]
        );
        assert!(preview.data_as_u8_slice() != before.data_as_u8_slice());
        canvas.apply(CanvasInput::End(end));
        assert_eq!(canvas.session().document().layers[1].id, ink);
        assert!(preview.data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
        canvas.edit(Session::undo).unwrap();
        assert!(before.data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
        canvas.edit(Session::redo).unwrap();
        assert!(preview.data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn editable_gradient_below_a_gradient_drawn_with_alpha_locked_matches_export() {
        fn check_pixels(doc: &Document, expected: &Pixmap) {
            for purpose in [Purpose::Display, Purpose::Export] {
                let [w, h] = doc.canvas.map(|v| v as u16);
                let mut full = Pixmap::new(w, h);
                ugu_render::document::DocumentRenderer::new(0).render(doc, 0, purpose, &mut full);
                assert!(
                    full.data_as_u8_slice() == expected.data_as_u8_slice(),
                    "{purpose:?}"
                );
            }
        }

        let drag = |canvas: &mut Canvas, from, to| {
            let at = |p| {
                let [x, y] = canvas.to_client(p);
                press(x, y)
            };
            let (start, end) = (at(from), at(to));
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
            canvas.apply(CanvasInput::Extend(end));
            canvas.take_upload();
            let preview = canvas.display().clone();
            canvas.apply(CanvasInput::End(end));
            canvas.take_upload();
            assert!(canvas.display().data_as_u8_slice() == preview.data_as_u8_slice());
            check_pixels(canvas.session().document(), &preview);
            preview
        };

        for selected in [false, true] {
            let (mut canvas, renders) = animated_canvas();
            canvas.set_tool(Tool::Gradient).unwrap();
            canvas.gradient_target = GradientTarget::Current;
            canvas.edit(|s| {
                s.set_alpha_lock(true).unwrap();
                if selected {
                    s.begin_selection(
                        ugu_session::ShapeKind::Rectangle,
                        [10., 10.],
                        Combine::Replace,
                    );
                    s.end_selection(&Tools::default(), [80., 60.]).unwrap();
                }
            });
            settle(&mut canvas, &renders);
            let blank = canvas.display().clone();
            let locked = drag(&mut canvas, [5., 5.], [100., 5.]);
            assert!(locked.data_as_u8_slice() == blank.data_as_u8_slice());
            canvas.edit(|s| s.set_alpha_lock(false)).unwrap();
            settle(&mut canvas, &renders);
            let original = canvas.session().document().clone();
            let selection = canvas.session().selection().cloned();
            assert_eq!(selection.is_some(), selected);
            assert_eq!(original.store.masks.len(), usize::from(selected));

            canvas.gradient_target = GradientTarget::Editable;
            assert!(canvas.session().editable_gradient().is_none());
            canvas.tools_mut().gradient.gradient = ugu_session::GRADIENT_PRESETS[4].gradient();
            let preview = drag(&mut canvas, [5., 5.], [5., 80.]);
            assert!(preview.data_as_u8_slice() != blank.data_as_u8_slice());
            let s = canvas.session();
            let doc = s.document();
            assert_eq!(&doc.layers[1..], original.layers.as_slice());
            assert_eq!(doc.layers[0].id, s.current_layer());
            assert_eq!(s.editable_gradient().unwrap().1.is_some(), selected);
            assert_eq!(s.selection(), selection.as_ref());
            for (id, mask) in &original.store.masks {
                assert_eq!(doc.store.masks.get(id), Some(mask));
            }

            canvas.edit(Session::undo).unwrap();
            settle(&mut canvas, &renders);
            assert_eq!(canvas.session().document().layers, original.layers);
            assert!(canvas.display().data_as_u8_slice() == blank.data_as_u8_slice());
            check_pixels(canvas.session().document(), &blank);
            canvas.edit(Session::redo).unwrap();
            settle(&mut canvas, &renders);
            assert!(canvas.display().data_as_u8_slice() == preview.data_as_u8_slice());
            let doc = canvas.session().document();
            check_pixels(doc, &preview);
            let bytes =
                ugu_io::write::write(doc, [7; 16], std::io::Cursor::new(Vec::new())).unwrap();
            let (reopened, _) = ugu_io::read::read(bytes).unwrap();
            assert_eq!(reopened.layers, doc.layers);
            check_pixels(&reopened, &preview);
        }
    }

    #[test]
    fn editable_gradient_reopens_with_its_clip_and_replaces_instead_of_stacking() {
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas.set_area([0, 0, 64, 64]);
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.gradient_target = GradientTarget::Editable;
        canvas.edit(|s| {
            s.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [10., 10.],
                Combine::Replace,
            );
            s.end_selection(&Tools::default(), [40., 40.]).unwrap();
        });
        let drag = |canvas: &mut Canvas, a, b| {
            let at = |p| {
                let [x, y] = canvas.to_client(p);
                press(x, y)
            };
            let (start, end) = (at(a), at(b));
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
            canvas.apply(CanvasInput::Extend(end));
            canvas.take_upload();
            let shown = canvas.display().clone();
            canvas.apply(CanvasInput::End(end));
            canvas.take_upload();
            assert!(shown.data_as_u8_slice() == full_render(canvas).data_as_u8_slice());
        };
        canvas.tools_mut().gradient.gradient = ugu_session::GRADIENT_PRESETS[4].gradient();
        drag(&mut canvas, [1., 1.], [50., 1.]);
        let id = canvas.session().current_layer();
        let original = canvas.session().editable_gradient().unwrap().0.clone();
        let bytes = ugu_io::write::write(
            canvas.session().document(),
            [7; 16],
            std::io::Cursor::new(Vec::new()),
        )
        .unwrap();
        let (doc, _) = ugu_io::read::read(bytes).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let mut canvas = Canvas::new(doc, move |r| {
            let _ = tx.send(r);
        });
        canvas.set_area([0, 0, 64, 64]);
        canvas.edit(|s| s.select_layer(id)).unwrap();
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.gradient_target = GradientTarget::Editable;
        assert!(canvas.load_gradient_layer());
        assert_eq!(canvas.tools().gradient.gradient, original.gradient);
        let clip = canvas.session().editable_gradient().unwrap().1;
        assert!(clip.is_some());
        canvas.tools_mut().gradient.gradient = ugu_session::GRADIENT_PRESETS[1].gradient();
        canvas.apply_gradient_settings();
        let recolored = canvas.session().editable_gradient().unwrap().0.clone();
        assert_ne!(recolored.gradient, original.gradient);
        assert_eq!((recolored.from, recolored.to), (original.from, original.to));
        settle(&mut canvas, &rx);
        drag(&mut canvas, [1., 1.], [1., 50.]);
        let (rotated, mask) = canvas.session().editable_gradient().unwrap();
        assert_eq!(mask, clip);
        assert_eq!(rotated.gradient, recolored.gradient);
        assert_ne!(rotated.to, recolored.to);
        assert_eq!(canvas.session().document().layers.len(), 2);
        canvas.edit(Session::undo).unwrap();
        assert_eq!(canvas.session().editable_gradient().unwrap().0, &recolored);
        canvas.edit(Session::undo).unwrap();
        assert_eq!(canvas.session().editable_gradient().unwrap().0, &original);
    }

    #[test]
    fn inset_gradient_stops_keep_the_transition_in_place_from_preview_to_export() {
        use ugu_core::filter::{Quantize, UNIT};
        let (tx, rx) = std::sync::mpsc::channel();
        let mut c = Canvas::new(Document::new([512, 512]), move |r| {
            let _ = tx.send(r);
        });
        c.set_area([0, 0, 512, 512]);
        c.set_tool(Tool::Gradient).unwrap();
        settle(&mut c, &rx);
        let settings = &mut c.tools_mut().gradient;
        settings.gradient.stops[0].at = UNIT / 4;
        settings.gradient.stops[1].at = UNIT * 3 / 4;
        settings.quantize = Quantize::PerSegment(1);
        settings.spread = ugu_core::gradient::Spread::FloydSteinberg;
        let [x, y] = c.to_client([256., 200.]);
        let [u, v] = c.to_client([256., 300.]);
        c.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        c.apply(CanvasInput::Extend(press(u, v)));
        c.take_upload();
        let preview = c.display().clone();
        let halfway = (0..512).find(|&row| {
            (0..512)
                .filter(|&col| preview.sample(col, row).r == 255)
                .count()
                >= 256
        });
        assert_eq!(halfway, Some(249));
        c.apply(CanvasInput::End(press(u, v)));
        settle(&mut c, &rx);
        assert_eq!(max_difference(&preview, c.display()), 0);
        assert_eq!(
            max_difference(&preview, &full_render_for(&c, Purpose::Export)),
            0
        );
    }

    #[test]
    fn a_dragged_gradient_shows_as_it_goes_and_ends_as_the_export_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        let blank = canvas.display().clone();
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.gradient_target = GradientTarget::Current;
        canvas.tools_mut().gradient.spread = ugu_core::gradient::Spread::FloydSteinberg;
        canvas.tools_mut().gradient.quantize = ugu_core::filter::Quantize::Overall(4);
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        // Esc takes a drag back.
        let begin = at(&canvas, 10.0, 10.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.apply(CanvasInput::Extend(at(&canvas, 100.0, 40.0)));
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() != blank.data_as_u8_slice());
        assert_eq!(canvas.gradient_ends(), Some([[10.0, 10.0], [100.0, 40.0]]));
        canvas.escape();
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() == blank.data_as_u8_slice());
        assert_eq!(canvas.session().undo_label(), None);

        let begin = at(&canvas, 10.0, 10.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        let end = at(&canvas, 100.0, 70.0);
        canvas.apply(CanvasInput::Extend(end));
        canvas.take_upload();
        let dragged = canvas.display().clone();
        canvas.apply(CanvasInput::End(end));
        canvas.take_upload();
        assert_eq!(canvas.session().undo_label(), Some("Gradient"));
        assert!(canvas.display().data_as_u8_slice() == dragged.data_as_u8_slice());
        let full = full_render(&canvas);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());

        // A filter layer takes none, and says why.
        canvas
            .edit(|session| session.add_filter_layer(ugu_core::filter::Effect::new_screentone()))
            .unwrap();
        let revision = canvas.session().revision();
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.apply(CanvasInput::End(end));
        assert_eq!(canvas.session().revision(), revision);
        assert!(canvas.notice().is_some());
    }

    #[test]
    fn animated_ink_keeps_the_interior_attached() {
        use ugu_session::Reads;
        use ugu_session::ShapePaint;
        for (paint, reads, by_colour) in [
            (ShapePaint::Both, Reads::Current, false),
            (ShapePaint::Outline, Reads::Current, false),
            (ShapePaint::Outline, Reads::Current, true),
            (ShapePaint::Outline, Reads::Visible, false),
            (ShapePaint::Outline, Reads::Marked, false),
        ] {
            let (to_test, renders) = std::sync::mpsc::channel();
            let mut doc = Document::new([320, 200]);
            doc.wobble = ugu_core::ops::Wobble::classic(8.0);
            let mut canvas = super::Canvas::new(doc, move |rendered| {
                let _ = to_test.send(rendered);
            });
            canvas.set_area([0, 0, 320, 200]);
            settle(&mut canvas, &renders);
            canvas.set_tool(Tool::Shape).unwrap();
            canvas.tools_mut().shape.paint = paint;
            canvas.tools_mut().shape.shape = ugu_session::Shape::Rectangle;
            canvas.tools_mut().color = ugu_core::ops::Rgba8([0, 0, 0, 255]);
            canvas.brushes_mut().pen.width = 3.0;
            let at = |p| {
                let [x, y] = canvas.to_client(p);
                press(x, y)
            };
            let (start, end) = (at([60.0, 40.0]), at([260.0, 160.0]));
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
            canvas.apply(CanvasInput::End(end));
            settle(&mut canvas, &renders);
            if paint == ShapePaint::Outline {
                if reads != Reads::Current {
                    let ink = canvas.session().current_layer();
                    if reads == Reads::Marked {
                        canvas
                            .edit(|s| {
                                s.update_layer(ink, "Reference", |layer| layer.reference = true)
                            })
                            .unwrap();
                    }
                    canvas.edit(Session::add_layer).unwrap();
                    canvas.edit(|s| s.move_layer(-1)).unwrap();
                    settle(&mut canvas, &renders);
                }
                canvas.set_tool(Tool::Fill).unwrap();
                canvas.tools_mut().fill.reads = reads;
                canvas.tools_mut().fill.by_colour = by_colour;
                canvas.tools_mut().color = ugu_core::ops::Rgba8([0, 80, 200, 255]);
                canvas.click_area([160.0, 100.0]);
                settle(&mut canvas, &renders);
            }
            for frame in 0..12 {
                let image = full_frame(&canvas, frame);
                for y in 65..135 {
                    let row = &image.data_as_u8_slice()[y * 320 * 4..(y + 1) * 320 * 4];
                    let red = |x: usize| row[x * 4];
                    assert_eq!(red(30), 255);
                    assert!(red(160) < 10);
                    let first = (30..100).find(|&x| red(x) < 32).unwrap();
                    assert!(
                        (first..160).all(|x| red(x) < 220),
                        "{paint:?} {reads:?} colour={by_colour} frame {frame} row {y} gap after {first}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_filled_shape_shows_its_fill_as_it_goes_and_ends_as_the_export_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        let blank = canvas.display().clone();
        canvas.set_tool(Tool::Shape).unwrap();
        for paint in [ugu_session::ShapePaint::Fill, ugu_session::ShapePaint::Both] {
            let shape = &mut canvas.tools_mut().shape;
            shape.shape = ugu_session::Shape::Moon;
            shape.paint = paint;
            let at = |canvas: &super::Canvas, x: f64, y: f64| {
                let [x, y] = canvas.to_client([x, y]);
                press(x, y)
            };
            let begin = at(&canvas, 10.0, 10.0);
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
            let end = at(&canvas, 90.0, 80.0);
            canvas.apply(CanvasInput::Extend(end));
            canvas.take_upload();
            let pixel = |canvas: &super::Canvas, x: usize, y: usize| {
                canvas.display().data_as_u8_slice()[(y * 120 + x) * 4..][..4].to_vec()
            };
            // Inside the thick part of the moon, away from its outline.
            let inside = (24, 45);
            assert_ne!(
                pixel(&canvas, inside.0, inside.1),
                pixel_of(&blank, inside),
                "{paint:?}"
            );
            canvas.apply(CanvasInput::End(end));
            let full = full_render(&canvas);
            assert!(
                canvas.display().data_as_u8_slice() == full.data_as_u8_slice(),
                "{paint:?}"
            );
            canvas.edit(Session::undo).unwrap();
            settle(&mut canvas, &renders);
        }
    }

    #[test]
    fn a_filled_shape_shows_while_dragged_as_it_is_committed() {
        use ugu_session::ShapePaint;
        for (paint, opacity, pixel_mode, antialias) in [
            (ShapePaint::Both, 0.5, false, true),
            (ShapePaint::Fill, 1.0, false, true),
            (ShapePaint::Both, 1.0, true, true),
            (ShapePaint::Both, 0.5, false, false),
            (ShapePaint::Both, 1.0, false, false),
            (ShapePaint::Fill, 0.5, false, false),
        ] {
            let (to_test, renders) = std::sync::mpsc::channel();
            let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
                let _ = to_test.send(rendered);
            });
            canvas.set_area([0, 0, 120, 90]);
            if pixel_mode {
                canvas.edit(|session| session.set_pixel_mode(true)).unwrap();
            }
            settle(&mut canvas, &renders);
            canvas.set_tool(Tool::Shape).unwrap();
            canvas.tools_mut().plain.pen.opacity = opacity;
            canvas.tools_mut().plain.pen.antialias = antialias;
            let shape = &mut canvas.tools_mut().shape;
            shape.shape = ugu_session::Shape::Moon;
            shape.paint = paint;
            let at = |canvas: &super::Canvas, x: f64, y: f64| {
                let [x, y] = canvas.to_client([x, y]);
                press(x, y)
            };
            let begin = at(&canvas, 10.0, 10.0);
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
            let end = at(&canvas, 90.3, 80.7);
            canvas.apply(CanvasInput::Extend(end));
            canvas.take_upload();
            let dragged = canvas.display().clone();
            canvas.apply(CanvasInput::End(end));
            let full = full_render(&canvas);
            // The outline shows with the coverage it is committed with, but
            // painted over pixels it rounds a level apart (`compose::paint`).
            // The fill shows as it is committed.
            let allowed = if paint == ShapePaint::Both { 1 } else { 0 };
            let worst = dragged
                .data_as_u8_slice()
                .iter()
                .zip(full.data_as_u8_slice())
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            let apart = dragged
                .data_as_u8_slice()
                .chunks(4)
                .zip(full.data_as_u8_slice().chunks(4))
                .filter(|(a, b)| a != b)
                .count();
            assert!(
                worst <= Some(allowed),
                "{paint:?} at {opacity}, pixel mode {pixel_mode}, antialias {antialias}: \
                 {worst:?} apart on {apart} pixels"
            );
        }
    }

    #[test]
    fn an_aliased_eraser_ends_as_a_full_render_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([400, 300]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.brushes_mut().pen.antialias = false;
        canvas.brushes_mut().pen.width = 12.0;
        stroke_through(
            &mut canvas,
            &[[200.0, 150.0], [260.0, 200.0], [330.0, 160.0]],
        );
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Eraser).unwrap();
        canvas.brushes_mut().eraser.antialias = false;
        canvas.brushes_mut().eraser.width = 9.0;
        // Across the stroke and out to tiles the layer does not reach.
        stroke_through(
            &mut canvas,
            &[[20.5, 30.25], [230.0, 175.0], [390.0, 290.0]],
        );
        canvas.sync();
        render_until(&mut canvas, &renders, |canvas| {
            canvas.tab.requested.is_none()
        });
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    fn pixel_of(pixmap: &Pixmap, (x, y): (usize, usize)) -> Vec<u8> {
        pixmap.data_as_u8_slice()[(y * usize::from(pixmap.width()) + x) * 4..][..4].to_vec()
    }

    /// Issue #51: the time a frame of a large wobbly shape drag takes to
    /// show, with one pointer sample a frame or 16 (a 1000 Hz mouse at
    /// 60 Hz), beside the same drag drawn freehand.
    #[test]
    #[ignore = "measurement; run with --release --ignored --nocapture"]
    fn shape_drag_frame_cost() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([1920, 1080]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 1920, 1080]);
        settle(&mut canvas, &renders);
        canvas.brushes_mut().pen.width = 40.0;
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        for tool in [Tool::Shape, Tool::Pen] {
            for per_frame in [1u32, 16] {
                canvas.set_tool(tool).unwrap();
                canvas.tools_mut().shape.shape = ugu_session::Shape::Ellipse;
                let begin = at(&canvas, 100.0, 100.0);
                canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
                let frames = 120;
                let mut times = Vec::new();
                for frame in 0..frames {
                    let started = std::time::Instant::now();
                    for sample in 1..=per_frame {
                        let t =
                            f64::from(frame * per_frame + sample) / f64::from(frames * per_frame);
                        let sample = at(&canvas, 100.0 + 1700.0 * t, 100.0 + 850.0 * t);
                        canvas.apply(CanvasInput::Extend(sample));
                    }
                    canvas.take_upload();
                    times.push(started.elapsed().as_secs_f64() * 1000.0);
                }
                canvas.apply(CanvasInput::End(at(&canvas, 1800.0, 950.0)));
                let total: f64 = times.iter().sum();
                times.sort_by(f64::total_cmp);
                println!(
                    "{tool:?} {per_frame}/frame: {frames} frames, total {total:.0} ms, \
                     median {:.2} ms, max {:.2} ms",
                    times[times.len() / 2],
                    times[times.len() - 1]
                );
                canvas.edit(|session| session.undo()).unwrap();
            }
        }
    }

    #[test]
    fn a_stroke_on_an_outlined_layer_shows_it_and_ends_as_the_export_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([200, 150]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 200, 150]);
        let layer = canvas.session().current_layer();
        canvas
            .edit(|session| {
                session.update_layer(layer, "Outline", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.outline = Some(ugu_core::ops::Outline {
                            width: 6.0,
                            color: ugu_core::ops::Rgba8([255, 0, 0, 255]),
                        });
                    }
                })
            })
            .unwrap();
        settle(&mut canvas, &renders);
        canvas.brushes_mut().pen.width = 8.0;
        canvas.set_tool(Tool::Pen).unwrap();
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let begin = at(&canvas, 30.0, 70.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        for step in 1..=40 {
            let sample = at(&canvas, 30.0 + 3.0 * f64::from(step), 70.0);
            canvas.apply(CanvasInput::Extend(sample));
        }
        canvas.take_upload();
        let drawn = canvas.display();
        let pixel = (63 * usize::from(drawn.width()) + 90) * 4;
        assert_eq!(
            drawn.data_as_u8_slice()[pixel..pixel + 3],
            [255, 0, 0],
            "the line shows as it is drawn"
        );
        let end = at(&canvas, 150.0, 70.0);
        canvas.apply(CanvasInput::End(end));
        canvas.take_upload();
        settle(&mut canvas, &renders);
        canvas.take_upload();
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn the_symmetry_rulers_strokes_show_as_they_go_and_end_as_the_export_draws_them() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        let blank = canvas.display().clone();
        let symmetry = canvas.symmetry();
        canvas.set_symmetry(ugu_session::Symmetry {
            on: true,
            lines: 2,
            ..symmetry
        });
        canvas.brushes_mut().pen.width = 6.0;
        canvas.brushes_mut().pen.opacity = 0.5;
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let begin = at(&canvas, 20.0, 20.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        for x in [30.0, 40.0, 50.0] {
            let sample = at(&canvas, x, 25.0);
            canvas.apply(CanvasInput::Extend(sample));
        }
        canvas.take_upload();
        let pixel = |shown: &Pixmap, x: usize, y: usize| {
            shown.data_as_u8_slice()[(y * 120 + x) * 4..][..4].to_vec()
        };
        // Two lines mirror and turn the stroke into all four corners.
        for [x, y] in [[35, 24], [84, 24], [35, 65], [84, 65]] {
            assert_ne!(
                pixel(canvas.display(), x, y),
                pixel(&blank, x, y),
                "{x}, {y}"
            );
        }
        let end = at(&canvas, 50.0, 25.0);
        canvas.apply(CanvasInput::End(end));
        let layer = canvas.session().current_layer();
        let LayerKind::Paint(paint) = &canvas.session().document().layer(layer).unwrap().kind
        else {
            panic!("a paint layer");
        };
        assert_eq!(paint.ops.len(), 4);
        let full = full_render(&canvas);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());
        canvas.edit(|session| session.undo()).unwrap();
        settle(&mut canvas, &renders);
        assert!(canvas.display().data_as_u8_slice() == blank.data_as_u8_slice());
    }

    /// Issue #157: at 512 px a sample's update covers the whole brush, and
    /// Windows hands over every sample of a 1000 Hz mouse, so drawing each
    /// on arrival fell behind the pointer.
    #[test]
    fn samples_of_a_stroke_are_drawn_once_a_frame_as_one_a_frame_draws_them() {
        let draw = |samples_per_frame: usize| {
            let (to_test, renders) = std::sync::mpsc::channel();
            // Without wobble, as each stroke's seed differs.
            let document = Document {
                wobble: ugu_core::ops::Wobble::classic(0.0),
                ..Document::new([200, 150])
            };
            let mut canvas = super::Canvas::new(document, move |rendered| {
                let _ = to_test.send(rendered);
            });
            canvas.set_area([0, 0, 200, 150]);
            settle(&mut canvas, &renders);
            canvas.brushes_mut().pen.width = 40.0;
            let at = |canvas: &super::Canvas, x: f64| {
                let [x, y] = canvas.to_client([x, 75.0 + (x / 15.0).sin() * 30.0]);
                press(x, y)
            };
            let begin = at(&canvas, 20.0);
            canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
            canvas.take_upload();
            let xs: Vec<f64> = (1..=48).map(|step| 20.0 + f64::from(step) * 3.0).collect();
            for frame in xs.chunks(samples_per_frame) {
                let before = canvas.display().clone();
                for &x in frame {
                    let sample = at(&canvas, x);
                    canvas.apply(CanvasInput::Extend(sample));
                }
                assert!(
                    canvas.display().data_as_u8_slice() == before.data_as_u8_slice(),
                    "drawn before the frame took it"
                );
                assert!(canvas.take_upload().is_some());
            }
            canvas.display().clone()
        };
        assert!(draw(16).data_as_u8_slice() == draw(1).data_as_u8_slice());
    }

    /// Issue #157: what a frame of a wide stroke across a 4096 px canvas
    /// costs at one sample a frame and at sixteen (a 1000 Hz mouse at
    /// 60 Hz), and the pen-up after it.
    #[test]
    #[ignore = "measurement; run with --release --ignored --nocapture"]
    fn wide_stroke_frame_cost() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([4096, 4096]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 4096, 4096]);
        settle(&mut canvas, &renders);
        let at = |canvas: &super::Canvas, t: f64| {
            let [x, y] = canvas.to_client([
                100.0 + 3896.0 * t,
                2048.0 + 1228.8 * (t * std::f64::consts::TAU * 3.0).sin(),
            ]);
            press(x, y)
        };
        for brush in ["ink-pen", "soft-airbrush"] {
            canvas.choose_preset(Tool::Pen, *ugu_core::brush::find(brush).unwrap());
            for width in [128.0, 512.0] {
                canvas.brushes_mut().pen.width = width;
                for per_frame in [1u32, 16] {
                    settle(&mut canvas, &renders);
                    let begin = at(&canvas, 0.0);
                    canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
                    let frames = 120;
                    let mut times = Vec::new();
                    for frame in 0..frames {
                        let started = std::time::Instant::now();
                        for sample in 1..=per_frame {
                            let t = f64::from(frame * per_frame + sample)
                                / f64::from(frames * per_frame);
                            let sample = at(&canvas, t);
                            canvas.apply(CanvasInput::Extend(sample));
                        }
                        canvas.take_upload();
                        times.push(started.elapsed().as_secs_f64() * 1000.0);
                    }
                    let started = std::time::Instant::now();
                    canvas.apply(CanvasInput::End(at(&canvas, 1.0)));
                    canvas.take_upload();
                    let up = started.elapsed().as_secs_f64() * 1000.0;
                    times.sort_by(f64::total_cmp);
                    println!(
                        "{brush} {width} px, {per_frame}/frame: median {:.2} ms, \
                         p95 {:.2} ms, max {:.2} ms, pen-up {up:.2} ms",
                        times[times.len() / 2],
                        times[times.len() * 95 / 100],
                        times[times.len() - 1]
                    );
                    canvas.edit(|session| session.undo()).unwrap();
                }
            }
        }
    }

    /// What a stroke costs a frame with the symmetry ruler off and with
    /// 2, 12 and 24 strokes, at one sample a frame and at sixteen (a
    /// 1000 Hz mouse at 60 Hz), and the pen-up after it.
    #[test]
    #[ignore = "measurement; run with --release --ignored --nocapture"]
    fn symmetry_stroke_frame_cost() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([2048, 2048]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 2048, 2048]);
        settle(&mut canvas, &renders);
        canvas.brushes_mut().pen.width = 12.0;
        let at = |canvas: &super::Canvas, t: f64| {
            // A loop around the middle, as a mandala is drawn.
            let angle = t * std::f64::consts::TAU;
            let radius = 300.0 + 500.0 * t;
            let [x, y] =
                canvas.to_client([1024.0 + radius * angle.cos(), 1024.0 + radius * angle.sin()]);
            press(x, y)
        };
        for (lines, mirror) in [(1, false), (1, true), (6, true), (12, true)] {
            let symmetry = canvas.symmetry();
            canvas.set_symmetry(ugu_session::Symmetry {
                on: true,
                lines,
                mirror,
                ..symmetry
            });
            let strokes = canvas.symmetry().copies().len() + 1;
            for per_frame in [1u32, 16] {
                settle(&mut canvas, &renders);
                let begin = at(&canvas, 0.0);
                canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
                let frames = 120;
                let mut times = Vec::new();
                for frame in 0..frames {
                    let started = std::time::Instant::now();
                    for sample in 1..=per_frame {
                        let t =
                            f64::from(frame * per_frame + sample) / f64::from(frames * per_frame);
                        let sample = at(&canvas, t);
                        canvas.apply(CanvasInput::Extend(sample));
                    }
                    canvas.take_upload();
                    times.push(started.elapsed().as_secs_f64() * 1000.0);
                }
                let started = std::time::Instant::now();
                canvas.apply(CanvasInput::End(at(&canvas, 1.0)));
                canvas.take_upload();
                let up = started.elapsed().as_secs_f64() * 1000.0;
                let total: f64 = times.iter().sum();
                times.sort_by(f64::total_cmp);
                println!(
                    "{strokes} strokes, {per_frame}/frame: total {total:.0} ms, \
                     median {:.2} ms, max {:.2} ms, pen-up {up:.2} ms",
                    times[times.len() / 2],
                    times[times.len() - 1]
                );
                canvas.edit(|session| session.undo()).unwrap();
            }
        }
    }

    // Synthetic pen input cannot carry the eraser end (Windows drops the pen
    // flags it is injected with), so this is where it is checked.
    #[test]
    fn a_pens_eraser_end_erases_whatever_tool_is_chosen() {
        let mut canvas = super::Canvas::new(Document::new([320, 200]), |_| {});
        let eraser_end = |x, y| PointerSample {
            pressure: Some(0.5),
            inverted: true,
            ..press(x, y)
        };
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Pen,
            eraser_end(20.0, 100.0),
        ));
        canvas.apply(CanvasInput::Extend(eraser_end(150.0, 100.0)));
        canvas.apply(CanvasInput::End(eraser_end(300.0, 100.0)));
        let layer = canvas.session().current_layer();
        let LayerKind::Paint(paint) = &canvas.session().document().layer(layer).unwrap().kind
        else {
            unreachable!()
        };
        assert!(matches!(paint.ops.last(), Some(Op::Erase { .. })));
        assert_eq!(canvas.tool(), Tool::Pen);
    }

    #[test]
    fn the_eyedropper_picks_what_is_shown_and_alt_picks_only_with_painting_tools() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([320, 200]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        let red = ugu_core::ops::Rgba8([200, 30, 30, 255]);
        canvas.tools.color = red;
        canvas.brushes_mut().pen.width = 20.0;
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let point = |position, time| InputPoint {
                position,
                pressure: None,
                time,
            };
            session
                .begin_stroke(&tools, point([20.0, 100.0], 0.0))
                .unwrap();
            session.end_stroke(point([300.0, 100.0], 100.0)).unwrap();
        });
        canvas.tools.color = ugu_core::ops::Rgba8([0, 0, 0, 255]);
        settle(&mut canvas, &renders);
        let white = ugu_core::ops::Rgba8([255, 255, 255, 255]);
        let pen = |canvas: &super::Canvas| canvas.tools().color;
        let ops = |canvas: &super::Canvas| {
            let layer = canvas.session().current_layer();
            match &canvas.session().document().layer(layer).unwrap().kind {
                LayerKind::Paint(paint) => paint.ops.len(),
                LayerKind::Group(_) | LayerKind::Filter(_) => unreachable!(),
            }
        };

        // Alt with the brush picks, and keeps picking while dragged.
        canvas.set_modifiers(false, true);
        let draw = |at| CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, at);
        canvas.apply(draw(press(150.0, 100.0)));
        assert_eq!(pen(&canvas), red);
        canvas.apply(CanvasInput::Extend(press(150.0, 20.0)));
        assert_eq!(pen(&canvas), white, "the background");
        canvas.apply(CanvasInput::End(press(150.0, 100.0)));
        assert_eq!(pen(&canvas), red);
        assert_eq!(ops(&canvas), 1, "nothing drawn");
        // Off the canvas, nothing changes.
        canvas.tools.color = white;
        canvas.apply(draw(press(400.0, 100.0)));
        canvas.apply(CanvasInput::End(press(400.0, 100.0)));
        assert_eq!(pen(&canvas), white);

        for tool in [Tool::Text, Tool::Gradient, Tool::Shape] {
            canvas.set_tool(tool).unwrap();
            canvas.tools.color = white;
            canvas.apply(draw(press(150., 100.)));
            canvas.apply(CanvasInput::End(press(150., 100.)));
            assert_eq!(pen(&canvas), red);
            assert_eq!(ops(&canvas), 1);
        }
        canvas.tools.color = white;
        // Alt with the selection tool takes away instead.
        canvas.set_tool(Tool::Select).unwrap();
        canvas.apply(draw(press(150.0, 100.0)));
        assert!(matches!(canvas.interaction, Interaction::Selecting));
        canvas.apply(CanvasInput::Cancel);
        assert_eq!(pen(&canvas), white);

        // The eyedropper needs no Alt, and reads the frame shown during
        // playback, drawn smaller.
        canvas.set_modifiers(false, false);
        canvas.set_tool(Tool::Eyedropper).unwrap();
        canvas.apply(draw(press(150.0, 100.0)));
        canvas.apply(CanvasInput::End(press(150.0, 100.0)));
        assert_eq!(pen(&canvas), red);
        canvas.tools.color = white;
        let mut small = Pixmap::new(160, 100);
        small.data_as_u8_slice_mut()[(50 * 160 + 75) * 4..][..4].copy_from_slice(&[0, 0, 255, 255]);
        canvas.tab.held = Some((Arc::new(small), 2));
        canvas.apply(draw(press(151.0, 101.0)));
        canvas.apply(CanvasInput::End(press(151.0, 101.0)));
        assert_eq!(pen(&canvas), ugu_core::ops::Rgba8([0, 0, 255, 255]));
    }

    #[test]
    fn a_selection_being_dragged_is_dropped_when_its_tab_is_left() {
        let (mut canvas, _renders) = animated_canvas();
        canvas.set_tool(Tool::Select).unwrap();
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(10.0, 10.0),
        ));
        canvas.apply(CanvasInput::Extend(press(60.0, 40.0)));
        assert!(canvas.session().lasso().is_some());
        assert!(canvas.open_tab(Document::new([32, 16]), true).unwrap());
        assert!(canvas.show_tab(0));
        assert!(canvas.session().lasso().is_none());
        assert!(matches!(canvas.interaction, Interaction::Idle));
    }

    fn animated_canvas() -> (super::Canvas, std::sync::mpsc::Receiver<Rendered>) {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_animation_tools(true);
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        (canvas, renders)
    }

    #[test]
    fn copies_of_a_layer_moved_to_other_places_merge_as_they_look() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[10.0, 20.0], [40.0, 40.0], [20.0, 60.0]]);
        for x in [30.0, 60.0] {
            canvas
                .edit(|session| session.duplicate_layer(|name| format!("{name} copy")))
                .unwrap();
            canvas.set_pose(ugu_core::keys::Pose {
                offset: [x, 5.0],
                ..ugu_core::keys::Pose::REST
            });
        }
        settle(&mut canvas, &renders);
        let before = full_render(&canvas);
        for _ in 0..2 {
            canvas.edit(Session::merge_down).unwrap();
        }
        assert_eq!(canvas.session().document().layers.len(), 1);
        settle(&mut canvas, &renders);
        let after = full_render(&canvas);
        assert!(before.data_as_u8_slice() == after.data_as_u8_slice());
        assert!(canvas.display().data_as_u8_slice() == after.data_as_u8_slice());
    }

    #[test]
    fn layers_faded_in_one_place_by_keys_merge_as_they_look() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[10.0, 20.0], [40.0, 40.0], [20.0, 60.0]]);
        canvas.set_pose(ugu_core::keys::Pose {
            opacity: 0.5,
            ..ugu_core::keys::Pose::REST
        });
        canvas
            .edit(|session| session.duplicate_layer(|name| format!("{name} copy")))
            .unwrap();
        canvas.set_pose(ugu_core::keys::Pose {
            offset: [30.0, 0.0],
            opacity: 0.7,
            ..ugu_core::keys::Pose::REST
        });
        settle(&mut canvas, &renders);
        let before = full_render(&canvas);
        canvas.edit(Session::merge_down).unwrap();
        settle(&mut canvas, &renders);
        assert_eq!(canvas.session().document().layers.len(), 1);
        assert!(before.data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    fn full_render(canvas: &super::Canvas) -> Pixmap {
        full_render_for(canvas, Purpose::Display)
    }

    fn full_render_for(canvas: &super::Canvas, purpose: Purpose) -> Pixmap {
        let document = canvas.session().document();
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut full = Pixmap::new(width, height);
        let frame = canvas.session().frame();
        let plan = RenderPlan::new(document, purpose, frame).without_wobble();
        assert!(
            ugu_render::document::DocumentRenderer::new(0)
                .render_plan(document, &plan, frame, None, &mut full)
        );
        full
    }

    fn stroke_through(canvas: &mut super::Canvas, points: &[[f64; 2]]) {
        let at = |canvas: &super::Canvas, [x, y]: [f64; 2]| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let first = at(canvas, points[0]);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, first));
        for point in &points[1..] {
            let sample = at(canvas, *point);
            canvas.apply(CanvasInput::Extend(sample));
        }
        let last = at(canvas, *points.last().unwrap());
        canvas.apply(CanvasInput::End(last));
    }

    #[test]
    fn shift_starts_a_stroke_with_a_line_from_the_last_and_it_ends_as_the_export_draws_it() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([120, 90]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        canvas.set_area([0, 0, 120, 90]);
        settle(&mut canvas, &renders);
        stroke_through(&mut canvas, &[[10.0, 10.0], [30.0, 20.0]]);
        let pointer = canvas.to_client([100.0, 70.0]);
        assert_eq!(canvas.join_guide(pointer), None);
        canvas.set_modifiers(true, false);
        assert_eq!(
            canvas.join_guide(pointer),
            Some([canvas.to_client([30.0, 20.0]), pointer])
        );
        stroke_through(&mut canvas, &[[100.0, 70.0]]);
        assert_eq!(
            canvas.join_guide(pointer),
            Some([canvas.to_client([100.0, 70.0]), pointer])
        );
        canvas.set_modifiers(false, false);
        let document = canvas.session().document();
        let layer = canvas.session().current_layer();
        let LayerKind::Paint(paint) = &document.layer(layer).unwrap().kind else {
            panic!("a paint layer");
        };
        let ugu_core::ops::Op::Paint { stroke, .. } = &paint.ops[1] else {
            panic!("a stroke");
        };
        let points = &document.store.strokes[stroke].points;
        let ends =
            [points.first().unwrap(), points.last().unwrap()].map(|point| [point.x, point.y]);
        assert_eq!(ends, [[30.0, 20.0], [100.0, 70.0]]);
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());

        // Only a press that draws a stroke joins.
        canvas.set_modifiers(true, false);
        canvas.set_tool(Tool::Fill).unwrap();
        assert_eq!(canvas.join_guide(pointer), None);
        canvas.set_tool(Tool::Shape).unwrap();
        assert_eq!(canvas.join_guide(pointer), None);
        canvas.set_hover_eraser(true);
        assert!(canvas.join_guide(pointer).is_some());
    }

    #[test]
    fn the_join_guide_follows_layer_picking_and_the_pen_eraser_end() {
        let (mut c, rx) = animated_canvas();
        stroke_through(&mut c, &[[20., 40.], [60., 40.]]);
        settle(&mut c, &rx);
        let pointer = c.to_client([70., 40.]);
        c.set_modifiers(true, false);
        c.set_command(true);
        assert!(c.join_guide(pointer).is_none());
        assert!(c.brush_cursor(pointer).is_none());
        c.set_command(false);
        for tool in [
            Tool::Fill,
            Tool::Select,
            Tool::Wand,
            Tool::Move,
            Tool::Eyedropper,
            Tool::Text,
        ] {
            c.set_tool(tool).unwrap();
            c.set_hover_eraser(false);
            assert!(c.join_guide(pointer).is_none(), "{tool:?}");
            c.set_hover_eraser(true);
            assert!(c.join_guide(pointer).is_some(), "{tool:?}");
            assert!(
                matches!(
                    c.brush_cursor(pointer),
                    Some(BrushCursor::Circle { eraser: true, .. })
                ),
                "{tool:?}"
            );
        }
    }

    #[test]
    fn a_live_stroke_far_from_its_layer_coordinates_matches_a_full_refresh() {
        let (mut c, rx) = animated_canvas();
        c.set_pose(ugu_core::keys::Pose {
            offset: [60., 0.],
            ..ugu_core::keys::Pose::REST
        });
        settle(&mut c, &rx);
        check_live_stroke(&mut c, &rx, [75., 40.], [95., 40.]);
    }

    #[test]
    fn blurred_mirror_strokes_match_a_full_refresh_and_export() {
        let (mut c, rx) = animated_canvas();
        c.edit(|s| {
            let paint = s.current_layer();
            s.add_filter_layer(ugu_core::filter::Effect::GaussianBlur { radius: 60 })
                .unwrap();
            s.select_layer(paint).unwrap();
        });
        c.set_symmetry(ugu_session::Symmetry {
            on: true,
            ..c.symmetry()
        });
        c.brushes_mut().pen.width = 4.;
        settle(&mut c, &rx);
        check_live_stroke(&mut c, &rx, [48., 12.], [48., 64.]);
    }

    fn check_live_stroke(
        c: &mut Canvas,
        rx: &std::sync::mpsc::Receiver<Rendered>,
        from: [f64; 2],
        to: [f64; 2],
    ) {
        let before = c.display().clone();
        let [x, y] = c.to_client(from);
        let [u, v] = c.to_client(to);
        c.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        c.apply(CanvasInput::Extend(press(u, v)));
        c.take_upload();
        let live = c.display().clone();
        c.recomposite_screen([0, 0, 120, 90]);
        assert!(max_difference(&before, c.display()) > 0);
        assert_eq!(max_difference(&live, c.display()), 0);
        c.apply(CanvasInput::End(press(u, v)));
        settle(c, rx);
        assert_eq!(
            max_difference(c.display(), &full_render_for(c, Purpose::Export)),
            0
        );
    }

    #[test]
    fn a_stroke_on_a_moved_layer_shows_where_the_full_render_draws_it() {
        let (mut canvas, renders) = animated_canvas();
        canvas.set_pose(ugu_core::keys::Pose {
            offset: [13.5, 7.25],
            rotation: 20.0,
            scale: 0.8,
            flip: false,
            opacity: 1.0,
        });
        settle(&mut canvas, &renders);
        assert!(canvas.tab.split.as_ref().unwrap().1.moved.is_some());
        stroke_through(&mut canvas, &[[20.0, 20.0], [60.0, 45.0], [100.0, 30.0]]);
        let full = full_render(&canvas);
        let most = max_difference(canvas.display(), &full);
        assert!(most <= 2, "differs by {most}");
        // The stroke went into the layer's own pixels: on screen it starts
        // where the pen did.
        let stroke = canvas
            .session()
            .document()
            .store
            .strokes
            .values()
            .next()
            .unwrap();
        let first = stroke.points[0];
        let shown = canvas
            .session()
            .layer_transform()
            .unwrap()
            .apply([f64::from(first.x), f64::from(first.y)]);
        assert!((shown[0] - 20.0).abs() < 0.01 && (shown[1] - 20.0).abs() < 0.01);
    }

    #[test]
    fn a_stroke_reaching_tiles_before_its_layers_has_the_split_drawn_again() {
        // A full render draws a layer from the top left tile its strokes
        // reach, and an aliased line's edge rounds by where it is drawn
        // from: a stroke left of or above them moves where every stroke on
        // the layer is drawn from.
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([400, 300]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        settle(&mut canvas, &renders);
        let asks_again = |canvas: &mut super::Canvas| {
            canvas.sync();
            canvas.tab.requested == Some(canvas.key())
        };
        stroke_through(
            &mut canvas,
            &[[300.0, 200.0], [340.0, 260.0], [390.0, 220.0]],
        );
        assert!(!asks_again(&mut canvas), "the layer's first stroke");
        stroke_through(&mut canvas, &[[320.0, 210.0], [370.0, 280.0]]);
        assert!(!asks_again(&mut canvas), "a stroke within its tiles");
        stroke_through(&mut canvas, &[[20.0, 30.0], [90.0, 70.0], [140.0, 40.0]]);
        assert!(asks_again(&mut canvas), "a stroke left of and above them");
        render_until(&mut canvas, &renders, |canvas| {
            canvas.tab.requested.is_none()
        });
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn text_placed_left_of_and_above_a_layer_s_tiles_asks_for_one_split_at_most() {
        let (to_test, renders) = std::sync::mpsc::channel();
        let mut canvas = super::Canvas::new(Document::new([400, 300]), move |rendered| {
            let _ = to_test.send(rendered);
        });
        stroke_through(
            &mut canvas,
            &[[300.0, 200.0], [340.0, 260.0], [390.0, 220.0]],
        );
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Text).unwrap();
        canvas.set_text(|text, settings| {
            *text = "Ug".to_owned();
            settings.size = 48.0;
        });
        canvas.press_text([20.0, 20.0]);
        canvas.interaction = Interaction::Idle;
        // Text is not in the document, so a split drawn again shows it as
        // the one before did; asking again would never end.
        let mut asked = 0;
        for _ in 0..4 {
            canvas.sync();
            if canvas.tab.requested.is_none() {
                break;
            }
            asked += 1;
            let rendered = renders
                .recv_timeout(Duration::from_secs(10))
                .expect("the split renders");
            canvas.adopt(rendered);
        }
        assert!(canvas.tab.text_preview.is_some());
        assert!(asked <= 1, "asked {asked} times for the same split");
        // Applied, the text is in the document and moves where a full render
        // draws the layer from, as a stroke there would.
        assert!(canvas.apply_text());
        canvas.sync();
        assert_eq!(canvas.tab.requested, Some(canvas.key()), "drawn again");
        render_until(&mut canvas, &renders, |canvas| {
            canvas.tab.requested.is_none()
        });
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn an_edit_during_a_drag_ends_the_drag_without_its_result() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[30.0, 40.0], [60.0, 40.0]]);
        settle(&mut canvas, &renders);
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        // A pose being dragged with the move tool.
        canvas.set_tool(Tool::Move).unwrap();
        let begin = at(&canvas, 45.0, 40.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.apply(CanvasInput::Extend(at(&canvas, 55.0, 45.0)));
        assert!(canvas.session().posing().is_some());
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.session().posing().is_none(), "the pose dragged");
        assert!(matches!(canvas.interaction, Interaction::Idle));
        // A selection being dragged out.
        canvas.set_tool(Tool::Select).unwrap();
        let begin = at(&canvas, 10.0, 10.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.apply(CanvasInput::Extend(at(&canvas, 50.0, 50.0)));
        canvas.edit(Session::add_layer).unwrap();
        assert!(matches!(canvas.interaction, Interaction::Idle));
        let revision = canvas.session().revision();
        canvas.apply(CanvasInput::End(at(&canvas, 60.0, 60.0)));
        assert_eq!(canvas.session().selection(), None, "no selection made");
        assert_eq!(canvas.session().revision(), revision);
    }

    #[test]
    fn the_move_tool_shows_a_pose_as_it_is_dragged_and_keys_it_on_release() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[30.0, 40.0], [60.0, 40.0]]);
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        let revision = canvas.session().revision();
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let begin = at(&canvas, 45.0, 40.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        let moved = at(&canvas, 55.0, 45.0);
        canvas.apply(CanvasInput::Extend(moved));
        assert_eq!(canvas.session().revision(), revision);
        settle(&mut canvas, &renders);
        let mut shifted = Document::new([120, 90]);
        shifted.layers = canvas.session().shown_document().layers.clone();
        shifted.store = canvas.session().document().store.clone();
        shifted.wobble = ugu_core::ops::Wobble::classic(0.0);
        let mut expected = Pixmap::new(120, 90);
        ugu_render::document::DocumentRenderer::new(0).render(
            &shifted,
            0,
            ugu_render::document::Purpose::Display,
            &mut expected,
        );
        assert!(canvas.display().data_as_u8_slice() == expected.data_as_u8_slice());
        canvas.apply(CanvasInput::End(moved));
        let layer = canvas.session().current_layer();
        let key = canvas.session().key_here(layer).unwrap();
        let near =
            |offset: [f64; 2]| (offset[0] - 10.0).abs() < 1e-6 && (offset[1] - 5.0).abs() < 1e-6;
        assert!(near(key.pose.offset), "{:?}", key.pose.offset);
        assert_eq!(
            canvas.session().undo_label(),
            Some("Move layer on this frame")
        );
        // Esc during a drag puts the layer back.
        let begin = at(&canvas, 55.0, 45.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        let away = at(&canvas, 75.0, 45.0);
        canvas.apply(CanvasInput::Extend(away));
        canvas.escape();
        assert!(canvas.session().posing().is_none());
        assert!(near(canvas.session().key_here(layer).unwrap().pose.offset));
    }

    #[test]
    fn disabled_animation_move_does_not_create_a_key() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[30., 40.], [60., 40.]]);
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        canvas.set_animation_tools(true);
        canvas.allow_animation(false);
        let at = |x| {
            let [x, y] = canvas.to_client([x, 40.]);
            press(x, y)
        };
        let (start, end) = (at(45.), at(55.));
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, start));
        assert!(!canvas.posing_on_canvas());
        canvas.apply(CanvasInput::Extend(end));
        canvas.apply(CanvasInput::End(end));
        assert!(
            canvas
                .session()
                .document()
                .layer(canvas.session().current_layer())
                .unwrap()
                .keys()
                .is_empty()
        );
    }

    #[test]
    fn below_gradient_never_enters_the_existing_outline_cache() {
        let (mut canvas, renders) = animated_canvas();
        let id = canvas.session().current_layer();
        canvas
            .edit(|s| {
                s.update_layer(id, "Outline", |layer| {
                    if let LayerKind::Paint(p) = &mut layer.kind {
                        p.outline = Some(ugu_core::ops::Outline {
                            width: 6.,
                            color: ugu_core::ops::Rgba8([255, 0, 0, 255]),
                        });
                    }
                })
            })
            .unwrap();
        settle(&mut canvas, &renders);
        let [x, y] = canvas.to_client([30., 40.]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        let [x, y] = canvas.to_client([90., 40.]);
        canvas.apply(CanvasInput::Extend(press(x, y)));
        canvas.apply(CanvasInput::End(press(x, y)));
        assert!(canvas.tab.outline_changed.is_some());
        canvas.set_tool(Tool::Gradient).unwrap();
        canvas.begin_gradient([10., 10.]);
        canvas.drag_gradient([100., 70.]);
        canvas.take_upload();
        canvas.escape();
        canvas.take_upload();
        canvas.recomposite_screen([0, 0, 120, 90]);
        assert!(canvas.display().data_as_u8_slice() == full_render(&canvas).data_as_u8_slice());
    }

    #[test]
    fn a_pose_dragged_while_playing_is_keyed_and_playback_goes_on() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[30.0, 40.0], [60.0, 40.0]]);
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        canvas.toggle_playback();
        assert!(canvas.is_playing());
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let begin = at(&canvas, 45.0, 40.0);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, begin));
        canvas.tick(Instant::now());
        assert!(canvas.posing_on_canvas());
        assert!(!canvas.is_playing());
        let moved = at(&canvas, 55.0, 45.0);
        canvas.apply(CanvasInput::Extend(moved));
        canvas.apply(CanvasInput::End(moved));
        assert_eq!(
            canvas.session().undo_label(),
            Some("Move layer on this frame")
        );
        canvas.tick(Instant::now());
        assert!(canvas.is_playing());
    }

    #[test]
    fn the_first_key_turns_about_the_middle_of_the_drawing_and_the_pivot_moves() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 30.0]]);
        settle(&mut canvas, &renders);
        let centre = canvas.drawing_centre().expect("drawn");
        assert!(
            (centre[0] - 30.0).abs() < 8.0 && (centre[1] - 25.0).abs() < 8.0,
            "{centre:?}"
        );
        assert_eq!(canvas.pivot(), None);
        canvas.toggle_key();
        assert_eq!(canvas.pivot(), Some(centre));
        canvas.set_pivot([100.0, 10.0]);
        assert_eq!(canvas.pivot(), Some([100.0, 10.0]));
        assert_eq!(canvas.session().undo_label(), Some("Move pivot"));
    }

    #[test]
    fn an_onion_skin_shows_the_cels_around_on_screen_only() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[20.0, 20.0], [100.0, 70.0]]);
        canvas
            .edit(ugu_session::Session::make_animation_folder)
            .unwrap();
        canvas.step_frame(1);
        canvas.edit(ugu_session::Session::new_cel).unwrap();
        settle(&mut canvas, &renders);
        let full = full_render(&canvas);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());
        canvas.set_onion_skin(true);
        let started = std::time::Instant::now();
        while canvas.display().data_as_u8_slice() == full.data_as_u8_slice() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the onion skin shows"
            );
            if let Ok(rendered) = renders.recv_timeout(Duration::from_millis(100)) {
                canvas.adopt(rendered);
            }
            canvas.sync();
        }
        // Frame 0's stroke shows faintly in red, before this frame.
        let pixel = |pixmap: &Pixmap| {
            let index = (60 * 120 + 85) * 4;
            pixmap.data_as_u8_slice()[index..index + 4].to_vec()
        };
        let tinted = pixel(canvas.display());
        assert!(tinted[0] > tinted[2], "{tinted:?}");
        canvas.allow_animation(false);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());
        canvas.allow_animation(true);
        assert_eq!(pixel(canvas.display()), tinted);
        // What is exported and read is the frame alone.
        assert!(full_render(&canvas).data_as_u8_slice() == full.data_as_u8_slice());
        canvas.set_onion_skin(false);
        assert!(canvas.display().data_as_u8_slice() == full.data_as_u8_slice());
    }

    #[test]
    fn layer_transform_uses_ink_handles_and_one_undo_without_a_selection() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[60., 40.], [90., 60.]]);
        settle(&mut canvas, &renders);
        let before = canvas.session().document().clone();
        canvas.begin_transform();
        let [l, t, r, b] = canvas.selection_bounds().unwrap();
        assert!(l > 0. && l <= 60. && t > 0. && t <= 40. && r >= 90. && b >= 60.);
        canvas.edit(|s| assert!(s.set_transform(ugu_core::ops::Affine::translation(-20., -10.))));
        assert!(canvas.apply_transform());
        settle(&mut canvas, &renders);
        assert!(canvas.session().selection().is_none());
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            full_render(&canvas).data_as_u8_slice()
        );
        assert!(canvas.edit(Session::undo).unwrap());
        assert_eq!(canvas.session().document(), &before);
    }

    #[test]
    fn fill_selection_after_a_pending_transform_settles_the_split_and_matches_full_render() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[60.0, 40.0], [90.0, 60.0]]);
        settle(&mut canvas, &renders);

        canvas.edit(ugu_session::Session::select_all).unwrap();
        canvas.begin_transform();
        // Move pixels left and up so the transform expands the layer's tiles.
        canvas
            .tab
            .session
            .set_transform(ugu_core::ops::Affine::translation(-40.0, -25.0));
        canvas.sync();
        assert!(canvas.tab.preview.is_some());

        canvas.tools_mut().color = ugu_core::ops::Rgba8([20, 140, 220, 255]);
        canvas.fill_selection();
        assert!(canvas.tab.session.pending().is_none());
        assert!(canvas.tab.preview.is_none());
        assert!(canvas.tab.session.take_ended().is_none());
        settle(&mut canvas, &renders);

        let full = full_render(&canvas);
        assert_eq!(canvas.display().data_as_u8_slice(), full.data_as_u8_slice());
    }

    #[test]
    fn command_shift_keeps_move_and_eyedropper_gestures() {
        let (mut c, rx) = animated_canvas();
        let ink = c.session().current_layer();
        stroke_through(&mut c, &[[30., 40.], [60., 40.]]);
        c.edit(Session::add_layer).unwrap();
        c.edit(|s| s.toggle_layer_selected(ink)).unwrap();
        settle(&mut c, &rx);
        let [x, y] = c.to_client([45., 40.]);
        c.set_command(true);
        c.set_modifiers(true, false);
        let begin = || CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, press(x, y));
        c.set_tool(Tool::Eyedropper).unwrap();
        c.apply(begin());
        assert!(matches!(c.interaction, Interaction::Picking(_)));
        c.apply(CanvasInput::End(press(x, y)));
        assert_eq!(c.session().selected_layers().len(), 2);

        c.set_tool(Tool::Move).unwrap();
        c.apply(begin());
        assert!(c.posing_on_canvas());
        assert_eq!(c.session().selected_layers().len(), 2);
        let [u, v] = c.to_client([55., 42.]);
        c.apply(CanvasInput::End(press(u, v)));
        assert_eq!(c.session().key_here(ink).unwrap().pose.offset, [10., 0.]);
        c.allow_animation(false);
        c.edit(|s| s.select_layer(ink)).unwrap();
        settle(&mut c, &rx);
        c.apply(begin());
        assert!(matches!(c.interaction, Interaction::StillMoving { .. }));
        c.apply(CanvasInput::Cancel);
    }

    #[test]
    fn command_click_picks_ink_without_drawing_or_switching_tools() {
        let (mut canvas, renders) = animated_canvas();
        let ink = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 20.0]]);
        canvas.edit(Session::add_layer).unwrap();
        settle(&mut canvas, &renders);
        let revision = canvas.session().revision();
        let tool = canvas.tool();
        let [x, y] = canvas.to_client([30.0, 20.0]);
        canvas.set_modifiers(true, false);
        canvas.set_command(true);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        canvas.apply(CanvasInput::End(press(x, y)));
        assert_eq!(canvas.session().current_layer(), ink);
        assert_eq!(canvas.session().revision(), revision);
        assert_eq!(canvas.tool(), tool);
    }

    #[test]
    fn command_click_waits_for_the_current_frame_before_picking_a_layer() {
        for playing in [true, false] {
            let (mut canvas, renders) = animated_canvas();
            let ink = canvas.session().current_layer();
            stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 20.0]]);
            canvas.edit(Session::add_layer).unwrap();
            settle(&mut canvas, &renders);
            canvas.toggle_playback();
            if !playing {
                canvas.toggle_playback();
            }
            let [x, y] = canvas.to_client([30.0, 20.0]);
            canvas.set_modifiers(true, false);
            canvas.set_command(true);
            canvas.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Mouse,
                press(x, y),
            ));
            canvas.apply(CanvasInput::End(press(x, y)));
            canvas.tick(Instant::now());
            assert!(!canvas.is_playing());
            canvas.sync();
            while canvas.tab.split.is_none() {
                canvas.adopt(renders.recv_timeout(Duration::from_secs(10)).unwrap());
            }
            canvas.sync();
            assert_eq!(canvas.session().current_layer(), ink);
            canvas.tick(Instant::now());
            assert_eq!(canvas.is_playing(), playing);
        }
    }

    fn force_split(canvas: &mut Canvas, streamed: bool) {
        let mut renderer = ugu_render::document::DocumentRenderer::new(0);
        if streamed {
            renderer.set_surface_budget(0);
        }
        let mut display = full_render(canvas);
        let session = canvas.session();
        let plan =
            RenderPlan::new(session.document(), Purpose::Display, session.frame()).without_wobble();
        let split = renderer
            .split_plan(
                session.document(),
                session.current_layer(),
                plan,
                None,
                &mut display,
            )
            .unwrap();
        assert_eq!(split.layers.is_none(), streamed);
        canvas.tab.split = Some((canvas.key(), split));
        canvas.tab.display = display;
    }

    fn colored_rect(session: &mut Session, from: [f64; 2], to: [f64; 2], color: [u8; 4]) {
        let tools = Tools {
            color: ugu_core::ops::Rgba8(color),
            ..Tools::default()
        };
        session.begin_selection(ugu_session::ShapeKind::Rectangle, from, Combine::Replace);
        session.end_selection(&tools, to).unwrap();
        session.fill_selection(&tools).unwrap();
        session.deselect().unwrap();
    }

    #[test]
    fn layer_hits_respect_inverted_and_ordinary_paint_and_group_masks_on_both_paths() {
        for group in [false, true] {
            let mut c = Canvas::new(Document::new([32, 24]), |_| {});
            c.edit(|s| {
                colored_rect(s, [0., 0.], [32., 24.], [255, 0, 0, 255]);
                s.add_layer().unwrap();
                colored_rect(s, [0., 0.], [32., 24.], [0, 0, 255, 255]);
                if group {
                    s.add_group().unwrap();
                    s.select_layer(LayerId(3)).unwrap();
                }
                let tools = Tools::default();
                s.begin_selection(
                    ugu_session::ShapeKind::Rectangle,
                    [4., 4.],
                    Combine::Replace,
                );
                s.end_selection(&tools, [16., 20.]).unwrap();
                s.create_layer_mask(true, true).unwrap();
                s.select_layer(LayerId(1)).unwrap();
            });
            for inverted in [false, true] {
                let layer = if group { LayerId(3) } else { LayerId(2) };
                c.edit(|s| {
                    s.update_layer(layer, "Invert mask", |l| {
                        l.mask.as_mut().unwrap().inverted = inverted
                    })
                })
                .unwrap();
                for streamed in [false, true] {
                    force_split(&mut c, streamed);
                    for x in [8, 20] {
                        let expected = if (x < 16) != inverted {
                            LayerId(2)
                        } else {
                            LayerId(1)
                        };
                        assert_eq!(
                            c.layer_at_document_point([x as f64 + 0.5, 9.5], false),
                            Some(expected),
                            "group={group}, inverted={inverted}, streamed={streamed}, x={x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn current_layer_pick_never_uses_a_stale_split_or_the_composite() {
        let mut c = Canvas::new(Document::new([32, 24]), |_| {});
        c.set_area([0, 0, 32, 24]);
        c.edit(|s| {
            colored_rect(s, [0., 0.], [32., 24.], [0, 0, 255, 255]);
            s.add_layer().unwrap();
            colored_rect(s, [4., 4.], [8., 8.], [255, 0, 0, 255]);
        });
        force_split(&mut c, false);
        c.tools_mut().pick_source = ugu_session::PickSource::CurrentLayer;
        c.tools_mut().color = ugu_core::ops::Rgba8([0, 255, 0, 255]);
        c.tab.split = None;
        c.pick(c.to_client([1.5, 1.5]));
        assert_eq!(
            c.tools.color.0,
            [0, 255, 0, 255],
            "transparent paint over a blue layer"
        );
        c.pick(c.to_client([5.5, 5.5]));
        assert_eq!(c.tools.color.0, [255, 0, 0, 255]);
        force_split(&mut c, true);
        c.edit(|s| colored_rect(s, [4., 4.], [8., 8.], [255, 255, 0, 255]));
        c.pick(c.to_client([5.5, 5.5]));
        assert_eq!(
            c.tools.color.0,
            [255, 255, 0, 255],
            "split belongs to an older revision"
        );
    }

    #[test]
    fn current_layer_eyedropper_reads_the_shown_keyed_pixel() {
        let mut c = Canvas::new(Document::new([32, 24]), |_| {});
        c.set_area([0, 0, 32, 24]);
        c.edit(|s| {
            colored_rect(s, [1., 3.], [4., 6.], [255, 0, 0, 255]);
            colored_rect(s, [12., 3.], [15., 6.], [0, 0, 255, 255]);
            s.update_layer(LayerId(1), "Key", |l| {
                l.keys_mut().set(ugu_core::keys::Key {
                    frame: 0,
                    pose: ugu_core::keys::Pose {
                        offset: [11., 0.],
                        ..ugu_core::keys::Pose::REST
                    },
                    ease: ugu_core::keys::Ease::Linear,
                })
            })
            .unwrap();
        });
        c.tools_mut().pick_source = ugu_session::PickSource::CurrentLayer;
        for streamed in [false, true] {
            force_split(&mut c, streamed);
            c.tools_mut().color = ugu_core::ops::Rgba8([0, 255, 0, 255]);
            c.pick(c.to_client([13.5, 4.5]));
            assert_eq!(c.tools.color.0, [255, 0, 0, 255]);
            c.pick(c.to_client([2.5, 4.5]));
            assert_eq!(
                c.tools.color.0,
                [255, 0, 0, 255],
                "transparent does not pick the background"
            );
        }
    }

    #[test]
    fn enclose_and_fill_reads_the_marked_art_even_before_the_split_is_ready() {
        let mut expected = None;
        for streamed in [Some(false), Some(true), None] {
            let mut c = Canvas::new(Document::new([32, 24]), |_| {});
            c.edit(|s| {
                s.add_layer().unwrap();
                for (a, b) in [
                    ([6., 4.], [26., 5.]),
                    ([6., 19.], [26., 20.]),
                    ([6., 4.], [7., 20.]),
                    ([25., 4.], [26., 20.]),
                ] {
                    colored_rect(s, a, b, [255, 0, 0, 255]);
                }
                s.update_layer(LayerId(2), "Reference", |layer| layer.reference = true)
                    .unwrap();
                s.select_layer(LayerId(1)).unwrap();
            });
            if let Some(streamed) = streamed {
                force_split(&mut c, streamed);
            }
            let tools = c.tools_mut();
            tools.lasso_paints = true;
            tools.fill.enclose_and_fill = true;
            tools.fill.reads = Reads::Marked;
            tools.selection_shape = ugu_session::ShapeKind::Polyline;
            tools.color = ugu_core::ops::Rgba8([0, 0, 255, 255]);
            c.edit(|s| {
                for p in [[2., 1.], [30., 1.], [30., 23.], [2., 23.]] {
                    s.add_polyline_vertex(p, Combine::Replace);
                }
            });
            assert!(c.commit_polyline());
            let image = full_render(&c);
            let pixels = image.data_as_u8_slice().as_chunks::<4>().0;
            assert_eq!(
                pixels.iter().filter(|&&p| p == [0, 0, 255, 255]).count(),
                252,
                "{streamed:?}"
            );
            assert_eq!(
                expected.get_or_insert_with(|| pixels.to_vec()).as_slice(),
                pixels
            );
        }
    }

    #[test]
    fn the_move_box_fits_the_drawn_pixels_and_auto_select_picks_layers_by_pixel() {
        let (mut canvas, renders) = animated_canvas();
        // Layer 1: a stroke near the top-left (x ~20..40, y ~20).
        let l1 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 20.0]]);
        // Layer 2: a stroke near the bottom-right (x ~75..100, y ~65).
        canvas.edit(Session::add_layer).unwrap();
        let l2 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[75.0, 65.0], [100.0, 65.0]]);
        settle(&mut canvas, &renders);

        canvas.set_tool(Tool::Move).unwrap();
        // 1) Bounding box fits Layer 2's painted pixels, not the whole 120x90 canvas.
        let corners = canvas.pose_box().expect("move box shown");
        let xs = corners.iter().map(|p| p[0]);
        let ys = corners.iter().map(|p| p[1]);
        let min_x = xs.clone().fold(f64::INFINITY, f64::min);
        let max_x = xs.fold(f64::NEG_INFINITY, f64::max);
        let min_y = ys.clone().fold(f64::INFINITY, f64::min);
        let max_y = ys.fold(f64::NEG_INFINITY, f64::max);
        assert!(min_x >= 65.0 && max_x <= 110.0, "x bounds {min_x}..{max_x}");
        assert!(min_y >= 55.0 && max_y <= 75.0, "y bounds {min_y}..{max_y}");

        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };

        // 2) Hovering over Layer 1's pixels shows its hover outline; hovering
        //    over already-selected Layer 2 does not.
        assert!(
            canvas
                .pose_hover_box(canvas.to_client([30.0, 20.0]))
                .is_some()
        );
        assert!(
            canvas
                .pose_hover_box(canvas.to_client([85.0, 65.0]))
                .is_none()
        );

        // 3) Plain clicking Layer 1's pixel selects Layer 1 without creating a key.
        let rev_before = canvas.session().revision();
        let click_l1 = at(&canvas, 30.0, 20.0);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            click_l1,
        ));
        canvas.apply(CanvasInput::End(click_l1));
        assert_eq!(canvas.session().current_layer(), l1);
        assert_eq!(canvas.session().revision(), rev_before);
        assert!(canvas.session().key_here(l1).is_none());

        // 4) Turning auto-select off keeps Layer 1 selected when clicking Layer 2.
        canvas.tools_mut().move_auto_select = false;
        let click_l2 = at(&canvas, 85.0, 65.0);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            click_l2,
        ));
        canvas.apply(CanvasInput::End(click_l2));
        assert_eq!(canvas.session().current_layer(), l1);
        canvas.tools_mut().move_auto_select = true;

        // 5) Locking Layer 2 makes auto-select skip it.
        canvas
            .edit(|session| session.update_layer(l2, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        settle(&mut canvas, &renders);
        assert_eq!(canvas.layer_at_document_point([85.0, 65.0], true), None);
        canvas
            .edit(|session| session.update_layer(l2, "Lock layer", |layer| layer.locked = false))
            .unwrap();
        settle(&mut canvas, &renders);

        // 6) Shift+clicking Layer 2 on the canvas selects both [l1, l2], and
        //    dragging moves both together in a single undo step.
        canvas.set_modifiers(true, false);
        let shift_l2 = at(&canvas, 85.0, 65.0);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            shift_l2,
        ));
        canvas.apply(CanvasInput::End(shift_l2));
        canvas.set_modifiers(false, false);
        assert_eq!(canvas.session().selected_layers(), &[l1, l2]);
        assert_eq!(canvas.pose_selected_boxes().len(), 2);

        let drag_start = at(&canvas, 85.0, 65.0);
        let drag_end = at(&canvas, 95.0, 70.0);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            drag_start,
        ));
        canvas.apply(CanvasInput::Extend(drag_end));
        canvas.apply(CanvasInput::End(drag_end));
        assert_eq!(
            canvas.session().undo_label(),
            Some("Move layers on this frame")
        );
        for id in [l1, l2] {
            let offset = canvas.session().key_here(id).unwrap().pose.offset;
            assert!(
                (offset[0] - 10.0).abs() < 1e-6 && (offset[1] - 5.0).abs() < 1e-6,
                "layer {id:?} offset {offset:?}"
            );
        }
        // Single undo reverts both layers at once.
        canvas.edit(Session::undo).unwrap();
        assert!(canvas.session().key_here(l1).is_none());
        assert!(canvas.session().key_here(l2).is_none());

        // Plain clicking Layer 1 inside a multi-selection without dragging
        // narrows selection back to Layer 1 alone.
        settle(&mut canvas, &renders);
        let narrow = at(&canvas, 30.0, 20.0);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            narrow,
        ));
        canvas.apply(CanvasInput::End(narrow));
        assert_eq!(canvas.session().selected_layers(), &[l1]);
    }

    #[test]
    fn clipped_hit_test_and_multi_layer_rotate_and_scale_are_exact() {
        let (mut canvas, renders) = animated_canvas();
        // Base layer 1: stroke on left side (x 20..40, y 45).
        let base = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 45.0], [40.0, 45.0]]);
        // Clipped layer 2: stroke spanning x 20..90, y 45, clipped to base.
        canvas.edit(Session::add_layer).unwrap();
        let clipped = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 45.0], [90.0, 45.0]]);
        canvas
            .edit(|session| {
                session.update_layer(clipped, "Clip", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.clip_to_below = true;
                    }
                })
            })
            .unwrap();
        settle(&mut canvas, &renders);

        // Over base (x=30), clipped layer is visible and hits; outside base
        // (x=80), clipped pixels are masked out so hit-test returns None.
        assert_eq!(
            canvas.layer_at_document_point([30.0, 45.0], true),
            Some(clipped)
        );
        assert_eq!(canvas.layer_at_document_point([80.0, 45.0], true), None);

        // Unclip layer 2 so we can test multi-layer scale and rotate on [base, clipped].
        canvas
            .edit(|session| {
                session.update_layer(clipped, "Unclip", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.clip_to_below = false;
                    }
                })
            })
            .unwrap();
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        canvas.edit_settled(|session| session.select_layer(base));
        canvas.edit_settled(|session| session.toggle_layer_selected(clipped));
        assert_eq!(canvas.session().selected_layers(), &[base, clipped]);

        let corners = canvas.pose_box().expect("combined box");
        let handle = corners[1]; // top-right corner
        let centre = [
            (corners[0][0] + corners[2][0]) / 2.0,
            (corners[0][1] + corners[2][1]) / 2.0,
        ];
        // Scale by 2x around the combined box centre.
        let doubled = [
            centre[0] + (handle[0] - centre[0]) * 2.0,
            centre[1] + (handle[1] - centre[1]) * 2.0,
        ];
        let at = |canvas: &super::Canvas, pt: [f64; 2]| {
            let [x, y] = canvas.to_client(pt);
            press(x, y)
        };
        let p0 = at(&canvas, handle);
        let p1 = at(&canvas, doubled);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, p0));
        canvas.apply(CanvasInput::Extend(p1));
        canvas.apply(CanvasInput::End(p1));
        for id in [base, clipped] {
            let scale = canvas.session().key_here(id).unwrap().pose.scale;
            assert!((scale - 2.0).abs() < 1e-3, "layer {id:?} scale {scale}");
        }
        canvas.edit(Session::undo).unwrap();

        // Filter layer shows no pose box.
        canvas
            .edit(|session| session.add_filter_layer(ugu_core::filter::Effect::new_screentone()))
            .unwrap();
        assert!(canvas.pose_box().is_none());
    }

    #[test]
    fn a_thin_stroke_box_moves_from_its_interior_and_scales_from_its_handles() {
        for _ in 0..20 {
            let (mut canvas, renders) = animated_canvas();
            stroke_through(&mut canvas, &[[30.0, 40.0], [60.0, 40.0]]);
            settle(&mut canvas, &renders);
            canvas.set_tool(Tool::Move).unwrap();
            let centre = canvas.drawing_centre().expect("drawn");
            assert_eq!(
                canvas.pose_grip_at(canvas.to_client(centre)),
                Some(Grip::Move),
                "centre {centre:?} should move, not scale"
            );
            assert_eq!(
                canvas.pose_grip_at(canvas.to_client([45.0, 40.0])),
                Some(Grip::Move),
                "stroke midpoint should move even with wobble"
            );
            let corners = canvas.pose_box().expect("box");
            assert_eq!(
                canvas.pose_grip_at(canvas.to_client(corners[1])),
                Some(Grip::Scale(HANDLES[1])),
                "exact corner should scale"
            );
            let outside_corner = [corners[1][0] + 3.0, corners[1][1] - 3.0];
            assert_eq!(
                canvas.pose_grip_at(canvas.to_client(outside_corner)),
                Some(Grip::Scale(HANDLES[1])),
                "just outside corner should scale"
            );
        }
    }

    #[test]
    fn move_grips_respect_active_tool_pending_transform_1px_dots_and_locked_mix() {
        let (mut canvas, renders) = animated_canvas();
        // Pixel mode 1x1 dot so the painted box is 1x1.
        canvas.edit(|session| session.set_pixel_mode(true)).unwrap();
        let l1 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[40.0, 40.0]]);
        settle(&mut canvas, &renders);

        // Outside Tool::Move, pose_grip_at must return None even over a pixel.
        assert_eq!(canvas.tool(), Tool::Pen);
        assert_eq!(canvas.pose_grip_at(canvas.to_client([40.5, 40.5])), None);

        canvas.set_tool(Tool::Move).unwrap();
        // Center of a 1x1 pixel dot is draggable for Move, not Scale.
        let centre = canvas.drawing_centre().expect("dot");
        assert_eq!(
            canvas.pose_grip_at(canvas.to_client(centre)),
            Some(Grip::Move)
        );

        // During a pending transform, Move overlays and grips stay hidden.
        canvas.edit(Session::select_all).unwrap();
        canvas.begin_transform();
        assert!(canvas.pose_box().is_none());
        assert!(canvas.pose_grip_at(canvas.to_client(centre)).is_none());
        assert!(canvas.pose_hover_box(canvas.to_client(centre)).is_none());
        canvas.escape();

        // Mixed [unlocked l1, locked l2] selection: clicking unlocked l1 narrows to l1.
        canvas.edit(Session::add_layer).unwrap();
        let l2 = canvas.session().current_layer();
        canvas
            .edit(|session| session.update_layer(l2, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        canvas.edit_settled(|session| session.select_layer(l1));
        canvas.edit_settled(|session| session.toggle_layer_selected(l2));
        settle(&mut canvas, &renders);
        let [x, y] = canvas.to_client(centre);
        let click = press(x, y);
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, click));
        canvas.apply(CanvasInput::End(click));
        assert_eq!(canvas.session().selected_layers(), &[l1]);
    }

    #[test]
    fn a_pen_click_that_wobbles_keys_nothing_and_a_mouse_nudge_still_moves() {
        let (mut canvas, renders) = animated_canvas();
        let l1 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 20.0]]);
        canvas.edit(Session::add_layer).unwrap();
        let l2 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[75.0, 65.0], [100.0, 65.0]]);
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        canvas.edit_settled(|session| session.toggle_layer_selected(l1));
        assert_eq!(canvas.session().selected_layers(), &[l2, l1]);
        let revision = canvas.session().revision();

        // A pen tap on Layer 1 that wobbles a pixel is a click: it narrows
        // the selection and keys nothing.
        let [x, y] = canvas.to_client([30.0, 20.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Pen,
            press(x, y),
        ));
        canvas.apply(CanvasInput::Extend(press(x + 1.0, y)));
        canvas.apply(CanvasInput::End(press(x + 1.0, y + 1.0)));
        assert_eq!(canvas.session().revision(), revision);
        assert_eq!(canvas.session().selected_layers(), &[l1]);

        // A mouse nudge of one pixel moves the layer.
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        canvas.apply(CanvasInput::Extend(press(x + 1.0, y)));
        canvas.apply(CanvasInput::End(press(x + 1.0, y)));
        assert!(canvas.session().key_here(l1).is_some());
        canvas.edit(Session::undo).unwrap();

        // A pen drag past the wobble moves by all of it.
        let far = canvas.to_client([40.0, 25.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Pen,
            press(x, y),
        ));
        canvas.apply(CanvasInput::Extend(press(far[0], far[1])));
        canvas.apply(CanvasInput::End(press(far[0], far[1])));
        let offset = canvas.session().key_here(l1).unwrap().pose.offset;
        assert!((offset[0] - 10.0).abs() < 1e-6 && (offset[1] - 5.0).abs() < 1e-6);
    }

    #[test]
    fn dragging_an_unlocked_layer_out_of_a_selection_with_a_locked_one_moves_it() {
        let (mut canvas, renders) = animated_canvas();
        let l1 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[20.0, 20.0], [40.0, 20.0]]);
        canvas.edit(Session::add_layer).unwrap();
        let l2 = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[75.0, 65.0], [100.0, 65.0]]);
        canvas
            .edit(|session| session.update_layer(l2, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        canvas.edit_settled(|session| session.select_layer(l1));
        canvas.edit_settled(|session| session.toggle_layer_selected(l2));
        let at = |canvas: &super::Canvas, x: f64, y: f64| {
            let [x, y] = canvas.to_client([x, y]);
            press(x, y)
        };
        let (from, to) = (at(&canvas, 30.0, 20.0), at(&canvas, 40.0, 25.0));
        canvas.apply(CanvasInput::Begin(Gesture::Draw, PointerKind::Mouse, from));
        canvas.apply(CanvasInput::Extend(to));
        canvas.apply(CanvasInput::End(to));
        assert_eq!(canvas.session().selected_layers(), &[l1]);
        assert!(canvas.notice.is_none(), "{:?}", canvas.notice);
        let offset = canvas.session().key_here(l1).unwrap().pose.offset;
        assert!((offset[0] - 10.0).abs() < 1e-6 && (offset[1] - 5.0).abs() < 1e-6);
        assert!(canvas.session().key_here(l2).is_none());
    }

    #[test]
    fn pen_eraser_end_erases_from_every_tool() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[20.0, 40.0], [100.0, 40.0]]);
        settle(&mut canvas, &renders);
        let layer = canvas.session().current_layer();
        for tool in [
            Tool::Fill,
            Tool::Select,
            Tool::Move,
            Tool::Eyedropper,
            Tool::Blend,
            Tool::Shape,
            Tool::Wand,
            Tool::Symmetry,
        ] {
            canvas.set_tool(tool).unwrap();
            let before = layer_ops(canvas.session().document(), layer).len();
            let [x0, y0] = canvas.to_client([30.0, 40.0]);
            let [x1, y1] = canvas.to_client([50.0, 40.0]);
            let inverted = |x, y| PointerSample {
                inverted: true,
                ..press(x, y)
            };
            canvas.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Pen,
                inverted(x0, y0),
            ));
            canvas.apply(CanvasInput::Extend(inverted(x1, y1)));
            canvas.apply(CanvasInput::End(inverted(x1, y1)));
            let ops = layer_ops(canvas.session().document(), layer);
            assert_eq!(
                ops.len(),
                before + 1,
                "tool {tool:?} should erase with pen tail"
            );
            assert!(
                matches!(ops.last(), Some(Op::Erase { .. })),
                "tool {tool:?} should commit Op::Erase"
            );
        }
    }

    #[test]
    fn quick_layer_clicks_all_count_even_while_waiting_for_the_frame() {
        for waiting in [false, true] {
            let (mut c, renders) = animated_canvas();
            let mut ids = Vec::new();
            for x in [15., 55., 95.] {
                ids.push(c.session().current_layer());
                stroke_through(&mut c, &[[x - 5., 40.], [x + 5., 40.]]);
                c.edit(Session::add_layer).unwrap();
            }
            let start = c.session().current_layer();
            settle(&mut c, &renders);
            let click = |c: &mut super::Canvas, x: f64, modifiers: (bool, bool)| {
                let [x, y] = c.to_client([x, 40.]);
                c.set_modifiers(modifiers.0, modifiers.1);
                c.apply(CanvasInput::Begin(
                    Gesture::Layer,
                    PointerKind::Mouse,
                    press(x, y),
                ));
                c.apply(CanvasInput::End(press(x, y)));
            };
            let forget = |c: &mut super::Canvas| {
                if waiting {
                    c.tab.split = None;
                }
            };
            let (none, add, subtract) = ((false, false), (true, false), (false, true));

            forget(&mut c);
            for x in [15., 55., 95.] {
                click(&mut c, x, add);
            }
            // Each click keeps the mode it was made with.
            click(&mut c, 55., subtract);
            assert_eq!(c.tab.layer_pick.is_some(), waiting);
            settle(&mut c, &renders);
            c.sync();
            assert_eq!(
                c.session().selected_layers(),
                &[start, ids[0], ids[2]],
                "waiting={waiting}"
            );

            // A plain click starts over; one that adds builds on it.
            forget(&mut c);
            click(&mut c, 95., add);
            click(&mut c, 15., none);
            click(&mut c, 55., add);
            settle(&mut c, &renders);
            c.sync();
            assert_eq!(
                c.session().selected_layers(),
                &[ids[0], ids[1]],
                "waiting={waiting}"
            );

            // Any other gesture still drops what was waiting.
            if waiting {
                forget(&mut c);
                click(&mut c, 95., add);
                c.set_modifiers(false, false);
                let [x, y] = c.to_client([60., 70.]);
                c.apply(CanvasInput::Begin(
                    Gesture::Pan,
                    PointerKind::Mouse,
                    press(x, y),
                ));
                c.apply(CanvasInput::End(press(x, y)));
                settle(&mut c, &renders);
                c.sync();
                assert_eq!(c.session().selected_layers(), &[ids[0], ids[1]]);
            }
        }
    }

    #[test]
    fn layer_drag_keeps_every_hit_even_while_waiting_for_the_frame() {
        for waiting in [false, true] {
            let (mut c, renders) = animated_canvas();
            let mut ids = Vec::new();
            for x in [15., 55., 95.] {
                ids.push(c.session().current_layer());
                stroke_through(&mut c, &[[x - 5., 40.], [x + 5., 40.]]);
                c.edit(Session::add_layer).unwrap();
            }
            let start = c.session().current_layer();
            settle(&mut c, &renders);
            let [first, middle, last] = [15., 55., 95.].map(|x| {
                let [x, y] = c.to_client([x, 40.]);
                press(x, y)
            });
            if waiting {
                c.tab.split = None;
            }
            c.set_modifiers(true, false);
            c.apply(CanvasInput::Begin(
                Gesture::Layer,
                PointerKind::Mouse,
                first,
            ));
            c.apply(CanvasInput::Extend(middle));
            c.apply(CanvasInput::Extend(last));
            c.apply(CanvasInput::End(last));
            if waiting {
                assert_eq!(c.session().selected_layers(), &[start]);
                settle(&mut c, &renders);
                c.sync();
            }
            assert_eq!(
                c.session().selected_layers(),
                &[start, ids[0], ids[1], ids[2]]
            );
            // Remove in reverse order, including a hit at release only.
            c.set_modifiers(false, true);
            c.apply(CanvasInput::Begin(Gesture::Layer, PointerKind::Mouse, last));
            c.apply(CanvasInput::Extend(middle));
            c.apply(CanvasInput::End(first));
            assert_eq!(c.session().selected_layers(), &[start]);
        }
    }

    #[test]
    fn layer_drag_replaces_with_the_last_hit_and_ignores_empty_space() {
        let (mut c, renders) = animated_canvas();
        let left = c.session().current_layer();
        stroke_through(&mut c, &[[10., 40.], [20., 40.]]);
        c.edit(Session::add_layer).unwrap();
        let right = c.session().current_layer();
        stroke_through(&mut c, &[[90., 40.], [100., 40.]]);
        settle(&mut c, &renders);
        let [first, last, empty] = [15., 95., 55.].map(|x| {
            let [x, y] = c.to_client([x, 40.]);
            press(x, y)
        });
        for gesture in [Gesture::Layer, Gesture::Draw] {
            let command = gesture == Gesture::Draw;
            c.set_command(command);
            c.set_modifiers(command, false);
            for release_only in [true, false] {
                c.apply(CanvasInput::Begin(gesture, PointerKind::Mouse, first));
                assert_eq!(c.session().current_layer(), left);
                if release_only {
                    c.apply(CanvasInput::End(last));
                } else {
                    c.apply(CanvasInput::Extend(last));
                    c.apply(CanvasInput::Extend(empty));
                    c.apply(CanvasInput::End(empty));
                }
                assert_eq!(c.session().selected_layers(), &[right]);
            }
        }
    }

    fn command_drag(c: &mut Canvas, tool: Tool) {
        c.set_tool(tool).unwrap();
        c.set_command(true);
        let [x, y] = c.to_client([45., 40.]);
        let [tx, ty] = c.to_client([55., 45.]);
        c.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        c.apply(CanvasInput::Extend(press(tx, ty)));
        c.apply(CanvasInput::End(press(tx, ty)));
    }

    #[test]
    fn command_drag_animates_the_layer_without_changing_its_pixels() {
        for tool in [Tool::Move, Tool::Pen, Tool::Wand] {
            for auto in [true, false] {
                let (mut c, renders) = animated_canvas();
                let id = c.session().current_layer();
                stroke_through(&mut c, &[[30., 40.], [60., 40.]]);
                settle(&mut c, &renders);
                c.tools_mut().move_auto_select = auto;
                let before = layer_ops(c.session().document(), id).len();
                command_drag(&mut c, tool);
                assert_eq!(layer_ops(c.session().document(), id).len(), before);
                let pose = c.session().key_here(id).expect("key at current frame").pose;
                assert_eq!(pose.offset, [10., 5.], "{tool:?} auto={auto}");
                c.edit(Session::undo).unwrap();
                assert!(c.session().key_here(id).is_none());
                c.edit(Session::redo).unwrap();
                assert_eq!(c.session().key_here(id).unwrap().pose, pose);
                settle(&mut c, &renders);
                assert_eq!(
                    max_difference(c.display(), &full_render_for(&c, Purpose::Export)),
                    0
                );
                let doc = c.session().document();
                let bytes =
                    ugu_io::write::write(doc, [3; 16], std::io::Cursor::new(Vec::new())).unwrap();
                assert!(ugu_io::read::read(bytes).unwrap().0 == *doc);
            }
        }
    }

    #[test]
    fn rename_only_reuses_pixels_from_the_current_revision() {
        let (mut c, renders) = animated_canvas();
        let id = c.session().current_layer();
        c.edit(|s| colored_rect(s, [1., 1.], [6., 6.], [255, 0, 0, 255]));
        c.rename_layer(id, "Ink".into());
        assert!(!c.layer_hits_ready(c.key()));
        settle(&mut c, &renders);
        c.rename_layer(id, "Outline".into());
        assert!(c.layer_hits_ready(c.key()));
        assert_eq!(
            max_difference(c.display(), &full_render_for(&c, Purpose::Export)),
            0
        );
        c.select_drawn(id, Combine::Replace);
        assert_eq!(c.session().selection().unwrap().mask().bounds, [1, 1, 5, 5]);
        c.edit(Session::undo).unwrap();
        c.edit(Session::undo).unwrap();
        assert_eq!(c.session().document().layer(id).unwrap().name, "Ink");
    }

    #[test]
    fn wand_moves_groups_but_does_not_key_filters() {
        let (mut c, renders) = animated_canvas();
        stroke_through(&mut c, &[[30., 40.], [60., 40.]]);
        c.edit(Session::add_group).unwrap();
        let group = c.session().document().layers[0].id;
        c.edit(|s| s.select_layer(group)).unwrap();
        settle(&mut c, &renders);
        command_drag(&mut c, Tool::Wand);
        assert_eq!(c.session().key_here(group).unwrap().pose.offset, [10., 5.]);
        c.edit(|s| s.add_filter_layer(ugu_core::filter::Effect::new_screentone()))
            .unwrap();
        settle(&mut c, &renders);
        let revision = c.session().revision();
        command_drag(&mut c, Tool::Wand);
        assert_eq!(c.session().revision(), revision);
    }

    #[test]
    fn wand_moves_selected_ink_and_still_layers_without_keys() {
        for selection in [true, false] {
            let (mut c, renders) = animated_canvas();
            stroke_through(&mut c, &[[30., 40.], [60., 40.]]);
            if selection {
                c.edit(|s| {
                    s.begin_selection(
                        ugu_session::ShapeKind::Rectangle,
                        [25., 30.],
                        Combine::Replace,
                    );
                    s.end_selection(&Tools::default(), [65., 50.])
                })
                .unwrap();
            } else {
                c.allow_animation(false);
            }
            settle(&mut c, &renders);
            let id = c.session().current_layer();
            command_drag(&mut c, Tool::Wand);
            assert!(c.session().key_here(id).is_none());
            assert!(matches!(
                layer_ops(c.session().document(), id).last(),
                Some(Op::TransformSelection { .. })
            ));
            if selection {
                assert_eq!(
                    c.session().selection().unwrap().mask().bounds,
                    [35, 35, 40, 20]
                );
                c.edit(Session::undo).unwrap();
                assert_eq!(
                    c.session().selection().unwrap().mask().bounds,
                    [25, 30, 40, 20]
                );
            }
        }
    }

    #[test]
    fn clip_studio_move_and_layer_modifiers() {
        let (mut c, renders) = animated_canvas();
        c.set_animation_tools(false);
        let ink = c.session().current_layer();
        stroke_through(&mut c, &[[30., 40.], [60., 40.]]);
        c.edit(Session::add_layer).unwrap();
        settle(&mut c, &renders);
        let [x, y] = c.to_client([45., 40.]);
        for (shift, alt, count) in [(true, false, 2), (false, true, 1), (false, false, 1)] {
            c.set_modifiers(shift, alt);
            c.apply(CanvasInput::Begin(
                Gesture::Layer,
                PointerKind::Mouse,
                press(x, y),
            ));
            c.apply(CanvasInput::End(press(x, y)));
            settle(&mut c, &renders);
            assert_eq!(c.session().selected_layers().len(), count);
        }
        assert_eq!(c.session().current_layer(), ink);
        c.set_tool(Tool::Move).unwrap();
        c.set_modifiers(true, true);
        assert_eq!(c.combine(), ugu_core::selection::Combine::Intersect);
        let [tx, ty] = c.to_client([95., 45.]);
        c.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        c.apply(CanvasInput::Extend(press(tx, ty)));
        let pending = c.session().pending().unwrap();
        assert!(pending.keep_source);
        assert_eq!(
            pending.transform,
            ugu_core::ops::Affine::translation(50., 0.)
        );
        c.apply(CanvasInput::End(press(tx, ty)));
        settle(&mut c, &renders);
        assert_eq!(
            c.display().data_as_u8_slice(),
            full_render(&c).data_as_u8_slice()
        );
        for p in [[45., 40.], [95., 40.]] {
            assert_eq!(c.layer_at_document_point(p, true), Some(ink));
        }
    }

    #[test]
    fn still_move_and_arrow_nudge_translate_without_creating_keyframes() {
        let (mut canvas, renders) = animated_canvas();
        canvas.set_animation_tools(false);
        let layer = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[30.0, 40.0], [60.0, 40.0]]);
        settle(&mut canvas, &renders);
        canvas.set_tool(Tool::Move).unwrap();
        let [x0, y0] = canvas.to_client([45.0, 40.0]);
        let [x1, y1] = canvas.to_client([55.0, 45.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x0, y0),
        ));
        canvas.apply(CanvasInput::Extend(press(x1, y1)));
        canvas.apply(CanvasInput::End(press(x1, y1)));
        assert!(canvas.session().key_here(layer).is_none());
        assert!(matches!(
            layer_ops(canvas.session().document(), layer).last(),
            Some(Op::TransformSelection { .. })
        ));
        // Arrow nudge translates without keyframes too.
        canvas.nudge_layer(10.0, -5.0);
        assert!(canvas.session().key_here(layer).is_none());
        settle(&mut canvas, &renders);
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            full_render(&canvas).data_as_u8_slice()
        );
    }

    #[test]
    fn free_transform_warps_and_commits_matching_full_render() {
        let (mut canvas, renders) = animated_canvas();
        let layer = canvas.session().current_layer();
        stroke_through(&mut canvas, &[[30.0, 30.0], [80.0, 60.0]]);
        settle(&mut canvas, &renders);
        canvas.begin_free_transform();
        assert!(canvas.session().pending().is_some_and(|p| p.is_free()));
        let corners = canvas.transform_box().expect("free transform box");
        let [hx, hy] = canvas.to_client(corners[1]);
        let [nx, ny] = canvas.to_client([corners[1][0] + 8.0, corners[1][1] - 6.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(hx, hy),
        ));
        canvas.apply(CanvasInput::Extend(press(nx, ny)));
        canvas.apply(CanvasInput::End(press(nx, ny)));
        canvas.sync();
        assert!(canvas.apply_transform());
        assert!(matches!(
            layer_ops(canvas.session().document(), layer).last(),
            Some(Op::FreeTransform { .. })
        ));
        settle(&mut canvas, &renders);
        assert_eq!(
            canvas.display().data_as_u8_slice(),
            full_render(&canvas).data_as_u8_slice()
        );
    }

    #[test]
    fn a_tool_tap_in_one_frame_finishes_before_the_next_press() {
        let mut canvas = Canvas::new(Document::new([16, 16]), |_| {});
        let ctx = egui::Context::default();
        let mut files = crate::files::Files::new(0, |_| {});
        let mut clipboard = crate::clipboard::Clipboard::new(|_| {});
        let mut panels = crate::ui::Panels::default();
        let mut frame = |canvas: &mut Canvas, presses: &[bool]| {
            let events = presses
                .iter()
                .map(|&pressed| egui::Event::Key {
                    key: egui::Key::G,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .collect();
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                crate::ui::shortcuts(
                    ui.ctx(),
                    canvas,
                    &mut files,
                    &mut clipboard,
                    &mut panels,
                    &[],
                );
            });
            output.textures_delta.clear();
        };
        for expected in [Tool::Fill, Tool::Gradient, Tool::Fill] {
            frame(&mut canvas, &[true, false]);
            assert_eq!(canvas.tool(), expected);
            assert!(canvas.held_tool.is_none());
        }
        frame(&mut canvas, &[true]);
        assert_eq!(canvas.tool(), Tool::Gradient);
        canvas.held_tool.as_mut().unwrap().used = true;
        frame(&mut canvas, &[false, true]);
        assert_eq!(canvas.tool(), Tool::Gradient);
        assert!(!canvas.held_tool.as_ref().unwrap().used);
        frame(&mut canvas, &[false]);
        assert!(canvas.held_tool.is_none());
    }

    #[test]
    fn only_a_long_tool_press_reverts_without_a_stroke() {
        let now = Instant::now();
        let mut canvas = Canvas::new(Document::new([16, 16]), |_| {});
        for (millis, tool) in [(199, Tool::Eraser), (200, Tool::Pen)] {
            canvas.choose_tool(Tool::Pen);
            canvas.choose_tool(Tool::Eraser);
            canvas.begin_tool_hold(egui::Key::E, Tool::Pen, None, now);
            canvas.release_tool_hold(egui::Key::E, now + Duration::from_millis(millis));
            assert_eq!(canvas.tool(), tool);
        }
    }

    #[test]
    fn merge_visible_and_temporary_tool_hold_work() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[20.0, 20.0], [50.0, 20.0]]);
        canvas.edit(Session::add_layer).unwrap();
        stroke_through(&mut canvas, &[[20.0, 50.0], [50.0, 50.0]]);
        settle(&mut canvas, &renders);
        let before_display = full_render(&canvas);
        canvas.merge_visible(false);
        assert!(canvas.merge_warning().is_some());
        canvas.finish_merge(MergeChoice::Replace);
        assert_eq!(canvas.session().document().layers.len(), 1);
        let after_display = full_render(&canvas);
        assert_eq!(
            before_display.data_as_u8_slice(),
            after_display.data_as_u8_slice()
        );

        // Temporary tool hold reverts after being used.
        canvas.choose_tool(Tool::Pen);
        canvas.choose_tool(Tool::Eraser);
        let now = Instant::now();
        canvas.begin_tool_hold(egui::Key::E, Tool::Pen, None, now);
        let [x, y] = canvas.to_client([30.0, 30.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x, y),
        ));
        canvas.apply(CanvasInput::End(press(x, y)));
        canvas.release_tool_hold(egui::Key::E, now);
        assert_eq!(canvas.tool(), Tool::Pen);
    }

    #[test]
    fn whole_layer_free_move_translates_every_wobble_frame() {
        use ugu_session::InputPoint;
        let mut doc = Document::new([128, 128]);
        doc.wobble = ugu_core::ops::Wobble::classic(8.);
        let mut s = Session::new(doc, true);
        let pt = |x| InputPoint {
            position: [x, 36.],
            pressure: None,
            time: x,
        };
        s.begin_stroke(&Tools::default(), pt(28.)).unwrap();
        for x in 29..90 {
            s.extend_stroke(pt(f64::from(x)));
        }
        s.end_stroke(pt(90.)).unwrap();
        let mut doc = s.document().clone();
        for stroke in doc.store.strokes.values_mut() {
            stroke.seed = 123;
        }
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.begin_free_transform();
        let mut corners = canvas.session().pending().unwrap().display_corners();
        // The horizon at x=120 crosses only empty canvas, beyond all stroke frames.
        let tilted = corners.map(|[x, y]| {
            let w = (120. - x) / 90.;
            [28. + (x - 28.) / w, 36. + (y - 36.) / w]
        });
        assert!(canvas.edit(|s| s.set_free_corners(tilted)));
        for point in &mut corners {
            point[1] += 50.;
        }
        canvas.edit(|s| {
            assert!(s.set_free_corners(corners));
            s.apply_transform().unwrap();
        });
        let mut renderer = ugu_render::document::DocumentRenderer::new(8);
        for frame in 0..i64::from(doc.frames) {
            let render = |renderer: &mut ugu_render::document::DocumentRenderer, d: &Document| {
                renderer.render_alone(d, doc.layers[0].id, frame).unwrap()
            };
            let before = render(&mut renderer, &doc);
            let after = render(&mut renderer, canvas.session().document());
            let shift = 50 * 128 * 4;
            assert!(
                after.data_as_u8_slice()[..shift].iter().all(|&x| x == 0),
                "frame {frame} left ink behind"
            );
            assert!(
                after.data_as_u8_slice()[shift..] == before.data_as_u8_slice()[..78 * 128 * 4],
                "frame {frame} lost ink"
            );
        }
    }

    #[test]
    fn symmetric_blend_preview_is_independent_of_input_batches() {
        use ugu_core::ops::BlendBrushMode;
        for mode in [
            BlendBrushMode::Mix,
            BlendBrushMode::Blur,
            BlendBrushMode::Smear,
        ] {
            let (mut canvas, renders) = animated_canvas();
            canvas.edit(|s| {
                colored_rect(s, [0., 0.], [60., 90.], [255, 0, 0, 255]);
                colored_rect(s, [60., 0.], [120., 90.], [0, 0, 255, 255]);
            });
            canvas.set_symmetry(ugu_session::Symmetry {
                on: true,
                centre: [60., 45.],
                angle: 0.,
                lines: 1,
                mirror: true,
            });
            canvas.choose_tool(Tool::Blend);
            canvas.tools_mut().blend.width = 16.;
            canvas.tools_mut().blend.strength = 0.8;
            canvas.tools_mut().blend.stabilizer = 0.;
            settle(&mut canvas, &renders);
            let original = canvas.tab.display.data_as_u8_slice().to_vec();
            canvas.tools_mut().blend.mode = mode;
            let [one, many] = [48, 4].map(|batch| {
                let at = |x| {
                    let [x, y] = canvas.to_client([x, 45.]);
                    press(x, y)
                };
                let samples: Vec<_> = (36..=84).map(|x| at(f64::from(x))).collect();
                canvas.apply(CanvasInput::Begin(
                    Gesture::Draw,
                    PointerKind::Mouse,
                    samples[0],
                ));
                assert_eq!(canvas.session().live().unwrap().copies.len(), 1);
                for (i, sample) in samples.into_iter().enumerate().skip(1) {
                    canvas.apply(CanvasInput::Extend(sample));
                    if i % batch == 0 {
                        canvas.show_stroke();
                    }
                }
                let preview = canvas.tab.display.data_as_u8_slice().to_vec();
                if batch == 48 {
                    canvas.apply(CanvasInput::Cancel);
                    assert!(canvas.tab.display.data_as_u8_slice() == original);
                } else {
                    let [x, y] = canvas.to_client([84., 45.]);
                    canvas.apply(CanvasInput::End(press(x, y)));
                    settle(&mut canvas, &renders);
                    assert!(
                        canvas.tab.display.data_as_u8_slice() == preview,
                        "{mode:?} differs after commit"
                    );
                    assert!(
                        full_render(&canvas).data_as_u8_slice() == preview,
                        "{mode:?} differs on replay"
                    );
                }
                preview
            });
            assert!(one != original, "{mode:?} had no effect");
            assert!(one == many, "{mode:?} depends on batching");
        }
    }

    #[test]
    fn unavailable_blend_has_no_ring_or_join_guide() {
        for mask in [false, true] {
            let (mut c, r) = animated_canvas();
            if mask {
                c.create_layer_mask(false);
                assert!(c.session().editing_mask());
            } else {
                c.edit(|s| s.set_pixel_mode(true)).unwrap();
            }
            stroke_through(&mut c, &[[30., 40.], [80., 40.]]);
            settle(&mut c, &r);
            c.set_tool(Tool::Blend).unwrap();
            c.set_modifiers(true, false);
            assert!(c.brush_cursor([80., 60.]).is_none());
            assert!(c.join_guide([80., 60.]).is_none());
        }
    }

    #[test]
    fn blend_and_selection_brush_cursors_follow_drag_samples() {
        use ugu_session::ShapeKind;
        for (tool, shape) in [
            (Tool::Blend, ShapeKind::Pen),
            (Tool::Select, ShapeKind::Pen),
            (Tool::Select, ShapeKind::Erase),
        ] {
            let (mut c, _r) = animated_canvas();
            c.set_tool(tool).unwrap();
            c.tools_mut().selection_shape = shape;
            let p = c.to_client([45., 40.]);
            assert!(c.brush_cursor(p).is_some());
            c.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Mouse,
                press(p[0], p[1]),
            ));
            c.apply(CanvasInput::Extend(press(p[0] + 10., p[1])));
            assert!(matches!(
                c.interaction,
                Interaction::Blending { .. } | Interaction::Selecting
            ));
            let Some(BrushCursor::Circle { centre, eraser, .. }) = c.brush_cursor(p) else {
                panic!("missing drag cursor for {tool:?} {shape:?}");
            };
            assert_eq!(centre, [p[0] + 10., p[1]]);
            assert_eq!(eraser, shape == ShapeKind::Erase);
        }
    }

    #[test]
    fn blend_tool_live_preview_blends_without_black_dabs_and_restores_on_cancel() {
        let (mut canvas, renders) = animated_canvas();
        canvas.tools_mut().color = ugu_core::ops::Rgba8([255, 0, 0, 255]);
        canvas.brushes_mut().pen.width = 24.0;
        stroke_through(&mut canvas, &[[30.0, 40.0], [80.0, 40.0]]);
        settle(&mut canvas, &renders);

        let before = canvas.tab.display.data_as_u8_slice().to_vec();
        let width = canvas.tab.display.width() as usize;
        let red_before = before[(40 * width + 55) * 4..(40 * width + 55) * 4 + 4].to_vec();
        assert!(red_before[0] > 200 && red_before[1] < 20 && red_before[2] < 20);

        canvas.set_tool(Tool::Blend).unwrap();
        canvas.tools_mut().blend.width = 16.0;
        canvas.tools_mut().blend.strength = 0.8;
        let [x0, y0] = canvas.to_client([45.0, 40.0]);
        let [x1, y1] = canvas.to_client([65.0, 40.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x0, y0),
        ));
        canvas.apply(CanvasInput::Extend(press(x1, y1)));
        canvas.show_stroke();

        // Mid-drag preview must NOT paint opaque black airbrush dabs over the red stroke.
        let mid = canvas.tab.display.data_as_u8_slice();
        let mid_px = &mid[(40 * width + 55) * 4..(40 * width + 55) * 4 + 4];
        assert!(
            mid_px[0] > 200 && mid_px[1] < 20 && mid_px[2] < 20,
            "mid-drag blend pixel turned dark/black: {mid_px:?}"
        );

        // Cancelling the blend drag restores exact pre-drag pixels.
        canvas.apply(CanvasInput::Cancel);
        assert_eq!(canvas.tab.display.data_as_u8_slice(), before.as_slice());
    }

    #[test]
    fn releasing_held_tool_mid_stroke_defers_revert_until_stroke_ends() {
        let (mut canvas, renders) = animated_canvas();
        stroke_through(&mut canvas, &[[20.0, 20.0], [50.0, 20.0]]);
        settle(&mut canvas, &renders);
        let layer = canvas.session().current_layer();
        let ops_before = layer_ops(canvas.session().document(), layer).len();

        canvas.choose_tool(Tool::Pen);
        canvas.choose_tool(Tool::Eraser);
        let now = Instant::now();
        canvas.begin_tool_hold(egui::Key::E, Tool::Pen, None, now);

        let [x0, y0] = canvas.to_client([25.0, 20.0]);
        let [x1, y1] = canvas.to_client([45.0, 20.0]);
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            press(x0, y0),
        ));
        assert!(canvas.dragging());

        // Releasing E mid-stroke must NOT cancel the stroke or switch tools yet.
        canvas.release_tool_hold(egui::Key::E, now + Duration::from_millis(300));
        assert!(canvas.dragging());
        assert_eq!(canvas.tool(), Tool::Eraser);

        canvas.apply(CanvasInput::Extend(press(x1, y1)));
        canvas.apply(CanvasInput::End(press(x1, y1)));
        // Stroke committed, and tool reverted cleanly after pen-up.
        assert!(!canvas.dragging());
        assert_eq!(canvas.tool(), Tool::Pen);
        assert_eq!(
            layer_ops(canvas.session().document(), layer).len(),
            ops_before + 1
        );

        // Manually switching tools cancels any pending tool hold.
        canvas.choose_tool(Tool::Eraser);
        canvas.begin_tool_hold(egui::Key::E, Tool::Pen, None, now);
        canvas.choose_tool(Tool::Fill);
        canvas.release_tool_hold(egui::Key::E, now + Duration::from_millis(300));
        assert_eq!(canvas.tool(), Tool::Fill);
    }

    #[test]
    fn switching_tool_cancels_unfinished_polyline_selection() {
        let (mut canvas, renders) = animated_canvas();
        settle(&mut canvas, &renders);
        canvas.choose_tool(Tool::Select);
        canvas.tools_mut().selection_shape = ugu_session::ShapeKind::Polyline;
        for pt in [[10.0, 10.0], [40.0, 10.0], [40.0, 40.0]] {
            let [x, y] = canvas.to_client(pt);
            canvas.apply(CanvasInput::Begin(
                Gesture::Draw,
                PointerKind::Mouse,
                press(x, y),
            ));
            canvas.apply(CanvasInput::End(press(x, y)));
        }
        assert!(canvas.session().lasso().is_some());
        canvas.choose_tool(Tool::Pen);
        assert!(canvas.session().lasso().is_none());
        assert!(!canvas.commit_polyline());
    }
}
