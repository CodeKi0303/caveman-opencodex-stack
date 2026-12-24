use crate::{
    Action, Cli, checked,
    instance::{
        Install, Instance, Layout, Name, atomic_write, hex_digest, private, private_dir,
        refresh_proxy, validate_image, write_new,
    },
    quadlet::managed_system_unit,
    tool,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, DirBuilder},
    io::{self, BufRead, IsTerminal, Read, Write},
    net::TcpListener,
    os::unix::fs::{DirBuilderExt, FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const CODEX: &str = "/app/node_modules/.bin/codex";
const SUPERVISOR: &str = "/app/caveman-supervisor";
const DRAIN_LIMIT: Duration = Duration::from_secs(30 * 60);

mod connections;
mod deletion;
mod images;
pub(crate) mod network;
mod packages;
pub(crate) mod pod_tools;
mod service;

fn systemd_scope() -> &'static str {
    if rustix::process::geteuid().is_root() {
        "--system"
    } else {
        "--user"
    }
}

fn systemd() -> Command {
    let mut cmd = tool("systemctl");
    cmd.arg(systemd_scope());
    cmd
}

fn check_system_unit(name: &Name) -> Result<()> {
    if rustix::process::geteuid().is_root() {
        // A regular system unit or another generator can shadow a Quadlet
        // with the same name, even after an earlier successful install.
        let properties = checked(systemd().args([
            "show",
            "--property=SourcePath,FragmentPath",
            &format!("caveman-{name}.service"),
        ]))?;
        ensure!(
            managed_system_unit(&name.to_string(), &properties),
            "system service caveman-{name} does not belong to the managed Quadlet"
        );
    }
    Ok(())
}

fn system(op: &str, name: &Name) -> Result<()> {
    check_system_unit(name)?;
    checked(systemd().args([op, &format!("caveman-{name}.service")]))
        .with_context(|| format!("systemctl {} {op} caveman-{name}.service", systemd_scope()))?;
    Ok(())
}

fn reload() -> Result<()> {
    checked(systemd().arg("daemon-reload"))?;
    Ok(())
}

fn active(name: &Name) -> Result<bool> {
    check_system_unit(name)?;
    let result = systemd()
        .args(["is-active", "--quiet", &format!("caveman-{name}.service")])
        .output()?;
    Ok(result.status.success())
}

fn pod_exec(name: &Name, interactive: bool) -> Command {
    let mut cmd = tool("podman");
    cmd.arg("exec");
    if interactive {
        cmd.arg("-i");
    }
    cmd.arg(format!("caveman-{name}"));
    cmd
}

fn verify_container(name: &Name, allow_absent: bool) -> Result<()> {
    let container = format!("caveman-{name}");
    let check = tool("podman")
        .args(["container", "exists", &container])
        .status()?;
    if check.code() == Some(1) && allow_absent {
        return Ok(());
    }
    ensure!(check.success(), "no managed container {container}");
    let label = checked(tool("podman").args([
        "container",
        "inspect",
        "--format",
        "{{ index .Config.Labels \"io.caveman.instance\" }}",
        &container,
    ]))?;
    ensure!(
        label == name.to_string(),
        "refusing to manage an unrelated container"
    );
    Ok(())
}

fn ensure_unclaimed(name: &Name) -> Result<()> {
    let status = tool("podman")
        .args(["container", "exists", &format!("caveman-{name}")])
        .status()?;
    ensure!(
        status.code() == Some(1),
        "container name in use or Podman unavailable"
    );
    // systemctl show can return LSB exit status 4 for an unknown unit.
    let state = systemd()
        .args([
            "show",
            "--property=LoadState",
            "--value",
            &format!("caveman-{name}.service"),
        ])
        .output()?;
    ensure!(
        matches!(state.status.code(), Some(0 | 4)) && state.stdout.trim_ascii() == b"not-found",
        "systemd service name already in use or manager unavailable"
    );
    Ok(())
}

