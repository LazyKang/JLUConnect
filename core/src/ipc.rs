//! Local same-user IPC (Windows Named Pipe / Unix Domain Socket).
//! No username or password is accepted by this channel.
use crate::{
    engine::{Command, Controller},
    platform,
};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

async fn dispatch(
    op: &[u8],
    c: &Controller,
    show: &(impl Fn() + Send + Sync),
) -> Result<Value, String> {
    match op {
        b"show" => {
            show();
            Ok(json!({"ok": true}))
        }
        // The listener returns after acknowledging quit. The desktop then runs its
        // normal tray-exit path, which does not record a manual disconnect.
        b"quit" => Ok(json!({"quitting": true, "demo": c.snapshot().demo})),
        b"status" => Ok(c.snapshot().brief()),
        b"doctor" => c.diagnose(false).await,
        b"login" => match c.ask(Command::login()).await {
            Ok(_) => {
                let mut rx = c.follow();
                let _ = timeout(
                    Duration::from_secs(7),
                    rx.wait_for(|s| s.status != "connecting"),
                )
                .await;
                let snap = c.snapshot();
                if snap.status == "online" {
                    Ok(snap.brief())
                } else {
                    Err(snap.message)
                }
            }
            Err(e) => Err(e),
        },
        b"logout" => {
            c.ask(Command::Disconnect).await?;
            Ok(c.snapshot().brief())
        }
        _ => Err("未知命令".into()),
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};
    use windows_sys::Win32::System::Pipes::{
        GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    };

    fn verify(handle: std::os::windows::io::RawHandle, client: bool) -> bool {
        let mut pid = 0;
        let result = unsafe {
            if client {
                GetNamedPipeClientProcessId(handle, &mut pid)
            } else {
                GetNamedPipeServerProcessId(handle, &mut pid)
            }
        };
        if result == 0 {
            return false;
        }
        let Some(path) = platform::process_path(pid, true) else {
            return false;
        };
        let Ok(own) = std::env::current_exe() else {
            return false;
        };
        let Some(folder) = own.parent() else {
            return false;
        };
        let Ok(dir) = folder.canonicalize() else {
            return false;
        };
        let Ok(peer) = path.canonicalize() else {
            return false;
        };
        peer.parent() == Some(dir.as_path())
            && peer.file_name().is_some_and(|s| {
                let name = s.to_string_lossy();
                name.eq_ignore_ascii_case("jlu-connect.exe")
                    || (client && name.eq_ignore_ascii_case("jlu-cli.exe"))
            })
    }

    pub async fn send(op: &str, demo: bool) -> Result<Value, String> {
        let name = platform::pipe_name(demo).map_err(|_| "无法确定当前用户")?;
        let fut = async {
            let mut s = ClientOptions::new()
                .open(&name)
                .map_err(|_| "请先启动同目录的吉连 Rust 版")?;
            if !verify(s.as_raw_handle(), false) {
                return Err("未能确认后台程序的身份".into());
            }
            if op.len() > 24 {
                return Err("未知命令".into());
            }
            s.write_u8(op.len() as u8).await.map_err(|_| "请求失败")?;
            s.write_all(op.as_bytes()).await.map_err(|_| "请求失败")?;
            let n = s.read_u32_le().await.map_err(|_| "后台无回应")?;
            if n > 65536 {
                return Err("后台响应过长".into());
            }
            let mut bytes = vec![0; n as usize];
            s.read_exact(&mut bytes).await.map_err(|_| "响应不完整")?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| "响应格式有误")?;
            if let Some(msg) = v["error"].as_str() {
                return Err(msg.to_string());
            }
            Ok(v)
        };
        timeout(Duration::from_secs(10), fut)
            .await
            .map_err(|_| "后台响应超时")?
    }

    pub async fn serve(
        c: Controller,
        demo: bool,
        show: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        let name = platform::pipe_name(demo).map_err(|_| "无法确定当前用户")?;
        let mut server = ServerOptions::new()
            .reject_remote_clients(true)
            .first_pipe_instance(true)
            .max_instances(2)
            .create(&name)
            .map_err(|_| "无法建立本地通道")?;
        loop {
            server.connect().await.map_err(|_| "本地通信失败")?;
            let next = ServerOptions::new()
                .reject_remote_clients(true)
                .max_instances(2)
                .create(&name)
                .map_err(|_| "新通道建立失败")?;
            if verify(server.as_raw_handle(), true) {
                let job = async {
                    let len = server.read_u8().await?;
                    if len == 0 || len > 24 {
                        return Ok::<bool, std::io::Error>(false);
                    }
                    let mut input = vec![0; len as usize];
                    server.read_exact(&mut input).await?;
                    let reply = dispatch(&input, &c, &show).await;
                    let body = serde_json::to_vec(&match reply {
                        Ok(v) => v,
                        Err(e) => json!({"error": e}),
                    })
                    .unwrap_or_default();
                    server.write_u32_le(body.len() as u32).await?;
                    server.write_all(&body).await?;
                    Ok(input == b"quit")
                };
                if let Ok(Ok(true)) = timeout(Duration::from_secs(12), job).await {
                    return Ok(());
                }
            }
            server = next;
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::{UnixListener, UnixStream};

    pub async fn send(op: &str, demo: bool) -> Result<Value, String> {
        let path = platform::pipe_name(demo).map_err(|_| "无法确定当前用户")?;
        let fut = async {
            let mut s = UnixStream::connect(&path)
                .await
                .map_err(|_| "请先启动同目录的吉连桌面端")?;
            if op.len() > 24 {
                return Err("未知命令".into());
            }
            s.write_u8(op.len() as u8).await.map_err(|_| "请求失败")?;
            s.write_all(op.as_bytes()).await.map_err(|_| "请求失败")?;
            let n = s.read_u32_le().await.map_err(|_| "后台无回应")?;
            if n > 65536 {
                return Err("后台响应过长".into());
            }
            let mut bytes = vec![0; n as usize];
            s.read_exact(&mut bytes).await.map_err(|_| "响应不完整")?;
            let v: Value = serde_json::from_slice(&bytes).map_err(|_| "响应格式有误")?;
            if let Some(msg) = v["error"].as_str() {
                return Err(msg.to_string());
            }
            Ok(v)
        };
        timeout(Duration::from_secs(10), fut)
            .await
            .map_err(|_| "后台响应超时")?
    }

    pub async fn serve(
        c: Controller,
        demo: bool,
        show: impl Fn() + Send + Sync + 'static,
    ) -> Result<(), String> {
        let path = platform::pipe_name(demo).map_err(|_| "无法确定当前用户")?;
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).map_err(|_| "无法建立本地通道")?;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        loop {
            let (mut stream, _) = listener.accept().await.map_err(|_| "本地通信失败")?;
            let job = async {
                let len = stream.read_u8().await?;
                if len == 0 || len > 24 {
                    return Ok::<bool, std::io::Error>(false);
                }
                let mut input = vec![0; len as usize];
                stream.read_exact(&mut input).await?;
                let reply = dispatch(&input, &c, &show).await;
                let body = serde_json::to_vec(&match reply {
                    Ok(v) => v,
                    Err(e) => json!({"error": e}),
                })
                .unwrap_or_default();
                stream.write_u32_le(body.len() as u32).await?;
                stream.write_all(&body).await?;
                Ok(input == b"quit")
            };
            if let Ok(Ok(true)) = timeout(Duration::from_secs(12), job).await {
                return Ok(());
            }
        }
    }
}

pub use imp::{send, serve};

pub fn desktop_path() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) {
        "jlu-connect.exe"
    } else {
        "jlu-connect"
    };
    let path = std::env::current_exe().ok()?.parent()?.join(name);
    path.is_file().then_some(path)
}
