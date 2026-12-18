//! ログイン時の自動起動（SPEC 8.1）。`SMAppService` で、macOS のログイン項目に登録する。
//!
//! 登録は、`.app` として起動しているときだけ成功する。実際の確認は、`.app` を作ってから
//! 行う（TEST_SPEC MT-8-02、MT-8-03。登録の有無は `sfltool dumpbtm` でも確かめられる）。

use objc2_service_management::{SMAppService, SMAppServiceStatus};

/// ログイン項目の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginItemStatus {
    /// 登録されていない。
    NotRegistered,
    /// 登録済みで、有効。
    Enabled,
    /// 登録したが、システム設定で利用者の承認が要る。
    RequiresApproval,
    /// アプリが見つからない（`.app` として起動していないなど）。
    NotFound,
}

impl LoginItemStatus {
    fn from(status: SMAppServiceStatus) -> Self {
        if status == SMAppServiceStatus::Enabled {
            LoginItemStatus::Enabled
        } else if status == SMAppServiceStatus::RequiresApproval {
            LoginItemStatus::RequiresApproval
        } else if status == SMAppServiceStatus::NotFound {
            LoginItemStatus::NotFound
        } else {
            LoginItemStatus::NotRegistered
        }
    }
}

/// 現在の状態。
pub fn status() -> LoginItemStatus {
    // SAFETY: 引数のない、通常の問い合わせである。
    let service = unsafe { SMAppService::mainAppService() };
    // SAFETY: 同上。
    LoginItemStatus::from(unsafe { service.status() })
}

/// 登録の有無。承認待ちも「登録済み」として扱う（利用者が設定を直せば有効になる）。
pub fn is_registered() -> bool {
    matches!(
        status(),
        LoginItemStatus::Enabled | LoginItemStatus::RequiresApproval
    )
}

/// 登録する（`on`）か、解除する。すでにその状態なら、何もしない。失敗したら、理由を返す。
pub fn set_registered(on: bool) -> Result<(), String> {
    if on == is_registered() {
        return Ok(());
    }
    // SAFETY: 引数のない、通常の呼び出しである。
    let service = unsafe { SMAppService::mainAppService() };
    // SAFETY: 同上。
    let result = unsafe {
        if on {
            service.registerAndReturnError()
        } else {
            service.unregisterAndReturnError()
        }
    };
    result.map_err(|e| e.localizedDescription().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `.app` の外では、異常終了せず、「登録されていない」か「見つからない」になる。
    /// 登録の成否は、`.app` を作ってから確かめる。
    #[test]
    fn outside_an_app_bundle_nothing_is_registered() {
        assert!(!is_registered());
        assert!(matches!(
            status(),
            LoginItemStatus::NotRegistered | LoginItemStatus::NotFound
        ));
        // 解除は、すでに解除されているので、何もせずに成功する。
        assert_eq!(set_registered(false), Ok(()));
    }
}
