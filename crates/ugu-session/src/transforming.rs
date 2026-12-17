// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The pending edit: moving, scaling, turning and flipping the selected part
//! of the current layer as one transform that is shown before it is applied,
//! so a run of changes resamples once. Applying is one undo step that moves
//! the selection along; undo, redo or Esc cancel it, and any other edit
//! applies it first, so no transform is dropped unseen.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::document::{Document, DocumentError, LayerId, LayerKind};
use ugu_core::edit::{EditError, Outcome};
use ugu_core::history::{Group, History};
use ugu_core::keys::Keys;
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
    /// The freshly pasted layer contains only the selection. Move it as a
    /// whole when possible so its local canvas cannot clip a screen drag.
    pub(crate) move_keys: bool,
    layer_bounds: Option<[f64; 4]>,
    /// Layer-local source stays fixed as the handles move. An animated layer
    /// can paint beyond the still frame's handle rectangle.
    free_source: Option<Arc<Selection>>,
}

/// A pixel operation in the coordinates where it will be stored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PixelTransform {
    Affine(Affine),
    Free([[f64; 2]; 4]),
}

/// A freshly pasted layer can shed a constant pose. With duplication,
/// first put the retained original in the same parent coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bake {
    pub outer: Option<Affine>,
    pub pin: Option<Affine>,
}

pub struct PixelMove {
    pub selection: Arc<Selection>,
    pub transform: PixelTransform,
    pub bake: Option<Bake>,
    // Preview an unrepresentable move but never commit it or save it.
    clipped: bool,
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

    /// The keys and on-screen placement a pending paste would commit.
    pub fn pending_key_move(&self) -> Option<(Keys, Option<Affine>)> {
        self.pending
            .as_ref()?
            .key_move(self.document(), self.cycle())
            .map(|(keys, screen, _)| (keys, screen))
    }

