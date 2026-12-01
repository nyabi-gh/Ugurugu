// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Colours, type and widget style, after 2.2.13's `Theme.cpp`: a neutral
//! interface, dark or light, with one amber accent, set in Pretendard JP.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Theme, ThemePreference};

const fn rgb(value: u32) -> Color32 {
    Color32::from_rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

/// Which palette the interface is drawn in, as the settings keep it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// 2.2.13's.
    #[default]
    Dark,
    Light,
    /// Light or dark as Windows's app mode is.
    System,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Dark, Self::Light, Self::System];

    /// Its name in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|each| each.code() == code)
    }

    fn preference(self) -> ThemePreference {
        match self {
            Self::Dark => ThemePreference::Dark,
            Self::Light => ThemePreference::Light,
            Self::System => ThemePreference::System,
        }
    }
}

struct Palette {
    /// Menu, tool bars and the animation bar.
    chrome: Color32,
    status: Color32,
    /// Inside input fields and other wells.
    base: Color32,
    panel: Color32,
    control: Color32,
    hover: Color32,
    /// A control under the pointer.
    control_hover: Color32,
    border: Color32,
    text: Color32,
    muted: Color32,
    disabled: Color32,
    /// Around the document, opaque straight RGBA.
    workspace: [u8; 4],
    shadow: Color32,
}

const DARK: Palette = Palette {
    chrome: rgb(0x20_22_26),
    status: rgb(0x1B_1D_21),
    base: rgb(0x2A_2C_30),
    panel: rgb(0x24_26_2B),
    control: rgb(0x34_37_3D),
    hover: rgb(0x2E_31_38),
    control_hover: rgb(0x3A_3E_45),
    border: rgb(0x3F_43_4B),
    text: rgb(0xE8_E8_EA),
    muted: rgb(0x9A_A0_A8),
    disabled: rgb(0x6A_6F_78),
    workspace: [0x2A, 0x2C, 0x30, 255],
    shadow: Color32::from_black_alpha(90),
};

/// The dark palette's steps turned over: the panels are near white, wells
/// white, and text and muted text keep their contrast with the panels.
const LIGHT: Palette = Palette {
    chrome: rgb(0xE9_EB_EE),
    status: rgb(0xE2_E4_E8),
    base: rgb(0xFF_FF_FF),
    panel: rgb(0xF4_F5_F7),
    control: rgb(0xFB_FB_FC),
    hover: rgb(0xE8_EA_EE),
    control_hover: rgb(0xEE_F0_F3),
    border: rgb(0xC8_CC_D2),
    text: rgb(0x1F_21_25),
    muted: rgb(0x5E_65_70),
    disabled: rgb(0xA4_AA_B2),
    workspace: [0xD4, 0xD7, 0xDC, 255],
    shadow: Color32::from_black_alpha(40),
};

/// Whether egui last drew with its light style, for what is painted by hand.
static LIGHT_ON: AtomicBool = AtomicBool::new(false);

fn palette() -> &'static Palette {
    if LIGHT_ON.load(Ordering::Relaxed) {
        &LIGHT
    } else {
        &DARK
    }
}

pub fn chrome() -> Color32 {
    palette().chrome
}

pub fn status() -> Color32 {
    palette().status
}

pub fn base() -> Color32 {
    palette().base
}

pub fn panel() -> Color32 {
    palette().panel
}

pub fn control() -> Color32 {
    palette().control
}

pub fn hover() -> Color32 {
    palette().hover
}

pub fn border() -> Color32 {
    palette().border
}

pub fn text() -> Color32 {
    palette().text
}

pub fn muted() -> Color32 {
    palette().muted
}

pub fn disabled() -> Color32 {
    palette().disabled
}

pub fn workspace() -> [u8; 4] {
    palette().workspace
}

/// The accent unless the user chose another.
pub const DEFAULT_ACCENT: [u8; 3] = [0xFF, 0xC9, 0x4A];

/// The accent as 0xRRGGBB; read on every frame, set from the settings.
static ACCENT: AtomicU32 = AtomicU32::new(0xFF_C9_4A);

/// What the accent fills.
pub fn accent() -> Color32 {
    rgb(ACCENT.load(Ordering::Relaxed))
}

/// `accent()` 12% darker, as Qt's `darker(112)`.
pub fn accent_pressed() -> Color32 {
    let [r, g, b, _] = accent().to_array();
    let darker = |channel: u8| (f32::from(channel) * 100.0 / 112.0).round() as u8;
    Color32::from_rgb(darker(r), darker(g), darker(b))
}

