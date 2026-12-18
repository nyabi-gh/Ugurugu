// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The settings dialog: 2.2.13's tabs for general, drawing, files,
//! shortcuts and about, listed on the left, with each tab's settings in
//! cards on the right; each change is applied and kept at once, and a button
//! restores the defaults. 2.2.13's choice of wobbling while a stroke is
//! drawn is left out because 3.0 stops playback for a stroke.

use crate::canvas::Canvas;
use crate::files::Files;
use crate::i18n::{tr, tr_with};
use crate::icons::Glyph;
use crate::settings::{Language, Settings, Store};
use crate::shortcuts::{Action, Chord, KeySet, Keymap};
use crate::theme;
use crate::widgets;

use super::{Panels, actions, args};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Tab {
    #[default]
    General,
    Drawing,
    Files,
    Shortcuts,
    About,
}

impl Tab {
    const ALL: [Self; 5] = [
        Self::General,
        Self::Drawing,
        Self::Files,
        Self::Shortcuts,
        Self::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => tr("settings-general"),
            Self::Drawing => tr("settings-drawing"),
            Self::Files => tr("settings-files"),
            Self::Shortcuts => tr("settings-shortcuts"),
            Self::About => tr("settings-about"),
        }
    }
}

/// The dialog while open.
#[derive(Default)]
pub struct Dialog {
    tab: Tab,
    scroll_to_modifiers: bool,
    /// Whether the accent picker is open.
    picking_accent: bool,
    /// The action whose new key is awaited.
    capturing: Option<Action>,
    /// The key button to focus again: Escape, which stops the wait, also
    /// drops egui's focus.
    refocus: Option<Action>,
    /// Why the last key was refused.
    refusal: Option<String>,
    /// What the shortcut list is narrowed to.
    search: String,
    /// The app icon shown on the about tab, once it has been.
    icon: Option<egui::TextureHandle>,
    /// When the diagnostic info was last copied.
    copied: Option<std::time::Instant>,
    /// Which pressure curve control point (0 or 1) is currently dragged.
    pressure_drag: Option<usize>,
    /// Whether restoring the defaults waits for a yes: it takes back every
    /// shortcut set, on whichever tab it is pressed.
    confirming_restore: bool,
}

fn theme_name(mode: theme::Mode) -> &'static str {
    tr(match mode {
        theme::Mode::Dark => "settings-theme-dark",
        theme::Mode::Light => "settings-theme-light",
        theme::Mode::System => "settings-theme-system",
    })
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::System => tr("settings-language-system"),
        Language::English => "English",
        Language::Korean => "한국어",
        Language::Japanese => "日本語",
        Language::Chinese => "简体中文",
    }
}

/// Puts the tools and colour history kept in `settings` back, at start.
pub fn restore_tools(settings: &Settings, canvas: &mut Canvas) {
    if canvas.set_tools(settings.tools.clone()).is_err() {
        tracing::warn!("the tools were not restored: an edit is pending");
    }
}

/// Puts `settings` into effect everywhere but the interface language, which
/// waits for the next start.
impl Dialog {
    pub fn forget_textures(&mut self) {
        self.icon = None;
    }

    /// Open on the about tab, for Help > About.
    pub fn about() -> Self {
        Self {
            tab: Tab::About,
            ..Self::default()
        }
    }

    pub(super) fn modifiers() -> Self {
        Self {
            tab: Tab::Drawing,
            scroll_to_modifiers: true,
            ..Self::default()
        }
    }

    pub(super) fn shortcuts() -> Self {
        Self {
            tab: Tab::Shortcuts,
            ..Self::default()
        }
    }

    /// On the shortcuts tab, waiting for `action`'s new key.
    #[cfg(test)]
    pub(super) fn capturing(action: Action) -> Self {
        Self {
            tab: Tab::Shortcuts,
            capturing: Some(action),
            ..Self::default()
        }
    }
}

pub fn apply(
    ctx: &egui::Context,
    settings: &Settings,
    canvas: &mut Canvas,
    files: &mut Files,
    keys: &mut Keymap,
) {
    theme::set_accent(ctx, settings.accent);
    theme::set_mode(ctx, settings.theme);
    canvas.allow_animation(settings.wobble_animation);
    canvas.tools_mut().uses_pressure = settings.tools.uses_pressure;
    canvas.tools_mut().pressure_curve = settings.tools.pressure_curve;
    canvas.clip_studio = settings.shortcuts.set() == KeySet::ClipStudio;
    canvas.set_modifier_actions(settings.right_click_action, settings.ctrl_click_action);
    files.set_default_save_folder(settings.default_save_folder.clone());
    files.set_recent_files(settings.recent_files.clone());
    files.set_export_edge(settings.export_edge);
    files.set_pixel_export_times(settings.pixel_export_times);
    files.follow_updates(settings.check_updates);
    *keys = Keymap::new(&settings.shortcuts);
}

/// The list of tabs on the left, and the room the tab shown takes.
const SIDEBAR: f32 = 156.0;
const CONTENT: egui::Vec2 = egui::vec2(540.0, 400.0);
/// The narrowest the tab shown gets in a narrow window: its rows' controls
/// and a short title.
const LEAST_CONTENT: f32 = 280.0;
/// Between the list and the tab shown, with a line in the middle.
const GAP: f32 = theme::space::XXL;
/// Between the cards and the scroll bar.
const GUTTER: i8 = 14;

