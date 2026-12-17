// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The render thread: owns the GPU, egui and the canvas, and paces frames.
//!
//! The UI thread only forwards window and pointer events here, so it never
//! waits on the GPU or the display. A frame waits for the swap chain first and
//! reads the input queued meanwhile afterwards, so it shows the newest input.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use ugu_platform::clock::{self, Ticks};
use ugu_platform::pointer::PointerEvent;
use ugu_render::ants::Ants;
use ugu_render::gpu::{AdapterChoice, Gpu};
use ugu_render::overview::{Overview, Part};
use ugu_render::present::{Acquired, Presenter};
use ugu_render::view::{DocumentView, Placement};
use winit::event::WindowEvent;
use winit::keyboard::ModifiersState;
use winit::window::Window;

use crate::cache::Rendered;
use crate::canvas::Canvas;
use crate::clipboard::{Clipboard, ClipboardEvent};
use crate::files::{Action, FileEvent, Files};
use crate::ime_probe::ImeProbe;
use crate::input::{CanvasInput, InputRouter};
use crate::latency::LatencyLog;
use crate::settings::Store;
use crate::shortcuts::{self, Chord};
use crate::ui::{self, Panels};

pub enum ToRender {
    Window(WindowEvent),
    Pointer(Vec<PointerEvent>),
    /// A screen reader connected (`true`) or left.
    Accessibility(bool),
    AccessibilityAction(egui::accesskit::ActionRequest),
    /// The cache worker finished a render.
    Cache(Box<Rendered>),
    /// A file dialog or the file thread finished.
    File(Box<FileEvent>),
    /// The clipboard thread finished.
    Clipboard(Box<ClipboardEvent>),
    /// The user asked to close the window; unsaved changes come first.
    CloseRequested,
    /// Another start of the app, or Finder or the Dock on macOS, handed over
    /// a document to open in a tab.
    Open(std::path::PathBuf),
    /// An action chosen in the macOS menu bar.
    #[cfg(target_os = "macos")]
    Menu(u32),
    /// The OS is ending the session; the sender hears once unsaved work is
    /// on disk for recovery.
    SessionEnding(std::sync::mpsc::Sender<()>),
    /// Ends the render thread immediately (used on abnormal shutdown).
    Stop,
    /// Off-thread `egui::Context::request_repaint*` notification.
    Repaint(Duration),
}

/// How long to sleep when nothing is scheduled; any message wakes it earlier.
const IDLE_WAKE: Duration = Duration::from_secs(1);
/// Display times are read back this often while presents await them.
const DISPLAY_POLL: Duration = Duration::from_millis(2);
const FRAME_WAIT_LIMIT: Duration = Duration::from_millis(100);
/// How long a swap chain made after a device loss may hold back the next
/// frame before it is made again, and how many times.
const STALL_LIMIT: Duration = Duration::from_secs(1);
const RECOVERY_ATTEMPTS: u32 = 3;

/// Makes a new instance and a surface for the window with it. Only the UI
/// thread may read the window handle, so this asks it and waits for the
/// answer.
pub type SurfaceSource =
    Box<dyn Fn() -> Result<(wgpu::Instance, wgpu::Surface<'static>), String> + Send>;

/// egui-winit's input state on its way to the render thread. With the
/// `accesskit` feature it can hold an AccessKit adapter, which is not `Send`.
/// This app keeps the adapter on the UI thread instead, so the state's own
/// adapter slot stays empty and nothing in it is tied to the UI thread.
pub struct EguiState(egui_winit::State);

impl EguiState {
    pub fn new(state: egui_winit::State) -> Self {
        assert!(
            state.accesskit.is_none(),
            "the AccessKit adapter belongs to the UI thread"
        );
        Self(state)
    }
}

// SAFETY: the only part that is not `Send`, the AccessKit adapter, is absent
// (checked in `new`) and never set: the render thread does not call
// `init_accesskit`.
unsafe impl Send for EguiState {}

/// Hands egui's accessibility tree updates to the UI thread, which owns the
/// UI Automation provider.
pub type TreeSink = Box<dyn Fn(egui::accesskit::TreeUpdate) + Send>;

/// A change to the window that only its own thread may make without waiting
/// for it: winit sets the title with a cross-thread `SetWindowTextW` and
/// shows or hides the pointer by waiting for the window's thread, which
/// waits for this thread while the session ends.
pub enum WindowChange {
    Title(String),
    /// `None` hides the pointer.
    Cursor(Option<winit::window::CursorIcon>),
    #[cfg(target_os = "macos")]
    Menu(ugu_platform::menu::Bar),
}

pub type WindowSink = Box<dyn Fn(WindowChange) + Send>;

/// The graphics instance, for the UI thread to make the first surface with.
pub struct EarlyInstance(Receiver<wgpu::Instance>);

/// The GPU opened while the window was being made.
pub struct EarlyGpu(std::thread::JoinHandle<Result<Gpu, String>>);

/// Whether `UGURUGU_DIAGNOSTICS=1` turns on what only tests use.
pub fn diagnostics() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("UGURUGU_DIAGNOSTICS").is_some_and(|value| value == "1"))
}

