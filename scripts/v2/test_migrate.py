"""Régression sur deux bases synthétiques. Aucune ouverture du profil V1."""

import os
import sqlite3
import sys
import tempfile
from pathlib import Path

from migrate import (
    DB,
    GROUPS,
    backup,
    reconcile,
    restore,
    rollback,
    snapshot,
    verify,
)


def test(root):
    src = sqlite3.connect(":memory:")
    src.row_factory = sqlite3.Row
    src.executescript("""
    create table schema_migrations(version);
    insert into schema_migrations values ('0032_memory_evidence');
    create table schedules(id,kind,spec,target,state,last_run,next_run,runs);
    insert into schedules values ('daily','cron','08:00 Europe/Paris','notify','active','2020','2021',1),
      ('paused','watch_file','UTC','notify','paused',null,null,0);
    create table kv(k,v);
    insert into kv values('mission.example','{"state":"running"}');
    create table effects(id,kind,state,attempts,created_at,updated_at);
    insert into effects values ('one','notify','completed',1,'2021','2021'),('two','send','unknown',1,'2021','2021');
    create table workflow_runs(id,state,started_at,finished_at);
    create table mcp_servers(name,transport,state,tool_count,calls);
    create table approval_requests(id,kind,risk,state,created_at,decided_at);
    create table policies(id,scope,decision,created_at,hits,revoked_at);
    create table skills(name,version,body_hash,updated_at,valid);
    create table sessions(id,kind,title,created_at,updated_at,parent_id,state,closed_at,tg_topic_id);
    insert into sessions values ('s_01234567890123456789012345','chat','Test','2021','2021',null,'active',null,null);
    create table messages(session_id,seq,role,content,sealed,compacted,tokens_est,ts,episode);
    insert into messages select id,1,'user','{"blocks":[{"type":"text","text":"Test"}]}',0,0,1,'2021',0 from sessions;
    create table mem_entries(uid,statut,retired_at,projet,text,slug);
    insert into mem_entries values ('test','active',null,null,'Projet lundi','abc'),('deleted','active',1,null,'oublié','xyz');
    create table mem_provenance(uid,observed_at,session_id,origin,supersedes_uid);
    insert into mem_provenance select uid,'2021-01-01T00:00:00Z',null,'agent',null from mem_entries;
    """)
    with tempfile.TemporaryDirectory() as t:
        base = Path(t).resolve()
        temp = base / "test"
        temp.mkdir(mode=0o700)
        (temp / ".penelope-v2").write_bytes(b"2\n")
        (temp / "data").mkdir()
        c = snapshot(root / DB)
        db = sqlite3.connect(temp / DB)
        c.backup(db)
        db.close()
        before = backup(temp, base)
        pid = os.fork()
        if not pid:
            reconcile(
                src,
                sqlite3.connect(temp / DB),
                GROUPS,
                interrupt=lambda _: os._exit(42),
            )
            os._exit(1)
        assert os.waitpid(pid, 0)[1] == 42 * 256
        db = sqlite3.connect(temp / DB)
        assert not db.execute(
            "select 1 from sqlite_master where name='v1_import'"
        ).fetchone()
        run = lambda: reconcile(src, db, GROUPS)
        first = run()
        assert first["added"] == 8 and first["observations"] == 1
        assert run()["identical"] == 8
        assert not db.execute("select 1 from schedules").fetchone()
        assert (
            db.execute(
                "select count(*) from v1_preview where suspended=1 and owner='v1'"
            ).fetchone()[0]
            == 5
        )
        src.execute("update schedules set spec='Asia/Bangkok' where id='daily'")
        src.execute("update mem_entries set text='Projet mardi' where uid='test'")
        assert run()["changed"] == 2
        assert (
            db.execute(
                "select count(*) from obs_fts where obs_fts match 'mardi'"
            ).fetchone()[0]
            == 1
        )
        db.execute("update sessions set title='nouveau' where title='Test'")
        db.commit()
        src.execute("update sessions set title='ancien'")
        assert run()["conflicts"] == 1
        assert (
            db.execute(
                "select count(*) from sessions where title='nouveau'"
            ).fetchone()[0]
            == 1
        )
        src.execute("delete from mem_entries")
        assert run()["removed"] == 1
        assert not db.execute(
            "select 1 from readable_observations where source='v1'"
        ).fetchone()
        db.execute("update messages set sealed=1")
        db.execute(
            "insert into events(session_id,seq,kind,ts,payload,hash,prev_hash) select id,1,'conv.import','2021','{}','test','' from sessions"
        )
        db.commit()
        src.execute(
            "insert into messages select session_id,2,role,content,sealed,compacted,tokens_est,ts,episode from messages"
        )
        assert run()["continuations"] == 1
        assert run()["added"] == 0
        sid = src.execute("select id from sessions").fetchone()[0]
        src.execute(
            "insert into kv values(?,?)",
            ("session.project." + sid, '{"how":"sujet","project":"Atelier"}'),
        )
        src.execute(
            "insert into mem_entries values('project','active',null,null,'privé','périmètre')"
        )
        src.execute(
            "insert into mem_provenance values('project','2026-01-01',?,'agent',null)",
            (sid,),
        )
        result = run()
        assert (
            db.execute("select name from personal_projects").fetchone()[0] == "Atelier"
        )
        assert result["projects"] == result["bindings"] == result["scoped"] == 1
        assert (
            db.execute("select scope from readable_observations").fetchone()[0]
            == "legacy:" + sid
        )
        assert not db.execute(
            "select 1 from readable_observations where scope='owner'"
        ).fetchone()
        assert run()["added"] == 0
        db.execute("update kv set v='{}' where k=?", ("session.project." + sid,))
        db.commit()
        assert run()["conflicts"] == result["conflicts"] + 1
        db.close()
        restored = restore(before, base)
        assert (
            not snapshot(restored / DB)
            .execute("select 1 from sqlite_master where name='v1_import'")
            .fetchone()
        )
        old = rollback(temp, before, base)
        assert (
            snapshot(old / DB).execute("select count(*) from v1_import").fetchone()[0]
            == 13
        )
        assert (
            not snapshot(temp / DB)
            .execute("select 1 from sqlite_master where name='v1_import'")
            .fetchone()
        )
        (before / "profile" / ".penelope-v2").write_text("bad")
        try:
            verify(before)
        except ValueError:
            pass
        else:
            raise AssertionError()
        print(
            "OK interruption, reprise, différentiel, fuseau, conflit, suppression, isolation, intégrité, restauration et détection de modification"
        )


if __name__ == "__main__":
    os.umask(0o077)
    test(Path(sys.argv[1]))
