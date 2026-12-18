// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The window around the canvas, laid out as 2.2.13: menus on top, with
//! 2.2.13's quick access buttons at their right end, the tool rail and tool
//! settings on the left, wobble, colour and layers on the right, the
//! animation bar under the canvas and the status bar at the bottom. Only
//! what 3.0 can already do is shown.

mod actions;
mod background;
mod brushes;
mod color;
mod dock;
mod filter;
mod focus;
mod help;
mod history;
#[cfg(test)]
mod keyboard;
mod layers;
mod motion;
mod navigator;
mod picker;
mod rail;
mod resize;
mod restyle;
mod settings;
mod subview;
mod tabs;
mod text;
mod timeline;
mod undo_history;
mod window;

use crate::canvas::OnionSettings;
use crate::i18n::args;
use std::sync::Arc;
use ugu_core::document::{LayerKind, limits};
use ugu_core::edit::EditError;
use ugu_core::motion::frame_in_cycle;

use ugu_core::ops::{Affine, ImageMotion, MotionStyle, Sampling, Wobble};
use ugu_core::selection::{Combine, Selection};
use ugu_session::{FillSettings, Lasso, Reads, Session, ShapeKind, Tool};

use crate::canvas::{BRUSH_SIZES, BrushCursor, Canvas, Grip, HANDLES, RulerGrip, ZOOM_RANGE};
use crate::clipboard::Clipboard;
use crate::files::Files;
use crate::i18n::{tr, tr_with};
use crate::icons::{self, Glyph};
use crate::layout::Layout;
use crate::settings::Store;
use crate::shortcuts::{Action, Keymap};
use crate::theme;
use crate::widgets;

/// What the panels keep between frames: which are open, and edits in
/// progress that are committed as one undo step when they end.
#[derive(Default)]
pub struct Panels {
    launcher: Launcher,
    pub layers: layers::LayerDock,
    pub color: color::ColorDock,
    pub history: history::HistoryDock,
    pub subview: subview::SubView,
    pub navigator: navigator::Navigator,
    presets: brushes::Presets,
    dialog_open: bool,
    pick_font: bool,
    /// Where the panels are, and whether they and the animation bar are
    /// open.
    pub layout: Layout,
    docks: dock::Docks,
    /// Frames and frames per second being edited.
    animation: Option<(f32, f32)>,
    /// Wobble being edited, from a drag or typing.
    wobble: Option<(Option<ugu_core::document::LayerId>, Wobble)>,
    /// Whether the wobble panel edits the current layer instead of the
    /// whole drawing.
    wobble_layer: bool,
    /// Remember image options while temporarily switching to strokes.
    previous_image:
        std::collections::HashMap<Option<ugu_core::document::LayerId>, (u64, ImageMotion)>,
    /// The document point under the pointer, for the status bar.
    pub pointer: Option<[f64; 2]>,
    /// The canvas or image size dialog, while open.
    resize: Option<resize::ImageSize>,
    /// The stroke properties dialog, while open.
    restyle: Option<restyle::Dialog>,
    border: Option<ugu_core::selection::Border>,
    /// The canvas background dialog, while open.
    background: Option<background::Dialog>,
    /// The settings dialog, while open.
    settings: Option<settings::Dialog>,
    help: help::Guide,
    /// Which action each key runs.
    pub keys: Keymap,
    focus: focus::Return,
    /// The menu titles' ids, from the last frame.
    menus: [Option<egui::Id>; actions::MENUS.len()],
    /// Whether the OS's menu bar holds the menus, so the window shows none.
    pub native_menu: bool,
    /// The generation of the document the panels last showed.
    document: u64,
    /// The document tab being dragged, by where it is now.
    tab_drag: Option<usize>,
    /// The shown tab's document, its place and the number of tabs when the
    /// tab bar last brought it into view.
    tab_in_view: Option<(u64, usize, usize)>,
}

impl Panels {
    /// Drops every texture the panels made, which a new GPU device does not
    /// have; each is made again when next shown.
    pub fn forget_textures(&mut self) {
        self.layers.forget_textures();
        self.presets.forget_textures();
        self.subview.forget_textures();
        if let Some(settings) = self.settings.as_mut() {
            settings.forget_textures();
        }
    }

    /// Drops edits under way in the panels when another document is shown:
    /// another tab, or one made, opened or recovered.
    pub fn follow_document(&mut self, canvas: &Canvas) {
        let shown = canvas.generation();
        if shown == self.document {
            return;
        }
        self.layers.switch_document(self.document, shown);
        self.layers.keep_documents(&canvas.tab_generations());
        self.document = shown;
        self.border = None;
        self.animation = None;
        self.wobble = None;
        self.previous_image.clear();
    }

    pub fn with_native_menu(native_menu: bool) -> Self {
        Self {
            native_menu,
            ..Self::default()
        }
    }

    /// Puts `layout` in place of the one shown.
    pub fn set_layout(&mut self, layout: Layout) {
        self.layout = layout;
        self.docks.replaced();
    }
}

#[cfg(target_os = "macos")]
pub use actions::{native_bar, run_native};
pub use actions::{pointer_view, shortcuts};
use dock::{areas as dock_areas, floating as dock_floating};
pub use window::{Parts, Shown, window};

fn report_bool(step: &'static str, result: Result<bool, EditError>) {
    match result {
        Ok(done) => tracing::debug!(step, done, "history step"),
        Err(error) => tracing::warn!(%error, step, "undo or redo failed"),
    }
}

/// The menus, with Panels, undo and redo at the bar's right end. From the
/// keyboard, as in Windows: F10 or Alt alone goes to the first title and,
/// from a title, back, Alt and a title's letter opens that menu, Down opens
/// the focused one, and Left and Right go to the next menu while one is open.
pub fn menu_bar(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    files: &mut Files,
    clipboard: &mut Clipboard,
    panels: &mut Panels,
) {
    let (go_to, open) = menu_keys(ui.ctx(), &panels.menus);
    let mut chosen = None;
    let mut open_recent: Option<std::path::PathBuf> = None;
    egui::MenuBar::new().ui(ui, |ui| {
        for (index, (title, _, entries)) in actions::MENUS.iter().enumerate() {
            let title_resp = ui.menu_button(tr(title), |ui| {
                chosen = chosen.or(actions::items(ui, entries, canvas, panels));
                if *title == "menu-file" && !files.recent_files().is_empty() {
                    ui.separator();
                    ui.menu_button(tr("file-open-recent"), |ui| {
                        for path in files.recent_files() {
                            let label = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| path.display().to_string());
                            if ui
                                .button(label)
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                open_recent = Some(path.clone());
                                ui.close();
                            }
                        }
                    });
                }
            });
            let id = title_resp.response.id;
            panels.menus[index] = Some(id);
            if go_to == Some(index) {
                title_resp.response.request_focus();
                // Not also to the control the arrow points at.
                ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                let popup = egui::Popup::default_response_id(&title_resp.response);
                if open && !egui::Popup::is_id_open(ui.ctx(), popup) {
                    egui::Popup::open_id(ui.ctx(), popup);
                } else if !open {
                    egui::Popup::close_all(ui.ctx());
                }
            }
        }
        quick_buttons(ui, canvas, files, clipboard, panels);
    });
    if let Some(path) = open_recent {
        files.open_path(path, canvas);
    }
    if let Some(action) = chosen {
        actions::run(action, canvas, files, clipboard, panels);
    }
}

/// The menu the keys of this frame go to, if any, and whether to open it.
/// Takes those keys.
fn menu_keys(
    ctx: &egui::Context,
    menus: &[Option<egui::Id>; actions::MENUS.len()],
) -> (Option<usize>, bool) {
    if ctx.text_edit_focused() || ctx.memory(|memory| memory.top_modal_layer().is_some()) {
        return (None, false);
    }
    let popup_of = |id: egui::Id| egui::Popup::is_id_open(ctx, id.with("popup"));
    let open_menu = menus.iter().position(|id| id.is_some_and(popup_of));
    let focused = ctx.memory(|memory| memory.focused());
    let focused_menu = menus.iter().position(|id| id.is_some() && *id == focused);
    let count = menus.len();
    let mut found = (None, false);
    let mut leave = false;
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
            if modifiers.is_none()
                && key == egui::Key::F10
                && open_menu.is_none()
                && focused_menu.is_some()
            {
                leave = true;
                return false;
            }
            let to = if modifiers.is_none() {
                match (key, open_menu, focused_menu) {
                    (egui::Key::F10, ..) => Some((0, false)),
                    (egui::Key::ArrowRight, Some(menu), _) => Some(((menu + 1) % count, true)),
                    (egui::Key::ArrowLeft, Some(menu), _) => {
                        Some(((menu + count - 1) % count, true))
                    }
                    (egui::Key::ArrowDown, None, Some(menu)) => Some((menu, true)),
                    _ => None,
                }
            } else if modifiers.alt && !modifiers.ctrl && !modifiers.shift && !modifiers.mac_cmd {
                actions::MENUS
                    .iter()
                    .position(|(_, letter, _)| *letter == key)
                    .map(|menu| (menu, true))
            } else {
                None
            };
            let Some((menu, open)) = to else {
                return true;
            };
            found = (Some(menu), open);
            false
        });
    });
    if leave && found.0.is_none() {
        ctx.memory_mut(|memory| memory.surrender_focus(focused.expect("a menu")));
    }
    found
}

/// The canvas or image size, stroke properties, canvas background or
/// settings dialog and the help window, while one is open.
/// `typed`: chords egui turns into clipboard events, for a shortcut being
/// set in the settings.
pub fn dialogs(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    files: &mut Files,
    store: &mut Store,
    panels: &mut Panels,
    typed: &[crate::shortcuts::Chord],
) {
    resize::show(ctx, canvas, panels);
    restyle::show(ctx, canvas, panels);
    selection_border(ctx, canvas, panels);
    confirm_merge(ctx, canvas);
    background::show(ctx, canvas, panels);
    settings::show(ctx, canvas, files, store, panels, typed);
    panels.help.show(ctx, &panels.keys);
}

fn confirm_merge(ctx: &egui::Context, canvas: &mut Canvas) {
    use crate::canvas::MergeChoice;
    let Some(detail) = canvas.merge_warning() else {
        return;
    };
    let down = canvas.confirming_merge_down();
    let mut choice = None;
    let modal = widgets::dialog(
        ctx,
        "merge as still",
        480.0,
        tr(if down {
            "layer-merge"
        } else {
            "merge-motion-title"
        }),
        Some(detail),
        |ui| {
            widgets::dialog_buttons(ui, |ui| {
                use widgets::{Emphasis, button};
                if button(ui, tr("dialog-cancel"), Emphasis::Secondary, true).clicked() {
                    choice = Some(MergeChoice::Cancel);
                }
                if button(ui, tr("merge-replace"), Emphasis::Secondary, true).clicked() {
                    choice = Some(MergeChoice::Replace);
                }
                if !down && button(ui, tr("merge-copy"), Emphasis::Primary, true).clicked() {
                    choice = Some(MergeChoice::Copy);
                }
            })
        },
    );
    if choice.is_some() || modal.should_close() {
        canvas.finish_merge(choice.unwrap_or(MergeChoice::Cancel));
    }
}

fn selection_border(ctx: &egui::Context, canvas: &mut Canvas, panels: &mut Panels) {
    use ugu_core::selection::BorderPosition;
    let Some(border) = panels.border.as_mut() else {
        return;
    };
    let mut apply = false;
    let mut cancel = false;
    let modal = widgets::dialog(
        ctx,
        "selection border",
        380.0,
        tr("selection-border-title"),
        Some(tr("selection-border-tip")),
        |ui| {
            let mut field_focused = false;
            widgets::card(ui, |ui| {
                ui.add_space(theme::space::M);
                widgets::segmented(
                    ui,
                    &mut border.position,
                    &[
                        (BorderPosition::Inside, tr("selection-border-inside")),
                        (BorderPosition::Center, tr("selection-border-center")),
                        (BorderPosition::Outside, tr("selection-border-outside")),
                    ],
                    3,
                );
                widgets::form_row(ui, tr("layer-outline-width"), |ui| {
                    let mut width = f32::from(border.width);
                    let response = widgets::number(
                        ui,
                        &mut width,
                        1.0..=512.0,
                        " px",
                        0,
                        80.0,
                        tr("layer-outline-width"),
                    );
                    field_focused |= response.has_focus();
                    if response.changed() {
                        border.width = width.round() as u16;
                    }
                });
                widgets::checkbox(ui, &mut border.round, tr("selection-border-round"));
                widgets::space_after(ui, theme::space::M);
            });
            widgets::dialog_buttons(ui, |ui| {
                let back =
                    widgets::button(ui, tr("dialog-cancel"), widgets::Emphasis::Secondary, true);
                let ok = widgets::button(ui, tr("dialog-ok"), widgets::Emphasis::Primary, true);
                cancel = back.clicked();
                let none_focused = ui.memory(|memory| memory.focused().is_none());
                let enter = ui.input(|input| input.key_pressed(egui::Key::Enter))
                    && (field_focused || none_focused);
                apply = ok.clicked() || enter;
            });
        },
    );
    if apply {
        canvas.paint_selection(Some(*border));
    }
    if apply || cancel || modal.should_close() {
        panels.border = None;
    }
}

