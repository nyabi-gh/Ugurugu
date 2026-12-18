// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use super::{actions, undo_and_redo};
use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::layout::{TOOL_RAIL, ToolRail};
use crate::shortcuts::Keymap;
use crate::{theme, widgets};
use egui::{PointerButton, Rect, Ui};

pub(super) fn show(
    ui: &mut Ui,
    canvas: &mut Canvas,
    keys: &Keymap,
    order: &mut ToolRail,
    presets: &mut super::brushes::Presets,
    undo_buttons: Option<&mut super::layers::LayerDock>,
) {
    ui.spacing_mut().item_spacing.y = 2.0;
    let mut rects = [Rect::NOTHING; TOOL_RAIL.len()];
    let mut drag = None;
    for (i, (action, key)) in (*order).into_iter().enumerate() {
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
                widgets::menu_item(ui, widgets::MENU_WIDTH, tr(key), "", None, enabled).clicked()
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
    if let Some((from, dropped)) = drag
        && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
    {
        let strip = rects[0].union(rects[rects.len() - 1]).expand(5.);
        if strip.contains(pos) && ui.clip_rect().contains(pos) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let slot = rects.partition_point(|r| r.center().y < pos.y);
            let to = slot - usize::from(slot > from);
            let y = rects
                .get(slot)
                .map_or(rects[rects.len() - 1].bottom() + 1., |r| r.top() - 1.);
            ui.painter().hline(
                rects[from].x_range(),
                y,
                egui::Stroke::new(2., theme::accent_ink()),
            );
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
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(48., 600.))),
                    events,
                    ..Default::default()
                },
                |ui| show(ui, canvas, &keys, order, &mut Default::default(), None),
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
        let eraser = egui::pos2(17., 125.);
        let top = egui::pos2(17., 5.);
        gesture(&mut canvas, &mut order, eraser, top);
        assert_eq!(order[0].0, crate::shortcuts::Action::Eraser);
        assert_eq!(order[1].0, crate::shortcuts::Action::Pen);
        assert_eq!(canvas.tool(), Tool::Pen);
        gesture(&mut canvas, &mut order, top, top);
        assert_eq!(canvas.tool(), Tool::Eraser);
        gesture(&mut canvas, &mut order, top, egui::pos2(17., 136.));
        assert_eq!(order, TOOL_RAIL);
        gesture(&mut canvas, &mut order, eraser, egui::pos2(75., 4.));
        assert_eq!(order, TOOL_RAIL);
    }
}
