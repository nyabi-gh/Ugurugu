// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! What the menus hold, and running their actions from a menu or a key.

use ugu_session::{Session, Tool};

use crate::canvas::{Canvas, TURN_STEP};
use crate::clipboard::Clipboard;
use crate::export::Animation;
use crate::files::{self, Files};
use crate::i18n::tr;
use crate::icons::Glyph;
use crate::shortcuts::{Action, Chord, Keymap};

use super::layers::{self, LayerAction};
use super::{Panels, background, report_bool, resize, restyle, settings};
use crate::layout::{Layout, Panel};

pub enum Entry {
    Do(Action),
    Gap,
}

use Action as A;
use Entry::{Do, Gap};

pub const FILE: &[Entry] = &[
    Do(A::New),
    Do(A::Open),
    Gap,
    Do(A::Save),
    Do(A::SaveAs),
    Gap,
    Do(A::InsertImage),
    Do(A::Export),
    Do(A::ExportPsd),
    Do(A::ExportGif),
    Do(A::ExportWebP),
    Gap,
    Do(A::CloseTab),
    Do(A::Quit),
];

pub const EDIT: &[Entry] = &[
    Do(A::Undo),
    Do(A::Redo),
    Gap,
    Do(A::Cut),
    Do(A::Copy),
    Do(A::Paste),
    Gap,
    Do(A::OutlineSelection),
    Do(A::RegisterBrushTip),
    Gap,
    Do(A::ImageSize),
    Do(A::CanvasSize),
    Do(A::FlipCanvasHorizontal),
    Do(A::FlipCanvasVertical),
    Do(A::RotateCanvasCw90),
    Do(A::RotateCanvasCcw90),
    Do(A::RotateCanvas180),
    Do(A::Background),
    Do(A::PixelMode),
    Gap,
    Do(A::Settings),
    Do(A::ShortcutSettings),
    Do(A::ModifierSettings),
];

/// 2.2.13's Edit > Selection submenu, as a menu of its own.
pub const SELECT: &[Entry] = &[
    Do(A::SelectAll),
    Do(A::InvertSelection),
    Do(A::Deselect),
    Do(A::Reselect),
    Gap,
    Do(A::FillSelection),
    Do(A::Restyle),
    Do(A::DeleteSelected),
    Do(A::ClearOutside),
    Gap,
    Do(A::Transform),
    Do(A::FreeTransform),
    Do(A::FlipHorizontal),
    Do(A::FlipVertical),
    Do(A::ApplyTransform),
    Do(A::CancelTransform),
];

/// The layer panel's buttons.
pub const LAYER: &[Entry] = &[
    Do(A::AddLayer),
    Do(A::AddGroup),
    Do(A::AddGradientMap),
    Do(A::AddScreentone),
    Do(A::AddHueSaturation),
    Do(A::AddBrightnessContrast),
    Do(A::AddLevelCorrection),
    Do(A::AddToneCurve),
    Do(A::AddColorBalance),
    Do(A::AddGaussianBlur),
    Do(A::Ungroup),
    Gap,
    Do(A::DuplicateLayer),
    Do(A::MergeDown),
    Do(A::MergeSelected),
    Do(A::MergeVisible),
    Do(A::MergeVisibleNew),
    Gap,
    Do(A::SelectAbove),
    Do(A::SelectBelow),
    Do(A::ClipBelow),
    Do(A::LayerUp),
    Do(A::LayerDown),
    Gap,
    Do(A::AddLayerMask),
    Do(A::AddLayerMaskFromSelection),
    Do(A::ToggleLayerMask),
    Do(A::InvertLayerMask),
    Do(A::DeleteLayerMask),
    Gap,
    Do(A::ShowLayer),
    Do(A::LockLayer),
    Do(A::LayerColor),
    Do(A::DeleteLayer),
];

pub const VIEW: &[Entry] = &[
    Do(A::ZoomIn),
    Do(A::ZoomOut),
    Do(A::ActualPixels),
    Do(A::Fit),
    Do(A::ResetDisplay),
    Gap,
    Do(A::TurnLeft),
    Do(A::TurnRight),
    Do(A::ResetTurn),
    Do(A::Mirror),
    Do(A::Symmetry),
];

pub const ANIMATION: &[Entry] = &[
    Do(A::Animate),
    Do(A::PreviousFrame),
    Do(A::NextFrame),
    Gap,
    Do(A::AnimationTools),
    Do(A::PreviousKey),
    Do(A::NextKey),
    Do(A::ToggleKey),
    Do(A::OnionSkin),
    Gap,
    Do(A::AnimationFolder),
    Do(A::NewCel),
];

pub const TOOLS: &[Entry] = &[
    Do(A::Pen),
    Do(A::Brush),
    Do(A::Blend),
    Do(A::Eraser),
    Do(A::Select),
    Do(A::Wand),
    Do(A::Fill),
    Do(A::Gradient),
    Do(A::Text),
    Do(A::Eyedropper),
    Do(A::Shape),
    Do(A::SymmetryRuler),
    Do(A::MoveLayer),
    Gap,
    Do(A::SmallerBrush),
    Do(A::LargerBrush),
    Do(A::LessOpacity),
    Do(A::MoreOpacity),
    Do(A::LessDensity),
    Do(A::MoreDensity),
    Do(A::MultipleReference),
    Do(A::PreviousTool),
    Do(A::NextTool),
    Do(A::SwapColors),
    Do(A::TransparentColor),
    Gap,
    Do(A::ImportTools),
    Do(A::ExportTools),
];

/// Also behind the Panels button at the menu bar's right end.
pub const WINDOW: &[Entry] = &[
    Do(A::NextTab),
    Do(A::PreviousTab),
    Gap,
    Do(A::HidePanels),
    Do(A::AnimationBar),
    Gap,
    Do(A::ToolSettings),
    Do(A::WobbleDock),
    Do(A::ColorDock),
    Do(A::ColorHistory),
    Do(A::Layers),
    Do(A::Navigator),
    Do(A::UndoHistory),
    Do(A::SubView),
    Gap,
    Do(A::ResetLayout),
];

pub const HELP: &[Entry] = &[Do(A::Help), Gap, Do(A::CheckUpdates), Gap, Do(A::About)];

/// Each menu's title, the letter that opens it with Alt (2.2.13's "&File"
/// and "파일(&F)"), and its entries.
pub const MENUS: [(&str, egui::Key, &[Entry]); 9] = [
    ("menu-file", egui::Key::F, FILE),
    ("menu-edit", egui::Key::E, EDIT),
    ("menu-select", egui::Key::S, SELECT),
    ("menu-layer", egui::Key::L, LAYER),
    ("menu-view", egui::Key::V, VIEW),
    ("menu-animation", egui::Key::A, ANIMATION),
    ("menu-tools", egui::Key::T, TOOLS),
    ("menu-window", egui::Key::W, WINDOW),
    ("menu-help", egui::Key::H, HELP),
];

