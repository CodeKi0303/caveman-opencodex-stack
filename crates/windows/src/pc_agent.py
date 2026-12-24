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
PACKAGED_CLI="0.177.4"
PACKAGED_SHA="59e1a39c26fefa79dc757aaaa0bdcb5416d68b0cb27f0f810b63f653c3709182"
PACKAGED_INTEGRITY="sha512-DRvCCqRt4krDATyxcEYVHHniCshGkSlDOAyZXp0APe1y9F3ZFlDnNKZSnGVtQVUPhjR/h5t4GeT8jCp/kUnfFw=="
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
    if not state.get("fingerprint"):
        need(not state.get("device"),"different_server")
        return
    need(all(state.get(k)==a[k] for k in ("fingerprint","ip","port","auth")),"different_server")
    if state.get("scope"):need(a["scope"]==state["scope"],"wrong_user")
    if state.get("device"):
        profile=read_json(STORE/"profiles"/(name(state["device"])+".json"))
        need(profile.get("name")==state["device"],"identity")
        need(profile.get("mode")==a["auth"],"different_server")
        user_binding(a,profile)
    elif not state.get("scope"):
        raise Problem("wrong_user")

def reconnect_plan(a,state):
    # Inspect only Hub-managed child devices, never an SSH owner's own
    # registration. The controller obtained allowed[] from the live gateway.
    device=state.get("device","")
    if not re.fullmatch("pc[wl][0-9a-f]{24}",device):return None
    need(STORE.resolve()==STORE and (STORE/"profiles").resolve()==STORE/"profiles"
         and not (STORE/"active").is_symlink() and (STORE/"active").read_text()==device,"identity")
    path=STORE/"profiles"/(device+".json")
    profile=read_json(path)
    need(path.stat().st_uid==UID and profile.get("name")==device and not profile.get("admin_key")
         and 19000<=state["local"]<20000 and profile.get("port")==state["local"],"identity")
    def address(data):return f"https://{data['ip']}:{data['port']}"
    pin=hashlib.sha256(ssl.PEM_cert_to_DER_cert(profile["ca_pem"])).hexdigest()
    def matches(data):
        return (pin==data.get("fingerprint") and profile.get("mode")==data.get("auth")
                and profile.get("url")==f"https://{data.get('ip')}:{data.get('port')}")
    need(matches(a) or matches(state),"identity")
    tag=hashlib.sha256((a["scope"]+"/"+device).encode()).hexdigest()
    member=state.get("scope")==a["scope"] and tag in a["allowed"]
    # Only reuse the old credential when the original certificate, policy
    # and live membership all match. A URL alone proves none of these.
    if member and pin==a["fingerprint"] and profile["mode"]==a["auth"]:
        kind="repair"
    elif member or (profile["url"]==address(a) and pin==a["fingerprint"]
                    and state.get("scope")==a["scope"]):
        kind="replace"
    else:
        return None
    changes=[k for k in ("ip","port","fingerprint","auth") if state.get(k)!=a[k]]
    if not member:changes.append("membership")
    if not changes:changes.append("profile")
    # Bind consent to the old account, receipt and actual profile as well as
    # the requested destination. Never send credentials in a preflight.
    # A verified tool upgrade may happen between preflight and enrollment.
    # Bind to the requested release digest throughout those two operations.
    receipt=dict(state,client_sha=a.get("client_sha",state.get("client_sha")))
    spec=[kind,ACCOUNT.pw_name,receipt,profile,a["ip"],a["port"],a["auth"],a["fingerprint"],a["scope"]]
    token=hashlib.sha256(json.dumps(spec,sort_keys=True).encode()).hexdigest()
    return dict(binding=kind,account=ACCOUNT.pw_name,token=token,local=state["local"],
                changes=changes,previous=pin)

