// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Keeps one window: a later start hands the document named on its command
//! line, if any, to the window already open and ends, so that opening a
//! file from the shell adds a tab there and starting the app again brings
//! that window to the front.
//!
//! The message goes with `WM_COPYDATA` to the topmost window of the class,
//! which is the one used last. Starts are serialized by a named mutex held
//! until the window can receive, so files opened together from the shell
//! all reach the first window instead of each making their own.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, IsIconic, SMTO_ABORTIFHUNG,
    SMTO_BLOCK, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, ShowWindow, WM_COPYDATA,
    WM_NCDESTROY,
};

use crate::subclass::Subclass;

const SUBCLASS_ID: usize = 0x5547_4F50;
/// Marks a `WM_COPYDATA` as a document for this app.
const DOCUMENT: usize = 0x5547_4F50;
const ACCEPTED: LRESULT = 1;
const SEND_TIMEOUT_MS: u32 = 5_000;
/// A start that holds the lock longer than this is taken as stuck.
const START_TIMEOUT_MS: u32 = 15_000;
/// Longer messages are not documents of this app.
const LONGEST_MESSAGE: usize = 1 << 16;

/// Held from a start with a document until its window receives documents.
pub struct StartLock(HANDLE);

impl StartLock {
    /// Waits for other starts with a document. `None` when the lock cannot
    /// be made or is held too long, and the start goes on without it.
    pub fn take(name: &str) -> Option<Self> {
        let name = wide(name.as_ref());
        // SAFETY: `name` is NUL-terminated and outlives the call.
        let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if mutex.is_null() {
            return None;
        }
        // SAFETY: `mutex` is a handle this function owns.
        match unsafe { WaitForSingleObject(mutex, START_TIMEOUT_MS) } {
            // An abandoned lock belonged to a start that crashed.
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Self(mutex)),
            _ => {
                // SAFETY: as above, and not used again.
                unsafe { CloseHandle(mutex) };
                None
            }
        }
    }
}

