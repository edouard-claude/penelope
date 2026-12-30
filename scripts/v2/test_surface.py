"""Une note hors ligne ne doit pas remplacer le reçu du dernier message."""

import json
import os
import sqlite3
import tempfile
from pathlib import Path


def test(root):
    os.environ["PENELOPE_HOME"] = str(root)
    import surface

    (root / "data").mkdir()
    with sqlite3.connect(root / surface.DB) as db:
        db.executescript("""
            create table sessions(id, title, kind);
            create table messages(session_id,seq,role,content,sealed);
            insert into sessions values('test','ui-main','chat');
        """)
        for i, role in enumerate(["user", "assistant"], 1):
            content = json.dumps({"blocks": [{"type": "text", "text": role}]})
            db.execute("insert into messages values('test',?,?,?,0)", (i, role, content))
        db.commit()
        surface.init()
        (surface.C / "ui-main").write_text("test")
        with surface.ledger:
            surface.ledger.execute(
                "insert into receipts values('id','ui-main','h','answered',0,null,0)"
            )
        before = surface.projection(db)
        surface.accept(
            dict(
                op="note",
                name="demo",
                id="ui-01234567-1234-1234-1234-123456789012",
                session="ui-main",
                value="Reprise",
            ),
            db,
        )
        after = surface.projection(db)
        assert after["turns"] == before["turns"]
        assert after["notes"] != before["notes"]
        surface.ledger.close()
    print("OK changement de note sans altérer le reçu du dialogue")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        test(Path(folder))
