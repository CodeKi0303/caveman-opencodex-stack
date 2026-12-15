"""Control Room's per-user Linux installer. Inputs arrive only through the app's pipe."""
import base64
import fcntl
import hashlib
import http.client
import io
import ipaddress
import json
import os
import platform
import pwd
import re
import secrets
import shutil
import socket
import ssl
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from pathlib import Path

LIMIT=1024*1024
UID=os.geteuid()
ACCOUNT=pwd.getpwuid(UID)
HOME=Path(ACCOUNT.pw_dir)
ROOT=HOME/".local/share/caveman-control"
BINDIR=ROOT/"bin"
CLIENT=BINDIR/"caveman-client"
CLI=BINDIR/"codex"
LINK=HOME/".local/bin/codex"
CONF=HOME/".codex"
CFG=CONF/"config.toml"
STORE=ROOT/"client"
MARK=ROOT/"control.json"
UNIT="caveman-control-bridge.service"
SERVICE=HOME/".config/systemd/user"/UNIT
ENDPOINT="registry.npmjs.org"
ENV={"HOME":str(HOME),"USER":ACCOUNT.pw_name,"LOGNAME":ACCOUNT.pw_name,
    "PATH":str(BINDIR)+":/usr/sbin:/usr/bin:/sbin:/bin",
    "LANG":"C.UTF-8","LC_ALL":"C.UTF-8","NO_COLOR":"1",
    "XDG_RUNTIME_DIR":"/run/user/"+str(UID),"DBUS_SESSION_BUS_ADDRESS":"unix:path=/run/user/"+str(UID)+"/bus",
    "CODEX_HOME":str(CONF),"CAVEMAN_CLIENT_HOME":str(STORE)}

class Problem(Exception):
    pass

def need(condition,code):
    if not condition:
        raise Problem(code)

def read_json(path):
    need(not path.is_symlink() and path.is_file() and path.stat().st_size<20*LIMIT,"file")
    return json.loads(path.read_bytes())

def private_dir(folder):
    need(folder.is_relative_to(HOME) and HOME.is_dir() and HOME.resolve()==HOME
         and HOME.stat().st_uid==UID,"home")
    current=HOME
    for part in folder.relative_to(HOME).parts:
        current=current/part
        need(part not in (".","..") and not current.is_symlink(),"unsafe")
        current.mkdir(exist_ok=True,mode=0o700)
        st=current.stat()
        need(current.is_dir() and st.st_uid==UID and not st.st_mode&0o002,"unsafe")
        if current==ROOT or ROOT in current.parents:
            need(not st.st_mode&0o077,"unsafe")

def atomic(dest,contents,mode=0o600):
    need(not dest.is_symlink() and dest.parent.resolve()==dest.parent,"unsafe")
    fd,name=tempfile.mkstemp(dir=dest.parent,prefix=".new-")
    try:
        with os.fdopen(fd,"wb") as f:
            f.write(contents)
            f.flush()
            os.fchmod(f.fileno(),mode)
            os.fsync(f.fileno())
        os.replace(name,dest)
    finally:
        Path(name).unlink(missing_ok=True)

def save(state):
    atomic(MARK,json.dumps(state,sort_keys=True).encode())

def file_id(path):
    if not path.is_file():return None
    need(not path.is_symlink(),"unsafe")
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

def proc(*args,code="tool",timeout=40,data=b"",quiet=False):
    result=subprocess.run(args,input=data,cwd=HOME,env=ENV,capture_output=True,timeout=timeout)
    if not quiet:need(result.returncode==0,code)
    return result

def system(*args,quiet=False):
    return proc("/usr/bin/systemctl","--user",*args,code="systemd",timeout=22,quiet=quiet)

def client(*args,code="client",data=b""):
    return json.loads(proc(str(CLIENT),*args,code=code,data=data,timeout=60).stdout)

def name(value):
    need(re.fullmatch("[a-zA-Z0-9_-]{1,52}",value or ""),"identity")
    return value

