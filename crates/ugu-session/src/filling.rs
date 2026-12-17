// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Selecting and filling by what is drawn, as in 2.2.13: the wand selects
//! the area around a click, the bucket fills it, and the selection or a
//! dragged shape can be filled. The area is found in a reference image of
//! the frame shown, which the caller draws as `Session::reads` says: the
//! session holds no renderer. A fill keeps the pixels it covered when it
//! was made, so it does not move with the strokes around it.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::document::LayerId;
use ugu_core::edit::{EditError, Outcome};
use ugu_core::ops::FillMotion;
use ugu_core::selection::{Combine, Compare, Selection};

use crate::{Session, Tools, selecting};

/// Which layers the wand and the bucket read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reads {
    /// The current layer alone.
    #[default]
    Current,
    /// The layers marked as references.
    Marked,
    /// Every shown layer.
    Visible,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FillSettings {
    pub reads: Reads,
    /// Compare colours with `tolerance` instead of stopping at lines.
    pub by_colour: bool,
    pub tolerance: u8,
    /// Fills soften their edges.
    pub antialias: bool,
    /// The widest opening in the lines, in pixels, that the area does not
    /// pass through; 0 passes through every opening.
    pub gap: u8,
    /// Manual area scaling in pixels (`-16..=+16`): positive expands into
    /// lineart edges, negative shrinks inward.
    pub area_scaling: i8,
    /// In lasso fill mode, fill only lineart-enclosed pockets ("Enclose and
    /// Fill") instead of the whole lasso shape.
    pub enclose_and_fill: bool,
}

impl FillSettings {
    /// 2.2.13's: the current layer, stopping at lines, tolerance 32 kept for
    /// colour, antialiased. Closing gaps is 3.x's own.
    pub const DEFAULT: Self = Self {
        reads: Reads::Current,
        by_colour: false,
        tolerance: 32,
        antialias: true,
        gap: 2,
        area_scaling: 0,
        enclose_and_fill: false,
    };

    pub const WIDEST_GAP: u8 = 20;
    pub const AREA_SCALING_RANGE: std::ops::RangeInclusive<i8> = -16..=16;

    pub fn compare(&self) -> Compare {
        if self.by_colour {
            Compare::Color(self.tolerance)
        } else {
            Compare::AlphaBoundary
        }
    }
}

/// Why selecting or filling did nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum FillError {
    /// The current layer is not a paint layer.
    NoLayer,
    /// This tool requires the layer itself, not its mask.
    MaskTarget,
    DisabledMask,
    HiddenLayer,
    LockedLayer,
    /// Nothing to read: no layer marked as a reference is shown.
    NoReference,
    /// The click is on what stops the area, such as a line.
    NothingThere,
    /// The bucket was clicked outside the selection.
    OutsideSelection,
    NoSelection,
    /// A transform or placed text has to be applied or cancelled first.
    Pending,
    Edit(EditError),
}

impl From<EditError> for FillError {
    fn from(error: EditError) -> Self {
        match error {
            EditError::Locked(_) => Self::LockedLayer,
            error => Self::Edit(error),
        }
    }
}

/// How far a bucket fill reaches under the lines that stop it, at most:
/// to the middle of a line up to 32 pixels wide.
const UNDER_LINES: u8 = 16;

impl Session {
    /// The pixel `position` is in, if it is on the canvas.
    fn pixel(&self, position: [f64; 2]) -> Option<[u32; 2]> {
        let canvas = self.document().canvas;
        let [x, y] = position.map(f64::floor);
        (x >= 0.0 && y >= 0.0 && x < f64::from(canvas[0]) && y < f64::from(canvas[1]))
            .then_some([x as u32, y as u32])
    }

    /// The area around `seed` in `reference`, the frame shown as
    /// `fill.reads` says (premultiplied rows of the canvas); `None` when
    /// there was nothing to read.
    fn area(
        &self,
        seed: [u32; 2],
        reference: Option<&[[u8; 4]]>,
        fill: &FillSettings,
    ) -> Result<Selection, FillError> {
        let reference = reference.ok_or(FillError::NoReference)?;
        Selection::flood(reference, self.document().canvas, seed, fill.compare())
            .map(|area| area.closing_gaps(seed, fill.gap))
            .ok_or(FillError::NothingThere)
    }

