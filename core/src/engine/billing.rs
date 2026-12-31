use super::*;

impl Machine {
    pub(super) fn update_billing(&mut self) {
        let data = self.account_data();
        self.view.billing_needs_review = self.config.unassigned.is_some()
            && data.billing == store::BillingProfile::default()
            && !self.view.temporary_account;
        self.view.preferences.reminder = data.reminder;
        let date = &self.view.preferences.reminder;
        self.view.reminder_due =
            !date.is_empty() && date.as_str() <= Local::now().date_naive().to_string().as_str();
        let current_mac = self.view.selected.as_ref().map(|a| a.mac).unwrap_or([0; 6]);
        // Gateway usage is refreshed every ten minutes. A missed refresh gets five minutes' grace.
        let usage = self.view.gateway_usage.as_ref();
        let expired =
            usage.is_some_and(|g| !(0..900).contains(&now().saturating_sub(g.fetched_at)));
        let gw_cents = usage
            .filter(|_| !expired)
            .and_then(|g| g.gateway_balance_cents);
        self.view.billing = store::estimate_billing(
            &data.billing,
            gw_cents,
            current_mac,
            Local::now().date_naive(),
        );
        self.view.billing.gateway_stale = expired;
        if let Some(g) = usage.filter(|_| gw_cents.is_some()) {
            self.view.billing.synced_at = g.fetched_at;
        }
    }
    pub(super) fn spawn_gateway_fetch(&mut self) {
        if self.view.demo {
            self.view.gateway_usage = Some(demo_usage());
            self.update_billing();
            return;
        }
        if self.view.status != "online" {
            return;
        }
        let (server_ip, _) = self.config.prefs.resolved_server();
        let Some(source) = self.view.selected.as_ref().and_then(|a| a.ip) else {
            return;
        };
        let gen = self.generation;
        let sender = self.signals.clone();
        tokio::spawn(async move {
            if let Some(usage) = auth::fetch_gateway_usage(server_ip, source).await {
                let _ = sender.send((gen, Signal::Gateway(usage)));
            }
        });
    }
}
