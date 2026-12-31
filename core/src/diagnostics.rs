//! Run network probes on an immutable snapshot, outside the session command queue.
use crate::{engine::Snapshot, platform};
use chrono::Local;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time;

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
        "校园网路由",
        a.is_some_and(|s| s.routed),
        "认证目标经所选网卡访问",
        "默认路由未指向所选网卡，若开启了 TUN/VPN 请留意分流",
    );
    item(
        &mut checks,
        "DNS 配置",
        a.is_some_and(|s| s.dns),
        "已配置 DNS 服务器",
        "检查自动获取 DNS 设置",
    );
    let proxy_server: Option<String> = if view.demo {
        item(&mut checks, "系统代理", true, "演示环境未启用系统代理", "");
        None
    } else {
        let proxy = platform::system_proxy();
        let active = proxy.enabled || !proxy.pac_url.is_empty();
        item(
            &mut checks,
            "系统代理",
            !active,
            "未开启系统代理",
            "检测到系统代理已开启；若校园网认证或网页异常请检查分流规则",
        );
        if active {
            Some(if !proxy.server.is_empty() {
                proxy.server
            } else {
                proxy.pac_url
            })
        } else {
            None
        }
    };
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
    if view.demo {
        item(
            &mut checks,
            "校内 DNS 解析",
            true,
            "演示模式跳过真实域名解析",
            "",
        );
        item(
            &mut checks,
            "校内服务可达",
            true,
            "演示模式跳过真实校内探测",
            "",
        );
        item(
            &mut checks,
            "互联网连通",
            true,
            "演示模式跳过真实外网探测",
            "",
        );
        item(
            &mut checks,
            "IPv6 连通性",
            true,
            "演示模式跳过真实 IPv6 探测",
            "",
        );
    } else {
        let probe_timeout = Duration::from_millis(2000);
        let v6_fut = async {
            if !has_v6 {
                return None;
            }
            let addr = match time::timeout(
                probe_timeout,
                tokio::net::lookup_host(("www.baidu.com", 443)),
            )
            .await
            {
                Ok(Ok(mut it)) => it
                    .find(|s| s.is_ipv6())
                    .unwrap_or_else(|| "[2400:3200:baba::1]:443".parse().unwrap()),
                _ => "[2400:3200:baba::1]:443".parse().unwrap(),
            };
            Some(matches!(
                time::timeout(probe_timeout, tokio::net::TcpStream::connect(addr)).await,
                Ok(Ok(_))
            ))
        };
        let (dns_res, campus_res, inet_res, v6_res) = tokio::join!(
            time::timeout(
                probe_timeout,
                tokio::net::lookup_host(("ip.jlu.edu.cn", 443))
            ),
            time::timeout(
                probe_timeout,
                tokio::net::TcpStream::connect(("ip.jlu.edu.cn", 443))
            ),
            time::timeout(
                probe_timeout,
                tokio::net::TcpStream::connect(("www.baidu.com", 443))
            ),
            v6_fut,
        );
        let dns_ok = dns_res.is_ok_and(|r| r.is_ok_and(|mut it| it.next().is_some()));
        let campus_ok = matches!(campus_res, Ok(Ok(_)));
        let inet_ok = matches!(inet_res, Ok(Ok(_)));
        item(
            &mut checks,
            "校内 DNS 解析",
            dns_ok,
            "可正常解析 ip.jlu.edu.cn",
            "无法解析校内域名，请检查 DNS 或确认已接入校园网",
        );
        item(
            &mut checks,
            "校内服务可达",
            campus_ok,
            "可访问吉大自助营业厅 (443)",
            "无法连接校内营业厅，请检查校园网链路与代理",
        );
        item(
            &mut checks,
            "互联网连通",
            inet_ok,
            "外部网络连通正常",
            "尚未连通外部网络（请先完成校园网认证）",
        );
        match v6_res {
            None => push_check(
                &mut checks,
                "IPv6 连通性",
                false,
                "info",
                "",
                "未分配全局 IPv6 地址，跳过探测",
            ),
            Some(true) => push_check(
                &mut checks,
                "IPv6 连通性",
                true,
                "ok",
                "IPv6 外部网络连通正常",
                "",
            ),
            Some(false) => push_check(
                &mut checks,
                "IPv6 连通性",
                false,
                "info",
                "",
                "已分配 IPv6 地址但外网 IPv6 暂不可达（不影响 IPv4 上网）",
            ),
        }
    }
    json!({
        "checks": checks,
        "portOwner": busy.ok().flatten(),
        "proxyServer": proxy_server,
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
