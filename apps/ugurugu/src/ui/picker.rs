// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The colour picker of the dialogs and the layer panel: the colour, a
//! plane of saturation and brightness, a bar of hues, a bar of opacity and
//! a number for each channel. egui's own picker gives its parts no names
//! for screen readers and no keys; each part here has both.

use egui::epaint::{Vertex, WHITE_UV};
use egui::{Color32, CornerRadius, Mesh, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

use super::color::{color32, hsv_to_rgb, rgb_to_hsv};
use crate::i18n::tr;
use crate::{theme, widgets};

const WIDEST: f32 = 240.0;
const PLANE_HEIGHT: f32 = 128.0;
const BAR_HEIGHT: f32 = 16.0;
const MARKER: f32 = 5.0;
const CHECK: f32 = 8.0;
/// What one arrow key moves the plane by, of its width or height.
const KEY_STEP: f32 = 0.01;
const LETTER_WIDTH: f32 = 8.0;
const FIELD_LEAST: f32 = 40.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Alpha {
    /// The alpha is left as it is and has no control.
    Opaque,
    /// The alpha is shown in the preview swatch over checkers, without an
    /// extra opacity slider when the caller renders its own.
    Preview,
    Shown,
}

/// Shows the picker for `color`, straight RGBA, and returns whether it
/// changed. The colour is written only when a part is used, so one that is
/// only shown stays exactly what it was.
pub fn show(ui: &mut Ui, color: &mut [u8; 4], alpha: Alpha) -> bool {
    let before = *color;
    let id = ui.id().with("colour picker");
    let remembered = ui.data(|data| data.get_temp::<[f32; 3]>(id));
    let [r, g, b, _] = *color;
    let mut hsv = hsv_of([r, g, b], remembered);
    let shown = hsv;
    ui.vertical(|ui| {
        let width = ui.available_width().min(WIDEST);
        let sample = ui.allocate_exact_size(egui::vec2(width, BAR_HEIGHT), Sense::hover());
        plane(ui, &mut hsv, width);
        hue(ui, &mut hsv, width);
        if hsv != shown {
            [color[0], color[1], color[2]] = bytes(hsv);
        }
        if alpha == Alpha::Shown {
            opacity(ui, color, width);
        }
        channels(ui, color, alpha, width);
        // Painted last, with what the parts under it made of the colour.
        let [r, g, b, a] = *color;
        let a = if alpha == Alpha::Opaque { u8::MAX } else { a };
        let painter = ui.painter();
        checkers(painter, sample.0);
        painter.rect_filled(
            sample.0,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(r, g, b, a),
        );
        outline(painter, sample.0);
    });
    let [r, g, b, _] = *color;
    let hsv = hsv_of([r, g, b], Some(hsv));
    ui.data_mut(|data| data.insert_temp(id, hsv));
    *color != before
}

fn bytes(hsv: [f32; 3]) -> [u8; 3] {
    hsv_to_rgb(hsv).map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The hue, saturation and value shown for `rgb`: the ones `remembered` if
/// they still make that colour, since many do; otherwise the colour's own,
/// with the remembered hue for a grey, which has none, and the remembered
/// saturation too for black.
fn hsv_of(rgb: [u8; 3], remembered: Option<[f32; 3]>) -> [f32; 3] {
    if let Some(hsv) = remembered
        && bytes(hsv) == rgb
    {
        return hsv;
    }
    let [hue, saturation, value] = rgb_to_hsv(rgb.map(|channel| f32::from(channel) / 255.0));
    match remembered {
        Some([kept_hue, kept_saturation, _]) if value == 0.0 => [kept_hue, kept_saturation, 0.0],
        Some([kept_hue, ..]) if saturation == 0.0 => [kept_hue, 0.0, value],
        _ => [hue, saturation, value],
    }
}

/// The arrow keys pressed while `response` has the focus: right less left,
/// and up less down. A press gives it the focus, which egui leaves where it
/// was, so that the keys go on from where the pointer let go.
fn arrows(ui: &Ui, response: &Response) -> [f32; 2] {
    if !ui.is_enabled() {
        return [0.0; 2];
    }
    if response.is_pointer_button_down_on() {
        response.request_focus();
    }
    if !response.has_focus() {
        return [0.0; 2];
    }
    ui.input(|input| {
        let pressed = |key| f32::from(u8::from(input.key_pressed(key)));
        [
            pressed(egui::Key::ArrowRight) - pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowUp) - pressed(egui::Key::ArrowDown),
        ]
    })
}

fn outline(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
}

fn marker(painter: &egui::Painter, shape: Rect, round: bool) {
    let radius = if round {
        CornerRadius::same(MARKER as u8)
    } else {
        CornerRadius::same(2)
    };
    for stroke in [
        Stroke::new(3.0, Color32::from_black_alpha(170)),
        Stroke::new(1.6, Color32::WHITE),
    ] {
        painter.rect_stroke(shape, radius, stroke, egui::StrokeKind::Middle);
    }
}

fn checkers(painter: &egui::Painter, rect: Rect) {
    let painter = painter.with_clip_rect(rect);
    let columns = (rect.width() / CHECK).ceil() as u32;
    let rows = (rect.height() / CHECK).ceil() as u32;
    for row in 0..rows {
        for column in 0..columns {
            let shade = if (row + column) % 2 == 0 { 255 } else { 204 };
            painter.rect_filled(
                Rect::from_min_size(
                    rect.min + egui::vec2(column as f32 * CHECK, row as f32 * CHECK),
                    Vec2::splat(CHECK),
                ),
                CornerRadius::ZERO,
                Color32::from_gray(shade),
            );
        }
    }
}

fn plane(ui: &mut Ui, hsv: &mut [f32; 3], width: f32) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, PLANE_HEIGHT), Sense::click_and_drag());
    widgets::keep_arrows(ui.ctx(), response.id, true, true);
    if ui.is_enabled()
        && let Some(pointer) = response.interact_pointer_pos()
    {
        hsv[1] = ((pointer.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
        hsv[2] = (1.0 - (pointer.y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
    }
    let [across, up] = arrows(ui, &response);
    hsv[1] = (hsv[1] + across * KEY_STEP).clamp(0.0, 1.0);
    hsv[2] = (hsv[2] + up * KEY_STEP).clamp(0.0, 1.0);

    const CELLS: u32 = 16;
    let mut mesh = Mesh::default();
    for row in 0..=CELLS {
        for column in 0..=CELLS {
            let (s, v) = (
                column as f32 / CELLS as f32,
                1.0 - row as f32 / CELLS as f32,
            );
            mesh.vertices.push(Vertex {
                pos: rect.min + egui::vec2(rect.width() * s, rect.height() * (1.0 - v)),
                uv: WHITE_UV,
                color: color32(hsv_to_rgb([hsv[0], s, v])),
            });
            if row > 0 && column > 0 {
                let at = |row: u32, column: u32| row * (CELLS + 1) + column;
                mesh.add_triangle(
                    at(row - 1, column - 1),
                    at(row - 1, column),
                    at(row, column - 1),
                );
                mesh.add_triangle(at(row - 1, column), at(row, column), at(row, column - 1));
            }
        }
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.add(egui::Shape::mesh(mesh));
    outline(&painter, rect);
    let center = Pos2::new(
        rect.left() + rect.width() * hsv[1],
        rect.top() + rect.height() * (1.0 - hsv[2]),
    );
    marker(
        &painter,
        Rect::from_center_size(center, Vec2::splat(MARKER * 2.0)),
        true,
    );
    if response.has_focus() {
        widgets::focus_ring(ui.painter(), rect, 0);
    }
    let percent = |part: f32| (part * 100.0).round();
    let value = format!("{}%, {}%", percent(hsv[1]), percent(hsv[2]));
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        let mut info =
            egui::WidgetInfo::labeled(egui::WidgetType::Slider, enabled, tr("picker-plane"));
        info.current_text_value = Some(value.clone());
        info
    });
}

/// A bar `width` wide, coloured by `color_at` from its left (0) to its
/// right (1), with its marker at `at`. Returns the place the pointer is
/// pressing, if it is, and the arrow keys pressed: right less left.
fn bar(
    ui: &mut Ui,
    width: f32,
    at: f32,
    checkered: bool,
    color_at: impl Fn(f32) -> Color32,
) -> (Response, Option<f32>, f32) {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, BAR_HEIGHT), Sense::click_and_drag());
    widgets::keep_arrows(ui.ctx(), response.id, true, false);
    let pressed = ui
        .is_enabled()
        .then(|| response.interact_pointer_pos())
        .flatten()
        .map(|pointer| ((pointer.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0));
    let [across, _] = arrows(ui, &response);

    // The six pure hues fall on steps, so each is painted exactly.
    const STEPS: u32 = 24;
    let painter = ui.painter().with_clip_rect(rect);
    if checkered {
        checkers(&painter, rect);
    }
    let mut mesh = Mesh::default();
    for step in 0..=STEPS {
        let t = step as f32 / STEPS as f32;
        let x = rect.left() + rect.width() * t;
        for y in [rect.top(), rect.bottom()] {
            mesh.vertices.push(Vertex {
                pos: Pos2::new(x, y),
                uv: WHITE_UV,
                color: color_at(t),
            });
        }
        if step > 0 {
            let base = step * 2;
            mesh.add_triangle(base - 2, base - 1, base);
            mesh.add_triangle(base - 1, base + 1, base);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    outline(&painter, rect);
    let x = rect.left() + rect.width() * pressed.unwrap_or(at);
    marker(
        &painter,
        Rect::from_center_size(
            Pos2::new(x, rect.center().y),
            egui::vec2(MARKER, rect.height() - 3.0),
        ),
        false,
    );
    if response.has_focus() {
        widgets::focus_ring(ui.painter(), rect, 0);
    }
    (response, pressed, across)
}

fn hue(ui: &mut Ui, hsv: &mut [f32; 3], width: f32) {
    let (response, pressed, across) = bar(ui, width, hsv[0], false, |hue| {
        color32(hsv_to_rgb([hue, 1.0, 1.0]))
    });
    if let Some(pressed) = pressed {
        hsv[0] = pressed;
    }
    hsv[0] = (hsv[0] + across / 360.0).clamp(0.0, 1.0);
    let enabled = ui.is_enabled();
    let degrees = f64::from((hsv[0] * 360.0).round());
    response.widget_info(|| egui::WidgetInfo::slider(enabled, degrees, tr("picker-hue")));
}

fn opacity(ui: &mut Ui, color: &mut [u8; 4], width: f32) {
    let [r, g, b, a] = *color;
    let (response, pressed, across) = bar(ui, width, f32::from(a) / 255.0, true, |alpha| {
        Color32::from_rgba_unmultiplied(r, g, b, (alpha * 255.0).round() as u8)
    });
    let percent = |alpha: u8| (f32::from(alpha) / 2.55).round();
    if let Some(pressed) = pressed {
        color[3] = (pressed * 255.0).round() as u8;
    }
    if across != 0.0 {
        color[3] = ((percent(color[3]) + across).clamp(0.0, 100.0) * 2.55).round() as u8;
    }
    let enabled = ui.is_enabled();
    let shown = f64::from(percent(color[3]));
    response.widget_info(|| egui::WidgetInfo::slider(enabled, shown, tr("opacity")));
}

fn channels(ui: &mut Ui, color: &mut [u8; 4], alpha: Alpha, width: f32) {
    let names = [
        ("R", "picker-red"),
        ("G", "picker-green"),
        ("B", "picker-blue"),
        ("A", "opacity"),
    ];
    let count = if alpha == Alpha::Shown { 4 } else { 3 };
    ui.horizontal(|ui| {
        let gap = theme::space::XS;
        ui.spacing_mut().item_spacing.x = gap;
        let taken = count as f32 * (LETTER_WIDTH + gap) + (count - 1) as f32 * gap;
        let field = ((width - taken) / count as f32).max(FIELD_LEAST);
        for (channel, (letter, name)) in color.iter_mut().zip(names).take(count) {
            ui.allocate_ui_with_layout(
                egui::vec2(LETTER_WIDTH, theme::CONTROL_HEIGHT),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(LETTER_WIDTH);
                    widgets::field_label(ui, letter);
                },
            );
            let mut value = f32::from(*channel);
            widgets::number(ui, &mut value, 0.0..=255.0, "", 0, field, tr(name));
            *channel = value.round() as u8;
        }
    });
}

#[cfg(test)]
mod tests {
    use egui::accesskit::{Node, Role, TreeUpdate};
    use egui::{Event, Modifiers, PointerButton, RawInput};

    use super::*;

    struct Shown {
        ctx: egui::Context,
        color: [u8; 4],
        alpha: Alpha,
    }

    impl Shown {
        fn new(color: [u8; 4], alpha: Alpha) -> Self {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut shown = Self { ctx, color, alpha };
            shown.frame(Vec::new());
            shown
        }

        fn frame(&mut self, events: Vec<Event>) -> TreeUpdate {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 400.0))),
                events,
                focused: true,
                ..RawInput::default()
            };
            let (color, alpha) = (&mut self.color, self.alpha);
            let mut output = self.ctx.run_ui(input, |ui| {
                show(ui, color, alpha);
            });
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        }

        fn part(&mut self, name: &str, role: Role) -> Node {
            let tree = self.frame(Vec::new());
            tree.nodes
                .into_iter()
                .map(|(_, node)| node)
                .find(|node| node.role() == role && node.label() == Some(name))
                .unwrap_or_else(|| panic!("no {role:?} named {name}"))
        }

        /// Clicks `along` the width of the part, which then has the focus.
        fn click(&mut self, name: &str, along: f64) {
            let bounds = self.part(name, Role::Slider).bounds().unwrap();
            let at = Pos2::new(
                (bounds.x0 + (bounds.x1 - bounds.x0) * along) as f32,
                ((bounds.y0 + bounds.y1) / 2.0) as f32,
            );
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
                vec![],
            ] {
                self.frame(events);
            }
        }

        fn key(&mut self, key: egui::Key) {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
            self.frame(Vec::new());
        }
    }

    #[test]
    fn every_part_has_a_name() {
        let mut shown = Shown::new([200, 100, 50, 128], Alpha::Shown);
        let tree = shown.frame(Vec::new());
        let mut names: Vec<(Role, String)> = tree
            .nodes
            .iter()
            .filter(|(_, node)| matches!(node.role(), Role::Slider | Role::SpinButton))
            .map(|(_, node)| (node.role(), node.label().unwrap_or_default().to_owned()))
            .collect();
        names.sort();
        let mut expected: Vec<(Role, String)> = [
            (Role::Slider, "picker-plane"),
            (Role::Slider, "picker-hue"),
            (Role::Slider, "opacity"),
            (Role::SpinButton, "picker-red"),
            (Role::SpinButton, "picker-green"),
            (Role::SpinButton, "picker-blue"),
            (Role::SpinButton, "opacity"),
        ]
        .map(|(role, key)| (role, tr(key).to_owned()))
        .to_vec();
        expected.sort();
        assert_eq!(names, expected);
        assert!(names.iter().all(|(_, name)| !name.is_empty()));
    }

    #[test]
    fn an_opaque_colour_has_no_opacity_parts() {
        let mut shown = Shown::new([200, 100, 50, 255], Alpha::Opaque);
        let tree = shown.frame(Vec::new());
        let opacity = tr("opacity");
        assert!(
            tree.nodes
                .iter()
                .all(|(_, node)| node.label() != Some(opacity))
        );
    }

    #[test]
    fn a_colour_only_shown_stays_what_it_was() {
        for red in (0..=255).step_by(5) {
            for green in (0..=255).step_by(15) {
                let color = [red, green, 255 - red, 7];
                let mut shown = Shown::new(color, Alpha::Shown);
                shown.frame(Vec::new());
                assert_eq!(shown.color, color);
            }
        }
    }

    #[test]
    fn the_bars_and_the_plane_take_a_press_and_the_arrow_keys() {
        let mut shown = Shown::new([255, 0, 0, 255], Alpha::Shown);
        // A third of the way along the hues is green.
        shown.click(tr("picker-hue"), 1.0 / 3.0);
        let [r, g, b, _] = shown.color;
        assert!(g == 255 && r < 8 && b < 8, "{:?}", shown.color);
        let hue = |shown: &mut Shown| {
            shown
                .part(tr("picker-hue"), Role::Slider)
                .numeric_value()
                .unwrap()
        };
        let before = hue(&mut shown);
        shown.key(egui::Key::ArrowRight);
        assert_eq!(hue(&mut shown), before + 1.0);

        shown.click(tr("opacity"), 0.5);
        assert!((126..=129).contains(&shown.color[3]), "{:?}", shown.color);
        shown.key(egui::Key::ArrowLeft);
        assert_eq!(shown.color[3], 125, "49% of 255");

        // The middle of the plane's left edge: no saturation, half as bright.
        shown.click(tr("picker-plane"), 0.0);
        let [r, g, b, _] = shown.color;
        assert!(
            r == g && g == b && (126..=129).contains(&r),
            "{:?}",
            shown.color
        );
        let grey = r;
        shown.key(egui::Key::ArrowUp);
        assert!(shown.color[0] > grey, "{:?}", shown.color);
    }

    #[test]
    fn a_grey_keeps_the_hue_and_black_the_saturation_too() {
        let green = rgb_to_hsv([0.0, 1.0, 0.0]);
        assert_eq!(hsv_of([0, 255, 0], None), green);
        assert_eq!(hsv_of([128, 128, 128], Some(green))[0], green[0]);
        assert_eq!(hsv_of([0, 0, 0], Some([0.4, 0.7, 0.2])), [0.4, 0.7, 0.0]);
        // Remembered values are kept while they still make the colour.
        let remembered = [1.0, 0.0, 1.0];
        assert_eq!(hsv_of([255, 255, 255], Some(remembered)), remembered);
    }
}
