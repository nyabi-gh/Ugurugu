// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Controls drawn the way 2.2.13's style sheet draws them: tool buttons with
//! an amber checked state, thin sliders with a round handle, and number
//! fields without arrows.

use egui::{Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::icons::{self, Glyph};
use crate::theme;

/// Whether controls in `ui` are enabled. egui temporarily disables `ui`
/// during a new `Area`/`Modal`'s first-frame sizing pass, so treat sizing
/// passes as enabled to keep AccessKit click actions intact on frame 1.
fn ui_enabled(ui: &Ui) -> bool {
    ui.is_enabled() || ui.is_sizing_pass()
}

pub const TOOL_SIZE: f32 = 34.;

/// A tool rail button: the glyph alone, filled with the accent while it is
/// the current tool; `name` and `shortcut` show on hover.
pub fn tool_button(
    ui: &mut Ui,
    glyph: Glyph,
    name: &str,
    shortcut: &str,
    checked: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(TOOL_SIZE), Sense::click_and_drag());
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, checked, name));
    let (fill, ink) = if checked {
        let fill = if response.hovered() {
            theme::accent_pressed()
        } else {
            theme::accent()
        };
        (fill, theme::accent_text())
    } else if response.hovered() {
        (theme::hover(), theme::text())
    } else {
        (Color32::TRANSPARENT, theme::text())
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(theme::radius::CONTROL), fill);
    // Outside, as an amber fill would hide a ring in the accent inside it.
    if response.has_focus() {
        focus_ring(painter, rect, theme::radius::CONTROL);
    }
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(20.0)),
        glyph,
        ink,
        0.0,
    );
    response.on_hover_text(format!(
        "{}\n{}",
        with_key(name, shortcut),
        crate::i18n::tr("tool-order-tip")
    ))
}

/// The ring keyboard focus draws 2 points outside a control whose corners
/// are `radius`.
pub fn focus_ring(painter: &egui::Painter, rect: Rect, radius: u8) {
    painter.rect_stroke(
        rect.expand(2.0),
        CornerRadius::same(radius + 2),
        Stroke::new(1.0, theme::accent_ink()),
        StrokeKind::Outside,
    );
}

/// A colour chip and its hex code in a control-sized box, which opens a
/// picker shown by the caller while `open`; the alpha is written only when
/// not opaque.
pub fn color_swatch(ui: &mut Ui, color: Color32, label: &str, open: bool) -> Response {
    let hex = hex_code(color);
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(120.0, theme::CONTROL_HEIGHT), Sense::click());
    let enabled = ui.is_enabled();
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, format!("{label} {hex}"))
    });
    let painter = ui.painter();
    let edge = if enabled && (response.hovered() || open) {
        theme::disabled()
    } else {
        theme::border()
    };
    painter.rect(
        rect,
        CornerRadius::same(theme::radius::CONTROL),
        theme::control(),
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let chip = Rect::from_center_size(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::vec2(18.0, 18.0),
    );
    let chip_color = if enabled {
        color
    } else {
        color.gamma_multiply(0.4)
    };
    painter.rect_filled(chip, CornerRadius::same(theme::radius::SMALL), chip_color);
    let ink = if enabled {
        theme::text()
    } else {
        theme::disabled()
    };
    let galley = painter.layout_no_wrap(hex, egui::FontId::monospace(theme::BODY), ink);
    painter.galley(
        egui::pos2(chip.right() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    if response.has_focus() {
        focus_ring(painter, rect, theme::radius::CONTROL);
    }
    response
}

/// `#RRGGBB`, or `#RRGGBBAA` when not opaque.
fn hex_code(color: Color32) -> String {
    let [r, g, b, a] = color.to_srgba_unmultiplied();
    if a == u8::MAX {
        format!("#{r:02X}{g:02X}{b:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    }
}

/// A tooltip naming the key that does the same, if there is one.
pub fn with_key(tip: &str, key: &str) -> String {
    if key.is_empty() {
        tip.to_owned()
    } else {
        format!("{tip} ({key})")
    }
}

/// A flat button showing only `glyph`, named `name` for the tooltip and
/// screen readers.
pub fn icon_button(
    ui: &mut Ui,
    glyph: Glyph,
    glyph_size: f32,
    name: &str,
    enabled: bool,
) -> Response {
    icon_button_tip(ui, glyph, glyph_size, name, name, enabled)
}

/// An icon button whose tooltip says more than its name, such as why it is
/// disabled.
pub fn icon_button_tip(
    ui: &mut Ui,
    glyph: Glyph,
    glyph_size: f32,
    name: &str,
    tip: &str,
    enabled: bool,
) -> Response {
    sized_icon_button(
        ui,
        glyph,
        glyph_size,
        Vec2::splat(glyph_size + 8.),
        name,
        tip,
        enabled,
    )
}

/// A compact command bar keeps the full target height even when its width shrinks.
pub fn sized_icon_button(
    ui: &mut Ui,
    glyph: Glyph,
    glyph_size: f32,
    size: Vec2,
    name: &str,
    tip: &str,
    enabled: bool,
) -> Response {
    let enabled = enabled && ui_enabled(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, name));
    let hovered = enabled && response.hovered();
    if hovered {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            theme::hover(),
        );
    }
    let ink = if enabled {
        theme::text()
    } else {
        theme::disabled()
    };
    icons::paint_on(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(glyph_size)),
        glyph,
        ink,
        0.0,
        if hovered {
            theme::hover()
        } else {
            theme::panel()
        },
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect, theme::radius::CONTROL);
    }
    response.on_hover_text(tip)
}

/// An icon button that stays filled with the accent while `checked`.
pub fn icon_toggle(
    ui: &mut Ui,
    glyph: Glyph,
    glyph_size: f32,
    name: &str,
    tip: &str,
    checked: bool,
) -> Response {
    sized_icon_toggle(
        ui,
        glyph,
        glyph_size,
        Vec2::splat(glyph_size + 8.),
        name,
        tip,
        checked,
    )
}

pub fn sized_icon_toggle(
    ui: &mut Ui,
    glyph: Glyph,
    glyph_size: f32,
    size: Vec2,
    name: &str,
    tip: &str,
    checked: bool,
) -> Response {
    let enabled = ui_enabled(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Button, enabled, checked, name)
    });
    let (fill, ink) = if !enabled {
        (
            if checked {
                theme::control()
            } else {
                Color32::TRANSPARENT
            },
            theme::disabled(),
        )
    } else {
        match (checked, response.hovered()) {
            (true, true) => (theme::accent_pressed(), theme::accent_text()),
            (true, false) => (theme::accent(), theme::accent_text()),
            (false, true) => (theme::hover(), theme::text()),
            (false, false) => (Color32::TRANSPARENT, theme::text()),
        }
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(theme::radius::CONTROL), fill);
    icons::paint_on(
        ui.painter(),
        Rect::from_center_size(rect.center(), Vec2::splat(glyph_size)),
        glyph,
        ink,
        0.0,
        if fill == Color32::TRANSPARENT {
            theme::panel()
        } else {
            fill
        },
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect, theme::radius::CONTROL);
    }
    response.on_hover_text(tip)
}

/// A flat button with a small glyph and its text beside it, as 2.2.13's
/// status bar and animation bar buttons.
pub fn text_icon_button(ui: &mut Ui, glyph: Glyph, text: &str, tip: &str) -> Response {
    text_icon_button_as_wide(ui, glyph, text, tip, &[])
}

