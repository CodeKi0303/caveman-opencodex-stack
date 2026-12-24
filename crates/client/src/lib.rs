//! A connection is a user-owned, encrypted device capability. No shell commands or
//! configuration fragments from an enrollment file are ever evaluated.
use anyhow::{Context, Result, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use rand::{RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    net::IpAddr,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;
pub mod diagnostic;
mod personal;
pub mod remote_pc;
mod settings;
mod storage;
pub use personal::{
    SyncReport, authorize_browser, check_sync, follow_models, force_sync, model_group, poll_models,
    portal_url, save_model_group, sync_detailed, sync_now,
};
#[cfg(windows)]
pub use settings::apply_codex_and_detected_claude;
pub use settings::{apply, apply_codex, is_applied, managed_codex_only, restore};
// Safe identifiers only. Never send config values, paths or the underlying
// filesystem error to a gateway or a remote control panel.
#[derive(Debug)]
struct SyncIssue(&'static str);
impl std::fmt::Display for SyncIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for SyncIssue {}

const HEADER: &[u8; 8] = b"CAVEV2\x01\x00";
const MAX_FILE: u64 = 128 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub key: String,
    pub ca_pem: String,
    pub mode: String,
    pub port: u16,
    pub compression: bool,
    #[serde(skip)]
    pub local_key: String,
    #[serde(default)]
    pub admin_port: Option<u16>,
    #[serde(default)]
    pub admin_key: Option<String>,
}
fn valid(s: &str) -> bool {
    (1..=52).contains(&s.len())
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || x == b'-' || x == b'_')
}
fn label(s: &str) -> Result<()> {
    ensure!(valid(s), "Invalid device or profile ID");
    Ok(())
}
fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    OsRng.fill_bytes(&mut b);
    b
}
fn token() -> String {
    URL_SAFE_NO_PAD.encode(random::<32>())
}
fn mac(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
impl Profile {
    fn validate(&self) -> Result<()> {
        label(&self.name)?;
        let u = reqwest::Url::parse(&self.url)?;
        ensure!(
            u.scheme() == "https" && u.origin().ascii_serialization() == self.url,
            "Connection must use an HTTPS origin"
        );
        let ip: IpAddr = u
            .host_str()
            .context("No host")?
            .trim_matches(['[', ']'])
            .parse()
            .context("Expected an explicit LAN IP")?;
        ensure!(
            match ip {
                IpAddr::V4(a) => a.is_private() || a.is_loopback(),
                IpAddr::V6(a) => a.is_unique_local() || a.is_loopback(),
            },
            "Non-LAN destination"
        );
        ensure!(
            self.port >= 1024 && matches!(self.mode.as_str(), "server" | "forward"),
            "Invalid profile policy"
        );
        ensure!(
            self.key.len() >= 32
                && self.key.len() <= 128
                && self.key.bytes().all(|b| b.is_ascii_graphic()),
            "Invalid gateway credential"
        );
        ensure!(
            self.ca_pem.contains("BEGIN CERTIFICATE") && !self.ca_pem.contains("PRIVATE KEY"),
            "Invalid server certificate"
        );
        if let Some(value) = &self.admin_key {
            ensure!(
                self.admin_port.is_some_and(|n| n > 0)
                    && (32..=128).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_graphic()),
                "Invalid administrator credential"
            );
        }
        reqwest::Certificate::from_pem(self.ca_pem.as_bytes())?;
        Ok(())
    }
}
fn cipher(password: &str, salt: &[u8]) -> Result<XChaCha20Poly1305> {
    // Keep the v2 wire format and key derivation unchanged for existing files.
    // The file owner chooses the passphrase, including an explicit empty one.
    let mut k = Zeroizing::new([0; 32]);
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(65536, 3, 1, Some(32)).unwrap(),
    )
    .hash_password_into(password.as_bytes(), salt, &mut *k)
    .map_err(|_| anyhow::anyhow!("Password derivation failed"))?;
    Ok(XChaCha20Poly1305::new((&*k).into()))
}
fn seal(data: &[u8], password: &str) -> Result<Vec<u8>> {
    let salt = random::<16>();
    let nonce = random::<24>();
    let body = cipher(password, &salt)?
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: data,
                aad: HEADER,
            },
        )
        .map_err(|_| anyhow::anyhow!("Encryption failed"))?;
    Ok([&HEADER[..], &salt, &nonce, &body].concat())
}
fn open(data: &[u8], password: &str) -> Result<Zeroizing<Vec<u8>>> {
    ensure!(
        data.len() >= 64 && data.starts_with(HEADER) && data.len() <= MAX_FILE as usize,
        "Invalid connection file"
    );
    let c = cipher(password, &data[8..24])?;
    c.decrypt(
        XNonce::from_slice(&data[24..48]),
        Payload {
            msg: &data[48..],
            aad: HEADER,
        },
    )
    .map(Zeroizing::new)
    .map_err(|_| anyhow::anyhow!("Incorrect password or damaged file"))
}
fn parent(p: &Path) -> &Path {
    p.parent()
        .filter(|v| !v.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}
fn private_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        let mut b = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            b.mode(0o700);
        }
        b.recursive(true).create(dir)?;
    }
    ensure!(
        dir.is_dir() && !dir.is_symlink(),
        "Unsafe configuration directory"
    );
    Ok(())
}
fn atomic(p: &Path, b: &[u8]) -> Result<()> {
    let dir = parent(p);
    private_dir(dir)?;
    ensure!(!p.is_symlink(), "Refusing a linked file");
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(b)?;
    tmp.as_file().sync_all()?;
    tmp.persist(p)?;
    Ok(())
}
fn read_value<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T> {
    ensure!(
        !p.is_symlink() && p.is_file() && p.metadata()?.len() <= 4 * 1024 * 1024,
        "Missing or unsafe settings file"
    );
    serde_json::from_slice(&fs::read(p)?).map_err(|_| anyhow::anyhow!("Invalid settings document"))
}
fn lock(dir: &Path) -> Result<fs::File> {
    private_dir(dir)?;
    let p = dir.join(".v2.lock");
    ensure!(!p.is_symlink(), "Linked lock");
    let f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(p)?;
    fs2::FileExt::lock_exclusive(&f)?;
    Ok(f)
}
fn home() -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .context("User directory missing")?,
    ))
}
fn root() -> Result<PathBuf> {
    let dir = if let Some(p) = env::var_os("CAVEMAN_CLIENT_HOME") {
        PathBuf::from(p)
    } else if cfg!(windows) {
        PathBuf::from(env::var_os("LOCALAPPDATA").context("LOCALAPPDATA missing")?)
            .join("Caveman")
            .join("v2")
    } else {
        home()?.join(".config/caveman-client")
    };
    ensure!(dir.is_absolute(), "Expected absolute client home");
    private_dir(&dir)?;
    Ok(dir)
}
fn profile_dir() -> Result<PathBuf> {
    let d = root()?.join("profiles");
    private_dir(&d)?;
    Ok(d)
}
fn set_active(name: &str) -> Result<()> {
    label(name)?;
    atomic(&root()?.join("active"), name.as_bytes())
}
fn active() -> Result<String> {
    let name = fs::read_to_string(root()?.join("active")).context("No active connection")?;
    label(&name)?;
    Ok(name)
}
fn profile(name: &str) -> Result<Profile> {
    label(name)?;
    let mut p: Profile = read_value(&profile_dir()?.join(format!("{name}.json")))?;
    ensure!(name == p.name, "Wrong profile");
    (p.key, p.local_key, p.admin_key) = storage::read(name)?;
    p.validate()?;
    Ok(p)
}
fn save_metadata(p: &Profile) -> Result<()> {
    p.validate()?;
    let mut public = p.clone();
    public.key.clear();
    public.admin_key = None;
    let target = profile_dir()?.join(format!("{}.json", p.name));
    atomic(&target, &serde_json::to_vec_pretty(&public)?)
}
fn save(p: &Profile) -> Result<()> {
    p.validate()?;
    storage::save(
        &p.name,
        &(p.key.clone(), p.local_key.clone(), p.admin_key.clone()),
    )?;
    save_metadata(p)
}

