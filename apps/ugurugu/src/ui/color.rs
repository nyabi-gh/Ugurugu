// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The colour dock, after 2.2.13's `ColorWheel` and `ColorPairSwatch`: a
//! hue ring around a saturation and value square or triangle, and the
//! current colour over the previous one. Unlike
//! 2.2.13, whose wheel takes only the pointer, the colour's `#AARRGGBB` can
//! be typed, so that a colour can be chosen from the keyboard.

use egui::epaint::{Mesh, Vertex, WHITE_UV};
use egui::{Color32, CornerRadius, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use ugu_core::ops::Rgba8;
use ugu_core::pattern::{PATTERNS, Pattern};

use crate::canvas::Canvas;
use crate::i18n::{tr, tr_with};
use crate::layout::ColorField;
use crate::{theme, widgets};

use super::history::hex;

const MARGIN: f32 = 4.0;
const RING_GAP: f32 = 6.0;
const MARKER: f32 = 6.0;
/// The wheel's side at most, and the least a short dock makes it.
const WHEEL_MOST: f32 = 240.0;
const WHEEL_LEAST: f32 = 120.0;
/// The panel apart from the wheel, until it has been drawn.
const REST_GUESS: f32 = 140.0;

#[derive(Default)]
pub struct ColorDock {
    /// Hue, saturation and value of the pen colour; kept here so that a grey
    /// leaves the ring where the artist left it.
    hsv: Option<[f32; 3]>,
    /// The colour being typed.
    pub typing: Option<String>,
    /// How tall the panel was apart from the wheel, when last shown.
    rest: Option<f32>,
    /// Slider tab inside the collapsible RGB/HSV sliders (0 = RGB, 1 = HSV).
    slider_mode: usize,
}

/// A colour typed as `#AARRGGBB`, or `#RRGGBB` keeping `alpha`; the `#` may
/// be left out.
fn parse_hex(text: &str, alpha: u8) -> Option<Rgba8> {
    let digits = text.trim().trim_start_matches('#');
    if !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
    match digits.len() {
        6 => Some(Rgba8([byte(0)?, byte(2)?, byte(4)?, alpha])),
        8 => Some(Rgba8([byte(2)?, byte(4)?, byte(6)?, byte(0)?])),
        _ => None,
    }
}

pub(super) fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let sector = h.floor();
    let f = h - sector;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match sector as u8 {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

pub(super) fn rgb_to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    [hue, if max == 0.0 { 0.0 } else { delta / max }, max]
}

pub(super) fn color32([r, g, b]: [f32; 3]) -> Color32 {
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(byte(r), byte(g), byte(b))
}

fn rgba(color: Rgba8) -> Color32 {
    let [r, g, b, a] = color.0;
    Color32::from_rgba_unmultiplied(r, g, b, a)
}

/// The point at `hue` on a circle of `radius`, counter-clockwise from the
/// right as a colour circle is drawn.
fn on_ring(center: Pos2, hue: f32, radius: f32) -> Pos2 {
    let angle = hue * std::f32::consts::TAU;
    center + egui::vec2(angle.cos() * radius, -angle.sin() * radius)
}

/// The triangle's corners inside a ring of `inner` radius: the hue at the
/// right, white at the top left and black at the bottom left, as 2.2.13's.
fn triangle(center: Pos2, inner: f32) -> [Pos2; 3] {
    let up = inner * 3f32.sqrt() * 0.5;
    [
        center + egui::vec2(inner, 0.0),
        center + egui::vec2(-inner * 0.5, -up),
        center + egui::vec2(-inner * 0.5, up),
    ]
}

/// How much of the hue, white and black corners make saturation `s` and
/// value `v`: a tint is hue and white, a shade takes black.
fn weights(s: f32, v: f32) -> [f32; 3] {
    [v * s, v * (1.0 - s), 1.0 - v]
}

/// Saturation and value at `point`, slid onto the triangle when outside it
/// so that a drag past an edge follows the edge.
fn saturation_value(point: Pos2, [a, b, c]: [Pos2; 3]) -> [f32; 2] {
    let denominator = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
    let first = ((b.y - c.y) * (point.x - c.x) + (c.x - b.x) * (point.y - c.y)) / denominator;
    let second = ((c.y - a.y) * (point.x - c.x) + (a.x - c.x) * (point.y - c.y)) / denominator;
    let clamped = [first, second, 1.0 - first - second].map(|weight| weight.max(0.0));
    let total: f32 = clamped.iter().sum();
    let [hue, white, _] = clamped.map(|weight| weight / total);
    let value = (hue + white).clamp(0.0, 1.0);
    let saturation = if value > 0.0 {
        (hue / value).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [saturation, value]
}

fn blend(corners: [Pos2; 3], weights: [f32; 3]) -> Pos2 {
    let mut point = Pos2::ZERO;
    for (corner, weight) in corners.iter().zip(weights) {
        point += corner.to_vec2() * weight;
    }
    point
}

impl ColorDock {
    /// Kept for compatibility; main and sub colours are independent (CSP).
    pub fn follow(&mut self, _color: Rgba8) {}

    /// Swaps the main drawing colour and the independent sub colour (`X`).
    pub fn swap(&mut self, canvas: &mut Canvas) {
        canvas.tools_mut().swap_colors();
    }

    /// How tall the panel is with the wheel as wide as `width` allows.
    pub fn natural_height(&self, width: f32) -> f32 {
        self.rest.unwrap_or(REST_GUESS) + width.min(WHEEL_MOST)
    }

    /// How tall the panel is with the wheel at its least.
    pub fn least_height(&self, width: f32) -> f32 {
        self.rest.unwrap_or(REST_GUESS) + width.min(WHEEL_LEAST)
    }

    /// Shows the panel; given the `room` it has, the wheel takes what the
    /// rest of the panel leaves, down to its least.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        shape: &mut ColorField,
        room: Option<f32>,
    ) {
        let top = ui.cursor().min.y;
        let color = canvas.tools().color;
        self.follow(color);
        let [r, g, b, alpha] = color.0.map(|channel| f32::from(channel) / 255.0);
        let stored = self
            .hsv
            .filter(|hsv| color32(hsv_to_rgb(*hsv)) == color32([r, g, b]));
        let mut hsv = stored.unwrap_or_else(|| {
            let fresh = rgb_to_hsv([r, g, b]);
            // A grey keeps the last hue.
            match self.hsv {
                Some([hue, ..]) if fresh[1] == 0.0 => [hue, fresh[1], fresh[2]],
                _ => fresh,
            }
        });

        let widest = ui.available_width().min(WHEEL_MOST);
        let side = match (room, self.rest) {
            (Some(room), Some(rest)) => (room - rest).clamp(widest.min(WHEEL_LEAST), widest),
            _ => widest,
        };
        let picked = if *shape == ColorField::Sliders {
            let mut next = color;
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), side),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    widgets::segmented(ui, &mut self.slider_mode, &[(0, "RGB"), (1, "HSV")], 2);
                    ui.add_space(theme::space::S);
                    if self.slider_mode == 0 {
                        let [mut r, mut g, mut b, a] = next.0.map(f32::from);
                        let mut changed = false;
                        for (label, val) in [("R", &mut r), ("G", &mut g), ("B", &mut b)] {
                            changed |= widgets::ValueBar {
                                label,
                                name: label,
                                suffix: "",
                                decimals: 0,
                                scale: widgets::Scale::Even,
                            }
                            .show(ui, val, 0.0..=255.0)
                            .changed();
                        }
                        if changed {
                            next = Rgba8([
                                r.round().clamp(0.0, 255.0) as u8,
                                g.round().clamp(0.0, 255.0) as u8,
                                b.round().clamp(0.0, 255.0) as u8,
                                a as u8,
                            ]);
                            canvas.tools_mut().choose_color(next);
                            self.hsv = None;
                        }
                    } else {
                        let mut h = hsv[0] * 360.0;
                        let mut s = hsv[1] * 100.0;
                        let mut v = hsv[2] * 100.0;
                        let mut changed = false;
                        changed |= widgets::ValueBar {
                            label: "H",
                            name: "H",
                            suffix: "°",
                            decimals: 0,
                            scale: widgets::Scale::Even,
                        }
                        .show(ui, &mut h, 0.0..=359.0)
                        .changed();
                        changed |= widgets::ValueBar {
                            label: "S",
                            name: "S",
                            suffix: "%",
                            decimals: 0,
                            scale: widgets::Scale::Even,
                        }
                        .show(ui, &mut s, 0.0..=100.0)
                        .changed();
                        changed |= widgets::ValueBar {
                            label: "V",
                            name: "V",
                            suffix: "%",
                            decimals: 0,
                            scale: widgets::Scale::Even,
                        }
                        .show(ui, &mut v, 0.0..=100.0)
                        .changed();
                        if changed {
                            let next_hsv = [
                                (h / 360.0).clamp(0.0, 1.0),
                                (s / 100.0).clamp(0.0, 1.0),
                                (v / 100.0).clamp(0.0, 1.0),
                            ];
                            let [nr, ng, nb] = hsv_to_rgb(next_hsv);
                            let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
                            next = Rgba8([byte(nr), byte(ng), byte(nb), next.0[3]]);
                            self.hsv = Some(next_hsv);
                            canvas.tools_mut().choose_color(next);
                        }
                    }
                    let mut alpha_pct = f32::from(next.0[3]) / 2.55;
                    let alpha_changed = widgets::ValueBar {
                        label: tr("opacity"),
                        name: tr("opacity"),
                        suffix: "%",
                        decimals: 0,
                        scale: widgets::Scale::Even,
                    }
                    .show(ui, &mut alpha_pct, 0.0..=100.0)
                    .changed();
                    if alpha_changed {
                        next.0[3] = (alpha_pct * 2.55).round().clamp(0.0, 255.0) as u8;
                        canvas.tools_mut().choose_color(next);
                    }
                    ui.add_space(theme::space::S);
                    let (preview, _) = ui
                        .allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
                    let painter = ui.painter();
                    let radius = CornerRadius::same(theme::radius::CONTROL);
                    painter.rect_filled(preview, radius, theme::base());
                    painter.rect_filled(preview, radius, rgba(next));
                    painter.rect_stroke(
                        preview,
                        radius,
                        Stroke::new(1.0, theme::border()),
                        egui::StrokeKind::Inside,
                    );
                },
            );
            next
        } else {
            let (rect, response) =
                ui.allocate_exact_size(Vec2::splat(side), Sense::click_and_drag());
            let center = rect.center();
            let outer = side * 0.5 - MARGIN;
            let thickness = (side * 0.11).max(10.0);
            let inner = outer - thickness - RING_GAP;
            let half = inner / std::f32::consts::SQRT_2;
            let square = Rect::from_center_size(center, Vec2::splat(half * 2.0));
            let corners = triangle(center, inner);
            let painter = ui.painter();

            let mut ring = Mesh::default();
            const SEGMENTS: u32 = 96;
            for step in 0..=SEGMENTS {
                let hue = step as f32 / SEGMENTS as f32;
                let color = color32(hsv_to_rgb([hue, 1.0, 1.0]));
                ring.vertices.push(Vertex {
                    pos: on_ring(center, hue, outer),
                    uv: WHITE_UV,
                    color,
                });
                ring.vertices.push(Vertex {
                    pos: on_ring(center, hue, outer - thickness),
                    uv: WHITE_UV,
                    color,
                });
                if step > 0 {
                    let base = step * 2;
                    ring.add_triangle(base - 2, base - 1, base);
                    ring.add_triangle(base - 1, base + 1, base);
                }
            }
            painter.add(egui::Shape::mesh(ring));

            let mut field = Mesh::default();
            const CELLS: u32 = 16;
            if *shape == ColorField::Triangle {
                // Rows from the hue corner, each colour exact at its vertex.
                let mut first_of_row = Vec::new();
                for a in 0..=CELLS {
                    first_of_row.push(field.vertices.len() as u32);
                    for b in 0..=CELLS - a {
                        let (hue, white) = (a as f32 / CELLS as f32, b as f32 / CELLS as f32);
                        let value = hue + white;
                        let saturation = if value > 0.0 { hue / value } else { 0.0 };
                        field.vertices.push(Vertex {
                            pos: blend(corners, [hue, white, 1.0 - value]),
                            uv: WHITE_UV,
                            color: color32(hsv_to_rgb([hsv[0], saturation, value])),
                        });
                    }
                }
                for a in 0..CELLS {
                    let (row, next) = (first_of_row[a as usize], first_of_row[a as usize + 1]);
                    for b in 0..CELLS - a {
                        field.add_triangle(row + b, row + b + 1, next + b);
                        if b + 1 < CELLS - a {
                            field.add_triangle(row + b + 1, next + b + 1, next + b);
                        }
                    }
                }
            }
            for row in (0..=CELLS).filter(|_| *shape == ColorField::Square) {
                for column in 0..=CELLS {
                    let (s, v) = (
                        column as f32 / CELLS as f32,
                        1.0 - row as f32 / CELLS as f32,
                    );
                    let pos =
                        square.min + egui::vec2(square.width() * s, square.height() * (1.0 - v));
                    field.vertices.push(Vertex {
                        pos,
                        uv: WHITE_UV,
                        color: color32(hsv_to_rgb([hsv[0], s, v])),
                    });
                    if row > 0 && column > 0 {
                        let at = |r: u32, c: u32| r * (CELLS + 1) + c;
                        field.add_triangle(
                            at(row - 1, column - 1),
                            at(row - 1, column),
                            at(row, column - 1),
                        );
                        field.add_triangle(
                            at(row - 1, column),
                            at(row, column),
                            at(row, column - 1),
                        );
                    }
                }
            }
            painter.add(egui::Shape::mesh(field));

            // The part pressed is where the press began, from its first frame:
            // egui tells a drag or a click only after the pointer has moved or
            // been let go, and the colour follows the pointer before that.
            let pressed = response.is_pointer_button_down_on();
            let origin = ui.input(|input| input.pointer.press_origin());
            if let (true, Some(pointer), Some(origin)) =
                (pressed, response.interact_pointer_pos(), origin)
            {
                if origin.distance(center) > inner + RING_GAP / 2.0 {
                    let offset = pointer - center;
                    hsv[0] =
                        (f32::atan2(-offset.y, offset.x) / std::f32::consts::TAU).rem_euclid(1.0);
                } else if *shape == ColorField::Triangle {
                    [hsv[1], hsv[2]] = saturation_value(pointer, corners);
                } else {
                    hsv[1] = ((pointer.x - square.left()) / square.width()).clamp(0.0, 1.0);
                    hsv[2] = (1.0 - (pointer.y - square.top()) / square.height()).clamp(0.0, 1.0);
                }
            }
            let marker = |at: Pos2| {
                painter.circle_stroke(at, MARKER, Stroke::new(3.0, Color32::from_black_alpha(170)));
                painter.circle_stroke(at, MARKER, Stroke::new(1.6, Color32::WHITE));
            };
            marker(on_ring(center, hsv[0], outer - thickness * 0.5));
            marker(match shape {
                ColorField::Square => egui::pos2(
                    square.left() + square.width() * hsv[1],
                    square.top() + square.height() * (1.0 - hsv[2]),
                ),
                ColorField::Triangle => blend(corners, weights(hsv[1], hsv[2])),
                ColorField::Sliders => center,
            });
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Other, true, tr("color-current"))
            });

            self.hsv = Some(hsv);
            let [r, g, b] =
                hsv_to_rgb(hsv).map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
            let picked = Rgba8([r, g, b, (alpha * 255.0).round() as u8]);
            // A press on the colour it already is chooses it too.
            if picked != color || pressed {
                canvas.tools_mut().choose_color(picked);
            }
            picked
        };

        ui.add_space(theme::space::S);
        let mut wheel_choice: u8 = match *shape {
            ColorField::Square => 0,
            ColorField::Triangle => 1,
            ColorField::Sliders => 2,
        };
        widgets::segmented(
            ui,
            &mut wheel_choice,
            &[
                (0, tr("color-field-square")),
                (1, tr("color-field-triangle")),
            ],
            2,
        );
        match wheel_choice {
            0 => *shape = ColorField::Square,
            1 => *shape = ColorField::Triangle,
            _ => {}
        }
        ui.add_space(theme::space::S);
        ui.horizontal(|ui| {
            // The current colour over the previous one; the rear one swaps.
            let (pair, _) = ui.allocate_exact_size(egui::vec2(68.0, 58.0), Sense::hover());
            let back =
                Rect::from_min_size(pair.min + egui::vec2(24.0, 22.0), egui::vec2(40.0, 34.0));
            let front = Rect::from_min_size(pair.min, egui::vec2(48.0, 42.0));
            let sub_color = canvas.tools().sub_color;
            // The rear swatch's corner under the current one is not its own:
            // a press there is on the current colour.
            let mut back_response =
                ui.interact(back, ui.id().with("previous colour"), Sense::click());
            let under_front = |at: Option<Pos2>| at.is_some_and(|at| front.contains(at));
            if !under_front(back_response.hover_pos()) {
                back_response = back_response.on_hover_text(tr("color-pair-tip"));
            }
            back_response.widget_info(|| {
                let names = [("current", hex(picked)), ("previous", hex(sub_color))];
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    tr_with("color-pair", &super::args(names)),
                )
            });
            // When transparent mode is active, clicking the front swatch
            // returns to painting with the current colour.
            let front_response = canvas.tools().transparent.then(|| {
                let response = ui.interact(front, ui.id().with("current colour"), Sense::click());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, tr("color-current"))
                });
                response
            });
            let painter = ui.painter();
            painter.rect(
                back,
                CornerRadius::same(theme::radius::CONTROL),
                rgba(sub_color),
                Stroke::new(1.0, theme::border()),
                egui::StrokeKind::Inside,
            );
            // The ring is on what strokes are made with.
            let front_ring = if canvas.tools().transparent {
                Stroke::new(1.0, theme::border())
            } else {
                Stroke::new(3.0, theme::accent_ink())
            };
            painter.rect(
                front,
                CornerRadius::same(theme::radius::CONTROL),
                rgba(picked),
                front_ring,
                egui::StrokeKind::Inside,
            );
            if front_response
                .as_ref()
                .is_some_and(egui::Response::has_focus)
            {
                crate::widgets::focus_ring(painter, front, theme::radius::CONTROL);
            }
            if back_response.has_focus() {
                crate::widgets::focus_ring(painter, back, theme::radius::CONTROL);
            }
            if front_response.is_some_and(|response| response.clicked()) {
                canvas.tools_mut().transparent = false;
            } else if back_response.clicked() && !under_front(back_response.interact_pointer_pos())
            {
                self.swap(canvas);
            }
            ui.vertical(|ui| {
                let label = ui.label(
                    egui::RichText::new(tr("color-current"))
                        .size(theme::SMALL)
                        .color(theme::muted()),
                );
                if let Some(typed) = self.hex_field(ui, picked, label.id) {
                    canvas.tools_mut().choose_color(typed);
                }
                ui.horizontal(|ui| {
                    transparent_swatch(ui, canvas);
                    pattern_button(ui, canvas, picked);
                    let sliders_on = *shape == ColorField::Sliders;
                    if slider_mode_button(ui, sliders_on).clicked() {
                        *shape = if sliders_on {
                            ColorField::Square
                        } else {
                            ColorField::Sliders
                        };
                    }
                });
            });
        });
        let rest = ui.cursor().min.y - top - side;
        if self.rest.is_none_or(|before| (before - rest).abs() > 0.5) {
            self.rest = Some(rest);
            ui.ctx().request_repaint();
        }
    }

    /// The colour as text, which takes a typed colour when Enter or Tab
    /// leaves it. Escape, or text that is not a colour, leaves the colour.
    fn hex_field(&mut self, ui: &mut Ui, picked: Rgba8, label: egui::Id) -> Option<Rgba8> {
        let id = ui.id().with("colour hex");
        let mut text = match &self.typing {
            Some(text) if ui.memory(|memory| memory.has_focus(id)) => text.clone(),
            _ => hex(picked),
        };
        let response = ui
            .add(
                egui::TextEdit::singleline(&mut text)
                    .id(id)
                    .desired_width(84.0)
                    .char_limit(9),
            )
            .labelled_by(label);
        if response.has_focus() {
            self.typing = Some(text);
            return None;
        }
        let typed = self.typing.take();
        if !response.lost_focus() || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            return None;
        }
        parse_hex(&typed?, picked.0[3])
    }
}

