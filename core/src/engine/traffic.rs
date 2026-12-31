use super::*;

impl Machine {
    pub(super) fn sample(&mut self, at: i64) {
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
    pub(super) fn prune_samples(&mut self, at: i64) {
        self.view.samples.retain(|s| (at - 60..=at).contains(&s.at));
    }
}
