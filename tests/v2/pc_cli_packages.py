"""Offline Linux CLI package tests for Windows packaging hosts.

Exercise the actual archive extraction, installation receipts, update and
rollback. Emulate POSIX symlinks in memory and identify Linux ELF binaries
by digest. No WSL process, real home directory, network or login is used.
"""
import base64
import hashlib
import os
from pathlib import Path
import shutil
import tarfile
import tempfile
from types import SimpleNamespace
import unittest

from pc_device_login import agent

PREVIOUS = "0.177.3"
FILES = {
    "0.177.3": "1f073be2c74e5e2377e7e0590ba428b1638f38e22939bc1796f8d9040187c008",
    "0.177.4": "59e1a39c26fefa79dc757aaaa0bdcb5416d68b0cb27f0f810b63f653c3709182",
}
ELF = {
    "09896056e5ecc23fa753f5bc300cdde6bf0226f5d09aa2fe9f3e7271bfc72d5e": "0.177.3",
    "3a06dba71debee8e224a2456767df20081b94478eae5341af05a8ba5f132885f": "0.177.4",
}


class Link:
    def __init__(self, path):
        self.path = path
        self.parent = path.parent
        self.target = None

    def __str__(self): return str(self.path)
    def is_symlink(self): return self.target is not None
    def exists(self): return self.resolve().exists()
    def is_file(self): return self.resolve().is_file()
    def unlink(self): self.target = None
    def resolve(self): return self.target.resolve() if self.target else self.path


@unittest.skipUnless(os.environ.get("CAVEMAN_TEST_CLI_BUNDLE"), "requires test platform packages")
class LinuxPackages(unittest.TestCase):
    def test_install_update_and_restore(self):
        packages = Path(os.environ["CAVEMAN_TEST_CLI_BUNDLE"])
        files = {v: packages / f"codex-{v}-linux-x64.tgz" for v in FILES}
        if not files[PREVIOUS].is_file():
            self.skipTest("requires the older official package as well")
        g = agent()
        release = g["PACKAGED_CLI"]
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp).resolve()
            root = home / "controller"
            binary = Link(root / "bin/codex")
            command = Link(home / ".local/bin/codex")
            snapshots = []
            requested = []
            for v, f in files.items():
                self.assertEqual(g["file_id"](f), FILES[v])

            def link(p, target):
                p.target = binary if str(target) == str(binary) else Path(target)
                self.assertTrue(p.resolve().is_relative_to(root))

            def identity(p):
                candidate = p.resolve()
                self.assertTrue(candidate.is_relative_to(root))
                with candidate.open("rb") as f:
                    self.assertEqual(f.read(4), b"\x7fELF")
                return ELF[g["file_id"](candidate)]

            def metadata(wanted):
                requested.append(wanted)
                v = wanted or release
                with files[v].open("rb") as f:
                    return v, files[v], "sha512-" + base64.b64encode(
                        hashlib.file_digest(f, "sha512").digest()).decode()

            def transfer(src, limit, dest):
                self.assertLess(src.stat().st_size, limit)
                shutil.copyfile(src, dest)
                with dest.open("rb") as f:
                    return "sha512-" + base64.b64encode(hashlib.file_digest(f, "sha512").digest()).decode()

            g.update(ROOT=root, BINDIR=binary.parent, LINK=command, CLI=binary,
                     private_dir=lambda p: p.mkdir(parents=True, exist_ok=True),
                     os=SimpleNamespace(readlink=lambda p: str(p.target)), Path=Path,
                     tempfile=tempfile, tarfile=tarfile, shutil=shutil,
                     cli_version=identity, point_link=link, official_release=metadata, get_npm=transfer,
                     save=lambda record: snapshots.append(dict(record)),
                     atomic=lambda path, content: path.write_bytes(content),
                     ensure_path=lambda _: None)
            state = dict(device="test")
            install = g["install_codex"]
            install(state, PREVIOUS)
            self.assertEqual(identity(command), PREVIOUS)
            original = dict(state)

            def fail(_):
                raise g["Problem"]("shell_path")

            g["ensure_path"] = fail
            with self.assertRaisesRegex(g["Problem"], "shell_path"):
                install(state, release, files[release])
            self.assertEqual(identity(command), PREVIOUS)
            self.assertEqual(state, original)
            self.assertEqual(snapshots[-1], original)
            g["ensure_path"] = lambda _: None
            install(state, "")
            self.assertEqual(requested, [PREVIOUS, ""])
            self.assertEqual(identity(command), release)
            self.assertEqual(state["previous_version"], PREVIOUS)
            g["verified_cli"](release)
            install(state, "", files[release], connecting=True)
            self.assertEqual(requested, [PREVIOUS, ""])
            self.assertEqual(identity(command), release)
            with self.assertRaisesRegex(g["Problem"], "downgrade"):
                install(state, PREVIOUS)
            self.assertEqual(identity(command), release)
            # Reject a locally changed executable before trying to run it.
            command.resolve().write_bytes(b"unexpected")
            g["cli_version"] = lambda _: self.fail("attempted execution before integrity check")
            with self.assertRaisesRegex(g["Problem"], "integrity"):
                install(state, "", files[release], connecting=True)


if __name__ == "__main__":
    unittest.main()
