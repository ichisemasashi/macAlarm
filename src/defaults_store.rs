//! 設定の保存（SPEC 5）。macOS の `UserDefaults` に保存する。
//!
//! 保存の仕組み（保存場所・形式）は、利用者には見せない。音声ファイルは、パスではなく
//! 移動や改名に追従できる参照（bookmark data）として保存する。参照を解決できないときは、
//! 最後に保存したパスを使う。そのパスのファイルがなければ、開始時にエラー（E1）になる。

use crate::device::DeviceChoice;
use crate::settings::{AudioFile, Settings, SettingsStore};
use crate::volume;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2_foundation::{
    NSData, NSString, NSURL, NSURLBookmarkCreationOptions, NSURLBookmarkResolutionOptions,
    NSUserDefaults,
};
use std::path::PathBuf;
use std::ptr;

const KEY_INTERVAL: &str = "intervalSeconds";
const KEY_AUDIO_BOOKMARK: &str = "audioBookmark";
const KEY_AUDIO_PATH: &str = "audioPath";
const KEY_DEVICE: &str = "outputDevice";
const KEY_VOLUME: &str = "volume";
const KEY_LOGIN: &str = "launchAtLogin";

/// `UserDefaults` を使う設定の保存先。
pub struct UserDefaultsStore {
    defaults: Retained<NSUserDefaults>,
}

// SAFETY: `NSUserDefaults` は、複数のスレッドから使えると文書化されている。
unsafe impl Send for UserDefaultsStore {}

fn key(name: &str) -> Retained<NSString> {
    NSString::from_str(name)
}

impl UserDefaultsStore {
    /// アプリの標準の保存先（バンドル ID の領域）。
    pub fn standard() -> Self {
        UserDefaultsStore {
            defaults: NSUserDefaults::standardUserDefaults(),
        }
    }

    /// 名前を付けた保存先（テスト用）。バンドル ID と同じ名前は使えない。
    pub fn with_suite(name: &str) -> Option<Self> {
        let suite = NSString::from_str(name);
        let defaults = NSUserDefaults::initWithSuiteName(NSUserDefaults::alloc(), Some(&suite))?;
        Some(UserDefaultsStore { defaults })
    }

    /// `with_suite` で作った保存先を、消す（テスト用）。
    pub fn remove_suite(name: &str) {
        NSUserDefaults::standardUserDefaults().removePersistentDomainForName(&key(name));
    }

    fn string(&self, name: &str) -> Option<String> {
        self.defaults
            .stringForKey(&key(name))
            .map(|s| s.to_string())
    }

    fn set_string(&self, name: &str, value: Option<&str>) {
        match value {
            Some(v) => {
                let v = NSString::from_str(v);
                // SAFETY: `NSString` は、保存できる型（プロパティリスト）である。
                unsafe { self.defaults.setObject_forKey(Some(&v), &key(name)) };
            }
            None => self.defaults.removeObjectForKey(&key(name)),
        }
    }

    fn data(&self, name: &str) -> Option<Retained<NSData>> {
        self.defaults.dataForKey(&key(name))
    }

    fn resolve_audio(&self) -> Option<AudioFile> {
        if let Some(bookmark) = self.data(KEY_AUDIO_BOOKMARK)
            && let Some(path) = resolve_bookmark(&bookmark)
        {
            return Some(AudioFile::new(path));
        }
        self.string(KEY_AUDIO_PATH).map(AudioFile::new)
    }
}

/// 参照から、現在のパスを求める。ファイルが消えているなど、解決できなければ `None`。
fn resolve_bookmark(data: &NSData) -> Option<PathBuf> {
    let mut stale = Bool::NO;
    // SAFETY: `stale` は有効なポインタで、それ以外の引数は有効な値である。
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            data,
            NSURLBookmarkResolutionOptions::WithoutUI
                | NSURLBookmarkResolutionOptions::WithoutMounting,
            None,
            ptr::from_mut(&mut stale),
        )
    }
    .ok()?;
    url.path().map(|p| PathBuf::from(p.to_string()))
}

fn create_bookmark(path: &str) -> Option<Retained<NSData>> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(
        NSURLBookmarkCreationOptions::empty(),
        None,
        None,
    )
    .ok()
}

impl SettingsStore for UserDefaultsStore {
    fn load(&self) -> Settings {
        let defaults = &self.defaults;
        Settings {
            interval_secs: self.string(KEY_INTERVAL).and_then(|s| s.parse().ok()),
            audio: self.resolve_audio(),
            device: match self.string(KEY_DEVICE) {
                Some(name) if !name.is_empty() => DeviceChoice::Named(name),
                _ => DeviceChoice::System,
            },
            volume: if defaults.objectForKey(&key(KEY_VOLUME)).is_some() {
                volume::clamp_percent(defaults.integerForKey(&key(KEY_VOLUME)) as i64)
            } else {
                volume::DEFAULT_PERCENT
            },
            launch_at_login: defaults.boolForKey(&key(KEY_LOGIN)),
        }
    }

