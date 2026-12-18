// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The layer move tool: a box fitted to the selected layer's (or layers')
//! drawn pixels as the frame shows them, dragged to move, by a handle to
//! scale or from outside to turn. With auto-select on, clicking a painted
//! pixel on the canvas picks its layer. The pose shows as it is dragged and
//! is keyed on the frame shown when the drag ends.

use ugu_core::document::{Document, Group, Layer, LayerId, LayerKind};
use ugu_core::edit::EditError;
use ugu_core::keys::{self, Pose, limits};
use ugu_core::ops::Affine;
use ugu_platform::pointer::PointerKind;
use ugu_render::compose::Split;
use ugu_session::Posing;

use super::{Canvas, Grip, HANDLES, Interaction, transform::handle_point};

/// Logical pixels from a handle's middle that still grab it.
const HANDLE_REACH: f64 = 7.0;
/// Turns snap to this many degrees with Shift.
const SNAP: f64 = 15.0;
/// Logical pixels a pen or finger may wander from where it pressed and
/// still click: a tap is never quite still.
const CLICK_REACH: f64 = 3.0;

#[derive(Clone, Debug)]
struct PoseTarget {
    layer: LayerId,
    base: Pose,
    pivot: [f64; 2],
    outer: Affine,
    outer_inv: Affine,
    /// `+1.0` or `-1.0` depending on whether ancestor groups mirror parity.
    outer_det_sign: f64,
}

#[derive(Clone, Debug)]
pub(super) struct PoseDrag {
    grip: Grip,
    start_client: [f64; 2],
    start_doc: [f64; 2],
    /// Combined box centre in document pixels when dragging multiple layers.
    centre: [f64; 2],
    targets: Vec<PoseTarget>,
    /// True once the pointer has moved; a plain click without dragging does
    /// not key a frame.
    moved: bool,
    /// Client physical pixels from `start_client` that still count as a
    /// click; 0 for a mouse.
    click_reach: f64,
    /// When clicking an already-selected layer inside a multi-selection,
    /// releasing without dragging narrows the selection to this layer alone.
    click_select: Option<LayerId>,
}

impl PoseDrag {
    /// Whether the pointer at `position` has not left where it pressed.
    fn still(&self, position: [f64; 2]) -> bool {
        let [x, y] = self.start_client;
        (position[0] - x).hypot(position[1] - y) <= self.click_reach
    }
}

impl Canvas {
    /// Whether move-tool auto-select is active now (`Ctrl`/`Cmd` flips it).
    pub fn auto_select_active(&self) -> bool {
        self.tools.move_auto_select ^ self.command_modifier
    }

    /// What `layer` turns and scales about the first time it is keyed: the
    /// middle of what it has drawn, else of the canvas.
    pub fn default_pivot_of(&self, layer: LayerId) -> [f64; 2] {
        self.drawing_centre_of(layer).unwrap_or_else(|| {
            self.tab
                .session
                .document()
                .canvas
                .map(|edge| f64::from(edge) / 2.0)
        })
    }

    /// What the current layer turns and scales about the first time it is
    /// keyed: the middle of what it has drawn, else of the canvas.
    pub fn default_pivot(&self) -> [f64; 2] {
        self.default_pivot_of(self.tab.session.current_layer())
    }

    /// The middle of what `layer` has drawn on this frame, in its own pixels,
    /// from the pixels the canvas holds for it.
    pub fn drawing_centre_of(&self, layer: LayerId) -> Option<[f64; 2]> {
        let (_, split) = self.tab.split.as_ref()?;
        let document = self.tab.session.document();
        let cycle = self.tab.session.cycle();
        let [left, top, right, bottom] = match &document.layer(layer)?.kind {
            LayerKind::Paint(_) => split.painted(layer)?.map(f64::from),
            LayerKind::Group(group) => group_local_painted_bounds(document, split, group, cycle)?,
            LayerKind::Filter(_) => return None,
        };
        Some([(left + right) / 2.0, (top + bottom) / 2.0])
    }

    /// The middle of what the current layer has drawn on this frame, in its
    /// own pixels, from the pixels the canvas holds for it.
    pub fn drawing_centre(&self) -> Option<[f64; 2]> {
        self.drawing_centre_of(self.tab.session.current_layer())
    }

    /// The current layer's pivot, when it has keys.
    pub fn pivot(&self) -> Option<[f64; 2]> {
        let session = &self.tab.session;
        let keys = session.document().layer(session.current_layer())?.keys();
        (!keys.is_empty()).then_some(keys.pivot)
    }

