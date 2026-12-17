//! Folder scanning with incremental diff detection.

use std::fs;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;

use walkdir::WalkDir;

use super::FileState;
use super::LibraryError;
use super::TrackMeta;
use super::db::Library;
use super::tags::read_meta;

/// New or changed files whose tags are read together and then written in
/// one short transaction. Bounds memory and keeps the write lock brief.
const BATCH: usize = 512;

/// Threads reading tags at once. Reading is mostly waiting for the disk: a
/// few threads keep an SSD busy without making a hard disk seek back and
/// forth.
const MAX_READERS: usize = 4;

/// Statistics returned by a single scan.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ScanStats {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    pub unchanged: u32,
    pub errors: u32,
    pub folder_missing: bool,
}

impl ScanStats {
    /// Whether the scan changed the library (anything added, updated or removed).
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed > 0
    }
}

/// Audio extensions recognised by the library scanner (lowercase).
const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "m4a", "mp3", "aac", "wav", "aif", "aiff", "ogg", "oga",
];

/// Returns `true` when *path* has an audio extension (case-insensitive).
pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| AUDIO_EXTENSIONS.iter().any(|a| ext.eq_ignore_ascii_case(a)))
}

/// Read file-level metadata (mtime, size) for change detection.
///
/// Returns `None` when the file cannot be stat'd.
fn file_state(path: &Path) -> Option<FileState> {
    let md = fs::metadata(path).ok()?;
    let mtime_ns = md
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos() as i64;
    let size = md.len() as i64;
    Some(FileState { mtime_ns, size })
}

/// Scan *folder* and incrementally update the library.
///
/// If the folder does not exist or is not a directory, returns
/// `ScanStats { folder_missing: true, ..Default::default() }` without
/// touching the database.
///
/// Files that fail tag reading are counted as `errors` and left in the
/// database if they already exist.  New files that fail tag reading are
/// simply skipped.  Files that cannot be stat'd count as errors and, like
/// files that are gone, are removed from the database.
///
/// Changes are committed in batches, so a scan that stops part-way leaves
/// what it has done so far; the next scan picks up the rest.
pub fn scan_folder(lib: &mut Library, folder: &Path) -> Result<ScanStats, LibraryError> {
    if !folder.is_dir() {
        return Ok(ScanStats {
            folder_missing: true,
            ..Default::default()
        });
    }

    let folder_id = lib.add_folder(folder)?;
    // What is left in `known` after the walk is gone from disk.
    let mut known = lib.file_states(folder_id)?;
    let mut stats = ScanStats::default();
    let mut batch = Vec::new();

    for entry in WalkDir::new(folder)
        .follow_links(false)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        if !is_audio_path(path) {
            continue;
        }

        let Some(state) = file_state(path) else {
            stats.errors += 1;
            continue;
        };

        match known.remove(path) {
            Some(old) if old == state => stats.unchanged += 1,
            prev => {
                batch.push(Pending {
                    path: path.to_path_buf(),
                    state,
                    known: prev.is_some(),
                });
                if batch.len() >= BATCH {
                    write_batch(lib, folder_id, &mut batch, &mut stats)?;
                }
            }
        }
    }
    write_batch(lib, folder_id, &mut batch, &mut stats)?;

    if !known.is_empty() {
        lib.transaction(|tx| {
            for old_path in known.keys() {
                tx.remove_track(old_path)?;
            }
            Ok(())
        })?;
        stats.removed += known.len() as u32;
    }

    Ok(stats)
}

/// A new or changed file waiting for its tags to be read.
struct Pending {
    path: PathBuf,
    state: FileState,
    /// Already in the library (an update rather than an addition).
    known: bool,
}

/// Read the tags of every file in *batch*, then write them in one
/// transaction and empty the batch.
fn write_batch(
    lib: &mut Library,
    folder_id: i64,
    batch: &mut Vec<Pending>,
    stats: &mut ScanStats,
) -> Result<(), LibraryError> {
    if batch.is_empty() {
        return Ok(());
    }
    let metas = read_all(batch);
    let mut ok = Vec::with_capacity(batch.len());
    for (p, meta) in batch.iter().zip(metas) {
        match meta {
            Some(Ok(meta)) => ok.push((p, meta)),
            _ => stats.errors += 1,
        }
    }
    if !ok.is_empty() {
        lib.transaction(|tx| {
            for (p, meta) in &ok {
                tx.upsert_track(folder_id, &p.path, p.state, meta)?;
            }
            Ok(())
        })?;
        for (p, _) in &ok {
            if p.known {
                stats.updated += 1;
            } else {
                stats.added += 1;
            }
        }
    }
    batch.clear();
    Ok(())
}

