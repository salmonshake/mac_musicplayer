# Maplay

[日本語](README.ja.md)

A lightweight, native music player for macOS, written in Rust.

Maplay plays the files you already have — no importing, no copying. Point it at
your music folders and it keeps a fast, searchable library in sync. Audio goes
straight to Core Audio, with gapless playback and an optional bit-perfect mode.

Maplay is an independent personal project, used every day on Apple Silicon Macs
and tested on one machine. It is not affiliated with or endorsed by Apple.

![Maplay showing all tracks in dark mode, with one track playing](docs/screenshots/tracks-dark.png)

<sub>Screenshots use a demo library of fictional artists with generated cover art.</sub>

## Features

- FLAC, ALAC, MP3, AAC (including HE-AAC), WAV, AIFF and Ogg Vorbis
- Gapless playback, including AAC/MP3 encoder delay and padding
- Bit-perfect mode: the output device's sample rate follows each track and the
  software volume is bypassed, with optional exclusive access (hog mode). Not
  offered on Bluetooth or AirPlay outputs, where it cannot work
- Output device selection, with a fallback to the default output when a device
  is unplugged
- A library built from the folders you choose: files are never copied or moved,
  changes are picked up automatically (FSEvents) and rescans are incremental
- Browse by album, artist, genre or all tracks, with instant search; lists are
  virtualized, so tens of thousands of tracks stay smooth
- Playlists stored as plain `.m3u8` files, a queue ("Up Next"), shuffle and repeat
- Album artwork from the tags or a `cover.jpg` / `folder.png`, cached as thumbnails
- Media keys and Now Playing
- Light, dark or system theme; Japanese and other CJK text display correctly

## Privacy

- Maplay never uses the network.
- It only reads your music files: it never writes tags or changes your files.
- What it keeps stays on your Mac, in `~/Library/Application Support/Maplay/`:

  | Path | Contents |
  |---|---|
  | `library.db` | The library cache (SQLite). Safe to delete: it is rebuilt by rescanning |
  | `playlists/*.m3u8` | Your playlists |
  | `settings.txt` | Theme, bit-perfect mode, exclusive access and output device |
  | `artwork/` | The thumbnail cache. Safe to delete |

## Requirements

- macOS 14 or later on Apple Silicon (arm64)
- Rust 1.100.1 (edition 2024), pinned in `rust-toolchain.toml`; rustup installs it
- The Xcode Command Line Tools (for the linker and `codesign`)

## Build and install

```sh
git clone https://github.com/salmonshake/mac_musicplayer.git
cd mac_musicplayer

# 1. Build Maplay.app (target/dist/Maplay.app)
scripts/bundle.sh

# 2. Install it into /Applications
scripts/install.sh
```

Then open Maplay and choose **Add folder…** in the sidebar. Double-click a track
to play it.

The app is signed ad hoc with the hardened runtime, which is enough for a build
made on your own Mac. Giving it to other people would need a Developer ID
signature and notarization.

To update, quit Maplay, pull and run the two steps again. To remove Maplay:

```sh
scripts/install.sh --remove
```

Your library, playlists and settings stay in
`~/Library/Application Support/Maplay/` until you delete that folder.

### Using Maplay

![An album page in light mode](docs/screenshots/album-light.png)

| Key | Action |
|---|---|
| Space | Play / pause |
| ⌘→ / ⌘← | Next / previous track |
| ⌘F | Search (Esc clears it) |
| Media keys | Play / pause, next, previous |

Right-click a track to add it to a playlist. The ⚙ menu in the toolbar holds
bit-perfect mode, exclusive access and the output device; the button beside it
cycles the theme.

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --release -p maplay-app
```

| Crate | What it does |
|---|---|
| `core` (`maplay-core`) | Core Audio output and devices (the only `unsafe` code, behind safe wrappers), decoding, the playback engine, library scanning and queries, playlists, artwork and settings |
| `app` (`maplay-app`, binary `maplay`) | the egui / eframe user interface |

Audio is decoded with AudioToolbox (`ExtAudioFile`), except Ogg Vorbis, which
uses [symphonia](https://github.com/pdeljanov/Symphonia). A decode thread feeds
a lock-free ring buffer ([rtrb](https://github.com/mgeier/rtrb)) that the Core
Audio render callback drains; nothing in that callback locks, allocates or does
I/O. The library is a SQLite cache of tags read with
[lofty](https://github.com/Serial-ATA/lofty-rs).

Tests that need audio files skip themselves when `testdata/` is missing. To
generate it (needs `sox`, `lame` and macOS `afconvert`):

```sh
brew install sox lame
scripts/gen-test-audio.sh
```

Some tests open the real output device, always muted. The bit-perfect test
briefly switches the default device's sample rate and puts it back. They skip
when there is no output device.

With `MAPLAY_SCREENSHOT=<file.png>` set, the app renders one frame to that file
and exits. `MAPLAY_THEME=light|dark`, `MAPLAY_NAV=albums|artists|genres|album`,
`MAPLAY_PLAY=<row>` (plays muted), `MAPLAY_SELECT=<row>`, `MAPLAY_WINDOW=1440x900`
and `MAPLAY_VOLUME=<0-100>` (keep the default 0 unless the library is silent)
set up the state to capture. It needs an unlocked screen.

The design and ground rules are in [docs/spec.md](docs/spec.md) (Japanese); the
interface follows the mockup in [docs/gui-mockup.webp](docs/gui-mockup.webp).

Not planned: CUE sheets, network shares, DSD / APE / WMA, tag editing, EQ,
crossfade, ReplayGain, lyrics and scrobbling. Opus may come later.

## Acknowledgements

Maplay is built on the work of many open-source projects. Thanks in particular
to the authors of [egui](https://github.com/emilk/egui),
[objc2](https://github.com/madsmtm/objc2), [symphonia](https://github.com/pdeljanov/Symphonia),
[lofty](https://github.com/Serial-ATA/lofty-rs), [rusqlite](https://github.com/rusqlite/rusqlite)
and [SQLite](https://sqlite.org/), [rtrb](https://github.com/mgeier/rtrb),
[notify](https://github.com/notify-rs/notify), [souvlaki](https://github.com/Sinono3/souvlaki)
and [image](https://github.com/image-rs/image).

## Contributing and security

Issues and pull requests are welcome. Please report security problems
privately, as described in [SECURITY.md](SECURITY.md). Changes are listed in
[CHANGELOG.md](CHANGELOG.md).

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. Unless you explicitly state otherwise, any contribution
intentionally submitted for inclusion in this project, as defined in the
Apache-2.0 license, shall be dual licensed as above, without any additional
terms or conditions.
