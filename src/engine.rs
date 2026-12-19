//! タイマーの状態と、発火・エラー・スリープ・デバイス切り替えの処理（SPEC 2、3、4、7、9）。
//!
//! OS との接点（時計、再生、通知、保存先など）は、すべてトレイトで受け取る。
//! 画面やメニューは、このエンジンの状態を読み、操作のメソッドを呼ぶだけにする。

use crate::audio::{PlayError, Player};
use crate::clock::{ElapsedClock, WallClock};
use crate::datetime::{Date, DateTime};
use crate::device::{DeviceChoice, DeviceList};
use crate::interval;
use crate::log::{Entry, Level, LogStore};
use crate::notify::{self, Kind, Message, Notification, Notifier};
use crate::settings::{AudioFile, Settings, SettingsStore};
use crate::volume;
use std::time::Duration;

/// エンジンが使う、OS との接点。
pub struct Deps {
    pub clock: Box<dyn ElapsedClock>,
    pub wall: Box<dyn WallClock>,
    pub player: Box<dyn Player>,
    pub devices: Box<dyn DeviceList>,
    pub notifier: Box<dyn Notifier>,
    pub store: Box<dyn SettingsStore>,
    pub log: Box<dyn LogStore>,
}

/// タイマーの状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stopped,
    Running,
    /// エラー（E1〜E5）で停止した状態。次に開始すると解除される。
    Error(Kind),
}

/// 開始できない理由、または設定画面に出す理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    IntervalMissing,
    AudioMissing,
    AudioNotFound,
    AudioUnreadable(String),
    /// `t` が音声の再生時間以下。
    IntervalTooShort {
        interval_secs: u64,
        audio: Duration,
    },
}

