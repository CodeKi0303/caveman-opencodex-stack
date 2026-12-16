//! LAN diagnostics run as the inspected login. Only root can alter UFW.
//! Private proxy settings belong to the verified owner of the rootless Pod.
use super::*;
use anyhow::anyhow;
use sha2::{Digest, Sha256};
use std::{env, fmt::Write as _, net::Ipv4Addr};

mod ca;
mod firewall;
mod proxy;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum Operation {
    Check,
    AllowGateway,
    AllowAdmin,
    AllowBoth,
    Revoke,
    AllowOutbound,
    EnableOutboundAuto,
    DisableOutboundAuto,
    RevokeOutbound,
    BeginProbe,
    EndProbe,
    UseProxy,
    SetProxy,
    UndoProxy,
    ApplyCa,
    RemoveCa,
}

#[derive(clap::Args)]
pub(crate) struct Request {
    name: Name,
    fingerprint: String,
    bind: Ipv4Addr,
    port: u16,
    /// Zero means that this Pod has no management port.
    admin_port: u16,
    /// Address selected by the Windows route to this Pod. Never an arbitrary subnet.
    client: Ipv4Addr,
    #[arg(value_enum)]
    operation: Operation,
    /// Digest of the verified Pod and exact outbound destinations reviewed by the user.
    review: Option<String>,
    /// Read the login's proxy hint and optional manual endpoint over a pipe.
    #[arg(long)]
    proxy_input: bool,
}

impl Request {
    pub(super) fn read_only(&self) -> bool {
        self.operation == Operation::Check
    }
}

fn ssh_pair() -> Option<(Ipv4Addr, Ipv4Addr)> {
    let raw = env::var("SSH_CONNECTION").ok()?;
    let words = raw.split_ascii_whitespace().collect::<Vec<_>>();
    let [from, source_port, to, dest_port] = words.as_slice() else {
        return None;
    };
    if source_port.parse::<u16>().ok()? == 0 || dest_port.parse::<u16>().ok()? == 0 {
        return None;
    }
    Some((from.parse().ok()?, to.parse().ok()?))
}

fn certificate(paths: &Layout, pod: &Instance) -> Result<String> {
    use std::os::unix::fs::MetadataExt;
    let path = paths.dir(&pod.name).join("certs/server.crt");
    // OpenSSL normally creates the public .crt with 0644 under umask 022.
    // Keep the enclosing directory private and reject replaceable files.
    private(&paths.dir(&pod.name).join("certs"), true)?;
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_file()
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.mode() & 0o022 == 0
            && m.len() <= 128 * 1024,
        "invalid public certificate"
    );
    let cert = tool("openssl")
        .args(["x509", "-outform", "DER", "-in"])
        .arg(&path)
        .output()?;
    ensure!(
        cert.status.success()
            && !cert.stdout.is_empty()
            && cert.stdout.len() <= 32768
            && format!("{:x}", Sha256::digest(&cert.stdout))
                == pod.fingerprint_sha256.to_ascii_lowercase(),
        "selected Pod certificate changed"
    );
    let mut encoded = String::with_capacity(cert.stdout.len() * 2);
    for b in cert.stdout {
        write!(encoded, "{b:02x}")?;
    }
    Ok(encoded)
}

fn admin_up(paths: &Layout, pod: &Instance, port: u16) -> bool {
    let cert = paths.dir(&pod.name).join("certs/server.crt");
    let url = format!("https://{}:{port}/", pod.bind);
    checked(
        tool("curl")
            .args([
                "--disable",
                "--silent",
                "--noproxy",
                "*",
                "--max-time",
                "4",
                "--output",
                "/dev/null",
                "--write-out",
                "%{http_code}",
                "--cacert",
            ])
            .arg(cert)
            .arg(url),
    )
    .is_ok_and(|s| s == "401")
}

fn check_snapshot(paths: &Layout, r: &Request) -> Result<Instance> {
    let p = paths.read(&r.name)?;
    ensure!(
        hex_digest(&r.fingerprint)
            && r.fingerprint.eq_ignore_ascii_case(&p.fingerprint_sha256)
            && r.bind == p.bind
            && r.bind.is_private()
            && r.port == p.port
            && r.admin_port == p.admin_port.unwrap_or(0),
        "selected Pod identity changed"
    );
    ensure!(active(&p.name)?, "Pod is not active");
    verify_container(&p.name, false)?;
    Ok(p)
}

