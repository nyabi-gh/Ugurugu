// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Move the saved boundary with nearby ink. No flood runs on a playback
//! frame, so a gap opening in a line cannot flood the rest of the canvas.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use ugu_core::document::{Document, LayerKind};
use ugu_core::ops::{Affine, FillMotion, Homography, Op, PaintLayer, Wobble};
use ugu_core::selection::{Selection, Shape};
use ugu_core::store::{BrushEngine, Mask, Stroke};

use crate::document::FULL_DETAIL;
use crate::plan::{Reference, RenderPlan, Step};
use crate::stroke::{self, Pen, Resampler};

/// Lives for one immutable layer render. The same stroke may be shared by
/// several layers with different wobble, hence the reach in the key.
#[derive(Default)]
pub(super) struct FrameCache {
    bounds: RefCell<HashMap<(usize, u64), [f64; 4]>>,
}

impl FrameCache {
    fn bounds(&self, stroke: &Stroke, pen: &Pen) -> [f64; 4] {
        let key = (std::ptr::from_ref(stroke) as usize, pen.reach().to_bits());
        *self
            .bounds
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| stroke::bounds(&stroke.points, pen))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Ink<'a> {
    pub paint: &'a PaintLayer,
    pub cache: &'a FrameCache,
    pub wobble: Wobble,
    pub frame: u32,
    pub detail: u32,
}

pub(super) fn reads_other_layers(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Fill {
            follow:
                Some(
                    FillMotion::Marked
                    | FillMotion::Visible
                    | FillMotion::Sources { .. }
                    | FillMotion::Ranges { .. },
                ),
            ..
        } => true,
        Op::Isolated(section) => reads_other_layers(&section.ops),
        _ => false,
    })
}

type Point = [f64; 2];

