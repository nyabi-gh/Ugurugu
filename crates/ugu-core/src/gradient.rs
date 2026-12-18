// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Gradients laid on a paint layer by the gradient tool: a gradient of
//! stops along a line or out from a centre, which can be cut into bands
//! and dithered between them, by a pattern or by error diffusion. Every
//! value is a whole number, the distance from a centre included, so each
//! CPU gives the same bytes (docs/rust/decisions.md section 2).

use crate::filter::{Dither, Gradient, Quantize, Thresholds, UNIT};

/// Document pixels are this many units in a gradient's ends.
pub const SUBPIXEL: i32 = 256;

/// How far from the canvas origin an end may lie, in `SUBPIXEL`ths: 32768
/// pixels, eight canvases of the widest.
pub const REACH: i32 = 1 << 23;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    /// From `from` to `to`, the same across the line between them.
    Linear,
    /// Out from `from`, reaching the end at `to`'s distance.
    Radial,
}

/// How a pixel picks between the two bands it lies between.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Spread {
    /// A pattern that depends only on the pixel's place.
    Ordered(Dither),
    /// The nearer band, the difference passed on to the pixels after it in
    /// rows from the top: 7/16 right, then 3/16, 5/16 and 1/16 below.
    FloydSteinberg,
    /// As Floyd-Steinberg but 1/8 each to six pixels after it, losing the
    /// other quarter, which keeps lights and darks clearer.
    Atkinson,
}

/// A gradient as the gradient tool lays it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GradientFill {
    pub gradient: Gradient,
    pub shape: Shape,
    /// The ends, in `SUBPIXEL`ths of a document pixel.
    pub from: [i32; 2],
    pub to: [i32; 2],
    pub quantize: Quantize,
    /// Ignored when `quantize` is `Smooth`: there are no bands to pick
    /// between.
    pub spread: Spread,
}

impl GradientFill {
    pub fn is_valid(&self) -> bool {
        let within = |end: [i32; 2]| end.iter().all(|value| (-REACH..=REACH).contains(value));
        self.gradient.is_valid()
            && self.quantize.is_valid()
            && within(self.from)
            && within(self.to)
            && self.from != self.to
    }

    /// Where along the gradient the point `at` (in `SUBPIXEL`ths) lies,
    /// from 0 to `UNIT`.
    pub fn place(&self, at: [i64; 2]) -> u32 {
        let [fx, fy] = self.from.map(i64::from);
        let [dx, dy] = [i64::from(self.to[0]) - fx, i64::from(self.to[1]) - fy];
        let [px, py] = [at[0] - fx, at[1] - fy];
        match self.shape {
            Shape::Linear => {
                let along = px * dx + py * dy;
                let length = dx * dx + dy * dy;
                if along <= 0 {
                    return 0;
                }
                if along >= length {
                    return UNIT;
                }
                // Most canvases fit in a native division. Preserve the exact
                // quotient for long diagonals at the document limits.
                match (along as u64).checked_mul(u64::from(UNIT)) {
                    Some(n) => (n / length as u64) as u32,
                    None => (i128::from(along) * i128::from(UNIT) / i128::from(length)) as u32,
                }
            }
            Shape::Radial => {
                let distance = ((px * px + py * py) as u64).isqrt();
                let radius = ((dx * dx + dy * dy) as u64).isqrt();
                (distance * u64::from(UNIT) / radius).min(u64::from(UNIT)) as u32
            }
        }
    }

