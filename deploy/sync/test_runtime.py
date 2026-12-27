"""Le projecteur ne doit jamais consommer de données du journal."""
import unittest
from unittest.mock import patch
import runtime


class Runtime(unittest.TestCase):
    def test_only_reads_engine_and_publishes_changed_snapshot(self):
        with patch.object(runtime.subprocess, 'run') as run:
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
