// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The built-in brushes and erasers, with 2.2.13's values
//! (`BrushPresetCatalog`, `EraserPresetCatalog`), and 3.0's pixel pencils and
//! erasers; the user's own brushes are presets too.

use crate::ops::BlendBrushMode;
use crate::store::{Brush, BrushEngine, TipShape};

/// A built-in preset for the Blend (`J`) tool.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlendPreset {
    pub id: &'static str,
    pub mode: BlendBrushMode,
    pub size: f32,
    pub strength: f32,
    pub stretch: f32,
    pub hardness: f32,
    pub spacing: f32,
    pub size_dynamics: f32,
}

pub const BLENDS: [BlendPreset; 3] = [
    BlendPreset {
        id: "blend-mix",
        mode: BlendBrushMode::Mix,
        size: 40.0,
        strength: 0.6,
        stretch: 0.7,
        hardness: 0.2,
        spacing: 0.15,
        size_dynamics: 0.35,
    },
    BlendPreset {
        id: "blend-blur",
        mode: BlendBrushMode::Blur,
        size: 36.0,
        strength: 0.55,
        stretch: 0.0,
        hardness: 0.15,
        spacing: 0.18,
        size_dynamics: 0.3,
    },
    BlendPreset {
        id: "blend-smear",
        mode: BlendBrushMode::Smear,
        size: 32.0,
        strength: 0.7,
        stretch: 0.75,
        hardness: 0.3,
        spacing: 0.12,
        size_dynamics: 0.4,
    },
];

pub fn find_blend(id: &str) -> Option<&'static BlendPreset> {
    BLENDS.iter().find(|preset| preset.id == id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Pen,
    Marker,
    Airbrush,
    Spray,
    Pixel,
    /// The user's own brushes (decisions.md section 3).
    Mine,
}

/// A preset's name in the settings: a built-in one's also names its
/// translation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PresetId {
    Builtin(&'static str),
    Mine(u32),
}

impl PresetId {
    const MINE: &'static str = "mine-";

    /// As the settings write it.
    pub fn key(self) -> String {
        match self {
            Self::Builtin(id) => id.to_owned(),
            Self::Mine(number) => format!("{}{number}", Self::MINE),
        }
    }

    /// The id `key` names: a built-in preset's, or one of the user's that
    /// may or may not exist.
    pub fn parse(key: &str) -> Option<Self> {
        if let Some(text) = key.strip_prefix(Self::MINE) {
            let number: u32 = text.parse().ok()?;
            // Only as `key` writes it, so each id has one key.
            return (number.to_string() == text).then_some(Self::Mine(number));
        }
        find(key).map(|preset| preset.id)
    }
}

impl std::fmt::Display for PresetId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.key())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// Stable, for settings and translations.
    pub id: PresetId,
    pub category: Category,
    pub brush: Brush,
    pub size: f32,
}

const fn line(opacity: f32, size_dynamics: f32, tip: TipShape) -> Brush {
    Brush {
        engine: BrushEngine::Line,
        tip,
        opacity,
        size_dynamics,
        ..Brush::DEFAULT
    }
}

const fn airbrush(
    opacity: f32,
    flow: f32,
    hardness: f32,
    spacing: f32,
    size_dynamics: f32,
    opacity_dynamics: f32,
) -> Brush {
    Brush {
        engine: BrushEngine::Airbrush,
        opacity,
        flow,
        hardness,
        spacing,
        size_dynamics,
        opacity_dynamics,
        ..Brush::DEFAULT
    }
}

#[allow(clippy::too_many_arguments)]
const fn spray(
    tip: TipShape,
    opacity: f32,
    flow: f32,
    spacing: f32,
    scatter: f32,
    particle_size: f32,
    density: f32,
    size_dynamics: f32,
    opacity_dynamics: f32,
    size_jitter: f32,
    animated_jitter: bool,
) -> Brush {
    Brush {
        engine: BrushEngine::Spray,
        tip,
        opacity,
        flow,
        spacing,
        scatter,
        particle_size,
        density,
        size_dynamics,
        opacity_dynamics,
        size_jitter,
        animated_jitter,
        ..Brush::DEFAULT
    }
}

/// A pixel pencil: full opacity and the same width at any pressure, in
/// blocks of whole pixels.
const PIXEL: Brush = Brush {
    engine: BrushEngine::Pixel,
    tip: TipShape::Square,
    size_dynamics: 0.0,
    opacity_dynamics: 0.0,
    antialias: false,
    ..Brush::DEFAULT
};

/// A pixel pencil whose blocks are the pixels inside a circle.
const ROUND_PIXEL: Brush = Brush {
    tip: TipShape::Round,
    ..PIXEL
};

const fn preset(id: &'static str, category: Category, brush: Brush, size: f32) -> Preset {
    Preset {
        id: PresetId::Builtin(id),
        category,
        brush,
        size,
    }
}

use Category::{Airbrush, Marker, Pen, Pixel, Spray};
use TipShape::{Round, Square};

