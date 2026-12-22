// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Using the whole window from the keyboard alone (decisions.md M5-14), driven as the
//! render thread drives it, without a GPU.

use egui::accesskit::{Role, TreeUpdate};
use egui::{Event, Key, Modifiers, Popup, Pos2, RawInput, Rect, vec2};
use ugu_core::ops::Rgba8;
use ugu_session::Session;

use crate::canvas::Canvas;
use crate::clipboard::Clipboard;
use crate::files::Files;
use crate::i18n::tr;
use crate::settings::Store;

use super::{Panels, Parts};

const NONE: Modifiers = Modifiers::NONE;

struct Window {
    ctx: egui::Context,
    canvas: Canvas,
    files: Files,
    clipboard: Clipboard,
    settings: Store,
    panels: Panels,
    tree: Option<TreeUpdate>,
    /// The window's size in points.
    size: egui::Vec2,
}

impl Window {
    fn new() -> Self {
        let ctx = egui::Context::default();
        // For the names and roles of what has the focus.
        ctx.enable_accesskit();
        let mut window = Self {
            ctx,
            canvas: Canvas::new(Files::new_canvas(), |_| {}),
            files: Files::new(0, |_| {}),
            clipboard: Clipboard::new(|_| {}),
            settings: Store::open(None),
            panels: Panels::default(),
            tree: None,
            size: vec2(1600.0, 900.0),
        };
        window.frame(Vec::new());
        window.frame(Vec::new());
        window
    }

    fn frame(&mut self, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            events,
            focused: true,
            ..RawInput::default()
        };
        let Self {
            ctx,
            canvas,
            files,
            clipboard,
            settings,
            panels,
            ..
        } = self;
        let mut output = ctx.run_ui(input, |ui| {
            super::window(
                ui,
                Parts {
                    canvas,
                    files,
                    clipboard,
                    settings,
                    panels,
                    typed: &[],
                    warning: None,
                    diagnostics: None,
                    probe: None,
                },
            );
        });
        // No GPU takes the font atlas here.
        output.textures_delta.clear();
        if let Some(tree) = output.platform_output.accesskit_update.take() {
            self.tree = Some(tree);
        }
    }

    /// A key pressed and let go, then a frame for focus and popups to settle.
    fn key(&mut self, modifiers: Modifiers, key: Key) {
        let event = |pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        self.frame(vec![event(true), event(false)]);
        self.frame(Vec::new());
    }

    /// The name and role of what has the focus. A field named by a label
    /// next to it takes the label's text, as UI Automation names it.
    fn focus(&self) -> Option<(String, Role)> {
        let id = self.ctx.memory(|memory| memory.focused())?;
        let nodes = &self.tree.as_ref()?.nodes;
        let node = |id| {
            nodes
                .iter()
                .find(|(node, _)| *node == id)
                .map(|(_, node)| node)
        };
        let focused = node(id.accesskit_id())?;
        let label = focused.label().map(str::to_owned).or_else(|| {
            let by = node(*focused.labelled_by().first()?)?;
            by.label().or(by.value()).map(str::to_owned)
        });
        Some((label.unwrap_or_default(), focused.role()))
    }

    fn label(&self) -> String {
        self.focus().map(|(label, _)| label).unwrap_or_default()
    }

    /// Tabs until `found` holds for the focus.
    fn tab_to(&mut self, found: impl Fn(&str, Role) -> bool) {
        for _ in 0..200 {
            if let Some((label, role)) = self.focus()
                && found(&label, role)
            {
                return;
            }
            self.key(NONE, Key::Tab);
        }
        panic!("Tab did not reach it");
    }

    fn tab_to_label(&mut self, label: &str) {
        self.tab_to(|focused, _| focused.starts_with(label));
    }

    /// Presses the control whose name starts with `name` as a screen reader
    /// does, by its accessibility node.
    fn click_named(&mut self, name: &str) {
        self.press_named(name);
        self.frame(Vec::new());
    }

    fn press_named(&mut self, name: &str) {
        let (node, _) = self
            .tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label().is_some_and(|label| label.starts_with(name))
                    && node.supports_action(egui::accesskit::Action::Click)
            })
            .unwrap_or_else(|| panic!("no {name} to press"));
        let request = egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Click,
            target_tree: egui::accesskit::TreeId::ROOT,
            target_node: *node,
            data: None,
        };
        self.frame(vec![Event::AccessKitActionRequest(request)]);
    }

    fn popup(&self) -> bool {
        Popup::is_any_open(&self.ctx)
    }

    fn dialog(&self) -> bool {
        self.ctx.memory(|memory| memory.top_modal_layer().is_some())
    }
}

#[test]
fn tab_goes_round_every_control_and_each_has_a_name() {
    let mut window = Window::new();
    let mut walk = Vec::new();
    for _ in 0..200 {
        window.key(NONE, Key::Tab);
        let label = window.label();
        if walk.first() == Some(&label) {
            break;
        }
        walk.push(label);
    }
    assert_eq!(walk[0], tr("menu-file"));
    assert!(walk.len() < 200, "Tab does not come round");
    assert!(walk.iter().all(|label| !label.is_empty()), "{walk:?}");
    for label in [
        tr("menu-window"),
        tr("dock-width-left"),
        tr("dock-width-right"),
        tr("layer-add"),
        tr("motion-style"),
    ] {
        assert!(
            walk.iter().any(|walked| walked == label),
            "{label} in {walk:?}"
        );
    }
}

#[test]
fn layer_more_runs_a_command_and_closes_after_a_filter() {
    let mut window = Window::new();
    window.tab_to_label(tr("layer-more"));
    window.key(NONE, Key::Enter);
    assert!(window.popup());
    window.tab_to_label(tr("layer-duplicate"));
    window.key(NONE, Key::Enter);
    assert!(!window.popup());
    assert_eq!(window.canvas.session().document().layers.len(), 2);
    window.click_named(tr("layer-more"));
    window.click_named(tr("layer-add-filter"));
    window.click_named(tr("layer-add-gaussian-blur"));
    assert!(!window.popup());
    assert_eq!(window.canvas.session().document().layers.len(), 3);
    assert!(window.canvas.edit(Session::undo).unwrap());
    assert_eq!(window.canvas.session().document().layers.len(), 2);
}

#[test]
fn the_layer_bar_has_one_mask_button_that_uses_the_selection() {
    use ugu_core::selection::Combine;
    use ugu_session::{ShapeKind, Tools};
    let mut window = Window::new();
    let button_count = |window: &Window, label| {
        window
            .tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, node)| node.label() == Some(label) && node.role() == Role::Button)
            .count()
    };
    assert_eq!(button_count(&window, tr("layer-mask-add")), 1);
    window
        .canvas
        .edit(|session| {
            session.begin_selection(ShapeKind::Rectangle, [1., 2.], Combine::Replace);
            session.end_selection(&Tools::default(), [8., 9.])
        })
        .unwrap();
    window.frame(Vec::new());
    assert_eq!(button_count(&window, tr("layer-mask-add")), 0);
    assert_eq!(button_count(&window, tr("layer-mask-from-selection")), 1);
    window.click_named(tr("layer-mask-from-selection"));
    let session = window.canvas.session();
    assert!(session.editing_mask());
    let mask = session.document().layers[0].mask.as_ref().unwrap();
    assert!(!mask.reveal_all);
    let [ugu_core::ops::Op::Fill { coverage, .. }] = mask.ops[..] else {
        panic!("expected a mask filled from the selection");
    };
    assert_eq!(
        &session.document().store.masks[&coverage],
        session.selection().unwrap().mask()
    );
    assert!(window.canvas.edit(Session::undo).unwrap());
    assert!(window.canvas.session().document().layers[0].mask.is_none());
}

#[test]
fn tab_crosses_the_status_bar_left_to_right() {
    let mut window = Window::new();
    window.tab_to_label(tr("canvas-zoom"));
    let mut lefts = Vec::new();
    for _ in 0..8 {
        let id = window.ctx.memory(|memory| memory.focused()).unwrap();
        lefts.push(window.ctx.read_response(id).unwrap().rect.left());
        if window.label().starts_with(tr("fit")) {
            break;
        }
        window.key(NONE, Key::Tab);
    }
    assert!(window.label().starts_with(tr("fit")), "{}", window.label());
    assert!(lefts.is_sorted(), "{lefts:?}");
}

#[test]
fn tab_crosses_a_dialog_s_buttons_left_to_right() {
    let mut window = Window::new();
    window.key(Modifiers::ALT, Key::E);
    window.tab_to_label(tr("edit-background"));
    window.key(NONE, Key::Space);
    assert!(window.dialog());
    window.tab_to_label(tr("dialog-cancel"));
    let left = |window: &Window| {
        let id = window.ctx.memory(|memory| memory.focused()).unwrap();
        window.ctx.read_response(id).unwrap().rect.left()
    };
    let cancel = left(&window);
    window.key(NONE, Key::Tab);
    assert_eq!(
        window.label(),
        tr("dialog-ok"),
        "OK is next, to Cancel's right"
    );
    assert!(left(&window) > cancel);
}

#[test]
fn the_menus_open_from_the_keyboard() {
    let mut window = Window::new();
    window.key(NONE, Key::F10);
    assert_eq!(window.label(), tr("menu-file"));
    assert!(!window.popup());
    window.key(NONE, Key::F10);
    assert_eq!(window.label(), "", "F10 on a title leaves the menus");
    window.key(NONE, Key::F10);
    window.key(NONE, Key::ArrowDown);
    assert!(window.popup(), "Down opens the focused menu");
    window.key(NONE, Key::ArrowRight);
    assert_eq!(window.label(), tr("menu-edit"));
    assert!(window.popup(), "Right opens the next menu");
    window.key(NONE, Key::ArrowLeft);
    window.key(NONE, Key::ArrowLeft);
    assert_eq!(window.label(), tr("menu-help"), "Left goes round");
    window.key(NONE, Key::Escape);
    assert!(!window.popup());
    assert_eq!(window.label(), tr("menu-help"), "the focus comes back");

    window.key(Modifiers::ALT, Key::V);
    assert_eq!(window.label(), tr("menu-view"));
    assert!(window.popup());
    window.key(NONE, Key::Escape);
    // Enter presses a focused button while nothing waits to be applied.
    window.key(NONE, Key::Enter);
    assert!(window.popup(), "Enter opens the focused menu");
}