/// WCAG relative luminance.
fn luminance(color: Color32) -> f32 {
    let linear = |channel: u8| {
        let value = f32::from(channel) / 255.0;
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, _] = color.to_array();
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

pub(crate) fn contrast(a: Color32, b: Color32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The accent for lines and text on the panels: darkened, if it must be,
/// until it stands out from them as much as WCAG asks of lines and large
/// text (3:1).
pub fn accent_ink() -> Color32 {
    ink_on(palette())
}

fn ink_on(colors: &Palette) -> Color32 {
    let mut color = accent();
    for _ in 0..64 {
        if contrast(color, colors.panel) >= 3.0 || luminance(colors.panel) < 0.2 {
            break;
        }
        let [r, g, b, _] = color.to_array();
        let darker = |channel: u8| (f32::from(channel) * 0.94) as u8;
        color = Color32::from_rgb(darker(r), darker(g), darker(b));
    }
    color
}

/// Text on the accent: dark on a light accent, light on a dark one, by
/// 2.2.13's luminance threshold.
pub fn accent_text() -> Color32 {
    let [r, g, b, _] = accent().to_array();
    let luminance = (0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b)) / 255.0;
    if luminance >= 0.52 {
        rgb(0x18_18_1A)
    } else {
        rgb(0xFA_FA_FB)
    }
}

/// Uses `color` as the accent, or the default for `None`, and restyles `ctx`.
pub fn set_accent(ctx: &egui::Context, color: Option<[u8; 3]>) {
    let [r, g, b] = color.unwrap_or(DEFAULT_ACCENT);
    ACCENT.store(u32::from_be_bytes([0, r, g, b]), Ordering::Relaxed);
    for (theme, colors) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| style_accent(style, colors));
    }
}

/// Draws the interface dark, light, or as Windows's apps are; egui follows
/// Windows when it changes.
pub fn set_mode(ctx: &egui::Context, mode: Mode) {
    ctx.set_theme(mode.preference());
}

/// Takes the palette egui draws with for what is painted by hand, once a
/// frame; returns whether it changed.
pub fn follow(ctx: &egui::Context) -> bool {
    let light = ctx.theme() == Theme::Light;
    LIGHT_ON.swap(light, Ordering::Relaxed) != light
}

/// Body text, the size of the Windows interface font Qt uses (9 pt).
pub const BODY: f32 = 12.0;
/// Field labels and captions; 2.2.13 keeps them at 11 px or more so Hangul
/// and kana stay legible.
pub const SMALL: f32 = 11.0;
/// A heading inside a page, such as a settings page's or a help section's.
pub const HEADING: f32 = 14.0;
/// A dialog's title.
pub const TITLE: f32 = 17.0;
/// The app's name on the about page.
pub const DISPLAY: f32 = 21.0;

/// How tall buttons, fields, drop-down lists and menu items are.
pub const CONTROL_HEIGHT: f32 = 28.0;

/// Corner radii. Bars and pills take half their thickness instead.
pub mod radius {
    /// Check boxes, thumbnails, swatches and other small marks.
    pub const SMALL: u8 = 4;
    /// Buttons, fields, list rows and menu items.
    pub const CONTROL: u8 = 6;
    /// Cards, windows and floating panels.
    pub const SURFACE: u8 = 8;
}

/// Room between things, on a 4-point grid with 2 and 6 for tight spots.
pub mod space {
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    /// egui's room between items.
    pub const S: f32 = 6.0;
    pub const M: f32 = 8.0;
    pub const L: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 24.0;
}

/// Starts reading the Chinese interface font on a thread of its own when the
/// interface is in Chinese, while the window and the GPU are being opened:
/// `apply` then finds it read, or waits for the rest.
pub fn read_fonts_early() {
    if crate::i18n::language() == "zh-Hans" {
        let _ = std::thread::Builder::new()
            .name("interface font".to_owned())
            .spawn(|| {
                chinese_font();
            });
    }
}

/// The OS's own Chinese font, read once; `None`, logged, when it cannot be
/// used, and the interface then shows what Pretendard JP has.
fn chinese_font() -> Option<Arc<egui::FontData>> {
    static FONT: std::sync::OnceLock<Option<Arc<egui::FontData>>> = std::sync::OnceLock::new();
    FONT.get_or_init(|| {
        let (path, index) = chinese_font_file()?;
        font_file(&path, index)
    })
    .clone()
}

/// Microsoft YaHei.
#[cfg(windows)]
fn chinese_font_file() -> Option<(std::path::PathBuf, u32)> {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    Some((
        std::path::Path::new(&windows)
            .join("Fonts")
            .join("msyh.ttc"),
        0,
    ))
}

/// Hiragino Sans GB: PingFang SC is a downloaded asset without a fixed path.
#[cfg(target_os = "macos")]
fn chinese_font_file() -> Option<(std::path::PathBuf, u32)> {
    Some(("/System/Library/Fonts/Hiragino Sans GB.ttc".into(), 0))
}

