//! Run network probes on an immutable snapshot, outside the session command queue.
use crate::{
    connectivity::{self, State},
    engine::Snapshot,
    platform,
};
use chrono::Local;
use serde_json::{json, Value};

async fn diagnosis(view: &Snapshot) -> Value {
    let a = view.selected.as_ref();
    let (_, server_port) = view.preferences.resolved_server();
    let busy = if view.demo {
        Ok(None)
    } else {
        platform::port_owner_on(a.and_then(|x| x.ip), server_port)
    };
    let mut checks = vec![];
    fn push_check(
        checks: &mut Vec<Value>,
        name: &str,
        ok: bool,
        level: &str,
        good: &str,
        hint: &str,
    ) {
        checks.push(json!({
            "name": name,
            "ok": ok,
            "level": level,
            "hint": if ok { good } else { hint }
        }));
    }
    let item = |checks: &mut Vec<Value>, name: &str, ok: bool, good: &str, hint: &str| {
        push_check(checks, name, ok, if ok { "ok" } else { "warn" }, good, hint);
    };
    item(
        &mut checks,
        "有线网卡",
        a.is_some(),
        "已识别物理以太网接口",
        "请在设置中选择物理有线网卡",
    );
    item(
        &mut checks,
        "有线链路",
        a.is_some_and(|s| s.up),
        "网线已接入",
        "检查网线和墙面接口",
    );
    item(
        &mut checks,
        "IPv4 地址",
        a.is_some_and(|s| s.ip.is_some()),
        "已分配可用地址",
        "检查网卡 IPv4 与 DHCP 配置",
    );
    let has_v6 = a.is_some_and(|s| s.ipv6.is_some());
    push_check(
        &mut checks,
        "IPv6 地址",
        has_v6,
        if has_v6 { "ok" } else { "info" },
        if view.demo {
            "已分配演示 IPv6 地址"
        } else {
            "已分配全局 IPv6 地址"
        },
        "未获取到全局 IPv6 地址（不影响 IPv4 上网）",
    );
    item(
        &mut checks,
        "DNS 配置",
        a.is_some_and(|s| s.dns),
        "已配置 DNS 服务器",
        "检查自动获取 DNS 设置",
    );
    let health = connectivity::inspect(view).await;
    let proxy = if view.demo {
        platform::SystemProxy::default()
    } else {
        platform::system_proxy()
    };
    let mut proxy_dead = false;
    if !view.demo && proxy.enabled {
        if let Some(addr) = platform::parse_local_proxy_addr(&proxy.server) {
            proxy_dead = tokio::time::timeout(
                std::time::Duration::from_millis(400),
                tokio::net::TcpStream::connect(addr),
            )
            .await
            .map(|r| r.is_err())
            .unwrap_or(true);
        }
    }
    if proxy_dead {
        push_check(
            &mut checks,
            "系统代理",
            false,
            "warn",
            "未启用系统代理",
            "检测到系统代理指向的本机端口无响应，可能导致浏览器无法上网，建议一键关闭系统代理",
        );
    } else {
        push_check(
            &mut checks,
            "系统代理",
            !health.proxy,
            "info",
            "未启用系统代理",
            "检测到代理或 PAC。检测按有线地址直连，浏览器结果可能不同",
        );
    }
    if view.wireless.kind == "jlu_wifi" {
        push_check(
            &mut checks,
            "校园无线场景",
            true,
            "info",
            &format!("已识别校园无线 {}，可使用网页认证入口", view.wireless.ssid),
            "",
        );
    } else if view.wireless.kind == "hotspot" {
        push_check(
            &mut checks,
            "无线网络场景",
            true,
            "info",
            "当前通过无线/热点联网，有线认证处于待机状态",
            "",
        );
    }
    for (name, route) in [
        ("认证流量路由", health.campus_route),
        ("外网流量路由", health.public_route),
    ] {
        let hint = connectivity::route_hint(route);
        push_check(&mut checks, name, route == "wired", "info", hint, hint);
    }
    item(
        &mut checks,
        "客户端冲突",
        !view.legacy_busy,
        "未检测到旧版吉连占用",
        "请在方便断网时从旧版托盘退出",
    );
    item(
        &mut checks,
        "认证端口",
        matches!(busy, Ok(None)),
        "未发现其他程序占用",
        "检查本机 UDP 认证端口占用情况",
    );
    item(
        &mut checks,
        "认证会话",
        view.status == "online",
        "会话已建立",
        "尚未建立会话，请查看首页",
    );
    if !view.billing.registered_mac.is_empty() {
        item(
            &mut checks,
            "登记 MAC 核对",
            !view.billing.mac_mismatch,
            "当前有线网卡 MAC 与营业厅登记一致",
            "当前有线网卡 MAC 与营业厅登记不一致，请前往营业厅核对变更",
        );
    }
    for (name, status, hint) in [
        (
            "校内 DNS 解析",
            if health.campus == State::DnsFailed {
                State::DnsFailed
            } else if health.campus == State::Unavailable {
                State::Unavailable
            } else {
                State::Ok
            },
            "系统可解析校内域名",
        ),
        ("校内服务可达", health.campus, "校方营业厅已响应 HTTPS 请求"),
        ("互联网连通", health.internet, "外网检测返回了预期的内容"),
        ("IPv6 连通性", health.ipv6, "通过所选 IPv6 地址验证了外网"),
    ] {
        let level = if status == State::Ok {
            "ok"
        } else if name == "IPv6 连通性" {
            "info"
        } else {
            "warn"
        };
        push_check(
            &mut checks,
            name,
            status == State::Ok,
            level,
            if view.demo {
                "模拟检测正常"
            } else {
                hint
            },
            status.hint(),
        );
    }
    json!({
        "checks": checks,
        "portOwner": busy.ok().flatten(),
        "proxyDead": proxy_dead,
        "proxyEnabled": proxy.enabled,
        "connectivity": health,
        "demo": view.demo
    })
}