/// Shows the dialog if open, and takes a default save folder chosen in it.
/// `typed`: chords egui turns into clipboard events, for a new shortcut.
pub fn show(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    files: &mut Files,
    store: &mut Store,
    panels: &mut Panels,
    typed: &[Chord],
) {
    if let Some(folder) = files.take_chosen_save_folder() {
        store.change(|settings| settings.default_save_folder = Some(folder));
        apply(ctx, store.get(), canvas, files, &mut panels.keys);
    }
    if let Some(edge) = files.take_chosen_export_edge() {
        store.change(|settings| settings.export_edge = Some(edge));
        files.set_export_edge(Some(edge));
    }
    if let Some(times) = files.take_chosen_pixel_export_times() {
        store.change(|settings| settings.pixel_export_times = Some(times));
        files.set_pixel_export_times(Some(times));
    }
    if let Some(recent) = files.take_recent_files_changed() {
        store.change(|settings| settings.recent_files = recent);
    }
    let Some(dialog) = panels.settings.as_mut() else {
        return;
    };
    // Escape or a click outside answers the question over the settings.
    let asking = dialog.confirming_restore;
    let before = store.get().clone();
    let mut settings = before.clone();
    let mut close = false;
    let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(widgets::DIALOG_MARGIN);
    let modal = egui::Modal::new(egui::Id::new("settings dialog"))
        .frame(frame)
        .show(ctx, |ui| {
            // Narrower in a narrow window, so the dialog stays on screen.
            let beside = SIDEBAR + 2.0 * GAP + 1.0 + 2.0 * f32::from(widgets::DIALOG_MARGIN);
            let room = ui.ctx().content_rect().width() - beside - theme::space::L;
            let content = room.clamp(LEAST_CONTENT, CONTENT.x);
            ui.set_width(SIDEBAR + 2.0 * GAP + 1.0 + content);
            ui.label(
                egui::RichText::new(tr("settings-title"))
                    .size(theme::TITLE)
                    .strong()
                    .color(theme::text()),
            );
            widgets::space_after(ui, theme::space::XL);
            let mut line = 0.0;
            let body = ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(SIDEBAR);
                    sidebar_spacing(ui);
                    for tab in Tab::ALL {
                        let item = sidebar_item(ui, tab.title(), dialog.tab == tab);
                        if item.clicked() {
                            item.request_focus();
                            dialog.tab = tab;
                            dialog.picking_accent = false;
                            dialog.capturing = None;
                            dialog.refusal = None;
                        }
                    }
                });
                // egui's room after the list counts toward the gap.
                ui.add_space(GAP - ui.spacing().item_spacing.x);
                line = ui.cursor().left() + 0.5;
                ui.add_space(1.0 + GAP);
                ui.vertical(|ui| {
                    ui.set_width(content);
                    ui.label(
                        egui::RichText::new(dialog.tab.title())
                            .size(theme::HEADING)
                            .strong()
                            .color(theme::text()),
                    );
                    ui.add_space(theme::space::M);
                    // Shorter in a short window, so the buttons stay on screen.
                    let room = ui.ctx().content_rect().height() - 220.0;
                    let mut height = room.clamp(200.0, CONTENT.y);
                    if dialog.tab == Tab::Shortcuts {
                        let top = ui.cursor().top();
                        ui.scope(|ui| {
                            ui.set_max_width(content - f32::from(GUTTER));
                            shortcuts_header(ui, dialog, canvas, &mut settings, typed);
                        });
                        height = (height - (ui.cursor().top() - top)).max(80.0);
                    }
                    egui::ScrollArea::vertical()
                        .id_salt(("settings tab", dialog.tab))
                        .max_height(height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_height(height);
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 0,
                                    right: GUTTER,
                                    top: 0,
                                    bottom: 4,
                                })
                                .show(ui, |ui| match dialog.tab {
                                    Tab::General => general(ui, dialog, &mut settings),
                                    Tab::Drawing => drawing(ui, dialog, &mut settings),
                                    Tab::Files => save_folder(ui, files, &mut settings),
                                    Tab::Shortcuts => shortcuts(ui, dialog, canvas, &mut settings),
                                    Tab::About => about(ui, dialog),
                                });
                        });
                });
            });
            ui.painter()
                .vline(line, body.response.rect.y_range(), widgets::rule());
            widgets::divider(ui, theme::space::XL);
            ui.horizontal(|ui| {
                let restore = widgets::button(
                    ui,
                    tr("settings-restore-defaults"),
                    widgets::Emphasis::Secondary,
                    true,
                );
                if restore.clicked() {
                    dialog.confirming_restore = true;
                    // The settings keep running under the question, and a
                    // key awaited would take the keys meant for it.
                    dialog.picking_accent = false;
                    dialog.capturing = None;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if widgets::button(ui, tr("settings-close"), widgets::Emphasis::Primary, true)
                        .clicked()
                    {
                        close = true;
                    }
                });
            });
        });
    if dialog.confirming_restore && confirm_restore(ctx, dialog) {
        settings = settings.restored();
        dialog.picking_accent = false;
        dialog.capturing = None;
        dialog.refusal = None;
    }
    if settings != before {
        store.change(|kept| *kept = settings);
        apply(ctx, store.get(), canvas, files, &mut panels.keys);
    }
    if close || (modal.should_close() && !asking) {
        panels.settings = None;
    }
}