/// Starts opening the GPU on a thread of its own. Loading the drivers of
/// every adapter wgpu looks at takes most of start-up (evidence.md section
/// 7) and needs no window.
pub fn open_gpu_early() -> (EarlyInstance, EarlyGpu) {
    let (instance_out, instance_in) = std::sync::mpsc::sync_channel(1);
    let gpu = std::thread::Builder::new()
        .name("gpu".to_owned())
        .spawn(move || {
            let instance = RenderThread::create_instance();
            tracing::debug!("graphics instance created");
            let _ = instance_out.send(instance.clone());
            Gpu::open_without_surface(&instance, AdapterChoice::from_env())
        })
        .expect("cannot start the GPU thread");
    (EarlyInstance(instance_in), EarlyGpu(gpu))
}

impl EarlyInstance {
    pub fn take(self) -> Option<wgpu::Instance> {
        self.0.recv().ok()
    }
}

/// How the render thread reaches the UI thread and the window.
pub struct Links {
    pub surface_source: SurfaceSource,
    pub tree_sink: TreeSink,
    pub window_sink: WindowSink,
    /// The render thread's own message queue, for work finished elsewhere.
    pub to_self: Sender<ToRender>,
    /// The window handle, for dialogs to belong to.
    pub hwnd: isize,
}

pub struct RenderThread {
    window: Arc<Window>,
    /// winit gives the handle only on the window's thread.
    hwnd: isize,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    surface_source: SurfaceSource,
    tree_sink: TreeSink,
    window_sink: WindowSink,
    adapter_choice: AdapterChoice,
    display: Display,
    /// `diagnostics()`: test-only keys.
    diagnostics: bool,
    router: InputRouter,
    canvas: Canvas,
    ime: ImeProbe,
    panels: Panels,
    /// What the macOS menu bar was last told to show.
    #[cfg(target_os = "macos")]
    menu_bar: Option<ugu_platform::menu::Bar>,
    files: Files,
    settings: Store,
    clipboard: Clipboard,
    modifiers: ModifiersState,
    /// Copy, cut and paste chords since the last frame, which egui does not
    /// see as keys.
    clipboard_chords: Vec<Chord>,
    alt_tap: shortcuts::AltTap,
    title: String,
    /// The pointer shape last set on the window.
    cursor: Option<egui::CursorIcon>,
    present_latency: LatencyLog,
    display_latency: LatencyLog,
    needs_frame: bool,
    repaint_at: Option<Instant>,
    /// Nothing is drawn, played or uploaded while the window is minimized,
    /// or while the OS says none of it can be seen (macOS reports minimizing
    /// this way, with no change of size).
    minimized: bool,
    occluded: bool,
    /// Set after a lost device is replaced, until the new swap chain lets a
    /// second frame through. After a driver reset the display can still be
    /// resetting when the new swap chain is made, and such a swap chain shows
    /// one frame and never signals for another.
    recovery: Option<Recovery>,
}

struct Recovery {
    attempts: u32,
    frames: u32,
    stalled_since: Option<Instant>,
}

/// Everything made with one GPU device, replaced together when it is lost.
/// The canvas raster and egui's state live on the CPU and survive.
struct Display {
    gpu: Gpu,
    presenter: Presenter,
    egui_renderer: egui_wgpu::Renderer,
    canvas_view: DocumentView,
    ants: Ants,
    /// The navigator's picture, made when it is first shown.
    overview: Option<Overview>,
    /// The picture's egui texture while the navigator is shown.
    overview_texture: Option<egui::TextureId>,
    /// What the last presented frame shows, to skip frames that would
    /// present the same picture again.
    shown: Option<Shown>,
    /// A frame waited for but not presented, which the next frame uses
    /// instead of waiting for another.
    slot_held: bool,
}

#[derive(PartialEq)]
struct Shown {
    shapes: Vec<egui::epaint::ClippedShape>,
    pixels_per_point: f32,
    canvas_area: [u32; 4],
    /// Where the pixels shown go, and where the document is.
    placement: Placement,
    document: Placement,
    canvas_size: [u32; 2],
    pixel_grid: bool,
    has_ants: bool,
}

