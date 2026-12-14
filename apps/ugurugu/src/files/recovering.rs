// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Automatic recovery through `Files`: when work is written and removed,
//! in order with saves, and recovering work found at start.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use ugu_core::ops::{Affine, Op};
use ugu_session::Session;

use super::*;
use crate::recovery::tests::Root;

fn next(events: &Receiver<FileEvent>) -> FileEvent {
    events
        .recv_timeout(Duration::from_secs(10))
        .expect("the file thread answers")
}

/// Files keeping work under `root`, its recovery folder made.
fn setup(root: &Root) -> (Files, Canvas, Receiver<FileEvent>) {
    let (sender, events) = channel();
    let mut files = Files::new(0, move |event| {
        let _ = sender.send(event);
    });
    let mut canvas = Canvas::new(Files::new_canvas(), |_| {});
    files.start_recovery(Some(root.0.clone()));
    let begun = next(&events);
    assert!(matches!(begun, FileEvent::RecoveryBegun(Ok(_))));
    files.handle(begun, &mut canvas);
    (files, canvas, events)
}

fn folder(files: &Files) -> PathBuf {
    files.recovery.as_ref().unwrap().folder.clone()
}

/// The sequences of the shown tab's generations on disk, waiting first for
/// the jobs already sent: a missing file opens only after them.
fn written(files: &mut Files, canvas: &mut Canvas, events: &Receiver<FileEvent>) -> Vec<u64> {
    files.open_path(PathBuf::from("missing.ugurugu"), canvas);
    loop {
        match next(events) {
            event @ FileEvent::Opened(..) => {
                files.handle(event, canvas);
                break;
            }
            event => files.handle(event, canvas),
        }
    }
    let folder = recovery::tab_folder(&folder(files), canvas.generation());
    let mut sequences: Vec<u64> = (0..2)
        .filter_map(|slot| {
            let text = std::fs::read(folder.join(format!("{slot}.json"))).ok()?;
            let value: serde_json::Value = serde_json::from_slice(&text).ok()?;
            value["sequence"].as_u64()
        })
        .collect();
    sequences.sort_unstable();
    sequences
}

#[test]
fn unsaved_work_is_written_once_editing_pauses_and_removed_once_saved() {
    let root = Root::new("files-pause");
    let (mut files, mut canvas, events) = setup(&root);
    let start = Instant::now();
    files.keep_recovery(&mut canvas, start);
    assert_eq!(files.recovery_due(), None, "nothing unsaved");
    canvas.edit(Session::add_layer).unwrap();
    files.keep_recovery(&mut canvas, start);
    assert_eq!(files.recovery_due(), Some(start + recovery::QUIET));
    files.keep_recovery(&mut canvas, start + recovery::QUIET / 2);
    assert_eq!(written(&mut files, &mut canvas, &events), [0u64; 0]);
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    assert_eq!(written(&mut files, &mut canvas, &events), [1]);
    // Written, nothing is due until the work changes again.
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 2);
    assert_eq!(files.recovery_due(), None);
    canvas.edit(Session::add_layer).unwrap();
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 2);
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 3);
    assert_eq!(written(&mut files, &mut canvas, &events), [1, 2]);
    // A save that fails keeps the work.
    canvas.file_mut().path = Some(root.0.join("no such folder").join("drawing.ugurugu"));
    files.save(&mut canvas);
    files.handle(next(&events), &mut canvas);
    assert!(
        files
            .message()
            .unwrap()
            .starts_with(&super::tests::not_saved())
    );
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 4);
    assert_eq!(written(&mut files, &mut canvas, &events), [1, 2]);
    // One that succeeds removes it.
    canvas.file_mut().path = Some(root.0.join("drawing.ugurugu"));
    files.save(&mut canvas);
    files.handle(next(&events), &mut canvas);
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 4);
    assert_eq!(written(&mut files, &mut canvas, &events), [0u64; 0]);
    // A normal close removes the folder.
    let own = folder(&files);
    assert!(own.exists());
    files.end();
    assert!(!own.exists());
}

#[test]
fn work_still_changing_is_written_within_the_longest_wait() {
    let root = Root::new("files-longest");
    let (mut files, mut canvas, events) = setup(&root);
    let start = Instant::now();
    let mut now = start;
    while now < start + recovery::LONGEST {
        canvas.edit(Session::add_layer).unwrap();
        files.keep_recovery(&mut canvas, now);
        now += recovery::QUIET / 2;
    }
    assert_eq!(written(&mut files, &mut canvas, &events), [0u64; 0]);
    files.keep_recovery(&mut canvas, start + recovery::LONGEST);
    assert_eq!(written(&mut files, &mut canvas, &events), [1]);
    files.end();
}

