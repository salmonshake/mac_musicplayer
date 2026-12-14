//! Folder monitoring with debounce-driven re-scanning (Task 5.6).
//!
//! Spawns a dedicated thread which registers every registered library folder
//! with the OS file-system watcher.  When a change is detected, the folder
//! is re-scanned after a configurable *debounce* period, and the result is
//! streamed through an `mpsc` channel.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

use super::db::Library;
use super::scan::scan_folder;
use super::{LibraryError, ScanEvent};

/// Message to the worker thread: a file-system event, or a request to stop.
enum Msg {
    Fs(notify::Result<notify::Event>),
    Stop,
}

/// Handle to a running library folder watcher.
///
/// Drops the underlying watcher and waits for the processing thread to exit.
pub struct LibraryWatcher {
    /// The OS file-system watcher.  The underscore prefix signals that the
    /// struct holds it only for its side-effect (keeping watches alive).
    _watcher: RecommendedWatcher,
    /// Wakes the worker thread with [`Msg::Stop`] on [`Drop`].
    stop: Sender<Msg>,
    /// Handle to the worker thread, taken by [`Drop`].
    join: Option<JoinHandle<()>>,
}

impl LibraryWatcher {
    /// Start watching all registered library folders.
    ///
    /// 1. Opens the library at *db_path* and collects every registered folder.
    /// 2. Creates a file-system watcher that sends events to an internal channel.
    /// 3. Registers each existing folder for recursive watching (failures are
    ///    silently ignored so that missing / unmounted folders don't prevent
    ///    watching the rest).
    /// 4. Spawns a worker thread that debounces file-system events and
    ///    dispatches [`scan_folder`] calls.
    ///
    /// Returns the watcher and a receiver for [`ScanEvent`]s.
    ///
    /// # Errors
    /// - [`LibraryError::Watch`] if the OS file-system watcher cannot be
    ///   created.
    /// - [`LibraryError::Db`] if the library database cannot be opened
    ///   (the worker thread will emit a [`ScanEvent::Failed`] event instead).
    pub fn start(
        db_path: PathBuf,
        debounce: Duration,
    ) -> Result<(Self, Receiver<ScanEvent>), LibraryError> {
        Self::start_with_notify(db_path, debounce, || {})
    }

    /// Like [`start`](Self::start), and calls `on_event` on the worker thread
    /// right after each [`ScanEvent`] is sent (for example to wake up the UI,
    /// which then need not poll the receiver).
    pub fn start_with_notify(
        db_path: PathBuf,
        debounce: Duration,
        on_event: impl Fn() + Send + 'static,
    ) -> Result<(Self, Receiver<ScanEvent>), LibraryError> {
        // 1. Read registered folders.
        let lib = Library::open(&db_path)?;
        let folders: Vec<PathBuf> = lib
            .folders()
            .map(|f| f.into_iter().map(|(_, p)| p).collect())?;
        drop(lib);

        // 2. Create the OS file-system watcher.
        let (msg_tx, msg_rx) = channel::<Msg>();
        let fs_tx = msg_tx.clone();
        let mut watcher = notify::recommended_watcher(move |res| {
            let _ = fs_tx.send(Msg::Fs(res));
        })
        .map_err(|e| LibraryError::Watch(e.to_string()))?;

        // 3. Register each existing folder for recursive watching.
        //    Keep (registered path, canonical path) pairs: FSEvents reports
        //    canonical paths (`/private/var/...`), but scans must use the
        //    registered path so they match the rows already in the DB.
        let folders: Vec<(PathBuf, PathBuf)> = folders
            .into_iter()
            .map(|f| {
                let canon = fs::canonicalize(&f).unwrap_or_else(|_| f.clone());
                (f, canon)
            })
            .collect();

        for (f, _) in &folders {
            if f.is_dir() {
                let _ = watcher.watch(f, RecursiveMode::Recursive);
            }
        }

        // 4. Spawn the worker thread.
        let (ev_tx, ev_rx) = channel::<ScanEvent>();
        let notify = move |ev: ScanEvent| {
            let _ = ev_tx.send(ev);
            on_event();
        };
        let join = thread::Builder::new()
            .name("maplay-watch".into())
            .spawn(move || worker(db_path, folders, msg_rx, notify, debounce))
            .map_err(|e| LibraryError::Watch(e.to_string()))?;

        Ok((
            Self {
                _watcher: watcher,
                stop: msg_tx,
                join: Some(join),
            },
            ev_rx,
        ))
    }
}

