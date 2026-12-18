// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The layer dock, after 2.2.13's: rows with a thumbnail, "opacity  blend"
//! over the name, and visibility and wobble toggles; two rows of buttons; and
//! the current layer's blend mode, group, clipping, reference flag and
//! opacity. Layers move by dragging, into a group by dropping on it, and
//! are renamed by double-click or F2. Groups also fold, which 2.2.13's list
//! did not.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{Color32, CornerRadius, FontId, Rect, Sense, Stroke, Ui, Vec2};
use ugu_core::command;
use ugu_core::document::limits::OUTLINE_WIDTH;
use ugu_core::document::{Document, Layer, LayerId, LayerKind};
use ugu_core::edit::{EditError, Outcome};
use ugu_core::filter::Effect;
use ugu_core::ops::{Blend, MergeRefusal, Outline, Rgba8, Wobble};
use ugu_core::selection::Combine;
use ugu_session::Session;

use crate::canvas::Canvas;
use crate::i18n::{tr, tr_with};
use crate::icons::{self, Glyph};
use crate::shortcuts::Keymap;
use crate::theme;
use crate::widgets;

mod commands;

const ROW: f32 = 56.0;
/// As Photoshop starts a layer's Stroke, and seen on any picture.
const NEW_OUTLINE: Outline = Outline {
    width: 3.0,
    color: Rgba8([255, 0, 0, 255]),
};
const INDENT: f32 = 14.0;
const THUMB: Vec2 = Vec2::new(48.0, 32.0);

/// A layer's value while a control changes it, before it is committed.
struct Draft<T> {
    layer: LayerId,
    /// The document's value this started from.
    from: T,
    value: T,
}

/// The value a control shows for `layer`: the one being changed, or the
/// document's when the layer or its value is no longer what the change
/// started from, as after an undo.
fn draft<T: Clone + PartialEq>(slot: &mut Option<Draft<T>>, layer: LayerId, from: T) -> &mut T {
    let draft = match slot.take() {
        Some(draft) if draft.layer == layer && draft.from == from => draft,
        _ => Draft {
            layer,
            from: from.clone(),
            value: from,
        },
    };
    &mut slot.insert(draft).value
}

#[derive(Default)]
pub struct LayerDock {
    folded: HashSet<LayerId>,
    /// The layer being renamed and the text so far.
    renaming: Option<(LayerId, String)>,
    /// Opacity being dragged, committed when the drag ends.
    opacity: Option<Draft<f32>>,
    /// Outline width being dragged, committed when the drag ends.
    outline_width: Option<Draft<f32>>,
    /// Outline colour being picked, committed when the pointer lets go.
    outline_color: Option<Draft<[u8; 4]>>,
    outline_picking: Option<LayerId>,
    layer_color: Option<Draft<ugu_core::ops::LayerColor>>,
    color_picking: Option<(LayerId, usize)>,
    /// A filter's effect being changed, committed when the pointer lets go.
    effect: Option<Draft<Effect>>,
    /// The filter controls' choices for the layer they were last shown for.
    filter_editor: Option<(LayerId, super::filter::Editor)>,
    /// The layer being dragged in the list.
    dragging: Option<LayerId>,
    thumbnails: HashMap<LayerId, Thumbnail>,
    /// Space required by the command rows above and detail controls below the list.
    above: f32,
    below: f32,
    /// Space the selection summary replaces when extending a selection.
    single_below: f32,
    /// Other documents' folded groups, by generation, while another is shown.
    folded_elsewhere: HashMap<u64, HashSet<LayerId>>,
}

/// A layer's thumbnail: premultiplied pixels, what they were made from, and
/// the texture showing them on the paper colour.
struct Thumbnail {
    key: u64,
    size: [usize; 2],
    pixels: Arc<Vec<u8>>,
    /// The background colour the texture shows them on.
    paper: [u8; 4],
    texture: egui::TextureHandle,
}

/// `pixels` over the paper colour, for showing, and where the paper is not
/// opaque over the checkerboard the canvas shows, in squares of 4 pixels.
fn on_paper(pixels: &[u8], size: [usize; 2], paper: [u8; 4]) -> egui::ColorImage {
    let paper_alpha = f32::from(paper[3]) / 255.0;
    let rgba: Vec<u8> = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(index, pixel)| {
            let (x, y) = (index % size[0].max(1), index / size[0].max(1));
            let light = if (x / 4 + y / 4) % 2 == 0 {
                255.0
            } else {
                204.0
            };
            let rest = 1.0 - f32::from(pixel[3]) / 255.0;
            let under = rest * (1.0 - paper_alpha);
            let mix = |channel: usize| {
                (f32::from(pixel[channel])
                    + f32::from(paper[channel]) * paper_alpha * rest
                    + light * under)
                    .round()
                    .min(255.0) as u8
            };
            [mix(0), mix(1), mix(2), 255]
        })
        .collect();
    egui::ColorImage::from_rgba_unmultiplied(size, &rgba)
}

/// Where a dragged layer would land.
#[derive(Clone, Copy, PartialEq)]
enum Drop {
    Above(LayerId),
    Below(LayerId),
    Into(LayerId),
}

// Below an open group header is the top of its child list. The same
// location on a folded row is outside the group.
fn drop_at(id: LayerId, folded: Option<bool>, t: f32) -> Drop {
    match folded {
        Some(false) if t >= 0.3 => Drop::Into(id),
        Some(true) if (0.3..0.7).contains(&t) => Drop::Into(id),
        _ if t < 0.5 => Drop::Above(id),
        _ => Drop::Below(id),
    }
}

struct Row {
    id: LayerId,
    name: String,
    depth: usize,
    visible: bool,
    opacity: f32,
    blend: Blend,
    /// For a group, whether it is folded.
    folded: Option<bool>,
    clipped: bool,
    reference: bool,
    locked: bool,
    alpha_locked: bool,
    /// Locked by a group holding it rather than by itself.
    locked_by_group: bool,
    /// For a paint layer, whether it wobbles.
    wobbles: Option<bool>,
    /// Whether it has keys, and whether it is an animation folder.
    keyed: bool,
    folder: bool,
    /// Non-destructive layer mask state: `Some(enabled)` when masked.
    mask: Option<bool>,
}

fn blend_name(blend: Blend) -> &'static str {
    match blend {
        Blend::Normal => tr("blend-normal"),
        Blend::Darken => tr("blend-darken"),
        Blend::Multiply => tr("blend-multiply"),
        Blend::ColorBurn => tr("blend-color-burn"),
        Blend::LinearBurn => tr("blend-linear-burn"),
        Blend::Lighten => tr("blend-lighten"),
        Blend::Screen => tr("blend-screen"),
        Blend::ColorDodge => tr("blend-color-dodge"),
        Blend::Add => tr("blend-add"),
        Blend::AddGlow => tr("blend-add-glow"),
        Blend::Overlay => tr("blend-overlay"),
        Blend::SoftLight => tr("blend-soft-light"),
        Blend::HardLight => tr("blend-hard-light"),
        Blend::Hue => tr("blend-hue"),
        Blend::Saturation => tr("blend-saturation"),
        Blend::Color => tr("blend-color"),
        Blend::Luminosity => tr("blend-luminosity"),
        Blend::Through => tr("blend-through"),
    }
}

fn flatten(
    document: &Document,
    layers: &[Layer],
    depth: usize,
    folded: &HashSet<LayerId>,
    rows: &mut Vec<Row>,
) {
    for layer in layers.iter().rev() {
        let fold = folded.contains(&layer.id);
        rows.push(Row {
            id: layer.id,
            name: layer.name.clone(),
            depth,
            visible: layer.visible,
            opacity: layer.opacity(),
            blend: layer.blend(),
            folded: matches!(layer.kind, LayerKind::Group(_)).then_some(fold),
            clipped: layer.clip_to_below(),
            reference: layer.reference,
            locked: layer.locked,
            alpha_locked: matches!(&layer.kind, LayerKind::Paint(paint) if paint.alpha_locked()),
            locked_by_group: !layer.locked && document.locked(layer.id),
            wobbles: match &layer.kind {
                LayerKind::Paint(paint) => {
                    Some(paint.wobble.unwrap_or(document.wobble).amount > 0.0)
                }
                LayerKind::Group(_) | LayerKind::Filter(_) => None,
            },
            keyed: !layer.keys().is_empty(),
            folder: layer.cels().is_some(),
            mask: layer.mask.as_ref().map(|m| m.enabled),
        });
        if let LayerKind::Group(group) = &layer.kind
            && !fold
        {
            flatten(document, &group.children, depth + 1, folded, rows);
        }
    }
}

/// Why `id` cannot be merged down, in 2.2.13's words, or `None`.
fn merge_refusal(document: &Document, id: LayerId) -> Option<&'static str> {
    Some(match command::merge_down(document, id).err()? {
        EditError::Merge(MergeRefusal::Outline | MergeRefusal::Blend | MergeRefusal::Clipping) => {
            tr("merge-properties")
        }
        EditError::Merge(MergeRefusal::Mask) => tr("merge-mask"),
        EditError::Merge(MergeRefusal::CanvasChange) => tr("merge-canvas-change"),
        EditError::Merge(MergeRefusal::CanvasEpoch) => tr("merge-epoch"),
        EditError::Merge(MergeRefusal::Animated) => tr("merge-animated"),
        EditError::Locked(_) => tr("edit-locked"),
        _ => {
            let paint = |id: LayerId| {
                matches!(
                    document.layer(id).map(|layer| &layer.kind),
                    Some(LayerKind::Paint(_))
                )
            };
            let below = document.position(id).and_then(|(parent, index)| {
                Some(
                    command::siblings(document, parent)?
                        .get(index.checked_sub(1)?)?
                        .id,
                )
            });
            if !paint(id) {
                tr("merge-select-paint")
            } else if !below.is_some_and(paint) {
                tr("merge-no-paint-below")
            } else {
                tr("merge-properties")
            }
        }
    })
}

/// The groups `id` can move into: all but itself and what it holds.
fn groups_outside(layers: &[Layer], id: LayerId, groups: &mut Vec<(LayerId, String)>) {
    for layer in layers.iter().rev() {
        if layer.id == id {
            continue;
        }
        if let LayerKind::Group(group) = &layer.kind {
            groups.push((layer.id, layer.name.clone()));
            groups_outside(&group.children, id, groups);
        }
    }
}

fn copy_name(name: &str) -> String {
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("name", name.to_owned());
    tr_with("layer-copy-name", &args)
}

/// What the layer buttons, the Layer menu and their keys do to the current
/// layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerAction {
    Add,
    AddGroup,
    AddMask(bool),
    AddGradientMap,
    AddScreentone,
    AddHueSaturation,
    AddBrightnessContrast,
    AddLevelCorrection,
    AddToneCurve,
    AddColorBalance,
    AddGaussianBlur,
    Ungroup,
    Duplicate,
    MergeDown,
    Up,
    Down,
    ShowOrHide,
    Lock,
    Delete,
}

