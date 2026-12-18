// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

use super::*;
use ugu_core::ops::{Affine, MaskId, Op, Rgba8, Sampling};
use ugu_core::restyle::Style;
use ugu_core::selection::Combine;
use ugu_core::store::BrushEngine;

fn at(x: f64, y: f64, time: f64) -> InputPoint {
    InputPoint {
        position: [x, y],
        pressure: None,
        time,
    }
}

fn session() -> Session {
    Session::new(Document::new([200, 100]), false)
}

fn draw(session: &mut Session, tools: &Tools, from: f64, to: f64) -> Outcome {
    session.begin_stroke(tools, at(from, 50.0, 0.0)).unwrap();
    let mut x = from;
    let mut time = 0.0;
    while x + 2.0 < to {
        x += 2.0;
        time += 8.0;
        session.extend_stroke(at(x, 50.0, time));
    }
    session.end_stroke(at(to, 50.0, time + 8.0)).unwrap()
}

fn ops(session: &Session, layer: LayerId) -> Vec<Op> {
    match &session.document().layer(layer).unwrap().kind {
        LayerKind::Paint(paint) => paint.ops.clone(),
        LayerKind::Group(_) | LayerKind::Filter(_) => unreachable!(),
    }
}

#[test]
fn mask_tools_never_write_the_paint_layer_or_its_cels() {
    for target in ["paint", "group", "filter", "folder"] {
        let mut s = session();
        let mut tools = Tools::default();
        draw(&mut s, &tools, 10.0, 60.0);
        match target {
            "group" => {
                s.add_group().unwrap();
                s.select_layer(s.document().layers[0].id).unwrap();
            }
            "filter" => {
                s.add_filter_layer(ugu_core::filter::Effect::new_gaussian_blur())
                    .unwrap();
            }
            "folder" => {
                s.make_animation_folder().unwrap();
                s.select_layer(s.folder().unwrap()).unwrap();
            }
            _ => {}
        }
        let id = s.current_layer();
        s.select_all().unwrap();
        let before = s.document().clone();
        s.create_layer_mask(true, false).unwrap();
        let count = |s: &Session| {
            s.document()
                .layer(id)
                .unwrap()
                .mask
                .as_ref()
                .unwrap()
                .ops
                .len()
        };
        assert!(s.can_paint_here(), "{target}");
        for tool in [Tool::Eraser, Tool::Pen] {
            tools.tool = tool;
            draw(&mut s, &tools, 10.0, 60.0);
        }
        assert_eq!(count(&s), 2);
        s.delete_selected().unwrap();
        assert_eq!(count(&s), 3);
        s.fill_selection(&tools).unwrap();
        assert_eq!(count(&s), 4);
        tools.tool = Tool::Shape;
        tools.shape.paint = ShapePaint::Both;
        s.begin_shape(&tools, [10., 10.]).unwrap();
        s.end_shape(
            [60., 60.],
            Drag {
                constrain: false,
                centred: false,
            },
        )
        .unwrap();
        assert_eq!(count(&s), 6);
        tools.tool = Tool::Gradient;
        s.begin_gradient().unwrap();
        s.lay_gradient(&tools, [10., 10.], [80., 20.]).unwrap();
        assert_eq!(count(&s), 8);
        assert!(s.undo().unwrap());
        assert_eq!(count(&s), 6);
        assert!(s.redo().unwrap());
        tools.tool = Tool::Fill;
        tools.fill.reads = Reads::Visible;
        tools.fill.by_colour = true;
        s.bucket(&tools, [10., 30.], Some(&vec![[0; 4]; 200 * 100]))
            .unwrap();
        assert_eq!(count(&s), 9);
        assert!(s.begin_transform().is_err());
        assert!(s.translate_layer(1., 0.).is_err());
        assert!(s.extract_selection(true).is_err());
        assert_eq!(s.current_layer(), id);
        assert_eq!(
            s.document().layer(id).unwrap().kind,
            before.layer(id).unwrap().kind
        );
        s.delete_layer_mask().unwrap();
        assert_eq!(*s.document(), before);
    }
}

#[test]
fn mask_editing_does_not_follow_the_selection_to_another_masked_layer() {
    for path in ["select", "delete", "undo", "jump", "redo"] {
        let mut s = Session::new(Document::new([8, 8]), false);
        let lower = s.current_layer();
        let mut tools = Tools {
            color: Rgba8([0, 0, 255, 255]),
            ..Tools::default()
        };
        s.select_all().unwrap();
        s.fill_selection(&tools).unwrap();
        drag(
            &mut s,
            ShapeKind::Rectangle,
            [0., 0.],
            [4., 8.],
            Combine::Replace,
        );
        s.create_layer_mask(false, true).unwrap();
        s.set_editing_mask(false);
        let mask = s.document().layer(lower).unwrap().mask.clone();
        let before = s.undo_labels().len();
        s.add_layer().unwrap();
        let upper = s.current_layer();
        s.create_layer_mask(true, false).unwrap();
        assert!(s.editing_mask());
        match path {
            "select" => s.select_layer(lower).unwrap(),
            "delete" => {
                s.remove_layer().unwrap();
            }
            "undo" => {
                assert!(s.undo().unwrap());
                assert!(s.undo().unwrap());
            }
            "jump" => assert!(s.jump_history(before).unwrap()),
            "redo" => {
                s.remove_layer().unwrap();
                assert!(s.undo().unwrap());
                s.select_layer(upper).unwrap();
                s.set_editing_mask(true);
                assert!(s.redo().unwrap());
            }
            _ => unreachable!(),
        }
        assert_eq!(s.current_layer(), lower, "{path}");
        s.select_all().unwrap();
        tools.color = Rgba8([255, 0, 0, 255]);
        s.fill_selection(&tools).unwrap();
        assert_eq!(s.document().layer(lower).unwrap().mask, mask, "{path}");
        assert_eq!(fills(&s, lower)[1].1, tools.color, "{path}");
        assert!(s.undo().unwrap());
        assert_eq!(fills(&s, lower).len(), 1);
    }
}

#[test]
fn restoring_a_mask_does_not_reactivate_its_old_edit_target() {
    let mut s = session();
    s.create_layer_mask(true, false).unwrap();
    assert!(s.editing_mask());
    assert!(s.undo().unwrap());
    assert!(!s.editing_mask());
    assert!(s.redo().unwrap());
    assert!(!s.editing_mask());
}

#[test]
fn disabling_an_edit_target_never_draws_blind_or_redirects_to_the_cel() {
    for folder in [false, true] {
        let mut s = session();
        if folder {
            s.make_animation_folder().unwrap();
            s.select_layer(s.folder().unwrap()).unwrap();
        }
        s.select_all().unwrap();
        s.create_layer_mask(true, false).unwrap();
        s.toggle_layer_mask().unwrap();
        let before = s.document().clone();
        assert!(s.editing_mask());
        assert_eq!(s.delete_selected(), Err(FillError::DisabledMask));
        assert_eq!(
            s.begin_stroke(&Tools::default(), at(24., 50., 0.)),
            Err(StrokeRefused::DisabledMask)
        );
        assert!(!s.can_paint_here());
        assert_eq!(s.document(), &before);
        s.toggle_layer_mask().unwrap();
        assert!(s.can_paint_here());
        s.delete_selected().unwrap();
        let mask = s
            .document()
            .layer(s.current_layer())
            .unwrap()
            .mask
            .as_ref()
            .unwrap();
        assert_eq!(mask.ops.len(), 1);
    }
}

#[test]
fn a_mask_checks_parent_visibility_and_locks_even_on_a_filter() {
    let mut s = session();
    s.add_group().unwrap();
    let group = s.document().layers[0].id;
    s.select_layer(LayerId(1)).unwrap();
    s.add_filter_layer(ugu_core::filter::Effect::new_gaussian_blur())
        .unwrap();
    let id = s.current_layer();
    s.create_layer_mask(true, false).unwrap();
    let p = at(24., 50., 0.);
    s.update_layer(group, "Hide", |l| l.visible = false)
        .unwrap();
    assert_eq!(
        s.begin_stroke(&Tools::default(), p),
        Err(StrokeRefused::HiddenLayer)
    );
    s.update_layer(group, "Lock", |l| {
        l.visible = true;
        l.locked = true;
    })
    .unwrap();
    assert_eq!(
        s.begin_stroke(&Tools::default(), p),
        Err(StrokeRefused::LockedLayer)
    );
    let before = s.document().clone();
    assert_eq!(s.toggle_layer_mask(), Err(EditError::Locked(id)));
    assert_eq!(s.invert_layer_mask(), Err(EditError::Locked(id)));
    assert_eq!(s.delete_layer_mask(), Err(EditError::Locked(id)));
    assert_eq!(*s.document(), before);
}

#[test]
fn a_stroke_is_one_undo_step() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    assert!(!session.is_dirty() || session.undo_label().is_none());
    assert!(matches!(
        draw(&mut session, &tools, 10.0, 60.0),
        Outcome::Committed(_)
    ));
    assert_eq!(ops(&session, layer).len(), 1);
    assert_eq!(session.undo_label(), Some("Draw"));
    assert!(session.undo().unwrap());
    assert!(ops(&session, layer).is_empty());
    assert!(session.document().store.strokes.is_empty());
    assert!(session.redo().unwrap());
    assert_eq!(ops(&session, layer).len(), 1);
}

#[test]
fn a_cancelled_stroke_leaves_nothing() {
    let mut session = session();
    let tools = Tools::default();
    let revision = session.revision();
    session.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    session.extend_stroke(at(30.0, 10.0, 8.0));
    session.cancel_stroke();
    assert!(session.live().is_none());
    assert_eq!(session.revision(), revision);
    assert_eq!(
        session.end_stroke(at(40.0, 10.0, 16.0)).unwrap(),
        Outcome::NoChange
    );
}

#[test]
fn without_smoothing_the_stroke_keeps_the_input_and_ends_where_the_pen_lifted() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 61.0);
    let stroke = session.document().store.strokes.values().next().unwrap();
    let xs: Vec<f32> = stroke.points.iter().map(|point| point.x).collect();
    assert_eq!(xs[0], 10.0);
    assert_eq!(*xs.last().unwrap(), 61.0);
    assert!(xs.windows(2).all(|pair| pair[1] > pair[0]));
    // A mouse has no pressure and draws at full pressure.
    assert!(stroke.points.iter().all(|point| point.pressure == 1.0));
}

#[test]
fn smoothing_lags_behind_but_the_stroke_still_ends_at_the_lift() {
    let mut session = session();
    let mut tools = Tools::default();
    tools.plain.pen.stabilizer = 1.0;
    session.begin_stroke(&tools, at(0.0, 50.0, 0.0)).unwrap();
    for step in 1..=40 {
        let jitter = if step % 2 == 0 { 3.0 } else { -3.0 };
        session.extend_stroke(at(
            f64::from(step) * 4.0,
            50.0 + jitter,
            f64::from(step) * 8.0,
        ));
    }
    let live = session.live().unwrap();
    assert!(live.points.iter().all(|point| (point.y - 50.0).abs() < 2.0));
    session.end_stroke(at(160.0, 53.0, 330.0)).unwrap();
    let stroke = session.document().store.strokes.values().next().unwrap();
    let last = stroke.points.last().unwrap();
    assert_eq!([last.x, last.y], [160.0, 53.0]);
    let previous = &stroke.points[stroke.points.len() - 2];
    assert!(
        (last.x - previous.x).hypot(last.y - previous.y) <= 5.0,
        "long straight jump at lift"
    );
}

#[test]
fn smoothing_finishes_the_same_curve_after_a_pause_without_losing_pressure() {
    let draw = |lift| {
        let mut session = session();
        let mut tools = Tools::default();
        tools.plain.pen.stabilizer = 1.;
        let pressed = |x, time| InputPoint {
            pressure: Some(0.6),
            ..at(x, 20., time)
        };
        session.begin_stroke(&tools, pressed(10., 0.)).unwrap();
        for step in 1..=30 {
            let f = f64::from(step);
            session.extend_stroke(pressed(10. + 4. * f, 8. * f));
        }
        let count = session.live().unwrap().points.len();
        session.end_stroke(at(130., 29., lift)).unwrap();
        let points = session
            .document()
            .store
            .strokes
            .values()
            .next()
            .unwrap()
            .points
            .clone();
        let tail = &points[count - 1..];
        assert!(tail.iter().all(|p| p.pressure == 0.6));
        assert!(
            tail.windows(2)
                .all(|ab| (ab[1].x - ab[0].x).hypot(ab[1].y - ab[0].y) < 5.)
        );
        assert_eq!(session.stroke_end(), Some([130., 29.]));
        points
    };
    assert_eq!(draw(248.), draw(500.));
}

#[test]
fn pen_pressure_is_kept_and_carried_to_the_lift() {
    let mut session = session();
    let tools = Tools::default();
    let pressed = |x: f64, pressure: f32, time: f64| InputPoint {
        position: [x, 20.0],
        pressure: Some(pressure),
        time,
    };
    session
        .begin_stroke(&tools, pressed(10.0, 0.0, 0.0))
        .unwrap();
    session.extend_stroke(pressed(20.0, 0.4, 8.0));
    session.extend_stroke(pressed(30.0, 0.7, 16.0));
    session.end_stroke(pressed(40.0, 0.0, 24.0)).unwrap();
    let stroke = session.document().store.strokes.values().next().unwrap();
    let pressures: Vec<f32> = stroke.points.iter().map(|point| point.pressure).collect();
    // The first touch never reaches zero width; the lift carries 0.7.
    assert_eq!(pressures, [0.05, 0.4, 0.7, 0.7]);
}

#[test]
fn with_pressure_off_a_stroke_is_at_full_pressure_from_its_start() {
    let mut session = session();
    let mut tools = Tools::default();
    let pressed = |x: f64, pressure: f32, time: f64| InputPoint {
        position: [x, 20.0],
        pressure: Some(pressure),
        time,
    };
    let pressures = |session: &Session| -> Vec<Vec<f32>> {
        let mut all: Vec<Vec<f32>> = session
            .document()
            .store
            .strokes
            .values()
            .map(|stroke| stroke.points.iter().map(|point| point.pressure).collect())
            .collect();
        all.sort_by(|a, b| a[0].total_cmp(&b[0]));
        all
    };
    tools.uses_pressure = false;
    session
        .begin_stroke(&tools, pressed(10.0, 0.2, 0.0))
        .unwrap();
    // Turning it back on mid-stroke changes the next stroke, as in 2.2.13.
    tools.uses_pressure = true;
    session.extend_stroke(pressed(20.0, 0.4, 8.0));
    session.end_stroke(pressed(30.0, 0.0, 16.0)).unwrap();
    assert_eq!(pressures(&session), [[1.0, 1.0, 1.0]]);
    session
        .begin_stroke(&tools, pressed(10.0, 0.3, 24.0))
        .unwrap();
    session.end_stroke(pressed(30.0, 0.0, 32.0)).unwrap();
    assert_eq!(pressures(&session)[0], [0.3, 0.3]);
}

#[test]
fn a_hidden_or_missing_layer_refuses_to_draw() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session
        .update_layer(layer, "Hide layer", |layer| layer.visible = false)
        .unwrap();
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::HiddenLayer)
    );
    session.select_layer(LayerId(99)).unwrap();
    assert_eq!(session.current_layer(), layer);
}

#[test]
fn a_layer_in_a_hidden_group_refuses_to_draw() {
    let mut document = Document::new([64, 64]);
    let inner = document.layers.remove(0);
    document.layers.push(ugu_core::document::Layer {
        id: LayerId(10),
        name: "Group".to_owned(),
        visible: false,
        reference: false,
        locked: false,
        mask: None,
        kind: LayerKind::Group(ugu_core::document::Group {
            opacity: 1.0,
            blend: ugu_core::ops::Blend::Normal,
            clip_to_below: false,
            children: vec![inner],
            cels: None,
            keys: Default::default(),
        }),
    });
    // The layer inside the group is current from the start.
    let mut session = Session::new(document, true);
    let tools = Tools::default();
    assert_eq!(session.current_layer(), LayerId(1));
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::HiddenLayer)
    );
    session
        .update_layer(LayerId(10), "Show group", |layer| layer.visible = true)
        .unwrap();
    assert_eq!(session.begin_stroke(&tools, at(1.0, 1.0, 0.0)), Ok(()));
}

fn lock(session: &mut Session, id: LayerId, locked: bool) {
    session
        .update_layer(id, "Lock layer", |layer| layer.locked = locked)
        .unwrap();
}

fn effect_of(session: &Session, id: LayerId) -> ugu_core::filter::Effect {
    match &session.document().layer(id).unwrap().kind {
        LayerKind::Filter(filter) => filter.effect.clone(),
        LayerKind::Paint(_) | LayerKind::Group(_) => unreachable!(),
    }
}

#[test]
fn a_filter_added_on_a_cel_goes_above_its_folder() {
    use ugu_core::filter::Effect;
    let mut session = session();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    let cel = session.exposed(folder).unwrap();
    session.select_layer(cel).unwrap();
    session.add_filter_layer(Effect::new_screentone()).unwrap();
    let filter = session.current_layer();
    assert_eq!(
        session.document().position(filter),
        Some((None, session.document().position(folder).unwrap().1 + 1))
    );
}

#[test]
fn a_filter_layer_is_not_grouped_alone() {
    use ugu_core::filter::Effect;
    let mut session = session();
    session.add_filter_layer(Effect::new_screentone()).unwrap();
    let filter = session.current_layer();
    let before = session.document().clone();
    assert_eq!(session.add_group(), Err(EditError::FilterAlone(filter)));
    assert_eq!(
        session.make_animation_folder(),
        Err(EditError::FilterAlone(filter))
    );
    assert_eq!(session.document(), &before);
}

#[test]
fn a_filter_layer_is_added_above_the_current_layer_as_one_step() {
    use ugu_core::filter::Effect;
    let mut session = session();
    let tools = Tools::default();
    let paint = session.current_layer();
    session.add_filter_layer(Effect::new_screentone()).unwrap();
    let filter = session.current_layer();
    assert_ne!(filter, paint);
    assert_eq!(session.document().position(filter), Some((None, 1)));
    assert_eq!(
        session.document().layer(filter).unwrap().name,
        "Screentone 1"
    );
    assert_eq!(effect_of(&session, filter), Effect::new_screentone());
    assert_eq!(session.undo_label(), Some("Add filter layer"));
    // Nothing is drawn on it, and the next is named apart from it.
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::NoLayer)
    );
    session.add_filter_layer(Effect::new_screentone()).unwrap();
    let second = session.current_layer();
    assert_eq!(
        session.document().layer(second).unwrap().name,
        "Screentone 2"
    );
    session.undo().unwrap();
    session.undo().unwrap();
    assert!(session.document().layer(filter).is_none());
    assert_eq!(session.current_layer(), paint);
    session.redo().unwrap();
    assert_eq!(effect_of(&session, filter), Effect::new_screentone());
}

#[test]
fn a_filter_effect_changes_in_one_undo_step_within_the_limits() {
    use ugu_core::filter::{Dither, Effect, Quantize};
    let mut session = session();
    let paint = session.current_layer();
    session
        .add_filter_layer(Effect::new_gradient_map())
        .unwrap();
    let filter = session.current_layer();
    assert_eq!(
        session.document().layer(filter).unwrap().name,
        "Gradient map 1"
    );
    let first = Effect::new_gradient_map();
    let Effect::GradientMap { gradient, .. } = first.clone() else {
        unreachable!()
    };
    let banded = Effect::GradientMap {
        gradient: gradient.clone(),
        quantize: Quantize::Overall(4),
        dither: Dither::Bayer4,
    };
    assert_eq!(
        session.set_filter_effect(filter, first.clone()),
        Ok(Outcome::NoChange)
    );
    assert!(matches!(
        session.set_filter_effect(filter, banded.clone()),
        Ok(Outcome::Committed(_))
    ));
    assert_eq!(session.undo_label(), Some("Change filter"));
    assert_eq!(effect_of(&session, filter), banded);
    session.undo().unwrap();
    assert_eq!(effect_of(&session, filter), first);
    session.redo().unwrap();
    assert_eq!(effect_of(&session, filter), banded);

    // Outside the limits, on a paint layer or locked, nothing changes.
    let before = session.document().clone();
    let too_many = Effect::GradientMap {
        gradient,
        quantize: Quantize::Overall(65),
        dither: Dither::None,
    };
    assert_eq!(
        session.set_filter_effect(filter, too_many),
        Err(EditError::Document(
            ugu_core::document::DocumentError::Filter(filter)
        ))
    );
    assert_eq!(
        session.set_filter_effect(paint, first.clone()),
        Err(EditError::NotFilterLayer(paint))
    );
    lock(&mut session, filter, true);
    assert_eq!(
        session.set_filter_effect(filter, first),
        Err(EditError::Locked(filter))
    );
    lock(&mut session, filter, false);
    assert_eq!(*session.document(), before);
}

#[test]
fn alpha_lock_allows_paint_but_refuses_erasing_deleting_and_moving_pixels() {
    let mut s = session();
    let mut tools = Tools::default();
    let layer = s.current_layer();
    draw(&mut s, &tools, 10., 60.);
    s.set_alpha_lock(true).unwrap();
    s.select_all().unwrap();
    draw(&mut s, &tools, 30., 90.);
    s.fill_selection(&tools).unwrap();
    assert_eq!(s.delete_selected(), Err(FillError::LockedLayer));
    assert_eq!(s.begin_transform(), Err(FillError::LockedLayer));
    tools.transparent = true;
    assert_eq!(
        s.begin_stroke(&tools, at(1., 1., 0.)),
        Err(StrokeRefused::LockedLayer)
    );
    tools.transparent = false;
    tools.tool = Tool::Eraser;
    assert_eq!(
        s.begin_stroke(&tools, at(1., 1., 0.)),
        Err(StrokeRefused::LockedLayer)
    );
    s.set_alpha_lock(false).unwrap();
    assert!(!s.document().alpha_locked(layer));
    s.undo().unwrap();
    assert!(s.document().alpha_locked(layer));
    s.redo().unwrap();
    draw(&mut s, &tools, 10., 60.);
}

#[test]
fn filled_shapes_only_follow_line_outlines() {
    use ugu_core::ops::{FillMotion, Op};
    for (preset_id, expected) in [
        ("ink-pen", Some(FillMotion::Outline)),
        ("soft-airbrush", None),
        ("rough-spray", None),
    ] {
        let mut s = session();
        let layer = s.current_layer();
        let mut tools = Tools {
            tool: Tool::Shape,
            ..Tools::default()
        };
        tools.shape.paint = ShapePaint::Both;
        tools.shape.shape = Shape::Rectangle;
        tools.plain.pen.preset = *ugu_core::brush::find(preset_id).unwrap();
        s.begin_shape(&tools, [20.0, 20.0]).unwrap();
        s.end_shape([80.0, 70.0], Drag::default()).unwrap();
        let LayerKind::Paint(paint) = &s.document().layer(layer).unwrap().kind else {
            unreachable!()
        };
        let follow = paint.ops.iter().find_map(|op| match op {
            Op::Fill { follow, .. } => Some(follow.clone()),
            _ => None,
        });
        assert_eq!(follow, Some(expected), "{preset_id}");
    }
}

#[test]
fn a_locked_layer_refuses_drawing_fills_deleting_and_transforms() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.select_all().unwrap();
    lock(&mut session, layer, true);
    let revision = session.revision();
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::LockedLayer)
    );
    assert_eq!(session.fill_selection(&tools), Err(FillError::LockedLayer));
    assert_eq!(session.delete_selected(), Err(FillError::LockedLayer));
    assert_eq!(session.begin_transform(), Err(FillError::LockedLayer));
    assert_eq!(session.revision(), revision);
    assert_eq!(ops(&session, layer).len(), 1);
    // Its own properties still change.
    session
        .update_layer(layer, "Rename layer", |layer| {
            layer.name = "Inks".to_owned()
        })
        .unwrap();
    lock(&mut session, layer, false);
    assert_eq!(session.begin_stroke(&tools, at(1.0, 1.0, 0.0)), Ok(()));
}

#[test]
fn a_locked_group_locks_the_layers_in_it() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session.add_group().unwrap();
    let (Some(group), _) = session.document().position(layer).unwrap() else {
        panic!("the layer is put in the group");
    };
    assert_eq!(session.current_layer(), layer);
    lock(&mut session, group, true);
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::LockedLayer)
    );
    assert_eq!(
        session.set_pose(layer, moved_by(5.0), [0.0, 0.0]),
        Err(EditError::Locked(layer))
    );
}

#[test]
fn ungrouping_a_locked_group_keeps_its_layers_locked() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session.add_group().unwrap();
    let (Some(group), _) = session.document().position(layer).unwrap() else {
        panic!("the layer is put in the group");
    };
    lock(&mut session, group, true);
    session.select_layer(group).unwrap();
    session.ungroup().unwrap();
    assert!(session.document().layer(group).is_none());
    assert!(session.document().layer(layer).unwrap().locked);
    session.select_layer(layer).unwrap();
    assert_eq!(
        session.begin_stroke(&tools, at(1.0, 1.0, 0.0)),
        Err(StrokeRefused::LockedLayer)
    );
}

#[test]
fn nothing_is_pasted_or_placed_into_a_locked_group() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.select_all().unwrap();
    let clip = session.copy().unwrap();
    session.add_group().unwrap();
    let (Some(group), _) = session.document().position(layer).unwrap() else {
        panic!("the layer is put in the group");
    };
    lock(&mut session, group, true);
    let before = session.document().clone();
    let selection = session.selection().cloned();
    let step = session.history.top_step();
    assert_eq!(session.add_layer(), Err(EditError::Locked(group)));
    assert!(session.extract_selection(true).is_err());
    assert!(session.extract_selection(false).is_err());
    assert_eq!(session.paste(&clip), Err(EditError::Locked(group)));
    let asset = ugu_core::store::Asset {
        size: [40, 20],
        png: std::sync::Arc::from(&b"png"[..]),
    };
    assert_eq!(
        session.place_image(ugu_core::ops::AssetId([5; 32]), asset),
        Err(EditError::Locked(group))
    );
    assert_eq!(*session.document(), before);
    assert_eq!(session.current_layer(), layer);
    assert_eq!(session.selection(), selection.as_ref());
    assert_eq!(session.history.top_step(), step);
    // A layer locked on its own takes one above it.
    lock(&mut session, group, false);
    lock(&mut session, layer, true);
    assert!(matches!(session.paste(&clip), Ok(Outcome::Committed(_))));
    assert!(session.pending().is_some());
}

