use super::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub details: Value,
    pub archived: bool,
    pub revision: i64,
}
pub enum Change {
    Rename(String),
    Describe(Value),
    Archive,
    Restore,
    Delete,
}

pub(super) fn active(c: &Connection, session: &str) -> Result<Scope> {
    let binding = kv_get(c, &format!("session.project.{session}"))?;
    let v: Value = binding
        .as_deref()
        .map(serde_json::from_str)
        .transpose()?
        .unwrap_or_default();
    let key = if v["how"] == "registre" {
        let id = v["project"]
            .as_str()
            .ok_or_else(|| StoreError::other("projet absent"))?;
        ensure(
            c.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_projects WHERE id=? AND NOT archived)",
                [id],
                |r| r.get(0),
            )?,
            "projet archivé",
        )?;
        format!("p:{id}")
    } else if v["project"].is_string() {
        // Un titre ou un ancien slug n'accorde aucun accès à une autre conversation.
        format!("legacy:{session}")
    } else {
        "owner".into()
    };
    Ok(Scope {
        key,
        session: session.into(),
        binding,
    })
}

fn attach(tx: &Transaction<'_>, sid: &str, id: Option<&str>) -> Result<EventDraft> {
    ensure(
        !tx.query_row("SELECT EXISTS(SELECT 1 FROM turn_queue WHERE session_id=? AND state IN ('pending','leased'))", [sid], |r| r.get(0))?,
        "tour actif, attendre sa fin",
    )?;
    if let Some(raw) = kv_get(tx, &format!("mission.{sid}"))? {
        let mission: Value = serde_json::from_str(&raw)?;
        ensure(
            !matches!(
                mission["state"].as_str(),
                Some("running" | "waiting" | "reported")
            ),
            "mission en cours",
        )?;
    }
    let floor: i64 = tx.query_row(
        "SELECT coalesce(max(seq),0) FROM messages WHERE session_id=?",
        [sid],
        |r| r.get(0),
    )?;
    kv_set(tx, &format!("project.floor.{sid}"), &floor.to_string())?;
    tx.execute("UPDATE sessions SET metadata=json_remove(metadata,'$.notes_file'),episode_seq=episode_seq+1 WHERE id=?", [sid])?;
    let how = if id.is_some() {
        "registre"
    } else {
        "explicite"
    };
    let binding = json!({"project":id,"how":how,"generation":Ulid::new().to_string()});
    kv_set(tx, &format!("session.project.{sid}"), &binding.to_string())?;
    tx.execute(
        "DELETE FROM kv WHERE instr(k,?1)=1",
        [format!("t2.snapshot.{sid}.")],
    )?;
    bump(tx)?;
    Ok(EventDraft::new("session.project", binding).session(sid))
}

impl Personal {
    pub async fn projects(&self) -> Result<Vec<Project>> {
        self.store
            .read(|c| {
                let mut st = c.prepare("SELECT id,name,details,archived,revision FROM personal_projects ORDER BY archived,name,id")?;
                let mut rows = st.query([])?;
                let mut out = vec![];
                while let Some(r) = rows.next()? {
                    out.push(Project {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        details: serde_json::from_str(&r.get::<_, String>(2)?)?,
                        archived: r.get(3)?,
                        revision: r.get(4)?,
                    });
                }
                Ok(out)
            })
            .await
    }
    pub async fn create(&self, name: &str) -> Result<String> {
        ensure(clean(name, 120), "nom invalide")?;
        let (id, name) = (Ulid::new().to_string().to_lowercase(), name.to_owned());
        self.events
            .commit_with_events(move |tx| {
                tx.execute(
                    "INSERT INTO personal_projects(id,name) VALUES(?,?)",
                    params![id, name],
                )?;
                Ok((
                    id.clone(),
                    vec![EventDraft::new("project.created", json!({"id":id}))],
                ))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
    pub async fn bind(&self, scope: &Scope, id: Option<&str>) -> Result<()> {
        let (scope, id) = (scope.clone(), id.map(String::from));
        self.events
            .commit_with_events(move |tx| {
                scope.validate(tx)?;
                if let Some(p) = &id {
                    ensure(
                        tx.query_row("SELECT EXISTS(SELECT 1 FROM personal_projects WHERE id=? AND NOT archived)", [p], |r| r.get(0))?,
                        "projet non accessible",
                    )?;
                }
                let draft = attach(tx, &scope.session, id.as_deref())?;
                Ok(((), vec![draft]))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
    pub async fn change(&self, id: &str, revision: i64, change: Change) -> Result<()> {
        let id = id.to_owned();
        self.events
            .commit_with_events(move |tx| {
                let archived: bool =
                    tx.query_row("SELECT archived FROM personal_projects WHERE id=? AND revision=?", params![id, revision], |r| r.get(0))?;
                let mut events = vec![];
                let kind = match change {
                    Change::Rename(name) => {
                        ensure(clean(&name, 120), "nom invalide")?;
                        tx.execute(
                            "UPDATE personal_projects SET name=? WHERE id=?",
                            params![name, id],
                        )?;
                        "renamed"
                    }
                    Change::Describe(details) => {
                        ensure(
                            details.is_object() && clean(&details.to_string(), 2048),
                            "métadonnées invalides",
                        )?;
                        tx.execute(
                            "UPDATE personal_projects SET details=? WHERE id=?",
                            params![details.to_string(), id],
                        )?;
                        "updated"
                    }
                    Change::Archive => {
                        let sids = tx
                            .prepare("SELECT substr(k,17) FROM kv WHERE k GLOB 'session.project.*' AND json_valid(v) AND json_extract(v,'$.how')='registre' AND json_extract(v,'$.project')=?")?
                            .query_map([&id], |r| r.get::<_, String>(0))?
                            .collect::<std::result::Result<Vec<_>, _>>()?;
                        for sid in sids {
                            events.push(attach(tx, &sid, None)?);
                        }
                        tx.execute("UPDATE personal_projects SET archived=1 WHERE id=?", [&id])?;
                        "archived"
                    }
                    Change::Restore => {
                        tx.execute("UPDATE personal_projects SET archived=0 WHERE id=?", [&id])?;
                        "restored"
                    }
                    Change::Delete => {
                        ensure(archived, "archiver avant suppression")?;
                        let key = format!("p:{id}");
                        mark_scope(tx, &key)?;
                        tx.execute("DELETE FROM personal_sources WHERE scope=?1 OR instr(scope,?1||'/')=1", [key])?;
                        tx.execute("DELETE FROM personal_projects WHERE id=?", [&id])?;
                        "deleted"
                    }
                };
                tx.execute("UPDATE personal_projects SET revision=revision+1 WHERE id=?", [&id])?;
                bump(tx)?;
                events.push(EventDraft::new(
                    format!("project.{kind}"),
                    json!({"id":id,"revision":revision}),
                ));
                Ok(((), events))
            })
            .await
            .map_err(|e| StoreError::other(e.to_string()))
    }
}
