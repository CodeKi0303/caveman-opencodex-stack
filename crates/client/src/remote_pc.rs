//! The active user's device key remains on this PC. The remote target receives
//! a new, independently revocable, non-admin capability encrypted for enrollment.
use super::*;

#[derive(Deserialize)]
pub struct Scope {
    pub scope: String,
    pub device: String,
    pub devices: Vec<String>,
    pub can_enroll: bool,
}

pub fn scope(p: &Profile) -> Result<Scope> {
    let s: Scope = serde_json::from_value(fetch(p, "codex/remote-pcs", 256 * 1024)?)?;
    ensure!(
        s.device == p.name
            && s.scope.len() == 64
            && s.scope.bytes().all(|v| v.is_ascii_hexdigit())
            && s.devices.iter().all(|n| valid(n))
            && (!s.can_enroll || s.devices.contains(&p.name)),
        "Unexpected remote PC ownership"
    );
    Ok(s)
}

pub fn register(
    p: &Profile,
    s: &Scope,
    wsl: bool,
    port: u16,
    password: &str,
) -> Result<(String, Zeroizing<Vec<u8>>)> {
    ensure!(
        s.can_enroll
            && s.device == p.name
            && (19000..20000).contains(&port)
            && !password.is_empty(),
        "Invalid remote PC registration"
    );
    let key = Zeroizing::new(format!("cvpc1_{}", token()));
    let reply = api(
        p,
        "codex/remote-pcs/enroll",
        2048,
        Some(json!({
            "platform":if wsl{"wsl"}else{"linux"},"digest":mac(key.as_bytes())
        })),
    )?;
    let device = reply["device"].as_str().context("No new device")?;
    ensure!(
        reply["admin"] == false
            && reply["scope"] == s.scope
            && device.len() == 27
            && device.starts_with(if wsl { "pcw" } else { "pcl" })
            && device[3..].bytes().all(|v| v.is_ascii_hexdigit()),
        "Incorrect enrollment binding"
    );
    let result = (|| -> Result<Zeroizing<Vec<u8>>> {
        let mut child = Profile {
            name: device.into(),
            url: p.url.clone(),
            key: key.to_string(),
            ca_pem: p.ca_pem.clone(),
            mode: p.mode.clone(),
            port,
            compression: true,
            local_key: String::new(),
            admin_port: None,
            admin_key: None,
        };
        child.validate()?;
        let data = Zeroizing::new(serde_json::to_vec(&child)?);
        use zeroize::Zeroize;
        child.key.zeroize();
        Ok(Zeroizing::new(seal(&data, password)?))
    })();
    if result.is_err() {
        let _ = revoke(p, device);
    }
    Ok((device.to_owned(), result?))
}
pub fn revoke(p: &Profile, device: &str) -> Result<()> {
    ensure!(
        valid(device)
            && (device.starts_with("pcw") || device.starts_with("pcl"))
            && device.len() == 27,
        "Unexpected PC id"
    );
    let response = api(
        p,
        "codex/remote-pcs/revoke",
        1024,
        Some(json!({"device":device})),
    )?;
    ensure!(response["revoked"] == true, "Revocation was not confirmed");
    Ok(())
}

fn history_path(p: &Profile) -> Result<PathBuf> {
    // Bind display history to this profile, including credential rotation.
    let dir = root()?.join("remote-pcs");
    private_dir(&dir)?;
    let name = mac(format!("pc-list-v1\0{}\0{}", p.url, p.key).as_bytes());
    Ok(dir.join(format!("{name}.json")))
}
pub fn recent(p: &Profile) -> Result<Vec<String>> {
    let path = history_path(p)?;
    if !path.exists() {
        return Ok(Vec::new());
    }
    ensure!(!path.is_symlink(), "Invalid PC history");
    let names: Vec<String> = read_value(&path)?;
    ensure!(
        names.len() <= 128
            && names
                .iter()
                .all(|s| s.len() <= 512 && !s.chars().any(char::is_control)),
        "Invalid PC history"
    );
    Ok(names)
}
pub fn remember(p: &Profile, name: String) -> Result<()> {
    let _lock = lock(&root()?)?;
    ensure!(
        p.name == active()? && name.len() <= 512 && !name.chars().any(char::is_control),
        "Profile changed"
    );
    let mut names = recent(p)?;
    if names.first() == Some(&name) {
        return Ok(());
    }
    names.retain(|n| *n != name);
    names.insert(0, name);
    names.truncate(128);
    atomic(&history_path(p)?, &serde_json::to_vec(&names)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "approved live registration against the selected Pod with immediate revocation"]
    fn disposable_non_admin_delegation() -> Result<()> {
        ensure!(
            env::var("CAVEMAN_PC_TEST").ok().as_deref() == Some("approve-ephemeral-registration")
        );
        let mut primary = load()?;
        primary.admin_key = None;
        primary.admin_port = None;
        let account = scope(&primary)?;
        for wsl in [true, false] {
            let pass = Zeroizing::new(token());
            let (id, wire) = register(&primary, &account, wsl, 19571, &pass)?;
            let test = (|| -> Result<Profile> {
                let data = open(&wire, &pass)?;
                let p: Profile = serde_json::from_slice(&data)?;
                ensure!(p.name == id && p.admin_key.is_none() && p.admin_port.is_none());
                let s = scope(&p)?;
                ensure!(s.scope == account.scope && !s.can_enroll && s.devices.is_empty());
                ensure!(register(&p, &s, wsl, 19572, &pass).is_err());
                let status = fetch(&p, "stack-info", 8192)?;
                ensure!(status["capabilities"]["remotePcEnrollment"] == true);
                ensure!(scope(&primary)?.devices.contains(&id));
                Ok(p)
            })();
            revoke(&primary, &id)?;
            let child = test?;
            ensure!(scope(&child).is_err() && !scope(&primary)?.devices.contains(&id));
            println!(
                "Ordinary user issued, authenticated and revoked an isolated {} child",
                if wsl { "WSL" } else { "SSH" }
            );
        }
        Ok(())
    }
}