impl Ink<'_> {
    fn samples(&self, stroke: &Stroke, pen: &Pen) -> Vec<stroke::Sample> {
        let spacing =
            stroke::spacing(stroke.width) * f64::from(self.detail) / f64::from(FULL_DETAIL);
        Resampler::faded(&stroke.points, spacing, pen.brush.fade)
    }

    /// None keeps the original mask. A moved shape can also miss the canvas.
    pub fn coverage(
        &self,
        doc: &Document,
        ops: &[Op],
        index: usize,
        kind: &FillMotion,
        mask: &Mask,
        size: [u32; 2],
    ) -> Option<Option<Selection>> {
        if *kind == FillMotion::Outline {
            let Op::Paint { stroke, .. } = ops.get(index + 1)? else {
                return None;
            };
            let stroke = doc.store.strokes.get(stroke)?;
            let pen = Pen::new(stroke, self.wobble, doc.frames);
            if pen.wobble == 0.0 || stroke.brush.engine != BrushEngine::Line {
                return None;
            }
            let samples = self.samples(stroke, &pen);
            let points = stroke::displaced(&samples, &pen, self.frame);
            return Some(Selection::of_shape(&Shape::Freehand(points), size));
        }

        let outline = mask.outline();
        let mut field = Field {
            bounds: mask.bounds.map(f64::from),
            ..Field::default()
        };
        // Only index cells touched by the boundary, even for highly scaled layers.
        for corners in &outline {
            for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
                let [x, y] = cell(a.map(f64::from));
                let [u, v] = cell(b.map(f64::from));
                for j in y.min(v)..=y.max(v) {
                    for i in x.min(u)..=x.max(u) {
                        field.cells.entry([i, j]).or_default();
                    }
                }
            }
        }
        if *kind == FillMotion::Current {
            // Only operations before this fill can affect its local mask.
            let initial = if std::ptr::eq(ops.as_ptr(), self.paint.ops.as_ptr()) {
                self.paint.initial_size
            } else {
                size
            };
            let mut trace = Trace::default();
            trace.collect(
                doc,
                &ops[..index],
                initial,
                self.wobble,
                Space::default(),
                None,
            );
            self.lines(doc, &trace, Affine::IDENTITY, &mut field);
        } else {
            let mut own = Trace::for_layer(doc, kind, None, &self.paint.ops);
            own.collect(
                doc,
                &self.paint.ops,
                self.paint.initial_size,
                self.paint.wobble.unwrap_or(doc.wobble),
                Space::default(),
                Some(&ops[index]),
            );
            let final_to_fill = own.target?.inverse()?;
            let frame = i64::from(self.frame);
            let visible = RenderPlan::reference(doc, Reference::Visible, frame);
            let mut layers = visible.steps.iter().filter_map(|step| {
                let Step::Paint(id, composite) = step else {
                    return None;
                };
                let layer = doc.layer(*id)?;
                let LayerKind::Paint(paint) = &layer.kind else {
                    return None;
                };
                Some((
                    paint,
                    layer.reference,
                    *id,
                    composite.moved.map_or(Affine::IDENTITY, |m| m.forward),
                ))
            });
            let to_local = layers
                .clone()
                .find(|(paint, ..)| std::ptr::eq(*paint, self.paint))?
                .3
                .inverse()?;
            for (paint, marked, id, transform) in layers.by_ref() {
                if matches!(
                    kind,
                    FillMotion::Marked | FillMotion::Sources { marked: true, .. }
                ) && !marked
                {
                    continue;
                }
                if std::ptr::eq(paint, self.paint) {
                    self.lines(doc, &own, final_to_fill, &mut field);
                } else {
                    let mut other = Trace::for_layer(doc, kind, Some(id), &paint.ops);
                    if other.allowed.as_ref().is_some_and(Vec::is_empty) {
                        continue;
                    }
                    other.collect(
                        doc,
                        &paint.ops,
                        paint.initial_size,
                        paint.wobble.unwrap_or(doc.wobble),
                        Space::default(),
                        None,
                    );
                    self.lines(
                        doc,
                        &other,
                        transform.then(to_local).then(final_to_fill),
                        &mut field,
                    );
                }
            }
        }
        if !field.moving {
            return None;
        }
        let mut changed = false;
        let mut contours = Vec::new();
        for corners in outline {
            let mut points = Vec::new();
            for (a, b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
                let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
                for t in 0..dx.abs() + dy.abs() {
                    let p = [a[0] + dx.signum() * t, a[1] + dy.signum() * t].map(f64::from);
                    let moved = field.move_point(doc, p);
                    changed |= p != moved;
                    points.push(moved);
                }
            }
            contours.push(points);
        }
        changed.then(|| Selection::of_contours(&contours, size))
    }

    fn lines<'a>(&self, doc: &'a Document, trace: &Trace<'a>, base: Affine, field: &mut Field<'a>) {
        if base.inverse().is_none() {
            return;
        }
        // Visit ink in paint order to keep the same tie break at crossings.
        for &(stroke, clip, wobble, space) in trace.lines.iter().rev() {
            let pen = Pen::new(stroke, wobble, doc.frames);
            let bounds = self.cache.bounds(stroke, &pen);
            let transform = space.map.then(base);
            if !space.may_move && !field.near(bounds, transform) {
                continue;
            }
            let mut parts = vec![Piece {
                map: space.map.into(),
                region: None,
            }];
            let mut rules = Vec::new();
            let mut edit = space.edit;
            while let Some(id) = edit {
                let action = &trace.edits[id];
                if matches!(action.action, Action::Bounds) {
                    for part in &mut parts {
                        let local = part.map.then(action.local);
                        rules.push(Rule::Limit(part.region, local, action.clone(), true));
                        part.region = Some(rules.len() - 1);
                    }
                    edit = action.next;
                    continue;
                }
                apply_edit(bounds, action, &mut parts, &mut rules);
                edit = action.next;
            }
            if space.may_move {
                parts.retain(|part| {
                    part.map
                        .then(base)
                        .affine()
                        .is_none_or(|a| field.near(bounds, a))
                });
                if parts.is_empty() {
                    continue;
                }
            }
            let rules = Rc::new(rules);
            let samples = self.samples(stroke, &pen);
            let moved = stroke::displaced(&samples, &pen, self.frame);
            let shown = stroke::shown(&samples, &pen, self.frame);
            let radius = f64::from(stroke.width) * 0.5;
            for Piece { map, region } in parts {
                let transform = map.then(base);
                let Some(inverse) = transform.inverse() else {
                    continue;
                };
                let fixed_reach = transform.affine().map(|Affine([a, b, _, d, e, _])| {
                    [a.hypot(b), d.hypot(e)].map(|scale| radius * scale + 1.)
                });
                let brush = field.brushes.len();
                field.brushes.push(BrushSpace {
                    region,
                    rules: rules.clone(),
                    inverse,
                    radius,
                });
                let mut previous: Option<(Point, Point, Point)> = None;
                for i in 0..samples.len() {
                    let position = samples[i].position;
                    if clip.is_some_and(|cut| !contains(cut, position)) {
                        previous = None;
                        continue;
                    }
                    let (Some(p), Some(to)) = (
                        transform.0.apply_positive(position),
                        transform.0.apply_positive(moved[i]),
                    ) else {
                        previous = None;
                        continue;
                    };
                    let reach = fixed_reach.unwrap_or_else(|| transform.reach(position, p, radius));
                    if let Some((start, shifted, prev_reach)) = previous
                        && shown.as_ref().is_none_or(|visible| visible[i - 1])
                    {
                        field.add(
                            Segment {
                                start,
                                end: p,
                                shifted,
                                to,
                                brush,
                            },
                            [reach[0].max(prev_reach[0]), reach[1].max(prev_reach[1])],
                        );
                    }
                    previous = Some((p, to, reach));
                }
            }
        }
    }
}

