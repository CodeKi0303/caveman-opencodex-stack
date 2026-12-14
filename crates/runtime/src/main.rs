//! Container PID 1. Fail the whole unit if one component exits.
mod mcp;
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OpenFlags};
use std::{
    env, fs,
    io::{Read, Write},
    path::Path,
    process::Stdio,
    time::Duration,
};
use tokio::{
    net::TcpStream,
    process::Command,
    task::JoinSet,
    time::{sleep, timeout},
};

fn expire(db: &mut Connection) -> Result<()> {
    db.busy_timeout(Duration::from_secs(2))?;
    let tx = db.transaction()?;
    // Unknown schema -> roll back. Never guess at columns or parse unrecognized timestamps.
    for (table, stamp) in [
        ("recoveries", "created_at"),
        ("typed_objects", "created_at"),
        ("expired_objects", "expired_at"),
    ] {
        tx.execute(
            &format!("DELETE FROM {table} WHERE julianday({stamp}) < julianday('now','-72 hours')"),
            [],
        )?;
    }
    tx.commit()?;
    Ok(())
}
async fn retention() {
    loop {
        sleep(Duration::from_secs(900)).await;
        let result = tokio::task::spawn_blocking(|| -> Result<()> {
            let path = Path::new("/state/caveman/ccr.db");
            if path.is_file() {
                expire(&mut Connection::open_with_flags(
                    path,
                    OpenFlags::SQLITE_OPEN_READ_WRITE,
                )?)?
            }
            Ok(())
        })
        .await;
        if !matches!(result, Ok(Ok(()))) {
            eprintln!("Recovery retention deferred");
        }
    }
}
fn callback_query(s: &str) -> Result<&str> {
    let query = s
        .strip_prefix("http://localhost:1455/auth/callback?")
        .or_else(|| s.strip_prefix("http://127.0.0.1:1455/auth/callback?"))
        .context("Expected a local Codex callback")?;
    ensure!(
        s.len() <= 8192 && s.bytes().all(|b| b.is_ascii_graphic() && b != b'#'),
        "Invalid callback"
    );
    let url = reqwest::Url::parse(s).map_err(|_| anyhow::anyhow!("Malformed callback"))?;
    for key in ["code", "state"] {
        let mut values = url.query_pairs().filter(|(k, _)| k == key);
        ensure!(
            values.next().is_some_and(|(_, value)| !value.is_empty()) && values.next().is_none(),
            "Missing or ambiguous callback parameters"
        );
    }
    Ok(query)
}
async fn callback() -> Result<()> {
    let mut input = String::new();
    std::io::stdin().take(8194).read_to_string(&mut input)?;
    let query = callback_query(input.trim_end_matches(['\r', '\n']))?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(45))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let local = "http://127.0.0.1:1455";
    let send = |url: String| client.get(url).header("host", "localhost:1455").send();
    let res = send(format!("{local}/auth/callback?{query}"))
        .await
        .map_err(|_| anyhow::anyhow!("Local login session unavailable"))?;
    if res.status().is_redirection() {
        let dest = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .context("Missing callback redirect")?;
        let base = reqwest::Url::parse("http://localhost:1455")?;
        let u = base
            .join(dest)
            .map_err(|_| anyhow::anyhow!("Invalid redirect"))?;
        ensure!(
            u.origin() == base.origin() && u.path() == "/success",
            "Unexpected login redirect"
        );
        let res = send(format!(
            "{local}{}",
            u.as_str()
                .strip_prefix("http://localhost:1455")
                .context("Invalid redirect host")?
        ))
        .await
        .map_err(|_| anyhow::anyhow!("Unable to finish local callback"))?;
        ensure!(res.status().is_success(), "Login did not complete");
    } else {
        ensure!(res.status().is_success(), "Login was rejected");
    }
    Ok(())
}
fn health_ports(gateway: &str, admin: &str) -> Result<Vec<u16>> {
    let mut ports = vec![8787, 10101, 8788, 10100];
    for bind in std::iter::once(gateway).chain((!admin.is_empty()).then_some(admin)) {
        let port = bind
            .parse::<std::net::SocketAddr>()
            .context("invalid listener address")?
            .port();
        ensure!(
            port != 0 && !ports.contains(&port),
            "overlapping service ports"
        );
        ports.push(port);
    }
    Ok(ports)
}

#[test]
fn health_tracks_dynamic_and_legacy_listeners() {
    assert_eq!(
        health_ports("0.0.0.0:18789", "0.0.0.0:21000").unwrap(),
        [8787, 10101, 8788, 10100, 18789, 21000]
    );
    assert_eq!(
        health_ports("0.0.0.0:8080", "").unwrap(),
        [8787, 10101, 8788, 10100, 8080]
    );
    assert!(
        health_ports("0.0.0.0:8080", "0.0.0.0:8443")
            .unwrap()
            .contains(&8443)
    );
    for bad in ["0.0.0.0:0", "invalid", "0.0.0.0:10100", "0.0.0.0:18789"] {
        assert!(health_ports("0.0.0.0:18789", bad).is_err());
    }
}

