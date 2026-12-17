use crate::state::{NOTIFICATION_HISTORY, NotificationMutation, NotificationRecord};
use crate::when::{self, Reminder, Repeat};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{debug, warn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskItem {
    pub id: i64,
    pub title: String,
    pub completed: bool,
    /// When it rings (or rang), in Unix time.
    pub due: Option<i64>,
    pub repeat: Option<Repeat>,
}

impl TaskItem {
    /// `mañana 9:00`, `cada día 8:00`.
    pub fn when(&self) -> Option<String> {
        let now = crate::clock::now().naive_local();
        self.due
            .map(|due| when::when_label(when::from_epoch(due), self.repeat, now))
    }

    pub fn overdue(&self) -> bool {
        !self.completed
            && self
                .due
                .is_some_and(|d| d <= crate::clock::now().timestamp())
    }
}

fn task_row(row: &rusqlite::Row) -> rusqlite::Result<TaskItem> {
    Ok(TaskItem {
        id: row.get(0)?,
        title: row.get(1)?,
        completed: row.get(2)?,
        due: row.get(3)?,
        repeat: Repeat::decode(&row.get::<_, String>(4)?),
    })
}

/// Adds a column to a table made by an older isle.
fn add_column(conn: &Connection, table: &str, column: &str, kind: &str) -> rusqlite::Result<()> {
    let there = conn
        .prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")?
        .exists([table, column])?;
    if there {
        return Ok(());
    }
    conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))
}

pub struct TaskStore {
    conn: Connection,
}

impl TaskStore {
    pub fn default_path() -> Option<PathBuf> {
        dirs::data_local_dir().map(|d| d.join("isle").join("state.db"))
    }

    pub fn open_default() -> Option<Self> {
        let path = Self::default_path()?;
        if let Some(parent) = path.parent()
            && let Err(err) = fs::create_dir_all(parent)
        {
            warn!("could not create data dir {}: {err}", parent.display());
            return None;
        }
        match Self::open_path(&path) {
            Ok(store) => {
                debug!("opened SQLite task store at {}", path.display());
                Some(store)
            }
            Err(err) => {
                warn!("could not open SQLite store {}: {err}", path.display());
                None
            }
        }
    }

