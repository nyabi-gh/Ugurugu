// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Layer keyframes and animation folders.
//!
//! A layer or group with keys is moved, turned, scaled and flipped on each
//! frame by the pose its keys give that frame; between keys the pose is
//! eased from one key to the next, and after the last key it eases towards
//! the first one a cycle later, so the animation loops. A group's pose
//! applies to every layer in it, after their own.
//!
//! A group with exposures is an animation folder: on each frame only the
//! child exposed then is shown. An exposure holds until the next one, and
//! the frames before the first exposure hold the last one.

use crate::document::{Document, Group, Layer, LayerId, LayerKind};
use crate::ops::Affine;

pub mod limits {
    /// Pixels a key may move a layer, and where its pivot may be.
    pub const OFFSET: f64 = 32_767.0;
    pub const SCALE: std::ops::RangeInclusive<f64> = 0.05..=20.0;
    /// Degrees either way.
    pub const ROTATION: f64 = 3_600.0;
}

/// How a pose eases from a key to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ease {
    #[default]
    Linear,
    /// Slow at both ends (smoothstep).
    Smooth,
    /// Stays until the next key.
    Hold,
}

/// Where a layer is on a frame, relative to where it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Document pixels.
    pub offset: [f64; 2],
    /// Degrees, clockwise on screen.
    pub rotation: f64,
    /// The same both ways; 1 is the drawn size.
    pub scale: f64,
    /// Mirrored left to right.
    pub flip: bool,
    /// Multiplies the layer's own opacity; 1 shows it as it is.
    pub opacity: f64,
}

impl Pose {
    pub const REST: Self = Self {
        offset: [0.0, 0.0],
        rotation: 0.0,
        scale: 1.0,
        flip: false,
        opacity: 1.0,
    };

    /// Scales and flips about `pivot`, turns about it, then moves; `None`
    /// when that leaves every pixel where it is.
    pub fn transform(&self, pivot: [f64; 2]) -> Option<Affine> {
        let geometry = Self {
            opacity: 1.0,
            ..*self
        };
        if geometry == Self::REST {
            return None;
        }
        let horizontal = if self.flip { -self.scale } else { self.scale };
        let scaled = Affine::scaling_about([horizontal, self.scale], pivot);
        let [x, y] = pivot;
        let (sin, cos) = turn(self.rotation);
        let turned = Affine([
            cos,
            -sin,
            x - cos * x + sin * y,
            sin,
            cos,
            y - sin * x - cos * y,
        ]);
        Some(
            scaled
                .then(turned)
                .then(Affine::translation(self.offset[0], self.offset[1])),
        )
    }

    /// Express a similarity transform about `pivot`, keeping the key's
    /// opacity. Reject shear, unequal scales and poses outside the limits.
    pub fn from_transform(transform: Affine, pivot: [f64; 2], opacity: f64) -> Option<Self> {
        let (scale, rotation, flip) = similarity(transform)?;
        Self {
            scale: bounded_scale(scale)?,
            rotation,
            flip,
            opacity,
            ..Self::REST
        }
        .placed(transform, pivot)
    }

    /// Match the translation after scaling and turning about this pivot.
    fn placed(mut self, transform: Affine, pivot: [f64; 2]) -> Option<Self> {
        let [_, _, tx, _, _, ty] = transform.0;
        let [_, _, x, _, _, y] = self.transform(pivot).unwrap_or(Affine::IDENTITY).0;
        let offset = [tx - x, ty - y];
        if offset.iter().any(|v| v.abs() > limits::OFFSET + 1e-6) {
            return None;
        }
        self.offset = offset.map(|v| {
            if v.abs() < 1e-9 {
                0.
            } else {
                v.clamp(-limits::OFFSET, limits::OFFSET)
            }
        });
        self.valid().then_some(self)
    }

    fn valid(&self) -> bool {
        self.offset
            .iter()
            .all(|value| value.is_finite() && value.abs() <= limits::OFFSET)
            && self.rotation.is_finite()
            && self.rotation.abs() <= limits::ROTATION
            && limits::SCALE.contains(&self.scale)
            && (0.0..=1.0).contains(&self.opacity)
    }
}

