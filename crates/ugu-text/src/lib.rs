// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The outlines of placed text: Parley lays the lines out with the
//! installed and imported fonts, falling back for characters a font lacks, and Skrifa
//! gives each glyph's contours, flattened to polygons in document pixels.
//! The document keeps only what is drawn from them, so the text looks the
//! same on a PC without the font.

use kurbo::{BezPath, PathEl};
use parley::fontique::{Blob, FontInfoOverride};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, Layout, LayoutContext,
    PositionedLayoutItem, StyleProperty,
};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::raw::{
    TableProvider,
    tables::{
        compute_checksum,
        glyf::{Glyf, Glyph},
        loca::Loca,
    },
};
use skrifa::{FontRef, GlyphId, MetadataProvider};
use ugu_core::text::Outline;

/// How far a flattened contour may stray from the glyph's curves, in
/// document pixels.
const TOLERANCE: f64 = 0.2;

/// Available fonts and scratch space for laying text out.
pub struct Fonts {
    fonts: FontContext,
    imported: Vec<(String, Blob<u8>)>,
    layouts: LayoutContext<()>,
    /// Families tried after the chosen one, for characters it lacks.
    fallback: &'static str,
}

// A stale directory entry can be distinguished from damaged outline data
// when the whole-file checksum still agrees with the corrected directory.
fn prepare_outlines(bytes: &mut [u8]) -> Option<()> {
    let font = FontRef::new(bytes).ok()?;
    font.outline_glyphs().format()?;
    let mut correction = 0u32;
    let mut mismatch = false;
    let mut glyf_start = None;
    let mut loca_start = None;
    for record in font.table_directory().table_records() {
        let tag = record.tag();
        match &tag.to_be_bytes() {
            b"glyf" => glyf_start = Some(record.offset() as usize),
            b"loca" => loca_start = Some(record.offset() as usize),
            b"CFF " | b"CFF2" | b"VARC" => {}
            _ => continue,
        }
        let table = font.table_data(tag)?.as_bytes();
        let start = record.offset() as usize;
        if bytes.get(start..start.checked_add(table.len())?)?.as_ptr() != table.as_ptr() {
            return None;
        }
        let actual = compute_checksum(table);
        if actual != record.checksum() {
            mismatch = true;
            correction = correction.wrapping_add(actual.wrapping_sub(record.checksum()));
        }
    }
    if mismatch {
        const SFNT_SUM: u32 = 0xb1b0_afba;
        let sum = compute_checksum(bytes);
        if sum != SFNT_SUM && sum.wrapping_add(correction) != SFNT_SUM {
            return None;
        }
    }
    if let Some(start) = glyf_start {
        let loca = font.loca(None).ok()?;
        let count = font.maxp().ok()?.num_glyphs();
        let glyf = font.glyf().ok()?;
        let empty = validate_glyphs(&loca, &glyf, count)?;
        if !empty.is_empty() {
            let offsets = (0..=loca.len())
                .map(|i| loca.get_raw(i))
                .collect::<Option<Vec<_>>>()?;
            let short = matches!(loca, Loca::Short(_));
            compact_empty(bytes, start, loca_start?, short, &offsets, &empty)?;
            let repaired = FontRef::new(bytes).ok()?;
            if !validate_glyphs(&repaired.loca(None).ok()?, &repaired.glyf().ok()?, count)?
                .is_empty()
            {
                return None;
            }
        }
    }
    Some(())
}

