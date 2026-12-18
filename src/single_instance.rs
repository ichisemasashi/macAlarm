//! 多重起動の検出（SPEC 2.3）。
//!
//! ロックファイルに排他ロック（`flock`）をかける。プロセスが終われば、異常終了でも
//! OS がロックを外すため、ファイルが残っていても次回の起動を妨げない。

use crate::clock::WallClock;
use crate::log::{Entry, Level, LogStore};
use crate::notify::{Message, Notification, Notifier, identifier_for};
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::Path;

#[derive(Debug)]
pub enum LockError {
    /// すでに別のプロセスが持っている。
    AlreadyRunning,
    Io(io::Error),
}

/// 取得したロック。破棄すると外れる。
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(LockError::Io)?;
        }
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(LockError::Io)?;
        match file.try_lock() {
            Ok(()) => Ok(InstanceLock { _file: file }),
            Err(TryLockError::WouldBlock) => Err(LockError::AlreadyRunning),
            Err(TryLockError::Error(e)) => Err(LockError::Io(e)),
        }
    }
}

/// 2 つ目の起動が失敗したときの処理。E6 を通知し、ログに記録する。
///
/// すでに動いている側には、何もしない（タイマーも画面も変えない）。
///
/// `token` は通知の識別子に入れる、起動ごとに異なる値（プロセス番号と時刻など）。
/// E6 は置き換えずに残すため、毎回異なる値を渡す。
pub fn report_already_running(
    notifier: &mut dyn Notifier,
    log: &mut dyn LogStore,
    wall: &dyn WallClock,
    token: &str,
) {
    let message = Message::AlreadyRunning;
    let kind = message.kind();
    let _ = notifier.send(&Notification {
        kind,
        identifier: identifier_for(kind, token),
        title: message.title(),
        body: message.body(),
    });
    log.record(Entry {
        at: wall.now(),
        level: Level::Error,
        message: "E6: すでに起動しているため、2 つ目の起動を終了しました".to_string(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::FakeWallClock;
    use crate::datetime::{Date, DateTime};
    use crate::log::MemoryLog;
    use crate::notify::{FakeNotifier, Kind};

    fn temp_lock_path(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("macalarm-test-{}-{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("instance.lock")
    }

    #[test]
    fn ut_2_09_second_acquire_fails_until_the_first_is_dropped() {
        let path = temp_lock_path("ut-2-09");
        let first = InstanceLock::acquire(&path).expect("1 つ目は取得できる");
        assert!(matches!(
            InstanceLock::acquire(&path),
            Err(LockError::AlreadyRunning)
        ));
        drop(first);
        // 他のテストが子プロセスを起動する瞬間は、その子がファイルを一時的に引き継ぎ、
        // ロックの解放が少し遅れることがある。短い時間だけ待って、取得し直す。
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let reacquired = loop {
            if InstanceLock::acquire(&path).is_ok() {
                break true;
            }
            if std::time::Instant::now() > deadline {
                break false;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(reacquired, "1 つ目の終了後は取得できる");
    }

    #[test]
    fn ut_2_10_a_stale_lock_file_does_not_block_startup() {
        let path = temp_lock_path("ut-2-10");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"12345").unwrap();
        assert!(InstanceLock::acquire(&path).is_ok());
    }

    #[test]
    fn ut_2_11_reports_e6_and_logs_it() {
        let notifier = FakeNotifier::new();
        let log = MemoryLog::new();
        let wall = FakeWallClock::new(DateTime::new(Date::new(2026, 12, 18), 9, 0, 0));
        report_already_running(&mut notifier.clone(), &mut log.clone(), &wall, "1-a");
        report_already_running(&mut notifier.clone(), &mut log.clone(), &wall, "2-b");
        assert_eq!(notifier.sent_kinds(), vec![Kind::E6, Kind::E6]);
        let sent = notifier.sent();
        assert_ne!(sent[0].identifier, sent[1].identifier, "E6 は置き換えない");
        assert_eq!(log.messages(Level::Error).len(), 2);
        assert!(log.messages(Level::Error)[0].starts_with("E6"));
    }
}