// A change of parent need not itself fit a key. Check limits only on the
// resulting poses, allowing roundoff from decomposing and composing them.
fn similarity(transform: Affine) -> Option<(f64, f64, bool)> {
    let [a, b, _, c, d, _] = transform.0;
    let scale = a.hypot(c);
    if !transform.0.iter().all(|v| v.is_finite())
        || !scale.is_normal()
        || (scale - b.hypot(d)).abs() > 1e-12 * scale
        || (a * b + c * d).abs() > 1e-12 * scale * scale
    {
        return None;
    }
    Some((
        scale,
        snap_turn((-b).atan2(d).to_degrees()),
        a * d - b * c < 0.,
    ))
}

fn bounded_scale(scale: f64) -> Option<f64> {
    let (min, max) = limits::SCALE.into_inner();
    if !(min * (1. - 1e-11)..=max * (1. + 1e-11)).contains(&scale) {
        return None;
    }
    Some(if (scale - 1.).abs() < 1e-12 {
        1.
    } else {
        scale.clamp(min, max)
    })
}

fn snap_turn(degrees: f64) -> f64 {
    let quarter = (degrees / 90.).round() * 90.;
    if (degrees - quarter).abs() < 1e-10 {
        if quarter == 0. { 0. } else { quarter }
    } else {
        degrees
    }
}

