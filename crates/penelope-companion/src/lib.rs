//! Application sans dépendance graphique. Seul l’hôte accède aux services locaux.
#![forbid(unsafe_code)]
pub mod model;
pub use model::{Page::*, *};
pub mod actions;
pub mod approvals;
pub mod artifacts;
pub mod attachments;
pub mod catalog;
pub mod chat_status;
pub mod context;
pub mod device;
pub mod execution;
pub mod live;
pub mod metrics;
pub mod settings;
pub mod tools;
pub mod widgets;
pub use widgets::Widget;
pub mod workspace;
pub use workspace::*;
pub type State = Workspace;
