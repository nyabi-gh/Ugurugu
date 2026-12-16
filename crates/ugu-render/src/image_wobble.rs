// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Inverse displacement in the placed image's own coordinates.

use ugu_core::motion::{Mover, noise};
use ugu_core::ops::{ImageStyle, Wobble};
use vello_cpu::Pixmap;

fn ease(t: f64) -> f64 {
    t * t * (3. - 2. * t)
}

fn mix(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

struct Field {
    step: usize,
    columns: usize,
    grid: Vec<[f64; 2]>,
}

impl Field {
    fn new(size: [usize; 2], step: usize, node: impl Fn(usize, usize) -> [f64; 2]) -> Self {
        let columns = size[0].div_ceil(step) + 1;
        let rows = size[1].div_ceil(step) + 1;
        let grid = (0..rows * columns)
            .map(|i| node(i % columns, i / columns))
            .collect();
        Self {
            step,
            columns,
            grid,
        }
    }

    fn row(&self, y: usize, out: &mut [[f64; 2]]) {
        let start = (y / self.step) * self.columns;
        let t = ease((y % self.step) as f64 / self.step as f64);
        let at = |x| mix(self.grid[start + x], self.grid[start + x + self.columns], t);
        for (i, chunk) in out.chunks_mut(self.step).enumerate() {
            let (left, right) = (at(i), at(i + 1));
            for (x, value) in chunk.iter_mut().enumerate() {
                *value = mix(left, right, ease(x as f64 / self.step as f64));
            }
        }
    }
}

pub(crate) fn warp(
    src: &Pixmap,
    wobble: Wobble,
    frame: u32,
    frames: u32,
    pixel: bool,
    threads: usize,
) -> Pixmap {
    let image = wobble.image.expect("image motion is enabled");
    let pose = Mover::new(wobble.motion, frames).pose(frame);
    let width = usize::from(src.width());
    let height = usize::from(src.height());
    let amount = f64::from(wobble.amount);
    let detail = wobble.motion.detail as usize;
    let step = match image.style {
        ImageStyle::Hand => 312 / detail,
        ImageStyle::Jelly => 960 / detail,
        ImageStyle::Squirm => 156 / detail,
        ImageStyle::Tremble => 480 / detail,
        ImageStyle::Wave => 192 / detail,
    }
    .max(amount.ceil() as usize * 2);
    let field = |step, seed| {
        Field::new([width, height], step, |x, y| {
            let index = ((y as i64) << 32) | x as i64;
            let sample = |p| {
                [
                    noise::signed(seed, p, index, 0),
                    noise::signed(seed, p, index, 1),
                ]
            };
            let offset = |p| match image.style {
                ImageStyle::Tremble => mix(
                    sample(p),
                    [noise::signed(seed, p, 0, 2), noise::signed(seed, p, 0, 3)],
                    0.8,
                ),
                ImageStyle::Jelly => {
                    let [dx, dy] = sample(p);
                    [dx * 0.5, dy * 1.5]
                }
                _ => sample(p),
            };
            if image.style == ImageStyle::Wave {
                let count = match wobble.motion.style {
                    ugu_core::ops::MotionStyle::Classic => {
                        wobble.motion.classic_poses.unwrap_or(frames)
                    }
                    _ => wobble.motion.poses,
                }
                .min(frames)
                .max(1);
                let phase = (f64::from(pose.first) + pose.blend) / f64::from(count);
                let wave = |t: f64| 2. * ease(1. - (2. * t.rem_euclid(1.) - 1.).abs()) - 1.;
                let t = x as f64 / 8. + y as f64 / 24. - phase;
                [wave(t + 0.25) * 0.35, wave(t)]
            } else {
                mix(offset(pose.first), offset(pose.second), pose.blend)
            }
        })
    };
    let large = field(step, 0xb529_7a4d);
    let fine = (image.style == ImageStyle::Hand).then(|| field((step / 3).max(4), 0x1b56_c4e9));
    let mut dst = Pixmap::new(src.width(), src.height());
    let read = |x: usize, y: usize| {
        let p = src.data()[y * width + x];
        [p.r, p.g, p.b, p.a]
    };
    let draw = |start: usize, rows: &mut [u8]| {
        let mut offsets = vec![[0.; 2]; width];
        let mut small = vec![[0.; 2]; width];
        for (i, row) in rows.chunks_exact_mut(width * 4).enumerate() {
            let y = start + i;
            large.row(y, &mut offsets);
            if let Some(fine) = &fine {
                fine.row(y, &mut small);
            }
            for (x, to) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let [dx, dy] = if fine.is_some() {
                    mix(offsets[x], small[x], 0.28)
                } else {
                    offsets[x]
                };
                let scale = if image.pin_edges {
                    let distance = x.min(width - 1 - x).min(y).min(height - 1 - y);
                    amount * ease((distance as f64 / (amount * 2. + 1.)).min(1.))
                } else {
                    amount
                };
                let sx = (x as f64 + dx * scale).clamp(0., (width - 1) as f64) + 0.5;
                let sy = (y as f64 + dy * scale).clamp(0., (height - 1) as f64) + 0.5;
                let rgba = if pixel {
                    read(sx as usize, sy as usize)
                } else {
                    crate::free_warp::sample_bilinear(read, width, height, sx, sy, |_, _| true)
                };
                to.copy_from_slice(&rgba);
            }
        }
    };
    let lines = height.div_ceil(threads).max(65536usize.div_ceil(width));
    std::thread::scope(|scope| {
        let mut chunks = dst.data_as_u8_slice_mut().chunks_mut(lines * width * 4);
        let first = chunks.next().expect("nonempty image");
        for (index, chunk) in chunks.enumerate() {
            let draw = &draw;
            scope.spawn(move || draw((index + 1) * lines, chunk));
        }
        draw(0, first);
    });
    dst
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_edges_and_transparent_pixels_survive_parallel_sampling() {
        let mut src = Pixmap::new(512, 320);
        for (i, pixel) in src.data_mut().iter_mut().enumerate() {
            let a = (i ^ (i / 512)) as u8;
            *pixel = vello_cpu::color::PremulRgba8 {
                r: a,
                g: a / 2,
                b: 0,
                a,
            };
        }
        let mut wobble = Wobble::classic(4.);
        wobble.image = Some(Default::default());
        wobble.motion.style = ugu_core::ops::MotionStyle::Smooth;
        for pixel in [false, true] {
            let a = warp(&src, wobble, 3, 30, pixel, 1);
            let b = warp(&src, wobble, 33, 30, pixel, 8);
            assert!(a.data() == b.data());
            assert!(a.data() != src.data());
            for (i, p) in a.data().iter().enumerate() {
                if matches!(i % 512, 0 | 511) || matches!(i / 512, 0 | 319) {
                    assert_eq!(*p, src.data()[i]);
                }
                assert_eq!(p.r, p.a);
                assert!(p.g <= p.a);
                if pixel {
                    assert_eq!(p.g, p.a / 2);
                }
            }
        }
    }
}