/// Group the commands that only work on the canvas with their related menus.
pub(super) fn shortcut_groups() -> impl Iterator<Item = (&'static str, impl Iterator<Item = Action>)>
{
    MENUS.into_iter().map(|(title, _, entries)| {
        let extra: &[Action] = match title {
            "menu-edit" => &[A::Escape],
            "menu-view" => &[A::PickLayer, A::RotateView, A::ZoomView, A::Hand],
            _ => &[],
        };
        let commands = entries
            .iter()
            .filter_map(|entry| match entry {
                Do(action) => Some(*action),
                Gap => None,
            })
            .chain(extra.iter().copied());
        (without_access_key(tr(title)), commands)
    })
}

/// The menus as the macOS menu bar holds them: About, Settings and Quit in
/// the app's own menu, where every Mac app has them, with the system's
/// items. `modal`: a dialog is up, which the window's menus would be
/// behind.
#[cfg(target_os = "macos")]
pub fn native_bar(canvas: &Canvas, panels: &Panels, modal: bool) -> ugu_platform::menu::Bar {
    use ugu_platform::menu::{Bar, Entry as Native, Menu, MenuRole, SystemItem};

    let action = |action: Action| {
        Native::Action(ugu_platform::menu::Action {
            id: action.index() as u32,
            title: label(action, canvas).to_owned(),
            enabled: !modal
                && !panels.history.confirm_clear
                && enabled_in_bar(action, canvas, panels),
            checked: checked(action, canvas, &panels.layout) == Some(true),
            key: panels.keys.key(action).map(Chord::menu_key),
            edit: edit_role(action),
        })
    };
    let system = |item, key: &'static str| Native::System {
        item,
        title: tr(key).to_owned(),
    };
    let mut menus = vec![Menu {
        title: "Ugurugu 3".to_owned(),
        role: MenuRole::App,
        entries: vec![
            action(A::About),
            Native::Gap,
            action(A::Settings),
            Native::Gap,
            system(SystemItem::Services, "mac-services"),
            Native::Gap,
            system(SystemItem::Hide, "mac-hide"),
            system(SystemItem::HideOthers, "mac-hide-others"),
            system(SystemItem::ShowAll, "mac-show-all"),
            Native::Gap,
            action(A::Quit),
        ],
    }];
    for &(title, _, entries) in &MENUS {
        let mut list: Vec<Native> = entries
            .iter()
            .filter_map(|entry| match *entry {
                Gap => Some(Native::Gap),
                Do(A::About | A::Settings | A::Quit) => None,
                Do(each) => shown(each, &panels.layout).then(|| action(each)),
            })
            .collect();
        let role = match title {
            "menu-window" => MenuRole::Window,
            "menu-help" => MenuRole::Help,
            _ => MenuRole::Plain,
        };
        if role == MenuRole::Window {
            list.splice(
                0..0,
                [
                    system(SystemItem::Minimize, "mac-minimize"),
                    system(SystemItem::Zoom, "mac-zoom"),
                    Native::Gap,
                ],
            );
            list.push(Native::Gap);
            list.push(system(SystemItem::BringAllToFront, "mac-bring-to-front"));
        }
        menus.push(Menu {
            title: without_access_key(tr(title)).to_owned(),
            role,
            entries: without_stray_gaps(list),
        });
    }
    Bar { menus }
}

#[cfg(target_os = "macos")]
fn edit_role(action: Action) -> Option<ugu_platform::menu::EditRole> {
    use ugu_platform::menu::EditRole;
    Some(match action {
        A::Undo => EditRole::Undo,
        A::Redo => EditRole::Redo,
        A::Cut => EditRole::Cut,
        A::Copy => EditRole::Copy,
        A::Paste => EditRole::Paste,
        A::SelectAll => EditRole::SelectAll,
        _ => return None,
    })
}

/// A title without the "(F)" of Korean, Japanese and Chinese menus, whose
/// letter opens the window's menu with Alt and means nothing in the system's.
fn without_access_key(title: &str) -> &str {
    title
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once('('))
        .filter(|(_, letter)| letter.len() == 1 && letter.chars().all(|c| c.is_ascii_alphabetic()))
        .map_or(title, |(name, _)| name.trim_end())
}

/// Without gaps at either end or side by side, which taking entries out
/// leaves.
#[cfg(target_os = "macos")]
fn without_stray_gaps(entries: Vec<ugu_platform::menu::Entry>) -> Vec<ugu_platform::menu::Entry> {
    use ugu_platform::menu::Entry as Native;
    let mut kept: Vec<Native> = Vec::with_capacity(entries.len());
    for entry in entries {
        if entry != Native::Gap || kept.last().is_some_and(|last| *last != Native::Gap) {
            kept.push(entry);
        }
    }
    if kept.last() == Some(&Native::Gap) {
        kept.pop();
    }
    kept
}

/// Whether the macOS menu bar can run it now: a layer name being typed is
/// entered first, and is then what there is to undo.
#[cfg(target_os = "macos")]
fn enabled_in_bar(action: Action, canvas: &Canvas, panels: &Panels) -> bool {
    match action {
        A::Undo | A::Redo if panels.layers.pending_rename(canvas).is_some() => action == A::Undo,
        _ => enabled(action, canvas, &panels.layout),
    }
}

/// Runs what was chosen in the macOS menu bar, unless it can no longer run:
/// the bar holds what the last frame could do.
#[cfg(target_os = "macos")]
pub fn run_native(
    id: u32,
    modal: bool,
    canvas: &mut Canvas,
    files: &mut Files,
    clipboard: &mut Clipboard,
    panels: &mut Panels,
) {
    let Some(&action) = Action::ALL.get(id as usize) else {
        return;
    };
    if !modal
        && !files.asking()
        && !panels.history.confirm_clear
        && enabled_in_bar(action, canvas, panels)
    {
        tracing::debug!("menu bar {}", action.id());
        // The system's menu leaves the focus in the name being typed.
        panels.layers.finish_rename(canvas);
        run(action, canvas, files, clipboard, panels);
    }
}

pub fn tool(action: Action) -> Option<Tool> {
    Some(match action {
        A::Pen | A::Brush => Tool::Pen,
        A::Blend => Tool::Blend,
        A::Eraser => Tool::Eraser,
        A::Select => Tool::Select,
        A::Wand => Tool::Wand,
        A::Fill => Tool::Fill,
        A::Gradient => Tool::Gradient,
        A::Text => Tool::Text,
        A::Eyedropper => Tool::Eyedropper,
        A::Shape => Tool::Shape,
        A::SymmetryRuler => Tool::Symmetry,
        A::MoveLayer => Tool::Move,
        _ => return None,
    })
}

pub(super) fn layer_action(action: Action) -> Option<LayerAction> {
    Some(match action {
        A::AddLayer => LayerAction::Add,
        A::AddGroup => LayerAction::AddGroup,
        A::AddLayerMask => LayerAction::AddMask(false),
        A::AddLayerMaskFromSelection => LayerAction::AddMask(true),
        A::AddGradientMap => LayerAction::AddGradientMap,
        A::AddScreentone => LayerAction::AddScreentone,
        A::AddHueSaturation => LayerAction::AddHueSaturation,
        A::AddBrightnessContrast => LayerAction::AddBrightnessContrast,
        A::AddLevelCorrection => LayerAction::AddLevelCorrection,
        A::AddToneCurve => LayerAction::AddToneCurve,
        A::AddColorBalance => LayerAction::AddColorBalance,
        A::AddGaussianBlur => LayerAction::AddGaussianBlur,
        A::Ungroup => LayerAction::Ungroup,
        A::DuplicateLayer => LayerAction::Duplicate,
        A::MergeDown => LayerAction::MergeDown,
        A::LayerUp => LayerAction::Up,
        A::LayerDown => LayerAction::Down,
        A::ShowLayer => LayerAction::ShowOrHide,
        A::LockLayer => LayerAction::Lock,
        A::DeleteLayer => LayerAction::Delete,
        _ => return None,
    })
}

/// What the Window menu shows and hides: a panel, or with `None` the
/// animation bar.
fn panel(action: Action) -> Option<Option<Panel>> {
    Some(match action {
        A::AnimationBar => None,
        A::ToolSettings => Some(Panel::ToolSettings),
        A::WobbleDock => Some(Panel::Wobble),
        A::ColorDock => Some(Panel::Color),
        A::ColorHistory => Some(Panel::ColorHistory),
        A::Layers => Some(Panel::Layers),
        A::Navigator => Some(Panel::Navigator),
        A::UndoHistory => Some(Panel::UndoHistory),
        A::SubView => Some(Panel::SubView),
        _ => return None,
    })
}

/// Shows or hides `panel`, or with `None` the animation bar. A menu item's
/// check says whether the panel is open, so a menu closes an open one; a key
/// has no check to read, so a panel open behind another tab or in a
/// collapsed dock comes into view on its first press instead.
fn toggle_panel(layout: &mut Layout, panel: Option<Panel>, by_key: bool) {
    match panel {
        Some(panel) => {
            let shown = if by_key {
                layout.is_visible(panel)
            } else {
                layout.is_open(panel)
            };
            layout.set_open(panel, !shown);
        }
        None => layout.animation_bar = !layout.animation_bar,
    }
}

fn is_open(layout: &Layout, panel: Option<Panel>) -> bool {
    panel.map_or(layout.animation_bar, |panel| layout.is_open(panel))
}

/// Whether the menus show it: the animation tools only when they are on.
/// `MoveLayer` stays available in still-image mode too (CSP `K`).
fn shown(action: Action, layout: &Layout) -> bool {
    layout.animation_tools
        || !matches!(
            action,
            A::PreviousKey
                | A::NextKey
                | A::ToggleKey
                | A::OnionSkin
                | A::AnimationFolder
                | A::NewCel
        )
}

