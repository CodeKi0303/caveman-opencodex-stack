//! Optional system timer. Its approval belongs to the installation, not to
//! container state, an SSH client, a desktop profile, or a rollback archive.
use super::*;
use serde::{Deserialize, Serialize};

const TOOL: &str = "/root/.local/bin/cavectl";
const UNITS: &str = "/etc/systemd/system";
const ERROR: &str = "outbound auto registration conflict";

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(in crate::lifecycle::network) struct Grant {
    version: u8,
    identity: String,
    hosts: Vec<String>,
    dns: Vec<Ipv4Addr>,
    rules: String,
}

fn subject(p: &Instance) -> String {
    format!(
        "{:x}",
        Sha256::digest(format!(
            "{}|{}|{}|{}",
            prefix(p),
            p.port,
            p.admin_port.unwrap_or(0),
            p.auth
        ))
    )
}
fn rule_digest(rules: &[String]) -> String {
    format!("{:x}", Sha256::digest(rules.join("\n")))
}
fn record(paths: &Layout, p: &Instance) -> PathBuf {
    paths.dir(&p.name).join("outbound-auto.json")
}
impl Grant {
    pub(super) fn new(p: &Instance, plan: &Plan) -> Self {
        Self {
            version: 1,
            identity: subject(p),
            hosts: domains(p).iter().map(|s| (*s).into()).collect(),
            dns: plan.dns.clone(),
            rules: rule_digest(&plan.rules),
        }
    }
    pub(super) fn permits(&self, p: &Instance, plan: &Plan) -> bool {
        self.version == 1
            && self.identity == subject(p)
            && self.hosts == domains(p)
            && self.dns == plan.dns
            && !plan.existing.is_empty()
            && self.rules == rule_digest(&plan.existing)
    }
    pub(super) fn includes_dns(&self) -> bool {
        !self.dns.is_empty()
    }
}
fn trusted_file(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let m = path.symlink_metadata()?;
    ensure!(
        m.is_file()
            && m.nlink() == 1
            && m.uid() == 0
            && m.mode() & 0o022 == 0
            && m.len() <= limit
            && path.canonicalize()? == path,
        "{ERROR}"
    );
    Ok(fs::read(path)?)
}
fn absent(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}
fn check_installed(paths: &Layout) -> Result<()> {
    ensure!(
        paths.system && paths.home == Path::new("/root"),
        "network permission denied"
    );
    for dir in [
        "/root",
        "/root/.local",
        "/root/.local/bin",
        "/root/.local/share",
        "/root/.local/share/caveman",
        "/root/.local/share/caveman/installer",
        "/etc",
        "/etc/systemd",
        UNITS,
    ] {
        let m = Path::new(dir).symlink_metadata()?;
        // Match the existing installer: an owner-only /root protects the
        // root:root 0775 bin directory found on some existing installations.
        let protected_bin = dir == "/root/.local/bin"
            && m.gid() == 0
            && m.mode() & 0o7777 == 0o775
            && paths.home.symlink_metadata()?.mode() & 0o7777 == 0o700;
        ensure!(
            m.is_dir() && m.uid() == 0 && (m.mode() & 0o022 == 0 || protected_bin),
            "unsafe outbound service directory"
        );
    }
    let executable = trusted_file(Path::new(TOOL), 32 * 1024 * 1024)?;
    let receipt = trusted_file(
        &paths
            .home
            .join(".local/share/caveman/installer/cavectl.sha256"),
        80,
    )?;
    ensure!(
        String::from_utf8(receipt)?.trim() == format!("{:x}", Sha256::digest(executable)),
        "unverified outbound tool"
    );
    ensure!(
        checked(tool(TOOL).arg("--version"))? == concat!("cavectl ", env!("CARGO_PKG_VERSION")),
        "update the installed outbound tool"
    );
    Ok(())
}

struct Units {
    service: String,
    timer: String,
    service_body: String,
    timer_body: String,
}
impl Units {
    fn new(p: &Instance) -> Self {
        let name = &p.name;
        let pin = &p.fingerprint_sha256;
        let stem = format!("caveman-egress-{name}-{}", &subject(p)[..16]);
        let service = format!("{stem}.service");
        let timer = format!("{stem}.timer");
        let service_body = format!(
            "[Unit]
Description=Caveman approved egress for {name}
After=network-online.target ufw.service
ConditionPathExists=/root/.local/share/caveman/instances/{name}/outbound-auto.json

[Service]
Type=oneshot
User=root
Environment=HOME=/root
UMask=0077
NoNewPrivileges=yes
TimeoutStartSec=180s
ExecStart={TOOL} refresh-outbound {name} --fingerprint {pin}
"
        );
        let timer_body = format!(
            "[Unit]
Description=Refresh Caveman egress for {name}

[Timer]
OnActiveSec=15s
OnUnitInactiveSec=5min
AccuracySec=10s
Unit={service}

[Install]
WantedBy=timers.target
"
        );
        Self {
            service,
            timer,
            service_body,
            timer_body,
        }
    }
    fn files(&self) -> [(PathBuf, &str); 2] {
        [
            (Path::new(UNITS).join(&self.service), &self.service_body),
            (Path::new(UNITS).join(&self.timer), &self.timer_body),
        ]
    }
    fn exact(&self) -> Result<()> {
        for (path, body) in self.files() {
            ensure!(trusted_file(&path, 4096)? == body.as_bytes(), "{ERROR}");
            let properties = checked(systemd().args([
                "show",
                "--property=LoadState,FragmentPath,DropInPaths",
                path.file_name().unwrap().to_str().unwrap(),
            ]))?;
            let frag = format!("FragmentPath={}", path.display());
            ensure!(
                properties.lines().any(|s| s == "LoadState=loaded")
                    && properties.lines().any(|s| s == frag)
                    && properties
                        .lines()
                        .all(|s| !s.starts_with("DropInPaths=") || s == "DropInPaths="),
                "{ERROR}"
            );
        }
        Ok(())
    }
    fn unused(&self) -> Result<()> {
        for unit in [&self.timer, &self.service] {
            let query = systemd()
                .args(["show", "--property=LoadState", "--value", unit])
                .output()?;
            ensure!(
                matches!(query.status.code(), Some(0 | 4))
                    && query.stdout.trim_ascii() == b"not-found",
                "{ERROR}"
            );
        }
        Ok(())
    }
    fn running(&self) -> bool {
        ["is-enabled", "is-active"].iter().all(|op| {
            systemd()
                .args([*op, "--quiet", &self.timer])
                .output()
                .is_ok_and(|s| s.status.success())
        })
    }
    fn start(&self) -> Result<()> {
        checked(systemd().args(["enable", "--now", &self.timer]))?;
        ensure!(self.running(), "outbound timer inactive");
        Ok(())
    }
    fn stop(&self) -> Result<()> {
        checked(systemd().args(["disable", "--now", &self.timer]))?;
        Ok(())
    }
}

