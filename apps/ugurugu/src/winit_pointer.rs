// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Pointer input from winit's window events, on the OSes where the app does
//! not read the OS's pointer messages itself. winit stamps no times, so a
//! sample has the time it reached the UI thread, and the mouse has no
//! pressure. These events go to `InputRouter` instead of egui-winit, as on
//! Windows, so egui and the canvas see the same samples.

use ugu_platform::clock::{self, Ticks};
use ugu_platform::pointer::{Buttons, PointerEvent, PointerId, PointerKind, PointerSample};
use winit::event::{
    DeviceId, ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent,
};

const MOUSE: PointerId = PointerId(0);

#[derive(Default)]
pub struct WinitPointer {
    /// Where the mouse last was, in client physical pixels.
    position: Option<[f64; 2]>,
    buttons: Buttons,
    frame: u32,
    /// Slot i owns pointer i + 1 until lift or cancellation. A native touch
    /// ID is 64 bits and only identifies a finger on its own device.
    touches: Vec<Option<(DeviceId, u64)>>,
    /// Suppresses the mouse events the OS makes of a pen read natively: while
    /// a `zwp_tablet_v2` or `XInput2` stylus is in proximity, and on macOS
    /// while winit's events come from the pen's.
    pen_in_proximity: bool,
}

impl WinitPointer {
    /// The mouse events the pen's arrival makes: buttons the mouse holds are
    /// let go, since their releases will be suppressed and whatever they
    /// were dragging would never end.
    #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
    pub fn set_pen_in_proximity(&mut self, in_proximity: bool) -> Vec<PointerEvent> {
        self.set_pen_in_proximity_at(in_proximity, clock::now())
    }

    #[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
    fn set_pen_in_proximity_at(&mut self, in_proximity: bool, time: Ticks) -> Vec<PointerEvent> {
        let arrived = in_proximity && !self.pen_in_proximity;
        self.pen_in_proximity = in_proximity;
        if arrived && !self.buttons.is_empty() {
            self.buttons = Buttons::empty();
            return self.mouse(time);
        }
        Vec::new()
    }

    /// The pointer events `event` makes, or `None` when it is not pointer
    /// input and belongs to egui-winit.
    pub fn translate(&mut self, event: &WindowEvent) -> Option<Vec<PointerEvent>> {
        self.translate_at(event, clock::now())
    }

