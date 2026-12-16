//! Egress is distinct from a PC's inbound permission. Only verified Podman
//! traffic, existing resolvers and pinned provider hosts' public IPv4s can match.
use super::*;
use std::collections::BTreeSet;
mod automatic;
pub(in crate::lifecycle::network) use automatic::Grant;

fn domains(pod: &Instance) -> &'static [&'static str] {
    // Only the server-auth Pod exchanges its own OAuth authorization.
    if pod.auth == "server" {
        &["chatgpt.com", "auth.openai.com"]
    } else {
        &["chatgpt.com"]
    }
}
const PROBE: &str = r#"
const hosts = __DOMAINS__;
const expected = "__EXPECTED__";
const strict=__STRICT__;
const env = process.env;
const proxy = env.https_proxy || env.HTTPS_PROXY || env.all_proxy || env.ALL_PROXY;
const done = (state) => { console.log(state); process.exit(0); };
if (expected) {
  const {createHash} = await import("node:crypto");
  if (!proxy || createHash("sha256").update(proxy).digest("hex") !== expected)
    done("https settings");
  // Never override an explicit bypass. Do not report a direct request as
  // proof that the proposed proxy actually works.
  const skip = (env.no_proxy || env.NO_PROXY || "").toLowerCase().split(/[\s,]+/);
  if (skip.some(s=>s==="*" || hosts.some(host=>{
    const suffix=s.replace(/^\*?\./,"").replace(/:443$/,"");
    return suffix && (host===suffix || host.endsWith("."+suffix));
  }))) done("https bypass");
}
if (!proxy) {
  const timeout = setTimeout(() => done("dns"), 4500);
  try {
    const {lookup} = await import("node:dns/promises");
    await Promise.all(hosts.map(host => lookup(host, {family:4})));
  } catch { done("dns"); }
  clearTimeout(timeout);
}
const stop = setTimeout(() => done("https timeout"), 6500);
try {
  const replies=await Promise.all(hosts.map(host => fetch("https://"+host+"/",
    {method:"HEAD",redirect:"manual",credentials:"omit",signal:AbortSignal.timeout(5500)})));
  if (replies.some(r=>r.status===407)) done("https auth");
  if (strict && replies.some(r=>r.status<200 || r.status>=400)) done("https denied");
  done("tls " + replies[0].status);
} catch (e) {
  const code=String(e?.cause?.code || e?.code || "");
  const failure=code==="CERT_HAS_EXPIRED" ? "expired" :
    code==="CERT_NOT_YET_VALID" ? "future" :
    code==="ERR_TLS_CERT_ALTNAME_INVALID" ? "hostname" :
    code==="CERT_REVOKED" ? "revoked" :
    code==="CERT_SIGNATURE_FAILURE" ? "signature" :
    /CERT|ISSUER|VERIFY|SELF_SIGNED/.test(code) ? "cert" :
    e?.name==="TimeoutError" || code==="ETIMEDOUT" ? "timeout" :
    code==="ECONNRESET" ? "reset" : code==="ECONNREFUSED" ? "refused" :
    code==="ENOTFOUND" || code==="EAI_AGAIN" ? "resolve" :
    code==="ProxyAuthenticationRequired" ? "auth" : "failed";
  done("https " + failure);
}
"#;

#[derive(Clone, Copy, PartialEq)]
enum Probe {
    Dns,
    Https(&'static str),
    Tls(u16),
    Unknown,
}
impl Probe {
    fn code(self) -> &'static str {
        match self {
            Self::Dns => "dns",
            Self::Https(_) => "https",
            Self::Tls(_) => "tls",
            Self::Unknown => "unknown",
        }
    }
}
fn probe(pod: &Instance) -> Probe {
    probe_using(pod, None, false, None)
}

