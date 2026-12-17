// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The move tool's settings: where the current layer is on the frame
//! shown, as numbers, and its key there.

use ugu_core::keys::{Ease, limits};

use crate::canvas::Canvas;
use crate::i18n::{tr, tr_with};
use crate::icons::Glyph;
use crate::shortcuts::{Action, Keymap};
use crate::theme;
use crate::widgets;

use super::actions::button_glyph;

pub fn settings(ui: &mut egui::Ui, canvas: &mut Canvas, keys: &Keymap) {
    widgets::panel_heading(ui, tr("motion"));
    widgets::check_row(
        ui,
        tr("move-auto-select"),
        tr("move-auto-select"),
        &mut canvas.tools_mut().move_auto_select,
    )
    .on_hover_text(tr("move-auto-select-tip"));
    ui.add_space(theme::space::XS);

    if !canvas.animation_allowed() {
        ui.label(egui::RichText::new(tr("help-disabled")).color(theme::muted()));
        return;
    }

    let selected_count = canvas.session().selected_layers().len();
    if selected_count > 1 {
        let summary = tr_with(
            "layers-selected",
            &super::args([("count", selected_count.to_string())]),
        );
        ui.label(
            egui::RichText::new(summary)
                .size(theme::SMALL)
                .color(theme::muted()),
        );
        ui.add_space(theme::space::XS);
        ui.label(
            egui::RichText::new(tr("move-hint"))
                .size(theme::SMALL)
                .color(theme::muted()),
        );
        return;
    }

    let session = canvas.session();
    let layer = session.current_layer();
    let shown = session.pose(layer);
    let key = session.key_here(layer);
    // The session refuses these edits too; disabled, the panel says so
    // before a value is typed. Filter layers only animate opacity, not
    // spatial transforms or pivot.
    let locked = session.document().locked(layer);
    let is_filter = matches!(
        session.document().layer(layer).map(|l| &l.kind),
        Some(ugu_core::document::LayerKind::Filter(_))
    );
    // As tall either way, so that what follows holds still while playing
    // through frames with and without keys.
    let width = ui.available_width();
    let tallest = [tr("motion-keyed"), tr("motion-unkeyed"), tr("edit-locked")]
        .map(|text| {
            ui.painter()
                .layout(
                    text.to_owned(),
                    egui::FontId::proportional(theme::SMALL),
                    theme::muted(),
                    width,
                )
                .size()
                .y
        })
        .into_iter()
        .fold(0.0, f32::max);
    ui.allocate_ui(egui::vec2(width, tallest), |ui| {
        ui.set_min_height(tallest);
        ui.label(
            egui::RichText::new(if locked {
                tr("edit-locked")
            } else if key.is_some() {
                tr("motion-keyed")
            } else {
                tr("motion-unkeyed")
            })
            .size(theme::SMALL)
            .color(theme::muted()),
        );
    });
    let mut pose = shown;
    let offset = limits::OFFSET as f32;
    let mut x = pose.offset[0] as f32;
    let mut y = pose.offset[1] as f32;
    let mut rotation = pose.rotation as f32;
    let mut scale = pose.scale as f32 * 100.0;
    let mut opacity = pose.opacity as f32 * 100.0;
    let mut flip = pose.flip;
    let mut fields = Vec::new();
    let spatial = !locked && !is_filter;
    let flipped = ui
        .add_enabled_ui(!locked, |ui| {
            let mut row = |ui: &mut egui::Ui,
                           enabled: bool,
                           label: &str,
                           value: &mut f32,
                           range: std::ops::RangeInclusive<f32>,
                           suffix: &str| {
                widgets::form_row(ui, label, |ui| {
                    let response = ui
                        .add_enabled_ui(enabled, |ui| {
                            widgets::number(ui, value, range, suffix, 1, 96.0, label)
                        })
                        .inner;
                    fields.push(response);
                });
            };
            row(ui, spatial, tr("motion-x"), &mut x, -offset..=offset, " px");
            row(ui, spatial, tr("motion-y"), &mut y, -offset..=offset, " px");
            let turn = limits::ROTATION as f32;
            row(
                ui,
                spatial,
                tr("motion-rotation"),
                &mut rotation,
                -turn..=turn,
                "°",
            );
            let (low, high) = (*limits::SCALE.start() as f32, *limits::SCALE.end() as f32);
            row(
                ui,
                spatial,
                tr("motion-scale"),
                &mut scale,
                low * 100.0..=high * 100.0,
                "%",
            );
            // Named apart from the layer's own opacity, which a screen reader
            // also finds.
            widgets::form_row(ui, tr("motion-opacity"), |ui| {
                fields.push(widgets::number(
                    ui,
                    &mut opacity,
                    0.0..=100.0,
                    "%",
                    1,
                    96.0,
                    tr("motion-opacity-name"),
                ));
            });
            ui.add_enabled_ui(spatial, |ui| {
                widgets::check_row(ui, tr("motion-flip"), tr("motion-flip"), &mut flip)
            })
            .inner
        })
        .inner;
    // Only what was edited here is taken back: the fields hold f32, and a
    // pose dragged on the canvas is not one.
    let [moved_x, moved_y, turned, scaled, faded] = [0, 1, 2, 3, 4].map(|at| fields[at].changed());
    if moved_x {
        pose.offset[0] = f64::from(x);
    }
    if moved_y {
        pose.offset[1] = f64::from(y);
    }
    if turned {
        pose.rotation = f64::from(rotation);
    }
    if scaled {
        pose.scale = f64::from(scale) / 100.0;
    }
    if faded {
        pose.opacity = f64::from(opacity) / 100.0;
    }
    pose.flip = flip;
    let changed = moved_x || moved_y || turned || scaled || faded || flipped.changed();
    let dragging = fields.iter().any(egui::Response::dragged);
    let ended = fields
        .iter()
        .any(|field| field.drag_stopped() || field.lost_focus());
    if changed {
        if dragging {
            canvas.preview_pose(pose);
        } else {
            canvas.set_pose(pose);
        }
    } else if ended && canvas.session().posing().is_some() && !canvas.posing_on_canvas() {
        canvas.set_pose(pose);
    }

    ui.add_space(theme::space::S);
    widgets::panel_heading(ui, tr("ease"));
    ui.add_enabled_ui(key.is_some() && !locked, |ui| {
        let mut ease = key.map_or(Ease::Linear, |key| key.ease);
        let changed = widgets::segmented(
            ui,
            &mut ease,
            &[
                (Ease::Linear, tr("ease-linear")),
                (Ease::Smooth, tr("ease-smooth")),
                (Ease::Hold, tr("ease-hold")),
            ],
            3,
        )
        .changed();
        if changed {
            canvas.set_ease(ease);
        }
    });

    ui.add_space(theme::space::S);
    widgets::panel_heading(ui, tr("pivot"));
    type PivotDraft = (u64, ugu_core::document::LayerId, [f64; 2], [f32; 2]);
    let pivot = canvas.pivot();
    let generation = canvas.generation();
    let pivot_draft_id = ui.id().with("pivot draft");
    let draft: Option<PivotDraft> = ui.data(|data| data.get_temp(pivot_draft_id));
    if pivot.is_none() && draft.is_some() {
        ui.data_mut(|data| data.remove::<PivotDraft>(pivot_draft_id));
    }
    ui.add_enabled_ui(pivot.is_some() && spatial, |ui| {
        let [mut x, mut y] = match (pivot, draft) {
            (Some(was), Some((saved_gen, saved_layer, saved_from, saved_value)))
                if saved_gen == generation && saved_layer == layer && saved_from == was =>
            {
                saved_value
            }
            _ => pivot.unwrap_or_default().map(|value| value as f32),
        };
        let offset = limits::OFFSET as f32;
        let mut fields = Vec::new();
        for (label, value) in [(tr("pivot-x"), &mut x), (tr("pivot-y"), &mut y)] {
            widgets::form_row(ui, label, |ui| {
                fields.push(widgets::number(
                    ui,
                    value,
                    -offset..=offset,
                    " px",
                    1,
                    96.0,
                    label,
                ));
            });
        }
        let dragging = fields.iter().any(egui::Response::dragged);
        let ended = fields
            .iter()
            .any(|field| (field.changed() && !field.dragged()) || field.drag_stopped());
        if let Some(was) = pivot {
            if dragging {
                ui.data_mut(|data| {
                    data.insert_temp(pivot_draft_id, (generation, layer, was, [x, y]))
                });
            } else if ended {
                ui.data_mut(|data| data.remove::<PivotDraft>(pivot_draft_id));
                let moved = [f64::from(x), f64::from(y)];
                if moved != was.map(|value| f64::from(value as f32)) {
                    canvas.set_pivot(moved);
                }
            } else if draft.is_some() {
                ui.data_mut(|data| data.remove::<PivotDraft>(pivot_draft_id));
                // Repaint once so an abandoned draft does not remain shown.
                ui.ctx().request_repaint();
            }
        }
        let centre = canvas.drawing_centre();
        let tip = tr("pivot-centre-tip");
        if ui
            .add_enabled(centre.is_some(), egui::Button::new(tr("pivot-centre")))
            .on_hover_text(tip)
            .clicked()
            && let Some(centre) = centre
        {
            canvas.set_pivot(centre);
        }
    });

    ui.add_space(theme::space::S);
    ui.horizontal_wrapped(|ui| {
        let (glyph, text) = if key.is_some() {
            (Glyph::Remove, tr("key-remove"))
        } else {
            (button_glyph(Action::ToggleKey), tr("key-add"))
        };
        let tip = widgets::with_key(text, &keys.text(Action::ToggleKey));
        let others = [tr("key-add"), tr("key-remove")];
        let toggled = ui
            .add_enabled_ui(!locked, |ui| {
                widgets::text_icon_button_as_wide(ui, glyph, text, &tip, &others).clicked()
            })
            .inner;
        if toggled {
            canvas.toggle_key();
        }
        let tip = widgets::with_key(tr("key-previous"), &keys.text(Action::PreviousKey));
        let glyph = button_glyph(Action::PreviousKey);
        if widgets::icon_button_tip(ui, glyph, 22.0, tr("key-previous"), &tip, true).clicked() {
            canvas.step_key(-1);
        }
        let tip = widgets::with_key(tr("key-next"), &keys.text(Action::NextKey));
        let glyph = button_glyph(Action::NextKey);
        if widgets::icon_button_tip(ui, glyph, 22.0, tr("key-next"), &tip, true).clicked() {
            canvas.step_key(1);
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(key.is_some(), egui::Button::new(tr("key-copy")))
            .clicked()
        {
            canvas.copy_key();
        }
        if ui
            .add_enabled(
                canvas.copied_key().is_some() && !locked,
                egui::Button::new(tr("key-paste")),
            )
            .on_hover_text(tr("key-paste-tip"))
            .clicked()
        {
            canvas.paste_key();
        }
    });
    ui.add_space(theme::space::XS);
    ui.label(
        egui::RichText::new(tr("move-hint"))
            .size(theme::SMALL)
            .color(theme::muted()),
    );
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui::{Pos2, RawInput, Rect, vec2};
    use ugu_core::document::Document;
    use ugu_platform::clock::Ticks;
    use ugu_platform::pointer::{Buttons, PointerKind, PointerSample};
    use ugu_session::Tool;

    use super::*;
    use crate::input::{CanvasInput, Gesture};

    fn at(x: f64, y: f64) -> PointerSample {
        PointerSample {
            position: [x, y],
            pressure: None,
            tilt: None,
            twist: None,
            buttons: Buttons::empty(),
            in_contact: true,
            inverted: false,
            time: Ticks(0),
            frame_id: 0,
        }
    }

    #[test]
    fn a_drag_on_the_canvas_keys_where_it_ends_while_the_settings_show() {
        let ctx = egui::Context::default();
        let keys = Keymap::default();
        let mut canvas = Canvas::new(Document::new([400, 300]), |_| {});
        canvas.set_animation_tools(true);
        canvas.set_tool(Tool::Move).unwrap();
        let show = |canvas: &mut Canvas| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 600.0))),
                    ..RawInput::default()
                },
                |ui| settings(ui, canvas, &keys),
            );
            output.textures_delta.clear();
        };
        show(&mut canvas);
        let start = [200.0, 150.0];
        canvas.apply(CanvasInput::Begin(
            Gesture::Draw,
            PointerKind::Mouse,
            at(start[0], start[1]),
        ));
        // Steps that land between f32 values, as a zoomed view's do.
        let mut x = start[0];
        for _ in 0..30 {
            x += 4.0 / 0.65;
            canvas.apply(CanvasInput::Extend(at(x, start[1])));
            show(&mut canvas);
        }
        canvas.apply(CanvasInput::End(at(x, start[1])));
        show(&mut canvas);
        let layer = canvas.session().current_layer();
        let key = canvas.session().key_here(layer).unwrap();
        let moved = canvas.document_point([x, start[1]])[0] - canvas.document_point(start)[0];
        assert!(
            (key.pose.offset[0] - moved).abs() < 1e-3,
            "{:?} for {moved}",
            key.pose.offset
        );
        assert_eq!(
            canvas.session().undo_label(),
            Some("Move layer on this frame")
        );
        assert!(canvas.edit(|session| session.undo()).unwrap());
        assert!(canvas.session().key_here(layer).is_none(), "one step");
    }
    #[test]
    fn a_locked_layer_s_motion_cannot_be_edited_and_says_why() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let keys = Keymap::default();
        let mut canvas = Canvas::new(Document::new([400, 300]), |_| {});
        canvas.set_animation_tools(true);
        canvas.set_tool(Tool::Move).unwrap();
        let layer = canvas.session().current_layer();
        canvas
            .edit(|session| session.update_layer(layer, "Lock layer", |layer| layer.locked = true))
            .unwrap();
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 600.0))),
                ..RawInput::default()
            },
            |ui| settings(ui, &mut canvas, &keys),
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        // A field's row label shares its name; the control is what is meant,
        // and a label is found by its value.
        let control = |name: &str| {
            tree.nodes
                .iter()
                .find(|(_, node)| node.role() != Role::Label && node.label() == Some(name))
                .map(|(_, node)| node)
                .unwrap_or_else(|| panic!("no {name}"))
        };
        let text = |name: &str| {
            tree.nodes
                .iter()
                .any(|(_, node)| node.role() == Role::Label && node.value() == Some(name))
        };
        for name in [
            tr("motion-x"),
            tr("motion-y"),
            tr("motion-rotation"),
            tr("motion-scale"),
            tr("motion-opacity-name"),
            tr("motion-flip"),
            tr("pivot-centre"),
            tr("key-add"),
        ] {
            assert!(control(name).is_disabled(), "{name}");
        }
        assert!(
            !control(tr("key-next")).is_disabled(),
            "moving between keys"
        );
        assert!(text(tr("edit-locked")), "why");
    }

    #[test]
    fn the_settings_keep_their_place_on_frames_with_and_without_a_key() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let keys = Keymap::default();
        let mut canvas = Canvas::new(Document::new([400, 300]), |_| {});
        canvas.set_animation_tools(true);
        canvas.set_tool(Tool::Move).unwrap();
        let place = |canvas: &mut Canvas| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260.0, 600.0))),
                    ..RawInput::default()
                },
                |ui| settings(ui, canvas, &keys),
            );
            output.textures_delta.clear();
            let tree = output.platform_output.accesskit_update.unwrap();
            tree.nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label == tr("key-next")))
                .and_then(|(_, node)| node.bounds())
                .unwrap()
        };
        // Twice, as egui settles a new layout on its second pass.
        place(&mut canvas);
        let unkeyed = place(&mut canvas);
        canvas.toggle_key();
        assert!(
            canvas
                .session()
                .key_here(canvas.session().current_layer())
                .is_some()
        );
        place(&mut canvas);
        let keyed = place(&mut canvas);
        assert_eq!(unkeyed, keyed);
    }
}
