use super::*;
type Secrets = (String, String, Option<String>);
#[cfg(not(windows))]
fn path(name: &str) -> Result<PathBuf> {
    Ok(root()?.join("credentials").join(format!("{name}.secret")))
}
#[cfg(not(windows))]
pub fn save(name: &str, secrets: &Secrets) -> Result<()> {
    atomic(&path(name)?, &Zeroizing::new(serde_json::to_vec(secrets)?))
}
#[cfg(not(windows))]
pub fn read(name: &str) -> Result<Secrets> {
    read_value(&path(name)?)
}
#[cfg(not(windows))]
pub fn delete(name: &str) -> Result<()> {
    Ok(fs::remove_file(path(name)?)?)
}

#[cfg(windows)]
use windows_sys::Win32::Security::Credentials::*;
#[cfg(windows)]
fn target(name: &str) -> Vec<u16> {
    format!("Caveman.Stack.v2/{name}\0")
        .encode_utf16()
        .collect()
}
#[cfg(windows)]
pub fn save(name: &str, secrets: &Secrets) -> Result<()> {
    let mut id = target(name);
    let mut data = Zeroizing::new(serde_json::to_vec(secrets)?);
    ensure!(data.len() <= 2560, "Credential too big");
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: id.as_mut_ptr(),
        CredentialBlob: data.as_mut_ptr(),
        CredentialBlobSize: data.len() as u32,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // All pointed-to buffers remain alive for this synchronous call.
    if unsafe { CredWriteW(&credential, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
#[cfg(windows)]
pub fn read(name: &str) -> Result<Secrets> {
    let id = target(name);
    let mut row = std::ptr::null_mut();
    if unsafe { CredReadW(id.as_ptr(), CRED_TYPE_GENERIC, 0, &mut row) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // CredReadW owns a contiguous allocation until CredFree. Deserialize owned strings before releasing it.
    let parsed = unsafe {
        let c = &*row;
        let bytes = if c.CredentialBlobSize > 0 && !c.CredentialBlob.is_null() {
            std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
        } else {
            &[]
        };
        let v = serde_json::from_slice::<Secrets>(bytes);
        CredFree(row.cast());
        v
    };
    parsed.map_err(|_| anyhow::anyhow!("Invalid saved credential"))
}
#[cfg(windows)]
pub fn delete(name: &str) -> Result<()> {
    let id = target(name);
    if unsafe { CredDeleteW(id.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
