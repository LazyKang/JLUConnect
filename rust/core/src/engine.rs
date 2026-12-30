//! One serialized owner for the session, its timers, user intent and database.
//! Closing a WebView only drops a receiver. A cancelled worker is joined before another can bind.
use crate::{
    auth::{self, Failure, Login, Session},
    platform::{self, Adapter, Vault},
    store::{self, Config, History, Preferences},
};
use chrono::{Local, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::VecDeque, path::PathBuf, sync::Arc, time::Duration};
use tokio::{
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::{self, Instant},
};
use zeroize::Zeroizing;
type Answer = Result<Value, String>;
const RETRIES: [u64; 6] = [3, 5, 10, 20, 30, 60];

#[derive(Clone, Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub down: u64,
    pub up: u64,
}
#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub status: String,
    pub message: String,
    pub failure: Option<Failure>,
    pub demo: bool,
    pub legacy_busy: bool,
    pub account_hint: String,
    pub session_hint: String,
    pub preferences: Preferences,
    pub adapters: Vec<Adapter>,
    pub selected: Option<Adapter>,
    pub connected_at: Option<i64>,
    pub retry_at: Option<i64>,
    pub attempts: usize,
    pub latency: Option<f64>,
    pub misses: u32,
    pub samples: VecDeque<Sample>,
    pub rx: u64,
    pub tx: u64,
    pub history_revision: u64,
    pub storage_warning: bool,
    pub reminder_due: bool,
}
impl Snapshot {
    pub fn brief(&self) -> Value {
        json!({"status":self.status,"message":self.message,"demo":self.demo,"failure":self.failure,
               "connectedAt":self.connected_at,"latency":self.latency,"attempts":self.attempts,
               "retryAt":self.retry_at,"rx":self.rx,"tx":self.tx,"legacyBusy":self.legacy_busy})
    }
}
pub enum Command {
    Connect {
        user: String,
        pass: Zeroizing<String>,
        remember: bool,
    },
    Disconnect,
    Save(Preferences),
    Forget,
    History,
    Clear,
    Diagnose,
    Suspend,
    Resume,
    Quit,
    Simulate(Failure),
    UiVisible(bool),
    DisableHotkey,
}
impl Command {
    pub fn login() -> Self {
        Self::Connect {
            user: String::new(),
            pass: Zeroizing::new(String::new()),
            remember: false,
        }
    }
}
enum Signal {
    Online,
    Beat(Option<f64>),
    End(Failure),
}
#[derive(Clone)]
pub struct Controller {
    queue: mpsc::Sender<(Command, oneshot::Sender<Answer>)>,
    states: watch::Receiver<Snapshot>,
}
impl Controller {
    pub fn start(demo: bool) -> Result<Self, String> {
        let (queue, commands) = mpsc::channel(24);
        let (events, signals) = mpsc::unbounded_channel();
        let machine = Machine::new(demo, events)?;
        let (tx, states) = watch::channel(machine.view.clone());
        tokio::spawn(machine.run(commands, signals, tx));
        Ok(Self { queue, states })
    }
    pub fn snapshot(&self) -> Snapshot {
        self.states.borrow().clone()
    }
    pub fn follow(&self) -> watch::Receiver<Snapshot> {
        self.states.clone()
    }
    pub async fn ask(&self, cmd: Command) -> Answer {
        let (tx, rx) = oneshot::channel();
        self.queue
            .try_send((cmd, tx))
            .map_err(|_| "后台忙，请稍后重试")?;
        time::timeout(Duration::from_secs(6), rx)
            .await
            .map_err(|_| "后台响应超时")?
            .map_err(|_| "后台已退出")?
    }
}
struct Worker {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}
struct Machine {
    config: Config,
    dir: Option<PathBuf>,
    history: History,
    view: Snapshot,
    active: Option<Arc<Login>>,
    binding: Option<String>,
    remember_after_success: bool,
    guard: Option<platform::Guard>,
    worker: Option<Worker>,
    generation: u64,
    signals: mpsc::UnboundedSender<(u64, Signal)>,
    retry_deadline: Option<Instant>,
    stable: Option<Instant>,
    wanted: bool,
    suspended: bool,
    baseline: Option<(String, u64, u64, Instant)>,
    tick: u64,
    step_count: u64,
    adapter_ticks: u64,
    loss_ticks: u64,
    ui_visible: bool,
}
fn backoff(reason: Failure, attempt: usize, enabled: bool) -> Option<u64> {
    if enabled && reason.transient() {
        RETRIES.get(attempt).copied()
    } else {
        None
    }
}
fn now() -> i64 {
    Utc::now().timestamp()
}
impl Machine {
    fn new(demo: bool, signals: mpsc::UnboundedSender<(u64, Signal)>) -> Result<Self, String> {
        let dir = if demo { None } else { Some(store::data_dir()?) };
        crate::log::init(dir.as_deref());
        if !demo {
            crate::log::info("engine", "吉连 Rust 核心启动");
        }
        let config = match &dir {
            Some(d) => Config::load(d)?,
            None => Config::default(),
        };
        let history = History::open(dir.as_deref()).map_err(|_| "无法打开本地历史记录")?;
        let view = Snapshot {
            status: if config.paused { "paused" } else { "offline" }.into(),
            message: if config.paused {
                "自动登录已暂停，请检查设置后手动连接"
            } else {
                "准备连接校园网"
            }
            .into(),
            failure: None,
            account_hint: config.account_hint.clone(),
            session_hint: String::new(),
            demo,
            legacy_busy: false,
            preferences: config.prefs.clone(),
            adapters: vec![],
            selected: None,
            connected_at: None,
            retry_at: None,
            attempts: 0,
            latency: None,
            misses: 0,
            samples: VecDeque::with_capacity(61),
            rx: 0,
            tx: 0,
            history_revision: 0,
            storage_warning: false,
            reminder_due: false,
        };
        let mut x = Self {
            config,
            history,
            dir,
            view,
            active: None,
            binding: None,
            remember_after_success: false,
            guard: None,
            worker: None,
            generation: 0,
            signals,
            retry_deadline: None,
            stable: None,
            wanted: false,
            suspended: false,
            baseline: None,
            tick: 0,
            step_count: 0,
            adapter_ticks: 0,
            loss_ticks: 0,
            ui_visible: true,
        };
        x.refresh();
        if demo {
            for _ in 0..61 {
                x.sample()
            }
        }
        Ok(x)
    }
    fn persist(&self, c: &Config) -> Result<(), String> {
        if let Some(d) = self.dir.as_ref() {
            c.save(d)
        } else {
            Ok(())
        }
    }
    fn commit(&mut self, c: Config) -> Result<(), String> {
        self.persist(&c)?;
        self.view.account_hint = c.account_hint.clone();
        self.view.preferences = c.prefs.clone();
        self.config = c;
        Ok(())
    }
    fn event(&mut self, kind: &str, detail: &str) {
        if self.history.event(kind, detail).is_err() {
            self.view.storage_warning = true
        }
        self.view.history_revision += 1;
    }
    fn state(&mut self, status: &str, msg: &str) {
        if self.view.status != status || self.view.message != msg {
            crate::log::info("state", &format!("{} -> {} ({})", self.view.status, status, msg));
        }
        self.view.status = status.into();
        self.view.message = msg.into();
        if status != "online" {
            self.view.connected_at = None;
            self.view.latency = None;
            self.stable = None;
            self.history.break_pair()
        }
        if status != "retrying" {
            self.view.retry_at = None;
            self.retry_deadline = None;
        }
    }
    fn refresh(&mut self) {
        let v = &mut self.view;
        v.legacy_busy = !v.demo && self.guard.is_none() && platform::legacy_busy();
        v.adapters = if v.demo {
            vec![Adapter::sample()]
        } else {
            platform::adapters()
        };
        v.selected = platform::select(
            &v.adapters,
            self.binding
                .as_deref()
                .unwrap_or(&self.config.prefs.adapter_id),
        );
        let date = &self.config.prefs.reminder;
        v.reminder_due = !date.is_empty() && *date <= Local::now().date_naive().to_string();
    }
    fn sample(&mut self) {
        self.tick += 1;
        let mut point = Sample::default();
        if self.view.demo {
            let t = self.tick as f64;
            point.down = (1_300_000.0
                + 480_000.0 * (t / 4.5).sin()
                + 280_000.0 * (t / 1.9).cos()
                + 1_900_000.0 * (t / 13.0).sin().powi(12)) as u64;
            point.up =
                (210_000.0 + 100_000.0 * (t / 7.0).cos() + 50_000.0 * (t / 2.2).sin()) as u64;
            self.view.rx += point.down;
            self.view.tx += point.up;
            let _ = self.history.traffic(point.down, point.up);
        } else if let Some(a) = self.view.selected.as_ref().filter(|a| a.up) {
            let t = Instant::now();
            if let Some((prev, rx, tx, then)) = self.baseline.take() {
                let dt = t.duration_since(then).as_secs_f64();
                if prev == a.id && dt >= 0.1 && dt < 30. && a.rx >= rx && a.tx >= tx {
                    let (dr, dt_bytes) = (a.rx - rx, a.tx - tx);
                    self.view.rx += dr;
                    self.view.tx += dt_bytes;
                    point.down = (dr as f64 / dt) as u64;
                    point.up = (dt_bytes as f64 / dt) as u64;
                    if self.history.traffic(dr, dt_bytes).is_err() {
                        self.view.storage_warning = true
                    }
                }
            }
            self.baseline = Some((a.id.clone(), a.rx, a.tx, t));
        } else {
            self.baseline = None
        }
        if self.view.samples.len() >= 61 {
            self.view.samples.pop_front();
        }
        self.view.samples.push_back(point);
    }
    fn release(&mut self) {
        self.wanted = false;
        self.active = None;
        self.remember_after_success = false;
        self.binding = None;
        self.guard = None;
        self.view.session_hint.clear();
        self.view.attempts = 0;
        self.retry_deadline = None;
        self.view.retry_at = None;
    }
    async fn stop(&mut self) {
        self.generation += 1;
        if let Some(Worker { stop, mut task }) = self.worker.take() {
            let _ = stop.send(());
            if time::timeout(Duration::from_millis(1200), &mut task)
                .await
                .is_err()
            {
                task.abort();
                let _ = task.await;
            }
        }
    }
    fn fail(&mut self, reason: Failure) {
        crate::log::warn("engine", &format!("会话异常: {reason:?} - {}", reason.message()));
        self.view.failure = Some(reason);
        self.event("failure", reason.message());
        if let Some(seconds) = backoff(
            reason,
            self.view.attempts,
            self.config.prefs.retry && self.wanted && !self.suspended,
        ) {
            self.state("retrying", reason.message());
            self.view.retry_at = Some(now() + seconds as i64);
            self.retry_deadline = Some(Instant::now() + Duration::from_secs(seconds));
        } else {
            self.release();
            self.config.paused = true;
            if self.persist(&self.config).is_err() {
                self.view.storage_warning = true
            }
            self.state("paused", reason.message());
        }
    }
    fn connect(
        &mut self,
        user: String,
        pass: Zeroizing<String>,
        remember: bool,
    ) -> Result<(), Failure> {
        if self.wanted || self.suspended || self.worker.is_some() {
            return Ok(());
        }
        self.refresh();
        if !self.view.demo {
            let g = platform::single_instance("")?;
            let fresh = !user.is_empty() || !pass.is_empty();
            // Once chosen, never switch a live or reconnecting session to another adapter.
            // On boot a remembered adapter may still be acquiring a DHCP address.
            let binding = match self.view.selected.as_ref() {
                Some(a)
                    if a.ready()
                        || (!self.config.prefs.adapter_id.is_empty() && a.link_ready())
                        || (self.view.adapters.len() == 1 && a.link_ready()) =>
                {
                    if platform::port_owner(a.ip)?.is_some() {
                        return Err(Failure::PortOccupied);
                    }
                    if !a.routed {
                        crate::log::warn(
                            "route",
                            "当前默认路由未指向所选有线网卡（可能开启了代理/TUN），继续尝试直连绑定网卡",
                        );
                    }
                    a.id.clone()
                }
                _ if !fresh && !self.config.prefs.adapter_id.is_empty() => {
                    self.config.prefs.adapter_id.clone()
                }
                Some(_) => return Err(Failure::NetworkUnavailable),
                None => return Err(Failure::AdapterMissing),
            };
            let vault = Vault::new(self.dir.as_ref().ok_or(Failure::Storage)?);
            let login = if fresh {
                Login::new(user, pass.to_string())?
            } else if !self.config.account_hint.is_empty() {
                vault.read()?
            } else {
                return Err(Failure::MissingCredential);
            };
            self.view.session_hint = store::mask(&login.user);
            self.binding = Some(binding);
            self.remember_after_success = remember && fresh;
            self.active = Some(Arc::new(login));
            self.guard = Some(g);
        }
        self.config.manual_stop = false;
        self.config.paused = false;
        self.view.account_hint = self.config.account_hint.clone();
        if self.persist(&self.config).is_err() {
            self.release();
            return Err(Failure::Storage);
        }
        self.view.attempts = 0;
        self.wanted = true;
        self.start_worker();
        Ok(())
    }
    fn start_worker(&mut self) {
        if !self.wanted || self.suspended || self.worker.is_some() {
            return;
        }
        self.refresh();
        let Some(a) = self.view.selected.clone().filter(|ad| {
            if self.binding.is_some() {
                ad.link_ready()
            } else {
                ad.ready()
            }
        }) else {
            self.state("waiting", "等待已绑定的校园网网卡恢复");
            return;
        };
        self.loss_ticks = 0;
        self.generation += 1;
        self.view.failure = None;
        self.view.misses = 0;
        self.state("connecting", "正在连接校园网");
        let generation = self.generation;
        let (stop, cancel) = oneshot::channel();
        let credential = self.active.clone();
        let demo = self.view.demo;
        let sender = self.signals.clone();
        let task = tokio::spawn(async move {
            let emit = |sig| {
                let _ = sender.send((generation, sig));
            };
            let result = serve(a, credential, demo, cancel, &emit).await;
            if let Err(e) = result {
                emit(Signal::End(e))
            }
        });
        self.worker = Some(Worker { stop, task });
    }
    async fn received(&mut self, generation: u64, signal: Signal) {
        if generation != self.generation || !self.wanted || self.suspended {
            return;
        }
        match signal {
            Signal::Online => {
                if self.remember_after_success {
                    self.remember_after_success = false;
                    if let (Some(dir), Some(login)) = (&self.dir, &self.active) {
                        if Vault::new(dir).save(login).is_ok() {
                            let mut c = self.config.clone();
                            c.account_hint = store::mask(&login.user);
                            if let Some(id) = &self.binding {
                                c.prefs.adapter_id = id.clone()
                            }
                            if self.commit(c).is_err() {
                                self.view.storage_warning = true
                            }
                        } else {
                            self.view.storage_warning = true
                        }
                    }
                }
                self.state(
                    "online",
                    if self.view.demo {
                        "本地模拟会话"
                    } else {
                        "校园网认证成功"
                    },
                );
                self.view.connected_at = Some(now());
                self.stable = Some(Instant::now());
                self.event(
                    "online",
                    if self.view.demo {
                        "模拟会话已建立"
                    } else {
                        "已连接校园网"
                    },
                );
            }
            Signal::Beat(ms) => {
                if self.history.heartbeat(ms).is_err() {
                    self.view.storage_warning = true
                }
                self.view.latency = ms;
                if ms.is_some() {
                    self.view.misses = 0
                } else {
                    self.view.misses += 1
                }
                self.view.history_revision += 1;
            }
            Signal::End(e) => {
                self.stop().await;
                self.fail(e)
            }
        }
    }
    async fn step(&mut self) -> bool {
        if self.suspended {
            return false;
        }
        self.step_count = self.step_count.wrapping_add(1);
        let mut changed = false;
        let busy_state = matches!(
            self.view.status.as_str(),
            "connecting" | "waiting" | "retrying"
        );
        let should_poll =
            self.ui_visible || self.view.demo || busy_state || self.step_count % 5 == 0;
        let old = self.view.selected.clone();
        if should_poll {
            self.refresh();
            self.sample();
            changed = true;
        }
        if self.step_count % 30 == 0 {
            match self.history.flush() {
                Ok(true) => {
                    self.view.history_revision += 1;
                    changed = true;
                }
                Ok(false) => {}
                Err(_) => {
                    crate::log::warn("store", "定期刷盘失败");
                    self.view.storage_warning = true;
                    changed = true;
                }
            }
        }
        if self
            .stable
            .is_some_and(|t| t.elapsed() >= Duration::from_secs(120))
        {
            self.view.attempts = 0;
            self.stable = None;
            changed = true;
        }
        if !self.wanted {
            return changed;
        }
        if should_poll {
            let new = &self.view.selected;
            let hard_same = match (old.as_ref(), new.as_ref()) {
                (Some(a), Some(b)) => a.id == b.id && a.ip == b.ip && b.link_ready(),
                _ => false,
            };
            let recovered = match (old.as_ref(), new.as_ref()) {
                (Some(a), Some(b)) => {
                    a.id == b.id
                        && a.ip == b.ip
                        && if self.binding.is_some() {
                            b.link_ready()
                        } else {
                            b.ready()
                        }
                }
                _ => false,
            };
            if self.worker.is_some() {
                if !hard_same {
                    self.loss_ticks += 1;
                    if self.loss_ticks >= 2 {
                        self.loss_ticks = 0;
                        self.stop().await;
                        if self.config.prefs.retry {
                            self.event("lost", "有线链路或 IPv4 地址发生变化");
                            self.state("waiting", "等待网卡和校园网路由恢复");
                        } else {
                            self.fail(Failure::NetworkUnavailable)
                        }
                        changed = true;
                    }
                } else {
                    self.loss_ticks = 0;
                }
            } else if self.view.status == "waiting" {
                self.adapter_ticks = if recovered { self.adapter_ticks + 1 } else { 0 };
                if self.adapter_ticks >= 2 {
                    self.adapter_ticks = 0;
                    self.event("retry", "网络已恢复，重新连接");
                    self.start_worker();
                    changed = true;
                }
            }
        }
        if self.worker.is_none()
            && self.view.status != "waiting"
            && self.retry_deadline.is_some_and(|t| Instant::now() >= t)
        {
            self.view.attempts += 1;
            self.event("retry", &format!("第 {} 次自动重试", self.view.attempts));
            self.start_worker();
            changed = true;
        }
        changed
    }
    async fn diagnosis(&mut self) -> Value {
        self.refresh();
        let a = self.view.selected.as_ref();
        let busy = if self.view.demo {
            Ok(None)
        } else {
            platform::port_owner(a.and_then(|x| x.ip))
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
            if self.view.demo {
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
        let proxy_server: Option<String> = if self.view.demo {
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
            !self.view.legacy_busy,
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
            self.view.status == "online",
            "会话已建立",
            "尚未建立会话，请查看首页",
        );
        if self.view.demo {
            item(&mut checks, "校内 DNS 解析", true, "演示模式跳过真实域名解析", "");
            item(&mut checks, "校内服务可达", true, "演示模式跳过真实校内探测", "");
            item(&mut checks, "互联网连通", true, "演示模式跳过真实外网探测", "");
        } else {
            let probe_timeout = Duration::from_millis(2000);
            let (dns_res, campus_res, inet_res) = tokio::join!(
                time::timeout(probe_timeout, tokio::net::lookup_host(("ip.jlu.edu.cn", 443))),
                time::timeout(
                    probe_timeout,
                    tokio::net::TcpStream::connect(("ip.jlu.edu.cn", 443))
                ),
                time::timeout(
                    probe_timeout,
                    tokio::net::TcpStream::connect(("www.baidu.com", 443))
                ),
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
        }
        json!({
            "checks": checks,
            "portOwner": busy.ok().flatten(),
            "proxyServer": proxy_server,
            "demo": self.view.demo
        })
    }
    async fn handle(&mut self, command: Command) -> Answer {
        match command {
            Command::Connect {
                user,
                pass,
                remember,
            } => {
                if let Err(f) = self.connect(user, pass, remember) {
                    self.fail(f);
                    return Err(f.message().into());
                }
            }
            Command::Disconnect => {
                self.stop().await;
                self.release();
                self.config.manual_stop = true;
                self.config.paused = false;
                self.view.failure = None;
                self.view.misses = 0;
                self.state("offline", "已手动断开");
                self.event("manual", "主动断开，已停止自动重连");
                self.persist(&self.config)?;
            }
            Command::Save(p) => {
                p.validate()?;
                let old = self.config.prefs.clone();
                if self.wanted && p.adapter_id != old.adapter_id {
                    return Err("请先断开连接再切换网卡".into());
                }
                if p.adapter_id != old.adapter_id
                    && !p.adapter_id.is_empty()
                    && !self.view.adapters.iter().any(|a| a.id == p.adapter_id)
                {
                    return Err("所选网卡不可用".into());
                }
                if self.view.demo && (p.start_at_login || p.auto_login || p.hotkey) {
                    return Err("演示模式不会修改系统启动或快捷键设置".into());
                }
                if p.auto_login && self.config.account_hint.is_empty() {
                    return Err("请先在登录时勾选记住密码".into());
                }
                let mut c = self.config.clone();
                c.prefs = p.clone();
                if old.start_at_login != p.start_at_login {
                    platform::startup(p.start_at_login)?
                }
                if let Err(e) = self.commit(c) {
                    if old.start_at_login != p.start_at_login {
                        let _ = platform::startup(old.start_at_login);
                    }
                    return Err(e);
                }
                self.refresh();
                if !p.retry && matches!(self.view.status.as_str(), "waiting" | "retrying") {
                    self.release();
                    self.state("offline", "已取消自动重连");
                }
            }
            Command::Forget => {
                if self.wanted {
                    return Err("请先断开连接再清除保存的账号".into());
                }
                if let Some(d) = &self.dir {
                    Vault::new(d).forget().map_err(|e| e.message())?
                }
                let mut c = self.config.clone();
                c.account_hint.clear();
                c.prefs.auto_login = false;
                self.commit(c)?;
            }
            Command::History => {
                return self
                    .history
                    .report()
                    .map(|r| json!(r))
                    .map_err(|_| "读取历史失败".into())
            }
            Command::Clear => {
                self.history.clear().map_err(|_| "无法清空历史")?;
                self.view.history_revision += 1;
            }
            Command::Diagnose => return Ok(self.diagnosis().await),
            Command::Suspend => {
                if !self.suspended {
                    self.suspended = true;
                    self.stop().await;
                    self.baseline = None;
                    if self.wanted {
                        self.state("suspended", "电脑正在休眠");
                        self.event("suspend", "休眠前结束会话");
                    }
                    let _ = self.history.flush();
                }
            }
            Command::Resume => {
                if self.suspended {
                    self.suspended = false;
                    self.refresh();
                    if self.wanted
                        && self.config.prefs.wake
                        && !self.config.manual_stop
                        && !self.config.paused
                    {
                        self.state("waiting", "唤醒后等待有线网就绪");
                        self.adapter_ticks = 0;
                    } else if self.wanted {
                        self.release();
                        self.state("offline", "唤醒后请手动连接")
                    }
                }
            }
            Command::Simulate(e) if self.view.demo && self.wanted => {
                self.stop().await;
                self.fail(e);
            }
            Command::Simulate(_) => return Err("仅演示会话支持模拟事件".into()),
            Command::UiVisible(v) => {
                self.ui_visible = v;
                if v {
                    self.refresh();
                }
            }
            Command::DisableHotkey => {
                let mut c = self.config.clone();
                c.prefs.hotkey = false;
                self.commit(c)?;
            }
            Command::Quit => {
                self.stop().await;
                self.release();
                let _ = self.history.flush();
                self.state("offline", "已退出");
            }
        }
        Ok(Value::Null)
    }
    async fn run(
        mut self,
        mut commands: mpsc::Receiver<(Command, oneshot::Sender<Answer>)>,
        mut events: mpsc::UnboundedReceiver<(u64, Signal)>,
        tx: watch::Sender<Snapshot>,
    ) {
        if self.view.demo || (self.config.startup() && !self.view.legacy_busy) {
            let _ = self.handle(Command::login()).await;
        }
        let mut ticker = time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                cmd=commands.recv()=>{
                    let Some((cmd,reply))=cmd else{self.stop().await;break};
                    let exit=matches!(cmd,Command::Quit);
                    let response=self.handle(cmd).await;
                    tx.send_replace(self.view.clone());
                    let _=reply.send(response);
                    if exit{break}
                    continue;
                }
                Some((gen,signal))=events.recv()=>self.received(gen,signal).await,
                _=ticker.tick()=>{
                    if !self.step().await {
                        continue;
                    }
                }
            }
            tx.send_replace(self.view.clone());
        }
    }
}
async fn serve(
    a: Adapter,
    login: Option<Arc<Login>>,
    demo: bool,
    mut stop: oneshot::Receiver<()>,
    emit: &(impl Fn(Signal) + Sync),
) -> Result<(), Failure> {
    if demo {
        emit(Signal::Online);
        let mut t = 0u32;
        loop {
            emit(Signal::Beat(Some((9 + t % 7) as f64)));
            t = t.wrapping_add(1);
            tokio::select! {_=&mut stop=>return Ok(()),_=time::sleep(Duration::from_secs(3))=>{}}
        }
    }
    let login = login.ok_or(Failure::MissingCredential)?;
    let mut session = tokio::select! {
        biased;
        _=&mut stop=>return Ok(()),
        result=Session::connect(&login,a.ip.ok_or(Failure::NetworkUnavailable)?,a.mac)=>result?
    };
    emit(Signal::Online);
    let mut missed = 0;
    loop {
        let result = tokio::select! {
            biased;
            _=&mut stop=>break,
            r=session.heartbeat()=>r,
        };
        match result {
            Ok(rtt_ms) => {
                missed = 0;
                emit(Signal::Beat(Some(rtt_ms)))
            }
            Err(Failure::NetworkTimeout) => {
                emit(Signal::Beat(None));
                missed += 1;
                if missed >= 3 {
                    return Err(Failure::HeartbeatTimeout);
                }
            }
            Err(e) => return Err(e),
        }
        tokio::select! {
            _=&mut stop=>break,
            _=time::sleep(auth::PERIOD)=>{},
            e=session.wait_for_rejection()=>return Err(e)
        }
    }
    let _ = time::timeout(Duration::from_millis(1000), session.logout(&login)).await;
    Ok(())
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