    /// Whether the move tool's overlays and grips are active on the canvas.
    fn move_overlay_active(&self) -> bool {
        self.moves_with_keys()
            && self.tools.tool == ugu_session::Tool::Move
            && self.sizing.is_none()
            && self.tab.session.pending().is_none()
    }

    /// Where the current layer's pivot shows on this frame, for the move
    /// tool. Hidden while multiple layers are selected.
    pub fn pivot_shown(&self) -> Option<[f64; 2]> {
        if !self.move_overlay_active() || self.tab.session.selected_layers().len() > 1 {
            return None;
        }
        let pivot = self.pivot()?;
        let session = &self.tab.session;
        let transform = session
            .shown_document()
            .transform(session.current_layer(), session.cycle())
            .unwrap_or(Affine::IDENTITY);
        Some(transform.apply(pivot))
    }

    /// Moves the current layer's pivot, keeping where it shows.
    pub fn set_pivot(&mut self, pivot: [f64; 2]) {
        if !self.animation_allowed {
            return;
        }
        let layer = self.tab.session.current_layer();
        if let Err(error) = self.edit(|session| session.set_pivot(layer, pivot)) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }

    /// Selected layers that the move tool transforms: top selected layers
    /// (without descendants of selected groups), excluding filter layers.
    fn movable_targets(&self) -> Vec<LayerId> {
        let document = self.tab.session.document();
        self.tab
            .session
            .top_selected_layers()
            .into_iter()
            .filter(|id| {
                !matches!(
                    document.layer(*id).map(|layer| &layer.kind),
                    Some(LayerKind::Filter(_)) | None
                )
            })
            .collect()
    }