#[test]
fn a_write_queued_before_the_work_was_dropped_does_not_bring_it_back() {
    let root = Root::new("files-order");
    let (mut files, mut canvas, events) = setup(&root);
    let start = Instant::now();
    canvas.edit(Session::add_layer).unwrap();
    files.keep_recovery(&mut canvas, start);
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    // Undone to the state on disk before the write is done.
    canvas.edit(Session::undo).unwrap();
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    assert_eq!(written(&mut files, &mut canvas, &events), [0u64; 0]);
    files.end();
}

#[test]
fn a_pending_transform_is_written_in_and_stays_pending() {
    let root = Root::new("files-pending");
    let (mut files, mut canvas, events) = setup(&root);
    canvas.edit(Session::select_all).unwrap();
    canvas.begin_transform();
    canvas.edit(|session| session.set_transform(Affine::translation(10.0, 0.0)));
    let start = Instant::now();
    files.keep_recovery(&mut canvas, start);
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    assert_eq!(written(&mut files, &mut canvas, &events), [1]);
    assert!(canvas.session().pending().is_some());
    let tab = recovery::tab_folder(&folder(&files), canvas.generation());
    let file = File::open(tab.join("1.ugurugu")).unwrap();
    let (document, _) = ugu_io::read::read(std::io::BufReader::new(file)).unwrap();
    let ugu_core::document::LayerKind::Paint(paint) = &document.layers[0].kind else {
        panic!("a paint layer");
    };
    assert!(matches!(
        paint.ops.last(),
        Some(Op::TransformSelection { .. })
    ));
    // Moving it further is a change to write.
    canvas.edit(|session| session.set_transform(Affine::translation(20.0, 0.0)));
    let later = start + recovery::LONGEST;
    files.keep_recovery(&mut canvas, later);
    files.keep_recovery(&mut canvas, later + recovery::QUIET);
    assert_eq!(written(&mut files, &mut canvas, &events), [1, 2]);
    files.end();
}

#[test]
fn recovery_writes_each_new_free_transform_even_on_the_same_revision() {
    let root = Root::new("files-free-pending");
    let (mut files, mut canvas, events) = setup(&root);
    canvas.edit(Session::select_all).unwrap();
    canvas.edit(Session::begin_free_transform).unwrap();
    let original = canvas.session().pending().unwrap().display_corners();
    let revision = canvas.session().revision();
    for dx in [32.0, 64.0, 96.0] {
        let moved = original.map(|[x, y]| [x + dx, y]);
        assert!(canvas.edit(|session| session.set_free_corners(moved)));
        let (done, written) = channel();
        files.keep_for_session_end(&mut canvas, done);
        written.recv_timeout(Duration::from_secs(10)).unwrap();
        while let Ok(event) = events.try_recv() {
            files.handle(event, &mut canvas);
        }
        let tab = recovery::tab_folder(&folder(&files), canvas.generation());
        let slot = files.recovery.as_ref().unwrap().tabs[&canvas.generation()].sequence % 2;
        let file = File::open(tab.join(format!("{slot}.ugurugu"))).unwrap();
        let (document, _) = ugu_io::read::read(std::io::BufReader::new(file)).unwrap();
        let expected = canvas.session().settled_document().unwrap().unwrap();
        assert_eq!(document.layers, expected.layers);
        assert_eq!(canvas.session().revision(), revision);
    }
    files.end();
}

#[test]
fn work_left_by_a_crash_is_recovered_under_a_new_name() {
    let root = Root::new("files-recover");
    // A window that crashed with a layer added to an unsaved drawing.
    let crashed = root.0.join("crashed");
    let (lock, _) = recovery::begin(&root.0, &crashed).unwrap();
    let mut session = Session::new(Files::new_canvas(), true);
    session.add_layer().unwrap();
    let document = session.document().clone();
    let meta = Meta::new(1, "Cat".to_owned(), None, document.canvas);
    recovery::write(&crashed, &document, [3; 16], &meta).unwrap();
    drop(lock);

    let (mut files, mut canvas, events) = setup(&root);
    assert_eq!(files.found.len(), 1);
    assert_eq!(files.found[0].meta.name, "Cat");
    // Work in this window stays: what is recovered goes in a tab beside it.
    canvas.edit(Session::add_layer).unwrap();
    canvas.edit(Session::add_layer).unwrap();
    files.request(Action::Recover, &mut canvas);
    files.handle(next(&events), &mut canvas);
    assert_eq!((canvas.tab_count(), canvas.tab_position()), (2, 1));
    assert!(canvas.tab_infos()[0].dirty);
    assert_eq!(canvas.session().document().layers.len(), 2);
    assert!(canvas.session().is_dirty());
    let expected = crate::i18n::tr_with(
        "recovery-name",
        &crate::i18n::args([("name", "Cat".to_owned())]),
    );
    assert_eq!(files.title(&canvas), format!("{expected}* - Ugurugu"));
    assert_eq!(canvas.file().id, [3; 16]);
    // Kept in this window's folder, and then the crashed one is gone.
    assert_eq!(written(&mut files, &mut canvas, &events), [1]);
    written(&mut files, &mut canvas, &events);
    assert!(!crashed.exists());
    // Saving offers the new name, never the old file.
    assert_eq!(canvas.file().display_name(), expected);
    files.end();
}

