//! メニューバーのメニューを、`osascript`（System Events）で操作する。
//!
//! ターミナルに「アクセシビリティ」の権限が要る（TEST_SPEC 7.0）。権限がなければ、
//! エラーの文言に `-1719` などが入る。

use std::process::Command;
use std::time::{Duration, Instant};

pub fn osascript(script: &str) -> Result<String, String> {
    let out = Command::new("osascript")
        .args(["-e", script])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn status_item(pid: u32) -> String {
    format!("menu bar item 1 of menu bar 2 of (first process whose unix id is {pid})")
}

/// 起動の記録が出たあとも、メニューバーのアイコンが System Events から見えるまでには間がある。
fn wait_for_status_item(pid: u32) -> Result<(), String> {
    let script = format!(
        r#"tell application "System Events" to exists {}"#,
        status_item(pid)
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match osascript(&script) {
            Ok(found) if found == "true" => return Ok(()),
            Err(e) if !e.contains("Invalid index") => return Err(e),
            _ if Instant::now() >= deadline => {
                return Err("メニューバーのアイコンが 10 秒以内に出ません".into());
            }
            _ => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// メニューを開いて、項目の名前を読み、閉じる。区切り線は含めない。
pub fn menu_items(pid: u32) -> Result<Vec<String>, String> {
    wait_for_status_item(pid)?;
    let item = status_item(pid);
    let script = format!(
        r#"tell application "System Events"
    click {item}
    delay 0.4
    set names to name of every menu item of menu 1 of {item}
    key code 53
end tell
set AppleScript's text item delimiters to linefeed
return names as text"#
    );
    let text = osascript(&script)?;
    Ok(text
        .lines()
        .map(str::to_string)
        .filter(|n| !n.is_empty() && n != "missing value")
        .collect())
}

/// メニューを開いて、項目を選ぶ。
pub fn click_menu(pid: u32, name: &str) -> Result<(), String> {
    wait_for_status_item(pid)?;
    let item = status_item(pid);
    let script = format!(
        r#"tell application "System Events"
    click {item}
    delay 0.4
    click menu item "{name}" of menu 1 of {item}
end tell"#
    );
    osascript(&script).map(|_| ())
}
