// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! What the window keeps for every document it shows and between runs: the
//! tools' settings and the colours used. A session is handed them when an
//! edit starts.

use std::collections::HashMap;

use ugu_core::brush::{self, Preset, PresetId};
use ugu_core::ops::{AssetId, Rgba8, Sampling};
use ugu_core::store::{self, Asset, BrushEngine, TipShape};

use crate::{FillSettings, ShapeKind, ShapeSettings, TextSettings, Tool, ToolSettings};

/// The colours strokes, fills and text were made with, newest first and each
/// once, as 2.2.13's colour history.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorHistory(Vec<Rgba8>);

impl ColorHistory {
    /// 2.2.13's.
    pub const CAPACITY: usize = 256;

    /// The first `CAPACITY` distinct colours of `colors`, in order.
    pub fn from_colors(colors: impl IntoIterator<Item = Rgba8>) -> Self {
        let mut kept: Vec<Rgba8> = Vec::new();
        for color in colors {
            if kept.len() == Self::CAPACITY {
                break;
            }
            if !kept.contains(&color) {
                kept.push(color);
            }
        }
        Self(kept)
    }

    pub fn colors(&self) -> &[Rgba8] {
        &self.0
    }

    /// Puts `color` first, moving it there if it was further down.
    pub fn record(&mut self, color: Rgba8) {
        self.0.retain(|each| *each != color);
        self.0.insert(0, color);
        self.0.truncate(Self::CAPACITY);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

pub fn is_pixel(preset: &Preset) -> bool {
    preset.brush.engine == BrushEngine::Pixel
}

/// What a preset not in use keeps until it is chosen again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kept {
    pub width: f32,
    pub stabilizer: f32,
    pub opacity: f32,
    pub fade: f32,
}

impl Kept {
    /// A preset as it comes: its own size and opacity, no stabilizer.
    pub fn of(preset: &Preset) -> Self {
        Self {
            width: preset.size,
            stabilizer: 0.0,
            opacity: preset.brush.opacity,
            fade: 0.0,
        }
    }

    pub fn from(settings: &ToolSettings) -> Self {
        Self {
            width: settings.width,
            stabilizer: settings.stabilizer,
            opacity: settings.opacity,
            fade: settings.fade,
        }
    }
}

/// A brush and an eraser, and what each preset not in use had when another
/// was chosen.
#[derive(Clone, Debug, PartialEq)]
pub struct Brushes {
    pub pen: ToolSettings,
    pub eraser: ToolSettings,
    /// By preset id.
    pub remembered: HashMap<PresetId, Kept>,
}

impl Brushes {
    /// 2.2.13's on a fresh install.
    pub fn plain() -> Self {
        Self {
            pen: ToolSettings::PEN,
            eraser: ToolSettings::ERASER,
            remembered: HashMap::new(),
        }
    }

    /// The first pixel brush and eraser at their own sizes.
    pub fn pixel() -> Self {
        let first = |presets: &[Preset]| {
            *presets
                .iter()
                .find(|preset| is_pixel(preset))
                .expect("a pixel preset of each")
        };
        let at_size = |preset: Preset| ToolSettings {
            preset,
            width: preset.size,
            stabilizer: 0.0,
            opacity: preset.brush.opacity,
            fade: 0.0,
            antialias: preset.brush.antialias,
        };
        Self {
            pen: at_size(first(&brush::BRUSHES)),
            eraser: at_size(first(&brush::ERASERS)),
            remembered: HashMap::new(),
        }
    }

    /// The eraser's settings with `Tool::Eraser`, else the brush's.
    pub fn get(&self, tool: Tool) -> &ToolSettings {
        match tool {
            Tool::Eraser => &self.eraser,
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
            | Tool::Move
            | Tool::Symmetry => &self.pen,
        }
    }

    pub fn get_mut(&mut self, tool: Tool) -> &mut ToolSettings {
        match tool {
            Tool::Eraser => &mut self.eraser,
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
            | Tool::Move
            | Tool::Symmetry => &mut self.pen,
        }
    }

