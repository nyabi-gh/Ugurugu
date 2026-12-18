// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The tools and the colour history in the settings file, as 2.2.13 keeps its
//! `drawingTools` keys and colour history. A value out of range is brought
//! into it, an unknown one is left at its default, and either is logged.

use serde_json::{Map, Value, json};
use ugu_core::brush::{self, Preset, PresetId};
use ugu_core::filter::{Dither, Gradient, Quantize, Stop, UNIT, limits as filter_limits};
use ugu_core::gradient::{Shape as GradientShape, Spread};
use ugu_core::ops::{Rgba8, Sampling};
use ugu_core::pattern::Pattern;
use ugu_core::store::limits::{self, FADE, STROKE_WIDTH};
use ugu_session::{
    Brushes, ColorHistory, FillSettings, Kept, PickSource, Reads, SavedGradient, Shape, ShapeKind,
    ShapePaint, ShapeSettings, TextSettings, Tool, ToolSettings, Tools, is_pixel,
};

const TOOLS: [(Tool, &str); 12] = [
    (Tool::Pen, "brush"),
    (Tool::Blend, "blend"),
    (Tool::Eraser, "eraser"),
    (Tool::Select, "select"),
    (Tool::Wand, "wand"),
    (Tool::Fill, "fill"),
    (Tool::Gradient, "gradient"),
    (Tool::Text, "text"),
    (Tool::Eyedropper, "eyedropper"),
    (Tool::Shape, "shape"),
    (Tool::Move, "move"),
    (Tool::Symmetry, "symmetry"),
];
const BLEND_MODES: [(ugu_core::ops::BlendBrushMode, &str); 3] = [
    (ugu_core::ops::BlendBrushMode::Mix, "mix"),
    (ugu_core::ops::BlendBrushMode::Blur, "blur"),
    (ugu_core::ops::BlendBrushMode::Smear, "smear"),
];
const SHAPES: [(ShapeKind, &str); 6] = [
    (ShapeKind::Freehand, "freehand"),
    (ShapeKind::Rectangle, "rectangle"),
    (ShapeKind::Ellipse, "ellipse"),
    (ShapeKind::Polyline, "polyline"),
    (ShapeKind::Pen, "pen"),
    (ShapeKind::Erase, "erase"),
];
const PICK_SOURCES: [(PickSource, &str); 2] = [
    (PickSource::Display, "display"),
    (PickSource::CurrentLayer, "currentLayer"),
];
const FIGURES: [(Shape, &str); 9] = [
    (Shape::Line, "line"),
    (Shape::Rectangle, "rectangle"),
    (Shape::Ellipse, "ellipse"),
    (Shape::Polygon, "polygon"),
    (Shape::Star, "star"),
    (Shape::Parallelogram, "parallelogram"),
    (Shape::Trapezoid, "trapezoid"),
    (Shape::Semicircle, "semicircle"),
    (Shape::Moon, "moon"),
];
const SHAPE_PAINTS: [(ShapePaint, &str); 3] = [
    (ShapePaint::Outline, "outline"),
    (ShapePaint::Fill, "fill"),
    (ShapePaint::Both, "both"),
];
const SAMPLINGS: [(Sampling, &str); 2] =
    [(Sampling::Smooth, "smooth"), (Sampling::Nearest, "nearest")];
const GRADIENT_SHAPES: [(GradientShape, &str); 2] = [
    (GradientShape::Linear, "linear"),
    (GradientShape::Radial, "radial"),
];
const SPREADS: [(Spread, &str); 11] = [
    (Spread::Ordered(Dither::None), "none"),
    (Spread::Ordered(Dither::Checker), "checker"),
    (Spread::Ordered(Dither::Lines), "lines"),
    (Spread::Ordered(Dither::Diagonal), "diagonal"),
    (Spread::Ordered(Dither::Crosshatch), "crosshatch"),
    (Spread::Ordered(Dither::Halftone), "halftone"),
    (Spread::Ordered(Dither::Bayer2), "bayer2"),
    (Spread::Ordered(Dither::Bayer4), "bayer4"),
    (Spread::Ordered(Dither::Bayer8), "bayer8"),
    (Spread::FloydSteinberg, "floydSteinberg"),
    (Spread::Atkinson, "atkinson"),
];
const READS: [(Reads, &str); 3] = [
    (Reads::Current, "current"),
    (Reads::Marked, "marked"),
    (Reads::Visible, "visible"),
];

fn name<T: PartialEq + Copy>(table: &[(T, &'static str)], value: T) -> &'static str {
    table
        .iter()
        .find(|(each, _)| *each == value)
        .map(|(_, name)| *name)
        .expect("every value is named")
}

/// Reads `key` of `object` as one of `table`'s names into `into`.
fn named<T: Copy>(object: &Map<String, Value>, key: &str, table: &[(T, &str)], into: &mut T) {
    let Some(value) = object.get(key) else {
        return;
    };
    match table.iter().find(|(_, name)| value.as_str() == Some(*name)) {
        Some((found, _)) => *into = *found,
        None => tracing::warn!(key, %value, "unknown tool setting"),
    }
}

fn boolean(object: &Map<String, Value>, key: &str, into: &mut bool) {
    match object.get(key) {
        None => {}
        Some(Value::Bool(value)) => *into = *value,
        Some(value) => tracing::warn!(key, %value, "a tool setting is not true or false"),
    }
}

/// Reads `key` as a number brought into `range`.
fn number(
    object: &Map<String, Value>,
    key: &str,
    range: std::ops::RangeInclusive<f32>,
) -> Option<f32> {
    let value = object.get(key)?;
    let Some(number) = value.as_f64().map(|number| number as f32) else {
        tracing::warn!(key, %value, "a tool setting is not a number");
        return None;
    };
    let kept = number.clamp(*range.start(), *range.end());
    if kept != number {
        tracing::warn!(key, number, kept, "a tool setting was out of range");
    }
    Some(kept)
}

fn object<'a>(value: &'a Value, key: &str) -> Option<&'a Map<String, Value>> {
    let found = value.get(key)?;
    if found.as_object().is_none() {
        tracing::warn!(key, "a tool setting is not an object");
    }
    found.as_object()
}

/// `#rrggbbaa`, straight alpha.
pub(super) fn color_text(Rgba8([r, g, b, a]): Rgba8) -> String {
    format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
}

pub(super) fn parse_color(text: &str) -> Option<Rgba8> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 8 || !digits.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some(Rgba8([channel(0)?, channel(2)?, channel(4)?, channel(6)?]))
}