pub(crate) async fn run(view: &Snapshot, export: bool) -> Result<Value, String> {
    let diag = diagnosis(view).await;
    if !export {
        return Ok(diag);
    }
    let mut lines = vec![
        format!(
            "吉连 · JLU Connect {} 脱敏排障报告（{}）",
            env!("CARGO_PKG_VERSION"),
            if view.demo {
                "离线演示"
            } else {
                "实网模式"
            }
        ),
        format!("生成时间: {}", Local::now().format("%Y-%m-%d %H:%M:%S")),
        format!(
            "状态: {} · 失败代码: {}",
            view.status,
            view.failure
                .map(|f| format!("{f:?}"))
                .unwrap_or_else(|| "无".into())
        ),
        format!(
            "网卡概览: 协商速率 {} Mbps · IPv4 {} · IPv6 {}",
            view.selected.as_ref().map(|a| a.speed).unwrap_or(0),
            if view.selected.as_ref().is_some_and(|a| a.ip.is_some()) {
                "已获取"
            } else {
                "未获取"
            },
            if view.selected.as_ref().is_some_and(|a| a.ipv6.is_some()) {
                "已获取"
            } else {
                "未获取"
            }
        ),
        String::new(),
        "【诊断结果】".into(),
    ];
    if let Some(arr) = diag["checks"].as_array() {
        for row in arr {
            let tag = if row["ok"] == true {
                "通过"
            } else if row["level"] == "info" {
                "提示"
            } else {
                "待检查"
            };
            lines.push(format!(
                "[{tag}] {} · {}",
                row["name"].as_str().unwrap_or_default(),
                row["hint"].as_str().unwrap_or_default()
            ));
        }
    }
    if !view.demo {
        let logs = crate::log::read_recent(40);
        if !logs.is_empty() {
            lines.push(String::new());
            lines.push("【近期脱敏日志】".into());
            lines.extend(logs);
        }
    }
    lines.push(String::new());
    lines.push("说明: 已省略账号、IPv4/IPv6 地址、MAC 地址、代理地址及进程信息。".into());
    Ok(json!({ "text": lines.join("\n") }))
}
