//! Multi-stream, steady-state speed test with live telemetry against JLU campus,
//! CERNET Beijing backbone, or Cloudflare. Manually requested only; never sends account data.
use crate::platform::{self, Adapter};
use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::{
    task::JoinSet,
    time::{sleep, timeout, Instant},
};

const CAMPUS_HOST: &str = "speedtest.jlu.edu.cn";
const CERNET_HOST: &str = "speedtest-bj-001.sec.edu.cn";
const CLOUDFLARE_HOST: &str = "speed.cloudflare.com";
mod nodes;
mod transfer;
use nodes::choose;
use transfer::transfer;
#[cfg(test)]
use transfer::{phase, Endpoint, PhaseConfig};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    #[default]
    Ipv4,
    Ipv6,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Options {
    /// None selects an external node. A campus test always requires an explicit choice.
    pub target: Option<Target>,
    pub family: Family,
}

impl From<Target> for Options {
    fn from(target: Target) -> Self {
        Self {
            target: Some(target),
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Details {
    pub family: Family,
    // v0.10.0 stored a profile in its history. Only the former default used today's sampling window.
    #[serde(alias = "mode", skip_serializing_if = "Option::is_none")]
    pub legacy_profile: Option<String>,
    pub automatic: bool,
    pub link_mbps: u64,
    pub nic_download: Option<f64>,
    pub nic_upload: Option<f64>,
    pub download_streams: usize,
    pub upload_streams: usize,
    pub download_ms: u64,
    pub upload_ms: u64,
}

impl Details {
    fn new(opts: Options, link_mbps: u64) -> Self {
        Self {
            family: opts.family,
            automatic: opts.target.is_none(),
            link_mbps,
            ..Self::default()
        }
    }
}

const CF_DL_REQUEST_BYTES: usize = 25 * 1024 * 1024;
const CURVE_MAX: usize = 28;
type Outcome<T> = Result<T, &'static str>;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    Campus,
    #[default]
    Cernet,
    Cloudflare,
}

impl Target {
    pub fn host(self) -> &'static str {
        match self {
            Self::Campus => CAMPUS_HOST,
            Self::Cernet => CERNET_HOST,
            Self::Cloudflare => CLOUDFLARE_HOST,
        }
    }
    pub fn port(self) -> u16 {
        match self {
            Self::Campus | Self::Cernet => 80,
            Self::Cloudflare => 443,
        }
    }
    fn base_url(self) -> &'static str {
        match self {
            Self::Campus => "http://speedtest.jlu.edu.cn",
            Self::Cernet => "http://speedtest-bj-001.sec.edu.cn",
            Self::Cloudflare => "https://speed.cloudflare.com",
        }
    }
    fn download_url(self, base: &str, seq: usize) -> String {
        match self {
            Self::Campus => format!("{base}/garbage.php?ckSize=20&r={seq}"),
            Self::Cernet => format!("{base}/backend/garbage.php?ckSize=20&r={seq}"),
            Self::Cloudflare => format!("{base}/__down?bytes={CF_DL_REQUEST_BYTES}&r={seq}"),
        }
    }
    fn upload_url(self, base: &str, seq: usize) -> String {
        match self {
            Self::Campus => format!("{base}/empty.php?r={seq}"),
            Self::Cernet => format!("{base}/backend/empty.php?r={seq}"),
            Self::Cloudflare => format!("{base}/__up?r={seq}"),
        }
    }
}

fn legacy_target() -> Target {
    Target::Cloudflare
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Measurement {
    #[serde(default)]
    pub details: Option<Details>,
    pub at: i64,
    #[serde(default = "legacy_target")]
    pub target: Target,
    pub download: f64,
    pub upload: f64,
    pub latency: Option<f64>,
    pub jitter: Option<f64>,
    pub loss: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub resolved: Option<Target>,
    pub details: Option<Details>,
    pub download: Option<f64>,
    pub upload: Option<f64>,
    pub latency: Option<f64>,
    pub jitter: Option<f64>,
    pub loss: Option<f64>,
    pub progress: u8,
    pub curve: Vec<f64>,
}

#[derive(Clone, Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub options: Options,
    pub stage: &'static str,
    pub target: Target,
    pub live: Option<Live>,
    pub error: Option<&'static str>,
    pub history: Vec<Measurement>,
}

