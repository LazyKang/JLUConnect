use super::*;
use crate::speed::{self, Measurement};

impl Machine {
    pub(super) fn start_speed(&mut self, options: speed::Options) -> Result<(), String> {
        if self.view.status != "online" || !self.wanted {
            return Err("请先连接校园网".into());
        }
        if self.speed_task.is_some() {
            return Err("测速正在进行".into());
        }
        let adapter = self
            .view
            .selected
            .clone()
            .filter(|a| a.link_ready())
            .ok_or("当前网卡不可用")?;
        self.speed_id = self.speed_id.wrapping_add(1);
        let (test_id, gen, demo) = (self.speed_id, self.generation, self.view.demo);
        self.view.speed.stage = "preparing";
        self.view.speed.options = options;
        self.view.speed.target = options.target.unwrap_or_default();
        self.view.speed.live = Some(speed::Live::default());
        self.view.speed.error = None;
        let post = self.signals.clone();
        self.speed_task = Some(tokio::spawn(async move {
            let emit = |stage, live| {
                let _ = post.send((gen, Signal::SpeedUpdate(test_id, stage, live)));
            };
            let result = time::timeout(
                Duration::from_secs(48),
                speed::measure(adapter, options, demo, emit),
            )
            .await
            .unwrap_or(Err("测速超过时限，请稍后重试"));
            let _ = post.send((gen, Signal::SpeedDone(test_id, result)));
        }));
        Ok(())
    }
    pub(super) async fn cancel_speed(&mut self) {
        if let Some(task) = self.speed_task.take() {
            task.abort();
            // Wait for the phase and its JoinSet to drop before reporting cancellation.
            let _ = task.await;
            self.view.speed.stage = "cancelled";
            self.view.speed.live = None;
            self.view.speed.error = None;
        }
    }
    pub(super) fn finish_speed(&mut self, id: u64, result: Result<Measurement, &'static str>) {
        if id != self.speed_id || self.speed_task.take().is_none() {
            return;
        }
        let status = &mut self.view.speed;
        status.live = None;
        match result {
            Ok(entry) => {
                if self.history.save_speed(&entry).is_err() {
                    self.view.storage_warning = true;
                }
                status.target = entry.target;
                status.history.insert(0, entry);
                status.history.truncate(10);
                status.stage = "complete";
                self.view.history_revision += 1;
            }
            Err(msg) => {
                status.stage = "failed";
                status.error = Some(msg);
            }
        }
    }
}