fn same_connection(a: &Profile, b: &Profile) -> bool {
    a.name == b.name
        && a.url == b.url
        && a.port == b.port
        && a.key == b.key
        && a.local_key == b.local_key
        && a.mode == b.mode
        && a.ca_pem == b.ca_pem
}
pub fn load() -> Result<Profile> {
    profile(&active()?)
}
pub fn profiles() -> Result<Vec<String>> {
    let mut v = vec![];
    for f in fs::read_dir(profile_dir()?)? {
        let f = f?;
        if let Some(n) = f
            .file_name()
            .to_str()
            .and_then(|s| s.strip_suffix(".json"))
            .filter(|n| valid(n))
        {
            v.push(n.to_owned())
        }
    }
    v.sort();
    Ok(v)
}
pub fn activate(name: &str) -> Result<Profile> {
    let _guard = lock(&root()?)?;
    let p = profile(name)?;
    ensure!(
        !is_applied()? || active().ok().as_deref() == Some(name),
        "Restore active settings before switching"
    );
    set_active(name)?;
    Ok(p)
}
pub fn forget(name: &str) -> Result<()> {
    label(name)?;
    let d = root()?;
    let _guard = lock(&d)?;
    if active().ok().as_deref() == Some(name) {
        ensure!(!is_applied()?, "Restore active settings before removal");
        fs::remove_file(d.join("active"))?;
    }
    storage::delete(name)?;
    fs::remove_file(profile_dir()?.join(format!("{name}.json")))?;
    Ok(())
}
pub fn import(
    path: &Path,
    password: &str,
    approve_forward: impl FnOnce(&str) -> bool,
) -> Result<Profile> {
    let mut b = Vec::new();
    fs::File::open(path)?
        .take(MAX_FILE + 1)
        .read_to_end(&mut b)?;
    import_checked(&b, password, |p| {
        ensure!(
            p.mode != "forward" || approve_forward(&p.url),
            "This profile forwards your Codex credentials. Import only a trusted profile with explicit consent."
        );
        Ok(())
    })
}