/// The sine and cosine of `degrees`, exact on quarter turns so that they
/// move whole pixels to whole pixels.
fn turn(degrees: f64) -> (f64, f64) {
    let quarter = degrees / 90.0;
    if quarter.fract() == 0.0 {
        return match quarter.rem_euclid(4.0) as u8 {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        };
    }
    degrees.to_radians().sin_cos()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub frame: u32,
    pub pose: Pose,
    /// From this key to the next.
    pub ease: Ease,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Keys {
    /// What the layer turns, scales and flips about, in document pixels.
    pub pivot: [f64; 2],
    /// By frame, at most one per frame.
    pub keys: Vec<Key>,
}

impl Keys {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// True even when opacity alone changes over the loop.
    pub fn constant_geometry(&self) -> bool {
        let geometry = |key: &Key| Pose {
            opacity: 1.,
            ..key.pose
        };
        self.keys
            .windows(2)
            .all(|pair| geometry(&pair[0]) == geometry(&pair[1]))
    }

    /// The layer's pixels now include its geometry. Keep any opacity curve.
    pub fn strip_geometry(&mut self) {
        self.pivot = [0.; 2];
        for key in &mut self.keys {
            key.pose = Pose {
                opacity: key.pose.opacity,
                ..Pose::REST
            };
        }
        if self.keys.len() == 1 && self.keys[0].pose == Pose::REST {
            self.keys.clear();
        }
    }

    /// The key on `frame`.
    pub fn key(&self, frame: u32) -> Option<&Key> {
        self.keys.iter().find(|key| key.frame == frame)
    }

    /// The pose on `frame` of a loop of `frames`; `None` without keys.
    pub fn pose(&self, frame: u32, frames: u32) -> Option<Pose> {
        let first = self.keys.first()?;
        let last = self.keys.last().expect("not empty");
        let (from, to, at) = match self.keys.iter().rposition(|key| key.frame <= frame) {
            Some(index) => match self.keys.get(index + 1) {
                Some(next) => (&self.keys[index], next.frame, frame),
                None => (last, first.frame + frames, frame),
            },
            None => (last, first.frame + frames, frame + frames),
        };
        let next = self
            .keys
            .iter()
            .find(|key| key.frame == to % frames.max(1))
            .unwrap_or(first);
        if std::ptr::eq(from, next) || from.ease == Ease::Hold {
            return Some(from.pose);
        }
        let t = f64::from(at - from.frame) / f64::from(to - from.frame);
        let t = match from.ease {
            Ease::Smooth => t * t * (3.0 - 2.0 * t),
            _ => t,
        };
        let mix = |a: f64, b: f64| a + (b - a) * t;
        let (a, b) = (from.pose, next.pose);
        Some(Pose {
            offset: [mix(a.offset[0], b.offset[0]), mix(a.offset[1], b.offset[1])],
            rotation: mix(a.rotation, b.rotation),
            scale: mix(a.scale, b.scale),
            flip: a.flip,
            opacity: mix(a.opacity, b.opacity),
        })
    }

    /// Move the layer to a different parent, undoing a crop at `origin`
    /// before its own motion. Keep winding, easing and the loop intact.
    pub fn composed(&self, origin: [i32; 2], relative: Affine, canvas: [u32; 2]) -> Option<Self> {
        let [x, y] = origin.map(f64::from);
        let restore = Affine::translation(x, y);
        let mut pivot = [self.pivot[0] - x, self.pivot[1] - y];
        if pivot.iter().any(|v| v.abs() > limits::OFFSET) {
            return None;
        }
        if self.is_empty() {
            let transform = restore.then(relative);
            let pose = Pose::from_transform(transform, pivot, 1.).or_else(|| {
                pivot = canvas.map(|v| f64::from(v) / 2.);
                Pose::from_transform(transform, pivot, 1.)
            })?;
            let mut keys = Self {
                pivot,
                keys: Vec::new(),
            };
            if pose != Pose::REST {
                keys.set(Key {
                    frame: 0,
                    pose,
                    ease: Ease::Hold,
                });
            }
            return Some(keys);
        }
        let (scale, turn, flip) = similarity(relative)?;
        // Decomposing every key separately would fold 170 -> 190 into
        // 170 -> -170. Shift the entire sequence by the same whole turns.
        let rotation = |key: &Key| {
            snap_turn(if flip {
                turn - key.pose.rotation
            } else {
                key.pose.rotation + turn
            })
        };
        let (low, high) = self
            .keys
            .iter()
            .map(rotation)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), r| {
                (lo.min(r), hi.max(r))
            });
        let shift = if low < -limits::ROTATION || high > limits::ROTATION {
            ((low + high) / 720.).round() * 360.
        } else {
            0.
        };
        let mut keys = Vec::with_capacity(self.keys.len());
        for key in &self.keys {
            let own = key.pose.transform(self.pivot).unwrap_or(Affine::IDENTITY);
            let pose = Pose {
                rotation: snap_turn(rotation(key) - shift),
                scale: bounded_scale(key.pose.scale * scale)?,
                flip: key.pose.flip ^ flip,
                opacity: key.pose.opacity,
                ..Pose::REST
            }
            .placed(restore.then(own).then(relative), pivot)?;
            keys.push(Key { pose, ..*key });
        }
        if keys.len() == 1 && keys[0].pose == Pose::REST {
            keys.clear();
        }
        Some(Self { pivot, keys })
    }

    /// Conjugate the pose by the canvas orientation. A mirror reverses
    /// turns. A quarter-turn makes the horizontal flip vertical, expressed
    /// by a half-turn after the flip.
    pub(crate) fn orient(&mut self, turn: crate::ops::Orientation, size: [u32; 2], frames: u32) {
        use crate::ops::Orientation::*;
        self.pivot = turn.map_point(self.pivot, size);
        for key in &mut self.keys {
            key.pose.offset = turn.map_offset(key.pose.offset);
            if matches!(turn, FlipHorizontal | FlipVertical) {
                key.pose.rotation = -key.pose.rotation;
            }
        }
        if !matches!(turn, RotateCw90 | RotateCcw90) || !self.keys.iter().any(|k| k.pose.flip) {
            return;
        }
        // Use the same sign throughout a run so multi-turn interpolation
        // is preserved, including near the document's rotation limits.
        let max_turn = self
            .keys
            .iter()
            .filter(|k| k.pose.flip)
            .map(|k| k.pose.rotation)
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap();
        let half = if max_turn > 0. { -180. } else { 180. };
        let adjustment = |pose: Pose| {
            if !pose.flip {
                0.
            } else if (pose.rotation + half).abs() <= limits::ROTATION {
                half
            } else {
                -half
            }
        };
        // Flip is held until the next key, while rotation interpolates.
        // Where the correction changes, keep the actual intermediate
        // poses. Interpolating the correction would add a spurious spin.
        let mut extra = Vec::new();
        for (i, key) in self.keys.iter().enumerate() {
            let next = &self.keys[(i + 1) % self.keys.len()];
            if key.ease == Ease::Hold || adjustment(key.pose) == adjustment(next.pose) {
                continue;
            }
            let end = if next.frame < key.frame {
                next.frame + frames
            } else {
                next.frame
            };
            for at in key.frame + 1..end {
                let frame = at % frames;
                let pose = self.pose(frame, frames).expect("has keys");
                extra.push(Key {
                    frame,
                    pose,
                    ease: Ease::Linear,
                });
            }
        }
        self.keys.extend(extra);
        self.keys.sort_unstable_by_key(|k| k.frame);
        for key in &mut self.keys {
            key.pose.rotation += adjustment(key.pose);
        }
    }

    /// How much the keys fade the layer on `frame`: 1 without keys.
    pub fn opacity(&self, frame: u32, frames: u32) -> f64 {
        self.pose(frame, frames).map_or(1.0, |pose| pose.opacity)
    }

    /// Whether any key fades the layer.
    pub fn fades(&self) -> bool {
        self.keys.iter().any(|key| key.pose.opacity != 1.0)
    }

    /// Where the layer's pixels go on `frame`; `None` where they stay.
    pub fn at(&self, frame: u32, frames: u32) -> Option<Affine> {
        self.pose(frame, frames)?.transform(self.pivot)
    }

    /// Puts `key` on its frame, in place of one there.
    pub fn set(&mut self, key: Key) {
        match self
            .keys
            .binary_search_by_key(&key.frame, |each| each.frame)
        {
            Ok(index) => self.keys[index] = key,
            Err(index) => self.keys.insert(index, key),
        }
    }

    /// Takes away the key on `frame`; `false` when there is none.
    pub fn remove(&mut self, frame: u32) -> bool {
        let before = self.keys.len();
        self.keys.retain(|key| key.frame != frame);
        self.keys.len() != before
    }

    /// The frame of the key before (`-1`) or after (`1`) `frame`, going
    /// round the loop.
    pub fn neighbour(&self, frame: u32, direction: i32) -> Option<u32> {
        let mut frames = self.keys.iter().map(|key| key.frame);
        if direction < 0 {
            let last = self.keys.last().map(|key| key.frame);
            frames.rev().find(|each| *each < frame).or(last)
        } else {
            let first = self.keys.first().map(|key| key.frame);
            frames.find(|each| *each > frame).or(first)
        }
    }

    fn check(&self, frames: u32) -> bool {
        self.pivot
            .iter()
            .all(|value| value.is_finite() && value.abs() <= limits::OFFSET)
            && self
                .keys
                .iter()
                .all(|key| key.frame < frames && key.pose.valid())
            && self
                .keys
                .windows(2)
                .all(|pair| pair[0].frame < pair[1].frame)
    }

    /// Drops the keys from `frames` on; `true` when it dropped any.
    fn trim(&mut self, frames: u32) -> bool {
        let before = self.keys.len();
        self.keys.retain(|key| key.frame < frames);
        self.keys.len() != before
    }
}