pub const BRUSHES: [Preset; 19] = [
    preset("ink-pen", Pen, line(1.0, 0.8, Round), 6.0),
    preset("g-pen", Pen, line(1.0, 0.95, Round), 7.0),
    preset("round-pen", Pen, line(1.0, 0.6, Round), 8.0),
    preset("monoline", Pen, line(1.0, 0.0, Round), 6.0),
    preset("bold-ink", Pen, line(1.0, 0.35, Round), 16.0),
    preset("opaque-marker", Marker, line(0.92, 0.12, Square), 20.0),
    preset("transparent-marker", Marker, line(0.38, 0.05, Square), 28.0),
    preset("highlighter", Marker, line(0.22, 0.0, Square), 36.0),
    preset(
        "soft-airbrush",
        Airbrush,
        airbrush(0.9, 0.11, 0.0, 0.09, 0.15, 0.75),
        64.0,
    ),
    preset(
        "hard-airbrush",
        Airbrush,
        airbrush(0.95, 0.18, 0.72, 0.12, 0.25, 0.55),
        48.0,
    ),
    preset(
        "dense-airbrush",
        Airbrush,
        airbrush(1.0, 0.28, 0.35, 0.08, 0.2, 0.45),
        44.0,
    ),
    preset(
        "fine-mist",
        Airbrush,
        airbrush(0.75, 0.07, 0.12, 0.07, 0.05, 0.85),
        34.0,
    ),
    preset(
        "pixel-spray",
        Spray,
        spray(
            Square, 1.0, 0.55, 0.13, 0.9, 0.06, 1.4, 0.15, 0.65, 0.4, false,
        ),
        44.0,
    ),
    preset(
        "rough-spray",
        Spray,
        spray(
            Round, 0.9, 0.38, 0.14, 1.1, 0.11, 1.0, 0.2, 0.55, 0.85, false,
        ),
        58.0,
    ),
    preset(
        "dust-spray",
        Spray,
        spray(
            Square, 0.8, 0.28, 0.1, 1.25, 0.035, 2.4, 0.05, 0.8, 0.6, false,
        ),
        52.0,
    ),
    preset(
        "droplet-spray",
        Spray,
        spray(
            Round, 1.0, 0.68, 0.2, 1.2, 0.22, 0.35, 0.3, 0.35, 0.75, false,
        ),
        72.0,
    ),
    preset(
        "wobble-spray",
        Spray,
        spray(
            Square, 0.95, 0.48, 0.13, 1.0, 0.075, 1.2, 0.15, 0.65, 0.55, true,
        ),
        48.0,
    ),
    preset("pixel-pencil", Pixel, PIXEL, 1.0),
    preset("round-pixel-pencil", Pixel, ROUND_PIXEL, 8.0),
];

/// Hard, soft, kneaded, pixel and round pixel; their category is that of
/// their engine.
pub const ERASERS: [Preset; 5] = [
    preset(
        "hard-eraser",
        Pen,
        Brush {
            antialias: true,
            ..line(1.0, 0.8, Round)
        },
        6.0,
    ),
    preset(
        "soft-eraser",
        Airbrush,
        Brush {
            antialias: true,
            ..airbrush(0.9, 0.16, 0.0, 0.08, 0.25, 0.65)
        },
        64.0,
    ),
    preset(
        "kneaded-eraser",
        Spray,
        spray(
            Round, 0.72, 0.42, 0.1, 0.55, 0.13, 1.2, 0.3, 0.55, 0.65, false,
        ),
        48.0,
    ),
    preset("pixel-eraser", Pixel, PIXEL, 1.0),
    preset("round-pixel-eraser", Pixel, ROUND_PIXEL, 8.0),
];

/// The built-in brush or eraser with `id`.
pub fn find(id: &str) -> Option<&'static Preset> {
    BRUSHES
        .iter()
        .chain(&ERASERS)
        .find(|preset| matches!(preset.id, PresetId::Builtin(own) if own == id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::brush_in_range;

    #[test]
    fn every_preset_is_in_range_and_named_once() {
        let mut ids: Vec<_> = BRUSHES
            .iter()
            .chain(&ERASERS)
            .map(|preset| preset.id)
            .collect();
        for id in &ids {
            assert_eq!(PresetId::parse(&id.key()), Some(*id));
        }
        assert_eq!(PresetId::parse("mine-7"), Some(PresetId::Mine(7)));
        for bad in ["mine-07", "mine-", "mine-x", "nothing"] {
            assert_eq!(PresetId::parse(bad), None, "{bad}");
        }
        assert!(
            BRUSHES
                .iter()
                .chain(&ERASERS)
                .all(|preset| brush_in_range(&preset.brush))
        );
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), BRUSHES.len() + ERASERS.len());
        assert_eq!(find("wobble-spray").map(|preset| preset.size), Some(48.0));
    }

    #[test]
    fn pixel_mode_has_a_round_pencil_and_eraser() {
        for id in ["round-pixel-pencil", "round-pixel-eraser"] {
            let preset = find(id).unwrap();
            assert_eq!(preset.category, Pixel);
            assert_eq!(preset.brush.engine, BrushEngine::Pixel);
            assert_eq!(preset.brush.tip, Round);
            assert_eq!(
                Brush {
                    tip: Square,
                    ..preset.brush
                },
                find("pixel-pencil").unwrap().brush
            );
        }
    }
}