/// Verify a connection envelope before displaying its non-secret destination.
/// The caller must later submit the same bytes and recheck this identity.
#[cfg(windows)]
pub fn inspect_import(data: &[u8], password: &str) -> Result<(String, String, bool)> {
    use zeroize::Zeroize;
    ensure!(data.len() as u64 <= MAX_FILE, "Connection file too large");
    let mut p: Profile = serde_json::from_slice(&open(data, password)?)
        .map_err(|_| anyhow::anyhow!("Invalid connection profile"))?;
    let checked = p.validate();
    p.key.zeroize();
    p.local_key.zeroize();
    p.admin_key.zeroize();
    checked?;
    Ok((p.name, p.url, p.mode == "forward"))
}

/// Verify a newly issued, encrypted envelope against the inspected Pod before
/// saving a credential. The callback must separately approve forwarding.
pub fn import_checked(
    b: &[u8],
    password: &str,
    verify: impl FnOnce(&Profile) -> Result<()>,
) -> Result<Profile> {
    ensure!(b.len() as u64 <= MAX_FILE, "Connection file too large");
    let mut p: Profile = serde_json::from_slice(&open(b, password)?)
        .map_err(|_| anyhow::anyhow!("Invalid connection profile"))?;
    p.validate()?;
    verify(&p)?;
    let _guard = lock(&root()?)?;
    ensure!(
        !is_applied()?,
        "Restore first before importing a new connection"
    );
    ensure!(
        !profiles()?.iter().any(|s| s.eq_ignore_ascii_case(&p.name)),
        "Profile already exists"
    );
    p.local_key = token();
    save(&p)?;
    set_active(&p.name)?;
    Ok(p)
}
pub fn set_compression(on: bool) -> Result<()> {
    let _guard = lock(&root()?)?;
    let mut p = load()?;
    p.compression = on;
    save(&p)
}
pub fn set_port(port: u16) -> Result<()> {
    set_port_for(&load()?, port).map(|_| ())
}

