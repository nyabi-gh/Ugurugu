// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Tool preset files: the tools as the settings keep them and the document's
//! wobble, as 2.2.13's `.wwpreset` held its drawing tools and motion. Reading
//! one takes what it holds over the tools and wobble in use; what it does not
//! know is left alone and what is out of range is brought into it, as in the
//! settings file.

use std::io::Read;
use std::path::Path;

use serde_json::{Map, Value, json};
use ugu_core::document::limits;
use ugu_core::ops::{MotionStyle, Wobble};
use ugu_session::Tools;

use super::tools;

const FORMAT: &str = "ugurugu.tools";
const VERSION: u64 = 1;
pub const EXTENSION: &str = "ugurugu-tools";
/// As 2.2.13's.
const LARGEST: u64 = 1024 * 1024;

const STYLES: [(MotionStyle, &str); 3] = [
    (MotionStyle::Classic, "classic"),
    (MotionStyle::Smooth, "smooth"),
    (MotionStyle::Stepped, "stepped"),
];

#[derive(Debug, PartialEq, Eq)]
pub enum PresetError {
    Unreadable(String),
    TooLarge,
    /// Not JSON, or not a preset of a version this reads.
    NotPreset,
}

/// The file at `path`, if it is no larger than a preset can be.
pub fn load(path: &Path) -> Result<Vec<u8>, PresetError> {
    let unreadable = |error: std::io::Error| PresetError::Unreadable(error.to_string());
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(unreadable)?
        .take(LARGEST + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    if bytes.len() as u64 > LARGEST {
        return Err(PresetError::TooLarge);
    }
    Ok(bytes)
}

pub fn write(tools: &Tools, wobble: Wobble) -> Vec<u8> {
    let motion = wobble.motion;
    let style = STYLES
        .iter()
        .find(|(style, _)| *style == motion.style)
        .map(|(_, name)| *name)
        .expect("every style is named");
    // Pen pressure is the user's, not the tools', as 2.2.13 left it out.
    let mut tools = tools::to_json(tools);
    if let Some(tools) = tools.as_object_mut() {
        tools.remove("tablet");
    }
    // The user's own brushes stay in their settings (decisions.md
    // section 3): their ids would name other brushes, or none, elsewhere.
    tools::leave_out_mine(&mut tools);
    let preset = json!({
        "format": FORMAT,
        "version": VERSION,
        "tools": tools,
        "motion": {
            "image": wobble.image.map(ugu_io::format::ImageMotionDto::from),
            "amount": wobble.amount,
            "style": style,
            "poses": motion.poses,
            "classicPoses": motion.classic_poses,
            "detail": motion.detail,
            "linked": motion.linked,
            "randomness": motion.randomness,
            "broken": motion.broken,
            "breakAmount": motion.break_amount,
            "breakRange": motion.break_range,
        },
    });
    serde_json::to_vec_pretty(&preset).expect("JSON values are written")
}

/// `tools` and `wobble` with what the preset in `bytes` holds taken over
/// them.
pub fn read(bytes: &[u8], tools: Tools, wobble: Wobble) -> Result<(Tools, Wobble), PresetError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| PresetError::NotPreset)?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT)
        || value.get("version").and_then(Value::as_u64) != Some(VERSION)
    {
        return Err(PresetError::NotPreset);
    }
    let tools = match value.get("tools") {
        Some(found) => {
            // As `write` leaves them out: a preset written by hand or by
            // another program may still name them.
            let mut found = found.clone();
            tools::leave_out_mine(&mut found);
            let uses_pressure = tools.uses_pressure;
            let pressure_curve = tools.pressure_curve;
            let stabilize_by_speed = tools.stabilize_by_speed;
            let read = tools::read(&found, tools);
            Tools {
                uses_pressure,
                pressure_curve,
                stabilize_by_speed,
                // `write` names a pattern only when there is one, and 3.7
                // wrote none: a preset that names none paints without one.
                pattern: found.as_object().map_or(read.pattern, |object| {
                    object.get("pattern").and(read.pattern)
                }),
                ..read
            }
        }
        None => tools,
    };
    let wobble = match value.get("motion") {
        Some(Value::Object(motion)) => read_wobble(motion, wobble),
        Some(_) => {
            tracing::warn!("the preset motion is not an object");
            wobble
        }
        None => wobble,
    };
    Ok((tools, wobble))
}

