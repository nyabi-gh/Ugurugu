// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Saving without risking the file already on disk.
//!
//! The document goes to a new temporary file next to the target, which is
//! finished, flushed to disk and checked before it replaces the target. Any
//! failure removes the temporary file and leaves the target as it was. The
//! replacing itself is the platform's (`ugu_platform::file::replace_file`),
//! passed in so that it can be tested.

use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Seek, Write};
use std::path::{Path, PathBuf};

use ugu_core::document::{Document, LayerId};

use crate::read::{declared_entries, limits};
use crate::write::{WriteError, write_with};

/// Puts a finished temporary file in place of the target.
pub type Replace<'a> = &'a dyn Fn(&Path, &Path) -> io::Result<()>;

#[derive(Debug)]
pub enum SaveError {
    Write(WriteError),
    /// The written file did not read back as expected.
    Check(String),
    Replace(io::Error),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Write(error) => error.fmt(f),
            Self::Check(reason) => write!(f, "the saved file could not be checked: {reason}"),
            Self::Replace(error) => {
                write!(f, "the saved file could not replace the old one: {error}")
            }
        }
    }
}

impl std::error::Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Write(WriteError::Io(error))
    }
}

/// Saves `document` to `target`.
pub fn save(
    document: &Document,
    document_id: [u8; 16],
    target: &Path,
    replace: Replace<'_>,
) -> Result<(), SaveError> {
    save_with(document, document_id, None, target, replace)
}

/// [`save`] with the layer being edited, to choose again when opened.
pub fn save_with(
    document: &Document,
    document_id: [u8; 16],
    active_layer: Option<LayerId>,
    target: &Path,
    replace: Replace<'_>,
) -> Result<(), SaveError> {
    save_through(document, document_id, active_layer, target, replace, Ok)
}

/// `wrap` stands between the writer and the file, for tests to inject
/// failures such as a full disk.
fn save_through<W: Write + Seek>(
    document: &Document,
    document_id: [u8; 16],
    active_layer: Option<LayerId>,
    target: &Path,
    replace: Replace<'_>,
    wrap: impl FnOnce(File) -> io::Result<W>,
) -> Result<(), SaveError> {
    replace_with(target, replace, |file, temporary| {
        let mut out = write_with(
            document,
            document_id,
            active_layer,
            BufWriter::new(wrap(file)?),
        )
        .map_err(SaveError::Write)?;
        out.flush()?;
        drop(out);
        let mut input = File::open(temporary)?;
        let file_bytes = input.metadata()?.len();
        if file_bytes > limits::FILE_BYTES {
            return Err(SaveError::Check(format!("{file_bytes} bytes")));
        }
        if let Some(entries) = declared_entries(&mut input, file_bytes)?
            && entries > limits::ENTRIES as u64
        {
            return Err(SaveError::Check(format!("{entries} entries")));
        }
        input.rewind()?;
        let entries = zip::ZipArchive::new(input)
            .map_err(|error| SaveError::Check(error.to_string()))?
            .len();
        if !(2..=limits::ENTRIES).contains(&entries) {
            return Err(SaveError::Check(format!("{entries} entries")));
        }
        Ok(())
    })
}

/// Makes a new file next to `target` with `fill`, which gets it and its
/// path, flushes it to disk and puts it in place of `target`. On any failure
/// the new file is removed and `target` stays as it was.
pub fn replace_with(
    target: &Path,
    replace: Replace<'_>,
    fill: impl FnOnce(File, &Path) -> Result<(), SaveError>,
) -> Result<(), SaveError> {
    let (temporary, file) = create_temporary(target)?;
    let result = (|| {
        fill(file, &temporary)?;
        // Flush through any cache to the disk before the old file is given up.
        OpenOptions::new()
            .write(true)
            .open(&temporary)?
            .sync_all()?;
        replace(&temporary, target).map_err(SaveError::Replace)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}

/// Temporary files for `target` that another process started, with that
/// process's id. One killed while writing leaves its file behind; the caller
/// removes those whose process has ended.
pub fn others_temporaries(target: &Path) -> Vec<(PathBuf, u32)> {
    let (Some(parent), Some(name)) = (target.parent(), target.file_name()) else {
        return Vec::new();
    };
    let folder = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let prefix = format!(".{}.", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let file = path.file_name()?.to_str()?;
            let (pid, _) = file
                .strip_prefix(&prefix)?
                .strip_suffix(".tmp")?
                .split_once('-')?;
            let pid: u32 = pid.parse().ok()?;
            (pid != std::process::id()).then_some((path, pid))
        })
        .collect()
}

/// A new file at [`temporary_path`]. A process that ended with the same id
/// may have left a file at that name, so a taken name is passed over.
fn create_temporary(target: &Path) -> io::Result<(PathBuf, File)> {
    loop {
        let temporary = temporary_path(target);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            opened => return opened.map(|file| (temporary, file)),
        }
    }
}