/// Whether it can run now. A key runs it only then, as 2.2.13's disabled
/// actions ignore their keys.
fn enabled(action: Action, canvas: &Canvas, layout: &Layout) -> bool {
    if !shown(action, layout) {
        return false;
    }
    if let Some(layer) = layer_action(action) {
        return layers::can(layer, canvas);
    }
    let session = canvas.session();
    let selected = session.selection().is_some();
    let pending = session.pending().is_some();
    let is_paint = matches!(
        session
            .document()
            .layer(session.current_layer())
            .map(|layer| &layer.kind),
        Some(ugu_core::document::LayerKind::Paint(_))
    );
    match action {
        A::SmallerBrush | A::LargerBrush => canvas.has_brush_size(),
        A::LessOpacity | A::MoreOpacity => {
            matches!(canvas.tool(), Tool::Pen | Tool::Eraser | Tool::Shape)
                && canvas.brushes().get(canvas.tool()).preset.brush.engine
                    != ugu_core::store::BrushEngine::Pixel
        }
        A::LessDensity | A::MoreDensity => {
            (matches!(canvas.tool(), Tool::Pen | Tool::Eraser | Tool::Shape)
                && canvas.brushes().get(canvas.tool()).preset.brush.engine
                    != ugu_core::store::BrushEngine::Pixel)
                || canvas.tool() == Tool::Blend
        }
        A::MergeVisible | A::MergeVisibleNew => session
            .document()
            .layers
            .iter()
            .any(|layer| layer.visible && !layer.reference && layer.opacity() > 0.0),
        A::LayerColor => is_paint && session.selected_layers().len() == 1,
        A::MergeSelected => {
            let targets = session.top_selected_layers();
            targets.len() >= 2
                || targets.first().is_some_and(|id| {
                    matches!(
                        session.document().layer(*id).map(|l| &l.kind),
                        Some(ugu_core::document::LayerKind::Group(_))
                    )
                })
        }
        A::MultipleReference => matches!(canvas.tool(), Tool::Fill | Tool::Wand),
        A::ClipBelow | A::SelectAbove | A::SelectBelow => has_layer(canvas),
        A::ToggleLayerMask | A::InvertLayerMask | A::DeleteLayerMask => {
            has_layer(canvas)
                && !session.document().locked(session.current_layer())
                && session
                    .document()
                    .layer(session.current_layer())
                    .is_some_and(|l| l.mask.is_some())
        }
        A::Undo => session.undo_label().is_some(),
        A::Redo => session.redo_label().is_some(),
        A::Reselect => session.can_reselect(),
        A::InvertSelection | A::Deselect => selected,
        A::Copy => selected && is_paint && !session.editing_mask(),
        A::OutlineSelection | A::FillSelection => selected && (pending || session.can_paint_here()),
        A::DeleteSelected | A::ClearOutside => selected && (pending || session.can_clear().is_ok()),
        A::Cut => selected && (pending || session.can_change_alpha().is_ok()),
        A::FlipHorizontal | A::FlipVertical => {
            pending || (selected && session.can_change_alpha().is_ok())
        }
        A::Restyle => restyle::available(canvas),
        // Pixel mode draws with its pixel brushes alone.
        A::RegisterBrushTip => canvas.tip_source().is_some() && !session.pixel_mode(),
        A::Transform => !pending && session.can_change_alpha().is_ok(),
        A::FreeTransform => {
            (pending && session.pending().is_some_and(|p| !p.is_free()))
                || (!pending && session.can_change_alpha().is_ok())
        }
        // Enter also places text or closes an active polyline selection.
        A::ApplyTransform => {
            pending
                || session.placed_text().is_some()
                || canvas.sizing().is_some()
                || (canvas.tool() == Tool::Select
                    && session.lasso().is_some_and(|l| {
                        l.kind == ugu_session::ShapeKind::Polyline && l.points.len() >= 3
                    }))
        }
        A::CancelTransform => {
            pending || session.placed_text().is_some() || canvas.sizing().is_some()
        }
        // As 2.2.13: without the animation there is nothing to animate.
        A::Animate
        | A::ExportGif
        | A::ExportWebP
        | A::PreviousFrame
        | A::NextFrame
        | A::NextKey
        | A::PreviousKey
        | A::OnionSkin => canvas.animation_allowed(),
        A::NextTab | A::PreviousTab => canvas.tab_count() > 1,
        A::ToggleKey => canvas.animation_allowed() && can_toggle_key(canvas),
        A::NewCel => canvas.animation_allowed() && can_add_cel(canvas),
        // It wraps the current layer as a group does.
        A::AnimationFolder => canvas.animation_allowed() && can_make_animation_folder(canvas),
        // A drawing that moves keeps them on, so it can be seen why.
        A::AnimationTools => !animated(canvas),
        _ => true,
    }
}

/// Whether the drawing has keys or animation folders.
pub fn animated(canvas: &Canvas) -> bool {
    let (keys, folders) = canvas.session().document().is_animated();
    keys || folders
}

/// Turns the animation tools on for a drawing that has keys or folders,
/// and leaves the move tool when they are off. The saved onion skin
/// settings hold whether or not the bar that sets them is shown.
pub fn sync_animation_tools(canvas: &mut Canvas, layout: &mut Layout) {
    if !layout.animation_tools && animated(canvas) {
        layout.animation_tools = true;
    }
    if !layout.animation_tools && canvas.onion_skin() {
        canvas.set_onion_skin(false);
    }
    canvas.set_animation_tools(layout.animation_tools);
    canvas.set_onion_settings(layout.onion);
}

/// Whether there is a current layer: keys and folders take any.
fn has_layer(canvas: &Canvas) -> bool {
    let session = canvas.session();
    session.document().layer(session.current_layer()).is_some()
}

/// Whether the current layer can take or lose a key on this frame.
pub fn can_toggle_key(canvas: &Canvas) -> bool {
    let session = canvas.session();
    has_layer(canvas) && !session.document().locked(session.current_layer())
}

/// Whether the current layer can be wrapped in a new animation folder.
pub fn can_make_animation_folder(canvas: &Canvas) -> bool {
    has_layer(canvas)
        && layers::can(LayerAction::AddGroup, canvas)
        && canvas.session().pending().is_none()
}

/// Whether the current animation folder can take a new cel.
pub fn can_add_cel(canvas: &Canvas) -> bool {
    let session = canvas.session();
    session
        .folder()
        .is_some_and(|folder| !session.document().locked(folder))
}

/// Pen and Airbrush share the stroke engine but have distinct tool buttons.
pub(super) fn tool_selected(action: Action, canvas: &Canvas) -> bool {
    match action {
        A::Pen | A::Brush => {
            canvas.tool() == Tool::Pen
                && super::brushes::airbrush_group(canvas) == (action == A::Brush)
        }
        _ => tool(action) == Some(canvas.tool()),
    }
}

/// Whether a menu shows it as on, for those that turn something on.
fn checked(action: Action, canvas: &Canvas, layout: &Layout) -> Option<bool> {
    if tool(action).is_some() {
        return Some(tool_selected(action, canvas));
    }
    if let Some(panel) = panel(action) {
        return Some(is_open(layout, panel));
    }
    match action {
        A::Animate => Some(canvas.is_playing()),
        A::HidePanels => Some(layout.panels_hidden),
        A::OnionSkin => Some(canvas.onion_skin()),
        A::AnimationTools => Some(layout.animation_tools),
        A::Mirror => Some(canvas.is_mirrored()),
        A::Symmetry => Some(canvas.symmetry().on),
        A::PixelMode => Some(canvas.session().pixel_mode()),
        A::TransparentColor => Some(canvas.tools().transparent),
        A::ClipBelow => canvas
            .session()
            .document()
            .layer(canvas.session().current_layer())
            .map(|layer| layer.clip_to_below()),
        A::ShowLayer => canvas
            .session()
            .document()
            .layer(canvas.session().current_layer())
            .map(|layer| layer.visible),
        A::LayerColor => Some(
            matches!(canvas.session().document().layer(canvas.session().current_layer()).map(|l| &l.kind), Some(ugu_core::document::LayerKind::Paint(p)) if p.layer_color.is_some()),
        ),
        A::LockLayer => Some(layers::selection_locked(canvas)),
        A::MultipleReference => Some(canvas.tools().fill.reads != ugu_session::Reads::Current),
        A::ToggleLayerMask => canvas
            .session()
            .document()
            .layer(canvas.session().current_layer())
            .and_then(|l| l.mask.as_ref())
            .map(|m| m.enabled),
        _ => None,
    }
}

pub fn label(action: Action, canvas: &Canvas) -> &'static str {
    // As 2.2.13: without the animation, there is only the image.
    if action == A::Export && !canvas.animation_allowed() {
        return tr("file-export-image");
    }
    tr(action.label())
}