def endpoint(host,port,path,pin=None):
    if pin is None:
        need(host=="127.0.0.1","probe")
        c=http.client.HTTPConnection(host,port,timeout=5)
    else:
        ip=ipaddress.IPv4Address(host)
        need(ip.is_private and not ip.is_loopback and not ip.is_unspecified and not ip.is_link_local,"target")
        ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        ctx.load_verify_locations(cadata=pin)
        c=http.client.HTTPSConnection(host,port,context=ctx,timeout=6)
    try:
        c.connect()
        if pin:
            need(c.sock.getpeercert(binary_form=True)==ssl.PEM_cert_to_DER_cert(pin),"certificate")
        c.request("GET",path,headers={"Connection":"close"})
        r=c.getresponse()
        need(r.status==200,"gateway")
        return json.loads(r.read(16*LIMIT))
    finally:c.close()

def check_gateway(a):
    try:
        c=endpoint(a["ip"],a["port"],"/healthz",a["cert"])
        need(c["ok"] and c.get("service")=="caveman-lan-gateway" and not c.get("maintenance"),"gateway")
    except ssl.SSLError:raise Problem("certificate")
    except (OSError,http.client.HTTPException):raise Problem("unreachable")

def user_binding(a,profile):
    # The allowed device names come only from the authenticated Windows user's
    # scope. The remote target receives hashes, not a directory of other PCs.
    device=name(profile["name"])
    cert=hashlib.sha256(ssl.PEM_cert_to_DER_cert(profile["ca_pem"])).hexdigest()
    tag=hashlib.sha256((a["scope"]+"/"+device).encode()).hexdigest()
    need(profile["url"]==f"https://{a['ip']}:{a['port']}" and cert==a["fingerprint"]
         and tag in a["allowed"],"wrong_user")

def verify_owner(a,state):
    if not state.get("fingerprint"):return
    need(state["fingerprint"]==a["fingerprint"] and state["ip"]==a["ip"] and state["port"]==a["port"]
         and state["auth"]==a["auth"],"different_server")
    if state.get("scope"):need(a["scope"]==state["scope"],"wrong_user")
    if state.get("device"):
        profile=read_json(STORE/"profiles"/(name(state["device"])+".json"))
        need(profile.get("name")==state["device"],"identity")
        user_binding(a,profile)
    elif not state.get("scope"):
        raise Problem("wrong_user")

def get_npm(path,limit,dest=None):
    c=http.client.HTTPSConnection(ENDPOINT,context=ssl.create_default_context(),timeout=55)
    try:
        c.request("GET",path,headers={"Accept":"application/json" if dest is None else "application/octet-stream","User-Agent":"Caveman-Control-Room/2"})
        r=c.getresponse()
        need(r.status==200,"registry")
        if dest is None:
            b=r.read(limit+1)
            need(len(b)<=limit,"registry")
            return json.loads(b)
        total=0
        sha=hashlib.sha512()
        with dest.open("xb") as f:
            while True:
                part=r.read(LIMIT)
                if not part:break
                total+=len(part)
                need(total<=limit,"registry")
                sha.update(part)
                f.write(part)
        return "sha512-"+base64.b64encode(sha.digest()).decode()
    except (OSError,http.client.HTTPException):raise Problem("registry")
    finally:c.close()

def official_release(wanted):
    if not wanted:wanted=get_npm("/@openai%2fcodex/latest",2*LIMIT)["version"]
    need(re.fullmatch(r"[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}",wanted),"version")
    v=wanted+"-linux-x64"
    data=get_npm("/@openai%2fcodex/"+v,2*LIMIT)
    path="/@openai/codex/-/codex-"+v+".tgz"
    meta=data["dist"]
    need(data["name"]=="@openai/codex" and data["version"]==v and meta["tarball"]=="https://"+ENDPOINT+path
         and re.fullmatch("sha512-[A-Za-z0-9+/]{86}==",meta["integrity"]),"registry")
    return wanted,path,meta["integrity"]

def cli_version(binary):
    v=proc(str(binary),"--version",code="version",timeout=18).stdout
    match=re.fullmatch(rb"codex-cli (\d+\.\d+\.\d+)\s*",v)
    need(match,"version")
    return match[1].decode()

def point_link(path,to):
    temporary=path.with_name(".cv-link-"+secrets.token_hex(8))
    temporary.symlink_to(to)
    try:os.replace(temporary,path)
    finally:temporary.unlink(missing_ok=True)

