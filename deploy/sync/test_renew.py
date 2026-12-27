"""Tests isolés du renouvellement, sans appel réseau."""
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import renew


class Rotation(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        for field in ("MAC", "VPS"):
            self.enterContext(patch.object(renew, field, self.base))

    def test_hostname(self):
        config = self.base / "renew.host"
        config.write_text("sync.example.org\n")
        self.assertEqual(renew.hostname(), "sync.example.org")
        for invalid in ["", "host:4222", "a..b", "-option", "us er", "u@host", "x/y"]:
            config.write_text(invalid)
            with self.assertRaises(ValueError):
                renew.hostname()

    def test_rollback(self):
        for name in renew.REMOTE:
            renew.folder(name).mkdir(parents=True)
            renew.leaf(name).write_text("original")
        with patch.object(renew, "check"), patch.object(
                renew, "reload_server", side_effect=[ValueError(), None]) as reload:
            with self.assertRaises(ValueError):
                renew.install(dict.fromkeys(renew.REMOTE, "nouveau"))
            self.assertEqual(reload.call_count, 2)
            for name in renew.REMOTE:
                self.assertEqual(renew.leaf(name).read_text(), "original")

    def test_alert_recovery(self):
        with patch.object(renew.sys, "platform", "darwin"), patch.object(
                renew.sys, "argv", ["renew.py"]), patch.object(
                renew, "renew", side_effect=[TimeoutError(), None]), patch.object(renew, "run") as notify:
            with self.assertRaises(TimeoutError):
                renew.main()
            self.assertEqual(notify.call_args.args[0], "osascript")
            self.assertTrue((self.base / "renew.failed").exists())
            renew.main()
            self.assertFalse((self.base / "renew.failed").exists())

    def test_schedule(self):
        with patch.object(renew, "valid", return_value=True), patch.object(
                renew, "remote", return_value={"due": False, "server": "ok"}), patch.object(
                renew, "probe"), patch.object(renew, "issue") as sign:
            renew.renew(False)
            sign.assert_not_called()

    def test_reject_untrusted(self):
        renew.folder("mac").mkdir()
        renew.leaf("mac").write_text("original")
        with self.assertRaises((ValueError, subprocess.CalledProcessError)):
            renew.install({"mac": "invalide"})


if __name__ == "__main__":
    unittest.main()
