// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A layer surface on a grid of square tiles from the canvas origin. Only
//! the rectangle of tiles that strokes reach has pixels, and tiles inside it
//! that nothing reaches are marked empty and skipped.

use vello_cpu::Pixmap;

/// Premultiplied RGBA8.
pub type Pixel = [u8; 4];

/// A surface's pixels as they are kept.
pub(crate) struct Backing<'a> {
    /// Over the span of tiles reached.
    pub pixmap: &'a Pixmap,
    /// Where the pixmap starts.
    pub origin: [u32; 2],
    /// Which tiles of the grid hold anything, row by row.
    pub reached: &'a [bool],
    pub columns: u32,
    pub edge: u32,
}

/// The pixels of a surface that are not transparent, one bit each over the
/// tiles its pixels cover.
#[derive(Clone, Debug)]
pub struct Coverage {
    /// Of what is covered: left, top, right, bottom.
    bounds: [u32; 4],
    /// The pixel the first bit is of.
    origin: [u32; 2],
    /// Per row.
    words: usize,
    bits: Vec<u64>,
}

impl Coverage {
    /// Left, top, right, bottom.
    pub fn bounds(&self) -> [u32; 4] {
        self.bounds
    }

    pub fn covers(&self, x: u32, y: u32) -> bool {
        let [left, top, right, bottom] = self.bounds;
        if !(left..right).contains(&x) || !(top..bottom).contains(&y) {
            return false;
        }
        let at = (x - self.origin[0]) as usize;
        let row = (y - self.origin[1]) as usize;
        self.bits[row * self.words + at / 64] & (1 << (at % 64)) != 0
    }

    pub fn bytes(&self) -> usize {
        self.bits.len() * size_of::<u64>()
    }
}

#[derive(Clone, Debug)]
pub struct TiledSurface {
    size: [u32; 2],
    edge: u32,
    grid: [u32; 2],
    /// Tile columns and rows the pixels cover: left, top, right, bottom.
    span: [u32; 4],
    /// Covers `span`; `None` when nothing is drawn.
    pixmap: Option<Pixmap>,
    /// Row-major over the whole grid.
    reached: Vec<bool>,
}

impl TiledSurface {
    /// Transparent everywhere. `edge` must be a multiple of 4, so tiles line
    /// up with Vello's own tiles.
    pub fn new(size: [u32; 2], edge: u32) -> Self {
        assert!(edge >= 4 && edge.is_multiple_of(4));
        let grid = size.map(|length| length.div_ceil(edge));
        Self {
            size,
            edge,
            grid,
            span: [0; 4],
            pixmap: None,
            reached: vec![false; (grid[0] * grid[1]) as usize],
        }
    }

    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// The pixels that are not transparent, as left, top, right, bottom;
    /// `None` when all are. Only reached tiles count: the others' pixels
    /// in `pixmap` are not shown.
    pub fn painted(&self) -> Option<[u32; 4]> {
        let pixmap = self.pixmap.as_ref()?;
        let [left, top] = [self.span[0] * self.edge, self.span[1] * self.edge];
        let width = usize::from(pixmap.width());
        let edge = self.edge as usize;
        let mut found: Option<[u32; 4]> = None;
        for (y, row) in pixmap.data().chunks_exact(width).enumerate() {
            let tile_row = self.span[1] + (y / edge) as u32;
            for (index, part) in row.chunks(edge).enumerate() {
                let column = self.span[0] + index as u32;
                if !self.reached[(tile_row * self.grid[0] + column) as usize] {
                    continue;
                }
                let Some(first) = part.iter().position(|pixel| pixel.a != 0) else {
                    continue;
                };
                let last = part.iter().rposition(|pixel| pixel.a != 0).unwrap_or(first);
                let x = left + (index * edge) as u32;
                let span = [
                    x + first as u32,
                    top + y as u32,
                    x + last as u32 + 1,
                    top + y as u32 + 1,
                ];
                found = Some(match found {
                    Some([l, t, r, b]) => [
                        l.min(span[0]),
                        t.min(span[1]),
                        r.max(span[2]),
                        b.max(span[3]),
                    ],
                    None => span,
                });
            }
        }
        found.map(|[l, t, r, b]| {
            [
                l.min(self.size[0]),
                t.min(self.size[1]),
                r.min(self.size[0]),
                b.min(self.size[1]),
            ]
        })
    }

    /// Which pixels are not transparent, kept as one bit each, worked out
    /// on up to `threads` threads; `None` when all are. Only reached tiles
    /// count, as in `painted`.
    pub fn coverage(&self, threads: usize) -> Option<Coverage> {
        self.alpha_coverage(threads, false)
    }

