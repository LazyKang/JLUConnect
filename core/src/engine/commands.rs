use super::*;

impl Machine {
    // Keep manual and imported preferences on the same validation, rollback and retry path.
    fn apply_preferences(&mut self, p: Preferences) -> Result<(), String> {
        p.validate()?;
        let old = self.config.prefs.clone();
        if self.wanted && p.adapter_id != old.adapter_id {
            return Err("请先断开连接再切换网卡".into());
        }
        if self.wanted && (p.server_ip != old.server_ip || p.server_port != old.server_port) {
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
        Ok(())
    }

    fn require_billing_session(&self, session: &BillingSession) -> Result<(), String> {
        if self.view.status != "online"
            || !self.wanted
            || self.suspended
            || session.generation != self.generation
            || &self.view.billing_session() != session
        {
            return Err("连接或账号已变化，请在当前会话重新同步".into());
        }
        Ok(())
    }

    pub(super) async fn handle(&mut self, command: Command) -> Answer {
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
            Command::Save(p) => self.apply_preferences(p)?,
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
            Command::ExportCsv => {
                let csv = self.history.export_csv().map_err(|_| "导出流量 CSV 失败")?;
                let mut saved_path = String::new();
                if let Some(dir) = &self.dir {
                    let exports = dir.join("exports");
                    if std::fs::create_dir_all(&exports).is_ok() {
                        let name =
                            format!("jlu-history-{}.csv", Local::now().format("%Y%m%d-%H%M%S"));
                        let file = exports.join(name);
                        if std::fs::write(&file, csv.as_bytes()).is_ok() {
                            saved_path = file.to_string_lossy().into_owned();
                        }
                    }
                }
                return Ok(json!({ "csv": csv, "path": saved_path }));
            }
            Command::ExportConfig => {
                let mut prefs = self.config.prefs.clone();
                prefs.reminder.clear();
                let backup = store::ConfigBackup {
                    version: env!("CARGO_PKG_VERSION").to_string(),
                    exported_at: now(),
                    preferences: prefs,
                    reminder: self.account_data().reminder,
                };
                let text = serde_json::to_string_pretty(&backup).map_err(|_| "生成配置备份失败")?;
                let mut saved_path = String::new();
                if let Some(dir) = &self.dir {
                    let exports = dir.join("exports");
                    if std::fs::create_dir_all(&exports).is_ok() {
                        let name =
                            format!("jlu-config-{}.json", Local::now().format("%Y%m%d-%H%M%S"));
                        let file = exports.join(name);
                        if std::fs::write(&file, text.as_bytes()).is_ok() {
                            saved_path = file.to_string_lossy().into_owned();
                        }
                    }
                }
                return Ok(json!({ "json": text, "path": saved_path }));
            }
            Command::ImportConfig(raw) => {
                let backup: store::ConfigBackup = serde_json::from_str(raw.trim())
                    .map_err(|_| "配置备份格式无效，请粘贴吉连导出的 JSON 配置")?;
                let mut next_prefs = backup.preferences;
                next_prefs.reminder = backup.reminder.trim().to_string();
                next_prefs.validate()?;
                let old = self.config.prefs.clone();
                let mut notes = Vec::new();
                if self.wanted {
                    // Never disrupt an active session's adapter or auth server during config import.
                    if next_prefs.adapter_id != old.adapter_id {
                        notes.push("网卡未更改，请断开后重新导入");
                    }
                    if next_prefs.server_ip != old.server_ip
                        || next_prefs.server_port != old.server_port
                    {
                        notes.push("认证服务器未更改，请断开后重新导入");
                    }
                    next_prefs.adapter_id = old.adapter_id.clone();
                    next_prefs.server_ip = old.server_ip.clone();
                    next_prefs.server_port = old.server_port;
                } else if !next_prefs.adapter_id.is_empty()
                    && !self
                        .view
                        .adapters
                        .iter()
                        .any(|a| a.id == next_prefs.adapter_id)
                {
                    next_prefs.adapter_id = old.adapter_id.clone();
                    notes.push("找不到备份中的网卡，已保留当前选择，请在上方重新选择网卡");
                }
                if self.view.demo {
                    if next_prefs.start_at_login || next_prefs.auto_login || next_prefs.hotkey {
                        notes.push("演示模式不启用开机启动、自动登录或全局快捷键");
                    }
                    next_prefs.start_at_login = false;
                    next_prefs.auto_login = false;
                    next_prefs.hotkey = false;
                } else if next_prefs.auto_login && self.config.account_hint.is_empty() {
                    next_prefs.auto_login = false;
                    notes.push("尚未保存账号，未启用自动登录");
                }
                if !next_prefs.reminder.is_empty() && self.profile_id().is_none() {
                    notes.push("没有可保存提醒的账号，提醒仅临时生效");
                }
                self.apply_preferences(next_prefs)?;
                return Ok(json!({ "ok": true, "notes": notes }));
            }
            Command::StartSpeed(target) => self.start_speed(target)?,
            Command::CancelSpeed => self.cancel_speed().await,
            Command::Clear => {
                self.cancel_speed().await;
                self.history.clear().map_err(|_| "无法清空历史")?;
                self.baseline = None;
                self.view.month_bytes = 0;
                self.view.quota_due = false;
                self.view.speed = crate::speed::Progress {
                    stage: "idle",
                    ..Default::default()
                };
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
                session,
                balance_yuan,
                registered_mac,
                clear,
            } => {
                self.require_billing_session(&session)?;
                let mut c = self.account_data();
                if clear {
                    c.billing = Default::default();
                } else {
                    if let Some(y) = balance_yuan {
                        if !y.is_finite() || !(-1000.0..=100_000.0).contains(&y) {
                            return Err("请输入合理的余额金额（-1000 ～ 100000 元）".into());
                        }
                        c.billing.source = "manual".into();
                        c.billing.synced_at = now();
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
            Command::ImportPortalText {
                session,
                text,
                confirmed,
            } => {
                self.require_billing_session(&session)?;
                let (parsed, matched) = session.portal_preview(&text)?;
                if !matched && !confirmed && !self.view.demo {
                    return Err("无法核对营业厅账号，请确认导入内容".into());
                }
                let mut c = self.account_data();
                if let Some(cents) = parsed.balance_cents {
                    c.billing.source = "portal".into();
                    c.billing.synced_at = now();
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
                if !v {
                    self.cancel_speed().await;
                }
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
}
