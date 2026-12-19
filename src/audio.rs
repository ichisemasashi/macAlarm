//! 音声の再生（SPEC 3、6）。実際の再生は後で実装し、ここでは差し替え口と偽の再生器を定める。

use crate::clock::ElapsedClock;
use crate::device::DeviceChoice;
use crate::settings::AudioFile;
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 再生や読み込みの失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlayError {
    /// ファイルが見つからない（E1）。
    NotFound,
    /// デコードできない（E2）。
    Decode(String),
    /// 再生できるデバイスがない（E4）。
    NoDevice,
    /// その他の失敗（E5）。
    Other(String),
}

impl fmt::Display for PlayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlayError::NotFound => f.write_str("ファイルが見つかりません"),
            PlayError::Decode(why) => write!(f, "デコードできません: {why}"),
            PlayError::NoDevice => f.write_str("出力デバイスがありません"),
            PlayError::Other(why) => write!(f, "再生に失敗しました: {why}"),
        }
    }
}

impl std::error::Error for PlayError {}

/// 音声の再生器。
pub trait Player: Send {
    /// 再生時間を求める（デコード結果から。小数を含む）。
    fn probe(&mut self, file: &AudioFile) -> Result<Duration, PlayError>;
    /// 再生を始める。終わるのを待たずに戻る。
    fn play(
        &mut self,
        file: &AudioFile,
        device: &DeviceChoice,
        volume_percent: u8,
    ) -> Result<(), PlayError>;
    fn is_playing(&self) -> bool;
    /// 再生中なら止める。
    fn stop(&mut self);
    /// 再生中の音にも、すぐ反映する。
    fn set_volume(&mut self, volume_percent: u8);
}

/// 偽の再生器が記録する、再生の 1 回分。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayRecord {
    pub file: AudioFile,
    pub device: DeviceChoice,
    pub volume_percent: u8,
    /// 再生を始めた時点の、経過時間の時計の値。
    pub at: Duration,
}

struct FakePlayerState {
    files: HashMap<PathBuf, Result<Duration, PlayError>>,
    plays: Vec<PlayRecord>,
    playing_until: Option<Duration>,
    /// 再生が終わらないままにする。
    hold: bool,
    stops: usize,
    volume: u8,
    volume_changes: Vec<u8>,
    fail_next: Option<PlayError>,
}

/// 再生した記録だけを残す偽の再生器。複製したものは、状態を共有する。
///
/// 再生は、登録した再生時間が経過した時点で終わる（`hold` を指定すると終わらない）。
#[derive(Clone)]
pub struct FakePlayer {
    clock: Arc<dyn ElapsedClock + Sync>,
    state: Arc<Mutex<FakePlayerState>>,
}

impl FakePlayer {
    pub fn new(clock: impl ElapsedClock + Sync + 'static) -> Self {
        FakePlayer {
            clock: Arc::new(clock),
            state: Arc::new(Mutex::new(FakePlayerState {
                files: HashMap::new(),
                plays: Vec::new(),
                playing_until: None,
                hold: false,
                stops: 0,
                volume: 100,
                volume_changes: Vec::new(),
                fail_next: None,
            })),
        }
    }

    /// ファイルと再生時間を登録する。登録がないファイルは「見つからない」になる。
    pub fn add_file(&self, path: &str, duration: Duration) {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(PathBuf::from(path), Ok(duration));
    }

    /// 読み込めないファイルとして登録する。
    pub fn add_broken_file(&self, path: &str, why: &str) {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(PathBuf::from(path), Err(PlayError::Decode(why.to_string())));
    }

    pub fn remove_file(&self, path: &str) {
        self.state
            .lock()
            .unwrap()
            .files
            .remove(&PathBuf::from(path));
    }

    /// 次の再生を、指定した失敗にする。
    pub fn fail_next_play(&self, error: PlayError) {
        self.state.lock().unwrap().fail_next = Some(error);
    }

