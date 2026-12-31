import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import install_monitor
import monitor


class Observation(unittest.TestCase):
    def test_morning_uses_machine_time(self):
        import datetime as dt

        for hour, minute, expected in [(6, 19, False), (6, 20, True), (8, 29, True), (8, 30, False)]:
            stamp = dt.datetime(2026, 7, 1, hour, minute).timestamp()
            self.assertEqual(monitor.morning(stamp), expected)
            self.assertEqual(monitor.local_time(stamp), f"01/07 {hour:02} h {minute:02}")

    def test_install_private(self):
        with (
            tempfile.TemporaryDirectory() as td,
            patch.object(install_monitor, "HERE", Path(td).resolve()),
            patch.object(install_monitor, "AGENT", Path(td).resolve() / "agent.plist"),
            patch.object(install_monitor.subprocess, "run") as call,
        ):
            call.return_value.returncode = 0
            install_monitor.install()
            install_monitor.install()
            target = install_monitor.HERE / "monitor.py"
            self.assertEqual(target.read_bytes(), Path(monitor.__file__).read_bytes())
            target.write_text("personnalisé")
            with self.assertRaises(ValueError):
                install_monitor.install()
            self.assertEqual(target.read_text(), "personnalisé")

    def test_cpu(self):
        self.assertEqual(monitor.cpu_pct([100, 0, 200, 0], [103, 1, 206, 0]), 40.0)
        self.assertEqual(monitor.cpu_pct([2**32 - 1, 0, 0, 0], [0, 0, 3, 0]), 25.0)
        self.assertIsNone(monitor.cpu_pct([1] * 4, [1] * 4))

    def test_logs(self):
        with (
            tempfile.TemporaryDirectory() as t,
            patch.object(monitor, "BASE", Path(t)),
            patch.object(monitor, "PROFILE", Path(t)),
        ):
            folder = Path(t) / "logs"
            folder.mkdir()
            src = folder / "penelope-2026-12-31.jsonl"
            src.write_text('{"level":"WARN"}\n')
            mlx = folder / "mlx.log"
            mlx.touch()
            pointers, first = monitor.logs({}, 0)
            self.assertEqual(first["warnings"], 0)
            with src.open("a") as f:
                f.write(
                    '{"level":"ERROR","target":"penelope_ops::backup","fields":{"message":"NE_PAS_COPIER"}}\n{"level":"W'
                )
            mlx.write_text("Traceback (most recent call last)\nMemoryError\n")
            pointers, second = monitor.logs(pointers, 1)
            self.assertEqual(
                (
                    second["errors"],
                    second["backup_errors"],
                    second["model_errors"],
                    second["mlx_trace"],
                    second["mlx_oom"],
                ),
                (1, 1, 0, 1, 1),
            )
            self.assertNotIn("NE_PAS_COPIER", json.dumps([pointers, second]))
            with src.open("a") as f:
                f.write('ARN"}\n')
            pointers, third = monitor.logs(pointers, 2)
            self.assertEqual(
                (third["errors"], third["warnings"], third["malformed"]), (0, 1, 0)
            )
            self.assertEqual(sum(monitor.logs(pointers, 3)[1].values()), 0)

    def test_quantile(self):
        self.assertIn("p95 19.0", monitor.durations(list(range(1, 21))))
        self.assertEqual(monitor.durations([]), "aucune mesure")


