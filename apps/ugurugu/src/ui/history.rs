// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The colour history and colour sets dock: switches cleanly between automatic
//! colour history (up to 256 used colours) and Clip Studio Paint-style colour
//! sets (Standard, Skin Tones, and a user-editable custom palette).

use egui::{Color32, CornerRadius, Sense, Stroke, Ui};
use ugu_core::ops::Rgba8;

use crate::canvas::Canvas;
use crate::i18n::{tr, tr_with};
use crate::theme;
use crate::widgets;

use super::args;

/// 2.2.13's swatch size and gap.
const SWATCH: f32 = 22.0;
const GAP: f32 = 2.0;
const MAX_CUSTOM_PALETTE: usize = 256;

/// Built-in CSP-style standard colour palette.
const STANDARD_SET: &[[u8; 3]] = &[
    [0, 0, 0],
    [64, 64, 64],
    [128, 128, 128],
    [192, 192, 192],
    [255, 255, 255],
    [230, 57, 70],
    [244, 162, 97],
    [233, 196, 106],
    [42, 157, 143],
    [38, 70, 83],
    [220, 38, 38],
    [234, 88, 12],
    [202, 138, 4],
    [22, 163, 74],
    [37, 99, 235],
    [79, 70, 229],
    [147, 51, 234],
    [219, 39, 119],
    [254, 202, 202],
    [254, 215, 170],
    [254, 240, 138],
    [187, 247, 208],
    [191, 219, 254],
    [221, 214, 254],
    [251, 207, 232],
    [127, 29, 29],
    [124, 45, 18],
    [113, 63, 18],
    [20, 83, 45],
    [30, 58, 138],
];

/// Built-in anime/illustration skin-tone palette.
const SKIN_SET: &[[u8; 3]] = &[
    [255, 245, 238],
    [255, 235, 220],
    [255, 224, 204],
    [249, 211, 186],
    [241, 194, 165],
    [232, 176, 147],
    [217, 155, 128],
    [198, 134, 107],
    [173, 107, 83],
    [141, 85, 62],
    [106, 61, 45],
    [72, 40, 30],
    [255, 206, 206],
    [247, 175, 175],
    [235, 145, 152],
    [218, 120, 135],
    [229, 190, 204],
    [199, 158, 176],
    [164, 122, 146],
    [126, 89, 114],
];

#[derive(Default)]
pub struct HistoryDock {
    pub(super) confirm_clear: bool,
    /// 0 = Color History, 1 = Color Sets.
    tab: usize,
    /// 0 = Standard, 1 = Skin tones, 2 = My palette.
    set_index: usize,
    /// User-added custom swatches (persisted via Settings).
    pub custom_palette: Vec<Rgba8>,
}

/// `#AARRGGBB`, as 2.2.13 names colours.
pub fn hex(Rgba8([r, g, b, a]): Rgba8) -> String {
    format!("#{a:02X}{r:02X}{g:02X}{b:02X}")
}

/// A colour over a two-tone check, so that see-through colours show as such.
pub fn paint_swatch(ui: &Ui, rect: egui::Rect, color: Rgba8) {
    let painter = ui.painter();
    let radius = CornerRadius::same(theme::radius::SMALL);
    let Rgba8([r, g, b, a]) = color;
    if a < 255 {
        painter.rect_filled(rect, radius, Color32::from_gray(200));
        let half = rect.size() / 2.0;
        for corner in [rect.min, rect.min + half] {
            painter.rect_filled(
                egui::Rect::from_min_size(corner, half),
                CornerRadius::ZERO,
                Color32::from_gray(150),
            );
        }
    }
    painter.rect_filled(rect, radius, Color32::from_rgba_unmultiplied(r, g, b, a));
}

