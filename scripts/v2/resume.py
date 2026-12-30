"""Réarmer une seule fois les planifications transférées. Aucun run_now."""

import contextlib
import os
import sqlite3
import subprocess
import sys
from pathlib import Path

base = Path.home() / ".local/penelope-v2"
sys.path.append(str(base))
import migrate
import service
import telegram
import transfer
from port import require


def checks(c):
    migrate.check(c)
    transfer.idle(c)
    require(
        c.execute("select scope from autonomy_stops").fetchall() == [("*",)],
        "Périmètre suspendu différent",
    )
    require(
        not c.execute(
            "select 1 from watches union all select 1 from schedules where state='active'"
        ).fetchone(),
        "Autre tâche active",
    )
    require(
        c.execute("""select count(*) from schedules join sessions on
        json_extract(target,'$.origin_session')=sessions.id and json_extract(target,'$.origin.chat_id')=tg_chat_id
        and json_extract(target,'$.origin.topic_id') is tg_topic_id
        where sessions.state='active' and schedules.state='paused' and next_run is null""").fetchone()[
            0
        ]
        == 10,
        "Fils à revoir",
    )
    require(
        c.execute("select count(*) from schedules where state='paused'").fetchone()[0]
        == 10,
        "Tâche imprévue",
    )
    require(
        not c.execute(
            "select 1 from policies p left join mcp_tools t on t.qualified=p.tool where p.revoked_at is null and t.risk is not 'read'"
        ).fetchone(),
        "Droits à revoir",
    )
    require(
        not c.execute(
            "select 1 from skills where not valid or instr(allowed_tools,'shell_exec')"
        ).fetchone(),
        "Compétence à revoir",
    )
    require(
        not c.execute("""select 1 from schedules s where s.kind='mcp_poll' and s.state='paused'
      and not exists (select 1 from mcp_tools t where t.server=json_extract(s.spec,'$.server')
        and t.name=json_extract(s.spec,'$.tool') and t.risk='read')""").fetchone(),
        "Sonde non disponible",
    )
    require(
        c.execute("select count(*) from seen_items").fetchone()[0] == 30,
        "Curseurs à rapprocher",
    )


def resume(marker):
    os.umask(0o077)
    service.guard()
    require(service.active and telegram.exclusive(), "Transfert requis")
    db = service.R / migrate.DB
    with contextlib.closing(migrate.connect(db)) as c:
        checks(c)

    def cycle(op):
        subprocess.run(
            [base / "service.py", op, "daemon", "surface"], check=True, timeout=250
        )

    cycle("stop")
    try:
        require(telegram.exclusive(), "V1 active")
        snap = migrate.backup(service.R, base / "backups")
        print("Avant reprise", snap.name, flush=True)
        with contextlib.closing(sqlite3.connect(db)) as c, c:
            c.execute("begin immediate")
            checks(c)
            require(
                c.execute(
                    "delete from autonomy_stops where scope='*' and since_ms=?",
                    (marker,),
                ).rowcount
                == 1,
                "Arrêt modifié",
            )
            require(
                c.execute(
                    "update schedules set state='active' where state='paused' and next_run is null"
                ).rowcount
                == 10,
                "Tâches modifiées",
            )
            migrate.check(c)
    finally:
        cycle("start")


if __name__ == "__main__":
    resume(int(sys.argv[1]))
