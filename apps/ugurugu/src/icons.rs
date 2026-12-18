// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Glyphs on a 24-unit grid. The tool rail and layer controls use clean
//! edges. Hand-drawn glyphs retain the 2.2.13 numbers that seed their wobble.

use std::f64::consts::PI;

use egui::{Color32, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Glyph {
    Pen = 0,
    Eraser = 1,
    Undo = 2,
    Redo = 3,
    Play = 4,
    Pause = 5,
    Add = 6,
    Duplicate = 7,
    Remove = 9,
    MoveDown = 11,
    EyeOpen = 12,
    EyeClosed = 13,
    FitView = 14,
    MirrorHorizontal = 15,
    Lasso = 16,
    Wand = 17,
    Bucket = 18,
    Text = 19,
    Eyedropper = 20,
    Wobble = 21,
    Panels = 22,
    Scale = 25,
    Rotate = 26,
    MirrorVertical = 27,
    Delete = 28,
    Deselect = 29,
    Confirm = 30,
    Cancel = 31,
    Shape = 32,
    MergeDown = 33,
    /// A keyframe.
    Key = 34,
    KeyPrevious = 35,
    KeyNext = 36,
    /// The layer move tool.
    MoveLayer = 37,
    OnionSkin = 38,
    AnimationFolder = 39,
    NewCel = 40,
    /// The symmetry ruler tool.
    Symmetry = 41,
    /// Turning the view, not undoing.
    TurnLeft = 42,
    TurnRight = 43,
    /// Mirroring the view, not the selection.
    MirrorView = 44,
    /// Changing the strokes in the selection, not the brush tool.
    Restyle = 45,
    /// Inverting the selection area: a half-filled marquee.
    InvertSelection = 46,
    /// Filling the selected area, distinct from the paint bucket tool.
    FillSelection = 47,
    /// A locked layer.
    Lock = 48,
    /// A gradient ramp.
    Gradient = 49,
    Crop,
    Expand,
    Shrink,
    ClearInside,
    ClearOutside,
    CutPaste,
    CopyPaste,
    Tone,
    LauncherSettings,
    /// Alpha lock: checkerboard transparency with a small lock.
    AlphaLock,
    /// Blend / smudge droplet.
    Blend,
    LayerMore,
    LayerAdd,
    GroupAdd,
    LayerMask,
    LayerTrash,
    LayerClip,
    Reference,
    LayerColor,
    Outline,
    HideBar,
    ExpandGroup,
    Airbrush,
}

/// A diamond, as a key is drawn on a timeline.
fn diamond(centre: [f64; 2], radius: f64) -> Points {
    let [x, y] = centre;
    vec![
        [x, y - radius],
        [x + radius, y],
        [x, y + radius],
        [x - radius, y],
    ]
}

type Points = Vec<[f64; 2]>;

#[derive(Default)]
struct Shapes {
    lines: Vec<Points>,
    fills: Vec<Points>,
    cutouts: Vec<Points>,
    badge: bool,
}

fn quad(start: [f64; 2], control: [f64; 2], end: [f64; 2], steps: u32) -> Points {
    (0..=steps)
        .map(|step| {
            let t = f64::from(step) / f64::from(steps);
            let u = 1.0 - t;
            std::array::from_fn(|axis| {
                start[axis] * u * u + control[axis] * 2.0 * u * t + end[axis] * t * t
            })
        })
        .collect()
}

fn circle(center: [f64; 2], radius: f64, steps: u32) -> Points {
    (0..=steps)
        .map(|step| {
            let angle = 2.0 * PI * f64::from(step) / f64::from(steps);
            [
                center[0] + radius * angle.cos(),
                center[1] + radius * angle.sin(),
            ]
        })
        .collect()
}

fn direction(degrees: f64) -> [f64; 2] {
    let radians = degrees.to_radians();
    [radians.cos(), -radians.sin()]
}

fn arrow_head(shapes: &mut Shapes, tip: [f64; 2], travel: f64, length: f64) {
    let [left, right] = [travel + 180.0 - 32.0, travel + 180.0 + 32.0].map(direction);
    let at = |side: [f64; 2]| [tip[0] + side[0] * length, tip[1] + side[1] * length];
    shapes.lines.push(vec![at(left), tip]);
    shapes.lines.push(vec![tip, at(right)]);
}

/// A page tilted the way an arrow over it turns it: left, or mirrored for
/// right.
fn turned_page(shapes: &mut Shapes, left: bool) {
    let side = |[x, y]: [f64; 2]| if left { [x, y] } else { [24.0 - x, y] };
    let (cos, sin) = (
        (-18.0_f64).to_radians().cos(),
        (-18.0_f64).to_radians().sin(),
    );
    let corner =
        |[dx, dy]: [f64; 2]| side([13.4 + dx * cos - dy * sin, 14.6 + dx * sin + dy * cos]);
    shapes.lines.push(
        [
            [-4.0, -5.0],
            [4.0, -5.0],
            [4.0, 5.0],
            [-4.0, 5.0],
            [-4.0, -5.0],
        ]
        .map(corner)
        .to_vec(),
    );
    let arc: Points = (0..=20)
        .map(|step| {
            let radians = (-25.0 - 125.0 * f64::from(step) / 20.0).to_radians();
            side([12.6 + 8.4 * radians.cos(), 11.4 + 8.4 * radians.sin()])
        })
        .collect();
    let tip = arc[arc.len() - 1];
    shapes.lines.push(arc);
    arrow_head(shapes, tip, if left { 245.0 } else { 295.0 }, 4.0);
}

fn marquee(lines: &mut Vec<Points>, lo: f64, hi: f64) {
    let step = (hi - lo) / 4.0;
    for edge in [lo, hi] {
        for i in 0..4 {
            let a = lo + i as f64 * step;
            let b = a + step * 0.52;
            lines.push(vec![[a, edge], [b, edge]]);
            lines.push(vec![[edge, a], [edge, b]]);
        }
    }
}

fn square(x: f64, y: f64, r: f64) -> Points {
    vec![
        [x - r, y - r],
        [x + r, y - r],
        [x + r, y + r],
        [x - r, y + r],
        [x - r, y - r],
    ]
}

fn shapes(glyph: Glyph) -> Shapes {
    let mut shapes = Shapes::default();
    let lines = &mut shapes.lines;
    match glyph {
        Glyph::Deselect | Glyph::InvertSelection => {
            marquee(lines, 3., 21.);
            if glyph == Glyph::Deselect {
                lines.push(vec![[2., 2.], [22., 22.]]);
            } else {
                shapes.fills.push(vec![[5., 21.], [21., 5.], [21., 21.]]);
            }
        }
        Glyph::Crop => {
            lines.push(vec![[6., 2.], [6., 18.], [22., 18.]]);
            lines.push(vec![[2., 6.], [18., 6.], [18., 22.]]);
        }
        Glyph::Expand | Glyph::Shrink => {
            let expand = glyph == Glyph::Expand;
            if expand {
                marquee(lines, 6., 18.);
            } else {
                marquee(lines, 3., 21.);
            }
            for side in [-1., 1.] {
                let point = |r: f64| [12. + r * side, 12. - r * side];
                let (a, b) = if expand { (3., 10.) } else { (8., 2.) };
                lines.push(vec![point(a), point(b)]);
                let [x, y] = point(b);
                let d = if expand { 4. * side } else { -4. * side };
                lines.push(vec![[x - d, y], [x, y], [x, y + d]]);
            }
        }
        Glyph::ClearInside | Glyph::ClearOutside => {
            let inside = glyph == Glyph::ClearInside;
            if inside {
                marquee(lines, 2., 22.);
            } else {
                lines.push(square(12., 12., 5.));
            }
            let (a, b) = if inside { (3., 6.) } else { (8., 10.5) };
            for i in 0..12 {
                let [x, y] = direction(i as f64 * 30.);
                lines.push(vec![[12. + a * x, 12. + a * y], [12. + b * x, 12. + b * y]]);
            }
        }
        Glyph::CutPaste => {
            for x in [5., 13.] {
                lines.push(circle([x, 15.], 2.6, 18));
            }
            lines.push(vec![[6.5, 13.], [15., 2.]]);
            lines.push(vec![[11.5, 13.], [3., 2.]]);
            lines.push(vec![
                [17., 10.],
                [21., 10.],
                [21., 22.],
                [12., 22.],
                [12., 20.],
            ]);
        }
        Glyph::CopyPaste => {
            lines.push(vec![[7., 16.], [3., 16.], [3., 3.], [14., 3.], [14., 6.]]);
            lines.push(vec![
                [10., 9.],
                [21., 9.],
                [21., 21.],
                [10., 21.],
                [10., 9.],
            ]);
            for y in [13., 17.] {
                lines.push(vec![[13., y], [18., y]]);
            }
        }
        Glyph::Scale => {
            lines.push(square(12., 12., 8.));
            for x in [4., 12., 20.] {
                for y in [4., 12., 20.] {
                    if x != 12. || y != 12. {
                        shapes.fills.push(square(x, y, 1.6));
                    }
                }
            }
        }
        Glyph::FillSelection => {
            lines.push(vec![
                [2., 12.],
                [11., 3.],
                [20., 12.],
                [11., 21.],
                [2., 12.],
            ]);
            lines.push(vec![[5., 2.], [11., 8.]]);
            shapes.fills.push(vec![[2., 12.], [20., 12.], [11., 21.]]);
            shapes.fills.push(vec![
                [20., 15.],
                [22., 19.],
                [21., 21.],
                [19., 21.],
                [18., 19.],
            ]);
        }
        Glyph::Tone => {
            for y in 0..4 {
                for x in 0..4 {
                    if x < 2 || y < 2 {
                        shapes.fills.push(circle(
                            [3. + 6. * x as f64, 3. + 6. * y as f64],
                            1.35,
                            12,
                        ));
                    }
                }
            }
            lines.push(vec![[13., 17.], [22., 17.]]);
            lines.push(vec![[17.5, 12.5], [17.5, 21.5]]);
        }
        Glyph::LauncherSettings => {
            lines.push(circle([12., 12.], 3., 20));
            lines.push(circle([12., 12.], 7.5, 28));
            for i in 0..8 {
                let [x, y] = direction(i as f64 * 45.);
                lines.push(vec![
                    [12. + 7.5 * x, 12. + 7.5 * y],
                    [12. + 10. * x, 12. + 10. * y],
                ]);
            }
        }
        Glyph::Pen => {
            lines.push(vec![
                [2.5, 21.5],
                [5., 10.],
                [13., 7.],
                [17., 11.],
                [14., 19.],
                [2.5, 21.5],
            ]);
            lines.push(vec![[3., 21.], [9.5, 14.5]]);
            shapes.fills.push(circle([9.5, 14.5], 1.9, 16));
            shapes
                .fills
                .push(vec![[12., 5.], [16., 1.], [23., 8.], [19., 12.]]);
        }
        Glyph::Airbrush => {
            // A gravity-feed cup above the nozzle and a fan of spray.
            shapes
                .fills
                .push(vec![[6., 2.], [13., 2.], [11., 7.], [8., 7.]]);
            lines.push(vec![[9.5, 6.], [9.5, 10.]]);
            shapes
                .fills
                .push(vec![[7., 12.], [17., 5.], [22., 5.], [22., 7.], [10., 15.]]);
            lines.push(vec![[15., 10.], [17., 16.], [20., 19.]]);
            for at in [
                [5., 14.],
                [2., 16.],
                [6., 18.],
                [10., 18.],
                [3., 22.],
                [9., 22.],
            ] {
                shapes.fills.push(circle(at, 1.1, 12));
            }
        }
        Glyph::Eraser => {
            lines.push(vec![
                [3., 15.],
                [14., 4.],
                [21., 11.],
                [12., 20.],
                [8., 20.],
                [3., 15.],
            ]);
            shapes
                .fills
                .push(vec![[9., 9.], [14., 4.], [21., 11.], [16., 16.]]);
            lines.push(vec![[12., 20.], [22., 20.]]);
        }
        Glyph::Undo => {
            lines.push(quad([19.0, 15.6], [17.4, 5.6], [6.4, 9.6], 22));
            arrow_head(&mut shapes, [6.4, 9.6], 199.0, 4.4);
        }
        Glyph::Redo => {
            lines.push(quad([5.0, 15.6], [6.6, 5.6], [17.6, 9.6], 22));
            arrow_head(&mut shapes, [17.6, 9.6], -19.0, 4.4);
        }
        Glyph::Play => shapes
            .fills
            .push(vec![[8.6, 5.4], [19.2, 12.0], [8.6, 18.6]]),
        Glyph::Pause => {
            shapes
                .fills
                .push(vec![[7.2, 5.6], [10.4, 5.6], [10.4, 18.4], [7.2, 18.4]]);
            shapes
                .fills
                .push(vec![[13.6, 5.6], [16.8, 5.6], [16.8, 18.4], [13.6, 18.4]]);
        }
        Glyph::Add => {
            lines.push(vec![[12.0, 5.4], [12.0, 18.6]]);
            lines.push(vec![[5.4, 12.0], [18.6, 12.0]]);
        }
        Glyph::Duplicate => {
            lines.push(vec![[8.6, 6.4], [19.2, 6.4], [19.2, 15.2]]);
            lines.push(vec![
                [4.8, 9.0],
                [15.2, 9.0],
                [15.2, 19.4],
                [4.8, 19.4],
                [4.8, 9.0],
            ]);
        }
        Glyph::Remove => lines.push(vec![[6.0, 12.0], [18.0, 12.0]]),
        Glyph::HideBar => {
            lines.push(vec![[5., 17.], [19., 17.]]);
            lines.push(vec![[7., 7.], [12., 12.], [17., 7.]]);
        }
        Glyph::ExpandGroup => lines.push(vec![[9., 6.], [15., 12.], [9., 18.]]),
        Glyph::MoveDown => lines.push(vec![[6.4, 9.4], [12.0, 15.4], [17.6, 9.4]]),
        Glyph::EyeOpen => {
            let mut outline = quad([3.8, 12.0], [12.0, 5.2], [20.2, 12.0], 14);
            outline.extend(quad([20.2, 12.0], [12.0, 18.8], [3.8, 12.0], 14));
            lines.push(outline);
            shapes.fills.push(circle([12.0, 12.0], 2.5, 18));
        }
        Glyph::EyeClosed => {
            lines.push(quad([3.8, 12.0], [12.0, 18.8], [20.2, 12.0], 16));
            lines.push(vec![[7.0, 15.7], [5.6, 18.4]]);
            lines.push(vec![[12.0, 17.4], [12.0, 20.2]]);
            lines.push(vec![[17.0, 15.7], [18.4, 18.4]]);
        }
        Glyph::FitView => {
            lines.push(vec![[4.6, 9.2], [4.6, 4.6], [9.2, 4.6]]);
            lines.push(vec![[14.8, 4.6], [19.4, 4.6], [19.4, 9.2]]);
            lines.push(vec![[19.4, 14.8], [19.4, 19.4], [14.8, 19.4]]);
            lines.push(vec![[9.2, 19.4], [4.6, 19.4], [4.6, 14.8]]);
        }
        Glyph::MirrorHorizontal | Glyph::MirrorVertical => {
            let orient = |[x, y]: [f64; 2]| {
                if glyph == Glyph::MirrorHorizontal {
                    [x, y]
                } else {
                    [y, x]
                }
            };
            for top in [2., 8., 14., 20.] {
                lines.push(vec![orient([12., top]), orient([12., top + 2.])]);
            }
            lines.push(
                [[2., 19.], [8.5, 5.], [8.5, 19.], [2., 19.]]
                    .map(orient)
                    .to_vec(),
            );
            shapes
                .fills
                .push([[22., 19.], [15.5, 5.], [15.5, 19.]].map(orient).to_vec());
        }
        Glyph::Lasso => {
            let mut loop_path = quad([6., 14.], [-1., 8.], [8., 4.], 12);
            loop_path.extend(quad([8., 4.], [18., 1.], [21., 9.], 12));
            loop_path.extend(quad([21., 9.], [22., 16.], [10., 16.], 12));
            lines.push(loop_path);
            lines.push(circle([8., 15.], 2.3, 16));
            lines.push(quad([8., 17.], [7., 22.], [15., 20.], 12));
        }
        Glyph::Wand => {
            lines.push(vec![[3., 18.], [13., 8.], [16., 11.], [6., 21.], [3., 18.]]);
            shapes
                .fills
                .push(vec![[3., 18.], [10., 11.], [13., 14.], [6., 21.]]);
            for (x, y, r) in [(18., 5., 3.), (7., 6., 2.), (19., 16., 2.)] {
                lines.push(vec![[x - r, y], [x + r, y]]);
                lines.push(vec![[x, y - r], [x, y + r]]);
            }
        }
        Glyph::Bucket => {
            lines.push(vec![
                [2., 12.],
                [10., 4.],
                [18., 12.],
                [10., 20.],
                [2., 12.],
            ]);
            lines.push(vec![[5., 2.], [11., 8.]]);
            shapes.fills.push(vec![[2., 12.], [18., 12.], [10., 20.]]);
            let mut drip = quad([20., 14.], [25., 21.], [20., 21.], 10);
            drip.extend(quad([20., 21.], [15., 21.], [20., 14.], 10));
            shapes.fills.push(drip);
        }
        Glyph::Text => {
            lines.push(vec![[4., 9.], [4., 4.], [20., 4.], [20., 9.]]);
            lines.push(vec![[8., 20.], [16., 20.]]);
            shapes
                .fills
                .push(vec![[10.7, 4.], [13.3, 4.], [13.3, 20.], [10.7, 20.]]);
        }
        Glyph::Eyedropper => {
            lines.push(vec![[11., 9.], [4., 16.], [3., 21.], [8., 20.], [15., 13.]]);
            lines.push(vec![[9., 7.], [17., 15.]]);
            let mut bulb = vec![[11., 9.], [16., 4.]];
            bulb.extend(quad([16., 4.], [21., 0.], [21., 6.], 10));
            bulb.extend([[20., 8.], [15., 13.]]);
            shapes.fills.push(bulb);
            lines.push(vec![[6., 15.], [10., 17.]]);
        }
        Glyph::Wobble => {
            // The shape the wobble preview animates, caught mid-wobble.
            const STEPS: u32 = 40;
            lines.push(
                (0..=STEPS)
                    .map(|step| {
                        let position = f64::from(step) / f64::from(STEPS);
                        let turn = 2.0 * PI * position;
                        let offset = 0.62 * (1.25 * turn).sin() + 0.38 * (2.75 * turn + 0.9).sin();
                        [3.6 + 16.8 * position, 12.0 - 5.9 * offset]
                    })
                    .collect(),
            );
        }
        Glyph::Panels => {
            lines.push(vec![
                [4.4, 4.8],
                [19.6, 4.8],
                [19.6, 19.2],
                [4.4, 19.2],
                [4.4, 4.8],
            ]);
            lines.push(vec![[13.2, 4.8], [13.2, 19.2]]);
            lines.push(vec![[13.2, 12.0], [19.6, 12.0]]);
        }
        Glyph::Rotate => {
            let arc: Points = (0..=24)
                .map(|step| {
                    let radians = (35.0 + (330.0 - 35.0) * f64::from(step) / 24.0).to_radians();
                    [12.0 + 7.2 * radians.cos(), 12.0 + 7.2 * radians.sin()]
                })
                .collect();
            let tip = arc[arc.len() - 1];
            lines.push(arc);
            arrow_head(&mut shapes, tip, -60.0, 4.0);
        }
        Glyph::Delete => {
            lines.push(vec![[5.0, 7.2], [19.0, 7.2]]);
            lines.push(vec![[9.0, 4.6], [15.0, 4.6]]);
            lines.push(vec![[7.2, 8.8], [8.2, 19.6], [15.8, 19.6], [16.8, 8.8]]);
            lines.push(vec![[10.4, 10.2], [10.8, 17.4]]);
            lines.push(vec![[13.6, 10.2], [13.2, 17.4]]);
        }
        Glyph::Confirm => lines.push(vec![[4.8, 12.4], [9.6, 17.2], [19.4, 6.8]]),
        Glyph::Cancel => {
            lines.push(vec![[6.0, 6.0], [18.0, 18.0]]);
            lines.push(vec![[18.0, 6.0], [6.0, 18.0]]);
        }
        Glyph::LayerMore => {
            for x in [5., 12., 19.] {
                shapes.fills.push(circle([x, 12.], 1.95, 16));
            }
        }
        Glyph::LayerAdd => {
            // A sheet with a folded lower left corner.
            lines.push(vec![
                [10.5, 20.],
                [7., 20.],
                [2.5, 15.5],
                [2.5, 3.],
                [20., 3.],
                [20., 10.],
            ]);
            shapes.fills.push(vec![[2.5, 14.], [8.5, 14.], [8.5, 20.]]);
            shapes.badge = true;
        }
        Glyph::GroupAdd => {
            lines.push(vec![
                [2., 9.],
                [2., 4.],
                [9., 4.],
                [11.5, 6.5],
                [20., 6.5],
                [20., 9.],
            ]);
            shapes
                .fills
                .push(vec![[1., 9.], [21., 9.], [21., 20.], [1., 20.]]);
            shapes.cutouts.push(circle([17.5, 17.5], 7.4, 32));
            shapes.badge = true;
        }
        Glyph::MergeDown => {
            // Above and below are offset so the arrow lands inside the lower sheet.
            lines.push(vec![
                [8.5, 7.5],
                [8.5, 2.5],
                [21.5, 2.5],
                [21.5, 13.5],
                [16.5, 13.5],
            ]);
            lines.push(vec![
                [6., 10.5],
                [2.5, 10.5],
                [2.5, 21.5],
                [15.5, 21.5],
                [15.5, 17.5],
            ]);
            shapes
                .fills
                .push(vec![[9., 7.], [12., 7.], [12., 14.], [9., 14.]]);
            shapes
                .fills
                .push(vec![[5.5, 13.], [15.5, 13.], [10.5, 18.]]);
        }
        Glyph::LayerMask => {
            shapes
                .fills
                .push(vec![[1., 3.5], [23., 3.5], [23., 20.5], [1., 20.5]]);
            shapes.cutouts.push(circle([12., 12.], 5.8, 32));
        }
        Glyph::LayerTrash => {
            lines.push(vec![[3., 6.], [21., 6.]]);
            lines.push(vec![[9., 5.5], [9., 2.5], [15., 2.5], [15., 5.5]]);
            lines.push(vec![[5., 6.], [6., 21.], [18., 21.], [19., 6.]]);
            lines.push(vec![[9.5, 9.], [10., 18.]]);
            lines.push(vec![[14.5, 9.], [14., 18.]]);
        }
        Glyph::Key => shapes.fills.push(diamond([12.0, 12.0], 6.4)),
        Glyph::KeyPrevious => {
            lines.push(vec![[10.4, 6.4], [4.8, 12.0], [10.4, 17.6]]);
            shapes.fills.push(diamond([16.2, 12.0], 4.2));
        }
        Glyph::KeyNext => {
            lines.push(vec![[13.6, 6.4], [19.2, 12.0], [13.6, 17.6]]);
            shapes.fills.push(diamond([7.8, 12.0], 4.2));
        }
        Glyph::MoveLayer => {
            for axis in [false, true] {
                let point = |x, y| if axis { [y, x] } else { [x, y] };
                lines.push(vec![point(2., 12.), point(22., 12.)]);
                for (tip, base) in [(2., 6.), (22., 18.)] {
                    lines.push(vec![point(base, 8.), point(tip, 12.), point(base, 16.)]);
                }
            }
        }
        Glyph::OnionSkin => {
            // An onion with one layer showing; three circles in a row
            // read as a pill at 16 pt.
            let mut right = quad([12.0, 3.0], [13.6, 8.2], [17.2, 10.6], 8);
            right.extend(
                quad([17.2, 10.6], [21.4, 13.6], [17.6, 18.6], 8)
                    .into_iter()
                    .skip(1),
            );
            right.extend(
                quad([17.6, 18.6], [15.4, 20.8], [12.0, 20.8], 6)
                    .into_iter()
                    .skip(1),
            );
            let mut outline = right.clone();
            outline.extend(right.iter().rev().skip(1).map(|[x, y]| [24.0 - x, *y]));
            lines.push(outline);
            lines.push(quad([12.0, 6.4], [16.6, 12.6], [13.2, 20.4], 10));
        }
        Glyph::AnimationFolder => {
            lines.push(vec![
                [3.6, 6.6],
                [9.4, 6.6],
                [11.2, 8.8],
                [20.4, 8.8],
                [20.4, 18.8],
                [3.6, 18.8],
                [3.6, 6.6],
            ]);
            shapes
                .fills
                .push(vec![[10.0, 11.4], [15.4, 13.8], [10.0, 16.2]]);
        }
        Glyph::NewCel => {
            // A sheet with a plus at its corner.
            lines.push(vec![[5.0, 4.4], [14.6, 4.4], [14.6, 12.4]]);
            lines.push(vec![[5.0, 4.4], [5.0, 19.6], [12.4, 19.6]]);
            lines.push(vec![[17.6, 13.4], [17.6, 21.0]]);
            lines.push(vec![[13.8, 17.2], [21.4, 17.2]]);
        }
        Glyph::Symmetry => {
            for y in [2., 10., 18.] {
                lines.push(vec![[12., y], [12., y + 4.]]);
            }
            lines.push(vec![[2., 18.], [8., 6.], [8., 18.], [2., 18.]]);
            shapes.fills.push(vec![[22., 18.], [16., 6.], [16., 18.]]);
        }
        Glyph::TurnLeft => turned_page(&mut shapes, true),
        Glyph::TurnRight => turned_page(&mut shapes, false),
        Glyph::MirrorView => {
            // The view's corners, as fitting it, round a small mirrored pair.
            lines.push(vec![[4.6, 8.6], [4.6, 4.6], [8.6, 4.6]]);
            lines.push(vec![[15.4, 4.6], [19.4, 4.6], [19.4, 8.6]]);
            lines.push(vec![[19.4, 15.4], [19.4, 19.4], [15.4, 19.4]]);
            lines.push(vec![[8.6, 19.4], [4.6, 19.4], [4.6, 15.4]]);
            lines.push(vec![[12.0, 7.6], [12.0, 16.4]]);
            shapes
                .fills
                .push(vec![[10.2, 9.0], [7.0, 12.0], [10.2, 15.0]]);
            lines.push(vec![[13.8, 9.0], [17.0, 12.0], [13.8, 15.0], [13.8, 9.0]]);
        }
        Glyph::Restyle => {
            // A drawn line over two settings, its colour and width.
            lines.push(quad([4.4, 9.4], [9.0, 2.6], [12.0, 7.4], 12));
            lines.push(quad([12.0, 7.4], [15.0, 12.2], [19.6, 5.4], 12));
            for (y, knob) in [(14.2, 8.4), (19.6, 15.6)] {
                lines.push(vec![[4.4, y], [19.6, y]]);
                shapes.fills.push(circle([knob, y], 2.2, 12));
            }
        }
        Glyph::LayerClip => {
            // An indented layer points to the base underneath it.
            lines.push(vec![
                [10., 3.],
                [22., 3.],
                [22., 11.],
                [10., 11.],
                [10., 3.],
            ]);
            shapes
                .fills
                .push(vec![[2., 16.], [22., 16.], [22., 22.], [2., 22.]]);
            lines.push(vec![[7., 5.], [4.5, 5.], [4.5, 11.]]);
            shapes.fills.push(vec![[0.5, 9.5], [8.5, 9.5], [4.5, 14.]]);
        }
        Glyph::Reference => {
            shapes.fills.push(vec![[7., 7.], [12., 2.], [17., 7.]]);
            lines.push(vec![[9., 7.], [9., 12.], [15., 12.], [15., 7.]]);
            lines.push(vec![[9., 12.], [7., 21.], [17., 21.], [15., 12.]]);
            lines.push(vec![[5., 21.], [19., 21.]]);
            for [x, y] in [[6., 2.], [18., 22.]] {
                lines.push(vec![[x, 9.], [y, 7.]]);
                lines.push(vec![[x, 10.], [y, 12.]]);
            }
        }
        Glyph::LayerColor => {} // The two swatches are painted in colour.
        Glyph::Outline => {
            lines.push(circle([12., 12.], 9., 32));
            lines.push(circle([12., 12.], 5., 24));
        }
        Glyph::AlphaLock => {
            // 2x2 transparency checkerboard in the top-left, paired with a
            // small lock in the bottom-right so it reads apart from Layer Lock
            // even without colour.
            shapes.fills.push(square(5.2, 5.2, 2.6));
            shapes.fills.push(square(10.4, 10.4, 2.6));
            lines.push(vec![[2.6, 13.0], [2.6, 2.6], [13.0, 2.6], [13.0, 7.8]]);
            let mut shackle = vec![[13.8, 15.0]];
            shackle.extend((0..=10).map(|step| {
                let angle = PI + PI * f64::from(step) / 10.0;
                [16.4 + 2.6 * angle.cos(), 13.4 + 2.6 * angle.sin()]
            }));
            shackle.push([19.0, 15.0]);
            lines.push(shackle);
            shapes
                .fills
                .push(vec![[12.0, 15.0], [20.8, 15.0], [20.8, 21.2], [12.0, 21.2]]);
        }
        Glyph::Lock => {
            let mut shackle = vec![[8.4, 11.0]];
            shackle.extend((0..=12).map(|step| {
                let angle = PI + PI * f64::from(step) / 12.0;
                [12.0 + 3.6 * angle.cos(), 8.4 + 3.6 * angle.sin()]
            }));
            shackle.push([15.6, 11.0]);
            lines.push(shackle);
            lines.push(vec![
                [6.0, 11.0],
                [18.0, 11.0],
                [18.0, 20.0],
                [6.0, 20.0],
                [6.0, 11.0],
            ]);
            shapes.fills.push(circle([12.0, 15.4], 1.3, 12));
        }
        Glyph::Gradient => {
            lines.push(vec![[2., 5.], [22., 5.], [22., 19.], [2., 19.], [2., 5.]]);
        }
        Glyph::Shape => {
            lines.push(vec![[8., 9.], [3., 9.], [3., 21.], [15., 21.], [15., 16.]]);
            lines.push(circle([15., 9.], 6., 32));
        }
        Glyph::Blend => {
            let mut drop = quad([12., 2.], [5., 10.], [5., 14.], 14);
            drop.extend(quad([5., 14.], [5., 21.], [12., 21.], 12));
            drop.extend(quad([12., 21.], [19., 21.], [19., 14.], 12));
            drop.extend(quad([19., 14.], [19., 10.], [12., 2.], 14));
            lines.push(drop);
            lines.push(quad([5., 14.], [8., 11.], [12., 14.], 10));
            lines.push(quad([12., 14.], [16., 17.], [19., 14.], 10));
        }
    }
    shapes
}

fn mix_seed(value: u64) -> u64 {
    let mut value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn seeded_angle(seed: u64, channel: u64) -> f64 {
    (mix_seed(seed.wrapping_add(channel)) % 6283) as f64 / 1000.0
}

fn densify(source: &[[f64; 2]], step: f64) -> Points {
    let Some(first) = source.first() else {
        return Vec::new();
    };
    let mut result = vec![*first];
    for pair in source.windows(2) {
        let [from, to] = [pair[0], pair[1]];
        let length = (to[0] - from[0]).hypot(to[1] - from[1]);
        let pieces = ((length / step) as usize).max(1);
        for piece in 1..=pieces {
            let t = piece as f64 / pieces as f64;
            result.push([
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
            ]);
        }
    }
    result
}

fn wobbled(source: &[[f64; 2]], seed: u64, amplitude: f64, phase: f64) -> Points {
    let dense = densify(source, 1.8);
    let a1 = seeded_angle(seed, 1) + phase;
    let a2 = seeded_angle(seed, 2) + phase * 1.4;
    let a3 = seeded_angle(seed, 3) + phase * 0.8;
    let a4 = seeded_angle(seed, 4) + phase * 1.2;
    let mut travelled = 0.0;
    dense
        .iter()
        .enumerate()
        .map(|(index, point)| {
            if index > 0 {
                let before = dense[index - 1];
                travelled += (point[0] - before[0]).hypot(point[1] - before[1]);
            }
            let dx = amplitude
                * (0.62 * (travelled * 0.55 + a1).sin() + 0.38 * (travelled * 1.35 + a2).sin());
            let dy = amplitude
                * (0.62 * (travelled * 0.62 + a3).sin() + 0.38 * (travelled * 1.21 + a4).sin());
            [point[0] + dx, point[1] + dy]
        })
        .collect()
}

/// Draws `glyph` filling the square `rect` in `color`; `phase` moves its
/// wobble, 0 at rest.
pub fn paint(painter: &egui::Painter, rect: Rect, glyph: Glyph, color: Color32, phase: f64) {
    paint_on(painter, rect, glyph, color, phase, crate::theme::panel());
}

pub fn paint_on(
    painter: &egui::Painter,
    rect: Rect,
    glyph: Glyph,
    color: Color32,
    phase: f64,
    background: Color32,
) {
    let scale = rect.width() / 24.0;
    let to_screen = |points: Points| -> Vec<Pos2> {
        points
            .into_iter()
            .map(|[x, y]| rect.min + egui::vec2(x as f32 * scale, y as f32 * scale))
            .collect()
    };
    if glyph == Glyph::LayerColor {
        let (light, blue) = if color == crate::theme::disabled() {
            (background, color)
        } else {
            (Color32::WHITE, Color32::from_rgb(54, 134, 255))
        };
        for (x, y, fill) in [(8.5, 8.5, light), (15.5, 15.5, blue)] {
            let centre = rect.min + egui::vec2(x, y) * scale;
            painter.circle_filled(centre, 8. * scale, background);
            painter.circle(centre, 6.3 * scale, fill, Stroke::new(1.6 * scale, color));
        }
        return;
    }
    let seed = (glyph as u64).wrapping_mul(0x51ED_2701).wrapping_add(7);
    let shapes = shapes(glyph);
    if glyph == Glyph::Gradient {
        let mut ramp = egui::Mesh::default();
        for (x, ink) in [(2., color), (22., Color32::TRANSPARENT)] {
            for y in [5., 19.] {
                ramp.colored_vertex(rect.min + egui::vec2(x, y) * scale, ink);
            }
        }
        ramp.add_triangle(0, 1, 2);
        ramp.add_triangle(1, 2, 3);
        painter.add(Shape::mesh(ramp));
    }
    // Marquee dashes and transform handles have to stay aligned even at toolbar size.
    if matches!(
        glyph,
        Glyph::Pen
            | Glyph::Airbrush
            | Glyph::Blend
            | Glyph::Eraser
            | Glyph::Lasso
            | Glyph::Wand
            | Glyph::Bucket
            | Glyph::Gradient
            | Glyph::Text
            | Glyph::Shape
            | Glyph::Symmetry
            | Glyph::MoveLayer
            | Glyph::Eyedropper
            | Glyph::Deselect
            | Glyph::InvertSelection
            | Glyph::Crop
            | Glyph::Expand
            | Glyph::Shrink
            | Glyph::ClearInside
            | Glyph::ClearOutside
            | Glyph::CopyPaste
            | Glyph::CutPaste
            | Glyph::Scale
            | Glyph::FillSelection
            | Glyph::Tone
            | Glyph::LauncherSettings
            | Glyph::MirrorHorizontal
            | Glyph::MirrorVertical
            | Glyph::Confirm
            | Glyph::LayerMore
            | Glyph::LayerAdd
            | Glyph::GroupAdd
            | Glyph::MergeDown
            | Glyph::LayerMask
            | Glyph::LayerClip
            | Glyph::Reference
            | Glyph::Outline
            | Glyph::Lock
            | Glyph::AlphaLock
            | Glyph::LayerTrash
    ) {
        for line in shapes.lines {
            painter.add(Shape::line(
                to_screen(line),
                Stroke::new(1.65 * scale, color),
            ));
        }
        for fill in shapes.fills {
            painter.add(Shape::convex_polygon(to_screen(fill), color, Stroke::NONE));
        }
        for hole in shapes.cutouts {
            painter.add(Shape::convex_polygon(
                to_screen(hole),
                background,
                Stroke::NONE,
            ));
        }
        if shapes.badge {
            let center = rect.min + egui::vec2(17.5, 17.5) * scale;
            painter.circle_filled(center, 5.8 * scale, color);
            for offset in [egui::vec2(3.8, 0.), egui::vec2(0., 3.8)] {
                painter.line_segment(
                    [center - offset * scale, center + offset * scale],
                    Stroke::new(1.8 * scale, background),
                );
            }
        }
        return;
    }
    for (index, line) in shapes.lines.iter().enumerate() {
        let points = to_screen(wobbled(line, seed + index as u64 * 131, 0.5, phase));
        // Round caps, as the 2.2.13 pen draws them.
        for end in [points.first(), points.last()].into_iter().flatten() {
            painter.circle_filled(*end, scale, color);
        }
        painter.add(Shape::line(points, Stroke::new(2.0 * scale, color)));
    }
    for (index, fill) in shapes.fills.iter().enumerate() {
        let points = to_screen(wobbled(fill, seed + 977 + index as u64 * 131, 0.5, phase));
        painter.add(Shape::convex_polygon(
            points,
            color,
            Stroke::new(1.4 * scale, color),
        ));
    }
}
