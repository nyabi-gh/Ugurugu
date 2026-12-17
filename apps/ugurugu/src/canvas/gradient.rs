// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The gradient tool on the canvas: a drag from one end to the other shows
//! the gradient at its destination in the stack, and letting go
//! lays it.

use ugu_core::edit::Outcome;
use ugu_render::compose::GradientPreview;

use super::{Canvas, Interaction, Purpose, RenderPlan, Split};
use ugu_session::{FillError, GradientBackdrop, GradientSettings};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GradientTarget {
    Below,
    Current,
    Editable,
}

pub(super) enum Destination {
    Current,
    Replace,
    Below {
        split: Box<Split>,
        backdrop: Box<GradientBackdrop>,
    },
}

/// The angle a drag with Shift held keeps to a whole number of.
const SNAP_DEGREES: f64 = 15.0;

/// `to` turned about `from` to the nearest `SNAP_DEGREES`, as far away.
pub fn snapped(from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    let step = SNAP_DEGREES.to_radians();
    let angle = (dy.atan2(dx) / step).round() * step;
    let length = dx.hypot(dy);
    [
        from[0] + length * angle.cos(),
        from[1] + length * angle.sin(),
    ]
}

impl Canvas {
    pub fn load_gradient_layer(&mut self) -> bool {
        if self.gradient_target == GradientTarget::Editable
            && let Some((fill, _)) = self.session().editable_gradient()
        {
            let document = self.tab.generation;
            let layer = self.session().current_layer();
            if !self
                .gradient_loaded
                .as_ref()
                .is_some_and(|(doc, id, old)| *doc == document && *id == layer && old == fill)
            {
                let settings = GradientSettings::from_fill(fill);
                self.gradient_loaded = Some((document, layer, fill.clone()));
                self.tools.gradient = settings;
            }
            return true;
        }
        self.gradient_loaded = None;
        false
    }

    pub fn apply_gradient_settings(&mut self) {
        if !self.load_gradient_layer() {
            return;
        }
        let (old, _) = self.session().editable_gradient().unwrap();
        let settings = &self.tools.gradient;
        let fill = ugu_core::gradient::GradientFill {
            from: old.from,
            to: old.to,
            gradient: settings.gradient.clone(),
            shape: settings.shape,
            quantize: settings.quantize,
            spread: settings.spread,
        };
        match self.edit(|s| s.replace_gradient(fill)) {
            Ok(_) => {
                self.load_gradient_layer();
            }
            Err(error) => self.fill_notice(&error),
        }
    }

    fn gradient_destination(&mut self) -> Result<Destination, FillError> {
        let replace = self.load_gradient_layer();
        if self.session().editing_mask()
            || self.gradient_target == GradientTarget::Current
            || replace
        {
            if replace {
                self.session().can_change_alpha()?;
            }
            self.tab.session.begin_gradient()?;
            return Ok(if replace {
                Destination::Replace
            } else {
                Destination::Current
            });
        }
        let dedicated = self.gradient_target == GradientTarget::Editable;
        let (doc, backdrop) = self.tab.session.gradient_backdrop(dedicated)?;
        let id = backdrop.layer;
        let plan = RenderPlan::new(&doc, Purpose::Display, self.session().frame()).without_wobble();
        let cached = self
            .tab
            .split
            .as_ref()
            .filter(|(key, _)| *key == self.key())
            .and_then(|(_, split)| split.with_blank_layer(&doc, &plan, id));
        let split = cached
            .or_else(|| {
                let mut renderer =
                    ugu_render::document::DocumentRenderer::new(crate::cache::worker_threads());
                renderer.set_surface_budget(crate::budget::Budget::now(0).surfaces);
                let [width, height] = doc.canvas.map(|v| v as u16);
                let mut display = vello_cpu::Pixmap::new(width, height);
                let split = renderer.split_plan(&doc, id, plan, None, &mut display)?;
                self.tab.display = display;
                Some(split)
            })
            .ok_or(FillError::NoLayer)?;
        Ok(Destination::Below {
            split: Box::new(split),
            backdrop: Box::new(backdrop),
        })
    }