#[test]
fn work_not_opened_is_asked_about_again() {
    let root = Root::new("files-not-opened");
    let crashed = root.0.join("crashed");
    let (lock, _) = recovery::begin(&root.0, &crashed).unwrap();
    let meta = Meta::new(1, "Cat".to_owned(), None, [10, 10]);
    recovery::write(&crashed, &Files::new_canvas(), [3; 16], &meta).unwrap();
    drop(lock);

    let (mut files, mut canvas, events) = setup(&root);
    // A transform that cannot be settled keeps the tab shown from being left.
    let mut full = Document::new([8, 8]);
    if let ugu_core::document::LayerKind::Paint(ugu_core::ops::PaintLayer { ops, .. }) =
        &mut full.layers[0].kind
    {
        *ops = vec![
            Op::Crop {
                offset: [0, 0],
                size: [8, 8]
            };
            ugu_core::document::limits::OPERATIONS
        ];
    }
    assert!(canvas.open_tab(full, true).unwrap());
    canvas.edit(Session::select_all).unwrap();
    canvas.edit(Session::begin_transform).unwrap();
    canvas.edit(|session| session.set_transform(ugu_core::ops::Affine::translation(1.0, 0.0)));
    files.request(Action::Recover, &mut canvas);
    files.handle(next(&events), &mut canvas);
    assert_eq!(canvas.tab_count(), 2);
    assert_eq!(files.found.len(), 1);
    assert_eq!(files.found[0].meta.name, "Cat");
    files.end();
}

#[test]
fn work_that_does_not_read_is_set_aside_and_said() {
    let root = Root::new("files-unreadable");
    let crashed = root.0.join("crashed");
    let (lock, _) = recovery::begin(&root.0, &crashed).unwrap();
    let meta = Meta::new(1, "Cat".to_owned(), None, [10, 10]);
    recovery::write(&crashed, &Files::new_canvas(), [3; 16], &meta).unwrap();
    drop(lock);
    std::fs::write(crashed.join("1.ugurugu"), b"not a document").unwrap();

    let (mut files, mut canvas, events) = setup(&root);
    files.request(Action::Recover, &mut canvas);
    files.handle(next(&events), &mut canvas);
    let said = files.message().unwrap();
    assert!(said.starts_with(tr("recovery-failed")), "{said}");
    assert!(!canvas.session().is_dirty());
    assert!(!crashed.exists());
    let aside = std::fs::read_dir(&root.0)
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("failed-")
        })
        .count();
    assert_eq!(aside, 1);
    files.end();
}

#[test]
fn recovered_work_stays_where_it_was_until_it_is_written_here() {
    let root = Root::new("files-handoff");
    let crashed = root.0.join("crashed");
    let (lock, _) = recovery::begin(&root.0, &crashed).unwrap();
    let mut session = Session::new(Files::new_canvas(), true);
    session.add_layer().unwrap();
    let meta = Meta::new(1, "Cat".to_owned(), None, [1024, 768]);
    recovery::write(&crashed, session.document(), [3; 16], &meta).unwrap();
    drop(lock);

    let (mut files, mut canvas, events) = setup(&root);
    // The first write here fails: the tab it goes in is the window's second
    // document, taking the place of the empty first.
    let own = recovery::tab_folder(&folder(&files), 1);
    std::fs::create_dir_all(own.join("1.json")).unwrap();
    files.request(Action::Recover, &mut canvas);
    files.handle(next(&events), &mut canvas);
    assert_eq!(written(&mut files, &mut canvas, &events), [0u64; 0]);
    written(&mut files, &mut canvas, &events);
    assert!(crashed.exists());
    // The next one, unchanged work tried again after the longest wait,
    // succeeds.
    std::fs::remove_dir(own.join("1.json")).unwrap();
    let later = Instant::now() + recovery::LONGEST;
    files.keep_recovery(&mut canvas, later);
    files.keep_recovery(&mut canvas, later + recovery::QUIET);
    assert_eq!(written(&mut files, &mut canvas, &events), [2]);
    written(&mut files, &mut canvas, &events);
    assert!(!crashed.exists());
    files.end();
}

