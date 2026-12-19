//! アプリ本体。メニューバー、設定画面、ログ画面を持ち、エンジンとつなぐ（SPEC 2）。
//!
//! 構成（docs/SPEC.md 11.1 の試作の方針に従う）:
//! - `eframe` が回すイベントループの上で、`tray-icon` のメニューバー項目が動く。
//! - タイマー（`Engine::tick`）とシステムの出来事の受け渡しは、別スレッドで回す。
//!   画面がすべて閉じていても止まらない。
//! - 設定画面（ルートのウィンドウ）は、閉じても終了せず、隠すだけにする。終了はメニューだけ。

use crate::audio_out::{CpalDevices, CpalPlayer};
use crate::clock::WallClock;
use crate::defaults_store::UserDefaultsStore;
use crate::device::{self, DeviceChoice, DeviceList};
use crate::e2e::{Overrides, RecordingNotifier, ShiftedWallClock};
use crate::engine::{Deps, Engine, Problem, State};
use crate::file_log::FileLogStore;
use crate::interval::{Hms, IntervalError};
use crate::log::{Entry, Level, LogStore};
use crate::login_item;
use crate::notify::{Notification, Notifier, NotifyError};
use crate::settings::{AudioFile, SettingsStore};
use crate::single_instance::{InstanceLock, LockError, report_already_running};
use crate::system_clock::{LocalClock, UptimeClock};
use crate::system_events::{SystemEvent, SystemEventObserver};
use crate::system_notifier::SystemNotifier;
use eframe::egui;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
use objc2_foundation::{MainThreadMarker, NSDate, NSRunLoop};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

const ICON_STOPPED: &[u8] = include_bytes!("../assets/icons/menubar/menubar-stopped@2x.png");
const ICON_RUNNING: &[u8] = include_bytes!("../assets/icons/menubar/menubar-running@2x.png");
const ICON_ERROR: &[u8] = include_bytes!("../assets/icons/menubar/menubar-error@2x.png");
const JP_FONT: &str = "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc";

const ID_START: &str = "start";
const ID_STOP: &str = "stop";
const ID_SETTINGS: &str = "settings";
const ID_LOG: &str = "log";
const ID_QUIT: &str = "quit";

/// タイマーを確かめる間隔。発火の精度（1 秒以内）に対して十分に短くする。
const TICK_INTERVAL: Duration = Duration::from_millis(250);
/// 通知の権限を確かめ直す間隔。設定画面を開いている間は、デバイスの一覧もこの間隔で取り直す。
const SLOW_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// デバイスの増減を CoreAudio の通知で受け取れているときの、念のための取り直しの間隔。
/// 一覧の取得は CPU を使うため（TEST_SPEC MT-3-09）、通知がない限り頻繁には行わない。
const DEVICE_SAFETY_RECHECK_INTERVAL: Duration = Duration::from_secs(60);

/// 保存先と時計・通知器の選び方。通常は本番の値で、`e2e` feature のビルドだけ
/// 環境変数で差し替えられる（TEST_SPEC 4.1）。
pub struct Config {
    pub log_dir: PathBuf,
    pub lock_path: PathBuf,
    overrides: Overrides,
}

impl Config {
    /// 本番の保存先は `~/Library/Application Support/macAlarm/` の下。
    pub fn load() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let base = home.join("Library/Application Support/macAlarm");
        let overrides = Overrides::from_env();
        Config {
            log_dir: overrides
                .log_dir
                .clone()
                .unwrap_or_else(|| base.join("logs")),
            lock_path: overrides
                .lock_path
                .clone()
                .unwrap_or_else(|| base.join("macalarm.lock")),
            overrides,
        }
    }

    fn wall_clock(&self) -> Box<dyn WallClock> {
        match self.overrides.today {
            Some(today) => Box::new(ShiftedWallClock::new(LocalClock::new(), today)),
            None => Box::new(LocalClock::new()),
        }
    }

    fn settings_store(&self) -> Box<dyn SettingsStore> {
        if let Some(suite) = &self.overrides.defaults_suite {
            match UserDefaultsStore::with_suite(suite) {
                Some(store) => return Box::new(store),
                None => eprintln!("設定の保存先を作れません: {suite}"),
            }
        }
        Box::new(UserDefaultsStore::standard())
    }

    /// `inner` は本物の通知器。`.app` の外で使えないときは `None`。
    fn notifier(&self, inner: Option<Box<dyn Notifier>>) -> Box<dyn Notifier> {
        match (&self.overrides.notify_log, inner) {
            (Some(path), inner) => Box::new(RecordingNotifier::new(inner, path.clone())),
            (None, Some(inner)) => inner,
            (None, None) => Box::new(UnavailableNotifier),
        }
    }
}

