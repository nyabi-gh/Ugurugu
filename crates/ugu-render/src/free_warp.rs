// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Deterministic projective (homography) warp for [`ugu_core::ops::Op::FreeTransform`].
//! Used identically by the full layer renderer and live transform previews.

use ugu_core::ops::{Sampling, quad_bounds};
use ugu_core::store::Mask;
use vello_cpu::Pixmap;

use crate::compose::src_over;
use crate::tile::Pixel;

fn sample_nearest(
    src: impl Fn(usize, usize) -> Pixel,
    sw: usize,
    sh: usize,
    x: f64,
    y: f64,
) -> Pixel {
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    if ix < 0 || iy < 0 || ix >= sw as isize || iy >= sh as isize {
        return [0; 4];
    }
    src(ix as usize, iy as usize)
}

pub(crate) fn sample_bilinear(
    src: impl Fn(usize, usize) -> Pixel,
    sw: usize,
    sh: usize,
    x: f64,
    y: f64,
    selected: impl Fn(isize, isize) -> bool,
) -> Pixel {
    let fx = x - 0.5;
    let fy = y - 0.5;
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = ((fx - x0 as f64).clamp(0.0, 1.0) * 256.0).round() as u32;
    let ty = ((fy - y0 as f64).clamp(0.0, 1.0) * 256.0).round() as u32;
    let at = |ix: isize, iy: isize| -> Pixel {
        if ix < 0 || iy < 0 || ix >= sw as isize || iy >= sh as isize || !selected(ix, iy) {
            // Clamp to the selected centre at both canvas and mask edges.
            sample_nearest(&src, sw, sh, x, y)
        } else {
            src(ix as usize, iy as usize)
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

pub enum Warp {
    Preview([[f64; 2]; 4]),
    Stored([[f64; 2]; 4]),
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
    warp: Warp,
    sampling: Sampling,
    keep_source: bool,
) {
    let width = usize::from(target.width());
    let sw = usize::from(source.width());
    let sh = usize::from(source.height());
    let src_pixels = source.data_as_u8_slice().as_chunks::<4>().0;
    let dst_pixels = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    let put = warp_rows(
        [sw, sh],
        origin,
        shrink,
        mask,
        warp,
        sampling,
        keep_source,
        |x, y| src_pixels[y * sw + x],
    );
    dst_pixels.copy_from_slice(src_pixels);
    for (y, line) in dst_pixels.chunks_exact_mut(width).enumerate() {
        put(y, 0, line);
    }
}

/// Applies one span over restored source pixels, in the source coordinate system.
#[allow(clippy::too_many_arguments)]
pub(crate) fn warp_rows(
    [sw, sh]: [usize; 2],
    origin: [u32; 2],
    shrink: u32,
    mask: &Mask,
    warp: Warp,
    sampling: Sampling,
    keep_source: bool,
    src: impl Fn(usize, usize) -> Pixel,
) -> impl Fn(usize, usize, &mut [Pixel]) {
    let [_, mt, _, mh] = mask.bounds;
    let shrink_f = f64::from(shrink.max(1));
    let ox = f64::from(origin[0]);
    let oy = f64::from(origin[1]);

    let corners = match warp {
        Warp::Preview(c) | Warp::Stored(c) => c,
    };
    let mapping = if let Some(inv) = mask.inverse_warp(corners) {
        Some((inv, false))
    } else if matches!(warp, Warp::Stored(_)) {
        let [l, t, w, h] = mask.bounds.map(f64::from);
        ugu_core::ops::Homography::from_stored_quad([l, t, l + w, t + h], corners)
            .and_then(|hom| hom.inverse())
            .map(|inv| (inv, true))
    } else {
        None
    };
    // Compute destination pixel rect from quad bounds.
    let [ql, qt, qr, qb] = quad_bounds(corners);
    let x0 = ((ql / shrink_f - ox).floor() as isize).clamp(0, sw as isize) as usize;
    let y0 = ((qt / shrink_f - oy).floor() as isize).clamp(0, sh as isize) as usize;
    let x1 = ((qr / shrink_f - ox).ceil() as isize).clamp(0, sw as isize) as usize;
    let y1 = ((qb / shrink_f - oy).ceil() as isize).clamp(0, sh as isize) as usize;

    move |y, left, line| {
        let Some((inv, legacy)) = mapping else { return };
        let right = left + line.len();
        let row = ((oy + y as f64 + 0.5) * shrink_f).floor() as i32;
        if !keep_source && (mt..mt + mh).contains(&row) {
            for (offset, pixel) in line.iter_mut().enumerate() {
                let column = ((ox + (left + offset) as f64 + 0.5) * shrink_f).floor() as i32;
                if mask.contains(column, row) {
                    *pixel = [0; 4];
                }
            }
        }
        if !(y0..y1).contains(&y) {
            return;
        }

        let doc_y = (oy + y as f64 + 0.5) * shrink_f;
        for x in x0.max(left)..x1.min(right) {
            let doc_x = (ox + x as f64 + 0.5) * shrink_f;
            let point = [doc_x, doc_y];
            let mapped = if legacy {
                inv.apply(point)
            } else {
                inv.apply_positive(point)
            };
            let Some([sx_doc, sy_doc]) = mapped else {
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
                Sampling::Nearest => sample_nearest(&src, sw, sh, sx, sy),
                Sampling::Smooth => sample_bilinear(&src, sw, sh, sx, sy, |ix, iy| {
                    mask.contains(
                        ((ox + ix as f64 + 0.5) * shrink_f).floor() as i32,
                        ((oy + iy as f64 + 0.5) * shrink_f).floor() as i32,
                    )
                }),
            };
            if sampled[3] != 0 {
                src_over(&mut line[x - left], &sampled);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degenerate_warp_preserves_source_pixels() {
        let mut src = Pixmap::new(8, 8);
        for px in src.data_as_u8_slice_mut().as_chunks_mut::<4>().0 {
            *px = [200, 40, 20, 255];
        }
        let mut dst = Pixmap::new(8, 8);
        let mask = Mask {
            bounds: [0, 0, 8, 8],
            bits: std::sync::Arc::from(vec![0xffu8; 8]),
        };
        let concave = [[0.0, 0.0], [8.0, 0.0], [1.0, 1.0], [0.0, 8.0]];
        warp_on_pixmap(
            &src,
            &mut dst,
            [0, 0],
            1,
            &mask,
            Warp::Preview(concave),
            Sampling::Smooth,
            false,
        );
        assert_eq!(dst.data_as_u8_slice(), src.data_as_u8_slice());
        warp_on_pixmap(
            &src,
            &mut dst,
            [0, 0],
            1,
            &mask,
            Warp::Stored(concave),
            Sampling::Smooth,
            false,
        );
        let pixels = dst.data_as_u8_slice().as_chunks::<4>().0;
        assert_eq!(pixels[0], [0; 4]);
        assert_eq!(pixels[63], [200, 40, 20, 255]);
    }
}
