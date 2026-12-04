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
use vello_cpu::kurbo::{Affine, Point};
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
pub fn cut(pixels: &mut Pixmap, origin: [u16; 2], to_layer: Affine, pattern: Pattern) {
    let width = usize::from(pixels.width());
    let [left, top] = origin.map(f64::from);
    let (bytes, _) = pixels.data_as_u8_slice_mut().as_chunks_mut::<4>();
    for (index, pixel) in bytes.iter_mut().enumerate() {
        let [x, y] = [(index % width) as f64, (index / width) as f64];
        let at = to_layer * Point::new(left + x + 0.5, top + y + 0.5);
        if !pattern.paints(at.x.floor() as i32, at.y.floor() as i32) {
            *pixel = [0; 4];
        }
    }
}