type SharedEngine = Arc<Mutex<Engine>>;

fn lock(engine: &SharedEngine) -> MutexGuard<'_, Engine> {
    engine.lock().unwrap_or_else(|e| e.into_inner())
}

/// `.app` の外（`cargo run` など）では通知を使えない。そのときの代わりの通知器。
struct UnavailableNotifier;

impl Notifier for UnavailableNotifier {
    fn is_authorized(&self) -> bool {
        false
    }
    fn send(&mut self, _notification: &Notification) -> Result<(), NotifyError> {
        Ok(())
    }
}

/// 実行ループを、しばらく回す（通知の送信など、非同期の処理を終わらせるため）。
fn pump(duration: Duration) {
    let until = NSDate::dateWithTimeIntervalSinceNow(duration.as_secs_f64());
    NSRunLoop::currentRunLoop().runUntilDate(&until);
}

/// 2 つ目の起動の処理（SPEC 2.3）。E6 を通知して、ログに記録し、すぐに終わる。
fn run_second_instance(config: &Config) -> i32 {
    let Some(mtm) = MainThreadMarker::new() else {
        return 1;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let (clicks, _unused) = channel();
    let wall = config.wall_clock();
    let token = format!("{}-{}", std::process::id(), wall.now().compact_string());
    let inner = SystemNotifier::new(clicks)
        .ok()
        .map(|n| Box::new(n) as Box<dyn Notifier>);
    let mut notifier = config.notifier(inner);
    match FileLogStore::new(&config.log_dir) {
        Ok(mut log) => report_already_running(&mut *notifier, &mut log, &*wall, &token),
        Err(_) => {
            let mut log = crate::log::MemoryLog::new();
            report_already_running(&mut *notifier, &mut log, &*wall, &token);
        }
    }
    // 通知は非同期で送られるため、終わるまで少し待つ。
    pump(Duration::from_millis(1_500));
    eprintln!("macAlarm はすでに起動しています。");
    2
}

/// アプリを起動する。戻り値は、プロセスの終了コード。
pub fn run() -> i32 {
    let config = Config::load();
    let instance_lock = match InstanceLock::acquire(&config.lock_path) {
        Ok(l) => l,
        Err(LockError::AlreadyRunning) => return run_second_instance(&config),
        Err(LockError::Io(e)) => {
            eprintln!("ロックファイルを使えません: {e}");
            return 1;
        }
    };

    let (tx, rx) = channel::<AppEvent>();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("macAlarm 設定")
            .with_inner_size([460.0, 430.0])
            .with_visible(false),
        event_loop_builder: Some(Box::new(|builder| {
            // Dock にアイコンを出さない（`.app` では `LSUIElement` も設定する）。
            builder.with_activation_policy(ActivationPolicy::Accessory);
        })),
        ..Default::default()
    };
    let result = eframe::run_native(
        "macAlarm",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, config, tx, rx)))),
    );
    drop(instance_lock);
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("異常終了しました: {e}");
            1
        }
    }
}

enum AppEvent {
    Menu(MenuEvent),
    /// エンジンの状態が変わった。
    Refresh(Snapshot),
    /// 通知がクリックされた（ログ画面を開く）。
    OpenLog,
}

