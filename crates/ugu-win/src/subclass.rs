// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A window subclass that owns the data its procedure reads.

use std::ptr::NonNull;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Shell::{RemoveWindowSubclass, SUBCLASSPROC, SetWindowSubclass};

/// Keeps `proc` on a window with `data` until dropped. The procedure gets
/// `data` as its last argument, a `*const T`.
pub(crate) struct Subclass<T> {
    hwnd: HWND,
    proc: SUBCLASSPROC,
    id: usize,
    // A raw pointer, not a `Box`: the procedure reads through it while this
    // value is moved and used, which a `Box`'s unique ownership forbids.
    data: NonNull<T>,
}

impl<T> Subclass<T> {
    /// # Safety
    /// `hwnd` must be a live window owned by the calling thread, which must
    /// also be the thread that drops the returned value, and `proc` must
    /// read its data only as a shared `T`.
    pub(crate) unsafe fn install(
        hwnd: HWND,
        proc: SUBCLASSPROC,
        id: usize,
        data: T,
    ) -> Result<Self, &'static str> {
        let data = NonNull::from(Box::leak(Box::new(data)));
        // SAFETY: the data stays allocated until `Drop` has removed the subclass.
        if unsafe { SetWindowSubclass(hwnd, proc, id, data.as_ptr() as usize) } == 0 {
            // SAFETY: leaked above and never handed to Windows.
            drop(unsafe { Box::from_raw(data.as_ptr()) });
            return Err("SetWindowSubclass failed");
        }
        Ok(Self {
            hwnd,
            proc,
            id,
            data,
        })
    }

    pub(crate) fn data(&self) -> &T {
        // SAFETY: allocated in `install` and freed only in `Drop`.
        unsafe { self.data.as_ref() }
    }
}

impl<T> Drop for Subclass<T> {
    fn drop(&mut self) {
        // SAFETY: removing a subclass from a destroyed window fails harmlessly;
        // once removed, the procedure no longer reads the data.
        unsafe {
            RemoveWindowSubclass(self.hwnd, self.proc, self.id);
            drop(Box::from_raw(self.data.as_ptr()));
        }
    }
}
