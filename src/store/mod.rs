mod read;
mod write;

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};

pub use read::{BoardRow, PrRow, RateLimit, Scope};
pub use write::Batch;

const SCHEMA_VERSION: i64 = 1;

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        // SQLite would make the file world-readable, and -wal and -shm copy its mode.
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("can't open {}", path.display()))?;
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA busy_timeout=5000;
             PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA foreign_keys=ON;",
        )?;
        let mut store = Self { conn };
        let tx = store.begin()?;
        if schema_version(&tx)? != SCHEMA_VERSION {
            recreate(&tx)?;
        }
        tx.commit()?;
        Ok(store)
    }

    pub fn open_read_only(path: &Path) -> Result<Self> {
        if !path.exists() {
            bail!("nothing cached yet, run `pinax sync` first");
        }
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if schema_version(&conn)? != SCHEMA_VERSION {
            bail!("the cache doesn't match this version of pinax, run `pinax sync` to rebuild it");
        }
        Ok(Self { conn })
    }

    pub fn is_current(&self) -> Result<bool> {
        Ok(schema_version(&self.conn)? == SCHEMA_VERSION)
    }

    /// Changes whenever another process commits, as long as this connection stays open.
    pub fn data_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .pragma_query_value(None, "data_version", |row| row.get(0))?)
    }

    fn begin(&mut self) -> Result<Transaction<'_>> {
        Ok(self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?)
    }
}

fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

fn recreate(tx: &Transaction) -> Result<()> {
    // Newest first, so no table is dropped while another still references it.
    let tables = tx
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY rowid DESC")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    for table in tables {
        tx.execute_batch(&format!("DROP TABLE \"{table}\""))?;
    }
    tx.execute_batch(include_str!("schema.sql"))?;
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}

#[cfg(test)]
mod tests;
