// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Puts layer surfaces together as a `RenderPlan` says, one row at a time,
//! in premultiplied RGBA8.
//!
//! Normal rounds as Vello's u8 pipeline does, so a layer drawn on its own
//! surface and put over the one below gives the same bytes as Vello drawing
//! both in one scene. Multiply, Screen and Overlay are the W3C separable
//! formulas on premultiplied values, rounded to the nearest level.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use std::sync::Arc;

use ugu_core::filter::Kernel;
use ugu_core::ops::Blend;
use vello_cpu::Pixmap;

use crate::compose::src_over;
use crate::plan::{Composite, RenderPlan, Step};
use crate::raster::PixelRect;
use crate::tile::TiledSurface;
use crate::transform::{self, Moved};

use crate::tile::Pixel;

/// `a·b/255` as Vello's u8 pipeline rounds it.
fn mul(a: u8, b: u8) -> u8 {
    ((u16::from(a) * u16::from(b) + 255) >> 8) as u8
}

fn div255(value: u32) -> u8 {
    ((value + 127) / 255) as u8
}

fn opacity_level(opacity: f32) -> u8 {
    (opacity.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Unpremultiplies channel `c` (0..=255) given alpha `a` (1..=255) into 0.0..=1.0.
#[inline]
fn unpremul(c: u8, a: u32) -> f64 {
    if a == 0 {
        0.0
    } else {
        (f64::from(c) / f64::from(a)).clamp(0.0, 1.0)
    }
}

/// W3C Compositing Level 1 non-separable helpers (Lum, ClipColor, SetLum, Sat, SetSat).
fn w3c_lum(c: [f64; 3]) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn w3c_clip(mut c: [f64; 3]) -> [f64; 3] {
    let l = w3c_lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    if n < 0.0 {
        let denom = (l - n).max(1e-12);
        for v in &mut c {
            *v = l + ((*v - l) * l) / denom;
        }
    }
    if x > 1.0 {
        let denom = (x - l).max(1e-12);
        for v in &mut c {
            *v = l + ((*v - l) * (1.0 - l)) / denom;
        }
    }
    c.map(|v| v.clamp(0.0, 1.0))
}

fn w3c_set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - w3c_lum(c);
    w3c_clip([c[0] + d, c[1] + d, c[2] + d])
}

fn w3c_sat(c: [f64; 3]) -> f64 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn w3c_set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let mut idx = [0usize, 1, 2];
    idx.sort_by(|&a, &b| c[a].total_cmp(&c[b]));
    let (min_i, mid_i, max_i) = (idx[0], idx[1], idx[2]);
    let mut out = [0.0; 3];
    if c[max_i] > c[min_i] {
        out[mid_i] = ((c[mid_i] - c[min_i]) * s) / (c[max_i] - c[min_i]);
        out[max_i] = s;
    }
    out
}

fn over_alpha(mode: Blend, source: u8, backdrop: u8) -> u8 {
    if matches!(mode, Blend::Normal | Blend::Through) {
        source + mul(255 - source, backdrop)
    } else {
        let (sa, ba) = (u32::from(source), u32::from(backdrop));
        div255(255 * sa + 255 * ba - sa * ba)
    }
}

/// Premultiplied `source` over `target` with `mode`.
pub fn blend(mode: Blend, target: &mut Pixel, source: Pixel) {
    if source[3] == 0 {
        return;
    }
    if matches!(mode, Blend::Normal | Blend::Through) {
        src_over(target, &source);
        return;
    }
    let (sa, ba) = (u32::from(source[3]), u32::from(target[3]));
    let alpha = over_alpha(mode, source[3], target[3]);
    if ba == 0 {
        // Backdrop is fully transparent: every W3C mode yields source itself.
        *target = source;
        return;
    }
    match mode {
        Blend::Normal | Blend::Through => unreachable!(),
        Blend::Multiply | Blend::Screen | Blend::Overlay => {
            for channel in 0..3 {
                let (s, b) = (u32::from(source[channel]), u32::from(target[channel]));
                // Each term stays within 255², and the sum is at most 255·alpha.
                let value = match mode {
                    Blend::Multiply => s * (255 - ba) + b * (255 - sa) + s * b,
                    Blend::Screen => 255 * s + 255 * b - s * b,
                    Blend::Overlay => {
                        let rest = s * (255 - ba) + b * (255 - sa);
                        if 2 * b <= ba {
                            rest + 2 * s * b
                        } else {
                            rest + sa * ba - 2 * (ba - b) * (sa - s)
                        }
                    }
                    _ => unreachable!(),
                };
                target[channel] = div255(value).min(alpha);
            }
            target[3] = alpha;
        }
        Blend::Darken | Blend::Lighten | Blend::Add | Blend::AddGlow => {
            for channel in 0..3 {
                let (s, b) = (u32::from(source[channel]), u32::from(target[channel]));
                let rest = s * (255 - ba) + b * (255 - sa);
                let value = match mode {
                    Blend::Darken => rest + (s * ba).min(b * sa),
                    Blend::Lighten => rest + (s * ba).max(b * sa),
                    Blend::Add => rest + (s * ba + b * sa).min(sa * ba),
                    // CSP Add (Glow): luminous additive glow preserving backdrop brightness.
                    Blend::AddGlow => (255 * b + 255 * s).min(255 * u32::from(alpha)),
                    _ => unreachable!(),
                };
                target[channel] = div255(value).min(alpha);
            }
            target[3] = alpha;
        }
        Blend::ColorBurn
        | Blend::LinearBurn
        | Blend::ColorDodge
        | Blend::SoftLight
        | Blend::HardLight => {
            let sa_f = f64::from(sa) / 255.0;
            let ba_f = f64::from(ba) / 255.0;
            for channel in 0..3 {
                let cs = unpremul(source[channel], sa);
                let cb = unpremul(target[channel], ba);
                let blended = match mode {
                    Blend::ColorBurn => {
                        if cb >= 1.0 {
                            1.0
                        } else if cs <= 0.0 {
                            0.0
                        } else {
                            1.0 - ((1.0 - cb) / cs).min(1.0)
                        }
                    }
                    Blend::LinearBurn => (cb + cs - 1.0).max(0.0),
                    Blend::ColorDodge => {
                        if cb <= 0.0 {
                            0.0
                        } else if cs >= 1.0 {
                            1.0
                        } else {
                            (cb / (1.0 - cs)).min(1.0)
                        }
                    }
                    Blend::SoftLight => {
                        if cs <= 0.5 {
                            cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
                        } else {
                            let d = if cb <= 0.25 {
                                ((16.0 * cb - 12.0) * cb + 4.0) * cb
                            } else {
                                cb.sqrt()
                            };
                            cb + (2.0 * cs - 1.0) * (d - cb)
                        }
                    }
                    Blend::HardLight => {
                        if cs <= 0.5 {
                            2.0 * cb * cs
                        } else {
                            1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
                        }
                    }
                    _ => unreachable!(),
                };
                let out = (1.0 - ba_f) * (f64::from(source[channel]) / 255.0)
                    + (1.0 - sa_f) * (f64::from(target[channel]) / 255.0)
                    + sa_f * ba_f * blended;
                target[channel] = ((out * 255.0).round().clamp(0.0, 255.0) as u8).min(alpha);
            }
            target[3] = alpha;
        }
        Blend::Hue | Blend::Saturation | Blend::Color | Blend::Luminosity => {
            let sa_f = f64::from(sa) / 255.0;
            let ba_f = f64::from(ba) / 255.0;
            let cs = [
                unpremul(source[0], sa),
                unpremul(source[1], sa),
                unpremul(source[2], sa),
            ];
            let cb = [
                unpremul(target[0], ba),
                unpremul(target[1], ba),
                unpremul(target[2], ba),
            ];
            let blended = match mode {
                Blend::Hue => w3c_set_lum(w3c_set_sat(cs, w3c_sat(cb)), w3c_lum(cb)),
                Blend::Saturation => w3c_set_lum(w3c_set_sat(cb, w3c_sat(cs)), w3c_lum(cb)),
                Blend::Color => w3c_set_lum(cs, w3c_lum(cb)),
                Blend::Luminosity => w3c_set_lum(cb, w3c_lum(cs)),
                _ => unreachable!(),
            };
            for channel in 0..3 {
                let out = (1.0 - ba_f) * (f64::from(source[channel]) / 255.0)
                    + (1.0 - sa_f) * (f64::from(target[channel]) / 255.0)
                    + sa_f * ba_f * blended[channel];
                target[channel] = ((out * 255.0).round().clamp(0.0, 255.0) as u8).min(alpha);
            }
            target[3] = alpha;
        }
    }
}

