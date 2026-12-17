// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use std::io::{Cursor, Read};

use ugu_core::document::{Document, Group, Layer, LayerId, LayerKind};
use ugu_core::ops::{
    Affine, AssetId, Blend, MaskId, Motion, MotionStyle, Op, Outline, PaintLayer, Rgba8, Sampling,
    Section, StrokeId, Wobble,
};
use ugu_core::store::{Asset, Brush, BrushEngine, Mask, Point, Stroke, TipShape};

use sha2::{Digest, Sha256};

use crate::format::*;
use crate::read::{ReadError, read};
use crate::write::{strokes_bytes, write};

const ID: [u8; 16] = [0xab; 16];

pub(crate) fn stroke(x: f32, seed: u64) -> Stroke {
    Stroke {
        pattern: None,
        points: vec![
            Point {
                x,
                y: 2.5,
                pressure: 0.25,
            },
            Point {
                x: x + 1.0,
                y: 3.0,
                pressure: 1.0,
            },
        ]
        .into(),
        color: Rgba8([10, 20, 30, 255]),
        width: 4.5,
        // Every field away from its default.
        brush: Brush {
            engine: BrushEngine::Spray,
            tip: ugu_core::store::TipShape::Square,
            opacity: 0.75,
            flow: 0.5,
            hardness: 0.5,
            spacing: 0.3,
            scatter: 1.2,
            particle_size: 0.2,
            density: 2.0,
            size_dynamics: 0.6,
            opacity_dynamics: 0.4,
            size_jitter: 0.7,
            animated_jitter: true,
            wobble_scale: 1.5,
            antialias: true,
            fade: 0.0,
            taper_start: 0.0,
            taper_end: 0.0,
        },
        seed,
    }
}

/// A document using every kind of layer, operation and stored data, plus a
/// stroke no operation refers to.
pub(crate) fn sample() -> Document {
    let mut document = Document::new([64, 48]);
    let store = &mut document.store;
    for id in 0..4 {
        let mut stroke = stroke(id as f32, u64::MAX - u64::from(id));
        // Strokes of other engines, the pixel brush's included.
        stroke.brush.engine = [
            BrushEngine::Spray,
            BrushEngine::Airbrush,
            BrushEngine::Pixel,
            BrushEngine::Spray,
        ][id as usize];
        store.strokes.insert(StrokeId(id), stroke);
    }
    store.masks.insert(
        MaskId(0),
        Mask {
            bounds: [1, 2, 10, 2],
            bits: vec![0xff, 0xc0, 0x80, 0x40].into(),
        },
    );
    let (asset, image) = crate::import::from_rgba(
        [2, 2],
        [
            [255, 0, 0, 255],
            [0, 255, 0, 128],
            [0, 0, 255, 0],
            [9, 9, 9, 9],
        ]
        .concat(),
        [2, 2],
    )
    .unwrap();
    store.assets.insert(asset, image);
    let LayerKind::Paint(base) = &mut document.layers[0].kind else {
        unreachable!()
    };
    base.ops = vec![
        Op::Paint {
            stroke: StrokeId(0),
            clip: Some(MaskId(0)),
        },
        Op::Fill {
            follow: None,
            pattern: None,
            coverage: MaskId(0),
            color: Rgba8([1, 2, 3, 4]),
            antialias: true,
            clip: None,
            behind: false,
        },
        Op::PlaceImage {
            asset,
            transform: Affine::translation(3.0, -1.5),
            sampling: Sampling::Smooth,
        },
        Op::TransformSelection {
            mask: MaskId(0),
            transform: Affine([0.5, 0.0, 1.0, 0.0, 0.5, 2.0]),
            sampling: Sampling::Nearest,
            keep_source: true,
        },
        Op::ClearSelection { mask: MaskId(0) },
        Op::Isolated(Box::new(Section {
            ops: vec![Op::Erase {
                stroke: StrokeId(1),
                clip: None,
            }],
            opacity: 0.5,
            wobble: Some(Wobble {
                image: None,
                amount: 2.0,
                motion: Motion {
                    style: MotionStyle::Stepped,
                    poses: 5,
                    classic_poses: None,
                    detail: 3,
                    linked: 0.25,
                    randomness: 0.75,
                    broken: true,
                    break_amount: 0.5,
                    break_range: 10.0,
                },
            }),
        })),
        Op::Crop {
            offset: [-2, 3],
            size: [70, 50],
        },
        Op::Resample {
            size: [64, 48],
            sampling: Sampling::Smooth,
        },
    ];
    base.initial_size = [64, 48];
    document.layers.push(Layer {
        id: LayerId(2),
        name: "그룹".to_owned(),
        visible: false,
        reference: true,
        locked: false,
        mask: None,
        kind: LayerKind::Group(Group {
            opacity: 0.25,
            blend: Blend::Overlay,
            clip_to_below: true,
            children: vec![Layer {
                id: LayerId(3),
                name: "Inner".to_owned(),
                visible: true,
                reference: false,
                locked: false,
                mask: None,
                kind: LayerKind::Paint(PaintLayer {
                    layer_color: None,
                    outline: None,
                    ops: vec![Op::Paint {
                        stroke: StrokeId(3),
                        clip: None,
                    }],
                    opacity: 0.9,
                    blend: Blend::Multiply,
                    clip_to_below: true,
                    wobble: None,
                    initial_size: [64, 48],
                    keys: Default::default(),
                }),
            }],
            cels: None,
            keys: Default::default(),
        }),
    });
    // Stroke 2 is kept for undo but used by no operation.
    assert_eq!(document.validate(), Ok(()));
    document
}

fn written(document: &Document) -> Vec<u8> {
    write(document, ID, Cursor::new(Vec::new()))
        .unwrap()
        .into_inner()
}

#[test]
fn the_active_paint_layer_reads_back_and_any_other_is_dropped() {
    let document = sample();
    let paint = document
        .layers
        .iter()
        .find(|layer| matches!(layer.kind, LayerKind::Paint(_)))
        .unwrap()
        .id;
    let with = |active: Option<LayerId>| {
        let bytes = crate::write::write_with(&document, [3; 16], active, Cursor::new(Vec::new()))
            .unwrap()
            .into_inner();
        crate::read::read_with(Cursor::new(bytes)).unwrap().2
    };
    assert_eq!(with(Some(paint)), Some(paint));
    assert_eq!(with(None), None);
    assert_eq!(with(Some(LayerId(999))), None);
    let group = document
        .layers
        .iter()
        .find(|layer| matches!(layer.kind, LayerKind::Group(_)))
        .unwrap()
        .id;
    assert_eq!(with(Some(group)), None);
    // Without it the bytes are as before.
    assert_eq!(
        crate::write::write_with(&document, [3; 16], None, Cursor::new(Vec::new()))
            .unwrap()
            .into_inner(),
        crate::write::write(&document, [3; 16], Cursor::new(Vec::new()))
            .unwrap()
            .into_inner()
    );
}

