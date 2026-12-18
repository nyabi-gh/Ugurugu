// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The brush and eraser presets in the tool settings, after 2.2.13's
//! `BrushPopoverPanel` and `EraserPopoverPanel`: category tabs and a card for
//! each preset, showing a stroke drawn with it. A brush card's stroke wobbles
//! only while the pointer is over it, so the panel draws nothing while idle.

use std::collections::HashMap;
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind, Vec2, pos2};
use ugu_core::brush::{BRUSHES, Category, ERASERS, Preset, PresetId};
use ugu_core::document::{Document, LayerKind};
use ugu_core::ops::{AssetId, Op, Rgba8, StrokeId, Wobble};
use ugu_core::store::{self, Asset, BrushEngine, Point, TipShape};
use ugu_render::document::{DocumentRenderer, Purpose};
use ugu_session::Tool;
use vello_cpu::Pixmap;

use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::{theme, widgets};

const CATEGORIES: [Category; 6] = [
    Category::Pen,
    Category::Marker,
    Category::Airbrush,
    Category::Spray,
    Category::Pixel,
    Category::Mine,
];
const PEN_TABS: &[Category] = &[Category::Pen, Category::Marker, Category::Pixel];
const AIRBRUSH_TABS: &[Category] = &[Category::Airbrush, Category::Spray, Category::Mine];

pub(super) fn airbrush_group(canvas: &Canvas) -> bool {
    AIRBRUSH_TABS.contains(&canvas.brushes().pen.preset.category)
}

/// 2.2.13's previews in points, and the space above them in their cards.
const BRUSH_PREVIEW: [f32; 2] = [116.0, 28.0];
const ERASER_PREVIEW: [f32; 2] = [70.0, 36.0];
/// Brush previews' frames, how far apart, and wobble.
const FRAMES: u32 = 6;
const FRAME_SECONDS: f64 = 0.12;
const PREVIEW_WOBBLE: f32 = 2.2;

fn category_name(category: Category) -> &'static str {
    match category {
        Category::Pen => tr("brush-pen"),
        Category::Marker => tr("brush-marker"),
        Category::Airbrush => tr("brush-airbrush"),
        Category::Spray => tr("brush-spray"),
        Category::Pixel => tr("brush-pixel"),
        Category::Mine => tr("brush-mine"),
    }
}

/// A preset as the panel shows it: the user's own with their name and tip.
struct Shown<'a> {
    preset: Preset,
    name: &'a str,
    tip: Option<(AssetId, &'a Asset)>,
}

impl<'a> Shown<'a> {
    fn builtin(preset: &Preset) -> Self {
        let PresetId::Builtin(id) = preset.id else {
            unreachable!("built-in presets have built-in ids");
        };
        Self {
            preset: *preset,
            name: tr(id),
            tip: None,
        }
    }

    fn mine(mine: &'a ugu_session::MyBrush) -> Self {
        Self {
            preset: mine.preset,
            name: &mine.name,
            tip: mine.preset.brush.tip_image().map(|id| (id, &mine.tip)),
        }
    }
}

/// A tip image and its angle and turning with the stroke, as bits.
type TipKey = (Option<AssetId>, Option<(u32, bool)>);

#[derive(Default)]
pub struct Presets {
    /// The brush category shown; `None` follows the current brush.
    category: Option<Category>,
    /// Preview frames by preset, its tip and frame, for `scale` pixels per
    /// point, pen pressure on or off and strokes in `ink`, the theme's text.
    /// The tip tells apart a brush of the user's from a later one given the
    /// id of one deleted, and shows its turn.
    previews: HashMap<(PresetId, TipKey, u32), egui::TextureHandle>,
    scale: f32,
    pressure: bool,
    ink: egui::Color32,
    renderer: Option<DocumentRenderer>,
    /// The name being typed for a brush of the user's, by its id.
    renaming: Option<(PresetId, String)>,
    /// A brush of the user's whose deletion waits for a second click.
    deleting: Option<PresetId>,
}

/// What the menu of a brush of the user's asked for.
enum Change {
    Rename(PresetId, String),
    Delete(PresetId),
}

impl Presets {
    pub fn forget_textures(&mut self) {
        self.previews.clear();
    }

    /// Shows the category of the current brush again, as after one is
    /// registered.
    pub fn follow_brush(&mut self) {
        self.category = None;
    }