/// One step of putting sources together. A program is made from a render
/// plan by `program`, or by the editing split, which puts together ahead of
/// time what does not depend on the layer being edited.
#[derive(Clone, Debug, PartialEq)]
pub enum Put {
    /// Starts a group's transparent surface.
    Begin,
    /// Save the backdrop, draw through it, then mix in the result under
    /// the optional group mask. Only a present mask takes a source.
    BeginThrough,
    EndThrough(Option<bool>),
    /// Puts the group begun last over the surface below it.
    End(Composite),
    /// Puts the next source over the current surface.
    Over(Composite),
    /// Fills the current surface with the next source as it is, keeping its
    /// base.
    Backdrop,
    /// Makes the next source, at this opacity, the base that clipped steps
    /// after it are cut to.
    Base(f32),
    /// Multiplies the current surface's pixels by the next source's alpha
    /// (`inverted` flips `a -> 255 - a`).
    Mask(bool),
    /// Changes the current surface with a filter. Takes no source and is
    /// no base.
    Filter(Arc<Kernel>, Composite),
    /// Changes the current surface with a filter masked by the next source's
    /// alpha (`inverted` flips `a -> 255 - a`). Takes one source and is no base.
    MaskedFilter(Arc<Kernel>, Composite, bool),
}

/// The program that puts `plan`'s layers together, one source per paint/mask step.
pub fn program(plan: &RenderPlan) -> Vec<Put> {
    plan.steps
        .iter()
        .map(|step| match step {
            Step::Begin(_) => Put::Begin,
            Step::BeginThrough(_) => Put::BeginThrough,
            Step::EndThrough(_, inverted) => Put::EndThrough(*inverted),
            Step::End(_, composite) => Put::End(*composite),
            Step::Paint(_, composite) => Put::Over(*composite),
            Step::Mask(_, inverted) => Put::Mask(*inverted),
            Step::Filter(_, composite, filter) => match filter.mask {
                Some((_, inverted)) => {
                    Put::MaskedFilter(filter.kernel.clone(), *composite, inverted)
                }
                None => Put::Filter(filter.kernel.clone(), *composite),
            },
        })
        .collect()
}

#[inline]
fn mask_row(row: &mut [Pixel], mask: &[Pixel], inverted: bool) {
    for (pixel, m) in row.iter_mut().zip(mask) {
        let a = if inverted { 255 - m[3] } else { m[3] };
        if a == 255 {
            continue;
        }
        if a == 0 {
            *pixel = [0; 4];
        } else {
            *pixel = pixel.map(|c| mul(c, a));
        }
    }
}

#[inline]
fn mix_masked(before: &[Pixel], after: &mut [Pixel], mask: &[Pixel], inverted: bool) {
    for ((b, a), m) in before.iter().zip(after.iter_mut()).zip(mask) {
        let k = if inverted { 255 - m[3] } else { m[3] };
        if k == 255 {
            continue;
        }
        if k == 0 {
            *a = *b;
            continue;
        }
        let inv = 255 - k;
        for c in 0..4 {
            a[c] = div255(u32::from(a[c]) * u32::from(k) + u32::from(b[c]) * u32::from(inv));
        }
    }
}

fn pass_row(
    before: &[Pixel],
    after: &mut [Pixel],
    mut coverage: Option<&mut [Pixel]>,
    outer: Option<&mut [Pixel]>,
    mask: Option<(&[Pixel], bool)>,
) {
    if let Some((mask, inverted)) = mask {
        mix_masked(before, after, mask, inverted);
        if let Some(pixels) = coverage.as_deref_mut() {
            mask_row(pixels, mask, inverted);
        }
    }
    if let (Some(outer), Some(pixels)) = (outer, coverage) {
        for (dst, src) in outer.iter_mut().zip(pixels) {
            src_over(dst, src);
        }
    }
}

