// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The transform box: a pending transform of the selected part, changed by
//! dragging its handles on the canvas and shown on the edited layer as it
//! would be applied.

use ugu_core::edit::EditError;
use ugu_core::ops::{Affine, Sampling};
use ugu_render::moving::{Glance, Moving};
use ugu_render::raster::PixelRect;
use ugu_render::transform::Moved;
use ugu_session::{Bake, Ended, FillError, PixelMove, PixelTransform, Session};

use crate::i18n::tr;

use super::{Canvas, Interaction, Key, preview_shrink, union};

/// Logical pixels from a handle's middle that still grab it.
pub(super) const HANDLE_REACH: f64 = 7.0;
const SNAP: f64 = std::f64::consts::PI / 12.0;
/// Selections smaller than this many pixels are shown at full size while
/// dragged: changing them takes a few milliseconds.
const GLANCE_LEAST: f64 = 1024.0 * 1024.0;

/// What a drag on the transform box changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    Move,
    /// A corner or an edge: -1, 0 or 1 across and down from the middle.
    Scale([i8; 2]),
    Rotate,
}

/// What a preview shows: the transform (affine or free-transform quad),
/// sampling and whether the selected part stays.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    Affine(Affine, Sampling, bool),
    Free([[f64; 2]; 4], Sampling, bool),
}

type AffineShown = (Affine, Sampling, bool);

/// The preview of a pending transform and what it shows.
pub(super) enum Preview {
    Pixels(Box<PixelPreview>),
    Placement {
        original: Box<Option<Moved>>,
        shown: Option<Moved>,
        ops: usize,
    },
}

pub(super) struct PixelPreview {
    moving: Moving,
    original_moved: Option<Moved>,
    bake: Option<Bake>,
    sampling: Sampling,
    ops: usize,
    shown: Option<Shown>,
    /// While a large selection is dragged: the transform where it is seen,
    /// as small as it is seen, and what it shows; the layer follows when the
    /// drag ends.
    glance: Option<(Glance, Option<AffineShown>)>,
}

impl Preview {
    fn matches_commit(&self, session: &Session) -> bool {
        use ugu_core::ops::Op;
        let doc = session.document();
        let ops = super::layer_ops(doc, session.current_layer());
        let moved = session
            .layer_transform()
            .and_then(|m| Moved::new(m, session.pixel_mode()));
        let preview = match self {
            Self::Placement {
                shown, ops: before, ..
            } => return moved == *shown && ops.len() == *before,
            Self::Pixels(preview) => preview,
        };
        let pin = preview.bake.and_then(|bake| bake.pin);
        if preview.glance.is_some() || ops.len() != preview.ops + 1 + usize::from(pin.is_some()) {
            return false;
        }
        if let Some(bake) = preview.bake {
            if moved != bake.outer.and_then(|m| Moved::new(m, session.pixel_mode())) {
                return false;
            }
            if let Some(own) = pin
                && !matches!(ops[preview.ops],
                Op::TransformSelection { transform, sampling, keep_source: false, .. }
                    if transform == own && preview.sampling == sampling)
            {
                return false;
            }
        }
        let (mask, shown) = match ops.last() {
            Some(Op::TransformSelection {
                mask,
                transform,
                sampling,
                keep_source,
            }) => (mask, Shown::Affine(*transform, *sampling, *keep_source)),
            Some(Op::FreeTransform {
                mask,
                corners,
                sampling,
                keep_source,
            }) => (mask, Shown::Free(*corners, *sampling, *keep_source)),
            _ => return false,
        };
        preview.shown == Some(shown) && doc.store.masks.get(mask) == Some(preview.moving.mask())
    }

    pub(super) fn glance(&self) -> Option<&Glance> {
        match self {
            Self::Pixels(p) => p.glance.as_ref().map(|(glance, _)| glance),
            Self::Placement { .. } => None,
        }
    }
}

/// The selected part's box: left, top, right, bottom before the transform.
fn source_box(canvas: &Canvas) -> Option<([f64; 4], Affine)> {
    let pending = canvas.tab.session.pending()?;
    let [left, top, width, height] = pending.bounds();
    Some(([left, top, left + width, top + height], pending.transform))
}