// A trial affects only this one process. The controller never places a
// proxy URL (or a password) on the Podman command line.
fn probe_using(
    pod: &Instance,
    expected: Option<&str>,
    inject: bool,
    ca_path: Option<&str>,
) -> Probe {
    let digest = expected
        .map(|s| format!("{:x}", Sha256::digest(s.as_bytes())))
        .unwrap_or_default();
    let script = PROBE
        .replace("__DOMAINS__", &json!(domains(pod)).to_string())
        .replace("__EXPECTED__", &digest)
        .replace(
            "__STRICT__",
            if expected.is_some() || ca_path.is_some() {
                "true"
            } else {
                "false"
            },
        );
    let mut command = tool("podman");
    command.arg("exec");
    if let Some(path) = ca_path {
        command.args([
            "--env",
            &format!("NODE_EXTRA_CA_CERTS={path}"),
            "--env",
            &format!("SSL_CERT_FILE={path}"),
        ]);
    }
    if inject && let Some(address) = expected {
        for key in ["HTTPS_PROXY", "https_proxy"] {
            command.env(key, address).args(["--env", key]);
        }
    }
    let s = checked(command.args([
        &format!("caveman-{}", pod.name),
        "/app/node_modules/.bin/bun",
        "-e",
        &script,
    ]))
    .unwrap_or_default();
    match s.as_str() {
        "dns" => Probe::Dns,
        "https reset" => Probe::Https("reset"),
        "https timeout" => Probe::Https("timeout"),
        "https cert" => Probe::Https("cert"),
        "https expired" => Probe::Https("expired"),
        "https future" => Probe::Https("future"),
        "https hostname" => Probe::Https("hostname"),
        "https revoked" => Probe::Https("revoked"),
        "https signature" => Probe::Https("signature"),
        "https auth" => Probe::Https("auth"),
        "https denied" => Probe::Https("denied"),
        "https settings" => Probe::Https("settings"),
        "https bypass" => Probe::Https("bypass"),
        "https refused" => Probe::Https("refused"),
        "https resolve" => Probe::Https("resolve"),
        "https" | "https failed" => Probe::Https("failed"),
        _ => s
            .strip_prefix("tls ")
            .and_then(|code| code.parse().ok())
            .filter(|n| (100..=599).contains(n))
            .map(Probe::Tls)
            .unwrap_or(Probe::Unknown),
    }
}

pub(in crate::lifecycle::network) fn verify_proxy(
    p: &Instance,
    address: &str,
    trial: bool,
) -> Result<()> {
    match probe_using(p, Some(address), trial, None) {
        Probe::Tls(200..=399) => Ok(()),
        Probe::Https(reason) => bail!("proxy test {reason}"),
        _ => bail!("proxy test failed"),
    }
}

pub(in crate::lifecycle::network) fn verify_ca(
    p: &Instance,
    proxy: Option<&str>,
    file: Option<&str>,
) -> Result<()> {
    let path = file
        .map(|s| format!("/certs/{s}"))
        .unwrap_or_else(|| "/state/company-ca-bundle.pem".to_owned());
    match probe_using(p, proxy, file.is_some(), Some(&path)) {
        Probe::Tls(200..=399) => Ok(()),
        Probe::Tls(_) => bail!("CA test denied"),
        Probe::Dns => bail!("CA test dns"),
        Probe::Https(reason) => bail!("CA test {reason}"),
        Probe::Unknown => bail!("CA test failed"),
    }
}

fn global(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    a != 0
        && a < 224
        && !ip.is_private()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_documentation()
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 198 && (b == 18 || b == 19))
        && !(a == 192 && b == 0 && c == 0)
}
fn dns_addr(ip: Ipv4Addr) -> bool {
    ip.is_private() || global(ip)
}
fn mac_ok(v: &str) -> bool {
    v.len() == 17
        && v != "00:00:00:00:00:00"
        && v.split(':').count() == 6
        && v.split(':')
            .all(|b| b.len() == 2 && b.bytes().all(|x| x.is_ascii_hexdigit()))
        && u8::from_str_radix(&v[..2], 16).is_ok_and(|b| b & 1 == 0)
}
fn servers(text: &str) -> BTreeSet<Ipv4Addr> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_ascii_whitespace();
            if parts.next() != Some("nameserver") {
                return None;
            }
            parts
                .next()?
                .parse::<Ipv4Addr>()
                .ok()
                .filter(|v| dns_addr(*v))
        })
        .collect()
}
fn prefix(p: &Instance) -> String {
    format!(
        "caveman-out-v1-{:x}-",
        Sha256::digest(format!(
            "{}|{}|{}",
            p.name,
            p.bind,
            p.fingerprint_sha256.to_ascii_lowercase()
        ))
    )
}