    /// Selects the area clicked at `position`, combined with the selection
    /// as `combine` says; returns whether the selection changed. When the
    /// area cannot be found, replacing clears the selection as a click with
    /// the selection tool does, and the reason is returned.
    pub fn wand(
        &mut self,
        tools: &Tools,
        position: [f64; 2],
        combine: Combine,
        reference: Option<&[[u8; 4]]>,
    ) -> Result<bool, FillError> {
        self.drop_live();
        self.lasso = None;
        // The current layer alone is read in its own pixels.
        let own = tools.fill.reads == Reads::Current;
        let Some(seed) = self.pixel(if own {
            self.to_layer(position)
        } else {
            position
        }) else {
            // Off the canvas, as a click with the selection tool.
            return Ok(combine == Combine::Replace && self.history_mut()?.select("Deselect", None));
        };
        let area = self
            .area(seed, reference, &tools.fill)
            .and_then(|area| match own {
                true => self.shown_from_layer(area).ok_or(FillError::NothingThere),
                false => Ok(area),
            });
        let area = match area {
            Ok(area) => area,
            Err(error) => {
                if combine == Combine::Replace {
                    self.history_mut()?.select("Deselect", None);
                }
                return Err(error);
            }
        };
        let label = match combine {
            Combine::Replace => "Select area",
            Combine::Add => "Add to selection",
            Combine::Subtract => "Subtract from selection",
            Combine::Intersect => "Intersect selection",
        };
        self.settle()?;
        let next = Selection::combine(self.selection().map(Arc::as_ref), Some(area), combine);
        Ok(self.history_mut()?.select(label, next))
    }

    /// Selects what `layer` shows on this frame, a paint layer's pixels of
    /// alpha 128 and over, combined with the selection as `combine` says;
    /// returns whether the selection changed. `reference` is the layer
    /// alone in its own pixels. A layer with nothing drawn selects nothing,
    /// which replacing takes as clearing the selection.
    pub fn select_drawn(
        &mut self,
        layer: LayerId,
        combine: Combine,
        reference: Option<&[[u8; 4]]>,
    ) -> Result<bool, FillError> {
        self.drop_live();
        self.lasso = None;
        let reference = reference.ok_or(FillError::NoLayer)?;
        let canvas = self.document().canvas;
        let drawn = Selection::opaque(reference, canvas).and_then(|drawn| {
            match self.document().transform(layer, self.cycle()) {
                Some(transform) => drawn.transformed(transform),
                None => Some(drawn),
            }
        });
        let label = match combine {
            Combine::Replace if drawn.is_some() => "Select layer",
            Combine::Replace => "Deselect",
            Combine::Add => "Add to selection",
            Combine::Subtract => "Subtract from selection",
            Combine::Intersect => "Intersect selection",
        };
        if drawn.is_none() && combine != Combine::Replace {
            return Ok(false);
        }
        self.settle()?;
        let next = Selection::combine(self.selection().map(Arc::as_ref), drawn, combine);
        Ok(self.history_mut()?.select(label, next))
    }