fn pull(image: &str) -> Result<String> {
    validate_image(image)?;
    let mut cmd = tool("podman");
    if image.starts_with("localhost/") {
        // Explicit local builds are inspected without contacting a registry.
        cmd.args(["image", "inspect", "--format", "{{.Id}}", image]);
    } else {
        cmd.args(["pull", "--quiet", "--platform=linux/amd64", image]);
    }
    let output = checked(&mut cmd)?;
    let raw = output.lines().last().context("missing image ID")?;
    let id = raw.strip_prefix("sha256:").unwrap_or(raw);
    ensure!(hex_digest(id), "invalid Podman image ID");
    let pinned = format!("sha256:{id}");
    checked(tool("podman").args([
        "run",
        "--rm",
        "--pull=never",
        "--network=none",
        "--security-opt=no-new-privileges",
        "--cap-drop=ALL",
        "--entrypoint",
        CODEX,
        &pinned,
        "--version",
    ]))
    .context("candidate Pod Codex probe failed")?;
    Ok(pinned)
}

fn mapped_listeners(image_id: &str) -> Result<bool> {
    let capability = checked(tool("podman").args([
        "image",
        "inspect",
        "--format",
        r#"{{ if .Config.Labels }}{{ index .Config.Labels "io.caveman.port-layout" }}{{ end }}"#,
        image_id,
    ]))?;
    Ok(capability == "mapped-v1")
}

fn health(paths: &Layout, i: &Instance) -> Result<Value> {
    let cert = paths.dir(&i.name).join("certs/server.crt");
    let url = format!("https://{}:{}/healthz", i.bind, i.port);
    let body = checked(
        tool("curl")
            .args([
                "--disable",
                "--silent",
                "--fail",
                "--noproxy",
                "*",
                "--max-time",
                "3",
                "--cacert",
            ])
            .arg(cert)
            .arg(url),
    )?;
    let h: Value = serde_json::from_str(&body)?;
    ensure!(
        h["ok"] == true
            && h["service"] == "caveman-lan-gateway"
            && h["active_requests"].is_u64()
            && h["maintenance"].is_boolean(),
        "invalid gateway health response"
    );
    Ok(h)
}

fn ready(paths: &Layout, i: &Instance) -> Result<()> {
    wait_until_ready(paths, i, false)
}

fn wait_until_ready(paths: &Layout, i: &Instance, maintenance: bool) -> Result<()> {
    let start = Instant::now();
    loop {
        if checked(pod_exec(&i.name, false).args([SUPERVISOR, "health"])).is_ok()
            && health(paths, i).is_ok_and(|h| h["maintenance"] == maintenance)
        {
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(90),
            "readiness timeout for {}",
            i.name
        );
        sleep(Duration::from_secs(1));
    }
}

