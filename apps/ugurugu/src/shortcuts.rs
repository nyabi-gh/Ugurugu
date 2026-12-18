// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Keyboard shortcuts, as 2.2.13's: every menu action has a default key, a
//! few also answer to aliases, and the user may change the key. Only changed
//! keys are kept in the settings. Keys the canvas holds itself (Space to
//! pan, Alt to pick a colour, Shift and Alt while selecting) are not here.

use std::collections::{BTreeMap, HashMap};

use egui::Key;
use serde_json::{Map, Value};

/// Whether the shortcut modifier is held: Ctrl, and on macOS also ⌘, which
/// its menus show. Both count so that a key kept as "Ctrl" means the same
/// on every OS, and Control+Tab still moves between tabs on macOS, where
/// ⌘Tab belongs to the system.
pub fn primary(modifiers: egui::Modifiers) -> bool {
    // egui-winit sets both on Windows; `COMMAND` alone sets one.
    modifiers.ctrl || modifiers.command
}

/// The number of a function key from its name, as 12 from "F12".
#[cfg(target_os = "macos")]
fn function_key_number(name: &str) -> Option<u32> {
    name.strip_prefix('F')?.parse().ok()
}

/// A key pressed with exactly these modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Chord {
    /// The shortcut modifier, as [`primary`] finds it.
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: Key,
}

const fn plain(key: Key) -> Chord {
    Chord {
        ctrl: false,
        alt: false,
        shift: false,
        key,
    }
}

const fn ctrl(key: Key) -> Chord {
    Chord {
        ctrl: true,
        ..plain(key)
    }
}

const fn ctrl_shift(key: Key) -> Chord {
    Chord {
        shift: true,
        ..ctrl(key)
    }
}

const fn ctrl_alt(key: Key) -> Chord {
    Chord {
        alt: true,
        ..ctrl(key)
    }
}

const fn alt(key: Key) -> Chord {
    Chord {
        alt: true,
        ..plain(key)
    }
}

const fn alt_shift(key: Key) -> Chord {
    Chord {
        shift: true,
        ..alt(key)
    }
}

const fn shift(key: Key) -> Chord {
    Chord {
        shift: true,
        ..plain(key)
    }
}

/// Keys that need Shift on some layouts and not on others, so Shift is not
/// part of their chord.
fn shift_is_part_of_key(key: Key) -> bool {
    matches!(
        key,
        Key::Plus
            | Key::Colon
            | Key::Pipe
            | Key::Questionmark
            | Key::Exclamationmark
            | Key::OpenCurlyBracket
            | Key::CloseCurlyBracket
    )
}

impl Chord {
    pub fn new(modifiers: egui::Modifiers, key: Key) -> Self {
        Self {
            ctrl: primary(modifiers),
            alt: modifiers.alt,
            shift: modifiers.shift && !shift_is_part_of_key(key),
            key,
        }
    }

    /// Space pans the canvas with any modifiers, and Tab without Ctrl moves
    /// keyboard focus between controls (decisions.md M5-14). A modifier alone,
    /// which egui also sends as a key, is no shortcut.
    pub fn assignable(self) -> bool {
        !(self.key == Key::Tab && !self.ctrl)
            && !matches!(
                self.key,
                Key::Space
                    | Key::ShiftLeft
                    | Key::ShiftRight
                    | Key::ControlLeft
                    | Key::ControlRight
                    | Key::AltLeft
                    | Key::AltRight
                    | Key::SuperLeft
                    | Key::SuperRight
            )
    }

    /// As 2.2.13 writes it, and as the settings keep it on every OS:
    /// "Ctrl+Alt+Shift+Key".
    pub fn text(self) -> String {
        let mut text = String::new();
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
        ] {
            if held {
                text.push_str(name);
            }
        }
        text.push_str(self.key_name());
        text
    }

    /// As menus show it: [`Self::text`], or on macOS as its own menus write
    /// keys, "⌥⇧⌘S".
    pub fn shown(self) -> String {
        if cfg!(target_os = "macos") {
            self.mac_text()
        } else {
            self.text()
        }
    }

    /// As a macOS menu item takes it. ⌘Tab belongs to the system, as in
    /// [`Self::shown`].
    #[cfg(target_os = "macos")]
    pub fn menu_key(self) -> ugu_platform::menu::Key {
        let key = match self.key {
            Key::Enter => "\r".to_owned(),
            Key::Tab => "\t".to_owned(),
            Key::Escape => "\u{1b}".to_owned(),
            Key::Backspace => "\u{8}".to_owned(),
            Key::Delete => "\u{f728}".to_owned(),
            Key::Insert => "\u{f727}".to_owned(),
            Key::Home => "\u{f729}".to_owned(),
            Key::End => "\u{f72b}".to_owned(),
            Key::PageUp => "\u{f72c}".to_owned(),
            Key::PageDown => "\u{f72d}".to_owned(),
            Key::ArrowUp => "\u{f700}".to_owned(),
            Key::ArrowDown => "\u{f701}".to_owned(),
            Key::ArrowLeft => "\u{f702}".to_owned(),
            Key::ArrowRight => "\u{f703}".to_owned(),
            _ => match function_key_number(self.key.name()) {
                Some(number) => char::from_u32(0xf703 + number)
                    .expect("in the Unicode private use area")
                    .to_string(),
                None => self.key_name().to_lowercase(),
            },
        };
        let (control, command) = match self.key {
            Key::Tab => (self.ctrl, false),
            _ => (false, self.ctrl),
        };
        ugu_platform::menu::Key {
            key,
            command,
            control,
            option: self.alt,
            shift: self.shift,
        }
    }

    fn mac_text(self) -> String {
        let mut text = String::new();
        // ⌘Tab belongs to the system, so tabs move with Control+Tab.
        let (control, command) = match self.key {
            Key::Tab => (self.ctrl, false),
            _ => (false, self.ctrl),
        };
        for (held, symbol) in [
            (control, '⌃'),
            (self.alt, '⌥'),
            (self.shift, '⇧'),
            (command, '⌘'),
        ] {
            if held {
                text.push(symbol);
            }
        }
        text.push_str(match self.key {
            Key::Backspace => "⌫",
            Key::Delete => "⌦",
            Key::Enter => "↩",
            Key::Tab => "⇥",
            Key::Escape => "⎋",
            Key::ArrowLeft => "←",
            Key::ArrowRight => "→",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            Key::PageUp => "⇞",
            Key::PageDown => "⇟",
            _ => self.key_name(),
        });
        text
    }

    fn key_name(self) -> &'static str {
        match self.key {
            Key::Colon => ":",
            Key::Plus => "+",
            Key::Minus => "-",
            Key::Comma => ",",
            Key::Period => ".",
            Key::Equals => "=",
            Key::Semicolon => ";",
            Key::Backslash => "\\",
            Key::Slash => "/",
            Key::Pipe => "|",
            Key::Questionmark => "?",
            Key::Exclamationmark => "!",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            Key::OpenCurlyBracket => "{",
            Key::CloseCurlyBracket => "}",
            Key::Backtick => "`",
            Key::Quote => "'",
            Key::Escape => "Esc",
            key => key.name(),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut chord = plain(Key::A);
        let mut rest = text.trim();
        while let Some((name, after)) = rest.split_once('+').filter(|(name, _)| !name.is_empty()) {
            match name.to_ascii_lowercase().as_str() {
                "ctrl" => chord.ctrl = true,
                "alt" => chord.alt = true,
                "shift" => chord.shift = true,
                _ => return None,
            }
            rest = after;
        }
        chord.key = match rest {
            "Del" => Key::Delete,
            "Ins" => Key::Insert,
            name => Key::from_name(name)?,
        };
        chord.shift &= !shift_is_part_of_key(chord.key);
        Some(chord)
    }
}

/// The chord of a key press that egui-winit turns into a copy, cut or
/// paste event instead of a key, found as it finds them: the key's meaning,
/// else its place on the keyboard.
pub fn clipboard_chord(
    logical: &winit::keyboard::Key,
    physical: winit::keyboard::PhysicalKey,
    modifiers: winit::keyboard::ModifiersState,
) -> Option<Chord> {
    clipboard_chord_on(
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
        logical,
        physical,
        modifiers,
    )
}