/// Commit only a port change for the profile the user actually selected.
/// Never rewrite the credentials, switch a different profile, or redirect
/// apps whose settings have already been applied.
pub fn set_port_for(expected: &Profile, port: u16) -> Result<Profile> {
    let _guard = lock(&root()?)?;
    ensure!(!is_applied()?, "Restore before port change");
    let mut live = load()?;
    ensure!(
        same_connection(&live, expected),
        "Profile changed before port selection"
    );
    live.port = port;
    save_metadata(&live)?;
    Ok(live)
}
fn devices(dir: &Path) -> Result<Value> {
    let p = dir.join("secrets/devices.json");
    let v: Value = read_value(&p)?;
    ensure!(v["devices"].is_array(), "Invalid device registry");
    Ok(v)
}
pub fn issue(
    dir: &Path,
    name: &str,
    out: &Path,
    password: &str,
    admin: bool,
    local_port: u16,
) -> Result<()> {
    issue_for(dir, name, out, password, admin, local_port, None)
}
pub fn issue_for(
    dir: &Path,
    name: &str,
    out: &Path,
    password: &str,
    admin: bool,
    local_port: u16,
    same_user_as: Option<&str>,
) -> Result<()> {
    label(name)?;
    let _guard = lock(&dir.join("secrets"))?;
    let (mut db, p, bytes) = prepare_issue(dir, name, password, admin, local_port)?;
    let member = member_for(&db, same_user_as)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent(out))?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(out)
        .context("Will not overwrite an existing file")?;
    let mut row = json!({"id":name,"sha256":mac(p.key.as_bytes()),"revoked":false});
    if let Some(user) = member {
        row["member"] = json!(user);
    }
    if let Some(credential) = p.admin_key.as_ref() {
        row["admin_sha256"] = json!(mac(credential.as_bytes()));
    }
    db["devices"].as_array_mut().unwrap().push(row);
    atomic(
        &dir.join("secrets/devices.json"),
        &serde_json::to_vec_pretty(&db)?,
    )?;
    Ok(())
}

/// Exercise the same profile validation and encryption without creating a file,
/// changing the device registry, acquiring its on-disk lock or importing a profile.
pub fn check_issue(
    dir: &Path,
    name: &str,
    out: &Path,
    password: &str,
    admin: bool,
    local_port: u16,
) -> Result<()> {
    check_issue_for(dir, name, out, password, admin, local_port, None)
}

fn member_for(db: &Value, same_user_as: Option<&str>) -> Result<Option<String>> {
    let Some(id) = same_user_as else {
        return Ok(None);
    };
    label(id)?;
    let mut rows = db["devices"]
        .as_array()
        .context("Invalid device registry")?
        .iter()
        .filter(|d| d["id"] == id);
    let row = rows.next().context("No active device for this user")?;
    ensure!(
        rows.next().is_none() && (row.get("revoked").is_none() || row["revoked"] == false),
        "No active device for this user"
    );
    let member = match row.get("member") {
        None => id,
        Some(m) => m.as_str().context("Invalid user link")?,
    };
    label(member)?;
    Ok(Some(member.to_owned()))
}

pub fn check_issue_for(
    dir: &Path,
    name: &str,
    out: &Path,
    password: &str,
    admin: bool,
    local_port: u16,
    same_user_as: Option<&str>,
) -> Result<()> {
    label(name)?;
    let (db, p, bytes) = prepare_issue(dir, name, password, admin, local_port)?;
    member_for(&db, same_user_as)?;
    ensure!(parent(out).is_dir(), "Destination directory missing");
    ensure!(
        !out.try_exists()? && !out.is_symlink(),
        "Will not overwrite an existing file"
    );
    let decoded = open(&bytes, password)?;
    let expected = Zeroizing::new(serde_json::to_vec(&p)?);
    ensure!(
        decoded.as_slice() == expected.as_slice(),
        "Enrollment verification failed"
    );
    Ok(())
}