/// Pixels a step takes: a layer's tiles, a whole surface of the program's
/// size, or nothing (transparent).
#[derive(Clone, Copy)]
pub enum Source<'a> {
    Tiles(&'a TiledSurface),
    Whole(&'a Pixmap),
    Empty,
}

impl<'a> Source<'a> {
    /// Its size; `None` for nothing.
    pub fn size(self) -> Option<[u32; 2]> {
        match self {
            Self::Tiles(surface) => Some(surface.size()),
            Self::Whole(pixmap) => Some([u32::from(pixmap.width()), u32::from(pixmap.height())]),
            Self::Empty => None,
        }
    }

    /// The pixel at `x`, `y`, which must be inside it.
    pub fn pixel(self, x: u32, y: u32) -> Pixel {
        match self {
            Self::Tiles(surface) => surface.pixel(x, y),
            Self::Whole(pixmap) => {
                pixmap.data_as_u8_slice().as_chunks::<4>().0
                    [y as usize * usize::from(pixmap.width()) + x as usize]
            }
            Self::Empty => [0; 4],
        }
    }

    /// The parts of row `y` within `left..right` with pixels, each as where
    /// it starts in the span and its pixels.
    fn parts(self, y: usize, left: usize, right: usize, mut each: impl FnMut(usize, &'a [Pixel])) {
        match self {
            Self::Tiles(surface) => {
                for (x, part) in surface.row(y as u32, left as u32, right as u32) {
                    each(x as usize - left, part);
                }
            }
            Self::Whole(pixmap) => {
                let width = usize::from(pixmap.width());
                let pixels = pixmap.data_as_u8_slice().as_chunks::<4>().0;
                each(0, &pixels[y * width + left..y * width + right]);
            }
            Self::Empty => {}
        }
    }

    /// Copies row `y` from `left`, as wide as `row`, over it; what the
    /// source does not hold stays as it was.
    pub(crate) fn parts_into(self, y: usize, left: usize, row: &mut [Pixel]) {
        self.parts(y, left, left + row.len(), |start, part| {
            row[start..start + part.len()].copy_from_slice(part);
        });
    }

    /// Row `y` within `left..right`, transparent where there is nothing.
    fn row(self, y: usize, left: usize, right: usize) -> Vec<Pixel> {
        let mut row = vec![[0; 4]; right - left];
        self.parts(y, left, right, |start, part| {
            row[start..start + part.len()].copy_from_slice(part);
        });
        row
    }
}

/// One surface being put together: the document, or a group.
struct Level<T = Vec<Pixel>, B = (Vec<Pixel>, u8)> {
    row: T,
    /// Alpha painted by this pass-through group, independent of its backdrop.
    /// Only needed when this group or an enclosing one is a clipping base.
    coverage: Option<T>,
    /// The latest unclipped surface and its opacity, while a clipped
    /// sibling still follows.
    base: Option<B>,
}

impl<T, B> Level<T, B> {
    fn new(row: T) -> Self {
        Self {
            row,
            coverage: None,
            base: None,
        }
    }
}

/// For each step, whether a clipped sibling follows it before the next
/// unclipped one, so its pixels must be kept as the base.
fn bases_needed(puts: &[Put]) -> Vec<bool> {
    let mut needed = vec![false; puts.len()];
    let mut last_unclipped: Vec<Option<usize>> = vec![None];
    for (index, put) in puts.iter().enumerate() {
        let composite = match put {
            Put::Begin | Put::BeginThrough => {
                if matches!(put, Put::BeginThrough) {
                    *last_unclipped.last_mut().expect("the document level") = Some(index);
                }
                last_unclipped.push(None);
                continue;
            }
            Put::EndThrough(_) => {
                last_unclipped.pop().expect("a group was begun");
                continue;
            }
            Put::End(composite) => {
                last_unclipped.pop();
                composite
            }
            Put::Over(composite) => composite,
            Put::Filter(_, composite) | Put::MaskedFilter(_, composite, _) => {
                if composite.clipped
                    && let Some(base) = *last_unclipped.last().expect("the document level")
                {
                    needed[base] = true;
                }
                continue;
            }
            Put::Backdrop | Put::Mask(_) => continue,
            Put::Base(_) => {
                *last_unclipped.last_mut().expect("the document level") = None;
                continue;
            }
        };
        let last = last_unclipped.last_mut().expect("the document level");
        if composite.clipped {
            if let Some(base) = *last {
                needed[base] = true;
            }
        } else {
            *last = Some(index);
        }
    }
    needed
}

/// Rows a thread puts together at a time.
const STRIPE: usize = 16;

/// Runs `puts` with `sources` (one per `Over`, `Backdrop` and `Base`, in
/// order) over `background` within `rect` of `out`, on up to `threads`
/// threads. Returns `false` when `stop` was set before every row was done.
pub fn evaluate(
    puts: &[Put],
    background: Option<Pixel>,
    sources: &[Source<'_>],
    rect: PixelRect,
    out: &mut Pixmap,
    threads: usize,
    stop: Option<&AtomicBool>,
) -> bool {
    run(
        puts,
        background,
        sources,
        rect,
        out,
        threads,
        stop,
        None,
        [0, 0],
    )
}

/// `evaluate` of a part of a surface whose pixel 0, 0 is at `origin` on
/// the whole one, so filters lay their patterns where they lie on it.
#[allow(clippy::too_many_arguments)]
pub fn evaluate_at(
    puts: &[Put],
    background: Option<Pixel>,
    sources: &[Source<'_>],
    rect: PixelRect,
    out: &mut Pixmap,
    threads: usize,
    origin: [u32; 2],
) {
    let origin = origin.map(|at| at as usize);
    run(
        puts, background, sources, rect, out, threads, None, None, origin,
    );
}

/// `evaluate` with `overlay` on its source.
pub fn evaluate_with(
    puts: &[Put],
    background: Option<Pixel>,
    sources: &[Source<'_>],
    rect: PixelRect,
    out: &mut Pixmap,
    threads: usize,
    overlay: &Overlay<'_>,
) {
    run(
        puts,
        background,
        sources,
        rect,
        out,
        threads,
        None,
        Some(overlay),
        [0, 0],
    );
}

/// Include all output pixels affected by a change, or the input needed
/// for a viewport. Each successive blur extends that footprint.
pub(crate) fn expanded(
    puts: &[Put],
    [l, t, r, b]: PixelRect,
    size: [u32; 2],
    step: u32,
) -> PixelRect {
    let pad = (blur_radius(puts) as u32).saturating_mul(step);
    [
        l.saturating_sub(pad),
        t.saturating_sub(pad),
        r.saturating_add(pad).min(size[0]),
        b.saturating_add(pad).min(size[1]),
    ]
}

/// Support of a chain of spatial filters, in input and output pixels.
fn blur_radius(puts: &[Put]) -> usize {
    puts.iter()
        .filter_map(|put| match put {
            Put::Filter(kernel, _) | Put::MaskedFilter(kernel, _, _) => {
                kernel.blur_weights().map(|w| w.len().saturating_sub(1))
            }
            _ => None,
        })
        .sum()
}

#[allow(clippy::too_many_arguments)]
fn run(
    puts: &[Put],
    background: Option<Pixel>,
    sources: &[Source<'_>],
    rect: PixelRect,
    out: &mut Pixmap,
    threads: usize,
    stop: Option<&AtomicBool>,
    overlay: Option<&Overlay<'_>>,
    origin: [usize; 2],
) -> bool {
    let width = usize::from(out.width());
    let height = usize::from(out.height());
    let [left, top, right, bottom] = rect.map(|value| value as usize);
    if left >= right || top >= bottom {
        return true;
    }
    let blur_pad = blur_radius(puts);
    if blur_pad > 0 {
        return run_spatial(
            puts,
            background,
            sources,
            [left, top, right, bottom],
            [width, height],
            blur_pad,
            out,
            threads,
            stop,
            overlay,
            origin,
        );
    }
    let needed = bases_needed(puts);
    let row_bytes = width * 4;
    let data = &mut out.data_as_u8_slice_mut()[top * row_bytes..bottom * row_bytes];
    let stripe = |first: usize, target: &mut [u8], levels: &mut Vec<Level>| {
        for (offset, line) in target.chunks_mut(row_bytes).enumerate() {
            let y = first + offset;
            let line = &mut line.as_chunks_mut::<4>().0[left..right];
            let row = Row {
                puts,
                needed: &needed,
                background,
                sources,
                span: [left, right],
                y,
                origin,
            };
            row.evaluate(levels, overlay);
            line.copy_from_slice(&levels[0].row);
        }
    };
    let stripes: Vec<std::sync::Mutex<&mut [u8]>> = data
        .chunks_mut(STRIPE * row_bytes)
        .map(std::sync::Mutex::new)
        .collect();
    let next = AtomicUsize::new(0);
    let stopped = AtomicBool::new(false);
    let work = || {
        let mut levels = Vec::new();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(target) = stripes.get(index) else {
                return;
            };
            if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
                stopped.store(true, Ordering::Relaxed);
                return;
            }
            let mut target = target.lock().expect("one thread per stripe");
            stripe(top + index * STRIPE, &mut target, &mut levels);
        }
    };
    if threads <= 1 || stripes.len() < 2 {
        work();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..threads.min(stripes.len()) {
                scope.spawn(work);
            }
        });
    }
    !stopped.load(Ordering::Relaxed)
}

/// Whole-rect evaluation used when `puts` includes a spatial filter (such as
/// Gaussian blur) that reads neighbouring rows/columns. Expands `rect` by
/// `pad` clamped to `canvas`, runs each step identically to `Stream`, and
/// copies `rect` into `out`.
#[allow(clippy::too_many_arguments)]
fn run_spatial(
    puts: &[Put],
    background: Option<Pixel>,
    sources: &[Source<'_>],
    rect: [usize; 4],
    canvas: [usize; 2],
    pad: usize,
    out: &mut Pixmap,
    threads: usize,
    stop: Option<&AtomicBool>,
    overlay: Option<&Overlay<'_>>,
    origin: [usize; 2],
) -> bool {
    let [left, top, right, bottom] = rect;
    let wl = left.saturating_sub(pad);
    let wt = top.saturating_sub(pad);
    let wr = (right + pad).min(canvas[0]);
    let wb = (bottom + pad).min(canvas[1]);
    let ww = wr - wl;
    let wh = wb - wt;
    let needed = bases_needed(puts);
    let bg = background.unwrap_or([0; 4]);
    let mut levels = vec![Level::new(vec![bg; ww * wh])];
    let mut next = 0usize;

    for (index, put) in puts.iter().enumerate() {
        if stop.is_some_and(|stop| stop.load(Ordering::Relaxed)) {
            return false;
        }
        let keep = needed[index];
        let read_mask = |source: Source<'_>, y| {
            let mut mask = source.row(y, wl, wr);
            if let Some(overlay) = overlay.filter(|overlay| overlay.source == next) {
                for (offset, pixel) in mask.iter_mut().enumerate() {
                    (overlay.apply)(wl + offset, y, pixel);
                }
            }
            mask
        };
        match put {
            Put::Begin => {
                levels.push(Level::new(vec![[0; 4]; ww * wh]));
            }
            Put::BeginThrough => {
                let parent = levels.last().expect("the document level");
                let mut child = Level::new(parent.row.clone());
                if keep || parent.coverage.is_some() {
                    child.coverage = Some(vec![[0; 4]; ww * wh]);
                }
                levels.push(child);
            }
            Put::EndThrough(inverted) => {
                let mut child = levels.pop().expect("a group was begun");
                let parent = levels.last_mut().expect("the document level");
                for ly in 0..wh {
                    let span = ly * ww..(ly + 1) * ww;
                    let mask = inverted.map(|_| read_mask(sources[next], wt + ly));
                    pass_row(
                        &parent.row[span.clone()],
                        &mut child.row[span.clone()],
                        child
                            .coverage
                            .as_mut()
                            .map(|pixels| &mut pixels[span.clone()]),
                        parent.coverage.as_mut().map(|pixels| &mut pixels[span]),
                        mask.as_deref().zip(*inverted),
                    );
                }
                parent.row = child.row;
                parent.base = child.coverage.map(|pixels| (pixels, 255));
                next += usize::from(inverted.is_some());
            }
            Put::End(composite) => {
                let group = levels.pop().expect("a group was begun");
                let parent = levels.last_mut().expect("the document level");
                over(
                    parent,
                    std::iter::once((0, group.row.as_slice())),
                    *composite,
                    keep,
                    ww * wh,
                );
            }
            Put::Over(composite) => {
                let source = sources[next];
                let touch = overlay
                    .filter(|overlay| overlay.source == next)
                    .map(|overlay| overlay.apply);
                let mut buf = vec![[0; 4]; ww * wh];
                for ly in 0..wh {
                    let y = wt + ly;
                    let row_out = &mut buf[ly * ww..(ly + 1) * ww];
                    if let Some(moved) = &composite.moved {
                        let row = transform::row(source, moved, y, wl, wr, touch);
                        row_out.copy_from_slice(&row);
                    } else {
                        source.parts_into(y, wl, row_out);
                        if let Some(apply) = touch {
                            for (lx, px) in row_out.iter_mut().enumerate() {
                                apply(wl + lx, y, px);
                            }
                        }
                    }
                }
                let parent = levels.last_mut().expect("the document level");
                over(
                    parent,
                    std::iter::once((0, buf.as_slice())),
                    *composite,
                    keep,
                    ww * wh,
                );
                next += 1;
            }
            Put::Backdrop => {
                let source = sources[next];
                let dst = &mut levels.last_mut().expect("the document level").row;
                dst.fill([0; 4]);
                for ly in 0..wh {
                    let row_out = &mut dst[ly * ww..(ly + 1) * ww];
                    source.parts_into(wt + ly, wl, row_out);
                }
                next += 1;
            }
            Put::Base(opacity) => {
                let source = sources[next];
                let mut buf = vec![[0; 4]; ww * wh];
                for ly in 0..wh {
                    let row_out = &mut buf[ly * ww..(ly + 1) * ww];
                    source.parts_into(wt + ly, wl, row_out);
                }
                levels.last_mut().expect("the document level").base =
                    Some((buf, opacity_level(*opacity)));
                next += 1;
            }
            Put::Mask(inverted) => {
                let source = sources[next];
                let dst = &mut levels.last_mut().expect("the document level").row;
                for ly in 0..wh {
                    let mask = read_mask(source, wt + ly);
                    mask_row(&mut dst[ly * ww..(ly + 1) * ww], &mask, *inverted);
                }
                next += 1;
            }
            Put::Filter(kernel, composite) => {
                let Level { row: dst, base, .. } = levels.last_mut().expect("the document level");
                let base_ref = base.as_ref().filter(|_| composite.clipped);
                if let Some(weights) = kernel.blur_weights() {
                    blur_block(dst, base_ref, ww, wh, weights, *composite, threads);
                } else {
                    for ly in 0..wh {
                        let y = wt + ly + origin[1];
                        let x = wl + origin[0];
                        let row = &mut dst[ly * ww..(ly + 1) * ww];
                        let base_row =
                            base_ref.map(|(b, bo)| (b[ly * ww..(ly + 1) * ww].to_vec(), *bo));
                        filter(row, base_row.as_ref(), kernel, *composite, x, y);
                    }
                }
            }
            Put::MaskedFilter(kernel, composite, inverted) => {
                let mask_src = sources[next];
                let Level { row: dst, base, .. } = levels.last_mut().expect("the document level");
                let before = dst.clone();
                let base_ref = base.as_ref().filter(|_| composite.clipped);
                if let Some(weights) = kernel.blur_weights() {
                    blur_block(dst, base_ref, ww, wh, weights, *composite, threads);
                } else {
                    for ly in 0..wh {
                        let y = wt + ly + origin[1];
                        let x = wl + origin[0];
                        let row = &mut dst[ly * ww..(ly + 1) * ww];
                        let base_row =
                            base_ref.map(|(b, bo)| (b[ly * ww..(ly + 1) * ww].to_vec(), *bo));
                        filter(row, base_row.as_ref(), kernel, *composite, x, y);
                    }
                }
                for ly in 0..wh {
                    let mask = read_mask(mask_src, wt + ly);
                    mix_masked(
                        &before[ly * ww..(ly + 1) * ww],
                        &mut dst[ly * ww..(ly + 1) * ww],
                        &mask,
                        *inverted,
                    );
                }
                next += 1;
            }
        }
    }

    let final_buf = &levels[0].row;
    let out_w = canvas[0];
    let out_pixels = out.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
    for y in top..bottom {
        let sy = y - wt;
        let sx = left - wl;
        out_pixels[y * out_w + left..y * out_w + right]
            .copy_from_slice(&final_buf[sy * ww + sx..sy * ww + sx + (right - left)]);
    }
    true
}

fn blur_block(
    dst: &mut [Pixel],
    base: Option<&(Vec<Pixel>, u8)>,
    width: usize,
    height: usize,
    weights: &[u32],
    composite: Composite,
    threads: usize,
) {
    let opacity = opacity_level(composite.opacity);
    if opacity == 0 || width == 0 || height == 0 || weights.is_empty() {
        return;
    }
    let radius = weights.len() - 1;
    let mut temp = vec![[0u8; 4]; width * height];
    let src_ref: &[Pixel] = dst;

    // Horizontal pass.
    let h_stripes: Vec<std::sync::Mutex<(usize, &mut [Pixel])>> = temp
        .chunks_mut(STRIPE * width)
        .enumerate()
        .map(|(i, rows)| std::sync::Mutex::new((i * STRIPE, rows)))
        .collect();
    let next = AtomicUsize::new(0);
    let h_work = || {
        loop {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            let Some(stripe) = h_stripes.get(idx) else {
                return;
            };
            let mut guard = stripe.lock().expect("one thread per stripe");
            let (first, rows) = &mut *guard;
            for (dy, out_row) in rows.chunks_mut(width).enumerate() {
                let y = *first + dy;
                let in_row = &src_ref[y * width..(y + 1) * width];
                for (x, out_px) in out_row.iter_mut().enumerate() {
                    let mut acc = [0u64; 4];
                    let w0 = u64::from(weights[0]);
                    let p0 = in_row[x];
                    for c in 0..4 {
                        acc[c] = u64::from(p0[c]) * w0;
                    }
                    for (k, &wk) in weights.iter().enumerate().skip(1) {
                        let w = u64::from(wk);
                        let lx = x.saturating_sub(k);
                        let rx = (x + k).min(width - 1);
                        let pl = in_row[lx];
                        let pr = in_row[rx];
                        for c in 0..4 {
                            acc[c] += (u64::from(pl[c]) + u64::from(pr[c])) * w;
                        }
                    }
                    *out_px = acc.map(|v| ((v + 32_768) >> 16).min(255) as u8);
                }
            }
        }
    };
    if threads <= 1 || h_stripes.len() < 2 {
        h_work();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..threads.min(h_stripes.len()) {
                scope.spawn(h_work);
            }
        });
    }
    drop(h_stripes);

    // Vertical pass + composite/opacity/clipping directly back into `dst`.
    let temp_ref: &[Pixel] = &temp;
    let v_stripes: Vec<std::sync::Mutex<(usize, &mut [Pixel])>> = dst
        .chunks_mut(STRIPE * width)
        .enumerate()
        .map(|(i, rows)| std::sync::Mutex::new((i * STRIPE, rows)))
        .collect();
    let next_v = AtomicUsize::new(0);
    let v_work = || {
        loop {
            let idx = next_v.fetch_add(1, Ordering::Relaxed);
            let Some(stripe) = v_stripes.get(idx) else {
                return;
            };
            let mut guard = stripe.lock().expect("one thread per stripe");
            let (first, rows) = &mut *guard;
            for (dy, out_row) in rows.chunks_mut(width).enumerate() {
                let y = *first + dy;
                for (x, target) in out_row.iter_mut().enumerate() {
                    let share = match base {
                        Some((b, bo)) => mul(mul(b[y * width + x][3], *bo), opacity),
                        None if composite.clipped => 0,
                        None => opacity,
                    };
                    if share == 0 {
                        continue;
                    }
                    let mut acc = [0u64; 4];
                    let w0 = u64::from(weights[0]);
                    let p0 = temp_ref[y * width + x];
                    for c in 0..4 {
                        acc[c] = u64::from(p0[c]) * w0;
                    }
                    for (k, &wk) in weights.iter().enumerate().skip(1) {
                        let w = u64::from(wk);
                        let uy = y.saturating_sub(k);
                        let ly = (y + k).min(height - 1);
                        let pu = temp_ref[uy * width + x];
                        let pd = temp_ref[ly * width + x];
                        for c in 0..4 {
                            acc[c] += (u64::from(pu[c]) + u64::from(pd[c])) * w;
                        }
                    }
                    let blurred = acc.map(|v| ((v + 32_768) >> 16).min(255) as u8);
                    let changed = if matches!(composite.blend, Blend::Normal | Blend::Through)
                        || target[3] == 0
                    {
                        blurred
                    } else if blurred[3] == 0 {
                        [0; 4]
                    } else {
                        let ba = u32::from(target[3]);
                        let sa = u32::from(blurred[3]);
                        let mut opaque = [
                            ((u32::from(target[0]) * 255 + ba / 2) / ba).min(255) as u8,
                            ((u32::from(target[1]) * 255 + ba / 2) / ba).min(255) as u8,
                            ((u32::from(target[2]) * 255 + ba / 2) / ba).min(255) as u8,
                            255,
                        ];
                        let src = [
                            ((u32::from(blurred[0]) * 255 + sa / 2) / sa).min(255) as u8,
                            ((u32::from(blurred[1]) * 255 + sa / 2) / sa).min(255) as u8,
                            ((u32::from(blurred[2]) * 255 + sa / 2) / sa).min(255) as u8,
                            255,
                        ];
                        blend(composite.blend, &mut opaque, src);
                        [
                            div255(u32::from(opaque[0]) * sa),
                            div255(u32::from(opaque[1]) * sa),
                            div255(u32::from(opaque[2]) * sa),
                            blurred[3],
                        ]
                    };
                    if share == 255 {
                        *target = changed;
                    } else {
                        let (s, r) = (u32::from(share), u32::from(255 - share));
                        for c in 0..4 {
                            target[c] =
                                div255(u32::from(changed[c]) * s + u32::from(target[c]) * r);
                        }
                        for c in 0..3 {
                            target[c] = target[c].min(target[3]);
                        }
                    }
                }
            }
        }
    };
    let _ = radius;
    if threads <= 1 || v_stripes.len() < 2 {
        v_work();
    } else {
        std::thread::scope(|scope| {
            for _ in 0..threads.min(v_stripes.len()) {
                scope.spawn(v_work);
            }
        });
    }
}