// Skrifa requires an instruction length even for header-only glyphs and
// interprets trailing alignment bytes as point flags. Use a zero-length
// loca entry for these empty outlines in the in-memory, unhinted font.
fn validate_glyphs(loca: &Loca<'_>, glyf: &Glyf<'_>, count: u16) -> Option<Vec<usize>> {
    if loca.len() != usize::from(count) || !loca.all_offsets_are_ascending() {
        return None;
    }
    let mut empty = Vec::new();
    for id in 0..usize::from(count) {
        let start = loca.get_raw(id)? as usize;
        let end = loca.get_raw(id + 1)? as usize;
        let data = glyf.offset_data().as_bytes().get(start..end)?;
        if data.len() == 10 && data.starts_with(&[0, 0]) {
            empty.push(id);
            continue;
        }
        if let Some(Glyph::Simple(glyph)) = loca.get_glyf(GlyphId::new(id as u32), glyf).ok()?
            && glyph.num_points() == 0
        {
            let used = 12 + usize::from(glyph.instruction_length());
            let padding = data.get(used..)?;
            if !padding.is_empty() {
                if padding.len() > 3 || !end.is_multiple_of(2) || padding.iter().any(|b| *b != 0) {
                    return None;
                }
                empty.push(id);
            }
        }
    }
    Some(empty)
}

fn compact_empty(
    bytes: &mut [u8],
    glyf: usize,
    loca: usize,
    short: bool,
    offsets: &[u32],
    empty: &[usize],
) -> Option<()> {
    let mut next = empty.iter().copied().peekable();
    let mut write = offsets[0] as usize;
    for (id, pair) in offsets.windows(2).enumerate() {
        if next.next_if_eq(&id).is_none() {
            let start = pair[0] as usize;
            let end = pair[1] as usize;
            bytes.copy_within(glyf + start..glyf + end, glyf + write);
            write += end - start;
        }
        let index = id + 1;
        if short {
            let offset = loca + 2 * index;
            bytes
                .get_mut(offset..offset + 2)?
                .copy_from_slice(&((write / 2) as u16).to_be_bytes());
        } else {
            let offset = loca + 4 * index;
            bytes
                .get_mut(offset..offset + 4)?
                .copy_from_slice(&(write as u32).to_be_bytes());
        }
    }
    Some(())
}

impl Fonts {
    /// `language` (as "ko", "ja" or "zh-Hans") orders the fallback, so kana
    /// and Han characters take that language's forms. The first family is
    /// one the OS has: an empty line takes its height.
    pub fn new(language: &str) -> Self {
        Self {
            fonts: FontContext::new(),
            imported: Vec::new(),
            layouts: LayoutContext::new(),
            fallback: fallback(language),
        }
    }

    /// File aliases only exist in this window and must not be saved in presets.
    pub fn is_file_family(name: &str) -> bool {
        name.starts_with("[TTF] ") || name.starts_with("[OTF] ")
    }

    /// Give each file its own family so an installed face or another weight
    /// of the same family cannot win the font match.
    pub fn add_file(&mut self, name: &str, mut bytes: Vec<u8>) -> Option<String> {
        prepare_outlines(&mut bytes)?;
        if let Some((alias, _)) = self
            .imported
            .iter()
            .find(|(_, data)| data.as_ref() == bytes)
        {
            return Some(alias.clone());
        }
        let kind = if bytes.starts_with(b"OTTO") {
            "OTF"
        } else {
            "TTF"
        };
        let base = format!("[{kind}] {}", name.replace(['"', '\\', '\n', '\r'], "_"));
        let mut alias = base.clone();
        let mut suffix = 2;
        while self.fonts.collection.family_id(&alias).is_some() {
            alias = format!("{base} ({suffix})");
            suffix += 1;
        }
        let data: Blob<u8> = bytes.into();
        let registered = self.fonts.collection.register_fonts(
            data.clone(),
            Some(FontInfoOverride {
                family_name: Some(&alias),
                ..Default::default()
            }),
        );
        if registered.is_empty() {
            return None;
        }
        self.imported.push((alias.clone(), data));
        Some(alias)
    }

    /// The installed and imported font families, sorted.
    pub fn families(&mut self) -> Vec<String> {
        let mut names: Vec<String> = self
            .fonts
            .collection
            .family_names()
            .map(str::to_owned)
            .collect();
        names.sort_by_key(|name| name.to_lowercase());
        names.dedup();
        names
    }

