//! Delete one registered instance without erasing its state or touching shared images.
//! The caller holds Layout::lock throughout the operation.
use super::*;

fn same_instance(paths: &Layout, name: &Name, fingerprint: &str) -> Result<Instance> {
    let i = paths.read(name)?;
    ensure!(
        hex_digest(fingerprint) && i.fingerprint_sha256.eq_ignore_ascii_case(fingerprint),
        "selected Pod identity changed"
    );
    Ok(i)
}

fn service_state(paths: &Layout, name: &Name) -> Result<String> {
    let unit = format!("caveman-{name}.service");
    let raw = checked(systemd().args([
        "show",
        "--property=SourcePath,FragmentPath,LoadState,ActiveState",
        &unit,
    ]))?;
    let property = |key: &str| raw.lines().find_map(|line| line.strip_prefix(key));
    let runtime = if paths.system {
        PathBuf::from("/run")
    } else {
        PathBuf::from(format!("/run/user/{}", rustix::process::geteuid().as_raw()))
    };
    let expected_fragment = runtime.join("systemd/generator").join(&unit);
    ensure!(
        property("SourcePath=") == paths.unit(name).to_str()
            && property("FragmentPath=") == expected_fragment.to_str()
            && property("LoadState=") == Some("loaded"),
        "refusing to delete an unrelated systemd unit"
    );
    match property("ActiveState=") {
        Some(state @ ("active" | "inactive" | "failed")) => Ok(state.to_owned()),
        _ => bail!("Pod service is changing state"),
    }
}

fn stopped_container(name: &Name) -> Result<()> {
    // Quadlet normally removes its own container at stop. Only a stopped orphan
    // with the matching management label may be removed, and only by exact ID.
    let container = format!("caveman-{name}");
    let exists = tool("podman")
        .args(["container", "exists", &container])
        .output()?;
    if exists.status.code() == Some(1) {
        return Ok(());
    }
    ensure!(exists.status.success(), "container state unavailable");
    let record = checked(tool("podman").args([
        "container",
        "inspect",
        "--format",
        r#"{{.Id}} {{ index .Config.Labels "io.caveman.instance" }} {{.State.Status}}"#,
        &container,
    ]))?;
    let parts = record.split_ascii_whitespace().collect::<Vec<_>>();
    ensure!(
        parts.len() == 3
            && hex_digest(parts[0])
            && parts[1] == name.to_string()
            && matches!(parts[2], "exited" | "stopped" | "created" | "configured"),
        "refusing to delete a running or unrelated container"
    );
    checked(tool("podman").args(["container", "rm", parts[0]]))?;
    Ok(())
}

fn archive(paths: &Layout, instance: &Instance) -> Result<PathBuf> {
    let name = &instance.name;
    let root = paths.home.join(".local/share/caveman/deleted");
    private_dir(&root)?;
    let dir = paths.dir(name);
    let unit = paths.unit(name);
    let saved_unit = paths.quadlet(instance);
    let prefix = format!(
        "{name}-{}-",
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs()
    );
    let slot = tempfile::Builder::new()
        .prefix(&prefix)
        .rand_bytes(10)
        .tempdir_in(&root)?;
    fs::set_permissions(slot.path(), fs::Permissions::from_mode(0o700))?;
    private(slot.path(), true)?;
    // The unit and data may be on different filesystems. Save the validated
    // unit first, then disarm automatic cleanup before moving any Pod data.
    write_new(&slot.path().join("quadlet.backup"), saved_unit.as_bytes())?;
    let destination = slot.keep();
    let mut detached = false;
    let mut stopped = false;
    let result = (|| -> Result<()> {
        let state = service_state(paths, name)?;
        verify_container(name, state != "active")?;
        if state == "active" {
            stop(paths, instance, false)?;
            stopped = true;
        }
        let state = service_state(paths, name)?;
        ensure!(state != "active", "Pod service is changing state");
        if state == "failed" {
            system("reset-failed", name)?;
        }
        stopped_container(name)?;
        let current = same_instance(paths, name, &instance.fingerprint_sha256)?;
        ensure!(
            paths.quadlet(&current) == saved_unit,
            "selected Pod identity changed"
        );
        fs::remove_file(&unit)?;
        detached = true;
        reload()?;
        ensure_unclaimed(name)?;
        // Commit last. A failure before this rename leaves the entire instance
        // (including logins, device records and backups) at the original path.
        let removed = network::detach(paths, instance)?;
        if let Err(error) = rustix::fs::renameat_with(
            rustix::fs::CWD,
            &dir,
            rustix::fs::CWD,
            destination.join("instance"),
            rustix::fs::RenameFlags::NOREPLACE,
        ) {
            network::restore(&removed).context("firewall recovery required")?;
            return Err(error.into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        if detached {
            atomic_write(&unit, saved_unit.as_bytes(), false)
                .and_then(|_| reload())
                .context("Pod registration recovery required")?;
        }
        if stopped {
            let restart = || -> Result<()> {
                same_instance(paths, name, &instance.fingerprint_sha256)?;
                service_state(paths, name)?;
                verify_container(name, true)?;
                system("start", name)
            };
            restart().context("Pod registration restored but restart failed")?;
        }
        // Only our own saved copy can exist here. Never recursively remove data.
        if fs::remove_file(destination.join("quadlet.backup")).is_ok() {
            let _ = fs::remove_dir(&destination);
        }
        return Err(error);
    }
    Ok(destination)
}

pub(super) fn delete(
    paths: &Layout,
    name: &Name,
    confirm: &Name,
    fingerprint: &str,
    as_json: bool,
) -> Result<()> {
    ensure!(name == confirm, "Pod name confirmation does not match");
    let instance = same_instance(paths, name, fingerprint)?;
    let folder = archive(paths, &instance)?;
    if as_json {
        // A subsequent status query may fail independently of the deletion.
        // Return the commit receipt even if another Pod cannot be inspected.
        let remaining = paths
            .all()
            .and_then(|all| all.iter().map(status).collect::<Result<Vec<_>>>())
            .ok();
        let receipt = json!({
            "deleted": name,
            "archive": folder.file_name().and_then(|v| v.to_str()),
            "pods": remaining,
        });
        println!("{receipt}");
    } else {
        println!("Deleted {name}. Data saved in {}", folder.display());
    }
    Ok(())
}
