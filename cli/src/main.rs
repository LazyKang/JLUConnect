use jlu_core::ipc;
use std::process::ExitCode;
#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--check-platform") {
        let list = jlu_core::platform::adapters();
        let current = jlu_core::platform::select(&list, "");
        let ports = jlu_core::platform::port_owner(current.as_ref().and_then(|a| a.ip));
        println!(
            "{}",
            serde_json::json!({"adapters":list.len(),"selected":current.is_some(),
            "route":current.is_some_and(|a|a.ready()),"legacyRunning":jlu_core::platform::legacy_busy(),
            "portInUse":matches!(ports,Ok(Some(_))),"portChecked":ports.is_ok()})
        );
        return ExitCode::SUCCESS;
    }
    let mut op = None;
    let mut demo = false;
    let mut json = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--demo" => demo = true,
            "--json" => json = true,
            "login" | "logout" | "status" | "doctor" | "show" | "quit" if op.is_none() => {
                op = Some(arg)
            }
            "--help" | "-h" => {
                op = None;
                break;
            }
            _ => {
                eprintln!("参数无效。请使用 --help，命令行不接收账号或密码。");
                return ExitCode::FAILURE;
            }
        }
    }
    let Some(op) = op else {
        println!("吉连 {} · jlu-cli status | login | logout | doctor | show | quit  [--json] [--demo]\n通过当前用户的本地管道控制同目录的 Rust 客户端。login 只使用已保存的账号。quit 正常退出并保留下次自动登录设置。",env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    };
    let mut result = ipc::send(&op, demo).await;
    if result.is_err() && op == "show" {
        if let Some(path) = ipc::desktop_path() {
            let mut cmd = std::process::Command::new(path);
            if demo {
                cmd.arg("--demo");
            }
            if cmd.spawn().is_ok() {
                result = Ok(serde_json::json!({"ok":true}))
            }
        }
    }
    match result {
        Ok(v) => {
            if json {
                println!("{v}")
            } else if op == "quit" {
                println!("已请求退出吉连")
            } else if let Some(checks) = v["checks"].as_array() {
                for row in checks {
                    println!(
                        "{}  {}  {}",
                        if row["ok"] == true {
                            "通过"
                        } else {
                            "检查"
                        },
                        row["name"].as_str().unwrap_or_default(),
                        row["hint"].as_str().unwrap_or_default()
                    )
                }
            } else if let Some(s) = v["status"].as_str() {
                println!(
                    "{}{} · {}",
                    if demo { "[演示] " } else { "" },
                    s,
                    v["message"].as_str().unwrap_or_default()
                )
            } else {
                println!("已请求打开吉连")
            }
            ExitCode::SUCCESS
        }
        Err(msg) => {
            if json {
                println!("{}", serde_json::json!({"error":msg}))
            } else {
                eprintln!("{msg}")
            }
            ExitCode::FAILURE
        }
    }
}
