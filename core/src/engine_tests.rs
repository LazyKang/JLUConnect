use super::*;

#[test]
fn retry_limited_and_reason_aware() {
    for (n, t) in [3, 5, 10, 20, 30, 60].into_iter().enumerate() {
        assert_eq!(backoff(Failure::NetworkTimeout, n, true), Some(t))
    }
    assert_eq!(backoff(Failure::HeartbeatTimeout, 6, true), None);
    for failure in [
        Failure::KickedByOtherDevice,
        Failure::Arrears,
        Failure::WrongPassword,
        Failure::MacMismatch,
        Failure::PortOccupied,
    ] {
        assert_eq!(backoff(failure, 0, true), None);
    }
}
async fn until(c: &Controller, status: &str) {
    let mut stream = c.follow();
    time::timeout(
        Duration::from_secs(5),
        stream.wait_for(|s| s.status == status),
    )
    .await
    .unwrap()
    .unwrap();
}
#[tokio::test(start_paused = true)]
async fn ui_lifetime_does_not_own_session_and_manual_stop_sticks() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let start = c.snapshot().connected_at;
    let ui = c.follow();
    drop(ui);
    time::advance(Duration::from_secs(4)).await;
    assert_eq!(c.snapshot().connected_at, start);
    c.ask(Command::Disconnect).await.unwrap();
    c.ask(Command::Suspend).await.unwrap();
    c.ask(Command::Resume).await.unwrap();
    time::advance(Duration::from_secs(10)).await;
    assert_eq!(c.snapshot().status, "offline");
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn upgrade_exit_preserves_login_intent() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let mut m = Machine::new(true, tx).unwrap();
    m.config.account_hint = "saved".into();
    m.config.prefs.auto_login = true;
    m.handle(Command::login()).await.unwrap();
    m.handle(Command::Quit).await.unwrap();
    assert!(m.worker.is_none());
    assert!(m.config.startup());

    m.handle(Command::Disconnect).await.unwrap();
    m.handle(Command::Quit).await.unwrap();
    assert!(!m.config.startup());

    m.handle(Command::login()).await.unwrap();
    m.handle(Command::Simulate(Failure::KickedByOtherDevice))
        .await
        .unwrap();
    m.handle(Command::Quit).await.unwrap();
    assert!(m.config.paused);
    assert!(!m.config.startup());
}
#[tokio::test(start_paused = true)]
async fn wake_retries_and_kick() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    c.ask(Command::Suspend).await.unwrap();
    assert_eq!(c.snapshot().status, "suspended");
    c.ask(Command::Resume).await.unwrap();
    until(&c, "online").await;
    c.ask(Command::Simulate(Failure::NetworkTimeout))
        .await
        .unwrap();
    assert_eq!(c.snapshot().status, "retrying");
    until(&c, "online").await;
    c.ask(Command::Simulate(Failure::KickedByOtherDevice))
        .await
        .unwrap();
    assert_eq!(c.snapshot().status, "paused");
    c.ask(Command::Suspend).await.unwrap();
    c.ask(Command::Resume).await.unwrap();
    time::advance(Duration::from_secs(120)).await;
    assert_eq!(c.snapshot().status, "paused");
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn stopped_worker_messages_cannot_resurrect_session() {
    let (tx, _) = mpsc::unbounded_channel();
    let mut m = Machine::new(true, tx).unwrap();
    m.wanted = true;
    m.generation = 4;
    m.received(3, Signal::Online).await;
    assert_eq!(m.view.status, "offline");
}

