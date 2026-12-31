//! Sondage borné sur le port du moteur. Seule une enveloppe complète, versionnée
//! et relisible peut alimenter la mémoire. Les curseurs sont locaux aux preuves.
use super::*;
use crate::ports::McpGateway;
use penelope_kernel::risk::{PolicyDecision, RiskClass};
use penelope_memory::personal::Observation;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Poll {
    pub fingerprint: String,
    pub args: Value,
}
#[derive(Deserialize)]
struct Packet {
    complete: bool,
    observations: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    conversation: String,
    reference: String,
    version: String,
    excerpt: String,
    event_ms: Option<i64>,
    #[serde(default)]
    deleted: bool,
}

enum Fault {
    Denied,
    Down(i64),
    Partial,
}
async fn authorize(
    s: &Services,
    g: &dyn McpGateway,
    w: &Watch,
    p: &Poll,
) -> std::result::Result<
    (
        penelope_mcp::RegisteredTool,
        penelope_memory::personal::Permit,
        u64,
    ),
    Fault,
> {
    let spec = &w.spec;
    let name = &spec.source;
    let epoch = s.mcp_tools.generation();
    let tool = s
        .mcp_tools
        .get(name)
        .await
        .map_err(|_| Fault::Down(0))?
        .ok_or(Fault::Down(0))?;
    if tool.risk != RiskClass::Read
        || tool.fingerprint() != p.fingerprint
        || !tool.flags().is_empty()
        || g.tool_policy(name).await.is_some_and(|v| v != "auto")
        || g.observation_account(name, &p.args).await.as_ref() != Some(&spec.account)
    {
        return Err(Fault::Denied);
    }
    s.mcp_tools
        .validate_args(name, &p.args)
        .await
        .map_err(|_| Fault::Denied)?;
    let memory = s.personal();
    let scope = memory.scope(&w.sid).await.map_err(|_| Fault::Denied)?;
    if scope.key() != w.scope {
        return Err(Fault::Denied);
    }
    let permit = memory
        .permit(&scope, name, &spec.account)
        .await
        .map_err(|_| Fault::Denied)?
        .ok_or(Fault::Denied)?;
    let verdict = s
        .policies
        .evaluate(
            &s.config.config().mcp.policy,
            name,
            Some(&tool.server),
            &p.args,
            RiskClass::Read,
            None,
            Some(&w.sid),
        )
        .await
        .map_err(|_| Fault::Denied)?;
    let id = w.id;
    let revision = w.revision;
    let now = s.clock.now_ms();
    let active = s
        .store
        .read(move |c| {
            let w = load(c, id)?;
            Ok(w.revision == revision
                && allowed(c, &w)?
                && available(c, &w.scope)?
                && now < w.spec.expires
                && c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=? AND closed_at IS NULL)",
                    [w.sid],
                    |r| r.get::<_, bool>(0),
                )?)
        })
        .await
        .unwrap_or(false);
    if !active || verdict.decision != PolicyDecision::Auto || epoch != s.mcp_tools.generation() {
        return Err(Fault::Denied);
    }
    Ok((tool, permit, epoch))
}

/// Relire la configuration et les droits après ensure_live, avant l'unique requête.
pub async fn validate_read(
    s: &Services,
    g: &dyn McpGateway,
    name: &str,
    id: i64,
    revision: i64,
) -> Option<(penelope_mcp::RegisteredTool, Value)> {
    let w = s.store.read(move |c| load(c, id)).await.ok()?;
    if w.revision != revision || w.spec.source != name {
        return None;
    }
    let p = w.spec.poll.as_ref()?;
    let (tool, _, _) = authorize(s, g, &w, p).await.ok()?;
    Some((tool, p.args.clone()))
}

