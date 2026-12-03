-- SPDX-FileCopyrightText: 2026 Marcel Petrick
-- SPDX-License-Identifier: GPL-3.0-or-later

CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS files(
    path TEXT PRIMARY KEY, account TEXT NOT NULL, inode INTEGER NOT NULL,
    size INTEGER NOT NULL, mtime_ns INTEGER NOT NULL, offset INTEGER NOT NULL,
    ctx TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS events(
    key TEXT PRIMARY KEY, ts REAL NOT NULL, tool TEXT NOT NULL, account TEXT NOT NULL,
    model TEXT NOT NULL, route TEXT NOT NULL, project TEXT NOT NULL, session TEXT NOT NULL,
    input INTEGER NOT NULL, cache_read INTEGER NOT NULL, cache_write INTEGER NOT NULL,
    output INTEGER NOT NULL, reasoning INTEGER NOT NULL, unsplit INTEGER NOT NULL,
    cache_write_1h INTEGER NOT NULL DEFAULT 0);
CREATE INDEX IF NOT EXISTS events_account_ts ON events(account, ts);
CREATE TABLE IF NOT EXISTS quotas(
    account TEXT NOT NULL, window TEXT NOT NULL, used_percent REAL NOT NULL,
    resets_at REAL, observed_at REAL NOT NULL, source TEXT NOT NULL, plan TEXT,
    PRIMARY KEY(account, window));
CREATE TABLE IF NOT EXISTS accounts(
    id TEXT PRIMARY KEY, tool TEXT NOT NULL, label TEXT NOT NULL, home TEXT NOT NULL,
    identity TEXT, plan TEXT, last_seen REAL NOT NULL);
CREATE TABLE IF NOT EXISTS copies(
    account TEXT NOT NULL, key TEXT NOT NULL, owner TEXT NOT NULL,
    PRIMARY KEY(account, key)) WITHOUT ROWID;
