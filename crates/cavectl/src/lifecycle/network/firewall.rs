//! Scope UFW changes to the original published address AND its Podman translation.
//! The input chain, default policies, SSH and other people's rules stay untouched.
use super::*;
use std::{fs::File, os::unix::fs::MetadataExt};
pub(super) mod outbound;

const FILE: &str = "/etc/ufw/after.rules";
const CHAIN: &str = "ufw-after-forward";

fn system_tool(name: &str) -> Command {
    let p = Path::new("/usr/sbin").join(name);
    let mut cmd = Command::new(if p.is_file() {
        p
    } else {
        Path::new("/usr/bin").join(name)
    });
    cmd.env_clear()
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", "/root")
        .env("USER", "root")
        .env("LC_ALL", "C");
    cmd
}

fn interface(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 15
        && value != "lo"
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn via(addr: Ipv4Addr, src: Option<Ipv4Addr>) -> Option<String> {
    let text = checked(system_tool("ip").args(["-4", "route", "get", &addr.to_string()])).ok()?;
    let words = text
        .lines()
        .next()?
        .split_ascii_whitespace()
        .collect::<Vec<_>>();
    let field = |key: &str| words.windows(2).find(|x| x[0] == key).map(|x| x[1]);
    if let Some(expected) = src {
        if field("src")?.parse::<Ipv4Addr>().ok()? != expected {
            return None;
        }
    } else if field("via").is_some() {
        return None;
    }
    let dev = field("dev")?;
    interface(dev).then(|| dev.to_owned())
}

pub(super) struct Route {
    from: Ipv4Addr,
    inbound: String,
    outbound: String,
    denies: [bool; 2],
}

fn identity(pod: &Instance) -> String {
    let key = format!(
        "{}|{}|{}",
        pod.name,
        pod.bind,
        pod.fingerprint_sha256.to_ascii_lowercase()
    );
    format!("caveman-v2-{:x}-", Sha256::digest(key))
}

impl Route {
    pub(super) fn rule(&self, pod: &Instance, admin: bool) -> Result<String> {
        ensure!(
            self.from.is_private()
                && self.from != pod.bind
                && pod.bind.is_private()
                && interface(&self.inbound)
                && interface(&self.outbound)
                && self.inbound != self.outbound,
            "unsafe network path"
        );
        let (api, ui) = pod.listeners();
        let (public, internal) = if admin {
            (
                pod.admin_port.context("no admin port")?,
                ui.context("no admin listener")?,
            )
        } else {
            (pod.port, api)
        };
        ensure!(public >= 1024, "invalid Pod port");
        let tag = format!("{}{public}", identity(pod));
        Ok(format!(
            "{CHAIN} -i {} -o {} -s {}/32 -p tcp -m tcp --dport {internal} -m conntrack --ctstate DNAT --ctdir ORIGINAL --ctproto tcp --ctorigdst {}/32 --ctorigdstport {public} -m comment --comment {tag} -j ACCEPT",
            self.inbound, self.outbound, self.from, pod.bind
        ))
    }

    pub(super) fn blocked(&self, admin: bool) -> bool {
        self.denies[usize::from(admin)]
    }
}

fn port_maps(nat: &str, host: Ipv4Addr, port: u16, inner: Ipv4Addr, target: u16) -> bool {
    let ip = host.to_string();
    let to = format!("{inner}:{target}");
    let same_port = inner.to_string();
    let public = port.to_string();
    nat.lines().any(|l| {
        let a = l.split_ascii_whitespace().collect::<Vec<_>>();
        let contains = |part: &[&str]| a.windows(part.len()).any(|words| words == part);
        // A port-preserving DNAT can omit the destination port. Accept
        // that form only if the original port is the exact listener.
        let translated =
            |p: &str| contains(&["dnat", "ip", "to", p]) || contains(&["dnat", "to", p]);
        (contains(&["ip", "daddr", &ip])
            && contains(&["tcp", "dport", &public])
            && (translated(&to) || (port == target && translated(&same_port))))
            || (contains(&["-d", &format!("{ip}/32")])
                && contains(&["-p", "tcp"])
                && contains(&["--dport", &public])
                && contains(&["-j", "DNAT"])
                && (contains(&["--to-destination", &to])
                    || (port == target && contains(&["--to-destination", &same_port]))))
    })
}

#[test]
fn exact_mapping_requires_the_original_address_and_port() {
    let host = Ipv4Addr::new(192, 168, 1, 25);
    let inner = Ipv4Addr::new(10, 88, 0, 22);
    for prefix in [
        "ip daddr 192.168.1.25 tcp dport 18787 dnat ip to ",
        "-d 192.168.1.25/32 -p tcp --dport 18787 -j DNAT --to-destination ",
    ] {
        for (dest, ok) in [
            ("10.88.0.22", true),
            ("10.88.0.22:18787", true),
            ("10.88.0.23", false),
            ("10.88.0.22:8080", false),
        ] {
            let rule = format!("{prefix}{dest}");
            assert_eq!(port_maps(&rule, host, 18787, inner, 18787), ok);
            assert!(!port_maps(&rule, host, 18788, inner, 18787));
            assert!(!port_maps(&rule, Ipv4Addr::LOCALHOST, 18787, inner, 18787));
            assert!(!port_maps(&rule, host, 18787, inner, 8443));
        }
    }
}

fn forwarding_ready(filter: &str) -> bool {
    filter.lines().any(|s| s.starts_with(":FORWARD DROP "))
        && filter.lines().any(|s| s.starts_with(":ufw-after-forward "))
        && filter
            .lines()
            .any(|s| s == "-A FORWARD -j ufw-after-forward")
}

// The local egress worker checks the same UFW forwarding and exact Podman
// mapping as a review. It has no SSH peer and cannot build an inbound Route.
fn mapped_bridge(pod: &Instance) -> std::result::Result<(Ipv4Addr, String), &'static str> {
    let status = checked(system_tool("ufw").arg("status")).map_err(|_| "unsupported")?;
    if !status.lines().any(|s| s == "Status: active") {
        return Err("inactive");
    }
    let filter =
        checked(system_tool("iptables-save").args(["-t", "filter"])).map_err(|_| "unsupported")?;
    if !forwarding_ready(&filter) {
        return Err("policy");
    }
    let inner = checked(tool("podman").args([
        "container",
        "inspect",
        "--format",
        "{{.NetworkSettings.IPAddress}}",
        &format!("caveman-{}", pod.name),
    ]))
    .ok()
    .and_then(|s| s.parse::<Ipv4Addr>().ok())
    .filter(|i| i.is_private() && *i != pod.bind)
    .ok_or("mapping")?;
    let outbound = via(inner, None).ok_or("mapping")?;
    let (api, ui) = pod.listeners();
    let mut nat =
        checked(system_tool("nft").args(["list", "table", "inet", "netavark"])).unwrap_or_default();
    if !port_maps(&nat, pod.bind, pod.port, inner, api) {
        nat = checked(system_tool("iptables-save").args(["-t", "nat"])).map_err(|_| "mapping")?;
    }
    if !port_maps(&nat, pod.bind, pod.port, inner, api)
        || pod
            .admin_port
            .zip(ui)
            .is_some_and(|(port, target)| !port_maps(&nat, pod.bind, port, inner, target))
    {
        return Err("mapping");
    }
    Ok((inner, outbound))
}

