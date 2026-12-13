// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The canvas background dialog, after 2.2.13's `chooseBackgroundColor`: a
//! colour with alpha, where alpha 0 is a transparent background.

use ugu_core::ops::Rgba8;

use super::Panels;
use crate::canvas::Canvas;
use crate::i18n::tr;
use crate::{theme, widgets};

pub struct Dialog {
    /// Opaque: the alpha is kept apart, for the bar under the picker.
    color: [u8; 4],
    /// The alpha, in percent.
    opacity: f32,
}

impl Dialog {
    fn new(background: Rgba8) -> Self {
        let [r, g, b, a] = background.0;
        Self {
            color: [r, g, b, u8::MAX],
            opacity: f32::from(a) / 2.55,
        }
    }

    /// Straight RGBA.
    pub(super) fn color(&self) -> [u8; 4] {
        let [r, g, b, _] = self.color;
        [r, g, b, (self.opacity * 2.55).round() as u8]
    }

    #[cfg(test)]
    pub(super) fn set_alpha(&mut self, alpha: f32) {
        self.opacity = alpha * 100.0;
    }
}

pub fn open(canvas: &Canvas, panels: &mut Panels) {
    panels.background = Some(Dialog::new(canvas.session().document().background));
}

/// Shows the open dialog and sets the background when confirmed, as one
/// step.
pub fn show(ctx: &egui::Context, canvas: &mut Canvas, panels: &mut Panels) {
    let Some(dialog) = panels.background.as_mut() else {
        return;
    };
    let mut close = false;
    let mut apply = false;
    let modal = widgets::dialog(
        ctx,
        "background dialog",
        400.0,
        tr("background-title"),
        Some(tr("background-description")),
        |ui| {
            let editing_id = ui.id().with("background text editing");
            let was_editing: bool = ui.data(|data| data.get_temp(editing_id)).unwrap_or(false);
            widgets::card(ui, |ui| {
                ui.add_space(theme::space::M);
                // Preview the actual opacity in the top swatch over checkers
                // while keeping the single opacity slider below it.
                let mut preview = dialog.color();
                super::picker::show(ui, &mut preview, super::picker::Alpha::Preview);
                dialog.color = [preview[0], preview[1], preview[2], u8::MAX];
                ui.add_space(theme::space::XS);
                super::slider_row(
                    ui,
                    tr("opacity"),
                    tr("background-opacity"),
                    &mut dialog.opacity,
                    0.0..=100.0,
                    "%",
                    0,
                );
                widgets::space_after(ui, theme::space::M);
            });
            let editing = ui.ctx().text_edit_focused();
            ui.data_mut(|data| data.insert_temp(editing_id, editing));
            widgets::dialog_buttons(ui, |ui| {
                let back =
                    widgets::button(ui, tr("dialog-cancel"), widgets::Emphasis::Secondary, true);
                if back.clicked() {
                    close = true;
                }
                let ok = widgets::button(ui, tr("dialog-ok"), widgets::Emphasis::Primary, true);
                let none_focused = ui.memory(|memory| memory.focused().is_none());
                let enter = none_focused
                    && !editing
                    && !was_editing
                    && !back.has_focus()
                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                if ok.clicked() || enter {
                    apply = true;
                }
            });
        },
    );
    if apply {
        let color = Rgba8(dialog.color());
        let result = canvas.edit(|session| session.set_background(color));
        canvas.report(result);
        close = true;
    }
    if close || modal.should_close() {
        panels.background = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_keeps_itself_through_alpha_0_and_back() {
        let mut dialog = Dialog::new(Rgba8([200, 100, 50, 255]));
        dialog.set_alpha(0.0);
        assert_eq!(dialog.color(), [200, 100, 50, 0]);
        dialog.set_alpha(1.0);
        assert_eq!(dialog.color(), [200, 100, 50, 255]);
        // A transparent background opens with its own colour, not black.
        let low = Dialog::new(Rgba8([200, 100, 50, 10]));
        assert_eq!(low.color(), [200, 100, 50, 10]);
        for alpha in 0..=255 {
            assert_eq!(Dialog::new(Rgba8([1, 2, 3, alpha])).color()[3], alpha);
        }
    }
}