impl Drop for LibraryWatcher {
    fn drop(&mut self) {
        // Wakes the worker even while it waits for events; a scan already
        // running finishes first.
        let _ = self.stop.send(Msg::Stop);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Worker loop that processes file-system events and dispatches scans.
///
/// * `db_path` — path to the library database (re-opened per scan).
/// * `folders` — (registered path, canonical path) of each registered folder.
/// * `rx` — file-system events, and [`Msg::Stop`] from [`Drop`].
/// * `send` — delivers scan progress events.
/// * `debounce` — minimum time between the last event and the scan.
///
/// Sleeps until an event arrives, or until the earliest pending folder is
/// due; it does not wake up while nothing changes.
fn worker(
    db_path: PathBuf,
    folders: Vec<(PathBuf, PathBuf)>,
    rx: Receiver<Msg>,
    send: impl Fn(ScanEvent),
    debounce: Duration,
) {
    // Open the library.  If we cannot open it, report the failure and exit.
    let mut lib = match Library::open(&db_path) {
        Ok(l) => l,
        Err(e) => {
            send(ScanEvent::Failed {
                folder: db_path.clone(),
                error: e.to_string(),
            });
            return;
        }
    };

    // Pending: maps folder → last event time.
    let mut pending: HashMap<PathBuf, Instant> = HashMap::new();

    loop {
        let msg = match debounce_wait(&pending, debounce, Instant::now()) {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match msg {
            Ok(Msg::Fs(Ok(event))) => {
                for p in &event.paths {
                    // Try canonicalising the event path.  On macOS, FSEvents
                    // may return `/private/var/...` instead of `/var/...`.
                    let canon_p = fs::canonicalize(p).unwrap_or_else(|_| p.clone());

                    // Find the first folder that owns this path (either via
                    // the original or canonicalised path).
                    if let Some((f, _)) = folders.iter().find(|(f, canon)| {
                        p.starts_with(f)
                            || p.starts_with(canon)
                            || canon_p.starts_with(f)
                            || canon_p.starts_with(canon)
                    }) {
                        pending.insert(f.clone(), Instant::now());
                    }
                }
            }
            Ok(Msg::Fs(Err(_))) => {
                // Watcher error — ignore and keep going.
            }
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }

        // Check for folders that have been idle long enough to scan.
        let now = Instant::now();
        let ready: Vec<PathBuf> = pending
            .iter()
            .filter(|(_, t)| now.duration_since(**t) >= debounce)
            .map(|(f, _)| f.clone())
            .collect();

        for f in ready {
            pending.remove(&f);

            send(ScanEvent::Started { folder: f.clone() });

            match scan_folder(&mut lib, &f) {
                Ok(stats) => send(ScanEvent::Finished { folder: f, stats }),
                Err(e) => send(ScanEvent::Failed {
                    folder: f,
                    error: e.to_string(),
                }),
            }
        }
    }
}

/// How long until the earliest pending folder is due for a scan (zero if
/// one is overdue), or `None` when nothing is pending.
fn debounce_wait(
    pending: &HashMap<PathBuf, Instant>,
    debounce: Duration,
    now: Instant,
) -> Option<Duration> {
    pending
        .values()
        .map(|t| debounce.saturating_sub(now.saturating_duration_since(*t)))
        .min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_debounce_wait() {
        let now = Instant::now();
        let d = Duration::from_millis(1000);
        let mut pending = HashMap::new();
        assert_eq!(debounce_wait(&pending, d, now), None);
        pending.insert(PathBuf::from("/a"), now - Duration::from_millis(300));
        assert_eq!(
            debounce_wait(&pending, d, now),
            Some(Duration::from_millis(700))
        );
        pending.insert(PathBuf::from("/b"), now - Duration::from_millis(900));
        assert_eq!(
            debounce_wait(&pending, d, now),
            Some(Duration::from_millis(100))
        );
        pending.insert(PathBuf::from("/c"), now - Duration::from_millis(5000));
        assert_eq!(debounce_wait(&pending, d, now), Some(Duration::ZERO));
    }

    #[test]
    fn test_idle_watcher_stops_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("lib.db");
        drop(Library::open(&db).unwrap());
        let (w, _rx) = LibraryWatcher::start(db, Duration::from_millis(50)).unwrap();
        thread::sleep(Duration::from_millis(100));
        let start = Instant::now();
        drop(w);
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
    }
}
