// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! The window a dialog belongs to can close while the dialog is on its way
//! to the main thread.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    macos::a_dialog_becomes_a_sheet_of_its_window();
    macos::a_dialog_of_a_closed_window_fails();
}

#[cfg(target_os = "macos")]
mod macos {
    use std::path::PathBuf;
    use std::sync::mpsc::{self, Receiver, TryRecvError};
    use std::time::{Duration, Instant};

    use objc2::rc::{Retained, autoreleasepool};
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSModalResponseCancel, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{NSDate, NSPoint, NSRect, NSRunLoop, NSSize};
    use ugu_platform::dialog::{Dialog, FileType, pick};

    type Answer = Result<Option<PathBuf>, String>;

    const IMAGE: FileType = FileType {
        name: "PNG",
        extensions: &["png"],
    };

    fn window(mtm: MainThreadMarker) -> Retained<NSWindow> {
        NSApplication::sharedApplication(mtm);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(400.0, 300.0));
        // SAFETY: a window made in code is not released when closed, so the
        // `Retained` stays its owner.
        unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                NSWindowStyleMask::Titled,
                NSBackingStoreType::Buffered,
                false,
            );
            window.setReleasedWhenClosed(false);
            window
        }
    }

    fn view_of(window: &NSWindow) -> isize {
        let view = window.contentView().expect("a window has a content view");
        Retained::as_ptr(&view) as isize
    }

    fn pick_from_a_thread(owner: isize) -> Receiver<Answer> {
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(pick(owner, &Dialog::Open(IMAGE)));
        });
        receive
    }

    /// Runs the main thread's loop, which the main queue is part of, until
    /// `done` returns a value.
    fn run_until<T>(mut done: impl FnMut() -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(value) = done() {
                return value;
            }
            assert!(Instant::now() < deadline, "nothing came in 20 seconds");
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.02));
        }
    }

    fn answer_of(answers: &Receiver<Answer>) -> Option<Answer> {
        match answers.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => panic!("the dialog thread ended without an answer"),
        }
    }

    pub fn a_dialog_becomes_a_sheet_of_its_window() {
        let mtm = MainThreadMarker::new().expect("the test runs on the main thread");
        let window = window(mtm);
        let answers = pick_from_a_thread(view_of(&window));
        let sheet = run_until(|| {
            assert!(answer_of(&answers).is_none(), "answered with no sheet");
            window.attachedSheet()
        });
        window.endSheet_returnCode(&sheet, NSModalResponseCancel);
        assert_eq!(run_until(|| answer_of(&answers)), Ok(None));
    }

    pub fn a_dialog_of_a_closed_window_fails() {
        let mtm = MainThreadMarker::new().expect("the test runs on the main thread");
        let owner = autoreleasepool(|_| view_of(&window(mtm)));
        let answers = pick_from_a_thread(owner);
        let answer = run_until(|| answer_of(&answers));
        assert!(answer.is_err(), "a dialog was shown: {answer:?}");
    }
}
