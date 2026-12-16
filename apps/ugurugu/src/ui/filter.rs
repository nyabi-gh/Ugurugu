// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A filter layer's controls in the layer dock, and the swatch its row shows
//! in place of a thumbnail: the effect over a grey ramp, since a filter has
//! no pixels of its own. The gradient tool's settings share the gradient's
//! controls.

use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui};
use ugu_core::filter::{
    BrightnessContrast, ColorBalance, Dither, Effect, Gradient, HueSaturation, LevelCorrection,
    Quantize, Screentone, ToneCurve, ToneShape, UNIT, curve_lut, limits,
};
use ugu_core::gradient::{Shape, Spread};
use ugu_core::ops::Rgba8;
use ugu_session::{GRADIENT_PRESETS, GradientSettings, SavedGradient};

use crate::i18n::{tr, tr_with};
use crate::icons::Glyph;
use crate::theme;
use crate::widgets;

/// The swatch's size in pixels: twice the row's thumbnail, for sharp
/// screens.
const SWATCH: [usize; 2] = [96, 64];

/// `effect` over a ramp from black on the left to white on the right,
/// premultiplied RGBA, as layer thumbnails are.
pub fn swatch(effect: &Effect) -> ([usize; 2], Vec<u8>) {
    let [width, height] = SWATCH;
    if let Effect::GaussianBlur { radius } = effect {
        // Show a soft vertical edge reflecting the blur radius.
        let sigma = (f32::from(*radius) / 10.0).clamp(0.5, 24.0);
        let mid = width as f32 * 0.5;
        let mut pixels = Vec::with_capacity(width * height * 4);
        for _y in 0..height {
            for x in 0..width {
                let t = ((x as f32 - mid) / (sigma * 1.5)).clamp(-1.0, 1.0);
                let s = 0.5 + 0.5 * (t * (1.5 - 0.5 * t * t));
                let v = (32.0 + s * 208.0).round() as u8;
                pixels.extend([v, v, v, 255]);
            }
        }
        return (SWATCH, pixels);
    }
    let colorful = matches!(
        effect,
        Effect::HueSaturation(_) | Effect::ColorBalance(_) | Effect::ToneCurve(_)
    );
    let kernel = effect.kernel(1);
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let input = if colorful {
                let h = x as f32 / (width - 1) as f32;
                let v = 1.0 - (y as f32 / (height - 1) as f32) * 0.35;
                let [r, g, b] = super::color::hsv_to_rgb([h, 0.75, v]);
                [
                    (r * 255.0).round() as u8,
                    (g * 255.0).round() as u8,
                    (b * 255.0).round() as u8,
                    255,
                ]
            } else {
                let grey = (x * 255 / (width - 1)) as u8;
                [grey, grey, grey, 255]
            };
            pixels.extend(kernel.apply(x as u32, y as u32, input));
        }
    }
    (SWATCH, pixels)
}

/// Which colour the picker under the controls is changing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Picking {
    Stop,
    Ink,
    Paper,
}

/// What the controls remember between frames for one filter layer or the
/// gradient tool.
#[derive(Clone, Default)]
pub struct Editor {
    /// The gradient stop chosen.
    stop: usize,
    picking: Option<Picking>,
    /// The name being typed to save the gradient under.
    naming: Option<String>,
    /// Selected tone curve channel: 0=Master, 1=R, 2=G, 3=B.
    curve_channel: usize,
    /// Currently dragged control point index in the tone curve graph.
    curve_drag: Option<usize>,
    /// Selected color balance tone range: 0=Shadows, 1=Midtones, 2=Highlights.
    balance_tone: usize,
}

/// The preset `gradient` is, as its name: one of the app's, or of `saved`.
fn preset_name<'a>(gradient: &Gradient, saved: &'a [SavedGradient]) -> Option<&'a str> {
    GRADIENT_PRESETS
        .iter()
        .find(|preset| preset.stops == gradient.stops.as_slice())
        .map(|preset| built_in_name(preset.id))
        .or_else(|| {
            saved
                .iter()
                .find(|saved| saved.gradient == *gradient)
                .map(|saved| saved.name.as_str())
        })
}