/// The preset named `id` among `presets`, a pixel one when `pixel_only`,
/// else `kept`.
fn preset<'a>(
    id: Option<&Value>,
    presets: impl IntoIterator<Item = &'a Preset>,
    pixel_only: bool,
    kept: Preset,
) -> Preset {
    let Some(id) = id else {
        return kept;
    };
    let named = id.as_str().and_then(PresetId::parse);
    presets
        .into_iter()
        .find(|preset| Some(preset.id) == named && (!pixel_only || is_pixel(preset)))
        .copied()
        .unwrap_or_else(|| {
            tracing::warn!(%id, "unknown preset in the settings");
            kept
        })
}

#[cfg(test)]
fn parse(value: &Value) -> Tools {
    read(value, Tools::default())
}

/// `brushes` with what `value` holds taken over them: `brush`, `eraser` and
/// every preset's width, stabilizer and opacity in `presets`. `mine` are the
/// user's own brushes.
fn read_brushes(value: &Value, mut brushes: Brushes, pixel_only: bool, mine: &[Preset]) -> Brushes {
    // Every preset's, the ones in use included; one at its own is the same
    // as one not kept.
    for settings in [brushes.pen, brushes.eraser] {
        let kept = Kept::from(&settings);
        if kept != Kept::of(&settings.preset) {
            brushes.remembered.insert(settings.preset.id, kept);
        }
    }
    if let Some(presets) = object(value, "presets") {
        for (id, kept) in presets {
            let named = PresetId::parse(id);
            let Some(preset) = brush::BRUSHES
                .iter()
                .chain(&brush::ERASERS)
                .chain(mine)
                .find(|preset| Some(preset.id) == named)
                .filter(|preset| !pixel_only || is_pixel(preset))
            else {
                tracing::warn!(id, "unknown preset in the settings");
                continue;
            };
            let Some(kept) = kept.as_object() else {
                continue;
            };
            let own = Kept::of(preset);
            let mut brush = own.brush;
            if let Some(flow) = number(kept, "flow", 0.01..=1.0) {
                brush.flow = flow;
            }
            if let Some(hardness) = number(kept, "hardness", 0.0..=1.0) {
                brush.hardness = hardness;
            }
            if let Some(spacing) = number(kept, "spacing", limits::SPACING) {
                brush.spacing = spacing;
            }
            if let Some(sd) = number(kept, "sizeDynamics", 0.0..=1.0) {
                brush.size_dynamics = sd;
            }
            if let Some(od) = number(kept, "opacityDynamics", 0.0..=1.0) {
                brush.opacity_dynamics = od;
            }
            if let Some(ts) = number(kept, "taperStart", ugu_core::store::limits::TAPER) {
                brush.taper_start = ts;
            }
            if let Some(te) = number(kept, "taperEnd", ugu_core::store::limits::TAPER) {
                brush.taper_end = te;
            }
            if let Some(ws) = number(kept, "wobbleScale", limits::WOBBLE_SCALE) {
                brush.wobble_scale = ws;
            }
            if brush.engine == ugu_core::store::BrushEngine::Spray {
                brush.scatter = number(kept, "scatter", limits::SCATTER).unwrap_or(brush.scatter);
                brush.particle_size = number(kept, "particleSize", limits::PARTICLE_SIZE)
                    .unwrap_or(brush.particle_size);
                brush.density = number(kept, "density", limits::DENSITY).unwrap_or(brush.density);
                brush.size_jitter =
                    number(kept, "sizeJitter", 0.0..=1.0).unwrap_or(brush.size_jitter);
                boolean(kept, "animatedJitter", &mut brush.animated_jitter);
            }
            let kept = Kept {
                width: number(kept, "width", STROKE_WIDTH).unwrap_or(own.width),
                stabilizer: number(kept, "stabilizer", 0.0..=1.0).unwrap_or(own.stabilizer),
                // Not in settings written before the opacity setting.
                opacity: number(kept, "opacity", 0.01..=1.0).unwrap_or(own.opacity),
                fade: number(kept, "fade", FADE).unwrap_or(own.fade),
                brush,
            };
            brushes.remembered.insert(preset.id, kept);
        }
    }
    let settings_of = |mut chosen: Preset, base: ToolSettings| {
        let kept = brushes
            .remembered
            .get(&chosen.id)
            .copied()
            .unwrap_or_else(|| Kept::of(&chosen));
        chosen.brush = kept.brush;
        ToolSettings {
            preset: chosen,
            width: kept.width,
            stabilizer: kept.stabilizer,
            opacity: kept.opacity,
            fade: kept.fade,
            ..base
        }
    };
    let brush = object(value, "brush");
    let pen = preset(
        brush.and_then(|brush| brush.get("preset")),
        brush::BRUSHES.iter().chain(mine),
        pixel_only,
        brushes.pen.preset,
    );
    brushes.pen = settings_of(pen, brushes.pen);
    if let Some(brush) = brush {
        boolean(brush, "antialias", &mut brushes.pen.antialias);
    }
    let eraser_value = object(value, "eraser");
    let eraser = preset(
        eraser_value.and_then(|eraser| eraser.get("preset")),
        &brush::ERASERS,
        pixel_only,
        brushes.eraser.preset,
    );
    // Another eraser starts from its own antialiasing, as choosing it does.
    let antialias = if eraser.id == brushes.eraser.preset.id {
        brushes.eraser.antialias
    } else {
        eraser.brush.antialias
    };
    brushes.eraser = ToolSettings {
        antialias,
        ..settings_of(eraser, brushes.eraser)
    };
    if let Some(eraser) = eraser_value {
        boolean(eraser, "antialias", &mut brushes.eraser.antialias);
    }
    brushes.remembered.remove(&pen.id);
    brushes.remembered.remove(&eraser.id);
    brushes
}