struct Interface {
    ip: Ipv4Addr,
    mac: String,
    dev: String,
}

fn rule(
    p: &Instance,
    src: &Interface,
    dev: &str,
    addr: Ipv4Addr,
    proto: &str,
    port: u16,
) -> Result<String> {
    let usage = match (proto, port) {
        ("udp" | "tcp", 53) if dns_addr(addr) => "dns",
        ("tcp", 443) if global(addr) => "chatgpt",
        _ => bail!("invalid outbound target"),
    };
    ensure!(
        src.ip.is_private()
            && src.ip != p.bind
            && src.ip != addr
            && mac_ok(&src.mac)
            && interface(&src.dev)
            && interface(dev)
            && dev != src.dev,
        "invalid outbound route"
    );
    Ok(format!(
        "{CHAIN} -i {} -o {dev} -s {}/32 -m mac --mac-source {} -d {addr}/32 -p {proto} -m {proto} --dport {port} -m conntrack --ctstate NEW --ctdir ORIGINAL -m comment --comment {}{usage} -j ACCEPT",
        src.dev,
        src.ip,
        src.mac,
        prefix(p)
    ))
}

fn parse_rules(p: &Instance, data: &str) -> Result<Vec<String>> {
    let mark = prefix(p);
    let mut list = BTreeSet::new();
    for line in data
        .lines()
        .filter(|s| !s.trim_start().starts_with('#') && s.contains(&mark))
    {
        let s = line
            .strip_prefix("-A ")
            .context("modified outbound rules")?;
        let w = s.split_ascii_whitespace().collect::<Vec<_>>();
        let field = |k: &str| {
            w.windows(2)
                .find(|x| x[0] == k)
                .map(|x| x[1])
                .context("modified outbound rules")
        };
        let ip = |k: &str| -> Result<Ipv4Addr> {
            Ok(field(k)?
                .strip_suffix("/32")
                .context("modified outbound rules")?
                .parse()?)
        };
        let src = Interface {
            ip: ip("-s")?,
            mac: field("--mac-source")?.into(),
            dev: field("-i")?.into(),
        };
        let expected = rule(
            p,
            &src,
            field("-o")?,
            ip("-d")?,
            field("-p")?,
            field("--dport")?.parse()?,
        )?;
        ensure!(
            s == expected && list.insert(expected),
            "modified outbound rules"
        );
    }
    Ok(list.into_iter().collect())
}
pub(in crate::lifecycle::network) fn owned(p: &Instance) -> Result<Vec<String>> {
    parse_rules(p, &read_file()?.unwrap_or_default())
}

#[derive(Default)]
struct Plan {
    status: &'static str,
    src: Option<Ipv4Addr>,
    mac: String,
    bridge: String,
    dns: Vec<Ipv4Addr>,
    https: Vec<Ipv4Addr>,
    rules: Vec<String>,
    existing: Vec<String>,
    can_apply: bool,
    stale: bool,
}
impl Plan {
    fn digest(&self, pod: &Instance) -> String {
        format!(
            "{:x}",
            Sha256::digest(format!(
                "{}\n{}\n{}\n--\n{}",
                prefix(pod),
                domains(pod).join(","),
                self.existing.join("\n"),
                self.rules.join("\n")
            ))
        )
    }
}

