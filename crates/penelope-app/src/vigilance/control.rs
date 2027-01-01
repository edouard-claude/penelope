use super::*;

pub async fn stopped(s: &Services) -> bool {
    s.store
        .read(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM autonomy_stops WHERE scope='*')",
                [],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap_or(true)
}

pub async fn schedule_stopped(s: &Services, target: &Value) -> bool {
    let sid = target["origin_session"].as_str().map(str::to_owned);
    s.store
        .read(move |c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM autonomy_stops WHERE scope='*') OR
        (?1 IS NOT NULL AND EXISTS(SELECT 1 FROM autonomy_stops) AND ?1 IN stopped_sessions)",
                [sid],
                |r| r.get(0),
            )?)
        })
        .await
        .unwrap_or(true)
}

fn pair(raw: &str) -> (&str, &str) {
    raw.trim().split_once(' ').unwrap_or((raw.trim(), ""))
}
fn confirmed(raw: &str) -> Result<&str> {
    raw.strip_suffix(" CONFIRMER")
        .ok_or_else(|| StoreError::other("ajouter CONFIRMER"))
}
fn number(raw: &str) -> Result<i64> {
    raw.parse()
        .map_err(|_| StoreError::other("identifiant requis"))
}

fn pin(spec: &mut Spec, t: &Moment) -> Result<()> {
    if spec.notify_owner {
        require(
            spec.destination == t.destination,
            "destination exacte du propriétaire requise",
        )?;
    }
    Ok(())
}
fn create(tx: &Transaction, scope: &Scope, sid: &str, raw: &str, t: &Moment) -> Result<i64> {
    let key = scope.key();
    let mut spec: Spec = serde_json::from_str(confirmed(raw)?)?;
    spec.prepare(t.now, &t.tz)?;
    pin(&mut spec, t)?;
    let generation: i64 = tx
        .query_row("SELECT generation FROM personal_sources WHERE scope=? AND source=? AND account=? AND readable AND days>0", params![key, spec.source, spec.account], |r| r.get(0))
        .optional()?
        .ok_or_else(|| StoreError::other("autoriser la source et le compte au préalable"))?;
    if let Some(id) = spec.anchor {
        require(
            valid(tx, key, id, t.now)? && !spec.reference.is_empty(),
            "référence de rapprochement absente",
        )?
    }
    if spec.completed_value.is_some() {
        require(
            tx.query_row("SELECT EXISTS(SELECT 1 FROM observations WHERE id=? AND category='engagement' AND origin='owner' AND NOT shielded)", [spec.anchor], |r| r.get(0))?,
            "engagement explicite requis",
        )?;
    }
    let cursor: i64 = if spec.history {
        0
    } else {
        tx.query_row(
            "SELECT coalesce(max(id),0) FROM observations WHERE scope=? AND source=? AND account=?",
            params![key, spec.source, spec.account],
            |r| r.get(0),
        )?
    };
    let due = spec.next(t.now, &t.tz)?;
    tx.execute(
        "INSERT INTO watches(scope,sid,source,account,generation,spec,state,cursor,due,created) VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![
            key,
            sid,
            spec.source,
            spec.account,
            generation,
            serde_json::to_string(&spec)?,
            if spec.level == 0 { "off" } else { "active" },
            cursor,
            due,
            t.now
        ],
    )?;
    let id = tx.last_insert_rowid();
    if spec.level == 4 {
        waiting::start(tx, &load(tx, id)?, t.now)?
    }
    Ok(id)
}

