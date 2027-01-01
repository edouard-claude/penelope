//! Une méthode locale cite deux déclarations utiles du propriétaire.
//! L'activation reste dans le projet, hors du catalogue global des outils.
use super::*;
use penelope_skills::{SkillProposal, parse_skill};

fn proposal(name: &str, body: &str) -> SkillProposal {
    SkillProposal {
        name: name.into(),
        description: format!("Méthode personnelle {name}"),
        body: body.into(),
        allowed_tools: vec![],
        kind: "create".into(),
        diff: String::new(),
        rationale: "Deux utilisations confirmées".into(),
    }
}

pub(super) fn discover(tx: &Transaction, key: &str, now: i64) -> Result<()> {
    let mut st = tx.prepare(
        "SELECT o.id,o.entity,o.excerpt,max(p.id) FROM observations o JOIN observations p
 ON p.scope=o.scope AND p.entity=o.entity AND p.category=o.category AND p.id<o.id
 WHERE o.scope=? AND o.origin='owner' AND p.origin='owner' AND o.category='procédure'
 AND o.retired_ms IS NULL AND p.retired_ms IS NULL AND NOT o.shielded AND NOT p.shielded
 AND NOT EXISTS(SELECT 1 FROM method_versions WHERE proof=o.id)
 AND NOT EXISTS(SELECT 1 FROM observation_links WHERE child IN (o.id,p.id))
 GROUP BY o.id ORDER BY o.id DESC LIMIT 32",
    )?;
    let mut rows = st.query([key])?;
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let name: String = r.get(1)?;
        let body: String = r.get(2)?;
        let example: i64 = r.get(3)?;
        if proposal(&name, &body).validate().is_ok()
            && valid(tx, key, id, now)?
            && valid(tx, key, example, now)?
        {
            tx.execute(
                "INSERT OR IGNORE INTO method_versions(scope,name,proof,example) VALUES(?,?,?,?)",
                params![key, name, id, example],
            )?;
        }
    }
    Ok(())
}

pub(super) fn list(c: &Connection, key: &str, now: i64) -> Result<Vec<Value>> {
    let mut st = c.prepare(
        "SELECT m.id,m.name,m.proof,m.example,m.state,m.tested,o.excerpt FROM method_versions m
 JOIN observations o ON o.id=m.proof WHERE m.scope=? ORDER BY m.id DESC LIMIT 64",
    )?;
    let mut rows = st.query([key])?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let proof = r.get(2)?;
        let example = r.get(3)?;
        if valid(c, key, proof, now)? && valid(c, key, example, now)? {
            out.push(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,"proof":proof,"example":example,
 "state":r.get::<_,String>(4)?,"tested":r.get::<_,Option<i64>>(5)?,"body":r.get::<_,String>(6)?,
 "tools":[],"permissions":[],"test":"validation statique et relecture isolée du SKILL.md","limit":"conseil local sur demande","rollback":"réactiver la version précédente"}))
        }
    }
    Ok(out)
}

pub(super) fn edit(tx: &Transaction, key: &str, arg: &str, now: i64) -> Result<()> {
    let mut args = arg.split_whitespace();
    let action = args.next().unwrap_or_default();
    let id: i64 = args
        .next()
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| StoreError::other("version obligatoire"))?;
    let item = list(tx, key, now)?
        .into_iter()
        .find(|v| v["id"] == id)
        .ok_or_else(|| StoreError::other("proposition inaccessible"))?;
    let name = item["name"].as_str().unwrap_or_default();
    match action {
        "tester" => {
            let p = proposal(name, item["body"].as_str().unwrap_or_default());
            p.validate().map_err(StoreError::other)?;
            let parsed = parse_skill(
                std::path::Path::new("SKILL.md"),
                &p.render_file(),
                penelope_skills::Scope::User,
            )
            .map_err(|e| StoreError::other(e.to_string()))?;
            require(
                parsed.name == name
                    && parsed.allowed_tools.is_empty()
                    && !parsed.sub_agent
                    && parsed.body.trim() == p.body.trim(),
                "échec de relecture",
            )?;
            tx.execute(
                "UPDATE method_versions SET tested=? WHERE id=?",
                params![now, id],
            )?;
        }
        "activer" => {
            require(
                args.next() == Some("CONFIRMER")
                    && item["tested"].is_i64()
                    && item["state"] != "rejected",
                "tester puis confirmer la version",
            )?;
            tx.execute("UPDATE method_versions SET state='inactive' WHERE scope=? AND name=? AND state='active'", params![key, name])?;
            tx.execute("UPDATE method_versions SET state='active' WHERE id=?", [id])?;
        }
        "refuser" | "désactiver" => {
            tx.execute(
                "UPDATE method_versions SET state=? WHERE id=?",
                params![
                    if action == "refuser" {
                        "rejected"
                    } else {
                        "inactive"
                    },
                    id
                ],
            )?;
        }
        _ => return Err(StoreError::other("action de skill inconnue")),
    }
    Ok(())
}

/// Invocation explicite par nom exact, sans conférer de capacité à la méthode.
pub async fn method(s: &Services, scope: &Scope, text: &str) -> Result<Option<String>> {
    let Some(name) = text
        .strip_prefix("Méthode ")
        .and_then(|t| t.split_whitespace().next())
    else {
        return Ok(None);
    };
    let scope = scope.clone();
    let now = s.clock.now_ms();
    let name = name.to_owned();
    s.store
        .read(move |c| {
            let tx = c.unchecked_transaction()?;
            scope.validate(&tx)?;
            Ok(list(&tx, scope.key(), now)?
                .iter()
                .find(|x| x["state"] == "active" && x["name"] == name)
                .map(|x| {
                    format!(
                        "Conseil validé {name} v{} sans permission supplémentaire. {}",
                        x["id"], x["body"]
                    )
                }))
        })
        .await
}
