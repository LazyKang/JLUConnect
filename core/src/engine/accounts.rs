use super::*;

impl Machine {
    // "Default" is the next login. A running session keeps its own immutable owner.
    pub(super) fn profile_id(&self) -> Option<&str> {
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
    pub(super) fn account_data(&self) -> AccountData {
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
    pub(super) fn save_account_data(&mut self, data: AccountData) -> Result<(), String> {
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
    pub(super) fn forget_accounts(&mut self, only: Option<&str>) -> Result<(), String> {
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
}