/// メニューに出す内容。変わったときだけ、メニューを作り直す。
#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    state: State,
    status: String,
    can_start: bool,
    can_stop: bool,
    warning: Option<String>,
    notifications_off: bool,
}

impl Snapshot {
    fn of(engine: &Engine) -> Self {
        Snapshot {
            state: engine.state(),
            status: engine.status_text(),
            can_start: engine.can_start(),
            can_stop: engine.can_stop(),
            warning: engine.warning().map(str::to_string),
            notifications_off: engine.notifications_off(),
        }
    }
}

fn load_icon(png: &[u8]) -> Icon {
    let img = image::load_from_memory(png).expect("アイコン").into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).expect("アイコン")
}

/// フォントのファイル（約 7.5 MB）を読み込むと、その分が物理フットプリントに加わる
/// （SPEC 3.6）。ファイルを割り当てる（mmap）と、ページはファイルに戻せるため加わらない。
/// フォントはアプリが終わるまで使うので、割り当てたままにする。
fn map_font_file(path: &str) -> std::io::Result<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(path)?;
    let len = usize::try_from(file.metadata()?.len()).map_err(std::io::Error::other)?;
    if len == 0 {
        return Err(std::io::Error::other("空のファイルです"));
    }
    // SAFETY: 読み取り専用で、ファイル全体を割り当てる。システムのフォントは書き換わらない。
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: 上で割り当てた `len` バイトの領域で、解放しない。
    Ok(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) })
}

fn install_japanese_font(ctx: &egui::Context) {
    let bytes = match map_font_file(JP_FONT) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("日本語フォントを読み込めませんでした: {JP_FONT}（{e}）");
            return;
        }
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("jp".into(), Arc::new(egui::FontData::from_static(bytes)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "jp".into());
    }
    ctx.set_fonts(fonts);
}

/// メニューバーのメニュー。
///
/// メニューを開いている間に作り直すと、開いたメニューが閉じて選べなくなる（間隔が短いと
/// 毎秒起きる）。そのため、一度だけ作り、項目の文字と有効・無効だけを書き換える。
/// 警告の項目は、出すか出さないかが変わったときだけ、差し込む・取り除く。
struct TrayMenu {
    menu: Menu,
    status: MenuItem,
    warning: MenuItem,
    notifications_off: MenuItem,
    start: MenuItem,
    stop: MenuItem,
    warning_shown: bool,
    notifications_off_shown: bool,
}