pub(super) fn handle_point([left, top, right, bottom]: [f64; 4], [x, y]: [i8; 2]) -> [f64; 2] {
    let pick = |low: f64, high: f64, at: i8| match at {
        -1 => low,
        1 => high,
        _ => (low + high) / 2.0,
    };
    [pick(left, right, x), pick(top, bottom, y)]
}

/// The eight handles, corners first.
pub const HANDLES: [[i8; 2]; 8] = [
    [-1, -1],
    [1, -1],
    [1, 1],
    [-1, 1],
    [0, -1],
    [1, 0],
    [0, 1],
    [-1, 0],
];

impl Canvas {
    /// The transform box's corners and handles in document pixels, in the
    /// order of `HANDLES`; `None` without a pending transform.
    pub fn transform_box(&self) -> Option<[[f64; 2]; 8]> {
        let pending = self.tab.session.pending()?;
        if pending.is_free() {
            let [tl, tr, br, bl] = pending.display_corners();
            let mid = |a: [f64; 2], b: [f64; 2]| [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            return Some([
                tl,
                tr,
                br,
                bl,
                mid(tl, tr),
                mid(tr, br),
                mid(br, bl),
                mid(bl, tl),
            ]);
        }
        let (bounds, transform) = source_box(self)?;
        Some(HANDLES.map(|handle| transform.apply(handle_point(bounds, handle))))
    }

    /// Left, top, right and bottom of the selection as shown, moved by a
    /// pending transform, in document pixels.
    pub fn selection_bounds(&self) -> Option<[f64; 4]> {
        if let Some(corners) = self.transform_box() {
            return Some(corners.iter().fold(
                [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ],
                |[l, t, r, b], &[x, y]| [l.min(x), t.min(y), r.max(x), b.max(y)],
            ));
        }
        let [left, top, width, height] = self.tab.session.selection()?.mask().bounds.map(f64::from);
        Some([left, top, left + width, top + height])
    }

    /// Whether a drawing, selecting or transforming gesture is under way.
    pub fn is_dragging(&self) -> bool {
        !matches!(
            self.interaction,
            Interaction::Idle | Interaction::Panning { .. }
        )
    }

    /// What a drag starting at `position` (client physical pixels) would
    /// change; `None` without a pending transform.
    pub fn grip_at(&self, position: [f64; 2]) -> Option<Grip> {
        let pending = self.tab.session.pending()?;
        let box_pts = self.transform_box()?;
        let reach = HANDLE_REACH * f64::from(self.pixels_per_point);
        for (handle, &pt) in HANDLES.iter().zip(&box_pts) {
            let [x, y] = self.to_client(pt);
            if (x - position[0]).hypot(y - position[1]) <= reach {
                return Some(Grip::Scale(*handle));
            }
        }
        if pending.is_free() {
            let quad = [box_pts[0], box_pts[1], box_pts[2], box_pts[3]];
            let doc = self.to_document(position);
            return Some(if point_in_quad(doc, quad) {
                Grip::Move
            } else {
                Grip::Rotate
            });
        }
        let (bounds, transform) = source_box(self)?;
        let [x, y] = transform.inverse()?.apply(self.to_document(position));
        let [left, top, right, bottom] = bounds;
        Some(
            if (left..=right).contains(&x) && (top..=bottom).contains(&y) {
                Grip::Move
            } else {
                Grip::Rotate
            },
        )
    }

    pub(super) fn begin_transform_drag(&mut self, position: [f64; 2]) {
        let Some(grip) = self.grip_at(position) else {
            return;
        };
        // Holding Ctrl/Cmd while dragging a corner enters Free Transform,
        // matching Clip Studio Paint and Photoshop.
        let ctrl_corner =
            self.command_modifier && matches!(grip, Grip::Scale(h) if h[0] != 0 && h[1] != 0);
        if ctrl_corner
            && let Some(pending) = self.tab.session.pending()
            && !pending.is_free()
        {
            let corners = pending.display_corners();
            self.tab.session.set_free_corners(corners);
        }
        let Some(pending) = self.tab.session.pending() else {
            return;
        };
        let base_corners = pending.is_free().then(|| pending.display_corners());
        self.interaction = Interaction::Transforming {
            grip,
            start: self.to_document(position),
            base: pending.transform,
            base_corners,
        };
    }

    pub(super) fn drag_transform(&mut self, position: [f64; 2]) {
        let Interaction::Transforming {
            grip,
            start,
            base,
            base_corners,
        } = self.interaction
        else {
            return;
        };
        let point = self.to_document(position);
        let shift = self.modifiers.0;
        if let Some(corners) = base_corners {
            let mut next = corners;
            let mut by = [point[0] - start[0], point[1] - start[1]];
            if self.tab.session.pixel_mode() {
                by = by.map(f64::round);
            }
            match grip {
                Grip::Move => {
                    for c in &mut next {
                        c[0] += by[0];
                        c[1] += by[1];
                    }
                }
                Grip::Rotate => {
                    let centre = [
                        (corners[0][0] + corners[1][0] + corners[2][0] + corners[3][0]) * 0.25,
                        (corners[0][1] + corners[1][1] + corners[2][1] + corners[3][1]) * 0.25,
                    ];
                    let angle = |[x, y]: [f64; 2]| (y - centre[1]).atan2(x - centre[0]);
                    let mut turn = angle(point) - angle(start);
                    if shift {
                        turn = (turn / SNAP).round() * SNAP;
                    }
                    let rot = Affine::rotation_about(turn, centre);
                    for c in &mut next {
                        *c = rot.apply(*c);
                    }
                }
                Grip::Scale(handle) => match handle {
                    [-1, -1] => next[0] = [corners[0][0] + by[0], corners[0][1] + by[1]],
                    [1, -1] => next[1] = [corners[1][0] + by[0], corners[1][1] + by[1]],
                    [1, 1] => next[2] = [corners[2][0] + by[0], corners[2][1] + by[1]],
                    [-1, 1] => next[3] = [corners[3][0] + by[0], corners[3][1] + by[1]],
                    [0, -1] => {
                        for i in [0, 1] {
                            next[i] = [corners[i][0] + by[0], corners[i][1] + by[1]];
                        }
                    }
                    [1, 0] => {
                        for i in [1, 2] {
                            next[i] = [corners[i][0] + by[0], corners[i][1] + by[1]];
                        }
                    }
                    [0, 1] => {
                        for i in [2, 3] {
                            next[i] = [corners[i][0] + by[0], corners[i][1] + by[1]];
                        }
                    }
                    [-1, 0] => {
                        for i in [3, 0] {
                            next[i] = [corners[i][0] + by[0], corners[i][1] + by[1]];
                        }
                    }
                    _ => {}
                },
            }
            self.tab.session.set_free_corners(next);
            return;
        }
        let Some((bounds, _)) = source_box(self) else {
            return;
        };
        let transform = match grip {
            Grip::Move => {
                let mut by = [point[0] - start[0], point[1] - start[1]];
                // Whole pixels in pixel mode, so the pixels moved stay pixels.
                if self.tab.session.pixel_mode() {
                    by = by.map(f64::round);
                }
                base.then(Affine::translation(by[0], by[1]))
            }
            Grip::Rotate => {
                let centre = base.apply(handle_point(bounds, [0, 0]));
                let angle = |[x, y]: [f64; 2]| (y - centre[1]).atan2(x - centre[0]);
                let mut turn = angle(point) - angle(start);
                if shift {
                    // The box's own angle snaps, not the turn.
                    let [a, _, _, d, _, _] = base.0;
                    let now = d.atan2(a);
                    turn = ((now + turn) / SNAP).round() * SNAP - now;
                }
                base.then(Affine::rotation_about(turn, centre))
            }
            Grip::Scale(handle) => {
                let Some(inverse) = base.inverse() else {
                    return;
                };
                scaled(bounds, handle, inverse.apply(point), shift).then(base)
            }
        };
        // Shown once per frame by `sync`, with the newest transform: input
        // comes faster than a large selection can be drawn.
        self.tab.session.set_transform(transform);
    }

    fn ink_bounds(&self) -> Option<[u32; 4]> {
        let session = &self.tab.session;
        let layer = session.current_layer();
        if let Some((key, split)) = &self.tab.split
            && *key == self.key()
            && !split.redraw
            && split.layer == layer
            && split.edited_size().is_some()
        {
            return split.painted(layer);
        }
        // Ctrl+T can arrive before the render worker returns the last stroke.
        let doc = session.document();
        let plan =
            super::RenderPlan::reference(doc, super::Reference::Layer(layer), session.frame())
                .without_wobble();
        let pixels = ugu_render::document::DocumentRenderer::new(crate::cache::worker_threads())
            .render_isolated(doc, &plan)?;
        let [w, h] = doc.canvas;
        let mut bounds = [w, h, 0, 0];
        for (i, pixel) in pixels
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            if pixel[3] != 0 {
                let (x, y) = (i as u32 % w, i as u32 / w);
                let [l, t, r, b] = bounds;
                bounds = [l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)];
            }
        }
        (bounds[2] != 0).then_some(bounds)
    }

    /// Starts a transform of the selection or the current drawing (Ctrl+T).
    pub fn begin_transform(&mut self) {
        self.notice = None;
        if self.tab.session.pending().is_some() || !self.apply_text() {
            return;
        }
        let result = if self.tab.session.selection().is_some() {
            self.edit(Session::begin_transform)
        } else if let Some(bounds) = self.ink_bounds() {
            self.edit(|session| {
                session.begin_layer_transform_with_reach(
                    bounds,
                    false,
                    ugu_render::document::paint_reach,
                )
            })
        } else {
            self.notice = Some(tr("transform-empty").to_owned());
            return;
        };
        if let Err(error) = result {
            self.fill_notice(&error);
        }
        self.refresh_preview();
    }

    /// Starts a projective Free Transform (Ctrl+Shift+T), or upgrades a pending
    /// affine transform to Free Transform.
    pub fn begin_free_transform(&mut self) {
        self.notice = None;
        if let Some(pending) = self.tab.session.pending() {
            if !pending.is_free() {
                let corners = pending.display_corners();
                self.tab.session.set_free_corners(corners);
                self.refresh_preview();
            }
            return;
        }
        if !self.apply_text() {
            return;
        }
        let result = if self.tab.session.selection().is_some() {
            self.edit(Session::begin_free_transform)
        } else if let Some(bounds) = self.ink_bounds() {
            self.edit(|session| {
                session.begin_layer_transform_with_reach(
                    bounds,
                    true,
                    ugu_render::document::paint_reach,
                )
            })
        } else {
            self.notice = Some(tr("transform-empty").to_owned());
            return;
        };
        if let Err(error) = result {
            self.fill_notice(&error);
        }
        self.refresh_preview();
    }

    /// Starts a live whole-layer (or selection) translation drag without
    /// creating animation keyframes (still-image `K` / `Ctrl+Click` move).
    pub(super) fn begin_still_move_drag(&mut self, position: [f64; 2]) {
        self.notice = None;
        if !self.apply_text() {
            return;
        }
        let result = if self.tab.session.selection().is_some() {
            self.edit(Session::begin_transform)
        } else if let Some(bounds) = self.ink_bounds() {
            self.edit(|session| {
                session.begin_layer_transform_with_reach(
                    bounds,
                    false,
                    ugu_render::document::paint_reach,
                )
            })
        } else {
            return;
        };
        if let Err(error) = result {
            self.fill_notice(&error);
            return;
        }
        if self.clip_studio && self.modifiers.1 {
            self.tab.session.set_keep_source(true);
        }
        self.refresh_preview();
        let Some(pending) = self.tab.session.pending() else {
            return;
        };
        self.interaction = Interaction::StillMoving {
            start: self.to_document(position),
            base: pending.transform,
            moved: false,
        };
    }

    pub(super) fn drag_still_move(&mut self, position: [f64; 2]) {
        let Interaction::StillMoving { start, base, .. } = self.interaction else {
            return;
        };
        let point = self.to_document(position);
        let point = if self.clip_studio && self.modifiers.0 {
            super::axis_locked(start, point)
        } else {
            point
        };
        let mut by = [point[0] - start[0], point[1] - start[1]];
        if self.tab.session.pixel_mode() {
            by = by.map(f64::round);
        }
        if by != [0.0, 0.0]
            && let Interaction::StillMoving { moved, .. } = &mut self.interaction
        {
            *moved = true;
        }
        let transform = base.then(Affine::translation(by[0], by[1]));
        self.tab.session.set_transform(transform);
    }

    pub(super) fn end_still_move(&mut self, position: [f64; 2]) {
        self.drag_still_move(position);
        let moved = matches!(
            self.interaction,
            Interaction::StillMoving { moved: true, .. }
        );
        self.interaction = Interaction::Idle;
        if moved {
            self.apply_transform();
        } else {
            self.cancel_transform();
        }
    }

    /// Nudges the current paint layer by `(dx, dy)` pixels without keyframes.
    pub fn nudge_layer(&mut self, dx: f64, dy: f64) {
        self.notice = None;
        if let Err(error) = self.edit(|session| session.translate_layer(dx, dy)) {
            self.fill_notice(&error);
        }
    }

    /// Whether no transform is left pending.
    pub fn apply_transform(&mut self) -> bool {
        // Enter commits the current drag, whereas cancelling restores its base.
        if matches!(
            self.interaction,
            Interaction::Transforming { .. } | Interaction::StillMoving { .. }
        ) {
            self.interaction = Interaction::Idle;
        }
        if let Err(error) = self.edit(|session| session.apply_transform()) {
            self.notice = Some(super::failed_because(
                crate::i18n::tr("transform-failed"),
                &error,
            ));
        }
        self.tab.session.pending().is_none()
    }

    /// Applies a pending transform or placed text, as what comes next
    /// would leave it out or end it; whether nothing is left pending.
    pub fn apply_pending(&mut self) -> bool {
        self.apply_transform() && self.apply_text()
    }

    /// Makes `change`, which applies a pending transform or placed text
    /// first; when they cannot be, says so and leaves them pending.
    pub fn edit_settled<R: Default>(
        &mut self,
        change: impl FnOnce(&mut Session) -> Result<R, EditError>,
    ) -> R {
        self.edit(change).unwrap_or_else(|_| {
            self.notice = Some(tr("restyle-pending").to_owned());
            R::default()
        })
    }

    /// Changes the tool, saying why when a pending transform or placed text
    /// the document cannot take keeps it.
    pub fn choose_tool(&mut self, tool: ugu_session::Tool) -> bool {
        if self.set_tool(tool).is_err() {
            self.notice = Some(tr("restyle-pending").to_owned());
            return false;
        }
        true
    }

    pub fn cancel_transform(&mut self) {
        self.edit(|session| session.cancel_transform());
    }

    pub fn flip(&mut self, horizontally: bool) {
        self.notice = None;
        if let Err(error) = self.edit(|session| session.flip(horizontally)) {
            self.fill_notice(&error);
        }
        self.refresh_preview();
    }

    /// Duplicate: whether the selected part also stays where it was.
    pub fn set_duplicate(&mut self, keep: bool) {
        self.notice = None;
        let begun = self.edit(|session| {
            session.begin_transform()?;
            session.set_keep_source(keep);
            Ok::<_, FillError>(())
        });
        if let Err(error) = begun {
            self.fill_notice(&error);
        }
        self.refresh_preview();
    }

    pub fn delete_selected(&mut self) {
        self.selection_edit(Session::delete_selected);
    }

    pub fn selection_edit(
        &mut self,
        change: impl FnOnce(&mut Session) -> Result<ugu_core::edit::Outcome, FillError>,
    ) {
        self.notice = None;
        if let Err(error) = self.edit(change) {
            self.fill_notice(&error);
        }
    }

    pub fn set_transform_sampling(&mut self, sampling: Sampling) {
        self.tools.transform_sampling = sampling;
        self.edit(|_| ());
        self.refresh_preview();
    }

    /// After the session changed: ends the preview of a transform or text
    /// that ended, keeping its pixels when it was applied and nothing else
    /// changed the split's layer and frame, and shows a pending one.
    pub(super) fn follow_transform(&mut self, before: Key) {
        match self.tab.session.take_ended() {
            Some(Ended::Applied { revision }) => {
                let after = self.key();
                let preview = self.tab.preview.take();
                let matches_commit = preview
                    .as_ref()
                    .is_none_or(|p| p.matches_commit(&self.tab.session));
                let placing = self.tab.text_preview.take().map(|preview| preview.placing);
                if let Some((key, split)) = &mut self.tab.split
                    && (preview.is_some() || placing.is_some())
                {
                    if matches_commit
                        && *key == before
                        && after.version.revision == revision
                        && after.layer == key.layer
                        && after.frame == key.frame
                    {
                        if let Some(placing) = placing {
                            split.end_place(placing, true);
                        }
                        if let Some(Preview::Pixels(preview)) = preview {
                            split.end_move(preview.moving, true);
                        }
                        *key = after;
                    } else {
                        self.tab.split = None;
                        self.tab.outline_changed = None;
                    }
                }
            }
            Some(Ended::Dropped) => {
                self.restore_preview();
                if let (Some(preview), Some((_, split))) =
                    (self.tab.text_preview.take(), &mut self.tab.split)
                {
                    let rect = split.end_place(preview.placing, false);
                    self.recomposite(rect);
                }
            }
            None => {}
        }
        self.refresh_preview();
        self.refresh_text_preview();
    }

    /// Where and how small a dragged transform is shown: the part of the
    /// canvas in view, as small as keeps a pixel for every screen pixel.
    /// `None` when no large selection is dragged, or when that would be no
    /// fewer pixels than the canvas.
    fn glance_view(&self) -> Option<(PixelRect, u32)> {
        if !matches!(
            self.interaction,
            Interaction::Transforming {
                base_corners: None,
                ..
            } | Interaction::StillMoving { .. }
        ) {
            return None;
        }
        let ([left, top, right, bottom], _) = source_box(self)?;
        if (right - left) * (bottom - top) < GLANCE_LEAST {
            return None;
        }
        let size = self.tab.session.document().canvas;
        let rect = ugu_render::compose::clamp(self.in_view()?, size)?;
        let shrink = preview_shrink(self.tab.scale);
        let rect = [
            rect[0] / shrink * shrink,
            rect[1] / shrink * shrink,
            rect[2],
            rect[3],
        ];
        let pixels = u64::from(rect[2] - rect[0]) * u64::from(rect[3] - rect[1])
            / u64::from(shrink * shrink);
        (pixels * 2 <= u64::from(size[0]) * u64::from(size[1])).then_some((rect, shrink))
    }

    /// Shows the pending transform on the split's layer, once the split of
    /// the state it applies to is here.
    pub(super) fn refresh_preview(&mut self) {
        let key = self.key();
        let Some(pending) = self.tab.session.pending() else {
            self.tab.preview = None;
            return;
        };
        let Some((shown, split)) = &self.tab.split else {
            self.tab.preview = None;
            return;
        };
        if *shown != key || split.layer != pending.layer {
            return;
        }
        if pending.is_identity() {
            self.restore_preview();
            return;
        }
        if let Some((_, screen)) = self.tab.session.pending_key_move() {
            let shown = screen.and_then(|m| Moved::new(m, self.tab.session.pixel_mode()));
            if matches!(&self.tab.preview, Some(Preview::Placement { shown: old, .. }) if *old == shown)
            {
                return;
            }
            if matches!(self.tab.preview, Some(Preview::Pixels(_))) {
                self.restore_preview();
            }
            let Some((_, split)) = &mut self.tab.split else {
                return;
            };
            let original = match self.tab.preview.take() {
                Some(Preview::Placement { original, .. }) => original,
                _ => Box::new(split.moved),
            };
            if split.set_edited_moved(shown) {
                let ops = super::layer_ops(self.tab.session.document(), key.layer).len();
                self.tab.preview = Some(Preview::Placement {
                    original,
                    shown,
                    ops,
                });
                self.recomposite_placement();
            }
            return;
        }
        let Some(pixels) = self.tab.session.pending_pixel_move() else {
            self.restore_preview();
            return;
        };
        let sampling = self.tab.session.sampling(self.tools.transform_sampling);
        let keep = pending.keep_source;
        let reuse = matches!(&self.tab.preview, Some(Preview::Pixels(p))
            if p.moving.mask() == pixels.selection.mask() && p.bake == pixels.bake
                && (p.bake.and_then(|b| b.pin).is_none() || p.sampling == sampling));
        if !reuse {
            self.restore_preview();
        }
        self.refresh_pixel_preview(pixels, sampling, keep);
    }

    /// Undo any pre-bake as well as the last drag before switching modes.
    fn restore_preview(&mut self) {
        let (Some(preview), Some((_, split))) = (self.tab.preview.take(), &mut self.tab.split)
        else {
            return;
        };
        match preview {
            Preview::Placement { original, .. } => {
                split.set_edited_moved(*original);
            }
            Preview::Pixels(preview) => {
                let rect = split.end_move(preview.moving, false);
                if preview.bake.is_none() {
                    self.recomposite(rect);
                    return;
                }
                split.set_edited_moved(preview.original_moved);
                if let Some(rect) = rect
                    && split.has_outline()
                {
                    split.refresh_outline(&[], None, rect);
                }
            }
        }
        self.recomposite_placement();
    }

    // A placement changes both the old and new footprint. Neither is a
    // dirty rectangle in layer pixels, so composite directly in screen space.
    fn recomposite_placement(&mut self) {
        let [w, h] = self.tab.session.document().canvas;
        self.recomposite_screen([0, 0, w, h]);
    }

    fn refresh_pixel_preview(&mut self, pixels: PixelMove, sampling: Sampling, keep: bool) {
        let view = self.glance_view();
        let Some((_, split)) = self.tab.split.as_mut() else {
            return;
        };
        let threads = crate::cache::worker_threads().min(8);
        if self.tab.preview.is_none() {
            let original_moved = split.moved;
            let mask = pixels.selection.mask();
            let moving = match pixels.bake.and_then(|bake| bake.pin) {
                Some(own) => split.begin_baked_move(own, sampling, mask, threads),
                None => split.begin_move(mask, threads),
            };
            let Some(moving) = moving else { return };
            if let Some(bake) = pixels.bake {
                let moved = bake
                    .outer
                    .and_then(|m| Moved::new(m, self.tab.session.pixel_mode()));
                if !split.set_edited_moved(moved) {
                    split.end_move(moving, false);
                    return;
                }
            }
            self.tab.preview = Some(Preview::Pixels(Box::new(PixelPreview {
                moving,
                original_moved,
                ops: super::layer_ops(self.tab.session.document(), split.layer).len(),
                bake: pixels.bake,
                sampling,
                shown: None,
                glance: None,
            })));
        }
        let Some(Preview::Pixels(preview)) = &mut self.tab.preview else {
            unreachable!()
        };
        let view =
            view.filter(|_| pixels.bake.is_none() && split.moved.is_none() && !split.has_outline());
        if let PixelTransform::Affine(transform) = pixels.transform
            && let Some(view) = view
        {
            let affine_wanted = (transform, sampling, keep);
            let started = std::time::Instant::now();
            if preview.glance.as_ref().map(|(g, _)| g.view()) != Some(view) {
                preview.glance = split
                    .glance(&preview.moving, view.0, view.1, threads)
                    .map(|glance| (glance, None));
                tracing::debug!(
                    ms = started.elapsed().as_secs_f64() * 1000.0,
                    ?view,
                    "transform glance made"
                );
            }
            if let Some((glance, glanced)) = &mut preview.glance {
                if *glanced != Some(affine_wanted) {
                    let started = std::time::Instant::now();
                    let rect = glance.show(affine_wanted.0, affine_wanted.1, affine_wanted.2);
                    *glanced = Some(affine_wanted);
                    self.upload = union(self.upload, rect);
                    tracing::debug!(
                        ms = started.elapsed().as_secs_f64() * 1000.0,
                        "transform glanced"
                    );
                }
                return;
            }
        }
        preview.glance = None;
        let wanted = match pixels.transform {
            PixelTransform::Affine(m) => Shown::Affine(m, sampling, keep),
            PixelTransform::Free(c) => Shown::Free(c, sampling, keep),
        };
        if preview.shown == Some(wanted) {
            return;
        }
        let started = std::time::Instant::now();
        let rect = match pixels.transform {
            PixelTransform::Affine(m) => split.show_move(&mut preview.moving, m, sampling, keep),
            PixelTransform::Free(c) => split.show_free_move(&mut preview.moving, c, sampling, keep),
        };
        preview.shown = Some(wanted);
        let layer = started.elapsed();
        if pixels.bake.is_some() {
            if split.has_outline() {
                let [w, h] = self.tab.session.document().canvas;
                split.refresh_outline(&[], None, [0, 0, w, h]);
            }
            self.recomposite_placement();
        } else {
            self.recomposite(rect);
        }
        tracing::debug!(
            ms = started.elapsed().as_secs_f64() * 1000.0,
            layer_ms = layer.as_secs_f64() * 1000.0,
            "transform shown"
        );
    }
}

