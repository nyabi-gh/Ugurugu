// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Renders on one worker thread, so the render thread keeps showing the
//! previous image and taking input while a frame is drawn, and renders never
//! compete with each other for the processor.
//!
//! Work goes in this order: what a wand or bucket click reads, the canvas
//! split for editing, playback frames (the one due first at the front),
//! export frames, then layer thumbnails. Only the newest click, split and
//! list of playback frames matter; anything waiting that they replace is
//! dropped. A render under way that is no longer wanted is stopped between
//! layers or rows. A click stops whatever is under way, as the user waits
//! for it. Exports and still-wanted splits and onion skins resume later.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

use ugu_core::document::{Document, LayerId};
use ugu_core::history::LayerRevisions;
use ugu_render::compose::Split;
use ugu_render::document::{DocumentRenderer, FULL_DETAIL, Purpose, scaled_size};
use ugu_render::plan::RenderPlan;
use ugu_render::stream::Held;
use vello_cpu::Pixmap;

use crate::budget::Budget;
use crate::canvas::OnionKey;

/// Which state of which open document a render shows. Revisions start
/// again with each document opened, so they alone could match a render of
/// the document before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Version {
    pub document: u64,
    pub revision: u64,
    /// Counts the poses dragged out but not yet keyed; 0 when none is.
    pub posed: u64,
}

/// What a split shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub version: Version,
    pub layer: LayerId,
    pub on_mask: bool,
    /// The frame within the cycle.
    pub frame: u32,
}

/// How playback frames are drawn: at 1/`shrink` of the canvas size, with
/// stroke samples spaced `detail`/16 as far apart as at full detail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub shrink: u32,
    pub detail: u32,
}

pub enum Rendered {
    Split {
        key: Key,
        split: Box<Split>,
        /// The split put together.
        display: Pixmap,
    },
    SplitFailed(Key),
    Frame {
        version: Version,
        frame: u32,
        preview: Preview,
        pixels: Arc<Pixmap>,
    },
    /// Layers' own pixels, small, each with the revision it shows; a
    /// render stopped for other work brings what it had.
    Thumbnails {
        document: u64,
        failed: Option<(LayerId, u64)>,
        thumbnails: Vec<(LayerId, u64, Pixmap)>,
    },
    Onion {
        key: OnionKey,
        pixels: Pixmap,
    },
    OnionFailed(OnionKey),
    /// What click `number` in `document` reads; `None` when it could not be drawn.
    Reference {
        document: u64,
        number: u64,
        pixels: Option<Pixmap>,
    },
}

/// Thumbnails fit in this many pixels, twice the layer list's size.
pub const THUMBNAIL: [u32; 2] = [96, 64];

/// A document state handed to the worker, with what its layers are made
/// from.
#[derive(Clone)]
pub struct Snapshot {
    pub document: Arc<Document>,
    pub layers: Arc<LayerRevisions>,
}

enum Job {
    Reference {
        document: u64,
        number: u64,
        snapshot: Snapshot,
        plan: RenderPlan,
        frame: i64,
    },
    Split(Key, Snapshot),
    Frame(Version, u32, Preview, Snapshot),
    Export {
        document: Arc<Document>,
        plan: RenderPlan,
        frame: i64,
        reply: Sender<Pixmap>,
    },
    Thumbnails(u64, Vec<(LayerId, u64)>, Arc<Document>),
    /// The frames, with whether each is before the one shown.
    Onion(OnionKey, Vec<(i64, bool)>, Snapshot),
}

/// What the worker is doing now.
#[derive(Clone, Copy, PartialEq)]
enum Running {
    Reference,
    Split,
    Onion,
    Frame(Version, u32, Preview),
    Export,
    Thumbnails,
}

#[derive(Default)]
struct Queue {
    reference: Option<Job>,
    split: Option<(Key, Snapshot)>,
    onion: Option<Job>,
    frames: VecDeque<(Version, u32, Preview, Snapshot)>,
    exports: VecDeque<Job>,
    /// The newest list of thumbnails wanted.
    thumbnails: Option<Job>,
    running: Option<Running>,
    // Tests can interrupt a particular job after dequeue and before drawing.
    #[cfg(test)]
    pause: Option<(Running, Sender<()>, std::sync::mpsc::Receiver<()>)>,
    /// Its tab has closed: only exports are drawn, while any are asked for.
    quit: bool,
    /// `Renders` that may still ask for exports.
    askers: usize,
    /// The thread has ended, so nothing asked of it is answered.
    ended: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// Set to stop the render under way.
    stop: Arc<AtomicBool>,
    /// What the layers' own surfaces may take, from `Budget`.
    surface_budget: AtomicUsize,
    /// What they took after the last render.
    surface_bytes: AtomicUsize,
}

/// Asks the worker for exports; cheap to clone. While one is held, the
/// worker outlives its tab, so an export of a tab closed meanwhile ends.
pub struct Renders {
    shared: Arc<Shared>,
}