fn ping_stats(times: &[Option<u32>]) -> (Option<f64>, Option<f64>, Option<f64>) {
    let values: Vec<_> = times.iter().flatten().map(|v| *v as f64).collect();
    let received = values.len();
    let mean =
        |vals: &[f64]| (!vals.is_empty()).then(|| vals.iter().sum::<f64>() / vals.len() as f64);
    let deltas: Vec<_> = times
        .windows(2)
        .filter_map(|p| Some(p[0]?.abs_diff(p[1]?) as f64))
        .collect();
    // No replies could mean that ICMP is filtered. Do not report that as measured 100% loss.
    let loss = (received > 0).then(|| 100. * (times.len() - received) as f64 / times.len() as f64);
    (mean(&values), mean(&deltas), loss)
}

impl Measurement {
    fn calculate(target: Target, download: f64, upload: f64, times: &[Option<u32>]) -> Self {
        let (latency, jitter, loss) = ping_stats(times);
        Self {
            details: None,
            at: chrono::Utc::now().timestamp(),
            target,
            download,
            upload,
            latency,
            jitter,
            loss,
        }
    }
}

fn public_target(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !ip.is_multicast()
        && a > 0
        && a < 224
        && !(a == 198 && (18..=19).contains(&b))
        && !(a == 100 && (64..=127).contains(&b))
}

fn rate(bytes: u64, duration: Duration) -> f64 {
    bytes as f64 * 8.0 / duration.as_secs_f64().max(0.001) / 1_000_000.
}

fn push_point(curve: &mut Vec<f64>, val: f64) {
    if !val.is_finite() || val < 0.0 {
        return;
    }
    curve.push((val * 10.0).round() / 10.0);
    if curve.len() > CURVE_MAX {
        curve.remove(0);
    }
}

fn speed_client(local: IpAddr, host: &str, remote: SocketAddr) -> reqwest::Result<Client> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .local_address(local)
        .resolve(host, remote)
        .tcp_nodelay(true)
        .http1_only()
        .pool_max_idle_per_host(16)
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("JLUConnect/", env!("CARGO_PKG_VERSION")))
        .build()
}

