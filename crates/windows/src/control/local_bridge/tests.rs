use super::*;
use std::{
    fs,
    io::{Read, Write},
    process::Child,
    sync::Arc,
    time::Instant,
};

#[test]
fn owner_has_to_match_the_exact_localhost_listener() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    assert!(owns(port, std::process::id()).unwrap());
    assert!(!owns(port, 0).unwrap());
    assert!(probe_conflict(port));
    let spare = reserve_free(port).unwrap();
    let addr = spare.local_addr().unwrap();
    assert!(addr.ip().is_loopback() && addr.port() != port);
    assert!(owns(addr.port(), std::process::id()).unwrap());
    assert!(listener.local_addr().is_ok());
    drop(listener);
    assert!(!probe_conflict(port));
}

struct Worker(Child);
impl Drop for Worker {
    fn drop(&mut self) {
        if bridge_pid() == Some(self.0.id()) {
            let _ = send(STOP);
            for _ in 0..100 {
                if self.0.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn worker() -> Result<Worker> {
    ensure!(bridge_pid().is_none(), "Test bridge already open");
    let child = Worker(
        Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "tray::isolated_loopback_worker",
                "--ignored",
                "--test-threads=1",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if bridge_pid() == Some(child.0.id())
            && !matches!(status(), Status::Checking | Status::Stopped)
        {
            return Ok(child);
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    bail!("Timed out waiting for isolated bridge")
}

// This TLS fixture serves only a small in-memory catalog and gateway status.
// No production authentication, proxies, external traffic or request logging.
fn gateway() -> Result<(u16, String)> {
    use tokio_rustls::rustls::{
        ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer,
    };
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    #[allow(deprecated)]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    let config = Arc::new(
        ServerConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![cert.cert.der().clone()], key.into())?,
    );
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let port = listener.local_addr()?.port();
    std::thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            let cfg = config.clone();
            std::thread::spawn(move || -> Result<()> {
                socket.set_read_timeout(Some(Duration::from_secs(3)))?;
                let mut stream = StreamOwned::new(ServerConnection::new(cfg)?, socket);
                let mut buffer = Zeroizing::new([0u8; 8192]);
                let mut size = 0usize;
                while size < buffer.len() && !buffer[..size].ends_with(b"\r\n\r\n") {
                    let n = stream.read(&mut buffer[size..])?;
                    if n == 0 {
                        return Ok(());
                    }
                    size += n;
                }
                let body = if buffer[..size].starts_with(b"GET /v1/catalog ") {
                    r#"{"models":[{"slug":"trial/test"}]}"#
                } else if buffer[..size].starts_with(b"GET /v1/stack-info ") {
                    r#"{"service":"caveman-lan-gateway","clientAuthMode":"server","maintenance":false}"#
                } else {
                    return Ok(());
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )?;
                stream.flush()?;
                Ok(())
            });
        }
    });
    Ok((port, cert.cert.pem()))
}

// Run in a disposable process, with CAVEMAN_CLIENT_HOME, CODEX_HOME, and
// CLAUDE_CONFIG_DIR all pointing to fresh siblings under a port-test-* folder.
#[test]
#[ignore = "isolated Windows credential and loopback bridge integration"]
fn connect_codex_with_busy_port() -> Result<()> {
    ensure!(
        std::env::var("CAVEMAN_PORT_TEST")? == "isolated-only",
        "Test environment required"
    );
    let base = PathBuf::from(std::env::var_os("CAVEMAN_CLIENT_HOME").context("test home")?);
    let root = base.parent().context("test root")?;
    let codex = root.join("codex");
    let claude = root.join("claude");
    ensure!(
        root.is_absolute()
            && root
                .file_name()
                .is_some_and(|v| v.to_string_lossy().starts_with("port-test-"))
            && base == root.join("client")
            && !base.exists()
            && std::env::var_os("CODEX_HOME").as_deref() == Some(codex.as_os_str())
            && std::env::var_os("CLAUDE_CONFIG_DIR").as_deref() == Some(claude.as_os_str())
            && std::env::var_os("CLAUDE_USER_DATA_DIR").as_deref()
                == Some(root.join("claude-data").as_os_str())
    );
    let empty_home = std::env::var_os("CAVEMAN_TEST_CLI_BUNDLE").is_some();
    let original = "model = \"trial/test\"\n# local customization\n";
    if empty_home {
        ensure!(!codex.exists());
    } else {
        fs::create_dir(&codex)?;
        fs::write(codex.join("config.toml"), original)?;
    }
    fs::create_dir(&claude)?;
    fs::write(claude.join("settings.json"), b"{}")?;
    let (service, pem) = gateway()?;
    let dir = root.join("server");
    fs::create_dir_all(dir.join("certs"))?;
    fs::create_dir_all(dir.join("secrets"))?;
    fs::write(dir.join("certs/server.crt"), pem)?;
    fs::write(dir.join("secrets/devices.json"), r#"{"devices":[]}"#)?;
    fs::write(
        dir.join("instance.json"),
        serde_json::to_vec(&serde_json::json!({
            "bind":"127.0.0.1","port":service,"auth":"server"
        }))?,
    )?;
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let occupied = busy.local_addr()?.port();
    let denied = std::env::var("CAVEMAN_TEST_DENIED_PORT")
        .ok()
        .map(|s| s.parse::<u16>())
        .transpose()?;
    if let Some(port) = denied {
        ensure!(
            port >= 1024
                && TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                    .is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
        );
    }
    let old = denied.unwrap_or(occupied);
    let name = format!("bridgecheck{:032x}", rand::random::<u128>());
    let conn = root.join("test.caveconn");
    let password = Zeroizing::new(format!("{:032x}", rand::random::<u128>()));
    client::issue(&dir, &name, &conn, &password, false, old)?;
    let old_profile = client::import(&conn, &password, |_| false)?;
    let test = (|| -> Result<()> {
        // Combined enrollment must write Codex even on a fresh home before
        // the optional CLI installer has run. Preserve existing credentials.
        let config = codex.join("config.toml");
        let auth = codex.join("auth.json");
        if !empty_home {
            fs::write(&auth, b"existing-session")?;
        }
        client::apply_codex_and_detected_claude(&old_profile)?;
        ensure!(fs::read_to_string(&config)?.contains(&format!("127.0.0.1:{old}/v1")));
        ensure!(fs::read(claude.join("settings.json"))? != b"{}");
        client::restore()?;
        ensure!(fs::read(claude.join("settings.json"))? == b"{}");
        if empty_home {
            ensure!(!config.exists() && !auth.exists());
        } else {
            ensure!(
                fs::read_to_string(&config)? == original && fs::read(&auth)? == b"existing-session"
            );
            fs::remove_file(auth)?;
        }
        if empty_home {
            ensure!(
                super::super::win_cli::diagnostic_binary().is_err(),
                "Expected a fresh CLI environment"
            );
            super::super::win_cli::prepare()?;
            ensure!(super::super::win_cli::diagnostic_binary()?.starts_with(root));
            ensure!(super::super::win_cli::signed() == Some(false));
            ensure!(
                super::super::win_cli::current_version().as_deref()
                    == Some(super::super::win_cli::native_cli::VERSION)
            );
        }
        let child = worker()?;
        let legacy = std::env::var_os("CAVEMAN_FIXTURE_LEGACY").is_some();
        ensure!(if legacy {
            status() == Status::LocalError
        } else if denied.is_some() {
            status() == Status::PortDenied
        } else {
            matches!(status(), Status::PortDenied | Status::PortBusy)
        });
        ensure!(!verified(old, child.0.id())?);
        ensure!(choose_if_busy(&old_profile, Status::InvalidBridge, child.0.id()).is_err());
        let note = super::super::apply_active(true)?;
        let live = client::load()?;
        ensure!(
            live.port != old
                && live.url == old_profile.url
                && live.key == old_profile.key
                && live.local_key == old_profile.local_key
        );
        ensure!(
            note.contains("Codex")
                && !note.contains(&old.to_string())
                && !note.contains("127.0.0.1")
        );
        ensure!(verified(live.port, child.0.id())? && verified(occupied, std::process::id())?);
        let contents = Zeroizing::new(fs::read_to_string(codex.join("config.toml"))?);
        ensure!(
            contents.contains(&format!("127.0.0.1:{}/v1", live.port))
                && contents.contains(&format!("127.0.0.1:{}/mcp", live.port))
        );
        ensure!(fs::read(claude.join("settings.json"))? == b"{}");
        ensure!(client::set_port_for(&live, old).is_err() && client::is_applied()?);
        ensure!(choose_if_busy(&live, Status::PortBusy, child.0.id()).is_err());
        ensure!(client::managed_codex_only()?);
        let failed = super::super::switch(true, || anyhow::bail!("simulated switch failure"));
        ensure!(failed.is_err() && client::managed_codex_only()?);
        ensure!(fs::read(claude.join("settings.json"))? == b"{}");
        client::restore()?;
        if empty_home {
            ensure!(!codex.join("config.toml").exists() && !codex.join("auth.json").exists());
            fs::write(codex.join("config.toml"), original)?;
        }
        ensure!(fs::read_to_string(codex.join("config.toml"))? == original);
        ensure!(client::set_port_for(&old_profile, old).is_err());
        super::super::apply_active(true)?;
        ensure!(client::load()?.port == live.port);
        client::restore()?;
        ensure!(fs::read_to_string(codex.join("config.toml"))? == original);
        let broken = "model = [\n";
        fs::write(codex.join("config.toml"), broken)?;
        ensure!(super::super::apply_active(true).is_err());
        ensure!(client::load()?.port == live.port && !client::is_applied()?);
        ensure!(fs::read_to_string(codex.join("config.toml"))? == broken);
        fs::write(codex.join("config.toml"), original)?;
        let blocked = denied.is_some();
        println!(
            "verified cold start={empty_home}, busy-port recovery, blocked={blocked}, invalid TOML preserved, no changes to Claude, same credential and gateway, restore and port reuse, legacy={legacy}"
        );
        drop(child);
        Ok(())
    })();
    client::restore()?;
    client::forget(&name)?;
    test
}
