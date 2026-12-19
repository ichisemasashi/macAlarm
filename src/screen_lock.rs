//! 画面ロックの状態の問い合わせ（SPEC 3.3）。
//!
//! ロックと解除の分散通知（`com.apple.screenIsLocked` など）は、順序が入れ替わったり、
//! 届かなかったりすることがある（実機で、解除が届かず「ロック中」のままになった）。
//! そのため、アプリは通知ではなく、システムの現在の状態を定期的に問い合わせて判断する。

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::{NSDictionary, NSNumber, NSString};

unsafe extern "C" {
    /// 現在のセッションの情報。呼び出し側が解放する（`Create` の規則）。
    fn CGSessionCopyCurrentDictionary() -> *mut NSDictionary<NSString, AnyObject>;
}

/// 画面がロックされているか。セッションの情報を得られなければ `None`。
pub fn is_locked() -> Option<bool> {
    // SAFETY: 引数はなく、戻り値は所有権を渡される `NSDictionary` か null である。
    let raw = unsafe { CGSessionCopyCurrentDictionary() };
    // SAFETY: 上のとおり、`Create` の規則で所有権が渡される。
    let dict = unsafe { Retained::from_raw(raw) }?;
    let key = NSString::from_str("CGSSessionScreenIsLocked");
    // ロックされていないときは、この項目が存在しない。
    Some(
        dict.objectForKey(&key)
            .and_then(|value| value.downcast_ref::<NSNumber>().map(NSNumber::boolValue))
            .unwrap_or(false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テストを動かしている間は、画面を使っている（ロックされていない）。
    #[test]
    fn the_session_is_readable_and_unlocked_while_testing() {
        assert_eq!(is_locked(), Some(false));
    }
}