/// Settings from before pixel mode had brushes of its own kept the pixel
/// brush and eraser it chose in `brush` and `eraser`, and the ones they
/// replaced in `beforePixel`: those go back out of pixel mode and the pixel
/// ones become the pixel mode's.
fn read_before_pixel(before: &Map<String, Value>, tools: &mut Tools) {
    let pen = preset(
        before.get("brush"),
        &brush::BRUSHES,
        false,
        tools.plain.pen.preset,
    );
    let eraser = preset(
        before.get("eraser"),
        &brush::ERASERS,
        false,
        tools.plain.eraser.preset,
    );
    for (tool, chosen) in [(Tool::Pen, pen), (Tool::Eraser, eraser)] {
        let replaced = *tools.plain.get(tool);
        if !is_pixel(&replaced.preset) {
            continue;
        }
        *tools.pixel.get_mut(tool) = replaced;
        tools.plain.choose(tool, chosen);
        tools.plain.remembered.remove(&replaced.preset.id);
    }
    boolean(before, "fillAntialias", &mut tools.fill.antialias);
}

/// `tools` with what `value` holds taken over them.
pub(super) fn read(value: &Value, mut tools: Tools) -> Tools {
    let Some(top) = value.as_object() else {
        tracing::warn!("the tool settings are not an object");
        return tools;
    };
    named(top, "tool", &TOOLS, &mut tools.tool);
    if let Some(text) = object(value, "brush").and_then(|brush| brush.get("color")) {
        match text.as_str().and_then(parse_color) {
            Some(color) => tools.color = color,
            None => tracing::warn!(%text, "the brush colour in the settings is not #rrggbbaa"),
        }
    }
    if let Some(text) = object(value, "brush").and_then(|brush| brush.get("subColor")) {
        match text.as_str().and_then(parse_color) {
            Some(color) => tools.sub_color = color,
            None => tracing::warn!(%text, "the sub colour in the settings is not #rrggbbaa"),
        }
    }
    let mine: Vec<Preset> = tools.mine.iter().map(|mine| mine.preset).collect();
    let previous = tools.plain.pen.preset.id;
    tools.plain = read_brushes(value, tools.plain, false, &mine);
    if let Some(pixel) = top.get("pixel") {
        tools.pixel = read_brushes(pixel, tools.pixel, true, &mine);
    }

    if let Some(selection) = object(value, "selection") {
        named(selection, "shape", &SHAPES, &mut tools.selection_shape);
        boolean(selection, "paint", &mut tools.lasso_paints);
        if let Some(width) = number(selection, "penWidth", STROKE_WIDTH) {
            tools.selection_pen_width = width;
        }
        named(
            selection,
            "sampling",
            &SAMPLINGS,
            &mut tools.transform_sampling,
        );
    }
    if let Some(eyedropper) = object(value, "eyedropper") {
        named(eyedropper, "source", &PICK_SOURCES, &mut tools.pick_source);
    }
    if let Some(shape) = object(value, "shape") {
        named(shape, "shape", &FIGURES, &mut tools.shape.shape);
        let corners = ShapeSettings::CORNERS;
        let range = *corners.start() as f32..=*corners.end() as f32;
        if let Some(sides) = number(shape, "sides", range.clone()) {
            tools.shape.sides = sides.round() as u32;
        }
        if let Some(points) = number(shape, "points", range) {
            tools.shape.points = points.round() as u32;
        }
        let inner = ShapeSettings::INNER;
        if let Some(inner) = number(shape, "inner", *inner.start() as f32..=*inner.end() as f32) {
            tools.shape.inner = inner.round() as u32;
        }
        named(shape, "paint", &SHAPE_PAINTS, &mut tools.shape.paint);
    }
    if let Some(tablet) = object(value, "tablet") {
        boolean(tablet, "pressure", &mut tools.uses_pressure);
        boolean(tablet, "stabilizeBySpeed", &mut tools.stabilize_by_speed);
        if let Some(arr) = tablet.get("pressureCurve").and_then(Value::as_array)
            && arr.len() == 4
            && let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
                arr[0].as_f64(),
                arr[1].as_f64(),
                arr[2].as_f64(),
                arr[3].as_f64(),
            )
        {
            tools.pressure_curve = ugu_session::PressureCurve {
                points: [
                    (x1 as f32).clamp(0.0, 1.0),
                    (y1 as f32).clamp(0.0, 1.0),
                    (x2 as f32).clamp(0.0, 1.0),
                    (y2 as f32).clamp(0.0, 1.0),
                ],
            };
        }
    }
    if let Some(blend) = object(value, "blend") {
        named(blend, "mode", &BLEND_MODES, &mut tools.blend.mode);
        if let Some(w) = number(blend, "width", STROKE_WIDTH) {
            tools.blend.width = w;
        }
        if let Some(s) = number(blend, "strength", 0.01..=1.0) {
            tools.blend.strength = s;
        }
        if let Some(st) = number(blend, "stretch", 0.0..=1.0) {
            tools.blend.stretch = st;
        }
        if let Some(h) = number(blend, "hardness", 0.0..=1.0) {
            tools.blend.hardness = h;
        }
        if let Some(sp) = number(blend, "spacing", 0.05..=1.0) {
            tools.blend.spacing = sp;
        }
        if let Some(stab) = number(blend, "stabilizer", 0.0..=1.0) {
            tools.blend.stabilizer = stab;
        }
    }
    if let Some(fill) = object(value, "fill") {
        named(fill, "reads", &READS, &mut tools.fill.reads);
        boolean(fill, "byColour", &mut tools.fill.by_colour);
        if let Some(tolerance) = number(fill, "tolerance", 0.0..=255.0) {
            tools.fill.tolerance = tolerance.round() as u8;
        }
        boolean(fill, "antialias", &mut tools.fill.antialias);
        if let Some(gap) = number(fill, "gap", 0.0..=f32::from(FillSettings::WIDEST_GAP)) {
            tools.fill.gap = gap.round() as u8;
        }
        let scaling = FillSettings::AREA_SCALING_RANGE;
        if let Some(area) = number(
            fill,
            "areaScaling",
            f32::from(*scaling.start())..=f32::from(*scaling.end()),
        ) {
            tools.fill.area_scaling = area.round() as i8;
        }
        boolean(fill, "encloseAndFill", &mut tools.fill.enclose_and_fill);
    }
    if let Some(gradient) = object(value, "gradient") {
        read_gradient(gradient, &mut tools.gradient);
    }
    if let Some(pattern) = value.get("pattern") {
        match read_pattern(pattern) {
            Some(read) => tools.pattern = Some(read),
            None => tracing::warn!(%pattern, "the pattern in the settings is not one"),
        }
    }
    if let Some(text) = object(value, "text") {
        match text.get("family") {
            None | Some(Value::Null) => {}
            Some(Value::String(family)) if !family.is_empty() => {
                tools.text.family = Some(family.clone());
            }
            Some(value) => tracing::warn!(%value, "the text family in the settings is not a name"),
        }
        if let Some(size) = number(text, "size", TextSettings::SIZE) {
            tools.text.size = size;
        }
        boolean(text, "filled", &mut tools.text.filled);
    }
    if let Some(moving) = object(value, "move") {
        boolean(moving, "autoSelect", &mut tools.move_auto_select);
    }
    if let Some(before) = object(value, "beforePixel") {
        read_before_pixel(before, &mut tools);
    }
    // Older files only identify the active family. A partial import may leave it alone.
    if tools.plain.pen.preset.id != previous {
        tools.remember_preset(tools.plain.pen.preset);
    }
    if let Some(last) = top.get("lastPresets").and_then(Value::as_array) {
        for key in last {
            if let Some(id) = key.as_str().and_then(PresetId::parse)
                && let Some(preset) = brush::BRUSHES.iter().chain(&mine).find(|p| p.id == id)
            {
                tools.remember_preset(*preset);
            }
        }
    }
    // Only infer the airbrush from the mixed group for older settings.
    // Deleting a custom brush resets that group without changing the airbrush.
    if let Some(preset) = top
        .get("lastAirbrush")
        .and_then(Value::as_str)
        .and_then(brush::find)
        && preset.category == brush::Category::Airbrush
    {
        tools.last_airbrush_preset = preset.id;
    }
    tools
}