/// egui-winit 0.36.2's `is_cut_command` and the like: ⌘ on macOS and Ctrl
/// elsewhere with X, C or V, and the Delete and Insert keys only on Windows.
/// A key it passes on as a key reaches the actions as one, so finding it
/// here too would run its action twice.
fn clipboard_chord_on(
    windows: bool,
    macos: bool,
    logical: &winit::keyboard::Key,
    physical: winit::keyboard::PhysicalKey,
    modifiers: winit::keyboard::ModifiersState,
) -> Option<Chord> {
    use winit::keyboard::{Key as Logical, KeyCode, NamedKey, PhysicalKey};
    let meant = match logical {
        Logical::Named(NamedKey::Delete) => Some(Key::Delete),
        Logical::Named(NamedKey::Insert) => Some(Key::Insert),
        Logical::Character(text) => Key::from_name(text),
        _ => None,
    };
    let placed = match physical {
        PhysicalKey::Code(KeyCode::KeyX) => Some(Key::X),
        PhysicalKey::Code(KeyCode::KeyC) => Some(Key::C),
        PhysicalKey::Code(KeyCode::KeyV) => Some(Key::V),
        PhysicalKey::Code(KeyCode::Delete) => Some(Key::Delete),
        PhysicalKey::Code(KeyCode::Insert) => Some(Key::Insert),
        _ => None,
    };
    let key = meant.or(placed)?;
    let (control, shift) = (modifiers.control_key(), modifiers.shift_key());
    let command = if macos {
        modifiers.super_key()
    } else {
        control
    };
    let clipboard = match key {
        Key::X | Key::C | Key::V => command,
        Key::Delete => windows && shift,
        Key::Insert => windows && (control || shift),
        _ => false,
    };
    clipboard.then_some(Chord {
        ctrl: control || command,
        alt: modifiers.alt_key(),
        shift,
        key,
    })
}

/// Alt pressed and let go with nothing in between, which goes to the menus
/// as F10 does, as in Windows and 2.2.13. Another key, or the pen or mouse
/// pressing, dragging or letting go (Alt picks a colour, takes from a
/// selection or draws a shape from its centre), cancels it.
#[derive(Default)]
pub struct AltTap {
    armed: bool,
}

impl AltTap {
    /// A key from the window; true when it completes a tap.
    pub fn key(&mut self, logical: &winit::keyboard::Key, pressed: bool, repeat: bool) -> bool {
        use winit::keyboard::{Key as Logical, NamedKey};
        let alt = matches!(logical, Logical::Named(NamedKey::Alt));
        match (alt, pressed) {
            (true, true) => {
                if !repeat {
                    self.armed = true;
                }
                false
            }
            (true, false) => std::mem::take(&mut self.armed),
            (false, _) => {
                self.armed = false;
                false
            }
        }
    }

    pub fn cancel(&mut self) {
        self.armed = false;
    }
}

macro_rules! actions {
    ($($action:ident $id:literal $label:literal [$($default:expr)?] [$($alias:expr),*];)*) => {
        /// Everything the menus do, and the canvas's Escape.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Action {
            $($action,)*
        }

        impl Action {
            pub const ALL: &[Self] = &[$(Self::$action,)*];

            /// Its name in the settings file: 2.2.13's action name without
            /// "Action".
            pub fn id(self) -> &'static str {
                match self {
                    $(Self::$action => $id,)*
                }
            }

            /// The message that names it.
            pub fn label(self) -> &'static str {
                match self {
                    $(Self::$action => $label,)*
                }
            }

            fn ugurugu_key(self) -> Option<Chord> {
                match self {
                    $(Self::$action => None$(.or(Some($default)))?,)*
                }
            }

            fn ugurugu_aliases(self) -> &'static [Chord] {
                match self {
                    $(Self::$action => {
                        const ALIASES: &[Chord] = &[$($alias),*];
                        ALIASES
                    })*
                }
            }
        }
    };
}