fn prepare_issue(
    dir: &Path,
    name: &str,
    password: &str,
    admin: bool,
    local_port: u16,
) -> Result<(Value, Profile, Vec<u8>)> {
    let info: Value = read_value(&dir.join("instance.json"))?;
    let db = devices(dir)?;
    let rows = db["devices"].as_array().unwrap();
    ensure!(
        !rows.iter().any(|v| v["id"] == name),
        "Device ID already exists"
    );
    let ip: IpAddr = info["bind"]
        .as_str()
        .context("Bind address missing")?
        .parse()?;
    let port = u16::try_from(info["port"].as_u64().context("No port")?)?;
    let url = reqwest::Url::parse(&format!("https://{}", std::net::SocketAddr::new(ip, port)))?
        .origin()
        .ascii_serialization();
    let admin_port = info["admin_port"].as_u64().map(u16::try_from).transpose()?;
    ensure!(!admin || admin_port.is_some(), "Admin endpoint not enabled");
    let p = Profile {
        name: name.into(),
        url,
        key: token(),
        ca_pem: fs::read_to_string(dir.join("certs/server.crt"))?,
        mode: info["auth"].as_str().context("No auth mode")?.into(),
        port: local_port,
        compression: true,
        local_key: String::new(),
        admin_port,
        admin_key: admin.then(token),
    };
    p.validate()?;
    let bytes = seal(&Zeroizing::new(serde_json::to_vec(&p)?), password)?;
    ensure!(
        bytes.len() <= MAX_FILE as usize,
        "Enrollment file too large"
    );
    Ok((db, p, bytes))
}
pub fn device_status(dir: &Path, id: Option<&str>) -> Result<Vec<(String, bool)>> {
    let _guard = lock(&dir.join("secrets"))?;
    let mut db = devices(dir)?;
    let rows = db["devices"].as_array_mut().unwrap();
    if let Some(name) = id {
        label(name)?;
        let row = rows
            .iter_mut()
            .find(|v| v["id"] == name)
            .context("Unknown device")?;
        row["revoked"] = true.into();
    }
    let list = rows
        .iter()
        .map(|v| {
            (
                v["id"].as_str().unwrap_or("?").into(),
                v["revoked"].as_bool().unwrap_or(true),
            )
        })
        .collect();
    if id.is_some() {
        atomic(
            &dir.join("secrets/devices.json"),
            &serde_json::to_vec_pretty(&db)?,
        )?;
    }
    Ok(list)
}
fn fetch(p: &Profile, path: &str, limit: u64) -> Result<Value> {
    api(p, path, limit, None)
}
fn api(p: &Profile, path: &str, limit: u64, body: Option<Value>) -> Result<Value> {
    p.validate()?;
    let c = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .tls_built_in_root_certs(false)
        .add_root_certificate(reqwest::Certificate::from_pem(p.ca_pem.as_bytes())?)
        .build()?;
    let url = format!("{}/v1/{path}", p.url);
    let retry_read = body.is_none() || path == "codex/status";
    let request = if let Some(data) = body {
        c.post(url).json(&data)
    } else {
        c.get(url)
    };
    let mut header = reqwest::header::HeaderValue::from_str(&p.key)?;
    header.set_sensitive(true);
    let request = request.header("x-caveman-gateway-key", header);
    // A just-started loopback relay can close the first TLS handshake. Keep
    // the same pin and URL. Never replay an edit, enrollment or inference.
    let retry = retry_read.then(|| request.try_clone()).flatten();
    let r = match request.send() {
        Err(error) if error.is_connect() && !error.is_timeout() && retry.is_some() => {
            std::thread::sleep(std::time::Duration::from_millis(180));
            retry.context("Cannot replay read")?.send()?
        }
        result => result?,
    }
    .error_for_status()?;
    let mut b = vec![];
    r.take(limit + 1).read_to_end(&mut b)?;
    ensure!(b.len() as u64 <= limit, "Gateway response too large");
    serde_json::from_slice(&b).map_err(|_| anyhow::anyhow!("Invalid gateway response"))
}
pub fn usage(p: &Profile) -> Result<Value> {
    let response = fetch(p, "usage", 65536)?;
    ensure!(response["days"].is_object(), "Invalid usage response");
    Ok(response)
}
pub fn sync(p: &Profile) -> Result<usize> {
    sync_catalog(p, None)
}
/// A live connection test must not replace the user's saved catalog.
pub fn diagnostic_catalog(p: &Profile) -> Result<Value> {
    let current = fetch(p, "catalog", 16 * 1024 * 1024)?;
    let models = current["models"].as_array().context("Missing catalog")?;
    ensure!(
        !models.is_empty()
            && models.iter().all(|m| m["slug"]
                .as_str()
                .is_some_and(caveman_transport::valid_model_slug)),
        "Invalid model catalog"
    );
    Ok(json!({"models":models}))
}
pub fn diagnostic_model() -> Option<String> {
    settings::selected_model()
}
/// Display metadata only. Atomic catalog replacement changes the file stamp.
/// Cache just one small result, never the full model document or credentials.
#[cfg(windows)]
#[derive(PartialEq)]
struct SummaryKey {
    path: PathBuf,
    slug: String,
    bytes: u64,
    written: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
}