    /// Fills the area clicked at `position` on the current layer with the
    /// brush colour, cut to the selection; with a selection, only a click
    /// inside it fills.
    pub fn bucket(
        &mut self,
        tools: &Tools,
        position: [f64; 2],
        reference: Option<&[[u8; 4]]>,
    ) -> Result<Outcome, FillError> {
        self.drop_live();
        let Some(clicked) = self.pixel(position) else {
            return Ok(Outcome::NoChange);
        };
        self.settle()?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            if session.selection().is_some_and(|selection| {
                !selection
                    .mask()
                    .contains(clicked[0] as i32, clicked[1] as i32)
            }) {
                return Err(FillError::OutsideSelection);
            }
            // Stopped at lines, the fill goes behind them and reaches under
            // them to their middles, so that their soft edges stay theirs
            // and a line that wobbles never shows a gap or the fill past it.
            // Matched by colour, it replaces what it covers.
            let behind = !tools.fill.by_colour;
            let found = |session: &Self, seed| {
                let area = session.area(seed, reference, &tools.fill)?;
                let area = match reference {
                    Some(pixels) if behind => area.under_lines(pixels, UNDER_LINES),
                    _ => area,
                };
                if tools.fill.area_scaling != 0 {
                    area.scale_area(tools.fill.area_scaling)
                        .ok_or(FillError::NothingThere)
                } else {
                    Ok(area)
                }
            };
            // The current layer alone is read in its own pixels, anything
            // else as shown.
            let own = tools.fill.reads == Reads::Current;
            let seed_at = |session: &Self, at: [f64; 2]| {
                session.pixel(if own { session.to_layer(at) } else { at })
            };
            let seed = seed_at(session, position).ok_or(FillError::NothingThere)?;
            let mut area = found(session, seed)?;
            // The symmetry ruler fills where it repeats the clicked pixel
            // too, in the same fill; a repeat off the canvas, outside the
            // selection or on nothing to fill is left out.
            let middle = clicked.map(|edge| f64::from(edge) + 0.5);
            for copy in session.symmetry().copies() {
                let at = copy.apply(middle);
                let Some(seed) = seed_at(session, at) else {
                    continue;
                };
                let covered = area.mask().contains(seed[0] as i32, seed[1] as i32);
                let outside = session.selection().is_some_and(|selection| {
                    !session.pixel(at).is_some_and(|pixel| {
                        selection.mask().contains(pixel[0] as i32, pixel[1] as i32)
                    })
                });
                if covered || outside {
                    continue;
                }
                if let Ok(more) = found(session, seed)
                    && let Some(both) = Selection::combine(Some(&area), Some(more), Combine::Add)
                {
                    area = both;
                }
            }
            let area = if own && session.editing_mask() {
                Arc::new(
                    session
                        .shown_from_layer(area)
                        .ok_or(FillError::NothingThere)?,
                )
            } else if own {
                Arc::new(area)
            } else {
                session
                    .in_target(&Arc::new(area))
                    .ok_or(FillError::NothingThere)?
            };
            let clip = session.layer_clip()?;
            let follow = (!session.pixel_mode()).then_some(match tools.fill.reads {
                Reads::Current => FillMotion::Current,
                Reads::Marked => FillMotion::Marked,
                Reads::Visible => FillMotion::Visible,
            });
            session.commit_fill(tools, &area, clip, behind, follow)
        })
    }

    /// The selection, if it cuts anything away, in the current layer's own
    /// pixels on this frame.
    pub(crate) fn layer_clip(&self) -> Result<Option<Arc<Selection>>, FillError> {
        match self.clip() {
            Some(selection) => self
                .in_target(&selection)
                .map(Some)
                .ok_or(FillError::OutsideSelection),
            None => Ok(None),
        }
    }

    pub fn outline_selection(
        &mut self,
        tools: &Tools,
        border: ugu_core::selection::Border,
    ) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let Some(band) = self
            .selection()
            .ok_or(FillError::NoSelection)?
            .border(border)
        else {
            return Ok(Outcome::NoChange);
        };
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            let coverage = session
                .in_target(&Arc::new(band))
                .ok_or(FillError::OutsideSelection)?;
            // `border` already computes the exact pixel band, so omitting the
            // 1 px fill fringe keeps Inside/Center/Outside widths exact.
            session.commit_fill_with(tools, &coverage, None, false, None, false)
        })
    }

    /// Fills the selection on the current layer with the brush colour.
    pub fn fill_selection(&mut self, tools: &Tools) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let selection = self.selection().cloned().ok_or(FillError::NoSelection)?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            // Cut to the selection too, so the softened edge stays inside
            // the marching ants.
            let clip = session.layer_clip()?;
            let coverage = session
                .in_target(&selection)
                .ok_or(FillError::OutsideSelection)?;
            session.commit_fill(tools, &coverage, clip, false, None)
        })
    }

    /// CSP-style "Enclose and Fill": fills only regions inside `shape` that
    /// are strictly enclosed by lineart in `reference`.
    pub fn enclose_and_fill_shape(
        &mut self,
        tools: &Tools,
        shape: Option<Selection>,
        reference: Option<&[[u8; 4]]>,
    ) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        let Some(shape) = shape else {
            self.can_fill()?;
            return Ok(Outcome::NoChange);
        };
        let reference = reference.ok_or(FillError::NoReference)?;
        let behind = !tools.fill.by_colour;
        let own = tools.fill.reads == Reads::Current;
        self.settle()?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            let shape_in_ref = if own {
                let Some(local) = session.in_layer(&Arc::new(shape)) else {
                    return Ok(Outcome::NoChange);
                };
                local
            } else {
                Arc::new(shape)
            };
            let Some(mut enclosed) = shape_in_ref.enclose_and_fill(reference, tools.fill.compare())
            else {
                return Ok(Outcome::NoChange);
            };
            if behind {
                enclosed = enclosed.under_lines(reference, UNDER_LINES);
            }
            if tools.fill.area_scaling != 0 {
                let Some(scaled) = enclosed.scale_area(tools.fill.area_scaling) else {
                    return Ok(Outcome::NoChange);
                };
                enclosed = scaled;
            }
            let coverage = if own && session.editing_mask() {
                let Some(shown) = session.shown_from_layer(enclosed) else {
                    return Ok(Outcome::NoChange);
                };
                Arc::new(shown)
            } else if own {
                Arc::new(enclosed)
            } else {
                let Some(target) = session.in_target(&Arc::new(enclosed)) else {
                    return Ok(Outcome::NoChange);
                };
                target
            };
            let clip = session.layer_clip()?;
            session.commit_fill(tools, &coverage, clip, behind, None)
        })
    }

    /// Fills `shape`'s pixels cut to the selection: the selection tool in
    /// paint mode. A shape too small to cover a pixel does nothing.
    pub(crate) fn fill_shape(
        &mut self,
        tools: &Tools,
        shape: Option<Selection>,
    ) -> Result<Outcome, FillError> {
        self.drop_live();
        self.lasso = None;
        let Some(shape) = shape else {
            self.can_fill()?;
            return Ok(Outcome::NoChange);
        };
        self.settle()?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            let Some(shape) = session.in_target(&Arc::new(shape)) else {
                return Ok(Outcome::NoChange);
            };
            let clip = session.layer_clip()?;
            session.commit_fill(tools, &shape, clip, false, None)
        })
    }

    pub(crate) fn in_target(&self, selection: &Arc<Selection>) -> Option<Arc<Selection>> {
        if self.editing_mask() {
            Some(selection.clone())
        } else {
            self.in_layer(selection)
        }
    }

    /// Clearing the mask leaves the layer's locked alpha untouched.
    pub fn can_clear(&self) -> Result<(), FillError> {
        if self.editing_mask() {
            self.can_fill()
        } else {
            self.can_change_alpha()
        }
    }

    /// Whether edits may change which pixels are opaque.
    pub fn can_change_alpha(&self) -> Result<(), FillError> {
        self.paintable()?;
        if self.document().alpha_locked(self.layer) {
            return Err(FillError::LockedLayer);
        }
        Ok(())
    }

    /// Whether the current layer's pixels can be changed.
    pub fn paintable(&self) -> Result<(), FillError> {
        if self.editing_mask() {
            return Err(FillError::MaskTarget);
        }
        self.can_fill()
    }

    pub(crate) fn can_fill(&self) -> Result<(), FillError> {
        self.can_paint().map_err(|refused| match refused {
            crate::StrokeRefused::NoLayer => FillError::NoLayer,
            crate::StrokeRefused::MaskTarget => FillError::MaskTarget,
            crate::StrokeRefused::DisabledMask => FillError::DisabledMask,
            crate::StrokeRefused::HiddenLayer => FillError::HiddenLayer,
            crate::StrokeRefused::LockedLayer => FillError::LockedLayer,
            crate::StrokeRefused::Pending => FillError::Pending,
            crate::StrokeRefused::OutsideSelection => FillError::OutsideSelection,
            crate::StrokeRefused::PixelMode | crate::StrokeRefused::OutOfReach => {
                unreachable!("can_paint looks at no tool or point")
            }
        })
    }

    fn commit_fill(
        &mut self,
        tools: &Tools,
        coverage: &Selection,
        clip: Option<Arc<Selection>>,
        behind: bool,
        follow: Option<FillMotion>,
    ) -> Result<Outcome, FillError> {
        let antialias = tools.fill.antialias && !self.pixel_mode();
        self.commit_fill_with(tools, coverage, clip, behind, follow, antialias)
    }

    fn commit_fill_with(
        &mut self,
        tools: &Tools,
        coverage: &Selection,
        clip: Option<Arc<Selection>>,
        behind: bool,
        follow: Option<FillMotion>,
        antialias: bool,
    ) -> Result<Outcome, FillError> {
        let (layer, color, pattern, frame) = (self.layer, tools.color, tools.pattern, self.cycle());
        let on_mask = self.editing_mask();
        let outcome =
            self.history_mut()?
                .group(if on_mask { "Paint mask" } else { "Fill" }, |group| {
                    let coverage = selecting::stored_mask(group, coverage)?;
                    let clip = match &clip {
                        Some(selection) => Some(selecting::stored_mask(group, selection)?),
                        None => None,
                    };
                    if on_mask {
                        return crate::append_mask_op(
                            group,
                            layer,
                            ugu_core::ops::Op::Fill {
                                coverage,
                                clip,
                                antialias,
                                color: ugu_core::ops::Rgba8([255, 255, 255, color.0[3]]),
                                behind: false,
                                pattern: None,
                                follow: None,
                            },
                        );
                    }
                    group.apply(|document| {
                        command::fill_with_motion(
                            document, layer, coverage, color, antialias, clip, behind, pattern,
                            follow, frame,
                        )
                    })
                })?;
        if !on_mask && matches!(outcome, Outcome::Committed(_)) {
            self.used.push(color);
        }
        Ok(outcome)
    }
}
