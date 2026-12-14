// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Flattening visible or selected layers on the current frame.

use super::*;
use ugu_core::command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Visible,
    Selected,
}

#[derive(Debug, PartialEq, Eq)]
struct Request {
    generation: u64,
    revision: u64,
    frame: i64,
    scope: Scope,
    targets: Vec<LayerId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MergeChoice {
    Cancel,
    Replace,
    Copy,
}

pub(super) struct PendingMerge {
    request: Request,
    parent: Option<LayerId>,
    insert_at: usize,
    asset_id: ugu_core::ops::AssetId,
    asset: ugu_core::store::Asset,
    moves: bool,
    changes_color: bool,
}

// Rounding each layer over the paper and compositing a single merged layer
// over that paper need not give the same result. Solve source-over at the
// original coverage. Some colors are not representable at that alpha.
fn foreground(shown: [u8; 4], mut paper: [u8; 4], alpha: u8) -> Option<[u8; 4]> {
    ugu_render::compose::src_over(&mut paper, &[0, 0, 0, alpha]);
    if shown[3] != paper[3] {
        return None;
    }
    let mut pixel = [0, 0, 0, alpha];
    for channel in 0..3 {
        pixel[channel] = shown[channel].checked_sub(paper[channel])?;
        if pixel[channel] > alpha {
            return None;
        }
    }
    Some(pixel)
}

fn flatten(document: &mut Document, plan: RenderPlan) -> (Pixmap, bool) {
    let mut renderer = ugu_render::document::DocumentRenderer::new(crate::cache::worker_threads());
    let revisions = ugu_core::history::LayerRevisions::default();
    let [w, h] = document.canvas.map(|v| v as u16);
    let mut render = |doc: &Document| {
        let mut pixels = Pixmap::new(w, h);
        // This local renderer has no stop flag. Reuse the same layer surfaces
        // for the two backgrounds, with the same pose and stroke sampling.
        let complete = renderer.render_plan(
            doc,
            &plan,
            i64::from(plan.frame),
            Some(&revisions),
            &mut pixels,
        );
        debug_assert!(complete);
        pixels
    };
    let paper = plan.background(document);
    let mut visible = render(document);
    if paper[3] == 0 {
        return (visible, false);
    }
    document.background = ugu_core::ops::Rgba8([0; 4]);
    let clear = render(document);
    for (shown, isolated) in visible
        .data_as_u8_slice_mut()
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(clear.data_as_u8_slice().as_chunks::<4>().0)
    {
        let Some(pixel) = foreground(*shown, paper, isolated[3]) else {
            return (clear, true);
        };
        *shown = pixel;
    }
    (visible, false)
}

impl Canvas {
    pub fn merge_visible(&mut self, keep_originals: bool) {
        self.request_merge(Scope::Visible, keep_originals);
    }

    pub fn merge_selected(&mut self) {
        self.request_merge(Scope::Selected, false);
    }

    fn merge_request(&self, scope: Scope) -> Request {
        let session = self.session();
        let targets = match scope {
            Scope::Visible => session
                .document()
                .layers
                .iter()
                .filter(|layer| layer.visible && !layer.reference && layer.opacity() > 0.0)
                .map(|layer| layer.id)
                .collect(),
            Scope::Selected => session.top_selected_layers(),
        };
        Request {
            generation: self.generation(),
            revision: session.revision(),
            frame: session.frame(),
            scope,
            targets,
        }
    }

    fn request_merge(&mut self, scope: Scope, keep_originals: bool) {
        self.notice = None;
        self.pending_merge = None;
        if !self.apply_pending() {
            return;
        }
        self.stop_playback();
        let request = self.merge_request(scope);
        if request.targets.is_empty() {
            self.notice = Some(tr("merge-empty").to_owned());
            return;
        }
        if scope == Scope::Selected
            && request.targets.len() == 1
            && !self
                .session()
                .document()
                .layer(request.targets[0])
                .is_some_and(|layer| matches!(layer.kind, LayerKind::Group(_)))
        {
            return;
        }
        self.rasterize_merge(request, keep_originals);
    }

    pub fn merge_warning(&self) -> Option<&'static str> {
        let pending = self.pending_merge.as_ref()?;
        Some(match (pending.moves, pending.changes_color) {
            (true, true) => tr("merge-motion-color"),
            (false, true) => tr("merge-color"),
            _ => tr("merge-motion-detail"),
        })
    }