    /// The gradient's premultiplied pixels over a grid of `size` cells,
    /// each `shrink` document pixels square from the canvas origin, rows
    /// first. Patterns and error diffusion follow the cells. Up to
    /// `threads` threads work on rows apart, but error diffusion goes
    /// through the rows in order on one.
    pub fn pixels(&self, size: [u32; 2], shrink: u32, threads: usize) -> Vec<[u8; 4]> {
        let [width, height] = size.map(|edge| edge as usize);
        let place = |x: usize, y: usize| {
            let middle = |cell: usize| {
                (cell as i64 * i64::from(shrink) * 2 + i64::from(shrink)) * i64::from(SUBPIXEL) / 2
            };
            self.place([middle(x), middle(y)])
        };
        let bands = self.gradient.bands(self.quantize);
        let mut pixels = vec![[0; 4]; width * height];
        match (self.quantize, self.spread) {
            (Quantize::Smooth, _) | (_, Spread::Ordered(_)) => {
                let thresholds = Thresholds::of(match self.spread {
                    Spread::Ordered(dither) => dither,
                    Spread::FloydSteinberg | Spread::Atkinson => Dither::None,
                });
                let rows = |first: usize, part: &mut [[u8; 4]]| {
                    for (offset, row) in part.chunks_mut(width.max(1)).enumerate() {
                        let y = first + offset;
                        for (x, pixel) in row.iter_mut().enumerate() {
                            let threshold = thresholds.at(x as u32, y as u32);
                            let color =
                                self.gradient
                                    .banded(self.quantize, &bands, place(x, y), threshold);
                            *pixel = to_bytes(color);
                        }
                    }
                };
                let per = height.div_ceil(threads.max(1)).max(1);
                std::thread::scope(|scope| {
                    for (part, chunk) in pixels.chunks_mut(per * width.max(1)).enumerate() {
                        let rows = &rows;
                        scope.spawn(move || rows(part * per, chunk));
                    }
                });
            }
            (_, spread) => {
                let places = self.gradient.band_places(self.quantize);
                let first = places[0];
                let last = places[places.len() - 1];
                // The differences passed on to this row and the two below,
                // with two cells of margin each side.
                let mut owed = [
                    vec![0_i64; width + 4],
                    vec![0; width + 4],
                    vec![0; width + 4],
                ];
                for y in 0..height {
                    for x in 0..width {
                        let at = place(x, y);
                        // Outside the end stops the colour is constant. There
                        // is no quantization error to carry into the ramp.
                        if at < first || at > last {
                            pixels[y * width + x] = to_bytes(self.gradient.at(at));
                            continue;
                        }
                        let wanted = i64::from(at) + owed[0][x + 2];
                        let band = nearest(&places, wanted);
                        pixels[y * width + x] = to_bytes(bands[band]);
                        let error = wanted - i64::from(places[band]);
                        let mut pass = |row: usize, column: usize, share: i64, of: u32| {
                            owed[row][column] += (error * share) >> of;
                        };
                        match spread {
                            Spread::FloydSteinberg => {
                                pass(0, x + 3, 7, 4);
                                pass(1, x + 1, 3, 4);
                                pass(1, x + 2, 5, 4);
                                pass(1, x + 3, 1, 4);
                            }
                            Spread::Atkinson => {
                                pass(0, x + 3, 1, 3);
                                pass(0, x + 4, 1, 3);
                                pass(1, x + 1, 1, 3);
                                pass(1, x + 2, 1, 3);
                                pass(1, x + 3, 1, 3);
                                pass(2, x + 2, 1, 3);
                            }
                            Spread::Ordered(_) => unreachable!("matched above"),
                        }
                    }
                    owed.rotate_left(1);
                    owed[2].fill(0);
                }
            }
        }
        pixels
    }
}

/// The index of the place in `places` (in order) nearest `wanted`, the
/// later of two as near.
fn nearest(places: &[u32], wanted: i64) -> usize {
    let after = places.partition_point(|&place| i64::from(place) <= wanted);
    match (after.checked_sub(1), places.get(after)) {
        (Some(before), Some(&next)) => {
            if i64::from(next) - wanted <= wanted - i64::from(places[before]) {
                after
            } else {
                before
            }
        }
        (Some(before), None) => before,
        (None, _) => 0,
    }
}

