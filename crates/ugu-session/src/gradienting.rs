// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The gradient tool: dragged from one end to the other, it lays a
//! gradient over the current layer within the selection.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::edit::Outcome;
use ugu_core::filter::{Dither, Effect, Gradient, Quantize};
use ugu_core::gradient::{GradientFill, SUBPIXEL, Shape, Spread};
use ugu_core::selection::Selection;

use crate::{FillError, Session, Tools, selecting};

/// What the gradient tool lays.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientSettings {
    pub gradient: Gradient,
    pub shape: Shape,
    pub quantize: Quantize,
    pub spread: Spread,
}

impl Default for GradientSettings {
    /// Black to white along a line, smooth.
    fn default() -> Self {
        let Effect::GradientMap { gradient, .. } = Effect::new_gradient_map() else {
            unreachable!("a new gradient map is one");
        };
        Self {
            gradient,
            shape: Shape::Linear,
            quantize: Quantize::Smooth,
            spread: Spread::Ordered(Dither::None),
        }
    }
}

/// `position`, in pixels, in `SUBPIXEL`ths.
fn subpixels(position: [f64; 2]) -> [i32; 2] {
    position.map(|value| (value * f64::from(SUBPIXEL)).round() as i32)
}

impl Session {
    /// The gradient dragged from `from` to `to` (document pixels) as the
    /// current layer would take it, in its own pixels; `None` when the ends
    /// are at one place there.
    pub fn gradient_between(
        &self,
        tools: &Tools,
        from: [f64; 2],
        to: [f64; 2],
    ) -> Option<GradientFill> {
        let settings = &tools.gradient;
        let [from, to] = [from, to].map(|end| subpixels(self.to_layer(end)));
        (from != to).then(|| GradientFill {
            gradient: settings.gradient.clone(),
            shape: settings.shape,
            from,
            to,
            quantize: settings.quantize,
            spread: settings.spread,
        })
    }

    /// The selection a gradient is cut to, in the current layer's own
    /// pixels, if there is one.
    pub fn gradient_clip(&self) -> Result<Option<Arc<Selection>>, FillError> {
        self.layer_clip()
    }

    /// Lays the gradient dragged from `from` to `to` (document pixels) over
    /// the current layer, cut to the selection.
    pub fn lay_gradient(
        &mut self,
        tools: &Tools,
        from: [f64; 2],
        to: [f64; 2],
    ) -> Result<Outcome, FillError> {
        self.drop_live();
        self.settle()?;
        self.paintable()?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.paintable()?;
            let Some(fill) = session.gradient_between(tools, from, to) else {
                return Ok(Outcome::NoChange);
            };
            let clip = session.layer_clip()?;
            let layer = session.layer;
            Ok(session.history_mut()?.group("Gradient", |group| {
                let clip = match &clip {
                    Some(selection) => Some(selecting::stored_mask(group, selection)?),
                    None => None,
                };
                group.apply(|document| command::gradient(document, layer, fill, clip))
            })?)
        })
    }
}
