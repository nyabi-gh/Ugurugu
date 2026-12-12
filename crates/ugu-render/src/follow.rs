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
            self.lines(doc, &ops[..index], Affine::IDENTITY, &mut field);
        } else {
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
                    self.lines(doc, &ops[..index], Affine::IDENTITY, &mut field);
                } else {
                    let source = Ink {
                        paint,
                        wobble: paint.wobble.unwrap_or(doc.wobble),
                        ..*self
                    };
                    source.lines(doc, &paint.ops, transform.then(to_local), &mut field);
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

    fn lines(&self, doc: &Document, ops: &[Op], transform: Affine, field: &mut Field) {
        for op in ops {
            match op {
                Op::Paint { stroke, clip } => {
                    let Some(line) = doc.store.strokes.get(stroke) else {
                        continue;
                    };
                    if line.brush.engine != BrushEngine::Line || line.color.0[3] == 0 {
                        continue;
                    }
                    let pen = Pen::new(line, self.wobble, doc.frames);
                    let samples = self.samples(line, &pen);
                    let mut moved = stroke::Moved::new(&samples, &pen, self.frame);
                    let clip = clip.and_then(|id| doc.store.masks.get(&id));
                    let mut previous = None;
                    for (i, sample) in samples.iter().enumerate() {
                        let [x, y] = sample.position;
                        let displaced = moved.at(i);
                        if clip.is_some_and(|cut| !cut.contains(x.floor() as i32, y.floor() as i32))
                        {
                            previous = None;
                            continue;
                        }
                        let p = transform.apply(sample.position);
                        let to = transform.apply(displaced);
                        if let Some((start, shifted)) = previous {
                            field.add(Segment {
                                start,
                                end: p,
                                shifted,
                                to,
                                radius: f64::from(line.width) * 0.5 + 1.0,
                            });
                        }
                        previous = Some((p, to));
                    }
                }
                Op::Isolated(section) => {
                    let inner = Ink {
                        wobble: section.wobble.unwrap_or(doc.wobble),
                        ..*self
                    };
                    inner.lines(doc, &section.ops, transform, field);
                }
                _ => {}
            }
        }
    }
}

struct Segment {
    start: Point,
    end: Point,
    shifted: Point,
    to: Point,
    radius: f64,
}

#[derive(Default)]
struct Field {
    cells: HashMap<[i32; 2], Vec<usize>>,
    lines: Vec<Segment>,
    moving: bool,
}

fn cell(p: Point) -> [i32; 2] {
    p.map(|v| (v / 16.0).floor() as i32)
}

impl Field {
    fn add(&mut self, line: Segment) {
        let [x0, y0] = cell(std::array::from_fn(|i| {
            line.start[i].min(line.end[i]) - line.radius
        }));
        let [x1, y1] = cell(std::array::from_fn(|i| {
            line.start[i].max(line.end[i]) + line.radius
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
        for &id in lines {
            let line = &self.lines[id];
            let [dx, dy] = [line.end[0] - line.start[0], line.end[1] - line.start[1]];
            let length = dx * dx + dy * dy;
            if length == 0.0 {
                continue;
            }
            let t = (((p[0] - line.start[0]) * dx + (p[1] - line.start[1]) * dy) / length)
                .clamp(0.0, 1.0);
            let at = [line.start[0] + t * dx, line.start[1] + t * dy];
            let distance = (p[0] - at[0]).powi(2) + (p[1] - at[1]).powi(2);
            if distance <= line.radius * line.radius && distance < best {
                best = distance;
                result = std::array::from_fn(|i| {
                    p[i] + (line.shifted[i] + t * (line.to[i] - line.shifted[i]) - at[i])
                });
            }
        }
        result
    }
}
