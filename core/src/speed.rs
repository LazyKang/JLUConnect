//! Multi-stream, steady-state speed test with live telemetry against JLU campus,
//! CERNET Beijing backbone, or Cloudflare. Manually requested only; never sends account data.
use crate::platform::{self, Adapter};
use reqwest::{redirect::Policy, Client};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::time::{sleep, timeout, Instant};

const CAMPUS_HOST: &str = "speedtest.jlu.edu.cn";
const CERNET_HOST: &str = "speedtest-bj-001.sec.edu.cn";
const CLOUDFLARE_HOST: &str = "speed.cloudflare.com";
const DL_STREAMS: usize = 6;
const UL_STREAMS: usize = 4;
const PROBES: usize = 8;
const DL_WARMUP: Duration = Duration::from_millis(600);
const DL_WINDOW: Duration = Duration::from_secs(4);
const UL_WARMUP: Duration = Duration::from_millis(500);
const UL_WINDOW: Duration = Duration::from_millis(3200);
const DL_CAP_BYTES: u64 = 640 * 1024 * 1024;
const UL_CAP_BYTES: u64 = 320 * 1024 * 1024;
const UL_CHUNK_BYTES: usize = 512 * 1024;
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
        .pool_max_idle_per_host(DL_STREAMS + 2)
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(15))
        .user_agent("JLUConnect/0.8")
        .build()
}

struct PhaseConfig {
    streams: usize,
    warmup: Duration,
    window: Duration,
    cap_bytes: u64,
    upload_chunk: usize,
}