#[tokio::test(start_paused = true)]
async fn disabling_retry_stops_countdown() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    c.ask(Command::Simulate(Failure::HeartbeatTimeout))
        .await
        .unwrap();
    let mut p = c.snapshot().preferences;
    p.retry = false;
    c.ask(Command::Save(p)).await.unwrap();
    time::advance(Duration::from_secs(80)).await;
    assert_eq!(c.snapshot().status, "offline");
    assert!(c.snapshot().retry_at.is_none());
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn demo_never_persists_accounts_or_changes_startup() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let mut p = c.snapshot().preferences;
    p.start_at_login = true;
    assert!(c.ask(Command::Save(p)).await.is_err());
    c.ask(Command::Disconnect).await.unwrap();
    c.ask(Command::Connect {
        user: "unique-example".into(),
        pass: Zeroizing::new("demo-only".into()),
        remember: true,
    })
    .await
    .unwrap();
    until(&c, "online").await;
    let text = serde_json::to_string(&c.snapshot()).unwrap();
    assert!(!text.contains("unique-example") && !text.contains("demo-only"));
    assert!(c.snapshot().account_hint.is_empty());
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn disable_hotkey_preserves_other_preferences() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let mut p = c.snapshot().preferences;
    p.theme = "dark".into();
    p.compact = true;
    c.ask(Command::Save(p)).await.unwrap();
    c.ask(Command::DisableHotkey).await.unwrap();
    let after = c.snapshot().preferences;
    assert!(!after.hotkey);
    assert_eq!(after.theme, "dark");
    assert!(after.compact);
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn demo_diagnose_includes_extended_checks() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let report = c.diagnose(false).await.unwrap();
    let names: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    for expected in [
        "IPv6 地址",
        "系统代理",
        "认证流量路由",
        "外网流量路由",
        "校内 DNS 解析",
        "校内服务可达",
        "互联网连通",
        "IPv6 连通性",
    ] {
        assert!(names.contains(&expected), "missing check {expected}");
    }
    assert_eq!(report["demo"], true);
    assert_eq!(report["connectivity"]["publicRoute"], "wired");
    assert_eq!(report["connectivity"]["internet"], "ok");
    assert!(report.get("proxyServer").is_none());
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn export_diagnostics_redacts_addresses() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let out = c.diagnose(true).await.unwrap();
    let text = out["text"].as_str().unwrap();
    assert!(text.contains("脱敏排障报告"));
    assert!(text.contains("IPv6 连通性"));
    assert!(!text.contains("192.0.2.8"));
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn server_change_blocked_while_connected_and_quota_due_updates() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let mut p = c.snapshot().preferences;
    p.server_ip = "10.100.61.9".into();
    assert!(c.ask(Command::Save(p)).await.is_err());

    let mut p2 = c.snapshot().preferences;
    p2.quota_gb = 1;
    c.ask(Command::Save(p2)).await.unwrap();
    assert!(!c.snapshot().quota_due);
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn demo_billing_import_and_gateway_usage_work() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    assert!(c.snapshot().gateway_usage.is_some());
    let imported = c
        .ask(Command::ImportPortalText {
            confirmed: false,
            session: c.snapshot().billing_session(),
            text: "账户余额：40.00 元\n登记MAC地址：02-00-00-00-00-99".into(),
        })
        .await
        .unwrap();
    assert_eq!(imported["balanceCents"], 4000);
    let snap = c.snapshot();
    assert_eq!(snap.billing.estimated_balance_cents, Some(4000));
    assert!(snap.billing.mac_mismatch);
    assert_eq!(snap.billing.source, "portal");
    c.ask(Command::SaveBilling {
        session: c.snapshot().billing_session(),
        balance_yuan: None,
        registered_mac: Some("02:00:00:00:00:98".into()),
        clear: false,
    })
    .await
    .unwrap();
    assert_eq!(c.snapshot().billing.source, "portal");
    assert_eq!(c.snapshot().billing.synced_at, snap.billing.synced_at);
    assert!(snap.billing.synced_at > 0);
    let diag = c.diagnose(true).await.unwrap();
    let text = diag["text"].as_str().unwrap();
    assert!(text.contains("登记 MAC 核对"));
    assert!(!text.contains("02:00:00:00:00:99"));
    c.ask(Command::SaveBilling {
        session: c.snapshot().billing_session(),
        balance_yuan: None,
        registered_mac: None,
        clear: true,
    })
    .await
    .unwrap();
    assert_eq!(c.snapshot().billing.estimated_balance_cents, None);
    c.ask(Command::Quit).await.unwrap();
}
fn fake_accounts() -> Config {
    let mut c = Config::default();
    for name in ["alpha", "bravo"] {
        c.accounts.push(SavedAccount {
            id: store::account_id(name),
            hint: store::mask(name),
            label: String::new(),
        });
    }
    c.sync_hint();
    c
}
fn mock_machine() -> Machine {
    let (tx, _) = mpsc::unbounded_channel();
    Machine::new(true, tx).unwrap()
}

