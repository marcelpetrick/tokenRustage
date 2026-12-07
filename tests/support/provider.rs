// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn clears_a_disconnected_worker_and_keeps_cached_status() {
    let mut monitor = Monitor::new(true, Duration::from_secs(30), Duration::from_secs(1), fetch);
    let (sender, receiver) = mpsc::channel();
    monitor.pending = Some(receiver);
    monitor.started = Some(Instant::now());
    drop(sender);
    monitor.poll();
    assert!(monitor.pending.is_none());
    assert_eq!(monitor.statuses()[0].detail, "checking…");

    let (sender, receiver) = mpsc::channel();
    monitor.pending = Some(receiver);
    monitor.poll();
    assert!(monitor.pending.is_some());
    sender.send(Vec::new()).unwrap();
    monitor.poll();
    assert!(monitor.pending.is_none());
    assert!(!monitor.enabled());
}