/// A pattern's name in the interface.
pub(super) fn pattern_name(pattern: Option<Pattern>) -> &'static str {
    let Some(pattern) = pattern else {
        return tr("pattern-none");
    };
    match PATTERNS
        .iter()
        .find(|preset| preset.pattern == pattern)
        .map(|preset| preset.id)
    {
        Some("dither-12") => tr("pattern-dither-12"),
        Some("dither-25") => tr("pattern-dither-25"),
        Some("checker-50") => tr("pattern-checker-50"),
        Some("dither-75") => tr("pattern-dither-75"),
        Some("dither-87") => tr("pattern-dither-87"),
        Some("horizontal-2") => tr("pattern-horizontal-2"),
        Some("vertical-2") => tr("pattern-vertical-2"),
        Some("diagonal-left") => tr("pattern-diagonal-left"),
        Some("diagonal-right") => tr("pattern-diagonal-right"),
        Some("crosshatch-4") => tr("pattern-crosshatch-4"),
        Some("diagonal-cross") => tr("pattern-diagonal-cross"),
        Some("polka-4") => tr("pattern-polka-4"),
        Some("halftone-4") => tr("pattern-halftone-4"),
        Some("brick-8") => tr("pattern-brick-8"),
        Some("weave-4") => tr("pattern-weave-4"),
        Some("stipple-8") => tr("pattern-stipple-8"),
        // Read from a settings file, perhaps of a later version.
        _ => tr("pattern-other"),
    }
}

