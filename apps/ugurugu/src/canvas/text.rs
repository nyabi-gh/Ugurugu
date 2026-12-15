// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The text tool on the canvas, as 2.2.13's: a click places the text's top
//! left, a drag on placed text moves it, and Enter or the panel applies it.
//! Text uses installed fonts and files opened in this window. The preview
//! on the edited layer shows how the applied text will look.

use std::sync::Arc;
use std::time::Instant;

use ugu_core::edit::Outcome;
use ugu_core::text::Outline;
use ugu_render::placing::Placing;
use ugu_session::{Session, TextDrawing, TextSettings, TextStyle};
use ugu_text::Fonts;

use super::{Canvas, Interaction};
use crate::i18n::tr;

/// Logical pixels around placed text that still grab it, as in 2.2.13.
const GRAB_MARGIN: f64 = 8.0;

/// The preview of placed text and what it shows.
pub(super) struct TextPreview {
    pub(super) placing: Placing,
    shown: Option<Shown>,
}

/// What the shown text was drawn from. Holding the outline and selection
/// keeps them from being dropped and another taking their place.
struct Shown {
    at: [f64; 2],
    outline: Arc<Outline>,
    style: TextStyle,
    selection: Option<Arc<ugu_core::selection::Selection>>,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at
            && Arc::ptr_eq(&self.outline, &other.outline)
            && self.style == other.style
            && match (&self.selection, &other.selection) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

/// The fonts, opened when the text tool is first used, and the last text
/// laid out with them.
#[derive(Default)]
pub(super) struct Typesetter {
    fonts: Option<Fonts>,
    families: Vec<String>,
    laid: Option<(String, TextSettings, Arc<Outline>)>,
}

impl Typesetter {
    fn fonts(&mut self) -> &mut Fonts {
        self.fonts
            .get_or_insert_with(|| Fonts::new(crate::i18n::language()))
    }

    fn outline(&mut self, text: &str, settings: &TextSettings) -> Arc<Outline> {
        if let Some((laid_text, laid_settings, outline)) = &self.laid
            && laid_text == text
            && laid_settings == settings
        {
            return outline.clone();
        }
        let started = Instant::now();
        let outline = Arc::new(self.fonts().outline(
            text,
            settings.family.as_deref(),
            settings.size,
        ));
        tracing::debug!(
            ms = started.elapsed().as_secs_f64() * 1000.0,
            contours = outline.contours.len(),
            "text laid out"
        );
        self.laid = Some((text.to_owned(), settings.clone(), outline.clone()));
        outline
    }
}

impl Canvas {
    pub fn add_font_file(&mut self, name: &str, bytes: Vec<u8>) -> Option<String> {
        let family = self.typesetter.fonts().add_file(name, bytes)?;
        self.typesetter.families.clear();
        self.typesetter.laid = None;
        self.set_text(|_, text| text.family = Some(family.clone()));
        Some(family)
    }

    /// The installed and imported font families, sorted.
    pub fn font_families(&mut self) -> &[String] {
        if self.typesetter.families.is_empty() {
            self.typesetter.families = self.typesetter.fonts().families();
        }
        &self.typesetter.families
    }

    fn text_outline(&mut self) -> Arc<Outline> {
        self.typesetter
            .outline(&self.tab.session.text_content, &self.tools.text)
    }

    /// Changes the text or how it is set, laying placed text out again.
    pub fn set_text(&mut self, change: impl FnOnce(&mut String, &mut TextSettings)) {
        let text = &mut self.tools.text;
        change(&mut self.tab.session.text_content, text);
        text.size = text
            .size
            .clamp(*TextSettings::SIZE.start(), *TextSettings::SIZE.end());
        if self.tab.session.placed_text().is_some() {
            let outline = self.text_outline();
            self.tab.session.set_text_outline(outline);
        }
    }

    /// Left, top, right and bottom of placed text in document pixels; text
    /// with nothing typed still has a box to grab.
    pub fn text_box(&self) -> Option<[f64; 4]> {
        let placed = self.tab.session.placed_text()?;
        let size = f64::from(self.tools.text.size);
        let [width, height] = placed.outline.size;
        let [x, y] = placed.at;
        Some([
            x,
            y,
            x + width.max((size * 2.0).max(24.0)),
            y + height.max(size),
        ])
    }