pub(super) fn inspect(pod: &Instance, from: Ipv4Addr) -> std::result::Result<Route, &'static str> {
    let (inner, outbound) = mapped_bridge(pod)?;
    let inbound = via(from, Some(pod.bind)).ok_or("source")?;
    if inner == from || inbound == outbound {
        return Err("mapping");
    }
    let (api, ui) = pod.listeners();
    // Log evidence is optional. A timeout with no matching log is not a confirmed drop.
    let logs = checked(system_tool("journalctl").args([
        "-k",
        "--since=-120s",
        "--no-pager",
        "-o",
        "cat",
        "-g",
        "UFW BLOCK",
        "-n",
        "200",
    ]))
    .unwrap_or_default();
    let mut denies = [false; 2];
    for (n, port) in std::iter::once(api).chain(ui).enumerate() {
        let fields = [
            format!("IN={inbound}"),
            format!("OUT={outbound}"),
            format!("SRC={from}"),
            format!("DST={inner}"),
            "PROTO=TCP".to_owned(),
            format!("DPT={port}"),
        ];
        denies[n] = logs.lines().any(|l| {
            l.contains("[UFW BLOCK]")
                && fields
                    .iter()
                    .all(|v| l.split_ascii_whitespace().any(|w| w == v))
        });
    }
    Ok(Route {
        from,
        inbound,
        outbound,
        denies,
    })
}