#[test]
fn a_dialog_from_a_menu_closes_on_escape_and_gives_the_focus_back() {
    let mut window = Window::new();
    window.key(Modifiers::ALT, Key::E);
    window.tab_to_label(tr("edit-settings"));
    window.key(NONE, Key::Space);
    assert!(window.dialog());
    assert!(!window.popup(), "the menu closes when an item is chosen");
    window.frame(Vec::new());
    assert_eq!(
        window.label(),
        tr("settings-general"),
        "the dialog takes the focus"
    );
    window.key(NONE, Key::Escape);
    // The dialog asked for the frame that shows it closed.
    assert!(window.ctx.has_requested_repaint());
    window.frame(Vec::new());
    assert!(!window.dialog());
    assert_eq!(window.label(), tr("menu-edit"));
}

#[test]
fn help_opens_beside_the_canvas_and_topics_are_reachable() {
    let mut window = Window::new();
    window.size = vec2(680.0, 600.0);
    window.key(NONE, Key::F1);
    window.frame(Vec::new());
    assert!(window.panels.help.open);
    assert!(!window.dialog());
    window.click_named(tr("help-next"));
    window.click_named(tr("help-prev"));
    window.click_named(tr("help-output"));
    let shown = window
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::new("help window")))
        .unwrap();
    assert!(shown.width() <= window.size.x, "{shown:?}");
}

#[test]
fn the_settings_fit_a_narrow_window() {
    let mut window = Window::new();
    window.size = vec2(640.0, 700.0);
    window.frame(Vec::new());
    window.key(Modifiers::COMMAND, Key::K);
    assert!(window.dialog());
    let shown = window
        .ctx
        .memory(|memory| memory.area_rect(egui::Id::new("settings dialog")))
        .expect("the settings dialog");
    assert!(shown.width() <= 640.0, "{shown:?}");
}

#[test]
fn restoring_the_default_settings_asks_first() {
    use crate::theme::Mode;
    let mut window = Window::new();
    window
        .settings
        .change(|settings| settings.theme = Mode::Light);
    window.key(Modifiers::COMMAND, Key::K);
    window.tab_to_label(tr("settings-restore-defaults"));
    window.key(NONE, Key::Space);
    assert_eq!(window.settings.get().theme, Mode::Light, "not before a yes");
    // Escape takes back the question, not the settings.
    window.key(NONE, Key::Escape);
    assert!(window.dialog(), "the settings stay open");
    assert_eq!(window.settings.get().theme, Mode::Light);
    window.tab_to_label(tr("settings-restore-defaults"));
    window.key(NONE, Key::Space);
    // The question takes the focus, on its own button of the same name.
    assert_eq!(window.label(), tr("settings-restore-defaults"));
    window.key(NONE, Key::Space);
    assert_eq!(window.settings.get().theme, Mode::default());
    assert!(window.dialog(), "the settings stay open");
}

#[test]
fn a_floating_panel_can_be_over_the_selection_bar() {
    let mut window = Window::new();
    window.canvas.edit(|session| session.select_all()).unwrap();
    window.frame(Vec::new());
    window.frame(Vec::new());
    let bar = window.ctx.memory(|memory| {
        memory
            .layer_ids()
            .find(|layer| layer.id == egui::Id::new("selection actions"))
    });
    // The order floating panels are in, so the one used last is on top.
    assert_eq!(bar.map(|layer| layer.order), Some(egui::Order::Middle));
}

#[test]
fn the_edit_menu_sets_a_transparent_background_as_one_step() {
    let mut window = Window::new();
    window.click_named(tr("menu-edit"));
    window.click_named(tr("edit-background"));
    assert!(window.dialog());
    let dialog = window.panels.background.as_mut().expect("the dialog");
    assert_eq!(dialog.color(), [255; 4], "it starts from the white paper");
    dialog.set_alpha(0.0);
    window.key(NONE, Key::Enter);
    assert!(window.panels.background.is_none());
    let session = window.canvas.session();
    assert_eq!(session.document().background, Rgba8([255, 255, 255, 0]));
    assert_eq!(session.undo_label(), Some("Canvas background"));
}

#[test]
fn speed_adjustment_switch_is_shared_between_pen_and_eraser() {
    let mut window = Window::new();
    assert!(!window.canvas.tools().stabilize_by_speed);
    window.click_named(tr("stabilization-speed"));
    assert!(window.canvas.tools().stabilize_by_speed);
    window.key(NONE, Key::E);
    window.frame(Vec::new());
    window.click_named(tr("stabilization-speed"));
    assert!(!window.canvas.tools().stabilize_by_speed);
}

#[test]
fn the_layer_brush_size_and_colour_keys_act() {
    let mut window = Window::new();
    let layers = |window: &Window| window.canvas.session().document().layers.len();
    let ctrl = Modifiers::COMMAND;
    window.key(ctrl | Modifiers::SHIFT, Key::N);
    assert_eq!(layers(&window), 2, "Ctrl+Shift+N adds a layer");
    window.key(ctrl, Key::J);
    assert_eq!(layers(&window), 3, "Ctrl+J duplicates it");
    window.key(ctrl, Key::E);
    assert_eq!(layers(&window), 2, "Ctrl+E merges it down");
    assert_eq!(window.canvas.notice(), None);
    assert_eq!(window.canvas.session().undo_label(), Some("Merge down"));

    let width = |window: &Window| window.canvas.brushes().pen.width;
    let before = width(&window);
    window.key(NONE, Key::CloseBracket);
    let larger = width(&window);
    assert!(larger > before, "{before} -> {larger}");
    window.key(NONE, Key::OpenBracket);
    assert_eq!(width(&window), before);

    let black = window.canvas.tools().color;
    window.key(NONE, Key::X);
    assert_eq!(
        window.canvas.tools().color,
        Rgba8([255; 4]),
        "white before any other"
    );
    window.key(NONE, Key::X);
    assert_eq!(window.canvas.tools().color, black);
}

#[test]
fn c_draws_with_the_transparent_colour_until_a_colour_is_chosen() {
    let mut window = Window::new();
    window.frame(Vec::new());
    window.key(NONE, Key::C);
    assert!(window.canvas.tools().transparent);
    window.key(NONE, Key::C);
    assert!(!window.canvas.tools().transparent);
    // Swapping colours chooses one.
    window.key(NONE, Key::C);
    window.key(NONE, Key::X);
    assert!(!window.canvas.tools().transparent);
    // The swatch in the colour panel turns it on and off.
    window.click_named(tr("color-transparent"));
    assert!(window.canvas.tools().transparent);
    window.click_named(tr("color-transparent"));
    assert!(!window.canvas.tools().transparent);
}

#[test]
fn x_swaps_with_the_sub_colour_while_the_colour_panel_is_closed() {
    let mut window = Window::new();
    window
        .panels
        .layout
        .set_open(crate::layout::Panel::Color, false);
    window.frame(Vec::new());
    let red = Rgba8([255, 0, 0, 255]);
    let blue = Rgba8([0, 0, 255, 255]);
    window.canvas.tools_mut().sub_color = red;
    window.canvas.tools_mut().color = blue;
    window.frame(Vec::new());
    window.key(NONE, Key::X);
    assert_eq!(window.canvas.tools().color, red);
    assert_eq!(window.canvas.tools().sub_color, blue);
}

#[test]
fn a_key_pressed_while_restoring_is_asked_about_is_no_shortcut() {
    use crate::shortcuts::Action;
    let mut window = Window::new();
    window.panels.settings = Some(super::settings::Dialog::capturing(Action::Fit));
    window.frame(Vec::new());
    window.click_named(tr("settings-restore-defaults"));
    assert!(window.dialog());
    window.key(NONE, Key::Q);
    assert_eq!(
        window.settings.get().shortcuts.key(Action::Fit),
        Action::Fit.default_key(crate::shortcuts::KeySet::Ugurugu)
    );
}

#[test]
fn a_menu_item_pressed_by_a_screen_reader_closes_the_menu() {
    let mut window = Window::new();
    window.click_named(tr("menu-edit"));
    assert!(window.popup());
    window.click_named(tr("edit-settings"));
    assert!(window.dialog());
    assert!(!window.popup(), "the menu closes when an item is chosen");
}

#[test]
fn image_wobble_options_are_local_to_the_layer() {
    use ugu_core::document::LayerKind;
    let mut window = Window::new();
    window.panels.wobble_layer = true;
    window.frame(Vec::new());
    let first = window.canvas.session().current_layer();
    window.click_named(tr("target-images"));
    window.click_named(tr("image-pin"));
    window.click_named(tr("target-strokes"));
    window.canvas.edit(ugu_session::Session::add_layer).unwrap();
    window.frame(Vec::new());
    window.click_named(tr("target-images"));
    let pinned = |window: &Window| {
        let session = window.canvas.session();
        let LayerKind::Paint(paint) = &session
            .document()
            .layer(session.current_layer())
            .unwrap()
            .kind
        else {
            unreachable!()
        };
        paint.wobble.unwrap().image.unwrap().pin_edges
    };
    assert!(pinned(&window));
    window.canvas.edit(|s| s.select_layer(first)).unwrap();
    window.frame(Vec::new());
    window.click_named(tr("target-images"));
    assert!(!pinned(&window));
}

#[test]
fn image_wobble_controls_keep_strength_and_keyboard_labels() {
    let mut window = Window::new();
    let d = window.canvas.session().document();
    let (frames, fps) = (d.frames, d.frames_per_second);
    window
        .canvas
        .edit(|s| s.set_animation(frames, fps, ugu_core::ops::Wobble::classic(1.25)))
        .unwrap();
    window.frame(Vec::new());
    window.click_named(tr("target-images"));
    let w = window.canvas.session().document().wobble;
    assert!(w.image.is_some());
    assert_eq!(w.amount, 1.25);
    window.click_named(tr("image-pin"));
    assert!(
        !window
            .canvas
            .session()
            .document()
            .wobble
            .image
            .unwrap()
            .pin_edges
    );
    window.click_named(tr("target-strokes"));
    assert!(window.canvas.session().document().wobble.image.is_none());
    window.click_named(tr("target-images"));
    assert!(
        !window
            .canvas
            .session()
            .document()
            .wobble
            .image
            .unwrap()
            .pin_edges
    );
    window.tab_to_label(tr("image-motion"));
    window.key(NONE, Key::Space);
    assert!(window.popup());
}

