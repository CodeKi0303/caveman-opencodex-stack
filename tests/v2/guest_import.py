"""Test-only receiver for an encrypted, revocable ordinary-user enrollment."""
import sys,json,hashlib,os,subprocess,base64,tempfile
from pathlib import Path
os.umask(0o077)
a=json.loads(sys.stdin.buffer.readline(512*1024))
binary=Path.home()/".local/share/caveman-control/bin/caveman-client"
assert binary.is_file() and not binary.is_symlink() and binary.stat().st_uid==os.getuid()
assert hashlib.sha256(binary.read_bytes()).hexdigest()==a["client_sha"]
with tempfile.TemporaryDirectory(prefix=".cave-user-probe-") as directory:
    temp=Path(directory)
    file=temp/"remote.caveconn"
    file.write_bytes(base64.b64decode(a["encrypted"],validate=True))
    environment={"HOME":directory,"PATH":"/usr/sbin:/usr/bin:/sbin:/bin","CAVEMAN_CLIENT_HOME":str(temp/"client"),"CODEX_HOME":str(temp/"codex")}
    def action(*args,data=b""):
        result=subprocess.run([str(binary),*args],env=environment,cwd=temp,input=data,
                           capture_output=True,timeout=28,check=True)
        return json.loads(result.stdout)
    extra=["--allow-forward"] if a["forward"] else []
    issued=action("import",str(file),"--password-stdin",*extra,data=(a["passphrase"]+"\n").encode())
    assert issued["imported"]==a["device"]
    state=action("status")
    assert not state["admin"] and not state["applied"]
    count=action("sync")["models"]
print(json.dumps({"ok":True,"admin":False,"count":count}))
