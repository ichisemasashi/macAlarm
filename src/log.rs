//! ログ（SPEC 9）。区分、保持期間、絞り込み、消去。

use crate::datetime::{Date, DateTime};
use std::sync::{Arc, Mutex};

/// 保持期間（日）。今日を含めて 30 日分。
pub const RETENTION_DAYS: i64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Level {
    Info,
    Warn,
    Error,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Info => "情報",
            Level::Warn => "警告",
            Level::Error => "エラー",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub at: DateTime,
    pub level: Level,
    pub message: String,
}

/// `date` のログを、`today` の時点で残すか。今日を含めて 30 日分を残す。
pub fn is_retained(date: Date, today: Date) -> bool {
    today.to_days() - date.to_days() < RETENTION_DAYS
}

/// ログの保存先。
pub trait LogStore: Send {
    fn record(&mut self, entry: Entry);
    /// 保持期間を過ぎたログを消す。
    fn purge(&mut self, today: Date);
    /// 区分で絞り込む。`None` はすべて。
    fn entries(&self, level: Option<Level>) -> Vec<Entry>;
    fn clear(&mut self);
}

/// メモリ上のログ。複製したものは、内容を共有する（テストで中身を確かめるため）。
#[derive(Clone, Default)]
pub struct MemoryLog {
    inner: Arc<Mutex<Vec<Entry>>>,
}

impl MemoryLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn messages(&self, level: Level) -> Vec<String> {
        self.entries(Some(level))
            .into_iter()
            .map(|e| e.message)
            .collect()
    }

    pub fn len(&self) -> usize {
        self.inner.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl LogStore for MemoryLog {
    fn record(&mut self, entry: Entry) {
        self.inner.lock().unwrap().push(entry);
    }

    fn purge(&mut self, today: Date) {
        self.inner
            .lock()
            .unwrap()
            .retain(|e| is_retained(e.at.date, today));
    }

    fn entries(&self, level: Option<Level>) -> Vec<Entry> {
        self.inner
            .lock()
            .unwrap()
            .iter()
            .filter(|e| level.is_none_or(|l| e.level == l))
            .cloned()
            .collect()
    }

    fn clear(&mut self) {
        self.inner.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(date: Date, level: Level, msg: &str) -> Entry {
        Entry {
            at: DateTime::new(date, 12, 0, 0),
            level,
            message: msg.to_string(),
        }
    }

    /// UT-9-03: 今日を 12/18 として、境界の日を確かめる。
    #[test]
    fn ut_9_03_retention_boundaries() {
        let today = Date::new(2026, 12, 18);
        assert!(is_retained(Date::new(2026, 12, 18), today));
        assert!(is_retained(Date::new(2026, 12, 1), today));
        assert!(
            is_retained(Date::new(2026, 11, 19), today),
            "今日を含めて 30 日目"
        );
        assert!(!is_retained(Date::new(2026, 11, 18), today), "31 日目");
        assert!(!is_retained(Date::new(2026, 11, 17), today));
    }

    #[test]
    fn ut_9_03_purge_removes_only_expired_days() {
        let today = Date::new(2026, 12, 18);
        let mut log = MemoryLog::new();
        for d in [
            Date::new(2026, 12, 18),
            Date::new(2026, 12, 1),
            Date::new(2026, 11, 19),
            Date::new(2026, 11, 18),
            Date::new(2026, 11, 17),
        ] {
            log.record(entry(d, Level::Info, &d.to_string()));
        }
        log.purge(today);
        let left: Vec<String> = log.entries(None).into_iter().map(|e| e.message).collect();
        assert_eq!(left, vec!["2026-12-18", "2026-12-01", "2026-11-19"]);
    }

    #[test]
    fn ut_9_04_filters_by_level() {
        let d = Date::new(2026, 12, 18);
        let mut log = MemoryLog::new();
        log.record(entry(d, Level::Info, "i"));
        log.record(entry(d, Level::Warn, "w"));
        log.record(entry(d, Level::Error, "e"));
        assert_eq!(log.messages(Level::Warn), vec!["w"]);
        assert_eq!(log.entries(None).len(), 3);
    }

    #[test]
    fn ut_9_05_clear_empties_and_allows_new_records() {
        let d = Date::new(2026, 12, 18);
        let mut log = MemoryLog::new();
        log.record(entry(d, Level::Info, "i"));
        log.clear();
        assert!(log.is_empty());
        log.record(entry(d, Level::Info, "again"));
        assert_eq!(log.len(), 1);
    }
}