/// `brush`, `eraser` and `presets` of `brushes`.
fn brushes_to_json(brushes: &Brushes) -> Map<String, Value> {
    let mut presets = Map::new();
    let mut kept: Vec<(PresetId, Kept)> = brushes
        .remembered
        .iter()
        .map(|(id, kept)| (*id, *kept))
        .collect();
    for settings in [&brushes.pen, &brushes.eraser] {
        kept.retain(|(id, _)| *id != settings.preset.id);
        kept.push((settings.preset.id, Kept::from(settings)));
    }
    for (id, kept) in kept {
        let mut entry = json!({
            "width": kept.width,
            "stabilizer": kept.stabilizer,
            "opacity": kept.opacity,
            "fade": kept.fade,
        });
        if let Some(obj) = entry.as_object_mut() {
            let b = kept.brush;
            obj.insert("flow".to_owned(), b.flow.into());
            obj.insert("hardness".to_owned(), b.hardness.into());
            obj.insert("spacing".to_owned(), b.spacing.into());
            obj.insert("sizeDynamics".to_owned(), b.size_dynamics.into());
            obj.insert("opacityDynamics".to_owned(), b.opacity_dynamics.into());
            if b.taper_start > 0.0 {
                obj.insert("taperStart".to_owned(), b.taper_start.into());
            }
            if b.taper_end > 0.0 {
                obj.insert("taperEnd".to_owned(), b.taper_end.into());
            }
            obj.insert("wobbleScale".to_owned(), b.wobble_scale.into());
            if b.engine == ugu_core::store::BrushEngine::Spray {
                obj.insert("scatter".to_owned(), b.scatter.into());
                obj.insert("particleSize".to_owned(), b.particle_size.into());
                obj.insert("density".to_owned(), b.density.into());
                obj.insert("sizeJitter".to_owned(), b.size_jitter.into());
                obj.insert("animatedJitter".to_owned(), b.animated_jitter.into());
            }
        }
        presets.insert(id.key(), entry);
    }
    let mut object = Map::new();
    object.insert(
        "brush".to_owned(),
        json!({
            "preset": brushes.pen.preset.id.key(),
            "antialias": brushes.pen.antialias,
        }),
    );
    object.insert(
        "eraser".to_owned(),
        json!({
            "preset": brushes.eraser.preset.id.key(),
            "antialias": brushes.eraser.antialias,
        }),
    );
    object.insert("presets".to_owned(), presets.into());
    object
}

/// `value`, as `to_json` writes it, without the user's own brushes: the
/// brush is left as the reader has it, and nothing is kept for them. Pixel
/// mode has none of them.
pub(super) fn leave_out_mine(value: &mut Value) {
    let is_mine = |key: &str| matches!(PresetId::parse(key), Some(PresetId::Mine(_)));
    if let Some(last) = value.get_mut("lastPresets").and_then(Value::as_array_mut) {
        last.retain(|key| !key.as_str().is_some_and(is_mine));
    }
    if let Some(brush) = value.get_mut("brush").and_then(Value::as_object_mut)
        && brush
            .get("preset")
            .and_then(Value::as_str)
            .is_some_and(is_mine)
    {
        brush.remove("preset");
    }
    if let Some(presets) = value.get_mut("presets").and_then(Value::as_object_mut) {
        presets.retain(|key, _| !is_mine(key));
    }
}

