//! SQLite-backed library storage.
//!
//! The database is the authoritative store for track metadata.
//! Files can always be re-scanned, so the DB is rebuildable.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::{LibraryError, TrackMeta};

/// Schema version stored in `PRAGMA user_version`.
///
/// - 1: tables plus indexes on folder_id, album_key, artist, title, genre.
/// - 2: same tables; indexes matched to the queries (see `SCHEMA`). Version 1
///   databases are migrated in place by `init`. An older Maplay that opens a
///   version 2 database recreates its own indexes and sets the version back
///   to 1, so going back and forth is safe.
const SCHEMA_VERSION: i64 = 2;

/// Schema DDL for the library database.
///
/// Idempotent (`IF NOT EXISTS` / `IF EXISTS`), and run by `init` only when
/// the database is older than `SCHEMA_VERSION`. The table definitions are
/// the same as in version 1; only the indexes changed.
const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS folders(
    id   INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS tracks(
    id             INTEGER PRIMARY KEY,
    path           TEXT NOT NULL UNIQUE,
    folder_id      INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    mtime_ns       INTEGER NOT NULL,
    size           INTEGER NOT NULL,
    title          TEXT NOT NULL,
    artist         TEXT NOT NULL,
    album          TEXT NOT NULL,
    album_artist   TEXT NOT NULL,
    album_key      TEXT NOT NULL,
    genre          TEXT NOT NULL,
    track_no       INTEGER,
    disc_no        INTEGER,
    year           INTEGER,
    duration_ms    INTEGER NOT NULL,
    sample_rate    INTEGER,
    bit_depth      INTEGER,
    channels       INTEGER,
    bitrate_kbps   INTEGER
);

-- Version 1 indexes that no query uses (title) or that a covering index
-- below replaces (folder_id).
DROP INDEX IF EXISTS idx_tracks_title;
DROP INDEX IF EXISTS idx_tracks_folder_id;

-- file_states() reads only these columns; also serves ON DELETE CASCADE.
CREATE INDEX IF NOT EXISTS idx_tracks_folder_state ON tracks(folder_id, path, mtime_ns, size);
-- One album's tracks, in disc/track order.
CREATE INDEX IF NOT EXISTS idx_tracks_album_key ON tracks(album_key, disc_no, track_no);
CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);
-- The default list_tracks order, so the full list needs no sort. Must stay
-- identical to the ORDER BY in query.rs.
CREATE INDEX IF NOT EXISTS idx_tracks_default_order ON tracks(
    CASE WHEN album_artist = '' THEN artist ELSE album_artist END COLLATE NOCASE,
    album COLLATE NOCASE, disc_no IS NULL, disc_no, track_no IS NULL, track_no);
-- Covers list_albums() without a search.
CREATE INDEX IF NOT EXISTS idx_tracks_album_summary
    ON tracks(album_key, album, album_artist, artist, year, duration_ms);
"#;

/// Handle to the library database.
pub struct Library {
    pub(crate) conn: Connection,
}

/// Immutable file state for change detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileState {
    pub mtime_ns: i64,
    pub size: i64,
}