    pub(super) fn begin_gradient(&mut self, position: [f64; 2]) {
        self.notice = None;
        self.pause_playback();
        let destination = match self.gradient_destination() {
            Ok(d) => d,
            Err(error) => return self.fill_notice(&error),
        };
        let at = self.to_document(position);
        self.interaction = Interaction::Gradient {
            from: at,
            to: at,
            destination,
            moved: false,
            preview: None,
        };
    }

    pub(super) fn drag_gradient(&mut self, position: [f64; 2]) {
        let at = self.to_document(position);
        let constrain = self.modifiers.0;
        if let Interaction::Gradient {
            from, to, moved, ..
        } = &mut self.interaction
        {
            *to = if constrain { snapped(*from, at) } else { at };
            *moved = true;
        }
    }

    /// The ends of the gradient being dragged, in document pixels.
    pub fn gradient_ends(&self) -> Option<[[f64; 2]; 2]> {
        match self.interaction {
            Interaction::Gradient { from, to, .. } => Some([from, to]),
            _ => None,
        }
    }

    /// The gradient between `from` and `to` on the edited layer, ready to
    /// show and lay; `None` when there is none to show.
    fn gradient_preview(
        &self,
        destination: &Destination,
        from: [f64; 2],
        to: [f64; 2],
        previous: Option<Box<GradientPreview>>,
    ) -> Option<GradientPreview> {
        let session = &self.tab.session;
        let fill = session.gradient_between(&self.tools, from, to)?;
        let selection;
        let clip = if matches!(destination, Destination::Replace) {
            session
                .editable_gradient()?
                .1
                .and_then(|id| session.document().store.masks.get(&id))
        } else {
            selection = session.gradient_clip().ok()?;
            selection.as_deref().map(|s| s.mask())
        };
        let (key, split) = self.tab.split.as_ref()?;
        if *key != self.key() {
            return None;
        }
        let replace = session.editing_mask() || matches!(destination, Destination::Replace);
        let size = split.edited_size()?;
        if let Some(previous) = previous
            && previous.matches(&fill, clip, size, replace)
        {
            return Some(*previous);
        }
        let threads = usize::from(crate::cache::worker_threads().min(8));
        Some(GradientPreview::new(&fill, clip, size, threads).replacing(replace))
    }

    /// The edited layer's pixels, which a gradient covers.
    fn edited_rect(&self) -> Option<[u32; 4]> {
        let [width, height] = self.tab.split.as_ref()?.1.edited_size()?;
        Some([0, 0, width, height])
    }

    /// Shows the dragged gradient anew, once a frame.
    pub(super) fn show_gradient(&mut self) {
        let Interaction::Gradient {
            from,
            to,
            ref destination,
            moved: true,
            ..
        } = self.interaction
        else {
            return;
        };
        if let Destination::Below { split, backdrop } = destination {
            let made = self.below_preview(backdrop, from, to, None);
            self.tab.show_backdrop(split, made.as_ref());
            self.upload_all();
            if let Interaction::Gradient { moved, preview, .. } = &mut self.interaction {
                *preview = made.map(Box::new);
                *moved = false;
            }
            return;
        }
        let made = self
            .gradient_preview(destination, from, to, None)
            .map(Box::new);
        if let Interaction::Gradient { moved, preview, .. } = &mut self.interaction {
            *moved = false;
            *preview = made;
        }
        let rect = self.edited_rect();
        self.recomposite(rect);
    }

    fn below_preview(
        &self,
        backdrop: &GradientBackdrop,
        from: [f64; 2],
        to: [f64; 2],
        previous: Option<Box<GradientPreview>>,
    ) -> Option<GradientPreview> {
        let fill = backdrop.fill(&self.tools.gradient, from, to)?;
        if let Some(previous) = previous
            && previous.matches(
                &fill,
                backdrop.clip(),
                self.session().document().canvas,
                false,
            )
        {
            return Some(*previous);
        }
        Some(GradientPreview::new(
            &fill,
            backdrop.clip(),
            self.session().document().canvas,
            usize::from(crate::cache::worker_threads().min(8)),
        ))
    }