impl HistoryDock {
    pub(super) fn confirm_clear(&mut self, ctx: &egui::Context, canvas: &mut Canvas) {
        if self.confirm_clear
            && let Some(clear) = widgets::confirm_removal(
                ctx,
                "clear color history",
                tr("color-history-clear"),
                tr("color-history-confirm"),
                tr("color-history-clear"),
            )
        {
            self.confirm_clear = false;
            if clear {
                canvas.tools_mut().colors.clear();
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, canvas: &mut Canvas) {
        widgets::segmented(
            ui,
            &mut self.tab,
            &[(0, tr("color-history-tab")), (1, tr("color-sets-tab"))],
            2,
        );
        ui.add_space(theme::space::XS);
        if self.tab == 0 {
            show_history(ui, canvas, &mut self.confirm_clear);
        } else {
            self.show_sets(ui, canvas);
        }
    }

    fn show_sets(&mut self, ui: &mut Ui, canvas: &mut Canvas) {
        let current = canvas.tools().color;
        widgets::segmented(
            ui,
            &mut self.set_index,
            &[
                (0, tr("color-set-standard")),
                (1, tr("color-set-skin")),
                (2, tr("color-set-custom")),
            ],
            3,
        );
        ui.add_space(theme::space::XS);
        if self.set_index == 2 {
            ui.horizontal(|ui| {
                let can_add = self.custom_palette.len() < MAX_CUSTOM_PALETTE
                    && !self.custom_palette.contains(&current);
                if widgets::button(
                    ui,
                    tr("color-set-add"),
                    widgets::Emphasis::Secondary,
                    can_add,
                )
                .clicked()
                {
                    self.custom_palette.push(current);
                }
            });
            ui.add_space(theme::space::XS);
        }
        let swatches: Vec<Rgba8> = match self.set_index {
            0 => STANDARD_SET
                .iter()
                .map(|&[r, g, b]| Rgba8([r, g, b, 255]))
                .collect(),
            1 => SKIN_SET
                .iter()
                .map(|&[r, g, b]| Rgba8([r, g, b, 255]))
                .collect(),
            _ => self.custom_palette.clone(),
        };
        let editable = self.set_index == 2;
        let mut chosen = None;
        let mut remove_idx = None;
        egui::ScrollArea::vertical()
            .id_salt("colour sets")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
                ui.horizontal_wrapped(|ui| {
                    for (idx, color) in swatches.into_iter().enumerate() {
                        let (rect, response) =
                            ui.allocate_exact_size(egui::Vec2::splat(SWATCH), Sense::click());
                        paint_swatch(ui, rect, color);
                        let (width, stroke) = if color == current {
                            (2.0, theme::accent_ink())
                        } else if response.hovered() {
                            (1.0, theme::text())
                        } else {
                            (1.0, theme::border())
                        };
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(theme::radius::SMALL),
                            Stroke::new(width, stroke),
                            egui::StrokeKind::Inside,
                        );
                        if response.has_focus() {
                            widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
                        }
                        let name = tr_with("color-history-swatch", &args([("color", hex(color))]));
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::Button,
                                response.enabled(),
                                name.clone(),
                            )
                        });
                        let tip = if editable {
                            format!("{}\n{}", hex(color), tr("color-set-remove-tip"))
                        } else {
                            hex(color)
                        };
                        let resp = response.on_hover_text(tip);
                        if resp.clicked() {
                            chosen = Some(color);
                        } else if editable && resp.secondary_clicked() {
                            remove_idx = Some(idx);
                        }
                    }
                });
            });
        if let Some(idx) = remove_idx {
            self.custom_palette.remove(idx);
        }
        if let Some(color) = chosen {
            canvas.tools_mut().choose_color(color);
        }
    }
}

fn show_history(ui: &mut Ui, canvas: &mut Canvas, confirm_clear: &mut bool) {
    let colors = canvas.tools().colors.colors().to_vec();
    let current = canvas.tools().color;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let clear = widgets::button(
                ui,
                tr("color-history-clear"),
                widgets::Emphasis::Secondary,
                !colors.is_empty(),
            );
            if clear.clicked() {
                *confirm_clear = true;
            }
        });
    });
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .id_salt("colour history")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
            ui.horizontal_wrapped(|ui| {
                for color in colors {
                    let (rect, response) =
                        ui.allocate_exact_size(egui::Vec2::splat(SWATCH), Sense::click());
                    paint_swatch(ui, rect, color);
                    let (width, stroke) = if color == current {
                        (2.0, theme::accent_ink())
                    } else if response.hovered() {
                        (1.0, theme::text())
                    } else {
                        (1.0, theme::border())
                    };
                    ui.painter().rect_stroke(
                        rect,
                        CornerRadius::same(theme::radius::SMALL),
                        Stroke::new(width, stroke),
                        egui::StrokeKind::Inside,
                    );
                    if response.has_focus() {
                        widgets::focus_ring(ui.painter(), rect, theme::radius::SMALL);
                    }
                    let name = tr_with("color-history-swatch", &args([("color", hex(color))]));
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::Button,
                            true,
                            color == current,
                            &name,
                        )
                    });
                    if response.on_hover_text(hex(color)).clicked() {
                        chosen = Some(color);
                    }
                }
            });
        });
    if let Some(color) = chosen {
        canvas.tools_mut().choose_color(color);
    }
}