    /// Inverted masks block only fully opaque pixels, including in sparse tiles.
    pub(crate) fn alpha_coverage(&self, threads: usize, opaque_only: bool) -> Option<Coverage> {
        let pixmap = self.pixmap.as_ref()?;
        let origin = [self.span[0] * self.edge, self.span[1] * self.edge];
        let width = usize::from(pixmap.width());
        let height = usize::from(pixmap.height());
        let words = width.div_ceil(64);
        let mut bits = vec![0_u64; words * height];
        // Thread start-up outweighs scanning about this many pixels.
        let found = if threads <= 1 || width * height <= 65_536 {
            self.cover_rows(0, pixmap.data(), &mut bits, width, opaque_only)
        } else {
            let per_thread = height.div_ceil(threads);
            let parts = pixmap
                .data()
                .chunks(per_thread * width)
                .zip(bits.chunks_mut(per_thread * words));
            std::thread::scope(|scope| {
                let bands: Vec<_> = parts
                    .enumerate()
                    .map(|(band, (pixels, lines))| {
                        scope.spawn(move || {
                            self.cover_rows(band * per_thread, pixels, lines, width, opaque_only)
                        })
                    })
                    .collect();
                bands
                    .into_iter()
                    .filter_map(|band| band.join().expect("a scan does not panic"))
                    .reduce(|[l, t, r, b], [left, top, right, bottom]| {
                        [l.min(left), t.min(top), r.max(right), b.max(bottom)]
                    })
            })
        };
        let [l, t, r, b] = found?;
        Some(Coverage {
            bounds: [
                l.min(self.size[0]),
                t.min(self.size[1]),
                r.min(self.size[0]),
                b.min(self.size[1]),
            ],
            origin,
            words,
            bits,
        })
    }

    /// Sets the bits in `lines` of the pixmap rows from `first` held in
    /// `pixels`, `width` wide; returns what they cover in surface pixels.
    fn cover_rows(
        &self,
        first: usize,
        pixels: &[vello_cpu::color::PremulRgba8],
        lines: &mut [u64],
        width: usize,
        opaque_only: bool,
    ) -> Option<[u32; 4]> {
        let origin = [self.span[0] * self.edge, self.span[1] * self.edge];
        let words = width.div_ceil(64);
        let edge = self.edge as usize;
        let mut found: Option<[u32; 4]> = None;
        let rows = pixels
            .chunks_exact(width)
            .zip(lines.chunks_exact_mut(words));
        for (y, (row, line)) in (first..).zip(rows) {
            for (word, pixels) in line.iter_mut().zip(row.chunks(64)) {
                *word = pixels.iter().enumerate().fold(0, |word, (at, pixel)| {
                    word | u64::from(if opaque_only {
                        pixel.a == 255
                    } else {
                        pixel.a != 0
                    }) << at
                });
            }
            let tile_row = self.span[1] + (y / edge) as u32;
            for column in self.span[0]..self.span[2] {
                if !self.reached[(tile_row * self.grid[0] + column) as usize] {
                    let from = (column - self.span[0]) as usize * edge;
                    clear_bits(line, from, (from + edge).min(width));
                }
            }
            let Some(first) = line.iter().position(|word| *word != 0) else {
                continue;
            };
            let last = line.iter().rposition(|word| *word != 0).unwrap_or(first);
            let left = first * 64 + line[first].trailing_zeros() as usize;
            let right = last * 64 + 64 - line[last].leading_zeros() as usize;
            let span = [
                origin[0] + left as u32,
                origin[1] + y as u32,
                origin[0] + right as u32,
                origin[1] + y as u32 + 1,
            ];
            found = Some(match found {
                Some([l, t, r, b]) => [
                    l.min(span[0]),
                    t.min(span[1]),
                    r.max(span[2]),
                    b.max(span[3]),
                ],
                None => span,
            });
        }
        found
    }

    pub fn edge(&self) -> u32 {
        self.edge
    }

    /// Columns and rows of tiles.
    pub fn grid(&self) -> [u32; 2] {
        self.grid
    }

    /// The rectangle of tiles its pixels cover (left, top, right, bottom);
    /// `None` when nothing is drawn.
    pub fn span(&self) -> Option<[u32; 4]> {
        self.pixmap.as_ref().map(|_| self.span)
    }

    /// Bytes of pixels held.
    pub fn bytes(&self) -> usize {
        self.pixmap.as_ref().map_or(0, |pixmap| {
            usize::from(pixmap.width()) * usize::from(pixmap.height()) * 4
        })
    }

