"""Exercise packaged Pod network checks in disposable Linux namespaces.

Run as root with Python 3.12+. Creates no named namespaces or host firewall
rules. The client, gateway router and mock container have separate networks.
Real Netfilter handles TCP, route lookup, DNAT and the UFW forwarding chain.
The UFW status command, SSH environment and Podman service are fixtures.
"""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
from contextlib import ExitStack, contextmanager

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("fixture", HERE / "verify_deletion.py")
fixture = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixture)

HOST = "192.168.70.61"
PC = "192.168.70.153"
OTHER = "192.168.70.154"
CONTAINER = "10.88.20.8"
ENV = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "LC_ALL": "C"}
PARENT = os.readlink("/proc/self/ns/net")
# Exercise the old mapping independently with CAVEMAN_TEST_LEGACY=1.
MAPPED = os.environ.get("CAVEMAN_TEST_LEGACY") != "1"
INNER_API, INNER_UI = (18787, 21000) if MAPPED else (8080, 8443)


def ns():
    return os.readlink("/proc/self/ns/net")


def detached():
    if ns() == PARENT:
        raise RuntimeError("Refusing host network")


def cmd(*args, stdin=None):
    detached()
    cp = subprocess.run(args, env=ENV, text=True, input=stdin, capture_output=True, timeout=8)
    if cp.returncode:
        raise RuntimeError((args[0], args[1], cp.returncode))
    return cp.stdout


PEER = r"""
import os,sys,socket,threading,subprocess
def ip(*args):
    subprocess.run(["ip",*args], check=True, capture_output=True)
print("ready",flush=True)
assert input()=="start"
ip("link","set","lo","up")
pc=sys.argv[1]=="pc"
dev="workstation" if pc else "pod"
if not pc:
    ip("link","set",dev,"address","02:42:ac:11:00:08")
ip("link","set",dev,"up")
ip("addr","add","192.168.70.153/24" if pc else "10.88.20.8/24","dev",dev)
if pc:
    ip("addr","add","192.168.70.154/24","dev",dev)
    ip("addr","add","93.184.216.34/32","dev",dev)
    ip("addr","add","93.184.216.35/32","dev",dev)
else:
    ip("addr","add","10.88.20.9/24","dev",dev)
ip("route","add","default","via","192.168.70.61" if pc else "10.88.20.1")
if pc:
    def server(s):
        while True:
            c,_=s.accept()
            c.close()
    for port in (443,53,8443):
        threading.Thread(target=server,args=(socket.create_server(("0.0.0.0",port)),),daemon=True).start()
    def udp():
        s=socket.socket(socket.AF_INET,socket.SOCK_DGRAM)
        s.bind(("0.0.0.0",53))
        while True:
            b,addr=s.recvfrom(64)
            s.sendto(b,addr)
    threading.Thread(target=udp,daemon=True).start()
else:
    def worker(s):
        while True:
            c,_=s.accept()
            c.close()
    for port in (8080,8443,18787,21000):
        s=socket.create_server(("10.88.20.8",port))
        threading.Thread(target=worker,args=(s,),daemon=True).start()
print("up",flush=True)
for line in sys.stdin:
    if line.strip()=="exit":break
    src,dst,port=line.strip().split()
    try:
        if not pc and port=="mac":
            assert src in ("02:42:ac:11:00:08","02:42:ac:11:00:09") and dst=="pod"
            ip("link","set",dev,"address",src)
            print("ok",flush=True)
            continue
        if port=="udp":
            with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as sock:
                sock.settimeout(.35)
                sock.bind((src,0))
                sock.sendto(b"unit",(dst,53))
                assert sock.recv(10)==b"unit"
                print("ok",flush=True)
            continue
        with socket.create_connection((dst,int(port)),timeout=.35,source_address=(src,0)):
            print("ok",flush=True)
    except TimeoutError:
        print("timeout",flush=True)
    except OSError:
        print("error",flush=True)
"""