fn built_in_name(id: &str) -> &'static str {
    match id {
        "black-white" => tr("gradient-preset-black-white"),
        "ink-transparent" => tr("gradient-preset-ink-transparent"),
        "green-screen" => tr("gradient-preset-green-screen"),
        "sepia" => tr("gradient-preset-sepia"),
        "sunset" => tr("gradient-preset-sunset"),
        "neon" => tr("gradient-preset-neon"),
        "heat" => tr("gradient-preset-heat"),
        _ => unreachable!("every preset is named"),
    }
}

impl Editor {
    /// Changes `effect` as the controls are used, and `saved` as gradients
    /// are saved and deleted.
    pub fn show(&mut self, ui: &mut Ui, effect: &mut Effect, saved: &mut Vec<SavedGradient>) {
        match effect {
            Effect::GradientMap {
                gradient,
                quantize,
                dither,
            } => self.gradient_map(ui, gradient, quantize, dither, saved),
            Effect::Screentone(tone) => self.screentone(ui, tone),
            Effect::HueSaturation(hsl) => Self::hue_saturation(ui, hsl),
            Effect::BrightnessContrast(bc) => Self::brightness_contrast(ui, bc),
            Effect::LevelCorrection(lvl) => Self::level_correction(ui, lvl),
            Effect::ToneCurve(curve) => self.tone_curve(ui, curve),
            Effect::ColorBalance(bal) => self.color_balance(ui, bal),
            Effect::GaussianBlur { radius } => Self::gaussian_blur(ui, radius),
        }
    }

    fn hue_saturation(ui: &mut Ui, hsl: &mut HueSaturation) {
        signed_bar(ui, tr("filter-hue"), "°", &mut hsl.hue, -180..=180);
        signed_bar(
            ui,
            tr("filter-saturation"),
            "%",
            &mut hsl.saturation,
            -100..=100,
        );
        signed_bar(
            ui,
            tr("filter-luminosity"),
            "%",
            &mut hsl.luminosity,
            -100..=100,
        );
        if widgets::button(ui, tr("filter-reset"), widgets::Emphasis::Secondary, true).clicked() {
            *hsl = HueSaturation {
                hue: 0,
                saturation: 0,
                luminosity: 0,
            };
        }
    }

    fn brightness_contrast(ui: &mut Ui, bc: &mut BrightnessContrast) {
        signed_bar(
            ui,
            tr("filter-brightness"),
            "",
            &mut bc.brightness,
            -100..=100,
        );
        signed_bar(ui, tr("filter-contrast"), "", &mut bc.contrast, -100..=100);
        if widgets::button(ui, tr("filter-reset"), widgets::Emphasis::Secondary, true).clicked() {
            *bc = BrightnessContrast {
                brightness: 0,
                contrast: 0,
            };
        }
    }

    fn level_correction(ui: &mut Ui, lvl: &mut LevelCorrection) {
        whole_bar(ui, tr("filter-in-black"), "", &mut lvl.in_black, 0..=254);
        if lvl.in_white <= lvl.in_black {
            lvl.in_white = lvl.in_black.saturating_add(1);
        }
        let mut gamma = f32::from(lvl.gamma) / 100.0;
        widgets::ValueBar {
            label: tr("filter-gamma"),
            name: tr("filter-gamma"),
            suffix: "",
            decimals: 2,
            scale: widgets::Scale::Ratio,
        }
        .show(ui, &mut gamma, 0.10..=9.99);
        lvl.gamma = (gamma * 100.0).round().clamp(10.0, 999.0) as u16;
        whole_bar(
            ui,
            tr("filter-in-white"),
            "",
            &mut lvl.in_white,
            lvl.in_black.saturating_add(1)..=255,
        );
        whole_bar(ui, tr("filter-out-black"), "", &mut lvl.out_black, 0..=255);
        whole_bar(ui, tr("filter-out-white"), "", &mut lvl.out_white, 0..=255);
        if widgets::button(ui, tr("filter-reset"), widgets::Emphasis::Secondary, true).clicked() {
            *lvl = LevelCorrection {
                in_black: 0,
                in_white: 255,
                gamma: 100,
                out_black: 0,
                out_white: 255,
            };
        }
    }