    fn translate_at(&mut self, event: &WindowEvent, time: Ticks) -> Option<Vec<PointerEvent>> {
        let events = match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.position = Some([position.x, position.y]);
                if self.pen_in_proximity {
                    Vec::new()
                } else {
                    self.mouse(time)
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let Some(button) = buttons_of(*button) else {
                    return Some(Vec::new());
                };
                if self.pen_in_proximity {
                    if *state == ElementState::Released {
                        self.buttons = self.buttons.difference(button);
                    }
                    Vec::new()
                } else {
                    self.buttons = match state {
                        ElementState::Pressed => self.buttons.union(button),
                        ElementState::Released => self.buttons.difference(button),
                    };
                    self.mouse(time)
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.position = None;
                if self.pen_in_proximity {
                    Vec::new()
                } else {
                    vec![PointerEvent::Leave { pointer: MOUSE }]
                }
            }
            WindowEvent::CursorEntered { .. } => Vec::new(),
            WindowEvent::MouseWheel { delta, .. } => {
                let Some(position) = self.position else {
                    return Some(Vec::new());
                };
                let [x, y] = match *delta {
                    MouseScrollDelta::LineDelta(x, y) => [x, y],
                    MouseScrollDelta::PixelDelta(delta) => {
                        return Some(vec![PointerEvent::Scroll {
                            position,
                            delta: [delta.x, delta.y],
                            time,
                        }]);
                    }
                };
                [(y, false), (x, true)]
                    .into_iter()
                    .filter(|&(delta, _)| delta != 0.0)
                    .map(|(delta, horizontal)| PointerEvent::Wheel {
                        position,
                        delta,
                        horizontal,
                        time,
                    })
                    .collect()
            }
            WindowEvent::PinchGesture { delta, .. } => match self.position {
                Some(position) => vec![PointerEvent::Magnify {
                    position,
                    delta: *delta,
                    time,
                }],
                None => Vec::new(),
            },
            // winit counts counterclockwise.
            WindowEvent::RotationGesture { delta, .. } => match self.position {
                Some(position) => vec![PointerEvent::Rotate {
                    position,
                    degrees: -f64::from(*delta),
                    time,
                }],
                None => Vec::new(),
            },
            WindowEvent::Touch(touch) => {
                let contact = (touch.device_id, touch.id);
                let slot = match self.touches.iter().position(|&id| id == Some(contact)) {
                    Some(slot) => slot,
                    None if touch.phase == TouchPhase::Started => {
                        if let Some(slot) = self.touches.iter().position(Option::is_none) {
                            self.touches[slot] = Some(contact);
                            slot
                        } else {
                            self.touches.push(Some(contact));
                            self.touches.len() - 1
                        }
                    }
                    None => return Some(Vec::new()),
                };
                let pointer = PointerId(u32::try_from(slot + 1).expect("one pointer per finger"));
                if matches!(touch.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
                    self.touches[slot] = None;
                }
                if touch.phase == TouchPhase::Cancelled {
                    return Some(vec![PointerEvent::CaptureLost { pointer }]);
                }
                let buttons = match touch.phase {
                    TouchPhase::Started | TouchPhase::Moved => Buttons::PRIMARY,
                    TouchPhase::Ended | TouchPhase::Cancelled => Buttons::empty(),
                };
                let sample = self.sample(
                    [touch.location.x, touch.location.y],
                    touch.force.map(|force| force.normalized() as f32),
                    buttons,
                    time,
                );
                vec![PointerEvent::Samples {
                    pointer,
                    kind: PointerKind::Touch,
                    samples: vec![sample],
                }]
            }
            _ => return None,
        };
        Some(events)
    }

    fn mouse(&mut self, time: Ticks) -> Vec<PointerEvent> {
        let Some(position) = self.position else {
            return Vec::new();
        };
        let sample = self.sample(position, None, self.buttons, time);
        vec![PointerEvent::Samples {
            pointer: MOUSE,
            kind: PointerKind::Mouse,
            samples: vec![sample],
        }]
    }

    fn sample(
        &mut self,
        position: [f64; 2],
        pressure: Option<f32>,
        buttons: Buttons,
        time: Ticks,
    ) -> PointerSample {
        self.frame = self.frame.wrapping_add(1);
        PointerSample {
            position,
            pressure,
            tilt: None,
            twist: None,
            buttons,
            in_contact: !buttons.is_empty(),
            inverted: false,
            time,
            frame_id: self.frame,
        }
    }
}

