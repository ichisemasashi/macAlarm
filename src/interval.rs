//! 間隔 `t` の入力（時・分・秒）と、`a` の再生時間との関係の検証（SPEC 2.2、3.4）。

use std::fmt;
use std::time::Duration;

/// 時・分・秒で入力された間隔。時は上限なし、分と秒は 0〜59。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hms {
    pub hours: u64,
    pub minutes: u8,
    pub seconds: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntervalError {
    /// 分が 0〜59 の範囲外。
    MinutesOutOfRange,
    /// 秒が 0〜59 の範囲外。
    SecondsOutOfRange,
    /// すべて 0。
    Zero,
    /// 秒に直すと扱える範囲を超える。
    TooLarge,
}

impl fmt::Display for IntervalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            IntervalError::MinutesOutOfRange => "分は 0〜59 で入力してください。",
            IntervalError::SecondsOutOfRange => "秒は 0〜59 で入力してください。",
            IntervalError::Zero => "間隔は 1 秒以上にしてください。",
            IntervalError::TooLarge => "間隔が大きすぎます。",
        })
    }
}

impl std::error::Error for IntervalError {}

impl Hms {
    /// 範囲を確かめて作る。範囲外なら、受け付けない（呼び出し側は直前の値を保つ）。
    pub fn new(hours: u64, minutes: u64, seconds: u64) -> Result<Self, IntervalError> {
        if minutes > 59 {
            return Err(IntervalError::MinutesOutOfRange);
        }
        if seconds > 59 {
            return Err(IntervalError::SecondsOutOfRange);
        }
        let hms = Hms {
            hours,
            minutes: minutes as u8,
            seconds: seconds as u8,
        };
        match hms.total_secs() {
            None => Err(IntervalError::TooLarge),
            Some(0) => Err(IntervalError::Zero),
            Some(_) => Ok(hms),
        }
    }

    /// 秒に正規化する。桁あふれする場合は `None`。
    pub fn total_secs(&self) -> Option<u64> {
        self.hours
            .checked_mul(3600)?
            .checked_add(u64::from(self.minutes) * 60 + u64::from(self.seconds))
    }

    /// 秒から、時・分・秒に分ける。
    pub fn from_secs(total: u64) -> Self {
        Hms {
            hours: total / 3600,
            minutes: ((total % 3600) / 60) as u8,
            seconds: (total % 60) as u8,
        }
    }
}

/// 間隔 `t` が、音声の再生時間より長いか（`t` ＞ 再生時間。等しい場合は不可）。
pub fn is_longer_than(interval_secs: u64, audio: Duration) -> bool {
    Duration::from_secs(interval_secs) > audio
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ut_2_06_normalizes_to_seconds() {
        assert_eq!(Hms::new(1, 2, 3).unwrap().total_secs(), Some(3723));
        assert_eq!(Hms::new(0, 0, 59).unwrap().total_secs(), Some(59));
        assert_eq!(Hms::new(100, 0, 0).unwrap().total_secs(), Some(360_000));
    }

    #[test]
    fn ut_2_07_boundaries() {
        assert!(Hms::new(0, 59, 59).is_ok());
        assert_eq!(Hms::new(0, 60, 0), Err(IntervalError::MinutesOutOfRange));
        assert_eq!(Hms::new(0, 0, 60), Err(IntervalError::SecondsOutOfRange));
        assert!(Hms::new(0, 0, 1).is_ok());
        assert!(Hms::new(99_999, 0, 0).is_ok());
    }

    #[test]
    fn ut_2_08_all_zero_is_rejected() {
        assert_eq!(Hms::new(0, 0, 0), Err(IntervalError::Zero));
        assert!(!IntervalError::Zero.to_string().is_empty());
    }

    #[test]
    fn huge_hours_do_not_overflow() {
        assert_eq!(Hms::new(u64::MAX, 0, 0), Err(IntervalError::TooLarge));
    }

    #[test]
    fn from_secs_round_trips() {
        for total in [1, 59, 60, 3599, 3600, 3723, 360_000, 315_360_000] {
            assert_eq!(Hms::from_secs(total).total_secs(), Some(total));
        }
    }

    #[test]
    fn ut_3_07_lower_bound_with_one_second_audio() {
        let audio = Duration::from_millis(1000);
        assert!(!is_longer_than(0, audio));
        assert!(!is_longer_than(1, audio));
        assert!(is_longer_than(2, audio));
    }

    #[test]
    fn ut_3_08_fractional_audio_length() {
        let audio = Duration::from_millis(2500);
        assert!(!is_longer_than(2, audio));
        assert!(is_longer_than(3, audio));
    }

    #[test]
    fn ut_3_09_no_upper_limit() {
        let ten_years = 10 * 365 * 86_400;
        assert!(is_longer_than(ten_years, Duration::from_secs(1)));
    }
}