def inspect_binding(a):
    # A read-only preflight before any installers or credentials are sent.
    # Only the same SSH account on the same pinned Pod can offer a link.
    legacy=HOME/".config/caveman-client"
    if not MARK.exists():
        need(not MARK.is_symlink(),"unsafe")
        if (legacy/"active").is_file():
            return {"binding":"manual"}
        return {"binding":"new"}
    need(ROOT.resolve()==ROOT and MARK.resolve()==MARK and MARK.stat().st_uid==UID
         and ROOT.stat().st_uid==UID and not ROOT.stat().st_mode&0o077,"unsafe")
    state=read_json(MARK)
    need(state.get("kind")=="caveman.control.1" and state.get("uid")==UID,"conflict")
    try:
        verify_owner(a,state)
    except Problem as reason:
        if a.get("recover") is True and str(reason) in ("different_server","wrong_user"):
            plan=reconnect_plan(a,state)
            if plan:return plan
            if str(reason)=="different_server":
                if state.get("fingerprint")!=a["fingerprint"]:raise Problem("pod_pin")
                if state.get("auth")!=a["auth"]:raise Problem("pod_policy")
                raise Problem("pod_address")
        if str(reason)!="wrong_user" or not state.get("device"):raise
        device=name(state["device"])
        need(state.get("fingerprint")==a["fingerprint"] and state.get("ip")==a["ip"]
             and state.get("port")==a["port"] and state.get("auth")==a["auth"],"different_server")
        need(STORE.resolve()==STORE and (STORE/"profiles").resolve()==STORE/"profiles" and
             not (STORE/"active").is_symlink() and (STORE/"active").read_text().strip()==device,"identity")
        profile=read_json(STORE/"profiles"/(device+".json"))
        need(profile.get("name")==device and profile.get("mode")==a["auth"] and
             profile.get("url")==f"https://{a['ip']}:{a['port']}" and
             hashlib.sha256(ssl.PEM_cert_to_DER_cert(profile["ca_pem"])).hexdigest()==a["fingerprint"],"identity")
        # Only identify ordinary, directly registered devices for the account
        # that also owns a local Pod. A delegated device cannot issue access.
        if (re.fullmatch(r"pc[wl][0-9a-f]{24}",device) or
            not (HOME/".local/share/caveman/instances").is_dir()):
            return {"binding":"other"}
        return {"binding":"owner","account":ACCOUNT.pw_name,"device":device}
    result={"binding":"current","has_cli":bool(state.get("version"))}
    if a.get("recover") is True and state.get("device") and a.get("client_sha"):
        result["reusable"]=state.get("client_sha")==a["client_sha"]==file_id(CLIENT)
    return result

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
    # A fresh account can lack ~/.local/bin on both startup paths. Don't
    # inject it into the probe and accidentally report an unusable command.
    e=dict(ENV,PATH="/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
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

def external_codex():
    # Inspect without running an unknown executable. Noninteractive SSH/WSL
    # shells often omit ~/.local, npm and nvm directories from PATH.
    if LINK.is_symlink() or LINK.exists():
        return not LINK.is_symlink() or os.readlink(LINK)!=str(CLI)
    folders=[Path(d) for d in os.environ.get("PATH","").split(os.pathsep) if Path(d).is_absolute()]
    folders.extend([Path("/usr/local/bin"),Path("/usr/bin"),HOME/".npm-global/bin",HOME/".bun/bin"])
    folders.extend((HOME/".nvm/versions/node").glob("*/bin"))
    return any(d not in (BINDIR,ROOT/"commands") and (d/"codex").is_file() for d in folders)

def receive_native(size,tmp):
    need(type(size)==int and 0<size<=420*LIMIT,"payload")
    native=tmp/"codex-native.tgz"
    sha=hashlib.sha256()
    with native.open("xb") as f:
        while size:
            part=sys.stdin.buffer.read(min(size,LIMIT))
            need(part,"payload")
            sha.update(part)
            f.write(part)
            size-=len(part)
    need(not sys.stdin.buffer.read(1) and sha.hexdigest()==PACKAGED_SHA,"integrity")
    return native

def update_codex(a,state):
    # An automatic install is a separate request after verified enrollment.
    # Recheck under the device lock in case a user installed Codex meanwhile.
    if a.get("auto_install"):
        need(state.get("device") and not state.get("version") and not external_codex(),"cli_conflict")
    if "cli_size" not in a:
        install_codex(state,a["version"])
        return
    # Only an explicit version is allowed to use the offline update path.
    need(a["version"]==PACKAGED_CLI and "bundle_size" not in a,"version")
    with tempfile.TemporaryDirectory(dir=ROOT,prefix=".update-") as tmp:
        package=receive_native(a["cli_size"],Path(tmp))
        install_codex(state,PACKAGED_CLI,package)

def verified_cli(version):
    need(isinstance(version,str) and re.fullmatch(r"[0-9]{1,5}\.[0-9]{1,5}\.[0-9]{1,5}",version),"version")
    candidate=ROOT/"versions"/version/"bin/codex"
    need(CLI.is_symlink() and CLI.resolve()==candidate and candidate.resolve()==candidate
         and candidate.is_file(),"cli_conflict")
    digest=read_json(candidate.parent.parent/".verified").get("codex")
    need(isinstance(digest,str) and file_id(candidate)==digest,"integrity")

def install_codex(state,wanted,local=None,connecting=False):
    private_dir(BINDIR)
    private_dir(LINK.parent)
    private_dir(ROOT/"versions")
    entry="package/vendor/x86_64-unknown-linux-musl/"
    if LINK.exists() or LINK.is_symlink():
        need(LINK.is_symlink() and os.readlink(LINK)==str(CLI),"cli_conflict")
    if connecting and not wanted and state.get("version") and CLI.is_symlink() and CLI.is_file():
        verified_cli(state["version"])
        need(cli_version(CLI)==state["version"],"version")
        if not LINK.is_symlink() or os.readlink(LINK)!=str(CLI):point_link(LINK,CLI)
        ensure_path(state)
        return
    if local is not None:
        need(wanted in ("",PACKAGED_CLI),"version")
        ver,tarball,digest=PACKAGED_CLI,None,PACKAGED_INTEGRITY
    else:
        ver,tarball,digest=official_release(PACKAGED_CLI if connecting and not wanted else wanted)
        if ver==PACKAGED_CLI:need(digest==PACKAGED_INTEGRITY,"integrity")
    if state.get("version"):
        need(tuple(map(int,ver.split(".")))>=tuple(map(int,state["version"].split("."))),"downgrade")
    final=ROOT/"versions"/ver
    candidate=final/"bin/codex"
    if not final.exists():
        need(not final.is_symlink() and shutil.disk_usage(ROOT).free>1400*LIMIT,"storage")
        with tempfile.TemporaryDirectory(dir=ROOT,prefix=".cli-") as temp:
            tmp=Path(temp)
            pkg=tmp/"codex.tgz"
            if local is not None:
                need(file_id(local)==PACKAGED_SHA,"integrity")
                pkg=local
            else:need(get_npm(tarball,420*LIMIT,pkg)==digest,"integrity")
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
    links=[(p,os.readlink(p) if p.is_symlink() else None) for p in (CLI,LINK)]
    old_state=dict(state)
    try:
        point_link(CLI,candidate)
        if not LINK.is_symlink() or os.readlink(LINK)!=str(CLI):point_link(LINK,CLI)
        need(cli_version(LINK)==ver,"version")
        state["version"]=ver
        if previous and previous!=ver:state["previous_version"]=previous
        save(state)
        ensure_path(state)
    except Exception:
        for link,old in reversed(links):
            if link.is_symlink() and os.readlink(link)==str(candidate if link==CLI else CLI):
                if old:point_link(link,old)
                else:link.unlink()
        state.clear();state.update(old_state);save(state)
        raise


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

def model_status(a,state):
    # Only a managed client, with a current authenticated controller and the
    # exact identity shown at confirmation, may overwrite managed fields.
    op=a["op"]
    force=op=="force-sync"
    need(op in ("status","sync","force-sync") and state.get("device"),"not_linked")
    verify_owner(a,state)
    need(file_id(CLIENT)==state["client_sha"],"modified_client")
    if state["client_sha"]!=a.get("client_sha"):
        need(op=="status","client_update")
        return {"sync_state":"unverified","sync_reason":"client_update"}
    if force:
        need(a.get("confirmed") is True and a.get("expected_device")==state["device"]
             and state.get("scope")==a["scope"],"binding_changed")
    if not check_connection(state)["applied"]:
        if op=="sync":refresh(state)
        need(not force,"not_linked")
        return {"sync_state":"waiting","sync_reason":"waiting"}
    if force:
        need(bridge_alive(state),"bridge")
        need(endpoint("127.0.0.1",state["local"],"/healthz").get("active_requests")==0,"busy_bridge")
        # Local TOML can itself be the conflict; verify it after the write.
        verify(state,settings=False)
    flags={"status":["--check"],"sync":[],"force-sync":["--force","--confirm"]}[op]
    data=client("sync-settings",*flags,code="model_sync")
    status=data.get("state")
    need(status in ("applied","conflict","waiting","unavailable","pending","error"),"model_sync")
    reason=data.get("reason") or status
    # No local values, credentials, paths or parser messages are sent to Hub.
    allowed=("model","profile","profile_model","model_provider","profile_provider",
             "model_catalog_json","profile_catalog","openai_base_url","compression",
             "profile_compression","mcp_servers.caveman","managed_field","revision",
             "active_changed","lock","journal","config_read","config_missing",
             "config_parse","config_write","concurrent_edit","backup","unavailable",
             "waiting","conflict","sync","applied","pending","catalog_write")
    return {"sync_state":status,"sync_reason":reason if reason in allowed else "sync"}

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

def verify(state,settings=True):
    need(bridge_alive(state),"bridge")
    try:
        info=endpoint("127.0.0.1",state["local"],"/v1/stack-info")
        models=endpoint("127.0.0.1",state["local"],"/v1/models?client_version="+(state.get("version") or PACKAGED_CLI))
    except Exception:raise Problem("probe")
    need(info.get("service")=="caveman-lan-gateway" and info.get("clientAuthMode")==state["auth"]
         and not info.get("maintenance") and len(models.get("models",models.get("data",[])))>0,"probe")
    need(check_connection(state)["applied"],"apply")
    if settings:validate_codex(state)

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
    need((not SERVICE.exists() and not SERVICE.is_symlink()) or service_owned(),"unit_conflict")
    need(not (HOME/".config/caveman-client/managed.json").exists(),"other_profile")
    need(not CONF.is_symlink() and not CFG.is_symlink(),"unsafe")
    if not CONF.exists():private_dir(CONF)
    origin=hashlib.sha256(ssl.PEM_cert_to_DER_cert(a["cert"])).hexdigest()
    need(origin==a["fingerprint"],"identity")
    need("cli_size" not in a,"payload")
    return configure_client(a,state,origin,sys.stdin.buffer.read(40*LIMIT+1))

def approved_reconnect(a,state,upgrading=False):
    # Recompute after acquiring the device lock, including on the second
    # SSH connection carrying a newly issued encrypted registration.
    plan=reconnect_plan(a,state)
    need(plan and plan["token"]==a.get("reconnect") and plan["binding"]==a.get("strategy")
         and a.get("recover") is True,"binding_changed")
    need(file_id(CLIENT)==state["client_sha"] and (upgrading or state["client_sha"]==a["client_sha"]),"modified_client")
    previous=client("status")
    need(previous["profile"]==state["device"] and previous["port"]==state["local"]
         and not previous["admin"] and service_owned(),"identity")
    if check_unit():
        need(bridge_alive(state) and
             endpoint("127.0.0.1",state["local"],"/healthz").get("active_requests")==0,"busy_bridge")
    return previous

def reconnect_client(a,state):
    previous=approved_reconnect(a,state)
    replace=a["strategy"]=="replace"
    if replace:
        need(a["op"]=="enroll" and state["local"]==a["local"] and a["device"]!=state["device"],"identity")
        check_gateway(a)
    else:
        need(a["op"]=="install","binding_changed")
    need(not CFG.is_symlink() and not CONF.is_symlink() and
         not (HOME/".config/caveman-client/managed.json").exists(),"other_profile")
    old=dict(state)
    path=STORE/"profiles"/(old["device"]+".json")
    original=path.read_bytes()
    destination={k:a[k] for k in ("ip","port","auth","fingerprint","scope")}
    if not replace and previous["applied"] and check_unit() and json.loads(original)["url"]==f"https://{a['ip']}:{a['port']}":
        # Only the install receipt is stale. Verify the running bridge and
        # correct the receipt without stopping it or touching app settings.
        current={**state,**destination}
        result=summary(current)
        need(result["verified"] and result["applied"],"probe")
        save(current)
        state.update(destination)
        return result
    catalog=STORE/("catalog-"+old["device"]+".json")
    need(not catalog.is_symlink() and (not catalog.exists() or catalog.stat().st_size<=16*LIMIT),"catalog")
    cached=catalog.read_bytes() if catalog.exists() else None
    running=check_unit()!=0
    # The previous gateway may be unreachable. The CLI's apply command
    # synchronizes online, so retain the exact managed files for rollback.
    backup=[]
    if replace and previous["applied"]:
        for item in (CFG,STORE/"managed.json"):
            need(not item.is_symlink() and item.is_file() and item.stat().st_size<4*LIMIT,"unsafe")
            backup.append((item,item.read_bytes(),stat.S_IMODE(item.stat().st_mode)))
    if running:system("stop",UNIT)
    try:
        need(not check_unit(),"bridge")
        state.update(destination)
        if replace:
            # Never give the old credential to a new certificate or group.
            # Import a fresh non-admin profile, leaving the previous one saved.
            if previous["applied"]:client("restore",code="restore")
            del state["device"]
            enroll(a,state)
        else:
            profile=json.loads(original)
            profile["url"]=f"https://{a['ip']}:{a['port']}"
            if profile!=json.loads(original):
                atomic(path,json.dumps(profile,indent=2).encode())
            on(state)
        result=summary(state)
        need(result["verified"] and result["applied"],"probe")
        return result
    except Exception:
        # Keep the original registration and restore the active profile even
        # if the new gateway is offline. Restoring must not need a network.
        try:
            if check_unit():system("stop",UNIT)
            if replace:
                active=client("status")
                if active["profile"]!=old["device"]:
                    need(active["profile"]==a["device"],"identity")
                    if active["applied"]:client("restore",code="restore")
                    client("activate",old["device"])
                    client("forget",a["device"])
                    (STORE/("catalog-"+a["device"]+".json")).unlink(missing_ok=True)
                if previous["applied"] and not client("status")["applied"]:
                    for item,contents,mode in reversed(backup):
                        atomic(item,contents,mode)
            else:
                atomic(path,original)
                if cached is None:catalog.unlink(missing_ok=True)
                else:atomic(catalog,cached)
                if not previous["applied"] and client("status")["applied"]:
                    client("restore",code="restore")
            state.clear()
            state.update(old)
            save(state)
            if running:system("enable","--now",UNIT)
        except Exception:
            raise Problem("recovery_failed")
        raise

def configure_client(a,state,origin,archive):
    need(len(archive)<40*LIMIT and hashlib.sha256(archive).hexdigest()==a["bundle_sha"],"payload")
    with tarfile.open(fileobj=io.BytesIO(archive),mode="r:gz") as bundle:
        member=bundle.getmember("bin/caveman-client")
        need(member.isfile() and member.size<35*LIMIT,"payload")
        exe=bundle.extractfile(member).read()
        need(hashlib.sha256(exe).hexdigest()==a["client_sha"],"payload")
    private_dir(BINDIR)
    private_dir(STORE)
    if CLIENT.exists():
        need(file_id(CLIENT)==state.get("client_sha"),"modified_client")
    if "reconnect" in a:
        # Keep the original registration intact when upgrading an Alpha.14
        # device whose connection record also needs repair.
        if state.get("client_sha")!=a["client_sha"]:
            need(state.get("client_sha")=="f75ffbd56d9b9fdfd0ce70c1cc2f230bb8607c377c191c2ce761ad805cfffccc","client_update")
            approved_reconnect(a,state,upgrading=True)
            running=check_unit()!=0
            atomic(CLIENT,exe,0o700)
            state["client_sha"]=a["client_sha"]
            save(state)
            if running:
                system("restart",UNIT)
                for _ in range(40):
                    if bridge_alive(state):break
                    time.sleep(.25)
                need(bridge_alive(state),"bridge")
        if a.get("strategy")=="replace":
            approved_reconnect(a,state)
            # No change yet. Ask Windows for an encrypted registration.
            return {"configured":False,"local":state["local"],"pending":a["reconnect"]}
        return reconnect_client(a,state)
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
    if not service_owned():atomic(SERVICE,service_text())
    system("daemon-reload")
    check_unit()
    if running:
        system("restart",UNIT)
        for _ in range(40):
            if bridge_alive(state):break
            time.sleep(.25)
        need(bridge_alive(state),"bridge")
        if check_connection(state)["applied"]:
            # An already connected device may be upgrading to fix a local
            # settings conflict. Upgrade the tool without editing that file.
            return summary(state,model_status(dict(a,op="status"),state))
    if state.get("device"):on(state)

def enroll(a,state):
    need(not state.get("device") and state["local"]==a["local"]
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

def login_status():
    r=subprocess.run([str(CLI),"login","status"],env=ENV,cwd=HOME,stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,timeout=15)
    return {0:True,1:False}.get(r.returncode)

def callback_to_cli(value,redirect,state):
    # Only the original authorization code and state may cross the private
    # pipe. Never log provider errors, URLs, a code or browser headers.
    from urllib.parse import urlsplit,parse_qs,urljoin
    need(0<len(value)<=4096 and value.startswith(redirect+"?") and
         re.fullmatch(r"[!-~]+",value) and "#" not in value and "\\" not in value,"callback")
    query=parse_qs(urlsplit(value).query,keep_blank_values=True,strict_parsing=True,max_num_fields=4)
    need(set(query)=={"state","code"} and query["state"]==[state] and len(query["code"])==1 and
         re.fullmatch(r"[!-~]{1,3072}",query["code"][0]),"callback")
    for round_ in range(2):
        u=urlsplit(value)
        need(u.scheme=="http" and u.netloc in ("localhost:1455","127.0.0.1:1455") and not u.fragment
             and u.path==("/auth/callback" if not round_ else "/success"),"callback")
        c=http.client.HTTPConnection("127.0.0.1",1455,timeout=40)
        try:
            c.request("GET",u.path+("?"+u.query if u.query else ""),headers={"Host":u.netloc,"Connection":"close"})
            response=c.getresponse()
            status=response.status
            location=response.getheader("Location")
            response.read(512*1024)
        finally:c.close()
        if not round_ and status in (301,302,303,307,308):
            need(location and len(location)<=16384 and "\\" not in location,"exchange")
            value=urljoin(value,location)
            continue
        need(200<=status<300,"exchange")
        return
    raise Problem("exchange")

LOGIN_CLIENT_HASH="584341c2f0e88ad1f7c6856553d81dc4776ff42c43951daed3e2d8d91552eaa2"

def validate_cli_url(url):
    from urllib.parse import urlsplit,parse_qs
    need(isinstance(url,str) and len(url)<=8192 and
         re.fullmatch(r"https://auth\.openai\.com/oauth/authorize\?[a-zA-Z0-9:/?&=+._~%\-]+",url),"login_url")
    u=urlsplit(url)
    q=parse_qs(u.query,keep_blank_values=True,max_num_fields=64)
    def one(key):
        row=q.get(key,[])
        need(len(row)==1 and row[0],"login_url")
        return row[0]
    redirect=one("redirect_uri")
    state=one("state")
    need(u.netloc=="auth.openai.com" and not u.fragment and one("response_type")=="code"
         and one("code_challenge_method")=="S256" and re.fullmatch(r"[A-Za-z0-9_-]{43}",one("code_challenge"))
         and re.fullmatch(r"[A-Za-z0-9._~-]{16,256}",state)
         and redirect in ("http://localhost:1455/auth/callback","http://127.0.0.1:1455/auth/callback")
         and hashlib.sha256(one("client_id").encode()).hexdigest()==LOGIN_CLIENT_HASH
         and not set(q).intersection({"code","code_verifier","access_token","refresh_token","id_token","client_secret","request_uri"}),"login_url")
    return redirect,state

def cli_authorize(child):
    # Use the CLI's browser sign-in explicitly even on a headless SSH host.
    # Neither the device code flow nor an OS browser on the target is needed.
    import selectors
    buf=b""
    def send(num,method,params):
        obj={"jsonrpc":"2.0","method":method,"params":params}
        if num:obj["id"]=num
        child.stdin.write(json.dumps(obj).encode()+b"\n")
        child.stdin.flush()
    def receive(check,seconds=30):
        nonlocal buf
        until=time.monotonic()+seconds
        with selectors.DefaultSelector() as events:
            events.register(child.stdout,selectors.EVENT_READ)
            while time.monotonic()<until:
                if b"\n" not in buf:
                    if not events.select(.25):
                        need(child.poll() is None,"login_start")
                        continue
                    block=os.read(child.stdout.fileno(),8192)
                    need(block and len(buf)+len(block)<=256*1024,"login_start")
                    buf+=block
                    continue
                line,buf=buf.split(b"\n",1)
                event=json.loads(line)
                if check(event):return event
        raise Problem("expired")
    def rpc(num,method,params):
        send(num,method,params)
        event=receive(lambda m:m.get("id")==num and not m.get("method"))
        need(isinstance(event.get("result"),dict),"login_start")
        return event["result"]
    rpc(1,"initialize",{"clientInfo":{"name":"caveman_login","version":"1.0"},"capabilities":{}})
    send(None,"initialized",{})
    check=rpc(2,"account/read",{"refreshToken":False})
    need("account" in check,"unconfirmed")
    if check["account"] is not None:return
    response=rpc(3,"account/login/start",{"type":"chatgpt"})
    flow=response.get("loginId")
    need(response.get("type")=="chatgpt" and isinstance(flow,str) and 0<len(flow)<=256,"login_start")
    try:
        url=response.get("authUrl")
        redirect,state=validate_cli_url(url)
        sys.stdout.write(json.dumps({"step":"authorize","url":url})+"\n")
        sys.stdout.flush()
        with selectors.DefaultSelector() as events:
            events.register(sys.stdin.buffer,selectors.EVENT_READ)
            need(events.select(245),"expired")
        value=sys.stdin.buffer.readline(4098)
        need(value not in (b"",b"cancel\n",b"cancel\r\n"),"cancelled")
        need(value.endswith(b"\n") and child.poll() is None,"expired")
        callback_to_cli(value.decode("ascii").rstrip("\r\n"),redirect,state)
        event=receive(lambda m:m.get("method")=="account/login/completed"
                      and m.get("params",{}).get("loginId")==flow,35)
        flow=None
        need(event.get("params",{}).get("success") is True,"unconfirmed")
    finally:
        if flow:
            try:send(4,"account/login/cancel",{"loginId":flow})
            except OSError:pass

def device_login(state):
    import signal
    need(state.get("device") and state.get("version"),"not_linked")
    verified_cli(state["version"])
    need(not CONF.is_symlink() and CONF.resolve()==CONF and not (CONF/"auth.json").is_symlink(),"unsafe")
    current=login_status()
    need(current is not None,"cli_probe")
    if current:return {"cli_signed":True,"existing":True}
    options=dict(ENV,BROWSER="/bin/false",DO_NOT_TRACK="1",OTEL_SDK_DISABLED="true",RUST_LOG="off")
    child=subprocess.Popen([str(CLI),"app-server","--stdio","-c","check_for_update_on_startup=false",
                 "-c","analytics.enabled=false","-c","features.apps=false"],env=options,cwd=HOME,stdin=subprocess.PIPE,
                 stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,start_new_session=True)
    try:cli_authorize(child)
    finally:
        try:child.stdin.close()
        except OSError:pass
        try:child.wait(timeout=2)
        except subprocess.TimeoutExpired:pass
        if child.poll() is None:
            try:os.killpg(child.pid,signal.SIGTERM)
            except ProcessLookupError:pass
            try:child.wait(timeout=3)
            except subprocess.TimeoutExpired:
                try:os.killpg(child.pid,signal.SIGKILL)
                except ProcessLookupError:pass
                child.wait(timeout=5)
        child.stdout.close()
    need(login_status() is True,"unconfirmed")
    return {"cli_signed":True}

def cli_status(state):
    # Settings are independently validated by verify(). Never run a third-party
    # CLI, or one whose receipt, digest or links are no longer valid.
    try:
        version=state.get("version")
        if not version:
            return {"cli_state":"external" if external_codex() else "missing"}
        verified_cli(version)
        need(LINK.is_symlink() and os.readlink(LINK)==str(CLI) and cli_version(CLI)==version,"cli_conflict")
        info={"cli_state":"managed","version":version}
        if state.get("device"):
            proc(str(CLI),"features","list",timeout=30,code="cli_probe")
            info["cli_signed"]=login_status()
        return info
    except (Problem,OSError,ValueError,subprocess.TimeoutExpired):
        return {"cli_state":"unavailable"}

def summary(state,diagnostic=None):
    configured=bool(state.get("device"))
    result={"configured":configured,"local":state.get("local",0),"version":"","models":0,"applied":False,
            "running":False,"restored":False,"verified":False,"account":ACCOUNT.pw_name}
    if configured:
        need(file_id(CLIENT)==state["client_sha"],"modified_client")
        data=check_connection(state)
        result["device"]=name(state["device"])
        if diagnostic:result.update(diagnostic)
        applied=bool(data["applied"])
        running=bridge_alive(state)
        if applied and state.get("requested") and not running:
            for _ in range(12):
                time.sleep(.25)
                running=bridge_alive(state)
                if running:break
        result.update({"models":catalog_status(state),"applied":applied,"running":running,"compression":data["compression"],
            "restored":not applied and file_id(CFG)==state.get("baseline")})
        if applied and running and (not diagnostic or diagnostic.get("sync_state") not in ("conflict","error","unverified")):
            verify(state)
            need(endpoint("127.0.0.1",state["local"],"/healthz").get("compression")==data["compression"],"bridge")
            result["verified"]=True
        result.update(cli_status(state))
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
    if op=="check-binding":return inspect_binding(a)
    if not MARK.exists() and (HOME/".config/caveman-client/active").is_file():
        legacy_home=HOME/".config/caveman-client"
        active=name((legacy_home/"active").read_text().strip())
        user_binding(a,read_json(legacy_home/"profiles"/(active+".json")))
        # Keep managing older manual installs without taking over their service.
        if op=="install":raise Problem("other_profile")
        if op=="force-sync":raise Problem("other_profile")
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
        # Alpha.12 could stop before writing the receipt. Reuse only its
        # empty private directories and keep rejecting unknown contents.
        for path in ROOT.iterdir():
            need(path in (BINDIR,STORE),"conflict")
            private_dir(path)
            need(not any(path.iterdir()),"conflict")
        state={"kind":"caveman.control.1","uid":UID}
    if "reconnect" in a:
        need(op in ("install","enroll") and state.get("device"),"binding_changed")
        if op=="enroll":return reconnect_client(a,state)
        return install_client(a,state)
    verify_owner(a,state)
    if op=="cli-login":return device_login(state)
    if op=="install":
        upgraded=install_client(a,state)
        if upgraded:return upgraded
    elif op=="enroll":enroll(a,state)
    elif op=="update":update_codex(a,state)
    elif op in ("sync","force-sync") or (op=="status" and state.get("device") and a.get("client_sha")):
        return summary(state,model_status(a,state))
    elif op=="status":pass
    elif op in ("on","off","compress","direct","probe"):
        need(state.get("device"),"not_linked")
        need(file_id(CLIENT)==state["client_sha"],"modified_client")
        if op=="on":on(state)
        if op=="off":off(state)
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
sys.stdout.write(json.dumps(result,separators=(",",":"))+"\n")
sys.stdout.flush()
