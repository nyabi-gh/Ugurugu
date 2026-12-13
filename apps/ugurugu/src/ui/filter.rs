// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A filter layer's controls in the layer dock, and the swatch its row shows
//! in place of a thumbnail: the effect over a grey ramp, since a filter has
//! no pixels of its own. The gradient tool's settings share the gradient's
//! controls.

use egui::{Color32, CornerRadius, Rect, Sense, Stroke, Ui};
use ugu_core::filter::{Dither, Effect, Gradient, Quantize, Screentone, ToneShape, UNIT, limits};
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
    let kernel = effect.kernel(1);
    let [width, height] = SWATCH;
    let mut pixels = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let grey = (x * 255 / (width - 1)) as u8;
            pixels.extend(kernel.apply(x as u32, y as u32, [grey, grey, grey, 255]));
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
        }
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
pub fn tool_settings(ui: &mut Ui, settings: &mut GradientSettings, saved: &mut Vec<SavedGradient>) {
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