#[test]
fn a_locked_layer_keeps_its_keys() {
    let mut session = session();
    let layer = session.current_layer();
    session.set_pose(layer, moved_by(5.0), [0.0, 0.0]).unwrap();
    lock(&mut session, layer, true);
    let before = session.document().clone();
    assert_eq!(
        session.set_pose(layer, moved_by(9.0), [0.0, 0.0]),
        Err(EditError::Locked(layer))
    );
    assert_eq!(session.remove_key(layer, 0), Err(EditError::Locked(layer)));
    assert_eq!(
        session.toggle_key(layer, [0.0, 0.0]),
        Err(EditError::Locked(layer))
    );
    assert_eq!(
        session.set_pivot(layer, [3.0, 3.0]),
        Err(EditError::Locked(layer))
    );
    assert_eq!(*session.document(), before);
}

#[test]
fn nothing_merges_into_or_out_of_a_locked_layer() {
    let mut session = session();
    let tools = Tools::default();
    let lower = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.add_layer().unwrap();
    let upper = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    lock(&mut session, lower, true);
    assert_eq!(session.merge_down(), Err(EditError::Locked(lower)));
    lock(&mut session, lower, false);
    lock(&mut session, upper, true);
    assert_eq!(session.merge_down(), Err(EditError::Locked(upper)));
    assert_eq!(session.document().layers.len(), 2);
}

#[test]
fn a_locked_animation_folder_adds_no_cel_to_draw_on() {
    let mut session = session();
    let tools = Tools::default();
    let first = session.current_layer();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    lock(&mut session, folder, true);
    let before = session.document().clone();
    assert_eq!(
        session.begin_stroke(&tools, at(10.0, 50.0, 0.0)),
        Err(StrokeRefused::LockedLayer)
    );
    assert_eq!(session.new_cel(), Err(EditError::Locked(folder)));
    assert_eq!(*session.document(), before);
    assert_eq!(session.current_layer(), folder);
    // A cel locked on its own is not drawn on through its folder either.
    lock(&mut session, folder, false);
    session.set_frame(0).unwrap();
    lock(&mut session, first, true);
    session.select_layer(folder).unwrap();
    assert_eq!(
        session.begin_stroke(&tools, at(10.0, 50.0, 0.0)),
        Err(StrokeRefused::LockedLayer)
    );
    assert_eq!(session.current_layer(), folder);
}

#[test]
fn a_refused_fill_through_a_folder_leaves_the_folder_current() {
    let mut session = session();
    let tools = Tools::default();
    let first = session.current_layer();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    lock(&mut session, first, true);
    session.select_layer(folder).unwrap();
    assert_eq!(
        session.bucket(&tools, [100.0, 50.0], None),
        Err(FillError::LockedLayer)
    );
    assert_eq!(session.current_layer(), folder);
    // A stroke given up on the cel shown goes back to the folder too.
    lock(&mut session, first, false);
    session.begin_stroke(&tools, at(10.0, 50.0, 0.0)).unwrap();
    session.cancel_stroke();
    assert_eq!(session.current_layer(), folder);
    // One drawn stays on the cel.
    draw(&mut session, &tools, 10.0, 40.0);
    assert_eq!(session.current_layer(), first);
}

#[test]
fn a_layer_chosen_while_drawing_through_a_folder_stays_current() {
    let mut session = session();
    let tools = Tools::default();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.add_layer().unwrap();
    let other = session.current_layer();
    session.select_layer(folder).unwrap();
    session.begin_stroke(&tools, at(10.0, 50.0, 0.0)).unwrap();
    session.select_layer(other).unwrap();
    // A fill that leaves nothing, outside the selection.
    session.history_mut().unwrap().select(
        "Select",
        Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([0.0, 0.0], [5.0, 5.0]),
            [200, 100],
        ),
    );
    assert_eq!(
        session.bucket(&tools, [100.0, 50.0], None),
        Err(FillError::OutsideSelection)
    );
    assert_eq!(session.current_layer(), other);
}

#[test]
fn the_eraser_commits_an_erase_operation() {
    let mut session = session();
    let mut tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    set_tool(&mut session, &mut tools, Tool::Eraser).unwrap();
    draw(&mut session, &tools, 20.0, 30.0);
    let layer = session.current_layer();
    assert!(matches!(ops(&session, layer)[1], Op::Erase { .. }));
    assert_eq!(session.undo_label(), Some("Erase"));
}

#[test]
fn each_preset_keeps_its_width_and_stabilizer_and_draws_with_its_brush() {
    let find = |id| *ugu_core::brush::find(id).unwrap();
    let mut session = session();
    let mut tools = Tools::default();
    tools.plain.pen.width = 11.0;
    tools.plain.pen.antialias = true;
    tools.choose_preset(session.pixel_mode(), Tool::Pen, find("soft-airbrush"));
    assert_eq!(tools.plain.pen.width, find("soft-airbrush").size);
    tools.plain.pen.stabilizer = 0.4;
    draw(&mut session, &tools, 10.0, 60.0);
    let brush = |session: &Session| {
        let layer = session.current_layer();
        let Some(&Op::Paint { stroke, .. } | &Op::Erase { stroke, .. }) =
            ops(session, layer).last()
        else {
            unreachable!("a stroke was drawn");
        };
        session.document().store.strokes[&stroke].brush
    };
    // The brush tool's antialiasing goes with every brush preset.
    let airbrush = Brush {
        antialias: true,
        ..find("soft-airbrush").brush
    };
    assert_eq!(brush(&session), airbrush);
    tools.choose_preset(session.pixel_mode(), Tool::Pen, find("ink-pen"));
    assert_eq!(
        (tools.plain.pen.width, tools.plain.pen.stabilizer),
        (11.0, 0.0)
    );
    tools.choose_preset(session.pixel_mode(), Tool::Pen, find("soft-airbrush"));
    assert_eq!(
        (tools.plain.pen.width, tools.plain.pen.stabilizer),
        (find("soft-airbrush").size, 0.4)
    );
    // An eraser takes its preset's.
    set_tool(&mut session, &mut tools, Tool::Eraser).unwrap();
    tools.choose_preset(session.pixel_mode(), Tool::Eraser, find("kneaded-eraser"));
    draw(&mut session, &tools, 20.0, 30.0);
    assert_eq!(brush(&session), find("kneaded-eraser").brush);
}

#[test]
fn a_brush_of_the_user_s_brings_its_tip_image_with_its_first_stroke() {
    let tip = ugu_core::ops::AssetId([6; 32]);
    let image = ugu_core::store::Asset {
        size: [2, 2],
        png: vec![1].into(),
    };
    let preset = ugu_core::brush::Preset {
        id: ugu_core::brush::PresetId::Mine(1),
        category: ugu_core::brush::Category::Mine,
        brush: Brush {
            tip: ugu_core::store::TipShape::Image {
                asset: tip,
                angle: 0.0,
                follow: false,
            },
            ..ugu_core::brush::find("soft-airbrush").unwrap().brush
        },
        size: 30.0,
    };
    let mut session = session();
    let mut tools = Tools::default();
    tools.mine.push(crate::MyBrush {
        preset,
        name: "Leaf".to_owned(),
        tip: image.clone(),
    });
    tools.choose_preset(session.pixel_mode(), Tool::Pen, preset);
    draw(&mut session, &tools, 10.0, 60.0);
    assert_eq!(session.document().store.assets.get(&tip), Some(&image));
    assert_eq!(session.document().validate(), Ok(()));
    // The second stroke finds it there.
    draw(&mut session, &tools, 20.0, 50.0);
    assert!(session.undo().unwrap());
    assert!(session.undo().unwrap());
    assert!(session.document().store.assets.is_empty());

    // As does the outline of a filled shape.
    tools.tool = Tool::Shape;
    tools.shape = ShapeSettings {
        shape: Shape::Rectangle,
        paint: ShapePaint::Both,
        ..ShapeSettings::DEFAULT
    };
    session.begin_shape(&tools, [10.0, 20.0]).unwrap();
    let outcome = session.end_shape([60.0, 70.0], Drag::default()).unwrap();
    assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
    assert_eq!(session.document().store.assets.get(&tip), Some(&image));
    assert_eq!(session.document().validate(), Ok(()));
    assert!(session.undo().unwrap());
    assert!(session.document().store.assets.is_empty());
}

fn custom_brush_tools() -> Tools {
    let tip = ugu_core::ops::AssetId([7; 32]);
    let preset = ugu_core::brush::Preset {
        id: ugu_core::brush::PresetId::Mine(4),
        category: ugu_core::brush::Category::Mine,
        brush: Brush {
            tip: ugu_core::store::TipShape::Image {
                asset: tip,
                angle: 0.0,
                follow: false,
            },
            ..ugu_core::brush::find("soft-airbrush").unwrap().brush
        },
        size: 30.0,
    };
    let mut tools = Tools::default();
    tools.mine.push(crate::MyBrush {
        preset,
        name: "Leaf".to_owned(),
        tip: ugu_core::store::Asset {
            size: [1, 1],
            png: vec![1].into(),
        },
    });
    tools.choose_preset(false, Tool::Pen, preset);
    tools
}

#[test]
fn brush_shortcuts_fall_back_after_deleting_a_custom_brush() {
    let mut tools = custom_brush_tools();
    let id = tools.plain.pen.preset.id;
    tools.recall_preset(false, true);
    tools.delete_mine(id);
    tools.recall_preset(false, false);
    assert_eq!(
        tools.plain.pen.preset.id,
        Tools::default().last_brush_preset
    );
}

#[test]
fn a_brush_of_the_user_s_turns_is_renamed_and_deleted_with_the_brush_in_use() {
    let mut tools = custom_brush_tools();
    let preset = tools.plain.pen.preset;
    let tip = preset.brush.tip_image().unwrap();
    tools.plain.pen.preset.brush.flow = 0.35;
    tools.turn_tip(preset.id, -90.0, true);
    assert_eq!(tools.plain.pen.preset.brush.flow, 0.35);
    let turned = ugu_core::store::TipShape::Image {
        asset: tip,
        angle: 270.0,
        follow: true,
    };
    assert_eq!(tools.mine[0].preset.brush.tip, turned);
    assert_eq!(tools.plain.pen.preset.brush.tip, turned);
    tools.rename_mine(preset.id, "Twig".to_owned());
    assert_eq!(tools.mine[0].name, "Twig");
    tools.delete_mine(preset.id);
    assert!(tools.mine.is_empty());
    assert_eq!(tools.plain.pen.preset, ugu_core::brush::BRUSHES[0]);
    assert!(!tools.plain.remembered.contains_key(&preset.id));
    tools.recall_preset(false, false);
    assert_eq!(
        tools.plain.pen.preset.id,
        Tools::default().last_brush_preset
    );
}

#[test]
fn strokes_get_different_seeds() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    draw(&mut session, &tools, 10.0, 60.0);
    let mut seeds: Vec<u64> = session
        .document()
        .store
        .strokes
        .values()
        .map(|stroke| stroke.seed)
        .collect();
    seeds.dedup();
    assert_eq!(seeds.len(), 2);
}

#[test]
fn layer_commands_keep_a_valid_current_layer() {
    let mut session = session();
    let first = session.current_layer();
    session.add_layer().unwrap();
    let second = session.current_layer();
    assert_ne!(first, second);
    assert_eq!(session.document().layers[1].id, second);

    assert!(matches!(
        session.move_layer(-1).unwrap(),
        Outcome::Committed(_)
    ));
    assert_eq!(session.document().layers[0].id, second);
    assert_eq!(session.move_layer(-1).unwrap(), Outcome::NoChange);

    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(session.document().layers.len(), 1);
    assert_eq!(session.current_layer(), first);

    session.redo().unwrap();
    session.select_layer(second).unwrap();
    session.remove_layer().unwrap();
    assert_eq!(session.current_layer(), first);
    assert_eq!(session.remove_layer().unwrap(), Outcome::NoChange);
}

#[test]
fn merging_down_makes_the_lower_layer_current() {
    let mut session = session();
    let tools = Tools::default();
    let lower = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.add_layer().unwrap();
    draw(&mut session, &tools, 10.0, 60.0);
    session.merge_down().unwrap();
    assert_eq!(session.current_layer(), lower);
    assert_eq!(session.document().layers.len(), 1);
    assert_eq!(session.undo_label(), Some("Merge down"));
}

#[test]
fn a_duplicate_draws_what_its_layer_does_right_above_it() {
    let mut session = session();
    let tools = Tools::default();
    let first = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.add_layer().unwrap();
    let source = session.current_layer();
    draw(&mut session, &tools, 20.0, 80.0);
    session
        .update_layer(source, "Layer opacity", |layer| {
            if let LayerKind::Paint(paint) = &mut layer.kind {
                paint.opacity = 0.5;
            }
        })
        .unwrap();
    session.select_layer(first).unwrap();
    session.select_layer(source).unwrap();

    session
        .duplicate_layer(|name| format!("{name} copy"))
        .unwrap();
    let copy = session.current_layer();
    let layers = &session.document().layers;
    assert_eq!(layers.len(), 3);
    assert_eq!(layers[2].id, copy);
    assert_eq!(layers[2].name, format!("{} copy", layers[1].name));
    assert_eq!(layers[2].kind, layers[1].kind);
    assert_eq!(ops(&session, copy), ops(&session, source));
    assert_eq!(session.undo_label(), Some("Duplicate layer"));

    // Drawing on the copy leaves the original as it was.
    draw(&mut session, &tools, 30.0, 90.0);
    assert_eq!(ops(&session, copy).len(), ops(&session, source).len() + 1);

    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(session.document().layers.len(), 2);
    assert_eq!(session.current_layer(), source);
}

#[test]
fn a_group_is_duplicated_with_its_children() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 40.0);
    session.add_group().unwrap();
    let group = session.document().layers[0].id;
    session.select_layer(group).unwrap();
    assert!(session.can_duplicate_layer());
    assert_ne!(
        session
            .duplicate_layer(|name| format!("{name} copy"))
            .unwrap(),
        Outcome::NoChange
    );
    let layers = &session.document().layers;
    assert_eq!(layers.len(), 2);
    let copy_group = session.current_layer();
    assert_ne!(copy_group, group);
    let LayerKind::Group(orig) = &session.document().layer(group).unwrap().kind else {
        panic!("expected group");
    };
    let LayerKind::Group(copy) = &session.document().layer(copy_group).unwrap().kind else {
        panic!("expected copied group");
    };
    assert_eq!(copy.children.len(), orig.children.len());
    assert_ne!(copy.children[0].id, orig.children[0].id);
    assert_eq!(
        ops(&session, copy.children[0].id),
        ops(&session, orig.children[0].id)
    );
    session.undo().unwrap();
    assert_eq!(session.document().layers.len(), 1);
    assert_eq!(session.document().layers[0].id, group);
}

#[test]
fn a_duplicates_name_is_cut_to_the_limit() {
    let mut session = session();
    let source = session.current_layer();
    session
        .update_layer(source, "Rename layer", |layer| {
            layer.name = "가".repeat(limits::LAYER_NAME_CHARS);
        })
        .unwrap();
    session
        .duplicate_layer(|name| format!("{name} copy"))
        .unwrap();
    let copy = session.document().layer(session.current_layer()).unwrap();
    assert_eq!(copy.name, "가".repeat(limits::LAYER_NAME_CHARS));
}

#[test]
fn whatever_adds_a_layer_names_it_with_the_windows_namer() {
    use crate::Named as Kind;
    fn namer(kind: Kind, number: u32) -> String {
        format!("{kind:?} no. {number}")
    }
    let mut session = session();
    session.set_namer(namer);
    let name = |session: &Session, id: LayerId| session.document().layer(id).unwrap().name.clone();
    session.add_layer().unwrap();
    let layer = session.current_layer();
    assert_eq!(name(&session, layer), namer(Kind::Layer, layer.0));
    session.add_group().unwrap();
    let group = session.document().position(layer).unwrap().0.unwrap();
    assert_eq!(name(&session, group), "Group no. 1");
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    assert_eq!(name(&session, folder), "AnimationFolder no. 1");
    session.set_frame(6).unwrap();
    session.new_cel().unwrap();
    let cel = session.current_layer();
    assert_eq!(name(&session, cel), namer(Kind::Cel, cel.0));

    let mut session = Session::new(Document::new([200, 100]), false);
    session.set_namer(namer);
    draw(&mut session, &Tools::default(), 10.0, 150.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20.0, 30.0],
        [80.0, 70.0],
        Combine::Replace,
    );
    let clip = session.copy().unwrap();
    session.paste(&clip).unwrap();
    let pasted = session.current_layer();
    assert_eq!(name(&session, pasted), namer(Kind::Layer, pasted.0));
}

#[test]
fn an_unchanged_property_is_no_edit() {
    let mut session = session();
    let layer = session.current_layer();
    let revision = session.revision();
    assert_eq!(
        session
            .update_layer(layer, "Opacity", |layer| layer.visible = true)
            .unwrap(),
        Outcome::NoChange
    );
    assert_eq!(session.revision(), revision);
    let wobble = session.document().wobble;
    assert_eq!(
        session.set_animation(30, 25.0, wobble).unwrap(),
        Outcome::NoChange
    );
    assert!(matches!(
        session.set_animation(12, 12.0, wobble).unwrap(),
        Outcome::Committed(_)
    ));
}

#[test]
fn saving_marks_the_state_not_whatever_came_after() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    let saved = session.state();
    draw(&mut session, &tools, 10.0, 60.0);
    session.mark_saved(saved);
    assert!(session.is_dirty());
    session.undo().unwrap();
    assert!(!session.is_dirty());
}

/// Pen-up on a document like fixture ④ (20,000 short strokes, at the
/// operation limit less one): `cargo test --release -p ugu-session
/// pen_up_cost -- --ignored --nocapture`.
#[test]
#[ignore = "measurement"]
fn pen_up_cost_on_a_large_document() {
    let mut document = Document::new([2048, 2048]);
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        unreachable!()
    };
    for index in 0..19_900u32 {
        let id = ugu_core::ops::StrokeId(index);
        let points: Vec<Point> = (0..6)
            .map(|step| Point {
                x: (index % 2000) as f32 + step as f32,
                y: (index / 10) as f32,
                pressure: 1.0,
            })
            .collect();
        document.store.strokes.insert(
            id,
            Stroke {
                pattern: None,
                points: Arc::from(points),
                color: Rgba8([0, 0, 0, 255]),
                width: 4.0,
                brush: Brush {
                    engine: BrushEngine::Line,
                    opacity: 1.0,
                    hardness: 1.0,
                    antialias: true,
                    size_dynamics: 0.8,
                    wobble_scale: 1.0,
                    ..Brush::default()
                },
                seed: u64::from(index),
            },
        );
        paint.ops.push(Op::Paint {
            stroke: id,
            clip: None,
        });
    }
    let mut session = Session::new(document, true);
    let tools = Tools::default();
    let mut times = Vec::new();
    for round in 0..100 {
        let y = f64::from(round) * 10.0;
        session.begin_stroke(&tools, at(10.0, y, 0.0)).unwrap();
        for step in 1..200 {
            session.extend_stroke(at(10.0 + f64::from(step) * 3.0, y, f64::from(step) * 4.0));
        }
        let started = std::time::Instant::now();
        session.end_stroke(at(620.0, y, 900.0)).unwrap();
        times.push(started.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "pen-up: n={} p50={:.3} ms p95={:.3} ms max={:.3} ms",
        times.len(),
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        times[times.len() - 1]
    );
}

/// Undoes one step and checks it gives `before`, then redoes it.
fn one_step(session: &mut Session, before: &Document) {
    let after = session.document().clone();
    session.undo().unwrap();
    assert_eq!(session.document(), before);
    session.redo().unwrap();
    assert_eq!(session.document(), &after);
}

#[test]
fn group_commands_are_one_undo_step_each() {
    let mut session = session();
    let tools = Tools::default();
    let bottom = session.current_layer();
    session.add_layer().unwrap();
    let middle = session.current_layer();
    session.add_layer().unwrap();
    let top = session.current_layer();

    session.select_layer(middle).unwrap();
    let before = session.document().clone();
    session.add_group().unwrap();
    assert_eq!(session.undo_label(), Some("Add layer group"));
    one_step(&mut session, &before);
    let group = session.document().layers[1].id;
    assert_eq!(session.document().layers[1].name, "Group 1");
    assert_eq!(session.document().position(middle), Some((Some(group), 0)));
    assert_eq!(session.current_layer(), middle);
    // Alone in its group, it has nowhere to move.
    assert_eq!(session.move_layer(1).unwrap(), Outcome::NoChange);

    session.select_layer(top).unwrap();
    let before = session.document().clone();
    session.move_to_group(Some(group)).unwrap();
    one_step(&mut session, &before);
    assert_eq!(session.document().position(top), Some((Some(group), 1)));
    let before = session.document().clone();
    session.move_layer(-1).unwrap();
    one_step(&mut session, &before);
    assert_eq!(session.document().position(top), Some((Some(group), 0)));
    let before = session.document().clone();
    session.move_to_group(None).unwrap();
    one_step(&mut session, &before);
    assert_eq!(session.document().position(top), Some((None, 2)));

    session.select_layer(group).unwrap();
    assert_eq!(
        session.begin_stroke(&tools, at(10.0, 10.0, 0.0)),
        Err(StrokeRefused::NoLayer)
    );
    let before = session.document().clone();
    session.ungroup().unwrap();
    assert_eq!(session.current_layer(), middle);
    one_step(&mut session, &before);
    let order: Vec<LayerId> = session
        .document()
        .layers
        .iter()
        .map(|layer| layer.id)
        .collect();
    assert_eq!(order, [bottom, middle, top]);
    session.undo().unwrap();
    assert_eq!(
        session.document().layer(group).map(|layer| layer.id),
        Some(group)
    );
}

#[test]
fn layers_in_a_group_merge_and_move_among_their_siblings() {
    let mut session = session();
    let tools = Tools::default();
    session.add_group().unwrap();
    let lower = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.add_layer().unwrap();
    let upper = session.current_layer();
    draw(&mut session, &tools, 20.0, 70.0);
    let (group, index) = session.document().position(upper).unwrap();
    assert_eq!(index, 1);
    assert!(group.is_some());
    assert_eq!(session.move_layer(1).unwrap(), Outcome::NoChange);
    session.merge_down().unwrap();
    assert_eq!(session.current_layer(), lower);
    assert_eq!(session.document().position(lower), Some((group, 0)));
}

#[test]
fn the_last_paint_layer_is_not_removed_even_with_its_group() {
    let mut session = session();
    let _tools = Tools::default();
    let only = session.current_layer();
    session.add_group().unwrap();
    let group = session.document().layers[0].id;
    session.select_layer(group).unwrap();
    assert_eq!(session.remove_layer().unwrap(), Outcome::NoChange);
    session.select_layer(only).unwrap();
    assert_eq!(session.remove_layer().unwrap(), Outcome::NoChange);
    // Added beside the group, not in it.
    session.select_layer(group).unwrap();
    session.add_layer().unwrap();
    session.select_layer(group).unwrap();
    session.remove_layer().unwrap();
    assert_eq!(session.document().layers.len(), 1);
    assert!(matches!(
        session
            .document()
            .layer(session.current_layer())
            .map(|layer| &layer.kind),
        Some(LayerKind::Paint(_))
    ));
}

fn drag(
    session: &mut Session,
    kind: ShapeKind,
    from: [f64; 2],
    to: [f64; 2],
    how: Combine,
) -> bool {
    drag_with(session, &Tools::default(), kind, from, to, how)
}

fn drag_with(
    session: &mut Session,
    tools: &Tools,
    kind: ShapeKind,
    from: [f64; 2],
    to: [f64; 2],
    how: Combine,
) -> bool {
    session.begin_selection(kind, from, how);
    session.extend_selection([(from[0] + to[0]) / 2.0, from[1]]);
    session.end_selection(tools, to).unwrap()
}

/// Changes the tool as the window does: what is pending is applied first.
fn set_tool(session: &mut Session, tools: &mut Tools, tool: Tool) -> Result<(), EditError> {
    if tool != tools.tool {
        session.settle()?;
        tools.tool = tool;
    }
    Ok(())
}

/// The colour history after what the session used, as the window keeps it.
fn colors(session: &mut Session, tools: &mut Tools) -> Vec<Rgba8> {
    for color in session.take_used_colors() {
        tools.colors.record(color);
    }
    tools.colors.colors().to_vec()
}

fn selected(session: &Session) -> Option<[i32; 4]> {
    session.selection().map(|selection| selection.mask().bounds)
}

#[test]
fn intersect_and_reselect_follow_undo_and_redo() {
    let mut s = session();
    assert!(!s.can_reselect());
    assert!(drag(
        &mut s,
        ShapeKind::Rectangle,
        [10., 10.],
        [30., 30.],
        Combine::Replace
    ));
    assert!(drag(
        &mut s,
        ShapeKind::Rectangle,
        [20., 20.],
        [40., 40.],
        Combine::Intersect
    ));
    let overlap = Some([20, 20, 10, 10]);
    assert_eq!(selected(&s), overlap);
    s.deselect().unwrap();
    assert!(s.can_reselect());
    assert!(s.reselect().unwrap());
    assert_eq!(selected(&s), overlap);
    s.undo().unwrap();
    assert_eq!(selected(&s), None);
    s.redo().unwrap();
    assert_eq!(selected(&s), overlap);
    for _ in 0..3 {
        s.undo().unwrap();
    }
    assert_eq!(selected(&s), Some([10, 10, 20, 20]));
    assert!(!s.can_reselect());
}

#[test]
fn intersecting_with_empty_pixels_clears_the_selection_in_one_step() {
    let mut s = session();
    let t = Tools::default();
    let layer = s.current_layer();
    let empty = vec![[0; 4]; 200 * 100];
    s.select_all().unwrap();
    let all = s.selection().cloned();
    // A missing reference is a read failure, not an empty shape.
    assert_eq!(
        s.wand(&t, [10., 10.], Combine::Intersect, None),
        Err(FillError::NoReference)
    );
    assert_eq!(s.selection(), all.as_ref());
    let mut check_empty = |select: &dyn Fn(&mut Session, Combine) -> bool| {
        for mode in [Combine::Add, Combine::Subtract, Combine::Intersect] {
            assert_eq!(select(&mut s, mode), mode == Combine::Intersect, "{mode:?}");
        }
        assert!(s.selection().is_none());
        assert!(s.undo().unwrap());
        assert_eq!(s.selection(), all.as_ref());
        assert!(s.redo().unwrap());
        assert!(s.selection().is_none());
        s.undo().unwrap();
    };
    check_empty(&|s, mode| s.wand(&t, [-1., -1.], mode, Some(&empty)).unwrap());
    check_empty(&|s, mode| drag(s, ShapeKind::Rectangle, [-10., -10.], [-1., -1.], mode));
    check_empty(&|s, mode| s.select_drawn(layer, mode, Some(&empty)).unwrap());
    assert_eq!(
        s.wand(&t, [41., 50.], Combine::Intersect, Some(&boxed())),
        Err(FillError::NothingThere)
    );
    assert!(s.selection().is_none());
}

