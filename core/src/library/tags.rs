//! Read metadata from audio files using lofty.

use lofty::config::ParseOptions;
use lofty::prelude::*;
use lofty::probe::Probe;
use std::path::Path;

use super::error::LibraryError;

/// Metadata extracted from an audio file's tags and properties.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackMeta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub genre: String,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub year: Option<u32>,
    pub duration_ms: u64,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub bitrate_kbps: Option<u32>,
}

impl TrackMeta {
    /// Returns `album_artist` if set, otherwise falls back to `artist`.
    pub fn effective_album_artist(&self) -> &str {
        if !self.album_artist.is_empty() {
            &self.album_artist
        } else {
            &self.artist
        }
    }
}

/// Longest tag value kept, in characters. Real titles and names are far
/// shorter; a crafted file can hold megabytes in a single field, which would
/// then sit in the database and be laid out by the UI on every frame.
const MAX_TAG_CHARS: usize = 1024;

/// A tag value as stored in the library: at most `MAX_TAG_CHARS` characters,
/// with control characters (line breaks, tabs, NUL ...) replaced by spaces so
/// that a value always shows on one line. Other characters are kept as they are.
fn clean_tag(s: &str) -> String {
    s.chars()
        .take(MAX_TAG_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Read metadata from an audio file.
///
/// If the file cannot be parsed, returns `Err(LibraryError::Tag(..))`.
/// A file with no tags is still Ok — `title` is set to the file stem.
pub fn read_meta(path: &Path) -> Result<TrackMeta, LibraryError> {
    // Embedded pictures are skipped: the scan does not use them, and they are
    // often the largest part of the tags. Artwork is read when it is shown.
    let tagged = Probe::open(path)
        .and_then(|p| p.options(ParseOptions::new().read_cover_art(false)).read())
        .map_err(|e| LibraryError::Tag(e.to_string()))?;
    let props = tagged.properties();

    let duration_ms = props.duration().as_millis() as u64;
    let sample_rate = props.sample_rate();
    let bit_depth = props.bit_depth();
    let channels = props.channels();
    let bitrate_kbps = props.audio_bitrate();

    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let mut meta = TrackMeta {
        duration_ms,
        sample_rate,
        bit_depth,
        channels,
        bitrate_kbps,
        ..Default::default()
    };

    if let Some(t) = tag {
        meta.title = t.title().map(|s| clean_tag(&s)).unwrap_or_default();
        meta.artist = t.artist().map(|s| clean_tag(&s)).unwrap_or_default();
        meta.album = t.album().map(|s| clean_tag(&s)).unwrap_or_default();
        meta.genre = t.genre().map(|s| clean_tag(&s)).unwrap_or_default();
        meta.album_artist = t
            .get_string(ItemKey::AlbumArtist)
            .map(clean_tag)
            .unwrap_or_default();
        meta.track_no = t.track();
        meta.disc_no = t.disk();
        meta.year = t.date().map(|d| u32::from(d.year));
    }

    // Fallback: if title is empty, use the file stem (without extension).
    if meta.title.trim().is_empty() {
        meta.title = path
            .file_stem()
            .map(|s| clean_tag(&s.to_string_lossy()))
            .unwrap_or_default();
    }

    Ok(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_tag_keeps_ordinary_text() {
        assert_eq!(clean_tag("Song"), "Song");
        assert_eq!(clean_tag(""), "");
        assert_eq!(clean_tag(" keep spaces "), " keep spaces ");
        assert_eq!(clean_tag("夜明けの街"), "夜明けの街");
    }

    #[test]
    fn clean_tag_replaces_control_characters() {
        assert_eq!(clean_tag("a\nb\tc\0d\re"), "a b c d e");
        assert_eq!(clean_tag("\u{7f}x\u{85}"), " x ");
    }

    #[test]
    fn clean_tag_caps_length_in_characters() {
        let exact = "x".repeat(MAX_TAG_CHARS);
        assert_eq!(clean_tag(&exact), exact);

        let long = "あ".repeat(MAX_TAG_CHARS * 3);
        let cleaned = clean_tag(&long);
        assert_eq!(cleaned.chars().count(), MAX_TAG_CHARS);
        assert!(cleaned.chars().all(|c| c == 'あ'));
    }
}