#[test]
fn selected_credential_never_falls_back_or_accepts_another_user() {
    let mut c = fake_accounts();
    let a = c.active_account_id.clone();
    assert!(matches!(
        selected_login(&c, |id| {
            assert_eq!(id, a);
            Err(Failure::CredentialStore)
        }),
        Err(Failure::CredentialStore)
    ));
    assert!(matches!(
        selected_login(&c, |_| Login::new("bravo".into(), "test".into())),
        Err(Failure::MissingCredential)
    ));
    assert!(selected_login(&c, |_| Login::new("alpha".into(), "test".into())).is_ok());
    c.active_account_id = "unavailable".into();
    assert!(selected_login(&c, |_| panic!("must not read any other slot")).is_err());
}

#[test]
fn migrate_single_legacy_profile_once_and_never_guess_multi_user_owner() {
    for multiple in [false, true] {
        let mut c = fake_accounts();
        if !multiple {
            c.accounts.truncate(1);
        }
        let mut old = serde_json::to_value(&c).unwrap();
        old["prefs"]["reminder"] = json!("2027-01-10");
        old["billing"] = json!({"syncedBalanceCents": 4000});
        let mut config: Config = serde_json::from_value(old).unwrap();
        assert!(config.migrate_account_data());
        if multiple {
            assert!(config.account_data.is_empty());
            assert_eq!(
                config
                    .unassigned
                    .as_ref()
                    .unwrap()
                    .billing
                    .synced_balance_cents,
                Some(4000)
            );
            config.accounts.truncate(1);
        } else {
            let data = &config.account_data[&config.active_account_id];
            assert_eq!(data.billing.synced_balance_cents, Some(4000));
            assert_eq!(data.reminder, "2027-01-10");
        }
        let mut roundtrip: Config =
            serde_json::from_str(&serde_json::to_string(&config).unwrap()).unwrap();
        assert!(!roundtrip.migrate_account_data());
        assert_eq!(roundtrip.account_data.len(), usize::from(!multiple));
    }
}

#[test]
fn failed_deletions_keep_their_profile_for_retry() {
    let mut c = fake_accounts();
    c.prefs.auto_login = true;
    let a = c.active_account_id.clone();
    let b = c.accounts[1].id.clone();
    for id in [&a, &b] {
        c.account_data.insert(id.clone(), AccountData::default());
    }
    assert_eq!(
        c.remove_accounts(None, |id| if id == b {
            Err(Failure::CredentialStore)
        } else {
            Ok(())
        }),
        1
    );
    assert_eq!(c.active_account_id, b);
    assert!(!c.prefs.auto_login);
    assert!(!c.account_data.contains_key(&a));
    assert!(c.account_data.contains_key(&b));
    assert_eq!(c.remove_accounts(Some(&b), |_| Ok(())), 0);
    assert!(c.accounts.is_empty() && c.account_hint.is_empty() && c.account_data.is_empty());
}