fn read_wobble(object: &Map<String, Value>, mut wobble: Wobble) -> Wobble {
    let share = 0.0..=1.0;
    let number = |key: &str, range: std::ops::RangeInclusive<f32>| -> Option<f32> {
        let value = object.get(key)?;
        let Some(number) = value.as_f64().map(|number| number as f32) else {
            tracing::warn!(key, %value, "a preset motion value is not a number");
            return None;
        };
        let kept = number.clamp(*range.start(), *range.end());
        if kept != number {
            tracing::warn!(key, number, kept, "a preset motion value was out of range");
        }
        Some(kept)
    };
    let whole = |key: &str, range: std::ops::RangeInclusive<u32>| {
        number(key, *range.start() as f32..=*range.end() as f32).map(|number| number.round() as u32)
    };
    if let Some(value) = object.get("image") {
        match serde_json::from_value::<Option<ugu_io::format::ImageMotionDto>>(value.clone()) {
            Ok(image) => wobble.image = image.map(Into::into),
            Err(error) => tracing::warn!(%error, "invalid image motion"),
        }
    }
    let motion = &mut wobble.motion;
    if let Some(amount) = number("amount", limits::WOBBLE_AMOUNT) {
        wobble.amount = amount;
    }
    if let Some(style) = object.get("style") {
        match STYLES
            .iter()
            .find(|(_, name)| style.as_str() == Some(*name))
        {
            Some((found, _)) => {
                motion.style = *found;
                // Presets written before image motion describe stroke motion.
                if !object.contains_key("image") {
                    wobble.image = None;
                }
            }
            None => tracing::warn!(%style, "unknown motion style in the preset"),
        }
    }
    match object.get("classicPoses") {
        Some(Value::Null) => motion.classic_poses = None,
        None if object.get("style").and_then(Value::as_str) == Some("classic") => {
            motion.classic_poses = None
        }
        Some(_) => {
            if let Some(count) = whole("classicPoses", limits::CLASSIC_POSES) {
                motion.classic_poses = Some(count);
            }
        }
        None => {}
    }
    if let Some(poses) = whole("poses", limits::MOTION_POSES) {
        motion.poses = poses;
    }
    if let Some(detail) = whole("detail", limits::MOTION_DETAIL) {
        motion.detail = detail;
    }
    if let Some(linked) = number("linked", share.clone()) {
        motion.linked = linked;
    }
    if let Some(randomness) = number("randomness", share.clone()) {
        motion.randomness = randomness;
    }
    match object.get("broken") {
        None => {}
        Some(Value::Bool(broken)) => motion.broken = *broken,
        Some(value) => tracing::warn!(%value, "the preset's broken line is not true or false"),
    }
    if let Some(amount) = number("breakAmount", share) {
        motion.break_amount = amount;
    }
    if let Some(range) = number("breakRange", limits::BREAK_RANGE) {
        motion.break_range = range;
    }
    wobble
}

#[cfg(test)]
mod tests {
    use super::*;
    use ugu_core::brush;
    use ugu_core::ops::{Motion, Rgba8};
    use ugu_session::{Tool, ToolSettings};

    fn tools() -> Tools {
        let mut tools = Tools {
            tool: Tool::Fill,
            ..Tools::default()
        };
        tools.color = Rgba8([0, 0, 255, 255]);
        tools.plain.pen = ToolSettings {
            preset: brush::BRUSHES[3],
            width: 21.0,
            stabilizer: 0.3,
            opacity: 0.6,
            fade: 0.0,
            antialias: true,
        };
        tools.fill.tolerance = 12;
        tools
    }

    fn wobble() -> Wobble {
        Wobble {
            image: Some(ugu_core::ops::ImageMotion {
                style: ugu_core::ops::ImageStyle::Wave,
                include_strokes: true,
                pin_edges: false,
            }),
            amount: 4.5,
            motion: Motion {
                style: MotionStyle::Smooth,
                poses: 6,
                classic_poses: Some(4),
                detail: 18,
                linked: 0.25,
                randomness: 0.5,
                broken: true,
                break_amount: 0.6,
                break_range: 40.0,
            },
        }
    }

    #[test]
    fn a_preset_is_read_back_as_written() {
        let (tools, wobble) = (tools(), wobble());
        let bytes = write(&tools, wobble);
        assert_eq!(
            read(&bytes, Tools::default(), Wobble::classic(1.0)),
            Ok((tools, wobble))
        );
    }

