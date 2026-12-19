//! エンジンの単体テスト（docs/TEST_SPEC.md の UT）。偽の時計・再生器・通知器などを使う。

use macalarm::audio::{FakePlayer, PlayError, Player};
use macalarm::clock::{FakeElapsedClock, FakeWallClock};
use macalarm::datetime::{Date, DateTime};
use macalarm::device::{DeviceChoice, FakeDeviceList};
use macalarm::engine::{Deps, Engine, Problem, StartError, State};
use macalarm::log::{Entry, Level, LogStore, MemoryLog};
use macalarm::notify::{FakeNotifier, Kind};
use macalarm::settings::{AudioFile, MemorySettingsStore, Settings, SettingsStore};
use macalarm::single_instance::report_already_running;
use std::time::Duration;

struct Rig {
    clock: FakeElapsedClock,
    wall: FakeWallClock,
    player: FakePlayer,
    devices: FakeDeviceList,
    notifier: FakeNotifier,
    store: MemorySettingsStore,
    log: MemoryLog,
    engine: Engine,
}

fn start_of_day() -> DateTime {
    DateTime::new(Date::new(2026, 12, 18), 9, 0, 0)
}

fn rig() -> Rig {
    rig_with(Settings::default(), &["USB DAC"], MemoryLog::new())
}

fn rig_with(settings: Settings, devices: &[&str], log: MemoryLog) -> Rig {
    rig_at(start_of_day(), settings, devices, log)
}

fn rig_at(start: DateTime, settings: Settings, devices: &[&str], log: MemoryLog) -> Rig {
    let clock = FakeElapsedClock::new();
    let wall = FakeWallClock::new(start);
    let player = FakePlayer::new(clock.clone());
    player.add_file("/a.wav", Duration::from_secs(1));
    player.add_file("/half.wav", Duration::from_millis(500));
    player.add_file("/long.wav", Duration::from_secs(10));
    let devices = FakeDeviceList::new(devices);
    let notifier = FakeNotifier::new();
    let store = MemorySettingsStore::with(settings);
    let engine = Engine::new(Deps {
        clock: Box::new(clock.clone()),
        wall: Box::new(wall.clone()),
        player: Box::new(player.clone()),
        devices: Box::new(devices.clone()),
        notifier: Box::new(notifier.clone()),
        store: Box::new(store.clone()),
        log: Box::new(log.clone()),
    });
    Rig {
        clock,
        wall,
        player,
        devices,
        notifier,
        store,
        log,
        engine,
    }
}

impl Rig {
    /// 時間を 1 秒ずつ進め、そのつど `tick` する。
    fn advance(&mut self, secs: u64) {
        for _ in 0..secs {
            self.clock.advance_secs(1);
            self.wall.advance_secs(1);
            self.engine.tick();
        }
    }

    /// 間隔と音声を設定する。
    fn configure(&mut self, t: u64, file: &str) {
        self.engine.set_interval(Some(t));
        self.engine.set_audio(Some(AudioFile::new(file)));
    }

    fn started(t: u64, file: &str) -> Rig {
        let mut r = rig();
        r.configure(t, file);
        r.engine.start().expect("開始できる");
        r
    }

    fn play_times(&self) -> Vec<u64> {
        self.player.plays().iter().map(|p| p.at.as_secs()).collect()
    }

    fn error_log_count(&self) -> usize {
        self.log.messages(Level::Error).len()
    }
}

// ---- 2 章: ユーザー操作 ----

#[test]
fn ut_2_01_start_is_selectable_only_under_the_right_conditions() {
    let mut r = rig();
    assert!(!r.engine.can_start(), "t も a もない");
    r.engine.set_interval(Some(5));
    assert!(!r.engine.can_start(), "a がない");
    r.engine.set_audio(Some(AudioFile::new("/a.wav")));
    assert!(r.engine.can_start());
    r.engine.set_interval(Some(1));
    assert!(!r.engine.can_start(), "t が再生時間と等しい");
    r.engine.set_interval(Some(2));
    assert!(r.engine.can_start());
    r.engine.start().unwrap();
    assert!(!r.engine.can_start(), "稼働中");
    r.engine.stop();
    assert!(r.engine.can_start(), "停止中なら選べる");
}