impl TrayMenu {
    fn new(snapshot: &Snapshot) -> Self {
        let menu = Menu::new();
        let status = MenuItem::new("", false, None);
        let start = MenuItem::with_id(ID_START, "開始", false, None);
        let stop = MenuItem::with_id(ID_STOP, "停止", false, None);
        let _ = menu.append_items(&[
            &status,
            &PredefinedMenuItem::separator(),
            &start,
            &stop,
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(ID_SETTINGS, "設定…", true, None),
            &MenuItem::with_id(ID_LOG, "ログ…", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(ID_QUIT, "終了", true, None),
        ]);
        let mut tray_menu = TrayMenu {
            menu,
            status,
            warning: MenuItem::new("", false, None),
            notifications_off: MenuItem::new("警告: 通知がオフになっています", false, None),
            start,
            stop,
            warning_shown: false,
            notifications_off_shown: false,
        };
        tray_menu.update(snapshot);
        tray_menu
    }

    fn update(&mut self, snapshot: &Snapshot) {
        self.status.set_text(format!("状態: {}", snapshot.status));
        self.start.set_enabled(snapshot.can_start);
        self.stop.set_enabled(snapshot.can_stop);

        if let Some(warning) = &snapshot.warning {
            self.warning.set_text(format!("警告: {warning}"));
        }
        let show_warning = snapshot.warning.is_some();
        if show_warning != self.warning_shown {
            if show_warning {
                let _ = self.menu.insert(&self.warning, 1);
            } else {
                let _ = self.menu.remove(&self.warning);
            }
            self.warning_shown = show_warning;
        }
        if snapshot.notifications_off != self.notifications_off_shown {
            if snapshot.notifications_off {
                let position = 1 + usize::from(self.warning_shown);
                let _ = self.menu.insert(&self.notifications_off, position);
            } else {
                let _ = self.menu.remove(&self.notifications_off);
            }
            self.notifications_off_shown = snapshot.notifications_off;
        }
    }
}

/// 画面での操作。ロックを短く保つため、描画のあとにまとめて実行する。
enum Action {
    SetInterval(u64),
    PickAudio,
    SetDevice(DeviceChoice),
    SetVolume(i64),
    SetLaunchAtLogin(bool),
    Start,
    Stop,
}

/// 設定画面の描画に使う、エンジンの状態の写し。
struct SettingsView {
    interval_secs: Option<u64>,
    audio: Option<AudioFile>,
    audio_duration: Option<Duration>,
    device: DeviceChoice,
    volume: u8,
    launch_at_login: bool,
    problems: Vec<Problem>,
    status: String,
    can_start: bool,
    can_stop: bool,
}

impl SettingsView {
    fn of(engine: &Engine) -> Self {
        let settings = engine.settings();
        SettingsView {
            interval_secs: settings.interval_secs,
            audio: settings.audio.clone(),
            audio_duration: engine.audio_duration(),
            device: settings.device.clone(),
            volume: settings.volume,
            launch_at_login: settings.launch_at_login,
            problems: engine.problems(),
            status: engine.status_text(),
            can_start: engine.can_start(),
            can_stop: engine.can_stop(),
        }
    }
}

struct App {
    engine: SharedEngine,
    rx: Receiver<AppEvent>,
    tray: TrayIcon,
    tray_menu: TrayMenu,
    snapshot: Snapshot,
    /// 破棄すると、スリープ・ロックの検知が止まる。
    _observer: SystemEventObserver,
    quitting: bool,
    frames: u64,
    settings_visible: bool,

    // 設定画面の入力の途中の状態
    hms: (u64, u64, u64),
    interval_error: Option<IntervalError>,
    interval_synced: bool,
    devices: Vec<DeviceChoice>,
    devices_checked: Instant,
    login_error: Option<String>,

