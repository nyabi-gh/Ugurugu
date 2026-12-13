// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Edit > Register as brush tip: the current layer's alpha on the frame
//! shown, inside the selection if there is one, made a brush of the user's
//! (decisions.md section 3).

use ugu_core::brush::{Category, Preset, PresetId};
use ugu_core::document::{LayerId, LayerKind};
use ugu_core::store::{Brush, BrushEngine, Mask, TipShape};
use ugu_render::document::DocumentRenderer;
use ugu_render::plan::{Reference, RenderPlan};
use ugu_session::{MyBrush, Tool};
use vello_cpu::Pixmap;

use super::Canvas;

/// The longer side of a tip; a larger one is made smaller.
pub const TIP_EDGE: u32 = 512;

#[derive(Debug, PartialEq)]
pub enum TipError {
    /// Nothing is drawn there.
    Empty,
    Image(ugu_io::import::ImportError),
    Edit(ugu_core::edit::EditError),
}

/// The alpha of premultiplied `pixels`, `width` wide, inside `mask` (all of
/// them without one), cut to where it is not clear: its size and straight
/// RGBA, black where covered. `None` when all of it is clear.
pub fn cut_alpha(pixels: &[u8], width: usize, mask: Option<&Mask>) -> Option<([u32; 2], Vec<u8>)> {
    let height = pixels.len() / 4 / width.max(1);
    let alpha = |x: usize, y: usize| {
        let inside = mask.is_none_or(|mask| mask.contains(x as i32, y as i32));
        if inside {
            pixels[(y * width + x) * 4 + 3]
        } else {
            0
        }
    };
    let (mut left, mut top, mut right, mut bottom) = (width, height, 0, 0);
    for y in 0..height {
        for x in 0..width {
            if alpha(x, y) > 0 {
                left = left.min(x);
                right = right.max(x + 1);
                top = top.min(y);
                bottom = bottom.max(y + 1);
            }
        }
    }
    if right <= left {
        return None;
    }
    let mut straight = Vec::with_capacity((right - left) * (bottom - top) * 4);
    for y in top..bottom {
        for x in left..right {
            straight.extend([0, 0, 0, alpha(x, y)]);
        }
    }
    Some(([(right - left) as u32, (bottom - top) as u32], straight))
}

/// What the status bar says when making a tip fails.
pub fn notice(error: &TipError) -> String {
    match error {
        TipError::Empty => crate::i18n::tr("brush-tip-empty").to_owned(),
        TipError::Image(error) => failed(error.to_string()),
        TipError::Edit(error) => failed(super::edit_reason(error).to_owned()),
    }
}

fn failed(error: String) -> String {
    crate::i18n::tr_with("brush-tip-failed", &crate::i18n::args([("error", error)]))
}

/// A brush of the user's with the tip `asset`, `id` and `name`, at a size
/// near the tip's own.
pub fn brush_of(
    id: u32,
    name: String,
    asset: (ugu_core::ops::AssetId, ugu_core::store::Asset),
) -> MyBrush {
    let (tip, image) = asset;
    let [width, height] = image.size;
    MyBrush {
        preset: Preset {
            id: PresetId::Mine(id),
            category: Category::Mine,
            brush: Brush {
                engine: BrushEngine::Airbrush,
                tip: TipShape::Image {
                    asset: tip,
                    angle: 0.0,
                    follow: false,
                },
                opacity: 1.0,
                flow: 1.0,
                spacing: 0.25,
                size_dynamics: 0.5,
                antialias: true,
                ..Brush::DEFAULT
            },
            size: width.max(height).clamp(4, 128) as f32,
        },
        name,
        tip: image,
    }
}

impl Canvas {
    /// The paint layer a brush tip is made from: the current layer, or the
    /// cel an animation folder shows. A group has no pixels of its own.
    pub fn tip_source(&self) -> Option<LayerId> {
        let session = &self.tab.session;
        let current = session.current_layer();
        let layer = if session.folder() == Some(current) {
            session.exposed(current)?
        } else {
            current
        };
        matches!(
            session.document().layer(layer).map(|layer| &layer.kind),
            Some(LayerKind::Paint(_))
        )
        .then_some(layer)
    }

