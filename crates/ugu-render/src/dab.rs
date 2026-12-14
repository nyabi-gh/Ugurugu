// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Airbrush and spray strokes: a dab at every sample, or a few particles
//! around it, each laid over what is there, so where they overlap they add
//! up. The shapes, sizes, alphas and particle positions are 2.2.13's
//! (`drawAirbrushDab`, `drawSprayDab`); the samples move with the stroke's
//! motion like a pen's.
//!
//! A stroke's dabs are painted here into a buffer of its own rather than
//! drawn as Vello paths, which costs about half (docs/rust/decisions.md M4-6):
//! a path has a fixed cost that a one-pixel particle never pays back, and
//! Vello makes a gradient table for every soft dab. Aliased pixels are those
//! whose centres the shape covers, as Qt paints them for 2.2.13.

use std::sync::Arc;

use crate::stroke::{self, Pen, Sample};
use crate::tip::Tip;
use ugu_core::motion::noise;
use ugu_core::store::{Asset, Brush, BrushEngine, Point, TipShape};

/// Samples of an airbrush or spray stroke, as in 2.2.13.
pub const MAX_DABS: usize = 50_000;
const MAX_PARTICLES: usize = 250_000;
/// Steps of the soft falloff, by squared distance from the middle.
const FALLOFF_STEPS: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dab {
    pub center: [f64; 2],
    pub diameter: f64,
    pub alpha: u8,
    /// An image tip's turn, in radians clockwise; 0 for other dabs.
    pub angle: f64,
}

/// How all the dabs of a stroke are drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Look {
    Solid {
        square: bool,
        antialias: bool,
    },
    /// Solid to `hardness` of the radius, then fading to nothing.
    Soft {
        hardness: f64,
    },
    /// The tip's coverage, its longer side the dab's diameter.
    Image(Arc<Tip>),
}

/// A document's stored images, by id.
pub type Assets = std::collections::HashMap<ugu_core::ops::AssetId, Asset>;

/// The image in `assets` that `brush`'s tip is, if it is one.
pub fn stored_tip<'a>(brush: &Brush, assets: &'a Assets) -> Option<&'a Asset> {
    brush.tip_image().and_then(|id| assets.get(&id))
}

/// Whether `brush`'s antialias setting changes how it draws: a line's
/// does, and a dab's when `look` draws it solid.
pub fn antialias_counts(brush: &Brush) -> bool {
    match brush.engine {
        BrushEngine::Line => true,
        BrushEngine::Airbrush => !matches!(brush.tip, TipShape::Image { .. }) && !drawn_soft(brush),
        BrushEngine::Spray | BrushEngine::Pixel => false,
    }
}

/// Whether an airbrush without an image tip is drawn soft.
fn drawn_soft(brush: &Brush) -> bool {
    brush.tip != TipShape::Square && brush.hardness < 0.995
}

/// How `brush`'s dabs are drawn; `tip` is the image its tip names, if it
/// names one.
pub fn look(brush: &Brush, tip: Option<&Asset>) -> Look {
    let square = brush.tip == TipShape::Square;
    if let TipShape::Image { asset, .. } = brush.tip
        && brush.engine == BrushEngine::Airbrush
    {
        return Look::Image(match tip {
            Some(image) => crate::tip::of(asset, image),
            None => {
                tracing::warn!("a brush tip is missing");
                Arc::new(Tip::empty())
            }
        });
    }
    match brush.engine {
        BrushEngine::Airbrush if drawn_soft(brush) => Look::Soft {
            hardness: f64::from(brush.hardness).clamp(0.0, 0.98),
        },
        BrushEngine::Spray => Look::Solid {
            square,
            antialias: false,
        },
        _ => Look::Solid {
            square,
            antialias: brush.antialias,
        },
    }
}

/// 2.2.13's `colorWithOpacity`: `alpha` scaled and rounded.
fn scaled(alpha: u8, factor: f64) -> u8 {
    (f64::from(alpha) * factor.clamp(0.0, 1.0)).round() as u8
}

/// A whole stroke's dabs on `frame` into `out`, for a stroke whose colour
/// has `alpha`, sampled as the renderer samples them.
pub fn stroke_dabs(points: &[Point], pen: &Pen, frame: u32, alpha: u8, out: &mut Vec<Dab>) {
    let samples =
        stroke::Resampler::at_most(points, pen.dab_spacing(frame), MAX_DABS, pen.brush.fade);
    dabs_into(&samples, pen, frame, alpha, out);
}

/// The dabs of `samples` on `frame` into `out`, for a stroke whose colour
/// has `alpha`. Dabs that would paint nothing, or a broken line hides, are
/// left out.
pub fn dabs_into(samples: &[Sample], pen: &Pen, frame: u32, alpha: u8, out: &mut Vec<Dab>) {
    out.clear();
    let shown = stroke::shown(samples, pen, frame);
    let range = 0..samples.len();
    let total_arc = samples.last().map_or(0.0, |s| s.arc);
    dabs_of_inner(
        samples,
        range,
        pen,
        frame,
        alpha,
        shown.as_deref(),
        Some(total_arc),
        out,
    );
}

