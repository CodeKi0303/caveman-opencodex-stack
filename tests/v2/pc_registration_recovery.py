"""Linux registration recovery test for a private throwaway namespace.

The harness supplies one pristine, isolated home and the verified Linux tools.
It must never be run against a real login, server or client configuration.
"""
import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import secrets
import socket
import ssl
import subprocess
import sys
import tarfile

HOME = Path("/tmp/hub-user")
FILES = Path("/tmp/fixture")
POD = HOME / ".local/share/caveman/instances/demo"
STORE = HOME / ".local/share/caveman-control"
CLIENT = HOME / ".local/bin/caveman-client"
ENV = dict(os.environ, CAVEMAN_CLIENT_HOME=str(STORE / "client"), CODEX_HOME=str(HOME / ".codex"))


def run(*args, data=None, env=ENV, success=True):
    result = subprocess.run(args, input=data, env=env, capture_output=True, timeout=25)
    assert bool(result.returncode == 0) == success
    return result.stdout


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def registration(name):
    records = json.loads((POD / "secrets/devices.json").read_bytes())["devices"]
    rows = [d for d in records if d["id"] == name and not d["revoked"]]
    assert len(rows) == 1
    return rows[0].get("member", name)


def binding(source, settings):
    command = "import sys; b=sys.stdin.buffer; src=b.read(int(b.readline(10))); exec(compile(src,'<control-room>','exec'))"
    frame = str(len(source)).encode() + b"\n" + source + json.dumps(settings).encode() + b"\n"
    return json.loads(run("/usr/bin/python3", "-I", "-B", "-c", command, data=frame))


def test():
    assert os.geteuid() == 61234 and pwd.getpwuid(61234).pw_name == "hubtest"
    assert socket.if_nameindex() == [(1, "lo")]
    assert os.uname().nodename == "hub-recovery-fixture"
    assert Path.home() == HOME and not list(HOME.iterdir())
    os.umask(0o077)
    tar = FILES / "caveman-linux-x86_64.tar.gz"
    assert digest(tar.read_bytes()) == "47e5cd829e3a4df60a23cb65000360e8820027274026351ccdb45395901a3f24"
    with tarfile.open(tar, "r:gz") as archive:
        program = archive.extractfile("bin/caveman-client").read()
    assert digest(program) == "f75ffbd56d9b9fdfd0ce70c1cc2f230bb8607c377c191c2ce761ad805cfffccc"
    for path in (CLIENT, STORE / "bin/caveman-client"):
        path.parent.mkdir(parents=True)
        path.write_bytes(program)
        path.chmod(0o700)
    (POD / "certs").mkdir(parents=True)
    (POD / "secrets").mkdir()
    (POD / "secrets/devices.json").write_text('{"devices":[]}')
    ip = "192.168.77.42"
    crt = POD / "certs/server.crt"
    run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
        "-subj", "/CN=demo", "-addext", "subjectAltName=IP:" + ip,
        "-keyout", POD / "certs/private.pem", "-out", crt)
    (POD / "instance.json").write_text(json.dumps(dict(bind=ip, port=18787, auth="forward")))
    agent = (FILES / "pc_agent.py").read_bytes()
    ssh = (FILES / "ssh.rs").read_text()
    def fragment(symbol):
        return re.search(r'const ' + symbol + r': &str = r#"(.*?)"#;', ssh, re.S)[1]
    pair = fragment("SESSION") + fragment("PAIR")
    secret = secrets.token_urlsafe(32).encode() + b"\n"

    def issue(name, other=""):
        path = HOME / (name + ".caveconn")
        flags = ["--same-user-as", other] if other else []
        run(CLIENT, "issue", "demo", name, "--out", path, "--password-stdin", "--port", "19088",
            *flags, data=secret)
        return path

    issue("original")
    issue("separate")
    linux = "linuxfixture"
    device_file = issue(linux, "original")
    assert registration(linux) == "original"
    run(CLIENT, "import", device_file, "--password-stdin", "--allow-forward", data=secret)
    pin = digest(ssl.PEM_cert_to_DER_cert(crt.read_text()))
    def group(member):
        return digest(b"caveman-remote-account-v1\0" + member.encode())
    def allowed(name, account):
        return digest((group(account) + "/" + name).encode())
    record = dict(kind="caveman.control.1", uid=os.getuid(), device=linux, ip=ip,
                  auth="forward", port=18787, local=19088, scope=group("original"),
                  version="0.177.4", fingerprint=pin, client_sha=digest(program))
    (STORE / "control.json").write_text(json.dumps(record))
    setup = dict(op="check-binding", ip=ip, port=18787, auth="forward",
                 fingerprint=pin, scope=group("separate"), allowed=[allowed("separate", "separate")])
    def snapshot():
        return {str(f.relative_to(STORE)): digest(f.read_bytes()) for f in STORE.rglob("*") if f.is_file()}
    prior = snapshot()
    offer = binding(agent, setup)
    assert offer == dict(ok=True, binding="owner", device=linux, account="hubtest")
    for op in ("install", "status", "sync", "cli-login", "on", "off", "update"):
        assert binding(agent, {**setup, "op": op}).get("error") == "wrong_user"
    assert binding(agent, {**setup, "fingerprint": "a" * 64}).get("error") == "different_server"
    assert binding(agent, {**setup, "port": 18788}).get("error") == "different_server"
    assert prior == snapshot()
    print("Verified conflicting membership, blocked foreign actions, SSH owner and matching Pod")
    new_name = "winpc" + secrets.token_hex(6)
    sealed = run("/bin/sh", "-c", pair, "caveman", "hubtest", "demo", new_name,
                 "19091", "no", linux, data=secret)
    assert sealed.startswith(b"CAVEV2") and registration(new_name) == registration(linux)
    assert registration("separate") == "separate"
    assert not list(HOME.glob(".caveman-pair.*"))
    path = HOME / "new.caveconn"
    path.write_bytes(sealed)
    newenv = dict(ENV, CAVEMAN_CLIENT_HOME=str(HOME / "second"))
    run(CLIENT, "import", path, "--password-stdin", "--allow-forward", data=secret, env=newenv)
    summary = json.loads(run(CLIENT, "status", env=newenv))
    assert summary["profile"] == new_name and not summary["admin"] and summary["port"] == 19091
    same = dict(setup, scope=group("original"), allowed=[allowed(n, "original") for n in (linux, new_name)])
    assert binding(agent, same)["binding"] == "current"
    assert binding(agent, {**same, "allowed": []})["binding"] != "current"
    assert binding(agent, setup)["binding"] == "owner"
    assert not (HOME / ".codex/auth.json").exists()
    assert prior == snapshot()
    run(CLIENT, "devices", "demo", "--revoke", linux)
    run("/bin/sh", "-c", pair, "caveman", "hubtest", "demo", "winpcf00d",
        "19092", "no", linux, data=secret, success=False)
    assert not list(HOME.glob(".caveman-pair.*"))
    print("Verified non-admin link, unchanged Linux state, preserved original group and rejection of revoked issuer")


if __name__ == "__main__":
    try:
        test()
    except Exception as exc:
        line = sys.exc_info()[2]
        while line.tb_next:
            line = line.tb_next
        print("Isolated test failure", type(exc).__name__, line.tb_lineno)
        sys.exit(1)