/// The canvas gestures are independent of the editable tool keys.
pub(super) fn shortcut_hint(action: Action) -> Option<&'static str> {
    Some(tr(match action {
        A::Hand => "shortcut-pan-gesture",
        A::Eyedropper => "shortcut-pick-gesture",
        A::RotateView => "shortcut-rotate-drag",
        A::TransparentColor => "shortcut-erase-brush",
        A::DeleteSelected => "shortcut-clear-selection",
        _ => return None,
    }))
}

fn tip(action: Action) -> Option<&'static str> {
    Some(tr(match action {
        A::Copy => "edit-copy-tip",
        A::Paste => "edit-paste-tip",
        A::OutlineSelection => "selection-border-tip",
        A::FillSelection => "edit-fill-selection-tip",
        A::Restyle => "restyle-selected-tip",
        A::TurnLeft => "view-turn-left-tip",
        A::TurnRight => "view-turn-right-tip",
        A::ResetTurn => "view-turn-reset-tip",
        A::Mirror => "view-mirror-tip",
        A::Symmetry => "view-symmetry-tip",
        A::PixelMode => "pixel-mode-tip",
        A::AnimationTools => "view-animation-tools-tip",
        _ => return None,
    }))
}

/// The glyph of the button that runs `action` in a bar, the rail or the
/// selection's buttons, one to each action: a glyph seen on two buttons
/// reads as either action.
pub fn glyph(action: Action) -> Option<Glyph> {
    Some(match action {
        A::AddLayer => Glyph::LayerAdd,
        A::AddGroup => Glyph::GroupAdd,
        A::MergeDown => Glyph::MergeDown,
        A::AddLayerMask => Glyph::LayerMask,
        A::DeleteLayer => Glyph::LayerTrash,
        A::Undo => Glyph::Undo,
        A::Redo => Glyph::Redo,
        A::TurnLeft => Glyph::TurnLeft,
        A::TurnRight => Glyph::TurnRight,
        A::ResetTurn => Glyph::Rotate,
        A::Mirror => Glyph::MirrorView,
        A::Fit => Glyph::FitView,
        A::Transform => Glyph::Scale,
        A::FlipHorizontal => Glyph::MirrorHorizontal,
        A::FlipVertical => Glyph::MirrorVertical,
        A::ApplyTransform => Glyph::Confirm,
        A::CancelTransform => Glyph::Cancel,
        A::Restyle => Glyph::Restyle,
        A::DeleteSelected => Glyph::ClearInside,
        A::ClearOutside => Glyph::ClearOutside,
        A::Deselect => Glyph::Deselect,
        A::InvertSelection => Glyph::InvertSelection,
        A::FillSelection => Glyph::FillSelection,
        A::Animate => Glyph::Play,
        A::AnimationBar => Glyph::HideBar,
        A::OnionSkin => Glyph::OnionSkin,
        A::ToggleKey => Glyph::Key,
        A::PreviousKey => Glyph::KeyPrevious,
        A::NextKey => Glyph::KeyNext,
        A::AnimationFolder => Glyph::AnimationFolder,
        A::NewCel => Glyph::NewCel,
        A::Pen => Glyph::Pen,
        A::Brush => Glyph::Airbrush,
        A::Blend => Glyph::Blend,
        A::Eraser => Glyph::Eraser,
        A::Select => Glyph::Lasso,
        A::Wand => Glyph::Wand,
        A::Fill => Glyph::Bucket,
        A::Gradient => Glyph::Gradient,
        A::Text => Glyph::Text,
        A::Shape => Glyph::Shape,
        A::SymmetryRuler => Glyph::Symmetry,
        A::MoveLayer => Glyph::MoveLayer,
        A::Eyedropper => Glyph::Eyedropper,
        _ => return None,
    })
}

/// `glyph(action)` for an action that has a button.
pub fn button_glyph(action: Action) -> Glyph {
    glyph(action).unwrap_or_else(|| panic!("{action:?} has no button glyph"))
}

/// Shows `entries` as menu items. Returns the one chosen.
pub fn items(
    ui: &mut egui::Ui,
    entries: &[Entry],
    canvas: &Canvas,
    panels: &Panels,
) -> Option<Action> {
    let mut chosen = None;
    let width = entries
        .iter()
        .filter_map(|entry| match *entry {
            Do(action) if shown(action, &panels.layout) => Some(crate::widgets::menu_item_width(
                ui,
                label(action, canvas),
                &panels.keys.text(action),
            )),
            _ => None,
        })
        .fold(crate::widgets::MENU_WIDTH, f32::max);
    for entry in entries {
        let &Do(action) = entry else {
            if !gap_shown(entries, entry, &panels.layout) {
                continue;
            }
            let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 9.0), egui::Sense::hover());
            ui.painter()
                .hline(rect.x_range(), rect.center().y, crate::widgets::rule());
            continue;
        };
        if !shown(action, &panels.layout) {
            continue;
        }
        let mut response = crate::widgets::menu_item(
            ui,
            width,
            label(action, canvas),
            &panels.keys.text(action),
            checked(action, canvas, &panels.layout),
            enabled(action, canvas, &panels.layout),
        );
        if matches!(
            action,
            A::Animate
                | A::ExportGif
                | A::ExportWebP
                | A::PreviousFrame
                | A::NextFrame
                | A::PreviousKey
                | A::NextKey
                | A::ToggleKey
                | A::NewCel
                | A::AnimationFolder
                | A::OnionSkin
        ) && !canvas.animation_allowed()
        {
            response = response.on_hover_text(tr("help-disabled"));
        } else if let Some(tip) = tip(action) {
            response = response.on_hover_text(tip);
        }
        if response.clicked() {
            chosen = Some(action);
            // egui closes a menu only on a pointer click, not on Space or
            // Enter.
            ui.close();
        }
    }
    chosen
}

/// Whether the gap `entry` of `entries` shows: not with nothing shown after
/// it before the next gap or the end.
fn gap_shown(entries: &[Entry], entry: &Entry, layout: &Layout) -> bool {
    let at = entries
        .iter()
        .position(|each| std::ptr::eq(each, entry))
        .expect("one of them");
    entries[at + 1..]
        .iter()
        .take_while(|each| matches!(each, Do(_)))
        .any(|each| matches!(each, Do(action) if shown(*action, layout)))
}

pub(super) fn choose_tool(
    action: Action,
    canvas: &mut Canvas,
    keys: &Keymap,
    presets: &mut super::brushes::Presets,
) {
    let tool = tool(action).expect("a tool action");
    if canvas.choose_tool(tool) && tool == Tool::Pen && !canvas.session().pixel_mode() {
        if action == A::Brush && keys.clip_studio() {
            canvas.tools_mut().recall_airbrush();
        } else {
            canvas.tools_mut().recall_preset(false, action == A::Pen);
        }
        presets.follow_brush();
    }
}

