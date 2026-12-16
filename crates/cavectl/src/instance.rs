use crate::{checked, ports, tool};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fmt::{self, Display},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    net::Ipv4Addr,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    str::FromStr,
};

const DEFAULT_IMAGE: &str = "ghcr.io/codeki0303/caveman-opencodex-stack:stable";
use crate::quadlet::{Quadlet, SYSTEM_UNITS};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Name(String);

impl TryFrom<String> for Name {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        value.parse()
    }
}

impl FromStr for Name {
    type Err = &'static str;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        if s.len() <= 31
            && s.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            && !s.ends_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            Ok(Self(s.into()))
        } else {
            Err(
                "use 1-31 lowercase letters, digits or hyphens, starting with a letter and ending with a letter or digit",
            )
        }
    }
}

impl Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Args)]
pub struct Install {
    pub name: Name,
    /// Private LAN IPv4 address or loopback. Wildcard bindings are prohibited.
    #[arg(long)]
    pub bind: Ipv4Addr,
    /// Defaults to the first available port from 18787.
    #[arg(long)]
    pub port: Option<ports::Request>,
    /// Authenticated OpenCodex UI. Omit to disable, or use auto or a number.
    #[arg(long)]
    pub admin_port: Option<ports::Request>,
    /// If a requested number is busy, use a free port instead. Only at installation.
    #[arg(long)]
    pub allow_port_fallback: bool,
    #[arg(long, default_value = DEFAULT_IMAGE)]
    pub image: String,
    #[arg(long, default_value = "server", value_parser = ["server", "forward"])]
    pub auth: String,
    /// PEM certificate with an IP subjectAltName. Omit both files to generate.
    #[arg(long, requires = "key")]
    pub cert: Option<PathBuf>,
    #[arg(long, requires = "cert")]
    pub key: Option<PathBuf>,
    /// Private plain KEY=VALUE file with HTTP_PROXY, HTTPS_PROXY or NO_PROXY.
    #[arg(long)]
    pub proxy_file: Option<PathBuf>,
    /// One additional trusted upstream CA certificate per PEM file. Repeatable.
    #[arg(long)]
    pub ca_cert: Vec<PathBuf>,
    /// Validate the plan and probe ports without provisioning or pulling.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Instance {
    pub name: Name,
    pub bind: Ipv4Addr,
    pub port: u16,
    pub admin_port: Option<u16>,
    /// Absent in older installations. Their Quadlet and firewall must stay byte-compatible.
    #[serde(default)]
    pub mapped_ports: bool,
    pub image: String,
    pub image_id: String,
    pub auth: String,
    pub fingerprint_sha256: String,
}

pub struct Layout {
    pub home: PathBuf,
    pub instances: PathBuf,
    pub units: PathBuf,
    pub system: bool,
}

// A system Quadlet and its bind mounts must not traverse a symlink or a
// directory controlled by another account. Missing suffixes are created by
// the installer under the last verified ancestor.
fn trusted_root_path(path: &Path) -> Result<()> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        let m = match current.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        };
        ensure!(
            m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0,
            "system mode requires a trusted root-owned directory: {}",
            current.display()
        );
    }
    Ok(())
}

pub fn private_dir(path: &Path) -> Result<()> {
    DirBuilder::new().mode(0o700).recursive(true).create(path)?;
    private(path, true)
}

pub fn private(path: &Path, dir: bool) -> Result<()> {
    let m = path.symlink_metadata()?;
    ensure!(
        m.uid() == rustix::process::geteuid().as_raw()
            && if dir { m.is_dir() } else { m.is_file() }
            && m.mode() & 0o077 == 0,
        "{} must be user-owned, private and not a symlink",
        path.display()
    );
    Ok(())
}

pub fn write_new(path: &Path, contents: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(contents)?;
    f.sync_all()?;
    Ok(())
}

pub fn atomic_write(path: &Path, data: &[u8], replace: bool) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    if replace {
        tmp.persist(path)?;
    } else {
        tmp.persist_noclobber(path)?;
    }
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}