/// From `frame` until the next exposure, `cel` is the child shown; `None`
/// shows nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exposure {
    pub frame: u32,
    pub cel: Option<LayerId>,
}

/// The child of an animation folder shown on `frame`, given its exposures
/// in frame order.
pub fn exposed(exposures: &[Exposure], frame: u32) -> Option<LayerId> {
    exposures
        .iter()
        .rev()
        .find(|exposure| exposure.frame <= frame)
        .or(exposures.last())
        .and_then(|exposure| exposure.cel)
}

/// Puts `cel` on `frame`, in place of an exposure there.
pub fn expose(exposures: &mut Vec<Exposure>, frame: u32, cel: Option<LayerId>) {
    let exposure = Exposure { frame, cel };
    match exposures.binary_search_by_key(&frame, |each| each.frame) {
        Ok(index) => exposures[index] = exposure,
        Err(index) => exposures.insert(index, exposure),
    }
}

impl Group {
    /// Whether this is an animation folder.
    pub fn is_folder(&self) -> bool {
        self.cels.is_some()
    }

    /// Whether `child` is shown on `frame`: always in a plain group.
    pub fn shows(&self, child: LayerId, frame: u32) -> bool {
        self.cels
            .as_ref()
            .is_none_or(|cels| exposed(cels, frame) == Some(child))
    }
}

impl Layer {
    /// This layer's opacity including animation, before group compositing.
    pub fn opacity_at(&self, frame: u32, frames: u32) -> f32 {
        self.opacity() * self.keys().opacity(frame, frames) as f32
    }

    pub fn keys(&self) -> &Keys {
        match &self.kind {
            LayerKind::Paint(paint) => &paint.keys,
            LayerKind::Group(group) => &group.keys,
            LayerKind::Filter(filter) => &filter.keys,
        }
    }

