"""Régressions sur base éphémère, sans trousseau, réseau ou profil réel."""

import json
import sqlite3
import tempfile
from collections import Counter
from contextlib import closing
from pathlib import Path
from unittest.mock import patch

import port
from credentials import grant
from migrate import files


def tokens():
    temp = {"tokens": {"access_token": "court", "expires_at_ms": 42}}
    assert grant(json.dumps(temp)) is None
    assert grant(json.dumps(temp), durable=True) is None
    with patch("credentials.time.time", return_value=1):
        long = json.dumps(
            {"tokens": {"access_token": "exemple", "expires_at_ms": 315360000000}}
        )
        assert grant(long) is None
        assert grant(long, durable=True) == long
    temp["tokens"]["refresh_token"] = "durable"
    imported = json.loads(grant(json.dumps(temp)))["tokens"]
    assert imported == {
        "access_token": "",
        "expires_at_ms": 1,
        "refresh_token": "durable",
    }


def schedules(src, db, root):
    for c in (src, db):
        c.executescript("""
create table sessions(id,kind,state,tg_chat_id,tg_topic_id);
insert into sessions values ('ancienne','chat','closed',null,null),('nouvelle','chat','active',1,2);
create table schedules(id,kind,state,spec,target,next_run,last_error,alerted_reason);
create table seen_items(schedule_id,item_id);
create table policies(tool,window,window_ref,arg_match,revoked_at);
create table mcp_tools(qualified,server,risk);
""")
    (root / "private").mkdir()
    (root / "private" / "session.db").touch()
    (root / "public.txt").touch()
    with patch.object(Path, "is_mount", lambda p: p.name == "private"):
        assert list(files(root)) == [Path("public.txt")]
    src.executescript("""
insert into mcp_tools values ('lire','ok','read'),('modifier','ok','write');
insert into policies values ('lire','always',null,null,null),('modifier','always',null,null,null),
    ('shell_exec','always',null,null,null),('lire','session','ancienne',null,null),
    ('lire','session','nouvelle',null,1);
insert into schedules values (1,'cron','active','{}','{"origin":{"channel":"telegram","chat_id":1,"topic_id":2},"origin_session":"ancienne"}','2020',null,null),
    (2,'cron','deleted','{}','{}','2020',null,null);
insert into seen_items values (1,'vu'),(2,'oublié');
""")
    with patch.object(port, "SOURCE", root):
        port.routines(src, db, root, Counter())
    assert db.execute(
        "select state,next_run,json_extract(target,'$.origin_session') from schedules"
    ).fetchall() == [("paused", None, "nouvelle")]
    assert db.execute("select * from seen_items").fetchall() == [(1, "vu")]
    assert db.execute("select tool from policies").fetchall() == [("lire",)]
    db.execute("insert into sessions values ('ambigue','chat','active',1,2)")
    with patch.object(port, "SOURCE", root):
        try:
            port.routines(src, db, root, Counter())
        except RuntimeError as exc:
            assert "Origine" in str(exc)
        else:
            raise AssertionError("Destination ambiguë acceptée")


if __name__ == "__main__":
    tokens()
    with (
        tempfile.TemporaryDirectory() as tmp,
        closing(sqlite3.connect(":memory:")) as src,
        closing(sqlite3.connect(":memory:")) as db,
    ):
        src.row_factory = sqlite3.Row
        schedules(src, db, Path(tmp))
    print("OK jetons, autorisations, destinations, doublons et curseurs")
