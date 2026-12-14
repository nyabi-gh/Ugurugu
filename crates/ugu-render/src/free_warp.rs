// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Deterministic projective (homography) warp for [`ugu_core::ops::Op::FreeTransform`].
//! Used identically by the full layer renderer and live transform previews.

use ugu_core::ops::{Homography, Sampling};
use ugu_core::store::Mask;
use vello_cpu::Pixmap;

use crate::compose::src_over;
use crate::tile::Pixel;

fn sample_nearest(src: &[Pixel], sw: usize, sh: usize, x: f64, y: f64) -> Pixel {
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    if ix < 0 || iy < 0 || ix >= sw as isize || iy >= sh as isize {
        return [0; 4];
    }
    src[iy as usize * sw + ix as usize]
}

fn sample_bilinear(src: &[Pixel], sw: usize, sh: usize, x: f64, y: f64) -> Pixel {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = ((fx - x0 as f64).clamp(0.0, 1.0) * 256.0).round() as u32;
    let ty = ((fy - y0 as f64).clamp(0.0, 1.0) * 256.0).round() as u32;
    let at = |ix: isize, iy: isize| -> Pixel {
        if ix < 0 || iy < 0 || ix >= sw as isize || iy >= sh as isize {
            [0; 4]
        } else {
            src[iy as usize * sw + ix as usize]
        }
    };
    let p00 = at(x0, y0);
    let p10 = at(x0 + 1, y0);
    let p01 = at(x0, y0 + 1);
    let p11 = at(x0 + 1, y0 + 1);
    let wx0 = 256 - tx;
    let wy0 = 256 - ty;
    let w00 = wx0 * wy0;
    let w10 = tx * wy0;
    let w01 = wx0 * ty;
    let w11 = tx * ty;
    std::array::from_fn(|c| {
        let sum = u32::from(p00[c]) * w00
            + u32::from(p10[c]) * w10
            + u32::from(p01[c]) * w01
            + u32::from(p11[c]) * w11;
        ((sum + 32_768) >> 16) as u8
    })
}

/// Bounds `[left, top, right, bottom]` of the 4 destination corners.
pub fn quad_bounds(corners: [[f64; 2]; 4]) -> [f64; 4] {
    let mut left = f64::INFINITY;
    let mut top = f64::INFINITY;
    let mut right = f64::NEG_INFINITY;
    let mut bottom = f64::NEG_INFINITY;
    for [x, y] in corners {
        left = left.min(x);
        top = top.min(y);
        right = right.max(x);
        bottom = bottom.max(y);
    }
    [left, top, right, bottom]
}

/// Warps the masked pixels of `source` (positioned at `origin` in `1/shrink`
/// scaled coordinates) into `target` (same size & origin) using the projective
/// mapping from `mask.bounds` to `corners`.
#[allow(clippy::too_many_arguments)]
pub fn warp_on_pixmap(
    source: &Pixmap,
    target: &mut Pixmap,
    origin: [u32; 2],
    shrink: u32,
    mask: &Mask,
    corners: [[f64; 2]; 4],
    sampling: Sampling,
    keep_source: bool,
) {
    let [ml, mt, mw, mh] = mask.bounds;
    let rect = [
        f64::from(ml),
        f64::from(mt),
        f64::from(ml + mw),
        f64::from(mt + mh),
    ];
    let Some(homography) = Homography::from_rect_to_quad(rect, corners) else {
        return;
    };
    let Some(inv) = homography.inverse() else {
        return;
    };
    let width = usize::from(target.width());
    let height = usize::from(target.height());
    let sw = usize::from(source.width());
    let sh = usize::from(source.height());
    let src_pixels = source.data_as_u8_slice().as_chunks::<4>().0;
    let dst_pixels = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    let shrink_f = f64::from(shrink.max(1));
    let ox = f64::from(origin[0]);
    let oy = f64::from(origin[1]);

    // Copy source to target, clearing masked source pixels if !keep_source.
    dst_pixels.copy_from_slice(src_pixels);
    if !keep_source {
        for y in 0..height {
            let doc_y = ((oy + y as f64 + 0.5) * shrink_f).floor() as i32;
            if doc_y < mt || doc_y >= mt + mh {
                continue;
            }
            for x in 0..width {
                let doc_x = ((ox + x as f64 + 0.5) * shrink_f).floor() as i32;
                if mask.contains(doc_x, doc_y) {
                    dst_pixels[y * width + x] = [0; 4];
                }
            }
        }
    }

    // Compute destination pixel rect from quad bounds.
    let [ql, qt, qr, qb] = quad_bounds(corners);
    let x0 = ((ql / shrink_f - ox).floor() as isize).clamp(0, width as isize) as usize;
    let y0 = ((qt / shrink_f - oy).floor() as isize).clamp(0, height as isize) as usize;
    let x1 = ((qr / shrink_f - ox).ceil() as isize).clamp(0, width as isize) as usize;
    let y1 = ((qb / shrink_f - oy).ceil() as isize).clamp(0, height as isize) as usize;

    for y in y0..y1 {
        let doc_y = (oy + y as f64 + 0.5) * shrink_f;
        for x in x0..x1 {
            let doc_x = (ox + x as f64 + 0.5) * shrink_f;
            let Some([sx_doc, sy_doc]) = inv.apply([doc_x, doc_y]) else {
                continue;
            };
            let mask_x = sx_doc.floor() as i32;
            let mask_y = sy_doc.floor() as i32;
            if !mask.contains(mask_x, mask_y) {
                continue;
            }
            let sx = sx_doc / shrink_f - ox;
            let sy = sy_doc / shrink_f - oy;
            let sampled = match sampling {
                Sampling::Nearest => sample_nearest(src_pixels, sw, sh, sx, sy),
                Sampling::Smooth => sample_bilinear(src_pixels, sw, sh, sx, sy),
            };
            if sampled[3] != 0 {
                src_over(&mut dst_pixels[y * width + x], &sampled);
            }
        }
    }
}
