//! ログのファイル保存（SPEC 9.1、11）。
//!
//! アプリが管理するフォルダの中に、日単位のファイル（`YYYY-MM-DD.log`）で保存する。
//! 1 行が 1 件で、`HH:mm:ss`、区分、内容をタブで区切る。内容の改行・タブ・`\` は
//! 退避して、1 行に収める。保存場所や形式は、利用者には見せない。

use crate::datetime::{Date, DateTime};
use crate::log::{Entry, Level, LogStore, is_retained};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub struct FileLogStore {
    dir: PathBuf,
}

fn level_code(level: Level) -> &'static str {
    match level {
        Level::Info => "info",
        Level::Warn => "warn",
        Level::Error => "error",
    }
}

fn level_from_code(code: &str) -> Option<Level> {
    match code {
        "info" => Some(Level::Info),
        "warn" => Some(Level::Warn),
        "error" => Some(Level::Error),
        _ => None,
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn parse_time(text: &str) -> Option<u32> {
    let mut parts = text.split(':');
    let h: u32 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let s: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || h > 23 || m > 59 || s > 59 {
        return None;
    }
    Some(h * 3600 + m * 60 + s)
}

fn parse_file_name(name: &str) -> Option<Date> {
    let stem = name.strip_suffix(".log")?;
    let mut parts = stem.split('-');
    let year: i32 = parts.next()?.parse().ok()?;
    let month: u8 = parts.next()?.parse().ok()?;
    let day: u8 = parts.next()?.parse().ok()?;
    if parts.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(Date::new(year, month, day))
}

impl FileLogStore {
    /// 保存先のフォルダを（なければ作って）使う。
    pub fn new(dir: impl Into<PathBuf>) -> io::Result<Self> {
        let dir = dir.into();
        fs::create_dir_all(&dir)?;
        Ok(FileLogStore { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path_for(&self, date: Date) -> PathBuf {
        self.dir.join(format!("{date}.log"))
    }

    /// 日付のファイルを、古い順に並べる。
    fn day_files(&self) -> Vec<(Date, PathBuf)> {
        let Ok(read) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut files: Vec<(Date, PathBuf)> = read
            .filter_map(Result::ok)
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                parse_file_name(&name).map(|d| (d, e.path()))
            })
            .collect();
        files.sort();
        files
    }
}

impl LogStore for FileLogStore {
    fn record(&mut self, entry: Entry) {
        let line = format!(
            "{}\t{}\t{}\n",
            entry.at.time_string(),
            level_code(entry.level),
            escape(&entry.message)
        );
        let result = OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path_for(entry.at.date))
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = result {
            // ログが書けなくても、アプリの動作は止めない。
            eprintln!("ログを書き込めませんでした: {e}");
        }
    }

    fn purge(&mut self, today: Date) {
        for (date, path) in self.day_files() {
            if !is_retained(date, today) {
                let _ = fs::remove_file(path);
            }
        }
    }

    fn entries(&self, level: Option<Level>) -> Vec<Entry> {
        let mut out = Vec::new();
        for (date, path) in self.day_files() {
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            for line in text.lines() {
                let mut fields = line.splitn(3, '\t');
                let (Some(time), Some(code), Some(message)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let (Some(secs), Some(lv)) = (parse_time(time), level_from_code(code)) else {
                    continue;
                };
                if level.is_some_and(|wanted| wanted != lv) {
                    continue;
                }
                out.push(Entry {
                    at: DateTime {
                        date,
                        secs_of_day: secs,
                    },
                    level: lv,
                    message: unescape(message),
                });
            }
        }
        out
    }

    fn clear(&mut self) {
        for (_, path) in self.day_files() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("macalarm-log-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn entry(date: Date, h: u32, level: Level, msg: &str) -> Entry {
        Entry {
            at: DateTime::new(date, h, 0, 0),
            level,
            message: msg.to_string(),
        }
    }

    /// IT-9-01: 書き込み、作り直して、読み直す。日単位で分かれている。
    #[test]
    fn it_9_01_round_trip_across_instances_and_split_by_day() {
        let dir = temp_dir("it-9-01");
        let d1 = Date::new(2026, 12, 17);
        let d2 = Date::new(2026, 12, 18);
        {
            let mut log = FileLogStore::new(&dir).unwrap();
            log.record(entry(d1, 23, Level::Info, "前日"));
            log.record(entry(d2, 9, Level::Warn, "W1: 切り替え"));
            log.record(entry(d2, 10, Level::Error, "E1: 見つからない"));
        }
        let log = FileLogStore::new(&dir).unwrap();
        let all = log.entries(None);
        assert_eq!(
            all.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(),
            vec!["前日", "W1: 切り替え", "E1: 見つからない"]
        );
        assert_eq!(all[1].at, DateTime::new(d2, 9, 0, 0));
        assert!(dir.join("2026-12-17.log").is_file());
        assert!(dir.join("2026-12-18.log").is_file());
        assert_eq!(log.entries(Some(Level::Error)).len(), 1);
    }

    #[test]
    fn multi_line_and_special_characters_survive() {
        let dir = temp_dir("escape");
        let mut log = FileLogStore::new(&dir).unwrap();
        let msg = "1 行目\n2 行目\t\\タブと円記号\\n\r";
        log.record(entry(Date::new(2026, 12, 18), 9, Level::Info, msg));
        assert_eq!(log.entries(None)[0].message, msg);
    }

    #[test]
    fn purge_removes_whole_expired_days() {
        let dir = temp_dir("purge");
        let mut log = FileLogStore::new(&dir).unwrap();
        for d in [
            Date::new(2026, 12, 18),
            Date::new(2026, 11, 19),
            Date::new(2026, 11, 18),
        ] {
            log.record(entry(d, 9, Level::Info, &d.to_string()));
        }
        log.purge(Date::new(2026, 12, 18));
        assert!(!dir.join("2026-11-18.log").exists());
        assert!(dir.join("2026-11-19.log").exists());
        assert_eq!(log.entries(None).len(), 2);
    }

    #[test]
    fn clear_removes_everything_and_logging_continues() {
        let dir = temp_dir("clear");
        let mut log = FileLogStore::new(&dir).unwrap();
        log.record(entry(Date::new(2026, 12, 18), 9, Level::Info, "a"));
        log.clear();
        assert!(log.entries(None).is_empty());
        log.record(entry(Date::new(2026, 12, 18), 9, Level::Info, "b"));
        assert_eq!(log.entries(None).len(), 1);
    }

    #[test]
    fn broken_lines_and_unrelated_files_are_ignored() {
        let dir = temp_dir("broken");
        let log = FileLogStore::new(&dir).unwrap();
        fs::write(
            dir.join("2026-12-18.log"),
            "09:00:00\tinfo\tok\nゴミ\n99:99:99\tinfo\tx\n09:00:01\tbogus\tx\n",
        )
        .unwrap();
        fs::write(dir.join("notes.txt"), "x").unwrap();
        let all = log.entries(None);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].message, "ok");
    }
}