fn change(tx: &Transaction, w: &Watch, verb: &str, arg: &str, t: &Moment) -> Result<()> {
    match verb {
        "supprimer" => {
            require(arg == "CONFIRMER", "confirmer la suppression")?;
            waiting::cancel(tx, w)?;
            tx.execute("DELETE FROM watches WHERE id=?", [w.id])?;
        }
        "modifier" => {
            let mut spec: Spec = serde_json::from_str(confirmed(arg)?)?;
            spec.prepare(t.now, &t.tz)?;
            pin(&mut spec, t)?;
            let old = &w.spec;
            require(
                spec.level < 4
                    && old.level < 4
                    && spec.source == old.source
                    && spec.account == old.account
                    && spec.reference == old.reference
                    && spec.conversation == old.conversation
                    && spec.anchor == old.anchor
                    && spec.completed_value == old.completed_value
                    && spec.history == old.history
                    && allowed(tx, w)?,
                "recréer pour changer de portée ou de délégation",
            )?;
            tx.execute(
                "UPDATE watches SET spec=?,revision=revision+1,due=?, state=CASE WHEN ?=0 THEN 'off' ELSE state END WHERE id=?",
                params![
                    serde_json::to_string(&spec)?,
                    spec.next(t.now, &t.tz)?,
                    spec.level,
                    w.id
                ],
            )?;
            tx.execute(
                "UPDATE vigilance SET seen=? WHERE watch=? AND seen IS NULL",
                params![t.now, w.id],
            )?;
        }
        "suspendre" | "désactiver" | "reprendre" => {
            let state = match verb {
                "suspendre" => "paused",
                "désactiver" => {
                    waiting::cancel(tx, w)?;
                    "off"
                }
                _ => {
                    require(
                        allowed(tx, w)?
                            && t.now < w.spec.expires
                            && w.checks < w.spec.max_checks
                            && w.spec.level > 0
                            && (w.mission.is_none() || waiting::active(tx, w)?),
                        "droit, échéance ou budget insuffisant",
                    )?;
                    require(
                        tx.query_row("SELECT state='paused' OR (state='off' AND mission IS NULL) FROM watches WHERE id=?", [w.id], |r| r.get(0))?,
                        "veille non reprenable",
                    )?;
                    "active"
                }
            };
            tx.execute("UPDATE watches SET state=?,revision=revision+1,result=?,due=?,errors=CASE WHEN ?='active' THEN 0 ELSE errors END WHERE id=?", params![state, verb, t.now, state, w.id])?;
        }
        _ => return Err(StoreError::other("commande de veille inconnue")),
    }
    Ok(())
}

fn control(
    tx: &Transaction,
    scope: &Scope,
    sid: &str,
    input: &str,
    t: &Moment,
) -> Result<Vec<EventDraft>> {
    scope.validate(tx)?;
    let (verb, arg) = pair(input);
    let mut events = vec![];
    let id = match verb {
        "suspendre-unique" => {
            let id = tx
                .query_row("SELECT min(id) FROM watches WHERE scope=? AND state='active' HAVING count(*)=1", [scope.key()], |r| r.get(0))
                .optional()?
                .ok_or_else(|| StoreError::other("préciser la veille par son numéro"))?;
            change(tx, &load(tx, id)?, "suspendre", "", t)?;
            id
        }
        "budget" => {
            attention::set_limit(tx, number(confirmed(arg)?)?)?;
            0
        }
        "créer" => create(tx, scope, sid, arg, t)?,
        "stop" | "pause" | "pause-projet" | "reprise" | "reprise-projet" | "reprendre-tout" => {
            let key = match verb {
                "stop" | "reprendre-tout" => "*",
                "pause" | "reprise" => "watches",
                _ => scope.key(),
            };
            if verb.starts_with("repr") {
                require(arg == "CONFIRMER", "confirmer la reprise")?;
                tx.execute("DELETE FROM autonomy_stops WHERE scope=?", [key])?;
            } else {
                tx.execute(
                    "INSERT OR IGNORE INTO autonomy_stops VALUES(?,?)",
                    params![key, t.now],
                )?;
            }
            0
        }
        "lu" | "refuser" | "reporter" | "accepter" => {
            let id = number(arg)?;
            let watch = tx.query_row("SELECT v.watch FROM vigilance v JOIN watches w ON w.id=v.watch WHERE v.id=? AND w.scope=?", params![id, scope.key()], |r| r.get(0))?;
            if verb == "reporter" {
                tx.execute(
                    "UPDATE vigilance SET visible=?,batch=NULL WHERE id=? AND seen IS NULL",
                    params![t.now + 3_600_000, id],
                )?;
            } else {
                tx.execute(
                    "UPDATE vigilance SET seen=?,reason=reason||? WHERE id=? AND seen IS NULL",
                    params![t.now, format!(" · {verb}"), id],
                )?;
            }
            watch
        }
        "skill" => {
            learning::edit(tx, scope.key(), arg, t.now)?;
            0
        }
        _ => {
            let (id, rest) = pair(arg);
            let id = number(id)?;
            let w = load(tx, id)?;
            require(w.scope == scope.key(), "veille inaccessible")?;
            if verb == "vérifier" {
                require(
                    available(tx, &w.scope)?
                        && tx.query_row(
                            "SELECT state='active' FROM watches WHERE id=?",
                            [id],
                            |r| r.get(0),
                        )?,
                    "veille suspendue",
                )?;
                if w.spec.poll.is_some() || local::supported(&w.spec.source) {
                    require(w.errors == 0, "temporisation fournisseur active")?;
                    tx.execute(
                        "UPDATE watches SET due=min(due,?) WHERE id=?",
                        params![t.now, id],
                    )?;
                } else {
                    events = check(tx, &w, t)?;
                }
            } else {
                change(tx, &w, verb, rest, t)?
            }
            id
        }
    };
    events.push(EventDraft::new("watch.owner", json!({"watch":id,"action":verb})).session(sid));
    Ok(events)
}