/// Puts the settings read at start into effect.
pub fn apply_settings(
    ctx: &egui::Context,
    store: &Store,
    canvas: &mut Canvas,
    files: &mut Files,
    panels: &mut Panels,
) {
    settings::restore_tools(store.get(), canvas);
    panels.set_layout(store.get().layout.clone());
    panels.history.custom_palette = store.get().custom_palette.clone();
    settings::apply(ctx, store.get(), canvas, files, &mut panels.keys);
}

/// Panels, undo and redo at the right end of the menu bar, which 2.2.13 put
/// in a quick access bar of their own. Laid out left to right, so that Tab
/// reaches them in the order they are seen.
fn quick_buttons(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    files: &mut Files,
    clipboard: &mut Clipboard,
    panels: &mut Panels,
) {
    // As tall as a menu title, so the bar keeps its height.
    const GLYPH: f32 = 20.0;
    const GROUP_GAP: f32 = 12.0;
    let side = GLYPH + 8.0;
    let width = 3.0 * side + 2.0 * ui.spacing().item_spacing.x + GROUP_GAP;
    ui.add_space((ui.available_width() - width).max(0.0));
    let button = widgets::icon_button(ui, Glyph::Panels, GLYPH, tr("panels-tip"), true);
    let chosen = egui::Popup::menu(&button)
        .show(|ui| actions::items(ui, actions::WINDOW, canvas, panels))
        .and_then(|shown| shown.inner);
    if let Some(action) = chosen {
        actions::run(action, canvas, files, clipboard, panels);
    }
    ui.add_space(GROUP_GAP);
    undo_and_redo(ui, canvas, &mut panels.layers, GLYPH);
}

/// One click to undo and redo, for a hand on a pen.
fn undo_and_redo(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    layers: &mut layers::LayerDock,
    glyph: f32,
) {
    let renaming = layers.pending_rename(canvas).is_some();
    let can_undo = renaming || canvas.session().undo_label().is_some();
    let can_redo = !renaming && canvas.session().redo_label().is_some();
    let undo = actions::button_glyph(Action::Undo);
    if widgets::icon_button(ui, undo, glyph, tr("edit-undo"), can_undo).clicked() {
        layers.finish_rename(canvas);
        report_bool("undo", canvas.edit(Session::undo));
    }
    let redo = actions::button_glyph(Action::Redo);
    if widgets::icon_button(ui, redo, glyph, tr("edit-redo"), can_redo).clicked() {
        report_bool("redo", canvas.edit(Session::redo));
    }
}

/// A row that is one value bar, named inside it.
fn slider_row(
    ui: &mut egui::Ui,
    label: &str,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    suffix: &str,
    decimals: usize,
) -> egui::Response {
    widgets::ValueBar {
        label,
        name,
        suffix,
        decimals,
        scale: widgets::Scale::Even,
    }
    .show(ui, value, range)
}

fn brush_percent(
    ui: &mut egui::Ui,
    key: &'static str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
) {
    let mut percent = *value * 100.0;
    let bounds = *range.start() * 100.0..=*range.end() * 100.0;
    if slider_row(ui, tr(key), tr(key), &mut percent, bounds, "%", 0).changed() {
        *value = percent / 100.0;
    }
}

pub fn tool_settings(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    let tool = canvas.tool();
    ui.add_space(theme::space::XS);
    // A placed image or pasted pixels wait with another tool too, and their
    // resampling is chosen here, pixel art's whole pixels included.
    if tool != Tool::Select && canvas.session().pending().is_some() {
        sampling_choice(ui, canvas);
        ui.add_space(theme::space::S);
    }
    match tool {
        Tool::Select => return selection_settings(ui, canvas),
        Tool::Wand | Tool::Fill => return fill_settings(ui, canvas, tool == Tool::Fill),
        Tool::Gradient => return gradient_settings(ui, canvas),
        Tool::Text => return text::settings(ui, canvas, &mut panels.pick_font, panels.dialog_open),
        Tool::Move => return motion::settings(ui, canvas, &panels.keys),
        Tool::Symmetry => return symmetry_settings(ui, canvas),
        Tool::Blend => return blend_settings(ui, canvas),
        Tool::Eyedropper => {
            widgets::panel_heading(ui, tr("pick-source"));
            let mut source = canvas.tools().pick_source;
            widgets::segmented(
                ui,
                &mut source,
                &[
                    (ugu_session::PickSource::Display, tr("pick-display")),
                    (
                        ugu_session::PickSource::CurrentLayer,
                        tr("pick-current-layer"),
                    ),
                ],
                2,
            );
            if source != canvas.tools().pick_source {
                canvas.tools_mut().pick_source = source;
            }
            ui.add_space(theme::space::S);
            ui.label(
                egui::RichText::new(tr("eyedropper-hint"))
                    .size(theme::SMALL)
                    .color(theme::muted()),
            );
            return;
        }
        // Drawn with the pen, whose settings follow.
        Tool::Shape => shape_settings(ui, canvas),
        Tool::Pen | Tool::Eraser => {}
    }
    // A preset can change the size, stabilization and available controls.
    panels.presets.picker(ui, canvas, tool);
    let mut settings = *canvas.brushes().get(tool);
    let before = settings;
    ui.add_space(theme::space::XS);
    let size_name = match tool {
        Tool::Eraser => tr("eraser-size"),
        Tool::Pen
        | Tool::Select
        | Tool::Wand
        | Tool::Fill
        | Tool::Gradient
        | Tool::Text
        | Tool::Eyedropper
        | Tool::Shape
        | Tool::Move
        | Tool::Symmetry
        | Tool::Blend => tr("brush-size"),
    };
    let range = BRUSH_SIZES[0]..=BRUSH_SIZES[BRUSH_SIZES.len() - 1];
    widgets::ValueBar {
        label: tr("size"),
        name: size_name,
        suffix: " px",
        decimals: 0,
        scale: widgets::Scale::Ratio,
    }
    .show(ui, &mut settings.width, range);
    let pixel = settings.preset.brush.engine == ugu_core::store::BrushEngine::Pixel;
    if pixel {
        settings.width = settings.width.round().max(1.0);
    } else {
        // The whole stroke at once, as Clip Studio Paint's opacity: a pen
        // does not build up where it crosses itself. Pixel brushes draw
        // opaque.
        let opacity_name = match tool {
            Tool::Eraser => tr("eraser-opacity"),
            _ => tr("brush-opacity"),
        };
        let mut opacity = settings.opacity * 100.0;
        slider_row(
            ui,
            tr("opacity"),
            opacity_name,
            &mut opacity,
            1.0..=100.0,
            "%",
            0,
        );
        settings.opacity = opacity / 100.0;
    }
    if tool == Tool::Pen && !pixel {
        let limits = ugu_core::store::limits::FADE;
        slider_row(
            ui,
            tr("stroke-fade"),
            tr("stroke-fade-name"),
            &mut settings.fade,
            limits,
            " px",
            0,
        )
        .on_hover_text(tr("stroke-fade-tip"));
    }
    // A shape is drawn with the pen's brush, its tip included.
    if matches!(tool, Tool::Pen | Tool::Shape)
        && !pixel
        && let ugu_core::store::TipShape::Image { angle, follow, .. } = settings.preset.brush.tip
    {
        let (mut turned, mut following) = (angle, follow);
        slider_row(
            ui,
            tr("tip-angle"),
            tr("tip-angle-name"),
            &mut turned,
            0.0..=359.0,
            "°",
            0,
        );
        widgets::check_row(ui, tr("tip-follow"), tr("tip-follow-name"), &mut following)
            .on_hover_text(tr("tip-follow-tip"));
        if (turned, following) != (angle, follow) {
            canvas
                .tools_mut()
                .turn_tip(settings.preset.id, turned, following);
            settings.preset = canvas.brushes().get(tool).preset;
        }
    }
    // A shape is not drawn by hand, so nothing steadies it.
    if tool != Tool::Shape {
        let mut stabilization = settings.stabilizer * 100.0;
        slider_row(
            ui,
            tr("stabilization"),
            tr("stabilization-name"),
            &mut stabilization,
            0.0..=100.0,
            "%",
            0,
        )
        .on_hover_text(tr("stabilization-tip"));
        settings.stabilizer = stabilization / 100.0;
        widgets::checkbox(
            ui,
            &mut canvas.tools_mut().stabilize_by_speed,
            tr("stabilization-speed"),
        )
        .on_hover_text(tr("stabilization-speed-tip"));
    }
    // A pixel brush never antialiases, nor a soft or image tip. Unlike
    // 2.2.13's, whose erasers always antialias, an eraser has the choice
    // too. A shape's checkbox is also its fill's edge.
    let antialias_counts = ugu_render::dab::antialias_counts(&settings.preset.brush);
    if !pixel
        && (tool == Tool::Shape || (matches!(tool, Tool::Pen | Tool::Eraser) && antialias_counts))
    {
        widgets::checkbox(ui, &mut settings.antialias, tr("antialiasing-name"))
            .on_hover_text(tr("antialiasing-tip"));
    }
    if !pixel {
        ui.add_space(theme::space::XS);
        egui::CollapsingHeader::new(tr("brush-details"))
            .id_salt("brush-details")
            .default_open(false)
            .show(ui, |ui| {
                let b = &mut settings.preset.brush;
                use ugu_core::store::{BrushEngine, limits};
                brush_percent(ui, "brush-flow", &mut b.flow, 0.01..=1.0);
                if b.engine == BrushEngine::Airbrush {
                    brush_percent(ui, "brush-hardness", &mut b.hardness, 0.0..=1.0);
                }
                if matches!(b.engine, BrushEngine::Airbrush | BrushEngine::Spray) {
                    brush_percent(ui, "brush-spacing", &mut b.spacing, limits::SPACING);
                }
                brush_percent(ui, "brush-size-pressure", &mut b.size_dynamics, 0.0..=1.0);
                brush_percent(
                    ui,
                    "brush-opacity-pressure",
                    &mut b.opacity_dynamics,
                    0.0..=1.0,
                );

                if tool == Tool::Pen {
                    slider_row(
                        ui,
                        tr("brush-taper-start"),
                        tr("brush-taper-start"),
                        &mut b.taper_start,
                        ugu_core::store::limits::TAPER,
                        " px",
                        0,
                    );
                    slider_row(
                        ui,
                        tr("brush-taper-end"),
                        tr("brush-taper-end"),
                        &mut b.taper_end,
                        ugu_core::store::limits::TAPER,
                        " px",
                        0,
                    );
                }

                brush_percent(
                    ui,
                    "brush-wobble-scale",
                    &mut b.wobble_scale,
                    limits::WOBBLE_SCALE,
                );
                if b.engine == BrushEngine::Spray {
                    brush_percent(ui, "brush-scatter", &mut b.scatter, limits::SCATTER);
                    brush_percent(
                        ui,
                        "brush-particle-size",
                        &mut b.particle_size,
                        limits::PARTICLE_SIZE,
                    );
                    brush_percent(ui, "brush-density", &mut b.density, limits::DENSITY);
                    brush_percent(ui, "brush-size-jitter", &mut b.size_jitter, 0.0..=1.0);

                    widgets::check_row(
                        ui,
                        tr("brush-animated-jitter"),
                        tr("brush-animated-jitter"),
                        &mut b.animated_jitter,
                    );
                }

                if let Some(default_preset) = canvas.tools().find_preset(settings.preset.id)
                    && *b != default_preset.brush
                    && widgets::button(ui, tr("brush-reset"), widgets::Emphasis::Secondary, true)
                        .clicked()
                {
                    *b = default_preset.brush;
                }
            });
    }
    if settings != before {
        *canvas.brushes_mut().get_mut(tool) = settings;
    }
}