#[test]
fn a_list_chosen_from_the_keyboard_closes_and_keeps_the_focus() {
    let mut window = Window::new();
    let before = window.canvas.session().document().wobble.motion.style;
    window.tab_to_label(tr("motion-style"));
    window.key(NONE, Key::Space);
    assert!(window.popup());
    window.key(NONE, Key::ArrowDown);
    window.key(NONE, Key::ArrowDown);
    window.key(NONE, Key::Space);
    assert!(!window.popup());
    assert_ne!(
        window.canvas.session().document().wobble.motion.style,
        before
    );
    assert_eq!(window.label(), tr("motion-style"));
}

#[test]
fn arrows_widen_a_dock_area_from_its_edge() {
    let mut window = Window::new();
    window.tab_to_label(tr("dock-width-left"));
    window.key(NONE, Key::ArrowRight);
    let before = window.panels.layout.left.width;
    window.key(NONE, Key::ArrowRight);
    assert_eq!(window.panels.layout.left.width, before + 16.0);
    assert_eq!(window.label(), tr("dock-width-left"), "the focus stays");
    window.tab_to_label(tr("dock-width-right"));
    window.key(NONE, Key::ArrowLeft);
    let before = window.panels.layout.right.width;
    window.key(NONE, Key::ArrowRight);
    assert_eq!(window.panels.layout.right.width, before - 16.0);
}

#[test]
fn a_colour_can_be_typed() {
    let mut window = Window::new();
    window.tab_to(|_, role| role == Role::TextInput);
    window.key(Modifiers::COMMAND, Key::A);
    window.frame(vec![Event::Text("#8000FF00".to_owned())]);
    window.key(NONE, Key::Enter);
    assert_eq!(window.canvas.tools().color, Rgba8([0, 255, 0, 128]));
    // Escape leaves the colour.
    window.tab_to(|_, role| role == Role::TextInput);
    window.key(Modifiers::COMMAND, Key::A);
    window.frame(vec![Event::Text("#FFFF0000".to_owned())]);
    window.key(NONE, Key::Escape);
    assert_eq!(window.canvas.tools().color, Rgba8([0, 255, 0, 128]));
}

#[test]
fn unsaved_changes_are_answered_from_the_keyboard() {
    let mut window = Window::new();
    let _ = window.canvas.edit(Session::add_layer);
    window.key(Modifiers::COMMAND, Key::W);
    assert!(window.dialog());
    window.key(NONE, Key::Escape);
    assert!(!window.dialog());
    assert_eq!(window.canvas.session().document().layers.len(), 2);
    window.key(Modifiers::COMMAND, Key::W);
    // N is "Don't save", as in 2.2.13; the last tab closed leaves an empty
    // document.
    window.key(NONE, Key::N);
    window.frame(Vec::new());
    assert!(!window.dialog());
    assert_eq!(window.canvas.session().document().layers.len(), 1);
    assert!(window.canvas.is_pristine());
    // A new document asks only its size, and Enter takes it, in a tab
    // beside the empty one.
    window.key(Modifiers::COMMAND, Key::N);
    window.frame(Vec::new());
    assert_eq!(window.label(), tr("size-width"));
    window.key(NONE, Key::Enter);
    window.frame(Vec::new());
    assert!(!window.dialog());
    assert_eq!(window.canvas.tab_count(), 2);
}

#[test]
fn resetting_panels_keeps_tools_and_preferences() {
    use crate::shortcuts::Action;
    let mut w = Window::new();
    w.panels.layout.animation_tools = true;
    w.panels.layout.tool_order.swap(0, 1);
    w.panels.layout.onion.opacity = 21;
    w.panels.layout.panels_hidden = true;
    let before = w.panels.layout.clone();
    super::actions::run(
        Action::ResetLayout,
        &mut w.canvas,
        &mut w.files,
        &mut w.clipboard,
        &mut w.panels,
    );
    assert!(!w.panels.layout.panels_hidden);
    assert_eq!(w.panels.layout.tool_order, before.tool_order);
    assert_eq!(w.panels.layout.onion, before.onion);
    assert!(w.panels.layout.animation_tools);
}

#[test]
fn enter_chooses_a_layer_row() {
    let mut window = Window::new();
    let first = window.canvas.session().current_layer();
    let _ = window.canvas.edit(Session::add_layer);
    assert_ne!(window.canvas.session().current_layer(), first);
    let name = window
        .canvas
        .session()
        .document()
        .layer(first)
        .unwrap()
        .name
        .clone();
    window.tab_to_label(&name);
    window.key(NONE, Key::Enter);
    assert_eq!(window.canvas.session().current_layer(), first);
}

#[test]
fn a_new_document_s_size_is_chosen_from_the_keyboard() {
    let mut window = Window::new();
    window.key(Modifiers::COMMAND, Key::N);
    window.frame(Vec::new());
    assert!(window.dialog());
    assert_eq!(
        window.label(),
        tr("size-width"),
        "the width takes the focus"
    );
    window.tab_to_label("32 × 32");
    window.key(NONE, Key::Space);
    window.tab_to_label(tr("dialog-ok"));
    window.key(NONE, Key::Space);
    window.frame(Vec::new());
    assert!(!window.dialog());
    assert_eq!(window.canvas.session().document().canvas, [32, 32]);

    // Arrows change the field, and Enter in it takes the size.
    window.key(Modifiers::COMMAND, Key::N);
    window.frame(Vec::new());
    window.key(NONE, Key::ArrowDown);
    window.key(NONE, Key::ArrowDown);
    window.key(NONE, Key::Enter);
    window.frame(Vec::new());
    assert!(!window.dialog());
    assert_eq!(window.canvas.session().document().canvas, [30, 32]);
}

#[test]
fn control_tab_goes_through_the_tabs() {
    let mut window = Window::new();
    window
        .canvas
        .open_tab(ugu_core::document::Document::new([8, 8]), true)
        .unwrap();
    assert_eq!(window.canvas.tab_position(), 1);
    window.key(Modifiers::COMMAND, Key::Tab);
    assert_eq!(window.canvas.tab_position(), 0);
    window.key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Tab);
    assert_eq!(window.canvas.tab_position(), 1);
    window.key(Modifiers::COMMAND, Key::PageDown);
    assert_eq!(window.canvas.tab_position(), 0);
}

#[test]
fn each_tab_s_close_button_names_its_document() {
    let mut window = Window::new();
    window.canvas.file_mut().unsaved_name = Some("Cat".to_owned());
    window
        .canvas
        .open_tab(ugu_core::document::Document::new([8, 8]), true)
        .unwrap();
    window.canvas.file_mut().unsaved_name = Some("Dog".to_owned());
    window.frame(Vec::new());
    for name in ["Cat", "Dog"] {
        let close = super::tabs::close_name(name);
        assert!(close.contains(name));
        window.click_named(&close);
    }
    assert_eq!(window.canvas.tab_count(), 1);
}

#[test]
fn the_canvas_size_panel_lays_out_inside_the_window_and_enter_applies_it() {
    let mut window = Window::new();
    let before = window.canvas.session().document().canvas;
    window.click_named(tr("menu-edit"));
    window.click_named(tr("edit-canvas-size").trim_end_matches('…'));
    window.frame(Vec::new());
    assert!(window.canvas.sizing().is_some());
    // Esc leaves it, the menu starts it again.
    window.key(NONE, Key::Escape);
    assert!(window.canvas.sizing().is_none());
    window.click_named(tr("menu-edit"));
    window.click_named(tr("edit-canvas-size").trim_end_matches('…'));
    window.frame(Vec::new());
    let placed: Vec<_> = window
        .tree
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter(|(_, node)| {
            node.label()
                .is_some_and(|label| label == tr("dialog-ok") || label == tr("anchor-top-left"))
        })
        .map(|(_, node)| node.bounds().unwrap())
        .collect();
    assert_eq!(placed.len(), 2, "{placed:?}");
    for bounds in placed {
        let inside =
            bounds.x0 >= 0.0 && bounds.y0 >= 0.0 && bounds.x1 <= 1600.0 && bounds.y1 <= 900.0;
        assert!(inside, "{bounds:?}");
    }
    window
        .canvas
        .sizing_mut()
        .unwrap()
        .set_size([before[0] + 10, before[1]]);
    window.key(NONE, Key::Enter);
    assert!(window.canvas.sizing().is_none());
    assert_eq!(
        window.canvas.session().document().canvas,
        [before[0] + 10, before[1]]
    );
}

#[test]
fn a_frame_count_is_set_when_typing_ends_not_at_each_key() {
    let mut window = Window::new();
    let before = window.canvas.session().document().frames;
    let steps = window.canvas.session().undo_label().map(str::to_owned);
    window.tab_to_label(tr("frame-count"));
    for key in ["1", "0", "0"] {
        window.frame(vec![Event::Text(key.to_owned())]);
        assert_eq!(window.canvas.session().document().frames, before);
    }
    window.key(NONE, Key::Enter);
    assert_eq!(window.canvas.session().document().frames, 100);
    window.canvas.edit(|session| session.undo()).unwrap();
    assert_eq!(window.canvas.session().document().frames, before);
    assert_eq!(
        window.canvas.session().undo_label().map(str::to_owned),
        steps
    );
}