#[test]
fn recovered_work_saved_before_it_is_written_here_goes() {
    let root = Root::new("files-handoff-saved");
    let crashed = root.0.join("crashed");
    let (lock, _) = recovery::begin(&root.0, &crashed).unwrap();
    let mut session = Session::new(Files::new_canvas(), true);
    session.add_layer().unwrap();
    let meta = Meta::new(1, "Cat".to_owned(), None, [1024, 768]);
    recovery::write(&crashed, session.document(), [3; 16], &meta).unwrap();
    drop(lock);

    let (mut files, mut canvas, events) = setup(&root);
    std::fs::create_dir_all(recovery::tab_folder(&folder(&files), 1).join("1.json")).unwrap();
    files.request(Action::Recover, &mut canvas);
    files.handle(next(&events), &mut canvas);
    written(&mut files, &mut canvas, &events);
    assert!(crashed.exists());
    canvas.file_mut().path = Some(root.0.join("cat.ugurugu"));
    files.save(&mut canvas);
    files.handle(next(&events), &mut canvas);
    files.keep_recovery(&mut canvas, Instant::now());
    written(&mut files, &mut canvas, &events);
    assert!(!crashed.exists());
    files.end();
}

#[test]
fn every_tab_s_unsaved_work_is_written_and_a_closed_tab_s_removed() {
    let root = Root::new("files-tabs");
    let (mut files, mut canvas, events) = setup(&root);
    canvas.edit(Session::add_layer).unwrap();
    canvas.open_tab(Document::new([8, 8]), true).unwrap();
    canvas.edit(Session::add_layer).unwrap();
    // Saved as it is: nothing to keep.
    canvas.open_tab(Document::new([9, 9]), true).unwrap();
    let start = Instant::now();
    files.keep_recovery(&mut canvas, start);
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    written(&mut files, &mut canvas, &events);
    let own = folder(&files);
    let tabs = || {
        let mut names: Vec<String> = std::fs::read_dir(&own)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().is_dir())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    // The tabs not shown are written too.
    assert_eq!(tabs(), ["tab-0", "tab-1"]);
    let (document, _) = ugu_io::read::read(std::io::BufReader::new(
        File::open(recovery::tab_folder(&own, 1).join("1.ugurugu")).unwrap(),
    ))
    .unwrap();
    assert_eq!((document.canvas, document.layers.len()), ([8, 8], 2));
    // Closing a tab removes its work.
    canvas.close_tab(0, Files::new_canvas());
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    written(&mut files, &mut canvas, &events);
    assert_eq!(tabs(), ["tab-1"]);
    files.end();
}

#[test]
fn as_the_session_ends_every_tab_s_unsaved_work_is_written_at_once() {
    let root = Root::new("files-session-end");
    let (mut files, mut canvas, _events) = setup(&root);
    canvas.edit(Session::add_layer).unwrap();
    canvas.open_tab(Document::new([8, 8]), true).unwrap();
    canvas.edit(Session::add_layer).unwrap();
    canvas.edit(Session::add_layer).unwrap();
    // Edited a moment ago: nothing is due yet.
    files.keep_recovery(&mut canvas, Instant::now());
    let (written, on_disk) = channel();
    files.keep_for_session_end(&mut canvas, written);
    on_disk
        .recv_timeout(Duration::from_secs(10))
        .expect("the work is on disk");
    let own = folder(&files);
    for (tab, layers) in [(0, 2), (1, 3)] {
        let (document, _) = ugu_io::read::read(std::io::BufReader::new(
            File::open(recovery::tab_folder(&own, tab).join("1.ugurugu")).unwrap(),
        ))
        .unwrap();
        assert_eq!(document.layers.len(), layers);
    }
    // Nothing is removed: the next start asks about it.
    drop(files);
    assert!(recovery::tab_folder(&own, 1).join("1.ugurugu").exists());
}

#[test]
fn a_write_that_fails_is_tried_again_once_the_work_changes_or_after_the_longest_wait() {
    let root = Root::new("files-failing");
    let (mut files, mut canvas, events) = setup(&root);
    // A file where the tab's folder goes: every write fails.
    std::fs::write(
        recovery::tab_folder(&folder(&files), canvas.generation()),
        b"",
    )
    .unwrap();
    canvas.edit(Session::add_layer).unwrap();
    let start = Instant::now();
    files.keep_recovery(&mut canvas, start);
    files.keep_recovery(&mut canvas, start + recovery::QUIET);
    let written = next(&events);
    assert!(matches!(written, FileEvent::RecoveryWritten(_, _, Err(_))));
    files.handle(written, &mut canvas);
    files.keep_recovery(&mut canvas, start + recovery::QUIET * 2);
    assert_eq!(files.recovery_due(), None, "unchanged, not tried again");
    files.keep_recovery(&mut canvas, start + recovery::LONGEST * 2);
    assert!(files.recovery_due().is_some(), "tried again after a while");
    canvas.edit(Session::add_layer).unwrap();
    files.keep_recovery(&mut canvas, start + recovery::QUIET * 2);
    assert!(files.recovery_due().is_some(), "changed, tried again");
    files.end();
}
