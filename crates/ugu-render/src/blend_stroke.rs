// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Deterministic CPU evaluation of [`ugu_core::ops::Op::Blend`] (Mix, Blur,
//! Smear) over premultiplied RGBA8 surfaces along a wobbled stroke path.

use ugu_core::ops::{BlendBrushMode, Wobble};
use ugu_core::store::{Mask, Point, Stroke};
use vello_cpu::Pixmap;

use crate::raster::PixelRect;
use crate::stroke::{self, Pen, Sample};
use crate::tile::{Pixel, TiledSurface};

fn lerp_u8(a: u8, b: u8, w: u32) -> u8 {
    // w in 0..=256
    ((u32::from(a) * (256 - w) + u32::from(b) * w + 128) >> 8) as u8
}

fn unpremul(px: Pixel) -> [f64; 3] {
    let a = f64::from(px[3]);
    if a == 0.0 {
        return [0.0; 3];
    }
    let inv = 255.0 / a;
    [
        (f64::from(px[0]) * inv).min(255.0),
        (f64::from(px[1]) * inv).min(255.0),
        (f64::from(px[2]) * inv).min(255.0),
    ]
}

fn lerp_alpha_locked(dst: &mut Pixel, target_straight: [f64; 3], w: u32) {
    let orig_a = dst[3];
    if orig_a == 0 || w == 0 {
        return;
    }
    let cur = unpremul(*dst);
    let wf = f64::from(w) / 256.0;
    let scale = f64::from(orig_a) / 255.0;
    for c in 0..3 {
        let straight = cur[c] * (1.0 - wf) + target_straight[c] * wf;
        dst[c] = (straight * scale).round().clamp(0.0, f64::from(orig_a)) as u8;
    }
    dst[3] = orig_a;
}

/// Soft radial falloff weight in `0..=256` at distance^2 `d2` inside `r2`.
fn falloff(d2: f64, r2: f64, hardness: f64) -> u32 {
    if r2 <= 0.0 || d2 >= r2 {
        return 0;
    }
    let dist = (d2 / r2).sqrt();
    let hard = hardness.clamp(0.0, 0.999);
    let t = if dist <= hard {
        1.0
    } else {
        let u = (dist - hard) / (1.0 - hard);
        // Smoothstep falloff for natural brush blending.
        let inv = (1.0 - u).clamp(0.0, 1.0);
        inv * inv * (3.0 - 2.0 * inv)
    };
    (t * 256.0).round().clamp(0.0, 256.0) as u32
}

/// Conservative document-space bounds reached by a blend stroke, including the
/// minimum 0.75px dab radius and integer pixel rounding used by `apply_on_pixmap`.
pub fn bounds(points: &[Point], pen: &Pen) -> [f64; 4] {
    let [left, top, right, bottom] = stroke::bounds(points, pen);
    if !left.is_finite() {
        return [left, top, right, bottom];
    }
    let pad = (0.75 - pen.reach()).max(0.0) + 2.0;
    [left - pad, top - pad, right + pad, bottom + pad]
}

struct BlendParams<'a> {
    origin: [u32; 2],
    shrink: u32,
    clip: Option<&'a Mask>,
    alpha_locked: bool,
    mode: BlendBrushMode,
    strength: f64,
    stretch: f64,
    hardness: f64,
    opacity_dynamics: f32,
}

#[derive(Default)]
struct BlendState {
    carried: Option<[f64; 4]>,
    prev_center_doc: Option<[f64; 2]>,
    scratch: Vec<Pixel>,
    columns: Vec<[u32; 4]>,
    weights: Vec<u16>,
}

