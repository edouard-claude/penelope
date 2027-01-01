//! Commandes `/…` du propriétaire.

use super::*;

mod catalog;
mod memory;
mod models;
mod ops;
mod project;
mod session;

impl TelegramGateway {
    /// A group identity may navigate the menus, but must never start or
    /// revoke an account login, or expose a device code to the group.
    pub(super) async fn message_command(
        self: &Arc<Self>,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        command: &str,
        args: &str,
        anonymous: bool,
    ) -> anyhow::Result<()> {
        if anonymous && command == "model" && args.split_whitespace().next() == Some("auth") {
            return self
                .reply(
                    chat_id,
                    topic_id,
                    Some(message_id),
                    "Envoie /model auth en privé depuis le compte propriétaire.",
                )
                .await;
        }
        Box::pin(self.command(chat_id, topic_id, message_id, command, args)).await
    }

    /// Aiguillage des commandes `/…` : un bras, une fonction de même signature, rangée
    /// par famille dans commands/*.rs (lot G). Les fonctions reçoivent `args` rogné.
    pub(super) async fn command(
        self: &Arc<Self>,
        chat_id: i64,
        topic_id: Option<i64>,
        message_id: i64,
        command: &str,
        args: &str,
    ) -> anyhow::Result<()> {
        let args = args.trim();
        match command {
            "start" | "help" => {
                self.cmd_start(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "new" => {
                self.cmd_new(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "title" => {
                self.cmd_title(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "sessions" => {
                self.cmd_sessions(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "compact" => {
                self.cmd_compact(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "fork" => {
                self.cmd_fork(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "rewind" if args.is_empty() => {
                self.cmd_rewind_screen(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "rewind" => {
                self.cmd_rewind(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "export" => {
                self.cmd_export(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "upgrade" => {
                self.cmd_upgrade(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "stop" => {
                self.cmd_stop(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "switch" => {
                self.cmd_switch(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "close" => {
                self.cmd_close(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "purge" => {
                self.cmd_purge(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "model" => {
                self.cmd_model(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "home" | "foyer" => {
                self.cmd_home(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "models" => {
                self.cmd_models(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "projet" => {
                self.cmd_projet(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "mode" => {
                self.cmd_mode(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "mission" => {
                self.cmd_mission(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "schedules" => {
                self.cmd_schedules(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "mcp" => {
                self.cmd_mcp(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "budget" => {
                self.cmd_budget(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "usage" => {
                self.cmd_usage(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "audit" => {
                self.cmd_audit(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "accueil" => {
                self.cmd_accueil(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "dream" => {
                self.cmd_dream(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "appris" => {
                self.cmd_appris(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "pratique" => {
                self.cmd_pratique(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "retiens" => {
                self.cmd_retiens(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "oublie" => {
                self.cmd_oublie(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "forget" => {
                self.cmd_forget(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "secrets" => self.cmd_secrets(chat_id, topic_id, message_id, args).await,
            "secret" => {
                self.cmd_secret(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "approvals" => {
                self.cmd_approvals(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "recall" => {
                self.cmd_recall(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "skills" | "intentions" | "policies" | "status" | "doctor" | "config" | "context" => {
                self.cmd_screen(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "skill" => {
                self.cmd_skill(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "logs" => {
                self.cmd_logs(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "restart" => {
                self.cmd_restart(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "note" => {
                self.cmd_note(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "mien" => {
                self.cmd_mien(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "p" => {
                self.cmd_p(chat_id, topic_id, message_id, command, args)
                    .await
            }
            "quiet" => {
                self.cmd_quiet(chat_id, topic_id, message_id, command, args)
                    .await
            }
            other => {
                let reply_to = Some(message_id);
                let text: String = format!("Commande inconnue : `/{other}`. Voir `/help`.");
                self.reply(chat_id, topic_id, reply_to, &text).await
            }
        }
    }
}