impl Renders {
    fn new(shared: Arc<Shared>) -> Self {
        shared.queue.lock().expect("queue lock").askers += 1;
        Self { shared }
    }
}

impl Clone for Renders {
    fn clone(&self) -> Self {
        Self::new(self.shared.clone())
    }
}

impl Drop for Renders {
    fn drop(&mut self) {
        self.shared.queue.lock().expect("queue lock").askers -= 1;
        // A worker whose tab has closed may be waiting for the last one.
        self.shared.wake.notify_one();
    }
}

pub struct CacheWorker {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl CacheWorker {
    /// `done` receives each finished split and playback frame, on the
    /// worker thread.
    pub fn start(done: impl Fn(Rendered) + Send + 'static) -> std::io::Result<Self> {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            stop: Arc::new(AtomicBool::new(false)),
            surface_budget: AtomicUsize::new(Budget::now(0).surfaces),
            surface_bytes: AtomicUsize::new(0),
        });
        let worker = shared.clone();
        let threads = worker_threads();
        let thread = std::thread::Builder::new()
            .name("canvas cache".to_owned())
            .spawn(move || {
                let renderer_for = |worker: &Shared| {
                    let mut renderer = DocumentRenderer::new(threads);
                    renderer.set_stop(worker.stop.clone());
                    renderer
                };
                let mut renderer = renderer_for(&worker);
                let mut onion = Vec::new();
                while let Some(job) = next_with_idle(&worker, || {
                    renderer.release_scratch();
                    onion.clear();
                }) {
                    renderer.set_surface_budget(worker.surface_budget.load(Ordering::Relaxed));
                    // A panic is not an interruption. Release the caller's
                    // pending request without retrying the same broken job.
                    let failure = match &job {
                        Job::Reference {
                            document, number, ..
                        } => Some(Rendered::Reference {
                            document: *document,
                            number: *number,
                            pixels: None,
                        }),
                        Job::Split(key, _) => Some(Rendered::SplitFailed(*key)),
                        Job::Onion(key, ..) => Some(Rendered::OnionFailed(*key)),
                        _ => None,
                    };
                    let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        run(&mut renderer, &mut onion, job, &done)
                    }))
                    .unwrap_or_else(|_| {
                        renderer = renderer_for(&worker);
                        if let Some(failure) = failure {
                            done(failure);
                        }
                        None
                    });
                    worker
                        .surface_bytes
                        .store(renderer.surface_bytes(), Ordering::Relaxed);
                    let mut queue = worker.queue.lock().expect("queue lock");
                    queue.running = None;
                    // A newer request wins. Exports still have a waiting
                    // caller even when their tab has closed.
                    match again {
                        Some(Job::Split(key, snapshot)) if !queue.quit && queue.split.is_none() => {
                            queue.split = Some((key, snapshot));
                        }
                        Some(job @ Job::Onion(..)) if !queue.quit && queue.onion.is_none() => {
                            queue.onion = Some(job);
                        }
                        Some(job @ Job::Export { .. }) => queue.exports.push_front(job),
                        _ => {}
                    }
                }
                worker.queue.lock().expect("queue lock").ended = true;
            })?;
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    pub fn renders(&self) -> Renders {
        Renders::new(self.shared.clone())
    }

    /// Lets the layers' own surfaces take `bytes` from the next render on.
    pub fn set_surface_budget(&self, bytes: usize) {
        self.shared.surface_budget.store(bytes, Ordering::Relaxed);
    }

    /// What the layers' own surfaces took after the last render.
    pub fn surface_bytes(&self) -> usize {
        self.shared.surface_bytes.load(Ordering::Relaxed)
    }

    pub fn request(&self, key: Key, snapshot: Snapshot) {
        self.shared.request(key, snapshot);
    }

    /// Replaces the playback frames waiting to be rendered, the first due
    /// first, drawn as `preview` says. Layers that do not move are drawn
    /// once for all of them.
    pub fn request_frames(
        &self,
        version: Version,
        frames: &[u32],
        snapshot: &Snapshot,
        preview: Preview,
    ) {
        self.shared
            .request_frames(version, frames, snapshot, preview);
    }

    /// Draws what click `number` reads, `plan` on `frame` of `snapshot`,
    /// before anything else: what is under way stops, and a click waiting
    /// is replaced. Answered as `Rendered::Reference`.
    pub fn request_reference(
        &self,
        document: u64,
        number: u64,
        snapshot: Snapshot,
        plan: RenderPlan,
        frame: i64,
    ) {
        self.shared.request_reference(Job::Reference {
            document,
            number,
            snapshot,
            plan,
            frame,
        });
    }

    /// Drops the playback frames waiting, and stops the one under way.
    pub fn drop_frames(&self) {
        self.shared.drop_frames();
    }

    /// Replaces the onion skin waiting to be drawn: the key's folder alone
    /// on `frames`, each with whether it is before the frame shown.
    pub fn request_onion(&self, key: OnionKey, frames: Vec<(i64, bool)>, snapshot: Snapshot) {
        let shared = &self.shared;
        let mut queue = shared.queue.lock().expect("queue lock");
        queue.onion = Some(Job::Onion(key, frames, snapshot));
        shared.wake.notify_one();
    }

    /// Replaces the thumbnails waiting to be drawn: `layers` of `document`
    /// with the revisions they are wanted at.
    pub fn request_thumbnails(
        &self,
        generation: u64,
        layers: Vec<(LayerId, u64)>,
        document: Arc<Document>,
    ) {
        let shared = &self.shared;
        let mut queue = shared.queue.lock().expect("queue lock");
        queue.thumbnails = Some(Job::Thumbnails(generation, layers, document));
        shared.wake.notify_one();
    }
}

