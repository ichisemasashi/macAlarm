//! スリープ・復帰・画面ロック・解除の検知のテスト。
//!
//! 分散通知は、メインスレッドの実行ループに届く。通常のテストの仕組みは、別のスレッドで
//! テストを動かすため、メインスレッドで動かす専用の仕組み（`harness = false`）にしている。

use macalarm::system_events::{SCREEN_LOCKED, SCREEN_UNLOCKED, SystemEvent, SystemEventObserver};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{NSDate, NSDistributedNotificationCenter, NSRunLoop, NSString};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// 実行ループを回しながら、出来事が届くのを待つ。
fn collect(rx: &Receiver<SystemEvent>, want: usize) -> Vec<SystemEvent> {
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got = Vec::new();
    while got.len() < want && Instant::now() < deadline {
        NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.05));
        while let Ok(e) = rx.try_recv() {
            got.push(e);
        }
    }
    got
}

/// 分散通知を、自分で送る。
fn post_distributed(name: &str) {
    let center = NSDistributedNotificationCenter::defaultCenter();
    // SAFETY: 有効な名前を渡し、`object` と `userInfo` は `None` である。
    unsafe {
        center.postNotificationName_object_userInfo_deliverImmediately(
            &NSString::from_str(name),
            None,
            None,
            true,
        );
    }
}

/// スリープと復帰は、`NSWorkspace` の通知センターに、同じ名前の通知を送って再現する。
/// （実際にスリープさせる確認は、MT-3-02 で行う。）
fn sleep_and_wake_notifications_are_received() {
    let (tx, rx) = channel();
    let _observer = SystemEventObserver::start(tx);
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: 有効な通知名を渡し、`object` は `None` である。
    unsafe {
        center.postNotificationName_object(NSWorkspaceWillSleepNotification, None);
        center.postNotificationName_object(NSWorkspaceDidWakeNotification, None);
    }
    assert_eq!(collect(&rx, 2), vec![SystemEvent::Sleep, SystemEvent::Wake]);
}

/// 画面ロックと解除は、分散通知を自分で送って再現する。
/// （実際にロックする確認は、MT-3-03 で行う。）
fn lock_and_unlock_notifications_are_received() {
    let (tx, rx) = channel();
    let _observer = SystemEventObserver::start(tx);
    post_distributed(SCREEN_LOCKED);
    assert_eq!(collect(&rx, 1), vec![SystemEvent::Lock]);
    post_distributed(SCREEN_UNLOCKED);
    assert_eq!(collect(&rx, 1), vec![SystemEvent::Unlock]);
}

fn nothing_is_received_after_the_observer_is_dropped() {
    let (tx, rx) = channel();
    drop(SystemEventObserver::start(tx));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: 有効な通知名を渡し、`object` は `None` である。
    unsafe { center.postNotificationName_object(NSWorkspaceWillSleepNotification, None) };
    post_distributed(SCREEN_LOCKED);
    assert!(collect(&rx, 1).is_empty());
}

fn main() {
    let tests: [(&str, fn()); 3] = [
        (
            "sleep_and_wake_notifications_are_received",
            sleep_and_wake_notifications_are_received,
        ),
        (
            "lock_and_unlock_notifications_are_received",
            lock_and_unlock_notifications_are_received,
        ),
        (
            "nothing_is_received_after_the_observer_is_dropped",
            nothing_is_received_after_the_observer_is_dropped,
        ),
    ];
    let mut failed = 0;
    for (name, test) in tests {
        match std::panic::catch_unwind(test) {
            Ok(()) => println!("test {name} ... ok"),
            Err(_) => {
                println!("test {name} ... FAILED");
                failed += 1;
            }
        }
    }
    println!(
        "test result: {}. {} passed; {} failed",
        if failed == 0 { "ok" } else { "FAILED" },
        tests.len() - failed,
        failed
    );
    if failed > 0 {
        std::process::exit(1);
    }
}
