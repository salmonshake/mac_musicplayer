# Security policy

Maplay reads the music folders you point it at and plays them. Security reports
are very welcome.

## Reporting a vulnerability

Please **do not open a public issue**. Report it privately through GitHub: on
this repository's **Security** tab, choose **Report a vulnerability**
([direct link](https://github.com/salmonshake/mac_musicplayer/security/advisories/new)).

Include what you found, how to reproduce it, and the version (shown in
`Maplay.app/Contents/Info.plist`, or the git tag/commit you built). You will get
an answer as soon as possible; this is a personal project, so please allow a few
days.

## Supported versions

Only the latest release (and `main`) gets fixes.

## What Maplay does to protect you

- It never uses the network.
- It only reads your music files: it never writes tags or changes the files.
- A playlist file can only refer to tracks that are already in your library;
  other paths in it are ignored.
- Its data (library cache, playlists, settings and artwork thumbnails) stays in
  `~/Library/Application Support/Maplay/`.
- Files in your music folders are treated as untrusted: a track whose header
  claims a format no real track has (sample rate outside 8–768 kHz, more than
  32 channels) is skipped, cover pictures are decoded with limits (8192 px a
  side, 256 MiB) and folder images over 64 MiB are ignored.
- The app is built with the hardened runtime.