    /// Tiles with something drawn in them.
    pub fn tile_count(&self) -> usize {
        self.reached.iter().filter(|reached| **reached).count()
    }

    /// The tiles that lie within `reach` pixels of the reached ones, as
    /// their span and which of the grid they are; `None` when none is
    /// reached.
    pub(crate) fn reached_around(&self, reach: usize) -> Option<([u32; 4], Vec<bool>)> {
        self.pixmap.as_ref()?;
        let tiles = reach.div_ceil(self.edge as usize) as u32;
        let mut around = vec![false; self.reached.len()];
        let mut span: Option<[u32; 4]> = None;
        for row in self.span[1]..self.span[3] {
            for column in self.span[0]..self.span[2] {
                if !self.reached[(row * self.grid[0] + column) as usize] {
                    continue;
                }
                let [left, top] = [column.saturating_sub(tiles), row.saturating_sub(tiles)];
                let right = (column + tiles + 1).min(self.grid[0]);
                let bottom = (row + tiles + 1).min(self.grid[1]);
                for y in top..bottom {
                    let from = (y * self.grid[0]) as usize;
                    around[from + left as usize..from + right as usize].fill(true);
                }
                span = Some(span.map_or([left, top, right, bottom], |was| {
                    [
                        was[0].min(left),
                        was[1].min(top),
                        was[2].max(right),
                        was[3].max(bottom),
                    ]
                }));
            }
        }
        span.map(|span| (span, around))
    }

    /// Every pixel held, over the span of tiles, one row after another.
    pub(crate) fn pixels_mut(&mut self) -> Option<&mut [Pixel]> {
        let pixmap = self.pixmap.as_mut()?;
        Some(pixmap.data_as_u8_slice_mut().as_chunks_mut::<4>().0)
    }

    /// The pixels of the reached tiles in `span` (tile left, top, right,
    /// bottom): where they start in the document and how large they are.
    pub fn area(&self, span: [u32; 4]) -> ([u32; 2], [u16; 2]) {
        let origin = [span[0] * self.edge, span[1] * self.edge];
        let extent = [
            ((span[2] * self.edge).min(self.size[0]) - origin[0]) as u16,
            ((span[3] * self.edge).min(self.size[1]) - origin[1]) as u16,
        ];
        (origin, extent)
    }

    /// Makes this surface empty and returns its pixmap for reuse.
    pub fn clear(&mut self) -> Option<Pixmap> {
        self.reached.fill(false);
        self.span = [0; 4];
        self.pixmap.take()
    }

    /// Takes `pixmap`, drawn over `span` (see `area`), with `reached` marking
    /// the tiles of the whole grid that hold anything.
    pub fn set(&mut self, span: [u32; 4], pixmap: Pixmap, reached: Vec<bool>) {
        let (_, extent) = self.area(span);
        assert_eq!([pixmap.width(), pixmap.height()], extent);
        assert_eq!(reached.len(), self.reached.len());
        self.span = span;
        self.pixmap = Some(pixmap);
        self.reached = reached;
    }

    /// Marks the tiles under `rect` (left, top, right, bottom pixels) as
    /// reached, growing the pixels to cover them; what is there stays.
    pub fn ensure(&mut self, rect: [u32; 4]) {
        let wanted = [
            rect[0] / self.edge,
            rect[1] / self.edge,
            rect[2].div_ceil(self.edge).min(self.grid[0]),
            rect[3].div_ceil(self.edge).min(self.grid[1]),
        ];
        if wanted[0] >= wanted[2] || wanted[1] >= wanted[3] {
            return;
        }
        for row in wanted[1]..wanted[3] {
            for column in wanted[0]..wanted[2] {
                self.reached[(row * self.grid[0] + column) as usize] = true;
            }
        }
        let span = match self.pixmap {
            Some(_) => [
                self.span[0].min(wanted[0]),
                self.span[1].min(wanted[1]),
                self.span[2].max(wanted[2]),
                self.span[3].max(wanted[3]),
            ],
            None => wanted,
        };
        if self.pixmap.is_some() && span == self.span {
            return;
        }
        let (origin, extent) = self.area(span);
        let mut grown = Pixmap::new(extent[0], extent[1]);
        if let Some(old) = self.pixmap.take() {
            let (old_origin, old_extent) = self.area(self.span);
            let width = usize::from(old_extent[0]) * 4;
            let target_row = usize::from(extent[0]) * 4;
            let target = grown.data_as_u8_slice_mut();
            for (y, line) in old.data_as_u8_slice().chunks_exact(width).enumerate() {
                let at = (old_origin[1] - origin[1]) as usize + y;
                let from = at * target_row + (old_origin[0] - origin[0]) as usize * 4;
                target[from..from + width].copy_from_slice(line);
            }
        }
        self.span = span;
        self.pixmap = Some(grown);
    }

