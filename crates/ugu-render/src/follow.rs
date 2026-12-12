// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Move the saved boundary with nearby ink. No flood runs on a playback
//! frame, so a gap opening in a line cannot flood the rest of the canvas.

use std::collections::HashMap;
use ugu_core::document::{Document, LayerKind};
use ugu_core::ops::{Affine, FillMotion, Op, PaintLayer, Wobble};
use ugu_core::selection::{Selection, Shape};
use ugu_core::store::{BrushEngine, Mask, Stroke};

use crate::document::FULL_DETAIL;
use crate::plan::{Reference, RenderPlan, Step};
use crate::stroke::{self, Pen, Resampler};

#[derive(Clone, Copy)]
pub(super) struct Ink<'a> {
    pub paint: &'a PaintLayer,
    pub wobble: Wobble,
    pub frame: u32,
    pub detail: u32,
}

pub(super) fn reads_other_layers(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Fill {
            follow: Some(FillMotion::Marked | FillMotion::Visible),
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
        kind: FillMotion,
        mask: &Mask,
        size: [u32; 2],
    ) -> Option<Option<Selection>> {
        if kind == FillMotion::Outline {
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
        let mut field = Field::default();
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
        if kind == FillMotion::Current {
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
            let mut own = Trace::default();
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
                    composite.moved.map_or(Affine::IDENTITY, |m| m.forward),
                ))
            });
            let to_local = layers
                .clone()
                .find(|(paint, ..)| std::ptr::eq(*paint, self.paint))?
                .2
                .inverse()?;
            for (paint, marked, transform) in layers.by_ref() {
                if kind == FillMotion::Marked && !marked {
                    continue;
                }
                if std::ptr::eq(paint, self.paint) {
                    self.lines(doc, &own, final_to_fill, &mut field);
                } else {
                    let mut other = Trace::default();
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
                    let moved = field.move_point(p);
                    changed |= p != moved;
                    points.push(moved);
                }
            }
            contours.push(points);
        }
        changed.then(|| Selection::of_contours(&contours, size))
    }

    fn lines(&self, doc: &Document, trace: &Trace, base: Affine, field: &mut Field) {
        let Some(to_layer) = base.inverse() else {
            return;
        };
        let first = field.cuts.len();
        for cut in &trace.cuts {
            field.cuts.push(Cut {
                map: to_layer.then(cut.map),
                size: cut.size,
                parent: cut.parent.map(|i| first + i),
            });
        }
        // Visit ink in paint order to keep the same tie break at crossings.
        for &(stroke, clip, wobble, space) in trace.lines.iter().rev() {
            let transform = space.map.then(base);
            let Some(inverse) = transform.inverse() else {
                continue;
            };
            let pen = Pen::new(stroke, wobble, doc.frames);
            let samples = self.samples(stroke, &pen);
            let mut moved = stroke::Moved::new(&samples, &pen, self.frame);
            let radius = f64::from(stroke.width) * 0.5;
            let [a, b, _, d, e, _] = transform.0;
            let reach = [a.hypot(b), d.hypot(e)].map(|scale| radius * scale + 1.);
            let brush = field.brushes.len();
            field.brushes.push(BrushSpace {
                inverse,
                radius,
                cut: space.cut.map(|i| first + i),
            });
            let mut previous = None;
            for (i, sample) in samples.iter().enumerate() {
                let [x, y] = sample.position;
                let displaced = moved.at(i);
                if clip.is_some_and(|cut| !cut.contains(x.floor() as i32, y.floor() as i32)) {
                    previous = None;
                    continue;
                }
                let p = transform.apply(sample.position);
                let to = transform.apply(displaced);
                if let Some((start, shifted)) = previous {
                    field.add(
                        Segment {
                            start,
                            end: p,
                            shifted,
                            to,
                            brush,
                        },
                        reach,
                    );
                }
                previous = Some((p, to));
            }
        }
    }
}

// Map the coordinates at an operation to the layer's final canvas. Sections
// inherit the enclosing space but their own moves stay inside the section.
#[derive(Clone, Copy)]
struct Space {
    map: Affine,
    cut: Option<usize>,
}

