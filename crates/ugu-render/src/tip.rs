// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Image brush tips: a stored image's alpha, halved again and again, read
//! at any size and turn by the dab painter (decisions.md section 3).

use std::sync::{Arc, Mutex};

use ugu_core::ops::AssetId;
use ugu_core::store::Asset;

/// A tip's alpha at its own size and at each halving, down to one texel.
#[derive(PartialEq)]
pub struct Tip {
    levels: Vec<Level>,
}

/// Texel `n` of a level covers texels `2n` and `2n + 1` of the one before
/// it, the second of which may lie past that level's edge and count as
/// clear; so on every level a texel spans `2^level` texels of the first.
#[derive(PartialEq)]
struct Level {
    size: [usize; 2],
    alpha: Vec<u8>,
}

impl std::fmt::Debug for Tip {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tip({:?})", self.size())
    }
}

impl Tip {
    /// A tip of `alpha`, rows of `size[0]` from the top; empty without
    /// texels.
    pub fn new(size: [usize; 2], alpha: Vec<u8>) -> Self {
        assert_eq!(alpha.len(), size[0] * size[1]);
        if size.contains(&0) {
            return Self::empty();
        }
        let mut levels = vec![Level { size, alpha }];
        while let Some(last) = levels.last().filter(|level| level.size != [1, 1]) {
            levels.push(last.halved());
        }
        Self { levels }
    }

    /// A tip that covers nothing, for an image that cannot be decoded.
    pub(crate) fn empty() -> Self {
        Self { levels: Vec::new() }
    }

    /// Width and height in texels; zero for an empty tip.
    pub fn size(&self) -> [usize; 2] {
        self.levels.first().map_or([0, 0], |level| level.size)
    }

    /// The tip drawn `scale` pixels to a texel: which levels to read and how
    /// far towards the second, so that a texel of the first is about a pixel.
    pub fn levels_for(&self, scale: f32) -> (usize, usize, f32) {
        let last = self.levels.len().saturating_sub(1);
        let level = (1.0 / scale).log2().clamp(0.0, last as f32);
        let lower = level.floor() as usize;
        (lower, (lower + 1).min(last), level - lower as f32)
    }

    /// Coverage out of 255 at `[u, v]` in texels of the first level, read
    /// between `levels` as `levels_for` gives them.
    #[inline]
    pub fn coverage(&self, [u, v]: [f32; 2], (lower, upper, towards): (usize, usize, f32)) -> f32 {
        let near = self.levels[lower].bilinear(u, v, lower);
        if towards == 0.0 {
            return near;
        }
        let far = self.levels[upper].bilinear(u, v, upper);
        near + (far - near) * towards
    }
}

impl Level {
    fn halved(&self) -> Self {
        let [width, height] = self.size;
        let size = [width.div_ceil(2), height.div_ceil(2)];
        let at = |x: usize, y: usize| {
            if x < width && y < height {
                u16::from(self.alpha[y * width + x])
            } else {
                0
            }
        };
        let mut alpha = Vec::with_capacity(size[0] * size[1]);
        for y in 0..size[1] {
            for x in 0..size[0] {
                let sum = at(2 * x, 2 * y)
                    + at(2 * x + 1, 2 * y)
                    + at(2 * x, 2 * y + 1)
                    + at(2 * x + 1, 2 * y + 1);
                alpha.push(((sum + 2) / 4) as u8);
            }
        }
        Self { size, alpha }
    }

    /// Between the four texels around `[u, v]`, given in texels of the first
    /// level, each read at the nearest edge texel when past it.
    #[inline]
    fn bilinear(&self, u: f32, v: f32, level: usize) -> f32 {
        let step = (1u32 << level) as f32;
        let [width, height] = self.size;
        let x = u / step - 0.5;
        let y = v / step - 0.5;
        let [left, top] = [x.floor(), y.floor()];
        let [fx, fy] = [x - left, y - top];
        let column = |at: f32| (at.max(0.0) as usize).min(width - 1);
        let row = |at: f32| (at.max(0.0) as usize).min(height - 1) * width;
        let [x0, x1] = [column(left), column(left + 1.0)];
        let [y0, y1] = [row(top), row(top + 1.0)];
        let texel = |row: usize, column: usize| f32::from(self.alpha[row + column]);
        let above = texel(y0, x0) + (texel(y0, x1) - texel(y0, x0)) * fx;
        let below = texel(y1, x0) + (texel(y1, x1) - texel(y1, x0)) * fx;
        above + (below - above) * fy
    }
}

