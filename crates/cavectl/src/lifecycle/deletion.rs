//! Unregister and archive a verified instance before attempting optional image cleanup.
//! The caller holds Layout::lock throughout the operation.
use super::service::{State, inspect};
use super::*;

fn same_instance(paths: &Layout, name: &Name, fingerprint: &str) -> Result<Instance> {
    let i = paths.read(name)?;
    ensure!(
        hex_digest(fingerprint) && i.fingerprint_sha256.eq_ignore_ascii_case(fingerprint),
        "selected Pod identity changed"
    );
    Ok(i)
}

// Podman normally removes the container on stop. A failed launch can
// leave a stopped orphan. Verify the pinned image, management label, state
// and full ID before considering it for removal. Do not use rm --force.
fn stopped_id(instance: &Instance) -> Result<Option<String>> {
    let name = &instance.name;
    let container = format!("caveman-{name}");
    let exists = tool("podman")
        .args(["container", "exists", &container])
        .output()?;
    if exists.status.code() == Some(1) {
        return Ok(None);
    }
    ensure!(exists.status.success(), "container state unavailable");
    let record = checked(tool("podman").args([
        "container",
        "inspect",
        "--format",
        r#"{{.Id}} {{ index .Config.Labels "io.caveman.instance" }} {{.State.Status}} {{.Image}}"#,
        &container,
    ]))?;
    let parts = record.split_ascii_whitespace().collect::<Vec<_>>();
    ensure!(
        parts.len() == 4
            && hex_digest(parts[0])
            && parts[1] == name.to_string()
            && matches!(parts[2], "exited" | "stopped" | "created" | "configured")
            && parts[3].trim_start_matches("sha256:")
                == instance.image_id.trim_start_matches("sha256:"),
        "refusing to delete a running or unrelated container"
    );
    Ok(Some(parts[0].to_owned()))
}

fn quiesce(paths: &Layout, instance: &Instance) -> Result<bool> {
    let name = &instance.name;
    let state = inspect(paths, name)?;
    match state {
        State::Active => {
            verify_container(name, false)?;
            stop(paths, instance, false)?;
            Ok(true)
        }
        State::Retrying => {
            // A crashed unit can wait in activating/auto-restart forever.
            // There must be no running container or work to drain before
            // asking the verified unit's manager to cancel the next retry.
            stopped_id(instance)?;
            ensure!(
                inspect(paths, name)? == State::Retrying,
                "Pod service is changing state"
            );
            system("stop", name)?;
            Ok(false)
        }
        State::Changing => bail!("Pod service is changing state"),
        State::Stopped | State::Failed | State::Missing => Ok(false),
    }
}

fn archive(paths: &Layout, instance: &Instance) -> Result<PathBuf> {
    let name = &instance.name;
    let root = paths.home.join(".local/share/caveman/deleted");
    private_dir(&root)?;
    let dir = paths.dir(name);
    let unit = paths.unit(name);
    let saved_unit = paths.registered_quadlet(instance)?;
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
        stopped = quiesce(paths, instance)?;
        match inspect(paths, name)? {
            State::Failed => system("reset-failed", name)?,
            State::Stopped | State::Missing => {}
            _ => bail!("Pod service is changing state"),
        }
        if let Some(id) = stopped_id(instance)? {
            checked(tool("podman").args(["container", "rm", &id]))?;
        }
        ensure!(
            matches!(
                inspect(paths, name)?,
                State::Stopped | State::Missing | State::Failed
            ),
            "Pod service is changing state"
        );
        let current = same_instance(paths, name, &instance.fingerprint_sha256)?;
        ensure!(
            paths.registered_quadlet(&current)? == saved_unit && current.image == instance.image,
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
            network::restore(paths, instance, &removed).context("firewall recovery required")?;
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
                ensure!(
                    matches!(inspect(paths, name)?, State::Stopped | State::Failed),
                    "Pod service is changing state"
                );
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
    remove_image: bool,
    as_json: bool,
) -> Result<()> {
    ensure!(name == confirm, "Pod name confirmation does not match");
    let instance = same_instance(paths, name, fingerprint)?;
    let folder = archive(paths, &instance)?;
    // The deletion has committed. Cleanup or refresh failures cannot make
    // the Pod reappear or justify rerunning a destructive command.
    let image = super::images::cleanup(paths, &instance, remove_image);
    if as_json {
        // A subsequent status query may fail independently of the deletion.
        // Return the commit receipt even if another Pod cannot be inspected.
        let remaining = paths
            .all()
            .and_then(|all| {
                all.iter()
                    .map(|i| status(paths, i))
                    .collect::<Result<Vec<_>>>()
            })
            .ok();
        let receipt = json!({
            "deleted": name,
            "archive": folder.file_name().and_then(|v| v.to_str()),
            "pods": remaining,
            "image_cleanup": image,
        });
        println!("{receipt}");
    } else {
        println!(
            "Deleted {name}. Data saved in {}. Image cleanup {image}.",
            folder.display()
        );
    }
    Ok(())
}