// 2.2.13's keys with Windows's standard ones as aliases, except where 3.x
// already differs: Save As, Quit and exporting have keys, transforming is
// Ctrl+T and so the animation bar Ctrl+Shift+T. The layer, view, edit,
// animation and panel keys follow Clip Studio Paint and Photoshop
// conventions where available (decisions.md section 9).
actions! {
    New "new" "file-new" [ctrl(Key::N)] [];
    Open "open" "file-open" [ctrl(Key::O)] [];
    Save "save" "file-save" [ctrl(Key::S)] [];
    SaveAs "saveAs" "file-save-as" [ctrl_shift(Key::S)] [];
    InsertImage "insertImage" "file-insert-image" [ctrl_shift(Key::O)] [];
    Export "exportPng" "file-export-frame" [ctrl_shift(Key::E)] [];
    ExportPsd "exportPsd" "file-export-psd" [] [];
    ExportGif "exportGif" "export-gif" [ctrl_alt(Key::E)] [];
    ExportWebP "exportWebP" "export-webp" [ctrl_alt(Key::W)] [];
    CloseTab "closeTab" "file-close-tab" [ctrl(Key::W)] [ctrl(Key::F4)];
    Quit "quit" "file-quit" [ctrl(Key::Q)] [];
    Undo "undo" "edit-undo" [ctrl(Key::Z)] [alt(Key::Backspace)];
    Redo "redo" "edit-redo" [ctrl(Key::Y)] [ctrl_shift(Key::Z)];
    Cut "cutSelection" "edit-cut" [ctrl(Key::X)] [shift(Key::Delete)];
    Copy "copySelection" "edit-copy" [ctrl(Key::C)] [ctrl(Key::Insert)];
    Paste "paste" "edit-paste" [ctrl(Key::V)] [shift(Key::Insert)];
    RegisterBrushTip "registerBrushTip" "edit-register-brush-tip" [] [];
    ImageSize "resizeImage" "edit-image-size" [ctrl_alt(Key::I)] [];
    CanvasSize "resizeCanvas" "edit-canvas-size" [ctrl_alt(Key::C)] [];
    FlipCanvasHorizontal "flipCanvasH" "edit-flip-canvas-h" [] [];
    FlipCanvasVertical "flipCanvasV" "edit-flip-canvas-v" [] [];
    RotateCanvasCw90 "rotateCanvasCw" "edit-rotate-canvas-cw" [] [];
    RotateCanvasCcw90 "rotateCanvasCcw" "edit-rotate-canvas-ccw" [] [];
    RotateCanvas180 "rotateCanvas180" "edit-rotate-canvas-180" [] [];
    Background "background" "edit-background" [ctrl_shift(Key::B)] [];
    PixelMode "pixelMode" "pixel-mode" [ctrl_shift(Key::P)] [];
    SelectAll "selectAll" "edit-select-all" [ctrl(Key::A)] [];
    InvertSelection "invertSelection" "edit-invert-selection" [ctrl_shift(Key::I)] [];
    Reselect "reselect" "select-again" [] [];
    ResetDisplay "resetDisplay" "view-reset-display" [] [];
    Deselect "deselectSelection" "edit-deselect" [ctrl(Key::D)] [];
    OutlineSelection "outlineSelection" "edit-outline-selection" [] [];
    FillSelection "fillSelection" "edit-fill-selection" [alt(Key::Delete)] [];
    Restyle "editStrokeProperties" "restyle-selected" [ctrl_shift(Key::R)] [];
    ClearOutside "clearOutside" "selection-clear-outside" [] [];
    DeleteSelected "deleteSelection" "delete-selected" [plain(Key::Delete)] [];
    Transform "transformSelection" "transform-selection" [ctrl(Key::T)] [];
    FreeTransform "freeTransform" "free-transform" [] [];
    FlipHorizontal "flipSelectionHorizontal" "flip-horizontal" [shift(Key::H)] [];
    FlipVertical "flipSelectionVertical" "flip-vertical" [shift(Key::V)] [];
    ApplyTransform "applySelectionTransform" "transform-apply" [plain(Key::Enter)] [];
    CancelTransform "cancelSelectionTransform" "transform-cancel" [] [];
    AddLayer "addLayer" "layer-add" [ctrl_shift(Key::N)] [];
    AddGroup "addGroup" "layer-add-group" [ctrl(Key::G)] [];
    AddGradientMap "addGradientMap" "layer-add-gradient-map" [] [];
    AddScreentone "addScreentone" "layer-add-screentone" [] [];
    AddHueSaturation "addHueSaturation" "layer-add-hue-saturation" [ctrl(Key::U)] [];
    AddBrightnessContrast "addBrightnessContrast" "layer-add-brightness-contrast" [] [];
    AddLevelCorrection "addLevelCorrection" "layer-add-level-correction" [] [];
    AddToneCurve "addToneCurve" "layer-add-tone-curve" [] [];
    AddColorBalance "addColorBalance" "layer-add-color-balance" [] [];
    AddGaussianBlur "addGaussianBlur" "layer-add-gaussian-blur" [] [];
    Ungroup "ungroup" "layer-ungroup" [ctrl_shift(Key::G)] [];
    DuplicateLayer "duplicateLayer" "layer-duplicate" [ctrl(Key::J)] [];
    MergeDown "mergeDown" "layer-merge" [ctrl(Key::E)] [];
    MergeVisible "mergeVisible" "layer-merge-visible" [] [];
    MergeVisibleNew "mergeVisibleNew" "layer-merge-visible-new" [] [];
    MergeSelected "mergeSelected" "layer-merge-selected" [] [];
    AddLayerMask "addLayerMask" "layer-mask-add" [] [];
    AddLayerMaskFromSelection "addLayerMaskFromSelection" "layer-mask-from-selection" [] [];
    ToggleLayerMask "toggleLayerMask" "layer-mask-toggle" [] [];
    InvertLayerMask "invertLayerMask" "layer-mask-invert" [] [];
    DeleteLayerMask "deleteLayerMask" "layer-mask-delete" [] [];
    LayerUp "moveLayerUp" "layer-up" [ctrl(Key::CloseBracket)] [];
    LayerDown "moveLayerDown" "layer-down" [ctrl(Key::OpenBracket)] [];
    ShowLayer "showLayer" "layer-show-hide" [plain(Key::H)] [];
    LockLayer "lockLayer" "layer-lock-unlock" [] [];
    DeleteLayer "deleteLayer" "layer-delete" [ctrl(Key::Delete)] [];
    Escape "escapeCanvas" "escape-canvas" [plain(Key::Escape)] [];
    ModifierSettings "modifierSettings" "settings-modifiers" [] [];
    LayerColor "layerColor" "layer-color" [] [];
    PickLayer "pickLayer" "shortcut-pick-layer" [] [];
    ShortcutSettings "shortcutSettings" "settings-shortcuts" [] [];
    SelectAbove "selectLayerAbove" "shortcut-layer-above" [] [];
    SelectBelow "selectLayerBelow" "shortcut-layer-below" [] [];
    ClipBelow "clipBelow" "clip" [] [];
    LessOpacity "lessOpacity" "shortcut-less-opacity" [] [];
    MoreOpacity "moreOpacity" "shortcut-more-opacity" [] [];
    LessDensity "lessDensity" "shortcut-less-density" [] [];
    MoreDensity "moreDensity" "shortcut-more-density" [] [];
    PreviousTool "previousTool" "shortcut-prev-tool" [] [];
    NextTool "nextTool" "shortcut-next-tool" [] [];
    MultipleReference "multipleReference" "shortcut-reference" [] [];
    RotateView "rotateViewTool" "shortcut-rotate" [] [];
    ZoomView "zoomViewTool" "shortcut-zoom" [] [];
    Settings "settings" "edit-settings" [ctrl(Key::Comma)] [];
    ZoomIn "zoomIn" "view-zoom-in" [ctrl(Key::Plus)] [ctrl(Key::Equals)];
    ZoomOut "zoomOut" "view-zoom-out" [ctrl(Key::Minus)] [];
    ActualPixels "actualSize" "view-actual-pixels" [ctrl(Key::Num1)] [];
    Fit "fit" "view-fit" [ctrl(Key::Num0)] [];
    // 2.2.13's `^` is a Japanese key, which egui knows only by where it is:
    // the US `=` key.
    TurnLeft "rotateCanvasLeft" "view-turn-left" [plain(Key::Minus)] [];
    TurnRight "rotateCanvasRight" "view-turn-right" [plain(Key::Equals)] [];
    ResetTurn "resetCanvasRotation" "view-turn-reset" [plain(Key::Num0)] [];
    Mirror "mirrorCanvas" "view-mirror" [plain(Key::M)] [];
    Symmetry "symmetryRuler" "view-symmetry" [ctrl(Key::Num2)] [];
    Animate "play" "view-animate" [plain(Key::P)] [];
    AnimationTools "animationTools" "view-animation-tools" [ctrl_shift(Key::A)] [];
    PreviousFrame "previousFrame" "frame-previous" [plain(Key::Comma)] [];
    NextFrame "nextFrame" "frame-next" [plain(Key::Period)] [];
    PreviousKey "previousKey" "key-previous" [shift(Key::Comma)] [];
    NextKey "nextKey" "key-next" [shift(Key::Period)] [];
    ToggleKey "toggleKey" "key-toggle" [plain(Key::K)] [];
    OnionSkin "onionSkin" "onion-skin" [plain(Key::O)] [];
    AnimationFolder "animationFolder" "animation-folder-make" [ctrl_alt(Key::F)] [];
    NewCel "newCel" "cel-new" [ctrl_alt(Key::N)] [];
    Pen "pen" "tool-pen" [] [];
    Brush "brush" "brush-airbrush" [plain(Key::B)] [];
    Eraser "eraser" "tool-eraser" [plain(Key::E)] [];
    Blend "blend" "tool-blend" [plain(Key::J)] [];
    Select "lasso" "tool-select" [plain(Key::L)] [];
    Wand "wand" "tool-wand" [plain(Key::W)] [];
    Fill "bucket" "tool-fill" [plain(Key::G)] [];
    Gradient "gradient" "tool-gradient" [shift(Key::G)] [];
    Text "text" "tool-text" [plain(Key::T)] [];
    Eyedropper "eyedropper" "tool-eyedropper" [plain(Key::I)] [];
    Shape "shape" "tool-shape" [plain(Key::U)] [];
    SymmetryRuler "symmetryRulerTool" "tool-symmetry" [plain(Key::R)] [];
    MoveLayer "moveLayer" "tool-move" [plain(Key::V)] [];
    SmallerBrush "smallerBrush" "brush-smaller" [plain(Key::OpenBracket)] [];
    LargerBrush "largerBrush" "brush-larger" [plain(Key::CloseBracket)] [];
    SwapColors "swapColors" "color-swap" [plain(Key::X)] [];
    TransparentColor "transparentColor" "color-transparent" [plain(Key::C)] [];
    Hand "hand" "canvas-hand" [] [];
    ImportTools "importToolPreset" "tools-import" [] [];
    ExportTools "exportToolPreset" "tools-export" [] [];
    NextTab "nextTab" "window-next-tab" [ctrl(Key::Tab)] [ctrl(Key::PageDown)];
    PreviousTab "previousTab" "window-previous-tab" [ctrl_shift(Key::Tab)] [ctrl(Key::PageUp)];
    AnimationBar "showTimeline" "window-animation-bar" [ctrl_shift(Key::T)] [];
    ToolSettings "toolSettings" "tool-settings" [plain(Key::F5)] [];
    WobbleDock "wobbleDock" "wobble-dock" [plain(Key::F3)] [];
    ColorDock "colorDock" "color-dock" [plain(Key::F6)] [];
    ColorHistory "colorHistory" "color-history" [plain(Key::F4)] [];
    Layers "layers" "layers" [plain(Key::F7)] [];
    Navigator "navigator" "navigator" [plain(Key::F8)] [];
    UndoHistory "undoHistory" "undo-history" [] [];
    SubView "subView" "subview" [] [];
    HidePanels "hidePanels" "window-hide-panels" [plain(Key::F11)] [];
    ResetLayout "resetPanelLayout" "window-reset-layout" [] [];
    CheckUpdates "checkForUpdates" "help-check-updates" [] [];
    Help "help" "help-contents" [plain(Key::F1)] [];
    About "about" "help-about" [] [];
}