    pub fn keys_mut(&mut self) -> &mut Keys {
        match &mut self.kind {
            LayerKind::Paint(paint) => &mut paint.keys,
            LayerKind::Group(group) => &mut group.keys,
            LayerKind::Filter(filter) => &mut filter.keys,
        }
    }

    /// The animation folder's exposures; `None` for anything else.
    pub fn cels(&self) -> Option<&[Exposure]> {
        match &self.kind {
            LayerKind::Group(group) => group.cels.as_deref(),
            LayerKind::Paint(_) | LayerKind::Filter(_) => None,
        }
    }
}

impl Document {
    /// The layers holding `id`, outermost first; `None` when it is missing.
    pub fn ancestors(&self, id: LayerId) -> Option<Vec<&Layer>> {
        fn walk<'a>(layers: &'a [Layer], id: LayerId, path: &mut Vec<&'a Layer>) -> bool {
            for layer in layers {
                if layer.id == id {
                    return true;
                }
                if let LayerKind::Group(group) = &layer.kind {
                    path.push(layer);
                    if walk(&group.children, id, path) {
                        return true;
                    }
                    path.pop();
                }
            }
            false
        }
        let mut path = Vec::new();
        walk(&self.layers, id, &mut path).then_some(path)
    }

    /// Where `id`'s own pixels go on `frame`: its pose, then each group's
    /// holding it, innermost first. `None` where they stay.
    pub fn transform(&self, id: LayerId, frame: u32) -> Option<Affine> {
        let layer = self.layer(id)?;
        let mut path = self.ancestors(id)?;
        path.push(layer);
        path.iter()
            .rev()
            .filter_map(|layer| layer.keys().at(frame, self.frames))
            .reduce(|inner, outer| inner.then(outer))
    }

    /// Whether any layer has keys or is an animation folder.
    pub fn is_animated(&self) -> (bool, bool) {
        fn walk(layers: &[Layer], found: &mut (bool, bool)) {
            for layer in layers {
                found.0 |= !layer.keys().is_empty();
                if let LayerKind::Group(group) = &layer.kind {
                    found.1 |= group.is_folder();
                    walk(&group.children, found);
                }
            }
        }
        let mut found = (false, false);
        walk(&self.layers, &mut found);
        found
    }

    /// Whether any key fades its layer.
    pub fn fades(&self) -> bool {
        fn walk(layers: &[Layer]) -> bool {
            layers.iter().any(|layer| {
                layer.keys().fades()
                    || matches!(&layer.kind, LayerKind::Group(group) if walk(&group.children))
            })
        }
        walk(&self.layers)
    }
}

/// Whether `layer`'s keys and exposures fit a loop of `frames`.
pub(crate) fn check(layer: &Layer, frames: u32) -> bool {
    if !layer.keys().check(frames) {
        return false;
    }
    let Some(cels) = layer.cels() else {
        return true;
    };
    let LayerKind::Group(group) = &layer.kind else {
        unreachable!("only groups have exposures");
    };
    cels.iter().all(|exposure| {
        exposure.frame < frames
            && exposure
                .cel
                .is_none_or(|cel| group.children.iter().any(|child| child.id == cel))
    }) && cels.windows(2).all(|pair| pair[0].frame < pair[1].frame)
}

/// `layer` with the keys and exposures from `frames` on dropped, children
/// included; `None` when nothing is dropped.
pub(crate) fn trimmed(layer: &Layer, frames: u32) -> Option<Layer> {
    let mut copy = layer.clone();
    let changed = trim(&mut copy, frames);
    changed.then_some(copy)
}