    /// Leave the size control visible when the gallery would fill the dock.
    pub fn picker(&mut self, ui: &mut egui::Ui, canvas: &mut Canvas, tool: Tool) {
        const GALLERY_AND_SIZE: f32 = 280.0;
        if ui.clip_rect().height() >= GALLERY_AND_SIZE {
            self.show(ui, canvas, tool);
            return;
        }
        let id = canvas.brushes().get(tool).preset.id;
        let name = match id {
            PresetId::Builtin(key) => tr(key),
            PresetId::Mine(_) => canvas
                .tools()
                .mine
                .iter()
                .find(|brush| brush.preset.id == id)
                .map_or(tr("brush-mine"), |brush| brush.name.as_str()),
        };
        // CollapsingHeader extends to fit plain text, including user brush names.
        let width =
            (ui.available_width() - ui.spacing().indent - ui.spacing().button_padding.x).max(1.0);
        let label = egui::WidgetText::from(name).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            width,
            egui::TextStyle::Button,
        );
        let header = egui::CollapsingHeader::new(label.clone())
            .id_salt(("preset-picker", tool == Tool::Eraser))
            .show(ui, |ui| self.show(ui, canvas, tool));
        if label.elided {
            header.header_response.on_hover_text(label.text());
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, canvas: &mut Canvas, tool: Tool) {
        let scale = ui.ctx().pixels_per_point();
        let pressure = canvas.tools().uses_pressure;
        let ink = theme::text();
        if scale != self.scale || pressure != self.pressure || ink != self.ink {
            self.previews.clear();
            self.scale = scale;
            self.pressure = pressure;
            self.ink = ink;
        }
        let current = match tool {
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
            | Tool::Move
            | Tool::Symmetry
            | Tool::Blend => canvas.brushes().pen.preset,
            Tool::Eraser => canvas.brushes().eraser.preset,
        };
        let tools = canvas.tools();
        let presets: Vec<Shown> = match tool {
            // Pixel mode has the pixel ones alone, with no tabs.
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
                if canvas.session().pixel_mode() =>
            {
                BRUSHES
                    .iter()
                    .filter(|preset| preset.brush.engine == BrushEngine::Pixel)
                    .map(Shown::builtin)
                    .collect()
            }
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
            | Tool::Move
            | Tool::Symmetry
            | Tool::Blend => {
                // Shapes can use any outline brush. The two drawing buttons
                // each have their own gallery, even after a temporary switch.
                let categories = if tool != Tool::Pen {
                    &CATEGORIES[..]
                } else if airbrush_group(canvas) {
                    AIRBRUSH_TABS
                } else {
                    PEN_TABS
                };
                let shown = self
                    .category
                    .filter(|c| categories.contains(c))
                    .unwrap_or(current.category);
                // As many equal tabs a row as fit their names, so the tabs
                // never widen the panel.
                let gap = 2.0;
                let widest = categories
                    .iter()
                    .map(|&category| {
                        let font = egui::TextStyle::Button.resolve(ui.style());
                        ui.fonts_mut(|fonts| {
                            fonts
                                .layout_no_wrap(
                                    category_name(category).to_owned(),
                                    font,
                                    egui::Color32::WHITE,
                                )
                                .size()
                                .x
                        })
                    })
                    .fold(0.0, f32::max)
                    + ui.spacing().button_padding.x * 2.0;
                let available = ui.available_width();
                let columns = (((available - gap) / (widest + gap)).floor() as usize)
                    .clamp(1, categories.len());
                let tabs: Vec<_> = categories
                    .iter()
                    .map(|&category| (category, category_name(category)))
                    .collect();
                let mut picked = shown;
                if widgets::segmented(ui, &mut picked, &tabs, columns).changed() {
                    self.category = Some(picked);
                }
                if shown == Category::Mine {
                    tools.mine.iter().map(Shown::mine).collect()
                } else {
                    BRUSHES
                        .iter()
                        .filter(|preset| preset.category == shown)
                        .map(Shown::builtin)
                        .collect()
                }
            }
            Tool::Eraser => ERASERS
                .iter()
                .filter(|preset| {
                    !canvas.session().pixel_mode() || preset.brush.engine == BrushEngine::Pixel
                })
                .map(Shown::builtin)
                .collect(),
        };
        if presets.is_empty() {
            ui.label(egui::RichText::new(tr("brush-mine-empty")).color(theme::muted()));
            return;
        }
        let brush = tool != Tool::Eraser;
        let columns = if brush { 2 } else { 3 };
        let gap = 4.0;
        let width = (ui.available_width() - gap * (columns - 1) as f32) / columns as f32;
        let mut chosen = None;
        let mut change = None;
        egui::Grid::new(("presets", brush))
            .spacing([gap, gap])
            .show(ui, |ui| {
                for (index, shown) in presets.iter().enumerate() {
                    let selected = shown.preset.id == current.id;
                    let card = self.card(ui, shown, selected, width);
                    if card.clicked() {
                        chosen = Some(shown.preset);
                    }
                    if shown.preset.category == Category::Mine {
                        // A menu closed half way, by Escape or a click
                        // outside, opens again from the brush's name.
                        let (menu, asked) = widgets::context_menu(ui, &card);
                        if card.secondary_clicked() || asked {
                            self.renaming = None;
                            self.deleting = None;
                        }
                        // A menu closes on any click by default, which would
                        // take it away as its name field or delete button is
                        // pressed.
                        menu.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .show(|ui| {
                                change = change.take().or(self.mine_menu(ui, shown));
                            });
                    }
                    if (index + 1) % columns == 0 {
                        ui.end_row();
                    }
                }
            });
        if let Some(preset) = chosen {
            canvas.choose_preset(tool, preset);
        }
        match change {
            Some(Change::Rename(id, name)) => canvas.tools_mut().rename_mine(id, name),
            Some(Change::Delete(id)) => canvas.tools_mut().delete_mine(id),
            None => {}
        }
    }