/// Asks over the settings whether to restore the defaults; whether to now.
fn confirm_restore(ctx: &egui::Context, dialog: &mut Dialog) -> bool {
    let mut restore = false;
    let mut cancel = false;
    let asked = widgets::dialog(
        ctx,
        "restore the default settings",
        420.0,
        tr("settings-restore-title"),
        Some(tr("settings-restore-text")),
        |ui| {
            widgets::dialog_buttons(ui, |ui| {
                use widgets::{Emphasis, button};
                cancel = button(ui, tr("dialog-cancel"), Emphasis::Secondary, true).clicked();
                let confirm = button(ui, tr("settings-restore-defaults"), Emphasis::Primary, true);
                widgets::default_button(ui, &confirm);
                restore = confirm.clicked();
            });
        },
    );
    if restore || cancel || asked.should_close() {
        dialog.confirming_restore = false;
    }
    restore
}

fn sidebar_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.y = theme::space::S;
}

/// A tab in the list on the left: a bar in the accent and a raised fill
/// mark the one shown.
fn sidebar_item(ui: &mut egui::Ui, text: &str, selected: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(SIDEBAR, 32.0), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, text)
    });
    let painter = ui.painter();
    if selected || response.hovered() || response.has_focus() {
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(theme::radius::CONTROL),
            theme::hover(),
        );
    }
    if selected {
        let bar = egui::Rect::from_min_size(
            egui::pos2(rect.left(), rect.top() + 8.0),
            egui::vec2(3.0, rect.height() - 16.0),
        );
        painter.rect_filled(bar, egui::CornerRadius::same(2), theme::accent_ink());
    }
    let ink = if selected || response.has_focus() {
        theme::text()
    } else {
        theme::muted()
    };
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(theme::BODY),
        ink,
    );
    painter.galley(
        egui::pos2(rect.left() + 14.0, rect.center().y - galley.size().y / 2.0),
        galley,
        ink,
    );
    if response.has_focus() {
        widgets::focus_ring(painter, rect, theme::radius::CONTROL);
    }
    response
}

fn general(ui: &mut egui::Ui, dialog: &mut Dialog, settings: &mut Settings) {
    widgets::section(ui, tr("settings-appearance"), true);
    widgets::card(ui, |ui| {
        widgets::setting_row(ui, true, tr("settings-theme"), None, |ui| {
            egui::ComboBox::from_id_salt("settings-theme")
                .selected_text(theme_name(settings.theme))
                .width(190.0)
                .show_ui(ui, |ui| {
                    for mode in theme::Mode::ALL {
                        widgets::choice(ui, &mut settings.theme, mode, theme_name(mode));
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::ComboBox,
                        true,
                        tr("settings-theme"),
                    )
                });
        });
        widgets::setting_row(ui, false, tr("settings-theme-color"), None, |ui| {
            accent_swatch(ui, dialog, settings);
        });
        if dialog.picking_accent {
            let [r, g, b] = settings.accent.unwrap_or(theme::DEFAULT_ACCENT);
            let mut color = [r, g, b, u8::MAX];
            ui.add_space(theme::space::XS);
            if super::picker::show(ui, &mut color, super::picker::Alpha::Opaque) {
                let [r, g, b, _] = color;
                settings.accent = (([r, g, b]) != theme::DEFAULT_ACCENT).then_some([r, g, b]);
            }
            // As much room as over it; the next row takes back egui's.
            ui.add_space(ui.spacing().item_spacing.y + theme::space::XS);
        }
        widgets::setting_row(
            ui,
            false,
            tr("settings-language"),
            Some(tr("settings-restart")),
            |ui| {
                egui::ComboBox::from_id_salt("settings language")
                    .selected_text(language_name(settings.language))
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for language in Language::ALL {
                            widgets::choice(
                                ui,
                                &mut settings.language,
                                language,
                                language_name(language),
                            );
                        }
                    })
                    .response
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            true,
                            tr("settings-language"),
                        )
                    });
            },
        );
    });

    widgets::section(ui, tr("settings-updates"), false);
    widgets::card(ui, |ui| {
        widgets::switch_row(
            ui,
            true,
            tr("settings-check-updates"),
            None,
            &mut settings.check_updates,
            true,
        );
    });
}

/// The accent as a swatch with its hex code, opening the picker.
fn accent_swatch(ui: &mut egui::Ui, dialog: &mut Dialog, settings: &Settings) {
    let [r, g, b] = settings.accent.unwrap_or(theme::DEFAULT_ACCENT);
    let color = egui::Color32::from_rgb(r, g, b);
    let swatch =
        widgets::color_swatch(ui, color, tr("settings-theme-color"), dialog.picking_accent);
    if swatch.clicked() {
        dialog.picking_accent = !dialog.picking_accent;
    }
}

