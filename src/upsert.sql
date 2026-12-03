-- SPDX-FileCopyrightText: 2026 Marcel Petrick
-- SPDX-License-Identifier: GPL-3.0-or-later

INSERT INTO events(key, ts, tool, account, model, route, project, session,
                   input, cache_read, cache_write, output, reasoning, unsplit, cache_write_1h)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(key) DO UPDATE SET
    tool = excluded.tool, account = excluded.account,
    ts = excluded.ts, model = excluded.model, route = excluded.route,
    project = excluded.project, session = excluded.session,
    input = excluded.input, cache_read = excluded.cache_read,
    cache_write = excluded.cache_write, output = excluded.output,
    reasoning = excluded.reasoning, unsplit = excluded.unsplit,
    cache_write_1h = excluded.cache_write_1h
WHERE excluded.input + excluded.cache_read + excluded.cache_write + excluded.output + excluded.unsplit > events.input + events.cache_read + events.cache_write + events.output + events.unsplit
   OR (excluded.input + excluded.cache_read + excluded.cache_write + excluded.output + excluded.unsplit = events.input + events.cache_read + events.cache_write + events.output + events.unsplit
       AND excluded.cache_write_1h > events.cache_write_1h);
