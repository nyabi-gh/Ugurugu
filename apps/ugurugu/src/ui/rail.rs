// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use super::{actions, undo_and_redo};
use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::layout::{TOOL_RAIL, ToolRail};
use crate::shortcuts::Keymap;
use crate::{theme, widgets};
use egui::{PointerButton, Rect, Ui};

const GAP: f32 = 2.;
pub(super) const WIDTH: f32 = 2. * widgets::TOOL_SIZE + GAP + 8.; // two 4-point margins

/// Fixed above the scrolling tools, aligned with the dock headings.
pub(super) fn header(ui: &mut Ui, single: bool) -> bool {
    let name = tr(if single {
        "tools-two-columns"
    } else {
        "tools-one-column"
    });
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name));
    let painter = ui.painter();
    let ink = if response.hovered() {
        theme::text()
    } else {
        theme::muted()
    };
    if response.hovered() {
        painter.rect_filled(rect, theme::radius::CONTROL, theme::hover());
    }
    let center = rect.center();
    let direction = if single { 1. } else { -1. };
    let x = if single { center.x } else { rect.left() + 11. };
    for offset in [-2.5, 2.5] {
        let tip = egui::pos2(x + offset + direction * 2., center.y);
        let tail = tip - egui::vec2(direction * 4., 0.);
        painter.add(egui::Shape::line(
            vec![tail - egui::vec2(0., 4.), tip, tail + egui::vec2(0., 4.)],
            egui::Stroke::new(1.5, ink),
        ));
    }
    if !single {
        painter.text(
            center + egui::vec2(8., 0.),
            egui::Align2::CENTER_CENTER,
            tr("tools-rail"),
            egui::FontId::proportional(theme::SMALL),
            ink,
        );
    }
    painter.hline(
        rect.expand(4.).x_range(),
        rect.bottom() + 1.,
        egui::Stroke::new(1., theme::border()),
    );
    if response.has_focus() {
        widgets::focus_ring(painter, rect, theme::radius::CONTROL);
    }
    response.on_hover_text(name).clicked()
}

