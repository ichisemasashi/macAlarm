//! 設定と、その保存（SPEC 5）。

use crate::device::DeviceChoice;
use crate::volume;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// 音声ファイルの参照。
///
/// 本番では、移動や改名に追従できる参照（bookmark data）を持つ（SPEC 5.2）。
/// ここでは、解決したあとのパスだけを持つ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioFile {
    pub path: PathBuf,
}

impl AudioFile {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        AudioFile { path: path.into() }
    }

    /// 通知やメニューに出すファイル名。
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.to_string_lossy().into_owned())
    }
}

/// 保存する設定。稼働状態は保存しない（SPEC 5.2）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// 間隔 `t`（秒）。未設定は `None`。
    pub interval_secs: Option<u64>,
    /// 音声 `a`。未設定は `None`。
    pub audio: Option<AudioFile>,
    pub device: DeviceChoice,
    /// 音量（0〜100）。
    pub volume: u8,
    pub launch_at_login: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            interval_secs: None,
            audio: None,
            device: DeviceChoice::System,
            volume: volume::DEFAULT_PERCENT,
            launch_at_login: false,
        }
    }
}

/// 設定の保存先。
pub trait SettingsStore: Send {
    fn load(&self) -> Settings;
    fn save(&mut self, settings: &Settings);
}

/// メモリ上の保存先。複製したものは、内容を共有する。
#[derive(Clone, Default)]
pub struct MemorySettingsStore {
    inner: Arc<Mutex<Option<Settings>>>,
    saves: Arc<Mutex<usize>>,
}

impl MemorySettingsStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(settings: Settings) -> Self {
        MemorySettingsStore {
            inner: Arc::new(Mutex::new(Some(settings))),
            saves: Arc::default(),
        }
    }

    /// これまでに保存した回数。
    pub fn save_count(&self) -> usize {
        *self.saves.lock().unwrap()
    }
}

impl SettingsStore for MemorySettingsStore {
    fn load(&self) -> Settings {
        self.inner.lock().unwrap().clone().unwrap_or_default()
    }

    fn save(&mut self, settings: &Settings) {
        *self.inner.lock().unwrap() = Some(settings.clone());
        *self.saves.lock().unwrap() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ut_5_01_defaults() {
        let s = MemorySettingsStore::new().load();
        assert_eq!(s.interval_secs, None);
        assert_eq!(s.audio, None);
        assert_eq!(s.device, DeviceChoice::System);
        assert_eq!(s.volume, 100);
        assert!(!s.launch_at_login);
    }

    #[test]
    fn ut_5_02_save_and_load_round_trip() {
        let mut store = MemorySettingsStore::new();
        let changed = Settings {
            interval_secs: Some(90),
            audio: Some(AudioFile::new("/tmp/a.wav")),
            device: DeviceChoice::Named("USB DAC".into()),
            volume: 42,
            launch_at_login: true,
        };
        store.save(&changed);
        assert_eq!(store.load(), changed);
    }

    #[test]
    fn file_name_handles_japanese_and_spaces() {
        let a = AudioFile::new("/tmp/日本語 ファイル名.wav");
        assert_eq!(a.file_name(), "日本語 ファイル名.wav");
    }
}