/// The dabs of the samples in `range` added to `out`. A sample's dabs
/// depend on the samples on either side of it, which give its direction.
/// `shown` is `stroke::shown`'s for the samples so far.
pub fn dabs_of(
    samples: &[Sample],
    range: std::ops::Range<usize>,
    pen: &Pen,
    frame: u32,
    alpha: u8,
    shown: Option<&[bool]>,
    out: &mut Vec<Dab>,
) {
    dabs_of_inner(samples, range, pen, frame, alpha, shown, None, out);
}

#[allow(clippy::too_many_arguments)]
fn dabs_of_inner(
    samples: &[Sample],
    range: std::ops::Range<usize>,
    pen: &Pen,
    frame: u32,
    alpha: u8,
    shown: Option<&[bool]>,
    total_arc: Option<f64>,
    out: &mut Vec<Dab>,
) {
    let brush = &pen.brush;
    let base = pen.width_on(frame);
    let scale_at = |sample: &Sample| match total_arc {
        Some(total) => pen.size_scale_total(sample, total),
        None => pen.size_scale(sample),
    };
    let alpha_at = |pressure: f64| {
        let fade = stroke::pressure_scale(brush.opacity_dynamics, pressure);
        scaled(alpha, f64::from(brush.opacity * brush.flow) * fade)
    };
    let mut moved = stroke::Moved::new(samples, pen, frame);
    let mut center = |index: usize| moved.at(index);
    match brush.engine {
        BrushEngine::Airbrush => {
            let turn = |index: usize| match brush.tip {
                TipShape::Image { angle, follow, .. } => {
                    let along = if follow {
                        let [x, y] = stroke::tangent(samples, index);
                        y.atan2(x)
                    } else {
                        0.0
                    };
                    f64::from(angle).to_radians() + along
                }
                TipShape::Round | TipShape::Square => 0.0,
            };
            let range = range.filter(|&index| stroke::sample_shown(shown, index));
            out.extend(range.filter_map(|index| {
                let sample = &samples[index];
                let alpha = alpha_at(sample.pressure);
                (alpha > 0).then(|| Dab {
                    center: center(index),
                    diameter: (base * scale_at(sample)).max(0.5),
                    alpha,
                    angle: turn(index),
                })
            }));
        }
        BrushEngine::Spray => {
            let count = ((f64::from(brush.density) * 6.0).round() as usize).clamp(1, 24);
            let still = if brush.scatters_each_frame() {
                if pen.motion.motion().style == ugu_core::ops::MotionStyle::Classic
                    && pen.motion.motion().classic_poses.is_some()
                {
                    pen.motion.visibility_pose(frame)
                } else {
                    frame
                }
            } else {
                0
            };
            let scatter = f64::from(brush.scatter) * base * 0.5;
            let jitter = f64::from(brush.size_jitter) * 0.75;
            for index in range {
                let sample = &samples[index];
                let alpha = alpha_at(sample.pressure);
                if index * count >= MAX_PARTICLES {
                    return;
                }
                if alpha == 0 || !stroke::sample_shown(shown, index) {
                    continue;
                }
                let [x, y] = center(index);
                let size = base * f64::from(brush.particle_size) * scale_at(sample);
                let scatter = scatter * pen.fade_scale(sample.arc);
                for particle in 0..count {
                    let emitted = index * count + particle;
                    if emitted >= MAX_PARTICLES {
                        return;
                    }
                    let at = emitted as i64;
                    let angle =
                        noise::unit(pen.seed, still, at, 0x36d1_a53b) * std::f64::consts::TAU;
                    let radius = noise::unit(pen.seed, still, at, 0x9c8e_31d7).sqrt() * scatter;
                    let scale = 1.0 + noise::signed(pen.seed, still, at, 0xa24b_aed4) * jitter;
                    out.push(Dab {
                        center: [x + angle.cos() * radius, y + angle.sin() * radius],
                        diameter: (size * scale.max(0.1)).max(0.5),
                        alpha,
                        angle: 0.0,
                    });
                }
            }
        }
        BrushEngine::Line | BrushEngine::Pixel => {}
    }
}

/// Paints dabs over each other into a premultiplied RGBA buffer.
#[derive(Default)]
pub struct Painter {
    /// The soft falloff for `falloff_of`'s hardness: how much of the dab's
    /// alpha is left, out of 255, by squared distance.
    falloff: Vec<u8>,
    falloff_of: Option<u64>,
}