@contextmanager
def peer(kind, left, right, gateway):
    detached()
    p = subprocess.Popen([sys.executable, "-IBu", "-c", PEER, kind],
        env=ENV, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        text=True, preexec_fn=lambda: os.unshare(os.CLONE_NEWNET))
    try:
        assert p.stdout.readline().strip() == "ready"
        assert os.readlink(f"/proc/{p.pid}/ns/net") not in (PARENT, ns())
        cmd("ip","link","add",left,"type","veth","peer","name",right)
        cmd("ip","link","set",right,"netns",str(p.pid))
        cmd("ip","addr","add",gateway,"dev",left)
        cmd("ip","link","set",left,"up")
        print("start", file=p.stdin, flush=True)
        assert p.stdout.readline().strip()=="up"
        def connect(port, expected, source=PC, target=HOST):
            print(source,target,port,file=p.stdin,flush=True)
            result=p.stdout.readline().strip()
            assert result==("ok" if expected else "timeout"), (port, source==PC, expected, result)
        yield connect
    finally:
        if p.poll() is None:
            try:
                print("exit",file=p.stdin,flush=True)
                p.wait(timeout=3)
            except (BrokenPipeError, subprocess.TimeoutExpired):
                p.terminate()
                p.wait(timeout=2)


def netfilter():
    detached()
    cmd("ip","route","add","93.184.216.0/24","dev","lan0","src",HOST)
    assert Path("/proc/sys/net/ipv4/ip_forward").read_text().strip()=="1", "netns forwarding disabled"
    cmd("iptables","-N","ufw-after-forward")
    cmd("iptables","-A","FORWARD","-m","conntrack","--ctstate","RELATED,ESTABLISHED","-j","ACCEPT")
    cmd("iptables","-A","FORWARD","-j","ufw-after-forward")
    cmd("iptables","-P","FORWARD","DROP")
    # The third mapping is deliberately NOT a Pod port. Check that a rule
    # for the real gateway does not open this alias or the container IP.
    nat = "table inet netavark {\nchain forward_port {\ntype nat hook prerouting priority dstnat; policy accept;\n"
    for public, private in [(18787,INNER_API),(10100,INNER_UI),(19990,INNER_API)]:
        nat += f"ip daddr {HOST} tcp dport {public} dnat ip to {CONTAINER}:{private}\n"
    cmd("nft","-f","-",stdin=nat+"}\n}\n")


def copy_program(root, path):
    loader = "/lib64/ld-linux-x86-64.so.2"
    def copy(src):
        dst = root / str(src).lstrip("/")
        if not dst.exists():
            dst.parent.mkdir(parents=True,exist_ok=True)
            shutil.copy(src,dst)
    copy(loader)
    copy(path)
    libs=subprocess.check_output([loader,"--list",path],env=ENV,text=True)
    for lib in re.findall(r"(?:^|\s)(/[^\s]+)",libs):
        copy(lib)


def prepare(root, tool, manager, uid):
    detached()
    root.chmod(0o755)
    (root/"test-fixture").touch()
    for d in ["dev","tmp","usr/bin","usr/sbin","etc/ufw"]:
        (root/d).mkdir(parents=True,exist_ok=True)
    (root/"tmp").chmod(0o1777)
    (root/"dev/null").touch()
    (root/"dev/null").chmod(0o666)
    (root/"dev/urandom").write_bytes(os.urandom(128))
    fixture.add_bootstrap_tools(root)
    for name in ["systemctl","podman","openssl","curl","ufw","journalctl","cavectl"]:
        dest = root/"usr/bin"/name
        shutil.copyfile(tool if name=="cavectl" else manager, dest)
        dest.chmod(0o755)
    for name in ["iptables","iptables-restore","iptables-save","nft","ip","timeout"]:
        copy_program(root,shutil.which(name,path=ENV["PATH"]))
    for lib in Path("/usr/lib/x86_64-linux-gnu/xtables").glob("*.so"):
        dest=root/lib.relative_to("/")
        dest.parent.mkdir(parents=True,exist_ok=True)
        shutil.copy(lib,dest)
    (root/"etc/protocols").write_text("tcp 6 TCP\nudp 17 UDP\n")
    (root/"etc/hosts").write_text("93.184.216.34 chatgpt.com auth.openai.com\n")
    (root/"etc/resolv.conf").write_text("nameserver 192.168.70.153\n")
    with (root/"etc/nsswitch.conf").open('a') as nss:nss.write("hosts: files\n")
    base="/home/owner" if uid else "/root"
    home=root/base[1:]
    home.mkdir(parents=True, mode=0o700)
    (home/"manager").mkdir(mode=0o700)
    for directory in (home,home/"manager"):
        os.chown(directory,uid,uid)
    after=root/"etc/ufw/after.rules"
    after.write_text("# fixture\n*filter\n:ufw-after-forward - [0:0]\n# keep this original text\nCOMMIT\n")
    after.chmod(0o640)
    return base,home,after


