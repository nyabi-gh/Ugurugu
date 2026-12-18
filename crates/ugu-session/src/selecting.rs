// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Selecting, as in 2.2.13: a shape dragged with the selection tool
//! replaces the selection, adds to it with Shift or takes from it with Alt;
//! select all, invert and deselect. Each change is one undo step. The
//! selection stays when the current layer or frame changes; strokes drawn
//! while it is there are cut to it.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::edit::{Change, EditError, Outcome};
use ugu_core::history::Group;
use ugu_core::ops::MaskId;
use ugu_core::selection::{Combine, Selection, Shape};

use crate::{FillError, Session, Tools};

/// A freehand point is added once the pointer is this far from the last.
const FREEHAND_STEP: f64 = 1.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShapeKind {
    #[default]
    Freehand,
    Rectangle,
    Ellipse,
    Polyline,
    Pen,
    Erase,
}

/// A shape being dragged, in document pixels on the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Lasso {
    pub kind: ShapeKind,
    pub combine: Combine,
    /// Every freehand/stroke/polyline point; for a rectangle or ellipse, where
    /// the drag started and where it is.
    pub points: Vec<[f64; 2]>,
    /// Hover preview cursor for `ShapeKind::Polyline`.
    pub preview: Option<[f64; 2]>,
}

impl Lasso {
    pub fn shape(&self) -> Shape {
        self.shape_with_radius(12.0)
    }

    pub fn shape_with_radius(&self, radius: f64) -> Shape {
        let ends = || {
            let first = self.points[0];
            (first, *self.points.last().unwrap_or(&first))
        };
        match self.kind {
            ShapeKind::Freehand => Shape::Freehand(self.points.clone()),
            ShapeKind::Polyline => Shape::Polyline(self.points.clone()),
            ShapeKind::Pen | ShapeKind::Erase => Shape::Stroke {
                points: self.points.clone(),
                radius,
            },
            ShapeKind::Rectangle => {
                let (a, b) = ends();
                Shape::Rectangle(a, b)
            }
            ShapeKind::Ellipse => {
                let (a, b) = ends();
                Shape::Ellipse(a, b)
            }
        }
    }
}

impl Session {
    pub fn selection(&self) -> Option<&Arc<Selection>> {
        self.history.selection()
    }

    pub fn lasso(&self) -> Option<&Lasso> {
        self.lasso.as_ref()
    }

    fn on_canvas(&self, position: [f64; 2]) -> [f64; 2] {
        let canvas = self.document().canvas;
        [0, 1].map(|axis| position[axis].clamp(0.0, f64::from(canvas[axis])))
    }

    pub fn begin_selection(&mut self, kind: ShapeKind, position: [f64; 2], combine: Combine) {
        self.drop_live();
        let combine = match kind {
            ShapeKind::Pen if combine == Combine::Replace => Combine::Add,
            ShapeKind::Erase if combine == Combine::Replace => Combine::Subtract,
            _ => combine,
        };
        self.lasso = Some(Lasso {
            kind,
            combine,
            points: vec![self.on_canvas(position)],
            preview: None,
        });
    }

    /// Adds a vertex to an active polyline selection (or begins one).
    pub fn add_polyline_vertex(&mut self, position: [f64; 2], combine: Combine) {
        let pos = self.on_canvas(position);
        if let Some(lasso) = self.lasso.as_mut()
            && lasso.kind == ShapeKind::Polyline
        {
            if lasso.points.last().copied() != Some(pos) {
                lasso.points.push(pos);
            }
            lasso.preview = Some(pos);
        } else {
            self.drop_live();
            self.lasso = Some(Lasso {
                kind: ShapeKind::Polyline,
                combine,
                points: vec![pos],
                preview: Some(pos),
            });
        }
    }

    /// Updates the rubber-band preview vertex of an active polyline selection.
    pub fn preview_polyline(&mut self, position: [f64; 2]) -> bool {
        let pos = self.on_canvas(position);
        if let Some(lasso) = self.lasso.as_mut()
            && lasso.kind == ShapeKind::Polyline
        {
            lasso.preview = Some(pos);
            return true;
        }
        false
    }

    /// Returns whether the shape changed.
    pub fn extend_selection(&mut self, position: [f64; 2]) -> bool {
        let position = self.on_canvas(position);
        let Some(lasso) = self.lasso.as_mut() else {
            return false;
        };
        let last = *lasso.points.last().expect("a lasso starts with a point");
        if matches!(
            lasso.kind,
            ShapeKind::Freehand | ShapeKind::Pen | ShapeKind::Erase
        ) {
            if (position[0] - last[0]).hypot(position[1] - last[1]) < FREEHAND_STEP {
                return false;
            }
        } else if lasso.kind == ShapeKind::Polyline {
            lasso.preview = Some(position);
            return true;
        } else {
            if position == last {
                return false;
            }
            lasso.points.truncate(1);
        }
        lasso.points.push(position);
        true
    }

    /// Makes the dragged shape part of the selection, or in paint mode
    /// fills it; returns whether anything changed.
    pub fn end_selection(&mut self, tools: &Tools, position: [f64; 2]) -> Result<bool, FillError> {
        self.end_selection_with_reference(tools, position, None)
    }