/// 現在時刻は秒単位なので、残り時間と足すと、1 秒の中で表示が前後に揺れることがある。
/// 揺れるたびにメニューを書き換えると、待機中の CPU を使う（TEST_SPEC MT-3-09）。
#[test]
fn ut_2_03_next_time_in_status_is_steady_between_fires() {
    let mut r = rig();
    r.configure(60, "/a.wav");
    r.engine.start().unwrap();
    let shown = r.engine.status_text();
    assert_eq!(shown, "稼働中（次回 09:01:00）");
    // 壁時計の秒は、経過時間の 0.3 秒、1.3 秒、… の時点で進む。
    let step = Duration::from_millis(250);
    let mut elapsed = Duration::ZERO;
    let mut wall_ticks = 0;
    for _ in 0..(4 * 55) {
        r.clock.advance(step);
        elapsed += step;
        while elapsed >= Duration::from_millis(300 + 1000 * wall_ticks) {
            r.wall.advance_secs(1);
            wall_ticks += 1;
        }
        r.engine.tick();
        assert_eq!(r.engine.status_text(), shown, "経過 {elapsed:?}");
    }
}

#[test]
fn ut_2_02_stop_is_selectable_only_while_running() {
    let mut r = rig();
    r.configure(5, "/a.wav");
    assert!(!r.engine.can_stop());
    r.engine.start().unwrap();
    assert!(r.engine.can_stop());
    r.engine.stop();
    assert!(!r.engine.can_stop());
    r.player.remove_file("/a.wav");
    r.engine.start().unwrap_err();
    assert!(matches!(r.engine.state(), State::Error(_)));
    assert!(!r.engine.can_stop());
}

#[test]
fn ut_2_03_status_text() {
    let mut r = rig();
    assert_eq!(r.engine.status_text(), "停止中");
    r.configure(303, "/a.wav");
    r.engine.start().unwrap();
    assert_eq!(r.engine.status_text(), "稼働中（次回 09:05:03）");
    r.engine.stop();
    r.player.remove_file("/a.wav");
    r.engine.start().unwrap_err();
    assert!(r.engine.status_text().starts_with("エラー（"));
    assert!(
        r.engine
            .status_text()
            .contains("音声ファイルが見つかりません")
    );
}

#[test]
fn ut_2_04_changing_settings_while_running_stops_the_timer_first() {
    for change in 0..3 {
        let mut r = Rig::started(60, "/a.wav");
        r.advance(10);
        let before = r.notifier.sent().len();
        match change {
            0 => r.engine.set_interval(Some(90)),
            1 => r.engine.set_audio(Some(AudioFile::new("/half.wav"))),
            _ => r.engine.set_device(DeviceChoice::Named("USB DAC".into())),
        }
        assert_eq!(r.engine.state(), State::Stopped, "変更 {change}");
        assert_eq!(r.notifier.sent().len(), before, "通知は出さない");
        assert!(
            r.log
                .messages(Level::Info)
                .iter()
                .any(|m| m.starts_with("設定を変更しました")),
            "ログに設定の変更を記録する"
        );
    }
}

#[test]
fn ut_2_05_changing_the_volume_keeps_running() {
    let mut r = Rig::started(60, "/a.wav");
    r.engine.set_volume(40);
    assert_eq!(r.engine.state(), State::Running);
    assert_eq!(r.engine.settings().volume, 40);
}

// ---- 3 章: 再生ルール ----

