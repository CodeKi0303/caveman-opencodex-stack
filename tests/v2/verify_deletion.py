"""Run the static cavectl against isolated system and user unit fixtures.
Arguments: musl cavectl, static fixture_manager executable, optional release ZIP.
Requires root for a disposable chroot. No host service or Podman calls are used.
"""
from contextlib import contextmanager
from pathlib import Path
import fcntl
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


def load_release(path, tool):
    """Check the bundled executables and use the release actually paired with the UI."""
    source = Path(__file__).resolve().parents[2] / "crates/windows/src"
    script = (source / "bootstrap.sh").read_text()
    pins = (source / "bootstrap.rs").read_text()
    with zipfile.ZipFile(path) as release:
        payload = release.read("caveman-linux-x86_64.tar.gz")
        gui = release.read("ControlRoom.exe")
    with tarfile.open(fileobj=io.BytesIO(payload), mode="r:gz") as tar:
        control = tar.extractfile("bin/cavectl").read()
        issuer = tar.extractfile("bin/caveman-client").read()
    assert control == tool.read_bytes()
    digests = []
    for name, data in zip(["SHA256", "CAVECTL_SHA256", "ISSUER_SHA256"], [payload, control, issuer]):
        digest = hashlib.sha256(data).hexdigest()
        assert f'const {name}: &str = "{digest}";' in pins and digest.encode() in gui
        digests.append(digest)
    assert script.encode() in gui
    return payload, script, " ".join(digests)


def add_bootstrap_tools(jail):
    """Copy local system binaries and their libraries, never any account data."""
    loader = "/lib64/ld-linux-x86-64.so.2"
    def copy_file(src):
        dst = jail / str(src).lstrip("/")
        if not dst.exists():
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(src, dst)
    copy_file(loader)
    for name in "bash id getent stat awk uname mktemp cat sha256sum cut env tar gzip rm".split():
        src = "/usr/bin/" + name
        copy_file(src)
        libs = subprocess.check_output([loader, "--list", src], env={"LC_ALL": "C"}, text=True)
        for lib in re.findall(r"(?:^|\s)(/[^\s]+)", libs):
            copy_file(lib)
    (jail / "bin").symlink_to("usr/bin")
    (jail / "usr/bin/sh").symlink_to("bash")
    (jail / "run/systemd/system").mkdir(parents=True)
    etc = jail / "etc"
    etc.mkdir(exist_ok=True)
    (etc / "os-release").write_text("ID=ubuntu\nVERSION_ID=24.04\n")
    (etc / "nsswitch.conf").write_text("passwd: files\ngroup: files\n")
    (etc / "passwd").write_text("root:x:0:0::/root:/bin/bash\nowner:x:1002:1002::/home/owner:/bin/bash\n")
    (etc / "group").write_text("root:x:0:\nowner:x:1002:\n")
    (etc / "login.defs").write_text("UID_MIN 1000\n")