    /// Where the selected layer's (or layers') drawn pixels show on this
    /// frame, with any pose being dragged: corners and side middles in the
    /// order of `HANDLES`, in document pixels. `None` unless the move tool is
    /// chosen and a movable layer is selected.
    pub fn pose_box(&self) -> Option<[[f64; 2]; 8]> {
        if !self.move_overlay_active() {
            return None;
        }
        let targets = self.movable_targets();
        if targets.is_empty() {
            return None;
        }
        let session = &self.tab.session;
        let shown = session.shown_document();
        let cycle = session.cycle();
        let split = self.tab.split.as_ref().map(|(_, split)| split);
        if targets.len() == 1 {
            return layer_box_handles(&shown, split, targets[0], cycle);
        }
        let mut union: Option<[f64; 4]> = None;
        for id in targets {
            let Some(corners) = layer_box_handles(&shown, split, id, cycle) else {
                continue;
            };
            for [x, y] in corners.into_iter().take(4) {
                union = Some(match union {
                    Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(x), b.max(y)],
                    None => [x, y, x, y],
                });
            }
        }
        let bounds = union?;
        Some(HANDLES.map(|handle| handle_point(bounds, handle)))
    }

    /// Individual layer boxes (4 corners each) while multiple layers are
    /// selected with the move tool, for drawing subtle per-layer outlines
    /// inside the combined box.
    pub fn pose_selected_boxes(&self) -> Vec<[[f64; 2]; 4]> {
        if !self.move_overlay_active() {
            return Vec::new();
        }
        let targets = self.movable_targets();
        if targets.len() <= 1 {
            return Vec::new();
        }
        let session = &self.tab.session;
        let shown = session.shown_document();
        let cycle = session.cycle();
        let split = self.tab.split.as_ref().map(|(_, split)| split);
        targets
            .into_iter()
            .filter_map(|id| {
                let handles = layer_box_handles(&shown, split, id, cycle)?;
                Some([handles[0], handles[1], handles[2], handles[3]])
            })
            .collect()
    }

    /// The outline (4 corners in document pixels) of the auto-selectable
    /// layer under `position` (client physical pixels) while hovering with
    /// the move tool, when that layer is not already selected.
    pub fn pose_hover_box(&self, position: [f64; 2]) -> Option<[[f64; 2]; 4]> {
        if !self.move_overlay_active() || self.posing_on_canvas() || !self.auto_select_active() {
            return None;
        }
        if matches!(self.pose_box_grip_at(position), Some(Grip::Scale(_))) {
            return None;
        }
        let point = self.to_document(position);
        let hit = self.layer_at_document_point(point, true)?;
        if self.tab.session.is_layer_selected(hit) {
            return None;
        }
        let session = &self.tab.session;
        let shown = session.shown_document();
        let cycle = session.cycle();
        let split = self.tab.split.as_ref().map(|(_, split)| split)?;
        let bounds = split.painted(hit)?.map(f64::from);
        let transform = shown.transform(hit, cycle).unwrap_or(Affine::IDENTITY);
        Some([
            transform.apply(handle_point(bounds, HANDLES[0])),
            transform.apply(handle_point(bounds, HANDLES[1])),
            transform.apply(handle_point(bounds, HANDLES[2])),
            transform.apply(handle_point(bounds, HANDLES[3])),
        ])
    }

    /// Topmost visible paint layer whose drawn pixel covers `point` (document
    /// pixels) on the current frame. Honours visibility, opacity, animation
    /// folder exposure, clipping to base, and keyframe transforms; skips
    /// locked layers when `skip_locked`.
    pub fn layer_at_document_point(&self, point: [f64; 2], skip_locked: bool) -> Option<LayerId> {
        let (_, split) = self.tab.split.as_ref()?;
        let session = &self.tab.session;
        let shown = session.shown_document();
        let cycle = session.cycle();
        hit_in_list(&shown, split, &shown.layers, cycle, point, skip_locked)
    }

    /// Grip on the current pose box itself (handles, inside move, outside
    /// rotate), without considering auto-select hits on other layers.
    fn pose_box_grip_at(&self, position: [f64; 2]) -> Option<Grip> {
        let corners = self.pose_box()?;
        let reach = HANDLE_REACH * f64::from(self.pixels_per_point);
        let screen = corners.map(|corner| self.to_client(corner));
        let width = (screen[1][0] - screen[0][0]).hypot(screen[1][1] - screen[0][1]);
        let height = (screen[3][0] - screen[0][0]).hypot(screen[3][1] - screen[0][1]);
        let point = self.to_document(position);
        let inside = point_in_quad(point, [corners[0], corners[1], corners[2], corners[3]]);
        // Inside a thin or small box, keep the interior for Move so handles do
        // not swallow the drawn pixels; handles stay grabbable on the exact
        // corner/edge and outside the box within `reach`.
        let handle_reach = if inside && (width < reach * 4.0 || height < reach * 4.0) {
            (0.5 * f64::from(self.pixels_per_point))
                .min(width * 0.25)
                .min(height * 0.25)
        } else {
            reach
        };
        for (handle, [x, y]) in HANDLES.iter().zip(screen) {
            if (x - position[0]).hypot(y - position[1]) <= handle_reach {
                return Some(Grip::Scale(*handle));
            }
        }
        Some(if inside { Grip::Move } else { Grip::Rotate })
    }

    /// What a drag from `position` (client physical pixels) with the move
    /// tool would change.
    pub fn pose_grip_at(&self, position: [f64; 2]) -> Option<Grip> {
        if !self.move_overlay_active() {
            return None;
        }
        let box_grip = self.pose_box_grip_at(position);
        if matches!(box_grip, Some(Grip::Scale(_) | Grip::Move)) {
            return box_grip;
        }
        if self.auto_select_active()
            && self
                .layer_at_document_point(self.to_document(position), true)
                .is_some()
        {
            return Some(Grip::Move);
        }
        box_grip
    }

    /// Whether the pose shown is being dragged out on the canvas, not in
    /// the move tool's settings.
    pub fn posing_on_canvas(&self) -> bool {
        matches!(self.interaction, Interaction::Posing(_))
    }

    pub(super) fn begin_pose_drag(&mut self, position: [f64; 2], kind: PointerKind) {
        self.notice = None;
        self.pause_playback();
        if let Err(error) = self.tab.session.settle() {
            self.pose_failed(&error);
            return;
        }
        let on_handle = matches!(self.pose_box_grip_at(position), Some(Grip::Scale(_)));
        let mut click_select = None;
        let mut hit_move = false;
        if !on_handle && self.auto_select_active() {
            let doc_point = self.to_document(position);
            if let Some(hit) = self.layer_at_document_point(doc_point, true) {
                if self.modifiers.0 {
                    let was_selected = self.tab.session.is_layer_selected(hit);
                    if let Err(error) = self.tab.session.toggle_layer_selected(hit) {
                        self.pose_failed(&error);
                        return;
                    }
                    if was_selected && !self.tab.session.is_layer_selected(hit) {
                        return;
                    }
                    hit_move = true;
                } else {
                    if self.tab.session.is_layer_selected(hit) {
                        if self.tab.session.selected_layers().len() > 1 {
                            click_select = Some(hit);
                        }
                    } else if let Err(error) = self.tab.session.select_layer(hit) {
                        self.pose_failed(&error);
                        return;
                    }
                    hit_move = true;
                }
            }
        }
        // A temporary Ctrl/Cmd drag has no Move-tool box or handles. When
        // auto-select is off, translate the current targets directly.
        let grip = if hit_move || self.tools.tool != ugu_session::Tool::Move {
            Grip::Move
        } else {
            let Some(grip) = self.pose_box_grip_at(position) else {
                return;
            };
            grip
        };
        let mut target_ids = self.movable_targets();
        if target_ids.is_empty() {
            return;
        }
        if target_ids
            .iter()
            .any(|layer| self.tab.session.document().locked(*layer))
        {
            // The layer pressed is unlocked, so it moves on its own.
            let Some(hit) = click_select.take() else {
                self.notice = Some(self.locked_layer().to_owned());
                return;
            };
            if let Err(error) = self.tab.session.select_layer(hit) {
                self.pose_failed(&error);
                return;
            }
            target_ids = self.movable_targets();
        }
        let centre = self
            .pose_box()
            .map(|corners| {
                let sum = corners[..4]
                    .iter()
                    .fold([0.0, 0.0], |acc, pt| [acc[0] + pt[0], acc[1] + pt[1]]);
                [sum[0] / 4.0, sum[1] / 4.0]
            })
            .unwrap_or_else(|| {
                self.tab
                    .session
                    .document()
                    .canvas
                    .map(|edge| f64::from(edge) / 2.0)
            });
        let targets: Vec<PoseTarget> = target_ids
            .into_iter()
            .map(|layer| {
                let session = &self.tab.session;
                let base = session.pose(layer);
                let pivot = session
                    .document()
                    .layer(layer)
                    .map(|layer| layer.keys())
                    .filter(|keys| !keys.is_empty())
                    .map_or_else(|| self.default_pivot_of(layer), |keys| keys.pivot);
                let outer = ancestor_transform(session.document(), layer, session.cycle());
                let outer_inv = outer.inverse().unwrap_or(Affine::IDENTITY);
                let det = outer.0[0] * outer.0[4] - outer.0[1] * outer.0[3];
                let outer_det_sign = if det < 0.0 { -1.0 } else { 1.0 };
                PoseTarget {
                    layer,
                    base,
                    pivot,
                    outer,
                    outer_inv,
                    outer_det_sign,
                }
            })
            .collect();
        self.interaction = Interaction::Posing(Box::new(PoseDrag {
            grip,
            start_client: position,
            start_doc: self.to_document(position),
            centre,
            targets,
            moved: false,
            click_reach: match kind {
                PointerKind::Pen | PointerKind::Touch => {
                    CLICK_REACH * f64::from(self.pixels_per_point)
                }
                PointerKind::Mouse | PointerKind::Touchpad => 0.0,
            },
            click_select,
        }));
    }

    fn pose_failed(&mut self, error: &EditError) {
        self.notice = Some(super::failed_because(crate::i18n::tr("pose-failed"), error));
    }

    pub(super) fn drag_pose(&mut self, position: [f64; 2]) {
        let now_doc = self.to_document(position);
        let shift = self.modifiers.0;
        let pixel_mode = self.tab.session.pixel_mode();
        let Interaction::Posing(drag) = &mut self.interaction else {
            return;
        };
        if !drag.moved && drag.still(position) {
            return;
        }
        drag.moved = true;
        let poses = compute_drag_poses(drag, now_doc, shift, pixel_mode, self.clip_studio);
        self.tab.posed += 1;
        self.tab.session.drag_poses(poses);
    }

    pub(super) fn end_pose_drag(&mut self, position: [f64; 2]) {
        let Interaction::Posing(mut drag) =
            std::mem::replace(&mut self.interaction, Interaction::Idle)
        else {
            return;
        };
        if !drag.moved && drag.still(position) {
            if let Some(hit) = drag.click_select {
                self.edit_settled(|session| session.select_layer(hit));
            }
            return;
        }
        drag.moved = true;
        let now_doc = self.to_document(position);
        let poses = compute_drag_poses(
            &drag,
            now_doc,
            self.modifiers.0,
            self.tab.session.pixel_mode(),
            self.clip_studio,
        );
        self.tab.posed += 1;
        self.tab.session.drag_poses(poses);
        let fallback = self.default_pivot();
        let result = self.edit(|session| session.end_poses(fallback));
        if let Err(error) = result {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }

    /// Gives the current layer `pose` on this frame, keying it there.
    pub fn set_pose(&mut self, pose: Pose) {
        if !self.animation_allowed {
            return;
        }
        let layer = self.tab.session.current_layer();
        let pivot = self.default_pivot();
        if let Err(error) = self.edit(|session| session.set_pose(layer, pose, pivot)) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }

    /// Keeps the current layer's key on this frame to paste.
    pub fn copy_key(&mut self) {
        if !self.animation_allowed {
            return;
        }
        let session = &self.tab.session;
        if let Some(key) = session.key_here(session.current_layer()) {
            self.copied_key = Some(key);
        }
    }

    pub fn copied_key(&self) -> Option<ugu_core::keys::Key> {
        self.copied_key
    }

    /// Puts the key copied on this frame of the current layer.
    pub fn paste_key(&mut self) {
        if !self.animation_allowed {
            return;
        }
        let Some(key) = self.copied_key else {
            return;
        };
        let layer = self.tab.session.current_layer();
        let pivot = self.default_pivot();
        if let Err(error) = self.edit(|session| session.paste_key(layer, key, pivot)) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }

    /// Adds a key on this frame to the current layer, or takes it away.
    pub fn toggle_key(&mut self) {
        if !self.animation_allowed {
            return;
        }
        let layer = self.tab.session.current_layer();
        let pivot = self.default_pivot();
        if let Err(error) = self.edit(|session| session.toggle_key(layer, pivot)) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }

    /// Goes to the frame before (`-1`) or after (`1`).
    pub fn step_frame(&mut self, by: i64) {
        if !self.animation_allowed {
            return;
        }
        if self.is_playing() {
            self.toggle_playback();
        }
        let frame = self.tab.session.frame() + by;
        self.edit_settled(|session| session.set_frame(frame));
    }

    /// Goes to the key before (`-1`) or after (`1`) of the current layer or
    /// the groups holding it.
    pub fn step_key(&mut self, direction: i32) {
        if !self.animation_allowed {
            return;
        }
        let Some(frame) = self.tab.session.neighbour_key(direction) else {
            return;
        };
        if self.is_playing() {
            self.toggle_playback();
        }
        self.edit_settled(|session| session.set_frame(i64::from(frame)));
    }

    /// Goes to `frame`, stopping playback.
    pub fn go_to_frame(&mut self, frame: u32) {
        if !self.animation_allowed {
            return;
        }
        if self.is_playing() {
            self.toggle_playback();
        }
        self.edit_settled(|session| session.set_frame(i64::from(frame)));
    }
}