#[test]
fn ut_3_01_fires_at_multiples_of_t() {
    let mut r = Rig::started(60, "/a.wav");
    r.advance(59);
    assert!(r.play_times().is_empty());
    r.advance(1);
    assert_eq!(r.play_times(), vec![60]);
    r.advance(120);
    assert_eq!(r.play_times(), vec![60, 120, 180]);
}

#[test]
fn ut_3_02_does_not_depend_on_the_length_of_the_audio() {
    let mut r = Rig::started(2, "/half.wav");
    r.advance(6);
    assert_eq!(r.play_times(), vec![2, 4, 6]);
    assert_eq!(r.engine.state(), State::Running);
}

#[test]
fn ut_3_03_only_one_timer() {
    let mut r = Rig::started(60, "/a.wav");
    assert_eq!(r.engine.start(), Err(StartError::AlreadyRunning));
    assert_eq!(r.engine.state(), State::Running);
}

#[test]
fn ut_3_04_overlap_is_an_error() {
    let mut r = Rig::started(5, "/a.wav");
    r.player.set_hold(true);
    r.advance(5);
    assert_eq!(
        r.engine.state(),
        State::Running,
        "最初の再生はそのまま始まる"
    );
    r.advance(5);
    assert_eq!(r.engine.state(), State::Error(Kind::E3));
    assert!(r.player.stop_count() >= 1, "再生を止める");
    assert_eq!(r.notifier.sent_kinds(), vec![Kind::N1, Kind::E3]);
    assert_eq!(r.error_log_count(), 1);
    let e3 = &r.notifier.sent()[1];
    assert!(e3.body.contains("間隔 5 秒 ／ 音声 1.0 秒"), "{}", e3.body);
    r.advance(100);
    assert_eq!(r.play_times().len(), 1, "止まったあとは再生しない");
}

#[test]
fn ut_3_05_the_clock_stops_during_sleep() {
    let mut r = Rig::started(60, "/a.wav");
    r.advance(30);
    r.engine.on_sleep();
    // 実時間で 5 分たつが、偽の経過時間の時計は進めない。
    r.wall.advance_secs(300);
    r.engine.tick();
    r.engine.on_wake();
    r.engine.tick();
    assert!(
        r.play_times().is_empty(),
        "スリープ中も復帰直後も発火しない"
    );
    r.advance(29);
    assert!(r.play_times().is_empty());
    r.advance(1);
    assert_eq!(r.play_times(), vec![60], "復帰の 30 秒後に最初の発火");
    r.advance(60);
    assert_eq!(r.play_times(), vec![60, 120], "以降は 60 秒ごと");
}

#[test]
fn ut_3_06_no_playback_during_screen_lock_and_no_error() {
    let mut r = Rig::started(10, "/a.wav");
    r.advance(5);
    r.engine.on_lock();
    r.advance(10); // ロック中に 10 秒の発火を迎える
    assert!(r.play_times().is_empty(), "ロック中は再生しない");
    assert_eq!(r.engine.state(), State::Running, "エラーにしない");
    assert_eq!(r.error_log_count(), 0);
    r.engine.on_unlock();
    r.advance(4);
    assert!(r.play_times().is_empty());
    r.advance(1);
    assert_eq!(r.play_times(), vec![20], "解除後は次の予定から発火する");
}

#[test]
fn ut_3_10_changing_the_audio_can_break_the_constraint() {
    let mut r = rig();
    r.configure(5, "/a.wav");
    r.engine.set_audio(Some(AudioFile::new("/long.wav")));
    assert!(!r.engine.can_start());
    assert_eq!(r.engine.settings().interval_secs, Some(5), "t は変わらない");
    let problems = r.engine.problems();
    assert!(matches!(
        problems[0],
        Problem::IntervalTooShort {
            interval_secs: 5,
            ..
        }
    ));
    assert!(problems[0].message().contains("10.0"));
}