impl Painter {
    /// Paints `dabs`, given in the buffer's pixels, in `rgb` over what
    /// `buffer` holds; it is `width` pixels wide. A large buffer is shared
    /// out among up to `threads` threads by rows, each painting every dab
    /// in order over its own rows, so the pixels are the same on any count.
    pub fn paint(
        &mut self,
        buffer: &mut [u8],
        width: usize,
        dabs: &[Dab],
        look: &Look,
        rgb: [u8; 3],
        threads: usize,
    ) {
        let height = buffer.len() / 4 / width.max(1);
        if height == 0 {
            return;
        }
        if let Look::Soft { hardness } = *look {
            self.prepare(hardness);
        }
        let falloff = &self.falloff[..];
        // Thread start-up outweighs painting about this many pixels, as for
        // `compose::lay_lines`.
        let threads = if width * height > 65_536 { threads } else { 1 };
        let per_thread = height.div_ceil(threads.max(1));
        if per_thread >= height {
            return paint_band(buffer, width, 0..height, dabs, look, rgb, falloff);
        }
        std::thread::scope(|scope| {
            for (index, pixels) in buffer.chunks_mut(per_thread * width * 4).enumerate() {
                let rows = index * per_thread..index * per_thread + pixels.len() / 4 / width;
                scope.spawn(move || paint_band(pixels, width, rows, dabs, look, rgb, falloff));
            }
        });
    }

    /// 2.2.13's radial gradient: the full alpha to `hardness` of the radius,
    /// then linearly to none at the edge.
    fn prepare(&mut self, hardness: f64) {
        if self.falloff_of == Some(hardness.to_bits()) {
            return;
        }
        self.falloff_of = Some(hardness.to_bits());
        self.falloff.clear();
        self.falloff.extend((0..FALLOFF_STEPS).map(|step| {
            let t = ((step as f64 + 0.5) / FALLOFF_STEPS as f64).sqrt();
            let left = if t <= hardness {
                1.0
            } else {
                1.0 - (t - hardness) / (1.0 - hardness)
            };
            (left * 255.0).round() as u8
        }));
    }
}

/// `dabs` over `rows` of a buffer `width` pixels wide, of which `pixels`
/// holds those rows.
fn paint_band(
    pixels: &mut [u8],
    width: usize,
    rows: std::ops::Range<usize>,
    dabs: &[Dab],
    look: &Look,
    rgb: [u8; 3],
    falloff: &[u8],
) {
    let band = &mut Band {
        pixels,
        width,
        rows,
    };
    match look {
        Look::Solid {
            square: false,
            antialias: false,
        } => dabs.iter().for_each(|dab| round(band, dab, rgb)),
        Look::Solid {
            square: true,
            antialias: false,
        } => dabs.iter().for_each(|dab| square(band, dab, rgb)),
        Look::Solid {
            square: false,
            antialias: true,
        } => dabs.iter().for_each(|dab| smooth_round(band, dab, rgb)),
        Look::Solid {
            square: true,
            antialias: true,
        } => dabs.iter().for_each(|dab| smooth_square(band, dab, rgb)),
        Look::Soft { .. } => dabs.iter().for_each(|dab| soft(band, dab, rgb, falloff)),
        Look::Image(tip) if tip.size() == [0, 0] => {}
        Look::Image(tip) => dabs.iter().for_each(|dab| image(band, dab, rgb, tip)),
    }
}

/// Some rows of a buffer, painted in the whole buffer's coordinates.
struct Band<'a> {
    pixels: &'a mut [u8],
    width: usize,
    rows: std::ops::Range<usize>,
}

impl Band<'_> {
    /// The rows of `range` this band holds.
    fn within(&self, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
        let first = range.start.max(self.rows.start);
        first..range.end.min(self.rows.end).max(first)
    }

    fn row(&mut self, y: usize) -> &mut [u8] {
        let at = (y - self.rows.start) * self.width * 4;
        &mut self.pixels[at..at + self.width * 4]
    }
}

/// `a × b / 255`, rounded.
#[inline]
fn mul(a: u16, b: u16) -> u16 {
    let value = a * b + 128;
    (value + (value >> 8)) >> 8
}

/// `rgb` at `alpha`, premultiplied.
#[inline]
fn premultiplied([r, g, b]: [u8; 3], alpha: u16) -> [u16; 4] {
    [
        mul(r.into(), alpha),
        mul(g.into(), alpha),
        mul(b.into(), alpha),
        alpha,
    ]
}

/// `source` over every pixel of `run`, a byte at a time so that it
/// vectorises.
#[inline]
fn over_run(run: &mut [u8], source: [u16; 4]) {
    let left = 255 - source[3];
    let pattern: [u16; 16] = std::array::from_fn(|index| source[index & 3]);
    let (chunks, rest) = run.as_chunks_mut::<16>();
    for chunk in chunks {
        for (byte, add) in chunk.iter_mut().zip(pattern) {
            *byte = (add + mul((*byte).into(), left)) as u8;
        }
    }
    for (byte, add) in rest.iter_mut().zip(pattern) {
        *byte = (add + mul((*byte).into(), left)) as u8;
    }
}

