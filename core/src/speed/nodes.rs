//! Pick an endpoint only after an explicit speed-test request. Never mix local and WAN results.
use super::*;
use std::net::Ipv6Addr;

pub(super) struct Node {
    pub target: Target,
    pub source: IpAddr,
    pub remote: IpAddr,
    pub client: Client,
}

fn global6(ip: Ipv6Addr) -> bool {
    let [a, b, ..] = ip.segments();
    a & 0xe000 == 0x2000
        && !(a == 0x2001 && (b == 0xdb8 || b <= 0x1ff))
        && a != 0x2002
        && (a & 0xfff0 != 0x3ff0)
}

fn source(a: &Adapter, family: Family) -> Outcome<IpAddr> {
    match family {
        Family::Ipv4 => a.ip.map(IpAddr::V4).ok_or("当前有线网卡缺少 IPv4 地址"),
        Family::Ipv6 => a
            .ipv6
            .filter(|v| global6(*v))
            .map(IpAddr::V6)
            .ok_or("当前有线网卡没有可用的公网 IPv6 地址，请检查网络或手动选择 IPv4"),
    }
}

fn valid(addr: IpAddr, family: Family) -> bool {
    match (addr, family) {
        (IpAddr::V4(ip), Family::Ipv4) => public_target(ip),
        (IpAddr::V6(ip), Family::Ipv6) => global6(ip),
        _ => false,
    }
}

fn routed(remote: IpAddr, adapter: &Adapter) -> bool {
    match remote {
        IpAddr::V4(v) => platform::route_to(v, adapter.index) == "wired",
        IpAddr::V6(v) => platform::v6_on_adapter(v, adapter),
    }
}

const ROUTE_ERROR: &str = "测速路由未指向所选有线网卡，请核对代理、VPN 或其他网卡";
impl Node {
    pub(super) fn check(&self, a: &Adapter) -> Outcome<()> {
        routed(self.remote, a).then_some(()).ok_or(ROUTE_ERROR)
    }
}

pub(super) fn data_response(resp: &reqwest::Response) -> bool {
    resp.status().is_success()
        && !resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                let v = v.to_ascii_lowercase();
                v.starts_with("text/html") || v.starts_with("application/json")
            })
}

async fn resolve(a: &Adapter, local: IpAddr, family: Family, target: Target) -> Outcome<Node> {
    let host = target.host();
    let port = target.port();
    let mut found = false;
    let remote = timeout(
        Duration::from_secs(4),
        tokio::net::lookup_host((host, port)),
    )
    .await
    .map_err(|_| "测速节点解析超时")?
    .map_err(|_| "测速节点解析失败")?
    .map(|v| v.ip())
    .filter(|addr| valid(*addr, family))
    .find(|addr| {
        found = true;
        routed(*addr, a)
    })
    .ok_or_else(|| {
        if found {
            ROUTE_ERROR
        } else if family == Family::Ipv6 {
            "此节点没有可用的 IPv6 地址，请换节点或手动选择 IPv4"
        } else {
            "此节点没有可用的公网 IPv4 地址，请检查代理或更换节点"
        }
    })?;
    let client =
        speed_client(local, host, (remote, port).into()).map_err(|_| "无法初始化测速连接")?;
    Ok(Node {
        target,
        source: local,
        remote,
        client,
    })
}

const EXTERNAL: [Target; 2] = [Target::Cernet, Target::Cloudflare];

async fn probe(a: Adapter, local: IpAddr, family: Family, target: Target) -> Outcome<Node> {
    let node = resolve(&a, local, family, target).await?;
    let nonce = chrono::Utc::now().timestamp_micros();
    let url = match target {
        Target::Cernet => format!(
            "{}/backend/garbage.php?ckSize=1&r={nonce}",
            target.base_url()
        ),
        Target::Cloudflare => format!("{}/__down?bytes=16384&r={nonce}", target.base_url()),
        Target::Campus => return Err("校内节点需要手动选择"),
    };
    let mut resp = node
        .client
        .get(url)
        .header("Cache-Control", "no-cache")
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .map_err(|_| "节点探测失败")?;
    if !data_response(&resp)
        || !resp
            .chunk()
            .await
            .ok()
            .flatten()
            .is_some_and(|b| !b.is_empty())
    {
        return Err("节点未返回测速数据");
    }
    Ok(node)
}

async fn first_valid(mut pending: JoinSet<Outcome<Node>>) -> Outcome<Node> {
    while let Some(result) = pending.join_next().await {
        if let Ok(Ok(node)) = result {
            pending.shutdown().await;
            return Ok(node);
        }
    }
    Err("没有可用的校外测速节点，请检查协议、DNS 和有线路由，或手动选择节点重试")
}

pub(super) async fn choose(a: &Adapter, opts: Options) -> Outcome<Node> {
    let local = source(a, opts.family)?;
    if let Some(target) = opts.target {
        return resolve(a, local, opts.family, target).await;
    }
    let mut pending = JoinSet::new();
    for target in EXTERNAL {
        pending.spawn(probe(a.clone(), local, opts.family, target));
    }
    timeout(Duration::from_secs(5), first_valid(pending))
        .await
        .map_err(|_| "校外节点探测超时，请检查所选协议或手动选择节点")?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_family_and_public_addresses_only() {
        for text in [
            "::",
            "::1",
            "fc00::1",
            "fe80::1",
            "ff02::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
            "64:ff9b::1",
            "198.18.0.1",
            "8.8.8.8",
        ] {
            assert!(!valid(text.parse().unwrap(), Family::Ipv6));
        }
        let v6 = "2606:4700:4700::1111".parse().unwrap();
        assert!(valid(v6, Family::Ipv6));
        assert!(!valid(v6, Family::Ipv4));
        let mut a = Adapter::sample();
        a.ipv6 = None;
        assert!(source(&a, Family::Ipv6).is_err());
        assert!(source(&a, Family::Ipv4).is_ok());
        assert!(!EXTERNAL.contains(&Target::Campus));
    }

    #[tokio::test]
    async fn selection_ignores_failure_and_aborts_remaining_probes() {
        let mut tasks = JoinSet::new();
        let held = Arc::new(());
        let clone = held.clone();
        tasks.spawn(async move {
            let _guard = clone;
            std::future::pending().await
        });
        tasks.spawn(async { Err("failed") });
        tasks.spawn(async {
            let addr: SocketAddr = "127.0.0.1:80".parse().unwrap();
            Ok(Node {
                target: Target::Cloudflare,
                source: addr.ip(),
                remote: addr.ip(),
                client: speed_client(addr.ip(), "localhost", addr).unwrap(),
            })
        });
        let node = timeout(Duration::from_secs(2), first_valid(tasks))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(node.target, Target::Cloudflare);
        assert_eq!(Arc::strong_count(&held), 1);
        assert!(first_valid(JoinSet::new()).await.is_err());
    }
}