/// Settings for the Blend tool (`J`): Mix / Blur / Smear.
fn blend_settings(ui: &mut egui::Ui, canvas: &mut Canvas) {
    use ugu_core::ops::BlendBrushMode;
    let mut blend = canvas.tools().blend;
    let before = blend;
    widgets::panel_heading(ui, tr("tool-blend-rail"));
    if canvas.session().pixel_mode() {
        ui.label(
            egui::RichText::new(tr("blend-pixel-mode"))
                .size(theme::SMALL)
                .color(theme::muted()),
        );
        ui.add_space(theme::space::XS);
    }
    ui.add_enabled_ui(!canvas.session().pixel_mode(), |ui| {
        widgets::segmented(
            ui,
            &mut blend.mode,
            &[
                (BlendBrushMode::Mix, tr("blend-tool-mix")),
                (BlendBrushMode::Blur, tr("blend-tool-blur")),
                (BlendBrushMode::Smear, tr("blend-tool-smear")),
            ],
            3,
        );
        ui.add_space(theme::space::XS);
        let range = BRUSH_SIZES[0]..=BRUSH_SIZES[BRUSH_SIZES.len() - 1];
        widgets::ValueBar {
            label: tr("size"),
            name: tr("brush-size"),
            suffix: " px",
            decimals: 0,
            scale: widgets::Scale::Ratio,
        }
        .show(ui, &mut blend.width, range);

        let mut strength = blend.strength * 100.0;
        slider_row(
            ui,
            tr("blend-strength"),
            tr("blend-strength"),
            &mut strength,
            1.0..=100.0,
            "%",
            0,
        );
        blend.strength = (strength / 100.0).clamp(0.01, 1.0);

        if blend.mode != BlendBrushMode::Blur {
            let mut stretch = blend.stretch * 100.0;
            slider_row(
                ui,
                tr("blend-stretch"),
                tr("blend-stretch"),
                &mut stretch,
                0.0..=100.0,
                "%",
                0,
            );
            blend.stretch = (stretch / 100.0).clamp(0.0, 1.0);
        }

        let mut hardness = blend.hardness * 100.0;
        slider_row(
            ui,
            tr("brush-hardness"),
            tr("brush-hardness"),
            &mut hardness,
            0.0..=100.0,
            "%",
            0,
        );
        blend.hardness = (hardness / 100.0).clamp(0.0, 1.0);

        let mut spacing = blend.spacing * 100.0;
        slider_row(
            ui,
            tr("brush-spacing"),
            tr("brush-spacing"),
            &mut spacing,
            5.0..=100.0,
            "%",
            0,
        );
        blend.spacing = (spacing / 100.0).clamp(0.05, 1.0);

        let mut stab = blend.stabilizer * 100.0;
        slider_row(
            ui,
            tr("stabilization"),
            tr("stabilization-name"),
            &mut stab,
            0.0..=100.0,
            "%",
            0,
        );
        blend.stabilizer = (stab / 100.0).clamp(0.0, 1.0);
    });

    if blend != before {
        canvas.tools_mut().blend = blend;
    }
}

/// The symmetry ruler of the document shown.
fn symmetry_settings(ui: &mut egui::Ui, canvas: &mut Canvas) {
    use ugu_session::Symmetry;
    let mut symmetry = canvas.symmetry();
    let before = symmetry;
    widgets::panel_heading(ui, tr("symmetry"));
    ui.label(
        egui::RichText::new(tr("symmetry-hint"))
            .size(theme::SMALL)
            .color(theme::muted()),
    );
    ui.add_space(theme::space::S);
    widgets::check_row(
        ui,
        tr("symmetry-on"),
        tr("symmetry-on-name"),
        &mut symmetry.on,
    )
    .on_hover_text(tr("view-symmetry-tip"));
    ui.add_enabled_ui(symmetry.on, |ui| {
        let mut lines = symmetry.lines as f32;
        let range = Symmetry::LINES;
        slider_row(
            ui,
            tr("symmetry-lines"),
            tr("symmetry-lines-name"),
            &mut lines,
            *range.start() as f32..=*range.end() as f32,
            "",
            0,
        );
        symmetry.lines = (lines.round() as u32).clamp(*range.start(), *range.end());
        widgets::check_row(
            ui,
            tr("symmetry-mirror"),
            tr("symmetry-mirror-name"),
            &mut symmetry.mirror,
        )
        .on_hover_text(tr("symmetry-mirror-tip"));
        let mut angle = symmetry.angle as f32;
        slider_row(
            ui,
            tr("symmetry-angle"),
            tr("symmetry-angle-name"),
            &mut angle,
            -180.0..=180.0,
            "°",
            0,
        );
        if angle != symmetry.angle as f32 {
            symmetry.angle = f64::from(angle);
        }
        let canvas_size = canvas.session().document().canvas;
        let [mut x, mut y] = symmetry.centre.map(|value| value as f32);
        for (label, value, edge) in [
            (tr("symmetry-x"), &mut x, canvas_size[0]),
            (tr("symmetry-y"), &mut y, canvas_size[1]),
        ] {
            widgets::form_row(ui, label, |ui| {
                widgets::number(ui, value, 0.0..=edge as f32, " px", 1, 96.0, label);
            });
        }
        if [x, y] != symmetry.centre.map(|value| value as f32) {
            symmetry.centre = [f64::from(x), f64::from(y)];
        }
        if ui
            .button(tr("symmetry-centre"))
            .on_hover_text(tr("symmetry-centre-tip"))
            .clicked()
        {
            symmetry.centre = canvas_size.map(|edge| f64::from(edge) / 2.0);
        }
    });
    if symmetry != before {
        canvas.set_symmetry(symmetry);
    }
}

/// Which shape the shape tool drags out, and its corners.
fn shape_settings(ui: &mut egui::Ui, canvas: &mut Canvas) {
    use ugu_session::{Shape, ShapePaint, ShapeSettings};
    let mut settings = canvas.tools().shape;
    widgets::panel_heading(ui, tr("shape-kind"));
    widgets::segmented(
        ui,
        &mut settings.shape,
        &[
            (Shape::Line, tr("shape-line")),
            (Shape::Rectangle, tr("shape-rectangle")),
            (Shape::Ellipse, tr("shape-ellipse")),
            (Shape::Polygon, tr("shape-polygon")),
            (Shape::Star, tr("shape-star")),
            (Shape::Parallelogram, tr("shape-parallelogram")),
            (Shape::Trapezoid, tr("shape-trapezoid")),
            (Shape::Semicircle, tr("shape-semicircle")),
            (Shape::Moon, tr("shape-moon")),
        ],
        3,
    );
    let whole = |ui: &mut egui::Ui,
                 count: &mut u32,
                 name: &str,
                 range: std::ops::RangeInclusive<u32>,
                 unit: &str| {
        let mut value = *count as f32;
        slider_row(
            ui,
            name,
            name,
            &mut value,
            *range.start() as f32..=*range.end() as f32,
            unit,
            0,
        );
        *count = (value.round() as u32).clamp(*range.start(), *range.end());
    };
    match settings.shape {
        Shape::Polygon => whole(
            ui,
            &mut settings.sides,
            tr("shape-sides"),
            ShapeSettings::CORNERS,
            "",
        ),
        Shape::Star => {
            whole(
                ui,
                &mut settings.points,
                tr("shape-points"),
                ShapeSettings::CORNERS,
                "",
            );
            whole(
                ui,
                &mut settings.inner,
                tr("shape-inner"),
                ShapeSettings::INNER,
                "%",
            );
        }
        _ => {}
    }
    if settings.shape.closed() {
        widgets::panel_heading(ui, tr("shape-paint"));
        widgets::segmented(
            ui,
            &mut settings.paint,
            &[
                (ShapePaint::Outline, tr("shape-paint-outline")),
                (ShapePaint::Fill, tr("shape-paint-fill")),
                (ShapePaint::Both, tr("shape-paint-both")),
            ],
            3,
        );
    }
    ui.label(
        egui::RichText::new(tr("shape-hint"))
            .size(theme::SMALL)
            .color(theme::muted()),
    );
    if settings != canvas.tools().shape {
        canvas.tools_mut().shape = settings;
    }
    ui.add_space(theme::space::S);
}

/// The selection tool's mode and shapes, as 2.2.13's area select panel;
/// painting also shows how fills look.
fn selection_settings(ui: &mut egui::Ui, canvas: &mut Canvas) {
    widgets::panel_heading(ui, tr("lasso-mode"));
    let mut paints = canvas.tools().lasso_paints;
    widgets::segmented(
        ui,
        &mut paints,
        &[(false, tr("lasso-select")), (true, tr("lasso-paint"))],
        2,
    );
    let mut fill = canvas.tools().fill;
    if paints {
        widgets::check_row(
            ui,
            tr("fill-enclose"),
            tr("fill-enclose"),
            &mut fill.enclose_and_fill,
        );
    }
    // Pixel mode never blends edges.
    if paints && !canvas.session().pixel_mode() {
        widgets::checkbox(ui, &mut fill.antialias, tr("fill-antialias"));
    }
    if paints != canvas.tools().lasso_paints || fill != canvas.tools().fill {
        let tools = canvas.tools_mut();
        tools.lasso_paints = paints;
        tools.fill = fill;
    }
    let mut current = canvas.tools().selection_shape;
    ui.add_space(theme::space::S);
    widgets::panel_heading(ui, tr("selection-shape"));
    widgets::segmented(
        ui,
        &mut current,
        &[
            (ShapeKind::Freehand, tr("shape-freehand")),
            (ShapeKind::Rectangle, tr("shape-rectangle")),
            (ShapeKind::Ellipse, tr("shape-ellipse")),
            (ShapeKind::Polyline, tr("shape-polyline")),
            (ShapeKind::Pen, tr("shape-pen")),
            (ShapeKind::Erase, tr("shape-erase")),
        ],
        3,
    );
    if current != canvas.tools().selection_shape {
        canvas.tools_mut().selection_shape = current;
        canvas.cancel_selection();
    }
    let tip = match current {
        ShapeKind::Freehand => tr("shape-freehand-tip"),
        ShapeKind::Rectangle => tr("shape-rectangle-tip"),
        ShapeKind::Ellipse => tr("shape-ellipse-tip"),
        ShapeKind::Polyline => tr("shape-polyline-tip"),
        ShapeKind::Pen => tr("shape-pen-tip"),
        ShapeKind::Erase => tr("shape-erase-tip"),
    };
    ui.label(
        egui::RichText::new(tip)
            .size(theme::SMALL)
            .color(theme::muted()),
    );
    if matches!(current, ShapeKind::Pen | ShapeKind::Erase) {
        ui.add_space(theme::space::XS);
        let mut width = canvas.tools().selection_pen_width;
        let range = BRUSH_SIZES[0]..=BRUSH_SIZES[BRUSH_SIZES.len() - 1];
        widgets::ValueBar {
            label: tr("selection-pen-size"),
            name: tr("selection-pen-size"),
            suffix: " px",
            decimals: 0,
            scale: widgets::Scale::Ratio,
        }
        .show(ui, &mut width, range);
        if (width - canvas.tools().selection_pen_width).abs() > f32::EPSILON {
            canvas.tools_mut().selection_pen_width = width;
        }
    }
    ui.add_space(theme::space::S);
    sampling_choice(ui, canvas);
}

/// What the wand and the bucket read and how they compare, as 2.2.13's auto
/// select and paint bucket panels; the bucket also sets how fills look.
/// The wand shows the comparison too, as it uses it.
fn fill_settings(ui: &mut egui::Ui, canvas: &mut Canvas, bucket: bool) {
    widgets::panel_heading(ui, tr("fill-reference"));
    for (reads, title, description) in [
        (Reads::Current, "reads-current", "reads-current-tip"),
        (Reads::Marked, "reads-marked", "reads-marked-tip"),
        (Reads::Visible, "reads-visible", "reads-visible-tip"),
    ] {
        if shape_option(
            ui,
            canvas.tools().fill.reads == reads,
            tr(title),
            tr(description),
        )
        .clicked()
        {
            canvas.set_reference(reads);
        }
    }
    let mut fill: FillSettings = canvas.tools().fill;
    ui.add_space(theme::space::S);
    widgets::panel_heading(ui, tr("fill-comparison"));
    widgets::segmented(
        ui,
        &mut fill.by_colour,
        &[(false, tr("compare-alpha")), (true, tr("compare-colour"))],
        2,
    );
    let mut tolerance = f32::from(fill.tolerance);
    ui.add_enabled_ui(fill.by_colour, |ui| {
        slider_row(
            ui,
            tr("fill-tolerance"),
            tr("fill-tolerance"),
            &mut tolerance,
            0.0..=255.0,
            "",
            0,
        );
    });
    fill.tolerance = tolerance.round().clamp(0.0, 255.0) as u8;
    let widest = f32::from(FillSettings::WIDEST_GAP);
    let mut gap = f32::from(fill.gap);
    slider_row(
        ui,
        tr("fill-gap"),
        tr("fill-gap"),
        &mut gap,
        0.0..=widest,
        " px",
        0,
    )
    .on_hover_text(tr("fill-gap-tip"));
    fill.gap = gap.round().clamp(0.0, widest) as u8;
    if bucket {
        let scaling_range = FillSettings::AREA_SCALING_RANGE;
        let mut scaling = f32::from(fill.area_scaling);
        slider_row(
            ui,
            tr("fill-area-scaling"),
            tr("fill-area-scaling"),
            &mut scaling,
            f32::from(*scaling_range.start())..=f32::from(*scaling_range.end()),
            " px",
            0,
        );
        fill.area_scaling = scaling.round().clamp(
            f32::from(*scaling_range.start()),
            f32::from(*scaling_range.end()),
        ) as i8;
    }
    if bucket && !canvas.session().pixel_mode() {
        ui.add_space(theme::space::XS);
        widgets::checkbox(ui, &mut fill.antialias, tr("fill-antialias"));
    }
    if fill != canvas.tools().fill {
        canvas.tools_mut().fill = fill;
    }
}