#[test]
fn shapes_replace_add_and_subtract_one_undo_step_each() {
    let mut session = session();
    assert!(drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace
    ));
    assert_eq!(selected(&session), Some([10, 10, 20, 10]));
    assert_eq!(session.undo_label(), Some("Select area"));
    assert!(drag(
        &mut session,
        ShapeKind::Rectangle,
        [30.0, 10.0],
        [50.0, 20.0],
        Combine::Add
    ));
    assert_eq!(selected(&session), Some([10, 10, 40, 10]));
    assert_eq!(session.undo_label(), Some("Add to selection"));
    assert!(drag(
        &mut session,
        ShapeKind::Ellipse,
        [0.0, 0.0],
        [20.0, 30.0],
        Combine::Subtract
    ));
    assert_eq!(session.undo_label(), Some("Subtract from selection"));
    assert!(!session.selection().unwrap().mask().contains(12, 15));
    let revision = session.revision();
    session.undo().unwrap();
    assert_eq!(selected(&session), Some([10, 10, 40, 10]));
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(selected(&session), None);
    assert_eq!(session.revision(), revision);
}

#[test]
fn a_click_deselects_when_replacing_and_does_nothing_otherwise() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    assert!(!drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 5.0],
        [5.0, 5.0],
        Combine::Add
    ));
    assert!(!drag(
        &mut session,
        ShapeKind::Freehand,
        [5.0, 5.0],
        [5.2, 5.0],
        Combine::Subtract
    ));
    assert!(selected(&session).is_some());
    assert!(drag(
        &mut session,
        ShapeKind::Ellipse,
        [5.0, 5.0],
        [5.0, 5.0],
        Combine::Replace
    ));
    assert_eq!(selected(&session), None);
    assert_eq!(session.undo_label(), Some("Deselect"));
    // With nothing selected, a click records nothing.
    assert!(!drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 5.0],
        [5.0, 5.0],
        Combine::Replace
    ));
}

#[test]
fn a_freehand_loop_takes_points_a_pixel_apart_and_stays_on_the_canvas() {
    let mut session = session();
    let tools = Tools::default();
    session.begin_selection(ShapeKind::Freehand, [-20.0, 10.0], Combine::Replace);
    assert!(!session.extend_selection([-19.0, 10.4]));
    for point in [[60.0, 10.0], [60.0, 300.0], [10.0, 60.0]] {
        assert!(session.extend_selection(point));
    }
    let lasso = session.lasso().unwrap();
    assert_eq!(lasso.points[0], [0.0, 10.0]);
    assert_eq!(lasso.points[2], [60.0, 100.0]);
    assert!(session.end_selection(&tools, [10.0, 60.0]).unwrap());
    assert!(session.lasso().is_none());
    assert!(session.selection().unwrap().mask().contains(30, 30));
}

#[test]
fn escape_drops_the_shape_being_dragged_before_the_selection() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    session.begin_selection(ShapeKind::Rectangle, [0.0, 0.0], Combine::Replace);
    session.extend_selection([50.0, 50.0]);
    assert!(session.escape());
    assert!(session.lasso().is_none());
    assert_eq!(selected(&session), Some([10, 10, 20, 10]));
    assert_eq!(session.undo_label(), Some("Select area"));
    assert!(session.escape());
    assert_eq!(selected(&session), None);
    assert_eq!(session.undo_label(), Some("Deselect"));
    assert!(!session.escape());
}

#[test]
fn select_all_and_invert_cover_the_canvas() {
    let mut session = session();
    assert!(!session.invert_selection().unwrap());
    assert!(session.select_all().unwrap());
    assert_eq!(selected(&session), Some([0, 0, 200, 100]));
    assert!(session.invert_selection().unwrap());
    assert_eq!(selected(&session), None);
    assert_eq!(session.undo_label(), Some("Invert selection"));
    session.undo().unwrap();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [0.0, 0.0],
        [100.0, 100.0],
        Combine::Replace,
    );
    session.invert_selection().unwrap();
    assert_eq!(selected(&session), Some([100, 0, 100, 100]));
}

#[test]
fn strokes_in_a_selection_are_cut_to_it_sharing_one_stored_mask() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20.0, 0.0],
        [40.0, 100.0],
        Combine::Replace,
    );
    draw(&mut session, &tools, 10.0, 60.0);
    set_tool(&mut session, &mut tools, Tool::Eraser).unwrap();
    draw(&mut session, &tools, 10.0, 60.0);
    let clips: Vec<_> = ops(&session, layer)
        .iter()
        .map(|op| match op {
            Op::Paint { clip, .. } | Op::Erase { clip, .. } => *clip,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(clips[0], None);
    assert!(clips[1].is_some());
    assert_eq!(clips[1], clips[2]);
    assert_eq!(session.document().store.masks.len(), 1);
    // Undoing the strokes takes the mask with them.
    session.undo().unwrap();
    session.undo().unwrap();
    assert!(session.document().store.masks.is_empty());
    // A selection of everything cuts nothing.
    session.select_all().unwrap();
    set_tool(&mut session, &mut tools, Tool::Pen).unwrap();
    draw(&mut session, &tools, 10.0, 60.0);
    assert!(matches!(
        ops(&session, layer).last(),
        Some(Op::Paint { clip: None, .. })
    ));
}

#[test]
fn the_selection_stays_across_layers_and_follows_canvas_changes() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20.0, 10.0],
        [40.0, 30.0],
        Combine::Replace,
    );
    session.add_layer().unwrap();
    assert_eq!(selected(&session), Some([20, 10, 20, 20]));
    session.crop_canvas([-10, 5], [150, 80]).unwrap();
    assert_eq!(selected(&session), Some([10, 15, 20, 20]));
    session
        .resample_image([300, 160], Sampling::Smooth)
        .unwrap();
    assert_eq!(selected(&session), Some([20, 30, 40, 40]));
    session.undo().unwrap();
    session.undo().unwrap();
    assert_eq!(selected(&session), Some([20, 10, 20, 20]));
    // A crop that leaves it off the canvas drops it, and undo brings it back.
    session.crop_canvas([-100, 0], [50, 50]).unwrap();
    assert_eq!(selected(&session), None);
    session.undo().unwrap();
    assert_eq!(selected(&session), Some([20, 10, 20, 20]));
}

/// A 200×100 reference: transparent with an opaque box outline around
/// x 40..120, y 20..80, two pixels thick.
fn boxed() -> Vec<[u8; 4]> {
    let mut pixels = vec![[0; 4]; 200 * 100];
    for y in 20..80 {
        for x in 40..120 {
            if !(42..118).contains(&x) || !(22..78).contains(&y) {
                pixels[y * 200 + x] = [0, 0, 0, 255];
            }
        }
    }
    pixels
}

fn fills(session: &Session, layer: LayerId) -> Vec<(MaskId, Rgba8, bool, Option<MaskId>)> {
    ops(session, layer)
        .into_iter()
        .filter_map(|op| match op {
            Op::Fill {
                coverage,
                color,
                antialias,
                clip,
                ..
            } => Some((coverage, color, antialias, clip)),
            _ => None,
        })
        .collect()
}

#[test]
fn the_wand_selects_the_area_clicked_and_combines_like_a_shape() {
    let mut session = session();
    let mut tools = Tools::default();
    let reference = boxed();
    let read = Some(reference.as_slice());
    assert_eq!(
        session.wand(&tools, [60.0, 50.0], Combine::Replace, read),
        Ok(true)
    );
    assert_eq!(selected(&session), Some([42, 22, 76, 56]));
    assert_eq!(session.undo_label(), Some("Select area"));
    // The outside, added, rings the box.
    assert_eq!(
        session.wand(&tools, [5.0, 5.0], Combine::Add, read),
        Ok(true)
    );
    assert_eq!(selected(&session), Some([0, 0, 200, 100]));
    assert_eq!(
        session.wand(&tools, [60.0, 50.0], Combine::Subtract, read),
        Ok(true)
    );
    assert!(!session.selection().unwrap().mask().contains(60, 50));
    // On a line nothing is found: replacing deselects and says why, adding
    // keeps the selection.
    assert_eq!(
        session.wand(&tools, [40.5, 50.0], Combine::Add, read),
        Err(FillError::NothingThere)
    );
    assert!(session.selection().is_some());
    assert_eq!(
        session.wand(&tools, [40.5, 50.0], Combine::Replace, read),
        Err(FillError::NothingThere)
    );
    assert!(session.selection().is_none());
    assert_eq!(
        session.wand(&tools, [60.0, 50.0], Combine::Replace, None),
        Err(FillError::NoReference)
    );
    // Off the canvas, as a click with the selection tool.
    session
        .wand(&tools, [60.0, 50.0], Combine::Replace, read)
        .unwrap();
    assert_eq!(
        session.wand(&tools, [-3.0, 50.0], Combine::Replace, read),
        Ok(true)
    );
    assert!(session.selection().is_none());
    // Colour comparison with a tolerance passes the line.
    tools.fill.by_colour = true;
    tools.fill.tolerance = 255;
    session
        .wand(&tools, [60.0, 50.0], Combine::Replace, read)
        .unwrap();
    assert_eq!(selected(&session), Some([0, 0, 200, 100]));
}

#[test]
fn a_layer_s_drawn_pixels_are_selected_added_and_subtracted() {
    let mut session = session();
    let layer = session.current_layer();
    let reference = boxed();
    let read = Some(reference.as_slice());
    assert_eq!(
        session.select_drawn(layer, Combine::Replace, read),
        Ok(true)
    );
    assert_eq!(selected(&session), Some([40, 20, 80, 60]));
    let mask = session.selection().unwrap().mask().clone();
    // The 2 pixel line alone, not what it goes around.
    assert!(mask.contains(41, 50) && !mask.contains(60, 50));
    assert_eq!(session.undo_label(), Some("Select layer"));
    assert_eq!(
        session.select_drawn(layer, Combine::Replace, read),
        Ok(false)
    );
    // Taken away from a rectangle over its left half, and added back.
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [30.0, 10.0],
        [80.0, 90.0],
        Combine::Replace,
    );
    assert_eq!(
        session.select_drawn(layer, Combine::Subtract, read),
        Ok(true)
    );
    let mask = session.selection().unwrap().mask().clone();
    assert!(!mask.contains(41, 50) && mask.contains(60, 50) && mask.contains(35, 50));
    assert_eq!(session.undo_label(), Some("Subtract from selection"));
    assert_eq!(session.select_drawn(layer, Combine::Add, read), Ok(true));
    assert_eq!(selected(&session), Some([30, 10, 90, 80]));
    // A layer with nothing drawn: nothing to add, and replacing deselects.
    let empty = vec![[0u8; 4]; 200 * 100];
    assert_eq!(
        session.select_drawn(layer, Combine::Add, Some(&empty)),
        Ok(false)
    );
    assert_eq!(
        session.select_drawn(layer, Combine::Replace, Some(&empty)),
        Ok(true)
    );
    assert!(session.selection().is_none());
    // A group has no pixels of its own to read.
    assert_eq!(
        session.select_drawn(layer, Combine::Replace, None),
        Err(FillError::NoLayer)
    );
}

#[test]
fn the_transparent_colour_makes_the_brush_and_shapes_erase() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.take_used_colors();
    tools.transparent = true;
    tools.color = Rgba8([200, 30, 30, 255]);
    draw(&mut session, &tools, 20.0, 40.0);
    assert!(matches!(
        ops(&session, layer)[..],
        [Op::Paint { .. }, Op::Erase { .. }]
    ));
    assert_eq!(session.undo_label(), Some("Erase"));
    // In the brush's own shape and size, and its colour is not one used.
    let erased = strokes_on(&session, layer).pop().unwrap();
    let pen = tools.stroke(false);
    assert_eq!(
        (erased.width, erased.brush.tip),
        (pen.width, pen.preset.brush.tip)
    );
    assert!(session.take_used_colors().is_empty());
    tools.tool = Tool::Shape;
    session.begin_shape(&tools, [100.0, 20.0]).unwrap();
    session
        .end_shape([150.0, 60.0], Default::default())
        .unwrap();
    assert!(matches!(
        ops(&session, layer)[..],
        [Op::Paint { .. }, Op::Erase { .. }, Op::Erase { .. }]
    ));
    // Picking a colour from the canvas ends it.
    assert!(tools.pick_color([200, 30, 30, 255]));
    assert!(!tools.transparent);
}

#[test]
fn the_bucket_fills_the_area_clicked_once_and_only_inside_the_selection() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    let reference = boxed();
    let read = Some(reference.as_slice());
    tools.color = Rgba8([200, 30, 30, 255]);
    assert!(matches!(
        session.bucket(&tools, [60.0, 50.0], read),
        Ok(Outcome::Committed(_))
    ));
    let [(coverage, color, antialias, clip)] = fills(&session, layer)[..] else {
        panic!("one fill");
    };
    assert_eq!(
        (color, antialias, clip),
        (Rgba8([200, 30, 30, 255]), true, None)
    );
    // Behind the 2 pixel line around it, and under its inner half.
    assert!(matches!(
        ops(&session, layer)[..],
        [Op::Fill { behind: true, .. }]
    ));
    assert_eq!(
        session.document().store.masks[&coverage].bounds,
        [41, 21, 78, 58]
    );
    assert_eq!(session.undo_label(), Some("Fill"));
    assert!(session.undo().unwrap());
    assert!(fills(&session, layer).is_empty());
    assert!(session.document().store.masks.is_empty());
    // Matched by colour, it replaces what it covers and stops at the line.
    tools.fill.by_colour = true;
    session.bucket(&tools, [60.0, 50.0], read).unwrap();
    let [
        Op::Fill {
            coverage,
            behind: false,
            ..
        },
    ] = ops(&session, layer)[..]
    else {
        panic!("one fill over what is there");
    };
    assert_eq!(
        session.document().store.masks[&coverage].bounds,
        [42, 22, 76, 56]
    );
    session.undo().unwrap();
    tools.fill.by_colour = false;
    // With a selection, a click outside it fills nothing; inside, the fill
    // is cut to it.
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [50.0, 30.0],
        [90.0, 70.0],
        Combine::Replace,
    );
    assert_eq!(
        session.bucket(&tools, [10.0, 10.0], read),
        Err(FillError::OutsideSelection)
    );
    session.bucket(&tools, [60.0, 50.0], read).unwrap();
    let [(coverage, _, _, Some(clip))] = fills(&session, layer)[..] else {
        panic!("one fill cut to the selection");
    };
    assert_ne!(coverage, clip);
    assert_eq!(
        &session.document().store.masks[&clip],
        session.selection().unwrap().mask()
    );
    assert_eq!(
        session.bucket(&tools, [41.0, 50.0], read),
        Err(FillError::OutsideSelection)
    );
    session.deselect().unwrap();
    assert_eq!(
        session.bucket(&tools, [41.0, 50.0], read),
        Err(FillError::NothingThere)
    );
    assert_eq!(
        session.bucket(&tools, [300.0, 50.0], read),
        Ok(Outcome::NoChange)
    );
    session
        .update_layer(layer, "Hide layer", |layer| layer.visible = false)
        .unwrap();
    assert_eq!(
        session.bucket(&tools, [60.0, 50.0], read),
        Err(FillError::HiddenLayer)
    );
}

/// `pixels`, 200 wide, with the two columns from `x` open for `gap` rows
/// from y 50.
fn opened(mut pixels: Vec<[u8; 4]>, x: usize, gap: usize) -> Vec<[u8; 4]> {
    for y in 50..50 + gap {
        pixels[y * 200 + x..][..2].fill([0; 4]);
    }
    pixels
}

#[test]
fn the_wand_and_the_bucket_stay_inside_lines_open_no_wider_than_the_gap() {
    let mut session = session();
    let layer = session.current_layer();
    for gap in [1, 2, 6] {
        let reference = opened(boxed(), 118, usize::from(gap));
        let read = Some(reference.as_slice());
        let mut tools = Tools::default();
        // The gap closed from the start covers a break of a pixel or two.
        if gap > tools.fill.gap {
            tools.fill.gap = gap;
        }
        for by_colour in [false, true] {
            tools.fill.by_colour = by_colour;
            session
                .wand(&tools, [60.0, 50.0], Combine::Replace, read)
                .unwrap();
            // The inside and the inner half of the opening.
            assert_eq!(
                selected(&session),
                Some([42, 22, 77, 56]),
                "an opening of {gap}, by colour {by_colour}"
            );
        }
        session.deselect().unwrap();
        tools.fill.by_colour = false;
        session.bucket(&tools, [60.0, 50.0], read).unwrap();
        let [(coverage, ..)] = fills(&session, layer)[..] else {
            panic!("one fill");
        };
        // Under the line as around a closed box.
        assert_eq!(
            session.document().store.masks[&coverage].bounds,
            [41, 21, 78, 58],
            "an opening of {gap}"
        );
        assert!(session.undo().unwrap());
        // Without closing gaps, or through an opening wider than the gap by
        // two pixels, the area is everything around the lines.
        for (gap, reference) in [
            (0, reference.clone()),
            (gap, opened(boxed(), 118, usize::from(gap) + 2)),
        ] {
            tools.fill.gap = gap;
            session
                .wand(&tools, [60.0, 50.0], Combine::Replace, Some(&reference))
                .unwrap();
            assert_eq!(selected(&session), Some([0, 0, 200, 100]));
            session.deselect().unwrap();
        }
    }
}

#[test]
fn the_ruler_closes_the_gaps_of_the_mirrored_area_too() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    let reference = opened(opened(two_boxes(), 20, 1), 178, 1);
    mirrored(&mut session);
    session
        .bucket(&tools, [40.0, 50.0], Some(&reference))
        .unwrap();
    let [(coverage, ..)] = fills(&session, layer)[..] else {
        panic!("one fill");
    };
    let mask = &session.document().store.masks[&coverage];
    assert_eq!(mask.bounds, [21, 21, 158, 58]);
    assert!(!mask.contains(100, 50), "nothing between the boxes");
}

#[test]
fn an_outside_border_is_one_fill_and_preserves_the_selection() {
    use ugu_core::selection::{Border, BorderPosition};
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    let border = Border {
        position: BorderPosition::Outside,
        width: 3,
        round: true,
    };
    assert_eq!(
        session.outline_selection(&tools, border),
        Err(FillError::NoSelection)
    );
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20.0, 20.0],
        [80.0, 70.0],
        Combine::Replace,
    );
    let before = session.selection().cloned();
    session.outline_selection(&tools, border).unwrap();
    let [(coverage, _, _, None)] = fills(&session, layer)[..] else {
        panic!("one unclipped fill")
    };
    let mask = &session.document().store.masks[&coverage];
    assert!(mask.contains(17, 30));
    assert!(!mask.contains(20, 30));
    assert_eq!(session.selection(), before.as_ref());
    assert!(session.undo().unwrap());
    assert!(fills(&session, layer).is_empty());
    assert_eq!(session.selection(), before.as_ref());
}

#[test]
fn filling_the_selection_or_a_painted_shape_is_one_fill_cut_to_the_selection() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    assert_eq!(session.fill_selection(&tools), Err(FillError::NoSelection));
    drag(
        &mut session,
        ShapeKind::Ellipse,
        [20.0, 20.0],
        [80.0, 70.0],
        Combine::Replace,
    );
    session.fill_selection(&tools).unwrap();
    let [(coverage, _, _, Some(clip))] = fills(&session, layer)[..] else {
        panic!("one fill cut to the selection");
    };
    // The selection is stored once, for both.
    assert_eq!(coverage, clip);
    assert_eq!(session.document().store.masks.len(), 1);
    session.select_all().unwrap();
    session.fill_selection(&tools).unwrap();
    assert!(matches!(fills(&session, layer)[1], (_, _, _, None)));
    // Painting fills the shape and leaves the selection as it was.
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [50.0, 50.0],
        Combine::Replace,
    );
    let before = session.selection().cloned();
    tools.lasso_paints = true;
    assert!(drag_with(
        &mut session,
        &tools,
        ShapeKind::Rectangle,
        [30.0, 30.0],
        [90.0, 90.0],
        Combine::Replace
    ));
    assert_eq!(session.selection().cloned(), before);
    let (coverage, _, _, clip) = fills(&session, layer)[2];
    assert_eq!(
        session.document().store.masks[&coverage].bounds,
        [30, 30, 60, 60]
    );
    assert_eq!(
        session.document().store.masks[&clip.unwrap()],
        *before.unwrap().mask()
    );
    assert_eq!(session.undo_label(), Some("Fill"));
    // A click paints nothing.
    assert!(!drag_with(
        &mut session,
        &tools,
        ShapeKind::Rectangle,
        [30.0, 30.0],
        [30.2, 30.2],
        Combine::Replace
    ));
    assert_eq!(fills(&session, layer).len(), 3);
}

fn transforms(session: &Session, layer: LayerId) -> Vec<Op> {
    ops(session, layer)
        .into_iter()
        .filter(|op| {
            matches!(
                op,
                Op::TransformSelection { .. } | Op::ClearSelection { .. }
            )
        })
        .collect()
}

#[test]
fn free_transform_preserves_the_selected_pixels_and_their_holes() {
    for perspective in [false, true] {
        let mut s = session();
        drag(
            &mut s,
            ShapeKind::Ellipse,
            [1., 1.],
            [9., 9.],
            Combine::Replace,
        );
        if perspective {
            drag(
                &mut s,
                ShapeKind::Rectangle,
                [3., 3.],
                [6., 6.],
                Combine::Subtract,
            );
            drag(
                &mut s,
                ShapeKind::Rectangle,
                [12., 5.],
                [15., 8.],
                Combine::Add,
            );
        }
        let original = s.selection().unwrap().clone();
        s.begin_free_transform().unwrap();
        let p = s.pending().unwrap();
        let [l, t, w, h] = p.bounds();
        let corners = if perspective {
            [[15., 4.], [37., 2.], [40., 21.], [13., 15.]]
        } else {
            p.display_corners().map(|[x, y]| [x + 6., y])
        };
        assert!(s.set_free_corners(corners));
        s.apply_transform().unwrap();
        let inv = ugu_core::ops::Homography::from_rect_to_quad([l, t, l + w, t + h], corners)
            .unwrap()
            .inverse()
            .unwrap();
        let moved = s.selection().unwrap().mask().clone();
        for y in 0..100 {
            for x in 0..200 {
                let expected =
                    inv.apply([x as f64 + 0.5, y as f64 + 0.5])
                        .is_some_and(|[sx, sy]| {
                            original
                                .mask()
                                .contains(sx.floor() as i32, sy.floor() as i32)
                        });
                assert_eq!(moved.contains(x, y), expected, "at {x},{y}");
            }
        }
        s.delete_selected().unwrap();
        let Some(Op::ClearSelection { mask }) = ops(&s, s.current_layer()).last().cloned() else {
            panic!("delete")
        };
        assert_eq!(s.document().store.masks[&mask], moved);
        s.undo().unwrap();
        s.undo().unwrap();
        assert_eq!(s.selection(), Some(&original));
    }
}

#[test]
fn free_transform_flips_swap_the_corners_of_the_current_quad() {
    for horizontal in [true, false] {
        let mut s = session();
        s.select_all().unwrap();
        s.begin_free_transform().unwrap();
        let quad = [[1., 5.], [175., 0.], [160., 92.], [10., 98.]];
        assert!(s.set_free_corners(quad));
        let [tl, tr, br, bl] = quad;
        let flipped = if horizontal {
            [tr, tl, bl, br]
        } else {
            [bl, br, tr, tl]
        };
        s.flip(horizontal).unwrap();
        assert_eq!(s.pending().unwrap().display_corners(), flipped);
        s.flip(horizontal).unwrap();
        assert_eq!(s.pending().unwrap().display_corners(), quad);
        s.flip(horizontal).unwrap();
        assert!(matches!(s.apply_transform(), Ok(Outcome::Committed(_))));
        let Some(Op::FreeTransform { corners, .. }) = ops(&s, s.current_layer()).last().cloned()
        else {
            panic!("free")
        };
        for (a, b) in corners
            .into_iter()
            .flatten()
            .zip(flipped.into_iter().flatten())
        {
            assert!((a - b).abs() < 1e-9);
        }
    }
}

#[test]
fn whole_layer_free_transform_with_steep_perspective_does_not_cross_horizon() {
    // Ink sits near the center of the canvas; tilting the top edge sharply puts
    // the vanishing line inside the canvas well above the artwork.
    let mut s = session();
    let ink = [80, 40, 110, 80];
    assert!(s.begin_layer_free_transform(ink).unwrap());
    let trapezoid = [[92.0, 40.0], [98.0, 40.0], [110.0, 80.0], [80.0, 80.0]];
    assert!(s.set_free_corners(trapezoid));
    let (sel, mapped) = s
        .pending()
        .unwrap()
        .free_mask_corners(s.layer_transform())
        .expect("whole-layer free transform must keep a finite mask warp");
    assert_eq!(sel.mask().bounds, [80, 40, 30, 40]);
    let (again, _) = s
        .pending()
        .unwrap()
        .free_mask_corners(s.layer_transform())
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&sel, &again));
    assert_eq!(mapped, trapezoid);
    assert!(matches!(s.apply_transform(), Ok(Outcome::Committed(_))));
    assert!(s.document().validate().is_ok());
    assert!(matches!(
        ops(&s, s.current_layer()).last(),
        Some(Op::FreeTransform { corners, .. }) if *corners == trapezoid
    ));
}

#[test]
fn free_transform_rejects_concave_quad() {
    let mut s = session();
    s.select_all().unwrap();
    s.begin_free_transform().unwrap();
    let concave = [[0.0, 0.0], [180.0, 0.0], [20.0, 20.0], [0.0, 100.0]];
    assert!(!s.set_free_corners(concave));
}

