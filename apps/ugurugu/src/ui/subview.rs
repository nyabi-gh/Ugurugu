// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Sub View (reference image) dock panel: displays a reference image with
//! independent pan, zoom, and horizontal flip, and picks colors straight into
//! the drawing color on click, as in Clip Studio Paint's Sub View palette.

use crate::budget::ReferenceBytes;
use std::io::{Read, Seek};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use ugu_core::ops::Rgba8;

use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::icons::Glyph;
use crate::{theme, widgets};

#[derive(Default)]
pub struct SubView {
    /// Decoded straight RGBA pixels and dimensions.
    image: Option<Loaded>,
    texture: Option<egui::TextureHandle>,
    zoom: f32,
    offset: Vec2,
    flipped: bool,
    pending: Option<Pending>,
    failure: Option<Failure>,
    pub pick_requested: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Read(PathBuf),
    Decode(PathBuf),
    TooLarge(PathBuf),
    Worker,
}

type LoadResult = Result<Loaded, Failure>;

struct Pending {
    rx: std::sync::mpsc::Receiver<LoadResult>,
    cancelled: Arc<AtomicBool>,
}
impl Pending {
    fn new(rx: std::sync::mpsc::Receiver<LoadResult>) -> Self {
        Self {
            rx,
            cancelled: Arc::default(),
        }
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

// Decoders may retry Interrupted. Use a terminal error on cancellation.
struct Cancellable<R>(R, Arc<AtomicBool>);
impl<R> Cancellable<R> {
    fn check(&self) -> std::io::Result<()> {
        if self.1.load(Ordering::Relaxed) {
            Err(std::io::Error::other("reference load cancelled"))
        } else {
            Ok(())
        }
    }
}
impl<R: Read> Read for Cancellable<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.check()?;
        self.0.read(buf)
    }
}
impl<R: Seek> Seek for Cancellable<R> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.check()?;
        self.0.seek(pos)
    }
}

#[cfg(test)]
fn load(path: PathBuf, max_side: usize) -> LoadResult {
    decode(path, max_side, Arc::default())
}

fn decode(path: PathBuf, max_side: usize, cancelled: Arc<AtomicBool>) -> LoadResult {
    let file = std::fs::File::open(&path).map_err(|error| {
        tracing::warn!(%error,"Sub View image could not be opened");
        Failure::Read(path.clone())
    })?;
    let (size, rgba, reservation) = ugu_io::import::read_rgba_reserved(
        std::io::BufReader::new(Cancellable(file, cancelled.clone())),
        max_side,
        |bytes| {
            if cancelled.load(Ordering::Relaxed) {
                None
            } else {
                ReferenceBytes::reserve(bytes)
            }
        },
    )
    .map_err(|error| {
        if cancelled.load(Ordering::Relaxed) {
            return Failure::Worker;
        }
        tracing::warn!(%error, max_side, "Sub View image could not be decoded");
        match error {
            ugu_io::import::ImportError::TooLarge => Failure::TooLarge(path.clone()),
            _ => Failure::Decode(path.clone()),
        }
    })?;
    Ok(Loaded {
        path,
        size,
        rgba,
        _reservation: reservation.decoded(),
    })
}

struct Loaded {
    _reservation: ReferenceBytes,
    path: PathBuf,
    size: [u32; 2],
    rgba: Vec<u8>,
}

impl Loaded {
    fn texture(&self, ctx: &egui::Context) -> Result<egui::TextureHandle, Failure> {
        // The device may have changed while decoding or since the last upload.
        let limit = ctx.input(|input| input.max_texture_side);
        let size = self.size.map(|edge| edge as usize);
        if size.iter().any(|&edge| edge > limit) {
            return Err(Failure::TooLarge(self.path.clone()));
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &self.rgba);
        Ok(ctx.load_texture("subview-image", image, egui::TextureOptions::LINEAR))
    }
}

