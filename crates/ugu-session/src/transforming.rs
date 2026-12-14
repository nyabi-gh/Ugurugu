// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The pending edit: moving, scaling, turning and flipping the selected part
//! of the current layer as one transform that is shown before it is applied,
//! so a run of changes resamples once. Applying is one undo step that moves
//! the selection along; undo, redo or Esc cancel it, and any other edit
//! applies it first, so no transform is dropped unseen.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::document::Document;
use ugu_core::document::LayerId;
use ugu_core::edit::{EditError, Outcome};
use ugu_core::history::{Group, History};
use ugu_core::ops::{Affine, Homography, Sampling};
use ugu_core::selection::Selection;
use ugu_core::store::limits;

use crate::{FillError, Session, selecting};

/// A transform of the selected part of a layer, not yet in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub layer: LayerId,
    /// The selection when the edit began; the transform moves it.
    pub selection: Arc<Selection>,
    pub transform: Affine,
    /// When `Some`, the transform is a projective Free Transform mapping
    /// `bounds()` corners `[TL, TR, BR, BL]` to these document coordinates.
    pub free_corners: Option<[[f64; 2]; 4]>,
    /// Duplicates: the selected part stays where it was too.
    pub keep_source: bool,
    layer_bounds: Option<[f64; 4]>,
    /// Layer-local source stays fixed as the handles move. An animated layer
    /// can paint beyond the still frame's handle rectangle.
    free_source: Option<Arc<Selection>>,
}

/// How a pending transform ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It is in the document as of this revision.
    Applied { revision: u64 },
    /// It left the document as it was.
    Dropped,
}

impl Session {
    pub fn pending(&self) -> Option<&Pending> {
        self.pending.as_ref()
    }

    /// Sampling used both when applying and when saving a pending transform.
    pub fn transform_sampling(&self) -> Sampling {
        self.sampling(self.style.sampling)
    }

    /// Starts transforming the selected part of the current layer; `false`
    /// when a transform is already pending.
    pub fn begin_transform(&mut self) -> Result<bool, FillError> {
        if self.pending.is_some() {
            return Ok(false);
        }
        self.prepare_transform()?;
        self.start_transform(None, None, false)
    }

    /// Starts projective Free Transform (`Ctrl+Shift+T`) on the active selection.
    pub fn begin_free_transform(&mut self) -> Result<bool, FillError> {
        if let Some(pending) = self.pending.as_mut() {
            pending.upgrade_to_free();
            return Ok(true);
        }
        self.prepare_transform()?;
        self.start_transform(None, None, true)
    }

    /// Use the full layer as the source on every frame, with handles around
    /// the ink visible on this frame. No selection enters the undo history.
    pub fn begin_layer_transform(&mut self, bounds: [u32; 4]) -> Result<bool, FillError> {
        self.begin_layer_transform_with_reach(bounds, false, |_, _| None)
    }

    /// Like `begin_layer_transform`, starting directly in projective Free Transform mode.
    pub fn begin_layer_free_transform(&mut self, bounds: [u32; 4]) -> Result<bool, FillError> {
        if let Some(pending) = self.pending.as_mut() {
            pending.upgrade_to_free();
            return Ok(true);
        }
        self.begin_layer_transform_with_reach(bounds, true, |_, _| None)
    }

    /// Keep the handles at the visible ink, but include every frame in the
    /// source. Without a known motion extent the entire canvas can be painted.
    pub fn begin_layer_transform_with_reach(
        &mut self,
        bounds: [u32; 4],
        free: bool,
        reach: impl FnOnce(&Document, &ugu_core::ops::PaintLayer) -> Option<[u32; 4]>,
    ) -> Result<bool, FillError> {
        if self.pending.is_some() || self.selection().is_some() {
            return Ok(false);
        }
        self.prepare_transform()?;
        let [l, t, r, b] = bounds.map(f64::from);
        let moved = self.layer_transform().unwrap_or(Affine::IDENTITY);
        let corners = [[l, t], [r, t], [r, b], [l, b]].map(|point| moved.apply(point));
        let [x, y] = corners[0];
        let [l, t, r, b] = corners.iter().fold([x, y, x, y], |[l, t, r, b], &[x, y]| {
            [l.min(x), t.min(y), r.max(x), b.max(y)]
        });
        let doc = self.document();
        let source = match doc.layer(self.layer).map(|layer| &layer.kind) {
            Some(ugu_core::document::LayerKind::Paint(paint))
                if ugu_core::ops::moves(
                    &paint.ops,
                    &doc.store,
                    doc.wobble,
                    paint.wobble.unwrap_or(doc.wobble),
                ) =>
            {
                let [w, h] = doc.canvas;
                let [x0, y0, x1, y1] = reach(doc, paint).unwrap_or([0, 0, w, h]);
                [
                    x0.min(bounds[0]),
                    y0.min(bounds[1]),
                    x1.max(bounds[2]),
                    y1.max(bounds[3]),
                ]
            }
            _ => bounds,
        };
        self.start_transform(Some([l, t, r - l, b - t]), Some(source), free)
    }