    fn tone_curve(&mut self, ui: &mut Ui, curve: &mut ToneCurve) {
        widgets::segmented(
            ui,
            &mut self.curve_channel,
            &[
                (0, tr("filter-channel-rgb")),
                (1, tr("filter-channel-r")),
                (2, tr("filter-channel-g")),
                (3, tr("filter-channel-b")),
            ],
            4,
        );
        let stroke_color = match self.curve_channel {
            1 => Color32::from_rgb(230, 85, 85),
            2 => Color32::from_rgb(75, 200, 110),
            3 => Color32::from_rgb(85, 145, 240),
            _ => theme::accent(),
        };
        let points = match self.curve_channel {
            1 => &mut curve.red,
            2 => &mut curve.green,
            3 => &mut curve.blue,
            _ => &mut curve.master,
        };
        let side = (ui.available_width() - 72.0).clamp(124.0, 148.0);
        let mut reset_clicked = false;
        let (rect, response) = ui
            .horizontal_top(|ui| {
                let allocated =
                    ui.allocate_exact_size(egui::vec2(side, side), Sense::click_and_drag());
                ui.add_space(theme::space::S);
                ui.vertical(|ui| {
                    if widgets::button(ui, tr("filter-reset"), widgets::Emphasis::Secondary, true)
                        .clicked()
                    {
                        reset_clicked = true;
                    }
                });
                allocated
            })
            .inner;
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            theme::base(),
        );
        // 4x4 grid and diagonal identity reference.
        let grid_stroke = widgets::rule();
        for i in 1..4 {
            let f = i as f32 / 4.0;
            let x = rect.left() + f * rect.width();
            let y = rect.top() + f * rect.height();
            painter.vline(x, rect.y_range(), grid_stroke);
            painter.hline(rect.x_range(), y, grid_stroke);
        }
        painter.line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(1.0, theme::muted().gamma_multiply(0.45)),
        );
        let to_screen = |[x, y]: [u8; 2]| -> Pos2 {
            egui::pos2(
                rect.left() + (f32::from(x) / 255.0) * rect.width(),
                rect.bottom() - (f32::from(y) / 255.0) * rect.height(),
            )
        };
        let to_data = |p: Pos2| -> [u8; 2] {
            let x = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
            let y = ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0);
            [(x * 255.0).round() as u8, (y * 255.0).round() as u8]
        };

        // Interact: right-click removes interior point; left-press drags or adds.
        if response.secondary_clicked()
            && let Some(pos) = response.interact_pointer_pos()
            && points.len() > 2
            && let Some((idx, _)) = points
                .iter()
                .enumerate()
                .skip(1)
                .take(points.len() - 2)
                .min_by(|(_, a), (_, b)| {
                    to_screen(**a)
                        .distance(pos)
                        .total_cmp(&to_screen(**b).distance(pos))
                })
            && to_screen(points[idx]).distance(pos) <= 10.0
        {
            points.remove(idx);
            self.curve_drag = None;
        }
        let dragging = response.drag_started_by(egui::PointerButton::Primary);
        if (dragging || response.clicked())
            && let Some(pos) = response.interact_pointer_pos()
        {
            let hit = points
                .iter()
                .enumerate()
                .find(|(_, pt)| to_screen(**pt).distance(pos) <= 10.0)
                .map(|(i, _)| i);
            if let Some(i) = hit {
                self.curve_drag = dragging.then_some(i);
            } else if points.len() < *limits::CURVE_POINTS.end() {
                let pt = to_data(pos);
                let insert_at = points.partition_point(|p| p[0] < pt[0]);
                if insert_at > 0 && insert_at < points.len() && points[insert_at][0] != pt[0] {
                    points.insert(insert_at, pt);
                    self.curve_drag = dragging.then_some(insert_at);
                }
            }
        }
        if response.dragged_by(egui::PointerButton::Primary)
            && let (Some(idx), Some(pos)) = (self.curve_drag, response.interact_pointer_pos())
            && idx < points.len()
        {
            let mut pt = to_data(pos);
            let last = points.len() - 1;
            if idx == 0 {
                pt[0] = pt[0].min(points[1][0].saturating_sub(1));
            } else if idx == last {
                pt[0] = pt[0].max(points[last - 1][0].saturating_add(1));
            } else {
                pt[0] = pt[0].clamp(
                    points[idx - 1][0].saturating_add(1),
                    points[idx + 1][0].saturating_sub(1),
                );
            }
            points[idx] = pt;
        }
        if response.drag_stopped() {
            self.curve_drag = None;
        }

        // Draw monotone spline using the exact core LUT.
        let lut = curve_lut(points);
        let poly: Vec<Pos2> = (0..=64)
            .map(|step| {
                let x = ((step * 255) / 64) as u8;
                to_screen([x, lut[usize::from(x)]])
            })
            .collect();
        painter.add(egui::Shape::line(poly, Stroke::new(2.0, stroke_color)));
        for (i, &pt) in points.iter().enumerate() {
            let center = to_screen(pt);
            let fill = if self.curve_drag == Some(i) {
                stroke_color
            } else {
                theme::panel()
            };
            painter.circle(center, 4.5, fill, Stroke::new(1.5, stroke_color));
        }
        painter.rect_stroke(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        if reset_clicked {
            *points = vec![[0, 0], [255, 255]];
            self.curve_drag = None;
        }
    }

    fn color_balance(&mut self, ui: &mut Ui, bal: &mut ColorBalance) {
        widgets::segmented(
            ui,
            &mut self.balance_tone,
            &[
                (0, tr("filter-shadows")),
                (1, tr("filter-midtones")),
                (2, tr("filter-highlights")),
            ],
            3,
        );
        let triple = match self.balance_tone {
            0 => &mut bal.shadows,
            2 => &mut bal.highlights,
            _ => &mut bal.midtones,
        };
        signed_bar(ui, tr("filter-cyan-red"), "", &mut triple[0], -100..=100);
        signed_bar(
            ui,
            tr("filter-magenta-green"),
            "",
            &mut triple[1],
            -100..=100,
        );
        signed_bar(ui, tr("filter-yellow-blue"), "", &mut triple[2], -100..=100);
        widgets::checkbox(ui, &mut bal.preserve_luminosity, tr("filter-preserve-lum"));
        if widgets::button(ui, tr("filter-reset"), widgets::Emphasis::Secondary, true).clicked() {
            *bal = ColorBalance {
                shadows: [0; 3],
                midtones: [0; 3],
                highlights: [0; 3],
                preserve_luminosity: true,
            };
        }
    }

    fn gaussian_blur(ui: &mut Ui, radius: &mut u16) {
        let mut px = f32::from(*radius) / 10.0;
        widgets::ValueBar {
            label: tr("filter-blur-radius"),
            name: tr("filter-blur-radius"),
            suffix: " px",
            decimals: 1,
            scale: widgets::Scale::Ratio,
        }
        .show(ui, &mut px, 0.1..=64.0);
        *radius = (px * 10.0).round().clamp(1.0, 640.0) as u16;
    }

    fn gradient_map(
        &mut self,
        ui: &mut Ui,
        gradient: &mut Gradient,
        quantize: &mut Quantize,
        dither: &mut Dither,
        saved: &mut Vec<SavedGradient>,
    ) {
        self.gradient(ui, gradient, saved);
        banding(ui, quantize);
        // Without bands there is nothing to pick between.
        ui.add_enabled_ui(*quantize != Quantize::Smooth, |ui| {
            combo(ui, "filter-dither", tr("filter-dither"), dither, &dithers());
        });
    }

    /// The gradient's stops: where each lies and its colour, and adding and
    /// removing them; and the presets, the user's own in `saved` too.
    pub fn gradient(
        &mut self,
        ui: &mut Ui,
        gradient: &mut Gradient,
        saved: &mut Vec<SavedGradient>,
    ) {
        self.presets(ui, gradient, saved);
        self.stop = self.stop.min(gradient.stops.len() - 1);
        widgets::field_label(ui, tr("filter-gradient"));
        self.gradient_bar(ui, gradient);

        let stop = gradient.stops[self.stop];
        let picking = self.picking == Some(Picking::Stop);
        widgets::form_row(ui, tr("filter-stop-color"), |ui| {
            if colour_swatch(ui, stop.color, tr("filter-stop-color"), picking).clicked() {
                self.toggle(Picking::Stop);
            }
        });
        if picking {
            let mut color = stop.color.0;
            super::picker::show(ui, &mut color, super::picker::Alpha::Shown);
            gradient.stops[self.stop].color = Rgba8(color);
        }
        let mut percent = stop.at as f32 * 100.0 / UNIT as f32;
        widgets::ValueBar {
            label: tr("filter-stop-place"),
            name: tr("filter-stop-place"),
            suffix: "%",
            decimals: 1,
            scale: widgets::Scale::Even,
        }
        .show(ui, &mut percent, 0.0..=100.0);
        let at = (percent / 100.0 * UNIT as f32).round() as u32;
        if at != stop.at {
            self.stop = gradient.move_stop(self.stop, at);
        }
        ui.horizontal(|ui| {
            let more = gradient.stops.len() < *limits::STOPS.end();
            let add = tr("filter-stop-add");
            if ui
                .add_enabled_ui(more, |ui| {
                    widgets::text_icon_button(ui, Glyph::Add, add, add)
                })
                .inner
                .clicked()
            {
                let stops = &gradient.stops;
                let next = (self.stop + 1).min(stops.len() - 1);
                let from = next.saturating_sub(1);
                let middle = (stops[from].at + stops[next].at) / 2;
                if let Some(added) = gradient.insert(middle) {
                    self.stop = added;
                }
            }
            let fewer = gradient.stops.len() > *limits::STOPS.start();
            let remove = tr("filter-stop-remove");
            if ui
                .add_enabled_ui(fewer, |ui| {
                    widgets::text_icon_button(ui, Glyph::Remove, remove, remove)
                })
                .inner
                .clicked()
                && gradient.remove(self.stop)
            {
                self.stop = self.stop.saturating_sub(1);
            }
        });
    }

    /// A list to choose a preset from, and saving the gradient as one of
    /// the user's or deleting the one of theirs it is.
    fn presets(&mut self, ui: &mut Ui, gradient: &mut Gradient, saved: &mut Vec<SavedGradient>) {
        let label = tr("gradient-preset");
        let shown = preset_name(gradient, saved)
            .unwrap_or(tr("gradient-preset-custom"))
            .to_owned();
        let mut chosen = None;
        widgets::form_row(ui, label, |ui| {
            egui::ComboBox::from_id_salt("gradient-preset")
                .width(ui.available_width())
                .selected_text(&shown)
                .show_ui(ui, |ui| {
                    for preset in &GRADIENT_PRESETS {
                        let on = preset.stops == gradient.stops.as_slice();
                        if ui.selectable_label(on, built_in_name(preset.id)).clicked() {
                            chosen = Some(preset.gradient());
                        }
                    }
                    if !saved.is_empty() {
                        ui.separator();
                    }
                    for mine in saved.iter() {
                        let on = mine.gradient == *gradient;
                        if ui.selectable_label(on, &mine.name).clicked() {
                            chosen = Some(mine.gradient.clone());
                        }
                    }
                })
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, label));
        });
        if let Some(chosen) = chosen {
            *gradient = chosen;
            self.stop = 0;
        }

        let mine = saved.iter().position(|mine| mine.gradient == *gradient);
        match &mut self.naming {
            None => {
                ui.horizontal(|ui| {
                    let save = tr("gradient-preset-save");
                    let built_in = GRADIENT_PRESETS
                        .iter()
                        .any(|preset| preset.stops == gradient.stops.as_slice());
                    if ui
                        .add_enabled_ui(mine.is_none() && !built_in, |ui| {
                            widgets::text_icon_button(ui, Glyph::Add, save, save)
                        })
                        .inner
                        .clicked()
                    {
                        self.naming = Some(String::new());
                    }
                    let delete = tr("gradient-preset-delete");
                    if let Some(index) = mine
                        && widgets::text_icon_button(ui, Glyph::Delete, delete, delete).clicked()
                    {
                        saved.remove(index);
                    }
                });
            }
            Some(name) => {
                let label = tr("gradient-preset-name");
                let mut done = None;
                widgets::form_row(ui, label, |ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(name)
                            .id_salt("gradient-preset-name")
                            .char_limit(SavedGradient::NAME_CHARS)
                            .desired_width(ui.available_width()),
                    );
                    edit.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::TextEdit, true, label)
                    });
                    if !edit.has_focus() && !edit.lost_focus() && name.is_empty() {
                        edit.request_focus();
                    }
                    if edit.lost_focus() {
                        // Escape gives up the name typed, as it does for a
                        // layer's.
                        let escaped = ui.input(|input| input.key_pressed(egui::Key::Escape));
                        done = Some(!escaped);
                    }
                });
                if let Some(keep) = done {
                    let typed = name.trim().to_owned();
                    if keep && !typed.is_empty() {
                        save_gradient(saved, typed, gradient.clone());
                    }
                    self.naming = None;
                }
            }
        }
    }

    /// The gradient, with a marker under it for each stop that chooses it.
    fn gradient_bar(&mut self, ui: &mut Ui, gradient: &Gradient) {
        const BAR: f32 = 18.0;
        const MARK: f32 = 10.0;
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, BAR + MARK + 2.0), Sense::hover());
        let bar = Rect::from_min_size(rect.min, egui::vec2(width, BAR));
        let painter = ui.painter();
        painter.rect_filled(bar, CornerRadius::same(theme::radius::SMALL), theme::base());
        let columns = (bar.width() as u32).max(2);
        for column in 0..columns {
            let [r, g, b, a] = gradient.at(column * UNIT / (columns - 1));
            let left = bar.left() + column as f32;
            painter.rect_filled(
                Rect::from_min_max(
                    egui::pos2(left, bar.top()),
                    egui::pos2(left + 1.0, bar.bottom()),
                ),
                CornerRadius::ZERO,
                Color32::from_rgba_premultiplied(
                    (r / 255) as u8,
                    (g / 255) as u8,
                    (b / 255) as u8,
                    (a / 255) as u8,
                ),
            );
        }
        painter.rect_stroke(
            bar,
            CornerRadius::same(theme::radius::SMALL),
            Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        for (index, stop) in gradient.stops.iter().enumerate() {
            let x = bar.left() + (bar.width() - MARK) * stop.at as f32 / UNIT as f32;
            let mark =
                Rect::from_min_size(egui::pos2(x, bar.bottom() + 2.0), egui::vec2(MARK, MARK));
            let response = ui.interact(mark, ui.id().with(("filter stop", index)), Sense::click());
            let chosen = index == self.stop;
            let label = tr_with(
                "filter-stop",
                &crate::i18n::args([("number", (index + 1).to_string())]),
            );
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, chosen, &label)
            });
            let [r, g, b, a] = stop.color.0;
            let edge = if chosen {
                theme::accent_ink()
            } else {
                theme::border()
            };
            ui.painter().rect(
                mark,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(r, g, b, a),
                Stroke::new(if chosen { 2.0 } else { 1.0 }, edge),
                egui::StrokeKind::Inside,
            );
            if response.has_focus() {
                widgets::focus_ring(ui.painter(), mark, 2);
            }
            if response.clicked() {
                self.stop = index;
            }
        }
    }

    fn screentone(&mut self, ui: &mut Ui, tone: &mut Screentone) {
        combo(
            ui,
            "tone-shape",
            tr("tone-shape"),
            &mut tone.shape,
            &[
                (ToneShape::Dot, tr("tone-dot")),
                (ToneShape::Square, tr("tone-square")),
                (ToneShape::Line, tr("tone-line")),
                (ToneShape::Cross, tr("tone-cross")),
                (ToneShape::Bayer, "Bayer"),
            ],
        );
        whole_bar(
            ui,
            tr("tone-size"),
            " px",
            &mut tone.size,
            limits::TONE_SIZE,
        );
        // Bayer cells stay square to the canvas.
        ui.add_enabled_ui(tone.shape != ToneShape::Bayer, |ui| {
            whole_bar(
                ui,
                tr("tone-angle"),
                "°",
                &mut tone.angle,
                limits::TONE_ANGLE,
            );
        });

        let picking = self.picking == Some(Picking::Ink);
        widgets::form_row(ui, tr("tone-ink"), |ui| {
            if colour_swatch(ui, tone.ink, tr("tone-ink"), picking).clicked() {
                self.toggle(Picking::Ink);
            }
        });
        if picking {
            super::picker::show(ui, &mut tone.ink.0, super::picker::Alpha::Shown);
        }

        let mut paper = tone.paper.is_some();
        if widgets::checkbox(ui, &mut paper, tr("tone-paper"))
            .on_hover_text(tr("tone-paper-tip"))
            .changed()
        {
            tone.paper = paper.then_some(Rgba8([255, 255, 255, 255]));
        }
        match &mut tone.paper {
            Some(color) => {
                let picking = self.picking == Some(Picking::Paper);
                widgets::form_row(ui, tr("tone-paper-color"), |ui| {
                    if colour_swatch(ui, *color, tr("tone-paper-color"), picking).clicked() {
                        self.toggle(Picking::Paper);
                    }
                });
                if picking {
                    super::picker::show(ui, &mut color.0, super::picker::Alpha::Shown);
                }
            }
            None if self.picking == Some(Picking::Paper) => self.picking = None,
            None => {}
        }
    }

    fn toggle(&mut self, picking: Picking) {
        self.picking = (self.picking != Some(picking)).then_some(picking);
    }
}

