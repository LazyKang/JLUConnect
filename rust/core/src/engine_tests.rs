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
    let report = c.ask(Command::Diagnose).await.unwrap();
    let names: Vec<&str> = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["name"].as_str())
        .collect();
    for expected in [
        "IPv6 地址",
        "系统代理",
        "校内 DNS 解析",
        "校内服务可达",
        "互联网连通",
        "IPv6 连通性",
    ] {
        assert!(names.contains(&expected), "missing check {expected}");
    }
    assert_eq!(report["demo"], true);
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn export_diagnostics_redacts_addresses() {
    let c = Controller::start(true).unwrap();
    until(&c, "online").await;
    let out = c.ask(Command::ExportDiagnostics).await.unwrap();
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
        .ask(Command::ImportPortalText(
            "账户余额：40.00 元\n登记MAC地址：02-00-00-00-00-99".into(),
        ))
        .await
        .unwrap();
    assert_eq!(imported["balanceCents"], 4000);
    let snap = c.snapshot();
    assert_eq!(snap.billing.estimated_balance_cents, Some(4000));
    assert!(snap.billing.mac_mismatch);
    let diag = c.ask(Command::ExportDiagnostics).await.unwrap();
    let text = diag["text"].as_str().unwrap();
    assert!(text.contains("登记 MAC 核对"));
    assert!(!text.contains("02:00:00:00:00:99"));
    c.ask(Command::SaveBilling {
        balance_yuan: None,
        registered_mac: None,
        clear: true,
    })
    .await
    .unwrap();
    assert_eq!(c.snapshot().billing.estimated_balance_cents, None);
    c.ask(Command::Quit).await.unwrap();
}
#[tokio::test(start_paused = true)]
async fn route_flip_or_single_tick_loss_keeps_live_session() {
    let (tx, _) = mpsc::unbounded_channel();
    let mut m = Machine::new(true, tx).unwrap();
    m.wanted = true;
    m.binding = Some("example".into());
    m.view.status = "online".into();
    let (stop, _rx) = oneshot::channel();
    let task = tokio::spawn(async {
        time::sleep(Duration::from_secs(60)).await;
    });
    m.worker = Some(Worker { stop, task });

    let mut a = Adapter::sample();
    a.routed = false;
    assert!(a.link_ready());
    m.view.selected = Some(a.clone());
    // Route flip alone must not increment loss_ticks or stop worker.
    assert!(m.step().await);
    assert!(m.worker.is_some());
    assert_eq!(m.loss_ticks, 0);

    // One tick of loss_ticks increments to 1 but must keep worker alive.
    m.loss_ticks = 1;
    assert!(m.worker.is_some());
    m.stop().await;
}
