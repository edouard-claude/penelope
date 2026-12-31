use super::*;

impl TelegramGateway {
    pub(super) async fn cmd_screen(
        self: &Arc<Self>,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        command: &str,
        _args: &str,
    ) -> anyhow::Result<()> {
        let reply_to = Some(message_id);
        let screen = command;
        return self
            .show_screen(chat_id, topic_id, reply_to, screen, &json!({}), None)
            .await;
    }

    /// `/skill`.
    pub(super) async fn cmd_skill(
        self: &Arc<Self>,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        _command: &str,
        args: &str,
    ) -> anyhow::Result<()> {
        let reply_to = Some(message_id);
        let parts: Vec<&str> = args.split_whitespace().collect();
        let (screen, screen_args) = match parts.as_slice() {
            [] => ("skills", json!({})),
            ["rollback", name] => (
                "confirm",
                json!({
                    "op": "skill.rollback", "params": {"name": name},
                    "question": format!("Revenir à la version précédente de `{name}` ?"),
                    "back": {"screen": "skills", "args": {}},
                }),
            ),
            [name, ..] => ("skill", json!({"name": name})),
        };
        return self
            .show_screen(chat_id, topic_id, reply_to, screen, &screen_args, None)
            .await;
    }
}