    /// `text` in `family` (the fallback alone when `None`) at `size` pixels
    /// per em, one line per `\n`.
    pub fn outline(&mut self, text: &str, family: Option<&str>, size: f32) -> Outline {
        if !size.is_finite() || size <= 0.0 {
            return Outline::default();
        }
        let stack = match family {
            Some(family) => format!("\"{}\", {}", family.replace(['"', '\\'], ""), self.fallback),
            None => self.fallback.to_owned(),
        };
        let mut builder = self
            .layouts
            .ranged_builder(&mut self.fonts, text, 1.0, false);
        builder.push_default(StyleProperty::FontFamily(FontFamily::Source(stack.into())));
        builder.push_default(StyleProperty::FontSize(size));
        let mut layout: Layout<()> = builder.build(text);
        layout.break_all_lines(None);
        layout.align(Alignment::Start, AlignmentOptions::default());
        let mut path = BezPath::new();
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                    continue;
                };
                let run = glyphs.run();
                let font = run.font();
                let Ok(font) = FontRef::from_index(font.data.as_ref(), font.index) else {
                    continue;
                };
                let outlines = font.outline_glyphs();
                let coords: Vec<NormalizedCoord> = run
                    .normalized_coords()
                    .iter()
                    .map(|&coord| NormalizedCoord::from_bits(coord))
                    .collect();
                let size = Size::new(run.font_size());
                for glyph in glyphs.positioned_glyphs() {
                    if let Some(outline) = outlines.get(GlyphId::new(glyph.id)) {
                        let mut pen = Pen {
                            path: &mut path,
                            at: [f64::from(glyph.x), f64::from(glyph.y)],
                        };
                        // A glyph that fails to draw is left out.
                        let _ = outline.draw(
                            DrawSettings::unhinted(size, LocationRef::new(&coords)),
                            &mut pen,
                        );
                    }
                }
            }
        }
        Outline {
            contours: flatten(&path),
            size: [f64::from(layout.width()), f64::from(layout.height())],
        }
    }
}

#[cfg(windows)]
fn fallback(language: &str) -> &'static str {
    match language {
        "ko" => "\"Malgun Gothic\", \"Yu Gothic UI\", sans-serif",
        "ja" => "\"Yu Gothic UI\", Meiryo, \"Malgun Gothic\", sans-serif",
        "zh-Hans" => "\"Microsoft YaHei UI\", \"Microsoft YaHei\", \"Malgun Gothic\", sans-serif",
        _ => "\"Segoe UI\", \"Yu Gothic UI\", \"Malgun Gothic\", sans-serif",
    }
}

#[cfg(target_os = "macos")]
fn fallback(language: &str) -> &'static str {
    match language {
        "ko" => "\"Apple SD Gothic Neo\", \"Hiragino Sans\", sans-serif",
        "ja" => "\"Hiragino Sans\", \"Apple SD Gothic Neo\", sans-serif",
        "zh-Hans" => "\"PingFang SC\", \"Hiragino Sans GB\", \"Apple SD Gothic Neo\", sans-serif",
        _ => "\"Helvetica Neue\", \"Hiragino Sans\", \"Apple SD Gothic Neo\", sans-serif",
    }
}

/// Noto through fontconfig, as most distributions install it.
#[cfg(not(any(windows, target_os = "macos")))]
fn fallback(language: &str) -> &'static str {
    match language {
        "ko" => "\"Noto Sans CJK KR\", \"Noto Sans CJK JP\", sans-serif",
        "ja" => "\"Noto Sans CJK JP\", \"Noto Sans CJK KR\", sans-serif",
        "zh-Hans" => "\"Noto Sans CJK SC\", \"Noto Sans CJK KR\", sans-serif",
        _ => "\"Noto Sans\", \"Noto Sans CJK JP\", \"Noto Sans CJK KR\", sans-serif",
    }
}

/// Puts a glyph's contours at its place on the baseline, y down.
struct Pen<'a> {
    path: &'a mut BezPath,
    at: [f64; 2],
}

impl Pen<'_> {
    fn point(&self, x: f32, y: f32) -> (f64, f64) {
        (self.at[0] + f64::from(x), self.at[1] - f64::from(y))
    }
}