#[tokio::test(start_paused = true)]
async fn account_switch_isolates_billing_mac_reminders_and_gateway() {
    let mut m = mock_machine();
    // Use the account management commands without a real data directory or a credential vault.
    m.view.demo = false;
    m.commit(fake_accounts()).unwrap();
    let a = m.config.active_account_id.clone();
    let b = m.config.accounts[1].id.clone();
    m.view.session_account_id = a.clone();
    m.wanted = true;
    m.state("online", "mock");
    m.handle(Command::ImportPortalText {
        confirmed: true,
        session: m.view.billing_session(),
        text: "账户余额：40.00 元\n登记MAC地址：02-00-00-00-00-99".into(),
    })
    .await
    .unwrap();
    let mut data = m.account_data();
    data.reminder = "2027-01-10".into();
    m.save_account_data(data).unwrap();
    m.view.gateway_usage = Some(demo_usage());
    m.handle(Command::SelectAccount {
        id: b.clone(),
        label: None,
    })
    .await
    .unwrap();
    assert_eq!(m.view.billing.estimated_balance_cents, Some(4000));
    assert!(m.handle(Command::ForgetAccount(a.clone())).await.is_err());
    let old = m.generation;
    m.handle(Command::Disconnect).await.unwrap();
    assert_eq!(m.view.active_account_id, b);
    assert!(m.view.billing.estimated_balance_cents.is_none());
    assert!(m.view.billing.registered_mac.is_empty() && m.view.preferences.reminder.is_empty());
    assert!(m.view.gateway_usage.is_none());
    m.wanted = true;
    m.view.session_account_id = b;
    m.state("online", "mock");
    assert!(m
        .handle(Command::ApplyGateway {
            generation: old,
            usage: demo_usage()
        })
        .await
        .is_err());
    m.received(old, Signal::Gateway(demo_usage())).await;
    assert!(m.view.gateway_usage.is_none());
    m.handle(Command::Disconnect).await.unwrap();
    m.handle(Command::SelectAccount { id: a, label: None })
        .await
        .unwrap();
    assert_eq!(m.view.billing.estimated_balance_cents, Some(4000));
    assert_eq!(m.view.preferences.reminder, "2027-01-10");
}

#[tokio::test(start_paused = true)]
async fn temporary_account_does_not_change_default_account_billing() {
    let mut m = mock_machine();
    m.view.demo = false;
    m.commit(fake_accounts()).unwrap();
    m.view.temporary_account = true;
    m.view.session_account_id = store::account_id("visitor");
    m.wanted = true;
    m.state("online", "mock");
    m.handle(Command::SaveBilling {
        session: m.view.billing_session(),
        balance_yuan: Some(7.),
        registered_mac: None,
        clear: false,
    })
    .await
    .unwrap();
    assert_eq!(m.view.billing.estimated_balance_cents, Some(700));
    assert!(m.config.account_data.is_empty());
    m.handle(Command::Disconnect).await.unwrap();
    assert!(m.view.billing.estimated_balance_cents.is_none());
    assert_eq!(m.temporary_data, AccountData::default());
}

fn simulated_worker(retry: bool) -> Machine {
    let mut m = mock_machine();
    m.wanted = true;
    m.config.prefs.retry = retry;
    m.binding = Some("example".into());
    m.view.status = "online".into();
    let (stop, rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let _ = rx.await;
    });
    m.worker = Some(Worker {
        stop,
        task,
        adapter: "example".into(),
        ip: Some("192.0.2.9".parse().unwrap()),
    });
    m.view.selected.as_mut().unwrap().ip = m.worker.as_ref().unwrap().ip;
    m
}

#[tokio::test(start_paused = true)]
async fn stable_ip_change_releases_once_then_recovers() {
    let mut m = simulated_worker(true);
    m.step().await;
    assert!(m.worker.is_some() && m.loss_ticks == 1);
    m.step().await;
    assert!(m.worker.is_none());
    assert_eq!(m.view.status, "waiting");
    assert_eq!(m.history.report().unwrap().week_drops, 1);
    m.step().await;
    m.step().await;
    assert_eq!(m.worker.as_ref().unwrap().ip, Adapter::sample().ip);
    m.stop().await;
}