impl Canvas {
    /// Shows `pose` for the current layer without keying it yet.
    pub fn preview_pose(&mut self, pose: Pose) {
        if !self.animation_allowed {
            return;
        }
        let layer = self.tab.session.current_layer();
        let pivot = self.default_pivot_of(layer);
        self.tab.posed += 1;
        self.tab.session.drag_poses(vec![Posing {
            layer,
            pose,
            pivot: Some(pivot),
        }]);
    }

    /// How the current layer's key on this frame eases on to the next.
    pub fn set_ease(&mut self, ease: ugu_core::keys::Ease) {
        if !self.animation_allowed {
            return;
        }
        let layer = self.tab.session.current_layer();
        let frame = self.tab.session.cycle();
        if let Err(error) = self.edit(|session| session.set_ease(layer, frame, ease)) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("pose-failed"),
                &error,
            ));
        }
    }
}

fn clamp_offset(offset: [f64; 2]) -> [f64; 2] {
    [
        offset[0].clamp(-limits::OFFSET, limits::OFFSET),
        offset[1].clamp(-limits::OFFSET, limits::OFFSET),
    ]
}

fn compute_drag_poses(
    drag: &PoseDrag,
    now_doc: [f64; 2],
    shift: bool,
    pixel_mode: bool,
    clip_studio: bool,
) -> Vec<Posing> {
    let now_doc = if clip_studio && shift && matches!(drag.grip, Grip::Move) {
        super::axis_locked(drag.start_doc, now_doc)
    } else {
        now_doc
    };
    if drag.targets.len() == 1 {
        let target = &drag.targets[0];
        let [from, to] = [drag.start_doc, now_doc].map(|pt| target.outer_inv.apply(pt));
        let centre = [
            target.pivot[0] + target.base.offset[0],
            target.pivot[1] + target.base.offset[1],
        ];
        let mut pose = target.base;
        match drag.grip {
            Grip::Move => {
                let mut by = [to[0] - from[0], to[1] - from[1]];
                if pixel_mode {
                    by = by.map(f64::round);
                }
                pose.offset =
                    clamp_offset([target.base.offset[0] + by[0], target.base.offset[1] + by[1]]);
            }
            Grip::Rotate => {
                let angle = |[x, y]: [f64; 2]| (y - centre[1]).atan2(x - centre[0]).to_degrees();
                let delta = (angle(to) - angle(from) + 180.0).rem_euclid(360.0) - 180.0;
                let mut rotation = target.base.rotation + delta;
                if shift {
                    rotation = (rotation / SNAP).round() * SNAP;
                }
                pose.rotation = rotation.clamp(-limits::ROTATION, limits::ROTATION);
            }
            Grip::Scale(_) => {
                let reach = |[x, y]: [f64; 2]| (x - centre[0]).hypot(y - centre[1]);
                let (was, now) = (reach(from), reach(to));
                if was > 0.0 {
                    pose.scale = (target.base.scale * now / was)
                        .clamp(*limits::SCALE.start(), *limits::SCALE.end());
                }
            }
        }
        return vec![Posing {
            layer: target.layer,
            pose,
            pivot: Some(target.pivot),
        }];
    }

    match drag.grip {
        Grip::Move => drag
            .targets
            .iter()
            .map(|target| {
                let [from, to] = [drag.start_doc, now_doc].map(|pt| target.outer_inv.apply(pt));
                let mut by = [to[0] - from[0], to[1] - from[1]];
                if pixel_mode {
                    by = by.map(f64::round);
                }
                let mut pose = target.base;
                pose.offset =
                    clamp_offset([target.base.offset[0] + by[0], target.base.offset[1] + by[1]]);
                Posing {
                    layer: target.layer,
                    pose,
                    pivot: Some(target.pivot),
                }
            })
            .collect(),
        Grip::Rotate => {
            let angle =
                |[x, y]: [f64; 2]| (y - drag.centre[1]).atan2(x - drag.centre[0]).to_degrees();
            let mut delta_deg =
                (angle(now_doc) - angle(drag.start_doc) + 180.0).rem_euclid(360.0) - 180.0;
            if shift {
                delta_deg = (delta_deg / SNAP).round() * SNAP;
            }
            let doc_rot = Affine::rotation_about(delta_deg.to_radians(), drag.centre);
            drag.targets
                .iter()
                .map(|target| {
                    let old_pivot_parent = [
                        target.pivot[0] + target.base.offset[0],
                        target.pivot[1] + target.base.offset[1],
                    ];
                    let old_pivot_doc = target.outer.apply(old_pivot_parent);
                    let new_pivot_doc = doc_rot.apply(old_pivot_doc);
                    let new_pivot_parent = target.outer_inv.apply(new_pivot_doc);
                    let mut pose = target.base;
                    pose.offset = clamp_offset([
                        new_pivot_parent[0] - target.pivot[0],
                        new_pivot_parent[1] - target.pivot[1],
                    ]);
                    pose.rotation = (target.base.rotation + delta_deg * target.outer_det_sign)
                        .clamp(-limits::ROTATION, limits::ROTATION);
                    Posing {
                        layer: target.layer,
                        pose,
                        pivot: Some(target.pivot),
                    }
                })
                .collect()
        }
        Grip::Scale(_) => {
            let reach = |[x, y]: [f64; 2]| (x - drag.centre[0]).hypot(y - drag.centre[1]);
            let (was, now) = (reach(drag.start_doc), reach(now_doc));
            let mut factor = if was > 0.0 { now / was } else { 1.0 };
            // Keep the group rigid by clamping the shared factor so every
            // layer stays within `limits::SCALE`.
            let (min_scale, max_scale) = (*limits::SCALE.start(), *limits::SCALE.end());
            let mut low = 0.0_f64;
            let mut high = f64::INFINITY;
            for target in &drag.targets {
                if target.base.scale > 0.0 {
                    low = low.max(min_scale / target.base.scale);
                    high = high.min(max_scale / target.base.scale);
                }
            }
            if low <= high {
                factor = factor.clamp(low, high);
            }
            drag.targets
                .iter()
                .map(|target| {
                    let old_pivot_parent = [
                        target.pivot[0] + target.base.offset[0],
                        target.pivot[1] + target.base.offset[1],
                    ];
                    let old_pivot_doc = target.outer.apply(old_pivot_parent);
                    let new_pivot_doc = [
                        drag.centre[0] + (old_pivot_doc[0] - drag.centre[0]) * factor,
                        drag.centre[1] + (old_pivot_doc[1] - drag.centre[1]) * factor,
                    ];
                    let new_pivot_parent = target.outer_inv.apply(new_pivot_doc);
                    let mut pose = target.base;
                    pose.offset = clamp_offset([
                        new_pivot_parent[0] - target.pivot[0],
                        new_pivot_parent[1] - target.pivot[1],
                    ]);
                    pose.scale = (target.base.scale * factor).clamp(min_scale, max_scale);
                    Posing {
                        layer: target.layer,
                        pose,
                        pivot: Some(target.pivot),
                    }
                })
                .collect()
        }
    }
}