/// Something drawn on one source's pixels as they are put together, such as
/// a stroke being drawn.
pub struct Overlay<'a> {
    /// The source's place in the sources.
    pub source: usize,
    /// Changes the source's pixel at `x`, `y`.
    pub apply: crate::transform::Touch<'a>,
}

/// One row of a program run.
struct Row<'a, 'b> {
    puts: &'a [Put],
    needed: &'a [bool],
    background: Option<Pixel>,
    sources: &'a [Source<'b>],
    span: [usize; 2],
    y: usize,
    /// Where the surface's pixel 0, 0 is on the whole one.
    origin: [usize; 2],
}

impl Row<'_, '_> {
    fn evaluate(&self, levels: &mut Vec<Level>, overlay: Option<&Overlay<'_>>) {
        let [left, right] = self.span;
        let span = right - left;
        let start = |depth: usize, levels: &mut Vec<Level>, fill: Pixel| {
            if levels.len() == depth {
                levels.push(Level::new(Vec::new()));
            }
            let level = &mut levels[depth];
            level.row.clear();
            level.row.resize(span, fill);
            level.base = None;
            level.coverage = None;
        };
        start(0, levels, self.background.unwrap_or([0; 4]));
        let mut depth = 0;
        let mut next = 0;
        let read_mask = |at: usize| {
            let mut mask = self.sources[at].row(self.y, left, right);
            if let Some(overlay) = overlay.filter(|overlay| overlay.source == at) {
                for (offset, pixel) in mask.iter_mut().enumerate() {
                    (overlay.apply)(left + offset, self.y, pixel);
                }
            }
            mask
        };
        for (index, put) in self.puts.iter().enumerate() {
            match put {
                Put::Begin | Put::BeginThrough => {
                    depth += 1;
                    start(depth, levels, [0; 4]);
                    if matches!(put, Put::BeginThrough) {
                        let (lower, upper) = levels.split_at_mut(depth);
                        let parent = &lower[depth - 1];
                        upper[0].row.copy_from_slice(&parent.row);
                        if self.needed[index] || parent.coverage.is_some() {
                            upper[0].coverage = Some(vec![[0; 4]; span]);
                        }
                    }
                }
                Put::End(composite) => {
                    depth -= 1;
                    let (lower, upper) = levels.split_at_mut(depth + 1);
                    let parts = std::iter::once((0, upper[0].row.as_slice()));
                    over(
                        &mut lower[depth],
                        parts,
                        *composite,
                        self.needed[index],
                        span,
                    );
                }
                Put::Over(composite) => {
                    let source = self.sources[next];
                    let level = &mut levels[depth];
                    let touch = overlay
                        .filter(|overlay| overlay.source == next)
                        .map(|overlay| overlay.apply);
                    if let Some(moved) = &composite.moved {
                        let row = transform::row(source, moved, self.y, left, right, touch);
                        let whole = std::iter::once((0, row.as_slice()));
                        over(level, whole, *composite, self.needed[index], span);
                        next += 1;
                        continue;
                    }
                    match overlay.filter(|overlay| overlay.source == next) {
                        Some(overlay) => {
                            let mut row = source.row(self.y, left, right);
                            for (offset, pixel) in row.iter_mut().enumerate() {
                                (overlay.apply)(left + offset, self.y, pixel);
                            }
                            let whole = std::iter::once((0, row.as_slice()));
                            over(level, whole, *composite, self.needed[index], span);
                        }
                        None => {
                            let mut parts = Vec::new();
                            source.parts(self.y, left, right, |start, part| {
                                parts.push((start, part));
                            });
                            over(
                                level,
                                parts.into_iter(),
                                *composite,
                                self.needed[index],
                                span,
                            );
                        }
                    }
                    next += 1;
                }
                Put::Backdrop => {
                    let level = &mut levels[depth];
                    level.row.fill([0; 4]);
                    self.sources[next].parts(self.y, left, right, |start, part| {
                        level.row[start..start + part.len()].copy_from_slice(part);
                    });
                    next += 1;
                }
                Put::Base(opacity) => {
                    let row = self.sources[next].row(self.y, left, right);
                    levels[depth].base = Some((row, opacity_level(*opacity)));
                    next += 1;
                }
                Put::Mask(inverted) => {
                    mask_row(&mut levels[depth].row, &read_mask(next), *inverted);
                    next += 1;
                }
                Put::EndThrough(inverted) => {
                    let (lower, upper) = levels.split_at_mut(depth);
                    let parent = &mut lower[depth - 1];
                    let child = &mut upper[0];
                    let mask = inverted.map(|_| read_mask(next));
                    pass_row(
                        &parent.row,
                        &mut child.row,
                        child.coverage.as_deref_mut(),
                        parent.coverage.as_deref_mut(),
                        mask.as_deref().zip(*inverted),
                    );
                    std::mem::swap(&mut parent.row, &mut child.row);
                    parent.base = child.coverage.take().map(|pixels| (pixels, 255));
                    depth -= 1;
                    next += usize::from(inverted.is_some());
                }
                Put::Filter(kernel, composite) => {
                    let level = &mut levels[depth];
                    let base = level.base.as_ref().filter(|_| composite.clipped);
                    let [x, y] = [left + self.origin[0], self.y + self.origin[1]];
                    filter(&mut level.row, base, kernel, *composite, x, y);
                }
                Put::MaskedFilter(kernel, composite, inverted) => {
                    let mask = read_mask(next);
                    let level = &mut levels[depth];
                    let before = level.row.clone();
                    let base = level.base.as_ref().filter(|_| composite.clipped);
                    let [x, y] = [left + self.origin[0], self.y + self.origin[1]];
                    filter(&mut level.row, base, kernel, *composite, x, y);
                    mix_masked(&before, &mut level.row, &mask, *inverted);
                    next += 1;
                }
            }
        }
    }
}