fn drawing(ui: &mut egui::Ui, dialog: &mut Dialog, settings: &mut Settings) {
    widgets::card(ui, |ui| {
        // Off also takes away what plays the wobble: the preview and the
        // animated exports, as in 2.2.13, which did not say so.
        widgets::switch_row(
            ui,
            true,
            tr("settings-wobble-animation"),
            Some(tr("settings-wobble-animation-tip")),
            &mut settings.wobble_animation,
            true,
        );
        widgets::switch_row(
            ui,
            false,
            tr("settings-pixel-grid"),
            Some(tr("settings-pixel-grid-tip")),
            &mut settings.pixel_grid,
            true,
        );
        // Every brush and eraser at once; no tool keeps its own.
        widgets::switch_row(
            ui,
            false,
            tr("pen-pressure-use"),
            Some(tr("pen-pressure-tip")),
            &mut settings.tools.uses_pressure,
            true,
        );
    });
    widgets::section(ui, tr("settings-pressure-curve"), false);
    widgets::card(ui, |ui| {
        ui.add_enabled_ui(settings.tools.uses_pressure, |ui| {
            pressure_curve_editor(ui, dialog, &mut settings.tools.pressure_curve);
        });
    });
    if std::mem::take(&mut dialog.scroll_to_modifiers) {
        ui.scroll_to_cursor(Some(egui::Align::Min));
    }
    widgets::section(ui, tr("settings-modifiers"), false);
    widgets::card(ui, |ui| {
        use crate::settings::{CtrlClickAction, RightClickAction};
        let rc_label = |action: RightClickAction| match action {
            RightClickAction::Eyedropper => tr("modifier-eyedropper"),
            RightClickAction::Pan => tr("modifier-pan"),
            RightClickAction::None => tr("modifier-none"),
        };
        widgets::setting_row(ui, true, tr("settings-right-click"), None, |ui| {
            egui::ComboBox::from_id_salt("settings-right-click")
                .width(160.0)
                .selected_text(rc_label(settings.right_click_action))
                .show_ui(ui, |ui| {
                    for choice in [
                        RightClickAction::Eyedropper,
                        RightClickAction::Pan,
                        RightClickAction::None,
                    ] {
                        widgets::choice(
                            ui,
                            &mut settings.right_click_action,
                            choice,
                            rc_label(choice),
                        );
                    }
                });
        });
        let cc_label = |action: CtrlClickAction| match action {
            CtrlClickAction::MoveLayer => tr("modifier-move-layer"),
            CtrlClickAction::PickLayer => tr("modifier-pick-layer"),
            CtrlClickAction::None => tr("modifier-none"),
        };
        widgets::setting_row(
            ui,
            false,
            tr(if cfg!(target_os = "macos") {
                "settings-command-click"
            } else {
                "settings-ctrl-click"
            }),
            None,
            |ui| {
                egui::ComboBox::from_id_salt("settings-ctrl-click")
                    .width(160.0)
                    .selected_text(cc_label(settings.ctrl_click_action))
                    .show_ui(ui, |ui| {
                        for choice in [
                            CtrlClickAction::MoveLayer,
                            CtrlClickAction::PickLayer,
                            CtrlClickAction::None,
                        ] {
                            widgets::choice(
                                ui,
                                &mut settings.ctrl_click_action,
                                choice,
                                cc_label(choice),
                            );
                        }
                    });
            },
        );
    });
}

fn pressure_curve_editor(
    ui: &mut egui::Ui,
    dialog: &mut Dialog,
    curve: &mut ugu_session::PressureCurve,
) {
    use egui::{CornerRadius, Pos2, Sense, Stroke};
    use ugu_session::PressureCurve;

    ui.add_space(theme::space::S);
    ui.horizontal_top(|ui| {
        let side = 144.0;
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(side, side), Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        painter.rect_filled(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            theme::base(),
        );
        let grid = widgets::rule();
        for i in 1..4 {
            let f = i as f32 / 4.0;
            painter.vline(rect.left() + f * rect.width(), rect.y_range(), grid);
            painter.hline(rect.x_range(), rect.top() + f * rect.height(), grid);
        }
        painter.line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(1.0, theme::muted().gamma_multiply(0.45)),
        );
        let to_screen = |[x, y]: [f32; 2]| -> Pos2 {
            egui::pos2(
                rect.left() + x * rect.width(),
                rect.bottom() - y * rect.height(),
            )
        };
        let to_unit = |p: Pos2| -> [f32; 2] {
            [
                ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0),
                ((rect.bottom() - p.y) / rect.height()).clamp(0.0, 1.0),
            ]
        };
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(pos) = response.interact_pointer_pos()
        {
            let p1 = [curve.points[0], curve.points[1]];
            let p2 = [curve.points[2], curve.points[3]];
            let d0 = to_screen(p1).distance(pos);
            let d1 = to_screen(p2).distance(pos);
            if d0 <= 14.0 || d1 <= 14.0 {
                dialog.pressure_drag = Some(if d0 <= d1 { 0 } else { 1 });
            }
        }
        if response.dragged_by(egui::PointerButton::Primary)
            && let (Some(idx), Some(pos)) = (dialog.pressure_drag, response.interact_pointer_pos())
        {
            let [x, y] = to_unit(pos);
            if idx == 0 {
                curve.points[0] = x;
                curve.points[1] = y;
            } else {
                curve.points[2] = x;
                curve.points[3] = y;
            }
        }
        if response.drag_stopped() {
            dialog.pressure_drag = None;
        }
        let poly: Vec<Pos2> = (0..=48)
            .map(|i| {
                let x = i as f32 / 48.0;
                to_screen([x, curve.eval(x)])
            })
            .collect();
        painter.add(egui::Shape::line(poly, Stroke::new(2.0, theme::accent())));
        let p1s = to_screen([curve.points[0], curve.points[1]]);
        let p2s = to_screen([curve.points[2], curve.points[3]]);
        let handle_line = Stroke::new(1.0, theme::muted());
        painter.line_segment([rect.left_bottom(), p1s], handle_line);
        painter.line_segment([rect.right_top(), p2s], handle_line);
        for (idx, center) in [p1s, p2s].into_iter().enumerate() {
            let fill = if dialog.pressure_drag == Some(idx) {
                theme::accent()
            } else {
                theme::panel()
            };
            painter.circle(center, 5.0, fill, Stroke::new(1.5, theme::accent()));
        }
        painter.rect_stroke(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );

        ui.add_space(theme::space::M);
        ui.vertical(|ui| {
            for (label, preset) in [
                (tr("pressure-curve-soft"), PressureCurve::SOFT),
                (tr("pressure-curve-default"), PressureCurve::LINEAR),
                (tr("pressure-curve-hard"), PressureCurve::HARD),
            ] {
                let emphasis = if *curve == preset {
                    widgets::Emphasis::Primary
                } else {
                    widgets::Emphasis::Secondary
                };
                if widgets::button(ui, label, emphasis, true).clicked() {
                    *curve = preset;
                    dialog.pressure_drag = None;
                }
            }
        });
    });
    ui.add_space(theme::space::S);
}

