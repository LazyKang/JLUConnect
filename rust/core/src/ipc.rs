//! No username or password is accepted by this pipe. Only same-user local peers can connect.
use crate::{
    engine::{Command, Controller},
    platform,
};
use serde_json::{json, Value};
use std::{os::windows::io::AsRawHandle, path::PathBuf, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::windows::named_pipe::{ClientOptions, ServerOptions},
    time::timeout,
};
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId};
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
                    return Ok::<(), std::io::Error>(());
                }
                let mut input = vec![0; len as usize];
                server.read_exact(&mut input).await?;
                let reply = match input.as_slice() {
                    b"show" => {
                        show();
                        Ok(json!({"ok":true}))
                    }
                    b"status" => Ok(c.snapshot().brief()),
                    b"doctor" => c.ask(Command::Diagnose).await,
                    b"login" => match c.ask(Command::login()).await {
                        Ok(_) => {
                            let mut rx = c.follow();
                            let _ = timeout(
                                Duration::from_secs(7),
                                rx.wait_for(|s| s.status != "connecting"),
                            )
                            .await;
                            let snap = c.snapshot();
                            if snap.failure.is_some() && snap.status != "online" {
                                Err(snap.message.clone())
                            } else {
                                Ok(snap.brief())
                            }
                        }
                        Err(e) => Err(e),
                    },
                    b"logout" => c
                        .ask(Command::Disconnect)
                        .await
                        .map(|_| c.snapshot().brief()),
                    _ => Err("不支持的命令".into()),
                };
                let bytes = serde_json::to_vec(&reply.unwrap_or_else(|msg| json!({"error":msg})))?;
                server.write_u32_le(bytes.len() as u32).await?;
                server.write_all(&bytes).await?;
                server.flush().await?;
                // Leave the pipe connected until the reader consumes the entire frame.
                let _ = timeout(Duration::from_millis(300), server.read_u8()).await;
                Ok(())
            };
            let _ = timeout(Duration::from_secs(10), job).await;
        }
        server = next;
    }
}
pub fn desktop_path() -> Option<PathBuf> {
    Some(
        std::env::current_exe()
            .ok()?
            .with_file_name("jlu-connect.exe"),
    )
}
