// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The gradient tool: dragged from one end to the other, it lays a
//! gradient over the current layer within the selection.

use std::sync::Arc;

use ugu_core::command;
use ugu_core::document::{Document, LayerId, LayerKind};
use ugu_core::edit::{Change, Outcome};
use ugu_core::filter::{Dither, Effect, Gradient, Quantize, Stop, UNIT};
use ugu_core::gradient::{GradientFill, SUBPIXEL, Shape, Spread};
use ugu_core::ops::Rgba8;
use ugu_core::ops::{Affine, MaskId, Op};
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

/// A gradient the app offers by name, to the gradient tool and gradient
/// maps alike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GradientPreset {
    /// Its name in the interface catalogue is `gradient-preset-` and this.
    pub id: &'static str,
    pub stops: &'static [Stop],
}

impl GradientPreset {
    pub fn gradient(&self) -> Gradient {
        Gradient {
            stops: self.stops.to_vec(),
        }
    }
}

const fn stop(at: u32, [r, g, b, a]: [u8; 4]) -> Stop {
    Stop {
        at,
        color: Rgba8([r, g, b, a]),
    }
}

/// The places are the NewfolderGames fork's in `UNIT`ths, rounded.
pub const GRADIENT_PRESETS: [GradientPreset; 7] = [
    GradientPreset {
        id: "black-white",
        stops: &[stop(0, [0, 0, 0, 255]), stop(UNIT, [255, 255, 255, 255])],
    },
    GradientPreset {
        id: "ink-transparent",
        stops: &[stop(0, [0, 0, 0, 255]), stop(UNIT, [0, 0, 0, 0])],
    },
    GradientPreset {
        id: "green-screen",
        stops: &[
            stop(0, [15, 56, 15, 255]),
            stop(21627, [48, 98, 48, 255]),
            stop(43909, [139, 172, 15, 255]),
            stop(UNIT, [155, 188, 15, 255]),
        ],
    },
    GradientPreset {
        id: "sepia",
        stops: &[
            stop(0, [36, 20, 12, 255]),
            stop(29491, [142, 88, 52, 255]),
            stop(UNIT, [246, 228, 198, 255]),
        ],
    },
    GradientPreset {
        id: "sunset",
        stops: &[
            stop(0, [34, 24, 72, 255]),
            stop(27525, [198, 58, 92, 255]),
            stop(49807, [246, 148, 62, 255]),
            stop(UNIT, [255, 232, 146, 255]),
        ],
    },
    GradientPreset {
        id: "neon",
        stops: &[
            stop(0, [12, 8, 36, 255]),
            stop(32768, [232, 42, 148, 255]),
            stop(UNIT, [64, 242, 248, 255]),
        ],
    },
    GradientPreset {
        id: "heat",
        stops: &[
            stop(0, [10, 12, 42, 255]),
            stop(22938, [138, 28, 128, 255]),
            stop(45875, [238, 92, 32, 255]),
            stop(UNIT, [252, 244, 154, 255]),
        ],
    },
];

/// A gradient the user saved under a name of their own, kept in the
/// settings file.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedGradient {
    pub name: String,
    pub gradient: Gradient,
}

impl SavedGradient {
    /// At most as many characters as a layer's name.
    pub const NAME_CHARS: usize = ugu_core::document::limits::LAYER_NAME_CHARS;
}

/// `position`, in pixels, in `SUBPIXEL`ths.
fn subpixels(position: [f64; 2]) -> [i32; 2] {
    position.map(|value| (value * f64::from(SUBPIXEL)).round() as i32)
}

pub struct GradientBackdrop {
    pub layer: LayerId,
    inverse: Option<Affine>,
    clip: Option<Arc<Selection>>,
    dedicated: bool,
}

impl GradientBackdrop {
    pub fn clip(&self) -> Option<&ugu_core::store::Mask> {
        self.clip.as_ref().map(|area| area.mask())
    }
    pub fn fill(
        &self,
        settings: &GradientSettings,
        from: [f64; 2],
        to: [f64; 2],
    ) -> Option<GradientFill> {
        let [from, to] = [from, to].map(|p| self.inverse.map_or(p, |m| m.apply(p)));
        settings.between(from, to, false)
    }
}

impl GradientSettings {
    pub fn from_fill(fill: &GradientFill) -> Self {
        Self {
            gradient: fill.gradient.clone(),
            shape: fill.shape,
            quantize: fill.quantize,
            spread: fill.spread,
        }
    }

