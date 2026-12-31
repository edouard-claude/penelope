use super::*;
#[test]
fn reconcile_wal_offline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("v2.db");
    penelope_store::Store::open(&db)?.close();
    let mut target = Connection::open(db)?;
    let src = Connection::open(dir.path().join("v1.db"))?;
    src.execute_batch("pragma journal_mode=WAL")?;
    src.execute_batch(include_str!("fixture.sql"))?;
    assert_eq!(reconcile(&src, &mut target, false)?.added, 8);
    assert!(
        !target
            .prepare("select 1 from sqlite_master where name='v1_import'")?
            .exists([])?
    );
    assert_eq!(reconcile(&src, &mut target, true)?.added, 8);
    assert_eq!(reconcile(&src, &mut target, true)?.identical, 8);
    assert!(!target.prepare("select 1 from schedules")?.exists([])?);
    assert_eq!(
        target.query_row(
            "select count(*) from v1_preview where suspended=1 and owner='v1'",
            [],
            |r| r.get::<_, u32>(0)
        )?,
        5
    );
    src.execute_batch("update schedules set spec='Asia/Bangkok' where id='daily';update mem_entries set text='Projet mardi' where uid='test'")?;
    assert_eq!(reconcile(&src, &mut target, true)?.changed, 2);
    assert!(
        target
            .prepare("select 1 from obs_fts where obs_fts match 'mardi'")?
            .exists([])?
    );
    src.execute_batch("delete from mem_entries")?;
    assert_eq!(reconcile(&src, &mut target, true)?.removed, 1);
    assert!(
        !target
            .prepare("select 1 from readable_observations where source='v1'")?
            .exists([])?
    );
    target.execute_batch("insert into events(session_id,seq,kind,ts,payload,hash,prev_hash) select id,1,'conv.import','2021','{}','test','' from sessions")?;
    src.execute_batch("insert into messages select session_id,2,role,content,sealed,compacted,tokens_est,ts,episode from messages;insert into kv select 'session.project.'||id,'{\"project\":\"Atelier\"}' from sessions;insert into mem_entries values('project','active',null,null,'privé','test');insert into mem_provenance select 'project','2026-01-01',id,'agent',null from sessions;")?;
    assert_eq!(reconcile(&src, &mut target, true)?.continuations, 1);
    assert_eq!(reconcile(&src, &mut target, true)?.added, 0);
    assert!(
        target
            .prepare("select 1 from readable_observations where scope like 'legacy:%'")?
            .exists([])?
    );
    target.execute_batch("update sessions set title='local' where title='Test'")?;
    assert!(reconcile(&src, &mut target, true).is_err());
    assert!(
        target
            .prepare("select 1 from sessions where title='local'")?
            .exists([])?
    );
    Ok(())
}