#[tokio::test(start_paused = true)]
async fn route_change_and_one_lost_poll_keep_live_socket() {
    let mut m = simulated_worker(true);
    m.worker.as_mut().unwrap().ip = Adapter::sample().ip;
    m.view.selected.as_mut().unwrap().routed = false;
    m.loss_ticks = 1;
    m.step().await;
    assert_eq!(m.loss_ticks, 0);
    assert!(m.worker.is_some());
    assert_eq!(m.history.report().unwrap().week_drops, 0);
    m.stop().await;
}

#[tokio::test(start_paused = true)]
async fn one_drop_with_retry_off_and_zero_for_login_errors() {
    let mut m = simulated_worker(false);
    m.step().await;
    m.step().await;
    assert_eq!(m.view.status, "paused");
    assert_eq!(m.history.report().unwrap().week_drops, 1);
    let mut first = mock_machine();
    first.wanted = true;
    first.view.status = "connecting".into();
    first.fail(Failure::WrongPassword);
    assert_eq!(first.history.report().unwrap().week_drops, 0);
}

#[test]
fn graph_discards_old_data_after_window_closes() {
    let mut m = mock_machine();
    m.view.samples.clear();
    for sec in (0..=300).step_by(5) {
        m.sample(sec);
    }
    assert_eq!(m.view.samples.len(), 13);
    assert_eq!(m.view.samples.front().unwrap().at, 240);
    m.prune_samples(361);
    assert!(m.view.samples.is_empty());
}

#[tokio::test(start_paused = true)]
async fn old_gateway_data_falls_back_to_local_estimate() {
    let mut m = mock_machine();
    m.wanted = true;
    m.state("online", "mock");
    m.handle(Command::SaveBilling {
        session: m.view.billing_session(),
        balance_yuan: Some(23.5),
        registered_mac: None,
        clear: false,
    })
    .await
    .unwrap();
    let local = m.view.billing.synced_at;
    m.view.gateway_usage = Some(GatewayUsage {
        gateway_balance_cents: Some(1200),
        ..demo_usage()
    });
    m.update_billing();
    assert_eq!(m.view.billing.source, "gateway");
    assert_eq!(m.view.billing.estimated_balance_cents, Some(1200));
    m.view.gateway_usage.as_mut().unwrap().fetched_at -= 900;
    m.update_billing();
    assert!(m.view.billing.gateway_stale);
    assert_eq!(m.view.billing.source, "manual");
    assert_eq!(m.view.billing.synced_at, local);
    assert_eq!(m.view.billing.estimated_balance_cents, Some(2350));
}

#[tokio::test(start_paused = true)]
async fn speed_cancels_on_window_close_and_clear_discards_results() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    c.ask(Command::StartSpeed(crate::speed::Target::Cernet.into()))
        .await
        .unwrap();
    assert!(c
        .ask(Command::StartSpeed(crate::speed::Target::Cernet.into()))
        .await
        .is_err());
    c.ask(Command::UiVisible(false)).await.unwrap();
    assert_eq!(c.snapshot().speed.stage, "cancelled");
    assert!(c.snapshot().speed.live.is_none());
    c.ask(Command::UiVisible(true)).await.unwrap();
    c.ask(Command::StartSpeed(crate::speed::Target::Cernet.into()))
        .await
        .unwrap();
    let mut rx = c.follow();
    time::timeout(
        Duration::from_secs(5),
        rx.wait_for(|s| {
            s.speed.stage == "download"
                && s.speed.live.as_ref().is_some_and(|l| l.download.is_some())
        }),
    )
    .await
    .unwrap()
    .unwrap();
    time::timeout(
        Duration::from_secs(5),
        rx.wait_for(|s| s.speed.stage == "complete"),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(c.snapshot().speed.history.len(), 1);
    assert_eq!(
        c.snapshot().speed.history[0].target,
        crate::speed::Target::Cernet
    );
    assert!(c.snapshot().speed.live.is_none());
    c.ask(Command::StartSpeed(crate::speed::Target::Cloudflare.into()))
        .await
        .unwrap();
    c.ask(Command::Clear).await.unwrap();
    time::sleep(Duration::from_secs(3)).await;
    assert!(c.snapshot().speed.history.is_empty());
    assert_eq!(c.snapshot().speed.stage, "idle");
    c.ask(Command::StartSpeed(crate::speed::Target::Campus.into()))
        .await
        .unwrap();
    c.ask(Command::Disconnect).await.unwrap();
    assert_eq!(c.snapshot().speed.stage, "cancelled");
    assert!(c
        .ask(Command::StartSpeed(crate::speed::Target::Campus.into()))
        .await
        .is_err());
    c.ask(Command::Quit).await.unwrap();
}

