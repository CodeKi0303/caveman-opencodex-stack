"""Offline protocol tests. Neither Linux nor a real account is required.

Set CAVEMAN_TEST_CLI_BUNDLE to the directory containing the offline archives
to check the real Linux package's transport and pinned integrity as well.
"""
import ast
import base64
import hashlib
import http.client
import io
import json
import os
from pathlib import Path
import re
import selectors
import tempfile
import time
from types import SimpleNamespace
import unittest
from unittest.mock import patch
from urllib.parse import urlencode

AGENT = Path(__file__).resolve().parents[2] / "crates/windows/src/pc_agent.py"
CALLBACK = "http://localhost:1455/auth/callback"
STATE = "state-for-fixture-only"
CLIENT = "fixture-client"
PARAMS = {
    "response_type": "code",
    "redirect_uri": CALLBACK,
    "state": STATE,
    "client_id": CLIENT,
    "code_challenge": "a" * 43,
    "code_challenge_method": "S256",
}


def agent():
    # Only load declarations. Never import Linux account, fcntl or service code.
    doc = ast.parse(AGENT.read_text(encoding="utf8"))
    names = {"LIMIT", "PACKAGED_CLI", "PACKAGED_SHA", "PACKAGED_INTEGRITY",
             "LOGIN_CLIENT_HASH", "ENDPOINT"}
    doc.body = [n for n in doc.body if isinstance(n, (ast.ClassDef, ast.FunctionDef))
                or (isinstance(n, ast.Assign) and getattr(n.targets[0], "id", "") in names)]
    scope = dict(hashlib=hashlib, time=time, json=json, re=re)
    exec(compile(doc, str(AGENT), "exec"), scope)
    return scope


def login_url(**params):
    return "https://auth.openai.com/oauth/authorize?" + urlencode({**PARAMS, **params})


class Ready:
    def __enter__(self): return self
    def __exit__(self, *_): pass
    def register(self, *_): pass
    def select(self, *_): return [True]


class DeviceSignIn(unittest.TestCase):
    def setUp(self):
        self.g = agent()
        self.error = self.g["Problem"]
        self.assertRaises(self.error, self.g["validate_cli_url"], login_url())
        # Use a synthetic identifier only in this isolated test namespace.
        self.g["LOGIN_CLIENT_HASH"] = hashlib.sha256(CLIENT.encode()).hexdigest()
        self.calls = []
        self.location = "/success"

        def loopback(host, port, **_):
            self.assertEqual((host, port), ("127.0.0.1", 1455))

            def send(method, route, headers):
                self.assertEqual(method, "GET")
                self.assertIn(headers["Host"], {"localhost:1455", "127.0.0.1:1455"})
                self.calls.append(route.partition("?")[0])

            def reply():
                return SimpleNamespace(status=302 if len(self.calls) == 1 else 200,
                                       getheader=lambda _: self.location, read=lambda _: b"")

            return SimpleNamespace(request=send, getresponse=reply, close=lambda: None)

        self.g["http"] = SimpleNamespace(client=SimpleNamespace(HTTPConnection=loopback))

    def test_authorization_limits(self):
        parse = self.g["validate_cli_url"]
        self.assertEqual(parse(login_url()), (CALLBACK, STATE))
        for bad in [login_url(client_id="unknown"), login_url(state="short"),
                    login_url(redirect_uri="http://localhost:1456/auth/callback"),
                    login_url(redirect_uri="http://example.test:1455/auth/callback"),
                    login_url(code_challenge_method="plain"), login_url(code_challenge="bad"),
                    login_url().replace("auth.openai.com", "example.test"),
                    login_url() + "&state=another-value", login_url(access_token="fake")]:
            self.assertRaises(self.error, parse, bad)

    def test_callback_scope(self):
        deliver = self.g["callback_to_cli"]
        ok = CALLBACK + "?code=fixture&state=" + STATE
        for bad in [ok.replace(STATE, STATE + "x"), ok + "&code=again", ok + "&id_token=bad",
                    ok + "#fragment", ok + "\n", ok.replace("localhost", "example.test")]:
            self.assertRaises(self.error, deliver, bad, CALLBACK, STATE)
        self.assertFalse(self.calls)
        for dest in ["https://example.test/success", "//other:1455/success", "/invalid"]:
            self.location = dest
            self.calls.clear()
            self.assertRaises(self.error, deliver, ok, CALLBACK, STATE)
            self.assertEqual(self.calls, ["/auth/callback"])

    def exercise(self, *, signed=False, cancel=False, success=True):
        events = [
            {"id": 1, "result": {}},
            {"id": 2, "result": {"account": {"type": "chatgpt"} if signed else None}},
            {"id": 3, "result": {"loginId": "example", "type": "chatgpt", "authUrl": login_url()}},
            {"method": "account/login/completed", "params": {"loginId": "stale", "success": False}},
            {"method": "account/login/completed", "params": {"loginId": "example", "success": success}},
        ]
        lines = io.BytesIO(b"".join(json.dumps(e).encode() + b"\n" for e in events))
        child = SimpleNamespace(stdout=SimpleNamespace(fileno=lambda: 42),
                                stdin=io.BytesIO(), poll=lambda: None)
        self.g["os"] = SimpleNamespace(read=lambda _, size: lines.read(min(size, 81)))
        answer = "cancel" if cancel else CALLBACK + "?state=" + STATE + "&code=fixture"
        self.g["sys"] = SimpleNamespace(stdout=io.StringIO(), stdin=SimpleNamespace(
            buffer=io.BytesIO((answer + "\n").encode())))
        with patch.object(selectors, "DefaultSelector", Ready):
            if cancel or not success:
                expected = "cancelled" if cancel else "unconfirmed"
                with self.assertRaisesRegex(self.error, expected):
                    self.g["cli_authorize"](child)
            else:
                self.g["cli_authorize"](child)
        rows = [json.loads(x) for x in child.stdin.getvalue().splitlines()]
        self.assertFalse(rows[2]["params"]["refreshToken"])
        if signed:
            self.assertEqual(len(rows), 3)
            self.assertFalse(self.g["sys"].stdout.getvalue())
        else:
            self.assertEqual(rows[3]["method"], "account/login/start")
            self.assertEqual(rows[3]["params"]["type"], "chatgpt")
            msg = json.loads(self.g["sys"].stdout.getvalue())
            self.assertEqual(set(msg), {"step", "url"})
            if cancel:
                self.assertEqual(rows[-1]["method"], "account/login/cancel")
        return self.calls

    def test_existing_account(self): self.assertEqual(self.exercise(signed=True), [])
    def test_cancel(self): self.assertEqual(self.exercise(cancel=True), [])
    def test_success(self): self.assertEqual(self.exercise(), ["/auth/callback", "/success"])
    def test_denied(self): self.assertEqual(self.exercise(success=False), ["/auth/callback", "/success"])


