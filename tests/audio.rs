//! 実際のデコーダーと出力を使うテスト（TEST_SPEC IT-3-01〜IT-3-04、IT-4-01）。
//!
//! 実際の再生（IT-3-04）は、音を出さないよう、仮想デバイス「BlackHole 2ch」へ出す。
//! 見つからなければ、そのテストは飛ばす（TEST_SPEC 9 章の準備）。

use macalarm::audio::{PlayError, Player};
use macalarm::audio_out::{CpalDevices, CpalPlayer};
use macalarm::device::{DeviceChoice, DeviceList};
use macalarm::settings::AudioFile;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn fixture(name: &str) -> AudioFile {
    AudioFile::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

#[test]
fn it_3_01_duration_of_every_format() {
    let mut player = CpalPlayer::new();
    // PCM 形式は、誤差 1 ミリ秒以内。
    for (name, expected) in [
        ("tone-1s.wav", 1.0),
        ("tone-1s.aiff", 1.0),
        ("tone-1s.flac", 1.0),
        ("tone-2.5s.wav", 2.5),
        ("tone-long.wav", 10.0),
    ] {
        let got = secs(player.probe(&fixture(name)).unwrap());
        assert!((got - expected).abs() < 0.001, "{name}: {got}");
    }
    // 圧縮形式は、`afinfo` の値との差が 50 ミリ秒以内（afinfo の値: mp3 1.044875、ALAC 1.0）。
    for (name, expected) in [("tone-1s.mp3", 1.044875), ("tone-1s-alac.m4a", 1.0)] {
        let got = secs(player.probe(&fixture(name)).unwrap());
        assert!((got - expected).abs() < 0.05, "{name}: {got}");
    }
    // AAC は、エンコーダーが先頭に入れる無音（priming、2112 標本）の情報を `symphonia` が
    // 読まないため、`afinfo`（1.0 秒）より最大で 2 フレーム分（約 70 ミリ秒）長くなる。
    let aac = secs(player.probe(&fixture("tone-1s-aac.m4a")).unwrap());
    assert!((1.0..1.1).contains(&aac), "AAC: {aac}");
}

#[test]
fn it_3_02_unreadable_files_are_rejected() {
    let mut player = CpalPlayer::new();
    for name in ["broken.mp3", "not-audio.wav", "unsupported.ogg"] {
        let result = player.probe(&fixture(name));
        assert!(
            matches!(result, Err(PlayError::Decode(_))),
            "{name}: {result:?}"
        );
    }
    assert_eq!(player.probe(&fixture("none.wav")), Err(PlayError::NotFound));
}

#[test]
fn it_3_03_japanese_file_name() {
    let mut player = CpalPlayer::new();
    let d = player.probe(&fixture("日本語 ファイル名.wav")).unwrap();
    assert!((secs(d) - 1.0).abs() < 0.001);
}

#[test]
fn it_4_01_real_device_list() {
    let devices = CpalDevices.list();
    assert!(!devices.is_empty(), "出力デバイスが 1 つもありません");
    println!("出力デバイス: {devices:?}");
}

#[test]
fn it_3_04_real_playback_of_every_format() {
    let target = "BlackHole 2ch";
    if !CpalDevices.list().iter().any(|d| d == target) {
        eprintln!("{target} がないため、飛ばします");
        return;
    }
    let device = DeviceChoice::Named(target.to_string());
    let mut player = CpalPlayer::new();
    for name in [
        "tone-1s.wav",
        "tone-1s.aiff",
        "tone-1s.flac",
        "tone-1s.mp3",
        "tone-1s-aac.m4a",
        "tone-1s-alac.m4a",
    ] {
        let file = fixture(name);
        let expected = player.probe(&file).unwrap();
        let started = Instant::now();
        player.play(&file, &device, 100).unwrap();
        assert!(player.is_playing(), "{name}: 再生が始まっていません");
        while player.is_playing() && started.elapsed() < expected + Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let took = started.elapsed();
        assert!(!player.is_playing(), "{name}: 再生が終わりません");
        assert!(
            (took.as_secs_f64() - secs(expected)).abs() < 0.3,
            "{name}: 再生に {took:?} かかりました（長さ {expected:?}）"
        );
    }
}

#[test]
fn stop_ends_playback_immediately() {
    let target = "BlackHole 2ch";
    if !CpalDevices.list().iter().any(|d| d == target) {
        return;
    }
    let mut player = CpalPlayer::new();
    player
        .play(
            &fixture("tone-long.wav"),
            &DeviceChoice::Named(target.to_string()),
            100,
        )
        .unwrap();
    assert!(player.is_playing());
    std::thread::sleep(Duration::from_millis(300));
    player.stop();
    assert!(!player.is_playing());
}

#[test]
fn a_missing_device_is_reported() {
    let mut player = CpalPlayer::new();
    let result = player.play(
        &fixture("tone-1s.wav"),
        &DeviceChoice::Named("存在しないデバイス".to_string()),
        100,
    );
    assert!(matches!(result, Err(PlayError::Other(_))), "{result:?}");
}

/// BlackHole 2ch から録音して、再生した音の最大の大きさ（0〜1）を返す。
/// 録音できなければ（マイクの許可がないなど）、`None`。
fn record_peak_while(play: impl FnOnce()) -> Option<f32> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::{Arc, Mutex};
    let host = cpal::default_host();
    let device = host.input_devices().ok()?.find(|d| {
        d.description()
            .map(|d| d.name() == "BlackHole 2ch")
            .unwrap_or(false)
    })?;
    let config = device.default_input_config().ok()?;
    if config.sample_format() != cpal::SampleFormat::F32 {
        return None;
    }
    let peak = Arc::new(Mutex::new(0.0f32));
    let sink = Arc::clone(&peak);
    let stream = device
        .build_input_stream(
            config.into(),
            move |data: &[f32], _| {
                let mut p = sink.lock().unwrap();
                for s in data {
                    *p = p.max(s.abs());
                }
            },
            |e: cpal::Error| eprintln!("録音のエラー: {e}"),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    std::thread::sleep(Duration::from_millis(300));
    play();
    std::thread::sleep(Duration::from_millis(300));
    drop(stream);
    let result = *peak.lock().unwrap();
    Some(result)
}

/// 実際に音が出ていることと、音量が音の大きさに反映されることを、録音して確かめる（UT-6 の実機版）。
#[test]
fn recorded_level_follows_the_volume() {
    let target = "BlackHole 2ch";
    if !CpalDevices.list().iter().any(|d| d == target) {
        return;
    }
    let device = DeviceChoice::Named(target.to_string());
    let level = |percent: u8| -> Option<f32> {
        let mut player = CpalPlayer::new();
        record_peak_while(|| {
            player
                .play(&fixture("tone-1s.wav"), &device, percent)
                .unwrap();
            std::thread::sleep(Duration::from_millis(1_100));
        })
    };
    let Some(full) = level(100) else {
        eprintln!("録音できないため、飛ばします（マイクの許可を確認してください）");
        return;
    };
    if full < 0.01 {
        eprintln!("録音の音が無音です（マイクの許可がない可能性）: {full}。飛ばします");
        return;
    }
    let half = level(50).unwrap();
    let zero = level(0).unwrap();
    println!("100%: {full}、50%: {half}、0%: {zero}");
    assert!((full - 0.5).abs() < 0.1, "100% の最大値: {full}");
    assert!((half / full - 0.5).abs() < 0.1, "50% の比: {}", half / full);
    assert!(zero < 0.001, "0% は無音: {zero}");
}