def simultaneous_owners(tool, manager):
    """Two unprivileged UIDs request the same ports in one network namespace."""
    import socket
    import time
    detached()
    with ExitStack() as stack:
        for port in (8080, 8443):
            stack.enter_context(socket.create_server(("0.0.0.0", port)))
        def launch(uid, hold):
            jail = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="caveman-race-")))
            base, home, _ = prepare(jail, tool, manager, uid)
            flags = home / "manager"
            (flags / "mapped").touch()
            if hold:
                (flags / "hold-start").touch()
            def isolate():
                os.chroot(jail)
                os.chdir(base)
                os.setgroups([])
                os.setgid(uid)
                os.setuid(uid)
                os.umask(0o077)
            proc = subprocess.Popen(
                ["/usr/bin/cavectl", "install", "demo", "--image", "localhost/test:v2",
                 "--bind", HOST, "--port", "8080", "--admin-port", "8443",
                 "--allow-port-fallback", "--json"],
                env=dict(ENV, HOME=base, USER="owner"), preexec_fn=isolate,
                stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            return proc, flags
        def read(proc):
            out, _ = proc.communicate(timeout=18)
            assert proc.returncode == 0
            pod = json.loads(out)
            assert pod["active"] and pod["mapped_ports"]
            return pod["port"], pod["admin_port"]
        first, flags = launch(1002, True)
        try:
            for _ in range(250):
                if (flags / "handoff").exists():
                    break
                assert first.poll() is None
                time.sleep(.02)
            assert (flags / "handoff").exists()
            # No TCP port is bound now. Only the in-kernel claim protects
            # the transition to the new systemd service across owners.
            for port in (18787, 18801):
                with socket.socket() as probe:
                    probe.bind((HOST, port))
            second, _ = launch(1003, False)
            assert read(second) == (18788, 18802)
        finally:
            (flags / "hold-start").unlink(missing_ok=True)
            previous = read(first)
        assert previous == (18787, 18801)
        print("fixture=cross_uid_overlapping_install_handoff_guard_ok", flush=True)


def exercise(tool,manager,connect,outgoing,uid,release=None):
    detached()
    with tempfile.TemporaryDirectory(prefix="caveman-lan-") as path:
        root=Path(path)
        base,home,after=prepare(root,tool,manager,uid)
        flags=home/"manager"
        if MAPPED: (flags/"mapped").touch()
        original=after.read_bytes()
        user="owner" if uid else "root"
        def isolate():
            os.chroot(root)
            os.chdir(base)
            os.setgroups([])
            os.setgid(uid)
            os.setuid(uid)
            os.umask(0o077)
        def call(*args,source=PC,fail=None,upload=False):
            detached()
            payload=None
            remote=["/usr/bin/cavectl",*args,"--json"]
            if release and upload:
                payload,script,digests=release
                quoted=script.replace("'","'\\''")
                remote=["/usr/bin/bash","--norc","--noprofile","-c",
                    f"exec bash -c '{quoted}' bootstrap maintenance '{user}' {digests} "+" ".join(args)]
            child_env=dict(ENV,HOME=base,USER=user)
            if args[0]!="refresh-outbound":
                child_env["SSH_CONNECTION"]=f"{source} 50215 {HOST} 22"
            result=subprocess.run(remote,input=payload,preexec_fn=isolate,
                env=child_env,
                capture_output=True,timeout=20)
            if fail:
                if fail == "CAVE2_ERROR|home":
                    assert release and upload and result.returncode==1
                    assert result.stdout.strip()==b"CAVE2_ERROR|home"
                    return
                assert result.returncode and fail.encode() in result.stderr,(args[0],fail,result.returncode)
                return
            if result.returncode:
                hints=["UFW","firewall","identity","certificate","permission","Pod is not","quadlet","managed","container","unavailable","invalid value","os error","config","address","service"]
                reason=next((h for h in hints if h.encode() in result.stderr),"unexpected")
                raise AssertionError((args[0],args[-1] if args[0]=="network" else "operation",result.returncode,reason))
            return json.loads(result.stdout)
        item=call("install","demo","--bind",HOST,"--port","18787","--admin-port","10100","--image","localhost/test:v2")
        assert item["mapped_ports"] == MAPPED
        pin=item["fingerprint_sha256"]
        def network(mode="check",client=PC,source=PC,fail=None,public="18787",identity=pin,upload=False):
            return call("network","demo",identity,HOST,public,"10100",client,mode,
                source=source,fail=fail,upload=upload)
        crt=home/".local/share/caveman/instances/demo/certs/server.crt"
        crt.chmod(0o666)
        network("check",fail="invalid public certificate")
        crt.chmod(0o644)
        first=network(upload=True)
        assert first["source_match"] and first["gateway"]["healthy"] and first["admin"]["healthy"]
        assert hashlib.sha256(bytes.fromhex(first["certificate_der"])).hexdigest()==pin
        def outbound(mode,review,fail=None,upload=False):
            return call("network","demo",pin,HOST,"18787","10100",PC,mode,review,fail=fail,upload=upload)
        lease=home/".local/share/caveman/instances/demo/secrets/codex-probe.json"
        record=lease.with_name("devices.json").read_bytes()
        outbound("begin-probe","a"*64,upload=True)
        assert lease.is_file() and lease.stat().st_mode & 0o077==0
        outbound("begin-probe","b"*64,fail="test in progress")
        outbound("end-probe","b"*64)
        assert lease.is_file()
        outbound("end-probe","a"*64,upload=True)
        assert not lease.exists() and record==lease.with_name("devices.json").read_bytes()
        assert original==after.read_bytes()
        if uid:
            assert first["fw"]=="owner"
            outbound("enable-outbound-auto","a"*64,fail="network permission denied")
            call("refresh-outbound","demo","--fingerprint",pin,fail="network permission denied")
            outbound("allow-outbound","a"*64,fail="network permission denied")
            network("allow-gateway",fail="network permission denied")
            assert original==after.read_bytes()
            print("fixture=owner_diagnostics_no_privilege_escalation")
            return
        assert first["fw"]=="ready",("first",first["fw"])
        plan=first["outbound"]
        assert plan["oauth"] is True
        assert plan["can_apply"] and plan["policy"]=="ready", ("plan",plan["policy"])
        assert plan["dns"]==[PC] and plan["https"]==["93.184.216.34"]
        outbound("allow-outbound","a"*64,fail="plan changed")
        (flags/"untrusted-resolver").touch()
        assert network()["outbound"]["policy"]=="resolver"
        (flags/"untrusted-resolver").unlink()
        (flags/"block-after").touch()
        outbound("allow-outbound",plan["review"],fail="HTTPS failed")
        (flags/"block-after").unlink()
        assert after.read_bytes()==original
        outgoing(443,False,CONTAINER,"93.184.216.34")
        outgoing("udp",False,CONTAINER,PC)
        allowed=outbound("allow-outbound",plan["review"],upload=True)
        assert allowed["changed"]==3 and allowed["outbound"]["state"]=="tls"
        outgoing(443,True,CONTAINER,"93.184.216.34")
        outgoing(443,False,CONTAINER,"93.184.216.35")
        outgoing(8443,False,CONTAINER,"93.184.216.34")
        outgoing(443,False,"10.88.20.9","93.184.216.34")
        outgoing(53,True,CONTAINER,PC)
        outgoing("udp",True,CONTAINER,PC)
        outgoing("udp",False,CONTAINER,OTHER)
        connect(18787,False)
        assert not network()["outbound"]["can_apply"]
        (root/"etc/hosts").write_text("93.184.216.35 chatgpt.com auth.openai.com\n")
        next_plan=network()["outbound"]
        assert next_plan["stale"] and next_plan["can_apply"]
        outbound("allow-outbound",allowed["outbound"]["review"],fail="plan changed")
        replaced=outbound("allow-outbound",next_plan["review"],upload=True)
        outgoing(443,False,CONTAINER,"93.184.216.34")
        outgoing(443,True,CONTAINER,"93.184.216.35")
        outbound("revoke-outbound",replaced["outbound"]["review"],upload=True)
        outgoing(443,False,CONTAINER,"93.184.216.35")
        assert after.read_bytes()==original
        (root/"etc/hosts").write_text("93.184.216.34 chatgpt.com auth.openai.com\n")
        print("fixture=egress_scope_dns_tcp_udp_https_refresh_rollback_and_probe_lease",flush=True)
        # Use a real binary and receipt inside the synthetic root directory.
        # Only the service manager is simulated. No timer is installed on the host.
        system=root/"etc/systemd/system"
        system.mkdir(parents=True,exist_ok=True)
        installed=home/".local/bin/cavectl"
        installed.parent.mkdir(mode=0o700,exist_ok=True)
        shutil.copyfile(tool,installed)
        installed.chmod(0o755)
        receipt=home/".local/share/caveman/installer/cavectl.sha256"
        receipt.parent.mkdir(mode=0o700,exist_ok=True)
        receipt.write_text(hashlib.sha256(tool.read_bytes()).hexdigest()+"\n")
        receipt.chmod(0o600)
        permission=home/".local/share/caveman/instances/demo/outbound-auto.json"
        def tick(fail=None,identity=pin):
            return call("refresh-outbound","demo","--fingerprint",identity,fail=fail)
        def enable(fail=None):
            return outbound("enable-outbound-auto",network()["outbound"]["review"],fail=fail,upload=True)
        assert not list(system.glob("caveman-egress-*"))
        assert tick()["changed"]==0
        assert network()["outbound"]["auto"]=="off"
        outbound("enable-outbound-auto","b"*64,fail="plan changed")
        call("network","demo",pin,HOST,"18787","10100",PC,"enable-outbound-auto",
             network()["outbound"]["review"],source=OTHER,fail="network permission denied")
        for flag, error in [("timer-failed","activation failed"),("foreign-timer","registration conflict")]:
            (flags/flag).touch()
            enable(fail=error)
            (flags/flag).unlink()
            assert not permission.exists() and not list(system.glob("caveman-egress-*"))
            assert after.read_bytes()==original
            outgoing(443,False,CONTAINER,"93.184.216.34")
        receipt.write_text("0"*64)
        enable(fail="auto tool unavailable")
        assert not permission.exists() and after.read_bytes()==original
        receipt.write_text(hashlib.sha256(tool.read_bytes()).hexdigest()+"\n")
        installed.parent.chmod(0o777)
        # The packaged launcher rejects an unsafe root home before running cavectl.
        outbound("enable-outbound-auto",network()["outbound"]["review"],fail="auto tool unavailable")
        if release:
            enable(fail="CAVE2_ERROR|home")
        assert not permission.exists() and after.read_bytes()==original
        # Existing installer permits root:root 0775 only below /root (0700).
        installed.parent.chmod(0o775)
        first_auto=enable()
        assert first_auto["changed"]==3 and first_auto["outbound"]["auto"]=="on"
        assert permission.is_file() and permission.stat().st_mode&0o077==0
        timer,=system.glob("caveman-egress-*.timer")
        worker=timer.with_suffix(".service")
        assert "OnUnitInactiveSec=5min" in timer.read_text()
        assert f"ExecStart=/root/.local/bin/cavectl refresh-outbound demo --fingerprint {pin}\n" in worker.read_text()
        assert not any(text in worker.read_text() for text in ("SSH_CONNECTION","--image","shell","password","admin-key"))
        if os.environ.get("CAVEMAN_VERIFY_UNIT_FILES")=="1":
            # systemctl --root checks only this disposable filesystem. Never
            # enable or start an actual service on the host running this test.
            assert root.resolve()==root and (root/"test-fixture").is_file()
            for target in ["sysinit","basic","timers","shutdown","network-online"]:
                (system/(target+".target")).write_text("[Unit]\nDescription=Test target\n")
            cmd("systemd-analyze","--root="+str(root),"--generators=no","--man=no",
                "--recursive-errors=no","verify",worker.name,timer.name)
            offline=["systemctl","--root="+str(root),"--no-reload"]
            cmd(*offline,"enable",timer.name)
            assert cmd(*offline,"is-enabled",timer.name).strip()=="enabled"
            assert (system/"timers.target.wants"/timer.name).is_symlink()
            cmd(*offline,"disable",timer.name)
            assert not (system/"timers.target.wants"/timer.name).is_symlink()
            print("fixture=systemd_verified_offline_timer_enable_disable_ok",flush=True)
        stable_since=after.stat().st_mtime_ns
        assert tick()["changed"]==0
        assert after.stat().st_mtime_ns==stable_since
        outgoing("udp",True,CONTAINER,PC)
        outgoing(443,True,CONTAINER,"93.184.216.34")
        connect(18787,False)
        connect(10100,False)
        proof=permission.read_bytes()
        static=after.read_bytes()
        tick("identity changed","a"*64)
        with fixture.directory_lock(home/".local/share/caveman/instances"):
            # A timer racing an upgrade/deletion exits immediately.
            detached()
            tick_process=subprocess.run(["/usr/bin/cavectl","refresh-outbound","demo","--fingerprint",pin],
                env=dict(ENV,HOME=base,USER=user),preexec_fn=isolate,capture_output=True,timeout=3)
            assert tick_process.returncode==0 and permission.read_bytes()==proof
        with (flags/"timer-off").open("w"):
            assert network()["outbound"]["auto"]=="paused"
            assert tick()["changed"]==0
        (flags/"timer-off").unlink()
        (flags/"timer-dropin").touch()
        tick("registration conflict")
        assert network()["outbound"]["auto"]=="conflict"
        (flags/"timer-dropin").unlink()
        original_worker=worker.read_bytes()
        worker.write_bytes(original_worker+b"# external edit\n")
        tick("registration conflict")
        assert network()["outbound"]["auto"]=="conflict"
        assert worker.read_bytes()==original_worker+b"# external edit\n"
        worker.write_bytes(original_worker)
        # Even a new DNS server trusted by the Linux host needs explicit review.
        (root/"etc/resolv.conf").write_text("nameserver 192.168.70.154\n")
        (flags/"new-resolver").touch()
        assert network()["outbound"]["auto"]=="review"
        tick("scope needs review")
        outgoing("udp",False,CONTAINER,OTHER)
        (flags/"new-resolver").unlink()
        (root/"etc/resolv.conf").write_text("nameserver 192.168.70.153\n")
        (root/"etc/hosts").write_text("127.0.0.1 chatgpt.com auth.openai.com\n")
        tick("resolve")
        (root/"etc/hosts").write_text("93.184.216.35 chatgpt.com auth.openai.com\n")
        for flag,error in [("unhealthy","curl failed"),("bad-nat","mapping changed"),
                           ("wrong-image","mapping changed"),("foreign","unrelated"),
                           ("block-after","HTTPS failed")]:
            (flags/flag).touch()
            tick(error)
            (flags/flag).unlink()
            assert after.read_bytes()==static and permission.read_bytes()==proof
        outgoing(443,True,CONTAINER,"93.184.216.34")
        outgoing(443,False,CONTAINER,"93.184.216.35")
        # Removing the reviewed rules by hand must never cause re-enrollment.
        after.write_bytes(original)
        tick("scope needs review")
        assert after.read_bytes()==original
        after.write_bytes(static)
        assert tick()["changed"]==2
        assert tick()["changed"]==0
        assert permission.read_bytes()!=proof
        assert not network()["outbound"]["stale"]
        outgoing(443,False,CONTAINER,"93.184.216.34")
        outgoing(443,True,CONTAINER,"93.184.216.35")
        outgoing(8443,False,CONTAINER,"93.184.216.35")
        outgoing(443,False,"10.88.20.9","93.184.216.35")
        # Recreate only the private test Pod's address translation and interface.
        def mapping(new_ip):
            detached()
            nat="flush chain inet netavark forward_port\n"
            for public,private in [(18787,INNER_API),(10100,INNER_UI),(19990,INNER_API)]:
                nat+=f"add rule inet netavark forward_port ip daddr {HOST} tcp dport {public} dnat ip to {new_ip}:{private}\n"
            cmd("nft","-f","-",stdin=nat)
        (flags/"new-lease").touch()
        (flags/"new-mac").touch()
        mapping("10.88.20.9")
        outgoing("mac",True,"02:42:ac:11:00:09","pod")
        assert tick()["changed"]==6
        outgoing(443,True,"10.88.20.9","93.184.216.35")
        outgoing(443,False,CONTAINER,"93.184.216.35")
        outgoing("mac",True,"02:42:ac:11:00:08","pod")
        outgoing(443,False,"10.88.20.9","93.184.216.35")
        (flags/"new-lease").unlink()
        (flags/"new-mac").unlink()
        mapping(CONTAINER)
        call("restart","demo")
        assert not network()["outbound"]["stale"]
        outgoing(443,True,CONTAINER,"93.184.216.35")
        before_off=after.read_bytes()
        (flags/"fail-reload").touch()
        outbound("disable-outbound-auto",network()["outbound"]["review"],fail="timer deactivation failed")
        assert network()["outbound"]["auto"]=="on"
        assert timer.is_file() and worker.is_file() and after.read_bytes()==before_off
        disabled=outbound("disable-outbound-auto",network()["outbound"]["review"],upload=True)
        assert disabled["outbound"]["auto"]=="off" and after.read_bytes()==before_off
        assert not permission.exists() and not timer.exists() and not worker.exists()
        assert tick()["changed"]==0
        outgoing(443,True,CONTAINER,"93.184.216.35")
        # Existing fixed permission can opt in without adding duplicate rules.
        assert enable()["changed"]==0
        outbound("revoke-outbound",network()["outbound"]["review"],upload=True)
        assert not permission.exists() and not timer.exists() and not worker.exists()
        assert tick()["changed"]==0 and after.read_bytes()==original
        outgoing(443,False,CONTAINER,"93.184.216.35")
        (root/"etc/hosts").write_text("93.184.216.34 chatgpt.com auth.openai.com\n")
        print("fixture=auto_approval_failures_and_privacy_rollback_scope_lease_mac_dns_https_pause_revoke_ok",flush=True)
        assert first["gateway"]["blocked"] and first["admin"]["blocked"]
        network("allow-gateway",identity="0"*64,fail="identity changed")
        network("allow-gateway",public="18788",fail="identity changed")
        network("allow-gateway",source=OTHER,fail="network permission denied")
        assert network(source=OTHER)["fw"]=="source"
        for marker,expected in [("disabled","inactive"),("bad-nat","mapping")]:
            f=flags/marker
            f.touch()
            assert network()["fw"]==expected
            network("allow-both",fail="prerequisites changed")
            f.unlink()
        (flags/"no-log").touch()
        assert not network()["gateway"]["blocked"]
        (flags/"no-log").unlink()
        (flags/"admin-down").touch()
        network("allow-both",fail="admin port is unavailable")
        (flags/"admin-down").unlink()
        (flags/"unhealthy").touch()
        network("allow-gateway",fail="gateway is unhealthy")
        (flags/"unhealthy").unlink()
        assert original==after.read_bytes()
        connect(18787,False)
        connect(10100,False)
        print("fixture=blocked_before_approval_source_identity_service_ufw_guards_ok",flush=True)
        checker=root/"usr/sbin/iptables"
        real=checker.with_name("real-checker")
        checker.rename(real)
        shutil.copyfile(manager,checker)
        checker.chmod(0o755)
        network("allow-gateway",fail="add check failed")
        checker.unlink()
        real.rename(checker)
        connect(18787,False)
        assert original==after.read_bytes()
        print("fixture=failed_live_check_rolled_back",flush=True)
        granted=network("allow-gateway",upload=True)
        assert granted["changed"]==1 and granted["owned"]==1
        assert granted["gateway"]["managed"] and not granted["admin"]["managed"]
        connect(18787,True)
        connect(10100,False)
        connect(18787,False,OTHER)
        connect(19990,False)
        connect(INNER_API,False,target=CONTAINER)
        connect(INNER_UI,False,target=CONTAINER)
        assert network("allow-gateway")["changed"]==0
        # Simulate the UFW chain being reconstructed from its persistent file
        # only in this throwaway routing namespace.
        cmd("iptables","-F","ufw-after-forward")
        connect(18787,False)
        cmd("iptables-restore","--noflush",stdin=after.read_text())
        connect(18787,True)
        connect(10100,False)
        connect(18787,False,OTHER)
        assert network()["gateway"]["managed"]
        print("fixture=reloaded_persistent_file_only_gateway",flush=True)
        print("fixture=only_pc_only_original_port_only_gateway_idempotent",flush=True)
        grant=network("allow-admin",upload=True)
        assert grant["changed"]==1 and grant["owned"]==2 and grant["admin"]["managed"]
        connect(18787,True)
        connect(10100,True)
        connect(10100,False,OTHER)
        assert network("revoke",upload=True)["owned"]==0
        assert after.read_bytes()==original
        connect(18787,False)
        connect(10100,False)
        both=network("allow-both",upload=True)
        assert both["changed"]==2 and both["owned"]==2
        connect(10100,True)
        connect(18787,True)
        second=network("allow-gateway",source=OTHER,client=OTHER)
        assert second["owned"]==1
        assert network("revoke")["owned"]==0
        connect(18787,False)
        connect(18787,True,OTHER)
        connect(10100,False,OTHER)
        print("fixture=admin_opt_in_and_only_selected_pc_revoked",flush=True)
        assert network("allow-both")["changed"]==2
        assert enable()["outbound"]["auto"]=="on"
        edited=after.read_bytes()
        after.write_bytes(edited.replace(f"--dport {INNER_API}".encode(),b"--dport 8090"))
        assert network()["fw"]=="conflict"
        network("revoke",fail="modified network rules")
        network("allow-gateway",fail="modified network rules")
        after.write_bytes(edited)
        call("delete","demo","--confirm","demo","--fingerprint",pin,upload=True)
        assert not timer.exists() and not worker.exists() and not permission.exists()
        assert after.read_bytes()==original and after.stat().st_mode&0o777==0o640
        connect(18787,False)
        connect(10100,False)
        connect(18787,False,OTHER)
        assert "caveman-v2-" not in cmd("iptables-save","-t","filter")
        assert "caveman-out-v1-" not in cmd("iptables-save","-t","filter")
        gateway=call("install","demo","--bind",HOST,"--port","18787","--image","localhost/test:v2")
        def gateway_only(mode, fail=None):
            return call("network","demo",gateway["fingerprint_sha256"],HOST,"18787","0",PC,mode,
                        fail=fail,upload=True)
        assert gateway_only("check")["admin"] is None
        gateway_only("allow-admin",fail="admin port is unavailable")
        assert gateway_only("allow-gateway")["owned"]==1
        connect(18787,True)
        connect(10100,False)
        call("delete","demo","--confirm","demo","--fingerprint",gateway["fingerprint_sha256"],upload=True)
        assert after.read_bytes()==original
        print("fixture=gateway_without_admin_ok")
        assert not list((root/"tmp").iterdir())
        print("fixture=deletion_removes_only_owned_rules_bytes_restored")


if __name__=="__main__":
    if not __debug__ or os.geteuid()!=0:
        raise RuntimeError("Requires assertions and disposable namespaces")
    binary,manager=Path(sys.argv[1]),Path(sys.argv[2])
    release=fixture.load_release(Path(sys.argv[3]),binary) if len(sys.argv)>3 else None
    os.unshare(os.CLONE_NEWNET)
    detached()
    assert len(cmd("ip","-br","link").splitlines())==1
    cmd("ip","link","set","lo","up")
    with ExitStack() as scope:
        connect=scope.enter_context(peer("pc","lan0","workstation",HOST+"/24"))
        outgoing=scope.enter_context(peer("pod","podman0","pod","10.88.20.1/24"))
        netfilter()
        if MAPPED:
            simultaneous_owners(binary,manager)
        for uid in (1002,0):
            exercise(binary,manager,connect,outgoing,uid,release)
    print(f"isolation=netns_chroot_verified packaged={bool(release)} mapped={MAPPED}")
