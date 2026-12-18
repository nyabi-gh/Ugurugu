// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Offline help stays open beside the canvas.

use crate::i18n::{args, tr, tr_with};
use crate::shortcuts::{Action as A, Keymap};
use crate::widgets;

struct Topic {
    title: &'static str,
    paragraphs: &'static [&'static str],
    actions: &'static [A],
}

const fn topic(
    title: &'static str,
    paragraphs: &'static [&'static str],
    actions: &'static [A],
) -> Topic {
    Topic {
        title,
        paragraphs,
        actions,
    }
}

const TOPICS: &[Topic] = &[
    topic(
        "help-start",
        &["help-start-draw", "help-files-format", "help-start-export"],
        &[
            A::Pen,
            A::Brush,
            A::WobbleDock,
            A::Animate,
            A::Save,
            A::Help,
        ],
    ),
    topic(
        "help-draw",
        &[
            "help-drawing-tools",
            "help-hold-tool",
            "help-brush",
            "help-start-line",
            #[cfg(target_os = "macos")]
            "help-start-size-mac",
            #[cfg(not(target_os = "macos"))]
            "help-start-size",
            "help-start-fade",
            "help-shapes",
            "help-symmetry",
        ],
        &[
            A::ToolSettings,
            A::Hand,
            A::RotateView,
            A::SmallerBrush,
            A::LargerBrush,
            A::LessDensity,
            A::MoreDensity,
            A::LessOpacity,
            A::MoreOpacity,
            A::PreviousTool,
            A::NextTool,
            A::Pen,
            A::Brush,
            A::Blend,
            A::Eraser,
            A::Shape,
            A::SymmetryRuler,
            A::Symmetry,
            A::Eyedropper,
            A::SwapColors,
            A::TransparentColor,
        ],
    ),
    topic(
        "help-selection",
        &[
            "help-selection-shapes",
            "help-select",
            "help-selection-launcher",
            "help-selection-border",
            "help-fill",
            "help-moving-fills",
        ],
        &[
            A::Select,
            A::Wand,
            A::MultipleReference,
            A::DeleteSelected,
            A::ClearOutside,
            A::Fill,
            A::FillSelection,
            A::OutlineSelection,
            A::Transform,
            A::FreeTransform,
            A::ApplyTransform,
            A::Deselect,
            A::Reselect,
        ],
    ),
    topic(
        "help-stack",
        &[
            "help-layer-bar",
            "help-multi",
            "help-layer-pick",
            "help-layer-drag",
            "layer-color-tip",
            "help-alpha-lock",
            "help-clip",
            "help-start-outline",
        ],
        &[
            A::Layers,
            A::LayerColor,
            A::PickLayer,
            A::AddLayer,
            A::AddGroup,
            A::DuplicateLayer,
            A::Ungroup,
            A::LayerUp,
            A::LayerDown,
            A::DeleteLayer,
            A::ClipBelow,
            A::SelectAbove,
            A::SelectBelow,
        ],
    ),
    topic(
        "help-masks-and-merges",
        &[
            "help-mask-create",
            "help-mask-paint",
            "help-merge-down",
            "help-merge-still",
        ],
        &[
            A::AddLayerMask,
            A::AddLayerMaskFromSelection,
            A::ToggleLayerMask,
            A::InvertLayerMask,
            A::DeleteLayerMask,
            A::MergeDown,
            A::MergeSelected,
            A::MergeVisible,
            A::MergeVisibleNew,
        ],
    ),
    topic(
        "help-wobble",
        &[
            "help-flower",
            "help-image-wobble",
            "help-style",
            "wobble-follow-tip",
        ],
        &[A::WobbleDock, A::Animate],
    ),
    topic(
        "help-move",
        &[
            "help-move-still",
            "help-csp-modifiers",
            "help-animate-tools",
            "help-move-box",
            "help-animate-keys",
        ],
        &[A::AnimationTools, A::MoveLayer, A::ToggleKey, A::NextKey],
    ),
    topic(
        "help-animate",
        &[
            "help-animate-tools",
            "help-animate-cels",
            "help-animate-onion",
            "onion-skin-tip",
        ],
        &[
            A::AnimationTools,
            A::AnimationFolder,
            A::NewCel,
            A::OnionSkin,
            A::PreviousFrame,
            A::NextFrame,
        ],
    ),
    topic(
        "help-effects",
        &[
            "help-filter",
            "help-filter-mask",
            "help-start-pixel",
            "pattern-tip",
        ],
        &[
            A::Gradient,
            A::AddGradientMap,
            A::AddScreentone,
            A::AddHueSaturation,
            A::AddBrightnessContrast,
            A::AddLevelCorrection,
            A::AddToneCurve,
            A::AddColorBalance,
            A::AddGaussianBlur,
            A::PixelMode,
            A::ColorDock,
        ],
    ),
    topic(
        "help-media",
        &["text-hint", "help-insert", "help-subview"],
        &[A::Text, A::InsertImage, A::SubView],
    ),
    topic(
        "help-files",
        &[
            "help-files-format",
            "help-files-tabs",
            "help-history",
            "help-files-import",
            "help-files-older",
            "help-psd-open",
            "help-recover",
        ],
        &[
            A::Open,
            A::Save,
            A::SaveAs,
            A::NextTab,
            A::CloseTab,
            A::UndoHistory,
            A::Undo,
            A::Redo,
        ],
    ),
    topic(
        "help-output",
        &[
            "help-start-export",
            "help-alpha",
            "help-psd-export",
            "help-disabled",
        ],
        &[
            A::Background,
            A::Export,
            A::ExportPsd,
            A::ExportGif,
            A::ExportWebP,
        ],
    ),
    topic(
        "settings-shortcuts",
        &["help-again", "help-keysets"],
        A::ALL,
    ),
    topic(
        "help-install",
        &[
            "help-install-beside",
            #[cfg(windows)]
            "help-install-smartscreen",
            "help-install-updates",
        ],
        &[A::CheckUpdates],
    ),
    topic(
        "help-problems",
        &["help-disabled", "help-recover", "help-problems-logs"],
        &[A::Settings, A::ModifierSettings, A::About],
    ),
];

