// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Copy and paste within the app, and placing an image from a file or
//! another app. Copying only reads the document; pasting and placing add a
//! layer above the current one in one undo step and leave what was added
//! selected in a pending transform, so it can be moved at once.

use std::sync::Arc;

use ugu_core::clip::{self, Clip};
use ugu_core::command;
use ugu_core::document::{Document, LayerId};
use ugu_core::edit::{Change, EditError, Outcome};
use ugu_core::ops::AssetId;
use ugu_core::selection::Selection;
use ugu_core::store::Asset;

use crate::{FillError, Session};

impl Session {
    /// Copies the selected part of the current layer, as shown: a pending
    /// transform is applied first.
    pub fn copy(&mut self) -> Result<Arc<Clip>, FillError> {
        if self.editing_mask() {
            return Err(FillError::MaskTarget);
        }
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        let selection = self
            .in_layer(&selection)
            .ok_or(FillError::OutsideSelection)?;
        clip::copy(self.document(), self.layer, selection)
            .map(Arc::new)
            .ok_or(FillError::NoLayer)
    }

    /// Adds `clip` as a new layer above the current one where it was copied
    /// from, selected and ready to move.
    pub fn paste(&mut self, clip: &Clip) -> Result<Outcome, EditError> {
        self.add_selected("Paste", None, |document, parent, index, name| {
            clip::paste(document, clip, parent, index, name)
        })
    }

    /// Extract to a new layer without replacing the system clipboard.
    pub fn extract_selection(&mut self, cut: bool) -> Result<Outcome, FillError> {
        let clip = self.copy()?;
        let source = if cut {
            self.can_change_alpha()?;
            let area = self.selection().ok_or(FillError::NoSelection)?;
            Some((
                self.layer,
                self.in_layer(area).ok_or(FillError::OutsideSelection)?,
            ))
        } else {
            None
        };
        Ok(self.add_selected(
            if cut {
                "Cut and paste"
            } else {
                "Copy and paste"
            },
            source,
            |doc, parent, index, name| clip::paste(doc, &clip, parent, index, name),
        )?)
    }

    pub fn add_tone(&mut self, pattern: ugu_core::pattern::Pattern) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        let above = self.outside_animation_folders();
        let (parent, index) = self.document().position(above).ok_or(FillError::NoLayer)?;
        if let Some(parent) = parent {
            self.unlocked(parent)?;
        }
        // Transform the screen-space selection into the parent group's local
        // pixels so the new tone layer aligns with the selection on screen.
        let local = match parent
            .and_then(|parent| self.document().transform(parent, self.cycle()))
            .and_then(|transform| transform.inverse())
        {
            Some(back) => selection
                .transformed(back)
                .ok_or(FillError::OutsideSelection)?,
            None => selection.as_ref().clone(),
        };
        let (id, changes) = command::add_paint_layer(
            self.document(),
            parent,
            index + 1,
            self.first_free_name(crate::Named::Screentone),
        );
        let outcome = self.history_mut()?.group("New tone", |group| {
            group.apply(|_| changes)?;
            let mask = crate::selecting::stored_mask(group, &local)?;
            group.apply(|doc| {
                command::fill(
                    doc,
                    id,
                    mask,
                    ugu_core::ops::Rgba8([0, 0, 0, 255]),
                    false,
                    None,
                    false,
                    Some(pattern),
                )
            })
        })?;
        if matches!(outcome, Outcome::Committed(_)) {
            self.set_single_layer(id);
        }
        Ok(outcome)
    }

    /// Adds `asset` as a new layer above the current one, in the middle of
    /// the canvas, selected and ready to move.
    pub fn place_image(&mut self, id: AssetId, asset: Asset) -> Result<Outcome, EditError> {
        self.add_selected("Place image", None, |document, parent, index, name| {
            clip::place_image(document, id, asset, parent, index, name)
        })
    }

    /// Adds the layer `make` builds, selecting what it covers: `make` gives
    /// that in the new layer's own pixels.
    fn add_selected(
        &mut self,
        label: &str,
        cut: Option<(LayerId, Arc<Selection>)>,
        make: impl FnOnce(
            &Document,
            Option<LayerId>,
            usize,
            String,
        ) -> (LayerId, Vec<Change>, Option<Selection>),
    ) -> Result<Outcome, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let (parent, index) = self
            .document()
            .position(self.layer)
            .map_or((None, self.document().layers.len()), |(parent, index)| {
                (parent, index + 1)
            });
        if let Some(parent) = parent {
            self.unlocked(parent)?;
        }
        let name = self.name_of(
            crate::Named::Layer,
            command::next_layer_id(self.document()).0,
        );
        let cycle = self.cycle();
        let mut added = None;
        let outcome = self.history.group(label, |group| {
            if let Some((source, selection)) = cut {
                let mask = crate::selecting::stored_mask(group, &selection)?;
                group.apply(|doc| command::clear_selection(doc, source, mask))?;
            }
            let mut covered = None;
            group.apply(|document| {
                let (id, changes, selection) = make(document, parent, index, name);
                added = Some(id);
                covered = selection;
                changes
            })?;
            // The layer's own pixels, where its keys show them on this frame.
            let moved = added.and_then(|id| group.document().transform(id, cycle));
            let shown = match moved {
                Some(moved) => covered.and_then(|covered| covered.transformed(moved)),
                None => covered,
            };
            group.select(shown);
            Ok(())
        })?;
        if let (Outcome::Committed(_), Some(id)) = (&outcome, added) {
            self.set_single_layer(id);
            // Nothing to move when it lands outside the canvas.
            let _ = self.begin_transform();
        }
        Ok(outcome)
    }
}