fn gradient_settings(ui: &mut egui::Ui, canvas: &mut Canvas) {
    use crate::canvas::GradientTarget::{Below, Current, Editable};
    if !canvas.session().editing_mask() {
        let label = tr("gradient-destination");
        widgets::panel_heading(ui, label);
        let title = |target| {
            tr(match target {
                Below => "gradient-below",
                Current => "gradient-current",
                Editable => "gradient-editable",
            })
        };
        egui::ComboBox::from_id_salt("gradient-destination")
            .width(ui.available_width())
            .selected_text(title(canvas.gradient_target))
            .show_ui(ui, |ui| {
                for target in [Below, Current, Editable] {
                    widgets::choice(ui, &mut canvas.gradient_target, target, title(target));
                }
            })
            .response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, label));
    }
    let editing = canvas.load_gradient_layer();
    if !canvas.session().editing_mask() {
        let hint = match canvas.gradient_target {
            Below => "gradient-below-tip",
            Current => "gradient-current-tip",
            Editable if editing => "gradient-replace-tip",
            Editable => "gradient-editable-tip",
        };
        ui.label(
            egui::RichText::new(tr(hint))
                .size(theme::SMALL)
                .color(theme::muted()),
        );
    }
    let mut settings = canvas.tools().gradient.clone();
    let mut saved = canvas.tools().gradients.clone();
    filter::tool_settings(ui, &mut settings, &mut saved, editing);
    if settings != canvas.tools().gradient {
        canvas.tools_mut().gradient = settings;
    }
    if editing
        && widgets::button(
            ui,
            tr("gradient-apply"),
            widgets::Emphasis::Primary,
            canvas.session().pending().is_none()
                && canvas.session().placed_text().is_none()
                && canvas.session().can_change_alpha().is_ok(),
        )
        .clicked()
    {
        canvas.apply_gradient_settings();
    }
    if saved != canvas.tools().gradients {
        canvas.tools_mut().gradients = saved;
    }
}

/// How a transform resamples; always whole pixels in pixel mode.
fn sampling_choice(ui: &mut egui::Ui, canvas: &mut Canvas) {
    if canvas.session().pixel_mode() {
        return;
    }
    widgets::panel_heading(ui, tr("transform-method"));
    let current = canvas.tools().transform_sampling;
    for (sampling, title, description) in [
        (Sampling::Smooth, "sampling-smooth", "sampling-smooth-tip"),
        (Sampling::Nearest, "sampling-pixels", "sampling-pixels-tip"),
    ] {
        if shape_option(ui, current == sampling, tr(title), tr(description)).clicked() {
            canvas.set_transform_sampling(sampling);
        }
    }
}

/// A choice showing its name over what it does, both wrapped to the panel's
/// width, which the card grows to hold.
fn shape_option(
    ui: &mut egui::Ui,
    selected: bool,
    title: &str,
    description: &str,
) -> egui::Response {
    const SIDE: f32 = 10.0;
    let width = ui.available_width();
    let wrap = (width - 2.0 * SIDE).max(1.0);
    let layout = |text: &str, size: f32, color| {
        ui.painter().layout(
            text.to_owned(),
            egui::FontId::proportional(size),
            color,
            wrap,
        )
    };
    let title_text = layout(title, theme::BODY, theme::text());
    let description_text = layout(description, theme::SMALL, theme::muted());
    let below_title = 6.0 + title_text.size().y + 4.0;
    let height = (below_title + description_text.size().y + 5.0).max(44.0);
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, selected, title)
    });
    let painter = ui.painter();
    let (fill, edge) = match (selected, response.hovered()) {
        (true, _) => (theme::control(), theme::accent_ink()),
        (false, true) => (theme::hover(), theme::border()),
        (false, false) => (egui::Color32::TRANSPARENT, theme::border()),
    };
    painter.rect(
        rect,
        egui::CornerRadius::same(theme::radius::CONTROL),
        fill,
        egui::Stroke::new(1.0, edge),
        egui::StrokeKind::Inside,
    );
    let at = |y: f32| rect.left_top() + egui::vec2(SIDE, y);
    painter.galley(at(6.0), title_text, theme::text());
    painter.galley(at(below_title), description_text, theme::muted());
    if response.has_focus() {
        widgets::focus_ring(painter, rect, theme::radius::CONTROL);
    }
    response
}

/// Marching ants around the selection and the shape being dragged, as
/// 2.2.13 draws them: a light line under a dark dashed one that moves every
/// 120 ms. The shape is drawn by egui; the selection, which can be many small
/// pieces, by the GPU (`ugu_render::ants`), so it is returned with the
/// pending transform that moves it and the points its dashes have moved.
/// Neither takes a document render or canvas upload, and both stop while the
/// window is minimized. A pending transform also shows its box.
pub fn selection_overlay(
    ui: &mut egui::Ui,
    canvas: &Canvas,
) -> Option<(Arc<Selection>, Affine, f32)> {
    let session = canvas.session();
    let lasso = session.lasso();
    // A shape that will replace the selection hides it while dragged.
    let replacing = lasso.is_some_and(|lasso| lasso.combine == Combine::Replace);
    let selection = session.selection().filter(|_| !replacing);
    if selection.is_none() && lasso.is_none() && session.pending().is_none() {
        return None;
    }
    let phase = ants_phase(ui);
    if let Some(lasso) = lasso {
        ants(ui, canvas, &lasso_path(lasso), phase);
        if lasso.kind == ShapeKind::Polyline {
            let painter = ui.painter();
            for (idx, &pt) in lasso.points.iter().enumerate() {
                let pos = to_screen(ui, canvas, pt);
                let fill = if idx == 0 && lasso.points.len() >= 3 {
                    theme::accent()
                } else {
                    egui::Color32::WHITE
                };
                painter.circle(
                    pos,
                    if idx == 0 { 4.5 } else { 3.0 },
                    fill,
                    egui::Stroke::new(1.2, egui::Color32::from_gray(20)),
                );
            }
        }
    }
    if let Some(corners) = canvas.transform_box() {
        transform_box(ui, canvas, &corners, |at| canvas.grip_at(at));
    }
    let moved = session
        .pending()
        .map_or(Affine::IDENTITY, |pending| pending.transform);
    selection.map(|selection| (selection.clone(), moved, phase))
}

