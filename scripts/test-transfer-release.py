import contextlib
import io
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import transfer_release as release


class ReleaseTest(unittest.TestCase):
    def setUp(self):
        tmp = self.enterContext(tempfile.TemporaryDirectory())
        self.enterContext(contextlib.chdir(tmp))
        self.pin = Path("transfer-engine.json")
        self.enterContext(patch.object(release, "PIN", self.pin))
        self.version = self.enterContext(patch.object(release, "version", return_value="0.1.0"))
        self.pin.write_text('{"version":"0.1.0","release_tag":"transfer-v0.1.0","assets":{}}')
        for target in release.TARGETS:
            Path(f"trayclip-transfer-{target}.bin").write_bytes(target.encode())

    def command(self, *args):
        with patch("sys.argv", ["transfer_release.py", *args]), contextlib.redirect_stdout(io.StringIO()) as out:
            release.main()
            return out.getvalue().strip()

    def test_first_release_and_version_bumps(self):
        self.assertEqual(self.command("prepare"), "transfer-v0.1.0")
        with self.assertRaises(ValueError):
            self.command("check")
        self.command("manifest")
        self.command("check")
        for version in ("0.1.0", "0.0.9"):
            self.version.return_value = version
            with self.assertRaises(ValueError):
                self.command("prepare")
        self.version.return_value = "0.1.1"
        self.assertEqual(self.command("prepare"), "transfer-v0.1.1")
        self.command("check")  # App releases still use the reviewed 0.1.0 baseline.

    def test_invalid_pin(self):
        self.command("manifest")
        pin = json.loads(self.pin.read_text())
        for change in ({"release_tag": "v0.5.0"}, {"assets": dict(list(pin["assets"].items())[1:])}):
            with self.assertRaises(ValueError):
                release.validate(pin | change, "0.1.0")

    def test_reuse_requires_published_unchanged_binary(self):
        self.command("manifest")
        self.version.return_value = "0.1.1"
        target = release.TARGETS[0]
        binary = Path(f"trayclip-transfer-{target}.bin")
        env = Path("env")
        self.enterContext(patch.dict(os.environ, GITHUB_ENV=str(env)))
        self.enterContext(patch.object(release, "download", return_value=binary))
        draft = self.enterContext(patch("subprocess.check_output", return_value="true"))
        with self.assertRaises(ValueError):
            self.command("reuse", target)
        draft.return_value = "false"
        binary.write_bytes(b"x" * len(target))
        with self.assertRaises(ValueError):
            self.command("reuse", target)
        self.assertFalse(env.exists())
        binary.write_bytes(target.encode())
        self.command("reuse", target)
        self.assertIn("TRAYCLIP_TRANSFER_TAG=transfer-v0.1.0", env.read_text())
        self.assertIn("TRAYCLIP_TRANSFER_VERSION=0.1.0", env.read_text())


if __name__ == "__main__":
    unittest.main()