/// `source` over one pixel.
#[inline]
fn over(pixel: &mut [u8], source: [u16; 4]) {
    let left = 255 - source[3];
    for (byte, add) in pixel.iter_mut().zip(source) {
        *byte = (add + mul((*byte).into(), left)) as u8;
    }
}

/// The rows from `top` to `bottom` that lie in `height`.
fn rows(top: f64, bottom: f64, height: usize) -> std::ops::Range<usize> {
    let first = top.floor().max(0.0) as usize;
    let last = bottom.ceil().clamp(0.0, height as f64) as usize;
    first..last.max(first)
}

/// The pixels whose centres are within `left..=right`, clamped to `width`.
fn centres(left: f64, right: f64, width: usize) -> std::ops::Range<usize> {
    let first = (left - 0.5).ceil().max(0.0);
    let last = ((right - 0.5).floor() + 1.0).min(width as f64);
    if last <= first {
        return 0..0;
    }
    first as usize..last as usize
}

fn round(band: &mut Band, dab: &Dab, rgb: [u8; 3]) {
    let width = band.width;
    let radius = dab.diameter * 0.5;
    let [x, y] = dab.center;
    let source = premultiplied(rgb, dab.alpha.into());
    for line in band.within(rows(y - radius, y + radius, band.rows.end)) {
        let dy = line as f64 + 0.5 - y;
        let reach = radius * radius - dy * dy;
        if reach < 0.0 {
            continue;
        }
        let half = reach.sqrt();
        let span = centres(x - half, x + half, width);
        over_run(&mut band.row(line)[span.start * 4..span.end * 4], source);
    }
}

fn square(band: &mut Band, dab: &Dab, rgb: [u8; 3]) {
    let half = dab.diameter * 0.5;
    let [x, y] = dab.center;
    let source = premultiplied(rgb, dab.alpha.into());
    let span = centres(x - half, x + half, band.width);
    for line in band.within(centres(y - half, y + half, band.rows.end)) {
        over_run(&mut band.row(line)[span.start * 4..span.end * 4], source);
    }
}

/// A round dab whose edge pixels are covered by how far inside it their
/// centres are, up to half a pixel either way.
fn smooth_round(band: &mut Band, dab: &Dab, rgb: [u8; 3]) {
    let width = band.width;
    let radius = dab.diameter * 0.5;
    let [x, y] = dab.center;
    let alpha = u16::from(dab.alpha);
    let full = premultiplied(rgb, alpha);
    // A dab under a pixel covers at most its own area.
    let most = (std::f64::consts::PI * radius * radius).min(1.0);
    let outer = radius + 0.5;
    let inner = radius - 0.5;
    for line in band.within(rows(y - outer, y + outer, band.rows.end)) {
        let dy = line as f64 + 0.5 - y;
        let reach = outer * outer - dy * dy;
        if reach <= 0.0 {
            continue;
        }
        let span = centres(x - reach.sqrt(), x + reach.sqrt(), width);
        let inside = if inner > 0.0 && inner * inner - dy * dy >= 0.0 && most >= 1.0 {
            let half = (inner * inner - dy * dy).sqrt();
            let inside = centres(x - half, x + half, width);
            if inside.is_empty() {
                span.start..span.start
            } else {
                inside
            }
        } else {
            span.start..span.start
        };
        let pixels = band.row(line);
        over_run(&mut pixels[inside.start * 4..inside.end * 4], full);
        for column in span.clone().filter(|column| !inside.contains(column)) {
            let dx = column as f64 + 0.5 - x;
            let covered = (outer - dx.hypot(dy)).clamp(0.0, most);
            let alpha = (f64::from(alpha) * covered).round() as u16;
            if alpha > 0 {
                over(
                    &mut pixels[column * 4..column * 4 + 4],
                    premultiplied(rgb, alpha),
                );
            }
        }
    }
}

/// How much of the pixel from `start` to `start + 1` lies within
/// `low..high`.
fn overlap(start: f64, low: f64, high: f64) -> f64 {
    ((start + 1.0).min(high) - start.max(low)).max(0.0)
}

/// A square dab whose edge pixels are covered by the area of them it covers.
fn smooth_square(band: &mut Band, dab: &Dab, rgb: [u8; 3]) {
    let half = dab.diameter * 0.5;
    let [x, y] = dab.center;
    let alpha = f64::from(dab.alpha);
    let [left, right, top, bottom] = [x - half, x + half, y - half, y + half];
    let columns = rows(left, right, band.width);
    for line in band.within(rows(top, bottom, band.rows.end)) {
        let tall = overlap(line as f64, top, bottom);
        let pixels = band.row(line);
        for column in columns.clone() {
            let covered = tall * overlap(column as f64, left, right);
            let alpha = (alpha * covered).round() as u16;
            if alpha > 0 {
                over(
                    &mut pixels[column * 4..column * 4 + 4],
                    premultiplied(rgb, alpha),
                );
            }
        }
    }
}