/// The keys every action starts with, before the user changes any.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeySet {
    Ugurugu,
    #[default]
    ClipStudio,
}

impl KeySet {
    pub const ALL: [Self; 2] = [Self::ClipStudio, Self::Ugurugu];

    /// Its name in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Self::Ugurugu => "ugurugu",
            Self::ClipStudio => "clipStudioPaint",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|set| set.code() == code)
    }
}

impl Action {
    pub fn default_key(self, set: KeySet) -> Option<Chord> {
        match set {
            KeySet::Ugurugu => self.ugurugu_key(),
            KeySet::ClipStudio => self.clip_studio_key(),
        }
    }

    /// Further keys it answers to while no other action's key is the same.
    pub fn aliases(self, set: KeySet) -> &'static [Chord] {
        match set {
            KeySet::Ugurugu => self.ugurugu_aliases(),
            KeySet::ClipStudio => self.clip_studio_aliases(),
        }
    }

    /// Clip Studio Paint's default keys, from its user guide's tool, menu
    /// and optional shortcut pages. Where Clip Studio gives an action's
    /// Ugurugu key to something else, the action has none, so that no key
    /// does what a Clip Studio user does not expect; where it gives the key
    /// to nothing, the action keeps it (decisions.md section 9).
    fn clip_studio_key(self) -> Option<Chord> {
        use Action as A;
        match self {
            A::ModifierSettings => Some(Chord {shift:true,..ctrl_alt(Key::Y)}),
            A::MergeSelected => Some(alt_shift(Key::E)),
            A::LayerColor => Some(ctrl(Key::B)),
            A::PickLayer => Some(plain(Key::D)),
            A::ShortcutSettings => Some(Chord {shift:true,..ctrl_alt(Key::K)}),
            A::Pen => Some(plain(Key::P)),
            A::FreeTransform => Some(ctrl_shift(Key::T)),
            A::MergeVisible => Some(ctrl_shift(Key::E)),
            A::LessDensity => Some(ctrl_shift(Key::O)),
            A::MoreDensity => Some(ctrl_shift(Key::P)),
            A::HidePanels => Some(plain(Key::F11)),
            A::ClearOutside => Some(shift(Key::Delete)),
            A::SelectAbove => Some(alt(Key::CloseBracket)),
            A::SelectBelow => Some(alt(Key::OpenBracket)),
            A::ClipBelow => Some(ctrl_alt(Key::G)),
            A::LessOpacity => Some(ctrl(Key::OpenBracket)),
            A::MoreOpacity => Some(ctrl(Key::CloseBracket)),
            A::PreviousTool => Some(plain(Key::Comma)),
            A::NextTool => Some(plain(Key::Period)),
            A::MultipleReference => Some(plain(Key::Num0)),
            A::RotateView => Some(plain(Key::R)),
            A::ZoomView => Some(plain(Key::Slash)),
            A::ZoomIn => Some(ctrl(Key::Semicolon)),
            A::Reselect => Some(ctrl_shift(Key::D)),
            // @ on US and Korean keyboards.
            A::ResetDisplay => Some(ctrl_shift(Key::Num2)),
            A::Select => Some(plain(Key::M)),
            A::MoveLayer => Some(plain(Key::K)),
            A::Hand => Some(plain(Key::H)),
            A::Settings => Some(ctrl(Key::K)),
            A::ActualPixels => Some(ctrl_alt(Key::Num0)),
            // Brush density down and up.
            A::InsertImage | A::PixelMode
            // Merge visible layers.
            | A::Export
            // Free transform.
            | A::AnimationBar
            // Ink opacity down and up.
            | A::LayerUp | A::LayerDown
            // Erase, the hand, rotate, pen, object and selection tools,
            // move layer and the multiple-reference toggle.
            | A::DeleteLayer | A::ShowLayer | A::SymmetryRuler | A::Animate
            | A::OnionSkin | A::Mirror | A::ToggleKey | A::ResetTurn
            // The previous and next sub tool.
            | A::PreviousFrame | A::NextFrame
            // Cut, copy and paste's further keys.
            | A::WobbleDock | A::ColorHistory => None,
            _ => self.ugurugu_key(),
        }
    }

    fn clip_studio_aliases(self) -> &'static [Chord] {
        use Action as A;
        match self {
            A::SaveAs => const { &[alt_shift(Key::S), ctrl_alt(Key::S)] },
            // Alt+Backspace fills.
            A::Undo => &[],
            A::Cut => const { &[plain(Key::F2)] },
            A::Copy => const { &[plain(Key::F3), ctrl(Key::Insert)] },
            A::Paste => const { &[plain(Key::F4), shift(Key::Insert)] },
            A::ClearOutside => const { &[shift(Key::Backspace)] },
            A::DeleteSelected => {
                const {
                    &[
                        plain(Key::Backspace),
                        ctrl(Key::Delete),
                        ctrl(Key::Backspace),
                    ]
                }
            }
            A::FillSelection => const { &[alt(Key::Backspace)] },
            A::InvertSelection => const { &[shift(Key::F7)] },
            A::ZoomIn => const { &[ctrl(Key::Plus), ctrl(Key::Equals)] },
            A::TurnRight => const { &[shift(Key::Num6)] },
            _ => self.ugurugu_aliases(),
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|action| action.id() == id)
    }

    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

/// The keys the user changed, as kept in the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shortcuts {
    /// What the keys not changed are.
    set: KeySet,
    /// `None` for an action whose key was cleared.
    changed: BTreeMap<Action, Option<Chord>>,
    /// Actions this version does not have, written back as they were.
    unknown: Map<String, Value>,
}

impl Shortcuts {
    pub fn key(&self, action: Action) -> Option<Chord> {
        self.changed
            .get(&action)
            .copied()
            .unwrap_or_else(|| action.default_key(self.set))
    }

    pub fn in_set(set: KeySet) -> Self {
        Self {
            set,
            ..Self::default()
        }
    }

    pub fn set(&self) -> KeySet {
        self.set
    }

    /// Starts from `set`'s keys, keeping each key the user chose, also one
    /// that is `set`'s own: going back to the other set needs it.
    pub fn choose_set(&mut self, set: KeySet) {
        self.set = set;
    }

    /// Gives `action` the key `key`, or nothing for `None`. Refuses a key
    /// another action has as its primary key, returning that action; hardcoded
    /// aliases yield to explicit assignments in `Keymap::new`.
    pub fn assign(&mut self, action: Action, key: Option<Chord>) -> Result<(), Action> {
        if let Some(key) = key {
            let keymap = Keymap::new(self);
            if let Some(holder) = Action::ALL
                .iter()
                .copied()
                .find(|&other| other != action && keymap.key(other) == Some(key))
            {
                return Err(holder);
            }
        }
        if key == action.default_key(self.set) {
            self.changed.remove(&action);
        } else {
            self.changed.insert(action, key);
        }
        Ok(())
    }

    /// Every key back to its default; actions this version does not know
    /// stay, as the rest of the settings' unknown keys do.
    pub fn restored(&self) -> Self {
        Self {
            unknown: self.unknown.clone(),
            ..Self::default()
        }
    }

    pub fn has_overrides(&self) -> bool {
        !self.changed.is_empty()
    }

    /// Resets only shortcut overrides, keeping the active key set.
    pub fn reset_overrides(&mut self) {
        self.changed.clear();
    }