pub fn run(
    action: Action,
    canvas: &mut Canvas,
    files: &mut Files,
    clipboard: &mut Clipboard,
    panels: &mut Panels,
) {
    if tool(action).is_some() {
        choose_tool(action, canvas, &panels.keys, &mut panels.presets);
        return;
    }
    if let Some(layer) = layer_action(action) {
        layers::run(layer, canvas);
        return;
    }
    if let Some(panel) = panel(action) {
        toggle_panel(&mut panels.layout, panel, false);
        return;
    }
    let canvas_size = canvas.session().document().canvas;
    match action {
        A::New => files.request(files::Action::New, canvas),
        A::Open => files.request(files::Action::Open, canvas),
        A::Save => files.save(canvas),
        A::SaveAs => files.save_as(canvas),
        A::InsertImage => files.insert_image(canvas),
        A::Export => files.export_image(canvas),
        A::ExportPsd => files.export_psd(canvas),
        A::ExportGif => files.export_animation(canvas, Animation::Gif),
        A::ExportWebP => files.export_animation(canvas, Animation::WebP),
        A::ImportTools => files.import_tools(canvas),
        A::ExportTools => files.export_tools(canvas),
        A::CloseTab => files.request(files::Action::CloseTab, canvas),
        A::NextTab => {
            let _ = canvas.show_tab((canvas.tab_position() + 1) % canvas.tab_count());
        }
        A::PreviousTab => {
            let count = canvas.tab_count();
            let _ = canvas.show_tab((canvas.tab_position() + count - 1) % count);
        }
        A::Quit => files.request(files::Action::Close, canvas),
        A::Undo => report_bool("undo", canvas.edit(Session::undo)),
        A::Redo => report_bool("redo", canvas.edit(Session::redo)),
        A::Cut => clipboard.cut(canvas),
        A::Copy => clipboard.copy(canvas),
        A::Paste => clipboard.paste(canvas),
        A::ImageSize => {
            panels.resize = Some(resize::ImageSize::new(canvas_size));
        }
        A::CanvasSize => {
            canvas.begin_sizing();
        }
        A::FlipCanvasHorizontal => canvas.orient_canvas(ugu_core::ops::Orientation::FlipHorizontal),
        A::FlipCanvasVertical => canvas.orient_canvas(ugu_core::ops::Orientation::FlipVertical),
        A::RotateCanvasCw90 => canvas.orient_canvas(ugu_core::ops::Orientation::RotateCw90),
        A::RotateCanvasCcw90 => canvas.orient_canvas(ugu_core::ops::Orientation::RotateCcw90),
        A::RotateCanvas180 => canvas.orient_canvas(ugu_core::ops::Orientation::Rotate180),
        A::ToggleLayerMask => canvas.toggle_layer_mask(),
        A::InvertLayerMask => canvas.invert_layer_mask(),
        A::DeleteLayerMask => canvas.delete_layer_mask(),
        A::RegisterBrushTip => match canvas.register_brush_tip() {
            Ok(()) => panels.presets.follow_brush(),
            Err(error) => canvas.set_notice(crate::canvas::brush_tip::notice(&error)),
        },
        A::Background => background::open(canvas, panels),
        A::PixelMode => {
            let on = !canvas.session().pixel_mode();
            let result = canvas.edit(|session| session.set_pixel_mode(on));
            canvas.report(result);
        }
        A::SelectAll => {
            canvas.edit_settled(Session::select_all);
        }
        A::InvertSelection => {
            canvas.edit_settled(Session::invert_selection);
        }
        A::Reselect => {
            canvas.edit_settled(Session::reselect);
        }
        A::Deselect => {
            canvas.edit_settled(Session::deselect);
        }
        A::OutlineSelection => {
            panels.border = Some(ugu_core::selection::Border {
                position: ugu_core::selection::BorderPosition::Inside,
                width: 1,
                round: true,
            })
        }
        A::FillSelection => canvas.fill_selection(),
        A::Restyle => restyle::open(canvas, panels),
        A::DeleteSelected => canvas.delete_selected(),
        A::ClearOutside => canvas.selection_edit(ugu_session::Session::clear_outside),
        A::Transform => canvas.begin_transform(),
        A::FreeTransform => canvas.begin_free_transform(),
        A::MergeVisible => canvas.merge_visible(false),
        A::MergeVisibleNew => canvas.merge_visible(true),
        A::MergeSelected => canvas.merge_selected(),
        A::HidePanels => panels.layout.panels_hidden = !panels.layout.panels_hidden,
        A::FlipHorizontal => canvas.flip(true),
        A::FlipVertical => canvas.flip(false),
        A::ApplyTransform if canvas.sizing().is_some() => {
            let result = canvas.apply_sizing();
            canvas.report(result);
        }
        A::ApplyTransform => {
            if !canvas.commit_polyline() {
                canvas.apply_pending();
            }
        }
        A::CancelTransform if canvas.sizing().is_some() => canvas.cancel_sizing(),
        A::CancelTransform if canvas.session().placed_text().is_some() => canvas.cancel_text(),
        A::CancelTransform => canvas.cancel_transform(),
        A::Escape => {
            if panels.help.open && !canvas.dragging() {
                panels.help.open = false;
            } else {
                canvas.escape();
            }
        }
        // Held, not run: see `shortcuts`.
        A::LayerColor => panels.layers.toggle_color(canvas),
        A::ModifierSettings => panels.settings = Some(settings::Dialog::modifiers()),
        A::PickLayer | A::Hand | A::RotateView | A::ZoomView => {}
        A::ShortcutSettings => panels.settings = Some(settings::Dialog::shortcuts()),
        A::SelectAbove | A::SelectBelow => panels
            .layers
            .select_neighbor(canvas, action == A::SelectAbove),
        A::ClipBelow => layers::toggle_clip(canvas),
        A::LessOpacity | A::MoreOpacity => {
            let tool = canvas.tool();
            let settings = canvas.brushes_mut().get_mut(tool);
            let delta = if action == A::MoreOpacity { 10. } else { -10. };
            settings.opacity = ((settings.opacity * 100.).round() + delta).clamp(1., 100.) / 100.;
        }
        A::LessDensity | A::MoreDensity => {
            let delta = if action == A::MoreDensity { 10. } else { -10. };
            if canvas.tool() == Tool::Blend {
                let blend = &mut canvas.tools_mut().blend;
                blend.strength = ((blend.strength * 100.).round() + delta).clamp(1., 100.) / 100.;
            } else {
                let tool = canvas.tool();
                let settings = canvas.brushes_mut().get_mut(tool);
                let flow =
                    ((settings.preset.brush.flow * 100.).round() + delta).clamp(1., 100.) / 100.;
                settings.preset.brush.flow = flow;
            }
        }
        A::MultipleReference => canvas.toggle_reference(),
        A::PreviousTool | A::NextTool => {
            let tools = &panels.layout.tool_order;
            if let Some(i) = tools.iter().position(|&(a, _)| tool_selected(a, canvas)) {
                let step = if action == A::NextTool {
                    1
                } else {
                    tools.len() - 1
                };
                let mut next = (i + step) % tools.len();
                if canvas.session().pixel_mode() && tools[next].0 == A::Brush {
                    next = (next + step) % tools.len();
                }
                choose_tool(tools[next].0, canvas, &panels.keys, &mut panels.presets);
            }
        }
        A::Settings => panels.settings = Some(settings::Dialog::default()),
        A::Help => panels.help.open = true,
        A::CheckUpdates => files.check_for_updates(),
        A::About => panels.settings = Some(settings::Dialog::about()),
        A::ZoomIn => canvas.zoom_in_place(1.0),
        A::ZoomOut => canvas.zoom_in_place(-1.0),
        A::ActualPixels => canvas.zoom_to(1.0),
        A::ResetDisplay => {
            canvas.turn_to(0.0);
            canvas.set_mirrored(false);
            canvas.fit();
        }
        A::Fit => canvas.fit(),
        A::TurnLeft => canvas.turn_by(-TURN_STEP),
        A::TurnRight => canvas.turn_by(TURN_STEP),
        A::ResetTurn => canvas.turn_to(0.0),
        A::Mirror => canvas.set_mirrored(!canvas.is_mirrored()),
        A::Symmetry => {
            let symmetry = canvas.symmetry();
            canvas.set_symmetry(ugu_session::Symmetry {
                on: !symmetry.on,
                ..symmetry
            });
        }
        A::Animate => canvas.toggle_playback(),
        A::PreviousFrame => canvas.step_frame(-1),
        A::NextFrame => canvas.step_frame(1),
        A::PreviousKey => canvas.step_key(-1),
        A::NextKey => canvas.step_key(1),
        A::ToggleKey => canvas.toggle_key(),
        A::OnionSkin => canvas.set_onion_skin(!canvas.onion_skin()),
        A::AnimationFolder => {
            let result = canvas.edit(Session::make_animation_folder);
            canvas.report(result);
        }
        A::NewCel => {
            let result = canvas.edit(Session::new_cel);
            canvas.report(result);
        }
        A::SmallerBrush => canvas.step_brush_size(false),
        A::LargerBrush => canvas.step_brush_size(true),
        A::SwapColors => panels.color.swap(canvas),
        A::TransparentColor => {
            let tools = canvas.tools_mut();
            tools.transparent = !tools.transparent;
        }
        A::ResetLayout => panels.set_layout(Layout {
            animation_tools: panels.layout.animation_tools,
            tool_order: panels.layout.tool_order,
            single_column: panels.layout.single_column,
            onion: panels.layout.onion,
            color_field: panels.layout.color_field,
            ..Layout::default()
        }),
        A::AnimationTools => {
            panels.layout.animation_tools = !panels.layout.animation_tools;
            sync_animation_tools(canvas, &mut panels.layout);
        }
        A::Pen
        | A::Brush
        | A::Blend
        | A::Eraser
        | A::Select
        | A::Wand
        | A::Fill
        | A::Gradient
        | A::Text
        | A::Eyedropper
        | A::Shape
        | A::SymmetryRuler
        | A::MoveLayer
        | A::AnimationBar
        | A::ToolSettings
        | A::WobbleDock
        | A::ColorDock
        | A::ColorHistory
        | A::Layers
        | A::Navigator
        | A::UndoHistory
        | A::SubView
        | A::AddLayer
        | A::AddGroup
        | A::AddLayerMask
        | A::AddLayerMaskFromSelection
        | A::AddGradientMap
        | A::AddScreentone
        | A::AddHueSaturation
        | A::AddBrightnessContrast
        | A::AddLevelCorrection
        | A::AddToneCurve
        | A::AddColorBalance
        | A::AddGaussianBlur
        | A::Ungroup
        | A::DuplicateLayer
        | A::MergeDown
        | A::LayerUp
        | A::LayerDown
        | A::ShowLayer
        | A::LockLayer
        | A::DeleteLayer => unreachable!("handled above"),
    }
}

