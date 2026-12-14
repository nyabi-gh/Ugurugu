// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Deterministic CPU evaluation of [`ugu_core::ops::Op::Blend`] (Mix, Blur,
//! Smear) over premultiplied RGBA8 surfaces along a wobbled stroke path.

use ugu_core::ops::BlendBrushMode;
use ugu_core::store::{Mask, Stroke};
use vello_cpu::Pixmap;

use crate::stroke::{self, Pen};
use crate::tile::Pixel;

fn lerp_u8(a: u8, b: u8, w: u32) -> u8 {
    // w in 0..=256
    ((u32::from(a) * (256 - w) + u32::from(b) * w + 128) >> 8) as u8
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
    let spacing = pen.dab_spacing(frame).max(1.0);
    let samples = stroke::Resampler::whole(&stroke.points, spacing);
    if samples.is_empty() {
        return;
    }
    let centers = stroke::displaced(&samples, pen, frame);
    let base_width = pen.width_on(frame);
    let shrink_f = f64::from(shrink.max(1));
    let ox = f64::from(origin[0]);
    let oy = f64::from(origin[1]);
    let width = usize::from(pixmap.width());
    let height = usize::from(pixmap.height());
    if width == 0 || height == 0 {
        return;
    }
    let strength_f = f64::from(strength.clamp(0.0, 1.0));
    let stretch_f = f64::from(stretch.clamp(0.0, 1.0));
    let hardness = f64::from(stroke.brush.hardness.clamp(0.0, 1.0));
    if strength_f <= 0.0 {
        return;
    }

    let pixels = pixmap.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    let in_clip = |px: usize, py: usize| -> bool {
        let Some(mask) = clip else {
            return true;
        };
        let doc_x = ((origin[0] + px as u32) * shrink.max(1)) as i32;
        let doc_y = ((origin[1] + py as u32) * shrink.max(1)) as i32;
        mask.contains(doc_x, doc_y)
    };

    let mut carried: Option<[f64; 4]> = None;
    let mut prev_center: Option<[f64; 2]> = None;
    let mut scratch: Vec<Pixel> = Vec::new();

    for (sample, &[cx_doc, cy_doc]) in samples.iter().zip(&centers) {
        let cx = cx_doc / shrink_f - ox;
        let cy = cy_doc / shrink_f - oy;
        let radius = ((base_width * pen.size_scale(sample) * 0.5) / shrink_f).max(0.75);
        let r_ceil = radius.ceil() as isize;
        let x0 = (cx.floor() as isize - r_ceil).max(0) as usize;
        let y0 = (cy.floor() as isize - r_ceil).max(0) as usize;
        let x1 = ((cx.ceil() as isize + r_ceil).min(width as isize)).max(0) as usize;
        let y1 = ((cy.ceil() as isize + r_ceil).min(height as isize)).max(0) as usize;
        if x0 >= x1 || y0 >= y1 {
            prev_center = Some([cx, cy]);
            continue;
        }
        let r2 = radius * radius;
        let p_strength = (strength_f
            * stroke::pressure_scale(stroke.brush.opacity_dynamics, sample.pressure))
        .clamp(0.0, 1.0);

        match mode {
            BlendBrushMode::Mix => {
                // Sample weighted average color under current dab.
                let mut sum = [0.0f64; 4];
                let mut w_total = 0.0f64;
                for y in y0..y1 {
                    let dy = (y as f64 + 0.5) - cy;
                    for x in x0..x1 {
                        let dx = (x as f64 + 0.5) - cx;
                        let w = falloff(dx * dx + dy * dy, r2, hardness);
                        if w == 0 {
                            continue;
                        }
                        let wf = f64::from(w);
                        let px = pixels[y * width + x];
                        for c in 0..4 {
                            sum[c] += f64::from(px[c]) * wf;
                        }
                        w_total += wf;
                    }
                }
                if w_total > 0.0 {
                    let sampled = sum.map(|v| v / w_total);
                    let carry = match carried {
                        Some(prev) => {
                            let keep = stretch_f * 0.92;
                            std::array::from_fn(|c| prev[c] * keep + sampled[c] * (1.0 - keep))
                        }
                        None => sampled,
                    };
                    carried = Some(carry);
                    let mix_px = carry.map(|v| v.round().clamp(0.0, 255.0) as u8);
                    for y in y0..y1 {
                        let dy = (y as f64 + 0.5) - cy;
                        for x in x0..x1 {
                            if !in_clip(x, y) {
                                continue;
                            }
                            let dx = (x as f64 + 0.5) - cx;
                            let fw = falloff(dx * dx + dy * dy, r2, hardness);
                            if fw == 0 {
                                continue;
                            }
                            let w = ((f64::from(fw) * p_strength).round() as u32).min(256);
                            let dst = &mut pixels[y * width + x];
                            if alpha_locked && dst[3] == 0 {
                                continue;
                            }
                            let orig_a = dst[3];
                            for c in 0..4 {
                                dst[c] = lerp_u8(dst[c], mix_px[c], w);
                            }
                            if alpha_locked {
                                dst[3] = orig_a;
                                for ch in &mut dst[..3] {
                                    *ch = (*ch).min(orig_a);
                                }
                            }
                        }
                    }
                }
            }
            BlendBrushMode::Blur => {
                // Local box-weighted blur inside the dab bounding box.
                let bw = x1 - x0;
                let bh = y1 - y0;
                scratch.clear();
                scratch.resize(bw * bh, [0; 4]);
                for y in y0..y1 {
                    let src_row = &pixels[y * width + x0..y * width + x1];
                    scratch[(y - y0) * bw..(y - y0 + 1) * bw].copy_from_slice(src_row);
                }
                let kr = (radius * 0.35).round().clamp(1.0, 6.0) as isize;
                for y in y0..y1 {
                    let dy = (y as f64 + 0.5) - cy;
                    for x in x0..x1 {
                        if !in_clip(x, y) {
                            continue;
                        }
                        let dx = (x as f64 + 0.5) - cx;
                        let fw = falloff(dx * dx + dy * dy, r2, hardness);
                        if fw == 0 {
                            continue;
                        }
                        let dst = &mut pixels[y * width + x];
                        if alpha_locked && dst[3] == 0 {
                            continue;
                        }
                        let mut acc = [0u32; 4];
                        let mut count = 0u32;
                        let ly = (y - y0) as isize;
                        let lx = (x - x0) as isize;
                        for oy_k in -kr..=kr {
                            let sy = (ly + oy_k).clamp(0, bh as isize - 1) as usize;
                            for ox_k in -kr..=kr {
                                let sx = (lx + ox_k).clamp(0, bw as isize - 1) as usize;
                                let sp = scratch[sy * bw + sx];
                                for c in 0..4 {
                                    acc[c] += u32::from(sp[c]);
                                }
                                count += 1;
                            }
                        }
                        let blurred = acc.map(|v| ((v + count / 2) / count) as u8);
                        let w = ((f64::from(fw) * p_strength).round() as u32).min(256);
                        let orig_a = dst[3];
                        for c in 0..4 {
                            dst[c] = lerp_u8(dst[c], blurred[c], w);
                        }
                        if alpha_locked {
                            dst[3] = orig_a;
                            for ch in &mut dst[..3] {
                                *ch = (*ch).min(orig_a);
                            }
                        }
                    }
                }
            }
            BlendBrushMode::Smear => {
                if let Some([px, py]) = prev_center {
                    let shift_x = cx - px;
                    let shift_y = cy - py;
                    let bw = x1 - x0;
                    let bh = y1 - y0;
                    scratch.clear();
                    scratch.resize(bw * bh, [0; 4]);
                    let smear_w = p_strength * (0.25 + 0.75 * stretch_f);
                    for y in y0..y1 {
                        let dy = (y as f64 + 0.5) - cy;
                        for x in x0..x1 {
                            let cur = pixels[y * width + x];
                            let out = &mut scratch[(y - y0) * bw + (x - x0)];
                            *out = cur;
                            if !in_clip(x, y) || (alpha_locked && cur[3] == 0) {
                                continue;
                            }
                            let dx = (x as f64 + 0.5) - cx;
                            let fw = falloff(dx * dx + dy * dy, r2, hardness);
                            if fw == 0 {
                                continue;
                            }
                            let sx = (x as f64 - shift_x).round() as isize;
                            let sy = (y as f64 - shift_y).round() as isize;
                            if sx < 0 || sy < 0 || sx >= width as isize || sy >= height as isize {
                                continue;
                            }
                            let sampled = pixels[sy as usize * width + sx as usize];
                            let w = ((f64::from(fw) * smear_w).round() as u32).min(256);
                            let orig_a = cur[3];
                            for c in 0..4 {
                                out[c] = lerp_u8(cur[c], sampled[c], w);
                            }
                            if alpha_locked {
                                out[3] = orig_a;
                                for ch in &mut out[..3] {
                                    *ch = (*ch).min(orig_a);
                                }
                            }
                        }
                    }
                    for y in y0..y1 {
                        let dst_row = &mut pixels[y * width + x0..y * width + x1];
                        dst_row.copy_from_slice(&scratch[(y - y0) * bw..(y - y0 + 1) * bw]);
                    }
                }
            }
        }
        prev_center = Some([cx, cy]);
    }
}
