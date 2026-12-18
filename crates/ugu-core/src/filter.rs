// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Filter layers: a gradient map or a screentone over what the layers
//! below them in the same group put together. Every value is a whole
//! number, so each CPU gives the same bytes (docs/rust/decisions.md
//! section 2). Positions, lightness and coverage run from 0 to `UNIT`.
//!
//! A filter keeps the coverage of what it changes: it lays its colour over
//! each pixel's own colour and keeps the pixel's alpha.

use crate::ops::Rgba8;

pub const UNIT: u32 = 1 << 16;

pub mod limits {
    pub const STOPS: std::ops::RangeInclusive<usize> = 2..=32;
    pub const OVERALL_LEVELS: std::ops::RangeInclusive<u8> = 2..=64;
    pub const SEGMENT_STEPS: std::ops::RangeInclusive<u8> = 1..=32;
    pub const TONE_SIZE: std::ops::RangeInclusive<u8> = 2..=64;
    pub const TONE_ANGLE: std::ops::RangeInclusive<i8> = -90..=90;
    pub const HUE: std::ops::RangeInclusive<i16> = -180..=180;
    pub const PERCENT: std::ops::RangeInclusive<i16> = -100..=100;
    /// Gamma in hundredths: 10 = 0.10, 100 = 1.00, 999 = 9.99.
    pub const GAMMA: std::ops::RangeInclusive<u16> = 10..=999;
    pub const CURVE_POINTS: std::ops::RangeInclusive<usize> = 2..=16;
    /// Gaussian blur radius in tenths of a pixel: 1 = 0.1 px, 640 = 64.0 px.
    pub const BLUR_RADIUS: std::ops::RangeInclusive<u16> = 1..=640;
}

/// A colour at a place along a gradient, from 0 to `UNIT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stop {
    pub at: u32,
    pub color: Rgba8,
}

/// Stops in order of place; two at one place make a hard edge.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Gradient {
    pub stops: Vec<Stop>,
}

/// How a gradient's colours are cut into flat bands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Quantize {
    Smooth,
    /// This many evenly spaced places over the whole gradient.
    Overall(u8),
    /// This many steps between each pair of stops.
    PerSegment(u8),
}

/// The pattern that picks between the two bands a pixel lies between. Each
/// is a threshold that depends only on the pixel's place, so rows can be
/// worked on apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dither {
    /// The nearer band.
    None,
    Checker,
    /// Horizontal lines.
    Lines,
    Diagonal,
    Crosshatch,
    /// Clustered dots.
    Halftone,
    Bayer2,
    Bayer4,
    Bayer8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneShape {
    Dot,
    Square,
    Line,
    Cross,
    /// An ordered Bayer pattern, square to the canvas.
    Bayer,
}

