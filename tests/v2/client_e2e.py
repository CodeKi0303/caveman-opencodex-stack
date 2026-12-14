"""Offline Linux CLI integration test. Run after building caveman-client --release."""

import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import tempfile
import tomllib
import unittest


ROOT = Path(__file__).resolve().parents[2]
CLIENT = Path(os.getenv("CAVEMAN_CLIENT", ROOT / "target/release/caveman-client")).resolve()


def read_json(path):
    return json.loads(path.read_text(encoding="utf-8"))


class ClientWorkflow(unittest.TestCase):
    def setUp(self):
        self.assertTrue(CLIENT.is_file(), "Build caveman-client --release or set CAVEMAN_CLIENT")
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        self.server = base / "server"
        self.home = base / "client"
        self.home.mkdir()
        self.config = self.home / ".config/caveman-client"
        self.instance = self.server / ".local/share/caveman/instances/lab"
        self.instance.mkdir(parents=True)
        self.secret = self.instance / "secrets"
        self.secret.mkdir(mode=0o700)
        certs = self.instance / "certs"
        certs.mkdir()
        (self.instance / "instance.json").write_text(json.dumps({
            "bind": "192.168.44.15", "port": 18787, "admin_port": 19877, "auth": "server",
        }))
        self.registry = self.secret / "devices.json"
        self.registry.write_text('{"devices":[]}')
        self.admin_key = secrets.token_hex(32)
        (self.secret / "admin-key").write_text(self.admin_key)
        self.password = secrets.token_hex(24)
        self.sensitive = [self.password, self.admin_key]
        self.file = base / "laptop.caveconn"
        subprocess.run([
            "openssl", "req", "-new", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=192.168.44.15", "-addext", "subjectAltName=IP:192.168.44.15",
            "-keyout", self.secret / "server.key", "-out", certs / "server.crt",
        ], check=True, capture_output=True, timeout=20, cwd=base,
            env={"HOME": str(self.server), "PATH": "/usr/bin:/bin"})

    def cli(self, *args, server=False, password=None, ok=True):
        home = self.server if server else self.home
        # Never inherit live CODEX_HOME, CLAUDE_CONFIG_DIR or profile overrides.
        result = subprocess.run(
            [CLIENT, *args], cwd=home, timeout=30, capture_output=True, text=True,
            env={"HOME": str(home), "PATH": "/usr/bin:/bin"},
            input=f"{password}\n" if password is not None else "",
        )
        for secret in self.sensitive:
            if secret in result.stdout or secret in result.stderr:
                self.fail(f"{args[0]} exposed a credential")
        if ok:
            self.assertEqual(result.returncode, 0, f"{args[0]} failed: {result.stderr}")
            return json.loads(result.stdout)
        self.assertNotEqual(result.returncode, 0, f"unexpected success for {args[0]}")
        return None

    def issue(self, name, path, *flags, ok=True):
        return self.cli("issue", "lab", name, "--out", path, "--password-stdin", *flags,
                        server=True, password=self.password, ok=ok)

    def enroll(self, path, password=None, ok=True):
        return self.cli("import", path, "--password-stdin",
                        password=password or self.password, ok=ok)

    def test_forward_requires_explicit_consent(self):
        instance = self.instance / "instance.json"
        data = read_json(instance)
        data["auth"] = "forward"
        instance.write_text(json.dumps(data))
        self.issue("laptop", self.file)
        self.cli("import", self.file, "--password-stdin", password=self.password, ok=False)
        self.assertEqual(self.cli("profiles"), [])
        self.cli("import", self.file, "--password-stdin", "--allow-forward", password=self.password)
        self.assertEqual(self.cli("status")["mode"], "forward")

    def test_enroll_revoke_and_restore(self):
        self.assertEqual(self.issue("laptop", self.file), {"issued": "laptop", "admin": False})
        original = self.file.read_bytes()
        self.assertEqual(self.file.stat().st_mode & 0o077, 0)
        for text in [self.password, self.admin_key, "laptop", "192.168.44.15", "BEGIN CERTIFICATE"]:
            if text.encode() in original:
                self.fail("unencrypted enrollment metadata")
        self.issue("spare", self.file, ok=False)
        self.assertEqual(original, self.file.read_bytes())
        self.issue("laptop", self.file.with_suffix(".other"), ok=False)
        devices = [{"device": "laptop", "revoked": False}]
        self.assertEqual(self.cli("devices", "lab", server=True), devices)
        self.enroll(self.file, password="definitely-not-the-passphrase", ok=False)
        modified = self.file.with_suffix(".modified")
        modified.write_bytes(original[:-1] + bytes([original[-1] ^ 1]))
        self.enroll(modified, ok=False)
        self.assertEqual(self.cli("profiles"), [])
        self.cli("status", ok=False)
        self.assertEqual(self.enroll(self.file), {"imported": "laptop"})
        credential = self.config / "credentials/laptop.secret"
        gateway, local, admin = read_json(credential)
        self.sensitive.extend([gateway, local])
        self.assertEqual(credential.stat().st_mode & 0o077, 0)
        self.assertIsNone(admin)
        self.assertNotEqual(gateway, local)
        row = read_json(self.registry)["devices"][0]
        self.assertEqual(row["sha256"], hashlib.sha256(gateway.encode()).hexdigest())
        for file in [self.registry, self.config / "profiles/laptop.json"]:
            if any(secret in file.read_text() for secret in self.sensitive):
                self.fail("credential appeared in public metadata")
        self.enroll(self.file, ok=False)
        self.assertEqual(self.cli("status")["profile"], "laptop")

        tablet = self.file.with_name("tablet.caveconn")
        self.issue("tablet", tablet, "--admin", "--port", "19011")
        self.enroll(tablet)
        second = self.cli("status")
        self.assertTrue(second["admin"])
        device_admin = read_json(credential.with_name("tablet.secret"))[2]
        self.assertTrue(device_admin and device_admin != self.admin_key)
        tablet_row = read_json(self.secret / "devices.json")["devices"][1]
        self.assertEqual(tablet_row["admin_sha256"], hashlib.sha256(device_admin.encode()).hexdigest())
        self.assertEqual(second["port"], 19011)
        self.assertEqual(self.cli("profiles"), ["laptop", "tablet"])
        self.assertEqual(self.cli("activate", "laptop"), {"active": "laptop"})
        self.assertFalse(self.cli("status")["admin"])
        self.cli("devices", "lab", "--revoke", "missing", server=True, ok=False)
        self.cli("devices", "lab", "--revoke", "tablet", server=True)
        self.assertEqual(self.cli("devices", "lab", server=True), [
            {"device": "laptop", "revoked": False}, {"device": "tablet", "revoked": True},
        ])

        codex = self.home / ".codex/config.toml"
        claude = self.home / ".claude/settings.json"
        codex.parent.mkdir()
        claude.parent.mkdir()
        before_codex = ('# retain this comment\nprofile = "work"\nmodel_provider = "existing"\n'
                        '[profiles.work]\nmodel_provider = "old-profile"\n')
        before_claude = '{"env":{"ANTHROPIC_API_KEY":"previous","ANTHROPIC_BASE_URL":"https://example.invalid"},"theme":"dark"}\n'
        codex.write_text(before_codex)
        claude.write_text(before_claude)
        self.assertTrue(self.cli("apply")["applied"])
        self.assertTrue(self.cli("status")["applied"])
        applied = codex.read_text()
        parsed = tomllib.loads(applied)
        self.assertEqual(parsed["model_provider"], "openai")
        self.assertEqual(parsed["profiles"]["work"]["model_provider"], "openai")
        self.assertEqual(parsed["openai_base_url"], "http://127.0.0.1:18788/v1")
        headers = parsed["mcp_servers"]["caveman"]["http_headers"]
        self.assertTrue(headers["x-caveman-local-token"] == local)
        self.assertTrue(read_json(claude)["env"]["ANTHROPIC_AUTH_TOKEN"] == local)
        self.assertNotIn("ANTHROPIC_API_KEY", read_json(claude)["env"])
        self.assertFalse(gateway in applied or gateway in claude.read_text())
        self.cli("apply")
        self.cli("activate", "tablet", ok=False)
        self.cli("port", "19111", ok=False)
        self.cli("restore")
        self.assertEqual(codex.read_text(), before_codex)
        self.assertEqual(claude.read_text(), before_claude)

        # Preserve unrelated edits. A conflicting managed field blocks restore
        # before writing to either application, even if the other is clean.
        self.cli("apply")
        conflict = applied.replace("127.0.0.1:18788/v1", "127.0.0.1:19999/v1")
        codex.write_text(conflict)
        self.cli("apply", ok=False)
        changed = read_json(claude)
        changed["theme"] = "light"
        claude.write_text(json.dumps(changed))
        self.cli("restore", ok=False)
        self.assertEqual(codex.read_text(), conflict)
        self.assertEqual(read_json(claude), changed)
        self.assertTrue(self.cli("status")["applied"])
        codex.write_text('manual_setting = "keep"\n' + applied)
        self.cli("restore")
        restored = tomllib.loads(codex.read_text())
        self.assertEqual(restored["manual_setting"], "keep")
        self.assertEqual(restored["model_provider"], "existing")
        self.assertEqual(restored["profiles"]["work"]["model_provider"], "old-profile")
        self.assertNotIn("openai_base_url", restored)
        self.assertEqual(read_json(claude), {
            "theme": "light", "env": {"ANTHROPIC_API_KEY": "previous", "ANTHROPIC_BASE_URL": "https://example.invalid"},
        })
        self.assertFalse(self.cli("status")["applied"])
        self.cli("restore")
        self.cli("forget", "laptop")
        self.assertFalse(credential.exists())
        self.assertEqual(self.cli("profiles"), ["tablet"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