fn endpoints(p: &Instance, bridge: &str, include_dns: bool) -> Result<Plan> {
    let name = format!("caveman-{}", p.name);
    let metadata = checked(tool("podman").args([
        "container",
        "inspect",
        "--format",
        "{{.NetworkSettings.IPAddress}} {{.NetworkSettings.MacAddress}}",
        &name,
    ]))?;
    let (ip, mac) = metadata.split_once(' ').context("mapping")?;
    let ip: Ipv4Addr = ip.parse()?;
    let dev = via(ip, None).context("mapping")?;
    ensure!(dev == bridge && mac_ok(mac) && ip.is_private(), "mapping");
    let src = Interface {
        ip,
        mac: mac.to_ascii_lowercase(),
        dev,
    };
    let mut rules = BTreeSet::new();
    let mut dns = Vec::new();
    if include_dns {
        let current = checked(tool("podman").args(["exec", &name, "cat", "/etc/resolv.conf"]))?;
        let addresses = servers(&current);
        let trusted: BTreeSet<Ipv4Addr> = ["/etc/resolv.conf", "/run/systemd/resolve/resolv.conf"]
            .into_iter()
            .filter_map(|f| fs::read_to_string(f).ok())
            .flat_map(|s| servers(&s))
            .collect();
        ensure!(
            (1..=4).contains(&addresses.len()) && addresses.is_subset(&trusted),
            "dns"
        );
        for addr in addresses {
            let out = via(addr, Some(p.bind)).context("dns")?;
            for proto in ["udp", "tcp"] {
                rules.insert(rule(p, &src, &out, addr, proto, 53)?);
            }
            dns.push(addr);
        }
    }
    // Resolve on the trusted host, never take HTTPS destinations from the
    // caller, the container, a redirect, or an unvalidated DNS result.
    let addresses = resolve_domains(p, |domain| {
        checked(system_tool("timeout").args(["7", "/usr/bin/getent", "ahostsv4", domain]))
    })
    .context("resolve")?;
    for &addr in &addresses {
        let out = via(addr, Some(p.bind)).context("mapping")?;
        rules.insert(rule(p, &src, &out, addr, "tcp", 443)?);
    }
    Ok(Plan {
        status: "ready",
        src: Some(ip),
        mac: src.mac,
        bridge: src.dev,
        dns,
        https: addresses.into_iter().collect(),
        rules: rules.into_iter().collect(),
        ..Plan::default()
    })
}

fn resolve_domains(
    p: &Instance,
    mut lookup: impl FnMut(&str) -> Result<String>,
) -> Result<BTreeSet<Ipv4Addr>> {
    let mut addresses = BTreeSet::new();
    for domain in domains(p) {
        let rows = lookup(domain)?;
        let ips = rows
            .lines()
            .filter_map(|l| l.split_ascii_whitespace().next())
            .map(|w| w.parse::<Ipv4Addr>())
            .collect::<std::result::Result<BTreeSet<_>, _>>()?;
        ensure!(
            !ips.is_empty() && ips.iter().copied().all(global),
            "resolve"
        );
        addresses.extend(ips);
        ensure!(addresses.len() <= 16, "resolve");
    }
    Ok(addresses)
}

fn resolve_plan(
    p: &Instance,
    network: Option<&Route>,
    source: bool,
    paths: &Layout,
    health: bool,
    outcome: Probe,
) -> Plan {
    let blocked = |status| Plan {
        status,
        ..Plan::default()
    };
    if !paths.system {
        return blocked("owner");
    }
    if !source {
        return blocked("source");
    }
    let old = match owned(p) {
        Ok(entries) => entries,
        Err(_) => return blocked("conflict"),
    };
    let fail = |status| Plan {
        status,
        existing: old.clone(),
        ..Plan::default()
    };
    let Some(route) = network else {
        return fail("policy");
    };
    if !health || outcome == Probe::Unknown {
        return fail("probe");
    }
    if uses_proxy(paths, p) {
        return fail("proxy");
    }
    let with_dns = outcome == Probe::Dns || old.iter().any(|s| s.contains("-dns -j ACCEPT"));
    let mut next = match endpoints(p, &route.outbound, with_dns) {
        Ok(v) => v,
        Err(e) => {
            return fail(match e.to_string().as_str() {
                "dns" => "resolver",
                "resolve" => "resolve",
                _ => "mapping",
            });
        }
    };
    next.stale = !old.is_empty() && (old != next.rules || old.iter().any(|s| !live(s)));
    next.can_apply =
        next.stale || (old.is_empty() && matches!(outcome, Probe::Dns | Probe::Https(_)));
    next.existing = old;
    next
}
fn change_set(want: &[String], old: &[String]) -> Vec<String> {
    old.iter().filter(|s| !want.contains(s)).cloned().collect()
}
fn check_source(p: &Instance, plan: &Plan) -> Result<()> {
    let (ip, dev) = mapped_bridge(p).map_err(|_| anyhow!("outbound network mapping changed"))?;
    let inspected = checked(tool("podman").args([
        "container", "inspect", "--format",
        r#"{{.Image}} {{.NetworkSettings.IPAddress}} {{.NetworkSettings.MacAddress}} {{ index .Config.Labels "io.caveman.instance" }}"#,
        &format!("caveman-{}",p.name),
    ]))?;
    let words = inspected.split_ascii_whitespace().collect::<Vec<_>>();
    ensure!(
        words.len() == 4
            && words[0].trim_start_matches("sha256:") == p.image_id.trim_start_matches("sha256:")
            && words[1] == ip.to_string()
            && plan.src == Some(ip)
            && words[2].eq_ignore_ascii_case(&plan.mac)
            && words[3] == p.name.to_string()
            && dev == plan.bridge,
        "outbound network mapping changed"
    );
    Ok(())
}