/// `pattern` repeated over `rect` in opaque `color` over a contrasting
/// neutral backing, `cell` points to a pixel of it; solid colour for none.
fn paint_pattern(ui: &Ui, rect: Rect, pattern: Option<Pattern>, color: Rgba8, cell: f32) {
    let [r, g, b, _] = color.0;
    let ink = Color32::from_rgb(r, g, b);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let Some(pattern) = pattern else {
        painter.rect_filled(rect, CornerRadius::ZERO, ink);
        return;
    };
    // Contrast backing against the ink colour so light patterns stay visible
    // in Light theme and dark patterns stay visible in Dark theme.
    let luma = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    let backing = if luma > 140.0 {
        Color32::from_gray(42)
    } else {
        Color32::from_gray(236)
    };
    painter.rect_filled(rect, CornerRadius::ZERO, backing);
    let [columns, rows] = [rect.width(), rect.height()].map(|edge| (edge / cell).ceil() as i32);
    for y in 0..rows {
        for x in 0..columns {
            if pattern.paints(x, y) {
                let at = rect.min + egui::vec2(x as f32 * cell, y as f32 * cell);
                painter.rect_filled(
                    Rect::from_min_size(at, Vec2::splat(cell)),
                    CornerRadius::ZERO,
                    ink,
                );
            }
        }
    }
}