/// `text_icon_button` as wide as with the widest of `others` too, for a
/// button whose text changes in place.
pub fn text_icon_button_as_wide(
    ui: &mut Ui,
    glyph: Glyph,
    text: &str,
    tip: &str,
    others: &[&str],
) -> Response {
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                FontId::proportional(theme::BODY),
                theme::text(),
            )
            .size()
            .x
    };
    let widest = others
        .iter()
        .map(|other| measure(other))
        .fold(0.0, f32::max);
    let enabled = ui_enabled(ui);
    let ink = if enabled {
        theme::text()
    } else {
        theme::disabled()
    };
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(theme::BODY), ink);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(6.0 + 16.0 + 4.0 + galley.size().x.max(widest) + 6.0, 24.0),
        sense,
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    if enabled && response.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            theme::hover(),
        );
    }
    let icon = Rect::from_center_size(
        egui::pos2(rect.left() + 6.0 + 8.0, rect.center().y),
        Vec2::splat(16.0),
    );
    icons::paint(ui.painter(), icon, glyph, ink, 0.0);
    ui.painter().galley(
        egui::pos2(icon.right() + 4.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    if response.has_focus() {
        focus_ring(ui.painter(), rect, theme::radius::CONTROL);
    }
    response.on_hover_text(tip)
}

/// A muted caption naming the control under or beside it.
pub fn field_label(ui: &mut Ui, text: &str) -> Response {
    ui.label(
        egui::RichText::new(text)
            .size(theme::SMALL)
            .color(theme::muted()),
    )
}

/// A heading over a group of panel rows, set apart from their names.
pub fn panel_heading(ui: &mut Ui, text: &str) -> Response {
    ui.label(
        egui::RichText::new(text)
            .size(theme::SMALL)
            .strong()
            .color(theme::text()),
    )
}

/// A panel row: `label` in a column of the same width on every row, so the
/// controls of rows one under another start in line, cut short with the
/// whole name on hover if it does not fit; `control` fills the rest from
/// the right.
pub fn form_row<R>(ui: &mut Ui, label: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    form_row_with_tip(ui, label, "", control)
}

pub fn form_row_with_tip<R>(
    ui: &mut Ui,
    label: &str,
    tip: &str,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    let width = (ui.available_width() * 0.36).clamp(56.0, 112.0);
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(width, theme::CONTROL_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(width);
                let response = ui.add(
                    egui::Label::new(
                        egui::RichText::new(label)
                            .size(theme::SMALL)
                            .color(theme::muted()),
                    )
                    .truncate(),
                );
                if !tip.is_empty() {
                    response.on_hover_text(tip);
                }
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control)
            .inner
    })
    .inner
}

/// How a slider's length is shared out over its range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Even,
    /// Equal lengths multiply the value by equal amounts, for a range whose
    /// high end is hundreds of times its low one: evenly shared, the brush
    /// sizes below 16 would have 3% of the slider. The low end is above
    /// zero.
    Ratio,
}

impl Scale {
    /// The value `along` (0 to 1) the slider.
    fn value(self, along: f32, low: f32, high: f32) -> f32 {
        match self {
            Self::Even => low + along * (high - low),
            Self::Ratio => (low * (high / low).powf(along)).clamp(low, high),
        }
    }

    /// How far along (0 to 1) the slider `value` is.
    fn along(self, value: f32, low: f32, high: f32) -> f32 {
        if high <= low {
            return 0.0;
        }
        let along = match self {
            Self::Even => (value - low) / (high - low),
            Self::Ratio => (value.max(low) / low).ln() / (high / low).ln(),
        };
        along.clamp(0.0, 1.0)
    }

    /// `value` an arrow key further: a hundredth of the slider, and for
    /// `Ratio` a whole unit at least, since its values show no decimals and
    /// a hundredth near the low end is less than one.
    fn stepped(self, value: f32, up: bool, low: f32, high: f32) -> f32 {
        let way = if up { 1.0 } else { -1.0 };
        let next = self.value(self.along(value, low, high) + way * 0.01, low, high);
        let next = match self {
            Self::Even => next,
            Self::Ratio if up => next.max(value + 1.0),
            Self::Ratio => next.min(value - 1.0),
        };
        next.clamp(low, high)
    }
}

/// A slider: a 5-point groove filled with the accent up to the value and a
/// round handle that turns amber when the pointer is on it.
pub fn slider(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    name: &str,
    width: f32,
) -> Response {
    slider_scaled(ui, value, range, Scale::Even, name, width)
}

/// `slider` with its length shared out as `scale` says.
pub fn slider_scaled(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    scale: Scale,
    name: &str,
    width: f32,
) -> Response {
    let enabled = ui_enabled(ui);
    let height = 18.0;
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(width, height), Sense::click_and_drag());
    let (low, high) = (*range.start(), *range.end());
    let handle = 8.0;
    let left = rect.left() + handle;
    let span = (rect.width() - 2.0 * handle).max(1.0);
    if enabled && let Some(pointer) = response.interact_pointer_pos() {
        let t = ((pointer.x - left) / span).clamp(0.0, 1.0);
        let new = scale.value(t, low, high);
        if new != *value {
            *value = new;
            response.mark_changed();
        }
    }
    keep_arrows(ui.ctx(), response.id, true, false);
    if enabled && response.has_focus() {
        let delta = ui.input(|input| {
            i8::from(input.key_pressed(egui::Key::ArrowRight))
                - i8::from(input.key_pressed(egui::Key::ArrowLeft))
        });
        if delta != 0 {
            *value = scale.stepped(*value, delta > 0, low, high);
            response.mark_changed();
        }
    }
    let t = scale.along(*value, low, high);
    let x = left + t * span;
    let painter = ui.painter();
    let groove = Rect::from_min_max(
        egui::pos2(left, rect.center().y - 2.5),
        egui::pos2(left + span, rect.center().y + 2.5),
    );
    painter.rect_filled(groove, CornerRadius::same(2), theme::border());
    let filled = Rect::from_min_max(groove.min, egui::pos2(x, groove.max.y));
    painter.rect_filled(
        filled,
        CornerRadius::same(2),
        if enabled {
            theme::accent()
        } else {
            theme::disabled()
        },
    );
    let hot = enabled && (response.hovered() || response.dragged());
    painter.circle(
        egui::pos2(x, rect.center().y),
        handle,
        if !enabled {
            theme::disabled()
        } else if hot {
            theme::accent_ink()
        } else {
            theme::text()
        },
        Stroke::new(
            2.0,
            if response.has_focus() {
                theme::accent_ink()
            } else {
                theme::chrome()
            },
        ),
    );
    response.widget_info(|| egui::WidgetInfo::slider(enabled, f64::from(*value), name));
    response
}

/// A number field without arrows: type a value, or drag sideways. `name`
/// is what screen readers call it.
pub fn number(
    ui: &mut Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    decimals: usize,
    width: f32,
    name: &str,
) -> Response {
    let before = *value;
    let mut response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = theme::base();
            widgets.inactive.bg_fill = theme::base();
            widgets.hovered.weak_bg_fill = theme::control();
            widgets.hovered.bg_fill = theme::control();
            widgets.active.weak_bg_fill = theme::base();
            widgets.active.bg_fill = theme::base();
            ui.add_sized(
                [width, theme::CONTROL_HEIGHT],
                egui::DragValue::new(value)
                    .range(range)
                    .suffix(suffix)
                    .max_decimals(decimals)
                    .min_decimals(decimals)
                    .speed(0.2)
                    // "100" is typed through 1 and 10, which are not values
                    // the user chose.
                    .update_while_editing(false),
            )
        })
        .inner;
    // egui calls each key typed a change, though the value waits for Enter.
    response
        .flags
        .set(egui::response::Flags::CHANGED, *value != before);
    let shown = f64::from(*value);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::drag_value(true, shown);
        info.label = Some(name.to_owned());
        info
    });
    response
}

/// What a value bar holds while its number is typed.
#[derive(Clone)]
struct Typing {
    text: String,
    /// The field takes the focus, its text selected, on the frame after the
    /// one that opened it: the Enter or Space that opened it would be typed
    /// into a field focused on the same frame.
    fresh: bool,
}