SHELL_ENTRY=b"""
# >>> Caveman Control Room managed Codex CLI >>>
if [ -x "$HOME/.local/share/caveman-control/commands/codex" ]; then
    case "$PATH" in
        "$HOME/.local/share/caveman-control/commands:"*) ;;
        *) export PATH="$HOME/.local/share/caveman-control/commands:$PATH" ;;
    esac
fi
# <<< Caveman Control Room managed Codex CLI <<<
"""

def shell_resolves(option):
    # Inspect startup ordering without running a third-party executable.
    e=dict(ENV,PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:"+str(LINK.parent))
    r=subprocess.run(["/bin/bash",option,"type -t codex; type -P codex"],stdin=subprocess.DEVNULL,
        env=e,cwd=HOME,capture_output=True,timeout=15)
    lines=r.stdout.decode(errors="ignore").splitlines()
    return len(lines)>=2 and lines[-2]=="file" and Path(lines[-1]).resolve()==CLI.resolve()

def ensure_path(state):
    if not ACCOUNT.pw_shell.endswith("/bash"):return
    login=next((HOME/k for k in (".bash_profile",".bash_login",".profile") if (HOME/k).is_file()),HOME/".profile")
    # Give only codex precedence, not our client binary or a different Node.js.
    for option,p in (("-ic",HOME/".bashrc"),("-lc",login)):
        if shell_resolves(option):continue
        private_dir(ROOT/"commands")
        link=ROOT/"commands/codex"
        need(not link.is_symlink() or os.readlink(link)==str(CLI),"cli_conflict")
        if not link.exists():link.symlink_to(CLI)
        need(not p.is_symlink() and p.parent==HOME,"unsafe")
        mode=0o600
        data=b""
        if p.exists():
            st=p.lstat()
            need(p.is_file() and st.st_nlink==1 and st.st_uid==UID and not st.st_mode&0o022 and st.st_size<2*LIMIT,"shell_path")
            mode=stat.S_IMODE(st.st_mode)
            data=p.read_bytes()
        need(b"Caveman Control Room managed Codex CLI" not in data,"shell_path")
        before=file_id(p)
        state.setdefault("shell_dropins",{})[p.name]={"before":before,"marker":SHELL_ENTRY.decode()}
        save(state)
        need(file_id(p)==before,"shell_path")
        atomic(p,data+SHELL_ENTRY,mode)
        if not shell_resolves(option):
            if p.read_bytes()==data+SHELL_ENTRY:
                if before is None:p.unlink()
                else:atomic(p,data,mode)
            raise Problem("shell_path")

def install_codex(state,wanted):
    private_dir(BINDIR)
    private_dir(LINK.parent)
    private_dir(ROOT/"versions")
    entry="package/vendor/x86_64-unknown-linux-musl/"
    if LINK.exists() or LINK.is_symlink():
        need(LINK.is_symlink(),"cli_conflict")
        if os.readlink(LINK)!=str(CLI):
            need("previous_link" not in state and LINK.is_file() and
                 str(LINK.resolve()).endswith("/@openai/codex/bin/codex.js") and LINK.lstat().st_uid==UID,"cli_conflict")
            state["previous_link"]=os.readlink(LINK)
    ver,tarball,digest=official_release(wanted)
    if state.get("version"):
        need(tuple(map(int,ver.split(".")))>=tuple(map(int,state["version"].split("."))),"downgrade")
    final=ROOT/"versions"/ver
    candidate=final/"bin/codex"
    if not final.exists():
        need(not final.is_symlink() and shutil.disk_usage(ROOT).free>1400*LIMIT,"storage")
        with tempfile.TemporaryDirectory(dir=ROOT,prefix=".cli-") as temp:
            tmp=Path(temp)
            pkg=tmp/"codex.tgz"
            need(get_npm(tarball,420*LIMIT,pkg)==digest,"integrity")
            folder=tmp/"vendor"
            folder.mkdir(mode=0o700)
            count=total=0
            with tarfile.open(pkg,"r:gz") as archive:
                for member in archive:
                    if not member.name.startswith(entry) or member.isdir():continue
                    relative=member.name[len(entry):]
                    need(member.isfile() and relative and ".." not in Path(relative).parts and not relative.startswith("/"),"integrity")
                    total+=member.size
                    count+=1
                    need(total<1200*LIMIT and count<=128,"integrity")
                    dest=folder/relative
                    dest.parent.mkdir(mode=0o700,parents=True,exist_ok=True)
                    with archive.extractfile(member) as source,dest.open("xb") as out:
                        shutil.copyfileobj(source,out,length=LIMIT)
                    dest.chmod(0o700 if member.mode&0o111 else 0o600)
            exe=folder/"bin/codex"
            need(exe.is_file() and cli_version(exe)==ver,"package_layout")
            atomic(folder/".verified",json.dumps({"integrity":digest,"codex":file_id(exe)}).encode())
            folder.rename(final)
    need(final.resolve()==final and candidate.resolve()==candidate,"unsafe")
    receipt=read_json(final/".verified")
    need(receipt["integrity"]==digest and receipt["codex"]==file_id(candidate) and cli_version(candidate)==ver,"integrity")
    # A stable app-owned symlink keeps running sessions on their old executable.
    need(not CLI.exists() or (CLI.is_symlink() and CLI.resolve().is_relative_to(ROOT/"versions")),"cli_conflict")
    previous=state.get("version")
    save(state)
    point_link(CLI,candidate)
    if not LINK.is_symlink() or os.readlink(LINK)!=str(CLI):point_link(LINK,CLI)
    need(cli_version(LINK)==ver,"version")
    state["version"]=ver
    if previous and previous!=ver:state["previous_version"]=previous
    save(state)
    ensure_path(state)


def service_text():
    return ("[Unit]\nDescription=Caveman managed Codex bridge\nAfter=network.target\n"
        "[Service]\nType=simple\nEnvironment=CAVEMAN_CLIENT_HOME="+str(STORE)+
        "\nEnvironment=CODEX_HOME="+str(CONF)+"\nExecStart="+str(CLIENT)+" bridge\n"
        "Restart=on-failure\nRestartSec=4\nTimeoutStopSec=15\nUMask=0077\nNoNewPrivileges=true\n"
        "[Install]\nWantedBy=default.target\n").encode()

def service_owned():
    return SERVICE.is_file() and not SERVICE.is_symlink() and SERVICE.read_bytes()==service_text()

def local_port():
    for _ in range(64):
        port=19000+secrets.randbelow(1000)
        with socket.socket() as s:
            try:s.bind(("127.0.0.1",port))
            except OSError:continue
            return port
    raise Problem("bind")

def check_connection(state):
    data=client("status")
    need(data.get("profile")==state.get("device") and data["port"]==state.get("local")
         and data["mode"]==state["auth"] and not data["admin"],"identity")
    profile=read_json(STORE/"profiles"/(name(state["device"])+".json"))
    need(profile["url"]==f"https://{state['ip']}:{state['port']}" and
        hashlib.sha256(ssl.PEM_cert_to_DER_cert(profile["ca_pem"])).hexdigest()==state["fingerprint"],"identity")
    return data

def check_unit():
    need(service_owned(),"unit_conflict")
    result=system("show",UNIT,"--property=FragmentPath,DropInPaths,MainPID","--no-pager")
    fields=dict(l.split("=",1) for l in result.stdout.decode().splitlines() if "=" in l)
    need(fields["FragmentPath"]==str(SERVICE) and not fields.get("DropInPaths"),"unit_conflict")
    return int(fields["MainPID"])

def bridge_alive(state):
    pid=check_unit()
    if not pid:return False
    try:
        h=endpoint("127.0.0.1",state["local"],"/healthz")
        return h.get("service")=="caveman-native-bridge" and h.get("pid")==pid and h.get("ok") is True
    except Exception:return False

def catalog_status(state):
    f=STORE/("catalog-"+state["device"]+".json")
    if not f.exists():return 0
    return len(read_json(f)["models"])

def refresh(state):
    check_connection(state)
    n=client("sync",code="sync")["models"]
    need(n>0 and n==catalog_status(state),"catalog")
    return n

def refresh_settings(state):
    count=refresh(state)
    if check_connection(state)["applied"]:
        need(b"sync-settings" in proc(str(CLIENT),"--help").stdout,"client_update")
        need(client("sync-settings",code="model_sync").get("state")=="applied","model_sync")
        validate_codex(state)
    return count

def probe_model(state,model,expected):
    need(file_id(CLIENT)==state["client_sha"]==expected,"client_update")
    need(isinstance(model,str) and re.fullmatch("[A-Za-z0-9][A-Za-z0-9._:+/-]{0,127}",model)
         and ".." not in model and "//" not in model and not model.endswith("/"),"live_check")
    current=summary(state)
    need(current.get("verified") is True and current.get("applied") is True,"bridge")
    args=["probe","--model",model,"--confirm"]
    if state["auth"]=="forward":args.append("--allow-forward")
    data=json.loads(proc(str(CLIENT),*args,code="live_check",timeout=120).stdout)
    need(data.get("verified") is True and data.get("provider")=="openai","live_check")
    return dict(current,response=True,provider="openai")

def validate_codex(state):
    import tomllib
    data=tomllib.loads(CFG.read_text())
    need(data.get("openai_base_url")==f"http://127.0.0.1:{state['local']}/v1"
         and data.get("model_provider")=="openai"
         and data.get("model_catalog_json")==str(STORE/("catalog-"+state["device"]+".json"))
         and data.get("mcp_servers",{}).get("caveman",{}).get("enabled")==True,"config")
    # Read-only startup path. Never launch an inference or perform an account login.
    proc(str(CLI),"features","list",timeout=30,code="cli_probe")

def verify(state):
    need(bridge_alive(state),"bridge")
    try:
        info=endpoint("127.0.0.1",state["local"],"/v1/stack-info")
        models=endpoint("127.0.0.1",state["local"],"/v1/models?client_version="+state["version"])
    except Exception:raise Problem("probe")
    need(info.get("service")=="caveman-lan-gateway" and info.get("clientAuthMode")==state["auth"]
         and not info.get("maintenance") and len(models.get("models",models.get("data",[])))>0,"probe")
    need(check_connection(state)["applied"],"apply")
    validate_codex(state)

def off(state):
    check_connection(state)
    check_unit()
    client("restore",code="restore")
    need(not check_connection(state)["applied"],"restore")
    system("disable","--now",UNIT)
    need(check_unit()==0,"bridge")
    state["requested"]=False
    save(state)

def compression(state,enabled):
    profile=check_connection(state)
    old=profile["compression"]
    pid=check_unit()
    if pid:
        need(bridge_alive(state) and profile["applied"],"bridge")
        health=endpoint("127.0.0.1",state["local"],"/healthz")
        need(health.get("pid")==pid and health.get("active_requests")==0,"busy_bridge")
        if old==enabled and health.get("compression")==enabled:return
    else:
        need(not profile["applied"],"bridge")
    def change(flag):
        client("compression","on" if flag else "off")
        if pid:
            system("restart",UNIT)
            for _ in range(40):
                if bridge_alive(state):break
                time.sleep(.2)
            need(bridge_alive(state) and endpoint("127.0.0.1",state["local"],"/healthz")["compression"]==flag,"bridge")
            verify(state)
    try:change(enabled)
    except Exception:
        change(old)
        raise

def on(state):
    data=check_connection(state)
    pid=check_unit()
    previous=state["local"]
    if not data["applied"]:
        state["baseline"]=file_id(CFG)
        save(state)
        if CFG.exists():
            import tomllib
            config=tomllib.loads(CFG.read_text())
            need(not config.get("mcp_servers",{}).get("caveman"),"other_profile")
    if not pid:
        with socket.socket() as s:
            # Match Tokio's Linux listener. Closing the old process can leave
            # valid TIME_WAIT entries. listen() still rejects a live owner.
            s.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
            try:
                s.bind(("127.0.0.1",state["local"]))
                s.listen(1)
            except OSError:
                # Never rebind an applied config. Disconnecting it restores
                # the original settings first, then a new port can be saved.
                need(not data["applied"],"bind")
                old=state["local"]
                port=local_port()
                client("port",str(port),code="bind")
                state["local"]=port
                try:
                    check_connection(state)
                    save(state)
                except Exception:
                    state["local"]=old
                    client("port",str(old),code="bind")
                    raise
    was=bool(pid)
    try:
        refresh(state)
        system("enable","--now",UNIT)
        for _ in range(30):
            if bridge_alive(state):break
            time.sleep(.25)
        need(bridge_alive(state),"bridge")
        if not data["applied"]:
            client("apply","--codex-only",code="apply")
        verify(state)
        state["requested"]=True
        save(state)
    except Exception:
        if not data["applied"]:
            client("restore",code="restore")
        if not was:system("disable","--now",UNIT)
        if previous!=state["local"]:
            client("port",str(previous),code="bind")
            state["local"]=previous
            save(state)
        raise

def install_client(a,state):
    check_gateway(a)
    need(shutil.which("systemctl",path=ENV["PATH"]) and Path(ENV["XDG_RUNTIME_DIR"]+"/bus").is_socket(),"systemd")
    system("is-active","default.target")
    private_dir(SERVICE.parent)
    private_dir(BINDIR)
    private_dir(STORE)
    need((not SERVICE.exists() and not SERVICE.is_symlink()) or service_owned(),"unit_conflict")
    need(not (HOME/".config/caveman-client/managed.json").exists(),"other_profile")
    need(not CONF.is_symlink() and not CFG.is_symlink(),"unsafe")
    if not CONF.exists():private_dir(CONF)
    origin=hashlib.sha256(ssl.PEM_cert_to_DER_cert(a["cert"])).hexdigest()
    need(origin==a["fingerprint"],"identity")
    archive=sys.stdin.buffer.read(40*LIMIT+1)
    need(len(archive)<40*LIMIT and hashlib.sha256(archive).hexdigest()==a["bundle_sha"],"payload")
    with tarfile.open(fileobj=io.BytesIO(archive),mode="r:gz") as bundle:
        member=bundle.getmember("bin/caveman-client")
        need(member.isfile() and member.size<35*LIMIT,"payload")
        exe=bundle.extractfile(member).read()
        need(hashlib.sha256(exe).hexdigest()==a["client_sha"],"payload")
    if CLIENT.exists():
        need(file_id(CLIENT)==state.get("client_sha"),"modified_client")
    changed=file_id(CLIENT)!=a["client_sha"]
    running=False
    if changed and state.get("device") and service_owned():
        running=check_unit()!=0
        if running:
            need(bridge_alive(state) and endpoint("127.0.0.1",state["local"],"/healthz").get("active_requests")==0,"busy_bridge")
    if changed:atomic(CLIENT,exe,0o700)
    state.update({"ip":a["ip"],"port":a["port"],"auth":a["auth"],"scope":a["scope"],
        "fingerprint":origin,"client_sha":a["client_sha"]})
    if "local" not in state:state["local"]=local_port()
    save(state)
    install_codex(state,a["version"])
    if not service_owned():atomic(SERVICE,service_text())
    system("daemon-reload")
    check_unit()
    if running:
        system("restart",UNIT)
        for _ in range(40):
            if bridge_alive(state):break
            time.sleep(.25)
        need(bridge_alive(state),"bridge")
    if state.get("device"):on(state)

def enroll(a,state):
    need(not state.get("device") and state["local"]==a["local"] and state.get("version")
        and state["fingerprint"]==hashlib.sha256(ssl.PEM_cert_to_DER_cert(a["cert"])).hexdigest(),"identity")
    need(file_id(CLIENT)==state["client_sha"],"modified_client")
    device=name(a["device"])
    need(re.fullmatch("pc[wl][0-9a-f]{24}",device) and a["scope"]==state["scope"],"identity")
    sealed=base64.b64decode(a["encrypted"],validate=True)
    need(0<len(sealed)<256*1024,"issue")
    with tempfile.TemporaryDirectory(dir=ROOT,prefix=".import-") as tmp:
        file=Path(tmp)/"device.caveconn"
        atomic(file,sealed)
        options=["--allow-forward"] if state["auth"]=="forward" else []
        result=client("import",str(file),"--password-stdin",*options,
                      code="import",data=(a["passphrase"]+"\n").encode())
        need(result.get("imported")==device,"identity")
    state["device"]=device
    save(state)
    check_connection(state)
    on(state)

def summary(state):
    configured=bool(state.get("device"))
    version=state.get("version","")
    if version:
        need(CLI.is_symlink() and CLI.resolve().is_relative_to(ROOT/"versions") and LINK.is_symlink()
             and os.readlink(LINK)==str(CLI) and cli_version(CLI)==version,"cli_conflict")
    result={"configured":configured,"local":state.get("local",0),"version":version,"models":0,"applied":False,
            "running":False,"restored":False,"verified":False,"account":ACCOUNT.pw_name}
    if configured:
        need(file_id(CLIENT)==state["client_sha"],"modified_client")
        data=check_connection(state)
        applied=bool(data["applied"])
        running=bridge_alive(state)
        if applied and state.get("requested") and not running:
            for _ in range(12):
                time.sleep(.25)
                running=bridge_alive(state)
                if running:break
        result.update({"models":catalog_status(state),"applied":applied,"running":running,"compression":data["compression"],
            "restored":not applied and file_id(CFG)==state.get("baseline")})
        if applied and running:
            verify(state)
            need(endpoint("127.0.0.1",state["local"],"/healthz").get("compression")==data["compression"],"bridge")
            result["verified"]=True
    return result

def dispatch():
    os.umask(0o077)
    need(sys.version_info>=(3,11) and platform.system()=="Linux" and platform.machine()=="x86_64","platform")
    need(HOME==Path.home() and HOME.resolve()==HOME and re.fullmatch(r"/[a-zA-Z0-9_/-]+",str(HOME))
        and UID==os.getuid() and re.fullmatch("[a-z_][a-z0-9_-]{0,31}",ACCOUNT.pw_name),"home")
    raw=sys.stdin.buffer.readline(512*1024)
    need(raw.endswith(b"\n"),"input")
    a=json.loads(raw)
    op=a["op"]
    need(re.fullmatch("[a-f0-9]{64}",a.get("scope","")) and
         re.fullmatch("[a-f0-9]{64}",a.get("fingerprint","")) and isinstance(a.get("allowed"),list),"identity")
    if not MARK.exists() and (HOME/".config/caveman-client/active").is_file():
        legacy_home=HOME/".config/caveman-client"
        active=name((legacy_home/"active").read_text().strip())
        user_binding(a,read_json(legacy_home/"profiles"/(active+".json")))
        # Keep managing older manual installs without taking over their service.
        if op=="install":raise Problem("other_profile")
        if op in ("status","on","off","sync"):
            args={"status":["status"],"on":["apply","--codex-only"],"off":["restore"],"sync":["sync"]}[op]
            legacy=HOME/".local/bin/caveman-client"
            need(legacy.is_file() and not legacy.is_symlink() and legacy.stat().st_uid==UID,"modified_client")
            ENV["CAVEMAN_CLIENT_HOME"]=str(HOME/".config/caveman-client")
            raw=proc(str(legacy),*args,code="other_profile")
            return {"legacy":json.loads(raw.stdout)}
    if op=="status" and not ROOT.exists():return summary({})
    need(op=="install" or MARK.exists(),"not_installed")
    private_dir(ROOT)
    lock=os.open(ROOT,os.O_DIRECTORY|os.O_RDONLY)
    fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
    if MARK.exists():
        state=read_json(MARK)
        need(state.get("kind")=="caveman.control.1" and state.get("uid")==UID,"conflict")
    else:
        need(not list(ROOT.iterdir()),"conflict")
        state={"kind":"caveman.control.1","uid":UID}
    verify_owner(a,state)
    if op=="install":install_client(a,state)
    elif op=="enroll":enroll(a,state)
    elif op=="update":install_codex(state,a["version"])
    elif op=="status":pass
    elif op in ("on","off","sync","compress","direct","probe"):
        need(state.get("device"),"not_linked")
        need(file_id(CLIENT)==state["client_sha"],"modified_client")
        if op=="on":on(state)
        if op=="off":off(state)
        if op=="sync":refresh_settings(state)
        if op=="probe":return probe_model(state,a.get("model"),a.get("client_sha"))
        if op in ("compress","direct"):compression(state,op=="compress")
    else:raise Problem("action")
    return summary(state)

try:
    result=dispatch()
    result["ok"]=True
except Problem as problem:result={"ok":False,"error":str(problem)}
except subprocess.TimeoutExpired:result={"ok":False,"error":"timeout"}
except BlockingIOError:result={"ok":False,"error":"busy"}
except Exception as problem:
    trace=sys.exc_info()[2]
    at=0
    while trace:
        if trace.tb_frame.f_code.co_filename=="<control-room>":at=trace.tb_lineno
        trace=trace.tb_next
    result={"ok":False,"error":"unexpected","at":at,"kind":type(problem).__name__}
sys.stdout.write(json.dumps(result,separators=(",",":")))