fn ancestor_transform(document: &Document, layer: LayerId, cycle: u32) -> Affine {
    document
        .ancestors(layer)
        .unwrap_or_default()
        .iter()
        .rev()
        .filter_map(|group| group.keys().at(cycle, document.frames))
        .reduce(|inner, outer| inner.then(outer))
        .unwrap_or(Affine::IDENTITY)
}

fn point_in_quad(point: [f64; 2], quad: [[f64; 2]; 4]) -> bool {
    (0..4).all(|index| {
        let [a, b] = [quad[index], quad[(index + 1) % 4]];
        let cross = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
        cross >= 0.0
    }) || (0..4).all(|index| {
        let [a, b] = [quad[index], quad[(index + 1) % 4]];
        let cross = (b[0] - a[0]) * (point[1] - a[1]) - (b[1] - a[1]) * (point[0] - a[0]);
        cross <= 0.0
    })
}

/// The 8 handle positions of `id`'s drawn pixels (or the canvas when empty)
/// as `document` shows it on `cycle`, in document pixels.
fn layer_box_handles(
    document: &Document,
    split: Option<&Split>,
    id: LayerId,
    cycle: u32,
) -> Option<[[f64; 2]; 8]> {
    let layer = document.layer(id)?;
    let [width, height] = document.canvas.map(f64::from);
    let fallback = [0.0, 0.0, width, height];
    let bounds = match &layer.kind {
        LayerKind::Filter(_) => return None,
        LayerKind::Paint(_) => split
            .and_then(|split| split.painted(id))
            .map(|rect| rect.map(f64::from))
            .unwrap_or(fallback),
        LayerKind::Group(group) => split
            .and_then(|split| group_local_painted_bounds(document, split, group, cycle))
            .unwrap_or(fallback),
    };
    let transform = document.transform(id, cycle).unwrap_or(Affine::IDENTITY);
    Some(HANDLES.map(|handle| transform.apply(handle_point(bounds, handle))))
}