impl Display {
    /// Opens the display on the adapter `choice` asks for, or on WARP when
    /// the hardware one fails; `first` is the instance and surface for the
    /// first try, and `surface_source` makes another for WARP.
    fn open_any(
        first: (wgpu::Instance, wgpu::Surface<'static>),
        early: Option<EarlyGpu>,
        surface_source: &SurfaceSource,
        choice: AdapterChoice,
        size: [u32; 2],
    ) -> Result<Self, String> {
        let mut first = Some((first, early));
        ugu_render::gpu::with_warp_fallback(choice, |choice| match first.take() {
            Some(((instance, surface), Some(early))) => {
                Self::open_with_early(early, &instance, surface, choice, size)
            }
            Some(((instance, surface), None)) => Self::open(&instance, surface, choice, size),
            None => {
                let (instance, surface) = surface_source()?;
                Self::open(&instance, surface, choice, size)
            }
        })
    }

    fn open(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        choice: AdapterChoice,
        size: [u32; 2],
    ) -> Result<Self, String> {
        Self::with_gpu(Gpu::open(instance, &surface, choice)?, surface, size)
    }

    /// Uses the GPU opened early if it can show the window, and otherwise
    /// opens one that can.
    fn open_with_early(
        early: EarlyGpu,
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'static>,
        choice: AdapterChoice,
        size: [u32; 2],
    ) -> Result<Self, String> {
        match early.0.join() {
            Ok(Ok(gpu)) if gpu.can_show(&surface) => Self::with_gpu(gpu, surface, size),
            Ok(Ok(gpu)) => {
                tracing::warn!(adapter = %gpu.summary, "the adapter opened early cannot show the window");
                Self::open(instance, surface, choice, size)
            }
            Ok(Err(error)) => {
                tracing::warn!(error, "opening the GPU early failed");
                Self::open(instance, surface, choice, size)
            }
            Err(_) => Err("the GPU thread panicked".to_owned()),
        }
    }

    fn with_gpu(gpu: Gpu, surface: wgpu::Surface<'static>, size: [u32; 2]) -> Result<Self, String> {
        crate::logs::set_gpu(ugu_render::gpu::adapter_summary(&gpu.adapter.get_info()));
        let presenter = Presenter::new(surface, &gpu.adapter, &gpu.device, size)?;
        let egui_renderer = egui_wgpu::Renderer::new(
            &gpu.device,
            presenter.format(),
            egui_wgpu::RendererOptions::default(),
        );
        let canvas_view =
            DocumentView::new(&gpu.device, presenter.format(), crate::theme::workspace());
        let ants = Ants::new(&gpu.device, presenter.format());
        Ok(Self {
            gpu,
            presenter,
            egui_renderer,
            canvas_view,
            ants,
            overview: None,
            overview_texture: None,
            shown: None,
            slot_held: false,
        })
    }

    fn wait_for_frame(&mut self) -> bool {
        self.slot_held = self.slot_held || self.presenter.wait_for_frame(FRAME_WAIT_LIMIT);
        self.slot_held
    }
}

impl RenderThread {
    pub fn create_instance() -> wgpu::Instance {
        wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: ugu_render::gpu::BACKEND.0,
            flags: wgpu::InstanceFlags::from_build_config().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: ugu_render::present::backend_options(),
            display: None,
        })
    }

    /// Called on the UI thread, the only thread winit lets read the window
    /// handle. The first surface uses the instance the GPU was opened early
    /// with; later ones get a new instance: after a driver reset, swap chains
    /// made through an older instance's DXGI factory never reach the screen.
    pub fn create_surface(
        window: &Arc<Window>,
        early: Option<wgpu::Instance>,
    ) -> Result<(wgpu::Instance, wgpu::Surface<'static>), String> {
        let instance = early.unwrap_or_else(Self::create_instance);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|error| format!("cannot create the window surface: {error}"))?;
        tracing::debug!("window surface created");
        Ok((instance, surface))
    }

    pub fn create(
        window: Arc<Window>,
        links: Links,
        egui_ctx: egui::Context,
        EguiState(mut egui_state): EguiState,
        open_at_start: Option<std::path::PathBuf>,
        early: Option<EarlyGpu>,
        settings: Store,
    ) -> Result<Self, String> {
        let Links {
            surface_source,
            tree_sink,
            window_sink,
            to_self,
            hwnd,
        } = links;
        let adapter_choice = AdapterChoice::from_env();
        let size = window.inner_size();
        let first = surface_source()?;
        let size = [size.width, size.height];
        let display = Display::open_any(first, early, &surface_source, adapter_choice, size)?;
        egui_state
            .set_max_texture_side(display.gpu.device.limits().max_texture_dimension_2d as usize);
        {
            let wake = to_self.clone();
            egui_ctx.set_request_repaint_callback(move |info| {
                let _ = wake.send(ToRender::Repaint(info.delay));
            });
        }
        let panels = Panels::with_native_menu(cfg!(target_os = "macos"));
        let mut render = Self {
            window,
            hwnd,
            egui_ctx,
            egui_state,
            surface_source,
            tree_sink,
            window_sink,
            adapter_choice,
            display,
            diagnostics: diagnostics(),
            router: InputRouter::default(),
            canvas: Canvas::new(Files::new_canvas(), {
                let to_self = to_self.clone();
                move |rendered| {
                    let _ = to_self.send(ToRender::Cache(Box::new(rendered)));
                }
            }),
            modifiers: ModifiersState::empty(),
            clipboard_chords: Vec::new(),
            alt_tap: shortcuts::AltTap::default(),
            clipboard: Clipboard::new({
                let to_self = to_self.clone();
                move |event| {
                    let _ = to_self.send(ToRender::Clipboard(Box::new(event)));
                }
            }),
            files: {
                let mut files = Files::new(hwnd, move |event| {
                    let _ = to_self.send(ToRender::File(Box::new(event)));
                });
                files.start_recovery(crate::recovery::default_root());
                files
            },
            settings,
            title: String::new(),
            cursor: None,
            ime: ImeProbe::default(),
            panels,
            #[cfg(target_os = "macos")]
            menu_bar: None,
            present_latency: LatencyLog::default(),
            display_latency: LatencyLog::default(),
            needs_frame: true,
            repaint_at: None,
            minimized: false,
            occluded: false,
            recovery: None,
        };
        ui::apply_settings(
            &render.egui_ctx,
            &render.settings,
            &mut render.canvas,
            &mut render.files,
            &mut render.panels,
        );
        if let Some(kept) = render.settings.take_set_aside() {
            let name = kept.file_name().unwrap_or_default().to_string_lossy();
            render.files.tell(
                crate::i18n::tr("settings-set-aside-title").to_owned(),
                crate::i18n::tr_with(
                    "settings-set-aside",
                    &crate::i18n::args([("name", name.into_owned())]),
                ),
            );
        }
        if let Some(path) = open_at_start {
            render.files.open_path(path, &mut render.canvas);
        }
        Ok(render)
    }

    /// Replaces everything made with a lost device. The next frame shows what
    /// was there, because the canvas raster and egui's state are on the CPU.
    fn recover(mut self) -> Result<Self, String> {
        let started = Instant::now();
        let size = self.window.inner_size();
        // The old swap chain still holds the window and cannot be moved to a
        // new device, so it goes before the window gets a new one.
        drop(self.display);
        let dropped = started.elapsed();
        let first = (self.surface_source)()?;
        let surfaced = started.elapsed();
        self.display = Display::open_any(
            first,
            None,
            &self.surface_source,
            self.adapter_choice,
            [size.width, size.height],
        )?;
        self.egui_state.set_max_texture_side(
            self.display.gpu.device.limits().max_texture_dimension_2d as usize,
        );
        self.canvas.upload_all();
        self.panels.forget_textures();
        // egui sends only changes to its font atlas, so the new device gets
        // the whole atlas once.
        let atlas = self.egui_ctx.fonts(|fonts| fonts.image());
        let options = self
            .egui_ctx
            .tex_manager()
            .read()
            .meta(egui::TextureId::default())
            .map(|meta| meta.options)
            .unwrap_or_default();
        self.display.egui_renderer.update_texture(
            &self.display.gpu.device,
            &self.display.gpu.queue,
            egui::TextureId::default(),
            &egui::epaint::ImageDelta::full(atlas, options),
        );
        self.needs_frame = true;
        self.recovery = Some(Recovery {
            attempts: self
                .recovery
                .as_ref()
                .map_or(1, |recovery| recovery.attempts + 1),
            frames: 0,
            stalled_since: None,
        });
        let ms = |elapsed: Duration| elapsed.as_secs_f64() * 1000.0;
        tracing::info!(
            drop_ms = ms(dropped),
            surface_ms = ms(surfaced - dropped),
            total_ms = ms(started.elapsed()),
            "GPU device replaced"
        );
        Ok(self)
    }

    pub fn run(mut self, messages: &Receiver<ToRender>) -> Result<(), String> {
        loop {
            if self.display.gpu.check_removed() {
                self = self.recover()?;
            }
            let first = if self.needs_frame {
                messages.try_recv().map_err(|error| match error {
                    std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                    std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
                })
            } else {
                messages.recv_timeout(self.wake_timeout())
            };
            match first {
                Ok(message) => {
                    if !self.apply(message) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if !self.apply_queued(messages) {
                break;
            }
            if self.minimized || self.occluded {
                self.needs_frame = false;
                self.repaint_at = None;
            }
            if self.repaint_at.is_some_and(|at| at <= Instant::now()) {
                self.needs_frame = true;
            }
            if self.needs_frame && self.display.wait_for_frame() {
                if self
                    .recovery
                    .as_ref()
                    .is_some_and(|recovery| recovery.frames > 0)
                {
                    self.recovery = None;
                }
                if !self.apply_queued(messages) {
                    break;
                }
                self.frame();
                if let Some(recovery) = self.recovery.as_mut() {
                    recovery.frames += 1;
                }
            } else if self.needs_frame
                && let Some(recovery) = self.recovery.as_mut()
                && recovery.frames > 0
                && recovery
                    .stalled_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    >= STALL_LIMIT
            {
                if recovery.attempts < RECOVERY_ATTEMPTS {
                    tracing::warn!(
                        attempt = recovery.attempts,
                        "the new swap chain shows nothing; replacing it again"
                    );
                    self = self.recover()?;
                } else {
                    tracing::error!("the display did not come back after a device loss");
                    self.recovery = None;
                }
            }
            self.collect_display_times();
            self.files.keep_recovery(&mut self.canvas, Instant::now());
            self.files.keep_updates(Instant::now());
            if self.files.should_close() {
                let before = self.settings.get().window;
                if let Some(placement) = crate::placement::get(&self.window, self.hwnd, before)
                    .filter(ugu_platform::placement::Placement::valid)
                {
                    self.settings
                        .change(|settings| settings.window = Some(placement));
                }
                // Only a normal close drops the work kept for recovery.
                self.files.end();
                tracing::info!("the render thread ends");
                break;
            }
        }
        if let Some(summary) = self.display_latency.summary() {
            tracing::info!(%summary, "input to display latency");
        }
        if let Some(summary) = self.present_latency.summary() {
            tracing::info!(%summary, samples = self.canvas.sample_count(), "input to present-return latency");
        }
        Ok(())
    }

    fn wake_timeout(&self) -> Duration {
        let mut timeout = IDLE_WAKE;
        for at in [
            self.repaint_at,
            self.files.recovery_due(),
            self.files.update_due(),
        ]
        .into_iter()
        .flatten()
        {
            timeout = timeout.min(at.saturating_duration_since(Instant::now()));
        }
        if self.display.presenter.has_pending_display_times() {
            timeout = timeout.min(DISPLAY_POLL);
        }
        timeout
    }

    /// Returns `false` once the UI thread asked to stop.
    fn apply_queued(&mut self, messages: &Receiver<ToRender>) -> bool {
        while let Ok(message) = messages.try_recv() {
            if !self.apply(message) {
                return false;
            }
        }
        true
    }

    #[cfg(target_os = "macos")]
    fn dialog_is_up(&self) -> bool {
        self.files.asking()
            || self
                .egui_ctx
                .memory(|memory| memory.top_modal_layer().is_some())
    }

    /// Tells the macOS menu bar what this frame shows, when that changed.
    #[cfg(target_os = "macos")]
    fn show_menu_bar(&mut self) {
        let bar = ui::native_bar(&self.canvas, &self.panels, self.dialog_is_up());
        if self.menu_bar.as_ref() != Some(&bar) {
            (self.window_sink)(WindowChange::Menu(bar.clone()));
            self.menu_bar = Some(bar);
        }
    }

    fn apply(&mut self, message: ToRender) -> bool {
        match message {
            ToRender::CloseRequested => {
                self.files.request(Action::Close, &mut self.canvas);
                self.needs_frame = true;
            }
            #[cfg(target_os = "macos")]
            ToRender::Menu(id) => {
                ui::run_native(
                    id,
                    self.dialog_is_up(),
                    &mut self.canvas,
                    &mut self.files,
                    &mut self.clipboard,
                    &mut self.panels,
                );
                self.needs_frame = true;
            }
            ToRender::SessionEnding(written) => {
                self.files.keep_for_session_end(&mut self.canvas, written);
            }
            ToRender::Stop => return false,
            ToRender::Repaint(delay) => {
                if delay.is_zero() {
                    self.needs_frame = true;
                } else if let Some(at) = Instant::now().checked_add(delay) {
                    self.repaint_at = Some(self.repaint_at.map_or(at, |was| was.min(at)));
                }
            }
            ToRender::Open(path) => {
                tracing::info!("opening a document handed over from outside");
                self.files.open_path(path, &mut self.canvas);
                self.needs_frame = true;
            }
            ToRender::Clipboard(event) => {
                self.clipboard.handle(*event, &mut self.canvas);
                self.needs_frame = true;
            }
            ToRender::File(event) => {
                self.files.handle(*event, &mut self.canvas);
                self.needs_frame = true;
            }
            ToRender::Accessibility(active) => {
                if active {
                    self.egui_ctx.enable_accesskit();
                } else {
                    self.egui_ctx.disable_accesskit();
                }
                self.needs_frame = true;
            }
            ToRender::AccessibilityAction(request) => {
                self.egui_state.on_accesskit_action_request(request);
                self.needs_frame = true;
            }
            ToRender::Cache(rendered) => {
                self.canvas.adopt(*rendered);
                self.needs_frame = true;
            }
            ToRender::Pointer(events) => {
                let pixels_per_point = egui_winit::pixels_per_point(&self.egui_ctx, &self.window);
                let canvas = &mut self.canvas;
                // Use the live `ModifiersChanged` state rather than egui's
                // previous-frame modifiers so chords pressed in the same frame
                // as a pointer sample are never stale by one frame.
                let modifiers = egui_modifiers(self.modifiers);
                let (space, view) = self.egui_ctx.input(|input| {
                    (
                        input.key_down(egui::Key::Space),
                        canvas.view_held(|key| input.key_down(key)),
                    )
                });
                let typing = self.egui_ctx.text_edit_focused();
                let held_view = if typing {
                    None
                } else if space {
                    Some(crate::input::HeldView::Space)
                } else {
                    view.map(crate::input::HeldView::Key)
                };
                self.canvas.set_modifiers(
                    modifiers.shift,
                    self.canvas
                        .tool_alt(modifiers.ctrl || modifiers.command, modifiers.alt),
                );
                self.canvas.set_command(modifiers.command);
                let canvas = &self.canvas;
                let egui_ctx = &self.egui_ctx;
                // Menus, popups and the selection bar float over the canvas
                // and take presses there; the canvas itself is under egui's
                // background layer.
                let under_egui = |[x, y]: [f64; 2]| {
                    let point = egui::pos2(x as f32, y as f32) / pixels_per_point;
                    egui_ctx
                        .layer_id_at(point)
                        .is_some_and(|layer| layer.order != egui::Order::Background)
                };
                let routed = self.router.route(
                    events,
                    pixels_per_point,
                    modifiers,
                    held_view,
                    canvas.has_brush_size(),
                    |position| canvas.contains(position) && !under_egui(position),
                );
                if routed.uses_buttons() {
                    self.alt_tap.cancel();
                }
                self.egui_state.egui_input_mut().events.extend(routed.egui);
                if let Some(eraser) = routed.eraser_end {
                    self.canvas.set_hover_eraser(eraser);
                }
                for input in routed.canvas {
                    // egui never sees canvas presses, so it would keep a
                    // text field focused and take the canvas's keys.
                    if matches!(input, CanvasInput::Begin(..)) {
                        self.egui_ctx.memory_mut(|memory| memory.stop_text_input());
                    }
                    self.canvas.apply(input);
                }
                self.needs_frame = true;
            }
            // egui-winit asks to repaint on every redraw; following that would
            // redraw forever, so a redraw request only schedules one frame.
            ToRender::Window(WindowEvent::RedrawRequested) => self.needs_frame = true,
            ToRender::Window(event) => {
                match &event {
                    WindowEvent::ModifiersChanged(modifiers) => {
                        self.modifiers = modifiers.state();
                        // Shift shows the joining guide under a pointer that
                        // has not moved since.
                        self.canvas.set_modifiers(
                            self.modifiers.shift_key(),
                            self.canvas.tool_alt(
                                self.modifiers.control_key()
                                    || (cfg!(target_os = "macos") && self.modifiers.super_key()),
                                self.modifiers.alt_key(),
                            ),
                        );
                        let command = if cfg!(target_os = "macos") {
                            self.modifiers.super_key()
                        } else {
                            self.modifiers.control_key()
                        };
                        self.canvas.set_command(command);
                        self.needs_frame = true;
                    }
                    WindowEvent::DroppedFile(path) => {
                        self.files.drop_path(path.clone(), &mut self.canvas);
                        self.needs_frame = true;
                    }
                    // egui-winit turns these into clipboard events, Ctrl+V
                    // only when the clipboard holds text, and an image from
                    // another app is pasted too.
                    WindowEvent::KeyboardInput { event, .. } => {
                        if event.state.is_pressed() && !event.repeat {
                            self.clipboard_chords.extend(shortcuts::clipboard_chord(
                                &event.logical_key,
                                event.physical_key,
                                self.modifiers,
                            ));
                        }
                        if self.alt_tap.key(
                            &event.logical_key,
                            event.state.is_pressed(),
                            event.repeat,
                        ) {
                            self.egui_state
                                .egui_input_mut()
                                .events
                                .push(egui::Event::Key {
                                    key: egui::Key::F10,
                                    physical_key: None,
                                    pressed: true,
                                    repeat: false,
                                    modifiers: egui::Modifiers::NONE,
                                });
                        }
                    }
                    WindowEvent::Focused(false) => {
                        self.alt_tap.cancel();
                        self.modifiers = winit::keyboard::ModifiersState::empty();
                        self.canvas.set_modifiers(false, false);
                        self.canvas.set_command(false);
                        self.canvas.clear_view_key();
                        self.canvas.clear_tool_hold();
                        self.needs_frame = true;
                    }
                    WindowEvent::Occluded(occluded) => {
                        self.occluded = *occluded;
                        self.needs_frame = true;
                    }
                    _ => {}
                }
                if let WindowEvent::Resized(size) = &event {
                    // Windows reports a minimized window as zero-sized.
                    self.minimized = size.width == 0 || size.height == 0;
                    self.display
                        .presenter
                        .resize(&self.display.gpu.device, [size.width, size.height]);
                    self.display.shown = None;
                    self.needs_frame = true;
                }
                if self
                    .egui_state
                    .on_window_event(&self.window, &event)
                    .repaint
                {
                    self.needs_frame = true;
                }
            }
        }
        true
    }

    fn frame(&mut self) {
        let started = Instant::now();
        let input = self.egui_state.take_egui_input(&self.window);
        // Before the frame, so what is painted by hand matches egui's style;
        // the theme follows the settings and, if asked, Windows.
        if crate::theme::follow(&self.egui_ctx) {
            self.display
                .canvas_view
                .set_workspace(crate::theme::workspace());
        }
        let typed = std::mem::take(&mut self.clipboard_chords);
        let Self {
            display,
            canvas,
            display_latency,
            ime,
            panels,
            files,
            clipboard,
            diagnostics,
            settings,
            ..
        } = self;
        let adapter_summary = &display.gpu.summary;
        let warning = display
            .gpu
            .is_software()
            .then(|| crate::i18n::tr("gpu-software"));
        let sample_count = canvas.sample_count();
        let mut remove_device = false;
        let mut shown = None;
        let output = self.egui_ctx.run_ui(input, |ui| {
            remove_device =
                *diagnostics && ui.ctx().input(|input| input.key_pressed(egui::Key::F9));
            let mut row = |ui: &mut egui::Ui| {
                ui.label(adapter_summary.as_str());
                ui.separator();
                ui.label(format!("samples {sample_count}"));
                if let Some(summary) = display_latency.summary() {
                    ui.separator();
                    ui.label(format!("input to display {summary}"));
                }
            };
            let mut probe = |ui: &mut egui::Ui| ime.show(ui);
            shown = Some(ui::window(
                ui,
                ui::Parts {
                    canvas,
                    files,
                    clipboard,
                    settings,
                    panels,
                    typed: &typed,
                    warning,
                    diagnostics: if *diagnostics { Some(&mut row) } else { None },
                    probe: if *diagnostics { Some(&mut probe) } else { None },
                },
            ));
        });
        let ui::Shown {
            canvas_area,
            ants: shown_ants,
        } = shown.expect("the frame ran");
        // Tools change through the panels, shortcuts and the canvas.
        if *self.canvas.tools() != self.settings.get().tools {
            let tools = self.canvas.tools().clone();
            self.settings.change(|settings| settings.tools = tools);
        }
        if self.panels.layout != self.settings.get().layout {
            let layout = self.panels.layout.clone();
            self.settings.change(|settings| settings.layout = layout);
        }
        if self.panels.history.custom_palette != self.settings.get().custom_palette {
            let palette = self.panels.history.custom_palette.clone();
            self.settings
                .change(|settings| settings.custom_palette = palette);
        }
        #[cfg(target_os = "macos")]
        self.show_menu_bar();
        if let Some(error) = self.settings.write_failure() {
            self.files.fail(crate::i18n::tr_with(
                "settings-not-written",
                &crate::i18n::args([("error", error)]),
            ));
        }
        let laid_out = Instant::now();
        let mut platform_output = output.platform_output;
        if let Some(update) = platform_output.accesskit_update.take() {
            (self.tree_sink)(update);
        }
        // egui-winit gives the IME the whole text field to avoid, so the
        // candidate window opens below the field; Windows apps open it below
        // the caret, which a text tool on the canvas also needs.
        if let Some(ime) = platform_output.ime.as_mut() {
            ime.rect = ime.cursor_rect;
        }
        // egui-winit sets the pointer shape only while winit has seen the
        // pointer in the window, and pointer messages never reach winit
        // (`ugu_platform::pointer`), so it never did: the brush ring left the
        // arrow showing ahead of the stroke, and no other shape showed.
        if self.cursor != Some(platform_output.cursor_icon) {
            self.cursor = Some(platform_output.cursor_icon);
            (self.window_sink)(WindowChange::Cursor(winit_cursor(
                platform_output.cursor_icon,
            )));
        }
        self.egui_state
            .handle_platform_output(&self.window, platform_output);
        if remove_device {
            tracing::warn!("removing the GPU device for a recovery test");
            if let Err(error) = self.display.gpu.remove_for_test() {
                tracing::error!(error, "cannot remove the GPU device");
            }
        }
        self.repaint_at = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .and_then(|viewport| Instant::now().checked_add(viewport.repaint_delay));
        self.needs_frame = false;

        let title = self.files.title(&self.canvas);
        if title != self.title {
            (self.window_sink)(WindowChange::Title(title.clone()));
            self.title = title;
        }
        if let Some(next) = self.canvas.tick(Instant::now()) {
            self.repaint_at = Some(self.repaint_at.map_or(next, |at| at.min(next)));
        }
        self.canvas.sync();
        let upload = self.canvas.take_upload();
        let mut textures = output.textures_delta;
        let shown = Shown {
            shapes: output.shapes,
            pixels_per_point: output.pixels_per_point,
            canvas_area: canvas_area.map(|edge| edge.max(0) as u32),
            placement: self.canvas.shown_placement(),
            document: self.canvas.placement(),
            canvas_size: {
                let display = self.canvas.display();
                [u32::from(display.width()), u32::from(display.height())]
            },
            pixel_grid: self.settings.get().pixel_grid,
            has_ants: shown_ants.is_some(),
        };
        let same_picture = upload.is_none()
            && shown_ants.is_none()
            && textures.is_empty()
            && self.display.shown.as_ref() == Some(&shown);
        if same_picture {
            // Nothing it shows waits on a present any more.
            self.router.take_oldest_unpresented();
            tracing::debug!(
                ui_ms = (laid_out - started).as_secs_f64() * 1000.0,
                "frame skipped: same picture"
            );
            return;
        }
        let pixels_per_point = shown.pixels_per_point;
        let canvas_area = shown.canvas_area;
        let placement = shown.placement;
        let document = shown.document;
        let pixel_grid = shown.pixel_grid;
        let navigator = self.panels.navigator.wanted;
        let (shrink, origin) = self.canvas.shown_part();
        let part = Part {
            canvas: self.canvas.session().document().canvas,
            origin,
            shrink,
        };
        let primitives = self
            .egui_ctx
            .tessellate(shown.shapes.clone(), pixels_per_point);
        // egui-wgpu panics instead of returning an error when a buffer cannot
        // be made on a lost device, and a device can be lost at any point in
        // the frame. Such a panic is caught only when the device is lost; the
        // whole display is then replaced, so nothing half-updated is reused.
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let Display {
                gpu,
                presenter,
                egui_renderer,
                canvas_view,
                ants,
                overview,
                overview_texture,
                ..
            } = &mut self.display;
            for (id, deltas) in &textures.set {
                for delta in deltas {
                    egui_renderer.update_texture(&gpu.device, &gpu.queue, *id, delta);
                }
            }
            if let Some(rect) = upload {
                tracing::debug!(?rect, "canvas uploaded");
            }
            canvas_view.update(&gpu.device, &gpu.queue, self.canvas.display(), upload);
            let picture = match navigator {
                Some(size) => {
                    let made = overview.get_or_insert_with(|| Overview::new(&gpu.device, size));
                    let resized = made.size() != size;
                    if resized {
                        made.resize(&gpu.device, size);
                    }
                    let id = match *overview_texture {
                        Some(id) if !resized => id,
                        Some(id) => {
                            egui_renderer.update_egui_texture_from_wgpu_texture(
                                &gpu.device,
                                made.view(),
                                wgpu::FilterMode::Nearest,
                                id,
                            );
                            id
                        }
                        None => egui_renderer.register_native_texture(
                            &gpu.device,
                            made.view(),
                            wgpu::FilterMode::Nearest,
                        ),
                    };
                    // What it showed before it was hidden is old.
                    let whole = resized || overview_texture.is_none();
                    *overview_texture = Some(id);
                    if whole || upload.is_some() {
                        made.draw(
                            &gpu.device,
                            &gpu.queue,
                            canvas_view,
                            part,
                            if whole { None } else { upload },
                        );
                    }
                    Some((id, size))
                }
                None => {
                    if let Some(id) = overview_texture.take() {
                        egui_renderer.free_texture(&id);
                    }
                    if let Some(made) = overview.as_mut() {
                        made.clear_source();
                    }
                    None
                }
            };
            ants.show(
                &gpu.device,
                &gpu.queue,
                shown_ants.as_ref().map(|(selection, _, _)| selection),
                shown_ants
                    .as_ref()
                    .map_or(ugu_core::ops::Affine::IDENTITY, |(_, moved, _)| *moved),
            );
            let presented = match draw(
                &gpu.device,
                &gpu.queue,
                presenter,
                canvas_view,
                ants,
                shown_ants.map_or(0.0, |(_, _, phase)| phase),
                canvas_area,
                [placement, document],
                pixel_grid,
                egui_renderer,
                &primitives,
                pixels_per_point,
            ) {
                Some(frame) => {
                    let oldest_input = self.router.take_oldest_unpresented();
                    presenter.present(&gpu.queue, frame, oldest_input.map(|ticks| ticks.0));
                    if let Some(oldest_input) = oldest_input {
                        self.present_latency
                            .record(clock::seconds_since(clock::now(), oldest_input));
                    }
                    true
                }
                // The input stays marked unpresented and is drawn next time.
                None => {
                    self.repaint_at = Some(Instant::now() + FRAME_WAIT_LIMIT);
                    false
                }
            };

            for id in &textures.free {
                egui_renderer.free_texture(id);
            }
            (presented, picture)
        }));
        // Applied, or lost with a device whose display is replaced; epaint
        // asserts that none is dropped unapplied.
        textures.clear();
        if let Ok((_, picture)) = drawn
            && self.panels.navigator.picture != picture
        {
            // The navigator shows a picture it had not had yet.
            self.panels.navigator.picture = picture;
            self.needs_frame = true;
        }
        match drawn {
            Ok((true, _)) => {
                self.display.shown = Some(shown);
                self.display.slot_held = false;
            }
            Ok((false, _)) => {}
            Err(panic) => {
                if !self.display.gpu.check_removed() {
                    std::panic::resume_unwind(panic);
                }
                tracing::warn!("frame abandoned on the lost GPU device");
                self.needs_frame = true;
            }
        }
        tracing::debug!(
            ui_ms = (laid_out - started).as_secs_f64() * 1000.0,
            rest_ms = laid_out.elapsed().as_secs_f64() * 1000.0,
            "frame"
        );
    }

    fn collect_display_times(&mut self) {
        for displayed in self.display.presenter.take_display_times() {
            tracing::trace!(
                input_qpc = displayed.input_qpc,
                present_qpc = displayed.present_qpc,
                display_qpc = displayed.display_qpc,
                "frame displayed"
            );
            self.display_latency.record(clock::seconds_since(
                Ticks(displayed.display_qpc),
                Ticks(displayed.input_qpc),
            ));
        }
    }
}