async fn run_download(
    client: &Client,
    target: Target,
    base: &str,
    cfg: &PhaseConfig,
    live: &mut Live,
    emit: &impl Fn(&'static str, Live),
) -> Outcome<f64> {
    let stop = Arc::new(AtomicBool::new(false));
    let total_bytes = Arc::new(AtomicU64::new(0));
    let steady_bytes = Arc::new(AtomicU64::new(0));
    let first_byte = Arc::new(OnceLock::<Instant>::new());
    let steady_start = Arc::new(OnceLock::<Instant>::new());
    let last_byte = Arc::new(Mutex::new(None::<Instant>));
    let total_limit = cfg.warmup + cfg.window;
    let base = base.to_string();

    let mut handles = Vec::with_capacity(cfg.streams);
    for worker_id in 0..cfg.streams {
        let client = client.clone();
        let stop = stop.clone();
        let total_bytes = total_bytes.clone();
        let steady_bytes = steady_bytes.clone();
        let first_byte = first_byte.clone();
        let steady_start = steady_start.clone();
        let last_byte = last_byte.clone();
        let base = base.clone();
        let warmup = cfg.warmup;
        let cap_bytes = cfg.cap_bytes;

        handles.push(tokio::spawn(async move {
            let mut seq = worker_id * 1000;
            while !stop.load(Ordering::Relaxed) {
                seq += 1;
                let url = target.download_url(&base, seq);
                let Ok(mut resp) = client
                    .get(url)
                    .header("Accept-Encoding", "identity")
                    .header("Cache-Control", "no-cache")
                    .send()
                    .await
                else {
                    break;
                };
                if !resp.status().is_success() {
                    break;
                }
                while !stop.load(Ordering::Relaxed) {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            let len = chunk.len() as u64;
                            if len == 0 {
                                continue;
                            }
                            let now = Instant::now();
                            let start = *first_byte.get_or_init(|| now);
                            let prev = total_bytes.fetch_add(len, Ordering::Relaxed);
                            let elapsed = now.saturating_duration_since(start);
                            if elapsed >= warmup {
                                let _ = steady_start.get_or_init(|| now);
                                steady_bytes.fetch_add(len, Ordering::Relaxed);
                            }
                            if let Ok(mut guard) = last_byte.lock() {
                                *guard = Some(now);
                            }
                            if prev + len >= cap_bytes || elapsed >= total_limit {
                                stop.store(true, Ordering::Relaxed);
                                break;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
            }
        }));
    }

    let deadline = Instant::now() + total_limit + Duration::from_secs(4);
    let mut last_emit = Instant::now();
    let mut prev_bytes = 0u64;
    let mut prev_tick = Instant::now();
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        let now = Instant::now();
        if let Some(start) = first_byte.get() {
            let elapsed = now.saturating_duration_since(*start);
            if now.saturating_duration_since(last_emit) >= Duration::from_millis(200) {
                let cur_total = total_bytes.load(Ordering::Relaxed);
                let dt = now.saturating_duration_since(prev_tick);
                let instant = rate(cur_total.saturating_sub(prev_bytes), dt);
                let display_val = if let Some(s_start) = steady_start.get() {
                    let s_dur = now.saturating_duration_since(*s_start);
                    let s_bytes = steady_bytes.load(Ordering::Relaxed);
                    if s_bytes > 0 && s_dur >= Duration::from_millis(120) {
                        rate(s_bytes, s_dur)
                    } else {
                        instant
                    }
                } else {
                    rate(cur_total, elapsed.max(Duration::from_millis(1)))
                };
                live.download = Some(display_val);
                live.progress = ((elapsed.as_secs_f64() / total_limit.as_secs_f64()) * 100.0)
                    .clamp(0.0, 99.0) as u8;
                push_point(&mut live.curve, if instant > 0.0 { instant } else { display_val });
                emit("download", live.clone());
                prev_bytes = cur_total;
                prev_tick = now;
                last_emit = now;
            }
            if elapsed >= total_limit {
                stop.store(true, Ordering::Relaxed);
                break;
            }
        }
        if handles.iter().all(|h| h.is_finished()) {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    stop.store(true, Ordering::Relaxed);
    for h in &handles {
        h.abort();
    }
    for h in handles {
        let _ = h.await;
    }

    let end = last_byte
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_else(Instant::now);
    let steady = steady_bytes.load(Ordering::Relaxed);
    let final_dl = if let Some(s_start) = steady_start.get() {
        let dur = end.saturating_duration_since(*s_start);
        if steady > 0 && dur >= Duration::from_millis(150) {
            Some(rate(steady, dur))
        } else {
            None
        }
    } else {
        None
    };
    let result = final_dl.or_else(|| {
        let total = total_bytes.load(Ordering::Relaxed);
        let f_start = first_byte.get()?;
        (total > 0).then(|| {
            let dur = end
                .saturating_duration_since(*f_start)
                .max(Duration::from_millis(1));
            rate(total, dur)
        })
    });
    match result {
        Some(v) => {
            live.download = Some(v);
            live.progress = 100;
            emit("download", live.clone());
            Ok(v)
        }
        None => Err("下载测试失败，请检查网络或测速节点可达性"),
    }
}

async fn run_upload(
    client: &Client,
    target: Target,
    base: &str,
    cfg: &PhaseConfig,
    live: &mut Live,
    emit: &impl Fn(&'static str, Live),
) -> Outcome<f64> {
    let stop = Arc::new(AtomicBool::new(false));
    let total_bytes = Arc::new(AtomicU64::new(0));
    let steady_bytes = Arc::new(AtomicU64::new(0));
    let phase_start = Instant::now();
    let steady_start = phase_start + cfg.warmup;
    let total_limit = cfg.warmup + cfg.window;
    let window_end = phase_start + total_limit;
    let last_done = Arc::new(Mutex::new(None::<Instant>));
    let base = base.to_string();

    let mut handles = Vec::with_capacity(cfg.streams);
    for worker_id in 0..cfg.streams {
        let client = client.clone();
        let stop = stop.clone();
        let total_bytes = total_bytes.clone();
        let steady_bytes = steady_bytes.clone();
        let last_done = last_done.clone();
        let base = base.clone();
        let chunk_size = cfg.upload_chunk;
        let cap_bytes = cfg.cap_bytes;

        handles.push(tokio::spawn(async move {
            let mut seq = worker_id * 1000;
            while !stop.load(Ordering::Relaxed) && Instant::now() < window_end {
                seq += 1;
                let url = target.upload_url(&base, seq);
                let req_start = Instant::now();
                let Ok(resp) = client
                    .post(url)
                    .header("Content-Type", "application/octet-stream")
                    .header("Cache-Control", "no-cache")
                    .body(vec![0u8; chunk_size])
                    .send()
                    .await
                else {
                    break;
                };
                if !resp.status().is_success() {
                    break;
                }
                let _ = resp.bytes().await;
                let req_end = Instant::now();
                let len = chunk_size as u64;
                let prev = total_bytes.fetch_add(len, Ordering::Relaxed);
                if req_end > steady_start {
                    let overlap = if req_start >= steady_start {
                        len
                    } else {
                        let span = req_end
                            .saturating_duration_since(req_start)
                            .as_secs_f64()
                            .max(0.001);
                        let inside = req_end
                            .saturating_duration_since(steady_start)
                            .as_secs_f64();
                        ((len as f64) * (inside / span).clamp(0.0, 1.0)).round() as u64
                    };
                    steady_bytes.fetch_add(overlap, Ordering::Relaxed);
                }
                if let Ok(mut guard) = last_done.lock() {
                    *guard = Some(req_end);
                }
                if prev + len >= cap_bytes || req_end >= window_end {
                    stop.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }));
    }

    let deadline = window_end + Duration::from_secs(4);
    let mut last_emit = Instant::now();
    let mut prev_bytes = 0u64;
    let mut prev_tick = Instant::now();
    while !stop.load(Ordering::Relaxed) && Instant::now() < deadline {
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(phase_start);
        if now.saturating_duration_since(last_emit) >= Duration::from_millis(200) {
            let cur_total = total_bytes.load(Ordering::Relaxed);
            if cur_total > 0 {
                let dt = now.saturating_duration_since(prev_tick);
                let delta = cur_total.saturating_sub(prev_bytes);
                let instant = rate(delta, dt);
                let display_val = if now > steady_start {
                    let s_bytes = steady_bytes.load(Ordering::Relaxed);
                    let s_dur = now.saturating_duration_since(steady_start);
                    if s_bytes > 0 && s_dur >= Duration::from_millis(120) {
                        rate(s_bytes, s_dur)
                    } else {
                        rate(cur_total, elapsed.max(Duration::from_millis(1)))
                    }
                } else {
                    rate(cur_total, elapsed.max(Duration::from_millis(1)))
                };
                live.upload = Some(display_val);
                push_point(&mut live.curve, if delta > 0 { instant } else { display_val });
                prev_bytes = cur_total;
                prev_tick = now;
            }
            live.progress = ((elapsed.as_secs_f64() / total_limit.as_secs_f64()) * 100.0)
                .clamp(0.0, 99.0) as u8;
            emit("upload", live.clone());
            last_emit = now;
        }
        if now >= window_end && total_bytes.load(Ordering::Relaxed) > 0 {
            stop.store(true, Ordering::Relaxed);
            break;
        }
        if handles.iter().all(|h| h.is_finished()) {
            break;
        }
        sleep(Duration::from_millis(50)).await;
    }
    stop.store(true, Ordering::Relaxed);
    for h in &handles {
        h.abort();
    }
    for h in handles {
        let _ = h.await;
    }

    let end = last_done
        .lock()
        .ok()
        .and_then(|g| *g)
        .unwrap_or_else(Instant::now);
    let steady = steady_bytes.load(Ordering::Relaxed);
    let result = if steady > 0 && end > steady_start {
        let dur = end.saturating_duration_since(steady_start);
        if dur >= Duration::from_millis(150) {
            Some(rate(steady, dur))
        } else {
            None
        }
    } else {
        None
    }
    .or_else(|| {
        let total = total_bytes.load(Ordering::Relaxed);
        (total > 0).then(|| {
            let dur = end
                .saturating_duration_since(phase_start)
                .max(Duration::from_millis(1));
            rate(total, dur)
        })
    });
    match result {
        Some(v) => {
            live.upload = Some(v);
            live.progress = 100;
            emit("upload", live.clone());
            Ok(v)
        }
        None => Err("上传测试失败，请检查网络或测速节点可达性"),
    }
}

async fn transfer(
    client: &Client,
    target: Target,
    base: &str,
    live: &mut Live,
    emit: &impl Fn(&'static str, Live),
) -> Outcome<(f64, f64)> {
    live.progress = 0;
    live.curve.clear();
    emit("download", live.clone());
    let dl_cfg = PhaseConfig {
        streams: DL_STREAMS,
        warmup: DL_WARMUP,
        window: DL_WINDOW,
        cap_bytes: DL_CAP_BYTES,
        upload_chunk: UL_CHUNK_BYTES,
    };
    let down = run_download(client, target, base, &dl_cfg, live, emit).await?;
    live.progress = 0;
    live.curve.clear();
    emit("upload", live.clone());
    let ul_cfg = PhaseConfig {
        streams: UL_STREAMS,
        warmup: UL_WARMUP,
        window: UL_WINDOW,
        cap_bytes: UL_CAP_BYTES,
        upload_chunk: UL_CHUNK_BYTES,
    };
    let up = run_upload(client, target, base, &ul_cfg, live, emit).await?;
    Ok((down, up))
}

pub(crate) async fn measure(
    a: Adapter,
    target: Target,
    demo: bool,
    emit: impl Fn(&'static str, Live),
) -> Outcome<Measurement> {
    let mut live = Live::default();
    if demo {
        let (pings, dl_seq, ul_seq): (&[Option<u32>], &[f64], &[f64]) = match target {
            Target::Campus => (
                &[Some(1), Some(1), Some(0), Some(1), Some(1), Some(0), Some(1), Some(1)],
                &[420.0, 740.0, 865.0, 905.0, 918.0, 924.5],
                &[380.0, 690.0, 810.0, 845.0, 852.0, 858.2],
            ),
            Target::Cernet => (
                &[Some(15), Some(16), Some(15), Some(15), Some(16), Some(15), Some(15), Some(16)],
                &[260.0, 510.0, 620.0, 660.0, 675.0, 682.4],
                &[140.0, 250.0, 295.0, 310.0, 315.0, 318.6],
            ),
            Target::Cloudflare => (
                &[Some(50), Some(51), Some(50), Some(52), Some(50), Some(50), Some(51), Some(50)],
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
        return Ok(Measurement::calculate(
            target,
            *dl_seq.last().unwrap(),
            *ul_seq.last().unwrap(),
            pings,
        ));
    }
    let source = a.ip.ok_or("缺少有线 IPv4 地址")?;
    let host = target.host();
    let port = target.port();
    let remote = timeout(Duration::from_secs(4), tokio::net::lookup_host((host, port)))
        .await
        .map_err(|_| "测速节点解析超时")?
        .map_err(|_| "测速节点解析失败")?
        .find_map(|addr| match addr {
            SocketAddr::V4(v) if public_target(*v.ip()) => Some(*v.ip()),
            _ => None,
        })
        .ok_or("未解析到公网 IPv4 地址，请检查代理的虚拟地址模式")?;
    let check_route = || {
        if platform::route_to(remote, a.index) == "wired" {
            Ok(())
        } else {
            Err("测速路由未指向所选网卡，请核对代理、VPN 或其他网卡")
        }
    };
    check_route()?;
    let client =
        speed_client(source.into(), host, (remote, port).into()).map_err(|_| "无法初始化测速连接")?;
    emit("latency", live.clone());
    let mut pings = Vec::with_capacity(PROBES);
    for i in 0..PROBES {
        let result = tokio::task::spawn_blocking(move || platform::echo_from(source, remote))
            .await
            .unwrap_or(None);
        pings.push(result);
        let (lat, jit, loss) = ping_stats(&pings);
        live.latency = lat;
        live.jitter = jit;
        live.loss = loss;
        live.progress = (((i + 1) * 100) / PROBES) as u8;
        emit("latency", live.clone());
        sleep(Duration::from_millis(100)).await;
    }
    check_route()?;
    let (download, upload) =
        transfer(&client, target, target.base_url(), &mut live, &emit).await?;
    check_route()?;
    Ok(Measurement::calculate(target, download, upload, &pings))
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
    }

    #[tokio::test]
    async fn multi_stream_download_and_upload_over_loopback() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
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
        let client = speed_client(addr.ip(), "localhost", addr).unwrap();
        let base = format!("http://{addr}");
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
        let d = run_download(&client, Target::Cernet, &base, &dl_cfg, &mut live, &|_, _| {
            updates_ref.fetch_add(1, Ordering::Relaxed);
        })
        .await
        .unwrap();
        let u = run_upload(&client, Target::Cernet, &base, &ul_cfg, &mut live, &|_, _| {
            updates_ref.fetch_add(1, Ordering::Relaxed);
        })
        .await
        .unwrap();
        server.abort();
        assert!(d > 0. && u > 0.);
        assert!(updates.load(Ordering::Relaxed) >= 2);
    }
}