#[test]
fn blend_tool_is_refused_in_pixel_mode() {
    let mut s = session();
    s.set_pixel_mode(true).unwrap();
    let tools = Tools {
        tool: Tool::Blend,
        ..Tools::default()
    };
    assert_eq!(
        s.begin_stroke(&tools, at(10.0, 10.0, 0.0)),
        Err(StrokeRefused::PixelMode)
    );
    assert!(ops(&s, s.current_layer()).is_empty());
}

#[test]
fn enclose_and_fill_on_posed_layer_with_current_reference_stays_in_layer_space() {
    let mut s = session();
    let layer = s.current_layer();
    // Pose the layer translated by (+30, +20).
    let pose = ugu_core::keys::Pose {
        offset: [30.0, 20.0],
        ..ugu_core::keys::Pose::REST
    };
    s.set_pose(layer, pose, [0.0, 0.0]).unwrap();

    // Build a layer-local reference pixmap with a closed opaque box at [10..30, 10..30].
    let [w, h] = s.document().canvas.map(|v| v as usize);
    let mut reference = vec![[0u8; 4]; w * h];
    for y in 10..30 {
        for x in 10..30 {
            if x == 10 || x == 29 || y == 10 || y == 29 {
                reference[y * w + x] = [0, 0, 0, 255];
            }
        }
    }

    // User encloses the box where it appears on screen: [35..65, 25..55].
    let mut tools = Tools {
        lasso_paints: true,
        ..Tools::default()
    };
    tools.fill.enclose_and_fill = true;
    tools.fill.reads = Reads::Current;
    tools.fill.by_colour = true;
    let screen_box = Selection::of_shape(
        &ugu_core::selection::Shape::Rectangle([35.0, 25.0], [65.0, 55.0]),
        s.document().canvas,
    );
    let outcome = s
        .enclose_and_fill_shape(&tools, screen_box, Some(&reference))
        .unwrap();
    assert!(matches!(outcome, Outcome::Committed(_)));
    let Some(Op::Fill { coverage, .. }) = ops(&s, layer).last().cloned() else {
        panic!("expected committed Op::Fill");
    };
    let mask = &s.document().store.masks[&coverage];
    // Interior of layer-local [10..30, 10..30] is filled, not shifted away.
    assert!(mask.contains(20, 20));
    assert!(!mask.contains(50, 40));
}

#[test]
fn nudging_follows_the_same_selection_as_dragging() {
    let mut s = session();
    drag(
        &mut s,
        ShapeKind::Ellipse,
        [1., 1.],
        [9., 9.],
        Combine::Replace,
    );
    let before = s.selection().unwrap().clone();
    s.translate_layer(1., 0.).unwrap();
    assert_eq!(
        s.selection().map(AsRef::as_ref),
        before.cropped([1, 0], [200, 100]).as_ref()
    );
    let [
        Op::TransformSelection {
            mask, transform, ..
        },
    ] = &transforms(&s, s.current_layer())[..]
    else {
        panic!("one nudge")
    };
    assert_eq!(&s.document().store.masks[mask], before.mask());
    assert_eq!(*transform, Affine::translation(1., 0.));
    assert!(s.undo().unwrap());
    assert_eq!(s.selection(), Some(&before));
    s.deselect().unwrap();
    s.translate_layer(0., -1.).unwrap();
    assert_eq!(s.selection(), None);
    let [Op::TransformSelection { mask, .. }] = &transforms(&s, s.current_layer())[..] else {
        panic!("one layer move")
    };
    assert_eq!(s.document().store.masks[mask].bounds, [0, 0, 200, 100]);
}

#[test]
fn a_pending_transform_is_applied_as_one_step_moving_the_selection_along() {
    let mut session = session();
    let layer = session.current_layer();
    assert_eq!(session.begin_transform(), Err(FillError::NoSelection));
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    let selection = session.selection().cloned().unwrap();
    assert_eq!(session.begin_transform(), Ok(true));
    assert_eq!(session.begin_transform(), Ok(false));
    assert!(session.is_dirty());
    // A flattening transform is refused; the pending one stays.
    assert!(!session.set_transform(Affine::scaling_about([0.0, 1.0], [0.0, 0.0])));
    assert!(!session.set_transform(Affine::translation(40_000.0, 0.0)));
    let moved = Affine::translation(15.0, 5.0).then(Affine::rotation_about(0.3, [35.0, 20.0]));
    assert!(session.set_transform(moved));
    assert!(
        ops(&session, layer).is_empty(),
        "nothing in the document before applying"
    );
    assert!(matches!(
        session.apply_transform(),
        Ok(Outcome::Committed(_))
    ));
    assert_eq!(session.pending(), None);
    let [
        Op::TransformSelection {
            mask,
            transform,
            sampling,
            keep_source,
        },
    ] = &transforms(&session, layer)[..]
    else {
        panic!("one transform");
    };
    assert_eq!(
        (*transform, *sampling, *keep_source),
        (moved, Sampling::Smooth, false)
    );
    assert_eq!(&session.document().store.masks[mask], selection.mask());
    assert_eq!(
        session.selection().map(|selection| selection.as_ref()),
        selection.transformed(moved).as_ref()
    );
    assert_eq!(session.undo_label(), Some("Transform selection"));
    assert!(session.undo().unwrap());
    assert!(ops(&session, layer).is_empty());
    assert_eq!(session.selection(), Some(&selection));
    // An unmoved selection applies nothing.
    session.begin_transform().unwrap();
    assert_eq!(session.apply_transform(), Ok(Outcome::NoChange));
}

#[test]
fn undo_and_escape_cancel_a_pending_transform_and_other_edits_apply_it_first() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 40.0],
        [70.0, 60.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(50.0, 0.0));
    let label = session.undo_label().map(str::to_owned);
    assert!(session.undo().unwrap());
    assert_eq!(session.pending(), None);
    assert_eq!(
        session.undo_label().map(str::to_owned),
        label,
        "undo only cancelled it"
    );
    assert_eq!(ops(&session, layer).len(), 1);

    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(50.0, 0.0));
    session.set_keep_source(true);
    draw(&mut session, &tools, 10.0, 30.0);
    let kinds: Vec<_> = ops(&session, layer)
        .iter()
        .map(|op| match op {
            Op::Paint { .. } => "paint",
            Op::TransformSelection {
                keep_source: true, ..
            } => "copy",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["paint", "copy", "paint"]);

    // Changing layer or frame applies it too.
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(0.0, 10.0));
    session.set_frame(3).unwrap();
    assert_eq!(session.pending(), None);
    assert_eq!(transforms(&session, layer).len(), 2);
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(0.0, 10.0));
    session.add_layer().unwrap();
    assert_eq!(transforms(&session, layer).len(), 3);
    assert!(!session.cancel_transform());
}

#[test]
fn deleting_clears_the_selected_part_after_a_pending_transform() {
    let mut session = session();
    let layer = session.current_layer();
    assert_eq!(session.delete_selected(), Err(FillError::NoSelection));
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(40.0, 0.0));
    session.delete_selected().unwrap();
    let [Op::TransformSelection { .. }, Op::ClearSelection { mask }] =
        &transforms(&session, layer)[..]
    else {
        panic!("the move, then the clear");
    };
    assert_eq!(
        session.document().store.masks[mask].bounds,
        [50, 10, 20, 10]
    );
    assert_eq!(session.undo_label(), Some("Delete"));
}

/// A session with a stroke and a selection moved by a pending transform.
fn moved_selection() -> Session {
    let mut session = session();
    draw(&mut session, &Tools::default(), 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 5.0],
        [40.0, 30.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(100.0, 0.0));
    session
}

type Named<T> = (&'static str, T);

#[test]
fn layer_edits_apply_a_pending_transform_and_keep_it() {
    let edits: [Named<fn(&mut Session)>; 5] = [
        ("rename", |session| {
            let layer = session.current_layer();
            session
                .update_layer(layer, "Rename", |layer| layer.name = "Moved".into())
                .unwrap();
        }),
        ("move", |session| {
            session.add_layer().unwrap();
            session.move_layer(-1).unwrap();
        }),
        ("group", |session| {
            session.add_group().unwrap();
        }),
        ("move out of group", |session| {
            session.add_group().unwrap();
            session.ungroup().unwrap();
        }),
        ("delete another", |session| {
            let layer = session.current_layer();
            session.add_layer().unwrap();
            session.remove_layer().unwrap();
            session.select_layer(layer).unwrap();
        }),
    ];
    for (name, edit) in edits {
        let mut session = moved_selection();
        edit(&mut session);
        assert_eq!(session.pending(), None, "{name}");
        let held: usize = paint_layers(&session.document().layers)
            .into_iter()
            .map(|id| transforms(&session, id).len())
            .sum();
        assert_eq!(held, 1, "{name}: the transform is kept");
    }
}

fn paint_layers(layers: &[Layer]) -> Vec<LayerId> {
    layers
        .iter()
        .flat_map(|layer| match &layer.kind {
            LayerKind::Paint(_) => vec![layer.id],
            LayerKind::Group(group) => paint_layers(&group.children),
            LayerKind::Filter(_) => Vec::new(),
        })
        .collect()
}

#[test]
fn merging_down_keeps_a_pending_transform_of_the_upper_layer() {
    let mut session = session();
    session.add_layer().unwrap();
    draw(&mut session, &Tools::default(), 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 5.0],
        [40.0, 30.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(100.0, 0.0));
    session.merge_down().unwrap();
    let ops = ops(&session, session.current_layer());
    let Some(Op::Isolated(upper)) = ops.last() else {
        panic!("the upper layer as a section");
    };
    assert!(
        upper
            .ops
            .iter()
            .any(|op| matches!(op, Op::TransformSelection { .. }))
    );
}

#[test]
fn deleting_the_layer_of_a_pending_transform_leaves_the_session_usable() {
    let mut session = moved_selection();
    session.add_layer().unwrap();
    session
        .select_layer(session.document().layers[0].id)
        .unwrap();
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(100.0, 0.0));
    session.remove_layer().unwrap();
    assert_eq!(session.pending(), None);
    assert!(matches!(session.add_layer(), Ok(Outcome::Committed(_))));
}

#[test]
fn fills_and_selection_changes_use_the_moved_selection() {
    let mut session = moved_selection();
    let layer = session.current_layer();
    session.fill_selection(&Tools::default()).unwrap();
    let (coverage, ..) = *fills(&session, layer).last().unwrap();
    assert_eq!(
        session.document().store.masks[&coverage].bounds,
        [105, 5, 35, 25]
    );

    let mut session = moved_selection();
    session.invert_selection().unwrap();
    assert!(!session.selection().unwrap().mask().contains(110, 10));
    assert!(session.selection().unwrap().mask().contains(10, 10));

    let mut session = moved_selection();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [150.0, 60.0],
        [160.0, 70.0],
        Combine::Add,
    );
    assert_eq!(selected(&session), Some([105, 5, 55, 65]));
}

#[test]
fn escape_cancels_a_pending_transform_before_deselecting_and_changing_tool_applies_it() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    assert_eq!(session.take_ended(), None);
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(5.0, 0.0));
    assert!(session.escape());
    assert_eq!(session.take_ended(), Some(Ended::Dropped));
    assert_eq!(session.take_ended(), None);
    assert!(session.selection().is_some(), "the selection stays");
    assert!(transforms(&session, layer).is_empty());

    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(5.0, 0.0));
    let same = tools.tool;
    set_tool(&mut session, &mut tools, same).unwrap();
    assert!(session.pending().is_some(), "the same tool keeps it");
    set_tool(&mut session, &mut tools, Tool::Fill).unwrap();
    assert_eq!(
        session.take_ended(),
        Some(Ended::Applied {
            revision: session.revision()
        })
    );
    assert_eq!(transforms(&session, layer).len(), 1);
    // Applied unmoved, it leaves the document as it was.
    session.begin_transform().unwrap();
    session.apply_transform().unwrap();
    assert_eq!(session.take_ended(), Some(Ended::Dropped));
}

#[test]
fn flipping_turns_the_selected_part_over_in_place_along_its_own_sides() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    let corner = |session: &Session, point| session.pending().unwrap().transform.apply(point);
    session.flip(true).unwrap();
    assert_eq!(corner(&session, [10.0, 10.0]), [30.0, 10.0]);
    // Turned a quarter, a vertical flip follows the turned sides: the
    // selection's top edge, now on the right, goes to the left.
    let turned = Affine::rotation_about(std::f64::consts::FRAC_PI_2, [20.0, 15.0]);
    session.set_transform(turned);
    session.flip(false).unwrap();
    let [x, y] = turned.apply([20.0, 10.0]);
    assert!((x - 25.0).abs() < 1e-9 && (y - 15.0).abs() < 1e-9);
    let [x, y] = corner(&session, [20.0, 10.0]);
    assert!(
        (x - 15.0).abs() < 1e-9 && (y - 15.0).abs() < 1e-9,
        "{x} {y}"
    );
}

#[test]
fn additions_beside_a_cel_stay_visible_and_respect_ordinary_cel_groups() {
    for grouped in [false, true] {
        let mut s = session();
        let cel = s.current_layer();
        s.make_animation_folder().unwrap();
        let folder = s.folder().unwrap();
        let parent = if grouped {
            s.add_group().unwrap();
            let parent = s.document().position(cel).unwrap().0.unwrap();
            s.set_pose(parent, moved_by(10.), [0.; 2]).unwrap();
            Some(parent)
        } else {
            None
        };
        s.select_all().unwrap();
        let clip = s.copy().unwrap();
        for action in ["add", "image", "paste", "copy", "cut"] {
            s.select_layer(cel).unwrap();
            let before = s.document().clone();
            let selection = s.selection().cloned();
            match action {
                "add" => s.add_layer().unwrap(),
                "image" => s
                    .place_image(
                        ugu_core::ops::AssetId([7; 32]),
                        ugu_core::store::Asset {
                            size: [40, 20],
                            png: b"png".as_slice().into(),
                        },
                    )
                    .unwrap(),
                "paste" => s.paste(&clip).unwrap(),
                _ => s.extract_selection(action == "cut").unwrap(),
            };
            let id = s.current_layer();
            assert_eq!(s.document().position(id), Some((parent, 1)), "{action}");
            assert_eq!(s.exposed(folder), Some(parent.unwrap_or(cel)));
            if action == "image" {
                let x = if grouped { 90 } else { 80 };
                assert_eq!(s.selection().unwrap().mask().bounds, [x, 40, 40, 20]);
            }
            assert!(
                !ops(&s, id)
                    .iter()
                    .any(|op| matches!(op, Op::TransformSelection { .. }))
            );
            assert_eq!(s.cancel_transform(), action != "add");
            s.undo().unwrap();
            assert_eq!(s.document(), &before);
            assert_eq!(s.selection(), selection.as_ref());
        }
    }
}

#[test]
fn paste_does_not_confuse_equal_group_ids_in_different_sessions() {
    let mut source = session();
    let layer = source.current_layer();
    source.add_group().unwrap();
    let group = source.document().position(layer).unwrap().0.unwrap();
    source
        .update_layer(group, "Fade", |layer| {
            let LayerKind::Group(group) = &mut layer.kind else {
                unreachable!()
            };
            group.opacity = 0.5;
        })
        .unwrap();
    source
        .set_pose(
            group,
            ugu_core::keys::Pose {
                opacity: 0.5,
                ..ugu_core::keys::Pose::REST
            },
            [0.; 2],
        )
        .unwrap();
    source.select_all().unwrap();
    let clip = source.copy().unwrap();
    let mut other = Session::new(source.document().clone(), false);
    for (target, opacity) in [(&mut source, 1.), (&mut other, 0.25)] {
        target.select_layer(layer).unwrap();
        target.paste(&clip).unwrap();
        let id = target.current_layer();
        assert_eq!(target.document().position(id).unwrap().0, Some(group));
        assert_eq!(target.document().layer(id).unwrap().opacity(), opacity);
    }
}

#[test]
fn a_pasted_pixel_move_checks_the_parent_even_when_it_starts_at_rest() {
    use ugu_core::keys::Pose;
    for own in [0., 4.] {
        let mut s = session();
        draw(&mut s, &Tools::default(), 180., 196.);
        let id = s.current_layer();
        s.add_group().unwrap();
        let parent = s.document().position(id).unwrap().0.unwrap();
        if own != 0. {
            s.set_pose(
                id,
                Pose {
                    offset: [own, 0.],
                    ..Pose::REST
                },
                [0.; 2],
            )
            .unwrap();
        }
        for (f, x) in [(0, 0.), (8, -48.)] {
            s.set_frame(f).unwrap();
            s.set_pose(
                parent,
                Pose {
                    offset: [x, 0.],
                    ..Pose::REST
                },
                [0.; 2],
            )
            .unwrap();
        }
        s.set_frame(0).unwrap();
        s.select_all().unwrap();
        s.extract_selection(true).unwrap();
        assert!(s.set_transform(Affine::translation(8., 0.)));
        s.set_keep_source(true);
        let before = s.document().clone();
        let step = s.history.top_step();
        assert!(matches!(
            s.apply_transform(),
            Err(EditError::Document(
                ugu_core::document::DocumentError::Transform(_)
            ))
        ));
        assert_eq!(s.document(), &before);
        assert_eq!(s.history.top_step(), step);
        assert!(s.pending().is_some());
    }
}

#[test]
fn a_paste_retains_separate_group_fades_outside_the_canvas_changes() {
    let mut src = session();
    draw(&mut src, &Tools::default(), 50., 90.);
    let id = src.current_layer();
    for opacity in [0.75, 0.5] {
        src.add_group().unwrap();
        let parent = src.document().position(id).unwrap().0.unwrap();
        src.update_layer(parent, "Fade", |l| {
            let LayerKind::Group(group) = &mut l.kind else {
                unreachable!()
            };
            group.opacity = opacity;
        })
        .unwrap();
    }
    src.select_all().unwrap();
    let clip = src.copy().unwrap();
    let mut target = Session::new(Document::new([220, 100]), false);
    target.paste(&clip).unwrap();
    let id = target.current_layer();
    let pasted = ops(&target, id);
    assert!(matches!(pasted.last(), Some(Op::Crop { .. })));
    assert_eq!(&pasted[..pasted.len() - 1], clip.layer.ops.as_slice());
    let groups = target.document().ancestors(id).unwrap();
    assert_eq!(
        groups.iter().map(|g| g.opacity()).collect::<Vec<_>>(),
        [0.75, 0.5]
    );
    assert!(
        groups
            .iter()
            .all(|g| g.cels().is_none() && g.keys().is_empty())
    );
    target.cancel_transform();
    target.undo().unwrap();
    assert_eq!(target.document().layers.len(), 1);
    target.redo().unwrap();
    assert_eq!(target.current_layer(), id);
    target.document().check_structure().unwrap();
}

#[test]
fn a_paste_only_flattens_fades_if_every_channel_and_frame_quantizes_the_same() {
    use ugu_core::keys::Pose;
    use ugu_core::ops::{Outline, Section};
    let mut src = session();
    draw(&mut src, &Tools::default(), 50., 90.);
    let id = src.current_layer();
    src.add_group().unwrap();
    let parent = src.document().position(id).unwrap().0.unwrap();
    src.set_pose(
        parent,
        Pose {
            opacity: 0.5,
            ..Pose::REST
        },
        [0.; 2],
    )
    .unwrap();
    for (f, opacity) in [(0, 0.5), (8, 1.)] {
        src.set_frame(f).unwrap();
        src.set_pose(
            id,
            Pose {
                opacity,
                ..Pose::REST
            },
            [0.; 2],
        )
        .unwrap();
    }
    src.set_frame(0).unwrap();
    src.select_all().unwrap();
    let original = src.copy().unwrap();
    for reason in ["outline", "after crop", "depth"] {
        let mut clip = (*original).clone();
        let paint = &mut clip.layer;
        match reason {
            "outline" => {
                paint.outline = Some(Outline {
                    width: 2.,
                    color: Rgba8([255; 4]),
                })
            }
            "after crop" => paint.ops.insert(
                0,
                Op::Crop {
                    size: clip.canvas,
                    offset: [0; 2],
                },
            ),
            _ => {
                for _ in 0..limits::SECTION_DEPTH {
                    paint.ops = vec![Op::Isolated(Box::new(Section {
                        ops: std::mem::take(&mut paint.ops),
                        opacity: 1.,
                        wobble: None,
                    }))];
                }
            }
        }
        let mut dst = session();
        dst.select_all().unwrap();
        let before = dst.document().clone();
        dst.paste(&clip).unwrap();
        let id = dst.current_layer();
        let ancestors = dst.document().ancestors(id).unwrap();
        assert_eq!(ancestors.len(), 1, "{reason}");
        assert_eq!(ancestors[0].opacity(), 0.5);
        let LayerKind::Paint(pasted) = &dst.document().layer(id).unwrap().kind else {
            unreachable!()
        };
        assert_eq!(pasted, &clip.layer);
        dst.cancel_transform();
        dst.undo().unwrap();
        assert_eq!(dst.document(), &before);

        clip.layer.keys.keys.truncate(1);
        dst.paste(&clip).unwrap();
        assert_eq!(
            dst.document().layer(dst.current_layer()).unwrap().opacity(),
            0.5
        );
        assert_eq!(ops(&dst, dst.current_layer()), clip.layer.ops);
    }
}

#[test]
fn paste_rolls_back_if_an_opacity_group_would_exceed_tree_limits() {
    let mut src = session();
    let id = src.current_layer();
    draw(&mut src, &Tools::default(), 10., 20.);
    src.add_group().unwrap();
    let parent = src.document().position(id).unwrap().0.unwrap();
    for (id, opacity) in [(parent, 0.5), (id, 0.6)] {
        src.set_pose(
            id,
            ugu_core::keys::Pose {
                opacity,
                ..ugu_core::keys::Pose::REST
            },
            [0.; 2],
        )
        .unwrap();
    }
    src.select_all().unwrap();
    let clip = src.copy().unwrap();
    let mut deep = session();
    for _ in 1..limits::LAYER_DEPTH {
        deep.add_group().unwrap();
    }
    let mut wide = Document::new([200, 100]);
    let template = wide.layers[0].clone();
    for i in 2..limits::LAYERS {
        wide.layers.push(Layer {
            id: LayerId(i as u32),
            ..template.clone()
        });
    }
    for mut dst in [deep, Session::new(wide, false)] {
        dst.select_all().unwrap();
        let before = dst.document().clone();
        let selected = dst.selection().cloned();
        let step = dst.history.top_step();
        assert!(matches!(
            dst.paste(&clip),
            Err(EditError::Document(
                ugu_core::document::DocumentError::TooManyLayers(_)
                    | ugu_core::document::DocumentError::TooDeep(_)
            ))
        ));
        assert_eq!(dst.document(), &before);
        assert_eq!(dst.selection(), selected.as_ref());
        assert_eq!(dst.history.top_step(), step);
        assert!(dst.pending().is_none());
    }
}

#[test]
fn sliding_the_ink_crop_does_not_move_or_shrink_a_partial_selection() {
    let mut src = Session::new(Document::new([128; 2]), false);
    draw(&mut src, &Tools::default(), 92., 98.);
    src.make_animation_folder().unwrap();
    src.set_pose(
        src.folder().unwrap(),
        ugu_core::keys::Pose {
            scale: 0.5,
            ..ugu_core::keys::Pose::REST
        },
        [0.; 2],
    )
    .unwrap();
    src.begin_selection(ShapeKind::Rectangle, [8., 4.], Combine::Replace);
    src.end_selection(&Tools::default(), [60., 55.]).unwrap();
    let mut dst = Session::new(Document::new([64; 2]), false);
    dst.paste(&src.copy().unwrap()).unwrap();
    assert_eq!(dst.selection().unwrap().mask().bounds, [8, 4, 52, 51]);
    assert!(
        matches!(ops(&dst,dst.current_layer()).last(),Some(Op::Crop { offset, .. }) if offset[0] < 0)
    );
}

#[test]
fn pasting_refuses_a_bake_that_would_clip_visible_ink_in_the_new_parent() {
    let mut source = Session::new(Document::new([128; 2]), false);
    source.make_animation_folder().unwrap();
    let half = ugu_core::keys::Pose {
        scale: 0.5,
        ..ugu_core::keys::Pose::REST
    };
    source
        .set_pose(source.folder().unwrap(), half, [0.; 2])
        .unwrap();
    source.select_all().unwrap();
    let clip = source.copy().unwrap();
    let mut target = Session::new(Document::new([64; 2]), false);
    let layer = target.current_layer();
    target.add_group().unwrap();
    let parent = target.document().position(layer).unwrap().0.unwrap();
    target
        .set_pose(
            parent,
            ugu_core::keys::Pose {
                offset: [2., 0.],
                ..half
            },
            [0.; 2],
        )
        .unwrap();
    // A screen-space bake can now cancel this parent exactly. Refuse
    // instead when the compensating offset cannot be stored in a key.
    target.paste(&clip).unwrap();
    assert!(target.selection().unwrap().covers_canvas());
    target.cancel_transform();
    target.undo().unwrap();
    target
        .set_pose(
            parent,
            ugu_core::keys::Pose {
                scale: 0.05,
                offset: [2000., 0.],
                ..half
            },
            [0.; 2],
        )
        .unwrap();
    let before = target.document().clone();
    let step = target.history.top_step();
    assert!(matches!(
        target.paste(&clip),
        Err(EditError::Document(
            ugu_core::document::DocumentError::Transform(_)
        ))
    ));
    assert_eq!(target.document(), &before);
    assert_eq!(target.history.top_step(), step);
}