/// What the pen and fills paint through: a swatch of the pattern that
/// opens the patterns, each in the current colour.
fn pattern_button(ui: &mut Ui, canvas: &mut Canvas, picked: Rgba8) {
    let current = canvas.tools().pattern;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 16.0), Sense::click());
    let response = response.on_hover_text(tr("pattern-tip"));
    let label = tr_with(
        "pattern-button",
        &super::args([("name", pattern_name(current).to_owned())]),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &label));
    paint_pattern(ui, rect, current, picked, 2.0);
    let ring = if current.is_some() {
        Stroke::new(3.0, theme::accent_ink())
    } else {
        Stroke::new(1.0, theme::border())
    };
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::radius::SMALL),
        ring,
        egui::StrokeKind::Inside,
    );
    if response.has_focus() {
        crate::widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
    }
    let mut chosen = None;
    egui::Popup::from_toggle_button_response(&response)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            let choices = std::iter::once(None).chain(PATTERNS.iter().map(|p| Some(p.pattern)));
            egui::Grid::new("patterns")
                .spacing(Vec2::splat(theme::space::XS))
                .show(ui, |ui| {
                    for (index, pattern) in choices.enumerate() {
                        if pattern_choice(ui, pattern, picked, pattern == current).clicked() {
                            chosen = Some(pattern);
                        }
                        if index % 4 == 3 {
                            ui.end_row();
                        }
                    }
                });
        });
    if let Some(pattern) = chosen {
        canvas.tools_mut().pattern = pattern;
        egui::Popup::close_all(ui.ctx());
    }
}