fn default_documents_folder() -> Option<&'static std::path::Path> {
    static DOCUMENTS: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DOCUMENTS
        .get_or_init(ugu_platform::folder::documents)
        .as_deref()
}

fn save_folder(ui: &mut egui::Ui, files: &mut Files, settings: &mut Settings) {
    // The configured folder, or what "system default" means; checking that
    // the folder still exists is left to the dialogs.
    let shown = settings
        .default_save_folder
        .as_deref()
        .or(default_documents_folder())
        .map(|folder| folder.display().to_string())
        .unwrap_or_default();
    widgets::card(ui, |ui| {
        widgets::setting_row(ui, true, tr("settings-default-folder"), None, |ui| {
            let choose = widgets::button(
                ui,
                tr("settings-choose"),
                widgets::Emphasis::Secondary,
                true,
            );
            if choose.clicked() {
                files.choose_save_folder();
            }
        });
        egui::Frame::new()
            .fill(theme::panel())
            .corner_radius(egui::CornerRadius::same(theme::radius::CONTROL))
            .inner_margin(egui::Margin::symmetric(
                theme::space::L as i8,
                theme::space::M as i8,
            ))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(egui::RichText::new(&shown).monospace().color(theme::text()))
                        .wrap(),
                )
                .widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Label,
                        true,
                        format!("{}: {shown}", tr("settings-default-folder")),
                    )
                });
            });
        ui.add_space(theme::space::M);
        let system = widgets::button(
            ui,
            tr("settings-system-folder"),
            widgets::Emphasis::Secondary,
            settings.default_save_folder.is_some(),
        );
        if system.clicked() {
            settings.default_save_folder = None;
        }
        widgets::space_after(ui, theme::space::L);
    });
}

/// What was pressed while a new key is awaited.
#[derive(Debug, PartialEq)]
enum Pressed {
    Key(Chord),
    /// Tab without Ctrl, which goes on to move the focus.
    Cancel,
    Escape,
}

/// Takes the first key pressed in this frame, before the dialog's buttons
/// and its Escape handling see it. Tab without Ctrl still moves the focus
/// and ends the wait; Space, which pans the canvas, is not taken.
fn pressed(ctx: &egui::Context, typed: &[Chord]) -> Option<Pressed> {
    let mut found = typed.first().copied().map(Pressed::Key);
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let &egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if found.is_some() {
                return true;
            }
            let chord = Chord::new(modifiers, key);
            match key {
                egui::Key::Tab if !chord.assignable() => {
                    found = Some(Pressed::Cancel);
                    true
                }
                egui::Key::Escape if modifiers.is_none() => {
                    found = Some(Pressed::Escape);
                    false
                }
                _ if !chord.assignable() => false,
                _ => {
                    found = Some(Pressed::Key(chord));
                    false
                }
            }
        });
    });
    found
}

/// Above the list: takes the key awaited, and holds the search field, the
/// hint and why the last key was refused.
fn shortcuts_header(
    ui: &mut egui::Ui,
    dialog: &mut Dialog,
    canvas: &Canvas,
    settings: &mut Settings,
    typed: &[Chord],
) {
    key_set(ui, dialog, settings);
    ui.add_space(theme::space::S);
    let search = ui.add(
        egui::TextEdit::singleline(&mut dialog.search)
            .hint_text(tr("settings-shortcuts-search"))
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(
                theme::space::M as i8,
                theme::space::S as i8,
            )),
    );
    search.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::TextEdit,
            true,
            tr("settings-shortcuts-search"),
        )
    });
    if search.gained_focus() || search.clicked() {
        dialog.capturing = None;
    } else if let Some(action) = dialog.capturing
        && let Some(pressed) = pressed(ui.ctx(), typed)
    {
        dialog.capturing = None;
        if pressed == Pressed::Escape {
            dialog.refocus = Some(action);
        }
        if let Pressed::Key(key) = pressed {
            dialog.refusal = settings
                .shortcuts
                .assign(action, Some(key))
                .err()
                .map(|holder| conflict(holder, canvas));
        }
    }
    ui.add_space(theme::space::XS);
    ui.label(
        egui::RichText::new(tr("settings-shortcuts-hint"))
            .size(theme::SMALL)
            .color(theme::muted()),
    );
    if let Some(refusal) = &dialog.refusal {
        ui.colored_label(theme::accent_ink(), refusal);
    }
    ui.add_space(theme::space::S);
}

fn key_set_name(set: KeySet) -> &'static str {
    tr(match set {
        KeySet::Ugurugu => "settings-shortcut-set-ugurugu",
        KeySet::ClipStudio => "settings-shortcut-set-clip-studio",
    })
}