class Transport(unittest.TestCase):
    def setUp(self):
        self.g = agent()
        self.error = self.g["Problem"]
        self.payload = b"test-client"
        self.native = b"test-native"
        self.args = dict(version="", bundle_size=len(self.payload), cli_size=len(self.native),
                         bundle_sha=hashlib.sha256(self.payload).hexdigest())

    def receive(self, data, **options):
        self.g["sys"] = SimpleNamespace(stdin=SimpleNamespace(buffer=io.BytesIO(data)))
        with tempfile.TemporaryDirectory() as folder:
            buf, pkg = self.g["receive_bundle"]({**self.args, **options}, Path(folder))
            return buf, pkg.read_bytes() if pkg else None

    def test_unverified_or_partial_transfers(self):
        data = self.payload + self.native
        self.assertRaises(self.error, self.receive, data)
        self.g["PACKAGED_SHA"] = hashlib.sha256(self.native).hexdigest()
        for invalid in [b"", data[:-1], data + b"x", data[:-1] + b"x"]:
            self.assertRaises(self.error, self.receive, invalid)
        for changes in [dict(cli_size=True), dict(cli_size=-1), dict(cli_size=421 * 1024**2),
                        dict(bundle_size=0), dict(bundle_sha="bad"), dict(version="0.1.0")]:
            self.assertRaises(self.error, self.receive, data, **changes)
        self.assertEqual(self.receive(data), (self.payload, self.native))

    def test_offline_update_is_explicit_and_cli_only(self):
        with tempfile.TemporaryDirectory() as home:
            self.g.update(ROOT=Path(home), tempfile=tempfile, Path=Path,
                          PACKAGED_SHA=hashlib.sha256(self.native).hexdigest(),
                          sys=SimpleNamespace(stdin=SimpleNamespace(buffer=io.BytesIO(self.native))))
            seen = []
            def install(state, version, pkg=None):
                seen.append((version, pkg.read_bytes() if pkg else None))
            self.g["install_codex"] = install
            version = self.g["PACKAGED_CLI"]
            update = self.g["update_codex"]
            self.assertRaises(self.error, update, self.args, {})
            self.assertRaises(self.error, update, {**self.args, "version": version}, {})
            self.assertRaises(self.error, update, dict(version="", cli_size=len(self.native)), {})
            update(dict(version=version, cli_size=len(self.native)), {})
            update(dict(version=""), {})
            self.assertEqual(seen, [(version, self.native), ("", None)])
            self.assertEqual(list(Path(home).iterdir()), [])

    def test_online_metadata(self):
        stable = self.g["PACKAGED_CLI"]
        filename = "/@openai/codex/-/codex-" + stable + "-linux-x64.tgz"
        meta = dict(name="@openai/codex", version=stable + "-linux-x64",
                    dist=dict(tarball="https://registry.npmjs.org" + filename,
                              integrity=self.g["PACKAGED_INTEGRITY"]))
        self.g["get_npm"] = lambda q, limit: {"version": stable} if q.endswith("/latest") else meta
        self.assertEqual(self.g["official_release"](""), (stable, filename, meta["dist"]["integrity"]))
        meta["dist"]["tarball"] = "https://example.test" + filename
        self.assertRaises(self.error, self.g["official_release"], stable)

    @unittest.skipUnless(os.environ.get("CAVEMAN_TEST_CLI_BUNDLE"), "optional native archive")
    def test_real_linux_payload(self):
        version = self.g["PACKAGED_CLI"]
        pkg = Path(os.environ["CAVEMAN_TEST_CLI_BUNDLE"]) / f"codex-{version}-linux-x64.tgz"
        with tempfile.TemporaryDirectory() as folder, pkg.open("rb") as raw:
            def read(n):
                if raw.tell() == 0 and n == len(self.payload):
                    return self.payload
                return raw.read(n)
            self.g["sys"] = SimpleNamespace(stdin=SimpleNamespace(buffer=SimpleNamespace(read=read)))
            self.args["cli_size"] = pkg.stat().st_size
            buf, path = self.g["receive_bundle"](self.args, Path(folder))
            self.assertEqual(buf, self.payload)
            with path.open("rb") as f:
                digest = base64.b64encode(hashlib.file_digest(f, "sha512").digest()).decode()
            self.assertEqual("sha512-" + digest, self.g["PACKAGED_INTEGRITY"])


if __name__ == "__main__":
    unittest.main()
