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

/// Both rows use the same six columns, even when the dock is narrow.
pub(super) struct Strip {
    left: f32,
    span: f32,
    width: f32,
    column: usize,
}

impl Strip {
    pub(super) fn new(ui: &mut Ui) -> Self {
        ui.spacing_mut().item_spacing.x = 0.;
        let room = ui.available_width();
        let width = (room / (BAR.len() + 1) as f32)
            .floor()
            .min(theme::CONTROL_HEIGHT);
        Self {
            left: ui.cursor().left(),
            span: room - width,
            width,
            column: 0,
        }
    }

    pub(super) fn next(&mut self, ui: &mut Ui) -> (egui::Vec2, f32) {
        // Anchor each column independently so rounding cannot push Delete past the edge.
        let x = self.left + self.span * self.column as f32 / BAR.len() as f32;
        ui.add_space(x - ui.cursor().left());
        self.column += 1;
        (
            vec2(self.width, theme::CONTROL_HEIGHT),
            (self.width - 3.).min(22.),
        )
    }
}

pub(super) fn show(ui: &mut Ui, canvas: &mut Canvas, keys: &Keymap) {
    let mut chosen = None;
    ui.horizontal(|ui| {
        let mut strip = Strip::new(ui);
        let (size, glyph) = strip.next(ui);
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
        for button in BAR {
            let (size, glyph) = strip.next(ui);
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
