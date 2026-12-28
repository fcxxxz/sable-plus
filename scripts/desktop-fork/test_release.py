"""Network-free checks for release selection, extraction and packaging."""

import hashlib
import json
import tempfile
import unittest
import zipfile
from pathlib import Path

from archive import ROOT, check_architecture, version_for
from prepare import MANIFEST, extract, verify


class ReleaseTest(unittest.TestCase):
    def test_version_requires_release_tag(self):
        self.assertEqual(version_for("refs/heads/main"), MANIFEST["upstream"])
        self.assertEqual(version_for("refs/tags/v1.3.0"), "1.3.0")
        self.assertEqual(version_for("refs/tags/v1.3.0-rc.2"), "1.3.0-rc.2")
        for tag in ("1.3.0", "v1.2", "v01.3.4", "v1.2.3/next", "v1.2.3\nrun"):
            with self.assertRaises(ValueError):
                version_for("refs/tags/" + tag)

    def test_runtime_pins_match_the_installed_electron_release(self):
        electron = ROOT / "electron/node_modules/electron"
        sums = json.loads((electron / "checksums.json").read_text())
        version = json.loads((electron / "package.json").read_text())["version"]
        self.assertEqual(version, MANIFEST["electron"])
        for target in MANIFEST["targets"].values():
            file = f"electron-v{version}-{target['os']}-{target['arch']}.zip"
            self.assertEqual(sums[file], target["electronSha256"])
            self.assertIn(MANIFEST["upstream"], target["archive"])
            libs = {"sable_node.node", "sable_audiofox.node"}
            if target["os"] == "linux":
                libs.add(f"venmic-{target['arch']}.node")
            self.assertEqual(set(target["modules"]), libs)

    def test_archive_extracts_only_named_modules_and_detects_changes(self):
        with tempfile.TemporaryDirectory() as root:
            out = Path(root)
            archive = out / "test.zip"
            data = b"native test fixture"
            with zipfile.ZipFile(archive, "w") as bundle:
                bundle.writestr("Sable.app/Contents/Resources/app.asar.unpacked/dist/test.node", data)
                bundle.writestr("unrelated", "not a module")
            digest = hashlib.sha256(data).hexdigest()
            extract(archive, {"os": "darwin", "modules": {"test.node": digest}}, out)
            self.assertFalse((out / "unrelated").exists())
            (out / "test.node").write_bytes(data + b"x")
            with self.assertRaises(ValueError):
                verify(out / "test.node", digest)

    def test_wrong_architecture_is_rejected(self):
        with tempfile.TemporaryDirectory() as root:
            executable = Path(root) / "elf"
            executable.write_bytes(b"\x7fELF\x02\x01" + bytes(12) + b"\xb7\x00" + bytes(44))
            check_architecture(executable, "linux", "arm64")
            with self.assertRaises(ValueError):
                check_architecture(executable, "linux", "x64")
            with self.assertRaises(ValueError):
                check_architecture(executable, "darwin", "arm64")


if __name__ == "__main__":
    unittest.main()