#[tokio::test]
async fn export_csv_config_backup_and_demo_repair_work() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let csv = c.ask(Command::ExportCsv).await.unwrap();
    assert!(csv["csv"].as_str().unwrap().contains("日期,下载(MB)"));
    let exported = c.ask(Command::ExportConfig).await.unwrap();
    let json_text = exported["json"].as_str().unwrap().to_string();
    assert!(!json_text.contains("password"));
    assert!(!json_text.contains("accounts"));
    c.ask(Command::ImportConfig(json_text)).await.unwrap();
    let rep = c.repair("flush_dns".into()).await.unwrap();
    assert!(rep["message"].as_str().unwrap().contains("DNS"));
    c.ask(Command::Quit).await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn offline_should_receive_detected_wifi() {
    let mut m = mock_machine();
    m.view.demo = false;
    assert!(!m.wanted);
    assert_eq!(m.view.status, "offline");
    m.received(
        m.generation,
        Signal::Wireless(platform::WirelessScene::classify("JLU.WIFI", false)),
    )
    .await;
    assert_eq!(
        m.view.wireless.kind, "jlu_wifi",
        "Wi-Fi result should reach the login page"
    );
    m.received(
        m.generation + 1,
        Signal::Wireless(platform::WirelessScene::none()),
    )
    .await;
    assert_eq!(m.view.wireless.kind, "jlu_wifi");
    m.received(m.generation, Signal::Online).await;
    assert_eq!(m.view.status, "offline");
    m.suspended = true;
    m.received(
        m.generation,
        Signal::Wireless(platform::WirelessScene::none()),
    )
    .await;
    assert_eq!(m.view.wireless.kind, "jlu_wifi");
}

#[tokio::test(start_paused = true)]
async fn portal_result_must_not_apply_to_later_account() {
    let mut m = mock_machine();
    m.view.demo = false;
    m.commit(fake_accounts()).unwrap();
    let a = m.config.active_account_id.clone();
    let b = m.config.accounts[1].id.clone();
    assert_ne!(a, b);
    m.view.session_account_id = a;
    m.wanted = true;
    m.state("online", "mock A");
    // A returns a delayed portal response after switching to B.
    let pending = Command::ImportPortalText {
        confirmed: true,
        session: m.view.billing_session(),
        text: "账户余额：42.50 元\n登记MAC地址：02-00-00-00-00-99".into(),
    };
    m.handle(Command::SelectAccount {
        id: b.clone(),
        label: None,
    })
    .await
    .unwrap();
    m.handle(Command::Disconnect).await.unwrap();
    m.view.session_account_id = b.clone();
    m.wanted = true;
    m.state("online", "mock B");
    assert!(m.account_data().billing.synced_balance_cents.is_none());
    assert!(m.handle(pending).await.is_err());
    assert!(m.account_data().billing.registered_mac.is_empty());
    assert_eq!(
        m.config
            .account_data
            .get(&b)
            .and_then(|p| p.billing.synced_balance_cents),
        None,
        "new profile must remain unchanged"
    );
}

