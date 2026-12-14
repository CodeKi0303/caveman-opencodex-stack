//! Open the original upstream dashboard with a pinned device-admin session.
use crate::native::t;
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use zeroize::Zeroizing;
const FILES: &[(&str, &str)] = include!("dashboard_pins.in");

pub(crate) fn cert_hash(pem: &str) -> Result<String> {
    let (_, s) = pem
        .split_once("-----BEGIN CERTIFICATE-----")
        .context("Certificate missing")?;
    let (base, _) = s
        .split_once("-----END CERTIFICATE-----")
        .context("Invalid certificate")?;
    let bytes = STANDARD.decode(base.split_ascii_whitespace().collect::<String>())?;
    ensure!(
        (100..=65536).contains(&bytes.len()),
        "Invalid certificate size"
    );
    Ok(STANDARD.encode(Sha256::digest(bytes)))
}

pub fn open(url: &str, pem: &str, key: &str) -> Result<()> {
    let missing = t(
        "대시보드 파일이 없거나 버전이 다릅니다. 같은 버전 ZIP을 전부 풀어 주세요.",
        "Dashboard files missing or changed. Extract the complete release.",
    );
    let root = std::env::current_exe()?.with_file_name("dashboard");
    ensure!(
        root.symlink_metadata().context(missing)?.file_attributes() & 0x400 == 0,
        "{missing}"
    );
    let mut locks = vec![];
    for (file, hash) in FILES {
        let path = root.join(file);
        ensure!(
            path.symlink_metadata().context(missing)?.file_attributes() & 0x400 == 0,
            "{missing}"
        );
        let mut f = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .context(missing)?;
        let mut sha = Sha256::new();
        std::io::copy(&mut f, &mut sha)?;
        ensure!(&format!("{:x}", sha.finalize()) == hash, "{missing}");
        locks.push(f);
    }
    ensure!(
        !url.contains(['\n', '\r'])
            && key.bytes().all(|b| b.is_ascii_graphic())
            && (32..=128).contains(&key.len()),
        "Invalid dashboard binding"
    );
    let data = Zeroizing::new(format!(
        "{url}\n{}\n{key}\n{}",
        cert_hash(pem)?,
        std::process::id()
    ));
    let mut child = Command::new(root.join(FILES[0].0))
        .current_dir(&root)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS")
        .env_remove("WEBVIEW2_BROWSER_EXECUTABLE_FOLDER")
        .env_remove("WEBVIEW2_USER_DATA_FOLDER")
        .env_remove("WEBVIEW2_WAIT_FOR_SCRIPT_DEBUGGER")
        .spawn()
        .context(missing)?;
    child
        .stdin
        .take()
        .context(missing)?
        .write_all(data.as_bytes())
        .context(missing)?;
    std::thread::spawn(move || {
        let _handles = locks;
        let _ = child.wait();
    });
    Ok(())
}