    /// A press with the text tool: on placed text it starts moving it,
    /// elsewhere it places the text there.
    pub(super) fn press_text(&mut self, position: [f64; 2]) {
        let point = self.to_document(position);
        if let (Some([left, top, right, bottom]), Some(placed)) =
            (self.text_box(), self.tab.session.placed_text())
        {
            let margin = GRAB_MARGIN * f64::from(self.pixels_per_point) / self.tab.scale;
            if (left - margin..=right + margin).contains(&point[0])
                && (top - margin..=bottom + margin).contains(&point[1])
            {
                self.interaction = Interaction::MovingText {
                    start: point,
                    base: placed.at,
                };
                return;
            }
        }
        self.notice = None;
        let outline = self.text_outline();
        let tools = self.tools.clone();
        match self.edit(|session| session.place_text(&tools, point, outline)) {
            Ok(()) => {
                self.interaction = Interaction::MovingText {
                    start: point,
                    base: point,
                };
            }
            Err(error) => self.fill_notice(&error),
        }
    }

    /// Shown once per frame by `sync`.
    pub(super) fn drag_text(&mut self, position: [f64; 2]) {
        let Interaction::MovingText { start, base } = self.interaction else {
            return;
        };
        let Some(outline) = self
            .tab
            .session
            .placed_text()
            .map(|placed| placed.outline.clone())
        else {
            return;
        };
        let point = self.to_document(position);
        let at = [base[0] + point[0] - start[0], base[1] + point[1] - start[1]];
        let _ = self.tab.session.place_text(&self.tools, at, outline);
    }

    /// Whether no text is left placed.
    pub fn apply_text(&mut self) -> bool {
        if self.tab.session.placed_text().is_none() {
            return true;
        }
        let started = Instant::now();
        self.notice = match self.edit(Session::apply_text) {
            Ok(Outcome::Committed(_)) => {
                tracing::info!(
                    ms = started.elapsed().as_secs_f64() * 1000.0,
                    chars = self.tab.session.text_content.chars().count(),
                    "text applied"
                );
                None
            }
            Ok(Outcome::NoChange) => Some(tr("text-empty").to_owned()),
            Err(error) if super::is_point_limit(&error) => {
                tracing::warn!(%error, "the text could not be committed");
                Some(tr("text-point-limit").to_owned())
            }
            Err(error) => Some(super::failed_because(tr("text-failed"), &error)),
        };
        self.tab.session.placed_text().is_none()
    }

    pub fn cancel_text(&mut self) {
        self.edit(Session::cancel_text);
    }

    /// Shows placed text on the split's layer, once the split of the state
    /// it goes on is here.
    pub(super) fn refresh_text_preview(&mut self) {
        let key = self.key();
        let Some(placed) = self.tab.session.placed_text() else {
            self.tab.text_preview = None;
            return;
        };
        let Some((shown, split)) = self.tab.split.as_mut() else {
            self.tab.text_preview = None;
            return;
        };
        if *shown != key || split.layer != placed.layer {
            return;
        }
        let wanted = Shown {
            at: placed.at,
            outline: placed.outline.clone(),
            style: *self.tab.session.text_style(),
            selection: self.tab.session.selection().cloned(),
        };
        if self.tab.text_preview.is_none() {
            let Some(placing) = split.begin_place() else {
                return;
            };
            self.tab.text_preview = Some(TextPreview {
                placing,
                shown: None,
            });
        }
        let preview = self.tab.text_preview.as_mut().expect("made above");
        if preview.shown.as_ref() == Some(&wanted) {
            return;
        }
        let started = Instant::now();
        let Some(TextDrawing {
            fill,
            strokes,
            clip,
            antialias,
            ..
        }) = self.tab.session.text_drawing()
        else {
            return;
        };
        let document = self.tab.session.document();
        let color = self.tab.session.text_style().color.0;
        let rect = split.show_place(
            &mut preview.placing,
            &mut self.stamp,
            fill.as_ref().map(|fill| (fill.mask(), antialias, color)),
            &strokes,
            ugu_core::ops::Wobble::classic(0.0),
            document.frames,
            clip.as_ref().map(|clip| clip.mask()),
        );
        preview.shown = Some(wanted);
        let layer = started.elapsed();
        self.recomposite(rect);
        tracing::debug!(
            ms = started.elapsed().as_secs_f64() * 1000.0,
            layer_ms = layer.as_secs_f64() * 1000.0,
            strokes = strokes.len(),
            "text shown"
        );
    }
}
