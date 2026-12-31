#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod native;
use jlu_core::{
    auth::Failure,
    engine::{BillingSession, Command, Controller, Snapshot},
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
    update: tokio::sync::Mutex<Option<jlu_core::update::UpdateInfo>>,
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
fn badge_icon(base: &tauri::image::Image<'_>, color: [u8; 4]) -> tauri::image::Image<'static> {
    let w = base.width();
    let h = base.height();
    let mut rgba = base.rgba().to_vec();
    if w >= 8 && h >= 8 && rgba.len() == (w * h * 4) as usize {
        let cx = w as f32 * 0.76;
        let cy = h as f32 * 0.76;
        let r = (w as f32 * 0.21).max(3.0);
        let ring = r + (w as f32 * 0.065).max(1.2);
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 + 0.5 - cx;
                let dy = y as f32 + 0.5 - cy;
                let d = (dx * dx + dy * dy).sqrt();
                let idx = ((y * w + x) * 4) as usize;
                if d <= r {
                    rgba[idx..idx + 4].copy_from_slice(&color);
                } else if d <= ring {
                    rgba[idx..idx + 4].copy_from_slice(&[255, 255, 255, 255]);
                }
            }
        }
    }
    tauri::image::Image::new_owned(rgba, w, h)
}
#[tauri::command]
async fn connect_account(d: tauri::State<'_, Desktop>, id: String) -> Result<Value, String> {
    d.controller.ask(Command::ConnectAccount { id }).await
}
#[tauri::command]
async fn manage_account(
    d: tauri::State<'_, Desktop>,
    op: String,
    id: String,
    label: Option<String>,
) -> Result<Value, String> {
    let cmd = match op.as_str() {
        "select" => Command::SelectAccount { id, label },
        "forget" => Command::ForgetAccount(id),
        _ => return Err("未知账户操作".into()),
    };
    d.controller.ask(cmd).await
}
#[tauri::command]
async fn save_billing(
    d: tauri::State<'_, Desktop>,
    session: BillingSession,
    balance_yuan: Option<f64>,
    registered_mac: Option<String>,
    clear: bool,
) -> Result<Value, String> {
    d.controller
        .ask(Command::SaveBilling {
            session,
            balance_yuan,
            registered_mac,
            clear,
        })
        .await
}
#[tauri::command]
async fn import_portal(
    d: tauri::State<'_, Desktop>,
    session: BillingSession,
    text: String,
) -> Result<Value, String> {
    apply_portal(&d.controller, session, text).await
}