/// Whether `action` can be done to the selected layer(s) now.
pub fn can(action: LayerAction, canvas: &Canvas) -> bool {
    let session = canvas.session();
    let document = session.document();
    let current = session.current_layer();
    let single = session.selected_layers().len() <= 1;
    let Some(layer) = document.layer(current) else {
        return matches!(
            action,
            LayerAction::Add
                | LayerAction::AddGroup
                | LayerAction::AddGradientMap
                | LayerAction::AddScreentone
                | LayerAction::AddHueSaturation
                | LayerAction::AddBrightnessContrast
                | LayerAction::AddLevelCorrection
                | LayerAction::AddToneCurve
                | LayerAction::AddColorBalance
                | LayerAction::AddGaussianBlur
        );
    };
    match action {
        LayerAction::AddGroup => session.can_add_group(),
        LayerAction::AddMask(from_selection) => {
            !document.locked(current)
                && layer.mask.is_none()
                && (!from_selection || session.selection().is_some())
        }
        LayerAction::Add
        | LayerAction::AddGradientMap
        | LayerAction::AddScreentone
        | LayerAction::AddHueSaturation
        | LayerAction::AddBrightnessContrast
        | LayerAction::AddLevelCorrection
        | LayerAction::AddToneCurve
        | LayerAction::AddColorBalance
        | LayerAction::AddGaussianBlur
        | LayerAction::ShowOrHide
        | LayerAction::Lock => true,
        LayerAction::Ungroup => single && command::ungroup_target(layer).is_ok(),
        LayerAction::Duplicate => single && session.can_duplicate_layer(),
        LayerAction::MergeDown => single && merge_refusal(document, current).is_none(),
        LayerAction::Up => session.can_move_layer(1),
        LayerAction::Down => session.can_move_layer(-1),
        LayerAction::Delete => session.can_remove_layer(),
    }
}

pub(super) fn selection_locked(canvas: &Canvas) -> bool {
    let session = canvas.session();
    let ids = session.selected_layers();
    !ids.is_empty()
        && ids.iter().all(|&id| {
            session
                .document()
                .layer(id)
                .is_some_and(|layer| layer.locked)
        })
}

/// Does `action` to the selected layer(s) as one step, or says why not.
pub fn run(action: LayerAction, canvas: &mut Canvas) {
    let result = match action {
        LayerAction::Add => {
            tracing::info!("layer added");
            canvas.edit(Session::add_layer)
        }
        LayerAction::AddGroup => canvas.edit(Session::add_group),
        LayerAction::AddMask(from_selection) => return canvas.create_layer_mask(from_selection),
        LayerAction::AddGradientMap => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_gradient_map()))
        }
        LayerAction::AddScreentone => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_screentone()))
        }
        LayerAction::AddHueSaturation => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_hue_saturation()))
        }
        LayerAction::AddBrightnessContrast => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_brightness_contrast()))
        }
        LayerAction::AddLevelCorrection => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_level_correction()))
        }
        LayerAction::AddToneCurve => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_tone_curve()))
        }
        LayerAction::AddColorBalance => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_color_balance()))
        }
        LayerAction::AddGaussianBlur => {
            canvas.edit(|session| session.add_filter_layer(Effect::new_gaussian_blur()))
        }
        LayerAction::Ungroup => canvas.edit(Session::ungroup),
        LayerAction::Duplicate => canvas.edit(|session| session.duplicate_layer(copy_name)),
        LayerAction::MergeDown => return canvas.merge_down(),
        LayerAction::Up => canvas.edit(|session| session.move_layer(1)),
        LayerAction::Down => canvas.edit(|session| session.move_layer(-1)),
        LayerAction::ShowOrHide => {
            let id = canvas.session().current_layer();
            let ids: Vec<LayerId> = canvas.session().selected_layers().to_vec();
            let Some(shown) = canvas
                .session()
                .document()
                .layer(id)
                .map(|layer| !layer.visible)
            else {
                return;
            };
            canvas.edit(|session| {
                session.update_layers(&ids, "Show or hide layer", |layer| layer.visible = shown)
            })
        }
        LayerAction::Lock => {
            let locked = !selection_locked(canvas);
            let ids = canvas.session().selected_layers().to_vec();
            canvas.edit(|session| {
                session.update_layers(&ids, "Lock layer", |layer| layer.locked = locked)
            })
        }
        LayerAction::Delete => canvas.edit(Session::remove_layer),
    };
    canvas.report(result);
}

pub(super) fn toggle_clip(canvas: &mut Canvas) {
    let session = canvas.session();
    let current = session.current_layer();
    let Some(layer) = session.document().layer(current) else {
        return;
    };
    let clip = !layer.clip_to_below();
    let result = canvas.edit(|session| {
        session.update_layer(current, "Change layer clipping", |layer| {
            match &mut layer.kind {
                LayerKind::Paint(paint) => paint.clip_to_below = clip,
                LayerKind::Group(group) => group.clip_to_below = clip,
                LayerKind::Filter(filter) => filter.clip_to_below = clip,
            }
        })
    });
    canvas.report(result);
}

impl LayerDock {
    pub(super) fn select_neighbor(&self, canvas: &mut Canvas, above: bool) {
        let session = canvas.session();
        let doc = session.document();
        let mut rows = Vec::new();
        flatten(doc, &doc.layers, 0, &self.folded, &mut rows);
        if let Some(index) = rows
            .iter()
            .position(|row| row.id == session.current_layer())
            && let Some(i) = index.checked_add_signed(if above { -1 } else { 1 })
            && let Some(row) = rows.get(i)
        {
            canvas.edit_settled(|session| session.select_layer(row.id));
        }
    }

    /// Drops the thumbnail textures, which a new GPU device does not have;
    /// they are made again from the canvas's thumbnails.
    pub fn forget_textures(&mut self) {
        self.thumbnails.clear();
    }

    /// Brings the thumbnails up to date with the canvas's, groups made from
    /// their children.
    fn refresh_thumbnails(&mut self, ctx: &egui::Context, canvas: &Canvas) {
        let document = canvas.session().document();
        let paper = document.background.0;
        self.refresh(ctx, canvas, &document.layers, paper);
        self.thumbnails
            .retain(|id, _| document.layer(*id).is_some());
        // A new background changes no layer, so its thumbnails are shown on
        // it again from the pixels they keep.
        for thumbnail in self.thumbnails.values_mut() {
            if thumbnail.paper != paper {
                let image = on_paper(&thumbnail.pixels, thumbnail.size, paper);
                thumbnail.texture.set(image, egui::TextureOptions::LINEAR);
                thumbnail.paper = paper;
            }
        }
    }

    fn refresh(&mut self, ctx: &egui::Context, canvas: &Canvas, layers: &[Layer], paper: [u8; 4]) {
        for layer in layers {
            let made = match &layer.kind {
                LayerKind::Paint(_) => canvas.thumbnail(layer.id).and_then(|(revision, pixmap)| {
                    if self
                        .thumbnails
                        .get(&layer.id)
                        .is_some_and(|thumbnail| thumbnail.key == revision)
                    {
                        return None;
                    }
                    let size = [usize::from(pixmap.width()), usize::from(pixmap.height())];
                    Some((revision, size, pixmap.data_as_u8_slice().to_vec()))
                }),
                LayerKind::Group(group) => {
                    self.refresh(ctx, canvas, &group.children, paper);
                    canvas.thumbnail(layer.id).and_then(|(key, pixmap)| {
                        if self
                            .thumbnails
                            .get(&layer.id)
                            .is_some_and(|thumbnail| thumbnail.key == key)
                        {
                            return None;
                        }
                        let size = [usize::from(pixmap.width()), usize::from(pixmap.height())];
                        Some((key, size, pixmap.data_as_u8_slice().to_vec()))
                    })
                }
                LayerKind::Filter(filter) => {
                    let key = canvas.session().layer_revisions().of(layer.id);
                    let shown = self
                        .thumbnails
                        .get(&layer.id)
                        .is_some_and(|thumbnail| thumbnail.key == key);
                    (!shown).then(|| {
                        let (size, pixels) = super::filter::swatch(&filter.effect);
                        (key, size, pixels)
                    })
                }
            };
            if let Some((key, size, pixels)) = made {
                let image = on_paper(&pixels, size, paper);
                let options = egui::TextureOptions::LINEAR;
                match self.thumbnails.get_mut(&layer.id) {
                    Some(thumbnail) => {
                        thumbnail.texture.set(image, options);
                        thumbnail.key = key;
                        thumbnail.size = size;
                        thumbnail.pixels = Arc::new(pixels);
                        thumbnail.paper = paper;
                    }
                    None => {
                        let texture =
                            ctx.load_texture(format!("layer {}", layer.id.0), image, options);
                        self.thumbnails.insert(
                            layer.id,
                            Thumbnail {
                                key,
                                size,
                                pixels: Arc::new(pixels),
                                paper,
                                texture,
                            },
                        );
                    }
                }
            }
        }
    }

    /// Drops what was under way in document `from`'s list and keeps its
    /// folded groups for when it is shown again, as `to` is now. Layer ids
    /// are a document's own, so nothing else carries over.
    pub fn switch_document(&mut self, from: u64, to: u64) {
        let folded = std::mem::take(&mut self.folded);
        if !folded.is_empty() {
            self.folded_elsewhere.insert(from, folded);
        }
        self.folded = self.folded_elsewhere.remove(&to).unwrap_or_default();
        self.renaming = None;
        self.opacity = None;
        self.outline_width = None;
        self.outline_color = None;
        self.outline_picking = None;
        self.layer_color = None;
        self.color_picking = None;
        self.effect = None;
        self.filter_editor = None;
        self.dragging = None;
        self.thumbnails.clear();
        self.single_below = 0.;
    }

    /// Forgets the folded groups of documents no longer open.
    pub fn keep_documents(&mut self, open: &[u64]) {
        self.folded_elsewhere
            .retain(|generation, _| open.contains(generation));
    }

    /// Leave at least two layers visible between the controls.
    pub fn least_height(&self) -> f32 {
        self.above + ROW * 2.0 + self.below
    }

    pub fn show(&mut self, ui: &mut Ui, canvas: &mut Canvas, keys: &Keymap) {
        // Rows are drawn before what is done to them is applied, so a change
        // needs another frame to show, on screen and to screen readers.
        let state = |dock: &Self, canvas: &Canvas| {
            (
                canvas.session().revision(),
                canvas.session().current_layer(),
                canvas.session().editing_mask(),
                canvas.session().selected_layers().len(),
                dock.folded.len(),
                dock.renaming.as_ref().map(|(id, _)| *id),
            )
        };
        let before = state(self, canvas);
        self.draw(ui, canvas, keys);
        if state(self, canvas) != before {
            ui.ctx().request_repaint();
        }
    }

