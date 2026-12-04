pub mod migrations;
pub mod notebook_repo;
pub mod repo;

use std::fs;
use std::path::{Path, PathBuf};

use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use r2d2::{CustomizeConnection, Pool, PooledConnection};
use r2d2_sqlite::SqliteConnectionManager;
use rusqlite::Connection;

use crate::error::LockerResult;

pub use notebook_repo::*;
pub use repo::*;

/// Platform-appropriate custom-protocol origin for Locker vault assets.
///
/// WebView2 on Windows resolves Tauri custom URI schemes under `http://<scheme>.localhost/`,
/// whereas macOS and Linux WebViews use `<scheme>://localhost/`.
#[cfg(target_os = "windows")]
pub const LOCKER_ASSET_ORIGIN: &str = "http://locker-asset.localhost";

#[cfg(not(target_os = "windows"))]
pub const LOCKER_ASSET_ORIGIN: &str = "locker-asset://localhost";

/// Percent-encoding set for `locker-asset` URL path segments.
/// Keeps RFC 3986 unreserved characters (`A-Z`, `a-z`, `0-9`, `-`, `_`, `.`, `~`) unencoded
/// and percent-encodes everything else (spaces, `#`, `?`, `%`, brackets, unicode, etc.).
const ASSET_SEGMENT_ENCODE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Returns the deterministic custom-protocol URL for a vault-relative file path
/// (`http://locker-asset.localhost/<segments>` on Windows, `locker-asset://localhost/<segments>`
/// on macOS/Linux).
pub fn asset_url_for_relative_path(rel_path: &str) -> String {
    let normalized = rel_path.replace('\\', "/");
    let encoded_segments: Vec<String> = normalized
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .map(|seg| utf8_percent_encode(seg, ASSET_SEGMENT_ENCODE_SET).to_string())
        .collect();
    format!("{LOCKER_ASSET_ORIGIN}/{}", encoded_segments.join("/"))
}

/// Returns the default Locker Vault directory (`~/Documents/Locker` when available).
pub fn default_vault_root() -> PathBuf {
    dirs::document_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join("Documents")))
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Locker")
}

/// Connection customizer ensuring every pooled SQLite connection enables foreign keys,
/// WAL mode, NORMAL synchronization, and a 5-second busy timeout.
#[derive(Debug)]
struct LockerConnectionCustomizer;

impl CustomizeConnection<Connection, rusqlite::Error> for LockerConnectionCustomizer {
    fn on_acquire(&self, conn: &mut Connection) -> Result<(), rusqlite::Error> {
        conn.execute_batch(migrations::CONNECTION_PRAGMAS)
    }
}

/// Thread-safe, pooled SQLite database handle backing Locker's local index and metadata store.
#[derive(Clone)]
pub struct Database {
    pool: Pool<SqliteConnectionManager>,
    vault_root: Option<PathBuf>,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("vault_root", &self.vault_root)
            .finish_non_exhaustive()
    }
}

impl Database {
    /// Opens (or initializes) `<vault_root>/.locker/locker.db` and runs all pending migrations.
    pub fn open(vault_root: &Path) -> LockerResult<Self> {
        let locker_dir = vault_root.join(".locker");
        fs::create_dir_all(&locker_dir)?;
        let db_path = locker_dir.join("locker.db");

        let manager = SqliteConnectionManager::file(&db_path);
        let pool = Pool::builder()
            .max_size(8)
            .min_idle(Some(2))
            .connection_customizer(Box::new(LockerConnectionCustomizer))
            .build(manager)?;

        {
            let mut conn = pool.get()?;
            migrations::run_migrations(&mut conn)?;
        }

        Ok(Self {
            pool,
            vault_root: Some(vault_root.to_path_buf()),
        })
    }

    /// Opens an isolated in-memory SQLite database suitable for fast unit and integration tests.
    ///
    /// Uses a single pooled connection (`max_size(1)`) so that the in-memory database state
    /// persists across all pool checkouts without colliding with other parallel tests.
    pub fn open_in_memory() -> LockerResult<Self> {
        let manager = SqliteConnectionManager::memory();
        let pool = Pool::builder()
            .max_size(1)
            .connection_customizer(Box::new(LockerConnectionCustomizer))
            .build(manager)?;

        {
            let mut conn = pool.get()?;
            migrations::run_migrations(&mut conn)?;
        }

        Ok(Self {
            pool,
            vault_root: None,
        })
    }

    /// Returns the vault root associated with this database, if opened on disk.
    pub fn vault_root(&self) -> Option<&Path> {
        self.vault_root.as_deref()
    }

    /// Checks out a pooled SQLite connection.
    pub fn conn(&self) -> LockerResult<PooledConnection<SqliteConnectionManager>> {
        Ok(self.pool.get()?)
    }

    /// Runs a closure with a checked-out SQLite connection.
    pub fn with_conn<F, T>(&self, f: F) -> LockerResult<T>
    where
        F: FnOnce(&Connection) -> LockerResult<T>,
    {
        let conn = self.conn()?;
        f(&conn)
    }

    /// Runs a closure inside an atomic SQLite transaction, committing on `Ok`.
    pub fn with_tx<F, T>(&self, f: F) -> LockerResult<T>
    where
        F: FnOnce(&rusqlite::Transaction<'_>) -> LockerResult<T>,
    {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }
}