#[test]
fn legacy_ugurugu_shortcuts_act() {
    use crate::layout::Panel;
    use ugu_core::document::LayerKind;

    let mut window = Window::new();
    use crate::shortcuts::{KeySet, Keymap, Shortcuts};
    window.panels.keys = Keymap::new(&Shortcuts::in_set(KeySet::Ugurugu));
    let ctrl = Modifiers::COMMAND;

    // Group and ungroup (Ctrl+G, Ctrl+Shift+G).
    window.key(ctrl, Key::G);
    let group_id = window.canvas.session().document().layers[0].id;
    assert!(matches!(
        window.canvas.session().document().layers[0].kind,
        LayerKind::Group(_)
    ));
    window
        .canvas
        .edit_settled(|session| session.select_layer(group_id));
    window.key(ctrl | Modifiers::SHIFT, Key::G);
    assert!(matches!(
        window.canvas.session().document().layers[0].kind,
        LayerKind::Paint(_)
    ));

    // Move layer down/up (Ctrl+[, Ctrl+]), hide/show (H), and delete (Ctrl+Delete).
    window.key(ctrl | Modifiers::SHIFT, Key::N);
    let top = window.canvas.session().current_layer();
    let bottom = window.canvas.session().document().layers[0].id;
    assert_eq!(window.canvas.session().document().layers[1].id, top);
    window.key(ctrl, Key::OpenBracket);
    assert_eq!(window.canvas.session().document().layers[0].id, top);
    window.key(ctrl, Key::CloseBracket);
    assert_eq!(window.canvas.session().document().layers[1].id, top);

    let visible = |window: &Window| {
        window
            .canvas
            .session()
            .document()
            .layer(top)
            .unwrap()
            .visible
    };
    assert!(visible(&window));
    window.key(NONE, Key::H);
    assert!(!visible(&window));
    window.key(NONE, Key::H);
    assert!(visible(&window));

    window.key(ctrl, Key::Delete);
    assert_eq!(window.canvas.session().document().layers.len(), 1);
    assert_eq!(window.canvas.session().document().layers[0].id, bottom);

    // Canvas rotation reset (0) and symmetry toggle (Ctrl+2).
    window.key(NONE, Key::Equals);
    assert_ne!(window.canvas.angle(), 0.0);
    window.key(NONE, Key::Num0);
    assert_eq!(window.canvas.angle(), 0.0);

    assert!(!window.canvas.symmetry().on);
    window.key(ctrl, Key::Num2);
    assert!(window.canvas.symmetry().on);
    window.key(ctrl, Key::Num2);
    assert!(!window.canvas.symmetry().on);

    // Panel shortcuts (F3–F8): a visible panel closes on first press, while a
    // background tab (ColorHistory behind Color, Navigator behind Wobble)
    // comes to the front first and closes on the next press.
    for (key, panel) in [
        (Key::F3, Panel::Wobble),
        (Key::F4, Panel::ColorHistory),
        (Key::F5, Panel::ToolSettings),
        (Key::F6, Panel::Color),
        (Key::F7, Panel::Layers),
        (Key::F8, Panel::Navigator),
    ] {
        if window.panels.layout.is_visible(panel) {
            window.key(NONE, key);
            assert!(!window.panels.layout.is_visible(panel), "{panel:?}");
            window.key(NONE, key);
            assert!(window.panels.layout.is_visible(panel), "{panel:?}");
        } else {
            window.key(NONE, key);
            assert!(window.panels.layout.is_visible(panel), "{panel:?}");
            window.key(NONE, key);
            assert!(!window.panels.layout.is_visible(panel), "{panel:?}");
            window.key(NONE, key);
            assert!(window.panels.layout.is_visible(panel), "{panel:?}");
        }
    }

    // Pixel mode (Ctrl+Shift+P), background (Ctrl+Shift+B), image size
    // (Ctrl+Alt+I), canvas size (Ctrl+Alt+C), animation tools/folder/cel
    // (Ctrl+Shift+A, Ctrl+Alt+F, Ctrl+Alt+N), selection flip (Shift+H/V).
    assert!(!window.canvas.session().pixel_mode());
    window.key(ctrl | Modifiers::SHIFT, Key::P);
    assert!(window.canvas.session().pixel_mode());
    window.key(ctrl | Modifiers::SHIFT, Key::P);
    assert!(!window.canvas.session().pixel_mode());

    window.key(ctrl | Modifiers::SHIFT, Key::B);
    assert!(window.panels.background.is_some());
    window.key(NONE, Key::Escape);
    window.frame(Vec::new());
    assert!(window.panels.background.is_none());

    window.key(ctrl | Modifiers::ALT, Key::I);
    assert!(window.panels.resize.is_some());
    window.key(NONE, Key::Escape);
    window.frame(Vec::new());
    assert!(window.panels.resize.is_none());

    window.key(ctrl | Modifiers::SHIFT, Key::A);
    assert!(window.panels.layout.animation_tools);
    window.key(ctrl | Modifiers::ALT, Key::F);
    assert!(window.canvas.session().folder().is_some());
    let cels = |window: &Window| match &window.canvas.session().document().layers[0].kind {
        LayerKind::Group(group) => group.children.len(),
        LayerKind::Paint(_) | LayerKind::Filter(_) => 0,
    };
    let before_cels = cels(&window);
    window.key(ctrl | Modifiers::ALT, Key::N);
    assert_eq!(cels(&window), before_cels + 1);

    window.key(ctrl, Key::A);
    window.key(Modifiers::SHIFT, Key::H);
    assert!(window.canvas.session().pending().is_some());
    window.key(Modifiers::SHIFT, Key::V);
    assert!(window.canvas.session().pending().is_some());
    window.key(NONE, Key::Escape);
    assert!(window.canvas.session().pending().is_none());
}

#[test]
fn selection_launcher_buttons_follow_clip_studio_order() {
    let mut window = Window::new();
    window.canvas.edit(Session::select_all).unwrap();
    window.frame(Vec::new());
    let find_x = |window: &Window, label: &str| {
        let (_, node) = window
            .tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label() == Some(label) && node.supports_action(egui::accesskit::Action::Click)
            })
            .unwrap_or_else(|| panic!("selection launcher missing {label}"));
        node.bounds().unwrap().x0
    };
    let has_button = |window: &Window, label: &str| {
        window.tree.as_ref().unwrap().nodes.iter().any(|(_, node)| {
            node.label() == Some(label) && node.supports_action(egui::accesskit::Action::Click)
        })
    };

    let idle_expected = [
        tr("edit-deselect"),
        tr("selection-crop"),
        tr("edit-invert-selection"),
        tr("selection-expand"),
        tr("selection-shrink"),
        tr("delete-selected"),
        tr("selection-clear-outside"),
        tr("selection-cut-paste"),
        tr("selection-copy-paste"),
        tr("transform-selection"),
        tr("edit-fill-selection"),
        tr("selection-tone"),
        tr("selection-settings"),
    ];
    let lefts: Vec<f64> = idle_expected
        .iter()
        .map(|label| find_x(&window, label))
        .collect();
    assert!(
        lefts.windows(2).all(|pair| pair[0] < pair[1]),
        "selection launcher order: {idle_expected:?} at {lefts:?}"
    );

    // While transforming, Transform and Restyle hide and Apply/Cancel sit
    // beside the flip buttons before Fill.
    window.click_named(tr("transform-selection"));
    assert!(window.canvas.session().pending().is_some());
    assert!(!has_button(&window, tr("transform-selection")));
    assert!(!has_button(&window, tr("restyle-selected")));
    let pending_expected = [
        tr("edit-deselect"),
        tr("edit-invert-selection"),
        tr("delete-selected"),
        tr("transform-duplicate"),
        tr("flip-horizontal"),
        tr("flip-vertical"),
        tr("transform-apply"),
        tr("transform-cancel"),
        tr("edit-fill-selection"),
    ];
    let pending_lefts: Vec<f64> = pending_expected
        .iter()
        .map(|label| find_x(&window, label))
        .collect();
    assert!(
        pending_lefts.windows(2).all(|pair| pair[0] < pair[1]),
        "pending launcher order: {pending_expected:?} at {pending_lefts:?}"
    );

    // Filling from the launcher settles the pending transform and commits a fill.
    window.click_named(tr("edit-fill-selection"));
    assert!(window.canvas.session().pending().is_none());
    assert_eq!(window.canvas.session().undo_label(), Some("Fill"));

    // Inverting a full-canvas selection from the launcher clears the selection.
    window.click_named(tr("edit-invert-selection"));
    assert!(window.canvas.session().selection().is_none());

    // Deselecting from the launcher clears the selection.
    window.canvas.edit(Session::select_all).unwrap();
    window.frame(Vec::new());
    window.click_named(tr("edit-deselect"));
    assert!(window.canvas.session().selection().is_none());
}

#[test]
fn clip_studio_b_recalls_the_airbrush_after_spray_and_custom_brush() {
    use crate::shortcuts::{KeySet, Keymap, Shortcuts};
    use ugu_core::brush::find;
    use ugu_session::Tool;

    let mut w = Window::new();
    let preset = |name| *find(name).unwrap();
    let current = |w: &Window| w.canvas.brushes().pen.preset.id;
    w.canvas.choose_preset(Tool::Pen, preset("dust-spray"));
    w.key(NONE, Key::B);
    assert_eq!(current(&w), preset("soft-airbrush").id);
    w.canvas.choose_preset(Tool::Pen, preset("hard-airbrush"));
    w.canvas.brushes_mut().pen.width = 71.;
    let tip = ugu_io::import::from_rgba([1, 1], vec![0, 0, 0, 255], [8, 8]).unwrap();
    let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".into(), tip);
    let custom = mine.preset;
    w.canvas.tools_mut().mine.push(mine);
    w.canvas.choose_preset(Tool::Pen, custom);
    w.key(NONE, Key::P);
    w.key(NONE, Key::B);
    assert_eq!(current(&w), preset("hard-airbrush").id);
    assert_eq!(w.canvas.brushes().pen.width, 71.);

    w.panels.keys = Keymap::new(&Shortcuts::in_set(KeySet::Ugurugu));
    w.key(NONE, Key::B);
    assert_eq!(current(&w), custom.id);
}

fn plain_key(key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: NONE,
    }
}