async fn read(
    s: &Services,
    g: &dyn McpGateway,
    w: &Watch,
    p: &Poll,
) -> std::result::Result<(), Fault> {
    let spec = &w.spec;
    let name = &spec.source;
    let (_, permit, epoch) = authorize(s, g, w, p).await?;
    let memory = s.personal();
    let result = g
        .watch_read(name, w.id, w.revision)
        .await
        .map_err(|_| Fault::Down(0))?;
    if result["isError"] == true || result["structuredContent"]["retry_after_ms"].is_i64() {
        return Err(Fault::Down(
            result["structuredContent"]["retry_after_ms"]
                .as_i64()
                .unwrap_or(0),
        ));
    }
    if g.observation_account(name, &p.args).await.as_ref() != Some(&spec.account)
        || epoch != s.mcp_tools.generation()
    {
        return Err(Fault::Denied);
    }
    let packet: Packet =
        serde_json::from_value(result["structuredContent"].clone()).map_err(|_| Fault::Partial)?;
    if !packet.complete || packet.observations.len() > 64 {
        return Err(Fault::Partial);
    }
    for e in packet.observations {
        if (!spec.reference.is_empty() && e.reference != spec.reference)
            || (!spec.conversation.is_empty() && e.conversation != spec.conversation)
        {
            continue;
        }
        memory
            .observe(
                &permit,
                Observation {
                    source: name.clone(),
                    account: spec.account.clone(),
                    conversation: e.conversation,
                    reference: e.reference,
                    version: e.version,
                    excerpt: e.excerpt,
                    event_ms: e.event_ms,
                    category: if e.deleted { "deleted" } else { "observation" }.into(),
                    confidence: 60,
                    ..Default::default()
                },
                vec![],
            )
            .await
            .map_err(|_| Fault::Partial)?;
    }
    Ok(())
}

/// Réserver une lecture avant de quitter SQLite. Une interruption coûte une
/// vérification, jamais une avance du curseur ni une relance immédiate.
pub(super) async fn poll(
    s: &Services,
    g: Option<&dyn McpGateway>,
    id: i64,
) -> anyhow::Result<bool> {
    let now = s.clock.now_ms();
    let reserved = s
        .store
        .write(move |tx| {
            let w = load(tx, id)?;
            if (w.spec.poll.is_none() && !local::supported(&w.spec.source))
                || w.checks >= w.spec.max_checks
                || w.spec.expires <= now
                || !allowed(tx, &w)?
                || !available(tx, &w.scope)?
            {
                return Ok(None);
            }
            let updated = tx.execute(
                "UPDATE watches SET due=?,checks=checks+1,checked=?,revision=revision+1,result='lecture en cours ou interrompue' WHERE id=? AND due<=? AND state='active'",
                params![now.saturating_add(w.spec.every_ms), now, id, now],
            )?;
            if updated == 0 {
                return Ok(None);
            }
            load(tx, id).map(Some)
        })
        .await?;
    let Some(w) = reserved else { return Ok(false) };
    let work = async {
        match (&w.spec.poll, g) {
            (Some(p), Some(g)) => read(s, g, &w, p).await,
            (None, _) => local::inspect(s, &w).await.map_err(|_| Fault::Down(0)),
            _ => Err(Fault::Down(0)),
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(3), work)
        .await
        .unwrap_or(Err(Fault::Down(0)));
    let t = Moment::get(s);
    s.events
        .commit_with_events(move |tx| {
            let current = load(tx, id)?;
            if current.revision != w.revision || !available(tx, &w.scope)? {
                return Ok(((), vec![]));
            }
            if !allowed(tx, &w)? || matches!(result, Err(Fault::Denied)) {
                return Ok(((), pause(tx, &w, "lecture non autorisée", t.now)?));
            }
            match result {
                Ok(()) => {
                    tx.execute("UPDATE watches SET errors=0,checks=checks-1 WHERE id=?", [id])?;
                    if w.errors > 0 {
                        tx.execute("UPDATE vigilance SET seen=? WHERE watch=? AND decision='outage' AND seen IS NULL", params![t.now, id])?;
                    }
                    let mut ready = load(tx, id)?;
                    ready.errors = w.errors;
                    Ok(((), check(tx, &ready, &t)?))
                }
                Err(err) => {
                    let (why, retry) = match err {
                        Fault::Partial => ("lecture incomplète", 0),
                        Fault::Down(ms) => ("source inaccessible", ms),
                        Fault::Denied => unreachable!(),
                    };
                    let failures = w.errors + 1;
                    let due = t
                        .now
                        .saturating_add(retry.max(w.spec.every_ms).max(60_000 << failures.min(8)));
                    tx.execute("UPDATE watches SET errors=?,due=?,checked=?,result=? WHERE id=?", params![failures, due, t.now, why, id])?;
                    if failures == 3 && w.spec.level >= 2 {
                        attention::outage(tx, &w, &t)?;
                    }
                    Ok((
                        (),
                        if failures >= 6 {
                            pause(tx, &w, "panne persistante", t.now)?
                        } else {
                            vec![]
                        },
                    ))
                }
            }
        })
        .await?;
    Ok(true)
}
