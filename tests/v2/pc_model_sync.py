"""Offline guards for the managed SSH/WSL model settings operation."""
import unittest
from unittest.mock import Mock, patch

from pc_device_login import agent


class ModelSync(unittest.TestCase):
    def setUp(self):
        self.g = agent()
        self.state = dict(device="pcl"+"a"*24, scope="b"*64, local=19444, client_sha="c"*64)
        self.request = dict(op="force-sync", expected_device=self.state["device"], confirmed=True,
                            scope=self.state["scope"], client_sha=self.state["client_sha"])
        self.client = Mock(return_value=dict(state="applied"))
        self.g.update(CLIENT="fixture", file_id=lambda _: self.state["client_sha"],
                      client=self.client, verify_owner=Mock(),
                      check_connection=Mock(return_value=dict(applied=True)),
                      bridge_alive=Mock(return_value=True),
                      endpoint=Mock(return_value=dict(active_requests=0)), verify=Mock())

    def run_sync(self, **args):
        return self.g["model_status"]({**self.request, **args}, self.state)

    def test_force_is_explicit_and_checks_device(self):
        self.assertEqual(self.run_sync()["sync_state"], "applied")
        self.g["verify_owner"].assert_called_once_with(self.request, self.state)
        self.g["verify"].assert_called_once_with(self.state, settings=False)
        self.client.assert_called_once_with("sync-settings", "--force", "--confirm", code="model_sync")

    def test_no_implicit_force(self):
        for op, flags in [("status", ["--check"]), ("sync", [])]:
            with self.subTest(op=op):
                self.client.reset_mock()
                self.run_sync(op=op)
                self.client.assert_called_once_with("sync-settings", *flags, code="model_sync")

    def test_missing_approval_changed_device_or_foreign_scope(self):
        for bad in (dict(confirmed=False), dict(confirmed=1), dict(expected_device="changed"),
                    dict(scope="changed"), dict(client_sha="old")):
            with self.subTest(bad=bad), self.assertRaises(self.g["Problem"]):
                self.run_sync(**bad)
        self.client.assert_not_called()

    def test_idle_managed_bridge_and_verified_tool_required(self):
        for fn, value in [("endpoint", {"active_requests": 3}), ("endpoint", {}),
                          ("bridge_alive", False), ("file_id", "modified"),
                          ("check_connection", {"applied": False})]:
            with self.subTest(fn=fn), patch.dict(self.g, {fn: Mock(return_value=value)}):
                with self.assertRaises(self.g["Problem"]):
                    self.run_sync()
        self.client.assert_not_called()

    def test_diagnostics_are_allowlisted(self):
        for state, reason in [("conflict", "model"), ("error", "journal"),
                              ("conflict", "mcp_servers.caveman"), ("error", "catalog_write")]:
            with self.subTest(reason=reason):
                self.client.return_value = dict(state=state, reason=reason, path="fixture-private")
                self.assertEqual(self.run_sync(op="status"), dict(sync_state=state, sync_reason=reason))
        self.client.return_value = dict(state="error", reason="fixture-private")
        self.assertEqual(self.run_sync()["sync_reason"], "sync")

    def test_old_client_not_asked_to_force_or_diagnose(self):
        self.assertEqual(self.run_sync(op="status", client_sha="prior")["sync_reason"], "client_update")
        self.client.assert_not_called()


if __name__ == "__main__":
    unittest.main()