fn hold_drawing_tool(w: &mut Window, key: Key) {
    use ugu_core::brush::Category;
    w.frame(vec![plain_key(key, true)]);
    assert_eq!(w.canvas.tool(), ugu_session::Tool::Pen);
    let expected = if w.canvas.session().pixel_mode() {
        Category::Pixel
    } else if key == Key::P {
        Category::Pen
    } else {
        Category::Airbrush
    };
    assert_eq!(w.canvas.brushes().pen.preset.category, expected);
    w.canvas.release_tool_hold(
        key,
        std::time::Instant::now() + std::time::Duration::from_secs(1),
    );
    w.frame(vec![plain_key(key, false)]);
}

#[test]
fn temporary_pen_and_airbrush_restore_the_outline_from_other_tools() {
    use ugu_session::Tool;
    for (key, name) in [(Key::B, "dust-spray"), (Key::P, "hard-airbrush")] {
        for from in [Key::E, Key::K, Key::G, Key::M, Key::J] {
            let mut w = Window::new();
            let original = *ugu_core::brush::find(name).unwrap();
            w.canvas.choose_preset(Tool::Pen, original);
            w.canvas.brushes_mut().pen.width = 49.;
            w.key(NONE, from);
            let was = w.canvas.tool();
            let eraser = w.canvas.brushes().eraser.preset;
            hold_drawing_tool(&mut w, key);
            assert_eq!(w.canvas.tool(), was);
            assert_eq!(w.canvas.brushes().eraser.preset, eraser);
            w.key(NONE, Key::U);
            assert_eq!(w.canvas.tool(), Tool::Shape);
            assert_eq!(w.canvas.brushes().pen.preset.id, original.id, "{was:?}");
            assert_eq!(w.canvas.brushes().pen.width, 49.);
        }
    }
}

#[test]
fn temporary_airbrush_keeps_custom_and_pixel_presets_from_eraser() {
    use ugu_session::Tool;
    let mut w = Window::new();
    let tip = ugu_io::import::from_rgba([1, 1], vec![0, 0, 0, 255], [8, 8]).unwrap();
    let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".into(), tip);
    let custom = mine.preset;
    w.canvas.tools_mut().mine.push(mine);
    for (pixel_mode, preset) in [
        (false, custom),
        (false, *ugu_core::brush::find("round-pixel-pencil").unwrap()),
        (true, *ugu_core::brush::find("pixel-pencil").unwrap()),
    ] {
        w.canvas.edit(|s| s.set_pixel_mode(pixel_mode)).unwrap();
        w.canvas.choose_preset(Tool::Pen, preset);
        w.key(NONE, Key::E);
        hold_drawing_tool(&mut w, Key::B);
        assert_eq!(w.canvas.tool(), Tool::Eraser);
        assert_eq!(w.canvas.brushes().pen.preset.id, preset.id);
    }
}

#[test]
fn temporary_airbrush_restores_the_shape_outline_brush() {
    use ugu_session::Tool;
    let mut w = Window::new();
    let spray = *ugu_core::brush::find("dust-spray").unwrap();
    w.canvas.choose_preset(Tool::Pen, spray);
    w.canvas.brushes_mut().pen.width = 49.;
    w.key(NONE, Key::U);
    assert_eq!(w.canvas.tool(), Tool::Shape);
    hold_drawing_tool(&mut w, Key::B);
    assert_eq!(w.canvas.tool(), Tool::Shape);
    assert_eq!(w.canvas.brushes().pen.preset.id, spray.id);
    assert_eq!(w.canvas.brushes().pen.width, 49.);
}

#[test]
fn temporary_airbrush_does_not_reset_the_fill_edge_setting() {
    use ugu_session::Tool;
    let mut w = Window::new();
    let pixel = *ugu_core::brush::find("round-pixel-pencil").unwrap();
    w.canvas.choose_preset(Tool::Pen, pixel);
    w.canvas.tools_mut().fill.antialias = true;
    w.key(NONE, Key::U);
    hold_drawing_tool(&mut w, Key::B);
    assert_eq!(w.canvas.brushes().pen.preset.id, pixel.id);
    assert!(w.canvas.tools().fill.antialias);
}

#[test]
fn remapped_airbrush_respects_temporary_holds_and_pixel_mode() {
    use crate::shortcuts::{Action, Chord, Keymap, Shortcuts};
    use ugu_core::brush::Category;
    let mut w = Window::new();
    let mut shortcuts = Shortcuts::default();
    shortcuts
        .assign(Action::Brush, Some(Chord::new(NONE, Key::O)))
        .unwrap();
    w.panels.keys = Keymap::new(&shortcuts);
    let brush = |w: &Window| w.canvas.brushes().pen.preset;
    let original = brush(&w);
    w.key(NONE, Key::B);
    assert_eq!(brush(&w), original);
    hold_drawing_tool(&mut w, Key::O);
    assert_eq!(brush(&w), original);
    w.canvas.edit(|s| s.set_pixel_mode(true)).unwrap();
    let pixel = brush(&w);
    assert_eq!(pixel.category, Category::Pixel);
    w.key(NONE, Key::O);
    assert_eq!(brush(&w), pixel);
    w.key(NONE, Key::Period);
    assert_eq!(w.canvas.tool(), ugu_session::Tool::Blend);
    w.key(NONE, Key::Comma);
    assert_eq!(brush(&w), pixel);
    w.canvas.edit(|s| s.set_pixel_mode(false)).unwrap();
    w.key(NONE, Key::O);
    assert_eq!(brush(&w).category, Category::Airbrush);
}

#[test]
fn pen_and_airbrush_have_separate_buttons_and_preset_lists() {
    use ugu_core::brush::Category;
    let mut w = Window::new();
    let check = |w: &Window, airbrush: bool| {
        let nodes = &w.tree.as_ref().unwrap().nodes;
        for (id, selected) in [("brush-pen", !airbrush), ("brush-airbrush", airbrush)] {
            let button = nodes
                .iter()
                .find(|(_, node)| node.role() == Role::Button && node.label() == Some(tr(id)))
                .unwrap_or_else(|| panic!("missing {id} button"));
            assert_eq!(button.1.toggled(), Some(selected.into()), "{id}");
        }
        for (id, visible) in [
            ("brush-pen", !airbrush),
            ("brush-marker", !airbrush),
            ("brush-pixel", !airbrush),
            ("ink-pen", !airbrush),
            ("brush-airbrush", airbrush),
            ("brush-spray", airbrush),
            ("brush-mine", airbrush),
            ("soft-airbrush", airbrush),
        ] {
            assert_eq!(
                nodes.iter().any(|(_, node)| {
                    node.role() == Role::RadioButton && node.label() == Some(tr(id))
                }),
                visible,
                "{id}"
            );
        }
    };
    check(&w, false);
    w.click_named(tr("brush-airbrush"));
    check(&w, true);
    w.click_named(tr("brush-pen"));
    check(&w, false);
    w.key(NONE, Key::B);
    check(&w, true);
    w.click_named(tr("brush-spray"));
    w.click_named(tr("dust-spray"));
    assert_eq!(w.canvas.brushes().pen.preset.category, Category::Spray);
    w.key(NONE, Key::B);
    check(&w, true);
    w.key(NONE, Key::P);
    check(&w, false);
}

#[test]
fn brush_shortcuts_leave_a_refused_transform_and_tool_intact() {
    use crate::shortcuts::Action;
    use ugu_core::document::{Document, LayerKind, limits};
    use ugu_core::ops::{Affine, Op};
    let mut window = Window::new();
    let mut doc = Document::new([8, 8]);
    let LayerKind::Paint(paint) = &mut doc.layers[0].kind else {
        unreachable!()
    };
    paint.ops = vec![
        Op::Crop {
            offset: [0, 0],
            size: [8, 8]
        };
        limits::OPERATIONS
    ];
    window.canvas.replace(doc, true);
    window.canvas.choose_tool(ugu_session::Tool::Select);
    window.canvas.edit(|s| {
        s.select_all().unwrap();
        s.begin_transform().unwrap();
        assert!(s.set_transform(Affine::translation(1., 0.)));
    });
    let before = window.canvas.tools().clone();
    for action in [Action::Brush, Action::Pen] {
        super::actions::run(
            action,
            &mut window.canvas,
            &mut window.files,
            &mut window.clipboard,
            &mut window.panels,
        );
        assert!(window.canvas.session().pending().is_some());
        assert_eq!(window.canvas.tools(), &before);
    }
}

#[test]
fn repeated_shortcuts_do_not_merge_another_layer() {
    let mut window = Window::new();
    window.canvas.edit(Session::add_layer).unwrap();
    window.canvas.edit(Session::add_layer).unwrap();
    let key = |pressed, repeat| Event::Key {
        key: Key::E,
        physical_key: None,
        pressed,
        repeat,
        modifiers: Modifiers::CTRL,
    };
    window.frame(vec![key(true, false)]);
    assert_eq!(window.canvas.session().document().layers.len(), 2);
    window.frame(vec![key(true, true)]);
    assert_eq!(window.canvas.session().document().layers.len(), 2);
    window.frame(vec![key(false, false)]);
    window.key(Modifiers::CTRL, Key::E);
    assert_eq!(window.canvas.session().document().layers.len(), 1);
}

#[test]
fn repeated_shortcuts_do_not_cycle_selection_again() {
    check_repeat(Key::M);
}

#[test]
fn repeated_shortcuts_do_not_swap_colors_again() {
    check_repeat(Key::X);
}

fn check_repeat(key: Key) {
    let mut window = Window::new();
    let event = |pressed, repeat| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers: NONE,
    };
    window.frame(vec![event(true, false)]);
    let state = |w: &Window| (w.canvas.tools().selection_shape, w.canvas.tools().color);
    let first = state(&window);
    window.frame(vec![event(true, true)]);
    assert_eq!(state(&window), first, "{key:?}");
    window.frame(vec![event(false, false)]);
    window.key(NONE, key);
    assert_ne!(state(&window), first, "{key:?}");
}