pub(super) fn run(paths: &Layout, r: Request, json: bool) -> Result<()> {
    use Operation::*;
    let p = check_snapshot(paths, &r)?;
    let der = certificate(paths, &p)?;
    let mut gateway_ok = health(paths, &p).is_ok_and(|s| s["maintenance"] == false);
    let peer = ssh_pair();
    let same_source =
        peer == Some((r.client, p.bind)) && r.client.is_private() && r.client != p.bind;
    let route = if !paths.system {
        Err("owner")
    } else if !same_source {
        Err("source")
    } else {
        firewall::inspect(&p, r.client)
    };
    let mut changed = 0;
    let proxy_change = matches!(r.operation, UseProxy | SetProxy | UndoProxy);
    let ca_change = matches!(r.operation, ApplyCa | RemoveCa);
    let input = proxy::Input::read(&r, paths.system)?;
    if proxy_change || ca_change {
        ensure!(
            (!paths.system || ca_change && input.manual.is_none())
                && same_source
                && gateway_ok
                && json
                && r.proxy_input,
            "proxy permission denied"
        );
        proxy::apply(paths, &p, &r, &input)?;
        gateway_ok = health(paths, &p).is_ok_and(|s| s["maintenance"] == false);
    }
    let proxy_plan = (!paths.system && same_source && gateway_ok && r.proxy_input)
        .then(|| proxy::describe(paths, &p, &input));
    let ca_state = (same_source && gateway_ok)
        .then(|| ca::status(paths, &p).ok())
        .flatten();
    let admin_ok = p.admin_port.is_some_and(|port| admin_up(paths, &p, port));
    if matches!(r.operation, BeginProbe | EndProbe) {
        ensure!(same_source && json, "network permission denied");
        let digest = r
            .review
            .as_deref()
            .filter(|v| hex_digest(v))
            .context("invalid test reference")?;
        probe_lease(paths, &p, r.client, digest, r.operation == BeginProbe)?;
        println!(
            "{}",
            json!({"test_lease":true,"pod":p.name,"forward":p.auth=="forward"})
        );
        return Ok(());
    }
    let outbound = matches!(
        r.operation,
        AllowOutbound | EnableOutboundAuto | DisableOutboundAuto | RevokeOutbound
    );
    ensure!(
        (outbound || proxy_change || ca_change) == r.review.is_some(),
        "invalid review scope"
    );
    if !r.read_only() && !outbound && !proxy_change && !ca_change {
        ensure!(paths.system && same_source, "network permission denied");
        check_snapshot(paths, &r)?;
        let (add, remove) = if r.operation == Revoke {
            (Vec::new(), firewall::owned(&p, Some(r.client))?)
        } else {
            // A manual edit between inspection and approval invalidates the plan.
            firewall::owned(&p, Some(r.client))?;
            let path = route
                .as_ref()
                .map_err(|_| anyhow!("firewall prerequisites changed"))?;
            let mut add = Vec::new();
            if matches!(r.operation, AllowGateway | AllowBoth) {
                ensure!(gateway_ok, "gateway is unhealthy");
                add.push(path.rule(&p, false)?);
            }
            if matches!(r.operation, AllowAdmin | AllowBoth) {
                ensure!(admin_ok, "admin port is unavailable");
                add.push(path.rule(&p, true)?);
            }
            (add, Vec::new())
        };
        changed = firewall::commit(&add, &remove)?;
    }
    let egress = firewall::outbound::check(
        paths,
        &p,
        &r,
        route.as_ref().ok(),
        same_source,
        gateway_ok,
        &mut changed,
    )?;
    let owned = if paths.system && same_source {
        firewall::owned(&p, Some(r.client)).ok()
    } else {
        Some(Vec::new())
    };
    let state = if owned.is_none() {
        "conflict"
    } else {
        route.as_ref().err().copied().unwrap_or("ready")
    };
    let owned = owned.unwrap_or_default();
    let report = |admin: bool, healthy: bool| {
        let rule = route.as_ref().ok().and_then(|l| l.rule(&p, admin).ok());
        let installed = rule
            .as_ref()
            .is_some_and(|s| owned.contains(s) && firewall::live(s));
        let blocked = route.as_ref().is_ok_and(|l| l.blocked(admin));
        json!({"healthy":healthy,"blocked":blocked,"managed":installed})
    };
    if json {
        println!(
            "{}",
            json!({
                "version":1, "pod":p.name, "bind":p.bind, "port":p.port,
                "admin_port":p.admin_port, "client":r.client,
                "source_match":same_source, "certificate_der":der,
                "fw":state, "gateway":report(false,gateway_ok),
                "admin":p.admin_port.map(|_|report(true,admin_ok)),
                "changed":changed,"owned":owned.len(),"outbound":egress, "proxy":proxy_plan,"ca":ca_state,
            })
        );
    } else {
        println!(
            "{}  gateway={}  admin={}  firewall={}  changed={changed}",
            p.name, gateway_ok, admin_ok, state
        );
    }
    Ok(())
}