impl Shared {
    fn request_reference(&self, job: Job) {
        let mut queue = self.queue.lock().expect("queue lock");
        queue.reference = Some(job);
        if queue.running.is_some() {
            self.stop.store(true, Ordering::Relaxed);
        }
        self.wake.notify_one();
    }

    fn drop_frames(&self) {
        let mut queue = self.queue.lock().expect("queue lock");
        queue.frames.clear();
        if matches!(queue.running, Some(Running::Frame(..))) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn request(&self, key: Key, snapshot: Snapshot) {
        let mut queue = self.queue.lock().expect("queue lock");
        queue.split = Some((key, snapshot));
        // Editing comes first: whatever is under way is no longer wanted
        // now, or waits. Only what a click reads goes before it.
        if queue
            .running
            .is_some_and(|running| running != Running::Reference)
        {
            self.stop.store(true, Ordering::Relaxed);
        }
        self.wake.notify_one();
    }

    fn request_frames(
        &self,
        version: Version,
        frames: &[u32],
        snapshot: &Snapshot,
        preview: Preview,
    ) {
        let mut queue = self.queue.lock().expect("queue lock");
        queue.frames = frames
            .iter()
            .map(|&frame| (version, frame, preview, snapshot.clone()))
            .collect();
        if let Some(Running::Frame(running, frame, running_preview)) = queue.running
            && !(running == version && running_preview == preview && frames.contains(&frame))
        {
            self.stop.store(true, Ordering::Relaxed);
        }
        self.wake.notify_one();
    }
}

impl Renders {
    /// Renders `frame` of `document` for export, after the canvas's own
    /// work; waits for it. `None` when the worker has stopped.
    pub fn export(&self, document: Arc<Document>, frame: i64) -> Option<Pixmap> {
        let plan = RenderPlan::new(&document, Purpose::Export, frame);
        self.render(document, plan, frame)
    }

