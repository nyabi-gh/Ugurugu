// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The layer command bar and its secondary commands.

use egui::{Ui, vec2};

use super::{LayerAction, can, merge_refusal, run};
use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::icons::Glyph;
use crate::shortcuts::{Action as A, Keymap};
use crate::ui::actions::{button_glyph, layer_action};
use crate::{theme, widgets};

const BAR: [A; 5] = [
    A::AddLayer,
    A::AddGroup,
    A::MergeDown,
    A::AddLayerMask,
    A::DeleteLayer,
];
const MORE: [A; 4] = [A::DuplicateLayer, A::Ungroup, A::LayerUp, A::LayerDown];
const FILTERS: [A; 8] = [
    A::AddGradientMap,
    A::AddScreentone,
    A::AddHueSaturation,
    A::AddBrightnessContrast,
    A::AddLevelCorrection,
    A::AddToneCurve,
    A::AddColorBalance,
    A::AddGaussianBlur,
];

fn command(action: A) -> LayerAction {
    layer_action(action).expect("the layer bar uses only layer commands")
}

fn menu_items(
    ui: &mut Ui,
    canvas: &Canvas,
    keys: &Keymap,
    actions: &[A],
    chosen: &mut Option<LayerAction>,
) {
    let width = actions
        .iter()
        .map(|&action| widgets::menu_item_width(ui, tr(action.label()), &keys.text(action)))
        .fold(widgets::MENU_WIDTH, f32::max);
    for &action in actions {
        let item = command(action);
        if widgets::menu_item(
            ui,
            width,
            tr(action.label()),
            &keys.text(action),
            None,
            can(item, canvas),
        )
        .clicked()
        {
            *chosen = Some(item);
        }
    }
}

fn refusal(command: LayerAction, canvas: &Canvas) -> Option<&'static str> {
    let session = canvas.session();
    let doc = session.document();
    let current = session.current_layer();
    if command == LayerAction::MergeDown {
        return if session.selected_layers().len() > 1 {
            Some(tr("layer-select-one"))
        } else {
            merge_refusal(doc, current)
        };
    }
    if can(command, canvas) {
        return None;
    }
    Some(tr(match command {
        LayerAction::Delete => "layer-keep-paint",
        LayerAction::AddGroup => "layer-group-target",
        LayerAction::AddMask(_) if doc.locked(current) => "edit-locked",
        LayerAction::AddMask(_) => "layer-mask-exists",
        _ => unreachable!("other primary layer commands are always available"),
    }))
}

pub(super) fn show(ui: &mut Ui, canvas: &mut Canvas, keys: &Keymap) {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.;
        let room = ui.available_width();
        let width = ((room - 6.) / (BAR.len() + 1) as f32)
            .floor()
            .min(theme::CONTROL_HEIGHT);
        let size = vec2(width, theme::CONTROL_HEIGHT);
        let glyph = (width - 3.).min(21.);
        let more = widgets::sized_icon_button(
            ui,
            Glyph::LayerMore,
            glyph,
            size,
            tr("layer-more"),
            tr("layer-more"),
            true,
        );
        egui::Popup::menu(&more).show(|ui| {
            menu_items(ui, canvas, keys, &MORE, &mut chosen);
            ui.separator();
            ui.menu_button(tr("layer-add-filter"), |ui| {
                menu_items(ui, canvas, keys, &FILTERS, &mut chosen);
            });
            if chosen.is_some() {
                ui.close();
            }
        });
        // Advance left to right in focus order, reserving the whole strip
        // before giving spare space to the gap after More.
        let slack = ui.available_width() - width * BAR.len() as f32;
        let delete_gap = if slack >= 12. { 6. } else { 0. };
        ui.add_space(slack - delete_gap);
        for button in BAR {
            if button == A::DeleteLayer {
                ui.add_space(delete_gap);
            }
            let action = if button == A::AddLayerMask && canvas.session().selection().is_some() {
                A::AddLayerMaskFromSelection
            } else {
                button
            };
            let item = command(action);
            let name = tr(action.label());
            let reason = refusal(item, canvas);
            let mut tip = widgets::with_key(name, &keys.text(action));
            if let Some(why) = reason {
                tip.push('\n');
                tip.push_str(why);
            }
            if widgets::sized_icon_button(
                ui,
                button_glyph(button),
                glyph,
                size,
                name,
                &tip,
                reason.is_none(),
            )
            .clicked()
            {
                chosen = Some(item);
            }
        }
    });
    if let Some(item) = chosen {
        run(item, canvas);
    }
}