    /// Lays the gradient dragged from `from` to `to`, stamped on the split
    /// when it was of the state before.
    pub(super) fn end_gradient(
        &mut self,
        from: [f64; 2],
        to: [f64; 2],
        destination: Destination,
        previous: Option<Box<GradientPreview>>,
    ) {
        if let Destination::Below {
            mut split,
            backdrop,
        } = destination
        {
            let preview = self.below_preview(&backdrop, from, to, previous);
            match self
                .tab
                .session
                .lay_gradient_below(&self.tools.gradient, from, to, &backdrop)
            {
                Ok(Outcome::Committed(_)) => {
                    if let Some(preview) = preview {
                        split.stamp_gradient(&preview);
                        self.tab.show_backdrop(&split, None);
                        self.tab.requested = None;
                        self.tab.split = Some((self.key(), *split));
                    }
                }
                result => {
                    self.tab.show_backdrop(&split, None);
                    if let Err(error) = result {
                        self.fill_notice(&error);
                    }
                }
            }
            self.upload_all();
            return;
        }
        let before = self.key();
        let preview = self.gradient_preview(&destination, from, to, previous);
        let result = if matches!(destination, Destination::Replace) {
            match self.session().gradient_between(&self.tools, from, to) {
                Some(fill) => self.tab.session.replace_gradient(fill),
                None => Ok(Outcome::NoChange),
            }
        } else {
            self.tab.session.lay_gradient(&self.tools, from, to)
        };
        let rect = self.edited_rect();
        match result {
            Ok(Outcome::Committed(_)) => {}
            Ok(Outcome::NoChange) => return self.recomposite(rect),
            Err(error) => {
                self.fill_notice(&error);
                return self.recomposite(rect);
            }
        }
        if matches!(destination, Destination::Replace) {
            self.load_gradient_layer();
        }
        let after = self.key();
        let stamped = match (self.tab.split.as_mut(), preview) {
            (Some((key, split)), Some(preview))
                if *key == before && after.layer == before.layer =>
            {
                let changed = split.stamp_gradient(&preview);
                *key = after;
                changed
            }
            _ => None,
        };
        self.recomposite(stamped);
    }

    /// Takes the dragged gradient off the canvas.
    pub(super) fn cancel_gradient(&mut self, destination: Destination) {
        if let Destination::Below { split, .. } = destination {
            self.tab.show_backdrop(&split, None);
            self.upload_all();
            return;
        }
        self.tab.session.cancel_gradient();
        let rect = self.edited_rect();
        self.recomposite(rect);
    }
}

impl super::Tab {
    fn show_backdrop(&mut self, split: &Split, preview: Option<&GradientPreview>) {
        self.held = None;
        let [w, h] = self.session.document().canvas;
        let rect = [0, 0, w, h];
        if let Some(preview) = preview {
            ugu_render::compose::composite_gradient(split, preview, rect, &mut self.display);
        } else {
            ugu_render::compose::composite(split, &[], rect, &mut self.display);
        }
        self.onion.cover(&mut self.display, rect);
    }
}

#[cfg(test)]
mod tests {
    use super::snapped;

    #[test]
    fn shift_keeps_a_gradient_to_steps_of_fifteen_degrees() {
        let near =
            |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        assert!(near(
            snapped([10.0, 10.0], [20.0, 11.0]),
            [10.0 + 101_f64.sqrt(), 10.0]
        ));
        let diagonal = snapped([0.0, 0.0], [10.0, 9.0]);
        assert!((diagonal[0] - diagonal[1]).abs() < 1e-9);
        assert!(near(snapped([0.0, 0.0], [0.0, -5.0]), [0.0, -5.0]));
    }
}