    fn prepare_transform(&mut self) -> Result<(), FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        Ok(())
    }

    fn start_transform(
        &mut self,
        layer_bounds: Option<[f64; 4]>,
        layer_source_bounds: Option<[u32; 4]>,
        free: bool,
    ) -> Result<bool, FillError> {
        let selection = if layer_bounds.is_some() {
            Arc::new(Selection::all(self.document().canvas).ok_or(FillError::NothingThere)?)
        } else {
            self.selection().cloned().ok_or(FillError::NoSelection)?
        };
        self.can_change_alpha()?;
        let free_source = if let Some(ink) = layer_source_bounds {
            let [w, h] = self.document().canvas;
            if ink == [0, 0, w, h] {
                Some(selection.clone())
            } else {
                Selection::rect(ink, [w, h]).map(Arc::new)
            }
        } else {
            self.in_layer(&selection)
        };
        let mut pending = Pending {
            layer: self.layer,
            selection,
            transform: Affine::IDENTITY,
            free_corners: None,
            keep_source: false,
            layer_bounds,
            free_source,
        };
        if free {
            pending.upgrade_to_free();
        }
        self.pending = Some(pending);
        Ok(true)
    }

    /// Moves corner `index` (`0=TL, 1=TR, 2=BR, 3=BL`) of the pending transform
    /// into projective Free Transform mode; returns `false` if degenerate.
    pub fn set_free_corner(&mut self, index: usize, pos: [f64; 2]) -> bool {
        let Some(pending) = self.pending.as_ref() else {
            return false;
        };
        if index >= 4
            || !pos
                .iter()
                .all(|v| v.is_finite() && v.abs() <= f64::from(limits::COORDINATE))
        {
            return false;
        }
        let mut corners = pending.display_corners();
        corners[index] = pos;
        self.set_free_corners(corners)
    }

    /// Replaces all 4 corners of the pending projective Free Transform;
    /// returns `false` if out of range or degenerate.
    pub fn set_free_corners(&mut self, corners: [[f64; 2]; 4]) -> bool {
        let moved = self.layer_transform();
        let Some(pending) = self.pending.as_mut() else {
            return false;
        };
        if !corners
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() <= f64::from(limits::COORDINATE))
        {
            return false;
        }
        let [l, t, w, h] = pending.bounds();
        if Homography::from_rect_to_quad([l, t, l + w, t + h], corners).is_none() {
            return false;
        }
        let previous = pending.free_corners;
        pending.free_corners = Some(corners);
        if pending.free_source.is_some() && pending.free_mask_corners(moved).is_none() {
            pending.free_corners = previous;
            return false;
        }
        true
    }

    /// Translates the selection, or the whole layer when there is none,
    /// without creating animation keyframes (for still-image `K` move & arrow nudges).
    pub fn translate_layer(&mut self, dx: f64, dy: f64) -> Result<Outcome, FillError> {
        if dx == 0.0 && dy == 0.0 {
            return Ok(Outcome::NoChange);
        }
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        self.can_change_alpha()?;
        let canvas = self.document().canvas;
        let (selection, layer_bounds) = if let Some(selection) = self.selection() {
            (selection.clone(), None)
        } else {
            let [w, h] = canvas.map(f64::from);
            (
                Arc::new(Selection::all(canvas).ok_or(FillError::NothingThere)?),
                Some([0., 0., w, h]),
            )
        };
        let pending = Pending {
            layer: self.layer,
            selection,
            transform: Affine::translation(dx, dy),
            free_corners: None,
            keep_source: false,
            layer_bounds,
            free_source: self.selection().and_then(|sel| self.in_layer(sel)),
        };
        let sampling = self.transform_sampling();
        let moved = self.layer_transform();
        Ok(self.history.group("Move layer", |group| {
            transform_into(group, &pending, sampling, moved)
        })?)
    }

    /// Replaces the pending transform; `false` when there is none, or the
    /// transform flattens the selection or takes it beyond the coordinates a
    /// document holds.
    pub fn set_transform(&mut self, transform: Affine) -> bool {
        let Some(pending) = self.pending.as_mut() else {
            return false;
        };
        let [left, top, width, height] = pending.bounds();
        let within = [
            [left, top],
            [left + width, top],
            [left + width, top + height],
            [left, top + height],
        ]
        .iter()
        .flat_map(|&corner| transform.apply(corner))
        .all(|value| value.abs() <= f64::from(limits::COORDINATE));
        if transform.inverse().is_none() || !within {
            return false;
        }
        pending.transform = transform;
        true
    }

    /// Whether the selected part also stays where it was.
    pub fn set_keep_source(&mut self, keep: bool) {
        if let Some(pending) = self.pending.as_mut() {
            pending.keep_source = keep;
        }
    }

    /// Puts the pending transform in the document; the selection follows
    /// it. An unmoved selection changes nothing. One the document cannot
    /// take stays pending.
    pub fn apply_transform(&mut self) -> Result<Outcome, EditError> {
        let Some(pending) = self.pending.take() else {
            return Ok(Outcome::NoChange);
        };
        if pending.is_identity() {
            self.ended = Some(Ended::Dropped);
            return Ok(Outcome::NoChange);
        }
        let sampling = self.transform_sampling();
        let moved = self.layer_transform();
        let outcome = match self.history.group("Transform selection", |group| {
            transform_into(group, &pending, sampling, moved)
        }) {
            Ok(outcome) => outcome,
            Err(error) => {
                self.pending = Some(pending);
                return Err(error);
            }
        };
        self.ended = Some(Ended::Dropped);
        if let Outcome::Committed(_) = outcome {
            self.ended = Some(Ended::Applied {
                revision: self.history.revision(),
            });
        }
        Ok(outcome)
    }

    /// Drops the pending transform; returns whether there was one.
    pub fn cancel_transform(&mut self) -> bool {
        let cancelled = self.pending.take().is_some();
        if cancelled {
            self.ended = Some(Ended::Dropped);
        }
        cancelled
    }

    /// How the last pending transform ended, once.
    pub fn take_ended(&mut self) -> Option<Ended> {
        self.ended.take()
    }

    /// Flips the selected part about the middle of where it is now, starting
    /// a pending transform when there is none.
    pub fn flip(&mut self, horizontally: bool) -> Result<(), FillError> {
        self.begin_transform()?;
        let pending = self.pending.as_ref().expect("begun above");
        if let Some([tl, tr, br, bl]) = pending.free_corners {
            self.set_free_corners(if horizontally {
                [tr, tl, bl, br]
            } else {
                [bl, br, tr, tl]
            });
            return Ok(());
        }
        let [left, top, width, height] = pending.bounds();
        let scale = if horizontally {
            [-1.0, 1.0]
        } else {
            [1.0, -1.0]
        };
        // About the selection's own axes and middle, so a turned selection
        // flips along its turned sides and stays where it is.
        let local = Affine::scaling_about(scale, [left + width / 2.0, top + height / 2.0]);
        self.set_transform(local.then(pending.transform));
        Ok(())
    }

    /// Clears the selected part of the current layer, after the pending
    /// transform if there is one.
    pub fn delete_selected(&mut self) -> Result<Outcome, FillError> {
        self.clear_selected(false)
    }

    pub fn clear_outside(&mut self) -> Result<Outcome, FillError> {
        self.clear_selected(true)
    }

    fn clear_selected(&mut self, outside: bool) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        self.can_clear()?;
        let on_mask = self.editing_mask();
        let layer = self.layer;
        let local = self.in_target(&selection);
        let target = if outside {
            match local {
                Some(area) => area.invert().map(Arc::new),
                None => Selection::all(self.document().canvas).map(Arc::new),
            }
        } else {
            local
        };
        let Some(selection) = target else {
            return Ok(Outcome::NoChange);
        };
        Ok(self
            .history
            .group(if on_mask { "Erase mask" } else { "Delete" }, |group| {
                let mask = selecting::stored_mask(group, &selection)?;
                if on_mask {
                    return crate::append_mask_op(
                        group,
                        layer,
                        ugu_core::ops::Op::ClearSelection { mask },
                    );
                }
                group.apply(|document| command::clear_selection(document, layer, mask))
            })?)
    }

    /// Applies the pending transform or placed text before another edit.
    /// What the document cannot take stays pending, and the edit is refused.
    pub fn settle(&mut self) -> Result<(), EditError> {
        self.apply_transform()?;
        self.apply_text()?;
        Ok(())
    }

    /// The document as saving after `settle` would write it, leaving the
    /// session as it is; `None` when nothing is pending or placed.
    pub fn settled_document(&self) -> Result<Option<Document>, EditError> {
        if self.pending.is_none() && self.placed.is_none() {
            return Ok(None);
        }
        let mut scratch = History::new(self.document().clone(), true);
        if let Some(pending) = &self.pending
            && !pending.is_identity()
        {
            let sampling = self.transform_sampling();
            let moved = self.layer_transform();
            scratch.group("", |group| transform_into(group, pending, sampling, moved))?;
        }
        if let Some(drawing) = self.text_drawing()
            && (!drawing.strokes.is_empty() || drawing.fill.is_some())
        {
            let color = self.style.text.color;
            scratch.group("", |group| crate::placing::text_into(group, drawing, color))?;
        }
        Ok(Some(scratch.into_document()))
    }
}