fn view_gesture(action: Action) -> Option<crate::input::Gesture> {
    use crate::input::Gesture;
    match action {
        A::PickLayer => Some(Gesture::Layer),
        A::Hand => Some(Gesture::Pan),
        A::RotateView => Some(Gesture::Turn),
        A::ZoomView => Some(Gesture::Zoom),
        _ => None,
    }
}

fn shortcuts_blocked(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused()
        || was_typing(ctx)
        || ctx.memory(|memory| memory.top_modal_layer().is_some())
        || egui::Popup::is_any_open(ctx)
}

/// Pointer messages run before the next UI frame. Account for queued key
/// changes without consuming the events or switching tools ahead of that frame.
pub fn pointer_view(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    panels: &Panels,
    pending: &[egui::Event],
) -> Option<crate::input::HeldView> {
    use crate::input::HeldView;
    if panels.dialog_open || panels.history.confirm_clear || shortcuts_blocked(ctx) {
        return None;
    }
    let (mut space, mut held) = ctx.input(|input| {
        let gesture = canvas.view_held(|key| input.key_down(key));
        (
            input.key_down(egui::Key::Space),
            canvas.view_key().zip(gesture),
        )
    });
    let mut down = None;
    for event in pending {
        if matches!(event, egui::Event::WindowFocused(false)) {
            space = false;
            held = None;
            down = Some(Default::default());
            continue;
        }
        let egui::Event::Key {
            key,
            pressed,
            repeat,
            modifiers,
            ..
        } = *event
        else {
            continue;
        };
        // egui-winit leaves repeat false until egui processes the frame.
        // Replay transitions in order so a release and new press still work.
        let down = down.get_or_insert_with(|| ctx.input(|input| input.keys_down.clone()));
        if pressed {
            if !down.insert(key) || repeat {
                continue;
            }
        } else {
            down.remove(&key);
        }
        if key == egui::Key::Space {
            space = pressed;
        } else if !pressed {
            if held.is_some_and(|(active, _)| active == key) {
                held = None;
            }
        } else if !(key == egui::Key::F2
            && modifiers.is_none()
            && super::layers::is_row_focused(ctx))
            && let Some(gesture) = panels
                .keys
                .action(Chord::new(modifiers, key))
                .and_then(view_gesture)
        {
            held = Some((key, gesture));
        }
    }
    if space {
        Some(HeldView::Space)
    } else {
        held.map(|(_, gesture)| HeldView::Key(gesture))
    }
}

/// Runs the actions whose keys were pressed in this frame's input, and those
/// of `typed`: the chords egui turns into clipboard events (Ctrl+C, X and V
/// and their Insert and Delete forms), seen before egui. Text fields and
/// dialogs keep their keys, Enter that commits a composition included.
pub fn shortcuts(
    ctx: &egui::Context,
    canvas: &mut Canvas,
    files: &mut Files,
    clipboard: &mut Clipboard,
    panels: &mut Panels,
    typed: &[Chord],
) {
    // egui can deliver a whole tap, or a release followed by a new
    // press, in one frame. All of them share the frame's timestamp.
    let now = std::time::Instant::now();
    for shortcut in take_shortcuts(ctx, &panels.keys, &panels.layout, typed, canvas) {
        let (chord, action) = match shortcut {
            Shortcut::Press(chord, action) => (chord, action),
            Shortcut::Release(key) | Shortcut::ClearHold(key) => {
                if canvas.view_key() == Some(key) {
                    canvas.clear_view_key();
                }
                if matches!(shortcut, Shortcut::Release(_)) {
                    canvas.release_tool_hold(key, now);
                } else {
                    canvas.drop_tool_hold(key);
                }
                continue;
            }
        };
        if files.asking() || panels.history.confirm_clear {
            continue;
        }
        // The IME test counts these.
        tracing::debug!("canvas {}", chord.text());
        if let Some(gesture) = view_gesture(action) {
            canvas.hold_view(chord.key, gesture);
            continue;
        }
        let action = if panels.keys.cycles_fill(chord) && canvas.tool() == Tool::Fill {
            A::Gradient
        } else if panels.keys.cycles_shape(chord) && canvas.tool() == Tool::Shape {
            A::SymmetryRuler
        } else {
            action
        };
        if let Some(panel) = panel(action) {
            toggle_panel(&mut panels.layout, panel, true);
            continue;
        }
        // In CSP, pressing `M` while already on Select cycles marquee shapes.
        if action == A::Select && canvas.tool() == Tool::Select {
            use ugu_session::ShapeKind;
            let shape = &mut canvas.tools_mut().selection_shape;
            *shape = match *shape {
                ShapeKind::Freehand => ShapeKind::Rectangle,
                ShapeKind::Rectangle => ShapeKind::Ellipse,
                ShapeKind::Ellipse => ShapeKind::Polyline,
                ShapeKind::Polyline | ShapeKind::Pen | ShapeKind::Erase => ShapeKind::Freehand,
            };
            canvas.cancel_selection();
            continue;
        }
        // Record plain single-key tool presses for CSP temporary tool hold.
        let prev_tool = canvas.tool();
        // P and B change the pen even when the previous tool was the eraser
        // or a tool without a brush. Shapes share that pen.
        let prev_pen = canvas.brushes().pen.preset;
        let is_tool_switch = !(chord.ctrl || chord.alt || chord.shift) && tool(action).is_some();
        run(action, canvas, files, clipboard, panels);
        if is_tool_switch {
            let changed_pen = canvas.brushes().pen.preset != prev_pen;
            if canvas.tool() != prev_tool || changed_pen {
                canvas.begin_tool_hold(chord.key, prev_tool, changed_pen.then_some(prev_pen), now);
            }
        }
    }

    // Arrow keys nudge the current layer by 1px (Shift = 10px) in still-image
    // Move tool mode when no text field, modal, menu, or focused widget holds focus.
    if !files.asking()
        && !panels.history.confirm_clear
        && canvas.tool() == Tool::Move
        && !canvas.moves_with_keys()
        && canvas.session().pending().is_none()
        && !ctx.text_edit_focused()
        && !was_typing(ctx)
        && ctx.memory(|m| m.top_modal_layer().is_none() && m.focused().is_none())
        && !egui::Popup::is_any_open(ctx)
    {
        let mut nudge = [0.0_f64; 2];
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
                if modifiers.ctrl || modifiers.alt || modifiers.mac_cmd || modifiers.command {
                    return true;
                }
                let step = if modifiers.shift { 10.0 } else { 1.0 };
                match key {
                    egui::Key::ArrowLeft => nudge[0] -= step,
                    egui::Key::ArrowRight => nudge[0] += step,
                    egui::Key::ArrowUp => nudge[1] -= step,
                    egui::Key::ArrowDown => nudge[1] += step,
                    _ => return true,
                }
                false
            });
        });
        if nudge != [0.0, 0.0] {
            canvas.nudge_layer(nudge[0], nudge[1]);
        }
    }
}

/// Whether `action`'s Enter belongs to the focused control: the canvas size
/// bar's buttons and fields, which are not in a dialog. A pending transform
/// keeps Enter, as in 2.2.13.
fn presses_focused(focused: bool, action: Action, canvas: &Canvas) -> bool {
    focused && action == A::ApplyTransform && canvas.sizing().is_some()
}

enum Shortcut {
    Press(Chord, Action),
    Release(egui::Key),
    ClearHold(egui::Key),
}

/// Only stepping and navigation actions repeat while a key is held down.
fn repeatable(action: Action) -> bool {
    matches!(
        action,
        A::Undo
            | A::Redo
            | A::SmallerBrush
            | A::LargerBrush
            | A::LessOpacity
            | A::MoreOpacity
            | A::LessDensity
            | A::MoreDensity
            | A::ZoomIn
            | A::ZoomOut
            | A::TurnLeft
            | A::TurnRight
            | A::PreviousFrame
            | A::NextFrame
            | A::PreviousKey
            | A::NextKey
            | A::NextTab
            | A::PreviousTab
            | A::LayerUp
            | A::LayerDown
            | A::SelectAbove
            | A::SelectBelow
            | A::PreviousTool
            | A::NextTool
    )
}

