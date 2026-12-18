//! 時計。経過時間用と、現在時刻（壁時計）用の 2 つに分ける。
//!
//! - 経過時間の時計は、システムの時刻設定に影響されず、スリープ中は止まる（SPEC 3.1、11）。
//! - 現在時刻は、メニューや通知に出す時刻と、ログの日付にだけ使う。発火の判定には使わない。

use crate::datetime::DateTime;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 経過時間の時計。単調に進み、スリープ中は止まる。
pub trait ElapsedClock: Send {
    /// 任意の起点からの経過時間。
    fn now(&self) -> Duration;
}

/// 現在時刻（現地時間）。
pub trait WallClock: Send {
    fn now(&self) -> DateTime;
}

/// 本番の経過時間の時計。
///
/// macOS の `Instant` は `CLOCK_UPTIME_RAW` を使うため、スリープ中は止まるはずである。
/// 実機のスリープで確かめる（TEST_SPEC MT-3-02）。
pub struct SystemElapsedClock {
    origin: Instant,
}

impl SystemElapsedClock {
    pub fn new() -> Self {
        SystemElapsedClock {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemElapsedClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ElapsedClock for SystemElapsedClock {
    fn now(&self) -> Duration {
        self.origin.elapsed()
    }
}

/// 自由に進められる偽の経過時間の時計。複製した時計は、同じ時刻を共有する。
#[derive(Clone, Default)]
pub struct FakeElapsedClock {
    nanos: Arc<AtomicU64>,
}

impl FakeElapsedClock {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn advance(&self, by: Duration) {
        self.nanos.fetch_add(by.as_nanos() as u64, Ordering::SeqCst);
    }

    pub fn advance_secs(&self, secs: u64) {
        self.advance(Duration::from_secs(secs));
    }
}

impl ElapsedClock for FakeElapsedClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.nanos.load(Ordering::SeqCst))
    }
}

/// 自由に動かせる偽の現在時刻。複製した時計は、同じ時刻を共有する。
#[derive(Clone)]
pub struct FakeWallClock {
    now: Arc<Mutex<DateTime>>,
}

impl FakeWallClock {
    pub fn new(start: DateTime) -> Self {
        FakeWallClock {
            now: Arc::new(Mutex::new(start)),
        }
    }

    pub fn set(&self, to: DateTime) {
        *self.now.lock().unwrap() = to;
    }

    pub fn advance_secs(&self, secs: u64) {
        let mut now = self.now.lock().unwrap();
        *now = now.add_secs(secs);
    }

    /// 現在時刻を戻す（時刻の変更の再現用）。
    pub fn rewind_secs(&self, secs: u64) {
        let mut now = self.now.lock().unwrap();
        let total = i64::from(now.secs_of_day) - secs as i64;
        let days = total.div_euclid(86_400);
        *now = DateTime {
            date: now.date.add_days(days),
            secs_of_day: total.rem_euclid(86_400) as u32,
        };
    }
}

impl WallClock for FakeWallClock {
    fn now(&self) -> DateTime {
        *self.now.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datetime::Date;

    #[test]
    fn fake_elapsed_clock_is_shared_between_clones() {
        let a = FakeElapsedClock::new();
        let b = a.clone();
        a.advance_secs(5);
        assert_eq!(b.now(), Duration::from_secs(5));
    }

    #[test]
    fn fake_wall_clock_moves_forward_and_back() {
        let start = DateTime::new(Date::new(2026, 12, 18), 0, 30, 0);
        let c = FakeWallClock::new(start);
        c.rewind_secs(3600);
        assert_eq!(c.now().date, Date::new(2026, 12, 17));
        assert_eq!(c.now().time_string(), "23:30:00");
        c.advance_secs(3600);
        assert_eq!(c.now(), start);
    }

    #[test]
    fn system_clock_does_not_go_backwards() {
        let c = SystemElapsedClock::new();
        let a = c.now();
        let b = c.now();
        assert!(b >= a);
    }
}
