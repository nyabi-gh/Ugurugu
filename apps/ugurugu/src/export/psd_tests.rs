// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use super::*;
use crate::cache::CacheWorker;
use ugu_core::document::{LayerId, LayerKind, LayerMask};
use ugu_core::keys::{Ease, Exposure, Key, Pose};
use ugu_core::ops::{Blend, MaskId, Op};
use ugu_core::selection::Selection;
use ugu_session::{Session, Tools};

fn colors() -> Document {
    let mut s = Session::new(Document::new([20, 16]), true);
    for (i, color) in [[150, 84, 30, 255], [175, 180, 200, 128]]
        .into_iter()
        .enumerate()
    {
        if i > 0 {
            s.add_layer().unwrap();
        }
        s.select_all().unwrap();
        s.fill_selection(&Tools {
            color: Rgba8(color),
            ..Tools::default()
        })
        .unwrap();
        s.deselect().unwrap();
    }
    s.document().clone()
}

fn roundtrip(document: Document, frame: i64, case: &str) -> Document {
    let dir = tests::folder(&format!("psd-{case}"));
    let path = dir.join("snapshot.psd");
    let worker = CacheWorker::start(|_| {}).unwrap();
    let render = |doc: &Document| {
        doc.validate().unwrap();
        let plan = RenderPlan::new(doc, Purpose::Export, frame).without_wobble();
        worker
            .renders()
            .render(Arc::new(doc.clone()), plan, frame)
            .unwrap()
    };
    let before = render(&document);
    assert_eq!(
        psd(
            Arc::new(document),
            frame,
            &path,
            &worker.renders(),
            &AtomicBool::new(false)
        ),
        Outcome::Done
    );
    let mut bytes = std::fs::read(path).unwrap();
    let restored = ugu_io::psd::import_psd(&bytes).unwrap();
    // Remove the layer section to read the embedded composite independently.
    let len = u32::from_be_bytes(bytes[34..38].try_into().unwrap()) as usize;
    bytes[34..38].fill(0);
    bytes.drain(38..38 + len);
    let flattened = ugu_io::psd::import_psd(&bytes).unwrap();
    assert_eq!(
        before.data_as_u8_slice(),
        render(&flattened).data_as_u8_slice(),
        "{case} composite frame {frame}"
    );
    let after = render(&restored);
    let different = before
        .data_as_u8_slice()
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.data_as_u8_slice().as_chunks::<4>().0)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(different, 0, "{case} frame {frame}");
    std::fs::remove_dir_all(dir).unwrap();
    restored
}

#[test]
fn transparent_and_colored_backgrounds_survive() {
    for background in [[0; 4], [16, 200, 20, 128], [255; 4]] {
        let mut doc = Document::new([20, 16]);
        doc.background = Rgba8(background);
        let restored = roundtrip(doc, 0, "background");
        assert_eq!(restored.background.0, background);
        assert_eq!(restored.layers.len(), 1);
    }
}

#[test]
fn reference_pixels_are_not_written_as_art() {
    let mut doc = colors();
    doc.layers[1].reference = true;
    let restored = roundtrip(doc, 0, "reference");
    assert_eq!(restored.layers.len(), 1);
}

#[test]
fn preserves_keyed_opacity() {
    let mut doc = colors();
    doc.layers[1].keys_mut().set(Key {
        frame: 0,
        pose: Pose {
            opacity: 0.,
            ..Pose::REST
        },
        ease: Ease::Hold,
    });
    roundtrip(doc, 0, "key");
}

#[test]
fn group_isolation_is_decided_before_quantizing_keyed_opacity() {
    for (blend, clipped) in [
        (Blend::Through, true),
        (Blend::Normal, false),
        (Blend::Through, false),
    ] {
        let mut doc = colors();
        doc.frames = 30;
        let LayerKind::Paint(paint) = &mut doc.layers[1].kind else {
            panic!()
        };
        paint.blend = Blend::Multiply;
        let (_, changes) =
            ugu_core::command::wrap_in_group(&doc, LayerId(2), "Group".into()).unwrap();
        ugu_core::edit::commit(&mut doc, changes).unwrap();
        let LayerKind::Group(group) = &mut doc.layers[1].kind else {
            panic!()
        };
        group.blend = blend;
        group.clip_to_below = clipped;
        for (frame, opacity) in [(0, 1.), (10, 0.99)] {
            group.keys.set(Key {
                frame,
                pose: Pose {
                    opacity,
                    ..Pose::REST
                },
                ease: Ease::Linear,
            });
        }
        for frame in [0, 1, 2, 5, 10, 20, 27, 29] {
            let restored = roundtrip(doc.clone(), frame, "group-opacity");
            assert_eq!(restored.layers.len(), 2);
            let LayerKind::Group(group) = &restored.layers[1].kind else {
                panic!()
            };
            assert_eq!(group.children[0].blend(), Blend::Multiply);
            assert_eq!(group.clip_to_below, clipped);
            assert_eq!(
                group.blend,
                if frame == 0 && !clipped {
                    blend
                } else {
                    Blend::Normal
                }
            );
        }
    }
}

