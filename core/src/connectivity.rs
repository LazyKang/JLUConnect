//! Small, non-authenticating checks. Never feed a public probe failure into the reconnect policy.
use crate::{engine::Snapshot, platform};
use reqwest::{redirect::Policy, Client};
use serde::Serialize;
use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};
use tokio::{net::lookup_host, time::timeout};

#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub enum State {
    Ok,
    Unavailable,
    DnsFailed,
    Timeout,
    Intercepted,
    Unreachable,
}
impl State {
    pub fn hint(self) -> &'static str {
        match self {
            Self::Ok => "正常",
            Self::Unavailable => "无可用地址",
            Self::DnsFailed => "解析失败",
            Self::Timeout => "检测超时",
            Self::Intercepted => "响应异常，可能需要网页认证",
            Self::Unreachable => "暂未验证",
        }
    }
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Connectivity {
    pub campus: State,
    pub internet: State,
    pub ipv6: State,
    pub dns: State,
    pub proxy: bool,
    pub campus_route: &'static str,
    pub public_route: &'static str,
    pub checked_at: i64,
}
const CAMPUS: &str = "ip.jlu.edu.cn";
const PUBLIC: &str = "www.msftconnecttest.com";
const PUBLIC_V6: &str = "ipv6.msftconnecttest.com";
const BUDGET: Duration = Duration::from_millis(3800);
const MARKER: &[u8] = b"Microsoft Connect Test";

pub(crate) fn client_for(
    local: IpAddr,
    host: &str,
    remote: SocketAddr,
    limit: Duration,
) -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .local_address(local)
        .resolve(host, remote)
        .timeout(limit)
        .connect_timeout(Duration::from_secs(4))
        .user_agent(concat!("JLUConnect/", env!("CARGO_PKG_VERSION")))
        .build()
}

fn classify(status: u16, campus: bool, body: &[u8]) -> State {
    if campus && (200..400).contains(&status) {
        return State::Ok;
    }
    if status == 200 && body == MARKER {
        State::Ok
    } else if (200..400).contains(&status) || matches!(status, 407 | 511) {
        State::Intercepted
    } else {
        State::Unreachable
    }
}

async fn check(local: Option<IpAddr>, host: &'static str, campus: bool) -> (State, Option<IpAddr>) {
    let Some(local) = local else {
        return (State::Unavailable, None);
    };
    let port = if campus { 443 } else { 80 };
    let started = tokio::time::Instant::now();
    let Ok(Ok(mut addresses)) =
        timeout(Duration::from_millis(1500), lookup_host((host, port))).await
    else {
        return (State::DnsFailed, None);
    };
    let Some(addr) = addresses.find(|a| a.is_ipv4() == local.is_ipv4()) else {
        return (State::DnsFailed, None);
    };
    let url = if campus {
        format!("https://{host}/pay/")
    } else {
        format!("http://{host}/connecttest.txt")
    };
    let check = async {
        let client = client_for(local, host, addr, BUDGET)?;
        let mut response = client
            .get(url)
            .header("Cache-Control", "no-cache")
            .send()
            .await?;
        let status = response.status().as_u16();
        let mut body = Vec::new();
        if !campus && status == 200 {
            while let Some(bytes) = response.chunk().await? {
                if bytes.len() + body.len() > MARKER.len() {
                    return Ok(State::Intercepted);
                }
                body.extend_from_slice(&bytes);
            }
        }
        Ok::<_, reqwest::Error>(classify(status, campus, &body))
    };
    let state = match timeout(BUDGET.saturating_sub(started.elapsed()), check).await {
        Ok(Ok(s)) => s,
        Err(_) => State::Timeout,
        Ok(Err(e)) if e.is_timeout() => State::Timeout,
        _ => State::Unreachable,
    };
    (state, Some(addr.ip()))
}

pub async fn inspect(view: &Snapshot) -> Connectivity {
    let mut info = Connectivity {
        campus: State::Unavailable,
        internet: State::Unavailable,
        ipv6: State::Unavailable,
        dns: State::Unavailable,
        proxy: false,
        campus_route: "unknown",
        public_route: "unknown",
        checked_at: chrono::Utc::now().timestamp(),
    };
    if view.demo {
        return Connectivity {
            campus: State::Ok,
            internet: State::Ok,
            ipv6: State::Ok,
            dns: State::Ok,
            campus_route: "wired",
            public_route: "wired",
            ..info
        };
    }
    let p = platform::system_proxy();
    info.proxy = p.enabled || !p.pac_url.is_empty();
    let Some(a) = view.selected.as_ref().filter(|a| a.up) else {
        return info;
    };
    info.campus_route = platform::route_to(view.preferences.resolved_server().0, a.index);
    let (campus, internet, v6) = tokio::join!(
        check(a.ip.map(IpAddr::V4), CAMPUS, true),
        check(a.ip.map(IpAddr::V4), PUBLIC, false),
        check(a.ipv6.map(IpAddr::V6), PUBLIC_V6, false)
    );
    info.campus = campus.0;
    info.internet = internet.0;
    info.ipv6 = v6.0;
    info.dns = if a.ip.is_none() {
        State::Unavailable
    } else if campus.1.is_some() && internet.1.is_some() {
        State::Ok
    } else {
        State::DnsFailed
    };
    if let Some(IpAddr::V4(ip)) = internet.1 {
        info.public_route = platform::route_to(ip, a.index);
    }
    info.checked_at = chrono::Utc::now().timestamp();
    info
}
pub fn route_hint(kind: &str) -> &'static str {
    match kind {
        "wired" => "经所选有线网卡",
        "clash" => "系统路由指向 Clash、Mihomo 或同类虚拟网卡，请检查分流",
        "tunnel" => "系统路由指向 TUN 或 VPN，请核对校园网直连规则",
        "other" => "系统路由指向其他网卡，请检查 Wi-Fi 和多网卡优先级",
        _ => "无法确认系统路由",
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirects_and_login_forms_do_not_pass_an_internet_test() {
        assert_eq!(classify(200, false, MARKER), State::Ok);
        assert_eq!(
            classify(200, false, b"<html>login</html>"),
            State::Intercepted
        );
        assert_eq!(classify(302, false, MARKER), State::Intercepted);
        assert_eq!(classify(511, false, b""), State::Intercepted);
        assert_eq!(classify(502, true, b""), State::Unreachable);
    }
    #[tokio::test]
    async fn no_address_does_not_try_the_default_route() {
        assert_eq!(check(None, PUBLIC, false).await, (State::Unavailable, None));
    }
}
