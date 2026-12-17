// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The Undo/Redo History dock panel: lists up to 500 recorded steps and jumps
//! directly to any step on click, as in Clip Studio Paint's History palette.

use egui::{CornerRadius, Sense, Ui};

use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::theme;

pub fn show(ui: &mut Ui, canvas: &mut Canvas) {
    let session = canvas.session();
    let undo_labels = session.undo_labels();
    let redo_labels = session.redo_labels();
    let first = tr(if session.history_trimmed() {
        "undo-history-earliest"
    } else {
        "undo-history-initial"
    });
    let current = undo_labels.len();
    let mut jump: Option<usize> = None;

    egui::ScrollArea::vertical()
        .id_salt("undo-history-list")
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            if history_row(ui, first, current == 0, false).clicked() {
                jump = Some(0);
            }
            for (idx, label) in undo_labels.iter().enumerate() {
                let step = idx + 1;
                if history_row(ui, label_text(label), step == current, false).clicked() {
                    jump = Some(step);
                }
            }
            for (offset, label) in redo_labels.iter().enumerate() {
                let step = current + offset + 1;
                if history_row(ui, label_text(label), false, true).clicked() {
                    jump = Some(step);
                }
            }
        });

    if let Some(target) = jump
        && let Err(error) = canvas.edit(|session| session.jump_history(target))
    {
        canvas.report(Err(error));
    }
}

// History labels are stable across language changes and may also be supplied
// by callers outside the desktop app.
fn label_text(label: &str) -> &str {
    tr(match label {
        "Add filter layer" => "layer-add-filter",
        "Add layer group" => "history-add-group",
        "Add layer mask" => "layer-mask-add",
        "Add layer" => "layer-add",
        "Add text" => "history-add-text",
        "Add to selection" => "history-select-add",
        "Animation settings" => "history-animation",
        "Blend" => "tool-blend-rail",
        "Canvas background" => "background-title",
        "Canvas size" => "canvas-size-section",
        "Change filter" => "history-filter",
        "Change layer blend mode" => "history-blend",
        "Change layer clipping" => "history-clip",
        "Copy and paste" => "selection-copy-paste",
        "Cut and paste" => "selection-cut-paste",
        "Delete layer mask" => "layer-mask-delete",
        "Delete layer" => "layer-delete",
        "Delete layers" => "history-delete-layers",
        "Delete" => "delete-selected",
        "Deselect" => "edit-deselect",
        "Draw" => "shape-paint",
        "Duplicate layer" => "layer-duplicate",
        "Edit stroke properties" => "restyle-title",
        "Erase mask" => "history-erase-mask",
        "Erase" => "history-erase",
        "Expand selection" => "selection-expand",
        "Fill" => "shape-paint-fill",
        "Flip canvas horizontally" => "edit-flip-canvas-h",
        "Flip canvas vertically" => "edit-flip-canvas-v",
        "Follow drawing settings" => "wobble-follow",
        "Gradient" => "tool-gradient-rail",
        "Image size" => "image-size-section",
        "Invert layer mask" => "layer-mask-invert",
        "Invert selection" => "edit-invert-selection",
        "Key easing" => "history-key-ease",
        "Layer color" => "layer-color",
        "Layer opacity" => "history-opacity",
        "Layer outline" => "history-outline",
        "Layer wobble" => "history-wobble",
        "Lock layer" => "layer-lock-unlock",
        "Lock transparent pixels" => "alpha-lock",
        "Make animation folder" => "history-folder",
        "Mask gradient" => "history-mask-gradient",
        "Merge down" => "layer-merge",
        "Merge layers" => "history-merge",
        "Move key" => "history-move-key",
        "Move layer into group" => "history-into-group",
        "Move layer on this frame" => "history-pose",
        "Move layer out of groups" => "history-out-of-group",
        "Move layer" => "layer-move",
        "Move layers on this frame" => "history-poses",
        "Move layers" => "history-move-layers",
        "Move pivot" => "history-pivot",
        "New cel" => "history-cel",
        "New tone" => "selection-tone",
        "Paint mask" => "history-paint-mask",
        "Paste key" => "key-paste",
        "Paste" => "history-paste",
        "Pixel mode" => "pixel-mode",
        "Place image" => "history-image",
        "Reference layer" => "reference",
        "Remove key" => "key-remove",
        "Rename layer" => "history-rename",
        "Rotate canvas 180°" => "edit-rotate-canvas-180",
        "Rotate canvas 90° CCW" => "edit-rotate-canvas-ccw",
        "Rotate canvas 90° CW" => "edit-rotate-canvas-cw",
        "Select all" => "edit-select-all",
        "Select area" => "history-select-area",
        "Select layer" => "history-select-layer",
        "Show cel" => "history-show-cel",
        "Show or hide layer" => "layer-show-hide",
        "Shrink selection" => "selection-shrink",
        "Reselect" => "select-again",
        "Intersect selection" => "history-select-intersect",
        "Subtract from selection" => "history-select-subtract",
        "Toggle layer mask" => "history-toggle-mask",
        "Transform selection" => "history-transform",
        "Ungroup" => "history-ungroup",
        _ => return label,
    })
}

fn history_row(ui: &mut Ui, label: &str, active: bool, dimmed: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::RadioButton,
            response.enabled(),
            active,
            label,
        )
    });
    let painter = ui.painter_at(rect);
    if active {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::SMALL),
            theme::control(),
        );
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left() + 2.0, rect.top() + 4.0),
            egui::vec2(3.0, rect.height() - 8.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), theme::accent());
    } else if response.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::SMALL),
            theme::hover(),
        );
    }
    let ink = if active {
        theme::text()
    } else if dimmed {
        theme::disabled()
    } else {
        theme::muted()
    };
    let galley = painter.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(theme::SMALL),
        ink,
    );
    let response = if galley.size().x > rect.width() - 16.0 {
        response.on_hover_text(label)
    } else {
        response
    };
    painter.galley(
        egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    if response.has_focus() {
        crate::widgets::focus_ring(&painter, rect, theme::radius::SMALL);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit::{Action, Role, Toggled};

    #[test]
    fn history_accessibility_identifies_current_and_redo_steps() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(ugu_core::document::Document::new([8, 8]), |_| {});
        canvas.edit(ugu_session::Session::add_layer).unwrap();
        for current in [1, 0] {
            let mut output = ctx.run_ui(Default::default(), |ui| show(ui, &mut canvas));
            output.textures_delta.clear();
            let tree = output.platform_output.accesskit_update.unwrap();
            for (index, key) in ["undo-history-initial", "layer-add"].iter().enumerate() {
                let (_, row) = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some(tr(key)))
                    .unwrap_or_else(|| panic!("missing {key}"));
                assert_eq!(row.role(), Role::RadioButton);
                assert!(row.supports_action(Action::Click));
                assert_eq!(
                    row.toggled(),
                    Some(if current == index {
                        Toggled::True
                    } else {
                        Toggled::False
                    })
                );
            }
            if current == 1 {
                canvas.edit(ugu_session::Session::undo).unwrap();
            }
        }
    }
}