struct Maintenance(Option<PathBuf>);
impl Maintenance {
    fn retain(mut self) {
        // An unverified service must not start accepting customer traffic.
        self.0.take();
    }
}
impl Drop for Maintenance {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn drain(paths: &Layout, i: &Instance, force: bool) -> Result<Maintenance> {
    let state = paths.dir(&i.name).join("state");
    private(&state, true)?;
    let marker = state.join("maintenance");
    write_new(&marker, b"cavectl\n")
        .context("maintenance marker already present or inaccessible")?;
    let guard = Maintenance(Some(marker));
    let start = Instant::now();
    loop {
        let h = health(paths, i)?;
        if h["maintenance"] == true && (h["active_requests"] == 0 || force) {
            if h["active_requests"] != 0 {
                eprintln!(
                    "Warning: --force interrupts {} active requests",
                    h["active_requests"]
                );
            }
            return Ok(guard);
        }
        ensure!(
            start.elapsed() < DRAIN_LIMIT,
            "active requests remain after 30 minutes, leaving the service running"
        );
        sleep(Duration::from_secs(1));
    }
}

fn stop(paths: &Layout, i: &Instance, force: bool) -> Result<()> {
    let _marker = drain(paths, i, force)?;
    system("stop", &i.name)
}

fn status(paths: &Layout, i: &Instance) -> Result<Value> {
    let mut row = serde_json::to_value(i)?;
    let state = service::inspect(paths, &i.name)?;
    let running = state == service::State::Active;
    row["service_state"] = json!(state.label());
    row["active"] = json!(running);
    row["pod_codex"] = if running && verify_container(&i.name, false).is_ok() {
        json!(checked(pod_exec(&i.name, false).args([CODEX, "--version"])).ok())
    } else {
        Value::Null
    };
    Ok(row)
}

fn report(paths: &Layout, i: &Instance, json: bool) -> Result<()> {
    let row = status(paths, i)?;
    if json {
        println!("{row}");
    } else {
        println!(
            "{}  https://{}:{}  {}  {}  Pod Codex {}{}",
            i.name,
            i.bind,
            i.port,
            row["service_state"].as_str().unwrap_or("unknown"),
            i.image,
            row["pod_codex"].as_str().unwrap_or("unavailable"),
            i.admin_port
                .map(|p| format!("  Admin https://{}:{p}", i.bind))
                .unwrap_or_default()
        );
    }
    Ok(())
}

fn install(paths: &Layout, opts: Install, json: bool) -> Result<()> {
    let (mut i, mut reservations) = paths.plan(&opts)?;
    if opts.dry_run {
        let mut plan = serde_json::to_value(&i)?;
        // Never inspect or pull an image during a dry run; only its final host ports are known.
        plan.as_object_mut().unwrap().remove("mapped_ports");
        plan["dry_run"] = json!(true);
        plan["active"] = json!(false);
        plan["unit"] = json!(paths.unit(&i.name));
        println!("{plan}");
        return Ok(());
    }
    ensure_unclaimed(&i.name)?;
    i.image_id = pull(&i.image)?;
    i.mapped_ports = mapped_listeners(&i.image_id)?;
    let dir = paths.dir(&i.name);
    let unit = paths.unit(&i.name);
    DirBuilder::new()
        .recursive(true)
        .mode(if paths.system { 0o755 } else { 0o700 })
        .create(&paths.units)?;
    let staging = tempfile::Builder::new()
        .prefix(".provision-")
        .tempdir_in(&paths.instances)?;
    fs::set_permissions(staging.path(), fs::Permissions::from_mode(0o700))?;
    i.provision(staging.path(), &opts)?;
    // No replacement of an existing unit, symlink, container or data directory.
    rustix::fs::renameat_with(
        rustix::fs::CWD,
        staging.path(),
        rustix::fs::CWD,
        &dir,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    if let Err(err) = atomic_write(&unit, paths.quadlet(&i).as_bytes(), false) {
        fs::remove_dir_all(&dir)?;
        return Err(err);
    }
    reload()?;
    reservations.handoff();
    system("start", &i.name)
        .and_then(|_| ready(paths, &i))
        .context("installation retained for diagnosis, run cavectl doctor")?;
    drop(reservations);
    report(paths, &i, json)
}

// Copy the stopped instance's mutable data. Runtime caches, OAuth scratch
// symlinks and CCR message history never enter rollback archives.
fn copy_state(source: &Path, target: &Path, rel: &Path) -> Result<()> {
    copy_tree(source, target, rel, false)
}

// Build a private working tree for the candidate. Keep the exact original
// for the automatic recovery path. CCR history is retained in the live copy
// but never placed into a long-lived backup.
fn copy_tree(source: &Path, target: &Path, rel: &Path, working: bool) -> Result<()> {
    private_dir(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let relative = rel.join(entry.file_name());
        if relative == Path::new("maintenance")
            || relative.starts_with("codex/tmp")
            || (!working
                && rel == Path::new("caveman")
                && entry.file_name().as_encoded_bytes().starts_with(b"ccr.db"))
        {
            continue;
        }
        let dest = target.join(entry.file_name());
        let kind = entry.file_type()?;
        // The daemon can leave its Unix socket behind after a clean stop.
        // It is recreated at startup. Never follow a link at this path or
        // silently skip any other special file in persistent state.
        if relative == Path::new("caveman/run/native.sock") && kind.is_socket() {
            continue;
        }
        if kind.is_dir() {
            copy_tree(&path, &dest, &relative, working)?;
        } else if kind.is_file() {
            fs::copy(&path, &dest)?;
        } else {
            bail!(
                "refusing special file in state backup: {}",
                relative.display()
            );
        }
    }
    Ok(())
}

fn backups(dir: &Path) -> Result<Vec<PathBuf>> {
    let root = dir.join("backups");
    private(&root, true)?;
    let mut backups = vec![];
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().parse::<u128>().is_ok() {
            private(&entry.path(), true)?;
            backups.push(entry.path());
        }
    }
    backups.sort();
    Ok(backups)
}

fn configure(paths: &Layout, i: &Instance) -> Result<()> {
    atomic_write(
        &paths.dir(&i.name).join("instance.json"),
        &serde_json::to_vec_pretty(i)?,
        true,
    )?;
    atomic_write(&paths.unit(&i.name), paths.quadlet(i).as_bytes(), true)?;
    reload()?;
    system("start", &i.name)?;
    wait_until_ready(paths, i, true)
}

enum Change {
    Image(String),
    Packages { check: bool },
    PreviousImage,
    FullRestore,
}

fn deployed(
    paths: &Layout,
    i: &Instance,
    json: bool,
    mode: &str,
    guard: Option<&connections::Guard>,
) -> Result<()> {
    if !json {
        return report(paths, i, false);
    }
    let mut row = status(paths, i)?;
    row["deployment"] =
        json!({"mode":mode,"providers":guard.map(|g|g.count()),"shared":guard.map(|g|g.shared())});
    println!("{row}");
    Ok(())
}

fn update(
    paths: &Layout,
    current: &Instance,
    change: Change,
    fingerprint: Option<String>,
    force: bool,
    json: bool,
) -> Result<()> {
    ensure!(
        fingerprint.is_none_or(
            |pin| hex_digest(&pin) && pin.eq_ignore_ascii_case(&current.fingerprint_sha256)
        ),
        "Pod identity changed; refresh the Pod list"
    );
    let full_restore = matches!(change, Change::FullRestore);
    let name = &current.name;
    let dir = paths.dir(name);
    let state = dir.join("state");
    private(&state, true)?;
    refresh_proxy(&dir)?;
    verify_container(name, false)?;
    ensure!(active(name)?, "start the managed instance before updating");
    health(paths, current)?;
    let saved = backups(&dir)?;
    let mut next = current.clone();
    if let Change::Image(image) = change {
        next.image = image;
        next.image_id = pull(&next.image)?;
        ensure!(
            !current.mapped_ports || mapped_listeners(&next.image_id)?,
            "selected image does not support mapped Pod ports"
        );
        if next.image_id == current.image_id && next.image == current.image {
            return deployed(paths, current, json, "unchanged", None);
        }
    } else if let Change::Packages { check } = change {
        // Resolve, build and probe while requests are still being served.
        let plan = packages::discover(&dir, current)?;
        if check {
            return plan.report(json);
        }
        if !plan.changed {
            return deployed(paths, current, json, "unchanged", None);
        }
        (next.image, next.image_id) = plan.build(&dir, current)?;
        ensure!(
            !current.mapped_ports || mapped_listeners(&next.image_id)?,
            "updated image lost mapped Pod port support"
        );
    } else {
        let last = saved.last().context("no known-good backup")?;
        next = Instance::load(&last.join("instance.json"), name)?;
        ensure!(
            next.bind == current.bind
                && next.port == current.port
                && next.admin_port == current.admin_port
                && next.auth == current.auth
                && next.fingerprint_sha256 == current.fingerprint_sha256,
            "backup does not belong to this installation"
        );
        checked(
            tool("podman")
                .args(["image", "load", "--input"])
                .arg(last.join("image.tar")),
        )?;
        checked(tool("podman").args(["image", "inspect", &next.image_id]))?;
    }
    let root = dir.join("backups");
    let pending = tempfile::Builder::new()
        .prefix(".pending-")
        .tempdir_in(&root)?;
    fs::set_permissions(pending.path(), fs::Permissions::from_mode(0o700))?;
    let snapshot = root.join(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)?
            .as_nanos()
            .to_string(),
    );
    checked(
        tool("podman")
            .args(["image", "save", "--output"])
            .arg(pending.path().join("image.tar"))
            .arg(&current.image_id),
    )?;
    write_new(
        &pending.path().join("instance.json"),
        &serde_json::to_vec_pretty(current)?,
    )?;
    // Drain once. Both the original and trial trees have a maintenance marker
    // so the public API and dashboard cannot write into an unverified image.
    let marker = drain(paths, current, force)?;
    let connections = if full_restore {
        None
    } else {
        Some(connections::Guard::capture(name)?)
    };
    system("stop", name)?;
    let old = pending.path().join("state");
    let replacement = pending.path().join("replacement");
    let prep = (|| -> Result<()> {
        copy_state(&state, &old, Path::new(""))?;
        if full_restore {
            let source = saved.last().unwrap().join("state");
            private(&source, true)?;
            copy_state(&source, &replacement, Path::new(""))?;
        } else {
            copy_tree(&state, &replacement, Path::new(""), true)?;
        }
        write_new(&replacement.join("maintenance"), b"cavectl\n")?;
        Ok(())
    })();
    if let Err(e) = prep {
        system("start", name).context("backup failed and the old service could not restart")?;
        drop(marker);
        ready(paths, current).context("backup failed and the old service could not restart")?;
        return Err(e.context("state backup failed; original service restarted"));
    }
    // Atomic exchange leaves the exact pre-upgrade tree available for recovery,
    // including files deliberately omitted from long-lived snapshots.
    let swap = |other: &Path| -> Result<()> {
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            &state,
            rustix::fs::CWD,
            other,
            rustix::fs::RenameFlags::EXCHANGE,
        )?;
        Ok(())
    };
    if let Err(error) = swap(&replacement) {
        system("start", name)
            .context("state staging failed and the old service could not restart")?;
        drop(marker);
        ready(paths, current)
            .context("state staging failed and the old service could not restart")?;
        return Err(error.context("state staging failed; original service restarted"));
    }
    // After exchange the temporary directory owns the only untouched tree.
    // Keep it even if a later operation returns an unexpected error.
    let keep = pending.keep();
    let deploy = (|| -> Result<()> {
        configure(paths, &next)?;
        if let Some(guard) = &connections {
            guard.verify(name)?;
        }
        ensure!(
            health(paths, &next)?["maintenance"] == true,
            "candidate left maintenance"
        );
        Ok(())
    })();
    if let Err(cause) = deploy {
        let recovery = (|| -> Result<()> {
            system("stop", name)?;
            swap(&replacement)?;
            configure(paths, current)?;
            if let Some(guard) = &connections {
                guard.verify(name)?;
            }
            Ok(())
        })();
        if let Err(error) = recovery {
            marker.retain();
            bail!(
                "deployment failed ({cause}), recovery failed ({error}), retained data in {}",
                keep.display()
            );
        }
        drop(marker);
        ready(paths, current).context("recovery failed the final availability check")?;
        network::after_start(paths, current);
        fs::remove_dir_all(keep)?;
        return Err(cause.context("deployment failed, previous instance restored"));
    }
    // Keep the recovery source until validation has finished. Never let a
    // cleanup error automatically discard the pending last-known-good files.
    fs::remove_dir_all(&replacement)?;
    fs::rename(keep, &snapshot)?;
    drop(marker);
    ready(paths, &next)?;
    network::after_start(paths, &next);
    for obsolete in saved.iter().rev().skip(1) {
        fs::remove_dir_all(obsolete)?;
    }
    deployed(
        paths,
        &next,
        json,
        if full_restore {
            "restored"
        } else {
            "preserved"
        },
        connections.as_ref(),
    )
}

