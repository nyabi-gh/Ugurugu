// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use ugu_core::ops::Blend;
use ugu_io::psd::{PsdLayer, PsdLayerKind, PsdLayers, import_psd};

#[test]
fn sparse_4096_psd() {
    let size = [4096, 4096];
    let mut psd = PsdLayers::new(size).unwrap();
    let mut layer = PsdLayer {
        name: String::new(),
        visible: true,
        opacity: 255,
        blend: Blend::Normal,
        clipped: false,
        mask: None,
        kind: PsdLayerKind::Raster(vec![0; 4096 * 4096 * 4]),
    };
    // Full-canvas assets for these distinct layers would exceed IMAGE_PIXELS.
    let mut composite = vec![0; 4096 * 4096 * 4];
    for n in 0..66usize {
        let PsdLayerKind::Raster(rgba) = &mut layer.kind else {
            unreachable!()
        };
        let i = (n * 4096 + n) * 4;
        rgba[i..i + 4].copy_from_slice(&[n as u8, 0, 255, 255]);
        composite[i..i + 4].copy_from_slice(&rgba[i..i + 4]);
        layer.name = format!("Layer {n}");
        psd.push(&layer).unwrap();
        let PsdLayerKind::Raster(rgba) = &mut layer.kind else {
            unreachable!()
        };
        rgba[i..i + 4].fill(0);
    }
    let mut buf = vec![];
    psd.write(&composite, &mut buf).unwrap();
    let doc = import_psd(&buf).unwrap();
    assert_eq!(doc.layers.len(), 66);
    assert_eq!(doc.store.assets.len(), 66);
    for (i, layer) in doc.layers.iter().enumerate() {
        let ugu_core::document::LayerKind::Paint(p) = &layer.kind else {
            unreachable!()
        };
        let ugu_core::ops::Op::PlaceImage {
            asset, transform, ..
        } = p.ops[0]
        else {
            unreachable!()
        };
        assert_eq!(transform.apply([0., 0.]), [i as f64; 2]);
        let (size, rgba) = ugu_io::import::decode_rgba(&doc.store.assets[&asset].png).unwrap();
        assert_eq!(size, [1; 2]);
        assert_eq!(rgba, [i as u8, 0, 255, 255]);
    }
}

#[test]
fn over_limit_stack_is_rejected_before_writing_the_header() {
    let mut psd = PsdLayers::new([1, 1]).unwrap();
    let layer = PsdLayer {
        name: String::new(),
        visible: true,
        opacity: 255,
        blend: Blend::Normal,
        clipped: false,
        mask: None,
        kind: PsdLayerKind::Raster(vec![255; 4]),
    };
    for _ in 0..=ugu_core::document::limits::LAYERS {
        psd.push(&layer).unwrap();
    }
    let mut out = Vec::new();
    let err = psd.write(&[255; 4], &mut out).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(out.is_empty());
}
