//! 通知の種類と文面（SPEC 7）。

use crate::datetime::DateTime;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 通知の種類（SPEC 7.2）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// 再生。
    N1,
    /// 出力デバイスの切り替え。
    W1,
    /// 音声ファイルが見つからない。
    E1,
    /// 音声ファイルを読み込めない。
    E2,
    /// 再生の重なり。
    E3,
    /// 出力デバイスなし。
    E4,
    /// その他の再生失敗。
    E5,
    /// 多重起動。
    E6,
}

impl Kind {
    pub fn code(self) -> &'static str {
        match self {
            Kind::N1 => "N1",
            Kind::W1 => "W1",
            Kind::E1 => "E1",
            Kind::E2 => "E2",
            Kind::E3 => "E3",
            Kind::E4 => "E4",
            Kind::E5 => "E5",
            Kind::E6 => "E6",
        }
    }

    pub fn is_error(self) -> bool {
        !matches!(self, Kind::N1 | Kind::W1)
    }
}

/// 通知に埋め込む値を持った、通知の内容。
#[derive(Clone, Debug)]
pub enum Message {
    Playing {
        file_name: String,
        fired_at: DateTime,
        next_at: DateTime,
    },
    DeviceSwitched {
        device_name: String,
    },
    AudioNotFound {
        file_name: String,
    },
    AudioUnreadable {
        file_name: String,
    },
    Overlap {
        interval_secs: u64,
        audio: Duration,
    },
    NoDevice,
    PlaybackFailed,
    AlreadyRunning,
}

impl Message {
    pub fn kind(&self) -> Kind {
        match self {
            Message::Playing { .. } => Kind::N1,
            Message::DeviceSwitched { .. } => Kind::W1,
            Message::AudioNotFound { .. } => Kind::E1,
            Message::AudioUnreadable { .. } => Kind::E2,
            Message::Overlap { .. } => Kind::E3,
            Message::NoDevice => Kind::E4,
            Message::PlaybackFailed => Kind::E5,
            Message::AlreadyRunning => Kind::E6,
        }
    }

    /// タイトル。アプリ名は macOS が表示するため含めない。
    pub fn title(&self) -> String {
        match self {
            Message::Playing { .. } => "再生しています",
            Message::DeviceSwitched { .. } => "出力デバイスを切り替えました",
            Message::AudioNotFound { .. } => "音声ファイルが見つかりません",
            Message::AudioUnreadable { .. } => "音声ファイルを読み込めません",
            Message::Overlap { .. } => "再生が重なりました",
            Message::NoDevice => "出力デバイスがありません",
            Message::PlaybackFailed => "再生に失敗しました",
            Message::AlreadyRunning => "すでに起動しています",
        }
        .to_string()
    }

    pub fn body(&self) -> String {
        match self {
            Message::Playing {
                file_name,
                fired_at,
                next_at,
            } => format!(
                "「{}」（{}）　次回 {}",
                file_name,
                fired_at.time_string(),
                next_at.time_string()
            ),
            Message::DeviceSwitched { device_name } => format!(
                "「{device_name}」が使えなくなったため、システム既定の出力に切り替えました。"
            ),
            Message::AudioNotFound { file_name } => format!(
                "「{file_name}」が見つからないため、タイマーを停止しました。設定画面で音声ファイルを選び直してください。"
            ),
            Message::AudioUnreadable { file_name } => format!(
                "「{file_name}」を読み込めないため、タイマーを停止しました。対応形式（wav / aiff / mp3 / flac / m4a）のファイルか確認してください。"
            ),
            Message::Overlap {
                interval_secs,
                audio,
            } => format!(
                "前の再生が終わる前に次の再生時刻になったため、タイマーを停止しました。間隔を音声の長さより長くしてください（間隔 {} 秒 ／ 音声 {} 秒）。",
                interval_secs,
                format_secs_one_decimal_ceil(*audio)
            ),
            Message::NoDevice => "音声を出力できるデバイスが見つからないため、タイマーを停止しました。出力デバイスを接続してから、もう一度開始してください。".to_string(),
            Message::PlaybackFailed => "音声を再生できなかったため、タイマーを停止しました。詳しくはログを確認してください。".to_string(),
            Message::AlreadyRunning => "macAlarm はすでに起動しているため、新しくは起動しませんでした。メニューバーのアイコンから操作してください。".to_string(),
        }
    }
}