/// The number written in `text`, whatever unit is written with it. A comma
/// or point is the decimal mark, or groups thousands: the last of two kinds
/// is the mark, more than one of a kind group, a lone point is always decimal,
/// and a lone comma before three digits groups thousands unless only a zero is
/// before it.
fn typed_number(text: &str) -> Option<f32> {
    // Full-width forms, as an input method types them, and the minus sign.
    let plain = |each: char| match each {
        '０'..='９' => char::from_u32(u32::from(each) - u32::from('０') + u32::from('0')),
        '，' => Some(','),
        '．' => Some('.'),
        '－' | '−' => Some('-'),
        _ => Some(each),
    };
    let kept: String = text
        .chars()
        .filter_map(plain)
        .filter(|each| each.is_ascii_digit() || matches!(each, '.' | ',' | '-'))
        .collect();
    let mark = match (kept.rfind(','), kept.rfind('.')) {
        (Some(comma), Some(point)) => Some(if comma > point { ',' } else { '.' }),
        (Some(_), None) => decimal_mark(&kept, ','),
        (None, Some(_)) => decimal_mark(&kept, '.'),
        (None, None) => None,
    };
    let digits: String = kept
        .chars()
        .filter_map(|each| match each {
            ',' | '.' if Some(each) == mark => Some('.'),
            ',' | '.' => None,
            _ => Some(each),
        })
        .collect();
    digits.parse().ok().filter(|value: &f32| value.is_finite())
}

/// Whether `separator`, the only kind in `text`, is its decimal mark.
fn decimal_mark(text: &str, separator: char) -> Option<char> {
    let mut parts = text.split(separator);
    let before = parts.next().unwrap_or_default();
    let after: Vec<&str> = parts.collect();
    // Multiple separators always group thousands. A lone `,` before three
    // digits groups thousands ("1,000"); a lone `.` is always a decimal point
    // so values such as "1.250" are not multiplied by 1000.
    let grouping = after.len() > 1
        || (separator == ','
            && after[0].len() == 3
            && !matches!(before.trim_start_matches('-'), "" | "0"));
    (!grouping).then_some(separator)
}

/// Keeps the arrows `id` reads while it has the focus from also moving the
/// focus, which egui does with every arrow a focused widget does not claim,
/// as its own sliders claim theirs.
pub fn keep_arrows(ctx: &egui::Context, id: egui::Id, horizontal: bool, vertical: bool) {
    ctx.memory_mut(|memory| {
        if memory.has_focus(id) {
            let filter = egui::EventFilter {
                horizontal_arrows: horizontal,
                vertical_arrows: vertical,
                ..egui::EventFilter::default()
            };
            memory.set_focus_lock_filter(id, filter);
        }
    });
}

/// The colour of a value bar's caption, which lies over the bar's fill once
/// the value is past its least: muted text there would read at 3.7:1, and a
/// fill pale enough for it would hardly show the value.
fn value_bar_caption(enabled: bool) -> Color32 {
    if enabled {
        theme::text()
    } else {
        theme::disabled()
    }
}

/// A slider and its number field in one: a bar as wide as the panel, filled
/// up to the value, with `label` at its left and the value at its right.
/// Dragging puts the value under the pointer (a tenth as fast with Shift);
/// a click, Enter or Space lets the number be typed. `name` is what screen
/// readers call it.
pub struct ValueBar<'a> {
    pub label: &'a str,
    pub name: &'a str,
    pub suffix: &'a str,
    pub decimals: usize,
    pub scale: Scale,
}

impl ValueBar<'_> {
    pub fn show(
        self,
        ui: &mut Ui,
        value: &mut f32,
        range: std::ops::RangeInclusive<f32>,
    ) -> Response {
        const INSET: f32 = 8.0;
        let Self {
            label,
            name,
            suffix,
            decimals,
            scale,
        } = self;
        let (low, high) = (*range.start(), *range.end());
        let (rect, mut response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), theme::CONTROL_HEIGHT),
            Sense::click_and_drag(),
        );
        let enabled = ui.is_enabled();
        let edit = response.id.with("typed");
        let typing: Option<Option<Typing>> = ui.data(|data| data.get_temp(edit));
        let typing = typing.flatten();
        if typing.is_none() && response.clicked() {
            let opened = Typing {
                text: format!("{:.*}", decimals, *value),
                fresh: true,
            };
            ui.data_mut(|data| data.insert_temp(edit, Some(opened)));
            ui.ctx().request_repaint();
        } else if let Some(mut typed) = typing.clone() {
            let fresh = typed.fresh;
            if fresh {
                ui.memory_mut(|memory| memory.request_focus(edit));
            }
            let mut inside = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(egui::vec2(INSET, 0.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            ui.painter().rect(
                rect,
                CornerRadius::same(theme::radius::CONTROL),
                theme::base(),
                Stroke::new(1.0, theme::accent_ink()),
                StrokeKind::Inside,
            );
            let mut output = egui::TextEdit::singleline(&mut typed.text)
                .id(edit)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .font(FontId::proportional(theme::BODY))
                .desired_width(f32::INFINITY)
                .show(&mut inside);
            let field = &output.response.response;
            if fresh {
                let all = egui::text::CCursorRange::select_all(&output.galley);
                output.state.cursor.set_char_range(Some(all));
                output.state.store(ui.ctx(), edit);
                typed.fresh = false;
            }
            if fresh || field.has_focus() {
                ui.data_mut(|data| data.insert_temp(edit, Some(typed)));
            } else {
                // Left without the focus ever going, the bar was hidden
                // while its number was typed, and nothing was entered.
                let cancelled = ui.input(|input| input.key_pressed(egui::Key::Escape));
                if field.lost_focus()
                    && !cancelled
                    && let Some(new) = typed_number(&typed.text)
                {
                    let new = new.clamp(low, high);
                    if new != *value {
                        *value = new;
                        response.mark_changed();
                    }
                }
                let keyed = ui.input(|input| input.key_pressed(egui::Key::Enter)) || cancelled;
                if field.lost_focus() && keyed {
                    response.request_focus();
                }
                ui.data_mut(|data| data.insert_temp(edit, None::<Typing>));
            }
        }
        if typing.is_none() {
            // Where a slow drag has got to. The caller may keep a rounder
            // value than a frame's share of the drag, so the drag is added
            // up here and not on the value.
            let slow = response.id.with("slow drag");
            let pointer = response
                .interact_pointer_pos()
                .filter(|_| response.dragged());
            match pointer {
                Some(pointer) if enabled => {
                    let bar_width = rect.width().max(1.0);
                    let along = if ui.input(|input| input.modifiers.shift) {
                        let from: Option<f32> = ui.data(|data| data.get_temp(slow));
                        let along = from.unwrap_or_else(|| scale.along(*value, low, high))
                            + response.drag_delta().x * 0.1 / bar_width;
                        let along = along.clamp(0.0, 1.0);
                        ui.data_mut(|data| data.insert_temp(slow, along));
                        along
                    } else {
                        ui.data_mut(|data| data.remove::<f32>(slow));
                        ((pointer.x - rect.left()) / bar_width).clamp(0.0, 1.0)
                    };
                    let new = scale.value(along, low, high);
                    if new != *value {
                        *value = new;
                        response.mark_changed();
                    }
                }
                _ => ui.data_mut(|data| data.remove::<f32>(slow)),
            }
            keep_arrows(ui.ctx(), response.id, true, false);
            if enabled && response.has_focus() {
                let delta = ui.input(|input| {
                    i8::from(input.key_pressed(egui::Key::ArrowRight))
                        - i8::from(input.key_pressed(egui::Key::ArrowLeft))
                });
                if delta != 0 {
                    // The least the value shows, or a hundredth of a short
                    // range would be rounded away by the caller.
                    let least = 10f32.powi(-(decimals as i32));
                    let next = scale.stepped(*value, delta > 0, low, high);
                    let next = if delta > 0 {
                        next.max(*value + least)
                    } else {
                        next.min(*value - least)
                    };
                    *value = next.clamp(low, high);
                    response.mark_changed();
                }
            }
            let hot = enabled && (response.hovered() || response.dragged());
            let painter = ui.painter();
            let radius = CornerRadius::same(theme::radius::CONTROL);
            painter.rect(
                rect,
                radius,
                theme::base(),
                Stroke::new(
                    1.0,
                    if hot {
                        theme::disabled()
                    } else {
                        theme::border()
                    },
                ),
                StrokeKind::Inside,
            );
            // The filled part and the mark at its end are the bar's rounded
            // shape cut off at the value, so they follow its corners.
            let x = rect.left() + scale.along(*value, low, high) * rect.width();
            let cut = |from: f32, to: f32| {
                let part =
                    Rect::from_min_max(egui::pos2(from, rect.top()), egui::pos2(to, rect.bottom()));
                painter.with_clip_rect(part.intersect(painter.clip_rect()))
            };
            cut(rect.left(), x).rect_filled(rect.shrink(1.0), radius, theme::border());
            let mark = x.clamp(rect.left() + 2.0, rect.right() - 1.0);
            cut(mark - 2.0, mark).rect_filled(
                rect.shrink(1.0),
                radius,
                match (enabled, hot) {
                    (false, _) => theme::disabled(),
                    (true, true) => theme::accent_ink(),
                    (true, false) => theme::muted(),
                },
            );
            let number = painter.layout_no_wrap(
                format!("{:.*}{suffix}", decimals, *value),
                FontId::proportional(theme::BODY),
                if enabled {
                    theme::text()
                } else {
                    theme::disabled()
                },
            );
            let room = rect.width() - 3.0 * INSET - number.size().x;
            let caption = egui::WidgetText::from(
                egui::RichText::new(label)
                    .size(theme::SMALL)
                    .color(value_bar_caption(enabled)),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                room.max(0.0),
                egui::FontSelection::Default,
            );
            let cut_short = caption.elided;
            let painter = ui.painter();
            painter.galley(
                egui::pos2(
                    rect.left() + INSET,
                    rect.center().y - caption.size().y / 2.0,
                ),
                caption,
                value_bar_caption(enabled),
            );
            painter.galley(
                egui::pos2(
                    rect.right() - INSET - number.size().x,
                    rect.center().y - number.size().y / 2.0,
                ),
                number,
                theme::text(),
            );
            if response.has_focus() {
                focus_ring(painter, rect, theme::radius::CONTROL);
            }
            if cut_short {
                response = response.on_hover_text(label);
            }
        }
        let shown = *value;
        response.widget_info(|| {
            let mut info = egui::WidgetInfo::slider(enabled, f64::from(shown), name);
            info.current_text_value = Some(format!("{:.*}{suffix}", decimals, shown));
            info
        });
        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
    }
}