fn read_file() -> Result<Option<String>> {
    let path = Path::new(FILE);
    let m = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(
        m.is_file()
            && m.nlink() == 1
            && m.uid() == 0
            && m.gid() == 0
            && m.mode() & 0o022 == 0
            && m.len() <= 1024 * 1024
            && path.canonicalize()? == path,
        "unsafe UFW rules file"
    );
    for parent in path.ancestors().skip(1) {
        let m = parent.symlink_metadata()?;
        ensure!(
            m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "unsafe UFW directory"
        );
    }
    Ok(Some(fs::read_to_string(path)?))
}

// A comment by itself never authorizes removal. Regenerate the complete rule
// from the managed Pod and the address/interface fields, then compare exactly.
fn parse_owned(data: &str, pod: &Instance, src: Option<Ipv4Addr>) -> Result<Vec<String>> {
    let marker = identity(pod);
    let mut rules = Vec::new();
    for line in data
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && l.contains(&marker))
    {
        let w = line.split_ascii_whitespace().collect::<Vec<_>>();
        ensure!(w.len() > 7, "modified network rules");
        let from = w[7]
            .strip_suffix("/32")
            .context("invalid address")?
            .parse::<Ipv4Addr>()?;
        let route = Route {
            from,
            inbound: w[3].to_owned(),
            outbound: w[5].to_owned(),
            denies: [false; 2],
        };
        let rule = line.strip_prefix("-A ").context("modified network rules")?;
        ensure!(
            [false, true]
                .into_iter()
                .any(|a| route.rule(pod, a).is_ok_and(|s| s == rule)),
            "modified network rules"
        );
        if src.is_none_or(|ip| ip == from) {
            ensure!(!rules.iter().any(|r| r == rule), "duplicate network rules");
            rules.push(rule.to_owned())
        }
    }
    Ok(rules)
}

pub(super) fn owned(pod: &Instance, src: Option<Ipv4Addr>) -> Result<Vec<String>> {
    parse_owned(&read_file()?.unwrap_or_default(), pod, src)
}

fn live_check(rule: &str) -> Result<bool> {
    let result = system_tool("iptables")
        .args(["-w", "4", "-C"])
        .args(rule.split_ascii_whitespace())
        .output()?;
    match result.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("unable to inspect UFW rules"),
    }
}

pub(super) fn live(rule: &str) -> bool {
    matches!(live_check(rule), Ok(true))
}

fn format_delta(add: &[String], remove: &[String]) -> String {
    let mut data = "*filter\n".to_owned();
    for r in remove {
        data.push_str(&format!("-D {r}\n"))
    }
    for r in add {
        data.push_str(&format!("-A {r}\n"))
    }
    data.push_str("COMMIT\n");
    data
}

fn rewrite(old: &str, add: &[String], remove: &[String]) -> Result<String> {
    ensure!(
        old.matches("\nCOMMIT\n").count() == 1
            && old.matches("*filter\n").count() == 1
            && old.contains("\n:ufw-after-forward ")
            && !old.contains('\r'),
        "unsupported UFW layout"
    );
    let mut data = old.to_owned();
    for rule in remove {
        let line = format!("-A {rule}\n");
        ensure!(
            data.lines().filter(|x| *x == line.trim_end()).count() == 1,
            "managed rule changed"
        );
        data = data.replace(&format!("\n{line}"), "\n");
    }
    for rule in add {
        let line = format!("-A {rule}\n");
        if !data.lines().any(|x| x == line.trim_end()) {
            data = data.replace("\nCOMMIT\n", &format!("\n{line}COMMIT\n"));
        }
    }
    ensure!(data.len() <= 1024 * 1024, "UFW file is too large");
    Ok(data)
}

