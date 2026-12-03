// SPDX-FileCopyrightText: 2026 Marcel Petrick
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

use crate::discovery::Account;
use crate::records::{Event, Quota, Tool, Usage, date_time};

const SCHEMA_VERSION: u32 = 7;

pub struct Archive {
    pub(crate) connection: Connection,
}

pub(crate) fn private_directory(path: &Path) -> std::io::Result<()> {
    let mut directory = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.recursive(true).create(path)
}

pub(crate) struct ArchiveState {
    pub accounts: Vec<Account>,
    pub events: Vec<Event>,
    pub quotas: Vec<Quota>,
    pub copies: Vec<(String, String, u64)>,
}

impl Archive {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let open = || -> Result<Connection> {
            if let Some(path) = path {
                if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
                    private_directory(parent)?;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    match fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(path)
                    {
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                let connection = Connection::open(path)?;
                connection.busy_timeout(Duration::from_secs(30))?;
                Ok(connection)
            } else {
                Ok(Connection::open_in_memory()?)
            }
        };
        let mut connection = open().with_context(|| {
            path.map_or("in-memory archive".into(), |path| {
                format!("archive {} cannot be opened", path.display())
            })
        })?;
        let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let foreign: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type IN ('table','view')
             AND name NOT IN ('meta','files','events','quotas','accounts','copies') AND name NOT LIKE 'sqlite_%')",
            [], |r| r.get(0),
        )?;
        if foreign {
            bail!("archive path refers to a different SQLite database");
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        if let Some(raw) = meta(&tx, "schema")? {
            let from = validate_version(&tx, &raw)?;
            if from < SCHEMA_VERSION {
                migrate(&tx, from)?;
            }
        }
        tx.execute_batch(include_str!("schema.sql"))?;
        set_meta(&tx, "schema", "7")?;
        // Python accepts schema 7 and can continue reading and writing this archive.
        set_meta(
            &tx,
            "writer",
            concat!(env!("CARGO_PKG_VERSION"), " (tokenRustage)"),
        )?;
        tx.commit()?;
        if path.is_some() {
            connection.pragma_update(None, "journal_mode", "WAL")?;
        }
        Ok(Self { connection })
    }

    pub(crate) fn write(&mut self) -> Result<Transaction<'_>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(raw) = meta(&tx, "schema")? {
            validate_version(&tx, &raw)?;
        }
        Ok(tx)
    }

    pub(crate) fn read_state(&self) -> Result<ArchiveState> {
        // The first SELECT establishes the snapshot for all four reads.
        let read = self.connection.unchecked_transaction()?;
        let state = ArchiveState {
            accounts: self.accounts()?,
            events: self.events()?,
            quotas: self.quotas()?,
            copies: self.copies()?,
        };
        read.commit()?;
        Ok(state)
    }

    pub fn events(&self) -> Result<Vec<Event>> {
        events(&self.connection, None)
    }

    pub fn accounts(&self) -> Result<Vec<Account>> {
        let mut statement = self
            .connection
            .prepare("SELECT id, tool, home, label, identity, plan FROM accounts ORDER BY id")?;
        let mut rows = statement.query([])?;
        let mut accounts = Vec::new();
        while let Some(row) = rows.next()? {
            accounts.push(Account {
                id: row.get(0)?,
                tool: tool(&row.get::<_, String>(1)?)?,
                home: PathBuf::from(row.get::<_, String>(2)?),
                label: row.get(3)?,
                identity: row.get(4)?,
                plan: row.get(5)?,
                origin: "archive".into(),
                running: 0,
            });
        }
        Ok(accounts)
    }

    pub fn quotas(&self) -> Result<Vec<Quota>> {
        let mut statement = self.connection.prepare("SELECT account, window, used_percent, resets_at, observed_at, source, plan FROM quotas ORDER BY account, window")?;
        let rows = statement.query_map([], |row| {
            Ok(Quota {
                account: row.get(0)?,
                window: row.get(1)?,
                used_percent: row.get(2)?,
                resets_at: row.get(3)?,
                observed_at: row.get(4)?,
                source: row.get(5)?,
                plan: row.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn copies(&self) -> Result<Vec<(String, String, u64)>> {
        let mut statement = self.connection.prepare("SELECT copies.account, events.account, COUNT(*) FROM copies JOIN events ON events.key=copies.key WHERE copies.account != events.account GROUP BY copies.account, events.account")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn validate_version(conn: &Connection, raw: &str) -> Result<u32> {
    match raw.parse::<u32>() {
        Ok(v) if (1..=SCHEMA_VERSION).contains(&v) => Ok(v),
        Ok(v) if v > SCHEMA_VERSION => {
            let writer = meta(conn, "writer")?.unwrap_or_else(|| "a newer tokenusage2".into());
            bail!(
                "archive schema {raw} was written by {writer}, newer than this build (schema {SCHEMA_VERSION}); restart with the newer version"
            )
        }
        _ => bail!("archive schema {raw} is not supported (expected {SCHEMA_VERSION})"),
    }
}

pub(crate) fn meta(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0))
        .optional()
}

pub(crate) fn set_meta(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO meta VALUES (?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        [key, value],
    )?;
    Ok(())
}

pub(crate) fn merge_spellings(conn: &Connection, current: &[Account]) -> Result<()> {
    use std::collections::BTreeMap;
    let known: BTreeMap<_, _> = current
        .iter()
        .filter_map(|account| {
            account
                .home
                .canonicalize()
                .ok()
                .map(|path| ((account.tool.name(), path), account.id.as_str()))
        })
        .collect();
    let mut statement = conn.prepare_cached("SELECT id,tool,home FROM accounts")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            PathBuf::from(row.get::<_, String>(2)?),
        ))
    })?;
    let mut changes = Vec::new();
    for row in rows {
        let (old, tool, home) = row?;
        if let Ok(path) = home.canonicalize()
            && let Some(&next) = known.get(&(tool.as_str(), path))
            && old != next
        {
            changes.push((old, next));
        }
    }
    for (old, next) in changes {
        for prefix in ["opencode:", "claude-daily:"] {
            let from = format!("{prefix}{old}:");
            let to = format!("{prefix}{next}:");
            conn.execute(
                "DELETE FROM events WHERE substr(key,1,length(?1))=?1 AND EXISTS(
                 SELECT 1 FROM events AS moved WHERE moved.key=?2 || substr(events.key,length(?1)+1)
                 AND (moved.input+moved.cache_read+moved.cache_write+moved.output+moved.unsplit,moved.cache_write_1h)
                     > (events.input+events.cache_read+events.cache_write+events.output+events.unsplit,events.cache_write_1h))",
                [&to,&from],
            )?;
            conn.execute("UPDATE OR IGNORE events SET key=?1 || substr(key,length(?2)+1) WHERE substr(key,1,length(?2))=?2", [&to,&from])?;
            conn.execute(
                "DELETE FROM events WHERE substr(key,1,length(?1))=?1",
                [&from],
            )?;
        }
        conn.execute(
            "UPDATE events SET account=?1 WHERE account=?2",
            params![next, old],
        )?;
        conn.execute(
            "UPDATE files SET account=?1 WHERE account=?2",
            params![next, old],
        )?;
        conn.execute(
            "UPDATE OR IGNORE quotas SET account=?1 WHERE account=?2",
            params![next, old],
        )?;
        conn.execute("DELETE FROM quotas WHERE account=?1", [&old])?;
        conn.execute(
            "UPDATE OR IGNORE copies SET account=?1 WHERE account=?2",
            params![next, old],
        )?;
        conn.execute("DELETE FROM copies WHERE account=?1", [&old])?;
        conn.execute(
            "UPDATE copies SET owner=?1 WHERE owner=?2",
            params![next, old],
        )?;
        conn.execute("DELETE FROM copies WHERE account=owner", [])?;
        conn.execute("DELETE FROM accounts WHERE id=?1", [&old])?;
        for prefix in ["opencode-watermark:", "statscache:", "statscache-scale:"] {
            conn.execute("DELETE FROM meta WHERE key=?1", [format!("{prefix}{old}")])?;
        }
    }
    Ok(())
}