#[test]
fn ut_3_11_a_vanished_file_is_e1_at_start() {
    let mut r = rig();
    r.configure(5, "/a.wav");
    r.player.remove_file("/a.wav");
    assert_eq!(r.engine.start(), Err(StartError::Failed(Kind::E1)));
    assert_eq!(r.engine.state(), State::Error(Kind::E1));
    assert_eq!(r.notifier.sent_kinds(), vec![Kind::E1]);
}

#[test]
fn ut_3_12_no_automatic_restart_after_an_error() {
    let mut r = Rig::started(5, "/a.wav");
    r.player.remove_file("/a.wav");
    r.advance(5);
    assert_eq!(r.engine.state(), State::Error(Kind::E1));
    r.advance(50);
    assert_eq!(r.engine.state(), State::Error(Kind::E1));
    assert_eq!(r.notifier.sent_kinds(), vec![Kind::E1]);
}

#[test]
fn ut_3_13_starting_again_clears_the_error() {
    let mut r = Rig::started(5, "/a.wav");
    r.player.remove_file("/a.wav");
    r.advance(5);
    assert!(matches!(r.engine.state(), State::Error(_)));
    r.player.add_file("/a.wav", Duration::from_secs(1));
    r.engine.start().unwrap();
    assert_eq!(r.engine.state(), State::Running);
    assert!(r.engine.status_text().starts_with("稼働中"));
    assert_eq!(r.engine.last_error_detail(), None);
}

#[test]
fn ut_3_14_every_error_kind_behaves_the_same_way() {
    // (起こし方, 期待する種類)
    type Cause = fn(&mut Rig);
    let cases: Vec<(Cause, Kind)> = vec![
        (|r| r.player.remove_file("/a.wav"), Kind::E1),
        (
            |r| r.player.add_broken_file("/a.wav", "壊れている"),
            Kind::E2,
        ),
        (|r| r.devices.set(&[]), Kind::E4),
        (
            |r| {
                r.player
                    .fail_next_play(PlayError::Other("内部エラー".into()))
            },
            Kind::E5,
        ),
    ];
    for (cause, kind) in cases {
        let mut r = Rig::started(5, "/a.wav");
        cause(&mut r);
        r.advance(5);
        assert_eq!(r.engine.state(), State::Error(kind), "{kind:?}");
        assert_eq!(
            r.notifier.sent_kinds(),
            vec![kind],
            "通知は 1 回だけ ({kind:?})"
        );
        assert_eq!(r.error_log_count(), 1, "{kind:?}");
        assert!(!r.player.is_playing(), "{kind:?}");
        assert!(r.engine.status_text().starts_with("エラー（"), "{kind:?}");
    }
}

#[test]
fn ut_3_15_to_17_wall_clock_changes_do_not_affect_firing() {
    let mut r = Rig::started(60, "/a.wav");
    r.advance(10);
    // 現在時刻だけを 1 時間進める。
    r.wall.advance_secs(3600);
    r.engine.tick();
    assert!(r.play_times().is_empty(), "発火は増えない");
    r.advance(49);
    assert!(r.play_times().is_empty(), "残り時間は変わらない");
    // 表示は、現在時刻に残り時間を足した値になる（UT-3-17）。
    assert_eq!(r.engine.status_text(), "稼働中（次回 10:01:00）");
    r.advance(1);
    assert_eq!(r.play_times(), vec![60]);
    let n1 = r
        .notifier
        .sent()
        .into_iter()
        .find(|n| n.kind == Kind::N1)
        .unwrap();
    assert!(n1.body.contains("次回 10:02:00"), "{}", n1.body);

    // 戻す場合（UT-3-16）。
    let mut r = Rig::started(60, "/a.wav");
    r.advance(10);
    r.wall.rewind_secs(3600);
    r.advance(49);
    assert!(r.play_times().is_empty());
    r.advance(1);
    assert_eq!(r.play_times(), vec![60], "発火は飛ばない");
}

