// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The gradient tool on the canvas: a drag from one end to the other shows
//! the gradient on the current layer as it will be laid, and letting go
//! lays it.

use ugu_core::edit::Outcome;
use ugu_render::compose::GradientPreview;

use super::{Canvas, Interaction};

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
    pub(super) fn begin_gradient(&mut self, position: [f64; 2]) {
        self.notice = None;
        self.pause_playback();
        if let Err(error) = self.tab.session.begin_gradient() {
            return self.fill_notice(&error);
        }
        let at = self.to_document(position);
        self.interaction = Interaction::Gradient {
            from: at,
            to: at,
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
    fn gradient_preview(&self, from: [f64; 2], to: [f64; 2]) -> Option<GradientPreview> {
        let session = &self.tab.session;
        let fill = session.gradient_between(&self.tools, from, to)?;
        let clip = session.gradient_clip().ok()?;
        let (key, split) = self.tab.split.as_ref()?;
        if key.on_mask != session.editing_mask() {
            return None;
        }
        let size = split.edited_size()?;
        let threads = usize::from(crate::cache::worker_threads().min(8));
        Some(
            GradientPreview::new(
                &fill,
                clip.as_deref().map(|selection| selection.mask()),
                size,
                threads,
            )
            .replacing(session.editing_mask()),
        )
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
            moved: true,
            ..
        } = self.interaction
        else {
            return;
        };
        let made = self.gradient_preview(from, to).map(Box::new);
        if let Interaction::Gradient { moved, preview, .. } = &mut self.interaction {
            *moved = false;
            *preview = made;
        }
        let rect = self.edited_rect();
        self.recomposite(rect);
    }

    /// Lays the gradient dragged from `from` to `to`, stamped on the split
    /// when it was of the state before.
    pub(super) fn end_gradient(&mut self, from: [f64; 2], to: [f64; 2]) {
        let before = self.key();
        let preview = self.gradient_preview(from, to);
        let result = self.tab.session.lay_gradient(&self.tools, from, to);
        let rect = self.edited_rect();
        match result {
            Ok(Outcome::Committed(_)) => {}
            Ok(Outcome::NoChange) => return self.recomposite(rect),
            Err(error) => {
                self.fill_notice(&error);
                return self.recomposite(rect);
            }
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
    pub(super) fn cancel_gradient(&mut self) {
        self.tab.session.cancel_gradient();
        let rect = self.edited_rect();
        self.recomposite(rect);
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