    /// The keys kept in the settings, changed from `set`'s.
    pub fn parse(value: &Value, set: KeySet) -> Self {
        let mut shortcuts = Self::in_set(set);
        let Some(object) = value.as_object() else {
            tracing::warn!(%value, "the shortcuts in the settings are not an object");
            return shortcuts;
        };
        for (id, text) in object {
            let Some(action) = Action::from_id(id) else {
                shortcuts.unknown.insert(id.clone(), text.clone());
                continue;
            };
            match text.as_str() {
                Some("") => {
                    shortcuts.changed.insert(action, None);
                }
                // Kept also when it is `set`'s own, as `choose_set` keeps it.
                Some(text) => match Chord::parse(text).filter(|chord| chord.assignable()) {
                    Some(chord) => {
                        shortcuts.changed.insert(action, Some(chord));
                    }
                    None => tracing::warn!(id, text, "a shortcut in the settings is not a key"),
                },
                None => tracing::warn!(id, %text, "a shortcut in the settings is not text"),
            }
        }
        shortcuts
    }

    /// `None` when nothing was changed, so the file leaves the key out.
    pub fn to_json(&self) -> Option<Value> {
        if self.changed.is_empty() && self.unknown.is_empty() {
            return None;
        }
        let mut object = self.unknown.clone();
        for (action, key) in &self.changed {
            let text = key.map(Chord::text).unwrap_or_default();
            object.insert(action.id().to_owned(), text.into());
        }
        Some(Value::Object(object))
    }
}

/// Which action each key runs.
pub struct Keymap {
    shared_fill: bool,
    shared_shape: bool,
    set: KeySet,
    primary: Vec<Option<Chord>>,
    actions: HashMap<Chord, Action>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::new(&Shortcuts::default())
    }
}

impl Keymap {
    /// A key held by two actions goes to the one it was chosen for over a
    /// default, so that a default a new version adds does not take a key
    /// chosen before; between two chosen, as a settings file edited by hand
    /// may have, or two defaults, to the first in `Action::ALL`. An alias
    /// goes to the first action naming it while no action has it as its key.
    pub fn new(shortcuts: &Shortcuts) -> Self {
        let mut primary = vec![None; Action::ALL.len()];
        let mut actions: HashMap<Chord, Action> = HashMap::new();
        let (chosen, defaults): (Vec<Action>, Vec<Action>) = Action::ALL
            .iter()
            .partition(|action| shortcuts.changed.contains_key(action));
        for action in chosen.into_iter().chain(defaults) {
            let Some(key) = shortcuts.key(action) else {
                continue;
            };
            if let Some(holder) = actions.get(&key) {
                tracing::warn!(
                    key = key.text(),
                    kept = holder.id(),
                    dropped = action.id(),
                    "two actions have the same shortcut"
                );
                continue;
            }
            primary[action.index()] = Some(key);
            actions.insert(key, action);
        }
        for &action in Action::ALL {
            for &alias in action.aliases(shortcuts.set) {
                actions.entry(alias).or_insert(action);
            }
        }
        Self {
            primary,
            actions,
            set: shortcuts.set,
            shared_shape: shortcuts.set == KeySet::ClipStudio
                && !shortcuts.changed.contains_key(&Action::Shape)
                && !shortcuts.changed.contains_key(&Action::SymmetryRuler),
            shared_fill: shortcuts.set == KeySet::ClipStudio
                && !shortcuts.changed.contains_key(&Action::Fill)
                && !shortcuts.changed.contains_key(&Action::Gradient),
        }
    }

    pub fn key(&self, action: Action) -> Option<Chord> {
        self.primary[action.index()]
    }

    /// The key as menus show it, or nothing.
    pub fn text(&self, action: Action) -> String {
        self.key(action).map(Chord::shown).unwrap_or_default()
    }

    /// Include only aliases that survived the user's overrides.
    pub fn bindings(&self, action: Action) -> String {
        let primary = self.key(action);
        let shared = match action {
            Action::Gradient if self.cycles_fill(plain(Key::G)) => Some(plain(Key::G)),
            Action::SymmetryRuler if self.cycles_shape(plain(Key::U)) => Some(plain(Key::U)),
            Action::HidePanels if self.canvas_tab() => Some(plain(Key::Tab)),
            _ => None,
        };
        primary
            .into_iter()
            .chain(shared)
            .chain(
                action
                    .aliases(self.set)
                    .iter()
                    .copied()
                    .filter(|&key| Some(key) != primary && self.action(key) == Some(action)),
            )
            .map(Chord::shown)
            .collect::<Vec<_>>()
            .join(" / ")
    }

    pub fn canvas_tab(&self) -> bool {
        self.set == KeySet::ClipStudio && self.key(Action::HidePanels) == Some(plain(Key::F11))
    }

    pub fn clip_studio(&self) -> bool {
        self.set == KeySet::ClipStudio
    }

    pub fn cycles_shape(&self, key: Chord) -> bool {
        self.shared_shape && key == plain(Key::U) && self.action(key) == Some(Action::Shape)
    }

    pub fn cycles_fill(&self, key: Chord) -> bool {
        self.shared_fill && key == plain(Key::G) && self.action(key) == Some(Action::Fill)
    }