    #[test]
    fn image_wobble_is_reset_by_legacy_motion_but_kept_by_partial_edits() {
        let mut preset: Value = serde_json::from_slice(&write(&tools(), wobble())).unwrap();
        let motion = preset["motion"].as_object_mut().unwrap();
        motion.remove("image");
        assert!(read_wobble(motion, wobble()).image.is_none());
        assert_eq!(
            read_wobble(json!({"amount":2}).as_object().unwrap(), wobble()).image,
            wobble().image
        );
    }

    #[test]
    fn old_classic_presets_restore_per_frame_motion() {
        let preset = json!({"style": "classic", "poses": 8});
        let restored = read_wobble(preset.as_object().unwrap(), wobble());
        assert_eq!(restored.motion.classic_poses, None);
        assert_eq!(restored.motion.poses, 8);
    }

    #[test]
    fn a_preset_without_a_pattern_takes_the_pattern_away() {
        let plain = Tools::default();
        let bytes = write(&plain, wobble());
        let halftone = Tools {
            pattern: Some(ugu_core::pattern::PATTERNS[13].pattern),
            ..Tools::default()
        };
        let (read_back, _) = read(&bytes, halftone.clone(), Wobble::classic(1.0)).unwrap();
        assert_eq!(read_back.pattern, None);
        // Tools that are not an object are left as they were, as in the
        // settings file.
        let broken = json!({ "format": FORMAT, "version": VERSION, "tools": "oops" });
        let bytes = serde_json::to_vec(&broken).unwrap();
        let (kept, _) = read(&bytes, halftone.clone(), Wobble::classic(1.0)).unwrap();
        assert_eq!(kept.pattern, halftone.pattern);
    }

    #[test]
    fn brush_preset_transfer_keeps_spray_details_and_both_shortcuts() {
        let mut tools = Tools::default();
        let pen = *brush::find("g-pen").unwrap();
        tools.choose_preset(false, Tool::Pen, *brush::find("dust-spray").unwrap());
        tools.plain.pen.preset.brush.density = 3.5;
        tools.plain.pen.preset.brush.animated_jitter = true;
        let spray = tools.plain.pen.preset;
        tools.choose_preset(false, Tool::Pen, pen);
        let (mut restored, _) = read(&write(&tools, wobble()), Tools::default(), wobble()).unwrap();
        restored.recall_preset(false, false);
        assert_eq!(restored.plain.pen.preset, spray);
        restored.recall_preset(false, true);
        assert_eq!(restored.plain.pen.preset, pen);
    }

    #[test]
    fn a_brush_of_the_user_s_is_not_in_a_preset() {
        let asset = ugu_io::import::from_rgba([1, 1], vec![0, 0, 0, 255], [8, 8]).unwrap();
        let mine = crate::canvas::brush_tip::brush_of(2, "Mine".to_owned(), asset);
        let mut tools = tools();
        tools.mine.push(mine.clone());
        tools.choose_preset(false, ugu_session::Tool::Pen, mine.preset);
        tools.plain.pen.width = 77.0;
        let written = String::from_utf8(write(&tools, wobble())).unwrap();
        assert!(!written.contains("mine-"), "{written}");
        // The reader's own brush 2, another one, stays out of it.
        let mut reader = Tools::default();
        let mut other = mine.clone();
        other.name = "Other".to_owned();
        reader.mine.push(other);
        let (read, _) = read(written.as_bytes(), reader.clone(), wobble()).unwrap();
        assert_eq!(read.plain.pen.preset, reader.plain.pen.preset);
        assert_eq!(read.plain.pen.width, reader.plain.pen.width);
        // Nor does one a preset names, written by hand.
        let mut edited: Value = serde_json::from_str(&written).unwrap();
        edited["tools"]["brush"]["preset"] = "mine-2".into();
        edited["tools"]["lastPresets"] = json!(["mine-2"]);
        edited["tools"]["presets"]["mine-2"] = json!({ "width": 77.0 });
        let (read, _) =
            super::read(edited.to_string().as_bytes(), reader.clone(), wobble()).unwrap();
        assert_eq!(read.plain.pen.preset, reader.plain.pen.preset);
        assert_eq!(read.plain.pen.width, reader.plain.pen.width);
        assert!(!read.plain.remembered.contains_key(&mine.preset.id));
        assert_eq!(read.last_brush_preset, reader.last_brush_preset);
    }

