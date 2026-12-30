use super::*;

impl TelegramGateway {
    /// Écran `schedules`.
    pub(super) async fn screen_schedules(
        &self,
        _chat_id: i64,
        _topic_id: Option<i64>,
        name: &str,
        args: &Value,
    ) -> anyhow::Result<Screen> {
        let d = &self.daemon;
        let rpc = penelope_daemon::rpc::Rpc::new(d.clone());
        let here = back_of(name, args);
        let screen: Screen = {
            let v = rpc.call(m::SCHEDULE_LIST, json!({})).await?;
            let list = v.as_array().cloned().unwrap_or_default();
            let mut sc = Screen::new(schedules_text(&v));
            if !list.is_empty() {
                sc.text.push_str(
                    "\n⚡ déclenche maintenant, ⏸/▶️ suspend ou reprend, 📍 livre ici, \
                     🗑 supprime.",
                );
            }
            let page = page_of(args);
            for sched in list.iter().skip(page * PER_PAGE).take(PER_PAGE) {
                let id = sched["id"].as_str().unwrap_or("?");
                let label = format!(
                    "{} {}",
                    sched["kind"].as_str().unwrap_or("?"),
                    &id[id.len().saturating_sub(6)..]
                );
                let paused = sched["state"].as_str() == Some("paused");
                sc.rows.push(vec![
                    self.op(
                        &format!("⚡ {label}"),
                        "schedule.run",
                        json!({"id": id}),
                        here.clone(),
                    )
                    .await?,
                    if paused {
                        self.op("▶️", "schedule.resume", json!({"id": id}), here.clone())
                            .await?
                    } else {
                        self.op("⏸", "schedule.pause", json!({"id": id}), here.clone())
                            .await?
                    },
                    self.op("📍", "schedule.here", json!({"id": id}), here.clone())
                        .await?,
                    self.guarded(
                        "🗑",
                        "schedule.rm",
                        json!({"id": id}),
                        &format!("Supprimer le déclencheur `{id}` ?"),
                        here.clone(),
                    )
                    .await?,
                ]);
            }
            self.pager(&mut sc, name, args, list.len()).await?;
            sc
        };
        Ok(screen)
    }
}
