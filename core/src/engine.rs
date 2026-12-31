//! One serialized owner for the session, its timers, user intent and database.
//! Closing a WebView only drops a receiver. A cancelled worker is joined before another can bind.
use crate::{
    auth::{self, Failure, GatewayUsage, Login, Session},
    platform::{self, Adapter, Vault},
    store::{self, AccountData, BillingView, Config, History, Preferences, SavedAccount},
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
    pub at: i64,
    pub seconds: u32,
    pub down: u64,
    pub up: u64,
}
#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(skip)]
    generation: u64,
    pub status: String,
    pub message: String,
    pub failure: Option<Failure>,
    pub demo: bool,
    pub legacy_busy: bool,
    pub account_hint: String,
    pub session_hint: String,
    pub session_account_id: String,
    pub temporary_account: bool,
    pub billing_needs_review: bool,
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
    ApplyGateway {
        generation: u64,
        usage: GatewayUsage,
    },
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
    pub async fn diagnose(&self, export: bool) -> Answer {
        let view = self.snapshot();
        time::timeout(
            Duration::from_secs(5),
            crate::diagnostics::run(&view, export),
        )
        .await
        .map_err(|_| "网络诊断超时，请重试")?
    }
    pub async fn refresh_gateway(&self) -> Answer {
        let view = self.snapshot();
        if view.status != "online" {
            return Err("请先连接校园网再刷新校方计费信息".into());
        }
        let usage = if view.demo {
            demo_usage()
        } else {
            let (ip, _) = view.preferences.resolved_server();
            auth::fetch_gateway_usage(ip)
                .await
                .ok_or("暂未读取到校方网关计费页，请确认已直连校园网")?
        };
        self.ask(Command::ApplyGateway {
            generation: view.generation,
            usage,
        })
        .await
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
    // Compare against the endpoint used to bind this socket, never the previous poll.
    adapter: String,
    ip: Option<std::net::Ipv4Addr>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}
