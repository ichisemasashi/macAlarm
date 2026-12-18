//! macAlarm の実行ファイル。
//!
//! メニューバーと設定・ログの画面は、まだ作っていない。いまは、`.app` にしたときの動作を
//! 確かめるための診断コマンドだけを持つ（TEST_SPEC 7.0 の MT-7、MT-8 の準備）。
//!
//! ```text
//! macalarm --diag-notify          通知の許可を求め、通知を 1 つ送る（クリックを 15 秒待つ）
//! macalarm --diag-login-item on   ログイン項目に登録する
//! macalarm --diag-login-item off  解除する
//! macalarm --diag-login-item      いまの状態を表示する
//! ```

#[cfg(target_os = "macos")]
fn main() {
    use macalarm::{login_item, notify, system_notifier::SystemNotifier};
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    use objc2_foundation::{MainThreadMarker, NSDate, NSRunLoop};
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mtm = MainThreadMarker::new().expect("メインスレッドで起動する");

    match args.first().map(String::as_str) {
        Some("--diag-login-item") => {
            match args.get(1).map(String::as_str) {
                Some("on") => report("登録", login_item::set_registered(true)),
                Some("off") => report("解除", login_item::set_registered(false)),
                _ => {}
            }
            println!("状態: {:?}", login_item::status());
        }
        Some("--diag-notify") => {
            let app = NSApplication::sharedApplication(mtm);
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            let (tx, rx) = channel();
            let mut notifier = match SystemNotifier::new(tx) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("{}", e.0);
                    std::process::exit(1);
                }
            };
            // 先に今の状態を確かめる。未確定なら許可を求め、答えが出るまで（最大 60 秒）待つ。
            pump(Duration::from_secs(1));
            if !notifier.is_determined() {
                println!(
                    "通知の許可を求めます。画面右上の確認に答えてください（最大 60 秒待ちます）"
                );
                notifier.request_authorization();
                let deadline = Instant::now() + Duration::from_secs(60);
                while !notifier.is_determined() && Instant::now() < deadline {
                    pump(Duration::from_millis(200));
                }
            }
            println!("許可: {}", notify::Notifier::is_authorized(&notifier));
            // クリックの通知を確かめられるよう、識別子はエラー用（E6）の形にする。
            let message = notify::Message::AlreadyRunning;
            let n = notify::Notification {
                kind: message.kind(),
                identifier: notify::identifier_for(message.kind(), "diag"),
                title: message.title(),
                body: message.body(),
            };
            let _ = notify::Notifier::send(&mut notifier, &n);
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline {
                pump(Duration::from_millis(200));
                if let Ok(id) = rx.try_recv() {
                    println!("クリックされた通知: {id}");
                    return;
                }
            }
            println!("クリックはありませんでした");
        }
        _ => {
            eprintln!(
                "画面は、まだ実装していません。診断コマンドは、src/main.rs の説明を見てください。"
            );
        }
    }

    fn report(what: &str, result: Result<(), String>) {
        match result {
            Ok(()) => println!("{what}: 成功"),
            Err(e) => println!("{what}: 失敗（{e}）"),
        }
    }

    fn pump(duration: Duration) {
        let until = NSDate::dateWithTimeIntervalSinceNow(duration.as_secs_f64());
        NSRunLoop::currentRunLoop().runUntilDate(&until);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("macAlarm は macOS 専用です。");
}