/// Which keys the actions start with; the keys chosen stay.
fn key_set(ui: &mut egui::Ui, dialog: &mut Dialog, settings: &mut Settings) {
    let mut set = settings.shortcuts.set();
    widgets::card(ui, |ui| {
        widgets::setting_row(
            ui,
            true,
            tr("settings-shortcut-set"),
            Some(tr("settings-shortcut-set-hint")),
            |ui| {
                egui::ComboBox::from_id_salt("settings shortcut set")
                    .selected_text(key_set_name(set))
                    .width(190.0)
                    .show_ui(ui, |ui| {
                        for each in KeySet::ALL {
                            widgets::choice(ui, &mut set, each, key_set_name(each));
                        }
                    })
                    .response
                    .widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            true,
                            tr("settings-shortcut-set"),
                        )
                    });
            },
        );
    });
    if set != settings.shortcuts.set() {
        settings.shortcuts.choose_set(set);
        dialog.capturing = None;
        dialog.refusal = None;
    }
    ui.add_space(theme::space::XS);
    if widgets::button(
        ui,
        tr("settings-shortcuts-reset"),
        widgets::Emphasis::Secondary,
        settings.shortcuts.has_overrides(),
    )
    .clicked()
    {
        settings.shortcuts.reset_overrides();
        dialog.capturing = None;
        dialog.refusal = None;
    }
}

/// Every action matching the search with its key, a field that waits for a
/// new key, and a button that clears it, as 2.2.13's shortcut tab.
fn shortcuts(ui: &mut egui::Ui, dialog: &mut Dialog, canvas: &Canvas, settings: &mut Settings) {
    let keys = Keymap::new(&settings.shortcuts);
    let query = dialog.search.trim().to_lowercase();
    let mut first = true;
    for (title, group) in actions::shortcut_groups() {
        let whole_group = query.is_empty() || title.to_lowercase().contains(&query);
        let mut shown = group
            .filter(|&action| {
                whole_group
                    || actions::label(action, canvas)
                        .to_lowercase()
                        .contains(&query)
                    || keys.bindings(action).to_lowercase().contains(&query)
                    || actions::shortcut_hint(action)
                        .is_some_and(|hint| hint.to_lowercase().contains(&query))
            })
            .peekable();
        if shown.peek().is_none() {
            continue;
        }
        widgets::section(ui, title, first);
        first = false;
        widgets::card(ui, |ui| {
            for (index, action) in shown.enumerate() {
                shortcut_row(ui, index == 0, dialog, canvas, settings, &keys, action);
            }
        });
    }
    if first {
        ui.label(egui::RichText::new(tr("settings-shortcuts-no-match")).color(theme::muted()));
    }
}

fn conflict(holder: Action, canvas: &Canvas) -> String {
    tr_with(
        "settings-shortcut-taken",
        &args([("action", actions::label(holder, canvas).to_owned())]),
    )
}

fn shortcut_row(
    ui: &mut egui::Ui,
    first: bool,
    dialog: &mut Dialog,
    canvas: &Canvas,
    settings: &mut Settings,
    keys: &Keymap,
    action: Action,
) {
    let name = actions::label(action, canvas);
    let capturing = dialog.capturing == Some(action);
    let key = keys.key(action);
    let text = match key {
        _ if capturing => tr("settings-shortcut-press").to_owned(),
        Some(key) => key.shown(),
        None => tr("settings-shortcut-none").to_owned(),
    };
    let restore = if key.is_none() {
        action.default_key(settings.shortcuts.set()).or_else(|| {
            (action == Action::Escape).then(|| Chord::new(egui::Modifiers::NONE, egui::Key::Escape))
        })
    } else {
        None
    };
    let (glyph, tip) = if restore.is_some() {
        (Glyph::Undo, tr("settings-shortcut-restore"))
    } else {
        (Glyph::Cancel, tr("settings-shortcut-clear"))
    };
    let (field, clear) =
        widgets::setting_row(ui, first, name, actions::shortcut_hint(action), |ui| {
            let clear = widgets::icon_button_tip(
                ui,
                glyph,
                12.0,
                &format!("{name}: {tip}"),
                tip,
                key.is_some() || restore.is_some(),
            );
            let field = key_field(ui, &text, capturing, key.is_some());
            (field, clear)
        });
    field.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("{name}: {text}"))
    });
    if dialog.refocus == Some(action) {
        dialog.refocus = None;
        field.request_focus();
    }
    if field.clicked() {
        dialog.capturing = (!capturing).then_some(action);
        dialog.refusal = None;
    }
    // egui does not scroll to a widget Tab moves the focus to.
    for response in [&field, &clear] {
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
    }
    if clear.clicked() {
        dialog.refusal = settings
            .shortcuts
            .assign(action, restore)
            .err()
            .map(|holder| conflict(holder, canvas));
        dialog.capturing = None;
    }
}