class Windows(unittest.TestCase):
    def setUp(self):
        import sqlite3
        import datetime as dt

        # Ces horodatages de référence sont exprimés à UTC+4.
        zone = patch.object(monitor, "TZ", dt.timezone(dt.timedelta(hours=4)))
        zone.start()
        self.addCleanup(zone.stop)
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.db.executescript("""
        create table schedules(id,kind,state,next_run,last_run,target);
        create table kv(k,v);
        create table turn_queue(kind,id,session_id,payload,state,enqueued_at,started_at,finished_at,attempts);
        create table llm_requests(session_id,model,state,created_at,updated_at,request_hash);
        create table usage(session_id,model,turn_id,request_hash,prompt,completion,estimated);
        create table events(kind,session_id,ts,payload);
        """)

    def test_morning(self):
        for t, expected in (
            ("06:19", False),
            ("06:20", True),
            ("06:30", True),
            ("07:30", True),
            ("08:29", True),
            ("08:30", False),
        ):
            self.assertEqual(
                monitor.focused(self.db, monitor.stamp(f"2026-12-31T{t}:00+04:00")),
                expected,
            )

    def test_outside(self):
        t = monitor.stamp("2026-12-31T07:20:00Z")
        self.db.execute(
            """insert into schedules values ('x','cron','active','2026-12-31T07:30:00Z',null,'{}')"""
        )
        self.assertFalse(monitor.focused(self.db, t - 600))
        self.assertTrue(monitor.focused(self.db, t))
        self.db.execute(
            "insert into kv values('scheduler.quiet.held.x','2026-12-31T07:30:00Z')"
        )
        self.assertFalse(monitor.focused(self.db, t))
        self.db.execute(
            """insert into turn_queue values('trigger','a','s','{}','leased',null,null,null,1)"""
        )
        self.assertTrue(monitor.focused(self.db, t + 6000))

    def test_swap_transfer(self):
        points = [
            (t, {"in_bytes": v * 2**20, "out_bytes": v * 2**21})
            for t, v in [(0, 0), (30, 1), (90, 4), (120, 2), (150, 3)]
        ]
        self.assertIn(
            "2.0 Mio lus, 4.0 Mio écrits sur 2", monitor.swap_transfer(points)
        )

    def test_streaming(self):
        self.db.execute(
            "insert into llm_requests values ('s','local:x','response_started',null,null,'hash1')"
        )
        self.assertTrue(monitor.focused(self.db, monitor.stamp("2026-12-31T12:30:00Z")))

    def test_close_once(self):
        t = monitor.stamp("2026-12-31T08:20:00+04:00")
        with (
            tempfile.TemporaryDirectory() as td,
            patch.object(monitor, "SAMPLES", Path(td) / "samples"),
            patch.object(monitor, "source", return_value=self.db),
            patch.object(monitor, "focused", side_effect=[True, False, False]),
        ):
            self.assertEqual(monitor.sampling_mode(t), monitor.ACTIVE)
            self.assertEqual(monitor.sampling_mode(t + 600), monitor.CLOSE)
            self.assertEqual(monitor.sampling_mode(t + 1200), monitor.IDLE)

    def test_report(self):
        import sqlite3
        import time

        now = int(time.time())
        with (
            tempfile.TemporaryDirectory() as td,
            patch.object(monitor, "SAMPLES", Path(td) / "metrics.sqlite"),
            patch.object(
                monitor, "source", side_effect=lambda: sqlite3.connect(":memory:")
            ),
            patch.object(monitor, "activity", return_value=([], 0, 0)),
            patch.object(monitor, "job_details", return_value=[]),
        ):
            db = sqlite3.connect(monitor.SAMPLES)
            db.execute("create table sample(ts,metrics)")
            for t in [now - 600, now]:
                db.execute(
                    "insert into sample values (?,?)",
                    (
                        t,
                        json.dumps(
                            {
                                "time": t,
                                "errors": [],
                                "window": {"ok": 7, "failed": 2},
                                "machine": {"ticks": [0] * 4, "pressure": 1, "gpu": 33},
                            }
                        ),
                    ),
                )
            db.commit()
            db.close()
            report = monitor.report(1)
            self.assertIn("| Début", report)
            self.assertEqual(report.count("7 / 2"), 1)
            self.assertEqual(report.count("| 33 |"), 2)
            self.assertEqual(
                len({r.count("|") for r in report.splitlines() if r.startswith("|")}), 1
            )

    def test_loop_abort(self):
        self.db.executescript("""
        insert into turn_queue values ('trigger','a','s','{"schedule":"x"}','done','2026-12-31T02:30:00Z','2026-12-31T02:30:02Z','2026-12-31T02:30:08Z',1);
        insert into events values ('turn.finished','s','2026-12-31T02:30:08Z','{"turn_id":"a","reason":"loop_aborted"}'),
        ('conv.tool_result','s','2026-12-31T02:30:06Z','{"ok":false}');
        """)
        t = monitor.stamp("2026-12-31T02:30:00Z")
        result = " ".join(monitor.job_details(self.db, t, t + 10, {}))
        self.assertIn("échec par arrêt de boucle", result)
        self.assertIn("négatifs · 1", result)

    def test_parallel(self):
        self.db.executescript("""
        insert into schedules values ('x','cron','active',null,null,'{"label":"Tri quotidien privé"}');
        insert into turn_queue values ('trigger','a','s','{"schedule":"x"}','done','2026-12-31T02:30:00Z','2026-12-31T02:30:02Z','2026-12-31T02:30:08Z',1),
        ('trigger','b','r','{"schedule":"y"}','pending','2026-12-31T02:30:01Z',null,null,0);
        insert into llm_requests values ('s','local:x','completed','2026-12-31T02:30:02Z','2026-12-31T02:30:07Z','hash1'),
        ('s','local:x','completed','2026-12-31T02:30:03Z','2026-12-31T02:30:07Z','hash2');
        insert into usage values ('s','default_model','a','hash1',125,19,0),('s','default_model',null,'hash2',999,1,1);
        insert into events values ('runtime.tool','s','2026-12-31T02:30:07Z','{"ok":false,"duration_ms":65}'),
        ('runtime.tool','r','2026-12-31T02:30:07Z','{"ok":true,"duration_ms":111}');
        """)
        t = monitor.stamp("2026-12-31T02:30:00Z")
        result = " ".join(
            monitor.job_details(self.db, t, t + 10, {t + 5: {"pressure": 1, "gpu": 92}})
        )
        for part in [
            "attente 2.0 s",
            "exécution 6.0 s",
            "cumul 5.0 s",
            "125 jetons",
            "GPU max 92",
            "en attente",
            "attente 9.0 s",
            "0.065 s",
            "1 en échec",
        ]:
            self.assertIn(part, result)
        for part in ["privé", "999", "0.111", "hash1"]:
            self.assertNotIn(part, result)


if __name__ == "__main__":
    unittest.main()
