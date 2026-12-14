// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Selection masks and fill coverage as runs of whole pixels per row, and as
//! paths of those pixels' squares. Drawn as a clip, such a path covers each
//! pixel fully or not at all at full size, so a mask cuts exactly as its
//! bits do; drawn smaller, edge pixels take the share of the mask they hold.

use ugu_core::store::Mask;
use vello_cpu::kurbo::BezPath;

/// Vello advances its bilinear sampler from the first pixel of a span.
/// Anchor that span to the painted source even when distant transparent
/// pixels extend the selection. Keep one tap of padding at each edge.
pub(crate) fn trim_samples(image: &mut vello_cpu::Pixmap) -> vello_cpu::kurbo::Affine {
    let (width, height) = (usize::from(image.width()), usize::from(image.height()));
    let [mut left, mut top, mut right, mut bottom] = [width, height, 0, 0];
    for (y, row) in image.data().chunks_exact(width).enumerate() {
        if let Some(x) = row.iter().position(|p| p.a != 0) {
            let last = row.iter().rposition(|p| p.a != 0).unwrap_or(x);
            left = left.min(x.saturating_sub(1));
            top = top.min(y.saturating_sub(1));
            right = right.max((last + 2).min(width));
            bottom = (y + 2).min(height);
        }
    }
    if bottom == 0 {
        image.resize(1, 1);
        return vello_cpu::kurbo::Affine::IDENTITY;
    }
    let stride = right - left;
    if left != 0 || top != 0 || stride != width {
        for y in top..bottom {
            let start = y * width + left;
            image
                .data_mut()
                .copy_within(start..start + stride, (y - top) * stride);
        }
    }
    image.resize(stride as u16, (bottom - top) as u16);
    vello_cpu::kurbo::Affine::translate((left as f64, top as f64))
}

/// The destination clip provides the coverage of the moved selection.
/// Repeat its outermost samples for the filter footprint, so the same
/// edge neither takes on the colour outside nor gets faded twice.
pub(crate) fn edge_sample(inside: impl Fn(i32, i32) -> bool, x: i32, y: i32) -> Option<[i32; 2]> {
    [
        [-1, 0],
        [1, 0],
        [0, -1],
        [0, 1],
        [-1, -1],
        [1, -1],
        [-1, 1],
        [1, 1],
    ]
    .into_iter()
    .map(|[dx, dy]| [x + dx, y + dy])
    .find(|&[x, y]| inside(x, y))
}

/// Pixels per row, as runs from a left edge to a right edge (exclusive),
/// sorted and apart from each other.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Runs {
    /// The first row.
    top: i32,
    rows: Vec<Vec<[i32; 2]>>,
}

impl Runs {
    pub(crate) fn isolated(
        &self,
        source: &vello_cpu::Pixmap,
        origin: [u32; 2],
        shrink: u32,
    ) -> vello_cpu::Pixmap {
        let pixels = source.data_as_u8_slice().as_chunks::<4>().0;
        self.isolated_with(
            [source.width(), source.height()],
            origin,
            shrink,
            |x, y, dst| {
                let at = y * usize::from(source.width()) + x;
                dst.copy_from_slice(&pixels[at..at + dst.len()]);
            },
        )
    }