#[derive(Default)]
pub struct Guide {
    pub open: bool,
    query: String,
    page: usize,
}

fn shortcut(keys: &Keymap, action: A) -> String {
    let bindings = keys.bindings(action);
    let shown = if bindings.is_empty() {
        tr("settings-shortcut-none")
    } else {
        &bindings
    };
    let name = tr(action.label());
    match super::actions::shortcut_hint(action) {
        Some(hint) => format!("{name}   {shown}  ·  {hint}"),
        None => format!("{name}   {shown}"),
    }
}

fn paragraph(id: &'static str) -> String {
    match id {
        "help-layer-pick" | "help-layer-drag" | "help-multi" | "help-select" => {
            let modifier = if cfg!(target_os = "macos") {
                "⌘"
            } else {
                "Ctrl"
            };
            tr_with(id, &args([("modifier", modifier.to_owned())]))
        }
        _ => tr(id).to_owned(),
    }
}

impl Topic {
    fn text_matches(&self, query: &str) -> bool {
        query.is_empty()
            || tr(self.title).to_lowercase().contains(query)
            || self
                .paragraphs
                .iter()
                .any(|id| paragraph(id).to_lowercase().contains(query))
    }

    fn matches(&self, query: &str, keys: &Keymap) -> bool {
        self.text_matches(query)
            || (self.title == "settings-shortcuts"
                && super::actions::shortcut_groups()
                    .any(|(title, _)| title.to_lowercase().contains(query)))
            || self
                .actions
                .iter()
                .any(|&action| shortcut(keys, action).to_lowercase().contains(query))
    }
}

fn show_shortcuts(
    ui: &mut egui::Ui,
    title: &str,
    group: impl Iterator<Item = A>,
    keys: &Keymap,
    filter: &str,
) {
    let whole_group = filter.is_empty() || title.to_lowercase().contains(filter);
    let rows = group
        .map(|action| shortcut(keys, action))
        .filter(|row| whole_group || row.to_lowercase().contains(filter));
    for (index, row) in rows.enumerate() {
        if index == 0 {
            widgets::section(ui, title, false);
        }
        ui.label(row);
    }
}