    /// Makes `preset` the brush, or with `Tool::Eraser` the eraser. Each
    /// preset keeps its own width, stabilizer and opacity, starting from its
    /// size, none and its own, as width and stabilizer do in 2.2.13.
    pub fn choose(&mut self, tool: Tool, preset: Preset) {
        let settings = match tool {
            Tool::Eraser => &mut self.eraser,
            Tool::Pen
            | Tool::Select
            | Tool::Wand
            | Tool::Fill
            | Tool::Gradient
            | Tool::Text
            | Tool::Eyedropper
            | Tool::Shape
            | Tool::Move
            | Tool::Symmetry => &mut self.pen,
        };
        if settings.preset.id == preset.id {
            return;
        }
        self.remembered
            .insert(settings.preset.id, Kept::from(settings));
        let kept = self
            .remembered
            .remove(&preset.id)
            .unwrap_or_else(|| Kept::of(&preset));
        settings.preset = preset;
        settings.width = kept.width;
        settings.stabilizer = kept.stabilizer;
        settings.opacity = kept.opacity;
        settings.fade = kept.fade;
        if tool == Tool::Eraser {
            settings.antialias = preset.brush.antialias;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tools {
    pub tool: Tool,
    /// What strokes, fills and text are made with.
    pub color: Rgba8,
    /// The brush and the shape tool take away what they would paint, each
    /// in its own shape, as with Clip Studio Paint's transparent colour.
    /// Fills and text keep the colour.
    pub transparent: bool,
    /// The brush and eraser out of pixel mode.
    pub plain: Brushes,
    /// The brush and eraser in pixel mode, pixel presets only, so moving
    /// between documents in and out of the mode changes neither.
    pub pixel: Brushes,
    pub selection_shape: ShapeKind,
    pub lasso_paints: bool,
    pub shape: ShapeSettings,
    pub uses_pressure: bool,
    pub stabilize_by_speed: bool,
    pub fill: FillSettings,
    pub gradient: crate::GradientSettings,
    pub transform_sampling: Sampling,
    pub text: TextSettings,
    pub colors: ColorHistory,
    /// The user's own brushes, in the order shown.
    pub mine: Vec<MyBrush>,
    /// The gradients the user saved, in the order shown.
    pub gradients: Vec<crate::SavedGradient>,
    /// What the pen and fills paint through, in `color`; the eraser and
    /// the shape tool do not use it.
    pub pattern: Option<ugu_core::pattern::Pattern>,
    /// Whether pressing on a pixel with the move tool selects its layer.
    pub move_auto_select: bool,
}

/// One of the user's own brushes: an airbrush whose tip is `tip`
/// (decisions.md section 3).
#[derive(Clone, Debug, PartialEq)]
pub struct MyBrush {
    /// Its id is `PresetId::Mine` and its category `Category::Mine`.
    pub preset: Preset,
    pub name: String,
    pub tip: Asset,
}

impl Default for Tools {
    /// 2.2.13's on a fresh install.
    fn default() -> Self {
        Self {
            tool: Tool::Pen,
            color: Rgba8([0, 0, 0, 255]),
            transparent: false,
            plain: Brushes::plain(),
            pixel: Brushes::pixel(),
            selection_shape: ShapeKind::default(),
            lasso_paints: false,
            shape: ShapeSettings::DEFAULT,
            uses_pressure: true,
            stabilize_by_speed: false,
            fill: FillSettings::DEFAULT,
            gradient: crate::GradientSettings::default(),
            transform_sampling: Sampling::Smooth,
            text: TextSettings::DEFAULT,
            colors: ColorHistory::default(),
            mine: Vec::new(),
            gradients: Vec::new(),
            pattern: None,
            move_auto_select: true,
        }
    }
}

impl Tools {
    /// The brushes a document in pixel mode or out of it draws with.
    pub fn brushes(&self, pixel_mode: bool) -> &Brushes {
        if pixel_mode { &self.pixel } else { &self.plain }
    }

    pub fn brushes_mut(&mut self, pixel_mode: bool) -> &mut Brushes {
        if pixel_mode {
            &mut self.pixel
        } else {
            &mut self.plain
        }
    }

    /// Turns the tip of the user's brush `id` to `angle` degrees clockwise,
    /// and further by the stroke's direction when `follow`, for the brush
    /// too when it is that one. The user's brushes are brushes only, out of
    /// pixel mode.
    pub fn turn_tip(&mut self, id: PresetId, angle: f32, follow: bool) {
        let Some(mine) = self.mine.iter_mut().find(|mine| mine.preset.id == id) else {
            return;
        };
        let TipShape::Image { asset, .. } = mine.preset.brush.tip else {
            return;
        };
        let angle = angle.rem_euclid(360.0);
        mine.preset.brush.tip = TipShape::Image {
            asset,
            angle: if store::limits::TIP_ANGLE.contains(&angle) {
                angle
            } else {
                0.0
            },
            follow,
        };
        if self.plain.pen.preset.id == id {
            self.plain.pen.preset = mine.preset;
        }
    }

    /// Renames the user's brush `id`.
    pub fn rename_mine(&mut self, id: PresetId, name: String) {
        if let Some(mine) = self.mine.iter_mut().find(|mine| mine.preset.id == id) {
            mine.name = name;
        }
    }

    /// Deletes the user's brush `id`; a brush or eraser that was it becomes
    /// the first built-in one. Strokes drawn with it keep their tip, which
    /// their documents hold.
    pub fn delete_mine(&mut self, id: PresetId) {
        self.mine.retain(|mine| mine.preset.id != id);
        self.plain.remembered.remove(&id);
        if self.plain.pen.preset.id == id {
            self.plain.choose(Tool::Pen, brush::BRUSHES[0]);
            self.plain.remembered.remove(&id);
        }
    }

    /// The image a brush of the user's with the tip `id` draws with.
    pub fn tip(&self, id: AssetId) -> Option<&Asset> {
        self.mine
            .iter()
            .find(|mine| mine.preset.brush.tip_image() == Some(id))
            .map(|mine| &mine.tip)
    }

    /// What the current tool strokes with in such a document.
    pub fn stroke(&self, pixel_mode: bool) -> &ToolSettings {
        self.brushes(pixel_mode).get(self.tool)
    }

    /// Makes `preset` the brush, or with `Tool::Eraser` the eraser, of the
    /// brushes for `pixel_mode`; pixel mode takes pixel presets alone.
    pub fn choose_preset(&mut self, pixel_mode: bool, tool: Tool, preset: Preset) {
        if pixel_mode && !is_pixel(&preset) {
            return;
        }
        self.brushes_mut(pixel_mode).choose(tool, preset);
        // Pixel art fills without blending edges too; it can be turned on
        // again. Pixel mode never blends them.
        if !pixel_mode && is_pixel(&preset) && tool != Tool::Eraser {
            self.fill.antialias = false;
        }
    }

    /// Makes the colour that of `pixel`, a premultiplied pixel of the frame
    /// shown, in place of the transparent colour too; a clear pixel leaves
    /// it, as in 2.2.13. Returns whether what strokes are made with
    /// changed.
    pub fn pick_color(&mut self, pixel: [u8; 4]) -> bool {
        if pixel[3] == 0 {
            return false;
        }
        let color = Rgba8::from_premultiplied(pixel);
        let changed = self.color != color || self.transparent;
        self.choose_color(color);
        changed
    }

    /// Makes `color` what strokes, fills and text are made with, chosen
    /// over the transparent colour: for every way of choosing a colour, the
    /// one it already is too.
    pub fn choose_color(&mut self, color: Rgba8) {
        self.color = color;
        self.transparent = false;
    }
}