/// A square check box with a tick and an edge in the accent when checked,
/// followed by `text` if there is any.
pub fn checkbox(ui: &mut Ui, checked: &mut bool, text: &str) -> Response {
    let enabled = ui_enabled(ui);
    let ink = if enabled {
        theme::text()
    } else {
        theme::disabled()
    };
    let galley = (!text.is_empty()).then(|| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), FontId::proportional(theme::BODY), ink)
    });
    let width = 16.0 + galley.as_ref().map_or(0.0, |galley| 6.0 + galley.size().x);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, 20.0), sense);
    if enabled && response.clicked() {
        *checked = !*checked;
        response.mark_changed();
    }
    let name = if text.is_empty() { None } else { Some(text) };
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            enabled,
            *checked,
            name.unwrap_or_default(),
        )
    });
    let square = Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 8.0),
        Vec2::splat(16.0),
    );
    let painter = ui.painter();
    let (fill, edge) = if !enabled {
        (theme::base(), theme::border())
    } else {
        match (*checked, response.hovered()) {
            (true, _) => (theme::control(), theme::accent_ink()),
            (false, true) => (theme::control(), theme::disabled()),
            (false, false) => (theme::base(), theme::border()),
        }
    };
    painter.rect(
        square,
        CornerRadius::same(theme::radius::SMALL),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    if *checked {
        let at = |x: f32, y: f32| square.min + egui::vec2(x, y);
        painter.add(egui::Shape::line(
            vec![at(4.0, 8.4), at(7.0, 11.4), at(12.2, 5.2)],
            Stroke::new(
                2.0,
                if enabled {
                    theme::accent_ink()
                } else {
                    theme::disabled()
                },
            ),
        ));
    }
    if response.has_focus() {
        focus_ring(painter, square, theme::radius::SMALL);
    }
    if let Some(galley) = galley {
        painter.galley(
            egui::pos2(
                square.right() + 6.0,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            ink,
        );
    }
    response
}

/// A caption on the left and a switch on the right, as 2.2.13's option rows
/// with the settings' switch.
pub fn check_row(ui: &mut Ui, label: &str, name: &str, checked: &mut bool) -> Response {
    ui.horizontal(|ui| {
        field_label(ui, label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            switch(ui, checked, name)
        })
        .inner
    })
    .inner
}

/// A whole number field; `signed` shows a plus on positive values.
pub fn whole(
    ui: &mut egui::Ui,
    value: &mut i64,
    range: std::ops::RangeInclusive<i64>,
    signed: bool,
    name: &str,
) -> egui::Response {
    let response = ui.add_sized(
        [96.0, theme::CONTROL_HEIGHT],
        egui::DragValue::new(value)
            .range(range)
            .speed(1.0)
            .suffix(" px")
            .custom_formatter(move |value, _| {
                if signed && value > 0.0 {
                    format!("+{value}")
                } else {
                    format!("{value}")
                }
            }),
    );
    let shown = *value as f64;
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::drag_value(true, shown);
        info.label = Some(name.to_owned());
        info
    });
    response
}

/// An item of a drop-down list, drawn as a menu item checked while it is
/// the current one, that closes the list when chosen. egui closes a popup
/// only on a pointer click, and left it open after Space or Enter.
pub fn choice<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, text: &str) -> Response {
    let width = menu_item_width(ui, text, "").max(ui.available_width());
    let mut response = menu_item(ui, width, text, "", Some(*current == value), ui_enabled(ui));
    if response.clicked() {
        if *current != value {
            *current = value;
            response.mark_changed();
        }
        ui.close();
    }
    response
}

/// One of a few choices side by side in a well, `columns` to a row: the
/// chosen one raised with an edge in the accent, as the brush tiles and
/// shape options are. Changed when another is chosen.
pub fn segmented<T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
    columns: usize,
) -> Response {
    segmented_with_tips(ui, current, options, columns, |_| None)
}