    fn draw(&mut self, ui: &mut Ui, canvas: &mut Canvas, keys: &Keymap) {
        let top = ui.cursor().top();
        let target = canvas.session().current_layer();
        let (color, outline) = ui
            .scope(|ui| {
                ui.spacing_mut().item_spacing.y = 2.;
                let toggles = self.header(ui, canvas, target);
                if let Some(action) = commands::show(ui, canvas, keys) {
                    self.finish_rename(canvas);
                    run(action, canvas);
                }
                toggles
            })
            .inner;
        let above = ui.cursor().top() - top;
        if above != self.above {
            self.above = above;
            ui.ctx().request_repaint();
        }
        self.refresh_thumbnails(ui.ctx(), canvas);
        let current = canvas.session().current_layer();
        let mut rows = Vec::new();
        let document = canvas.session().document();
        flatten(document, &document.layers, 0, &self.folded, &mut rows);
        let visible_order: Vec<LayerId> = rows.iter().map(|row| row.id).collect();
        let dragged_ids: Vec<LayerId> = self.dragging.map_or_else(Vec::new, |dragged| {
            if canvas.session().is_layer_selected(dragged)
                && canvas.session().selected_layers().len() > 1
            {
                canvas.session().top_selected_layers()
            } else {
                vec![dragged]
            }
        });

        let list_height = (ui.available_height() - self.below).max(ROW * 2.0);
        let mut drop = None;
        egui::ScrollArea::vertical()
            .id_salt("layer-list")
            .max_height(list_height)
            .min_scrolled_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for row in &rows {
                    let selected = canvas.session().is_layer_selected(row.id);
                    let active = row.id == current;
                    if let Some(target) = self.row(
                        ui,
                        canvas,
                        row,
                        selected,
                        active,
                        &visible_order,
                        &dragged_ids,
                    ) {
                        drop = Some(target);
                    }
                }
            });
        if let Some(target) = drop
            && let Some(dragged) = self.dragging.take()
        {
            let ids = if canvas.session().is_layer_selected(dragged)
                && canvas.session().selected_layers().len() > 1
            {
                canvas.session().top_selected_layers()
            } else {
                vec![dragged]
            };
            let result = canvas.edit(|session| move_many_by_drop(session, &ids, target));
            canvas.report(result);
        }
        if ui.input(|input| input.pointer.any_released()) {
            self.dragging = None;
        }

        let list_end = ui.cursor().top();
        ui.add_space(theme::space::XS);
        let current = canvas.session().current_layer();
        self.details(
            ui,
            canvas,
            current,
            color && current == target,
            outline && current == target,
        );
        let measured = ui.cursor().top() - list_end;
        if canvas.session().selected_layers().len() <= 1 {
            self.single_below = measured;
        }
        let below = measured.max(self.single_below);
        if below > measured {
            ui.add_space(below - measured);
        }
        if below != self.below {
            self.below = below;
            ui.ctx().request_repaint();
        }
    }

    // Other controls can run before the row receives its focus loss.
    // Include the pending rename even if it is the document's first edit.
    pub(super) fn pending_rename(&self, canvas: &Canvas) -> Option<(LayerId, String)> {
        let (id, text) = self.renaming.as_ref()?;
        let edited: String = text
            .trim()
            .chars()
            .take(ugu_core::document::limits::LAYER_NAME_CHARS)
            .collect();
        let layer = canvas.session().document().layer(*id)?;
        (!edited.is_empty() && layer.name != edited).then_some((*id, edited))
    }

    pub(super) fn finish_rename(&mut self, canvas: &mut Canvas) {
        let change = self.pending_rename(canvas);
        self.renaming = None;
        if let Some((id, edited)) = change {
            canvas.rename_layer(id, edited);
            tracing::info!("layer renamed");
        }
    }

    /// Draws one row and handles what is done to it; returns a drop target
    /// when a dragged layer is let go over it.
    #[allow(clippy::too_many_arguments)]
    fn row(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        row: &Row,
        selected: bool,
        active: bool,
        visible_order: &[LayerId],
        dragged_ids: &[LayerId],
    ) -> Option<Drop> {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ROW),
            Sense::click_and_drag(),
        );
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &row.name)
        });
        let painter = ui.painter_at(rect);
        let card = rect.shrink2(egui::vec2(4.0, 2.0));
        if selected {
            painter.rect_filled(
                card,
                CornerRadius::same(theme::radius::CONTROL),
                theme::control(),
            );
            let bar = Rect::from_center_size(
                egui::pos2(card.left() + 4.0 + 1.5, card.center().y),
                egui::vec2(3.0, 20.0),
            );
            let bar_color = if active {
                theme::accent()
            } else {
                theme::accent().gamma_multiply(0.55)
            };
            painter.rect_filled(bar, CornerRadius::same(2), bar_color);
        } else if response.hovered() {
            painter.rect_filled(
                card,
                CornerRadius::same(theme::radius::CONTROL),
                theme::hover(),
            );
        }
        // The painter is clipped to the row, so the ring goes inside.
        if response.has_focus() {
            painter.rect_stroke(
                card,
                CornerRadius::same(theme::radius::CONTROL),
                Stroke::new(1.0, theme::accent_ink()),
                egui::StrokeKind::Inside,
            );
        }
        let dim = |color: Color32| {
            if row.visible {
                color
            } else {
                color.gamma_multiply(0.4)
            }
        };

        // Fold toggle for groups, then the thumbnail, indented by depth.
        let mut toggles_hit = false;
        let left = card.left() + 13.0 + row.depth as f32 * INDENT;
        if let Some(folded) = row.folded {
            let fold =
                Rect::from_center_size(egui::pos2(left + 2.0, card.center().y), Vec2::splat(14.0));
            let fold_response = ui.interact(fold, response.id.with("fold"), Sense::click());
            toggles_hit |= fold_response.hovered()
                || fold_response.clicked()
                || ui.ctx().is_being_dragged(fold_response.id);
            let glyph = if folded {
                Glyph::ExpandGroup
            } else {
                Glyph::MoveDown
            };
            icons::paint(&painter, fold, glyph, theme::muted(), 0.0);
            if fold_response.has_focus() {
                crate::widgets::focus_ring(&painter, fold, theme::radius::SMALL);
            }
            fold_response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    true,
                    if folded {
                        tr("group-unfold")
                    } else {
                        tr("group-fold")
                    },
                )
            });
            if fold_response.clicked() && !self.folded.remove(&row.id) {
                self.folded.insert(row.id);
            }
        }
        let thumb = Rect::from_min_size(
            egui::pos2(left + 12.0, card.center().y - THUMB.y / 2.0),
            THUMB,
        );
        painter.rect_filled(
            thumb,
            CornerRadius::same(theme::radius::SMALL),
            dim(theme::base()),
        );
        if let Some(thumbnail) = self.thumbnails.get(&row.id) {
            let [width, height] = thumbnail.size.map(|edge| edge as f32);
            let scale = (thumb.width() / width).min(thumb.height() / height);
            let shown =
                Rect::from_center_size(thumb.center(), egui::vec2(width * scale, height * scale));
            let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(thumbnail.texture.id(), shown, uv, dim(Color32::WHITE));
        }
        painter.rect_stroke(
            thumb,
            CornerRadius::same(theme::radius::SMALL),
            Stroke::new(1.0, theme::border()),
            egui::StrokeKind::Inside,
        );
        if row.wobbles.is_some() {
            ui.interact(thumb, response.id.with("thumbnail"), Sense::hover())
                .on_hover_text(tr("layer-select-drawn-tip"));
        }

        // Toggles on the right: visibility, and wobble for paint layers.
        let eye = Rect::from_center_size(
            egui::pos2(card.right() - 8.0 - 10.0, card.center().y),
            Vec2::splat(20.0),
        );
        let eye_response = ui.interact(eye.expand(3.0), response.id.with("eye"), Sense::click());
        let (glyph, ink) = if row.visible {
            (Glyph::EyeOpen, theme::muted())
        } else {
            (Glyph::EyeClosed, theme::disabled())
        };
        icons::paint(&painter, eye, glyph, ink, 0.0);
        if eye_response.has_focus() {
            crate::widgets::focus_ring(&painter, eye, theme::radius::SMALL);
        }
        eye_response.widget_info(|| {
            egui::WidgetInfo::selected(
                egui::WidgetType::Checkbox,
                true,
                row.visible,
                if row.visible {
                    tr("layer-visible")
                } else {
                    tr("layer-hidden")
                },
            )
        });
        if eye_response.clicked() {
            self.finish_rename(canvas);
            let (id, shown) = (row.id, !row.visible);
            let result = canvas.edit(|session| {
                session.update_layer(id, "Show or hide layer", |layer| layer.visible = shown)
            });
            canvas.report(result);
        }
        let mut text_right = eye.left() - 6.0;
        if let Some(wobbles) = row.wobbles {
            let wobble = Rect::from_center_size(
                egui::pos2(eye.left() - 6.0 - 9.0, card.center().y),
                Vec2::splat(18.0),
            );
            let wobble_response = ui.interact(
                wobble.expand(3.0),
                response.id.with("wobble"),
                Sense::click(),
            );
            toggles_hit |= wobble_response.hovered()
                || wobble_response.clicked()
                || ui.ctx().is_being_dragged(wobble_response.id);
            icons::paint(
                &painter,
                wobble,
                Glyph::Wobble,
                if wobbles {
                    theme::accent_ink()
                } else {
                    theme::disabled()
                },
                0.0,
            );
            if wobble_response.has_focus() {
                crate::widgets::focus_ring(&painter, wobble, theme::radius::SMALL);
            }
            wobble_response.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    true,
                    wobbles,
                    if wobbles {
                        tr("layer-wobbles")
                    } else {
                        tr("layer-still")
                    },
                )
            });
            if wobble_response.clicked() {
                self.finish_rename(canvas);
                let id = row.id;
                // Held still, or back to following the drawing.
                let result = canvas.edit(|session| {
                    session.update_layer(id, "Layer wobble", |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            paint.wobble = if wobbles {
                                Some(Wobble::classic(0.0))
                            } else {
                                None
                            };
                        }
                    })
                });
                canvas.report(result);
            }
            text_right = wobble.left() - 6.0;
        }
        // Clickable layer mask badge on the right when a layer carries a mask.
        if let Some(mask_enabled) = row.mask {
            let editing_this_mask =
                canvas.session().current_layer() == row.id && canvas.session().editing_mask();
            let badge = Rect::from_center_size(
                egui::pos2(text_right - 12.0, card.center().y),
                Vec2::splat(20.0),
            );
            let fill = if mask_enabled {
                egui::Color32::from_gray(235)
            } else {
                theme::control()
            };
            painter.rect_filled(badge, CornerRadius::same(3), fill);
            // Dark inner circle represents the mask silhouette.
            painter.circle_filled(
                badge.center(),
                5.5,
                if mask_enabled {
                    egui::Color32::from_gray(35)
                } else {
                    theme::disabled()
                },
            );
            if !mask_enabled {
                painter.line_segment(
                    [
                        badge.left_top() + Vec2::splat(3.0),
                        badge.right_bottom() - Vec2::splat(3.0),
                    ],
                    Stroke::new(1.8, egui::Color32::from_rgb(220, 75, 75)),
                );
            }
            let ring_color = if editing_this_mask {
                theme::accent()
            } else {
                theme::border()
            };
            let ring_width = if editing_this_mask { 2.0 } else { 1.0 };
            painter.rect_stroke(
                badge,
                CornerRadius::same(3),
                Stroke::new(ring_width, ring_color),
                egui::StrokeKind::Inside,
            );
            let editable = !(row.locked || row.locked_by_group);
            let mask_resp = ui
                .interact(badge, response.id.with("mask-badge"), Sense::click())
                .on_hover_text(if editable {
                    tr("layer-mask-edit-tip")
                } else {
                    tr("edit-locked")
                });
            toggles_hit |= mask_resp.hovered()
                || mask_resp.clicked()
                || ui.ctx().is_being_dragged(mask_resp.id);
            if mask_resp.has_focus() {
                crate::widgets::focus_ring(&painter, badge, theme::radius::SMALL);
            }
            mask_resp.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::WidgetType::Checkbox,
                    editable,
                    editing_this_mask,
                    tr("layer-mask-editing"),
                )
            });
            if mask_resp.clicked() {
                self.finish_rename(canvas);
                if !editable {
                    canvas.report(Err(EditError::Locked(row.id)));
                } else if canvas.session().current_layer() != row.id {
                    canvas.edit_settled(|session| session.select_layer(row.id));
                    if canvas.session().current_layer() == row.id {
                        canvas.set_editing_mask(true);
                    }
                } else {
                    canvas.set_editing_mask(!canvas.session().editing_mask());
                }
            }
            text_right = badge.left() - 6.0;
        }
        // Status marks are not buttons.
        for (shown, glyph, name, color) in [
            (
                row.alpha_locked,
                Glyph::AlphaLock,
                tr("alpha-lock"),
                theme::accent_ink(),
            ),
            (row.locked, Glyph::Lock, tr("layer-locked"), theme::muted()),
            (
                row.locked_by_group,
                Glyph::Lock,
                tr("layer-locked-by-group"),
                theme::disabled(),
            ),
            (row.keyed, Glyph::Key, tr("layer-keyed"), theme::muted()),
            (
                row.folder,
                Glyph::AnimationFolder,
                tr("layer-animation-folder"),
                theme::muted(),
            ),
        ] {
            if !shown {
                continue;
            }
            let mark = Rect::from_center_size(
                egui::pos2(text_right - 8.0, card.center().y),
                Vec2::splat(14.0),
            );
            icons::paint(&painter, mark, glyph, dim(color), 0.0);
            ui.interact(mark, response.id.with(name), Sense::hover())
                .on_hover_text(name)
                .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, name));
            text_right = mark.left() - 4.0;
        }

        // "opacity%  blend" over the name, with badges before the name; the
        // percent written as everywhere else, not 2.2.13's "100 %".
        let text_left = thumb.right() + 10.0;
        let percent = tr_with(
            "percent",
            &super::args([("value", format!("{:.0}", row.opacity * 100.0))]),
        );
        let meta = one_line(
            &painter,
            format!("{percent}  {}", blend_name(row.blend)),
            theme::SMALL,
            theme::muted(),
            text_right - text_left,
        );
        painter.galley(
            egui::pos2(text_left, card.center().y - 2.0 - meta.size().y),
            meta,
            theme::muted(),
        );
        let name_pos = egui::pos2(text_left, card.center().y + 1.0);
        let renaming = self.renaming.as_ref().is_some_and(|(id, _)| *id == row.id);
        if renaming {
            let field_rect = Rect::from_min_max(
                egui::pos2(text_left - 4.0, name_pos.y - 2.0),
                egui::pos2(text_right, name_pos.y + 20.0),
            );
            let (_, text) = self.renaming.as_mut().expect("renaming");
            let field = ui.put(
                field_rect,
                egui::TextEdit::singleline(text).id_salt("layer-rename"),
            );
            if !field.has_focus() && !field.lost_focus() {
                field.request_focus();
            }
            let cancel = ui.input(|input| input.key_pressed(egui::Key::Escape));
            if cancel {
                self.renaming = None;
            } else if field.lost_focus() {
                self.finish_rename(canvas);
            }
        } else {
            let mut x = text_left;
            if row.folded.is_some() {
                let group = painter.layout_no_wrap(
                    "G".into(),
                    FontId::proportional(theme::BODY),
                    theme::accent_ink(),
                );
                x += group.size().x + 5.;
                painter.galley(name_pos, group, theme::accent_ink());
            }
            for (shown, glyph, key) in [
                (row.clipped, Glyph::LayerClip, "clip"),
                (row.reference, Glyph::Reference, "reference"),
            ] {
                if shown {
                    let mark =
                        Rect::from_min_size(egui::pos2(x, name_pos.y + 1.), Vec2::splat(14.));
                    icons::paint(&painter, mark, glyph, dim(theme::accent_ink()), 0.);
                    ui.interact(mark, response.id.with(key), Sense::hover())
                        .on_hover_text(tr(key))
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, tr(key))
                        });
                    x += 17.;
                }
            }
            let name_color = if row.visible {
                theme::text()
            } else {
                theme::muted()
            };
            let galley = one_line(
                &painter,
                row.name.clone(),
                theme::BODY,
                name_color,
                text_right - x,
            );
            painter.galley(egui::pos2(x, name_pos.y), galley, name_color);
        }

        toggles_hit |= eye_response.hovered()
            || eye_response.clicked()
            || ui.ctx().is_being_dragged(eye_response.id);
        // Over the canvas, Space pans instead. Check Space before `clicked()`
        // because egui reports Space on a focused clickable row as a click,
        // which would collapse a multi-layer selection even when panning.
        let over_canvas = ui.ctx().pointer_hover_pos().is_some_and(|pos| {
            let ppp = ui.ctx().pixels_per_point();
            canvas.contains([f64::from(pos.x * ppp), f64::from(pos.y * ppp)])
        });
        let space = response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Space));
        let space_toggle = selected && space && !over_canvas;
        let on_thumbnail = response
            .interact_pointer_pos()
            .is_some_and(|at| thumb.contains(at));
        let modifiers = click_modifiers(ui);
        if space_toggle {
            self.finish_rename(canvas);
            let ids: Vec<LayerId> = canvas.session().selected_layers().to_vec();
            let shown = !row.visible;
            let result = canvas.edit(|session| {
                session.update_layers(&ids, "Show or hide layer", |layer| layer.visible = shown)
            });
            canvas.report(result);
        } else if !space && response.clicked() && !toggles_hit && on_thumbnail && modifiers.command
        {
            self.finish_rename(canvas);
            // As in Clip Studio Paint, and the current layer stays.
            let combine = match (modifiers.shift, modifiers.alt) {
                (true, true) if canvas.clip_studio => Combine::Intersect,
                (true, false) => Combine::Add,
                (false, true) => Combine::Subtract,
                _ => Combine::Replace,
            };
            canvas.select_drawn(row.id, combine);
        } else if !space
            && response.clicked()
            && !toggles_hit
            && !(selected
                && canvas.session().selected_layers().len() > 1
                && response.has_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter)))
        {
            let id = row.id;
            if modifiers.shift {
                canvas.edit_settled(|session| session.select_layer_range(id, visible_order));
            } else if modifiers.command {
                canvas.edit_settled(|session| session.toggle_layer_selected(id));
            } else {
                canvas.edit_settled(|session| session.select_layer(id));
            }
            // egui focuses only text fields on click; F2 and Space need the row.
            response.request_focus();
        }
        // Record after click handling so F2 yields to renaming on the very next
        // event after clicking an unfocused layer row. Read focus outside
        // `data_mut`, which acquires a write lock on `Memory`.
        if canvas.session().current_layer() == row.id {
            let row_focused = response.has_focus();
            ui.ctx().data_mut(|data| {
                if row_focused {
                    data.insert_temp(row_focus_id(), response.id);
                } else {
                    data.remove::<egui::Id>(row_focus_id());
                }
            });
        }
        if (response.double_clicked() && !toggles_hit)
            || (active
                && response.has_focus()
                && ui.input(|input| input.key_pressed(egui::Key::F2)))
        {
            self.renaming = Some((row.id, row.name.clone()));
        }

        // Dragging: where the pointer is in the row decides the drop.
        if response.drag_started() {
            self.dragging = Some(row.id);
        }
        let dragged = self.dragging?;
        if dragged == row.id
            || dragged_ids.contains(&row.id)
            || canvas
                .session()
                .document()
                .ancestors(row.id)
                .is_some_and(|ancestors| {
                    ancestors
                        .iter()
                        .any(|group| group.id == dragged || dragged_ids.contains(&group.id))
                })
        {
            return None;
        }
        let pointer = ui.input(|input| input.pointer.interact_pos())?;
        // Scrolled rows may extend underneath the controls above or below the list.
        if !rect.intersect(ui.clip_rect()).contains(pointer) {
            return None;
        }
        let t = (pointer.y - rect.top()) / rect.height();
        let target = drop_at(row.id, row.folded, t);
        let line = |y: f32| {
            Rect::from_min_max(
                egui::pos2(card.left() + 8.0, y - 1.0),
                egui::pos2(card.right() - 8.0, y + 1.0),
            )
        };
        match target {
            Drop::Above(_) => {
                painter.rect_filled(line(rect.top()), CornerRadius::same(1), theme::accent())
            }
            Drop::Below(_) => {
                painter.rect_filled(line(rect.bottom()), CornerRadius::same(1), theme::accent())
            }
            Drop::Into(_) if t >= 0.7 => {
                let mut marker = line(rect.bottom());
                marker.min.x = (left + INDENT).min(marker.max.x);
                painter.rect_filled(marker, CornerRadius::same(1), theme::accent())
            }
            Drop::Into(_) => painter.rect_stroke(
                card,
                CornerRadius::same(theme::radius::CONTROL),
                Stroke::new(2.0, theme::accent_ink()),
                egui::StrokeKind::Inside,
            ),
        };
        ui.input(|input| input.pointer.any_released())
            .then_some(target)
    }

    fn header(&mut self, ui: &mut Ui, canvas: &mut Canvas, current: LayerId) -> (bool, bool) {
        let selected_count = canvas.session().selected_layers().len();
        let single = selected_count <= 1;
        let document = canvas.session().document();
        let Some(layer) = document.layer(current) else {
            return (false, false);
        };
        let (opacity, blend, clipped, reference) = (
            layer.opacity(),
            layer.blend(),
            layer.clip_to_below(),
            layer.reference,
        );
        let locked = selection_locked(canvas);
        let is_group = matches!(layer.kind, LayerKind::Group(_));
        let is_paint = single && matches!(layer.kind, LayerKind::Paint(_));
        let alpha_lock = document.alpha_locked(current);
        let has_color = matches!(&layer.kind, LayerKind::Paint(p) if p.layer_color.is_some());
        let has_outline = matches!(&layer.kind, LayerKind::Paint(p) if p.outline.is_some());
        let editable = !document.locked(current);
        let modes: &[Blend] = if is_group {
            &Blend::GROUP_MODES
        } else {
            &Blend::LAYER_MODES
        };
        let mut chosen = blend;
        let shown = draft(&mut self.opacity, current, opacity);
        let mut percent = *shown * 100.0;

        let combined = ui.available_width() >= 206.;
        let slider = ui
            .add_enabled_ui(single, |ui| {
                let controls = |ui: &mut Ui| {
                    let width = if combined {
                        (ui.available_width() * 0.43).min(156.)
                    } else {
                        ui.available_width()
                    };
                    egui::ComboBox::from_id_salt("layer-blend")
                        .width(width)
                        .truncate()
                        .selected_text(blend_name(blend))
                        .show_ui(ui, |ui| {
                            for &each in modes {
                                widgets::choice(ui, &mut chosen, each, blend_name(each));
                            }
                        })
                        .response
                        .on_hover_text(tr("blend-mode-name"))
                        .widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::WidgetType::ComboBox,
                                true,
                                tr("blend-mode-name"),
                            )
                        });
                    widgets::ValueBar {
                        label: tr("opacity"),
                        name: tr("opacity"),
                        suffix: "%",
                        decimals: 0,
                        scale: widgets::Scale::Even,
                    }
                    .show(ui, &mut percent, 0.0..=100.0)
                };
                if combined {
                    ui.horizontal(controls).inner
                } else {
                    ui.vertical(controls).inner
                }
            })
            .inner;
        let value = percent.round() / 100.0;
        *shown = value;
        if chosen != blend {
            self.finish_rename(canvas);
            let result = canvas.edit(|session| {
                session.update_layer(current, "Change layer blend mode", |layer| match &mut layer
                    .kind
                {
                    LayerKind::Paint(paint) => paint.blend = chosen,
                    LayerKind::Group(group) => group.blend = chosen,
                    LayerKind::Filter(filter) => filter.blend = chosen,
                })
            });
            canvas.report(result);
        }

        // One undo step when the drag ends, as 2.2.13 commits on release.
        if (slider.drag_stopped() || (slider.changed() && !slider.dragged())) && value != opacity {
            self.finish_rename(canvas);
            let result = canvas.edit(|session| {
                session.update_layer(current, "Layer opacity", |layer| match &mut layer.kind {
                    LayerKind::Paint(paint) => paint.opacity = value,
                    LayerKind::Group(group) => group.opacity = value,
                    LayerKind::Filter(filter) => filter.opacity = value,
                })
            });
            canvas.report(result);
            self.opacity = None;
        }

        let [clip, mark, lock, alpha, color, outline] = ui
            .horizontal(|ui| {
                let mut strip = commands::Strip::new(ui);
                let mut toggle = |glyph, key, hint, checked, enabled| {
                    let (size, glyph_size) = strip.next(ui);
                    let name = tr(key);
                    let tip = format!("{name}\n{}", tr(hint));
                    ui.add_enabled_ui(enabled, |ui| {
                        widgets::sized_icon_toggle(
                            ui,
                            glyph,
                            glyph_size,
                            size,
                            name,
                            &tip,
                            checked && (single || glyph == Glyph::Lock),
                        )
                        .on_disabled_hover_text(&tip)
                        .clicked()
                    })
                    .inner
                };
                [
                    toggle(Glyph::LayerClip, "clip", "clip-tip", clipped, single),
                    toggle(
                        Glyph::Reference,
                        "reference",
                        "reference-tip",
                        reference,
                        is_paint,
                    ),
                    toggle(Glyph::Lock, "layer-lock", "layer-lock-tip", locked, true),
                    toggle(
                        Glyph::AlphaLock,
                        "alpha-lock",
                        "alpha-lock-tip",
                        alpha_lock,
                        is_paint && editable,
                    ),
                    toggle(
                        Glyph::LayerColor,
                        "layer-color",
                        "layer-color-tip",
                        has_color,
                        is_paint,
                    ),
                    toggle(
                        Glyph::Outline,
                        "layer-outline",
                        "layer-outline-tip",
                        has_outline,
                        is_paint,
                    ),
                ]
            })
            .inner;
        if clip || mark || lock || alpha || color || outline {
            self.finish_rename(canvas);
        }
        if clip {
            toggle_clip(canvas);
        }
        if mark {
            let result = canvas.edit(|session| {
                session.update_layer(current, "Reference layer", |layer| {
                    layer.reference = !reference
                })
            });
            canvas.report(result);
        }
        if lock {
            run(LayerAction::Lock, canvas);
        }
        if alpha {
            let result = canvas.edit(|session| session.set_alpha_lock(!alpha_lock));
            canvas.report(result);
        }

        (color, outline)
    }

    fn details(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        current: LayerId,
        color: bool,
        outline: bool,
    ) {
        let selected_count = canvas.session().selected_layers().len();
        if selected_count > 1 {
            let summary = tr_with(
                "layers-selected",
                &super::args([("count", selected_count.to_string())]),
            );
            ui.label(
                egui::RichText::new(summary)
                    .size(theme::SMALL)
                    .color(theme::muted()),
            );
            return;
        }
        let document = canvas.session().document();
        let parent = document.position(current).and_then(|(parent, _)| parent);
        let mut groups = Vec::new();
        groups_outside(&document.layers, current, &mut groups);

        let Some(layer) = document.layer(current) else {
            return;
        };
        let editable = !document.locked(current);
        let mask_state = layer.mask.as_ref().map(|m| m.enabled);
        let editing_mask = canvas.session().editing_mask();
        self.color_controls(ui, canvas, current, color);
        self.outline_controls(ui, canvas, current, outline);

        let mut target = parent;
        let shown = parent
            .and_then(|id| groups.iter().find(|(group, _)| *group == id))
            .map_or(tr("group-none"), |(_, name)| name.as_str());
        widgets::form_row(ui, tr("group"), |ui| {
            egui::ComboBox::from_id_salt("layer-group")
                .width(ui.available_width())
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    widgets::choice(ui, &mut target, None, tr("group-none"));
                    for (id, name) in &groups {
                        widgets::choice(ui, &mut target, Some(*id), name);
                    }
                })
                .response
                .widget_info(|| {
                    egui::WidgetInfo::labeled(egui::WidgetType::ComboBox, true, tr("group-parent"))
                });
        });
        if target != parent {
            let result = canvas.edit(|session| session.move_to_group(target));
            canvas.report(result);
        }

        if let Some(mask_enabled) = mask_state {
            ui.add_space(theme::space::XS);
            ui.add_enabled_ui(editable, |ui| {
                let mut edit_mode = editing_mask;
                widgets::segmented(
                    ui,
                    &mut edit_mode,
                    &[
                        (false, tr("layer-mask-target-layer")),
                        (true, tr("layer-mask")),
                    ],
                    2,
                );
                if edit_mode != editing_mask {
                    canvas.set_editing_mask(edit_mode);
                }
                let mut enabled = mask_enabled;
                if widgets::checkbox(ui, &mut enabled, tr("layer-mask-toggle")).changed() {
                    canvas.toggle_layer_mask();
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if widgets::button(
                        ui,
                        tr("layer-mask-invert"),
                        widgets::Emphasis::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        canvas.invert_layer_mask();
                    }
                    if widgets::button(
                        ui,
                        tr("layer-mask-delete"),
                        widgets::Emphasis::Secondary,
                        true,
                    )
                    .clicked()
                    {
                        canvas.delete_layer_mask();
                    }
                });
            })
            .response
            .on_disabled_hover_text(tr("edit-locked"));
        }

        self.filter_controls(ui, canvas, current);
    }

    /// A filter layer's effect, changed as one undo step when the pointer
    /// lets go.
    fn filter_controls(&mut self, ui: &mut Ui, canvas: &mut Canvas, current: LayerId) {
        let document = canvas.session().document();
        let Some(LayerKind::Filter(filter)) = document.layer(current).map(|layer| &layer.kind)
        else {
            return;
        };
        let effect = filter.effect.clone();
        let locked = document.locked(current);
        if self
            .filter_editor
            .as_ref()
            .is_none_or(|(layer, _)| *layer != current)
        {
            self.filter_editor = Some((current, super::filter::Editor::default()));
        }
        let Some((_, editor)) = &mut self.filter_editor else {
            unreachable!("set above");
        };
        let shown = draft(&mut self.effect, current, effect.clone());
        let mut saved = canvas.tools().gradients.clone();
        ui.add_enabled_ui(!locked, |ui| editor.show(ui, shown, &mut saved));
        if saved != canvas.tools().gradients {
            canvas.tools_mut().gradients = saved;
        }
        if *shown != effect && !ui.input(|input| input.pointer.any_down()) {
            let next = shown.clone();
            let result = canvas.edit(|session| session.set_filter_effect(current, next));
            canvas.report(result);
            self.effect = None;
        }
    }

    pub(super) fn toggle_color(&mut self, canvas: &mut Canvas) {
        let current = canvas.session().current_layer();
        let result = canvas.edit(|session| {
            session.update_layer(current, "Layer color", |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.layer_color = paint
                        .layer_color
                        .is_none()
                        .then_some([[0, 0, 255], [255; 3]]);
                }
            })
        });
        canvas.report(result);
        self.layer_color = None;
        self.color_picking = None;
    }

    fn color_controls(&mut self, ui: &mut Ui, canvas: &mut Canvas, current: LayerId, toggle: bool) {
        let Some(LayerKind::Paint(paint)) =
            canvas.session().document().layer(current).map(|l| &l.kind)
        else {
            return;
        };
        let colors = paint.layer_color;
        let set = |canvas: &mut Canvas, next| {
            let result = canvas.edit(|session| {
                session.update_layer(current, "Layer color", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.layer_color = next;
                    }
                })
            });
            canvas.report(result);
        };
        if toggle {
            self.toggle_color(canvas);
            return;
        }
        let Some(colors) = colors else { return };
        let shown = draft(&mut self.layer_color, current, colors);
        for (index, label) in [tr("layer-color-dark"), tr("layer-color-light")]
            .into_iter()
            .enumerate()
        {
            let [r, g, b] = shown[index];
            let picking = self.color_picking == Some((current, index));
            widgets::form_row(ui, label, |ui| {
                if widgets::color_swatch(ui, Color32::from_rgb(r, g, b), label, picking).clicked() {
                    self.color_picking = (!picking).then_some((current, index));
                    self.outline_picking = None;
                }
            });
            if picking {
                let mut rgba = [r, g, b, 255];
                ui.push_id(("layer-color", index), |ui| {
                    super::picker::show(ui, &mut rgba, super::picker::Alpha::Opaque)
                });
                shown[index].copy_from_slice(&rgba[..3]);
            }
        }
        if *shown != colors && !ui.input(|i| i.pointer.any_down()) {
            set(canvas, Some(*shown));
            self.layer_color = None;
        }
    }

    /// A paint layer's outline: whether it has one, how wide and what colour.
    fn outline_controls(
        &mut self,
        ui: &mut Ui,
        canvas: &mut Canvas,
        current: LayerId,
        toggle: bool,
    ) {
        let Some(LayerKind::Paint(paint)) = canvas
            .session()
            .document()
            .layer(current)
            .map(|layer| &layer.kind)
        else {
            return;
        };
        let line = paint.outline;
        let set = |canvas: &mut Canvas, next: Option<Outline>| {
            let result = canvas.edit(|session| {
                session.update_layer(current, "Layer outline", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.outline = next;
                    }
                })
            });
            canvas.report(result);
        };
        if toggle {
            set(canvas, line.is_none().then_some(NEW_OUTLINE));
            self.outline_picking = None;
            self.outline_width = None;
            self.outline_color = None;
            return;
        }
        let Some(line) = line else {
            return;
        };

        let shown = draft(&mut self.outline_width, current, line.width);
        let mut width = *shown;
        let name = tr("layer-outline-width");
        let slider = widgets::ValueBar {
            label: name,
            name,
            suffix: " px",
            decimals: 0,
            scale: widgets::Scale::Even,
        }
        .show(ui, &mut width, OUTLINE_WIDTH);
        let width = width
            .round()
            .clamp(*OUTLINE_WIDTH.start(), *OUTLINE_WIDTH.end());
        *shown = width;
        if (slider.drag_stopped() || (slider.changed() && !slider.dragged())) && width != line.width
        {
            set(canvas, Some(Outline { width, ..line }));
            self.outline_width = None;
        }

        let shown = draft(&mut self.outline_color, current, line.color.0);
        let [r, g, b, a] = *shown;
        let color = Color32::from_rgba_unmultiplied(r, g, b, a);
        let picking = self.outline_picking == Some(current);
        widgets::form_row(ui, tr("layer-outline-color"), |ui| {
            let swatch = widgets::color_swatch(ui, color, tr("layer-outline-color"), picking)
                .on_hover_text(tr("layer-outline-choose-color"));
            if swatch.clicked() {
                self.color_picking = None;
                self.outline_picking = (!picking).then_some(current);
            }
        });
        if picking {
            super::picker::show(ui, shown, super::picker::Alpha::Shown);
        }
        let picked = *shown;
        // One undo step when the pointer lets go of the picker.
        if picked != line.color.0 && !ui.input(|input| input.pointer.any_down()) {
            set(
                canvas,
                Some(Outline {
                    color: Rgba8(picked),
                    ..line
                }),
            );
            self.outline_color = None;
        }
    }
}