fn contains(mask: &Mask, [x, y]: Point) -> bool {
    mask.contains(x.floor() as i32, y.floor() as i32)
}

// Only selected pieces need a projective map. Canvas changes stay affine.
#[derive(Clone, Copy)]
struct Mapping(Homography);

impl From<Affine> for Mapping {
    fn from(Affine([a, b, c, d, e, f]): Affine) -> Self {
        Self(Homography([a, b, c, d, e, f, 0., 0., 1.]))
    }
}

impl Mapping {
    fn key(self) -> [u64; 9] {
        let Homography(matrix) = self.0;
        matrix.map(f64::to_bits)
    }

    fn then(self, next: impl Into<Self>) -> Self {
        let Homography(a) = self.0;
        let Homography(b) = next.into().0;
        Self(Homography(std::array::from_fn(|i| {
            let r = i / 3 * 3;
            let c = i % 3;
            b[r] * a[c] + b[r + 1] * a[c + 3] + b[r + 2] * a[c + 6]
        })))
    }
    fn affine(self) -> Option<Affine> {
        let Homography([a, b, c, d, e, f, g, h, k]) = self.0;
        (g == 0. && h == 0. && k == 1.).then_some(Affine([a, b, c, d, e, f]))
    }
    fn inverse(self) -> Option<Self> {
        if let Some(a) = self.affine() {
            return a.inverse().map(Self::from);
        }
        self.0.inverse().map(Self)
    }
    // A positive denominator at every corner is positive throughout the
    // rectangle. Its projection is then bounded by the projected corners.
    // Across a horizon leave the decision to the per-point mask test.
    fn projected_bounds(self, [x, y, u, v]: [f64; 4]) -> Option<[f64; 4]> {
        let mut result = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        for corner in [[x, y], [x, v], [u, y], [u, v]] {
            let [a, b] = self.0.apply_positive(corner)?;
            result = [
                result[0].min(a),
                result[1].min(b),
                result[2].max(a),
                result[3].max(b),
            ];
        }
        Some(result)
    }
    // Bound the projected pen radius using the smallest denominator on
    // the disc. A disc touching the horizon can reach any occupied cell.
    fn reach(self, [x, y]: Point, [u, v]: Point, r: f64) -> Point {
        let Homography([a, b, _, d, e, _, g, h, k]) = self.0;
        let w = g * x + h * y + k - r * g.hypot(h);
        if w <= 0. {
            return [f64::INFINITY; 2];
        }
        [(a - u * g).hypot(b - u * h), (d - v * g).hypot(e - v * h)].map(|n| r * n / w + 1.)
    }
}

// Evaluate selection masks at the fill edge, not the stroke center. A
// selection may pick up just one side of a broad pen stroke.
struct Piece {
    map: Mapping,
    region: Option<usize>,
}

enum Rule<'a> {
    Limit(Option<usize>, Mapping, Rc<Edit<'a>>, bool),
    Union(usize, usize),
}