/// How the gradient is cut into bands, and into how many.
fn banding(ui: &mut Ui, quantize: &mut Quantize) {
    let kind = |quantize: Quantize| match quantize {
        Quantize::Smooth => 0,
        Quantize::Overall(_) => 1,
        Quantize::PerSegment(_) => 2,
    };
    let mut chosen = kind(*quantize);
    combo(
        ui,
        "filter-banding",
        tr("filter-banding"),
        &mut chosen,
        &[
            (0, tr("filter-banding-smooth")),
            (1, tr("filter-banding-overall")),
            (2, tr("filter-banding-segment")),
        ],
    );
    if chosen != kind(*quantize) {
        *quantize = match chosen {
            0 => Quantize::Smooth,
            1 => Quantize::Overall(4),
            _ => Quantize::PerSegment(4),
        };
    }
    match quantize {
        Quantize::Smooth => {}
        Quantize::Overall(levels) => {
            whole_bar(ui, tr("filter-levels"), "", levels, limits::OVERALL_LEVELS);
        }
        Quantize::PerSegment(steps) => {
            whole_bar(ui, tr("filter-steps"), "", steps, limits::SEGMENT_STEPS);
        }
    }
}

fn dithers() -> [(Dither, &'static str); 9] {
    [
        (Dither::None, tr("dither-none")),
        (Dither::Checker, tr("dither-checker")),
        (Dither::Lines, tr("dither-lines")),
        (Dither::Diagonal, tr("dither-diagonal")),
        (Dither::Crosshatch, tr("dither-crosshatch")),
        (Dither::Halftone, tr("dither-halftone")),
        (Dither::Bayer2, "Bayer 2×2"),
        (Dither::Bayer4, "Bayer 4×4"),
        (Dither::Bayer8, "Bayer 8×8"),
    ]
}

/// The gradient tool's settings: its shape, the gradient, its bands and
/// how they are dithered, error diffusion included.
pub fn tool_settings(
    ui: &mut Ui,
    settings: &mut GradientSettings,
    saved: &mut Vec<SavedGradient>,
    editing: bool,
) {
    widgets::panel_heading(ui, tr("gradient-shape"));
    widgets::segmented(
        ui,
        &mut settings.shape,
        &[
            (Shape::Linear, tr("gradient-linear")),
            (Shape::Radial, tr("gradient-radial")),
        ],
        2,
    );
    ui.add_space(theme::space::S);
    let id = ui.id().with("gradient tool");
    let mut editor = ui
        .data(|data| data.get_temp::<Editor>(id))
        .unwrap_or_default();
    editor.gradient(ui, &mut settings.gradient, saved);
    ui.data_mut(|data| data.insert_temp(id, editor));
    banding(ui, &mut settings.quantize);
    let mut spreads: Vec<(Spread, &str)> = dithers()
        .into_iter()
        .map(|(dither, name)| (Spread::Ordered(dither), name))
        .collect();
    spreads.extend([
        (Spread::FloydSteinberg, "Floyd-Steinberg"),
        (Spread::Atkinson, "Atkinson"),
    ]);
    ui.add_enabled_ui(settings.quantize != Quantize::Smooth, |ui| {
        combo(
            ui,
            "gradient-dither",
            tr("filter-dither"),
            &mut settings.spread,
            &spreads,
        );
    });
    if editing {
        return;
    }
    ui.add_space(theme::space::S);
    ui.label(
        egui::RichText::new(tr("gradient-hint"))
            .size(theme::SMALL)
            .color(theme::muted()),
    );
}

/// Saves `gradient` as `name`, in place of one saved under that name.
fn save_gradient(saved: &mut Vec<SavedGradient>, name: String, gradient: Gradient) {
    match saved.iter_mut().find(|mine| mine.name == name) {
        Some(mine) => mine.gradient = gradient,
        None => saved.push(SavedGradient { name, gradient }),
    }
}

fn colour_swatch(ui: &mut Ui, color: Rgba8, label: &str, open: bool) -> egui::Response {
    let [r, g, b, a] = color.0;
    widgets::color_swatch(ui, Color32::from_rgba_unmultiplied(r, g, b, a), label, open)
        .on_hover_text(tr("filter-choose-color"))
}

/// A drop-down list of `options` named `label`.
fn combo<T: PartialEq + Copy>(
    ui: &mut Ui,
    id: &str,
    label: &str,
    current: &mut T,
    options: &[(T, &str)],
) {
    let shown = options
        .iter()
        .find(|(value, _)| value == current)
        .map_or("", |(_, text)| text);
    widgets::form_row(ui, label, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(ui.available_width())
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for &(value, text) in options {
                    widgets::choice(ui, current, value, text);
                }
            })
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, label));
    });
}

