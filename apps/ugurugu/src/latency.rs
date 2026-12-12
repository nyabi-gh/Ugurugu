// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Nyabi (nyabi-gh)

//! Input-to-present latency: from the input's own timestamp until the present
//! call that first shows it returns. Not pen-to-photon.

const WINDOW: usize = 2048;

#[derive(Default)]
pub struct LatencyLog {
    millis: Vec<f64>,
    next: usize,
    cached: std::cell::OnceCell<String>,
}

impl LatencyLog {
    pub fn record(&mut self, seconds: f64) {
        self.cached.take();
        let ms = seconds * 1000.;
        if self.millis.len() < WINDOW {
            self.millis.push(ms);
        } else {
            self.millis[self.next] = ms;
            self.next = (self.next + 1) % WINDOW;
        }
    }

    pub fn summary(&self) -> Option<String> {
        if self.millis.is_empty() {
            return None;
        }
        Some(
            self.cached
                .get_or_init(|| {
                    let mut sorted = self.millis.clone();
                    sorted.sort_by(f64::total_cmp);
                    let rank = |fraction: f64| {
                        let index = (fraction * (sorted.len() - 1) as f64).round() as usize;
                        sorted[index.min(sorted.len() - 1)]
                    };
                    format!(
                        "frames={} p50={:.2}ms p95={:.2}ms max={:.2}ms",
                        sorted.len(),
                        rank(0.5),
                        rank(0.95),
                        sorted[sorted.len() - 1]
                    )
                })
                .clone(),
        )
    }
}

#[test]
fn latency_keeps_only_recent_samples() {
    let mut log = LatencyLog::default();
    log.record(1.);
    for _ in 0..WINDOW {
        log.record(0.002);
    }
    assert_eq!(log.millis.len(), WINDOW);
    assert_eq!(
        log.summary().unwrap(),
        "frames=2048 p50=2.00ms p95=2.00ms max=2.00ms"
    );
}