pub(super) fn load(paths: &Layout, p: &Instance) -> Result<Option<Grant>> {
    let grant = record(paths, p);
    let units = Units::new(p);
    if absent(&grant)? {
        for (path, _) in units.files() {
            ensure!(absent(&path)?, "{ERROR}");
        }
        return Ok(None);
    }
    private(&grant, false)?;
    let approval: Grant = serde_json::from_slice(&trusted_file(&grant, 4096)?).context(ERROR)?;
    ensure!(
        approval.version == 1 && approval.identity == subject(p) && hex_digest(&approval.rules),
        "{ERROR}"
    );
    units.exact()?;
    Ok(Some(approval))
}

pub(super) fn state(paths: &Layout, p: &Instance, plan: &Plan) -> &'static str {
    match load(paths, p) {
        Ok(None) => "off",
        Ok(Some(g)) if plan.status != "ready" || !g.permits(p, plan) => "review",
        Ok(Some(_)) if !Units::new(p).running() => "paused",
        Ok(Some(_)) => "on",
        Err(_) => "conflict",
    }
}

pub(super) fn install(paths: &Layout, p: &Instance, g: &Grant) -> Result<()> {
    check_installed(paths).context("outbound auto tool unavailable")?;
    let units = Units::new(p);
    let file = record(paths, p);
    let value = serde_json::to_vec(g)?;
    if let Some(prior) = load(paths, p)? {
        if units.running() {
            return atomic_write(&file, &value, true);
        }
        // An unsuccessful resume must not replace the previous approved scope.
        atomic_write(&file, &value, true)?;
        if let Err(error) = units.start() {
            atomic_write(&file, &serde_json::to_vec(&prior)?, true)?;
            units.stop().context("outbound timer recovery required")?;
            return Err(error.context("outbound timer activation failed"));
        }
        return Ok(());
    }
    units.unused()?;
    let mut created = vec![];
    let mut attempted = false;
    let setup = (|| -> Result<()> {
        for (path, body) in units.files() {
            atomic_write(&path, body.as_bytes(), false)?;
            created.push((path, body.as_bytes().to_vec()));
        }
        reload()?;
        units.exact()?;
        atomic_write(&file, &value, false)?;
        created.push((file.clone(), value));
        attempted = true;
        units.start()
    })();
    if let Err(reason) = setup {
        // Disarm the approval before trying to stop the timer. If systemd is
        // unavailable, a leftover timer has no authority to change UFW.
        for (path, bytes) in created.into_iter().rev() {
            ensure!(trusted_file(&path, 4096)? == bytes, "{ERROR}");
            fs::remove_file(&path)?;
            if attempted && path == file {
                units.stop().context("outbound timer recovery required")?;
            }
        }
        reload()?;
        return Err(reason.context("outbound timer activation failed"));
    }
    Ok(())
}

pub(super) fn disable(paths: &Layout, p: &Instance) -> Result<Option<Grant>> {
    let Some(grant) = load(paths, p)? else {
        return Ok(None);
    };
    let units = Units::new(p);
    let file = record(paths, p);
    let was_running = units.running();
    let mut removed = Vec::new();
    let action = (|| -> Result<()> {
        units.stop()?;
        for (path, body) in units.files() {
            ensure!(trusted_file(&path, 4096)? == body.as_bytes(), "{ERROR}");
            fs::remove_file(&path)?;
            removed.push((path, body));
        }
        reload()?;
        fs::remove_file(file)?;
        Ok(())
    })();
    if let Err(e) = action {
        for (path, body) in removed {
            atomic_write(&path, body.as_bytes(), false)?;
        }
        reload()?;
        if was_running {
            units.start().context("outbound timer recovery required")?;
        }
        return Err(e.context("outbound timer deactivation failed"));
    }
    Ok(Some(grant))
}

// An automatic run may replace the last managed set only. It can never
// authorize a new resolver, domain, installation or a manually removed set.
pub(super) fn update(paths: &Layout, p: &Instance, before: &Grant, plan: &Plan) -> Result<()> {
    ensure!(
        load(paths, p)?.as_ref() == Some(before)
            && Units::new(p).running()
            && before.permits(p, plan),
        "{ERROR}"
    );
    atomic_write(
        &record(paths, p),
        &serde_json::to_vec(&Grant::new(p, plan))?,
        true,
    )
}
pub(super) fn enabled(p: &Instance) -> bool {
    Units::new(p).running()
}