    pub fn open_path(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS tasks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                completed INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
            );",
        )?;
        add_column(&conn, "tasks", "due", "INTEGER")?;
        add_column(&conn, "tasks", "repeat", "TEXT NOT NULL DEFAULT ''")?;
        // It already rang at `due`.
        add_column(&conn, "tasks", "rang", "INTEGER NOT NULL DEFAULT 0")?;
        Ok(Self { conn })
    }

    pub fn list(&self) -> Vec<TaskItem> {
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id, title, completed, due, repeat FROM tasks
             ORDER BY completed, due IS NULL, due, id DESC
             LIMIT 100",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map([], task_row) else {
            return Vec::new();
        };

        rows.flatten().collect()
    }

    pub fn add(&self, title: &str) -> rusqlite::Result<TaskItem> {
        let cleaned = title.trim();
        let mut stmt = self
            .conn
            .prepare_cached("INSERT INTO tasks (title, completed) VALUES (?1, 0)")?;
        stmt.execute(params![cleaned])?;
        let id = self.conn.last_insert_rowid();
        Ok(TaskItem {
            id,
            title: cleaned.to_string(),
            completed: false,
            due: None,
            repeat: None,
        })
    }

    /// Adds a reminder; without a date it is a plain task.
    pub fn add_reminder(&self, reminder: &Reminder) -> rusqlite::Result<()> {
        let task = self.add(&reminder.title)?;
        let repeat = reminder.repeat.map(Repeat::encode).unwrap_or_default();
        self.conn.execute(
            "UPDATE tasks SET due = ?2, repeat = ?3 WHERE id = ?1",
            params![task.id, reminder.due.map(when::to_epoch), repeat],
        )?;
        Ok(())
    }

    /// When the next reminder rings.
    pub fn next_due(&self) -> Option<i64> {
        self.conn
            .query_row(
                "SELECT MIN(due) FROM tasks WHERE completed = 0 AND rang = 0",
                [],
                |r| r.get(0),
            )
            .ok()?
    }

    /// Reminders whose time has come, as they were due. Those that repeat move on to their
    /// next time, however many were missed.
    pub fn take_due(&self, now: i64) -> rusqlite::Result<Vec<TaskItem>> {
        let due: Vec<TaskItem> = self
            .conn
            .prepare_cached(
                "SELECT id, title, completed, due, repeat FROM tasks
                 WHERE completed = 0 AND rang = 0 AND due <= ?1 ORDER BY due",
            )?
            .query_map([now], task_row)?
            .collect::<rusqlite::Result<_>>()?;
        for task in &due {
            match task.repeat {
                Some(_) => self.move_on(task, now)?,
                None => {
                    self.conn
                        .execute("UPDATE tasks SET rang = 1 WHERE id = ?1", [task.id])?;
                }
            }
        }
        Ok(due)
    }

    fn move_on(&self, task: &TaskItem, now: i64) -> rusqlite::Result<()> {
        let (Some(repeat), Some(due)) = (task.repeat, task.due) else {
            return Ok(());
        };
        let next = repeat.next(when::from_epoch(due), when::from_epoch(now));
        self.conn.execute(
            "UPDATE tasks SET due = ?2 WHERE id = ?1",
            params![task.id, when::to_epoch(next)],
        )?;
        Ok(())
    }

    /// Rings again at `due`. False for one that repeats: its series stays as it is.
    pub fn snooze(&self, id: i64, due: i64) -> rusqlite::Result<bool> {
        let changed = self.conn.execute(
            "UPDATE tasks SET due = ?2, rang = 0, completed = 0 WHERE id = ?1 AND repeat = ''",
            params![id, due],
        )?;
        Ok(changed > 0)
    }

    /// Done, from its alert; one that repeats just waits for the next time.
    pub fn complete(&self, id: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "UPDATE tasks SET completed = 1 WHERE id = ?1 AND repeat = ''",
            [id],
        )?;
        Ok(())
    }

    pub fn toggle(&self, id: i64) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare_cached(
            "UPDATE tasks SET completed = CASE WHEN completed = 0 THEN 1 ELSE 0 END WHERE id = ?1",
        )?;
        stmt.execute(params![id])?;
        // Switched back on, one that repeats does not ring for the times it was off.
        let now = crate::clock::now().timestamp();
        let back = self
            .conn
            .query_row(
                "SELECT id, title, completed, due, repeat FROM tasks
                 WHERE id = ?1 AND completed = 0 AND due <= ?2",
                [id, now],
                task_row,
            )
            .optional()?;
        back.map_or(Ok(()), |task| self.move_on(&task, now))
    }

    pub fn delete(&self, id: i64) -> rusqlite::Result<()> {
        let mut stmt = self
            .conn
            .prepare_cached("DELETE FROM tasks WHERE id = ?1")?;
        stmt.execute(params![id])?;
        Ok(())
    }

    pub fn clear_completed(&self) -> rusqlite::Result<()> {
        let mut stmt = self
            .conn
            .prepare_cached("DELETE FROM tasks WHERE completed != 0")?;
        stmt.execute([])?;
        Ok(())
    }
}

/// Clipboard items the user pinned: the only ones that outlive isle.
pub struct PinStore {
    conn: Connection,
}

pub struct Pin {
    pub hash: u64,
    pub mime: String,
    pub data: Vec<u8>,
}