/// A name in the target's folder, so that replacing is a rename on one
/// volume, and unlikely to collide: `.<name>.<pid>-<n>.tmp`.
fn temporary_path(target: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let unique = NEXT.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".{name}.{}-{unique}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::read::read;
    use crate::tests::sample;

    #[test]
    fn temporaries_of_other_processes_are_found_by_their_name() {
        let folder = Folder::new("others");
        let target = folder.0.join("drawing.ugurugu");
        let other = folder.0.join(".drawing.ugurugu.4242-0.tmp");
        let own = temporary_path(&target);
        for path in [
            &other,
            &own,
            &folder.0.join(".other.ugurugu.4242-0.tmp"),
            &folder.0.join(".drawing.ugurugu.x-0.tmp"),
        ] {
            std::fs::write(path, b"part").unwrap();
        }
        assert_eq!(others_temporaries(&target), [(other, 4242)]);
    }

    #[test]
    fn a_temporary_name_left_by_an_ended_process_with_the_same_id_is_passed_over() {
        let folder = Folder::new("taken");
        let target = folder.0.join("drawing.ugurugu");
        let own = temporary_path(&target);
        let name = own.file_name().unwrap().to_string_lossy().into_owned();
        let (stem, unique) = name.strip_suffix(".tmp").unwrap().rsplit_once('-').unwrap();
        let unique: u64 = unique.parse().unwrap();
        let left: Vec<PathBuf> = (unique + 1..=unique + 200)
            .map(|n| folder.0.join(format!("{stem}-{n}.tmp")))
            .collect();
        for path in &left {
            std::fs::write(path, b"part").unwrap();
        }
        replace_with(&target, &rename, |mut file, _| {
            file.write_all(b"new")?;
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"new");
        assert!(
            left.iter()
                .all(|path| std::fs::read(path).unwrap() == b"part")
        );
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("ugu-io-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn rename(from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    /// Fails every write after `left` bytes, as a full disk does.
    struct FullDisk {
        file: File,
        left: usize,
    }

    impl Write for FullDisk {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.len() > self.left {
                return Err(io::Error::from(io::ErrorKind::StorageFull));
            }
            self.left -= buf.len();
            self.file.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.file.flush()
        }
    }

    impl Seek for FullDisk {
        fn seek(&mut self, position: io::SeekFrom) -> io::Result<u64> {
            self.file.seek(position)
        }
    }

    #[test]
    fn a_saved_document_reads_back() {
        let folder = Folder::new("save");
        let target = folder.0.join("doc.ugurugu");
        save(&sample(), [1; 16], &target, &rename).unwrap();
        let (document, id) = read(File::open(&target).unwrap()).unwrap();
        assert_eq!(id, [1; 16]);
        assert_eq!(document.layers, sample().layers);
        assert_eq!(folder.names(), ["doc.ugurugu"]);
    }

    #[test]
    fn document_bytes_including_the_active_layer_are_limited_before_replacement() {
        use crate::format::DOCUMENT;
        use crate::read::read_with;
        use ugu_core::document::LayerKind;
        use ugu_core::ops::{FillMotion, Op};

        let folder = Folder::new("document-limit");
        let target = folder.0.join("doc.ugurugu");
        let mut document = sample();
        let active = Some(document.layers[0].id);
        let fill = |count: usize| Op::Fill {
            coverage: ugu_core::ops::MaskId(0),
            color: document.background,
            antialias: false,
            clip: None,
            behind: false,
            pattern: None,
            follow: Some(FillMotion::Sources {
                marked: false,
                seeds: (u64::MAX - count as u64..u64::MAX).collect(),
            }),
        };
        let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
            unreachable!()
        };
        const FILLS: usize = 160;
        paint.ops = vec![fill(1); FILLS];
        let small = write_with(&document, [1; 16], active, io::Cursor::new(Vec::new())).unwrap();
        let size = zip::ZipArchive::new(small)
            .unwrap()
            .by_name(DOCUMENT)
            .unwrap()
            .size();
        // Each additional seed costs a comma and 20 digits. Use the layer
        // name for the last few bytes, keeping the document valid.
        let left = (limits::DOCUMENT_BYTES - size) as usize;
        let LayerKind::Paint(paint) = &mut document.layers[0].kind else {
            unreachable!()
        };
        let extra = left / 21;
        paint.ops = vec![fill(1 + extra / FILLS); FILLS];
        paint.ops[..extra % FILLS].fill(fill(2 + extra / FILLS));
        document.layers[0].name.push_str(&"x".repeat(left % 21));
        document.validate().unwrap();

        save_with(&document, [1; 16], active, &target, &rename).unwrap();
        let saved = std::fs::read(&target).unwrap();
        let mut zip = zip::ZipArchive::new(io::Cursor::new(&saved)).unwrap();
        assert_eq!(
            zip.by_name(DOCUMENT).unwrap().size(),
            limits::DOCUMENT_BYTES
        );
        let (opened, id, layer) = read_with(io::Cursor::new(&saved)).unwrap();
        assert_eq!((id, layer), ([1; 16], active));
        assert_eq!(opened.layers, document.layers);

        document.layers[0].name.push('x');
        document.validate().unwrap();
        let result = save_with(&document, [2; 16], active, &target, &rename);
        assert!(
            matches!(result, Err(SaveError::Write(WriteError::TooLarge(ref name))) if name == DOCUMENT),
            "{result:?}"
        );
        assert_eq!(std::fs::read(&target).unwrap(), saved);
        assert_eq!(folder.names(), ["doc.ugurugu"]);
    }

    #[test]
    fn a_temporary_over_the_file_or_directory_limit_is_not_published() {
        let folder = Folder::new("archive-limits");
        let target = folder.0.join("doc.ugurugu");
        std::fs::write(&target, b"old").unwrap();
        let bytes = limits::FILE_BYTES + 1;
        let entries = limits::ENTRIES + 1;
        for (long_file, reason) in [
            (true, format!("{bytes} bytes")),
            (false, format!("{entries} entries")),
        ] {
            let result = save_through(&sample(), [1; 16], None, &target, &rename, |mut file| {
                // Leave a tail beyond the ZIP that the writer will produce.
                if long_file {
                    file.set_len(bytes)?;
                } else {
                    let mut end = [0; 22];
                    end[..4].copy_from_slice(b"PK\x05\x06");
                    end[10..12].copy_from_slice(&(entries as u16).to_le_bytes());
                    file.seek(io::SeekFrom::Start(16 * 1024))?;
                    file.write_all(&end)?;
                    // ZipWriter rewrites its real directory at the end.
                    file.set_len(32 * 1024)?;
                    file.rewind()?;
                }
                Ok(file)
            });
            assert!(
                matches!(result, Err(SaveError::Check(ref why)) if why == &reason),
                "expected {reason}, got {result:?}"
            );
            assert_eq!(std::fs::read(&target).unwrap(), b"old");
            assert_eq!(folder.names(), ["doc.ugurugu"]);
        }
    }

    #[test]
    fn a_failed_replace_keeps_the_old_file_and_no_temporary() {
        let folder = Folder::new("replace-fails");
        let target = folder.0.join("doc.ugurugu");
        std::fs::write(&target, b"old").unwrap();
        let refuse = |_: &Path, _: &Path| Err(io::Error::from(io::ErrorKind::PermissionDenied));
        assert!(matches!(
            save(&sample(), [1; 16], &target, &refuse),
            Err(SaveError::Replace(_))
        ));
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(folder.names(), ["doc.ugurugu"]);
    }

    #[test]
    fn a_failed_psd_header_body_or_final_flush_keeps_the_previous_file() {
        let folder = Folder::new("psd-disk-full");
        let target = folder.0.join("drawing.psd");
        let pixels = [0; 16 * 8 * 4];
        let mut bytes = Vec::new();
        crate::psd::encode_psd([16, 8], &pixels, &[], &mut bytes).unwrap();
        std::fs::write(&target, &bytes).unwrap();

        for (capacity, left) in [(1, 0), (8, bytes.len() / 2), (8192, bytes.len() - 1)] {
            let result = replace_with(&target, &rename, |file, _| {
                let mut out = BufWriter::with_capacity(capacity, FullDisk { file, left });
                crate::psd::encode_psd([16, 8], &pixels, &[], &mut out)?;
                Ok(())
            });
            assert!(
                matches!(result, Err(SaveError::Write(WriteError::Io(ref e))) if e.kind() == io::ErrorKind::StorageFull),
                "with {left} bytes left: {result:?}"
            );
            assert_eq!(std::fs::read(&target).unwrap(), bytes);
            assert_eq!(folder.names(), ["drawing.psd"]);
        }
    }

    #[test]
    fn a_full_disk_keeps_the_old_file_and_no_temporary() {
        let folder = Folder::new("disk-full");
        let target = folder.0.join("doc.ugurugu");
        std::fs::write(&target, b"old").unwrap();
        let replaced = std::cell::Cell::new(false);
        let replace = |from: &Path, to: &Path| {
            replaced.set(true);
            rename(from, to)
        };
        let result = save_through(&sample(), [1; 16], None, &target, &replace, |file| {
            Ok(FullDisk { file, left: 300 })
        });
        assert!(matches!(result, Err(SaveError::Write(_))), "{result:?}");
        assert!(!replaced.get());
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert_eq!(folder.names(), ["doc.ugurugu"]);
    }
}