impl Pending {
    pub fn bounds(&self) -> [f64; 4] {
        self.layer_bounds
            .unwrap_or_else(|| self.selection.mask().bounds.map(f64::from))
    }

    pub fn base_corners(&self) -> [[f64; 2]; 4] {
        let [l, t, w, h] = self.bounds();
        [[l, t], [l + w, t], [l + w, t + h], [l, t + h]]
    }

    /// Current display corners (`[TL, TR, BR, BL]`), either from free corners or
    /// from applying the affine transform to `base_corners()`.
    pub fn display_corners(&self) -> [[f64; 2]; 4] {
        self.free_corners
            .unwrap_or_else(|| self.base_corners().map(|c| self.transform.apply(c)))
    }

    pub fn is_free(&self) -> bool {
        self.free_corners.is_some()
    }

    pub fn upgrade_to_free(&mut self) {
        if self.free_corners.is_none() {
            self.free_corners = Some(self.display_corners());
        }
    }

    pub fn is_identity(&self) -> bool {
        match self.free_corners {
            Some(corners) => corners == self.base_corners(),
            None => self.transform == Affine::IDENTITY,
        }
    }

    /// Destination corners of the underlying mask's bounding box in layer
    /// coordinates when `free_corners` is active.
    pub fn free_mask_corners(
        &self,
        moved: Option<Affine>,
    ) -> Option<(Arc<Selection>, [[f64; 2]; 4])> {
        let corners = self.free_corners?;
        let selection = self.free_source.clone()?;
        if moved.is_none() && selection.mask().bounds.map(f64::from) == self.bounds() {
            return Some((selection, corners));
        }
        let [l, t, w, h] = self.bounds();
        let hom = Homography::from_rect_to_quad([l, t, l + w, t + h], corners)?;
        let back = match moved {
            Some(m) => Some((m, m.inverse()?)),
            None => None,
        };
        let [ml, mt, mw, mh] = selection.mask().bounds.map(f64::from);
        let mask_rect = [[ml, mt], [ml + mw, mt], [ml + mw, mt + mh], [ml, mt + mh]];
        let limit = f64::from(limits::COORDINATE);
        let mut out = [[0.0; 2]; 4];
        for (slot, pt) in out.iter_mut().zip(mask_rect) {
            let screen = match back {
                Some((m, _)) => m.apply(pt),
                None => pt,
            };
            let warped = hom.apply_positive(screen)?;
            let mapped = match back {
                Some((_, b)) => b.apply(warped),
                None => warped,
            };
            if !mapped.iter().all(|v| v.is_finite() && v.abs() <= limit) {
                return None;
            }
            *slot = mapped;
        }
        selection.mask().inverse_warp(out)?;
        Some((selection, out))
    }

