use super::*;
const SYNTHETIC_STATE: &str = "fixture-only-test-state-123456";
fn request(callback: &str) -> String {
    let mut url = Url::parse(AUTH.trim_end_matches('?')).unwrap();
    url.query_pairs_mut()
        .append_pair("redirect_uri", callback)
        .append_pair("response_type", "code")
        .append_pair("client_id", "test-client")
        .append_pair("code_challenge", &"x".repeat(43))
        .append_pair("code_challenge_method", "S256")
        .append_pair("state", SYNTHETIC_STATE);
    url.into()
}
fn fixture(raw: &str) -> Option<Authorization> {
    checked_authorization(raw, &format!("{:x}", Sha256::digest(b"test-client")))
}
fn http(host: &str, path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n")
}
fn response(expected: &Authorization) -> String {
    http(
        expected.host,
        &format!(
            "/auth/callback?code=test%2Bvalue&state={}&scope=discarded",
            expected.state.as_str()
        ),
    )
}
#[test]
fn accepts_only_pinned_browser_authorization_requests() {
    for callback in [CALLBACK, IPV4_CALLBACK] {
        let valid = request(callback);
        assert!(fixture(&valid).is_some());
        assert!(authorization_state(&valid).is_none());
        for bad in [
            valid.replace("auth.openai.com", "auth.openai.com.invalid"),
            valid.replace("https:", "http:"),
            valid.replace("test-client", "unexpected"),
            valid.replace("S256", "plain"),
            valid.replace("response_type=code", "response_type=token"),
            valid.replace(SYNTHETIC_STATE, "short"),
            format!("{valid}&state=another"),
            format!("{valid}&code=invalid"),
            format!("{valid}&client_secret=invalid"),
            format!("{valid}#test"),
            format!("{valid}\n"),
        ] {
            assert!(fixture(&bad).is_none());
        }
    }
    for bad in [
        "http://[::1]:1455/auth/callback",
        "http://localhost:1234/auth/callback",
        "http://localhost:1455/other",
        "https://example.invalid/auth/callback",
    ] {
        assert!(fixture(&request(bad)).is_none())
    }
}
#[test]
fn binds_the_callback_host_and_state_and_never_forwards_other_parameters() {
    for (same, other) in [(CALLBACK, IPV4_CALLBACK), (IPV4_CALLBACK, CALLBACK)] {
        let context = fixture(&request(same)).unwrap();
        let raw = response(&context);
        let Some(Return::Code(approved)) = parse_return(&raw, &context) else {
            panic!("rejected matching flow")
        };
        assert!(approved.starts_with(same));
        let clean = Url::parse(approved.as_str()).unwrap();
        assert!(
            clean.query_pairs().count() == 2
                && single(&clean, "code").unwrap().as_str() == "test+value"
        );
        assert!(parse_return(&raw, &fixture(&request(other)).unwrap()).is_none());
        let declined = raw.replace("code=test%2Bvalue", "error=access_denied");
        assert!(matches!(
            parse_return(&declined, &context),
            Some(Return::Denied)
        ));
        for bad in [
            raw.replace(SYNTHETIC_STATE, "wrong"),
            raw.replace("code=test%2Bvalue", "code="),
            raw.replace("scope=discarded", "%63ode=twice"),
            raw.replace("scope=discarded", "state=twice"),
            raw.replace("GET ", "POST "),
            raw.replace("callback?", "callback.bad?"),
            raw.replace(context.host, "example.invalid"),
            raw.replace("Host:", "Origin: https://example.invalid\r\nHost:"),
            raw.replace("Host:", "Host: localhost:1455\r\nHost:"),
            raw.replace("scope=discarded", "error=denied"),
            raw.replace("scope=discarded", "access_token=bad"),
        ] {
            assert!(parse_return(&bad, &context).is_none())
        }
    }
}
#[test]
fn local_response_is_static_no_store_and_clears_the_query() {
    let redirect = std::str::from_utf8(CLEAN_REDIRECT).unwrap();
    assert!(redirect.contains("Location: /auth/complete\r\n"));
    assert!(redirect.contains("Content-Length: 0") && !redirect.contains('?'));
    assert!(redirect.split_once("\r\n\r\n").unwrap().1.is_empty());
    assert!(redirect.contains("Referrer-Policy: no-referrer"));
    for result in [true, false] {
        let response = browser_page(result);
        let (header, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(header.contains("Cache-Control: no-store, no-transform"));
        assert!(header.contains("Referrer-Policy: no-referrer"));
        assert!(header.contains(&format!("Content-Length: {}", body.len())));
        assert!(!body.contains("<script"));
        assert!(!body.contains("http") && !body.contains("callback?") && !body.contains("state="));
    }
}
#[test]
fn receiver_is_exclusive_loopback_only_and_does_not_echo_input() {
    let sockets = localhost(0).unwrap();
    let addr = sockets[0].local_addr().unwrap();
    assert!(
        sockets
            .iter()
            .all(|s| s.local_addr().unwrap().ip().is_loopback())
    );
    assert!(localhost(addr.port()).is_err());
    for listener in &sockets {
        let address = listener.local_addr().unwrap();
        let expected = fixture(&request(CALLBACK)).unwrap();
        let bytes = response(&expected);
        let browser = thread::spawn(move || {
            let mut browser = TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
            browser
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            browser.write_all(bytes.as_bytes()).unwrap();
            let mut reply = String::new();
            browser.read_to_string(&mut reply).unwrap();
            assert!(
                reply.starts_with("HTTP/1.1 303") && reply.contains("Location: /auth/complete\r\n"),
                "HTTP success missing. Size={}, IPv4={}",
                reply.len(),
                address.is_ipv4()
            );
            assert!(
                reply
                    .to_ascii_lowercase()
                    .contains("cache-control: no-store")
            );
            assert!(
                !reply.contains(SYNTHETIC_STATE) && !reply.contains("test%2Bvalue"),
                "Unexpected reflected fixture, IPv4={}, bytes={}, state index={:?}, value index={:?}, page={}, no-referrer={}, headers end={:?}",
                address.is_ipv4(),
                reply.len(),
                reply.find(SYNTHETIC_STATE),
                reply.find("test%2Bvalue"),
                reply.contains("<title>Caveman</title>"),
                reply.contains("no-referrer"),
                reply.find("\r\n\r\n")
            );
        });
        let now = Instant::now();
        let mut stream = loop {
            if let Ok((client, _)) = listener.accept() {
                break client;
            }
            assert!(now.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        };
        assert!(matches!(
            receive_request(&mut stream, &expected),
            Ok(Some(Return::Code(_)))
        ));
        drop(stream);
        browser.join().unwrap();
    }
    drop(sockets);
    assert!(localhost(addr.port()).is_ok());
}

#[test]
#[ignore = "uses a temporary headless Chromium profile and the real local OAuth port, no provider"]
fn isolated_browser_roundtrip() -> Result<()> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    ensure!(std::env::var("CAVEMAN_UI_CHECK").as_deref() == Ok("empty-local-profile"));
    let chrome =
        std::env::var_os("CHROME_PATH").context("Isolated browser test requires Chrome")?;
    for callback in [CALLBACK, IPV4_CALLBACK] {
        let sockets = localhost(1455)?;
        let expected = fixture(&request(callback)).unwrap();
        let profile = tempfile::tempdir()?;
        let mut browser = std::process::Command::new(&chrome)
            .args([
                "--headless",
                "--no-first-run",
                "--disable-background-networking",
                "--no-default-browser-check",
                "--disable-sync",
                "--disable-extensions",
                "--no-proxy-server",
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE localhost, EXCLUDE 127.0.0.1",
                "--dump-dom",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg(format!(
                "{callback}?code=fixture&state={SYNTHETIC_STATE}&scope=extra"
            ))
            .stdout(Stdio::piped())
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let mut seen = false;
        let mut connections = 0;
        let mut received = 0;
        let mut errors = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(15) {
            if browser.try_wait()?.is_some() {
                break;
            }
            for listener in &sockets {
                if let Ok((mut socket, _)) = listener.accept() {
                    connections += 1;
                    let answer = receive_request(&mut socket, &expected);
                    if answer.is_ok() {
                        received += 1;
                    } else {
                        errors += 1;
                    }
                    let Ok(Some(Return::Code(value))) = answer else {
                        continue;
                    };
                    ensure!(value.starts_with(callback) && !value.contains("scope"));
                    drop(socket);
                    seen = finish_tab(&sockets, expected.host, true);
                }
            }
            thread::sleep(Duration::from_millis(15));
        }
        if browser.try_wait()?.is_none() {
            let _ = browser.kill();
        }
        let result = browser.wait_with_output()?;
        let body = String::from_utf8_lossy(&result.stdout);
        ensure!(
            seen && result.status.success() && body.contains("<title>Caveman</title>"),
            "Synthetic browser callback did not complete (IPv4 literal={}, sockets={connections}, parsed={received}, errors={errors}, seen={seen}, browser={}, bytes={}, title={}, invalid={}, net_error={}, denied={}, obscured={})",
            callback == IPV4_CALLBACK,
            result.status.success(),
            body.len(),
            body.contains("<title>Caveman</title>"),
            body.contains("is not the current"),
            body.contains("ERR_"),
            body.contains("denied"),
            body.contains("fixture")
        );
        ensure!(
            !body.contains(SYNTHETIC_STATE) && !body.contains("code=fixture"),
            "Unexpected dynamic response (IPv4 literal={}, size={}, marker={:?}, code index={:?}, head end={:?}, body end={:?}, scripts={}, frames={}, hrefs={}, title count={})",
            callback == IPV4_CALLBACK,
            body.len(),
            body.find(SYNTHETIC_STATE),
            body.find("code=fixture"),
            body.find("</head>"),
            body.find("</body>"),
            body.matches("<script").count(),
            body.matches("<iframe").count(),
            body.matches("href=").count(),
            body.matches("<title>").count()
        );
    }
    Ok(())
}

/// The opt-in harness uses a disposable, egress-disabled Pod. It cancels
/// the two real challenges without opening a browser or storing credentials.
#[test]
#[ignore = "requires a user-approved isolated Ubuntu-24.04 fixture with networking disabled"]
fn private_channel_compatibility() -> Result<()> {
    let path = std::env::var("CAVEMAN_ISOLATED_OAUTH_LAB")?;
    ensure!(
        path.strip_prefix("/tmp/cvm-oa.")
            .is_some_and(|s| s.len() == 9 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    );
    for mode in ["pool-login", "browser-login"] {
        let mut command = super::super::wsl_program()?;
        let child = command
            .args([
                "-d",
                "Ubuntu-24.04",
                "--cd",
                &path,
                "--exec",
                "./bin/oauth-fixture",
                mode,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut channel = Pipe::new(child)?;
        let mut first = channel.read(50)?;
        ensure!(
            first["step"] == "authorize",
            "No approval request for {mode}"
        );
        let Value::String(url) = first["url"].take() else {
            anyhow::bail!("no URL")
        };
        let context =
            authorization_state(&Zeroizing::new(url)).context("Approval request rejected")?;
        assert!(matches!(
            parse_return(&response(&context), &context),
            Some(Return::Code(_))
        ));
        channel.submit("cancel")?;
        let end = channel.read(20)?;
        ensure!(
            end["ok"] == false && end["code"] == "cancelled",
            "Cancellation unconfirmed"
        );
    }
    Ok(())
}
