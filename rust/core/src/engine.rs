//! One serialized owner for the session, its timers, user intent and database.
//! Closing a WebView only drops a receiver. A cancelled worker is joined before another can bind.
use crate::{
    auth::{self, Failure, GatewayUsage, Login, Session},
    platform::{self, Adapter, Vault},
    store::{self, BillingView, Config, History, Preferences, SavedAccount},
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
    pub accounts: Vec<SavedAccount>,
    pub active_account_id: String,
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
    pub month_bytes: u64,
    pub quota_due: bool,
    pub gateway_usage: Option<GatewayUsage>,
    pub billing: BillingView,
    pub history_revision: u64,
    pub storage_warning: bool,
    pub reminder_due: bool,
}
impl Snapshot {
    pub fn brief(&self) -> Value {
        json!({"status":self.status,"message":self.message,"demo":self.demo,"failure":self.failure,
               "connectedAt":self.connected_at,"latency":self.latency,"attempts":self.attempts,
               "retryAt":self.retry_at,"rx":self.rx,"tx":self.tx,"monthBytes":self.month_bytes,
               "quotaDue":self.quota_due,"legacyBusy":self.legacy_busy})
    }
}
pub enum Command {
    Connect {
        user: String,
        pass: Zeroizing<String>,
        remember: bool,
    },
    ConnectAccount {
        id: String,
    },
    SelectAccount {
        id: String,
        label: Option<String>,
    },
    ForgetAccount(String),
    Disconnect,
    Save(Preferences),
    Forget,
    History,
    Clear,
    Diagnose,
    ExportDiagnostics,
    RefreshGateway,
    SaveBilling {
        balance_yuan: Option<f64>,
        registered_mac: Option<String>,
        clear: bool,
    },
    ImportPortalText(String),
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
    Gateway(GatewayUsage),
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
        let mut config = match &dir {
            Some(d) => Config::load(d)?,
            None => Config::default(),
        };
        if let Some(d) = &dir {
            if config.accounts.is_empty() && !config.account_hint.is_empty() {
                if let Ok(legacy) = Vault::new(d).read() {
                    let id = store::account_id(&legacy.user);
                    let hint = store::mask(&legacy.user);
                    if Vault::for_account(d, &id).save(&legacy).is_ok() {
                        config.accounts.push(SavedAccount {
                            id: id.clone(),
                            hint,
                            label: String::new(),
                        });
                        config.active_account_id = id;
                        config.sync_hint();
                        let _ = config.save(d);
                    }
                }
            }
        }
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
            accounts: config.accounts.clone(),
            active_account_id: config.active_account_id.clone(),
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
            month_bytes: 0,
            quota_due: false,
            gateway_usage: None,
            billing: BillingView::default(),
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
    fn update_billing(&mut self) {
        let current_mac = self.view.selected.as_ref().map(|a| a.mac).unwrap_or([0; 6]);
        let gw_cents = self
            .view
            .gateway_usage
            .as_ref()
            .and_then(|g| g.gateway_balance_cents);
        self.view.billing = store::estimate_billing(
            &self.config.billing,
            gw_cents,
            current_mac,
            Local::now().date_naive(),
        );
    }
    fn spawn_gateway_fetch(&mut self) {
        if self.view.demo {
            self.view.gateway_usage = Some(GatewayUsage {
                used_minutes: 12480,
                used_flow_kb: 34_603_008,
                gateway_balance_cents: None,
                fetched_at: now(),
            });
            self.update_billing();
            return;
        }
        if self.view.status != "online" {
            return;
        }
        let (server_ip, _) = self.config.prefs.resolved_server();
        let gen = self.generation;
        let sender = self.signals.clone();
        tokio::spawn(async move {
            if let Some(usage) = auth::fetch_gateway_usage(server_ip).await {
                let _ = sender.send((gen, Signal::Gateway(usage)));
            }
        });
    }
    fn commit(&mut self, c: Config) -> Result<(), String> {
        self.persist(&c)?;
        self.view.account_hint = c.account_hint.clone();
        self.view.accounts = c.accounts.clone();
        self.view.active_account_id = c.active_account_id.clone();
        self.view.preferences = c.prefs.clone();
        self.config = c;
        self.update_billing();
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
        let (server_ip, _) = self.config.prefs.resolved_server();
        let quota_gb = self.config.prefs.quota_gb;
        let date = self.config.prefs.reminder.clone();
        let v = &mut self.view;
        v.legacy_busy = !v.demo && self.guard.is_none() && platform::legacy_busy();
        v.adapters = if v.demo {
            vec![Adapter::sample()]
        } else {
            platform::adapters_for(server_ip)
        };
        v.selected = platform::select(
            &v.adapters,
            self.binding
                .as_deref()
                .unwrap_or(&self.config.prefs.adapter_id),
        );
        v.reminder_due = !date.is_empty() && date <= Local::now().date_naive().to_string();
        v.month_bytes = self.history.month_total();
        v.quota_due =
            quota_gb > 0 && v.month_bytes >= (quota_gb as u64).saturating_mul(1_073_741_824);
        self.update_billing();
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
        if self.wanted {
            self.history.record_drop();
        }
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
            let (_, server_port) = self.config.prefs.resolved_server();
            // Once chosen, never switch a live or reconnecting session to another adapter.
            // On boot a remembered adapter may still be acquiring a DHCP address.
            let binding = match self.view.selected.as_ref() {
                Some(a)
                    if a.ready()
                        || (!self.config.prefs.adapter_id.is_empty() && a.link_ready())
                        || (self.view.adapters.len() == 1 && a.link_ready()) =>
                {
                    if platform::port_owner_on(a.ip, server_port)?.is_some() {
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
            let dir = self.dir.as_ref().ok_or(Failure::Storage)?;
            let login = if fresh {
                Login::new(user, pass.to_string())?
            } else if !self.config.active_account_id.is_empty() {
                Vault::for_account(dir, &self.config.active_account_id)
                    .read()
                    .or_else(|_| Vault::new(dir).read())?
            } else if let Some(first) = self.config.accounts.first() {
                Vault::for_account(dir, &first.id)
                    .read()
                    .or_else(|_| Vault::new(dir).read())?
            } else if !self.config.account_hint.is_empty() {
                Vault::new(dir).read()?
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
        let (server_ip, server_port) = self.config.prefs.resolved_server();
        let sender = self.signals.clone();
        let task = tokio::spawn(async move {
            let emit = |sig| {
                let _ = sender.send((generation, sig));
            };
            let result = serve(a, credential, demo, server_ip, server_port, cancel, &emit).await;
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
                        let id = store::account_id(&login.user);
                        let hint = store::mask(&login.user);
                        if Vault::for_account(dir, &id).save(login).is_ok() {
                            let mut c = self.config.clone();
                            if let Some(existing) = c.accounts.iter_mut().find(|a| a.id == id) {
                                existing.hint = hint;
                            } else {
                                c.accounts.push(SavedAccount {
                                    id: id.clone(),
                                    hint,
                                    label: String::new(),
                                });
                            }
                            c.active_account_id = id;
                            c.sync_hint();
                            if let Some(aid) = &self.binding {
                                c.prefs.adapter_id = aid.clone()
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
                self.spawn_gateway_fetch();
            }
            Signal::Gateway(usage) => {
                self.view.gateway_usage = Some(usage);
                self.update_billing();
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
        if self.view.status == "online" {
            self.history.add_online_secs(1);
        }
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
            self.view.month_bytes = self.history.month_total();
            let quota_gb = self.config.prefs.quota_gb;
            self.view.quota_due = quota_gb > 0
                && self.view.month_bytes >= (quota_gb as u64).saturating_mul(1_073_741_824);
            changed = true;
        }
        if self.step_count % 600 == 0 && self.view.status == "online" {
            self.spawn_gateway_fetch();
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
                        self.history.record_drop();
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
        let (_, server_port) = self.config.prefs.resolved_server();
        let busy = if self.view.demo {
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
        if !self.config.billing.registered_mac.is_empty() {
            item(
                &mut checks,
                "登记 MAC 核对",
                !self.view.billing.mac_mismatch,
                "当前有线网卡 MAC 与营业厅登记一致",
                "当前有线网卡 MAC 与营业厅登记不一致，请前往营业厅核对变更",
            );
        }
        if self.view.demo {
            item(&mut checks, "校内 DNS 解析", true, "演示模式跳过真实域名解析", "");
            item(&mut checks, "校内服务可达", true, "演示模式跳过真实校内探测", "");
            item(&mut checks, "互联网连通", true, "演示模式跳过真实外网探测", "");
            item(&mut checks, "IPv6 连通性", true, "演示模式跳过真实 IPv6 探测", "");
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
                time::timeout(probe_timeout, tokio::net::lookup_host(("ip.jlu.edu.cn", 443))),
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
            Command::ConnectAccount { id } => {
                if !self.view.demo {
                    if !self.config.accounts.iter().any(|a| a.id == id) {
                        return Err("未找到所选保存账号".into());
                    }
                    let mut c = self.config.clone();
                    c.active_account_id = id;
                    c.sync_hint();
                    self.commit(c)?;
                }
                if let Err(f) = self.connect(String::new(), Zeroizing::new(String::new()), false) {
                    self.fail(f);
                    return Err(f.message().into());
                }
            }
            Command::SelectAccount { id, label } => {
                if self.view.demo {
                    return Ok(Value::Null);
                }
                let mut c = self.config.clone();
                let Some(entry) = c.accounts.iter_mut().find(|a| a.id == id) else {
                    return Err("未找到所选保存账号".into());
                };
                if let Some(l) = label {
                    entry.label = l.trim().chars().take(24).collect();
                }
                c.active_account_id = id;
                c.sync_hint();
                self.commit(c)?;
            }
            Command::ForgetAccount(id) => {
                if self.wanted && (id.is_empty() || id == self.config.active_account_id) {
                    return Err("请先断开连接再清除当前使用的账号".into());
                }
                let mut c = self.config.clone();
                if let Some(d) = &self.dir {
                    Vault::for_account(d, &id)
                        .forget()
                        .map_err(|e| e.message())?;
                    if c.accounts.len() <= 1 {
                        let _ = Vault::new(d).forget();
                    }
                }
                c.accounts.retain(|a| a.id != id);
                c.sync_hint();
                if c.accounts.is_empty() {
                    c.prefs.auto_login = false;
                }
                self.commit(c)?;
            }
            Command::Save(p) => {
                p.validate()?;
                let old = self.config.prefs.clone();
                if self.wanted && p.adapter_id != old.adapter_id {
                    return Err("请先断开连接再切换网卡".into());
                }
                if self.wanted && (p.server_ip != old.server_ip || p.server_port != old.server_port)
                {
                    return Err("请先断开连接再修改认证服务器".into());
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
                    for a in &self.config.accounts {
                        let _ = Vault::for_account(d, &a.id).forget();
                    }
                    Vault::new(d).forget().map_err(|e| e.message())?
                }
                let mut c = self.config.clone();
                c.accounts.clear();
                c.active_account_id.clear();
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
            Command::RefreshGateway => {
                if self.view.demo {
                    self.spawn_gateway_fetch();
                    return Ok(json!(self.view.gateway_usage));
                }
                if self.view.status != "online" {
                    return Err("请先连接校园网再刷新校方计费信息".into());
                }
                let (server_ip, _) = self.config.prefs.resolved_server();
                if let Some(usage) = auth::fetch_gateway_usage(server_ip).await {
                    self.view.gateway_usage = Some(usage.clone());
                    self.update_billing();
                    return Ok(json!(usage));
                }
                return Err("暂未读取到校方网关计费页，请确认已直连校园网".into());
            }
            Command::SaveBilling {
                balance_yuan,
                registered_mac,
                clear,
            } => {
                let mut c = self.config.clone();
                if clear {
                    c.billing = Default::default();
                } else {
                    if let Some(y) = balance_yuan {
                        if !y.is_finite() || !(-1000.0..=100_000.0).contains(&y) {
                            return Err("请输入合理的余额金额（-1000 ～ 100000 元）".into());
                        }
                        c.billing.synced_balance_cents = Some((y * 100.0).round() as i64);
                        c.billing.synced_date = Local::now().date_naive().to_string();
                    }
                    if let Some(m) = registered_mac {
                        let trimmed = m.trim();
                        if trimmed.is_empty() {
                            c.billing.registered_mac.clear();
                        } else {
                            c.billing.registered_mac = store::normalize_mac(trimmed)
                                .ok_or("MAC 地址格式无效（如 AA:BB:CC:DD:EE:FF）")?;
                        }
                    }
                }
                self.commit(c)?;
            }
            Command::ImportPortalText(text) => {
                let parsed = store::parse_portal_text(&text);
                if parsed.balance_cents.is_none() && parsed.registered_mac.is_none() {
                    return Err(
                        "未在粘贴内容中识别到余额或 MAC 地址，请先在营业厅点「信息」后全选复制"
                            .into(),
                    );
                }
                let mut c = self.config.clone();
                if let Some(cents) = parsed.balance_cents {
                    c.billing.synced_balance_cents = Some(cents);
                    c.billing.synced_date = Local::now().date_naive().to_string();
                }
                if let Some(mac) = &parsed.registered_mac {
                    c.billing.registered_mac = mac.clone();
                }
                self.commit(c)?;
                return Ok(json!(parsed));
            }
            Command::ExportDiagnostics => {
                let diag = self.diagnosis().await;
                let mut lines = vec![
                    format!(
                        "吉连 · JLU Connect 0.7.0 脱敏排障报告（{}）",
                        if self.view.demo { "离线演示" } else { "实网模式" }
                    ),
                    format!("生成时间: {}", Local::now().format("%Y-%m-%d %H:%M:%S")),
                    format!(
                        "状态: {} · 失败代码: {}",
                        self.view.status,
                        self.view
                            .failure
                            .map(|f| format!("{f:?}"))
                            .unwrap_or_else(|| "无".into())
                    ),
                    format!(
                        "网卡概览: 协商速率 {} Mbps · IPv4 {} · IPv6 {}",
                        self.view.selected.as_ref().map(|a| a.speed).unwrap_or(0),
                        if self.view.selected.as_ref().is_some_and(|a| a.ip.is_some()) {
                            "已获取"
                        } else {
                            "未获取"
                        },
                        if self.view.selected.as_ref().is_some_and(|a| a.ipv6.is_some()) {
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
                if !self.view.demo {
                    let logs = crate::log::read_recent(40);
                    if !logs.is_empty() {
                        lines.push(String::new());
                        lines.push("【近期脱敏日志】".into());
                        lines.extend(logs);
                    }
                }
                lines.push(String::new());
                lines.push("说明: 已省略账号、IPv4/IPv6 地址、MAC 地址、代理地址及进程信息。".into());
                return Ok(json!({ "text": lines.join("\n") }));
            }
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
    server_ip: std::net::Ipv4Addr,
    server_port: u16,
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
        result=Session::connect_to(&login,a.ip.ok_or(Failure::NetworkUnavailable)?,a.mac,server_ip,server_port)=>result?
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