/// Draws the pixels shown into `canvas_area` as the first placement places
/// them and the selection where the second places the document, then egui
/// over them, into the next buffer of `presenter`, and submits it.
/// Returns `None` when there is no buffer to draw into now.
#[expect(clippy::too_many_arguments, reason = "one frame's parts, used once")]
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    presenter: &mut Presenter,
    canvas: &mut DocumentView,
    ants: &mut Ants,
    ants_phase: f32,
    canvas_area: [u32; 4],
    [placement, document]: [Placement; 2],
    pixel_grid: bool,
    egui_renderer: &mut egui_wgpu::Renderer,
    primitives: &[egui::ClippedPrimitive],
    pixels_per_point: f32,
) -> Option<wgpu::SurfaceTexture> {
    let frame = match presenter.acquire(device) {
        Acquired::Frame(frame) => frame,
        Acquired::Skip => return None,
    };
    let size = presenter.size();
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: size,
        pixels_per_point,
    };
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let mut commands =
        egui_renderer.update_buffers(device, queue, &mut encoder, primitives, &screen);
    let view = frame
        .texture
        .create_view(&wgpu::TextureViewDescriptor::default());
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        canvas.draw(queue, &mut pass, canvas_area, placement, pixel_grid, size);
        ants.draw(
            queue,
            &mut pass,
            canvas_area,
            document,
            pixels_per_point,
            ants_phase,
            size,
        );
        pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
        egui_renderer.render(&mut pass, primitives, &screen);
    }
    commands.push(encoder.finish());
    queue.submit(commands);
    Some(frame)
}

