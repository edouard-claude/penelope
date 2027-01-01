//! Contexte partagé par l’ordonnanceur et les sous-agents.
use penelope_agent::{
    AgentLoop, Conversation, MemoryConversation, NullSink, TurnOutcome, TurnSpec,
};
use penelope_app::{bus::Origin, ports::Slot};
use penelope_executor::executor::{NativeToolExecutor, ToolEnv};
use penelope_llm::{CancelToken, types::ChatMessage};
use serde_json::{Value, json};
use std::{sync::Mutex, time::Duration};

pub mod child;
mod context;
#[cfg(test)]
pub(crate) mod harness;
mod orchestrator;
pub(crate) mod sub_agent_wait;
#[cfg(test)]
mod tests;
mod worker;

pub use context::Context;
pub use orchestrator::Coordinator;
pub use worker::{CallLimits, SubAgentTask, run_sub_agent};

#[derive(Clone, Default)]
pub struct Ports {
    pub messenger: Slot<dyn penelope_executor::executor::Messenger>,
    pub mcp: Slot<dyn penelope_executor::executor::McpGateway>,
    pub orchestrator: Slot<dyn penelope_executor::executor::Orchestrator>,
    pub mcp_supervisor: Slot<dyn penelope_app::ports::McpAdmin>,
}