#[test]
fn paste_uses_the_copied_ancestors_but_the_new_layers_own_keys_only_once() {
    use ugu_core::keys::Pose;
    let mut s = session();
    let cel = s.current_layer();
    s.make_animation_folder().unwrap();
    let folder = s.folder().unwrap();
    let pivot = [100., 50.];
    s.set_pose(folder, moved_by(10.), pivot).unwrap();
    s.set_frame(7).unwrap();
    s.set_pose(folder, moved_by(20.), pivot).unwrap();
    s.set_pose(
        cel,
        Pose {
            rotation: 30.,
            scale: 1.25,
            ..Pose::REST
        },
        pivot,
    )
    .unwrap();
    drag(
        &mut s,
        ShapeKind::Rectangle,
        [112., 45.],
        [128., 55.],
        Combine::Replace,
    );
    let mut clip = (*s.copy().unwrap()).clone();
    assert_eq!(clip.ancestor_transform, Some(Affine::translation(20., 0.)));
    let from = Affine::scaling_about([1.5, 1.5], pivot)
        .then(Affine::rotation_about(0.3, pivot))
        .then(clip.ancestor_transform.unwrap());
    clip.ancestor_transform = Some(from);

    let mut target = session();
    let layer = target.current_layer();
    target.add_group().unwrap();
    let parent = target.document().position(layer).unwrap().0.unwrap();
    target
        .set_pose(
            parent,
            Pose {
                rotation: -25.,
                flip: true,
                ..Pose::REST
            },
            pivot,
        )
        .unwrap();
    target.paste(&clip).unwrap();
    let pasted = target.current_layer();
    assert!(
        !ops(&target, pasted)
            .iter()
            .any(|op| matches!(op, Op::TransformSelection { .. }))
    );
    let actual = target.layer_transform().unwrap();
    let expected = clip
        .layer
        .keys
        .at(0, target.document().frames)
        .unwrap()
        .then(from);
    for p in [[0., 0.], [100., 50.], [120., 40.]] {
        for (got, want) in actual.apply(p).into_iter().zip(expected.apply(p)) {
            assert!((got - want).abs() < 1e-9, "{got} != {want}");
        }
    }
}

#[test]
fn cutting_a_rotated_cel_checks_the_selected_pixels_not_empty_corners() {
    let mut s = session();
    s.make_animation_folder().unwrap();
    let folder = s.folder().unwrap();
    s.set_pose(
        folder,
        ugu_core::keys::Pose {
            rotation: 45.,
            ..ugu_core::keys::Pose::REST
        },
        [100., 50.],
    )
    .unwrap();
    drag(
        &mut s,
        ShapeKind::Rectangle,
        [60., 38.],
        [140., 62.],
        Combine::Replace,
    );
    // The local selection is diagonal. Its empty top-left corner moves
    // above the canvas, but all selected pixels remain near the centre.
    let clip = s.copy().unwrap();
    let [x, y, _, _] = clip.selection.mask().bounds;
    assert!(clip.ancestor_transform.unwrap().apply([x.into(), y.into()])[1] < 0.);
    assert!(matches!(
        s.extract_selection(true),
        Ok(Outcome::Committed(_))
    ));
}

#[test]
fn opposite_cel_and_folder_shifts_cancel_without_a_local_crop() {
    for shift in [200., 30., -0.5] {
        let mut s = session();
        let cel = s.current_layer();
        s.make_animation_folder().unwrap();
        let folder = s.folder().unwrap();
        draw(&mut s, &Tools::default(), 10., 60.);
        s.set_pose(cel, moved_by(shift), [0.; 2]).unwrap();
        s.set_pose(folder, moved_by(-shift), [0.; 2]).unwrap();
        s.select_all().unwrap();
        let before = s.document().clone();
        let selection = s.selection().cloned();
        let step = s.history.top_step();
        let state = s.state();
        s.extract_selection(true).unwrap();
        assert!(s.layer_transform().is_none());
        assert_eq!(s.selection(), selection.as_ref());
        assert!(s.cancel_transform());
        s.undo().unwrap();
        assert_eq!(s.document(), &before);
        assert_eq!(s.selection(), selection.as_ref());
        assert_eq!(s.current_layer(), cel);
        assert_eq!(s.state(), state);
        assert_eq!(s.history.top_step(), step);
        assert!(s.pending().is_none());
    }
}

#[test]
fn a_failed_cel_correction_leaves_the_document_selection_and_history_intact() {
    use ugu_core::document::DocumentError;
    use ugu_core::keys::Pose;
    let pivot = [100., 50.];
    let double = Pose {
        scale: 2.,
        ..Pose::REST
    };
    for (own, centre, parent) in [
        (
            Pose {
                scale: 20.,
                ..Pose::REST
            },
            pivot,
            double,
        ),
        (
            Pose {
                scale: 0.05,
                ..Pose::REST
            },
            pivot,
            Pose {
                scale: 0.5,
                ..Pose::REST
            },
        ),
        // Still centred on the drawing, but the composed offset about
        // the original distant pivot would exceed the limit.
        (
            Pose {
                offset: [32667., 0.],
                ..double
            },
            [32767., 50.],
            double,
        ),
    ] {
        let mut s = session();
        let cel = s.current_layer();
        s.make_animation_folder().unwrap();
        let folder = s.folder().unwrap();
        draw(&mut s, &Tools::default(), 10., 60.);
        s.set_pose(cel, own, centre).unwrap();
        s.set_pose(folder, parent, pivot).unwrap();
        s.select_all().unwrap();
        let before = s.document().clone();
        let selection = s.selection().cloned();
        let step = s.history.top_step();
        let state = s.state();
        assert!(matches!(
            s.extract_selection(true),
            Err(FillError::Edit(EditError::Document(
                DocumentError::Transform(_)
            )))
        ));
        let mut clip = (*s.copy().unwrap()).clone();
        for invalid in [
            Affine::scaling_about([0., 1.], pivot),
            Affine::scaling_about([1.5, 0.8], pivot),
            Affine([1., 0.6, 0., 0., 0.8, 0.]),
        ] {
            clip.ancestor_transform = Some(invalid);
            assert!(matches!(
                s.paste(&clip),
                Err(EditError::Document(DocumentError::Transform(_)))
            ));
        }
        assert_eq!(s.document(), &before);
        assert_eq!(s.selection(), selection.as_ref());
        assert_eq!(s.current_layer(), cel);
        assert_eq!(s.state(), state);
        assert_eq!(s.history.top_step(), step);
        assert!(s.pending().is_none());
    }
}

#[test]
fn a_paste_is_one_step_adding_a_selected_layer_ready_to_move() {
    let mut session = session();
    let tools = Tools::default();
    let source = session.current_layer();
    draw(&mut session, &tools, 10.0, 150.0);
    assert_eq!(session.copy().unwrap_err(), FillError::NoSelection);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20.0, 30.0],
        [80.0, 70.0],
        Combine::Replace,
    );
    let selection = session.selection().cloned().unwrap();
    let clip = session.copy().unwrap();
    assert!(!session.is_dirty() || session.undo_label() != Some("Paste"));
    let label = session.undo_label().map(str::to_owned);
    session.paste(&clip).unwrap();
    let pasted = session.current_layer();
    assert_ne!(pasted, source);
    assert_eq!(session.document().position(pasted).unwrap().1, 1);
    assert_eq!(session.selection(), Some(&selection));
    let pending = session.pending().expect("ready to move");
    assert_eq!(pending.layer, pasted);
    assert_eq!(session.undo_label(), Some("Paste"));
    // Undo cancels the move, then takes the paste away.
    assert!(session.undo().unwrap());
    assert!(session.document().layer(pasted).is_some());
    assert!(session.undo().unwrap());
    assert!(session.document().layer(pasted).is_none());
    assert_eq!(session.undo_label().map(str::to_owned), label);
}

#[test]
fn a_placed_image_is_a_new_layer_selected_and_ready_to_move() {
    let mut session = session();
    let asset = ugu_core::store::Asset {
        size: [40, 20],
        png: std::sync::Arc::from(&b"png"[..]),
    };
    let id = ugu_core::ops::AssetId([5; 32]);
    session.place_image(id, asset).unwrap();
    let layer = session.current_layer();
    assert!(matches!(ops(&session, layer)[..], [Op::PlaceImage { .. }]));
    assert_eq!(session.selection().unwrap().mask().bounds, [80, 40, 40, 20]);
    assert_eq!(session.pending().unwrap().layer, layer);
    assert_eq!(session.undo_label(), Some("Place image"));
}

#[test]
fn a_canvas_change_applies_a_pending_transform_first_and_moves_its_selection() {
    for resample in [false, true] {
        let mut session = session();
        let tools = Tools::default();
        let layer = session.current_layer();
        draw(&mut session, &tools, 10.0, 60.0);
        drag(
            &mut session,
            ShapeKind::Rectangle,
            [10.0, 40.0],
            [30.0, 60.0],
            Combine::Replace,
        );
        session.begin_transform().unwrap();
        session.set_transform(Affine::translation(40.0, 0.0));
        let moved = session
            .selection()
            .unwrap()
            .transformed(Affine::translation(40.0, 0.0));
        let changed = if resample {
            session.resample_image([100, 50], Sampling::Nearest)
        } else {
            session.crop_canvas([-20, 10], [150, 100])
        };
        assert!(matches!(changed, Ok(Outcome::Committed(_))));
        assert_eq!(session.pending(), None);
        assert_eq!(
            session.document().canvas,
            if resample { [100, 50] } else { [150, 100] }
        );
        let kinds: Vec<_> = ops(&session, layer)
            .iter()
            .map(|op| match op {
                Op::Paint { .. } => "paint",
                Op::TransformSelection { .. } => "move",
                Op::Crop {
                    offset: [-20, 10],
                    size: [150, 100],
                } => "crop",
                Op::Resample {
                    size: [100, 50],
                    sampling: Sampling::Nearest,
                } => "resample",
                _ => "other",
            })
            .collect();
        let last = if resample { "resample" } else { "crop" };
        assert_eq!(kinds, ["paint", "move", last]);
        let expected = if resample {
            moved.as_ref().and_then(|moved| moved.resampled([100, 50]))
        } else {
            moved
                .as_ref()
                .and_then(|moved| moved.cropped([-20, 10], [150, 100]))
        };
        assert_eq!(
            session.selection().map(|selection| selection.as_ref()),
            expected.as_ref()
        );
        // Two steps: the canvas change, then the transform.
        assert!(session.undo().unwrap());
        assert_eq!(session.document().canvas, [200, 100]);
        assert_eq!(
            session.selection().map(|selection| selection.as_ref()),
            moved.as_ref()
        );
        assert_eq!(session.undo_label(), Some("Transform selection"));
        assert!(session.undo().unwrap());
        assert_eq!(selected(&session), Some([10, 40, 20, 20]));
        assert_eq!(ops(&session, layer).len(), 1);
        assert!(session.redo().unwrap() && session.redo().unwrap());
        assert_eq!(
            session.selection().map(|selection| selection.as_ref()),
            expected.as_ref()
        );
    }
}

#[test]
fn an_unchanged_canvas_is_no_step_and_a_refused_one_changes_nothing() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 40.0],
        [30.0, 60.0],
        Combine::Replace,
    );
    let revision = session.revision();
    let label = session.undo_label().map(str::to_owned);
    assert_eq!(
        session.crop_canvas([0, 0], [200, 100]),
        Ok(Outcome::NoChange)
    );
    assert_eq!(
        session.resample_image([200, 100], Sampling::Smooth),
        Ok(Outcome::NoChange)
    );
    assert!(session.crop_canvas([0, 0], [0, 100]).is_err());
    assert!(
        session
            .resample_image([5000, 100], Sampling::Smooth)
            .is_err()
    );
    assert_eq!(session.revision(), revision);
    assert_eq!(session.undo_label().map(str::to_owned), label);
    assert_eq!(selected(&session), Some([10, 40, 20, 20]));
    // The same size with the artwork moved is a change.
    assert!(matches!(
        session.crop_canvas([-5, 0], [200, 100]),
        Ok(Outcome::Committed(_))
    ));
    assert_eq!(selected(&session), Some([5, 40, 20, 20]));
    assert!(session.is_dirty());
}

#[test]
fn a_canvas_change_ends_a_lasso_being_drawn() {
    let mut session = session();
    session.begin_selection(ShapeKind::Freehand, [10.0, 10.0], Combine::Replace);
    session.extend_selection([40.0, 10.0]);
    assert!(session.lasso().is_some());
    session.crop_canvas([0, 0], [120, 80]).unwrap();
    assert!(session.lasso().is_none());
    assert_eq!(session.selection(), None);
}

/// A 20 × 10 box with a hole, as laid-out text would give.
fn boxed_text() -> Arc<ugu_core::text::Outline> {
    Arc::new(ugu_core::text::Outline {
        contours: vec![
            vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]],
            vec![[5.0, 3.0], [5.0, 7.0], [15.0, 7.0], [15.0, 3.0]],
        ],
        size: [20.0, 10.0],
    })
}

#[test]
fn history_jump_cancels_pending_edits_without_counting_them_as_history_steps() {
    let mut s = session();
    let tools = Tools::default();
    draw(&mut s, &tools, 5., 25.);
    draw(&mut s, &tools, 10., 30.);
    s.select_all().unwrap();
    assert_eq!(s.undo_labels().len(), 3);
    s.begin_transform().unwrap();
    s.set_transform(Affine::translation(10., 0.));
    assert!(s.jump_history(0).unwrap());
    assert!(s.pending().is_none());
    assert!(s.undo_labels().is_empty());
    assert!(ops(&s, s.current_layer()).is_empty());
    s.place_text(&tools, [12., 20.], boxed_text()).unwrap();
    assert!(s.jump_history(3).unwrap());
    assert!(s.placed_text().is_none());
    assert_eq!(s.undo_labels().len(), 3);
    assert!(s.selection().is_some());
    s.begin_free_transform().unwrap();
    assert!(s.jump_history(3).unwrap());
    assert!(s.pending().is_none());
    assert!(!s.jump_history(3).unwrap());
}

#[test]
fn layer_reach_after_settling_includes_placed_text() {
    let mut doc = Document::new([200, 100]);
    doc.wobble = ugu_core::ops::Wobble::classic(2.);
    let mut s = Session::new(doc, false);
    let mut tools = Tools::default();
    draw(&mut s, &tools, 80., 110.);
    let initial = s.document().store.strokes.len();
    set_tool(&mut s, &mut tools, Tool::Text).unwrap();
    s.place_text(&tools, [30., 40.], boxed_text()).unwrap();
    let mut count = None;
    assert!(
        s.begin_layer_transform_with_reach([70, 40, 120, 60], true, |doc, _| {
            count = Some(doc.store.strokes.len());
            Some([20, 30, 120, 60])
        })
        .unwrap()
    );
    assert!(s.placed_text().is_none());
    assert_eq!(count, Some(initial + 2));
}

#[test]
fn placed_text_is_applied_as_one_step_in_the_pen_colour() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    assert!(session.is_dirty());
    assert!(ops(&session, layer).is_empty());
    // Moving keeps the seeds: the strokes move as they are.
    let before = session.text_drawing().unwrap();
    session
        .place_text(&tools, [35.0, 40.0], boxed_text())
        .unwrap();
    let after = session.text_drawing().unwrap();
    assert_eq!(after.strokes.len(), 2);
    for (a, b) in before.strokes.iter().zip(&after.strokes) {
        assert_eq!(a.seed, b.seed);
        assert_eq!(a.points[0].x + 5.0, b.points[0].x);
    }
    tools.color = Rgba8([10, 20, 30, 255]);
    session.use_tools(&tools);
    assert!(matches!(session.apply_text(), Ok(Outcome::Committed(_))));
    assert_eq!(session.placed_text(), None);
    assert_eq!(session.undo_label(), Some("Add text"));
    let strokes: Vec<_> = session.document().store.strokes.values().collect();
    assert_eq!(strokes.len(), 2);
    assert!(
        strokes
            .iter()
            .all(|stroke| stroke.color == Rgba8([10, 20, 30, 255]))
    );
    assert!(matches!(
        &ops(&session, layer)[..],
        [Op::Paint { clip: None, .. }, Op::Paint { clip: None, .. }]
    ));
    assert!(session.undo().unwrap());
    assert!(ops(&session, layer).is_empty());
    // Nothing to draw changes nothing.
    session
        .place_text(
            &tools,
            [0.0, 0.0],
            Arc::new(ugu_core::text::Outline::default()),
        )
        .unwrap();
    assert_eq!(session.apply_text(), Ok(Outcome::NoChange));
}

#[test]
fn letters_are_outlined_with_an_even_line_whatever_brush_is_chosen() {
    let mut session = session();
    let mut tools = Tools::default();
    tools.plain.pen.preset = *ugu_core::brush::find("soft-airbrush").unwrap();
    tools.plain.pen.width = 9.0;
    tools.color = Rgba8([200, 10, 10, 255]);
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    let monoline = ugu_core::brush::find("monoline").unwrap().brush;
    let drawing = session.text_drawing().unwrap();
    for stroke in &drawing.strokes {
        assert_eq!(
            ugu_core::store::Brush {
                antialias: monoline.antialias,
                ..stroke.brush
            },
            monoline
        );
        // The brush's colour and width still.
        assert_eq!(
            (stroke.color, stroke.width),
            (Rgba8([200, 10, 10, 255]), 9.0)
        );
    }
}

#[test]
fn text_on_a_moved_layer_draws_nothing_where_the_selection_misses_the_layer() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session
        .set_pose(layer, moved_by(-40.0), [0.0, 0.0])
        .unwrap();
    // Shown at the right edge, beyond the layer's own pixels.
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [180.0, 0.0],
        [200.0, 100.0],
        Combine::Replace,
    );
    let before = session.document().clone();
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    assert_eq!(session.apply_text(), Ok(Outcome::NoChange));
    assert_eq!(session.document(), &before);
}

#[test]
fn filled_text_fills_under_its_outlines_and_keeps_inside_the_selection() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [0.0, 0.0],
        [40.0, 50.0],
        Combine::Replace,
    );
    tools.text.filled = true;
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    let drawing = session.text_drawing().unwrap();
    assert_eq!(
        drawing.fill.as_ref().unwrap().mask().bounds,
        [30, 40, 20, 10]
    );
    session.apply_text().unwrap();
    let [
        Op::Fill {
            coverage,
            clip: Some(fill_clip),
            ..
        },
        Op::Paint {
            clip: Some(first), ..
        },
        Op::Paint {
            clip: Some(second), ..
        },
    ] = &ops(&session, layer)[..]
    else {
        panic!("a fill, then two outlines, cut to the selection");
    };
    assert!(fill_clip == first && first == second);
    assert_eq!(
        &session.document().store.masks[coverage],
        drawing.fill.unwrap().mask()
    );
}

#[test]
fn placed_text_is_dropped_by_undo_and_escape_and_applied_by_other_edits() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 20.0], boxed_text())
        .unwrap();
    let label = session.undo_label().map(str::to_owned);
    assert!(session.undo().unwrap());
    assert_eq!(session.placed_text(), None);
    assert_eq!(session.undo_label().map(str::to_owned), label);
    session
        .place_text(&tools, [30.0, 20.0], boxed_text())
        .unwrap();
    assert!(session.escape());
    assert_eq!(session.placed_text(), None);
    assert_eq!(ops(&session, layer).len(), 1);

    // Changing tools or layers applies it.
    session
        .place_text(&tools, [30.0, 20.0], boxed_text())
        .unwrap();
    set_tool(&mut session, &mut tools, Tool::Pen).unwrap();
    assert_eq!(ops(&session, layer).len(), 3);
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 20.0], boxed_text())
        .unwrap();
    session.add_layer().unwrap();
    assert_eq!(ops(&session, layer).len(), 5);
    assert_eq!(session.placed_text(), None);

    // A hidden layer takes no text.
    let hidden = session.current_layer();
    session
        .update_layer(hidden, "Hide", |layer| layer.visible = false)
        .unwrap();
    assert_eq!(
        session.place_text(&tools, [0.0, 0.0], boxed_text()),
        Err(FillError::HiddenLayer)
    );
}

#[test]
fn the_eyedropper_sets_the_pen_colour_without_an_edit() {
    let mut session = Session::new(Document::new([200, 100]), true);
    let mut tools = Tools::default();
    set_tool(&mut session, &mut tools, Tool::Eyedropper).unwrap();
    let (revision, label) = (session.revision(), session.undo_label().map(str::to_owned));
    // Half-transparent red, premultiplied.
    assert!(tools.pick_color([128, 0, 0, 128]));
    assert_eq!(tools.color, Rgba8([255, 0, 0, 128]));
    assert!(!tools.pick_color([128, 0, 0, 128]), "the same colour");
    assert!(!tools.pick_color([0, 0, 0, 0]), "a clear pixel");
    assert_eq!(tools.color, Rgba8([255, 0, 0, 128]));
    assert_eq!(session.revision(), revision);
    assert_eq!(session.undo_label().map(str::to_owned), label);
    assert!(!session.is_dirty());
}

#[test]
fn picking_leaves_a_pending_transform_and_placed_text_pending() {
    let mut session = session();
    let mut tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 40.0],
        [70.0, 60.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(20.0, 0.0));
    tools.pick_color([0, 0, 255, 255]);
    assert!(session.pending().is_some());
    session.cancel_transform();
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    tools.pick_color([0, 255, 0, 255]);
    assert!(session.placed_text().is_some());
}

#[test]
fn restyling_changes_what_the_selection_touches_in_one_step() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    tools.plain.pen.width = 3.0;
    tools.color = Rgba8([0, 0, 255, 255]);
    draw(&mut session, &tools, 120.0, 180.0);
    let before = session.document().clone();
    assert_eq!(session.touched(), Err(FillError::NoSelection));
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [0.0, 0.0],
        [100.0, 100.0],
        Combine::Replace,
    );
    let touched = session.touched().unwrap();
    assert_eq!((touched.colored, touched.sized), (1, 1));
    assert_eq!(touched.color, Some(Rgba8([0, 0, 0, 255])));
    assert_eq!(touched.width, Some(6.0));

    let red = Rgba8([255, 0, 0, 255]);
    let style = Style {
        color: Some(red),
        width: None,
    };
    let selection = session.selection().cloned();
    assert!(matches!(
        session.restyle_selected(style).unwrap(),
        Outcome::Committed(_)
    ));
    assert_eq!(session.undo_label(), Some("Edit stroke properties"));
    assert_eq!(
        session.selection().cloned(),
        selection,
        "the selection stays"
    );
    let colors: Vec<_> = ops(&session, layer)
        .iter()
        .map(|op| match op {
            Op::Paint { stroke, .. } => session.document().store.strokes[stroke].color,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(colors, [red, Rgba8([0, 0, 255, 255])]);
    assert_eq!(
        session.restyle_selected(style).unwrap(),
        Outcome::NoChange,
        "already red"
    );
    assert!(session.undo().unwrap());
    assert_eq!(session.document(), &before);
    assert_eq!(session.selection().cloned(), selection);
}

#[test]
fn restyling_waits_for_a_pending_transform_or_placed_text() {
    let mut session = session();
    let mut tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 40.0],
        [70.0, 60.0],
        Combine::Replace,
    );
    let style = Style {
        color: None,
        width: Some(12.0),
    };
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(20.0, 0.0));
    let revision = session.revision();
    assert_eq!(session.touched(), Err(FillError::Pending));
    assert_eq!(session.restyle_selected(style), Err(FillError::Pending));
    assert!(session.pending().is_some(), "not applied");
    assert_eq!(session.revision(), revision);
    session.apply_transform().unwrap();
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 10.0], boxed_text())
        .unwrap();
    assert_eq!(session.restyle_selected(style), Err(FillError::Pending));
    assert!(session.cancel_text());
    assert!(matches!(
        session.restyle_selected(style).unwrap(),
        Outcome::Committed(_)
    ));
}

#[test]
fn restyling_refuses_a_hidden_layer() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session.select_all().unwrap();
    session
        .update_layer(layer, "Hide", |layer| layer.visible = false)
        .unwrap();
    assert_eq!(session.touched(), Err(FillError::HiddenLayer));
}

#[test]
fn a_stroke_begun_while_a_transform_is_pending_is_cut_to_the_moved_selection() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [5.0, 40.0],
        [70.0, 60.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    session.set_transform(Affine::translation(100.0, 0.0));
    session.begin_stroke(&tools, at(120.0, 50.0, 0.0)).unwrap();
    assert!(session.pending().is_none(), "applied at the press");
    let moved = session.selection().cloned();
    assert_eq!(session.live().unwrap().clip, moved);
    session.end_stroke(at(160.0, 50.0, 8.0)).unwrap();
    let ops = ops(&session, layer);
    let Some(Op::Paint {
        clip: Some(clip), ..
    }) = ops.last()
    else {
        panic!("a clipped stroke");
    };
    assert_eq!(
        session.document().store.masks[clip].bounds,
        moved.unwrap().mask().bounds
    );
}

#[test]
fn the_colour_history_keeps_each_colour_once_newest_first_up_to_256() {
    let colour = |index: usize| Rgba8([index as u8, (index >> 8) as u8, 0, 255]);
    let mut history = ColorHistory::default();
    for index in 0..300 {
        history.record(colour(index));
    }
    assert_eq!(history.colors().len(), ColorHistory::CAPACITY);
    assert_eq!(history.colors()[0], colour(299));
    assert_eq!(history.colors()[255], colour(44));
    history.record(colour(100));
    assert_eq!(history.colors()[0], colour(100));
    assert_eq!(history.colors()[1], colour(299));
    assert_eq!(history.colors().len(), ColorHistory::CAPACITY);
    let kept = ColorHistory::from_colors([colour(1), colour(2), colour(1)]);
    assert_eq!(kept.colors(), [colour(1), colour(2)]);
    assert_eq!(
        ColorHistory::from_colors((0..300).map(colour))
            .colors()
            .len(),
        ColorHistory::CAPACITY
    );
    history.clear();
    assert!(history.colors().is_empty());
}

#[test]
fn strokes_fills_and_text_record_their_colour_and_erasing_does_not() {
    let mut session = session();
    let mut tools = Tools::default();
    let red = Rgba8([255, 0, 0, 255]);
    let blue = Rgba8([0, 0, 255, 128]);
    let green = Rgba8([0, 255, 0, 255]);
    tools.color = red;
    draw(&mut session, &tools, 10.0, 60.0);
    assert_eq!(colors(&mut session, &mut tools), [red]);
    set_tool(&mut session, &mut tools, Tool::Eraser).unwrap();
    draw(&mut session, &tools, 10.0, 30.0);
    assert_eq!(colors(&mut session, &mut tools), [red]);
    set_tool(&mut session, &mut tools, Tool::Fill).unwrap();
    tools.color = blue;
    assert!(matches!(
        session.bucket(&tools, [60.0, 50.0], Some(boxed().as_slice())),
        Ok(Outcome::Committed(_))
    ));
    assert_eq!(colors(&mut session, &mut tools), [blue, red]);
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    tools.color = green;
    session
        .place_text(&tools, [30.0, 40.0], boxed_text())
        .unwrap();
    session.apply_text().unwrap();
    assert_eq!(colors(&mut session, &mut tools), [green, blue, red]);
    // Drawing red again moves it to the front; undo keeps the history.
    set_tool(&mut session, &mut tools, Tool::Pen).unwrap();
    tools.color = red;
    draw(&mut session, &tools, 10.0, 60.0);
    session.undo().unwrap();
    assert_eq!(colors(&mut session, &mut tools), [red, green, blue]);
}