/// Changes `row`, which starts at `left` on row `y`, with `kernel`: its
/// colour blended over each pixel, mixed in by the opacity (cut to `base`
/// when clipped), keeping each pixel's alpha.
fn filter(
    row: &mut [Pixel],
    base: Option<&(Vec<Pixel>, u8)>,
    kernel: &Kernel,
    composite: Composite,
    left: usize,
    y: usize,
) {
    let opacity = opacity_level(composite.opacity);
    for (offset, target) in row.iter_mut().enumerate() {
        let share = match base {
            Some((base, base_opacity)) => mul(mul(base[offset][3], *base_opacity), opacity),
            None if composite.clipped => 0,
            None => opacity,
        };
        if share == 0 || target[3] == 0 {
            continue;
        }
        let x = (left + offset) as u32;
        let changed = if composite.blend == Blend::Normal {
            kernel.apply(x, y as u32, *target)
        } else {
            let Some(made) = kernel.made(x, y as u32, *target) else {
                continue;
            };
            blended_alike(composite.blend, *target, made)
        };
        let (share, rest) = (u32::from(share), u32::from(255 - share));
        for channel in 0..3 {
            target[channel] =
                div255(u32::from(changed[channel]) * share + u32::from(target[channel]) * rest);
        }
    }
}

/// The straight colour `made` (each channel 0 to 255²) blended with `mode`
/// over the premultiplied `target`. A filter covers each pixel exactly as
/// the pixel does, so the two straight colours blend as if both were opaque
/// and the result takes the pixel's alpha; blending them premultiplied would
/// count the part each leaves uncovered.
fn blended_alike(mode: Blend, target: Pixel, made: [u32; 3]) -> Pixel {
    let alpha = u32::from(target[3]);
    // Rounded as `ugu_core::filter` takes the pixel's straight colour.
    let straight = |channel: usize| ((u32::from(target[channel]) * 255 + alpha / 2) / alpha) as u8;
    let mut opaque = [straight(0), straight(1), straight(2), 255];
    blend(
        mode,
        &mut opaque,
        [div255(made[0]), div255(made[1]), div255(made[2]), 255],
    );
    let covered = |channel: usize| div255(u32::from(opaque[channel]) * alpha);
    [covered(0), covered(1), covered(2), target[3]]
}