    fn between(&self, from: [f64; 2], to: [f64; 2], mask: bool) -> Option<GradientFill> {
        if !from.iter().chain(&to).all(|v| v.is_finite()) {
            return None;
        }
        let [from, to] = [from, to].map(subpixels);
        let mut gradient = self.gradient.clone();
        if mask {
            // Replace mask coverage with each stop's brightness times its alpha.
            for stop in &mut gradient.stops {
                let [r, g, b, a] = stop.color.0.map(u32::from);
                let alpha = ((299 * r + 587 * g + 114 * b) * a + 127_500) / 255_000;
                stop.color = Rgba8([255, 255, 255, alpha as u8]);
            }
        }
        let fill = GradientFill {
            gradient,
            shape: self.shape,
            from,
            to,
            quantize: self.quantize,
            spread: self.spread,
        };
        fill.is_valid().then_some(fill)
    }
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
        let [from, to] = if self.editing_mask() {
            [from, to]
        } else {
            [from, to].map(|end| self.to_layer(end))
        };
        tools.gradient.between(from, to, self.editing_mask())
    }

    /// A dedicated gradient is represented by a single operation. This also
    /// makes gradients saved in earlier releases editable without migration.
    pub fn editable_gradient(&self) -> Option<(&GradientFill, Option<MaskId>)> {
        self.gradient_op().map(|(_, fill, clip)| (fill, clip))
    }

    fn gradient_op(&self) -> Option<(usize, &GradientFill, Option<MaskId>)> {
        if self.editing_mask() {
            return None;
        }
        let LayerKind::Paint(paint) = &self.document().layer(self.layer)?.kind else {
            return None;
        };
        // Replacement previews cover the layer. A gradient drawn with
        // alpha locked preserves the alpha it found, even after unlocking.
        let mut alpha_locked = false;
        let mut gradient = None;
        for (index, op) in paint.ops.iter().enumerate() {
            match op {
                Op::AlphaLock(on) => alpha_locked = *on,
                Op::Gradient { fill, clip } if !alpha_locked && gradient.is_none() => {
                    gradient = Some((index, fill.as_ref(), *clip));
                }
                _ => return None,
            }
        }
        gradient
    }

    pub fn replace_gradient(&mut self, fill: GradientFill) -> Result<Outcome, FillError> {
        if self.pending().is_some() || self.placed_text().is_some() {
            return Err(FillError::Pending);
        }
        self.settle()?;
        self.can_change_alpha()?;
        let (index, old, clip) = self.gradient_op().ok_or(FillError::NoLayer)?;
        if old == &fill {
            return Ok(Outcome::NoChange);
        }
        let layer = self.layer;
        Ok(self.history_mut()?.edit("Gradient", |_| {
            vec![
                Change::RemoveOp { layer, index },
                Change::InsertOp {
                    layer,
                    index,
                    op: Op::Gradient {
                        fill: Box::new(fill),
                        clip,
                    },
                },
            ]
        })?)
    }

    fn gradient_layer(&self, dedicated: bool) -> Result<(LayerId, Vec<Change>), FillError> {
        if self.editing_mask() {
            return Err(FillError::MaskTarget);
        }
        if !self.can_paint_here() {
            self.can_fill()?;
        }
        let doc = self.document();
        let anchor = self.outside_animation_folders();
        let (parent, mut index) = doc.position(anchor).ok_or(FillError::NoLayer)?;
        let layers = command::siblings(doc, parent).ok_or(FillError::NoLayer)?;
        // Keep a clipping chain together, including filters between its members.
        if layers[index].clip_to_below() {
            index = layers[..index]
                .iter()
                .rposition(|l| !l.clip_to_below() && !matches!(l.kind, LayerKind::Filter(_)))
                .ok_or(FillError::NoLayer)?;
        }
        let kind = if dedicated {
            crate::Named::GradientLayer
        } else {
            crate::Named::Layer
        };
        let name = self.name_of(kind, command::next_layer_id(doc).0);
        Ok(command::add_paint_layer(doc, parent, index, name))
    }

    /// A blank sibling for the preview split. The live history stays untouched
    /// until release, including on cancellation and zero-length drags.
    pub fn gradient_backdrop(
        &mut self,
        dedicated: bool,
    ) -> Result<(Document, GradientBackdrop), FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        let (id, changes) = self.gradient_layer(dedicated)?;
        let mut doc = self.document().clone();
        ugu_core::edit::commit(&mut doc, changes)?;
        let inverse = doc.transform(id, self.cycle()).and_then(|m| m.inverse());
        let clip = match (self.clip(), inverse) {
            (Some(area), Some(m)) => Some(Arc::new(
                area.transformed(m).ok_or(FillError::OutsideSelection)?,
            )),
            (area, _) => area,
        };
        Ok((
            doc,
            GradientBackdrop {
                layer: id,
                inverse,
                clip,
                dedicated,
            },
        ))
    }

    pub fn lay_gradient_below(
        &mut self,
        settings: &GradientSettings,
        from: [f64; 2],
        to: [f64; 2],
        backdrop: &GradientBackdrop,
    ) -> Result<Outcome, FillError> {
        self.settle()?;
        let Some(fill) = backdrop.fill(settings, from, to) else {
            return Ok(Outcome::NoChange);
        };
        let (id, changes) = self.gradient_layer(backdrop.dedicated)?;
        let clip = &backdrop.clip;
        let previous = self.layer;
        let outcome = self.history_mut()?.group("Gradient", |group| {
            group.apply(|_| changes)?;
            group.focus_layer(previous, id);
            let clip = clip
                .as_ref()
                .map(|area| selecting::stored_mask(group, area))
                .transpose()?;
            group.apply(|doc| command::gradient(doc, id, fill, clip))
        })?;
        if matches!(outcome, Outcome::Committed(_)) {
            self.set_single_layer(id);
        }
        Ok(outcome)
    }

    /// The selection a gradient is cut to, in the current layer's own
    /// pixels, if there is one.
    pub fn gradient_clip(&self) -> Result<Option<Arc<Selection>>, FillError> {
        self.layer_clip()
    }

    /// Readies a gradient to be dragged over the current layer: refuses a
    /// layer it cannot be laid on and, with an animation folder current,
    /// goes to the cel it shows or adds one, as a stroke does, so the drag
    /// shows over that cel.
    pub fn begin_gradient(&mut self) -> Result<(), FillError> {
        self.drop_live();
        self.lasso = None;
        self.settle()?;
        self.draw_on_cel()?;
        let paintable = self.can_fill();
        if paintable.is_err() {
            self.drop_cel();
        }
        paintable
    }

    /// Ends a drag begun with `begin_gradient` without laying it, taking
    /// back the cel added for it.
    pub fn cancel_gradient(&mut self) {
        self.drop_cel();
    }

    /// Lays the gradient dragged from `from` to `to` (document pixels) over
    /// the current layer, cut to the selection, as one undo step with the
    /// cel `begin_gradient` added for it, if any.
    pub fn lay_gradient(
        &mut self,
        tools: &Tools,
        from: [f64; 2],
        to: [f64; 2],
    ) -> Result<Outcome, FillError> {
        self.settle()?;
        self.draw_on_cel()?;
        self.with_cel(|session| {
            session.can_fill()?;
            let Some(fill) = session.gradient_between(tools, from, to) else {
                return Ok(Outcome::NoChange);
            };
            let clip = session.layer_clip()?;
            let layer = session.layer;
            let on_mask = session.editing_mask();
            Ok(session.history_mut()?.group(
                if on_mask { "Mask gradient" } else { "Gradient" },
                |group| {
                    let clip = match &clip {
                        Some(selection) => Some(selecting::stored_mask(group, selection)?),
                        None => None,
                    };
                    if on_mask {
                        use ugu_core::ops::Op;
                        let mask = match clip {
                            Some(id) => id,
                            None => {
                                let all = Selection::all(group.document().canvas)
                                    .expect("a valid canvas");
                                selecting::stored_mask(group, &all)?
                            }
                        };
                        crate::append_mask_op(group, layer, Op::ClearSelection { mask })?;
                        return crate::append_mask_op(
                            group,
                            layer,
                            Op::Gradient {
                                fill: Box::new(fill),
                                clip,
                            },
                        );
                    }
                    group.apply(|document| command::gradient(document, layer, fill, clip))
                },
            )?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_gradients_with_names_of_their_own() {
        let mut ids: Vec<&str> = GRADIENT_PRESETS.iter().map(|preset| preset.id).collect();
        for preset in GRADIENT_PRESETS {
            assert!(preset.gradient().is_valid(), "{}", preset.id);
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), GRADIENT_PRESETS.len());
    }

    #[test]
    fn the_first_preset_is_what_the_tool_starts_with() {
        assert_eq!(
            GRADIENT_PRESETS[0].gradient(),
            GradientSettings::default().gradient
        );
    }
}
