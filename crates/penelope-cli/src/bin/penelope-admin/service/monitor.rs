//! Passive aggregate sampling. Never read conversation text, log bodies or provider credentials.
use super::*;

// Each schedule run owns a session. A resume supersedes the pending approval.
fn schedule_progress(db: &Connection, since: i64, until: i64) -> Result<Value> {
    let sql = "with runs as (
        select json_extract(payload,'$.state') as state,
               json_extract(payload,'$.resumed') as resumed,
               row_number() over (partition by session_id order by seq desc) as position
        from events where kind='schedule.progress' and session_id is not null
          and unixepoch(ts) between ?1 and ?2
    ) select count(*) filter(where state='awaiting_approval'),
             count(*) filter(where resumed=1),
             count(*) filter(where state='completed'),
             count(*) filter(where state='failed')
      from runs where position=1";
    Ok(db.query_row(sql, [since, until], |r| {
        Ok(
            json!({"awaiting_approval":r.get::<_,i64>(0)?, "resumed":r.get::<_,i64>(1)?,
                  "completed":r.get::<_,i64>(2)?, "failed":r.get::<_,i64>(3)?}),
        )
    })?)
}

fn activity(db: &Connection, since: i64, until: i64) -> Result<Value> {
    let mut data = json!({"schedule_progress": schedule_progress(db, since, until)?});
    for (name, table, expr) in [
        ("queued", "turn_queue", "state='pending'"),
        ("running", "turn_queue", "state='leased'"),
        (
            "inflight",
            "llm_requests",
            "state in ('planned','dispatching','response_started')",
        ),
        ("approvals", "approval_requests", "state='pending'"),
        ("active", "schedules", "state='active'"),
        ("missions", "kv", "k like 'mission.%'"),
        ("auth", "mcp_servers", "state='auth_required'"),
        (
            "failed",
            "llm_requests",
            "state='failed' and unixepoch(updated_at) between ?1 and ?2",
        ),
        (
            "aborted",
            "events",
            "kind='turn.finished' and unixepoch(ts) between ?1 and ?2 and json_extract(payload,'$.reason')='loop_aborted'",
        ),
        ("runs", "schedules", "unixepoch(last_run) between ?1 and ?2"),
    ] {
        let mut stmt = db.prepare(&format!("select count(*) from {table} where {expr}"))?;
        let args = [&since, &until];
        data[name] = json!(stmt.query_row(
            penelope_store::rusqlite::params_from_iter(&args[..stmt.parameter_count()]),
            |r| r.get::<_, i64>(0)
        )?);
    }
    let mut stmt=db.prepare("select round(max(0,(julianday(updated_at)-julianday(created_at))*86400000)) from llm_requests where state='completed' and model like 'local:%' and unixepoch(updated_at) between ? and ? order by updated_at desc limit 4096")?;
    let mut times = stmt
        .query_map([since, until], |r| r.get::<_, f64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    times.sort_by(f64::total_cmp);
    data["completed"] = json!(times.len());
    for q in [50, 95, 100] {
        data[format!("p{q}_ms")] =
            json!(times.get((times.len() * q).div_ceil(100).saturating_sub(1)));
    }
    Ok(data)
}
async fn sample(app: &Installation, now: i64) -> Result<Value> {
    let mut row = json!({"native":true,"time":now,"services":{},"errors":[],"mode":app.cfg["models"]["routing"]["hybrid"]["mode"]});
    let mut errors = vec![];
    for job in app.jobs() {
        let pid = session::pid(&label(job)).await?;
        let mut svc = json!({"running":pid.is_some(),"ready":app.ready(job).await});
        if let Some(pid) = pid
            && let Ok(bytes) = checked(
                Command::new("/bin/ps").args(["-p", &pid.to_string(), "-o", "rss=,%cpu="]),
                3,
            )
            .await
        {
            let out = String::from_utf8_lossy(&bytes);
            let mut fields = out.split_whitespace();
            svc["rss_kib"] = json!(fields.next().and_then(|s| s.parse::<u64>().ok()));
            svc["cpu_pct"] = json!(fields.next().and_then(|s| s.parse::<f64>().ok()));
        }
        if svc["ready"] != true {
            errors.push(job)
        }
        row["services"][job] = svc;
    }
    for (key, name) in [
        ("pressure", "kern.memorystatus_vm_pressure_level"),
        ("swap", "vm.swapusage"),
        ("pages_out", "vm.page_pageouts"),
    ] {
        if let Ok(bytes) = checked(Command::new("/usr/sbin/sysctl").args(["-n", name]), 3).await {
            row[key] = json!(String::from_utf8_lossy(&bytes).trim());
        }
    }
    if app.bot {
        let poll = document(&app.base.join("telegram/getUpdates.json")).unwrap_or_default();
        row["telegram_ok"] = json!(
            poll["status"] == 200
                && poll["at"]
                    .as_i64()
                    .is_some_and(|ts| ts <= now && ts > now - 120)
        );
        if row["telegram_ok"] != true {
            errors.push("poll")
        }
    }
    match read_database(&app.root.join(DB)).and_then(|db| activity(&db, now - 599, now)) {
        Ok(metrics) => row["queue"] = metrics,
        Err(_) => errors.push("database"),
    }
    row["sensors"] = json!(tokio::task::spawn_blocking(penelope_platform::sensors::sample).await?);
    row["errors"] = json!(errors);
    Ok(row)
}
fn save(db: &mut Connection, now: i64, row: &Value) -> Result<()> {
    let tx = db.transaction()?;
    tx.execute_batch(
        "create table if not exists sample(ts integer primary key,metrics text not null)",
    )?;
    tx.execute(
        "insert or replace into sample values (?,?)",
        (now, row.to_string()),
    )?;
    tx.execute("delete from sample where ts<?1 or ts<(select ts from sample order by ts desc limit 1 offset 4095)",[now-14*86400])?;
    tx.commit()?;
    Ok(())
}
pub(super) async fn run(app: &Installation, op: &str, args: &[String]) -> Result<()> {
    let dir = app.home.join(".local/penelope-v2-monitor");
    if !dir.try_exists()? {
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    private(&dir)?;
    let path = dir.join("metrics.sqlite");
    ensure!(!path.is_symlink());
    let now = i64::try_from(std::time::UNIX_EPOCH.elapsed()?.as_secs())?;
    if op == "sample" {
        let row = sample(app, now).await?;
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(3))?;
        save(&mut db, now, &row)?;
        println!("{row}");
        ensure!(row["queue"].is_object(), "Mesures SQL indisponibles");
    } else {
        let hours = args
            .first()
            .map(|s| s.parse::<i64>())
            .transpose()?
            .unwrap_or(24);
        ensure!(args.len() <= 1 && (1..=336).contains(&hours));
        let from = now - 3600 * hours;
        let db = read_database(&path)?;
        let (count,errors,peak):(i64,i64,Option<i64>)=db.query_row("select count(*),coalesce(sum(json_array_length(metrics,'$.errors')),0),max(json_extract(metrics,'$.services.daemon.rss_kib')) from sample where ts between ? and ?",[from,now],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        let metrics = activity(&read_database(&app.root.join(DB))?, from, now)?;
        let peaks: String = db.query_row(
            "SELECT json_object('cpu_c',max(json_extract(metrics,'$.sensors.cpu_c')),
              'gpu_c',max(json_extract(metrics,'$.sensors.gpu_c')), 'fan_rpm',max(f.value))
              FROM sample LEFT JOIN json_each(metrics,'$.sensors.fans_rpm') f WHERE ts BETWEEN ? AND ?",
            [from,now],|r|r.get(0))?;
        let report = format!(
            "# V2 · {hours} h\n\n{count} mesures, {errors} alertes. Pic RSS du daemon en Kio {peak:?}. Pics des capteurs {peaks}.\n\n{metrics:#}\n"
        );
        replace(&dir.join("rapport.md"), report.as_bytes())?;
        print!("{report}");
    }
    Ok(())
}
#[test]
fn resume_replaces_wait_and_counts_the_verified_outcome_once() -> Result<()> {
    let db = Connection::open_in_memory()?;
    db.execute_batch("create table events(session_id,seq,kind,ts,payload)")?;
    for (sid, seq, state) in [
        ("a", 1, "awaiting_approval"),
        ("a", 2, "completed"),
        ("b", 1, "awaiting_approval"),
        ("c", 1, "failed"),
    ] {
        db.execute(
            "insert into events values(?1,?2,'schedule.progress',datetime(?2,'unixepoch'),?3)",
            penelope_store::rusqlite::params![
                sid,
                seq,
                json!({"state":state,"resumed":seq==2}).to_string()
            ],
        )?;
    }
    assert_eq!(schedule_progress(&db, 0, 1)?["awaiting_approval"], 2);
    assert_eq!(
        schedule_progress(&db, 0, 2)?,
        json!({"awaiting_approval":1,"resumed":1,"completed":1,"failed":1})
    );
    Ok(())
}

#[test]
fn bounded_samples_and_replays() {
    let mut db = Connection::open_in_memory().unwrap();
    for n in [1, 2, 2000000, 2000000] {
        save(&mut db, n, &json!({})).unwrap();
    }
    assert_eq!(
        db.query_row("select count(*) from sample", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
}
