// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Sub View (reference image) dock panel: displays a reference image with
//! independent pan, zoom, and horizontal flip, and picks colors straight into
//! the drawing color on click, as in Clip Studio Paint's Sub View palette.

use std::path::PathBuf;

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};
use ugu_core::ops::Rgba8;
use ugu_platform::dialog::{Dialog, FileType};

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
    pending: Option<std::sync::mpsc::Receiver<LoadResult>>,
    failure: Option<Failure>,
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Dialog,
    Read(PathBuf),
    Decode(PathBuf),
    TooLarge(PathBuf),
    Worker,
}

type LoadResult = Result<Option<Loaded>, Failure>;

fn load(chosen: Result<Option<PathBuf>, impl std::fmt::Display>) -> LoadResult {
    let Some(path) = chosen.map_err(|error| {
        tracing::warn!(%error,"Sub View file dialog failed");
        Failure::Dialog
    })?
    else {
        return Ok(None);
    };
    let file = std::fs::File::open(&path).map_err(|error| {
        tracing::warn!(%error,"Sub View image could not be opened");
        Failure::Read(path.clone())
    })?;
    let (size, rgba) =
        ugu_io::import::read_rgba(std::io::BufReader::new(file)).map_err(|error| {
            tracing::warn!(%error,"Sub View image could not be decoded");
            match error {
                ugu_io::import::ImportError::TooLarge => Failure::TooLarge(path),
                _ => Failure::Decode(path),
            }
        })?;
    Ok(Some(Loaded { size, rgba }))
}

struct Loaded {
    size: [u32; 2],
    rgba: Vec<u8>,
}

impl SubView {
    pub fn forget_textures(&mut self) {
        self.texture = None;
    }

    fn accept(&mut self, result: LoadResult) {
        self.failure = None;
        match result {
            Ok(Some(image)) => {
                self.image = Some(image);
                self.texture = None;
                self.zoom = 1.;
                self.offset = Vec2::ZERO;
                self.flipped = false;
            }
            Ok(None) => {}
            Err(failure) => self.failure = Some(failure),
        }
    }

    fn poll(&mut self) {
        use std::sync::mpsc::TryRecvError;
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Err(Failure::Worker),
            };
            self.pending = None;
            self.accept(result);
        }
    }

    pub fn show(&mut self, ui: &mut Ui, canvas: &mut Canvas) {
        self.poll();
        if self.texture.is_none()
            && let Some(loaded) = &self.image
        {
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [loaded.size[0] as usize, loaded.size[1] as usize],
                &loaded.rgba,
            );
            self.texture = Some(ui.ctx().load_texture(
                "subview-image",
                color_image,
                egui::TextureOptions::LINEAR,
            ));
        }

        // Toolbar row.
        ui.horizontal(|ui| {
            let busy = self.pending.is_some();
            if widgets::button(ui, tr("subview-load"), widgets::Emphasis::Secondary, !busy)
                .clicked()
            {
                let (tx, rx) = std::sync::mpsc::channel();
                self.pending = Some(rx);
                let filter = FileType {
                    name: tr("type-image"),
                    extensions: &["png", "jpg", "jpeg", "webp"],
                };
                self.failure = None;
                let ctx = ui.ctx().clone();
                std::thread::spawn(move || {
                    let result = load(ugu_platform::dialog::pick(0, &Dialog::Open(filter)));
                    let _ = tx.send(result);
                    ctx.request_repaint();
                });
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
                }
            }
        });
        ui.add_space(theme::space::XS);

        if let Some(error) = &self.failure {
            let (message, path) = match error {
                Failure::Dialog => (tr("dialog-failed"), None),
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
            let mut u = ((pos.x - img_rect.left()) / img_rect.width()).clamp(0.0, 0.9999);
            if self.flipped {
                u = 1.0 - u;
            }
            let v = ((pos.y - img_rect.top()) / img_rect.height()).clamp(0.0, 0.9999);
            let px = (u * iw) as usize;
            let py = (v * ih) as usize;
            let idx = (py * loaded.size[0] as usize + px) * 4;
            if let Some(ch) = loaded.rgba.get(idx..idx + 4) {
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

    #[test]
    fn image_load_errors_retain_the_previous_reference_and_view() {
        let open = |path| load(Ok::<_, String>(Some(path)));
        let mut view = SubView::default();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        view.accept(open(dir.join("../../resources/icons/Ugurugu.png")));
        assert!(view.failure.is_none());
        let size = view.image.as_ref().unwrap().size;
        view.flipped = true;
        view.zoom = 2.;
        view.offset = vec2(30., 45.);
        let missing = dir.join("missing-subview-image.png");
        view.accept(open(missing.clone()));
        assert_eq!(view.failure, Some(Failure::Read(missing)));
        let damaged = dir.join("Cargo.toml");
        view.accept(open(damaged.clone()));
        assert_eq!(view.failure, Some(Failure::Decode(damaged)));
        view.accept(load(Err("file dialog failed")));
        assert_eq!(view.failure, Some(Failure::Dialog));
        view.accept(load(Ok::<_, String>(None)));
        assert_eq!(view.failure, None);
        let (tx, rx) = std::sync::mpsc::channel();
        view.pending = Some(rx);
        drop(tx);
        view.poll();
        assert!(view.pending.is_none());
        assert_eq!(view.failure, Some(Failure::Worker));
        assert_eq!(view.image.as_ref().unwrap().size, size);
        assert!(view.flipped);
        assert_eq!((view.zoom, view.offset), (2., vec2(30., 45.)));
    }
}
