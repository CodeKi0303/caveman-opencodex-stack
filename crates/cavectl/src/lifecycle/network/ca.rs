//! Manage only a Hub-created public CA file in the selected Pod's read-only
//! certificate mount. Neither the host trust store nor server.crt is writable here.
use super::*;
use caveman_pod_proxy::ca::{Bundle, MAX_FILE, State};
use std::os::unix::fs::MetadataExt;
use zeroize::Zeroizing;

const PREFIX: &str = "hub-ca-v1-";
const CONFLICT: &str = "CA settings changed";
const MAX_STORE: usize = 4 * 1024 * 1024;

fn managed_name(p: &Instance, bundle: &Bundle) -> String {
    let mut digest = Sha256::new();
    digest.update(format!(
        "{}:{}:{}:",
        rustix::process::geteuid().as_raw(),
        p.name,
        p.fingerprint_sha256
    ));
    digest.update(bundle.pem());
    format!("{PREFIX}{:x}.crt", digest.finalize())
}

fn regular(path: &Path, limit: usize) -> Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32)
        .open(path)?;
    let m = f.metadata()?;
    ensure!(
        m.is_file()
            && m.uid() == rustix::process::geteuid().as_raw()
            && m.nlink() == 1
            && m.mode() & 0o022 == 0
            && m.len() <= limit as u64,
        "{CONFLICT}"
    );
    let mut data = Vec::new();
    f.take(limit as u64 + 1).read_to_end(&mut data)?;
    ensure!(data.len() <= limit, "{CONFLICT}");
    Ok(data)
}

fn current(dir: &Path, p: &Instance) -> Result<Option<Bundle>> {
    private(dir, true)?;
    let mut result = None;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if !entry
            .file_name()
            .as_encoded_bytes()
            .starts_with(PREFIX.as_bytes())
        {
            continue;
        }
        ensure!(result.is_none(), "{CONFLICT}");
        private(&entry.path(), false)?;
        let contents = regular(&entry.path(), MAX_FILE)?;
        let bundle = Bundle::stored(&contents).map_err(|_| anyhow!(CONFLICT))?;
        ensure!(
            entry.file_name().to_str() == Some(&managed_name(p, &bundle)),
            "{CONFLICT}"
        );
        result = Some(bundle);
    }
    Ok(result)
}

pub(super) fn status(paths: &Layout, p: &Instance) -> Result<State> {
    let dir = paths.dir(&p.name);
    let installed = current(&dir.join("certs"), p)?;
    let mut hash = Sha256::new();
    hash.update(b"pod-ca-review-v1\0");
    hash.update(rustix::process::geteuid().as_raw().to_be_bytes());
    hash.update(serde_json::to_vec(p)?);
    for name in ["upstream.env", "runtime-proxy.env"] {
        let path = dir.join(name);
        private(&path, false)?;
        hash.update(Sha256::digest(
            Zeroizing::new(regular(&path, 32768)?).as_slice(),
        ));
    }
    let pins = installed.as_ref().map(Bundle::pins).unwrap_or_default();
    for pin in &pins {
        hash.update(pin)
    }
    Ok(State {
        review: hash.finalize().into(),
        pins,
    })
}

pub(super) struct Update<'a> {
    dir: PathBuf,
    old: Option<Bundle>,
    new: Option<&'a Bundle>,
    state: State,
    created: bool,
    removed: bool,
}