fn buttons_of(button: MouseButton) -> Option<Buttons> {
    Some(match button {
        MouseButton::Left => Buttons::PRIMARY,
        MouseButton::Right => Buttons::SECONDARY,
        MouseButton::Middle => Buttons::MIDDLE,
        MouseButton::Back => Buttons::X1,
        MouseButton::Forward => Buttons::X2,
        MouseButton::Other(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use winit::dpi::PhysicalPosition;

    use super::*;

    fn moved(x: f64, y: f64) -> WindowEvent {
        WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(x, y),
        }
    }

    fn button(state: ElementState, button: MouseButton) -> WindowEvent {
        WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state,
            button,
        }
    }

    fn mouse_samples(events: Vec<PointerEvent>) -> Vec<([f64; 2], Buttons)> {
        events
            .into_iter()
            .flat_map(|event| match event {
                PointerEvent::Samples {
                    pointer: MOUSE,
                    kind: PointerKind::Mouse,
                    samples,
                } => samples,
                other => panic!("not a mouse sample: {other:?}"),
            })
            .map(|sample| (sample.position, sample.buttons))
            .collect()
    }

    #[test]
    fn a_press_drag_and_release_are_mouse_samples_where_the_cursor_is() {
        let mut pointer = WinitPointer::default();
        let mut take = |event| pointer.translate_at(&event, Ticks(1)).unwrap();
        assert_eq!(
            mouse_samples(take(moved(10.0, 20.0))),
            [([10.0, 20.0], Buttons::empty())]
        );
        assert_eq!(
            mouse_samples(take(button(ElementState::Pressed, MouseButton::Left))),
            [([10.0, 20.0], Buttons::PRIMARY)]
        );
        assert_eq!(
            mouse_samples(take(moved(30.0, 25.0))),
            [([30.0, 25.0], Buttons::PRIMARY)]
        );
        assert_eq!(
            mouse_samples(take(button(ElementState::Pressed, MouseButton::Middle))),
            [([30.0, 25.0], Buttons::PRIMARY.union(Buttons::MIDDLE))]
        );
        assert_eq!(
            mouse_samples(take(button(ElementState::Released, MouseButton::Left))),
            [([30.0, 25.0], Buttons::MIDDLE)]
        );
    }

    #[test]
    fn nothing_is_sampled_before_the_cursor_is_known() {
        let mut pointer = WinitPointer::default();
        let pressed = button(ElementState::Pressed, MouseButton::Left);
        assert_eq!(pointer.translate_at(&pressed, Ticks(1)), Some(Vec::new()));
        // The button stays down for the first position.
        assert_eq!(
            mouse_samples(pointer.translate_at(&moved(5.0, 5.0), Ticks(2)).unwrap()),
            [([5.0, 5.0], Buttons::PRIMARY)]
        );
    }

    #[test]
    fn the_wheel_and_touchpad_act_where_the_cursor_is_and_leaving_forgets_it() {
        let mut pointer = WinitPointer::default();
        pointer.translate_at(&moved(7.0, 8.0), Ticks(1));
        let wheel = |delta| WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        };
        assert_eq!(
            pointer.translate_at(&wheel(MouseScrollDelta::LineDelta(0.5, -2.0)), Ticks(2)),
            Some(vec![
                PointerEvent::Wheel {
                    position: [7.0, 8.0],
                    delta: -2.0,
                    horizontal: false,
                    time: Ticks(2),
                },
                PointerEvent::Wheel {
                    position: [7.0, 8.0],
                    delta: 0.5,
                    horizontal: true,
                    time: Ticks(2),
                },
            ])
        );
        assert_eq!(
            pointer.translate_at(
                &wheel(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
                    3.0, -4.0
                ))),
                Ticks(3)
            ),
            Some(vec![PointerEvent::Scroll {
                position: [7.0, 8.0],
                delta: [3.0, -4.0],
                time: Ticks(3),
            }])
        );
        let pinch = WindowEvent::PinchGesture {
            device_id: DeviceId::dummy(),
            delta: 0.25,
            phase: TouchPhase::Moved,
        };
        assert_eq!(
            pointer.translate_at(&pinch, Ticks(4)),
            Some(vec![PointerEvent::Magnify {
                position: [7.0, 8.0],
                delta: 0.25,
                time: Ticks(4),
            }])
        );
        let turn = WindowEvent::RotationGesture {
            device_id: DeviceId::dummy(),
            delta: 10.0,
            phase: TouchPhase::Moved,
        };
        assert_eq!(
            pointer.translate_at(&turn, Ticks(5)),
            Some(vec![PointerEvent::Rotate {
                position: [7.0, 8.0],
                degrees: -10.0,
                time: Ticks(5),
            }]),
            "counterclockwise in winit"
        );
        let left = WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        };
        assert_eq!(
            pointer.translate_at(&left, Ticks(6)),
            Some(vec![PointerEvent::Leave { pointer: MOUSE }])
        );
        assert_eq!(
            pointer.translate_at(&wheel(MouseScrollDelta::LineDelta(0.0, 1.0)), Ticks(7)),
            Some(Vec::new())
        );
    }

    #[test]
    fn other_window_events_stay_with_egui() {
        let mut pointer = WinitPointer::default();
        assert_eq!(
            pointer.translate_at(&WindowEvent::Focused(true), Ticks(1)),
            None
        );
    }

    #[test]
    fn a_pen_arriving_lets_go_of_the_buttons_the_mouse_holds() {
        let mut pointer = WinitPointer::default();
        pointer.translate_at(&moved(10.0, 20.0), Ticks(1));
        pointer.translate_at(&button(ElementState::Pressed, MouseButton::Left), Ticks(2));
        assert_eq!(
            mouse_samples(pointer.set_pen_in_proximity_at(true, Ticks(3))),
            [([10.0, 20.0], Buttons::empty())]
        );
        assert!(pointer.set_pen_in_proximity_at(true, Ticks(4)).is_empty());
        assert!(pointer.set_pen_in_proximity_at(false, Ticks(5)).is_empty());

        let mut idle = WinitPointer::default();
        idle.translate_at(&moved(10.0, 20.0), Ticks(1));
        assert!(idle.set_pen_in_proximity_at(true, Ticks(2)).is_empty());
    }

    #[test]
    fn pen_proximity_suppresses_synthesized_mouse_moves_and_clicks_until_cleared() {
        let mut pointer = WinitPointer::default();
        pointer.set_pen_in_proximity(true);
        assert_eq!(
            pointer.translate_at(&moved(40.0, 50.0), Ticks(1)),
            Some(Vec::new())
        );
        assert_eq!(
            pointer.translate_at(&button(ElementState::Pressed, MouseButton::Left), Ticks(2)),
            Some(Vec::new())
        );
        // Wheel events still use the tracked cursor location while pen hovers.
        let wheel = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::LineDelta(0.0, 1.0),
            phase: TouchPhase::Moved,
        };
        assert_eq!(
            pointer.translate_at(&wheel, Ticks(3)),
            Some(vec![PointerEvent::Wheel {
                position: [40.0, 50.0],
                delta: 1.0,
                horizontal: false,
                time: Ticks(3),
            }])
        );

        // Once the pen leaves proximity, real mouse moves emit clean samples
        // with no stuck button from the suppressed press.
        pointer.set_pen_in_proximity(false);
        assert_eq!(
            mouse_samples(pointer.translate_at(&moved(60.0, 70.0), Ticks(4)).unwrap()),
            [([60.0, 70.0], Buttons::empty())]
        );
    }

    #[test]
    fn concurrent_touches_keep_distinct_pointers_until_lift_or_cancellation() {
        let mut pointer = WinitPointer::default();
        let mut send = |id, phase| {
            let touch = WindowEvent::Touch(winit::event::Touch {
                device_id: DeviceId::dummy(),
                phase,
                location: PhysicalPosition::new(10.0, 20.0),
                force: None,
                id,
            });
            let events = pointer.translate_at(&touch, Ticks(1)).unwrap();
            match events.as_slice() {
                [PointerEvent::Samples { pointer, .. }] if phase != TouchPhase::Cancelled => {
                    *pointer
                }
                [PointerEvent::CaptureLost { pointer }] if phase == TouchPhase::Cancelled => {
                    *pointer
                }
                _ => panic!("unexpected touch events: {events:?}"),
            }
        };
        let high = 1_u64 << 32;
        let first = send(1, TouchPhase::Started);
        let second = send(high, TouchPhase::Started);
        assert_ne!(first, second);
        assert_eq!(send(1, TouchPhase::Cancelled), first);
        assert_eq!(send(3, TouchPhase::Started), first);
        assert_eq!(send(high, TouchPhase::Moved), second);
        assert_eq!(send(high, TouchPhase::Ended), second);
        assert_eq!(send(3, TouchPhase::Ended), first);
        assert!(pointer.touches.iter().all(Option::is_none));
    }

    #[test]
    fn touch_id_at_u32_max_does_not_overflow_or_collide_with_mouse() {
        let mut pointer = WinitPointer::default();
        let touch = WindowEvent::Touch(winit::event::Touch {
            device_id: DeviceId::dummy(),
            phase: TouchPhase::Started,
            location: winit::dpi::PhysicalPosition::new(10.0, 20.0),
            force: None,
            id: u64::from(u32::MAX),
        });
        let events = pointer.translate_at(&touch, Ticks(1)).unwrap();
        let [PointerEvent::Samples { pointer: id, .. }] = events.as_slice() else {
            panic!("expected touch samples");
        };
        assert_ne!(*id, MOUSE);
    }
}