#[test]
fn default_drawing_keys_follow_clip_studio_and_cycle_tools() {
    use ugu_session::Tool;
    let mut window = Window::new();
    window.key(NONE, Key::M);
    assert_eq!(window.canvas.tool(), Tool::Select);
    window.key(NONE, Key::G);
    assert_eq!(window.canvas.tool(), Tool::Fill);
    window.key(NONE, Key::G);
    assert_eq!(window.canvas.tool(), Tool::Gradient);
    window.key(NONE, Key::G);
    assert_eq!(window.canvas.tool(), Tool::Fill);
    window.key(NONE, Key::Num0);
    assert_eq!(
        window.canvas.tools().fill.reads,
        ugu_session::Reads::Visible
    );
    window.key(NONE, Key::P);
    assert_eq!(window.canvas.tool(), Tool::Pen);
    window.key(Modifiers::CTRL, Key::OpenBracket);
    assert!(window.canvas.brushes().pen.opacity < 1.);
    window.key(NONE, Key::Period);
    assert_eq!(
        window.canvas.brushes().pen.preset.category,
        ugu_core::brush::Category::Airbrush
    );
    window.key(NONE, Key::Period);
    assert_eq!(window.canvas.tool(), Tool::Blend);
    window.key(NONE, Key::Period);
    assert_eq!(window.canvas.tool(), Tool::Eraser);
    window.key(NONE, Key::Comma);
    assert_eq!(window.canvas.tool(), Tool::Blend);
    window.key(NONE, Key::Comma);
    assert_eq!(
        window.canvas.brushes().pen.preset.category,
        ugu_core::brush::Category::Airbrush
    );
    window.key(NONE, Key::Comma);
    assert_eq!(window.canvas.tool(), Tool::Pen);
    window.panels.layout.tool_order.swap(1, 3);
    window.key(NONE, Key::Period);
    assert_eq!(window.canvas.tool(), Tool::Eraser);
    window.key(NONE, Key::Comma);
    assert_eq!(window.canvas.tool(), Tool::Pen);
}

#[test]
fn default_layer_keys_select_without_reordering_and_toggle_clipping() {
    let mut window = Window::new();
    let lower = window.canvas.session().current_layer();
    window.canvas.edit(|s| s.add_layer()).unwrap();
    let upper = window.canvas.session().current_layer();
    window.key(Modifiers::ALT, Key::OpenBracket);
    assert_eq!(window.canvas.session().current_layer(), lower);
    window.key(Modifiers::ALT, Key::CloseBracket);
    assert_eq!(window.canvas.session().current_layer(), upper);
    window.key(Modifiers::CTRL | Modifiers::ALT, Key::G);
    let doc = window.canvas.session().document();
    assert!(doc.layer(upper).unwrap().clip_to_below());
    assert_eq!(doc.layers[0].id, lower);
    window.key(Modifiers::CTRL | Modifiers::SHIFT | Modifiers::ALT, Key::K);
    assert!(window.panels.settings.is_some());
}

#[test]
fn a_released_view_key_does_not_return_with_a_command_chord() {
    let mut w = Window::new();
    w.canvas.edit(Session::select_all).unwrap();
    w.key(NONE, Key::D);
    // No pointer event between the release and the next key press.
    w.frame(vec![Event::Key {
        key: Key::D,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    }]);
    assert!(w.canvas.session().selection().is_none());
    assert_eq!(w.canvas.view_key(), None);
}

#[test]
fn a_view_key_released_in_a_dialog_also_ends_its_hold() {
    let mut w = Window::new();
    let h = |pressed| Event::Key {
        key: Key::H,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: NONE,
    };
    w.frame(vec![h(true)]);
    assert_eq!(w.canvas.view_key(), Some(Key::H));
    w.panels.history.confirm_clear = true;
    w.frame(Vec::new());
    assert!(w.dialog());
    w.frame(vec![h(false)]);
    assert_eq!(w.canvas.view_key(), None);
}

#[test]
fn pointer_sees_view_key_changes_before_the_next_ui_frame() {
    use crate::input::{Gesture, HeldView};
    use crate::shortcuts::{Action, Chord, Keymap, Shortcuts};
    let mut w = Window::new();
    let key = |key, pressed| Event::Key {
        key,
        pressed,
        physical_key: None,
        modifiers: NONE,
        repeat: false,
    };
    let view = |w: &mut Window, events: &[Event]| {
        super::pointer_view(&w.ctx, &mut w.canvas, &w.panels, events)
    };
    let turn = Some(HeldView::Key(Gesture::Turn));
    for (keycode, expected) in [(Key::Space, Some(HeldView::Space)), (Key::R, turn)] {
        let press = key(keycode, true);
        let release = key(keycode, false);
        assert_eq!(view(&mut w, std::slice::from_ref(&press)), expected);
        assert_eq!(
            view(&mut w, &[press.clone(), Event::WindowFocused(false)]),
            None
        );
        assert_eq!(view(&mut w, &[press.clone(), release.clone()]), None);
        w.frame(vec![press]);
        assert_eq!(view(&mut w, &[]), expected);
        assert_eq!(view(&mut w, std::slice::from_ref(&release)), None);
        w.frame(vec![release]);
        assert_eq!(view(&mut w, &[]), None);
    }
    let mut shortcuts = Shortcuts::default();
    shortcuts
        .assign(Action::RotateView, Some(Chord::new(NONE, Key::O)))
        .unwrap();
    w.panels.keys = Keymap::new(&shortcuts);
    assert_eq!(view(&mut w, &[key(Key::R, true)]), None);
    assert_eq!(view(&mut w, &[key(Key::O, true)]), turn);
    assert_eq!(
        view(&mut w, &[key(Key::Space, true), key(Key::O, true)]),
        Some(HeldView::Space)
    );
    w.panels.dialog_open = true;
    assert_eq!(view(&mut w, &[key(Key::O, true)]), None);
}

#[test]
fn clip_studio_keys_hold_the_hand_and_choose_its_tools() {
    use crate::shortcuts::{KeySet, Keymap, Shortcuts};
    use ugu_session::Tool;

    let mut window = Window::new();
    window.panels.keys = Keymap::new(&Shortcuts::in_set(KeySet::ClipStudio));
    let layer = window.canvas.session().current_layer();
    let visible = |window: &Window| {
        window
            .canvas
            .session()
            .document()
            .layer(layer)
            .unwrap()
            .visible
    };
    let held = |window: &mut Window| {
        let ctx = window.ctx.clone();
        ctx.input(|input| window.canvas.view_held(|key| input.key_down(key)).is_some())
    };
    let h = |pressed| Event::Key {
        key: Key::H,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: NONE,
    };

    // H pans while held, as Space does, and no longer shows or hides.
    window.frame(vec![h(true)]);
    assert!(held(&mut window));
    assert!(visible(&window));
    window.frame(vec![h(false)]);
    assert!(!held(&mut window));

    let r = |pressed| Event::Key {
        key: Key::R,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: NONE,
    };
    window.frame(vec![r(true)]);
    assert_eq!(
        window.canvas.view_held(|key| key == Key::R),
        Some(crate::input::Gesture::Turn)
    );
    window.frame(vec![r(false)]);
    assert_eq!(window.canvas.view_key(), None);
    window.key(NONE, Key::E);
    assert_eq!(window.canvas.tool(), Tool::Eraser);
    window.key(NONE, Key::M);
    assert_eq!(window.canvas.tool(), Tool::Select);
    window.key(NONE, Key::P);
    assert_eq!(window.canvas.tool(), Tool::Pen);
}

#[test]
fn transform_without_selection_targets_layer() {
    let mut window = Window::new();
    window.key(Modifiers::COMMAND, Key::T);
    assert!(window.canvas.session().pending().is_none());
    window.canvas.edit(Session::select_all).unwrap();
    window.canvas.fill_selection();
    window.canvas.edit(Session::deselect).unwrap();
    window.key(Modifiers::COMMAND, Key::T);
    assert!(window.canvas.session().pending().is_some());
    assert!(window.canvas.session().selection().is_none());
    window.click_named(tr("transform-cancel"));
    assert!(window.canvas.session().pending().is_none());
}

#[test]
fn non_stepping_shortcuts_do_not_repeat_while_undo_and_brush_size_do() {
    let mut window = Window::new();
    // Stepping action (LargerBrush) repeats while held.
    let prev_width = window.canvas.brushes().pen.width;
    let larger = |pressed, repeat| Event::Key {
        key: Key::CloseBracket,
        physical_key: None,
        pressed,
        repeat,
        modifiers: NONE,
    };
    window.frame(vec![larger(true, false)]);
    let after_one = window.canvas.brushes().pen.width;
    assert!(after_one > prev_width);
    window.frame(vec![larger(true, true)]);
    assert!(window.canvas.brushes().pen.width > after_one);
    window.frame(vec![larger(false, false)]);

    // Non-stepping actions (FillSelection, Ungroup) must not repeat across held frames.
    window.canvas.edit(Session::select_all).unwrap();
    let rev_before = window.canvas.session().revision();
    let fill = |pressed, repeat| Event::Key {
        key: Key::Delete,
        physical_key: None,
        pressed,
        repeat,
        modifiers: Modifiers::ALT,
    };
    window.frame(vec![fill(true, false)]);
    let rev_after_one = window.canvas.session().revision();
    assert_ne!(rev_after_one, rev_before);
    window.frame(vec![fill(true, true)]);
    assert_eq!(window.canvas.session().revision(), rev_after_one);
    window.frame(vec![fill(false, false)]);
}

#[test]
fn tool_order_menu_moves_and_resets_without_a_pointer() {
    let mut window = Window::new();
    let original = window.panels.layout.tool_order;
    for (command, index) in [
        ("tool-order-up", 2),
        ("tool-order-down", 3),
        ("tool-order-up", 2),
        ("tool-order-reset", 3),
    ] {
        window.tab_to_label(tr("tool-eraser"));
        window.key(Modifiers::SHIFT, Key::F10);
        window.click_named(tr(command));
        assert_eq!(window.panels.layout.tool_order[index], original[3]);
    }
    assert_eq!(window.panels.layout.tool_order, original);
}