/// Union of the drawn bounds of `group`'s visible descendants, in `group`'s
/// own pixel space on `cycle`.
fn group_local_painted_bounds(
    document: &Document,
    split: &Split,
    group: &Group,
    cycle: u32,
) -> Option<[f64; 4]> {
    let mut bounds: Option<[f64; 4]> = None;
    let mut add = |rect: [f64; 4], transform: Affine| {
        for corner in [
            [rect[0], rect[1]],
            [rect[2], rect[1]],
            [rect[2], rect[3]],
            [rect[0], rect[3]],
        ] {
            let [x, y] = transform.apply(corner);
            bounds = Some(match bounds {
                Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(x), b.max(y)],
                None => [x, y, x, y],
            });
        }
    };
    let children: Vec<&Layer> = match &group.cels {
        Some(cels) => keys::exposed(cels, cycle)
            .and_then(|cel_id| group.children.iter().find(|child| child.id == cel_id))
            .into_iter()
            .collect(),
        None => group.children.iter().collect(),
    };
    for child in children {
        if !layer_visible_here(child, cycle, document.frames) {
            continue;
        }
        let child_transform = child
            .keys()
            .at(cycle, document.frames)
            .unwrap_or(Affine::IDENTITY);
        match &child.kind {
            LayerKind::Paint(_) => {
                if let Some(rect) = split.painted(child.id) {
                    add(rect.map(f64::from), child_transform);
                }
            }
            LayerKind::Group(nested) => {
                if let Some(rect) = group_local_painted_bounds(document, split, nested, cycle) {
                    add(rect, child_transform);
                }
            }
            LayerKind::Filter(_) => {}
        }
    }
    bounds
}

