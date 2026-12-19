//! 実際の音声出力（SPEC 3、4、6）。`cpal` で出力し、デコードは `decode` が行う。
//!
//! `cpal` のストリームは、作ったスレッドから動かせない。そのため、専用のスレッドがストリームを
//! 持ち、`CpalPlayer` はそのスレッドに指示を送る（これで `Player` が `Send` になる）。

use crate::audio::{PlayError, Player};
use crate::decode::{Decoded, decode_file};
use crate::device::{DeviceChoice, DeviceList};
use crate::settings::AudioFile;
use crate::volume;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn device_name(device: &Device) -> Option<String> {
    device.description().ok().map(|d| d.name().to_string())
}

/// 出力デバイスの一覧。
pub struct CpalDevices;

impl DeviceList for CpalDevices {
    fn list(&self) -> Vec<String> {
        let host = cpal::default_host();
        let mut names: Vec<String> = match host.output_devices() {
            Ok(devices) => devices.filter_map(|d| device_name(&d)).collect(),
            Err(_) => Vec::new(),
        };
        names.sort();
        names.dedup();
        names
    }
}

/// 再生器とストリームの用のスレッドが共有する値。
struct Shared {
    playing: AtomicBool,
    /// 再生ゲイン（`f32` のビット列）。
    gain: AtomicU32,
}

enum Command {
    Play {
        audio: Arc<Decoded>,
        device: DeviceChoice,
        reply: Sender<Result<(), PlayError>>,
    },
    Stop,
}

pub struct CpalPlayer {
    commands: Mutex<Sender<Command>>,
    shared: Arc<Shared>,
}