#[test]
fn pending_modal_and_repeat_after_modal_do_not_start_view_gestures() {
    for key in [Key::R, Key::H, Key::D, Key::Slash] {
        let mut w = Window::new();
        w.canvas.tools_mut().colors.record(Rgba8([12, 34, 56, 255]));
        w.panels
            .layout
            .bring_to_front(crate::layout::Panel::ColorHistory);
        w.frame(vec![]);
        w.frame(vec![]);
        w.press_named(tr("color-history-clear"));
        assert!(w.panels.history.confirm_clear);
        let view = |w: &mut Window, events: &[Event]| {
            super::pointer_view(&w.ctx, &mut w.canvas, &w.panels, events)
        };
        let press = plain_key(key, true);
        assert_eq!(view(&mut w, std::slice::from_ref(&press)), None);
        w.frame(vec![]);
        assert!(w.dialog());
        w.frame(vec![press.clone()]);
        w.key(NONE, Key::Escape);
        w.frame(vec![]);
        assert!(!w.dialog());
        assert!(w.ctx.input(|i| i.key_down(key)));
        // egui-winit sends the same event again, still with repeat=false.
        assert_eq!(view(&mut w, std::slice::from_ref(&press)), None);
        w.frame(vec![press.clone()]);
        assert_eq!(w.canvas.view_key(), None);
        // A genuine second press in the same batch must still work.
        assert!(view(&mut w, &[plain_key(key, false), press]).is_some());
    }
}

#[test]
fn reference_setting_is_remembered_when_returning_to_current() {
    use ugu_session::Reads;
    let mut w = Window::new();
    w.key(NONE, Key::G);
    for (label, expected) in [
        ("reads-marked", Reads::Marked),
        ("reads-visible", Reads::Visible),
    ] {
        w.click_named(tr(label));
        assert_eq!(w.canvas.tools().fill.reads, expected);
        w.click_named(tr("reads-current"));
        assert_eq!(w.canvas.tools().fill.reads, Reads::Current);
        w.key(NONE, Key::Num0);
        assert_eq!(w.canvas.tools().fill.reads, expected);
    }
}

#[test]
fn clear_colors_requires_confirmation() {
    let mut w = Window::new();
    w.canvas.tools_mut().colors.record(Rgba8([12, 34, 56, 255]));
    w.panels
        .layout
        .bring_to_front(crate::layout::Panel::ColorHistory);
    w.frame(vec![]);
    w.frame(vec![]);
    let count = w.canvas.tools().colors.colors().len();
    let before = w.canvas.tools().color;
    w.press_named(tr("color-history-clear"));
    w.key(NONE, Key::X);
    assert_eq!(w.canvas.tools().color, before);
    w.frame(vec![]);
    assert!(w.dialog());
    w.key(NONE, Key::Escape);
    assert!(!w.dialog());
    assert_eq!(w.canvas.tools().colors.colors().len(), count);
    w.click_named(tr("color-history-clear"));
    w.frame(vec![]);
    w.click_named(tr("color-history-clear"));
    assert!(w.canvas.tools().colors.colors().is_empty());
}

fn window_with_selected_ink() -> Window {
    let mut w = Window::new();
    w.canvas
        .edit(|s| {
            s.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [5., 5.],
                ugu_core::selection::Combine::Replace,
            );
            s.end_selection(&ugu_session::Tools::default(), [15., 15.])
        })
        .unwrap();
    w.canvas.fill_selection();
    w.canvas.set_tool(ugu_session::Tool::Move).unwrap();
    w
}

#[test]
fn clip_studio_delete_clears_only_selected_pixels_and_undo_restores_them() {
    use ugu_render::document::{DocumentRenderer, Purpose};
    let mut w = Window::new();
    let mut doc = ugu_core::document::Document::new([32, 24]);
    doc.background = Rgba8([0; 4]);
    w.canvas = Canvas::new(doc, |_| {});
    w.key(Modifiers::COMMAND, Key::A);
    w.canvas.fill_selection();
    w.key(Modifiers::COMMAND, Key::D);
    let painted = w.canvas.session().revision();
    w.key(NONE, Key::Delete);
    assert_eq!(w.canvas.session().revision(), painted);
    w.canvas
        .edit(|s| {
            s.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [4., 4.],
                ugu_core::selection::Combine::Replace,
            );
            s.end_selection(&ugu_session::Tools::default(), [16., 16.])
        })
        .unwrap();
    let coverage = |w: &Window| {
        let mut pixels = vello_cpu::Pixmap::new(32, 24);
        let session = w.canvas.session();
        DocumentRenderer::new(0).render(
            session.document(),
            session.frame(),
            Purpose::Export,
            &mut pixels,
        );
        [pixels.sample(10, 10).a, pixels.sample(22, 10).a]
    };
    assert_eq!(coverage(&w), [255, 255]);
    w.key(NONE, Key::Delete);
    assert_eq!(coverage(&w), [0, 255]);
    assert!(w.canvas.session().selection().is_some());
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(coverage(&w), [255, 255]);
    w.key(Modifiers::COMMAND, Key::Y);
    assert_eq!(coverage(&w), [0, 255]);
}

#[test]
fn move_arrows_follow_the_animation_setting_even_with_keys() {
    let mut w = window_with_selected_ink();
    w.canvas.toggle_key();
    let before = w.canvas.session().revision();
    w.key(NONE, Key::ArrowRight);
    assert!(w.canvas.animation_tools());
    assert_eq!(w.canvas.session().revision(), before);
    w.canvas.allow_animation(false);
    w.key(Modifiers::SHIFT, Key::ArrowRight);
    assert_ne!(w.canvas.session().revision(), before);
    assert_eq!(
        w.canvas.session().selection().unwrap().mask().bounds,
        [15, 5, 10, 10]
    );
    assert!(w.canvas.edit(Session::undo).unwrap());
    assert_eq!(
        w.canvas.session().selection().unwrap().mask().bounds,
        [5, 5, 10, 10]
    );
}

#[test]
fn the_first_clear_colors_dialog_frame_blocks_move_arrows() {
    let mut w = window_with_selected_ink();
    w.panels.layout.animation_tools = false;
    w.canvas.tools_mut().colors.record(Rgba8([12, 34, 56, 255]));
    w.panels
        .layout
        .bring_to_front(crate::layout::Panel::ColorHistory);
    w.frame(vec![]);
    w.frame(vec![]);
    w.press_named(tr("color-history-clear"));
    let before = w.canvas.session().revision();
    w.key(NONE, Key::ArrowRight);
    assert!(w.dialog());
    assert_eq!(w.canvas.session().revision(), before);
    w.key(NONE, Key::Escape);
    w.key(NONE, Key::ArrowRight);
    assert_ne!(w.canvas.session().revision(), before);
}

#[test]
fn disabled_animation_bar_can_be_hidden() {
    let mut w = Window::new();
    w.panels.layout.animation_bar = true;
    w.canvas.allow_animation(false);
    w.frame(vec![]);
    w.frame(vec![]);
    w.click_named(tr("bar-hide"));
    assert!(!w.panels.layout.animation_bar);
}

#[test]
fn discard_can_be_cancelled_before_deleting_recovery() {
    use crate::recovery;
    let mut w = Window::new();
    let root = std::env::temp_dir().join(format!(
        "ugu-discard-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let old = root.join("old");
    let (held, _) = recovery::begin(&root, &old).unwrap();
    let tab = recovery::tab_folder(&old, 1);
    let doc = w.canvas.session().document();
    recovery::write(
        &tab,
        doc,
        [1; 16],
        &recovery::Meta::new(1, "Test".into(), None, doc.canvas),
    )
    .unwrap();
    drop(held);
    let current = root.join("current");
    let (lock, found) = recovery::begin(&root, &current).unwrap();
    w.files.handle(
        crate::files::FileEvent::RecoveryBegun(Ok(found)),
        &mut w.canvas,
    );
    w.frame(vec![]);
    w.frame(vec![]);
    w.click_named(tr("recovery-discard"));
    w.frame(vec![]);
    w.key(NONE, Key::Escape);
    assert!(tab.exists() && w.files.asking());
    w.frame(vec![]);
    w.click_named(tr("recovery-discard"));
    w.frame(vec![]);
    w.click_named(tr("recovery-discard"));
    assert!(!w.files.asking());
    let start = std::time::Instant::now();
    while old.exists() && start.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!tab.exists());
    recovery::end(&current, lock).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn clip_studio_merge_selected_only_and_undo() {
    let mut w = Window::new();
    w.canvas.edit(Session::add_layer).unwrap();
    let middle = w.canvas.session().current_layer();
    w.canvas.edit(Session::add_layer).unwrap();
    w.canvas.edit(|s| s.toggle_layer_selected(middle)).unwrap();
    w.key(Modifiers::SHIFT | Modifiers::ALT, Key::E);
    assert_eq!(w.canvas.session().document().layers.len(), 2);
    w.key(Modifiers::COMMAND, Key::Z);
    assert_eq!(w.canvas.session().document().layers.len(), 3);
}

#[test]
fn clip_studio_canvas_tab_and_edit_commands() {
    let mut w = Window::new();
    let ctrl = Modifiers::COMMAND;
    w.frame(vec![Event::PointerMoved(egui::pos2(800., 450.))]);
    w.key(NONE, Key::Tab);
    assert!(w.panels.layout.panels_hidden);
    w.key(NONE, Key::Tab);
    assert!(!w.panels.layout.panels_hidden);
    w.key(ctrl, Key::A);
    w.key(ctrl, Key::D);
    assert!(w.canvas.session().selection().is_none());
    w.key(ctrl | Modifiers::SHIFT, Key::D);
    assert!(w.canvas.session().selection().unwrap().covers_canvas());
    w.key(ctrl, Key::Z);
    assert!(w.canvas.session().selection().is_none());
    w.key(ctrl, Key::Y);
    assert!(w.canvas.session().selection().unwrap().covers_canvas());
    w.key(ctrl, Key::B);
    assert_eq!(w.canvas.session().undo_label(), Some("Layer color"));
    for tool in [
        ugu_session::Tool::Shape,
        ugu_session::Tool::Symmetry,
        ugu_session::Tool::Shape,
    ] {
        w.key(NONE, Key::U);
        assert_eq!(w.canvas.tool(), tool);
    }
    w.key(ctrl, Key::Num2);
    assert!(w.canvas.symmetry().on);
    w.canvas.turn_to(45.);
    w.key(ctrl | Modifiers::SHIFT, Key::Num2);
    assert_eq!(w.canvas.angle(), 0.);
    w.key(ctrl | Modifiers::ALT | Modifiers::SHIFT, Key::Y);
    assert!(w.panels.settings.is_some());
}

fn click_at(w: &mut Window, at: Pos2, modifiers: Modifiers, batch: bool) {
    let b = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers,
    };
    w.frame(vec![Event::PointerMoved(at)]);
    if batch {
        w.frame(vec![b(true), b(false)]);
    } else {
        w.frame(vec![b(true)]);
        w.frame(vec![b(false)]);
    }
    w.frame(vec![]);
}

fn control_bounds(w: &Window, label: &str) -> egui::accesskit::Rect {
    w.tree
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, n)| n.label() == Some(label))
        .and_then(|(_, n)| n.bounds())
        .unwrap_or_else(|| panic!("missing {label}"))
}

