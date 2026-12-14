//! Validate the service that belongs to a registered Quadlet. An absent
//! generated unit is a legitimate state after a failed first installation.
use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum State {
    Active,
    Stopped,
    Failed,
    Missing,
    Retrying,
    Changing,
}
impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Active => "running",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Missing => "missing",
            Self::Retrying => "retrying",
            Self::Changing => "changing",
        }
    }
}

pub(super) fn inspect(paths: &Layout, name: &Name) -> Result<State> {
    let unit = format!("caveman-{name}.service");
    let out = systemd()
        .args([
            "show",
            "--property=SourcePath,FragmentPath,LoadState,ActiveState,SubState",
            &unit,
        ])
        .output()?;
    let runtime = if paths.system {
        PathBuf::from("/run")
    } else {
        PathBuf::from(format!("/run/user/{}", rustix::process::geteuid().as_raw()))
    };
    parse(
        out.status.code(),
        std::str::from_utf8(&out.stdout)?,
        &paths.unit(name),
        &runtime.join("systemd/generator").join(&unit),
    )
}

fn parse(code: Option<i32>, raw: &str, source: &Path, fragment: &Path) -> Result<State> {
    let property = |key: &str| -> Result<&str> {
        let mut values = raw.lines().filter_map(|line| line.strip_prefix(key));
        let value = values.next().unwrap_or("");
        ensure!(
            values.next().is_none(),
            "ambiguous systemd service properties"
        );
        Ok(value)
    };
    let load = property("LoadState=")?;
    let active = property("ActiveState=")?;
    let sub = property("SubState=")?;
    let path = property("SourcePath=")?;
    let generated = property("FragmentPath=")?;
    ensure!(
        matches!(code, Some(0 | 4)) && !load.is_empty() && !active.is_empty(),
        "systemd service query unavailable"
    );
    if load == "not-found"
        && active == "inactive"
        && matches!(sub, "" | "dead")
        && path.is_empty()
        && generated.is_empty()
    {
        return Ok(State::Missing);
    }
    ensure!(
        code == Some(0)
            && load == "loaded"
            && Some(path) == source.to_str()
            && Some(generated) == fragment.to_str(),
        "refusing to manage an unrelated systemd unit"
    );
    Ok(match (active, sub) {
        ("active", _) => State::Active,
        ("inactive", _) => State::Stopped,
        ("failed", _) => State::Failed,
        ("activating", "auto-restart" | "auto-restart-queued") => State::Retrying,
        _ => State::Changing,
    })
}

// Only an explicit Start can repair the previously validated, exact legacy
// file. Never rewrite a running or shadowed unit as a side effect of list.
pub(super) fn recover_missing(paths: &Layout, pod: &Instance) -> Result<()> {
    let name = &pod.name;
    let unit = paths.unit(name);
    let saved = paths.registered_quadlet(pod)?;
    let current = paths.quadlet(pod);
    ensure!(
        inspect(paths, name)? == State::Missing,
        "Pod service is changing state"
    );
    ensure_unclaimed(name)?;
    if saved != current {
        atomic_write(&unit, current.as_bytes(), true)?;
    }
    let result = (|| -> Result<()> {
        reload()?;
        ensure!(
            matches!(inspect(paths, name)?, State::Stopped | State::Failed),
            "Quadlet was not generated"
        );
        Ok(())
    })();
    if let Err(e) = result {
        if saved != current {
            ensure!(
                paths.registered_quadlet(pod)? == current,
                "Pod registration recovery required"
            );
            atomic_write(&unit, saved.as_bytes(), true)
                .and_then(|_| reload())
                .context("Pod registration recovery required")?;
        }
        return Err(e.context("Quadlet generation failed"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_unit_requires_explicit_evidence() {
        let classify =
            |code, raw: &str| parse(Some(code), raw, Path::new("/own"), Path::new("/gen"));
        let missing = "LoadState=not-found\nActiveState=inactive\nSubState=dead\n";
        for code in [0, 4] {
            assert_eq!(classify(code, missing).unwrap(), State::Missing);
        }
        assert!(classify(1, missing).is_err() && classify(4, "").is_err());
        for extra in [
            "SourcePath=/other",
            "FragmentPath=/gen",
            "ActiveState=inactive",
            "LoadState=loaded",
        ] {
            assert!(classify(4, &format!("{missing}{extra}")).is_err());
        }
        let prefix = "SourcePath=/own\nFragmentPath=/gen\nLoadState=loaded\nActiveState=activating\nSubState=";
        for sub in ["auto-restart", "auto-restart-queued"] {
            assert_eq!(
                classify(0, &format!("{prefix}{sub}")).unwrap(),
                State::Retrying
            );
        }
        assert_eq!(
            classify(0, &format!("{prefix}start-pre")).unwrap(),
            State::Changing
        );
        assert!(classify(0, &prefix.replace("/gen", "/other")).is_err());
    }
}
