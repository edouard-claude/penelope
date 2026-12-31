use super::*;
impl Import<'_> {
    pub(super) fn rows(&mut self, src: &Connection) -> Result<()> {
        let secret = regex::Regex::new(include_str!("redact.regex").trim())?;
        let sid = regex::Regex::new("^s_[A-Za-z0-9]{26}$")?;
        let clean = |s: &str| !s.trim().is_empty() && s.len() <= 1 << 20 && !secret.is_match(s);
        let mut scoped = HashSet::new();
        let mut sessions=src.prepare("select id,title,created_at,updated_at,parent_id,state,closed_at,(select v from kv where k='session.project.'||sessions.id) from sessions where kind='chat' order by created_at")?;
        let mut messages=src.prepare("select seq,role,content,tokens_est,ts,episode from messages where session_id=? and role in ('user','assistant') and sealed<>2 and not compacted and length(content)<=2097152 order by seq")?;
        let mut cursor = sessions.query([])?;
        while let Some(row) = cursor.next()? {
            let id = row.get::<_, String>(0)?;
            ensure!(sid.is_match(&id));
            let field = |i: usize| row.get::<_, Option<String>>(i);
            let title = field(1)?
                .filter(|s| clean(s))
                .unwrap_or_else(|| "Archive V1".into());
            let bound = field(7)?;
            if bound.is_some() {
                scoped.insert(id.clone());
            }
            let accepted=self.put("sessions",json!(id),json!({"id":id,"kind":"chat","title":title,"created_at":field(2)?,"updated_at":field(3)?,"parent_id":field(4)?,"state":field(5)?,"closed_at":field(6)?}))?;
            if !accepted {
                continue;
            }
            if let Some(raw) = bound {
                let data: Value = serde_json::from_str(&raw)?;
                let name = data["project"]
                    .as_str()
                    .filter(|s| {
                        clean(s) && s.chars().count() <= 120 && !s.chars().any(char::is_control)
                    })
                    .map_or_else(
                        || format!("Archive {}", &digest(json!(id))[..12]),
                        str::to_owned,
                    );
                let how = data["how"]
                    .as_str()
                    .filter(|s| matches!(*s, "sujet" | "titre" | "message" | "explicite"))
                    .unwrap_or("archive");
                let pid = format!("0{}", &digest(json!(["legacy-project", name]))[..25]);
                self.put("projects", json!(name), json!({"id":pid,"name":name}))?;
                self.put("bindings",json!(id),json!({"k":format!("session.project.{id}"),"v":json!({"how":how,"project":name}).to_string()}))?;
            }
            let mut stream = messages.query([&id])?;
            while let Some(m) = stream.next()? {
                let seq = m.get::<_, i64>(0)?;
                let content: Value = serde_json::from_str(&m.get::<_, String>(2)?)?;
                let text = content["blocks"]
                    .as_array()
                    .context("Message")?
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                if !clean(&text) {
                    self.counts.excluded += 1;
                    continue;
                }
                self.put("messages",json!([id,seq]),json!({"session_id":id,"seq":seq,"role":m.get::<_,String>(1)?,"text":text,"tokens_est":m.get::<_,i64>(3)?,"ts":m.get::<_,String>(4)?,"episode":m.get::<_,i64>(5)?}))?;
            }
        }
        let mut memory=src.prepare("select e.uid,e.text,e.slug,p.session_id,cast(unixepoch(p.observed_at,'subsec')*1000 as integer) from mem_entries e join mem_provenance p using(uid) where e.retired_at is null and e.statut='active' and coalesce(e.projet,'')='' and not exists(select 1 from mem_provenance n where n.supersedes_uid=e.uid)")?;
        let mut cursor = memory.query([])?;
        while let Some(row) = cursor.next()? {
            let uid = row.get::<_, String>(0)?;
            let text = row.get::<_, String>(1)?;
            if !clean(&text) {
                self.counts.excluded += 1;
                continue;
            }
            let session = row.get::<_, Option<String>>(3)?;
            let scope = session
                .as_ref()
                .filter(|s| scoped.contains(*s))
                .map_or_else(|| "owner".into(), |s| format!("legacy:{s}"));
            self.put("observations",json!(uid),json!({"scope":scope,"source":"v1","account":"local","conversation":digest(json!(session)),"reference":digest(json!(uid)),"version":digest(json!(text)),"origin":"external","category":"fact","entity":digest(json!(row.get::<_,String>(2)?)),"observed_ms":row.get::<_,i64>(4)?,"confidence":40,"excerpt":text,"state":"fresh"}))?;
        }
        for (kind, sql) in [
            (
                "schedules",
                "select id,json_object('kind',kind,'state',state,'last_run',last_run,'next_run',next_run,'runs',runs,'spec',spec,'target',target) from schedules where state!='deleted'",
            ),
            (
                "missions",
                "select k,json_object('state',json_extract(v,'$.state'),'deadline',json_extract(v,'$.deadline')) from kv where k like 'mission.%' and json_valid(v)",
            ),
            (
                "rules",
                "select id,json_object('scope',scope,'decision',decision,'created_at',created_at) from policies where revoked_at is null",
            ),
            (
                "effects",
                "select id,json_object('kind',kind,'state',state,'attempts',attempts,'updated_at',updated_at) from effects",
            ),
            (
                "runs",
                "select id,json_object('state',state,'started_at',started_at) from workflow_runs",
            ),
            (
                "approvals",
                "select id,json_object('kind',kind,'risk',risk,'state',state) from approval_requests",
            ),
            (
                "skills",
                "select name,json_object('version',version,'body_hash',body_hash) from skills where valid",
            ),
            (
                "connectors",
                "select name,json_object('transport',transport,'state',state) from mcp_servers",
            ),
        ] {
            let mut stmt = src.prepare(sql)?;
            let mut cursor = stmt.query([])?;
            while let Some(r) = cursor.next()? {
                let id = match r.get_ref(0)? {
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Text(s) => json!(std::str::from_utf8(s)?),
                    _ => anyhow::bail!("Identifiant invalide"),
                };
                let mut data: Value = serde_json::from_str(&r.get::<_, String>(1)?)?;
                if kind == "schedules" {
                    for key in ["target", "spec"] {
                        data[key] = json!({"fingerprint":digest(data[key].take())});
                    }
                }
                if !matches!(kind, "skills" | "schedules") && secret.is_match(&data.to_string()) {
                    self.counts.excluded += 1;
                    continue;
                }
                self.put(kind, id, data)?;
            }
        }
        Ok(())
    }
}