/// Takes the keys of actions that can run out of this frame's input, unless
/// a text field, a dialog or an open menu has the keyboard. The key of one
/// that cannot run is left to the focused control, as 2.2.13's disabled
/// actions leave theirs: Enter, which applies a transform, presses a button.
fn take_shortcuts(
    ctx: &egui::Context,
    keys: &Keymap,
    layout: &Layout,
    typed: &[Chord],
    canvas: &Canvas,
) -> Vec<Shortcut> {
    // Not `egui_wants_keyboard_input`, which also holds for a focused row or
    // button and would leave the shortcuts dead after clicking a layer. An
    // open menu closes on Escape, which would otherwise be the canvas's.
    let blocked = shortcuts_blocked(ctx);
    // A whole chord can arrive within one frame, so each key is matched with
    // the modifiers it was pressed with, not the frame's last state.
    let focused = ctx.memory(|memory| memory.focused().is_some());
    let canvas_tab = !blocked
        && !focused
        && keys.canvas_tab()
        && ctx.pointer_hover_pos().is_some_and(|p| {
            let scale = ctx.pixels_per_point();
            canvas.contains([f64::from(p.x * scale), f64::from(p.y * scale)])
                && ctx
                    .layer_id_at(p)
                    .is_none_or(|l| l.order == egui::Order::Background)
        });
    let mut consumed_tab = false;
    let renaming_row_focused = super::layers::is_row_focused(ctx);
    let mut shortcuts = Vec::new();
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let &egui::Event::Key {
                key,
                pressed,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            if !pressed {
                shortcuts.push(if blocked {
                    Shortcut::ClearHold(key)
                } else {
                    Shortcut::Release(key)
                });
                return true;
            }
            if blocked {
                return true;
            }
            let chord = Chord::new(modifiers, key);
            if canvas_tab && key == egui::Key::Tab && modifiers.is_none() {
                if !matches!(event, egui::Event::Key { repeat: true, .. }) {
                    shortcuts.push(Shortcut::Press(chord, A::HidePanels));
                }
                consumed_tab = true;
                return false;
            }
            // F2 renames the focused layer row even when a keyset aliases F2
            // to Cut (Clip Studio Paint).
            if renaming_row_focused && chord == Chord::new(egui::Modifiers::NONE, egui::Key::F2) {
                return true;
            }
            // A drag often holds a modifier of its own (Alt to size the
            // brush), and Esc pressed with it still ends the drag.
            let ends_drag =
                canvas.dragging() && keys.key(A::Escape).is_some_and(|escape| escape.key == key);
            let Some(action) = (if ends_drag {
                Some(A::Escape)
            } else {
                keys.action(chord)
            })
            .filter(|&action| enabled(action, canvas, layout))
            .filter(|&action| !presses_focused(focused, action, canvas)) else {
                return true;
            };
            let is_repeat = matches!(event, egui::Event::Key { repeat: true, .. });
            if !is_repeat || repeatable(action) {
                shortcuts.push(Shortcut::Press(chord, action));
            }
            false
        });
    });
    if consumed_tab {
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }
    if blocked {
        return shortcuts;
    }
    shortcuts.extend(typed.iter().filter_map(|&chord| {
        let action = keys
            .action(chord)
            .filter(|&action| enabled(action, canvas, layout))?;
        Some(Shortcut::Press(chord, action))
    }));
    shortcuts
}

fn typing_id() -> egui::Id {
    egui::Id::new("text field focused")
}

/// Keeps whether a text field has the focus at the end of a frame.
pub fn end_frame(ctx: &egui::Context) {
    let typing = ctx.text_edit_focused();
    ctx.data_mut(|data| data.insert_temp(typing_id(), typing));
}