fn doctor(paths: &Layout, json: bool) -> Result<()> {
    let mut issues = vec![];
    for (prog, args) in [
        ("podman", vec!["--version"]),
        ("systemctl", vec![systemd_scope(), "show-environment"]),
        ("openssl", vec!["version"]),
        ("curl", vec!["--version"]),
    ] {
        if checked(tool(prog).args(args)).is_err() {
            issues.push(format!("check {prog}"));
        }
    }
    if !paths.system && checked(tool("slirp4netns").arg("--version")).is_err() {
        issues.push("check slirp4netns".into());
    }
    if !paths.system
        && checked(tool("loginctl").args([
            "show-user",
            &rustix::process::geteuid().as_raw().to_string(),
            "-p",
            "Linger",
            "--value",
        ]))
        .as_deref()
        .ok()
            != Some("yes")
    {
        issues.push("enable lingering for this user to run after logout".into());
    }
    for i in paths.all()? {
        let dir = paths.dir(&i.name);
        for sub in [
            "state",
            "backups",
            "certs",
            "secrets",
            "secrets/server.key",
            "secrets/devices.json",
            "secrets/gateway-key",
            "secrets/admin-key",
            "upstream.env",
            "runtime-proxy.env",
        ] {
            if private(&dir.join(sub), !sub.contains('/') && !sub.ends_with(".env")).is_err() {
                issues.push(format!("{} check {sub} ownership and mode", i.name));
            }
        }
        let Ok(running) = active(&i.name) else {
            issues.push(format!(
                "{} check systemd service and Quadlet source",
                i.name
            ));
            continue;
        };
        if running {
            if health(paths, &i).is_err()
                || verify_container(&i.name, false).is_err()
                || checked(pod_exec(&i.name, false).args([SUPERVISOR, "health"])).is_err()
            {
                issues.push(format!("{} failed readiness checks", i.name));
            }
        } else {
            for p in [Some(i.port), i.admin_port].into_iter().flatten() {
                if TcpListener::bind((i.bind, p)).is_err() {
                    issues.push(format!("{} port {p} unavailable", i.name));
                }
            }
        }
    }
    if json {
        println!("{}", json!({"ok": issues.is_empty(), "issues":issues}));
    } else {
        for issue in &issues {
            println!("{issue}");
        }
    }
    ensure!(issues.is_empty(), "doctor found {} issue(s)", issues.len());
    if !json {
        println!("Checks passed");
    }
    Ok(())
}

