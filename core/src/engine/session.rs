use super::*;

impl Machine {
    pub(super) fn state(&mut self, status: &str, msg: &str) {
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
    pub(super) fn release(&mut self) {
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
    pub(super) async fn stop(&mut self) {
        self.cancel_speed().await;
        self.generation += 1;
        self.view.generation = self.generation;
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
    pub(super) fn fail(&mut self, reason: Failure) {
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
    fn link_usable(&self, a: &Adapter) -> bool {
        a.ready()
            || (a.link_ready()
                && (self.binding.is_some()
                    || !self.config.prefs.adapter_id.is_empty()
                    || self.view.adapters.len() == 1))
    }
    pub(super) fn initial_binding(&self, fresh: bool) -> Result<Option<String>, Failure> {
        match self.view.selected.as_ref() {
            Some(a) if self.link_usable(a) => Ok(Some(a.id.clone())),
            _ if !fresh => {
                // A saved login can wait for USB Ethernet or DHCP. Auto selection
                // stays unbound until a single usable adapter can be chosen.
                let pinned = &self.config.prefs.adapter_id;
                Ok((!pinned.is_empty()).then(|| pinned.clone()))
            }
            Some(_) => Err(Failure::NetworkUnavailable),
            None => Err(Failure::AdapterMissing),
        }
    }
    fn wait_for_link(&mut self) {
        let message = match self.view.selected.as_ref() {
            None if self.binding.is_none() && self.view.adapters.len() > 1 => {
                "有多张网卡，等待唯一可用路由。也可取消连接后在设置中选择网卡"
            }
            None if self.binding.is_some() => "等待已绑定的有线网卡恢复",
            None => "等待系统识别有线网卡",
            Some(a) if !a.up => "等待接入网线",
            Some(_) => "等待有线网卡取得 IPv4 地址",
        };
        self.state("waiting", message);
    }
    pub(super) fn connect(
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
            let binding = self.initial_binding(fresh)?;
            if let Some(a) = self.view.selected.as_ref().filter(|a| self.link_usable(a)) {
                if platform::port_owner_on(a.ip, server_port)?.is_some() {
                    return Err(Failure::PortOccupied);
                }
                if !a.routed {
                    crate::log::warn(
                            "route",
                            "当前默认路由未指向所选有线网卡（可能开启了代理/TUN），继续尝试直连绑定网卡",
                        );
                }
            }
            let dir = self.dir.as_ref().ok_or(Failure::Storage)?;
            let login = if fresh {
                Login::new(user, pass.to_string())?
            } else {
                selected_login(&self.config, |id| Vault::for_account(dir, id).read())?
            };
            self.view.session_account_id = store::account_id(&login.user);
            self.view.temporary_account = fresh;
            self.view.session_hint = store::mask(&login.user);
            self.binding = binding;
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
        self.view.failure = None;
        self.adapter_ticks = 0;
        self.wanted = true;
        self.start_worker();
        Ok(())
    }
    pub(super) fn start_worker(&mut self) {
        if !self.wanted || self.suspended || self.worker.is_some() {
            return;
        }
        self.refresh();
        let Some(a) = self.view.selected.clone().filter(|ad| self.link_usable(ad)) else {
            self.wait_for_link();
            return;
        };
        self.binding.get_or_insert_with(|| a.id.clone());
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
    pub(super) async fn received(&mut self, generation: u64, signal: Signal) {
        // Network environment changes also belong on the login screen.
        if generation != self.generation
            || self.suspended
            || (!self.wanted && !matches!(&signal, Signal::Wireless(_)))
        {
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
            Signal::Wireless(scene) => {
                self.view.wireless = scene;
            }
            Signal::SpeedUpdate(id, stage, live) => {
                if self.speed_id == id && self.speed_task.is_some() {
                    self.view.speed.stage = stage;
                    self.view.speed.live = Some(live);
                }
            }
            Signal::SpeedDone(id, result) => self.finish_speed(id, result),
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
    pub(super) async fn step(&mut self) -> bool {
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
        if !self.view.demo && (self.step_count == 1 || self.step_count % 10 == 0) {
            let wired_up = self.view.selected.as_ref().is_some_and(|a| a.up);
            let gen = self.generation;
            let sender = self.signals.clone();
            tokio::task::spawn_blocking(move || {
                let scene = platform::detect_wireless_scene(wired_up);
                let _ = sender.send((gen, Signal::Wireless(scene)));
            });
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
                (Some(a), Some(b)) => a.id == b.id && a.ip == b.ip && self.link_usable(b),
                _ => false,
            };
            if self.worker.is_some() {
                if !still_bound {
                    self.cancel_speed().await;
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
                if !recovered {
                    self.wait_for_link();
                }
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
}