/// Tips last decoded, newest last. Every renderer and the stroke being
/// drawn read the same tip from here, and an asset never changes once
/// stored, so its id names it.
static DECODED: Mutex<Vec<(AssetId, Arc<Tip>)>> = Mutex::new(Vec::new());
/// More than a document's strokes are likely to use at once.
const KEPT: usize = 16;

/// The tip `asset`, stored as `id`, is. An image that cannot be decoded,
/// which validation should have kept out, gives a tip that covers nothing.
pub fn of(id: AssetId, asset: &Asset) -> Arc<Tip> {
    let lock = || DECODED.lock().expect("no panic while holding it");
    {
        let mut decoded = lock();
        if let Some(index) = decoded.iter().position(|(kept, _)| *kept == id) {
            let entry = decoded.remove(index);
            let tip = entry.1.clone();
            decoded.push(entry);
            return tip;
        }
    }
    // Decoded without the lock, so other strokes are not held up.
    let tip = Arc::new(match crate::image::decode(asset) {
        Ok(pixmap) => {
            let size = [pixmap.width(), pixmap.height()].map(usize::from);
            let alpha = pixmap
                .data_as_u8_slice()
                .chunks(4)
                .map(|pixel| pixel[3])
                .collect();
            Tip::new(size, alpha)
        }
        Err(error) => {
            tracing::warn!(%error, "a brush tip is left out");
            Tip::empty()
        }
    });
    let mut decoded = lock();
    if !decoded.iter().any(|(kept, _)| *kept == id) {
        decoded.push((id, tip.clone()));
        if decoded.len() > KEPT {
            decoded.remove(0);
        }
    }
    tip
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A 24×12 tip: a solid disc on the left, a fainter bar on the right,
    /// so that its turn shows.
    pub(crate) fn sample_asset() -> (AssetId, Asset) {
        let rgba: Vec<u8> = (0..12)
            .flat_map(|y| {
                (0..24).flat_map(move |x| {
                    let disc = (f64::from(x) - 5.5).hypot(f64::from(y) - 5.5) <= 5.5;
                    let bar = x >= 14 && (4..8).contains(&y);
                    let alpha = if disc {
                        255
                    } else if bar {
                        120
                    } else {
                        0
                    };
                    [0, 0, 0, alpha]
                })
            })
            .collect();
        ugu_io::import::from_rgba([24, 12], rgba, [24, 12]).unwrap()
    }

    #[test]
    fn a_tip_without_texels_covers_nothing() {
        for size in [[0, 4], [3, 0], [0, 0]] {
            assert_eq!(Tip::new(size, Vec::new()).size(), [0, 0]);
        }
    }

    #[test]
    fn each_level_halves_the_one_before_down_to_one_texel() {
        let tip = Tip::new([5, 3], vec![255; 15]);
        let sizes: Vec<_> = tip.levels.iter().map(|level| level.size).collect();
        assert_eq!(sizes, [[5, 3], [3, 2], [2, 1], [1, 1]]);
        // The last column of the second level has one texel of five in it.
        assert_eq!(tip.levels[1].alpha, [255, 255, 128, 128, 128, 64]);
    }

    #[test]
    fn a_texel_s_middle_reads_its_own_alpha() {
        let tip = Tip::new([2, 2], vec![0, 100, 200, 40]);
        let one = tip.levels_for(1.0);
        assert_eq!(one, (0, 1, 0.0));
        assert_eq!(tip.coverage([0.5, 0.5], one), 0.0);
        assert_eq!(tip.coverage([1.5, 1.5], one), 40.0);
        assert_eq!(tip.coverage([1.0, 0.5], one), 50.0);
        // Past the edge, the edge texel.
        assert_eq!(tip.coverage([9.0, 0.5], one), 100.0);
        // Drawn at a quarter: the one texel of the last level.
        let small = tip.levels_for(0.25);
        assert_eq!(small, (1, 1, 0.0));
        assert_eq!(tip.coverage([1.0, 1.0], small), 85.0);
    }
}