    /// The rows of `rect`, which `ensure` covered, to change in place: each
    /// row's y and its pixels from `rect`'s left to right.
    pub fn rows_mut(&mut self, rect: [u32; 4]) -> impl Iterator<Item = (u32, &mut [Pixel])> {
        let (origin, extent) = self.area(self.span);
        let width = usize::from(extent[0]);
        let pixmap = self.pixmap.as_mut().expect("ensure covered the rows");
        let [left, top, right, bottom] = rect;
        assert!(left >= origin[0] && top >= origin[1]);
        assert!(right <= origin[0] + u32::from(extent[0]));
        assert!(bottom <= origin[1] + u32::from(extent[1]));
        pixmap
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .chunks_exact_mut(width)
            .enumerate()
            .skip((top - origin[1]) as usize)
            .take((bottom - top) as usize)
            .map(move |(row, line)| {
                (
                    origin[1] + row as u32,
                    &mut line[(left - origin[0]) as usize..(right - origin[0]) as usize],
                )
            })
    }

    /// The parts of pixel row `y` within `left..right` in reached tiles, as
    /// the x where each part starts and its pixels.
    pub fn row(&self, y: u32, left: u32, right: u32) -> impl Iterator<Item = (u32, &[Pixel])> {
        let row = y / self.edge;
        let pixmap = self
            .pixmap
            .as_ref()
            .filter(|_| (self.span[1]..self.span[3]).contains(&row));
        let (origin, extent) = self.area(self.span);
        let line = pixmap.map(|pixmap| {
            let width = usize::from(extent[0]);
            let from = (y - origin[1]) as usize * width;
            &pixmap.data_as_u8_slice().as_chunks::<4>().0[from..from + width]
        });
        let first = (left / self.edge).max(self.span[0]);
        let last = right.div_ceil(self.edge).min(self.span[2]);
        line.into_iter().flat_map(move |line| {
            (first..last).filter_map(move |column| {
                if !self.reached[(row * self.grid[0] + column) as usize] {
                    return None;
                }
                let tile_left = column * self.edge;
                let tile_right = (tile_left + self.edge).min(self.size[0]);
                let from = left.max(tile_left);
                let to = right.min(tile_right);
                Some((
                    from,
                    &line[(from - origin[0]) as usize..(to - origin[0]) as usize],
                ))
            })
        })
    }

    /// The pixels held, for reading many at random; `None` when nothing
    /// is drawn.
    pub(crate) fn backing(&self) -> Option<Backing<'_>> {
        let pixmap = self.pixmap.as_ref()?;
        let (origin, _) = self.area(self.span);
        Some(Backing {
            pixmap,
            origin,
            reached: &self.reached,
            columns: self.grid[0],
            edge: self.edge,
        })
    }

    /// The pixel at `x`, `y`, inside the surface; transparent where nothing
    /// reached.
    pub fn pixel(&self, x: u32, y: u32) -> Pixel {
        let [column, row] = [x / self.edge, y / self.edge];
        let Some(pixmap) = self.pixmap.as_ref() else {
            return [0; 4];
        };
        let [left, top, right, bottom] = self.span;
        if column < left
            || column >= right
            || row < top
            || row >= bottom
            || !self.reached[(row * self.grid[0] + column) as usize]
        {
            return [0; 4];
        }
        let index = (y - top * self.edge) as usize * usize::from(pixmap.width())
            + (x - left * self.edge) as usize;
        pixmap.data_as_u8_slice().as_chunks::<4>().0[index]
    }

    /// The whole surface as a pixmap.
    pub fn to_pixmap(&self) -> Pixmap {
        let [width, height] = self.size;
        let mut pixmap = Pixmap::new(width as u16, height as u16);
        let row_pixels = width as usize;
        let out = pixmap.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
        for y in 0..height {
            for (x, part) in self.row(y, 0, width) {
                let from = y as usize * row_pixels + x as usize;
                out[from..from + part.len()].copy_from_slice(part);
            }
        }
        pixmap
    }
}