/// What fontconfig gives for simplified Chinese, with the font's place in
/// its collection: one Noto CJK file holds every language's.
#[cfg(not(any(windows, target_os = "macos")))]
fn chinese_font_file() -> Option<(std::path::PathBuf, u32)> {
    let output = std::process::Command::new("fc-match")
        .args(["--format=%{file}\n%{index}", "sans-serif:lang=zh-cn"])
        .output()
        .inspect_err(|error| tracing::warn!(%error, "cannot run fc-match"))
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let (file, index) = text.split_once('\n')?;
    Some((file.into(), index.trim().parse().ok()?))
}

/// The font at `index` of the file at `path`, parsed as egui will parse it:
/// egui panics on a font it cannot parse, and then the app could not start
/// for as long as the language is set to Chinese.
fn font_file(path: &std::path::Path, index: u32) -> Option<Arc<egui::FontData>> {
    let mut font = egui::FontData::from_owned(
        std::fs::read(path)
            .inspect_err(|error| {
                tracing::warn!(?path, %error, "cannot read the Chinese interface font");
            })
            .ok()?,
    );
    font.index = index;
    if let Err(error) = skrifa::FontRef::from_index(&font.font, font.index) {
        tracing::warn!(?path, %error, "cannot parse the Chinese interface font");
        return None;
    }
    Some(Arc::new(font))
}

/// Sets the font, text sizes and widget style on `ctx`.
pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "Pretendard JP".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../../../resources/fonts/PretendardJP-Medium.otf"
        ))),
    );
    // In front of egui's own fonts, which stay as fallbacks for symbols.
    let mut first = vec!["Pretendard JP".to_owned()];
    // Pretendard JP has the Han characters in Japanese forms and lacks many
    // simplified ones, so Chinese reads from the OS's own Chinese font
    // first, Pretendard JP after it for Hangul.
    if crate::i18n::language() == "zh-Hans"
        && let Some(chinese) = chinese_font()
    {
        fonts.font_data.insert("Chinese".to_owned(), chinese);
        first.insert(0, "Chinese".to_owned());
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let names = fonts.families.entry(family).or_default();
        for (index, name) in first.iter().enumerate() {
            names.insert(index, name.clone());
        }
    }
    ctx.set_fonts(fonts);

    for (theme, colors) in [(Theme::Dark, &DARK), (Theme::Light, &LIGHT)] {
        ctx.style_mut_of(theme, |style| {
            style.text_styles = [
                (TextStyle::Heading, FontId::proportional(BODY)),
                (TextStyle::Body, FontId::proportional(BODY)),
                (TextStyle::Button, FontId::proportional(BODY)),
                (TextStyle::Small, FontId::proportional(SMALL)),
                (TextStyle::Monospace, FontId::monospace(BODY)),
            ]
            .into();

            let spacing = &mut style.spacing;
            spacing.item_spacing = egui::vec2(space::S, space::S);
            spacing.button_padding = egui::vec2(space::M, 3.0);
            spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);
            spacing.indent = 14.0;
            spacing.menu_margin = egui::Margin::same(space::S as i8);
            spacing.window_margin = egui::Margin::same(space::M as i8);
            spacing.slider_rail_height = 5.0;
            spacing.scroll = egui::style::ScrollStyle {
                floating: false,
                bar_width: 6.0,
                handle_min_length: 24.0,
                bar_inner_margin: 2.0,
                bar_outer_margin: 2.0,
                ..egui::style::ScrollStyle::solid()
            };
            style_colors(style, theme, colors);
        });
    }
    ctx.set_theme(Mode::default().preference());
}

