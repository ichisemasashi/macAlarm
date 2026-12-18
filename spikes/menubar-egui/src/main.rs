//! Spike: メニューバー常駐（tray-icon）と egui（eframe）の両立を確かめる。
//!
//! 確かめること:
//! 1. メニューバーのイベントループと egui のウィンドウが同じプロセスで動くか
//! 2. 設定画面・ログ画面を閉じてもアプリが常駐し続けるか
//! 3. ウィンドウがすべて閉じている間も、タイマー相当の処理とメニューが動くか
//! 4. Dock にアイコンを出さずに（Accessory）ウィンドウを前面に出せるか
//! 5. 日本語が表示できるか

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

const ICON_STOPPED: &[u8] = include_bytes!("../../../assets/icons/menubar/menubar-stopped@2x.png");
const ICON_RUNNING: &[u8] = include_bytes!("../../../assets/icons/menubar/menubar-running@2x.png");
const ICON_ERROR: &[u8] = include_bytes!("../../../assets/icons/menubar/menubar-error@2x.png");
const JP_FONT: &str = "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc";

const ID_TOGGLE: &str = "toggle";
const ID_ERROR: &str = "error";
const ID_SETTINGS: &str = "settings";
const ID_LOG: &str = "log";
const ID_QUIT: &str = "quit";

enum AppEvent {
    Menu(MenuEvent),
    Tick,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Stopped,
    Running,
    Error,
}

struct App {
    started: Instant,
    rx: Receiver<AppEvent>,
    tray: TrayIcon,
    status_item: MenuItem,
    toggle_item: MenuItem,
    state: State,
    ticks: u64,
    logic_calls_hidden: u64,
    settings_visible: bool,
    frames: u64,
    log_open: bool,
    quitting: bool,
    lines: Vec<String>,
    interval_secs: u32,
    volume: u32,
}

fn trace(started: Instant, msg: &str) {
    eprintln!("[{:>8.3}s] {msg}", started.elapsed().as_secs_f64());
}

fn load_icon(png: &[u8]) -> Icon {
    let img = image::load_from_memory(png).expect("icon png").into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).expect("icon rgba")
}