fn soft(band: &mut Band, dab: &Dab, rgb: [u8; 3], falloff: &[u8]) {
    let radius = dab.diameter * 0.5;
    let [x, y] = dab.center;
    let alpha = u16::from(dab.alpha);
    let step = FALLOFF_STEPS as f64 / (radius * radius);
    let columns = rows(x - radius, x + radius, band.width);
    for line in band.within(rows(y - radius, y + radius, band.rows.end)) {
        let dy = line as f64 + 0.5 - y;
        let dy2 = dy * dy;
        let pixels = band.row(line);
        for column in columns.clone() {
            let dx = column as f64 + 0.5 - x;
            let Some(&left) = falloff.get(((dx * dx + dy2) * step) as usize) else {
                continue;
            };
            let alpha = mul(alpha, left.into());
            if alpha > 0 {
                over(
                    &mut pixels[column * 4..column * 4 + 4],
                    premultiplied(rgb, alpha),
                );
            }
        }
    }
}

/// `tip` turned by the dab's angle, its longer side the dab's diameter,
/// each pixel covered by the tip at its centre, read between the two
/// halvings nearest a texel a pixel, and by how far inside the tip's edge
/// the centre is, up to half a pixel either way.
fn image(band: &mut Band, dab: &Dab, rgb: [u8; 3], tip: &Tip) {
    let [tip_width, tip_height] = tip.size().map(|edge| edge as f64);
    let scale = dab.diameter / tip_width.max(tip_height);
    let levels = tip.levels_for(scale as f32);
    let (sin, cos) = dab.angle.sin_cos();
    let [half_width, half_height] = [tip_width * scale * 0.5, tip_height * scale * 0.5];
    let reach_x = cos.abs() * half_width + sin.abs() * half_height + 0.5;
    let reach_y = sin.abs() * half_width + cos.abs() * half_height + 0.5;
    let [x, y] = dab.center;
    let alpha = f64::from(dab.alpha);
    let columns = rows(x - reach_x, x + reach_x, band.width);
    // Texels of the first level, from the tip's top left, at a pixel's
    // centre: turned back by the angle, then scaled.
    let to_tip = |dx: f64, dy: f64| {
        [
            (cos * dx + sin * dy) / scale + tip_width * 0.5,
            (cos * dy - sin * dx) / scale + tip_height * 0.5,
        ]
    };
    let edge = |at: f64, length: f64| (at.min(length - at) * scale + 0.5).clamp(0.0, 1.0);
    for line in band.within(rows(y - reach_y, y + reach_y, band.rows.end)) {
        let dy = line as f64 + 0.5 - y;
        let pixels = band.row(line);
        for column in columns.clone() {
            let [u, v] = to_tip(column as f64 + 0.5 - x, dy);
            let inside = edge(u, tip_width) * edge(v, tip_height);
            if inside == 0.0 {
                continue;
            }
            let covered = f64::from(tip.coverage([u as f32, v as f32], levels));
            let alpha = (alpha * inside * covered / 255.0).round() as u16;
            if alpha > 0 {
                over(
                    &mut pixels[column * 4..column * 4 + 4],
                    premultiplied(rgb, alpha),
                );
            }
        }
    }
}