#[cfg(windows)]
struct SummaryEntry {
    key: SummaryKey,
    value: Option<Value>,
    read_at: std::time::Instant,
}

#[cfg(windows)]
pub fn cached_model_summary(p: &Profile, slug: &str) -> Option<Value> {
    label(&p.name).ok()?;
    read_model_summary(root().ok()?.join(format!("catalog-{}.json", p.name)), slug)
}

#[cfg(windows)]
fn read_model_summary(path: PathBuf, slug: &str) -> Option<Value> {
    static LAST: std::sync::Mutex<Option<SummaryEntry>> = std::sync::Mutex::new(None);
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let key = SummaryKey {
        path,
        slug: slug.to_owned(),
        bytes: meta.len(),
        written: meta.modified().ok()?,
        created: meta.created().ok(),
    };
    if let Some(previous) = LAST.lock().ok()?.as_ref()
        && previous.key == key
        && previous.read_at.elapsed() < std::time::Duration::from_secs(30)
    {
        return previous.value.clone();
    }
    let value = read_summary_bounded(fs::File::open(&key.path).ok()?, key.bytes, slug);
    *LAST.lock().ok()? = Some(SummaryEntry {
        key,
        value: value.clone(),
        read_at: std::time::Instant::now(),
    });
    value
}

#[cfg(windows)]
fn read_summary_bounded(file: impl Read, size: u64, slug: &str) -> Option<Value> {
    const LIMIT: u64 = 16 * 1024 * 1024;
    if size > LIMIT {
        return None;
    }
    // serde_json's IoRead uses Read::bytes, which issues one Windows syscall
    // per byte on an unbuffered file. Read into a bounded slice once instead.
    let mut file = file;
    let mut bytes = vec![0u8; size as usize];
    file.read_exact(&mut bytes).ok()?;
    // Recheck the end in case another writer replaced or extended the file.
    if file.read(&mut [0u8]).ok()? != 0 {
        return None;
    }
    let doc: Value = serde_json::from_slice(&bytes).ok()?;
    let row = doc["models"]
        .as_array()?
        .iter()
        .find(|x| x["slug"] == slug)?;
    Some(json!({"context":row["context_window"].as_u64(),
        "reasoning":row["default_reasoning_level"].as_str().filter(|v|
            v.len()<25 && v.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'))}))
}
fn sync_catalog(p: &Profile, required: Option<&str>) -> Result<usize> {
    let mut v = fetch(p, "catalog", 16 * 1024 * 1024)?;
    if v["models"].is_null() && v["data"].is_array() {
        v = json!({"models":v["data"].take()})
    }
    let rows = v["models"].as_array().context("Invalid catalog shape")?;
    ensure!(
        !rows.is_empty()
            && rows
                .iter()
                .all(|m| m["slug"].as_str().is_some_and(|s| !s.trim().is_empty())),
        "Catalog must contain Codex slugs"
    );
    let count = rows.len();
    let mut slugs = std::collections::HashSet::new();
    ensure!(
        rows.iter()
            .all(|v| slugs.insert(v["slug"].as_str().unwrap().trim())),
        "Duplicate model in gateway catalog"
    );
    let available = required.is_none_or(|model| {
        rows.iter().any(|r| {
            r["slug"] == model
                && r["supported_in_api"] != false
                && !matches!(r["visibility"].as_str(), Some("hide" | "hidden"))
        })
    });
    let _guard = lock(&root()?)?;
    let live = load()?;
    ensure!(
        live.name == p.name && live.key == p.key && live.url == p.url && live.port == p.port,
        "Profile changed during catalog sync"
    );
    let path = root()?.join(format!("catalog-{}.json", p.name));
    let bytes = serde_json::to_vec(&v)?;
    if path.is_symlink() || !fs::read(&path).is_ok_and(|old| old == bytes) {
        atomic(&path, &bytes).context(SyncIssue("catalog_write"))?;
    }
    // A removed model must also disappear from the cached catalog. Preserve
    // the user's model choice until they explicitly select a replacement.
    ensure!(available, "Selected model unavailable");
    Ok(count)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn catalog_display_reads_blocks_and_detects_a_replaced_catalog() -> Result<()> {
        struct Count<'a> {
            raw: &'a [u8],
            calls: usize,
        }
        impl std::io::Read for Count<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                self.calls += 1;
                self.raw.read(out)
            }
        }
        let doc = serde_json::to_vec(
            &json!({"models":[{"slug":"test","base_instructions":"x".repeat(1_000_000),"context_window":128000,"default_reasoning_level":"low"}]}),
        )?;
        let mut source = Count {
            raw: &doc,
            calls: 0,
        };
        let first = read_summary_bounded(&mut source, doc.len() as u64, "test").unwrap();
        assert_eq!(first["context"], 128000);
        assert!(source.calls <= 4, "unexpected reads: {}", source.calls);
        assert!(read_summary_bounded(&doc[..], doc.len() as u64 - 1, "test").is_none());
        assert!(read_summary_bounded(&doc[..], 16 * 1024 * 1024 + 1, "test").is_none());
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("catalog.json");
        fs::write(&path, &doc)?;
        assert_eq!(
            read_model_summary(path.clone(), "test"),
            Some(first.clone())
        );
        assert_eq!(read_model_summary(path.clone(), "test"), Some(first));
        assert!(read_model_summary(path.clone(), "other").is_none());
        fs::write(
            &path,
            br#"{"models":[{"slug":"other","context_window":272000}]}"#,
        )?;
        assert_eq!(
            read_model_summary(path.clone(), "other").unwrap()["context"],
            272000
        );
        fs::remove_file(&path)?;
        assert!(read_model_summary(path, "other").is_none());
        Ok(())
    }

    #[test]
    fn encrypted_file_rejects_modified_bytes_and_other_passwords() {
        let mut b = seal(b"only encrypted", "open sesame 2026").unwrap();
        assert!(!b.windows(9).any(|v| v == b"encrypted"));
        assert_eq!(&**open(&b, "open sesame 2026").unwrap(), b"only encrypted");
        assert!(open(&b, "bad password here").is_err());
        b[18] ^= 1;
        assert!(open(&b, "open sesame 2026").is_err());
        assert!(open(b"", "password").is_err());
    }
    #[test]
    fn file_password_has_no_minimum_pattern_or_application_byte_limit() -> Result<()> {
        let message = random::<37>();
        let sequence: String = (0..6).map(|n| char::from(b'0' + n)).collect();
        for candidate in [
            String::new(),
            char::from(b'0').to_string(),
            sequence,
            char::from(b'1').to_string().repeat(4),
            " 한글 ".repeat(1100),
        ] {
            let sealed = seal(&message, &candidate)?;
            assert!(open(&sealed, &candidate)?.as_slice() == message);
        }
        Ok(())
    }

    #[test]
    fn user_links_require_an_active_device_and_preserve_the_group() {
        let db = json!({"devices":[{"id":"a","revoked":false},{"id":"b","member":"a"},{"id":"c","member":"a","revoked":true}]});
        assert_eq!(member_for(&db, None).unwrap(), None);
        for id in ["a", "b"] {
            assert_eq!(member_for(&db, Some(id)).unwrap().as_deref(), Some("a"));
        }
        for id in ["c", "missing", "a/b", ""] {
            assert!(member_for(&db, Some(id)).is_err());
        }
    }
    #[test]
    fn no_path_or_hex_escape() {
        for s in ["../a", "", "a/b", "x.json", r"tom\jerry"] {
            assert!(label(s).is_err())
        }
    }
}