    /// Dismissing the dialog or changing tabs, selection, frame or artwork cancels.
    pub fn finish_merge(&mut self, choice: MergeChoice) {
        let Some(merge) = self.pending_merge.take() else {
            return;
        };
        if choice != MergeChoice::Cancel
            && merge.request == self.merge_request(merge.request.scope)
            && self.session().pending().is_none()
            && self.session().placed_text().is_none()
        {
            self.commit_merge(merge, choice == MergeChoice::Copy);
        }
    }

    fn rasterize_merge(&mut self, request: Request, keep_originals: bool) {
        let doc = self.session().document();
        let targets = request.targets.as_slice();
        let frame = request.frame;
        let (parent, insert_at) = if request.scope == Scope::Visible && keep_originals {
            (None, doc.layers.len())
        } else {
            match command::raster_merge_position(doc, targets) {
                Ok(position) => position,
                Err(EditError::Merge(MergeRefusal::Clipping)) => {
                    self.notice = Some(tr("merge-clipping").to_owned());
                    return;
                }
                Err(error) => {
                    self.report(Err(error));
                    return;
                }
            }
        };
        // Render in the common parent's local stack. Its opacity, masks and
        // compositing are applied once, when the replacement is displayed.
        let mut isolated = doc.clone();
        if request.scope == Scope::Selected {
            let bottom = doc.position(targets[0]).expect("validated layer").1;
            if parent.is_some()
                || doc.layers[..bottom]
                    .iter()
                    .any(|layer| layer.visible && !layer.reference)
            {
                isolated.background = ugu_core::ops::Rgba8([0; 4]);
            }
            let siblings = command::siblings(doc, parent).expect("validated parent");
            isolated.layers = siblings
                .iter()
                .filter(|layer| targets.contains(&layer.id))
                .cloned()
                .collect();
        }
        let plan = RenderPlan::new(&isolated, Purpose::Export, frame);
        if plan.layers.is_empty() {
            self.notice = Some(tr("merge-empty").to_owned());
            return;
        }
        let moves = plan.has_motion();
        let [w, h] = isolated.canvas;
        let (pixels, changes_color) = flatten(&mut isolated, plan.without_wobble());
        let straight: Vec<u8> = pixels
            .data_as_u8_slice()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&px| ugu_io::image::unpremultiply(px))
            .collect();
        let (asset_id, asset) = match ugu_io::import::from_rgba([w, h], straight, [w, h]) {
            Ok(pair) => pair,
            Err(error) => {
                self.notice = Some(error.to_string());
                return;
            }
        };
        let merge = PendingMerge {
            request,
            parent,
            insert_at,
            asset_id,
            asset,
            moves,
            changes_color,
        };
        if (moves || changes_color) && !keep_originals {
            self.pending_merge = Some(merge);
        } else {
            self.commit_merge(merge, keep_originals);
        }
    }

    fn commit_merge(&mut self, merge: PendingMerge, keep_originals: bool) {
        let PendingMerge {
            request,
            parent,
            insert_at,
            asset_id,
            asset,
            ..
        } = merge;
        let name = tr("layer-merged").to_owned();
        let remove: &[LayerId] = if keep_originals {
            &[]
        } else {
            &request.targets
        };
        let result = self.edit(|session| {
            session.merge_into_image_layer(remove, parent, insert_at, name, asset_id, asset)
        });
        self.report(result);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::edit::commit;
    use ugu_core::ops::Rgba8;

    fn layers(group: bool) -> Document {
        let mut doc = Document::new([24, 16]);
        doc.background = Rgba8([0; 4]);
        let mut session = Session::new(doc, true);
        session.select_all().unwrap();
        session.fill_selection(&Tools::default()).unwrap();
        session.duplicate_layer(|_| "copy".to_owned()).unwrap();
        let mut doc = session.document().clone();
        if group {
            let (_, changes) =
                command::wrap_layers_in_group(&doc, &[LayerId(1), LayerId(2)], "group".to_owned())
                    .unwrap();
            commit(&mut doc, changes).unwrap();
        }
        doc
    }

    fn select(canvas: &mut Canvas, first: u32, last: u32) {
        let order: Vec<_> = (first..=last).map(LayerId).collect();
        canvas.edit(|s| {
            s.select_layer(LayerId(first)).unwrap();
            s.select_layer_range(LayerId(last), &order).unwrap();
        });
    }

    #[test]
    fn a_clipped_stack_cannot_lose_its_base_or_take_it_from_another_layer() {
        let mut doc = layers(false);
        let (_, changes) = command::duplicate_layer(&doc, LayerId(2), "top".into()).unwrap();
        commit(&mut doc, changes).unwrap();
        for layer in &mut doc.layers[1..] {
            let LayerKind::Paint(paint) = &mut layer.kind else {
                unreachable!()
            };
            paint.clip_to_below = true;
        }
        for (first, last) in [(2, 3), (1, 2)] {
            let mut canvas = Canvas::new(doc.clone(), |_| {});
            select(&mut canvas, first, last);
            canvas.merge_selected();
            assert_eq!(canvas.session().document().layers.len(), 3);
            assert_eq!(canvas.session().document(), &doc);
            assert!(canvas.notice().is_some());
        }
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        select(&mut canvas, 1, 3);
        canvas.merge_selected();
        assert_eq!(canvas.session().document().layers.len(), 1);
        canvas.edit(Session::undo).unwrap();
        assert_eq!(canvas.session().document(), &doc);
    }

    #[test]
    fn merging_siblings_applies_their_parent_opacity_once() {
        let mut doc = layers(true);
        let LayerKind::Group(group) = &mut doc.layers[0].kind else {
            unreachable!()
        };
        group.opacity = 0.5;
        let mut canvas = Canvas::new(doc, |_| {});
        select(&mut canvas, 1, 2);
        let alpha = |c: &Canvas| {
            let d = c.session().document();
            let mut pixels = Pixmap::new(24, 16);
            let plan = RenderPlan::new(d, Purpose::Display, 0).without_wobble();
            ugu_render::document::DocumentRenderer::new(0).render_plan(
                d,
                &plan,
                0,
                None,
                &mut pixels,
            );
            pixels.data_as_u8_slice()[3]
        };
        assert_eq!(alpha(&canvas), 128);
        canvas.merge_selected();
        let LayerKind::Group(group) = &canvas.session().document().layers[0].kind else {
            unreachable!()
        };
        assert_eq!(group.children.len(), 1);
        assert_eq!(alpha(&canvas), 128);
    }

    #[test]
    fn visible_merge_preserves_hidden_locked_and_reference_content() {
        for protection in ["hidden", "locked", "reference"] {
            let mut doc = layers(true);
            let LayerKind::Group(group) = &mut doc.layers[0].kind else {
                unreachable!()
            };
            match protection {
                "hidden" => group.children[0].visible = false,
                "locked" => group.children[0].locked = true,
                _ => group.children[0].reference = true,
            }
            let mut canvas = Canvas::new(doc.clone(), |_| {});
            canvas.merge_visible(false);
            assert_eq!(canvas.session().document(), &doc, "{protection}");
            assert!(canvas.notice().is_some());
            canvas.merge_visible(true);
            assert_eq!(canvas.session().document().layers[0], doc.layers[0]);
            assert_eq!(canvas.session().document().layers.len(), 2);
        }
        let mut doc = layers(false);
        doc.layers[0].reference = true;
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.merge_visible(false);
        assert_eq!(canvas.session().document().layers[0], doc.layers[0]);
        assert_eq!(canvas.session().document().layers.len(), 2);
    }

    fn through_base(masked: bool) -> Document {
        use ugu_core::ops::Blend;
        let mut doc = Document::new([8, 8]);
        doc.background = Rgba8([0; 4]);
        let mut s = Session::new(doc, true);
        for (index, color) in [[255, 0, 0, 255], [0, 0, 255, 255], [0, 255, 0, 255]]
            .into_iter()
            .enumerate()
        {
            if index != 0 {
                s.add_layer().unwrap();
            }
            if index == 1 {
                s.begin_selection(
                    ugu_session::ShapeKind::Rectangle,
                    [0., 0.],
                    Combine::Replace,
                );
                s.end_selection(&Tools::default(), [4., 8.]).unwrap();
            } else {
                s.select_all().unwrap();
            }
            s.fill_selection(&Tools {
                color: Rgba8(color),
                ..Tools::default()
            })
            .unwrap();
            s.deselect().unwrap();
            if index == 1 {
                s.select_layer_range(LayerId(1), &[LayerId(1), LayerId(2)])
                    .unwrap();
                s.add_group().unwrap();
                if masked {
                    s.select_all().unwrap();
                    s.create_layer_mask(true, true).unwrap();
                    s.deselect().unwrap();
                }
            }
        }
        let mut d = s.document().clone();
        let LayerKind::Group(g) = &mut d.layers[0].kind else {
            unreachable!()
        };
        g.blend = Blend::Through;
        let LayerKind::Paint(top) = &mut d.layers[1].kind else {
            unreachable!()
        };
        top.clip_to_below = true;
        d.validate().unwrap();
        d
    }

    #[test]
    fn clipping_to_a_through_group_survives_picking_and_merging_its_children() {
        use ugu_render::document::DocumentRenderer;
        for masked in [true, false] {
            let doc = through_base(masked);
            for budget in [0, usize::MAX] {
                let mut canvas = Canvas::new(doc.clone(), |_| {});
                let mut renderer = DocumentRenderer::new(8);
                renderer.set_surface_budget(budget);
                canvas.edit(|s| s.select_layer(LayerId(1))).unwrap();
                let mut view = Pixmap::new(8, 8);
                let split = renderer
                    .split(&doc, LayerId(1), 0, None, &mut view)
                    .unwrap();
                canvas.tab.split = Some((canvas.key(), split));
                assert_eq!(
                    canvas.layer_at_document_point([6.5, 3.5], true),
                    Some(LayerId(4))
                );
                assert!(
                    view.data_as_u8_slice()
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|&p| p == [0, 255, 0, 255]),
                    "masked={masked} budget={budget}"
                );
                for down in [false, true] {
                    if down {
                        canvas.edit(|s| s.select_layer(LayerId(2))).unwrap();
                        canvas.edit(Session::merge_down).unwrap();
                    } else {
                        select(&mut canvas, 1, 2);
                        canvas.merge_selected();
                    }
                    let mut merged = Pixmap::new(8, 8);
                    renderer.render(canvas.session().document(), 0, Purpose::Export, &mut merged);
                    assert_eq!(view.data_as_u8_slice(), merged.data_as_u8_slice());
                    assert!(canvas.edit(Session::undo).unwrap());
                    assert_eq!(canvas.session().document(), &doc);
                }
            }
        }
    }

    #[test]
    fn clipping_to_a_through_group_without_visible_children_hides_the_clipped_layer() {
        use ugu_render::document::DocumentRenderer;
        for masked in [true, false] {
            for reference in [true, false] {
                let mut doc = through_base(masked);
                let LayerKind::Group(group) = &mut doc.layers[0].kind else {
                    unreachable!()
                };
                for child in &mut group.children {
                    child.reference = reference;
                    child.visible = reference;
                }
                if masked {
                    doc.layers[0].mask = Some(ugu_core::document::LayerMask::hide_all(doc.canvas));
                }
                for budget in [0, usize::MAX] {
                    let mut renderer = DocumentRenderer::new(8);
                    renderer.set_surface_budget(budget);
                    let mut view = Pixmap::new(8, 8);
                    renderer.render(&doc, 0, Purpose::Export, &mut view);
                    assert!(
                        view.data_as_u8_slice().iter().all(|v| *v == 0),
                        "masked={masked} reference={reference} budget={budget}"
                    );
                    if masked || !reference {
                        renderer
                            .split(&doc, LayerId(4), 0, None, &mut view)
                            .unwrap();
                        assert!(view.data_as_u8_slice().iter().all(|v| *v == 0));
                    }
                }
            }
        }
    }

    fn still_pixel(doc: &Document) -> [u8; 4] {
        let plan = RenderPlan::new(doc, Purpose::Export, 0).without_wobble();
        let image = ugu_render::document::DocumentRenderer::new(1)
            .render_isolated(doc, &plan)
            .unwrap();
        image.data_as_u8_slice()[..4].try_into().unwrap()
    }

    #[test]
    fn replacing_layers_preserves_display_and_transparent_coverage() {
        let mut doc = layers(false);
        for layer in &mut doc.layers {
            let LayerKind::Paint(paint) = &mut layer.kind else {
                unreachable!()
            };
            paint.opacity = 0.5;
        }
        let alpha = still_pixel(&doc)[3];
        assert_eq!(alpha, 192);
        for background in [[255; 4], [0, 255, 0, 255], [0; 4]] {
            doc.background = Rgba8(background);
            let expected = still_pixel(&doc);
            let mut canvas = Canvas::new(doc.clone(), |_| {});
            canvas.merge_visible(false);
            let mut after = canvas.session().document().clone();
            assert_eq!(after.layers.len(), 1);
            assert_eq!(still_pixel(&after), expected, "on {background:?}");
            after.background = Rgba8([0; 4]);
            assert_eq!(still_pixel(&after)[3], alpha);
        }
    }

    #[test]
    fn an_unrepresentable_backdrop_needs_a_choice_even_without_motion() {
        let mut s = Session::new(Document::new([8, 8]), true);
        s.select_all().unwrap();
        s.fill_selection(&Tools {
            color: Rgba8([255; 4]),
            ..Tools::default()
        })
        .unwrap();
        s.duplicate_layer(|_| "copy".into()).unwrap();
        let mut doc = s.document().clone();
        doc.background = Rgba8([16, 16, 16, 255]);
        for layer in &mut doc.layers {
            let LayerKind::Paint(paint) = &mut layer.kind else {
                unreachable!()
            };
            paint.opacity = 8.0 / 255.0;
        }
        // 32 on this background would need a premultiplied channel of 17 at alpha 16.
        assert_eq!(still_pixel(&doc), [32, 32, 32, 255]);
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.merge_visible(false);
        assert!(canvas.merge_warning().is_some());
        assert_eq!(canvas.session().document(), &doc);
        canvas.finish_merge(MergeChoice::Cancel);
        assert_eq!(canvas.session().document(), &doc);
    }

    #[test]
    fn pass_through_children_cannot_lose_their_external_backdrop() {
        use ugu_core::ops::Blend;
        let mut s = Session::new(Document::new([8, 8]), true);
        for color in [[255, 0, 0, 255], [0, 0, 255, 255]] {
            s.select_all().unwrap();
            s.fill_selection(&Tools {
                color: Rgba8(color),
                ..Tools::default()
            })
            .unwrap();
            s.add_layer().unwrap();
        }
        let mut doc = s.document().clone();
        let (_, changes) =
            command::wrap_layers_in_group(&doc, &[LayerId(2), LayerId(3)], "through".into())
                .unwrap();
        commit(&mut doc, changes).unwrap();
        let LayerKind::Group(group) = &mut doc.layers[1].kind else {
            unreachable!()
        };
        group.blend = Blend::Through;
        let LayerKind::Paint(blue) = &mut group.children[0].kind else {
            unreachable!()
        };
        blue.blend = Blend::Multiply;
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        select(&mut canvas, 2, 3);
        canvas.merge_selected();
        assert_eq!(still_pixel(canvas.session().document()), still_pixel(&doc));
        assert_eq!(canvas.session().document(), &doc);
        assert!(canvas.notice().is_some());
    }

    #[test]
    fn visible_merge_cannot_move_artwork_across_an_interleaved_reference() {
        let mut doc = layers(false);
        let (_, changes) = command::duplicate_layer(&doc, LayerId(2), "top".into()).unwrap();
        commit(&mut doc, changes).unwrap();
        doc.layers[1].reference = true;
        let mut canvas = Canvas::new(doc.clone(), |_| {});
        canvas.merge_visible(false);
        assert!(canvas.notice().is_some());
        assert_eq!(canvas.session().document(), &doc);
    }

    #[test]
    fn flattening_motion_waits_for_the_user_to_choose() {
        let mut canvas = Canvas::new(layers(false), |_| {});
        canvas.edit(|s| s.toggle_key(LayerId(1), [0.0; 2])).unwrap();
        let before = canvas.session().document().clone();
        canvas.merge_visible(false);
        assert_eq!(canvas.session().document(), &before);
        assert!(canvas.merge_warning().is_some());
        canvas.finish_merge(MergeChoice::Cancel);
        assert!(canvas.merge_warning().is_none());
        assert_eq!(canvas.session().document(), &before);
        canvas.merge_visible(false);
        canvas.finish_merge(MergeChoice::Copy);
        assert_eq!(canvas.session().document().layers[..2], before.layers);
        assert_eq!(canvas.session().document().layers.len(), 3);
        canvas.edit(Session::undo).unwrap();
        canvas.merge_visible(false);
        canvas.edit(Session::add_layer).unwrap();
        canvas.finish_merge(MergeChoice::Replace);
        assert_eq!(canvas.session().document().layers.len(), 3);
    }
}
