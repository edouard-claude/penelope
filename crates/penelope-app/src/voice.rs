//! Seules les finales traversent la file. Les compteurs de lecture ne contiennent
//! ni texte ni son et ne donnent aucun pouvoir sur la mission.
use crate::{bus::Origin, services::Services};
use penelope_kernel::{event::EventDraft, ids::TurnId, turn::TurnKind};
use serde_json::{Value, json};

pub async fn enqueue(
    s: &Services,
    sid: &str,
    origin: &Origin,
    text: &str,
    key: String,
    live: bool,
) -> anyhow::Result<Option<TurnId>> {
    anyhow::ensure!(
        !text.trim().is_empty() && text.len() <= 65536,
        "transcription invalide"
    );
    let cfg = s.config.config();
    let voice = json!({"live":live,"asr":cfg.role_model("stt"),"tts":cfg.role_model("tts"),"generation":key,
        "aloud":(live || text.starts_with("(message vocal transcrit) ") && !text.contains("<<<DONNÉES NON FIABLES")) && cfg.voice.aloud(sid,live,crate::quiet::is_quiet(s),text)});
    let mut payload = json!({"text":text,"origin":origin.to_value(),"voice":voice});
    if live {
        crate::inference::attach_voice(s, sid, &mut payload).await?;
    }
    Ok(s.turns
        .enqueue(sid, TurnKind::Message, payload, Some(key), 0)
        .await?)
}

pub async fn metadata(s: &Services, sid: &str, turn: &str) -> anyhow::Result<Value> {
    let (sid, id) = (sid.to_owned(), turn.to_owned());
    let raw=s.store.read(move |c|{
        use penelope_store::rusqlite::OptionalExtension;
        Ok(c.query_row("SELECT json_extract(payload,'$.voice') FROM turn_queue WHERE id=? AND session_id=?",
            [id,sid],|row|row.get::<_,Option<String>>(0)).optional()?.flatten())
    }).await?;
    Ok(raw
        .map(|v| serde_json::from_str(&v))
        .transpose()?
        .unwrap_or(Value::Null))
}

pub async fn progress(s: &Services, sid: &str, p: &Value) -> anyhow::Result<()> {
    let turn = p["turn"].as_str().unwrap_or_default();
    let v = metadata(s, sid, turn).await?;
    anyhow::ensure!(v["live"] == true, "tour vocal inconnu");
    let number = |key: &str| p[key].as_u64().unwrap_or_default().min(1_000_000);
    let mut event = json!({"turn":turn,"generation":v["generation"],"generated":number("generated"),
        "synthesized":number("synthesized"),"played_segments":number("played").min(number("segments")),
        "segments":number("segments"),"interrupted":p["interrupted"]==true,"fallback":p["fallback"]==true});
    for key in [
        "partial_ms",
        "endpoint_ms",
        "final_ms",
        "token_ms",
        "wav_ms",
    ] {
        if let Some(ms) = p[key].as_u64() {
            event[key] = json!(ms.min(300_000))
        }
    }
    s.events
        .append(EventDraft::new("voice.progress", event).session(sid))
        .await?;
    Ok(())
}

pub async fn independent(
    s: &Services,
    turn: &penelope_kernel::turn::Turn,
    input: &crate::engine::input::Input<'_>,
) -> bool {
    if turn.payload.get("voice").is_some() {
        return true;
    }
    if !matches!(input.source, crate::engine::input::Source::Approval(_)) {
        return false;
    }
    let Ok(id) = crate::engine::origin_turn(&s.approvals, turn, &input.source).await else {
        return true;
    };
    id != turn.id
        && metadata(s, &turn.session_id, id.as_str())
            .await
            .map_or(true, |v| !v.is_null())
}

pub fn stop_request(text: &str) -> bool {
    matches!(
        text.trim()
            .trim_end_matches(['.', '!', '?'])
            .trim_end()
            .to_lowercase()
            .as_str(),
        "arrête la mission"
            | "arrête cette mission"
            | "annule la mission"
            | "stoppe la mission"
            | "stop the mission"
    )
}

/// Une dictée ne fournit jamais la commande de vérification d’une mission.
pub fn mission_goal(text: &str) -> Option<&str> {
    let text = text.trim();
    let lower = text.to_lowercase();
    let prefix = [
        "lance une mission",
        "nouvelle mission",
        "démarre une mission",
        "crée une mission",
        "start a mission",
    ]
    .into_iter()
    .find(|p| lower.starts_with(p))?;
    let rest = text.get(prefix.len()..)?;
    if !rest.starts_with([' ', ':', ',']) {
        return None;
    }
    let goal = rest.trim_start_matches([' ', ':', ',']);
    (!goal.is_empty()
        && goal.len() <= 1024
        && !goal.contains("--")
        && !goal.contains(char::is_control))
    .then_some(goal)
}

/// Le dernier message explicite, terminé depuis moins de cinq minutes.
/// Le brouillon disparaît au changement de fil ou au tour suivant.
pub async fn mission_draft(s: &Services, sid: &str) -> penelope_store::Result<Option<String>> {
    let sid = sid.to_string();
    let now = s.clock.now_rfc3339();
    s.store.read(move |c|{
        use penelope_store::rusqlite::OptionalExtension;
        let text=c.query_row("SELECT json_extract(payload,'$.text') FROM
            (SELECT * FROM turn_queue WHERE session_id=?1 AND kind='message' ORDER BY rowid DESC LIMIT 1)
            WHERE state='done' AND json_extract(payload,'$.voice.live')=1
            AND (julianday(?2)-julianday(finished_at))*86400 BETWEEN 0 AND 300",
            [sid,now],|r|r.get::<_,String>(0)).optional()?;
        Ok(text.as_deref().and_then(mission_goal).map(str::to_owned))
    }).await
}