struct Machine {
    config: Config,
    dir: Option<PathBuf>,
    history: History,
    view: Snapshot,
    active: Option<Arc<Login>>,
    temporary_data: AccountData,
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
fn demo_usage() -> GatewayUsage {
    GatewayUsage {
        used_minutes: 12480,
        used_flow_kb: 34_603_008,
        gateway_balance_cents: None,
        fetched_at: now(),
    }
}
fn selected_login(
    config: &Config,
    read: impl FnOnce(&str) -> Result<Login, Failure>,
) -> Result<Login, Failure> {
    let id = &config.active_account_id;
    if id.is_empty() || !config.accounts.iter().any(|a| &a.id == id) {
        return Err(Failure::MissingCredential);
    }
    let login = read(id)?;
    if store::account_id(&login.user) != *id {
        return Err(Failure::MissingCredential);
    }
    Ok(login)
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
            // Login never falls back to the legacy single-user key after migration.
            let mut migrated_key = false;
            if config.accounts.is_empty() && !config.account_hint.is_empty() {
                if let Ok(legacy) = Vault::new(d).read() {
                    let hint = store::mask(&legacy.user);
                    if hint == config.account_hint {
                        let id = store::account_id(&legacy.user);
                        if Vault::for_account(d, &id).save(&legacy).is_ok() {
                            config.accounts.push(SavedAccount {
                                id: id.clone(),
                                hint,
                                label: String::new(),
                            });
                            config.active_account_id = id;
                            config.sync_hint();
                            migrated_key = true;
                        }
                    }
                }
                if !migrated_key {
                    config.prefs.auto_login = false;
                    config.paused = true;
                    config.sync_hint();
                }
            }
            if config.migrate_account_data() || migrated_key {
                config.save(d)?;
                if migrated_key {
                    let _ = Vault::new(d).forget();
                }
            }
        }
        let history = History::open(dir.as_deref()).map_err(|_| "无法打开本地历史记录")?;
        let view = Snapshot {
            generation: 0,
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
            session_account_id: String::new(),
            temporary_account: false,
            billing_needs_review: false,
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
            temporary_data: AccountData::default(),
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
        if !demo
            && x.config.prefs.start_at_login
            && !x.config.paused
            && platform::migrate_startup_path().is_err()
        {
            x.view.storage_warning = true;
        }
        if demo {
            let end = now();
            for offset in (0..61).rev() {
                x.sample(end - offset)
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
    // "Default" is the next login. A running session keeps its own immutable owner.
    fn profile_id(&self) -> Option<&str> {
        if self.view.temporary_account || self.view.demo {
            return None;
        }
        let id = if self.view.session_account_id.is_empty() {
            &self.config.active_account_id
        } else {
            &self.view.session_account_id
        };
        self.config
            .accounts
            .iter()
            .any(|a| &a.id == id)
            .then_some(id.as_str())
    }
    fn account_data(&self) -> AccountData {
        match self.profile_id() {
            Some(id) => self
                .config
                .account_data
                .get(id)
                .cloned()
                .unwrap_or_default(),
            None => self.temporary_data.clone(),
        }
    }
    fn save_account_data(&mut self, data: AccountData) -> Result<(), String> {
        if let Some(id) = self.profile_id() {
            let mut c = self.config.clone();
            c.account_data.insert(id.into(), data);
            self.commit(c)
        } else {
            self.temporary_data = data;
            self.update_billing();
            Ok(())
        }
    }
    fn update_billing(&mut self) {
        let data = self.account_data();
        self.view.billing_needs_review = self.config.unassigned.is_some()
            && data.billing == store::BillingProfile::default()
            && !self.view.temporary_account;
        self.view.preferences.reminder = data.reminder;
        let date = &self.view.preferences.reminder;
        self.view.reminder_due =
            !date.is_empty() && date.as_str() <= Local::now().date_naive().to_string().as_str();
        let current_mac = self.view.selected.as_ref().map(|a| a.mac).unwrap_or([0; 6]);
        let gw_cents = self
            .view
            .gateway_usage
            .as_ref()
            .and_then(|g| g.gateway_balance_cents);
        self.view.billing = store::estimate_billing(
            &data.billing,
            gw_cents,
            current_mac,
            Local::now().date_naive(),
        );
    }
    fn spawn_gateway_fetch(&mut self) {
        if self.view.demo {
            self.view.gateway_usage = Some(demo_usage());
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
            crate::log::info(
                "state",
                &format!("{} -> {} ({})", self.view.status, status, msg),
            );
        }
        self.view.status = status.into();
        self.view.message = msg.into();
        if status != "online" {
            self.view.gateway_usage = None;
            self.update_billing();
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
        v.month_bytes = self.history.month_total();
        v.quota_due =
            quota_gb > 0 && v.month_bytes >= (quota_gb as u64).saturating_mul(1_073_741_824);
        self.update_billing();
    }
    fn sample(&mut self, at: i64) {
        self.tick += 1;
        let mut point = Sample {
            at,
            seconds: 1,
            ..Default::default()
        };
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
                if prev == a.id && (0.1..30.).contains(&dt) && a.rx >= rx && a.tx >= tx {
                    point.seconds = (dt.round() as u32).max(1);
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
        while self.view.samples.back().is_some_and(|s| s.at >= at) {
            self.view.samples.pop_back();
        }
        self.view.samples.push_back(point);
        self.prune_samples(at);
    }
    fn prune_samples(&mut self, at: i64) {
        self.view.samples.retain(|s| (at - 60..=at).contains(&s.at));
    }
    fn release(&mut self) {
        self.wanted = false;
        self.active = None;
        self.remember_after_success = false;
        self.binding = None;
        self.guard = None;
        self.view.session_hint.clear();
        self.view.session_account_id.clear();
        self.view.temporary_account = false;
        self.temporary_data = AccountData::default();
        self.view.gateway_usage = None;
        self.update_billing();
        self.view.attempts = 0;
        self.retry_deadline = None;
        self.view.retry_at = None;
    }
    async fn stop(&mut self) {
        self.generation += 1;
        if let Some(Worker { stop, mut task, .. }) = self.worker.take() {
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
        crate::log::warn(
            "engine",
            &format!("会话异常: {reason:?} - {}", reason.message()),
        );
        if self.view.status == "online" {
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
            } else {
                selected_login(&self.config, |id| Vault::for_account(dir, id).read())?
            };
            self.view.session_account_id = store::account_id(&login.user);
            self.view.temporary_account = fresh;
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
        self.view.generation = self.generation;
        self.view.failure = None;
        self.view.misses = 0;
        self.state("connecting", "正在连接校园网");
        let generation = self.generation;
        let (stop, cancel) = oneshot::channel();
        let credential = self.active.clone();
        let demo = self.view.demo;
        let (server_ip, server_port) = self.config.prefs.resolved_server();
        let sender = self.signals.clone();
        let adapter = a.id.clone();
        let ip = a.ip;
        let task = tokio::spawn(async move {
            let emit = |sig| {
                let _ = sender.send((generation, sig));
            };
            let result = serve(a, credential, demo, server_ip, server_port, cancel, &emit).await;
            if let Err(e) = result {
                emit(Signal::End(e))
            }
        });
        self.worker = Some(Worker {
            adapter,
            ip,
            stop,
            task,
        });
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
                            } else {
                                self.view.temporary_account = false;
                                self.update_billing();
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
            self.sample(now());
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
            let still_bound = self.worker.as_ref().is_some_and(|w| {
                new.as_ref()
                    .is_some_and(|a| a.id == w.adapter && a.ip == w.ip && a.link_ready())
            });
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
                if !still_bound {
                    self.loss_ticks += 1;
                    if self.loss_ticks >= 2 {
                        self.loss_ticks = 0;
                        self.stop().await;
                        if self.config.prefs.retry {
                            if self.view.status == "online" {
                                self.history.record_drop();
                            }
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
    fn forget_accounts(&mut self, only: Option<&str>) -> Result<(), String> {
        let mut c = self.config.clone();
        if let Some(d) = &self.dir {
            let old = Vault::new(d);
            let clear_legacy = only.is_none()
                || c.accounts.len() <= 1
                || matches!(
                    old.read(), Ok(login) if Some(store::account_id(&login.user).as_str()) == only
                );
            if clear_legacy {
                old.forget().map_err(|e| e.message())?;
            }
        }
        let failed = c.remove_accounts(only, |id| {
            if let Some(d) = &self.dir {
                Vault::for_account(d, id).forget()?;
            }
            Ok(())
        });
        self.commit(c)?;
        if failed > 0 {
            return Err(format!(
                "有 {failed} 个账号未能从凭据管理器中移除，已保留供重试"
            ));
        }
        Ok(())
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
                if self.wanted || self.suspended {
                    return Err("请先断开当前连接再切换账号".into());
                }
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
                if id.is_empty() || !self.config.accounts.iter().any(|a| a.id == id) {
                    return Err("未找到所选保存账号".into());
                }
                if self.wanted && id == self.view.session_account_id {
                    return Err("请先断开连接再清除当前使用的账号".into());
                }
                self.forget_accounts(Some(&id))?;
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
                let reminder = std::mem::take(&mut c.prefs.reminder);
                if let Some(id) = self.profile_id() {
                    c.account_data.entry(id.to_string()).or_default().reminder = reminder.clone();
                }
                if old.start_at_login != p.start_at_login {
                    platform::startup(p.start_at_login)?
                }
                if let Err(e) = self.commit(c) {
                    if old.start_at_login != p.start_at_login {
                        let _ = platform::startup(old.start_at_login);
                    }
                    return Err(e);
                }
                if self.profile_id().is_none() {
                    self.temporary_data.reminder = reminder;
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
                self.forget_accounts(None)?;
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
            Command::ApplyGateway { generation, usage } => {
                if self.generation != generation || self.view.status != "online" {
                    return Err("会话已变化，已忽略上次查询".into());
                }
                self.view.gateway_usage = Some(usage.clone());
                self.update_billing();
                return Ok(json!(usage));
            }
            Command::SaveBilling {
                balance_yuan,
                registered_mac,
                clear,
            } => {
                let mut c = self.account_data();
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
                self.save_account_data(c)?;
            }
            Command::ImportPortalText(text) => {
                let parsed = store::parse_portal_text(&text);
                if parsed.balance_cents.is_none() && parsed.registered_mac.is_none() {
                    return Err(
                        "未在粘贴内容中识别到余额或 MAC 地址，请先在营业厅点「信息」后全选复制"
                            .into(),
                    );
                }
                let mut c = self.account_data();
                if let Some(cents) = parsed.balance_cents {
                    c.billing.synced_balance_cents = Some(cents);
                    c.billing.synced_date = Local::now().date_naive().to_string();
                }
                if let Some(mac) = &parsed.registered_mac {
                    c.billing.registered_mac = mac.clone();
                }
                self.save_account_data(c)?;
                return Ok(json!(parsed));
            }
            Command::Suspend => {
                if !self.suspended {
                    self.suspended = true;
                    self.loss_ticks = 0;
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
                    self.prune_samples(now());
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
                    self.prune_samples(now());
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
