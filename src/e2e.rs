//! E2E 用の切り替え（TEST_SPEC 4.1）。
//!
//! 環境変数を読むのは、`e2e` feature を有効にしたビルドだけである。配布するビルドでは、
//! `Overrides::from_env` は常に空を返し、環境変数を見ない。

use crate::clock::WallClock;
use crate::datetime::{Date, DateTime};
use crate::notify::{Notification, Notifier, NotifyError};
use std::io::Write;
use std::path::PathBuf;

pub const ENV_DEFAULTS_SUITE: &str = "MACALARM_E2E_DEFAULTS_SUITE";
pub const ENV_LOG_DIR: &str = "MACALARM_E2E_LOG_DIR";
pub const ENV_NOTIFY_LOG: &str = "MACALARM_E2E_NOTIFY_LOG";
pub const ENV_TODAY: &str = "MACALARM_E2E_TODAY";
pub const ENV_LOCK_PATH: &str = "MACALARM_E2E_LOCK_PATH";
/// `1` なら、起動したら、保存してある設定でタイマーを開始する（メニューの操作が要らない測定用）。
pub const ENV_AUTOSTART: &str = "MACALARM_E2E_AUTOSTART";

/// 環境変数で指定された、本番とは別の値。指定がない項目は `None`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    pub defaults_suite: Option<String>,
    pub log_dir: Option<PathBuf>,
    pub notify_log: Option<PathBuf>,
    pub today: Option<Date>,
    pub lock_path: Option<PathBuf>,
    pub autostart: bool,
}

impl Overrides {
    #[cfg(feature = "e2e")]
    pub fn from_env() -> Self {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    #[cfg(not(feature = "e2e"))]
    pub fn from_env() -> Self {
        Overrides::default()
    }

    /// 空の値は、指定なしとして扱う。日付が読めなければ、指定なしとして扱い、知らせる。
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Self {
        let get = |name: &str| get(name).filter(|v| !v.is_empty());
        let today = get(ENV_TODAY).and_then(|text| {
            let date = Date::parse(&text);
            if date.is_none() {
                eprintln!("{ENV_TODAY} を読めません（YYYY-MM-DD で指定する）: {text}");
            }
            date
        });
        Overrides {
            defaults_suite: get(ENV_DEFAULTS_SUITE),
            log_dir: get(ENV_LOG_DIR).map(PathBuf::from),
            notify_log: get(ENV_NOTIFY_LOG).map(PathBuf::from),
            today,
            lock_path: get(ENV_LOCK_PATH).map(PathBuf::from),
            autostart: get(ENV_AUTOSTART).is_some_and(|v| v == "1"),
        }
    }
}

/// 日付だけを、指定した「今日」に合わせてずらす時計。時刻はそのまま使う。
pub struct ShiftedWallClock<C: WallClock> {
    inner: C,
    days: i64,
}

impl<C: WallClock> ShiftedWallClock<C> {
    /// 起動した時点の本当の今日と、指定された今日との差で、ずらし続ける。
    pub fn new(inner: C, today: Date) -> Self {
        let days = today.to_days() - inner.now().date.to_days();
        ShiftedWallClock { inner, days }
    }
}

impl<C: WallClock> WallClock for ShiftedWallClock<C> {
    fn now(&self) -> DateTime {
        let now = self.inner.now();
        DateTime {
            date: now.date.add_days(self.days),
            ..now
        }
    }
}

/// 送った通知を、ファイルにも 1 行ずつ書く通知器。
///
/// 書く形式は `識別子<TAB>タイトル<TAB>本文`。タブと改行は、`\t` と `\n` に置き換える。
/// 本物の通知器が使えない（`.app` の外で動かしている）ときは、`inner` を `None` にする。
/// そのときも、記録のために送れるものとして扱う。
pub struct RecordingNotifier {
    inner: Option<Box<dyn Notifier>>,
    path: PathBuf,
}

impl RecordingNotifier {
    pub fn new(inner: Option<Box<dyn Notifier>>, path: PathBuf) -> Self {
        RecordingNotifier { inner, path }
    }
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
}

impl Notifier for RecordingNotifier {
    fn is_authorized(&self) -> bool {
        self.inner.as_ref().is_none_or(|n| n.is_authorized())
    }