def exercise(tool, fixture, uid, release=None):
    user = "root" if uid == 0 else "owner"
    base = "/root" if uid == 0 else "/home/owner"
    with tempfile.TemporaryDirectory(prefix="caveman-deletion-test-") as tmp:
        jail = Path(tmp)
        jail.chmod(0o755)
        (jail / "test-fixture").touch()
        home = jail / base[1:]
        home.mkdir(parents=True, mode=0o700)
        manager = home / "manager"
        manager.mkdir(mode=0o700)
        for path in (home, manager):
            os.chown(path, uid, uid)
        for part in ("dev", "usr/bin", "tmp"):
            (jail / part).mkdir(parents=True)
        (jail / "tmp").chmod(0o1777)
        (jail / "dev/null").touch()
        (jail / "dev/null").chmod(0o666)
        (jail / "dev/urandom").write_bytes(os.urandom(64))
        for name in ["cavectl", "systemctl", "podman", "openssl", "curl"]:
            dest = jail / "usr/bin" / name
            shutil.copyfile(tool if name == "cavectl" else fixture, dest)
            dest.chmod(0o755)
        def isolate():
            os.chroot(jail)
            os.chdir(base)
            os.setgroups([])
            os.setgid(uid)
            os.setuid(uid)
            os.umask(0o077)
        def call(*args, failure=None):
            result = subprocess.run(
                ["/usr/bin/cavectl", *args, "--json"],
                env={"HOME": base, "USER": user, "PATH": "/usr/bin"},
                preexec_fn=isolate, capture_output=True, timeout=12,
            )
            if failure is not None:
                assert result.returncode != 0 and failure.encode() in result.stderr, (args[0], failure, result.returncode)
                return None
            assert result.returncode == 0, (args[0], result.returncode)
            return json.loads(result.stdout)
        def install(name):
            return call("install", name, "--bind", "127.0.0.1", "--image", "localhost/test:v2")
        def mark(name):
            p = manager / name
            p.touch()
            return p
        def history():
            return (manager / "calls").read_text().splitlines()
        storage = home / ".local/share/caveman"
        instances = storage / "instances"
        archive = storage / "deleted"
        unit_dir = home / ".config/containers/systemd" if uid else jail / "etc/containers/systemd"
        unit = unit_dir / "caveman-demo.container"
        target = instances / "demo"
        item = install("demo")
        install("other")
        fingerprint = item["fingerprint_sha256"]
        marker = target / "state/maintenance"
        active = manager / "active-caveman-demo"
        def delete(name="demo", confirmation="demo", pin=fingerprint, problem=None):
            return call("delete", name, "--confirm", confirmation, "--fingerprint", pin, failure=problem)
        def via_upload(confirm="demo", owner=user, corrupt=False, failure=None, extra=""):
            payload, script, digests = release
            # Same quoting and stdin as bootstrap::maintenance_command. Only
            # execute it after chroot and a switch to the synthetic identity.
            quoted = script.replace("'", "'\\''")
            command = (f"exec bash -c '{quoted}' bootstrap maintenance '{owner}' {digests} "
                       f"delete demo --confirm {confirm} --fingerprint {fingerprint}{extra}")
            proc = subprocess.run(
                ["/usr/bin/bash", "--noprofile", "--norc", "-c", command],
                input=payload[:-1] if corrupt else payload, preexec_fn=isolate,
                env={"HOME": base, "USER": user, "PATH": "/usr/bin"},
                capture_output=True, timeout=15,
            )
            assert not list((jail / "tmp").iterdir())
            if failure:
                assert proc.returncode and proc.stdout.strip() == b"CAVE2_ERROR|" + failure.encode(), failure
                return None
            assert proc.returncode == 0, ("uploaded maintenance", proc.returncode)
            return json.loads(proc.stdout)
        def intact():
            assert target.is_dir() and unit.is_file() and active.is_file()
            assert not marker.exists()
            assert [r["name"] for r in call("list")] == ["demo", "other"]
        intact()
        before = history()
        if release:
            add_bootstrap_tools(jail)
            via_upload(owner="other", failure="wrong_owner")
            via_upload(corrupt=True, failure="checksum")
            via_upload(confirm="other", failure="command")
            via_upload(extra=" --force", failure="command")
            via_upload(extra=" --remove-image --remove-image", failure="command")
            intact()
        delete(confirmation="other", problem="confirmation does not match")
        delete(pin="0"*64, problem="identity changed")
        delete(name="../other", problem="invalid value")
        with directory_lock(instances):
            delete(problem="another cavectl operation")
        original = unit.read_bytes()
        unit.write_bytes(original+b"# edited\n")
        delete(problem="Quadlet differs")
        unit.write_bytes(original)
        backup = unit.with_suffix(".orig")
        unit.rename(backup)
        unit.symlink_to(backup.name)
        delete(problem="must be user-owned")
        unit.unlink()
        backup.rename(unit)
        archive.symlink_to("instances/other", target_is_directory=True)
        delete(problem="must be user-owned")
        archive.unlink()
        for flag, problem in (("shadow", "unrelated systemd"), ("transition", "changing state"),
                              ("foreign", "unrelated container"), ("unhealthy", "curl failed")):
            f = mark(flag)
            delete(problem=problem)
            f.unlink()
            intact()
        assert history() == before
        f = mark("stop-fails")
        delete(problem="systemctl")
        f.unlink()
        intact()
        mark("fail-reload")
        delete(problem="systemctl failed")
        assert unit.read_bytes() == original
        intact()
        orphan, running = mark("orphan"), mark("still-running")
        delete(problem="running or unrelated container")
        orphan.unlink()
        running.unlink()
        intact()
        f = mark("shadow-after")
        delete(problem="already in use")
        f.unlink()
        intact()
        assert not list(archive.iterdir())
        (target / "state/user-setting").write_text("fixture")
        (target / "backups/journal").write_text("fixture")
        (target / "state/link").symlink_to("/unrelated")
        untouched = jail / "unrelated"
        untouched.write_text("kept")
        previous_inode = target.stat().st_ino
        other_inode = (instances / "other").stat().st_ino
        def hashes(path):
            return {p.relative_to(path): hashlib.sha256(p.read_bytes()).digest()
                    for p in path.rglob("*") if not p.is_symlink() and p.is_file()}
        saved = hashes(target)
        live = hashes(instances / "other")
        mark("in-flight")
        mark("orphan")
        before = len(history())
        receipt = via_upload() if release else delete()
        assert history()[before:] == ["wait", "stop caveman-demo", "rm exact id", "reload"]
        assert receipt["deleted"] == "demo" and [r["name"] for r in receipt["pods"]] == ["other"]
        assert re.fullmatch(r"demo-[0-9]{1,20}-[a-zA-Z0-9]{10}", receipt["archive"])
        assert not target.exists() and not unit.exists() and not active.exists()
        retained = archive / receipt["archive"]
        assert retained.parent == archive and retained.stat().st_mode & 0o777 == 0o700
        assert retained.stat().st_uid == uid and archive.stat().st_uid == uid
        assert (retained / "quadlet.backup").read_bytes() == original
        assert (retained / "instance").stat().st_ino == previous_inode
        assert hashes(retained / "instance") == saved
        assert (retained / "instance/state/link").is_symlink() and untouched.read_text() == "kept"
        assert hashes(instances / "other") == live and (instances / "other").stat().st_ino == other_inode
        assert (manager / "active-caveman-other").is_file()
        assert len(call("list")) == 1
        (manager / "orphan").unlink()
        install("demo")
        call("stop", "demo")
        before = len(history())
        second = delete()
        assert history()[before:] == ["reload"] and second["archive"] != receipt["archive"]
        assert len(list(archive.iterdir())) == 2
        final = delete("other", "other")
        assert final["pods"] == [] and call("list") == []
        assert len(list(archive.iterdir())) == 3

        # A service rejected by Quadlet 4.9 is absent from systemd but its
        # validated unit file and data still belong to this registration.
        def legacy():
            install("demo")
            call("stop", "demo")
            assert b"PodmanArgs=--http-proxy=false" in unit.read_bytes()
            unit.write_bytes(unit.read_bytes().replace(b"PodmanArgs=--http-proxy=false", b"HttpProxy=false"))
            mark("podman49")
            assert call("list")[0]["service_state"] == "missing"
        legacy()
        saved = unit.read_bytes()
        f = mark("no-manager")
        delete(problem="service query unavailable")
        f.unlink()
        assert unit.read_bytes() == saved
        mark("fail-reload")
        delete(problem="systemctl failed")
        assert unit.read_bytes() == saved and target.is_dir()
        if release:
            outcome = via_upload(extra=" --remove-image")
        else:
            outcome = call("delete","demo","--confirm","demo","--fingerprint",fingerprint,"--remove-image")
        assert outcome["image_cleanup"]=="custom" and outcome["pods"]==[] and call("list")==[]
        assert (archive/outcome["archive"]/"quadlet.backup").read_bytes()==saved
        legacy()
        assert call("start","demo")["active"] and b"PodmanArgs=--http-proxy=false" in unit.read_bytes()
        call("stop","demo")
        (manager/"podman49").unlink()
        f = mark("failed")
        assert call("list")[0]["service_state"]=="failed"
        assert delete()["pods"]==[] and not f.exists()
        install("demo")
        call("stop","demo")
        f=mark("auto-restart")
        assert call("list")[0]["service_state"]=="retrying"
        orphan=mark("container-caveman-demo")
        wrong=mark("wrong-image")
        delete(problem="running or unrelated container")
        wrong.unlink()
        assert target.is_dir() and f.exists() and orphan.exists()
        assert delete()["pods"]==[] and not f.exists() and not orphan.exists()
        assert not unit.exists() and not target.exists() and call("list")==[]
        print("isolation="+user+" missing_unit_legacy_repair_failed_autorestart_wrong_image_retained_ok")
        def bundled(n):
            call("install",n,"--bind","127.0.0.1","--image","localhost/caveman-stack:v2.0.0-alpha.3")
            call("stop",n)
        def clean():
            if release:
                return via_upload(extra=" --remove-image")
            return call("delete","demo","--confirm","demo","--fingerprint",fingerprint,"--remove-image")
        mark("alpha3")
        bundled("demo")
        bundled("other")
        result=clean()
        assert result["image_cleanup"]=="shared_pod" and len(result["pods"])==1
        assert not (manager/"missing-image").exists()
        assert delete("other","other")["image_cleanup"]=="kept"
        for flag,expected in [("foreign-consumer","shared_container"),("extra-tag","other_tags"),
                              ("metadata-error","unverified"),("missing-image","absent"),("image-rm-error","failed")]:
            bundled("demo")
            value=mark(flag)
            before=history().count("image exact id")
            result=clean()
            assert result["image_cleanup"]==expected and result["pods"]==[] and not target.exists()
            assert history().count("image exact id")==before+int(expected=="failed")
            value.unlink()
        bundled("demo")
        mark("fail-reload")
        call("delete","demo","--confirm","demo","--fingerprint",fingerprint,"--remove-image",failure="systemctl failed")
        assert not (manager/"missing-image").exists() and target.is_dir()
        result=clean()
        assert result["image_cleanup"]=="removed" and result["pods"]==[] and call("list")==[]
        assert (manager/"missing-image").exists()
        print("isolation="+user+" image_shared_stopped_pod_vs_code_alias_absent_failure_rollback_removed_ok")
        print("isolation="+user+" active,stopped,empty,archive,identity,permissions,lock,rollback,orphan,reinstall,other_ok"
              + (",packaged_upload_ok" if release else ""))

@contextmanager
def directory_lock(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield
    finally:
        os.close(fd)

if __name__ == "__main__":
    if not __debug__ or os.geteuid() != 0:
        raise RuntimeError("Run the harness as root with assertions enabled")
    binary = Path(sys.argv[1])
    release = load_release(Path(sys.argv[3]), binary) if len(sys.argv) > 3 else None
    for identity in [0, 1002]:
        exercise(binary, Path(sys.argv[2]), identity, release)
