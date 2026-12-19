//! 通知バナー（SPEC 7）。macOS の `UserNotifications` を使う。
//!
//! `UNUserNotificationCenter` は、`.app`（バンドル ID を持つアプリ）として起動していないと
//! 使えず、素のバイナリから呼ぶと異常終了する。そのため、バンドルの外では
//! [`SystemNotifier::new`] がエラーを返す。実際の通知の確認は、`.app` を作ってから行う
//! （TEST_SPEC MT-7-01〜05）。
//!
//! - 前面のアプリの通知も、バナーとして表示する（メニューバーのアプリは、設定画面を開くと前面になる）。
//! - 通知をクリックしたときは、通知の識別子をチャネルに送る。エラー通知なら、ログ画面を開く。

use crate::notify::{Notification, Notifier, NotifyError};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNNotificationSettings, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

/// 通知の権限の状態。
const UNKNOWN: u8 = 0;
const GRANTED: u8 = 1;
const DENIED: u8 = 2;

/// エラー通知の識別子か（クリックでログ画面を開く対象）。
pub fn is_error_identifier(identifier: &str) -> bool {
    let rest = identifier.strip_prefix("macalarm.").unwrap_or("");
    rest.starts_with('e') && rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
}

struct DelegateIvars {
    clicks: Mutex<Sender<String>>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MacAlarmNotificationDelegate"]
    #[ivars = DelegateIvars]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        /// アプリが前面にあっても、バナーを表示する。
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler
                .call((UNNotificationPresentationOptions::Banner
                    | UNNotificationPresentationOptions::List,));
        }

        /// 通知がクリックされた。
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let identifier = response.notification().request().identifier().to_string();
            if let Ok(clicks) = self.ivars().clicks.lock() {
                let _ = clicks.send(identifier);
            }
            handler.call(());
        }
    }
);

impl NotificationDelegate {
    fn new(clicks: Sender<String>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(DelegateIvars {
            clicks: Mutex::new(clicks),
        });
        // SAFETY: `NSObject` の `init` を呼ぶだけである。
        unsafe { msg_send![super(this), init] }
    }
}

/// 本番の通知器。
pub struct SystemNotifier {
    center: Retained<UNUserNotificationCenter>,
    /// 通知センターが弱い参照でしか持たないため、ここで保持する。
    _delegate: Retained<NotificationDelegate>,
    state: Arc<AtomicU8>,
}

// SAFETY: `UNUserNotificationCenter` は、どのスレッドからも使えると文書化されている。
// デリゲートの中身は、`Mutex` で守っている。
unsafe impl Send for SystemNotifier {}

impl SystemNotifier {
    /// 通知器を作り、権限の状態を問い合わせる。`.app` として起動していなければ、エラー。
    ///
    /// 通知がクリックされると、その通知の識別子が `clicks` に送られる。
    pub fn new(clicks: Sender<String>) -> Result<Self, NotifyError> {
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return Err(NotifyError(
                "アプリとして起動していないため、通知を使えません".to_string(),
            ));
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let delegate = NotificationDelegate::new(clicks);
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        let notifier = SystemNotifier {
            center,
            _delegate: delegate,
            state: Arc::new(AtomicU8::new(UNKNOWN)),
        };
        notifier.refresh_status();
        Ok(notifier)
    }

    /// 初回の起動で、通知の許可を求める。結果は、あとで `is_authorized` に反映される。
    pub fn request_authorization(&self) {
        let state = Arc::clone(&self.state);
        let block = RcBlock::new(move |granted: objc2::runtime::Bool, error: *mut NSError| {
            // SAFETY: 渡されるのは、有効な `NSError` か null である。
            if let Some(error) = unsafe { error.as_ref() } {
                eprintln!(
                    "通知の許可を求められませんでした: {}",
                    error.localizedDescription()
                );
            }
            state.store(
                if granted.as_bool() { GRANTED } else { DENIED },
                Ordering::SeqCst,
            );
        });
        self.center
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert,
                &block,
            );
    }

    /// 許可か拒否かが決まっているか（許可の確認に、まだ答えていなければ `false`）。
    pub fn is_determined(&self) -> bool {
        self.state.load(Ordering::SeqCst) != UNKNOWN
    }

    /// システム設定での変更を反映するため、権限の状態を問い合わせ直す。
    pub fn refresh_status(&self) {
        let state = Arc::clone(&self.state);
        let block = RcBlock::new(move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: コールバックの間は、有効な参照である。
            let status = unsafe { settings.as_ref() }.authorizationStatus();
            let new = if status == UNAuthorizationStatus::Authorized
                || status == UNAuthorizationStatus::Provisional
            {
                GRANTED
            } else if status == UNAuthorizationStatus::NotDetermined {
                UNKNOWN
            } else {
                DENIED
            };
            state.store(new, Ordering::SeqCst);
        });
        self.center
            .getNotificationSettingsWithCompletionHandler(&block);
    }
}

impl Notifier for SystemNotifier {
    /// 拒否されていなければ、送れるものとして扱う（未確定の間も送ってみる）。
    fn is_authorized(&self) -> bool {
        self.state.load(Ordering::SeqCst) != DENIED
    }

    fn send(&mut self, notification: &Notification) -> Result<(), NotifyError> {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notification.title));
        content.setBody(&NSString::from_str(&notification.body));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&notification.identifier),
            &content,
            None,
        );
        let block = RcBlock::new(|error: *mut NSError| {
            // SAFETY: 渡されるのは、有効な `NSError` か null である。
            if let Some(error) = unsafe { error.as_ref() } {
                eprintln!("通知を送れませんでした: {}", error.localizedDescription());
            }
        });
        self.center
            .addNotificationRequest_withCompletionHandler(&request, Some(&block));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn error_identifiers_are_recognised() {
        assert!(is_error_identifier("macalarm.e1.20261218T090000-1"));
        assert!(is_error_identifier("macalarm.e6.1234-x"));
        assert!(!is_error_identifier("macalarm.n1"));
        assert!(!is_error_identifier("macalarm.w1.20261218T090000-2"));
        assert!(!is_error_identifier("other.e1.x"));
    }

    /// バンドルの外では、異常終了せずにエラーを返す。
    #[test]
    fn refuses_to_start_outside_an_app_bundle() {
        let (tx, _rx) = channel();
        assert!(SystemNotifier::new(tx).is_err());
    }
}
