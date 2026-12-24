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
                      secrets=secrets, socket=socket, ssl=ssl, subprocess=subprocess)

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
        q = dict(bundle_sha=digest(archive), client_sha=digest(binary), auth="server",
                 scope=digest(b"test"), cert=crt.read_text(), ip="127.0.0.1", port=server.server_port)
        (pod / "instance.json").write_text(json.dumps(dict(bind=q["ip"], port=q["port"], auth=q["auth"])))
        # Only service management and bridge endpoints are emulated. All
        # client invocations, credential files and config edits are real.
        g.update(system=lambda *args, **kw: None, check_unit=lambda: 1, bridge_alive=lambda s: True,
                 endpoint=lambda host, port, path: dict(service="caveman-lan-gateway",
                           clientAuthMode="server", models=[{}], compression=True))
        g["CONF"].mkdir()
        config = g["CFG"]
        auth = g["CONF"] / "auth.json"
        state = {}
        if external:
            g["LINK"].parent.mkdir(parents=True, exist_ok=True)
            g["LINK"].write_bytes(b"keep me")
            config.write_text("# user settings\nmodel='fixture'\n")
            auth.write_bytes(b"existing-session")
        original = config.read_bytes() if external else None
        g["configure_client"](q, state, pin, archive)
        device = ("pcl" if external else "pcw") + secrets.token_hex(12)
        sealed = home / (device + ".caveconn")
        password = secrets.token_urlsafe(24)
        g["client"]("issue", "demo", device, "--out", str(sealed), "--password-stdin",
                    "--port", str(state["local"]), data=(password+"\n").encode())
        request = dict(q, device=device, passphrase=password, local=state["local"],
                       encrypted=base64.b64encode(sealed.read_bytes()).decode())
        g["enroll"](request, state)
        g["on"](state)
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
            self.assertEqual(auth.read_bytes(), b"existing-session")
            self.assertEqual(g["LINK"].read_bytes(), b"keep me")
            self.assertIn("# user settings", config.read_text())
        else:
            self.assertFalse(auth.exists())
        g["client"]("restore")
        self.assertEqual(config.read_bytes() if config.exists() else None, original)
        g["client"]("forget", device)


class Catalog(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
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
