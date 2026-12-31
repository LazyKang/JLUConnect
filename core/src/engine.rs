//! One serialized owner for the session, its timers, user intent and database.
//! Closing a WebView only drops a receiver. A cancelled worker is joined before another can bind.
mod accounts;
mod billing;
mod commands;
mod session;
mod speed_task;
mod traffic;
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
    pub generation: u64,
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
    pub wireless: platform::WirelessScene,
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
    pub speed: crate::speed::Progress,
    pub gateway_usage: Option<GatewayUsage>,
    pub billing: BillingView,
    pub history_revision: u64,
    pub storage_warning: bool,
    pub reminder_due: bool,
}
/// An account alone cannot distinguish a reconnect or a new temporary login.
#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BillingSession {
    generation: u64,
    session_account_id: String,
    temporary_account: bool,
}
impl BillingSession {
    pub fn portal_preview(&self, text: &str) -> Result<(store::ParsedPortalInfo, bool), String> {
        let matched = store::portal_owner_matches(text, &self.session_account_id)?;
        let parsed = store::parse_portal_text(text);
        if parsed.balance_cents.is_none() && parsed.registered_mac.is_none() {
            return Err("未识别到余额或 MAC 地址，请在营业厅点「信息」后重新同步".into());
        }
        Ok((parsed, matched))
    }
}
impl Snapshot {
    pub fn billing_session(&self) -> BillingSession {
        BillingSession {
            generation: self.generation,
            session_account_id: self.session_account_id.clone(),
            temporary_account: self.temporary_account,
        }
    }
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
    ExportCsv,
    ExportConfig,
    ImportConfig(String),
    StartSpeed(crate::speed::Options),
    CancelSpeed,
    Clear,
    ApplyGateway {
        generation: u64,
        usage: GatewayUsage,
    },
    SaveBilling {
        session: BillingSession,
        balance_yuan: Option<f64>,
        registered_mac: Option<String>,
        clear: bool,
    },
    ImportPortalText {
        session: BillingSession,
        text: String,
        confirmed: bool,
    },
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
    Wireless(platform::WirelessScene),
    SpeedUpdate(u64, &'static str, crate::speed::Live),
    SpeedDone(u64, Result<crate::speed::Measurement, &'static str>),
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
    pub async fn repair(&self, op: String) -> Answer {
        let view = self.snapshot();
        if view.demo {
            let msg = match op.as_str() {
                "flush_dns" => "演示模式：已模拟刷新 DNS 缓存",
                "renew_dhcp" => "演示模式：已模拟续约 DHCP 地址",
                "disable_proxy" => "演示模式：已模拟关闭失效系统代理",
                "open_network_settings" => "演示模式：已模拟打开网络设置",
                _ => return Err("不支持的修复项".into()),
            };
            return Ok(json!({ "message": msg }));
        }
        let adapter_name = view.selected.as_ref().map(|a| a.name.clone());
        let res = time::timeout(
            Duration::from_secs(15),
            tokio::task::spawn_blocking(move || platform::repair(&op, adapter_name.as_deref())),
        )
        .await
        .map_err(|_| "修复操作超时，请稍后重试")?
        .map_err(|_| "修复任务中断")??;
        Ok(json!({ "message": res }))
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
            let source = view
                .selected
                .as_ref()
                .and_then(|a| a.ip)
                .ok_or("有线网卡没有可用地址")?;
            auth::fetch_gateway_usage(ip, source)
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
    speed_id: u64,
    speed_task: Option<JoinHandle<()>>,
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
        // Only attempt migration for known profiles in this installation, never in demo mode.
        #[cfg(unix)]
        let migration_warning = dir.as_deref().is_some_and(|dir| {
            let mut failed = Vault::new(dir).migrate_if_needed().is_err();
            for account in &config.accounts {
                failed |= Vault::for_account(dir, &account.id)
                    .migrate_if_needed()
                    .is_err();
            }
            failed
        });
        #[cfg(windows)]
        let migration_warning = false;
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
            wireless: platform::WirelessScene::none(),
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
            speed: crate::speed::Progress {
                stage: "idle",
                options: Default::default(),
                target: Default::default(),
                live: None,
                error: None,
                history: history.speed_history().unwrap_or_default(),
            },
            gateway_usage: None,
            billing: BillingView::default(),
            history_revision: 0,
            storage_warning: migration_warning,
            reminder_due: false,
        };
        let mut x = Self {
            config,
            history,
            speed_id: 0,
            speed_task: None,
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
        // The installer and the Windows Run key can change independently of settings.json.
        #[cfg(windows)]
        if !demo {
            match platform::startup_enabled() {
                Ok(enabled) => {
                    x.config.prefs.start_at_login = enabled;
                    x.view.preferences.start_at_login = enabled;
                }
                Err(_) => x.view.storage_warning = true,
            }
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