/// Clears bits `from..to` of `line`.
fn clear_bits(line: &mut [u64], from: usize, to: usize) {
    let mut at = from;
    while at < to {
        let (word, bit) = (at / 64, at % 64);
        let count = (64 - bit).min(to - at);
        let mask = if count == 64 {
            u64::MAX
        } else {
            ((1 << count) - 1) << bit
        };
        line[word] &= !mask;
        at += count;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_what_the_reached_tiles_show_on_any_number_of_threads() {
        // Tiles not a multiple of 64 wide, and enough pixels to share out.
        let mut surface = TiledSurface::new([301, 260], 12);
        let span = [1, 1, 25, 21];
        let (_, extent) = surface.area(span);
        let mut piece = Pixmap::new(extent[0], extent[1]);
        for (index, pixel) in piece
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            let alpha = if index % 7 == 0 || index % 11 == 3 {
                9
            } else {
                0
            };
            *pixel = [alpha; 4];
        }
        // Unreached tiles hold pixels too, which are not shown.
        let [columns, rows] = surface.grid();
        let reached: Vec<bool> = (0..columns * rows)
            .map(|tile| {
                let [column, row] = [tile % columns, tile / columns];
                (span[0]..span[2]).contains(&column)
                    && (span[1]..span[3]).contains(&row)
                    && tile % 5 != 2
            })
            .collect();
        surface.set(span, piece, reached);
        for threads in [1, 2, 5, 8] {
            let coverage = surface.coverage(threads).expect("something shows");
            assert_eq!(
                Some(coverage.bounds()),
                surface.painted(),
                "{threads} threads"
            );
            for y in 0..260 {
                for x in 0..301 {
                    assert_eq!(
                        coverage.covers(x, y),
                        surface.pixel(x, y)[3] != 0,
                        "{x}, {y} on {threads} threads"
                    );
                }
            }
        }
        assert!(TiledSurface::new([301, 260], 12).coverage(4).is_none());
    }

    #[test]
    fn rows_come_from_the_reached_tiles() {
        let mut surface = TiledSurface::new([10, 6], 4);
        assert_eq!(surface.grid(), [3, 2]);
        // Pixels over tile columns 1..3 and rows 0..2, all but the tile at
        // column 1, row 0 reached.
        let span = [1, 0, 3, 2];
        let (origin, extent) = surface.area(span);
        assert_eq!((origin, extent), ([4, 0], [6, 6]));
        let mut piece = Pixmap::new(extent[0], extent[1]);
        for (index, pixel) in piece
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .enumerate()
        {
            *pixel = [1, 2, 3, index as u8 + 1];
        }
        let mut reached = vec![true; 6];
        reached[0] = false;
        reached[1] = false;
        surface.set(span, piece, reached);
        assert_eq!(surface.tile_count(), 4);
        // The unreached tile's pixels are not painted ones.
        assert_eq!(surface.painted(), Some([4, 0, 10, 6]));
        assert_eq!(TiledSurface::new([10, 6], 4).painted(), None);
        let parts: Vec<_> = surface
            .row(1, 2, 9)
            .map(|(x, part)| (x, part.len()))
            .collect();
        assert_eq!(parts, [(8, 1)]);
        let parts: Vec<_> = surface
            .row(5, 0, 10)
            .map(|(x, part)| (x, part[0][3]))
            .collect();
        assert_eq!(parts, [(4, 31), (8, 35)]);
        assert_eq!(surface.to_pixmap().data_as_u8_slice()[..4], [0; 4]);
        assert!(surface.clear().is_some());
        assert_eq!(surface.row(5, 0, 10).count(), 0);
    }

    #[test]
    fn ensuring_tiles_grows_the_pixels_and_keeps_them() {
        let mut surface = TiledSurface::new([12, 12], 4);
        surface.ensure([5, 5, 6, 6]);
        for (_, line) in surface.rows_mut([5, 5, 6, 6]) {
            line[0] = [9, 9, 9, 9];
        }
        assert_eq!(surface.tile_count(), 1);
        surface.ensure([0, 9, 2, 10]);
        assert_eq!(surface.tile_count(), 2);
        assert_eq!(surface.bytes(), 8 * 8 * 4);
        let pixmap = surface.to_pixmap();
        let at = |x: usize, y: usize| &pixmap.data_as_u8_slice()[(y * 12 + x) * 4..][..4];
        assert_eq!(at(5, 5), [9, 9, 9, 9]);
        assert_eq!(at(0, 9), [0, 0, 0, 0]);
        // Tiles in the grown area that nothing reached stay empty.
        assert_eq!(
            surface.row(5, 0, 12).map(|(x, _)| x).collect::<Vec<_>>(),
            [4]
        );
    }
}