/// A crosshair over the canvas while a press would pick a colour.
pub fn pick_cursor(ui: &mut egui::Ui, canvas: &Canvas) {
    let (alt, pointer, view_held) = ui.input(|input| {
        let hand = canvas.view_key().is_some_and(|key| input.key_down(key));
        (
            input.modifiers.alt && !canvas.sizes_brush(input.modifiers),
            input.pointer.hover_pos(),
            input.key_down(egui::Key::Space) || hand,
        )
    });
    let over = pointer.is_some_and(|pointer| {
        ui.max_rect().contains(pointer)
            && ui
                .ctx()
                .layer_id_at(pointer)
                .is_none_or(|layer| layer.order == egui::Order::Background)
    });
    if over && !view_held && canvas.picks_with(alt) {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
}

/// 2.2.13's brush ring in place of the pointer while a press would draw:
/// a dark line under a light one, dashed for erasing. With Shift, the
/// straight line the press would start with leads to it; while a drag
/// sizes the brush, the size is written beside it.
pub fn brush_cursor(ui: &mut egui::Ui, canvas: &Canvas) {
    let (pointer, space) = ui.input(|input| {
        let hand = canvas.view_key().is_some_and(|key| input.key_down(key));
        (
            input.pointer.hover_pos(),
            input.key_down(egui::Key::Space) || hand,
        )
    });
    let dragged = canvas.brush_size_dragged();
    // A size drag keeps its ring wherever the pointer goes.
    let over = pointer.filter(|pointer| {
        dragged.is_some()
            || ui.max_rect().contains(*pointer)
                && ui
                    .ctx()
                    .layer_id_at(*pointer)
                    .is_none_or(|layer| layer.order == egui::Order::Background)
    });
    let (Some(pointer), false) = (over, space) else {
        return;
    };
    let ppp = ui.ctx().pixels_per_point();
    let client = [f64::from(pointer.x * ppp), f64::from(pointer.y * ppp)];
    let to_points = |[x, y]: [f64; 2]| egui::pos2(x as f32 / ppp, y as f32 / ppp);
    let dark = egui::Color32::from_rgba_unmultiplied(20, 20, 20, 220);
    let light = egui::Color32::from_rgba_unmultiplied(250, 250, 250, 235);
    if let Some(line) = canvas.join_guide(client) {
        let line = line.map(to_points);
        let painter = ui.painter();
        painter.line_segment(line, egui::Stroke::new(3.0, dark));
        painter.line_segment(line, egui::Stroke::new(1.0, light));
    }
    let Some(cursor) = canvas.brush_cursor(client) else {
        return;
    };
    let (points, eraser) = match cursor {
        BrushCursor::Circle {
            centre,
            radius,
            eraser,
        } => {
            let centre = to_points(centre);
            let radius = radius as f32 / ppp;
            let steps = (radius * 1.5).clamp(16.0, 256.0) as usize;
            let points = (0..steps)
                .map(|step| {
                    let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
                    centre + radius * egui::vec2(angle.cos(), angle.sin())
                })
                .collect::<Vec<_>>();
            (points, eraser)
        }
        BrushCursor::Pixels { outline, eraser } => {
            (outline.into_iter().map(to_points).collect(), eraser)
        }
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    let painter = ui.painter();
    if let Some(width) = dragged {
        let ring = egui::Rect::from_points(&points);
        let galley = painter.layout_no_wrap(
            format!("{width} px"),
            egui::FontId::proportional(theme::SMALL),
            theme::text(),
        );
        let size = galley.size() + egui::vec2(16.0, 8.0);
        let rect = egui::Rect::from_min_size(
            egui::pos2(ring.right() + 10.0, ring.center().y - size.y / 2.0),
            size,
        );
        painter.rect(
            rect,
            egui::CornerRadius::same(theme::radius::CONTROL),
            theme::control(),
            egui::Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        painter.galley(rect.min + egui::vec2(8.0, 4.0), galley, theme::text());
    }
    painter.add(egui::Shape::closed_line(
        points.clone(),
        egui::Stroke::new(3.0, dark),
    ));
    if eraser {
        let mut closed = points;
        closed.push(closed[0]);
        painter.extend(egui::Shape::dashed_line(
            &closed,
            egui::Stroke::new(1.0, light),
            4.0,
            3.0,
        ));
    } else {
        painter.add(egui::Shape::closed_line(
            points,
            egui::Stroke::new(1.0, light),
        ));
    }
}

/// A dashed frame around placed text and what to do with it, as 2.2.13
/// draws them.
pub fn text_overlay(ui: &mut egui::Ui, canvas: &Canvas) {
    let Some([left, top, right, bottom]) = canvas.text_box() else {
        return;
    };
    // 6 points outside the text, on the turned document.
    let pad = 6.0 * f64::from(ui.ctx().pixels_per_point()) / canvas.scale();
    let [a, b, c, d] = corners_on_screen(
        ui,
        canvas,
        [left - pad, top - pad, right + pad, bottom + pad],
    );
    let painter = ui.painter();
    let corners = [a, b, c, d, a];
    let rect = egui::Rect::from_points(&corners);
    for side in corners.windows(2) {
        painter.extend(egui::Shape::dashed_line(
            side,
            egui::Stroke::new(1.0, theme::accent_ink()),
            4.0,
            3.0,
        ));
    }
    let hint = if canvas.session().text_content.trim().is_empty() {
        tr("text-type-hint")
    } else {
        tr("text-drag-hint")
    };
    painter.text(
        rect.left_bottom() + egui::vec2(0.0, 4.0),
        egui::Align2::LEFT_TOP,
        hint,
        egui::FontId::proportional(theme::SMALL),
        theme::muted(),
    );
}

/// As 2.2.13's status bar: turn left, the angle, turn right, reset and
/// mirror.
fn view_turn(ui: &mut egui::Ui, canvas: &mut Canvas, keys: &Keymap) {
    let named = |action: Action| {
        let name = tr(action.label());
        (
            actions::button_glyph(action),
            name,
            widgets::with_key(name, &keys.text(action)),
        )
    };
    let (glyph, name, tip) = named(Action::TurnLeft);
    if widgets::icon_button_tip(ui, glyph, 16.0, name, &tip, true).clicked() {
        canvas.turn_by(-crate::canvas::TURN_STEP);
    }
    let mut degrees = canvas.angle() as f32;
    let field = widgets::number(
        ui,
        &mut degrees,
        -180.0..=180.0,
        "°",
        1,
        64.0,
        tr("canvas-rotation"),
    )
    .on_hover_text(tr("canvas-rotation"));
    if field.changed() {
        canvas.turn_to(f64::from(degrees));
    }
    let (glyph, name, tip) = named(Action::TurnRight);
    if widgets::icon_button_tip(ui, glyph, 16.0, name, &tip, true).clicked() {
        canvas.turn_by(crate::canvas::TURN_STEP);
    }
    let (glyph, name, tip) = named(Action::ResetTurn);
    if widgets::icon_button_tip(ui, glyph, 16.0, name, &tip, true).clicked() {
        canvas.turn_to(0.0);
    }
    let (glyph, name, tip) = named(Action::Mirror);
    if widgets::icon_toggle(ui, glyph, 16.0, name, &tip, canvas.is_mirrored()).clicked() {
        canvas.set_mirrored(!canvas.is_mirrored());
    }
}

/// The pointer's place, zoom, turn and fit at the right of the status bar,
/// left to right.
fn view_controls(ui: &mut egui::Ui, canvas: &mut Canvas, pointer: Option<[f64; 2]>, keys: &Keymap) {
    let text = pointer.map_or_else(String::new, |[x, y]| {
        tr_with(
            "status-pointer",
            &args([("x", format!("{x:.0}")), ("y", format!("{y:.0}"))]),
        )
    });
    ui.add_sized(
        [150.0, 20.0],
        egui::Label::new(egui::RichText::new(text).color(theme::muted())),
    );
    zoom_controls(ui, canvas, 96.0);
    view_turn(ui, canvas, keys);
    let fit = widgets::text_icon_button(
        ui,
        actions::button_glyph(Action::Fit),
        tr("fit"),
        tr("fit-tip"),
    );
    if fit.clicked() {
        canvas.fit();
    }
}

/// The zoom as a slider and a percentage field.
fn zoom_controls(ui: &mut egui::Ui, canvas: &mut Canvas, slider_width: f32) {
    let scale = canvas.scale();
    let (low, high) = (
        *ZOOM_RANGE.start() as f32 * 100.0,
        *ZOOM_RANGE.end() as f32 * 100.0,
    );
    // Logarithmic, so every step reads as the same change in size.
    let mut position = (scale.ln() as f32 - low.ln() + 100f32.ln()) / ((high / low).ln());
    let slider = widgets::slider(
        ui,
        &mut position,
        0.0..=1.0,
        tr("canvas-zoom"),
        slider_width,
    );
    if slider.changed() {
        let percent = low * (high / low).powf(position);
        canvas.zoom_to(f64::from(percent) / 100.0);
    }
    let mut percent = (canvas.scale() * 100.0) as f32;
    let field = widgets::number(
        ui,
        &mut percent,
        low..=high,
        "%",
        0,
        72.0,
        tr("canvas-zoom-percent"),
    )
    .on_hover_text(tr("canvas-zoom-percent"));
    if field.changed() {
        canvas.zoom_to(f64::from(percent) / 100.0);
    }
}

/// Document pixels to points.
fn to_screen(ui: &egui::Ui, canvas: &Canvas, point: [f64; 2]) -> egui::Pos2 {
    let ppp = ui.ctx().pixels_per_point();
    let [x, y] = canvas.placement().to_target(point);
    egui::pos2(x as f32 / ppp, y as f32 / ppp)
}

/// The corners of document rectangle `[left, top, right, bottom]` on
/// screen, clockwise from the top left as the document is turned.
fn corners_on_screen(ui: &egui::Ui, canvas: &Canvas, rect: [f64; 4]) -> [egui::Pos2; 4] {
    let [left, top, right, bottom] = rect;
    [[left, top], [right, top], [right, bottom], [left, bottom]]
        .map(|corner| to_screen(ui, canvas, corner))
}

/// The line a gradient is being dragged along, from its start to its end,
/// dark under light to show on any drawing.
pub fn gradient_overlay(ui: &mut egui::Ui, canvas: &Canvas) {
    let Some(ends) = canvas.gradient_ends() else {
        return;
    };
    let [from, to] = ends.map(|end| to_screen(ui, canvas, end));
    let painter = ui.painter();
    let dark = egui::Color32::from_rgba_unmultiplied(20, 20, 20, 220);
    let light = egui::Color32::from_rgba_unmultiplied(250, 250, 250, 235);
    painter.line_segment([from, to], egui::Stroke::new(3.0, dark));
    painter.line_segment([from, to], egui::Stroke::new(1.0, light));
    for (end, radius) in [(from, 4.0), (to, 3.0)] {
        painter.circle(end, radius, light, egui::Stroke::new(1.5, dark));
    }
}

/// The symmetry ruler's lines and centre, when it is on.
pub fn symmetry_overlay(ui: &mut egui::Ui, canvas: &Canvas) {
    let lines = canvas.symmetry_lines();
    let Some(&[centre, _]) = lines.first() else {
        return;
    };
    let painter = ui.painter();
    // The accent, edged with its text colour to show on light and dark
    // drawings alike.
    let edge = theme::accent_text().gamma_multiply(0.6);
    for (stroke, dot) in [
        (egui::Stroke::new(3.0, edge), 4.0),
        (egui::Stroke::new(1.0, theme::accent()), 3.0),
    ] {
        for [from, to] in &lines {
            painter.line_segment(
                [to_screen(ui, canvas, *from), to_screen(ui, canvas, *to)],
                stroke,
            );
        }
        painter.circle_filled(to_screen(ui, canvas, centre), dot, stroke.color);
    }
    if canvas.tool() == Tool::Symmetry {
        let at = to_screen(ui, canvas, centre);
        painter.circle_stroke(at, 8.0, egui::Stroke::new(3.0, egui::Color32::WHITE));
        painter.circle_stroke(at, 8.0, egui::Stroke::new(1.0, theme::accent_text()));
    }
}

/// The pointer over the canvas for what a drag with the ruler tool does.
pub fn ruler_cursor(ui: &mut egui::Ui, canvas: &Canvas) {
    let ppp = ui.ctx().pixels_per_point();
    let Some(pointer) = ui
        .input(|input| input.pointer.hover_pos())
        .filter(|pointer| {
            ui.max_rect().contains(*pointer)
                && ui
                    .ctx()
                    .layer_id_at(*pointer)
                    .is_none_or(|layer| layer.order == egui::Order::Background)
        })
    else {
        return;
    };
    let icon = match canvas.ruler_grip_at([f64::from(pointer.x * ppp), f64::from(pointer.y * ppp)])
    {
        Some(RulerGrip::Centre) => egui::CursorIcon::Move,
        Some(RulerGrip::Line) => egui::CursorIcon::Crosshair,
        None => return,
    };
    ui.ctx().set_cursor_icon(icon);
}

/// The move tool's box around the selected layer(s) as the frame shows them,
/// plus a hover outline for the auto-selectable layer under the pointer.
pub fn pose_overlay(ui: &mut egui::Ui, canvas: &Canvas) {
    let painter = ui.painter();
    let ppp = ui.ctx().pixels_per_point();
    if let Some(pointer) = ui
        .input(|input| input.pointer.hover_pos())
        .filter(|pointer| {
            ui.max_rect().contains(*pointer)
                && ui
                    .ctx()
                    .layer_id_at(*pointer)
                    .is_none_or(|layer| layer.order == egui::Order::Background)
        })
        && let Some(hover) =
            canvas.pose_hover_box([f64::from(pointer.x * ppp), f64::from(pointer.y * ppp)])
    {
        let points: Vec<_> = hover
            .into_iter()
            .map(|corner| to_screen(ui, canvas, corner))
            .collect();
        painter.add(egui::Shape::closed_line(
            points,
            egui::Stroke::new(1.0, theme::accent_ink().gamma_multiply(0.6)),
        ));
    }
    for each in canvas.pose_selected_boxes() {
        let points: Vec<_> = each
            .into_iter()
            .map(|corner| to_screen(ui, canvas, corner))
            .collect();
        painter.add(egui::Shape::closed_line(
            points,
            egui::Stroke::new(1.0, theme::accent_ink().gamma_multiply(0.45)),
        ));
    }
    if let Some(corners) = canvas.pose_box() {
        transform_box(ui, canvas, &corners, |at| canvas.pose_grip_at(at));
    }
    if let Some(pivot) = canvas.pivot_shown() {
        let at = to_screen(ui, canvas, pivot);
        let painter = ui.painter();
        for (stroke, reach) in [
            (egui::Stroke::new(3.0, egui::Color32::WHITE), 7.0),
            (egui::Stroke::new(1.0, theme::accent_text()), 6.0),
        ] {
            painter.circle_stroke(at, 4.0, stroke);
            painter.line_segment(
                [at - egui::vec2(reach, 0.0), at + egui::vec2(reach, 0.0)],
                stroke,
            );
            painter.line_segment(
                [at - egui::vec2(0.0, reach), at + egui::vec2(0.0, reach)],
                stroke,
            );
        }
    }
}

/// The box's sides and handles, and the pointer shape for what a drag from
/// under the pointer would do, as `grip_at` says for a client point.
fn transform_box(
    ui: &mut egui::Ui,
    canvas: &Canvas,
    corners: &[[f64; 2]; 8],
    grip_at: impl Fn([f64; 2]) -> Option<Grip>,
) {
    let points = corners.map(|corner| to_screen(ui, canvas, corner));
    let painter = ui.painter();
    painter.add(egui::Shape::closed_line(
        points[..4].to_vec(),
        egui::Stroke::new(1.0, theme::accent_ink()),
    ));
    for point in points {
        painter.rect(
            egui::Rect::from_center_size(point, egui::vec2(8.0, 8.0)),
            egui::CornerRadius::same(1),
            egui::Color32::WHITE,
            egui::Stroke::new(1.0, theme::accent_text()),
            egui::StrokeKind::Middle,
        );
    }
    let ppp = ui.ctx().pixels_per_point();
    let Some(pointer) = ui
        .input(|input| input.pointer.hover_pos())
        .filter(|pointer| {
            ui.max_rect().contains(*pointer)
                && ui
                    .ctx()
                    .layer_id_at(*pointer)
                    .is_none_or(|layer| layer.order == egui::Order::Background)
        })
    else {
        return;
    };
    let icon = match grip_at([f64::from(pointer.x * ppp), f64::from(pointer.y * ppp)]) {
        Some(Grip::Move) => egui::CursorIcon::Move,
        Some(Grip::Rotate) => egui::CursorIcon::Alias,
        Some(Grip::Scale(handle)) => {
            // The handle's direction from the middle, as the box is now.
            let middle = points[..4]
                .iter()
                .fold(egui::Vec2::ZERO, |sum, point| sum + point.to_vec2())
                / 4.0;
            let at = HANDLES.iter().position(|each| *each == handle).unwrap_or(0);
            let direction = points[at].to_vec2() - middle;
            let eighths = direction.y.atan2(direction.x) / std::f32::consts::FRAC_PI_4;
            match eighths.round().rem_euclid(4.0) as u8 {
                0 => egui::CursorIcon::ResizeHorizontal,
                1 => egui::CursorIcon::ResizeNwSe,
                2 => egui::CursorIcon::ResizeVertical,
                _ => egui::CursorIcon::ResizeNeSw,
            }
        }
        None => return,
    };
    ui.ctx().set_cursor_icon(icon);
}

/// The bar of selection actions under the selection, ordered like Clip Studio
/// Paint's selection launcher: deselect and invert, delete and duplicate,
/// transform and flip (with apply and cancel while transforming), then fill
/// and restyle. Hidden while a shape or the box is dragged.
pub fn selection_actions(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    const MARGIN: f32 = theme::space::M;
    const GAP: f32 = theme::space::S;
    let session = canvas.session();
    if (session.selection().is_none() && session.pending().is_none())
        || session.lasso().is_some()
        || canvas.is_dragging()
    {
        return;
    }
    let pending = session.pending().map(|pending| pending.keep_source);
    let can_restyle = restyle::available(canvas);
    let Some([left, top, right, bottom]) = canvas.selection_bounds() else {
        return;
    };
    let area = ui.max_rect();
    // Below the selection as it shows on screen, or above it.
    let bounds =
        egui::Rect::from_points(&corners_on_screen(ui, canvas, [left, top, right, bottom]));
    let (low, high) = (bounds.left_bottom(), bounds.right_top());
    let id = egui::Id::new("selection actions");
    let size = ui
        .ctx()
        .memory(|memory| memory.area_rect(id))
        .map_or(egui::vec2(280.0, 40.0), |rect| rect.size());
    let x = ((low.x + high.x) / 2.0 - size.x / 2.0).clamp(
        area.left() + MARGIN,
        (area.right() - size.x - MARGIN).max(area.left() + MARGIN),
    );
    let mut y = low.y + GAP;
    if y + size.y > area.bottom() - MARGIN {
        y = high.y - size.y - GAP;
    }
    let y = y.clamp(
        area.top() + MARGIN,
        (area.bottom() - size.y - MARGIN).max(area.top() + MARGIN),
    );
    // With the floating panels, so one used last is over it rather than
    // under a bar that takes its clicks.
    egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(egui::pos2(x, y))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(theme::panel())
                .stroke(egui::Stroke::new(1.0, theme::border()))
                .corner_radius(egui::CornerRadius::same(theme::radius::SURFACE))
                .inner_margin(egui::Margin::same(theme::space::XS as i8))
                .show(ui, |ui| {
                    ui.set_max_width((area.width() - 2. * MARGIN - 12.).max(28.));
                    ui.horizontal_wrapped(|ui| {
                        action_buttons(ui, canvas, panels, pending, can_restyle)
                    });
                });
        });
}

struct Launcher {
    width: u16,
    tone: usize,
}

impl Default for Launcher {
    fn default() -> Self {
        Self { width: 1, tone: 2 }
    }
}

fn selection_launcher(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    panels: &mut Panels,
    can_restyle: bool,
) {
    use ugu_core::pattern::PATTERNS;
    let session = canvas.session();
    let can_alpha = session.can_change_alpha().is_ok();
    let can_clear = session.can_clear().is_ok();
    let on_mask = session.editing_mask();
    let can_paint = session.can_paint_here();
    let is_paint = matches!(
        session
            .document()
            .layer(session.current_layer())
            .map(|layer| &layer.kind),
        Some(ugu_core::document::LayerKind::Paint(_))
    );
    let keys = &panels.keys;
    let prefs = &mut panels.launcher;
    let button = |ui: &mut egui::Ui, glyph, label, action: Option<Action>, enabled: bool| {
        let key = action.map(|a| keys.text(a)).unwrap_or_default();
        let name = tr(label);
        let tip = match glyph {
            Glyph::Expand | Glyph::Shrink => format!("{name} ({} px)", prefs.width),
            Glyph::Tone => format!(
                "{name} ({})",
                color::pattern_name(Some(PATTERNS[prefs.tone].pattern))
            ),
            _ => widgets::with_key(name, &key),
        };
        widgets::icon_button_tip(ui, glyph, 20., name, &tip, enabled)
    };
    let keyed = |ui: &mut egui::Ui, action, label, enabled| {
        button(
            ui,
            actions::button_glyph(action),
            label,
            Some(action),
            enabled,
        )
        .clicked()
    };
    let plain = |ui: &mut egui::Ui, glyph, label, enabled| {
        button(ui, glyph, label, None, enabled).clicked()
    };
    if keyed(ui, Action::Deselect, "edit-deselect", true) {
        canvas.edit_settled(Session::deselect);
    }
    if plain(ui, Glyph::Crop, "selection-crop", true) {
        canvas.selection_edit(|s| Ok(s.crop_selection()?));
    }
    if keyed(ui, Action::InvertSelection, "edit-invert-selection", true) {
        canvas.edit_settled(Session::invert_selection);
    }
    for (expand, glyph, label) in [
        (true, Glyph::Expand, "selection-expand"),
        (false, Glyph::Shrink, "selection-shrink"),
    ] {
        if plain(ui, glyph, label, true) {
            canvas.edit_settled(|s| s.resize_selection(expand, prefs.width));
        }
    }
    ui.separator();
    if keyed(ui, Action::DeleteSelected, "delete-selected", can_clear) {
        canvas.delete_selected();
    }
    if keyed(
        ui,
        Action::ClearOutside,
        "selection-clear-outside",
        can_clear,
    ) {
        canvas.selection_edit(Session::clear_outside);
    }
    ui.separator();
    for (cut, glyph, label, enabled) in [
        (true, Glyph::CutPaste, "selection-cut-paste", can_alpha),
        (
            false,
            Glyph::CopyPaste,
            "selection-copy-paste",
            is_paint && !on_mask,
        ),
    ] {
        if plain(ui, glyph, label, enabled) {
            canvas.selection_edit(|s| s.extract_selection(cut));
        }
    }
    if keyed(ui, Action::Transform, "transform-selection", can_alpha) {
        canvas.begin_transform();
    }
    if keyed(ui, Action::FillSelection, "edit-fill-selection", can_paint) {
        canvas.fill_selection();
    }
    if plain(ui, Glyph::Tone, "selection-tone", true) {
        canvas.selection_edit(|s| s.add_tone(PATTERNS[prefs.tone].pattern));
    }
    ui.separator();
    let settings = button(
        ui,
        Glyph::LauncherSettings,
        "selection-settings",
        None,
        true,
    );
    let mut restyle = false;
    egui::Popup::menu(&settings).show(|ui| {
        ui.vertical(|ui| {
            ui.label(tr("selection-width"));
            ui.add(
                egui::DragValue::new(&mut prefs.width)
                    .range(1..=100)
                    .suffix(" px"),
            );
            ui.label(tr("selection-tone"));
            for (index, preset) in PATTERNS[..5].iter().enumerate() {
                ui.selectable_value(
                    &mut prefs.tone,
                    index,
                    color::pattern_name(Some(preset.pattern)),
                );
            }
            ui.separator();
            for (action, name, horizontal) in [
                (Action::FlipHorizontal, "flip-horizontal", true),
                (Action::FlipVertical, "flip-vertical", false),
            ] {
                if ui
                    .add_enabled(
                        can_alpha,
                        egui::Button::new(widgets::with_key(tr(name), &keys.text(action))),
                    )
                    .clicked()
                {
                    canvas.flip(horizontal);
                    ui.close();
                }
            }
            if can_restyle
                && ui
                    .button(widgets::with_key(
                        tr("restyle-selected"),
                        &keys.text(Action::Restyle),
                    ))
                    .clicked()
            {
                restyle = true;
                ui.close();
            }
        });
    });
    if restyle {
        restyle::open(canvas, panels);
    }
}

/// `pending`: whether a transform is pending, and whether it duplicates.
/// `can_restyle`: snapshotted before any click mutates `canvas` mid-row.
fn action_buttons(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    panels: &mut Panels,
    pending: Option<bool>,
    can_restyle: bool,
) {
    ui.spacing_mut().item_spacing.x = 2.0;
    let Some(duplicate) = pending else {
        return selection_launcher(ui, canvas, panels, can_restyle);
    };
    let selected = canvas.session().selection().is_some();
    let keys = &panels.keys;
    // `key` is the action whose key the tip names.
    let keyed = |ui: &mut egui::Ui, action, name, tip, key| {
        let tip = widgets::with_key(tr(tip), &keys.text(key));
        let glyph = actions::button_glyph(action);
        widgets::icon_button_tip(ui, glyph, 20.0, tr(name), &tip, true).clicked()
    };
    let button = |ui: &mut egui::Ui, action, name, tip| keyed(ui, action, name, tip, action);
    if selected {
        if button(ui, Action::Deselect, "edit-deselect", "edit-deselect") {
            canvas.edit_settled(Session::deselect);
        }
        if button(
            ui,
            Action::InvertSelection,
            "edit-invert-selection",
            "edit-invert-selection",
        ) {
            canvas.edit_settled(Session::invert_selection);
        }
        ui.separator();
        if button(
            ui,
            Action::DeleteSelected,
            "delete-selected",
            "delete-selected",
        ) {
            canvas.delete_selected();
        }
    }
    let toggled = widgets::icon_toggle(
        ui,
        Glyph::Duplicate,
        20.0,
        tr("transform-duplicate"),
        tr("transform-duplicate-tip"),
        duplicate,
    );
    if toggled.clicked() {
        canvas.set_duplicate(!duplicate);
    }
    ui.separator();
    if button(
        ui,
        Action::FlipHorizontal,
        "flip-horizontal",
        "flip-horizontal",
    ) {
        canvas.flip(true);
    }
    if button(ui, Action::FlipVertical, "flip-vertical", "flip-vertical") {
        canvas.flip(false);
    }
    ui.separator();
    if button(
        ui,
        Action::ApplyTransform,
        "transform-apply",
        "transform-apply-tip",
    ) {
        canvas.apply_transform();
    }
    if keyed(
        ui,
        Action::CancelTransform,
        "transform-cancel",
        "transform-cancel-tip",
        // Escape cancels it when it has no key of its own.
        if keys.key(Action::CancelTransform).is_some() {
            Action::CancelTransform
        } else {
            Action::Escape
        },
    ) {
        canvas.cancel_transform();
    }
    if selected {
        ui.separator();
        if button(
            ui,
            Action::FillSelection,
            "edit-fill-selection",
            "edit-fill-selection-tip",
        ) {
            canvas.fill_selection();
        }
    }
}

/// Points the dashes have moved: a step every 120 ms over a cycle of 8.
fn ants_phase(ui: &egui::Ui) -> f32 {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(120));
    let step = (ui.ctx().input(|input| input.time) / 0.12).floor();
    8.0 - (step % 8.0) as f32
}

