//! 本番の時計（macOS）。
//!
//! - 経過時間は `CLOCK_UPTIME_RAW` で測る。システムの時刻設定に影響されず、スリープ中は
//!   止まる（SPEC 3.1）。標準の `Instant` に頼らず、この性質を直接指定する。
//! - 現在時刻は、現地時間をそのまま読む。

use crate::clock::{ElapsedClock, WallClock};
use crate::datetime::{Date, DateTime};
use std::time::Duration;

unsafe extern "C" {
    /// `<time.h>`（macOS 10.12 以降）。指定した時計の値を、ナノ秒で返す。
    fn clock_gettime_nsec_np(clock_id: libc::clockid_t) -> u64;
}

/// スリープ中は止まる、経過時間の時計。
#[derive(Default)]
pub struct UptimeClock;

impl UptimeClock {
    pub fn new() -> Self {
        UptimeClock
    }
}

impl ElapsedClock for UptimeClock {
    fn now(&self) -> Duration {
        // SAFETY: 引数は有効な定数で、副作用はない。
        let nanos = unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) };
        Duration::from_nanos(nanos)
    }
}

/// システムの現在時刻（現地時間）。
#[derive(Default)]
pub struct LocalClock;

impl LocalClock {
    pub fn new() -> Self {
        LocalClock
    }
}

impl WallClock for LocalClock {
    fn now(&self) -> DateTime {
        // SAFETY: `localtime_r` は、渡した `tm` にだけ書き込む。
        let tm = unsafe {
            let t = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&t, &mut tm);
            tm
        };
        DateTime::new(
            Date::new(tm.tm_year + 1900, (tm.tm_mon + 1) as u8, tm.tm_mday as u8),
            tm.tm_hour as u32,
            tm.tm_min as u32,
            tm.tm_sec as u32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn uptime_clock_advances_with_real_time() {
        let c = UptimeClock::new();
        let a = c.now();
        std::thread::sleep(Duration::from_millis(50));
        let b = c.now();
        let d = b - a;
        assert!(
            d >= Duration::from_millis(50) && d < Duration::from_millis(500),
            "{d:?}"
        );
    }

    /// `date` コマンドの結果と、1 秒程度の誤差で一致する。
    #[test]
    fn local_clock_matches_the_date_command() {
        let out = Command::new("date")
            .arg("+%Y-%m-%d %H:%M:%S")
            .output()
            .unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let ours = LocalClock::new().now();
        let (d, t) = text.trim().split_once(' ').unwrap();
        let theirs_date: Vec<u32> = d.split('-').map(|p| p.parse().unwrap()).collect();
        let theirs_time: Vec<u32> = t.split(':').map(|p| p.parse().unwrap()).collect();
        let theirs = DateTime::new(
            Date::new(
                theirs_date[0] as i32,
                theirs_date[1] as u8,
                theirs_date[2] as u8,
            ),
            theirs_time[0],
            theirs_time[1],
            theirs_time[2],
        );
        let diff = (ours.date.to_days() - theirs.date.to_days()) * 86_400
            + i64::from(ours.secs_of_day)
            - i64::from(theirs.secs_of_day);
        assert!(diff.abs() <= 2, "{ours} と {theirs} の差が大きい");
    }
}
