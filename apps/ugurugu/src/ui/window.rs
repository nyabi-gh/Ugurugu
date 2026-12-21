// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The whole window around the canvas for one frame, without the GPU, so
//! that tests can drive it as the render thread does.

use std::sync::Arc;
use std::time::{Duration, Instant};

use ugu_core::ops::Affine;
use ugu_core::selection::Selection;

use crate::canvas::Canvas;
use crate::clipboard::Clipboard;
use crate::files::Files;
use crate::settings::Store;
use crate::shortcuts::Chord;
use crate::theme;

use super::Panels;

/// What one frame works on.
pub struct Parts<'a> {
    pub canvas: &'a mut Canvas,
    pub files: &'a mut Files,
    pub clipboard: &'a mut Clipboard,
    pub settings: &'a mut Store,
    pub panels: &'a mut Panels,
    /// Chords egui turns into clipboard events (see `shortcuts`).
    pub typed: &'a [Chord],
    /// Shown in the status bar beside messages, as it lasts.
    pub warning: Option<&'a str>,
    /// A diagnostics row under the status bar.
    pub diagnostics: Option<&'a mut dyn FnMut(&mut egui::Ui)>,
    /// A diagnostics panel after the docked ones.
    pub probe: Option<&'a mut dyn FnMut(&mut egui::Ui)>,
}

/// What the frame left for drawing the canvas.
pub struct Shown {
    /// Left, top, right and bottom in physical pixels.
    pub canvas_area: [i32; 4],
    /// See `selection_overlay`.
    pub ants: Option<(Arc<Selection>, Affine, f32)>,
}