/// The outline of a shape being dragged, in document pixels.
fn lasso_path(lasso: &Lasso) -> Vec<[f64; 2]> {
    let first = lasso.points[0];
    let last = *lasso.points.last().unwrap_or(&first);
    match lasso.kind {
        ShapeKind::Freehand | ShapeKind::Pen | ShapeKind::Erase => lasso.points.clone(),
        ShapeKind::Polyline => {
            let mut pts = lasso.points.clone();
            if let Some(preview) = lasso.preview {
                pts.push(preview);
            }
            pts
        }
        ShapeKind::Rectangle => vec![first, [last[0], first[1]], last, [first[0], last[1]], first],
        ShapeKind::Ellipse => {
            let centre = [(first[0] + last[0]) / 2.0, (first[1] + last[1]) / 2.0];
            let radii = [
                (last[0] - first[0]).abs() / 2.0,
                (last[1] - first[1]).abs() / 2.0,
            ];
            (0..=64)
                .map(|step| {
                    let angle = std::f64::consts::TAU * f64::from(step) / 64.0;
                    [
                        centre[0] + radii[0] * angle.cos(),
                        centre[1] + radii[1] * angle.sin(),
                    ]
                })
                .collect()
        }
    }
}

fn ants(ui: &mut egui::Ui, canvas: &Canvas, path: &[[f64; 2]], offset: f32) {
    let light = egui::Stroke::new(
        1.8,
        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 235),
    );
    let dark = egui::Stroke::new(1.0, egui::Color32::from_rgba_unmultiplied(20, 20, 20, 245));
    let painter = ui.painter();
    let points: Vec<egui::Pos2> = path
        .iter()
        .map(|point| to_screen(ui, canvas, *point))
        .collect();
    painter.add(egui::Shape::line(points.clone(), light));
    painter.extend(egui::Shape::dashed_line_with_offset(
        &points,
        dark,
        &[4.0],
        &[4.0],
        offset,
    ));
}

fn image_controls(ui: &mut egui::Ui, edited: &mut Wobble, previous: Option<ImageMotion>) -> bool {
    use ugu_core::ops::ImageStyle;
    let before = edited.image;
    let mut target = before.map(|image| image.include_strokes);
    widgets::panel_heading(ui, tr("wobble-target"));
    if widgets::segmented_with_tips(
        ui,
        &mut target,
        &[
            (None, tr("target-strokes")),
            (Some(false), tr("target-images")),
            (Some(true), tr("target-both")),
        ],
        3,
        |target| {
            Some(match target {
                None => tr("target-strokes-tip"),
                Some(false) => tr("target-images-tip"),
                Some(true) => tr("target-both-tip"),
            })
        },
    )
    .changed()
    {
        edited.image = target.map(|include_strokes| ImageMotion {
            include_strokes,
            ..before.or(previous).unwrap_or_default()
        });
    }
    if let Some(image) = &mut edited.image {
        let name = |style| match style {
            ImageStyle::Hand => tr("image-hand"),
            ImageStyle::Jelly => tr("image-jelly"),
            ImageStyle::Squirm => tr("image-squirm"),
            ImageStyle::Tremble => tr("image-tremble"),
            ImageStyle::Wave => tr("image-wave"),
        };
        widgets::form_row(ui, tr("image-motion"), |ui| {
            egui::ComboBox::from_id_salt("image-motion")
                .width(ui.available_width())
                .selected_text(name(image.style))
                .show_ui(ui, |ui| {
                    for style in [
                        ImageStyle::Hand,
                        ImageStyle::Jelly,
                        ImageStyle::Squirm,
                        ImageStyle::Tremble,
                        ImageStyle::Wave,
                    ] {
                        widgets::choice(ui, &mut image.style, style, name(style));
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr("image-motion"))
                })
        });
        widgets::checkbox(ui, &mut image.pin_edges, tr("image-pin"));
    }
    before != edited.image
}