/// The key of an action as a field to click: outlined in the accent while
/// it waits for a new key, muted when there is none.
fn key_field(ui: &mut egui::Ui, text: &str, capturing: bool, assigned: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(184.0, 28.0), egui::Sense::click());
    let painter = ui.painter();
    let edge = if capturing {
        egui::Stroke::new(1.5, theme::accent_ink())
    } else if response.hovered() {
        egui::Stroke::new(1.0, theme::disabled())
    } else {
        egui::Stroke::new(1.0, theme::border())
    };
    painter.rect(
        rect,
        egui::CornerRadius::same(theme::radius::CONTROL),
        theme::control(),
        edge,
        egui::StrokeKind::Inside,
    );
    if response.has_focus() && !capturing {
        widgets::focus_ring(painter, rect, theme::radius::CONTROL);
    }
    let ink = if capturing || assigned {
        theme::text()
    } else {
        theme::muted()
    };
    let font = if assigned && !capturing {
        egui::FontId::monospace(theme::BODY)
    } else {
        egui::FontId::proportional(theme::BODY)
    };
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, ink);
    job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(
        egui::TextWrapMode::Truncate,
        (rect.width() - 12.0).max(1.0),
    );
    let galley = painter.layout_job(job);
    painter.galley(rect.center() - galley.size() / 2.0, galley, ink);
    response
}

/// The app icon at 128 pixels, decoded once.
fn app_icon() -> &'static egui::ColorImage {
    static ICON: std::sync::OnceLock<egui::ColorImage> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let started = std::time::Instant::now();
        let bytes = include_bytes!("../../../../resources/icons/Ugurugu.png");
        let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .map(|image| {
                image
                    .resize_exact(128, 128, image::imageops::FilterType::Lanczos3)
                    .to_rgba8()
            })
            .map(|pixels| egui::ColorImage::from_rgba_unmultiplied([128, 128], &pixels))
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "the app icon could not be read");
                egui::ColorImage::filled([128, 128], egui::Color32::TRANSPARENT)
            });
        tracing::debug!(
            ms = started.elapsed().as_secs_f64() * 1000.0,
            "app icon decoded"
        );
        image
    })
}

/// How long "Copied" stays on the copy button.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

