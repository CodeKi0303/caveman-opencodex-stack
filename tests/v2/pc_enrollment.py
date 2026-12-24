"""Device enrollment is independent of CLI installation.

Run on Linux with CAVEMAN_TEST_CLIENT pointing to a built caveman-client
to exercise real profile import, sync, settings, reapply and restore. Only a
temporary home and loopback TLS catalog are used. No real accounts or systemd.
"""
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
from types import SimpleNamespace
import unittest
from unittest.mock import patch

from pc_device_login import agent


def digest(data):
    return hashlib.sha256(data).hexdigest()


def bundle(data):
    stream = io.BytesIO()
    with tarfile.open(fileobj=stream, mode="w:gz", compresslevel=1) as tar:
        entry = tarfile.TarInfo("bin/caveman-client")
        entry.size = len(data)
        tar.addfile(entry, io.BytesIO(data))
    return stream.getvalue()


class Enrollment(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        home = Path(tmp.name).resolve()
        root = home / ".local/share/caveman-control"
        root.mkdir(parents=True, mode=0o700)
        store = root / "client"
        conf = home / ".codex"
        service = home / ".config/systemd/user/bridge.service"
        service.parent.mkdir(parents=True)
        self.g = agent()
        self.g.update(HOME=home, ROOT=root, STORE=store, BINDIR=root / "bin",
                      CLIENT=root / "bin/caveman-client", CLI=root / "bin/codex",
                      LINK=home / ".local/bin/codex", MARK=root / "control.json",
                      CONF=conf, CFG=conf / "config.toml", SERVICE=service, UNIT=service.name,
                      ENV=dict(HOME=str(home), CODEX_HOME=str(conf), CAVEMAN_CLIENT_HOME=str(store)),
                      UID=os.getuid() if hasattr(os, "getuid") else 0, ACCOUNT=SimpleNamespace(pw_name="fixture"),
                      os=os, Path=Path, io=io, tarfile=tarfile, tempfile=tempfile, base64=base64,
                      secrets=secrets, socket=socket, ssl=ssl, stat=stat, subprocess=subprocess)

    def test_invalid_client_rejected_before_any_change(self):
        g = self.g
        archive = bundle(b"client")
        request = dict(client_sha=digest(b"client"), bundle_sha=digest(archive))
        for data in [b"", archive[:-1], archive + b"x", bundle(b"changed")]:
            with self.assertRaisesRegex(g["Problem"], "payload"):
                g["configure_client"](request, {}, "pin", data)
        with self.assertRaisesRegex(g["Problem"], "payload"):
            g["configure_client"]({**request, "client_sha": "bad"}, {}, "pin", archive)
        self.assertEqual(list(g["ROOT"].iterdir()), [])

    def test_external_cli_is_never_executed_or_replaced(self):
        g = self.g
        cli = g["LINK"]
        cli.parent.mkdir(parents=True)
        cli.write_bytes(b"user-owned")
        self.assertEqual(g["cli_status"]({})["cli_state"], "external")
        with self.assertRaisesRegex(g["Problem"], "cli_conflict"):
            g["update_codex"](dict(auto_install=True), dict(device="fixture"))
        self.assertEqual(cli.read_bytes(), b"user-owned")
        cli.unlink()
        other = g["HOME"] / "custom"
        other.mkdir()
        (other / "codex").write_bytes(b"unknown")
        with patch.dict(os.environ, PATH=str(other)):
            self.assertEqual(g["cli_status"]({})["cli_state"], "external")

    def test_missing_or_tampered_managed_executable_cannot_claim_login(self):
        g = self.g
        state = dict(version="0.177.4", device="fixture")
        self.assertEqual(g["cli_status"](state), {"cli_state": "unavailable"})
        with self.assertRaisesRegex(g["Problem"], "cli_conflict"):
            g["device_login"](state)

    def test_real_wsl_enrollment_without_cli(self):
        self.real_enrollment(False)

    def test_real_ssh_enrollment_with_existing_cli(self):
        self.real_enrollment(True)

    def real_enrollment(self, external):
        if sys.platform != "linux" or not os.environ.get("CAVEMAN_TEST_CLIENT"):
            self.skipTest("set CAVEMAN_TEST_CLIENT on Linux")
        g = self.g
        home = g["HOME"]
        program = Path(os.environ["CAVEMAN_TEST_CLIENT"]).resolve()
        if program.stat().st_size >= 35 * g["LIMIT"]:
            subprocess.run(["strip", "-o", home / "stripped", program], check=True)
            program = home / "stripped"
        binary = program.read_bytes()
        archive = bundle(binary)
        pod = home / ".local/share/caveman/instances/demo"
        (pod / "secrets").mkdir(parents=True)
        (pod / "certs").mkdir()
        (pod / "secrets/devices.json").write_text('{"devices":[]}')
        crt = pod / "certs/server.crt"
        key = pod / "certs/server.key"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                        "-subj", "/CN=fixture", "-addext", "subjectAltName=IP:127.0.0.1",
                        "-addext", "basicConstraints=critical,CA:FALSE", "-keyout", key, "-out", crt],
                       check=True, capture_output=True)
        server = ThreadingHTTPServer(("127.0.0.1", 0), Catalog)
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(crt, key)
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        pin = digest(ssl.PEM_cert_to_DER_cert(crt.read_text()))
        q = dict(bundle_sha=digest(archive), client_sha=digest(binary), auth="server", fingerprint=pin,
                 scope=digest(b"test"), cert=crt.read_text(), ip="127.0.0.1", port=server.server_port)
        (pod / "instance.json").write_text(json.dumps(dict(bind=q["ip"], port=q["port"], auth=q["auth"])))
        # Only service management and bridge endpoints are emulated. All
        # client invocations, credential files and config edits are real.
        bridge = SimpleNamespace(running=True, active=0, stops=0)

        def system(command, *args, **kw):
            if command in ("stop", "disable"):
                bridge.running = False
                bridge.stops += 1
            elif command in ("enable", "restart"):
                bridge.running = True

        g.update(system=system, check_unit=lambda: int(bridge.running), bridge_alive=lambda s: bridge.running,
                 check_gateway=lambda a: self.assertEqual((a["port"], a["cert"]), (server.server_port, q["cert"])),
                 endpoint=lambda host, port, path: dict(service="caveman-lan-gateway",
                           clientAuthMode="server", models=[{}], compression=True, active_requests=bridge.active))
        g["CONF"].mkdir()
        config = g["CFG"]
        auth = g["CONF"] / "auth.json"
        state = dict(kind="caveman.control.1", uid=g["UID"])
        if external:
            g["LINK"].parent.mkdir(parents=True, exist_ok=True)
            g["LINK"].write_bytes(b"keep me")
            config.write_text("# user settings\nmodel='fixture'\n")
            auth.write_bytes(b"existing-session")
        original = config.read_bytes() if external else None
        g["configure_client"](q, state, pin, archive)
        request = self.issue(q, state["local"], "pcl" if external else "pcw")
        device = request["device"]
        g["enroll"](request, state)
        g["on"](state)
        # Re-adding the same PC from an updated Hub must not issue a fresh
        # profile, change the app configuration or need a CLI bundle.
        store = g["STORE"]
        files = [store / "profiles" / (device + ".json"), store / "credentials" / (device + ".secret"),
                 store / "active", g["CFG"], store / "managed.json"]
        current = [digest(p.read_bytes()) for p in files]
        tag = digest((q["scope"] + "/" + device).encode())
        check = dict(q, op="check-binding", recover=True, allowed=[tag])
        existing = g["inspect_binding"](check)
        self.assertEqual(existing["binding"], "current")
        self.assertTrue(existing["reusable"])
        self.assertFalse(g["inspect_binding"](dict(check,client_sha="0"*64))["reusable"])
        g["verify_owner"](check, state)
        g["configure_client"](dict(check, op="install"), state, pin, archive)
        self.assertEqual(state["device"], device)
        self.assertEqual([digest(p.read_bytes()) for p in files], current)
        if external:
            result = g["summary"](state)
        else:
            def offline(_):
                raise g["Problem"]("registry")
            with patch.dict(g, external_codex=lambda: False, official_release=offline):
                with self.assertRaisesRegex(g["Problem"], "registry"):
                    g["update_codex"](dict(auto_install=True, version=""), state)
                result = g["summary"](state)
        self.assertTrue(result["configured"] and result["verified"] and result["applied"])
        self.assertEqual(result["cli_state"], "external" if external else "missing")
        self.assertNotIn("cli_signed", result)
        self.assertIn(f"127.0.0.1:{state['local']}/v1", config.read_text())
        self.assertFalse(g["CLI"].exists())
        if external:
            self.reconnect(check, state, server, bridge, archive)
            self.assertEqual(auth.read_bytes(), b"existing-session")
            self.assertEqual(g["LINK"].read_bytes(), b"keep me")
            self.assertIn("# user settings", config.read_text())
        else:
            self.assertFalse(auth.exists())
        g["client"]("restore")
        self.assertEqual(config.read_bytes() if config.exists() else None, original)
        g["client"]("forget", device)
        if state["device"] != device:
            g["client"]("forget", state["device"])

    def issue(self, q, local, prefix):
        g = self.g
        device = prefix + secrets.token_hex(12)
        sealed = g["HOME"] / (device + ".caveconn")
        password = secrets.token_urlsafe(24)
        g["client"]("issue", "demo", device, "--out", str(sealed), "--password-stdin",
                    "--port", str(local), data=(password+"\n").encode())
        return dict(q, op="enroll", device=device, passphrase=password, local=local,
                    encrypted=base64.b64encode(sealed.read_bytes()).decode())

    def reconnect(self, check, state, server, bridge, archive):
        g = self.g
        store = g["STORE"]
        device = state["device"]
        profile = store / "profiles" / (device + ".json")
        secret = store / "credentials" / (device + ".secret")
        old_secret = digest(secret.read_bytes())
        original = json.loads(profile.read_bytes())
        self.assertTrue(g["service_owned"]())
        files = [profile, secret, store / "active", store / "managed.json", g["MARK"],
                 store / ("catalog-" + device + ".json"), g["CFG"], g["CONF"] / "auth.json"]

        def snapshot():
            return {p.name: (digest(p.read_bytes()), stat.S_IMODE(p.stat().st_mode)) for p in files}

        # Only the receipt is stale. Preserve the valid active profile.
        before = snapshot()
        state["fingerprint"] = digest(b"stale marker")
        g["save"](state)
        offer = g["inspect_binding"](check)
        self.assertEqual(offer["binding"], "repair")
        repair = dict(check, op="install", strategy="repair", reconnect=offer["token"])
        stops = bridge.stops
        self.assertTrue(g["reconnect_client"](repair, state)["verified"])
        self.assertEqual(bridge.stops, stops)
        self.assertEqual(snapshot(), before)
        # The existing profile and receipt still point at the old gateway.
        with socket.socket() as unused:
            unused.bind(("127.0.0.1", 0))
            state["port"] = unused.getsockname()[1]
            g["save"](state)
            stale = dict(original, url=f"https://127.0.0.1:{state['port']}")
            g["atomic"](profile, json.dumps(stale).encode())
            offer = g["inspect_binding"](check)
            self.assertEqual(offer["binding"], "repair")
            repair = dict(check, op="install", strategy="repair", reconnect=offer["token"])
            before = snapshot()
            with self.assertRaisesRegex(g["Problem"], "binding_changed"):
                g["reconnect_client"](dict(repair, reconnect="0" * 64), state)
            bridge.active = 1
            with self.assertRaisesRegex(g["Problem"], "busy_bridge"):
                g["reconnect_client"](repair, state)
            self.assertEqual(snapshot(), before)
            bridge.active = 0
            server.reject_sync = True
            with self.assertRaisesRegex(g["Problem"], "^sync$"):
                g["reconnect_client"](repair, state)
            self.assertEqual(snapshot(), before)
            self.assertTrue(bridge.running)
            self.assertEqual(state, json.loads(g["MARK"].read_bytes()))
            server.reject_sync = False
            result = g["reconnect_client"](repair, state)
        self.assertTrue(result["verified"] and result["applied"] and result["running"])
        self.assertEqual(json.loads(profile.read_bytes()), original)
        self.assertEqual(digest(secret.read_bytes()), old_secret)
        self.assertEqual(state["device"], device)
        self.assertEqual(g["inspect_binding"](check)["binding"], "current")
        # The controller now lacks the old registration. A second encrypted
        # transfer must be required, preserving the previous saved profile.
        check["allowed"] = []
        offer = g["inspect_binding"](check)
        self.assertEqual(offer["binding"], "replace")
        replace = dict(check, op="install", strategy="replace", reconnect=offer["token"])
        before = snapshot()
        pending = g["configure_client"](replace, state, check["fingerprint"], archive)
        self.assertEqual(pending, dict(configured=False, local=state["local"], pending=offer["token"]))
        self.assertEqual(snapshot(), before)
        fresh = self.issue(replace, state["local"], "pcl")
        server.reject_sync = True
        with self.assertRaisesRegex(g["Problem"], "^sync$"):
            g["reconnect_client"](fresh, state)
        self.assertEqual(snapshot(), before)
        self.assertTrue(bridge.running)
        self.assertEqual(state, json.loads(g["MARK"].read_bytes()))
        self.assertNotIn(fresh["device"], g["client"]("profiles"))
        self.assertFalse((store / "credentials" / (fresh["device"] + ".secret")).exists())
        server.reject_sync = False
        result = g["reconnect_client"](fresh, state)
        self.assertTrue(result["verified"] and result["applied"] and result["running"])
        self.assertEqual(state["device"], fresh["device"])
        self.assertEqual(g["client"]("status")["profile"], fresh["device"])
        self.assertEqual(json.loads(profile.read_bytes()), original)
        self.assertEqual(digest(secret.read_bytes()), old_secret)
        self.assertIn("catalog-" + fresh["device"] + ".json", g["CFG"].read_text())


class Catalog(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if getattr(self.server, "reject_sync", False):
            self.send_error(503)
            return
        if self.path != "/v1/catalog":
            self.send_error(404)
            return
        body = b'{"models":[{"slug":"fixture"}]}'
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


if __name__ == "__main__":
    unittest.main()
