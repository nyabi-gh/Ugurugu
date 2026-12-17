// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! New, open, save, save as, close and inserting an image, and the
//! question before unsaved changes are dropped.
//!
//! Dialogs run on threads of their own; reading and writing run in order on
//! one file thread, so a later save never finishes before an earlier one to
//! the same file. A save writes the snapshot taken when it started, and the
//! document counts as saved only in that state. An export renders the frame
//! shown when it started, on a thread of its own (`export`).
//!
//! Unsaved work is also written for automatic recovery on the file thread,
//! in order with saves, so a write queued before a save or a clean close
//! never brings back what they removed.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ugu_core::document::{Document, LayerId, limits};
use ugu_core::history::StateId;
use ugu_core::ops::{AssetId, Sampling};
use ugu_core::store::Asset;
use ugu_platform::dialog::{Dialog, FileType};
use ugu_session::TextStyle;

use crate::canvas::Canvas;
use crate::export::{self, Animation, Exporting, Job as ExportJob, Outcome};
use crate::i18n::{tr, tr_with};
use crate::recovery::{self, Found, Meta};
use crate::settings::preset::{self, PresetError};
use crate::{theme, widgets};

fn args_name(name: String) -> fluent_bundle::FluentArgs<'static> {
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("name", name);
    args
}

fn recovered_name(name: String) -> String {
    const KNOWN_SUFFIXES: [&str; 4] = ["-recovered", " (복구됨)", "（復元）", "（已恢复）"];
    let suffix = tr_with("recovery-name", &args_name(String::new()));
    if KNOWN_SUFFIXES.iter().any(|s| name.ends_with(s))
        || (!suffix.is_empty() && name.ends_with(&suffix))
    {
        name
    } else {
        tr_with("recovery-name", &args_name(name))
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

fn args_path(path: &Path) -> fluent_bundle::FluentArgs<'static> {
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("path", path.display().to_string());
    args
}

fn file_type(name: &'static str, extensions: &'static [&'static str]) -> FileType {
    FileType {
        name: tr(name),
        extensions,
    }
}

fn document_type() -> FileType {
    file_type("type-document", &["ugurugu"])
}

/// What opens: documents, 2.2.13 projects, and PSD files, imported as new ones.
fn open_type() -> FileType {
    file_type("type-open", &["ugurugu", "ugu", "psd"])
}

fn psd_type() -> FileType {
    file_type("type-psd", &["psd"])
}

/// The export size, of `sizes` of `canvas`, as a drop-down list.
fn size_row(ui: &mut egui::Ui, id: &str, canvas: [u32; 2], sizes: &[[u32; 2]], index: &mut usize) {
    let original = export::original(canvas, sizes);
    let label = |index: usize| {
        let [width, height] = sizes[index];
        if index == original {
            format!("{}  ({width} × {height})", tr("export-size-original"))
        } else if index < original {
            let percent = width / canvas[0] * 100;
            format!("{width} × {height}  ({percent}%)")
        } else {
            format!("{width} × {height}")
        }
    };
    widgets::setting_row(ui, true, tr("export-size"), None, |ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(label(*index))
            .width(190.0)
            .show_ui(ui, |ui| {
                for choice in 0..sizes.len() {
                    widgets::choice(ui, index, choice, &label(choice));
                }
            })
            .response
            .widget_info(|| {
                let mut info =
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr("export-size"));
                info.current_text_value = Some(label(*index));
                info
            });
    });
}

/// What enlarging pixel art does, under its export size.
fn pixel_blocks_note(ui: &mut egui::Ui) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(tr("export-pixel-blocks"))
                .size(theme::SMALL)
                .color(theme::muted()),
        )
        .wrap(),
    );
}

fn still_types() -> Vec<FileType> {
    vec![
        file_type("type-png", &["png"]),
        file_type("type-jpeg", &["jpg", "jpeg"]),
    ]
}

fn tools_type() -> FileType {
    file_type("type-tools", &[preset::EXTENSION])
}

/// What an image can be inserted from, as 2.2.13 offers.
fn image_type() -> FileType {
    file_type(
        "type-image",
        &["png", "jpg", "jpeg", "webp", "bmp", "gif", "tif", "tiff"],
    )
}

/// 2.2.13's new document.
const NEW_CANVAS: [u32; 2] = [1024, 768];

/// A new document of `size` whose layer is named in the interface's
/// language, as the layers added to it are.
fn new_document(size: [u32; 2]) -> Document {
    let mut document = Document::new(size);
    for layer in &mut document.layers {
        layer.name = crate::i18n::new_name(ugu_session::Named::Layer, layer.id.0);
    }
    document
}

/// How long a save or export runs before the status bar says it is running.
const PROGRESS_DELAY: Duration = Duration::from_millis(300);

/// What finished off the render thread.
pub enum FileEvent {
    /// A dialog closed: the chosen path, or `None` when cancelled.
    Picked(Purpose, Option<PathBuf>),
    /// Opening a file dialog failed (for example, when no desktop portal is
    /// available).
    DialogFailed,
    Opened(PathBuf, Result<Opened, String>),
    /// How save `number` of document `document` ended.
    Saved {
        number: u64,
        document: u64,
        path: PathBuf,
        state: StateId,
        result: Result<(), String>,
    },
    /// How export `number` ended.
    Exported {
        number: u64,
        path: PathBuf,
        /// Whether the document exported had an opaque background.
        opaque: bool,
        outcome: Outcome,
    },
    /// An image read to insert into document `.1`, as an asset.
    Inserted(PathBuf, u64, Result<(AssetId, Asset), String>),
    /// A tool preset file read.
    ToolsRead(PathBuf, u64, Result<Vec<u8>, PresetError>),
    FontRead(PathBuf, u64, Result<Vec<u8>, String>),
    ToolsWritten(PathBuf, Result<(), String>),
    /// This window's recovery folder is locked, and the folders of windows
    /// no longer running were found.
    RecoveryBegun(Result<Vec<Found>, String>),
    /// How tab `.0`'s recovery write numbered `.1` ended.
    RecoveryWritten(u64, u64, Result<(), String>),
    /// Work read back from a folder found at start.
    Recovered(Result<Box<Recovered>, String>),
    Update(crate::update::Event),
}

pub enum Opened {
    /// With the paint layer that was being edited, if saved.
    Document(Box<Document>, [u8; 16], Option<LayerId>),
    /// A 2.2.13 project, which becomes a new document.
    Imported(Box<ugu_io::legacy::Imported>),
}

/// Work read back, and the folder it came from.
pub struct Recovered {
    found: Found,
    document: Document,
    id: [u8; 16],
    meta: Meta,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open,
    SubView,
    SaveAs(u64),
    ExportImage(u64),
    ExportPsd(u64, i64),
    ExportAnimation(u64),
    InsertImage(u64),
    ImportTools(u64),
    ImportFont(u64),
    ExportTools(u64),
    /// The default save folder, for the settings.
    SaveFolder,
}

/// The animation export options being chosen.
struct AnimationDialog {
    generation: u64,
    format: Animation,
    /// Into `export::sizes` of the document.
    size: usize,
    keep_transparency: bool,
    budget: u64,
}

/// The image export size being chosen for a pixel art document.
struct ImageDialog {
    generation: u64,
    /// Into `export::sizes` of the document.
    size: usize,
}

/// What becomes of work left by a window no longer running.
#[derive(Clone, Copy)]
enum Answer {
    Recover,
    Discard,
    Later,
}

/// What waits for unsaved changes to be dealt with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    New,
    Open,
    Close,
    /// Recovers the work first in `Files::found`.
    Recover,
    /// Installs the downloaded update, which closes the window.
    Update,
    /// Closes the tab shown.
    CloseTab,
}

enum Job {
    Save {
        number: u64,
        /// Which document of the window's it is.
        generation: u64,
        document: Arc<Document>,
        id: [u8; 16],
        /// The layer being edited, chosen again when the file is opened.
        layer: LayerId,
        path: PathBuf,
        state: StateId,
    },
    Open(PathBuf),
    /// Reads an image no larger than `fit`, for document `generation`.
    Insert {
        path: PathBuf,
        fit: [u32; 2],
        generation: u64,
    },
    ReadTools(PathBuf, u64),
    ReadFont(PathBuf, u64),
    WriteTools {
        path: PathBuf,
        bytes: Vec<u8>,
    },
    BeginRecovery {
        root: PathBuf,
        folder: PathBuf,
    },
    WriteRecovery {
        folder: PathBuf,
        /// The generation of the tab whose work it is.
        tab: u64,
        document: Arc<Document>,
        id: [u8; 16],
        meta: Meta,
    },
    ForgetRecovery(PathBuf),
    ReadRecovery(Box<Found>),
    DiscardRecovery(Box<Found>),
    /// Removes this window's folder as it closes.
    EndRecovery,
    /// Answered once the jobs before it are done.
    Flush(Sender<()>),
    /// Ends the file thread once the jobs before it are done.
    Stop,
}

/// What a recovery write was of: the document's revision and whatever is
/// pending outside it, which changes without a new revision.
#[derive(Clone, Debug, PartialEq)]
struct Mark {
    /// Which of the window's documents.
    generation: u64,
    revision: u64,
    transform: Option<(ugu_session::Pending, Sampling)>,
    /// Where, which layout, and what the text is drawn with.
    text: Option<(LayerId, [f64; 2], usize, TextStyle)>,
}

impl Mark {
    fn of(canvas: &Canvas) -> Self {
        Self::of_session(canvas.generation(), canvas.session())
    }

    fn of_session(generation: u64, session: &ugu_session::Session) -> Self {
        Self {
            generation,
            revision: session.revision(),
            transform: session
                .pending()
                .map(|pending| (pending.clone(), session.transform_sampling())),
            text: session.placed_text().map(|placed| {
                (
                    placed.layer,
                    placed.at,
                    Arc::as_ptr(&placed.outline) as usize,
                    *session.text_style(),
                )
            }),
        }
    }
}

/// This window's automatic recovery.
struct Recovering {
    folder: PathBuf,
    /// Whether the last write failed, so the failure is said once.
    failing: bool,
    /// Each tab's, by its document's generation.
    tabs: HashMap<u64, TabRecovery>,
}

/// How a tab's work stands on disk.
#[derive(Default)]
struct TabRecovery {
    sequence: u64,
    /// Whether a generation may be on disk.
    stored: bool,
    /// The work as last written.
    written: Option<Mark>,
    /// Since when the work is not on disk, when it last changed, and how it
    /// is now.
    unwritten: Option<(Instant, Instant, Mark)>,
    writing: bool,
    /// The work whose write failed last, and when: written again once it
    /// changes, or after `recovery::LONGEST`.
    failed: Option<(Mark, Instant)>,
    /// Work recovered from another folder, removed once write `.0` or a
    /// later one is on disk here, or the work is saved, dropped or closed.
    handoff: Option<(u64, Found)>,
}

impl TabRecovery {
    fn due(&self) -> Option<Instant> {
        let (since, last, _) = self.unwritten.as_ref()?;
        (!self.writing).then(|| (*last + recovery::QUIET).min(*since + recovery::LONGEST))
    }
}

/// Where a document is kept and what it goes by: the file side of a tab.
#[derive(Clone, Debug, PartialEq)]
pub struct DocumentFile {
    pub path: Option<PathBuf>,
    pub id: [u8; 16],
    /// The name recovered or imported work goes by until it is saved, and
    /// the file it came from, if any.
    pub unsaved_name: Option<String>,
    pub unsaved_from: Option<PathBuf>,
}

impl DocumentFile {
    /// A document never saved, with an id of its own.
    pub fn new() -> Self {
        Self {
            path: None,
            id: new_id(),
            unsaved_name: None,
            unsaved_from: None,
        }
    }

    /// The file's name without its extension, or what the work goes by
    /// until it is saved.
    pub fn display_name(&self) -> String {
        match self.path.as_deref().and_then(Path::file_stem) {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self
                .unsaved_name
                .clone()
                .unwrap_or_else(|| tr("untitled").to_owned()),
        }
    }
}

pub struct Files {
    to_worker: Sender<Job>,
    worker: Option<JoinHandle<()>>,
    /// Sends events back to the render thread.
    events: Arc<dyn Fn(FileEvent) + Send + Sync>,
    owner: isize,
    /// Asking whether to save before this action.
    confirm: Option<Action>,
    /// Asking whether closing or updating stops the export under way.
    export_question: Option<Action>,
    /// What to tell once, as a dialog with its title, until it is closed:
    /// what the start found, which a file opened at once must not wipe from
    /// the status bar.
    told: Option<(String, String)>,
    /// Closing or updating asked for while a save, a read or a dialog was
    /// under way, and whether it also waits for the export to end.
    closing: Option<(Action, bool)>,
    /// Runs once save `.0` succeeds; `None` until that save starts.
    after_save: Option<(Option<u64>, Action)>,
    /// Saves started, and those not ended: number, tab generation, target.
    saves_started: u64,
    saving: Vec<(u64, u64, PathBuf)>,
    /// How many documents are being read to open.
    opening: u32,
    /// Only the exact (tab generation, revision) the user discarded.
    discarded: Vec<(u64, u64)>,
    busy_dialog: bool,
    pub subview_path: Option<PathBuf>,
    /// The default save folder from the settings, `None` for Documents.
    default_save_folder: Option<PathBuf>,
    recent_files: Vec<PathBuf>,
    recent_changed: bool,
    /// A default save folder chosen, for the settings to take.
    chosen_save_folder: Option<PathBuf>,
    /// The long edge animations were last exported at, from the settings.
    export_edge: Option<u32>,
    /// One chosen since, for the settings.
    chosen_export_edge: Option<u32>,
    /// How many times pixel art was last enlarged when exported, from the
    /// settings.
    pixel_export_times: Option<u32>,
    /// One chosen since, for the settings.
    chosen_pixel_export_times: Option<u32>,
    /// What the status bar says.
    message: Option<String>,
    /// Whether it says what failed, which goes before progress and notes.
    failing: bool,
    /// What it says instead from then on, unless something else is said first.
    upcoming: Option<(String, Instant)>,
    close: bool,
    recovery: Option<Recovering>,
    /// Work of windows no longer running, to ask about in turn.
    found: VecDeque<Found>,
    confirming_discard: bool,
    /// Asking about recovered work is waiting for it to be read.
    reading_found: bool,
    exporting: Option<Exporting>,
    /// The animation export options asked for, while they are.
    animation_dialog: Option<AnimationDialog>,
    /// The pixel art image export size asked for, while it is.
    image_dialog: Option<ImageDialog>,
    psd_dialog: Option<(u64, i64, export::PsdSummary)>,
    /// The new document's size, while it is asked for.
    new_document: Option<[i64; 2]>,
    /// Whether the new document asked for is in pixel mode.
    new_pixel: bool,
    /// Pixel art's pixel size last chosen for a new document: each of its
    /// pixels is shown and exported as this many across.
    new_pixel_size: u32,
    /// The pixel sizes of the new pixel art made, by its tab's generation:
    /// a document keeps none of its own.
    made_pixel_sizes: HashMap<u64, u32>,
    /// The animation export chosen, waiting for where it goes.
    animation_job: Option<ExportJob>,
    /// How many times the image export chosen is enlarged, waiting for
    /// where it goes.
    image_times: Option<u32>,
    /// Cancelled exports whose threads may still be finishing.
    cancelled: Vec<Exporting>,
    /// The export cancelled last, whose file may still have been put in
    /// place if it was that far.
    last_cancelled: Option<u64>,
    exports: u64,
    updates: crate::update::Updates,
    /// Documents to show once nothing is asked about the tab shown.
    held: VecDeque<Held>,
}

/// A document that would change the tab shown while a question or dialog is
/// about it.
enum Held {
    Path(PathBuf),
    Opened(PathBuf, Result<Opened, String>),
    Dropped(PathBuf),
}

/// A fresh document id, from the same entropy as hash seeds.
fn new_id() -> [u8; 16] {
    use std::hash::{BuildHasher, RandomState};
    let state = RandomState::new();
    let high = state.hash_one(1u8).to_le_bytes();
    let low = state.hash_one(2u8).to_le_bytes();
    let mut id = [0; 16];
    id[..8].copy_from_slice(&high);
    id[8..].copy_from_slice(&low);
    // RFC 9562 version 4, variant 1.
    id[6] = (id[6] & 0x0f) | 0x40;
    id[8] = (id[8] & 0x3f) | 0x80;
    id
}