    // ログ画面
    log_open: bool,
    log_store: Option<FileLogStore>,
    log_filter: Option<Level>,
    log_entries: Vec<Entry>,
    log_loaded: Option<Instant>,
    log_confirm_clear: bool,
}

impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        config: Config,
        tx: Sender<AppEvent>,
        rx: Receiver<AppEvent>,
    ) -> Self {
        install_japanese_font(&cc.egui_ctx);

        // 通知（`.app` として起動していないと使えない）。
        let (click_tx, click_rx) = channel::<String>();
        let inner: Option<Box<dyn Notifier>> = match SystemNotifier::new(click_tx) {
            Ok(n) => {
                n.request_authorization();
                Some(Box::new(n))
            }
            Err(e) => {
                eprintln!("{}", e.0);
                None
            }
        };
        let notifier = config.notifier(inner);

        let log: Box<dyn LogStore> = match FileLogStore::new(&config.log_dir) {
            Ok(l) => Box::new(l),
            Err(e) => {
                eprintln!("ログの保存先を作れません: {e}");
                Box::new(crate::log::MemoryLog::new())
            }
        };
        let engine = Engine::new(Deps {
            clock: Box::new(UptimeClock::new()),
            wall: config.wall_clock(),
            player: Box::new(CpalPlayer::new()),
            devices: Box::new(CpalDevices),
            notifier,
            store: config.settings_store(),
            log,
        });
        let engine: SharedEngine = Arc::new(Mutex::new(engine));

        // 「ログイン時に起動」は、システム側の状態を正とする（システム設定で変えられるため）。
        {
            let mut e = lock(&engine);
            let registered = login_item::is_registered();
            if e.settings().launch_at_login != registered {
                e.set_launch_at_login(registered);
            }
            e.refresh_notification_status();
            // e2e の測定用。保存してある設定で、メニューを操作せずに開始する。
            if config.overrides.autostart
                && let Err(e) = e.start()
            {
                eprintln!("自動開始できません: {e:?}");
            }
        }

        // スリープ・ロックの検知。通知はメインスレッドの実行ループに届く。
        let (sys_tx, sys_rx) = channel::<SystemEvent>();
        let observer = SystemEventObserver::start(sys_tx);

        // メニューのイベントは別のスレッドから来るので、チャネルに積んで `egui` を起こす。
        let ctx = cc.egui_ctx.clone();
        let menu_tx = tx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let _ = menu_tx.send(AppEvent::Menu(event));
            ctx.request_repaint();
        })));

        let snapshot = Snapshot::of(&lock(&engine));
        let tray_menu = TrayMenu::new(&snapshot);
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(tray_menu.menu.clone()))
            .with_icon_templated(load_icon(icon_for(snapshot.state)))
            .with_tooltip("macAlarm")
            .build()
            .expect("メニューバーのアイコンを作れません");

        spawn_ticker(
            Arc::clone(&engine),
            sys_rx,
            click_rx,
            tx,
            cc.egui_ctx.clone(),
            snapshot.clone(),
        );

        let log_store = FileLogStore::new(&config.log_dir).ok();
        App {
            engine,
            rx,
            tray,
            tray_menu,
            snapshot,
            _observer: observer,
            quitting: false,
            frames: 0,
            settings_visible: false,
            hms: (0, 0, 0),
            interval_error: None,
            interval_synced: false,
            devices: Vec::new(),
            devices_checked: Instant::now() - Duration::from_secs(60),
            login_error: None,
            log_open: false,
            log_store,
            log_filter: None,
            log_entries: Vec::new(),
            log_loaded: None,
            log_confirm_clear: false,
        }
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        if snapshot == self.snapshot {
            return;
        }
        if snapshot.state != self.snapshot.state {
            let _ = self
                .tray
                .set_icon_templated(Some(load_icon(icon_for(snapshot.state))));
        }
        self.tray_menu.update(&snapshot);
        self.snapshot = snapshot;
    }

    fn refresh_from_engine(&mut self) {
        let snapshot = Snapshot::of(&lock(&self.engine));
        self.apply_snapshot(snapshot);
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        self.settings_visible = true;
        // 開くたびに、保存されている値から入力欄を作り直す。
        self.interval_synced = false;
        self.login_error = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn show_log(&mut self, ctx: &egui::Context) {
        self.log_open = true;
        self.log_loaded = None;
        // ルートが隠れていると `ui()` が呼ばれず、ログ画面を作れないため、1 回だけ描画を要求する。
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        ctx.request_repaint();
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::Refresh(snapshot) => self.apply_snapshot(snapshot),
                AppEvent::OpenLog => self.show_log(ctx),
                AppEvent::Menu(e) => match e.id.0.as_str() {
                    ID_START => self.perform(Action::Start),
                    ID_STOP => self.perform(Action::Stop),
                    ID_SETTINGS => self.show_settings(ctx),
                    ID_LOG => self.show_log(ctx),
                    ID_QUIT => {
                        lock(&self.engine).shutdown();
                        self.quitting = true;
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                    _ => {}
                },
            }
        }
    }

    fn perform(&mut self, action: Action) {
        match action {
            Action::Start => {
                let _ = lock(&self.engine).start();
            }
            Action::Stop => lock(&self.engine).stop(),
            Action::SetInterval(secs) => lock(&self.engine).set_interval(Some(secs)),
            Action::SetDevice(device) => lock(&self.engine).set_device(device),
            Action::SetVolume(percent) => lock(&self.engine).set_volume(percent),
            Action::SetLaunchAtLogin(on) => {
                // 実際の登録に成功したときだけ、設定に反映する。
                match login_item::set_registered(on) {
                    Ok(()) => {
                        self.login_error = None;
                        lock(&self.engine).set_launch_at_login(on);
                    }
                    Err(e) => self.login_error = Some(e),
                }
            }
            Action::PickAudio => {
                // ダイアログを開いている間は、エンジンのロックを持たない。
                let picked = rfd::FileDialog::new()
                    .set_title("音声ファイルを選ぶ")
                    .add_filter(
                        "音声ファイル",
                        &["wav", "aiff", "aif", "mp3", "flac", "m4a"],
                    )
                    .pick_file();
                if let Some(path) = picked {
                    lock(&self.engine).set_audio(Some(AudioFile::new(path)));
                }
            }
        }
        self.refresh_from_engine();
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        let view = SettingsView::of(&lock(&self.engine));
        if !self.interval_synced {
            let hms = Hms::from_secs(view.interval_secs.unwrap_or(0));
            self.hms = (hms.hours, u64::from(hms.minutes), u64::from(hms.seconds));
            self.interval_error = None;
            self.interval_synced = true;
        }
        if self.devices_checked.elapsed() > SLOW_CHECK_INTERVAL {
            self.devices = device::choices(&CpalDevices);
            self.devices_checked = Instant::now();
        }

        let mut actions: Vec<Action> = Vec::new();
        let red = egui::Color32::from_rgb(200, 40, 60);
        let grey = egui::Color32::GRAY;

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("設定");
            ui.add_space(6.0);
            egui::Grid::new("settings")
                .num_columns(2)
                .spacing([14.0, 12.0])
                .show(ui, |ui| {
                    // 間隔
                    ui.label("間隔");
                    ui.vertical(|ui| {
                        let before = self.hms;
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut self.hms.0).range(0..=99_999u64));
                            ui.label("時間");
                            ui.add(egui::DragValue::new(&mut self.hms.1).range(0..=59u64));
                            ui.label("分");
                            ui.add(egui::DragValue::new(&mut self.hms.2).range(0..=59u64));
                            ui.label("秒");
                        });
                        if self.hms != before {
                            match Hms::new(self.hms.0, self.hms.1, self.hms.2) {
                                Ok(hms) => {
                                    self.interval_error = None;
                                    if let Some(secs) = hms.total_secs() {
                                        actions.push(Action::SetInterval(secs));
                                    }
                                }
                                Err(e) => self.interval_error = Some(e),
                            }
                        }
                        if let Some(e) = self.interval_error {
                            ui.colored_label(red, e.to_string());
                        } else {
                            for p in &view.problems {
                                if matches!(
                                    p,
                                    Problem::IntervalMissing | Problem::IntervalTooShort { .. }
                                ) {
                                    ui.colored_label(red, p.message());
                                }
                            }
                        }
                    });
                    ui.end_row();

                    // 音声
                    ui.label("音声");
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            if ui.button("選ぶ…").clicked() {
                                actions.push(Action::PickAudio);
                            }
                            match &view.audio {
                                Some(audio) => {
                                    let mut text = audio.file_name();
                                    if let Some(d) = view.audio_duration {
                                        text.push_str(&format!(
                                            "（{} 秒）",
                                            crate::notify::format_secs_one_decimal_ceil(d)
                                        ));
                                    }
                                    ui.label(text);
                                }
                                None => {
                                    ui.colored_label(grey, "未設定");
                                }
                            }
                        });
                        for p in &view.problems {
                            if matches!(
                                p,
                                Problem::AudioMissing
                                    | Problem::AudioNotFound
                                    | Problem::AudioUnreadable(_)
                            ) {
                                ui.colored_label(red, p.message());
                            }
                        }
                    });
                    ui.end_row();

                    // 出力デバイス
                    ui.label("出力デバイス");
                    egui::ComboBox::from_id_salt("device")
                        .selected_text(view.device.label())
                        .width(260.0)
                        .show_ui(ui, |ui| {
                            let mut choices = self.devices.clone();
                            if choices.is_empty() {
                                choices.push(DeviceChoice::System);
                            }
                            for choice in choices {
                                let selected = choice == view.device;
                                if ui.selectable_label(selected, choice.label()).clicked()
                                    && !selected
                                {
                                    actions.push(Action::SetDevice(choice));
                                }
                            }
                        });
                    ui.end_row();

                    // 音量
                    ui.label("音量");
                    ui.horizontal(|ui| {
                        let mut volume = i64::from(view.volume);
                        let a = ui.add(
                            egui::DragValue::new(&mut volume)
                                .range(0..=100)
                                .suffix(" %"),
                        );
                        let b = ui.add(egui::Slider::new(&mut volume, 0..=100).show_value(false));
                        if a.changed() || b.changed() {
                            actions.push(Action::SetVolume(volume));
                        }
                    });
                    ui.end_row();

                    // ログイン時に起動
                    ui.label("ログイン時");
                    ui.vertical(|ui| {
                        let mut on = view.launch_at_login;
                        if ui.checkbox(&mut on, "ログイン時に起動する").changed() {
                            actions.push(Action::SetLaunchAtLogin(on));
                        }
                        if let Some(e) = &self.login_error {
                            ui.colored_label(red, format!("切り替えられませんでした: {e}"));
                        }
                    });
                    ui.end_row();
                });

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(format!("状態: {}", view.status));
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(view.can_start, egui::Button::new("開始"))
                    .clicked()
                {
                    actions.push(Action::Start);
                }
                if ui
                    .add_enabled(view.can_stop, egui::Button::new("停止"))
                    .clicked()
                {
                    actions.push(Action::Stop);
                }
            });
            ui.add_space(4.0);
            ui.colored_label(
                grey,
                "設定は、変更するとすぐに保存されます。間隔・音声・出力デバイスを変えると、タイマーは止まります。",
            );
        });

        for action in actions {
            self.perform(action);
        }
    }

    fn reload_log(&mut self) {
        if let Some(store) = &self.log_store {
            self.log_entries = store.entries(self.log_filter);
        }
        self.log_loaded = Some(Instant::now());
    }

    fn draw_log_window(&mut self, ctx: &egui::Context) {
        if self
            .log_loaded
            .is_none_or(|t| t.elapsed() > Duration::from_secs(1))
        {
            self.reload_log();
        }
        let entries = self.log_entries.clone();
        let mut filter = self.log_filter;
        let mut confirm = self.log_confirm_clear;
        let mut clear = false;
        let mut close = false;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("log"),
            egui::ViewportBuilder::default()
                .with_title("macAlarm ログ")
                .with_inner_size([640.0, 380.0]),
            |ui, _class| {
                if ui.input(|i| i.viewport().close_requested()) {
                    close = true;
                }
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (label, value) in [
                            ("すべて", None),
                            ("情報", Some(Level::Info)),
                            ("警告", Some(Level::Warn)),
                            ("エラー", Some(Level::Error)),
                        ] {
                            ui.selectable_value(&mut filter, value, label);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if confirm {
                                if ui.button("やめる").clicked() {
                                    confirm = false;
                                }
                                if ui.button("本当に消去する").clicked() {
                                    clear = true;
                                    confirm = false;
                                }
                            } else if ui.button("ログを消去…").clicked() {
                                confirm = true;
                            }
                        });
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if entries.is_empty() {
                                ui.colored_label(egui::Color32::GRAY, "ログはありません。");
                            }
                            for entry in &entries {
                                let color = match entry.level {
                                    Level::Info => ui.visuals().text_color(),
                                    Level::Warn => egui::Color32::from_rgb(200, 130, 0),
                                    Level::Error => egui::Color32::from_rgb(200, 40, 60),
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.monospace(format!(
                                        "{} {}",
                                        entry.at.date,
                                        entry.at.time_string()
                                    ));
                                    ui.colored_label(color, entry.level.label());
                                    ui.colored_label(color, &entry.message);
                                });
                            }
                        });
                });
            },
        );

        if filter != self.log_filter {
            self.log_filter = filter;
            self.reload_log();
        }
        self.log_confirm_clear = confirm;
        if clear {
            if let Some(store) = &mut self.log_store {
                store.clear();
            }
            lock(&self.engine).record_info("ログを消去しました");
            self.reload_log();
        }
        if close {
            self.log_open = false;
            self.log_confirm_clear = false;
        }
        // ログは、開いている間、少しずつ増える。
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn icon_for(state: State) -> &'static [u8] {
    match state {
        State::Stopped => ICON_STOPPED,
        State::Running => ICON_RUNNING,
        State::Error(_) => ICON_ERROR,
    }
}