    /// Adds the current layer's alpha as a brush of the user's, makes it
    /// the brush and says so in the status bar. The layer is drawn here, on the window's thread: the
    /// command is chosen by hand, and a canvas-sized layer is drawn in tens
    /// of milliseconds.
    pub fn register_brush_tip(&mut self) -> Result<(), TipError> {
        // A pending transform or placed text is not in the document yet.
        self.edit(ugu_session::Session::settle)
            .map_err(TipError::Edit)?;
        let layer = self.tip_source().ok_or(TipError::Empty)?;
        let session = &self.tab.session;
        let document = session.document();
        let frame = session.frame();
        let plan = RenderPlan::reference(document, Reference::Layer(layer), frame).without_wobble();
        let [width, height] = document.canvas.map(|edge| edge as u16);
        let mut pixels = Pixmap::new(width, height);
        DocumentRenderer::new(crate::cache::worker_threads()).render_plan(
            document,
            &plan,
            frame,
            None,
            &mut pixels,
        );
        // The layer is drawn without its keys; the selection is where the
        // layer is shown.
        let inverse = document
            .transform(layer, session.cycle())
            .and_then(|transform| transform.inverse());
        let moved = match (session.selection(), inverse) {
            (Some(selection), Some(inverse)) => {
                Some(selection.transformed(inverse).ok_or(TipError::Empty)?)
            }
            _ => None,
        };
        let mask = moved
            .as_ref()
            .or(session.selection().map(|selection| &**selection))
            .map(|selection| selection.mask());
        let (size, straight) = cut_alpha(pixels.data_as_u8_slice(), usize::from(width), mask)
            .ok_or(TipError::Empty)?;
        let asset =
            ugu_io::import::from_rgba(size, straight, [TIP_EDGE; 2]).map_err(TipError::Image)?;
        let name = document
            .layer(layer)
            .map_or_else(String::new, |layer| layer.name.clone());
        self.set_tool(Tool::Pen).map_err(TipError::Edit)?;
        let tools = &mut self.tools;
        let id = tools
            .mine
            .iter()
            .filter_map(|mine| match mine.preset.id {
                PresetId::Mine(number) => Some(number),
                PresetId::Builtin(_) => None,
            })
            .max()
            .map_or(1, |most| most + 1);
        let notice = crate::i18n::tr_with(
            "brush-tip-registered",
            &crate::i18n::args([("name", name.clone())]),
        );
        let mine = brush_of(id, name, asset);
        let preset = mine.preset;
        tools.mine.push(mine);
        tools.choose_preset(false, Tool::Pen, preset);
        self.notice = Some(notice);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::selection::Combine;

    #[test]
    fn the_alpha_is_cut_to_what_is_drawn_inside_the_selection() {
        // 4×3, drawn at (1, 0) and (2, 2); the selection leaves out (2, 2).
        let mut pixels = vec![0; 4 * 3 * 4];
        pixels[4..8].copy_from_slice(&[10, 20, 30, 200]);
        pixels[(2 * 4 + 2) * 4..(2 * 4 + 2) * 4 + 4].copy_from_slice(&[0, 0, 0, 90]);
        assert_eq!(
            cut_alpha(&pixels, 4, None),
            Some((
                [2, 3],
                [
                    [0, 0, 0, 200],
                    [0, 0, 0, 0],
                    [0, 0, 0, 0],
                    [0, 0, 0, 0],
                    [0, 0, 0, 0],
                    [0, 0, 0, 90],
                ]
                .concat()
            ))
        );
        let left = Mask {
            bounds: [0, 0, 2, 3],
            bits: vec![0b1100_0000; 3].into(),
        };
        assert_eq!(
            cut_alpha(&pixels, 4, Some(&left)),
            Some(([1, 1], vec![0, 0, 0, 200]))
        );
        assert_eq!(cut_alpha(&[0; 16], 2, None), None);
    }

    #[test]
    fn a_brush_from_a_tip_is_an_airbrush_in_range_at_about_its_size() {
        let asset =
            ugu_io::import::from_rgba([600, 300], vec![255; 600 * 300 * 4], [TIP_EDGE; 2]).unwrap();
        assert_eq!(asset.1.size, [512, 256]);
        let mine = brush_of(3, "Leaf".to_owned(), asset);
        assert!(ugu_core::store::brush_in_range(&mine.preset.brush));
        assert_eq!(mine.preset.id, PresetId::Mine(3));
        assert_eq!(mine.preset.size, 128.0);
    }

    #[test]
    fn a_tip_comes_from_a_folder_s_cel_and_not_from_a_group() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let (id, asset) =
            ugu_io::import::from_rgba([8, 8], [0, 0, 0, 255].repeat(64), [TIP_EDGE; 2]).unwrap();
        canvas.edit(|session| {
            session.place_image(id, asset).unwrap();
            session.settle().unwrap();
        });
        let cel = canvas.session().current_layer();
        canvas
            .edit(ugu_session::Session::make_animation_folder)
            .unwrap();
        let folder = canvas.session().folder().unwrap();
        canvas.edit(|session| session.select_layer(folder)).unwrap();
        assert_eq!(canvas.session().current_layer(), folder);
        assert_eq!(canvas.tip_source(), Some(cel));
        canvas.register_brush_tip().unwrap();
        assert_eq!(canvas.tools().mine.len(), 1);
        let said = crate::i18n::tr_with(
            "brush-tip-registered",
            &crate::i18n::args([("name", canvas.tools().mine[0].name.clone())]),
        );
        assert_eq!(canvas.notice(), Some(said.as_str()));

        canvas.edit(ugu_session::Session::add_group).unwrap();
        let (Some(group), _) = canvas.session().document().position(folder).unwrap() else {
            panic!("the folder is put in the group");
        };
        canvas.edit(|session| session.select_layer(group)).unwrap();
        assert_eq!(canvas.tip_source(), None);
    }