impl Files {
    /// `owner` is the window the dialogs belong to.
    pub fn new(owner: isize, events: impl Fn(FileEvent) + Send + Sync + 'static) -> Self {
        let events: Arc<dyn Fn(FileEvent) + Send + Sync> = Arc::new(events);
        let update_events = events.clone();
        let updates =
            crate::update::Updates::new(move |event| update_events(FileEvent::Update(event)));
        let (to_worker, jobs) = channel::<Job>();
        let worker_events = events.clone();
        let worker = std::thread::Builder::new()
            .name("files".to_owned())
            .spawn(move || {
                // Kept on the file thread so `EndRecovery` always unlocks and
                // removes the folder even if `Files::end` runs before the
                // render thread handles `RecoveryBegun`.
                let mut active_recovery: Option<(PathBuf, File)> = None;
                for job in jobs {
                    if let Job::Stop = job {
                        break;
                    }
                    if let Some(event) = run_answering(job, |job| run(job, &mut active_recovery)) {
                        let recent = recent_document(&event);
                        worker_events(event);
                        // After the answer: the shell can take long for a
                        // document on a network share.
                        if let Some(path) = recent {
                            ugu_platform::recent::add(&path);
                        }
                    }
                }
            })
            .expect("cannot start the file thread");
        Self {
            to_worker,
            worker: Some(worker),
            events,
            owner,
            confirm: None,
            export_question: None,
            told: None,
            closing: None,
            after_save: None,
            saves_started: 0,
            saving: Vec::new(),
            opening: 0,
            discarded: Vec::new(),
            busy_dialog: false,
            subview_path: None,
            default_save_folder: None,
            recent_files: Vec::new(),
            recent_changed: false,
            chosen_save_folder: None,
            export_edge: None,
            chosen_export_edge: None,
            pixel_export_times: None,
            chosen_pixel_export_times: None,
            message: None,
            failing: false,
            upcoming: None,
            close: false,
            recovery: None,
            found: VecDeque::new(),
            confirming_discard: false,
            reading_found: false,
            exporting: None,
            animation_dialog: None,
            image_dialog: None,
            psd_dialog: None,
            new_document: None,
            new_pixel: false,
            new_pixel_size: 1,
            made_pixel_sizes: HashMap::new(),
            animation_job: None,
            image_times: None,
            cancelled: Vec::new(),
            last_cancelled: None,
            exports: 0,
            updates,
            held: VecDeque::new(),
        }
    }

    /// Starts keeping unsaved work under `root`, in a folder of this
    /// window's, and looks for work left by windows no longer running.
    pub fn start_recovery(&mut self, root: Option<PathBuf>) {
        let Some(root) = root else {
            tracing::warn!("no folder for automatic recovery; unsaved work is not kept");
            return;
        };
        let name: String = new_id().iter().map(|byte| format!("{byte:02x}")).collect();
        let folder = root.join(name);
        let _ = self.to_worker.send(Job::BeginRecovery {
            root,
            folder: folder.clone(),
        });
        self.recovery = Some(Recovering {
            folder,
            failing: false,
            tabs: HashMap::new(),
        });
    }

    /// Writes each tab's unsaved work once editing has paused, or has gone
    /// on for long, and removes what was written once the work is saved,
    /// dropped or its tab closed.
    pub fn keep_recovery(&mut self, canvas: &mut Canvas, now: Instant) {
        self.keep_recovery_now(canvas, now, false);
    }

    /// Writes each tab's work not yet on disk at once, as the OS ends the
    /// session without the window closing; `written` hears once it is on
    /// disk, or is dropped when there is nowhere to write it.
    pub fn keep_for_session_end(&mut self, canvas: &mut Canvas, written: Sender<()>) {
        if self.recovery.is_none() {
            return;
        }
        self.keep_recovery_now(canvas, Instant::now(), true);
        let _ = self.to_worker.send(Job::Flush(written));
    }

    /// As `keep_recovery`; `all` writes what is not on disk without
    /// waiting for editing to pause.
    fn keep_recovery_now(&mut self, canvas: &mut Canvas, now: Instant, all: bool) {
        let Some(recovering) = self.recovery.as_mut() else {
            return;
        };
        let open = canvas.tab_generations();
        let closed: Vec<u64> = recovering
            .tabs
            .keys()
            .filter(|generation| !open.contains(generation))
            .copied()
            .collect();
        for generation in closed {
            let tab = self
                .recovery
                .as_mut()
                .and_then(|recovering| recovering.tabs.remove(&generation));
            if let Some(tab) = tab {
                self.forget_recovery(generation, tab);
            }
        }
        let shown = canvas.generation();
        let mut due = Vec::new();
        for (generation, session) in canvas.sessions() {
            let Some(recovering) = self.recovery.as_mut() else {
                return;
            };
            let tab = recovering.tabs.entry(generation).or_default();
            if !session.is_dirty() {
                tab.unwritten = None;
                tab.written = None;
                let sequence = tab.sequence;
                let old = std::mem::take(tab);
                // Keep sequence monotonic so in-flight replies from before the
                // save/undo cannot match a clean state or a later write.
                tab.sequence = sequence;
                self.forget_recovery(generation, old);
                continue;
            }
            let mark = if generation == shown {
                Mark::of(canvas)
            } else {
                Mark::of_session(generation, session)
            };
            let failed_lately = tab.failed.as_ref().is_some_and(|(failed, at)| {
                *failed == mark && now < *at + recovery::LONGEST && !all
            });
            if tab.written.as_ref() == Some(&mark) || failed_lately {
                tab.unwritten = None;
                continue;
            }
            match &mut tab.unwritten {
                Some((_, last, seen)) => {
                    if *seen != mark {
                        *last = now;
                        *seen = mark;
                    }
                }
                None => tab.unwritten = Some((now, now, mark)),
            }
            if all || tab.due().is_some_and(|at| at <= now) {
                due.push(generation);
            }
        }
        for generation in due {
            self.write_recovery(canvas, generation);
        }
    }

    /// Removes what tab `generation` wrote, and the work it took over.
    fn forget_recovery(&mut self, generation: u64, tab: TabRecovery) {
        let Some(recovering) = self.recovery.as_ref() else {
            return;
        };
        if tab.stored {
            let folder = recovery::tab_folder(&recovering.folder, generation);
            let _ = self.to_worker.send(Job::ForgetRecovery(folder));
        }
        if let Some((_, found)) = tab.handoff {
            let _ = self.to_worker.send(Job::DiscardRecovery(Box::new(found)));
        }
    }

    /// When unsaved work is next due to be written.
    pub fn recovery_due(&self) -> Option<Instant> {
        self.recovery
            .as_ref()?
            .tabs
            .values()
            .filter_map(TabRecovery::due)
            .min()
    }

    /// Writes tab `generation`'s work as saving would; the tab shown's with a
    /// pending transform or placed text in it, leaving them pending.
    fn write_recovery(&mut self, canvas: &mut Canvas, generation: u64) {
        let Some(recovering) = self.recovery.as_mut() else {
            return;
        };
        let (name, path, id, layer, mark, document) = if generation == canvas.generation() {
            let file = canvas.file();
            let (name, path, id) = (file.display_name(), file.path.clone(), file.id);
            let mark = Mark::of(canvas);
            let document = match canvas.session().settled_document() {
                Ok(Some(document)) => Arc::new(document),
                Ok(None) => canvas.snapshot_now(),
                // Kept in the window until applied or cancelled; the
                // document cannot hold it.
                Err(error) => {
                    tracing::warn!(%error, "work pending is not written for recovery");
                    canvas.snapshot_now()
                }
            };
            let layer = canvas.session().current_layer();
            (name, path, id, layer, mark, document)
        } else {
            // A tab left has nothing pending: leaving applies it.
            let Some((session, file)) = canvas.hidden_tab(generation) else {
                return;
            };
            let (name, path, id) = (file.display_name(), file.path.clone(), file.id);
            let (layer, mark) = (
                session.current_layer(),
                Mark::of_session(generation, session),
            );
            let Some(document) = canvas.hidden_document(generation) else {
                return;
            };
            (name, path, id, layer, mark, document)
        };
        let tab = recovering.tabs.entry(generation).or_default();
        tab.sequence += 1;
        let meta = Meta {
            layer: Some(layer),
            ..Meta::new(tab.sequence, name, path, document.canvas)
        };
        let _ = self.to_worker.send(Job::WriteRecovery {
            folder: recovery::tab_folder(&recovering.folder, generation),
            tab: generation,
            document,
            id,
            meta,
        });
        tab.writing = true;
        tab.stored = true;
        tab.written = Some(mark);
        tab.unwritten = None;
    }

    /// Removes this window's recovery folder and waits for the file thread
    /// to finish, as the window closes normally.
    pub fn end(&mut self) {
        if self.recovery.take().is_some() {
            let _ = self.to_worker.send(Job::EndRecovery);
        }
        // Left for the next start.
        self.found.clear();
        self.confirming_discard = false;
        // Their unfinished files are removed before the process ends.
        for export in self
            .exporting
            .take()
            .into_iter()
            .chain(self.cancelled.drain(..))
        {
            export.cancel();
            export.join();
        }
        let _ = self.to_worker.send(Job::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }

    pub fn new_canvas() -> Document {
        new_document(NEW_CANVAS)
    }

    /// Whether the window should close now.
    pub fn should_close(&self) -> bool {
        self.close
    }

    pub fn message(&self) -> Option<&str> {
        if self.failing {
            return self.message.as_deref();
        }
        if self.updates.busy() {
            return Some(tr("update-downloading"));
        }
        match &self.upcoming {
            Some((text, from)) if *from <= Instant::now() => Some(text),
            _ => self.message.as_deref(),
        }
    }

    /// When the upcoming message is due.
    pub fn message_due(&self) -> Option<Instant> {
        self.upcoming
            .as_ref()
            .map(|(_, from)| *from)
            .filter(|from| *from > Instant::now())
    }

    /// Whether the message says what failed.
    pub fn failing(&self) -> bool {
        self.failing
    }

    fn say(&mut self, text: String) {
        self.message = Some(text);
        self.failing = false;
        self.upcoming = None;
    }

    /// Says what failed, kept until something else is said.
    pub fn fail(&mut self, text: String) {
        self.say(text);
        self.failing = true;
    }

    fn clear_message(&mut self) {
        self.message = None;
        self.failing = false;
        self.upcoming = None;
    }

    /// Says what is under way only if it is still under way after a moment,
    /// so a quick save does not flash its progress.
    fn say_if_slow(&mut self, text: String) {
        self.failing = false;
        self.upcoming = Some((text, Instant::now() + PROGRESS_DELAY));
    }

    /// The window title: file name, a mark for unsaved changes.
    pub fn title(&self, canvas: &Canvas) -> String {
        // As its tab names it.
        let name = canvas.tab_infos().swap_remove(canvas.tab_position()).name;
        let mark = if canvas.session().is_dirty() { "*" } else { "" };
        format!("{name}{mark} - Ugurugu")
    }

    /// Starts `action`, first asking about unsaved changes.
    pub fn request(&mut self, action: Action, canvas: &mut Canvas) {
        let closes = matches!(action, Action::Close | Action::Update);
        if self.busy() {
            // Closing waits for it rather than being lost; one asked for
            // before the save under way already runs after it.
            if closes && !matches!(self.after_save, Some((_, Action::Close | Action::Update))) {
                tracing::info!(
                    saving = self.saving.len(),
                    dialog = self.busy_dialog,
                    opening = self.opening,
                    "closing waits"
                );
                self.closing = Some((action, false));
                self.say(tr("close-waits").to_owned());
            }
            return;
        }
        if closes {
            self.closing = None;
        }
        match action {
            // Nothing open closes: what is made or read goes in a tab.
            Action::New | Action::Open | Action::Recover => self.proceed(action, canvas),
            Action::Close | Action::Update if self.exporting.is_some() => {
                tracing::info!("closing asks about the export");
                self.export_question = Some(action);
            }
            Action::Close | Action::Update => {
                self.discarded.clear();
                self.close_next(action, canvas);
            }
            Action::CloseTab if canvas.session().is_dirty() => self.confirm = Some(action),
            Action::CloseTab => self.proceed(action, canvas),
        }
    }

    /// Shows the next tab with unsaved changes and asks about them, or does
    /// `action` once none is left.
    fn close_next(&mut self, action: Action, canvas: &mut Canvas) {
        if let Some(index) = canvas.dirty_tab(&self.discarded) {
            // The canvas says why it cannot be shown.
            if canvas.show_tab(index) {
                tracing::info!("closing asks about unsaved changes");
                self.confirm = Some(action);
            } else {
                self.discarded.clear();
            }
            return;
        }
        self.discarded.clear();
        if action == Action::Update {
            match self.updates.apply() {
                Ok(()) => self.close = true,
                Err(error) => tracing::warn!(error, "the update cannot be installed"),
            }
        } else {
            self.close = true;
        }
    }

    /// Whether a save, a file dialog or opening a document is under way,
    /// which what replaces or closes the document waits for.
    fn busy(&self) -> bool {
        !self.saving.is_empty() || self.busy_dialog || self.opening > 0
    }

    /// Drops what was to run after the save asked for.
    fn forget_after_save(&mut self) {
        if let Some((_, action)) = self.after_save.take() {
            self.forget(action);
        }
    }

    /// Drops what `action` had under way once it is not taken.
    fn forget(&mut self, action: Action) {
        if matches!(action, Action::Close | Action::Update) {
            self.discarded.clear();
        }
    }

    fn proceed(&mut self, action: Action, canvas: &mut Canvas) {
        match action {
            // As 2.2.13, the size is asked for after unsaved changes are,
            // starting from the document's.
            Action::New => {
                // Pixel art is asked for as its finished picture, when
                // made here with a pixel size; else from its canvas.
                self.new_pixel = canvas.session().pixel_mode();
                let pixel = if self.new_pixel {
                    let made = self.made_pixel_sizes.get(&canvas.generation());
                    self.new_pixel_size = made.copied().unwrap_or(1);
                    self.new_pixel_size
                } else {
                    1
                };
                self.new_document = Some(
                    canvas
                        .session()
                        .document()
                        .canvas
                        .map(|side| i64::from(side * pixel)),
                );
            }
            Action::Open => self.pick(Purpose::Open, Dialog::Open(open_type())),
            Action::Close | Action::Update => {
                let generation = canvas.generation();
                if canvas.session().is_dirty() {
                    self.discarded
                        .push((generation, canvas.session().revision()));
                }
                self.close_next(action, canvas);
                // Switching tabs commits pending text or transforms as part
                // of the edit the user just chose to discard.
                if let Some((last, revision)) = self.discarded.last_mut()
                    && *last == generation
                    && let Some((session, _)) = canvas.hidden_tab(generation)
                {
                    *revision = session.revision();
                }
            }
            Action::CloseTab => {
                canvas.close_tab(canvas.tab_position(), Self::new_canvas());
                self.clear_message();
            }
            Action::Recover => {
                if let Some(found) = self.found.pop_front() {
                    self.reading_found = true;
                    let _ = self.to_worker.send(Job::ReadRecovery(Box::new(found)));
                }
            }
        }
    }

    /// Puts a document read in a tab of its own, or in place of the tab
    /// shown when that holds nothing to keep, as the empty one a window
    /// starts with; `saved` when it is on disk as it is. `false`, with the
    /// reason said, when no tab could be opened.
    fn show_document(&mut self, canvas: &mut Canvas, document: Document, saved: bool) -> bool {
        if canvas.is_pristine() {
            canvas.replace(document, saved);
            return true;
        }
        // `false` is said by the canvas.
        canvas.open_tab(document, saved).unwrap_or_else(|error| {
            tracing::error!(%error, "cannot start a tab's canvas cache thread");
            self.fail(tr("tab-failed").to_owned());
            false
        })
    }

    /// The tab currently saving to `path`, if it is still open.
    fn tab_saving_path(&self, path: &Path, canvas: &Canvas) -> Option<usize> {
        let generation = self
            .saving
            .iter()
            .find(|(_, _, target)| crate::canvas::same_file(target, path))
            .map(|(_, generation, _)| *generation)?;
        canvas
            .tab_generations()
            .iter()
            .position(|&open| open == generation)
    }

    /// Shows a document read.
    fn show_opened(&mut self, path: PathBuf, opened: Opened, canvas: &mut Canvas) {
        // Asked for twice, as by two starts, before the first was read, or
        // while another tab is already saving to the same file.
        if matches!(opened, Opened::Document(..))
            && let Some(index) = canvas
                .tab_with_path(&path)
                .or_else(|| self.tab_saving_path(&path, canvas))
        {
            let _ = canvas.show_tab(index);
            return;
        }
        match opened {
            Opened::Document(document, id, layer) => {
                if !self.show_document(canvas, *document, true) {
                    return;
                }
                if let Some(layer) = layer {
                    canvas
                        .edit(|session| session.select_layer(layer))
                        .expect("nothing is pending in a new document");
                }
                *canvas.file_mut() = DocumentFile {
                    path: Some(path),
                    id,
                    unsaved_name: None,
                    unsaved_from: None,
                };
                self.clear_message();
            }
            // Like 2.2.13's .wawa import: a new document not yet saved,
            // named after the file, saved as .ugurugu next to it.
            Opened::Imported(imported) => {
                let ugu_io::legacy::Imported { document, active } = *imported;
                if !self.show_document(canvas, document, false) {
                    return;
                }
                if let Some(active) = active {
                    canvas
                        .edit(|session| session.select_layer(active))
                        .expect("nothing is pending in a new document");
                }
                self.say(tr_with("legacy-imported", &args_name(file_name(&path))));
                *canvas.file_mut() = DocumentFile {
                    unsaved_name: path
                        .file_stem()
                        .map(|stem| stem.to_string_lossy().into_owned()),
                    unsaved_from: Some(path),
                    ..DocumentFile::new()
                };
            }
        }
    }

    /// Checks for an update now and says what it found.
    pub fn check_for_updates(&mut self) {
        self.updates.check(true);
    }

    /// Whether to check for updates by itself, and when the last check
    /// finished.
    pub fn follow_updates(&mut self, automatic: bool) {
        self.updates.follow(automatic);
    }

    /// When the automatic update check is due.
    pub fn update_due(&self) -> Option<Instant> {
        self.updates.due()
    }

    /// Starts the automatic update check once it is due.
    pub fn keep_updates(&mut self, now: Instant) {
        self.updates.tick(now);
    }

    /// The update question or notice, once nothing else is asked, and
    /// installing the downloaded update once nothing is under way.
    pub fn ask_update(&mut self, ctx: &egui::Context, asking: bool, canvas: &mut Canvas) {
        let asking = asking || self.asking();
        if !asking && !self.busy() && self.updates.take_install() {
            self.request(Action::Update, canvas);
        }
        self.updates.ask(ctx, asking);
    }

    /// Closes, or updates, as asked while a save, a read, a dialog or the
    /// export was under way, once none is and nothing else is asked.
    pub fn resume_closing(&mut self, asking: bool, canvas: &mut Canvas) {
        let Some((action, after_export)) = self.closing else {
            return;
        };
        if asking
            || self.asking()
            || self.busy()
            || self.close
            || (after_export && self.exporting.is_some())
        {
            return;
        }
        self.closing = None;
        self.request(action, canvas);
    }

    /// Reads the document at `path` into a tab, or shows the tab it is open
    /// in already.
    pub fn open_path(&mut self, path: PathBuf, canvas: &mut Canvas) {
        if self.holding_tab() {
            self.held.push_back(Held::Path(path));
            return;
        }
        if let Some(index) = canvas
            .tab_with_path(&path)
            .or_else(|| self.tab_saving_path(&path, canvas))
        {
            let _ = canvas.show_tab(index);
            return;
        }
        self.opening += 1;
        self.say_if_slow(tr_with("file-opening", &args_name(file_name(&path))));
        let _ = self.to_worker.send(Job::Open(path));
    }

    /// A file dropped on the window: a document opens, as from another
    /// start, an image is inserted and a tool preset taken, as when chosen.
    pub fn drop_path(&mut self, path: PathBuf, canvas: &mut Canvas) {
        if self.holding_tab() {
            self.held.push_back(Held::Dropped(path));
            return;
        }
        let extension = path
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let is = |kind: FileType| kind.extensions.contains(&extension.as_str());
        if is(open_type()) {
            self.open_path(path, canvas);
        } else if is(image_type()) {
            self.insert_from(path, canvas);
        } else if is(tools_type()) {
            self.import_tools_from(path, canvas.generation());
        } else {
            self.fail(tr_with("drop-unsupported", &args_name(file_name(&path))));
        }
    }

    fn insert_from(&mut self, path: PathBuf, canvas: &Canvas) {
        let fit = canvas.session().document().canvas;
        let _ = self.to_worker.send(Job::Insert {
            path,
            fit,
            generation: canvas.generation(),
        });
    }

    fn import_tools_from(&mut self, path: PathBuf, generation: u64) {
        let _ = self.to_worker.send(Job::ReadTools(path, generation));
    }

    pub fn save(&mut self, canvas: &mut Canvas) {
        match canvas.file().path.clone() {
            Some(path) => self.start_save(path, canvas),
            None => self.save_as(canvas),
        }
    }

    pub fn save_as(&mut self, canvas: &Canvas) {
        self.pick_save(
            canvas.file(),
            Purpose::SaveAs(canvas.generation()),
            vec![document_type()],
        );
    }

    /// Where new documents are first saved and exported, from the settings.
    pub fn set_default_save_folder(&mut self, folder: Option<PathBuf>) {
        self.default_save_folder = folder;
    }

    pub fn set_recent_files(&mut self, recent: Vec<PathBuf>) {
        self.recent_files = recent;
        self.recent_changed = false;
    }

    pub fn recent_files(&self) -> &[PathBuf] {
        &self.recent_files
    }

    pub fn take_recent_files_changed(&mut self) -> Option<Vec<PathBuf>> {
        self.recent_changed.then(|| {
            self.recent_changed = false;
            self.recent_files.clone()
        })
    }

    fn record_recent(&mut self, path: &Path) {
        if !path.is_absolute() {
            return;
        }
        self.recent_files.retain(|existing| existing != path);
        self.recent_files.insert(0, path.to_path_buf());
        self.recent_files.truncate(10);
        self.recent_changed = true;
    }

    /// Asks for a new default save folder, starting in the current one.
    pub fn choose_save_folder(&mut self) {
        self.pick(
            Purpose::SaveFolder,
            Dialog::Folder {
                title: tr("settings-choose-folder").to_owned(),
                start: None,
            },
        );
    }

    /// The default save folder the user chose since last asked.
    pub fn take_chosen_save_folder(&mut self) -> Option<PathBuf> {
        self.chosen_save_folder.take()
    }

    pub fn set_export_edge(&mut self, edge: Option<u32>) {
        self.export_edge = edge;
    }

    pub fn take_chosen_export_edge(&mut self) -> Option<u32> {
        self.chosen_export_edge.take()
    }

    pub fn set_pixel_export_times(&mut self, times: Option<u32>) {
        self.pixel_export_times = times;
    }

    pub fn take_chosen_pixel_export_times(&mut self) -> Option<u32> {
        self.chosen_pixel_export_times.take()
    }

    /// Saves as `file_type` under the document's name, in its folder, or in
    /// the default save folder for a document never saved, as 2.2.13 does.
    fn pick_save(&mut self, file: &DocumentFile, purpose: Purpose, file_types: Vec<FileType>) {
        let name = format!("{}.{}", file.display_name(), file_types[0].extensions[0]);
        let folder = file
            .path
            .as_deref()
            .or(file.unsaved_from.as_deref())
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_path_buf);
        self.pick(
            purpose,
            Dialog::Save {
                file_types,
                name,
                folder,
            },
        );
    }