    /// Like [`Self::end_selection`], supplying `reference` for Enclose & Fill
    /// when `tools.lasso_paints && tools.fill.enclose_and_fill`.
    pub fn end_selection_with_reference(
        &mut self,
        tools: &Tools,
        position: [f64; 2],
        reference: Option<&[[u8; 4]]>,
    ) -> Result<bool, FillError> {
        if self
            .lasso
            .as_ref()
            .is_some_and(|l| l.kind != ShapeKind::Polyline)
        {
            self.extend_selection(position);
        }
        let Some(lasso) = self.lasso.take() else {
            return Ok(false);
        };
        let radius = f64::from(tools.selection_pen_width).max(1.0) * 0.5;
        let shape = Selection::of_shape(&lasso.shape_with_radius(radius), self.document().canvas);
        if tools.lasso_paints && !matches!(lasso.kind, ShapeKind::Pen | ShapeKind::Erase) {
            let outcome = if tools.fill.enclose_and_fill {
                self.enclose_and_fill_shape(tools, shape, reference)?
            } else {
                self.fill_shape(tools, shape)?
            };
            return Ok(matches!(outcome, Outcome::Committed(_)));
        }
        self.combine_selection(lasso.combine, shape, "Select area")
    }

    /// An empty area clears a replacement or intersection, but changes
    /// nothing when added or subtracted.
    pub(crate) fn combine_selection(
        &mut self,
        combine: Combine,
        shape: Option<Selection>,
        replace_label: &str,
    ) -> Result<bool, FillError> {
        let label = match combine {
            Combine::Replace if shape.is_none() => "Deselect",
            Combine::Replace => replace_label,
            Combine::Add | Combine::Subtract if shape.is_none() => return Ok(false),
            Combine::Add => "Add to selection",
            Combine::Subtract => "Subtract from selection",
            Combine::Intersect => "Intersect selection",
        };
        let history = self.history_mut()?;
        let next = Selection::combine(history.selection().map(Arc::as_ref), shape, combine);
        Ok(history.select(label, next))
    }

    /// Drops the shape being dragged, leaving the selection as it was.
    pub fn cancel_selection(&mut self) -> bool {
        self.lasso.take().is_some()
    }

    pub fn select_all(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        let all = Selection::all(self.document().canvas);
        Ok(self.history_mut()?.select("Select all", all))
    }

    /// Selects what is not selected; nothing without a selection.
    pub fn invert_selection(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let Some(inverted) = self.selection().map(|selection| selection.invert()) else {
            return Ok(false);
        };
        Ok(self.history_mut()?.select("Invert selection", inverted))
    }

    pub fn resize_selection(&mut self, expand: bool, width: u16) -> Result<bool, EditError> {
        use ugu_core::selection::{Border, BorderPosition};
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let Some(selection) = self.selection() else {
            return Ok(false);
        };
        let (position, combine, label) = if expand {
            (BorderPosition::Outside, Combine::Add, "Expand selection")
        } else {
            (
                BorderPosition::Inside,
                Combine::Subtract,
                "Shrink selection",
            )
        };
        let band = selection.border(Border {
            position,
            width,
            round: true,
        });
        let next = Selection::combine(Some(selection), band, combine);
        Ok(self.history_mut()?.select(label, next))
    }

    pub fn crop_selection(&mut self) -> Result<Outcome, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let Some(selection) = self.selection() else {
            return Ok(Outcome::NoChange);
        };
        let [x, y, w, h] = selection.mask().bounds;
        self.crop_canvas([-x, -y], [w as u32, h as u32])
    }

    pub fn can_reselect(&self) -> bool {
        self.history.previous_selection().is_some()
    }

    pub fn reselect(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let Some(previous) = self.history.previous_selection().cloned() else {
            return Ok(false);
        };
        Ok(self.history_mut()?.select("Reselect", Some(previous)))
    }

    pub fn deselect(&mut self) -> Result<bool, EditError> {
        self.drop_live();
        self.lasso = None;
        Ok(self.history_mut()?.select("Deselect", None))
    }

    /// Esc: drops a shape, live stroke or pose drag under way, else a pending
    /// transform or placed text, else the selection.
    pub fn escape(&mut self) -> bool {
        if self.live.is_some() {
            self.drop_live();
            return true;
        }
        // Nothing is pending by the time it deselects, so that cannot fail.
        self.cancel_selection()
            || self.cancel_pose()
            || self.cancel_transform()
            || self.cancel_text()
            || self.deselect() == Ok(true)
    }

    /// The selection a stroke begun now is cut to; `None` when it cuts
    /// nothing away.
    pub(crate) fn clip(&self) -> Option<Arc<Selection>> {
        self.selection()
            .filter(|selection| !selection.covers_canvas())
            .cloned()
    }
}

/// The stored mask holding `selection`'s pixels, added when none does.
pub(crate) fn stored_mask(
    group: &mut Group<'_>,
    selection: &Selection,
) -> Result<MaskId, EditError> {
    let mask = selection.mask();
    let masks = &group.document().store.masks;
    if let Some((&id, _)) = masks
        .iter()
        .find(|(_, stored)| Arc::ptr_eq(&stored.bits, &mask.bits) && stored.bounds == mask.bounds)
    {
        return Ok(id);
    }
    let id = MaskId(command::free_mask_ids(&group.document().store).take());
    group.apply(|_| vec![Change::InsertMask(id, mask.clone())])?;
    Ok(id)
}