    /// The menu of a brush of the user's: its name to change, and deleting
    /// it, which takes a second click.
    fn mine_menu(&mut self, ui: &mut egui::Ui, shown: &Shown) -> Option<Change> {
        let id = shown.preset.id;
        if self
            .renaming
            .as_ref()
            .is_none_or(|(renamed, _)| *renamed != id)
        {
            self.renaming = Some((id, shown.name.to_owned()));
        }
        let (_, name) = self.renaming.as_mut()?;
        ui.label(tr("brush-name"));
        let edit = ui.add(
            egui::TextEdit::singleline(name)
                .char_limit(ugu_core::document::limits::LAYER_NAME_CHARS)
                .desired_width(160.0),
        );
        let typed = name.trim().to_owned();
        let mut change = None;
        if edit.lost_focus() {
            // Escape gives up the name typed, as it does for a layer's.
            if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                self.renaming = None;
            } else if !typed.is_empty() && typed != shown.name {
                change = Some(Change::Rename(id, typed));
            }
        }
        ui.separator();
        if self.deleting == Some(id) {
            if ui.button(tr("brush-delete-confirm")).clicked() {
                self.deleting = None;
                self.renaming = None;
                ui.close();
                return Some(Change::Delete(id));
            }
        } else if ui.button(tr("brush-delete")).clicked() {
            self.deleting = Some(id);
        }
        change
    }

    fn card(
        &mut self,
        ui: &mut egui::Ui,
        shown: &Shown,
        selected: bool,
        width: f32,
    ) -> egui::Response {
        let eraser = is_eraser(&shown.preset);
        let ([preview_width, preview_height], top) = if eraser {
            (ERASER_PREVIEW, 5.0)
        } else {
            (BRUSH_PREVIEW, 3.0)
        };
        let height = top + preview_height + 3.0 + 16.0 + 3.0;
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let name = shown.name;
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, name)
        });
        let hovered = response.hovered();
        let frame = if hovered && !eraser {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(FRAME_SECONDS));
            let time = ui.ctx().input(|input| input.time);
            (time / FRAME_SECONDS) as u32 % FRAMES
        } else {
            0
        };
        let painter = ui.painter();
        let fill = if selected || hovered {
            theme::hover()
        } else {
            theme::base()
        };
        let edge = if selected || response.has_focus() {
            Stroke::new(1.5, theme::accent_ink())
        } else {
            Stroke::new(1.0, theme::border())
        };
        painter.rect(
            rect,
            CornerRadius::same(theme::radius::SURFACE),
            fill,
            edge,
            StrokeKind::Inside,
        );
        let texture = self.preview(ui.ctx(), &shown.preset, shown.tip, frame);
        let shown = Vec2::new(preview_width.min(width - 8.0), preview_height);
        let image = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + top + shown.y * 0.5),
            shown,
        );
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), image, uv, Color32::WHITE);
        let ink = if selected {
            theme::text()
        } else {
            theme::muted()
        };
        let font = FontId::proportional(theme::SMALL);
        let mut job = egui::text::LayoutJob::simple_singleline(name.to_owned(), font, ink);
        job.wrap.max_width = width - 12.0;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        let galley = painter.layout_job(job);
        let at = pos2(rect.center().x, rect.bottom() - 11.0);
        painter.galley(
            Align2::CENTER_CENTER.anchor_size(at, galley.size()).min,
            galley,
            ink,
        );
        response.on_hover_text(name)
    }

    /// `preset`'s stroke on `frame`, drawn once at the screen's scale;
    /// `tip` is the image its tip is, if it is one.
    fn preview(
        &mut self,
        ctx: &egui::Context,
        preset: &Preset,
        tip: Option<(AssetId, &Asset)>,
        frame: u32,
    ) -> egui::TextureHandle {
        let turn = match preset.brush.tip {
            TipShape::Image { angle, follow, .. } => Some((angle.to_bits(), follow)),
            TipShape::Round | TipShape::Square => None,
        };
        let key = (preset.id, (tip.map(|(id, _)| id), turn), frame);
        if let Some(texture) = self.previews.get(&key) {
            return texture.clone();
        }
        let scale = self.scale;
        let document = if is_eraser(preset) {
            eraser_preview(preset, scale)
        } else {
            brush_preview(preset, tip, scale, self.pressure)
        };
        let size = document.canvas;
        let mut pixmap = Pixmap::new(size[0] as u16, size[1] as u16);
        self.renderer
            .get_or_insert_with(|| DocumentRenderer::new(1))
            .render(&document, i64::from(frame), Purpose::Display, &mut pixmap);
        let image = egui::ColorImage::from_rgba_premultiplied(
            [size[0] as usize, size[1] as usize],
            pixmap.data_as_u8_slice(),
        );
        let texture = ctx.load_texture(
            format!("preset {} {frame}", preset.id),
            image,
            egui::TextureOptions::LINEAR,
        );
        self.previews.insert(key, texture.clone());
        texture
    }
}

