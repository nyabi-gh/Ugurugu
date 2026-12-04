// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Strokes and fills painted through a pattern (`ugu_core::pattern`). A
//! full render paints them with the pattern's tile repeated from the
//! layer's pixel origin, in the colour where it paints and transparent
//! elsewhere; the split and the live stroke skip the pixels it does not
//! paint. At full size the tile's pixels fall on the layer's, so both give
//! the same bytes; drawn smaller, each pixel takes the tile where its
//! middle falls.

use std::sync::Arc;

use ugu_core::pattern::Pattern;
use vello_cpu::color::AlphaColor;
use vello_cpu::kurbo::Affine;
use vello_cpu::peniko::{Extend, ImageQuality, ImageSampler};
use vello_cpu::{Image, ImageSource, PaintType, Pixmap};

use crate::compose::premultiplied;

/// What paints straight `color`: the colour itself, or the pattern's tile
/// of it.
pub fn paint(color: [u8; 4], pattern: Option<Pattern>) -> PaintType {
    let Some(pattern) = pattern else {
        let [r, g, b, a] = color;
        return AlphaColor::from_rgba8(r, g, b, a).into();
    };
    let [width, height] = [pattern.width, pattern.height].map(u16::from);
    let mut tile = Pixmap::new(width, height);
    let color = premultiplied(color);
    let (pixels, _) = tile.data_as_u8_slice_mut().as_chunks_mut::<4>();
    for (index, pixel) in pixels.iter_mut().enumerate() {
        let [x, y] = [index % usize::from(width), index / usize::from(width)];
        if pattern.paints(x as i32, y as i32) {
            *pixel = color;
        }
    }
    Image {
        image: ImageSource::Pixmap(Arc::new(tile)),
        sampler: ImageSampler {
            x_extend: Extend::Repeat,
            y_extend: Extend::Repeat,
            quality: ImageQuality::Low,
            alpha: 1.0,
        },
    }
    .into()
}

/// Whether a stroke or fill with `pattern` paints layer pixel `x`, `y`.
#[inline]
pub fn paints(pattern: Option<Pattern>, x: i32, y: i32) -> bool {
    pattern.is_none_or(|pattern| pattern.paints(x, y))
}

/// Clears the pixels of `pixels`, which lies at `origin` of a target that
/// `to_layer` takes to the layer's pixels, that `pattern` does not paint.
/// `to_layer` only scales and moves, so a column's tile column and a
/// row's tile row are found once each.
pub fn cut(pixels: &mut Pixmap, origin: [u16; 2], to_layer: Affine, pattern: Pattern) {
    let [x_scale, y_skew, x_skew, y_scale, x_shift, y_shift] = to_layer.as_coeffs();
    debug_assert!(
        y_skew == 0.0 && x_skew == 0.0,
        "the target is the layer scaled and moved"
    );
    let width = usize::from(pixels.width());
    let [left, top] = origin.map(f64::from);
    // As `to_layer * Point` gives it for the middle of a target pixel.
    let layer = |scale: f64, shift: f64, start: f64, at: usize| {
        (scale * (start + at as f64 + 0.5) + shift).floor() as i32
    };
    let columns: Vec<u8> = (0..width)
        .map(|x| {
            let column = layer(x_scale, x_shift, left, x).rem_euclid(i32::from(pattern.width));
            0x80 >> column
        })
        .collect();
    let (bytes, _) = pixels.data_as_u8_slice_mut().as_chunks_mut::<4>();
    for (y, row) in bytes.chunks_mut(width.max(1)).enumerate() {
        let line = layer(y_scale, y_shift, top, y).rem_euclid(i32::from(pattern.height));
        let bits = pattern.rows[line as usize];
        for (pixel, column) in row.iter_mut().zip(&columns) {
            if bits & column == 0 {
                *pixel = [0; 4];
            }
        }
    }
}
