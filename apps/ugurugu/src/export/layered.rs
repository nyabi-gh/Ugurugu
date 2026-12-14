// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! PSD snapshots. Raster and mask channels remain separate, with the
//! current frame's pose and visibility applied to the layer records.

use super::{
    Arc, AtomicBool, BufWriter, Document, Ordering, Outcome, Path, Purpose, RenderPlan, Renders,
    replace_unless, straight,
};
use crate::i18n::tr;
use ugu_core::document::{Layer, LayerKind};
use ugu_core::ops::Blend;
use ugu_io::psd::{PsdLayer, PsdLayerKind, PsdLayers, PsdMask};
use ugu_render::{document::DocumentRenderer, plan::Step};

#[derive(Default)]
pub struct PsdSummary {
    pub references: bool,
    pub animation: bool,
    pub masks: bool,
    pub filters: bool,
    pub rendered: bool,
    pub additive: bool,
}

impl PsdSummary {
    pub fn for_frame(document: &Document, frame: i64) -> Self {
        let plan = RenderPlan::new(document, Purpose::Export, frame);
        let mut summary = Self {
            animation: plan.has_motion(),
            rendered: plan
                .steps
                .iter()
                .any(|step| matches!(step, Step::Filter(..))),
            ..Self::default()
        };
        summary.inspect(&document.layers);
        summary
    }

    fn inspect(&mut self, layers: &[Layer]) {
        for layer in layers {
            if layer.reference {
                self.references = true;
                continue;
            }
            self.masks |= layer.mask.is_some() && !matches!(layer.kind, LayerKind::Filter(_));
            self.animation |= !layer.keys().is_empty();
            self.additive |= matches!(layer.blend(), Blend::Add | Blend::AddGlow);
            match &layer.kind {
                LayerKind::Group(g) => {
                    self.animation |= g.is_folder();
                    self.inspect(&g.children);
                }
                LayerKind::Filter(_) => self.filters = true,
                LayerKind::Paint(_) => {}
            }
        }
    }
}

struct Stack<'a> {
    document: &'a Document,
    cycle: u32,
    renderer: DocumentRenderer,
    cancel: &'a AtomicBool,
    layers: PsdLayers,
}

fn plain(name: &str, kind: PsdLayerKind) -> PsdLayer {
    PsdLayer {
        name: name.to_owned(),
        visible: true,
        opacity: 255,
        blend: Blend::Normal,
        clipped: false,
        kind,
        mask: None,
    }
}

impl Stack<'_> {
    fn push(&mut self, layer: PsdLayer) -> Result<(), Outcome> {
        self.layers.push(&layer).map_err(encode_error)
    }

    fn collect(
        &mut self,
        layers: &[Layer],
        folder: Option<&ugu_core::document::Group>,
        hide: bool,
    ) -> Result<(), Outcome> {
        let mut has_base = false;
        for layer in layers {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Outcome::Cancelled);
            }
            if matches!(layer.kind, LayerKind::Filter(_)) {
                continue;
            }
            let exposed = folder.is_none_or(|group| group.shows(layer.id, self.cycle));
            if !layer.clip_to_below() && exposed {
                has_base = !layer.reference;
            }
            if layer.reference {
                continue;
            }
            let kind = match &layer.kind {
                LayerKind::Group(group) => {
                    self.push(plain("</Layer group>", PsdLayerKind::GroupEnd))?;
                    self.collect(&group.children, Some(group), false)?;
                    PsdLayerKind::GroupStart
                }
                LayerKind::Paint(_) => {
                    let plan = RenderPlan::raster(self.document, layer.id, i64::from(self.cycle))
                        .without_wobble();
                    let pixmap = self
                        .renderer
                        .render_isolated(self.document, &plan)
                        .ok_or(Outcome::Cancelled)?;
                    PsdLayerKind::Raster(straight(pixmap.data_as_u8_slice(), true))
                }
                LayerKind::Filter(_) => unreachable!("filters are rendered into the snapshot"),
            };
            let mask = layer.mask.as_ref().map(|m| PsdMask {
                alpha: self.renderer.mask_alpha(self.document, m),
                enabled: m.enabled,
                inverted: m.inverted,
            });
            let opacity = layer.opacity_at(self.cycle, self.document.frames);
            let clipped = layer.clip_to_below();
            self.push(PsdLayer {
                name: layer.name.clone(),
                visible: !hide && exposed && layer.visible && !(clipped && !has_base),
                opacity: (opacity * 255.).round() as u8,
                blend: layer.blend().effective(opacity, clipped),
                clipped,
                mask,
                kind,
            })?;
        }
        Ok(())
    }
}