pub fn segmented_with_tips<'a, T: PartialEq + Copy>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
    columns: usize,
    tip: impl Fn(T) -> Option<&'a str>,
) -> Response {
    const INSET: f32 = 2.0;
    const SEGMENT: f32 = theme::CONTROL_HEIGHT - 2.0 * INSET;
    let width = ui.available_width();
    // Fewer columns when the longest label would not fit in a cell, as in a
    // narrow panel or a longer language.
    let widest = options
        .iter()
        .map(|(_, text)| {
            ui.painter()
                .layout_no_wrap(
                    (*text).to_owned(),
                    FontId::proportional(theme::BODY),
                    Color32::PLACEHOLDER,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let cell_for = |columns: usize| (width - INSET - columns as f32 * INSET) / columns as f32;
    let mut columns = columns.clamp(1, options.len().max(1));
    while columns > 1 && cell_for(columns) < widest + 2.0 * theme::space::S {
        columns -= 1;
    }
    let rows = options.len().div_ceil(columns);
    let height = rows as f32 * (SEGMENT + INSET) + INSET;
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    let painter = ui.painter().clone();
    painter.rect(
        rect,
        CornerRadius::same(theme::radius::CONTROL),
        theme::base(),
        Stroke::new(1.0, theme::border()),
        StrokeKind::Inside,
    );
    let cell = cell_for(columns);
    let enabled = ui.is_enabled();
    for (index, &(value, text)) in options.iter().enumerate() {
        let (row, column) = (index / columns, index % columns);
        let segment = Rect::from_min_size(
            rect.min
                + egui::vec2(
                    INSET + column as f32 * (cell + INSET),
                    INSET + row as f32 * (SEGMENT + INSET),
                ),
            egui::vec2(cell, SEGMENT),
        );
        let each = ui.interact(segment, response.id.with(index), Sense::click());
        let selected = *current == value;
        each.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, selected, text)
        });
        if each.clicked() && !selected {
            *current = value;
            response.mark_changed();
        }
        let ink = match (enabled, selected) {
            (false, _) => theme::disabled(),
            (true, true) => theme::text(),
            (true, false) => theme::muted(),
        };
        let radius = CornerRadius::same(theme::radius::CONTROL - INSET as u8);
        if selected {
            let edge = if enabled {
                theme::accent_ink()
            } else {
                theme::border()
            };
            painter.rect(
                segment,
                radius,
                theme::control(),
                Stroke::new(1.0, edge),
                StrokeKind::Inside,
            );
        } else if enabled && each.hovered() {
            painter.rect_filled(segment, radius, theme::hover());
        }
        if each.has_focus() {
            focus_ring(&painter, segment, theme::radius::SMALL);
        }
        let galley =
            painter.layout_no_wrap(text.to_owned(), FontId::proportional(theme::BODY), ink);
        painter.galley(segment.center() - galley.size() / 2.0, galley, ink);
        if let Some(text) = tip(value) {
            each.on_hover_text(text);
        }
    }
    response
}

/// How much a button stands out: the one that ends a dialog is filled with
/// the accent, the others sit on the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Emphasis {
    Primary,
    Secondary,
}

/// A text button, 28 points tall, in the dialogs' style.
pub fn button(ui: &mut Ui, text: &str, emphasis: Emphasis, enabled: bool) -> Response {
    let enabled = enabled && ui_enabled(ui);
    // Drawn in whatever colour the state below gives it.
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        FontId::proportional(theme::BODY),
        Color32::PLACEHOLDER,
    );
    let size = egui::vec2((galley.size().x + 28.0).max(72.0), theme::CONTROL_HEIGHT);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text));
    let hovered = enabled && response.hovered();
    let (fill, edge, ink) = match emphasis {
        _ if !enabled => (theme::control(), theme::border(), theme::disabled()),
        Emphasis::Primary if hovered => (
            theme::accent_pressed(),
            theme::accent_pressed(),
            theme::accent_text(),
        ),
        Emphasis::Primary => (theme::accent(), theme::accent(), theme::accent_text()),
        Emphasis::Secondary if hovered => (theme::hover(), theme::disabled(), theme::text()),
        Emphasis::Secondary => (theme::control(), theme::border(), theme::text()),
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(theme::radius::CONTROL),
        fill,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    if response.has_focus() {
        focus_ring(painter, rect, theme::radius::CONTROL);
    }
    let text_at = rect.center() - galley.size() / 2.0;
    painter.galley(text_at, galley, ink);
    response
}

/// An on-off switch named `name` for screen readers; the row beside it
/// says what it turns on.
pub fn switch(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let enabled = ui_enabled(ui);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(36.0, 20.0), sense);
    if enabled && response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *on, name));
    let shift = ui.ctx().animate_bool(response.id, *on);
    let (track, edge, knob) = if !enabled {
        (theme::base(), theme::border(), theme::disabled())
    } else if *on {
        (theme::accent(), theme::accent_ink(), theme::accent_text())
    } else if response.hovered() {
        (theme::control(), theme::disabled(), theme::text())
    } else {
        (theme::base(), theme::border(), theme::muted())
    };
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(rect.height() as u8 / 2),
        track,
        Stroke::new(1.0, edge),
        StrokeKind::Inside,
    );
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), shift);
    painter.circle_filled(egui::pos2(x, rect.center().y), 6.0, knob);
    if response.has_focus() {
        focus_ring(painter, rect, rect.height() as u8 / 2);
    }
    response
}

/// A group of settings on a raised surface.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(theme::base())
        .stroke(Stroke::new(1.0, theme::border()))
        .corner_radius(CornerRadius::same(theme::radius::SURFACE))
        .inner_margin(egui::Margin {
            left: 14,
            right: 20,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// The width a settings row keeps for its control.
pub const ROW_CONTROL: f32 = 210.0;

/// One setting: its name and, quieter under it, what it does, in a column
/// on the left, and `control` at the right in a column of its own, both
/// centred on the row. A thin line parts it from the row before unless it
/// is the first.
pub fn setting_row<R>(
    ui: &mut Ui,
    first: bool,
    title: &str,
    description: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    row_with(
        ui,
        first,
        title,
        description,
        [ROW_CONTROL, theme::CONTROL_HEIGHT],
        control,
    )
}

/// A setting whose control is `size` and taller than the others, which the
/// row grows to hold.
pub fn tall_setting_row<R>(
    ui: &mut Ui,
    first: bool,
    title: &str,
    size: egui::Vec2,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    row_with(ui, first, title, None, size.into(), control)
}

/// A setting turned on or off by a switch alone, which leaves the name and
/// what it does the rest of the row.
pub fn switch_row(
    ui: &mut Ui,
    first: bool,
    title: &str,
    description: Option<&str>,
    on: &mut bool,
    enabled: bool,
) -> Response {
    row_with(
        ui,
        first,
        title,
        description,
        [40.0, theme::CONTROL_HEIGHT],
        |ui| ui.add_enabled_ui(enabled, |ui| switch(ui, on, title)).inner,
    )
}

/// A settings row whose control takes `control_width` at the right.
fn row_with<R>(
    ui: &mut Ui,
    first: bool,
    title: &str,
    description: Option<&str>,
    [control_width, control_height]: [f32; 2],
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    const PADDING: f32 = theme::space::L;
    let width = ui.available_width().max(1.0);
    let control_width = control_width.min((width - 64.0).max(0.0));
    let text_width = (width - control_width - 16.0).max(1.0);
    // Measured as the labels below lay them out, to centre them.
    let measure = |text: &str, size: f32| {
        ui.painter()
            .layout(
                text.to_owned(),
                FontId::proportional(size),
                Color32::PLACEHOLDER,
                text_width,
            )
            .size()
            .y
    };
    let text_height = measure(title, theme::BODY)
        + description.map_or(0.0, |description| 2.0 + measure(description, theme::SMALL));
    let height = text_height.max(control_height) + 2.0 * PADDING;
    if !first {
        // Up against the row before, or egui's room after it would widen
        // the room under that row's text and not over it.
        ui.add_space(-ui.spacing().item_spacing.y);
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), Sense::hover());
    if !first {
        ui.painter().hline(rect.x_range(), rect.top(), rule());
    }
    let text_rect = Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - text_height / 2.0),
        egui::vec2(text_width, text_height),
    );
    // The row already advanced the cursor. A scope would advance it again
    // to the bottom of the control and lose the padding before the divider.
    let mut labels = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(text_rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    labels.spacing_mut().item_spacing.y = 2.0;
    labels.add(egui::Label::new(egui::RichText::new(title).color(theme::text())).wrap());
    if let Some(description) = description {
        labels.add(
            egui::Label::new(
                egui::RichText::new(description)
                    .size(theme::SMALL)
                    .color(theme::muted()),
            )
            .wrap(),
        );
    }
    let control_rect = Rect::from_min_max(
        egui::pos2(rect.right() - control_width, rect.top()),
        rect.right_bottom(),
    );
    control(
        &mut ui.new_child(
            egui::UiBuilder::new()
                .max_rect(control_rect)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        ),
    )
}