    /// Shows a dialog on a thread of its own.
    pub fn pick(&mut self, purpose: Purpose, mut dialog: Dialog) {
        if self.busy_dialog {
            return;
        }
        self.busy_dialog = true;
        let owner = self.owner;
        let events = self.events.clone();
        let default_save_folder = self.default_save_folder.clone();
        let started = std::thread::Builder::new()
            .name("file dialog".to_owned())
            .spawn(move || {
                // Looking at the disk is left to this thread.
                match &mut dialog {
                    Dialog::Save { folder, .. } if folder.is_none() => {
                        *folder = crate::settings::save_folder(default_save_folder.as_deref());
                    }
                    Dialog::Folder { start, .. } => {
                        *start = crate::settings::save_folder(default_save_folder.as_deref());
                    }
                    _ => {}
                }
                match ugu_platform::dialog::pick(owner, &dialog) {
                    Ok(path) => events(FileEvent::Picked(purpose, path)),
                    Err(error) => {
                        tracing::error!(%error, "the file dialog failed");
                        events(FileEvent::DialogFailed);
                    }
                }
            });
        if let Err(error) = started {
            tracing::error!(%error, "cannot start the dialog thread");
            self.busy_dialog = false;
            self.forget_after_save();
            self.animation_job = None;
            self.image_times = None;
            self.fail(tr("dialog-failed").to_owned());
        }
    }

    pub fn pick_subview(&mut self) {
        if !self.asking() {
            self.pick(
                Purpose::SubView,
                Dialog::Open(file_type("type-image", &["png", "jpg", "jpeg", "webp"])),
            );
        }
    }

    pub fn import_font(&mut self, canvas: &Canvas) {
        self.pick(
            Purpose::ImportFont(canvas.generation()),
            Dialog::Open(file_type("type-font", &["ttf", "otf"])),
        );
    }

    pub fn insert_image(&mut self, canvas: &Canvas) {
        self.pick(
            Purpose::InsertImage(canvas.generation()),
            Dialog::Open(image_type()),
        );
    }

    /// Asks which tool preset to take the tools and wobble from.
    pub fn import_tools(&mut self, canvas: &Canvas) {
        self.pick(
            Purpose::ImportTools(canvas.generation()),
            Dialog::Open(tools_type()),
        );
    }

    /// Asks where to write the tools and wobble as a preset.
    pub fn export_tools(&mut self, canvas: &Canvas) {
        self.pick_save(
            canvas.file(),
            Purpose::ExportTools(canvas.generation()),
            vec![tools_type()],
        );
    }

    /// Asks where to export the frame shown, one export at a time; for pixel
    /// art first how many times to enlarge it.
    pub fn export_image(&mut self, canvas: &Canvas) {
        if self.exporting.is_some() || self.busy_dialog {
            return;
        }
        let document = canvas.session().document();
        if document.pixel {
            let sizes = export::sizes(document.canvas);
            self.image_dialog = Some(ImageDialog {
                generation: canvas.generation(),
                size: export::pixel_choice(document.canvas, &sizes, self.pixel_export_times),
            });
        } else {
            self.pick_save(
                canvas.file(),
                Purpose::ExportImage(canvas.generation()),
                still_types(),
            );
        }
    }

    /// Asks where to export the document as a multi-layer PSD file.
    pub fn export_psd(&mut self, canvas: &Canvas) {
        if self.exporting.is_some() || self.busy_dialog {
            return;
        }
        let frame = canvas.session().frame();
        let summary = export::PsdSummary::for_frame(canvas.session().document(), frame);
        if summary.references
            || summary.animation
            || summary.masks
            || summary.filters
            || summary.additive
        {
            self.psd_dialog = Some((canvas.generation(), frame, summary));
        } else {
            self.pick_save(
                canvas.file(),
                Purpose::ExportPsd(canvas.generation(), frame),
                vec![psd_type()],
            );
        }
    }

    /// Describe only the features that affect this snapshot before asking for a path.
    pub fn ask_psd(&mut self, ctx: &egui::Context, canvas: &Canvas) {
        let Some((generation, frame, summary)) = self.psd_dialog.as_ref() else {
            return;
        };
        let (generation, frame) = (*generation, *frame);
        if generation != canvas.generation() {
            self.psd_dialog = None;
            return;
        }
        let mut choice = None;
        let modal = widgets::dialog(
            ctx,
            "PSD snapshot",
            500.,
            tr("psd-title"),
            Some(tr("psd-still")),
            |ui| {
                for (show, id) in [
                    (summary.references, "psd-references"),
                    (summary.animation, "psd-animation"),
                    (summary.masks, "psd-masks"),
                    (summary.rendered, "psd-filters"),
                    (summary.filters && !summary.rendered, "psd-hidden-filters"),
                    (summary.additive, "psd-additive"),
                ] {
                    if show {
                        ui.label(tr(id));
                        ui.add_space(theme::space::XS);
                    }
                }
                widgets::dialog_buttons(ui, |ui| {
                    if widgets::button(ui, tr("export-cancel"), widgets::Emphasis::Secondary, true)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                    if widgets::button(ui, tr("export-confirm"), widgets::Emphasis::Primary, true)
                        .clicked()
                    {
                        choice = Some(true);
                    }
                });
            },
        );
        if modal.should_close() || choice.is_some() {
            self.psd_dialog = None;
            if choice == Some(true) {
                self.pick_save(
                    canvas.file(),
                    Purpose::ExportPsd(generation, frame),
                    vec![psd_type()],
                );
            }
        }
    }

    /// Asks how to export the animation as `format`, then where; one export
    /// at a time.
    pub fn export_animation(&mut self, canvas: &Canvas, format: Animation) {
        if self.exporting.is_some() || self.busy_dialog {
            return;
        }
        let document = canvas.session().document();
        let budget = crate::budget::Budget::now(0).render as u64;
        // The size last chosen, or the next smaller one that fits.
        let sizes = export::sizes(document.canvas);
        let preferred = if document.pixel {
            export::pixel_choice(document.canvas, &sizes, self.pixel_export_times)
        } else {
            export::nearest(
                document.canvas,
                &sizes,
                self.export_edge.unwrap_or(export::FIRST_EDGE),
            )
        };
        let size = (preferred..sizes.len())
            .find(|&index| {
                export::threads_within(
                    format,
                    document.canvas,
                    sizes[index],
                    document.frames,
                    budget,
                )
                .is_some()
            })
            .unwrap_or(sizes.len() - 1);
        self.animation_dialog = Some(AnimationDialog {
            generation: canvas.generation(),
            format,
            size,
            keep_transparency: true,
            budget,
        });
    }

    /// Starts a new document of the chosen mode for a finished `picture`:
    /// pixel art of bigger pixels on a smaller canvas, exported enlarged by
    /// as much.
    fn start_new_picture(&mut self, canvas: &mut Canvas, picture: [u32; 2]) {
        if !self.new_pixel {
            self.start_new(canvas, picture, false);
            return;
        }
        let pixel = Some(self.new_pixel_size)
            .filter(|pixel| export::pixel_sizes(picture).contains(pixel))
            .unwrap_or(1);
        if self.start_new(canvas, export::pixel_canvas(picture, pixel), true) {
            self.made_pixel_sizes.insert(canvas.generation(), pixel);
            self.pixel_export_times = Some(pixel);
            self.chosen_pixel_export_times = Some(pixel);
        }
    }

    /// Starts a new document of `size`, in pixel mode or not; whether its
    /// tab opened.
    fn start_new(&mut self, canvas: &mut Canvas, size: [u32; 2], pixel: bool) -> bool {
        // Always beside the others, the empty one at start included: a new
        // document is asked for to have one more. Clean until edited.
        let document = Document {
            pixel,
            ..new_document(size)
        };
        match canvas.open_tab(document, true) {
            Ok(true) => {}
            // Said by the canvas.
            Ok(false) => return false,
            Err(error) => {
                tracing::error!(%error, "cannot start a tab's canvas cache thread");
                self.fail(tr("tab-failed").to_owned());
                return false;
            }
        }
        *canvas.file_mut() = DocumentFile::new();
        self.clear_message();
        true
    }