impl Library {
    /// Open an on-disk library at *path*.
    ///
    /// Enables WAL mode and foreign keys, then creates or migrates the schema.
    ///
    /// `synchronous = NORMAL` is the usual setting for WAL: a power cut can
    /// lose the last commits but never corrupts the file, and the database is
    /// only a cache that the next scan fills in again.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        // Up to 16 MiB of pages per connection (the default is 2 MiB); it only
        // grows to what is read, and 30,000 tracks take about 16 MiB on disk.
        conn.pragma_update(None, "cache_size", -16000)?;
        Self::init(&conn)?;
        Ok(Library { conn })
    }

    /// Open an in-memory library (for tests).
    ///
    /// WAL mode is not needed for in-memory databases.
    pub fn open_in_memory() -> Result<Self, LibraryError> {
        let conn = Connection::open_in_memory()?;
        Self::init(&conn)?;
        Ok(Library { conn })
    }

    /// Create the schema, or migrate an older one to `SCHEMA_VERSION`.
    ///
    /// The UI, the scanner and the watcher each open their own connection at
    /// startup, so the migration takes the write lock first (`IMMEDIATE`) and
    /// reads the version again under it: only one connection migrates, and
    /// the DDL and the new version are committed together or not at all.
    fn init(conn: &Connection) -> Result<(), LibraryError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        if Self::schema_version(conn)? >= SCHEMA_VERSION {
            return Ok(());
        }
        let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
        if Self::schema_version(&tx)? < SCHEMA_VERSION {
            tx.execute_batch(SCHEMA)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn schema_version(conn: &Connection) -> Result<i64, LibraryError> {
        Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
    }

    /// Register a folder. Returns the folder id (new or existing).
    pub fn add_folder(&self, path: &Path) -> Result<i64, LibraryError> {
        let path_str = path.to_string_lossy();
        self.conn.execute(
            "INSERT OR IGNORE INTO folders(path) VALUES (?1)",
            params![path_str],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM folders WHERE path = ?1",
            params![path_str],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// Remove a folder and all tracks inside it.
    ///
    /// Requires `foreign_keys=ON` so the cascade deletes tracks.
    pub fn remove_folder(&self, path: &Path) -> Result<(), LibraryError> {
        self.conn.execute(
            "DELETE FROM folders WHERE path = ?1",
            params![path.to_string_lossy()],
        )?;
        Ok(())
    }

    /// Return all registered folders ordered by path.
    pub fn folders(&self) -> Result<Vec<(i64, PathBuf)>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, path FROM folders ORDER BY path")?;
        let rows = stmt.query_map([], |row| {
            let path: String = row.get(1)?;
            Ok((row.get(0)?, PathBuf::from(path)))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// File states for every track in *folder_id*.
    pub fn file_states(&self, folder_id: i64) -> Result<HashMap<PathBuf, FileState>, LibraryError> {
        let mut stmt = self
            .conn
            .prepare("SELECT path, mtime_ns, size FROM tracks WHERE folder_id = ?1")?;
        let rows = stmt.query_map(params![folder_id], |row| {
            let path: String = row.get(0)?;
            let state = FileState {
                mtime_ns: row.get(1)?,
                size: row.get(2)?,
            };
            Ok((PathBuf::from(path), state))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Upsert a track row.
    ///
    /// `album_key` is `effective_album_artist + "\u{1f}" + album`.
    /// On conflict of `path`, all columns except `path` are updated.
    pub fn upsert_track(
        &self,
        folder_id: i64,
        path: &Path,
        state: FileState,
        meta: &TrackMeta,
    ) -> Result<(), LibraryError> {
        let path_str = path.to_string_lossy().into_owned();
        let album_key = format!("{}\u{1f}{}", meta.effective_album_artist(), meta.album);
        // Cached: a scan runs this once per new or changed file.
        let mut stmt = self.conn.prepare_cached(
            "INSERT INTO tracks(path, folder_id, mtime_ns, size, title, artist, album, album_artist, album_key, genre, track_no, disc_no, year, duration_ms, sample_rate, bit_depth, channels, bitrate_kbps) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) ON CONFLICT(path) DO UPDATE SET folder_id=excluded.folder_id, mtime_ns=excluded.mtime_ns, size=excluded.size, title=excluded.title, artist=excluded.artist, album=excluded.album, album_artist=excluded.album_artist, album_key=excluded.album_key, genre=excluded.genre, track_no=excluded.track_no, disc_no=excluded.disc_no, year=excluded.year, duration_ms=excluded.duration_ms, sample_rate=excluded.sample_rate, bit_depth=excluded.bit_depth, channels=excluded.channels, bitrate_kbps=excluded.bitrate_kbps",
        )?;
        stmt.execute(params![
            &path_str,
            folder_id,
            state.mtime_ns,
            state.size,
            &meta.title,
            &meta.artist,
            &meta.album,
            &meta.album_artist,
            &album_key,
            &meta.genre,
            meta.track_no.map(|v| v as i64),
            meta.disc_no.map(|v| v as i64),
            meta.year.map(|v| v as i64),
            meta.duration_ms as i64,
            meta.sample_rate.map(|v| v as i64),
            meta.bit_depth.map(|v| v as i64),
            meta.channels.map(|v| v as i64),
            meta.bitrate_kbps.map(|v| v as i64),
        ])?;
        Ok(())
    }

    /// Remove a single track by path.
    pub fn remove_track(&self, path: &Path) -> Result<(), LibraryError> {
        self.conn
            .prepare_cached("DELETE FROM tracks WHERE path = ?1")?
            .execute(params![path.to_string_lossy()])?;
        Ok(())
    }

    /// Force a WAL checkpoint so that all committed changes are visible to
    /// subsequent connections.
    ///
    /// This is useful in tests where multiple connections need to see the
    /// same data.
    pub fn checkpoint(&mut self) -> Result<(), LibraryError> {
        self.conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE)")?;
        Ok(())
    }

    /// Total number of tracks in the database.
    pub fn track_count(&self) -> Result<u64, LibraryError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |row| row.get(0))?;
        Ok(count as u64)
    }

    /// Execute a closure inside a manual transaction.
    ///
    /// On `Ok`, commits. On `Err`, rolls back (best-effort) and propagates the error.
    pub fn transaction<T>(
        &mut self,
        f: impl FnOnce(&Library) -> Result<T, LibraryError>,
    ) -> Result<T, LibraryError> {
        self.conn.execute_batch("BEGIN")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn sample_meta() -> TrackMeta {
        TrackMeta {
            title: "t".into(),
            artist: "a".into(),
            album: "b".into(),
            duration_ms: 1000,
            ..Default::default()
        }
    }

    #[test]
    fn test_add_folder_returns_id() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let id = lib.add_folder(dir.path()).unwrap();
        assert!(id >= 0);
    }

    #[test]
    fn test_add_folder_idempotent() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let id1 = lib.add_folder(dir.path()).unwrap();
        let id2 = lib.add_folder(dir.path()).unwrap();
        assert_eq!(id1, id2);
    }

    #[test]
    fn test_folders_returns_registered() {
        let lib = Library::open_in_memory().unwrap();
        let dir_a = tempfile::tempdir().unwrap();
        let dir_b = tempfile::tempdir().unwrap();
        lib.add_folder(dir_a.path()).unwrap();
        lib.add_folder(dir_b.path()).unwrap();
        let folders = lib.folders().unwrap();
        assert_eq!(folders.len(), 2);
        // Should be ordered by path.
        assert!(folders[0].1 < folders[1].1);
    }

    #[test]
    fn test_upsert_and_track_count() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);
    }

    #[test]
    fn test_upsert_twice_updates() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        // Update with different meta.
        let mut meta2 = sample_meta();
        meta2.title = "updated".into();
        let state2 = FileState {
            mtime_ns: 2_000_000_000,
            size: 200,
        };
        lib.upsert_track(folder_id, &file_path, state2, &meta2)
            .unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);
        // Verify it was updated, not duplicated.
        let mut stmt = lib
            .conn
            .prepare("SELECT title, mtime_ns, size FROM tracks WHERE path = ?")
            .unwrap();
        let path_str = file_path.to_string_lossy().into_owned();
        let (title, mtime_ns, size): (String, i64, i64) = stmt
            .query_row(params![&path_str], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?))
            })
            .unwrap();
        assert_eq!(title, "updated");
        assert_eq!(mtime_ns, 2_000_000_000);
        assert_eq!(size, 200);
    }

    #[test]
    fn test_file_states_roundtrip() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_234_567,
            size: 42,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        let states = lib.file_states(folder_id).unwrap();
        assert_eq!(states.len(), 1);
        let retrieved = states.get(&file_path).unwrap();
        assert_eq!(*retrieved, state);
    }

    #[test]
    fn test_remove_folder_deletes_tracks() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);
        lib.remove_folder(dir.path()).unwrap();
        assert_eq!(lib.track_count().unwrap(), 0);
    }

    #[test]
    fn test_remove_track() {
        let lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        lib.remove_track(&file_path).unwrap();
        assert_eq!(lib.track_count().unwrap(), 0);
    }

    #[test]
    fn test_transaction_commits() {
        let mut lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        let mut meta = sample_meta();
        meta.title = "tx_test".into();
        lib.transaction(|tx| tx.upsert_track(folder_id, &file_path, state, &meta))
            .unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);
    }

    #[test]
    fn test_transaction_rolls_back_on_error() {
        let mut lib = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib.add_folder(dir.path()).unwrap();
        // Insert one track outside transaction.
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        assert_eq!(lib.track_count().unwrap(), 1);

        // Transaction that fails — should not add a second track.
        let file_path2 = dir.path().join("song2.flac");
        fs::write(&file_path2, "fake").unwrap();
        let result: Result<(), LibraryError> = lib.transaction(|tx| {
            let meta = sample_meta();
            tx.upsert_track(folder_id, &file_path2, state, &meta)?;
            Err(LibraryError::Tag("rollback".into()))
        });
        assert!(result.is_err());
        // Count should still be 1.
        assert_eq!(lib.track_count().unwrap(), 1);
    }

    #[test]
    fn test_open_file_twice_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("lib.db");
        // First open.
        let _lib1 = Library::open(&db_path).unwrap();
        // Second open of the same file — should succeed (schema creation is idempotent).
        let lib2 = Library::open(&db_path).unwrap();
        assert_eq!(lib2.track_count().unwrap(), 0);
    }

    #[test]
    fn test_open_in_memory_isolated() {
        let lib1 = Library::open_in_memory().unwrap();
        let lib2 = Library::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let folder_id = lib1.add_folder(dir.path()).unwrap();
        let file_path = dir.path().join("song.flac");
        fs::write(&file_path, "fake").unwrap();
        let state = FileState {
            mtime_ns: 1_000_000_000,
            size: 100,
        };
        lib1.upsert_track(folder_id, &file_path, state, &sample_meta())
            .unwrap();
        assert_eq!(lib1.track_count().unwrap(), 1);
        assert_eq!(lib2.track_count().unwrap(), 0);
    }

    /// The version 1 schema exactly as Maplay 0.1.0 created it.
    const V1_SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS folders(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS tracks(
    id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    mtime_ns INTEGER NOT NULL, size INTEGER NOT NULL, title TEXT NOT NULL,
    artist TEXT NOT NULL, album TEXT NOT NULL, album_artist TEXT NOT NULL,
    album_key TEXT NOT NULL, genre TEXT NOT NULL, track_no INTEGER, disc_no INTEGER,
    year INTEGER, duration_ms INTEGER NOT NULL, sample_rate INTEGER, bit_depth INTEGER,
    channels INTEGER, bitrate_kbps INTEGER);
CREATE INDEX IF NOT EXISTS idx_tracks_folder_id ON tracks(folder_id);
CREATE INDEX IF NOT EXISTS idx_tracks_album_key ON tracks(album_key, disc_no, track_no);
CREATE INDEX IF NOT EXISTS idx_tracks_artist ON tracks(artist);
CREATE INDEX IF NOT EXISTS idx_tracks_title ON tracks(title);
CREATE INDEX IF NOT EXISTS idx_tracks_genre ON tracks(genre);
"#;

    /// What Maplay 0.1.0 did on every open.
    fn open_as_v1(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        conn.execute_batch(V1_SCHEMA).unwrap();
        conn.pragma_update(None, "user_version", "1").unwrap();
    }

    fn v1_db_with_tracks(dir: &Path, n: usize) -> PathBuf {
        let db = dir.join("lib.db");
        open_as_v1(&db);
        let conn = Connection::open(&db).unwrap();
        conn.execute("INSERT INTO folders(path) VALUES ('/m')", [])
            .unwrap();
        for i in 0..n {
            conn.execute(
                "INSERT INTO tracks(path, folder_id, mtime_ns, size, title, artist, album, \
                 album_artist, album_key, genre, duration_ms) \
                 VALUES (?1, 1, ?2, 10, ?3, 'a', 'b', '', 'a\u{1f}b', 'g', 1000)",
                params![format!("/m/{i}.flac"), i as i64, format!("t{i}")],
            )
            .unwrap();
        }
        db
    }

    fn index_names(lib: &Library) -> Vec<String> {
        let mut stmt = lib
            .conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND name LIKE 'idx_%' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    const V2_INDEXES: [&str; 6] = [
        "idx_tracks_album_key",
        "idx_tracks_album_summary",
        "idx_tracks_artist",
        "idx_tracks_default_order",
        "idx_tracks_folder_state",
        "idx_tracks_genre",
    ];

    #[test]
    fn test_migrates_v1_database_keeping_tracks() {
        let dir = tempfile::tempdir().unwrap();
        let db = v1_db_with_tracks(dir.path(), 50);

        let lib = Library::open(&db).unwrap();
        assert_eq!(Library::schema_version(&lib.conn).unwrap(), 2);
        assert_eq!(lib.track_count().unwrap(), 50);
        assert_eq!(index_names(&lib), V2_INDEXES);
        let states = lib.file_states(1).unwrap();
        assert_eq!(states.len(), 50);
        assert_eq!(
            states[Path::new("/m/7.flac")],
            FileState {
                mtime_ns: 7,
                size: 10
            }
        );
        drop(lib);

        // Opening again changes nothing.
        let lib = Library::open(&db).unwrap();
        assert_eq!(Library::schema_version(&lib.conn).unwrap(), 2);
        assert_eq!(index_names(&lib), V2_INDEXES);
    }

    #[test]
    fn test_new_database_is_v2() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::open(&dir.path().join("lib.db")).unwrap();
        assert_eq!(Library::schema_version(&lib.conn).unwrap(), 2);
        assert_eq!(index_names(&lib), V2_INDEXES);
        let mem = Library::open_in_memory().unwrap();
        assert_eq!(index_names(&mem), V2_INDEXES);
    }

    #[test]
    fn test_older_maplay_in_between_is_harmless() {
        let dir = tempfile::tempdir().unwrap();
        let db = v1_db_with_tracks(dir.path(), 5);
        drop(Library::open(&db).unwrap());
        // An older Maplay opens it: recreates its indexes, sets version 1.
        open_as_v1(&db);
        let lib = Library::open(&db).unwrap();
        assert_eq!(Library::schema_version(&lib.conn).unwrap(), 2);
        assert_eq!(index_names(&lib), V2_INDEXES);
        assert_eq!(lib.track_count().unwrap(), 5);
    }

    #[test]
    fn test_connections_opening_at_once_migrate_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = v1_db_with_tracks(dir.path(), 2000);
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let db = db.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    Library::open(&db).map(|lib| lib.track_count())
                })
            })
            .collect();
        for h in handles {
            assert_eq!(h.join().unwrap().unwrap().unwrap(), 2000);
        }
        let lib = Library::open(&db).unwrap();
        assert_eq!(index_names(&lib), V2_INDEXES);
    }

    #[test]
    fn test_default_order_uses_index_without_sorting() {
        let lib = Library::open_in_memory().unwrap();
        let sql = format!(
            "EXPLAIN QUERY PLAN SELECT {} FROM tracks ORDER BY {}",
            super::super::query::TRACK_COLUMNS,
            super::super::query::DEFAULT_ORDER
        );
        let mut stmt = lib.conn.prepare(&sql).unwrap();
        let plan: Vec<String> = stmt
            .query_map([], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plan = plan.join("; ");
        assert!(plan.contains("idx_tracks_default_order"), "{plan}");
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