#[tokio::test(start_paused = true)]
async fn config_import_disabling_retry_should_stop_countdown() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let raw = c.ask(Command::ExportConfig).await.unwrap();
    let mut backup: store::ConfigBackup =
        serde_json::from_str(raw["json"].as_str().unwrap()).unwrap();
    backup.preferences.retry = false;
    c.ask(Command::Simulate(Failure::HeartbeatTimeout))
        .await
        .unwrap();
    assert_eq!(c.snapshot().status, "retrying");
    c.ask(Command::ImportConfig(
        serde_json::to_string(&backup).unwrap(),
    ))
    .await
    .unwrap();
    assert!(!c.snapshot().preferences.retry);
    time::sleep(Duration::from_secs(12)).await;
    let s = c.snapshot();
    c.ask(Command::Quit).await.unwrap();
    assert_eq!(
        s.status, "offline",
        "stored retry=false should work like the switch"
    );
}

#[tokio::test(start_paused = true)]
async fn reconnect_and_account_change_invalidate_billing_imports() {
    let mut m = mock_machine();
    m.view.demo = false;
    m.commit(fake_accounts()).unwrap();
    m.view.session_account_id = m.config.active_account_id.clone();
    m.wanted = true;
    m.state("online", "mock");
    let before = m.view.billing_session();
    let import = |session| Command::ImportPortalText {
        confirmed: true,
        session,
        text: "账户余额：42.50 元".into(),
    };
    m.view.session_account_id = m.config.accounts[1].id.clone();
    assert!(m.handle(import(before.clone())).await.is_err());
    m.view.session_account_id = m.config.active_account_id.clone();
    m.handle(Command::Disconnect).await.unwrap();
    assert!(m.handle(import(before.clone())).await.is_err());
    m.wanted = true;
    m.view.session_account_id = m.config.active_account_id.clone();
    m.state("online", "same account");
    assert!(m.handle(import(before)).await.is_err());
    assert!(m.account_data().billing.synced_balance_cents.is_none());
    m.handle(import(m.view.billing_session())).await.unwrap();
    assert_eq!(m.account_data().billing.synced_balance_cents, Some(4250));
}

