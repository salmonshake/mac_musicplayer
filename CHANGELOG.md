# Changelog

## 0.2.0 — 2026-12-17

- Faster with large libraries: the full track list of 30,000 tracks loads in
  about 13 ms instead of 32 ms, albums in 3.5 ms instead of 7 ms, and the first
  scan reads tags on up to four threads (about 2.3 times faster). The library
  database is migrated once, in place, to new indexes (schema version 2); an
  older Maplay can still open it.
- Uses less power when idle: the playback engine, the folder watcher and the
  window no longer wake up while nothing happens (the engine woke 200 times a
  second, the window twice a second).
- The Up Next panel scrolls, and builds only the rows on screen.
- Dependencies updated: eframe / egui_extras 0.38, rusqlite 0.44 (bundled
  SQLite security fix), lofty 0.26, notify 9, walkdir 3, rfd 0.18,
  souvlaki 0.9, rtrb 0.4.1 and url 2.5.9; `cargo audit` reports no
  vulnerabilities.
- Hardening: tracks with impossible stream formats are skipped, cover
  pictures are decoded with size and memory limits, the audio device's stream
  configuration is read within the bytes the driver returned, and a device
  UID can no longer add lines to settings.txt.
- Hardening, continued: tag values are kept to 1,024 characters on one line
  (the album header no longer wraps a huge name over the track list); a
  crash inside a decoder, the tag reader or the artwork loader now costs
  only that file instead of stopping playback, the scan (which stayed on
  "Scanning…") or the artwork; Core Audio is never offered more bytes than
  were allocated, and a channel count from a file can no longer overflow
  the frame size.

## 0.1.0 — 2026-12-15

First tagged version.

- Music player for macOS on Apple Silicon: FLAC, ALAC, MP3, AAC (including
  HE-AAC), WAV, AIFF and Ogg Vorbis; gapless playback with AAC/MP3 encoder
  delay and padding removed; seek, queue, shuffle and repeat.
- Bit-perfect mode: the output device's sample rate follows each track and the
  software volume is bypassed; optional exclusive access (hog mode); the
  device's rate is put back when the mode is turned off. Not offered on
  Bluetooth or AirPlay outputs.
- Output device selection, with a fallback to the default output when a device
  is unplugged.
- A library built from chosen folders: incremental scans, FSEvents watching and
  a SQLite cache that can be deleted and rebuilt; browse by album, artist,
  genre or all tracks, with search; virtualized lists.
- Playlists as `.m3u8` files, independent of the library database.
- Album artwork from the tags or a folder image, with a thumbnail cache.
- Media keys and Now Playing; light, dark or system theme; English UI with
  Japanese and other CJK text.
- `scripts/bundle.sh` builds `Maplay.app` (ad hoc signature, hardened runtime)
  and `scripts/install.sh` installs it into `/Applications`.
- Called MacMusicPlay during development: on its first start Maplay moves
  `~/Library/Application Support/MacMusicPlay` to `…/Maplay`.