fn restore_tool(input: &str, test: bool) -> Result<()> {
    let mut cmd = system_tool("iptables-restore");
    cmd.args(["--wait", "4", "--noflush"]);
    if test {
        cmd.arg("--test");
    }
    let mut p = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let wrote = p
        .stdin
        .take()
        .context("rule input")?
        .write_all(input.as_bytes());
    let status = p.wait()?;
    wrote?;
    ensure!(status.success(), "UFW transaction failed");
    Ok(())
}

fn replace_file(before: &str, after: &str) -> Result<()> {
    if before == after {
        return Ok(());
    }
    let path = Path::new(FILE);
    let parent = path.parent().context("invalid UFW directory")?;
    let mut stage = tempfile::NamedTempFile::new_in(parent)?;
    stage.write_all(after.as_bytes())?;
    stage
        .as_file()
        .set_permissions(fs::metadata(path)?.permissions())?;
    stage.as_file().sync_all()?;
    ensure!(
        read_file()?.as_deref() == Some(before),
        "UFW changed concurrently"
    );
    stage.persist(path)?;
    File::open(parent)?.sync_all()?;
    Ok(())
}

/// Serialize the application changes, preflight the full persistent file and
/// Commit only the requested deltas to the running filter. Never restart UFW.
pub(super) fn commit(add: &[String], remove: &[String]) -> Result<usize> {
    commit_checked(add, remove, |_| Ok(()), || Ok(()))
}

fn commit_checked(
    add: &[String],
    remove: &[String],
    preflight: impl FnOnce(&str) -> Result<()>,
    verify: impl FnOnce() -> Result<()>,
) -> Result<usize> {
    if add.is_empty() && remove.is_empty() {
        return Ok(0);
    }
    ensure!(rustix::process::geteuid().is_root(), "root is required");
    let dir = File::open("/etc/ufw")?;
    dir.try_lock()
        .map_err(|_| anyhow!("firewall operation in progress"))?;
    let old = read_file()?.context("UFW unavailable")?;
    preflight(&old)?;
    let next = rewrite(&old, add, remove)?;
    let active = forwarding_ready(&checked(
        system_tool("iptables-save").args(["-t", "filter"]),
    )?);
    ensure!(active || add.is_empty(), "UFW forwarding changed");
    let mut additions = Vec::new();
    let mut removals = Vec::new();
    if active {
        for r in add {
            if !live_check(r)? {
                additions.push(r.clone())
            } else {
                ensure!(
                    old.lines().any(|l| l == format!("-A {r}")),
                    "unmanaged rule conflict"
                )
            }
        }
        for r in remove {
            if live_check(r)? {
                removals.push(r.clone())
            }
        }
    }
    let delta = format_delta(&additions, &removals);
    restore_tool(&next, true)?;
    let count = additions.len() + removals.len();
    if count > 0 {
        restore_tool(&delta, true)?;
        ensure!(
            read_file()?.as_deref() == Some(&old),
            "UFW changed concurrently"
        );
        restore_tool(&delta, false)?;
    }
    let verified = (|| -> Result<()> {
        if active {
            for r in add {
                ensure!(live_check(r)?, "UFW add check failed")
            }
            for r in remove {
                ensure!(!live_check(r)?, "UFW remove check failed")
            }
        }
        replace_file(&old, &next)?;
        ensure!(
            read_file()?.as_deref() == Some(&next),
            "UFW file check failed"
        );
        verify()
    })();
    if let Err(e) = verified {
        let undo = if count > 0 {
            restore_tool(&format_delta(&removals, &additions), false)
        } else {
            Ok(())
        };
        if next != old && read_file()?.as_deref() == Some(&next) {
            replace_file(&next, &old)?;
        }
        undo.context("firewall recovery required")?;
        return Err(e);
    }
    Ok(count)
}