pub(super) fn refresh_outbound(paths: &Layout, name: &Name, pin: &str) -> Result<usize> {
    ensure!(paths.system && hex_digest(pin), "network permission denied");
    let pod = paths.read(name)?;
    ensure!(
        pod.fingerprint_sha256.eq_ignore_ascii_case(pin),
        "selected Pod identity changed"
    );
    firewall::outbound::refresh(paths, &pod)
}

pub(super) fn after_start(paths: &Layout, pod: &Instance) {
    if paths.system && firewall::outbound::refresh(paths, pod).is_err() {
        // The service is up. An egress problem is not an image failure.
        eprintln!("Check the saved outbound policy for this Pod.");
    }
}

pub(super) struct Detached {
    rules: Vec<String>,
    grant: Option<firewall::outbound::Grant>,
}

pub(super) fn detach(paths: &Layout, pod: &Instance) -> Result<Detached> {
    if !paths.system {
        return Ok(Detached {
            rules: vec![],
            grant: None,
        });
    }
    let mut rules = firewall::owned(pod, None)?;
    rules.extend(firewall::outbound::owned(pod)?);
    let grant = firewall::outbound::detach(paths, pod)?;
    if let Err(e) = firewall::commit(&[], &rules) {
        if let Some(previous) = grant {
            firewall::outbound::reattach(paths, pod, &previous)
                .context("outbound timer recovery required")?;
        }
        return Err(e);
    }
    Ok(Detached { rules, grant })
}

pub(super) fn restore(paths: &Layout, pod: &Instance, removed: &Detached) -> Result<()> {
    firewall::commit(&removed.rules, &[])?;
    if let Some(previous) = &removed.grant {
        firewall::outbound::reattach(paths, pod, previous)?;
    }
    Ok(())
}

// The owner writes only a verifier on the read-only secrets mount. It is not
// a device and cannot outlive the gateway's short server-side deadline.
fn probe_lease(
    paths: &Layout,
    p: &Instance,
    client: Ipv4Addr,
    digest: &str,
    begin: bool,
) -> Result<()> {
    let dir = paths.dir(&p.name).join("secrets");
    private(&dir, true)?;
    let path = dir.join("codex-probe.json");
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    if path.try_exists()? {
        private(&path, false)?;
        ensure!(path.metadata()?.len() <= 1024, "invalid test lease");
        let prev: Value = serde_json::from_slice(&fs::read(&path)?)?;
        if !begin {
            if prev["digest"] == digest && prev["client"] == client.to_string() {
                fs::remove_file(&path)?
            }
            return Ok(());
        }
        ensure!(
            prev["created"]
                .as_u64()
                .is_some_and(|t| now.saturating_sub(t) >= 120),
            "test in progress"
        );
        fs::remove_file(&path)?;
    }
    if begin {
        write_new(
            &path,
            &serde_json::to_vec(&json!({"digest":digest,"created":now,"client":client}))?,
        )?;
    }
    Ok(())
}
