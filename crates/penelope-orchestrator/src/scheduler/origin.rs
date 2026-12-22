//! Destination d'une planification : canal de retour, nom lisible, déplacement (#124).

use super::*;
use penelope_kernel::time::InstantExt as _;

/// Canal de retour déclaré : celui de la conversation qui a créé le schedule, ou celui
/// où il a été déplacé (#124). `None` : le défaut, la conversation du propriétaire.
pub(super) fn own_origin(sched: &Schedule) -> Option<Origin> {
    let o = sched.target.get("origin")?;
    let origin = Origin::from_payload(&json!({ "origin": o }));
    origin.is_channel().then_some(origin)
}

/// Canal de retour : celui de la conversation qui a créé le schedule, sinon la
/// conversation du propriétaire.
pub(super) fn target_origin(s: &Services, sched: &Schedule) -> Origin {
    if let Some(origin) = own_origin(sched) {
        return origin;
    }
    match owner_origin_of(s) {
        Origin::Internal { .. } => Origin::Internal {
            source: format!("schedule {}", sched.id),
        },
        owner => owner,
    }
}

/// Où livre une planification, en mots : « conversation privée », « sujet « Veille »,
/// groupe « Équipe » »… Le défaut est dit comme tel (issue #124).
pub async fn destination(s: &Services, sched: &Schedule) -> (Origin, String) {
    let origin = target_origin(s, sched);
    let mut name = place_name(s, &origin).await;
    if own_origin(sched).is_none() && origin.is_channel() {
        name.push_str(" (par défaut)");
    }
    (origin, name)
}

/// Nom lisible d'une conversation : c'est le canal qui sait la nommer (T36).
pub async fn place_name(s: &Services, origin: &Origin) -> String {
    s.channel.describe(origin).await
}

/// Déplace une planification vers une autre conversation, sans la recréer : son
/// historique, ses exécutions et son état restent (issue #124). Le canal dit si la
/// conversation peut la recevoir ; sans canal branché, seule celle du propriétaire est
/// sûre. Renvoie la nouvelle destination, en mots.
pub async fn retarget(s: &Services, id: &str, to: &Origin) -> Result<String, String> {
    let to = match s.channel.delivery.get() {
        Some(channel) => channel.destination_for(to).await?,
        None if to.is_channel() && *to == owner_origin_of(s) => to.clone(),
        None => return Err("aucun canal du propriétaire n'est branché".into()),
    };
    let moved = s
        .schedules
        .set_origin(id, to.to_value())
        .await
        .map_err(|e| e.to_string())?;
    if !moved {
        return Err(format!("planification `{id}` introuvable"));
    }
    Ok(place_name(s, &to).await)
}

/// Les planifications dont la destination a disparu côté canal sont rattachées là où il
/// dit de livrer (#463) ; `moved` est sa réponse pour chacune. Renvoie celles déplacées.
pub async fn relocate(
    s: &Services,
    moved: crate::destinations::Moved<'_>,
) -> anyhow::Result<Vec<String>> {
    let mut out = Vec::new();
    for sched in s.schedules.list().await? {
        let Some(to) = own_origin(&sched).and_then(|origin| moved(&origin)) else {
            continue;
        };
        if s.schedules.set_origin(&sched.id, to.to_value()).await? {
            out.push(sched.id);
        }
    }
    Ok(out)
}

/// Planifications avec leur destination, pour `schedule list`, `/schedules` et l'outil
/// `schedule_list` (issue #124).
pub async fn listing(s: &Services) -> anyhow::Result<Vec<Value>> {
    let mut out = Vec::new();
    for sched in s.schedules.list().await? {
        let (origin, name) = destination(s, &sched).await;
        let mut v = serde_json::to_value(&sched)?;
        v["destination"] = json!(name);
        v["destination_origin"] = origin.to_value();
        out.push(v);
    }
    Ok(out)
}

/// Planifications actives qui partent aujourd'hui (jour du propriétaire), à l'heure
/// locale et avec leur destination : le digest du matin les rappelle, pour qu'une
/// livraison au mauvais endroit se voie tout de suite (#124).
pub async fn due_today(s: &Services) -> Vec<String> {
    due_today_dated(s)
        .await
        .into_iter()
        .map(|(_, line)| line)
        .collect()
}

/// Les mêmes, avec l'heure locale qui les range : le digest les mêle aux rendez-vous de
/// l'agenda (#295).
pub(super) async fn due_today_dated(
    s: &Services,
) -> Vec<(penelope_kernel::time::NaiveTime, String)> {
    let tz = s
        .config
        .config()
        .owner
        .timezone
        .parse::<penelope_kernel::time::Tz>()
        .ok();
    let local = |t: penelope_kernel::time::Timestamp| match tz {
        Some(tz) => t.zoned(tz).datetime(),
        None => t.utc_datetime(),
    };
    let now = local(penelope_kernel::time::millis(s.clock.now_ms()).unwrap_or_default());
    let mut rows = Vec::new();
    for sched in s.schedules.list().await.unwrap_or_default() {
        let Some(next) = sched
            .next_run
            .as_deref()
            .filter(|_| sched.state == "active")
            .and_then(|n| penelope_kernel::time::parse(n).ok())
        else {
            continue;
        };
        let at = local(next);
        if at.date() != now.date() {
            continue;
        }
        let (_, to) = destination(s, &sched).await;
        rows.push((
            at,
            format!(
                "- {} {} → {to}",
                at.strftime("%H:%M"),
                label(s, &sched).await
            ),
        ));
    }
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter()
        .map(|(at, line)| (at.time(), line))
        .collect()
}