    /// The new document's size, while it is asked for: any size from a pixel
    /// (2.2.13: from 64), with pixel art's usual squares a press away. Pixel
    /// art with pixels bigger than one is asked for as its finished picture
    /// and drawn on a canvas that many times smaller.
    pub fn ask_new_document(&mut self, ctx: &egui::Context, canvas: &mut Canvas) {
        let Some(size) = self.new_document.as_mut() else {
            return;
        };
        let edges = i64::from(*limits::CANVAS_EDGE.start())..=i64::from(*limits::CANVAS_EDGE.end());
        let mut chosen = None;
        let mut cancel = false;
        let modal = widgets::dialog(ctx, "new document", 380.0, tr("new-title"), None, |ui| {
            // Enter confirms from the size fields or with no control focused,
            // never while a preset button, switch, segment, or Cancel has focus.
            let mut field_focused = false;
            widgets::card(ui, |ui| {
                for (index, (axis, name)) in [(0, "size-width"), (1, "size-height")]
                    .into_iter()
                    .enumerate()
                {
                    widgets::setting_row(ui, index == 0, tr(name), None, |ui| {
                        let field =
                            widgets::whole(ui, &mut size[axis], edges.clone(), false, tr(name));
                        field_focused |= field.has_focus();
                    });
                }
                ui.add_space(theme::space::XS);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for edge in [16, 32, 64, 128] {
                        let text = format!("{edge} × {edge}");
                        let button = widgets::button(ui, &text, widgets::Emphasis::Secondary, true);
                        if button.clicked() {
                            *size = [edge, edge];
                        }
                    }
                });
                widgets::space_after(ui, theme::space::L);
            });
            ui.add_space(theme::space::L);
            widgets::card(ui, |ui| {
                widgets::switch_row(
                    ui,
                    true,
                    tr("pixel-mode"),
                    Some(tr("pixel-mode-tip")),
                    &mut self.new_pixel,
                    true,
                );
                if self.new_pixel {
                    let picture = size.map(|edge| edge.clamp(*edges.start(), *edges.end()) as u32);
                    let offered = export::pixel_sizes(picture);
                    if !offered.contains(&self.new_pixel_size) {
                        self.new_pixel_size = 1;
                    }
                    let labels: Vec<(u32, String)> = offered
                        .iter()
                        .map(|&pixel| (pixel, format!("{pixel}×")))
                        .collect();
                    let options: Vec<(u32, &str)> = labels
                        .iter()
                        .map(|(pixel, text)| (*pixel, text.as_str()))
                        .collect();
                    let pixel = self.new_pixel_size;
                    let description = if pixel == 1 {
                        tr("new-pixel-size-one").to_owned()
                    } else {
                        let [width, height] = export::pixel_canvas(picture, pixel);
                        tr_with(
                            "new-pixel-size-canvas",
                            &crate::i18n::args([
                                ("width", width.to_string()),
                                ("height", height.to_string()),
                                ("pixel", pixel.to_string()),
                            ]),
                        )
                    };
                    widgets::setting_row(ui, false, tr("new-pixel-size"), None, |ui| {
                        widgets::segmented(ui, &mut self.new_pixel_size, &options, 4);
                    });
                    // What the size makes, across the card: too long for
                    // the column beside the choices.
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(description)
                                .size(theme::SMALL)
                                .color(theme::muted()),
                        )
                        .wrap(),
                    );
                    widgets::space_after(ui, theme::space::L);
                }
            });
            widgets::dialog_buttons(ui, |ui| {
                let back =
                    widgets::button(ui, tr("dialog-cancel"), widgets::Emphasis::Secondary, true);
                let ok = widgets::button(ui, tr("dialog-ok"), widgets::Emphasis::Primary, true);
                if back.clicked() {
                    cancel = true;
                }
                let none_focused = ui.memory(|memory| memory.focused().is_none());
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter))
                    && (field_focused || none_focused);
                if ok.clicked() || enter {
                    chosen = Some(size.map(|edge| edge.clamp(*edges.start(), *edges.end()) as u32));
                }
            });
        });
        if let Some(picture) = chosen {
            self.new_document = None;
            self.start_new_picture(canvas, picture);
        } else if cancel || modal.should_close() {
            self.new_document = None;
        }
    }

    /// The animation export options, while they are asked for.
    pub fn ask_animation(&mut self, ctx: &egui::Context, canvas: &Canvas) {
        let Some(dialog) = self.animation_dialog.as_mut() else {
            return;
        };
        if dialog.generation != canvas.generation() {
            self.animation_dialog = None;
            return;
        }
        let document = canvas.session().document();
        let transparent = document.background.0[3] < 255;
        let sizes = export::sizes(document.canvas);
        dialog.size = dialog.size.min(sizes.len().saturating_sub(1));
        let threads = export::threads_within(
            dialog.format,
            document.canvas,
            sizes[dialog.size],
            document.frames,
            dialog.budget,
        );
        let fits = threads.is_some();
        let bytes = export::animation_bytes(
            dialog.format,
            document.canvas,
            sizes[dialog.size],
            document.frames,
            threads.unwrap_or(1),
        );
        let mebibytes = format!("{:.0}", bytes as f64 / (1024.0 * 1024.0));
        let mut choice = None;
        let title = tr(match dialog.format {
            Animation::Gif => "export-gif-title",
            Animation::WebP => "export-webp-title",
        });
        let modal = widgets::dialog(ctx, "animation export", 420.0, title, None, |ui| {
            widgets::card(ui, |ui| {
                size_row(ui, "gif size", document.canvas, &sizes, &mut dialog.size);
                let opaque = (!transparent).then(|| tr("export-opaque-background"));
                let mut keep = transparent && dialog.keep_transparency;
                widgets::switch_row(
                    ui,
                    false,
                    tr("export-keep-transparency"),
                    opaque,
                    &mut keep,
                    transparent,
                );
                if transparent {
                    dialog.keep_transparency = keep;
                }
            });
            ui.add_space(theme::space::L);
            let estimate = if fits {
                egui::RichText::new(tr_with(
                    "export-estimate",
                    &crate::i18n::args([
                        ("frames", document.frames.to_string()),
                        ("mebibytes", mebibytes.clone()),
                    ]),
                ))
                .color(theme::muted())
            } else {
                egui::RichText::new(tr_with(
                    "export-over-budget",
                    &crate::i18n::args([("mebibytes", mebibytes.clone())]),
                ))
                .color(theme::accent_ink())
            };
            if document.pixel {
                pixel_blocks_note(ui);
            }
            ui.add(egui::Label::new(estimate.size(theme::SMALL)).wrap());
            let seconds = f64::from(document.frames) / f64::from(document.frames_per_second);
            let length = tr_with(
                "export-length",
                &crate::i18n::args([
                    ("seconds", format!("{seconds:.1}")),
                    ("fps", format!("{}", document.frames_per_second)),
                ]),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(length)
                        .size(theme::SMALL)
                        .color(theme::muted()),
                )
                .wrap(),
            );
            // GIF has one transparent colour: what is less than half opaque
            // is left out, and the rest is opaque.
            if dialog.format == Animation::Gif && transparent && dialog.keep_transparency {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(tr("export-gif-edges"))
                            .size(theme::SMALL)
                            .color(theme::muted()),
                    )
                    .wrap(),
                );
            }
            widgets::dialog_buttons(ui, |ui| {
                if widgets::button(ui, tr("export-cancel"), widgets::Emphasis::Secondary, true)
                    .clicked()
                {
                    choice = Some(false);
                }
                if widgets::button(ui, tr("export-confirm"), widgets::Emphasis::Primary, fits)
                    .clicked()
                {
                    choice = Some(true);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                let format = dialog.format;
                let [width, height] = sizes[dialog.size];
                if !document.pixel {
                    self.chosen_export_edge = Some(width.max(height));
                } else if let Some(times) = export::times(document.canvas, sizes[dialog.size]) {
                    self.chosen_pixel_export_times = Some(times);
                }
                self.animation_job = Some(ExportJob::Animation {
                    format,
                    size: sizes[dialog.size],
                    keep_transparency: transparent && dialog.keep_transparency,
                    threads: threads.unwrap_or(1),
                });
                self.animation_dialog = None;
                let types = match format {
                    Animation::Gif => vec![file_type("type-gif", &["gif"])],
                    Animation::WebP => vec![file_type("type-webp", &["webp"])],
                };
                self.pick_save(
                    canvas.file(),
                    Purpose::ExportAnimation(canvas.generation()),
                    types,
                );
            }
            Some(false) => self.animation_dialog = None,
            None => {}
        }
    }

    /// The size of a pixel art image export, while it is asked for.
    pub fn ask_image(&mut self, ctx: &egui::Context, canvas: &Canvas) {
        let Some(dialog) = self.image_dialog.as_mut() else {
            return;
        };
        if dialog.generation != canvas.generation() {
            self.image_dialog = None;
            return;
        }
        let document = canvas.session().document();
        let all = export::sizes(document.canvas);
        // An image is not shrunk: a smaller one is a smaller canvas.
        let sizes = &all[..=export::original(document.canvas, &all)];
        dialog.size = dialog.size.min(sizes.len().saturating_sub(1));
        let mut choice = None;
        let modal = widgets::dialog(
            ctx,
            "image export",
            420.0,
            tr("export-image-title"),
            None,
            |ui| {
                widgets::card(ui, |ui| {
                    size_row(ui, "image size", document.canvas, sizes, &mut dialog.size);
                });
                ui.add_space(theme::space::L);
                pixel_blocks_note(ui);
                widgets::dialog_buttons(ui, |ui| {
                    if widgets::button(ui, tr("export-cancel"), widgets::Emphasis::Secondary, true)
                        .clicked()
                    {
                        choice = Some(false);
                    }
                    if widgets::button(ui, tr("export-confirm"), widgets::Emphasis::Primary, true)
                        .clicked()
                    {
                        choice = Some(true);
                    }
                });
            },
        );
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        match choice {
            Some(true) => {
                let times = export::times(document.canvas, sizes[dialog.size]).unwrap_or(1);
                self.chosen_pixel_export_times = Some(times);
                self.image_times = Some(times);
                self.image_dialog = None;
                self.pick_save(
                    canvas.file(),
                    Purpose::ExportImage(canvas.generation()),
                    still_types(),
                );
            }
            Some(false) => self.image_dialog = None,
            None => {}
        }
    }

    /// Exports with a pending transform or placed text applied.
    fn start_export(&mut self, path: PathBuf, canvas: &mut Canvas, job: ExportJob) {
        if self.exporting.is_some() {
            return;
        }
        // What is shown could not be what is exported.
        if !canvas.apply_pending() {
            return;
        }
        self.cancelled.retain(|export| !export.is_finished());
        self.exports += 1;
        let number = self.exports;
        let events = self.events.clone();
        let done_path = path.clone();
        let document = canvas.snapshot_now();
        let opaque = document.background.0[3] == 255;
        match Exporting::start(
            number,
            document,
            job,
            path,
            canvas.renders(),
            move |outcome| {
                events(FileEvent::Exported {
                    number,
                    path: done_path,
                    opaque,
                    outcome,
                });
            },
        ) {
            Ok(exporting) => self.exporting = Some(exporting),
            Err(error) => {
                tracing::error!(%error, "cannot start the export thread");
                self.fail(format!(
                    "{}: {}",
                    tr("export-failed"),
                    tr("file-job-failed")
                ));
            }
        }
    }

    /// What the status bar shows while an export runs.
    pub fn export_status(&self) -> Option<String> {
        let export = self.exporting.as_ref()?;
        Some(if export.steps > 1 {
            format!(
                "{} {} / {}",
                tr("export-animation-running"),
                export.done(),
                export.steps
            )
        } else {
            tr("export-running").to_owned()
        })
    }

    /// Stops the export under way; says so at once.
    pub fn cancel_export(&mut self) {
        if let Some(export) = self.exporting.take() {
            export.cancel();
            self.last_cancelled = Some(export.number);
            self.cancelled.push(export);
            self.say(tr("export-canceled").to_owned());
            // It waited to keep the export, which is gone.
            if let Some((_, true)) = self.closing {
                self.closing = None;
            }
        }
    }

    /// Saves with a pending transform or placed text applied, so what is
    /// saved is what is shown and the saved state is the one after it.
    fn start_save(&mut self, path: PathBuf, canvas: &mut Canvas) {
        // Saving without it would leave out what is shown.
        if !canvas.apply_pending() {
            self.forget_after_save();
            return;
        }
        self.saves_started += 1;
        let number = self.saves_started;
        if let Some((waiting @ None, _)) = self.after_save.as_mut() {
            *waiting = Some(number);
        }
        self.saving
            .push((number, canvas.generation(), path.clone()));
        self.say_if_slow(tr_with("file-saving", &args_name(file_name(&path))));
        let _ = self.to_worker.send(Job::Save {
            number,
            generation: canvas.generation(),
            document: canvas.snapshot_now(),
            id: canvas.file().id,
            layer: canvas.session().current_layer(),
            path,
            state: canvas.session().state(),
        });
    }

    /// Takes an event from a dialog or the file thread.
    pub fn handle(&mut self, event: FileEvent, canvas: &mut Canvas) {
        match event {
            FileEvent::DialogFailed => {
                self.busy_dialog = false;
                self.forget_after_save();
                self.animation_job = None;
                self.image_times = None;
                self.fail(tr("dialog-failed").to_owned());
            }
            FileEvent::Picked(purpose, path) => {
                self.busy_dialog = false;
                let Some(path) = path else {
                    self.forget_after_save();
                    self.animation_job = None;
                    self.image_times = None;
                    return;
                };
                match purpose {
                    Purpose::Open => self.open_path(path, canvas),
                    Purpose::SubView => self.subview_path = Some(path),
                    Purpose::SaveAs(generation)
                    | Purpose::ExportImage(generation)
                    | Purpose::ExportPsd(generation, _)
                    | Purpose::ExportAnimation(generation)
                    | Purpose::InsertImage(generation)
                    | Purpose::ExportTools(generation)
                    | Purpose::ImportTools(generation)
                    | Purpose::ImportFont(generation)
                        if generation != canvas.generation() =>
                    {
                        // The active tab changed while the native dialog was
                        // open; drop the stale answer rather than acting on a
                        // different document.
                        self.forget_after_save();
                        self.animation_job = None;
                        self.image_times = None;
                    }
                    Purpose::SaveAs(_) => {
                        let elsewhere = canvas
                            .tab_with_path(&path)
                            .is_some_and(|index| index != canvas.tab_position())
                            || self.saving.iter().any(|(_, generation, target)| {
                                *generation != canvas.generation()
                                    && crate::canvas::same_file(target, &path)
                            });
                        if elsewhere {
                            self.forget_after_save();
                            self.fail(tr_with("save-open-elsewhere", &args_name(file_name(&path))));
                        } else {
                            self.start_save(path, canvas);
                        }
                    }
                    Purpose::ExportImage(_) => {
                        let times = self.image_times.take().unwrap_or(1);
                        let frame = canvas.session().frame();
                        self.start_export(path, canvas, ExportJob::Still { frame, times });
                    }
                    Purpose::ExportPsd(_, frame) => {
                        self.start_export(path, canvas, ExportJob::Psd { frame });
                    }
                    Purpose::ExportAnimation(_) => {
                        if let Some(job) = self.animation_job.take() {
                            self.start_export(path, canvas, job);
                        }
                    }
                    Purpose::InsertImage(_) => self.insert_from(path, canvas),
                    Purpose::ImportTools(generation) => self.import_tools_from(path, generation),
                    Purpose::ImportFont(generation) => {
                        if self
                            .to_worker
                            .send(Job::ReadFont(path, generation))
                            .is_err()
                        {
                            self.fail(tr("font-open-failed").to_owned());
                        }
                    }
                    Purpose::ExportTools(_) => {
                        let wobble = canvas.session().document().wobble;
                        let bytes = preset::write(canvas.tools(), wobble);
                        let _ = self.to_worker.send(Job::WriteTools { path, bytes });
                    }
                    Purpose::SaveFolder => self.chosen_save_folder = Some(path),
                }
            }
            FileEvent::FontRead(path, generation, read) => {
                if generation != canvas.generation() {
                    return;
                }
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                match read {
                    Ok(bytes) => match canvas.add_font_file(&stem, bytes) {
                        Some(name) => self.say(tr_with("font-opened", &args_name(name))),
                        None => self.fail(tr("font-invalid").to_owned()),
                    },
                    Err(error) => self.fail(format!("{}: {error}", tr("font-open-failed"))),
                }
            }
            FileEvent::ToolsRead(path, generation, read) => {
                if generation != canvas.generation() {
                    return;
                }
                let wobble = canvas.session().document().wobble;
                let taken =
                    read.and_then(|bytes| preset::read(&bytes, canvas.tools().clone(), wobble));
                let failed = |reason: &str| format!("{}: {reason}", tr("preset-import-failed"));
                match taken {
                    Ok((tools, wobble)) => {
                        let applied = canvas.set_tools(tools).and_then(|()| {
                            canvas.edit(|session| {
                                let document = session.document();
                                let (frames, speed) = (document.frames, document.frames_per_second);
                                session.set_animation(frames, speed, wobble)
                            })
                        });
                        match applied {
                            Ok(_) => {
                                self.say(tr_with("preset-imported", &args_name(file_name(&path))));
                            }
                            Err(error) => self.fail(failed(crate::canvas::edit_reason(&error))),
                        }
                    }
                    Err(PresetError::Unreadable(error)) => self.fail(failed(&error)),
                    Err(PresetError::TooLarge) => self.fail(failed(tr("preset-too-large"))),
                    Err(PresetError::NotPreset) => self.fail(failed(tr("preset-not-preset"))),
                }
            }
            FileEvent::ToolsWritten(path, result) => match result {
                Ok(()) => self.say(tr_with("preset-exported", &args_name(file_name(&path)))),
                Err(error) => self.fail(format!("{}: {error}", tr("preset-export-failed"))),
            },
            FileEvent::Opened(path, result) => {
                self.opening -= 1;
                if self.holding_tab() {
                    self.held.push_back(Held::Opened(path, result));
                    return;
                }
                match result {
                    Ok(opened) => {
                        self.record_recent(&path);
                        self.show_opened(path, opened, canvas);
                    }
                    Err(error) => self.fail(format!("{}: {error}", path.display())),
                }
            }
            // An image read for a document no longer shown.
            FileEvent::Inserted(_, generation, _) if generation != canvas.generation() => {}
            FileEvent::Inserted(path, _, result) => match result {
                Ok((id, asset)) => {
                    canvas.place_image(id, asset);
                    self.say(tr_with("image-inserted", &args_name(file_name(&path))));
                }
                Err(error) => {
                    self.fail(format!("{}: {error}", tr("insert-image-failed")));
                }
            },
            FileEvent::Exported {
                number,
                path,
                opaque,
                outcome,
            } => {
                // A cancelled one was answered when it was cancelled, unless
                // its file was put in place before the cancel was seen.
                if self
                    .exporting
                    .as_ref()
                    .is_none_or(|export| export.number != number)
                {
                    if self.last_cancelled == Some(number) && matches!(outcome, Outcome::Done) {
                        self.say(exported(&path, opaque));
                    }
                    return;
                }
                self.exporting = None;
                match outcome {
                    Outcome::Done => {
                        self.say(exported(&path, opaque));
                        if let Some(action) = self.export_question.take() {
                            self.closing = Some((action, false));
                        }
                    }
                    Outcome::Cancelled => {
                        self.say(tr("export-canceled").to_owned());
                        if let Some(action) = self.export_question.take() {
                            self.forget(action);
                        }
                    }
                    Outcome::Failed(error) => {
                        self.fail(format!("{}: {error}", tr("export-failed")));
                        // Left open to say so and to export again, also
                        // while asked whether to close once it is done.
                        if let Some((_, true)) = self.closing {
                            self.closing = None;
                        }
                        if let Some(action) = self.export_question.take() {
                            self.forget(action);
                        }
                    }
                }
            }
            FileEvent::Saved {
                number,
                document,
                path,
                state,
                result,
            } => {
                self.saving.retain(|(saving, ..)| *saving != number);
                let after = match self.after_save {
                    Some((Some(waiting), action)) if waiting == number => {
                        self.after_save = None;
                        Some(action)
                    }
                    _ => None,
                };
                let shown = document == canvas.generation();
                match result {
                    Ok(()) => {
                        self.record_recent(&path);
                        self.say(tr_with("file-saved", &args_name(file_name(&path))));
                        // A tab not shown keeps them too; a tab closed is gone.
                        if shown {
                            canvas.mark_saved(state);
                            canvas.file_mut().path = Some(path);
                        } else {
                            canvas.mark_saved_hidden(document, state, path);
                        }
                        match after {
                            // What was edited while it saved is not saved.
                            Some(action) if shown && canvas.session().is_dirty() => {
                                self.confirm = Some(action);
                            }
                            Some(action) if shown => self.proceed(action, canvas),
                            Some(action) => self.forget(action),
                            None => {}
                        }
                    }
                    Err(error) => {
                        if let Some(action) = after {
                            self.forget(action);
                        }
                        self.fail(tr_with(
                            "file-not-saved",
                            &crate::i18n::args([("error", error)]),
                        ));
                    }
                }
            }
            FileEvent::RecoveryBegun(result) => match result {
                Ok(found) => {
                    self.confirming_discard = false;
                    self.found = found.into();
                }
                Err(error) => {
                    tracing::error!(%error, "cannot start automatic recovery");
                    self.recovery = None;
                    self.fail(tr("recovery-not-saving").to_owned());
                }
            },
            FileEvent::RecoveryWritten(generation, sequence, result) => {
                let Some(recovering) = self.recovery.as_mut() else {
                    return;
                };
                // A tab closed meanwhile has had its folder removed.
                let Some(tab) = recovering.tabs.get_mut(&generation) else {
                    return;
                };
                let latest = tab.writing && sequence == tab.sequence;
                if latest {
                    tab.writing = false;
                }
                match result {
                    Ok(()) => {
                        if latest {
                            recovering.failing = false;
                            tab.failed = None;
                        }
                        if tab
                            .handoff
                            .as_ref()
                            .is_some_and(|(written, _)| *written <= sequence)
                            && let Some((_, found)) = tab.handoff.take()
                        {
                            let _ = self.to_worker.send(Job::DiscardRecovery(Box::new(found)));
                        }
                    }
                    Err(error) => {
                        tracing::error!(%error, "cannot write the work for recovery");
                        if latest {
                            if let Some(mark) = tab.written.take() {
                                tab.failed = Some((mark, Instant::now()));
                            }
                            if !std::mem::replace(&mut recovering.failing, true) {
                                self.fail(tr("recovery-not-saving").to_owned());
                            }
                        }
                    }
                }
            }
            // Installed from `ask_update` once nothing is under way.
            FileEvent::Update(event) => self.updates.handle(event),
            FileEvent::Recovered(result) => {
                self.reading_found = false;
                match result {
                    Ok(recovered) => {
                        let Recovered {
                            found,
                            document,
                            id,
                            meta,
                        } = *recovered;
                        // Not opened, the work stays to be asked about again.
                        if !self.show_document(canvas, document, false) {
                            self.found.push_front(found);
                            return;
                        }
                        if let Some(layer) = meta.layer {
                            canvas
                                .edit(|session| session.select_layer(layer))
                                .expect("nothing is pending in a new document");
                        }
                        *canvas.file_mut() = DocumentFile {
                            path: None,
                            id,
                            unsaved_name: Some(recovered_name(meta.name)),
                            unsaved_from: meta.path,
                        };
                        self.say(tr("recovery-done").to_owned());
                        // In this window's folder before the other one goes,
                        // which stays until it is.
                        let generation = canvas.generation();
                        self.write_recovery(canvas, generation);
                        if let Some(recovering) = self.recovery.as_mut() {
                            let tab = recovering.tabs.entry(generation).or_default();
                            let earlier = tab.handoff.replace((tab.sequence, found));
                            // Replaced after asking about unsaved changes.
                            if let Some((_, earlier)) = earlier {
                                let _ =
                                    self.to_worker.send(Job::DiscardRecovery(Box::new(earlier)));
                            }
                        }
                    }
                    Err(error) => self.fail(format!("{}: {error}", tr("recovery-failed"))),
                }
            }
        }
    }

    /// Whether what is asked or under way is about the tab shown, which
    /// must then stay shown.
    fn holding_tab(&self) -> bool {
        self.asking() || self.after_save.is_some()
    }

    /// Shows the documents held while the tab shown had to stay.
    pub fn release_held(&mut self, canvas: &mut Canvas) {
        while !self.holding_tab()
            && let Some(held) = self.held.pop_front()
        {
            match held {
                Held::Path(path) => self.open_path(path, canvas),
                Held::Dropped(path) => self.drop_path(path, canvas),
                Held::Opened(path, result) => {
                    self.opening += 1;
                    self.handle(FileEvent::Opened(path, result), canvas);
                }
            }
        }
    }

    /// Whether a question or a file dialog is open, or one is about to be.
    pub fn asking(&self) -> bool {
        self.confirm.is_some()
            || self.export_question.is_some()
            || self.reading_found
            || self.busy_dialog
            || !self.found.is_empty()
            || self.new_document.is_some()
            || self.animation_dialog.is_some()
            || self.image_dialog.is_some()
            || self.psd_dialog.is_some()
    }

    /// The question about work left by a window no longer running, while
    /// there is some and nothing else is asked.
    pub fn ask_recovery(&mut self, ctx: &egui::Context, canvas: &mut Canvas) {
        if self.confirm.is_some()
            || self.export_question.is_some()
            || self.reading_found
            || self.busy()
            || self.new_document.is_some()
            || self.animation_dialog.is_some()
            || self.image_dialog.is_some()
            || self.psd_dialog.is_some()
        {
            return;
        }
        let Some(found) = self.found.front() else {
            return;
        };
        if self.confirming_discard {
            if let Some(discard) = widgets::confirm_removal(
                ctx,
                "discard recovery",
                &found.meta.name,
                tr("recovery-discard-confirm"),
                tr("recovery-discard"),
            ) {
                self.confirming_discard = false;
                if discard && let Some(found) = self.found.pop_front() {
                    let _ = self.to_worker.send(Job::DiscardRecovery(Box::new(found)));
                }
            }
            return;
        }
        let meta = &found.meta;
        let time = ugu_platform::clock::local_text(meta.time).unwrap_or_default();
        let [width, height] = meta.canvas;
        let mut choice = None;
        let modal = widgets::dialog(
            ctx,
            "recovery",
            420.0,
            tr("recovery-title"),
            Some(tr("recovery-found")),
            |ui| {
                widgets::card(ui, |ui| {
                    ui.add_space(theme::space::L);
                    ui.label(
                        egui::RichText::new(&meta.name)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.label(
                        egui::RichText::new(format!("{time} · {width} × {height}"))
                            .color(theme::muted()),
                    );
                    if let Some(path) = &meta.path {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(path.display().to_string())
                                    .size(theme::SMALL)
                                    .color(theme::muted()),
                            )
                            .wrap(),
                        );
                    }
                    widgets::space_after(ui, theme::space::L);
                });
                widgets::dialog_buttons(ui, |ui| {
                    for (choice_here, key, emphasis) in [
                        (
                            Answer::Later,
                            "recovery-later",
                            widgets::Emphasis::Secondary,
                        ),
                        (
                            Answer::Discard,
                            "recovery-discard",
                            widgets::Emphasis::Secondary,
                        ),
                        (
                            Answer::Recover,
                            "recovery-recover",
                            widgets::Emphasis::Primary,
                        ),
                    ] {
                        let button = widgets::button(ui, tr(key), emphasis, true);
                        if matches!(choice_here, Answer::Recover) {
                            widgets::default_button(ui, &button);
                        }
                        if button.clicked() {
                            choice = Some(choice_here);
                        }
                    }
                });
            },
        );
        if modal.should_close() && choice.is_none() {
            choice = Some(Answer::Later);
        }
        match choice {
            // Unsaved changes are asked about first, as before opening.
            Some(Answer::Recover) => self.request(Action::Recover, canvas),
            Some(Answer::Discard) => self.confirming_discard = true,
            // Unlocked, so the next start asks again.
            Some(Answer::Later) => drop(self.found.pop_front()),
            None => {}
        }
    }

    /// Tells `text` in a dialog titled `title` once nothing is asked.
    pub fn tell(&mut self, title: String, text: String) {
        self.told = Some((title, text));
    }

    /// The dialog for what `tell` was given, once nothing else is asked;
    /// whether it is shown.
    pub fn show_told(&mut self, ctx: &egui::Context, asking: bool) -> bool {
        let Some((title, text)) = &self.told else {
            return false;
        };
        if asking || self.asking() {
            return false;
        }
        let mut close = false;
        let modal = widgets::dialog(ctx, "told", 420.0, title, Some(text), |ui| {
            widgets::dialog_buttons(ui, |ui| {
                if widgets::button(ui, tr("dialog-ok"), widgets::Emphasis::Primary, true).clicked()
                {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            self.told = None;
        }
        true
    }

    /// The question about closing while an export runs, while one is open.
    pub fn ask_export_close(&mut self, ctx: &egui::Context, canvas: &mut Canvas) {
        let Some(action) = self.export_question else {
            return;
        };
        let mut choice = None;
        let modal = widgets::dialog(
            ctx,
            "closing while exporting",
            420.0,
            tr("export-close-title"),
            Some(tr("export-close-text")),
            |ui| {
                widgets::dialog_buttons(ui, |ui| {
                    for (choice_here, key, emphasis) in [
                        (None, "dialog-cancel", widgets::Emphasis::Secondary),
                        (
                            Some(false),
                            "export-close-stop",
                            widgets::Emphasis::Secondary,
                        ),
                        (Some(true), "export-close-wait", widgets::Emphasis::Primary),
                    ] {
                        let button = widgets::button(ui, tr(key), emphasis, true);
                        if choice_here == Some(true) {
                            widgets::default_button(ui, &button);
                        }
                        if button.clicked() {
                            choice = Some(choice_here);
                        }
                    }
                });
            },
        );
        if modal.should_close() && choice.is_none() {
            choice = Some(None);
        }
        if let Some(choice) = choice {
            self.answer_export_close(action, choice, canvas);
        }
    }

    /// Waits for the export (`Some(true)`), stops it (`Some(false)`) or
    /// stays open (`None`).
    fn answer_export_close(&mut self, action: Action, choice: Option<bool>, canvas: &mut Canvas) {
        self.export_question = None;
        match choice {
            Some(true) => {
                self.closing = Some((action, true));
                self.say(tr("close-after-export").to_owned());
            }
            Some(false) => {
                self.cancel_export();
                self.request(action, canvas);
            }
            None => self.forget(action),
        }
    }

    /// The question about unsaved changes, while one is open.
    pub fn confirm(&mut self, ctx: &egui::Context, canvas: &mut Canvas) {
        let Some(action) = self.confirm else {
            return;
        };
        let mut choice = None;
        let mut cancel = false;
        let modal = widgets::dialog(
            ctx,
            "unsaved changes",
            400.0,
            tr("unsaved-title"),
            Some(tr("unsaved-text")),
            |ui| {
                widgets::dialog_buttons(ui, |ui| {
                    let back = widgets::button(
                        ui,
                        tr("unsaved-cancel"),
                        widgets::Emphasis::Secondary,
                        true,
                    );
                    let discard = widgets::button(
                        ui,
                        tr("unsaved-discard"),
                        widgets::Emphasis::Secondary,
                        true,
                    );
                    let save =
                        widgets::button(ui, tr("unsaved-save"), widgets::Emphasis::Primary, true);
                    widgets::default_button(ui, &save);
                    // As 2.2.13: S and N press the buttons, and Enter presses
                    // Save, the default, unless another button has the focus.
                    let (s, n, enter) = ui.input_mut(|input| {
                        let none = egui::Modifiers::NONE;
                        (
                            input.consume_key(none, egui::Key::S),
                            input.consume_key(none, egui::Key::N),
                            input.key_pressed(egui::Key::Enter),
                        )
                    });
                    let elsewhere = !(discard.has_focus() || back.has_focus() || save.has_focus());
                    if save.clicked() || s || (enter && elsewhere) {
                        choice = Some(true);
                    } else if discard.clicked() || n {
                        choice = Some(false);
                    } else if back.clicked() {
                        cancel = true;
                    }
                });
            },
        );
        // A button's key pressed with Esc in one frame is the answer.
        if choice.is_none() && (cancel || modal.should_close()) {
            self.confirm = None;
            self.forget(action);
        }
        match choice {
            Some(true) => {
                self.confirm = None;
                self.after_save = Some((None, action));
                self.save(canvas);
            }
            Some(false) => {
                self.confirm = None;
                self.proceed(action, canvas);
            }
            None => {}
        }
    }
}

/// The document `event` saved or opened, for the taskbar's recent
/// documents. Only documents open again as they are; a 2.x project is
/// imported into a new one. Tests save to temporary folders, which are no
/// one's recent documents.
fn recent_document(event: &FileEvent) -> Option<PathBuf> {
    match event {
        _ if cfg!(test) => None,
        FileEvent::Saved {
            path,
            result: Ok(_),
            ..
        }
        | FileEvent::Opened(path, Ok(Opened::Document(..))) => Some(path.clone()),
        _ => None,
    }
}

/// Runs `job`; one that panics is answered as failed, which the panic hook
/// has recorded, so what waits for it goes on and the thread takes the next.
fn run_answering(job: Job, run: impl FnOnce(Job) -> Option<FileEvent>) -> Option<FileEvent> {
    let failed = failure(&job);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(job)))
        .unwrap_or_else(|_| failed.map(|answer| answer(tr("file-job-failed").to_owned())))
}

/// How `job` is answered when it fails unexpectedly; `None` for jobs nothing
/// waits for.
fn failure(job: &Job) -> Option<Box<dyn FnOnce(String) -> FileEvent + Send>> {
    Some(match job {
        Job::Save {
            number,
            generation,
            path,
            state,
            ..
        } => {
            let (number, document, path, state) = (*number, *generation, path.clone(), *state);
            Box::new(move |error| FileEvent::Saved {
                number,
                document,
                path,
                state,
                result: Err(error),
            })
        }
        Job::Open(path) => {
            let path = path.clone();
            Box::new(move |error| FileEvent::Opened(path, Err(error)))
        }
        Job::Insert {
            path, generation, ..
        } => {
            let (path, generation) = (path.clone(), *generation);
            Box::new(move |error| FileEvent::Inserted(path, generation, Err(error)))
        }
        Job::ReadFont(path, generation) => {
            let (path, generation) = (path.clone(), *generation);
            Box::new(move |error| FileEvent::FontRead(path, generation, Err(error)))
        }
        Job::ReadTools(path, generation) => {
            let (path, generation) = (path.clone(), *generation);
            Box::new(move |error| {
                FileEvent::ToolsRead(path, generation, Err(PresetError::Unreadable(error)))
            })
        }
        Job::WriteTools { path, .. } => {
            let path = path.clone();
            Box::new(move |error| FileEvent::ToolsWritten(path, Err(error)))
        }
        Job::BeginRecovery { .. } => Box::new(|error| FileEvent::RecoveryBegun(Err(error))),
        Job::WriteRecovery { tab, meta, .. } => {
            let (tab, sequence) = (*tab, meta.sequence);
            Box::new(move |error| FileEvent::RecoveryWritten(tab, sequence, Err(error)))
        }
        Job::ReadRecovery(_) => Box::new(|error| FileEvent::Recovered(Err(error))),
        Job::ForgetRecovery(_)
        | Job::DiscardRecovery(_)
        | Job::EndRecovery
        | Job::Flush(_)
        | Job::Stop => {
            return None;
        }
    })
}

fn read_font(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > LIMIT {
        return Err(tr("font-too-large").to_owned());
    }
    Ok(bytes)
}

fn run(job: Job, active_recovery: &mut Option<(PathBuf, File)>) -> Option<FileEvent> {
    Some(match job {
        Job::Save {
            number,
            generation,
            document,
            id,
            layer,
            path,
            state,
        } => {
            remove_stale_temporaries(&path);
            let started = std::time::Instant::now();
            let replace = &ugu_platform::file::replace_file;
            let result = ugu_io::save::save_with(&document, id, Some(layer), &path, replace)
                .map_err(|error| error.to_string());
            tracing::info!(
                ms = started.elapsed().as_secs_f64() * 1000.0,
                ok = result.is_ok(),
                "document saved"
            );
            FileEvent::Saved {
                number,
                document: generation,
                path,
                state,
                result,
            }
        }
        Job::ReadFont(path, generation) => {
            let read = read_font(&path);
            FileEvent::FontRead(path, generation, read)
        }
        Job::ReadTools(path, generation) => {
            let read = preset::load(&path);
            FileEvent::ToolsRead(path, generation, read)
        }
        Job::WriteTools { path, bytes } => {
            let result = ugu_io::save::replace_with(
                &path,
                &ugu_platform::file::replace_file,
                |mut file, _| {
                    std::io::Write::write_all(&mut file, &bytes)?;
                    Ok(())
                },
            )
            .map_err(|error| error.to_string());
            FileEvent::ToolsWritten(path, result)
        }
        Job::Insert {
            path,
            fit,
            generation,
        } => {
            let started = std::time::Instant::now();
            let result = File::open(&path)
                .map_err(|error| error.to_string())
                .and_then(|file| {
                    ugu_io::import::decode(std::io::BufReader::with_capacity(1 << 20, file), fit)
                        .map_err(|error| error.to_string())
                });
            tracing::info!(
                ms = started.elapsed().as_secs_f64() * 1000.0,
                ok = result.is_ok(),
                "image read to insert"
            );
            FileEvent::Inserted(path, generation, result)
        }
        Job::Open(path) => {
            let started = std::time::Instant::now();
            let result = open(&path);
            tracing::info!(
                ms = started.elapsed().as_secs_f64() * 1000.0,
                ok = result.is_ok(),
                "document opened"
            );
            FileEvent::Opened(path, result)
        }
        Job::BeginRecovery { root, folder } => FileEvent::RecoveryBegun(
            recovery::begin(&root, &folder)
                .map(|(lock, found)| {
                    *active_recovery = Some((folder, lock));
                    found
                })
                .map_err(|error| error.to_string()),
        ),
        Job::WriteRecovery {
            folder,
            tab,
            document,
            id,
            meta,
        } => {
            let started = std::time::Instant::now();
            let result = recovery::write(&folder, &document, id, &meta);
            tracing::info!(
                ms = started.elapsed().as_secs_f64() * 1000.0,
                ok = result.is_ok(),
                sequence = meta.sequence,
                "work written for recovery"
            );
            FileEvent::RecoveryWritten(tab, meta.sequence, result)
        }
        Job::ForgetRecovery(folder) => {
            if let Err(error) = recovery::remove_tab(&folder) {
                tracing::warn!(%error, "cannot remove the work written for recovery");
            }
            return None;
        }
        Job::ReadRecovery(found) => {
            let found = *found;
            FileEvent::Recovered(match recovery::read(&found) {
                Ok((document, id, meta)) => Ok(Box::new(Recovered {
                    found,
                    document,
                    id,
                    meta,
                })),
                Err(error) => Err(match recovery::set_aside(found) {
                    Ok(aside) => format!("{error} ({})", aside.display()),
                    Err(_) => error,
                }),
            })
        }
        Job::DiscardRecovery(found) => {
            if let Err(error) = recovery::discard(*found) {
                tracing::warn!(%error, "cannot remove recovered work");
            }
            return None;
        }
        Job::EndRecovery => {
            if let Some((folder, lock)) = active_recovery.take()
                && let Err(error) = recovery::end(&folder, lock)
            {
                tracing::warn!(%error, "cannot remove the recovery folder");
            }
            return None;
        }
        Job::Flush(done) => {
            let _ = done.send(());
            return None;
        }
        Job::Stop => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;
    use ugu_core::document::LayerKind;
    use ugu_session::Session;

    #[test]
    fn subview_uses_the_document_picker_without_opening_a_tab() {
        let (mut files, mut canvas, _events) = setup();
        let generation = canvas.generation();
        files.busy_dialog = true;
        files.pick_subview();
        files.import_font(&canvas);
        assert!(files.asking());
        let path = PathBuf::from("reference.png");
        files.handle(
            FileEvent::Picked(Purpose::SubView, Some(path.clone())),
            &mut canvas,
        );
        assert!(!files.asking());
        assert_eq!(files.subview_path.take(), Some(path));
        assert_eq!(canvas.generation(), generation);
    }

    fn setup() -> (Files, Canvas, Receiver<FileEvent>) {
        let (sender, events) = channel();
        let files = Files::new(0, move |event| {
            let _ = sender.send(event);
        });
        let canvas = Canvas::new(Files::new_canvas(), |_| {});
        (files, canvas, events)
    }

    #[test]
    fn a_saved_document_opens_on_the_layer_being_edited() {
        let (mut files, mut canvas, events) = setup();
        let bottom = canvas.session().current_layer();
        canvas.edit(|session| session.add_layer()).unwrap();
        assert_ne!(canvas.session().current_layer(), bottom);
        canvas.edit(|session| session.select_layer(bottom)).unwrap();
        let path = folder("active-layer").join("layers.ugurugu");
        canvas.file_mut().path = Some(path.clone());
        files.save(&mut canvas);
        files.handle(next(&events), &mut canvas);
        assert!(path.exists());

        let (mut other, mut reopened, _) = setup();
        let opened = open(&path).unwrap();
        other.opening = 1;
        other.handle(FileEvent::Opened(path, Ok(opened)), &mut reopened);
        assert_eq!(reopened.session().current_layer(), bottom);
    }

    #[test]
    fn a_save_that_panics_is_answered_as_failed_and_ends_the_wait() {
        let (mut files, mut canvas, _events) = setup();
        canvas.file_mut().path = Some(std::env::temp_dir().join("ugurugu-never-written.ugurugu"));
        files.saves_started = 6;
        files.saving = vec![(7, canvas.generation(), canvas.file().path.clone().unwrap())];
        let job = Job::Save {
            number: 7,
            generation: canvas.generation(),
            document: canvas.snapshot_now(),
            id: canvas.file().id,
            layer: canvas.session().current_layer(),
            path: canvas.file().path.clone().unwrap(),
            state: canvas.session().state(),
        };
        let event = run_answering(job, |_| panic!("a bug in a save")).expect("answered");
        let FileEvent::Saved {
            number, ref result, ..
        } = event
        else {
            panic!("not a save's answer");
        };
        assert_eq!(
            (number, result.clone()),
            (7, Err(tr("file-job-failed").to_owned()))
        );
        files.handle(event, &mut canvas);
        assert!(!files.busy());
        // Jobs nothing waits for go unanswered.
        assert!(run_answering(Job::ForgetRecovery(PathBuf::new()), |_| panic!("again")).is_none());
    }

    #[test]
    fn closing_the_window_asks_about_each_unsaved_tab_in_turn() {
        let (mut files, mut canvas, _events) = setup();
        canvas.edit(Session::add_layer).unwrap();
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        canvas.open_tab(Document::new([9, 9]), true).unwrap();
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.show_tab(1));
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        assert_eq!(canvas.tab_position(), 0);
        // Cancel stops, and asking again starts over.
        files.confirm = None;
        files.forget(Action::Close);
        files.request(Action::Close, &mut canvas);
        assert_eq!(canvas.tab_position(), 0);
        // Don't Save goes on to the next unsaved tab, then closes.
        files.confirm = None;
        files.proceed(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        assert_eq!(canvas.tab_position(), 2);
        assert!(!files.should_close());
        files.confirm = None;
        files.proceed(Action::Close, &mut canvas);
        assert!(files.should_close());
    }

    #[test]
    fn closing_a_tab_asks_only_about_it() {
        let (mut files, mut canvas, _events) = setup();
        canvas.edit(Session::add_layer).unwrap();
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        files.request(Action::CloseTab, &mut canvas);
        assert_eq!(files.confirm, None);
        assert_eq!(canvas.tab_count(), 1);
        assert!(canvas.session().is_dirty());
        files.request(Action::CloseTab, &mut canvas);
        assert_eq!(files.confirm, Some(Action::CloseTab));
        files.confirm = None;
        files.proceed(Action::CloseTab, &mut canvas);
        // The last tab closed leaves an empty document, as at the start.
        assert!(canvas.is_pristine());
        assert_eq!(canvas.session().document().canvas, NEW_CANVAS);
    }

    #[test]
    fn a_new_document_closes_without_asking_until_edited() {
        let (mut files, mut canvas, _events) = setup();
        assert_eq!(
            files.title(&canvas),
            format!("{} - Ugurugu", tr("untitled"))
        );
        files.request(Action::Close, &mut canvas);
        assert!(files.should_close());
        files.close = false;
        canvas.edit(Session::add_layer).unwrap();
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        files.confirm = None;
        // A new document asks nothing: it opens beside the edited one, its
        // size asked for starting from the document's.
        files.request(Action::New, &mut canvas);
        assert_eq!(files.confirm, None);
        assert_eq!(files.new_document, Some([1024, 768]));
        assert!(files.start_new(&mut canvas, [64, 48], false));
        assert!(!canvas.session().is_dirty());
        assert_eq!(canvas.session().document().canvas, [64, 48]);
        assert_eq!(canvas.tab_count(), 2);
    }

    #[test]
    fn pixel_art_of_bigger_pixels_is_a_smaller_canvas_exported_enlarged() {
        // Issue #24: blocks that show at 100% and in a GIF of the size the
        // picture is meant to be.
        let (mut files, mut canvas, _events) = setup();
        files.new_pixel = true;
        files.new_pixel_size = 4;
        files.start_new_picture(&mut canvas, [1000, 1000]);
        let document = canvas.session().document();
        assert!(document.pixel);
        assert_eq!(document.canvas, [250, 250]);
        assert_eq!(files.pixel_export_times, Some(4));
        assert_eq!(files.take_chosen_pixel_export_times(), Some(4));
        // The next new document starts from this one's picture.
        files.request(Action::New, &mut canvas);
        assert_eq!(files.new_document, Some([1000, 1000]));
        // The largest picture at the largest pixel size is still exported
        // at its size.
        files.new_pixel_size = 8;
        files.start_new_picture(&mut canvas, [4096, 100]);
        assert_eq!(canvas.session().document().canvas, [512, 13]);
        assert_eq!(files.pixel_export_times, Some(8));
        // Not pixel art: the size is the canvas.
        files.new_pixel = false;
        files.start_new_picture(&mut canvas, [1000, 1000]);
        assert_eq!(canvas.session().document().canvas, [1000, 1000]);
        assert!(!canvas.session().document().pixel);
    }

    #[test]
    fn a_new_pixel_document_that_does_not_open_leaves_the_export_size() {
        use ugu_core::ops::{Affine, Op, PaintLayer};
        let (mut files, mut canvas, _events) = setup();
        // A transform that cannot be applied keeps the tab shown.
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
        assert!(canvas.open_tab(full, true).unwrap());
        canvas.edit(Session::select_all).unwrap();
        canvas.edit(Session::begin_transform).unwrap();
        canvas.edit(|session| session.set_transform(Affine::translation(1.0, 0.0)));
        files.new_pixel = true;
        files.new_pixel_size = 4;
        files.start_new_picture(&mut canvas, [1000, 1000]);
        assert_eq!(canvas.tab_count(), 2, "not opened");
        assert_eq!(files.pixel_export_times, None);
        assert_eq!(files.take_chosen_pixel_export_times(), None);
    }

    #[test]
    fn a_new_document_starts_from_the_pixel_size_its_tab_was_made_with() {
        let (mut files, mut canvas, _events) = setup();
        files.new_pixel = true;
        files.new_pixel_size = 8;
        files.start_new_picture(&mut canvas, [1000, 1000]);
        let made = canvas.tab_position();
        // Pixel art made elsewhere, as one opened: its pixel size is not
        // known, so it starts from its canvas.
        let opened = Document {
            pixel: true,
            ..Document::new([1024, 1024])
        };
        assert!(canvas.open_tab(opened, true).unwrap());
        files.request(Action::New, &mut canvas);
        assert_eq!(files.new_document, Some([1024, 1024]));
        assert_eq!(files.new_pixel_size, 1);
        files.new_document = None;
        assert!(canvas.show_tab(made));
        files.request(Action::New, &mut canvas);
        assert_eq!(files.new_document, Some([1000, 1000]));
        assert_eq!(files.new_pixel_size, 8);
    }

    fn next(events: &Receiver<FileEvent>) -> FileEvent {
        events
            .recv_timeout(Duration::from_secs(10))
            .expect("the file thread answers")
    }

    /// What a failed save says before the reason.
    pub(super) fn not_saved() -> String {
        tr_with(
            "file-not-saved",
            &crate::i18n::args([("error", String::new())]),
        )
    }

    fn folder(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("ugurugu-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn layers_in(path: &Path) -> usize {
        let file = std::fs::File::open(path).unwrap();
        ugu_io::read::read(std::io::BufReader::new(file))
            .unwrap()
            .0
            .layers
            .len()
    }

    #[test]
    fn a_save_writes_the_document_as_it_was_when_it_started() {
        let (mut files, mut canvas, events) = setup();
        let path = folder("snapshot").join("drawing.ugurugu");
        canvas.edit(Session::add_layer).unwrap();
        canvas.file_mut().path = Some(path.clone());
        files.save(&mut canvas);
        // A save says it is running only once it has taken a while.
        assert_eq!(files.message(), None);
        assert!(files.message_due().is_some());
        // An edit while the file thread writes.
        canvas.edit(Session::add_layer).unwrap();
        files.handle(next(&events), &mut canvas);
        assert_eq!(
            files.message(),
            Some(tr_with("file-saved", &args_name("drawing.ugurugu".to_owned())).as_str())
        );
        assert_eq!(layers_in(&path), 2);
        assert_eq!(canvas.session().document().layers.len(), 3);
        assert!(canvas.session().is_dirty());
        canvas.edit(Session::undo).unwrap();
        assert!(!canvas.session().is_dirty());
        assert_eq!(files.title(&canvas), "drawing - Ugurugu");
    }

    #[test]
    fn a_document_saves_and_saves_over_itself_past_the_old_path_limit() {
        let (mut files, mut canvas, events) = setup();
        let deep = folder("long").join("d".repeat(120)).join("e".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let path = deep.join("drawing.ugurugu");
        assert!(path.as_os_str().len() > 260);
        canvas.file_mut().path = Some(path.clone());
        for layers in [2, 3] {
            canvas.edit(Session::add_layer).unwrap();
            files.save(&mut canvas);
            files.handle(next(&events), &mut canvas);
            assert!(!canvas.session().is_dirty(), "{:?}", files.message());
            assert_eq!(layers_in(&path), layers);
        }
    }

    #[test]
    fn a_pending_transform_is_applied_before_saving_and_asked_about_before_closing() {
        let (mut files, mut canvas, events) = setup();
        let path = folder("pending").join("drawing.ugurugu");
        canvas.edit(Session::select_all).unwrap();
        canvas.begin_transform();
        canvas.edit(|session| session.set_transform(ugu_core::ops::Affine::translation(10.0, 0.0)));
        assert!(canvas.session().is_dirty());
        // Closing asks first.
        files.request(Action::CloseTab, &mut canvas);
        assert_eq!(files.confirm, Some(Action::CloseTab));
        files.confirm = None;
        canvas.file_mut().path = Some(path.clone());
        files.save(&mut canvas);
        assert!(canvas.session().pending().is_none());
        files.handle(next(&events), &mut canvas);
        assert!(!canvas.session().is_dirty());
        let file = std::fs::File::open(&path).unwrap();
        let (saved, _) = ugu_io::read::read(std::io::BufReader::new(file)).unwrap();
        let LayerKind::Paint(paint) = &saved.layers[0].kind else {
            panic!("a paint layer");
        };
        assert!(matches!(
            paint.ops.last(),
            Some(ugu_core::ops::Op::TransformSelection { .. })
        ));
    }

    #[test]
    fn placed_text_is_applied_before_saving() {
        let (mut files, mut canvas, events) = setup();
        let path = folder("placed-text").join("drawing.ugurugu");
        canvas.set_tool(ugu_session::Tool::Text).unwrap();
        canvas.edit(|session| session.text_content = "Ug".to_owned());
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            let outline = std::sync::Arc::new(ugu_core::text::Outline {
                contours: vec![vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0]]],
                size: [20.0, 10.0],
            });
            session.place_text(&tools, [10.0, 10.0], outline).unwrap();
        });
        assert!(canvas.session().is_dirty());
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        files.confirm = None;
        canvas.file_mut().path = Some(path.clone());
        files.save(&mut canvas);
        assert!(canvas.session().placed_text().is_none());
        files.handle(next(&events), &mut canvas);
        assert!(!canvas.session().is_dirty());
        let file = std::fs::File::open(&path).unwrap();
        let (saved, _) = ugu_io::read::read(std::io::BufReader::new(file)).unwrap();
        let LayerKind::Paint(paint) = &saved.layers[0].kind else {
            panic!("a paint layer");
        };
        assert!(matches!(paint.ops[..], [ugu_core::ops::Op::Paint { .. }]));
    }

    #[test]
    fn an_external_font_refreshes_the_list_and_bad_files_leave_the_selection_alone() {
        let (mut files, mut canvas, events) = setup();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../resources/fonts/PretendardJP-Medium.otf");
        let count = canvas.font_families().len();
        let generation = canvas.generation();
        files.handle(
            FileEvent::Picked(Purpose::ImportFont(generation), Some(path.clone())),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        let family = canvas.tools().text.family.clone().unwrap();
        assert!(ugu_text::Fonts::is_file_family(&family));
        assert_eq!(canvas.font_families().len(), count + 1);
        assert!(canvas.font_families().contains(&family));
        files.handle(
            FileEvent::FontRead(path.clone(), generation + 1, Ok(vec![])),
            &mut canvas,
        );
        assert!(!files.failing());
        files.handle(
            FileEvent::FontRead(path, generation, Ok(vec![])),
            &mut canvas,
        );
        assert!(files.failing());
        assert_eq!(canvas.tools().text.family.as_ref(), Some(&family));
    }

    #[test]
    fn a_tool_preset_carries_the_tools_and_wobble_to_another_window() {
        use ugu_core::ops::{MotionStyle, Wobble};
        use ugu_session::Tool;

        let (mut files, mut canvas, events) = setup();
        let path = folder("preset").join(format!("mine.{}", preset::EXTENSION));
        let mut wobble = Wobble::classic(6.0);
        wobble.motion.style = MotionStyle::Stepped;
        canvas.set_tool(Tool::Fill).unwrap();
        canvas.tools_mut().fill.tolerance = 40;
        canvas.edit(|session| {
            let document = session.document();
            let (frames, speed) = (document.frames, document.frames_per_second);
            session.set_animation(frames, speed, wobble).unwrap();
        });
        files.handle(
            FileEvent::Picked(
                Purpose::ExportTools(canvas.generation()),
                Some(path.clone()),
            ),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        let exported = tr_with("preset-exported", &args_name(file_name(&path)));
        assert_eq!(files.message(), Some(exported.as_str()));

        let (mut files, mut canvas, events) = setup();
        let before = canvas.session().document().wobble;
        files.handle(
            FileEvent::Picked(
                Purpose::ImportTools(canvas.generation()),
                Some(path.clone()),
            ),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        let imported = tr_with("preset-imported", &args_name(file_name(&path)));
        assert_eq!(files.message(), Some(imported.as_str()));
        let tools = canvas.tools();
        assert_eq!((tools.tool, tools.fill.tolerance), (Tool::Fill, 40));
        assert_eq!(canvas.session().document().wobble, wobble);
        // The wobble is the document's, so it is undone; the tools are not.
        assert!(canvas.edit(|session| session.undo()).unwrap());
        assert_eq!(canvas.session().document().wobble, before);
        assert_eq!(canvas.tool(), Tool::Fill);

        std::fs::write(&path, b"{}").unwrap();
        files.handle(
            FileEvent::Picked(Purpose::ImportTools(canvas.generation()), Some(path)),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        assert!(
            files
                .message()
                .is_some_and(|message| message.ends_with(tr("preset-not-preset")))
        );
    }

    #[test]
    fn an_inserted_image_becomes_a_layer_ready_to_move_or_says_why_not() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("insert");
        let path = folder.join("picture.png");
        let mut pixels = Vec::new();
        for index in 0..(30 * 20) {
            pixels.extend([(index % 256) as u8, 40, 200, 255]);
        }
        ugu_io::image::export(
            &pixels,
            [30, 20],
            ugu_io::image::Format::Png,
            &path,
            &ugu_platform::file::replace_file,
        )
        .unwrap();
        files.handle(
            FileEvent::Picked(Purpose::InsertImage(canvas.generation()), Some(path)),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        let layer = canvas.session().current_layer();
        let Some(LayerKind::Paint(paint)) = canvas
            .session()
            .document()
            .layer(layer)
            .map(|layer| &layer.kind)
        else {
            panic!("a paint layer");
        };
        assert!(matches!(
            paint.ops[..],
            [ugu_core::ops::Op::PlaceImage { .. }]
        ));
        assert!(canvas.session().pending().is_some());
        let inserted = tr_with("image-inserted", &args_name("picture.png".to_owned()));
        assert_eq!(files.message(), Some(inserted.as_str()));

        let broken = folder.join("broken.png");
        std::fs::write(&broken, b"not an image").unwrap();
        files.handle(
            FileEvent::Picked(Purpose::InsertImage(canvas.generation()), Some(broken)),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        assert!(
            files
                .message()
                .unwrap()
                .starts_with(tr("insert-image-failed"))
        );
    }

    #[test]
    fn a_dropped_file_opens_inserts_or_says_why_not_by_its_type() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("drop");
        let picture = folder.join("picture.PNG");
        ugu_io::image::export(
            &[200, 40, 90, 255].repeat(6),
            [3, 2],
            ugu_io::image::Format::Png,
            &picture,
            &ugu_platform::file::replace_file,
        )
        .unwrap();
        files.drop_path(picture, &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert!(
            canvas.session().pending().is_some(),
            "{:?}",
            files.message()
        );

        let drawing = folder.join("drawing.ugurugu");
        let document = ugu_core::document::Document::new([40, 30]);
        ugu_io::save::save(
            &document,
            [5; 16],
            &drawing,
            &ugu_platform::file::replace_file,
        )
        .unwrap();
        files.drop_path(drawing.clone(), &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert_eq!(canvas.file().path.as_deref(), Some(drawing.as_path()));
        assert_eq!(canvas.tab_count(), 2);

        files.drop_path(folder.join("notes.txt"), &mut canvas);
        let refused = tr_with("drop-unsupported", &args_name("notes.txt".to_owned()));
        assert_eq!(files.message(), Some(refused.as_str()));
    }

    #[test]
    fn a_failed_save_keeps_the_changes_unsaved_and_says_why() {
        let (mut files, mut canvas, events) = setup();
        canvas.edit(Session::add_layer).unwrap();
        canvas.file_mut().path = Some(
            folder("missing")
                .join("no such folder")
                .join("drawing.ugurugu"),
        );
        files.after_save = Some((None, Action::New));
        files.save(&mut canvas);
        files.handle(next(&events), &mut canvas);
        assert!(canvas.session().is_dirty());
        assert!(files.message().unwrap().starts_with(&not_saved()));
        // The new document that waited for the save did not replace this one.
        assert_eq!(canvas.session().document().layers.len(), 2);
    }

    #[test]
    fn opening_replaces_the_document_or_says_what_cannot_be_shown() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("open");
        let mut document = Files::new_canvas();
        document.frames = 12;
        let good = folder.join("good.ugurugu");
        ugu_io::save::save(&document, [7; 16], &good, &ugu_platform::file::replace_file).unwrap();
        let airbrush = ugu_core::store::Stroke {
            pattern: None,
            points: vec![ugu_core::store::Point {
                x: 4.0,
                y: 4.0,
                pressure: 1.0,
            }]
            .into(),
            color: ugu_core::ops::Rgba8([0, 0, 0, 255]),
            width: 6.0,
            brush: ugu_core::store::Brush {
                engine: ugu_core::store::BrushEngine::Airbrush,
                opacity: 1.0,
                hardness: 0.5,
                antialias: true,
                size_dynamics: 0.8,
                wobble_scale: 1.0,
                ..ugu_core::store::Brush::default()
            },
            seed: 1,
        };
        let layer = document.layers[0].id;
        let changes = ugu_core::command::draw(&document, layer, airbrush, false, None);
        ugu_core::edit::commit(&mut document, changes).unwrap();
        let airbrush_file = folder.join("airbrush.ugurugu");
        ugu_io::save::save(
            &document,
            [8; 16],
            &airbrush_file,
            &ugu_platform::file::replace_file,
        )
        .unwrap();

        files.open_path(airbrush_file, &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert!(files.message().is_none());
        assert_eq!(canvas.session().document().store.strokes.len(), 1);

        files.open_path(good.clone(), &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert_eq!(canvas.session().document().frames, 12);
        assert!(!canvas.session().is_dirty());
        assert_eq!(canvas.file().path, Some(good));
        assert_eq!(canvas.file().id, [7; 16]);
    }

    #[test]
    fn a_document_asked_for_twice_while_read_opens_one_tab() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("twice");
        let path = folder.join("twice.ugurugu");
        let document = Files::new_canvas();
        ugu_io::save::save(&document, [3; 16], &path, &ugu_platform::file::replace_file).unwrap();
        canvas.edit(|session| session.add_layer()).unwrap();

        files.open_path(path.clone(), &mut canvas);
        files.open_path(path.clone(), &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert!(files.busy());
        files.handle(next(&events), &mut canvas);
        assert!(!files.busy());
        assert_eq!(canvas.tab_count(), 2);
        assert_eq!(canvas.file().path, Some(path));
    }

    #[test]
    fn a_document_arriving_while_a_tab_is_asked_about_waits_for_the_answer() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("held");
        let path = folder.join("held.ugurugu");
        ugu_io::save::save(
            &Files::new_canvas(),
            [4; 16],
            &path,
            &ugu_platform::file::replace_file,
        )
        .unwrap();
        canvas.edit(Session::add_layer).unwrap();
        files.open_path(path.clone(), &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert_eq!(canvas.tab_count(), 2);
        assert!(canvas.show_tab(0));
        let asked = canvas.generation();
        files.request(Action::CloseTab, &mut canvas);
        assert_eq!(files.confirm, Some(Action::CloseTab));

        // Another start hands over the document open in the other tab.
        files.open_path(path.clone(), &mut canvas);
        files.release_held(&mut canvas);
        assert_eq!(canvas.generation(), asked);
        files.confirm = None;
        files.proceed(Action::CloseTab, &mut canvas);
        assert_eq!(canvas.tab_count(), 1);
        files.release_held(&mut canvas);
        assert_eq!(canvas.file().path, Some(path));
    }

    #[test]
    fn a_button_key_pressed_with_escape_is_the_answer() {
        let (mut files, mut canvas, _events) = setup();
        canvas.edit(Session::add_layer).unwrap();
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        canvas.edit(Session::add_layer).unwrap();
        files.request(Action::Close, &mut canvas);
        files.confirm = None;
        files.proceed(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        let ctx = egui::Context::default();
        // Shown first, as a modal is when keys come.
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            files.confirm(ui.ctx(), &mut canvas);
        });
        output.textures_delta.clear();
        let mut input = egui::RawInput::default();
        for key in [egui::Key::Escape, egui::Key::N] {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            });
        }
        let mut output = ctx.run_ui(input, |ui| files.confirm(ui.ctx(), &mut canvas));
        output.textures_delta.clear();
        // Don't Save, after Don't Save for the first tab: the window closes.
        assert_eq!(files.confirm, None);
        assert!(files.close);
    }

    #[test]
    fn a_document_arriving_while_a_pixel_export_is_asked_about_waits() {
        let (mut files, mut canvas, events) = setup();
        let path = folder("held-pixel").join("large.ugurugu");
        ugu_io::save::save(
            &Document::new([3000, 3000]),
            [4; 16],
            &path,
            &ugu_platform::file::replace_file,
        )
        .unwrap();
        let mut pixel = Document::new([32, 32]);
        pixel.pixel = true;
        canvas.open_tab(pixel, true).unwrap();
        let asked = canvas.generation();
        files.export_image(&canvas);
        assert!(files.image_dialog.is_some());

        // The choice indexes this canvas's sizes; a larger one has fewer.
        files.open_path(path.clone(), &mut canvas);
        assert_eq!(files.held.len(), 1);
        files.release_held(&mut canvas);
        assert_eq!(canvas.generation(), asked);
        files.image_dialog = None;
        files.release_held(&mut canvas);
        files.handle(next(&events), &mut canvas);
        assert_eq!(canvas.file().path, Some(path));
    }

    #[test]
    fn saving_as_a_file_open_in_another_tab_is_refused() {
        let (mut files, mut canvas, _events) = setup();
        let folder = folder("elsewhere");
        let path = folder.join("elsewhere.ugurugu");
        canvas.file_mut().path = Some(path.clone());
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        files.handle(
            FileEvent::Picked(Purpose::SaveAs(canvas.generation()), Some(path.clone())),
            &mut canvas,
        );
        assert!(files.failing());
        assert!(!files.busy());
        assert_eq!(canvas.file().path, None);
    }

    #[test]
    fn saving_as_a_file_another_tab_is_saving_to_is_refused() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("saving-elsewhere");
        let path = folder.join("both.ugurugu");
        files.handle(
            FileEvent::Picked(Purpose::SaveAs(canvas.generation()), Some(path.clone())),
            &mut canvas,
        );
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        files.handle(
            FileEvent::Picked(Purpose::SaveAs(canvas.generation()), Some(path.clone())),
            &mut canvas,
        );
        assert!(files.failing());
        files.handle(next(&events), &mut canvas);
        assert!(!files.busy());
        assert_eq!(canvas.file().path, None);
        assert_eq!(canvas.tab_with_path(&path), Some(0));
    }

    #[test]
    fn a_2_2_13_project_opens_as_a_new_document_or_says_why_not() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("legacy");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ugu13");
        let project = folder.join("edit.ugu");
        std::fs::copy(fixtures.join("edit.ugu"), &project).unwrap();
        files.open_path(project.clone(), &mut canvas);
        files.handle(next(&events), &mut canvas);
        let session = canvas.session();
        assert_eq!(session.document().canvas, [300, 225]);
        assert!(session.is_dirty());
        // "Base", active when 2.2.13 saved it.
        assert_eq!(session.current_layer(), session.document().layers[1].id);
        assert_eq!(canvas.file().path, None);
        assert!(files.title(&canvas).starts_with("edit*"));
        assert!(
            files
                .message()
                .is_some_and(|text| text.contains("edit.ugu"))
        );
        assert_ne!(canvas.file().id, [0; 16]);
        assert_eq!(canvas.file().unsaved_from, Some(project));

        let refused = folder.join("procedural.ugu");
        std::fs::copy(fixtures.join("procedural.ugu"), &refused).unwrap();
        files.open_path(refused, &mut canvas);
        files.handle(next(&events), &mut canvas);
        assert_eq!(canvas.session().document().canvas, [300, 225]);
        assert!(
            files
                .message()
                .is_some_and(|text| text.ends_with(tr("legacy-procedural-fill")))
        );
    }

    #[test]
    fn still_exports_use_original_ink_without_reference_layers() {
        use std::sync::Arc as Shared;
        use ugu_core::ops::{Op, Rgba8, StrokeId, Wobble};
        use ugu_core::store::{Brush, BrushEngine, Point, Stroke};

        let mut document = Document::new([64, 40]);
        document.background = Rgba8([0, 0, 0, 0]);
        document.wobble = Wobble::classic(3.0);
        let points: Vec<Point> = (0..20)
            .map(|step| Point {
                x: 4.0 + step as f32 * 3.0,
                y: 20.0 + (step as f32 * 0.5).sin() * 8.0,
                pressure: 0.6,
            })
            .collect();
        document.store.strokes.insert(
            StrokeId(0),
            Stroke {
                pattern: None,
                points: Shared::from(points),
                color: Rgba8([200, 60, 20, 160]),
                width: 7.0,
                brush: Brush {
                    engine: BrushEngine::Line,
                    opacity: 1.0,
                    hardness: 1.0,
                    antialias: true,
                    size_dynamics: 0.8,
                    wobble_scale: 1.0,
                    ..Brush::default()
                },
                seed: 9,
            },
        );
        if let LayerKind::Paint(paint) = &mut document.layers[0].kind {
            paint.ops.push(Op::Paint {
                stroke: StrokeId(0),
                clip: None,
            });
        }
        // The same stroke again on a reference layer, which the canvas shows
        // and an export leaves out.
        let mut reference = document.layers[0].clone();
        reference.id = ugu_core::document::LayerId(2);
        reference.reference = true;
        document.layers.push(reference);

        let path = folder("export").join("frame.png");
        let worker = crate::cache::CacheWorker::start(|_| {}).unwrap();
        let not_cancelled = std::sync::atomic::AtomicBool::new(false);
        let outcome = crate::export::still(
            Arc::new(document.clone()),
            5,
            1,
            &path,
            &worker.renders(),
            &not_cancelled,
        );
        assert_eq!(outcome, Outcome::Done);
        let file = std::fs::File::open(&path).unwrap();
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file))
            .read_info()
            .unwrap();
        let mut decoded = vec![0; decoder.output_buffer_size().unwrap()];
        decoder.next_frame(&mut decoded).unwrap();

        use ugu_render::document::{DocumentRenderer, Purpose as RenderPurpose};
        let jpeg = path.with_extension("jpg");
        assert_eq!(
            crate::export::still(
                Arc::new(document.clone()),
                5,
                1,
                &jpeg,
                &worker.renders(),
                &not_cancelled
            ),
            Outcome::Done
        );
        document.wobble = Wobble::classic(0.0);
        let mut expected = vello_cpu::Pixmap::new(64, 40);
        DocumentRenderer::new(0).render(&document, 5, RenderPurpose::Export, &mut expected);
        let straight: Vec<u8> = expected
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&pixel| ugu_io::image::unpremultiply(pixel))
            .collect();
        assert!(decoded == straight);
        let mut encoded = Vec::new();
        ugu_io::image::encode_jpeg(expected.data_as_u8_slice(), document.canvas, &mut encoded)
            .unwrap();
        assert!(std::fs::read(jpeg).unwrap() == encoded);
        let mut shown = vello_cpu::Pixmap::new(64, 40);
        DocumentRenderer::new(0).render(&document, 5, RenderPurpose::Display, &mut shown);
        assert!(shown.data_as_u8_slice() != expected.data_as_u8_slice());
        // One translucent stroke, not two over each other.
        assert!(
            decoded
                .as_chunks::<4>()
                .0
                .iter()
                .any(|pixel| pixel[3] == 160)
        );
        assert!(decoded.as_chunks::<4>().0.contains(&[0; 4]));
    }

    #[test]
    fn a_transparent_drawing_exported_as_jpeg_is_said_to_be_on_white() {
        let path = Path::new("frame.JPG");
        assert_eq!(
            exported(path, true),
            tr_with("export-done", &args_path(path))
        );
        assert_eq!(
            exported(path, false),
            tr_with("export-done-white", &args_path(path))
        );
        let png = Path::new("frame.png");
        assert_eq!(
            exported(png, false),
            tr_with("export-done", &args_path(png))
        );
    }

    #[test]
    fn the_white_jpeg_notice_is_of_the_drawing_exported_not_the_tab_shown() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("export-white");
        let mut transparent = ugu_core::document::Document::new([8, 8]);
        transparent.background.0[3] = 0;
        canvas.replace(transparent, true);
        let path = folder.join("frame.jpg");
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(path.clone()),
            ),
            &mut canvas,
        );
        // Another tab, on an opaque background, is shown when it is done.
        canvas
            .open_tab(ugu_core::document::Document::new([8, 8]), true)
            .unwrap();
        assert_eq!(canvas.session().document().background.0[3], 255);
        files.handle(next(&events), &mut canvas);
        assert_eq!(
            files.message(),
            Some(tr_with("export-done-white", &args_path(&path)).as_str())
        );
        files.end();
    }

    #[test]
    fn exports_run_one_at_a_time_and_a_cancelled_one_is_answered_at_once() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("export-flow");
        let first = folder.join("frame.jpg");
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(first.clone()),
            ),
            &mut canvas,
        );
        assert_eq!(files.export_status().as_deref(), Some(tr("export-running")));
        // Another waits for it: neither a dialog nor a second export.
        files.export_image(&canvas);
        assert!(!files.busy_dialog);
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(folder.join("other.png")),
            ),
            &mut canvas,
        );
        files.handle(next(&events), &mut canvas);
        assert_eq!(files.export_status(), None);
        assert_eq!(
            files.message(),
            Some(tr_with("export-done", &args_path(&first)).as_str())
        );
        assert!(first.exists());
        assert!(!folder.join("other.png").exists());

        // Cancelled: said at once; the thread's late answer corrects it only
        // if the file was put in place first, so what is said matches.
        let second = folder.join("second.png");
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(second.clone()),
            ),
            &mut canvas,
        );
        files.cancel_export();
        assert_eq!(files.export_status(), None);
        assert_eq!(files.message(), Some(tr("export-canceled")));
        files.handle(next(&events), &mut canvas);
        let done = tr_with("export-done", &args_path(&second));
        if second.exists() {
            assert_eq!(files.message(), Some(done.as_str()));
        } else {
            assert_eq!(files.message(), Some(tr("export-canceled")));
        }
        // The file was put in place just before the cancel was seen.
        let number = files.last_cancelled.unwrap();
        files.handle(
            FileEvent::Exported {
                number,
                path: second.clone(),
                opaque: true,
                outcome: Outcome::Done,
            },
            &mut canvas,
        );
        assert_eq!(files.message(), Some(done.as_str()));
        files.end();
        // Whether it got as far as writing or not, nothing is left half done.
        let left: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn closing_while_exporting_asks_whether_to_wait_for_it_or_stop_it() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("export-close");
        let first = folder.join("first.png");
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(first.clone()),
            ),
            &mut canvas,
        );
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.export_question, Some(Action::Close));
        assert!(!files.should_close());
        // Cancel: the window and the export go on.
        files.answer_export_close(Action::Close, None, &mut canvas);
        assert!(files.export_status().is_some());
        files.resume_closing(false, &mut canvas);
        assert!(!files.should_close());
        // Close when done: open until it is.
        files.request(Action::Close, &mut canvas);
        files.answer_export_close(Action::Close, Some(true), &mut canvas);
        assert_eq!(files.message(), Some(tr("close-after-export")));
        files.resume_closing(false, &mut canvas);
        assert!(!files.should_close());
        files.handle(next(&events), &mut canvas);
        assert!(first.exists());
        files.resume_closing(false, &mut canvas);
        assert!(files.should_close());

        // Stop it: closes at once.
        files.close = false;
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(folder.join("second.png")),
            ),
            &mut canvas,
        );
        files.request(Action::Update, &mut canvas);
        assert_eq!(files.export_question, Some(Action::Update));
        files.answer_export_close(Action::Update, Some(false), &mut canvas);
        assert_eq!(files.export_status(), None);
        assert_eq!(files.export_question, None);
        files.end();
    }

    #[test]
    fn an_export_failing_while_closing_is_asked_about_keeps_the_window_open() {
        let (mut files, mut canvas, _events) = setup();
        let folder = folder("export-close-failed");
        files.handle(
            FileEvent::Picked(
                Purpose::ExportImage(canvas.generation()),
                Some(folder.join("first.png")),
            ),
            &mut canvas,
        );
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.export_question, Some(Action::Close));
        let number = files.exporting.as_ref().unwrap().number;
        files.handle(
            FileEvent::Exported {
                number,
                path: folder.join("first.png"),
                opaque: true,
                outcome: Outcome::Failed("disk full".to_owned()),
            },
            &mut canvas,
        );
        assert_eq!(files.export_question, None);
        assert!(files.message().unwrap().starts_with(tr("export-failed")));
        files.resume_closing(false, &mut canvas);
        assert!(!files.should_close());
        files.end();
    }

    #[test]
    fn closing_while_saving_closes_once_the_save_ends() {
        let (mut files, mut canvas, events) = setup();
        let folder = folder("save-close");
        canvas.file_mut().path = Some(folder.join("drawing.ugurugu"));
        canvas.edit(Session::add_layer).unwrap();
        files.save(&mut canvas);
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.message(), Some(tr("close-waits")));
        files.resume_closing(false, &mut canvas);
        assert!(!files.should_close());
        files.handle(next(&events), &mut canvas);
        assert!(!canvas.session().is_dirty());
        files.resume_closing(false, &mut canvas);
        assert!(files.should_close());
        files.end();
    }

    #[test]
    fn a_new_id_is_a_version_4_uuid_and_differs_each_time() {
        let (a, b) = (new_id(), new_id());
        assert_ne!(a, b);
        assert_eq!(a[6] >> 4, 4);
        assert_eq!(a[8] >> 6, 0b10);
    }

    #[test]
    fn saved_tab_edited_again_during_close_is_not_skipped() {
        let (mut files, mut canvas, events) = setup();
        let dir = folder("saved-then-re-edited");
        canvas.file_mut().path = Some(dir.join("first.ugurugu"));
        canvas.edit(Session::add_layer).unwrap();
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        canvas.file_mut().path = Some(dir.join("second.ugurugu"));
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.show_tab(0));

        // Begin closing: Tab 0 is asked first and saved.
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.confirm, Some(Action::Close));
        files.confirm = None;
        files.after_save = Some((None, Action::Close));
        files.save(&mut canvas);
        files.handle(next(&events), &mut canvas);
        // Tab 0 is clean so it must not be recorded in `discarded`; closing now asks about Tab 1.
        assert_eq!(canvas.tab_position(), 1);
        assert_eq!(files.confirm, Some(Action::Close));

        // Edit Tab 0 again before Tab 1 finishes saving, then save Tab 1.
        assert!(canvas.show_tab(0));
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.show_tab(1));
        files.confirm = None;
        files.after_save = Some((None, Action::Close));
        files.save(&mut canvas);
        files.handle(next(&events), &mut canvas);
        // Tab 0's new unsaved edit must still be asked about instead of silently closing.
        assert!(!files.should_close());
        assert_eq!(canvas.tab_position(), 0);
        assert_eq!(files.confirm, Some(Action::Close));
        files.end();
    }

    #[test]
    fn discarded_tab_edited_again_during_close_is_not_skipped() {
        let (mut files, mut canvas, events) = setup();
        let dir = folder("discarded-then-re-edited");
        canvas.file_mut().path = Some(dir.join("first.ugurugu"));
        canvas.edit(Session::add_layer).unwrap();
        canvas.open_tab(Document::new([8, 8]), true).unwrap();
        canvas.file_mut().path = Some(dir.join("second.ugurugu"));
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.show_tab(0));
        files.request(Action::Close, &mut canvas);
        assert_eq!(files.confirm.take(), Some(Action::Close));
        files.proceed(Action::Close, &mut canvas);
        assert_eq!(canvas.tab_position(), 1);
        assert_eq!(files.confirm.take(), Some(Action::Close));
        files.after_save = Some((None, Action::Close));
        files.save(&mut canvas);
        assert!(!files.asking());
        assert!(canvas.show_tab(0));
        canvas.edit(Session::add_layer).unwrap();
        assert!(canvas.show_tab(1));
        files.handle(next(&events), &mut canvas);
        assert!(!files.should_close());
        assert_eq!(canvas.tab_position(), 0);
        assert_eq!(files.confirm, Some(Action::Close));
        files.end();
    }

    #[test]
    fn imported_preset_must_not_change_another_tab() {
        let (mut files, mut canvas, events) = setup();
        let path = folder("preset-switch").join("test.ugutools");
        let wobble = ugu_core::ops::Wobble::classic(6.0);
        std::fs::write(&path, preset::write(canvas.tools(), wobble)).unwrap();
        files.handle(
            FileEvent::Picked(Purpose::ImportTools(canvas.generation()), Some(path)),
            &mut canvas,
        );
        let answer = next(&events);
        let original = canvas.generation();
        canvas.open_tab(Document::new([16, 16]), true).unwrap();
        assert_ne!(canvas.generation(), original);
        let before = canvas.session().document().wobble;
        assert_ne!(before, wobble);
        files.handle(answer, &mut canvas);
        assert_eq!(canvas.session().document().wobble, before);
    }

    #[test]
    fn stale_dialog_answer_for_another_tab_is_ignored() {
        let (mut files, mut canvas, _events) = setup();
        let dir = folder("stale-dialog");
        let first_gen = canvas.generation();
        canvas.open_tab(Document::new([16, 16]), true).unwrap();
        let second_gen = canvas.generation();
        assert_ne!(first_gen, second_gen);

        let path = dir.join("wrong-tab.ugurugu");
        files.handle(
            FileEvent::Picked(Purpose::SaveAs(first_gen), Some(path.clone())),
            &mut canvas,
        );
        assert!(!files.busy());
        assert_eq!(canvas.file().path, None);
        assert!(!path.exists());
        files.end();
    }

    #[test]
    fn closing_before_recovery_begun_still_removes_folder() {
        let dir = folder("early-end-recovery");
        let (mut files, _canvas, _events) = setup();
        files.start_recovery(Some(dir.clone()));
        let own = files.recovery.as_ref().unwrap().folder.clone();
        // End immediately without processing `FileEvent::RecoveryBegun`.
        files.end();
        assert!(!own.exists());
    }

    #[test]
    fn stale_recovery_write_completion_does_not_clear_newer_write() {
        let dir = folder("stale-recovery-write");
        let (mut files, mut canvas, _events) = setup();
        files.start_recovery(Some(dir));
        canvas.edit(Session::add_layer).unwrap();
        let generation = canvas.generation();
        files.write_recovery(&mut canvas, generation);
        files.write_recovery(&mut canvas, generation);
        assert_eq!(
            files.recovery.as_ref().unwrap().tabs[&generation].sequence,
            2
        );
        // Stale failure for sequence 1 must not wipe sequence 2's in-flight state.
        files.handle(
            FileEvent::RecoveryWritten(generation, 1, Err("disk hiccup".to_owned())),
            &mut canvas,
        );
        let tab = &files.recovery.as_ref().unwrap().tabs[&generation];
        assert!(tab.writing);
        assert!(tab.written.is_some());
        assert!(tab.failed.is_none());
        files.end();
    }
}

