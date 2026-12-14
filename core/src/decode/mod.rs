use crate::coreaudio::error::CoreAudioError;
pub use crate::coreaudio::ext_audio_file::StreamInfo;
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

    let dec: Box<dyn Decoder> = match ext.as_str() {
        "ogg" | "oga" => Box::new(vorbis::VorbisDecoder::open(path)?),
        _ => Box::new(ext::ExtDecoder::open(path)?),
    };
    check_format(dec.info())?;
    Ok(dec)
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
