//! `penelope-app` : le socle de l'application (épopée #208, T21).
//!
//! `Services` et les ports que les crates au-dessus se partagent : le daemon compose,
//! les modules métier ne connaissent que ce qui est ici. La crate ne dépend que des
//! crates métier, jamais du daemon ni de ce qui en sortira.

#![forbid(unsafe_code)]

pub mod activity;
pub mod attempts;

pub mod backup_state;
pub mod bus;
pub mod catalog_refresh;
pub mod channel;
pub mod child;
pub mod codex_scope;
pub mod conversation;
pub mod credits;
pub mod delegation;
pub mod elicitation;
pub mod engine;
pub mod environment;
pub mod expiry;
pub mod frozen_tools;
pub mod gateway;
pub mod helpers;
pub mod hook_admin;
pub mod hook_gate;
pub mod inference;
pub mod jobs;
pub mod journal;
pub mod judge;
pub mod machine;
pub mod mcp_watch;
pub mod media;
pub mod mission;
pub mod model_judge;
pub mod model_route;
pub mod model_watch;
pub mod notices;
pub mod outcome;
pub mod personal;
pub mod personal_transfer;
pub mod plugin_install;
pub mod plugin_market;
pub mod plugin_report;
pub mod ports;
pub mod quiet;
pub mod reminder;
pub mod services;
pub mod session_keys;
pub mod steering;
pub mod tasks;
pub mod testing;
pub mod tool_executor;
pub mod vigilance;
pub mod vision;
pub mod voice;
pub mod worker;
