//! La compaction de fond vue du daemon : elle vit dans `penelope-conversation` (épopée
//! #208, T23). Le daemon garde la construction de son contexte, qui lit des champs du
//! cœur du daemon absents de `Services` (providers, bus, état des compactions), et les tests
//! qui jouent un tour réel.

use penelope_conversation::compaction::Context;

/// Ce que la compaction lit du daemon (T23 : `State` et le daemon ne se tiennent plus).
pub fn context_of(d: &crate::runtime::Core) -> Context {
    Context {
        services: d.services.clone(),
        providers: d.providers.clone(),
        bus: d.bus.clone(),
        compaction: d.compaction.clone(),
    }
}

pub fn mission_ports(d: &crate::runtime::Core) -> penelope_conversation::compaction::MissionPorts {
    penelope_conversation::compaction::MissionPorts {
        context: context_of(d),
        messenger: d.slots.messenger(),
    }
}

#[cfg(test)]
mod tests;