#[test]
fn exports_the_current_exposure_and_keeps_other_cels_hidden() {
    let mut doc = colors();
    let (id, changes) =
        ugu_core::command::wrap_layers_in_group(&doc, &[LayerId(1), LayerId(2)], "Cels".into())
            .unwrap();
    ugu_core::edit::commit(&mut doc, changes).unwrap();
    let LayerKind::Group(g) = &mut doc.layers[0].kind else {
        panic!()
    };
    g.cels = Some(vec![
        Exposure {
            frame: 0,
            cel: Some(LayerId(1)),
        },
        Exposure {
            frame: 1,
            cel: Some(LayerId(2)),
        },
    ]);
    assert_eq!(doc.layers[0].id, id);
    for frame in [0, 1] {
        let restored = roundtrip(doc.clone(), frame, "cel");
        let LayerKind::Group(g) = &restored.layers[0].kind else {
            panic!()
        };
        assert_eq!(g.children.len(), 2);
        assert_eq!(g.children.iter().filter(|l| l.visible).count(), 1);
    }
}

#[test]
fn psd_summary_does_not_promise_an_editable_filter_mask() {
    use ugu_core::filter::{BrightnessContrast, Effect};
    let mut s = Session::new(colors(), true);
    s.add_filter_layer(Effect::BrightnessContrast(BrightnessContrast {
        brightness: 70,
        contrast: 0,
    }))
    .unwrap();
    s.create_layer_mask(true, false).unwrap();
    let summary = PsdSummary::for_frame(s.document(), 0);
    assert!(summary.filters && summary.rendered);
    assert!(!summary.masks);
}

#[test]
fn filter_keeps_an_exact_render_and_the_paint_layers() {
    use ugu_core::filter::{BrightnessContrast, Effect};
    let mut s = Session::new(colors(), true);
    s.add_filter_layer(Effect::BrightnessContrast(BrightnessContrast {
        brightness: 70,
        contrast: 0,
    }))
    .unwrap();
    let restored = roundtrip(s.document().clone(), 0, "filter");
    assert_eq!(restored.layers.len(), 3);
    assert!(restored.layers[0..2].iter().all(|layer| !layer.visible));
    assert!(restored.layers[2].visible);
}

#[test]
fn paint_and_group_masks_remain_editable_including_partial_alpha() {
    for group in [true, false] {
        for inverted in [false, true] {
            let mut doc = colors();
            if group {
                let (_, changes) =
                    ugu_core::command::wrap_in_group(&doc, LayerId(2), "Group".into()).unwrap();
                ugu_core::edit::commit(&mut doc, changes).unwrap();
            }
            let selection = Selection::of_contours(
                &[vec![[1., 3.], [10., 3.], [10., 15.], [1., 15.]]],
                doc.canvas,
            )
            .unwrap();
            let coverage = MaskId(57);
            doc.store.masks.insert(coverage, selection.mask().clone());
            let mut mask = LayerMask::hide_all(doc.canvas);
            mask.inverted = inverted;
            mask.ops.push(Op::Fill {
                coverage,
                color: Rgba8([255, 255, 255, 126]),
                antialias: false,
                clip: None,
                behind: false,
                follow: None,
                pattern: None,
            });
            doc.layers[1].mask = Some(mask);
            let restored = roundtrip(doc, 0, "mask");
            assert!(restored.layers[1].mask.is_some());
        }
    }
}

#[test]
fn add_and_add_glow_are_distinct_for_paint_and_groups() {
    for blend in [Blend::Add, Blend::AddGlow] {
        for group in [true, false] {
            let mut doc = colors();
            if group {
                let (_, changes) =
                    ugu_core::command::wrap_in_group(&doc, LayerId(2), "Group".into()).unwrap();
                ugu_core::edit::commit(&mut doc, changes).unwrap();
            }
            match &mut doc.layers[1].kind {
                LayerKind::Paint(p) => p.blend = blend,
                LayerKind::Group(g) => g.blend = blend,
                _ => unreachable!(),
            }
            let restored = roundtrip(doc, 0, "add");
            assert_eq!(restored.layers[1].blend(), blend);
        }
    }
}