fn is_eraser(preset: &Preset) -> bool {
    ERASERS.iter().any(|eraser| eraser.id == preset.id)
}

/// A preview document of `size` points at `scale` pixels per point.
fn preview_document(size: [f32; 2], scale: f32) -> Document {
    let mut document = Document::new(size.map(|edge| (edge * scale).round().max(1.0) as u32));
    document.background = Rgba8([0, 0, 0, 0]);
    document.frames = FRAMES;
    document.wobble = Wobble::classic(PREVIEW_WOBBLE);
    document
}

fn text_color(alpha: u8) -> Rgba8 {
    let [r, g, b, _] = theme::text().to_array();
    Rgba8([r, g, b, alpha])
}

fn seed(preset: &Preset) -> u64 {
    preset
        .id
        .key()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
        })
}

fn points(points: impl Iterator<Item = ([f32; 2], f32)>, scale: f32) -> Arc<[Point]> {
    points
        .map(|([x, y], pressure)| Point {
            x: x * scale,
            y: y * scale,
            pressure,
        })
        .collect()
}

fn with_ops(mut document: Document, ops: Vec<Op>) -> Document {
    if let LayerKind::Paint(paint) = &mut document.layers[0].kind {
        paint.ops = ops;
    }
    document
}

/// 2.2.13's brush preview: a gentle curve across the card, pressing
/// hardest in the middle when pen pressure is on, at most 14 points wide.
fn brush_preview(
    preset: &Preset,
    tip: Option<(AssetId, &Asset)>,
    scale: f32,
    pressure: bool,
) -> Document {
    let mut document = preview_document(BRUSH_PREVIEW, scale);
    let samples = 26;
    let curve = (0..samples).map(|index| {
        let t = index as f32 / (samples - 1) as f32;
        let wave = (t * std::f32::consts::PI * 1.5).sin() * 4.0;
        let at = [
            10.0 + t * (BRUSH_PREVIEW[0] - 20.0),
            BRUSH_PREVIEW[1] * 0.5 - wave,
        ];
        let pressed = if pressure {
            0.2 + 0.8 * (t * std::f32::consts::PI).sin()
        } else {
            1.0
        };
        (at, pressed)
    });
    let stroke = store::Stroke {
        pattern: None,
        points: points(curve, scale),
        color: text_color(255),
        width: preset.size.min(14.0) * scale,
        brush: preset.brush,
        seed: seed(preset),
    };
    document.store.strokes.insert(StrokeId(0), stroke);
    if let Some((id, asset)) = tip {
        document.store.assets.insert(id, asset.clone());
    }
    with_ops(
        document,
        vec![Op::Paint {
            stroke: StrokeId(0),
            clip: None,
        }],
    )
}