impl PinStore {
    pub fn open_default() -> Option<Self> {
        let path = TaskStore::default_path()?;
        fs::create_dir_all(path.parent()?).ok()?;
        let store = Connection::open(&path).and_then(Self::init);
        // Copied things and notifications are nobody else's business.
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
        let _ = fs::set_permissions(&path, mode);
        store
            .map_err(|err| warn!("could not open the pinned clipboard: {err}"))
            .ok()
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS pins (
                hash INTEGER PRIMARY KEY,
                mime TEXT NOT NULL,
                data BLOB NOT NULL,
                pinned_at INTEGER NOT NULL DEFAULT (strftime('%s','now'))
            );
            CREATE TABLE IF NOT EXISTS tray (url TEXT PRIMARY KEY);",
        )?;
        Ok(Self { conn })
    }

    pub fn add(&self, hash: u64, mime: &str, data: &[u8]) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO pins (hash, mime, data) VALUES (?1, ?2, ?3)",
            params![hash as i64, mime, data],
        )?;
        Ok(())
    }

    pub fn remove(&self, hash: u64) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM pins WHERE hash = ?1", [hash as i64])?;
        Ok(())
    }

    /// Files left in the tray, newest first.
    pub fn tray(&self) -> rusqlite::Result<Vec<String>> {
        self.conn
            .prepare("SELECT url FROM tray ORDER BY rowid DESC")?
            .query_map([], |r| r.get(0))?
            .collect()
    }

    pub fn set_in_tray(&self, url: &str, kept: bool) -> rusqlite::Result<()> {
        self.conn.execute(
            if kept {
                "INSERT OR REPLACE INTO tray (url) VALUES (?1)"
            } else {
                "DELETE FROM tray WHERE url = ?1"
            },
            [url],
        )?;
        Ok(())
    }

    /// Oldest first.
    pub fn list(&self) -> rusqlite::Result<Vec<Pin>> {
        self.conn
            .prepare("SELECT hash, mime, data FROM pins ORDER BY pinned_at, rowid")?
            .query_map([], |r| {
                Ok(Pin {
                    hash: r.get::<_, i64>(0)? as u64,
                    mime: r.get(1)?,
                    data: r.get(2)?,
                })
            })?
            .collect()
    }
}

/// Notification history and the Do Not Disturb flag, in the same `state.db` as the tasks
/// (its own connection; SQLite WAL lets both coexist).
pub struct NotificationStore {
    conn: Connection,
}

