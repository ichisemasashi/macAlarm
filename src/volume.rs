//! 音量（SPEC 6）。範囲は 0〜100 の整数。

pub const MAX_PERCENT: u8 = 100;
pub const DEFAULT_PERCENT: u8 = 100;

/// 範囲外の数値は 0〜100 に丸める。
pub fn clamp_percent(value: i64) -> u8 {
    value.clamp(0, i64::from(MAX_PERCENT)) as u8
}

/// 数値入力欄の文字列を音量にする。数値でなければ `None`（直前の値のままにする）。
pub fn parse_input(text: &str) -> Option<u8> {
    let value: i128 = text.trim().parse().ok()?;
    Some(value.clamp(0, i128::from(MAX_PERCENT)) as u8)
}

/// 再生ゲイン。0 で無音、100 で最大（1.0）。システム音量とは独立に、ここだけで決める。
pub fn gain(percent: u8) -> f32 {
    f32::from(percent.min(MAX_PERCENT)) / f32::from(MAX_PERCENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ut_6_01_clamps_out_of_range_values() {
        let got: Vec<u8> = [-1, 0, 50, 100, 101].map(clamp_percent).to_vec();
        assert_eq!(got, vec![0, 0, 50, 100, 100]);
    }

    #[test]
    fn ut_6_02_rejects_non_numbers() {
        assert_eq!(parse_input("abc"), None);
        assert_eq!(parse_input(""), None);
        assert_eq!(parse_input("5a"), None);
        assert_eq!(parse_input(" 42 "), Some(42));
        assert_eq!(parse_input("-5"), Some(0));
        assert_eq!(parse_input("1000"), Some(100));
        assert_eq!(parse_input("99999999999999999999999999"), Some(100));
    }

    #[test]
    fn ut_6_03_gain_follows_volume() {
        assert_eq!(gain(0), 0.0);
        assert_eq!(gain(100), 1.0);
        assert!(gain(50) > gain(0) && gain(50) < gain(100));
        assert!(gain(51) > gain(50));
    }
}