#[test]
fn ut_3_18_sleep_during_playback_stops_it_without_an_error() {
    let mut r = Rig::started(20, "/a.wav");
    r.player.set_hold(true);
    r.advance(20);
    assert!(r.player.is_playing());
    let notifications = r.notifier.sent().len();
    r.engine.on_sleep();
    assert!(!r.player.is_playing(), "再生を止める");
    assert_eq!(r.engine.state(), State::Running, "エラーにしない");
    assert_eq!(r.notifier.sent().len(), notifications, "通知を送らない");
    assert!(
        r.log
            .messages(Level::Info)
            .iter()
            .any(|m| m.contains("中断"))
    );
    r.engine.on_wake();
    r.player.set_hold(false);
    r.advance(20);
    assert_eq!(r.play_times().len(), 2, "復帰後は続きから数えて発火する");
}

#[test]
fn ut_3_19_lock_during_playback_stops_it_and_time_keeps_running() {
    let mut r = Rig::started(20, "/a.wav");
    r.player.set_hold(true);
    r.advance(20);
    r.engine.on_lock();
    assert!(!r.player.is_playing());
    assert_eq!(r.engine.state(), State::Running);
    assert!(
        r.log
            .messages(Level::Info)
            .iter()
            .any(|m| m.contains("中断"))
    );
    r.advance(20); // ロック中の発火は再生しない
    r.engine.on_unlock();
    r.player.set_hold(false);
    r.advance(20);
    assert_eq!(r.play_times(), vec![20, 60]);
}

// ---- 4 章: 出力デバイス ----

fn with_device(name: &str) -> Rig {
    let settings = Settings {
        device: DeviceChoice::Named(name.into()),
        ..Settings::default()
    };
    rig_with(settings, &["USB DAC"], MemoryLog::new())
}

#[test]
fn ut_4_02_and_03_unplugging_falls_back_and_does_not_come_back() {
    let mut r = with_device("USB DAC");
    r.configure(10, "/a.wav");
    r.engine.set_device(DeviceChoice::Named("USB DAC".into()));
    r.engine.start().unwrap();
    r.devices.unplug("USB DAC");
    r.engine.on_devices_changed();
    assert_eq!(r.engine.settings().device, DeviceChoice::System);
    assert_eq!(r.engine.state(), State::Running, "タイマーは止まらない");
    assert_eq!(r.notifier.sent_kinds(), vec![Kind::W1]);
    assert!(r.engine.warning().is_some());
    assert_eq!(r.log.messages(Level::Warn).len(), 1);
    // 戻っても切り替えない。
    r.devices.plug("USB DAC");
    r.engine.on_devices_changed();
    assert_eq!(r.engine.settings().device, DeviceChoice::System);
}

#[test]
fn ut_4_04_no_device_is_e4() {
    let mut r = Rig::started(5, "/a.wav");
    r.devices.set(&[]);
    r.advance(5);
    assert_eq!(r.engine.state(), State::Error(Kind::E4));
}

#[test]
fn ut_4_06_and_07_a_missing_saved_device_at_launch() {
    let mut r = with_device("X");
    assert_eq!(r.engine.settings().device, DeviceChoice::System);
    assert_eq!(
        r.store.load().device,
        DeviceChoice::System,
        "保存している設定も書き換わる"
    );
    assert_eq!(r.notifier.sent_kinds(), vec![Kind::W1]);
    assert_eq!(r.log.messages(Level::Warn).len(), 1);
    r.devices.plug("X");
    r.engine.on_devices_changed();
    assert_eq!(r.engine.settings().device, DeviceChoice::System, "戻さない");
}

#[test]
fn a_present_saved_device_is_kept() {
    let r = with_device("USB DAC");
    assert_eq!(
        r.engine.settings().device,
        DeviceChoice::Named("USB DAC".into())
    );
    assert!(r.notifier.sent().is_empty());
}

// ---- 5 章: 設定と永続化 ----