pub fn wobble(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    let document = canvas.session().document();
    let current = canvas.session().current_layer();
    let layer_wobble = match document.layer(current).map(|layer| &layer.kind) {
        Some(LayerKind::Paint(paint)) => Some(paint.wobble),
        _ => None,
    };
    let (drawing, frames, fps) = (document.wobble, document.frames, document.frames_per_second);
    let scope = |layer: bool| {
        if layer {
            tr("wobble-layer")
        } else {
            tr("wobble-whole")
        }
    };
    egui::ComboBox::from_id_salt("wobble-scope")
        .width(ui.available_width())
        .selected_text(scope(panels.wobble_layer))
        .show_ui(ui, |ui| {
            widgets::choice(ui, &mut panels.wobble_layer, false, scope(false));
            ui.add_enabled_ui(layer_wobble.is_some(), |ui| {
                widgets::choice(ui, &mut panels.wobble_layer, true, scope(true));
            });
        })
        .response
        .widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr("wobble-scope"))
        });
    let on_layer = panels.wobble_layer;
    let target = on_layer.then_some(current);
    if panels.wobble.is_some_and(|(owner, _)| owner != target) {
        panels.wobble = None;
    }
    if on_layer && layer_wobble.is_none() {
        ui.label(tr("wobble-select-paint"));
        return;
    }
    let shown = match layer_wobble {
        Some(Some(own)) if on_layer => own,
        _ => drawing,
    };
    if on_layer {
        let overridden = matches!(layer_wobble, Some(Some(_)));
        let follow = widgets::button(
            ui,
            tr("wobble-follow"),
            widgets::Emphasis::Secondary,
            overridden,
        )
        .on_hover_text(tr("wobble-follow-tip"));
        if follow.clicked() {
            let result = canvas.edit(|session| {
                session.update_layer(current, "Follow drawing settings", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.wobble = None;
                    }
                })
            });
            canvas.report(result);
        }
    }
    let mut edited = panels.wobble.map_or(shown, |(_, w)| w);
    // A deleted layer's ID may be reused. Restore only an unchanged layer.
    let revision =
        |canvas: &Canvas| target.map_or(0, |id| canvas.session().layer_revisions().of(id));
    let previous = panels
        .previous_image
        .get(&target)
        .copied()
        .filter(|(saved, _)| *saved == revision(canvas))
        .map(|(_, image)| image);
    let image_changed = image_controls(ui, &mut edited, previous);
    let strokes = edited.strokes();
    let has_image = edited.image.is_some();
    // A drag commits when it stops, anything else at once.
    let mut ended = image_changed;
    let mut track = |response: egui::Response| {
        ended |= response.drag_stopped() || (response.changed() && !response.dragged());
        response.changed()
    };
    let (min, max) = (*limits::WOBBLE_AMOUNT.start(), *limits::WOBBLE_AMOUNT.end());
    let mut amount = edited.amount;
    let response = ui
        .horizontal(|ui| {
            let preview = wobble_preview(ui, amount, ui.ctx().input(|input| input.time));
            preview.on_hover_text(tr("wobble-preview-tip"));
            widgets::ValueBar {
                label: "",
                name: tr("wobble"),
                suffix: " px",
                decimals: 1,
                scale: widgets::Scale::Even,
            }
            .show(ui, &mut amount, min..=max)
        })
        .inner;
    let mut changed = image_changed;
    if track(response) {
        changed = true;
        edited.amount = (amount * 10.0).round() / 10.0;
    }

    let (style_label, poses_label, poses_tip) = if has_image {
        (
            tr("wobble-timing"),
            tr("wobble-poses"),
            tr("wobble-poses-tip"),
        )
    } else {
        (
            tr("motion-style"),
            tr("motion-poses"),
            tr("motion-poses-tip"),
        )
    };
    let motion = &mut edited.motion;
    let style_name = |style: MotionStyle| match style {
        MotionStyle::Classic => tr("motion-classic"),
        MotionStyle::Smooth => tr("motion-smooth"),
        MotionStyle::Stepped => tr("motion-stepped"),
    };
    let before = motion.style;
    widgets::form_row(ui, style_label, |ui| {
        egui::ComboBox::from_id_salt("motion-style")
            .width(ui.available_width())
            .selected_text(style_name(motion.style))
            .show_ui(ui, |ui| {
                for style in [
                    MotionStyle::Classic,
                    MotionStyle::Smooth,
                    MotionStyle::Stepped,
                ] {
                    widgets::choice(ui, &mut motion.style, style, style_name(style));
                }
            })
            .response
            .widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, style_label)
            });
    });
    let restyled = motion.style != before;
    let classic = motion.style == MotionStyle::Classic;
    let (count, maximum) = if classic {
        (motion.classic_poses.unwrap_or(frames), frames)
    } else {
        (motion.poses, frames.min(*limits::MOTION_POSES.end()))
    };
    let mut poses = count.min(maximum) as f32;
    let response = widgets::form_row_with_tip(ui, poses_label, poses_tip, |ui| {
        widgets::number(
            ui,
            &mut poses,
            1.0..=maximum as f32,
            "",
            0,
            64.0,
            poses_label,
        )
    });
    if track(response.on_hover_text(poses_tip)) {
        changed = true;
        let count = poses.round() as u32;
        if classic {
            motion.classic_poses = (count < frames).then_some(count);
        } else {
            motion.poses = count;
        }
    }
    if !classic || has_image {
        let range = limits::MOTION_DETAIL;
        let mut detail = motion.detail as f32;
        let response =
            widgets::form_row_with_tip(ui, tr("motion-detail"), tr("motion-detail-tip"), |ui| {
                let range = *range.start() as f32..=*range.end() as f32;
                widgets::number(ui, &mut detail, range, "", 0, 64.0, tr("motion-detail"))
            });
        if track(response.on_hover_text(tr("motion-detail-tip"))) {
            changed = true;
            motion.detail = detail.round() as u32;
        }
    }
    if !classic && strokes {
        changed |= track(
            percent_row(ui, tr("motion-linked"), &mut motion.linked)
                .on_hover_text(tr("motion-linked-tip")),
        );
        changed |= track(
            percent_row(ui, tr("motion-randomness"), &mut motion.randomness)
                .on_hover_text(tr("motion-randomness-tip")),
        );
    }
    if strokes
        && track(widgets::checkbox(
            ui,
            &mut motion.broken,
            tr("motion-broken"),
        ))
    {
        changed = true;
    }
    if strokes && motion.broken {
        changed |= track(percent_row(
            ui,
            tr("motion-break-amount"),
            &mut motion.break_amount,
        ));
        let range = limits::BREAK_RANGE;
        let mut length = motion.break_range;
        let response = widgets::form_row(ui, tr("motion-break-range"), |ui| {
            widgets::number(
                ui,
                &mut length,
                range,
                " px",
                1,
                64.0,
                tr("motion-break-range"),
            )
        });
        if track(response) {
            changed = true;
            motion.break_range = (length * 10.0).round() / 10.0;
        }
    }

    if restyled {
        changed = true;
        ended = true;
    }
    if changed {
        panels.wobble = Some((target, edited));
    }
    if ended
        && let Some((_, value)) = panels.wobble.take()
        && value != shown
    {
        let result = if on_layer {
            canvas.edit(|session| {
                session.update_layer(current, "Layer wobble", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.wobble = Some(value);
                    }
                })
            })
        } else {
            canvas.edit(|session| session.set_animation(frames, fps, value))
        };
        if result.is_ok()
            && value.image.is_none()
            && let Some(image) = shown.image
        {
            panels
                .previous_image
                .insert(target, (revision(canvas), image));
        }
        canvas.report(result);
    }
}

/// A share from 0 to 1 as a value bar of whole percent.
fn percent_row(ui: &mut egui::Ui, label: &str, share: &mut f32) -> egui::Response {
    let mut percent = *share * 100.0;
    let response = widgets::ValueBar {
        label,
        name: label,
        suffix: "%",
        decimals: 0,
        scale: widgets::Scale::Even,
    }
    .show(ui, &mut percent, 0.0..=100.0);
    if response.changed() {
        *share = percent.round() / 100.0;
    }
    response
}

/// A short line wobbling by `amount`, moving only while the pointer is on
/// it so that an idle window draws nothing.
fn wobble_preview(ui: &mut egui::Ui, amount: f32, time: f64) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(58.0, 24.0), egui::Sense::hover());
    let phase = if response.hovered() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(80));
        (time * 8.0).floor()
    } else {
        0.0
    };
    let points: Vec<egui::Pos2> = (0..=24)
        .map(|step| {
            let position = f64::from(step) / 24.0;
            let turn = std::f64::consts::TAU * position;
            let offset =
                0.62 * (1.25 * turn + phase).sin() + 0.38 * (2.75 * turn + 0.9 + phase * 1.3).sin();
            let x = rect.left() + 4.0 + (rect.width() - 8.0) * position as f32;
            let y = rect.center().y - (f64::from(amount) * 0.9 * offset) as f32;
            egui::pos2(x, y.clamp(rect.top() + 2.0, rect.bottom() - 2.0))
        })
        .collect();
    ui.painter().add(egui::Shape::line(
        points,
        egui::Stroke::new(2.0, theme::accent_ink()),
    ));
    response
}

pub fn color(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels, room: Option<f32>) {
    panels
        .color
        .show(ui, canvas, &mut panels.layout.color_field, room);
}

pub fn color_history(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    panels.history.show(ui, canvas);
}

pub fn undo_history(ui: &mut egui::Ui, canvas: &mut Canvas) {
    undo_history::show(ui, canvas);
}

pub fn subview(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    panels.subview.show(ui, canvas, panels.dialog_open);
}

pub fn navigator(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels, room: Option<f32>) {
    navigator::show(ui, canvas, &mut panels.navigator, room);
}

pub fn layers(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    panels.layers.show(ui, canvas, &panels.keys);
}

/// The animation bar: play, the frame and frame count, the animation
/// buttons, the scrubber and the playback speed, over the timeline's rows.
pub fn animation_bar(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    // With the wobble animation off in the settings, as 2.2.13's timeline.
    let track = animation_controls(ui, canvas, panels);
    if !canvas.is_playing() && panels.layout.animation_tools {
        ui.add_space(theme::space::XS);
        ui.add_enabled_ui(canvas.animation_allowed(), |ui| {
            timeline::rows(ui, canvas, track)
        });
    }
}

/// The bar's controls; returns the scrubber's span.
fn animation_controls(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) -> egui::Rangef {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let track = ui
            .add_enabled_ui(canvas.animation_allowed(), |ui| {
                let playing = canvas.is_playing();
                let enabled = ui.is_enabled();
                let sense = if enabled {
                    egui::Sense::click()
                } else {
                    egui::Sense::hover()
                };
                let (rect, play) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), sense);
                let fill = if !enabled {
                    theme::control()
                } else {
                    match (playing, play.hovered()) {
                        (true, true) => theme::accent_pressed(),
                        (true, false) => theme::accent(),
                        (false, true) => theme::hover(),
                        (false, false) => theme::control(),
                    }
                };
                ui.painter().rect_filled(
                    rect,
                    egui::CornerRadius::same(theme::radius::CONTROL),
                    fill,
                );
                let (glyph, ink) = if !enabled {
                    (
                        if playing {
                            Glyph::Pause
                        } else {
                            actions::button_glyph(Action::Animate)
                        },
                        theme::disabled(),
                    )
                } else if playing {
                    (Glyph::Pause, theme::accent_text())
                } else {
                    (actions::button_glyph(Action::Animate), theme::text())
                };
                icons::paint(
                    ui.painter(),
                    egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0)),
                    glyph,
                    ink,
                    0.0,
                );
                if play.has_focus() {
                    widgets::focus_ring(ui.painter(), rect, theme::radius::CONTROL);
                }
                play.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Button,
                        enabled,
                        playing,
                        tr("play"),
                    )
                });
                if play
                    .on_hover_text(widgets::with_key(
                        tr("play-tip"),
                        &panels.keys.bindings(Action::Animate),
                    ))
                    .on_disabled_hover_text(tr("help-disabled"))
                    .clicked()
                    && enabled
                {
                    canvas.toggle_playback();
                }

                let document = canvas.session().document();
                let (frames, fps, wobble) =
                    (document.frames, document.frames_per_second, document.wobble);
                let mut frame = frame_in_cycle(canvas.session().frame(), frames) as f32 + 1.0;
                let field = widgets::number(
                    ui,
                    &mut frame,
                    1.0..=frames as f32,
                    "",
                    0,
                    46.0,
                    tr("frame-current"),
                )
                .on_hover_text(tr("frame-current"));
                if field.changed() {
                    if canvas.is_playing() {
                        canvas.toggle_playback();
                    }
                    canvas.edit_settled(|session| session.set_frame(frame as i64 - 1));
                }
                ui.label(egui::RichText::new("/").color(theme::muted()));
                let (mut count, mut speed) = panels.animation.unwrap_or((frames as f32, fps));
                let (low, high) = (*limits::FRAMES.start() as f32, *limits::FRAMES.end() as f32);
                let count_field =
                    widgets::number(ui, &mut count, low..=high, "", 0, 46.0, tr("frame-count"))
                        .on_hover_text(tr("frame-count"));

                if panels.layout.animation_tools {
                    animation_buttons(ui, canvas, panels);
                }
                let right = 46.0 + 30.0 + 90.0 + 30.0;
                let width = (ui.available_width() - right).max(160.0);
                let current = frame_in_cycle(canvas.session().frame(), frames);
                let (chosen, track) = scrubber(ui, current, frames, canvas.is_playing(), width);
                if let Some(chosen) = chosen {
                    if canvas.is_playing() {
                        canvas.toggle_playback();
                    }
                    canvas.edit_settled(|session| session.set_frame(i64::from(chosen)));
                }

                ui.label(
                    egui::RichText::new(tr("fps"))
                        .size(theme::SMALL)
                        .color(theme::muted()),
                );
                let (low, high) = (
                    *limits::FRAMES_PER_SECOND.start(),
                    *limits::FRAMES_PER_SECOND.end(),
                );
                let speed_field =
                    widgets::number(ui, &mut speed, low..=high, "", 0, 46.0, tr("fps-name"))
                        .on_hover_text(tr("fps-tip"));
                let edited = count_field.changed() || speed_field.changed();
                if edited {
                    panels.animation = Some((count, speed));
                }
                let ended = [&count_field, &speed_field].iter().any(|field| {
                    field.drag_stopped()
                        || (field.changed() && !field.dragged())
                        || field.lost_focus()
                });
                if ended && let Some((count, speed)) = panels.animation.take() {
                    let result = canvas
                        .edit(|session| session.set_animation(count.round() as u32, speed, wobble));
                    canvas.report(result);
                }
                track
            })
            .inner;
        let tip = widgets::with_key(tr("bar-hide-tip"), &panels.keys.text(Action::AnimationBar));
        let glyph = actions::button_glyph(Action::AnimationBar);
        let hide = widgets::text_icon_button(ui, glyph, tr("bar-hide"), &tip);
        if hide.clicked() {
            panels.layout.animation_bar = false;
        }
        track
    })
    .inner
}