    #[test]
    fn the_colour_history_is_not_in_a_preset() {
        let mut tools = tools();
        tools.colors.record(Rgba8([1, 2, 3, 255]));
        let mine = Tools::default();
        let (read, _) = read(&write(&tools, wobble()), mine.clone(), wobble()).unwrap();
        assert_eq!(read.colors, mine.colors);
    }

    #[test]
    fn pen_pressure_is_not_in_a_preset_and_the_pixel_brushes_are() {
        let mut tools = Tools {
            uses_pressure: false,
            ..tools()
        };
        tools.pixel.pen.width = 5.0;
        let bytes = write(&tools, wobble());
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["tools"].get("tablet"), None);
        let mine = Tools::default();
        let (read, _) = read(&bytes, mine.clone(), wobble()).unwrap();
        assert!(read.uses_pressure);
        assert_eq!(read.pixel, tools.pixel);
        // Nor is it taken from a file that has it.
        let edited = json!({
            "format": FORMAT,
            "version": VERSION,
            "tools": { "tablet": { "pressure": false, "stabilizeBySpeed": true } },
        });
        let (read, _) = super::read(edited.to_string().as_bytes(), mine, wobble()).unwrap();
        assert!(read.uses_pressure);
        assert!(!read.stabilize_by_speed);
    }

    #[test]
    fn what_is_unknown_is_ignored_and_out_of_range_brought_in() {
        let preset = json!({
            "format": FORMAT,
            "version": 1,
            "maker": "someone",
            "tools": { "tool": "laser", "fill": { "tolerance": 900 }, "future": 1 },
            "motion": {
                "amount": 99,
                "style": "bouncy",
                "poses": 0,
                "detail": "many",
                "linked": -1,
                "breakRange": 1000,
                "wiggle": true,
            },
        });
        let (tools, wobble) = read(preset.to_string().as_bytes(), tools(), self::wobble()).unwrap();
        assert_eq!(tools.tool, Tool::Fill);
        assert_eq!(tools.fill.tolerance, 255);
        assert_eq!(tools.plain.pen, self::tools().plain.pen);
        assert_eq!(tools.color, self::tools().color);
        assert_eq!(wobble.amount, *limits::WOBBLE_AMOUNT.end());
        assert_eq!(wobble.motion.style, MotionStyle::Smooth);
        assert_eq!(wobble.motion.poses, 1);
        assert_eq!(wobble.motion.detail, 18);
        assert_eq!(wobble.motion.linked, 0.0);
        assert_eq!(wobble.motion.break_range, *limits::BREAK_RANGE.end());
        assert!(wobble.motion.broken);
    }

    #[test]
    fn other_files_are_not_presets() {
        let read = |bytes: &[u8]| read(bytes, Tools::default(), Wobble::classic(1.0));
        assert_eq!(read(b"not json"), Err(PresetError::NotPreset));
        assert_eq!(read(b"[1, 2]"), Err(PresetError::NotPreset));
        for preset in [
            json!({ "format": "UGURUGU_PRESET", "version": 1 }),
            json!({ "format": FORMAT, "version": 2 }),
            json!({ "format": FORMAT }),
        ] {
            assert_eq!(
                read(preset.to_string().as_bytes()),
                Err(PresetError::NotPreset)
            );
        }
        // Nothing but the header changes nothing.
        let header = json!({ "format": FORMAT, "version": 1 }).to_string();
        assert_eq!(
            read(header.as_bytes()),
            Ok((Tools::default(), Wobble::classic(1.0)))
        );
    }

    #[test]
    fn a_file_larger_than_a_preset_is_not_read() {
        let folder = std::env::temp_dir().join(format!("ugurugu-preset-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(format!("large.{EXTENSION}"));
        std::fs::write(&path, vec![b' '; LARGEST as usize + 1]).unwrap();
        assert_eq!(load(&path), Err(PresetError::TooLarge));
        let bytes = write(&tools(), wobble());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(load(&path), Ok(bytes));
        assert!(matches!(
            load(&folder.join("missing")),
            Err(PresetError::Unreadable(_))
        ));
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn reading_a_preset_preserves_the_user_pressure_curve() {
        let mut current = tools();
        current.pressure_curve = ugu_session::PressureCurve::HARD;
        let bytes = write(&tools(), wobble());
        let (loaded, _) = read(&bytes, current, wobble()).unwrap();
        assert_eq!(loaded.pressure_curve, ugu_session::PressureCurve::HARD);
    }
}