/// Puts `parts` of a surface (where each starts in the span, and its
/// pixels; transparent elsewhere) over `level`.
fn over<'a>(
    level: &mut Level<impl AsMut<[Pixel]>>,
    parts: impl Iterator<Item = (usize, &'a [Pixel])>,
    composite: Composite,
    keep: bool,
    span: usize,
) {
    let opacity = opacity_level(composite.opacity);
    let base = if composite.clipped {
        level.base.take()
    } else {
        None
    };
    let mut kept = (keep && !composite.clipped).then(|| vec![[0; 4]; span]);
    for (start, part) in parts {
        if let Some(kept) = kept.as_mut() {
            kept[start..start + part.len()].copy_from_slice(part);
        }
        let targets = &mut level.row.as_mut()[start..start + part.len()];
        for (offset, (target, &pixel)) in targets.iter_mut().zip(part).enumerate() {
            if pixel[3] == 0 {
                continue;
            }
            let mut pixel = pixel;
            if let Some((base, base_opacity)) = &base {
                let cover = mul(base[start + offset][3], *base_opacity);
                pixel = pixel.map(|value| mul(value, cover));
            }
            let source = pixel.map(|value| mul(value, opacity));
            if let Some(coverage) = &mut level.coverage {
                let a = &mut coverage.as_mut()[start + offset][3];
                *a = over_alpha(composite.blend, source[3], *a);
            }
            blend(composite.blend, target, source);
        }
    }
    level.base = if composite.clipped {
        base
    } else {
        kept.map(|kept| (kept, opacity))
    };
}

/// A base kept by `Stream`.
pub enum Kept {
    Tiles(TiledSurface),
    Whole(Pixmap),
}

impl Kept {
    pub fn source(&self) -> Source<'_> {
        match self {
            Self::Tiles(surface) => Source::Tiles(surface),
            Self::Whole(pixmap) => Source::Whole(pixmap),
        }
    }
}

/// Runs a program one step at a time over whole surfaces, so a step's
/// source can be made just before it and let go after: only a surface per
/// open group and the current base stay. Each pixel goes through the same
/// arithmetic in the same order as `evaluate`, so the result is the same.
pub struct Stream {
    size: [u32; 2],
    threads: usize,
    needed: Vec<bool>,
    /// The step to run next.
    at: usize,
    levels: Vec<Level<Pixmap, KeptBase>>,
}

/// A base `Stream` keeps: its pixels, opacity level and move.
struct KeptBase {
    kept: Kept,
    opacity: u8,
    moved: Option<Moved>,
}

impl Stream {
    pub fn new(puts: &[Put], size: [u32; 2], background: Option<Pixel>, threads: usize) -> Self {
        let mut root = Pixmap::new(size[0] as u16, size[1] as u16);
        if let Some(background) = background {
            root.data_as_u8_slice_mut()
                .as_chunks_mut::<4>()
                .0
                .fill(background);
        }
        Self {
            size,
            threads,
            needed: bases_needed(puts),
            at: 0,
            levels: vec![Level::new(root)],
        }
    }