#[test]
fn ut_5_03_settings_are_saved_immediately() {
    let mut r = rig();
    let before = r.store.save_count();
    r.engine.set_interval(Some(30));
    assert_eq!(r.store.save_count(), before + 1);
    assert_eq!(r.store.load().interval_secs, Some(30));
    r.engine.set_volume(20);
    assert_eq!(r.store.load().volume, 20);
}

#[test]
fn ut_5_04_running_state_is_not_saved() {
    let mut r = Rig::started(5, "/a.wav");
    r.engine.set_volume(80);
    let reloaded = rig_with(r.store.load(), &["USB DAC"], MemoryLog::new());
    assert_eq!(reloaded.engine.state(), State::Stopped);
    assert_eq!(reloaded.engine.settings().interval_secs, Some(5));
}

// ---- 6 章: 音量 ----

#[test]
fn ut_6_volume_is_clamped_and_reaches_the_player() {
    let mut r = Rig::started(5, "/a.wav");
    r.engine.set_volume(150);
    assert_eq!(r.engine.settings().volume, 100);
    r.engine.set_volume(-3);
    assert_eq!(r.engine.settings().volume, 0);
    assert_eq!(r.player.volume_changes(), vec![100, 0]);
    r.engine.set_volume(35);
    r.advance(5);
    assert_eq!(
        r.player.plays()[0].volume_percent,
        35,
        "再生には、その時点の音量を使う"
    );
}

// ---- 7 章: 通知 ----

#[test]
fn ut_7_04_and_05_identifiers() {
    let mut r = Rig::started(5, "/a.wav");
    r.advance(15);
    let ids: Vec<String> = r
        .notifier
        .sent()
        .iter()
        .map(|n| n.identifier.clone())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|i| *i == ids[0]), "N1 は同じ識別子");
    r.devices.set(&[]);
    r.advance(5); // E4
    r.engine.set_device(DeviceChoice::Named("X".into()));
    let sent = r.notifier.sent();
    assert_ne!(sent[3].identifier, ids[0]);
}

#[test]
fn ut_7_06_user_actions_do_not_notify() {
    let mut r = rig();
    r.configure(5, "/a.wav");
    r.engine.start().unwrap();
    r.engine.stop();
    assert!(r.notifier.sent().is_empty());
}

#[test]
fn ut_7_07_without_permission_everything_else_works() {
    let mut r = Rig::started(5, "/a.wav");
    r.notifier.set_authorized(false);
    r.advance(5);
    assert_eq!(r.play_times(), vec![5], "再生は通常どおり");
    assert!(r.engine.notifications_off());
    assert!(r.notifier.sent().is_empty());
    r.player.remove_file("/a.wav");
    r.advance(5);
    assert_eq!(
        r.engine.state(),
        State::Error(Kind::E1),
        "エラー時の停止も通常どおり"
    );
    let warns = r.log.messages(Level::Warn);
    assert_eq!(warns.len(), 1, "警告は 1 回だけ記録する: {warns:?}");
}

#[test]
fn ut_7_07_permission_is_rechecked_without_sending() {
    let mut r = rig();
    assert!(!r.engine.notifications_off());
    r.notifier.set_authorized(false);
    r.engine.refresh_notification_status();
    assert!(r.engine.notifications_off(), "拒否されたら、警告を出す");
    r.engine.refresh_notification_status();
    assert_eq!(
        r.log.messages(Level::Warn).len(),
        1,
        "警告のログは 1 回だけ"
    );
    r.notifier.set_authorized(true);
    r.engine.refresh_notification_status();
    assert!(!r.engine.notifications_off(), "許可に戻れば、警告を消す");
}

#[test]
fn ut_7_08_a_failing_notifier_does_not_stop_playback() {
    let mut r = Rig::started(5, "/a.wav");
    r.notifier.set_fail(true);
    r.advance(15);
    assert_eq!(r.engine.state(), State::Running);
    assert_eq!(r.play_times(), vec![5, 10, 15]);
}