pub(crate) fn put_account(conn: &Connection, account: &Account, now: f64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO accounts VALUES (?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(id) DO UPDATE SET label=excluded.label, home=excluded.home,
        identity=excluded.identity, plan=excluded.plan, last_seen=excluded.last_seen",
        params![
            account.id,
            account.tool.name(),
            account.label,
            account.home.to_string_lossy(),
            account.identity,
            account.plan,
            now
        ],
    )?;
    Ok(())
}

pub(crate) fn put_quota(conn: &Connection, q: Quota) -> rusqlite::Result<usize> {
    conn.execute(
        "INSERT INTO quotas VALUES (?1,?2,?3,?4,?5,?6,?7)
        ON CONFLICT(account,window) DO UPDATE SET used_percent=excluded.used_percent,
        resets_at=excluded.resets_at, observed_at=excluded.observed_at, source=excluded.source,
        plan=excluded.plan WHERE excluded.observed_at > quotas.observed_at",
        params![
            q.account,
            q.window,
            q.used_percent,
            q.resets_at,
            q.observed_at,
            q.source,
            q.plan
        ],
    )
}

pub(crate) fn put_event(conn: &Connection, event: &Event) -> rusqlite::Result<usize> {
    let mut lookup = conn.prepare_cached("SELECT account FROM events WHERE key=?1")?;
    let owner: Option<String> = lookup.query_row([&event.key], |r| r.get(0)).optional()?;
    let u = event.usage;
    let mut upsert = conn.prepare_cached(include_str!("upsert.sql"))?;
    let changed = upsert.execute(params![
        event.key,
        event.ts,
        event.tool.name(),
        event.account,
        event.model,
        event.route,
        event.project,
        event.session,
        u.input,
        u.cache_read,
        u.cache_write,
        u.output,
        u.reasoning,
        u.unsplit,
        u.cache_write_1h
    ])?;
    if let Some(owner) = owner.filter(|owner| owner != &event.account) {
        let (copy, owner) = if changed == 0 {
            (&event.account, &owner)
        } else {
            (&owner, &event.account)
        };
        if changed != 0 {
            conn.execute(
                "DELETE FROM copies WHERE account=?1 AND key=?2",
                params![event.account, event.key],
            )?;
            conn.execute(
                "UPDATE copies SET owner=?1 WHERE key=?2",
                params![event.account, event.key],
            )?;
        }
        conn.execute("INSERT INTO copies VALUES (?1,?2,?3) ON CONFLICT(account,key) DO UPDATE SET owner=excluded.owner",
            params![copy, event.key, owner])?;
    }
    Ok(changed)
}