#[test]
fn pixel_mode_reads_back_and_is_left_out_when_off() {
    let off = sample();
    let on = Document {
        pixel: true,
        ..sample()
    };
    let (read, _) = read_bytes(written(&on)).unwrap();
    assert!(read.pixel);
    let document = entries(&written(&off))
        .into_iter()
        .find(|(name, _)| name == DOCUMENT)
        .unwrap()
        .1;
    assert!(!String::from_utf8(document).unwrap().contains("pixel"));
    assert!(!read_bytes(written(&off)).unwrap().0.pixel);
}

#[test]
fn classic_speed_is_optional_and_round_trips() {
    let mut doc = sample_as_saved();
    assert!(manifest_of(&written(&doc)).ends_with(r#""required":[]}"#));
    doc.wobble.motion.classic_poses = Some(3);
    let bytes = written(&doc);
    assert!(manifest_of(&bytes).ends_with(r#""required":["classic-poses"]}"#));
    assert_eq!(read_bytes(bytes).unwrap().0, doc);
}

#[test]
fn image_wobble_in_a_mask_section_is_declared() {
    let mut doc = sample_as_saved();
    let mut mask = ugu_core::document::LayerMask::reveal_all(doc.canvas);
    let mut w = Wobble::classic(1.);
    w.image = Some(Default::default());
    mask.ops.push(Op::Isolated(Box::new(Section {
        ops: vec![],
        opacity: 1.,
        wobble: Some(w),
    })));
    doc.layers[0].mask = Some(mask);
    doc.validate().unwrap();
    let bytes = written(&doc);
    assert!(manifest_of(&bytes).contains("image-wobble"));
    assert_eq!(read_bytes(bytes).unwrap().0, doc);
}

#[test]
fn a_merged_layer_keeps_image_wobble() {
    let mut doc = sample_as_saved();
    let LayerKind::Paint(base) = &mut doc.layers[0].kind else {
        unreachable!()
    };
    let section = base
        .ops
        .iter_mut()
        .find_map(|op| match op {
            Op::Isolated(section) => Some(section),
            _ => None,
        })
        .unwrap();
    section.wobble.as_mut().unwrap().image = Some(Default::default());
    let bytes = written(&doc);
    assert!(manifest_of(&bytes).contains("image-wobble"));
    assert_eq!(read_bytes(bytes).unwrap().0, doc);
}

#[test]
fn a_merged_layer_keeps_its_classic_speed() {
    let mut doc = sample_as_saved();
    let LayerKind::Paint(base) = &mut doc.layers[0].kind else {
        unreachable!()
    };
    let section = base
        .ops
        .iter_mut()
        .find_map(|op| match op {
            Op::Isolated(section) => Some(section),
            _ => None,
        })
        .unwrap();
    section.wobble.as_mut().unwrap().motion.classic_poses = Some(2);
    let bytes = written(&doc);
    assert!(manifest_of(&bytes).ends_with(r#""required":["classic-poses"]}"#));
    assert_eq!(read_bytes(bytes).unwrap().0, doc);
}

#[test]
fn a_lock_reads_back_and_is_left_out_when_unlocked() {
    let unlocked = sample();
    let mut locked = sample_as_saved();
    let LayerKind::Group(group) = &mut locked.layers[1].kind else {
        panic!("the second layer is the group");
    };
    group.children[0].locked = true;
    let bytes = written(&locked);
    // A lock inside a group names it too.
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["layer-lock"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    let (read, _) = read_bytes(bytes).unwrap();
    assert_eq!(read, locked);
    assert!(manifest_of(&written(&unlocked)).ends_with(r#""required":[]}"#));
    let document = entries(&written(&unlocked))
        .into_iter()
        .find(|(name, _)| name == DOCUMENT)
        .unwrap()
        .1;
    assert!(!String::from_utf8(document).unwrap().contains("locked"));
}

fn filter_layer(id: u32, effect: ugu_core::filter::Effect) -> Layer {
    Layer {
        id: LayerId(id),
        name: format!("Filter {id}"),
        visible: true,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Filter(ugu_core::document::FilterLayer {
            opacity: 0.5,
            blend: Blend::Multiply,
            clip_to_below: false,
            keys: Default::default(),
            effect,
        }),
    }
}

#[test]
fn filter_layers_read_back_and_name_their_feature() {
    use ugu_core::filter::{Dither, Effect, Gradient, Quantize, Screentone, Stop, ToneShape, UNIT};
    let map = Effect::GradientMap {
        gradient: Gradient {
            stops: vec![
                Stop {
                    at: 0,
                    color: Rgba8([0, 0, 64, 255]),
                },
                Stop {
                    at: UNIT / 3,
                    color: Rgba8([200, 10, 10, 128]),
                },
                Stop {
                    at: UNIT,
                    color: Rgba8([255, 255, 200, 255]),
                },
            ],
        },
        quantize: Quantize::PerSegment(3),
        dither: Dither::Crosshatch,
    };
    let tone = Effect::Screentone(Screentone {
        shape: ToneShape::Cross,
        size: 12,
        angle: -30,
        ink: Rgba8([0, 0, 0, 255]),
        paper: None,
    });
    let mut document = sample_as_saved();
    document.layers.push(filter_layer(90, map));
    let LayerKind::Group(group) = &mut document.layers[1].kind else {
        panic!("the second layer is the group");
    };
    group.children.push(filter_layer(91, tone));
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["filter-layer"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert_eq!(read_bytes(bytes).unwrap().0, document);
    // Settings outside the limits are refused.
    let LayerKind::Filter(filter) = &mut document.layers.last_mut().unwrap().kind else {
        unreachable!();
    };
    let Effect::GradientMap { quantize, .. } = &mut filter.effect else {
        unreachable!();
    };
    *quantize = Quantize::Overall(65);
    assert!(matches!(
        read_bytes(written(&document)),
        Err(ReadError::Invalid(
            ugu_core::document::DocumentError::Filter(LayerId(90))
        ))
    ));
}

#[test]
fn gradients_read_back_and_name_their_feature() {
    use ugu_core::filter::{Dither, Gradient, Quantize, Stop, UNIT};
    use ugu_core::gradient::{GradientFill, Shape, Spread};
    let fill = |shape, quantize, spread| GradientFill {
        gradient: Gradient {
            stops: vec![
                Stop {
                    at: 0,
                    color: Rgba8([0, 0, 64, 255]),
                },
                Stop {
                    at: UNIT / 4,
                    color: Rgba8([200, 10, 10, 0]),
                },
                Stop {
                    at: UNIT,
                    color: Rgba8([255, 255, 200, 255]),
                },
            ],
        },
        shape,
        from: [-300, 5 * 256 + 17],
        to: [40 * 256, -1],
        quantize,
        spread,
    };
    let mut document = sample_as_saved();
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        panic!("the first layer paints");
    };
    let gradients = [
        (
            Shape::Linear,
            Quantize::Smooth,
            Spread::Ordered(Dither::None),
        ),
        (Shape::Radial, Quantize::Overall(5), Spread::FloydSteinberg),
        (Shape::Linear, Quantize::PerSegment(3), Spread::Atkinson),
        (
            Shape::Radial,
            Quantize::Overall(64),
            Spread::Ordered(Dither::Halftone),
        ),
    ];
    for (index, (shape, quantize, spread)) in gradients.into_iter().enumerate() {
        paint.ops.push(Op::Gradient {
            fill: Box::new(fill(shape, quantize, spread)),
            clip: (index % 2 == 1).then_some(MaskId(0)),
        });
    }
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["gradient-op"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert_eq!(read_bytes(bytes).unwrap().0, document);
    let mut masked = document.clone();
    let LayerKind::Paint(p) = &mut masked.layers[0].kind else {
        unreachable!()
    };
    let mut mask = ugu_core::document::LayerMask::hide_all(masked.canvas);
    mask.ops = p.ops.split_off(p.ops.len() - 4);
    mask.ops.push(Op::Fill {
        follow: None,
        coverage: MaskId(0),
        clip: None,
        behind: true,
        antialias: false,
        color: Rgba8([255; 4]),
        pattern: Some(ugu_core::pattern::PATTERNS[2].pattern),
    });
    masked.layers[0].mask = Some(mask);
    let bytes = written(&masked);
    for feature in ["gradient-op", "fill-behind", "pattern"] {
        assert!(manifest_of(&bytes).contains(feature));
    }
    assert_eq!(read_bytes(bytes).unwrap().0, masked);
    // A gradient with its ends at one place is refused.
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        unreachable!();
    };
    let Some(Op::Gradient { fill, .. }) = paint.ops.last_mut() else {
        unreachable!();
    };
    fill.to = fill.from;
    let id = document.layers[0].id;
    assert!(matches!(
        read_bytes(written(&document)),
        Err(ReadError::Invalid(
            ugu_core::document::DocumentError::Gradient(layer)
        )) if layer == id
    ));
}

#[test]
fn the_same_document_writes_the_same_bytes() {
    let document = sample();
    assert_eq!(written(&document), written(&document.clone()));
}

#[test]
fn entries_come_in_a_fixed_order_with_only_used_data() {
    let bytes = written(&sample());
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let names: Vec<_> = (0..archive.len())
        .map(|index| {
            archive
                .by_index(index)
                .unwrap()
                .name()
                .unwrap()
                .into_owned()
        })
        .collect();
    let image = sample_image_entry();
    assert_eq!(names, [MANIFEST, DOCUMENT, STROKES, MASKS, image.as_str()]);
    assert_eq!(
        archive.by_name(&image).unwrap().compression(),
        zip::CompressionMethod::Stored
    );
    assert_eq!(
        archive.by_name(DOCUMENT).unwrap().compression(),
        zip::CompressionMethod::Deflated
    );

    let mut manifest = String::new();
    archive
        .by_name(MANIFEST)
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    assert_eq!(
        manifest,
        r#"{"format":"ugurugu-document","schema":1,"render_revision":1,"document_id":"abababababababababababababababab","required":[]}"#
    );
    let mut document = String::new();
    archive
        .by_name(DOCUMENT)
        .unwrap()
        .read_to_string(&mut document)
        .unwrap();
    assert!(
        document.contains(r#""seed":"ffffffffffffffff""#),
        "{document}"
    );
    assert!(
        !document.contains(r#""id":2,"color""#),
        "unused stroke 2 was written"
    );
}

#[test]
fn stroke_points_have_an_explicit_little_endian_layout() {
    let points = [Point {
        x: 1.0,
        y: -2.0,
        pressure: 0.5,
    }];
    assert_eq!(
        strokes_bytes([(StrokeId(7), &points[..])].into_iter()),
        [
            b'U', b'G', b'S', 0, // magic
            1, 0, // version
            0, 0, // flags
            1, 0, 0, 0, // stroke count
            7, 0, 0, 0, // id
            1, 0, 0, 0, // point count
            0x00, 0x00, 0x80, 0x3f, // 1.0
            0x00, 0x00, 0x00, 0xc0, // -2.0
            0x00, 0x00, 0x00, 0x3f, // 0.5
        ]
    );
}

/// The sample as it reads back: stroke 2, which nothing used, is not saved.
fn sample_as_saved() -> Document {
    let mut document = sample();
    document.store.strokes.remove(&StrokeId(2));
    document
}

fn entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).unwrap();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            (entry.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn archive(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zip.start_file(name.as_str(), options).unwrap();
        std::io::Write::write_all(&mut zip, data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The sample with one entry changed by `edit`.
fn sample_image_entry() -> String {
    let id = *sample().store.assets.keys().next().unwrap();
    image_entry(&hex(&id.0))
}

fn with_entry(name: &str, edit: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut all = entries(&written(&sample()));
    let entry = all.iter_mut().find(|(entry, _)| entry == name).unwrap();
    edit(&mut entry.1);
    archive(&all)
}

fn with_json(name: &str, from: &str, to: &str) -> Vec<u8> {
    with_entry(name, |data| {
        let text = String::from_utf8(data.clone()).unwrap();
        assert!(text.contains(from), "{from} not in {text}");
        *data = text.replacen(from, to, 1).into_bytes();
    })
}

fn read_bytes(bytes: Vec<u8>) -> Result<(Document, [u8; 16]), ReadError> {
    read(Cursor::new(bytes))
}

#[test]
fn a_written_document_reads_back_the_same() {
    let (document, id) = read_bytes(written(&sample())).unwrap();
    assert_eq!(id, ID);
    assert_eq!(document, sample_as_saved());
    // And writing it again gives the same file.
    assert_eq!(written(&document), written(&sample()));
}

#[test]
fn files_that_are_not_documents_are_refused() {
    assert!(matches!(
        read_bytes(b"not a zip".to_vec()),
        Err(ReadError::NotAnArchive(_))
    ));
    let bytes = written(&sample());
    assert!(read_bytes(bytes[..bytes.len() / 2].to_vec()).is_err());
    let other = with_json(MANIFEST, "ugurugu-document", "something-else");
    assert!(matches!(read_bytes(other), Err(ReadError::Corrupt(_))));
}

#[test]
fn files_from_a_newer_version_are_refused_as_newer() {
    for (from, to) in [
        (r#""schema":1"#, r#""schema":2"#),
        (r#""render_revision":1"#, r#""render_revision":2"#),
        (r#""required":[]"#, r#""required":["layers-v2"]"#),
    ] {
        assert!(
            matches!(
                read_bytes(with_json(MANIFEST, from, to)),
                Err(ReadError::Newer(_))
            ),
            "{to}"
        );
    }
}

#[test]
fn missing_extra_and_unknown_entries_are_refused() {
    let mut all = entries(&written(&sample()));
    all.retain(|(name, _)| name != STROKES);
    assert!(matches!(
        read_bytes(archive(&all)),
        Err(ReadError::Corrupt(_))
    ));
    let mut all = entries(&written(&sample()));
    all.push(("strokes/9.bin".to_owned(), Vec::new()));
    assert!(matches!(
        read_bytes(archive(&all)),
        Err(ReadError::Corrupt(_))
    ));
    // A stroke whose points are stored under another id.
    let renamed = with_json(DOCUMENT, r#""id":3,"color""#, r#""id":4,"color""#);
    assert!(matches!(read_bytes(renamed), Err(ReadError::Corrupt(_))));
    let mut all = entries(&written(&sample()));
    all.push(("strokes/9.bin".to_owned(), Vec::new()));
    assert!(matches!(
        read_bytes(archive(&all)),
        Err(ReadError::Corrupt(_))
    ));
    let mut all = entries(&written(&sample()));
    all.push(("../evil.txt".to_owned(), Vec::new()));
    assert!(matches!(
        read_bytes(archive(&all)),
        Err(ReadError::Corrupt(_))
    ));
}

/// `bytes` with each `from` that `pick` keeps, counted from 0, made
/// `to`; the two are the same length, so every offset still holds.
fn renamed(bytes: &[u8], from: &str, to: &str, pick: impl Fn(usize) -> bool) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut bytes = bytes.to_vec();
    let at: Vec<_> = bytes
        .windows(from.len())
        .enumerate()
        .filter(|(_, window)| *window == from.as_bytes())
        .map(|(at, _)| at)
        .collect();
    assert!(!at.is_empty(), "{from} not found");
    for (count, at) in at.into_iter().enumerate() {
        if pick(count) {
            bytes[at..at + to.len()].copy_from_slice(to.as_bytes());
        }
    }
    bytes
}

#[test]
fn an_entry_named_twice_is_refused() {
    let mut all = entries(&written(&sample()));
    let (_, manifest) = all.iter().find(|(name, _)| name == MANIFEST).unwrap();
    let other = String::from_utf8(manifest.clone())
        .unwrap()
        .replace(&hex(&ID), &hex(&[0xcd; 16]))
        .into_bytes();
    all.push(("manifest.jsoX".to_owned(), other));
    let twice = renamed(&archive(&all), "manifest.jsoX", MANIFEST, |_| true);
    let read = read_bytes(twice);
    assert!(
        matches!(read, Err(ReadError::Corrupt(_))),
        "{:?}",
        read.map(|(_, id)| hex(&id))
    );
}

#[test]
fn an_entry_whose_local_header_names_another_is_refused() {
    // The local header comes first, so a reader that walks the file
    // sees an unknown entry where the directory lists the manifest.
    let cloaked = renamed(&written(&sample()), MANIFEST, "manifest.jsoX", |count| {
        count == 0
    });
    let read = read_bytes(cloaked);
    assert!(
        matches!(read, Err(ReadError::Corrupt(_))),
        "{:?}",
        read.map(|(_, id)| hex(&id))
    );
}

#[test]
fn broken_binary_entries_are_refused() {
    // One point too few for its count.
    let short = with_entry(STROKES, |data| data.truncate(data.len() - 12));
    assert!(matches!(read_bytes(short), Err(ReadError::Corrupt(_))));
    // A point that is not a number.
    // The first point of the first stroke, after the header, id and count.
    let nan = with_entry(STROKES, |data| {
        data[20..24].copy_from_slice(&f32::NAN.to_le_bytes())
    });
    assert!(matches!(read_bytes(nan), Err(ReadError::Invalid(_))));
    // Mask bounds that do not match the bits that follow.
    // The width of the first mask, after the header, id, left and top.
    let mask = with_entry(MASKS, |data| {
        data[24..28].copy_from_slice(&5i32.to_le_bytes())
    });
    assert!(matches!(read_bytes(mask), Err(ReadError::Corrupt(_))));
    // An image whose bytes no longer match its name.
    let image = with_entry(&sample_image_entry(), |data| data[4] ^= 1);
    assert!(matches!(read_bytes(image), Err(ReadError::Corrupt(_))));
}

#[test]
fn masks_outside_the_largest_canvas_are_refused_before_their_bits_are_used() {
    // The left of the first mask, after the header and id.
    for left in [-1, 4096, i32::MAX - 3] {
        let bytes = with_entry(MASKS, |data| {
            data[16..20].copy_from_slice(&left.to_le_bytes())
        });
        assert!(
            matches!(read_bytes(bytes), Err(ReadError::Corrupt(_))),
            "{left}"
        );
    }
}

#[test]
fn an_image_too_large_to_hold_is_refused_before_it_is_decoded() {
    let id = sample_image_entry();
    let id = id.trim_start_matches("images/").trim_end_matches(".png");
    let from = format!(r#""id":"{id}","size":[2,2]"#);
    let to = format!(r#""id":"{id}","size":[65536,65536]"#);
    let bytes = with_json(DOCUMENT, &from, &to);
    let result = read_bytes(bytes);
    assert!(
        matches!(&result, Err(ReadError::Corrupt(reason)) if reason.contains("invalid size")),
        "{result:?}"
    );
}

#[test]
fn an_image_that_matches_its_name_but_does_not_draw_is_refused() {
    let with_image = |png: Vec<u8>, size: [u32; 2]| {
        let mut document = sample();
        document.store.assets.clear();
        let id = AssetId(Sha256::digest(&png).into());
        document.store.assets.insert(
            id,
            Asset {
                size,
                png: png.into(),
            },
        );
        let LayerKind::Paint(base) = &mut document.layers[0].kind else {
            unreachable!()
        };
        for op in &mut base.ops {
            if let Op::PlaceImage { asset, .. } = op {
                *asset = id;
            }
        }
        read_bytes(written(&document))
    };
    let real = sample().store.assets.into_values().next().unwrap();
    assert!(with_image(real.png.to_vec(), [2, 2]).is_ok());
    // Bytes that are no PNG, under the name of their own hash.
    let broken = with_image(vec![0x89, b'P', b'N', b'G', 1, 2, 3], [2, 2]);
    assert!(matches!(broken, Err(ReadError::Corrupt(_))), "{broken:?}");
    // A real 2×2 image recorded as 4×4.
    let sized = with_image(real.png.to_vec(), [4, 4]);
    assert!(matches!(sized, Err(ReadError::Corrupt(_))), "{sized:?}");
    // Cut short after its header.
    let short = with_image(real.png[..real.png.len() - 20].to_vec(), [2, 2]);
    assert!(matches!(short, Err(ReadError::Corrupt(_))), "{short:?}");
}

#[test]
fn unexpected_json_is_refused() {
    let unknown = with_json(DOCUMENT, r#""frames":30"#, r#""frames":30,"extra":1"#);
    assert!(matches!(read_bytes(unknown), Err(ReadError::Corrupt(_))));
    let both = with_json(
        DOCUMENT,
        r#""reference":false,"paint":{"#,
        r#""reference":false,"group":{"opacity":1.0,"blend":"normal","clip_to_below":false,"children":[]},"paint":{"#,
    );
    assert!(matches!(read_bytes(both), Err(ReadError::Corrupt(_))));
    let invalid = with_json(DOCUMENT, r#""frames":30"#, r#""frames":999"#);
    assert!(matches!(read_bytes(invalid), Err(ReadError::Invalid(_))));
}

#[test]
fn masks_that_fill_the_store_read_back() {
    let edge = *ugu_core::document::limits::CANVAS_EDGE.end();
    let mut document = Document::new([edge, edge]);
    let bits = edge as usize * Mask::row_bytes(edge as i32);
    let count = ugu_core::store::limits::BYTES as usize / bits;
    let LayerKind::Paint(base) = &mut document.layers[0].kind else {
        unreachable!()
    };
    for id in 0..count as u32 {
        document.store.masks.insert(
            MaskId(id),
            Mask {
                bounds: [0, 0, edge as i32, edge as i32],
                bits: vec![0; bits].into(),
            },
        );
        base.ops.push(Op::Fill {
            follow: None,
            pattern: None,
            coverage: MaskId(id),
            color: Rgba8([1, 2, 3, 4]),
            antialias: false,
            clip: None,
            behind: false,
        });
    }
    assert_eq!(document.store.bytes(), ugu_core::store::limits::BYTES);
    assert_eq!(document.validate(), Ok(()));
    let (read, _) = read_bytes(written(&document)).unwrap();
    assert_eq!(read.store.bytes(), ugu_core::store::limits::BYTES);
}

#[test]
fn an_entry_that_inflates_past_its_limit_is_refused() {
    // A few kilobytes that inflate to more than the manifest limit.
    let bomb = with_entry(MANIFEST, |data| {
        data.resize(crate::read::limits::MANIFEST_BYTES as usize * 4, b' ');
    });
    assert!(bomb.len() < 64 * 1024);
    assert!(matches!(read_bytes(bomb), Err(ReadError::TooLarge(_))));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

    /// Damaged files never crash the reader, and whatever it accepts is
    /// a valid document.
    #[test]
    fn damaged_files_are_refused_or_valid(flips in proptest::collection::vec((0usize..1_000_000, 1u8..=255), 1..8), cut in 0usize..1_000_000) {
        let mut bytes = written(&sample());
        for (at, mask) in flips {
            let at = at % bytes.len();
            bytes[at] ^= mask;
        }
        let keep = bytes.len() - cut % (bytes.len() / 4 + 1);
        bytes.truncate(keep);
        if let Ok((document, _)) = read_bytes(bytes) {
            proptest::prop_assert_eq!(document.validate(), Ok(()));
        }
    }
}

#[test]
fn files_of_earlier_versions_are_recognised() {
    use crate::read::Legacy;
    // How a 2.2.13 .ugu begins.
    let old_ugu = b"{\r\n    \"schemaVersion\": 1,\r\n    \"algorithmVersion\": 1,".to_vec();
    assert!(matches!(
        read_bytes(old_ugu),
        Err(ReadError::Legacy(Legacy::Json))
    ));
    let bom = b"\xef\xbb\xbf  {\"name\": \"preset\"}".to_vec();
    assert!(matches!(
        read_bytes(bom),
        Err(ReadError::Legacy(Legacy::Json))
    ));
    let mut wawa = b"\x04WAWA".to_vec();
    wawa.extend_from_slice(&10i32.to_le_bytes());
    assert!(matches!(
        read_bytes(wawa),
        Err(ReadError::Legacy(Legacy::Wawa))
    ));
    assert!(matches!(
        read_bytes(b"GIF89a".to_vec()),
        Err(ReadError::NotAnArchive(_))
    ));
}

/// The sample with keys on its first paint layer, which is also put in an
/// animation folder with an empty frame.
fn animated() -> Document {
    use ugu_core::keys::{Ease, Key, Pose};
    let mut document = sample();
    let paint = document
        .layers
        .iter()
        .find(|layer| matches!(layer.kind, LayerKind::Paint(_)))
        .unwrap()
        .id;
    let (folder, changes) =
        ugu_core::command::make_animation_folder(&document, paint, "Walk".to_owned()).unwrap();
    ugu_core::edit::commit(&mut document, changes).unwrap();
    let changes = ugu_core::command::update_layer(&document, folder, |layer| {
        if let LayerKind::Group(group) = &mut layer.kind {
            ugu_core::keys::expose(group.cels.as_mut().unwrap(), 7, None);
        }
        layer.keys_mut().pivot = [0.5, 1e-3];
        layer.keys_mut().set(Key {
            frame: 4,
            pose: Pose {
                offset: [-3.25, 0.1],
                rotation: 33.3,
                scale: 0.75,
                flip: true,
                opacity: 1.0,
            },
            ease: Ease::Smooth,
        });
    })
    .unwrap();
    ugu_core::edit::commit(&mut document, changes).unwrap();
    let changes = ugu_core::command::update_layer(&document, paint, |layer| {
        for (frame, ease) in [(0, Ease::Linear), (9, Ease::Hold)] {
            layer.keys_mut().set(Key {
                frame,
                pose: Pose {
                    offset: [f64::from(frame), 0.0],
                    ..Pose::REST
                },
                ease,
            });
        }
    })
    .unwrap();
    ugu_core::edit::commit(&mut document, changes).unwrap();
    assert_eq!(document.validate(), Ok(()));
    document
}

fn manifest_of(bytes: &[u8]) -> String {
    let manifest = entries(bytes)
        .into_iter()
        .find(|(name, _)| name == MANIFEST)
        .unwrap()
        .1;
    String::from_utf8(manifest).unwrap()
}

#[test]
fn earlier_free_transform_quads_survive_roundtrip() {
    let mut doc = Document::new([8, 8]);
    doc.store.masks.insert(
        MaskId(0),
        ugu_core::selection::Selection::all(doc.canvas)
            .unwrap()
            .mask()
            .clone(),
    );
    let LayerKind::Paint(paint) = &mut doc.layers[0].kind else {
        unreachable!()
    };
    for corners in [
        [[0., 0.], [8., 0.], [1., 1.], [0., 8.]],
        [[0., 0.], [8., 8.], [8., 0.], [0., 8.]],
    ] {
        paint.ops.push(Op::FreeTransform {
            mask: MaskId(0),
            corners,
            sampling: Sampling::Smooth,
            keep_source: false,
        });
    }
    assert_eq!(read_bytes(written(&doc)).unwrap().0, doc);
}

#[test]
fn serialized_blend_free_transform_and_orientation_match_the_format_reference() {
    use ugu_core::ops::{BlendBrushMode, Orientation};
    let mut doc = Document::new([16, 16]);
    doc.store.strokes.insert(StrokeId(0), stroke(1., 1));
    doc.store.masks.insert(
        MaskId(0),
        ugu_core::selection::Selection::all(doc.canvas)
            .unwrap()
            .mask()
            .clone(),
    );
    let LayerKind::Paint(paint) = &mut doc.layers[0].kind else {
        unreachable!()
    };
    paint.blend = Blend::Add;
    paint.ops = vec![
        Op::Blend {
            stroke: StrokeId(0),
            clip: None,
            mode: BlendBrushMode::Mix,
            strength: 1.,
            stretch: 0.5,
        },
        Op::FreeTransform {
            mask: MaskId(0),
            corners: [[2., 0.], [16., 2.], [15., 15.], [0., 16.]],
            sampling: Sampling::Smooth,
            keep_source: false,
        },
        Op::OrientCanvas(Orientation::RotateCw90),
        Op::OrientCanvas(Orientation::RotateCcw90),
        Op::OrientCanvas(Orientation::Rotate180),
        Op::OrientCanvas(Orientation::FlipHorizontal),
        Op::OrientCanvas(Orientation::FlipVertical),
        Op::TransformSelection {
            mask: MaskId(0),
            transform: Affine::translation(1., 0.),
            sampling: Sampling::Nearest,
            keep_source: true,
        },
    ];
    let bytes = written(&doc);
    let required: serde_json::Value = serde_json::from_str(&manifest_of(&bytes)).unwrap();
    for feature in [
        "extended-blend",
        "blend-stroke",
        "free-transform",
        "orient-canvas",
    ] {
        assert!(
            required["required"]
                .as_array()
                .unwrap()
                .iter()
                .any(|id| id == feature),
            "{feature}"
        );
    }
    let json: serde_json::Value = serde_json::from_slice(
        &entries(&bytes)
            .into_iter()
            .find(|(name, _)| name == DOCUMENT)
            .unwrap()
            .1,
    )
    .unwrap();
    let ops = &json["layers"][0]["paint"]["ops"];
    assert_eq!(ops[0]["op"], "blend");
    assert_eq!(ops[1]["op"], "free_transform");
    assert_eq!(ops[1]["corners"].as_array().unwrap().len(), 4);
    for (op, name) in ops.as_array().unwrap()[2..7].iter().zip([
        "rotate_cw90",
        "rotate_ccw90",
        "rotate180",
        "flip_horizontal",
        "flip_vertical",
    ]) {
        assert_eq!(op["op"], "orient_canvas");
        assert_eq!(op["orientation"], name);
    }
    assert_eq!(ops[7]["op"], "transform_selection");
    assert!(ops[7].get("transform").is_some());
    assert!(ops[7].get("corners").is_none());
    assert_eq!(read_bytes(bytes).unwrap().0, doc);
}

#[test]
fn keys_and_exposures_read_back_and_are_named_as_required() {
    let document = animated();
    let bytes = written(&document);
    let (read, _) = read_bytes(bytes.clone()).unwrap();
    assert!(read.layers == document.layers, "layers differ");
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["keys","cels"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    // Without them, nothing about them is written.
    let plain = written(&sample());
    assert!(manifest_of(&plain).ends_with(r#""required":[]}"#));
    let json = entries(&plain)
        .into_iter()
        .find(|(name, _)| name == DOCUMENT)
        .unwrap()
        .1;
    let json = String::from_utf8(json).unwrap();
    assert!(!json.contains("keys") && !json.contains("cels"), "{json}");
}

#[test]
fn keys_alone_require_only_keys_and_unknown_features_stay_refused() {
    let mut document = sample();
    document.layers[0].keys_mut().set(ugu_core::keys::Key {
        frame: 1,
        pose: ugu_core::keys::Pose::REST,
        ease: ugu_core::keys::Ease::Linear,
    });
    let bytes = written(&document);
    assert!(manifest_of(&bytes).ends_with(r#""required":["keys"]}"#));
    assert!(read_bytes(bytes).unwrap().0.layers == document.layers);
    let unknown = with_json(
        MANIFEST,
        r#""required":[]"#,
        r#""required":["keys","rigs"]"#,
    );
    assert!(matches!(read_bytes(unknown), Err(ReadError::Newer(_))));
}

#[test]
fn a_key_that_fades_reads_back_and_is_named_as_required() {
    let mut document = sample();
    document.layers[0].keys_mut().set(ugu_core::keys::Key {
        frame: 1,
        pose: ugu_core::keys::Pose {
            opacity: 0.25,
            ..ugu_core::keys::Pose::REST
        },
        ease: ugu_core::keys::Ease::Linear,
    });
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["keys","key-opacity"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert!(read_bytes(bytes).unwrap().0.layers == document.layers);
}

#[test]
fn alpha_lock_survives_unlock_and_round_trip() {
    let mut doc = sample_as_saved();
    assert!(!manifest_of(&written(&doc)).contains("alpha-lock"));
    for enabled in [true, false] {
        let LayerKind::Paint(layer) = &mut doc.layers[0].kind else {
            unreachable!()
        };
        layer.ops.push(Op::AlphaLock(enabled));
        let bytes = written(&doc);
        assert!(manifest_of(&bytes).contains("alpha-lock"));
        let loaded = read_bytes(bytes).unwrap().0;
        assert_eq!(loaded, doc);
        assert_eq!(loaded.alpha_locked(loaded.layers[0].id), enabled);
    }
}

#[test]
fn moving_fills_keep_their_reference_mode_and_old_fills_stay_fixed() {
    use ugu_core::ops::FillMotion::*;
    for mode in [
        None,
        Some(Outline),
        Some(Current),
        Some(Visible),
        Some(Marked),
        Some(Ranges {
            marked: false,
            ink: [ugu_core::ops::InkRange {
                layer: None,
                start: 0,
                end: 1,
                last_seed: u64::MAX,
            }]
            .into(),
        }),
        Some(Sources {
            marked: true,
            seeds: [1, u64::MAX].into(),
        }),
    ] {
        let mut doc = sample_as_saved();
        let LayerKind::Paint(base) = &mut doc.layers[0].kind else {
            unreachable!()
        };
        for op in &mut base.ops {
            if let Op::Fill { follow, .. } = op {
                *follow = mode.clone();
            }
        }
        let bytes = written(&doc);
        assert_eq!(manifest_of(&bytes).contains("moving-fill"), mode.is_some());
        assert_eq!(read_bytes(bytes).unwrap().0, doc);
    }
}

#[test]
fn a_fill_behind_the_lines_reads_back_and_is_named_as_required() {
    let mut document = sample();
    assert!(!manifest_of(&written(&document)).contains("fill-behind"));
    let LayerKind::Paint(base) = &mut document.layers[0].kind else {
        unreachable!()
    };
    for op in &mut base.ops {
        if let Op::Fill { behind, .. } = op {
            *behind = true;
        }
    }
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["fill-behind"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert!(read_bytes(bytes).unwrap().0.layers == document.layers);
}

/// A ZIP that is only a central directory of `entries` empty entries, with
/// ZIP64's end records saying there are `declared`.
fn central_directory_only(entries: u64, declared: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    for index in 0..entries {
        let name = format!("{index:08}");
        bytes.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        bytes.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(&(name.len() as u16).to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        bytes.extend_from_slice(name.as_bytes());
    }
    let size = bytes.len() as u64;
    bytes.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
    bytes.extend_from_slice(&44u64.to_le_bytes());
    bytes.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend_from_slice(&declared.to_le_bytes());
    bytes.extend_from_slice(&declared.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&0u64.to_le_bytes());
    bytes.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff]);
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// Changes a few bytes of `data`, or cuts it short, as `next` picks.
fn mutated(data: &[u8], next: &mut impl FnMut() -> u64) -> Vec<u8> {
    let mut data = data.to_vec();
    if data.is_empty() {
        return data;
    }
    match next() % 4 {
        0 => data.truncate((next() % data.len() as u64) as usize),
        1 => {
            let at = (next() % data.len() as u64) as usize;
            let digits = b"0123456789-.e9";
            data[at] = digits[(next() % digits.len() as u64) as usize];
        }
        _ => {
            for _ in 0..1 + next() % 8 {
                let at = (next() % data.len() as u64) as usize;
                data[at] = next() as u8;
            }
        }
    }
    data
}

/// Damaged files of every kind are refused, never panic and never take
/// long: the archive's bytes changed, and each entry's content changed and
/// packed again so that it reaches the parsers.
#[test]
fn damaged_documents_are_refused_without_panicking() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let rounds = if cfg!(debug_assertions) { 300 } else { 3000 };
    for document in [sample(), animated()] {
        let bytes = written(&document);
        let parts = entries(&bytes);
        for round in 0..rounds {
            let damaged = if round % 2 == 0 {
                mutated(&bytes, &mut next)
            } else {
                let mut parts = parts.clone();
                let index = (next() % parts.len() as u64) as usize;
                parts[index].1 = mutated(&parts[index].1, &mut next);
                archive(&parts)
            };
            let started = std::time::Instant::now();
            let read = std::panic::catch_unwind(|| read_bytes(damaged.clone()));
            assert!(read.is_ok(), "round {round} panicked");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "round {round} took {:?}",
                started.elapsed()
            );
        }
    }
}

/// As above, for the 2.2.13 projects that are imported.
#[test]
fn damaged_2_x_projects_are_refused_without_panicking() {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let rounds = if cfg!(debug_assertions) { 100 } else { 1000 };
    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/ugu13");
    for name in ["edit.ugu", "fill.ugu", "motion.ugu"] {
        let bytes = std::fs::read(folder.join(name)).unwrap();
        assert!(crate::legacy::read(bytes.as_slice()).is_ok(), "{name}");
        for round in 0..rounds {
            let damaged = mutated(&bytes, &mut next);
            let started = std::time::Instant::now();
            let read = std::panic::catch_unwind(|| crate::legacy::read(damaged.as_slice()).is_ok());
            assert!(read.is_ok(), "{name} round {round} panicked");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(2),
                "{name} round {round} took {:?}",
                started.elapsed()
            );
        }
    }
}

#[test]
fn too_many_entries_are_refused_before_the_directory_is_read() {
    // Said, not there: refused on what the end says, before the
    // directory is read.
    let over = crate::read::limits::ENTRIES as u64 + 1;
    let refused = read_bytes(central_directory_only(1, over));
    assert!(
        matches!(&refused, Err(ReadError::TooLarge(why)) if why == &format!("{over} entries")),
        "{refused:?}"
    );
    // A real document still reads.
    assert!(read_bytes(written(&sample())).is_ok());
}

#[test]
fn a_false_end_after_the_real_one_does_not_hide_its_count() {
    // The ZIP reader passes over an end whose directory is not there and
    // reads the one before it.
    let over = crate::read::limits::ENTRIES as u64 + 1;
    let mut bytes = central_directory_only(1, over);
    bytes.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0x7fff_0000u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    let refused = read_bytes(bytes);
    assert!(
        matches!(&refused, Err(ReadError::TooLarge(why)) if why == &format!("{over} entries")),
        "{refused:?}"
    );
}

#[test]
fn more_frames_than_3_2_reads_are_named_as_required() {
    let mut document = sample();
    document.frames = 61;
    let bytes = written(&document);
    assert!(manifest_of(&bytes).ends_with(r#""required":["frames"]}"#));
    assert_eq!(read_bytes(bytes).unwrap().0.frames, 61);
    document.frames = 60;
    assert!(manifest_of(&written(&document)).ends_with(r#""required":[]}"#));
}

#[test]
fn keys_past_the_last_frame_are_refused_as_corrupt() {
    let bytes = written(&animated());
    let late = entries(&bytes)
        .into_iter()
        .map(|(name, data)| {
            let data = if name == DOCUMENT {
                String::from_utf8(data)
                    .unwrap()
                    .replacen(r#"{"frame":9,"#, r#"{"frame":99,"#, 1)
                    .into_bytes()
            } else {
                data
            };
            (name, data)
        })
        .collect::<Vec<_>>();
    assert!(read_bytes(archive(&late)).is_err());
}

fn first_paint(document: &mut Document) -> &mut PaintLayer {
    document
        .layers
        .iter_mut()
        .find_map(|layer| match &mut layer.kind {
            LayerKind::Paint(paint) => Some(paint),
            LayerKind::Group(_) | LayerKind::Filter(_) => None,
        })
        .expect("the sample has a paint layer")
}

#[test]
fn layer_color_requires_support_and_round_trips() {
    let mut document = sample();
    let colors = Some([[2, 45, 200], [250, 234, 198]]);
    first_paint(&mut document).layer_color = colors;
    let bytes = written(&document);
    assert!(manifest_of(&bytes).contains("layer-color"));
    let mut read = read_bytes(bytes).unwrap().0;
    assert_eq!(first_paint(&mut read).layer_color, colors);
}

#[test]
fn an_outline_reads_back_and_is_named_as_required() {
    let mut document = sample();
    let outline = Outline {
        width: 12.0,
        color: Rgba8([10, 20, 30, 128]),
    };
    first_paint(&mut document).outline = Some(outline);
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["layer-outline"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    let mut read = read_bytes(bytes).unwrap().0;
    assert_eq!(first_paint(&mut read).outline, Some(outline));
}

#[test]
fn an_outline_outside_its_limits_is_refused() {
    let mut document = sample();
    first_paint(&mut document).outline = Some(Outline {
        width: 251.0,
        color: Rgba8([0, 0, 0, 255]),
    });
    assert!(read_bytes(written(&document)).is_err());
}

#[test]
fn a_stroke_that_fades_reads_back_and_is_named_as_required() {
    let mut document = sample();
    let id = StrokeId(0);
    document.store.strokes.get_mut(&id).unwrap().brush.fade = 250.0;
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["brush-fade"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert_eq!(
        read_bytes(bytes).unwrap().0.store.strokes[&id].brush.fade,
        250.0
    );
}

#[test]
fn patterns_read_back_and_name_their_feature() {
    use ugu_core::pattern::{PATTERNS, Pattern};
    let mut document = sample_as_saved();
    let checker = PATTERNS[2].pattern;
    let brick = PATTERNS[13].pattern;
    document
        .store
        .strokes
        .get_mut(&StrokeId(0))
        .unwrap()
        .pattern = Some(brick);
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        panic!("the first layer paints");
    };
    let fill = |pattern| Op::Fill {
        follow: None,
        coverage: MaskId(0),
        color: Rgba8([10, 200, 30, 128]),
        antialias: true,
        clip: None,
        behind: false,
        pattern,
    };
    paint.ops.push(fill(Some(checker)));
    paint
        .ops
        .push(Op::Isolated(Box::new(ugu_core::ops::Section {
            opacity: 1.0,
            wobble: None,
            ops: vec![fill(Some(Pattern::new(3, 1, [0xA0, 0, 0, 0, 0, 0, 0, 0])))],
        })));
    assert_eq!(document.validate(), Ok(()));
    let bytes = written(&document);
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["pattern"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert_eq!(read_bytes(bytes).unwrap().0, document);

    // A pattern only in a fill names it too.
    document
        .store
        .strokes
        .get_mut(&StrokeId(0))
        .unwrap()
        .pattern = None;
    assert!(manifest_of(&written(&document)).ends_with(r#""required":["pattern"]}"#));
    // Bits past a pattern's width are refused, in strokes and in fills.
    let dirty = Pattern::new(2, 2, [0x20, 0, 0, 0, 0, 0, 0, 0]);
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        unreachable!();
    };
    paint.ops.push(fill(Some(dirty)));
    assert!(matches!(
        read_bytes(written(&document)),
        Err(ReadError::Invalid(
            ugu_core::document::DocumentError::Pattern(_)
        ))
    ));
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        unreachable!();
    };
    paint.ops.pop();
    document
        .store
        .strokes
        .get_mut(&StrokeId(0))
        .unwrap()
        .pattern = Some(dirty);
    assert!(read_bytes(written(&document)).is_err());
}

/// The sample with stroke 1, an airbrush stroke, given an image tip that
/// nothing else in the document uses.
fn with_image_tip() -> (Document, AssetId) {
    let mut document = sample_as_saved();
    let (tip, image) =
        crate::import::from_rgba([2, 1], [[0, 0, 0, 255], [0, 0, 0, 40]].concat(), [2, 1]).unwrap();
    document.store.assets.insert(tip, image);
    let stroke = document.store.strokes.get_mut(&StrokeId(1)).unwrap();
    assert_eq!(stroke.brush.engine, BrushEngine::Airbrush);
    stroke.brush.tip = TipShape::Image {
        asset: tip,
        angle: 30.5,
        follow: true,
    };
    assert_eq!(document.validate(), Ok(()));
    (document, tip)
}

#[test]
fn an_image_tip_reads_back_with_its_image() {
    let (document, tip) = with_image_tip();
    let bytes = written(&document);
    assert!(
        entries(&bytes)
            .iter()
            .any(|(name, _)| *name == image_entry(&hex(&tip.0))),
        "the tip's image was not written"
    );
    let document_json = entries(&bytes)
        .into_iter()
        .find(|(name, _)| name == DOCUMENT)
        .unwrap()
        .1;
    let expected = format!(
        r#""tip":{{"image":{{"image":"{}","angle":30.5,"follow":true}}}}"#,
        hex(&tip.0)
    );
    assert!(
        String::from_utf8(document_json)
            .unwrap()
            .contains(&expected),
        "{expected}"
    );
    assert!(
        manifest_of(&bytes).ends_with(r#""required":["image-tip"]}"#),
        "{}",
        manifest_of(&bytes)
    );
    assert_eq!(read_bytes(bytes).unwrap().0, document);
}

#[test]
fn an_image_tip_without_its_image_or_off_the_airbrush_is_refused() {
    let (document, tip) = with_image_tip();
    let without: Vec<_> = entries(&written(&document))
        .into_iter()
        .filter(|(name, _)| *name != image_entry(&hex(&tip.0)))
        .map(|(name, data)| {
            if name != DOCUMENT {
                return (name, data);
            }
            let mut dto: DocumentDto = serde_json::from_slice(&data).unwrap();
            dto.images.retain(|image| image.id != hex(&tip.0));
            (name, serde_json::to_vec(&dto).unwrap())
        })
        .collect();
    assert!(matches!(
        read_bytes(archive(&without)),
        Err(ReadError::Invalid(_))
    ));
    let mut spray = document.clone();
    spray
        .store
        .strokes
        .get_mut(&StrokeId(1))
        .unwrap()
        .brush
        .engine = BrushEngine::Spray;
    assert!(matches!(
        read_bytes(written(&spray)),
        Err(ReadError::Invalid(_))
    ));
    let mut turned = document;
    let stroke = turned.store.strokes.get_mut(&StrokeId(1)).unwrap();
    stroke.brush.tip = TipShape::Image {
        asset: tip,
        angle: 360.0,
        follow: false,
    };
    assert!(matches!(
        read_bytes(written(&turned)),
        Err(ReadError::Invalid(_))
    ));
}

#[test]
fn fill_motion_dto_rejects_unknown_fields() {
    let ranges = r#"{"ranges":{"marked":false,"ink":[[null,0,1,7]],"extra":1}}"#;
    let sources = r#"{"sources":{"marked":false,"seeds":[7],"extra":1}}"#;
    assert!(serde_json::from_str::<crate::format::FillMotionDto>(ranges).is_err());
    assert!(serde_json::from_str::<crate::format::FillMotionDto>(sources).is_err());
}