/// egui-winit's own mapping (`translate_cursor`, not public).
fn winit_cursor(icon: egui::CursorIcon) -> Option<winit::window::CursorIcon> {
    use egui::CursorIcon as E;
    use winit::window::CursorIcon as W;
    Some(match icon {
        E::None => return None,
        E::Default => W::Default,
        E::ContextMenu => W::ContextMenu,
        E::Help => W::Help,
        E::PointingHand => W::Pointer,
        E::Progress => W::Progress,
        E::Wait => W::Wait,
        E::Cell => W::Cell,
        E::Crosshair => W::Crosshair,
        E::Text => W::Text,
        E::VerticalText => W::VerticalText,
        E::Alias => W::Alias,
        E::Copy => W::Copy,
        E::Move => W::Move,
        E::NoDrop => W::NoDrop,
        E::NotAllowed => W::NotAllowed,
        E::Grab => W::Grab,
        E::Grabbing => W::Grabbing,
        E::AllScroll => W::AllScroll,
        E::ResizeHorizontal => W::EwResize,
        E::ResizeNeSw => W::NeswResize,
        E::ResizeNwSe => W::NwseResize,
        E::ResizeVertical => W::NsResize,
        E::ResizeEast => W::EResize,
        E::ResizeSouthEast => W::SeResize,
        E::ResizeSouth => W::SResize,
        E::ResizeSouthWest => W::SwResize,
        E::ResizeWest => W::WResize,
        E::ResizeNorthWest => W::NwResize,
        E::ResizeNorth => W::NResize,
        E::ResizeNorthEast => W::NeResize,
        E::ResizeColumn => W::ColResize,
        E::ResizeRow => W::RowResize,
        E::ZoomIn => W::ZoomIn,
        E::ZoomOut => W::ZoomOut,
    })
}

fn egui_modifiers(state: winit::keyboard::ModifiersState) -> egui::Modifiers {
    let mac_cmd = cfg!(target_os = "macos") && state.super_key();
    let ctrl = state.control_key();
    egui::Modifiers {
        alt: state.alt_key(),
        ctrl,
        shift: state.shift_key(),
        mac_cmd,
        command: if cfg!(target_os = "macos") {
            mac_cmd
        } else {
            ctrl
        },
    }
}
