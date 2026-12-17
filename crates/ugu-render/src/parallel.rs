// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Share a bounded pool across renderers. The worker count is normally
//! constant. Replacing the pool leaves in-flight renders on the old one.

use rayon::{ThreadPool, ThreadPoolBuilder, prelude::*};
use std::sync::{Arc, Mutex};

fn pool(threads: usize) -> Option<Arc<ThreadPool>> {
    static ACTIVE: Mutex<Option<Arc<ThreadPool>>> = Mutex::new(None);
    let mut active = ACTIVE.lock().ok()?;
    if let Some(pool) = active.as_ref()
        && pool.current_num_threads() == threads
    {
        return Some(pool.clone());
    }
    let pool = Arc::new(
        ThreadPoolBuilder::new()
            .num_threads(threads)
            .thread_name(|i| format!("image worker {i}"))
            .build()
            .ok()?,
    );
    *active = Some(pool.clone());
    Some(pool)
}

/// Split disjoint slices without per-row locks. Small jobs, single-thread
/// renderers and machines unable to start a pool use the caller.
pub(crate) fn each_chunk<T: Send, S>(
    data: &mut [T],
    chunk: usize,
    threads: usize,
    state: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize, &mut [T]) + Sync,
) {
    if threads > 1
        && data.len() > chunk
        && let Some(pool) = pool(threads)
    {
        let min = data.len().div_ceil(chunk).div_ceil(threads * 4);
        pool.install(|| {
            data.par_chunks_mut(chunk)
                .enumerate()
                .with_min_len(min)
                .for_each_init(&state, |s, (i, part)| work(s, i, part))
        });
    } else {
        let mut state = state();
        for (i, part) in data.chunks_mut(chunk).enumerate() {
            work(&mut state, i, part);
        }
    }
}