fn row_focus_id() -> egui::Id {
    egui::Id::new("focused layer row")
}

/// Whether the active layer row currently holds keyboard focus.
pub fn is_row_focused(ctx: &egui::Context) -> bool {
    let remembered: Option<egui::Id> = ctx.data(|data| data.get_temp(row_focus_id()));
    remembered.is_some() && ctx.memory(|memory| memory.focused()) == remembered
}

/// `text` on one line `width` wide at most, cut short with an ellipsis.
fn one_line(
    painter: &egui::Painter,
    text: String,
    size: f32,
    color: Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(
        egui::TextWrapMode::Truncate,
        width.max(10.0),
    );
    painter.layout_job(job)
}

/// Moves `ids` (bottom first) to where they were dropped, as one undo step.
fn move_many_by_drop(
    session: &mut Session,
    ids: &[LayerId],
    target: Drop,
) -> Result<Outcome, EditError> {
    if ids.is_empty() {
        return Ok(Outcome::NoChange);
    }
    let document = session.document();
    let (parent, index) = match target {
        Drop::Into(group) => {
            let count = command::siblings(document, Some(group)).map_or(0, <[Layer]>::len);
            let already_in = ids
                .iter()
                .filter(|&&id| matches!(document.position(id), Some((p, _)) if p == Some(group)))
                .count();
            (Some(group), count - already_in)
        }
        Drop::Above(next) | Drop::Below(next) => {
            let (parent, index) = document
                .position(next)
                .ok_or(EditError::NoSuchLayer(next))?;
            // The list runs top first, so above means a higher index.
            let at = if matches!(target, Drop::Above(_)) {
                index + 1
            } else {
                index
            };
            // Taking `ids` out first shifts later siblings in `parent` down.
            let before = ids
                .iter()
                .filter(|&&id| {
                    matches!(
                        document.position(id),
                        Some((from_parent, from)) if from_parent == parent && from < at
                    )
                })
                .count();
            (parent, at - before)
        }
    };
    if ids
        .iter()
        .enumerate()
        .all(|(offset, &id)| document.position(id) == Some((parent, index + offset)))
    {
        return Ok(Outcome::NoChange);
    }
    session.move_layers_to(ids, parent, index)
}