impl Layout {
    pub fn new(home: PathBuf) -> Result<Self> {
        // Quadlet expands whitespace, %, $, : and quotes inside Volume= lines.
        ensure!(
            home.is_absolute()
                && home
                    .as_os_str()
                    .as_encoded_bytes()
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || b"_./-".contains(b))
                && !home
                    .components()
                    .any(|c| c == std::path::Component::ParentDir),
            "unsupported HOME for Quadlet"
        );
        Ok(Self::paths(home, rustix::process::geteuid().is_root()))
    }

    fn paths(home: PathBuf, system: bool) -> Self {
        Self {
            instances: home.join(".local/share/caveman/instances"),
            units: if system {
                PathBuf::from(SYSTEM_UNITS)
            } else {
                home.join(".config/containers/systemd")
            },
            home,
            system,
        }
    }

    pub fn check_owner(&self) -> Result<()> {
        if self.system {
            ensure!(
                rustix::process::getuid().is_root() && self.home.as_os_str() == "/root",
                "system mode requires root with HOME=/root"
            );
            ensure!(self.home.is_dir(), "root home directory is missing");
            trusted_root_path(&self.instances)?;
            trusted_root_path(&self.units)?;
        }
        Ok(())
    }

    pub fn dir(&self, name: &Name) -> PathBuf {
        self.instances.join(&name.0)
    }

    pub fn unit(&self, name: &Name) -> PathBuf {
        self.units.join(format!("caveman-{name}.container"))
    }

    pub fn lock(&self) -> Result<File> {
        private_dir(&self.instances)?;
        let lock = File::open(&self.instances)?;
        lock.try_lock()
            .context("another cavectl operation is in progress")?;
        Ok(lock)
    }

    pub fn install_lock(&self) -> Result<File> {
        use std::{
            fs::TryLockError,
            time::{Duration, Instant},
        };
        private_dir(&self.instances)?;
        let lock = File::open(&self.instances)?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => return Ok(lock),
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(120) => {
                    std::thread::sleep(Duration::from_millis(150));
                }
                Err(e) => return Err(e).context("another cavectl operation is in progress"),
            }
        }
    }

    pub fn read(&self, name: &Name) -> Result<Instance> {
        let dir = self.dir(name);
        private(&dir, true)?;
        if self.system {
            for mount in ["state", "certs", "secrets"] {
                private(&dir.join(mount), true)?;
            }
        }
        let inst = Instance::load(&dir.join("instance.json"), name)?;
        self.registered_quadlet(&inst)?;
        Ok(inst)
    }

    pub fn registered_quadlet(&self, inst: &Instance) -> Result<String> {
        let unit = self.unit(&inst.name);
        private(&unit, false)?;
        let data = fs::read_to_string(&unit)?;
        let expected = self.quadlet(inst);
        // alpha.3 and earlier used a key not recognized by Quadlet 4.9.
        // Keep strict whole-file verification for both generated formats.
        ensure!(
            data == expected
                || data
                    == expected.replacen(
                        "\nPodmanArgs=--http-proxy=false\n",
                        "\nHttpProxy=false\n",
                        1
                    ),
            "Quadlet differs from the managed configuration"
        );
        Ok(data)
    }

    pub fn all(&self) -> Result<Vec<Instance>> {
        let mut all = vec![];
        if self.instances.try_exists()? {
            private(&self.instances, true)?;
            for entry in fs::read_dir(&self.instances)? {
                let name = entry?.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let id = name.parse().map_err(anyhow::Error::msg)?;
                all.push(
                    self.read(&id)
                        .with_context(|| format!("check instance {id}"))?,
                );
            }
        }
        all.sort_by(|a, b| a.name.0.cmp(&b.name.0));
        Ok(all)
    }

    pub fn quadlet(&self, i: &Instance) -> String {
        Quadlet {
            system: self.system,
            name: &i.name.0,
            path: &self.dir(&i.name).to_string_lossy(),
            image: &i.image_id,
            ip: i.bind,
            port: i.port,
            admin_port: i.admin_port,
            mapped_ports: i.mapped_ports,
            auth: &i.auth,
        }
        .render()
    }

    pub fn plan(&self, opts: &Install) -> Result<(Instance, ports::Reservations)> {
        ensure!(
            opts.bind.is_private() || opts.bind.is_loopback(),
            "bind must be a private LAN or loopback IPv4 address"
        );
        validate_image(&opts.image)?;
        let _ = proxy_input(opts)?;
        for ca in &opts.ca_cert {
            public_ca(ca)?;
        }
        ensure!(
            self.dir(&opts.name).symlink_metadata().is_err()
                && self.unit(&opts.name).symlink_metadata().is_err(),
            "instance directory or unit already exists"
        );
        let current = self.all()?;
        ensure!(current.len() < 5, "maximum of five instances per user");
        let used = current
            .iter()
            .flat_map(|i| [Some(i.port), i.admin_port])
            .flatten()
            .collect();
        let plan = ports::select(
            opts.bind,
            used,
            opts.port.unwrap_or(ports::Request::Auto),
            opts.admin_port,
            opts.allow_port_fallback,
        )?;
        Ok((
            Instance {
                name: opts.name.clone(),
                bind: opts.bind,
                port: plan.gateway,
                admin_port: plan.admin,
                mapped_ports: false,
                image: opts.image.clone(),
                image_id: String::new(),
                auth: opts.auth.clone(),
                fingerprint_sha256: String::new(),
            },
            plan.reservations,
        ))
    }
}

