use crate::state::{NOTIFICATION_HISTORY, NotificationMutation, NotificationRecord};
use rusqlite::{Connection, params};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{debug, warn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskItem {
    pub id: i64,
    pub title: String,
    pub completed: bool,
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
        Ok(Self { conn })
    }

    pub fn list(&self) -> Vec<TaskItem> {
        let Ok(mut stmt) = self.conn.prepare_cached(
            "SELECT id, title, completed FROM tasks
             ORDER BY completed ASC, id DESC
             LIMIT 30",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map([], |row| {
            Ok(TaskItem {
                id: row.get(0)?,
                title: row.get(1)?,
                completed: row.get::<_, i64>(2)? != 0,
            })
        }) else {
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
        })
    }

    pub fn toggle(&self, id: i64) -> rusqlite::Result<()> {
        let mut stmt = self.conn.prepare_cached(
            "UPDATE tasks SET completed = CASE WHEN completed = 0 THEN 1 ELSE 0 END WHERE id = ?1",
        )?;
        stmt.execute(params![id])?;
        Ok(())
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
            );",
        )?;
        let has_urls = conn
            .prepare("SELECT 1 FROM pragma_table_info('notifications') WHERE name = 'urls'")?
            .exists([])?;
        if !has_urls {
            conn.execute_batch(
                "ALTER TABLE notifications ADD COLUMN urls TEXT NOT NULL DEFAULT ''",
            )?;
        }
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
