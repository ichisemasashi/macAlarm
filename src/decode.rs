//! 音声ファイルのデコード（SPEC 3.4、11）。wav / aiff / mp3 / flac / m4a を、
//! 交互配置（インターリーブ）の `f32` にする。

use crate::audio::PlayError;
use std::fs::File;
use std::path::Path;
use std::time::Duration;
use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::formats::TrackType;
use symphonia::core::formats::probe::Hint;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// デコードした音声。
#[derive(Clone, Debug)]
pub struct Decoded {
    /// チャンネルが交互に並んだ標本。
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: usize,
}

impl Decoded {
    pub fn frames(&self) -> usize {
        self.samples.len().checked_div(self.channels).unwrap_or(0)
    }

    /// 再生時間（デコード結果の標本数から求める）。
    pub fn duration(&self) -> Duration {
        if self.sample_rate == 0 {
            return Duration::ZERO;
        }
        Duration::from_secs_f64(self.frames() as f64 / self.sample_rate as f64)
    }
}

fn decode_err(why: impl std::fmt::Display) -> PlayError {
    PlayError::Decode(why.to_string())
}

/// ファイルを最後までデコードする。
///
/// 見つからなければ `NotFound`（E1）、形式が違う・壊れているなら `Decode`（E2）。
pub fn decode_file(path: &Path) -> Result<Decoded, PlayError> {
    let file = File::open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            PlayError::NotFound
        } else {
            decode_err(e)
        }
    })?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(decode_err)?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| decode_err("音声のトラックがありません"))?;
    let track_id = track.id;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or_else(|| decode_err("音声の情報がありません"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(decode_err)?;

    let mut samples: Vec<f32> = Vec::new();
    let mut buffer: Vec<f32> = Vec::new();
    let mut rate = 0u32;
    let mut channels = 0usize;
    let mut decoded_packets = 0usize;
    let mut failed_packets = 0usize;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(Error::ResetRequired) => break,
            Err(e) => {
                // 途中までデコードできていれば、そこまでを使う。
                if decoded_packets == 0 {
                    return Err(decode_err(e));
                }
                break;
            }
        };
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(audio) => {
                rate = audio.spec().rate();
                channels = audio.spec().channels().count();
                buffer.resize(audio.samples_interleaved(), f32::MID);
                audio.copy_to_slice_interleaved(&mut buffer);
                samples.extend_from_slice(&buffer);
                decoded_packets += 1;
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => failed_packets += 1,
            Err(e) => {
                if decoded_packets == 0 {
                    return Err(decode_err(e));
                }
                break;
            }
        }
    }

    if decoded_packets == 0 || channels == 0 || rate == 0 {
        return Err(decode_err(if failed_packets > 0 {
            "音声のデータが壊れています"
        } else {
            "音声のデータがありません"
        }));
    }
    Ok(Decoded {
        samples,
        sample_rate: rate,
        channels,
    })
}

#[cfg(test)]
pub(crate) mod fixtures {
    use std::path::{Path, PathBuf};

    /// 16 ビット PCM のモノラル WAV（正弦波）を書く。
    pub fn write_tone_wav(path: &Path, secs: f64, rate: u32, hz: f64) {
        let frames = (secs * rate as f64).round() as u32;
        let mut data = Vec::with_capacity(frames as usize * 2);
        for i in 0..frames {
            let v = (i as f64 * hz * 2.0 * std::f64::consts::PI / rate as f64).sin();
            data.extend_from_slice(&((v * 0.5 * i16::MAX as f64) as i16).to_le_bytes());
        }
        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes()); // PCM
        out.extend_from_slice(&1u16.to_le_bytes()); // mono
        out.extend_from_slice(&rate.to_le_bytes());
        out.extend_from_slice(&(rate * 2).to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        std::fs::write(path, out).unwrap();
    }

    pub fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("macalarm-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;

    #[test]
    fn decodes_a_wav_and_measures_its_length() {
        let dir = temp_dir("decode-wav");
        let path = dir.join("tone-1s.wav");
        write_tone_wav(&path, 1.0, 44_100, 440.0);
        let d = decode_file(&path).unwrap();
        assert_eq!(d.sample_rate, 44_100);
        assert_eq!(d.channels, 1);
        assert_eq!(d.frames(), 44_100);
        assert!((d.duration().as_secs_f64() - 1.0).abs() < 0.001);
    }

    #[test]
    fn a_missing_file_is_not_found() {
        let err = decode_file(Path::new("/nonexistent/macalarm.wav")).unwrap_err();
        assert_eq!(err, PlayError::NotFound);
    }

    #[test]
    fn a_text_file_cannot_be_decoded() {
        let dir = temp_dir("decode-text");
        let path = dir.join("fake.mp3");
        std::fs::write(&path, "これは音声ではありません").unwrap();
        assert!(matches!(
            decode_file(&path).unwrap_err(),
            PlayError::Decode(_)
        ));
    }

    #[test]
    fn an_empty_file_cannot_be_decoded() {
        let dir = temp_dir("decode-empty");
        let path = dir.join("empty.wav");
        std::fs::write(&path, b"").unwrap();
        assert!(matches!(
            decode_file(&path).unwrap_err(),
            PlayError::Decode(_)
        ));
    }
}