/// A bar for a whole number within `range`.
fn whole_bar<T>(
    ui: &mut Ui,
    label: &str,
    suffix: &str,
    value: &mut T,
    range: std::ops::RangeInclusive<T>,
) where
    T: Copy + Into<f32> + TryFrom<i32>,
{
    let mut shown: f32 = (*value).into();
    widgets::ValueBar {
        label,
        name: label,
        suffix,
        decimals: 0,
        scale: widgets::Scale::Even,
    }
    .show(
        ui,
        &mut shown,
        (*range.start()).into()..=(*range.end()).into(),
    );
    if let Ok(whole) = T::try_from(shown.round() as i32) {
        *value = whole;
    }
}

/// A bar for a signed `i16` value within `range`.
fn signed_bar(
    ui: &mut Ui,
    label: &str,
    suffix: &str,
    value: &mut i16,
    range: std::ops::RangeInclusive<i16>,
) {
    let mut shown = f32::from(*value);
    widgets::ValueBar {
        label,
        name: label,
        suffix,
        decimals: 0,
        scale: widgets::Scale::Even,
    }
    .show(
        ui,
        &mut shown,
        f32::from(*range.start())..=f32::from(*range.end()),
    );
    *value = shown
        .round()
        .clamp(f32::from(*range.start()), f32::from(*range.end())) as i16;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_the_graph_inserts_one_point_without_starting_a_drag() {
        let ctx = egui::Context::default();
        let mut editor = Editor::default();
        let Effect::ToneCurve(mut curve) = Effect::new_tone_curve() else {
            unreachable!()
        };
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| editor.tone_curve(ui, &mut curve),
            );
            output.textures_delta.clear();
            output
        };
        let output = frame(vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.rect.size() == egui::vec2(148., 148.) => {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .unwrap();
        let press = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..2 {
            frame(vec![
                egui::Event::PointerMoved(pos),
                press(true),
                press(false),
            ]);
        }
        assert_eq!(curve.master, [[0, 0], [128, 128], [255, 255]]);
        assert_eq!(editor.curve_drag, None);
    }
}