pub(crate) fn events(conn: &Connection, account: Option<&str>) -> Result<Vec<Event>> {
    let mut statement = conn.prepare(
        "SELECT key, ts, tool, account, model, route, project, session,
        input, cache_read, cache_write, output, reasoning, unsplit, cache_write_1h
        FROM events WHERE (?1 IS NULL OR account=?1) ORDER BY ts, key",
    )?;
    let mut rows = statement.query([account])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let ts = row.get(1)?;
        if date_time(ts).is_none() {
            bail!(
                "archive contains an event with an invalid timestamp; preserve the archive for recovery"
            );
        }
        result.push(Event {
            key: row.get(0)?,
            ts,
            tool: tool(&row.get::<_, String>(2)?)?,
            account: row.get(3)?,
            model: row.get(4)?,
            route: row.get(5)?,
            project: row.get(6)?,
            session: row.get(7)?,
            usage: Usage {
                input: row.get(8)?,
                cache_read: row.get(9)?,
                cache_write: row.get(10)?,
                output: row.get(11)?,
                reasoning: row.get(12)?,
                unsplit: row.get(13)?,
                cache_write_1h: row.get(14)?,
            },
        });
    }
    Ok(result)
}

fn tool(raw: &str) -> Result<Tool> {
    match raw {
        "claude" => Ok(Tool::Claude),
        "codex" => Ok(Tool::Codex),
        "opencode" => Ok(Tool::Opencode),
        _ => bail!("unknown archive tool {raw:?}"),
    }
}

fn migrate(tx: &Transaction<'_>, version: u32) -> Result<()> {
    if version <= 1 {
        tx.execute_batch("UPDATE OR IGNORE events SET key='claude:' || substr(key,length(account)+9)
            WHERE tool='claude' AND substr(key,1,length(account)+8)='claude:' || account || ':';
            DELETE FROM events WHERE tool='claude' AND substr(key,1,length(account)+8)='claude:' || account || ':';")?;
    }
    if version <= 2 {
        if column(tx, "backend")? {
            tx.execute_batch("ALTER TABLE events RENAME COLUMN backend TO route;")?;
        }
        tx.execute_batch("UPDATE events SET route=CASE WHEN route='anthropic' THEN 'anthropic' ELSE '' END WHERE tool='claude';")?;
    }
    if version <= 3 {
        if !column(tx, "cache_write_1h")? {
            tx.execute_batch(
                "ALTER TABLE events ADD COLUMN cache_write_1h INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        tx.execute_batch("DELETE FROM files WHERE account LIKE 'claude:%';")?;
    }
    if version <= 4 {
        tx.execute_batch("DELETE FROM meta WHERE key='duplicates'; DELETE FROM files WHERE account LIKE 'claude:%';")?;
    }
    if version <= 5 {
        tx.execute_batch("UPDATE OR IGNORE events SET key='codex:' || substr(key,length(account)+8)
            WHERE tool='codex' AND substr(key,1,length(account)+7)='codex:' || account || ':';
            DELETE FROM events WHERE tool='codex' AND substr(key,1,length(account)+7)='codex:' || account || ':';")?;
    }
    if version <= 6 {
        let mut stmt =
            tx.prepare("SELECT key, session FROM events WHERE tool='codex' ORDER BY session,ts")?;
        let mut rows = stmt.query([])?;
        let (mut current, mut previous, mut restarts) = (String::new(), 0, 0);
        let mut renames = Vec::new();
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let session: String = row.get(1)?;
            let Ok(cumulative) = key.rsplit(':').next().unwrap_or("").parse::<u64>() else {
                continue;
            };
            if session != current {
                (current, previous, restarts) = (session, 0, 0);
            }
            if cumulative < previous {
                restarts += 1;
            }
            previous = cumulative;
            if restarts != 0 {
                renames.push((format!("{key}:r{restarts}"), key));
            }
        }
        for (replacement, key) in renames {
            tx.execute(
                "UPDATE OR IGNORE events SET key=?1 WHERE key=?2",
                [replacement, key],
            )?;
        }
        tx.execute_batch("DELETE FROM files WHERE account LIKE 'codex:%';")?;
    }
    Ok(())
}

fn column(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<bool> {
    tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('events') WHERE name=?1)",
        [name],
        |r| r.get(0),
    )
}
