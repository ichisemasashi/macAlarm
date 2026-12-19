//! 出力デバイス（SPEC 4）。

use std::sync::{Arc, Mutex};

/// 選択された出力デバイス。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum DeviceChoice {
    /// システム既定（既定の選択）。
    #[default]
    System,
    /// 名前で指定したデバイス。
    Named(String),
}

impl DeviceChoice {
    pub fn label(&self) -> &str {
        match self {
            DeviceChoice::System => "システム既定",
            DeviceChoice::Named(name) => name,
        }
    }
}

/// 利用できるデバイスの一覧。
pub trait DeviceList: Send {
    /// 利用できるデバイスの名前（「システム既定」は含まない）。
    fn list(&self) -> Vec<String>;
}

/// 設定画面に出す選択肢。先頭は「システム既定」。
pub fn choices(devices: &dyn DeviceList) -> Vec<DeviceChoice> {
    let mut all = vec![DeviceChoice::System];
    all.extend(devices.list().into_iter().map(DeviceChoice::Named));
    all
}

/// 一覧と抜き差しを指定できる偽の一覧。複製したものは、内容を共有する。
#[derive(Clone, Default)]
pub struct FakeDeviceList {
    devices: Arc<Mutex<Vec<String>>>,
}

impl FakeDeviceList {
    pub fn new(devices: &[&str]) -> Self {
        FakeDeviceList {
            devices: Arc::new(Mutex::new(devices.iter().map(|s| s.to_string()).collect())),
        }
    }

    pub fn set(&self, devices: &[&str]) {
        *self.devices.lock().unwrap() = devices.iter().map(|s| s.to_string()).collect();
    }

    pub fn plug(&self, name: &str) {
        self.devices.lock().unwrap().push(name.to_string());
    }

    pub fn unplug(&self, name: &str) {
        self.devices.lock().unwrap().retain(|d| d != name);
    }
}

impl DeviceList for FakeDeviceList {
    fn list(&self) -> Vec<String> {
        self.devices.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ut_4_01_system_default_comes_first() {
        let list = FakeDeviceList::new(&["内蔵スピーカー", "USB DAC"]);
        let got = choices(&list);
        assert_eq!(got.len(), 3);
        assert_eq!(got[0], DeviceChoice::System);
        assert_eq!(got[0].label(), "システム既定");
        assert_eq!(DeviceChoice::default(), DeviceChoice::System);
    }

    #[test]
    fn ut_4_05_list_follows_plug_and_unplug() {
        let list = FakeDeviceList::new(&["A"]);
        list.plug("B");
        assert_eq!(choices(&list).len(), 3);
        list.unplug("A");
        assert_eq!(
            choices(&list),
            vec![DeviceChoice::System, DeviceChoice::Named("B".into())]
        );
    }
}