/// The gradient tool's settings in `object` into `into`; stops that make
/// no gradient are left as they were.
fn read_gradient(object: &Map<String, Value>, into: &mut ugu_session::GradientSettings) {
    named(object, "shape", &GRADIENT_SHAPES, &mut into.shape);
    named(object, "dither", &SPREADS, &mut into.spread);
    if let Some(stops) = object.get("stops") {
        match read_stops(stops) {
            Some(gradient) => into.gradient = gradient,
            None => tracing::warn!(%stops, "the gradient tool's stops make no gradient"),
        }
    }
    let Some(quantize) = object.get("quantize") else {
        return;
    };
    let count = |key: &str, range: std::ops::RangeInclusive<u8>| {
        number(
            quantize.as_object()?,
            key,
            f32::from(*range.start())..=f32::from(*range.end()),
        )
        .map(|count| count.round() as u8)
    };
    into.quantize = match quantize.as_str() {
        Some("smooth") => Quantize::Smooth,
        _ => match (
            count("overall", filter_limits::OVERALL_LEVELS),
            count("perSegment", filter_limits::SEGMENT_STEPS),
        ) {
            (Some(levels), _) => Quantize::Overall(levels),
            (None, Some(steps)) => Quantize::PerSegment(steps),
            (None, None) => {
                tracing::warn!(%quantize, "unknown gradient banding");
                return;
            }
        },
    };
}

/// `{ "width", "height", "rows" }` as a pattern, as documents keep it, if
/// it is one.
fn read_pattern(value: &Value) -> Option<Pattern> {
    let size = |key| u8::try_from(value.get(key)?.as_u64()?).ok();
    let (width, height) = (size("width")?, size("height")?);
    let listed = value.get("rows")?.as_array()?;
    let mut rows = [0; 8];
    if listed.len() != usize::from(height) || listed.len() > rows.len() {
        return None;
    }
    for (row, value) in rows.iter_mut().zip(listed) {
        *row = u8::try_from(value.as_u64()?).ok()?;
    }
    Some(Pattern::new(width, height, rows)).filter(Pattern::is_valid)
}