pub fn run(paths: Layout, cli: Cli) -> Result<()> {
    let json = cli.json;
    let plan = matches!(&cli.action, Action::Install(opts) if opts.dry_run)
        || matches!(&cli.action, Action::Network(opts) if opts.read_only());
    let readonly = matches!(
        &cli.action,
        Action::List
            | Action::Status { .. }
            | Action::Doctor
            | Action::LoginCallback { .. }
            | Action::LoginStatus { .. }
            | Action::PodTools {
                task: pod_tools::Task::Components | pod_tools::Task::Test,
                ..
            }
    );
    paths.check_owner()?;
    let _lock = if readonly || plan {
        None
    } else if matches!(cli.action, Action::RefreshOutbound { .. }) {
        ensure!(paths.system, "network permission denied");
        // Never queue a root timer behind a user operation. The next run retries.
        private(&paths.instances, true)?;
        let lock = fs::File::open(&paths.instances)?;
        match lock.try_lock() {
            Ok(()) => Some(lock),
            Err(std::fs::TryLockError::WouldBlock) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    } else if matches!(&cli.action, Action::Install(_)) {
        Some(paths.install_lock()?)
    } else {
        Some(paths.lock()?)
    };
    match cli.action {
        Action::Install(opts) => install(&paths, opts, json),
        Action::List => {
            let all = paths.all()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string(
                        &all.iter()
                            .map(|pod| status(&paths, pod))
                            .collect::<Result<Vec<_>>>()?
                    )?
                );
            } else {
                for i in &all {
                    report(&paths, i, false)?;
                }
            }
            Ok(())
        }
        Action::Status { name } => report(&paths, &paths.read(&name)?, json),
        Action::Network(request) => network::run(&paths, request, json),
        Action::RefreshOutbound { name, fingerprint } => {
            let changed = network::refresh_outbound(&paths, &name, &fingerprint)?;
            if json {
                println!("{}", json!({"changed":changed}));
            }
            Ok(())
        }
        Action::PodTools {
            name,
            task,
            fingerprint,
        } => pod_tools::run(&paths, name, task, &fingerprint, json),
        Action::Delete {
            name,
            confirm,
            fingerprint,
            remove_image,
        } => deletion::delete(&paths, &name, &confirm, &fingerprint, remove_image, json),
        Action::Doctor => doctor(&paths, json),
        Action::Update {
            name,
            image,
            latest: _,
            check,
            force,
            fingerprint,
        } => update(
            &paths,
            &paths.read(&name)?,
            image.map_or(Change::Packages { check }, Change::Image),
            fingerprint,
            force,
            json,
        ),
        Action::Rollback {
            name,
            image_only,
            fingerprint,
        } => update(
            &paths,
            &paths.read(&name)?,
            if image_only {
                Change::PreviousImage
            } else {
                Change::FullRestore
            },
            fingerprint,
            false,
            json,
        ),
        Action::Start { ref name } | Action::Restart { ref name } | Action::Stop { ref name } => {
            let i = paths.read(name)?;
            if !matches!(cli.action, Action::Stop { .. }) {
                refresh_proxy(&paths.dir(name))?;
            }
            verify_container(name, true)?;
            let state = service::inspect(&paths, name)?;
            let running = state == service::State::Active;
            ensure!(
                !matches!(state, service::State::Changing | service::State::Retrying),
                "Pod service is changing state"
            );
            if !matches!(cli.action, Action::Start { .. }) && running {
                stop(&paths, &i, false)?;
            }
            if !matches!(cli.action, Action::Stop { .. }) {
                // A registered endpoint is part of device credentials. Never
                // move it silently when another service has taken the port.
                let _reservation = if running {
                    None
                } else {
                    use crate::ports::{Request::Number, select};
                    let mut ports = select(
                        i.bind,
                        Default::default(),
                        Number(i.port),
                        i.admin_port.map(Number),
                        false,
                    )
                    .context("registered Pod port check failed")?
                    .reservations;
                    ports.handoff();
                    Some(ports)
                };
                if state == service::State::Missing {
                    service::recover_missing(&paths, &i)?;
                }
                system("start", name)?;
                ready(&paths, &i)?;
                network::after_start(&paths, &i);
            }
            report(&paths, &i, json)
        }
        Action::Login { ref name }
        | Action::LoginCallback { ref name }
        | Action::LoginStatus { ref name } => {
            paths.read(name)?;
            check_system_unit(name)?;
            verify_container(name, false)?;
            let callback = matches!(cli.action, Action::LoginCallback { .. });
            let mut cmd = pod_exec(name, callback);
            if callback {
                let mut url = zeroize::Zeroizing::new(String::new());
                if io::stdin().is_terminal() {
                    *url = rpassword::prompt_password("Local callback URL: ")?;
                } else {
                    io::stdin().lock().take(8194).read_line(&mut url)?;
                }
                let line = url.trim_end_matches(['\r', '\n']);
                ensure!(
                    !line.is_empty() && line.len() <= 8192,
                    "invalid callback length"
                );
                let mut child = cmd
                    .args([SUPERVISOR, "callback"])
                    .stdin(Stdio::piped())
                    .spawn()?;
                let sent = child
                    .stdin
                    .take()
                    .context("missing callback pipe")?
                    .write_all(line.as_bytes());
                let exit = child.wait()?;
                sent?;
                ensure!(exit.success(), "Pod callback failed");
                return Ok(());
            } else {
                cmd.args([CODEX, "login"]);
                if matches!(cli.action, Action::LoginStatus { .. }) {
                    cmd.arg("status");
                }
                cmd.stdin(Stdio::null());
            }
            ensure!(cmd.status()?.success(), "Pod login operation failed");
            Ok(())
        }
        Action::HostCodex { .. } => unreachable!(),
    }
}
#[cfg(test)]
mod snapshot_tests {
    use super::*;
    use std::os::unix::{fs::symlink, net::UnixListener};