#[test]
fn the_settled_document_is_what_applying_gives_and_the_session_stays() {
    let mut session = session();
    let mut tools = Tools::default();
    assert_eq!(session.settled_document(), Ok(None));
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [10.0, 10.0],
        [30.0, 20.0],
        Combine::Replace,
    );
    session.begin_transform().unwrap();
    assert!(session.set_transform(Affine::translation(15.0, 5.0)));
    let revision = session.revision();
    let settled = session.settled_document().unwrap().unwrap();
    assert!(session.pending().is_some());
    assert_eq!(session.revision(), revision);
    session.apply_transform().unwrap();
    assert_eq!(&settled, session.document());
    // Text clipped to the moved selection.
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [30.0, 10.0], boxed_text())
        .unwrap();
    let settled = session.settled_document().unwrap().unwrap();
    assert!(session.placed_text().is_some());
    assert_ne!(&settled, session.document());
    session.apply_text().unwrap();
    assert_eq!(&settled, session.document());
}

#[test]
fn a_pixel_stroke_is_whole_pixels_wide_and_never_antialiased() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    tools.fill.antialias = true;
    tools.choose_preset(
        session.pixel_mode(),
        Tool::Pen,
        *ugu_core::brush::find("pixel-pencil").unwrap(),
    );
    assert!(!tools.fill.antialias, "pixel art fills aliased");
    tools.plain.pen.width = 2.6;
    tools.plain.pen.antialias = true;
    draw(&mut session, &tools, 10.0, 60.0);
    let Op::Paint { stroke, .. } = ops(&session, layer)[0] else {
        panic!("a stroke");
    };
    let stroke = &session.document().store.strokes[&stroke];
    assert_eq!(stroke.brush.engine, BrushEngine::Pixel);
    assert_eq!(stroke.width, 3.0);
    assert!(!stroke.brush.antialias);
}

/// A document at the operation limit, so no further edit fits.
fn full_session() -> (Session, Document) {
    let mut document = Document::new([8, 8]);
    let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
        unreachable!()
    };
    paint.ops = vec![
        Op::Crop {
            offset: [0, 0],
            size: [8, 8]
        };
        limits::OPERATIONS
    ];
    document.validate().unwrap();
    (Session::new(document.clone(), true), document)
}

#[test]
fn a_transform_the_document_cannot_take_stays_pending_and_unsaved() {
    let (mut session, document) = full_session();
    let mut tools = Tools::default();
    session.select_all().unwrap();
    session.begin_transform().unwrap();
    assert!(session.set_transform(Affine::translation(1.0, 0.0)));
    assert!(session.settled_document().is_err());
    assert!(session.apply_transform().is_err());
    assert!(session.pending().is_some());
    assert!(session.is_dirty());
    // What would apply it first is refused instead.
    assert!(set_tool(&mut session, &mut tools, Tool::Eraser).is_err());
    assert_eq!(tools.tool, Tool::Pen);
    assert!(session.set_frame(3).is_err());
    assert_eq!(session.frame(), 0);
    assert!(session.pending().is_some());
    assert_eq!(session.document(), &document);
    // Undo still drops it.
    assert_eq!(session.undo(), Ok(true));
    assert!(session.pending().is_none());
    assert!(!session.is_dirty());
}

#[test]
fn text_the_document_cannot_take_stays_placed_and_unsaved() {
    let (mut session, document) = full_session();
    let mut tools = Tools::default();
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [1.0, 1.0], boxed_text())
        .unwrap();
    assert!(session.apply_text().is_err());
    assert!(session.placed_text().is_some());
    assert!(session.is_dirty());
    assert!(set_tool(&mut session, &mut tools, Tool::Pen).is_err());
    assert!(session.placed_text().is_some());
    assert_eq!(session.document(), &document);
}

#[test]
fn pixel_mode_is_one_step_and_strokes_take_the_pixel_brushes() {
    let mut session = session();
    let mut tools = Tools::default();
    tools.fill.antialias = true;
    let plain = tools.plain.clone();
    session.set_pixel_mode(true).unwrap();
    assert!(session.pixel_mode());
    assert_eq!(session.sampling(Sampling::Smooth), Sampling::Nearest);
    assert_eq!(session.set_pixel_mode(true).unwrap(), Outcome::NoChange);
    session.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(
        session.live().unwrap().template.brush.engine,
        BrushEngine::Pixel
    );
    session.cancel_stroke();

    // A fill in pixel mode never blends its edge, whatever the setting.
    let layer = session.current_layer();
    session
        .bucket(&tools, [100.0, 50.0], Some(&boxed()))
        .unwrap();
    assert!(
        fills(&session, layer)
            .iter()
            .all(|(_, _, antialias, _)| !antialias)
    );

    // Pixel mode takes pixel presets alone.
    tools.choose_preset(true, Tool::Pen, ugu_core::brush::BRUSHES[0]);
    assert!(is_pixel(&tools.pixel.pen.preset));

    // Undone, the mode goes and the brushes out of it were never touched.
    session.undo().unwrap();
    session.undo().unwrap();
    assert!(!session.pixel_mode());
    assert_eq!(session.sampling(Sampling::Smooth), Sampling::Smooth);
    assert_eq!(tools.plain, plain);
    assert!(tools.fill.antialias);
    session.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(
        session.live().unwrap().template.brush.engine,
        BrushEngine::Line
    );
}

#[test]
fn documents_in_and_out_of_pixel_mode_keep_their_own_brushes() {
    let mut tools = Tools::default();
    let mut plain = session();
    let mut pixel = session();
    pixel.set_pixel_mode(true).unwrap();
    tools.choose_preset(plain.pixel_mode(), Tool::Pen, ugu_core::brush::BRUSHES[3]);
    tools.plain.pen.width = 17.0;
    tools.pixel.pen.width = 4.0;
    for _ in 0..2 {
        let layer = pixel.current_layer();
        draw(&mut pixel, &tools, 10.0, 60.0);
        let Some(Op::Paint { stroke, .. }) = ops(&pixel, layer).last().cloned() else {
            panic!("a stroke");
        };
        let stroke = &pixel.document().store.strokes[&stroke];
        assert_eq!(stroke.brush.engine, BrushEngine::Pixel);
        assert_eq!(stroke.width, 4.0);

        let layer = plain.current_layer();
        draw(&mut plain, &tools, 10.0, 60.0);
        let Some(Op::Paint { stroke, .. }) = ops(&plain, layer).last().cloned() else {
            panic!("a stroke");
        };
        let stroke = &plain.document().store.strokes[&stroke];
        assert_eq!(stroke.brush, ugu_core::brush::BRUSHES[3].brush);
        assert_eq!(stroke.width, 17.0);
    }

    // A pixel brush chosen out of pixel mode is the user's and stays.
    let pencil = *ugu_core::brush::find("pixel-pencil").unwrap();
    tools.choose_preset(false, Tool::Pen, pencil);
    assert_eq!(tools.plain.pen.preset.id, pencil.id);
    assert!(!tools.fill.antialias, "pixel art fills aliased");
}

#[test]
fn the_background_changes_as_one_step_and_can_be_transparent() {
    let mut session = session();
    let white = session.document().background;
    let clear = Rgba8([0, 0, 0, 0]);
    session.set_background(clear).unwrap();
    assert_eq!(session.document().background, clear);
    assert_eq!(session.set_background(clear).unwrap(), Outcome::NoChange);
    assert_eq!(session.undo_label(), Some("Canvas background"));
    assert!(session.undo().unwrap());
    assert_eq!(session.document().background, white);
}

#[test]
fn pixel_mode_stays_through_animation_changes() {
    let mut session = session();
    session.set_pixel_mode(true).unwrap();
    let wobble = session.document().wobble;
    session.set_animation(12, 10.0, wobble).unwrap();
    assert!(session.pixel_mode());
}

#[test]
fn a_stroke_takes_the_tool_s_opacity_and_each_preset_keeps_its_own() {
    let mut session = session();
    let mut tools = Tools::default();
    tools.plain.pen.opacity = 0.4;
    draw(&mut session, &tools, 10.0, 60.0);
    let drawn = session.document().store.strokes.values().next().unwrap();
    assert_eq!(drawn.brush.opacity, 0.4);

    let other = ugu_core::brush::BRUSHES[2];
    let first = tools.plain.pen.preset;
    tools.plain.choose(Tool::Pen, other);
    assert_eq!(tools.plain.pen.opacity, other.brush.opacity);
    tools.plain.choose(Tool::Pen, first);
    assert_eq!(tools.plain.pen.opacity, 0.4);
}

#[test]
fn a_pixel_brush_draws_opaque_whatever_the_opacity() {
    let mut session = session();
    session.set_pixel_mode(true).unwrap();
    let mut tools = Tools::default();
    tools.pixel.pen.opacity = 0.3;
    draw(&mut session, &tools, 10.0, 60.0);
    let drawn = session.document().store.strokes.values().next().unwrap();
    assert_eq!(drawn.brush.engine, BrushEngine::Pixel);
    assert_eq!(drawn.brush.opacity, 1.0);
}

#[test]
fn a_shape_is_one_pen_stroke_along_its_outline() {
    let mut session = session();
    let tools = Tools {
        tool: Tool::Shape,
        color: Rgba8([200, 10, 10, 255]),
        shape: ShapeSettings {
            shape: Shape::Rectangle,
            ..ShapeSettings::DEFAULT
        },
        ..Tools::default()
    };
    let layer = session.current_layer();
    session.begin_shape(&tools, [10.0, 20.0]).unwrap();
    assert!(session.drag_shape([30.0, 30.0], Drag::default()));
    assert!(!session.drag_shape([30.0, 30.0], Drag::default()));
    let outcome = session.end_shape([60.0, 70.0], Drag::default()).unwrap();
    assert!(matches!(outcome, Outcome::Committed(_)));
    assert!(session.live().is_none());
    let [Op::Paint { stroke, .. }] = ops(&session, layer)[..] else {
        panic!("one stroke");
    };
    let stroke = &session.document().store.strokes[&stroke];
    let pen = tools.plain.pen;
    assert_eq!(stroke.width, pen.width);
    assert_eq!(stroke.brush.engine, pen.preset.brush.engine);
    assert_eq!(stroke.color, tools.color);
    let expected: Vec<[f32; 2]> = outline(tools.shape, [10.0, 20.0], [60.0, 70.0], Drag::default())
        .into_iter()
        .map(|point| point.map(|value| value as f32))
        .collect();
    let points: Vec<[f32; 2]> = stroke
        .points
        .iter()
        .map(|point| [point.x, point.y])
        .collect();
    assert_eq!(points, expected);
    assert!(stroke.points.iter().all(|point| point.pressure == 1.0));
    assert_eq!(session.undo_label(), Some("Draw"));

    // A click draws nothing; Esc's cancel leaves nothing.
    session.begin_shape(&tools, [5.0, 5.0]).unwrap();
    assert_eq!(
        session.end_shape([5.2, 5.0], Drag::default()),
        Ok(Outcome::NoChange)
    );
    session.begin_shape(&tools, [5.0, 5.0]).unwrap();
    session.drag_shape([50.0, 50.0], Drag::default());
    session.cancel_stroke();
    assert_eq!(ops(&session, layer).len(), 1);
}

#[test]
fn a_filled_shape_fills_under_its_outline_in_one_step_or_fills_alone() {
    let mut session = session();
    let layer = session.current_layer();
    let mut tools = Tools {
        tool: Tool::Shape,
        color: Rgba8([10, 120, 200, 200]),
        shape: ShapeSettings {
            shape: Shape::Rectangle,
            paint: ShapePaint::Both,
            ..ShapeSettings::DEFAULT
        },
        ..Tools::default()
    };
    tools.plain.pen.opacity = 0.5;
    session.begin_shape(&tools, [10.0, 20.0]).unwrap();
    session.end_shape([60.0, 70.0], Drag::default()).unwrap();
    let [
        Op::Fill {
            coverage, color, ..
        },
        Op::Paint { .. },
    ] = ops(&session, layer)[..]
    else {
        panic!("a fill under a stroke: {:?}", ops(&session, layer));
    };
    assert_eq!(color, Rgba8([10, 120, 200, 100]));
    let mask = &session.document().store.masks[&coverage];
    assert!(mask.contains(35, 45));
    assert!(!mask.contains(5, 45) && !mask.contains(65, 45));
    assert_eq!(session.undo_label(), Some("Draw"));
    session.undo().unwrap();
    assert!(ops(&session, layer).is_empty());

    tools.shape.paint = ShapePaint::Fill;
    session.begin_shape(&tools, [10.0, 20.0]).unwrap();
    assert!(!session.live().unwrap().outlined);
    session.end_shape([60.0, 70.0], Drag::default()).unwrap();
    assert!(matches!(ops(&session, layer)[..], [Op::Fill { .. }]));

    // A line has nothing inside, so it is drawn whatever the choice.
    tools.shape.shape = Shape::Line;
    session.begin_shape(&tools, [10.0, 20.0]).unwrap();
    session.end_shape([60.0, 70.0], Drag::default()).unwrap();
    assert!(matches!(
        ops(&session, layer)[..],
        [Op::Fill { .. }, Op::Paint { .. }]
    ));
}

#[test]
fn a_shape_in_pixel_mode_runs_through_pixel_centres() {
    let mut document = Document::new([64, 64]);
    document.pixel = true;
    let mut session = Session::new(document, false);
    let tools = Tools {
        tool: Tool::Shape,
        shape: ShapeSettings {
            shape: Shape::Line,
            ..ShapeSettings::DEFAULT
        },
        ..Tools::default()
    };
    session.begin_shape(&tools, [3.2, 4.9]).unwrap();
    session.end_shape([20.7, 4.1], Drag::default()).unwrap();
    let layer = session.current_layer();
    let [Op::Paint { stroke, .. }] = ops(&session, layer)[..] else {
        panic!("one stroke");
    };
    let stroke = &session.document().store.strokes[&stroke];
    assert_eq!(stroke.brush.engine, BrushEngine::Pixel);
    assert!(stroke.points.iter().all(|point| point.y == 4.5));
    let ends = [stroke.points[0].x, stroke.points.last().unwrap().x];
    assert_eq!(ends, [3.5, 20.5]);
}

#[test]
fn a_filled_shape_in_pixel_mode_takes_its_edge_pixels_on_every_side() {
    for shape in [Shape::Rectangle, Shape::Ellipse] {
        let mut document = Document::new([40, 40]);
        document.pixel = true;
        let mut session = Session::new(document, false);
        let tools = Tools {
            tool: Tool::Shape,
            shape: ShapeSettings {
                shape,
                paint: ShapePaint::Fill,
                ..ShapeSettings::DEFAULT
            },
            ..Tools::default()
        };
        // From the centre of pixel 10 to the centre of pixel 30 both ways.
        session.begin_shape(&tools, [10.2, 10.7]).unwrap();
        session.end_shape([30.9, 30.1], Drag::default()).unwrap();
        let layer = session.current_layer();
        let [Op::Fill { coverage, .. }] = ops(&session, layer)[..] else {
            panic!("one fill: {:?}", ops(&session, layer));
        };
        let mask = &session.document().store.masks[&coverage];
        for y in 0..40 {
            for x in 0..40 {
                // Mirrored about the middle, at 20.5, either way.
                let at = mask.contains(x, y);
                assert_eq!(at, mask.contains(40 - x, y), "{shape:?} {x},{y}");
                assert_eq!(at, mask.contains(x, 40 - y), "{shape:?} {x},{y}");
            }
        }
        assert!(mask.contains(10, 20) && mask.contains(30, 20), "{shape:?}");
        assert!(!mask.contains(9, 20) && !mask.contains(31, 20), "{shape:?}");
    }
}

fn moved_by(x: f64) -> ugu_core::keys::Pose {
    ugu_core::keys::Pose {
        offset: [x, 0.0],
        ..ugu_core::keys::Pose::REST
    }
}

#[test]
fn a_stroke_past_the_layer_s_reach_is_refused_instead_of_cut_short() {
    // Shrunk to a twentieth about the middle, the canvas edge is past the
    // farthest layer pixel a point can be stored at.
    let mut session = Session::new(Document::new([4096, 4096]), false);
    let tools = Tools::default();
    let layer = session.current_layer();
    let pose = ugu_core::keys::Pose {
        scale: 0.05,
        ..ugu_core::keys::Pose::REST
    };
    session.set_pose(layer, pose, [2048.0, 2048.0]).unwrap();
    let before = session.document().clone();
    assert_eq!(
        session.begin_stroke(&tools, at(4000.0, 2048.0, 0.0)),
        Err(StrokeRefused::OutOfReach)
    );
    // Begun within reach and taken past it.
    session
        .begin_stroke(&tools, at(3000.0, 2048.0, 0.0))
        .unwrap();
    session.extend_stroke(at(3500.0, 2048.0, 8.0));
    assert!(matches!(
        session.end_stroke(at(4000.0, 2048.0, 16.0)),
        Err(EditError::Store(ugu_core::store::StoreError::StrokePoint(
            _
        )))
    ));
    assert_eq!(*session.document(), before);
    // Text there stays placed, to be moved back or given up.
    let mut tools = tools;
    set_tool(&mut session, &mut tools, Tool::Text).unwrap();
    session
        .place_text(&tools, [4000.0, 2048.0], boxed_text())
        .unwrap();
    assert!(matches!(
        session.apply_text(),
        Err(EditError::Store(ugu_core::store::StoreError::StrokePoint(
            _
        )))
    ));
    assert!(session.placed_text().is_some());
    session
        .place_text(&tools, [2000.0, 2048.0], boxed_text())
        .unwrap();
    assert!(matches!(session.apply_text(), Ok(Outcome::Committed(_))));
}

#[test]
fn drawing_on_a_moved_layer_goes_into_its_own_pixels() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    // Moved 30 right on frame 0, back where it is drawn on frame 10.
    session.set_pose(layer, moved_by(30.0), [0.0, 0.0]).unwrap();
    session.set_frame(10).unwrap();
    session.set_pose(layer, moved_by(0.0), [0.0, 0.0]).unwrap();
    session.set_frame(0).unwrap();
    assert_eq!(session.to_layer([50.0, 50.0]), [20.0, 50.0]);
    draw(&mut session, &tools, 40.0, 80.0);
    let stroke = session.document().store.strokes.values().next().unwrap();
    let xs: Vec<f32> = stroke.points.iter().map(|point| point.x).collect();
    assert_eq!(xs[0], 10.0);
    assert_eq!(*xs.last().unwrap(), 50.0);
    // On frame 10 the layer, and so the stroke, is shown where it is drawn.
    assert_eq!(session.document().transform(layer, 10), None);
}

#[test]
fn a_paste_from_a_moved_layer_is_selected_where_it_is_shown() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    // Moved 30 right on frame 0, back where it is drawn on frame 20.
    session.set_pose(layer, moved_by(30.0), [0.0, 0.0]).unwrap();
    session.set_frame(20).unwrap();
    session.set_pose(layer, moved_by(0.0), [0.0, 0.0]).unwrap();
    session.set_frame(0).unwrap();
    let shown = Selection::of_shape(
        &ugu_core::selection::Shape::Rectangle([40.0, 30.0], [90.0, 70.0]),
        [200, 100],
    );
    session
        .history_mut()
        .unwrap()
        .select("Select", shown.clone());
    let clip = session.copy().unwrap();
    session.paste(&clip).unwrap();
    assert_eq!(
        session.selection().map(|selection| &**selection),
        shown.as_ref()
    );
    // Moving it cuts the pasted pixels the clip holds.
    let pending = session.pending().unwrap();
    let (cut, _) = pending.in_layer(session.layer_transform()).unwrap();
    assert_eq!(cut, clip.selection);

    // A document with fewer frames takes the keys that fit in it.
    let mut short = Document::new([200, 100]);
    short.frames = 10;
    let mut other = Session::new(short, false);
    assert!(matches!(other.paste(&clip), Ok(Outcome::Committed(_))));
    let keys = other
        .document()
        .layer(other.current_layer())
        .unwrap()
        .keys();
    assert_eq!(
        keys.keys.iter().map(|key| key.frame).collect::<Vec<_>>(),
        [0]
    );
    assert_eq!(
        other.selection().map(|selection| &**selection),
        shown.as_ref()
    );
}

#[test]
fn a_selection_cuts_a_moved_layer_where_it_is_shown() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session
        .set_pose(layer, moved_by(100.0), [0.0, 0.0])
        .unwrap();
    session.history_mut().unwrap().select(
        "Select",
        Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([110.0, 0.0], [150.0, 100.0]),
            [200, 100],
        ),
    );
    session.begin_stroke(&tools, at(120.0, 50.0, 0.0)).unwrap();
    let clip = session.live().unwrap().clip.clone().unwrap();
    assert_eq!(clip.mask().bounds[0], 10);
    session.cancel_stroke();
    // A selection over none of its pixels refuses the stroke.
    session.history_mut().unwrap().select(
        "Select",
        Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([0.0, 0.0], [50.0, 100.0]),
            [200, 100],
        ),
    );
    assert_eq!(
        session.begin_stroke(&tools, at(20.0, 50.0, 0.0)),
        Err(StrokeRefused::OutsideSelection)
    );
}

#[test]
fn a_pose_keys_the_frame_shown_and_toggling_takes_it_away() {
    let mut session = session();
    let layer = session.current_layer();
    session.set_frame(4).unwrap();
    session
        .set_pose(layer, moved_by(8.0), [100.0, 50.0])
        .unwrap();
    let keys = session.document().layer(layer).unwrap().keys().clone();
    assert_eq!(keys.pivot, [100.0, 50.0]);
    assert_eq!(keys.keys.len(), 1);
    assert_eq!(keys.keys[0].frame, 4);
    assert_eq!(session.undo_label(), Some("Move layer on this frame"));
    // A later pose keeps the first pivot.
    session.set_frame(9).unwrap();
    session.set_pose(layer, moved_by(2.0), [0.0, 0.0]).unwrap();
    assert_eq!(
        session.document().layer(layer).unwrap().keys().pivot,
        [100.0, 50.0]
    );
    // Toggling on a frame without a key keys the pose shown there.
    session.set_frame(6).unwrap();
    let shown = session.pose(layer);
    session.toggle_key(layer, [0.0, 0.0]).unwrap();
    assert_eq!(session.key_here(layer).unwrap().pose, shown);
    session.toggle_key(layer, [0.0, 0.0]).unwrap();
    assert!(session.key_here(layer).is_none());
    assert_eq!(session.neighbour_key(1), Some(9));
    assert_eq!(session.neighbour_key(-1), Some(4));
}

#[test]
fn a_dragged_pose_shows_until_it_is_keyed_or_dropped() {
    let mut session = session();
    let layer = session.current_layer();
    let revision = session.revision();
    session.drag_pose(layer, moved_by(5.0));
    assert_eq!(session.pose(layer), moved_by(5.0));
    assert!(session.shown_document().transform(layer, 0).is_some());
    assert!(session.document().transform(layer, 0).is_none());
    assert_eq!(session.revision(), revision);
    assert!(session.cancel_pose());
    assert_eq!(session.pose(layer), ugu_core::keys::Pose::REST);
    session.drag_pose(layer, moved_by(5.0));
    session.end_pose([0.0, 0.0]).unwrap();
    assert_eq!(session.pose(layer), moved_by(5.0));
    assert!(session.posing().is_none());
}

#[test]
fn undoing_or_redoing_drops_a_dragged_pose() {
    let mut session = session();
    let layer = session.current_layer();
    session.set_frame(3).unwrap();
    session.set_pose(layer, moved_by(4.0), [0.0, 0.0]).unwrap();
    session.drag_pose(layer, moved_by(9.0));
    assert!(session.undo().unwrap());
    assert_eq!(session.end_pose([0.0, 0.0]).unwrap(), Outcome::NoChange);
    assert!(session.key_here(layer).is_none());
    session.drag_pose(layer, moved_by(9.0));
    assert!(session.redo().unwrap());
    assert_eq!(session.end_pose([0.0, 0.0]).unwrap(), Outcome::NoChange);
    assert_eq!(session.key_here(layer).unwrap().pose, moved_by(4.0));
}

#[test]
fn a_pasted_key_takes_the_pose_and_easing_on_this_frame_in_one_step() {
    let mut session = session();
    let layer = session.current_layer();
    let key = ugu_core::keys::Key {
        frame: 0,
        pose: ugu_core::keys::Pose {
            offset: [5.0, 6.0],
            opacity: 0.5,
            ..ugu_core::keys::Pose::REST
        },
        ease: ugu_core::keys::Ease::Hold,
    };
    session.set_frame(3).unwrap();
    session.paste_key(layer, key, [1.0, 2.0]).unwrap();
    let pasted = session.key_here(layer).unwrap();
    assert_eq!(
        (pasted.frame, pasted.pose, pasted.ease),
        (3, key.pose, key.ease)
    );
    assert_eq!(
        session.document().layer(layer).unwrap().keys().pivot,
        [1.0, 2.0]
    );
    assert_eq!(session.undo_label(), Some("Paste key"));
}