impl Problem {
    pub fn message(&self) -> String {
        match self {
            Problem::IntervalMissing => "間隔を設定してください。".to_string(),
            Problem::AudioMissing => "音声ファイルを選んでください。".to_string(),
            Problem::AudioNotFound => "音声ファイルが見つかりません。選び直してください。".to_string(),
            Problem::AudioUnreadable(_) => "音声ファイルを読み込めません。対応形式（wav / aiff / mp3 / flac / m4a）か確認してください。".to_string(),
            Problem::IntervalTooShort { audio, .. } => format!(
                "間隔は音声の長さ（{} 秒）より長くしてください。",
                notify::format_secs_one_decimal_ceil(*audio)
            ),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartError {
    /// すでに稼働中（タイマーは 1 つだけ）。
    AlreadyRunning,
    /// 制約を満たさない。
    Invalid(Vec<Problem>),
    /// 開始時の確認で、エラー（E1・E2）になった。
    Failed(Kind),
}

pub struct Engine {
    deps: Deps,
    settings: Settings,
    state: State,
    /// 稼働中の、間隔。
    interval: Duration,
    /// 次に発火する、経過時間の時計の値。
    next_due: Duration,
    /// メニューに出している次回の時刻と、それを求めたときの `next_due`。
    shown_next: Option<(Duration, DateTime)>,
    sleeping: bool,
    locked: bool,
    /// 現在の音声の、読み込みの結果（設定画面に出す理由のため、設定時に求める）。
    audio_status: Option<Result<Duration, PlayError>>,
    warning: Option<String>,
    notifications_off: bool,
    sequence: u64,
    /// 起動ごとに変わる値。通知の識別子に入れ、起動し直しても重ならないようにする。
    session: String,
    last_date: Date,
    last_error_detail: Option<String>,
}

fn seconds_apart(a: DateTime, b: DateTime) -> u64 {
    let abs = |t: DateTime| t.date.to_days() * 86_400 + i64::from(t.secs_of_day);
    (abs(a) - abs(b)).unsigned_abs()
}

fn duration_from_nanos(nanos: u128) -> Duration {
    Duration::new(
        (nanos / 1_000_000_000) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

impl Engine {
    /// 設定を読み込み、ログの古い分を消し、保存したデバイスが使えるか確かめる。
    pub fn new(mut deps: Deps) -> Self {
        let settings = deps.store.load();
        let today = deps.wall.now().date;
        deps.log.purge(today);
        let mut engine = Engine {
            deps,
            settings,
            state: State::Stopped,
            interval: Duration::ZERO,
            next_due: Duration::ZERO,
            shown_next: None,
            sleeping: false,
            locked: false,
            audio_status: None,
            warning: None,
            notifications_off: false,
            sequence: 0,
            session: String::new(),
            last_date: today,
            last_error_detail: None,
        };
        engine.session = engine.deps.wall.now().compact_string();
        engine.log(Level::Info, "アプリを起動しました");
        engine.refresh_audio();
        // 保存していた出力デバイスが、起動時に見つからない場合（SPEC 4）。
        if let DeviceChoice::Named(name) = engine.settings.device.clone()
            && !engine.deps.devices.list().contains(&name)
        {
            engine.fall_back_to_system_default(&name);
        }
        engine
    }

    // ---- 状態の参照 ----

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn warning(&self) -> Option<&str> {
        self.warning.as_deref()
    }

    /// 通知の権限がなく、メニューに「通知がオフになっています」を出すか。
    pub fn notifications_off(&self) -> bool {
        self.notifications_off
    }

    /// 画面がロックされていると、エンジンが認識しているか。
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// 通知の権限の状態を確かめ直す。拒否されていれば、メニューに警告を出す（SPEC 7.1）。
    /// 許可に戻っていれば、警告を消す。拒否に変わったときだけ、ログに記録する。
    pub fn refresh_notification_status(&mut self) {
        let authorized = self.deps.notifier.is_authorized();
        if !authorized && !self.notifications_off {
            self.log(Level::Warn, "通知がオフになっています");
        }
        self.notifications_off = !authorized;
    }

    /// 最後のエラーの詳細（ログ画面と同じ内容）。
    pub fn last_error_detail(&self) -> Option<&str> {
        self.last_error_detail.as_deref()
    }

    /// 音声の再生時間。読み込めていなければ `None`。
    pub fn audio_duration(&self) -> Option<Duration> {
        match &self.audio_status {
            Some(Ok(d)) => Some(*d),
            _ => None,
        }
    }

    /// 稼働中の、次の発火の時刻（現在時刻に残り時間を足して求める）。
    pub fn next_fire_time(&self) -> Option<DateTime> {
        if self.state != State::Running {
            return None;
        }
        match self.shown_next {
            Some((due, shown)) if due == self.next_due => Some(shown),
            _ => Some(self.compute_next_fire_time()),
        }
    }

    fn compute_next_fire_time(&self) -> DateTime {
        let remaining = self.next_due.saturating_sub(self.deps.clock.now());
        let secs = (remaining.as_millis() + 500) / 1000;
        self.deps.wall.now().add_secs(secs as u64)
    }

    /// 現在時刻は秒単位のため、求め直すたびに 1 秒前後に揺れることがある。表示は、
    /// 発火の予定が変わったときか、1 秒より大きくずれたとき（スリープ、時刻の変更）だけ改める。
    fn refresh_shown_next(&mut self) {
        if self.state != State::Running {
            self.shown_next = None;
            return;
        }
        let fresh = self.compute_next_fire_time();
        let keep = matches!(
            self.shown_next,
            Some((due, shown)) if due == self.next_due && seconds_apart(shown, fresh) <= 1
        );
        if !keep {
            self.shown_next = Some((self.next_due, fresh));
        }
    }

    /// メニューの状態表示（SPEC 2.1）。
    pub fn status_text(&self) -> String {
        match self.state {
            State::Stopped => "停止中".to_string(),
            State::Running => match self.next_fire_time() {
                Some(t) => format!("稼働中（次回 {}）", t.time_string()),
                None => "稼働中".to_string(),
            },
            State::Error(kind) => format!("エラー（{}）", self.error_summary(kind)),
        }
    }

    fn error_summary(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::E1 => "音声ファイルが見つかりません",
            Kind::E2 => "音声ファイルを読み込めません",
            Kind::E3 => "再生が重なりました",
            Kind::E4 => "出力デバイスがありません",
            _ => "再生に失敗しました",
        }
    }

    /// 開始できない理由。空なら、開始できる。
    pub fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        let interval = self.settings.interval_secs;
        if interval.is_none() {
            problems.push(Problem::IntervalMissing);
        }
        match (&self.settings.audio, &self.audio_status) {
            (None, _) => problems.push(Problem::AudioMissing),
            (Some(_), Some(Err(PlayError::NotFound))) => problems.push(Problem::AudioNotFound),
            (Some(_), Some(Err(e))) => problems.push(Problem::AudioUnreadable(e.to_string())),
            (Some(_), Some(Ok(audio))) => {
                if let Some(t) = interval
                    && !interval::is_longer_than(t, *audio)
                {
                    problems.push(Problem::IntervalTooShort {
                        interval_secs: t,
                        audio: *audio,
                    });
                }
            }
            (Some(_), None) => {}
        }
        problems
    }

    /// 「開始」を選べるか（SPEC 2.1）。
    pub fn can_start(&self) -> bool {
        self.state != State::Running && self.problems().is_empty()
    }

    /// 「停止」を選べるか。
    pub fn can_stop(&self) -> bool {
        self.state == State::Running
    }

    // ---- 操作 ----

    /// タイマーを開始する。エラー状態からの開始は、エラーを解除する。
    pub fn start(&mut self) -> Result<(), StartError> {
        if self.state == State::Running {
            return Err(StartError::AlreadyRunning);
        }
        // 開始時にも、音声を確かめ直す（設定後に消えたり、差し替わったりしているため）。
        self.refresh_audio();
        if let Some(audio) = self.settings.audio.clone() {
            match &self.audio_status {
                Some(Err(PlayError::NotFound)) => {
                    let msg = Message::AudioNotFound {
                        file_name: audio.file_name(),
                    };
                    self.fail(
                        msg,
                        format!(
                            "開始時に音声ファイルが見つかりません: {}",
                            audio.path.display()
                        ),
                    );
                    return Err(StartError::Failed(Kind::E1));
                }
                Some(Err(PlayError::Decode(why))) => {
                    let msg = Message::AudioUnreadable {
                        file_name: audio.file_name(),
                    };
                    let detail = format!(
                        "開始時に音声ファイルを読み込めません: {} ({why})",
                        audio.path.display()
                    );
                    self.fail(msg, detail);
                    return Err(StartError::Failed(Kind::E2));
                }
                _ => {}
            }
        }
        let problems = self.problems();
        if !problems.is_empty() {
            return Err(StartError::Invalid(problems));
        }
        let t = self.settings.interval_secs.expect("問題がなければ設定済み");
        self.interval = Duration::from_secs(t);
        self.next_due = self.deps.clock.now() + self.interval;
        self.state = State::Running;
        self.shown_next = None;
        self.refresh_shown_next();
        self.warning = None;
        self.last_error_detail = None;
        self.log(Level::Info, "タイマーを開始しました");
        Ok(())
    }

    /// タイマーを停止する。通知はしない（利用者自身の操作のため）。
    pub fn stop(&mut self) {
        if self.state != State::Running {
            return;
        }
        self.deps.player.stop();
        self.state = State::Stopped;
        self.log(Level::Info, "タイマーを停止しました");
    }

    pub fn set_interval(&mut self, secs: Option<u64>) {
        self.stop_for_settings_change();
        self.settings.interval_secs = secs;
        self.settings_changed("間隔");
    }

    pub fn set_audio(&mut self, audio: Option<AudioFile>) {
        self.stop_for_settings_change();
        self.settings.audio = audio;
        self.refresh_audio();
        self.settings_changed("音声ファイル");
    }

    pub fn set_device(&mut self, device: DeviceChoice) {
        self.stop_for_settings_change();
        self.settings.device = device;
        self.settings_changed("出力デバイス");
    }

    /// 音量は、稼働中でもタイマーを止めずに変えられる。再生中の音にも反映する。
    pub fn set_volume(&mut self, percent: i64) {
        let v = volume::clamp_percent(percent);
        self.settings.volume = v;
        self.deps.player.set_volume(v);
        self.settings_changed("音量");
    }

    pub fn set_launch_at_login(&mut self, on: bool) {
        self.settings.launch_at_login = on;
        self.settings_changed("ログイン時に起動");
    }

    /// 画面からの操作など、エンジンの外で起きた出来事を、情報としてログに残す。
    pub fn record_info(&mut self, message: &str) {
        self.log(Level::Info, message);
    }

    /// 終了の記録。
    pub fn shutdown(&mut self) {
        self.deps.player.stop();
        self.log(Level::Info, "アプリを終了します");
    }

    // ---- 時間の経過とシステムの出来事 ----

    /// 定期的に呼ぶ。発火の時刻になっていれば、発火する。
    pub fn tick(&mut self) {
        self.tick_timer();
        self.refresh_shown_next();
    }

    fn tick_timer(&mut self) {
        self.purge_log_if_date_changed();
        if self.state != State::Running || self.sleeping {
            return;
        }
        let now = self.deps.clock.now();
        if now < self.next_due {
            return;
        }
        // 遅れて呼ばれた場合も、1 回だけ発火し、過ぎた分は補わない。
        let t = self.interval.as_nanos().max(1);
        let late = (now - self.next_due).as_nanos();
        let steps = late / t + 1;
        self.next_due += duration_from_nanos(steps * t);
        if self.locked {
            // 画面ロック中は、時計は進むが、再生しない。エラーにもしない。
            return;
        }
        self.fire();
    }

    /// スリープに入る。再生中なら止める（エラーにしない。通知もしない）。
    pub fn on_sleep(&mut self) {
        self.sleeping = true;
        self.log(Level::Info, "スリープに入りました");
        self.interrupt_playback("スリープ");
    }

    pub fn on_wake(&mut self) {
        self.sleeping = false;
        self.log(Level::Info, "スリープから復帰しました");
    }

    pub fn on_lock(&mut self) {
        self.locked = true;
        self.log(Level::Info, "画面がロックされました");
        self.interrupt_playback("画面ロック");
    }

    pub fn on_unlock(&mut self) {
        self.locked = false;
        self.log(Level::Info, "画面のロックが解除されました");
    }

    /// 出力デバイスの一覧が変わったときに呼ぶ。選択中のものが消えていれば、システム既定に切り替える。
    pub fn on_devices_changed(&mut self) {
        if let DeviceChoice::Named(name) = self.settings.device.clone()
            && !self.deps.devices.list().contains(&name)
        {
            self.fall_back_to_system_default(&name);
        }
    }

    // ---- 内部の処理 ----

    fn now_wall(&self) -> DateTime {
        self.deps.wall.now()
    }

    fn log(&mut self, level: Level, message: &str) {
        let at = self.now_wall();
        self.deps.log.record(Entry {
            at,
            level,
            message: message.to_string(),
        });
    }

    fn purge_log_if_date_changed(&mut self) {
        let today = self.now_wall().date;
        if today != self.last_date {
            self.last_date = today;
            self.deps.log.purge(today);
        }
    }

    fn refresh_audio(&mut self) {
        self.audio_status = self
            .settings
            .audio
            .clone()
            .map(|file| self.deps.player.probe(&file));
    }

    fn stop_for_settings_change(&mut self) {
        if self.state == State::Running {
            self.deps.player.stop();
            self.state = State::Stopped;
            self.log(Level::Info, "設定を変更するため、タイマーを停止しました");
        }
    }

    fn settings_changed(&mut self, what: &str) {
        self.deps.store.save(&self.settings);
        self.log(Level::Info, &format!("設定を変更しました: {what}"));
    }

    fn interrupt_playback(&mut self, why: &str) {
        if self.deps.player.is_playing() {
            self.deps.player.stop();
            self.log(Level::Info, &format!("{why}のため、再生を中断しました"));
        }
    }

    fn fall_back_to_system_default(&mut self, lost: &str) {
        self.settings.device = DeviceChoice::System;
        self.deps.store.save(&self.settings);
        self.warning = Some(format!(
            "「{lost}」が使えなくなったため、システム既定の出力に切り替えました。"
        ));
        self.log(
            Level::Warn,
            &format!("W1: 出力デバイス「{lost}」が見つからないため、システム既定に切り替えました"),
        );
        self.notify(Message::DeviceSwitched {
            device_name: lost.to_string(),
        });
    }

    fn fire(&mut self) {
        let Some(audio) = self.settings.audio.clone() else {
            self.fail(
                Message::AudioNotFound {
                    file_name: String::new(),
                },
                "音声ファイルが設定されていません".to_string(),
            );
            return;
        };
        // 前回の再生が続いている（再生スキップ）。
        if self.deps.player.is_playing() {
            let audio_len = self
                .deps
                .player
                .probe(&audio)
                .ok()
                .or_else(|| self.audio_duration())
                .unwrap_or_default();
            let msg = Message::Overlap {
                interval_secs: self.interval.as_secs(),
                audio: audio_len,
            };
            let detail = format!(
                "前の再生が終わる前に次の発火を迎えました（間隔 {} 秒 / 音声 {} 秒）",
                self.interval.as_secs(),
                notify::format_secs_one_decimal_ceil(audio_len)
            );
            self.fail(msg, detail);
            return;
        }
        if self.deps.devices.list().is_empty() {
            self.fail(
                Message::NoDevice,
                "再生できる出力デバイスがありません".to_string(),
            );
            return;
        }
        let device = self.settings.device.clone();
        match self.deps.player.play(&audio, &device, self.settings.volume) {
            Ok(()) => {
                let fired_at = self.now_wall();
                let remaining = self.next_due.saturating_sub(self.deps.clock.now());
                let next_at = fired_at.add_secs(((remaining.as_millis() + 500) / 1000) as u64);
                self.log(
                    Level::Info,
                    &format!(
                        "再生しました: {}（{}）",
                        audio.file_name(),
                        fired_at.time_string()
                    ),
                );
                self.notify(Message::Playing {
                    file_name: audio.file_name(),
                    fired_at,
                    next_at,
                });
            }
            Err(error) => {
                let detail = format!("{}: {}", audio.path.display(), error);
                let msg = match &error {
                    PlayError::NotFound => Message::AudioNotFound {
                        file_name: audio.file_name(),
                    },
                    PlayError::Decode(_) => Message::AudioUnreadable {
                        file_name: audio.file_name(),
                    },
                    PlayError::NoDevice => Message::NoDevice,
                    PlayError::Other(_) => Message::PlaybackFailed,
                };
                self.fail(msg, detail);
            }
        }
    }

    /// エラー（E1〜E5）にする。再生を止め、タイマーを止め、通知し、ログに記録する（SPEC 3.5）。
    fn fail(&mut self, message: Message, detail: String) {
        let kind = message.kind();
        self.deps.player.stop();
        self.state = State::Error(kind);
        let text = format!("{}: {}（{}）", kind.code(), message.title(), detail);
        self.last_error_detail = Some(text.clone());
        self.log(Level::Error, &text);
        self.notify(message);
    }

    /// 通知を送る。権限がない場合や送信に失敗した場合も、再生やタイマーには影響させない。
    fn notify(&mut self, message: Message) {
        if !self.deps.notifier.is_authorized() {
            if !self.notifications_off {
                self.notifications_off = true;
                self.log(Level::Warn, "通知がオフになっています");
            }
            return;
        }
        self.notifications_off = false;
        self.sequence += 1;
        let kind = message.kind();
        let notification = Notification {
            kind,
            identifier: notify::identifier_for(
                kind,
                &format!("{}-{}", self.session, self.sequence),
            ),
            title: message.title(),
            body: message.body(),
        };
        if let Err(e) = self.deps.notifier.send(&notification) {
            self.log(Level::Warn, &format!("通知を送れませんでした: {}", e.0));
        }
    }
}
