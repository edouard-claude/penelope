//! `penelope-orchestrator` : les sous-agents et l'ordonnanceur (épopée #208, T27).
//!
//! Au-dessus de la boucle d'agent (`penelope-agent`), de l'exécuteur des outils natifs
//! (`penelope-executor`), de la conversation et du rêve, qu'il déclenche ; sous le daemon,
//! qui le compose. Il ne connaît le daemon que par un [`Context`] (services, providers,
//! état des runs, services de la boucle), et le canal que par les ports de
//! `penelope-app` (`Messenger`, `ChannelDelivery`), jamais `penelope-telegram` ni la
//! passerelle.

#![forbid(unsafe_code)]

pub mod agents;
pub mod destinations;
pub mod scheduler;
pub mod withdrawn;

pub use agents::{Context, Coordinator};

pub mod cards;
