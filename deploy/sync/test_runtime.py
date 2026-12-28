"""Le projecteur ne doit jamais consommer de données du journal."""
import tempfile
import unittest
from unittest.mock import patch
import runtime


class Runtime(unittest.TestCase):
    def test_only_reads_engine_and_publishes_changed_snapshot(self):
        with patch.object(runtime, 'resumed_chats', return_value=[]), patch.object(runtime.subprocess, 'run') as run:
            run.return_value.stdout = '[]'
            previous = runtime.tick()
            self.assertEqual(runtime.tick(previous), previous)
            commands = [x.args[0] for x in run.call_args_list]
            self.assertEqual([c[-2:] for c in commands if c[0].name == 'penelope'],
                             [['wf', 'runs'], ['schedule', 'list']] * 2)
            journal = [c for c in commands if c[0].name == 'mac.sh']
            self.assertEqual(len(journal), 1)
            self.assertEqual(journal[0][1:4], ['note', '--session', 'ui-runtime-v1'])
            self.assertEqual(journal[0][-2:], ['snapshot', '{"runs":[],"rules":[]}'])

    def test_failed_publish_is_retried(self):
        with patch.object(runtime, 'snapshot', return_value={'runs': [], 'rules': []}), \
                patch.object(runtime, 'publish', side_effect=[TimeoutError, None]) as publish:
            with self.assertRaises(TimeoutError):
                runtime.tick()
            runtime.tick()
            self.assertEqual(publish.call_count, 2)

    def test_only_leased_resumes_of_bound_chats_are_visible(self):
        with tempfile.TemporaryDirectory() as folder, patch.object(runtime, "base", runtime.Path(folder) / "sync"):
            runtime.base.mkdir()
            db = runtime.base.parent / "Penelope/penelope.db"
            db.parent.mkdir()
            with runtime.contextlib.closing(runtime.sqlite3.connect(db)) as c:
                c.execute("CREATE TABLE turn_queue(session_id,kind,state)")
                c.execute("INSERT INTO turn_queue VALUES ('private','resume','leased')")
                c.commit()
                (runtime.base / "ui-main").write_text("private")
                (runtime.base / "ui-runtime-v1").write_text("private")
                self.assertEqual(runtime.resumed_chats(), ["ui-main"])
                c.execute("UPDATE turn_queue SET state='done'")
                c.commit()
                self.assertEqual(runtime.resumed_chats(), [])