impl NotificationStore {
    pub fn open_default() -> Option<Self> {
        let path = TaskStore::default_path()?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).ok()?;
        }
        match Connection::open(&path).and_then(Self::init) {
            Ok(store) => Some(store),
            Err(err) => {
                warn!(
                    "could not open notification store {}: {err}",
                    path.display()
                );
                None
            }
        }
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS notifications (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                app TEXT NOT NULL,
                summary TEXT NOT NULL,
                body TEXT NOT NULL,
                desktop_entry TEXT,
                received_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS snoozes (
                due INTEGER NOT NULL,
                notification INTEGER NOT NULL,
                app TEXT NOT NULL,
                summary TEXT NOT NULL,
                body TEXT NOT NULL,
                desktop_entry TEXT,
                urls TEXT NOT NULL,
                task INTEGER
            );",
        )?;
        add_column(&conn, "notifications", "urls", "TEXT NOT NULL DEFAULT ''")?;
        Ok(Self { conn })
    }

    /// Stores a notification, keeps only the newest `NOTIFICATION_HISTORY`, and returns it
    /// with its row id.
    pub fn insert(
        &self,
        app: &str,
        summary: &str,
        body: &str,
        desktop_entry: Option<&str>,
        urls: &[String],
    ) -> rusqlite::Result<NotificationRecord> {
        let now = crate::clock::now();
        self.conn
            .prepare_cached(
                "INSERT INTO notifications (app, summary, body, desktop_entry, received_at, urls)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?
            .execute(params![
                app,
                summary,
                body,
                desktop_entry,
                now.timestamp(),
                urls.join("\n")
            ])?;
        let id = self.conn.last_insert_rowid();
        self.conn
            .prepare_cached(
                "DELETE FROM notifications WHERE id NOT IN
                 (SELECT id FROM notifications ORDER BY id DESC LIMIT ?1)",
            )?
            .execute(params![NOTIFICATION_HISTORY as i64])?;
        Ok(NotificationRecord {
            id,
            app: app.to_string(),
            summary: summary.to_string(),
            body: body.to_string(),
            time_label: time_label(now.timestamp()),
            desktop_entry: desktop_entry.map(str::to_string),
            urls: urls.to_vec(),
            ..Default::default()
        })
    }

    /// Keeps a copy to show again at `due`, even if its history row is gone by then.
    pub fn snooze(&self, record: &NotificationRecord, due: i64) -> rusqlite::Result<()> {
        self.conn
            .execute("DELETE FROM snoozes WHERE notification = ?1", [record.id])?;
        self.conn.execute(
            "INSERT INTO snoozes (due, notification, app, summary, body, desktop_entry, urls, task)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                due,
                record.id,
                record.app,
                record.summary,
                record.body,
                record.desktop_entry,
                record.urls.join("\n"),
                record.task
            ],
        )?;
        Ok(())
    }

    pub fn next_snooze(&self) -> Option<i64> {
        self.conn
            .query_row("SELECT MIN(due) FROM snoozes", [], |r| r.get(0))
            .ok()?
    }

    /// Snoozed notifications whose time has come, with the id they had.
    pub fn take_snoozed(&self, now: i64) -> rusqlite::Result<Vec<NotificationRecord>> {
        let back = self
            .conn
            .prepare_cached(
                "SELECT notification, app, summary, body, desktop_entry, urls, task
                 FROM snoozes WHERE due <= ?1 ORDER BY due",
            )?
            .query_map([now], |row| {
                Ok(NotificationRecord {
                    id: row.get(0)?,
                    app: row.get(1)?,
                    summary: row.get(2)?,
                    body: row.get(3)?,
                    desktop_entry: row.get(4)?,
                    urls: split_urls(&row.get::<_, String>(5)?),
                    task: row.get(6)?,
                    ..Default::default()
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        self.conn
            .execute("DELETE FROM snoozes WHERE due <= ?1", [now])?;
        Ok(back)
    }

    /// New text for a notification the app replaced.
    pub fn update(&self, id: i64, summary: &str, body: &str) -> rusqlite::Result<()> {
        self.conn
            .prepare_cached(
                "UPDATE notifications SET summary = ?2, body = ?3, received_at = ?4 WHERE id = ?1",
            )?
            .execute(params![id, summary, body, crate::clock::now().timestamp()])?;
        Ok(())
    }

    /// Newest first.
    pub fn list(&self) -> Vec<NotificationRecord> {
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id, app, summary, body, desktop_entry, received_at, urls
             FROM notifications ORDER BY id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let Ok(rows) = stmt.query_map(params![NOTIFICATION_HISTORY as i64], |row| {
            Ok(NotificationRecord {
                id: row.get(0)?,
                app: row.get(1)?,
                summary: row.get(2)?,
                body: row.get(3)?,
                desktop_entry: row.get(4)?,
                time_label: time_label(row.get(5)?),
                urls: split_urls(&row.get::<_, String>(6)?),
                ..Default::default()
            })
        }) else {
            return Vec::new();
        };
        rows.flatten().collect()
    }

    pub fn apply(&self, mutation: &NotificationMutation) -> rusqlite::Result<()> {
        match mutation {
            NotificationMutation::Delete(id) => {
                self.conn
                    .prepare_cached("DELETE FROM notifications WHERE id = ?1")?
                    .execute(params![id])?;
            }
            NotificationMutation::Clear => {
                self.conn
                    .prepare_cached("DELETE FROM notifications")?
                    .execute([])?;
            }
            NotificationMutation::SetDnd(on) => {
                self.conn
                    .prepare_cached(
                        "INSERT INTO settings (key, value) VALUES ('dnd', ?1)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    )?
                    .execute(params![if *on { "1" } else { "0" }])?;
            }
        }
        Ok(())
    }

    pub fn dnd(&self) -> bool {
        self.conn
            .query_row("SELECT value FROM settings WHERE key = 'dnd'", [], |r| {
                r.get::<_, String>(0)
            })
            .is_ok_and(|v| v == "1")
    }
}

/// "HH:MM" for today, "DD/MM" for older notifications.
fn time_label(epoch: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(at) = Local.timestamp_opt(epoch, 0).single() else {
        return String::new();
    };
    if at.date_naive() == crate::clock::now().date_naive() {
        at.format("%H:%M").to_string()
    } else {
        at.format("%d/%m").to_string()
    }
}

/// Lightweight local `.ics` reader: collects `(year, month, day)` dates that have calendar events
/// from `~/.local/share/isle/*.ics` (if present) so the mini calendar highlights busy days with a dot.
pub fn load_local_ics_event_days() -> HashSet<(i32, u32, u32)> {
    let mut days = HashSet::new();
    let Some(dir) = dirs::data_local_dir().map(|d| d.join("isle")) else {
        return days;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return days;
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("ics") {
            continue;
        }
        if let Ok(content) = fs::read_to_string(&path) {
            parse_ics_dates_into(&content, &mut days);
        }
    }
    days
}

pub fn parse_ics_dates_into(content: &str, out: &mut HashSet<(i32, u32, u32)>) {
    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("DTSTART") {
            continue;
        }
        let Some((_, val)) = trimmed.split_once(':') else {
            continue;
        };
        let digits: String = val.chars().take(8).collect();
        if digits.len() == 8
            && digits.chars().all(|c| c.is_ascii_digit())
            && let (Ok(y), Ok(m), Ok(d)) = (
                digits[0..4].parse::<i32>(),
                digits[4..6].parse::<u32>(),
                digits[6..8].parse::<u32>(),
            )
            && (1..=12).contains(&m)
            && (1..=31).contains(&d)
        {
            out.insert((y, m, d));
        }
    }
}

fn split_urls(joined: &str) -> Vec<String> {
    joined
        .split('\n')
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_round_trip() {
        let s = NotificationStore::open_in_memory().unwrap();
        let urls = vec!["file:///tmp/a.png".to_string()];
        let r = s.insert("Spectacle", "Captura", "", None, &urls).unwrap();
        assert_eq!(r.urls, urls);
        assert_eq!(s.list()[0].urls, urls);
    }

    #[test]
    fn migrates_table_without_urls() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE notifications (id INTEGER PRIMARY KEY AUTOINCREMENT,
             app TEXT NOT NULL, summary TEXT NOT NULL, body TEXT NOT NULL,
             desktop_entry TEXT, received_at INTEGER NOT NULL);
             INSERT INTO notifications (app, summary, body, received_at) VALUES ('a','s','b',0);",
        )
        .unwrap();
        let s = NotificationStore::init(conn).unwrap();
        assert_eq!(s.list().len(), 1);
        assert!(s.list()[0].urls.is_empty());
    }

    #[test]
    fn sqlite_task_crud_works() {
        let store = TaskStore::open_in_memory().unwrap();
        let t1 = store.add("Revisar PR").unwrap();
        let t2 = store.add("Probar Isle").unwrap();
        assert_eq!(store.list().len(), 2);

        store.toggle(t1.id).unwrap();
        let list = store.list();
        // Incomplete tasks sort first
        assert_eq!(list[0].id, t2.id);
        assert!(!list[0].completed);
        assert_eq!(list[1].id, t1.id);
        assert!(list[1].completed);

        store.clear_completed().unwrap();
        assert_eq!(store.list().len(), 1);

        store.delete(t2.id).unwrap();
        assert!(store.list().is_empty());
    }

    #[test]
    fn reminders_ring_once_and_repeats_move_on() {
        let store = TaskStore::open_in_memory().unwrap();
        let t0 = when::to_epoch(when::from_epoch(1_797_000_000));
        let add = |title: &str, repeat| {
            let due = Some(when::from_epoch(t0));
            let title = title.to_string();
            store
                .add_reminder(&Reminder { title, due, repeat })
                .unwrap();
        };
        add("una vez", None);
        add("cada hora", Some(Repeat::Minutes(60)));
        store.add("sin fecha").unwrap();
        assert_eq!(store.next_due(), Some(t0));
        assert!(store.take_due(t0 - 1).unwrap().is_empty());

        // Five hours late: each rings once.
        let late = t0 + 5 * 3600 + 60;
        let rang = store.take_due(late).unwrap();
        assert_eq!(rang.len(), 2);
        assert!(store.take_due(late).unwrap().is_empty());
        assert_eq!(store.next_due(), Some(t0 + 6 * 3600));

        let id = |title: &str| rang.iter().find(|t| t.title == title).unwrap().id;
        assert!(store.snooze(id("una vez"), late + 600).unwrap());
        assert!(!store.snooze(id("cada hora"), late + 600).unwrap());
        assert_eq!(store.next_due(), Some(late + 600));

        store.complete(id("una vez")).unwrap();
        store.complete(id("cada hora")).unwrap();
        assert_eq!(store.next_due(), Some(t0 + 6 * 3600));
    }

    #[test]
    fn pins_round_trip() {
        let store = PinStore::init(Connection::open_in_memory().unwrap()).unwrap();
        store.add(u64::MAX, "text/plain", b"hola").unwrap();
        store.add(u64::MAX, "text/plain", b"hola").unwrap();
        store.add(2, "image/png", &[0, 255]).unwrap();
        let pins = store.list().unwrap();
        assert_eq!(pins.len(), 2);
        assert!(pins.iter().any(|p| p.hash == u64::MAX && p.data == b"hola"));
        store.remove(u64::MAX).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);

        for url in ["file:///a", "file:///b", "file:///a"] {
            store.set_in_tray(url, true).unwrap();
        }
        assert_eq!(store.tray().unwrap(), ["file:///a", "file:///b"]);
        store.set_in_tray("file:///a", false).unwrap();
        assert_eq!(store.tray().unwrap(), ["file:///b"]);
    }

    #[test]
    fn migrates_tasks_without_dates() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL,
             completed INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL DEFAULT (strftime('%s','now')));
             INSERT INTO tasks (title) VALUES ('vieja');",
        )
        .unwrap();
        let store = TaskStore::init(conn).unwrap();
        assert_eq!(store.list()[0].title, "vieja");
        assert_eq!((store.list()[0].due, store.next_due()), (None, None));
    }

    #[test]
    fn snoozed_notifications_come_back_once() {
        let s = NotificationStore::open_in_memory().unwrap();
        let mut r = s.insert("Chat", "Ana", "hola", None, &[]).unwrap();
        r.task = Some(7);
        s.snooze(&r, 100).unwrap();
        s.snooze(&r, 200).unwrap();
        s.apply(&NotificationMutation::Clear).unwrap();
        assert_eq!(s.next_snooze(), Some(200));
        assert!(s.take_snoozed(150).unwrap().is_empty());
        let back = s.take_snoozed(200).unwrap();
        assert_eq!((back.len(), back[0].id, back[0].task), (1, r.id, Some(7)));
        assert_eq!(back[0].body, "hola");
        assert!(s.take_snoozed(999).unwrap().is_empty());
        assert_eq!(s.next_snooze(), None);
    }

    #[test]
    fn parses_ics_dtstart_dates() {
        let sample =
            "BEGIN:VEVENT\nDTSTART;VALUE=DATE:20261215\nDTSTART:20261224T180000Z\nEND:VEVENT";
        let mut set = HashSet::new();
        parse_ics_dates_into(sample, &mut set);
        assert!(set.contains(&(2026, 12, 15)));
        assert!(set.contains(&(2026, 12, 24)));
    }

    #[test]
    fn notification_history_persists_prunes_and_toggles_dnd() {
        let store = NotificationStore::open_in_memory().unwrap();
        for i in 0..(NOTIFICATION_HISTORY + 5) {
            store
                .insert("App", &format!("n{i}"), "", Some("org.app"), &[])
                .unwrap();
        }
        let list = store.list();
        assert_eq!(list.len(), NOTIFICATION_HISTORY);
        assert_eq!(list[0].summary, format!("n{}", NOTIFICATION_HISTORY + 4));
        assert_eq!(list[0].desktop_entry.as_deref(), Some("org.app"));

        store
            .apply(&NotificationMutation::Delete(list[0].id))
            .unwrap();
        assert_eq!(store.list().len(), NOTIFICATION_HISTORY - 1);
        store.apply(&NotificationMutation::Clear).unwrap();
        assert!(store.list().is_empty());

        assert!(!store.dnd());
        store.apply(&NotificationMutation::SetDnd(true)).unwrap();
        assert!(store.dnd());
        store.apply(&NotificationMutation::SetDnd(false)).unwrap();
        assert!(!store.dnd());
    }
}
