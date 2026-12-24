"""Read-only reattachment checks against a temporary Linux control directory."""
import hashlib
import json
import os
from pathlib import Path
import ssl
import tempfile
from types import SimpleNamespace
import unittest

from pc_device_login import agent


def digest(value):
    return hashlib.sha256(value.encode()).hexdigest()


def allowed(scope, name):
    return digest(scope + "/" + name)


def write_json(path, value):
    path.write_text(json.dumps(value))
    path.chmod(0o600)


@unittest.skipUnless(os.name == "posix", "Linux file ownership and permissions")
class Reconnect(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.home = Path(tmp.name).resolve()
        root = self.home / ".local/share/caveman-control"
        self.store = root / "client"
        self.mark = root / "control.json"
        self.active = self.store / "active"
        for folder in (root, self.store, self.store / "profiles", self.store / "credentials",
                       root / "bin"):
            folder.mkdir(mode=0o700, parents=True)
        self.g = agent()
        self.g.update(HOME=self.home, ROOT=root, STORE=self.store, MARK=self.mark,
                      CLIENT=root / "bin/caveman-client", BINDIR=root / "bin",
                      UID=os.getuid(), ACCOUNT=SimpleNamespace(pw_name="fixture"),
                      os=os, Path=Path, ssl=ssl)
        self.g["CLIENT"].write_bytes(b"fixture-client")
        self.g["CLIENT"].chmod(0o700)
        self.setup_device("pcl")

    def setup_device(self, prefix):
        device = prefix + "a" * 24
        scope = digest("account")
        # Only the DER fingerprint is consumed by this offline preflight.
        pem = ssl.DER_cert_to_PEM_cert(b"fixture-certificate")
        self.state = dict(kind="caveman.control.1", uid=os.getuid(), device=device, scope=scope,
                          local=19088, ip="192.168.4.10", port=18787, auth="server",
                          fingerprint=digest("fixture-certificate"), client_sha=digest("fixture-client"))
        write_json(self.mark, self.state)
        self.active.write_text(device)
        self.active.chmod(0o600)
        self.profile_file = self.store / "profiles" / (device + ".json")
        self.profile = dict(name=device, url="https://192.168.4.10:18787", ca_pem=pem, key="",
                            mode="server", port=19088, compression=True, admin_port=None, admin_key=None)
        write_json(self.profile_file, self.profile)
        write_json(self.store / "credentials" / (device + ".secret"),
                   ["cvpc1_" + "a" * 43, "fixture-loopback-token", None])
        self.request = {k: self.state[k] for k in ("scope", "ip", "port", "auth", "fingerprint")}
        self.request.update(op="check-binding", recover=True, allowed=[allowed(scope, device)])

    def snapshot(self):
        return {p.relative_to(self.home): os.readlink(p) if p.is_symlink() else
                (p.stat().st_mode, p.read_bytes() if p.is_file() else None)
                for p in self.home.rglob("*")}

    def inspect(self, **changes):
        before = self.snapshot()
        try:
            reply = self.g["inspect_binding"]({**self.request, **changes})
            self.assertNotIn("fixture-loopback-token", json.dumps(reply))
            self.assertNotIn("cvpc1_", json.dumps(reply))
            return reply
        finally:
            self.assertEqual(self.snapshot(), before)

    def offer(self, expected, **changes):
        reply = self.inspect(**changes)
        self.assertEqual(reply["binding"], expected)
        self.assertRegex(reply["token"], "^[a-f0-9]{64}$")
        return reply["token"]

    def blocked(self, **changes):
        try:
            reply = self.inspect(**changes)
        except self.g["Problem"]:
            return
        self.assertEqual(reply["binding"], "other")
        self.assertNotIn("token", reply)

    def test_exact_registration_reuses_current_profile(self):
        self.assertEqual(self.inspect()["binding"], "current")
        self.assertEqual(self.inspect(recover=False)["binding"], "current")

    def test_active_profile_can_repair_a_stale_receipt(self):
        for old in (dict(port=18799), dict(fingerprint=digest("prior-receipt"))):
            with self.subTest(old=old):
                write_json(self.mark, {**self.state, **old})
                self.offer("repair")
                self.blocked(recover=False)

    def test_moved_gateway_port_requires_current_membership_and_pin(self):
        self.offer("repair", port=18789)
        self.blocked(port=18789, recover=False)
        self.blocked(port=18789, allowed=[])
        self.blocked(port=18789, fingerprint=digest("another-pod"), ip="192.168.4.55", allowed=[])

    def test_wsl_device_can_also_reconnect(self):
        self.setup_device("pcw")
        self.offer("repair", port=18789)

    def test_changed_pin_or_missing_membership_requires_separate_confirmation(self):
        self.offer("replace", fingerprint=digest("new-certificate"))
        self.offer("replace", auth="forward")
        self.offer("replace", allowed=[allowed(self.state["scope"], "different-device")])
        self.blocked(fingerprint=digest("new-certificate"), recover=False)
        self.blocked(allowed=[], recover=False)

    def test_consent_tracks_the_request_and_the_local_registration(self):
        original = self.offer("repair", port=18789)
        self.assertEqual(original, self.offer("repair", port=18789))
        self.assertNotEqual(original, self.offer("repair", port=18790))
        write_json(self.profile_file, dict(self.profile, compression=False))
        self.assertNotEqual(original, self.offer("repair", port=18789))
        write_json(self.profile_file, self.profile)
        write_json(self.mark, dict(self.state, requested=False))
        self.assertNotEqual(original, self.offer("repair", port=18789))

    def test_never_replace_an_ordinary_owner_registration(self):
        self.setup_device("linux")
        self.blocked(port=18789)
        self.blocked(allowed=[])

    def test_non_recovery_operations_still_require_exact_identity(self):
        for change in (dict(port=18789), dict(ip="192.168.4.22"), dict(auth="forward"),
                       dict(fingerprint=digest("new-certificate")), dict(allowed=[]),
                       dict(scope=digest("other-account"))):
            with self.subTest(change=change), self.assertRaises(self.g["Problem"]):
                self.g["verify_owner"]({**self.request, "recover": False, **change}, self.state)

    def test_different_account_cannot_silently_repair(self):
        other = digest("other-account")
        try:
            reply = self.inspect(scope=other, allowed=[allowed(other, self.state["device"])])
        except self.g["Problem"]:
            return
        self.assertIn(reply["binding"], ("other", "replace"))

    def test_inactive_or_wrong_profile_cannot_be_repaired(self):
        self.active.write_text("different")
        self.blocked(port=18789)
        self.active.write_text(self.state["device"])
        for change in (dict(name="different"), dict(port=19089), dict(admin_key="unmanaged"),
                       dict(url="https://192.168.4.66:18787"), dict(mode="forward")):
            with self.subTest(change=change):
                write_json(self.profile_file, {**self.profile, **change})
                self.blocked(port=18789)

    def test_other_linux_user_cannot_reattach(self):
        write_json(self.mark, dict(self.state, uid=os.getuid() + 1))
        self.blocked(port=18789)

    def test_links_cannot_redirect_registration_checks(self):
        for path in (self.mark, self.active, self.profile_file, self.store / "profiles"):
            with self.subTest(path=path):
                saved = path.with_suffix(".saved")
                path.rename(saved)
                path.symlink_to(saved)
                try:
                    self.blocked(port=18789)
                finally:
                    path.unlink()
                    saved.rename(path)


if __name__ == "__main__":
    unittest.main()
