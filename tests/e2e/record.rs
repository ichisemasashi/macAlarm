//! BlackHole 2ch からの録音。鳴り始めの時刻を求める。
//!
//! ターミナルに「マイク」の権限が要る。権限がないと、無音しか録れない。

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const BLACKHOLE: &str = "BlackHole 2ch";

/// 録音の区間ごとの、最大の大きさ。
struct Chunk {
    at: Duration,
    peak: f32,
}

pub struct Recorder {
    started: Instant,
    chunks: Arc<Mutex<Vec<Chunk>>>,
    _stream: cpal::Stream,
}

impl Recorder {
    /// 録音を始める。BlackHole がなければ `None`。
    pub fn start() -> Option<Self> {
        let host = cpal::default_host();
        let device = host.input_devices().ok()?.find(|d| {
            d.description()
                .map(|d| d.name() == BLACKHOLE)
                .unwrap_or(false)
        })?;
        let config = device.default_input_config().ok()?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            return None;
        }
        let started = Instant::now();
        let chunks = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&chunks);
        let stream = device
            .build_input_stream(
                config.into(),
                move |data: &[f32], _| {
                    let peak = data.iter().fold(0.0f32, |p, s| p.max(s.abs()));
                    sink.lock().unwrap().push(Chunk {
                        at: started.elapsed(),
                        peak,
                    });
                },
                |e: cpal::Error| eprintln!("録音のエラー: {e}"),
                None,
            )
            .ok()?;
        stream.play().ok()?;
        Some(Recorder {
            started,
            chunks,
            _stream: stream,
        })
    }

    pub fn started(&self) -> Instant {
        self.started
    }

    /// 録音の中で最大の大きさ。
    pub fn peak(&self) -> f32 {
        self.chunks
            .lock()
            .unwrap()
            .iter()
            .fold(0.0, |p, c| p.max(c.peak))
    }

    /// 鳴り始めの時刻（録音の開始からの経過）。0.3 秒以上の無音のあとで、音が出た時点。
    pub fn onsets(&self) -> Vec<Duration> {
        const THRESHOLD: f32 = 0.05;
        const QUIET: Duration = Duration::from_millis(300);
        let chunks = self.chunks.lock().unwrap();
        let mut onsets = Vec::new();
        let mut last_loud: Option<Duration> = None;
        for c in chunks.iter() {
            if c.peak >= THRESHOLD {
                if last_loud.is_none_or(|t| c.at.saturating_sub(t) >= QUIET) {
                    onsets.push(c.at);
                }
                last_loud = Some(c.at);
            }
        }
        onsets
    }
}