fn trim(layer: &mut Layer, frames: u32) -> bool {
    let mut changed = layer.keys_mut().trim(frames);
    if let LayerKind::Group(group) = &mut layer.kind {
        if let Some(cels) = &mut group.cels {
            let before = cels.len();
            cels.retain(|exposure| exposure.frame < frames);
            changed |= cels.len() != before;
        }
        for child in &mut group.children {
            changed |= trim(child, frames);
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(frame: u32, x: f64, ease: Ease) -> Key {
        Key {
            frame,
            pose: Pose {
                offset: [x, 0.0],
                ..Pose::REST
            },
            ease,
        }
    }

    fn x(keys: &Keys, frame: u32) -> f64 {
        keys.pose(frame, 30).unwrap().offset[0]
    }

    #[test]
    fn no_keys_leave_the_layer_where_it_is_and_one_key_holds_everywhere() {
        let mut keys = Keys::default();
        assert_eq!(keys.pose(3, 30), None);
        assert_eq!(keys.at(3, 30), None);
        keys.set(key(10, 4.0, Ease::Linear));
        for frame in [0, 10, 29] {
            assert_eq!(x(&keys, frame), 4.0);
        }
    }

    #[test]
    fn two_keys_go_there_and_back_round_the_loop() {
        let mut keys = Keys::default();
        keys.set(key(0, 0.0, Ease::Linear));
        keys.set(key(15, 30.0, Ease::Linear));
        assert_eq!(x(&keys, 0), 0.0);
        assert_eq!(x(&keys, 5), 10.0);
        assert_eq!(x(&keys, 15), 30.0);
        assert_eq!(x(&keys, 20), 20.0);
        assert_eq!(x(&keys, 29), 2.0);
        // Before the first key, the last one eases towards it.
        let mut late = Keys::default();
        late.set(key(10, 0.0, Ease::Linear));
        late.set(key(20, 20.0, Ease::Linear));
        assert_eq!(x(&late, 25), 15.0);
        assert_eq!(x(&late, 5), 5.0);
    }

    #[test]
    fn eases_shape_the_way_between_keys() {
        let mut keys = Keys::default();
        keys.set(key(0, 0.0, Ease::Smooth));
        keys.set(key(10, 100.0, Ease::Hold));
        assert_eq!(x(&keys, 5), 50.0);
        assert!(x(&keys, 2) < 20.0);
        assert!(x(&keys, 8) > 80.0);
        for frame in [10, 20, 29] {
            assert_eq!(x(&keys, frame), 100.0);
        }
    }

    #[test]
    fn a_flip_holds_until_the_next_key() {
        let mut keys = Keys::default();
        keys.set(key(0, 0.0, Ease::Linear));
        let mut flipped = key(10, 0.0, Ease::Linear);
        flipped.pose.flip = true;
        keys.set(flipped);
        assert!(!keys.pose(9, 30).unwrap().flip);
        assert!(keys.pose(10, 30).unwrap().flip);
        assert!(keys.pose(29, 30).unwrap().flip);
    }

    #[test]
    fn composed_keys_preserve_winding_easing_and_crop_origin_over_the_loop() {
        for ease in [Ease::Linear, Ease::Smooth, Ease::Hold] {
            for flip in [false, true] {
                let mut keys = Keys {
                    pivot: [51., 62.],
                    ..Keys::default()
                };
                for (frame, rotation) in [(0, 3550.), (8, 3590.)] {
                    keys.set(Key {
                        frame,
                        ease,
                        pose: Pose {
                            rotation,
                            flip: frame == 8,
                            ..Pose::REST
                        },
                    });
                }
                let relative = Pose {
                    rotation: if flip { -30. } else { 30. },
                    flip,
                    ..Pose::REST
                }
                .transform([64.; 2])
                .unwrap();
                let composed = keys.composed([17, 12], relative, [128; 2]).unwrap();
                assert_eq!(composed.pivot, [34., 50.]);
                assert_eq!(composed.keys.len(), 2);
                assert_eq!(
                    composed.keys[0].pose.rotation,
                    if flip { 20. } else { -20. }
                );
                for frame in 0..30 {
                    let want = Affine::translation(17., 12.)
                        .then(keys.at(frame, 30).unwrap())
                        .then(relative);
                    let got = composed.at(frame, 30).unwrap();
                    assert!(
                        want.0
                            .into_iter()
                            .zip(got.0)
                            .all(|(a, b)| (a - b).abs() < 1e-9)
                    );
                }
            }
        }
        let huge = Affine::scaling_about([20.; 2], [2048.; 2]);
        let placed = Keys::default().composed([0; 2], huge, [4096; 2]).unwrap();
        assert_eq!(placed.pivot, [2048.; 2]);
        assert_eq!(placed.at(0, 30), Some(huge));
    }

    #[test]
    fn similarity_limits_survive_rounding_but_not_real_overflow() {
        let pivot = [1234., -2345.];
        for scale in [0.05, 1., 20.] {
            for degrees in 0..360 {
                let pose = Pose {
                    rotation: f64::from(degrees),
                    scale,
                    offset: [32767., -32767.],
                    ..Pose::REST
                };
                let m = pose.transform(pivot).unwrap();
                let Some(restored) = Pose::from_transform(m, pivot, 1.) else {
                    panic!("failed at {scale} and {degrees} degrees");
                };
                assert!(restored.valid());
                assert!((restored.scale - scale).abs() < 1e-10);
                for (a, b) in restored.offset.into_iter().zip(pose.offset) {
                    assert!((a - b).abs() < 1e-6);
                }
            }
        }
        for scale in [0.0499, 20.001] {
            assert!(
                Pose::from_transform(Affine::scaling_about([scale; 2], pivot), pivot, 1.).is_none()
            );
        }
        assert!(Pose::from_transform(Affine::translation(32768., 0.), pivot, 1.).is_none());
        assert!(
            Pose::from_transform(Affine::IDENTITY, pivot, 1.)
                .unwrap()
                .rotation
                .is_sign_positive()
        );
    }

    #[test]
    fn similarity_poses_round_trip_about_a_pivot_and_snap_quarter_turns() {
        let pivot = [40., 13.];
        for flip in [false, true] {
            for rotation in [0., 45., 90., -90., 180., -150.] {
                let pose = Pose {
                    offset: [3., -7.],
                    scale: 0.7,
                    rotation,
                    flip,
                    opacity: 0.4,
                };
                let transform = pose.transform(pivot).unwrap();
                let restored = Pose::from_transform(transform, pivot, pose.opacity).unwrap();
                assert_eq!(restored.flip, flip);
                assert_eq!(restored.opacity, pose.opacity);
                let actual = restored.transform(pivot).unwrap();
                for (got, want) in actual.0.into_iter().zip(transform.0) {
                    assert!((got - want).abs() < 1e-10);
                }
            }
        }
        let near = Affine::rotation_about((90.0_f64 + 1e-12).to_radians(), pivot);
        assert_eq!(
            Pose::from_transform(near, pivot, 1.),
            Some(Pose {
                rotation: 90.,
                ..Pose::REST
            })
        );
        assert!(Pose::from_transform(Affine::translation(f64::NAN, 0.), pivot, 1.).is_none());
        assert!(Pose::from_transform(Affine::scaling_about([1., 2.], pivot), pivot, 1.).is_none());
        assert!(Pose::from_transform(Affine([1., 0.6, 0., 0., 0.8, 0.]), pivot, 1.).is_none());
    }

    #[test]
    fn quarter_turns_and_flips_map_whole_pixels_to_whole_pixels() {
        let pose = Pose {
            rotation: 90.0,
            flip: true,
            ..Pose::REST
        };
        let transform = pose.transform([10.0, 10.0]).unwrap();
        assert_eq!(transform.apply([12.0, 10.0]), [10.0, 8.0]);
        assert_eq!(Pose::REST.transform([3.0, 4.0]), None);
        let pose = Pose {
            rotation: -270.0,
            ..Pose::REST
        };
        assert_eq!(pose.transform([0.0, 0.0]).unwrap().0[0], 0.0);
    }

    #[test]
    fn keys_step_to_neighbours_round_the_loop() {
        let mut keys = Keys::default();
        for frame in [3, 9] {
            keys.set(key(frame, 0.0, Ease::Linear));
        }
        assert_eq!(keys.neighbour(5, 1), Some(9));
        assert_eq!(keys.neighbour(9, 1), Some(3));
        assert_eq!(keys.neighbour(5, -1), Some(3));
        assert_eq!(keys.neighbour(3, -1), Some(9));
        assert!(keys.remove(3));
        assert!(!keys.remove(3));
    }

    #[test]
    fn exposures_hold_until_the_next_and_loop_before_the_first() {
        let cel = |id| Some(LayerId(id));
        let mut exposures = Vec::new();
        assert_eq!(exposed(&exposures, 0), None);
        expose(&mut exposures, 4, cel(1));
        expose(&mut exposures, 8, cel(2));
        expose(&mut exposures, 12, None);
        assert_eq!(exposed(&exposures, 4), cel(1));
        assert_eq!(exposed(&exposures, 7), cel(1));
        assert_eq!(exposed(&exposures, 9), cel(2));
        assert_eq!(exposed(&exposures, 12), None);
        expose(&mut exposures, 12, cel(1));
        assert_eq!(exposed(&exposures, 2), cel(1));
        assert_eq!(exposures.len(), 3);
    }
}
