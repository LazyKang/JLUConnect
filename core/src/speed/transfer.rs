//! One shared sampler for both directions. HTTP workers only count payload bytes.
//! Compare with the bound adapter on the same clock, never add its bytes to the score.
use super::nodes::{data_response, Node};
use super::*;
use std::{collections::VecDeque, sync::atomic::AtomicUsize};

const MIB: u64 = 1024 * 1024;
const TICK: Duration = Duration::from_millis(220);

#[derive(Clone, Copy)]
pub(super) struct PhaseConfig {
    pub streams: usize,
    pub warmup: Duration,
    pub window: Duration,
    pub cap_bytes: u64,
    pub upload_chunk: usize,
}

impl PhaseConfig {
    fn new(up: bool) -> Self {
        let (streams, window_ms, cap) = if up { (8, 3600, 320) } else { (12, 4200, 640) };
        Self {
            streams,
            warmup: Duration::from_millis(600),
            window: Duration::from_millis(window_ms),
            cap_bytes: cap * MIB,
            upload_chunk: 256 * 1024,
        }
    }
}

#[derive(Clone)]
pub(super) struct Endpoint<'a> {
    pub client: &'a Client,
    pub target: Target,
    pub base: &'a str,
    pub adapter: Option<&'a Adapter>,
}

struct Counters {
    bytes: AtomicU64,
    reserved: AtomicU64,
    chunk: AtomicUsize,
    nonce: AtomicU64,
    finished: tokio::sync::Notify,
}

impl Counters {
    fn count(&self, len: u64, cap: u64) {
        if self.bytes.fetch_add(len, Ordering::Relaxed) + len >= cap {
            self.finished.notify_one();
        }
    }

    // Reserve the whole upload before sending, including requests still in flight.
    fn reserve(&self, cap: u64) -> Option<usize> {
        let size = self.chunk.load(Ordering::Relaxed) as u64;
        self.reserved
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < cap).then(|| (n + size).min(cap))
            })
            .ok()
            .map(|n| (cap - n).min(size) as usize)
    }
}

fn spawn_stream(
    workers: &mut JoinSet<()>,
    ep: &Endpoint<'_>,
    shared: &Arc<Counters>,
    cap: u64,
    up: bool,
) {
    let client = ep.client.clone();
    let target = ep.target;
    let base = ep.base.to_owned();
    let c = shared.clone();
    workers.spawn(async move {
        while c.bytes.load(Ordering::Relaxed) < cap {
            let seq = c.nonce.fetch_add(1, Ordering::Relaxed) as usize;
            if up {
                let Some(len) = c.reserve(cap) else {
                    return;
                };
                let Ok(mut resp) = client
                    .post(target.upload_url(&base, seq))
                    .header("Content-Type", "application/octet-stream")
                    .header("Cache-Control", "no-cache")
                    .body(vec![0u8; len])
                    .send()
                    .await
                else {
                    return;
                };
                if !resp.status().is_success() {
                    return;
                }
                let html = resp
                    .headers()
                    .get("content-type")
                    .and_then(|h| h.to_str().ok())
                    .is_some_and(|s| s.to_ascii_lowercase().starts_with("text/html"));
                let mut received = 0;
                loop {
                    match resp.chunk().await {
                        Ok(Some(chunk)) => {
                            received += chunk.len();
                            if received > 64 * 1024 {
                                return;
                            }
                        }
                        Ok(None) => break,
                        Err(_) => return,
                    }
                }
                if html && received > 0 {
                    return;
                }
                c.count(len as u64, cap);
            } else {
                let Ok(mut resp) = client
                    .get(target.download_url(&base, seq))
                    .header("Accept-Encoding", "identity")
                    .header("Cache-Control", "no-cache")
                    .send()
                    .await
                else {
                    return;
                };
                if !data_response(&resp) {
                    return;
                }
                let mut received = false;
                while c.bytes.load(Ordering::Relaxed) < cap {
                    match resp.chunk().await {
                        Ok(Some(chunk)) if !chunk.is_empty() => {
                            received = true;
                            c.count(chunk.len() as u64, cap);
                        }
                        Ok(Some(_)) => continue,
                        Ok(None) if received => break,
                        _ => return,
                    }
                }
            }
        }
    });
}

