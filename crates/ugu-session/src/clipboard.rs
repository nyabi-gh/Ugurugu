// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Copy and paste within the app, and placing an image from a file or
//! another app. Copying only reads the document; pasting and placing add a
//! layer above the current one in one undo step and leave what was added
//! selected in a pending transform, so it can be moved at once.

use std::sync::Arc;

use ugu_core::clip::{self, Clip};
use ugu_core::command;
use ugu_core::document::{DocumentError, Group, Layer, LayerId, LayerKind};
use ugu_core::edit::{Change, EditError, Outcome};
use ugu_core::ops::{Affine, AssetId, Blend, MaskId, Op, PaintLayer};
use ugu_core::selection::Selection;
use ugu_core::store::{Asset, FreeIds};

use crate::{FillError, Session, selecting};

enum Addition<'a> {
    Paste { clip: &'a Clip, cut: bool },
    Image(AssetId, Asset),
}

// The compositor rounds at each group boundary. Matching opaque white
// alone is not enough: RGB and partial coverage take the same path.
fn can_flatten_opacities(paint: &PaintLayer, steps: &[f32], frames: u32) -> bool {
    let level = |opacity: f32| (opacity.clamp(0., 1.) * 255.).round() as u16;
    let mul = |x: u16, y: u16| (x * y + 255) >> 8;
    let combined = paint.opacity * steps.iter().product::<f32>();
    (0..frames).all(|frame| {
        let key = paint.keys.opacity(frame, frames) as f32;
        let cel = level(paint.opacity * key);
        let flat = level(combined * key);
        (0..=255).all(|c| {
            let want = steps.iter().fold(mul(c, cel), |v, &s| mul(v, level(s)));
            mul(c, flat) == want
        })
    })
}