    pub fn action(&self, key: Chord) -> Option<Action> {
        self.actions.get(&key).copied().or_else(|| {
            // Some layouts require Shift to type these symbols.
            if key.shift && matches!(key.key, Key::Slash | Key::Semicolon) {
                self.actions
                    .get(&Chord {
                        shift: false,
                        ..key
                    })
                    .copied()
            } else {
                None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_key_is_written_and_read_as_ctrl_comma() {
        let key = Shortcuts::in_set(KeySet::Ugurugu)
            .key(Action::Settings)
            .unwrap();
        assert_eq!(key.text(), "Ctrl+,");
        assert_eq!(Chord::parse(&key.text()), Some(key));
    }

    #[test]
    fn alt_alone_goes_to_the_menus_and_anything_between_cancels_it() {
        use winit::keyboard::{Key as Logical, NamedKey};
        let alt = Logical::Named(NamedKey::Alt);
        let e = Logical::Character("e".into());
        let mut tap = AltTap::default();
        assert!(!tap.key(&alt, true, false));
        assert!(!tap.key(&alt, true, true));
        assert!(tap.key(&alt, false, false));
        // Alt+E opens the Edit menu itself.
        tap.key(&alt, true, false);
        tap.key(&e, true, false);
        tap.key(&e, false, false);
        assert!(!tap.key(&alt, false, false));
        tap.key(&alt, true, false);
        tap.cancel();
        assert!(!tap.key(&alt, false, false));
        // A release without a press, as after switching windows with Alt+Tab.
        assert!(!tap.key(&alt, false, false));
    }

    #[test]
    fn every_action_has_its_own_name_and_default_key() {
        let mut ids: Vec<&str> = Action::ALL.iter().map(|action| action.id()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Action::ALL.len());
        for set in KeySet::ALL {
            let keymap = Keymap::new(&Shortcuts::in_set(set));
            for &action in Action::ALL {
                let default = action.default_key(set);
                assert_eq!(keymap.key(action), default, "{set:?} {action:?}");
                assert_eq!(Action::from_id(action.id()), Some(action));
                for &key in default.iter().chain(action.aliases(set)) {
                    assert!(key.assignable(), "{action:?} {}", key.text());
                    assert_eq!(Chord::parse(&key.text()), Some(key), "{action:?}");
                    assert_eq!(keymap.action(key), Some(action), "{set:?} {}", key.text());
                }
            }
            assert_eq!(KeySet::from_code(set.code()), Some(set));
        }
    }

    #[test]
    fn the_clip_studio_set_has_its_keys_and_leaves_its_other_keys_unused() {
        let keymap = Keymap::new(&Shortcuts::in_set(KeySet::ClipStudio));
        for (key, action) in [
            (ctrl(Key::B), Some(Action::LayerColor)),
            (alt_shift(Key::E), Some(Action::MergeSelected)),
            (plain(Key::D), Some(Action::PickLayer)),
            (
                Chord {
                    shift: true,
                    ..ctrl_alt(Key::Y)
                },
                Some(Action::ModifierSettings),
            ),
            (plain(Key::M), Some(Action::Select)),
            (plain(Key::G), Some(Action::Fill)),
            (shift(Key::G), Some(Action::Gradient)),
            (plain(Key::W), Some(Action::Wand)),
            (plain(Key::I), Some(Action::Eyedropper)),
            (plain(Key::E), Some(Action::Eraser)),
            (plain(Key::OpenBracket), Some(Action::SmallerBrush)),
            (plain(Key::CloseBracket), Some(Action::LargerBrush)),
            (plain(Key::C), Some(Action::TransparentColor)),
            (plain(Key::X), Some(Action::SwapColors)),
            (plain(Key::Delete), Some(Action::DeleteSelected)),
            (plain(Key::F2), Some(Action::Cut)),
            (plain(Key::F4), Some(Action::Paste)),
            (ctrl(Key::Tab), Some(Action::NextTab)),
            (ctrl_shift(Key::Tab), Some(Action::PreviousTab)),
            (plain(Key::K), Some(Action::MoveLayer)),
            (plain(Key::H), Some(Action::Hand)),
            (plain(Key::P), Some(Action::Pen)),
            (plain(Key::B), Some(Action::Brush)),
            (ctrl(Key::K), Some(Action::Settings)),
            (ctrl_alt(Key::Num0), Some(Action::ActualPixels)),
            (ctrl(Key::Num0), Some(Action::Fit)),
            (ctrl(Key::E), Some(Action::MergeDown)),
            (plain(Key::F3), Some(Action::Copy)),
            (ctrl(Key::Delete), Some(Action::DeleteSelected)),
            (alt(Key::Backspace), Some(Action::FillSelection)),
            (shift(Key::F7), Some(Action::InvertSelection)),
            (ctrl(Key::Semicolon), Some(Action::ZoomIn)),
            (alt_shift(Key::S), Some(Action::SaveAs)),
            (ctrl(Key::J), Some(Action::DuplicateLayer)),
            (plain(Key::O), None),
            (plain(Key::R), Some(Action::RotateView)),
            (plain(Key::L), None),
            (plain(Key::Num0), Some(Action::MultipleReference)),
            (plain(Key::Comma), Some(Action::PreviousTool)),
            (ctrl(Key::OpenBracket), Some(Action::LessOpacity)),
            (ctrl(Key::Num2), Some(Action::Symmetry)),
            (ctrl_shift(Key::D), Some(Action::Reselect)),
            (ctrl_shift(Key::Num2), Some(Action::ResetDisplay)),
            (shift(Key::Num6), Some(Action::TurnRight)),
            (plain(Key::Slash), Some(Action::ZoomView)),
            (ctrl_alt(Key::G), Some(Action::ClipBelow)),
            (ctrl(Key::Num1), None),
            (ctrl_shift(Key::E), Some(Action::MergeVisible)),
            (ctrl_shift(Key::T), Some(Action::FreeTransform)),
            (shift(Key::Delete), Some(Action::ClearOutside)),
        ] {
            assert_eq!(keymap.action(key), action, "{}", key.text());
        }
        assert_eq!(keymap.key(Action::Animate), None);
        assert_eq!(Keymap::default().key(Action::Hand), Some(plain(Key::H)));
        assert_eq!(KeySet::default(), KeySet::ClipStudio);
        assert!(keymap.cycles_fill(plain(Key::G)));
        assert_eq!(
            keymap.bindings(Action::Gradient),
            format!("{} / G", shift(Key::G).shown())
        );
    }

    #[test]
    fn choosing_a_set_keeps_the_keys_chosen() {
        let mut shortcuts = Shortcuts::in_set(KeySet::Ugurugu);
        shortcuts.assign(Action::Fit, Some(plain(Key::F))).unwrap();
        shortcuts.assign(Action::Mirror, None).unwrap();
        shortcuts.assign(Action::ShowLayer, None).unwrap();
        shortcuts
            .assign(Action::Select, Some(plain(Key::M)))
            .unwrap();
        shortcuts
            .assign(Action::Brush, Some(plain(Key::H)))
            .unwrap();
        shortcuts.choose_set(KeySet::ClipStudio);
        assert_eq!(shortcuts.set(), KeySet::ClipStudio);
        assert_eq!(shortcuts.key(Action::Fit), Some(plain(Key::F)));
        let keymap = Keymap::new(&shortcuts);
        assert_eq!(keymap.action(plain(Key::H)), Some(Action::Brush));
        assert_eq!(keymap.key(Action::Hand), None);
        // Kept though they are Clip Studio's own keys, through the file too,
        // so that going back to Ugurugu's keys finds them.
        let json = shortcuts.to_json().unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "fit": "F",
                "mirrorCanvas": "",
                "showLayer": "",
                "lasso": "M",
                "brush": "H",
            })
        );
        let mut read = Shortcuts::parse(&json, KeySet::ClipStudio);
        assert_eq!(read, shortcuts);
        read.choose_set(KeySet::Ugurugu);
        let keymap = Keymap::new(&read);
        assert_eq!(keymap.action(plain(Key::M)), Some(Action::Select));
        assert_eq!(keymap.key(Action::Mirror), None);
        assert_eq!(keymap.key(Action::ShowLayer), None);
        assert_eq!(keymap.action(plain(Key::L)), None);
        // The set is restored with the keys.
        assert_eq!(shortcuts.restored(), Shortcuts::default());
    }

    #[test]
    fn keys_are_written_as_2_2_13_writes_them_and_read_back() {
        for (chord, text) in [
            (ctrl_shift(Key::S), "Ctrl+Shift+S"),
            (ctrl(Key::Plus), "Ctrl++"),
            (ctrl(Key::Minus), "Ctrl+-"),
            (ctrl(Key::Equals), "Ctrl+="),
            (alt(Key::Delete), "Alt+Delete"),
            (plain(Key::Escape), "Esc"),
            (ctrl(Key::Num1), "Ctrl+1"),
            (plain(Key::F5), "F5"),
            (alt(Key::Backspace), "Alt+Backspace"),
            (plain(Key::OpenBracket), "["),
            (plain(Key::CloseBracket), "]"),
            (ctrl(Key::OpenBracket), "Ctrl+["),
            (ctrl(Key::CloseBracket), "Ctrl+]"),
            (ctrl(Key::Delete), "Ctrl+Delete"),
            (ctrl(Key::Num2), "Ctrl+2"),
            (plain(Key::Num0), "0"),
            (shift(Key::H), "Shift+H"),
            (ctrl_alt(Key::E), "Ctrl+Alt+E"),
            (ctrl_alt(Key::N), "Ctrl+Alt+N"),
        ] {
            assert_eq!(chord.text(), text);
            assert_eq!(Chord::parse(text), Some(chord), "{text}");
        }
        assert_eq!(Chord::parse("ctrl+shift+s"), Some(ctrl_shift(Key::S)));
        assert_eq!(Chord::parse("Shift+Del"), Some(shift(Key::Delete)));
        assert_eq!(Chord::parse("Return"), Some(plain(Key::Enter)));
        assert_eq!(Chord::parse("Ctrl+Shift++"), Some(ctrl(Key::Plus)));
        for wrong in ["", "Ctrl+", "Hyper+A", "Ctrl+Nothing", "+A"] {
            assert_eq!(Chord::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn modifiers_must_match_exactly() {
        let keymap = Keymap::default();
        let pressed = |modifiers, key| keymap.action(Chord::new(modifiers, key));
        let command_shift = egui::Modifiers::COMMAND | egui::Modifiers::SHIFT;
        assert_eq!(
            pressed(egui::Modifiers::COMMAND, Key::Z),
            Some(Action::Undo)
        );
        assert_eq!(pressed(command_shift, Key::Z), Some(Action::Redo));
        assert_eq!(
            pressed(egui::Modifiers::COMMAND, Key::T),
            Some(Action::Transform)
        );
        assert_eq!(pressed(command_shift, Key::T), Some(Action::FreeTransform));
        assert_eq!(pressed(egui::Modifiers::SHIFT, Key::B), None);
        assert_eq!(
            pressed(egui::Modifiers::ALT, Key::Delete),
            Some(Action::FillSelection)
        );
        // `+` takes Shift on a US keyboard and not on others.
        assert_eq!(pressed(command_shift, Key::Plus), Some(Action::ZoomIn));
    }

    #[test]
    fn a_key_another_action_answers_to_is_refused() {
        let mut shortcuts = Shortcuts::default();
        assert_eq!(
            shortcuts.assign(Action::Fit, Some(ctrl(Key::N))),
            Err(Action::New)
        );
        assert_eq!(shortcuts, Shortcuts::default());
        // An alias yields to an explicit assignment so users can bind keys
        // such as P or F2 without being blocked by uneditable aliases.
        assert_eq!(
            shortcuts.assign(Action::Fit, Some(ctrl(Key::Equals))),
            Ok(())
        );
        assert_eq!(
            Keymap::new(&shortcuts).action(ctrl(Key::Equals)),
            Some(Action::Fit)
        );
        shortcuts
            .assign(Action::Fit, Action::Fit.default_key(shortcuts.set()))
            .unwrap();
        // Its own key and alias are not a conflict.
        assert_eq!(
            shortcuts.assign(Action::ZoomIn, Some(ctrl(Key::Equals))),
            Ok(())
        );
        assert_eq!(shortcuts.key(Action::ZoomIn), Some(ctrl(Key::Equals)));
        // Freed by clearing it, a key can be given to another action.
        assert_eq!(shortcuts.assign(Action::New, None), Ok(()));
        assert_eq!(shortcuts.assign(Action::Fit, Some(ctrl(Key::N))), Ok(()));
        let keymap = Keymap::new(&shortcuts);
        assert_eq!(keymap.action(ctrl(Key::N)), Some(Action::Fit));
        assert_eq!(keymap.key(Action::New), None);
        assert_eq!(keymap.text(Action::New), "");
    }

    #[test]
    fn an_action_s_key_wins_over_another_s_alias() {
        let shortcuts = Shortcuts::parse(
            &serde_json::json!({"play": "Ctrl+Shift+Z"}),
            KeySet::Ugurugu,
        );
        let keymap = Keymap::new(&shortcuts);
        assert_eq!(keymap.action(ctrl_shift(Key::Z)), Some(Action::Animate));
        assert_eq!(keymap.bindings(Action::Redo), ctrl(Key::Y).shown());
        assert_eq!(keymap.action(ctrl(Key::Y)), Some(Action::Redo));
        // Assigning an alias key directly also succeeds and wins over the alias.
        let mut shortcuts = Shortcuts::in_set(KeySet::ClipStudio);
        shortcuts
            .assign(Action::Animate, Some(plain(Key::F2)))
            .unwrap();
        assert_eq!(
            Keymap::new(&shortcuts).action(plain(Key::F2)),
            Some(Action::Animate)
        );
        // ISO keyboards where `/` or `;` require Shift still match their chords.
        let keymap = Keymap::new(&Shortcuts::in_set(KeySet::ClipStudio));
        assert_eq!(
            keymap.action(Chord::new(egui::Modifiers::SHIFT, Key::Slash)),
            Some(Action::ZoomView)
        );
        assert_eq!(
            keymap.action(Chord::new(
                egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                Key::Semicolon
            )),
            Some(Action::ZoomIn)
        );
    }

    #[test]
    fn only_changed_keys_are_kept_and_read_back() {
        let mut shortcuts = Shortcuts::in_set(KeySet::Ugurugu);
        assert_eq!(shortcuts.to_json(), None);
        shortcuts.assign(Action::Fit, Some(plain(Key::F))).unwrap();
        shortcuts.assign(Action::Animate, None).unwrap();
        shortcuts.assign(Action::Undo, Some(ctrl(Key::Z))).unwrap();
        let json = shortcuts.to_json().unwrap();
        assert_eq!(json, serde_json::json!({"fit": "F", "play": ""}));
        assert_eq!(Shortcuts::parse(&json, KeySet::Ugurugu), shortcuts);
        // Back to the default, it is left out again.
        shortcuts
            .assign(Action::Fit, Some(ctrl(Key::Num0)))
            .unwrap();
        shortcuts
            .assign(Action::Animate, Some(plain(Key::P)))
            .unwrap();
        assert_eq!(shortcuts.to_json(), None);
    }

    #[test]
    fn unknown_shortcuts_survive_reset_without_enabling_it() {
        let data = serde_json::json!({"futureAction":"Ctrl+M"});
        let mut keys = Shortcuts::parse(&data, KeySet::Ugurugu);
        keys.reset_overrides();
        assert!(!keys.has_overrides());
        assert_eq!(keys.to_json(), Some(data));
    }

    #[test]
    fn unreadable_keys_fall_back_alone_and_unknown_actions_stay() {
        let shortcuts = Shortcuts::parse(
            &serde_json::json!({
            "fit": "Ctrl+Nothing",
            "zoomIn": 3,
            "play": "Space",
            "save": "Ctrl+S",
            "brush": "N",
            "morphCanvas": "Ctrl+M",
            }),
            KeySet::Ugurugu,
        );
        assert_eq!(shortcuts.key(Action::Fit), Some(ctrl(Key::Num0)));
        assert_eq!(shortcuts.key(Action::ZoomIn), Some(ctrl(Key::Plus)));
        assert_eq!(shortcuts.key(Action::Animate), Some(plain(Key::P)));
        assert_eq!(shortcuts.key(Action::Brush), Some(plain(Key::N)));
        assert_eq!(
            shortcuts.to_json().unwrap(),
            serde_json::json!({"save": "Ctrl+S", "brush": "N", "morphCanvas": "Ctrl+M"})
        );
        assert_eq!(
            shortcuts.restored().to_json().unwrap(),
            serde_json::json!({"morphCanvas": "Ctrl+M"})
        );
        assert_eq!(
            Shortcuts::parse(&serde_json::json!([1]), KeySet::Ugurugu),
            Shortcuts::in_set(KeySet::Ugurugu)
        );
    }

    #[test]
    fn a_key_given_twice_by_hand_stays_with_the_first_action() {
        let shortcuts = Shortcuts::parse(
            &serde_json::json!({"brush": "Ctrl+N", "eraser": "Ctrl+N"}),
            KeySet::Ugurugu,
        );
        let keymap = Keymap::new(&shortcuts);
        assert_eq!(keymap.action(ctrl(Key::N)), Some(Action::Brush));
        assert_eq!(keymap.key(Action::Eraser), None);
        assert_eq!(keymap.key(Action::New), None);
        assert_eq!(keymap.action(plain(Key::B)), None);
    }

    #[test]
    fn a_key_chosen_before_a_new_default_takes_it_stays_chosen() {
        // U, given to the shape tool in 3.1.0, chosen for an action in 3.0.
        let shortcuts = Shortcuts::parse(
            &serde_json::json!({"exportToolPreset": "U"}),
            KeySet::Ugurugu,
        );
        let keymap = Keymap::new(&shortcuts);
        assert_eq!(keymap.action(plain(Key::U)), Some(Action::ExportTools));
        assert_eq!(keymap.key(Action::Shape), None);
    }

    #[test]
    fn clipboard_chords_are_found_as_egui_winit_finds_them() {
        use winit::keyboard::{Key as Logical, KeyCode, ModifiersState, NamedKey, PhysicalKey};
        let character = |text: &str| Logical::Character(text.into());
        let code = PhysicalKey::Code;
        let control = ModifiersState::CONTROL;
        let command = ModifiersState::SUPER;
        let shift_held = ModifiersState::SHIFT;
        let delete = Logical::Named(NamedKey::Delete);
        let insert = Logical::Named(NamedKey::Insert);
        let on_windows = |logical: &Logical, physical, modifiers| {
            clipboard_chord_on(true, false, logical, code(physical), modifiers)
        };
        for (logical, physical, modifiers, chord) in [
            (character("c"), KeyCode::KeyC, control, Some(ctrl(Key::C))),
            (
                character("c"),
                KeyCode::KeyC,
                control | ModifiersState::ALT,
                Some(ctrl_alt(Key::C)),
            ),
            (
                character("v"),
                KeyCode::KeyV,
                control | shift_held,
                Some(ctrl_shift(Key::V)),
            ),
            (
                delete.clone(),
                KeyCode::Delete,
                shift_held,
                Some(shift(Key::Delete)),
            ),
            (
                insert.clone(),
                KeyCode::Insert,
                control,
                Some(ctrl(Key::Insert)),
            ),
            // A layout whose letters are not Latin falls back on the place.
            (
                character("\u{314a}"),
                KeyCode::KeyC,
                control,
                Some(ctrl(Key::C)),
            ),
            // Keys egui-winit passes on as keys.
            (character("c"), KeyCode::KeyC, ModifiersState::empty(), None),
            (delete.clone(), KeyCode::Delete, ModifiersState::ALT, None),
            (character("z"), KeyCode::KeyZ, control, None),
            (character("c"), KeyCode::KeyC, command, None),
        ] {
            assert_eq!(
                on_windows(&logical, physical, modifiers),
                chord,
                "{logical:?}"
            );
        }

        let on_macos = |logical: &Logical, physical, modifiers| {
            clipboard_chord_on(false, true, logical, code(physical), modifiers)
        };
        let on_linux = |logical: &Logical, physical, modifiers| {
            clipboard_chord_on(false, false, logical, code(physical), modifiers)
        };
        let c = character("c");
        assert_eq!(on_macos(&c, KeyCode::KeyC, command), Some(ctrl(Key::C)));
        assert_eq!(
            on_macos(&character("x"), KeyCode::KeyX, command | shift_held),
            Some(ctrl_shift(Key::X))
        );
        // Control+C reaches egui on macOS as a key, which is a shortcut.
        assert_eq!(on_macos(&c, KeyCode::KeyC, control), None);
        assert_eq!(on_linux(&c, KeyCode::KeyC, control), Some(ctrl(Key::C)));
        assert_eq!(on_linux(&c, KeyCode::KeyC, command), None);
        for macos in [false, true] {
            for (logical, physical, modifiers) in [
                (&delete, KeyCode::Delete, shift_held),
                (&insert, KeyCode::Insert, control),
                (&insert, KeyCode::Insert, shift_held),
            ] {
                assert_eq!(
                    clipboard_chord_on(false, macos, logical, code(physical), modifiers),
                    None
                );
            }
        }
        #[cfg(not(windows))]
        assert_eq!(
            clipboard_chord(&insert, code(KeyCode::Insert), shift_held),
            None
        );
    }

    #[test]
    fn menus_on_macos_show_keys_as_its_own_menus_do() {
        for (chord, text) in [
            (ctrl(Key::S), "⌘S"),
            (ctrl_shift(Key::S), "⇧⌘S"),
            (ctrl_alt(Key::E), "⌥⌘E"),
            (alt(Key::Backspace), "⌥⌫"),
            (plain(Key::Delete), "⌦"),
            (ctrl(Key::Tab), "⌃⇥"),
            (ctrl_shift(Key::Tab), "⌃⇧⇥"),
            (plain(Key::Escape), "⎋"),
            (ctrl(Key::Plus), "⌘+"),
            (ctrl(Key::Semicolon), "⌘;"),
            (plain(Key::Slash), "/"),
            (plain(Key::F1), "F1"),
            (shift(Key::Comma), "⇧,"),
        ] {
            assert_eq!(chord.mac_text(), text);
        }
        assert_eq!(ctrl(Key::Semicolon).text(), "Ctrl+;");
        assert_eq!(plain(Key::Slash).text(), "/");
        assert_eq!(Chord::parse("Ctrl+;"), Some(ctrl(Key::Semicolon)));
        assert_eq!(Chord::parse("Ctrl+Semicolon"), Some(ctrl(Key::Semicolon)));
        assert_eq!(Chord::parse("/"), Some(plain(Key::Slash)));
        assert_eq!(Chord::parse("Slash"), Some(plain(Key::Slash)));
        let shown = Keymap::default().text(Action::SaveAs);
        if cfg!(target_os = "macos") {
            assert_eq!(shown, "⇧⌘S");
        } else {
            assert_eq!(shown, "Ctrl+Shift+S");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn menu_items_get_the_key_and_modifiers_macos_expects() {
        let key = ctrl_shift(Key::S).menu_key();
        assert_eq!(key.key, "s");
        assert!(key.command && key.shift && !key.control && !key.option);
        // The system has ⌘Tab.
        let tab = ctrl(Key::Tab).menu_key();
        assert_eq!(tab.key, "\t");
        assert!(tab.control && !tab.command);
        assert_eq!(plain(Key::F1).menu_key().key, "\u{f704}");
        assert_eq!(plain(Key::F12).menu_key().key, "\u{f70f}");
        assert_eq!(plain(Key::Delete).menu_key().key, "\u{f728}");
        assert_eq!(ctrl(Key::Minus).menu_key().key, "-");
        assert_eq!(ctrl(Key::Comma).menu_key().key, ",");
        assert_eq!(ctrl(Key::Semicolon).menu_key().key, ";");
        assert_eq!(plain(Key::Slash).menu_key().key, "/");
        assert_eq!(ctrl(Key::Num1).menu_key().key, "1");
    }

    #[test]
    fn command_and_control_are_both_the_shortcut_modifier_on_macos() {
        // egui-winit on macOS: ⌘ sets `mac_cmd` and `command`, Control `ctrl`.
        let cmd = egui::Modifiers::MAC_CMD | egui::Modifiers::COMMAND;
        let keymap = Keymap::default();
        assert_eq!(keymap.action(Chord::new(cmd, Key::S)), Some(Action::Save));
        assert_eq!(
            keymap.action(Chord::new(egui::Modifiers::CTRL, Key::Tab)),
            Some(Action::NextTab)
        );
        assert!(!primary(egui::Modifiers::ALT | egui::Modifiers::SHIFT));
    }

    #[test]
    fn space_and_tab_without_ctrl_cannot_be_given() {
        assert!(!plain(Key::Space).assignable());
        assert!(!ctrl(Key::Space).assignable());
        assert!(!shift(Key::Tab).assignable());
        assert!(ctrl(Key::Tab).assignable());
        assert!(ctrl_shift(Key::Tab).assignable());
        assert!(!ctrl(Key::ControlLeft).assignable());
        assert!(!shift(Key::ShiftRight).assignable());
        assert!(plain(Key::F2).assignable());
    }

    #[test]
    fn explicit_shifted_punctuation_survives_settings_and_wins_over_layout_fallback() {
        let input = serde_json::json!({"fit":"Shift+/","play":"Ctrl+Shift+;"});
        let shortcuts = Shortcuts::parse(&input, KeySet::ClipStudio);
        assert_eq!(shortcuts.to_json(), Some(input));
        let keys = Keymap::new(&shortcuts);
        assert_eq!(
            keys.action(Chord::new(egui::Modifiers::SHIFT, Key::Slash)),
            Some(Action::Fit)
        );
        assert_eq!(
            keys.action(ctrl_shift(Key::Semicolon)),
            Some(Action::Animate)
        );
        assert_eq!(keys.action(plain(Key::Slash)), Some(Action::ZoomView));
    }

    #[test]
    fn assign_respects_shadowed_default_keys_after_switching_keysets() {
        let mut shortcuts = Shortcuts::default();
        shortcuts.choose_set(KeySet::Ugurugu);
        // Customize MoveLayer to Ctrl+K in Ugurugu, then switch to ClipStudio
        // where Settings defaults to Ctrl+K (now shadowed by MoveLayer's choice).
        shortcuts
            .assign(Action::MoveLayer, Some(ctrl(Key::K)))
            .unwrap();
        shortcuts.choose_set(KeySet::ClipStudio);
        // Re-confirming MoveLayer's own key succeeds; another action conflicts
        // with MoveLayer (the active holder), not the shadowed Settings default.
        assert_eq!(
            shortcuts.assign(Action::MoveLayer, Some(ctrl(Key::K))),
            Ok(())
        );
        assert_eq!(
            shortcuts.assign(Action::Fit, Some(ctrl(Key::K))),
            Err(Action::MoveLayer)
        );
    }
}