#[derive(Clone, Copy)]
struct Sample {
    time: Instant,
    bytes: u64,
    counter: Option<u64>,
}
impl Sample {
    fn read(ep: &Endpoint<'_>, c: &Counters, up: bool) -> Self {
        let counter = ep
            .adapter
            .and_then(platform::transfer_counters)
            .map(|(rx, tx)| if up { tx } else { rx });
        Self {
            time: Instant::now(),
            bytes: c.bytes.load(Ordering::Relaxed),
            counter,
        }
    }
    fn elapsed(self, from: Self) -> Duration {
        self.time.saturating_duration_since(from.time)
    }
    fn payload(self, from: Self) -> f64 {
        rate(self.bytes.saturating_sub(from.bytes), self.elapsed(from))
    }
    fn nic(self, from: Self) -> Option<f64> {
        let delta = self.counter?.checked_sub(from.counter?)?;
        (delta > 0 && self.elapsed(from) >= Duration::from_millis(100))
            .then(|| rate(delta, self.elapsed(from)))
    }
}

// Give each increase time to settle. Stop ramping on link saturation or two flat intervals.
struct Ramp {
    streams: usize,
    previous: f64,
    flat: u8,
    last_increase: Duration,
}
impl Ramp {
    fn new(max: usize) -> Self {
        Self {
            streams: max.min(3),
            previous: 0.,
            flat: 0,
            last_increase: Duration::ZERO,
        }
    }
    fn adjust(&mut self, elapsed: Duration, mbps: f64, max: usize, link: u64) -> bool {
        if self.streams >= max
            || self.flat >= 2
            || mbps <= 0.
            || elapsed.saturating_sub(self.last_increase) < TICK
        {
            return false;
        }
        if link > 0 && mbps >= link as f64 * 0.90 {
            self.flat = 2;
            return false;
        }
        self.flat = if mbps <= self.previous * 1.06 {
            self.flat + 1
        } else {
            0
        };
        self.previous = mbps;
        if self.flat >= 2 {
            return false;
        }
        self.streams = (self.streams * 2).min(max);
        self.last_increase = elapsed;
        true
    }
}

fn chunk_size(mbps: f64, count: usize, latency: Option<f64>) -> usize {
    // Bound an individual POST even on a fast LAN. Higher RTT benefits from larger payloads.
    let ms = (latency.unwrap_or(20.) * 4.).clamp(65., 250.);
    let ideal = mbps * 125. * ms / count.max(1) as f64;
    (ideal as usize)
        .clamp(128 * 1024, 2 * 1024 * 1024)
        .next_power_of_two()
}

fn stable(recent: &VecDeque<f64>, tolerance: f64) -> bool {
    if recent.len() < 4 {
        return false;
    }
    let mean = recent.iter().sum::<f64>() / recent.len() as f64;
    mean > 0. && recent.iter().all(|s| (s - mean).abs() <= mean * tolerance)
}