fn dashboard(c: &Connection, scope: &Scope, view: &str, t: &Moment) -> Result<Value> {
    scope.validate(c)?;
    let key = scope.key();
    let mut lines = vec![];
    let mut watches = vec![];
    let mut inbox = vec![];
    let mut st = c.prepare("SELECT id,state,checks,checked,due,changed,result,revision,cursor FROM watches WHERE scope=? ORDER BY id DESC LIMIT 256")?;
    let mut rows = st.query([key])?;
    while let Some(r) = rows.next()? {
        let id = r.get(0)?;
        let w = load(c, id)?;
        let permitted = allowed(c, &w)?;
        let state: String = r.get(1)?;
        let state = if !permitted {
            "révoquée"
        } else if t.now >= w.spec.expires {
            "expirée"
        } else {
            &state
        };
        let reason: String = r.get(6)?;
        lines.push(format!(
            "#{id} · {} · {state} · {reason} · {}/{}",
            w.spec.goal, w.checks, w.spec.max_checks
        ));
        watches.push(json!({"id":id,"state":state,"checks":w.checks,"checked":r.get::<_,Option<i64>>(3)?,"due":r.get::<_,i64>(4)?,
 "changed":r.get::<_,Option<i64>>(5)?,"result":reason,"revision":r.get::<_,i64>(7)?,"cursor":r.get::<_,i64>(8)?,
 "spec":w.spec,"permission":permitted,"mission":w.mission}));
    }
    let mut st = c.prepare(
        "SELECT v.id,v.watch,proof,previous,decision,reason,at_ms,visible,batch,seen
 FROM vigilance v JOIN watches w ON w.id=v.watch WHERE w.scope=? AND v.until_ms>? AND v.at_ms>=?
 ORDER BY json_extract(w.spec,'$.priority') DESC,v.id DESC LIMIT 256",
    )?;
    let mut rows = st.query(params![
        key,
        t.now,
        if view == "jour" { t.now - DAY } else { 0 }
    ])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let w = load(c, r.get(1)?)?;
        let proof: Option<i64> = r.get(2)?;
        if !allowed(c, &w)? || !attention::live(c, &w, proof, t.now)? {
            continue;
        }
        let mut previous: Option<i64> = r.get(3)?;
        if let Some(p) = previous
            && !valid(c, key, p, t.now)?
        {
            previous = None
        }
        let kind: String = r.get(4)?;
        let reason: String = r.get(5)?;
        let batch: Option<i64> = r.get(8)?;
        let seen: Option<i64> = r.get(9)?;
        if view == "décisions"
            && (seen.is_some() || !matches!(kind.as_str(), "prepare" | "confirm"))
        {
            continue;
        }
        let state = if seen.is_some() {
            "lu"
        } else if kind == "remember" {
            "silencieux"
        } else if batch.is_some() {
            "Inbox"
        } else if t.quiet && !w.spec.urgent {
            "heures silencieuses"
        } else {
            "différé"
        };
        let delivery: Option<String> = c
            .query_row(
                "SELECT state FROM effects WHERE tool='vigilance.notify' AND step_id='watch:'||?",
                [batch],
                |r| r.get(0),
            )
            .optional()?;
        let mut comment = match kind.as_str() {
            "confirm" => "incertain, vérifier la source".to_owned(),
            "prepare" => "Diagnostic préparé".to_owned(),
            "receive" => "Réception constatée".to_owned(),
            _ => String::new(),
        };
        if let Some(p) = proof {
            comment.push_str(&format!(" · #{p}"));
            if let Some(old) = previous {
                comment.push_str(&format!(" (avant #{old})"));
            }
            if kind == "prepare" {
                let old = previous
                    .map(|id| excerpt(c, id))
                    .transpose()?
                    .unwrap_or_default();
                comment.push_str(&format!(
                    " · {old} → {}. Vérifier le changement à la source.",
                    excerpt(c, p)?
                ));
            }
        }
        if let Some(status) = &delivery {
            comment.push_str(&format!(" · livraison {status}"));
        }
        lines.push(format!(
            "Inbox {id} · veille {} · {state} · {reason} · {comment}",
            w.id
        ));
        inbox.push(json!({"id":id,"watch":w.id,"proof":proof,"previous":previous,"decision":kind,"delivery":delivery,"reason":reason,"comment":comment,
 "at":r.get::<_,i64>(6)?,"visible":r.get::<_,i64>(7)?,"batch":batch,"seen":seen,"state":state}));
    }
    let methods = learning::list(c, key, t.now)?;
    for m in &methods {
        lines.push(format!("Skill {} v{} · {}", m["name"], m["id"], m["state"]));
    }
    let stops = c
        .prepare("SELECT scope FROM autonomy_stops WHERE scope IN ('*','watches',?)")?
        .query_map([key], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if !stops.is_empty() {
        lines.insert(0, format!("Suspensions · {}", stops.join(", ")));
    }
    if lines.is_empty() {
        lines.push("Aucune veille ou décision accessible.".into());
    }
    let (used, limit) = attention::budget(c, t.now)?;
    lines.push(format!("Avis du profil sur 24 h · {used}/{limit}"));
    Ok(
        json!({"attention":{"used":used,"per_day":limit},"watches":watches,"destination":t.destination,"inbox":inbox,"methods":methods,"stops":stops,"scope":key,"text":lines.join("\n")}),
    )
}

fn excerpt(c: &Connection, id: i64) -> Result<String> {
    let (value, shielded): (String, bool) = c.query_row(
        "SELECT excerpt,shielded FROM observations WHERE id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(if shielded {
        "contenu masqué".into()
    } else {
        value.chars().take(96).collect()
    })
}

pub async fn command(s: &Services, scope: Scope, sid: &str, input: &str) -> anyhow::Result<Value> {
    let sid = sid.to_owned();
    let view = input.to_owned();
    if !matches!(input, "" | "liste" | "jour" | "décisions" | "inbox") {
        let scope = scope.clone();
        let raw = view.clone();
        let t = Moment::get(s);
        s.events
            .commit_with_events(move |tx| Ok(((), control(tx, &scope, &sid, &raw, &t)?)))
            .await?;
        if input.starts_with("vérifier ") {
            attention::release(s).await?
        }
    }
    let t = Moment::get(s);
    Ok(s.store
        .read(move |c| {
            let tx = c.unchecked_transaction()?;
            dashboard(&tx, &scope, &view, &t)
        })
        .await?)
}
