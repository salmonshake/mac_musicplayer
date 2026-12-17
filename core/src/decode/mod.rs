use crate::coreaudio::error::CoreAudioError;
pub use crate::coreaudio::ext_audio_file::StreamInfo;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

pub mod ext;
pub mod vorbis;

/// 音声ファイルをデコードするためのトレイト
pub trait Decoder: Send {
    /// ファイルのストリーム情報（サンプルレート、チャンネル数）を返す
    fn info(&self) -> StreamInfo;
    /// f32 インターリーブ形式で、最大 buf.len()/channels フレームを読み込む。
    /// 戻り値は読み込んだフレーム数。0 は EOF を示す。
    fn read(&mut self, buf: &mut [f32]) -> Result<usize, DecodeError>;
    /// 指定されたフレーム位置にシークする。
    /// 範囲外のフレームが指定された場合は末尾にクリンプする。
    fn seek(&mut self, frame: u64) -> Result<(), DecodeError>;
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error(transparent)]
    CoreAudio(#[from] CoreAudioError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("decode: {0}")]
    Codec(String),
    #[error("no audio track")]
    NoAudioTrack,
    #[error("unsupported: {0}")]
    Unsupported(String),
}

/// Sample rates a track may have (Hz). Real music is 8–768 kHz; a header
/// outside this range is broken or crafted.
const RATES: std::ops::RangeInclusive<f64> = 8_000.0..=768_000.0;
/// Most channels a track may have (7.1.4 is 12).
const MAX_CHANNELS: u32 = 32;

/// 拡張子（小文字化）に基づいて適切なデコーダを返す
///
/// The stream format comes from the file and sizes the engine's ring buffer
/// (rate × channels) and the device rate in bit-perfect mode, so formats no
/// real track has are refused here. AudioToolbox itself opens, for example,
/// a WAV header claiming 1024 channels at 1 MHz (a 2 GiB ring).
pub fn open(path: &Path) -> Result<Box<dyn Decoder>, DecodeError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();

    let opened = catch_unwind(|| -> Result<Box<dyn Decoder>, DecodeError> {
        Ok(match ext.as_str() {
            "ogg" | "oga" => Box::new(vorbis::VorbisDecoder::open(path)?),
            _ => Box::new(ext::ExtDecoder::open(path)?),
        })
    });
    let dec = opened.unwrap_or_else(|_| Err(panicked("opening")))?;
    check_format(dec.info())?;
    Ok(Box::new(Guarded::new(dec)))
}

/// The error reported when a decoder panics.
fn panicked(during: &str) -> DecodeError {
    DecodeError::Codec(format!("the decoder failed while {during} this file"))
}

/// Keeps a panic in a decoder on the engine thread from ending playback for
/// good: the codecs parse files from the music folders, which may be
/// malformed or crafted, and a bug they hit there becomes an error for that
/// track. After a panic the decoder's state is unknown, so it is not used
/// again; every later call fails.
struct Guarded {
    inner: Box<dyn Decoder>,
    broken: bool,
}

impl Guarded {
    fn new(inner: Box<dyn Decoder>) -> Self {
        Self {
            inner,
            broken: false,
        }
    }

    fn call<T>(
        &mut self,
        during: &str,
        f: impl FnOnce(&mut dyn Decoder) -> Result<T, DecodeError>,
    ) -> Result<T, DecodeError> {
        if self.broken {
            return Err(panicked(during));
        }
        let inner = &mut *self.inner;
        // AssertUnwindSafe: after a panic `inner` is marked broken and never
        // called again, so its possibly half-updated state is not observed.
        match catch_unwind(AssertUnwindSafe(|| f(inner))) {
            Ok(r) => r,
            Err(_) => {
                self.broken = true;
                Err(panicked(during))
            }
        }
    }
}

impl Decoder for Guarded {
    fn info(&self) -> StreamInfo {
        self.inner.info()
    }

    fn read(&mut self, buf: &mut [f32]) -> Result<usize, DecodeError> {
        self.call("reading", |d| d.read(buf))
    }

    fn seek(&mut self, frame: u64) -> Result<(), DecodeError> {
        self.call("seeking in", |d| d.seek(frame))
    }
}

fn check_format(info: StreamInfo) -> Result<(), DecodeError> {
    if RATES.contains(&info.sample_rate) && (1..=MAX_CHANNELS).contains(&info.channels) {
        Ok(())
    } else {
        Err(DecodeError::Unsupported(format!(
            "{} Hz, {} channels",
            info.sample_rate, info.channels
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(sample_rate: f64, channels: u32) -> StreamInfo {
        StreamInfo {
            sample_rate,
            channels,
        }
    }

    #[test]
    fn accepts_real_formats() {
        for (r, c) in [
            (8_000.0, 1),
            (44_100.0, 2),
            (192_000.0, 6),
            (768_000.0, 12),
            (48_000.0, 32),
        ] {
            assert!(check_format(info(r, c)).is_ok(), "{r} Hz {c} ch");
        }
    }

    /// Counts its reads; panics on the first one when `panic` is set.
    struct Fake {
        panic: bool,
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    impl Decoder for Fake {
        fn info(&self) -> StreamInfo {
            info(44_100.0, 2)
        }
        fn read(&mut self, buf: &mut [f32]) -> Result<usize, DecodeError> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.panic {
                panic!("decoder bug (expected in this test)");
            }
            buf.fill(0.5);
            Ok(buf.len() / 2)
        }
        fn seek(&mut self, _frame: u64) -> Result<(), DecodeError> {
            Ok(())
        }
    }

    fn guarded(panic: bool) -> (Guarded, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let reads = std::sync::Arc::default();
        let fake = Fake {
            panic,
            reads: std::sync::Arc::clone(&reads),
        };
        (Guarded::new(Box::new(fake)), reads)
    }

    #[test]
    fn guarded_passes_results_through() {
        let (mut g, reads) = guarded(false);
        let mut buf = [0.0f32; 8];
        assert_eq!(g.read(&mut buf).unwrap(), 4);
        assert_eq!(buf, [0.5; 8]);
        assert!(g.seek(10).is_ok());
        assert_eq!(g.info().channels, 2);
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn guarded_turns_a_panic_into_errors() {
        let (mut g, reads) = guarded(true);
        let mut buf = [0.0f32; 8];
        assert!(matches!(g.read(&mut buf), Err(DecodeError::Codec(_))));
        // Broken from now on: errors without touching the decoder again.
        assert!(g.read(&mut buf).is_err());
        assert!(g.seek(0).is_err());
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(g.info().sample_rate, 44_100.0);
    }

    #[test]
    fn refuses_impossible_formats() {
        for (r, c) in [
            (1.0, 2),
            (1_000_000.0, 2),
            (48_000.0, 0),
            (48_000.0, 33),
            (1_000_000.0, 1024),
            (f64::NAN, 2),
            (f64::INFINITY, 2),
        ] {
            assert!(check_format(info(r, c)).is_err(), "{r} Hz {c} ch");
        }
    }
}