    #[test]
    fn skip_only_the_native_socket_and_reject_links() -> Result<()> {
        let t = tempfile::tempdir()?;
        let source = t.path().join("state");
        let run = source.join("caveman/run");
        private_dir(&run)?;
        let socket = run.join("native.sock");
        let listener = UnixListener::bind(&socket)?;
        fs::write(run.join("keep"), b"persist")?;
        let out = t.path().join("snapshot");
        fs::write(source.join("caveman/ccr.db"), b"volatile")?;
        fs::write(source.join("caveman/ccr.db-wal"), b"volatile")?;
        fs::write(source.join("maintenance"), b"maintenance")?;
        copy_state(&source, &out, Path::new(""))?;
        assert!(!out.join("caveman/ccr.db").exists() && !out.join("caveman/ccr.db-wal").exists());
        assert!(!out.join("maintenance").exists());
        let working = t.path().join("candidate");
        copy_tree(&source, &working, Path::new(""), true)?;
        assert!(
            working.join("caveman/ccr.db").is_file()
                && working.join("caveman/ccr.db-wal").is_file()
        );
        fs::write(working.join("caveman/ccr.db"), b"new")?;
        assert_eq!(fs::read(source.join("caveman/ccr.db"))?, b"volatile");
        assert!(!out.join("caveman/run/native.sock").try_exists()?);
        assert!(fs::read(out.join("caveman/run/keep"))? == b"persist");
        assert!(socket.symlink_metadata()?.file_type().is_socket());
        let _unexpected = UnixListener::bind(run.join("unexpected.sock"))?;
        assert!(copy_state(&source, &t.path().join("reject"), Path::new("")).is_err());
        fs::remove_file(run.join("unexpected.sock"))?;
        drop(listener);
        fs::remove_file(&socket)?;
        symlink(run.join("keep"), &socket)?;
        assert!(copy_state(&source, &t.path().join("reject-link"), Path::new("")).is_err());
        Ok(())
    }
}