impl Drop for StartLock {
    fn drop(&mut self) {
        // SAFETY: the mutex is owned by this thread, which took it.
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

/// Gives `document`, or with none just the start, to the topmost window of
/// `class` that takes them for `key`, which names the installation and data
/// folders so that test runs and other installations keep to their own
/// windows. Lets that window come to the front. `false` when no window took
/// it.
pub fn hand_over(class: &str, key: &str, document: Option<&Path>) -> bool {
    let class = wide(class.as_ref());
    let mut message: Vec<u16> = key.encode_utf16().collect();
    message.push(0);
    if let Some(document) = document {
        message.extend(document.as_os_str().encode_wide());
    }
    let data = COPYDATASTRUCT {
        dwData: DOCUMENT,
        cbData: (message.len() * 2) as u32,
        lpData: message.as_ptr() as *mut _,
    };
    let mut after: HWND = std::ptr::null_mut();
    loop {
        // SAFETY: `class` is NUL-terminated; a null parent searches the
        // top-level windows in z-order, after `after`.
        let window = unsafe {
            FindWindowExW(
                std::ptr::null_mut(),
                after,
                class.as_ptr(),
                std::ptr::null(),
            )
        };
        if window.is_null() {
            return false;
        }
        after = window;
        let mut process = 0;
        // SAFETY: `window` came from `FindWindowExW`; a closed one fails.
        unsafe { GetWindowThreadProcessId(window, &mut process) };
        // Only the process the shell started may give the foreground away.
        // SAFETY: plain call without pointers.
        unsafe { AllowSetForegroundWindow(process) };
        let mut result = 0;
        // SAFETY: `data` and `message` outlive the call, which copies them
        // into the receiving process.
        let sent = unsafe {
            SendMessageTimeoutW(
                window,
                WM_COPYDATA,
                0,
                &data as *const COPYDATASTRUCT as LPARAM,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                SEND_TIMEOUT_MS,
                &mut result,
            )
        };
        if sent != 0 && result as LRESULT == ACCEPTED {
            return true;
        }
    }
}

/// Restores `hwnd` if minimized and brings it to the front, which Windows
/// allows after [`hand_over`] let it.
///
/// # Safety
/// `hwnd` must be a window owned by the calling thread.
pub unsafe fn bring_to_front(hwnd: isize) {
    let hwnd = hwnd as HWND;
    // SAFETY: the caller owns the window.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

type Receive = dyn FnMut(Option<PathBuf>) -> bool;

/// Receives documents handed over to one window until dropped.
pub struct DocumentReceiver {
    _subclass: Subclass<Shared>,
}

struct Shared {
    key: Vec<u16>,
    receive: std::cell::RefCell<Box<Receive>>,
}

impl DocumentReceiver {
    /// `receive` is called on the window's thread for each later start for
    /// `key`, with its document if it named one, and says whether it took
    /// it.
    ///
    /// # Safety
    /// `hwnd` must be a live window owned by the calling thread, which must
    /// also be the thread that drops the returned value.
    pub unsafe fn install(
        hwnd: isize,
        key: &str,
        receive: impl FnMut(Option<PathBuf>) -> bool + 'static,
    ) -> Result<Self, &'static str> {
        let shared = Shared {
            key: key.encode_utf16().collect(),
            receive: std::cell::RefCell::new(Box::new(receive)),
        };
        // SAFETY: the caller's promise; `subclass_proc` reads a shared `Shared`.
        let subclass =
            unsafe { Subclass::install(hwnd as HWND, Some(subclass_proc), SUBCLASS_ID, shared) }?;
        Ok(Self {
            _subclass: subclass,
        })
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    match message {
        // Windows drops a null `lparam` sent from another process, but one
        // sent from this process arrives as it is.
        WM_COPYDATA if lparam != 0 => {
            // SAFETY: `data` is the `Shared` installed with this subclass,
            // and a non-null `lparam` of `WM_COPYDATA` points at a `COPYDATASTRUCT`.
            let (shared, copied) = unsafe {
                (
                    &*(data as *const Shared),
                    &*(lparam as *const COPYDATASTRUCT),
                )
            };
            if copied.dwData == DOCUMENT {
                let length = copied.cbData as usize;
                let message: Vec<u16> = if length > LONGEST_MESSAGE * 2 || copied.lpData.is_null() {
                    Vec::new()
                } else {
                    // SAFETY: Windows copied `cbData` bytes to `lpData`,
                    // with no promise of alignment.
                    unsafe { std::slice::from_raw_parts(copied.lpData as *const u8, length) }
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&pair| u16::from_le_bytes(pair))
                        .collect()
                };
                let taken = document_for(&message, &shared.key).is_some_and(|document| {
                    shared
                        .receive
                        .try_borrow_mut()
                        .is_ok_and(|mut receive| receive(document))
                });
                return if taken { ACCEPTED } else { 0 };
            }
        }
        WM_NCDESTROY => {
            // SAFETY: removal during WM_NCDESTROY is the documented clean-up.
            unsafe { RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID) };
        }
        _ => {}
    }
    // SAFETY: forwards the original arguments down the subclass chain.
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

/// A start's message if it is for `key`: the document it named, if any.
fn document_for(message: &[u16], key: &[u16]) -> Option<Option<PathBuf>> {
    let (sent_key, document) = message.split_at(message.iter().position(|&unit| unit == 0)?);
    let document = &document[1..];
    (sent_key == key)
        .then(|| (!document.is_empty()).then(|| PathBuf::from(OsString::from_wide(document))))
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW, WNDCLASSW,
    };

    /// A hidden top-level window of a class only this test uses.
    fn hidden_window(class: &str) -> HWND {
        let class = wide(class.as_ref());
        // SAFETY: the class name outlives both calls; the window stays
        // hidden and is destroyed by the test.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let description = WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..std::mem::zeroed()
            };
            RegisterClassW(&description);
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            )
        }
    }

    #[test]
    fn a_document_reaches_the_window_with_the_same_key_only() {
        let class = format!("UguruguInstanceTest{}", std::process::id());
        let window = hidden_window(&class);
        assert!(!window.is_null());
        let received = Rc::new(RefCell::new(Vec::new()));
        let sink = received.clone();
        // SAFETY: the window belongs to this thread, which drops the receiver.
        let receiver = unsafe {
            DocumentReceiver::install(window as isize, "data", move |path| {
                sink.borrow_mut().push(path);
                true
            })
        }
        .unwrap();

        let document = Path::new(r"C:\그림\고양이 1.ugurugu");
        assert!(hand_over(&class, "data", Some(document)));
        assert!(hand_over(&class, "data", None));
        assert!(!hand_over(&class, "other data", Some(document)));
        assert!(!hand_over(&class, "other data", None));
        assert_eq!(*received.borrow(), [Some(document.to_path_buf()), None]);

        drop(receiver);
        assert!(!hand_over(&class, "data", Some(document)));
        // SAFETY: made above on this thread.
        unsafe { DestroyWindow(window) };
        assert!(!hand_over(&class, "data", None));
    }

    #[test]
    fn a_copy_without_data_is_refused() {
        let class = format!("UguruguInstanceNullTest{}", std::process::id());
        let window = hidden_window(&class);
        assert!(!window.is_null());
        // SAFETY: the window belongs to this thread, which drops the receiver.
        let receiver =
            unsafe { DocumentReceiver::install(window as isize, "data", |_| true) }.unwrap();
        // SAFETY: the window belongs to this thread.
        let answer = unsafe { SendMessageW(window, WM_COPYDATA, 0, 0) };
        assert_eq!(answer, 0);
        drop(receiver);
        // SAFETY: made above on this thread.
        unsafe { DestroyWindow(window) };
    }

    #[test]
    fn a_message_is_read_for_its_key_only() {
        let key: Vec<u16> = "k".encode_utf16().collect();
        assert_eq!(document_for(&[], &key), None);
        assert_eq!(document_for(&[107], &key), None);
        assert_eq!(document_for(&[106, 0, 97], &key), None);
        assert_eq!(document_for(&[107, 0], &key), Some(None));
        assert_eq!(
            document_for(&[107, 0, 97], &key),
            Some(Some(PathBuf::from("a")))
        );
    }

    #[test]
    fn starts_take_turns() {
        let name = format!("Local\\UguruguInstanceTest{}", std::process::id());
        let first = StartLock::take(&name).unwrap();
        let waited = std::thread::spawn({
            let name = name.clone();
            move || {
                let started = std::time::Instant::now();
                drop(StartLock::take(&name).unwrap());
                started.elapsed()
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(first);
        assert!(waited.join().unwrap() >= std::time::Duration::from_millis(150));
    }
}