pub(crate) async fn measure(
    a: Adapter,
    opts: Options,
    demo: bool,
    emit: impl Fn(&'static str, Live),
) -> Outcome<Measurement> {
    let mut live = Live {
        details: Some(Details::new(opts, a.speed)),
        ..Live::default()
    };
    if demo {
        let target = opts.target.unwrap_or(Target::Cernet);
        live.resolved = Some(target);
        if let Some(d) = live.details.as_mut() {
            (d.download_streams, d.upload_streams) = (6, 4);
        }
        let (pings, dl_seq, ul_seq): (&[Option<u32>], &[f64], &[f64]) = match target {
            Target::Campus => (
                &[
                    Some(1),
                    Some(1),
                    Some(0),
                    Some(1),
                    Some(1),
                    Some(0),
                    Some(1),
                    Some(1),
                ],
                &[420.0, 740.0, 865.0, 905.0, 918.0, 924.5],
                &[380.0, 690.0, 810.0, 845.0, 852.0, 858.2],
            ),
            Target::Cernet => (
                &[
                    Some(15),
                    Some(16),
                    Some(15),
                    Some(15),
                    Some(16),
                    Some(15),
                    Some(15),
                    Some(16),
                ],
                &[260.0, 510.0, 620.0, 660.0, 675.0, 682.4],
                &[140.0, 250.0, 295.0, 310.0, 315.0, 318.6],
            ),
            Target::Cloudflare => (
                &[
                    Some(50),
                    Some(51),
                    Some(50),
                    Some(52),
                    Some(50),
                    Some(50),
                    Some(51),
                    Some(50),
                ],
                &[68.0, 108.0, 124.0, 130.0, 132.0, 132.6],
                &[54.0, 96.0, 128.0, 138.0, 142.0, 145.6],
            ),
        };
        for i in [2usize, 4, 6, 8] {
            let (lat, jit, loss) = ping_stats(&pings[..i]);
            live.latency = lat;
            live.jitter = jit;
            live.loss = loss;
            live.progress = (i * 100 / pings.len()) as u8;
            emit("latency", live.clone());
            sleep(Duration::from_millis(120)).await;
        }
        live.curve.clear();
        for (idx, &v) in dl_seq.iter().enumerate() {
            live.download = Some(v);
            live.progress = ((idx + 1) * 100 / dl_seq.len()) as u8;
            push_point(&mut live.curve, v);
            emit("download", live.clone());
            sleep(Duration::from_millis(150)).await;
        }
        live.curve.clear();
        for (idx, &v) in ul_seq.iter().enumerate() {
            live.upload = Some(v);
            live.progress = ((idx + 1) * 100 / ul_seq.len()) as u8;
            push_point(&mut live.curve, v);
            emit("upload", live.clone());
            sleep(Duration::from_millis(150)).await;
        }
        let mut result = Measurement::calculate(
            target,
            *dl_seq.last().unwrap(),
            *ul_seq.last().unwrap(),
            pings,
        );
        if let Some(d) = live.details.as_mut() {
            d.nic_download = Some(result.download * 1.025);
            d.nic_upload = Some(result.upload * 1.022);
            (d.download_ms, d.upload_ms) = (3100, 2700);
        }
        result.details = live.details;
        return Ok(result);
    }

    let node = choose(&a, opts).await?;
    live.resolved = Some(node.target);
    emit("latency", live.clone());
    let probes = 6;
    let mut pings = Vec::with_capacity(probes);
    for i in 0..probes {
        let (source, remote) = (node.source, node.remote);
        let result = tokio::task::spawn_blocking(move || match (source, remote) {
            (IpAddr::V4(s), IpAddr::V4(r)) => platform::echo_from(s, r),
            (IpAddr::V6(s), IpAddr::V6(r)) => platform::echo6_from(s, r),
            _ => None,
        })
        .await
        .unwrap_or(None);
        pings.push(result);
        (live.latency, live.jitter, live.loss) = ping_stats(&pings);
        live.progress = (((i + 1) * 100) / probes) as u8;
        emit("latency", live.clone());
        if i + 1 < probes {
            sleep(Duration::from_millis(75)).await;
        }
    }
    node.check(&a)?;
    let (download, upload) = transfer(&node, &a, &mut live, &emit).await?;
    node.check(&a)?;
    let mut result = Measurement::calculate(node.target, download, upload, &pings);
    result.details = live.details;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_is_mbps_and_unanswered_echo_is_not_zero_latency() {
        assert_eq!(rate(1_000_000, Duration::from_secs(2)), 4.);
        let x = Measurement::calculate(
            Target::Cernet,
            1.,
            2.,
            &[Some(10), Some(16), None, Some(13)],
        );
        assert_eq!(x.target, Target::Cernet);
        assert_eq!(
            (x.latency, x.jitter, x.loss),
            (Some(13.), Some(6.), Some(25.))
        );
        let silent = Measurement::calculate(Target::Cloudflare, 1., 2., &[None, None]);
        assert_eq!(
            (silent.latency, silent.loss, silent.jitter),
            (None, None, None)
        );
        for addr in ["127.0.0.1", "10.0.0.1", "198.18.0.1", "169.254.1.1"] {
            assert!(!public_target(addr.parse().unwrap()));
        }
        // Legacy records without a target field deserialize as Cloudflare.
        let legacy: Measurement = serde_json::from_str(
            r#"{"at":1,"download":100.0,"upload":35.0,"latency":50.0,"jitter":0.0,"loss":0.0}"#,
        )
        .unwrap();
        assert_eq!(legacy.target, Target::Cloudflare);
        assert!(legacy.details.is_none());
    }

    #[test]
    fn options_and_history_round_trip_without_addresses() {
        let opts: Options = serde_json::from_str(r#"{"target":null,"family":"ipv6"}"#).unwrap();
        assert_eq!(
            opts,
            Options {
                target: None,
                family: Family::Ipv6,
            }
        );
        let mut record = Measurement::calculate(Target::Cernet, 150., 130., &[Some(15)]);
        let mut details = Details::new(opts, 1000);
        details.nic_download = Some(159.5);
        record.details = Some(details);
        let json = serde_json::to_value(&record).unwrap();
        assert_eq!(json["details"]["nicDownload"], 159.5);
        assert_eq!(json["details"]["family"], "ipv6");
        assert!(json["details"].get("mode").is_none());
        assert!(json["details"].get("legacyProfile").is_none());
        assert_eq!(serde_json::from_value::<Measurement>(json).unwrap(), record);
        for invalid in [
            r#"{"target":null,"family":"ipv4","mode":"quick"}"#,
            r#"{"target":"unknown","family":"ipv6"}"#,
            r#"{"target":"cernet","family":"ipv6","host":"x"}"#,
            r#"{"target":"campus","family":"v5"}"#,
        ] {
            assert!(serde_json::from_str::<Options>(invalid).is_err());
        }
    }

    #[test]
    fn old_profiles_only_survive_when_reading_history() {
        for profile in ["quick", "standard", "precise"] {
            let row = serde_json::json!({"at":1,"target":"cernet","download":12.3,"upload":9.8,
                "details":{"family":"ipv4","mode":profile}});
            let measurement = serde_json::from_value::<Measurement>(row).unwrap();
            let view = serde_json::to_value(&measurement).unwrap();
            assert_eq!(view["details"]["legacyProfile"], profile);
            assert!(view["details"].get("mode").is_none());
        }
    }

    #[tokio::test]
    async fn multi_stream_download_and_upload_over_loopback() {
        check_duplex("127.0.0.1:0").await;
    }

    #[tokio::test]
    async fn ipv6_duplex_uses_only_the_pinned_address() {
        check_duplex("[::1]:0").await;
    }

    async fn check_duplex(bind: &str) {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind(bind).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let payload = vec![0u8; 256 * 1024];
                    loop {
                        let mut header = Vec::new();
                        let mut byte = [0u8; 1];
                        while !header.ends_with(b"\r\n\r\n") && header.len() < 4096 {
                            if s.read_exact(&mut byte).await.is_err() {
                                return;
                            }
                            header.push(byte[0]);
                        }
                        let h = String::from_utf8_lossy(&header);
                        if h.starts_with("GET /backend/garbage.php") {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                                payload.len()
                            );
                            if s.write_all(hdr.as_bytes()).await.is_err()
                                || s.write_all(&payload).await.is_err()
                            {
                                return;
                            }
                        } else if h.starts_with("POST /backend/empty.php") {
                            let len: usize = h
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    k.eq_ignore_ascii_case("content-length")
                                        .then(|| v.trim().parse().ok())
                                        .flatten()
                                })
                                .unwrap_or(0);
                            let mut rem = len;
                            let mut buf = [0u8; 16384];
                            while rem > 0 {
                                let want = rem.min(buf.len());
                                match s.read(&mut buf[..want]).await {
                                    Ok(0) | Err(_) => return,
                                    Ok(n) => rem -= n,
                                }
                            }
                            if s.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: keep-alive\r\n\r\n",
                            )
                            .await
                            .is_err()
                            {
                                return;
                            }
                        } else {
                            return;
                        }
                    }
                });
            }
        });
        let client = speed_client(addr.ip(), "fixture.invalid", addr).unwrap();
        let base = format!("http://fixture.invalid:{}", addr.port());
        let dl_cfg = PhaseConfig {
            streams: 2,
            warmup: Duration::from_millis(50),
            window: Duration::from_millis(300),
            cap_bytes: 8 * 1024 * 1024,
            upload_chunk: 64 * 1024,
        };
        let ul_cfg = PhaseConfig {
            streams: 2,
            warmup: Duration::from_millis(50),
            window: Duration::from_millis(300),
            cap_bytes: 4 * 1024 * 1024,
            upload_chunk: 64 * 1024,
        };
        let updates = Arc::new(AtomicU64::new(0));
        let updates_ref = updates.clone();
        let mut live = Live::default();
        let d = phase(
            &Endpoint {
                client: &client,
                target: Target::Cernet,
                base: &base,
                adapter: None,
            },
            false,
            &dl_cfg,
            &mut live,
            &|_, _| {
                updates_ref.fetch_add(1, Ordering::Relaxed);
            },
        )
        .await
        .unwrap();
        let u = phase(
            &Endpoint {
                client: &client,
                target: Target::Cernet,
                base: &base,
                adapter: None,
            },
            true,
            &ul_cfg,
            &mut live,
            &|_, _| {
                updates_ref.fetch_add(1, Ordering::Relaxed);
            },
        )
        .await
        .unwrap();
        server.abort();
        assert!(d > 0. && u > 0.);
        assert!(updates.load(Ordering::Relaxed) >= 2);
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn count_new_requests_after_abort(upload: bool) -> u64 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicU64::new(0));
        let counter = requests.clone();
        let server = tokio::spawn(async move {
            for _ in 0..12 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut header = Vec::new();
                while !header.ends_with(b"\r\n\r\n") && header.len() < 4096 {
                    let Ok(b) = stream.read_u8().await else {
                        return;
                    };
                    header.push(b);
                }
                if upload {
                    let mut block = [0u8; 4096];
                    if stream.read_exact(&mut block).await.is_err() {
                        return;
                    }
                }
                counter.fetch_add(1, Ordering::SeqCst);
                sleep(Duration::from_millis(45)).await;
                if stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\ndata",
                    )
                    .await
                    .is_err()
                {
                    return;
                }
            }
        });
        let client = speed_client(addr.ip(), "localhost", addr).unwrap();
        let parent = tokio::spawn(async move {
            let cfg = PhaseConfig {
                streams: 1,
                warmup: Duration::from_millis(30),
                window: Duration::from_secs(1),
                cap_bytes: 512 * 1024,
                upload_chunk: 4096,
            };
            let mut live = Live::default();
            let base = format!("http://{addr}");
            if upload {
                phase(
                    &Endpoint {
                        client: &client,
                        target: Target::Cernet,
                        base: &base,
                        adapter: None,
                    },
                    true,
                    &cfg,
                    &mut live,
                    &|_, _| {},
                )
                .await
            } else {
                phase(
                    &Endpoint {
                        client: &client,
                        target: Target::Cernet,
                        base: &base,
                        adapter: None,
                    },
                    false,
                    &cfg,
                    &mut live,
                    &|_, _| {},
                )
                .await
            }
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            while requests.load(Ordering::SeqCst) == 0 {
                sleep(Duration::from_millis(2)).await
            }
        })
        .await
        .unwrap();
        parent.abort();
        assert!(parent.await.unwrap_err().is_cancelled());
        let before = requests.load(Ordering::SeqCst);
        sleep(Duration::from_millis(330)).await;
        let after = requests.load(Ordering::SeqCst);
        server.abort();
        after - before
    }
    #[tokio::test]
    async fn download_stops_on_cancel() {
        assert_eq!(
            count_new_requests_after_abort(false).await,
            0,
            "new GETs after cancel"
        );
    }
    #[tokio::test]
    async fn upload_stops_on_cancel() {
        assert_eq!(
            count_new_requests_after_abort(true).await,
            0,
            "new POSTs after cancel"
        );
    }
}
