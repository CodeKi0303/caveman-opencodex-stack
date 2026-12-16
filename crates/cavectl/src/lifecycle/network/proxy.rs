//! Change a personal Pod's outbound proxy without installing a new service,
//! changing host routing, or exposing another account's configuration.
use super::*;
use caveman_pod_proxy::{Mode, Plan, config, endpoint};
use std::os::unix::fs::MetadataExt;
use zeroize::Zeroizing;

pub(super) struct Input {
    hint: Zeroizing<String>,
    pub(super) manual: Option<String>,
    ca: Option<caveman_pod_proxy::ca::Bundle>,
}

fn decode(buf: &[u8], operation: Operation) -> Result<Input> {
    let mut fields = buf.split(|c| *c == 0);
    let (Some(host), Some(typed), Some(attachment), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        bail!("invalid proxy input");
    };
    let ca = if operation == Operation::ApplyCa {
        use caveman_pod_proxy::ca::{Bundle, Invalid};
        Some(Bundle::from_wire(attachment).map_err(|e| {
            anyhow!(match e {
                Invalid::Expired => "CA expired",
                Invalid::Future => "CA not yet valid",
                _ => "invalid CA attachment",
            })
        })?)
    } else {
        ensure!(attachment.is_empty(), "unexpected CA attachment");
        None
    };
    let manual = !typed.is_empty();
    ensure!(
        host.len() <= 1024
            && typed.len() <= 512
            && (operation == Operation::ApplyCa || manual == (operation == Operation::SetProxy)),
        "invalid proxy input"
    );
    let hint = Zeroizing::new(std::str::from_utf8(host).unwrap_or(" ").to_owned());
    let manual = if manual {
        let text = std::str::from_utf8(typed)
            .ok()
            .context("invalid proxy input")?;
        let canonical = endpoint(text).map_err(|_| anyhow!("invalid proxy input"))?;
        ensure!(canonical == text, "invalid proxy input");
        Some(canonical)
    } else {
        None
    };
    Ok(Input { hint, manual, ca })
}

impl Input {
    pub(super) fn read(req: &Request, system: bool) -> Result<Self> {
        if !req.proxy_input {
            return Ok(Self {
                hint: Zeroizing::default(),
                manual: None,
                ca: None,
            });
        }
        ensure!(
            matches!(req.operation, Operation::ApplyCa | Operation::RemoveCa)
                || !system
                    && matches!(
                        req.operation,
                        Operation::Check
                            | Operation::UseProxy
                            | Operation::SetProxy
                            | Operation::UndoProxy
                    ),
            "proxy permission denied"
        );
        let mut buf = Zeroizing::new(Vec::new());
        let limit = if req.operation == Operation::ApplyCa {
            1538 + caveman_pod_proxy::ca::MAX_WIRE
        } else {
            1538
        };
        io::stdin().take(limit as u64 + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() <= limit, "invalid proxy input");
        decode(&buf, req.operation)
    }
}

// Bind the review to the selected installation and user. Keep the marker
// stable across image updates and port changes.
fn subject(p: &Instance) -> String {
    format!(
        "{}:{}:{}",
        rustix::process::geteuid().as_raw(),
        p.name,
        p.fingerprint_sha256.to_ascii_lowercase()
    )
}
fn read(path: &Path, limit: u64) -> Result<Zeroizing<String>> {
    private(path, false)?;
    let m = path.symlink_metadata()?;
    ensure!(
        m.nlink() == 1 && m.len() <= limit,
        "proxy configuration conflict"
    );
    Ok(Zeroizing::new(fs::read_to_string(path)?))
}

struct Snapshot {
    source: Zeroizing<String>,
    runtime: Zeroizing<String>,
    plan: Plan,
}

impl Snapshot {
    fn load(paths: &Layout, p: &Instance, input: &Input) -> Result<Self> {
        let dir = paths.dir(&p.name);
        let source = read(&dir.join("upstream.env"), config::LIMIT as u64)?;
        let runtime = read(&dir.join("runtime-proxy.env"), 32768)?;
        ensure!(
            runtime == crate::instance::render_proxy(&source)?,
            "proxy configuration conflict"
        );
        let mut plan = config::inspect(&subject(p), &source, &input.hint);
        // An image or authentication change can change what the trial must
        // verify. A saved marker stays valid, but a pending approval expires.
        let mut scope = Sha256::new();
        scope.update(plan.review);
        scope.update(p.image_id.as_bytes());
        scope.update(p.auth.as_bytes());
        plan.review = scope.finalize().into();
        Ok(Self {
            source,
            runtime,
            plan,
        })
    }
}

pub(super) fn describe(paths: &Layout, p: &Instance, input: &Input) -> Plan {
    Snapshot::load(paths, p, input)
        .map(|s| s.plan)
        .unwrap_or(Plan {
            mode: Mode::Conflict,
            address: None,
            review: [0; 32],
        })
}

fn replace(path: &Path, before: &str, after: &str) -> Result<()> {
    ensure!(*read(path, 32768)? == before, "proxy configuration changed");
    atomic_write(path, after.as_bytes(), true)
}
fn restore(path: &Path, written: &str, old: &str) -> Result<()> {
    if *read(path, 32768)? != old {
        replace(path, written, old)?;
    }
    Ok(())
}

fn restart(paths: &Layout, p: &Instance) -> Result<()> {
    system("restart", &p.name)?;
    wait_until_ready(paths, p, true)?;
    verify_container(&p.name, false)?;
    Ok(())
}

