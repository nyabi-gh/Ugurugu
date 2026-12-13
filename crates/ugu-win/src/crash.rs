// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! A note of a crash that Rust cannot catch, such as an access violation in
//! a driver, written by the unhandled exception filter. The filter runs in a
//! broken process, so it allocates nothing: the file name and the heading
//! are made beforehand, and the note is UTF-16 so that module paths need no
//! conversion.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, WriteFile,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, SetUnhandledExceptionFilter,
};
use windows_sys::Win32::System::Memory::{MEM_IMAGE, MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows_sys::Win32::System::ProcessStatus::K32GetMappedFileNameW;
use windows_sys::Win32::System::Threading::GetCurrentProcess;

struct Note {
    /// Null-terminated.
    path: Vec<u16>,
    /// Starts with the byte order mark.
    heading: Vec<u16>,
}

static NOTE: OnceLock<Note> = OnceLock::new();
/// Whether the filter has begun a note.
static NOTED: AtomicBool = AtomicBool::new(false);

/// From now on, a crash no handler takes writes `path` (UTF-16) with
/// `heading` and then the exception code, the address and the module it is
/// in. Windows Error Reporting still runs after it.
pub fn note_crashes(path: &Path, heading: &str) {
    let note = Note {
        path: path.as_os_str().encode_wide().chain([0]).collect(),
        heading: [0xFEFF].into_iter().chain(heading.encode_utf16()).collect(),
    };
    if NOTE.set(note).is_ok() {
        // SAFETY: the filter is a function that lives as long as the
        // process.
        unsafe { SetUnhandledExceptionFilter(Some(filter)) };
    }
}

unsafe extern "system" fn filter(pointers: *const EXCEPTION_POINTERS) -> i32 {
    const CONTINUE_SEARCH: i32 = 0;
    let Some(note) = NOTE.get() else {
        return CONTINUE_SEARCH;
    };
    // Once: a second crash, on another thread at the same time or in this
    // filter itself, would write over the first note or never end.
    if NOTED.swap(true, Ordering::SeqCst) {
        return CONTINUE_SEARCH;
    }
    // SAFETY: Windows passes valid exception pointers to the filter.
    let (code, address) = unsafe {
        let record = &*(*pointers).ExceptionRecord;
        (
            record.ExceptionCode as u32,
            record.ExceptionAddress as usize,
        )
    };
    let mut text = Text::new();
    text.push_str("\r\nException 0x");
    text.push_hex(u64::from(code), 8);
    text.push_str(" at 0x");
    text.push_hex(address as u64, 16);
    // The module is found from the memory map and its file's name from the
    // kernel, not from the loader, whose lock another thread may hold.
    // SAFETY: the address is only queried, and every buffer's length is given.
    unsafe {
        let mut memory: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        let size = size_of::<MEMORY_BASIC_INFORMATION>();
        if VirtualQuery(address as *const c_void, &mut memory, size) == size
            && memory.Type == MEM_IMAGE
        {
            let base = memory.AllocationBase;
            let mut name = [0u16; 260];
            let length = K32GetMappedFileNameW(
                GetCurrentProcess(),
                base,
                name.as_mut_ptr(),
                name.len() as u32,
            ) as usize;
            text.push_str("\r\nIn ");
            text.push_wide(&name[..length.min(name.len())]);
            text.push_str(" +0x");
            text.push_hex(address.saturating_sub(base as usize) as u64, 8);
        }
    }
    text.push_str("\r\n");
    // SAFETY: the path is null-terminated and every buffer's length is given.
    unsafe {
        let file = CreateFileW(
            note.path.as_ptr(),
            GENERIC_WRITE,
            0,
            std::ptr::null(),
            CREATE_ALWAYS,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if file != INVALID_HANDLE_VALUE {
            let mut written = 0;
            for part in [note.heading.as_slice(), text.as_slice()] {
                WriteFile(
                    file,
                    part.as_ptr().cast(),
                    (part.len() * 2) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                );
            }
            CloseHandle(file);
        }
    }
    CONTINUE_SEARCH
}

/// UTF-16 text on the stack.
struct Text {
    units: [u16; 512],
    length: usize,
}

impl Text {
    fn new() -> Self {
        Self {
            units: [0; 512],
            length: 0,
        }
    }

    fn push(&mut self, unit: u16) {
        if self.length < self.units.len() {
            self.units[self.length] = unit;
            self.length += 1;
        }
    }

    fn push_str(&mut self, text: &str) {
        for byte in text.bytes() {
            self.push(u16::from(byte));
        }
    }

    fn push_wide(&mut self, text: &[u16]) {
        for &unit in text {
            self.push(unit);
        }
    }

    fn push_hex(&mut self, value: u64, digits: u32) {
        for index in (0..digits).rev() {
            let digit = ((value >> (index * 4)) & 0xF) as u8;
            self.push(u16::from(if digit < 10 {
                b'0' + digit
            } else {
                b'A' + digit - 10
            }));
        }
    }

    fn as_slice(&self) -> &[u16] {
        &self.units[..self.length]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the filter writes for an access violation at `address`, or
    /// `None` when it writes nothing.
    fn noted(path: &Path, address: usize) -> Option<String> {
        let mut record: windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_RECORD =
            unsafe { std::mem::zeroed() };
        record.ExceptionCode = 0xC000_0005_u32 as i32;
        record.ExceptionAddress = address as *mut std::ffi::c_void;
        let pointers = EXCEPTION_POINTERS {
            ExceptionRecord: &mut record,
            ContextRecord: std::ptr::null_mut(),
        };
        let _ = std::fs::remove_file(path);
        // SAFETY: the pointers are valid for the call, as Windows' are.
        unsafe { filter(&pointers) };
        let bytes = std::fs::read(path).ok()?;
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        Some(String::from_utf16(&units[1..]).unwrap())
    }

    #[test]
    fn the_note_names_the_module_and_is_written_once() {
        let folder = std::env::temp_dir().join(format!("ugu-crash-once-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("crash.txt");
        note_crashes(&path, "Ugurugu test\r\n");
        // An address in this test program.
        let address = noted as fn(&Path, usize) -> Option<String> as usize + 16;
        let text = noted(&path, address).expect("a note");
        assert!(text.contains("Exception 0xC0000005"), "{text}");
        let module = std::env::current_exe().unwrap();
        let name = module.file_name().unwrap().to_string_lossy().into_owned();
        assert!(text.contains(&format!("{name} +0x")), "{text}");
        // A second crash, as on another thread at once or in the filter
        // itself, leaves the first note as it is.
        assert_eq!(noted(&path, address), None);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn hex_has_the_digits_asked_for() {
        let mut text = Text::new();
        text.push_hex(0xC000_0005, 8);
        text.push_str(" ");
        text.push_hex(0x1F, 4);
        assert_eq!(
            String::from_utf16(text.as_slice()).unwrap(),
            "C0000005 001F"
        );
    }

    /// Run as a child: notes crashes into the file named by the variable and
    /// writes through a null pointer.
    #[test]
    fn child_that_crashes() {
        let Some(path) = std::env::var_os("UGU_CRASH_CHILD") else {
            return;
        };
        note_crashes(Path::new(&path), "Ugurugu test\r\n");
        // SAFETY: not safe on purpose; this child exists to crash.
        unsafe { std::ptr::null_mut::<u8>().write_volatile(1) };
    }

    #[test]
    fn a_crash_leaves_a_note() {
        let folder = std::env::temp_dir().join(format!("ugu-crash-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("crash.txt");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash::tests::child_that_crashes",
                "--test-threads=1",
            ])
            .env("UGU_CRASH_CHILD", &path)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success());
        let bytes = std::fs::read(&path).unwrap();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        let text = String::from_utf16(&units[1..]).unwrap();
        assert!(text.starts_with("Ugurugu test\r\n"), "{text}");
        assert!(text.contains("Exception 0xC0000005"), "{text}");
        assert!(text.contains("\r\nIn "), "{text}");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