/// A list of `{ "at", "color" }` stops as a gradient, if they make one.
fn read_stops(stops: &Value) -> Option<Gradient> {
    let stops = stops
        .as_array()?
        .iter()
        .map(|stop| {
            let at = stop
                .get("at")?
                .as_u64()
                .filter(|at| *at <= u64::from(UNIT))?;
            let color = parse_color(stop.get("color")?.as_str()?)?;
            Some(Stop {
                at: at as u32,
                color,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Gradient { stops }).filter(Gradient::is_valid)
}

fn stops_to_json(gradient: &Gradient) -> Value {
    gradient
        .stops
        .iter()
        .map(|stop| json!({ "at": stop.at, "color": color_text(stop.color) }))
        .collect()
}

fn gradient_to_json(gradient: &ugu_session::GradientSettings) -> Value {
    json!({
        "shape": name(&GRADIENT_SHAPES, gradient.shape),
        "stops": stops_to_json(&gradient.gradient),
        "quantize": match gradient.quantize {
            Quantize::Smooth => json!("smooth"),
            Quantize::Overall(levels) => json!({ "overall": levels }),
            Quantize::PerSegment(steps) => json!({ "perSegment": steps }),
        },
        "dither": name(&SPREADS, gradient.spread),
    })
}

pub(super) fn to_json(tools: &Tools) -> Value {
    let mut text = Map::new();
    if let Some(family) = &tools.text.family
        && !ugu_text::Fonts::is_file_family(family)
    {
        text.insert("family".to_owned(), family.clone().into());
    }
    text.insert("size".to_owned(), tools.text.size.into());
    text.insert("filled".to_owned(), tools.text.filled.into());
    let mut value = json!({
        "tool": name(&TOOLS, tools.tool),
        "lastPresets": [tools.last_pen_preset.key(), tools.last_brush_preset.key()],
        "lastAirbrush": tools.last_airbrush_preset.key(),
        "pixel": brushes_to_json(&tools.pixel),
        "selection": {
            "shape": name(&SHAPES, tools.selection_shape),
            "paint": tools.lasso_paints,
            "penWidth": tools.selection_pen_width,
            "sampling": name(&SAMPLINGS, tools.transform_sampling),
        },
        "eyedropper": {
            "source": name(&PICK_SOURCES, tools.pick_source),
        },
        "shape": {
            "shape": name(&FIGURES, tools.shape.shape),
            "sides": tools.shape.sides,
            "points": tools.shape.points,
            "inner": tools.shape.inner,
            "paint": name(&SHAPE_PAINTS, tools.shape.paint),
        },
        "tablet": {
            "pressure": tools.uses_pressure,
            "stabilizeBySpeed": tools.stabilize_by_speed,
            "pressureCurve": [
                tools.pressure_curve.points[0],
                tools.pressure_curve.points[1],
                tools.pressure_curve.points[2],
                tools.pressure_curve.points[3],
            ],
        },
        "blend": {
            "mode": name(&BLEND_MODES, tools.blend.mode),
            "width": tools.blend.width,
            "strength": tools.blend.strength,
            "stretch": tools.blend.stretch,
            "hardness": tools.blend.hardness,
            "spacing": tools.blend.spacing,
            "stabilizer": tools.blend.stabilizer,
        },
        "fill": {
            "reads": name(&READS, tools.fill.reads),
            "byColour": tools.fill.by_colour,
            "tolerance": tools.fill.tolerance,
            "antialias": tools.fill.antialias,
            "gap": tools.fill.gap,
            "areaScaling": tools.fill.area_scaling,
            "encloseAndFill": tools.fill.enclose_and_fill,
        },
        "gradient": gradient_to_json(&tools.gradient),
        "text": text,
        "move": { "autoSelect": tools.move_auto_select },
    });
    let object = value.as_object_mut().expect("an object");
    if let Some(pattern) = tools.pattern {
        let rows = &pattern.rows[..usize::from(pattern.height)];
        object.insert(
            "pattern".to_owned(),
            json!({ "width": pattern.width, "height": pattern.height, "rows": rows }),
        );
    }
    object.extend(brushes_to_json(&tools.plain));
    if let Some(Value::Object(brush)) = object.get_mut("brush") {
        brush.insert("color".to_owned(), color_text(tools.color).into());
        brush.insert("subColor".to_owned(), color_text(tools.sub_color).into());
    }
    value
}

pub(super) fn parse_history(value: &Value) -> ColorHistory {
    let Some(names) = value.as_array() else {
        tracing::warn!("the colour history is not a list");
        return ColorHistory::default();
    };
    ColorHistory::from_colors(names.iter().filter_map(|name| {
        let color = name.as_str().and_then(parse_color);
        if color.is_none() {
            tracing::warn!(%name, "a colour in the history is not #rrggbbaa");
        }
        color
    }))
}

pub(super) fn history_to_json(history: &ColorHistory) -> Value {
    history
        .colors()
        .iter()
        .map(|color| Value::from(color_text(*color)))
        .collect()
}

/// The saved gradients `value` lists; one without a name or whose stops
/// make no gradient is left out.
pub(super) fn parse_gradients(value: &Value) -> Vec<SavedGradient> {
    let Some(list) = value.as_array() else {
        tracing::warn!("the saved gradients are not a list");
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let name = entry
                .get("name")
                .and_then(Value::as_str)
                .map(|name| {
                    name.trim()
                        .chars()
                        .take(SavedGradient::NAME_CHARS)
                        .collect::<String>()
                })
                .filter(|name| !name.is_empty());
            let gradient = entry.get("stops").and_then(read_stops);
            let saved = name
                .zip(gradient)
                .map(|(name, gradient)| SavedGradient { name, gradient });
            if saved.is_none() {
                tracing::warn!(%entry, "a saved gradient is left out");
            }
            saved
        })
        .collect()
}

pub(super) fn gradients_to_json(gradients: &[SavedGradient]) -> Value {
    gradients
        .iter()
        .map(|saved| json!({ "name": saved.name, "stops": stops_to_json(&saved.gradient) }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brush_limits_from_old_settings_allow_committing_strokes() {
        use ugu_session::{InputPoint, Session};
        for (wobble, scatter) in [(3.0_f32, 0.0_f32), (0.0, 3.0)] {
            let tools = parse(&json!({
                "brush": {"preset":"dust-spray"},
                "presets": {"dust-spray": {"wobbleScale":wobble, "scatter":scatter}}
            }));
            let b = tools.plain.pen.preset.brush;
            let mut session = Session::new(ugu_core::document::Document::new([64, 64]), true);
            let point = |x| InputPoint {
                position: [x, 20.],
                pressure: None,
                time: x,
            };
            session.begin_stroke(&tools, point(12.)).unwrap();
            session.end_stroke(point(40.)).unwrap();
            assert_eq!(session.document().store.strokes.len(), 1);
            assert_eq!(
                (b.wobble_scale, b.scatter),
                (wobble.min(2.), scatter.min(2.))
            );
        }
    }

    #[test]
    fn brush_spray_details_survive_settings_for_current_and_remembered_presets() {
        let mut tools = Tools::default();
        tools.choose_preset(false, Tool::Pen, *brush::find("dust-spray").unwrap());
        let b = &mut tools.plain.pen.preset.brush;
        b.scatter = 0.4;
        b.particle_size = 0.2;
        b.density = 2.8;
        b.size_jitter = 0.3;
        b.animated_jitter = true;
        let expected = *b;
        assert_eq!(parse(&to_json(&tools)).plain.pen.preset.brush, expected);
        tools.choose_preset(false, Tool::Pen, brush::BRUSHES[0]);
        let mut restored = parse(&to_json(&tools));
        restored.choose_preset(false, Tool::Pen, *brush::find("dust-spray").unwrap());
        assert_eq!(restored.plain.pen.preset.brush, expected);
    }

    #[test]
    fn brush_shortcuts_remember_both_families_and_infer_old_settings() {
        let mut tools = Tools::default();
        let pen = *brush::find("highlighter").unwrap();
        let airbrush = *brush::find("hard-airbrush").unwrap();
        let spray = *brush::find("dust-spray").unwrap();
        tools.choose_preset(false, Tool::Pen, pen);
        tools.choose_preset(false, Tool::Pen, airbrush);
        tools.plain.pen.width = 87.;
        tools.choose_preset(false, Tool::Pen, spray);
        let mut restored = parse(&to_json(&tools));
        restored.recall_airbrush();
        assert_eq!(restored.plain.pen.preset, airbrush);
        assert_eq!(restored.plain.pen.width, 87.);
        restored.recall_preset(false, true);
        assert_eq!(restored.plain.pen.preset, pen);
        restored.recall_preset(false, false);
        assert_eq!(restored.plain.pen.preset, spray);
        let old = parse(&json!({"brush":{"preset":"dust-spray"}}));
        assert_eq!(old.last_brush_preset, spray.id);
        assert_eq!(
            old.last_airbrush_preset,
            Tools::default().last_airbrush_preset
        );
        let old = parse(&json!({"lastPresets":["highlighter", "hard-airbrush"]}));
        assert_eq!(old.last_airbrush_preset, airbrush.id);
        let invalid = parse(&json!({"lastAirbrush": "dust-spray"}));
        assert_eq!(
            invalid.last_airbrush_preset,
            Tools::default().last_airbrush_preset
        );
    }

    #[test]
    fn deleting_a_custom_brush_keeps_the_last_airbrush_across_restarts() {
        let mut tools = Tools::default();
        let airbrush = *brush::find("hard-airbrush").unwrap();
        tools.choose_preset(false, Tool::Pen, airbrush);
        tools.plain.pen.width = 73.;
        let asset = ugu_io::import::from_rgba([1, 1], vec![255; 4], [1, 1]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(1, "Leaf".to_owned(), asset);
        let preset = mine.preset;
        tools.mine.push(mine);
        tools.choose_preset(false, Tool::Pen, preset);
        tools.delete_mine(preset.id);

        let mut restored = parse(&to_json(&tools));
        assert_eq!(restored.last_brush_preset, tools.last_brush_preset);
        restored.recall_airbrush();
        assert_eq!(restored.plain.pen.preset.id, airbrush.id);
        assert_eq!(restored.plain.pen.width, 73.);
    }

    fn changed() -> Tools {
        let mut tools = Tools {
            tool: Tool::Wand,
            selection_shape: ShapeKind::Ellipse,
            lasso_paints: true,
            shape: ShapeSettings {
                shape: Shape::Moon,
                sides: 7,
                points: 9,
                inner: 30,
                paint: ShapePaint::Both,
            },
            uses_pressure: false,
            stabilize_by_speed: true,
            transform_sampling: Sampling::Nearest,
            ..Tools::default()
        };
        tools.color = Rgba8([10, 20, 30, 40]);
        tools.plain.pen = ToolSettings {
            preset: brush::BRUSHES[4],
            width: 33.5,
            stabilizer: 0.4,
            opacity: 0.45,
            fade: 120.0,
            antialias: true,
        };
        tools.plain.eraser = ToolSettings {
            preset: brush::ERASERS[2],
            width: 80.0,
            stabilizer: 0.0,
            opacity: brush::ERASERS[2].brush.opacity,
            fade: 0.0,
            // Not the preset's own.
            antialias: !brush::ERASERS[2].brush.antialias,
        };
        tools.plain.remembered.insert(
            brush::BRUSHES[0].id,
            Kept {
                width: 12.0,
                stabilizer: 0.25,
                opacity: 0.7,
                fade: 300.0,
                brush: brush::BRUSHES[0].brush,
            },
        );
        tools.plain.remembered.insert(
            brush::ERASERS[0].id,
            Kept {
                width: 40.0,
                stabilizer: 0.5,
                opacity: 1.0,
                fade: 0.0,
                brush: brush::ERASERS[0].brush,
            },
        );
        tools.pixel.pen.width = 3.0;
        tools.pixel.eraser.stabilizer = 0.2;
        tools.fill.reads = Reads::Visible;
        tools.fill.by_colour = true;
        tools.fill.tolerance = 7;
        tools.fill.antialias = false;
        tools.fill.gap = 7;
        tools.gradient = ugu_session::GradientSettings {
            gradient: ugu_core::filter::Gradient {
                stops: vec![
                    ugu_core::filter::Stop {
                        at: 0,
                        color: Rgba8([10, 20, 30, 0]),
                    },
                    ugu_core::filter::Stop {
                        at: 40_000,
                        color: Rgba8([200, 100, 50, 255]),
                    },
                    ugu_core::filter::Stop {
                        at: ugu_core::filter::UNIT,
                        color: Rgba8([1, 2, 3, 4]),
                    },
                ],
            },
            shape: ugu_core::gradient::Shape::Radial,
            quantize: ugu_core::filter::Quantize::PerSegment(5),
            spread: ugu_core::gradient::Spread::Atkinson,
        };
        tools.pattern = Some(ugu_core::pattern::PATTERNS[13].pattern);
        tools.text = TextSettings {
            family: Some("Malgun Gothic".to_owned()),
            size: 120.0,
            filled: true,
        };
        tools.move_auto_select = false;
        tools
    }

    #[test]
    fn tools_are_read_back_as_written() {
        let tools = changed();
        assert_eq!(parse(&to_json(&tools)), tools);
        assert_eq!(parse(&to_json(&Tools::default())), Tools::default());
        assert_eq!(parse(&Value::Null), Tools::default());
    }

    #[test]
    fn file_fonts_are_local_to_the_window_but_text_options_survive() {
        let mut tools = changed();
        tools.text.family = Some("[OTF] Demo".into());
        let saved = to_json(&tools);
        tools.text.family = None;
        assert_eq!(parse(&saved), tools);
    }

    #[test]
    fn every_tool_is_written_and_read_back() {
        let every = [
            Tool::Pen,
            Tool::Blend,
            Tool::Eraser,
            Tool::Select,
            Tool::Wand,
            Tool::Fill,
            Tool::Gradient,
            Tool::Text,
            Tool::Eyedropper,
            Tool::Shape,
            Tool::Move,
            Tool::Symmetry,
        ];
        for tool in every {
            // A new tool does not build here until it is listed above.
            match tool {
                Tool::Pen
                | Tool::Blend
                | Tool::Eraser
                | Tool::Select
                | Tool::Wand
                | Tool::Fill
                | Tool::Gradient
                | Tool::Text
                | Tool::Eyedropper
                | Tool::Shape
                | Tool::Move
                | Tool::Symmetry => {}
            }
            let tools = Tools {
                tool,
                ..Tools::default()
            };
            assert_eq!(parse(&to_json(&tools)).tool, tool);
        }
    }

    #[test]
    fn out_of_range_values_are_brought_in_and_unknown_ones_left_alone() {
        let tools = parse(&json!({
            "tool": "laser",
            "brush": { "preset": "no-such-brush", "color": "red", "antialias": 1 },
            "eraser": { "preset": brush::BRUSHES[1].id.key() },
            "presets": {
                "ink-pen": { "width": 9000, "stabilizer": -2 },
                "nothing": { "width": 5 },
            },
            "selection": { "shape": 3, "sampling": "nearest" },
            "fill": { "tolerance": 400, "reads": "marked", "gap": 400 },
            "gradient": {
                "shape": "spiral",
                "stops": [{ "at": 9, "color": "#000000ff" }],
                "quantize": { "overall": 900 },
                "dither": "atkinson",
            },
            "tablet": { "pressure": "off" },
            "text": { "size": 2, "family": "" },
        }));
        assert_eq!(tools.tool, Tool::Pen);
        assert_eq!(tools.plain.pen.preset.id, brush::BRUSHES[0].id);
        assert_eq!(tools.plain.pen.width, *STROKE_WIDTH.end());
        assert_eq!(tools.plain.pen.stabilizer, 0.0);
        assert_eq!(tools.color, Tools::default().color);
        assert!(!tools.plain.pen.antialias);
        // A brush is no eraser.
        assert_eq!(tools.plain.eraser.preset.id, brush::ERASERS[0].id);
        // "ink-pen" is in use, "nothing" no preset.
        assert!(tools.plain.remembered.is_empty());
        assert_eq!(tools.transform_sampling, Sampling::Nearest);
        assert!(tools.uses_pressure);
        assert!(!tools.stabilize_by_speed);
        assert_eq!(tools.fill.tolerance, 255);
        assert_eq!(tools.fill.reads, Reads::Marked);
        assert_eq!(tools.fill.gap, FillSettings::WIDEST_GAP);
        // One stop is no gradient; the rest is kept as read.
        let gradient = &tools.gradient;
        assert_eq!(gradient.gradient, Tools::default().gradient.gradient);
        assert_eq!(gradient.shape, ugu_core::gradient::Shape::Linear);
        assert_eq!(gradient.quantize, ugu_core::filter::Quantize::Overall(64));
        assert_eq!(gradient.spread, ugu_core::gradient::Spread::Atkinson);
        assert_eq!(tools.text.size, *TextSettings::SIZE.start());
        assert_eq!(tools.text.family, None);
    }

    #[test]
    fn a_pattern_that_is_not_one_is_left_as_it_was() {
        let kept = changed();
        for bad in [
            json!({ "width": 2, "height": 2, "rows": [32, 0] }),
            json!({ "width": 9, "height": 1, "rows": [255] }),
            json!({ "width": 2, "height": 2, "rows": [128] }),
            json!({ "width": 2, "height": 1, "rows": [300] }),
            json!("checker-50"),
        ] {
            let tools = read(&json!({ "pattern": bad }), kept.clone());
            assert_eq!(tools.pattern, kept.pattern, "{bad}");
        }
        let tools = read(
            &json!({ "pattern": { "width": 3, "height": 1, "rows": [160] } }),
            Tools::default(),
        );
        assert_eq!(
            tools.pattern,
            Some(Pattern::new(3, 1, [160, 0, 0, 0, 0, 0, 0, 0]))
        );
    }

    #[test]
    fn what_is_missing_stays_as_it_was() {
        let kept = changed();
        assert_eq!(read(&json!({}), kept.clone()), kept);
        let tools = read(
            &json!({
                "brush": { "preset": brush::BRUSHES[1].id.key() },
                "fill": { "tolerance": 9 },
            }),
            kept.clone(),
        );
        assert_eq!(tools.plain.pen.preset.id, brush::BRUSHES[1].id);
        assert_eq!(tools.color, kept.color);
        assert_eq!(tools.fill.tolerance, 9);
        assert_eq!(tools.fill.reads, kept.fill.reads);
        assert_eq!(tools.fill.gap, kept.fill.gap);
        assert_eq!(tools.text, kept.text);
        // The brush left keeps its width for when it is chosen again.
        assert_eq!(
            tools.plain.remembered.get(&kept.plain.pen.preset.id),
            Some(&Kept::from(&kept.plain.pen))
        );
        assert!(!tools.plain.remembered.contains_key(&brush::BRUSHES[1].id));
        assert_eq!(tools.pixel, kept.pixel);
    }

    #[test]
    fn pixel_mode_keeps_pixel_presets_alone() {
        let tools = parse(&json!({
            "pixel": {
                "brush": { "preset": brush::BRUSHES[1].id.key() },
                "presets": { (brush::BRUSHES[1].id.key()): { "width": 30 } },
            },
        }));
        assert_eq!(tools.pixel, Brushes::pixel());
    }

    #[test]
    fn settings_from_before_the_pixel_brushes_put_the_replaced_ones_back() {
        let pencil = brush::find("pixel-pencil").unwrap();
        let eraser = brush::find("pixel-eraser").unwrap();
        let tools = parse(&json!({
            "brush": { "preset": pencil.id.key(), "color": "#102030ff" },
            "eraser": { "preset": eraser.id.key() },
            "presets": {
                (pencil.id.key()): { "width": 2, "stabilizer": 0 },
                (brush::BRUSHES[3].id.key()): { "width": 17, "stabilizer": 0.5 },
            },
            "fill": { "antialias": false },
            "beforePixel": {
                "brush": brush::BRUSHES[3].id.key(),
                "eraser": brush::ERASERS[1].id.key(),
                "fillAntialias": true,
            },
        }));
        assert_eq!(tools.plain.pen.preset.id, brush::BRUSHES[3].id);
        assert_eq!(
            (tools.plain.pen.width, tools.plain.pen.stabilizer),
            (17.0, 0.5)
        );
        assert_eq!(tools.plain.eraser.preset.id, brush::ERASERS[1].id);
        assert_eq!(tools.pixel.pen.preset.id, pencil.id);
        assert_eq!(tools.pixel.pen.width, 2.0);
        assert_eq!(tools.pixel.eraser.preset.id, eraser.id);
        assert!(tools.fill.antialias);
        assert_eq!(tools.color, Rgba8([0x10, 0x20, 0x30, 0xff]));
        assert!(!tools.plain.remembered.contains_key(&pencil.id));
        // Written again, the old key is gone and nothing changes.
        let written = to_json(&tools);
        assert_eq!(written.get("beforePixel"), None);
        assert_eq!(parse(&written), tools);
    }

    #[test]
    fn the_history_keeps_order_drops_repeats_and_bad_names() {
        let history = parse_history(&json!(["#ff000080", "#00ff00ff", "#ff000080", "blue", 3]));
        assert_eq!(
            history.colors(),
            [Rgba8([255, 0, 0, 128]), Rgba8([0, 255, 0, 255])]
        );
        assert_eq!(parse_history(&history_to_json(&history)), history);
        assert_eq!(parse_history(&json!({})), ColorHistory::default());
    }
}