pub fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_image(image: &str) -> Result<()> {
    let (registry, repo) = image
        .split_once('/')
        .context("use a fully qualified registry/image:tag or digest")?;
    ensure!(
        image.len() <= 255
            && registry.starts_with(|c: char| c.is_ascii_alphanumeric())
            && (registry.contains('.') || registry.contains(':') || registry == "localhost")
            && image
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-:/@".contains(&b))
            && !image.contains("//")
            && !image.contains("..")
            && ![
                "dir:",
                "docker:",
                "oci:",
                "docker-archive:",
                "oci-archive:",
                "containers-storage:",
                "docker-daemon:"
            ]
            .iter()
            .any(|p| image.starts_with(p))
            && repo.starts_with(|c: char| c.is_ascii_alphanumeric())
            && if let Some((_, digest)) = repo.split_once('@') {
                digest.strip_prefix("sha256:").is_some_and(hex_digest)
            } else {
                repo.rsplit('/').next().is_some_and(|s| {
                    s.split_once(':')
                        .is_some_and(|(n, t)| !n.is_empty() && !t.is_empty())
                })
            },
        "invalid image reference, specify an explicit tag or sha256 digest"
    );
    Ok(())
}

impl Instance {
    pub fn listeners(&self) -> (u16, Option<u16>) {
        crate::quadlet::listeners(self.mapped_ports, self.port, self.admin_port)
    }

    pub fn load(file: &Path, name: &Name) -> Result<Self> {
        private(file, false)?;
        let i: Self = serde_json::from_slice(&fs::read(file)?)?;
        ensure!(
            &i.name == name
                && (i.bind.is_private() || i.bind.is_loopback())
                && i.port >= 1024
                && i.admin_port.is_none_or(|p| p >= 1024 && p != i.port)
                && matches!(i.auth.as_str(), "server" | "forward")
                && hex_digest(&i.fingerprint_sha256)
                && i.image_id.strip_prefix("sha256:").is_some_and(hex_digest),
            "invalid instance metadata"
        );
        validate_image(&i.image)?;
        Ok(i)
    }