fn rename_then_click(which: &str, batch: bool) {
    let mut w = Window::new();
    w.panels.native_menu = which != "menu-undo";
    let (tx, rx) = std::sync::mpsc::channel();
    w.canvas = Canvas::new(ugu_core::document::Document::new([32, 32]), move |r| {
        let _ = tx.send(r);
    });
    let lower = w.canvas.session().current_layer();
    w.canvas.edit(Session::add_layer).unwrap();
    let upper = w.canvas.session().current_layer();
    w.canvas.edit(Session::select_all).unwrap();
    w.canvas.fill_selection();
    w.canvas.edit(Session::deselect).unwrap();
    let name = |w: &Window, id| {
        w.canvas
            .session()
            .document()
            .layer(id)
            .unwrap()
            .name
            .clone()
    };
    let orig = name(&w, lower);
    let target = if which.starts_with("same") {
        lower
    } else {
        upper
    };
    w.frame(vec![]);
    w.frame(vec![]);
    let row = control_bounds(&w, &orig);
    click_at(
        &mut w,
        Pos2::new(row.x0 as f32 + 117., ((row.y0 + row.y1) * 0.5) as f32),
        NONE,
        false,
    );
    assert_eq!(w.canvas.session().current_layer(), lower);
    w.key(NONE, Key::F2);
    w.frame(vec![]);
    w.frame(vec![Event::Text("NEW".into())]);
    assert!(w.ctx.text_edit_focused());
    for _ in 0..32 {
        w.canvas.sync();
        if !w.canvas.awaits_renders() {
            break;
        }
        w.canvas
            .adopt(rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap());
    }
    let row = control_bounds(&w, &name(&w, target));
    let cy = ((row.y0 + row.y1) * 0.5) as f32;
    let (at, mods) = match which {
        "same-eye" | "above-eye" => (Pos2::new(row.x1 as f32 - 22., cy), NONE),
        "same-wobble" | "above-wobble" => (Pos2::new(row.x1 as f32 - 47., cy), NONE),
        "above-thumb" => (Pos2::new(row.x0 as f32 + 46., cy), Modifiers::COMMAND),
        "rail-undo" | "menu-undo" => {
            let rect = control_bounds(&w, tr("edit-undo"));
            (
                Pos2::new(
                    ((rect.x0 + rect.x1) * 0.5) as f32,
                    ((rect.y0 + rect.y1) * 0.5) as f32,
                ),
                NONE,
            )
        }
        _ => unreachable!(),
    };
    click_at(&mut w, at, mods, batch);
    if which.ends_with("-undo") {
        assert_eq!(name(&w, lower), orig);
        assert!(w.canvas.session().selection().is_none());
        assert_eq!(w.canvas.session().redo_label(), Some("Rename layer"));
        w.canvas.edit(Session::redo).unwrap();
        assert!(name(&w, lower).contains("NEW"));
        return;
    }
    let action = match which {
        "same-eye" | "above-eye" => "Show or hide layer",
        "same-wobble" | "above-wobble" => "Layer wobble",
        "above-thumb" => "Select layer",
        _ => unreachable!(),
    };
    assert_eq!(w.canvas.session().undo_label(), Some(action), "{which}");
    w.canvas.edit(Session::undo).unwrap();
    assert_eq!(w.canvas.session().undo_label(), Some("Rename layer"));
    assert!(name(&w, lower).contains("NEW"));
    w.canvas.edit(Session::undo).unwrap();
    assert_eq!(name(&w, lower), orig);
    w.canvas.edit(Session::redo).unwrap();
    w.canvas.edit(Session::redo).unwrap();
    assert_eq!(w.canvas.session().undo_label(), Some(action));
}

/// A layer list with "NEW" typed into the layer's name but not yet entered,
/// in a document that can be undone when `edited`.
#[cfg(target_os = "macos")]
fn typing_a_layer_name(edited: bool) -> (Window, String) {
    let mut w = Window::new();
    w.panels.native_menu = true;
    w.canvas = Canvas::new(ugu_core::document::Document::new([32, 32]), |_| {});
    if edited {
        w.canvas.edit(Session::select_all).unwrap();
        w.canvas.fill_selection();
    }
    let name = w.canvas.session().document().layers[0].name.clone();
    w.frame(vec![]);
    w.frame(vec![]);
    let row = control_bounds(&w, &name);
    click_at(
        &mut w,
        Pos2::new(row.x0 as f32 + 117., ((row.y0 + row.y1) * 0.5) as f32),
        NONE,
        false,
    );
    w.key(NONE, Key::F2);
    w.frame(vec![]);
    w.frame(vec![Event::Text("NEW".into())]);
    assert!(w.ctx.text_edit_focused());
    (w, name)
}

#[cfg(target_os = "macos")]
fn choose_native(w: &mut Window, action: crate::shortcuts::Action, modal: bool) {
    super::run_native(
        action.index() as u32,
        modal,
        &mut w.canvas,
        &mut w.files,
        &mut w.clipboard,
        &mut w.panels,
    );
}

#[cfg(target_os = "macos")]
#[test]
fn a_rename_precedes_what_the_system_menu_bar_runs() {
    use crate::shortcuts::Action;
    let name = |w: &Window| w.canvas.session().document().layers[0].name.clone();
    let offered = |w: &Window, action: Action| {
        super::native_bar(&w.canvas, &w.panels, false)
            .menus
            .into_iter()
            .flat_map(|menu| menu.entries)
            .find_map(|entry| match entry {
                ugu_platform::menu::Entry::Action(item) if item.id == action.index() as u32 => {
                    Some(item.enabled)
                }
                _ => None,
            })
            .unwrap()
    };

    for edited in [false, true] {
        let (mut w, before) = typing_a_layer_name(edited);
        assert!(offered(&w, Action::Undo), "edited={edited}");
        choose_native(&mut w, Action::Undo, false);
        w.frame(vec![]);
        assert!(!w.ctx.text_edit_focused());
        assert_eq!(name(&w), before);
        assert_eq!(w.canvas.session().redo_label(), Some("Rename layer"));
        assert_eq!(w.canvas.session().undo_label().is_some(), edited);
        choose_native(&mut w, Action::Redo, false);
        assert!(name(&w).contains("NEW"));
    }

    let (mut w, _) = typing_a_layer_name(true);
    choose_native(&mut w, Action::AddLayer, false);
    w.frame(vec![]);
    assert!(name(&w).contains("NEW"));
    assert_eq!(w.canvas.session().undo_label(), Some("Add layer"));
    w.canvas.edit(Session::undo).unwrap();
    assert_eq!(w.canvas.session().undo_label(), Some("Rename layer"));

    // The new name clears what could be redone.
    let (mut w, _) = typing_a_layer_name(true);
    w.canvas.edit(Session::undo).unwrap();
    assert!(!offered(&w, Action::Redo));
    choose_native(&mut w, Action::Redo, false);
    assert_eq!(w.canvas.session().undo_label(), Some("Select all"));

    // Another tab's list starts over, so the name is kept before it shows.
    let (mut w, _) = typing_a_layer_name(true);
    let other = ugu_core::document::Document::new([32, 32]);
    assert!(w.canvas.open_tab(other, false).unwrap());
    assert!(w.canvas.show_tab(0));
    choose_native(&mut w, Action::NextTab, false);
    w.frame(vec![]);
    assert_eq!(w.canvas.tab_position(), 1);
    assert!(w.canvas.show_tab(0));
    assert!(name(&w).contains("NEW"));

    // A dialog in front keeps the menu bar, and so the name, as they are.
    let (mut w, before) = typing_a_layer_name(true);
    choose_native(&mut w, Action::AddLayer, true);
    assert_eq!(name(&w), before);
    assert_eq!(w.canvas.session().document().layers.len(), 1);
}

#[test]
fn rename_precedes_row_actions_and_both_undo_buttons() {
    for batch in [false, true] {
        for which in [
            "same-eye",
            "same-wobble",
            "above-eye",
            "above-wobble",
            "above-thumb",
            "rail-undo",
            "menu-undo",
        ] {
            rename_then_click(which, batch);
        }
    }
}

#[test]
fn tool_header_switches_columns_above_the_icons() {
    let mut w = Window::new();
    w.panels.native_menu = true;
    w.frame(vec![]);
    w.frame(vec![]);
    // The preset picker also has a Pen. Only measure the rail buttons.
    let rail = |w: &Window, key| {
        w.tree
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, node)| node.label() == Some(tr(key)))
            .filter_map(|(_, node)| node.bounds())
            .find(|rect| rect.x1 <= f64::from(super::rail::WIDTH))
            .unwrap_or_else(|| panic!("missing rail button {key}"))
    };
    let pen = rail(&w, "brush-pen");
    let air = rail(&w, "brush-airbrush");
    assert!(control_bounds(&w, tr("tools-one-column")).y1 < pen.y0);
    assert_eq!(pen.y0, air.y0);
    w.click_named(tr("tools-one-column"));
    let first = rail(&w, "brush-pen");
    let second = rail(&w, "brush-airbrush");
    assert!(first.y1 < second.y0);
    assert_eq!(first.x0, second.x0);
    w.click_named(tr("tools-two-columns"));
    assert_eq!(rail(&w, "brush-airbrush"), air);
}