    /// Runs `put`, the next step of the program, with `source` for steps
    /// that take one.
    pub fn step(&mut self, put: Put, source: Option<Kept>) {
        if let Put::Filter(kernel, composite) = &put {
            self.at += 1;
            self.filter(kernel, *composite);
            return;
        }
        if let Put::MaskedFilter(kernel, composite, inverted) = &put {
            self.at += 1;
            let mask_kept = source.expect("a mask source for masked filter");
            let width = self.size[0] as usize;
            let height = self.size[1] as usize;
            let before = self
                .levels
                .last()
                .expect("the document level")
                .row
                .data_as_u8_slice()
                .as_chunks::<4>()
                .0
                .to_vec();
            self.filter(kernel, *composite);
            let target = &mut self.levels.last_mut().expect("the document level").row;
            let after = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
            let mask_src = mask_kept.source();
            for y in 0..height {
                let mask = mask_src.row(y, 0, width);
                mix_masked(
                    &before[y * width..(y + 1) * width],
                    &mut after[y * width..(y + 1) * width],
                    &mask,
                    *inverted,
                );
            }
            return;
        }
        let keep = self.needed[self.at];
        self.at += 1;
        match put {
            Put::Begin => {
                let surface = Pixmap::new(self.size[0] as u16, self.size[1] as u16);
                self.levels.push(Level::new(surface));
            }
            Put::BeginThrough => {
                let parent = self.levels.last().expect("the document level");
                let mut child = Level::new(parent.row.clone());
                if keep || parent.coverage.is_some() {
                    child.coverage = Some(Pixmap::new(self.size[0] as u16, self.size[1] as u16));
                }
                self.levels.push(child);
            }
            Put::EndThrough(inverted) => {
                let mut child = self.levels.pop().expect("a group was begun");
                let parent = self.levels.last_mut().expect("the document level");
                let width = self.size[0] as usize;
                let before = parent.row.data_as_u8_slice().as_chunks::<4>().0;
                let after = child.row.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
                let mut coverage = child
                    .coverage
                    .as_mut()
                    .map(|pixels| pixels.data_as_u8_slice_mut().as_chunks_mut::<4>().0);
                let mut outer = parent
                    .coverage
                    .as_mut()
                    .map(|pixels| pixels.data_as_u8_slice_mut().as_chunks_mut::<4>().0);
                for (y, row) in after.chunks_exact_mut(width).enumerate() {
                    let span = y * width..(y + 1) * width;
                    let mask = source.as_ref().map(|mask| mask.source().row(y, 0, width));
                    pass_row(
                        &before[span.clone()],
                        row,
                        coverage.as_mut().map(|c| &mut c[span.clone()]),
                        outer.as_mut().map(|c| &mut c[span]),
                        mask.as_deref().zip(inverted),
                    );
                }
                parent.row = child.row;
                parent.base = child.coverage.map(|pixels| KeptBase {
                    kept: Kept::Whole(pixels),
                    opacity: 255,
                    moved: None,
                });
            }
            Put::End(composite) => {
                let group = self.levels.pop().expect("a group was begun");
                self.over(Kept::Whole(group.row), composite, keep);
            }
            Put::Over(composite) => {
                self.over(source.expect("a source for the step"), composite, keep);
            }
            Put::Mask(inverted) => {
                let mask_kept = source.expect("a mask source for the step");
                let target = &mut self.levels.last_mut().expect("the document level").row;
                let [width, height] = self.size.map(|edge| edge as usize);
                let out = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
                let mask_src = mask_kept.source();
                for y in 0..height {
                    let mask = mask_src.row(y, 0, width);
                    mask_row(&mut out[y * width..(y + 1) * width], &mask, inverted);
                }
            }
            Put::Backdrop => {
                let source = source.expect("a source for the step");
                let target = &mut self.levels.last_mut().expect("the document level").row;
                let [width, height] = self.size.map(|edge| edge as usize);
                let out = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
                for y in 0..height {
                    let row = source.source().row(y, 0, width);
                    out[y * width..(y + 1) * width].copy_from_slice(&row);
                }
            }
            Put::Base(opacity) => {
                let source = source.expect("a source for the step");
                self.levels.last_mut().expect("the document level").base = Some(KeptBase {
                    kept: source,
                    opacity: opacity_level(opacity),
                    moved: None,
                });
            }
            Put::Filter(..) | Put::MaskedFilter(..) => unreachable!("run above"),
        }
    }