    pub fn provision(&mut self, dir: &Path, opts: &Install) -> Result<()> {
        for sub in ["certs", "secrets", "state", "backups"] {
            private_dir(&dir.join(sub))?;
        }
        let proxy = proxy_input(opts)?;
        write_new(&dir.join("upstream.env"), proxy.as_bytes())?;
        refresh_proxy(dir)?;
        for (index, ca) in opts.ca_cert.iter().enumerate() {
            write_new(
                &dir.join(format!("certs/upstream-{index}.crt")),
                public_ca(ca)?.as_bytes(),
            )?;
        }
        for key in ["gateway-key", "admin-key"] {
            let mut bytes = [0u8; 32];
            File::open("/dev/urandom")?.read_exact(&mut bytes)?;
            let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            write_new(&dir.join("secrets").join(key), token.as_bytes())?;
        }
        write_new(&dir.join("secrets/devices.json"), br#"{"devices":[]}"#)?;
        let cert = dir.join("certs/server.crt");
        let key = dir.join("secrets/server.key");
        if let (Some(crt), Some(private_key)) = (&opts.cert, &opts.key) {
            let pem = fs::read_to_string(crt)?;
            ensure!(
                !pem.contains("PRIVATE KEY"),
                "server certificate must not contain a key"
            );
            write_new(&cert, pem.as_bytes())?;
            write_new(&key, &fs::read(private_key)?)?;
        } else {
            checked(
                tool("openssl")
                    .args([
                        "req",
                        "-new",
                        "-x509",
                        "-newkey",
                        "rsa:3072",
                        "-nodes",
                        "-days",
                        "365",
                        "-subj",
                        &format!("/CN={}", self.bind),
                        "-addext",
                        &format!("subjectAltName=IP:{}", self.bind),
                        "-addext",
                        "basicConstraints=critical,CA:FALSE",
                        "-addext",
                        "extendedKeyUsage=serverAuth",
                        "-keyout",
                    ])
                    .arg(&key)
                    .arg("-out")
                    .arg(&cert),
            )?;
        }
        // A rootless SSH session can inherit a group-writable umask. Avoid
        // creating a certificate that the later LAN identity check rejects.
        fs::set_permissions(&cert, std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        private(&key, false)?;
        checked(
            tool("openssl")
                .args([
                    "verify",
                    "-purpose",
                    "sslserver",
                    "-partial_chain",
                    "-verify_ip",
                    &self.bind.to_string(),
                    "-CAfile",
                ])
                .arg(&cert)
                .arg(&cert),
        )?;
        let pub_cert = checked(
            tool("openssl")
                .args(["x509", "-pubkey", "-noout", "-in"])
                .arg(&cert),
        )?;
        let pub_key = checked(
            tool("openssl")
                .args(["pkey", "-passin", "pass:", "-pubout", "-in"])
                .arg(&key),
        )?;
        ensure!(
            pub_cert == pub_key,
            "certificate does not match private key"
        );
        let der = tool("openssl")
            .args(["x509", "-outform", "DER", "-in"])
            .arg(&cert)
            .output()?;
        ensure!(der.status.success(), "could not encode certificate");
        self.fingerprint_sha256 = format!("{:x}", Sha256::digest(der.stdout));
        write_new(
            &dir.join("instance.json"),
            &serde_json::to_vec_pretty(self)?,
        )
    }
}

fn public_ca(path: &Path) -> Result<String> {
    ensure!(
        fs::metadata(path)?.len() <= 256 * 1024,
        "CA file is too large"
    );
    let pem = fs::read_to_string(path)?;
    ensure!(
        pem.trim().starts_with("-----BEGIN CERTIFICATE-----")
            && pem.trim().ends_with("-----END CERTIFICATE-----")
            && pem.matches("-----BEGIN ").count() == 1
            && !pem.contains("PRIVATE KEY"),
        "supply exactly one public CA certificate per file"
    );
    let extensions = checked(
        tool("openssl")
            .args([
                "x509",
                "-noout",
                "-checkend",
                "0",
                "-ext",
                "basicConstraints",
                "-in",
            ])
            .arg(path),
    )?;
    ensure!(
        extensions.contains("CA:TRUE"),
        "upstream certificate is not a CA"
    );
    Ok(pem)
}

fn proxy_input(opts: &Install) -> Result<zeroize::Zeroizing<String>> {
    let Some(source) = &opts.proxy_file else {
        return Ok(zeroize::Zeroizing::new(
            "# Optional HTTP_PROXY, HTTPS_PROXY and NO_PROXY assignments.\n".into(),
        ));
    };
    private(source, false)?;
    ensure!(
        source.metadata()?.len() <= 16384,
        "proxy file exceeds 16 KiB"
    );
    let input = zeroize::Zeroizing::new(fs::read_to_string(source)?);
    let _ = render_proxy(&input)?;
    Ok(input)
}

// Accept only explicit assignments. In particular, Podman's bare variable
// syntax and arbitrary env names must not import values from the service host.
pub(crate) fn render_proxy(contents: &str) -> Result<zeroize::Zeroizing<String>> {
    let mut rendered = zeroize::Zeroizing::new(String::new());
    let mut names = HashSet::new();
    let mut bypass = vec!["localhost", "127.0.0.1", "::1", "host.containers.internal"];
    for line in contents.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .context("expected a proxy KEY=VALUE assignment")?;
        let key = key.to_ascii_uppercase();
        ensure!(names.insert(key.clone()), "duplicate proxy key");
        match key.as_str() {
            "HTTP_PROXY" | "HTTPS_PROXY" => {
                let endpoint = value
                    .strip_prefix("http://")
                    .or_else(|| value.strip_prefix("https://"))
                    .context("expected an HTTP or HTTPS proxy URL")?;
                ensure!(
                    endpoint
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-:[]@%+~/".contains(&b))
                        && !endpoint.trim_end_matches('/').contains('/')
                        && !endpoint
                            .trim_end_matches('/')
                            .rsplit('@')
                            .next()
                            .unwrap_or_default()
                            .is_empty(),
                    "invalid proxy URL, percent-encode credentials"
                );
                for k in [key.clone(), key.to_ascii_lowercase()] {
                    rendered.push_str(&k);
                    rendered.push('=');
                    rendered.push_str(value);
                    rendered.push('\n');
                }
            }
            "NO_PROXY" => {
                for host in value.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    ensure!(
                        host.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"._-:[]/*".contains(&b)),
                        "invalid NO_PROXY host"
                    );
                    if !bypass.contains(&host) {
                        bypass.push(host);
                    }
                }
            }
            _ => anyhow::bail!("only HTTP_PROXY, HTTPS_PROXY and NO_PROXY are supported"),
        }
    }
    for key in ["NO_PROXY", "no_proxy"] {
        rendered.push_str(key);
        rendered.push('=');
        rendered.push_str(&bypass.join(","));
        rendered.push('\n');
    }
    Ok(rendered)
}