// ---- 9 章: ログ ----

fn entry(date: Date, msg: &str) -> Entry {
    Entry {
        at: DateTime::new(date, 12, 0, 0),
        level: Level::Info,
        message: msg.to_string(),
    }
}

#[test]
fn ut_9_06_old_logs_are_removed_at_launch() {
    let mut log = MemoryLog::new();
    log.record(entry(Date::new(2026, 11, 18), "old"));
    log.record(entry(Date::new(2026, 11, 19), "edge"));
    let r = rig_with(Settings::default(), &[], log);
    let msgs: Vec<String> = r.log.entries(None).into_iter().map(|e| e.message).collect();
    assert!(!msgs.contains(&"old".to_string()));
    assert!(msgs.contains(&"edge".to_string()));
}

#[test]
fn ut_9_07_logs_are_purged_when_the_date_changes() {
    let mut log = MemoryLog::new();
    log.record(entry(Date::new(2026, 11, 19), "edge"));
    let mut r = rig_with(Settings::default(), &[], log);
    // 時刻の変更でも、日付が変わらなければ消えない。
    r.wall.advance_secs(3600);
    r.engine.tick();
    assert!(r.log.entries(None).iter().any(|e| e.message == "edge"));
    // 日付が変わった時点で、30 日を超えたログが消える。
    r.wall.set(DateTime::new(Date::new(2026, 12, 19), 0, 0, 1));
    r.engine.tick();
    assert!(!r.log.entries(None).iter().any(|e| e.message == "edge"));
}

#[test]
fn ut_9_02_events_are_recorded_with_details() {
    let mut r = Rig::started(5, "/a.wav");
    r.advance(5);
    r.player.remove_file("/a.wav");
    r.advance(5);
    let info = r.log.messages(Level::Info);
    assert!(info.iter().any(|m| m.contains("起動")));
    assert!(info.iter().any(|m| m.contains("開始")));
    assert!(
        info.iter()
            .any(|m| m.contains("再生しました") && m.contains("a.wav"))
    );
    let errors = r.log.messages(Level::Error);
    assert!(
        errors[0].contains("E1") && errors[0].contains("/a.wav"),
        "{}",
        errors[0]
    );
}

// ---- 追加: UT-7-02、UT-7-05、UT-7-09、UT-7-11、UT-9-01 ----

#[test]
fn ut_7_02_time_notation_in_notifications() {
    // 発火時刻 09:05:03、23:59:59、00:00:00 が、24 時間表記・ゼロ埋めで本文に入る。
    for (h, m, sec, expected) in [
        (9, 5, 3, "09:05:03"),
        (23, 59, 59, "23:59:59"),
        (0, 0, 0, "00:00:00"),
    ] {
        let start = DateTime::new(Date::new(2026, 12, 18), h, m, sec);
        let mut r = rig_at(start, Settings::default(), &["USB DAC"], MemoryLog::new());
        r.configure(5, "/a.wav");
        r.engine.start().unwrap();
        r.advance(5);
        let n1 = &r.notifier.sent()[0];
        let expected_fire = start.add_secs(5).time_string();
        assert!(
            n1.body.contains(&format!("（{expected_fire}）")),
            "{}",
            n1.body
        );
        assert_eq!(start.time_string(), expected);
    }
}