/// タイマーとシステムの出来事を処理するスレッド。画面がすべて閉じていても動く。
fn spawn_ticker(
    engine: SharedEngine,
    sys_rx: Receiver<SystemEvent>,
    click_rx: Receiver<String>,
    tx: Sender<AppEvent>,
    ctx: egui::Context,
    initial: Snapshot,
) {
    std::thread::Builder::new()
        .name("macalarm-timer".to_string())
        .spawn(move || {
            let mut devices = CpalDevices.list();
            let mut last_slow = Instant::now();
            let mut last_devices = Instant::now();
            // 通知を登録できなければ、これまでどおり `SLOW_CHECK_INTERVAL` ごとに取り直す。
            let watcher = crate::device_watch::DeviceWatcher::start();
            let mut last = initial;
            loop {
                std::thread::sleep(TICK_INTERVAL);
                let mut opened_log = false;
                while let Ok(identifier) = click_rx.try_recv() {
                    if crate::system_notifier::is_error_identifier(&identifier) {
                        opened_log = true;
                    }
                }
                let snapshot = {
                    let mut e = lock(&engine);
                    while let Ok(event) = sys_rx.try_recv() {
                        match event {
                            SystemEvent::Sleep => e.on_sleep(),
                            SystemEvent::Wake => e.on_wake(),
                            // 画面ロックの通知は、順序が入れ替わったり届かなかったりするため使わない。
                            // 下で、システムの現在の状態を問い合わせて判断する。
                            SystemEvent::Lock | SystemEvent::Unlock => {}
                        }
                    }
                    if let Some(locked) = crate::screen_lock::is_locked()
                        && locked != e.is_locked()
                    {
                        if locked {
                            e.on_lock();
                        } else {
                            e.on_unlock();
                        }
                    }
                    e.tick();
                    let devices_due = match &watcher {
                        Some(w) => {
                            w.take_changed()
                                || last_devices.elapsed() >= DEVICE_SAFETY_RECHECK_INTERVAL
                        }
                        None => last_devices.elapsed() >= SLOW_CHECK_INTERVAL,
                    };
                    if devices_due {
                        last_devices = Instant::now();
                        let now = CpalDevices.list();
                        if now != devices {
                            devices = now;
                            e.on_devices_changed();
                        }
                    }
                    if last_slow.elapsed() >= SLOW_CHECK_INTERVAL {
                        last_slow = Instant::now();
                        e.refresh_notification_status();
                    }
                    Snapshot::of(&e)
                };
                let mut wake = false;
                if snapshot != last {
                    last = snapshot.clone();
                    let _ = tx.send(AppEvent::Refresh(snapshot));
                    wake = true;
                }
                if opened_log {
                    let _ = tx.send(AppEvent::OpenLog);
                    wake = true;
                }
                if wake {
                    ctx.request_repaint();
                }
            }
        })
        .expect("タイマー用のスレッドを作れません");
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_events(ctx);

        // 設定画面（ルート）を閉じても終了させず、隠すだけにする。
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.settings_visible = false;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // `eframe` は最初の描画のあとにルートを必ず表示するため、2 フレーム目で隠す。
        self.frames += 1;
        if self.frames == 1 {
            ui.ctx().request_repaint();
        } else if self.frames == 2 && !self.settings_visible {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        // 隠れている間も、状態が変わるたびに `ui()` は呼ばれる。そのたびに文字を整形すると、
        // 待機中の CPU を使うため（TEST_SPEC MT-3-09）、見えているときだけ描く。
        if self.settings_visible || self.frames == 1 {
            self.draw_settings(ui);
        }
        if self.log_open {
            let ctx = ui.ctx().clone();
            self.draw_log_window(&ctx);
        }
    }
}
