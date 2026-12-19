//! 自動のシステムテスト（TEST_SPEC 7 章）。実際のアプリを起動して確かめる。
//!
//! ```text
//! cargo test --features e2e --test e2e -- --ignored
//! ```
//!
//! - メニューを操作するテスト（名前に `ui` を含む）は、ターミナルに「アクセシビリティ」の権限が要る。
//! - 録音するテスト（名前に `rec` を含む）は、「マイク」の権限と BlackHole 2ch が要る。
//! - 資源の測定（MT-3-09）は、`--release` を付けて実行する。既定で 10 分ずつ測る。
//!   `MACALARM_TEST_MEASURE_SECS` で短くできる。

mod harness;
mod record;
mod ui;

use harness::{Sandbox, serial, usage, wait_exit, wait_until};
use macalarm::device::DeviceChoice;
use macalarm::settings::{AudioFile, Settings};
use std::process::Command;
use std::time::{Duration, Instant};

fn settings(interval_secs: u64, audio: &std::path::Path, device: DeviceChoice) -> Settings {
    Settings {
        interval_secs: Some(interval_secs),
        audio: Some(AudioFile::new(audio)),
        device,
        ..Settings::default()
    }
}

fn blackhole() -> DeviceChoice {
    DeviceChoice::Named(record::BLACKHOLE.to_string())
}

