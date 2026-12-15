"""Exercise the real Rust/Win32 control panel in an empty temporary profile."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]


def check_ui():
    tree = subprocess.check_output(
        ["cargo", "tree", "--locked", "-p", "caveman-windows", "--target", "x86_64-pc-windows-msvc",
         "--edges", "normal", "--prefix", "none"], cwd=ROOT, text=True)
    names = {line.split()[0].lower() for line in tree.splitlines() if line.strip()}
    assert not names.intersection({"wry", "webview2-com", "webview2-com-sys", "webkit2gtk"})
    print("Native control dependency check passed.")
    if sys.platform != "win32":
        print("Run the native window fixture on Windows.")
        return
    with tempfile.TemporaryDirectory(prefix="hub-ui-") as temp:
        home = Path(temp)
        env = {k: v for k, v in os.environ.items()
               if not k.upper().startswith(("OPENAI_", "CAVEMAN_", "CODEX_", "CLAUDE_", "WEBVIEW2_"))}
        env.update(CAVEMAN_UI_CHECK="empty-local-profile",
                   CAVEMAN_CLIENT_HOME=str(home / "client"), CODEX_HOME=str(home / "codex"),
                   CLAUDE_CONFIG_DIR=str(home / "claude"), CLAUDE_USER_DATA_DIR=str(home / "desktop"),
                   WEBVIEW2_BROWSER_EXECUTABLE_FOLDER=str(home / "no-web-engine"))
        subprocess.run(["cargo", "test", "--locked", "-p", "caveman-windows", "--lib", "--",
                        "control::tests::native_control_room", "--ignored", "--exact", "--test-threads=1",
                        "--nocapture"], cwd=ROOT, env=env, check=True)
        assert not (home / "client/active").exists()
        assert not (home / "codex/auth.json").exists()


if __name__ == "__main__":
    check_ui()