impl SubView {
    pub fn load_image(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (tx, rx) = std::sync::mpsc::channel();
        let pending = Pending::new(rx);
        let cancelled = pending.cancelled.clone();
        self.pending = Some(pending);
        self.failure = None;
        let ctx = ctx.clone();
        let max_side = ctx.input(|input| input.max_texture_side);
        let worker = std::thread::Builder::new()
            .name("subview".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(|| decode(path, max_side, cancelled))
                    .unwrap_or(Err(Failure::Worker));
                if tx.send(result).is_ok() {
                    ctx.request_repaint();
                }
            });
        if let Err(error) = worker {
            tracing::warn!(%error,"Sub View worker could not start");
            self.pending = None;
            self.failure = Some(Failure::Worker);
        }
    }

    pub fn forget_textures(&mut self) {
        self.texture = None;
    }

    fn accept(&mut self, result: LoadResult, ctx: &egui::Context) {
        self.failure = None;
        match result {
            Ok(image) => match image.texture(ctx) {
                Ok(texture) => {
                    self.image = Some(image);
                    self.texture = Some(texture);
                    self.zoom = 1.;
                    self.offset = Vec2::ZERO;
                    self.flipped = false;
                }
                Err(failure) => self.failure = Some(failure),
            },
            Err(failure) => self.failure = Some(failure),
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        use std::sync::mpsc::TryRecvError;
        if let Some(pending) = &self.pending {
            let result = match pending.rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(Failure::Worker),
            };
            self.pending = None;
            self.accept(result, ctx);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, canvas: &mut Canvas, dialog_open: bool) {
        self.poll(ui.ctx());

        // Toolbar row.
        ui.horizontal(|ui| {
            let busy = self.pending.is_some() || dialog_open;
            if widgets::button(ui, tr("subview-load"), widgets::Emphasis::Secondary, !busy)
                .clicked()
            {
                self.failure = None;
                self.pick_requested = true;
            }
            if self.image.is_some() {
                if widgets::icon_toggle(
                    ui,
                    Glyph::MirrorView,
                    16.0,
                    tr("view-mirror"),
                    tr("view-mirror"),
                    self.flipped,
                )
                .clicked()
                {
                    self.flipped = !self.flipped;
                }
                if widgets::icon_button(ui, Glyph::FitView, 16.0, tr("view-fit"), true).clicked() {
                    self.zoom = 1.0;
                    self.offset = Vec2::ZERO;
                }
                if widgets::icon_button(ui, Glyph::Delete, 16.0, tr("subview-clear"), true)
                    .clicked()
                {
                    self.image = None;
                    self.texture = None;
                    self.failure = None;
                    self.pending = None;
                }
            }
        });
        ui.add_space(theme::space::XS);

        let mut restore_error = None;
        if self.texture.is_none()
            && let Some(loaded) = &self.image
        {
            match loaded.texture(ui.ctx()) {
                Ok(texture) => self.texture = Some(texture),
                Err(failure) => restore_error = Some(failure),
            }
        }
        if let Some(error) = self.failure.as_ref().or(restore_error.as_ref()) {
            let (message, path) = match error {
                Failure::Read(path) => (tr("subview-read-failed"), Some(path)),
                Failure::Decode(path) => (tr("subview-decode-failed"), Some(path)),
                Failure::TooLarge(path) => (tr("subview-large"), Some(path)),
                Failure::Worker => (tr("subview-interrupted"), None),
            };
            if let Some(name) = path.and_then(|path| path.file_name()) {
                ui.strong(name.to_string_lossy());
            }
            ui.label(message);
        }

        let avail = ui.available_size();
        let viewport_h = (avail.y - 30.0).max(96.0);
        let (rect, response) =
            ui.allocate_exact_size(vec2(avail.x, viewport_h), Sense::click_and_drag());
        let [r, g, b, _] = theme::workspace();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, Color32::from_rgb(r, g, b));

        let (Some(loaded), Some(tex)) = (&self.image, &self.texture) else {
            let galley = painter.layout(
                tr("subview-empty").to_owned(),
                egui::FontId::proportional(theme::SMALL),
                theme::muted(),
                (rect.width() - 24.0).max(40.0),
            );
            painter.galley(rect.center() - galley.size() * 0.5, galley, theme::muted());
            return;
        };

        let [iw, ih] = [loaded.size[0] as f32, loaded.size[1] as f32];
        let fit = (rect.width() / iw.max(1.0)).min(rect.height() / ih.max(1.0));
        let scale = fit * self.zoom.clamp(0.25, 8.0);
        let shown = vec2(iw * scale, ih * scale);
        let center = rect.center() + self.offset;
        let img_rect = Rect::from_center_size(center, shown);
        let uv = if self.flipped {
            Rect::from_min_max(pos2(1.0, 0.0), pos2(0.0, 1.0))
        } else {
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
        };
        painter.image(tex.id(), img_rect, uv, Color32::WHITE);

        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let factor = (1.0_f32 + scroll * 0.002).clamp(0.5, 2.0);
                self.zoom = (self.zoom * factor).clamp(0.25, 8.0);
            }
        }
        if response.dragged() {
            self.offset += response.drag_delta();
        } else if response.clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && img_rect.contains(pos)
        {
            // Rect::contains includes the right and bottom edges of the last pixel.
            let pixel =
                |fraction: f32, count: usize| ((fraction * count as f32) as usize).min(count - 1);
            let [width, height] = loaded.size.map(|edge| edge as usize);
            let x = pixel((pos.x - img_rect.left()) / img_rect.width(), width);
            let y = pixel((pos.y - img_rect.top()) / img_rect.height(), height);
            let x = if self.flipped { width - 1 - x } else { x };
            let idx = (y * width + x) * 4;
            let ch = &loaded.rgba[idx..idx + 4];
            if ch[3] != 0 {
                canvas
                    .tools_mut()
                    .choose_color(Rgba8([ch[0], ch[1], ch[2], 255]));
            }
        }
        response.on_hover_text(tr("subview-pick-tip"));

        ui.add_space(theme::space::XS);
        let mut pct = self.zoom * 100.0;
        let bar = widgets::ValueBar {
            label: tr("subview-zoom"),
            name: tr("subview-zoom"),
            suffix: "%",
            decimals: 0,
            scale: widgets::Scale::Ratio,
        };
        if bar.show(ui, &mut pct, 25.0..=800.0).changed() {
            self.zoom = (pct / 100.0).clamp(0.25, 8.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};
    use ugu_core::document::Document;

    fn frame(
        ctx: &egui::Context,
        view: &mut SubView,
        canvas: &mut Canvas,
        max_texture_side: Option<usize>,
        events: Vec<Event>,
    ) -> egui::FullOutput {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600., 440.))),
            max_texture_side,
            events,
            ..RawInput::default()
        };
        let mut output = ctx.run_ui(input, |ui| view.show(ui, canvas, false));
        output.textures_delta.clear();
        output
    }

    fn queue_image(view: &mut SubView, width: u32, height: u32, max_side: usize) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "ugurugu-subview-{}-{width}x{height}.png",
            std::process::id()
        ));
        image::RgbaImage::new(width, height).save(&path).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        view.pending = Some(Pending::new(rx));
        tx.send(load(path.clone(), max_side)).unwrap();
        std::fs::remove_file(&path).unwrap();
        path
    }

    #[test]
    fn oversized_replacement_keeps_the_drawn_reference_and_explains_the_failure() {
        for (limit, edge) in [(None, 2048), (Some(8192), 8192)] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut canvas = Canvas::new(Document::new([8, 8]), |_| {});
            let mut view = SubView::default();
            queue_image(&mut view, edge, 1, edge as usize);
            frame(&ctx, &mut view, &mut canvas, limit, vec![]);
            let id = view.texture.as_ref().unwrap().id();
            view.flipped = true;
            view.zoom = 2.;
            view.offset = vec2(30., 45.);
            for (w, h, decode_limit) in [(edge + 1, 1, edge as usize), (1, edge + 1, 16384)] {
                let path = queue_image(&mut view, w, h, decode_limit);
                let output = frame(&ctx, &mut view, &mut canvas, limit, vec![]);
                assert_eq!(view.failure, Some(Failure::TooLarge(path)));
                assert_eq!(view.image.as_ref().unwrap().size, [edge, 1]);
                assert!(output.shapes.iter().any(|s| s.shape.texture_id() == id));
                assert!(view.flipped);
                assert_eq!((view.zoom, view.offset), (2., vec2(30., 45.)));
                let tree = output.platform_output.accesskit_update.unwrap();
                assert!(
                    tree.nodes
                        .iter()
                        .any(|(_, n)| n.value() == Some(tr("subview-large")))
                );
            }
        }
    }

    #[test]
    fn losing_a_device_rechecks_the_limit_before_reupload() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([8, 8]), |_| {});
        let mut view = SubView::default();
        queue_image(&mut view, 4096, 1, 8192);
        frame(&ctx, &mut view, &mut canvas, Some(8192), vec![]);
        assert!(view.texture.is_some());
        view.forget_textures();
        let output = frame(&ctx, &mut view, &mut canvas, Some(2048), vec![]);
        let tree = output.platform_output.accesskit_update.unwrap();
        assert!(
            tree.nodes
                .iter()
                .any(|(_, n)| n.value() == Some(tr("subview-large")))
        );
        assert!(view.texture.is_none());
        assert_eq!(view.image.as_ref().unwrap().size, [4096, 1]);
        frame(&ctx, &mut view, &mut canvas, Some(8192), vec![]);
        assert!(view.texture.is_some());
        assert!(view.failure.is_none());
    }

    #[test]
    fn picking_both_edges_in_both_rows_uses_the_displayed_pixel_even_when_flipped() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new(Document::new([8, 8]), |_| {});
        for size in [[2, 2], [1, 1]] {
            let mut view = SubView::default();
            let rgba = (0..size[0] * size[1])
                .flat_map(|i| [10 + i as u8, 40, 60, 128])
                .collect();
            view.accept(
                Ok(Loaded {
                    _reservation: ReferenceBytes::default(),
                    path: "pixels.png".into(),
                    size,
                    rgba,
                }),
                &ctx,
            );
            for flipped in [false, true] {
                view.flipped = flipped;
                let output = frame(&ctx, &mut view, &mut canvas, None, vec![]);
                let id = view.texture.as_ref().unwrap().id();
                let rect = output
                    .shapes
                    .iter()
                    .find(|s| s.shape.texture_id() == id)
                    .unwrap()
                    .shape
                    .visual_bounding_rect();
                for y in 0..size[1] {
                    for right in [false, true] {
                        let x = if right { rect.right() } else { rect.left() };
                        let pos = pos2(
                            x,
                            rect.top() + (y as f32 + 0.5) * rect.height() / size[1] as f32,
                        );
                        canvas.tools_mut().choose_color(Rgba8([0, 0, 0, 255]));
                        let press = |pressed| Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        };
                        for events in [
                            vec![Event::PointerMoved(pos)],
                            vec![press(true)],
                            vec![press(false)],
                        ] {
                            frame(&ctx, &mut view, &mut canvas, None, events);
                        }
                        let column = if right != flipped { size[0] - 1 } else { 0 };
                        let expected = 10 + (y * size[0] + column) as u8;
                        assert_eq!(
                            canvas.tools().color,
                            Rgba8([expected, 40, 60, 255]),
                            "{size:?} flipped={flipped} y={y} right={right}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn image_load_errors_retain_the_previous_reference_and_view() {
        let ctx = egui::Context::default();
        let open = |path| load(path, 2048);
        let mut view = SubView::default();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        view.accept(open(dir.join("../../resources/icons/Ugurugu.png")), &ctx);
        assert!(view.failure.is_none());
        let size = view.image.as_ref().unwrap().size;
        view.flipped = true;
        view.zoom = 2.;
        view.offset = vec2(30., 45.);
        let missing = dir.join("missing-subview-image.png");
        view.accept(open(missing.clone()), &ctx);
        assert_eq!(view.failure, Some(Failure::Read(missing)));
        let damaged = dir.join("Cargo.toml");
        view.accept(open(damaged.clone()), &ctx);
        assert_eq!(view.failure, Some(Failure::Decode(damaged)));
        let (tx, rx) = std::sync::mpsc::channel();
        view.pending = Some(Pending::new(rx));
        drop(tx);
        view.poll(&ctx);
        assert!(view.pending.is_none());
        assert_eq!(view.failure, Some(Failure::Worker));
        assert_eq!(view.image.as_ref().unwrap().size, size);
        assert!(view.flipped);
        assert_eq!((view.zoom, view.offset), (2., vec2(30., 45.)));
    }

    #[test]
    fn regression_replacing_or_closing_cancels_reference_reads() {
        let mut view = SubView::default();
        let pending = Pending::new(std::sync::mpsc::channel().1);
        let mut input = Cancellable(std::io::Cursor::new([1, 2, 3]), pending.cancelled.clone());
        view.pending = Some(pending);
        input.read_exact(&mut [0]).unwrap();
        view.pending = Some(Pending::new(std::sync::mpsc::channel().1));
        assert!(input.read_exact(&mut [0]).is_err());
        let flag = view.pending.as_ref().unwrap().cancelled.clone();
        drop(view);
        assert!(flag.load(Ordering::Relaxed));
        assert!(ReferenceBytes::reserve(usize::MAX).is_none());
    }

    #[test]
    fn clearing_subview_drops_pending_load_and_transparent_pixels_are_not_picked() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new(Document::new([16, 16]), |_| {});
        let mut view = SubView::default();
        let loaded = Loaded {
            _reservation: ReferenceBytes::default(),
            path: PathBuf::from("alpha.png"),
            size: [2, 1],
            // Left pixel transparent black; right pixel opaque green.
            rgba: vec![0, 0, 0, 0, 20, 200, 40, 255],
        };
        view.accept(Ok(loaded), &ctx);

        // Clicking a fully transparent pixel leaves the current drawing color unchanged.
        let before = Rgba8([180, 30, 50, 255]);
        canvas.tools_mut().choose_color(before);
        let out = frame(&ctx, &mut view, &mut canvas, None, Vec::new());
        let rect = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => {
                    Some(shape.shape.visual_bounding_rect())
                }
                _ => None,
            })
            .expect("image mesh");
        let left_px = pos2(rect.left() + rect.width() * 0.25, rect.center().y);
        let click = |pos| {
            vec![
                vec![Event::PointerMoved(pos)],
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                }],
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            ]
        };
        for events in click(left_px) {
            frame(&ctx, &mut view, &mut canvas, None, events);
        }
        assert_eq!(canvas.tools().color, before);

        // Queue an in-flight load, then click Clear; a late arrival must not repopulate.
        let (tx, rx) = std::sync::mpsc::channel();
        view.pending = Some(Pending::new(rx));
        ctx.enable_accesskit();
        let out = frame(&ctx, &mut view, &mut canvas, None, Vec::new());
        let clear_label = tr("subview-clear");
        let clear_rect = out
            .platform_output
            .accesskit_update
            .as_ref()
            .and_then(|u| {
                u.nodes.iter().find_map(|(_, node)| {
                    (node.label() == Some(clear_label)).then(|| node.bounds())
                })
            })
            .flatten()
            .expect("clear button");
        let clear_center = pos2(
            ((clear_rect.x0 + clear_rect.x1) * 0.5) as f32,
            ((clear_rect.y0 + clear_rect.y1) * 0.5) as f32,
        );
        for events in click(clear_center) {
            frame(&ctx, &mut view, &mut canvas, None, events);
        }
        assert!(view.image.is_none());
        assert!(view.pending.is_none());
        // Late send from the old background worker is discarded.
        assert!(
            tx.send(Ok(Loaded {
                _reservation: ReferenceBytes::default(),
                path: PathBuf::from("late.png"),
                size: [1, 1],
                rgba: vec![255, 0, 0, 255],
            }))
            .is_err()
        );
        view.poll(&ctx);
        assert!(view.image.is_none());
    }
}