#[tokio::test(start_paused = true)]
async fn import_reports_skips_and_restores_network_offline() {
    let mut m = mock_machine();
    m.wanted = true;
    m.state("online", "demo");
    let exported = m.handle(Command::ExportConfig).await.unwrap();
    let mut incoming: store::ConfigBackup =
        serde_json::from_str(exported["json"].as_str().unwrap()).unwrap();
    incoming.preferences.server_ip = "192.0.2.7".into();
    incoming.preferences.server_port = 62440;
    incoming.preferences.adapter_id = "absent".into();
    incoming.preferences.theme = "dark".into();
    let result = m
        .handle(Command::ImportConfig(
            serde_json::to_string(&incoming).unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(m.config.prefs.theme, "dark");
    assert_eq!(m.config.prefs.server_ip, "");
    assert_eq!(m.config.prefs.server_port, 61440);
    assert_eq!(m.config.prefs.adapter_id, "");
    assert!(result["notes"].to_string().contains("网卡未更改"));
    assert!(result["notes"].to_string().contains("认证服务器未更改"));
    m.handle(Command::Disconnect).await.unwrap();
    let result = m
        .handle(Command::ImportConfig(
            serde_json::to_string(&incoming).unwrap(),
        ))
        .await
        .unwrap();
    assert!(result["notes"].to_string().contains("找不到备份中的网卡"));
    assert_eq!(m.config.prefs.server_ip, "192.0.2.7");
    assert_eq!(m.config.prefs.server_port, 62440);
    incoming.preferences.adapter_id = Adapter::sample().id;
    m.handle(Command::ImportConfig(
        serde_json::to_string(&incoming).unwrap(),
    ))
    .await
    .unwrap();
    assert_eq!(m.config.prefs.adapter_id, Adapter::sample().id);
}
#[tokio::test(start_paused = true)]
async fn saved_login_waits_for_dhcp_then_binds_stable_adapter() {
    let mut m = mock_machine();
    m.config = fake_accounts();
    m.config.prefs.auto_login = true;
    assert!(m.config.startup());
    assert!(m.binding.is_none() && !m.wanted && m.config.prefs.retry);
    m.view.selected.as_mut().unwrap().ip = None;
    assert!(m.initial_binding(true).is_err());
    m.binding = m.initial_binding(false).unwrap();
    assert!(m.binding.is_none());
    m.wanted = true;
    m.state("waiting", "DHCP");
    for _ in 0..3 {
        m.step().await;
    }
    assert_eq!(m.view.status, "connecting");
    assert_eq!(m.binding, Some(Adapter::sample().id));
    assert!(m.config.startup());
    m.handle(Command::Disconnect).await.unwrap();
    for _ in 0..4 {
        m.step().await;
    }
    assert!(!m.config.startup() && !m.wanted && m.worker.is_none());
}

#[test]
fn saved_login_does_not_guess_between_adapters_or_lose_pin() {
    let mut m = mock_machine();
    let mut other = Adapter::sample();
    other.id = "second".into();
    m.view.adapters.push(other);
    m.view.selected = platform::select(&m.view.adapters, "");
    assert!(m.view.selected.is_none());
    assert_eq!(m.initial_binding(false).unwrap(), None);
    m.config.prefs.adapter_id = "absent".into();
    assert_eq!(m.initial_binding(false).unwrap().as_deref(), Some("absent"));
}
#[tokio::test(start_paused = true)]
async fn clear_immediately_resets_quota_but_keeps_runtime() {
    let mut m = mock_machine();
    m.config.prefs.quota_gb = 1;
    m.history.traffic(1_073_741_824, 0).unwrap();
    m.refresh();
    assert!(m.view.quota_due);
    let runtime = (m.view.rx, m.view.tx);
    m.handle(Command::Clear).await.unwrap();
    assert_eq!(m.view.month_bytes, 0);
    assert!(!m.view.quota_due);
    assert_eq!((m.view.rx, m.view.tx), runtime);
    assert_eq!(m.history.month_total(), 0);
}
#[tokio::test(start_paused = true)]
async fn portal_checks_owner_and_writes_only_recognized_fields() {
    let mut m = mock_machine();
    m.view.demo = false;
    m.commit(fake_accounts()).unwrap();
    m.view.session_account_id = m.config.active_account_id.clone();
    m.wanted = true;
    m.state("online", "fake");
    let session = m.view.billing_session();
    let import = |text: &str, confirmed| Command::ImportPortalText {
        session: session.clone(),
        text: text.into(),
        confirmed,
    };
    for wrong in [
        "用户账号：bravo",
        "用户名 | bravo",
        "账号: alpha | 上网帐号: bravo",
    ] {
        assert!(m
            .handle(import(&format!("{wrong}\n账户余额：68.00元"), true))
            .await
            .is_err());
    }
    for unknown in ["用户账号：a***a", "账号状态：正常", ""] {
        assert!(m
            .handle(import(&format!("{unknown}\n余额 68元"), false))
            .await
            .is_err());
    }
    assert_eq!(m.account_data().billing.synced_balance_cents, None);
    let reply = m
        .handle(import(
            "用户账号：\nALPHA@jlu.edu.cn\n剩余金额 | ￥38.50元",
            false,
        ))
        .await
        .unwrap();
    assert_eq!(reply["balanceCents"], 3850);
    assert!(reply["registeredMac"].is_null());
    let reply = m
        .handle(import("账户余额： | 登记 MAC：\n020000000002", true))
        .await
        .unwrap();
    assert_eq!(reply["registeredMac"], "02:00:00:00:00:02");
    assert!(reply["balanceCents"].is_null());
    assert_eq!(m.account_data().billing.synced_balance_cents, Some(3850));
}