/// Between a dialog's edge and what is in it.
pub const DIALOG_MARGIN: i8 = theme::space::XXL as i8;

/// A faint line between parts of a dialog or rows of a card.
pub fn rule() -> Stroke {
    Stroke::new(1.0, theme::border().gamma_multiply(0.6))
}

/// A dialog `width` points wide inside its margin: the title, a quieter line
/// on what it does, then what `add` puts in, which ends with
/// `dialog_buttons`.
pub fn dialog<R>(
    ctx: &egui::Context,
    id: &str,
    width: f32,
    title: &str,
    description: Option<&str>,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(DIALOG_MARGIN);
    let viewport = ctx.content_rect();
    let max_width = (viewport.width() - 2.0 * f32::from(DIALOG_MARGIN) - 24.0).max(200.0);
    let dialog_width = width.min(max_width);
    let max_body = (viewport.height() - 120.0).max(120.0);
    egui::Modal::new(egui::Id::new(id))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(dialog_width);
            ui.label(
                egui::RichText::new(title)
                    .size(theme::TITLE)
                    .strong()
                    .color(theme::text()),
            );
            if let Some(description) = description {
                ui.add_space(theme::space::XXS);
                ui.add(
                    egui::Label::new(egui::RichText::new(description).color(theme::muted())).wrap(),
                );
            }
            space_after(ui, theme::space::XL);
            egui::ScrollArea::vertical()
                .id_salt((id, "body"))
                .max_height(max_body)
                .show(ui, |ui| {
                    // Leave a small margin so exterior focus rings on trailing
                    // controls are not clipped by the scroll viewport.
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 0,
                            right: 4,
                            top: 0,
                            bottom: 4,
                        })
                        .show(ui, |ui| {
                            ui.set_width((dialog_width - 4.0).max(160.0));
                            add(ui)
                        })
                        .inner
                })
                .inner
        })
}

/// The buttons at the foot of a dialog, after a faint line, at the right:
/// `add` adds them as they are seen, left to right, the one that confirms
/// last.
pub fn dialog_buttons<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    divider(ui, theme::space::XL);
    right_row(ui, "dialog buttons", add)
}

/// A row at the right of `ui` that `add` fills left to right, so that Tab
/// goes through it in the order it is seen: egui's right to left layout
/// would give the focus to the rightmost first. It is as wide as it was last
/// frame, and a frame that changes that is drawn again.
pub fn right_row<R>(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut Ui) -> R,
) -> R {
    let width_id = ui.id().with((id_salt, "width"));
    let width = ui
        .data(|data| data.get_temp::<f32>(width_id))
        .unwrap_or(0.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let size = egui::vec2(width, theme::CONTROL_HEIGHT);
        let layout = egui::Layout::left_to_right(egui::Align::Center);
        let row = ui.allocate_ui_with_layout(size, layout, add);
        let used = row.response.rect.width();
        if (used - width).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(width_id, used));
            ui.ctx().request_discard("a row at the right changed width");
        }
        row.inner
    })
    .inner
}

/// Makes `button` the one a dialog of buttons alone gives the focus to when
/// it opens from the keyboard, so that Enter or Space answers as it would
/// with the pointer on it; others give it to their first control.
pub fn default_button(ui: &Ui, button: &Response) {
    ui.data_mut(|data| data.insert_temp(default_button_id(), button.id));
}

/// Return a decision only when the confirmation is dismissed.
pub fn confirm_removal(
    ctx: &egui::Context,
    id: &str,
    title: &str,
    description: &str,
    remove: &str,
) -> Option<bool> {
    let modal = dialog(ctx, id, 420., title, Some(description), |ui| {
        dialog_buttons(ui, |ui| {
            let cancel = button(
                ui,
                crate::i18n::tr("dialog-cancel"),
                Emphasis::Secondary,
                true,
            );
            default_button(ui, &cancel);
            let yes = button(ui, remove, Emphasis::Primary, true);
            if cancel.clicked() {
                Some(false)
            } else if yes.clicked() {
                Some(true)
            } else {
                None
            }
        })
    });
    modal
        .inner
        .or_else(|| modal.should_close().then_some(false))
}

/// Where `default_button` keeps the button it was last given.
pub fn default_button_id() -> egui::Id {
    egui::Id::new("dialog default button")
}

/// `amount` points of room under the widget just added: egui leaves some
/// after every widget, and an end of a card or a line under a widget would
/// otherwise have that much more room than the start over it.
pub fn space_after(ui: &mut Ui, amount: f32) {
    ui.add_space(amount - ui.spacing().item_spacing.y);
}

/// A faint line across `ui` with `gap` points on either side of it, after
/// a widget: egui's room after that widget counts toward the gap above.
pub fn divider(ui: &mut Ui, gap: f32) {
    space_after(ui, gap);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, rule());
    ui.add_space(gap);
}

/// A small heading over a card, with room above it unless it is the first.
pub fn section(ui: &mut Ui, text: &str, first: bool) {
    if !first {
        space_after(ui, theme::space::XL);
    }
    ui.label(
        egui::RichText::new(text)
            .size(theme::SMALL)
            .strong()
            .color(theme::muted()),
    );
    ui.add_space(theme::space::XXS);
}

const MENU_CHECK: f32 = 22.0;
const MENU_PADDING: f32 = theme::space::M;
/// Between an item's text and its shortcut.
const MENU_GAP: f32 = 28.0;

/// The narrowest a menu is, so short ones do not look cramped.
pub const MENU_WIDTH: f32 = 200.0;

/// How wide `menu_item` needs to be for `text` and `shortcut`.
/// `response`'s context menu, and whether it was just asked for from the
/// keyboard. The other button opens it at the pointer, as egui's does;
/// Shift+F10 with the focus on `response`, the keyboard's way on Windows (egui
/// has no menu key), opens it under `response`.
pub fn context_menu<'a>(ui: &Ui, response: &'a Response) -> (egui::Popup<'a>, bool) {
    let keyed = egui::Popup::default_response_id(response).with("from the keyboard");
    let asked = response.has_focus()
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::SHIFT, egui::Key::F10));
    if asked {
        ui.data_mut(|data| data.insert_temp(keyed, true));
    } else if response.secondary_clicked() {
        ui.data_mut(|data| data.remove::<bool>(keyed));
    }
    if !ui
        .data(|data| data.get_temp::<bool>(keyed))
        .unwrap_or(false)
    {
        return (egui::Popup::context_menu(response), false);
    }
    let open = if asked {
        Some(egui::SetOpenCommand::Bool(true))
    } else if response.clicked() || response.secondary_clicked() {
        Some(egui::SetOpenCommand::Bool(false))
    } else {
        None
    };
    (egui::Popup::menu(response).open_memory(open), asked)
}

pub fn menu_item_width(ui: &Ui, text: &str, shortcut: &str) -> f32 {
    let measure = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.to_owned(),
                FontId::proportional(theme::BODY),
                Color32::PLACEHOLDER,
            )
            .size()
            .x
    };
    let key = if shortcut.is_empty() {
        0.0
    } else {
        MENU_GAP + measure(shortcut)
    };
    MENU_PADDING + MENU_CHECK + measure(text) + key + MENU_PADDING * 1.5
}

