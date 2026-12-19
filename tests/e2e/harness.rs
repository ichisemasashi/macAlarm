//! 実際のアプリを起動して確かめるための道具。
//!
//! テストごとに、一時フォルダ（ログ、通知の記録、ロックファイル）と、専用の設定の保存先を作る。
//! 開発中に動かしているアプリとは、保存先もロックファイルも共有しない。

use macalarm::defaults_store::UserDefaultsStore;
use macalarm::e2e::{
    ENV_AUTOSTART, ENV_DEFAULTS_SUITE, ENV_LOCK_PATH, ENV_LOG_DIR, ENV_NOTIFY_LOG, ENV_TODAY,
};
use macalarm::settings::{Settings, SettingsStore};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// アプリ、メニューの操作、録音は、同時に 1 つずつしか確かめられない。
static SERIAL: Mutex<()> = Mutex::new(());

pub fn serial() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// 送った通知の記録の 1 行。
#[derive(Clone, Debug)]
pub struct Sent {
    pub identifier: String,
    pub title: String,
    pub body: String,
}

pub struct Sandbox {
    pub dir: PathBuf,
    suite: String,
    today: Option<String>,
    autostart: bool,
}

impl Sandbox {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("macalarm-e2e-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("logs")).unwrap();
        let suite = format!(
            "com.ichisemasashi.macalarm.e2e.{}.{}",
            std::process::id(),
            name.replace('_', "-")
        );
        UserDefaultsStore::remove_suite(&suite);
        Sandbox {
            dir,
            suite,
            today: None,
            autostart: false,
        }
    }

    /// 今日の日付を差し替える（`YYYY-MM-DD`）。
    pub fn with_today(mut self, today: &str) -> Self {
        self.today = Some(today.to_string());
        self
    }

    /// 起動したら、保存した設定でタイマーを開始する（メニューを操作しない）。
    pub fn with_autostart(mut self) -> Self {
        self.autostart = true;
        self
    }

    pub fn log_dir(&self) -> PathBuf {
        self.dir.join("logs")
    }

    fn notify_log(&self) -> PathBuf {
        self.dir.join("notifications.tsv")
    }

    /// テスト用の音声ファイルを、この一時フォルダに複製する（消したり上書きしたりするため）。
    pub fn copy_fixture(&self, name: &str, as_name: &str) -> PathBuf {
        let to = self.dir.join(as_name);
        std::fs::copy(fixture(name), &to).unwrap();
        to
    }

    /// 起動する前に、設定を保存しておく。
    pub fn save_settings(&self, settings: &Settings) {
        let mut store = UserDefaultsStore::with_suite(&self.suite).expect("設定の保存先");
        store.save(settings);
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_macalarm"));
        cmd.env(ENV_DEFAULTS_SUITE, &self.suite)
            .env(ENV_LOG_DIR, self.log_dir())
            .env(ENV_NOTIFY_LOG, self.notify_log())
            .env(ENV_LOCK_PATH, self.dir.join("macalarm.lock"))
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Some(today) = &self.today {
            cmd.env(ENV_TODAY, today);
        }
        if self.autostart {
            cmd.env(ENV_AUTOSTART, "1");
        }
        cmd
    }

    /// 起動して、ログに起動の記録が出るまで待つ。
    pub fn launch(&self) -> Running {
        let child = self.command().spawn().expect("アプリを起動できません");
        let running = Running { child };
        assert!(
            self.wait_for_log("アプリを起動しました", Duration::from_secs(15)),
            "起動の記録が出ません"
        );
        running
    }

    pub fn log_text(&self) -> String {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.log_dir())
            .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        files
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "log"))
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .collect()
    }

    pub fn log_count(&self, needle: &str) -> usize {
        self.log_text().matches(needle).count()
    }

    pub fn wait_for_log(&self, needle: &str, timeout: Duration) -> bool {
        wait_until(timeout, || self.log_text().contains(needle))
    }

    pub fn notifications(&self) -> Vec<Sent> {
        let text = std::fs::read_to_string(self.notify_log()).unwrap_or_default();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.splitn(3, '\t');
                Some(Sent {
                    identifier: parts.next()?.to_string(),
                    title: parts.next()?.to_string(),
                    body: parts.next()?.to_string(),
                })
            })
            .collect()
    }

    pub fn log_files(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.log_dir())
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".log"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        UserDefaultsStore::remove_suite(&self.suite);
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 起動したアプリ。破棄すると終了させる。
pub struct Running {
    child: Child,
}

impl Running {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// 終わるのを、`timeout` まで待つ。終わらなければ `None`（終わらせる）。
pub fn wait_exit(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// ある時点の資源の使用量。
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    /// `ps` の CPU 使用率（%）。直近の数秒の平均。
    pub cpu_percent: f64,
    /// 起動してからの CPU 時間の合計。
    pub cpu_time: Duration,
    /// 物理フットプリント（アクティビティモニタの「メモリ」と同じ値）。
    pub footprint_bytes: u64,
    /// 起動してからの、物理フットプリントの最大。
    pub lifetime_max_footprint_bytes: u64,
}

pub fn usage(pid: u32) -> Option<Usage> {
    let out = Command::new("ps")
        .args(["-o", "%cpu=,time=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut parts = text.split_whitespace();
    let cpu_percent = parts.next()?.parse().ok()?;
    let cpu_time = parse_cpu_time(parts.next()?)?;

    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::zeroed();
    // SAFETY: `info` は `RUSAGE_INFO_V4` の大きさの領域で、成功したときだけ読む。
    let status = unsafe {
        libc::proc_pid_rusage(
            pid as libc::c_int,
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return None;
    }
    // SAFETY: 成功したので、書き込まれている。
    let info = unsafe { info.assume_init() };
    Some(Usage {
        cpu_percent,
        cpu_time,
        footprint_bytes: info.ri_phys_footprint,
        lifetime_max_footprint_bytes: info.ri_lifetime_max_phys_footprint,
    })
}

/// `ps` の `time`（`M:SS.ss` か `H:MM:SS.ss`）を読む。
fn parse_cpu_time(text: &str) -> Option<Duration> {
    let mut secs = 0.0;
    for part in text.split(':') {
        secs = secs * 60.0 + part.parse::<f64>().ok()?;
    }
    Some(Duration::from_secs_f64(secs))
}