fn layer_visible_here(layer: &Layer, cycle: u32, frames: u32) -> bool {
    layer.visible && layer.opacity() > 0.0 && layer.keys().opacity(cycle, frames) > 0.0
}

fn paint_hit(
    document: &Document,
    split: &Split,
    id: LayerId,
    cycle: u32,
    doc_point: [f64; 2],
) -> bool {
    let local = match document.transform(id, cycle).and_then(|t| t.inverse()) {
        Some(inv) => inv.apply(doc_point),
        None => doc_point,
    };
    let x = local[0].floor();
    let y = local[1].floor();
    if x < 0.0 || y < 0.0 {
        return false;
    }
    split.covers(id, x as u32, y as u32) == Some(true)
}

/// Whether `layer` has any non-transparent pixel at `doc_point` on `cycle`
/// (used to check whether a clipped layer's base shows it there).
fn any_pixel_hit(
    document: &Document,
    split: &Split,
    layer: &Layer,
    cycle: u32,
    doc_point: [f64; 2],
) -> bool {
    if !layer_visible_here(layer, cycle, document.frames) || !split.mask_allows(layer, doc_point) {
        return false;
    }
    match &layer.kind {
        LayerKind::Paint(_) => paint_hit(document, split, layer.id, cycle, doc_point),
        LayerKind::Filter(_) => false,
        LayerKind::Group(group) => {
            if let Some(cels) = &group.cels {
                let Some(cel_id) = keys::exposed(cels, cycle) else {
                    return false;
                };
                return group
                    .children
                    .iter()
                    .find(|child| child.id == cel_id)
                    .is_some_and(|cel| any_pixel_hit(document, split, cel, cycle, doc_point));
            }
            // A clipped child only shows where its unclipped base already has
            // alpha, so checking unclipped non-filter children is exact.
            group.children.iter().any(|child| {
                !child.clip_to_below()
                    && !matches!(child.kind, LayerKind::Filter(_))
                    && any_pixel_hit(document, split, child, cycle, doc_point)
            })
        }
    }
}