    fn save(&mut self, settings: &Settings) {
        self.set_string(
            KEY_INTERVAL,
            settings.interval_secs.map(|t| t.to_string()).as_deref(),
        );
        match &settings.audio {
            None => {
                self.set_string(KEY_AUDIO_PATH, None);
                self.defaults.removeObjectForKey(&key(KEY_AUDIO_BOOKMARK));
            }
            Some(audio) => {
                let path = audio.path.to_string_lossy().into_owned();
                let unchanged = self.string(KEY_AUDIO_PATH).as_deref() == Some(path.as_str())
                    && self.data(KEY_AUDIO_BOOKMARK).is_some();
                if !unchanged {
                    self.set_string(KEY_AUDIO_PATH, Some(&path));
                    match create_bookmark(&path) {
                        // SAFETY: `NSData` は、保存できる型（プロパティリスト）である。
                        Some(data) => unsafe {
                            self.defaults
                                .setObject_forKey(Some(&data), &key(KEY_AUDIO_BOOKMARK));
                        },
                        None => self.defaults.removeObjectForKey(&key(KEY_AUDIO_BOOKMARK)),
                    }
                }
            }
        }
        match &settings.device {
            DeviceChoice::System => self.set_string(KEY_DEVICE, None),
            DeviceChoice::Named(name) => self.set_string(KEY_DEVICE, Some(name)),
        }
        self.defaults
            .setInteger_forKey(isize::from(settings.volume), &key(KEY_VOLUME));
        self.defaults
            .setBool_forKey(settings.launch_at_login, &key(KEY_LOGIN));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// テストごとに、別の保存先を使い、終わったら消す。
    struct Suite {
        name: String,
        store: UserDefaultsStore,
    }

    impl Suite {
        fn new(test: &str) -> Self {
            let name = format!(
                "com.ichisemasashi.macalarm.test.{}.{}",
                std::process::id(),
                test
            );
            UserDefaultsStore::remove_suite(&name);
            let store = UserDefaultsStore::with_suite(&name).expect("保存先を作れる");
            Suite { name, store }
        }
    }

    impl Drop for Suite {
        fn drop(&mut self) {
            UserDefaultsStore::remove_suite(&self.name);
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("macalarm-defaults-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn empty_store_gives_the_defaults() {
        let s = Suite::new("defaults");
        assert_eq!(s.store.load(), Settings::default());
    }

    /// IT-5-03: テスト専用の保存領域で、保存と読み込みを行う。
    #[test]
    fn it_5_03_round_trip_with_a_real_user_defaults() {
        let mut s = Suite::new("round-trip");
        let dir = temp_dir("round-trip");
        let file = dir.join("日本語 ファイル名.wav");
        fs::write(&file, b"x").unwrap();
        let changed = Settings {
            interval_secs: Some(315_360_000),
            audio: Some(AudioFile::new(file.canonicalize().unwrap())),
            device: DeviceChoice::Named("USB DAC".into()),
            volume: 42,
            launch_at_login: true,
        };
        s.store.save(&changed);
        assert_eq!(s.store.load(), changed);
        // 別の `NSUserDefaults` から読み直しても、同じ値が読める（保存されている）。
        let again = UserDefaultsStore::with_suite(&s.name).unwrap();
        assert_eq!(again.load(), changed);
    }

    #[test]
    fn clearing_values_returns_them_to_unset() {
        let mut s = Suite::new("clear");
        let dir = temp_dir("clear");
        let file = dir.join("a.wav");
        fs::write(&file, b"x").unwrap();
        s.store.save(&Settings {
            interval_secs: Some(5),
            audio: Some(AudioFile::new(&file)),
            device: DeviceChoice::Named("X".into()),
            ..Settings::default()
        });
        s.store.save(&Settings::default());
        assert_eq!(s.store.load(), Settings::default());
    }

    /// IT-5-01: ファイルを改名・移動しても、参照から新しい場所を解決できる。
    #[test]
    fn it_5_01_bookmark_follows_rename_and_move() {
        let mut s = Suite::new("bookmark");
        let dir = temp_dir("bookmark");
        let original = dir.join("before.wav");
        fs::write(&original, b"x").unwrap();
        s.store.save(&Settings {
            audio: Some(AudioFile::new(&original)),
            ..Settings::default()
        });
        let other_dir = dir.join("moved");
        fs::create_dir_all(&other_dir).unwrap();
        let moved = other_dir.join("after.wav");
        fs::rename(&original, &moved).unwrap();
        let loaded = s.store.load().audio.expect("参照を解決できる");
        assert_eq!(
            loaded.path.canonicalize().unwrap(),
            moved.canonicalize().unwrap()
        );
    }

    /// IT-5-02: 参照を作ったあとでファイルを消すと、解決できない。最後に保存したパスが
    /// 残るので、開始時には、見つからないファイルとして扱われる（E1）。
    #[test]
    fn it_5_02_deleted_file_cannot_be_resolved() {
        let mut s = Suite::new("deleted");
        let dir = temp_dir("deleted");
        let file = dir.join("gone.wav");
        fs::write(&file, b"x").unwrap();
        s.store.save(&Settings {
            audio: Some(AudioFile::new(&file)),
            ..Settings::default()
        });
        fs::remove_file(&file).unwrap();
        let data = s
            .store
            .data(KEY_AUDIO_BOOKMARK)
            .expect("参照は保存されている");
        assert_eq!(resolve_bookmark(&data), None, "解決に失敗する");
        let loaded = s.store.load().audio.expect("パスは残る");
        assert_eq!(loaded.path, file);
        assert!(!loaded.path.exists());
    }
}