    /// Copy selected runs and the one-pixel border used for interpolation
    /// in source coordinates, before trimming to the samples with ink.
    pub(crate) fn isolated_with(
        &self,
        [w, h]: [u16; 2],
        origin: [u32; 2],
        shrink: u32,
        copy: impl Fn(usize, usize, &mut [[u8; 4]]),
    ) -> vello_cpu::Pixmap {
        let mut image = vello_cpu::Pixmap::new(w, h);
        let width = usize::from(w);
        let height = i32::from(h);
        let [ox, oy] = origin.map(|v| v as i32);
        let scale = shrink as i32;
        let dest = image.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
        let row = |y: i32| self.row((y + oy) * scale + scale / 2);
        let edge = |x: i32| {
            let first = (x + scale - 1 - scale / 2).div_euclid(scale);
            (first - ox).clamp(0, width as i32) as usize
        };
        for y in 0..height {
            let current = row(y);
            let at = y as usize * width;
            let dst = &mut dest[at..at + width];
            let paint = |dst: &mut [[u8; 4]], sy: i32, sides: bool| {
                if !(0..height).contains(&sy) {
                    return;
                }
                let runs = row(sy);
                if sy != y && runs == current {
                    return;
                }
                for &[l, r] in runs.iter().rev() {
                    let (l, r) = (edge(l), edge(r));
                    if l >= r {
                        continue;
                    }
                    if sides {
                        if l > 0 {
                            copy(l, sy as usize, &mut dst[l - 1..l]);
                        }
                        if r < width {
                            copy(r - 1, sy as usize, &mut dst[r..=r]);
                        }
                    } else {
                        copy(l, sy as usize, &mut dst[l..r]);
                    }
                }
            };
            // Reverse of edge_sample's priority. Fill diagonals, then
            // vertical and horizontal neighbours, then the selected pixels.
            for sides in [true, false] {
                paint(dst, y + 1, sides);
                paint(dst, y - 1, sides);
            }
            paint(dst, y, true);
            paint(dst, y, false);
        }
        image
    }

    pub fn from_mask(mask: &Mask) -> Self {
        let [left, top, width, height] = mask.bounds;
        let row_bytes = Mask::row_bytes(width);
        let rows = (0..height.max(0) as usize)
            .map(|row| {
                let bits = &mask.bits[row * row_bytes..(row + 1) * row_bytes];
                let mut runs = Vec::new();
                let mut start = None;
                let mut column = 0;
                while column < width {
                    let byte = bits[column as usize / 8];
                    // Whole bytes like the run so far are passed over at once.
                    let same = if start.is_some() { 0xFF } else { 0x00 };
                    if column % 8 == 0 && byte == same && column + 8 <= width {
                        column += 8;
                        continue;
                    }
                    let set = byte & (0x80 >> (column % 8)) != 0;
                    match (set, start) {
                        (true, None) => start = Some(column),
                        (false, Some(from)) => {
                            runs.push([left + from, left + column]);
                            start = None;
                        }
                        _ => {}
                    }
                    column += 1;
                }
                if let Some(from) = start {
                    runs.push([left + from, left + width]);
                }
                runs
            })
            .collect();
        Self { top, rows }
    }