pub fn refresh_proxy(dir: &Path) -> Result<()> {
    let path = dir.join("upstream.env");
    private(&path, false)?;
    ensure!(path.metadata()?.len() <= 16384, "proxy file exceeds 16 KiB");
    let input = zeroize::Zeroizing::new(fs::read_to_string(path)?);
    let rendered = render_proxy(&input)?;
    let runtime = dir.join("runtime-proxy.env");
    if runtime.try_exists()? {
        private(&runtime, false)?;
        let installed = zeroize::Zeroizing::new(fs::read(&runtime)?);
        if installed.as_slice() == rendered.as_bytes() {
            return Ok(());
        }
    }
    atomic_write(&runtime, rendered.as_bytes(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_quadlet_uses_only_root_paths_and_keeps_container_limits() {
        let paths = Layout::paths("/root".into(), true);
        let i = Instance {
            name: "alpha".parse().unwrap(),
            bind: Ipv4Addr::LOCALHOST,
            port: 18787,
            admin_port: Some(18801),
            mapped_ports: false,
            image: "localhost/caveman:test".into(),
            image_id: format!("sha256:{}", "a".repeat(64)),
            auth: "server".into(),
            fingerprint_sha256: "b".repeat(64),
        };
        assert_eq!(
            paths.unit(&i.name),
            Path::new("/etc/containers/systemd/caveman-alpha.container")
        );
        assert_eq!(
            paths.dir(&i.name),
            Path::new("/root/.local/share/caveman/instances/alpha")
        );
        let unit = paths.quadlet(&i);
        for line in [
            "Network=bridge",
            "WantedBy=multi-user.target",
            "Volume=/root/.local/share/caveman/instances/alpha/state:/state:Z",
            "PublishPort=127.0.0.1:18787:8080",
            "PublishPort=127.0.0.1:18801:8443",
            "NoNewPrivileges=true",
            "DropCapability=ALL",
        ] {
            assert!(unit.lines().any(|l| l == line), "missing {line}");
        }
        assert!(!unit.contains("slirp4netns"));
    }

    #[test]
    fn system_mode_refuses_redirected_home() {
        for home in ["/", "/home/other", "/root/other", "/root/../root"] {
            assert!(Layout::paths(home.into(), true).check_owner().is_err());
        }
    }
}
