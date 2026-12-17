//! Background scanner that scans all registered folders in a library.
//!
//! Spawns a dedicated thread which opens its own `Library` connection,
//! iterates every registered folder, runs `scan_folder`, and streams
//! progress through an `mpsc` channel.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread::{self, JoinHandle};

use super::ScanStats;
use super::db::Library;
use super::scan::scan_folder;

/// Event emitted by the background scanner.
#[derive(Debug, Clone)]
pub enum ScanEvent {
    /// Scanning has started for *folder*.
    Started { folder: PathBuf },
    /// Scanning *folder* finished with these statistics.
    Finished { folder: PathBuf, stats: ScanStats },
    /// Scanning *folder* failed with an error message.
    Failed { folder: PathBuf, error: String },
    /// All registered folders have been processed.
    AllDone,
}

/// Handle to a background scan operation.
pub struct ScanHandle {
    /// Receiver for scan events.
    pub events: Receiver<ScanEvent>,
    /// None when no thread could be started (the events say so).
    join: Option<JoinHandle<()>>,
}

impl ScanHandle {
    /// Like [`scan_all_in_background`], and calls `on_event` on the scanning
    /// thread right after each [`ScanEvent`] is sent (for example to wake up
    /// the UI, which then need not poll `events`).
    pub fn start_with_notify(db_path: PathBuf, on_event: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let fail_tx = tx.clone();
        let fail_path = db_path.clone();
        let spawned = thread::Builder::new()
            .name("maplay-scan".into())
            .spawn(move || {
                let send = |ev: ScanEvent| {
                    let _ = tx.send(ev);
                    on_event();
                };
                // The UI shows "Scanning…" until `AllDone`: a panic must
                // still end the scan with one (tag parsing is guarded per
                // file in `scan_folder`; this covers the rest). `send` only
                // borrows, so it is `Copy` and still usable afterwards.
                let finished = catch_unwind(AssertUnwindSafe(|| run(db_path.clone(), send)));
                if finished.is_err() {
                    send(ScanEvent::Failed {
                        folder: db_path,
                        error: "the scan stopped unexpectedly".into(),
                    });
                    send(ScanEvent::AllDone);
                }
            });
        let join = match spawned {
            Ok(j) => Some(j),
            Err(e) => {
                // Report it like a scan that could not open the library.
                let _ = fail_tx.send(ScanEvent::Failed {
                    folder: fail_path,
                    error: format!("could not start the scan: {e}"),
                });
                let _ = fail_tx.send(ScanEvent::AllDone);
                None
            }
        };
        ScanHandle { events: rx, join }
    }

    /// Wait for the background scan to complete.
    pub fn wait(self) {
        if let Some(j) = self.join {
            let _ = j.join();
        }
    }
}

/// Scan all registered folders in the library in the background.
///
/// Opens a dedicated `Library` connection in a separate thread, iterates
/// every registered folder, and streams `ScanEvent`s back through an
/// `mpsc` channel.
///
/// If the database cannot be opened, sends a single `Failed` event
/// (folder = *db_path*) followed by `AllDone`.
pub fn scan_all_in_background(db_path: PathBuf) -> ScanHandle {
    ScanHandle::start_with_notify(db_path, || {})
}

fn run(db_path: PathBuf, send: impl Fn(ScanEvent)) {
    let mut lib = match Library::open(&db_path) {
        Ok(l) => l,
        Err(e) => {
            send(ScanEvent::Failed {
                folder: db_path.clone(),
                error: e.to_string(),
            });
            send(ScanEvent::AllDone);
            return;
        }
    };

    let folders = match lib.folders() {
        Ok(f) => f,
        Err(e) => {
            send(ScanEvent::Failed {
                folder: db_path.clone(),
                error: e.to_string(),
            });
            send(ScanEvent::AllDone);
            return;
        }
    };

    for (_, folder) in folders {
        send(ScanEvent::Started {
            folder: folder.clone(),
        });
        match scan_folder(&mut lib, &folder) {
            Ok(stats) => send(ScanEvent::Finished { folder, stats }),
            Err(e) => send(ScanEvent::Failed {
                folder,
                error: e.to_string(),
            }),
        }
    }

    send(ScanEvent::AllDone);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn test_notify_runs_after_each_event() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("lib.db");
        let lib = Library::open(&db).unwrap();
        lib.add_folder(&dir.path().join("missing")).unwrap();
        drop(lib);

        let calls = Arc::new(AtomicUsize::new(0));
        let c = Arc::clone(&calls);
        let h = ScanHandle::start_with_notify(db, move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        let mut events = 0;
        while let Ok(ev) = h.events.recv() {
            events += 1;
            if matches!(ev, ScanEvent::AllDone) {
                break;
            }
        }
        // The callback runs just after each send; once the thread has ended
        // it has run once per event.
        h.wait();
        assert_eq!(events, 3); // Started, Finished, AllDone
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}