    /// The runs of row `y`.
    pub fn row(&self, y: i32) -> &[[i32; 2]] {
        usize::try_from(y - self.top)
            .ok()
            .and_then(|index| self.rows.get(index))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether pixel `x`, `y` is in a run.
    pub fn contains(&self, x: i32, y: i32) -> bool {
        let row = self.row(y);
        let at = row.partition_point(|&[_, right]| right <= x);
        row.get(at).is_some_and(|&[left, _]| left <= x)
    }

    fn span(&self) -> std::ops::Range<i32> {
        self.top..self.top + self.rows.len() as i32
    }

    fn from_rows(top: i32, bottom: i32, mut row: impl FnMut(i32) -> Vec<[i32; 2]>) -> Self {
        Self {
            top,
            rows: (top..bottom.max(top)).map(&mut row).collect(),
        }
    }

    /// The pixels in both.
    pub fn intersect(&self, other: &Self) -> Self {
        let (a, b) = (self.span(), other.span());
        Self::from_rows(a.start.max(b.start), a.end.min(b.end), |y| {
            intersect(self.row(y), other.row(y))
        })
    }

    /// The pixels outside these whose left, right, upper or lower
    /// neighbour is inside.
    pub fn fringe(&self) -> Self {
        let span = self.span();
        Self::from_rows(span.start - 1, span.end + 1, |y| {
            let widened: Vec<[i32; 2]> = self
                .row(y)
                .iter()
                .map(|&[left, right]| [left - 1, right + 1])
                .collect();
            let around = union(&union(&widened, self.row(y - 1)), self.row(y + 1));
            subtract(&around, self.row(y))
        })
    }

    /// What a fill of `coverage` cut to `clip` draws: the pixels it covers,
    /// and with `antialias` the fringe around them, laid behind what is
    /// there (2.2.13's edge rule, ADR section 2); `None` for no fringe.
    pub fn fill(coverage: &Mask, clip: Option<&Mask>, antialias: bool) -> (Self, Option<Self>) {
        let covered = Self::from_mask(coverage);
        let clip = clip.map(Self::from_mask);
        let cut = |runs: Self| match &clip {
            Some(clip) => runs.intersect(clip),
            None => runs,
        };
        let fringe = antialias
            .then(|| cut(covered.fringe()))
            .filter(|fringe| !fringe.is_empty());
        (cut(covered), fringe)
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(Vec::is_empty)
    }

    /// Left, top, right, bottom of the pixels; `None` without any.
    pub fn bounds(&self) -> Option<[i32; 4]> {
        let mut bounds: Option<[i32; 4]> = None;
        for (index, runs) in self.rows.iter().enumerate() {
            let (Some(first), Some(last)) = (runs.first(), runs.last()) else {
                continue;
            };
            let y = self.top + index as i32;
            bounds = Some(
                bounds.map_or([first[0], y, last[1], y + 1], |[l, t, r, _]| {
                    [l.min(first[0]), t, r.max(last[1]), y + 1]
                }),
            );
        }
        bounds
    }

    /// Whether the pixels fill their bounds, so their outline is one
    /// rectangle.
    pub fn is_rectangle(&self) -> bool {
        let Some([left, top, right, bottom]) = self.bounds() else {
            return false;
        };
        (top..bottom).all(|y| self.row(y) == [[left, right]])
    }

    /// The outline of the pixels' squares, every loop with the pixels on its
    /// right, for the non-zero rule. Edges are only where pixels meet
    /// others, so a transformed path crosses as few tiles as its shape needs.
    pub fn path(&self) -> BezPath {
        let mut path = BezPath::new();
        let Some([left, top, right, bottom]) = self.bounds() else {
            return path;
        };
        let width = right - left;
        let row_bytes = Mask::row_bytes(width);
        let mut bits = vec![0u8; row_bytes * (bottom - top) as usize];
        for y in top..bottom {
            let row = &mut bits[(y - top) as usize * row_bytes..][..row_bytes];
            for &[from, to] in self.row(y) {
                set_bits(row, (from - left) as usize, (to - left) as usize);
            }
        }
        let mask = Mask {
            bounds: [left, top, width, bottom - top],
            bits: bits.into(),
        };
        for corners in mask.outline() {
            let mut corners = corners.iter().map(|&[x, y]| (f64::from(x), f64::from(y)));
            let Some(first) = corners.next() else {
                continue;
            };
            path.move_to(first);
            for corner in corners {
                path.line_to(corner);
            }
            path.close_path();
        }
        path
    }
}

/// Sets bits `from..to` of `row`, the highest bit of a byte first.
fn set_bits(row: &mut [u8], from: usize, to: usize) {
    let (first, last) = (from / 8, (to - 1) / 8);
    let head = 0xFFu8 >> (from % 8);
    let tail = 0xFFu8 << (7 - (to - 1) % 8);
    if first == last {
        row[first] |= head & tail;
        return;
    }
    row[first] |= head;
    row[first + 1..last].fill(0xFF);
    row[last] |= tail;
}

fn intersect(a: &[[i32; 2]], b: &[[i32; 2]]) -> Vec<[i32; 2]> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while i < a.len() && j < b.len() {
        let (left, right) = (a[i][0].max(b[j][0]), a[i][1].min(b[j][1]));
        if left < right {
            out.push([left, right]);
        }
        if a[i][1] < b[j][1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

fn union(a: &[[i32; 2]], b: &[[i32; 2]]) -> Vec<[i32; 2]> {
    let mut all: Vec<[i32; 2]> = a.iter().chain(b).copied().collect();
    all.sort_unstable();
    let mut out: Vec<[i32; 2]> = Vec::with_capacity(all.len());
    for run in all {
        match out.last_mut() {
            Some(last) if run[0] <= last[1] => last[1] = last[1].max(run[1]),
            _ => out.push(run),
        }
    }
    out
}

fn subtract(a: &[[i32; 2]], b: &[[i32; 2]]) -> Vec<[i32; 2]> {
    let mut out = Vec::new();
    for &[mut left, right] in a {
        for &[cut_left, cut_right] in b {
            if cut_right <= left || cut_left >= right {
                continue;
            }
            if cut_left > left {
                out.push([left, cut_left]);
            }
            left = left.max(cut_right);
        }
        if left < right {
            out.push([left, right]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A mask of the pixels `inside` picks within `bounds`.
    fn mask(bounds: [i32; 4], inside: impl Fn(i32, i32) -> bool) -> Mask {
        let [left, top, width, height] = bounds;
        let row_bytes = Mask::row_bytes(width);
        let mut bits = vec![0u8; row_bytes * height as usize];
        for row in 0..height {
            for column in 0..width {
                if inside(left + column, top + row) {
                    bits[row as usize * row_bytes + column as usize / 8] |= 0x80 >> (column % 8);
                }
            }
        }
        Mask {
            bounds,
            bits: Arc::from(bits),
        }
    }

    fn contains(runs: &Runs, x: i32, y: i32) -> bool {
        runs.row(y)
            .iter()
            .any(|&[left, right]| (left..right).contains(&x))
    }

    fn disc(x: i32, y: i32) -> bool {
        (x - 20) * (x - 20) + (y - 15) * (y - 15) < 120 || (x + y) % 7 == 0
    }

    fn ring(x: i32, y: i32) -> bool {
        let d = (x - 26) * (x - 26) + (y - 18) * (y - 18);
        (40..200).contains(&d)
    }

    #[test]
    fn a_moving_selection_keeps_the_source_coordinates_and_only_its_own_colours() {
        let mut source = vello_cpu::Pixmap::new(37, 25);
        for (i, pixel) in source
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            pixel.copy_from_slice(&[(i % 37) as u8, (i / 37) as u8, 127, 255]);
        }
        for mask in [mask([3, 2, 37, 29], disc), mask([-2, -3, 48, 52], ring)] {
            let runs = Runs::from_mask(&mask);
            for scale in [1, 2, 3, 4] {
                for [ox, oy] in [[0, 0], [2, 3], [12, 8]] {
                    let sampled = runs.isolated(&source, [ox as u32, oy as u32], scale as u32);
                    assert_eq!([sampled.width(), sampled.height()], [37, 25]);
                    let pixels = sampled.data_as_u8_slice().as_chunks::<4>().0;
                    let inside = |x, y| {
                        (0..37).contains(&x)
                            && (0..25).contains(&y)
                            && mask.contains(
                                (ox + x) * scale + scale / 2,
                                (oy + y) * scale + scale / 2,
                            )
                    };
                    for y in 0..25 {
                        for x in 0..37 {
                            let from = if inside(x, y) {
                                Some([x, y])
                            } else {
                                edge_sample(inside, x, y)
                            };
                            let expected =
                                from.map_or([0; 4], |[u, v]| [u as u8, v as u8, 127, 255]);
                            assert_eq!(
                                pixels[(y * 37 + x) as usize],
                                expected,
                                "at {x},{y}, {ox},{oy} 1/{scale}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn runs_hold_the_mask_bits() {
        let mask = mask([3, 2, 37, 29], disc);
        let runs = Runs::from_mask(&mask);
        for y in -2..40 {
            for x in -2..50 {
                assert_eq!(contains(&runs, x, y), mask.contains(x, y), "at {x}, {y}");
            }
        }
    }

    #[test]
    fn intersections_and_fringes_are_pixel_exact() {
        let a = Runs::from_mask(&mask([3, 2, 37, 29], disc));
        let b = Runs::from_mask(&mask([10, 5, 40, 30], ring));
        let both = a.intersect(&b);
        let fringe = a.fringe();
        for y in -3..42 {
            for x in -3..55 {
                let (in_a, in_b) = (contains(&a, x, y), contains(&b, x, y));
                assert_eq!(contains(&both, x, y), in_a && in_b, "both at {x}, {y}");
                let next = contains(&a, x - 1, y)
                    || contains(&a, x + 1, y)
                    || contains(&a, x, y - 1)
                    || contains(&a, x, y + 1);
                assert_eq!(contains(&fringe, x, y), !in_a && next, "fringe at {x}, {y}");
            }
        }
    }
}