fn publish(
    live: &mut Live,
    up: bool,
    start: Sample,
    end: Sample,
    streams: usize,
    progress: u8,
    emit: &impl Fn(&'static str, Live),
) {
    let value = (end.bytes > start.bytes).then(|| end.payload(start));
    let millis = end.elapsed(start).as_millis() as u64;
    if up {
        live.upload = value;
    } else {
        live.download = value;
    }
    if let Some(d) = live.details.as_mut() {
        if up {
            d.nic_upload = end.nic(start);
            d.upload_streams = streams;
            d.upload_ms = millis;
        } else {
            d.nic_download = end.nic(start);
            d.download_streams = streams;
            d.download_ms = millis;
        }
    }
    live.progress = progress;
    emit(if up { "upload" } else { "download" }, live.clone());
}

pub(super) async fn phase(
    ep: &Endpoint<'_>,
    up: bool,
    cfg: &PhaseConfig,
    live: &mut Live,
    emit: &impl Fn(&'static str, Live),
) -> Outcome<f64> {
    live.progress = 0;
    live.curve.clear();
    emit(if up { "upload" } else { "download" }, live.clone());
    let c = Arc::new(Counters {
        bytes: AtomicU64::new(0),
        reserved: AtomicU64::new(0),
        chunk: AtomicUsize::new(cfg.upload_chunk),
        finished: tokio::sync::Notify::new(),
        nonce: AtomicU64::new(chrono::Utc::now().timestamp_micros() as u64),
    });
    let mut ramp = Ramp::new(cfg.streams);
    let mut workers = JoinSet::new();
    let start = Sample::read(ep, &c, up);
    let mut prev = start;
    for _ in 0..ramp.streams {
        spawn_stream(&mut workers, ep, &c, cfg.cap_bytes, up);
    }
    let mut steady = None;
    let mut history = VecDeque::with_capacity(5);
    let mut first = None;
    let mut last_data = start.time;
    let link = ep.adapter.map_or(0, |a| a.speed);
    let total = cfg.warmup + cfg.window;
    let deadline = start.time + total + Duration::from_secs(4);
    let mut interrupted = false;
    // Aborting this future drops the JoinSet and cancels all of its transfers.
    loop {
        tokio::select! {
            _ = c.finished.notified() => break,
            _ = sleep(Duration::from_millis(25)) => {},
        }
        while workers.try_join_next().is_some() {}
        let now = Instant::now();
        let bytes = c.bytes.load(Ordering::Relaxed);
        if bytes > 0 {
            first.get_or_insert(now);
        }
        if bytes >= cfg.cap_bytes {
            break;
        }
        if workers.is_empty() {
            interrupted = true;
            break;
        }
        let elapsed = now.saturating_duration_since(first.unwrap_or(now));
        if elapsed >= total || now >= deadline {
            break;
        }
        if now.saturating_duration_since(prev.time) < TICK {
            continue;
        }
        let point = Sample::read(ep, &c, up);
        let instant = point.payload(prev);
        if point.bytes > prev.bytes {
            last_data = point.time;
        }
        if first.is_some() && now.saturating_duration_since(last_data) > Duration::from_secs(2) {
            interrupted = true;
            break;
        }
        prev = point;
        if point.bytes == 0 {
            continue;
        }
        push_point(&mut live.curve, instant);
        if steady.is_none() {
            let old = ramp.streams;
            if elapsed < cfg.warmup + TICK * 2 && ramp.adjust(elapsed, instant, cfg.streams, link) {
                for _ in old..ramp.streams {
                    spawn_stream(&mut workers, ep, &c, cfg.cap_bytes, up);
                }
            }
            if up && instant > 0. {
                c.chunk.store(
                    chunk_size(instant, ramp.streams, live.latency),
                    Ordering::Relaxed,
                );
            }
            let settled = elapsed.saturating_sub(ramp.last_increase) >= TICK;
            if elapsed >= cfg.warmup && (settled || elapsed >= cfg.warmup + TICK * 2) {
                steady = Some(point);
            }
        } else {
            history.push_back(instant);
            if history.len() > 5 {
                history.pop_front();
            }
        }
        let by_time = elapsed.as_secs_f64() / total.as_secs_f64();
        let by_data = point.bytes as f64 / cfg.cap_bytes as f64;
        let anchor = steady
            .filter(|s| point.elapsed(*s) >= TICK && point.bytes > s.bytes)
            .unwrap_or(start);
        publish(
            live,
            up,
            anchor,
            point,
            ramp.streams,
            (by_time.max(by_data) * 100.).min(99.) as u8,
            emit,
        );
        if let Some(begin) = steady {
            if point.elapsed(begin) >= cfg.window.mul_f64(0.58) && stable(&history, 0.12) {
                break;
            }
        }
    }
    let end = Sample::read(ep, &c, up);
    workers.shutdown().await;
    if end.bytes == 0
        || interrupted
        || (end.bytes == prev.bytes
            && end.time.saturating_duration_since(last_data) > Duration::from_secs(1))
    {
        return Err(if up {
            "上传中断或节点未确认数据，请切换节点重试"
        } else {
            "下载中断或节点未返回有效数据，请切换节点重试"
        });
    }
    // A byte cap may be reached during warm-up on fast links. Use the full sample then.
    let begin = steady
        .filter(|s| end.bytes > s.bytes && end.elapsed(*s) >= Duration::from_millis(400))
        .unwrap_or(start);
    publish(live, up, begin, end, ramp.streams, 100, emit);
    Ok(end.payload(begin))
}

pub(super) async fn transfer(
    node: &Node,
    adapter: &Adapter,
    live: &mut Live,
    emit: &impl Fn(&'static str, Live),
) -> Outcome<(f64, f64)> {
    let ep = Endpoint {
        client: &node.client,
        target: node.target,
        base: node.target.base_url(),
        adapter: Some(adapter),
    };
    let down = phase(&ep, false, &PhaseConfig::new(false), live, emit).await?;
    node.check(adapter)?;
    let up = phase(&ep, true, &PhaseConfig::new(true), live, emit).await?;
    Ok((down, up))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_transfer_preserves_the_default_budget() {
        let down = PhaseConfig::new(false);
        let up = PhaseConfig::new(true);
        assert_eq!((down.cap_bytes, up.cap_bytes), (640 * MIB, 320 * MIB));
        assert_eq!((down.streams, up.streams), (12, 8));
        assert_eq!(down.window, Duration::from_millis(4200));
        assert_eq!(up.window, Duration::from_millis(3600));
    }
    #[test]
    fn ramp_stops_at_plateau_and_line_rate() {
        let mut r = Ramp::new(16);
        assert!(r.adjust(TICK, 100., 16, 1000));
        assert!(r.adjust(TICK * 2, 102., 16, 1000));
        assert!(!r.adjust(TICK * 3, 104., 16, 1000));
        assert_eq!(r.streams, 12);
        assert!(!Ramp::new(12).adjust(TICK, 933., 12, 1000));
        assert!(chunk_size(5., 8, None) < chunk_size(690., 8, Some(68.)));
        assert!(chunk_size(99999., 1, Some(200.)) <= 2 * 1024 * 1024);
        assert!(stable(&VecDeque::from([98., 102., 99., 105.]), 0.1));
        assert!(!stable(&VecDeque::from([98., 102., 99., 0.]), 0.1));
    }
    #[test]
    fn matching_clocks_keep_interface_and_payload_separate() {
        let a = Sample {
            time: Instant::now(),
            bytes: 100,
            counter: Some(400),
        };
        let mut b = Sample {
            time: a.time + Duration::from_secs(2),
            bytes: 1_000_100,
            counter: Some(2_000_400),
        };
        assert_eq!(b.nic(a), Some(8.));
        assert_eq!(b.payload(a), 4.);
        b.counter = Some(100);
        assert_eq!(b.nic(a), None);
        b.counter = None;
        assert_eq!(b.nic(a), None);
    }
    #[test]
    fn upload_reservations_include_concurrent_requests() {
        let c = Counters {
            bytes: AtomicU64::new(0),
            reserved: AtomicU64::new(0),
            chunk: AtomicUsize::new(16),
            finished: tokio::sync::Notify::new(),
            nonce: AtomicU64::new(0),
        };
        assert_eq!(c.reserve(36), Some(16));
        assert_eq!(c.reserve(36), Some(16));
        assert_eq!(c.reserve(36), Some(4));
        assert_eq!(c.reserve(36), None);
    }

    // Artificial per-connection delay gives a deterministic reason to open extra streams.
    async fn delayed_http_test(body_header: &'static str) -> (Outcome<f64>, Live) {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut peers = JoinSet::new();
            while let Ok((mut s, _)) = listener.accept().await {
                peers.spawn(async move {
                    let mut buf = [0u8; 2048];
                    if s.read(&mut buf).await.is_err() {
                        return;
                    }
                    let header =
                        format!("HTTP/1.1 200 OK\r\n{body_header}\r\nConnection: close\r\n\r\n");
                    if s.write_all(header.as_bytes()).await.is_err() {
                        return;
                    }
                    for _ in 0..256 {
                        sleep(Duration::from_millis(25)).await;
                        if s.write_all(&[5u8; 4096]).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        let client = speed_client(addr.ip(), "localhost", addr).unwrap();
        let ep = Endpoint {
            client: &client,
            target: Target::Cernet,
            base: &format!("http://{addr}"),
            adapter: None,
        };
        let mut live = Live {
            details: Some(Details::default()),
            ..Default::default()
        };
        let mut config = PhaseConfig::new(false);
        config.window = Duration::from_millis(1150);
        let r = phase(&ep, false, &config, &mut live, &|_, _| {}).await;
        server.abort();
        (r, live)
    }

    #[tokio::test]
    async fn timed_phase_ramps_and_reports_steady_interval() {
        let (result, live) = delayed_http_test("Content-Type: application/octet-stream").await;
        let details = live.details.unwrap();
        assert!(result.unwrap() > 0.);
        let limit = PhaseConfig::new(false).streams;
        let initial = Ramp::new(limit).streams;
        assert!(details.download_streams > initial && details.download_streams <= limit);
        assert_eq!(details.download_streams % initial, 0);
        assert!(details.download_ms >= 400);
        assert!(details.nic_download.is_none());
        assert_eq!(live.progress, 100);
    }

    #[tokio::test]
    async fn redirected_login_page_cannot_be_a_speed_result() {
        assert!(delayed_http_test("Content-Type: text/html; charset=utf-8")
            .await
            .0
            .is_err());
    }
}