#[test]
fn a_new_pivot_keeps_every_key_where_it_puts_the_layer() {
    let mut session = session();
    let layer = session.current_layer();
    let pose = ugu_core::keys::Pose {
        offset: [3.0, -2.0],
        rotation: 30.0,
        scale: 1.5,
        flip: true,
        opacity: 1.0,
    };
    session.set_pose(layer, pose, [10.0, 10.0]).unwrap();
    let before = session.document().transform(layer, 0).unwrap();
    session.set_pivot(layer, [80.0, 40.0]).unwrap();
    let after = session.document().transform(layer, 0).unwrap();
    for point in [[0.0, 0.0], [50.0, 70.0]] {
        let [a, b] = [before.apply(point), after.apply(point)];
        assert!((a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    }
}

#[test]
fn cels_follow_the_frame_and_an_empty_frame_gets_a_new_cel_to_draw_on() {
    let mut session = session();
    let tools = Tools::default();
    let first = session.current_layer();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    assert_eq!(session.current_layer(), first);
    // Frame 5 shows nothing: the folder becomes current.
    session.set_frame(5).unwrap();
    session.expose(None).unwrap();
    assert_eq!(session.current_layer(), folder);
    session.set_frame(0).unwrap();
    assert_eq!(session.current_layer(), folder);
    session.select_layer(first).unwrap();
    session.set_frame(6).unwrap();
    assert_eq!(session.current_layer(), folder);
    // Drawing there adds a cel shown from frame 6, without asking.
    draw(&mut session, &tools, 10.0, 40.0);
    let cel = session.current_layer();
    assert_ne!(cel, first);
    assert_eq!(session.exposed(folder), Some(cel));
    assert_eq!(session.undo_label(), Some("Draw"));
    session.set_frame(2).unwrap();
    assert_eq!(session.current_layer(), first);
    session.set_frame(7).unwrap();
    assert_eq!(session.current_layer(), cel);
    // New cel on another frame.
    session.set_frame(12).unwrap();
    session.new_cel().unwrap();
    let third = session.current_layer();
    assert_eq!(session.exposed(folder), Some(third));
    assert_eq!(session.document().validate(), Ok(()));
}

#[test]
fn undo_during_automatic_cel_drawing_keeps_the_previous_redo() {
    let mut session = session();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    let empty = session.document().clone();
    session.select_all().unwrap();
    session.deselect().unwrap();
    session.undo().unwrap();
    assert_eq!(session.redo_label(), Some("Deselect"));
    session
        .begin_stroke(&Tools::default(), at(10., 50., 0.))
        .unwrap();
    assert_ne!(session.current_layer(), folder);
    session.undo().unwrap();
    assert_eq!(session.current_layer(), folder);
    assert_eq!(session.document(), &empty);
    assert!(session.selection().is_none());
    assert!(session.redo().unwrap());
    assert!(session.selection().is_some());
    assert_eq!(session.redo_label(), Some("Deselect"));
    assert!(session.redo().unwrap());
    assert_eq!(session.document(), &empty);
}

#[test]
fn a_cel_taken_back_after_a_refused_fill_leaves_redo_as_it_was() {
    let mut session = session();
    let tools = Tools::default();
    session.make_animation_folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    for corner in [5.0, 8.0] {
        session.history_mut().unwrap().select(
            "Select",
            Selection::of_shape(
                &ugu_core::selection::Shape::Rectangle([0.0, 0.0], [corner, corner]),
                [200, 100],
            ),
        );
    }
    session.undo().unwrap();
    assert_eq!(session.redo_label(), Some("Select"));
    assert_eq!(
        session.bucket(&tools, [100.0, 50.0], None),
        Err(FillError::OutsideSelection)
    );
    assert_eq!(session.redo_label(), Some("Select"));
}

#[test]
fn a_cel_added_to_draw_on_is_one_step_with_the_drawing_and_gone_without_it() {
    let mut session = session();
    let tools = Tools::default();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    let cels = |session: &Session| match &session.document().layer(folder).unwrap().kind {
        LayerKind::Group(group) => group.children.len(),
        LayerKind::Paint(_) | LayerKind::Filter(_) => unreachable!(),
    };
    let label = session.undo_label().map(str::to_owned);
    // A stroke given up leaves no cel and no step.
    session.begin_stroke(&tools, at(10.0, 50.0, 0.0)).unwrap();
    session.cancel_stroke();
    assert_eq!(cels(&session), 1);
    assert_eq!(session.undo_label().map(str::to_owned), label);
    assert_eq!(session.current_layer(), folder);
    // Nor does one refused, or a fill, outside the selection.
    session.history_mut().unwrap().select(
        "Select",
        Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([0.0, 0.0], [5.0, 5.0]),
            [200, 100],
        ),
    );
    assert_eq!(
        session.bucket(&tools, [100.0, 50.0], None),
        Err(FillError::OutsideSelection)
    );
    assert_eq!(cels(&session), 1);
    assert_eq!(session.current_layer(), folder);
    session.deselect().unwrap();
    // One drawn is one step with its cel.
    draw(&mut session, &tools, 10.0, 40.0);
    assert_eq!(cels(&session), 2);
    assert_eq!(session.undo_label(), Some("Draw"));
    session.undo().unwrap();
    assert_eq!(cels(&session), 1);
    assert_eq!(session.undo_label(), Some("Deselect"));
}

#[test]
fn fewer_frames_drop_the_keys_past_them_in_the_same_step() {
    let mut session = session();
    let layer = session.current_layer();
    session.set_frame(25).unwrap();
    session.set_pose(layer, moved_by(3.0), [0.0, 0.0]).unwrap();
    let document = session.document();
    let (fps, wobble) = (document.frames_per_second, document.wobble);
    session.set_animation(10, fps, wobble).unwrap();
    assert!(session.document().layer(layer).unwrap().keys().is_empty());
    session.undo().unwrap();
    assert_eq!(
        session.document().layer(layer).unwrap().keys().keys.len(),
        1
    );
}

#[test]
fn a_bucket_on_a_moved_layer_fills_its_own_pixels_under_the_click() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session.set_pose(layer, moved_by(50.0), [0.0, 0.0]).unwrap();
    // A reference of the layer alone in its own pixels: transparent.
    let reference = vec![[0u8; 4]; 200 * 100];
    session
        .bucket(&tools, [60.0, 50.0], Some(&reference))
        .unwrap();
    let Op::Fill { coverage, .. } = ops(&session, layer)[0] else {
        panic!("a fill");
    };
    let mask = &session.document().store.masks[&coverage];
    // The whole layer is one area; it is filled where it is drawn.
    assert_eq!(mask.bounds, [0, 0, 200, 100]);
}

/// The strokes drawn on `layer`, in order.
fn strokes_on(session: &Session, layer: LayerId) -> Vec<Stroke> {
    ops(session, layer)
        .iter()
        .filter_map(|op| match op {
            Op::Paint { stroke, .. } | Op::Erase { stroke, .. } => {
                Some(session.document().store.strokes[stroke].clone())
            }
            _ => None,
        })
        .collect()
}

fn mirrored(session: &mut Session) {
    let symmetry = Symmetry {
        on: true,
        ..session.symmetry()
    };
    session.set_symmetry(symmetry);
}

#[test]
fn the_symmetry_ruler_draws_the_mirrored_stroke_in_the_same_undo_step() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    mirrored(&mut session);
    draw(&mut session, &tools, 10.0, 60.0);
    let strokes = strokes_on(&session, layer);
    assert_eq!(strokes.len(), 2);
    let [hand, copy] = [&strokes[0], &strokes[1]];
    assert_eq!(hand.points.len(), copy.points.len());
    for (hand, copy) in hand.points.iter().zip(copy.points.iter()) {
        // Mirrored about x = 100, the middle of the 200 wide canvas.
        assert_eq!(
            [copy.x, copy.y, copy.pressure],
            [200.0 - hand.x, hand.y, hand.pressure]
        );
    }
    assert_ne!(hand.seed, copy.seed, "each wobbles as a stroke of its own");
    assert_eq!(
        [hand.width, hand.brush.opacity],
        [copy.width, copy.brush.opacity]
    );
    assert!(session.undo().unwrap());
    assert!(ops(&session, layer).is_empty());
}

/// Two closed boxes mirrored about x = 100, the ruler's upright line.
fn two_boxes() -> Vec<[u8; 4]> {
    let mut pixels = vec![[0; 4]; 200 * 100];
    for [left, right] in [[20, 60], [140, 180]] {
        for y in 20..80 {
            for x in left..right {
                if !(left + 2..right - 2).contains(&x) || !(22..78).contains(&y) {
                    pixels[y * 200 + x] = [0, 0, 0, 255];
                }
            }
        }
    }
    pixels
}

#[test]
fn the_ruler_fills_the_mirrored_area_too_in_one_fill() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    let reference = two_boxes();
    let read = Some(reference.as_slice());
    let filled = |session: &Session| -> Vec<[i32; 4]> {
        fills(session, layer)
            .into_iter()
            .map(|(coverage, ..)| session.document().store.masks[&coverage].bounds)
            .collect()
    };
    session.bucket(&tools, [40.0, 50.0], read).unwrap();
    assert_eq!(filled(&session), [[21, 21, 38, 58]]);
    assert!(session.undo().unwrap());
    // With the ruler, the mirrored box is filled by the same fill, undone
    // in one step.
    mirrored(&mut session);
    session.bucket(&tools, [40.0, 50.0], read).unwrap();
    assert_eq!(filled(&session), [[21, 21, 158, 58]]);
    assert!(session.undo().unwrap());
    assert!(fills(&session, layer).is_empty());
    // A repeat that lands in the area clicked adds nothing.
    let mut wide = vec![[0; 4]; 200 * 100];
    for y in 20..80 {
        for x in 20..180 {
            if !(22..178).contains(&x) || !(22..78).contains(&y) {
                wide[y * 200 + x] = [0, 0, 0, 255];
            }
        }
    }
    session
        .bucket(&tools, [40.0, 50.0], Some(wide.as_slice()))
        .unwrap();
    assert_eq!(filled(&session), [[21, 21, 158, 58]]);
}

#[test]
fn the_ruler_mirrors_erasing_and_the_lift_too() {
    let mut session = session();
    let mut tools = Tools::default();
    let layer = session.current_layer();
    mirrored(&mut session);
    tools.tool = Tool::Eraser;
    session.begin_stroke(&tools, at(10.0, 50.0, 0.0)).unwrap();
    session.extend_stroke(at(20.0, 50.0, 8.0));
    // Lifted close to the last point, which the lift replaces.
    session.end_stroke(at(20.25, 50.5, 16.0)).unwrap();
    let ops = ops(&session, layer);
    assert!(matches!(ops[..], [Op::Erase { .. }, Op::Erase { .. }]));
    let strokes = strokes_on(&session, layer);
    let last = |stroke: &Stroke| *stroke.points.last().unwrap();
    assert_eq!([last(&strokes[0]).x, last(&strokes[0]).y], [20.25, 50.5]);
    assert_eq!([last(&strokes[1]).x, last(&strokes[1]).y], [179.75, 50.5]);
    assert_eq!(strokes[0].points.len(), strokes[1].points.len());
}

#[test]
fn the_ruler_is_on_the_canvas_as_shown_on_a_moved_layer() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session.set_pose(layer, moved_by(30.0), [0.0, 0.0]).unwrap();
    mirrored(&mut session);
    draw(&mut session, &tools, 40.0, 60.0);
    let strokes = strokes_on(&session, layer);
    // Shown at 40, mirrored to 160 on the canvas: 10 and 130 in the layer.
    assert_eq!(strokes[0].points[0].x, 10.0);
    assert_eq!(strokes[1].points[0].x, 130.0);
}

#[test]
fn the_rulers_centre_keeps_its_share_of_the_canvas() {
    let mut session = session();
    let symmetry = Symmetry {
        centre: [50.0, 25.0],
        ..session.symmetry()
    };
    session.set_symmetry(symmetry);
    session
        .resample_image([400, 200], Sampling::Smooth)
        .unwrap();
    assert_eq!(session.symmetry().centre, [100.0, 50.0]);
    session.undo().unwrap();
    assert_eq!(session.symmetry().centre, [50.0, 25.0]);
}

#[test]
fn shapes_are_not_repeated_by_the_ruler() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    mirrored(&mut session);
    session.begin_shape(&tools, [10.0, 10.0]).unwrap();
    session.drag_shape([40.0, 40.0], Drag::default());
    session.end_shape([40.0, 40.0], Drag::default()).unwrap();
    assert_eq!(strokes_on(&session, layer).len(), 1);
}

/// Asserts that `points` run straight from `from` to `to`, no more than a
/// shape outline's step apart.
fn assert_line(points: &[Point], from: [f32; 2], to: [f32; 2]) {
    let first = points.first().unwrap();
    let last = points.last().unwrap();
    assert_eq!([first.x, first.y], from);
    assert_eq!([last.x, last.y], to);
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    for point in points {
        let across = (point.x - from[0]) * dy - (point.y - from[1]) * dx;
        assert!(
            across.abs() / dx.hypot(dy) < 1e-3,
            "{point:?} is off the line"
        );
    }
    for pair in points.windows(2) {
        let step = (pair[1].x - pair[0].x).hypot(pair[1].y - pair[0].y);
        assert!(step > 0.0 && step <= 2.0 + 1e-4, "a step of {step}");
    }
}

#[test]
fn a_joined_stroke_starts_with_a_line_from_where_the_last_one_lifted() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    assert_eq!(session.stroke_end(), None);
    draw(&mut session, &tools, 10.0, 60.0);
    assert_eq!(session.stroke_end(), Some([60.0, 50.0]));

    session
        .begin_joined_stroke(&tools, at(100.0, 80.0, 0.0))
        .unwrap();
    session.end_stroke(at(100.0, 80.0, 8.0)).unwrap();
    let strokes = strokes_on(&session, layer);
    assert_eq!(strokes.len(), 2);
    assert_line(&strokes[1].points, [60.0, 50.0], [100.0, 80.0]);
    // A mouse draws the line at full pressure, as any stroke.
    assert!(strokes[1].points.iter().all(|point| point.pressure == 1.0));
    assert_eq!(session.stroke_end(), Some([100.0, 80.0]));
    assert_eq!(session.undo_label(), Some("Draw"));
    assert!(session.undo().unwrap());
    assert_eq!(strokes_on(&session, layer).len(), 1);
}

#[test]
fn a_joined_stroke_goes_on_freehand_from_the_press() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    session
        .begin_joined_stroke(&tools, at(100.0, 50.0, 0.0))
        .unwrap();
    session.extend_stroke(at(110.0, 60.0, 8.0));
    session.end_stroke(at(120.0, 70.0, 16.0)).unwrap();
    let points = &strokes_on(&session, layer)[1].points;
    let press = points.iter().position(|point| point.x == 100.0).unwrap();
    assert_line(&points[..=press], [60.0, 50.0], [100.0, 50.0]);
    let after: Vec<[f32; 2]> = points[press + 1..].iter().map(|p| [p.x, p.y]).collect();
    assert_eq!(after, [[110.0, 60.0], [120.0, 70.0]]);
}

#[test]
fn a_joined_stroke_without_one_before_or_at_the_same_spot_is_a_plain_one() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session
        .begin_joined_stroke(&tools, at(30.0, 30.0, 0.0))
        .unwrap();
    assert_eq!(session.live().unwrap().points.len(), 1);
    session.end_stroke(at(30.0, 30.0, 8.0)).unwrap();
    session
        .begin_joined_stroke(&tools, at(30.5, 30.0, 0.0))
        .unwrap();
    assert_eq!(session.live().unwrap().points.len(), 1);
    session.end_stroke(at(30.5, 30.0, 8.0)).unwrap();
    assert_eq!(strokes_on(&session, layer).len(), 2);
}

#[test]
fn a_joined_line_takes_the_pressure_of_the_press() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    let pressed = |x: f64, pressure: f32, time: f64| InputPoint {
        position: [x, 20.0],
        pressure: Some(pressure),
        time,
    };
    session
        .begin_stroke(&tools, pressed(10.0, 0.3, 0.0))
        .unwrap();
    session.end_stroke(pressed(20.0, 0.0, 8.0)).unwrap();
    session
        .begin_joined_stroke(&tools, pressed(60.0, 0.6, 0.0))
        .unwrap();
    session.end_stroke(pressed(60.0, 0.0, 8.0)).unwrap();
    let points = &strokes_on(&session, layer)[1].points;
    assert_line(points, [20.0, 20.0], [60.0, 20.0]);
    assert!(points.iter().all(|point| point.pressure == 0.6));
}

#[test]
fn orienting_the_canvas_drops_the_pose_preview_and_join_anchor() {
    use ugu_core::ops::Orientation;
    for turn in [Orientation::RotateCw90, Orientation::FlipHorizontal] {
        let mut s = session();
        let tools = Tools::default();
        draw(&mut s, &tools, 10., 160.);
        let layer = s.current_layer();
        s.drag_pose(layer, moved_by(5.));
        s.orient_canvas(turn).unwrap();
        assert_eq!(s.stroke_end(), None);
        assert!(s.posing().is_none());
        assert_eq!(s.document().canvas, turn.new_size([200, 100]));
        s.begin_joined_stroke(&tools, at(30., 75., 0.)).unwrap();
        assert_eq!(s.live().unwrap().points.len(), 1);
        s.cancel_stroke();
        s.undo().unwrap();
        assert_eq!(s.document().canvas, [200, 100]);
        s.redo().unwrap();
        assert_eq!(s.document().canvas, turn.new_size([200, 100]));
    }
}

#[test]
fn undo_and_canvas_changes_forget_where_the_last_stroke_lifted() {
    let mut session = session();
    let tools = Tools::default();
    draw(&mut session, &tools, 10.0, 60.0);
    session.undo().unwrap();
    assert_eq!(session.stroke_end(), None);
    session.redo().unwrap();
    assert_eq!(session.stroke_end(), None);

    draw(&mut session, &tools, 10.0, 60.0);
    session.crop_canvas([10, 0], [200, 100]).unwrap();
    assert_eq!(session.stroke_end(), None);
    draw(&mut session, &tools, 10.0, 60.0);
    session
        .resample_image([400, 200], Sampling::Smooth)
        .unwrap();
    assert_eq!(session.stroke_end(), None);

    // A shape is not drawn by hand.
    session.begin_shape(&tools, [10.0, 10.0]).unwrap();
    session.drag_shape([40.0, 40.0], Drag::default());
    session.end_shape([40.0, 40.0], Drag::default()).unwrap();
    assert_eq!(session.stroke_end(), None);
}

#[test]
fn a_joined_line_starts_where_the_last_stroke_lifted_on_screen() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    // Moved 30 right on frame 0, back where it is drawn on frame 10.
    session.set_pose(layer, moved_by(30.0), [0.0, 0.0]).unwrap();
    session.set_frame(10).unwrap();
    session.set_pose(layer, moved_by(0.0), [0.0, 0.0]).unwrap();
    session.set_frame(0).unwrap();
    session
        .begin_joined_stroke(&tools, at(100.0, 50.0, 0.0))
        .unwrap();
    session.end_stroke(at(100.0, 50.0, 8.0)).unwrap();
    let points = &strokes_on(&session, layer)[1].points;
    assert_line(points, [30.0, 50.0], [70.0, 50.0]);
}

#[test]
fn the_symmetry_ruler_mirrors_a_joined_line() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    draw(&mut session, &tools, 10.0, 60.0);
    mirrored(&mut session);
    session
        .begin_joined_stroke(&tools, at(80.0, 20.0, 0.0))
        .unwrap();
    session.end_stroke(at(80.0, 20.0, 8.0)).unwrap();
    let strokes = strokes_on(&session, layer);
    let [hand, copy] = [&strokes[1], &strokes[2]];
    assert_line(&hand.points, [60.0, 50.0], [80.0, 20.0]);
    assert_eq!(hand.points.len(), copy.points.len());
    for (hand, copy) in hand.points.iter().zip(copy.points.iter()) {
        assert_eq!([copy.x, copy.y], [200.0 - hand.x, hand.y]);
    }
}