/// The colours of `colors`, the accent's included.
fn style_colors(style: &mut egui::Style, theme: Theme, colors: &Palette) {
    let visuals = &mut style.visuals;
    *visuals = match theme {
        Theme::Dark => egui::Visuals::dark(),
        Theme::Light => egui::Visuals::light(),
    };
    visuals.panel_fill = colors.panel;
    visuals.window_fill = colors.panel;
    visuals.window_stroke = Stroke::new(1.0, colors.border);
    visuals.window_corner_radius = CornerRadius::same(radius::SURFACE);
    visuals.menu_corner_radius = CornerRadius::same(radius::CONTROL);
    visuals.extreme_bg_color = colors.base;
    visuals.faint_bg_color = colors.hover;
    visuals.code_bg_color = colors.base;
    visuals.slider_trailing_fill = true;
    visuals.handle_shape = egui::style::HandleShape::Circle;
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: colors.shadow,
    };
    visuals.window_shadow = visuals.popup_shadow;

    let widgets = &mut visuals.widgets;
    let corner = CornerRadius::same(radius::CONTROL);
    widgets.noninteractive.bg_fill = colors.panel;
    widgets.noninteractive.weak_bg_fill = colors.panel;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, colors.border);
    widgets.noninteractive.fg_stroke = Stroke::new(1.0, colors.text);
    widgets.noninteractive.corner_radius = corner;
    widgets.inactive.bg_fill = colors.control;
    widgets.inactive.weak_bg_fill = colors.control;
    widgets.inactive.bg_stroke = Stroke::new(1.0, colors.border);
    widgets.inactive.fg_stroke = Stroke::new(1.0, colors.text);
    widgets.inactive.corner_radius = corner;
    widgets.hovered.bg_fill = colors.control_hover;
    widgets.hovered.weak_bg_fill = colors.control_hover;
    widgets.hovered.bg_stroke = Stroke::new(1.0, colors.disabled);
    widgets.hovered.fg_stroke = Stroke::new(1.0, colors.text);
    widgets.hovered.corner_radius = corner;
    widgets.hovered.expansion = 0.0;
    widgets.active.bg_fill = colors.control;
    widgets.active.weak_bg_fill = colors.control;
    widgets.active.fg_stroke = Stroke::new(1.0, colors.text);
    widgets.active.corner_radius = corner;
    widgets.active.expansion = 0.0;
    style_accent(style, colors);
}

/// The parts of the style drawn in the accent.
fn style_accent(style: &mut egui::Style, colors: &Palette) {
    let ink = ink_on(colors);
    let visuals = &mut style.visuals;
    visuals.hyperlink_color = ink;
    visuals.selection.bg_fill = accent();
    visuals.selection.stroke = Stroke::new(1.0, accent_text());
    visuals.text_cursor.stroke = Stroke::new(2.0, ink);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ink);
    visuals.widgets.open = visuals.widgets.active;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long the thread that sets the fonts waits for the Chinese font,
    /// with `UGURUGU_EARLY=1` after it was read early while the window
    /// would open (300 ms, about the time the GPU takes): run once each
    /// way, `cargo test --release -p ugurugu chinese_font_wait --
    /// --ignored --nocapture`.
    #[test]
    #[ignore = "measurement"]
    fn chinese_font_wait() {
        let early = std::env::var_os("UGURUGU_EARLY").is_some();
        if early {
            std::thread::spawn(|| {
                chinese_font();
            });
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        let started = std::time::Instant::now();
        assert!(chinese_font().is_some());
        println!("early {early}: waited {:?}", started.elapsed());
    }

    #[test]
    fn a_font_file_that_cannot_be_parsed_is_left_out() {
        let dir = std::env::temp_dir().join(format!("ugurugu-font-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("msyh.ttc");
        // A collection's header, cut off before its fonts.
        std::fs::write(&path, b"ttcf\0\x01\0\0\0\0\0\x01").unwrap();
        let font = font_file(&path, 0);
        let _ = std::fs::remove_dir_all(&dir);
        let mut fonts = egui::FontDefinitions::default();
        if let Some(font) = font {
            fonts.font_data.insert("Broken".to_owned(), font);
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        // Builds the fonts.
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
    }

    #[test]
    fn the_default_accent_gives_2_2_13s_colours() {
        let ctx = egui::Context::default();
        set_accent(&ctx, None);
        assert_eq!(accent(), rgb(0xFF_C9_4A));
        assert_eq!(accent_pressed(), rgb(0xE4_B3_42));
        assert_eq!(accent_text(), rgb(0x18_18_1A));
        set_accent(&ctx, Some([0x20, 0x40, 0xA0]));
        assert_eq!(accent_text(), rgb(0xFA_FA_FB));
        assert_eq!(
            ctx.global_style().visuals.selection.bg_fill,
            rgb(0x20_40_A0)
        );
        set_accent(&ctx, None);
    }

    #[test]
    fn each_palette_keeps_text_readable_and_lines_in_the_accent_visible() {
        for palette in [&DARK, &LIGHT] {
            assert!(contrast(palette.text, palette.panel) >= 7.0);
            assert!(contrast(palette.text, palette.base) >= 7.0);
            assert!(contrast(palette.muted, palette.panel) >= 4.5);
        }
        assert!(contrast(ink_on(&LIGHT), LIGHT.panel) >= 3.0);
        assert_eq!(
            ink_on(&DARK),
            accent(),
            "the dark palette takes it as it is"
        );
        let ctx = egui::Context::default();
        apply(&ctx);
        set_mode(&ctx, Mode::Light);
        assert_eq!(ctx.theme(), Theme::Light);
        assert_eq!(ctx.global_style().visuals.panel_fill, LIGHT.panel);
        set_mode(&ctx, Mode::Dark);
        assert_eq!(ctx.global_style().visuals.panel_fill, DARK.panel);
    }
}