#[cfg(test)]
mod end_to_end;

#[cfg(test)]
mod recovering;

#[cfg(test)]
mod late;

/// Removes what a window killed while writing `path` left beside it.
pub fn remove_stale_temporaries(path: &Path) {
    let removed =
        ugu_platform::file::remove_stale_temporaries(ugu_io::save::others_temporaries(path));
    if removed > 0 {
        tracing::info!(removed, ?path, "temporary files of ended processes removed");
    }
}

/// Reads a document, imports a 2.2.13 project, or imports a PSD file.
fn open(path: &Path) -> Result<Opened, String> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("psd"))
    {
        use std::io::Read;
        let file = File::open(path).map_err(|error| error.to_string())?;
        let limit = ugu_io::psd::FILE_BYTES;
        let mut bytes = Vec::new();
        file.take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() as u64 > limit {
            return Err(format!("PSD file exceeds the {} MiB limit", limit >> 20));
        }
        let document = ugu_io::psd::import_psd(&bytes).map_err(|error| error.to_string())?;
        return Ok(Opened::Imported(Box::new(ugu_io::legacy::Imported {
            document,
            active: None,
        })));
    }
    let file = File::open(path).map_err(|error| error.to_string())?;
    match ugu_io::read::read_with(std::io::BufReader::new(file)) {
        Ok((document, id, layer)) => Ok(Opened::Document(Box::new(document), id, layer)),
        Err(ugu_io::read::ReadError::Legacy(ugu_io::read::Legacy::Json)) => {
            let file = File::open(path).map_err(|error| error.to_string())?;
            ugu_io::legacy::read(std::io::BufReader::new(file))
                .map(|imported| Opened::Imported(Box::new(imported)))
                .map_err(|error| legacy_error(&error))
        }
        Err(error) => Err(error.to_string()),
    }
}