/// Ink in a pattern that covers more of each cell where the picture is
/// darker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screentone {
    pub shape: ToneShape,
    /// A cell's edge in document pixels.
    pub size: u8,
    /// Degrees, clockwise on screen; Bayer ignores it.
    pub angle: i8,
    pub ink: Rgba8,
    /// Laid where there is no ink; `None` leaves the picture there.
    pub paper: Option<Rgba8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HueSaturation {
    /// -180..=180 degrees.
    pub hue: i16,
    /// -100..=100%.
    pub saturation: i16,
    /// -100..=100%.
    pub luminosity: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrightnessContrast {
    /// -100..=100.
    pub brightness: i16,
    /// -100..=100.
    pub contrast: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelCorrection {
    pub in_black: u8,
    pub in_white: u8,
    /// Hundredths, 10..=999 (100 = 1.0).
    pub gamma: u16,
    pub out_black: u8,
    pub out_white: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToneCurve {
    pub master: Vec<[u8; 2]>,
    pub red: Vec<[u8; 2]>,
    pub green: Vec<[u8; 2]>,
    pub blue: Vec<[u8; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorBalance {
    /// Cyan-Red, Magenta-Green, Yellow-Blue (-100..=100).
    pub shadows: [i16; 3],
    pub midtones: [i16; 3],
    pub highlights: [i16; 3],
    pub preserve_luminosity: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Each pixel's lightness picks a colour of the gradient.
    GradientMap {
        gradient: Gradient,
        quantize: Quantize,
        dither: Dither,
    },
    Screentone(Screentone),
    HueSaturation(HueSaturation),
    BrightnessContrast(BrightnessContrast),
    LevelCorrection(LevelCorrection),
    ToneCurve(ToneCurve),
    ColorBalance(ColorBalance),
    /// Separable Gaussian blur; `radius` is in tenths of a pixel (1..=640).
    GaussianBlur {
        radius: u16,
    },
}

impl Gradient {
    pub fn is_valid(&self) -> bool {
        limits::STOPS.contains(&self.stops.len())
            && self.stops.iter().all(|stop| stop.at <= UNIT)
            && self.stops.is_sorted_by_key(|stop| stop.at)
    }

    /// The premultiplied colour at `at`, each channel from 0 to 255², with
    /// alpha weighting the mix so a transparent stop adds no grey.
    pub fn at(&self, at: u32) -> [u32; 4] {
        let stops = &self.stops;
        let first = &stops[0];
        let last = &stops[stops.len() - 1];
        if at <= first.at {
            return premultiplied(first);
        }
        if at >= last.at {
            return premultiplied(last);
        }
        // The last stop at or before `at`, so a hard edge shows its later
        // colour at its place.
        let index = stops.partition_point(|stop| stop.at <= at) - 1;
        between(&stops[index], &stops[index + 1], at)
    }

    /// Adds a stop at `at` (0 to `UNIT`) with the colour the gradient has
    /// there, after any already there; its index, or `None` at the limit.
    pub fn insert(&mut self, at: u32) -> Option<usize> {
        assert!(at <= UNIT, "a stop at {at}");
        if self.stops.len() >= *limits::STOPS.end() {
            return None;
        }
        let [r, g, b, a] = self.at(at);
        let alpha = (a + 127) / 255;
        let straight = |channel: u32| match alpha {
            0 => 0,
            _ => ((channel + alpha / 2) / alpha).min(255) as u8,
        };
        let color = Rgba8([straight(r), straight(g), straight(b), alpha as u8]);
        Some(self.place(Stop { at, color }))
    }

    /// Moves stop `index` to `at`, after any already there; its new index.
    pub fn move_stop(&mut self, index: usize, at: u32) -> usize {
        assert!(at <= UNIT, "a stop at {at}");
        let stop = self.stops.remove(index);
        self.place(Stop { at, ..stop })
    }

    /// Takes stop `index` out unless that would leave too few.
    pub fn remove(&mut self, index: usize) -> bool {
        if self.stops.len() <= *limits::STOPS.start() {
            return false;
        }
        self.stops.remove(index);
        true
    }

    fn place(&mut self, stop: Stop) -> usize {
        let index = self.stops.partition_point(|each| each.at <= stop.at);
        self.stops.insert(index, stop);
        index
    }

    /// The colour of each band `quantize` cuts the gradient into: the
    /// levels over the whole of it, or each segment's steps in turn.
    pub(crate) fn bands(&self, quantize: Quantize) -> Vec<[u32; 4]> {
        let places = self.band_places(quantize);
        match quantize {
            // From the segment's own stops: at a hard edge the gradient
            // already has the next segment's colour.
            Quantize::PerSegment(steps) => self
                .stops
                .windows(2)
                .zip(places.chunks(usize::from(steps) + 1))
                .flat_map(|(pair, places)| places.iter().map(|&at| between(&pair[0], &pair[1], at)))
                .collect(),
            Quantize::Smooth | Quantize::Overall(_) => {
                places.into_iter().map(|at| self.at(at)).collect()
            }
        }
    }

    /// Where each of `bands` lies, in the same order.
    pub(crate) fn band_places(&self, quantize: Quantize) -> Vec<u32> {
        match quantize {
            Quantize::Smooth => Vec::new(),
            Quantize::Overall(levels) => {
                let steps = u32::from(levels) - 1;
                (0..=steps).map(|level| place(level, steps)).collect()
            }
            Quantize::PerSegment(steps) => {
                let steps = u32::from(steps);
                self.stops
                    .windows(2)
                    .flat_map(|pair| {
                        let (from, span) = (pair[0].at, pair[1].at - pair[0].at);
                        (0..=steps).map(move |level| {
                            let share = u64::from(place(level, steps));
                            // At the next stop's place, its own colour.
                            from + ((share * u64::from(span)) >> 16) as u32
                        })
                    })
                    .collect()
            }
        }
    }

    /// The premultiplied colour (each channel 0 to 255²) at `at` cut into
    /// `bands` as `quantize` says, the upper of the two bands it lies
    /// between at or past `threshold` (0 to `UNIT`).
    pub(crate) fn banded(
        &self,
        quantize: Quantize,
        bands: &[[u32; 4]],
        at: u32,
        threshold: u32,
    ) -> [u32; 4] {
        match quantize {
            Quantize::Smooth => self.at(at),
            Quantize::Overall(levels) => {
                bands[level(at, u32::from(levels) - 1, threshold) as usize]
            }
            Quantize::PerSegment(steps) => {
                let stops = &self.stops;
                if at <= stops[0].at || at >= stops[stops.len() - 1].at {
                    self.at(at)
                } else {
                    let index = stops.partition_point(|stop| stop.at <= at) - 1;
                    let (from, to) = (stops[index].at, stops[index + 1].at);
                    let share = ((u64::from(at - from) << 16) / u64::from(to - from)) as u32;
                    let steps = u32::from(steps);
                    let band = level(share, steps, threshold);
                    bands[index * (steps as usize + 1) + band as usize]
                }
            }
        }
    }
}

fn premultiplied(stop: &Stop) -> [u32; 4] {
    let [r, g, b, a] = stop.color.0.map(u32::from);
    [r * a, g * a, b * a, a * 255]
}

/// The premultiplied colour at `at`, from `from.at` to `to.at`, between two
/// neighbouring stops; `to`'s where they share a place.
fn between(from: &Stop, to: &Stop, at: u32) -> [u32; 4] {
    let [a, b] = [premultiplied(from), premultiplied(to)];
    if to.at == from.at {
        return b;
    }
    let weight = (u64::from(at - from.at) * u64::from(UNIT) / u64::from(to.at - from.at)) as i64;
    std::array::from_fn(|channel| {
        let (a, b) = (i64::from(a[channel]), i64::from(b[channel]));
        (a + ((b - a) * weight + i64::from(UNIT / 2)).div_euclid(i64::from(UNIT))) as u32
    })
}

/// Where `level` of `steps` lies, from 0 to `UNIT`.
fn place(level: u32, steps: u32) -> u32 {
    ((u64::from(level) * u64::from(UNIT)) / u64::from(steps)) as u32
}

/// The band `share` (0 to `UNIT`) of `steps` lies in, the upper one at or
/// past `threshold`.
fn level(share: u32, steps: u32, threshold: u32) -> u32 {
    let scaled = u64::from(share) * u64::from(steps);
    let level = (scaled >> 16) as u32;
    level + u32::from(level < steps && (scaled as u32 & (UNIT - 1)) >= threshold)
}

impl Quantize {
    pub fn is_valid(self) -> bool {
        match self {
            Self::Smooth => true,
            Self::Overall(levels) => limits::OVERALL_LEVELS.contains(&levels),
            Self::PerSegment(steps) => limits::SEGMENT_STEPS.contains(&steps),
        }
    }
}

impl Effect {
    /// What a new gradient map starts as: black to white, which leaves a
    /// picture in greys.
    pub fn new_gradient_map() -> Self {
        Self::GradientMap {
            gradient: Gradient {
                stops: vec![
                    Stop {
                        at: 0,
                        color: Rgba8([0, 0, 0, 255]),
                    },
                    Stop {
                        at: UNIT,
                        color: Rgba8([255, 255, 255, 255]),
                    },
                ],
            },
            quantize: Quantize::Smooth,
            dither: Dither::None,
        }
    }

    /// What a new screentone starts as: black dots 8 pixels apart at 45°,
    /// as printed comics turn black screens, on white paper.
    pub fn new_screentone() -> Self {
        Self::Screentone(Screentone {
            shape: ToneShape::Dot,
            size: 8,
            angle: 45,
            ink: Rgba8([0, 0, 0, 255]),
            paper: Some(Rgba8([255, 255, 255, 255])),
        })
    }

    pub fn new_hue_saturation() -> Self {
        Self::HueSaturation(HueSaturation {
            hue: 0,
            saturation: 0,
            luminosity: 0,
        })
    }

    pub fn new_brightness_contrast() -> Self {
        Self::BrightnessContrast(BrightnessContrast {
            brightness: 0,
            contrast: 0,
        })
    }

    pub fn new_level_correction() -> Self {
        Self::LevelCorrection(LevelCorrection {
            in_black: 0,
            in_white: 255,
            gamma: 100,
            out_black: 0,
            out_white: 255,
        })
    }

    pub fn new_tone_curve() -> Self {
        let identity = vec![[0, 0], [255, 255]];
        Self::ToneCurve(ToneCurve {
            master: identity.clone(),
            red: identity.clone(),
            green: identity.clone(),
            blue: identity,
        })
    }

    pub fn new_color_balance() -> Self {
        Self::ColorBalance(ColorBalance {
            shadows: [0, 0, 0],
            midtones: [0, 0, 0],
            highlights: [0, 0, 0],
            preserve_luminosity: true,
        })
    }

    pub fn new_gaussian_blur() -> Self {
        Self::GaussianBlur { radius: 40 }
    }

    /// Whether this effect needs the extended-filter format feature (added after 3.9.2).
    pub fn is_extended(&self) -> bool {
        !matches!(self, Self::GradientMap { .. } | Self::Screentone(_))
    }

    pub fn is_valid(&self) -> bool {
        match self {
            Self::GradientMap {
                gradient, quantize, ..
            } => gradient.is_valid() && quantize.is_valid(),
            Self::Screentone(tone) => {
                limits::TONE_SIZE.contains(&tone.size) && limits::TONE_ANGLE.contains(&tone.angle)
            }
            Self::HueSaturation(hsl) => {
                limits::HUE.contains(&hsl.hue)
                    && limits::PERCENT.contains(&hsl.saturation)
                    && limits::PERCENT.contains(&hsl.luminosity)
            }
            Self::BrightnessContrast(bc) => {
                limits::PERCENT.contains(&bc.brightness) && limits::PERCENT.contains(&bc.contrast)
            }
            Self::LevelCorrection(lv) => {
                lv.in_black < lv.in_white && limits::GAMMA.contains(&lv.gamma)
            }
            Self::ToneCurve(tc) => {
                valid_curve(&tc.master)
                    && valid_curve(&tc.red)
                    && valid_curve(&tc.green)
                    && valid_curve(&tc.blue)
            }
            Self::ColorBalance(cb) => cb
                .shadows
                .iter()
                .chain(&cb.midtones)
                .chain(&cb.highlights)
                .all(|v| limits::PERCENT.contains(v)),
            Self::GaussianBlur { radius } => limits::BLUR_RADIUS.contains(radius),
        }
    }

    /// The effect ready to apply to surfaces drawn at 1/`shrink` of the
    /// canvas size: a tone's cells and blur radius shrink with them.
    pub fn kernel(&self, shrink: u32) -> Kernel {
        match self {
            Self::GradientMap {
                gradient,
                quantize,
                dither,
            } => Kernel::Map {
                bands: gradient.bands(*quantize),
                gradient: gradient.clone(),
                quantize: *quantize,
                thresholds: Thresholds::of(*dither),
            },
            Self::Screentone(tone) => {
                let (sin, cos) = sin_cos(tone.angle);
                let order = match tone.size {
                    8.. => 8,
                    4..8 => 4,
                    _ => 2,
                };
                Kernel::Tone {
                    shape: tone.shape,
                    cell: i64::from(tone.size) << 16,
                    sin,
                    cos,
                    bayer: Thresholds::bayer(order),
                    ink: tone.ink,
                    paper: tone.paper,
                }
                .shrunk(shrink)
            }
            Self::HueSaturation(hsl) => Kernel::HueSaturation(*hsl),
            Self::BrightnessContrast(bc) => {
                let lut = brightness_contrast_lut(*bc);
                Kernel::ChannelLut(Box::new([lut, lut, lut]))
            }
            Self::LevelCorrection(lv) => {
                let lut = level_lut(*lv);
                Kernel::ChannelLut(Box::new([lut, lut, lut]))
            }
            Self::ToneCurve(tc) => {
                let master = curve_lut(&tc.master);
                let compose = |channel: &[[u8; 2]]| {
                    let ch = curve_lut(channel);
                    std::array::from_fn(|i| master[usize::from(ch[i])])
                };
                Kernel::ChannelLut(Box::new([
                    compose(&tc.red),
                    compose(&tc.green),
                    compose(&tc.blue),
                ]))
            }
            Self::ColorBalance(cb) => Kernel::ColorBalance(*cb),
            Self::GaussianBlur { radius } => {
                let shrunk_tenths = (u32::from(*radius) / shrink.max(1)).max(1) as u16;
                Kernel::Blur {
                    radius: shrunk_tenths,
                    weights: gaussian_weights(shrunk_tenths),
                }
            }
        }
    }
}

pub fn valid_curve(points: &[[u8; 2]]) -> bool {
    limits::CURVE_POINTS.contains(&points.len())
        && points.windows(2).all(|pair| pair[0][0] < pair[1][0])
}

fn brightness_contrast_lut(bc: BrightnessContrast) -> [u8; 256] {
    // Integer/deterministic S-shaped or linear CSP-style brightness/contrast.
    // Brightness shifts by `brightness * 255 / 200`; contrast scales around 127.5.
    let shift = f64::from(bc.brightness) * 1.275;
    let c = f64::from(bc.contrast);
    let factor = if c >= 0.0 {
        259.0 * (c * 2.55 + 255.0) / (255.0 * (259.0 - c * 2.55))
    } else {
        (100.0 + c) / 100.0
    };
    std::array::from_fn(|i| {
        let v = (f64::from(i as u8) + shift - 127.5) * factor + 127.5;
        v.round().clamp(0.0, 255.0) as u8
    })
}

fn level_lut(lv: LevelCorrection) -> [u8; 256] {
    let in_min = f64::from(lv.in_black);
    let in_span = f64::from(lv.in_white.saturating_sub(lv.in_black).max(1));
    let inv_gamma = 100.0 / f64::from(lv.gamma.max(10));
    let out_min = f64::from(lv.out_black);
    let out_span = f64::from(lv.out_white) - out_min;
    std::array::from_fn(|i| {
        let t = ((f64::from(i as u8) - in_min) / in_span).clamp(0.0, 1.0);
        let mapped = out_min + t.powf(inv_gamma) * out_span;
        mapped.round().clamp(0.0, 255.0) as u8
    })
}

/// Evaluates monotone cubic Hermite (Fritsch-Carlson) spline through sorted
/// control points into a 256-entry LUT.
pub fn curve_lut(points: &[[u8; 2]]) -> [u8; 256] {
    if points.len() < 2 {
        return std::array::from_fn(|i| i as u8);
    }
    let n = points.len();
    let xs: Vec<f64> = points.iter().map(|p| f64::from(p[0])).collect();
    let ys: Vec<f64> = points.iter().map(|p| f64::from(p[1])).collect();
    let mut slopes = vec![0.0; n - 1];
    for i in 0..n - 1 {
        let dx = (xs[i + 1] - xs[i]).max(1.0);
        slopes[i] = (ys[i + 1] - ys[i]) / dx;
    }
    let mut tangents = vec![0.0; n];
    tangents[0] = slopes[0];
    tangents[n - 1] = slopes[n - 2];
    for i in 1..n - 1 {
        if slopes[i - 1] * slopes[i] <= 0.0 {
            tangents[i] = 0.0;
        } else {
            let w1 = 2.0 * (xs[i + 1] - xs[i]) + (xs[i] - xs[i - 1]);
            let w2 = (xs[i + 1] - xs[i]) + 2.0 * (xs[i] - xs[i - 1]);
            tangents[i] = (w1 + w2) / (w1 / slopes[i - 1] + w2 / slopes[i]);
        }
    }
    std::array::from_fn(|x_idx| {
        let x = x_idx as u8;
        if x <= points[0][0] {
            return points[0][1];
        }
        if x >= points[n - 1][0] {
            return points[n - 1][1];
        }
        let seg = points.partition_point(|p| p[0] <= x).saturating_sub(1);
        let h = (xs[seg + 1] - xs[seg]).max(1.0);
        let t = (f64::from(x) - xs[seg]) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        let y = h00 * ys[seg]
            + h10 * h * tangents[seg]
            + h01 * ys[seg + 1]
            + h11 * h * tangents[seg + 1];
        y.round().clamp(0.0, 255.0) as u8
    })
}

/// Symmetric half-kernel weights `[w0, w1, ..., wr]` scaled to sum to `65536`
/// (with `w0 + 2 * sum(w1..=wr) == 65536`).
pub fn gaussian_weights(radius_tenths: u16) -> Vec<u32> {
    let sigma = (f64::from(radius_tenths.max(1)) / 10.0).max(0.1);
    let r = (sigma * 3.0).ceil().clamp(1.0, 192.0) as usize;
    let inv_two_sigma2 = 1.0 / (2.0 * sigma * sigma);
    let raw: Vec<f64> = (0..=r)
        .map(|k| (-((k * k) as f64) * inv_two_sigma2).exp())
        .collect();
    let total = raw[0] + 2.0 * raw[1..].iter().sum::<f64>();
    let mut weights: Vec<u32> = raw
        .iter()
        .map(|w| ((w / total) * 65536.0).round() as u32)
        .collect();
    let sum: i64 =
        i64::from(weights[0]) + 2 * weights[1..].iter().map(|&w| i64::from(w)).sum::<i64>();
    let diff = 65536 - sum;
    weights[0] = (i64::from(weights[0]) + diff).max(1) as u32;
    weights
}

/// An ordered threshold pattern, `size` square, each from 0 to `UNIT`.
#[derive(Clone, Debug, PartialEq)]
pub struct Thresholds {
    size: u32,
    values: Vec<u32>,
}

impl Thresholds {
    pub(crate) fn of(dither: Dither) -> Self {
        let ranks = |size: u32, rank: &dyn Fn(u32, u32) -> u32, count: u32| Self {
            size,
            values: (0..size * size)
                .map(|index| {
                    let rank = rank(index % size, index / size);
                    (2 * rank + 1) * UNIT / (2 * count)
                })
                .collect(),
        };
        match dither {
            Dither::None => Self {
                size: 1,
                values: vec![UNIT / 2],
            },
            Dither::Checker => ranks(2, &|x, y| (x + y) % 2, 2),
            Dither::Lines => ranks(4, &|_, y| [0, 2, 1, 3][y as usize], 4),
            Dither::Diagonal => ranks(4, &|x, y| [0, 2, 1, 3][((x + y) % 4) as usize], 4),
            Dither::Crosshatch => {
                // One diagonal, then the other, then the cells between them.
                let class = |x: u32, y: u32| {
                    let (sum, difference) = ((x + y) % 4, (x + 4 - y) % 4);
                    match (sum, difference) {
                        (0, _) => 0,
                        (_, 0) => 1,
                        (2, _) => 2,
                        (_, 2) => 3,
                        _ => 4,
                    }
                };
                let bayer = Self::bayer(4);
                let mut cells: Vec<(u32, u32, u32)> = (0..16)
                    .map(|index| {
                        (
                            class(index % 4, index / 4),
                            bayer.values[index as usize],
                            index,
                        )
                    })
                    .collect();
                cells.sort_unstable();
                let mut rank = [0; 16];
                for (order, (_, _, index)) in cells.into_iter().enumerate() {
                    rank[index as usize] = order as u32;
                }
                ranks(4, &|x, y| rank[(y * 4 + x) as usize], 16)
            }
            Dither::Halftone => {
                const CLUSTER: [u32; 16] = [12, 5, 6, 13, 4, 0, 1, 7, 11, 3, 2, 8, 15, 10, 9, 14];
                ranks(4, &|x, y| CLUSTER[(y * 4 + x) as usize], 16)
            }
            Dither::Bayer2 => Self::bayer(2),
            Dither::Bayer4 => Self::bayer(4),
            Dither::Bayer8 => Self::bayer(8),
        }
    }

    /// The Bayer pattern of `size`, a power of two.
    fn bayer(size: u32) -> Self {
        let rank = |x: u32, y: u32| {
            let mut rank = 0;
            let mut bit = size / 2;
            while bit > 0 {
                let (xb, yb) = (u32::from(x & bit != 0), u32::from(y & bit != 0));
                rank = rank * 4 + (2 * (xb ^ yb) + yb);
                bit /= 2;
            }
            rank
        };
        let count = size * size;
        Self {
            size,
            values: (0..count)
                .map(|index| (2 * rank(index % size, index / size) + 1) * UNIT / (2 * count))
                .collect(),
        }
    }

    pub(crate) fn at(&self, x: u32, y: u32) -> u32 {
        self.values[((y % self.size) * self.size + x % self.size) as usize]
    }
}

/// `sin` and `cos` of whole degrees within -90..=90, times `UNIT`.
fn sin_cos(degrees: i8) -> (i64, i64) {
    const SIN: [i64; 91] = [
        0, 1144, 2287, 3430, 4572, 5712, 6850, 7987, 9121, 10252, 11380, 12505, 13626, 14742,
        15855, 16962, 18064, 19161, 20252, 21336, 22415, 23486, 24550, 25607, 26656, 27697, 28729,
        29753, 30767, 31772, 32768, 33754, 34729, 35693, 36647, 37590, 38521, 39441, 40348, 41243,
        42126, 42995, 43852, 44695, 45525, 46341, 47143, 47930, 48703, 49461, 50203, 50931, 51643,
        52339, 53020, 53684, 54332, 54963, 55578, 56175, 56756, 57319, 57865, 58393, 58903, 59396,
        59870, 60326, 60764, 61183, 61584, 61966, 62328, 62672, 62997, 63303, 63589, 63856, 64104,
        64332, 64540, 64729, 64898, 65048, 65177, 65287, 65376, 65446, 65496, 65526, 65536,
    ];
    let turn = usize::from(degrees.unsigned_abs().min(90));
    let sin = SIN[turn];
    (if degrees < 0 { -sin } else { sin }, SIN[90 - turn])
}

/// Rec. 709 lightness of a premultiplied pixel with some alpha, from 0 to
/// `UNIT`, with its straight colour.
fn lightness(pixel: [u8; 4]) -> (u32, [u32; 3]) {
    let alpha = u32::from(pixel[3]);
    let straight = if alpha == 255 {
        [0, 1, 2].map(|channel| u32::from(pixel[channel]))
    } else {
        [0, 1, 2].map(|channel| (u32::from(pixel[channel]) * 255 + alpha / 2) / alpha)
    };
    // 0.2126, 0.7152 and 0.0722 in 65536ths, summing to 65536.
    let sum = 13_933 * straight[0] + 46_871 * straight[1] + 4_732 * straight[2];
    ((sum + 127) / 255, straight)
}

/// A filter ready to apply.
#[derive(Clone, Debug, PartialEq)]
pub enum Kernel {
    Map {
        gradient: Gradient,
        quantize: Quantize,
        thresholds: Thresholds,
        /// `Gradient::bands`, worked out once.
        bands: Vec<[u32; 4]>,
    },
    Tone {
        shape: ToneShape,
        /// A cell's edge in surface pixels, times `UNIT`.
        cell: i64,
        sin: i64,
        cos: i64,
        bayer: Thresholds,
        ink: Rgba8,
        paper: Option<Rgba8>,
    },
    HueSaturation(HueSaturation),
    ChannelLut(Box<[[u8; 256]; 3]>),
    ColorBalance(ColorBalance),
    /// Spatial separable Gaussian blur; `weights[0]` is centre and
    /// `weights[1..]` are symmetric offsets, summing to 65536.
    Blur {
        radius: u16,
        weights: Vec<u32>,
    },
}

impl Kernel {
    /// Symmetric half-kernel weights when this kernel is a spatial Gaussian blur.
    pub fn blur_weights(&self) -> Option<&[u32]> {
        match self {
            Self::Blur { weights, .. } => Some(weights),
            _ => None,
        }
    }

    /// This kernel for surfaces drawn at 1/`shrink` of the size it was
    /// made for: a tone's cells shrink with them.
    pub fn shrunk(&self, shrink: u32) -> Self {
        let mut shrunk = self.clone();
        match &mut shrunk {
            Self::Tone { cell, .. } => {
                *cell = (*cell / i64::from(shrink.max(1))).max(1);
            }
            Self::Blur { radius, weights } => {
                let s = shrink.max(1);
                if s > 1 {
                    let shrunk_tenths = (*radius / s.min(u32::from(u16::MAX)) as u16).max(1);
                    *radius = shrunk_tenths;
                    *weights = gaussian_weights(shrunk_tenths);
                }
            }
            _ => {}
        }
        shrunk
    }

    /// What the filter makes of the premultiplied `pixel` at `x`, `y`:
    /// premultiplied, with its alpha.
    pub fn apply(&self, x: u32, y: u32, pixel: [u8; 4]) -> [u8; 4] {
        let Some(made) = self.made(x, y, pixel) else {
            return pixel;
        };
        let alpha = u32::from(pixel[3]);
        let mut out = [0, 0, 0, pixel[3]];
        for channel in 0..3 {
            out[channel] = ((made[channel] * alpha + 65_025 / 2) / 65_025) as u8;
        }
        out
    }

    /// The straight colour, each channel 0 to 255², the filter makes of the
    /// premultiplied `pixel` at `x`, `y`; `None` where it leaves the pixel as
    /// it is: where it is transparent, or between a tone's ink without
    /// paper.
    pub fn made(&self, x: u32, y: u32, pixel: [u8; 4]) -> Option<[u32; 3]> {
        if pixel[3] == 0 {
            return None;
        }
        let (light, straight) = lightness(pixel);
        match self {
            Self::Map {
                gradient,
                quantize,
                thresholds,
                bands,
            } => {
                let paint = gradient.banded(*quantize, bands, light, thresholds.at(x, y));
                Some(std::array::from_fn(|channel| {
                    paint[channel] + straight[channel] * (255 * 255 - paint[3]) / 255
                }))
            }
            Self::Tone { ink, paper, .. } => {
                let color = if self.inked(x, y, UNIT - light) {
                    ink
                } else {
                    paper.as_ref()?
                };
                let [r, g, b, a] = color.0.map(u32::from);
                let paint = [r * a, g * a, b * a, a * 255];
                Some(std::array::from_fn(|channel| {
                    paint[channel] + straight[channel] * (255 * 255 - paint[3]) / 255
                }))
            }
            Self::HueSaturation(hsl) => {
                let out = apply_hsl(
                    [straight[0] as u8, straight[1] as u8, straight[2] as u8],
                    *hsl,
                );
                Some(out.map(|c| u32::from(c) * 255))
            }
            Self::ChannelLut(luts) => Some([
                u32::from(luts[0][straight[0].min(255) as usize]) * 255,
                u32::from(luts[1][straight[1].min(255) as usize]) * 255,
                u32::from(luts[2][straight[2].min(255) as usize]) * 255,
            ]),
            Self::ColorBalance(cb) => {
                let out = apply_color_balance(
                    [straight[0] as u8, straight[1] as u8, straight[2] as u8],
                    *cb,
                );
                Some(out.map(|c| u32::from(c) * 255))
            }
            Self::Blur { .. } => None,
        }
    }

    /// Whether the tone inks the pixel at `x`, `y` where `cover` of each
    /// cell is to be inked.
    fn inked(&self, x: u32, y: u32, cover: u32) -> bool {
        let Self::Tone {
            shape,
            cell,
            sin,
            cos,
            bayer,
            ..
        } = self
        else {
            unreachable!("only a tone inks");
        };
        if cover == 0 {
            return false;
        }
        if cover >= UNIT {
            return true;
        }
        // Products stay within 2⁶⁰: a cell is at most 2²² and a place 2²⁹.
        let (cell, cover) = (*cell, i64::from(cover));
        let unit = i64::from(UNIT);
        // The pixel's centre.
        let [px, py] = [x, y].map(|value| (i64::from(value) * 2 + 1) << 15);
        if *shape == ToneShape::Bayer {
            let block = (cell / i64::from(bayer.size)).max(1);
            let [bx, by] = [px, py].map(|value| (value / block) as u32);
            return cover >= i64::from(bayer.at(bx, by));
        }
        let (sin, cos) = (*sin, *cos);
        let u = (px * cos + py * sin) >> 16;
        let v = (py * cos - px * sin) >> 16;
        let [du, dv] = [u, v].map(|value| (value.rem_euclid(cell) - cell / 2).abs());
        let area = cell * cell;
        match shape {
            ToneShape::Dot => {
                // A circle of the right area while it fits in the cell
                // (`cover` up to π/4); past that, cut by the cell's edges,
                // its radius² over the cell's area at 32 evenly spaced
                // covers, in 2⁻²⁰ths, worked out to the nearest.
                const QUARTER_PI: i64 = 51_472;
                const PAST: [i64; 33] = [
                    262_145, 264_582, 267_218, 270_009, 272_944, 276_018, 279_231, 282_585,
                    286_085, 289_735, 293_541, 297_513, 301_658, 305_987, 310_514, 315_253,
                    320_221, 325_438, 330_927, 336_717, 342_841, 349_341, 356_266, 363_683,
                    371_672, 380_344, 389_849, 400_404, 412_342, 426_224, 443_144, 465_926,
                    524_288,
                ];
                let radius2 = if cover <= QUARTER_PI {
                    (i128::from(cover) * i128::from(area) * 10_000 / i128::from(unit * 31_416))
                        as i64
                } else {
                    let place = (cover - QUARTER_PI) * 32;
                    let span = unit - QUARTER_PI;
                    let (index, rest) = ((place / span) as usize, place % span);
                    let share = match PAST.get(index + 1) {
                        Some(next) => PAST[index] + (next - PAST[index]) * rest / span,
                        None => PAST[index],
                    };
                    ((i128::from(area) * i128::from(share)) >> 20) as i64
                };
                du * du + dv * dv < radius2
            }
            ToneShape::Square => {
                let half = du.max(dv);
                4 * half * half * unit < cover * area
            }
            ToneShape::Line => 2 * dv * unit < cover * cell,
            ToneShape::Cross => {
                // Two bars of width w cover 2·w·cell − w² of the cell.
                let rest = ((unit - cover) * unit) as u64;
                let width = cell * (unit - rest.isqrt() as i64) / unit;
                2 * du.min(dv) < width
            }
            ToneShape::Bayer => unreachable!("handled above"),
        }
    }
}

fn apply_hsl(rgb: [u8; 3], hsl: HueSaturation) -> [u8; 3] {
    let r = f64::from(rgb[0]) / 255.0;
    let g = f64::from(rgb[1]) / 255.0;
    let b = f64::from(rgb[2]) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mut l = (max + min) * 0.5;
    let d = max - min;
    let (mut h, mut s) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = if l > 0.5 {
            d / (2.0 - max - min)
        } else {
            d / (max + min)
        };
        let h = if max == r {
            ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
        } else if max == g {
            ((b - r) / d + 2.0) * 60.0
        } else {
            ((r - g) / d + 4.0) * 60.0
        };
        (h, s)
    };
    h = (h + f64::from(hsl.hue)).rem_euclid(360.0);
    let sat = f64::from(hsl.saturation) / 100.0;
    if d > 0.0 {
        if sat >= 0.0 {
            s = (s + (1.0 - s) * sat).clamp(0.0, 1.0);
        } else {
            s = (s * (1.0 + sat)).clamp(0.0, 1.0);
        }
    }
    let lum = f64::from(hsl.luminosity) / 100.0;
    if lum >= 0.0 {
        l = (l + (1.0 - l) * lum).clamp(0.0, 1.0);
    } else {
        l = (l * (1.0 + lum)).clamp(0.0, 1.0);
    }
    let out = if s == 0.0 {
        [l, l, l]
    } else {
        let q = if l < 0.5 {
            l * (1.0 + s)
        } else {
            l + s - l * s
        };
        let p = 2.0 * l - q;
        let hue_to_rgb = |t: f64| {
            let t = t.rem_euclid(1.0);
            if t < 1.0 / 6.0 {
                p + (q - p) * 6.0 * t
            } else if t < 0.5 {
                q
            } else if t < 2.0 / 3.0 {
                p + (q - p) * (2.0 / 3.0 - t) * 6.0
            } else {
                p
            }
        };
        let h_norm = h / 360.0;
        [
            hue_to_rgb(h_norm + 1.0 / 3.0),
            hue_to_rgb(h_norm),
            hue_to_rgb(h_norm - 1.0 / 3.0),
        ]
    };
    out.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn apply_color_balance(rgb: [u8; 3], cb: ColorBalance) -> [u8; 3] {
    let orig = rgb.map(|c| f64::from(c) / 255.0);
    let orig_lum = (orig[0].max(orig[1]).max(orig[2]) + orig[0].min(orig[1]).min(orig[2])) * 0.5;
    let mut out = [0.0; 3];
    for c in 0..3 {
        let v = orig[c];
        // Smooth tonal weights for shadows / midtones / highlights (GIMP/CSP style).
        let a = 0.25;
        let b = 0.333;
        let scale = 0.7;
        let shadow_w = ((v - b) / -a + 0.5).clamp(0.0, 1.0) * scale;
        let mid_w = ((v - b) / a + 0.5).clamp(0.0, 1.0)
            * ((v + b - 1.0) / -a + 0.5).clamp(0.0, 1.0)
            * scale;
        let high_w = ((v + b - 1.0) / a + 0.5).clamp(0.0, 1.0) * scale;
        let delta = shadow_w * (f64::from(cb.shadows[c]) / 100.0)
            + mid_w * (f64::from(cb.midtones[c]) / 100.0)
            + high_w * (f64::from(cb.highlights[c]) / 100.0);
        out[c] = (v + delta).clamp(0.0, 1.0);
    }
    if cb.preserve_luminosity {
        let new_lum = (out[0].max(out[1]).max(out[2]) + out[0].min(out[1]).min(out[2])) * 0.5;
        let diff = orig_lum - new_lum;
        for v in &mut out {
            *v = (*v + diff).clamp(0.0, 1.0);
        }
    }
    out.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(stops: &[(u32, [u8; 4])]) -> Gradient {
        Gradient {
            stops: stops
                .iter()
                .map(|&(at, color)| Stop {
                    at,
                    color: Rgba8(color),
                })
                .collect(),
        }
    }

    fn map(gradient: Gradient, quantize: Quantize, dither: Dither) -> Kernel {
        Effect::GradientMap {
            gradient,
            quantize,
            dither,
        }
        .kernel(1)
    }

    const BLACK_WHITE: [(u32, [u8; 4]); 2] = [(0, [0, 0, 0, 255]), (UNIT, [255, 255, 255, 255])];

    #[test]
    fn stops_must_be_in_order_and_within_the_limits() {
        assert!(gradient(&BLACK_WHITE).is_valid());
        assert!(gradient(&[(0, [0; 4]), (0, [0; 4])]).is_valid());
        assert!(!gradient(&[(0, [0; 4])]).is_valid());
        assert!(!gradient(&[(10, [0; 4]), (5, [0; 4])]).is_valid());
        assert!(!gradient(&[(0, [0; 4]), (UNIT + 1, [0; 4])]).is_valid());
        assert!(!Quantize::Overall(1).is_valid());
        assert!(!Quantize::PerSegment(33).is_valid());
    }

    #[test]
    fn new_filters_start_within_the_limits() {
        assert!(Effect::new_gradient_map().is_valid());
        assert!(Effect::new_screentone().is_valid());
    }

    #[test]
    fn a_stop_added_takes_the_colour_the_gradient_has_there() {
        let mut fade = gradient(&[(0, [255, 0, 0, 255]), (UNIT, [0, 0, 255, 51])]);
        let before: Vec<_> = (0..=8).map(|step| fade.at(step * UNIT / 8)).collect();
        assert_eq!(fade.insert(UNIT / 2), Some(1));
        assert_eq!(fade.stops[1].color, Rgba8([213, 0, 43, 153]));
        // Where it is, the gradient looks as it did, to within a rounding.
        let middle = fade.at(UNIT / 2);
        for (now, then) in middle.iter().zip(before[4]) {
            assert!(now.abs_diff(then) <= 255, "{middle:?} {:?}", before[4]);
        }
    }

    #[test]
    fn stops_are_added_moved_and_removed_in_order() {
        let mut map = gradient(&BLACK_WHITE);
        assert!(!map.remove(0), "two stops stay");
        assert_eq!(map.insert(UNIT / 4), Some(1));
        // Past white, it goes after the stop at the same place.
        assert_eq!(map.move_stop(1, UNIT), 2);
        assert!(map.is_valid());
        assert_eq!(map.stops[1].color, Rgba8([255; 4]));
        assert_eq!(map.move_stop(0, UNIT / 2), 0);
        assert!(map.is_valid());
        assert!(map.remove(2));
        assert_eq!(map.stops.len(), 2);
        while map.stops.len() < *limits::STOPS.end() {
            assert!(map.insert(UNIT / 3).is_some());
        }
        assert_eq!(map.insert(UNIT / 3), None);
        assert!(map.is_valid());
    }

    #[test]
    fn a_transparent_stop_fades_without_turning_grey() {
        let fade = gradient(&[(0, [255, 0, 0, 255]), (UNIT, [0, 0, 0, 0])]);
        let middle = fade.at(UNIT / 2);
        // Half of opaque red, no black mixed in.
        let half = (255 * 255_u32).div_ceil(2);
        assert_eq!(middle, [half, 0, 0, half]);
    }

    #[test]
    fn each_segments_bands_take_its_own_colours_up_to_a_hard_edge() {
        let edge = gradient(&[
            (0, [0, 0, 0, 255]),
            (UNIT / 2, [0, 0, 0, 255]),
            (UNIT / 2, [255, 255, 255, 255]),
            (UNIT, [255, 255, 255, 255]),
        ]);
        let kernel = map(edge, Quantize::PerSegment(1), Dither::None);
        // Below the edge, black to black in one step is black throughout.
        for grey in [1, 77, 127] {
            assert_eq!(kernel.apply(0, 0, [grey, grey, grey, 255]), [0, 0, 0, 255]);
        }
        for grey in [128, 200, 255] {
            assert_eq!(kernel.apply(0, 0, [grey, grey, grey, 255]), [255; 4]);
        }
    }

    #[test]
    fn a_hard_edge_shows_the_later_colour_at_its_place() {
        let edge = gradient(&[
            (0, [0, 0, 0, 255]),
            (UNIT / 2, [0, 0, 0, 255]),
            (UNIT / 2, [255, 255, 255, 255]),
            (UNIT, [255, 255, 255, 255]),
        ]);
        assert_eq!(edge.at(UNIT / 2 - 1)[0], 0);
        assert_eq!(edge.at(UNIT / 2)[0], 255 * 255);
    }

    #[test]
    fn a_map_keeps_alpha_and_greys_map_along_the_gradient() {
        let kernel = map(gradient(&BLACK_WHITE), Quantize::Smooth, Dither::None);
        assert_eq!(kernel.apply(0, 0, [0, 0, 0, 0]), [0, 0, 0, 0]);
        assert_eq!(kernel.apply(0, 0, [255, 255, 255, 255]), [255; 4]);
        assert_eq!(kernel.apply(0, 0, [0, 0, 0, 255]), [0, 0, 0, 255]);
        // Pure green is 71.52% light; half-covered keeps half alpha.
        let green = kernel.apply(0, 0, [0, 128, 0, 128]);
        assert_eq!(green[3], 128);
        assert_eq!(green[0], green[1]);
        assert!((90..=92).contains(&green[0]), "{green:?}");
    }

    #[test]
    fn overall_levels_band_the_gradient() {
        let kernel = map(gradient(&BLACK_WHITE), Quantize::Overall(2), Dither::None);
        let grey = |value: u8| kernel.apply(0, 0, [value, value, value, 255])[0];
        assert_eq!(grey(100), 0);
        assert_eq!(grey(160), 255);
        let kernel = map(gradient(&BLACK_WHITE), Quantize::Overall(3), Dither::None);
        let grey = |value: u8| kernel.apply(0, 0, [value, value, value, 255])[0];
        assert_eq!([grey(40), grey(128), grey(220)], [0, 128, 255]);
    }

    #[test]
    fn per_segment_steps_band_between_each_pair_of_stops() {
        let three = gradient(&[
            (0, [0, 0, 0, 255]),
            (UNIT / 2, [255, 0, 0, 255]),
            (UNIT, [255, 255, 255, 255]),
        ]);
        let kernel = map(three, Quantize::PerSegment(1), Dither::None);
        let at = |value: u8| kernel.apply(0, 0, [value, value, value, 255]);
        assert_eq!(at(20), [0, 0, 0, 255]);
        assert_eq!(at(110), [255, 0, 0, 255]);
        assert_eq!(at(240), [255, 255, 255, 255]);
    }

    /// The share of `size`² pixels a kernel paints white over flat grey.
    fn white_share(kernel: &Kernel, grey: u8, size: u32) -> f64 {
        let mut white = 0;
        for y in 0..size {
            for x in 0..size {
                white += u32::from(kernel.apply(x, y, [grey, grey, grey, 255])[0] == 255);
            }
        }
        f64::from(white) / f64::from(size * size)
    }

    #[test]
    fn every_dither_mixes_two_bands_in_proportion() {
        for dither in [
            Dither::Checker,
            Dither::Lines,
            Dither::Diagonal,
            Dither::Crosshatch,
            Dither::Halftone,
            Dither::Bayer2,
            Dither::Bayer4,
            Dither::Bayer8,
        ] {
            let kernel = map(gradient(&BLACK_WHITE), Quantize::Overall(2), dither);
            assert_eq!(white_share(&kernel, 0, 8), 0.0, "{dither:?}");
            assert_eq!(white_share(&kernel, 255, 8), 1.0, "{dither:?}");
            let half = white_share(&kernel, 128, 8);
            assert!((0.25..=0.75).contains(&half), "{dither:?} {half}");
            assert!(
                white_share(&kernel, 64, 8) <= half && half <= white_share(&kernel, 192, 8),
                "{dither:?}"
            );
        }
    }

    #[test]
    fn thresholds_rank_each_cell_once() {
        for dither in [
            Dither::Crosshatch,
            Dither::Halftone,
            Dither::Bayer2,
            Dither::Bayer4,
            Dither::Bayer8,
        ] {
            let thresholds = Thresholds::of(dither);
            let mut values = thresholds.values.clone();
            values.sort_unstable();
            values.dedup();
            assert_eq!(values.len(), thresholds.values.len(), "{dither:?}");
        }
    }

    fn tone(shape: ToneShape, size: u8, angle: i8) -> Kernel {
        Effect::Screentone(Screentone {
            shape,
            size,
            angle,
            ink: Rgba8([0, 0, 0, 255]),
            paper: Some(Rgba8([255, 255, 255, 255])),
        })
        .kernel(1)
    }

    #[test]
    fn tones_ink_about_as_much_as_the_picture_is_dark() {
        for shape in [
            ToneShape::Dot,
            ToneShape::Square,
            ToneShape::Line,
            ToneShape::Cross,
            ToneShape::Bayer,
        ] {
            for angle in [0, 30, -45] {
                let kernel = tone(shape, 8, angle);
                let ink = |grey: u8| 1.0 - white_share(&kernel, grey, 64);
                assert_eq!(ink(255), 0.0, "{shape:?}");
                assert_eq!(ink(0), 1.0, "{shape:?}");
                let greys = [224u8, 192, 160, 128, 96, 64, 32];
                assert!(
                    greys.windows(2).all(|pair| ink(pair[0]) <= ink(pair[1])),
                    "{shape:?} {angle}°"
                );
                // Square to the canvas, shapes grow by a whole pixel on
                // each side at a time, so only turned ones are checked.
                if angle != 0 || shape == ToneShape::Bayer {
                    for grey in greys {
                        let dark = 1.0 - f64::from(grey) / 255.0;
                        assert!(
                            (ink(grey) - dark).abs() < 0.03,
                            "{shape:?} {angle}° grey {grey}: {} inked",
                            ink(grey)
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_tone_without_paper_leaves_the_picture_between_its_ink() {
        let kernel = Effect::Screentone(Screentone {
            shape: ToneShape::Line,
            size: 4,
            angle: 0,
            ink: Rgba8([0, 0, 255, 255]),
            paper: None,
        })
        .kernel(1);
        let pixel = [200, 100, 50, 255];
        let column: Vec<_> = (0..4).map(|y| kernel.apply(0, y, pixel)).collect();
        assert!(column.contains(&pixel));
        assert!(column.contains(&[0, 0, 255, 255]));
    }

    #[test]
    fn a_tone_shrinks_with_the_surface() {
        let effect = Effect::Screentone(Screentone {
            shape: ToneShape::Dot,
            size: 8,
            angle: 0,
            ink: Rgba8([0, 0, 0, 255]),
            paper: None,
        });
        let [whole, half] = [1, 2].map(|shrink| effect.kernel(shrink));
        let cell = |kernel: &Kernel| match kernel {
            Kernel::Tone { cell, .. } => *cell,
            _ => unreachable!(),
        };
        assert_eq!(cell(&whole), 2 * cell(&half));
    }

    #[test]
    fn extended_color_correction_and_blur_filters_work_and_validate() {
        for effect in [
            Effect::new_hue_saturation(),
            Effect::new_brightness_contrast(),
            Effect::new_level_correction(),
            Effect::new_tone_curve(),
            Effect::new_color_balance(),
            Effect::new_gaussian_blur(),
        ] {
            assert!(effect.is_valid(), "{effect:?}");
            assert!(effect.is_extended(), "{effect:?}");
        }
        // Hue rotation by 120° turns red into green.
        let rot = Effect::HueSaturation(HueSaturation {
            hue: 120,
            saturation: 0,
            luminosity: 0,
        })
        .kernel(1);
        assert_eq!(rot.apply(0, 0, [255, 0, 0, 255]), [0, 255, 0, 255]);
        // Desaturation turns red into neutral grey.
        let grey = Effect::HueSaturation(HueSaturation {
            hue: 0,
            saturation: -100,
            luminosity: 0,
        })
        .kernel(1);
        let out = grey.apply(0, 0, [255, 0, 0, 255]);
        assert_eq!(out[0], out[1]);
        assert_eq!(out[1], out[2]);
        // ToneCurve identity leaves pixels unchanged.
        let tc = Effect::new_tone_curve().kernel(1);
        assert_eq!(tc.apply(0, 0, [42, 128, 211, 255]), [42, 128, 211, 255]);
        // Gaussian weights always sum to 65536.
        for radius in [1, 10, 40, 200, 640] {
            let w = gaussian_weights(radius);
            let sum: u32 = w[0] + 2 * w[1..].iter().sum::<u32>();
            assert_eq!(sum, 65_536, "radius {radius}");
        }
    }

    #[test]
    fn angles_come_from_a_table() {
        assert_eq!(sin_cos(0), (0, 65_536));
        assert_eq!(sin_cos(90), (65_536, 0));
        assert_eq!(sin_cos(-30), (-32_768, 56_756));
    }

    #[test]
    fn per_segment_full_span_does_not_overflow() {
        let full = gradient(&BLACK_WHITE);
        let bands = full.bands(Quantize::PerSegment(1));
        assert_eq!(bands, vec![[0, 0, 0, 255 * 255], [255 * 255; 4]]);
        let kernel = map(full, Quantize::PerSegment(1), Dither::None);
        assert_eq!(kernel.apply(0, 0, [60, 60, 60, 255]), [0, 0, 0, 255]);
        assert_eq!(kernel.apply(0, 0, [200, 200, 200, 255]), [255; 4]);
    }

    #[test]
    fn hue_saturation_keeps_achromatic_greys_neutral() {
        let boosted = Effect::HueSaturation(HueSaturation {
            hue: 120,
            saturation: 100,
            luminosity: 0,
        })
        .kernel(1);
        assert_eq!(
            boosted.apply(0, 0, [128, 128, 128, 255]),
            [128, 128, 128, 255]
        );
        assert_eq!(boosted.apply(0, 0, [0, 0, 0, 255]), [0, 0, 0, 255]);
        assert_eq!(
            boosted.apply(0, 0, [255, 255, 255, 255]),
            [255, 255, 255, 255]
        );
    }

    #[test]
    fn shrunk_blur_kernel_matches_effect_kernel_at_shrink() {
        for radius in [10, 25, 40, 120, 400] {
            let full = Effect::GaussianBlur { radius }.kernel(1);
            for shrink in [0, 1, 2, 4, 8, 65535, 65536, 65537, u32::MAX] {
                assert_eq!(
                    full.shrunk(shrink),
                    Effect::GaussianBlur { radius }.kernel(shrink),
                    "radius {radius}, shrink {shrink}"
                );
            }
        }
    }
}