/// Tags of every file in *batch*, in order, read on up to `MAX_READERS`
/// threads. `None` for a file on which the tag parser panicked (and for the
/// files of a thread that ended some other way), so a bug in the parser,
/// met on a malformed or crafted file, costs that file (counted as an
/// error) but not the scan. This holds on the calling thread too: a batch
/// of one file is read there, and a panic must not end the scan.
fn read_all(batch: &[Pending]) -> Vec<Option<Result<TrackMeta, LibraryError>>> {
    let read = |chunk: &[Pending]| -> Vec<Option<Result<TrackMeta, LibraryError>>> {
        chunk
            .iter()
            .map(|p| catch_unwind(|| read_meta(&p.path)).ok())
            .collect()
    };
    let readers = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(MAX_READERS)
        .min(batch.len());
    if readers <= 1 {
        return read(batch);
    }
    // Contiguous chunks: files of one folder mostly stay on one thread.
    let per = batch.len().div_ceil(readers);
    thread::scope(|s| {
        let running: Vec<_> = batch
            .chunks(per)
            .map(|chunk| {
                let handle = thread::Builder::new()
                    .name("maplay-tags".into())
                    .spawn_scoped(s, move || read(chunk));
                (chunk, handle)
            })
            .collect();
        let mut out = Vec::with_capacity(batch.len());
        for (chunk, handle) in running {
            match handle {
                Ok(h) => match h.join() {
                    Ok(v) => out.extend(v),
                    Err(_) => out.extend(chunk.iter().map(|_| None)),
                },
                // No thread to be had: read this chunk here instead.
                Err(_) => out.extend(read(chunk)),
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short silent 16-bit stereo WAV.
    fn write_wav(path: &Path) {
        let data_len: u32 = 4 * 441;
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data_len).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&44_100u32.to_le_bytes());
        b.extend_from_slice(&(44_100u32 * 4).to_le_bytes());
        b.extend_from_slice(&4u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&data_len.to_le_bytes());
        b.resize(44 + data_len as usize, 0);
        fs::write(path, b).unwrap();
    }

    fn scan(lib: &mut Library, dir: &Path) -> ScanStats {
        scan_folder(lib, dir).unwrap()
    }

    /// More files than one batch, broken files among them, then changes:
    /// the counts and the rows must come out the same as a one-by-one scan.
    #[test]
    fn test_scan_across_batches() {
        let dir = tempfile::tempdir().unwrap();
        let n = BATCH + 150;
        let mut paths = Vec::new();
        for i in 0..n {
            let sub = dir.path().join(format!("a{}", i % 7));
            fs::create_dir_all(&sub).unwrap();
            let ext = if i % 101 == 0 { "WAV" } else { "wav" };
            let p = sub.join(format!("{i:04}.{ext}"));
            write_wav(&p);
            paths.push(p);
        }
        fs::write(dir.path().join("broken.wav"), b"not audio").unwrap();
        fs::write(dir.path().join("notes.txt"), b"x").unwrap();

        let mut lib = Library::open_in_memory().unwrap();
        let s = scan(&mut lib, dir.path());
        assert_eq!(
            (s.added, s.updated, s.removed, s.errors),
            (n as u32, 0, 0, 1)
        );
        assert_eq!(lib.track_count().unwrap(), n as u64);

        let s = scan(&mut lib, dir.path());
        assert_eq!((s.added, s.unchanged, s.errors), (0, n as u32, 1));

        // Corrupt two known files: errors, but their rows stay.
        fs::write(&paths[3], b"garbage, longer than before").unwrap();
        fs::write(&paths[600], b"garbage, longer than before").unwrap();
        // Change one, remove two, add one.
        let mut wav = fs::read(&paths[10]).unwrap();
        wav.extend_from_slice(&[0; 4]);
        fs::write(&paths[10], wav).unwrap();
        fs::remove_file(&paths[20]).unwrap();
        fs::remove_file(&paths[550]).unwrap();
        write_wav(&dir.path().join("new.wav"));

        let s = scan(&mut lib, dir.path());
        assert_eq!(
            (s.added, s.updated, s.removed, s.errors, s.unchanged),
            (1, 1, 2, 3, n as u32 - 5)
        );
        assert_eq!(lib.track_count().unwrap(), n as u64 - 1);
        let states = lib.file_states(1).unwrap();
        assert!(states.contains_key(&paths[3]));
        assert!(states.contains_key(&paths[600]));
        assert!(!states.contains_key(&paths[20]));
    }

    #[test]
    fn test_is_audio_path_ignores_case_only() {
        assert!(is_audio_path(Path::new("a/b.FLAC")));
        assert!(is_audio_path(Path::new("a/b.Aiff")));
        assert!(!is_audio_path(Path::new("a/b.flac.txt")));
        assert!(!is_audio_path(Path::new("a/flac")));
        assert!(!is_audio_path(Path::new("a/b.fla")));
    }
}