impl<'a> Update<'a> {
    pub(super) fn prepare(
        paths: &Layout,
        p: &Instance,
        r: &Request,
        new: Option<&'a Bundle>,
        proxy: Option<&str>,
    ) -> Result<Self> {
        let dir = paths.dir(&p.name).join("certs");
        let state = status(paths, p).context(CONFLICT)?;
        let key = if let Some(bundle) = new {
            ensure!(state.pins != bundle.pins(), "CA already applied");
            state.approval(proxy, bundle)
        } else {
            ensure!(proxy.is_none() && !state.pins.is_empty(), "{CONFLICT}");
            state.review
        };
        let hex = key.iter().fold(String::with_capacity(64), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        ensure!(r.review.as_deref() == Some(&hex), "{CONFLICT}");
        let old = current(&dir, p)?;
        ensure!(
            state.pins == old.as_ref().map(Bundle::pins).unwrap_or_default(),
            "{CONFLICT}"
        );
        Ok(Self {
            dir,
            old,
            new,
            state,
            created: false,
            removed: false,
        })
    }

    // Use a temporary, unrecognized extension. The supervisor only imports
    // .crt and .pem files. This override exists for a single anonymous probe.
    pub(super) fn trial(&self, paths: &Layout, p: &Instance, proxy: Option<&str>) -> Result<()> {
        let Some(bundle) = self.new else {
            return Ok(());
        };
        let mut pem = live_bundle(paths, p)?;
        if let Some(old) = &self.old {
            let index = pem.find(old.pem()).context(CONFLICT)?;
            pem.replace_range(index..index + old.pem().len(), "");
        }
        ensure!(!pem.contains(bundle.pem()), "CA already trusted");
        let mut file = tempfile::Builder::new()
            .prefix(".ca-check-")
            .suffix(".tmp")
            .tempfile_in(&self.dir)?;
        file.write_all(pem.as_bytes())?;
        file.write_all(b"\n")?;
        file.write_all(bundle.pem().as_bytes())?;
        file.flush()?;
        let name = file
            .path()
            .file_name()
            .and_then(|s| s.to_str())
            .context(CONFLICT)?;
        firewall::outbound::verify_ca(p, proxy, Some(name))
    }

    pub(super) fn check_unchanged(&self, paths: &Layout, p: &Instance) -> Result<()> {
        ensure!(status(paths, p)? == self.state, "{CONFLICT}");
        Ok(())
    }
    pub(super) fn apply(&mut self, p: &Instance) -> Result<()> {
        if let Some(bundle) = self.new {
            atomic_write(
                &self.dir.join(managed_name(p, bundle)),
                bundle.pem().as_bytes(),
                false,
            )?;
            self.created = true;
        }
        if let Some(old) = &self.old {
            remove_exact(&self.dir, p, old)?;
            self.removed = true;
        }
        Ok(())
    }
    pub(super) fn verify(&self, paths: &Layout, p: &Instance, proxy: Option<&str>) -> Result<()> {
        let loaded = live_bundle(paths, p)?;
        if let Some(new) = self.new {
            ensure!(loaded.contains(new.pem()), "CA activation failed");
            firewall::outbound::verify_ca(p, proxy, None)?;
        }
        let managed = current(&self.dir, p)?;
        ensure!(
            managed.as_ref().map(Bundle::pins) == self.new.map(Bundle::pins),
            "CA activation failed"
        );
        Ok(())
    }
    pub(super) fn restore(&self, p: &Instance) -> Result<()> {
        let saved = if let Some(old) = self.old.as_ref().filter(|_| self.removed) {
            atomic_write(
                &self.dir.join(managed_name(p, old)),
                old.pem().as_bytes(),
                false,
            )
        } else {
            Ok(())
        };
        let cleared = if let Some(new) = self.new.filter(|_| self.created) {
            remove_exact(&self.dir, p, new)
        } else {
            Ok(())
        };
        saved.and(cleared)
    }
}

fn live_bundle(paths: &Layout, p: &Instance) -> Result<Zeroizing<String>> {
    let dir = paths.dir(&p.name).join("state");
    private(&dir, true)?;
    let data =
        regular(&dir.join("company-ca-bundle.pem"), MAX_STORE).context("CA store unavailable")?;
    let content = Zeroizing::new(
        String::from_utf8(data)
            .ok()
            .context("CA store unavailable")?,
    );
    ensure!(
        content.contains("-----BEGIN CERTIFICATE-----") && !content.contains("PRIVATE KEY"),
        "CA store unavailable"
    );
    Ok(content)
}

fn remove_exact(dir: &Path, p: &Instance, bundle: &Bundle) -> Result<()> {
    private(dir, true)?;
    let path = dir.join(managed_name(p, bundle));
    private(&path, false)?;
    ensure!(
        regular(&path, MAX_FILE)? == bundle.pem().as_bytes(),
        "{CONFLICT}"
    );
    fs::remove_file(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    fn instance() -> Instance {
        Instance {
            name: "lab".parse().unwrap(),
            bind: "192.168.100.11".parse().unwrap(),
            port: 18787,
            admin_port: None,
            mapped_ports: true,
            image: "localhost/demo:v1".to_owned(),
            image_id: format!("sha256:{}", "e".repeat(64)),
            auth: "server".into(),
            fingerprint_sha256: "c".repeat(64),
        }
    }
    fn certificate() -> Bundle {
        let r = tool("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=Ephemeral Hub CA",
                "-addext",
                "basicConstraints=critical,CA:TRUE",
                "-keyout",
                "/dev/null",
            ])
            .output()
            .unwrap();
        assert!(r.status.success());
        Bundle::parse(&r.stdout).unwrap()
    }
    fn req(p: &Instance, rev: [u8; 32], operation: Operation) -> Request {
        let hex = rev.iter().map(|v| format!("{v:02x}")).collect();
        Request {
            name: p.name.clone(),
            fingerprint: p.fingerprint_sha256.clone(),
            bind: p.bind,
            port: p.port,
            admin_port: 0,
            client: "192.168.100.100".parse().unwrap(),
            operation,
            review: Some(hex),
            proxy_input: true,
        }
    }

    #[test]
    fn isolated_ca_changes_are_bound_to_the_pod_and_reversible() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Layout {
            home: tmp.path().to_owned(),
            instances: tmp.path().join("i"),
            units: tmp.path().join("u"),
            system: false,
        };
        let p = instance();
        let d = paths.dir(&p.name);
        let dir = d.join("certs");
        private_dir(&dir).unwrap();
        let gateway = dir.join("server.crt");
        write_new(&gateway, b"gateway").unwrap();
        write_new(&d.join("runtime-proxy.env"), b"NO_PROXY=localhost\n").unwrap();
        write_new(&d.join("upstream.env"), b"# user\n").unwrap();
        let manual = dir.join("upstream-0.crt");
        write_new(&manual, b"user file").unwrap();
        let before = status(&paths, &p).unwrap();
        assert!(before.pins.is_empty());
        let first = certificate();
        let second = certificate();
        let approval = req(&p, before.approval(None, &first), Operation::ApplyCa);
        assert!(Update::prepare(&paths, &p, &approval, Some(&second), None).is_err());
        assert!(
            Update::prepare(
                &paths,
                &p,
                &approval,
                Some(&first),
                Some("http://different")
            )
            .is_err()
        );
        let mut add = Update::prepare(&paths, &p, &approval, Some(&first), None).unwrap();
        add.apply(&p).unwrap();
        let installed = status(&paths, &p).unwrap();
        assert_eq!(installed.pins, first.pins());
        assert_ne!(installed.review, before.review);
        let mut replace = Update::prepare(
            &paths,
            &p,
            &req(&p, installed.approval(None, &second), Operation::ApplyCa),
            Some(&second),
            None,
        )
        .unwrap();
        replace.apply(&p).unwrap();
        assert_eq!(status(&paths, &p).unwrap().pins, second.pins());
        replace.restore(&p).unwrap();
        assert_eq!(status(&paths, &p).unwrap(), installed);
        let mut remove = Update::prepare(
            &paths,
            &p,
            &req(&p, installed.review, Operation::RemoveCa),
            None,
            None,
        )
        .unwrap();
        remove.apply(&p).unwrap();
        assert_eq!(status(&paths, &p).unwrap(), before);
        remove.restore(&p).unwrap();
        assert_eq!(status(&paths, &p).unwrap(), installed);
        let mut changed = p.clone();
        changed.fingerprint_sha256 = "d".repeat(64);
        assert!(status(&paths, &changed).is_err());
        let file = dir.join(managed_name(&p, &first));
        fs::write(&file, b"user edit").unwrap();
        assert!(remove_exact(&dir, &p, &first).is_err());
        assert!(status(&paths, &p).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"user edit");
        fs::remove_file(&file).unwrap();
        symlink(&gateway, &file).unwrap();
        assert!(status(&paths, &p).is_err());
        assert!(remove_exact(&dir, &p, &first).is_err());
        assert_eq!(fs::read(gateway).unwrap(), b"gateway");
        assert_eq!(fs::read(manual).unwrap(), b"user file");
    }
}