fn about(ui: &mut egui::Ui, dialog: &mut Dialog) {
    let icon = dialog
        .icon
        .get_or_insert_with(|| {
            ui.ctx()
                .load_texture("app icon", app_icon().clone(), egui::TextureOptions::LINEAR)
        })
        .clone();
    widgets::card(ui, |ui| {
        ui.add_space(theme::space::XL);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new(&icon).fit_to_exact_size(egui::vec2(64.0, 64.0)));
            ui.add_space(theme::space::L);
            ui.vertical(|ui| {
                ui.add_space(theme::space::M);
                ui.label(
                    egui::RichText::new("Ugurugu")
                        .size(theme::DISPLAY)
                        .strong()
                        .color(theme::text()),
                );
                ui.label(
                    egui::RichText::new(format!(
                        "{}  \u{b7}  {}",
                        tr_with(
                            "settings-version",
                            &args([("version", env!("CARGO_PKG_VERSION").to_owned())]),
                        ),
                        tr_with(
                            "settings-build",
                            &args([("commit", crate::logs::COMMIT.to_owned())]),
                        ),
                    ))
                    .color(theme::muted()),
                );
            });
        });
        widgets::divider(ui, theme::space::L);
        ui.label(
            egui::RichText::new(tr("settings-credit-icon"))
                .size(theme::SMALL)
                .color(theme::muted()),
        );
        widgets::space_after(ui, theme::space::XL);
    });
    ui.add_space(theme::space::XL);
    widgets::card(ui, |ui| {
        let gpu = tr_with("settings-gpu", &args([("gpu", crate::logs::gpu())]));
        let copied = dialog.copied.is_some_and(|at| at.elapsed() < COPIED_FOR);
        widgets::setting_row(ui, true, tr("settings-diagnostics"), Some(&gpu), |ui| {
            let text = if copied {
                tr("settings-copied")
            } else {
                tr("settings-copy")
            };
            let button = widgets::button(ui, text, widgets::Emphasis::Secondary, true);
            button.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    tr("settings-copy-diagnostics"),
                )
            });
            if button.clicked() {
                ui.ctx().copy_text(crate::logs::summary());
                dialog.copied = Some(std::time::Instant::now());
            }
        });
        if copied {
            ui.ctx().request_repaint_after(COPIED_FOR);
        }
        widgets::setting_row(
            ui,
            false,
            tr("settings-logs"),
            Some(tr("settings-logs-hint")),
            |ui| {
                let button =
                    widgets::button(ui, tr("settings-open"), widgets::Emphasis::Secondary, true);
                button.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        true,
                        tr("settings-open-logs"),
                    )
                });
                if button.clicked() {
                    crate::logs::show_folder();
                }
            },
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focused_sidebar_item_has_room_for_its_outline() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            sidebar_spacing(ui);
            let item = sidebar_item(ui, "Shortcuts", true);
            let next = sidebar_item(ui, "About", false);
            assert!(item.rect.expand(3.0).bottom() < next.rect.top());
        });
        output.textures_delta.clear();
    }

    #[test]
    fn fixed_canvas_gestures_find_their_tools_even_after_rebinding() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.enable_accesskit();
        let canvas = Canvas::new(Files::new_canvas(), |_| {});
        let mut dialog = Dialog::shortcuts();
        let mut settings = Settings::default();
        settings.shortcuts.choose_set(KeySet::ClipStudio);
        settings.shortcuts.assign(Action::Hand, None).unwrap();
        settings.shortcuts.assign(Action::Eyedropper, None).unwrap();
        for (query, action) in [("Space", Action::Hand), ("Alt", Action::Eyedropper)] {
            dialog.search = query.to_owned();
            let mut out = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(CONTENT.x);
                shortcuts(ui, &mut dialog, &canvas, &mut settings);
                assert!(ui.min_size().x <= CONTENT.x + 1.);
            });
            out.textures_delta.clear();
            let tree = out.platform_output.accesskit_update.unwrap();
            assert!(
                tree.nodes.iter().any(|(_, node)| {
                    node.label()
                        .is_some_and(|name| name.starts_with(actions::label(action, &canvas)))
                }),
                "{query}"
            );
        }
    }

    #[test]
    fn restore_escape_without_resetting_other_shortcuts() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let canvas = Canvas::new(Files::new_canvas(), |_| {});
        let mut dialog = Dialog::shortcuts();
        let mut settings = Settings::default();
        settings.shortcuts.assign(Action::Fit, None).unwrap();
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(CONTENT.x);
                    let keys = Keymap::new(&settings.shortcuts);
                    shortcut_row(
                        ui,
                        true,
                        &mut dialog,
                        &canvas,
                        &mut settings,
                        &keys,
                        Action::Escape,
                    );
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        for tip in ["settings-shortcut-clear", "settings-shortcut-restore"] {
            let tree = frame(vec![]);
            let target_node = tree
                .nodes
                .iter()
                .find(|(_, node)| node.label().is_some_and(|label| label.ends_with(tr(tip))))
                .unwrap()
                .0;
            frame(vec![egui::Event::AccessKitActionRequest(
                egui::accesskit::ActionRequest {
                    action: egui::accesskit::Action::Click,
                    target_node,
                    target_tree: egui::accesskit::TreeId::ROOT,
                    data: None,
                },
            )]);
        }
        assert_eq!(
            settings.shortcuts.key(Action::Escape),
            Some(Chord::new(egui::Modifiers::NONE, egui::Key::Escape))
        );
        assert_eq!(settings.shortcuts.key(Action::Fit), None);
    }

    #[test]
    fn clicking_search_ends_a_pending_shortcut_assignment() {
        use egui::{Event, Modifiers, PointerButton, RawInput};

        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let canvas = Canvas::new(Files::new_canvas(), |_| {});
        let mut dialog = Dialog::capturing(Action::Fit);
        let mut settings = Settings::default();
        let original = settings.shortcuts.key(Action::Fit);
        let mut frame = |events| {
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(CONTENT.x);
                    shortcuts_header(ui, &mut dialog, &canvas, &mut settings, &[]);
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update
        };
        let tree = frame(vec![]).unwrap();
        let search = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(tr("settings-shortcuts-search")))
            .unwrap()
            .1
            .bounds()
            .unwrap();
        let pos = egui::pos2(search.x0 as f32 + 8., search.y0 as f32 + 8.);
        let modifiers = Modifiers::NONE;
        frame(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            }]);
        }
        frame(vec![
            Event::Key {
                key: egui::Key::L,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Event::Text("l".into()),
        ]);
        assert_eq!(dialog.search, "l");
        assert_eq!(settings.shortcuts.key(Action::Fit), original);
        assert!(dialog.refusal.is_none());
    }

    /// What a frame with `keys` pressed gives a waiting shortcut, and the
    /// keys left for the rest of the dialog.
    fn waiting(
        keys: &[(egui::Modifiers, egui::Key)],
        typed: &[Chord],
    ) -> (Option<Pressed>, Vec<egui::Key>) {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        for &(modifiers, key) in keys {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
        let mut result = (None, Vec::new());
        let mut output = ctx.run_ui(input, |ui| {
            let found = pressed(ui.ctx(), typed);
            let left = ui.input(|input| {
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::Key { key, .. } => Some(*key),
                        _ => None,
                    })
                    .collect()
            });
            result = (found, left);
        });
        output.textures_delta.clear();
        result
    }

    #[test]
    fn a_waiting_shortcut_takes_the_first_key() {
        let none = egui::Modifiers::NONE;
        let command = egui::Modifiers::COMMAND;
        let enter = Chord::new(none, egui::Key::Enter);
        assert_eq!(
            waiting(&[(none, egui::Key::Enter), (none, egui::Key::B)], &[]),
            (Some(Pressed::Key(enter)), vec![egui::Key::B])
        );
        // Escape stops waiting, and the dialog does not close on it.
        assert_eq!(
            waiting(&[(none, egui::Key::Escape)], &[]),
            (Some(Pressed::Escape), vec![])
        );
        // Tab stops waiting and still moves the focus.
        assert_eq!(
            waiting(&[(none, egui::Key::Tab)], &[]),
            (Some(Pressed::Cancel), vec![egui::Key::Tab])
        );
        // Ctrl+Tab is taken, so the next tab default can be given back.
        let next = Chord::new(command, egui::Key::Tab);
        assert_eq!(
            waiting(&[(command, egui::Key::Tab)], &[]),
            (Some(Pressed::Key(next)), vec![])
        );
        // Space is the canvas's.
        assert_eq!(waiting(&[(none, egui::Key::Space)], &[]), (None, vec![]));
        // Ctrl arrives as a key of its own before the key it is held with.
        let undo = Chord::new(command, egui::Key::Z);
        assert_eq!(
            waiting(
                &[(command, egui::Key::ControlLeft), (command, egui::Key::Z)],
                &[]
            ),
            (Some(Pressed::Key(undo)), vec![])
        );
        let copy = Chord::new(command, egui::Key::C);
        assert_eq!(waiting(&[], &[copy]), (Some(Pressed::Key(copy)), vec![]));
        assert_eq!(waiting(&[], &[]), (None, vec![]));
    }
}
