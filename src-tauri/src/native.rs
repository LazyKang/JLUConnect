use super::*;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::{
        ptr::{null, null_mut},
        sync::OnceLock,
    };
    use windows_sys::Win32::{
        Foundation::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    };

    static APP: OnceLock<tauri::AppHandle> = OnceLock::new();
    static HOTKEY: AtomicBool = AtomicBool::new(false);
    static HWND_CELL: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    static NOTIFY_GEN: AtomicUsize = AtomicUsize::new(0);
    const WM_SYNC_HOTKEY: u32 = WM_APP + 1;
    const NOTIFY_UID: u32 = 9001;

    fn copy_wide(dst: &mut [u16], s: &str) {
        if dst.is_empty() {
            return;
        }
        let mut i = 0;
        for unit in s.encode_utf16() {
            if i + 1 >= dst.len() {
                break;
            }
            dst[i] = unit;
            i += 1;
        }
        dst[i] = 0;
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    pub fn error(msg: &str) {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(msg).as_ptr(),
                wide("吉连 · Rust 版").as_ptr(),
                MB_OK | MB_ICONWARNING,
            );
        }
    }
    pub fn confirm(msg: &str) -> bool {
        unsafe {
            MessageBoxW(
                null_mut(),
                wide(msg).as_ptr(),
                wide("吉连").as_ptr(),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2,
            ) == IDYES
        }
    }
    pub fn quiet() -> bool {
        let mut state = 0;
        unsafe { SHQueryUserNotificationState(&mut state) == 0 && matches!(state, 2..=4) }
    }
    pub fn open_portal() {
        unsafe {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                wide("https://ip.jlu.edu.cn/pay/").as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
    pub fn open_wifi_portal() {
        unsafe {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                wide("http://10.100.61.3/").as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
    pub fn open_releases() {
        unsafe {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                wide(jlu_core::update::RELEASES_URL).as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
    pub fn notify(title: &str, body: &str, warning: bool) {
        let raw = HWND_CELL.load(Ordering::Acquire);
        if raw == 0 {
            return;
        }
        let gen = NOTIFY_GEN.fetch_add(1, Ordering::AcqRel) + 1;
        let hwnd = raw as HWND;
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: NOTIFY_UID,
            uFlags: NIF_INFO | NIF_ICON | NIF_TIP,
            hIcon: unsafe {
                let icon = LoadIconW(GetModuleHandleW(null()), 32512 as *const u16);
                if icon.is_null() {
                    LoadIconW(null_mut(), 32512 as *const u16)
                } else {
                    icon
                }
            },
            dwInfoFlags: if warning { NIIF_WARNING } else { NIIF_INFO },
            ..Default::default()
        };
        copy_wide(&mut nid.szTip, "吉连 · JLU Connect");
        copy_wide(&mut nid.szInfoTitle, title);
        copy_wide(&mut nid.szInfo, body);
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &nid);
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
        let hwnd_raw = raw;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(9));
            if NOTIFY_GEN.load(Ordering::Acquire) == gen {
                let cleanup = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd_raw as HWND,
                    uID: NOTIFY_UID,
                    ..Default::default()
                };
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &cleanup);
                }
            }
        });
    }
    pub fn open_path(path: &std::path::Path) {
        let target = wide(&path.to_string_lossy());
        unsafe {
            ShellExecuteW(
                null_mut(),
                wide("open").as_ptr(),
                target.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            );
        }
    }
    unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        let Some(app) = APP.get() else {
            return DefWindowProcW(hwnd, msg, w, l);
        };
        let c = app.state::<Desktop>().controller.clone();
        match msg {
            WM_HOTKEY => {
                open_window(app);
                0
            }
            WM_SYNC_HOTKEY => {
                let enabled = w != 0;
                if enabled != HOTKEY.load(Ordering::Acquire) {
                    if enabled {
                        if RegisterHotKey(hwnd, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x4a) == 0
                        {
                            tauri::async_runtime::spawn(async move {
                                let _ = c.ask(Command::DisableHotkey).await;
                            });
                            let _ = app.emit("notice", "Ctrl + Alt + J 已被其他应用占用");
                        } else {
                            HOTKEY.store(true, Ordering::Release);
                        }
                    } else {
                        UnregisterHotKey(hwnd, 1);
                        HOTKEY.store(false, Ordering::Release);
                    }
                }
                0
            }
            WM_DESTROY => {
                if HOTKEY.swap(false, Ordering::AcqRel) {
                    UnregisterHotKey(hwnd, 1);
                }
                let cleanup = NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: NOTIFY_UID,
                    ..Default::default()
                };
                Shell_NotifyIconW(NIM_DELETE, &cleanup);
                HWND_CELL.store(0, Ordering::Release);
                0
            }
            WM_POWERBROADCAST => {
                if w == PBT_APMSUSPEND as usize {
                    let _ = tauri::async_runtime::block_on(bounded(c, Command::Suspend));
                } else if w == PBT_APMRESUMEAUTOMATIC as usize
                    || w == PBT_APMRESUMESUSPEND as usize
                {
                    tauri::async_runtime::spawn(async move {
                        let _ = c.ask(Command::Resume).await;
                    });
                }
                1
            }
            WM_QUERYENDSESSION => {
                let _ = tauri::async_runtime::block_on(bounded(c, Command::Suspend));
                1
            }
            WM_ENDSESSION => {
                if w == 0 {
                    tauri::async_runtime::spawn(async move {
                        let _ = c.ask(Command::Resume).await;
                    });
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
    async fn bounded(c: Controller, cmd: Command) {
        let _ = tokio::time::timeout(Duration::from_millis(1250), c.ask(cmd)).await;
    }
    pub fn listen(app: tauri::AppHandle) {
        let _ = APP.set(app.clone());
        let controller = app.state::<Desktop>().controller.clone();
        std::thread::spawn(move || unsafe {
            let class = wide("JLUConnectRustSessionEvents");
            let instance = GetModuleHandleW(null());
            let wc = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                null(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            if hwnd.is_null() {
                return;
            }
            HWND_CELL.store(hwnd as isize, Ordering::Release);
            let initial = controller.snapshot().preferences.hotkey;
            if initial {
                PostMessageW(hwnd, WM_SYNC_HOTKEY, 1, 0);
            }
            let mut rx = controller.follow();
            tauri::async_runtime::spawn(async move {
                let mut last = initial;
                while rx.changed().await.is_ok() {
                    let enabled = rx.borrow_and_update().preferences.hotkey;
                    if enabled != last {
                        last = enabled;
                        let raw = HWND_CELL.load(Ordering::Acquire);
                        if raw != 0 {
                            PostMessageW(raw as HWND, WM_SYNC_HOTKEY, enabled as usize, 0);
                        }
                    }
                }
            });
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::process::{Command as Proc, Stdio};

    fn open_target(target: &str) {
        #[cfg(target_os = "macos")]
        let bin = "open";
        #[cfg(not(target_os = "macos"))]
        let bin = "xdg-open";
        let _ = Proc::new(bin)
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    pub fn error(msg: &str) {
        eprintln!("[JLUConnect] {msg}");
    }
    pub fn confirm(_msg: &str) -> bool {
        true
    }
    pub fn quiet() -> bool {
        false
    }
    pub fn open_portal() {
        open_target("https://ip.jlu.edu.cn/pay/");
    }
    pub fn open_wifi_portal() {
        open_target("http://10.100.61.3/");
    }
    pub fn open_releases() {
        open_target(jlu_core::update::RELEASES_URL);
    }
    pub fn notify(title: &str, body: &str, _warning: bool) {
        #[cfg(target_os = "macos")]
        let _ = Proc::new("osascript")
            .args([
                "-e",
                &format!(
                    "display notification {:?} with title {:?}",
                    body, title
                ),
            ])
            .spawn();
        #[cfg(not(target_os = "macos"))]
        let _ = Proc::new("notify-send").args([title, body]).spawn();
    }
    pub fn open_path(path: &std::path::Path) {
        open_target(&path.to_string_lossy());
    }
    pub fn listen(_app: tauri::AppHandle) {}
}

pub use imp::*;