/// Left, top, right, bottom of `dabs`; empty (inverted) without any.
pub fn bounds(dabs: &[Dab]) -> [f64; 4] {
    dabs.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[left, top, right, bottom], dab| {
            // A square's corner at most, and the half pixel an antialiased
            // edge covers.
            let reach = dab.diameter * std::f64::consts::FRAC_1_SQRT_2 + 0.5;
            let [x, y] = dab.center;
            [
                left.min(x - reach),
                top.min(y - reach),
                right.max(x + reach),
                bottom.max(y + reach),
            ]
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::brush::find;

    #[test]
    fn antialias_counts_where_a_dab_is_drawn_solid_with_it() {
        let (id, asset) = crate::tip::tests::sample_asset();
        for preset in ugu_core::brush::BRUSHES
            .iter()
            .chain(&ugu_core::brush::ERASERS)
        {
            let mut brush = preset.brush;
            for image in [false, true] {
                if image {
                    if brush.engine != BrushEngine::Airbrush {
                        continue;
                    }
                    brush.tip = TipShape::Image {
                        asset: id,
                        angle: 0.0,
                        follow: false,
                    };
                }
                let solid = match brush.engine {
                    BrushEngine::Line => true,
                    BrushEngine::Pixel => false,
                    _ => {
                        matches!(
                            look(&brush, Some(&asset)),
                            Look::Solid {
                                antialias: true,
                                ..
                            }
                        ) || matches!(
                            look(
                                &Brush {
                                    antialias: true,
                                    ..brush
                                },
                                Some(&asset)
                            ),
                            Look::Solid {
                                antialias: true,
                                ..
                            }
                        )
                    }
                };
                assert_eq!(
                    antialias_counts(&brush),
                    solid,
                    "{} image {image}",
                    preset.id.key()
                );
            }
        }
    }
    use ugu_core::motion::Mover;
    use ugu_core::ops::Motion;
    use ugu_core::store::Point as Input;

    fn pen(preset: &str, wobble: f64) -> Pen {
        let preset = find(preset).unwrap();
        Pen {
            width: preset.size,
            brush: preset.brush,
            seed: 0x1234_5678_9abc_def0,
            wobble,
            motion: Mover::new(Motion::DEFAULT, 30),
            closes: true,
        }
    }

    fn line() -> Vec<Input> {
        [(24.0, 48.0, 0.45), (104.0, 48.0, 1.0)]
            .map(|(x, y, pressure)| Input { x, y, pressure })
            .to_vec()
    }

    fn dabs(pen: &Pen, frame: u32) -> Vec<Dab> {
        let samples = stroke::Resampler::at_most(&line(), pen.dab_spacing(frame), MAX_DABS, 0.0);
        let mut out = Vec::new();
        dabs_into(&samples, pen, frame, 255, &mut out);
        out
    }

    #[test]
    fn airbrush_dabs_follow_2_2_13() {
        let pen = pen("soft-airbrush", 0.0);
        let dabs = dabs(&pen, 0);
        // 64 × 0.09 = 5.76 apart over 80 pixels, and the last point.
        assert_eq!(dabs.len(), 15);
        // Pressure 0.45: 64 × (0.85 + 0.45 × 0.15); alpha 255 × 0.9 × 0.11 ×
        // (0.25 + 0.45 × 0.75).
        assert!((dabs[0].diameter - 58.72).abs() < 1e-4);
        assert_eq!(dabs[0].alpha, 15);
        assert_eq!(dabs.last().unwrap().alpha, 25);
        assert_eq!(look(&pen.brush, None), Look::Soft { hardness: 0.0 });
    }

    #[test]
    fn spray_particles_stay_put_unless_animated() {
        let still = pen("pixel-spray", 0.0);
        assert!(dabs(&still, 0) == dabs(&still, 1));
        let animated = pen("wobble-spray", 0.0);
        assert!(dabs(&animated, 0) != dabs(&animated, 1));
        let mut no_motion = animated;
        no_motion.brush.wobble_scale = 0.0;
        assert!(dabs(&no_motion, 0) == dabs(&no_motion, 1));
        // round(1.2 × 6) particles per sample.
        assert_eq!(dabs(&animated, 0).len() % 7, 0);
    }

    /// `dab` alone on a clear buffer of `size`.
    fn painted(dab: Dab, look: Look, size: usize) -> Vec<u8> {
        let mut buffer = vec![0; size * size * 4];
        Painter::default().paint(&mut buffer, size, &[dab], &look, [255, 255, 255], 1);
        buffer
    }

    fn alphas(buffer: &[u8]) -> Vec<u8> {
        buffer.chunks(4).map(|pixel| pixel[3]).collect()
    }

    #[test]
    fn aliased_dabs_paint_the_pixels_whose_centres_they_cover() {
        let dab = Dab {
            center: [9.3, 8.6],
            diameter: 11.0,
            alpha: 200,
            angle: 0.0,
        };
        for square in [false, true] {
            let look = Look::Solid {
                square,
                antialias: false,
            };
            let buffer = painted(dab, look, 20);
            for (index, alpha) in alphas(&buffer).into_iter().enumerate() {
                let [dx, dy] = [
                    (index % 20) as f64 + 0.5 - 9.3,
                    (index / 20) as f64 + 0.5 - 8.6,
                ];
                let inside = if square {
                    dx.abs() <= 5.5 && dy.abs() <= 5.5
                } else {
                    dx.hypot(dy) <= 5.5
                };
                assert_eq!(alpha, if inside { 200 } else { 0 }, "{index} {square}");
            }
        }
    }

    #[test]
    fn antialiased_dabs_cover_about_their_area() {
        for (square, area) in [(false, std::f64::consts::PI * 30.25), (true, 121.0)] {
            let dab = Dab {
                center: [10.25, 9.7],
                diameter: 11.0,
                alpha: 255,
                angle: 0.0,
            };
            let look = Look::Solid {
                square,
                antialias: true,
            };
            let alphas = alphas(&painted(dab, look, 22));
            let covered: f64 = alphas.iter().map(|&alpha| f64::from(alpha) / 255.0).sum();
            assert!(
                (covered - area).abs() < area * 0.01,
                "{square} {covered} {area}"
            );
            assert!(alphas.iter().any(|&alpha| alpha > 0 && alpha < 255));
        }
    }

    #[test]
    fn a_soft_dab_keeps_its_alpha_to_the_hardness_then_fades() {
        let dab = Dab {
            center: [16.0, 16.0],
            diameter: 30.0,
            alpha: 240,
            angle: 0.0,
        };
        let alphas = alphas(&painted(dab, Look::Soft { hardness: 0.4 }, 32));
        let row: Vec<u8> = alphas[16 * 32 + 16..16 * 32 + 32].to_vec();
        // Pixel centres 0.5 to 5.5 from the middle are within 0.4 × 15.
        assert!(row[..6].iter().all(|&alpha| alpha == 240), "{row:?}");
        assert!(
            row[6..].windows(2).all(|pair| pair[0] >= pair[1]),
            "{row:?}"
        );
        // Past the hardness, what is left falls linearly to the edge.
        let t = 11.5f64.hypot(0.5) / 15.0;
        let expected = (240.0 * (1.0 - (t - 0.4) / 0.6)).round() as u8;
        assert!(row[11].abs_diff(expected) <= 2, "{row:?} {expected}");
        assert_eq!(row[15], 0);
        assert_eq!(alphas[0], 0);
    }

    #[test]
    fn overlapping_dabs_add_up_like_source_over() {
        let dab = Dab {
            center: [4.0, 4.0],
            diameter: 6.0,
            alpha: 128,
            angle: 0.0,
        };
        let look = Look::Solid {
            square: false,
            antialias: false,
        };
        let mut buffer = vec![0; 8 * 8 * 4];
        Painter::default().paint(&mut buffer, 8, &[dab, dab], &look, [255, 0, 0], 1);
        // 128 + 128 × 127 / 255.
        assert_eq!(
            &buffer[(4 * 8 + 4) * 4..(4 * 8 + 4) * 4 + 4],
            [192, 0, 0, 192]
        );
    }

    #[test]
    fn dabs_shared_out_by_rows_paint_the_same_bytes() {
        // Uneven sizes and centres across the band edges, wider than the
        // buffer at its corners.
        let dabs: Vec<Dab> = (0..60)
            .map(|index| {
                let t = f64::from(index);
                Dab {
                    center: [(t * 37.3) % 420.0 - 10.0, (t * 53.7) % 340.0 - 10.0],
                    diameter: 4.0 + (t * 17.1) % 150.0,
                    alpha: (40 + index * 3) as u8,
                    angle: t * 0.7,
                }
            })
            .collect();
        let looks = [
            Look::Solid {
                square: false,
                antialias: false,
            },
            Look::Solid {
                square: true,
                antialias: false,
            },
            Look::Solid {
                square: false,
                antialias: true,
            },
            Look::Solid {
                square: true,
                antialias: true,
            },
            Look::Soft { hardness: 0.3 },
            Look::Image(Arc::new(Tip::new(
                [37, 23],
                (0..37 * 23).map(|index| (index * 7 % 256) as u8).collect(),
            ))),
        ];
        let [width, height] = [400, 320];
        for look in looks {
            let paint = |threads| {
                let mut buffer = vec![0; width * height * 4];
                Painter::default().paint(&mut buffer, width, &dabs, &look, [200, 90, 30], threads);
                buffer
            };
            let one = paint(1);
            assert!(one.iter().any(|&byte| byte > 0));
            for threads in [3, 8] {
                assert!(paint(threads) == one, "{look:?} on {threads} threads");
            }
        }
    }

    /// A tip `size` wide and tall, solid throughout.
    fn solid_tip(size: [usize; 2]) -> Look {
        Look::Image(Arc::new(Tip::new(size, vec![255; size[0] * size[1]])))
    }

    #[test]
    fn an_image_dab_covers_its_tip_s_area_its_longer_side_the_diameter() {
        let look = solid_tip([4, 2]);
        for (angle, area) in [(0.0, 20.0 * 10.0), (0.6, 20.0 * 10.0)] {
            let dab = Dab {
                center: [16.3, 15.8],
                diameter: 20.0,
                alpha: 255,
                angle,
            };
            let alphas = alphas(&painted(dab, look.clone(), 32));
            let covered: f64 = alphas.iter().map(|&alpha| f64::from(alpha) / 255.0).sum();
            assert!((covered - area).abs() < area * 0.01, "{angle} {covered}");
        }
        // Turned a quarter, it is tall: column 16 is covered from top to
        // bottom and row 15 only near the middle.
        let upright = Dab {
            center: [16.0, 16.0],
            diameter: 20.0,
            alpha: 255,
            angle: std::f64::consts::FRAC_PI_2,
        };
        let alphas = alphas(&painted(upright, look, 32));
        assert_eq!(alphas[7 * 32 + 16], 255);
        assert_eq!(alphas[24 * 32 + 16], 255);
        assert_eq!(alphas[16 * 32 + 22], 0);
    }

    #[test]
    fn an_image_dab_much_smaller_than_its_tip_reads_a_halving() {
        // A checkerboard of single texels reads as half covered at any size
        // well under the tip's, not as whichever texel a centre falls on.
        let size = 64;
        let alpha = (0..size * size)
            .map(|index| {
                if (index % size + index / size) % 2 == 0 {
                    255
                } else {
                    0
                }
            })
            .collect();
        let look = Look::Image(Arc::new(Tip::new([size, size], alpha)));
        let dab = Dab {
            center: [8.0, 8.0],
            diameter: 9.7,
            alpha: 255,
            angle: 0.3,
        };
        let alphas = alphas(&painted(dab, look, 16));
        assert!(
            alphas[8 * 16 + 8].abs_diff(128) <= 2,
            "{}",
            alphas[8 * 16 + 8]
        );
    }

    #[test]
    fn image_dabs_turn_with_the_stroke_when_they_follow_it() {
        let mut pen = pen("soft-airbrush", 0.0);
        pen.brush.tip = TipShape::Image {
            asset: ugu_core::ops::AssetId([1; 32]),
            angle: 90.0,
            follow: true,
        };
        let down: Vec<Input> = [(10.0, 10.0), (10.0, 90.0)]
            .map(|(x, y)| Input {
                x,
                y,
                pressure: 1.0,
            })
            .to_vec();
        let samples = stroke::Resampler::at_most(&down, pen.dab_spacing(0), MAX_DABS, 0.0);
        let mut out = Vec::new();
        dabs_into(&samples, &pen, 0, 255, &mut out);
        // Going down is a quarter turn clockwise, and the tip's own another.
        assert!(
            out.iter()
                .all(|dab| (dab.angle - std::f64::consts::PI).abs() < 1e-9)
        );
        pen.brush.tip = TipShape::Image {
            asset: ugu_core::ops::AssetId([1; 32]),
            angle: 90.0,
            follow: false,
        };
        dabs_into(&samples, &pen, 0, 255, &mut out);
        assert!(
            out.iter()
                .all(|dab| (dab.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-9)
        );
    }

    #[test]
    fn a_turned_image_dab_stays_within_the_stroke_s_bounds() {
        for angle in [0.0, 30.0, 45.0, 90.0, 135.0] {
            let mut pen = pen("soft-airbrush", 0.0);
            pen.brush.tip = TipShape::Image {
                asset: ugu_core::ops::AssetId([1; 32]),
                angle,
                follow: false,
            };
            let [left, top, right, bottom] = bounds(&dabs(&pen, 0));
            let [x0, y0, x1, y1] = stroke::bounds(&line(), &pen);
            assert!(
                x0 <= left && y0 <= top && right <= x1 && bottom <= y1,
                "{angle}°: dabs {:?} outside the stroke's {:?}",
                [left, top, right, bottom],
                [x0, y0, x1, y1]
            );
        }
    }

    #[test]
    fn animated_spray_holds_each_classic_shape() {
        let mut spray = pen("rough-spray", 1.6);
        spray.brush.animated_jitter = true;
        spray.brush.wobble_scale = 1.0;
        spray.motion = Mover::new(
            Motion {
                classic_poses: Some(4),
                ..Motion::DEFAULT
            },
            12,
        );
        assert_eq!(dabs(&spray, 0), dabs(&spray, 2));
        assert_ne!(dabs(&spray, 2), dabs(&spray, 3));
    }

    #[test]
    fn particles_land_within_the_scatter() {
        let pen = pen("rough-spray", 0.0);
        let reach = f64::from(pen.width) * 1.1 * 0.5;
        let samples = stroke::Resampler::at_most(&line(), pen.dab_spacing(0), MAX_DABS, 0.0);
        let dabs = dabs(&pen, 0);
        for (index, dab) in dabs.iter().enumerate() {
            let [x, y] = samples[index / 6].position;
            let away = (dab.center[0] - x).hypot(dab.center[1] - y);
            assert!(away <= reach + 1e-9, "{away}");
        }
    }

    #[test]
    fn a_fading_spray_narrows_its_spread_and_its_particles() {
        let mut faded = pen("rough-spray", 0.0);
        faded.brush.fade = 80.0;
        let samples = stroke::Resampler::at_most(&line(), faded.dab_spacing(0), MAX_DABS, 80.0);
        let mut out = Vec::new();
        dabs_into(&samples, &faded, 0, 255, &mut out);
        let of = |range: std::ops::Range<f64>| {
            let dabs: Vec<&Dab> = out
                .iter()
                .filter(|dab| range.contains(&dab.center[0]))
                .collect();
            let spread = dabs
                .iter()
                .map(|dab| (dab.center[1] - 48.0).abs())
                .fold(0.0, f64::max);
            let size = dabs.iter().map(|dab| dab.diameter).sum::<f64>() / dabs.len() as f64;
            (spread, size)
        };
        let (start_spread, start_size) = of(24.0..44.0);
        let (end_spread, end_size) = of(84.0..104.0);
        assert!(
            end_spread < start_spread * 0.5,
            "{end_spread} {start_spread}"
        );
        assert!(end_size < start_size * 0.5, "{end_size} {start_size}");
    }
}