    /// Renders `frame` of `document` as `plan` says, after the canvas's own
    /// work; waits for it. `None` when the worker has stopped.
    pub fn render(&self, document: Arc<Document>, plan: RenderPlan, frame: i64) -> Option<Pixmap> {
        let (reply, answer) = channel();
        let shared = &self.shared;
        let mut queue = shared.queue.lock().expect("queue lock");
        if queue.ended {
            return None;
        }
        queue.exports.push_back(Job::Export {
            document,
            plan,
            frame,
            reply,
        });
        drop(queue);
        shared.wake.notify_one();
        answer.recv().ok()
    }
}

/// The next job by priority, marked as running; `None` once the tab has
/// closed and no export is or can still be asked for.
#[cfg(test)]
fn next(shared: &Shared) -> Option<Job> {
    next_with_idle(shared, || {})
}

fn next_with_idle(shared: &Shared, on_idle: impl FnOnce()) -> Option<Job> {
    // A gap between successive pointer events should not evict decoded
    // images. Release scratch once per idle period, outside the queue lock.
    let deadline = Instant::now() + std::time::Duration::from_secs(2);
    let mut release = Some(on_idle);
    let mut queue = shared.queue.lock().expect("queue lock");
    loop {
        if queue.quit {
            // Nothing shows them any more.
            queue.reference = None;
            queue.split = None;
            queue.onion = None;
            queue.frames.clear();
            queue.thumbnails = None;
            if queue.exports.is_empty() && queue.askers == 0 {
                return None;
            }
        }
        let job = if let Some(job) = queue.reference.take() {
            Some((Running::Reference, job))
        } else if let Some((key, snapshot)) = queue.split.take() {
            Some((Running::Split, Job::Split(key, snapshot)))
        } else if let Some(job) = queue.onion.take() {
            Some((Running::Onion, job))
        } else if let Some((version, frame, preview, snapshot)) = queue.frames.pop_front() {
            Some((
                Running::Frame(version, frame, preview),
                Job::Frame(version, frame, preview, snapshot),
            ))
        } else if let Some(job) = queue.exports.pop_front() {
            Some((Running::Export, job))
        } else {
            queue
                .thumbnails
                .take()
                .map(|job| (Running::Thumbnails, job))
        };
        if let Some((running, job)) = job {
            queue.running = Some(running);
            shared.stop.store(false, Ordering::Relaxed);
            #[cfg(test)]
            if queue.pause.as_ref().is_some_and(|p| p.0 == running) {
                let (_, started, resume) = queue.pause.take().unwrap();
                drop(queue);
                let _ = started.send(());
                let _ = resume.recv_timeout(std::time::Duration::from_secs(10));
            }
            return Some(job);
        }
        if release.is_none() {
            queue = shared.wake.wait(queue).expect("queue lock");
        } else if let Some(left) = deadline.checked_duration_since(Instant::now()) {
            queue = shared.wake.wait_timeout(queue, left).expect("queue lock").0;
        } else if let Some(cleanup) = release.take() {
            drop(queue);
            cleanup();
            queue = shared.queue.lock().expect("queue lock");
        }
    }
}

/// What one frame of an onion skin was drawn from: equal ones draw the same
/// pixels.
#[derive(PartialEq)]
struct OnionFrame {
    plan: RenderPlan,
    revisions: Vec<u64>,
    outlines: Vec<Option<ugu_core::ops::Outline>>,
    canvas: [u32; 2],
    frames: u32,
}

/// Runs `job`, drawing again only the onion skin frames not in `onion`;
/// returns interrupted work that may still be wanted.
fn run(
    renderer: &mut DocumentRenderer,
    onion: &mut Vec<(OnionFrame, Pixmap)>,
    job: Job,
    done: &impl Fn(Rendered),
) -> Option<Job> {
    let started = Instant::now();
    let ms = || started.elapsed().as_secs_f64() * 1000.0;
    renderer.set_detail(match &job {
        Job::Frame(_, _, preview, _) => preview.detail,
        _ => FULL_DETAIL,
    });
    match job {
        Job::Reference {
            document: generation,
            number,
            snapshot,
            plan,
            frame,
        } => {
            let document = &snapshot.document;
            let [width, height] = document.canvas.map(|edge| edge as u16);
            let mut pixels = Pixmap::new(width, height);
            // Stopped only by a newer click, which reads instead.
            if !renderer.render_plan(document, &plan, frame, Some(&snapshot.layers), &mut pixels) {
                tracing::debug!(ms = ms(), "reference stopped");
                return None;
            }
            tracing::debug!(ms = ms(), "reference rendered");
            done(Rendered::Reference {
                document: generation,
                number,
                pixels: Some(pixels),
            });
        }
        Job::Split(key, snapshot) => {
            let document = &snapshot.document;
            let [width, height] = document.canvas.map(|edge| edge as u16);
            let mut display = Pixmap::new(width, height);
            let frame = i64::from(key.frame);
            let plan = if key.on_mask {
                RenderPlan::editing_mask(document, key.layer, frame)
            } else {
                RenderPlan::new(document, Purpose::Display, frame)
            }
            .without_wobble();
            let Some(split) = renderer.split_plan(
                document,
                key.layer,
                plan,
                Some(&snapshot.layers),
                &mut display,
            ) else {
                tracing::debug!(ms = ms(), "canvas split stopped");
                return Some(Job::Split(key, snapshot));
            };
            let held: usize = split
                .sources
                .iter()
                .map(|source| match source {
                    Held::Tiles(surface) => surface.bytes(),
                    Held::Whole(pixmap) => pixmap.data().len() * 4,
                })
                .sum();
            tracing::debug!(
                ms = ms(),
                revision = key.version.revision,
                held_mib = held >> 20,
                surfaces_mib = renderer.surface_bytes() >> 20,
                "canvas split rendered"
            );
            done(Rendered::Split {
                key,
                split: Box::new(split),
                display,
            });
        }
        Job::Frame(version, frame, preview, snapshot) => {
            let document = &snapshot.document;
            let [width, height] =
                scaled_size(document.canvas, preview.shrink).map(|edge| edge as u16);
            let mut pixels = Pixmap::new(width, height);
            let plan = RenderPlan::new(document, Purpose::Display, i64::from(frame));
            let finished = renderer.render_scaled(
                document,
                &plan,
                i64::from(frame),
                Some(&snapshot.layers),
                preview.shrink,
                &mut pixels,
            );
            if !finished {
                tracing::debug!(ms = ms(), frame, "playback frame stopped");
                return None;
            }
            tracing::debug!(ms = ms(), frame, "playback frame rendered");
            done(Rendered::Frame {
                version,
                frame,
                preview,
                pixels: Arc::new(pixels),
            });
        }
        Job::Export {
            document,
            plan,
            frame,
            reply,
        } => {
            let [width, height] = document.canvas.map(|edge| edge as u16);
            let mut pixels = Pixmap::new(width, height);
            if !renderer.render_plan(&document, &plan, frame, None, &mut pixels) {
                tracing::debug!(ms = ms(), "export frame stopped");
                return Some(Job::Export {
                    document,
                    plan,
                    frame,
                    reply,
                });
            }
            tracing::debug!(ms = ms(), "export frame rendered");
            let _ = reply.send(pixels);
        }
        Job::Onion(key, frames, snapshot) => {
            let document = &snapshot.document;
            let mut kept = std::mem::take(onion);
            let mut drawn = 0;
            for (frame, _) in &frames {
                let plan = RenderPlan::alone(document, key.folder, *frame).without_wobble();
                let wanted = OnionFrame {
                    revisions: plan
                        .layers
                        .iter()
                        .chain(&plan.masks)
                        .map(|(id, _)| snapshot.layers.of(*id))
                        .collect(),
                    outlines: plan
                        .layers
                        .iter()
                        .map(|(id, _)| match &document.layer(*id)?.kind {
                            ugu_core::document::LayerKind::Paint(p) => p.outline,
                            _ => None,
                        })
                        .collect(),
                    plan,
                    canvas: document.canvas,
                    frames: document.frames,
                };
                if let Some(at) = kept.iter().position(|(was, _)| *was == wanted) {
                    onion.push(kept.swap_remove(at));
                    continue;
                }
                let Some(pixels) = renderer.render_isolated(document, &wanted.plan) else {
                    tracing::debug!(ms = ms(), "onion skin stopped");
                    onion.extend(kept);
                    return Some(Job::Onion(key, frames, snapshot));
                };
                drawn += 1;
                onion.push((wanted, pixels));
            }
            let tinted: Vec<_> = onion
                .iter()
                .zip(&frames)
                .map(|((_, pixels), (_, before))| (pixels, *before))
                .collect();
            let pixels = crate::canvas::tint_onion(&tinted, document.canvas, key.settings.opacity);
            tracing::debug!(ms = ms(), drawn, "onion skin rendered");
            done(Rendered::Onion { key, pixels });
        }
        Job::Thumbnails(generation, layers, document) => {
            let mut thumbnails = Vec::new();
            for (id, revision) in layers {
                if renderer.is_stopped() {
                    break;
                }
                // Return completed layers and identify the failed revision
                // before the outer handler replaces the damaged renderer.
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    renderer.thumbnail(&document, id, THUMBNAIL)
                })) {
                    Ok(Some(pixels)) => thumbnails.push((id, revision, pixels)),
                    Ok(None) => {}
                    Err(error) => {
                        done(Rendered::Thumbnails {
                            document: generation,
                            thumbnails,
                            failed: Some((id, revision)),
                        });
                        std::panic::resume_unwind(error);
                    }
                }
            }
            tracing::debug!(ms = ms(), count = thumbnails.len(), "thumbnails rendered");
            done(Rendered::Thumbnails {
                document: generation,
                failed: None,
                thumbnails,
            });
        }
    }
    None
}

