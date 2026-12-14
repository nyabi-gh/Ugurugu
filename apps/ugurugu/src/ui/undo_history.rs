// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The Undo/Redo History dock panel: lists up to 500 recorded steps and jumps
//! directly to any step on click, as in Clip Studio Paint's History palette.

use egui::{CornerRadius, Sense, Ui};

use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::theme;

pub fn show(ui: &mut Ui, canvas: &mut Canvas) {
    let undo_labels: Vec<String> = canvas
        .session()
        .undo_labels()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let redo_labels: Vec<String> = canvas
        .session()
        .redo_labels()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let current = undo_labels.len();
    let mut jump: Option<usize> = None;

    egui::ScrollArea::vertical()
        .id_salt("undo-history-list")
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            // Entry 0: initial opened/created state.
            if history_row(ui, tr("undo-history-initial"), current == 0, false).clicked() {
                jump = Some(0);
            }
            for (idx, label) in undo_labels.iter().enumerate() {
                let step = idx + 1;
                if history_row(ui, label, step == current, false).clicked() {
                    jump = Some(step);
                }
            }
            for (offset, label) in redo_labels.iter().enumerate() {
                let step = current + offset + 1;
                if history_row(ui, label, false, true).clicked() {
                    jump = Some(step);
                }
            }
        });

    if let Some(target) = jump
        && target != current
    {
        let _ = canvas.edit(|session| session.jump_history(target));
    }
}

fn history_row(ui: &mut Ui, label: &str, active: bool, dimmed: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 24.0), Sense::click());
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
    let galley = painter.layout(
        label.to_owned(),
        egui::FontId::proportional(theme::SMALL),
        ink,
        (rect.width() - 16.0).max(20.0),
    );
    painter.galley(
        egui::pos2(rect.left() + 10.0, rect.center().y - galley.size().y * 0.5),
        galley,
        ink,
    );
    response
}