impl Default for Space {
    fn default() -> Self {
        Self {
            map: Affine::IDENTITY,
            cut: None,
        }
    }
}

struct Cut {
    map: Affine,
    size: [u32; 2],
    parent: Option<usize>,
}

#[derive(Default)]
struct Trace<'a> {
    lines: Vec<(&'a Stroke, Option<&'a Mask>, Wobble, Space)>,
    cuts: Vec<Cut>,
    target: Option<Affine>,
}

impl<'a> Trace<'a> {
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
            if let Op::Crop { size: next, .. } | Op::Resample { size: next, .. } = op {
                sizes.push(size);
                size = *next;
            }
        }
        // In reverse order each change of canvas applies to all earlier ink.
        // A later sibling section may contain the outline of a merged fill.
        let position = target.and_then(|target| ops.iter().position(|op| contains_op(op, target)));
        for (i, op) in ops.iter().enumerate().rev() {
            match op {
                Op::Crop { offset, .. } => {
                    self.limit(&mut space, size);
                    size = sizes.pop().unwrap();
                    space.map = Affine::translation(f64::from(offset[0]), f64::from(offset[1]))
                        .then(space.map);
                    self.limit(&mut space, size);
                }
                Op::Resample { .. } => {
                    let old = sizes.pop().unwrap();
                    let scale = std::array::from_fn(|i| f64::from(size[i]) / f64::from(old[i]));
                    space.map = Affine::scaling_about(scale, [0., 0.]).then(space.map);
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
                    self.limit(&mut space, size);
                    space.map = transform.then(space.map);
                    self.limit(&mut space, size);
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
                Op::Paint { stroke, clip } if position.is_none_or(|at| i < at) => {
                    if let Some(line) = doc.store.strokes.get(stroke)
                        && line.brush.engine == BrushEngine::Line
                        && line.color.0[3] != 0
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
        let Some(map) = space.map.inverse() else {
            return;
        };
        self.cuts.push(Cut {
            map,
            size,
            parent: space.cut,
        });
        space.cut = Some(self.cuts.len() - 1);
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
    let last = 0xff_u8 << ((8 - width % 8) % 8);
    mask.bits
        .chunks_exact(Mask::row_bytes(width as i32))
        .all(|row| {
            row.split_last()
                .is_some_and(|(&end, rest)| end == last && rest.iter().all(|&b| b == 255))
        })
}

struct BrushSpace {
    inverse: Affine,
    radius: f64,
    cut: Option<usize>,
}

struct Segment {
    start: Point,
    end: Point,
    shifted: Point,
    to: Point,
    brush: usize,
}

#[derive(Default)]
struct Field {
    cells: HashMap<[i32; 2], Vec<usize>>,
    lines: Vec<Segment>,
    brushes: Vec<BrushSpace>,
    cuts: Vec<Cut>,
    moving: bool,
}

fn cell(p: Point) -> [i32; 2] {
    p.map(|v| (v / 16.0).floor() as i32)
}

impl Field {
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

    fn move_point(&self, p: Point) -> Point {
        let mut best = f64::INFINITY;
        let mut result = p;
        let Some(lines) = self.cells.get(&cell(p)) else {
            return p;
        };
        'segments: for &id in lines {
            let line = &self.lines[id];
            let brush = &self.brushes[line.brush];
            let mut cut = brush.cut;
            while let Some(i) = cut {
                let edge = &self.cuts[i];
                let [x, y] = edge.map.apply(p);
                if x < 0. || y < 0. || x > f64::from(edge.size[0]) || y > f64::from(edge.size[1]) {
                    continue 'segments;
                }
                cut = edge.parent;
            }
            // A round pen becomes an ellipse under a nonuniform resample.
            // Project in pen space, then allow one pixel in the fill's space.
            let [a, b, _, d, e, _] = brush.inverse.0;
            let local = |x: f64, y: f64| [a * x + b * y, d * x + e * y];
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
                best = distance;
                result = std::array::from_fn(|i| {
                    p[i] + (line.shifted[i] + t * (line.to[i] - line.shifted[i]) - at[i])
                });
            }
        }
        result
    }
}