    fn filter(&mut self, kernel: &Kernel, composite: Composite) {
        let width = self.size[0] as usize;
        let height = self.size[1] as usize;
        let threads = self.threads;
        let Level {
            row: target, base, ..
        } = self.levels.last_mut().expect("the document level");
        let base = base.as_ref().filter(|_| composite.clipped);
        if let Some(weights) = kernel.blur_weights() {
            let base_pixels = base.map(|base| {
                let mut buf = vec![[0; 4]; width * height];
                let source = base.kept.source();
                for y in 0..height {
                    let row = match &base.moved {
                        Some(moved) => transform::row(source, moved, y, 0, width, None),
                        None => source.row(y, 0, width),
                    };
                    buf[y * width..(y + 1) * width].copy_from_slice(&row);
                }
                (buf, base.opacity)
            });
            let dst = target.data_as_u8_slice_mut().as_chunks_mut::<4>().0;
            blur_block(
                dst,
                base_pixels.as_ref(),
                width,
                height,
                weights,
                composite,
                threads,
            );
            return;
        }
        let stripes: Vec<std::sync::Mutex<(usize, &mut [Pixel])>> = target
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .chunks_mut(STRIPE * width)
            .enumerate()
            .map(|(index, rows)| std::sync::Mutex::new((index * STRIPE, rows)))
            .collect();
        let next = AtomicUsize::new(0);
        let work = || {
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(stripe) = stripes.get(index) else {
                    return;
                };
                let mut stripe = stripe.lock().expect("one thread per stripe");
                let (first, rows) = &mut *stripe;
                for (offset, line) in rows.chunks_mut(width).enumerate() {
                    let y = *first + offset;
                    let base_row = base.map(|base| {
                        let source = base.kept.source();
                        let row = match &base.moved {
                            Some(moved) => transform::row(source, moved, y, 0, width, None),
                            None => source.row(y, 0, width),
                        };
                        (row, base.opacity)
                    });
                    filter(line, base_row.as_ref(), kernel, composite, 0, y);
                }
            }
        };
        if threads <= 1 || stripes.len() < 2 {
            work();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..threads.min(stripes.len()) {
                    scope.spawn(work);
                }
            });
        }
    }

    /// The finished document.
    pub fn finish(mut self) -> Pixmap {
        assert_eq!(self.levels.len(), 1, "every group was ended");
        self.levels.pop().expect("the document level").row
    }

    fn over(&mut self, source: Kept, composite: Composite, keep: bool) {
        let width = self.size[0] as usize;
        let threads = self.threads;
        let Level {
            row: target,
            base,
            coverage,
        } = self.levels.last_mut().expect("the document level");
        let mut bands = coverage.as_mut().map(|pixels| {
            pixels
                .data_as_u8_slice_mut()
                .as_chunks_mut::<4>()
                .0
                .chunks_mut(STRIPE * width)
        });
        let base_ref = if composite.clipped {
            base.as_ref()
        } else {
            None
        };
        let stripes: Vec<_> = target
            .data_as_u8_slice_mut()
            .as_chunks_mut::<4>()
            .0
            .chunks_mut(STRIPE * width)
            .enumerate()
            .map(|(index, rows)| {
                let coverage = bands
                    .as_mut()
                    .map(|chunks| chunks.next().expect("matching coverage stripe"));
                std::sync::Mutex::new((index * STRIPE, rows, coverage))
            })
            .collect();
        let next = AtomicUsize::new(0);
        let work = || {
            loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(stripe) = stripes.get(index) else {
                    return;
                };
                let mut stripe = stripe.lock().expect("one thread per stripe");
                let (first, rows, coverage) = &mut *stripe;
                for (offset, line) in rows.chunks_mut(width).enumerate() {
                    let y = *first + offset;
                    let mut level = Level {
                        row: line,
                        coverage: coverage
                            .as_mut()
                            .map(|c| &mut c[offset * width..(offset + 1) * width]),
                        base: base_ref.map(|base| {
                            let source = base.kept.source();
                            let row = match &base.moved {
                                Some(moved) => transform::row(source, moved, y, 0, width, None),
                                None => source.row(y, 0, width),
                            };
                            (row, base.opacity)
                        }),
                    };
                    match &composite.moved {
                        Some(moved) => {
                            let row = transform::row(source.source(), moved, y, 0, width, None);
                            let whole = std::iter::once((0, row.as_slice()));
                            over(&mut level, whole, composite, false, width);
                        }
                        None => {
                            let mut parts = Vec::new();
                            source
                                .source()
                                .parts(y, 0, width, |start, part| parts.push((start, part)));
                            over(&mut level, parts.into_iter(), composite, false, width);
                        }
                    }
                }
            }
        };
        if threads <= 1 || stripes.len() < 2 {
            work();
        } else {
            std::thread::scope(|scope| {
                for _ in 0..threads.min(stripes.len()) {
                    scope.spawn(work);
                }
            });
        }
        drop(stripes);
        if !composite.clipped {
            *base = keep.then(|| KeptBase {
                kept: source,
                opacity: opacity_level(composite.opacity),
                moved: composite.moved,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The W3C formula in f32 on premultiplied values.
    fn reference(mode: Blend, source: Pixel, backdrop: Pixel) -> [f32; 4] {
        let s = source.map(|value| f32::from(value) / 255.0);
        let b = backdrop.map(|value| f32::from(value) / 255.0);
        let (sa, ba) = (s[3], b[3]);
        let mut out = [0.0; 4];
        for c in 0..3 {
            let mixed = match mode {
                Blend::Normal => s[c] * ba,
                Blend::Multiply => s[c] * b[c],
                Blend::Screen => s[c] * ba + b[c] * sa - s[c] * b[c],
                Blend::Overlay if 2.0 * b[c] <= ba => 2.0 * s[c] * b[c],
                Blend::Overlay => sa * ba - 2.0 * (ba - b[c]) * (sa - s[c]),
                _ => s[c] * ba,
            };
            out[c] = s[c] * (1.0 - ba) + b[c] * (1.0 - sa) + mixed;
        }
        out[3] = sa + ba - sa * ba;
        out.map(|value| value * 255.0)
    }

    /// A premultiplied pixel from a counter.
    fn pixel(seed: u32) -> Pixel {
        let mut state = seed.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as u8
        };
        let alpha = next();
        [
            mul(next(), alpha),
            mul(next(), alpha),
            mul(next(), alpha),
            alpha,
        ]
    }

    #[test]
    fn blend_modes_are_within_one_level_of_the_formulas() {
        for mode in [
            Blend::Normal,
            Blend::Multiply,
            Blend::Screen,
            Blend::Overlay,
        ] {
            for seed in 0..20_000 {
                let (source, backdrop) = (pixel(seed), pixel(seed + 1_000_000));
                let mut target = backdrop;
                blend(mode, &mut target, source);
                let expected = reference(mode, source, backdrop);
                for channel in 0..4 {
                    let off = (f32::from(target[channel]) - expected[channel]).abs();
                    assert!(
                        off <= 1.0,
                        "{mode:?} {source:?} over {backdrop:?}: {target:?} vs {expected:?}"
                    );
                }
                assert!(target[..3].iter().all(|&value| value <= target[3]));
            }
        }
    }

    #[test]
    fn a_filter_blends_alike_over_a_half_covered_pixel_and_leaves_what_it_leaves() {
        use ugu_core::filter::{Effect, Screentone, ToneShape};
        use ugu_core::ops::Rgba8;
        let tone = |paper| {
            Effect::Screentone(Screentone {
                shape: ToneShape::Dot,
                size: 8,
                angle: 0,
                ink: Rgba8([0, 0, 0, 255]),
                paper,
            })
            .kernel(1)
        };
        let filtered = |kernel: &Kernel, blend, x: usize, pixel| {
            let mut row = vec![[0; 4]; x + 1];
            row[x] = pixel;
            let composite = Composite {
                blend,
                opacity: 1.0,
                clipped: false,
                moved: None,
            };
            filter(&mut row, None, kernel, composite, 0, 0);
            row[x]
        };
        // White paper at a cell's corner: a half-covered grey changes as an
        // opaque one does, and stays half covered.
        let paper = tone(Some(Rgba8([255, 255, 255, 255])));
        for (blend, opaque) in [
            (Blend::Multiply, [128, 128, 128, 255]),
            (Blend::Screen, [255; 4]),
            (Blend::Overlay, [255; 4]),
        ] {
            assert_eq!(filtered(&paper, blend, 0, [128, 128, 128, 255]), opaque);
            let half = opaque.map(|channel| div255(u32::from(channel) * 128));
            assert_eq!(
                filtered(&paper, blend, 0, [64, 64, 64, 128]),
                [half[0], half[1], half[2], 128],
                "{blend:?}"
            );
        }
        // Without paper, the pixels between the ink stay as they are in any
        // mode.
        let ink = tone(None);
        let grey = [150, 150, 150, 255];
        let between = (0..8)
            .find(|&x| ink.made(x as u32, 0, grey).is_none())
            .expect("a pixel between the dots");
        for blend in [
            Blend::Normal,
            Blend::Multiply,
            Blend::Screen,
            Blend::Overlay,
        ] {
            assert_eq!(filtered(&ink, blend, between, grey), grey, "{blend:?}");
        }
    }

    #[test]
    fn a_base_is_kept_only_while_clipped_siblings_follow() {
        let over = |clipped| {
            Put::Over(Composite {
                blend: Blend::Normal,
                opacity: 1.0,
                clipped,
                moved: None,
            })
        };
        let puts = [
            over(false),
            over(true),
            Put::Begin,
            over(false),
            over(false),
            Put::End(Composite {
                blend: Blend::Normal,
                opacity: 1.0,
                clipped: false,
                moved: None,
            }),
            over(true),
            over(false),
            Put::Backdrop,
            Put::Base(0.5),
            over(true),
        ];
        assert_eq!(
            bases_needed(&puts),
            [
                true, false, false, false, false, true, false, false, false, false, false
            ]
        );
    }

    #[test]
    fn gaussian_blur_non_normal_blend_preserves_uniform_semitransparent_alpha() {
        let kernel = ugu_core::filter::Effect::GaussianBlur { radius: 20 }.kernel(1);
        let weights = kernel.blur_weights().unwrap();
        for mode in [Blend::Multiply, Blend::Screen, Blend::Overlay] {
            let mut pixels = vec![[128u8, 64, 0, 128]; 16 * 16];
            blur_block(
                &mut pixels,
                None,
                16,
                16,
                weights,
                Composite {
                    blend: mode,
                    opacity: 1.0,
                    clipped: false,
                    moved: None,
                },
                1,
            );
            let center = pixels[8 * 16 + 8];
            assert_eq!(center[3], 128, "{mode:?} inflated alpha to {}", center[3]);
            assert!(center[0] <= center[3] && center[1] <= center[3] && center[2] <= center[3]);
        }
    }
}
