//! macAlarm の中心となる処理。
//!
//! OS に依存しない部分（タイマー、検証、通知の文面、ログの保持など）を集めている。
//! OS とのやり取り（時計、再生、通知、設定の保存など）は、`clock`・`audio`・`notify`・
//! `settings`・`device`・`log` の各トレイトとして切り出してあり、テストでは偽の実装に
//! 差し替える（docs/TEST_SPEC.md の 4 章）。

#[cfg(target_os = "macos")]
pub mod app;
pub mod audio;
pub mod audio_out;
pub mod clock;
pub mod datetime;
pub mod decode;
#[cfg(target_os = "macos")]
pub mod defaults_store;
pub mod device;
#[cfg(target_os = "macos")]
pub mod device_watch;
pub mod e2e;
pub mod engine;
pub mod file_log;
pub mod interval;
pub mod log;
#[cfg(target_os = "macos")]
pub mod login_item;
pub mod notify;
#[cfg(target_os = "macos")]
pub mod screen_lock;
pub mod settings;
pub mod single_instance;
#[cfg(target_os = "macos")]
pub mod system_clock;
#[cfg(target_os = "macos")]
pub mod system_events;
#[cfg(target_os = "macos")]
pub mod system_notifier;
pub mod volume;