/// Compact toggle for switching between the wheel and RGB/HSV sliders,
/// matching the 16pt height of the transparent and pattern swatches beside it.
fn slider_mode_button(ui: &mut Ui, on: bool) -> egui::Response {
    let label = tr("color-sliders");
    let font = egui::FontId::proportional(theme::SMALL);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, theme::text());
    let width = (galley.size().x + 12.0).max(40.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, 16.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, label));
    let fill = if response.hovered() {
        theme::hover()
    } else {
        theme::control()
    };
    let ring = if on {
        Stroke::new(2.0, theme::accent_ink())
    } else {
        Stroke::new(1.0, theme::border())
    };
    let radius = CornerRadius::same(theme::radius::SMALL);
    ui.painter()
        .rect(rect, radius, fill, ring, egui::StrokeKind::Inside);
    let ink = if on {
        theme::accent_ink()
    } else {
        theme::text()
    };
    let text_pos = egui::pos2(
        rect.center().x - galley.size().x * 0.5,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, ink);
    if response.has_focus() {
        crate::widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
    }
    response
}

/// One of the patterns to choose from, ringed when it is chosen.
fn pattern_choice(ui: &mut Ui, pattern: Option<Pattern>, color: Rgba8, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    let name = pattern_name(pattern);
    let response = response.on_hover_text(name);
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
    paint_pattern(ui, rect.shrink(2.0), pattern, color, 3.0);
    let ring = if on {
        Stroke::new(3.0, theme::accent_ink())
    } else {
        Stroke::new(1.0, theme::border())
    };
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::radius::SMALL),
        ring,
        egui::StrokeKind::Inside,
    );
    if response.has_focus() {
        crate::widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
    }
    response
}