pub(super) fn apply(paths: &Layout, p: &Instance, r: &Request, input: &Input) -> Result<()> {
    let editing_ca = matches!(r.operation, Operation::ApplyCa | Operation::RemoveCa);
    ensure!(
        (editing_ca && input.manual.is_none())
            || (!paths.system && !rustix::process::geteuid().is_root()),
        "proxy permission denied"
    );
    let old = Snapshot::load(paths, p, input).context("proxy configuration conflict")?;
    let plan = &old.plan;
    ensure!(
        editing_ca && input.manual.is_none() || !matches!(plan.mode, Mode::Conflict | Mode::Custom),
        "proxy configuration conflict"
    );
    let key = plan
        .review
        .iter()
        .fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
    ensure!(
        editing_ca || r.review.as_deref() == Some(&key),
        "proxy plan changed"
    );
    let id = subject(p);
    let endpoint = match r.operation {
        Operation::UseProxy if plan.can_set() => {
            Some(plan.address.as_deref().context("proxy plan changed")?)
        }
        Operation::SetProxy if plan.can_set() => {
            Some(input.manual.as_deref().context("invalid proxy input")?)
        }
        Operation::UndoProxy if plan.can_undo() => None,
        Operation::ApplyCa if plan.can_set() || input.manual.is_none() => input.manual.as_deref(),
        Operation::RemoveCa => None,
        _ => bail!("proxy configuration conflict"),
    };
    let source = Zeroizing::new(match endpoint {
        Some(addr) => {
            config::install(&id, &old.source, addr).context("proxy configuration conflict")?
        }
        None if editing_ca => old.source.to_string(),
        None => config::previous(&id, &old.source)
            .context("proxy configuration conflict")?
            .to_owned(),
    });
    let runtime = crate::instance::render_proxy(&source)?;
    let mut ca = if editing_ca {
        Some(ca::Update::prepare(
            paths,
            p,
            r,
            input.ca.as_ref(),
            endpoint,
        )?)
    } else {
        None
    };
    let update_proxy = !editing_ca || endpoint.is_some();
    if let Some(edit) = &ca {
        edit.trial(paths, p, endpoint)?;
    } else if let Some(addr) = endpoint {
        firewall::outbound::verify_proxy(p, addr, true)?;
    }
    let marker = drain(paths, p, false)?;
    let current = check_snapshot(paths, r)?;
    ensure!(
        current.auth == p.auth && current.image_id == p.image_id,
        "proxy plan changed"
    );
    certificate(paths, &current)?;
    let dir = paths.dir(&p.name);
    let live = dir.join("runtime-proxy.env");
    let conf = dir.join("upstream.env");
    let mut restarted = false;
    let change = (|| -> Result<()> {
        if let Some(edit) = &mut ca {
            edit.check_unchanged(paths, p)?;
            edit.apply(p)?;
        }
        if update_proxy {
            replace(&conf, &old.source, &source)?;
            replace(&live, &old.runtime, &runtime)?;
        }
        restarted = true;
        restart(paths, p)?;
        if let Some(edit) = &ca {
            edit.verify(paths, p, endpoint)?;
        } else if let Some(addr) = endpoint {
            firewall::outbound::verify_proxy(p, addr, false)?;
        }
        Ok(())
    })();
    if let Err(cause) = change {
        let recovery = (|| -> Result<()> {
            let restore_ca = ca.as_ref().map(|edit| edit.restore(p)).transpose();
            if update_proxy {
                let saved = restore(&conf, &source, &old.source);
                let generated = restore(&live, &runtime, &old.runtime);
                saved?;
                generated?;
            }
            restore_ca?;
            if restarted {
                restart(paths, p)?
            }
            Ok(())
        })();
        let recovery_note = if editing_ca {
            "CA recovery required"
        } else {
            "proxy recovery required"
        };
        recovery.context(recovery_note)?;
        drop(marker);
        ready(paths, p).context(recovery_note)?;
        return Err(cause.context(if editing_ca {
            "CA restored"
        } else {
            "proxy restored"
        }));
    }
    drop(marker);
    ready(paths, p).context("proxy startup check failed")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_input_and_manual_validation() {
        let p = decode(b"http://office:80\0http://other:80\0", Operation::SetProxy).unwrap();
        assert_eq!(p.manual.as_deref(), Some("http://other:80"));
        for bad in [
            b"".as_slice(),
            b"\0\0",
            b"\0http://a:b@test\0",
            b"\0http://local\nx\0",
            b"\0http://127.0.0.1:80\0",
            b"hint\0http://server\0extra",
        ] {
            assert!(decode(bad, Operation::SetProxy).is_err());
        }
        assert!(decode(b"hint\0http://server\0", Operation::Check).is_err());
        assert!(decode(b"\0\0", Operation::Check).is_ok());
    }
    #[test]
    fn rollback_respects_an_intervening_edit() {
        let d = tempfile::tempdir().unwrap();
        let conf = d.path().join("upstream.env");
        write_new(&conf, b"old").unwrap();
        replace(&conf, "old", "new").unwrap();
        restore(&conf, "new", "old").unwrap();
        assert_eq!(fs::read(&conf).unwrap(), b"old");
        replace(&conf, "old", "edited").unwrap();
        assert!(restore(&conf, "new", "old").is_err());
        assert_eq!(fs::read(&conf).unwrap(), b"edited");
    }
}
