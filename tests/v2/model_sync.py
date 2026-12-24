"""Run with CAVEMAN_TEST_CLIENT set to a built Linux caveman-client.

Exercise the real CLI, config, journal and pinned TLS requests in the
temporary home and loopback server provided by pc_enrollment.
"""
import json
import stat
import tomllib
import unittest

import pc_enrollment


class Gateway(pc_enrollment.Catalog):
    def reply(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.server.reads.append(self.path)
        if self.path == "/v1/codex/sync":
            self.reply(self.server.preference)
        elif self.path == "/v1/catalog":
            self.reply({"models": [{"slug": "fixture"}, {"slug": "local/test"}]})
        elif self.path == "/v1/codex/group":
            self.reply({"preference": self.server.preference,
                        "devices": [{"current": True, "state": "conflict"}]})
        else:
            self.send_error(404)

    def do_POST(self):
        if self.path != "/v1/codex/status":
            self.send_error(404)
            return
        self.server.reports.append(json.loads(self.rfile.read(int(self.headers["Content-Length"]))))
        self.reply({"received": True})


class ModelSync(unittest.TestCase):
    def test_settings(self):
        fixture = pc_enrollment.Enrollment()
        self.addCleanup(fixture.doCleanups)
        fixture.setUp()
        self.g = fixture.g
        # Use the enrolled external-CLI device, before restore and forget.
        fixture.reconnect = self.exercise
        fixture.real_enrollment(True)

    def exercise(self, check, state, server, bridge, archive):
        g = self.g
        server.reads, server.reports = [], []
        pref = server.preference = dict(revision=5, model="local/test", automatic=False)
        server.RequestHandlerClass = Gateway
        cfg = g["CFG"]
        journal = g["STORE"] / "managed.json"
        catalog = g["STORE"] / ("catalog-" + state["device"] + ".json")
        backups = g["STORE"] / "sync-backups"
        force = ("--force", "--confirm")

        def snapshot():
            return [(p.stat().st_mtime_ns, pc_enrollment.digest(p.read_bytes()))
                    for p in (cfg, journal, catalog)]

        def sync(expected, *flags, reason=None):
            before = snapshot()
            reads, posts = len(server.reads), len(server.reports)
            result = g["client"]("sync-settings", *flags)
            wanted = dict(state=expected, revision=pref["revision"])
            if reason:
                wanted["reason"] = reason
            self.assertEqual(result, wanted)
            if "--check" in flags:
                self.assertEqual(server.reads[reads:], ["/v1/codex/sync"])
                self.assertEqual(len(server.reports), posts)
                self.assertEqual(snapshot(), before)
            else:
                self.assertEqual(len(server.reports), posts + 1)
                # Only the original gateway schema crosses the wire.
                report = server.reports[-1].copy()
                if expected == "applied":
                    self.assertRegex(report.pop("catalog"), r"^[a-f0-9]{64}$")
                self.assertEqual(report, dict(platform="linux", revision=pref["revision"],
                                              state="conflict" if expected == "error" else expected))

        def model():
            return tomllib.loads(cfg.read_text())["model"]

        sync("waiting", "--check")
        self.assertEqual(g["client"]("my-models")["devices"][0]["state"], "waiting")
        sync("applied")
        self.assertEqual(g["client"]("my-models")["devices"][0]["state"], "pending")
        self.assertEqual(model(), "local/test")
        self.assertTrue("# user settings" in cfg.read_text(), "Lost the comment above model")

        # Codex may reformat a key and add its own fields without changing
        # any managed value. These changes must survive ordinary and forced sync.
        extra = "model_reasoning_effort = 'high'\n"
        timeout = "startup_timeout_sec = 45\n"
        cfg.write_text(extra + cfg.read_text().replace('"local/test"', "'local/test' # formatted")
                       .replace("[mcp_servers.caveman]\n", "[mcp_servers.caveman]\n" + timeout))
        self.assertIn("# formatted", cfg.read_text())
        sync("applied", "--check")
        sync("applied")
        pref.update(revision=4, model="fixture")
        before = snapshot()
        sync("conflict", "--check", reason="revision")
        sync("conflict", reason="revision")
        self.assertEqual(snapshot(), before)

        pref.update(revision=6, model="local/test")
        cfg.write_text(cfg.read_text().replace("'local/test'", "'user-override'"))
        before = snapshot()
        sync("conflict", "--check", reason="model")
        sync("conflict", reason="model")
        current = g["client"]("my-models")["devices"][0]
        self.assertEqual((current["state"], current["reason"]), ("conflict", "model"))
        reads = len(server.reads)
        for flags in [("--force",), ("--confirm",), ("--check", *force)]:
            rejected = g["proc"](str(g["CLIENT"]), "sync-settings", *flags, quiet=True)
            self.assertNotEqual(rejected.returncode, 0)
        self.assertEqual(len(server.reads), reads)
        self.assertEqual(snapshot(), before)
        self.assertFalse(backups.exists())

        # A replaced Pod can have a lower revision than the local journal.
        # Discarding the old revision still requires explicit confirmation.
        pref.update(revision=4)
        sync("applied", *force)
        sync("applied", "--check")
        self.assertEqual(model(), "local/test")
        self.assertIn(extra, cfg.read_text())
        self.assertIn(timeout, cfg.read_text())
        pair, = backups.iterdir()
        for path, (_, original) in zip((pair / "config.toml", pair / "managed.json"), before):
            self.assertEqual(pc_enrollment.digest(path.read_bytes()), original)
            self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        self.assertEqual(stat.S_IMODE(pair.stat().st_mode), 0o700)

        valid = cfg.read_text()
        for prefix, expected, reason in [("model = [\n", "error", "config_parse"),
                                         ("profile = 'other'\n", "conflict", "profile")]:
            cfg.write_text(prefix + valid)
            before = snapshot()
            sync(expected, "--check", reason=reason)
            sync(expected, *force, reason=reason)
            self.assertEqual(snapshot(), before)
            self.assertEqual(list(backups.iterdir()), [pair])
        cfg.write_text(valid)
        pref.update(revision=7, model="missing")
        before = snapshot()
        sync("unavailable", *force, reason="unavailable")
        self.assertEqual(snapshot(), before)
        self.assertEqual(list(backups.iterdir()), [pair])
        pref.update(revision=8, model=None)
        sync("applied")
        sync("applied", "--check")
        self.assertEqual(model(), "fixture")
        self.assertIn(extra, cfg.read_text())
        self.assertIn(timeout, cfg.read_text())
        # Remove only test additions for Enrollment's byte-exact restore check.
        cfg.write_text(cfg.read_text().replace(extra, "").replace(timeout, "")
                       .replace(" # formatted", ""))


if __name__ == "__main__":
    unittest.main()