// Project the selection independently of the crop used to store the ink.
fn fitted_selection(clip: &Clip, screen: Affine, canvas: [u32; 2]) -> Option<Selection> {
    let work = [0, 1].map(|i| clip.canvas[i].max(canvas[i]));
    clip.selection
        .cropped([0; 2], work)?
        .transformed(screen)?
        .cropped([0; 2], canvas)
}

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
        let doc = self.document();
        let mut clip = clip::copy(doc, self.layer, selection).ok_or(FillError::NoLayer)?;
        let cycle = self.cycle();
        let ancestors = doc.ancestors(self.layer).ok_or(FillError::NoLayer)?;
        clip.ancestor_transform = ancestors.last().and_then(|a| doc.transform(a.id, cycle));
        clip.ancestor_opacities = ancestors
            .iter()
            .map(|a| {
                (
                    self.history
                        .layer_instance(a.id)
                        .expect("ancestor in the document"),
                    f64::from(a.opacity()) * a.keys().opacity(cycle, doc.frames),
                )
            })
            .collect();
        Ok(Arc::new(clip))
    }

    /// Adds `clip` as a new layer above the current one where it was copied
    /// from, selected and ready to move.
    pub fn paste(&mut self, clip: &Clip) -> Result<Outcome, EditError> {
        self.add_selected("Paste", Addition::Paste { clip, cut: false })
    }

    /// Extract to a new layer without replacing the system clipboard.
    pub fn extract_selection(&mut self, cut: bool) -> Result<Outcome, FillError> {
        let clip = self.copy()?;
        if cut {
            self.can_change_alpha()?;
        }
        let label = if cut {
            "Cut and paste"
        } else {
            "Copy and paste"
        };
        Ok(self.add_selected(label, Addition::Paste { clip: &clip, cut })?)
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
        self.add_selected("Place image", Addition::Image(id, asset))
    }

    fn add_selected(&mut self, label: &str, addition: Addition<'_>) -> Result<Outcome, EditError> {
        let (parent, index) = self.layer_insertion()?;
        let doc = self.document();
        let name = self.name_of(crate::Named::Layer, command::next_layer_id(doc).0);
        let cycle = self.cycle();
        let pasted = matches!(addition, Addition::Paste { .. });
        let mut cut_from = None;
        let mut on_screen = false;
        let (id, changes, covered) = match addition {
            Addition::Paste { clip, cut } => {
                let (id, mut changes, mut covered) = clip::paste(doc, clip, parent, index, name);
                let Some(Change::InsertLayer { mut layer, .. }) = changes.pop() else {
                    return Err(EditError::NoSuchLayer(id));
                };
                let LayerKind::Paint(paint) = &mut layer.kind else {
                    return Err(EditError::NotPaintLayer(id));
                };
                let from = clip.ancestor_transform.unwrap_or(Affine::IDENTITY);
                let to = parent
                    .and_then(|p| doc.transform(p, cycle))
                    .unwrap_or(Affine::IDENTITY);
                let invalid = || EditError::Document(DocumentError::Transform(id));
                if clip.canvas != doc.canvas {
                    let screen = self
                        .fit_paste(clip, paint, to, &mut changes)
                        .ok_or_else(invalid)?;
                    covered = fitted_selection(clip, screen, doc.canvas);
                    on_screen = true;
                } else if from != to {
                    let relative = from.then(to.inverse().ok_or_else(invalid)?);
                    paint.keys = paint
                        .keys
                        .composed([0; 2], relative, doc.canvas)
                        .ok_or_else(invalid)?;
                }
                let steps = self.removed_opacities(clip, parent);
                if steps.contains(&0.) {
                    paint.opacity = 0.;
                } else if !steps.is_empty() {
                    if can_flatten_opacities(paint, &steps, doc.frames) {
                        paint.opacity *= steps.iter().product::<f32>();
                    } else {
                        layer = self.opacity_groups(layer, steps);
                    }
                }
                changes.push(Change::InsertLayer {
                    parent,
                    index,
                    layer,
                });
                if cut {
                    cut_from = Some(&clip.selection);
                }
                (id, changes, covered)
            }
            Addition::Image(asset_id, asset) => {
                clip::place_image(doc, asset_id, asset, parent, index, name)
            }
        };
        let previous = self.layer;
        let outcome = self.history.group(label, |group| {
            group.apply(|_| changes)?;
            let shown = if !on_screen && let Some(moved) = group.document().transform(id, cycle) {
                covered.and_then(|area| area.transformed(moved))
            } else {
                covered
            };
            if let Some(selection) = cut_from {
                let mask = selecting::stored_mask(group, selection)?;
                group.apply(|doc| command::clear_selection(doc, previous, mask))?;
            }
            group.select(shown);
            group.focus_layer(previous, id);
            Ok(())
        })?;
        if let Outcome::Committed(_) = outcome {
            self.set_single_layer(id);
            // Nothing to move when it lands outside the canvas.
            if matches!(self.begin_transform(), Ok(true))
                && pasted
                && self
                    .document()
                    .ancestors(id)
                    .into_iter()
                    .flatten()
                    .chain(self.document().layer(id))
                    .any(|layer| !layer.keys().is_empty())
                && let Some(pending) = &mut self.pending
            {
                pending.move_keys = true;
            }
        }
        Ok(outcome)
    }

    // Keep paint as the edit target. Real groups apply each fade after
    // the paint and its animated opacity, from innermost to outermost.
    fn opacity_groups(&self, mut layer: Layer, steps: Vec<f32>) -> Layer {
        let mut ids = command::free_layer_ids(self.document());
        let paint = layer.id;
        for opacity in steps {
            let mut id = LayerId(ids.take());
            if id == paint {
                id = LayerId(ids.take());
            }
            layer = Layer {
                id,
                name: self.name_of(crate::Named::Group, id.0),
                visible: true,
                reference: false,
                locked: false,
                mask: None,
                kind: LayerKind::Group(Group {
                    children: vec![layer],
                    opacity,
                    blend: Blend::Normal,
                    clip_to_below: false,
                    keys: Default::default(),
                    cels: None,
                }),
            };
        }
        layer
    }

    fn removed_opacities(&self, clip: &Clip, parent: Option<LayerId>) -> Vec<f32> {
        let ancestors = parent
            .and_then(|id| self.document().ancestors(id))
            .unwrap_or_default();
        let shared = parent
            .into_iter()
            .chain(ancestors.iter().map(|a| a.id))
            .filter_map(|id| self.history.layer_instance(id))
            .collect::<Vec<_>>();
        clip.ancestor_opacities
            .iter()
            // Apply the innermost group first, just as the renderer ends it.
            .rev()
            .filter(|(token, _)| !shared.contains(token))
            .map(|(_, opacity)| opacity.clamp(0., 1.) as f32)
            .filter(|&opacity| opacity < 1.)
            .collect()
    }

    /// Slide the crop to retain visible ink without changing its sampler.
    /// Return the resulting screen mapping for the selection.
    fn fit_paste(
        &self,
        clip: &Clip,
        paint: &mut PaintLayer,
        to: Affine,
        changes: &mut Vec<Change>,
    ) -> Option<Affine> {
        let doc = self.document();
        let canvas = doc.canvas;
        let cycle = self.cycle();
        let from = clip.ancestor_transform.unwrap_or(Affine::IDENTITY);
        let constant = paint.keys.constant_geometry();
        let screen = |f| {
            paint
                .keys
                .at(f, doc.frames)
                .unwrap_or(Affine::IDENTITY)
                .then(from)
        };
        // The bounding box of the union suffices to choose one crop for the
        // entire loop. Keep the actual visible mask for a single-pose bake.
        let mut visible = clip.selection.visible_on(canvas, screen(cycle));
        let mut bounds = visible.as_ref().map(|s| s.mask().bounds);
        if !constant {
            for frame in (0..doc.frames).filter(|&f| f != cycle) {
                let Some(area) = clip.selection.visible_on(canvas, screen(frame)) else {
                    continue;
                };
                let [x, y, w, h] = area.mask().bounds;
                bounds = Some(match bounds {
                    Some([a, b, u, v]) => {
                        let (l, t) = (x.min(a), y.min(b));
                        [l, t, (x + w).max(a + u) - l, (y + h).max(b + v) - t]
                    }
                    None => [x, y, w, h],
                });
            }
        }
        let mut placement = screen(cycle);
        let mut from = from;
        // Only relocate a fixed selection that fits in full. Never move
        // a partially visible selection or change an animation's path.
        if bounds.is_none() && constant {
            let [l, t, r, b] = clip.selection.transformed_bounds(placement);
            let [cw, ch] = canvas.map(f64::from);
            if r - l > cw || b - t > ch {
                return None;
            }
            let dx = ((cw - (r - l)) / 2.).floor() - l;
            let dy = ((ch - (b - t)) / 2.).floor() - t;
            let shift = Affine::translation(dx, dy);
            placement = placement.then(shift);
            if paint.keys.is_empty() && from == Affine::IDENTITY && to == from {
                let Op::Crop { offset, .. } = paint.ops.last_mut()? else {
                    return None;
                };
                *offset = [dx as i32, dy as i32];
                return Some(placement);
            }
            from = from.then(shift);
            visible = clip.selection.visible_on(canvas, placement);
            bounds = visible.as_ref().map(|s| s.mask().bounds);
        }
        let [x, y, w, h] = bounds?;
        let [l, t, r, b] = clip
            .layer
            .content_bounds(&clip.store, doc.wobble)
            .map(|[l, t, r, b]| [l.max(x), t.max(y), r.min(x + w), b.min(y + h)])
            .filter(|[l, t, r, b]| l < r && t < b)
            .unwrap_or([0; 4]);
        let back = to.inverse()?;
        let [cw, ch] = canvas.map(|v| v as i32);
        let Op::Crop { offset, .. } = paint.ops.last_mut()? else {
            return None;
        };
        if r - l <= cw && b - t <= ch {
            let origin = [(r - cw).clamp(0, l), (b - ch).clamp(0, t)];
            *offset = origin.map(|v| -v);
            if origin != [0; 2] || from != to {
                let relative = if from == to {
                    Affine::IDENTITY
                } else {
                    from.then(back)
                };
                paint.keys = paint.keys.composed(origin, relative, canvas)?;
            }
            return Some(placement);
        }

        // A pre-crop raster operation is only interchangeable with key
        // sampling for a fixed, pixel-aligned isometry.
        let bake = placement;
        let [a, b, _, d, e, _] = bake.0;
        if !constant
            || bake.0.iter().any(|v| (v - v.round()).abs() > 1e-9)
            || (a.hypot(d) - 1.).abs() > 1e-9
            || (b.hypot(e) - 1.).abs() > 1e-9
        {
            return None;
        }
        let visible = visible?;
        let [l, t, r, b] = visible.transformed_bounds(bake);
        let [width, height] = canvas.map(f64::from);
        if r - l > width || b - t > height {
            return None;
        }
        let dx = 0_f64.clamp(r - width, l);
        let dy = 0_f64.clamp(b - height, t);
        let transform = bake.then(Affine::translation(-dx, -dy));
        let work = [0, 1].map(|axis| clip.canvas[axis].max(canvas[axis]));
        let source = clip.selection.cropped([0, 0], work)?;
        // clip::paste may already have reserved ids for the copied masks.
        let reserved = changes.iter().filter_map(|change| match change {
            Change::InsertMask(id, _) => Some(id.0),
            _ => None,
        });
        let mask =
            MaskId(FreeIds::new(doc.store.masks.keys().map(|id| id.0).chain(reserved)).take());
        changes.push(Change::InsertMask(mask, source.mask().clone()));
        paint.ops.pop();
        if work != clip.canvas {
            paint.ops.push(Op::Crop {
                offset: [0; 2],
                size: work,
            });
        }
        paint.ops.push(Op::TransformSelection {
            mask,
            transform,
            sampling: self.transform_sampling(),
            keep_source: false,
        });
        if work != canvas {
            paint.ops.push(Op::Crop {
                offset: [0; 2],
                size: canvas,
            });
        }
        paint.keys.strip_geometry();
        let remaining = Affine::translation(dx, dy).then(back);
        paint.keys = paint.keys.composed([0; 2], remaining, canvas)?;
        Some(placement)
    }
}