impl BlendState {
    fn reset(&mut self) {
        self.carried = None;
        self.prev_center_doc = None;
        self.scratch.clear();
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_dab(
        &mut self,
        pixels: &mut [Pixel],
        [width, height]: [usize; 2],
        stride: usize,
        params: &BlendParams<'_>,
        sample: &Sample,
        center_doc: [f64; 2],
        base_width: f64,
        pen: &Pen,
    ) -> Option<PixelRect> {
        let shrink_u = params.shrink.max(1);
        let shrink_f = f64::from(shrink_u);
        let ox = f64::from(params.origin[0]);
        let oy = f64::from(params.origin[1]);
        let cx = center_doc[0] / shrink_f - ox;
        let cy = center_doc[1] / shrink_f - oy;
        let radius = ((base_width * pen.size_scale(sample) * 0.5) / shrink_f).max(0.75);
        let r_ceil = radius.ceil() as isize;
        let x0 = (cx.floor() as isize - r_ceil).max(0) as usize;
        let y0 = (cy.floor() as isize - r_ceil).max(0) as usize;
        let x1 = ((cx.ceil() as isize + r_ceil).min(width as isize)).max(0) as usize;
        let y1 = ((cy.ceil() as isize + r_ceil).min(height as isize)).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            self.prev_center_doc = Some(center_doc);
            return None;
        }
        let r2 = radius * radius;
        let p_strength = (params.strength
            * stroke::pressure_scale(params.opacity_dynamics, sample.pressure))
        .clamp(0.0, 1.0);
        let in_clip = |px: usize, py: usize| -> bool {
            let Some(mask) = params.clip else {
                return true;
            };
            let doc_x = ((params.origin[0] + px as u32) * shrink_u) as i32;
            let doc_y = ((params.origin[1] + py as u32) * shrink_u) as i32;
            mask.contains(doc_x, doc_y)
        };

        match params.mode {
            BlendBrushMode::Mix => {
                // Each term is an integer <= 255 * 256. Even the largest
                // canvas sums exactly before conversion to the original f64 ratio.
                let mut sum = [0u64; 4];
                let mut w_total = 0u64;
                self.weights.clear();
                self.weights.reserve((x1 - x0) * (y1 - y0));
                for y in y0..y1 {
                    let dy = (y as f64 + 0.5) - cy;
                    for x in x0..x1 {
                        let dx = (x as f64 + 0.5) - cx;
                        let w = falloff(dx * dx + dy * dy, r2, params.hardness);
                        self.weights.push(w as u16);
                        if w == 0 {
                            continue;
                        }
                        let wf = u64::from(w);
                        let px = pixels[y * stride + x];
                        for c in 0..4 {
                            sum[c] += u64::from(px[c]) * wf;
                        }
                        w_total += wf;
                    }
                }
                let sum = sum.map(|v| v as f64);
                let w_total = w_total as f64;
                let weights = &self.weights;
                if params.alpha_locked {
                    if sum[3] > 0.0 {
                        let sampled = [
                            (sum[0] / sum[3] * 255.0).clamp(0.0, 255.0),
                            (sum[1] / sum[3] * 255.0).clamp(0.0, 255.0),
                            (sum[2] / sum[3] * 255.0).clamp(0.0, 255.0),
                            255.0,
                        ];
                        let carry = match self.carried {
                            Some(prev) => {
                                let keep = params.stretch * 0.92;
                                std::array::from_fn(|c| prev[c] * keep + sampled[c] * (1.0 - keep))
                            }
                            None => sampled,
                        };
                        self.carried = Some(carry);
                    }
                    if let Some(carry) = self.carried {
                        let target = [carry[0], carry[1], carry[2]];
                        for y in y0..y1 {
                            for x in x0..x1 {
                                if !in_clip(x, y) {
                                    continue;
                                }
                                let fw = u32::from(weights[(y - y0) * (x1 - x0) + x - x0]);
                                if fw == 0 {
                                    continue;
                                }
                                let w = ((f64::from(fw) * p_strength).round() as u32).min(256);
                                lerp_alpha_locked(&mut pixels[y * stride + x], target, w);
                            }
                        }
                    }
                } else if w_total > 0.0 {
                    let sampled = sum.map(|v| v / w_total);
                    let carry = match self.carried {
                        Some(prev) => {
                            let keep = params.stretch * 0.92;
                            std::array::from_fn(|c| prev[c] * keep + sampled[c] * (1.0 - keep))
                        }
                        None => sampled,
                    };
                    self.carried = Some(carry);
                    let mix_px = carry.map(|v| v.round().clamp(0.0, 255.0) as u8);
                    for y in y0..y1 {
                        for x in x0..x1 {
                            if !in_clip(x, y) {
                                continue;
                            }
                            let fw = u32::from(weights[(y - y0) * (x1 - x0) + x - x0]);
                            if fw == 0 {
                                continue;
                            }
                            let w = ((f64::from(fw) * p_strength).round() as u32).min(256);
                            let dst = &mut pixels[y * stride + x];
                            for c in 0..4 {
                                dst[c] = lerp_u8(dst[c], mix_px[c], w);
                            }
                        }
                    }
                }
            }
            BlendBrushMode::Blur => {
                let bw = x1 - x0;
                let bh = y1 - y0;
                self.scratch.clear();
                self.scratch.resize(bw * bh, [0; 4]);
                for y in y0..y1 {
                    let src_row = &pixels[y * stride + x0..y * stride + x1];
                    self.scratch[(y - y0) * bw..(y - y0 + 1) * bw].copy_from_slice(src_row);
                }
                // Slide the box over the unmodified dab, repeating edge pixels.
                // Keep both passes unrounded so the final division is unchanged.
                let kr = (radius * 0.35).round().clamp(1.0, 6.0) as usize;
                let count = ((2 * kr + 1) * (2 * kr + 1)) as u32;
                let columns = &mut self.columns;
                columns.clear();
                columns.resize(bw, [0; 4]);
                for row in 0..=2 * kr {
                    let start = row.saturating_sub(kr).min(bh - 1) * bw;
                    for (col, px) in columns.iter_mut().zip(&self.scratch[start..start + bw]) {
                        for c in 0..4 {
                            col[c] += u32::from(px[c]);
                        }
                    }
                }
                for y in y0..y1 {
                    let ly = y - y0;
                    if ly > 0 {
                        let remove = ly.saturating_sub(kr + 1) * bw;
                        let add = (ly + kr).min(bh - 1) * bw;
                        for (x, col) in columns.iter_mut().enumerate() {
                            let old = self.scratch[remove + x];
                            let new = self.scratch[add + x];
                            for c in 0..4 {
                                col[c] = col[c] + u32::from(new[c]) - u32::from(old[c]);
                            }
                        }
                    }
                    let mut acc = [0u32; 4];
                    for i in 0..=2 * kr {
                        let col = columns[i.saturating_sub(kr).min(bw - 1)];
                        for c in 0..4 {
                            acc[c] += col[c];
                        }
                    }
                    let dy = (y as f64 + 0.5) - cy;
                    for x in x0..x1 {
                        let lx = x - x0;
                        if lx > 0 {
                            let old = columns[lx.saturating_sub(kr + 1)];
                            let new = columns[(lx + kr).min(bw - 1)];
                            for c in 0..4 {
                                acc[c] = acc[c] + new[c] - old[c];
                            }
                        }
                        if !in_clip(x, y) {
                            continue;
                        }
                        let dx = (x as f64 + 0.5) - cx;
                        let fw = falloff(dx * dx + dy * dy, r2, params.hardness);
                        if fw == 0 {
                            continue;
                        }
                        let dst = &mut pixels[y * stride + x];
                        if params.alpha_locked && dst[3] == 0 {
                            continue;
                        }
                        let w = ((f64::from(fw) * p_strength).round() as u32).min(256);
                        if params.alpha_locked {
                            if acc[3] > 0 {
                                let inv_a = 255.0 / f64::from(acc[3]);
                                let target = [
                                    (f64::from(acc[0]) * inv_a).min(255.0),
                                    (f64::from(acc[1]) * inv_a).min(255.0),
                                    (f64::from(acc[2]) * inv_a).min(255.0),
                                ];
                                lerp_alpha_locked(dst, target, w);
                            }
                        } else {
                            let blurred = acc.map(|v| ((v + count / 2) / count) as u8);
                            for c in 0..4 {
                                dst[c] = lerp_u8(dst[c], blurred[c], w);
                            }
                        }
                    }
                }
            }
            BlendBrushMode::Smear => {
                if let Some([px_doc, py_doc]) = self.prev_center_doc {
                    let shift_x = (center_doc[0] - px_doc) / shrink_f;
                    let shift_y = (center_doc[1] - py_doc) / shrink_f;
                    let bw = x1 - x0;
                    let bh = y1 - y0;
                    self.scratch.clear();
                    self.scratch.resize(bw * bh, [0; 4]);
                    let smear_w = p_strength * (0.25 + 0.75 * params.stretch);
                    for y in y0..y1 {
                        let dy = (y as f64 + 0.5) - cy;
                        for x in x0..x1 {
                            let cur = pixels[y * stride + x];
                            let out = &mut self.scratch[(y - y0) * bw + (x - x0)];
                            *out = cur;
                            if !in_clip(x, y) || (params.alpha_locked && cur[3] == 0) {
                                continue;
                            }
                            let dx = (x as f64 + 0.5) - cx;
                            let fw = falloff(dx * dx + dy * dy, r2, params.hardness);
                            if fw == 0 {
                                continue;
                            }
                            let sx = (x as f64 - shift_x).round() as isize;
                            let sy = (y as f64 - shift_y).round() as isize;
                            if sx < 0 || sy < 0 || sx >= width as isize || sy >= height as isize {
                                continue;
                            }
                            let sampled = pixels[sy as usize * stride + sx as usize];
                            let w = ((f64::from(fw) * smear_w).round() as u32).min(256);
                            if params.alpha_locked {
                                if sampled[3] == 0 {
                                    continue;
                                }
                                let w_eff = ((w * u32::from(sampled[3]) + 127) / 255).min(256);
                                lerp_alpha_locked(out, unpremul(sampled), w_eff);
                            } else {
                                for c in 0..4 {
                                    out[c] = lerp_u8(cur[c], sampled[c], w);
                                }
                            }
                        }
                    }
                    for y in y0..y1 {
                        let dst_row = &mut pixels[y * stride + x0..y * stride + x1];
                        dst_row.copy_from_slice(&self.scratch[(y - y0) * bw..(y - y0 + 1) * bw]);
                    }
                }
            }
        }
        self.prev_center_doc = Some(center_doc);
        Some([x0 as u32, y0 as u32, x1 as u32, y1 as u32])
    }
}