/// A premultiplied colour of channels 0 to 255² as bytes.
fn to_bytes(color: [u32; 4]) -> [u8; 4] {
    color.map(|channel| ((channel + 127) / 255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filter::Stop;
    use crate::ops::Rgba8;

    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const WHITE: [u8; 4] = [255, 255, 255, 255];

    fn black_to_white() -> Gradient {
        Gradient {
            stops: vec![
                Stop {
                    at: 0,
                    color: Rgba8(BLACK),
                },
                Stop {
                    at: UNIT,
                    color: Rgba8(WHITE),
                },
            ],
        }
    }

    fn fill(shape: Shape, from: [i32; 2], to: [i32; 2]) -> GradientFill {
        GradientFill {
            gradient: black_to_white(),
            shape,
            from: from.map(|value| value * SUBPIXEL),
            to: to.map(|value| value * SUBPIXEL),
            quantize: Quantize::Smooth,
            spread: Spread::Ordered(Dither::None),
        }
    }

    fn greys(pixels: &[[u8; 4]]) -> Vec<u8> {
        pixels.iter().map(|pixel| pixel[0]).collect()
    }

    #[test]
    fn a_gradient_needs_two_ends_within_reach() {
        assert!(fill(Shape::Linear, [0, 0], [4, 0]).is_valid());
        assert!(!fill(Shape::Linear, [3, 3], [3, 3]).is_valid());
        let mut far = fill(Shape::Radial, [0, 0], [4, 0]);
        far.to[0] = REACH + 1;
        assert!(!far.is_valid());
        let mut banded = fill(Shape::Linear, [0, 0], [4, 0]);
        banded.quantize = Quantize::Overall(65);
        assert!(!banded.is_valid());
    }

    #[test]
    fn linear_projection_matches_wide_division_at_both_scales() {
        for edge in [2048, 32768] {
            let ramp = fill(Shape::Linear, [-edge; 2], [edge; 2]);
            let half = i128::from(edge * SUBPIXEL);
            for x in [-half - 1, -half, 0, half / 3, half - 1, half, half + 1] {
                let expected =
                    ((x + half) * i128::from(UNIT) / (2 * half)).clamp(0, i128::from(UNIT));
                assert_eq!(ramp.place([x as i64; 2]), expected as u32);
            }
        }
    }

    #[test]
    fn a_linear_gradient_runs_between_its_ends_through_pixel_middles() {
        let line = fill(Shape::Linear, [1, 0], [5, 0]);
        let pixels = line.pixels([7, 2], 1, 2);
        // Before the start and past the end, the end colours.
        assert_eq!(greys(&pixels[..7]), [0, 32, 96, 159, 223, 255, 255]);
        // The same down the line across it.
        assert_eq!(pixels[..7], pixels[7..]);
        assert!(pixels.iter().all(|pixel| pixel[3] == 255));
    }

    #[test]
    fn a_radial_gradient_grows_evenly_from_its_centre() {
        let round = fill(Shape::Radial, [4, 4], [8, 4]);
        let pixels = round.pixels([8, 8], 1, 3);
        let at = |x: usize, y: usize| pixels[y * 8 + x][0];
        // The four pixels around the centre, and those as far along each
        // axis.
        assert_eq!([at(3, 3), at(4, 3), at(3, 4)], [at(4, 4); 3]);
        assert_eq!([at(0, 3), at(3, 0), at(7, 4)], [at(4, 7); 3]);
        // A corner is past the radius.
        assert_eq!(at(0, 0), 255);
        assert!(at(4, 4) < at(5, 4) && at(5, 4) < at(6, 4));
    }

    #[test]
    fn a_shrunk_grid_takes_each_cells_middle() {
        let line = fill(Shape::Linear, [0, 0], [8, 0]);
        let full = line.pixels([8, 1], 1, 1);
        let half = line.pixels([4, 1], 2, 1);
        // Each cell's middle lies between two full pixels' middles.
        for (index, pixel) in half.iter().enumerate() {
            let [left, right] = [full[2 * index][0], full[2 * index + 1][0]];
            assert!(left < pixel[0] && pixel[0] < right, "{index}");
        }
    }

    /// How many of `pixels` are white; the rest must be black.
    fn whites(pixels: &[[u8; 4]]) -> usize {
        assert!(
            pixels
                .iter()
                .all(|pixel| *pixel == BLACK || *pixel == WHITE)
        );
        pixels.iter().filter(|pixel| **pixel == WHITE).count()
    }

    #[test]
    fn ordered_dithers_mix_two_bands_by_place() {
        let mut line = fill(Shape::Linear, [0, 0], [16, 0]);
        line.quantize = Quantize::Overall(2);
        line.spread = Spread::Ordered(Dither::Bayer4);
        let pixels = line.pixels([16, 4], 1, 4);
        // Each 4×4 block is about as white as the gradient is there.
        for block in 0..4 {
            let cells: Vec<_> = (0..16)
                .map(|index| pixels[(index / 4) * 16 + block * 4 + index % 4])
                .collect();
            let white = whites(&cells);
            let expected = [2, 6, 10, 14][block];
            assert!(white.abs_diff(expected) <= 2, "block {block}: {white}");
        }
    }

    #[test]
    fn error_diffusion_keeps_the_share_of_each_band() {
        // About a quarter of the way along everywhere in a 32×32 square.
        // Atkinson loses a quarter of each difference, so fewer of the
        // pixels near a band's end take the other band.
        for (spread, least, most) in [
            (Spread::FloydSteinberg, 95, 105),
            (Spread::Atkinson, 60, 100),
        ] {
            let mut slow = fill(Shape::Linear, [0, -1000], [0, 3000]);
            slow.quantize = Quantize::Overall(2);
            slow.spread = spread;
            let pixels = slow.pixels([32, 32], 1, 1);
            let expected = (0..32)
                .map(|y| slow.place([0, (2 * y + 1) * 128]) as usize * 32)
                .sum::<usize>()
                / UNIT as usize;
            let white = whites(&pixels);
            assert!(
                (expected * least / 100..=expected * most / 100).contains(&white),
                "{spread:?}: {white} of {expected}"
            );
            // Spread out, not in one block.
            assert!(whites(&pixels[..32 * 4]) > 0, "{spread:?}");
        }
    }

    #[test]
    fn flat_margins_do_not_shift_per_segment_diffusion() {
        // Cropping off the 225 flat rows before the first band must
        // leave the same pattern in the transition.
        for spread in [Spread::FloydSteinberg, Spread::Atkinson] {
            for (from, to) in [(200, 300), (300, 200)] {
                let mut line = fill(Shape::Linear, [0, from], [0, to]);
                line.gradient.stops[0].at = UNIT / 4;
                line.gradient.stops[1].at = 3 * UNIT / 4;
                line.quantize = Quantize::PerSegment(1);
                line.spread = spread;
                let full = line.pixels([512, 300], 1, 1);
                line.from[1] -= 225 * SUBPIXEL;
                line.to[1] -= 225 * SUBPIXEL;
                let cropped = line.pixels([512, 75], 1, 1);
                assert!(full[225 * 512..] == cropped, "{spread:?} from {from}");
            }
        }
    }

    #[test]
    fn per_segment_diffusion_picks_from_each_segments_bands() {
        let mut stops = fill(Shape::Linear, [0, 0], [64, 0]);
        stops.gradient.stops.insert(
            1,
            Stop {
                at: UNIT / 2,
                color: Rgba8([255, 0, 0, 255]),
            },
        );
        stops.quantize = Quantize::PerSegment(1);
        stops.spread = Spread::FloydSteinberg;
        let pixels = stops.pixels([64, 8], 1, 1);
        let red = [255, 0, 0, 255];
        assert!(
            pixels
                .iter()
                .all(|pixel| [BLACK, red, WHITE].contains(pixel))
        );
        // Black and white never meet: red lies between them.
        for row in pixels.chunks(64) {
            assert!(!row[..16].contains(&WHITE));
            assert!(!row[48..].contains(&BLACK));
        }
    }

    #[test]
    fn a_hard_edge_cuts_per_segment_bands_where_it_lies() {
        let mut edge = fill(Shape::Linear, [0, 0], [100, 0]);
        edge.gradient.stops = [
            (0, BLACK),
            (UNIT / 2, BLACK),
            (UNIT / 2, WHITE),
            (UNIT, WHITE),
        ]
        .map(|(at, color)| Stop {
            at,
            color: Rgba8(color),
        })
        .to_vec();
        edge.quantize = Quantize::PerSegment(1);
        for dither in [Dither::None, Dither::Bayer4] {
            edge.spread = Spread::Ordered(dither);
            let pixels = edge.pixels([100, 4], 1, 2);
            for row in pixels.chunks(100) {
                assert_eq!(whites(&row[..50]), 0, "{dither:?}");
                assert_eq!(whites(&row[50..]), 50, "{dither:?}");
            }
        }
        // Diffusion passes the difference on across the edge, which mixes a
        // little of each side into the other, but no more.
        for spread in [Spread::FloydSteinberg, Spread::Atkinson] {
            edge.spread = spread;
            let pixels = edge.pixels([100, 4], 1, 2);
            let [below, above]: [Vec<_>; 2] = [0..50, 50..100].map(|half| {
                pixels
                    .chunks(100)
                    .flat_map(|row| row[half.clone()].iter().copied())
                    .collect()
            });
            assert!(whites(&below) * 20 < below.len(), "{spread:?}");
            assert!(
                (above.len() - whites(&above)) * 20 < above.len(),
                "{spread:?}"
            );
        }
    }
}