/// 2.2.13's eraser preview: a band rubbed out along a short diagonal.
fn eraser_preview(preset: &Preset, scale: f32) -> Document {
    let mut document = preview_document(ERASER_PREVIEW, scale);
    let band = store::Stroke {
        pattern: None,
        points: points([([4.0, 18.0], 1.0), ([66.0, 18.0], 1.0)].into_iter(), scale),
        color: text_color(255),
        width: 20.0 * scale,
        brush: store::Brush {
            size_dynamics: 0.0,
            antialias: true,
            ..store::Brush::DEFAULT
        },
        seed: 0,
    };
    let samples = 18;
    let diagonal = (0..samples).map(|index| {
        let t = index as f32 / (samples - 1) as f32;
        ([26.0 + t * 18.0, 4.0 + t * 28.0], 1.0)
    });
    let rub = store::Stroke {
        pattern: None,
        points: points(diagonal, scale),
        color: Rgba8([0, 0, 0, 255]),
        width: 16.0 * scale,
        brush: preset.brush,
        seed: seed(preset),
    };
    document.store.strokes.insert(StrokeId(0), band);
    document.store.strokes.insert(StrokeId(1), rub);
    with_ops(
        document,
        vec![
            Op::Paint {
                stroke: StrokeId(0),
                clip: None,
            },
            Op::Erase {
                stroke: StrokeId(1),
                clip: None,
            },
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(document: &Document) -> u64 {
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixmap = Pixmap::new(width, height);
        DocumentRenderer::new(1).render(document, 0, Purpose::Display, &mut pixmap);
        pixmap
            .data_as_u8_slice()
            .chunks(4)
            .map(|pixel| u64::from(pixel[3]))
            .sum()
    }

    #[test]
    fn previews_are_made_again_once_their_textures_are_forgotten() {
        let ctx = egui::Context::default();
        let mut presets = Presets {
            scale: 1.0,
            ..Presets::default()
        };
        let kept = presets.preview(&ctx, &BRUSHES[0], None, 0).id();
        assert_eq!(presets.preview(&ctx, &BRUSHES[0], None, 0).id(), kept);
        presets.forget_textures();
        assert_ne!(presets.preview(&ctx, &BRUSHES[0], None, 0).id(), kept);
    }

    #[test]
    fn a_preview_of_a_brush_of_the_user_s_turns_with_its_tip() {
        let ctx = egui::Context::default();
        let mut presets = Presets {
            scale: 1.0,
            ..Presets::default()
        };
        let (id, asset) =
            ugu_io::import::from_rgba([4, 2], [0, 0, 0, 255].repeat(8), [512, 512]).unwrap();
        let mut mine =
            crate::canvas::brush_tip::brush_of(1, "Leaf".to_owned(), (id, asset.clone()));
        let straight = presets
            .preview(&ctx, &mine.preset, Some((id, &asset)), 0)
            .id();
        mine.preset.brush.tip = TipShape::Image {
            asset: id,
            angle: 90.0,
            follow: false,
        };
        assert_ne!(
            presets
                .preview(&ctx, &mine.preset, Some((id, &asset)), 0)
                .id(),
            straight
        );
    }

    #[test]
    fn every_preview_is_a_valid_document_that_shows_its_preset() {
        for scale in [1.0, 1.5] {
            for preset in &BRUSHES {
                for pressure in [true, false] {
                    let document = brush_preview(preset, None, scale, pressure);
                    document.validate().unwrap();
                    assert!(drawn(&document) > 0, "{}", preset.id);
                }
            }
            for preset in &ERASERS {
                let document = eraser_preview(preset, scale);
                document.validate().unwrap();
                let mut band = document.clone();
                if let LayerKind::Paint(paint) = &mut band.layers[0].kind {
                    paint.ops.truncate(1);
                }
                let rubbed = drawn(&document);
                assert!(rubbed > 0 && rubbed < drawn(&band), "{}", preset.id);
            }
        }
    }

    #[test]
    fn after_a_brush_is_registered_its_tab_is_shown() {
        use egui::accesskit::Role;
        use egui::{Pos2, RawInput, vec2};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let mut presets = Presets {
            category: Some(Category::Spray),
            ..Presets::default()
        };
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".to_owned(), tip);
        let preset = mine.preset;
        canvas.tools_mut().mine.push(mine);
        canvas.choose_preset(Tool::Pen, preset);
        let mut shows_it = |presets: &mut Presets| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| presets.show(ui, &mut canvas, Tool::Pen));
            output.textures_delta.clear();
            let tree = output.platform_output.accesskit_update.unwrap();
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == Role::RadioButton && node.label() == Some("Leaf"))
        };
        assert!(!shows_it(&mut presets));
        presets.follow_brush();
        assert!(shows_it(&mut presets));
    }

    #[test]
    fn the_menu_of_a_brush_of_the_user_s_opens_from_the_keyboard() {
        use egui::accesskit::{Role, TreeUpdate};
        use egui::{Event, Modifiers, Pos2, RawInput, vec2};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".to_owned(), tip);
        let preset = mine.preset;
        canvas.tools_mut().mine.push(mine);
        canvas.choose_preset(Tool::Pen, preset);
        let mut presets = Presets::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<Event>| -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| presets.show(ui, canvas, Tool::Pen));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let key = |key, modifiers| {
            [true, false]
                .map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .to_vec()
        };
        frame(&mut canvas, Vec::new());
        // Tab to the brush's card.
        let mut focused_on_card = false;
        for _ in 0..12 {
            let tree = frame(&mut canvas, key(egui::Key::Tab, Modifiers::NONE));
            let tree = if tree.focus == tree.tree.as_ref().map_or(tree.focus, |tree| tree.root) {
                frame(&mut canvas, Vec::new())
            } else {
                tree
            };
            focused_on_card = tree.nodes.iter().any(|(id, node)| {
                *id == tree.focus
                    && node.role() == Role::RadioButton
                    && node.label() == Some("Leaf")
            });
            if focused_on_card {
                break;
            }
        }
        assert!(focused_on_card, "Tab reaches the card");
        assert!(!egui::Popup::is_any_open(&ctx));
        frame(&mut canvas, key(egui::Key::F10, Modifiers::SHIFT));
        let tree = frame(&mut canvas, Vec::new());
        assert!(egui::Popup::is_any_open(&ctx), "Shift+F10 opens the menu");
        assert!(
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == Role::TextInput && node.value() == Some("Leaf")),
            "with the brush's name to change"
        );
    }

    #[test]
    fn escape_in_the_name_of_a_brush_of_the_user_s_keeps_the_name() {
        use egui::accesskit::{Node, Role, TreeUpdate};
        use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, vec2};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Layer 1".to_owned(), tip);
        let preset = mine.preset;
        canvas.tools_mut().mine.push(mine);
        canvas.choose_preset(Tool::Pen, preset);
        let mut presets = Presets::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<Event>| -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| presets.show(ui, canvas, Tool::Pen));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let middle = |tree: &TreeUpdate, found: &dyn Fn(&Node) -> bool| {
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| found(node))
                .expect("the control");
            let bounds = node.bounds().unwrap();
            Pos2::new(
                ((bounds.x0 + bounds.x1) / 2.0) as f32,
                ((bounds.y0 + bounds.y1) / 2.0) as f32,
            )
        };
        let click = |at: Pos2, button: PointerButton| {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            [
                vec![Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
                vec![],
            ]
        };
        let key = |key, modifiers| {
            [true, false].map(|pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
        };
        frame(&mut canvas, Vec::new());
        let mut tree = frame(&mut canvas, Vec::new());
        let card = middle(&tree, &|node| {
            node.role() == Role::RadioButton && node.label() == Some("Layer 1")
        });
        for events in click(card, PointerButton::Secondary) {
            tree = frame(&mut canvas, events);
        }
        let field = middle(&tree, &|node| {
            node.role() == Role::TextInput && node.value() == Some("Layer 1")
        });
        for events in click(field, PointerButton::Primary) {
            frame(&mut canvas, events);
        }
        frame(&mut canvas, key(egui::Key::A, Modifiers::COMMAND).to_vec());
        frame(&mut canvas, vec![Event::Text("Leaf".to_owned())]);
        frame(
            &mut canvas,
            key(egui::Key::Escape, Modifiers::NONE).to_vec(),
        );
        frame(&mut canvas, Vec::new());
        assert_eq!(canvas.tools().mine[0].name, "Layer 1");
    }

    #[test]
    fn the_menu_of_a_brush_of_the_user_s_stays_open_while_it_is_used() {
        use egui::accesskit::{Node, Role, TreeUpdate};
        use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, vec2};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Layer 1".to_owned(), tip);
        let preset = mine.preset;
        canvas.tools_mut().mine.push(mine);
        canvas.choose_preset(Tool::Pen, preset);
        let mut presets = Presets::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<Event>| -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 600.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| presets.show(ui, canvas, Tool::Pen));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let middle = |tree: &TreeUpdate, found: &dyn Fn(&Node) -> bool| {
            let (_, node) = tree
                .nodes
                .iter()
                .find(|(_, node)| found(node))
                .expect("the control");
            let bounds = node.bounds().unwrap();
            Pos2::new(
                ((bounds.x0 + bounds.x1) / 2.0) as f32,
                ((bounds.y0 + bounds.y1) / 2.0) as f32,
            )
        };
        let click = |at: Pos2, button: PointerButton| {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button,
                pressed,
                modifiers: Modifiers::NONE,
            };
            [
                vec![Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
                vec![],
            ]
        };
        frame(&mut canvas, Vec::new());
        let mut tree = frame(&mut canvas, Vec::new());
        let card = middle(&tree, &|node| {
            node.role() == Role::RadioButton && node.label() == Some("Layer 1")
        });
        for events in click(card, PointerButton::Secondary) {
            tree = frame(&mut canvas, events);
        }
        let field = middle(&tree, &|node| {
            node.role() == Role::TextInput && node.value() == Some("Layer 1")
        });
        for events in click(field, PointerButton::Primary) {
            frame(&mut canvas, events);
        }
        assert!(
            egui::Popup::is_any_open(&ctx),
            "the name field closed the menu"
        );
        let key = |key, modifiers| {
            [true, false].map(|pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
        };
        frame(&mut canvas, key(egui::Key::A, Modifiers::COMMAND).to_vec());
        frame(&mut canvas, vec![Event::Text("Leaf".to_owned())]);
        frame(&mut canvas, key(egui::Key::Enter, Modifiers::NONE).to_vec());
        tree = frame(&mut canvas, Vec::new());
        assert_eq!(canvas.tools().mine[0].name, "Leaf");

        let delete = middle(&tree, &|node| node.label() == Some(tr("brush-delete")));
        for events in click(delete, PointerButton::Primary) {
            tree = frame(&mut canvas, events);
        }
        assert!(egui::Popup::is_any_open(&ctx), "deleting closed the menu");
        // Closed unconfirmed, it opens again asking from the start.
        frame(
            &mut canvas,
            key(egui::Key::Escape, Modifiers::NONE).to_vec(),
        );
        frame(&mut canvas, Vec::new());
        assert!(!egui::Popup::is_any_open(&ctx), "Escape left the menu open");
        for events in click(card, PointerButton::Secondary) {
            tree = frame(&mut canvas, events);
        }
        let labelled = |label: &str| {
            tree.nodes
                .iter()
                .any(|(_, node)| node.label() == Some(label))
        };
        assert!(
            !labelled(tr("brush-delete-confirm")),
            "the menu reopened at the confirmation"
        );
        let delete = middle(&tree, &|node| node.label() == Some(tr("brush-delete")));
        for events in click(delete, PointerButton::Primary) {
            tree = frame(&mut canvas, events);
        }
        let sure = middle(&tree, &|node| {
            node.label() == Some(tr("brush-delete-confirm"))
        });
        for events in click(sure, PointerButton::Primary) {
            frame(&mut canvas, events);
        }
        assert!(canvas.tools().mine.is_empty());
    }

    #[test]
    fn without_pen_pressure_a_preview_is_wider() {
        let ink = BRUSHES
            .iter()
            .find(|preset| preset.id == PresetId::Builtin("ink-pen"))
            .unwrap();
        // Pressure under 1 only thins the stroke.
        assert!(
            drawn(&brush_preview(ink, None, 1.0, false))
                > drawn(&brush_preview(ink, None, 1.0, true))
        );
    }
}