impl Drop for CacheWorker {
    /// Stops what was drawn for the tab. An export still asking for frames
    /// keeps the thread, which then ends by itself after it.
    fn drop(&mut self) {
        let shared = &self.shared;
        let mut queue = shared.queue.lock().expect("queue lock");
        queue.quit = true;
        if queue.running != Some(Running::Export) {
            shared.stop.store(true, Ordering::Relaxed);
        }
        let exporting = queue.askers > 0;
        drop(queue);
        shared.wake.notify_one();
        if let Some(thread) = self.thread.take()
            && !exporting
        {
            let _ = thread.join();
        }
    }
}

/// How many threads a renderer off the render thread uses: all but one,
/// which is left for the render thread, as it takes input.
/// `UGU_WORKER_THREADS` sets the count, to measure as a smaller processor
/// would.
pub fn worker_threads() -> u16 {
    std::env::var("UGU_WORKER_THREADS")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map_or(1, |count| count.get().saturating_sub(1).max(1))
                .min(usize::from(u16::MAX)) as u16
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    impl CacheWorker {
        fn pause(&self, job: Running) -> (std::sync::mpsc::Receiver<()>, Sender<()>) {
            let (started, waiting) = channel();
            let (resume, paused) = channel();
            self.shared.queue.lock().unwrap().pause = Some((job, started, paused));
            (waiting, resume)
        }

        pub(crate) fn pause_split(&self) -> (std::sync::mpsc::Receiver<()>, Sender<()>) {
            self.pause(Running::Split)
        }
    }

    fn snapshot(document: Document) -> Snapshot {
        Snapshot {
            document: Arc::new(document),
            layers: Arc::new(LayerRevisions::default()),
        }
    }

    #[test]
    fn onion_skin_frames_drawn_before_are_kept_until_what_they_show_changes() {
        let mut session = ugu_session::Session::new(Document::new([16, 16]), false);
        session.make_animation_folder().unwrap();
        session.set_frame(1).unwrap();
        session.new_cel().unwrap();
        let folder = session.folder().unwrap();
        let key = OnionKey {
            version: Version {
                document: 0,
                revision: 0,
                posed: 0,
            },
            folder,
            frame: 1,
            settings: crate::canvas::OnionSettings::DEFAULT,
        };
        let frames = vec![(2, false), (0, true)];
        let snapshot = Snapshot {
            document: Arc::new(session.document().clone()),
            layers: Arc::new(session.layer_revisions().clone()),
        };
        let mut renderer = DocumentRenderer::new(1);
        let mut onion = Vec::new();
        let mut corner = |snapshot: Snapshot, onion: &mut Vec<(OnionFrame, Pixmap)>| {
            let (to_test, rendered) = std::sync::mpsc::channel();
            let job = Job::Onion(key, frames.clone(), snapshot);
            run(&mut renderer, onion, job, &move |done| {
                let _ = to_test.send(done);
            });
            let Ok(Rendered::Onion { pixels, .. }) = rendered.try_recv() else {
                panic!("an onion skin");
            };
            pixels.data_as_u8_slice()[3]
        };
        assert_eq!(corner(snapshot.clone(), &mut onion), 0);
        assert_eq!(onion.len(), 2);
        // Marked where nothing is drawn: a frame drawn again loses it.
        for (_, pixels) in &mut onion {
            pixels.data_as_u8_slice_mut()[..4].copy_from_slice(&[255; 4]);
        }
        assert_ne!(corner(snapshot.clone(), &mut onion), 0, "kept");
        let mut outlined = snapshot.clone();
        fn outline(layers: &mut [ugu_core::document::Layer]) {
            use ugu_core::document::LayerKind;
            for layer in layers {
                match &mut layer.kind {
                    LayerKind::Paint(p) => {
                        p.outline = Some(ugu_core::ops::Outline {
                            width: 3.,
                            color: ugu_core::ops::Rgba8([0, 0, 0, 255]),
                        })
                    }
                    LayerKind::Group(g) => outline(&mut g.children),
                    _ => {}
                }
            }
        }
        outline(&mut Arc::make_mut(&mut outlined.document).layers);
        assert_eq!(
            corner(outlined, &mut onion),
            0,
            "outline invalidates onion frames"
        );
        corner(snapshot.clone(), &mut onion);
        for (_, pixels) in &mut onion {
            pixels.data_as_u8_slice_mut()[..4].copy_from_slice(&[255; 4]);
        }
        let changed = Snapshot {
            layers: Arc::new(LayerRevisions::default()),
            ..snapshot
        };
        assert_eq!(corner(changed, &mut onion), 0, "drawn again");

        // A group mask has its own revision, separate from the cel pixels.
        let mut history = ugu_core::history::History::new(session.document().clone(), false);
        history
            .edit("mask", |doc| {
                ugu_core::command::create_layer_mask(doc, folder, false, None).unwrap()
            })
            .unwrap();
        let masked = |history: &ugu_core::history::History| Snapshot {
            document: Arc::new(history.document().clone()),
            layers: Arc::new(history.layer_revisions().clone()),
        };
        corner(masked(&history), &mut onion);
        for (_, pixels) in &mut onion {
            pixels.data_as_u8_slice_mut()[..4].fill(255);
        }
        assert_ne!(corner(masked(&history), &mut onion), 0);
        history
            .edit("mask pixels", |doc| {
                vec![
                    ugu_core::command::mask_op(doc, folder, ugu_core::ops::Op::AlphaLock(true))
                        .unwrap(),
                ]
            })
            .unwrap();
        assert_eq!(
            corner(masked(&history), &mut onion),
            0,
            "group mask invalidates onion frames"
        );
    }

    fn shared() -> Shared {
        Shared {
            queue: Mutex::new(Queue::default()),
            wake: Condvar::new(),
            stop: Arc::new(AtomicBool::new(false)),
            surface_budget: AtomicUsize::new(0),
            surface_bytes: AtomicUsize::new(0),
        }
    }

    /// Waits for `export` on a thread of its own, at most ten seconds.
    fn export_within(renders: &Renders, document: Document) -> Option<Option<Pixmap>> {
        let renders = renders.clone();
        let (answer, answered) = channel();
        std::thread::spawn(move || {
            let _ = answer.send(renders.export(Arc::new(document), 0));
        });
        answered
            .recv_timeout(std::time::Duration::from_secs(10))
            .ok()
    }

    fn panicking_document() -> Document {
        use ugu_core::document::LayerKind;
        use ugu_core::ops::{MaskId, Op, Rgba8};
        use ugu_core::store::Mask;

        // A mask no file or edit can hold any more: its pixels on either
        // side of i32::MAX made drawing it panic.
        let mut broken = Document::new([8, 8]);
        broken.store.masks.insert(
            MaskId(0),
            Mask {
                bounds: [i32::MAX - 3, 0, 8, 2],
                bits: vec![0b1000_0000, 0b0000_0001].into(),
            },
        );
        let LayerKind::Paint(paint) = &mut broken.layers[0].kind else {
            unreachable!()
        };
        paint.ops.push(Op::Fill {
            follow: None,
            pattern: None,
            coverage: MaskId(0),
            color: Rgba8([0, 0, 0, 255]),
            antialias: false,
            clip: None,
            behind: false,
        });
        broken
    }

    #[test]
    fn thumbnail_panic_answers_for_the_failing_revision() {
        let (done, rendered) = channel();
        let worker = CacheWorker::start(move |r| {
            let _ = done.send(r);
        })
        .unwrap();
        let broken = panicking_document();
        let id = broken.layers[0].id;
        worker.request_thumbnails(1, vec![(id, 7)], Arc::new(broken));
        let answer = || {
            rendered
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap()
        };
        assert!(matches!(
            answer(),
            Rendered::Thumbnails {
                document: 1,
                failed: Some((_, 7)),
                ..
            }
        ));
        worker.request_thumbnails(1, vec![(id, 8)], Arc::new(Document::new([8, 8])));
        assert!(matches!(
            answer(),
            Rendered::Thumbnails {
                document: 1,
                failed: None,
                ..
            }
        ));
    }

    #[test]
    fn a_panic_answers_the_original_request_and_does_not_retry_it() {
        use std::time::Duration;
        let (done, rendered) = channel();
        let worker = CacheWorker::start(move |r| {
            let _ = done.send(r);
        })
        .unwrap();
        let answer = || rendered.recv_timeout(Duration::from_secs(10)).unwrap();
        let state = snapshot(panicking_document());
        let version = Version {
            document: 42,
            revision: 1,
            posed: 0,
        };
        let split = Key {
            version,
            layer: LayerId(1),
            on_mask: false,
            frame: 0,
        };
        worker.request(split, state.clone());
        assert!(matches!(answer(), Rendered::SplitFailed(key) if key == split));

        let onion = OnionKey {
            version,
            folder: split.layer,
            frame: 0,
            settings: crate::canvas::OnionSettings::DEFAULT,
        };
        worker.request_onion(onion, vec![(1, false)], state.clone());
        assert!(matches!(answer(), Rendered::OnionFailed(key) if key == onion));

        let plan = RenderPlan::new(&state.document, Purpose::Reference, 0);
        worker.request_reference(version.document, 7, state, plan, 0);
        assert!(matches!(
            answer(),
            Rendered::Reference {
                document: 42,
                number: 7,
                pixels: None
            }
        ));

        worker.request(split, snapshot(Document::new([8, 8])));
        assert!(matches!(answer(), Rendered::Split { key, .. } if key == split));
    }

    #[test]
    fn an_export_whose_render_panics_gets_no_picture_and_the_next_one_does() {
        let worker = CacheWorker::start(|_| {}).unwrap();
        let renders = worker.renders();
        assert!(matches!(
            export_within(&renders, panicking_document()),
            Some(None)
        ));
        assert!(matches!(
            export_within(&renders, Document::new([8, 8])),
            Some(Some(_))
        ));
    }

    #[test]
    fn a_closed_tabs_worker_draws_what_an_export_asks_then_ends() {
        let worker = CacheWorker::start(|_| {}).unwrap();
        let shared = worker.shared.clone();
        let renders = worker.renders();
        drop(worker);
        for _ in 0..2 {
            assert!(matches!(
                export_within(&renders, Document::new([8, 8])),
                Some(Some(_))
            ));
        }
        drop(renders);
        let started = Instant::now();
        while !shared.queue.lock().unwrap().ended {
            assert!(started.elapsed().as_secs() < 10, "the worker ends");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_click_reads_before_anything_else_and_stops_what_is_under_way() {
        let shared = shared();
        let version = Version {
            document: 0,
            revision: 0,
            posed: 0,
        };
        let state = snapshot(Document::new([8, 8]));
        let key = Key {
            version,
            layer: LayerId(1),
            on_mask: false,
            frame: 0,
        };
        shared.queue.lock().unwrap().running = Some(Running::Frame(version, 2, full(1)));
        shared.request_frames(version, &[2, 3, 4], &state, full(1));
        let reference = |number| Job::Reference {
            document: version.document,
            number,
            snapshot: state.clone(),
            plan: RenderPlan::new(&state.document, Purpose::Reference, 0),
            frame: 0,
        };
        shared.request_reference(reference(1));
        assert!(shared.stop.swap(false, Ordering::Relaxed));
        // A split asked for while it reads waits; frames left behind go.
        shared.queue.lock().unwrap().running = Some(Running::Reference);
        shared.request(key, state.clone());
        assert!(!shared.stop.load(Ordering::Relaxed));
        shared.drop_frames();
        assert!(!shared.stop.load(Ordering::Relaxed));
        // Only the newest click is read.
        shared.request_reference(reference(2));
        assert!(shared.stop.swap(false, Ordering::Relaxed));
        assert!(matches!(
            next(&shared),
            Some(Job::Reference { number: 2, .. })
        ));
        assert!(matches!(next(&shared), Some(Job::Split(..))));
        assert!(shared.queue.lock().unwrap().frames.is_empty());
    }

    #[test]
    fn a_split_goes_before_frames_frames_before_exports_and_exports_before_thumbnails() {
        let shared = shared();
        let version = Version {
            document: 0,
            revision: 0,
            posed: 0,
        };
        let state = snapshot(Document::new([8, 8]));
        {
            let mut queue = shared.queue.lock().unwrap();
            let (reply, _) = channel();
            queue.thumbnails = Some(Job::Thumbnails(
                0,
                vec![(LayerId(1), 1)],
                state.document.clone(),
            ));
            queue.exports.push_back(Job::Export {
                document: state.document.clone(),
                plan: RenderPlan::new(&state.document, Purpose::Export, 0),
                frame: 0,
                reply,
            });
            queue.frames.push_back((version, 3, full(1), state.clone()));
            queue.split = Some((
                Key {
                    version,
                    layer: LayerId(1),
                    on_mask: false,
                    frame: 0,
                },
                state,
            ));
        }
        let order: Vec<_> = (0..4)
            .map(|_| match next(&shared).unwrap() {
                Job::Split(..) => "split",
                Job::Frame(..) => "frame",
                Job::Export { .. } => "export",
                Job::Thumbnails(..) => "thumbnails",
                Job::Onion(..) => "onion",
                Job::Reference { .. } => "reference",
            })
            .collect();
        assert_eq!(order, ["split", "frame", "export", "thumbnails"]);
    }

    fn full(shrink: u32) -> Preview {
        Preview {
            shrink,
            detail: FULL_DETAIL,
        }
    }

    #[test]
    fn a_stopped_onion_runs_again_unless_a_newer_one_is_waiting() {
        use std::time::Duration;
        let mut session = ugu_session::Session::new(Document::new([16, 16]), false);
        session.make_animation_folder().unwrap();
        let state = snapshot(session.document().clone());
        let key = OnionKey {
            version: Version {
                document: 1,
                revision: 0,
                posed: 0,
            },
            folder: session.folder().unwrap(),
            frame: 0,
            settings: crate::canvas::OnionSettings::DEFAULT,
        };
        for newer in [false, true] {
            let (done, rendered) = channel();
            let worker = CacheWorker::start(move |r| done.send(r).unwrap()).unwrap();
            let (started, resume) = worker.pause(Running::Onion);
            worker.request_onion(key, vec![(1, false)], state.clone());
            started.recv_timeout(Duration::from_secs(10)).unwrap();
            let split = Key {
                version: key.version,
                layer: key.folder,
                on_mask: false,
                frame: 0,
            };
            worker.request(split, state.clone());
            let expected = if newer {
                let next = OnionKey { frame: 1, ..key };
                worker.request_onion(next, vec![(0, true)], state.clone());
                next
            } else {
                key
            };
            resume.send(()).unwrap();
            assert!(matches!(
                rendered.recv_timeout(Duration::from_secs(10)),
                Ok(Rendered::Split { .. })
            ));
            assert!(
                matches!(rendered.recv_timeout(Duration::from_secs(10)), Ok(Rendered::Onion { key, .. }) if key == expected)
            );
        }
    }

    #[test]
    fn a_stopped_export_still_answers_when_its_tab_closes() {
        use std::time::Duration;
        let worker = CacheWorker::start(|_| {}).unwrap();
        let (started, resume) = worker.pause(Running::Export);
        let renders = worker.renders();
        let state = snapshot(Document::new([8, 8]));
        let document = state.document.clone();
        let (sent, answer) = channel();
        std::thread::spawn(move || sent.send(renders.export(document, 0)).unwrap());
        started.recv_timeout(Duration::from_secs(10)).unwrap();
        worker.request(
            Key {
                version: Version {
                    document: 0,
                    revision: 0,
                    posed: 0,
                },
                layer: LayerId(1),
                on_mask: false,
                frame: 0,
            },
            state,
        );
        drop(worker);
        resume.send(()).unwrap();
        assert!(
            answer
                .recv_timeout(Duration::from_secs(10))
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_new_split_stops_the_render_under_way() {
        let shared = shared();
        let state = snapshot(Document::new([8, 8]));
        let version = Version {
            document: 0,
            revision: 0,
            posed: 0,
        };
        shared.queue.lock().unwrap().running = Some(Running::Frame(version, 2, full(1)));
        // A list that still has the frame keeps it going; one without it, or
        // at another size or detail, stops it.
        shared.request_frames(version, &[2, 3], &state, full(1));
        assert!(!shared.stop.load(Ordering::Relaxed));
        shared.request_frames(version, &[2, 3], &state, full(2));
        assert!(shared.stop.load(Ordering::Relaxed));
        shared.stop.store(false, Ordering::Relaxed);
        let fewer = Preview {
            shrink: 1,
            detail: FULL_DETAIL * 2,
        };
        shared.request_frames(version, &[2, 3], &state, fewer);
        assert!(shared.stop.load(Ordering::Relaxed));
        shared.stop.store(false, Ordering::Relaxed);
        shared.request_frames(version, &[3], &state, full(1));
        assert!(shared.stop.load(Ordering::Relaxed));
        shared.stop.store(false, Ordering::Relaxed);
        let key = Key {
            version,
            layer: LayerId(1),
            on_mask: false,
            frame: 0,
        };
        shared.queue.lock().unwrap().running = Some(Running::Export);
        shared.request(key, state);
        assert!(shared.stop.load(Ordering::Relaxed));
    }
}