async fn health() -> Result<()> {
    let gateway = env::var("GATEWAY_BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let admin = env::var("ADMIN_BIND").unwrap_or_default();
    for port in health_ports(&gateway, &admin)? {
        timeout(
            Duration::from_secs(1),
            TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)),
        )
        .await??;
    }
    Ok(())
}
fn setup() -> Result<()> {
    for dir in ["codex", "opencodex", "caveman", "catalog"] {
        fs::create_dir_all(format!("/state/{dir}"))?;
    }
    let config = Path::new("/state/codex/config.toml");
    if !config.try_exists()? {
        fs::File::create_new(config)?.write_all(b"openai_base_url = \"http://127.0.0.1:10101/v1\"\ncli_auth_credentials_store = \"file\"\n")?;
    }
    let mut pem = fs::read("/etc/ssl/certs/ca-certificates.crt")?;
    for entry in fs::read_dir("/certs")? {
        let path = entry?.path();
        if path.file_name().and_then(|v| v.to_str()) != Some("server.crt")
            && matches!(
                path.extension().and_then(|v| v.to_str()),
                Some("crt" | "pem")
            )
            && !path.is_symlink()
        {
            pem.push(b'\n');
            pem.extend(fs::read(path)?);
        }
    }
    fs::write("/state/company-ca-bundle.pem", pem)?;
    Ok(())
}
async fn supervise() -> Result<()> {
    setup()?;
    let mut services = JoinSet::new();
    let no_proxy = format!(
        "localhost,127.0.0.1,::1,{},{}",
        env::var("NO_PROXY").unwrap_or_default(),
        env::var("no_proxy").unwrap_or_default()
    );
    let max = env::var("MAX_REQUEST_BYTES").unwrap_or_else(|_| "536870912".into());
    let mut pids = Vec::new();
    for (name, bin, args) in [
        (
            "OpenCodex",
            "/app/node_modules/.bin/bun",
            &["/app/src/opencodex.ts"][..],
        ),
        ("Caveman", "/opt/caveman/bin/caveman-proxy", &[][..]),
        ("Gateway", "/app/caveman-gateway", &[][..]),
    ] {
        let mut child = Command::new(bin)
            .args(args)
            .env("NO_PROXY", &no_proxy)
            .env("no_proxy", &no_proxy)
            .env("CAVE_MAX_REQUEST_BYTES", &max)
            .env("NODE_EXTRA_CA_CERTS", "/state/company-ca-bundle.pem")
            .env("SSL_CERT_FILE", "/state/company-ca-bundle.pem")
            .env("CURL_CA_BUNDLE", "/state/company-ca-bundle.pem")
            .env("DO_NOT_TRACK", "1")
            .env("OCX_TELEMETRY", "0")
            .env("CAVEMAN_TELEMETRY", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("Cannot start {name}"))?;
        pids.push(child.id().context("Child did not start")?);
        services.spawn(async move {
            let _ = child.wait().await;
            name
        });
    }
    services.spawn(async {
        let _ = mcp::serve().await;
        "MCP"
    });
    tokio::spawn(retention());
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    #[cfg(unix)]
    tokio::select! {
        _=term.recv()=>{},
        _=tokio::signal::ctrl_c()=>{},
        result=services.join_next()=>bail!("{} stopped",result.context("Service missing")??)
    }
    #[cfg(unix)]
    for pid in pids {
        // Only live child IDs are tracked. PID 1 runs in an isolated Podman PID namespace.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
    }
    let _ = timeout(Duration::from_secs(6), async {
        for _ in 0..3 {
            services.join_next().await;
        }
    })
    .await;
    Ok(())
}
fn main() -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async {
            match env::args().nth(1).as_deref() {
                None => supervise().await,
                Some("health") => health().await,
                Some("callback") => callback().await,
                _ => bail!("Expected health or callback"),
            }
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_only_accepts_local_login() {
        let base = "http://localhost:1455/auth/callback?code=a&state=b";
        assert!(callback_query(base).is_ok());
        for s in [
            format!("{base}&code=b"),
            format!("{base}#fragment"),
            base.replace("localhost", "example.org"),
            base.replace("1455", "443"),
            base.replace("state=", "other="),
        ] {
            assert!(callback_query(&s).is_err());
        }
    }
    #[test]
    fn retention_is_atomic_and_preserves_unknown_dates() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE recoveries(created_at TEXT); INSERT INTO recoveries VALUES(datetime('now','-4 days')),(datetime('now','-1 hour')),('unknown');").unwrap();
        assert!(expire(&mut db).is_err());
        let count = |c: &Connection| {
            c.query_row("SELECT count(*) FROM recoveries", [], |r| {
                r.get::<_, u32>(0)
            })
            .unwrap()
        };
        assert_eq!(count(&db), 3);
        db.execute_batch("CREATE TABLE typed_objects(created_at TEXT); CREATE TABLE expired_objects(expired_at TEXT);").unwrap();
        expire(&mut db).unwrap();
        assert_eq!(count(&db), 2);
    }
}