/// The transparent colour: a checkered swatch that is ringed while the
/// brush erases, and turns that on and off.
fn transparent_swatch(ui: &mut Ui, canvas: &mut Canvas) {
    let on = canvas.tools().transparent;
    let (rect, response) = ui.allocate_exact_size(egui::vec2(32.0, 16.0), Sense::click());
    let response = response.on_hover_text(tr("color-transparent-tip"));
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            true,
            on,
            tr("color-transparent"),
        )
    });
    let painter = ui.painter().with_clip_rect(rect);
    let cell = 8.0;
    for row in 0..2 {
        for column in 0..4 {
            let shade = if (row + column) % 2 == 0 { 255 } else { 204 };
            painter.rect_filled(
                Rect::from_min_size(
                    rect.min + egui::vec2(column as f32 * cell, row as f32 * cell),
                    egui::Vec2::splat(cell),
                ),
                CornerRadius::ZERO,
                egui::Color32::from_gray(shade),
            );
        }
    }
    let ring = if on {
        Stroke::new(3.0, theme::accent_ink())
    } else {
        Stroke::new(1.0, theme::border())
    };
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(theme::radius::SMALL),
        ring,
        egui::StrokeKind::Inside,
    );
    if response.has_focus() {
        crate::widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
    }
    if response.clicked() {
        canvas.tools_mut().transparent = !on;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pattern_button_opens_the_patterns_and_chooses_one() {
        use egui::accesskit::{Role, TreeUpdate};
        use egui::{Event, Modifiers, PointerButton, RawInput};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut dock = ColorDock::default();
        let mut shape = ColorField::Square;
        let mut frame = |canvas: &mut Canvas, events: Vec<Event>| -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 700.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| dock.show(ui, canvas, &mut shape, Some(600.0)));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let find = |tree: &TreeUpdate, role: Role, label: &str| {
            tree.nodes
                .iter()
                .find(|(_, node)| node.role() == role && node.label() == Some(label))
                .and_then(|(_, node)| node.bounds())
                .map(|bounds| {
                    Pos2::new(
                        ((bounds.x0 + bounds.x1) / 2.0) as f32,
                        ((bounds.y0 + bounds.y1) / 2.0) as f32,
                    )
                })
        };
        let click = |canvas: &mut Canvas,
                     frame: &mut dyn FnMut(&mut Canvas, Vec<Event>) -> TreeUpdate,
                     at: Pos2| {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            for events in [
                vec![Event::PointerMoved(at)],
                vec![press(true)],
                vec![press(false)],
            ] {
                frame(canvas, events);
            }
            frame(canvas, Vec::new())
        };
        frame(&mut canvas, Vec::new());
        let tree = frame(&mut canvas, Vec::new());
        let solid = tr_with(
            "pattern-button",
            &crate::ui::args([("name", tr("pattern-none").to_owned())]),
        );
        let button = find(&tree, Role::Button, &solid).expect("the pattern button");
        assert!(
            find(&tree, Role::RadioButton, tr("pattern-checker-50")).is_none(),
            "the patterns are shut"
        );
        click(&mut canvas, &mut frame, button);
        // Once laid out: a popup's first frame only measures it.
        let tree = frame(&mut canvas, Vec::new());
        assert!(find(&tree, Role::RadioButton, tr("pattern-none")).is_some());
        let checker = find(&tree, Role::RadioButton, tr("pattern-checker-50"))
            .expect("the patterns are open");
        let tree = click(&mut canvas, &mut frame, checker);
        assert_eq!(
            canvas.tools().pattern,
            Some(ugu_core::pattern::PATTERNS[2].pattern)
        );
        let named = tr_with(
            "pattern-button",
            &crate::ui::args([("name", tr("pattern-checker-50").to_owned())]),
        );
        assert!(find(&tree, Role::Button, &named).is_some());
        assert!(
            find(&tree, Role::RadioButton, tr("pattern-none")).is_none(),
            "chosen, it shuts"
        );
    }

    #[test]
    fn a_click_on_the_current_colour_does_not_swap_it() {
        use egui::accesskit::{Role, TreeUpdate};
        use egui::{Event, Modifiers, PointerButton, RawInput};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut dock = ColorDock::default();
        let mut shape = ColorField::Square;
        let mut frame = |canvas: &mut Canvas, events: Vec<Event>| -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 700.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| dock.show(ui, canvas, &mut shape, Some(600.0)));
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut canvas, Vec::new());
        let tree = frame(&mut canvas, Vec::new());
        // The pair's button is the rear swatch; its top left is under the
        // current colour's lower right corner.
        let (_, pair) = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Button && node.label().is_some_and(|label| label.contains('#'))
            })
            .expect("the colour pair");
        let bounds = pair.bounds().unwrap();
        let click = |at: Pos2| {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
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
        let color = canvas.tools().color;
        let covered = Pos2::new(bounds.x0 as f32 + 4.0, bounds.y0 as f32 + 4.0);
        for events in click(covered) {
            frame(&mut canvas, events);
        }
        assert_eq!(
            canvas.tools().color,
            color,
            "the current colour was clicked"
        );
        let rear = Pos2::new(bounds.x1 as f32 - 4.0, bounds.y1 as f32 - 4.0);
        for events in click(rear) {
            frame(&mut canvas, events);
        }
        assert_ne!(
            canvas.tools().color,
            color,
            "the previous colour was clicked"
        );
    }

    #[test]
    fn the_triangle_gives_saturation_and_value_as_2_2_13_s() {
        let corners = triangle(Pos2::new(100.0, 100.0), 60.0);
        let close = |[s, v]: [f32; 2], [ws, wv]: [f32; 2]| {
            assert!((s - ws).abs() < 1e-4 && (v - wv).abs() < 1e-4, "{s} {v}");
        };
        close(saturation_value(corners[0], corners), [1.0, 1.0]);
        close(saturation_value(corners[1], corners), [0.0, 1.0]);
        // Black has no saturation to speak of.
        assert!(saturation_value(corners[2], corners)[1].abs() < 1e-4);
        for [s, v] in [[0.3, 0.8], [0.9, 0.2], [0.5, 0.5]] {
            close(
                saturation_value(blend(corners, weights(s, v)), corners),
                [s, v],
            );
        }
        // Past the hue corner the drag stays on it.
        close(
            saturation_value(corners[0] + egui::vec2(40.0, 0.0), corners),
            [1.0, 1.0],
        );
    }

    #[test]
    fn hsv_round_trips_through_rgb() {
        for rgb in [
            [1.0, 0.0, 0.0],
            [0.2, 0.6, 0.4],
            [0.5, 0.5, 0.5],
            [0.0, 0.0, 0.0],
            [0.9, 0.1, 0.8],
        ] {
            let back = hsv_to_rgb(rgb_to_hsv(rgb));
            for axis in 0..3 {
                assert!((back[axis] - rgb[axis]).abs() < 1e-5, "{rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn swapping_exchanges_main_and_sub_color_independently() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([8, 8]), |_| {});
        let red = Rgba8([255, 0, 0, 255]);
        let blue = Rgba8([0, 0, 255, 255]);
        let green = Rgba8([0, 255, 0, 255]);
        canvas.tools_mut().choose_color(red);
        assert_eq!(canvas.tools().sub_color, Rgba8([255, 255, 255, 255]));
        // Changing main color leaves sub_color untouched (CSP behavior).
        canvas.tools_mut().choose_color(blue);
        assert_eq!(canvas.tools().sub_color, Rgba8([255, 255, 255, 255]));
        let mut dock = ColorDock::default();
        dock.swap(&mut canvas);
        assert_eq!(canvas.tools().color, Rgba8([255, 255, 255, 255]));
        assert_eq!(canvas.tools().sub_color, blue);
        canvas.tools_mut().choose_color(green);
        assert_eq!(canvas.tools().sub_color, blue);
        dock.swap(&mut canvas);
        assert_eq!(canvas.tools().color, blue);
        assert_eq!(canvas.tools().sub_color, green);
    }

    /// The dock alone in a window, pressed and dragged as a mouse does.
    struct Wheel {
        ctx: egui::Context,
        canvas: Canvas,
        dock: ColorDock,
        shape: ColorField,
        area: Rect,
    }

    impl Wheel {
        fn new(color: Rgba8) -> Self {
            let mut canvas = Canvas::new(ugu_core::document::Document::new([8, 8]), |_| {});
            canvas.tools_mut().color = color;
            let mut wheel = Self {
                ctx: egui::Context::default(),
                canvas,
                dock: ColorDock::default(),
                shape: ColorField::Square,
                area: Rect::NOTHING,
            };
            wheel.frame(Vec::new());
            wheel
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 600.0))),
                events,
                ..egui::RawInput::default()
            };
            let Self {
                ctx,
                canvas,
                dock,
                shape,
                area,
            } = self;
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    *area = Rect::from_min_size(
                        ui.cursor().min,
                        Vec2::splat(ui.available_width().min(WHEEL_MOST)),
                    );
                    dock.show(ui, canvas, shape, None);
                });
            });
            output.textures_delta.clear();
        }

        fn button(at: Pos2, pressed: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }
        }

        /// Presses at `from`, moves to `to` in steps and lets go.
        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.frame(vec![egui::Event::PointerMoved(from)]);
            self.frame(vec![Self::button(from, true)]);
            for step in 1..=4 {
                let at = from + (to - from) * (step as f32 / 4.0);
                self.frame(vec![egui::Event::PointerMoved(at)]);
            }
            self.frame(vec![Self::button(to, false)]);
            self.frame(Vec::new());
        }

        /// Presses and lets go at `at`, a frame apart, without moving.
        fn click(&mut self, at: Pos2) {
            self.frame(vec![egui::Event::PointerMoved(at)]);
            self.frame(vec![Self::button(at, true)]);
            self.frame(Vec::new());
            self.frame(vec![Self::button(at, false)]);
            self.frame(Vec::new());
        }

        fn hsv(&self) -> [f32; 3] {
            let [r, g, b, _] = self
                .canvas
                .tools()
                .color
                .0
                .map(|channel| f32::from(channel) / 255.0);
            rgb_to_hsv([r, g, b])
        }
    }

    #[test]
    fn pressing_the_colour_it_already_is_chooses_it_over_the_transparent_one() {
        let black = Rgba8([0, 0, 0, 255]);
        let mut wheel = Wheel::new(black);
        wheel.canvas.tools_mut().transparent = true;
        let center = wheel.area.center();
        let side = wheel.area.width();
        let thickness = (side * 0.11).max(10.0);
        let corner = (side * 0.5 - MARGIN - thickness - RING_GAP) / std::f32::consts::SQRT_2;
        // The square's bottom edge is black at any saturation.
        wheel.click(center + Vec2::new(0.0, corner - 0.2));
        assert_eq!(wheel.canvas.tools().color, black);
        assert!(!wheel.canvas.tools().transparent);
    }

    #[test]
    fn pressing_the_square_after_the_ring_keeps_the_hue_and_the_other_way_round() {
        let mut wheel = Wheel::new(Rgba8([255, 200, 0, 255]));
        let center = wheel.area.center();
        let side = wheel.area.width();
        let outer = side * 0.5 - MARGIN;
        let thickness = (side * 0.11).max(10.0);
        let ring = outer - thickness * 0.5;
        // Cyan, on the left of the ring.
        wheel.drag(
            center + Vec2::new(-ring, 10.0),
            center + Vec2::new(-ring, 0.0),
        );
        let hue = wheel.hsv()[0];
        assert!((hue - 0.5).abs() < 0.02, "{hue}");
        // Near the square's top right, where the ring's angle is orange.
        let corner = (outer - thickness - RING_GAP) / std::f32::consts::SQRT_2;
        wheel.click(center + Vec2::new(corner - 6.0, -(corner - 6.0)));
        let [hue, saturation, value] = wheel.hsv();
        assert!(
            (hue - 0.5).abs() < 0.02,
            "the square took the ring's hue: {hue}"
        );
        assert!(saturation > 0.9 && value > 0.9, "{saturation} {value}");
        // Back on the ring, at the top: green, keeping saturation and value.
        wheel.click(center + Vec2::new(0.0, -ring));
        let [hue, saturation, value] = wheel.hsv();
        assert!((hue - 0.25).abs() < 0.02, "{hue}");
        assert!(
            saturation > 0.9 && value > 0.9,
            "the ring moved the square: {saturation} {value}"
        );
    }

    #[test]
    fn a_typed_colour_reads_as_2_2_13_names_it() {
        assert_eq!(parse_hex("#80FF0000", 255), Some(Rgba8([255, 0, 0, 128])));
        assert_eq!(parse_hex(" 00ff7f ", 64), Some(Rgba8([0, 255, 127, 64])));
        for wrong in ["", "#", "#12345", "#1234567", "#GG0000", "#+1FF00"] {
            assert_eq!(parse_hex(wrong, 255), None, "{wrong}");
        }
    }
}
