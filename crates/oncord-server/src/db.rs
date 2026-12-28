use parking_lot::Mutex;
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use ulid::Ulid;

const MIGRATION_0001: &str = include_str!("../migrations/0001_init_sqlite.sql");

/// Thread-safe, bounded-memory SQLite (WAL + FTS5) database engine for Oncord.
/// Uses a dedicated writer mutex + lightweight read connections with capped page caches (~4 MB max).
#[derive(Clone)]
pub struct Database {
    db_path: PathBuf,
    writer: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn open_and_migrate(path: &Path) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Không thể tạo thư mục chứa DB: {e}"))?;
        }
        let conn = open_tuned_connection(path)?;
        conn.execute_batch(MIGRATION_0001)
            .map_err(|e| format!("Lỗi chạy migration SQLite 0001: {e}"))?;
        let _ = conn.execute(
            "INSERT OR IGNORE INTO schema_migrations (version, name) VALUES (1, '0001_init_sqlite')",
            [],
        );

        Ok(Self {
            db_path: path.to_path_buf(),
            writer: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn path(&self) -> &Path {
        &self.db_path
    }

    /// Executes a transactional or write operation sequentially over the WAL writer connection.
    pub fn with_write<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&mut Connection) -> Result<T, String>,
    {
        let mut guard = self.writer.lock();
        f(&mut guard)
    }

    /// Opens a concurrent WAL reader connection (SQLite WAL allows parallel readers simultaneously with a writer)
    /// with a strict 2 MB page cache so read queries never accumulate unbounded memory.
    pub fn with_read<T, F>(&self, f: F) -> Result<T, String>
    where
        F: FnOnce(&Connection) -> Result<T, String>,
    {
        let conn = open_tuned_connection(&self.db_path)?;
        f(&conn)
    }

    /// Creates an atomic online hot backup of the SQLite database using `VACUUM INTO`.
    pub fn hot_backup_to(&self, backup_dest: &Path) -> Result<(), String> {
        if backup_dest.exists() {
            let _ = std::fs::remove_file(backup_dest);
        }
        let escaped = backup_dest.to_string_lossy().replace('\'', "''");
        self.with_write(|conn| {
            conn.execute_batch(&format!("VACUUM INTO '{escaped}';"))
                .map_err(|e| format!("Lỗi sao lưu cơ sở dữ liệu: {e}"))
        })
    }
}

fn open_tuned_connection(path: &Path) -> Result<Connection, String> {
    let conn =
        Connection::open(path).map_err(|e| format!("Không mở được SQLite {:?}: {e}", path))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA busy_timeout = 5000;
         PRAGMA cache_size = -2048;
         PRAGMA temp_store = MEMORY;",
    )
    .map_err(|e| format!("Không cấu hình được PRAGMA SQLite: {e}"))?;
    Ok(conn)
}

pub fn new_ulid() -> String {
    Ulid::new().to_string()
}

pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