fn apply(
    p: &Instance,
    plan: &Plan,
    complete: impl FnOnce() -> Result<()>,
) -> Result<(usize, Probe)> {
    ensure!(
        plan.status == "ready" && !plan.rules.is_empty(),
        "outbound plan unavailable"
    );
    let remove = change_set(&plan.rules, &plan.existing);
    let mut after = Probe::Unknown;
    let count = commit_checked(
        &plan.rules,
        &remove,
        |original| {
            ensure!(
                parse_rules(p, original)? == plan.existing,
                "outbound plan changed"
            );
            check_source(p, plan)
        },
        || {
            after = probe(p);
            if !matches!(after, Probe::Tls(_)) {
                sleep(Duration::from_millis(500));
                after = probe(p);
            }
            ensure!(
                matches!(after, Probe::Tls(_)),
                "outbound HTTPS failed, reverted"
            );
            check_source(p, plan)?;
            ensure!(owned(p)? == plan.rules, "outbound plan changed");
            complete()
        },
    )?;
    Ok((count, after))
}

pub(in crate::lifecycle::network) fn detach(paths: &Layout, p: &Instance) -> Result<Option<Grant>> {
    automatic::disable(paths, p)
}

pub(in crate::lifecycle::network) fn reattach(
    paths: &Layout,
    p: &Instance,
    previous: &Grant,
) -> Result<()> {
    automatic::install(paths, p, previous)
}

fn uses_proxy(paths: &Layout, p: &Instance) -> bool {
    let file = paths.dir(&p.name).join("runtime-proxy.env");
    if private(&file, false).is_err() || !file.metadata().is_ok_and(|f| f.len() <= 32768) {
        return true;
    }
    let Ok(text) = fs::read_to_string(file) else {
        return true;
    };
    zeroize::Zeroizing::new(text).lines().any(|line| {
        line.split_once('=').is_some_and(|(key, value)| {
            matches!(
                key,
                "HTTP_PROXY" | "HTTPS_PROXY" | "http_proxy" | "https_proxy"
            ) && !value.trim().is_empty()
        })
    })
}

pub(in crate::lifecycle::network) fn refresh(paths: &Layout, p: &Instance) -> Result<usize> {
    ensure!(paths.system, "network permission denied");
    let Some(approval) = automatic::load(paths, p)? else {
        return Ok(0);
    };
    if !automatic::enabled(p) || !active(&p.name)? {
        return Ok(0);
    }
    ensure!(
        p.bind.is_private() && !uses_proxy(paths, p),
        "outbound scope needs review"
    );
    certificate(paths, p)?;
    verify_container(&p.name, false)?;
    let health = health(paths, p)?;
    if health["maintenance"] != false {
        return Ok(0);
    }
    let (ip, dev) = mapped_bridge(p).map_err(|_| anyhow!("outbound network mapping changed"))?;
    let mut plan = endpoints(p, &dev, approval.includes_dns())?;
    plan.existing = owned(p)?;
    ensure!(
        Some(ip) == plan.src && approval.permits(p, &plan),
        "outbound scope needs review"
    );
    if plan.rules == plan.existing && plan.rules.iter().all(|rule| live(rule)) {
        // A steady-state timer checks the mapping, resolver and destinations
        // without making a model request or issuing an HTTPS probe.
        return Ok(0);
    }
    let (changed, _) = apply(p, &plan, || automatic::update(paths, p, &approval, &plan))?;
    Ok(changed)
}