fn measure_secs() -> u64 {
    std::env::var("MACALARM_TEST_MEASURE_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600)
}

// ---- 操作なしで確かめられるもの ----

/// MT-2-08（と IT-2-01）: 2 つ目は E6 を通知して、0 以外の終了コードで終わる。1 つ目は動き続ける。
#[test]
#[ignore]
fn mt_2_08_second_instance_exits_with_e6() {
    let _g = serial();
    let sb = Sandbox::new("second");
    let mut first = sb.launch();

    let started = Instant::now();
    let mut second = sb.command().spawn().unwrap();
    let status =
        wait_exit(&mut second, Duration::from_secs(5)).expect("2 つ目が 5 秒以内に終わらない");
    assert!(!status.success(), "2 つ目の終了コード: {status}");
    println!("2 つ目は {:?} で終了（{status}）", started.elapsed());

    assert!(first.is_alive(), "1 つ目は動き続ける");
    assert_eq!(sb.log_count("E6:"), 1, "ログに E6 が 1 回");
    let e6: Vec<_> = sb
        .notifications()
        .into_iter()
        .filter(|n| n.identifier.starts_with("macalarm.e6."))
        .collect();
    assert_eq!(e6.len(), 1, "E6 の通知が 1 回");
    assert_eq!(e6[0].title, "すでに起動しています");
}

/// MT-9-03: 今日の日付を差し替えて起動し、今日を含めて 30 日分だけが残ることを確かめる。
#[test]
#[ignore]
fn mt_9_03_old_logs_are_removed_at_startup() {
    let _g = serial();
    let sb = Sandbox::new("retention").with_today("2030-01-31");
    for name in [
        "2029-12-01.log",
        "2030-01-01.log",
        "2030-01-02.log",
        "2030-01-30.log",
    ] {
        std::fs::write(sb.log_dir().join(name), "00:00:00\tinfo\t古いログ\n").unwrap();
    }
    let _app = sb.launch();
    assert_eq!(
        sb.log_files(),
        vec!["2030-01-02.log", "2030-01-30.log", "2030-01-31.log"],
        "2030-01-02 が 30 日目。それより前は消える。起動の記録は差し替えた今日に入る"
    );
}

/// MT-2-06: Dock と ⌘+Tab に出ない種類（UIElement）で動く。
#[test]
#[ignore]
fn mt_2_06_runs_as_a_ui_element() {
    let _g = serial();
    let sb = Sandbox::new("uielement");
    let app = sb.launch();
    let mut info = String::new();
    let found = wait_until(Duration::from_secs(5), || {
        let out = Command::new("lsappinfo")
            .args(["info", &app.pid().to_string()])
            .output()
            .unwrap();
        info = String::from_utf8_lossy(&out.stdout).into_owned();
        info.contains("type=\"")
    });
    assert!(found, "lsappinfo に出ない: {info}");
    assert!(info.contains("type=\"UIElement\""), "種類: {info}");
}

/// MT-3-09（停止中）: 画面を閉じて待機しているときの CPU とメモリ。
#[test]
#[ignore]
fn mt_3_09_idle_resources_while_stopped() {
    let _g = serial();
    let sb = Sandbox::new("idle-stopped");
    let app = sb.launch();
    assert_idle_resources(app.pid(), "停止中", &|| 0);
}

/// 10 秒ごとの区間の CPU 使用率（CPU 時間の増え方 ÷ 経過時間）と、物理フットプリントが、
/// どれも基準未満であること（TEST_SPEC 7.2 MT-3-09）。山が出たときに原因を調べやすいよう、
/// 1% 以上の時刻と、CPU の期間の平均、起動直後を含めたフットプリントの最大も表示する。
///
/// 起動してから最初の再生を含む区間は、CPU の判定から外す（SPEC 3.6）。macOS が音声部品を
/// 初めて読み込む処理（約 0.1 秒の CPU 時間）を含み、アプリの側では減らせないため。
/// 外した区間は、値を表示する。`plays` は、これまでの再生の回数。
fn assert_idle_resources(pid: u32, label: &str, plays: &dyn Fn() -> usize) {
    if cfg!(debug_assertions) {
        panic!(
            "MT-3-09 は、配布するものと同じ最適化のビルドで測ります。`cargo test --release` で実行してください"
        );
    }
    // 起動直後の負荷を避けて、少し待ってから測る。
    std::thread::sleep(Duration::from_secs(5));
    let period = Duration::from_secs(measure_secs());
    let begin = Instant::now();
    let first = usage(pid).expect("測れませんでした");
    let mut last = first;
    let mut last_at = begin;
    let mut max_cpu = 0.0_f64;
    let mut max_footprint = first.footprint_bytes;
    let mut footprints = vec![first.footprint_bytes];
    let mut played = plays();
    loop {
        std::thread::sleep(Duration::from_secs(10).min(period));
        let Some(now) = usage(pid) else { break };
        let at = Instant::now();
        // `ps` の %cpu は、減衰しながら平均する見積もりで、短い山を大きく見せる（実際の約 5 倍に
        // なることがある）。そのため、区間ごとの CPU 時間の増え方から、実際の使用率を求める。
        let window =
            (now.cpu_time - last.cpu_time).as_secs_f64() / (at - last_at).as_secs_f64() * 100.0;
        let first_playback = played == 0 && plays() > 0;
        played = plays();
        if window >= 1.0 || now.cpu_percent >= 1.0 || first_playback {
            println!(
                "{label}: {:?} 時点の区間の CPU {window:.2}%（参考: ps の値 {}%）{}",
                begin.elapsed(),
                now.cpu_percent,
                if first_playback {
                    "。最初の再生を含むため、判定から外す"
                } else {
                    ""
                }
            );
        }
        if !first_playback {
            max_cpu = max_cpu.max(window);
        }
        max_footprint = max_footprint.max(now.footprint_bytes);
        footprints.push(now.footprint_bytes);
        last = now;
        last_at = at;
        if begin.elapsed() >= period {
            break;
        }
    }
    let mb = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let elapsed = begin.elapsed().as_secs_f64();
    let average = (last.cpu_time - first.cpu_time).as_secs_f64() / elapsed * 100.0;
    let series: Vec<String> = footprints
        .iter()
        .map(|b| format!("{:.0}", mb(*b)))
        .collect();
    println!(
        "{label}: フットプリント（MB、10 秒ごと）: {}",
        series.join(" ")
    );
    println!(
        "{label}: {elapsed:.0} 秒、CPU 最大 {max_cpu:.2}%（平均 {average:.2}%）、メモリ最大 {:.1} MB（起動直後を含む最大 {:.1} MB）",
        mb(max_footprint),
        mb(last.lifetime_max_footprint_bytes)
    );
    assert!(max_cpu < 1.0, "{label} の CPU: {max_cpu:.2}%");
    assert!(
        mb(max_footprint) < 100.0,
        "{label} のメモリ: {:.1} MB",
        mb(max_footprint)
    );
}

// ---- メニューの操作が要るもの（アクセシビリティの権限） ----

/// MT-2-01: メニューの項目。「今すぐ再生」はない。
#[test]
#[ignore]
fn mt_2_01_ui_menu_items() {
    let _g = serial();
    let sb = Sandbox::new("menu");
    let app = sb.launch();
    let items = ui::menu_items(app.pid()).expect("メニューを読めません（アクセシビリティの権限）");
    println!("メニュー: {items:?}");
    assert!(
        items[0].starts_with("状態: 停止中"),
        "先頭は状態: {items:?}"
    );
    for name in ["開始", "停止", "設定…", "ログ…", "終了"] {
        assert!(items.iter().any(|i| i == name), "{name} がない: {items:?}");
    }
    assert!(
        !items.iter().any(|i| i.contains("今すぐ")),
        "今すぐ再生はない"
    );
}

/// MT-3-09（稼働中）: `t` = 60 秒で稼働させて、待機中の CPU とメモリを測る。
/// 測定にメニューの操作は要らないため、起動時に自動で開始する（メニューの開始は MT-3-01 などで確かめる）。
#[test]
#[ignore]
fn mt_3_09_idle_resources_while_running() {
    let _g = serial();
    let sb = Sandbox::new("idle-running").with_autostart();
    let audio = sb.copy_fixture("tone-1s.wav", "tone.wav");
    sb.save_settings(&settings(60, &audio, blackhole()));
    let app = sb.launch();
    assert!(sb.wait_for_log("タイマーを開始しました", Duration::from_secs(5)));
    assert_idle_resources(app.pid(), "稼働中", &|| sb.log_count("再生しました"));
}

/// MT-3-06: 稼働中に音声ファイルを消すと、次の発火で E1 になって止まる。
#[test]
#[ignore]
fn mt_3_06_ui_deleted_file_is_e1() {
    let _g = serial();
    let sb = Sandbox::new("deleted");
    let audio = sb.copy_fixture("tone-1s.wav", "tone.wav");
    sb.save_settings(&settings(3, &audio, blackhole()));
    let app = sb.launch();
    ui::click_menu(app.pid(), "開始").expect("開始を選べません");
    assert!(
        sb.wait_for_log("再生しました", Duration::from_secs(6)),
        "1 回目が鳴らない"
    );
    std::fs::remove_file(&audio).unwrap();
    assert!(
        sb.wait_for_log("E1:", Duration::from_secs(6)),
        "E1 にならない"
    );
    let e1 = sb
        .notifications()
        .into_iter()
        .filter(|n| n.identifier.starts_with("macalarm.e1."))
        .count();
    assert_eq!(e1, 1, "E1 の通知が 1 回");
    let plays = sb.log_count("再生しました");
    std::thread::sleep(Duration::from_secs(4));
    assert_eq!(
        sb.log_count("再生しました"),
        plays,
        "止まったあとは鳴らない"
    );
}

/// MT-3-05: 稼働中に、音声ファイルを `t` より長い音声で上書きすると、重なって E3 で止まる。
#[test]
#[ignore]
fn mt_3_05_ui_replaced_file_overlaps_with_e3() {
    let _g = serial();
    let sb = Sandbox::new("replaced");
    let audio = sb.copy_fixture("tone-1s.wav", "tone.wav");
    sb.save_settings(&settings(3, &audio, blackhole()));
    let app = sb.launch();
    ui::click_menu(app.pid(), "開始").expect("開始を選べません");
    assert!(
        sb.wait_for_log("再生しました", Duration::from_secs(6)),
        "1 回目が鳴らない"
    );
    std::fs::copy(harness::fixture("tone-long.wav"), &audio).unwrap();
    assert!(
        sb.wait_for_log("E3:", Duration::from_secs(10)),
        "E3 にならない"
    );
    let e3: Vec<_> = sb
        .notifications()
        .into_iter()
        .filter(|n| n.identifier.starts_with("macalarm.e3."))
        .collect();
    assert_eq!(e3.len(), 1, "E3 の通知が 1 回");
    assert!(
        e3[0].body.contains("間隔 3 秒 ／ 音声 10.0 秒"),
        "E3 の本文: {}",
        e3[0].body
    );
}

// ---- 録音が要るもの（マイクの権限と BlackHole） ----

/// MT-3-01: `t` = 5 秒で、鳴り始めが予定から 1 秒以内に収まる。
#[test]
#[ignore]
fn mt_3_01_ui_rec_fires_on_schedule() {
    let _g = serial();
    let sb = Sandbox::new("schedule");
    let audio = sb.copy_fixture("tone-1s.wav", "tone.wav");
    sb.save_settings(&settings(5, &audio, blackhole()));
    let app = sb.launch();
    let recorder = record::Recorder::start().expect("BlackHole から録音できません");

    ui::click_menu(app.pid(), "開始").expect("開始を選べません");
    let clicked = recorder.started().elapsed();
    std::thread::sleep(Duration::from_millis(5_000 * 4 + 1_500));
    let onsets = recorder.onsets();
    println!("開始の操作: {clicked:?}、鳴り始め: {onsets:?}");
    assert!(
        recorder.peak() > 0.01,
        "無音でした（マイクの権限を確認してください）"
    );
    assert!(onsets.len() >= 4, "4 回以上鳴るはず: {onsets:?}");

    // 予定は、開始の時刻から 5 秒ごと。メニューの操作の遅れを含めて、1 回目で起点を合わせる。
    let origin = onsets[0].as_secs_f64() - 5.0;
    assert!(
        (origin - clicked.as_secs_f64()).abs() < 1.5,
        "1 回目は開始の約 5 秒後: 起点 {origin}、操作 {clicked:?}"
    );
    for (k, at) in onsets.iter().enumerate() {
        let expected = origin + 5.0 * (k + 1) as f64;
        let drift = at.as_secs_f64() - expected;
        assert!(drift.abs() < 1.0, "{} 回目のずれ {drift:.3} 秒", k + 1);
    }
}