#[test]
fn ut_7_05_w1_and_errors_are_kept_with_distinct_identifiers() {
    // W1、E1 を同じ起動の中で起こし、E6 も続けて起こす（デバイスは 2 台。1 台を抜く）。
    let mut r = rig_with(
        Settings::default(),
        &["USB DAC", "内蔵スピーカー"],
        MemoryLog::new(),
    );
    r.configure(5, "/a.wav");
    r.engine.set_device(DeviceChoice::Named("USB DAC".into()));
    r.engine.start().unwrap();
    r.devices.unplug("USB DAC");
    r.engine.on_devices_changed(); // W1
    r.player.remove_file("/a.wav");
    r.advance(5); // E1
    report_already_running(
        &mut r.notifier.clone(),
        &mut r.log.clone(),
        &r.wall.clone(),
        "e6-token",
    );
    let sent = r.notifier.sent();
    assert_eq!(
        sent.iter().map(|n| n.kind).collect::<Vec<_>>(),
        vec![Kind::W1, Kind::E1, Kind::E6]
    );
    let ids: std::collections::HashSet<_> = sent.iter().map(|n| n.identifier.clone()).collect();
    assert_eq!(ids.len(), 3, "識別子はすべて異なる");
}

#[test]
fn ut_7_05_identifiers_do_not_collide_across_launches() {
    let make = |hour| {
        let start = DateTime::new(Date::new(2026, 12, 18), hour, 0, 0);
        let mut r = rig_at(start, Settings::default(), &["USB DAC"], MemoryLog::new());
        r.configure(5, "/a.wav");
        r.player.remove_file("/a.wav");
        r.engine.start().unwrap_err(); // E1
        r.notifier.sent()[0].identifier.clone()
    };
    assert_ne!(make(9), make(10), "起動し直しても、前の通知を置き換えない");
}

#[test]
fn ut_7_09_each_error_notifies_exactly_once_and_stops_the_timer() {
    // E1〜E5 をそれぞれ起こす。E3 は、再生が終わらないまま次の発火を迎える。
    type Cause = fn(&mut Rig);
    let cases: Vec<(Cause, Kind)> = vec![
        (|r| r.player.remove_file("/a.wav"), Kind::E1),
        (
            |r| r.player.add_broken_file("/a.wav", "壊れている"),
            Kind::E2,
        ),
        (|r| r.player.set_hold(true), Kind::E3),
        (|r| r.devices.set(&[]), Kind::E4),
        (
            |r| {
                r.player
                    .fail_next_play(PlayError::Other("内部エラー".into()))
            },
            Kind::E5,
        ),
    ];
    for (cause, kind) in cases {
        let mut r = Rig::started(5, "/a.wav");
        if kind == Kind::E3 {
            r.advance(5); // 最初の再生（N1）
            cause(&mut r);
            r.advance(5);
        } else {
            cause(&mut r);
            r.advance(5);
        }
        assert_eq!(r.engine.state(), State::Error(kind), "{kind:?}");
        let errors: Vec<Kind> = r
            .notifier
            .sent_kinds()
            .into_iter()
            .filter(|k| k.is_error())
            .collect();
        assert_eq!(errors, vec![kind], "{kind:?}");
        r.advance(60);
        let errors: Vec<Kind> = r
            .notifier
            .sent_kinds()
            .into_iter()
            .filter(|k| k.is_error())
            .collect();
        assert_eq!(errors, vec![kind], "停止後に通知が増えない ({kind:?})");
    }
}

#[test]
fn ut_7_11_e6_does_not_touch_the_running_instance() {
    let mut r = Rig::started(10, "/a.wav");
    r.advance(4);
    let status = r.engine.status_text();
    let settings = r.engine.settings().clone();
    report_already_running(
        &mut r.notifier.clone(),
        &mut r.log.clone(),
        &r.wall.clone(),
        "second",
    );
    assert_eq!(r.engine.state(), State::Running);
    assert_eq!(r.engine.status_text(), status);
    assert_eq!(*r.engine.settings(), settings);
    r.advance(6);
    assert_eq!(r.play_times(), vec![10], "稼働中の側は、そのまま発火する");
}

#[test]
fn ut_9_01_an_entry_has_time_level_and_message() {
    let r = rig();
    let entries = r.log.entries(None);
    assert!(!entries.is_empty());
    let first = &entries[0];
    assert_eq!(first.at, start_of_day());
    assert_eq!(first.level, Level::Info);
    assert!(!first.message.is_empty());
}
