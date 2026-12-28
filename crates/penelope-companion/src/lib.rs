//! Application sans dépendance graphique. Seul l’hôte accède aux services locaux.
#![forbid(unsafe_code)]
pub mod model;
pub use model::{Page::*, *};
pub mod actions;
pub mod approvals;
pub mod artifacts;
pub mod attachments;
pub mod authentication;
pub mod catalog;
pub mod chat_status;
pub mod context;
pub mod decision;
pub mod device;
pub mod execution;
pub mod link;
pub mod live;
pub mod metrics;
pub mod notify;
pub mod phone_access;
pub mod settings;
pub mod tools;
pub mod voice_wire;
pub mod widgets;
pub use widgets::Widget;
pub mod workspace;
pub use workspace::*;
pub type State = Workspace;