impl OutlinePen for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.point(x, y));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.point(x, y));
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        self.path.quad_to(self.point(cx0, cy0), self.point(x, y));
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.path
            .curve_to(self.point(cx0, cy0), self.point(cx1, cy1), self.point(x, y));
    }

    fn close(&mut self) {
        self.path.close_path();
    }
}

/// The path's contours as polygons, dropping repeated points and ones of
/// fewer than three points.
fn flatten(path: &BezPath) -> Vec<Vec<[f64; 2]>> {
    let mut contours = Vec::new();
    let mut current: Vec<[f64; 2]> = Vec::new();
    let mut finish = |current: &mut Vec<[f64; 2]>| {
        if current.len() > 1 && current.first() == current.last() {
            current.pop();
        }
        if current.len() >= 3 {
            contours.push(std::mem::take(current));
        }
        current.clear();
    };
    kurbo::flatten(path, TOLERANCE, |element| match element {
        PathEl::MoveTo(point) => {
            finish(&mut current);
            current.push([point.x, point.y]);
        }
        PathEl::LineTo(point) => {
            if current.last() != Some(&[point.x, point.y]) {
                current.push([point.x, point.y]);
            }
        }
        PathEl::ClosePath => finish(&mut current),
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => unreachable!("flattened"),
    });
    finish(&mut current);
    contours
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Twice the signed area: positive when the contour turns clockwise on
    /// screen (y down).
    fn area(contour: &[[f64; 2]]) -> f64 {
        contour
            .iter()
            .zip(contour.iter().cycle().skip(1))
            .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
            .sum()
    }

    #[test]
    fn header_only_and_padded_empty_glyphs_keep_the_next_glyph_intact() {
        use skrifa::raw::{FontData, FontRead};
        let mut data = [0; 44];
        data[24..36].copy_from_slice(&[0, 0, 0, 1, 0, 2, 0, 3, 0, 4, 0, 0]);
        data[36..].copy_from_slice(&[0, 0, 0, 5, 0, 12, 0, 18]);
        let loca = Loca::read(FontData::new(&data[36..]), false).unwrap();
        let glyf = Glyf::read(FontData::new(&data[..36])).unwrap();
        let empty = validate_glyphs(&loca, &glyf, 3).unwrap();
        assert_eq!(empty, [0, 1]);
        compact_empty(&mut data, 0, 36, true, &[0, 10, 24, 36], &empty).unwrap();
        assert_eq!(&data[36..], &[0, 0, 0, 0, 0, 0, 0, 6]);
        assert_eq!(&data[..12], &data[24..36]);
    }

    #[test]
    fn empty_glyphs_cannot_carry_point_flags() {
        use skrifa::raw::{FontData, FontRead};
        let glyf = Glyf::read(FontData::new(&[0; 16])).unwrap();
        // Short loca offsets are measured in pairs of bytes.
        let empty = Loca::read(FontData::new(&[0, 0, 0, 0]), false).unwrap();
        let damaged = Loca::read(FontData::new(&[0, 0, 0, 8]), false).unwrap();
        assert!(validate_glyphs(&empty, &glyf, 1).is_some());
        assert!(validate_glyphs(&damaged, &glyf, 1).is_none());
    }

    #[test]
    fn missing_outline_checksum_keeps_the_original_outlines() {
        let mut bytes = include_bytes!("../../../resources/fonts/PretendardJP-Medium.otf").to_vec();
        let i = bytes[12..]
            .as_chunks::<16>()
            .0
            .iter()
            .position(|r| &r[..4] == b"CFF ")
            .unwrap()
            * 16
            + 12;
        bytes[i + 4..i + 8].fill(0);
        let mut fonts = Fonts::new("en");
        let name = fonts.add_file("Demo", bytes).unwrap();
        assert!(!fonts.outline("Ug", Some(&name), 64.).contours.is_empty());
    }

    #[test]
    fn damaged_outlines_are_rejected_before_registration() {
        let mut bytes = include_bytes!("../../../resources/fonts/PretendardJP-Medium.otf").to_vec();
        let font = FontRef::new(&bytes).unwrap();
        let table = font
            .table_directory()
            .table_records()
            .iter()
            .find(|record| record.tag().to_be_bytes() == *b"CFF ")
            .unwrap();
        let last = (table.offset() + table.length() - 1) as usize;
        bytes[last] ^= 1;
        let mut fonts = Fonts::new("en");
        assert!(fonts.add_file("Damaged", bytes).is_none());
        assert!(fonts.imported.is_empty());
    }

    #[test]
    fn a_font_file_is_selectable_once_and_supplies_the_outlines() {
        let mut fonts = Fonts::new("en");
        let data = include_bytes!("../../../resources/fonts/PretendardJP-Medium.otf");
        assert!(fonts.add_file("Broken", vec![1, 2, 3]).is_none());
        let name = fonts.add_file("Demo", data.to_vec()).unwrap();
        assert!(Fonts::is_file_family(&name));
        assert_eq!(fonts.add_file("Copy", data.to_vec()), Some(name.clone()));
        assert_eq!(fonts.families().iter().filter(|n| **n == name).count(), 1);
        let outline = fonts.outline("Ug", Some(&name), 64.);
        assert!(!outline.contours.is_empty());
        assert_ne!(outline.contours, fonts.outline("Ug", None, 64.).contours);
    }

    #[test]
    fn letters_become_closed_contours_below_and_right_of_the_origin() {
        let mut fonts = Fonts::new("en");
        let outline = fonts.outline("Ug", None, 64.0);
        assert!(outline.contours.len() >= 2);
        assert!(outline.size[0] > 40.0 && outline.size[1] > 64.0);
        for contour in &outline.contours {
            assert!(contour.len() >= 3);
            assert_ne!(contour.first(), contour.last());
            for &[x, y] in contour {
                assert!((0.0..=outline.size[0] + 1.0).contains(&x), "{x}");
                assert!((0.0..=outline.size[1]).contains(&y), "{y}");
            }
        }
        // The same text gives the same contours.
        assert_eq!(fonts.outline("Ug", None, 64.0), outline);
    }

    #[test]
    fn a_counter_runs_the_other_way_round() {
        let mut fonts = Fonts::new("en");
        let outline = fonts.outline("o", None, 100.0);
        let [outer, inner] = &outline.contours[..] else {
            panic!("an o has two contours");
        };
        assert!(area(outer).signum() != area(inner).signum());
    }

    #[test]
    fn each_line_starts_lower_and_empty_lines_count() {
        let mut fonts = Fonts::new("ko");
        let lowest = |outline: &Outline| {
            outline
                .contours
                .iter()
                .flatten()
                .map(|point| point[1])
                .fold(f64::MIN, f64::max)
        };
        let one = fonts.outline("가", None, 40.0);
        let two = fonts.outline("가\n가", None, 40.0);
        let three = fonts.outline("가\n\n가", None, 40.0);
        assert_eq!(two.contours.len(), 2 * one.contours.len());
        let line = lowest(&two) - lowest(&one);
        assert!(line > 40.0);
        assert!((lowest(&three) - lowest(&two) - line).abs() < 0.5);
    }

    #[test]
    fn characters_a_font_lacks_come_from_the_fallback() {
        let mut fonts = Fonts::new("ko");
        let families = fonts.families();
        let candidates: &[&str] = if cfg!(any(windows, target_os = "macos")) {
            &["Arial"]
        } else {
            &["DejaVu Sans", "Noto Sans", "Liberation Sans"]
        };
        let latin_only = candidates
            .iter()
            .copied()
            .find(|candidate| families.iter().any(|family| family == candidate))
            .unwrap_or(candidates[0]);
        let latin = fonts.outline("A", Some(latin_only), 40.0);
        let both = fonts.outline("A한", Some(latin_only), 40.0);
        assert!(both.contours.len() > latin.contours.len());
        assert!(families.iter().any(|family| family == latin_only));
    }
}