pub(super) fn show(
    ui: &mut Ui,
    canvas: &mut Canvas,
    keys: &Keymap,
    order: &mut ToolRail,
    single: bool,
    presets: &mut super::brushes::Presets,
    undo_buttons: Option<&mut super::layers::LayerDock>,
) {
    ui.spacing_mut().item_spacing = egui::Vec2::splat(GAP);
    let mut rects = [Rect::NOTHING; TOOL_RAIL.len()];
    let mut drag = None;
    let columns = if single { 1 } else { 2 };
    let tools = *order;
    for (row, pair) in tools.chunks(columns).enumerate() {
        ui.horizontal(|ui| {
            for (column, &(action, key)) in pair.iter().enumerate() {
                let i = row * columns + column;
                let response = ui
                    .push_id(action.id(), |ui| {
                        widgets::tool_button(
                            ui,
                            actions::button_glyph(action),
                            tr(key),
                            &keys.text(action),
                            actions::tool_selected(action, canvas),
                        )
                    })
                    .inner;
                rects[i] = response.rect;
                if response.clicked() {
                    actions::choose_tool(action, canvas, keys, presets);
                }
                let dropped = response.drag_stopped_by(PointerButton::Primary);
                if dropped || response.dragged_by(PointerButton::Primary) {
                    drag = Some((i, dropped));
                }
                widgets::context_menu(ui, &response).0.show(|ui| {
                    let mut item = |key, enabled| {
                        widgets::menu_item(ui, widgets::MENU_WIDTH, tr(key), "", None, enabled)
                            .clicked()
                    };
                    if item("tool-order-up", i > 0) {
                        order.swap(i, i - 1);
                    } else if item("tool-order-down", i + 1 < order.len()) {
                        order.swap(i, i + 1);
                    } else if item("tool-order-reset", *order != TOOL_RAIL) {
                        *order = TOOL_RAIL;
                    } else {
                        return;
                    }
                    ui.close();
                });
            }
        });
    }
    if let Some((from, dropped)) = drag
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
    {
        let strip = rects
            .iter()
            .copied()
            .fold(Rect::NOTHING, Rect::union)
            .expand(5.);
        if strip.contains(pos) && ui.clip_rect().contains(pos) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let stroke = egui::Stroke::new(2., theme::accent_ink());
            let slot = if single {
                let slot = rects.partition_point(|r| r.center().y < pos.y);
                let y = rects
                    .get(slot)
                    .map_or(rects[rects.len() - 1].bottom() + GAP * 0.5, |r| {
                        r.top() - GAP * 0.5
                    });
                ui.painter().hline(rects[from].x_range(), y, stroke);
                slot
            } else {
                // Insert on the nearer side of a button. The empty half of the
                // final row is also a drop target for the end of the list.
                let row_index = rects
                    .chunks(2)
                    .position(|pair| pos.y <= pair[0].bottom() + GAP * 0.5)
                    .unwrap_or((rects.len() - 1) / 2);
                let start = row_index * 2;
                let row = &rects[start..(start + 2).min(rects.len())];
                let column = row.partition_point(|r| r.center().x < pos.x);
                let slot = start + column;

                let x = row
                    .get(column)
                    .map_or(row[row.len() - 1].right() + GAP * 0.5, |r| {
                        r.left() - GAP * 0.5
                    });
                ui.painter().vline(x, row[0].y_range(), stroke);
                slot
            };
            let to = slot - usize::from(slot > from);
            if dropped {
                if to > from {
                    order[from..=to].rotate_left(1);
                } else {
                    order[to..=from].rotate_right(1);
                }
            } else {
                ui.scroll_to_rect(Rect::from_center_size(pos, egui::vec2(1., 48.)), None);
            }
        }
    }
    if let Some(layers) = undo_buttons {
        const GLYPH: f32 = 20.0;
        let height = 2.0 * (GLYPH + 8.0) + ui.spacing().item_spacing.y;
        ui.add_space((ui.available_height() - height).max(0.0));
        ui.vertical_centered(|ui| undo_and_redo(ui, canvas, layers, GLYPH));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Pos2, RawInput, vec2};
    use ugu_session::Tool;

    #[test]
    fn dragging_reorders_without_switching_tools_and_clicks_follow_the_new_order() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut order = TOOL_RAIL;
        let keys = Keymap::default();
        let frame = |canvas: &mut Canvas, order: &mut ToolRail, events| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(WIDTH, 320.))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    show(
                        ui,
                        canvas,
                        &keys,
                        order,
                        false,
                        &mut Default::default(),
                        None,
                    )
                },
            );
            output.textures_delta.clear();
        };
        let gesture = |canvas: &mut Canvas, order: &mut ToolRail, from, to| {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for events in [
                vec![],
                vec![Event::PointerMoved(from)],
                vec![button(from, true)],
                vec![Event::PointerMoved(to)],
                vec![button(to, false)],
            ] {
                frame(canvas, order, events);
            }
        };
        let eraser = egui::pos2(53., 53.);
        let top = egui::pos2(8., 12.);
        gesture(&mut canvas, &mut order, eraser, top);
        assert_eq!(order[0].0, crate::shortcuts::Action::Eraser);
        assert_eq!(order[1].0, crate::shortcuts::Action::Pen);
        assert_eq!(canvas.tool(), Tool::Pen);
        gesture(&mut canvas, &mut order, top, top);
        assert_eq!(canvas.tool(), Tool::Eraser);
        gesture(&mut canvas, &mut order, top, egui::pos2(64., 53.));
        assert_eq!(order, TOOL_RAIL);
        gesture(&mut canvas, &mut order, top, egui::pos2(60., 17.));
        assert_eq!(order[1], TOOL_RAIL[0]);
        gesture(&mut canvas, &mut order, egui::pos2(53., 17.), top);
        assert_eq!(order, TOOL_RAIL);
        gesture(&mut canvas, &mut order, eraser, egui::pos2(60., 230.));
        assert_eq!(order.last(), Some(&TOOL_RAIL[3]));
        gesture(
            &mut canvas,
            &mut order,
            egui::pos2(17., 230.),
            egui::pos2(42., 53.),
        );
        assert_eq!(order, TOOL_RAIL);
        gesture(&mut canvas, &mut order, eraser, egui::pos2(90., 4.));
        assert_eq!(order, TOOL_RAIL);
    }
}