/// A menu item `width` wide, the widest of its menu's: a check mark in the
/// accent when `checked` is on, the text, and the shortcut quieter at the
/// right. The pointer or the focus on it raises it.
pub fn menu_item(
    ui: &mut Ui,
    width: f32,
    text: &str,
    shortcut: &str,
    checked: Option<bool>,
    enabled: bool,
) -> Response {
    const CHECK: f32 = MENU_CHECK;
    const PADDING: f32 = MENU_PADDING;
    let ink = if enabled {
        theme::text()
    } else {
        theme::disabled()
    };
    let font = FontId::proportional(theme::BODY);
    let label = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), ink);
    let key_ink = if enabled {
        theme::muted()
    } else {
        theme::disabled()
    };
    let key = (!shortcut.is_empty()).then(|| {
        ui.painter()
            .layout_no_wrap(shortcut.to_owned(), font, key_ink)
    });
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, theme::CONTROL_HEIGHT), sense);
    response.widget_info(|| match checked {
        Some(on) => {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, enabled, on, text)
        }
        None => egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, text),
    });
    let painter = ui.painter();
    if enabled && (response.hovered() || response.has_focus()) {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            theme::hover(),
        );
    }
    if checked == Some(true) {
        let at = |x: f32, y: f32| egui::pos2(rect.left() + PADDING + x, rect.center().y + y);
        painter.add(egui::Shape::line(
            vec![at(2.0, 0.0), at(6.0, 4.0), at(13.0, -4.5)],
            Stroke::new(1.8, if enabled { theme::accent_ink() } else { ink }),
        ));
    }
    let y = rect.center().y - label.size().y / 2.0;
    painter.galley(egui::pos2(rect.left() + PADDING + CHECK, y), label, ink);
    if let Some(key) = key {
        let at = egui::pos2(rect.right() - PADDING * 1.5 - key.size().x, y);
        painter.galley(at, key, key_ink);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_controls_leave_padding_on_both_sides_of_the_divider() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let control = |ui: &mut Ui| {
                egui::ComboBox::from_id_salt(ui.next_auto_id())
                    .selected_text("Test")
                    .show_ui(ui, |_| {})
                    .response
                    .rect
            };
            let first = setting_row(ui, true, "Theme", None, control);
            let divider = ui.cursor().top() - ui.spacing().item_spacing.y;
            let second = setting_row(ui, false, "Language", None, control);
            assert_eq!(divider - first.bottom(), theme::space::L);
            assert_eq!(second.top() - divider, theme::space::L);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_value_bar_s_caption_reads_over_its_fill() {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        for mode in [crate::theme::Mode::Dark, crate::theme::Mode::Light] {
            crate::theme::set_mode(&ctx, mode);
            for under in [theme::border(), theme::base()] {
                let ratio = crate::theme::contrast(value_bar_caption(true), under);
                assert!(ratio >= 4.5, "{mode:?}: {ratio}");
            }
        }
        crate::theme::set_mode(&ctx, crate::theme::Mode::Dark);
    }

    #[test]
    fn a_ratio_slider_gives_every_doubling_the_same_length() {
        let (low, high) = (1.0, 512.0);
        let along = |value| Scale::Ratio.along(value, low, high);
        assert_eq!(along(1.0), 0.0);
        assert_eq!(along(512.0), 1.0);
        for doubled in [2.0, 16.0, 128.0, 512.0] {
            let length = along(doubled) - along(doubled / 2.0);
            assert!((length - 1.0 / 9.0).abs() < 1e-5, "{doubled}: {length}");
        }
        for value in [1.0, 6.0, 37.5, 128.0, 512.0] {
            let back = Scale::Ratio.value(along(value), low, high);
            assert!((back - value).abs() < value * 1e-4, "{value}: {back}");
        }
        assert_eq!(Scale::Ratio.value(0.0, low, high), 1.0);
        assert_eq!(Scale::Ratio.value(1.0, low, high), 512.0);
        // Evenly shared, the same sizes are where they were.
        assert_eq!(Scale::Even.along(64.5, 1.0, 128.0), 0.5);
        assert_eq!(Scale::Even.value(0.5, 1.0, 128.0), 64.5);
    }

    /// A value bar 200 points wide from 0 to `high`, whose caller keeps
    /// whole numbers as most panels do, shown for one frame with `events`.
    fn whole_bar(
        ctx: &egui::Context,
        value: &mut f32,
        high: f32,
        events: Vec<egui::Event>,
    ) -> Response {
        let mut shown = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 200.0),
                )),
                events,
                ..egui::RawInput::default()
            },
            |ui| {
                ui.allocate_ui(egui::vec2(200.0, 40.0), |ui| {
                    let bar = ValueBar {
                        label: "Value",
                        name: "Value",
                        suffix: "",
                        decimals: 0,
                        scale: Scale::Even,
                    };
                    shown = Some(bar.show(ui, value, 0.0..=high));
                    *value = value.round();
                });
            },
        );
        output.textures_delta.clear();
        shown.expect("the bar was shown")
    }

    #[test]
    fn shift_drags_a_bar_of_whole_numbers_a_tenth_as_fast() {
        let ctx = egui::Context::default();
        let mut value = 50.0;
        let rect = whole_bar(&ctx, &mut value, 100.0, Vec::new()).rect;
        let at = |x: f32| egui::pos2(rect.left() + x, rect.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos: at(20.0),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::SHIFT,
        };
        whole_bar(
            &ctx,
            &mut value,
            100.0,
            vec![
                egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
                egui::Event::PointerMoved(at(20.0)),
                button(true),
            ],
        );
        // 3 points a frame: less than the whole number a frame's share is.
        for frame in 1..=60 {
            let moved = egui::Event::PointerMoved(at(20.0 + 3.0 * frame as f32));
            whole_bar(&ctx, &mut value, 100.0, vec![moved]);
        }
        whole_bar(&ctx, &mut value, 100.0, vec![button(false)]);
        // 180 points of 200, a tenth as fast, of a range of 100.
        assert_eq!(value, 59.0);
    }

    #[test]
    fn an_arrow_key_moves_a_bar_of_whole_numbers_by_one() {
        let ctx = egui::Context::default();
        let mut value = 2.0;
        let id = whole_bar(&ctx, &mut value, 20.0, Vec::new()).id;
        ctx.memory_mut(|memory| memory.request_focus(id));
        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let press = |value: &mut f32, arrow| {
            whole_bar(&ctx, value, 20.0, vec![key(arrow, true)]);
            whole_bar(&ctx, value, 20.0, vec![key(arrow, false)]);
        };
        press(&mut value, egui::Key::ArrowRight);
        assert_eq!(value, 3.0);
        press(&mut value, egui::Key::ArrowLeft);
        press(&mut value, egui::Key::ArrowLeft);
        assert_eq!(value, 1.0);
    }

    #[test]
    fn an_arrow_key_moves_a_ratio_slider_a_whole_unit_at_least() {
        let (low, high) = (1.0, 512.0);
        let step = |value, up| Scale::Ratio.stepped(value, up, low, high);
        assert_eq!(step(1.0, true), 2.0);
        assert_eq!(step(2.0, false), 1.0);
        assert_eq!(step(1.0, false), 1.0);
        assert_eq!(step(512.0, true), 512.0);
        // Further up, a hundredth of the slider is more than one.
        let up = step(256.0, true);
        assert!((up / 256.0 - 512f32.powf(0.01)).abs() < 1e-4, "{up}");
        let mut value = low;
        let mut presses = 0;
        while value < high {
            value = step(value, true);
            presses += 1;
        }
        assert!(presses < 100, "{presses}");
        // Evenly shared, a key is a hundredth of the range.
        assert_eq!(Scale::Even.stepped(50.0, true, 0.0, 100.0), 51.0);
    }

    #[test]
    fn a_colour_code_names_the_alpha_only_when_translucent() {
        assert_eq!(hex_code(Color32::from_rgb(255, 201, 74)), "#FFC94A");
        assert_eq!(
            hex_code(Color32::from_rgba_unmultiplied(16, 32, 48, 128)),
            "#10203080"
        );
    }

    #[test]
    fn segments_too_narrow_for_their_labels_take_fewer_columns() {
        let ctx = egui::Context::default();
        let height = |width: f32, labels: &[&str]| {
            let options: Vec<_> = labels.iter().copied().enumerate().collect();
            frame(&ctx, Vec::new(), |ui| {
                ui.allocate_ui(egui::vec2(width, 400.0), |ui| {
                    segmented(ui, &mut 0, &options, 3).rect.height()
                })
                .inner
            })
        };
        let short = ["Line", "Star", "Moon", "Fill", "Both", "Pen"];
        let long = ["Line", "Parallelogram", "Moon", "Fill", "Both", "Pen"];
        assert!(height(200.0, &long) > height(200.0, &short));
        assert_eq!(height(600.0, &long), height(600.0, &short));
    }

    /// Runs one frame of `add` with `events`, returning what it returned.
    fn frame<R>(
        ctx: &egui::Context,
        events: Vec<egui::Event>,
        mut add: impl FnMut(&mut Ui) -> R,
    ) -> R {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| result = Some(add(ui)));
        // No renderer takes the font atlas.
        output.textures_delta.clear();
        result.unwrap()
    }

    fn press(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn settings_rows_meet_so_each_is_centred_between_its_lines() {
        let ctx = egui::Context::default();
        let show = |ui: &mut Ui| {
            ui.set_width(400.0);
            card(ui, |ui| {
                [true, false, false].map(|first| {
                    setting_row(ui, first, "name", Some("what it does"), |ui| {
                        ui.label("control");
                        ui.max_rect()
                    })
                })
            })
        };
        frame(&ctx, Vec::new(), show);
        let rows = frame(&ctx, Vec::new(), show);
        assert_eq!(rows[1].top(), rows[0].bottom());
        assert_eq!(rows[2].top(), rows[1].bottom());
    }

    #[test]
    fn a_divider_has_as_much_room_over_it_as_under_it() {
        let ctx = egui::Context::default();
        let (over, under) = frame(&ctx, Vec::new(), |ui| {
            let over = ui.label("over").rect;
            divider(ui, theme::space::XL);
            (over, ui.label("under").rect)
        });
        assert_eq!(under.top() - over.bottom(), 2.0 * theme::space::XL);
    }

    #[test]
    fn a_segment_on_a_later_row_is_chosen_where_it_is_drawn() {
        let ctx = egui::Context::default();
        let options = [(1, "one"), (2, "two"), (3, "three")];
        let mut current = 1;
        let show = |ui: &mut Ui, current: &mut i32| {
            ui.set_width(200.0);
            segmented(ui, current, &options, 2)
        };
        let well = frame(&ctx, Vec::new(), |ui| show(ui, &mut current)).rect;
        assert_eq!(well.height(), 2.0 * theme::CONTROL_HEIGHT - 2.0);
        // The third choice is first on the second row.
        let at = egui::pos2(well.left() + well.width() / 4.0, well.bottom() - 6.0);
        frame(
            &ctx,
            vec![egui::Event::PointerMoved(at), press(at, true)],
            |ui| show(ui, &mut current),
        );
        let changed = frame(&ctx, vec![press(at, false)], |ui| show(ui, &mut current)).changed();
        assert!(changed);
        assert_eq!(current, 3);
    }
    /// A frame of a 200-point value bar from 0 to 100 in a focused window.
    fn bar_frame(ctx: &egui::Context, events: Vec<egui::Event>, value: &mut f32) -> Response {
        let input = egui::RawInput {
            events,
            focused: true,
            ..Default::default()
        };
        let mut result = None;
        let mut output = ctx.run_ui(input, |ui| {
            ui.set_width(200.0);
            let bar = ValueBar {
                label: "Opacity",
                name: "Brush opacity",
                suffix: "%",
                decimals: 0,
                scale: Scale::Even,
            };
            result = Some(bar.show(ui, value, 0.0..=100.0));
        });
        output.textures_delta.clear();
        result.unwrap()
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn a_typed_number_is_read_past_its_unit() {
        assert_eq!(typed_number("40"), Some(40.0));
        assert_eq!(typed_number("12.5 px"), Some(12.5));
        assert_eq!(typed_number("7,5%"), Some(7.5));
        assert_eq!(typed_number("-3"), Some(-3.0));
        assert_eq!(typed_number("px"), None);
        assert_eq!(typed_number(""), None);
    }

    #[test]
    fn a_typed_number_reads_thousands_and_full_width_digits() {
        assert_eq!(typed_number("1,000"), Some(1000.0));
        assert_eq!(typed_number("1,500 px"), Some(1500.0));
        assert_eq!(typed_number("1,000,000"), Some(1_000_000.0));
        assert_eq!(typed_number("1,234.5"), Some(1234.5));
        assert_eq!(typed_number("1.234,5"), Some(1234.5));
        // One separator without three digits after it is the decimal mark.
        assert_eq!(typed_number("1,5"), Some(1.5));
        assert_eq!(typed_number("1,50"), Some(1.5));
        assert_eq!(typed_number("0,125"), Some(0.125));
        assert_eq!(typed_number("1.5"), Some(1.5));
        assert_eq!(typed_number("1.250"), Some(1.25));
        assert_eq!(typed_number("1.000"), Some(1.0));
        // As an input method types them.
        assert_eq!(typed_number("５０"), Some(50.0));
        assert_eq!(typed_number("１，５"), Some(1.5));
        assert_eq!(typed_number("−5"), Some(-5.0));
    }

    #[test]
    fn dragging_a_value_bar_puts_the_value_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut value = 50.0;
        let bar = bar_frame(&ctx, Vec::new(), &mut value).rect;
        assert_eq!(bar.width(), 200.0);
        let at = |along: f32| egui::pos2(bar.left() + along * bar.width(), bar.center().y);
        bar_frame(
            &ctx,
            vec![egui::Event::PointerMoved(at(0.75)), press(at(0.75), true)],
            &mut value,
        );
        assert_eq!(value, 50.0, "a press alone moves nothing");
        let dragged = bar_frame(&ctx, vec![egui::Event::PointerMoved(at(0.25))], &mut value);
        assert!(dragged.changed());
        assert_eq!(value, 25.0);
        bar_frame(&ctx, vec![egui::Event::PointerMoved(at(2.0))], &mut value);
        assert_eq!(value, 100.0);
        bar_frame(&ctx, vec![press(at(2.0), false)], &mut value);
        assert_eq!(value, 100.0);
    }

    #[test]
    fn a_click_on_a_value_bar_types_its_number() {
        let ctx = egui::Context::default();
        let mut value = 50.0;
        let bar = bar_frame(&ctx, Vec::new(), &mut value).rect;
        let at = egui::pos2(bar.left() + 20.0, bar.center().y);
        let click = |ctx: &egui::Context, value: &mut f32| {
            bar_frame(
                ctx,
                vec![egui::Event::PointerMoved(at), press(at, true)],
                value,
            );
            bar_frame(ctx, vec![press(at, false)], value);
            bar_frame(ctx, Vec::new(), value);
        };
        click(&ctx, &mut value);
        assert_eq!(value, 50.0, "a click moves nothing");
        // What is typed takes the place of the number, which is selected.
        bar_frame(&ctx, vec![egui::Event::Text("4".to_owned())], &mut value);
        bar_frame(&ctx, vec![egui::Event::Text("0 %".to_owned())], &mut value);
        assert_eq!(value, 50.0, "nothing is entered while typing");
        let entered = bar_frame(&ctx, vec![key(egui::Key::Enter)], &mut value);
        assert!(entered.changed());
        assert_eq!(value, 40.0);

        click(&ctx, &mut value);
        bar_frame(&ctx, vec![egui::Event::Text("900".to_owned())], &mut value);
        bar_frame(&ctx, vec![key(egui::Key::Escape)], &mut value);
        assert_eq!(value, 40.0, "Escape enters nothing");

        click(&ctx, &mut value);
        bar_frame(&ctx, vec![egui::Event::Text("900".to_owned())], &mut value);
        bar_frame(&ctx, vec![key(egui::Key::Enter)], &mut value);
        assert_eq!(value, 100.0, "a number past the range stops at its end");
    }
}