fn encode_error(error: std::io::Error) -> Outcome {
    Outcome::Failed(error.to_string())
}

fn encode_layers(
    document: &Document,
    cycle: u32,
    cancel: &AtomicBool,
    filtered: bool,
    composite: &[u8],
) -> Result<PsdLayers, Outcome> {
    let mut stack = Stack {
        document,
        cycle,
        renderer: DocumentRenderer::new(crate::cache::worker_threads()),
        cancel,
        layers: PsdLayers::new(document.canvas).map_err(encode_error)?,
    };
    if !filtered && document.background.0[3] != 0 {
        stack.push(plain(
            tr("background-title"),
            PsdLayerKind::Background(document.background),
        ))?;
    }
    stack.collect(&document.layers, None, filtered)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Outcome::Cancelled);
    }
    // A filter may change every layer below it. Keep the editable originals
    // hidden, with a visible render instead of silently losing the effect.
    if filtered || stack.layers.is_empty() {
        stack.push(plain(
            tr("psd-rendered"),
            PsdLayerKind::Raster(composite.to_vec()),
        ))?;
    }
    Ok(stack.layers)
}

/// Renders the current still and its editable layer stack to a PSD.
pub fn psd(
    document: Arc<Document>,
    frame: i64,
    path: &Path,
    renders: &Renders,
    cancel: &AtomicBool,
) -> Outcome {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Outcome::Cancelled;
    }
    let plan = RenderPlan::new(&document, Purpose::Export, frame).without_wobble();
    let cycle = plan.frame;
    let filtered = plan
        .steps
        .iter()
        .any(|step| matches!(step, Step::Filter(..)));
    let Some(composite) = renders.render(document.clone(), plan, frame) else {
        return Outcome::Failed("the render worker has stopped".to_owned());
    };
    if cancelled() {
        return Outcome::Cancelled;
    }
    let composite_straight = straight(composite.data_as_u8_slice(), true);
    drop(composite);
    let layers = match encode_layers(&document, cycle, cancel, filtered, &composite_straight) {
        Ok(layers) => layers,
        Err(outcome) => return outcome,
    };
    let write = ugu_io::save::replace_with(path, &replace_unless(cancel), |file, _| {
        let mut writer = BufWriter::new(file);
        layers.write(&composite_straight, &mut writer)?;
        Ok(())
    });
    match write {
        Ok(()) => Outcome::Done,
        Err(_) if cancelled() => Outcome::Cancelled,
        Err(error) => Outcome::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::document::LayerKind;

    #[test]
    fn bottom_clipped_layer_exports_hidden_above_synthetic_background() {
        let mut doc = Document::new([8, 8]);
        if let LayerKind::Paint(paint) = &mut doc.layers[0].kind {
            paint.clip_to_below = true;
        }
        let composite = vec![255u8; 8 * 8 * 4];
        let cancel = AtomicBool::new(false);
        let layers = encode_layers(&doc, 0, &cancel, false, &composite).unwrap();
        let mut out = Vec::new();
        layers.write(&composite, &mut out).unwrap();
        let imported = ugu_io::psd::import_psd(&out).unwrap();
        assert_eq!(imported.layers.len(), 1);
        assert!(imported.layers[0].clip_to_below());
        assert!(
            !imported.layers[0].visible,
            "a bottom-most clipped layer must not become visible by clipping to Background"
        );
    }
}