/// What is said once `path` is exported from `document`: a JPEG, which has
/// no transparency, puts transparent areas on white.
/// What is said when `path` was exported, from a document whose background
/// was `opaque` or not.
fn exported(path: &Path, opaque: bool) -> String {
    let jpeg = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "jpg" | "jpeg"));
    let key = if jpeg && !opaque {
        "export-done-white"
    } else {
        "export-done"
    };
    tr_with(key, &args_path(path))
}

/// Why a 2.x project does not open, in the interface language.
fn legacy_error(error: &ugu_io::legacy::LegacyError) -> String {
    use ugu_io::legacy::{LegacyError, Refusal};
    let key = match error {
        LegacyError::Io(error) => return error.to_string(),
        LegacyError::Damaged(reason) => {
            tracing::info!(%reason, "a 2.x project did not import");
            "legacy-damaged"
        }
        LegacyError::Older(_) => "legacy-older",
        LegacyError::Newer(_) => "legacy-newer",
        LegacyError::TooLarge(_) | LegacyError::Refused(Refusal::TooMuchData) => "legacy-too-much",
        LegacyError::Refused(Refusal::ProceduralFill) => "legacy-procedural-fill",
        LegacyError::Refused(Refusal::CanvasChangeInMerge) => "legacy-merge-canvas",
        LegacyError::Refused(Refusal::LargeImage) => "legacy-large-image",
        LegacyError::Refused(Refusal::Color(color)) => {
            let mut args = fluent_bundle::FluentArgs::new();
            args.set("color", color.clone());
            return tr_with("legacy-color", &args);
        }
        LegacyError::Invalid(invalid) => {
            tracing::info!(%invalid, "a 2.x project did not import");
            "legacy-damaged"
        }
    };
    tr(key).to_owned()
}
