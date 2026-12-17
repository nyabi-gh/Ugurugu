// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! User-level edits, built as lists of changes for `edit::commit`.
//!
//! Builders only read the document; nothing changes until the list is
//! committed, which checks it and applies all of it or none.

use std::collections::BTreeSet;

use crate::document::{Document, Group, Layer, LayerId, LayerKind};
use crate::edit::{Change, EditError, Settings};
use crate::keys::{self, Exposure, Keys};
use crate::ops::{self, AssetId, Blend, MaskId, Op, PaintLayer, Rgba8, Sampling, StrokeId};
use crate::store::{FreeIds, Store, Stroke};

/// Stroke ids not in use. Ids freed by undo may be reused, because a new
/// edit clears the redo history that held them.
pub fn free_stroke_ids(store: &Store) -> FreeIds<impl Iterator<Item = u32> + Clone + '_> {
    FreeIds::new(store.strokes.keys().map(|id| id.0))
}

pub fn free_mask_ids(store: &Store) -> FreeIds<impl Iterator<Item = u32> + Clone + '_> {
    FreeIds::new(store.masks.keys().map(|id| id.0))
}

pub fn next_stroke_id(document: &Document) -> StrokeId {
    StrokeId(free_stroke_ids(&document.store).take())
}

pub fn next_layer_id(document: &Document) -> LayerId {
    LayerId(free_layer_ids(document).take())
}

/// Fresh ids for inserting a whole subtree in one step.
pub fn free_layer_ids(document: &Document) -> FreeIds<std::vec::IntoIter<u32>> {
    fn ids(layers: &[Layer], out: &mut Vec<u32>) {
        for layer in layers {
            out.push(layer.id.0);
            if let LayerKind::Group(group) = &layer.kind {
                ids(&group.children, out);
            }
        }
    }
    // 0 stays unused, as when ids were one past the largest or 0.
    let mut used = vec![0];
    ids(&document.layers, &mut used);
    FreeIds::new(used.into_iter())
}

/// Draws (or erases with) `stroke` on top of `layer`'s operations.
pub fn draw(
    document: &Document,
    layer: LayerId,
    stroke: Stroke,
    erase: bool,
    clip: Option<MaskId>,
) -> Vec<Change> {
    let id = next_stroke_id(document);
    let index = top_of(document, layer);
    let op = if erase {
        Op::Erase { stroke: id, clip }
    } else {
        Op::Paint { stroke: id, clip }
    };
    vec![
        Change::InsertStroke(id, stroke),
        Change::InsertOp { layer, index, op },
    ]
}

/// Blends, blurs or smears `layer`'s pixels along `stroke`.
pub fn blend_stroke(
    document: &Document,
    layer: LayerId,
    stroke: Stroke,
    clip: Option<MaskId>,
    mode: ops::BlendBrushMode,
    strength: f32,
    stretch: f32,
) -> Vec<Change> {
    let id = next_stroke_id(document);
    let index = top_of(document, layer);
    let op = Op::Blend {
        stroke: id,
        clip,
        mode,
        strength,
        stretch,
    };
    vec![
        Change::InsertStroke(id, stroke),
        Change::InsertOp { layer, index, op },
    ]
}

fn collect_sources(
    doc: &Document,
    layers: &[&Layer],
    owner: LayerId,
    marked: bool,
    frame: u32,
    out: &mut Vec<ops::InkRange>,
) {
    let mut has_base = false;
    for &layer in layers {
        if let LayerKind::Filter(_) = layer.kind {
            continue;
        }
        let clipped = layer.clip_to_below();
        let own = !matches!(layer.kind, LayerKind::Group(_));
        let shown = layer.visible
            && !(marked && own && !layer.reference)
            && layer.opacity_at(frame, doc.frames) > 0.;
        if !shown {
            if !clipped {
                has_base = false;
            }
            continue;
        }
        if clipped && !has_base {
            continue;
        }
        match &layer.kind {
            LayerKind::Group(group) => {
                if !clipped {
                    has_base = !marked || has_marked_base(doc, group, frame);
                }
                let children: Vec<&Layer> = group
                    .children
                    .iter()
                    .filter(|child| group.shows(child.id, frame))
                    .collect();
                collect_sources(doc, &children, owner, marked, frame, out);
            }
            LayerKind::Paint(paint) => {
                has_base |= !clipped;
                let mut count = 0;
                let mut last = None;
                ops::visit_ink(&paint.ops, &mut |id| {
                    count += 1;
                    if let Some(line) = doc.store.strokes.get(&id)
                        && line.brush.engine == crate::store::BrushEngine::Line
                        && line.color.0[3] != 0
                    {
                        last = Some((count, line.seed));
                    }
                });
                if let Some((end, last_seed)) = last {
                    out.push(ops::InkRange {
                        layer: (layer.id != owner).then_some(layer.id),
                        start: 0,
                        end,
                        last_seed,
                    });
                }
            }
            LayerKind::Filter(_) => {}
        }
    }
}

/// Whether `group` renders any visible marked paint layer on `frame`, so it
/// can serve as a non-empty clipping base when reading marked reference layers.
fn has_marked_base(doc: &Document, group: &Group, frame: u32) -> bool {
    let mut has_base = false;
    for child in &group.children {
        if !group.shows(child.id, frame) || matches!(child.kind, LayerKind::Filter(_)) {
            continue;
        }
        let clipped = child.clip_to_below();
        let own = !matches!(child.kind, LayerKind::Group(_));
        let shown =
            child.visible && !(own && !child.reference) && child.opacity_at(frame, doc.frames) > 0.;
        if !shown {
            if !clipped {
                has_base = false;
            }
            continue;
        }
        if clipped && !has_base {
            continue;
        }
        let active = match &child.kind {
            LayerKind::Paint(_) => true,
            LayerKind::Group(inner) => has_marked_base(doc, inner, frame),
            LayerKind::Filter(_) => false,
        };
        if active {
            return true;
        }
        if !clipped {
            has_base = false;
        }
    }
    false
}