fn install_japanese_font(ctx: &egui::Context) -> Result<(), String> {
    let bytes = std::fs::read(JP_FONT).map_err(|e| format!("{JP_FONT}: {e}"))?;
    let mut fonts = egui::FontDefinitions::default();
    fonts
        .font_data
        .insert("jp".into(), Arc::new(egui::FontData::from_owned(bytes)));
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts.families.entry(family).or_default().insert(0, "jp".into());
    }
    ctx.set_fonts(fonts);
    Ok(())
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, tx: Sender<AppEvent>, rx: Receiver<AppEvent>) -> Self {
        let started = Instant::now();
        if let Err(e) = install_japanese_font(&cc.egui_ctx) {
            trace(started, &format!("日本語フォントの読み込みに失敗: {e}"));
        }

        // メニューのイベントは別スレッドから来るので、チャネルに積んで egui を起こす
        let ctx = cc.egui_ctx.clone();
        let menu_tx = tx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event| {
            let _ = menu_tx.send(AppEvent::Menu(event));
            ctx.request_repaint();
        })));

        // タイマー相当: 3 秒ごとに Tick を送る（ウィンドウが全部閉じていても届くかを見る）
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(3));
                if tx.send(AppEvent::Tick).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });

        let status_item = MenuItem::new("状態: 停止中", false, None);
        let toggle_item = MenuItem::with_id(ID_TOGGLE, "開始", true, None);
        let menu = Menu::new();
        menu.append_items(&[
            &status_item,
            &PredefinedMenuItem::separator(),
            &toggle_item,
            &MenuItem::with_id(ID_ERROR, "エラーを起こす（試験用）", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(ID_SETTINGS, "設定…", true, None),
            &MenuItem::with_id(ID_LOG, "ログ…", true, None),
            &PredefinedMenuItem::separator(),
            &MenuItem::with_id(ID_QUIT, "終了", true, None),
        ])
        .expect("menu");

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_icon_templated(load_icon(ICON_STOPPED))
            .with_tooltip("macAlarm spike")
            .build()
            .expect("tray icon");

        trace(started, "起動: トレイアイコンを作成");
        Self {
            started,
            rx,
            tray,
            status_item,
            toggle_item,
            state: State::Stopped,
            ticks: 0,
            logic_calls_hidden: 0,
            settings_visible: false,
            frames: 0,
            log_open: false,
            quitting: false,
            lines: Vec::new(),
            interval_secs: 60,
            volume: 100,
        }
    }

    fn log(&mut self, msg: String) {
        trace(self.started, &msg);
        self.lines.push(format!("{:>8.1}s  {msg}", self.started.elapsed().as_secs_f64()));
    }

    fn set_state(&mut self, state: State) {
        self.state = state;
        let (icon, status, toggle) = match state {
            State::Stopped => (ICON_STOPPED, "状態: 停止中", "開始"),
            State::Running => (ICON_RUNNING, "状態: 稼働中", "停止"),
            State::Error => (ICON_ERROR, "状態: エラー", "開始"),
        };
        let _ = self.tray.set_icon_templated(Some(load_icon(icon)));
        self.status_item.set_text(status);
        self.toggle_item.set_text(toggle);
    }

    fn show_settings(&mut self, ctx: &egui::Context) {
        self.settings_visible = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn handle_events(&mut self, ctx: &egui::Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                AppEvent::Tick => {
                    self.ticks += 1;
                    if self.state == State::Running {
                        let msg = format!("Tick {}（設定画面 表示={}、ログ画面 表示={}）", self.ticks, self.settings_visible, self.log_open);
                        self.log(msg);
                    }
                }
                AppEvent::Menu(e) => {
                    let id = e.id.0.as_str();
                    self.log(format!("メニュー: {id}"));
                    match id {
                        ID_TOGGLE => {
                            let next = if self.state == State::Running { State::Stopped } else { State::Running };
                            self.set_state(next);
                        }
                        ID_ERROR => self.set_state(State::Error),
                        ID_SETTINGS => self.show_settings(ctx),
                        ID_LOG => {
                            self.log_open = true;
                            // ルートが非表示だと ui() が呼ばれず、ログ画面を作れないため 1 回だけ描画を要求する
                            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
                        }
                        ID_QUIT => {
                            self.quitting = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        _ => {}
                    }
                }
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let hidden = !ctx.input(|i| i.viewport().visible().unwrap_or(true));
        if hidden {
            self.logic_calls_hidden += 1;
        }
        self.handle_events(ctx);

        // 設定画面（ルート）を閉じても終了させず、隠すだけにする
        if ctx.input(|i| i.viewport().close_requested()) && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.settings_visible = false;
            self.log("設定画面を閉じた（常駐は継続）".into());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // eframe は最初の描画後にルートを必ず表示するため、2 フレーム目で隠す
        self.frames += 1;
        if self.frames == 1 {
            ui.ctx().request_repaint();
        } else if self.frames == 2 && !self.settings_visible {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.log("起動直後の設定画面を隠した".into());
        }

        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("設定（試作）");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label("間隔（秒）");
                ui.add(egui::DragValue::new(&mut self.interval_secs).range(1..=86_400));
            });
            ui.horizontal(|ui| {
                ui.label("音量");
                ui.add(egui::DragValue::new(&mut self.volume).range(0..=100).suffix(" %"));
                ui.add(egui::Slider::new(&mut self.volume, 0..=100).show_value(false));
            });
            ui.separator();
            ui.label(format!("Tick 受信数: {}", self.ticks));
            ui.label(format!("非表示中の logic 呼び出し: {}", self.logic_calls_hidden));
            ui.label("このウィンドウを閉じても、メニューバーに残ります。");
        });

        if self.log_open {
            let lines = self.lines.clone();
            let mut close = false;
            ui.ctx().show_viewport_immediate(
                egui::ViewportId::from_hash_of("log"),
                egui::ViewportBuilder::default()
                    .with_title("ログ（試作）")
                    .with_inner_size([520.0, 320.0]),
                |ui, _class| {
                    if ui.input(|i| i.viewport().close_requested()) {
                        close = true;
                    }
                    egui::CentralPanel::default().show(ui, |ui| {
                        egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                            for line in &lines {
                                ui.monospace(line);
                            }
                        });
                    });
                },
            );
            if close {
                self.log_open = false;
                self.log("ログ画面を閉じた（常駐は継続）".into());
            }
        }
    }
}

fn main() -> eframe::Result {
    let (tx, rx) = channel();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("macAlarm 設定（試作）")
            .with_inner_size([420.0, 260.0])
            .with_visible(false),
        event_loop_builder: Some(Box::new(|builder| {
            // Dock にアイコンを出さない（Info.plist の LSUIElement 相当）
            builder.with_activation_policy(ActivationPolicy::Accessory);
        })),
        ..Default::default()
    };
    eframe::run_native(
        "macAlarm spike",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, tx, rx)))),
    )
}