fn apply_edit<'a>(
    bounds: [f64; 4],
    action: &Rc<Edit<'a>>,
    parts: &mut Vec<Piece>,
    rules: &mut Vec<Rule<'a>>,
) {
    let mut copies = Vec::new();
    parts.retain_mut(|part| {
        let local = part.map.then(action.local);
        let projected = local.projected_bounds(bounds);
        let [left, top, right, bottom] = action.bounds;
        if projected.is_some_and(|[x, y, u, v]| u < left || v < top || x > right || y > bottom) {
            return true;
        }
        if let Action::Move(_, change, keep) = action.action {
            copies.push(Piece {
                map: part.map.then(change),
                region: Some(rules.len()),
            });
            rules.push(Rule::Limit(part.region, local, action.clone(), true));
            if keep {
                return true;
            }
            // No ink survives at the old location. Leave a pixel
            // around the stroke for fill-edge sampling. Retain
            // the mask rule on the moved piece and merge as usual.
            if action.solid
                && projected.is_some_and(|[x, y, u, v]| {
                    x >= left + 1. && y >= top + 1. && u < right - 1. && v < bottom - 1.
                })
            {
                return false;
            }
        }
        rules.push(Rule::Limit(part.region, local, action.clone(), false));
        part.region = Some(rules.len() - 1);
        true
    });
    if !copies.is_empty() {
        merge_copies(parts, copies, rules);
    }
}

// Distinct sequences of copies can arrive at the same location. Keep one
// transformed path there and take the union of its surviving regions.
fn merge_copies(parts: &mut Vec<Piece>, copies: Vec<Piece>, rules: &mut Vec<Rule<'_>>) {
    let mut locations: HashMap<_, _> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.map.key(), i))
        .collect();
    for copy in copies {
        let i = *locations.entry(copy.map.key()).or_insert(parts.len());
        if i == parts.len() {
            parts.push(copy);
        } else if let (Some(a), Some(b)) = (parts[i].region, copy.region) {
            rules.push(Rule::Union(a, b));
            parts[i].region = Some(rules.len() - 1);
        }
    }
}

fn overlaps([x, y, u, v]: [f64; 4], map: Affine, [left, top, right, bottom]: [f64; 4]) -> bool {
    let corners = [[x, y], [x, v], [u, y], [u, v]].map(|p| map.apply(p));
    !(corners.iter().all(|p| p[0] < left)
        || corners.iter().all(|p| p[0] > right)
        || corners.iter().all(|p| p[1] < top)
        || corners.iter().all(|p| p[1] > bottom))
}

enum Action<'a> {
    Bounds,
    Clear(&'a Mask),
    Move(&'a Mask, Mapping, bool),
    Erase(
        &'a Stroke,
        Option<&'a Mask>,
        std::cell::OnceCell<crate::tile::TiledSurface>,
    ),
}

struct Edit<'a> {
    solid: bool,
    bounds: [f64; 4],
    action: Action<'a>,
    local: Affine,
    size: [u32; 2],
    next: Option<usize>,
}

impl Edit<'_> {
    fn covers(&self, doc: &Document, p: Point) -> bool {
        match &self.action {
            Action::Bounds => {
                let [x, y] = p;
                let [w, h] = self.size;
                x >= 0. && y >= 0. && x <= f64::from(w) && y <= f64::from(h)
            }
            Action::Clear(mask) | Action::Move(mask, ..) => contains(mask, p),
            Action::Erase(stroke, clip, cache) => {
                let [x, y] = p;
                let [w, h] = self.size;
                if x < 0. || y < 0. || x >= f64::from(w) || y >= f64::from(h) {
                    return false;
                }
                let pixels = cache.get_or_init(|| {
                    let mut surface = crate::tile::TiledSurface::new(self.size, 128);
                    let mut eraser = (*stroke).clone();
                    eraser.pattern = None;
                    let pen = Pen::new(&eraser, Wobble::classic(0.), doc.frames);
                    crate::compose::Stamp::default().apply_stroke(
                        &mut surface,
                        &eraser,
                        false,
                        false,
                        &pen,
                        0,
                        *clip,
                        [0, 0, w, h],
                        1,
                        &doc.store.assets,
                    );
                    surface
                });
                pixels.pixel(x as u32, y as u32)[3] == 255
            }
        }
    }
}

// Map the coordinates at an operation to the layer's final canvas. Sections
// inherit the enclosing space but their own moves stay inside the section.
#[derive(Clone, Copy)]
struct Space {
    edit: Option<usize>,
    may_move: bool,
    map: Affine,
}

impl Default for Space {
    fn default() -> Self {
        Self {
            map: Affine::IDENTITY,
            edit: None,
            may_move: false,
        }
    }
}