/// Fills `coverage`, a stored mask, with `color` on top of `layer`'s
/// operations, behind what is there when `behind`, only the pixels
/// `pattern` paints when there is one.
#[allow(clippy::too_many_arguments)]
pub fn fill(
    document: &Document,
    layer: LayerId,
    coverage: MaskId,
    color: Rgba8,
    antialias: bool,
    clip: Option<MaskId>,
    behind: bool,
    pattern: Option<crate::pattern::Pattern>,
) -> Vec<Change> {
    fill_with_motion(
        document, layer, coverage, color, antialias, clip, behind, pattern, None, 0,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn fill_with_motion(
    document: &Document,
    layer: LayerId,
    coverage: MaskId,
    color: Rgba8,
    antialias: bool,
    clip: Option<MaskId>,
    behind: bool,
    pattern: Option<crate::pattern::Pattern>,
    follow: Option<crate::ops::FillMotion>,
    frame: u32,
) -> Vec<Change> {
    let index = top_of(document, layer);
    use ops::FillMotion;
    let follow = match follow {
        Some(mode @ (FillMotion::Visible | FillMotion::Marked)) => {
            let marked = mode == FillMotion::Marked;
            let mut ink = Vec::new();
            let top: Vec<&Layer> = document.layers.iter().collect();
            collect_sources(document, &top, layer, marked, frame, &mut ink);
            (!ink.is_empty()).then(|| FillMotion::Ranges {
                marked,
                ink: ink.into(),
            })
        }
        other => other,
    };
    let op = Op::Fill {
        follow,
        pattern,
        coverage,
        color,
        antialias,
        clip,
        behind,
    };
    vec![Change::InsertOp { layer, index, op }]
}

/// Lays `fill` over `layer`'s operations, within `clip`, a stored mask.
pub fn gradient(
    document: &Document,
    layer: LayerId,
    fill: crate::gradient::GradientFill,
    clip: Option<MaskId>,
) -> Vec<Change> {
    let index = top_of(document, layer);
    let op = Op::Gradient {
        fill: Box::new(fill),
        clip,
    };
    vec![Change::InsertOp { layer, index, op }]
}

/// Moves `mask`'s part of `layer` by `transform`, leaving the source in
/// place when `keep_source`, on top of its operations.
pub fn transform_selection(
    document: &Document,
    layer: LayerId,
    mask: MaskId,
    transform: ops::Affine,
    sampling: Sampling,
    keep_source: bool,
) -> Vec<Change> {
    let op = Op::TransformSelection {
        mask,
        transform,
        sampling,
        keep_source,
    };
    vec![Change::InsertOp {
        layer,
        index: top_of(document, layer),
        op,
    }]
}

/// Maps `mask`'s part of `layer` by the projective transform from the mask's
/// bounding box to `corners` (`[TL, TR, BR, BL]`).
pub fn free_transform_selection(
    document: &Document,
    layer: LayerId,
    mask: MaskId,
    corners: [[f64; 2]; 4],
    sampling: Sampling,
    keep_source: bool,
) -> Vec<Change> {
    let op = Op::FreeTransform {
        mask,
        corners,
        sampling,
        keep_source,
    };
    vec![Change::InsertOp {
        layer,
        index: top_of(document, layer),
        op,
    }]
}

/// Clears `mask`'s part of `layer`, on top of its operations.
pub fn clear_selection(document: &Document, layer: LayerId, mask: MaskId) -> Vec<Change> {
    vec![Change::InsertOp {
        layer,
        index: top_of(document, layer),
        op: Op::ClearSelection { mask },
    }]
}

/// Where an operation goes on top of `layer`'s; the commit reports a missing
/// or wrong layer.
fn top_of(document: &Document, layer: LayerId) -> usize {
    match document.layer(layer).map(|layer| &layer.kind) {
        Some(LayerKind::Paint(paint)) => paint.ops.len(),
        _ => 0,
    }
}

/// An empty paint layer at `index` in `parent` (`None` for the top level).
pub fn add_paint_layer(
    document: &Document,
    parent: Option<LayerId>,
    index: usize,
    name: String,
) -> (LayerId, Vec<Change>) {
    let id = next_layer_id(document);
    let layer = Layer {
        id,
        name,
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Paint(PaintLayer {
            layer_color: None,
            outline: None,
            ops: Vec::new(),
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            wobble: None,
            initial_size: document.canvas,
            keys: Keys::default(),
        }),
    };
    (
        id,
        vec![Change::InsertLayer {
            parent,
            index,
            layer,
        }],
    )
}

/// A filter layer with `effect` at `index` in `parent` (`None` for the top
/// level).
pub fn add_filter_layer(
    document: &Document,
    parent: Option<LayerId>,
    index: usize,
    name: String,
    effect: crate::filter::Effect,
) -> (LayerId, Vec<Change>) {
    let id = next_layer_id(document);
    let layer = Layer {
        id,
        name,
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Filter(crate::document::FilterLayer {
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            keys: Keys::default(),
            effect,
        }),
    };
    (
        id,
        vec![Change::InsertLayer {
            parent,
            index,
            layer,
        }],
    )
}

/// Removes `id`, its exposures when it is a cel, and the strokes, masks
/// and images only it drew. The store's limits count what is stored, and
/// undo puts them back.
pub fn remove_layer(document: &Document, id: LayerId) -> Vec<Change> {
    let mut changes: Vec<Change> = unexpose(document, id, None).into_iter().collect();
    changes.push(Change::RemoveLayer(id));
    remove_unused(document, &[id], None, &mut changes);
    changes
}

/// Check reachability after the entire replacement. Several removed layers
/// may share data, including the exact image used by the replacement.
fn remove_unused(
    document: &Document,
    remove: &[LayerId],
    replacement: Option<&Layer>,
    changes: &mut Vec<Change>,
) {
    if remove.is_empty() {
        return;
    }
    let mut gone = Used::default();
    let except: BTreeSet<_> = remove.iter().copied().collect();
    for &id in &except {
        if let Some(layer) = document.layer(id) {
            gone.layers(
                std::slice::from_ref(layer),
                &BTreeSet::new(),
                &document.store,
            );
        }
    }
    let mut kept = Used::default();
    kept.layers(&document.layers, &except, &document.store);
    if let Some(layer) = replacement {
        kept.layers(
            std::slice::from_ref(layer),
            &BTreeSet::new(),
            &document.store,
        );
    }
    gone.release_except(&kept, changes);
}

/// The strokes, masks and images layers draw, with the images of the
/// strokes' tips.
#[derive(Default)]
struct Used {
    strokes: BTreeSet<StrokeId>,
    masks: BTreeSet<MaskId>,
    assets: BTreeSet<AssetId>,
}

impl Used {
    fn release_except(&self, kept: &Self, changes: &mut Vec<Change>) {
        changes.extend(
            self.strokes
                .difference(&kept.strokes)
                .map(|&stroke| Change::RemoveStroke(stroke)),
        );
        changes.extend(
            self.masks
                .difference(&kept.masks)
                .map(|&mask| Change::RemoveMask(mask)),
        );
        changes.extend(
            self.assets
                .difference(&kept.assets)
                .map(|&asset| Change::RemoveAsset(asset)),
        );
    }

    fn layers(&mut self, layers: &[Layer], except: &BTreeSet<LayerId>, store: &Store) {
        for layer in layers.iter().filter(|layer| !except.contains(&layer.id)) {
            if let Some(mask) = &layer.mask {
                self.ops(&mask.ops, store);
            }
            match &layer.kind {
                LayerKind::Paint(paint) => self.ops(&paint.ops, store),
                LayerKind::Group(group) => self.layers(&group.children, except, store),
                LayerKind::Filter(_) => {}
            }
        }
    }

    fn ops(&mut self, ops: &[Op], store: &Store) {
        for op in ops {
            match op {
                Op::Paint { stroke, clip }
                | Op::Erase { stroke, clip }
                | Op::Blend { stroke, clip, .. } => {
                    self.strokes.insert(*stroke);
                    self.masks.extend(clip);
                    let tip = store
                        .strokes
                        .get(stroke)
                        .and_then(|stroke| stroke.brush.tip_image());
                    self.assets.extend(tip);
                }
                Op::Fill { coverage, clip, .. } => {
                    self.masks.insert(*coverage);
                    self.masks.extend(clip);
                }
                Op::Gradient { clip, .. } => self.masks.extend(clip),
                Op::PlaceImage { asset, .. } => {
                    self.assets.insert(*asset);
                }
                Op::TransformSelection { mask, .. }
                | Op::FreeTransform { mask, .. }
                | Op::ClearSelection { mask } => {
                    self.masks.insert(*mask);
                }
                Op::AlphaLock(_) | Op::Crop { .. } | Op::Resample { .. } | Op::OrientCanvas(_) => {}
                Op::Isolated(section) => self.ops(&section.ops, store),
            }
        }
    }
}

/// When `id` is a cel, its folder with the exposures of `id` shown as
/// `instead`, or taken away with `None`.
fn unexpose(document: &Document, id: LayerId, instead: Option<LayerId>) -> Option<Change> {
    let (Some(parent), _) = document.position(id)? else {
        return None;
    };
    let mut folder = document.layer(parent)?.clone();
    let LayerKind::Group(Group {
        cels: Some(cels), ..
    }) = &mut folder.kind
    else {
        return None;
    };
    let before = cels.clone();
    match instead {
        Some(other) => {
            for exposure in cels.iter_mut().filter(|each| each.cel == Some(id)) {
                exposure.cel = Some(other);
            }
        }
        None => cels.retain(|exposure| exposure.cel != Some(id)),
    }
    (*cels != before).then_some(Change::ReplaceLayer(folder))
}

/// A copy of any layer (`id`: Paint, Filter or Group) right above it, named
/// `name`. Cloned groups get fresh ids for every descendant and keep their cel
/// exposures pointing at the cloned children.
pub fn duplicate_layer(
    document: &Document,
    id: LayerId,
    name: String,
) -> Result<(LayerId, Vec<Change>), EditError> {
    let (parent, index) = document.position(id).ok_or(EditError::NoSuchLayer(id))?;
    let source = document.layer(id).ok_or(EditError::NoSuchLayer(id))?;
    let mut ids = free_layer_ids(document);
    // Assign the entire subtree first. A fill can refer to a later sibling
    // or a layer in a different branch of the copied group.
    type LayerMap = std::collections::HashMap<LayerId, LayerId>;
    fn assign(layer: &mut Layer, ids: &mut FreeIds<std::vec::IntoIter<u32>>, map: &mut LayerMap) {
        let id = LayerId(ids.take());
        map.insert(layer.id, id);
        layer.id = id;
        if let LayerKind::Group(group) = &mut layer.kind {
            for child in &mut group.children {
                assign(child, ids, map);
            }
        }
    }
    fn remap_ops(ops: &mut [Op], map: &LayerMap) {
        for op in ops {
            match op {
                Op::Isolated(section) => remap_ops(&mut section.ops, map),
                Op::Fill {
                    follow: Some(ops::FillMotion::Ranges { ink, .. }),
                    ..
                } => {
                    for range in std::sync::Arc::make_mut(ink) {
                        if let Some(old) = range.layer
                            && let Some(&new) = map.get(&old)
                        {
                            range.layer = Some(new);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    fn remap(layer: &mut Layer, map: &LayerMap) {
        if let Some(mask) = &mut layer.mask {
            remap_ops(&mut mask.ops, map);
        }
        match &mut layer.kind {
            LayerKind::Paint(p) => remap_ops(&mut p.ops, map),
            LayerKind::Filter(_) => {}
            LayerKind::Group(group) => {
                if let Some(cels) = &mut group.cels {
                    for exposure in cels {
                        exposure.cel = exposure.cel.and_then(|old| map.get(&old).copied());
                    }
                }
                for child in &mut group.children {
                    remap(child, map);
                }
            }
        }
    }
    let mut map = LayerMap::new();
    let mut layer = source.clone();
    assign(&mut layer, &mut ids, &mut map);
    remap(&mut layer, &map);
    layer.name = name;
    let copy = layer.id;
    Ok((
        copy,
        vec![Change::InsertLayer {
            parent,
            index: index + 1,
            layer,
        }],
    ))
}

/// Sibling position immediately above the layers to flatten, before removal.
/// Never split a clipping stack or consume content omitted by an export.
pub fn raster_merge_position(
    document: &Document,
    targets: &[LayerId],
) -> Result<(Option<LayerId>, usize), EditError> {
    use ops::MergeRefusal;
    let &first = targets.first().ok_or(EditError::CannotMerge)?;
    let (parent, start) = document
        .position(first)
        .ok_or(EditError::NoSuchLayer(first))?;
    let visible = |layer: &Layer| layer.visible && layer.opacity() > 0.0;
    // A pass-through group reads the siblings below it, up to the nearest
    // isolated group. A root merge can account for the paper directly.
    let mut inherited = document.background.0[3] != 0;
    for ancestor in document
        .ancestors(first)
        .ok_or(EditError::NoSuchLayer(first))?
    {
        if ancestor.locked {
            return Err(EditError::Locked(ancestor.id));
        }
        if !visible(ancestor) || ancestor.reference {
            return Err(EditError::Merge(MergeRefusal::Protected));
        }
        if ancestor.cels().is_some() || !ancestor.keys().is_empty() {
            return Err(EditError::Merge(MergeRefusal::Animated));
        }
        if ancestor
            .blend()
            .effective(ancestor.opacity(), ancestor.clip_to_below())
            == Blend::Through
        {
            let (outer, index) = document
                .position(ancestor.id)
                .expect("ancestor in document");
            inherited |= siblings(document, outer).expect("ancestor siblings")[..index]
                .iter()
                .any(visible);
        } else {
            inherited = false;
        }
    }
    let siblings = siblings(document, parent).ok_or(EditError::CannotMerge)?;
    let mut end = start;
    let mut base = false;
    let backdrop = (parent.is_some() && inherited) || siblings[..start].iter().any(visible);
    for &target in targets {
        while let Some(skipped) = siblings.get(end).filter(|l| l.id != target) {
            if visible(skipped) {
                return Err(EditError::Merge(if skipped.reference {
                    MergeRefusal::Protected
                } else {
                    MergeRefusal::Position
                }));
            }
            if skipped.clip_to_below() && base {
                return Err(EditError::Merge(MergeRefusal::Clipping));
            }
            if !skipped.clip_to_below() && !matches!(skipped.kind, LayerKind::Filter(_)) {
                base = false;
            }
            end += 1;
        }
        let layer = siblings
            .get(end)
            .ok_or(EditError::Merge(MergeRefusal::Position))?;
        check_flattened(layer)?;
        if layer.clip_to_below() && !base {
            return Err(EditError::Merge(MergeRefusal::Clipping));
        }
        if backdrop
            && !layer.clip_to_below()
            && (layer.blend() != Blend::Normal || matches!(layer.kind, LayerKind::Filter(_)))
        {
            return Err(EditError::Merge(MergeRefusal::Backdrop));
        }
        base |= !layer.clip_to_below() && !matches!(layer.kind, LayerKind::Filter(_));
        end += 1;
    }
    if siblings[end..]
        .iter()
        .find(|l| l.clip_to_below() || !matches!(l.kind, LayerKind::Filter(_)))
        .is_some_and(Layer::clip_to_below)
    {
        return Err(EditError::Merge(MergeRefusal::Clipping));
    }
    Ok((parent, end))
}

fn check_flattened(layer: &Layer) -> Result<(), EditError> {
    if layer.locked {
        return Err(EditError::Locked(layer.id));
    }
    if !layer.visible || layer.reference || layer.opacity() == 0.0 {
        return Err(EditError::Merge(ops::MergeRefusal::Protected));
    }
    if let LayerKind::Group(group) = &layer.kind {
        for child in &group.children {
            check_flattened(child)?;
        }
    }
    Ok(())
}

/// Replaces `remove` (or keeps all layers when `remove` is empty) with a new
/// paint layer placed at `(parent, index)` holding the flattened `asset`.
#[allow(clippy::too_many_arguments)]
pub fn merge_into_image_layer(
    document: &Document,
    remove: &[LayerId],
    parent: Option<LayerId>,
    index: usize,
    name: String,
    asset_id: AssetId,
    asset: crate::store::Asset,
) -> (LayerId, Vec<Change>) {
    let id = next_layer_id(document);
    let mut changes = Vec::new();
    if !document.store.assets.contains_key(&asset_id) {
        changes.push(Change::InsertAsset(asset_id, asset));
    }
    let layer = Layer {
        id,
        name,
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Paint(PaintLayer {
            layer_color: None,
            outline: None,
            ops: vec![Op::PlaceImage {
                asset: asset_id,
                transform: ops::Affine::IDENTITY,
                sampling: Sampling::Nearest,
            }],
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below: false,
            // A flattened still must not start moving as soon as it is placed.
            wobble: document.wobble.image.map(|_| ops::Wobble::classic(0.0)),
            initial_size: document.canvas,
            keys: Keys::default(),
        }),
    };
    let insert = changes.len();
    changes.extend(remove.iter().copied().map(Change::RemoveLayer));
    remove_unused(document, remove, Some(&layer), &mut changes);
    changes.insert(
        insert,
        Change::InsertLayer {
            parent,
            index,
            layer,
        },
    );
    (id, changes)
}

/// Moves `id` to `index` in `parent`, counted after it is taken out.
pub fn move_layer(
    document: &Document,
    id: LayerId,
    parent: Option<LayerId>,
    index: usize,
) -> Result<Vec<Change>, EditError> {
    let from = document.position(id).ok_or(EditError::NoSuchLayer(id))?;
    if from == (parent, index) {
        return Ok(Vec::new());
    }
    let layer = document
        .layer(id)
        .ok_or(EditError::NoSuchLayer(id))?
        .clone();
    let leaves = from.0 != parent;
    let mut changes: Vec<Change> = unexpose(document, id, None)
        .filter(|_| leaves)
        .into_iter()
        .collect();
    changes.extend([
        Change::RemoveLayer(id),
        Change::InsertLayer {
            parent,
            index,
            layer,
        },
    ]);
    Ok(changes)
}

/// Moves `ids` (bottom first, none inside another) to `index` in `parent`,
/// counted after all of them are taken out, keeping their relative order.
pub fn move_layers(
    document: &Document,
    ids: &[LayerId],
    parent: Option<LayerId>,
    index: usize,
) -> Result<Vec<Change>, EditError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    if ids.len() == 1 {
        return move_layer(document, ids[0], parent, index);
    }
    let mut moved = Vec::with_capacity(ids.len());
    for &id in ids {
        moved.push(
            document
                .layer(id)
                .ok_or(EditError::NoSuchLayer(id))?
                .clone(),
        );
    }
    let mut folders: std::collections::BTreeMap<LayerId, Layer> = std::collections::BTreeMap::new();
    for &id in ids {
        let Some((Some(from_parent), _)) = document.position(id) else {
            continue;
        };
        if Some(from_parent) == parent {
            continue;
        }
        let folder = folders
            .entry(from_parent)
            .or_insert_with(|| document.layer(from_parent).expect("parent exists").clone());
        if let LayerKind::Group(Group {
            cels: Some(cels), ..
        }) = &mut folder.kind
        {
            cels.retain(|exposure| exposure.cel != Some(id));
        }
    }
    let mut changes = folder_replacements(document, folders);
    for &id in ids {
        changes.push(Change::RemoveLayer(id));
    }
    for (offset, layer) in moved.into_iter().enumerate() {
        changes.push(Change::InsertLayer {
            parent,
            index: index + offset,
            layer,
        });
    }
    Ok(changes)
}

/// Puts `child` in a new, empty-styled group that takes its place. A
/// clipped `child` would have no base inside it, so the group is clipped in
/// its stead.
pub fn wrap_in_group(
    document: &Document,
    child: LayerId,
    name: String,
) -> Result<(LayerId, Vec<Change>), EditError> {
    let (parent, index) = document
        .position(child)
        .ok_or(EditError::NoSuchLayer(child))?;
    let id = next_layer_id(document);
    let mut inside = document.layer(child).expect("found above").clone();
    if let LayerKind::Filter(_) = inside.kind {
        return Err(EditError::FilterAlone(child));
    }
    let clip_to_below = std::mem::take(match &mut inside.kind {
        LayerKind::Paint(paint) => &mut paint.clip_to_below,
        LayerKind::Group(group) => &mut group.clip_to_below,
        LayerKind::Filter(filter) => &mut filter.clip_to_below,
    });
    let group = Layer {
        id,
        name,
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below,
            children: vec![inside],
            keys: Keys::default(),
            cels: None,
        }),
    };
    // A cel's group takes its place on the frames it was shown.
    let repointed = unexpose(document, child, Some(id));
    let mut changes: Vec<Change> = repointed.into_iter().collect();
    changes.extend([
        Change::RemoveLayer(child),
        Change::InsertLayer {
            parent,
            index,
            layer: group,
        },
    ]);
    Ok((id, changes))
}

/// Puts `children` (bottom first, none inside another) in a new, empty-styled
/// group at the topmost one's place. If the bottommost child was clipped, the
/// group takes that clipping so it keeps a base.
pub fn wrap_layers_in_group(
    document: &Document,
    children: &[LayerId],
    name: String,
) -> Result<(LayerId, Vec<Change>), EditError> {
    let &[first, ..] = children else {
        return Err(EditError::NoSuchLayer(LayerId(0)));
    };
    if children.len() == 1 {
        return wrap_in_group(document, first, name);
    }
    let mut inside = Vec::with_capacity(children.len());
    for &id in children {
        let layer = document
            .layer(id)
            .ok_or(EditError::NoSuchLayer(id))?
            .clone();
        inside.push(layer);
    }
    if inside
        .iter()
        .all(|layer| matches!(layer.kind, LayerKind::Filter(_)))
    {
        return Err(EditError::FilterAlone(first));
    }
    let top = *children.last().expect("not empty");
    let (target_parent, target_index) =
        document.position(top).ok_or(EditError::NoSuchLayer(top))?;
    let before_count = children
        .iter()
        .filter(|&&id| {
            matches!(
                document.position(id),
                Some((parent, index)) if parent == target_parent && index < target_index
            )
        })
        .count();
    // Leading clipped layers have no base inside the new group, so transfer
    // their clipping to the group up to the first unclipped non-filter base.
    let mut clip_to_below = false;
    for layer in &mut inside {
        let is_filter = matches!(layer.kind, LayerKind::Filter(_));
        let flag = match &mut layer.kind {
            LayerKind::Paint(paint) => &mut paint.clip_to_below,
            LayerKind::Group(group) => &mut group.clip_to_below,
            LayerKind::Filter(filter) => &mut filter.clip_to_below,
        };
        if !is_filter && !*flag {
            break;
        }
        clip_to_below |= std::mem::take(flag);
    }
    let id = next_layer_id(document);
    let group = Layer {
        id,
        name,
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 1.0,
            blend: Blend::Normal,
            clip_to_below,
            children: inside,
            keys: Keys::default(),
            cels: None,
        }),
    };
    // Update every animation folder whose cels move into the new group once.
    let mut folders: std::collections::BTreeMap<LayerId, Layer> = std::collections::BTreeMap::new();
    for &child in children {
        let Some((Some(parent), _)) = document.position(child) else {
            continue;
        };
        let folder = folders
            .entry(parent)
            .or_insert_with(|| document.layer(parent).expect("parent exists").clone());
        let LayerKind::Group(Group {
            cels: Some(cels), ..
        }) = &mut folder.kind
        else {
            continue;
        };
        if child == top && Some(parent) == target_parent {
            for exposure in cels.iter_mut().filter(|each| each.cel == Some(child)) {
                exposure.cel = Some(id);
            }
        } else {
            cels.retain(|exposure| exposure.cel != Some(child));
        }
    }
    let mut changes = folder_replacements(document, folders);
    for &child in children {
        changes.push(Change::RemoveLayer(child));
    }
    changes.push(Change::InsertLayer {
        parent: target_parent,
        index: target_index - before_count,
        layer: group,
    });
    Ok((id, changes))
}

/// Emits folder `ReplaceLayer` changes outermost-first so an ancestor folder
/// never overwrites an updated nested folder.
fn folder_replacements(
    document: &Document,
    folders: std::collections::BTreeMap<LayerId, Layer>,
) -> Vec<Change> {
    let mut changed: Vec<(usize, Layer)> = folders
        .into_iter()
        .filter(|(folder_id, folder)| document.layer(*folder_id) != Some(folder))
        .map(|(folder_id, folder)| {
            let depth = document
                .ancestors(folder_id)
                .map_or(0, |ancestors| ancestors.len());
            (depth, folder)
        })
        .collect();
    changed.sort_by_key(|(depth, _)| *depth);
    changed
        .into_iter()
        .map(|(_, folder)| Change::ReplaceLayer(folder))
        .collect()
}

/// Puts `child` in a new animation folder that takes its place and shows
/// it from the first frame.
pub fn make_animation_folder(
    document: &Document,
    child: LayerId,
    name: String,
) -> Result<(LayerId, Vec<Change>), EditError> {
    let (id, mut changes) = wrap_in_group(document, child, name)?;
    let Some(Change::InsertLayer { layer, .. }) = changes.last_mut() else {
        unreachable!("the group goes in last");
    };
    if let LayerKind::Group(group) = &mut layer.kind {
        group.cels = Some(vec![Exposure {
            frame: 0,
            cel: Some(child),
        }]);
    }
    Ok((id, changes))
}

/// An empty paint cel `name` on top of `folder`, shown from `frame`.
pub fn new_cel(
    document: &Document,
    folder: LayerId,
    frame: u32,
    name: String,
) -> Result<(LayerId, Vec<Change>), EditError> {
    let mut layer = document
        .layer(folder)
        .ok_or(EditError::NoSuchLayer(folder))?
        .clone();
    let LayerKind::Group(Group {
        cels: Some(cels),
        children,
        ..
    }) = &mut layer.kind
    else {
        return Err(EditError::NotGroup(folder));
    };
    let (id, added) = add_paint_layer(document, None, 0, name);
    let Some(Change::InsertLayer { layer: cel, .. }) = added.into_iter().next() else {
        unreachable!("one layer is added");
    };
    children.push(cel);
    keys::expose(cels, frame, Some(id));
    Ok((id, vec![Change::ReplaceLayer(layer)]))
}

/// Changes the document's settings; keys and exposures past a shorter loop
/// go with it.
pub fn set_settings(document: &Document, settings: Settings) -> Vec<Change> {
    let mut changes = Vec::new();
    if settings.frames < document.frames {
        each_layer(&document.layers, &mut |layer| {
            if let Some(trimmed) = keys::trimmed(layer, settings.frames) {
                changes.push(Change::ReplaceLayer(trimmed));
                return false;
            }
            true
        });
    }
    changes.push(Change::SetSettings(settings));
    changes
}

/// Visits layers outermost first; `visit` returns whether to go into a
/// group.
fn each_layer(layers: &[Layer], visit: &mut impl FnMut(&Layer) -> bool) {
    for layer in layers {
        if visit(layer)
            && let LayerKind::Group(group) = &layer.kind
        {
            each_layer(&group.children, visit);
        }
    }
}

/// Puts `group`'s children in its place, in the same order. The group's own
/// opacity, blend mode, visibility and reference flag go with it; the
/// children of a clipped group come out clipped to its base, as
/// `wrap_in_group` puts a clipped layer back. A clipped group with a child
/// clipped to another child is refused: out of the group, that child would
/// be clipped to the group's base instead.
pub fn ungroup(document: &Document, group: LayerId) -> Result<Vec<Change>, EditError> {
    let (parent, index) = document
        .position(group)
        .ok_or(EditError::NoSuchLayer(group))?;
    let source = document.layer(group).ok_or(EditError::NoSuchLayer(group))?;
    let content = ungroup_target(source)?;
    // The layers a locked group locked stay locked without it.
    let locked = source.locked;
    let mut changes: Vec<Change> = unexpose(document, group, None).into_iter().collect();
    changes.push(Change::RemoveLayer(group));
    changes.extend(content.children.iter().enumerate().map(|(offset, child)| {
        let mut layer = child.clone();
        layer.locked |= locked;
        if content.clip_to_below {
            match &mut layer.kind {
                LayerKind::Paint(paint) => paint.clip_to_below = true,
                LayerKind::Group(group) => group.clip_to_below = true,
                LayerKind::Filter(filter) => filter.clip_to_below = true,
            }
        }
        Change::InsertLayer {
            parent,
            index: index + offset,
            layer,
        }
    }));
    Ok(changes)
}

/// Checks the same constraints for the menu and the edit without copying children.
pub fn ungroup_target(source: &Layer) -> Result<&Group, EditError> {
    let LayerKind::Group(content) = &source.kind else {
        return Err(EditError::NotGroup(source.id));
    };
    if source.mask.is_some() {
        return Err(EditError::Merge(ops::MergeRefusal::Mask));
    }
    if content.clip_to_below && content.children.iter().any(Layer::clip_to_below) {
        return Err(EditError::NestedClipping(source.id));
    }
    Ok(content)
}

/// Moves `id` to the top of `group`, or with `None` to the top level right
/// above the top-level layer that holds it.
pub fn move_to_group(
    document: &Document,
    id: LayerId,
    group: Option<LayerId>,
) -> Result<Vec<Change>, EditError> {
    let index = match group {
        Some(group) => match document.layer(group).map(|layer| &layer.kind) {
            // Taking `id` out cannot change this count unless it is a child,
            // and then it is put back on top all the same.
            Some(LayerKind::Group(content)) => content.children.len().saturating_sub(usize::from(
                content.children.iter().any(|child| child.id == id),
            )),
            Some(LayerKind::Paint(_) | LayerKind::Filter(_)) => {
                return Err(EditError::NotGroup(group));
            }
            None => return Err(EditError::NoSuchLayer(group)),
        },
        None => {
            let top = document
                .layers
                .iter()
                .position(|layer| layer.id == id || contains(layer, id))
                .ok_or(EditError::NoSuchLayer(id))?;
            if document.layers[top].id == id {
                return Ok(Vec::new());
            }
            top + 1
        }
    };
    if document.position(id) == Some((group, index)) {
        return Ok(Vec::new());
    }
    move_layer(document, id, group, index)
}

fn contains(layer: &Layer, id: LayerId) -> bool {
    match &layer.kind {
        LayerKind::Group(group) => group
            .children
            .iter()
            .any(|child| child.id == id || contains(child, id)),
        LayerKind::Paint(_) | LayerKind::Filter(_) => false,
    }
}

/// The layers `parent` holds, bottom first; `None` for the top level.
pub fn siblings(document: &Document, parent: Option<LayerId>) -> Option<&[Layer]> {
    match parent {
        None => Some(&document.layers),
        Some(id) => match &document.layer(id)?.kind {
            LayerKind::Group(group) => Some(&group.children),
            LayerKind::Paint(_) | LayerKind::Filter(_) => None,
        },
    }
}

/// Changes a layer's own properties through `update`, which gets a copy.
pub fn update_layer(
    document: &Document,
    id: LayerId,
    update: impl FnOnce(&mut Layer),
) -> Result<Vec<Change>, EditError> {
    let mut layer = document
        .layer(id)
        .ok_or(EditError::NoSuchLayer(id))?
        .clone();
    update(&mut layer);
    if document.locked(id) && document.layer(id).is_some_and(|old| old.mask != layer.mask) {
        return Err(EditError::Locked(id));
    }
    Ok(vec![Change::ReplaceLayer(layer)])
}

struct MergeInk {
    lower: LayerId,
    upper: LayerId,
    offset: u32,
}

impl MergeInk {
    fn update(&self, ops: &mut [Op], owner: LayerId) -> bool {
        let mut changed = false;
        let local = owner == self.lower || owner == self.upper;
        for op in ops {
            match op {
                Op::Isolated(section) => changed |= self.update(&mut section.ops, owner),
                Op::Fill {
                    follow: Some(ops::FillMotion::Ranges { ink, .. }),
                    ..
                } => {
                    for range in std::sync::Arc::make_mut(ink) {
                        let id = range.layer.unwrap_or(owner);
                        if id == self.upper {
                            range.start = range.start.saturating_add(self.offset);
                            range.end = range.end.saturating_add(self.offset);
                        } else if id != self.lower || !local {
                            continue;
                        }
                        range.layer = (!local).then_some(self.lower);
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn dependents(&self, layers: &[Layer], changes: &mut Vec<Change>) {
        for layer in layers {
            match &layer.kind {
                LayerKind::Group(group) => self.dependents(&group.children, changes),
                LayerKind::Paint(_) if layer.id != self.upper && layer.id != self.lower => {
                    let mut copy = layer.clone();
                    if let LayerKind::Paint(p) = &mut copy.kind
                        && self.update(&mut p.ops, layer.id)
                    {
                        changes.push(Change::ReplaceLayer(copy));
                    }
                }
                _ => {}
            }
        }
    }
}

/// Merges `above` into the paint layer right below it in the same group,
/// keeping every frame's appearance (ADR section 3). The merged layer keeps
/// the lower layer's id and name.
pub fn merge_down(document: &Document, above: LayerId) -> Result<Vec<Change>, EditError> {
    let (parent, index) = document
        .position(above)
        .ok_or(EditError::NoSuchLayer(above))?;
    let siblings = siblings(document, parent).expect("a layer's container is a group");
    let upper = &siblings[index];
    let lower = index
        .checked_sub(1)
        .map(|below| &siblings[below])
        .ok_or(EditError::CannotMerge)?;
    let (LayerKind::Paint(upper_paint), LayerKind::Paint(lower_paint)) = (&upper.kind, &lower.kind)
    else {
        return Err(EditError::CannotMerge);
    };
    if parent
        .and_then(|parent| document.layer(parent)?.cels())
        .is_some()
    {
        return Err(EditError::Merge(ops::MergeRefusal::Animated));
    }
    if upper.mask.is_some() || lower.mask.is_some() {
        return Err(EditError::Merge(ops::MergeRefusal::Mask));
    }
    if upper.visible != lower.visible || upper.reference != lower.reference {
        return Err(EditError::CannotMerge);
    }
    if let Some(locked) = [upper.id, lower.id]
        .into_iter()
        .find(|&id| document.locked(id))
    {
        return Err(EditError::Locked(locked));
    }
    // A layer clipped to `above` would then be clipped to both. Filters are
    // no base, so one clipped after them is clipped to `above` too.
    if siblings[index + 1..]
        .iter()
        .find(|layer| layer.clip_to_below() || !matches!(layer.kind, LayerKind::Filter(_)))
        .is_some_and(Layer::clip_to_below)
    {
        return Err(EditError::Merge(ops::MergeRefusal::Clipping));
    }
    let moved = [lower_paint, upper_paint]
        .iter()
        .map(|paint| ops::fixed_move(&paint.keys).map(|moved| moved.is_some()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(EditError::Merge)?
        .contains(&true);
    let mut around = parent;
    while let Some(group) = around {
        if moved
            && document
                .layer(group)
                .is_some_and(|group| !group.keys().is_empty())
        {
            return Err(EditError::Merge(ops::MergeRefusal::Animated));
        }
        around = document.position(group).and_then(|(parent, _)| parent);
    }
    let all = MaskId(free_mask_ids(&document.store).take());
    // Paint order survives a merge, even when one side becomes a section.
    // Rebase both local and external fill references in the same undo step.
    let mut offset = 0;
    ops::visit_ink(&lower_paint.ops, &mut |_| offset += 1);
    let remap = MergeInk {
        lower: lower.id,
        upper: above,
        offset,
    };
    let mut bottom = lower_paint.clone();
    let mut top = upper_paint.clone();
    remap.update(&mut bottom.ops, lower.id);
    remap.update(&mut top.ops, above);
    let merged = ops::merge_down(&bottom, &top, all, document.pixel).map_err(EditError::Merge)?;
    let mut merged_layer = lower.clone();
    merged_layer.kind = LayerKind::Paint(merged);
    let mut changes = Vec::new();
    if moved {
        let whole = crate::selection::Selection::all(document.canvas)
            .ok_or(EditError::CannotMerge)?
            .mask()
            .clone();
        changes.push(Change::InsertMask(all, whole));
    }
    remap.dependents(&document.layers, &mut changes);
    changes.extend([
        Change::ReplaceLayer(merged_layer),
        Change::RemoveLayer(above),
    ]);
    Ok(changes)
}

/// Changes the canvas size; content keeps its pixels and moves by `offset`.
pub fn crop_canvas(document: &Document, offset: [i32; 2], size: [u32; 2]) -> Vec<Change> {
    let shift = offset.map(f64::from);
    let point = |[x, y]: [f64; 2]| [x + shift[0], y + shift[1]];
    let mut changes = rekeyed(document, |keys| keys.pivot = point(keys.pivot));
    changes.extend(canvas_change(document, size, Op::Crop { offset, size }));
    changes
}

/// Resizes the image: everything drawn so far is resampled to `size`.
pub fn resample_image(document: &Document, size: [u32; 2], sampling: Sampling) -> Vec<Change> {
    let factor: [f64; 2] =
        std::array::from_fn(|axis| f64::from(size[axis]) / f64::from(document.canvas[axis]));
    let scale = |[x, y]: [f64; 2]| [x * factor[0], y * factor[1]];
    let mut changes = rekeyed(document, |keys| {
        keys.pivot = scale(keys.pivot);
        for key in &mut keys.keys {
            key.pose.offset = scale(key.pose.offset);
        }
    });
    changes.extend(canvas_change(
        document,
        size,
        Op::Resample { size, sampling },
    ));
    changes
}

/// Apply the canvas change to keyed groups as well as their children.
fn rekeyed(document: &Document, change: impl Fn(&mut Keys)) -> Vec<Change> {
    let mut changes = Vec::new();
    each_layer(&document.layers, &mut |layer| {
        if !layer.keys().is_empty() {
            let mut copy = layer.clone();
            change(copy.keys_mut());
            changes.push(Change::ReplaceLayer(copy));
        }
        true
    });
    changes
}

/// Lossless document-wide flip or 90-degree rotation across every layer,
/// mask, and animation pivot.
pub fn orient_canvas(document: &Document, orientation: ops::Orientation) -> Vec<Change> {
    let old_size = document.canvas;
    let new_size = orientation.new_size(old_size);
    let mut changes = rekeyed(document, |keys| {
        keys.orient(orientation, old_size, document.frames);
    });
    changes.extend(canvas_change(
        document,
        new_size,
        Op::OrientCanvas(orientation),
    ));
    changes
}

/// Attaches a non-destructive layer mask to `id`. When `initial_clip` is
/// supplied, the mask starts hidden and fills only `initial_clip` opaque.
pub fn create_layer_mask(
    document: &Document,
    id: LayerId,
    reveal_all: bool,
    initial_clip: Option<(MaskId, crate::store::Mask)>,
) -> Result<Vec<Change>, EditError> {
    let source = document.layer(id).ok_or(EditError::NoSuchLayer(id))?;
    if document.locked(id) {
        return Err(EditError::Locked(id));
    }
    let mut changes = Vec::new();
    let mut mask = if let Some((mask_id, selection_mask)) = initial_clip {
        changes.push(Change::InsertMask(mask_id, selection_mask));
        let mut m = crate::document::LayerMask::hide_all(document.canvas);
        m.ops.push(Op::Fill {
            follow: None,
            coverage: mask_id,
            color: ops::Rgba8([255, 255, 255, 255]),
            antialias: false,
            clip: None,
            behind: false,
            pattern: None,
        });
        m
    } else if reveal_all {
        crate::document::LayerMask::reveal_all(document.canvas)
    } else {
        crate::document::LayerMask::hide_all(document.canvas)
    };
    mask.enabled = true;
    let mut copy = source.clone();
    copy.mask = Some(mask);
    let replace_at = changes.len();
    if source.mask.is_some() {
        remove_unused(document, &[id], Some(&copy), &mut changes);
    }
    changes.insert(replace_at, Change::ReplaceLayer(copy));
    Ok(changes)
}

/// Removes the non-destructive layer mask from `id` and cleans up store data
/// referenced only by that mask.
pub fn delete_layer_mask(document: &Document, id: LayerId) -> Result<Vec<Change>, EditError> {
    let source = document.layer(id).ok_or(EditError::NoSuchLayer(id))?;
    if document.locked(id) {
        return Err(EditError::Locked(id));
    }
    if source.mask.is_none() {
        return Ok(Vec::new());
    }
    let mut copy = source.clone();
    copy.mask = None;
    let mut changes = Vec::new();
    remove_unused(document, &[id], Some(&copy), &mut changes);
    changes.insert(0, Change::ReplaceLayer(copy));
    Ok(changes)
}

/// Mask coordinates are document pixels, independent of the layer's keys.
pub fn mask_op(document: &Document, layer: LayerId, op: Op) -> Result<Change, EditError> {
    if document.locked(layer) {
        return Err(EditError::Locked(layer));
    }
    let target = document.layer(layer).ok_or(EditError::NoSuchLayer(layer))?;
    let mask = target.mask.as_ref().ok_or(EditError::NoMask(layer))?;
    Ok(Change::InsertMaskOp {
        layer,
        index: mask.ops.len(),
        op,
    })
}

/// Appends a paint or erase stroke onto `id`'s layer mask.
pub fn draw_mask_stroke(
    document: &Document,
    layer: LayerId,
    stroke: Stroke,
    erase: bool,
    clip: Option<MaskId>,
) -> Result<(StrokeId, Vec<Change>), EditError> {
    let id = next_stroke_id(document);
    let op = if erase {
        Op::Erase { stroke: id, clip }
    } else {
        Op::Paint { stroke: id, clip }
    };
    Ok((
        id,
        vec![
            Change::InsertStroke(id, stroke),
            mask_op(document, layer, op)?,
        ],
    ))
}

fn canvas_change(document: &Document, size: [u32; 2], op: Op) -> Vec<Change> {
    fn each_layer_ops(layers: &[Layer], changes: &mut Vec<Change>, op: &Op) {
        for layer in layers {
            if let Some(mask) = &layer.mask {
                changes.push(Change::InsertMaskOp {
                    layer: layer.id,
                    index: mask.ops.len(),
                    op: op.clone(),
                });
            }
            match &layer.kind {
                LayerKind::Paint(paint) => changes.push(Change::InsertOp {
                    layer: layer.id,
                    index: paint.ops.len(),
                    op: op.clone(),
                }),
                LayerKind::Group(group) => each_layer_ops(&group.children, changes, op),
                LayerKind::Filter(_) => {}
            }
        }
    }
    let mut settings = document.settings();
    settings.canvas = size;
    let mut changes = vec![Change::SetSettings(settings)];
    each_layer_ops(&document.layers, &mut changes, &op);
    changes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Group;
    use crate::edit::{Outcome, commit};
    use crate::ops::Rgba8;
    use crate::store::{Brush, BrushEngine, Point};

    fn stroke(x: f32) -> Stroke {
        Stroke {
            pattern: None,
            points: vec![Point {
                x,
                y: 1.0,
                pressure: 1.0,
            }]
            .into(),
            color: Rgba8([0, 0, 0, 255]),
            width: 6.0,
            brush: Brush {
                engine: BrushEngine::Line,
                opacity: 1.0,
                hardness: 1.0,
                antialias: false,
                size_dynamics: 0.8,
                wobble_scale: 1.0,
                ..Brush::default()
            },
            seed: 1,
        }
    }

    /// Builds an edit from the document as it is, then commits it.
    fn run(
        document: &mut Document,
        build: impl FnOnce(&Document) -> Vec<Change>,
    ) -> Result<Outcome, EditError> {
        let changes = build(document);
        commit(document, changes)
    }

    fn undo(document: &mut Document, outcome: Outcome) {
        let Outcome::Committed(undo) = outcome else {
            panic!("nothing was committed");
        };
        assert!(matches!(commit(document, undo), Ok(Outcome::Committed(_))));
    }

    #[test]
    fn ids_at_the_end_of_their_range_leave_new_ones_to_take() {
        let mut document = Document::new([64, 64]);
        document.layers[0].id = LayerId(u32::MAX);
        for x in [u32::MAX - 1, u32::MAX] {
            document.store.strokes.insert(StrokeId(x), stroke(1.0));
        }
        for _ in 0..2 {
            run(&mut document, |document| {
                add_paint_layer(document, None, 0, String::new()).1
            })
            .unwrap();
        }
        let layer = document.layers[0].id;
        for _ in 0..2 {
            run(&mut document, |document| {
                draw(document, layer, stroke(2.0), false, None)
            })
            .unwrap();
        }
        assert_eq!(document.layers.len(), 3);
        assert_eq!(document.store.strokes.len(), 4);
        assert_eq!(document.validate(), Ok(()));
    }

    #[test]
    fn a_removed_layer_takes_out_what_only_it_drew() {
        let mut document = Document::new([64, 64]);
        run(&mut document, |document| {
            add_paint_layer(document, None, 1, String::new()).1
        })
        .unwrap();
        run(&mut document, |document| {
            draw(document, LayerId(1), stroke(2.0), false, None)
        })
        .unwrap();
        let (copy, changes) = duplicate_layer(&document, LayerId(1), String::new()).unwrap();
        commit(&mut document, changes).unwrap();
        // The original still draws it.
        run(&mut document, |document| remove_layer(document, copy)).unwrap();
        assert_eq!(document.store.strokes.len(), 1);
        let before = document.clone();
        let outcome = run(&mut document, |document| remove_layer(document, LayerId(1))).unwrap();
        assert!(document.store.strokes.is_empty());
        assert_eq!(document.validate(), Ok(()));
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn a_drawn_stroke_undoes_to_the_same_document() {
        let mut document = Document::new([64, 64]);
        let before = document.clone();
        let outcome = run(&mut document, |document| {
            draw(document, LayerId(1), stroke(2.0), false, None)
        })
        .unwrap();
        assert_eq!(document.validate(), Ok(()));
        assert_ne!(document, before);
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn a_failing_edit_leaves_the_document_as_it_was() {
        let mut document = Document::new([64, 64]);
        let before = document.clone();
        // An invalid stroke fails on its own change.
        let bad = draw(&document, LayerId(1), stroke(f32::NAN), false, None);
        assert!(commit(&mut document, bad).is_err());
        assert_eq!(document, before);
        // A valid stroke followed by an operation on a missing layer.
        let mut changes = draw(&document, LayerId(1), stroke(2.0), false, None);
        changes.push(Change::InsertOp {
            layer: LayerId(9),
            index: 0,
            op: Op::ClearSelection { mask: MaskId(0) },
        });
        assert_eq!(
            commit(&mut document, changes),
            Err(EditError::NoSuchLayer(LayerId(9)))
        );
        assert_eq!(document, before);
    }

    #[test]
    fn data_still_in_use_cannot_be_removed() {
        let mut document = Document::new([64, 64]);
        run(&mut document, |document| {
            draw(document, LayerId(1), stroke(2.0), false, None)
        })
        .unwrap();
        let before = document.clone();
        let result = commit(&mut document, vec![Change::RemoveStroke(StrokeId(0))]);
        assert!(matches!(result, Err(EditError::Document(_))));
        assert_eq!(document, before);
    }

    #[test]
    fn an_edit_that_changes_nothing_is_not_committed() {
        let mut document = Document::new([64, 64]);
        let same = update_layer(&document, LayerId(1), |_| {}).unwrap();
        assert_eq!(commit(&mut document, same), Ok(Outcome::NoChange));
        let renamed =
            update_layer(&document, LayerId(1), |layer| layer.name = "Ink".to_owned()).unwrap();
        assert!(matches!(
            commit(&mut document, renamed),
            Ok(Outcome::Committed(_))
        ));
    }

    #[test]
    fn merging_down_commits_and_undoes() {
        let mut document = Document::new([64, 64]);
        let (upper, changes) = add_paint_layer(&document, None, 1, "Upper".to_owned());
        commit(&mut document, changes).unwrap();
        run(&mut document, |document| {
            draw(document, upper, stroke(3.0), false, None)
        })
        .unwrap();
        run(&mut document, |document| {
            update_layer(document, upper, |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.opacity = 0.5;
                }
            })
            .unwrap()
        })
        .unwrap();
        let before = document.clone();
        let outcome = run(&mut document, |document| {
            merge_down(document, upper).unwrap()
        })
        .unwrap();
        assert_eq!(document.layers.len(), 1);
        assert_eq!(document.layers[0].id, LayerId(1));
        assert_eq!(document.validate(), Ok(()));
        undo(&mut document, outcome);
        assert_eq!(document, before);
        // The bottom layer has nothing below it.
        assert_eq!(
            merge_down(&document, LayerId(1)),
            Err(EditError::CannotMerge)
        );
    }

    #[test]
    fn cropping_reaches_paint_layers_inside_groups() {
        let mut document = Document::new([64, 64]);
        let nested = Layer {
            id: LayerId(3),
            name: "Inner".to_owned(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Paint(PaintLayer {
                layer_color: None,
                outline: None,
                ops: Vec::new(),
                opacity: 1.0,
                blend: Blend::Normal,
                clip_to_below: false,
                wobble: None,
                initial_size: [64, 64],
                keys: Default::default(),
            }),
        };
        let group = Layer {
            id: LayerId(2),
            name: "Group".to_owned(),
            visible: true,
            reference: false,
            locked: false,
            mask: None,
            kind: LayerKind::Group(Group {
                opacity: 1.0,
                blend: Blend::Normal,
                clip_to_below: false,
                children: vec![nested],
                cels: None,
                keys: Default::default(),
            }),
        };
        commit(
            &mut document,
            vec![Change::InsertLayer {
                parent: None,
                index: 1,
                layer: group,
            }],
        )
        .unwrap();
        let before = document.clone();
        let outcome = run(&mut document, |document| {
            crop_canvas(document, [8, 8], [80, 48])
        })
        .unwrap();
        assert_eq!(document.canvas, [80, 48]);
        let LayerKind::Paint(inner) = &document.layer(LayerId(3)).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(inner.final_size(), [80, 48]);
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn moving_a_layer_too_deep_is_refused() {
        let mut document = Document::new([64, 64]);
        let mut parent = None;
        let deepest = crate::document::limits::LAYER_DEPTH as u32 + 1;
        for id in 2..=deepest {
            let group = Layer {
                id: LayerId(id),
                name: format!("Group {id}"),
                visible: true,
                reference: false,
                locked: false,
                mask: None,
                kind: LayerKind::Group(Group {
                    opacity: 1.0,
                    blend: Blend::Normal,
                    clip_to_below: false,
                    children: Vec::new(),
                    cels: None,
                    keys: Default::default(),
                }),
            };
            let index = if parent.is_none() { 1 } else { 0 };
            commit(
                &mut document,
                vec![Change::InsertLayer {
                    parent,
                    index,
                    layer: group,
                }],
            )
            .unwrap();
            parent = Some(LayerId(id));
        }
        let before = document.clone();
        // The deepest group is at the depth limit, so a layer inside it would
        // be one deeper.
        let changes = move_layer(&document, LayerId(1), Some(LayerId(deepest)), 0).unwrap();
        assert!(matches!(
            commit(&mut document, changes),
            Err(EditError::Document(_))
        ));
        assert_eq!(document, before);
    }

    /// Layers 1, 2, 3 bottom to top.
    fn three_layers() -> Document {
        let mut document = Document::new([64, 64]);
        for index in 1..3 {
            let (_, changes) = add_paint_layer(&document, None, index, format!("L{index}"));
            commit(&mut document, changes).unwrap();
        }
        document
    }

    fn ids(layers: &[Layer]) -> Vec<u32> {
        layers.iter().map(|layer| layer.id.0).collect()
    }

    #[test]
    fn duplicated_group_remaps_fill_ranges() {
        let mut doc = Document::new([16, 16]);
        let id = LayerId(1);
        let clip = crate::selection::Selection::all(doc.canvas).unwrap();
        let changes =
            create_layer_mask(&doc, id, false, Some((MaskId(3), clip.mask().clone()))).unwrap();
        commit(&mut doc, changes).unwrap();
        let mut fill = doc.layers[0].mask.as_ref().unwrap().ops[0].clone();
        let Op::Fill { follow, .. } = &mut fill else {
            unreachable!()
        };
        *follow = Some(ops::FillMotion::Ranges {
            marked: false,
            ink: vec![ops::InkRange {
                layer: Some(id),
                start: 0,
                end: 1,
                last_seed: 42,
            }]
            .into(),
        });
        let LayerKind::Paint(p) = &mut doc.layers[0].kind else {
            unreachable!()
        };
        p.ops.push(fill);
        let (group, changes) = wrap_in_group(&doc, id, String::new()).unwrap();
        commit(&mut doc, changes).unwrap();
        let before = doc.clone();
        let (copy, changes) = duplicate_layer(&doc, group, String::new()).unwrap();
        let applied = commit(&mut doc, changes).unwrap();
        let LayerKind::Group(g) = &doc.layer(copy).unwrap().kind else {
            unreachable!()
        };
        let LayerKind::Paint(p) = &g.children[0].kind else {
            unreachable!()
        };
        let Op::Fill {
            follow: Some(ops::FillMotion::Ranges { ink, .. }),
            ..
        } = &p.ops[0]
        else {
            unreachable!()
        };
        assert_eq!(ink[0].layer, Some(g.children[0].id));
        undo(&mut doc, applied);
        assert_eq!(doc, before);
    }

    #[test]
    fn regression_replacing_mask_releases_old_selection_and_undo_restores_it() {
        let mut doc = Document::new([16, 16]);
        let id = LayerId(1);
        let clip = crate::selection::Selection::all(doc.canvas).unwrap();
        let changes =
            create_layer_mask(&doc, id, false, Some((MaskId(3), clip.mask().clone()))).unwrap();
        commit(&mut doc, changes).unwrap();
        let before = doc.clone();
        let changes = create_layer_mask(&doc, id, true, None).unwrap();
        let applied = commit(&mut doc, changes).unwrap();
        assert!(doc.store.masks.is_empty());
        undo(&mut doc, applied);
        assert_eq!(doc, before);
    }

    #[test]
    fn a_group_made_around_a_layer_takes_its_place_and_ungroups_back() {
        let mut document = three_layers();
        let before = document.clone();
        let (group, changes) = wrap_in_group(&document, LayerId(2), "Group 1".to_owned()).unwrap();
        let wrapped = commit(&mut document, changes).unwrap();
        assert_eq!(ids(&document.layers), [1, group.0, 3]);
        assert_eq!(document.position(LayerId(2)), Some((Some(group), 0)));
        undo(&mut document, wrapped);
        assert_eq!(document, before);

        let (group, changes) = wrap_in_group(&document, LayerId(2), "Group 1".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        let moved = run(&mut document, |document| {
            move_to_group(document, LayerId(3), Some(group)).unwrap()
        })
        .unwrap();
        assert_eq!(ids(&document.layers), [1, group.0]);
        let ungrouped = run(&mut document, |document| ungroup(document, group).unwrap()).unwrap();
        assert_eq!(ids(&document.layers), [1, 2, 3]);
        assert_eq!(document.validate(), Ok(()));
        undo(&mut document, ungrouped);
        undo(&mut document, moved);
        assert_eq!(ids(&document.layers), [1, group.0, 3]);
        assert_eq!(
            ungroup(&document, LayerId(1)),
            Err(EditError::NotGroup(LayerId(1)))
        );
    }

    #[test]
    fn a_clipped_layer_put_in_a_group_or_folder_hands_its_clipping_to_it() {
        let mut document = three_layers();
        run(&mut document, |document| {
            update_layer(document, LayerId(2), |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.clip_to_below = true;
                }
            })
            .unwrap()
        })
        .unwrap();
        let before = document.clone();
        let wrap = |document: &Document, folder: bool| {
            let name = "G".to_owned();
            if folder {
                make_animation_folder(document, LayerId(2), name).unwrap()
            } else {
                wrap_in_group(document, LayerId(2), name).unwrap()
            }
        };
        for folder in [false, true] {
            let (group, changes) = wrap(&document, folder);
            let outcome = commit(&mut document, changes).unwrap();
            // Inside, the layer has no base below it and would not be drawn.
            assert!(document.layer(group).unwrap().clip_to_below());
            assert!(!document.layer(LayerId(2)).unwrap().clip_to_below());
            undo(&mut document, outcome);
            assert_eq!(document, before);
        }
        // Ungrouping hands it back, to every child.
        let (group, changes) = wrap(&document, false);
        commit(&mut document, changes).unwrap();
        run(&mut document, |document| {
            move_to_group(document, LayerId(1), Some(group)).unwrap()
        })
        .unwrap();
        run(&mut document, |document| ungroup(document, group).unwrap()).unwrap();
        assert_eq!(ids(&document.layers), [2, 1, 3]);
        assert!(document.layers[..2].iter().all(Layer::clip_to_below));
    }

    #[test]
    fn a_clipped_group_with_clipping_inside_is_not_ungrouped() {
        let mut document = three_layers();
        let clip = |document: &mut Document, id| {
            run(document, |document| {
                update_layer(document, id, |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.clip_to_below = true;
                    }
                })
                .unwrap()
            })
            .unwrap();
        };
        clip(&mut document, LayerId(2));
        let (group, changes) = wrap_in_group(&document, LayerId(2), "G".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        run(&mut document, |document| {
            move_to_group(document, LayerId(3), Some(group)).unwrap()
        })
        .unwrap();
        // 3 is clipped to 2 in the group; out of it, both would be clipped
        // to 1.
        clip(&mut document, LayerId(3));
        assert_eq!(
            ungroup(&document, group),
            Err(EditError::NestedClipping(group))
        );
    }

    #[test]
    fn layers_move_to_the_top_of_a_group_and_out_above_their_top_ancestor() {
        let mut document = three_layers();
        let (outer, changes) = wrap_in_group(&document, LayerId(2), "Outer".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        let (inner, changes) = wrap_in_group(&document, LayerId(2), "Inner".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        // 1, Outer [Inner [2]], 3
        run(&mut document, |document| {
            move_to_group(document, LayerId(1), Some(inner)).unwrap()
        })
        .unwrap();
        assert_eq!(document.position(LayerId(1)), Some((Some(inner), 1)));
        run(&mut document, |document| {
            move_to_group(document, LayerId(2), None).unwrap()
        })
        .unwrap();
        assert_eq!(ids(&document.layers), [outer.0, 2, 3]);
        // Already on top of its group: nothing changes.
        let unchanged = run(&mut document, |document| {
            move_to_group(document, LayerId(1), Some(inner)).unwrap()
        });
        assert_eq!(unchanged, Ok(Outcome::NoChange));
        // A group cannot go into itself or what it holds.
        let before = document.clone();
        for target in [outer, inner] {
            let changes = move_to_group(&document, outer, Some(target)).unwrap();
            assert!(commit(&mut document, changes).is_err());
            assert_eq!(document, before);
        }
    }

    #[test]
    fn merging_down_and_ungrouping_do_not_discard_layer_masks() {
        for index in [0, 1] {
            let mut document = three_layers();
            document.layers[index].mask =
                Some(crate::document::LayerMask::hide_all(document.canvas));
            assert!(merge_down(&document, LayerId(2)).is_err());
        }
        let mut document = three_layers();
        let (group, changes) = wrap_in_group(&document, LayerId(1), String::new()).unwrap();
        commit(&mut document, changes).unwrap();
        let layer = document
            .layers
            .iter_mut()
            .find(|layer| layer.id == group)
            .unwrap();
        layer.mask = Some(crate::document::LayerMask::hide_all(document.canvas));
        assert!(ungroup(&document, group).is_err());
    }

    #[test]
    fn raster_merge_keeps_the_result_asset_and_reclaims_shared_inputs_once() {
        let mut document = Document::new([20, 16]);
        let image = crate::store::Asset {
            size: document.canvas,
            png: vec![1].into(),
        };
        let id = AssetId([1; 32]);
        let (_, changes) =
            merge_into_image_layer(&document, &[], None, 1, String::new(), id, image.clone());
        commit(&mut document, changes).unwrap();
        let before = document.clone();
        let (_, changes) = merge_into_image_layer(
            &document,
            &[LayerId(1), LayerId(2)],
            None,
            2,
            String::new(),
            id,
            image.clone(),
        );
        let merged = commit(&mut document, changes).unwrap();
        assert_eq!(document.store.assets[&id], image);
        undo(&mut document, merged);
        assert_eq!(document, before);

        let (copy, changes) = duplicate_layer(&document, LayerId(2), "copy".into()).unwrap();
        commit(&mut document, changes).unwrap();
        let before = document.clone();
        let result_id = AssetId([2; 32]);
        let (_, changes) = merge_into_image_layer(
            &document,
            &[LayerId(2), copy],
            None,
            3,
            String::new(),
            result_id,
            image,
        );
        let merged = commit(&mut document, changes).unwrap();
        assert!(!document.store.assets.contains_key(&id));
        assert!(document.store.assets.contains_key(&result_id));
        undo(&mut document, merged);
        assert_eq!(document, before);
    }

    #[test]
    fn a_layer_with_an_outline_is_not_merged() {
        let outline = ops::Outline {
            width: 4.0,
            color: ops::Rgba8([0, 0, 0, 255]),
        };
        for (layer, merged) in [(LayerId(2), LayerId(2)), (LayerId(1), LayerId(2))] {
            let mut document = three_layers();
            run(&mut document, |document| {
                update_layer(document, layer, |layer| {
                    if let LayerKind::Paint(paint) = &mut layer.kind {
                        paint.outline = Some(outline);
                    }
                })
                .unwrap()
            })
            .unwrap();
            assert_eq!(
                merge_down(&document, merged),
                Err(EditError::Merge(ops::MergeRefusal::Outline))
            );
        }
    }

    #[test]
    fn a_layer_with_a_clipped_layer_on_it_is_not_merged_down() {
        let mut document = three_layers();
        run(&mut document, |document| {
            update_layer(document, LayerId(3), |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.clip_to_below = true;
                }
            })
            .unwrap()
        })
        .unwrap();
        assert_eq!(
            merge_down(&document, LayerId(2)),
            Err(EditError::Merge(ops::MergeRefusal::Clipping))
        );
    }

    #[test]
    fn a_layer_clipped_past_a_filter_on_it_is_not_merged_down() {
        let filter = |document: &Document, index| {
            add_filter_layer(
                document,
                None,
                index,
                "F".to_owned(),
                crate::filter::Effect::new_screentone(),
            )
            .1
        };
        let mut document = three_layers();
        let changes = filter(&document, 2);
        commit(&mut document, changes).unwrap();
        // A filter alone above is no reason to refuse.
        assert!(merge_down(&document, LayerId(2)).is_ok());
        run(&mut document, |document| {
            update_layer(document, LayerId(3), |layer| {
                if let LayerKind::Paint(paint) = &mut layer.kind {
                    paint.clip_to_below = true;
                }
            })
            .unwrap()
        })
        .unwrap();
        assert_eq!(ids(&document.layers)[3], 3);
        assert_eq!(
            merge_down(&document, LayerId(2)),
            Err(EditError::Merge(ops::MergeRefusal::Clipping))
        );
    }

    fn key(frame: u32, x: f64) -> crate::keys::Key {
        crate::keys::Key {
            frame,
            pose: crate::keys::Pose {
                offset: [x, 0.0],
                ..crate::keys::Pose::REST
            },
            ease: crate::keys::Ease::Linear,
        }
    }

    /// Layers 1, 2, 3 with 2 and 3 in a folder showing 2 from frame 0 and 3
    /// from frame 5.
    fn with_folder() -> (Document, LayerId) {
        let mut document = three_layers();
        let (folder, changes) =
            make_animation_folder(&document, LayerId(2), "Walk".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        let changes = move_to_group(&document, LayerId(3), Some(folder)).unwrap();
        commit(&mut document, changes).unwrap();
        let changes = update_layer(&document, folder, |layer| {
            if let LayerKind::Group(group) = &mut layer.kind {
                keys::expose(group.cels.as_mut().unwrap(), 5, Some(LayerId(3)));
            }
        })
        .unwrap();
        commit(&mut document, changes).unwrap();
        (document, folder)
    }

    fn cels(document: &Document, folder: LayerId) -> Vec<(u32, Option<u32>)> {
        document
            .layer(folder)
            .unwrap()
            .cels()
            .unwrap()
            .iter()
            .map(|exposure| (exposure.frame, exposure.cel.map(|id| id.0)))
            .collect()
    }

    #[test]
    fn a_new_folder_shows_its_layer_and_new_cels_show_from_their_frame() {
        let (mut document, folder) = with_folder();
        assert_eq!(cels(&document, folder), [(0, Some(2)), (5, Some(3))]);
        let before = document.clone();
        let (cel, changes) = new_cel(&document, folder, 8, "Cel".to_owned()).unwrap();
        let outcome = commit(&mut document, changes).unwrap();
        assert_eq!(document.position(cel), Some((Some(folder), 2)));
        assert_eq!(
            cels(&document, folder),
            [(0, Some(2)), (5, Some(3)), (8, Some(cel.0))]
        );
        undo(&mut document, outcome);
        assert_eq!(document, before);
        assert_eq!(
            new_cel(&document, LayerId(1), 0, String::new()),
            Err(EditError::NotGroup(LayerId(1)))
        );
    }

    #[test]
    fn a_cel_taken_out_of_its_folder_takes_its_exposures_with_it() {
        let (document, folder) = with_folder();
        let mut removed = document.clone();
        let outcome = run(&mut removed, |document| remove_layer(document, LayerId(3))).unwrap();
        assert_eq!(cels(&removed, folder), [(0, Some(2))]);
        undo(&mut removed, outcome);
        assert_eq!(removed, document);

        let mut moved = document.clone();
        run(&mut moved, |document| {
            move_to_group(document, LayerId(3), None).unwrap()
        })
        .unwrap();
        assert_eq!(cels(&moved, folder), [(0, Some(2))]);
        // Moving within the folder keeps them.
        let mut reordered = document.clone();
        run(&mut reordered, |document| {
            move_layer(document, LayerId(3), Some(folder), 0).unwrap()
        })
        .unwrap();
        assert_eq!(cels(&reordered, folder), [(0, Some(2)), (5, Some(3))]);
    }

    #[test]
    fn a_cel_put_in_a_group_is_shown_through_the_group() {
        let (mut document, folder) = with_folder();
        let (group, changes) = wrap_in_group(&document, LayerId(3), "G".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        assert_eq!(cels(&document, folder), [(0, Some(2)), (5, Some(group.0))]);
        run(&mut document, |document| ungroup(document, group).unwrap()).unwrap();
        assert_eq!(cels(&document, folder), [(0, Some(2))]);
        assert_eq!(document.validate(), Ok(()));
    }

    #[test]
    fn layers_moving_between_frames_and_cels_are_not_merged_down() {
        let (document, _) = with_folder();
        assert_eq!(
            merge_down(&document, LayerId(3)),
            Err(EditError::Merge(ops::MergeRefusal::Animated))
        );
        let mut keyed = three_layers();
        run(&mut keyed, |document| {
            update_layer(document, LayerId(2), |layer| {
                layer.keys_mut().set(key(0, 3.0));
                layer.keys_mut().set(key(4, 3.0));
            })
            .unwrap()
        })
        .unwrap();
        // Put in one place on every frame, the move is kept in the merge.
        let mut placed = keyed.clone();
        run(&mut placed, |document| {
            merge_down(document, LayerId(2)).unwrap()
        })
        .unwrap();
        let LayerKind::Paint(merged) = &placed.layer(LayerId(1)).unwrap().kind else {
            panic!("a paint layer");
        };
        assert!(merged.keys.is_empty());
        let Some(Op::Isolated(section)) = merged.ops.last() else {
            panic!("a section");
        };
        assert!(matches!(
            section.ops.last(),
            Some(Op::TransformSelection { transform, .. }) if *transform == ops::Affine::translation(3.0, 0.0)
        ));
        assert_eq!(placed.validate(), Ok(()));
        run(&mut keyed, |document| {
            update_layer(document, LayerId(2), |layer| {
                layer.keys_mut().set(key(4, 9.0))
            })
            .unwrap()
        })
        .unwrap();
        for upper in [LayerId(2), LayerId(3)] {
            assert_eq!(
                merge_down(&keyed, upper),
                Err(EditError::Merge(ops::MergeRefusal::Animated))
            );
        }
    }

    #[test]
    fn a_layer_put_in_one_place_is_not_merged_in_a_group_that_keys_move() {
        let mut document = three_layers();
        run(&mut document, |document| {
            update_layer(document, LayerId(2), |layer| {
                layer.keys_mut().set(key(0, 0.5));
            })
            .unwrap()
        })
        .unwrap();
        let (group, changes) = wrap_in_group(&document, LayerId(2), "G".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        run(&mut document, |document| {
            move_layer(document, LayerId(1), Some(group), 0).unwrap()
        })
        .unwrap();
        // The group stays: the move is the layer's own, kept in the merge.
        assert!(merge_down(&document, LayerId(2)).is_ok());
        run(&mut document, |document| {
            update_layer(document, group, |layer| {
                layer.keys_mut().set(key(0, 0.5));
            })
            .unwrap()
        })
        .unwrap();
        assert_eq!(
            merge_down(&document, LayerId(2)),
            Err(EditError::Merge(ops::MergeRefusal::Animated))
        );
    }

    #[test]
    fn fewer_frames_drop_the_keys_and_exposures_past_them_in_one_step() {
        let (mut document, folder) = with_folder();
        run(&mut document, |document| {
            update_layer(document, LayerId(1), |layer| {
                layer.keys_mut().set(key(0, 1.0));
                layer.keys_mut().set(key(20, 2.0));
            })
            .unwrap()
        })
        .unwrap();
        let before = document.clone();
        let mut settings = document.settings();
        settings.frames = 5;
        let outcome = run(&mut document, |document| set_settings(document, settings)).unwrap();
        assert_eq!(document.frames, 5);
        assert_eq!(cels(&document, folder), [(0, Some(2))]);
        assert_eq!(document.layer(LayerId(1)).unwrap().keys().keys.len(), 1);
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn keys_past_the_last_frame_or_showing_another_layer_are_invalid() {
        let mut document = three_layers();
        document.layers[0].keys_mut().set(key(30, 1.0));
        assert_eq!(
            document.validate(),
            Err(crate::document::DocumentError::Animation(LayerId(1)))
        );
        let (mut document, folder) = with_folder();
        let changes = update_layer(&document, folder, |layer| {
            if let LayerKind::Group(group) = &mut layer.kind {
                keys::expose(group.cels.as_mut().unwrap(), 9, Some(LayerId(1)));
            }
        })
        .unwrap();
        assert!(matches!(
            commit(&mut document, changes),
            Err(EditError::Document(_))
        ));
        let mut wild = three_layers();
        let mut far = key(0, 40_000.0);
        far.pose.scale = 1.0;
        wild.layers[0].keys_mut().set(far);
        assert!(wild.validate().is_err());
    }

    #[test]
    fn orienting_the_canvas_moves_keyed_pixels_on_every_frame_including_the_loop() {
        use crate::keys::Ease;
        use crate::ops::Orientation::*;
        for (flips, angles) in [
            ([false, false], [90., -35.]),
            ([true, true], [0., 3550.]),
            ([true, false], [40., -700.]),
            ([false, true], [-10., 260.]),
            ([true, true], [-3600., 3600.]),
        ] {
            let mut doc = Document::new([72, 48]);
            doc.frames = 12;
            let keys = doc.layers[0].keys_mut();
            keys.pivot = [15., 19.];
            for i in 0..2 {
                let mut k = key([2, 8][i], 3.);
                k.pose.offset = [[2., -2.], [-1., 3.]][i];
                k.pose.flip = flips[i];
                k.pose.rotation = angles[i];
                k.pose.scale = [0.8, 1.2][i];
                k.pose.opacity = [0.4, 1.][i];
                k.ease = [Ease::Smooth, Ease::Linear][i];
                keys.set(k);
            }
            for turn in [
                FlipHorizontal,
                FlipVertical,
                RotateCw90,
                RotateCcw90,
                Rotate180,
            ] {
                let mut after = doc.clone();
                run(&mut after, |doc| orient_canvas(doc, turn)).unwrap();
                let before = doc.layers[0].keys();
                let after = after.layers[0].keys();
                let point = |p| turn.map_point(p, doc.canvas);
                for frame in 0..doc.frames {
                    let at = |keys: &crate::keys::Keys| {
                        keys.at(frame, doc.frames).unwrap_or(ops::Affine::IDENTITY)
                    };
                    for pixel in [[1.5, 2.5], [17.5, 23.5], [50., 20.]] {
                        let want = point(at(before).apply(pixel));
                        let got = at(after).apply(point(pixel));
                        assert!(
                            (want[0] - got[0]).abs() < 1e-8 && (want[1] - got[1]).abs() < 1e-8,
                            "{turn:?} frame {frame}, {flips:?} {angles:?}: {want:?} vs {got:?}"
                        );
                    }
                    assert!(
                        (before.opacity(frame, doc.frames) - after.opacity(frame, doc.frames))
                            .abs()
                            < 1e-10
                    );
                }
                if flips[0] == flips[1] && angles != [-3600., 3600.] {
                    assert_eq!(after.keys.len(), before.keys.len());
                }
            }
        }
    }

    #[test]
    fn a_canvas_change_carries_pivots_and_moves_with_what_is_drawn() {
        let mut document = three_layers();
        run(&mut document, |document| {
            update_layer(document, LayerId(1), |layer| {
                layer.keys_mut().pivot = [10.0, 20.0];
                layer.keys_mut().set(key(0, 4.0));
            })
            .unwrap()
        })
        .unwrap();
        let mut cropped = document.clone();
        run(&mut cropped, |document| {
            crop_canvas(document, [3, -2], [64, 64])
        })
        .unwrap();
        let keys = cropped.layer(LayerId(1)).unwrap().keys().clone();
        assert_eq!(keys.pivot, [13.0, 18.0]);
        assert_eq!(keys.keys[0].pose.offset, [4.0, 0.0]);
        run(&mut document, |document| {
            resample_image(document, [128, 32], Sampling::Smooth)
        })
        .unwrap();
        let keys = document.layer(LayerId(1)).unwrap().keys().clone();
        assert_eq!(keys.pivot, [20.0, 10.0]);
        assert_eq!(keys.keys[0].pose.offset, [8.0, 0.0]);
        assert_eq!(document.validate(), Ok(()));
    }

    #[test]
    fn wrapping_and_moving_multiple_layers_keep_order_and_undo_cleanly() {
        let mut document = three_layers();
        let before = document.clone();
        // Wrap Layer 1 and Layer 3 (skipping Layer 2) into one group at Layer 3's place.
        let (group_id, changes) =
            wrap_layers_in_group(&document, &[LayerId(1), LayerId(3)], "Bundle".to_owned())
                .unwrap();
        let outcome = commit(&mut document, changes).unwrap();
        assert_eq!(document.validate(), Ok(()));
        let top_ids: Vec<_> = document.layers.iter().map(|layer| layer.id).collect();
        assert_eq!(top_ids, [LayerId(2), group_id]);
        let LayerKind::Group(group) = &document.layer(group_id).unwrap().kind else {
            panic!("expected group");
        };
        let child_ids: Vec<_> = group.children.iter().map(|layer| layer.id).collect();
        assert_eq!(child_ids, [LayerId(1), LayerId(3)]);
        undo(&mut document, outcome);
        assert_eq!(document, before);

        // Move Layer 1 and Layer 3 below Layer 2 (index 0 after removal -> [1, 3, 2]).
        let changes = move_layers(&document, &[LayerId(1), LayerId(3)], None, 0).unwrap();
        let outcome = commit(&mut document, changes).unwrap();
        assert_eq!(document.validate(), Ok(()));
        let order: Vec<_> = document.layers.iter().map(|layer| layer.id).collect();
        assert_eq!(order, [LayerId(1), LayerId(3), LayerId(2)]);
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn nested_animation_folders_with_higher_outer_id_move_and_wrap_cels_cleanly() {
        let (mut document, inner) = with_folder();
        let inner_cel = LayerId(2);
        // Wrap `inner` in a newer animation folder so `outer.id > inner.id`.
        let (outer, changes) = make_animation_folder(&document, inner, "Outer".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        assert!(outer.0 > inner.0);
        let (outer_cel, changes) = new_cel(&document, outer, 2, "Outer cel".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        let before = document.clone();

        // Moving cels out of both nested folders at once must keep both folders valid.
        let changes = move_layers(&document, &[inner_cel, outer_cel], None, 0).unwrap();
        let outcome = commit(&mut document, changes).unwrap();
        assert_eq!(document.validate(), Ok(()));
        undo(&mut document, outcome);
        assert_eq!(document, before);

        // Wrapping cels from both nested folders into a group must also validate.
        let (_, changes) =
            wrap_layers_in_group(&document, &[inner_cel, outer_cel], "Bundle".to_owned()).unwrap();
        let outcome = commit(&mut document, changes).unwrap();
        assert_eq!(document.validate(), Ok(()));
        undo(&mut document, outcome);
        assert_eq!(document, before);
    }

    #[test]
    fn wrapping_clipped_siblings_transfers_clipping_to_group_and_ungroups_cleanly() {
        let mut document = Document::new([16, 16]);
        let (a, changes) = add_paint_layer(&document, None, 1, "A".to_owned());
        commit(&mut document, changes).unwrap();
        let (b, changes) = add_paint_layer(&document, None, 2, "B".to_owned());
        commit(&mut document, changes).unwrap();
        for id in [a, b] {
            let mut layer = document.layer(id).unwrap().clone();
            if let LayerKind::Paint(paint) = &mut layer.kind {
                paint.clip_to_below = true;
            }
            commit(&mut document, vec![Change::ReplaceLayer(layer)]).unwrap();
        }
        let before = document.clone();
        let (group_id, changes) =
            wrap_layers_in_group(&document, &[a, b], "Clipped".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        assert!(document.layer(group_id).unwrap().clip_to_below());
        assert!(!document.layer(a).unwrap().clip_to_below());
        assert!(!document.layer(b).unwrap().clip_to_below());

        let changes = ungroup(&document, group_id).unwrap();
        commit(&mut document, changes).unwrap();
        assert_eq!(document, before);
    }

    #[test]
    fn move_layer_to_same_place_is_a_no_op() {
        let mut document = Document::new([16, 16]);
        let (second, changes) = add_paint_layer(&document, None, 1, "Second".to_owned());
        commit(&mut document, changes).unwrap();
        let changes = move_layer(&document, second, None, 1).unwrap();
        assert!(changes.is_empty());
    }

    #[test]
    fn collect_sources_skips_marked_layer_clipped_to_unmarked_group() {
        let mut document = Document::new([16, 16]);
        let (unmarked, changes) = add_paint_layer(&document, None, 1, "Unmarked".to_owned());
        commit(&mut document, changes).unwrap();
        let (_group_id, changes) = wrap_in_group(&document, unmarked, "Empty".to_owned()).unwrap();
        commit(&mut document, changes).unwrap();
        let (clipped, changes) = add_paint_layer(&document, None, 2, "Clipped".to_owned());
        commit(&mut document, changes).unwrap();
        let stroke = crate::store::Stroke {
            brush: crate::store::Brush::default(),
            color: Rgba8([0, 0, 0, 255]),
            width: 3.0,
            points: vec![crate::store::Point {
                x: 2.0,
                y: 2.0,
                pressure: 1.0,
            }]
            .into(),
            seed: 42,
            pattern: None,
        };
        commit(
            &mut document,
            vec![
                Change::InsertStroke(crate::ops::StrokeId(0), stroke),
                Change::InsertOp {
                    layer: clipped,
                    index: 0,
                    op: crate::ops::Op::Paint {
                        stroke: crate::ops::StrokeId(0),
                        clip: None,
                    },
                },
            ],
        )
        .unwrap();
        let mut layer = document.layer(clipped).unwrap().clone();
        layer.reference = true;
        if let LayerKind::Paint(paint) = &mut layer.kind {
            paint.clip_to_below = true;
        }
        commit(&mut document, vec![Change::ReplaceLayer(layer)]).unwrap();
        let mut out = Vec::new();
        let top: Vec<&Layer> = document.layers.iter().collect();
        collect_sources(&document, &top, LayerId(1), true, 0, &mut out);
        assert!(
            out.is_empty(),
            "invisible clipped ink must not be tracked: {out:?}"
        );

        // Even when a marked base sits below the unmarked group, the unclipped
        // unmarked group replaces the clipping base with transparency.
        let (below_base, add_below) = add_paint_layer(&document, None, 0, "Below".to_owned());
        commit(&mut document, add_below).unwrap();
        let mut below = document.layer(below_base).unwrap().clone();
        below.reference = true;
        commit(&mut document, vec![Change::ReplaceLayer(below)]).unwrap();
        let mut out = Vec::new();
        let top: Vec<&Layer> = document.layers.iter().collect();
        collect_sources(&document, &top, LayerId(1), true, 0, &mut out);
        assert!(
            out.is_empty(),
            "unclipped unmarked group must clear has_base: {out:?}"
        );
    }

    #[test]
    fn raster_merge_rejects_hidden_clipped_layer_skipped_between_targets() {
        let mut document = Document::new([32, 32]);
        let l0 = document.layers[0].id;
        let (l1, add_l1) = add_paint_layer(&document, None, 1, "Clipped".to_owned());
        commit(&mut document, add_l1).unwrap();
        let (l2, add_l2) = add_paint_layer(&document, None, 2, "Top".to_owned());
        commit(&mut document, add_l2).unwrap();
        let mut hidden_clip = document.layer(l1).unwrap().clone();
        hidden_clip.visible = false;
        if let LayerKind::Paint(paint) = &mut hidden_clip.kind {
            paint.clip_to_below = true;
        }
        commit(&mut document, vec![Change::ReplaceLayer(hidden_clip)]).unwrap();

        assert_eq!(
            raster_merge_position(&document, &[l0, l2]),
            Err(EditError::Merge(crate::ops::MergeRefusal::Clipping))
        );

        // If a hidden unclipped layer sits between l0 and the hidden clipped
        // layer, the clipped layer belongs to that hidden base, not l0.
        let (mid, add_mid) = add_paint_layer(&document, None, 1, "Mid".to_owned());
        commit(&mut document, add_mid).unwrap();
        let mut hidden_mid = document.layer(mid).unwrap().clone();
        hidden_mid.visible = false;
        commit(&mut document, vec![Change::ReplaceLayer(hidden_mid)]).unwrap();
        assert!(raster_merge_position(&document, &[l0, l2]).is_ok());
    }
}
