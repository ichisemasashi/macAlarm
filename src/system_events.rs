//! スリープ・復帰・画面ロック・解除の検知（SPEC 3.3、11）。
//!
//! - スリープと復帰は、`NSWorkspace` の通知（`WillSleep` / `DidWake`）で受ける。
//! - 画面ロックと解除は、分散通知（`com.apple.screenIsLocked` / `screenIsUnlocked`）で受ける。
//!
//! 通知は、メインスレッドの実行ループ（`eframe` のイベントループ）が回っている間に届く。
//! 受けた出来事は、チャネルに積む。
//!
//! 動作の確認は、メインスレッドで動かす専用のテスト（`tests/system_events.rs`）で行う。
//! 通常のテストは別のスレッドで動くため、分散通知が届かない。

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{
    NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNotificationName,
    NSObjectProtocol, NSString,
};
use std::ptr::NonNull;
use std::sync::mpsc::Sender;

/// システムの出来事。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    Sleep,
    Wake,
    Lock,
    Unlock,
}

/// 分散通知の名前（画面ロック）。
pub const SCREEN_LOCKED: &str = "com.apple.screenIsLocked";
/// 分散通知の名前（画面ロックの解除）。
pub const SCREEN_UNLOCKED: &str = "com.apple.screenIsUnlocked";

type Token = (
    Retained<NSNotificationCenter>,
    Retained<ProtocolObject<dyn NSObjectProtocol>>,
);

/// 登録した観測。破棄すると、登録を外す。
pub struct SystemEventObserver {
    tokens: Vec<Token>,
}

fn observe(
    center: &Retained<NSNotificationCenter>,
    name: &NSNotificationName,
    sender: &Sender<SystemEvent>,
    event: SystemEvent,
) -> Token {
    let sender = sender.clone();
    let block = RcBlock::new(move |_notification: NonNull<NSNotification>| {
        // 受け取る側がなくなっていても、何もしない。
        let _ = sender.send(event);
    });
    // SAFETY: 名前と、安全に呼べるブロックを渡している。`queue` は `None`（通知を送った
    // スレッドで呼ばれる）で、ブロックは `Sender`（`Send` かつ `Sync`）だけを持つ。
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
    };
    (center.clone(), observer)
}

impl SystemEventObserver {
    /// 観測を始める。出来事は `sender` に送られる。
    pub fn start(sender: Sender<SystemEvent>) -> Self {
        let mut tokens = Vec::new();

        let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: AppKit が定義した、有効な通知名である。
        let (will_sleep, did_wake) = unsafe {
            (
                NSWorkspaceWillSleepNotification,
                NSWorkspaceDidWakeNotification,
            )
        };
        tokens.push(observe(&workspace, will_sleep, &sender, SystemEvent::Sleep));
        tokens.push(observe(&workspace, did_wake, &sender, SystemEvent::Wake));

        let distributed: Retained<NSNotificationCenter> =
            NSDistributedNotificationCenter::defaultCenter().into_super();
        tokens.push(observe(
            &distributed,
            &NSString::from_str(SCREEN_LOCKED),
            &sender,
            SystemEvent::Lock,
        ));
        tokens.push(observe(
            &distributed,
            &NSString::from_str(SCREEN_UNLOCKED),
            &sender,
            SystemEvent::Unlock,
        ));

        SystemEventObserver { tokens }
    }
}

impl Drop for SystemEventObserver {
    fn drop(&mut self) {
        for (center, observer) in self.tokens.drain(..) {
            let object: &AnyObject = observer.as_ref();
            // SAFETY: `observer` は、この `center` に登録したものである。
            unsafe { center.removeObserver(object) };
        }
    }
}