impl Guide {
    pub fn show(&mut self, ctx: &egui::Context, keys: &Keymap) {
        if !self.open {
            return;
        }
        let mut open = true;
        let viewport = ctx.content_rect();
        egui::Window::new(tr("help-title"))
            .id(egui::Id::new("help window"))
            .open(&mut open)
            .collapsible(false)
            .default_size([620.0, 460.0])
            .max_width((viewport.width() - 24.0).max(260.0))
            .max_height((viewport.height() - 24.0).max(200.0))
            .default_pos(viewport.center())
            .pivot(egui::Align2::CENTER_CENTER)
            .show(ctx, |ui| self.contents(ui, keys));
        self.open = open;
    }

    fn contents(&mut self, ui: &mut egui::Ui, keys: &Keymap) {
        ui.horizontal(|ui| {
            let label = ui.label(tr("help-search"));
            ui.text_edit_singleline(&mut self.query)
                .labelled_by(label.id);
            if !self.query.is_empty() {
                let clear = ui.button("×").on_hover_text(tr("help-search-clear"));
                clear.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::WidgetType::Button,
                        ui.is_enabled(),
                        tr("help-search-clear"),
                    )
                });
                if clear.clicked() {
                    self.query.clear();
                }
            }
        });
        let query = self.query.trim().to_lowercase();
        let results: Vec<_> = TOPICS
            .iter()
            .enumerate()
            .filter_map(|(i, topic)| topic.matches(&query, keys).then_some(i))
            .collect();
        if results.is_empty() {
            ui.label(tr("help-empty"));
            return;
        }
        if !results.contains(&self.page) {
            self.page = results[0];
        }
        ui.separator();
        ui.horizontal_top(|ui| {
            let width = ui.available_width();
            ui.vertical(|ui| {
                ui.set_width((width * 0.32).min(195.0));
                egui::ScrollArea::vertical()
                    .id_salt("help-index")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for &i in &results {
                            ui.selectable_value(&mut self.page, i, tr(TOPICS[i].title));
                        }
                    });
            });
            ui.separator();
            ui.vertical(|ui| {
                let pos = results.iter().position(|&i| i == self.page).unwrap();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(pos > 0, egui::Button::new(tr("help-prev")))
                        .clicked()
                    {
                        self.page = results[pos - 1];
                    }
                    ui.label(format!("{} / {}", pos + 1, results.len()));
                    if ui
                        .add_enabled(pos + 1 < results.len(), egui::Button::new(tr("help-next")))
                        .clicked()
                    {
                        self.page = results[pos + 1];
                    }
                });
                let topic = &TOPICS[self.page];
                egui::ScrollArea::vertical()
                    .id_salt(("help-page", self.page))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        widgets::panel_heading(ui, tr(topic.title));
                        let show_all =
                            query.is_empty() || tr(topic.title).to_lowercase().contains(&query);
                        for &id in topic.paragraphs {
                            let text = paragraph(id);
                            if show_all || text.to_lowercase().contains(&query) {
                                ui.horizontal_top(|ui| {
                                    ui.weak("•");
                                    ui.add(egui::Label::new(text).wrap());
                                });
                                ui.add_space(crate::theme::space::XS);
                            }
                        }
                        let filter = if show_all { "" } else { &query };
                        if topic.title == "settings-shortcuts" {
                            for (title, group) in super::actions::shortcut_groups() {
                                show_shortcuts(ui, title, group, keys, filter);
                            }
                        } else {
                            let commands = topic.actions.iter().copied().filter(|&action| {
                                !show_all
                                    || !keys.bindings(action).is_empty()
                                    || matches!(action, A::Hand | A::Eyedropper)
                            });
                            show_shortcuts(ui, tr("settings-shortcuts"), commands, keys, filter);
                        }
                    });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcuts::{KeySet, Shortcuts};

    #[test]
    fn headings_paragraphs_and_commands_resolve() {
        for topic in TOPICS {
            for &id in topic.paragraphs {
                assert_ne!(paragraph(id), id);
            }
            for id in std::iter::once(topic.title)
                .chain(topic.actions.iter().map(|action| action.label()))
            {
                assert_ne!(tr(id), id);
            }
        }
    }

    #[test]
    fn layer_gestures_use_the_platform_command_key() {
        let key = if cfg!(target_os = "macos") {
            "⌘"
        } else {
            "Ctrl"
        };
        assert!(paragraph("help-layer-pick").contains(key));
        assert!(paragraph("help-layer-drag").contains(key));
    }

    #[test]
    fn editing_topics_are_found_by_their_current_commands() {
        for set in [KeySet::ClipStudio, KeySet::Ugurugu] {
            let keys = Keymap::new(&Shortcuts::in_set(set));
            for (title, action) in [
                ("help-draw", A::Pen),
                ("help-draw", A::Brush),
                ("help-draw", A::Blend),
                ("help-draw", A::Hand),
                ("help-draw", A::RotateView),
                ("help-draw", A::Eyedropper),
                ("help-draw", A::SmallerBrush),
                ("help-draw", A::LargerBrush),
                ("help-draw", A::TransparentColor),
                ("help-draw", A::SwapColors),
                ("help-draw", A::Eraser),
                ("help-selection", A::DeleteSelected),
                ("help-selection", A::FreeTransform),
                ("help-masks-and-merges", A::AddLayerMask),
                ("help-masks-and-merges", A::MergeVisible),
                ("help-effects", A::AddGaussianBlur),
                ("help-files", A::UndoHistory),
                ("help-media", A::SubView),
                ("help-output", A::ExportPsd),
            ] {
                let query = shortcut(&keys, action).to_lowercase();
                assert!(
                    TOPICS
                        .iter()
                        .any(|topic| topic.title == title && topic.matches(&query, &keys)),
                    "{title} not found for {query}"
                );
            }
        }
    }

    #[test]
    fn searching_a_menu_title_includes_every_command() {
        let keys = Keymap::new(&Shortcuts::in_set(KeySet::ClipStudio));
        let shortcuts = TOPICS
            .iter()
            .find(|t| t.title == "settings-shortcuts")
            .unwrap();
        let ctx = egui::Context::default();
        for (title, group) in super::super::actions::shortcut_groups() {
            let query = title.to_lowercase();
            assert!(shortcuts.matches(&query, &keys));
            let commands: Vec<_> = group.collect();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                show_shortcuts(ui, title, commands.iter().copied(), &keys, &query)
            });
            output.textures_delta.clear();
            for action in commands {
                let row = shortcut(&keys, action);
                let visible=output.shapes.iter().any(|shape|matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text()==row));
                assert!(visible, "{title} {row}");
            }
        }
    }

    #[test]
    fn search_finds_body_and_live_keys() {
        let mut settings = Shortcuts::in_set(KeySet::ClipStudio);
        let keys = Keymap::new(&settings);
        assert!(
            TOPICS
                .iter()
                .any(|topic| topic.matches("webp", &keys) && topic.title == "help-output")
        );
        assert_eq!(keys.bindings(A::Brush), "B");
        assert_eq!(keys.bindings(A::Pen), "P");
        assert!(keys.bindings(A::Animate).is_empty());
        assert!(shortcut(&keys, A::Animate).ends_with(tr("settings-shortcut-none")));
        // A primary key of another action is refused, whereas an alias yields
        // to an explicit assignment.
        settings
            .assign(A::Animate, A::Brush.default_key(KeySet::ClipStudio))
            .unwrap_err();
        settings
            .assign(A::Animate, A::Pen.default_key(KeySet::ClipStudio))
            .unwrap_err();
        settings
            .assign(A::Animate, A::OnionSkin.default_key(KeySet::Ugurugu))
            .unwrap();
        let changed = Keymap::new(&settings);
        assert_eq!(changed.bindings(A::Animate), "O");
        assert!(TOPICS[0].matches(&shortcut(&changed, A::Animate).to_lowercase(), &changed));
    }
}