    /// The selection and transform in the pixels of a layer that `moved`
    /// shows elsewhere on this frame: what is selected on screen, and the
    /// move on screen undone in the layer's own pixels. `None` when the
    /// selection covers none of them.
    pub fn in_layer(&self, moved: Option<Affine>) -> Option<(Arc<Selection>, Affine)> {
        let Some(moved) = moved else {
            return Some((self.selection.clone(), self.transform));
        };
        let back = moved.inverse()?;
        let selection = if self.layer_bounds.is_some() {
            self.selection.clone()
        } else {
            self.free_source.clone()?
        };
        Some((selection, moved.then(self.transform).then(back)))
    }
}

/// The steps that put `pending` in the document, on a layer `moved` shows
/// elsewhere on this frame; the selection follows it on screen.
fn transform_into(
    group: &mut Group<'_>,
    pending: &Pending,
    sampling: Sampling,
    moved: Option<Affine>,
) -> Result<(), EditError> {
    if pending.is_free() {
        if let Some((selection, corners)) = pending.free_mask_corners(moved) {
            let mask = selecting::stored_mask(group, &selection)?;
            group.apply(|document| {
                command::free_transform_selection(
                    document,
                    pending.layer,
                    mask,
                    corners,
                    sampling,
                    pending.keep_source,
                )
            })?;
            if pending.layer_bounds.is_none() {
                let projected = selection.projected(corners);
                group.select(match moved {
                    Some(map) => projected.and_then(|area| area.transformed(map)),
                    None => projected,
                });
            }
        } else if pending.layer_bounds.is_none() {
            group.select(None);
        }
        return Ok(());
    }
    if let Some((selection, transform)) = pending.in_layer(moved) {
        let mask = selecting::stored_mask(group, &selection)?;
        group.apply(|document| {
            command::transform_selection(
                document,
                pending.layer,
                mask,
                transform,
                sampling,
                pending.keep_source,
            )
        })?;
    }
    if pending.layer_bounds.is_none() {
        group.select(pending.selection.transformed(pending.transform));
    }
    Ok(())
}