async fn apply_portal(
    controller: &Controller,
    session: BillingSession,
    text: String,
) -> Result<Value, String> {
    let view = controller.snapshot();
    if view.status != "online" || view.billing_session() != session {
        return Err("连接或账号已变化，请重新同步".into());
    }
    let (info, matched) = session.portal_preview(&text)?;
    let mut confirmed = false;
    if !matched && !view.demo {
        let mut fields = Vec::new();
        if let Some(cents) = info.balance_cents {
            fields.push(format!("余额：{:.2} 元", cents as f64 / 100.0));
        }
        if let Some(mac) = info.registered_mac {
            fields.push(format!("登记 MAC：{mac}"));
        }
        let message = format!(
            "无法核对营业厅账号。确认将以下数据写入当前连接账号 {} 吗？\n\n{}",
            view.session_hint,
            fields.join("\n")
        );
        confirmed = cfg!(windows)
            && tauri::async_runtime::spawn_blocking(move || native::confirm(&message))
                .await
                .unwrap_or(false);
        if !confirmed {
            return Err("未确认账号，未写入数据。也可在账户页手动填写".into());
        }
    }
    // Recheck the session inside the engine after the potentially long confirmation.
    controller
        .ask(Command::ImportPortalText {
            session,
            text,
            confirmed,
        })
        .await
}
#[tauri::command]
async fn repair(d: tauri::State<'_, Desktop>, op: String) -> Result<Value, String> {
    d.controller.repair(op).await
}
#[tauri::command]
async fn import_config(d: tauri::State<'_, Desktop>, text: String) -> Result<Value, String> {
    d.controller.ask(Command::ImportConfig(text)).await
}
#[tauri::command]
async fn portal_sync(
    app: tauri::AppHandle,
    d: tauri::State<'_, Desktop>,
    session: BillingSession,
) -> Result<Value, String> {
    let controller = d.controller.clone();
    let mut states = controller.follow();
    let view = controller.snapshot();
    if view.status != "online" || view.billing_session() != session {
        return Err("连接已变化，请重新打开营业厅".into());
    }
    if view.demo {
        return controller
            .ask(Command::ImportPortalText {
                session,
                text: "账户余额：60.00 元 MAC：02:00:00:00:00:01".into(),
                confirmed: false,
            })
            .await;
    }
    let label = format!("portal-sync-{}", view.generation);
    if let Some(existing) = app.get_webview_window(&label) {
        let _ = existing.unminimize();
        let _ = existing.show();
        let _ = existing.set_focus();
        return Ok(Value::Null);
    }
    let url: tauri::Url = "https://ip.jlu.edu.cn/pay/"
        .parse()
        .map_err(|_| "营业厅地址无效")?;
    let app_for_title = app.clone();
    let owner = session.clone();
    let synced = std::sync::Arc::new(AtomicBool::new(false));
    let sync_script = r#"
(function(){
  if (window !== window.top || location.origin !== 'https://ip.jlu.edu.cn') return;
  let last = '', pending = '';
  function scan() {
    if (!document.body) return;
    const raw = (document.body.innerText || '').trim();
    if (!raw) return;
    const hasBalance = /(余额|剩余金额|账户余额|预存款|当前余额)/.test(raw);
    const hasMac = /([0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}|[0-9A-Fa-f]{12}/.test(raw);
    const looksLikeInfo = /info\.php/i.test(location.pathname) || (hasBalance && (hasMac || /套餐|计费|用户信息|缴费记录/.test(raw)));
    if (!looksLikeInfo) return;
    const lines = raw.split(/[\r\n|]+/).map(s => s.trim()).filter(Boolean);
    const labels = /账号|帐号|用户名|username|account|余额|剩余金额|预存款|balance|\bfee\b|mac|物理地址|网卡|(?:[\da-f]{2}[:-]){5}[\da-f]{2}/i;
    const parts = [];
    for (let i = 0; i < lines.length; i++) {
      if (!labels.test(lines[i])) continue;
      parts.push(lines[i]);
      if (/(?:账号|帐号|用户名|username|account|余额|剩余金额|预存款|balance|fee|mac(?:地址)?|物理地址|网卡)\s*[:：=]?$/i.test(lines[i])) {
        const next = lines[i+1] || '';
        if (/^[￥¥+\-.\d\w@:*：\s元]+$/.test(next)) parts.push(next);
      }
    }
    const snippet = parts.join(' | ');
    // Wait for a stable result before importing a page that is still rendering.
    if (snippet !== pending) { pending = snippet; return; }
    if (snippet && snippet !== last && snippet.length <= 1500) {
      last = snippet;
      document.title = '__JLU_PORTAL_SYNC__:' + snippet;
      setTimeout(() => { if (document.title.startsWith('__JLU_PORTAL_SYNC__:')) document.title = '吉连 · 营业厅同步'; }, 150);
    }
  }
  setInterval(scan, 1000);
  window.addEventListener('DOMContentLoaded', scan);
  window.addEventListener('load', scan);
})();
"#;
    WebviewWindowBuilder::new(&app, &label, WebviewUrl::External(url))
        .incognito(true)
        .title("吉连 · 营业厅手登同步（不保存校园卡密码）")
        .inner_size(860.0, 640.0)
        .center()
        .devtools(false)
        .initialization_script(sync_script)
        .on_navigation(|target| {
            target.scheme() == "https"
                && target.port_or_known_default() == Some(443)
                && target.host_str() == Some("ip.jlu.edu.cn")
        })
        .on_document_title_changed(move |win, title| {
            let Some(payload) = title.strip_prefix("__JLU_PORTAL_SYNC__:") else {
                return;
            };
            let allowed = win.url().ok().is_some_and(|u| {
                u.scheme() == "https"
                    && u.port_or_known_default() == Some(443)
                    && u.host_str() == Some("ip.jlu.edu.cn")
            });
            if !allowed || synced.swap(true, Ordering::AcqRel) {
                return;
            }
            let text = payload.to_string();
            let c = controller.clone();
            let session = session.clone();
            let pending = synced.clone();
            let app_emit = app_for_title.clone();
            tauri::async_runtime::spawn(async move {
                match apply_portal(&c, session, text).await {
                    Ok(result) => {
                        let message = match (
                            result["balanceCents"].is_number(),
                            result["registeredMac"].is_string(),
                        ) {
                            (true, true) => "已从营业厅同步余额与登记 MAC",
                            (true, false) => "仅同步了余额，登记 MAC 未更改",
                            (false, true) => "仅同步了登记 MAC，余额未更改",
                            _ => "未识别到可同步的数据",
                        };
                        let _ = app_emit.emit("notice", message);
                        let _ = win.close();
                    }
                    Err(message) => {
                        pending.store(false, Ordering::Release);
                        let _ = app_emit.emit("notice", message);
                    }
                }
            });
        })
        .build()
        .map_err(|_| "无法打开内置营业厅同步窗口")?;
    // Close stale windows, even if a quick reconnect skips the intermediate offline snapshot.
    tauri::async_runtime::spawn(async move {
        while let Some(win) = app.get_webview_window(&label) {
            let current = {
                let v = states.borrow_and_update();
                v.status == "online" && v.billing_session() == owner
            };
            if !current || states.changed().await.is_err() {
                let _ = win.close();
                break;
            }
        }
    });
    Ok(Value::Null)
}
fn right_dock_geometry(app: &tauri::AppHandle) -> (f64, f64, f64, f64) {
    let mut w = 404.0_f64;
    let mut h = 668.0_f64;
    let mut lx = 100.0_f64;
    let mut ly = 60.0_f64;
    if let Ok(Some(mon)) = app.primary_monitor() {
        let scale = mon.scale_factor().max(0.5);
        let work = mon.work_area();
        let work_x = work.position.x as f64 / scale;
        let work_y = work.position.y as f64 / scale;
        let work_w = work.size.width as f64 / scale;
        let work_h = work.size.height as f64 / scale;
        let margin = 20.0;
        w = 404.0_f64.min((work_w - margin * 2.0).max(370.0));
        h = 668.0_f64.min((work_h - 36.0).max(560.0));
        lx = (work_x + work_w - w - margin).max(work_x + 8.0);
        ly = (work_y + (work_h - h) / 2.0).max(work_y + 12.0);
    }
    (w, h, lx, ly)
}
fn dock_right(app: &tauri::AppHandle, win: &tauri::WebviewWindow) {
    if let Ok(Some(mon)) = app.primary_monitor() {
        let scale = mon.scale_factor().max(0.5);
        let work = mon.work_area();
        let margin = (20.0 * scale).round() as i32;
        let size = win.outer_size().unwrap_or_else(|_| {
            tauri::PhysicalSize::new(
                (404.0 * scale).round() as u32,
                (668.0 * scale).round() as u32,
            )
        });
        let x = (work.position.x + work.size.width as i32 - size.width as i32 - margin)
            .max(work.position.x + 8);
        let y = (work.position.y + (work.size.height as i32 - size.height as i32) / 2)
            .max(work.position.y + 12);
        let _ = win.set_position(tauri::Position::Physical(tauri::PhysicalPosition::new(
            x, y,
        )));
    }
}
#[tauri::command]
async fn start_speed(
    d: tauri::State<'_, Desktop>,
    options: jlu_core::speed::Options,
) -> Result<Value, String> {
    d.controller.ask(Command::StartSpeed(options)).await
}
#[tauri::command]
async fn install_update(d: tauri::State<'_, Desktop>, version: String) -> Result<Value, String> {
    let mut pending = d.update.try_lock().map_err(|_| "正在检查或安装更新")?;
    let info = pending
        .as_ref()
        .filter(|info| info.latest == version && info.can_auto_install)
        .ok_or("更新信息已失效，请重新检查更新")?;
    let msg = jlu_core::update::download_and_launch(info).await?;
    *pending = None;
    Ok(serde_json::json!({ "message": msg }))
}
#[tauri::command]
async fn action(
    app: tauri::AppHandle,
    d: tauri::State<'_, Desktop>,
    op: String,
) -> Result<Value, String> {
    let cmd = match op.as_str() {
        "logout" => Command::Disconnect,
        "forget" => Command::Forget,
        "history" => Command::History,
        "export_csv" => Command::ExportCsv,
        "export_config" => Command::ExportConfig,
        "speed_start" | "speed_start_cernet" => {
            Command::StartSpeed(jlu_core::speed::Target::Cernet.into())
        }
        "speed_start_campus" => Command::StartSpeed(jlu_core::speed::Target::Campus.into()),
        "speed_start_cloudflare" => Command::StartSpeed(jlu_core::speed::Target::Cloudflare.into()),
        "speed_cancel" => Command::CancelSpeed,
        "clear" => Command::Clear,
        "doctor" => return d.controller.diagnose(false).await,
        "connectivity" => {
            let view = d.controller.snapshot();
            return Ok(serde_json::json!(
                jlu_core::connectivity::inspect(&view).await
            ));
        }
        "export_diag" => return d.controller.diagnose(true).await,
        "refresh_gateway" => return d.controller.refresh_gateway().await,
        "check_update" => {
            let mut pending = d.update.try_lock().map_err(|_| "正在检查或安装更新")?;
            *pending = None;
            let demo = d.controller.snapshot().demo;
            let info = jlu_core::update::check(demo).await?;
            let result = serde_json::json!(info);
            if info.can_auto_install {
                *pending = Some(info);
            }
            return Ok(result);
        }
        "open_releases" if !d.checking => {
            native::open_releases();
            return Ok(Value::Null);
        }
        "timeout" => Command::Simulate(Failure::NetworkTimeout),
        "kick" => Command::Simulate(Failure::KickedByOtherDevice),
        "dock_right" if !d.checking => {
            if let Some(w) = app.get_webview_window("main") {
                dock_right(&app, &w);
            }
            return Ok(Value::Null);
        }
        "portal" if !d.checking => {
            native::open_portal();
            return Ok(Value::Null);
        }
        "wifi_portal" if !d.checking => {
            native::open_wifi_portal();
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
            if w.is_minimized().unwrap_or(false) || !w.is_visible().unwrap_or(true) {
                dock_right(&handle, &w);
            }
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
        let (win_w, win_h, win_x, win_y) = right_dock_geometry(&handle);
        let mut builder =
            WebviewWindowBuilder::new(&handle, "main", WebviewUrl::App("index.html".into()))
                .title(if demo {
                    "吉连 · 离线演示"
                } else {
                    "吉连 · 吉林大学校园网"
                })
                .inner_size(win_w, win_h)
                .min_inner_size(370., 560.)
                .position(win_x, win_y)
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
                if !d.checking {
                    dock_right(&handle, &win);
                }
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
    let checking = app.state::<Desktop>().checking;
    let label = if demo {
        "吉连 · 演示"
    } else {
        "吉连 · Rust"
    };
    let status_line = MenuItem::with_id(app, "status_line", "未连接", false, None::<&str>)?;
    let sep0 = PredefinedMenuItem::separator(app)?;
    let show = MenuItem::with_id(app, "show", format!("打开{label}"), true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "连接校园网", true, None::<&str>)?;
    let copy_ip = MenuItem::with_id(app, "copy_ip", "复制当前 IPv4", false, None::<&str>)?;
    let portal = MenuItem::with_id(app, "portal", "校方自助营业厅", true, None::<&str>)?;
    let wifi_portal =
        MenuItem::with_id(app, "wifi_portal", "校园网网页认证入口", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出吉连", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &status_line,
            &sep0,
            &show,
            &toggle,
            &copy_ip,
            &portal,
            &wifi_portal,
            &sep,
            &quit,
        ],
    )?;
    let base_icon = app
        .default_window_icon()
        .cloned()
        .expect("bundled application icon");
    let icon_offline = badge_icon(&base_icon, [148, 163, 184, 255]);
    let icon_online = badge_icon(&base_icon, [16, 185, 129, 255]);
    let icon_warn = badge_icon(&base_icon, [245, 158, 11, 255]);
    let tray = TrayIconBuilder::with_id("main-tray")
        .icon(icon_offline.clone())
        .tooltip(label)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id.as_ref() {
            "show" => open_window(app),
            "quit" => exit(app),
            "portal" => native::open_portal(),
            "wifi_portal" => native::open_wifi_portal(),
            "copy_ip" => {
                let ip = app
                    .state::<Desktop>()
                    .controller
                    .snapshot()
                    .selected
                    .and_then(|a| a.ip);
                if let Some(addr) = ip {
                    if platform::copy_text(&addr.to_string()) {
                        let _ = app.emit("notice", "已复制当前 IPv4 地址");
                    }
                }
            }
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
        let mut last_status_line = String::new();
        let mut last_has_ip = false;
        let mut last_tier = 0u8;
        let mut last_paused_notified = false;
        let mut tip = String::new();
        let mut reminded = String::new();
        let mut last_owner = String::new();
        let mut quota_notified = String::new();
        let mut balance_notified = String::new();
        let mut mac_notified = false;
        loop {
            let v = states.borrow_and_update().clone();
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.emit("session", &v);
            }
            let active = is_active(&v.status);
            let tier = match v.status.as_str() {
                "online" => 1u8,
                "connecting" | "waiting" | "retrying" | "paused" => 2u8,
                _ => 0u8,
            };
            if tier != last_tier {
                let next_icon = match tier {
                    1 => icon_online.clone(),
                    2 => icon_warn.clone(),
                    _ => icon_offline.clone(),
                };
                let _ = tray.set_icon(Some(next_icon));
                last_tier = tier;
            }
            let status_text = match v.status.as_str() {
                "online" => {
                    if let Some(ms) = v.latency {
                        if ms < 10.0 {
                            format!("已连接 · {:.1} ms", ms)
                        } else {
                            format!("已连接 · {:.0} ms", ms)
                        }
                    } else {
                        "已连接".into()
                    }
                }
                "connecting" => "正在连接…".into(),
                "waiting" => "等待有线网络…".into(),
                "retrying" => "准备自动重连…".into(),
                "paused" => "已暂停".into(),
                "suspended" => "已挂起".into(),
                _ => "未连接".into(),
            };
            if status_text != last_status_line {
                let _ = status_line.set_text(&status_text);
                last_status_line = status_text;
            }
            let has_ip = v.selected.as_ref().is_some_and(|a| a.ip.is_some());
            if has_ip != last_has_ip {
                let _ = copy_ip.set_enabled(has_ip);
                last_has_ip = has_ip;
            }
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
            let win_open = app.get_webview_window("main").is_some();
            let allow_toast = !v.demo && !checking && (!v.preferences.quiet || !native::quiet());
            let owner = if v.session_account_id.is_empty() {
                &v.active_account_id
            } else {
                &v.session_account_id
            };
            if &last_owner != owner {
                last_owner.clone_from(owner);
                reminded.clear();
                mac_notified = false;
                balance_notified.clear();
            }
            if !v.reminder_due {
                reminded.clear();
            }
            if !v.quota_due {
                quota_notified.clear();
            }
            if v.status == "paused" && v.failure.is_some() {
                if !last_paused_notified && (win_open || allow_toast) {
                    if win_open {
                        let _ = app.emit("notice", v.message.as_str());
                    } else if allow_toast {
                        native::notify("吉连 · 连接已暂停", &v.message, true);
                    }
                    last_paused_notified = true;
                }
            } else {
                last_paused_notified = false;
            }
            if v.reminder_due {
                hint.push_str("\n已到续费提醒日期");
                if reminded != v.preferences.reminder {
                    if win_open {
                        if !v.preferences.quiet || !native::quiet() {
                            let _ =
                                app.emit("notice", "已到续费提醒日期，请在校方营业厅核对套餐。");
                            reminded = v.preferences.reminder.clone();
                        }
                    } else if allow_toast {
                        native::notify(
                            "吉连 · 续费提醒",
                            "已到续费提醒日期，请在校方营业厅核对套餐。",
                            false,
                        );
                        reminded = v.preferences.reminder.clone();
                    }
                }
            }
            if v.quota_due {
                let q_key = format!("{}GB", v.preferences.quota_gb);
                hint.push_str(&format!("\n本月流量已达预警阈值 {}", q_key));
                if quota_notified != q_key {
                    let msg = format!("本月累计流量已达到预设预警阈值 {}", q_key);
                    if win_open {
                        let _ = app.emit("notice", msg.as_str());
                        quota_notified = q_key;
                    } else if allow_toast {
                        native::notify("吉连 · 流量预警", &msg, true);
                        quota_notified = q_key;
                    }
                }
            }
            if !v.billing.stale && matches!(v.billing.alert.as_str(), "zero" | "arrears") {
                if balance_notified != v.billing.alert {
                    let msg = "校园网预计余额不足，请及时前往校方营业厅缴费。";
                    if win_open {
                        let _ = app.emit("notice", msg);
                        balance_notified = v.billing.alert.clone();
                    } else if allow_toast {
                        native::notify("吉连 · 余额提醒", msg, true);
                        balance_notified = v.billing.alert.clone();
                    }
                }
            } else {
                balance_notified.clear();
            }
            if v.billing.mac_mismatch {
                if !mac_notified {
                    let msg = "当前有线网卡 MAC 与营业厅登记 MAC 不一致，请核对绑定。";
                    if win_open {
                        let _ = app.emit("notice", msg);
                        mac_notified = true;
                    } else if allow_toast {
                        native::notify("吉连 · MAC 核对警告", msg, true);
                        mac_notified = true;
                    }
                }
            } else {
                mac_notified = false;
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
    for op in ["status", "logout", "login", "doctor", "quit"] {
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
            (v["demo"] == true
                && (op != "logout" || v["status"] == "offline")
                && (op != "quit" || v["quitting"] == true))
                .then_some(())
        })
        .await;
        if !matches!(result, Ok(Some(()))) {
            return false;
        }
    }
    matches!(
        tokio::time::timeout(Duration::from_secs(2), server).await,
        Ok(Ok(Ok(())))
    ) && c.ask(Command::Quit).await.is_ok()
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
                            "另一个目录的吉连仍在运行。可从托盘打开它，或在方便断网时退出旧版再打开新版。",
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
            update: tokio::sync::Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            snapshot,
            login,
            save,
            action,
            start_speed,
            connect_account,
            manage_account,
            save_billing,
            import_portal,
            portal_sync,
            repair,
            import_config,
            install_update
        ])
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
                match ipc::serve(c, demo, move || open_window(&opened)).await {
                    Ok(()) => exit(&err_handle),
                    Err(e) => {
                        let _ = err_handle.emit("notice", e);
                    }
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