    fn send(&mut self, notification: &Notification) -> Result<(), NotifyError> {
        let line = format!(
            "{}\t{}\t{}\n",
            escape(&notification.identifier),
            escape(&notification.title),
            escape(&notification.body)
        );
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            eprintln!("通知の記録を書けません: {e}");
        }
        match &mut self.inner {
            Some(inner) => inner.send(notification),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeWallClock;
    use crate::notify::{FakeNotifier, Kind};
    use std::collections::HashMap;

    fn vars(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| map.get(name).cloned()
    }

    #[test]
    fn reads_every_switch() {
        let o = Overrides::from_vars(vars(&[
            (ENV_DEFAULTS_SUITE, "suite.x"),
            (ENV_LOG_DIR, "/tmp/logs"),
            (ENV_NOTIFY_LOG, "/tmp/n.tsv"),
            (ENV_TODAY, "2030-01-31"),
            (ENV_LOCK_PATH, "/tmp/x.lock"),
            (ENV_AUTOSTART, "1"),
        ]));
        assert!(o.autostart);
        assert_eq!(o.defaults_suite.as_deref(), Some("suite.x"));
        assert_eq!(o.log_dir, Some(PathBuf::from("/tmp/logs")));
        assert_eq!(o.notify_log, Some(PathBuf::from("/tmp/n.tsv")));
        assert_eq!(o.today, Some(Date::new(2030, 1, 31)));
        assert_eq!(o.lock_path, Some(PathBuf::from("/tmp/x.lock")));
    }

    #[test]
    fn empty_or_unreadable_values_mean_unset() {
        let o = Overrides::from_vars(vars(&[(ENV_LOG_DIR, ""), (ENV_TODAY, "2030/01/31")]));
        assert_eq!(o, Overrides::default());
    }

    #[cfg(not(feature = "e2e"))]
    #[test]
    fn release_builds_ignore_the_environment() {
        // SAFETY: このテストの中だけで使う変数で、他のテストは読まない。
        unsafe { std::env::set_var(ENV_LOG_DIR, "/tmp/should-be-ignored") };
        assert_eq!(Overrides::from_env(), Overrides::default());
    }

    #[test]
    fn shifted_clock_moves_only_the_date() {
        let real = DateTime::new(Date::new(2026, 12, 19), 9, 30, 5);
        let clock = ShiftedWallClock::new(FakeWallClock::new(real), Date::new(2027, 1, 19));
        let now = clock.now();
        assert_eq!(now.date, Date::new(2027, 1, 19));
        assert_eq!(now.time_string(), "09:30:05");
    }

    #[test]
    fn recording_notifier_writes_and_forwards() {
        let dir = std::env::temp_dir().join(format!("macalarm-e2e-notify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("notify.tsv");
        let fake = FakeNotifier::new();
        let mut n = RecordingNotifier::new(Some(Box::new(fake.clone())), path.clone());
        n.send(&Notification {
            kind: Kind::E3,
            identifier: "macalarm.e3.x-1".to_string(),
            title: "再生が重なりました".to_string(),
            body: "1行目\n2行目\tタブ".to_string(),
        })
        .unwrap();
        assert_eq!(fake.sent().len(), 1, "本物の通知器にも送る");
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text,
            "macalarm.e3.x-1\t再生が重なりました\t1行目\\n2行目\\tタブ\n"
        );

        fake.set_authorized(false);
        assert!(!n.is_authorized(), "本物の権限に従う");
        let alone = RecordingNotifier::new(None, path);
        assert!(
            alone.is_authorized(),
            "本物がなければ、記録のために送れるものとする"
        );
    }
}
