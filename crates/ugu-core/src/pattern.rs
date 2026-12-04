// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Patterns a pen stroke or a fill can paint through: a tile of up to 8×8
//! pixels repeated from the layer's own pixel origin, which is the
//! document's for a layer without keys. Where the tile's bit is set the
//! stroke paints as without one; elsewhere it leaves the layer as it was.

/// A tile of `width` × `height` bits. Row `y` holds its pixels from the
/// highest bit, the left one, down; bits past the width, and rows past the
/// height, are clear, so two equal tiles compare equal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Pattern {
    pub width: u8,
    pub height: u8,
    pub rows: [u8; 8],
}

impl Pattern {
    pub const fn new(width: u8, height: u8, rows: [u8; 8]) -> Self {
        Self {
            width,
            height,
            rows,
        }
    }

    pub fn is_valid(&self) -> bool {
        let size = 1..=8;
        if !size.contains(&self.width) || !size.contains(&self.height) {
            return false;
        }
        let past_width = 0xFF_u8.checked_shr(u32::from(self.width)).unwrap_or(0);
        let height = usize::from(self.height);
        self.rows[..height].iter().all(|row| row & past_width == 0)
            && self.rows[height..].iter().all(|&row| row == 0)
    }

    /// Whether the pattern paints layer pixel `x`, `y`.
    #[inline]
    pub fn paints(&self, x: i32, y: i32) -> bool {
        let column = x.rem_euclid(i32::from(self.width));
        let row = y.rem_euclid(i32::from(self.height)) as usize;
        self.rows[row] & (0x80 >> column) != 0
    }
}

/// A pattern the app offers, named `pattern-` and its id in the interface
/// catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PatternPreset {
    pub id: &'static str,
    pub pattern: Pattern,
}

const fn preset(id: &'static str, width: u8, height: u8, rows: [u8; 8]) -> PatternPreset {
    PatternPreset {
        id,
        pattern: Pattern::new(width, height, rows),
    }
}

/// The NewfolderGames fork's sixteen, in its order.
pub const PATTERNS: [PatternPreset; 16] = [
    preset("dither-12", 4, 4, [0x80, 0, 0x20, 0, 0, 0, 0, 0]),
    preset("dither-25", 2, 2, [0x80, 0, 0, 0, 0, 0, 0, 0]),
    preset("checker-50", 2, 2, [0x80, 0x40, 0, 0, 0, 0, 0, 0]),
    preset("dither-75", 2, 2, [0xC0, 0x80, 0, 0, 0, 0, 0, 0]),
    preset("dither-87", 4, 4, [0x70, 0xF0, 0xD0, 0xF0, 0, 0, 0, 0]),
    preset("horizontal-2", 1, 2, [0x80, 0, 0, 0, 0, 0, 0, 0]),
    preset("vertical-2", 2, 1, [0x80, 0, 0, 0, 0, 0, 0, 0]),
    preset("diagonal-left", 4, 4, [0x10, 0x20, 0x40, 0x80, 0, 0, 0, 0]),
    preset("diagonal-right", 4, 4, [0x80, 0x40, 0x20, 0x10, 0, 0, 0, 0]),
    preset("crosshatch-4", 4, 4, [0xF0, 0x80, 0x80, 0x80, 0, 0, 0, 0]),
    preset("diagonal-cross", 4, 4, [0x80, 0x50, 0x20, 0x50, 0, 0, 0, 0]),
    preset("polka-4", 4, 4, [0x80, 0, 0, 0, 0, 0, 0, 0]),
    preset("halftone-4", 8, 8, [0xC0, 0xC0, 0, 0, 0x0C, 0x0C, 0, 0]),
    preset(
        "brick-8",
        8,
        8,
        [0xFF, 0x80, 0x80, 0x80, 0xFF, 0x08, 0x08, 0x08],
    ),
    preset("weave-4", 4, 4, [0xD0, 0x10, 0x70, 0x40, 0, 0, 0, 0]),
    preset(
        "stipple-8",
        8,
        8,
        [0x80, 0x08, 0x20, 0x01, 0x40, 0x10, 0x02, 0x04],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_valid_and_named_once() {
        let mut ids: Vec<&str> = PATTERNS.iter().map(|preset| preset.id).collect();
        for preset in PATTERNS {
            assert!(preset.pattern.is_valid(), "{}", preset.id);
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), PATTERNS.len());
        let tiles: std::collections::HashSet<Pattern> =
            PATTERNS.iter().map(|preset| preset.pattern).collect();
        assert_eq!(tiles.len(), PATTERNS.len());
    }

    #[test]
    fn a_pattern_repeats_from_the_origin_both_ways() {
        let checker = PATTERNS[2].pattern;
        for y in -5..6 {
            for x in -5..6 {
                assert_eq!(checker.paints(x, y), (x + y).rem_euclid(2) == 0, "{x}, {y}");
            }
        }
        let brick = PATTERNS[13].pattern;
        assert!(brick.paints(-8, 0) && brick.paints(7, 8));
        assert!(!brick.paints(-7, 1) && brick.paints(-8, 1));
        assert!(brick.paints(4, -3) && !brick.paints(0, -3));
    }

    #[test]
    fn a_pattern_has_a_size_and_no_bits_past_it() {
        let bits = [0x80, 0, 0, 0, 0, 0, 0, 0];
        assert!(Pattern::new(1, 1, bits).is_valid());
        assert!(Pattern::new(8, 8, [0xFF; 8]).is_valid());
        assert!(!Pattern::new(0, 1, bits).is_valid());
        assert!(!Pattern::new(1, 9, bits).is_valid());
        assert!(!Pattern::new(9, 1, bits).is_valid());
        assert!(!Pattern::new(2, 2, [0x20, 0, 0, 0, 0, 0, 0, 0]).is_valid());
        assert!(!Pattern::new(2, 2, [0x80, 0, 0x80, 0, 0, 0, 0, 0]).is_valid());
    }
}