    /// Pixel operations for preview when the pending move cannot use keys.
    pub fn pending_pixel_move(&self) -> Option<PixelMove> {
        self.pending
            .as_ref()?
            .pixel_move(self.document(), self.cycle())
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
            move_keys: false,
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
        let cycle = self.cycle();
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
        if pending.free_source.is_some()
            && pending.key_move(self.history.document(), cycle).is_none()
            && pending.pixel_move(self.history.document(), cycle).is_none()
        {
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
            move_keys: false,
            layer_bounds,
            free_source: self.selection().and_then(|sel| self.in_layer(sel)),
        };
        let sampling = self.transform_sampling();
        let moved = self.layer_transform();
        let cycle = self.cycle();
        Ok(self.history.group("Move layer", |group| {
            transform_into(group, &pending, sampling, moved, cycle)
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
        let cycle = self.cycle();
        let outcome = match self.history.group("Transform selection", |group| {
            transform_into(group, &pending, sampling, moved, cycle)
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
            scratch.group("", |group| {
                transform_into(group, pending, sampling, moved, self.cycle())
            })?;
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
    // Free handles still describe an affine move until the opposite edges
    // stop matching. Recover it from the current corners, not the old drag.
    fn as_affine(&self) -> Option<Affine> {
        let Some([tl, tr, br, bl]) = self.free_corners else {
            return Some(self.transform);
        };
        let [x, y, w, h] = self.bounds();
        let mut matrix = [0.; 6];
        for i in 0..2 {
            let top = tr[i] - tl[i];
            if (top - (br[i] - bl[i])).abs() > 1e-9 {
                return None;
            }
            let a = top / w;
            let b = (bl[i] - tl[i]) / h;
            matrix[3 * i..3 * i + 3].copy_from_slice(&[a, b, tl[i] - a * x - b * y]);
        }
        Some(Affine(matrix))
    }

    fn key_move(&self, doc: &Document, cycle: u32) -> Option<(Keys, Option<Affine>, Affine)> {
        if !self.move_keys || self.keep_source {
            return None;
        }
        let affine = self.as_affine()?;
        let (parent, _) = doc.position(self.layer)?;
        let outer = parent.and_then(|id| doc.transform(id, cycle));
        let to = outer.unwrap_or(Affine::IDENTITY);
        let relative = to.then(affine).then(to.inverse()?);
        let keys = doc
            .layer(self.layer)?
            .keys()
            .composed([0; 2], relative, doc.canvas)?;
        let screen = keys.at(cycle, doc.frames).map(|own| own.then(to)).or(outer);
        Some((keys, screen, affine))
    }

    fn pixel_move(&self, doc: &Document, cycle: u32) -> Option<PixelMove> {
        let moved = doc.transform(self.layer, cycle);
        let (selection, transform) = if self.is_free() {
            let (area, corners) = self.free_mask_corners(moved)?;
            (area, PixelTransform::Free(corners))
        } else {
            let (area, transform) = self.in_layer(moved)?;
            (area, PixelTransform::Affine(transform))
        };
        let mut plain = PixelMove {
            selection,
            transform,
            bake: None,
            clipped: false,
        };
        if !self.move_keys {
            return Some(plain);
        }
        let layer = doc.layer(self.layer)?;
        let LayerKind::Paint(paint) = &layer.kind else {
            return None;
        };
        let Some([l, t, r, b]) = paint.content_bounds(&doc.store, doc.wobble) else {
            return Some(plain);
        };
        let [x, y, w, h] = plain.selection.mask().bounds;
        let ink = [l.max(x), t.max(y), r.min(x + w), b.min(y + h)];
        if ink[0] >= ink[2] || ink[1] >= ink[3] || !clips_visible(&plain, ink, doc, self.layer) {
            return Some(plain);
        }

        // A pixel operation and a key use different samplers. Only replace
        // the key when moving local pixels would lose visible ink, and no
        // parent will transform the baked result on any frame.
        plain.clipped = true;
        let Some(own) = paint.keys.at(cycle, doc.frames) else {
            return Some(plain);
        };
        let (parent, _) = doc.position(self.layer)?;
        if !paint.keys.constant_geometry()
            || parent.is_some_and(|id| {
                (0..doc.frames).any(|f| doc.transform(id, f).is_some_and(|m| m != Affine::IDENTITY))
            })
        {
            return Some(plain);
        }
        let (selection, from) = if self.keep_source {
            if !doc.pixel
                || !ink_corners(ink).into_iter().all(|p| {
                    own.apply(p)
                        .into_iter()
                        .all(|v| (v - v.round()).abs() <= 1e-9)
                })
            {
                return Some(plain);
            }
            (self.selection.clone(), Affine::IDENTITY)
        } else {
            (plain.selection, own)
        };
        let transform = if self.is_free() {
            PixelTransform::Free(self.map_corners(&selection, from, Affine::IDENTITY)?)
        } else {
            PixelTransform::Affine(from.then(self.transform))
        };
        Some(PixelMove {
            selection,
            transform,
            bake: Some(Bake {
                outer: parent.and_then(|id| doc.transform(id, cycle)),
                pin: self.keep_source.then_some(own),
            }),
            clipped: false,
        })
    }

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
        let forward = moved.unwrap_or(Affine::IDENTITY);
        let corners = self.map_corners(&selection, forward, forward.inverse()?)?;
        Some((selection, corners))
    }

    fn map_corners(
        &self,
        selection: &Selection,
        from: Affine,
        back: Affine,
    ) -> Option<[[f64; 2]; 4]> {
        let [l, t, w, h] = self.bounds();
        let hom = Homography::from_rect_to_quad([l, t, l + w, t + h], self.free_corners?)?;
        let [ml, mt, mw, mh] = selection.mask().bounds.map(f64::from);
        let mut out = [[ml, mt], [ml + mw, mt], [ml + mw, mt + mh], [ml, mt + mh]];
        let limit = f64::from(limits::COORDINATE);
        for point in &mut out {
            *point = back.apply(hom.apply_positive(from.apply(*point))?);
            if !point.iter().all(|v| v.is_finite() && v.abs() <= limit) {
                return None;
            }
        }
        selection.mask().inverse_warp(out)?;
        Some(out)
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

fn ink_corners([l, t, r, b]: [i32; 4]) -> [[f64; 2]; 4] {
    let [l, t, r, b] = [l, t, r, b].map(f64::from);
    [[l, t], [r, t], [r, b], [l, b]]
}

/// A screen pixel that would sample selected content outside the local
/// surface is lost *before* placement. Do not mistake ordinary off-screen
/// clipping for this case. Only the non-key paths on a paste need this check.
fn clips_visible(pixels: &PixelMove, ink: [i32; 4], doc: &Document, placed: LayerId) -> bool {
    let area = &pixels.selection;
    let transform = pixels.transform;
    let [w, h] = area.canvas();
    let [l, t, r, b] = ugu_core::ops::quad_bounds(match transform {
        PixelTransform::Affine(m) => ink_corners(ink).map(|p| m.apply(p)),
        PixelTransform::Free(corners) => corners,
    });
    if l >= 0. && t >= 0. && r <= f64::from(w) && b <= f64::from(h) {
        return false;
    }
    let Some(source) = (match transform {
        PixelTransform::Affine(m) => m
            .inverse()
            .map(|Affine([a, b, c, d, e, f])| Homography([a, b, c, d, e, f, 0., 0., 1.])),
        PixelTransform::Free(corners) => area.mask().inverse_warp(corners),
    }) else {
        return true;
    };
    // Clip the *local* bounds before projecting them through each pose.
    // The interior cannot lose pixels. A valid free transform has a positive
    // denominator throughout the selection, so the four ink corners bound it.
    let [l, t, r, b] = if let PixelTransform::Free(_) = transform
        && let Some(forward) = source.inverse()
        && let [Some(a), Some(b), Some(c), Some(d)] =
            ink_corners(ink).map(|p| forward.apply_positive(p))
    {
        ugu_core::ops::quad_bounds([a, b, c, d])
    } else {
        [l, t, r, b]
    };
    let (width, height) = (f64::from(w), f64::from(h));
    let strips = [
        [l, t, r.min(0.), b],
        [l.max(width), t, r, b],
        [l.max(0.), t, r.min(width), b.min(0.)],
        [l.max(0.), t.max(height), r.min(width), b],
    ];
    let mut previous = None;
    for frame in 0..doc.frames {
        let Some(placement) = doc.transform(placed, frame) else {
            continue;
        };
        if previous == Some(placement) || placement == Affine::IDENTITY {
            continue;
        }
        previous = Some(placement);
        let Some(local) = placement.inverse() else {
            return true;
        };
        for [x0, y0, x1, y1] in strips {
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let [left, top, right, bottom] = ugu_core::ops::quad_bounds(
                [[x0, y0], [x0, y1], [x1, y0], [x1, y1]].map(|p| placement.apply(p)),
            );
            // Round outward and retain the exact inverse pixel/mask test
            // for rotated placements, holes and subpixel edges.
            for y in top.floor() as u32..(bottom.ceil() as u32).min(h) {
                for x in left.floor() as u32..(right.ceil() as u32).min(w) {
                    let p = local.apply([f64::from(x) + 0.5, f64::from(y) + 0.5]);
                    if (0.0..f64::from(w)).contains(&p[0]) && (0.0..f64::from(h)).contains(&p[1]) {
                        continue;
                    }
                    if let Some([sx, sy]) = source.apply_positive(p)
                        && (ink[0]..ink[2]).contains(&(sx.floor() as i32))
                        && (ink[1]..ink[3]).contains(&(sy.floor() as i32))
                        && area.mask().contains(sx.floor() as i32, sy.floor() as i32)
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// The steps that put `pending` in the document, on a layer `moved` shows
/// elsewhere on this frame; the selection follows it on screen.
fn transform_into(
    group: &mut Group<'_>,
    pending: &Pending,
    sampling: Sampling,
    moved: Option<Affine>,
    cycle: u32,
) -> Result<(), EditError> {
    if let Some((keys, _, affine)) = pending.key_move(group.document(), cycle) {
        let changes = command::update_layer(group.document(), pending.layer, |layer| {
            *layer.keys_mut() = keys
        })?;
        group.apply(|_| changes)?;
        group.select(pending.selection.transformed(affine));
        return Ok(());
    }
    let invalid = || EditError::Document(DocumentError::Transform(pending.layer));
    let Some(pixels) = pending.pixel_move(group.document(), cycle) else {
        if pending.move_keys {
            return Err(invalid());
        }
        if pending.layer_bounds.is_none() {
            group.select(None);
        }
        return Ok(());
    };
    if pixels.clipped {
        return Err(invalid());
    }
    let placement = pixels.bake.map_or(moved, |bake| bake.outer);
    if let Some(own) = pixels.bake.and_then(|b| b.pin) {
        let all = Selection::all(group.document().canvas).ok_or_else(invalid)?;
        let mask = selecting::stored_mask(group, &all)?;
        group.apply(|doc| {
            command::transform_selection(doc, pending.layer, mask, own, sampling, false)
        })?;
    }
    let mask = selecting::stored_mask(group, &pixels.selection)?;
    group.apply(|doc| match pixels.transform {
        PixelTransform::Free(corners) => command::free_transform_selection(
            doc,
            pending.layer,
            mask,
            corners,
            sampling,
            pending.keep_source,
        ),
        PixelTransform::Affine(transform) => command::transform_selection(
            doc,
            pending.layer,
            mask,
            transform,
            sampling,
            pending.keep_source,
        ),
    })?;
    if pixels.bake.is_some() {
        let changes = command::update_layer(group.document(), pending.layer, |layer| {
            layer.keys_mut().strip_geometry();
        })?;
        group.apply(|_| changes)?;
    }
    if pending.layer_bounds.is_none() {
        let selected = match pixels.transform {
            PixelTransform::Affine(_) => pending.selection.transformed(pending.transform),
            PixelTransform::Free(corners) => {
                let projected = pixels.selection.projected(corners);
                match placement {
                    Some(map) => projected.and_then(|area| area.transformed(map)),
                    None => projected,
                }
            }
        };
        group.select(selected);
    }
    Ok(())
}
