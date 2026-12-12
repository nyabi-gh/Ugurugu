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
use ugu_core::ops::{Affine, Sampling};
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
    /// Duplicates: the selected part stays where it was too.
    pub keep_source: bool,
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

    /// Starts transforming the selected part of the current layer; `false`
    /// when a transform is already pending.
    pub fn begin_transform(&mut self) -> Result<bool, FillError> {
        if self.pending.is_some() {
            return Ok(false);
        }
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        self.can_change_alpha()?;
        self.settle()?;
        self.drop_live();
        self.lasso = None;
        self.pending = Some(Pending {
            layer: self.layer,
            selection,
            transform: Affine::IDENTITY,
            keep_source: false,
        });
        Ok(true)
    }

    /// Replaces the pending transform; `false` when there is none, or the
    /// transform flattens the selection or takes it beyond the coordinates a
    /// document holds.
    pub fn set_transform(&mut self, transform: Affine) -> bool {
        let Some(pending) = self.pending.as_mut() else {
            return false;
        };
        let [left, top, width, height] = pending.selection.mask().bounds.map(f64::from);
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
        if pending.transform == Affine::IDENTITY {
            self.ended = Some(Ended::Dropped);
            return Ok(Outcome::NoChange);
        }
        let sampling = self.sampling(self.style.sampling);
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
        let [left, top, width, height] = pending.selection.mask().bounds.map(f64::from);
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
        self.settle()?;
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        self.can_change_alpha()?;
        let layer = self.layer;
        let Some(selection) = self.in_layer(&selection) else {
            return Ok(Outcome::NoChange);
        };
        Ok(self.history.group("Delete", |group| {
            let mask = selecting::stored_mask(group, &selection)?;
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
            && pending.transform != Affine::IDENTITY
        {
            let sampling = self.sampling(self.style.sampling);
            let moved = self.layer_transform();
            scratch.group("", |group| transform_into(group, pending, sampling, moved))?;
        }
        if let Some(drawing) = self.text_drawing() {
            let color = self.style.text.color;
            scratch.group("", |group| crate::placing::text_into(group, drawing, color))?;
        }
        Ok(Some(scratch.into_document()))
    }
}

impl Pending {
    /// The selection and transform in the pixels of a layer that `moved`
    /// shows elsewhere on this frame: what is selected on screen, and the
    /// move on screen undone in the layer's own pixels. `None` when the
    /// selection covers none of them.
    pub fn in_layer(&self, moved: Option<Affine>) -> Option<(Arc<Selection>, Affine)> {
        let Some(moved) = moved else {
            return Some((self.selection.clone(), self.transform));
        };
        let back = moved.inverse()?;
        let selection = Arc::new(self.selection.transformed(back)?);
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
    group.select(pending.selection.transformed(pending.transform));
    Ok(())
}