/// Whether a text field had the focus before this frame: Escape takes it
/// away before the frame's widgets, and was the canvas's too.
fn was_typing(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp(typing_id())).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn the_system_menu_titles_lose_the_windows_access_letter() {
        assert_eq!(super::without_access_key("파일(F)"), "파일");
        assert_eq!(super::without_access_key("File"), "File");
        assert_eq!(super::without_access_key("Zoom (100%)"), "Zoom (100%)");
    }

    #[test]
    fn a_menu_closes_a_panel_open_behind_a_tab_and_a_key_brings_it_forward() {
        let mut layout = Layout::default();
        let panel = Panel::ColorHistory;
        assert!(layout.is_open(panel) && !layout.is_visible(panel));
        assert_eq!(
            checked(
                A::ColorHistory,
                &Canvas::new(ugu_core::document::Document::new([8, 8]), |_| {}),
                &layout
            ),
            Some(true)
        );
        toggle_panel(&mut layout, Some(panel), false);
        assert!(!layout.is_open(panel));

        let mut layout = Layout::default();
        toggle_panel(&mut layout, Some(panel), true);
        assert!(layout.is_visible(panel));
        toggle_panel(&mut layout, Some(panel), true);
        assert!(!layout.is_open(panel));
    }

    #[test]
    fn no_two_actions_show_the_same_glyph() {
        let mut seen = std::collections::HashMap::new();
        for &action in Action::ALL {
            if let Some(glyph) = glyph(action)
                && let Some(other) = seen.insert(glyph, action)
            {
                panic!("{action:?} and {other:?} both show {glyph:?}");
            }
        }
        assert!(
            seen.len() > 20,
            "the bars, the rail and the selection's buttons"
        );
    }

    #[test]
    fn layer_lock_treats_a_mixed_selection_as_unlocked() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let first = canvas.session().current_layer();
        layers::run(LayerAction::Lock, &mut canvas);
        canvas.edit(Session::add_layer).unwrap();
        let second = canvas.session().current_layer();
        canvas
            .edit(|s| s.select_layer_range(first, &[first, second]))
            .unwrap();
        assert_eq!(canvas.session().current_layer(), first);
        let locks =
            |c: &Canvas| [first, second].map(|id| c.session().document().layer(id).unwrap().locked);
        let marked = |c: &Canvas| checked(A::LockLayer, c, &Layout::default());
        assert_eq!(locks(&canvas), [true, false]);
        assert_eq!(marked(&canvas), Some(false));
        layers::run(LayerAction::Lock, &mut canvas);
        assert_eq!(locks(&canvas), [true, true]);
        assert_eq!(marked(&canvas), Some(true));
        layers::run(LayerAction::Lock, &mut canvas);
        assert_eq!(locks(&canvas), [false, false]);
        assert_eq!(marked(&canvas), Some(false));
        canvas.edit(|s| s.undo()).unwrap();
        assert_eq!(locks(&canvas), [true, true]);
        canvas.edit(|s| s.undo()).unwrap();
        assert_eq!(locks(&canvas), [true, false]);
    }

    #[test]
    fn adding_a_key_or_cel_is_off_on_a_locked_layer() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let layout = Layout {
            animation_tools: true,
            ..Layout::default()
        };
        let first = canvas.session().current_layer();
        canvas.edit(Session::make_animation_folder).unwrap();
        let folder = canvas.session().folder().unwrap();
        assert!(enabled(A::ToggleKey, &canvas, &layout));
        assert!(enabled(A::NewCel, &canvas, &layout));
        let lock = |canvas: &mut Canvas, id, locked| {
            canvas
                .edit(|session| session.update_layer(id, "Lock", |layer| layer.locked = locked))
                .unwrap();
        };
        lock(&mut canvas, folder, true);
        assert!(!enabled(A::ToggleKey, &canvas, &layout));
        assert!(!enabled(A::NewCel, &canvas, &layout));
        // The cel locked alone still lets the folder take a new one.
        lock(&mut canvas, folder, false);
        lock(&mut canvas, first, true);
        assert!(!enabled(A::ToggleKey, &canvas, &layout));
        assert!(enabled(A::NewCel, &canvas, &layout));
    }

    #[test]
    fn disabled_animation_blocks_stepping_but_can_hide_the_bar() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        canvas.allow_animation(false);
        let layout = Layout {
            animation_tools: true,
            ..Layout::default()
        };
        for a in [
            A::PreviousFrame,
            A::NextFrame,
            A::NextKey,
            A::PreviousKey,
            A::ToggleKey,
            A::AnimationFolder,
            A::OnionSkin,
        ] {
            assert!(!enabled(a, &canvas, &layout), "{a:?}");
        }
        assert!(enabled(A::AnimationBar, &canvas, &layout));
        canvas.edit(Session::make_animation_folder).unwrap();
        assert!(!enabled(A::NewCel, &canvas, &layout));
        canvas.allow_animation(true);
        for a in [A::ToggleKey, A::OnionSkin, A::NewCel] {
            assert!(enabled(a, &canvas, &layout), "{a:?}");
        }
    }

    #[test]
    fn resizing_can_be_cancelled_from_the_menu() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        canvas.begin_sizing();
        assert!(enabled(A::CancelTransform, &canvas, &Layout::default()));
    }

    #[test]
    fn the_animation_tools_show_when_on_or_when_the_drawing_moves() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let mut layout = Layout::default();
        assert!(!layout.animation_tools);
        for action in [A::ToggleKey, A::NewCel, A::OnionSkin, A::NextKey] {
            assert!(!shown(action, &layout));
            assert!(!enabled(action, &canvas, &layout), "{action:?} by its key");
        }
        assert!(shown(A::MoveLayer, &layout));
        assert!(enabled(A::MoveLayer, &canvas, &layout));
        assert!(enabled(A::Animate, &canvas, &layout));
        assert!(enabled(A::NextFrame, &canvas, &layout));
        // MoveLayer stays chosen when animation tools turn off (still-image mode).
        layout.animation_tools = true;
        canvas.choose_tool(Tool::Move);
        canvas.set_onion_skin(true);
        layout.animation_tools = false;
        sync_animation_tools(&mut canvas, &mut layout);
        assert_eq!(canvas.tool(), Tool::Move);
        assert!(!canvas.onion_skin());
        // A drawing with a key turns them on, and keeps them on.
        canvas.toggle_key();
        sync_animation_tools(&mut canvas, &mut layout);
        assert!(layout.animation_tools);
        assert!(!enabled(A::AnimationTools, &canvas, &layout));
        // Saved onion settings hold with the animation bar hidden.
        layout.animation_bar = false;
        layout.onion = crate::canvas::OnionSettings {
            before: 3,
            after: 2,
            opacity: 55,
        };
        sync_animation_tools(&mut canvas, &mut layout);
        assert_eq!(canvas.onion_settings(), layout.onion);
    }

    #[test]
    fn every_shortcut_is_listed_once() {
        let mut grouped: Vec<_> = shortcut_groups().flat_map(|(_, group)| group).collect();
        grouped.sort_unstable();
        assert_eq!(grouped, A::ALL);
        assert_ne!(tr(A::Mirror.label()), tr(A::FlipCanvasHorizontal.label()));
        assert_ne!(tr(A::Symmetry.label()), tr(A::SymmetryRuler.label()));
    }

    #[test]
    fn the_menus_hold_every_action_but_escape_once() {
        let mut held: Vec<Action> = MENUS
            .iter()
            .flat_map(|(_, _, entries)| entries.iter())
            .filter_map(|entry| match entry {
                Do(action) => Some(*action),
                Gap => None,
            })
            .collect();
        let count = held.len();
        held.sort_unstable();
        held.dedup();
        assert_eq!(held.len(), count, "an action is in the menus twice");
        let missing: Vec<&Action> = Action::ALL
            .iter()
            .filter(|action| !held.contains(action))
            .collect();
        // Escape is the canvas's, as 2.2.13's escapeCanvasAction, and the
        // hand works only while its key is held.
        assert_eq!(
            missing,
            [
                &A::Escape,
                &A::PickLayer,
                &A::RotateView,
                &A::ZoomView,
                &A::Hand
            ]
        );
    }

    fn pressed_action(shortcut: Shortcut) -> Option<Action> {
        match shortcut {
            Shortcut::Press(_, action) => Some(action),
            Shortcut::Release(_) | Shortcut::ClearHold(_) => None,
        }
    }

    /// One frame with `keys` pressed, a text field focused or not, and what
    /// the shortcuts took from it.
    fn frame(
        ctx: &egui::Context,
        canvas: &Canvas,
        keys: &[(egui::Modifiers, egui::Key)],
        typed: &[Chord],
        focus_text: bool,
    ) -> Vec<Action> {
        let mut input = egui::RawInput::default();
        for &(modifiers, key) in keys {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            });
        }
        let mut taken = Vec::new();
        let mut output = ctx.run_ui(input, |ui| {
            taken = take_shortcuts(
                ui.ctx(),
                &Keymap::default(),
                &Layout::default(),
                typed,
                canvas,
            )
            .into_iter()
            .filter_map(pressed_action)
            .collect();
            let mut text = String::new();
            let field = ui.text_edit_singleline(&mut text);
            if focus_text {
                field.request_focus();
            } else {
                field.surrender_focus();
            }
        });
        // No renderer takes the font atlas.
        output.textures_delta.clear();
        taken
    }

    /// A canvas whose selection is being transformed, so the keys below
    /// can all run.
    fn transforming() -> Canvas {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        canvas.edit(Session::select_all).unwrap();
        canvas.begin_transform();
        canvas
    }

    #[test]
    fn escape_ends_a_drag_whatever_modifiers_the_drag_holds() {
        use crate::input::{CanvasInput, Gesture};
        use ugu_platform::clock::Ticks;
        use ugu_platform::pointer::{Buttons, PointerKind, PointerSample};
        let ctx = egui::Context::default();
        let alt_escape = [(egui::Modifiers::ALT, egui::Key::Escape)];
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        assert!(frame(&ctx, &canvas, &alt_escape, &[], false).is_empty());
        canvas.apply(CanvasInput::Begin(
            Gesture::BrushSize,
            PointerKind::Mouse,
            PointerSample {
                position: [60.0, 60.0],
                pressure: None,
                tilt: None,
                twist: None,
                buttons: Buttons::SECONDARY,
                in_contact: true,
                inverted: false,
                time: Ticks(0),
                frame_id: 0,
            },
        ));
        assert_eq!(frame(&ctx, &canvas, &alt_escape, &[], false), [A::Escape]);
    }

    #[test]
    fn a_text_field_keeps_the_keys() {
        let ctx = egui::Context::default();
        let canvas = transforming();
        let command = egui::Modifiers::COMMAND;
        let none = egui::Modifiers::NONE;
        let keys = [
            (command, egui::Key::Z),
            (none, egui::Key::Enter),
            (none, egui::Key::B),
        ];
        let copy = [Chord::new(command, egui::Key::C)];
        // Focus moves at the end of a frame.
        frame(&ctx, &canvas, &[], &[], true);
        assert_eq!(frame(&ctx, &canvas, &keys, &copy, true), []);
        frame(&ctx, &canvas, &[], &[], false);
        assert_eq!(
            frame(&ctx, &canvas, &keys, &copy, false),
            [A::Undo, A::ApplyTransform, A::Brush, A::Copy]
        );
        // Nor do they reach the canvas while a menu is open.
        egui::Popup::open_id(&ctx, egui::Id::new("menu"));
        assert_eq!(frame(&ctx, &canvas, &keys, &copy, false), []);
    }

    #[test]
    fn the_key_of_an_action_that_cannot_run_is_left() {
        let ctx = egui::Context::default();
        let canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let none = egui::Modifiers::NONE;
        let keys = [
            (egui::Modifiers::COMMAND, egui::Key::Z),
            (none, egui::Key::Enter),
            (none, egui::Key::Delete),
            (none, egui::Key::B),
        ];
        let copy = [Chord::new(egui::Modifiers::COMMAND, egui::Key::C)];
        let mut left = Vec::new();
        let mut taken = Vec::new();
        let mut input = egui::RawInput::default();
        for &(modifiers, key) in &keys {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            });
        }
        let mut output = ctx.run_ui(input, |ui| {
            taken = take_shortcuts(
                ui.ctx(),
                &Keymap::default(),
                &Layout::default(),
                &copy,
                &canvas,
            )
            .into_iter()
            .filter_map(pressed_action)
            .collect();
            left = ui.input(|input| {
                [
                    egui::Key::Z,
                    egui::Key::Enter,
                    egui::Key::Delete,
                    egui::Key::B,
                ]
                .into_iter()
                .filter(|&key| input.key_pressed(key))
                .collect::<Vec<_>>()
            });
        });
        output.textures_delta.clear();
        assert_eq!(taken, [A::Brush]);
        assert_eq!(left, [egui::Key::Z, egui::Key::Enter, egui::Key::Delete]);
    }
}
