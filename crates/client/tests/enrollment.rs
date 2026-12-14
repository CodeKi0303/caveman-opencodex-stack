//! Isolated enrollment exercises use a throwaway Pod, no real network,
//! and stop import at the explicit consent step before any credential is saved.
use anyhow::{Result, ensure};
use rand::{RngCore, rngs::OsRng};
use serde_json::json;
use std::{
    ffi::OsStr,
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use zeroize::Zeroizing;

fn fixture() -> Result<tempfile::TempDir> {
    let tmp = tempfile::tempdir()?;
    let pod = tmp.path().join(".local/share/caveman/instances/lab");
    fs::create_dir_all(pod.join("certs"))?;
    fs::create_dir_all(pod.join("secrets"))?;
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])?;
    fs::write(pod.join("certs/server.crt"), cert.cert.pem())?;
    fs::write(
        pod.join("secrets/devices.json"),
        serde_json::to_vec(&json!({"devices":[]}))?,
    )?;
    fs::write(
        pod.join("instance.json"),
        serde_json::to_vec(&json!({
            "bind":"127.0.0.1","port":19400,"admin_port":null,"auth":"forward"
        }))?,
    )?;
    Ok(tmp)
}

fn verify_file(program: &OsStr, pass: &str) -> Result<()> {
    let tmp = fixture()?;
    let home = tmp.path();
    let file = home.join("fixture.caveconn");
    let mut cmd = Command::new(program);
    cmd.current_dir(home)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("CAVEMAN_CLIENT_HOME", home.join("test-client"))
        .args(["issue", "lab", "testpc", "--out"])
        .arg(&file)
        .args(["--port", "18788", "--password-stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = cmd.spawn()?;
    {
        let mut pipe = child.stdin.take().unwrap();
        pipe.write_all(pass.as_bytes())?;
        pipe.write_all(b"\n")?;
    }
    ensure!(child.wait()?.success(), "Isolated fixture issuance failed");
    let mut verified = false;
    let denied = caveman_client::import(&file, pass, |url| {
        verified = url == "https://127.0.0.1:19400";
        false
    });
    ensure!(
        denied.is_err() && verified,
        "Did not reach consent after decryption"
    );
    ensure!(!home.join("test-client").exists());
    Ok(())
}

#[test]
fn dry_run_does_not_register_a_device_or_write_output() -> Result<()> {
    let tmp = fixture()?;
    let pod = tmp.path().join(".local/share/caveman/instances/lab");
    let file = tmp.path().join("check.caveconn");
    let devices = pod.join("secrets/devices.json");
    let original = fs::read(&devices)?;
    caveman_client::check_issue(&pod, "pc", &file, "", false, 18788)?;
    let error = caveman_client::check_issue(&pod, "pc", &file, "", true, 18788).unwrap_err();
    ensure!(error.to_string() == "Admin endpoint not enabled");
    ensure!(!file.exists() && !pod.join("secrets/.v2.lock").exists());
    ensure!(fs::read(&devices)? == original);
    Ok(())
}

#[test]
fn cli_to_import_accepts_blank_numeric_and_long_unicode_input() -> Result<()> {
    let exe = OsStr::new(env!("CARGO_BIN_EXE_caveman-client"));
    let digits: String = (0..6).map(|i| char::from(b'0' + i)).collect();
    for pass in [
        String::new(),
        char::from(b'1').to_string(),
        digits,
        char::from(b'0').to_string().repeat(5),
        " 한 ".repeat(2048),
    ] {
        verify_file(exe, &pass)?;
    }
    Ok(())
}

#[test]
#[ignore = "requires a verified previous issuer binary"]
fn previous_issuer_file_imports_with_the_same_password() -> Result<()> {
    use sha2::{Digest, Sha256};
    let old = std::env::var_os("CAVEMAN_PREVIOUS_TEST_ISSUER").unwrap();
    let digest = std::env::var("CAVEMAN_PREVIOUS_TEST_SHA256")?;
    ensure!(Path::new(&old).is_absolute());
    ensure!(format!("{:x}", Sha256::digest(fs::read(&old)?)) == digest.to_ascii_lowercase());
    let mut bytes = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(bytes.as_mut());
    let pass = Zeroizing::new(
        bytes
            .iter()
            .map(|b| char::from(b'!' + (b % 93)))
            .collect::<String>(),
    );
    verify_file(&old, &pass)
}