fn hit_in_list(
    document: &Document,
    split: &Split,
    layers: &[Layer],
    cycle: u32,
    doc_point: [f64; 2],
    skip_locked: bool,
) -> Option<LayerId> {
    // Match `RenderPlan::add` to pair each clipped sibling with its base.
    let mut base_of: Vec<Option<usize>> = vec![None; layers.len()];
    let mut current_base: Option<usize> = None;
    for (index, layer) in layers.iter().enumerate() {
        if matches!(layer.kind, LayerKind::Filter(_)) {
            continue;
        }
        if !layer_visible_here(layer, cycle, document.frames) {
            if !layer.clip_to_below() {
                current_base = None;
            }
            continue;
        }
        if layer.clip_to_below() {
            base_of[index] = current_base;
        } else {
            current_base = Some(index);
            base_of[index] = Some(index);
        }
    }

    for (index, layer) in layers.iter().enumerate().rev() {
        if matches!(layer.kind, LayerKind::Filter(_)) {
            continue;
        }
        if !layer_visible_here(layer, cycle, document.frames)
            || !split.mask_allows(layer, doc_point)
        {
            continue;
        }
        if layer.clip_to_below() {
            let Some(base_index) = base_of[index] else {
                continue;
            };
            if !any_pixel_hit(document, split, &layers[base_index], cycle, doc_point) {
                continue;
            }
        }
        if skip_locked && document.locked(layer.id) {
            continue;
        }
        match &layer.kind {
            LayerKind::Paint(_) => {
                if paint_hit(document, split, layer.id, cycle, doc_point) {
                    return Some(layer.id);
                }
            }
            LayerKind::Group(group) => {
                if let Some(cels) = &group.cels {
                    if let Some(cel_id) = keys::exposed(cels, cycle)
                        && let Some(cel) = group.children.iter().find(|child| child.id == cel_id)
                        && layer_visible_here(cel, cycle, document.frames)
                        && !(skip_locked && document.locked(cel.id))
                        && let Some(hit) = hit_in_list(
                            document,
                            split,
                            std::slice::from_ref(cel),
                            cycle,
                            doc_point,
                            skip_locked,
                        )
                    {
                        return Some(hit);
                    }
                } else if let Some(hit) = hit_in_list(
                    document,
                    split,
                    &group.children,
                    cycle,
                    doc_point,
                    skip_locked,
                ) {
                    return Some(hit);
                }
            }
            LayerKind::Filter(_) => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotating_across_branch_cut_does_not_jump_360_degrees() {
        let target = PoseTarget {
            layer: LayerId(1),
            base: Pose::REST,
            pivot: [50.0, 50.0],
            outer: Affine::IDENTITY,
            outer_inv: Affine::IDENTITY,
            outer_det_sign: 1.0,
        };
        // Start just above the -x ray (~175°), drag just below it (~-175°):
        // shortest rotation is +10°, not -350°.
        let drag = PoseDrag {
            grip: Grip::Rotate,
            start_client: [0.0, 54.0],
            start_doc: [0.0, 54.0],
            targets: vec![target],
            centre: [50.0, 50.0],
            moved: true,
            click_reach: 0.0,
            click_select: None,
        };
        let posed = compute_drag_poses(&drag, [0.0, 46.0], false, false, false);
        assert_eq!(posed.len(), 1);
        let deg = posed[0].pose.rotation;
        assert!(
            deg > 0.0 && deg < 20.0,
            "expected small positive rotation, got {deg}"
        );
    }
}
