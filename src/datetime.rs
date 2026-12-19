//! 日付と時刻。時刻の表示、ログの保持期間の判定に使う。
//!
//! 外部の crate には頼らず、グレゴリオ暦の計算を自前で行う。

use std::fmt;

/// 暦の上の日付（現地時間）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl Date {
    pub fn new(year: i32, month: u8, day: u8) -> Self {
        Date { year, month, day }
    }

    /// 1970-01-01 からの日数。
    pub fn to_days(self) -> i64 {
        let m = i64::from(self.month);
        let d = i64::from(self.day);
        let y = i64::from(self.year) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let mp = if m > 2 { m - 3 } else { m + 9 };
        let doy = (153 * mp + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// 1970-01-01 からの日数から、日付を求める。
    pub fn from_days(days: i64) -> Self {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = y + i64::from(m <= 2);
        Date {
            year: y as i32,
            month: m as u8,
            day: d as u8,
        }
    }

    pub fn add_days(self, days: i64) -> Self {
        Date::from_days(self.to_days() + days)
    }

    /// `YYYY-MM-DD` を読む。形が違う、または月・日が範囲外なら `None`。
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-');
        let year: i32 = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        Some(Date::new(year, month, day))
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

const SECS_PER_DAY: u64 = 86_400;

/// 現地時間の日付と時刻（秒単位）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub date: Date,
    /// その日の 0 時からの秒数（0〜86399）。
    pub secs_of_day: u32,
}

impl DateTime {
    pub fn new(date: Date, hour: u32, minute: u32, second: u32) -> Self {
        DateTime {
            date,
            secs_of_day: hour * 3600 + minute * 60 + second,
        }
    }

    /// 秒数を足した日時を返す。日付をまたぐ場合も正しく繰り上げる。
    pub fn add_secs(self, secs: u64) -> Self {
        let total = u64::from(self.secs_of_day) + secs;
        let days = total / SECS_PER_DAY;
        DateTime {
            date: self.date.add_days(days as i64),
            secs_of_day: (total % SECS_PER_DAY) as u32,
        }
    }

    /// 識別子に使う、記号や空白を含まない表記。例: `20261218T090503`。
    pub fn compact_string(&self) -> String {
        format!(
            "{:04}{:02}{:02}T{}",
            self.date.year,
            self.date.month,
            self.date.day,
            self.time_string().replace(':', "")
        )
    }

    /// 24 時間表記の `HH:mm:ss`。
    pub fn time_string(&self) -> String {
        let s = self.secs_of_day;
        format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60)
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.date, self.time_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_is_day_zero() {
        assert_eq!(Date::new(1970, 1, 1).to_days(), 0);
        assert_eq!(Date::from_days(0), Date::new(1970, 1, 1));
    }

    #[test]
    fn days_round_trip() {
        for days in (-800_000..800_000).step_by(37) {
            assert_eq!(Date::from_days(days).to_days(), days);
        }
    }

    #[test]
    fn month_and_year_boundaries() {
        assert_eq!(Date::new(2026, 12, 18).add_days(14), Date::new(2027, 1, 1));
        assert_eq!(
            Date::new(2026, 12, 18).add_days(-17),
            Date::new(2026, 12, 1)
        );
        assert_eq!(
            Date::new(2026, 12, 18).add_days(-28),
            Date::new(2026, 11, 20)
        );
    }

    #[test]
    fn leap_years() {
        assert_eq!(Date::new(2024, 2, 28).add_days(1), Date::new(2024, 2, 29));
        assert_eq!(Date::new(2026, 2, 28).add_days(1), Date::new(2026, 3, 1));
        assert_eq!(Date::new(2100, 2, 28).add_days(1), Date::new(2100, 3, 1));
        assert_eq!(Date::new(2000, 2, 28).add_days(1), Date::new(2000, 2, 29));
    }

    #[test]
    fn time_string_is_zero_padded() {
        let d = Date::new(2026, 12, 18);
        assert_eq!(DateTime::new(d, 9, 5, 3).time_string(), "09:05:03");
        assert_eq!(DateTime::new(d, 23, 59, 59).time_string(), "23:59:59");
        assert_eq!(DateTime::new(d, 0, 0, 0).time_string(), "00:00:00");
    }

    #[test]
    fn compact_string_has_no_separators() {
        let d = Date::new(2026, 12, 18);
        assert_eq!(
            DateTime::new(d, 9, 5, 3).compact_string(),
            "20261218T090503"
        );
    }

    #[test]
    fn add_secs_carries_into_the_next_day() {
        let t = DateTime::new(Date::new(2026, 12, 31), 23, 59, 30).add_secs(45);
        assert_eq!(t.date, Date::new(2027, 1, 1));
        assert_eq!(t.time_string(), "00:00:15");
    }

    #[test]
    fn add_secs_handles_ten_years() {
        let ten_years = 10 * 365 * 86_400;
        let t = DateTime::new(Date::new(2026, 12, 18), 0, 0, 0).add_secs(ten_years);
        assert_eq!(t.date, Date::new(2026, 12, 18).add_days(3650));
    }
}