    /// 再生が終わらないままにする（再生の重なりの再現用）。
    pub fn set_hold(&self, hold: bool) {
        self.state.lock().unwrap().hold = hold;
    }

    pub fn plays(&self) -> Vec<PlayRecord> {
        self.state.lock().unwrap().plays.clone()
    }

    pub fn stop_count(&self) -> usize {
        self.state.lock().unwrap().stops
    }

    pub fn current_volume(&self) -> u8 {
        self.state.lock().unwrap().volume
    }

    pub fn volume_changes(&self) -> Vec<u8> {
        self.state.lock().unwrap().volume_changes.clone()
    }
}

impl Player for FakePlayer {
    fn probe(&mut self, file: &AudioFile) -> Result<Duration, PlayError> {
        self.state
            .lock()
            .unwrap()
            .files
            .get(&file.path)
            .cloned()
            .unwrap_or(Err(PlayError::NotFound))
    }

    fn play(
        &mut self,
        file: &AudioFile,
        device: &DeviceChoice,
        volume_percent: u8,
    ) -> Result<(), PlayError> {
        let now = self.clock.now();
        let mut s = self.state.lock().unwrap();
        if let Some(error) = s.fail_next.take() {
            return Err(error);
        }
        let duration = match s.files.get(&file.path).cloned() {
            Some(Ok(d)) => d,
            Some(Err(e)) => return Err(e),
            None => return Err(PlayError::NotFound),
        };
        s.plays.push(PlayRecord {
            file: file.clone(),
            device: device.clone(),
            volume_percent,
            at: now,
        });
        s.volume = volume_percent;
        s.playing_until = Some(now + duration);
        Ok(())
    }

    fn is_playing(&self) -> bool {
        let now = self.clock.now();
        let s = self.state.lock().unwrap();
        s.hold && s.playing_until.is_some() || s.playing_until.is_some_and(|until| now < until)
    }

    fn stop(&mut self) {
        let mut s = self.state.lock().unwrap();
        s.stops += 1;
        s.playing_until = None;
    }

    fn set_volume(&mut self, volume_percent: u8) {
        let mut s = self.state.lock().unwrap();
        s.volume = volume_percent;
        s.volume_changes.push(volume_percent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeElapsedClock;

    fn setup() -> (FakeElapsedClock, FakePlayer, AudioFile) {
        let clock = FakeElapsedClock::new();
        let player = FakePlayer::new(clock.clone());
        player.add_file("/a.wav", Duration::from_secs(2));
        (clock, player, AudioFile::new("/a.wav"))
    }

    #[test]
    fn playing_ends_after_the_duration() {
        let (clock, mut player, file) = setup();
        player.play(&file, &DeviceChoice::System, 100).unwrap();
        assert!(player.is_playing());
        clock.advance(Duration::from_millis(1999));
        assert!(player.is_playing());
        clock.advance(Duration::from_millis(1));
        assert!(!player.is_playing());
    }

    #[test]
    fn hold_keeps_playing_until_stopped() {
        let (clock, mut player, file) = setup();
        player.set_hold(true);
        player.play(&file, &DeviceChoice::System, 100).unwrap();
        clock.advance_secs(3600);
        assert!(player.is_playing());
        player.stop();
        assert!(!player.is_playing());
    }

    #[test]
    fn unknown_files_are_not_found_and_broken_files_fail_to_decode() {
        let (_, mut player, _) = setup();
        player.add_broken_file("/broken.mp3", "壊れている");
        assert_eq!(
            player.probe(&AudioFile::new("/nope.wav")),
            Err(PlayError::NotFound)
        );
        assert!(matches!(
            player.probe(&AudioFile::new("/broken.mp3")),
            Err(PlayError::Decode(_))
        ));
    }

    #[test]
    fn ut_6_04_volume_changes_reach_the_player() {
        let (_, mut player, file) = setup();
        player.play(&file, &DeviceChoice::System, 100).unwrap();
        player.set_volume(30);
        assert_eq!(player.current_volume(), 30);
    }
}