impl CpalPlayer {
    pub fn new() -> Self {
        let shared = Arc::new(Shared {
            playing: AtomicBool::new(false),
            gain: AtomicU32::new(volume::gain(100).to_bits()),
        });
        let (tx, rx) = channel::<Command>();
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("macalarm-audio".to_string())
            .spawn(move || {
                let mut stream: Option<Stream> = None;
                loop {
                    match rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(Command::Play {
                            audio,
                            device,
                            reply,
                        }) => {
                            stream = None;
                            thread_shared.playing.store(false, Ordering::SeqCst);
                            match start_stream(&audio, &device, &thread_shared) {
                                Ok(s) => {
                                    stream = Some(s);
                                    let _ = reply.send(Ok(()));
                                }
                                Err(e) => {
                                    let _ = reply.send(Err(e));
                                }
                            }
                        }
                        Ok(Command::Stop) => {
                            stream = None;
                            thread_shared.playing.store(false, Ordering::SeqCst);
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            // 再生が終わったら、ストリームを閉じる。
                            if stream.is_some() && !thread_shared.playing.load(Ordering::SeqCst) {
                                stream = None;
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .expect("音声用のスレッドを作れません");
        CpalPlayer {
            commands: Mutex::new(tx),
            shared,
        }
    }
}

impl Default for CpalPlayer {
    fn default() -> Self {
        Self::new()
    }
}

fn find_device(choice: &DeviceChoice) -> Result<Device, PlayError> {
    let host = cpal::default_host();
    match choice {
        DeviceChoice::System => host.default_output_device().ok_or(PlayError::NoDevice),
        // `output_devices()` は、全デバイスの対応形式を問い合わせるため重い（再生のたびに
        // CPU を使う。TEST_SPEC MT-3-09）。名前だけで絞ってから、出力できるものを選ぶ。
        DeviceChoice::Named(name) => host
            .devices()
            .map_err(|e| PlayError::Other(e.to_string()))?
            .filter(|d| device_name(d).as_deref() == Some(name))
            .find(|d| d.default_output_config().is_ok())
            .ok_or_else(|| PlayError::Other(format!("出力デバイス「{name}」が見つかりません"))),
    }
}

fn start_stream(
    audio: &Arc<Decoded>,
    choice: &DeviceChoice,
    shared: &Arc<Shared>,
) -> Result<Stream, PlayError> {
    let device = find_device(choice)?;
    let supported = device
        .default_output_config()
        .map_err(|e| PlayError::Other(e.to_string()))?;
    if supported.sample_format() != SampleFormat::F32 {
        return Err(PlayError::Other(format!(
            "対応していない出力形式です: {}",
            supported.sample_format()
        )));
    }
    let config: cpal::StreamConfig = supported.into();
    let out_channels = config.channels as usize;
    let out_rate = config.sample_rate as f64;

    let audio = Arc::clone(audio);
    let state = Arc::clone(shared);
    let step = audio.sample_rate as f64 / out_rate;
    let src_channels = audio.channels;
    let total_frames = audio.frames();
    let mut position = 0.0f64;

    shared.playing.store(true, Ordering::SeqCst);
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _| {
                let gain = f32::from_bits(state.gain.load(Ordering::Relaxed));
                for frame in out.chunks_mut(out_channels) {
                    let index = position as usize;
                    if index >= total_frames {
                        frame.fill(0.0);
                        state.playing.store(false, Ordering::SeqCst);
                        continue;
                    }
                    let next = (index + 1).min(total_frames - 1);
                    let frac = (position - index as f64) as f32;
                    let sample = |frame_index: usize, channel: usize| -> f32 {
                        audio.samples[frame_index * src_channels + channel]
                    };
                    let mixed = |channel: usize| -> f32 {
                        let a = sample(index, channel);
                        let b = sample(next, channel);
                        a + (b - a) * frac
                    };
                    if out_channels == 1 {
                        let sum: f32 = (0..src_channels).map(mixed).sum();
                        frame[0] = sum / src_channels as f32 * gain;
                    } else {
                        for (c, slot) in frame.iter_mut().enumerate() {
                            *slot = if src_channels == 1 {
                                mixed(0)
                            } else if c < src_channels {
                                mixed(c)
                            } else {
                                0.0
                            } * gain;
                        }
                    }
                    position += step;
                }
            },
            {
                let state = Arc::clone(shared);
                move |e: cpal::Error| {
                    eprintln!("音声の出力でエラー: {e}");
                    state.playing.store(false, Ordering::SeqCst);
                }
            },
            None,
        )
        .map_err(|e| {
            shared.playing.store(false, Ordering::SeqCst);
            PlayError::Other(e.to_string())
        })?;
    stream.play().map_err(|e| {
        shared.playing.store(false, Ordering::SeqCst);
        PlayError::Other(e.to_string())
    })?;
    Ok(stream)
}

impl Player for CpalPlayer {
    fn probe(&mut self, file: &AudioFile) -> Result<Duration, PlayError> {
        decode_file(&file.path).map(|d| d.duration())
    }

    fn play(
        &mut self,
        file: &AudioFile,
        device: &DeviceChoice,
        volume_percent: u8,
    ) -> Result<(), PlayError> {
        let audio = Arc::new(decode_file(&file.path)?);
        self.set_volume(volume_percent);
        let (reply_tx, reply_rx) = channel();
        self.commands
            .lock()
            .unwrap()
            .send(Command::Play {
                audio,
                device: device.clone(),
                reply: reply_tx,
            })
            .map_err(|_| PlayError::Other("音声用のスレッドが止まっています".to_string()))?;
        reply_rx
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| PlayError::Other("再生の開始に時間がかかりすぎました".to_string()))?
    }

    fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::SeqCst)
    }

    fn stop(&mut self) {
        self.shared.playing.store(false, Ordering::SeqCst);
        let _ = self.commands.lock().unwrap().send(Command::Stop);
    }

    fn set_volume(&mut self, volume_percent: u8) {
        self.shared
            .gain
            .store(volume::gain(volume_percent).to_bits(), Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::fixtures::*;

    #[test]
    fn device_list_can_be_read() {
        // 実機の一覧を読めること（CI のように出力デバイスがなければ、空でよい）。
        let list = CpalDevices.list();
        assert!(list.windows(2).all(|w| w[0] < w[1]), "並べ替えて重複なし");
    }

    #[test]
    fn probe_reports_decoded_duration_and_errors() {
        let dir = temp_dir("audio-probe");
        let path = dir.join("tone-2s.wav");
        write_tone_wav(&path, 2.0, 48_000, 440.0);
        let mut player = CpalPlayer::new();
        let d = player.probe(&AudioFile::new(&path)).unwrap();
        assert!((d.as_secs_f64() - 2.0).abs() < 0.001);
        assert_eq!(
            player.probe(&AudioFile::new(dir.join("none.wav"))),
            Err(PlayError::NotFound)
        );
    }
}
