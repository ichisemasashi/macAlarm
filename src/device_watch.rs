//! 出力デバイスの増減の通知（SPEC 4 章）。
//!
//! デバイスの一覧は、取るたびに全デバイスの対応形式を CoreAudio に問い合わせるため、
//! 数秒おきに取り直すと待機中の CPU を使う（TEST_SPEC MT-3-09）。
//! そこで、CoreAudio の変更通知を受け取り、変わったときだけ一覧を取り直す。

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// `AudioObjectPropertyAddress`。
#[repr(C)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

type Listener = extern "C" fn(u32, u32, *const PropertyAddress, *mut c_void) -> i32;

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectAddPropertyListener(
        object: u32,
        address: *const PropertyAddress,
        listener: Listener,
        client_data: *mut c_void,
    ) -> i32;
    fn AudioObjectRemovePropertyListener(
        object: u32,
        address: *const PropertyAddress,
        listener: Listener,
        client_data: *mut c_void,
    ) -> i32;
}

/// `kAudioObjectSystemObject`。
const SYSTEM_OBJECT: u32 = 1;
/// `kAudioHardwarePropertyDevices`（`'dev#'`）。
const PROPERTY_DEVICES: u32 = 0x6465_7623;
/// `kAudioObjectPropertyScopeGlobal`（`'glob'`）。
const SCOPE_GLOBAL: u32 = 0x676c_6f62;
/// `kAudioObjectPropertyElementMain`。
const ELEMENT_MAIN: u32 = 0;

static ADDRESS: PropertyAddress = PropertyAddress {
    selector: PROPERTY_DEVICES,
    scope: SCOPE_GLOBAL,
    element: ELEMENT_MAIN,
};

/// CoreAudio のスレッドから呼ばれる。印を立てるだけにする。
extern "C" fn on_devices_changed(
    _object: u32,
    _count: u32,
    _addresses: *const PropertyAddress,
    client_data: *mut c_void,
) -> i32 {
    // SAFETY: `client_data` は `DeviceWatcher::start` が渡した `Arc<AtomicBool>` で、
    // 登録を外す（`Drop`）まで解放されない。
    let flag = unsafe { &*client_data.cast::<AtomicBool>() };
    flag.store(true, Ordering::Release);
    0
}

/// デバイスの増減を受け取っている間だけ存在する。
pub struct DeviceWatcher {
    changed: Arc<AtomicBool>,
}

impl DeviceWatcher {
    /// 通知の登録に失敗したときは `None`。呼び出し側は、定期的な取り直しで代える。
    pub fn start() -> Option<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let client_data = Arc::as_ptr(&changed).cast::<c_void>().cast_mut();
        // SAFETY: `ADDRESS` は有効で、`client_data` は `changed` が生きている間（`Drop` まで）有効。
        let status = unsafe {
            AudioObjectAddPropertyListener(
                SYSTEM_OBJECT,
                &raw const ADDRESS,
                on_devices_changed,
                client_data,
            )
        };
        (status == 0).then_some(DeviceWatcher { changed })
    }

    /// 前に呼んでから、デバイスが増減したか。呼ぶと印を下ろす。
    pub fn take_changed(&self) -> bool {
        self.changed.swap(false, Ordering::AcqRel)
    }
}

impl Drop for DeviceWatcher {
    fn drop(&mut self) {
        let client_data = Arc::as_ptr(&self.changed).cast::<c_void>().cast_mut();
        // SAFETY: `start` で登録したものと同じ引数。外してから `changed` が解放される。
        unsafe {
            AudioObjectRemovePropertyListener(
                SYSTEM_OBJECT,
                &raw const ADDRESS,
                on_devices_changed,
                client_data,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_and_starts_unchanged() {
        let watcher = DeviceWatcher::start().expect("通知を登録できる");
        assert!(!watcher.take_changed());
    }

    #[test]
    fn the_callback_marks_the_flag_and_taking_clears_it() {
        let watcher = DeviceWatcher::start().unwrap();
        let data = Arc::as_ptr(&watcher.changed).cast::<c_void>().cast_mut();
        assert_eq!(
            on_devices_changed(SYSTEM_OBJECT, 0, std::ptr::null(), data),
            0
        );
        assert!(watcher.take_changed());
        assert!(!watcher.take_changed(), "取ったら下りる");
    }
}