/// The modifiers held when the primary button was let go this frame, as its
/// event has them. The input's own are those at the end of the frame, and a
/// key let go right after the button has changed them by then.
fn click_modifiers(ui: &Ui) -> egui::Modifiers {
    ui.input(|input| {
        input
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::PointerButton {
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers,
                    ..
                } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or(input.modifiers)
    })
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, RawInput, Rect, vec2};
    use ugu_core::document::Document;

    use super::*;

    #[test]
    fn expanded_group_lower_edge_inserts_above_its_first_child() {
        let mut session = Session::new(Document::new([16, 16]), false);
        let initial = session.current_layer();
        session.add_layer().unwrap();
        let moved = session.current_layer();
        let (group, changes) =
            command::wrap_in_group(session.document(), initial, "Group".into()).unwrap();
        let mut doc = session.document().clone();
        ugu_core::edit::commit(&mut doc, changes).unwrap();
        let mut session = Session::new(doc, false);
        let target = drop_at(group, Some(false), 0.95);
        move_many_by_drop(&mut session, &[moved], target).unwrap();
        assert_eq!(session.document().position(moved), Some((Some(group), 1)));
        session.undo().unwrap();
        assert_eq!(session.document().position(moved), Some((None, 1)));
        assert!(drop_at(group, Some(true), 0.95) == Drop::Below(group));
    }

    #[test]
    fn thumbnails_show_the_background_as_the_canvas_does() {
        // A clear pixel on a light and a darker checker square, one drawn.
        let pixels = [[0, 0, 0, 0], [0, 0, 0, 0], [100, 0, 0, 255], [0, 0, 0, 0]]
            .repeat(2)
            .concat();
        let shown = |paper| on_paper(&pixels, [8, 1], paper).pixels;
        let white = egui::Color32::WHITE;
        let opaque = shown([10, 20, 30, 255]);
        assert_eq!(opaque[0], egui::Color32::from_rgb(10, 20, 30));
        assert_eq!(opaque[2], egui::Color32::from_rgb(100, 0, 0));
        // A clear background shows the checkerboard, 4 thumbnail pixels a
        // square.
        let clear = shown([255, 255, 255, 0]);
        assert_eq!(clear[0], white);
        assert_eq!(clear[4], egui::Color32::from_gray(204));
        assert_eq!(clear[2], egui::Color32::from_rgb(100, 0, 0));
    }

    #[test]
    fn thumbnails_follow_a_new_background() {
        let ctx = egui::Context::default();
        let mut dock = LayerDock::default();
        let pixels = vec![0; 4 * 4];
        let image = on_paper(&pixels, [2, 2], [255, 255, 255, 255]);
        let texture = ctx.load_texture("layer 1", image, egui::TextureOptions::LINEAR);
        dock.thumbnails.insert(
            LayerId(1),
            Thumbnail {
                key: 1,
                size: [2, 2],
                pixels: Arc::new(pixels),
                paper: [255, 255, 255, 255],
                texture,
            },
        );
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas
            .edit(|session| session.set_background(ugu_core::ops::Rgba8([0, 0, 0, 255])))
            .unwrap();
        dock.refresh_thumbnails(&ctx, &canvas);
        assert_eq!(dock.thumbnails[&LayerId(1)].paper, [0, 0, 0, 255]);
    }

    #[test]
    fn the_layer_menu_locks_and_unlocks_the_layer_in_one_step() {
        assert!(crate::ui::actions::LAYER.iter().any(|entry| matches!(
            entry,
            crate::ui::actions::Entry::Do(crate::shortcuts::Action::LockLayer)
        )));
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        let locked = |canvas: &Canvas| canvas.session().document().locked(layer);
        assert!(can(LayerAction::Lock, &canvas));
        run(LayerAction::Lock, &mut canvas);
        assert!(locked(&canvas));
        assert_eq!(canvas.session().undo_label(), Some("Lock layer"));
        // Still on for a locked layer, to unlock it.
        assert!(can(LayerAction::Lock, &canvas));
        run(LayerAction::Lock, &mut canvas);
        assert!(!locked(&canvas));
    }

    fn effect_of(canvas: &Canvas, id: LayerId) -> ugu_core::filter::Effect {
        match &canvas.session().document().layer(id).unwrap().kind {
            LayerKind::Filter(filter) => filter.effect.clone(),
            LayerKind::Paint(_) | LayerKind::Group(_) => panic!("layer {id:?} is no filter"),
        }
    }

    #[test]
    fn the_layer_menu_adds_gradient_maps_and_screentones() {
        use crate::shortcuts::Action;
        use ugu_core::filter::Effect;
        for (action, layer_action, effect) in [
            (
                Action::AddGradientMap,
                LayerAction::AddGradientMap,
                Effect::new_gradient_map(),
            ),
            (
                Action::AddScreentone,
                LayerAction::AddScreentone,
                Effect::new_screentone(),
            ),
        ] {
            assert!(crate::ui::actions::LAYER.iter().any(
                |entry| matches!(entry, crate::ui::actions::Entry::Do(each) if *each == action)
            ));
            let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
            assert!(can(layer_action, &canvas));
            run(layer_action, &mut canvas);
            assert_eq!(effect_of(&canvas, canvas.session().current_layer()), effect);
            assert_eq!(canvas.session().undo_label(), Some("Add filter layer"));
        }
    }

    #[test]
    fn switching_documents_discards_the_filter_editor_even_if_layer_ids_repeat() {
        let ctx = egui::Context::default();
        let mut dock = LayerDock::default();
        let mut c = Canvas::new(Document::new([64, 64]), |_| {});
        c.edit(|s| s.add_filter_layer(Effect::new_gradient_map()))
            .unwrap();
        let id = c.session().current_layer();
        ctx.run_ui(RawInput::default(), |ui| {
            dock.filter_controls(ui, &mut c, id)
        })
        .textures_delta
        .clear();
        assert!(dock.filter_editor.is_some());
        let from = c.generation();
        c.open_tab(c.session().document().clone(), true).unwrap();
        c.edit(|s| s.select_layer(id)).unwrap();
        dock.switch_document(from, c.generation());
        assert!(dock.filter_editor.is_none());
    }

    #[test]
    fn an_undone_filter_change_stays_undone() {
        use ugu_core::filter::Effect;
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas
            .edit(|session| session.add_filter_layer(Effect::new_screentone()))
            .unwrap();
        let current = canvas.session().current_layer();
        let sized = |size| {
            let Effect::Screentone(tone) = Effect::new_screentone() else {
                unreachable!()
            };
            Effect::Screentone(ugu_core::filter::Screentone { size, ..tone })
        };
        for size in [12, 20] {
            canvas
                .edit(|session| session.set_filter_effect(current, sized(size)))
                .unwrap();
        }
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..RawInput::default()
                },
                |ui| dock.draw(ui, canvas, &Keymap::default()),
            );
            output.textures_delta.clear();
        };
        frame(&mut canvas);
        canvas.edit(|session| session.undo()).unwrap();
        frame(&mut canvas);
        frame(&mut canvas);
        assert_eq!(effect_of(&canvas, current), sized(12));
        assert_eq!(canvas.session().redo_label(), Some("Change filter"));
    }

    #[test]
    fn a_stop_added_in_the_dock_is_one_undo_step() {
        use ugu_core::filter::Effect;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas
            .edit(|session| session.add_filter_layer(Effect::new_gradient_map()))
            .unwrap();
        let current = canvas.session().current_layer();
        let stops = |canvas: &Canvas| match effect_of(canvas, current) {
            Effect::GradientMap { gradient, .. } => gradient.stops.len(),
            _ => unreachable!(),
        };
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 900.0))),
                    events,
                    ..RawInput::default()
                },
                |ui| {
                    ui.allocate_ui(vec2(300.0, 900.0), |ui| {
                        dock.draw(ui, canvas, &Keymap::default());
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update
        };
        // Allow the list to reserve room for the filter before reading its buttons.
        frame(&mut canvas, Vec::new());
        let tree = frame(&mut canvas, Vec::new()).unwrap();
        let add = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.label()
                    .is_some_and(|label| label == tr("filter-stop-add"))
            })
            .and_then(|(_, node)| node.bounds())
            .expect("the button adding a stop");
        let at = Pos2::new(
            ((add.x0 + add.x1) / 2.0) as f32,
            ((add.y0 + add.y1) / 2.0) as f32,
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
            Vec::new(),
        ] {
            frame(&mut canvas, events);
        }
        assert_eq!(stops(&canvas), 3);
        assert_eq!(canvas.session().undo_label(), Some("Change filter"));
        canvas.edit(|session| session.undo()).unwrap();
        assert_eq!(stops(&canvas), 2);
        assert_eq!(canvas.session().undo_label(), Some("Add filter layer"));
    }

    fn click(
        canvas: &mut Canvas,
        frame: &mut dyn FnMut(&mut Canvas, Vec<egui::Event>) -> egui::accesskit::TreeUpdate,
        label: &str,
    ) {
        let tree = frame(canvas, Vec::new());
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label().is_some_and(|each| each == label))
            .and_then(|(_, node)| node.bounds())
            .unwrap_or_else(|| panic!("no {label}"));
        let at = Pos2::new(
            ((bounds.x0 + bounds.x1) / 2.0) as f32,
            ((bounds.y0 + bounds.y1) / 2.0) as f32,
        );
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        for events in [
            vec![egui::Event::PointerMoved(at)],
            vec![button(true)],
            vec![button(false)],
            Vec::new(),
        ] {
            frame(canvas, events);
        }
    }

    #[test]
    fn layer_properties_share_a_row_and_toggle_in_one_undo_step() {
        use egui::accesskit::Toggled;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let current = canvas.session().current_layer();
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(132.0, 600.0))),
                    events,
                    ..RawInput::default()
                },
                |ui| dock.draw(ui, canvas, &Keymap::default()),
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let tree = frame(&mut canvas, vec![]);
        let mut previous = None;
        for key in [
            "clip",
            "reference",
            "layer-lock",
            "alpha-lock",
            "layer-color",
            "layer-outline",
        ] {
            let label = tr(key);
            let node = |tree: &egui::accesskit::TreeUpdate| {
                let node = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| n.label() == Some(label))
                    .unwrap_or_else(|| panic!("missing {key}"));
                (node.1.bounds().unwrap(), node.1.toggled())
            };
            let (rect, state) = node(&tree);
            assert_eq!(state, Some(Toggled::False));
            assert!(rect.x1 <= 132.0 && rect.width() <= 32.0, "{key}: {rect:?}");
            if let Some((right, top)) = previous {
                assert!(rect.x0 >= right && rect.y0 == top, "{key}: {rect:?}");
            }
            previous = Some((rect.x1, rect.y0));
            click(&mut canvas, &mut frame, label);
            let active = frame(&mut canvas, vec![]);
            assert_eq!(node(&active).1, Some(Toggled::True), "{key}");
            for (toggle, detail) in [
                ("layer-color", "layer-color-dark"),
                ("layer-outline", "layer-outline-width"),
            ] {
                assert_eq!(
                    active
                        .nodes
                        .iter()
                        .any(|(_, n)| n.label().is_some_and(|name| name.starts_with(tr(detail)))),
                    key == toggle,
                    "{key}: {detail}"
                );
            }
            if key == "layer-lock" {
                click(&mut canvas, &mut frame, tr("alpha-lock"));
                assert!(!canvas.session().document().alpha_locked(current));
            }
            canvas.edit(|s| s.undo()).unwrap();
            assert_eq!(node(&frame(&mut canvas, vec![])).1, Some(Toggled::False));
        }
    }

    #[test]
    fn a_gradient_map_is_saved_as_a_preset_and_deleted_without_an_undo_step() {
        use ugu_core::filter::{Effect, Gradient, Quantize, Stop, UNIT};
        use ugu_core::ops::Rgba8;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let gradient = Gradient {
            stops: vec![
                Stop {
                    at: 0,
                    color: Rgba8([200, 10, 10, 255]),
                },
                Stop {
                    at: UNIT,
                    color: Rgba8([10, 10, 200, 255]),
                },
            ],
        };
        let effect = Effect::GradientMap {
            gradient: gradient.clone(),
            quantize: Quantize::Smooth,
            dither: ugu_core::filter::Dither::None,
        };
        canvas
            .edit(|session| session.add_filter_layer(effect.clone()))
            .unwrap();
        let current = canvas.session().current_layer();
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 900.0))),
                    events,
                    ..RawInput::default()
                },
                |ui| {
                    ui.allocate_ui(vec2(300.0, 900.0), |ui| {
                        dock.draw(ui, canvas, &Keymap::default());
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut canvas, Vec::new());
        click(&mut canvas, &mut frame, tr("gradient-preset-save"));
        for events in [
            vec![egui::Event::Text("Red to blue".to_owned())],
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            Vec::new(),
        ] {
            frame(&mut canvas, events);
        }
        let saved = &canvas.tools().gradients;
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Red to blue");
        assert_eq!(saved[0].gradient, gradient);
        assert_eq!(effect_of(&canvas, current), effect);
        assert_eq!(canvas.session().undo_label(), Some("Add filter layer"));

        click(&mut canvas, &mut frame, tr("gradient-preset-delete"));
        assert!(canvas.tools().gradients.is_empty());
        assert_eq!(effect_of(&canvas, current), effect);
    }

    #[test]
    fn a_filter_thumbnail_shows_its_effect_over_a_grey_ramp() {
        use ugu_core::filter::{Effect, Gradient, Quantize, Stop, UNIT};
        let ends = |effect: &Effect| {
            let (size, pixels) = super::super::filter::swatch(effect);
            let pixel = |x: usize| {
                let at = 4 * (size[0] * (size[1] / 2) + x);
                [pixels[at], pixels[at + 1], pixels[at + 2], pixels[at + 3]]
            };
            [pixel(0), pixel(size[0] - 1)]
        };
        assert_eq!(
            ends(&Effect::new_gradient_map()),
            [[0, 0, 0, 255], [255, 255, 255, 255]]
        );
        let red_to_blue = Effect::GradientMap {
            gradient: Gradient {
                stops: vec![
                    Stop {
                        at: 0,
                        color: Rgba8([255, 0, 0, 255]),
                    },
                    Stop {
                        at: UNIT,
                        color: Rgba8([0, 0, 255, 255]),
                    },
                ],
            },
            quantize: Quantize::Smooth,
            dither: ugu_core::filter::Dither::None,
        };
        assert_eq!(ends(&red_to_blue), [[255, 0, 0, 255], [0, 0, 255, 255]]);

        // The dock shows it, and a new one after the effect changes.
        let ctx = egui::Context::default();
        let mut dock = LayerDock::default();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas
            .edit(|session| session.add_filter_layer(Effect::new_gradient_map()))
            .unwrap();
        let filter = canvas.session().current_layer();
        dock.refresh_thumbnails(&ctx, &canvas);
        let before = dock.thumbnails[&filter].pixels.clone();
        canvas
            .edit(|session| session.set_filter_effect(filter, red_to_blue.clone()))
            .unwrap();
        dock.refresh_thumbnails(&ctx, &canvas);
        assert_ne!(dock.thumbnails[&filter].pixels, before);
        assert_eq!(
            *dock.thumbnails[&filter].pixels,
            super::super::filter::swatch(&red_to_blue).1
        );
    }

    #[test]
    fn merge_down_confirms_rounding_before_replacing_editable_layers() {
        use crate::canvas::MergeChoice;
        let mut doc = Document::new([8, 8]);
        doc.background = Rgba8([16, 16, 16, 255]);
        let mut session = Session::new(doc, true);
        session.select_all().unwrap();
        session
            .fill_selection(&ugu_session::Tools {
                color: Rgba8([255; 4]),
                ..Default::default()
            })
            .unwrap();
        session.duplicate_layer(|_| "copy".into()).unwrap();
        let mut doc = session.document().clone();
        for layer in &mut doc.layers {
            let LayerKind::Paint(paint) = &mut layer.kind else {
                unreachable!()
            };
            paint.opacity = 8.0 / 255.0;
        }
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.edit(|s| s.select_layer(LayerId(2))).unwrap();
        run(LayerAction::MergeDown, &mut canvas);
        assert!(canvas.merge_warning().is_some());
        assert_eq!(canvas.session().document(), &doc);
        canvas.finish_merge(MergeChoice::Cancel);
        assert_eq!(canvas.session().document(), &doc);
        run(LayerAction::MergeDown, &mut canvas);
        canvas.finish_merge(MergeChoice::Replace);
        assert_eq!(canvas.session().document().layers.len(), 1);
        assert!(canvas.edit(Session::undo).unwrap());
        assert_eq!(canvas.session().document(), &doc);
    }

    #[test]
    fn ungroup_availability_tracks_the_group_mask() {
        let mut canvas = Canvas::new(Document::new([8, 8]), |_| {});
        let child = canvas.session().current_layer();
        canvas.edit(Session::add_group).unwrap();
        let id = canvas
            .session()
            .document()
            .position(child)
            .unwrap()
            .0
            .unwrap();
        canvas.edit(|s| s.select_layer(id)).unwrap();
        let check = |canvas: &Canvas| {
            assert_eq!(
                can(LayerAction::Ungroup, canvas),
                command::ungroup(canvas.session().document(), id).is_ok()
            );
        };
        assert!(can(LayerAction::Ungroup, &canvas));
        canvas.edit(|s| s.create_layer_mask(false, true)).unwrap();
        check(&canvas);
        canvas.edit(Session::toggle_layer_mask).unwrap();
        check(&canvas);
        canvas.edit(Session::delete_layer_mask).unwrap();
        check(&canvas);
        canvas.edit(Session::undo).unwrap();
        check(&canvas);
    }

    #[test]
    fn a_refused_layer_action_says_why_in_the_status_bar() {
        // A clipped group holding a clipped layer cannot be ungrouped; the
        // layers panel is not shown.
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        canvas.edit(Session::add_layer).unwrap();
        let clipped = canvas.session().current_layer();
        canvas.edit(Session::add_group).unwrap();
        let (Some(group), _) = canvas.session().document().position(clipped).unwrap() else {
            panic!("the layer is put in the group");
        };
        canvas
            .edit(|session| {
                session.update_layer(clipped, "Clip", |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.clip_to_below = true;
                    }
                })?;
                session.update_layer(group, "Clip", |layer| {
                    if let LayerKind::Group(group) = &mut layer.kind {
                        group.clip_to_below = true;
                    }
                })?;
                session.select_layer(group)
            })
            .unwrap();
        assert!(!can(LayerAction::Ungroup, &canvas));
        run(LayerAction::Ungroup, &mut canvas);
        assert_eq!(canvas.notice(), Some(tr("ungroup-nested-clipping")));
    }

    #[test]
    fn a_layer_in_a_locked_group_is_marked_as_locked_by_it() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let layer = canvas.session().current_layer();
        canvas.edit(|session| session.add_group()).unwrap();
        let (group, _) = canvas.session().document().position(layer).unwrap();
        let group = group.expect("the layer is in the new group");
        canvas
            .edit(|session| session.update_layer(group, "Lock layer", |group| group.locked = true))
            .unwrap();
        let mut dock = LayerDock::default();
        let mut output = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                ..RawInput::default()
            },
            |ui| {
                ui.allocate_ui(vec2(300.0, 500.0), |ui| {
                    dock.show(ui, &mut canvas, &Keymap::default());
                });
            },
        );
        output.textures_delta.clear();
        let tree = output.platform_output.accesskit_update.unwrap();
        let count = |name: &str| {
            tree.nodes
                .iter()
                // A mark is a label, named by its value.
                .filter(|(_, node)| node.label().or(node.value()) == Some(name))
                .count()
        };
        assert_eq!(count(tr("layer-locked")), 1, "the group");
        assert_eq!(count(tr("layer-locked-by-group")), 1, "the layer in it");
    }

    #[test]
    fn dropping_on_the_layer_toolbar_does_not_move_a_layer_to_a_hidden_row() {
        use egui::{Event, Modifiers, PointerButton, pos2};
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        for _ in 0..10 {
            canvas.edit(|s| s.add_layer()).unwrap();
        }
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events| {
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.allocate_ui(vec2(270., 320.), |ui| {
                        dock.show(ui, canvas, &Keymap::default());
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        frame(&mut canvas, vec![]);
        frame(
            &mut canvas,
            vec![
                Event::PointerMoved(pos2(100., 195.)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0., -3. * ROW),
                    modifiers: Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ],
        );
        for _ in 0..40 {
            frame(&mut canvas, vec![]);
        }
        let tree = frame(&mut canvas, vec![]);
        let center = |name: &str| {
            let r = tree
                .nodes
                .iter()
                .find(|(_, n)| n.label() == Some(name))
                .and_then(|(_, n)| n.bounds())
                .unwrap();
            pos2((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.)
        };
        let order = |canvas: &Canvas| {
            canvas
                .session()
                .document()
                .layers
                .iter()
                .map(|l| l.id)
                .collect::<Vec<_>>()
        };
        let before = order(&canvas);
        let layers = &canvas.session().document().layers;
        let from = center(&layers[6].name);
        let above = center(&layers[7].name) - vec2(0., ROW * 0.25);
        let mut drag = |canvas: &mut Canvas, to| {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            frame(canvas, vec![Event::PointerMoved(from), button(from, true)]);
            frame(canvas, vec![Event::PointerMoved(from - vec2(0., 24.))]);
            frame(canvas, vec![Event::PointerMoved(to)]);
            frame(canvas, vec![button(to, false)]);
            frame(canvas, vec![]);
        };
        for control in ["alpha-lock", "group-parent"] {
            drag(&mut canvas, center(tr(control)));
            assert_eq!(order(&canvas), before, "{control}");
        }
        drag(&mut canvas, above);
        let mut expected = before.clone();
        expected.swap(6, 7);
        assert_eq!(order(&canvas), expected);
        canvas.edit(|s| s.undo()).unwrap();
        assert_eq!(order(&canvas), before);
    }

    #[test]
    fn renaming_a_layer_commits_before_the_next_toolbar_action() {
        for action in [
            "layer-add",
            "layer-delete",
            "layer-add-group",
            "layer-lock",
            "alpha-lock",
            "reference",
            "clip",
            "layer-mask-add",
            "layer-merge",
        ] {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            let mut canvas = Canvas::new(Document::new([16, 16]), |_| {});
            canvas.edit(|s| s.add_layer()).unwrap();
            let id = canvas.session().current_layer();
            let name = canvas.session().document().layer(id).unwrap().name.clone();
            let mut dock = LayerDock::default();
            let mut frame = |canvas: &mut Canvas, events| {
                let mut output = ctx.run_ui(
                    RawInput {
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.allocate_ui(vec2(270., 400.), |ui| {
                            dock.show(ui, canvas, &Keymap::default());
                        });
                    },
                );
                output.textures_delta.clear();
                output.platform_output.accesskit_update.unwrap()
            };
            click(&mut canvas, &mut frame, &name);
            let f2 = |pressed| egui::Event::Key {
                key: egui::Key::F2,
                pressed,
                physical_key: None,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut canvas, vec![f2(true), f2(false)]);
            frame(&mut canvas, vec![]);
            frame(&mut canvas, vec![]);
            frame(&mut canvas, vec![egui::Event::Text("NEW".into())]);
            click(&mut canvas, &mut frame, tr(action));
            canvas.edit(|s| s.undo()).unwrap();
            assert_eq!(
                canvas.session().undo_label(),
                Some("Rename layer"),
                "{action}"
            );
            assert!(
                canvas
                    .session()
                    .document()
                    .layer(id)
                    .unwrap()
                    .name
                    .contains("NEW"),
                "{action}"
            );
            canvas.edit(|s| s.undo()).unwrap();
            assert_eq!(canvas.session().document().layer(id).unwrap().name, name);
            assert!(dock.renaming.is_none());
        }
    }

    #[test]
    fn layer_lock_stays_in_place_when_selection_changes() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let first = canvas.session().current_layer();
        canvas.edit(|s| s.add_layer()).unwrap();
        let second = canvas.session().current_layer();
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events| {
            let mut output = ctx.run_ui(
                RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.allocate_ui(vec2(210., 600.), |ui| {
                        dock.draw(ui, canvas, &Keymap::default())
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update.unwrap()
        };
        let lock = |tree: egui::accesskit::TreeUpdate| {
            tree.nodes
                .iter()
                .find(|(_, n)| n.label() == Some(tr("layer-lock")))
                .unwrap()
                .1
                .bounds()
                .unwrap()
        };
        frame(&mut canvas, vec![]);
        let before = lock(frame(&mut canvas, vec![]));
        canvas
            .edit(|s| s.select_layer_range(first, &[first, second]))
            .unwrap();
        assert_eq!(canvas.session().selected_layers().len(), 2);
        // Check the selection frame and the next layout using its measured height.
        for _ in 0..2 {
            assert_eq!(lock(frame(&mut canvas, vec![])), before);
        }
        click(&mut canvas, &mut frame, tr("layer-lock"));
        for id in [first, second] {
            assert!(canvas.session().document().locked(id));
        }
        canvas.edit(|s| s.undo()).unwrap();
        for id in [first, second] {
            assert!(!canvas.session().document().locked(id));
        }

        canvas
            .edit(|s| s.update_layer(first, "Lock", |layer| layer.locked = true))
            .unwrap();
        assert_eq!(canvas.session().current_layer(), first);
        click(&mut canvas, &mut frame, tr("layer-lock"));
        for id in [first, second] {
            assert!(canvas.session().document().locked(id));
        }
        click(&mut canvas, &mut frame, tr("layer-lock"));
        for id in [first, second] {
            assert!(!canvas.session().document().locked(id));
        }
    }

    #[test]
    fn compact_layer_toggles_and_commands_sit_between_opacity_and_the_list() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let keys = Keymap::default();
        let mut dock = LayerDock::default();
        for mode in [theme::Mode::Dark, theme::Mode::Light] {
            theme::set_mode(&ctx, mode);
            for scale in [1., 1.25, 1.5, 2.] {
                ctx.set_pixels_per_point(scale);
                for width in [112., 132., 169., 205., 206., 210., 280., 460.] {
                    let mut output = ctx.run_ui(RawInput::default(), |ui| {
                        ui.allocate_ui(vec2(width, 600.), |ui| dock.draw(ui, &mut canvas, &keys));
                    });
                    output.textures_delta.clear();
                    let tree = output.platform_output.accesskit_update.unwrap();
                    let bounds = |key| {
                        tree.nodes
                            .iter()
                            .find(|(_, node)| node.label() == Some(tr(key)))
                            .and_then(|(_, node)| node.bounds())
                            .unwrap_or_else(|| panic!("missing {key}"))
                    };
                    let mut right = 0.;
                    let blend = bounds("blend-mode-name");
                    let opacity = bounds("opacity");
                    if width >= 206. {
                        assert!(blend.x1 <= opacity.x0 && blend.y0 < opacity.y1);
                    } else {
                        assert!(blend.y1 <= opacity.y0);
                    }
                    let first = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| {
                            node.label() == Some(&canvas.session().document().layers[0].name)
                        })
                        .and_then(|(_, node)| node.bounds())
                        .expect("first layer");
                    for (command, toggle) in [
                        ("layer-more", "clip"),
                        ("layer-add", "reference"),
                        ("layer-add-group", "layer-lock"),
                        ("layer-merge", "alpha-lock"),
                        ("layer-mask-add", "layer-color"),
                        ("layer-delete", "layer-outline"),
                    ] {
                        let a = bounds(command);
                        let b = bounds(toggle);
                        assert!(
                            opacity.y1 <= b.y0
                                && blend.y1 <= b.y0
                                && b.y1 <= a.y0
                                && a.y1 <= first.y0,
                            "{command} {toggle} {a:?} {b:?}"
                        );
                        assert!(a.height() <= 24. && b.height() <= 24., "{a:?} {b:?}");
                        assert_eq!((a.x0, a.x1), (b.x0, b.x1), "{width} {scale} {toggle}");
                        assert!(
                            // ScrollArea snaps the list edge to a physical pixel.
                            b.x0 >= right
                                && (b.x1 * f64::from(scale)).round()
                                    <= f64::from(width * scale).round(),
                            "{width} {toggle} {b:?}"
                        );
                        right = b.x1;
                    }
                }
            }
        }
    }

    #[test]
    fn layer_buttons_stay_in_order_and_fit_the_strip_at_each_dock_width() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let keys = Keymap::default();
        for scale in [1., 1.25, 1.5, 2.] {
            ctx.set_pixels_per_point(scale);
            // Include room taken up by padding and scroll bars at the narrow end.
            for width in [112, 128, 137, 149]
                .into_iter()
                .chain((150..=460).step_by(5))
            {
                let width = width as f32;
                let mut output = ctx.run_ui(RawInput::default(), |ui| {
                    ui.allocate_ui(vec2(width, 100.), |ui| {
                        commands::show(ui, &canvas, &keys);
                    });
                });
                output.textures_delta.clear();
                let tree = output.platform_output.accesskit_update.unwrap();
                let rects = [
                    "layer-more",
                    "layer-add",
                    "layer-add-group",
                    "layer-merge",
                    "layer-mask-add",
                    "layer-delete",
                ]
                .map(|name| {
                    tree.nodes
                        .iter()
                        .find(|(_, node)| node.label() == Some(tr(name)))
                        .and_then(|(_, node)| node.bounds())
                        .unwrap_or_else(|| panic!("missing {name} at {width} pt"))
                });
                for pair in rects.windows(2) {
                    assert!(
                        pair[0].x1 <= pair[1].x0,
                        "overlap at {width} pt, {scale}x: {pair:?}"
                    );
                    assert_eq!(pair[0].y0, pair[1].y0);
                    assert_eq!(pair[0].y1, pair[1].y1);
                }
                assert_eq!(rects[0].x0, 0.);
                assert_eq!(rects.last().unwrap().x1, f64::from(width));
            }
        }
    }

    #[test]
    fn ctrl_and_a_click_on_a_thumbnail_selects_the_drawing_and_keeps_the_layer() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let below = canvas.session().current_layer();
        canvas.edit(|session| session.add_layer()).unwrap();
        let current = canvas.session().current_layer();
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas, events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    events,
                    ..RawInput::default()
                },
                |ui| {
                    ui.allocate_ui(vec2(300.0, 500.0), |ui| {
                        dock.show(ui, canvas, &Keymap::default());
                    });
                },
            );
            output.textures_delta.clear();
            output.platform_output.accesskit_update
        };
        let tree = frame(&mut canvas, Vec::new()).unwrap();
        let name = canvas
            .session()
            .document()
            .layer(below)
            .unwrap()
            .name
            .clone();
        let row = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label().is_some_and(|label| label == name))
            .and_then(|(_, node)| node.bounds())
            .expect("the row of the layer below");
        let on_thumbnail = Pos2::new(
            row.x0 as f32 + 4.0 + 13.0 + 12.0 + 20.0,
            row.y0 as f32 + 28.0,
        );
        let on_name = Pos2::new(row.x0 as f32 + 150.0, row.y0 as f32 + 28.0);
        let click = |at: Pos2, modifiers: egui::Modifiers| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            [
                vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(at),
                ],
                vec![button(true)],
                // The key is let go right after the button, in the same frame.
                vec![
                    button(false),
                    egui::Event::ModifiersChanged(egui::Modifiers::NONE),
                ],
            ]
        };
        // Beside the thumbnail, Ctrl changes nothing: the layer is chosen.
        for (at, modifiers, chosen) in [
            (on_thumbnail, egui::Modifiers::COMMAND, current),
            (on_name, egui::Modifiers::COMMAND, below),
        ] {
            canvas.edit_settled(|session| session.select_layer(current));
            for events in click(at, modifiers) {
                frame(&mut canvas, events);
            }
            frame(&mut canvas, Vec::new());
            assert_eq!(canvas.session().current_layer(), chosen, "{at:?}");
        }
    }

    #[test]
    fn an_undone_outline_and_opacity_stay_undone() {
        let ctx = egui::Context::default();
        let mut canvas = Canvas::new(Document::new([64, 64]), |_| {});
        let current = canvas.session().current_layer();
        let first = Outline {
            color: Rgba8([10, 20, 30, 255]),
            ..NEW_OUTLINE
        };
        let second = Outline {
            width: first.width + 2.0,
            color: Rgba8([200, 100, 50, 255]),
        };
        let update = |canvas: &mut Canvas, outline: Outline, opacity: f32| {
            canvas
                .edit(|session| {
                    session.update_layer(current, "Layer", |layer| {
                        if let LayerKind::Paint(paint) = &mut layer.kind {
                            paint.outline = Some(outline);
                            paint.layer_color = Some([[outline.color.0[0], 0, 255], [255; 3]]);
                            paint.opacity = opacity;
                        }
                    })
                })
                .unwrap();
        };
        update(&mut canvas, first, 1.0);
        update(&mut canvas, second, 0.5);
        let mut dock = LayerDock::default();
        let mut frame = |canvas: &mut Canvas| {
            let mut output = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
                    ..RawInput::default()
                },
                |ui| dock.draw(ui, canvas, &Keymap::default()),
            );
            output.textures_delta.clear();
        };
        frame(&mut canvas);
        canvas.edit(|session| session.undo()).unwrap();
        frame(&mut canvas);
        frame(&mut canvas);

        let document = canvas.session().document();
        let Some(LayerKind::Paint(paint)) = document.layer(current).map(|layer| &layer.kind) else {
            panic!("the layer is a paint layer");
        };
        assert_eq!(paint.outline, Some(first));
        assert_eq!(paint.layer_color, Some([[10, 0, 255], [255; 3]]));
        assert_eq!(paint.opacity, 1.0);
        assert_eq!(canvas.session().redo_label(), Some("Layer"));
    }
}