/// Applies a blend stroke in place on `pixmap`, whose `(0, 0)` lies at `origin`
/// in scaled pixels (`1/shrink` of document coordinates).
#[allow(clippy::too_many_arguments)]
pub fn apply_on_pixmap(
    pixmap: &mut Pixmap,
    origin: [u32; 2],
    shrink: u32,
    stroke: &Stroke,
    pen: &Pen,
    frame: u32,
    clip: Option<&Mask>,
    alpha_locked: bool,
    mode: BlendBrushMode,
    strength: f32,
    stretch: f32,
) {
    let size = [pixmap.width(), pixmap.height()].map(usize::from);
    let pixels = pixmap.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    let target = BlendTarget {
        pixels,
        size,
        stride: size[0],
        origin,
        shrink,
    };
    apply_on_region(
        target,
        &stroke.points,
        pen,
        frame,
        clip,
        alpha_locked,
        (mode, strength, stretch),
        |_| {},
    );
}

pub(crate) struct BlendTarget<'a> {
    pixels: &'a mut [Pixel],
    size: [usize; 2],
    stride: usize,
    origin: [u32; 2],
    shrink: u32,
}

impl<'a> BlendTarget<'a> {
    /// Keep sampling relative to the same crop as the packed pixmap, even
    /// when its rows are part of a wider layer backing.
    pub(crate) fn layer(surface: &'a mut TiledSurface, rect: PixelRect) -> Self {
        surface.ensure(rect);
        let [left, top, right, bottom] = rect;
        let ([ox, oy], [width, _]) = surface.area(surface.span().expect("ensured layer"));
        let stride = usize::from(width);
        let offset = (top - oy) as usize * stride + (left - ox) as usize;
        let pixels = surface.pixels_mut().expect("ensured layer");
        Self {
            pixels: &mut pixels[offset..],
            size: [(right - left) as usize, (bottom - top) as usize],
            stride,
            origin: [left, top],
            shrink: 1,
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_on_region(
    target: BlendTarget<'_>,
    points: &[Point],
    pen: &Pen,
    frame: u32,
    clip: Option<&Mask>,
    alpha_locked: bool,
    (mode, strength, stretch): (BlendBrushMode, f32, f32),
    mut touched: impl FnMut(PixelRect),
) {
    let BlendTarget {
        pixels,
        size,
        stride,
        origin,
        shrink,
    } = target;
    let spacing = pen.dab_spacing(frame).max(1.0);
    let samples = stroke::Resampler::whole(points, spacing);
    if samples.is_empty() {
        return;
    }
    let centers = stroke::displaced(&samples, pen, frame);
    let base_width = pen.width_on(frame);
    let [width, height] = size;
    if width == 0 || height == 0 {
        return;
    }
    let strength_f = f64::from(strength.clamp(0.0, 1.0));
    if strength_f <= 0.0 {
        return;
    }
    let params = BlendParams {
        origin,
        shrink,
        clip,
        alpha_locked,
        mode,
        strength: strength_f,
        stretch: f64::from(stretch.clamp(0.0, 1.0)),
        hardness: f64::from(pen.brush.hardness.clamp(0.0, 1.0)),
        opacity_dynamics: pen.brush.opacity_dynamics,
    };
    let mut state = BlendState::default();
    for (sample, &center_doc) in samples.iter().zip(&centers) {
        if let Some(rect) = state.apply_dab(
            pixels, size, stride, &params, sample, center_doc, base_width, pen,
        ) {
            let [l, t, r, b] = rect;
            touched([origin[0] + l, origin[1] + t, origin[0] + r, origin[1] + b]);
        }
    }
}

/// Incremental evaluator for live Blend tool previews while dragging.
pub struct BlendTracker {
    spacing: f64,
    resampler: stroke::Resampler,
    fed: usize,
    applied: usize,
    pen: Pen,
    frame: u32,
    base_width: f64,
    opacity_dynamics: f32,
    hardness: f64,
    mode: BlendBrushMode,
    strength: f64,
    stretch: f64,
    clip: Option<Mask>,
    state: BlendState,
    work: Pixmap,
}

impl BlendTracker {
    pub fn new(
        template: &Stroke,
        frames: u32,
        frame: u32,
        mode: BlendBrushMode,
        strength: f32,
        stretch: f32,
        clip: Option<Mask>,
    ) -> Self {
        let pen = Pen::new(template, Wobble::classic(0.0), frames);
        let spacing = pen.dab_spacing(frame).max(1.0);
        let base_width = pen.width_on(frame);
        Self {
            spacing,
            resampler: stroke::Resampler::new(spacing),
            fed: 0,
            applied: 0,
            pen,
            frame,
            base_width,
            opacity_dynamics: template.brush.opacity_dynamics,
            hardness: f64::from(template.brush.hardness.clamp(0.0, 1.0)),
            mode,
            strength: f64::from(strength.clamp(0.0, 1.0)),
            stretch: f64::from(stretch.clamp(0.0, 1.0)),
            clip,
            state: BlendState::default(),
            work: Pixmap::new(1, 1),
        }
    }

    pub fn reset(&mut self) {
        self.resampler = stroke::Resampler::new(self.spacing);
        self.fed = 0;
        self.applied = 0;
        self.state.reset();
    }

    /// Feeds any new stroke `points` and applies newly settled dabs directly
    /// onto `surface`, returning the modified pixel rectangle.
    pub fn step(
        &mut self,
        surface: &mut TiledSurface,
        points: &[Point],
        alpha_locked: bool,
    ) -> Option<PixelRect> {
        if self.strength <= 0.0 || points.len() < self.fed {
            return None;
        }
        for &pt in &points[self.fed..] {
            self.resampler.push(pt);
        }
        self.fed = points.len();
        let settled = self.resampler.settled_samples();
        if self.applied >= settled.len() {
            return None;
        }
        let [sw, sh] = surface.size();
        if sw == 0 || sh == 0 {
            self.applied = settled.len();
            return None;
        }
        let new_samples: Vec<Sample> = settled[self.applied..].to_vec();
        self.applied = settled.len();
        let centers = stroke::displaced(&new_samples, &self.pen, self.frame);
        let mut changed: Option<PixelRect> = None;

        for (sample, center_doc) in new_samples.iter().zip(centers) {
            let radius = (self.base_width * self.pen.size_scale(sample) * 0.5).max(0.75);
            let r_ceil = radius.ceil() as isize;
            let wx0 = (center_doc[0].floor() as isize - r_ceil).clamp(0, sw as isize) as u32;
            let wy0 = (center_doc[1].floor() as isize - r_ceil).clamp(0, sh as isize) as u32;
            let wx1 = (center_doc[0].ceil() as isize + r_ceil).clamp(0, sw as isize) as u32;
            let wy1 = (center_doc[1].ceil() as isize + r_ceil).clamp(0, sh as isize) as u32;
            if wx0 >= wx1 || wy0 >= wy1 {
                self.state.prev_center_doc = Some(center_doc);
                continue;
            }
            let (mut rx0, mut ry0, mut rx1, mut ry1) = (wx0, wy0, wx1, wy1);
            if self.mode == BlendBrushMode::Smear
                && let Some([px, py]) = self.state.prev_center_doc
            {
                let shift_x = center_doc[0] - px;
                let shift_y = center_doc[1] - py;
                let sx0 =
                    ((f64::from(wx0) - shift_x).floor() as isize - 1).clamp(0, sw as isize) as u32;
                let sy0 =
                    ((f64::from(wy0) - shift_y).floor() as isize - 1).clamp(0, sh as isize) as u32;
                let sx1 =
                    ((f64::from(wx1) - shift_x).ceil() as isize + 1).clamp(0, sw as isize) as u32;
                let sy1 =
                    ((f64::from(wy1) - shift_y).ceil() as isize + 1).clamp(0, sh as isize) as u32;
                rx0 = rx0.min(sx0);
                ry0 = ry0.min(sy0);
                rx1 = rx1.max(sx1);
                ry1 = ry1.max(sy1);
            }
            let rw = (rx1 - rx0) as usize;
            let rh = (ry1 - ry0) as usize;
            self.work.resize(rw as u16, rh as u16);
            let pix = self.work.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
            pix.fill([0; 4]);
            for y in ry0..ry1 {
                let row_start = (y - ry0) as usize * rw;
                for (x, part) in surface.row(y, rx0, rx1) {
                    let offset = (x - rx0) as usize;
                    pix[row_start + offset..row_start + offset + part.len()].copy_from_slice(part);
                }
            }
            let params = BlendParams {
                origin: [rx0, ry0],
                shrink: 1,
                clip: self.clip.as_ref(),
                alpha_locked,
                mode: self.mode,
                strength: self.strength,
                stretch: self.stretch,
                hardness: self.hardness,
                opacity_dynamics: self.opacity_dynamics,
            };
            self.state.apply_dab(
                pix,
                [rw, rh],
                rw,
                &params,
                sample,
                center_doc,
                self.base_width,
                &self.pen,
            );
            let write_rect = [wx0, wy0, wx1, wy1];
            surface.ensure(write_rect);
            let out = self.work.data_as_u8_slice().as_chunks::<4>().0;
            let x_off = (wx0 - rx0) as usize;
            let w_len = (wx1 - wx0) as usize;
            for (y, line) in surface.rows_mut(write_rect) {
                let row_start = (y - ry0) as usize * rw + x_off;
                line.copy_from_slice(&out[row_start..row_start + w_len]);
            }
            changed = Some(match changed {
                Some([l, t, r, b]) => [l.min(wx0), t.min(wy0), r.max(wx1), b.max(wy1)],
                None => write_rect,
            });
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use ugu_core::ops::Rgba8;
    use ugu_core::store::{Brush, BrushEngine};

    fn blend_stroke(points: &[[f32; 2]], width: f32) -> Stroke {
        Stroke {
            points: Arc::from(
                points
                    .iter()
                    .map(|&[x, y]| Point {
                        x,
                        y,
                        pressure: 1.0,
                    })
                    .collect::<Vec<_>>(),
            ),
            color: Rgba8([0, 0, 0, 255]),
            width,
            brush: Brush {
                engine: BrushEngine::Airbrush,
                hardness: 0.5,
                spacing: 0.25,
                ..Brush::DEFAULT
            },
            seed: 1,
            pattern: None,
        }
    }

    #[test]
    fn blur_matches_the_full_box_sum_when_the_dab_extends_past_the_canvas() {
        for kr in 1..=6usize {
            let mut stroke = blend_stroke(&[[1.5, 1.]], kr as f32 * 6.);
            stroke.brush.hardness = 1.;
            let pen = Pen::new(&stroke, Wobble::classic(0.), 1);
            let mut packed = Pixmap::new(3, 2);
            let input = [
                [0, 10, 1, 255],
                [2, 32, 6, 255],
                [190, 1, 254, 255],
                [8, 81, 71, 255],
                [25, 120, 91, 255],
                [220, 9, 45, 255],
            ];
            packed
                .data_as_u8_slice_mut()
                .as_chunks_mut::<4>()
                .0
                .copy_from_slice(&input);
            apply_on_pixmap(
                &mut packed,
                [0, 0],
                1,
                &stroke,
                &pen,
                0,
                None,
                false,
                BlendBrushMode::Blur,
                1.,
                0.,
            );
            let count = ((2 * kr + 1) * (2 * kr + 1)) as u32;
            for (index, px) in packed
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
            {
                let mut sum = [0u32; 4];
                for dy in 0..=2 * kr {
                    for dx in 0..=2 * kr {
                        let x = (index % 3 + dx).saturating_sub(kr).min(2);
                        let y = (index / 3 + dy).saturating_sub(kr).min(1);
                        for (v, channel) in sum.iter_mut().zip(input[3 * y + x]) {
                            *v += u32::from(channel);
                        }
                    }
                }
                assert_eq!(
                    *px,
                    sum.map(|v| ((v + count / 2) / count) as u8),
                    "kernel radius {kr}"
                );
            }
        }
    }

    #[test]
    fn cropped_blend_matches_packed_rows_at_edges_with_clip_and_alpha_lock() {
        let clip = Mask {
            bounds: [13, 10, 16, 8],
            bits: Arc::from([0b10110111; 16]),
        };
        for mode in [
            BlendBrushMode::Mix,
            BlendBrushMode::Blur,
            BlendBrushMode::Smear,
        ] {
            for locked in [false, true] {
                for width in [1., 6., 12., 18., 24., 30., 48.] {
                    let stroke =
                        blend_stroke(&[[10.25, 9.5], [18.75, 11.25], [30.25, 17.5]], width);
                    let pen = Pen::new(&stroke, Wobble::classic(0.), 1);
                    let mut surface = TiledSurface::new([48, 32], 8);
                    let full = [8, 8, 40, 24];
                    surface.ensure(full);
                    let mut packed = Pixmap::new(19, 9);
                    for (y, row) in surface.rows_mut(full) {
                        for (x, p) in row.iter_mut().enumerate() {
                            let a = (x * 71 + y as usize * 43) as u8;
                            *p = [a / 2, a, a / 3, a];
                        }
                    }
                    let rect = [11, 9, 30, 18];
                    let mut expected = surface.to_pixmap();
                    for (y, row) in surface.rows_mut(rect) {
                        let start = (y - 9) as usize * 19;
                        packed.data_as_u8_slice_mut().as_chunks_mut::<4>().0[start..start + 19]
                            .copy_from_slice(row);
                    }
                    apply_on_pixmap(
                        &mut packed,
                        [11, 9],
                        1,
                        &stroke,
                        &pen,
                        0,
                        Some(&clip),
                        locked,
                        mode,
                        0.83,
                        0.41,
                    );
                    for (y, row) in packed
                        .data_as_u8_slice()
                        .as_chunks::<{ 19 * 4 }>()
                        .0
                        .iter()
                        .enumerate()
                    {
                        let start = ((y + 9) * 48 + 11) * 4;
                        expected.data_as_u8_slice_mut()[start..start + row.len()]
                            .copy_from_slice(row);
                    }
                    apply_on_region(
                        BlendTarget::layer(&mut surface, rect),
                        &stroke.points,
                        &pen,
                        0,
                        Some(&clip),
                        locked,
                        (mode, 0.83, 0.41),
                        |_| {},
                    );
                    assert!(
                        surface.to_pixmap().data_as_u8_slice() == expected.data_as_u8_slice(),
                        "{mode:?} locked={locked} width={width}"
                    );
                }
            }
        }
    }

    #[test]
    fn alpha_locked_blend_does_not_darken_opaque_pixels_near_transparency() {
        for mode in [
            BlendBrushMode::Mix,
            BlendBrushMode::Blur,
            BlendBrushMode::Smear,
        ] {
            let mut pix = Pixmap::new(32, 32);
            let px = pix.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
            // Right half is pure opaque red; left half is transparent.
            for y in 0..32 {
                for x in 16..32 {
                    px[y * 32 + x] = [255, 0, 0, 255];
                }
            }
            let stroke = blend_stroke(&[[10.0, 16.0], [20.0, 16.0]], 14.0);
            let pen = Pen::new(&stroke, Wobble::classic(0.0), 1);
            apply_on_pixmap(
                &mut pix,
                [0, 0],
                1,
                &stroke,
                &pen,
                0,
                None,
                true,
                mode,
                1.0,
                0.8,
            );
            let out = pix.data_as_u8_slice().as_chunks::<4>().0;
            for y in 0..32 {
                for x in 0..16 {
                    assert_eq!(out[y * 32 + x], [0, 0, 0, 0], "mode={mode:?} ({x},{y})");
                }
                for x in 16..32 {
                    assert_eq!(out[y * 32 + x], [255, 0, 0, 255], "mode={mode:?} ({x},{y})");
                }
            }
        }
    }
}