/// Onion skin, the key on this frame, a new animation folder and a new cel.
fn animation_buttons(ui: &mut egui::Ui, canvas: &mut Canvas, panels: &mut Panels) {
    let keys = &panels.keys;
    let onion = canvas.onion_skin();
    let tip = widgets::with_key(tr("onion-skin-tip"), &keys.text(Action::OnionSkin));
    let glyph = actions::button_glyph(Action::OnionSkin);
    let response = widgets::icon_button_tip(ui, glyph, 20.0, tr("onion-skin"), &tip, true);
    widgets::context_menu(ui, &response).0.show(|ui| {
        ui.set_min_width(240.0);
        ui.set_max_width(280.0);
        widgets::panel_heading(ui, tr("onion-settings"));
        let settings = &mut panels.layout.onion;
        let frames = OnionSettings::FRAMES;
        let frames = *frames.start() as f32..=*frames.end() as f32;
        for (count, key) in [
            (&mut settings.before, "onion-before"),
            (&mut settings.after, "onion-after"),
        ] {
            let mut value = *count as f32;
            slider_row(ui, tr(key), tr(key), &mut value, frames.clone(), "", 0);
            *count = value.round() as u32;
        }
        let opacity = OnionSettings::OPACITY;
        let mut value = settings.opacity as f32;
        slider_row(
            ui,
            tr("onion-opacity"),
            tr("onion-opacity"),
            &mut value,
            *opacity.start() as f32..=*opacity.end() as f32,
            "%",
            0,
        );
        settings.opacity = value.round() as u32;
        *settings = settings.clamped();
    });
    if onion {
        ui.painter().rect_stroke(
            response.rect,
            egui::CornerRadius::same(theme::radius::CONTROL),
            egui::Stroke::new(1.0, theme::accent_ink()),
            egui::StrokeKind::Inside,
        );
    }
    if response.clicked() {
        canvas.set_onion_skin(!onion);
    }
    let keyed = canvas
        .session()
        .key_here(canvas.session().current_layer())
        .is_some();
    let text = if keyed {
        tr("key-remove")
    } else {
        tr("key-add")
    };
    let tip = widgets::with_key(text, &keys.text(Action::ToggleKey));
    let glyph = actions::button_glyph(Action::ToggleKey);
    let can_toggle = actions::can_toggle_key(canvas);
    if widgets::icon_button_tip(ui, glyph, 20.0, text, &tip, can_toggle).clicked() {
        canvas.toggle_key();
    }
    let tip = widgets::with_key(
        tr("animation-folder-make"),
        &keys.text(Action::AnimationFolder),
    );
    let folder = widgets::icon_button_tip(
        ui,
        actions::button_glyph(Action::AnimationFolder),
        20.0,
        tr("animation-folder-make"),
        &tip,
        actions::can_make_animation_folder(canvas),
    );
    if folder.clicked() {
        let result = canvas.edit(Session::make_animation_folder);
        canvas.report(result);
    }
    let can_add = actions::can_add_cel(canvas);
    let tip = widgets::with_key(tr("cel-new"), &panels.keys.text(Action::NewCel));
    let glyph = actions::button_glyph(Action::NewCel);
    if widgets::icon_button_tip(ui, glyph, 20.0, tr("cel-new"), &tip, can_add).clicked() {
        let result = canvas.edit(Session::new_cel);
        canvas.report(result);
    }
}

/// One slot per frame along a track. Returns the frame clicked or dragged
/// to.
fn scrubber(
    ui: &mut egui::Ui,
    current: u32,
    frames: u32,
    playing: bool,
    width: f32,
) -> (Option<u32>, egui::Rangef) {
    let enabled = ui.is_enabled();
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 26.0), egui::Sense::click_and_drag());
    let track = rect.shrink2(egui::vec2(0.0, 2.5));
    let slot = (track.width() / frames.max(1) as f32).max(1.0);
    let slot_at = |x: f32| {
        (((x - track.left()) / slot).floor() as i64).clamp(0, i64::from(frames) - 1) as u32
    };
    let painter = ui.painter();
    let focused = response.has_focus();
    painter.rect(
        track,
        egui::CornerRadius::same(theme::radius::CONTROL),
        theme::status(),
        egui::Stroke::new(
            1.0,
            if enabled && focused {
                theme::accent_ink()
            } else {
                theme::border()
            },
        ),
        egui::StrokeKind::Inside,
    );
    let slot_rect = |index: u32| {
        egui::Rect::from_min_size(
            egui::pos2(track.left() + slot * index as f32, track.top()),
            egui::vec2(slot, track.height()),
        )
        .shrink(2.0)
    };
    if enabled && let Some(hover) = response.hover_pos() {
        painter.rect_filled(
            slot_rect(slot_at(hover.x)),
            egui::CornerRadius::same(theme::radius::SMALL),
            theme::control(),
        );
    }
    for index in 0..frames {
        painter.circle_filled(slot_rect(index).center(), 1.4, theme::disabled());
    }
    let head = slot_rect(current);
    let head_color = if enabled {
        theme::accent()
    } else {
        theme::disabled()
    };
    if playing {
        let bar = egui::Rect::from_min_max(egui::pos2(head.left(), head.bottom() - 3.0), head.max);
        painter.rect_filled(
            bar,
            egui::CornerRadius::same(1),
            head_color.gamma_multiply(0.55),
        );
    } else {
        let head = egui::Rect::from_center_size(
            head.center(),
            egui::vec2(head.width().max(6.0), head.height()),
        );
        painter.rect_filled(
            head,
            egui::CornerRadius::same(theme::radius::SMALL),
            head_color,
        );
    }
    let name = tr_with(
        "scrubber-frame",
        &args([
            ("frame", (current + 1).to_string()),
            ("count", frames.to_string()),
        ]),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Slider, enabled, &name));
    let mut chosen = enabled
        .then(|| response.interact_pointer_pos())
        .flatten()
        .map(|pointer| slot_at(pointer.x));
    widgets::keep_arrows(ui.ctx(), response.id, true, false);
    if enabled && focused {
        let step = ui.input(|input| {
            i64::from(input.key_pressed(egui::Key::ArrowRight))
                - i64::from(input.key_pressed(egui::Key::ArrowLeft))
        });
        if step != 0 {
            chosen = Some((i64::from(current) + step).rem_euclid(i64::from(frames)) as u32);
        }
    }
    (chosen.filter(|&frame| frame != current), track.x_range())
}

/// The status bar: the last message on the left; the pointer, zoom and fit
/// on the right.
/// Returns whether the export under way, `export` naming it, is to be
/// cancelled.
pub fn status_bar(
    ui: &mut egui::Ui,
    canvas: &mut Canvas,
    message: Option<(&str, bool)>,
    lasting: Option<&str>,
    export: Option<&str>,
    pointer: Option<[f64; 2]>,
    keys: &Keymap,
) -> bool {
    let mut cancel = false;
    ui.horizontal(|ui| {
        if let Some(lasting) = lasting {
            ui.colored_label(theme::accent_ink(), lasting);
            ui.separator();
        }
        if let Some(export) = export {
            // No spinner: it asks for a frame every frame, which kept the
            // render thread drawing throughout an export.
            ui.label(export);
            cancel = widgets::text_icon_button(
                ui,
                Glyph::Cancel,
                tr("export-cancel"),
                tr("export-cancel"),
            )
            .clicked();
            ui.separator();
        }
        match message {
            Some((text, true)) => ui.colored_label(theme::accent_ink(), text),
            Some((text, false)) => ui.colored_label(theme::muted(), text),
            None => ui.colored_label(theme::muted(), tr("status-ready")),
        };
        // The view controls sit at the right end but are made left to right,
        // so that Tab goes through them in the order they are seen; their
        // width is the one measured last frame.
        let width_id = ui.id().with("view controls width");
        let width = ui
            .data(|data| data.get_temp::<f32>(width_id))
            .unwrap_or(0.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let size = egui::vec2(width, ui.available_height());
            let layout = egui::Layout::left_to_right(egui::Align::Center);
            let used = ui
                .allocate_ui_with_layout(size, layout, |ui| {
                    view_controls(ui, canvas, pointer, keys)
                })
                .response
                .rect
                .width();
            if (used - width).abs() > 0.5 {
                ui.data_mut(|data| data.insert_temp(width_id, used));
                ui.ctx().request_discard("status bar width");
            }
        });
    });
    cancel
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_details_leave_builtin_presets_unchanged() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.memory_mut(|m| m.set_everything_is_visible(true));
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut panels = Panels::default();
        for preset in ugu_core::brush::BRUSHES {
            canvas.choose_preset(Tool::Pen, preset);
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                tool_settings(ui, &mut canvas, &mut panels)
            });
            output.textures_delta.clear();
            if preset.category == ugu_core::brush::Category::Spray {
                assert!(
                    output
                        .platform_output
                        .accesskit_update
                        .unwrap()
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label() == Some(tr("brush-density")))
                );
            }
            assert_eq!(canvas.brushes().pen.preset, preset, "{:?}", preset.id);
        }
    }

    #[test]
    fn the_tool_settings_show_what_the_brush_draws_with() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut panels = Panels::default();
        let shown = |canvas: &mut Canvas, panels: &mut Panels| -> Vec<String> {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 900.0),
                )),
                ..egui::RawInput::default()
            };
            let mut names = Vec::new();
            for _ in 0..2 {
                let mut output = ctx.run_ui(input.clone(), |ui| tool_settings(ui, canvas, panels));
                output.textures_delta.clear();
                let tree = output.platform_output.accesskit_update.unwrap();
                names = tree
                    .nodes
                    .iter()
                    .filter_map(|(_, node)| node.label().map(str::to_owned))
                    .collect();
            }
            names
        };
        let has = |names: &[String], key: &'static str| names.iter().any(|name| name == tr(key));
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".to_owned(), tip);
        let preset = mine.preset;
        canvas.tools_mut().mine.push(mine);
        canvas.choose_preset(Tool::Pen, preset);
        let pen = shown(&mut canvas, &mut panels);
        assert!(has(&pen, "tip-angle-name"), "{pen:?}");
        // An image tip is not antialiased: the checkbox would do nothing.
        assert!(!has(&pen, "antialiasing-name"), "{pen:?}");
        // A shape is drawn with the pen's brush and its tip, and the checkbox
        // also controls its fill's edge.
        canvas.choose_tool(Tool::Shape);
        let shape = shown(&mut canvas, &mut panels);
        assert!(has(&shape, "tip-angle-name"), "{shape:?}");
        assert!(has(&shape, "tip-follow-name"), "{shape:?}");
        assert!(has(&shape, "antialiasing-name"), "{shape:?}");
        // The ink pen is a line, which the checkbox smooths.
        canvas.choose_tool(Tool::Pen);
        canvas.choose_preset(Tool::Pen, ugu_core::brush::BRUSHES[0]);
        assert!(has(&shown(&mut canvas, &mut panels), "antialiasing-name"));
    }

    /// Where the text in `shape` shows.
    fn text_bounds(shape: &egui::Shape, found: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Text(text) => found.push(text.visual_bounding_rect()),
            egui::Shape::Vec(shapes) => {
                for shape in shapes {
                    text_bounds(shape, found);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn an_options_text_wraps_inside_its_card() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut card = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.allocate_ui(egui::vec2(180.0, 400.0), |ui| {
                card = shape_option(
                    ui,
                    false,
                    "Pixel-based",
                    "Skip interpolation without removing existing transparency; edges may look stepped",
                )
                .rect;
            });
        });
        output.textures_delta.clear();
        let mut found = Vec::new();
        for clipped in &output.shapes {
            text_bounds(&clipped.shape, &mut found);
        }
        assert_eq!(found.len(), 2, "the name and what it does");
        assert!(card.width() <= 180.0, "{card:?}");
        for text in found {
            assert!(card.contains_rect(text), "{text:?} outside {card:?}");
        }
    }
}