    #[test]
    fn the_selection_cuts_what_a_moved_layer_shows_under_it() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let (id, asset) =
            ugu_io::import::from_rgba([8, 8], [0, 0, 0, 255].repeat(64), [TIP_EDGE; 2]).unwrap();
        let tools = canvas.tools().clone();
        canvas.edit(|session| {
            session.place_image(id, asset).unwrap();
            session.settle().unwrap();
            let layer = session.current_layer();
            let pose = ugu_core::keys::Pose {
                offset: [-24.0, 0.0],
                ..ugu_core::keys::Pose::REST
            };
            session.set_pose(layer, pose, [32.0, 32.0]).unwrap();
            // Around the image where it is shown, away from where it is drawn.
            session.begin_selection(
                ugu_session::ShapeKind::Rectangle,
                [0.0, 20.0],
                Combine::Replace,
            );
            session.extend_selection([20.0, 44.0]);
            session.end_selection(&tools, [20.0, 44.0]).unwrap();
        });
        canvas.register_brush_tip().unwrap();
        assert_eq!(canvas.tools().mine[0].tip.size, [8, 8]);
    }

    #[test]
    fn a_pending_transform_is_applied_before_the_layer_is_read() {
        let mut canvas = Canvas::new(ugu_core::document::Document::new([64, 64]), |_| {});
        let (id, asset) =
            ugu_io::import::from_rgba([8, 8], [0, 0, 0, 255].repeat(64), [TIP_EDGE; 2]).unwrap();
        canvas.edit(|session| {
            session.place_image(id, asset).unwrap();
            assert!(session.set_transform(ugu_core::ops::Affine::scaling_about(
                [2.0, 2.0],
                [32.0, 32.0]
            )));
        });
        canvas.register_brush_tip().unwrap();
        assert!(canvas.session().pending().is_none());
        let [width, height] = canvas.tools().mine[0].tip.size;
        assert!(width >= 16 && height >= 16, "{width}×{height}");
    }
}