fn review(p: &Instance, plan: &Plan, mode: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!("{}\n{mode}", plan.digest(p)))
    )
}

pub(in crate::lifecycle::network) fn check(
    paths: &Layout,
    p: &Instance,
    req: &Request,
    route: Option<&Route>,
    source: bool,
    healthy: bool,
    changed: &mut usize,
) -> Result<Value> {
    use Operation::*;
    let mut outcome = if healthy { probe(p) } else { Probe::Unknown };
    let mut plan = resolve_plan(p, route, source, paths, healthy, outcome);
    let mode = |plan: &Plan| {
        if paths.system && source {
            automatic::state(paths, p, plan)
        } else {
            "off"
        }
    };
    let mut auto = mode(&plan);
    if matches!(
        req.operation,
        AllowOutbound | RevokeOutbound | EnableOutboundAuto | DisableOutboundAuto
    ) {
        ensure!(paths.system && source, "network permission denied");
        ensure!(
            req.review.as_deref() == Some(review(p, &plan, auto).as_str()),
            "outbound plan changed"
        );
        check_snapshot(paths, req)?;
        ensure!(owned(p)? == plan.existing, "outbound plan changed");
        ensure!(auto != "conflict", "outbound auto registration conflict");
        match req.operation {
            DisableOutboundAuto => {
                ensure!(automatic::disable(paths, p)?.is_some(), "no outbound timer");
            }
            RevokeOutbound => {
                ensure!(!plan.existing.is_empty(), "no managed outbound rules");
                *changed = commit_checked(
                    &[],
                    &plan.existing,
                    |old| {
                        ensure!(
                            parse_rules(p, old)? == plan.existing,
                            "outbound plan changed"
                        );
                        Ok(())
                    },
                    || automatic::disable(paths, p).map(|_| ()),
                )?;
                outcome = probe(p);
            }
            EnableOutboundAuto => {
                ensure!(
                    plan.can_apply || !plan.existing.is_empty(),
                    "outbound plan unavailable"
                );
                (*changed, outcome) = apply(p, &plan, || {
                    automatic::install(paths, p, &Grant::new(p, &plan))
                })?;
            }
            AllowOutbound => {
                ensure!(plan.can_apply && auto == "off", "outbound plan unavailable");
                (*changed, outcome) = apply(p, &plan, || Ok(()))?;
            }
            _ => unreachable!(),
        }
        plan = resolve_plan(p, route, source, paths, healthy, outcome);
        auto = mode(&plan);
    }
    let status = match outcome {
        Probe::Tls(status) => Some(status),
        _ => None,
    };
    Ok(
        json!({"state":outcome.code(),"error":match outcome {Probe::Https(reason)=>Some(reason),_=>None},"http":status,"policy":plan.status,"oauth":p.auth=="server",
        "ip":plan.src,"dns":plan.dns,"https":plan.https,"review":review(p,&plan,auto),
        "owned":plan.existing.len(),"stale":plan.stale,"can_apply":plan.can_apply,"auto":auto}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_pod() -> Instance {
        Instance {
            name: "demo".parse().unwrap(),
            bind: "192.168.20.41".parse().unwrap(),
            port: 18787,
            admin_port: None,
            mapped_ports: false,
            image: "localhost/demo:v2".into(),
            image_id: "1".repeat(64),
            auth: "forward".into(),
            fingerprint_sha256: "f".repeat(64),
        }
    }
    #[test]
    fn grant_keeps_pod_and_dns_scope_but_allows_public_and_lease_rotation() {
        let original = test_pod();
        let mut plan = Plan {
            rules: vec!["old".into()],
            dns: vec!["192.168.1.1".parse().unwrap()],
            ..Plan::default()
        };
        let grant = Grant::new(&original, &plan);
        // Missing/deleted entries cannot be silently recreated.
        assert!(!grant.permits(&original, &plan));
        plan.existing = plan.rules;
        plan.rules = vec!["new".into()];
        assert!(grant.permits(&original, &plan));
        let mut changed = original.clone();
        changed.image_id = format!("sha256:{}", "5".repeat(64));
        assert!(grant.permits(&changed, &plan));
        for i in 0..6 {
            let mut other = original.clone();
            match i {
                0 => other.name = "other".parse().unwrap(),
                1 => other.fingerprint_sha256 = "d".repeat(64),
                2 => other.bind = "192.168.20.43".parse().unwrap(),
                3 => other.auth = "server".into(),
                4 => other.port += 1,
                _ => other.admin_port = Some(11228),
            }
            assert!(!grant.permits(&other, &plan));
        }
        plan.dns[0] = "192.168.1.2".parse().unwrap();
        assert!(!grant.permits(&original, &plan));
        plan.dns[0] = "192.168.1.1".parse().unwrap();
        plan.existing[0] = "external edit".into();
        assert!(!grant.permits(&original, &plan));
        assert_ne!(
            review(&original, &plan, "off"),
            review(&original, &plan, "on")
        );
    }
    #[test]
    fn oauth_egress_is_server_only_and_reviewed_as_one_bounded_set() {
        let mut p = test_pod();
        assert_eq!(domains(&p), ["chatgpt.com"]);
        let prior = Plan::default().digest(&p);
        p.auth = "server".into();
        assert_ne!(prior, Plan::default().digest(&p));
        assert_eq!(domains(&p), ["chatgpt.com", "auth.openai.com"]);
        let lookup = |extra: &str| {
            resolve_domains(&p, |host| {
                Ok(if host == "chatgpt.com" {
                    "1.1.1.1 STREAM chatgpt.com\n1.1.1.1 DGRAM".to_owned()
                } else {
                    extra.to_owned()
                })
            })
        };
        assert_eq!(lookup("1.1.1.1").unwrap().len(), 1);
        assert_eq!(lookup("8.8.8.8").unwrap().len(), 2);
        for invalid in ["", "127.0.0.1", "8.8.8.8\n10.11.12.13", "not-an-ip"] {
            assert!(lookup(invalid).is_err());
        }
        let too_many: String = (1..=16).map(|n| format!("8.8.8.{n}\n")).collect();
        assert!(lookup(&too_many).is_err());
    }
    #[test]
    fn deny_unsafe_egress_and_ambiguous_rules() {
        let p = test_pod();
        let src = Interface {
            ip: "10.88.0.21".parse().unwrap(),
            mac: "02:10:20:ab:45:67".into(),
            dev: "podman0".into(),
        };
        for dest in [
            "0.1.1.1",
            "10.1.2.3",
            "127.0.0.1",
            "169.254.169.254",
            "100.64.1.1",
            "192.0.2.1",
            "224.0.0.1",
            "255.255.255.255",
        ] {
            assert!(rule(&p, &src, "eth0", dest.parse().unwrap(), "tcp", 443).is_err());
        }
        for bad in [
            "ff:ff:ff:ff:ff:ff",
            "00:00:00:00:00:00",
            "02:aa:bb:cc:dd",
            "é:00:01:02:03:04",
            "02:aa:bb:cc:dd:ge",
        ] {
            assert!(!mac_ok(bad))
        }
        let dest = "1.1.1.1".parse().unwrap();
        assert!(rule(&p, &src, "podman0", dest, "tcp", 443).is_err());
        assert!(rule(&p, &src, "x+", dest, "udp", 53).is_err());
        assert!(rule(&p, &src, "eth0", dest, "udp", 443).is_err());
        let r = rule(&p, &src, "eth0", dest, "tcp", 443).unwrap();
        let doc = format!("-A {r}\n");
        assert_eq!(parse_rules(&p, &doc).unwrap(), vec![r.clone()]);
        assert!(parse_rules(&p, &doc.replace("/32", "/0")).is_err());
        assert!(parse_rules(&p, &doc.replace("NEW", "NEW,RELATED")).is_err());
        assert!(parse_rules(&p, &doc.repeat(2)).is_err());
        assert!(parse_owned(&doc, &p, None).unwrap().is_empty());
        let mut other = p.clone();
        other.name = "other".parse().unwrap();
        assert!(parse_rules(&other, &doc).unwrap().is_empty());
        let mut plan = Plan {
            rules: vec![r],
            ..Default::default()
        };
        let review = plan.digest(&p);
        plan.rules[0] = plan.rules[0].replace("10.88.0.21", "10.88.0.22");
        assert_ne!(review, plan.digest(&p));
    }
}
