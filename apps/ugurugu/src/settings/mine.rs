// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The user's own brushes in the settings file, under `myBrushes`, with
//! their tips as PNG files named by their SHA-256 in `brush-tips` beside it
//! (decisions.md section 3). A brush that cannot be read, or whose tip is
//! missing or not what its name says, is left out and logged.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use ugu_core::brush::{Category, Preset, PresetId};
use ugu_core::ops::AssetId;
use ugu_core::store::{self, Asset, TipShape};
use ugu_io::format::{hex, parse_hex};
use ugu_session::MyBrush;

use crate::canvas::brush_tip::TIP_EDGE;

pub const KEY: &str = "myBrushes";

/// The folder of tips for the settings at `settings`.
pub fn tip_folder(settings: &Path) -> PathBuf {
    settings.with_file_name("brush-tips")
}

fn tip_file(folder: &Path, id: &AssetId) -> PathBuf {
    folder.join(format!("{}.png", hex(&id.0)))
}

/// The brushes `value` lists, their tips read by `tips` from their files'
/// names.
pub fn parse(value: &Value, tips: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<MyBrush> {
    let Some(list) = value.as_array() else {
        tracing::warn!("my brushes in the settings are not a list");
        return Vec::new();
    };
    let mut mine: Vec<MyBrush> = Vec::new();
    for entry in list {
        match one(entry, tips) {
            Some(brush) if mine.iter().all(|kept| kept.preset.id != brush.preset.id) => {
                mine.push(brush);
            }
            _ => tracing::warn!(%entry, "a brush of mine in the settings is left out"),
        }
    }
    mine
}

fn one(entry: &Value, tips: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<MyBrush> {
    let object = entry.as_object()?;
    let id = PresetId::parse(object.get("id")?.as_str()?)
        .filter(|id| matches!(id, PresetId::Mine(_)))?;
    // As long as a name typed for it can be.
    let name = object
        .get("name")?
        .as_str()?
        .chars()
        .take(ugu_core::document::limits::LAYER_NAME_CHARS)
        .collect();
    let tip_name = object.get("tip")?.as_str()?;
    let tip = AssetId(parse_hex::<32>(tip_name)?);
    let png = tips(&format!("{tip_name}.png"))?;
    if ugu_io::import::asset_id(&png) != tip {
        return None;
    }
    let size = object.get("tipSize")?.as_array()?;
    let edge = |at: usize| u32::try_from(size.get(at)?.as_u64()?).ok();
    let size = [edge(0)?, edge(1)?];
    if size.iter().any(|&edge| edge == 0 || edge > TIP_EDGE) {
        return None;
    }
    let image = Asset {
        size,
        png: png.into(),
    };
    ugu_render::image::decode(&image).ok()?;
    let number = |key: &str| object.get(key)?.as_f64().map(|value| value as f32);
    let flag = |key: &str| object.get(key)?.as_bool();
    let mut brush = crate::canvas::brush_tip::brush_of(0, String::new(), (tip, image.clone()))
        .preset
        .brush;
    brush.tip = TipShape::Image {
        asset: tip,
        angle: number("angle")?,
        follow: flag("follow")?,
    };
    brush.opacity = number("opacity")?;
    brush.flow = number("flow")?;
    brush.spacing = number("spacing")?;
    brush.size_dynamics = number("sizeDynamics")?;
    brush.opacity_dynamics = number("opacityDynamics")?;
    brush.antialias = flag("antialias")?;
    let size_of_brush = number("size")?;
    if !store::brush_in_range(&brush) || !store::limits::STROKE_WIDTH.contains(&size_of_brush) {
        return None;
    }
    Some(MyBrush {
        preset: Preset {
            id,
            category: Category::Mine,
            brush,
            size: size_of_brush,
        },
        name,
        tip: image,
    })
}

pub fn to_json(mine: &[MyBrush]) -> Value {
    Value::Array(
        mine.iter()
            .map(|mine| {
                let brush = &mine.preset.brush;
                let (angle, follow) = match brush.tip {
                    TipShape::Image { angle, follow, .. } => (angle, follow),
                    TipShape::Round | TipShape::Square => (0.0, false),
                };
                json!({
                    "id": mine.preset.id.key(),
                    "name": mine.name,
                    "tip": brush.tip_image().map(|id| hex(&id.0)),
                    "tipSize": mine.tip.size,
                    "size": mine.preset.size,
                    "angle": angle,
                    "follow": follow,
                    "opacity": brush.opacity,
                    "flow": brush.flow,
                    "spacing": brush.spacing,
                    "sizeDynamics": brush.size_dynamics,
                    "opacityDynamics": brush.opacity_dynamics,
                    "antialias": brush.antialias,
                })
            })
            .collect(),
    )
}

/// Writes the tips of `mine` into `folder`, and removes those the brushes
/// in `base`, the settings as last written, named and `written`, the
/// settings as they are being written, no longer name. A tip no brush here
/// ever named stays: an unreadable settings file kept beside, another
/// settings file in the same folder or another window may name it. Called
/// with the settings locked, so another window's tips are named in
/// `written` by then.
pub fn sync_tips(
    folder: &Path,
    base: &Map<String, Value>,
    written: &Map<String, Value>,
    mine: &[MyBrush],
) -> std::io::Result<()> {
    for brush in mine {
        let Some(id) = brush.preset.brush.tip_image() else {
            continue;
        };
        let path = tip_file(folder, &id);
        let png = &brush.tip.png;
        // A file named by the tip's hash with its length is taken as that
        // tip; one cut short by a crash is written again.
        let written = std::fs::metadata(&path).is_ok_and(|file| file.len() == png.len() as u64);
        if !written {
            std::fs::create_dir_all(folder)?;
            ugu_io::save::replace_with(&path, &ugu_platform::file::replace_file, |mut file, _| {
                file.write_all(png)?;
                Ok(())
            })
            .map_err(std::io::Error::other)?;
        }
    }
    // A tip left behind only takes space, so it does not keep the settings
    // from being written.
    let kept = named(written);
    for name in named(base) {
        if !kept.contains(&name) {
            match std::fs::remove_file(folder.join(&name)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(%error, name, "a deleted brush's tip was not removed");
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// The tip files the brushes in `settings` name.
fn named(settings: &Map<String, Value>) -> Vec<String> {
    settings
        .get(KEY)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("tip")?.as_str())
        .filter(|tip| parse_hex::<32>(tip).is_some())
        .map(|tip| format!("{tip}.png"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brush(number: u32) -> MyBrush {
        let asset = ugu_io::import::from_rgba(
            [3, 2],
            [[0, 0, 0, 255], [0, 0, 0, 10], [0, 0, 0, 0]]
                .concat()
                .repeat(2),
            [TIP_EDGE; 2],
        )
        .unwrap();
        let mut mine = crate::canvas::brush_tip::brush_of(number, format!("Brush {number}"), asset);
        mine.preset.brush.tip = TipShape::Image {
            asset: mine.preset.brush.tip_image().unwrap(),
            angle: 45.5,
            follow: true,
        };
        mine
    }

    #[test]
    fn brushes_read_back_with_their_tips_and_bad_ones_are_left_out() {
        let mine = vec![brush(1), brush(4)];
        let png = mine[0].tip.png.to_vec();
        let file = format!("{}.png", hex(&mine[0].preset.brush.tip_image().unwrap().0));
        let tips = |name: &str| (name == file).then(|| png.clone());
        let mut value = to_json(&mine);
        assert_eq!(parse(&value, &tips), mine);
        // A tip that is not what its name says, a second brush with the
        // same id and a built-in id are left out.
        let list = value.as_array_mut().unwrap();
        list.push(list[0].clone());
        let mut builtin = list[0].clone();
        builtin["id"] = "ink-pen".into();
        list.push(builtin);
        assert_eq!(parse(&value, &tips), mine);
        let other = |_: &str| Some(vec![1, 2, 3]);
        assert!(parse(&value, &other).is_empty());
    }

    #[test]
    fn a_tip_size_past_32_bits_or_a_long_name_is_not_cut_to_fit() {
        let mine = vec![brush(1)];
        let png = mine[0].tip.png.to_vec();
        let tips = |_: &str| Some(png.clone());
        let mut value = to_json(&mine);
        value[0]["tipSize"] = json!([(1u64 << 32) + 3, 2]);
        assert!(parse(&value, &tips).is_empty());
        let mut value = to_json(&mine);
        let limit = ugu_core::document::limits::LAYER_NAME_CHARS;
        value[0]["name"] = "a".repeat(limit + 5).into();
        assert_eq!(parse(&value, &tips)[0].name, "a".repeat(limit));
    }

    #[test]
    fn the_tip_folder_loses_only_the_tips_of_brushes_deleted() {
        let folder = std::env::temp_dir().join(format!("ugu-tips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mine = vec![brush(1)];
        let mut written = Map::new();
        written.insert(KEY.to_owned(), to_json(&mine));
        let other = folder.join(format!("{}.png", "ab".repeat(32)));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&other, b"old").unwrap();
        sync_tips(&folder, &Map::new(), &written, &mine).unwrap();
        let file = tip_file(&folder, &mine[0].preset.brush.tip_image().unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), mine[0].tip.png.to_vec());
        assert!(other.exists());
        sync_tips(&folder, &written, &Map::new(), &[]).unwrap();
        assert!(!file.exists());
        assert!(other.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_cut_short_tip_is_written_again() {
        let folder = std::env::temp_dir().join(format!("ugu-tips-short-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mine = vec![brush(1)];
        let file = tip_file(&folder, &mine[0].preset.brush.tip_image().unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(&file, &mine[0].tip.png[..8]).unwrap();
        sync_tips(&folder, &Map::new(), &Map::new(), &mine).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), mine[0].tip.png.to_vec());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_tip_that_cannot_be_removed_does_not_stop_the_settings() {
        let folder = std::env::temp_dir().join(format!("ugu-tips-stuck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let mine = vec![brush(1)];
        let mut base = Map::new();
        base.insert(KEY.to_owned(), to_json(&mine));
        // A folder where the tip was: removing it as a file fails.
        let stuck = tip_file(&folder, &mine[0].preset.brush.tip_image().unwrap());
        std::fs::create_dir_all(&stuck).unwrap();
        sync_tips(&folder, &base, &Map::new(), &[]).unwrap();
        assert!(stuck.exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