#[derive(Default)]
struct Trace<'a> {
    edits: Vec<Rc<Edit<'a>>>,
    sources: Option<&'a [u64]>,
    ordinal: u32,
    allowed: Option<Vec<std::ops::Range<u32>>>,
    lines: Vec<(&'a Stroke, Option<&'a Mask>, Wobble, Space)>,
    target: Option<Affine>,
}

impl<'a> Trace<'a> {
    fn for_layer(
        doc: &Document,
        kind: &'a FillMotion,
        id: Option<ugu_core::document::LayerId>,
        ops: &[Op],
    ) -> Self {
        let mut trace = Self::default();
        match kind {
            FillMotion::Sources { seeds, .. } => trace.sources = Some(seeds),
            FillMotion::Ranges { ink, .. } => {
                let mut strokes = Vec::new();
                ugu_core::ops::visit_ink(ops, &mut |stroke| strokes.push(stroke));
                trace.ordinal = strokes.len() as u32;
                trace.allowed = Some(
                    ink.iter()
                        .filter(|r| {
                            r.layer == id
                                && r.start < r.end
                                && strokes
                                    .get((r.end - 1) as usize)
                                    .and_then(|s| doc.store.strokes.get(s))
                                    .is_some_and(|line| line.seed == r.last_seed)
                        })
                        .map(|r| r.start..r.end)
                        .collect(),
                );
            }
            _ => {}
        }
        trace
    }