#[test]
fn only_a_stroke_drawn_by_hand_with_the_brush_fades() {
    let mut tools = Tools::default();
    tools.plain.pen.fade = 150.0;
    tools.plain.eraser.fade = 150.0;
    let brush_of = |session: &Session| session.live().unwrap().template.brush;

    let mut drawing = session();
    tools.tool = Tool::Pen;
    drawing.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(brush_of(&drawing).fade, 150.0);
    drawing.cancel_stroke();

    tools.tool = Tool::Eraser;
    drawing.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(brush_of(&drawing).fade, 0.0);
    drawing.cancel_stroke();

    tools.tool = Tool::Shape;
    drawing.begin_shape(&tools, [10.0, 10.0]).unwrap();
    assert_eq!(brush_of(&drawing).fade, 0.0);
    drawing.cancel_stroke();

    tools.tool = Tool::Pen;
    tools.plain.pen.preset = *ugu_core::brush::find("pixel-pencil").unwrap();
    drawing.begin_stroke(&tools, at(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(brush_of(&drawing).fade, 0.0);
}

fn last_gradient(
    session: &Session,
    layer: LayerId,
) -> Option<(ugu_core::gradient::GradientFill, Option<MaskId>)> {
    ops(session, layer)
        .into_iter()
        .rev()
        .find_map(|op| match op {
            Op::Gradient { fill, clip } => Some((*fill, clip)),
            _ => None,
        })
}

#[test]
fn a_gradient_is_laid_between_the_ends_dragged_as_one_step() {
    use ugu_core::gradient::{SUBPIXEL, Shape};
    let mut session = session();
    let mut tools = Tools::default();
    tools.gradient.shape = Shape::Radial;
    let layer = session.current_layer();
    assert_eq!(
        session.lay_gradient(&tools, [12.5, 40.0], [12.5, 40.0]),
        Ok(Outcome::NoChange)
    );
    assert!(matches!(
        session.lay_gradient(&tools, [12.5, 40.0], [80.25, 3.0]),
        Ok(Outcome::Committed(_))
    ));
    assert_eq!(session.undo_label(), Some("Gradient"));
    let (fill, clip) = last_gradient(&session, layer).expect("a gradient");
    assert_eq!(clip, None);
    assert_eq!(fill.shape, Shape::Radial);
    assert_eq!(fill.gradient, tools.gradient.gradient);
    assert_eq!(fill.from, [25 * SUBPIXEL / 2, 40 * SUBPIXEL]);
    assert_eq!(fill.to, [80 * SUBPIXEL + SUBPIXEL / 4, 3 * SUBPIXEL]);
    session.undo().unwrap();
    assert_eq!(last_gradient(&session, layer), None);
}

#[test]
fn a_gradient_dragged_on_an_animation_folder_is_laid_on_its_cel() {
    let mut session = session();
    let tools = Tools::default();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    assert_eq!(session.current_layer(), folder);
    let before = session.document().clone();
    // A frame without a cel gets one as the drag begins, and the drag
    // shows over it.
    session.begin_gradient().unwrap();
    let cel = session.current_layer();
    assert_ne!(cel, folder);
    assert_eq!(session.exposed(folder), Some(cel));
    assert!(matches!(
        session.lay_gradient(&tools, [0.0, 0.0], [50.0, 0.0]),
        Ok(Outcome::Committed(_))
    ));
    assert!(last_gradient(&session, cel).is_some());
    // The cel and the gradient are one step.
    session.undo().unwrap();
    assert_eq!(*session.document(), before);
    // A drag cancelled, or ending where it began, leaves no cel.
    session.select_layer(folder).unwrap();
    session.begin_gradient().unwrap();
    session.cancel_gradient();
    assert_eq!(*session.document(), before);
    assert_eq!(session.current_layer(), folder);
    session.begin_gradient().unwrap();
    assert_eq!(
        session.lay_gradient(&tools, [9.0, 9.0], [9.0, 9.0]),
        Ok(Outcome::NoChange)
    );
    assert_eq!(*session.document(), before);
    // A folder with a cel on the frame lays it there without adding one.
    session.set_frame(0).unwrap();
    session.select_layer(folder).unwrap();
    let shown = session.exposed(folder).expect("the first cel");
    session.begin_gradient().unwrap();
    assert_eq!(session.current_layer(), shown);
    assert!(matches!(
        session.lay_gradient(&tools, [0.0, 0.0], [50.0, 0.0]),
        Ok(Outcome::Committed(_))
    ));
    assert!(last_gradient(&session, shown).is_some());
}

#[test]
fn a_gradient_is_refused_where_a_fill_is() {
    let mut session = session();
    let layer = session.current_layer();
    lock(&mut session, layer, true);
    let before = session.document().clone();
    assert_eq!(session.begin_gradient(), Err(FillError::LockedLayer));
    assert_eq!(*session.document(), before);
    lock(&mut session, layer, false);
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(6).unwrap();
    session.expose(None).unwrap();
    lock(&mut session, folder, true);
    let before = session.document().clone();
    assert_eq!(session.begin_gradient(), Err(FillError::LockedLayer));
    assert_eq!(*session.document(), before);
    assert_eq!(session.current_layer(), folder);
}

#[test]
fn a_gradient_is_cut_to_the_selection_and_follows_a_moved_layer() {
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    session.set_pose(layer, moved_by(5.0), [0.0, 0.0]).unwrap();
    session.history_mut().unwrap().select(
        "Select",
        Selection::of_shape(
            &ugu_core::selection::Shape::Rectangle([20.0, 0.0], [60.0, 40.0]),
            [200, 100],
        ),
    );
    session
        .lay_gradient(&tools, [10.0, 10.0], [50.0, 10.0])
        .unwrap();
    let (fill, clip) = last_gradient(&session, layer).expect("a gradient");
    let clip = clip.expect("cut to the selection");
    assert!(session.document().store.masks.contains_key(&clip));
    // In the layer's own pixels, five to the left.
    assert_eq!(fill.from, [5 * 256, 10 * 256]);
    assert_eq!(fill.to, [45 * 256, 10 * 256]);
    // What the canvas shows while it is dragged is what is laid.
    assert_eq!(
        session.gradient_between(&tools, [10.0, 10.0], [50.0, 10.0]),
        Some(fill)
    );
}

#[test]
fn a_gradient_laid_with_alpha_locked_is_not_editable_after_unlocking() {
    let mut s = session();
    s.set_alpha_lock(true).unwrap();
    s.lay_gradient(&Tools::default(), [0., 0.], [40., 20.])
        .unwrap();
    s.set_alpha_lock(false).unwrap();

    let before = s.document().clone();
    let (fill, _) = last_gradient(&s, s.current_layer()).unwrap();
    assert!(s.editable_gradient().is_none());
    assert_eq!(s.replace_gradient(fill), Err(FillError::NoLayer));
    assert_eq!(s.document(), &before);
}

#[test]
fn a_lock_after_a_gradient_only_blocks_replacement_while_locked() {
    let mut s = session();
    let tools = Tools::default();
    s.lay_gradient(&tools, [0., 0.], [40., 20.]).unwrap();
    let changed = s.gradient_between(&tools, [0., 0.], [0., 20.]).unwrap();
    s.set_alpha_lock(true).unwrap();
    assert!(s.editable_gradient().is_some());
    assert_eq!(
        s.replace_gradient(changed.clone()),
        Err(FillError::LockedLayer)
    );
    s.set_alpha_lock(false).unwrap();
    s.replace_gradient(changed.clone()).unwrap();
    assert_eq!(s.editable_gradient().unwrap().0, &changed);
    s.lay_gradient(&tools, [0., 0.], [40., 20.]).unwrap();
    assert!(s.editable_gradient().is_none());
}

#[test]
fn gradient_remains_editable_after_unlocking_transparent_pixels() {
    let mut s = session();
    s.set_alpha_lock(true).unwrap();
    s.set_alpha_lock(false).unwrap();
    let tools = Tools::default();
    s.lay_gradient(&tools, [0., 0.], [40., 20.]).unwrap();
    let mut changed = s.editable_gradient().unwrap().0.clone();
    changed.gradient = GRADIENT_PRESETS[4].gradient();
    s.set_alpha_lock(true).unwrap();
    assert_eq!(
        s.replace_gradient(changed.clone()),
        Err(FillError::LockedLayer)
    );
    s.set_alpha_lock(false).unwrap();
    s.replace_gradient(changed.clone()).unwrap();
    assert_eq!(s.editable_gradient().unwrap().0, &changed);
    s.undo().unwrap();
    assert_ne!(s.editable_gradient().unwrap().0, &changed);
}

#[test]
fn gradient_undo_redo_restores_the_layers_involved() {
    let mut s = session();
    let ink = s.current_layer();
    s.add_layer().unwrap();
    s.select_layer(ink).unwrap();
    let (_, backdrop) = s.gradient_backdrop(true).unwrap();
    s.lay_gradient_below(&Tools::default().gradient, [0., 0.], [40., 20.], &backdrop)
        .unwrap();
    s.undo().unwrap();
    assert_eq!(s.current_layer(), ink);
    s.redo().unwrap();
    assert_eq!(s.current_layer(), backdrop.layer);
}

#[test]
fn gradient_below_uses_its_groups_coordinates_and_leaves_clipped_layers_together() {
    let mut s = session();
    let base = s.current_layer();
    s.add_group().unwrap();
    let group = s.document().layers[0].id;
    s.set_pose(group, moved_by(5.), [0., 0.]).unwrap();
    s.add_layer().unwrap();
    let ink = s.current_layer();
    s.set_pose(ink, moved_by(10.), [0., 0.]).unwrap();
    s.update_layer(ink, "Clip", |layer| {
        if let LayerKind::Paint(paint) = &mut layer.kind {
            paint.clip_to_below = true;
        }
    })
    .unwrap();
    let tools = Tools::default();
    s.begin_selection(ShapeKind::Rectangle, [20., 10.], Combine::Replace);
    s.end_selection(&tools, [60., 40.]).unwrap();
    let (_, backdrop) = s.gradient_backdrop(false).unwrap();
    assert_eq!(backdrop.clip().unwrap().bounds[0], 15);
    s.lay_gradient_below(&tools.gradient, [10., 10.], [60., 40.], &backdrop)
        .unwrap();
    assert_eq!(s.document().position(base), Some((Some(group), 1)));
    assert_eq!(s.document().position(ink), Some((Some(group), 2)));
    let (fill, clip) = s.editable_gradient().unwrap();
    assert_eq!(fill.from, [5 * 256, 10 * 256]);
    assert_eq!(
        s.document().store.masks.get(&clip.unwrap()),
        backdrop.clip()
    );
}

#[test]
fn gradient_below_a_cel_is_a_background_and_never_replaces_mixed_art() {
    let mut s = session();
    s.make_animation_folder().unwrap();
    let folder = s.folder().unwrap();
    let cel = s.exposed(folder).unwrap();
    s.select_layer(cel).unwrap();
    let tools = Tools::default();
    let (_, backdrop) = s.gradient_backdrop(true).unwrap();
    s.lay_gradient_below(&tools.gradient, [0., 0.], [60., 40.], &backdrop)
        .unwrap();
    assert_eq!(s.document().position(s.current_layer()), Some((None, 0)));
    assert_eq!(s.document().position(folder), Some((None, 1)));
    assert_eq!(s.exposed(folder), Some(cel));
    let fill = s.editable_gradient().unwrap().0.clone();
    draw(&mut s, &tools, 10., 30.);
    assert!(s.editable_gradient().is_none());
    assert_eq!(s.replace_gradient(fill), Err(FillError::NoLayer));
    let id = s.current_layer();
    lock(&mut s, id, true);
    assert!(matches!(
        s.gradient_backdrop(false),
        Err(FillError::LockedLayer)
    ));
}

#[test]
fn a_gradient_needs_a_paint_layer_it_can_change() {
    use ugu_core::filter::Effect;
    let mut session = session();
    let tools = Tools::default();
    let layer = session.current_layer();
    lock(&mut session, layer, true);
    assert_eq!(
        session.lay_gradient(&tools, [0.0, 0.0], [9.0, 9.0]),
        Err(FillError::LockedLayer)
    );
    lock(&mut session, layer, false);
    session
        .add_filter_layer(Effect::new_gradient_map())
        .unwrap();
    let before = session.document().clone();
    assert_eq!(
        session.lay_gradient(&tools, [0.0, 0.0], [9.0, 9.0]),
        Err(FillError::NoLayer)
    );
    assert_eq!(*session.document(), before);
}

#[test]
fn the_pen_and_fills_paint_through_the_pattern_and_the_eraser_and_shapes_do_not() {
    use ugu_core::pattern::PATTERNS;
    let checker = PATTERNS[2].pattern;
    let mut session = session();
    let layer = session.current_layer();
    let mut tools = Tools {
        color: Rgba8([200, 30, 30, 255]),
        pattern: Some(checker),
        ..Tools::default()
    };
    let patterns = |session: &Session| -> Vec<Option<ugu_core::pattern::Pattern>> {
        ops(session, layer)
            .iter()
            .map(|op| match op {
                Op::Paint { stroke, .. } | Op::Erase { stroke, .. } => {
                    session.document().store.strokes[stroke].pattern
                }
                Op::Fill { pattern, .. } => *pattern,
                _ => unreachable!("only strokes and fills are made here"),
            })
            .collect()
    };
    draw(&mut session, &tools, 10.0, 60.0);
    tools.tool = Tool::Eraser;
    draw(&mut session, &tools, 20.0, 30.0);
    tools.tool = Tool::Pen;
    tools.transparent = true;
    draw(&mut session, &tools, 30.0, 40.0);
    tools.transparent = false;
    assert!(matches!(
        ops(&session, layer)[..],
        [Op::Paint { .. }, Op::Erase { .. }, Op::Erase { .. }]
    ));
    assert_eq!(patterns(&session), [Some(checker), None, None]);

    tools.tool = Tool::Shape;
    tools.shape = ShapeSettings {
        shape: Shape::Rectangle,
        paint: ShapePaint::Both,
        ..ShapeSettings::DEFAULT
    };
    session.begin_shape(&tools, [100.0, 20.0]).unwrap();
    session.end_shape([150.0, 60.0], Drag::default()).unwrap();
    assert_eq!(patterns(&session)[3..], [None, None]);

    tools.tool = Tool::Fill;
    let reference = boxed();
    session
        .bucket(&tools, [60.0, 50.0], Some(reference.as_slice()))
        .unwrap();
    drag(
        &mut session,
        ShapeKind::Ellipse,
        [20.0, 20.0],
        [80.0, 70.0],
        Combine::Replace,
    );
    session.fill_selection(&tools).unwrap();
    assert_eq!(patterns(&session)[5..], [Some(checker), Some(checker)]);
}

#[test]
fn multi_layer_selection_range_toggle_and_batch_edits_work_in_one_step() {
    let mut session = session();
    let l1 = session.current_layer();
    session.add_layer().unwrap();
    let l2 = session.current_layer();
    session.add_layer().unwrap();
    let l3 = session.current_layer();
    // Top-to-bottom list order as the layer dock shows it.
    let visible = [l3, l2, l1];

    // Shift-select range from l3 down to l1 selects all three.
    session.select_layer_range(l1, &visible).unwrap();
    assert_eq!(session.selected_layers(), &[l3, l2, l1]);
    assert_eq!(session.current_layer(), l1);
    // Cannot delete all paint layers at once.
    assert!(!session.can_remove_layer());

    // Ctrl-toggle removes l2, leaving non-contiguous [l3, l1].
    session.toggle_layer_selected(l2).unwrap();
    assert_eq!(session.selected_layers(), &[l3, l1]);
    assert!(session.can_remove_layer());

    // Batch hide and lock are each one undo step.
    let ids = session.selected_layers().to_vec();
    session
        .update_layers(&ids, "Show or hide layer", |layer| layer.visible = false)
        .unwrap();
    assert!(!session.document().layer(l1).unwrap().visible);
    assert!(session.document().layer(l2).unwrap().visible);
    assert!(!session.document().layer(l3).unwrap().visible);
    session.undo().unwrap();
    assert!(session.document().layer(l1).unwrap().visible);
    assert!(session.document().layer(l3).unwrap().visible);

    // Batch group wraps [l1, l3] in one step and selects the new group.
    session.add_group().unwrap();
    let group_id = session.current_layer();
    assert_eq!(session.selected_layers(), &[group_id]);
    assert!(matches!(
        session.document().layer(group_id).unwrap().kind,
        LayerKind::Group(_)
    ));
    // Selecting both the group and its child reports only the group in top_selected_layers.
    session.toggle_layer_selected(l1).unwrap();
    assert_eq!(session.top_selected_layers(), vec![group_id]);
    session.undo().unwrap();

    // Select [l3, l2] and delete both in one undo step, leaving l1.
    session.select_layer(l3).unwrap();
    session.select_layer_range(l2, &visible).unwrap();
    session.remove_layer().unwrap();
    assert_eq!(session.document().layers.len(), 1);
    assert_eq!(session.current_layer(), l1);
    assert_eq!(session.selected_layers(), &[l1]);
    session.undo().unwrap();
    assert_eq!(session.document().layers.len(), 3);
}

#[test]
fn multi_layer_end_poses_commits_one_step_and_refuses_locked() {
    let mut session = session();
    let l1 = session.current_layer();
    session.add_layer().unwrap();
    let l2 = session.current_layer();

    let moved = ugu_core::keys::Pose {
        offset: [12.0, -4.0],
        ..ugu_core::keys::Pose::REST
    };
    session.drag_poses(vec![
        crate::Posing {
            layer: l1,
            pose: moved,
            pivot: Some([10.0, 10.0]),
        },
        crate::Posing {
            layer: l2,
            pose: moved,
            pivot: Some([20.0, 20.0]),
        },
    ]);
    session.end_poses([0.0, 0.0]).unwrap();
    assert_eq!(session.undo_label(), Some("Move layers on this frame"));
    assert_eq!(session.key_here(l1).unwrap().pose.offset, [12.0, -4.0]);
    assert_eq!(session.key_here(l2).unwrap().pose.offset, [12.0, -4.0]);
    session.undo().unwrap();
    assert!(session.key_here(l1).is_none());
    assert!(session.key_here(l2).is_none());

    // Locking one layer refuses the whole batch.
    session
        .update_layer(l1, "Lock layer", |layer| layer.locked = true)
        .unwrap();
    session.drag_poses(vec![
        crate::Posing {
            layer: l1,
            pose: moved,
            pivot: Some([10.0, 10.0]),
        },
        crate::Posing {
            layer: l2,
            pose: moved,
            pivot: Some([20.0, 20.0]),
        },
    ]);
    assert!(matches!(
        session.end_poses([0.0, 0.0]),
        Err(EditError::Locked(_))
    ));
    assert!(session.key_here(l2).is_none());
}

#[test]
fn update_layers_keeps_child_changes_when_child_precedes_parent_group() {
    let mut session = session();
    let child = session.current_layer();
    session.add_group().unwrap();
    let group = session.document().layers[0].id;
    assert_ne!(group, child);

    // Child comes before its ancestor group in `ids`.
    session
        .update_layers(&[child, group], "Show or hide layer", |layer| {
            layer.visible = false;
        })
        .unwrap();
    assert!(!session.document().layer(group).unwrap().visible);
    assert!(!session.document().layer(child).unwrap().visible);
    session.undo().unwrap();
    assert!(session.document().layer(group).unwrap().visible);
    assert!(session.document().layer(child).unwrap().visible);
}

#[test]
fn move_layers_to_same_slots_is_no_change_and_follow_cel_keeps_selection() {
    let mut session = session();
    let l1 = session.current_layer();
    session.add_layer().unwrap();
    let l2 = session.current_layer();
    let rev = session.revision();
    assert_eq!(
        session.move_layers_to(&[l1, l2], None, 0),
        Ok(Outcome::NoChange)
    );
    assert_eq!(session.revision(), rev);

    // Put l2 in an animation folder exposed from frame 0, then multi-select [l2, l1].
    session.make_animation_folder().unwrap();
    session.select_layer(l2).unwrap();
    session.toggle_layer_selected(l1).unwrap();
    // Moving to frame 1 where l2 is still the exposed cel keeps the multi-selection.
    session.set_frame(1).unwrap();
    assert_eq!(session.selected_layers(), &[l2, l1]);
}

#[test]
fn launcher_edits_preserve_the_selection_and_undo_atomically() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20., 20.],
        [80., 70.],
        Combine::Replace,
    );
    let original = selected(&session);
    session.resize_selection(true, 3).unwrap();
    assert_eq!(selected(&session), Some([17, 17, 66, 56]));
    session.undo().unwrap();
    session.resize_selection(false, 3).unwrap();
    assert_eq!(selected(&session), Some([23, 23, 54, 44]));
    session.undo().unwrap();
    session.crop_selection().unwrap();
    assert_eq!(session.document().canvas, [60, 50]);
    session.undo().unwrap();
    session.fill_selection(&Tools::default()).unwrap();
    let before = session.document().clone();
    session.clear_outside().unwrap();
    assert_eq!(selected(&session), original);
    session.undo().unwrap();
    session
        .add_tone(ugu_core::pattern::PATTERNS[2].pattern)
        .unwrap();
    assert_eq!(session.document().layers.len(), before.layers.len() + 1);
    session.undo().unwrap();
    assert_eq!(session.document(), &before);
    for cut in [false, true] {
        session.extract_selection(cut).unwrap();
        assert_eq!(session.document().layers.len(), before.layers.len() + 1);
        assert!(session.pending().is_some());
        session.apply_transform().unwrap();
        assert!(session.undo().unwrap());
        assert_eq!(session.document(), &before);
        assert_eq!(selected(&session), original);
    }
}

#[test]
fn pasting_from_an_alpha_locked_layer_starts_unlocked_and_pending() {
    let mut session = session();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20., 20.],
        [80., 70.],
        Combine::Replace,
    );
    session.fill_selection(&Tools::default()).unwrap();
    session.set_alpha_lock(true).unwrap();
    let clip = session.copy().unwrap();
    session.paste(&clip).unwrap();
    let pasted = session.current_layer();
    assert!(!session.document().alpha_locked(pasted));
    assert!(session.pending().is_some());
    assert!(session.undo().unwrap());

    session.extract_selection(false).unwrap();
    let extracted = session.current_layer();
    assert!(!session.document().alpha_locked(extracted));
    assert!(session.pending().is_some());
}

#[test]
fn outline_selection_keeps_exact_border_without_fill_antialias_fringe() {
    use ugu_core::ops::Op;
    use ugu_core::selection::{Border, BorderPosition};
    let mut session = session();
    let tools = Tools::default();
    assert!(tools.fill.antialias);
    let layer = session.current_layer();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [20., 20.],
        [80., 70.],
        Combine::Replace,
    );
    session
        .outline_selection(
            &tools,
            Border {
                position: BorderPosition::Inside,
                width: 1,
                round: false,
            },
        )
        .unwrap();
    let Some(LayerKind::Paint(paint)) = session.document().layer(layer).map(|l| &l.kind) else {
        panic!("paint layer");
    };
    let Some(Op::Fill { antialias, .. }) = paint.ops.last() else {
        panic!("expected fill op");
    };
    assert!(!antialias, "selection border must not add a 1px fringe");
}

#[test]
fn selection_and_layer_edits_during_auto_cel_keep_undo_and_layer_valid() {
    let mut session = session();
    let first = session.current_layer();
    session.make_animation_folder().unwrap();
    let folder = session.document().position(first).unwrap().0.unwrap();
    session.set_frame(5).unwrap();
    session.expose(None).unwrap();
    assert_eq!(session.current_layer(), folder);

    let tools = Tools::default();
    session.begin_stroke(&tools, at(20., 20., 0.)).unwrap();
    assert_ne!(session.current_layer(), folder);

    // Selecting all drops the live stroke and retracts the empty auto-cel.
    session.select_all().unwrap();
    assert_eq!(session.current_layer(), folder);
    assert!(session.live().is_none());
    let Some(LayerKind::Group(group)) = session.document().layer(folder).map(|l| &l.kind) else {
        panic!("animation folder");
    };
    assert_eq!(group.children.len(), 1);

    // Starting transform while an auto-cel is live retracts it first and refuses the folder.
    session.begin_stroke(&tools, at(20., 20., 0.)).unwrap();
    assert_eq!(session.begin_transform(), Err(FillError::NoLayer));
    assert_eq!(session.current_layer(), folder);
    assert!(session.pending().is_none());
}

#[test]
fn alpha_lock_drops_active_eraser_stroke() {
    let mut session = session();
    let tools = Tools {
        tool: Tool::Eraser,
        ..Tools::default()
    };
    session.begin_stroke(&tools, at(20., 20., 0.)).unwrap();
    assert!(session.live().is_some());
    session.set_alpha_lock(true).unwrap();
    assert!(session.live().is_none());
    assert_eq!(session.end_stroke(at(40., 40., 10.)), Ok(Outcome::NoChange));
}

#[test]
fn add_tone_in_keyed_group_transforms_selection_into_group_space() {
    use ugu_core::keys::Pose;
    let mut session = session();
    let first = session.current_layer();
    session.add_group().unwrap();
    let group = session.document().position(first).unwrap().0.unwrap();
    session
        .set_pose(
            group,
            Pose {
                offset: [40., 0.],
                ..Pose::REST
            },
            [0., 0.],
        )
        .unwrap();
    session.select_layer(first).unwrap();
    drag(
        &mut session,
        ShapeKind::Rectangle,
        [50., 10.],
        [70., 30.],
        Combine::Replace,
    );
    session
        .add_tone(ugu_core::pattern::PATTERNS[2].pattern)
        .unwrap();
    let tone_layer = session.current_layer();
    let [(mask_id, _, _, _)] = fills(&session, tone_layer)[..] else {
        panic!("one fill");
    };
    let mask = &session.document().store.masks[&mask_id];
    // Screen [50..70] minus group offset 40 lands at local [10..30].
    assert_eq!(mask.bounds, [10, 10, 20, 20]);
}

#[test]
fn filled_text_on_shifted_layer_is_not_clipped_to_screen_edge() {
    use ugu_core::keys::Pose;
    let mut session = session();
    let layer = session.current_layer();
    session
        .set_pose(
            layer,
            Pose {
                offset: [60., 0.],
                ..Pose::REST
            },
            [0., 0.],
        )
        .unwrap();
    let mut tools = Tools::default();
    tools.text.filled = true;
    let outline = Arc::new(ugu_core::text::Outline {
        contours: vec![vec![[0., 0.], [30., 0.], [30., 20.], [0., 20.]]],
        size: [30., 20.],
    });
    // Canvas is 200x100; placed at x=180 extends past screen x=200 to x=210,
    // which is local x=120..150 inside the shifted layer.
    session.place_text(&tools, [180., 10.], outline).unwrap();
    let drawing = session.text_drawing().unwrap();
    let fill = drawing.fill.expect("filled text");
    assert_eq!(fill.mask().bounds, [120, 10, 30, 20]);
}

#[test]
fn non_finite_input_and_out_of_reach_gradients_and_joins_are_safely_rejected() {
    let mut session = session();
    let mut tools = Tools::default();
    tools.plain.pen.stabilizer = 0.8;
    // NaN/Inf points and pressure must not poison the live stroke.
    session.begin_stroke(&tools, at(20., 20., 0.)).unwrap();
    assert!(!session.extend_stroke(InputPoint {
        position: [f64::NAN, 20.],
        pressure: Some(f32::NAN),
        time: 10.,
    }));
    assert!(session.extend_stroke(InputPoint {
        position: [40., 20.],
        pressure: Some(f32::NAN),
        time: 20.,
    }));
    assert!(matches!(
        session.end_stroke(InputPoint {
            position: [f64::NAN, 20.],
            pressure: Some(f32::NAN),
            time: 30.,
        }),
        Ok(Outcome::Committed(_))
    ));
    // Joined stroke from a non-finite position is rejected without leaving live state.
    assert!(
        session
            .begin_joined_stroke(&tools, at(f64::INFINITY, 10., 40.))
            .is_err()
    );
    assert!(session.live().is_none());

    // Single-axis Infinity drag in shape tool must not produce NaN/Inf vertices.
    let settings = crate::shaping::ShapeSettings {
        shape: crate::shaping::Shape::Rectangle,
        ..Tools::default().shape
    };
    let points = crate::shaping::outline(
        settings,
        [-1e308, 0.0],
        [1e308, 10.0],
        crate::shaping::Drag {
            constrain: false,
            centred: false,
        },
    );
    assert!(points.is_empty());

    // Out-of-reach gradient returns None instead of producing an invalid fill.
    assert!(
        session
            .gradient_between(&tools, [0., 0.], [100_000., 0.])
            .is_none()
    );
}

#[test]
fn filter_layer_and_tone_stay_inside_multi_layer_cel_group_and_folder_can_paint_here() {
    let mut session = session();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    let cel = session.current_layer();
    // Selecting the animation folder itself still allows painting via draw_on_cel.
    session.select_layer(folder).unwrap();
    assert!(session.can_paint_here());

    // Wrapping a cel into a multi-layer cel group keeps filters and tones inside it.
    session.select_layer(cel).unwrap();
    session.add_group().unwrap();
    let cel_group = session.document().position(cel).unwrap().0.unwrap();
    assert_ne!(cel_group, folder);
    session.select_layer(cel).unwrap();
    session.add_filter_layer(Effect::new_screentone()).unwrap();
    let filter_id = session.current_layer();
    let (filter_parent, _) = session.document().position(filter_id).unwrap();
    assert_eq!(filter_parent, Some(cel_group));

    session.select_layer(cel).unwrap();
    session.select_all().unwrap();
    session
        .add_tone(ugu_core::pattern::PATTERNS[0].pattern)
        .unwrap();
    let tone_id = session.current_layer();
    let (tone_parent, _) = session.document().position(tone_id).unwrap();
    assert_eq!(tone_parent, Some(cel_group));
}

#[test]
fn extract_selection_during_auto_cel_drops_live_before_capturing_source() {
    let mut session = session();
    session.make_animation_folder().unwrap();
    let folder = session.folder().unwrap();
    session.set_frame(2).unwrap();
    session.expose(None).unwrap();
    assert_eq!(session.current_layer(), folder);
    session.select_all().unwrap();
    let tools = Tools::default();
    let before = session.document().clone();
    let selection = session.selection().cloned();
    let step = session.history.top_step();
    // Begins an auto-cel on the empty frame without committing it yet.
    session.begin_stroke(&tools, at(10., 10., 0.)).unwrap();
    // Cutting while live drops the uncommitted auto-cel cleanly instead of
    // trying to clear a retracted LayerId.
    assert_eq!(session.extract_selection(true), Err(FillError::NoLayer));
    assert_eq!(session.document(), &before);
    assert_eq!(session.selection(), selection.as_ref());
    assert_eq!(session.history.top_step(), step);
    session.begin_stroke(&tools, at(10., 10., 0.)).unwrap();
    session.add_layer().unwrap();
    assert!(session.live().is_none());
    assert_eq!(
        session.document().position(session.current_layer()),
        Some((None, 1))
    );
    session.undo().unwrap();
    assert_eq!(session.document(), &before);
    assert_eq!(session.history.top_step(), step);
}

#[test]
fn undo_restores_the_exposed_cel_after_a_frame_change() {
    let mut s = session();
    s.make_animation_folder().unwrap();
    let folder = s.folder().unwrap();
    let cel = s.exposed(folder).unwrap();
    s.set_frame(1).unwrap();
    s.new_cel().unwrap();
    s.set_frame(0).unwrap();
    s.select_layer(cel).unwrap();
    let (_, backdrop) = s.gradient_backdrop(true).unwrap();
    s.lay_gradient_below(&Tools::default().gradient, [0., 0.], [60., 40.], &backdrop)
        .unwrap();
    s.set_frame(1).unwrap();
    s.undo().unwrap();
    assert_eq!(Some(s.current_layer()), s.exposed(folder));
    assert_ne!(s.current_layer(), cel);
    s.redo().unwrap();
    s.undo().unwrap();
    assert_eq!(Some(s.current_layer()), s.exposed(folder));
    let active = s.current_layer();
    let rev = |s: &Session, id| s.document().layer(id).unwrap().clone();
    let before = rev(&s, active);
    draw(&mut s, &Tools::default(), 10., 40.);
    assert_ne!(before, rev(&s, active));
}
#[test]
fn gradient_replacement_does_not_commit_a_pending_transform() {
    let mut s = session();
    let (_, backdrop) = s.gradient_backdrop(true).unwrap();
    s.lay_gradient_below(&Tools::default().gradient, [0., 0.], [60., 40.], &backdrop)
        .unwrap();
    s.select_all().unwrap();
    s.begin_transform().unwrap();
    assert!(s.set_transform(ugu_core::ops::Affine::translation(3., 5.)));
    let fill = s.editable_gradient().unwrap().0.clone();
    assert_eq!(s.replace_gradient(fill), Err(FillError::Pending));
    assert!(s.pending().is_some());
}

#[test]
#[ignore = "manual transformed paste preview benchmark"]
fn benchmark_paste_preview_near_the_canvas_edge() {
    use ugu_core::keys::Pose;
    let mut s = Session::new(Document::new([2048; 2]), false);
    draw(&mut s, &Tools::default(), 2028., 2044.);
    let id = s.current_layer();
    s.add_group().unwrap();
    let parent = s.document().position(id).unwrap().0.unwrap();
    for (f, x) in [(0, 0.), (15, 16.)] {
        s.set_frame(f).unwrap();
        s.set_pose(
            parent,
            Pose {
                offset: [x, 0.],
                ..Pose::REST
            },
            [0.; 2],
        )
        .unwrap();
    }
    s.set_frame(0).unwrap();
    s.select_all().unwrap();
    s.extract_selection(true).unwrap();
    s.set_keep_source(true);
    assert!(s.set_transform(Affine::translation(32., 0.)));
    let mut times = [std::time::Duration::ZERO; 7];
    for time in &mut times {
        let start = std::time::Instant::now();
        std::hint::black_box(s.pending_pixel_move().unwrap());
        *time = start.elapsed();
    }
    times.sort();
    println!("2048x2048 30 frames median {:?}", times[3]);
}
