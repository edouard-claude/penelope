"""Les écarts de migration doivent être expliqués, jamais absorbés en silence."""

import json
import sqlite3
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import cli_probe
import finish
import parity
import preserve
import service


def database():
    db = sqlite3.connect(":memory:")
    db.executescript("""
        create table policies(id primary key, scope, tool, decision, window, window_ref,
            arg_match, hits, revoked_at);
        create table sessions(id,kind,state,tg_chat_id,tg_topic_id);
        insert into sessions values ('a','chat','active',1,2);
        create table mcp_tools(qualified,server,risk,input_schema);
        create table mcp_servers(name,state);
        insert into mcp_servers values ('test','ready');
        insert into mcp_tools values ('mcp__test__edit','test','write','{}');
        create table messages(id);
        """)
    return db


class TestParity(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        self.src, self.dst = database(), database()
        self.addCleanup(self.src.close)
        self.addCleanup(self.dst.close)

    def add(self, idx, tool="shell_exec", args=None, session=None, revoked=None):
        self.src.execute(
            "insert into policies values(?,'tool',?,'auto',?,?,?,?,?)",
            (
                idx,
                tool,
                "session" if session else "always",
                session,
                None if args is None else json.dumps(args),
                10,
                revoked,
            ),
        )

    def run_import(self):
        return parity.policies(self.src, self.dst)

    def test_preserves_filters_without_broadening(self):
        args = {"command": {"$cmd_prefix": "gh"}, "network": True}
        self.add(1, args=args)
        self.add(2, session="a")
        self.add(3, session="b")
        self.add(4, revoked=1)
        self.add(5, tool="git_push")
        self.add(6, args={"command": {"$cmd_prefix": "git push"}, "network": True})
        self.add(7, tool="mcp__test__edit")
        first = self.run_import()
        self.assertEqual(first[0]["compatible"], 3)
        self.assertEqual(first[0]["push_exclu"], 2)
        self.dst.execute("update policies set hits=99 where id=1")
        self.assertEqual(first, self.run_import())
        self.assertEqual(
            [
                tuple(r)
                for r in self.dst.execute(
                    "select id,arg_match,hits from policies order by id"
                )
            ],
            [(1, json.dumps(args), 99), (2, None, 10), (7, None, 10)],
        )
        self.dst.execute("update policies set revoked_at=1 where id=1")
        self.assertEqual(self.run_import()[0]["compatible"], 2)

    def test_scope_and_changed_risk(self):
        self.add(1, session="a")
        self.add(2, tool="mcp__test__edit")
        self.dst.execute("update sessions set tg_topic_id=3")
        self.dst.execute("update mcp_tools set risk='destructive'")
        self.assertEqual(
            self.run_import()[0],
            {"session_terminée_ou_différente": 1, "contrat_modifié": 1},
        )
        self.assertFalse(self.dst.execute("select 1 from policies").fetchall())

    def test_unknown_requires_mapping(self):
        self.add(1, tool="outil_futur")
        with self.assertRaises(RuntimeError):
            self.run_import()
        self.src.execute("create table futur(id)")
        with self.assertRaises(RuntimeError):
            parity.inventory(self.src, self.root)

    def test_separate_profiles(self):
        with (
            patch.object(service, "active", True),
            patch.object(service, "rights", self.root / "marker"),
            patch.object(service, "R", self.root),
        ):
            self.assertIn("shell_exec", service.exclusions())
            service.rights.write_text('{"profile":"workspace-write"}')
            service.rights.chmod(0o600)
            cfg = self.root / "config/config.toml"
            cfg.parent.mkdir()
            cfg.write_text(
                '[sandbox]\ndefault_profile="workspace-write"\nshell_network=false'
            )
            self.assertNotIn("shell_exec", service.exclusions())
            self.assertIn("git_push", service.exclusions())
            cfg.write_text('[sandbox]\ndefault_profile="full"\nshell_network=true')
            with self.assertRaises(RuntimeError):
                service.exclusions()

    def test_final_gate(self):
        marker = self.root / "marker"
        marker.write_text('{"parité":{"règles":{}}}')
        with (
            patch.object(finish, "MARKER", marker),
            patch.object(finish, "verify") as check,
            patch.object(finish, "diagnostics", return_value=["gh"]),
            patch.object(finish, "apply") as apply,
            patch("builtins.print"),
        ):
            with self.assertRaises(SystemExit) as code:
                finish.complete()
            self.assertEqual(code.exception.code, 2)
            check.assert_called_once()
            apply.assert_not_called()

    def test_cli_requires_a_real_account(self):
        import subprocess

        for rc, body, ok in [
            (0, b'{"id":42}', True),
            (0, b"<html>", False),
            (1, b'{"id":42}', False),
            (0, b"{}", False),
        ]:
            with patch(
                "cli_probe.subprocess.run",
                return_value=subprocess.CompletedProcess([], rc, body),
            ):
                self.assertEqual(cli_probe.user("gh", {}), ok)
        with (
            self.assertRaises(ValueError),
            cli_probe.route({}, {"host": "example.invalid", "node": "127.0.0.1"}),
        ):
            self.fail("Destination invalide acceptée")

    def test_full_requires_verified_network_guard(self):
        import hashlib

        marker = self.root / "rights"
        binary = self.root / "bin"
        binary.write_bytes(b"version verifiee")
        cfg = self.root / "config/config.toml"
        cfg.parent.mkdir()
        cfg.write_text('[sandbox]\ndefault_profile="full"\nshell_network=false')
        marker.write_text(
            json.dumps(
                {
                    "profile": "full",
                    "network_guard": hashlib.sha256(binary.read_bytes()).hexdigest(),
                }
            )
        )
        marker.chmod(0o600)
        with (
            patch.object(service, "active", True),
            patch.object(service, "rights", marker),
            patch.object(service, "R", self.root),
            patch.object(service, "BIN", binary),
        ):
            self.assertNotIn("shell_exec", service.exclusions())
            self.assertIn(
                str(service.V), service.shell_environment()["PENELOPE_SHELL_PROTECT"]
            )
            binary.write_bytes(b"autre")
            with self.assertRaises(RuntimeError):
                service.exclusions()

    def test_files_and_archive(self):
        source = self.root / "source"
        work = source / "workspace"
        work.mkdir(parents=True)
        (work / "a.md").write_text("exemple")
        (work / "lien").symlink_to(work / "a.md")
        (work / "oauth.txt").write_text("exemple")
        dest = self.root / "dst"
        self.assertEqual(parity.workfiles(source, dest)["workspace"], 1)
        self.assertEqual(parity.workfiles(source, dest)["workspace"], 1)
        self.assertFalse((dest / "workspace/lien").exists())
        with sqlite3.connect(source / "penelope.db") as conn:
            self.src.backup(conn)
        conn.close()
        out = self.root / "profile"
        preserve.snapshot(source, out)
        self.assertEqual(preserve.verify(out)["files"], 3)
        (out / "workspace/a.md").write_text("modifié")
        with self.assertRaises(RuntimeError):
            preserve.verify(out)


if __name__ == "__main__":
    unittest.main()