/// 秒を、小数 1 桁（切り上げ）で書く。例: 92.30 秒 → `92.3`、92.34 秒 → `92.4`。
pub fn format_secs_one_decimal_ceil(d: Duration) -> String {
    let tenths = d.as_nanos().div_ceil(100_000_000);
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// 送る通知。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notification {
    pub kind: Kind,
    /// 同じ識別子の通知は、通知センターで置き換えられる（SPEC 7.4）。
    pub identifier: String,
    pub title: String,
    pub body: String,
}

/// 通知の識別子。
///
/// N1 は常に同じ識別子で送り、最新の 1 件だけを残す。それ以外は、`token` を含めて
/// 毎回別の識別子にする。`token` は、起動ごとに変わる値と連番を組み合わせて、
/// 起動し直しても重ならないようにする。
pub fn identifier_for(kind: Kind, token: &str) -> String {
    match kind {
        Kind::N1 => "macalarm.n1".to_string(),
        other => format!("macalarm.{}.{}", other.code().to_lowercase(), token),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyError(pub String);

/// 通知の送り先。
pub trait Notifier: Send {
    /// 通知の権限があるか。
    fn is_authorized(&self) -> bool;
    fn send(&mut self, notification: &Notification) -> Result<(), NotifyError>;
}

/// 送った通知を記録する偽の通知器。複製したものは、記録を共有する。
#[derive(Clone)]
pub struct FakeNotifier {
    inner: Arc<Mutex<FakeNotifierState>>,
}

struct FakeNotifierState {
    sent: Vec<Notification>,
    authorized: bool,
    fail: bool,
}

impl FakeNotifier {
    pub fn new() -> Self {
        FakeNotifier {
            inner: Arc::new(Mutex::new(FakeNotifierState {
                sent: Vec::new(),
                authorized: true,
                fail: false,
            })),
        }
    }

    pub fn sent(&self) -> Vec<Notification> {
        self.inner.lock().unwrap().sent.clone()
    }

    pub fn sent_kinds(&self) -> Vec<Kind> {
        self.sent().iter().map(|n| n.kind).collect()
    }

    pub fn set_authorized(&self, authorized: bool) {
        self.inner.lock().unwrap().authorized = authorized;
    }

    /// 「送信失敗」にする。
    pub fn set_fail(&self, fail: bool) {
        self.inner.lock().unwrap().fail = fail;
    }
}

impl Default for FakeNotifier {
    fn default() -> Self {
        Self::new()
    }
}

impl Notifier for FakeNotifier {
    fn is_authorized(&self) -> bool {
        self.inner.lock().unwrap().authorized
    }

    fn send(&mut self, notification: &Notification) -> Result<(), NotifyError> {
        let mut s = self.inner.lock().unwrap();
        if s.fail {
            return Err(NotifyError("送信に失敗しました".to_string()));
        }
        s.sent.push(notification.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datetime::Date;

    fn at(h: u32, m: u32, s: u32) -> DateTime {
        DateTime::new(Date::new(2026, 12, 18), h, m, s)
    }

    /// UT-7-01: SPEC 7.3 の表と一字一句一致すること。
    #[test]
    fn ut_7_01_wording_matches_the_spec() {
        let cases: Vec<(Message, &str, &str)> = vec![
            (
                Message::Playing {
                    file_name: "tone.wav".into(),
                    fired_at: at(9, 0, 0),
                    next_at: at(9, 5, 0),
                },
                "再生しています",
                "「tone.wav」（09:00:00）　次回 09:05:00",
            ),
            (
                Message::DeviceSwitched {
                    device_name: "USB DAC".into(),
                },
                "出力デバイスを切り替えました",
                "「USB DAC」が使えなくなったため、システム既定の出力に切り替えました。",
            ),
            (
                Message::AudioNotFound {
                    file_name: "tone.wav".into(),
                },
                "音声ファイルが見つかりません",
                "「tone.wav」が見つからないため、タイマーを停止しました。設定画面で音声ファイルを選び直してください。",
            ),
            (
                Message::AudioUnreadable {
                    file_name: "tone.wav".into(),
                },
                "音声ファイルを読み込めません",
                "「tone.wav」を読み込めないため、タイマーを停止しました。対応形式（wav / aiff / mp3 / flac / m4a）のファイルか確認してください。",
            ),
            (
                Message::Overlap {
                    interval_secs: 90,
                    audio: Duration::from_millis(92_400),
                },
                "再生が重なりました",
                "前の再生が終わる前に次の再生時刻になったため、タイマーを停止しました。間隔を音声の長さより長くしてください（間隔 90 秒 ／ 音声 92.4 秒）。",
            ),
            (
                Message::NoDevice,
                "出力デバイスがありません",
                "音声を出力できるデバイスが見つからないため、タイマーを停止しました。出力デバイスを接続してから、もう一度開始してください。",
            ),
            (
                Message::PlaybackFailed,
                "再生に失敗しました",
                "音声を再生できなかったため、タイマーを停止しました。詳しくはログを確認してください。",
            ),
            (
                Message::AlreadyRunning,
                "すでに起動しています",
                "macAlarm はすでに起動しているため、新しくは起動しませんでした。メニューバーのアイコンから操作してください。",
            ),
        ];
        for (message, title, body) in cases {
            assert_eq!(message.title(), title);
            assert_eq!(message.body(), body);
        }
    }

    #[test]
    fn ut_7_03_titles_do_not_contain_the_app_name() {
        let all = [
            Message::Playing {
                file_name: "a".into(),
                fired_at: at(0, 0, 0),
                next_at: at(0, 0, 1),
            },
            Message::DeviceSwitched {
                device_name: "d".into(),
            },
            Message::AudioNotFound {
                file_name: "a".into(),
            },
            Message::AudioUnreadable {
                file_name: "a".into(),
            },
            Message::Overlap {
                interval_secs: 1,
                audio: Duration::from_secs(1),
            },
            Message::NoDevice,
            Message::PlaybackFailed,
            Message::AlreadyRunning,
        ];
        for m in all {
            assert!(!m.title().contains("macAlarm"), "{:?}", m.kind());
        }
    }

    #[test]
    fn kinds_are_mapped_in_order() {
        assert_eq!(Message::NoDevice.kind(), Kind::E4);
        assert_eq!(Message::AlreadyRunning.kind(), Kind::E6);
        assert!(Kind::E6.is_error() && !Kind::W1.is_error() && !Kind::N1.is_error());
    }

    #[test]
    fn ut_7_10_e3_rounds_up_to_one_decimal() {
        assert_eq!(
            format_secs_one_decimal_ceil(Duration::from_millis(92_340)),
            "92.4"
        );
        assert_eq!(
            format_secs_one_decimal_ceil(Duration::from_millis(92_300)),
            "92.3"
        );
        assert_eq!(
            format_secs_one_decimal_ceil(Duration::from_secs(90)),
            "90.0"
        );
        assert_eq!(
            format_secs_one_decimal_ceil(Duration::from_millis(92_301)),
            "92.4"
        );
    }

    #[test]
    fn ut_7_04_n1_is_replaced_and_others_are_kept() {
        assert_eq!(
            identifier_for(Kind::N1, "a-1"),
            identifier_for(Kind::N1, "a-2")
        );
        assert_ne!(
            identifier_for(Kind::W1, "a-1"),
            identifier_for(Kind::E1, "a-2")
        );
        assert_ne!(
            identifier_for(Kind::E6, "a-3"),
            identifier_for(Kind::E6, "a-4")
        );
        assert_ne!(
            identifier_for(Kind::E1, "a-1"),
            identifier_for(Kind::E1, "b-1")
        );
    }
}
