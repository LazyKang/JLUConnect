#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod native;
use jlu_core::{
    auth::Failure,
    engine::{Command, Controller, Snapshot},
    ipc, platform,
    store::Preferences,
};
use serde_json::Value;
use std::{
    process::ExitCode,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    time::Duration,
};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter, Manager, WebviewUrl, WebviewWindowBuilder,
};
static QUITTING: AtomicBool = AtomicBool::new(false);
static CHECK_RESULT: AtomicUsize = AtomicUsize::new(19);
static CHECKS: AtomicUsize = AtomicUsize::new(0);
fn is_active(status: &str) -> bool {
    matches!(
        status,
        "online" | "connecting" | "waiting" | "retrying" | "suspended"
    )
}
struct Desktop {
    controller: Controller,
    checking: bool,
}
#[tauri::command]
fn snapshot(d: tauri::State<'_, Desktop>) -> Snapshot {
    d.controller.snapshot()
}
#[tauri::command]
async fn login(
    d: tauri::State<'_, Desktop>,
    user: String,
    password: String,
    remember: bool,
) -> Result<Value, String> {
    d.controller
        .ask(Command::Connect {
            user,
            pass: zeroize::Zeroizing::new(password),
            remember,
        })
        .await
}
#[tauri::command]
async fn save(d: tauri::State<'_, Desktop>, prefs: Preferences) -> Result<Value, String> {
    d.controller.ask(Command::Save(prefs)).await
}
#[tauri::command]
async fn action(d: tauri::State<'_, Desktop>, op: String) -> Result<Value, String> {
    let cmd = match op.as_str() {
        "logout" => Command::Disconnect,
        "forget" => Command::Forget,
        "history" => Command::History,
        "clear" => Command::Clear,
        "doctor" => Command::Diagnose,
        "timeout" => Command::Simulate(Failure::NetworkTimeout),
        "kick" => Command::Simulate(Failure::KickedByOtherDevice),
        "portal" if !d.checking => {
            native::open_portal();
            return Ok(Value::Null);
        }
        "open_logs" if !d.checking => {
            if let Some(dir) = jlu_core::log::log_dir() {
                native::open_path(&dir);
            }
            return Ok(Value::Null);
        }
        "demo" if !d.checking && !d.controller.snapshot().demo => {
            std::process::Command::new(std::env::current_exe().map_err(|_| "无法定位程序")?)
                .arg("--demo")
                .spawn()
                .map_err(|_| "演示窗口启动失败")?;
            return Ok(Value::Null);
        }
        "ready" if d.checking => {
            CHECKS.fetch_add(1, Ordering::AcqRel);
            return Ok(Value::Null);
        }
        _ => return Err("未知操作".into()),
    };
    d.controller.ask(cmd).await
}
fn open_window(app: &tauri::AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if QUITTING.load(Ordering::Acquire) {
            return;
        }
        if let Some(w) = handle.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
            let c = handle.state::<Desktop>().controller.clone();
            tauri::async_runtime::spawn(async move {
                let _ = c.ask(Command::UiVisible(true)).await;
            });
            return;
        }
        let d = handle.state::<Desktop>();
        let demo = d.controller.snapshot().demo;
        let mut builder =
            WebviewWindowBuilder::new(&handle, "main", WebviewUrl::App("index.html".into()))
                .title(if demo {
                    "吉连 · 离线演示"
                } else {
                    "吉连 · 吉林大学校园网"
                })
                .inner_size(1050., 735.)
                .min_inner_size(810., 610.)
                .center()
                .decorations(false)
                .shadow(true)
                .disable_drag_drop_handler()
                .devtools(false)
                .visible(!d.checking)
                .focused(!d.checking)
                .on_navigation(|url| {
                    url.scheme() == "tauri"
                        || matches!(url.scheme(), "http" | "https")
                            && url.host_str() == Some("tauri.localhost")
                });
        if d.checking {
            builder = builder.initialization_script("window.__JLU_CHECK__=true;");
        }
        match builder.build() {
            Ok(win) => {
                let c_show = d.controller.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = c_show.ask(Command::UiVisible(true)).await;
                });
                let c_hide = d.controller.clone();
                win.on_window_event(move |event| {
                    if matches!(event, tauri::WindowEvent::Destroyed) {
                        let c = c_hide.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = c.ask(Command::UiVisible(false)).await;
                        });
                    }
                });
            }
            Err(e) => {
                if d.checking {
                    fail_check(&handle, 14)
                } else {
                    native::error(&format!("无法打开吉连窗口。请检查 WebView2 安装。\n{e}"))
                }
            }
        }
    });
}
fn exit(app: &tauri::AppHandle) {
    if QUITTING.swap(true, Ordering::AcqRel) {
        return;
    }
    let handle = app.clone();
    let c = app.state::<Desktop>().controller.clone();
    tauri::async_runtime::spawn(async move {
        let _ = c.ask(Command::Quit).await;
        handle.exit(0)
    });
}
fn tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let demo = app.state::<Desktop>().controller.snapshot().demo;
    let label = if demo {
        "吉连 · 演示"
    } else {
        "吉连 · Rust"
    };
    let show = MenuItem::with_id(app, "show", format!("打开{label}"), true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "连接校园网", true, None::<&str>)?;
    let portal = MenuItem::with_id(app, "portal", "校方自助营业厅", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出吉连", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &toggle, &portal, &sep, &quit])?;
    let icon = app
        .default_window_icon()
        .cloned()
        .expect("bundled application icon");
    let tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip(label)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id.as_ref() {
            "show" => open_window(app),
            "quit" => exit(app),
            "portal" => native::open_portal(),
            "toggle" => {
                let c = app.state::<Desktop>().controller.clone();
                let s = c.snapshot();
                let active = is_active(&s.status);
                if !active && s.account_hint.is_empty() && !s.demo {
                    open_window(app);
                    return;
                }
                let app = app.clone();
                let needs_confirm = active && !s.demo;
                tauri::async_runtime::spawn(async move {
                    if needs_confirm {
                        let ok = tokio::task::spawn_blocking(|| {
                            native::confirm("断开当前校园网会话并停止自动重连吗？")
                        })
                        .await
                        .unwrap_or(false);
                        if !ok {
                            return;
                        }
                    }
                    if c.ask(if active {
                        Command::Disconnect
                    } else {
                        Command::login()
                    })
                    .await
                    .is_err()
                    {
                        open_window(&app)
                    }
                });
            }
            _ => (),
        })
        .on_tray_icon_event(|icon, event| {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                open_window(icon.app_handle())
            }
        })
        .build(app)?;
    if app.state::<Desktop>().checking {
        tray.set_visible(false)?;
    }
    let app = app.clone();
    let mut states = app.state::<Desktop>().controller.follow();
    tauri::async_runtime::spawn(async move {
        let mut last = String::new();
        let mut tip = String::new();
        let mut reminded = String::new();
        loop {
            let v = states.borrow_and_update().clone();
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.emit("session", &v);
            }
            let active = is_active(&v.status);
            if last != v.status {
                let _ = toggle.set_text(if active {
                    "断开并停止重连"
                } else {
                    "连接校园网"
                });
                last = v.status.clone();
            }
            let mut hint = format!("{label} · {}", v.message);
            if v.preferences.tray_speed {
                if let Some(p) = v.samples.back() {
                    hint.push_str(&format!(
                        "\n↓ {:.1} MB/s   ↑ {:.1} MB/s",
                        p.down as f64 / 1048576.,
                        p.up as f64 / 1048576.
                    ))
                }
            }
            if v.reminder_due {
                hint.push_str("\n已到续费提醒日期");
                if reminded != v.preferences.reminder
                    && (!v.preferences.quiet || !native::quiet())
                    && app.get_webview_window("main").is_some()
                {
                    let _ = app.emit("notice", "已到续费提醒日期，请在校方营业厅核对套餐。");
                    reminded = v.preferences.reminder.clone();
                }
            }
            if tip != hint {
                let _ = tray.set_tooltip(Some(&hint));
                tip = hint
            }
            if states.changed().await.is_err() {
                break;
            }
        }
    });
    Ok(())
}
fn fail_check(app: &tauri::AppHandle, code: i32) {
    CHECK_RESULT.store(code as usize, Ordering::SeqCst);
    if !QUITTING.swap(true, Ordering::SeqCst) {
        app.exit(code)
    }
}
// Runs only with synthetic network state and an in-memory database. Both windows remain hidden.
fn check_ui(app: tauri::AppHandle, c: Controller) {
    tauri::async_runtime::spawn(async move {
        let mut stream = c.follow();
        let ok = tokio::time::timeout(
            Duration::from_secs(4),
            stream.wait_for(|s| s.status == "online"),
        )
        .await
        .is_ok();
        if !ok {
            fail_check(&app, 11);
            return;
        }
        let original = c.snapshot().connected_at;
        for round in 1..=2 {
            open_window(&app);
            for _ in 0..240 {
                if CHECKS.load(Ordering::Acquire) >= round {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            if CHECKS.load(Ordering::Acquire) < round {
                fail_check(&app, 12);
                return;
            }
            if c.snapshot().connected_at != original || c.snapshot().status != "online" {
                fail_check(&app, 13);
                return;
            }
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.destroy();
            }
            for _ in 0..40 {
                if app.get_webview_window("main").is_none() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(80)).await;
            }
            if app.get_webview_window("main").is_some() {
                fail_check(&app, 15);
                return;
            }
        }
        let before = c.snapshot().history_revision;
        tokio::time::sleep(Duration::from_millis(3400)).await;
        let after = c.snapshot();
        if after.connected_at != original
            || after.history_revision <= before
            || after.latency.is_none()
        {
            fail_check(&app, 16);
            return;
        }
        CHECK_RESULT.store(0, Ordering::SeqCst);
        exit(&app);
    });
}
async fn check_cli() -> bool {
    let c = match Controller::start(true) {
        Ok(c) => c,
        Err(_) => return false,
    };
    let server = tokio::spawn(ipc::serve(c.clone(), true, || {}));
    tokio::time::sleep(Duration::from_millis(200)).await;
    if server.is_finished() {
        return false;
    }
    for op in ["status", "logout", "login", "doctor"] {
        let result = tokio::task::spawn_blocking(move || {
            let path = std::env::current_exe().ok()?.with_file_name("jlu-cli.exe");
            use std::os::windows::process::CommandExt;
            let r = std::process::Command::new(path)
                .args([op, "--demo", "--json"])
                .creation_flags(0x08000000)
                .output()
                .ok()?;
            if !r.status.success() {
                return None;
            }
            let v = serde_json::from_slice::<Value>(&r.stdout).ok()?;
            (v["demo"] == true && (op != "logout" || v["status"] == "offline")).then_some(())
        })
        .await;
        if !matches!(result, Ok(Some(()))) {
            return false;
        }
    }
    let _ = c.ask(Command::Quit).await;
    server.abort();
    true
}
fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let check = has("--check-ui");
    let check_pipe = has("--check-cli");
    let demo = check || check_pipe || has("--demo");
    let hidden = has("--tray");
    if check_pipe {
        return if tauri::async_runtime::block_on(check_cli()) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(21)
        };
    }
    let _guard = if check {
        None
    } else {
        match platform::single_instance(if demo { ".RustDemo" } else { ".Rust" }) {
            Ok(g) => Some(g),
            Err(_) => {
                if !hidden {
                    let shown = tauri::async_runtime::block_on(async {
                        for _ in 0..12 {
                            if ipc::send("show", demo).await.is_ok() {
                                return true;
                            }
                            tokio::time::sleep(Duration::from_millis(180)).await;
                        }
                        false
                    });
                    if !shown {
                        native::error(
                            "已有 Rust 版吉连正在运行。请从同一目录启动，或从托盘打开窗口。",
                        )
                    }
                }
                return ExitCode::SUCCESS;
            }
        }
    };
    let c = match tauri::async_runtime::block_on(async { Controller::start(demo) }) {
        Ok(c) => c,
        Err(e) => {
            if !check {
                native::error(&e)
            }
            return ExitCode::from(3);
        }
    };
    let app = tauri::Builder::default()
        .manage(Desktop {
            controller: c.clone(),
            checking: check,
        })
        .invoke_handler(tauri::generate_handler![snapshot, login, save, action])
        .setup(move |app| {
            let handle = app.handle().clone();
            tray(&handle)?;
            if check {
                check_ui(handle, c);
                return Ok(());
            }
            if !demo {
                native::listen(handle.clone())
            }
            let opened = handle.clone();
            let err_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = ipc::serve(c, demo, move || open_window(&opened)).await {
                    let _ = err_handle.emit("notice", e);
                }
            });
            if !hidden {
                open_window(&handle)
            }
            Ok(())
        })
        .build(tauri::generate_context!());
    let Ok(app) = app else {
        if !check {
            native::error("启动失败，请确认 WebView2 和应用组件完整。")
        }
        return ExitCode::from(2);
    };
    app.run(|_, event| {
        if let tauri::RunEvent::ExitRequested { api, .. } = event {
            if !QUITTING.load(Ordering::Acquire) {
                api.prevent_exit();
            }
        }
    });
    if check {
        return ExitCode::from(CHECK_RESULT.load(Ordering::SeqCst) as u8);
    }
    ExitCode::SUCCESS
}