pub fn window(ui: &mut egui::Ui, parts: Parts<'_>) -> Shown {
    let Parts {
        canvas,
        files,
        clipboard,
        settings,
        panels,
        typed,
        warning,
        diagnostics,
        probe,
    } = parts;
    let mut canvas_area = [0; 4];
    let mut ants = None;
    panels.follow_document(canvas);
    panels.color.follow(canvas.tools().color);
    // Asked for again by the navigator if it is shown.
    panels.navigator.wanted = None;
    super::actions::sync_animation_tools(canvas, &mut panels.layout);
    panels.focus.begin(ui.ctx());
    // Before the widgets run, so focus is what the key was pressed in.
    super::shortcuts(ui.ctx(), canvas, files, clipboard, panels, typed);
    files.release_held(canvas);
    files.confirm(ui.ctx(), canvas);
    files.ask_export_close(ui.ctx(), canvas);
    files.ask_recovery(ui.ctx(), canvas);
    let clearing = panels.history.confirm_clear;
    if clearing && !files.asking() {
        panels.history.confirm_clear(ui.ctx(), canvas);
    }
    let mut telling = clearing || crate::logs::tell_about_crashes(ui.ctx(), files.asking());
    telling |= files.show_told(ui.ctx(), telling);
    files.ask_update(ui.ctx(), telling, canvas);
    files.resume_closing(telling, canvas);
    files.ask_animation(ui.ctx(), canvas);
    files.ask_image(ui.ctx(), canvas);
    files.ask_psd(ui.ctx(), canvas);
    files.ask_new_document(ui.ctx(), canvas);
    if !clearing {
        super::dialogs(ui.ctx(), canvas, files, settings, panels, typed);
    }
    if let Some(path) = files.subview_path.take() {
        panels.subview.load_image(ui.ctx(), path);
    }
    let bar = |fill, x, y| {
        egui::Frame::new()
            .fill(fill)
            .inner_margin(egui::Margin::symmetric(x, y))
    };
    if !panels.native_menu {
        egui::Panel::top("menu")
            .frame(bar(theme::chrome(), 6, 2))
            .show_separator_line(false)
            .show(ui, |ui| {
                super::menu_bar(ui, canvas, files, clipboard, panels)
            });
    }
    panels.dialog_open = files.asking() || clearing || telling;
    egui::Panel::bottom("status")
        .frame(bar(theme::status(), 8, 2))
        .show_separator_line(false)
        .show(ui, |ui| {
            // What failed first, then what was refused; the slow display is
            // said beside them, as it lasts.
            let message = files
                .message()
                .filter(|_| files.failing())
                .or(canvas.notice())
                .map(|text| (text, true))
                .or(files.message().map(|text| (text, false)));
            let message = message.map(|(text, warn)| (text.to_owned(), warn));
            if let Some(due) = files.message_due() {
                ui.ctx()
                    .request_repaint_after(due.saturating_duration_since(Instant::now()));
            }
            let pointer = panels.pointer;
            let export = files.export_status();
            if export.is_some() {
                // The progress moves on without input.
                ui.ctx().request_repaint_after(Duration::from_millis(200));
            }
            let cancel = super::status_bar(
                ui,
                canvas,
                message.as_ref().map(|(text, warn)| (text.as_str(), *warn)),
                warning,
                export.as_deref(),
                pointer,
                &panels.keys,
            );
            if cancel {
                files.cancel_export();
            }
            if let Some(diagnostics) = diagnostics {
                ui.horizontal(diagnostics);
            }
        });
    if !panels.layout.panels_hidden {
        let single = panels.layout.single_column;
        egui::Panel::left("tool rail")
            .resizable(false)
            .exact_size(if single { 48. } else { super::rail::WIDTH })
            .frame(bar(theme::chrome(), 4, 4))
            .show(ui, |ui| {
                if super::rail::header(ui, single) {
                    panels.layout.single_column = !single;
                }
                egui::ScrollArea::vertical()
                    .id_salt(("tool rail scroll", single))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        super::rail::show(
                            ui,
                            canvas,
                            &panels.keys,
                            &mut panels.layout.tool_order,
                            single,
                            &mut panels.presets,
                            panels.native_menu.then_some(&mut panels.layers),
                        )
                    });
            });
        super::dock_areas(ui, canvas, panels, probe);
        if panels.layout.animation_bar {
            egui::Panel::bottom("animation bar")
                .frame(
                    egui::Frame::new()
                        .fill(theme::chrome())
                        .inner_margin(egui::Margin {
                            left: 12,
                            right: 14,
                            top: 9,
                            bottom: 9,
                        }),
                )
                .show(ui, |ui| super::animation_bar(ui, canvas, panels));
        }
    }
    egui::Panel::top("document tabs")
        .exact_size(super::tabs::HEIGHT)
        .frame(bar(
            theme::chrome(),
            theme::space::XS as i8,
            theme::space::XS as i8,
        ))
        .show_separator_line(false)
        .show(ui, |ui| super::tabs::tab_bar(ui, canvas, files, panels));
    // The tab shown may have changed.
    panels.follow_document(canvas);
    // No panel fill: the canvas is drawn under egui.
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            canvas_area = canvas.layout(ui);
            super::symmetry_overlay(ui, canvas);
            super::gradient_overlay(ui, canvas);
            super::ruler_cursor(ui, canvas);
            ants = super::selection_overlay(ui, canvas);
            super::resize::sizing_overlay(ui, canvas);
            super::text_overlay(ui, canvas);
            super::pick_cursor(ui, canvas);
            super::pose_overlay(ui, canvas);
            super::brush_cursor(ui, canvas);
            super::selection_actions(ui, canvas, panels);
            super::resize::sizing_window(ui.ctx(), ui.max_rect(), canvas);
            let ppp = f64::from(ui.ctx().pixels_per_point());
            let area = ui.max_rect();
            let hover_phys = ui
                .input(|input| input.pointer.hover_pos())
                .filter(|pointer| area.contains(*pointer))
                .map(|pointer| [f64::from(pointer.x) * ppp, f64::from(pointer.y) * ppp]);
            if let Some(phys) = hover_phys
                && canvas.tool() == ugu_session::Tool::Select
                && canvas
                    .session()
                    .lasso()
                    .is_some_and(|l| l.kind == ugu_session::ShapeKind::Polyline)
            {
                canvas.preview_polyline(phys);
            }
            panels.pointer = hover_phys.map(|phys| canvas.document_point(phys));
        });
    if !panels.layout.panels_hidden {
        super::dock_floating(ui, canvas, panels);
    }
    if std::mem::take(&mut panels.subview.pick_requested) {
        files.pick_subview();
    }
    if std::mem::take(&mut panels.pick_font) {
        files.import_font(canvas);
    }
    super::actions::end_frame(ui.ctx());
    Shown { canvas_area, ants }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use egui::accesskit::{NodeId, Rect, Role};

    use super::*;

    /// The controls in the frame, and where they are.
    fn controls(output: &egui::FullOutput) -> HashMap<NodeId, Rect> {
        let tree = output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("the frame describes itself");
        tree.nodes
            .iter()
            .filter(|(_, node)| {
                matches!(
                    node.role(),
                    Role::Button
                        | Role::CheckBox
                        | Role::ComboBox
                        | Role::Slider
                        | Role::TextInput
                        | Role::SpinButton
                )
            })
            .filter_map(|(id, node)| Some((*id, node.bounds()?)))
            .collect()
    }

    #[test]
    fn every_control_of_the_default_panels_can_be_scrolled_to_in_a_low_window() {
        for [width, height] in [
            [1600.0, 900.0],
            [1280.0, 720.0],
            [960.0, 540.0],
            [800.0, 600.0],
        ] {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            ctx.enable_accesskit();
            let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
            let mut files = Files::new(0, |_| {});
            let mut clipboard = Clipboard::new(|_| {});
            let mut settings = Store::open(None);
            let mut panels = Panels::default();
            let mut frame = |events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, height),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                };
                let mut area = [0; 4];
                let mut output = ctx.run_ui(input, |ui| {
                    area = window(
                        ui,
                        Parts {
                            canvas: &mut canvas,
                            files: &mut files,
                            clipboard: &mut clipboard,
                            settings: &mut settings,
                            panels: &mut panels,
                            typed: &[],
                            warning: None,
                            diagnostics: None,
                            probe: None,
                        },
                    )
                    .canvas_area;
                });
                output.textures_delta.clear();
                (output, area)
            };
            let (mut output, mut area) = frame(Vec::new());
            for _ in 0..2 {
                (output, area) = frame(Vec::new());
            }
            let below: Vec<NodeId> = controls(&output)
                .into_iter()
                .filter(|(_, bounds)| bounds.y1 > f64::from(height))
                .map(|(id, _)| id)
                .collect();
            // The wheel over the foot of each area, a little at a time: a
            // control is in reach once it has been inside the window.
            let mut reached = std::collections::HashSet::new();
            let y = area[3] as f32 - 20.0;
            for x in [(48 + area[0]) as f32 / 2.0, (area[2] as f32 + width) / 2.0] {
                for _ in 0..40 {
                    (output, _) = frame(vec![
                        egui::Event::PointerMoved(egui::pos2(x, y)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -60.0),
                            phase: egui::TouchPhase::Move,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    for _ in 0..2 {
                        (output, _) = frame(Vec::new());
                    }
                    reached.extend(controls(&output).into_iter().filter_map(|(id, bounds)| {
                        (bounds.y0 >= 0.0 && bounds.y1 <= f64::from(height)).then_some(id)
                    }));
                }
            }
            let now = controls(&output);
            for id in below {
                assert!(
                    reached.contains(&id),
                    "{width}×{height}: a control stays out of reach at {:?}",
                    now.get(&id)
                );
            }
            drop(frame);
            files.end();
        }
    }

    /// A whole window of the default panels, for looking at where they are.
    struct Shown {
        ctx: egui::Context,
        canvas: Canvas,
        files: Files,
        clipboard: Clipboard,
        settings: Store,
        panels: Panels,
    }

    impl Shown {
        fn new() -> Self {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            ctx.enable_accesskit();
            Self {
                ctx,
                canvas: Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {}),
                files: Files::new(0, |_| {}),
                clipboard: Clipboard::new(|_| {}),
                settings: Store::open(None),
                panels: Panels::default(),
            }
        }

        /// The output of the last of a few frames at `size`, once the docks
        /// have measured their panels.
        fn frames(&mut self, [width, height]: [f32; 2]) -> egui::FullOutput {
            let mut last = None;
            for _ in 0..6 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, height),
                    )),
                    focused: true,
                    ..Default::default()
                };
                let mut output = self.ctx.run_ui(input, |ui| {
                    window(
                        ui,
                        Parts {
                            canvas: &mut self.canvas,
                            files: &mut self.files,
                            clipboard: &mut self.clipboard,
                            settings: &mut self.settings,
                            panels: &mut self.panels,
                            typed: &[],
                            warning: None,
                            diagnostics: None,
                            probe: None,
                        },
                    );
                });
                output.textures_delta.clear();
                last = Some(output);
            }
            last.expect("a frame")
        }
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            self.files.end();
        }
    }

    /// Where the node named `label` is, if the frame has one.
    fn bounds(output: &egui::FullOutput, label: &str) -> Option<Rect> {
        let tree = output.platform_output.accesskit_update.as_ref()?;
        tree.nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label))
            .and_then(|(_, node)| node.bounds())
    }

    #[test]
    fn wobble_targets_explain_each_choice_even_when_wrapped() {
        use crate::i18n::tr;
        for width in [106., 250.] {
            for (key, tip) in [
                ("target-strokes", "target-strokes-tip"),
                ("target-images", "target-images-tip"),
                ("target-both", "target-both-tip"),
            ] {
                let ctx = egui::Context::default();
                theme::apply(&ctx);
                ctx.enable_accesskit();
                ctx.global_style_mut(|style| {
                    style.interaction.tooltip_delay = 0.;
                    style.interaction.show_tooltips_only_when_still = false;
                });
                let frame = |events| {
                    let mut out = ctx.run_ui(
                        egui::RawInput {
                            events,
                            focused: true,
                            ..Default::default()
                        },
                        |ui| {
                            ui.set_width(width);
                            let mut wobble = ugu_core::ops::Wobble::classic(1.6);
                            super::super::image_controls(ui, &mut wobble, None);
                        },
                    );
                    out.textures_delta.clear();
                    out
                };
                let visible = |out: &egui::FullOutput, label: &str| {
                    out.shapes.iter().any(|item| {
                    matches!(&item.shape, egui::Shape::Text(text) if text.galley.text() == label)
                })
                };
                let output = frame(vec![]);
                assert!(visible(&output, tr("wobble-target")));
                let rect = bounds(&output, tr(key)).unwrap();
                let center = egui::pos2(
                    (rect.x0 + rect.x1) as f32 * 0.5,
                    (rect.y0 + rect.y1) as f32 * 0.5,
                );
                frame(vec![egui::Event::PointerMoved(center)]);
                let hovered = frame(vec![]);
                assert!(visible(&hovered, tr(tip)), "{key} at {width}");
            }
        }
    }

    #[test]
    fn image_wobble_never_falls_back_to_global_controls_for_a_group() {
        let mut shown = Shown::new();
        shown.panels.wobble_layer = true;
        shown.canvas.edit(ugu_session::Session::add_group).unwrap();
        let group = shown.canvas.session().document().layers[0].id;
        shown.canvas.edit(|s| s.select_layer(group)).unwrap();
        let output = shown.frames([1600., 900.]);
        assert!(bounds(&output, crate::i18n::tr("target-images")).is_none());
        shown.panels.wobble_layer = false;
        let output = shown.frames([1600., 900.]);
        assert!(bounds(&output, crate::i18n::tr("target-images")).is_some());
    }

    #[test]
    fn the_wobble_panel_shows_only_the_rows_its_motion_uses() {
        use crate::i18n::tr;
        use ugu_core::ops::MotionStyle;
        let mut shown = Shown::new();
        let output = shown.frames([1600.0, 900.0]);
        let motion = shown.canvas.session().document().wobble.motion;
        assert_eq!((motion.style, motion.broken), (MotionStyle::Classic, false));
        assert!(bounds(&output, tr("motion-poses")).is_some());
        let only_smooth_and_stepped = ["motion-detail", "motion-linked", "motion-randomness"];
        let only_broken = ["motion-break-amount", "motion-break-range"];
        assert!(bounds(&output, tr("motion-style")).is_some());
        for key in only_smooth_and_stepped.iter().chain(&only_broken) {
            assert_eq!(
                bounds(&output, tr(key)),
                None,
                "{key} with a classic whole line"
            );
        }

        let document = shown.canvas.session().document();
        let (frames, rate, mut wobble) =
            (document.frames, document.frames_per_second, document.wobble);
        wobble.motion.style = MotionStyle::Smooth;
        wobble.motion.broken = true;
        shown
            .canvas
            .edit(|session| session.set_animation(frames, rate, wobble))
            .unwrap();
        let output = shown.frames([1600.0, 900.0]);
        for key in only_smooth_and_stepped.iter().chain(&only_broken) {
            assert!(
                bounds(&output, tr(key)).is_some(),
                "{key} with a smooth broken line"
            );
        }

        wobble.image = Some(Default::default());
        shown
            .canvas
            .edit(|session| session.set_animation(frames, rate, wobble))
            .unwrap();
        let output = shown.frames([1600., 900.]);
        for key in [
            "image-pin",
            "wobble-poses",
            "motion-detail",
            "target-images",
        ] {
            assert!(bounds(&output, tr(key)).is_some(), "{key}");
        }
        for key in ["motion-linked", "motion-randomness", "motion-broken"] {
            assert!(bounds(&output, tr(key)).is_none(), "{key}");
        }
    }

    #[test]
    fn tools_fill_two_columns_in_saved_order_in_a_short_window() {
        let mut shown = Shown::new();
        shown.panels.layout.tool_order.swap(0, 12);
        let output = shown.frames([1152., 576.]);
        let tools = shown
            .panels
            .layout
            .tool_order
            .map(|(_, key)| bounds(&output, crate::i18n::tr(key)).expect(key));
        for (i, rect) in tools.iter().enumerate() {
            assert_eq!(rect.x0, tools[i % 2].x0);
            assert_eq!(rect.y0, tools[i / 2 * 2].y0);
            assert!(rect.y1 < 576. && rect.x1 <= f64::from(crate::ui::rail::WIDTH));
            if i >= 2 {
                assert!(rect.y0 > tools[i - 2].y1);
            }
        }
        assert!(tools[0].x1 < tools[1].x0);
    }

    #[test]
    fn with_the_menus_in_the_os_undo_and_redo_sit_at_the_foot_of_the_rail() {
        use crate::i18n::tr;
        let mut shown = Shown::new();
        shown.panels.native_menu = true;
        let output = shown.frames([1600.0, 900.0]);
        assert!(bounds(&output, tr("menu-file")).is_none(), "no menus");
        assert!(bounds(&output, tr("panels-tip")).is_none(), "no panels");
        let status = egui::containers::panel::PanelState::load(&shown.ctx, egui::Id::new("status"))
            .expect("the status bar")
            .outer_rect;
        let (undo, redo) = (
            bounds(&output, tr("edit-undo")).expect("undo"),
            bounds(&output, tr("edit-redo")).expect("redo"),
        );
        assert!(undo.y1 <= redo.y0, "undo above redo: {undo:?} {redo:?}");
        assert!(redo.y1 <= f64::from(status.top()), "above the status bar");
        assert!(
            redo.y1 >= f64::from(status.top()) - 24.0,
            "at the foot: {redo:?}"
        );
        assert!(
            undo.x1 <= f64::from(crate::ui::rail::WIDTH),
            "in the rail: {undo:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_native_bar_has_the_apps_own_menu_and_no_access_letters() {
        use ugu_platform::menu::{Entry, MenuRole};

        use crate::shortcuts::Action;
        let shown = Shown::new();
        let bar = super::super::native_bar(&shown.canvas, &shown.panels, false);
        assert_eq!(bar.menus.len(), super::super::actions::MENUS.len() + 1);
        assert_eq!(bar.menus[0].role, MenuRole::App);
        let id = |action: Action| action.index() as u32;
        let has = |entries: &[Entry], action: Action| {
            entries
                .iter()
                .any(|entry| matches!(entry, Entry::Action(item) if item.id == id(action)))
        };
        for moved in [Action::About, Action::Settings, Action::Quit] {
            assert!(has(&bar.menus[0].entries, moved));
            assert!(!bar.menus[1..].iter().any(|menu| has(&menu.entries, moved)));
        }
        assert!(bar.menus.iter().all(|menu| !menu.title.ends_with(')')));
        for menu in &bar.menus {
            assert_ne!(menu.entries.first(), Some(&Entry::Gap), "{}", menu.title);
            assert_ne!(menu.entries.last(), Some(&Entry::Gap), "{}", menu.title);
            assert!(
                !menu
                    .entries
                    .windows(2)
                    .any(|pair| pair[0] == Entry::Gap && pair[1] == Entry::Gap),
                "{}",
                menu.title
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_dialog_turns_off_everything_the_native_bar_holds() {
        use ugu_platform::menu::Entry;
        let shown = Shown::new();
        let bar = super::super::native_bar(&shown.canvas, &shown.panels, true);
        for menu in &bar.menus {
            for entry in &menu.entries {
                if let Entry::Action(item) = entry {
                    assert!(!item.enabled, "{}", item.title);
                }
            }
        }
    }

    #[test]
    fn panels_undo_and_redo_sit_at_the_end_of_the_menu_bar() {
        use crate::i18n::tr;
        let mut shown = Shown::new();
        let output = shown.frames([1600.0, 900.0]);
        let menu = bounds(&output, tr("menu-file")).expect("the File menu");
        let mut lefts = Vec::new();
        for key in ["panels-tip", "edit-undo", "edit-redo"] {
            let button = bounds(&output, tr(key)).unwrap_or_else(|| panic!("no {key}"));
            let middle = (button.y0 + button.y1) / 2.0;
            assert!(
                (menu.y0..=menu.y1).contains(&middle),
                "{key} at {button:?}, the menus at {menu:?}"
            );
            lefts.push(button.x0);
        }
        assert!(lefts.is_sorted(), "left to right as Tab goes: {lefts:?}");
        assert!(lefts[0] > 1600.0 / 2.0, "at the right end: {lefts:?}");
    }

    #[test]
    fn a_small_first_window_shows_the_layer_buttons_without_scrolling() {
        use crate::i18n::tr;
        // 1920 by 1080 at 150%, before the window is maximized.
        let size = [1152.0, 576.0];
        let mut shown = Shown::new();
        let output = shown.frames(size);
        let status = egui::containers::panel::PanelState::load(&shown.ctx, egui::Id::new("status"))
            .expect("the status bar")
            .outer_rect;
        let add = bounds(&output, tr("layer-add")).expect("the add layer button");
        assert!(
            add.y1 <= f64::from(status.top()),
            "add layer at {add:?}, the status bar from {}",
            status.top()
        );
    }

    #[test]
    fn changing_the_tool_leaves_the_docks_as_wide_as_they_were() {
        use crate::i18n::tr;
        // At this size the tool settings scroll for a frame when the pen's
        // rows take the place of the symmetry ruler's.
        let size = [1600.0, 900.0];
        let mut shown = Shown::new();
        let mut edges = Vec::new();
        for _ in 0..3 {
            for tool in [ugu_session::Tool::Pen, ugu_session::Tool::Symmetry] {
                shown.canvas.choose_tool(tool);
                let output = shown.frames(size);
                let left = bounds(&output, tr("dock-width-left")).expect("the left edge");
                let right = bounds(&output, tr("dock-width-right")).expect("the right edge");
                edges.push((tool, left.x0, right.x0));
            }
        }
        let (_, left, right) = edges[0];
        for (tool, a, b) in &edges {
            assert!(
                *a == left && *b == right,
                "with {tool:?} the docks end at {a} and {b}: {edges:?}"
            );
        }
    }

    const TOOLS: [ugu_session::Tool; 9] = [
        ugu_session::Tool::Pen,
        ugu_session::Tool::Eraser,
        ugu_session::Tool::Select,
        ugu_session::Tool::Wand,
        ugu_session::Tool::Fill,
        ugu_session::Tool::Text,
        ugu_session::Tool::Shape,
        ugu_session::Tool::Symmetry,
        ugu_session::Tool::Eyedropper,
    ];

    #[test]
    fn the_colour_wheel_stays_put_whatever_the_tool() {
        use crate::i18n::tr;
        for size in [[1600.0, 900.0], [1152.0, 576.0]] {
            let mut shown = Shown::new();
            let mut wheels = Vec::new();
            for tool in TOOLS {
                shown.canvas.choose_tool(tool);
                let output = shown.frames(size);
                let wheel = bounds(&output, tr("color-current")).expect("the colour wheel");
                wheels.push((tool, wheel));
            }
            let (_, first) = wheels[0];
            for (tool, wheel) in &wheels {
                assert!(
                    (wheel.y0 - first.y0).abs() < 0.5 && (wheel.y1 - first.y1).abs() < 0.5,
                    "{size:?}: the wheel at {wheel:?} with {tool:?}, at {first:?} with the pen"
                );
            }
        }
    }

    #[test]
    fn presets_precede_the_brush_controls() {
        use crate::i18n::tr;
        let mut shown = Shown::new();
        let output = shown.frames([1600.0, 1000.0]);
        let preset = bounds(&output, tr("ink-pen")).unwrap();
        let size = bounds(&output, tr("brush-size")).unwrap();
        assert!(preset.y1 <= size.y0, "{preset:?} {size:?}");
        for id in ["stabilization-speed", "antialiasing-name"] {
            let option = bounds(&output, tr(id)).unwrap();
            assert!(
                option.y0 >= size.y1 && (option.x0 - size.x0).abs() < 1.,
                "{id}: {option:?} {size:?}"
            );
        }
    }

    #[test]
    fn a_long_preset_name_keeps_the_size_control_inside_a_short_dock() {
        use crate::i18n::tr;
        let mut shown = Shown::new();
        let size = [1152.0, 576.0];
        let before = bounds(&shown.frames(size), tr("brush-size")).unwrap();
        let name = "M".repeat(ugu_core::document::limits::LAYER_NAME_CHARS);
        let tip = ugu_io::import::from_rgba([2, 2], [0, 0, 0, 255].repeat(4), [512, 512]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, name.clone(), tip);
        let preset = mine.preset;
        shown.canvas.tools_mut().mine.push(mine);
        shown.canvas.choose_preset(ugu_session::Tool::Pen, preset);
        let output = shown.frames(size);
        let header = bounds(&output, &name).unwrap();
        let after = bounds(&output, tr("brush-size")).unwrap();
        assert!(header.x1 <= before.x1, "{header:?} {before:?}");
        assert_eq!(after.x1, before.x1);
    }

    #[test]
    fn small_windows_show_the_wheel_the_brush_size_and_the_layer_buttons() {
        use crate::i18n::tr;
        // 1920 by 1080 at 150%: the first window, and about it maximized.
        for size in [[1152.0, 576.0], [1280.0, 656.0]] {
            let mut shown = Shown::new();
            let output = shown.frames(size);
            let status =
                egui::containers::panel::PanelState::load(&shown.ctx, egui::Id::new("status"))
                    .expect("the status bar")
                    .outer_rect;
            let bottom = f64::from(status.top());
            let wheel = bounds(&output, tr("color-current")).expect("the colour wheel");
            let width = bounds(&output, tr("brush-size")).expect("the brush size");
            let add = bounds(&output, tr("layer-add")).expect("the add layer button");
            assert!(
                wheel.y1 <= bottom,
                "{size:?}: the wheel at {wheel:?}, the status bar from {bottom}"
            );
            assert!(
                width.y1 <= wheel.y0,
                "{size:?}: the brush size at {width:?}, the wheel at {wheel:?}"
            );
            assert!(
                add.y1 <= bottom,
                "{size:?}: add layer at {add:?}, the status bar from {bottom}"
            );
        }
    }
}