/// Whether `point` lies inside the quadrilateral `quad` (convex or concave)
/// using standard ray-casting.
fn point_in_quad([px, py]: [f64; 2], quad: [[f64; 2]; 4]) -> bool {
    let mut inside = false;
    for i in 0..4 {
        let [ax, ay] = quad[i];
        let [bx, by] = quad[(i + 1) % 4];
        if (ay > py) != (by > py) {
            let x = ax + (py - ay) * (bx - ax) / (by - ay);
            if px < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// The scaling in the selection's own pixels that takes `handle` of
/// `bounds` to `point`, the opposite side staying; with `keep_ratio` both
/// ways alike.
fn scaled(bounds: [f64; 4], handle: [i8; 2], point: [f64; 2], keep_ratio: bool) -> Affine {
    let anchor = handle_point(bounds, handle.map(|at| -at));
    let grabbed = handle_point(bounds, handle);
    let size = [bounds[2] - bounds[0], bounds[3] - bounds[1]];
    let mut scale = [0, 1].map(|axis| {
        if handle[axis] == 0 {
            return 1.0;
        }
        let factor = (point[axis] - anchor[axis]) / (grabbed[axis] - anchor[axis]);
        // Never thinner than a pixel, which would flatten it.
        let least = 1.0 / size[axis];
        if factor.abs() < least {
            least.copysign(factor)
        } else {
            factor
        }
    });
    if keep_ratio {
        let factor = match handle {
            [0, _] => scale[1],
            [_, 0] => scale[0],
            _ => {
                // Along the diagonal from the anchor.
                let along = [grabbed[0] - anchor[0], grabbed[1] - anchor[1]];
                let to = [point[0] - anchor[0], point[1] - anchor[1]];
                (to[0] * along[0] + to[1] * along[1]) / (along[0].powi(2) + along[1].powi(2))
            }
        };
        let factor = if factor.abs() < 1e-3 {
            1e-3_f64.copysign(factor)
        } else {
            factor
        };
        scale = [factor, factor];
    }
    // An edge with the ratio kept grows both ways about its middle.
    let centre = match handle {
        [0, _] if keep_ratio => [(bounds[0] + bounds[2]) / 2.0, anchor[1]],
        [_, 0] if keep_ratio => [anchor[0], (bounds[1] + bounds[3]) / 2.0],
        _ => anchor,
    };
    Affine::scaling_about(scale, centre)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handle_scales_from_the_opposite_side() {
        let bounds = [10.0, 20.0, 30.0, 60.0];
        let corner = scaled(bounds, [1, 1], [50.0, 70.0], false);
        assert_eq!(corner.apply([10.0, 20.0]), [10.0, 20.0]);
        assert_eq!(corner.apply([30.0, 60.0]), [50.0, 70.0]);
        let edge = scaled(bounds, [-1, 0], [0.0, 999.0], false);
        assert_eq!(edge.apply([10.0, 20.0]), [0.0, 20.0]);
        assert_eq!(edge.apply([30.0, 60.0]), [30.0, 60.0]);
        // Keeping the ratio, a corner follows the diagonal.
        let kept = scaled(bounds, [1, 1], [50.0, 60.0], true);
        let [x, y] = kept.apply([30.0, 60.0]);
        assert!(((x - 10.0) / 20.0 - (y - 20.0) / 40.0).abs() < 1e-9);
        // Past the anchor it flips, but never flattens.
        let thin = scaled(bounds, [1, 0], [10.0, 0.0], false);
        assert!(thin.inverse().is_some());
    }
}