    fn collect(
        &mut self,
        doc: &'a Document,
        ops: &[Op],
        mut size: [u32; 2],
        wobble: Wobble,
        mut space: Space,
        target: Option<&Op>,
    ) {
        let mut sizes = Vec::new();
        for op in ops {
            match op {
                Op::Crop { size: next, .. } | Op::Resample { size: next, .. } => {
                    sizes.push(size);
                    size = *next;
                }
                Op::OrientCanvas(orientation) => {
                    sizes.push(size);
                    size = orientation.new_size(size);
                }
                _ => {}
            }
        }
        // In reverse order each change of canvas applies to all earlier ink.
        // A later sibling section may contain the outline of a merged fill.
        let position = target.and_then(|target| ops.iter().position(|op| contains_op(op, target)));
        for (i, op) in ops.iter().enumerate().rev() {
            let after = position.is_some_and(|at| i > at);
            match op {
                Op::Crop { offset, .. } => {
                    if !after {
                        self.limit(&mut space, size);
                    }
                    size = sizes.pop().unwrap();
                    space.map = Affine::translation(f64::from(offset[0]), f64::from(offset[1]))
                        .then(space.map);
                    if !after {
                        self.limit(&mut space, size);
                    }
                }
                Op::Resample { .. } => {
                    let old = sizes.pop().unwrap();
                    let scale = std::array::from_fn(|i| f64::from(size[i]) / f64::from(old[i]));
                    space.map = Affine::scaling_about(scale, [0., 0.]).then(space.map);
                    size = old;
                }
                Op::OrientCanvas(orientation) => {
                    let old = sizes.pop().unwrap();
                    let [wf, hf] = old.map(f64::from);
                    let m = match orientation {
                        ugu_core::ops::Orientation::FlipHorizontal => {
                            Affine([-1.0, 0.0, wf, 0.0, 1.0, 0.0])
                        }
                        ugu_core::ops::Orientation::FlipVertical => {
                            Affine([1.0, 0.0, 0.0, 0.0, -1.0, hf])
                        }
                        ugu_core::ops::Orientation::RotateCw90 => {
                            Affine([0.0, -1.0, hf, 1.0, 0.0, 0.0])
                        }
                        ugu_core::ops::Orientation::RotateCcw90 => {
                            Affine([0.0, 1.0, 0.0, -1.0, 0.0, wf])
                        }
                        ugu_core::ops::Orientation::Rotate180 => {
                            Affine([-1.0, 0.0, wf, 0.0, -1.0, hf])
                        }
                    };
                    space.map = m.then(space.map);
                    size = old;
                }
                // Merge bakes a fixed key as a move of the entire canvas.
                Op::TransformSelection {
                    mask,
                    transform,
                    keep_source: false,
                    ..
                } if doc
                    .store
                    .masks
                    .get(mask)
                    .is_some_and(|m| covers_canvas(m, size)) =>
                {
                    if !after {
                        self.limit(&mut space, size);
                    }
                    space.map = transform.then(space.map);
                    if !after {
                        self.limit(&mut space, size);
                    }
                }
                Op::ClearSelection { mask }
                | Op::TransformSelection { mask, .. }
                | Op::FreeTransform { mask, .. }
                    if !after =>
                {
                    if let Some(mask) = doc.store.masks.get(mask)
                        && let Some(local) = space.map.inverse()
                    {
                        let action = if let Op::TransformSelection {
                            transform,
                            keep_source,
                            ..
                        } = op
                        {
                            space.may_move = true;
                            Action::Move(
                                mask,
                                local.then(*transform).then(space.map).into(),
                                *keep_source,
                            )
                        } else if let Op::FreeTransform {
                            corners,
                            keep_source,
                            ..
                        } = op
                        {
                            let [x, y, w, h] = mask.bounds.map(f64::from);
                            let Some(warp) =
                                Homography::from_stored_quad([x, y, x + w, y + h], *corners)
                            else {
                                continue;
                            };
                            space.may_move = true;
                            Action::Move(
                                mask,
                                Mapping::from(local).then(Mapping(warp)).then(space.map),
                                *keep_source,
                            )
                        } else {
                            Action::Clear(mask)
                        };
                        let [x, y, w, h] = mask.bounds.map(f64::from);
                        let bounds = [x, y, x + w, y + h];
                        self.edits.push(Rc::new(Edit {
                            solid: matches!(action, Action::Move(_, _, false))
                                && solid_rectangle(mask),
                            bounds,
                            action,
                            local,
                            size,
                            next: space.edit,
                        }));
                        space.edit = Some(self.edits.len() - 1);
                    }
                }
                Op::Erase { stroke, clip } if !after => {
                    if let Some(stroke) = doc.store.strokes.get(stroke)
                        && let Some(local) = space.map.inverse()
                    {
                        let action = Action::Erase(
                            stroke,
                            clip.and_then(|id| doc.store.masks.get(&id)),
                            Default::default(),
                        );
                        let bounds = stroke::bounds(
                            &stroke.points,
                            &Pen::new(stroke, Wobble::classic(0.), doc.frames),
                        );
                        self.edits.push(Rc::new(Edit {
                            solid: false,
                            bounds,
                            action,
                            local,
                            size,
                            next: space.edit,
                        }));
                        space.edit = Some(self.edits.len() - 1);
                    }
                }
                Op::Isolated(section) => {
                    self.collect(
                        doc,
                        &section.ops,
                        size,
                        section.wobble.unwrap_or(doc.wobble),
                        space,
                        target.filter(|_| position == Some(i)),
                    );
                }
                Op::Fill { .. } if position == Some(i) => self.target = Some(space.map),
                Op::Paint { stroke, clip } => {
                    if let Some(allowed) = &self.allowed {
                        self.ordinal -= 1;
                        if !allowed.iter().any(|r| r.contains(&self.ordinal)) {
                            continue;
                        }
                    } else if position.is_some_and(|at| i >= at) {
                        continue;
                    }
                    if let Some(line) = doc.store.strokes.get(stroke)
                        && line.brush.engine == BrushEngine::Line
                        && stroke::line_alpha(line) != 0
                        && self
                            .sources
                            .is_none_or(|seeds| seeds.binary_search(&line.seed).is_ok())
                    {
                        self.lines.push((
                            line,
                            clip.and_then(|id| doc.store.masks.get(&id)),
                            wobble,
                            space,
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    fn limit(&mut self, space: &mut Space, size: [u32; 2]) {
        // A collapsed source has no ink area. Its strokes are skipped by lines().
        let Some(local) = space.map.inverse() else {
            return;
        };
        let [w, h] = size.map(f64::from);
        self.edits.push(Rc::new(Edit {
            solid: false,
            bounds: [0., 0., w, h],
            action: Action::Bounds,
            local,
            size,
            next: space.edit,
        }));
        space.edit = Some(self.edits.len() - 1);
    }
}

fn contains_op(op: &Op, target: &Op) -> bool {
    std::ptr::eq(op, target)
        || matches!(op, Op::Isolated(section) if section.ops.iter().any(|op| contains_op(op, target)))
}

fn covers_canvas(mask: &Mask, [width, height]: [u32; 2]) -> bool {
    if mask.bounds != [0, 0, width as i32, height as i32] {
        return false;
    }
    solid_rectangle(mask)
}

fn solid_rectangle(mask: &Mask) -> bool {
    let [_, _, width, height] = mask.bounds;
    if width <= 0 || height <= 0 || mask.bits.len() != Mask::row_bytes(width) * height as usize {
        return false;
    }
    let last = 0xff_u8 << ((8 - width % 8) % 8);
    mask.bits.chunks_exact(Mask::row_bytes(width)).all(|row| {
        row.split_last()
            .is_some_and(|(&end, rest)| end == last && rest.iter().all(|&b| b == 255))
    })
}

struct BrushSpace<'a> {
    region: Option<usize>,
    rules: Rc<Vec<Rule<'a>>>,
    inverse: Mapping,
    radius: f64,
}

struct Segment {
    start: Point,
    end: Point,
    shifted: Point,
    to: Point,
    brush: usize,
}

#[derive(Default)]
struct Field<'a> {
    hits: Vec<bool>,
    bounds: [f64; 4],
    cells: HashMap<[i32; 2], Vec<usize>>,
    lines: Vec<Segment>,
    brushes: Vec<BrushSpace<'a>>,
    moving: bool,
}

fn cell(p: Point) -> [i32; 2] {
    p.map(|v| (v / 16.0).floor() as i32)
}

impl Field<'_> {
    fn near(&self, bounds: [f64; 4], map: Affine) -> bool {
        let [x, y, w, h] = self.bounds;
        overlaps(bounds, map, [x - 1., y - 1., x + w + 1., y + h + 1.])
    }

    fn add(&mut self, line: Segment, reach: Point) {
        let [x0, y0] = cell(std::array::from_fn(|i| {
            line.start[i].min(line.end[i]) - reach[i]
        }));
        let [x1, y1] = cell(std::array::from_fn(|i| {
            line.start[i].max(line.end[i]) + reach[i]
        }));
        let mut used = false;
        let mut insert = |ids: &mut Vec<usize>| {
            used = true;
            ids.push(self.lines.len());
        };
        let area = (u64::from(x1.abs_diff(x0)) + 1).saturating_mul(u64::from(y1.abs_diff(y0)) + 1);
        if area > self.cells.len() as u64 {
            for (&[x, y], ids) in &mut self.cells {
                if (x0..=x1).contains(&x) && (y0..=y1).contains(&y) {
                    insert(ids);
                }
            }
        } else {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if let Some(ids) = self.cells.get_mut(&[x, y]) {
                        insert(ids);
                    }
                }
            }
        }
        if !used {
            return;
        }
        self.moving |= line.start != line.shifted || line.end != line.to;
        self.lines.push(line);
    }

    fn move_point(&mut self, doc: &Document, p: Point) -> Point {
        let mut best = f64::INFINITY;
        let mut result = p;
        let Some(lines) = self.cells.get(&cell(p)) else {
            return p;
        };
        for &id in lines {
            let line = &self.lines[id];
            let brush = &self.brushes[line.brush];
            // A round pen becomes an ellipse under a nonuniform resample.
            // Project in pen space, then allow one pixel in the fill's space.
            // Pull vectors back through the inverse Jacobian at the fill edge.
            let Homography([a, b, _, d, e, _, g, h, k]) = brush.inverse.0;
            let Some(source) = brush.inverse.0.apply_positive(p) else {
                continue;
            };
            let w = g * p[0] + h * p[1] + k;
            let local = |x: f64, y: f64| {
                let dw = g * x + h * y;
                [
                    (a * x + b * y - source[0] * dw) / w,
                    (d * x + e * y - source[1] * dw) / w,
                ]
            };
            let [dx, dy] = [line.end[0] - line.start[0], line.end[1] - line.start[1]];
            let [u, v] = local(dx, dy);
            let length = u * u + v * v;
            if length == 0. {
                continue;
            }
            let [x, y] = local(p[0] - line.start[0], p[1] - line.start[1]);
            let t = ((x * u + y * v) / length).clamp(0., 1.);
            let at = [line.start[0] + t * dx, line.start[1] + t * dy];
            let distance = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2);
            if distance >= best {
                continue;
            }
            let local_squared = (x - t * u).powi(2) + (y - t * v).powi(2);
            let radius_squared = brush.radius * brush.radius;
            if local_squared <= radius_squared
                || distance <= 1.
                || local_squared * (1. - 1. / distance.sqrt()).powi(2) <= radius_squared
            {
                if let Some(last) = brush.region {
                    let hits = &mut self.hits;
                    hits.clear();
                    for rule in &brush.rules[..=last] {
                        let hit = match rule {
                            Rule::Limit(prev, map, edit, inside) => {
                                prev.is_none_or(|i| hits[i])
                                    && map
                                        .0
                                        .apply_positive(source)
                                        .is_some_and(|point| edit.covers(doc, point) == *inside)
                            }
                            Rule::Union(a, b) => hits[*a] || hits[*b],
                        };
                        hits.push(hit);
                    }
                    if !hits[last] {
                        continue;
                    }
                }
                best = distance;
                result = std::array::from_fn(|i| {
                    p[i] + (line.shifted[i] + t * (line.to[i] - line.shifted[i]) - at[i])
                });
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projected_bounds_skip_distant_edits_but_keep_intersections_and_horizons() {
        let map = Mapping(
            Homography::from_rect_to_quad(
                [0., 0., 32., 32.],
                [[0., 0.], [32., 0.], [28., 32.], [4., 32.]],
            )
            .unwrap(),
        );
        let overlaps = |bounds, area| {
            let mask = Mask {
                bounds: [0, 0, 1, 1],
                bits: [128].into(),
            };
            let action = Rc::new(Edit {
                solid: false,
                bounds: area,
                local: Affine::IDENTITY,
                size: [128, 128],
                next: None,
                action: Action::Move(&mask, Affine::translation(2., 1.).into(), true),
            });
            let mut parts = vec![Piece { map, region: None }];
            apply_edit(bounds, &action, &mut parts, &mut Vec::new());
            parts.len() == 2
        };
        let bounds = [4., 4., 20., 20.];
        assert!(!overlaps(bounds, [100., 100., 120., 120.]));
        assert!(overlaps(bounds, [10., 10., 12., 12.]));
        assert!(overlaps([0., 0., 32., 32.], [32., 0., 34., 2.]));
        // The upper corners are behind the horizon. A corner-only
        // rejection would miss the unbounded projection of the interior.
        assert!(overlaps([4., -110., 20., 20.], [100., -500., 120., -450.]));
    }

    #[test]
    fn moving_whole_ink_only_splits_for_copies_holes_or_partial_coverage() {
        let count = |middle: u8, keep: bool, right: f64| {
            let mask = Mask {
                bounds: [10, 20, 10, 6],
                bits: [
                    255, 192, 255, 192, middle, 192, 255, 192, 255, 192, 255, 192,
                ]
                .into(),
            };
            let action = Rc::new(Edit {
                solid: solid_rectangle(&mask),
                bounds: [10., 20., 20., 26.],
                local: Affine::IDENTITY,
                size: [64, 64],
                next: None,
                action: Action::Move(&mask, Affine::translation(2., 1.).into(), keep),
            });
            let mut parts = vec![Piece {
                map: Affine::IDENTITY.into(),
                region: None,
            }];
            let mut rules = Vec::new();
            apply_edit([11., 21.5, right, 23.5], &action, &mut parts, &mut rules);
            assert!(
                parts
                    .iter()
                    .any(|part| part.map.0.apply_positive([11., 21.]) == Some([13., 22.]))
            );
            parts.len()
        };
        assert_eq!(count(255, true, 18.5), 2);
        assert_eq!(count(128, false, 18.5), 2);
        assert_eq!(count(255, false, 20.), 2);
        assert_eq!(count(255, false, 18.5), 1);
    }

    #[test]
    fn repeated_whole_selection_warps_track_one_piece() {
        let mask = Mask {
            bounds: [0, 0, 256, 256],
            bits: vec![255; 32 * 256].into(),
        };
        let mut parts = vec![Piece {
            map: Affine::IDENTITY.into(),
            region: None,
        }];
        let mut rules = Vec::new();
        let bounds = [0., 0., 256., 256.];
        for j in 1..=16 {
            let edge = 256. - f64::from(j);
            let warp = Homography::from_rect_to_quad(
                bounds,
                [[0., 0.], [256., 0.], [edge, edge], [0., edge]],
            )
            .unwrap();
            let action = Rc::new(Edit {
                solid: solid_rectangle(&mask),
                bounds,
                local: Affine::IDENTITY,
                size: [256, 256],
                next: None,
                action: Action::Move(&mask, Mapping(warp), false),
            });
            apply_edit([32., 32., 128., 128.], &action, &mut parts, &mut rules);
        }
        assert_eq!(parts.len(), 1);
        assert_eq!(rules.len(), 16);
    }
}
