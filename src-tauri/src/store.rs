//! SQLite persistence. Everything except KDF parameters and the salt is stored
//! as opaque sealed blobs; the database never sees plaintext.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{AppError, AppResult, other};
use crate::model::Tombstone;

const SCHEMA_VERSION: i64 = 2;

pub struct Store {
    conn: Mutex<Connection>,
    path: PathBuf,
}

pub struct RawRecord {
    pub id: String,
    pub kind: String,
    pub blob: Vec<u8>,
}

impl Store {
    pub fn open(path: &Path) -> AppResult<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA foreign_keys=ON;")?;
        migrate(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
        })
    }

    fn conn(&self) -> AppResult<std::sync::MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| other("database mutex poisoned"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get_meta(&self, key: &str) -> AppResult<Option<Vec<u8>>> {
        let c = self.conn()?;
        Ok(
            c.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()?,
        )
    }

    pub fn set_meta(&self, key: &str, value: &[u8]) -> AppResult<()> {
        let c = self.conn()?;
        c.execute(
            "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn all_records(&self) -> AppResult<Vec<RawRecord>> {
        let c = self.conn()?;
        let mut stmt = c.prepare("SELECT id, kind, blob FROM records")?;
        let rows = stmt
            .query_map([], |r| {
                Ok(RawRecord {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    blob: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn put_record(&self, id: &str, kind: &str, blob: &[u8]) -> AppResult<()> {
        let c = self.conn()?;
        c.execute(
            "INSERT INTO records(id, kind, blob, updated_at) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, blob = excluded.blob, updated_at = excluded.updated_at",
            params![id, kind, blob, crate::model::now_ms()],
        )?;
        Ok(())
    }

    pub fn get_record(&self, id: &str) -> AppResult<Option<Vec<u8>>> {
        let c = self.conn()?;
        Ok(
            c.query_row("SELECT blob FROM records WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?,
        )
    }

    /// Delete records and remember the deletions (tombstones) for sync.
    pub fn delete_records(&self, ids: &[String], tombs: &[Tombstone]) -> AppResult<()> {
        self.apply_batch(&[], ids, tombs, &[])
    }

    /// One transaction: upsert records, delete records, upsert / drop tombstones.
    pub fn apply_batch(
        &self,
        puts: &[(String, String, Vec<u8>)],
        deletes: &[String],
        tombs: &[Tombstone],
        drop_tombs: &[String],
    ) -> AppResult<()> {
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        let now = crate::model::now_ms();
        for (id, kind, blob) in puts {
            tx.execute(
                "INSERT INTO records(id, kind, blob, updated_at) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, blob = excluded.blob, updated_at = excluded.updated_at",
                params![id, kind, blob, now],
            )?;
        }
        for id in deletes {
            tx.execute("DELETE FROM records WHERE id = ?1", params![id])?;
        }
        for t in tombs {
            tx.execute(
                "INSERT INTO tombstones(id, kind, deleted_at) VALUES(?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, deleted_at = MAX(deleted_at, excluded.deleted_at)",
                params![t.id, t.kind, t.deleted_at],
            )?;
        }
        for id in drop_tombs {
            tx.execute("DELETE FROM tombstones WHERE id = ?1", params![id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn all_tombstones(&self) -> AppResult<Vec<Tombstone>> {
        let c = self.conn()?;
        let mut stmt = c.prepare("SELECT id, kind, deleted_at FROM tombstones")?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Tombstone {
                    id: r.get(0)?,
                    kind: r.get(1)?,
                    deleted_at: r.get(2)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Atomically replace meta + re-sealed records (master-password change / key adoption).
    pub fn rewrite_all(
        &self,
        meta: &[(&str, Vec<u8>)],
        records: &[(String, String, Vec<u8>)],
    ) -> AppResult<()> {
        let mut c = self.conn()?;
        let tx = c.transaction()?;
        for (k, v) in meta {
            tx.execute(
                "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![k, v],
            )?;
        }
        for (id, kind, blob) in records {
            tx.execute(
                "INSERT INTO records(id, kind, blob, updated_at) VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET kind = excluded.kind, blob = excluded.blob",
                params![id, kind, blob, crate::model::now_ms()],
            )?;
        }
        tx.execute("DELETE FROM audit", [])?;
        tx.commit()?;
        Ok(())
    }

    pub fn append_audit(&self, ts: i64, blob: &[u8]) -> AppResult<()> {
        let c = self.conn()?;
        c.execute(
            "INSERT INTO audit(ts, blob) VALUES(?1, ?2)",
            params![ts, blob],
        )?;
        // Keep the log bounded.
        c.execute(
            "DELETE FROM audit WHERE id NOT IN (SELECT id FROM audit ORDER BY id DESC LIMIT 2000)",
            [],
        )?;
        Ok(())
    }

    pub fn recent_audit(&self, limit: u32) -> AppResult<Vec<(i64, Vec<u8>)>> {
        let c = self.conn()?;
        let mut stmt = c.prepare("SELECT id, blob FROM audit ORDER BY id DESC LIMIT ?1")?;
        let rows = stmt
            .query_map(params![limit], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn backup_to(&self, dest: &Path) -> AppResult<()> {
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        let c = self.conn()?;
        let dest_str = dest
            .to_str()
            .ok_or_else(|| AppError::Invalid("đường dẫn backup không hợp lệ".into()))?;
        c.execute("VACUUM INTO ?1", params![dest_str])?;
        Ok(())
    }
}

fn migrate(conn: &Connection) -> AppResult<()> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 1 {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value BLOB NOT NULL);
             CREATE TABLE IF NOT EXISTS records (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 blob BLOB NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS audit (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 ts INTEGER NOT NULL,
                 blob BLOB NOT NULL
             );
             PRAGMA user_version = 1;
             COMMIT;",
        )?;
    }
    if version < 2 {
        conn.execute_batch(
            "BEGIN;
             CREATE TABLE IF NOT EXISTS tombstones (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL,
                 deleted_at INTEGER NOT NULL
             );
             PRAGMA user_version = 2;
             COMMIT;",
        )?;
    }
    if version > SCHEMA_VERSION {
        return Err(other("Database được tạo bởi phiên bản DevHub mới hơn"));
    }
    Ok(())
}
