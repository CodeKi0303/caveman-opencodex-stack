//! A paid inference is always a separate, explicitly confirmed operation.
//! Use an isolated probe bridge bound to the exact TLS identity being tested.
use super::*;
use crate::{
    dashboard,
    network::{self, Report},
};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use caveman_transport::{Bridge, BridgeConfig};
use rand::{Rng, RngCore, rngs::OsRng};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::{Arc, atomic::AtomicU16},
    time::Instant,
};
use zeroize::Zeroize;

fn invalid() -> &'static str {
    t(
        "선택한 Pod의 인증서 또는 연결 방식이 달라졌습니다. 다시 검사하세요.",
        "Pod identity or authentication changed. Run the connection check again.",
    )
}

fn profile_for(r: &Report) -> Result<Option<client::Profile>> {
    ensure!(
        r.gateway.online()
            && r.pod.active
            && !r.certificate.is_empty()
            && r.pod.fingerprint.as_deref().is_some_and(
                |fp| fp.eq_ignore_ascii_case(&format!("{:x}", Sha256::digest(&r.certificate)))
            ),
        "{}",
        invalid()
    );
    if let Ok(p) = client::load()
        && p.url == r.pod.endpoint()
    {
        ensure!(
            dashboard::cert_hash(&p.ca_pem)? == STANDARD.encode(Sha256::digest(&r.certificate))
                && (p.mode == "forward") == r.pod.forward,
            "{}",
            invalid()
        );
        return Ok(Some(p));
    }
    ensure!(
        r.same_source,
        "{}",
        t(
            "대상 Pod에 연결할 장치 파일을 먼저 가져오세요.",
            "Import a device profile for this Pod first."
        )
    );
    Ok(None)
}

fn authorize(h: HWND, url: &str, forward: bool, temporary: bool) -> bool {
    let scope = if temporary {
        t(
            "이 PC에만 유효한 일회용 검사 권한을 만듭니다. (최대 2분)",
            "Create a one-request test grant for this PC (up to 2 minutes).",
        )
    } else {
        t(
            "현재 기기의 연결 권한을 사용합니다.",
            "Use this PC's registered device access.",
        )
    };
    let account = if forward {
        t(
            "이 PC의 Codex 계정 인증 정보가 이 Pod로 전달됩니다.",
            "This PC's Codex account credentials will be forwarded to this Pod.",
        )
    } else {
        t(
            "Pod의 서버 계정을 사용합니다.",
            "The Pod's server account will be used.",
        )
    };
    confirm(
        h,
        &format!(
            "{}\n\n{url}\n{scope}\n{account}\n\n{}",
            t(
                "실제 Codex 요청을 한 번 보낼까요?",
                "Send one live Codex request?"
            ),
            t(
                "짧은 계산 문제를 보내고 정답을 확인합니다. 모델 사용량 또는 비용이 발생할 수 있습니다. 현재 앱 설정은 변경하지 않습니다.",
                "A short arithmetic test verifies the answer. Model usage or charges may apply. App settings are preserved."
            )
        ),
    )
}

pub(super) fn active(h: HWND) -> Result<()> {
    let p = client::load()?;
    win_cli::diagnostic_binary()?;
    if !authorize(h, &p.url, p.mode == "forward", false) {
        return Ok(());
    }
    task(
        h,
        t(
            "실제 Codex 응답을 확인하고 있습니다.",
            "Checking a live Codex response.",
        ),
        move || {
            let live = client::load()?;
            ensure!(
                p.name == live.name
                    && p.url == live.url
                    && p.key == live.key
                    && p.mode == live.mode,
                "{}",
                invalid()
            );
            Ok((execute(p)?, Next::Stay))
        },
    );
    Ok(())
}

pub(super) fn selected(h: HWND, target: setup::Target, r: Report) -> Result<()> {
    win_cli::diagnostic_binary()?;
    let existing = profile_for(&r)?;
    if !authorize(h, &r.pod.endpoint(), r.pod.forward, existing.is_none()) {
        return Ok(());
    }
    task(
        h,
        t(
            "선택한 Pod를 통해 실제 Codex 응답을 확인합니다.",
            "Testing the selected Pod with Codex.",
        ),
        move || Ok((verify_selected(target, r, existing)?, Next::Stay)),
    );
    Ok(())
}

fn verify_selected(
    target: setup::Target,
    r: Report,
    existing: Option<client::Profile>,
) -> Result<String> {
    if let Some(p) = existing {
        let current = profile_for(&r)?.context(invalid())?;
        ensure!(p.key == current.key, "{}", invalid());
        return execute(p);
    }
    let mut raw = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(raw.as_mut());
    let key = Zeroizing::new(format!("cvcheck1_{}", URL_SAFE_NO_PAD.encode(raw.as_ref())));
    let digest: [u8; 32] = Sha256::digest(key.as_bytes()).into();
    let mut pem = "-----BEGIN CERTIFICATE-----\n".to_owned();
    let base = STANDARD.encode(&r.certificate);
    for chunk in base.as_bytes().chunks(64) {
        pem.push_str(std::str::from_utf8(chunk)?);
        pem.push('\n')
    }
    pem.push_str("-----END CERTIFICATE-----\n");
    network::lease(&target.host, &target.owner, &r, digest, true)?;
    let profile = client::Profile {
        name: "probe".into(),
        url: r.pod.endpoint(),
        ca_pem: pem,
        key: key.to_string(),
        mode: if r.pod.forward { "forward" } else { "server" }.into(),
        compression: true,
        local_key: String::new(),
        admin_key: None,
        admin_port: None,
        port: 18788,
    };
    let result = execute(profile);
    let cleanup = network::lease(&target.host, &target.owner, &r, digest, false);
    if cleanup.is_err() {
        anyhow::bail!(
            "{}",
            t(
                "일회용 권한의 정리를 확인하지 못했습니다. 2분 이내 만료됩니다. 다시 검사하세요.",
                "Could not confirm test-grant cleanup. It expires within two minutes. Check again."
            )
        )
    }
    result
}

fn choose(catalog: &Value, preference: Option<&str>) -> Result<String> {
    let rows = catalog["models"].as_array().context("Invalid catalog")?;
    let mut choices = rows
        .iter()
        .filter(|r| {
            !matches!(r["visibility"].as_str(), Some("hide" | "hidden"))
                && r["supported_in_api"] != false
        })
        .filter_map(|r| r["slug"].as_str())
        .filter(|m| caveman_transport::valid_model_slug(m));
    let first = choices.next().context(t(
        "사용 가능한 모델이 없습니다. 모델 카탈로그를 확인하세요.",
        "No visible model is available. Check the catalog.",
    ))?;
    Ok(preference
        .filter(|m| *m == first || choices.any(|v| v == *m))
        .unwrap_or(first)
        .to_owned())
}

fn execute(mut p: client::Profile) -> Result<String> {
    let result = run_once(&p);
    p.key.zeroize();
    p.local_key.zeroize();
    p.admin_key.zeroize();
    result
}

fn run_once(p: &client::Profile) -> Result<String> {
    let cli = win_cli::diagnostic_binary()?;
    let folder = tempfile::Builder::new()
        .prefix("caveman-check-")
        .tempdir()?;
    let config=client::diagnostic_catalog(p).map_err(|_|anyhow::anyhow!(t(
        "모델 목록을 받지 못했습니다. 기기 권한과 서버 버전을 확인하세요. 구버전 서버는 장치 파일을 먼저 가져오세요.",
        "Catalog unavailable. Check device access and gateway version. Older servers need a registered device first.")))?;
    let model = choose(&config, client::diagnostic_model().as_deref())?;
    let path = folder.path().join("catalog.json");
    fs::write(&path, serde_json::to_vec(&config)?)?;
    let mut cfg = BridgeConfig::new(&p.url, &p.key).map_err(|_| anyhow::anyhow!(invalid()))?;
    cfg.ca_pem = Some(p.ca_pem.as_bytes().to_vec());
    cfg.server_auth = p.mode == "server";
    cfg.compression = p.compression;
    let bridge = Bridge::new(cfg).map_err(|_| anyhow::anyhow!(invalid()))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind((
        std::net::Ipv4Addr::LOCALHOST,
        0,
    )))?;
    let port = listener.local_addr()?.port();
    let code = Arc::new(AtomicU16::new(0));
    let (stop, done) = tokio::sync::oneshot::channel::<()>();
    let nonce = format!("cvtest{:032x}", OsRng.r#gen::<u128>());
    let expected = code.clone();
    let marker = nonce.clone();
    let task = runtime.spawn(async move {
        bridge
            .serve_check(listener, marker, expected, async {
                let _ = done.await;
            })
            .await
    });
    let left = OsRng.gen_range(110u32..680);
    let right = OsRng.gen_range(102u32..280);
    let input = format!(
        "Check identifier {nonce}. Compute {left} plus {right}. Reply only with the three decimal digits of the sum. No tools, commentary, or files.\n"
    );
    let now = Instant::now();
    let command = command_for(&cli, &path, &model, port, p.mode == "forward")?;
    let result = invoke(command, input.as_bytes());
    let elapsed = now.elapsed().as_secs_f32();
    let _ = stop.send(());
    let _ = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), task).await });
    runtime.shutdown_timeout(Duration::from_secs(1));
    let status = code.load(Ordering::SeqCst);
    let (success, output) = result?;
    validate(success, status, &output, &(left + right).to_string())?;
    Ok(format!(
        "{}   ·   HTTP {status}   ·   {elapsed:.2} s\r\n{model}    ·    {}    ·    {}",
        t("Codex 응답 정상 · 정답 확인", "Codex response verified"),
        p.url,
        if p.compression {
            t("압축 켜짐", "Compression on")
        } else {
            t("압축 꺼짐", "Compression off")
        }
    ))
}

fn command_for(cli: &Path, path: &Path, model: &str, port: u16, forward: bool) -> Result<Command> {
    ensure!(
        caveman_transport::valid_model_slug(model) && port >= 1024,
        "Invalid diagnostic model"
    );
    let dir = path.parent().context("Temporary folder unavailable")?;
    let mut command = Command::new(cli);
    command
        .creation_flags(CREATE_NO_WINDOW)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if upper.starts_with("CODEX_") && upper != "CODEX_HOME"
            || upper.starts_with("OTEL_")
            || upper.starts_with("CAVEMAN_")
            || upper.starts_with("OPENAI_") && upper != "OPENAI_API_KEY"
            || matches!(
                upper.as_str(),
                "GITHUB_TOKEN" | "GH_TOKEN" | "ANTHROPIC_API_KEY"
            )
        {
            command.env_remove(name);
        }
    }
    command
        .env("NO_PROXY", "localhost,127.0.0.1")
        .env("RUST_LOG", "off")
        .env("DO_NOT_TRACK", "1")
        .env("OTEL_SDK_DISABLED", "true")
        .env("NO_COLOR", "1");
    command
        .args([
            "exec",
            "--ignore-user-config",
            "--ephemeral",
            "--json",
            "--sandbox",
            "read-only",
            "--skip-git-repo-check",
            "--cd",
        ])
        .arg(dir)
        .args(["--model", model]);
    let url = format!("http://127.0.0.1:{port}/v1");
    let mut options = vec![
        format!(
            "model_catalog_json={}",
            serde_json::to_string(&path.to_string_lossy().replace('\\', "/"))?
        ),
        format!(
            "log_dir={}",
            serde_json::to_string(&dir.to_string_lossy().replace('\\', "/"))?
        ),
        "model_reasoning_effort=\"low\"".into(),
        "history.persistence=\"none\"".into(),
        "features.enable_request_compression=false".into(),
        "features.apps=false".into(),
        "project_doc_max_bytes=0".into(),
        "analytics.enabled=false".into(),
    ];
    if forward {
        options.push("model_provider=\"openai\"".into());
        options.push(format!("openai_base_url=\"{url}\""));
    } else {
        command.env_remove("OPENAI_API_KEY");
        options.extend([
            "model_provider=\"caveman_check\"".into(),
            "model_providers.caveman_check.name=\"Caveman test\"".into(),
            format!("model_providers.caveman_check.base_url=\"{url}\""),
            "model_providers.caveman_check.wire_api=\"responses\"".into(),
            "model_providers.caveman_check.requires_openai_auth=false".into(),
            "model_providers.caveman_check.request_max_retries=0".into(),
        ]);
    }
    for opt in options {
        command.arg("-c").arg(opt);
    }
    command.arg("-");
    Ok(command)
}

fn invoke(mut cmd: Command, input: &[u8]) -> Result<(bool, Zeroizing<Vec<u8>>)> {
    let mut child = cmd.spawn().context(t(
        "Codex CLI를 시작할 수 없습니다.",
        "Could not start Codex CLI.",
    ))?;
    let output = child.stdout.take().context("Codex output pipe")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut data = Zeroizing::new(Vec::new());
        let result = output.take(2 * 1024 * 1024 + 1).read_to_end(&mut data);
        let _ = tx.send(result.map(|_| data));
    });
    if child
        .stdin
        .take()
        .context("Codex input pipe")?
        .write_all(input)
        .is_err()
    {
        let _ = child.kill();
        let _ = child.wait();
        anyhow::bail!(
            "{}",
            t(
                "Codex 입력 실패. CLI 버전을 확인하세요.",
                "Codex input failed. Check the CLI version."
            )
        )
    }
    let deadline = Instant::now() + Duration::from_secs(80);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!(
                "{}",
                t(
                    "Codex 응답 시간 초과(80초). Pod 외부 통신과 모델 상태를 확인하세요.",
                    "Codex timed out after 80 seconds. Check Pod egress and model health."
                )
            )
        }
        std::thread::sleep(Duration::from_millis(80));
    };
    let data = rx
        .recv_timeout(Duration::from_secs(2))
        .context("No CLI output")??;
    ensure!(data.len() <= 2 * 1024 * 1024, "Codex output limit");
    Ok((status.success(), data))
}

fn validate(success: bool, http: u16, raw: &[u8], answer: &str) -> Result<()> {
    let mut matched = false;
    let mut finished = false;
    let mut failed = false;
    let mut login = false;
    for line in raw.split(|b| *b == b'\n') {
        let Ok(event) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        match event["type"].as_str() {
            Some("item.completed") if event["item"]["type"] == "agent_message" => {
                matched = event["item"]["text"]
                    .as_str()
                    .is_some_and(|x| x.trim() == answer)
            }
            Some("turn.completed") => finished = true,
            Some("turn.failed") => {
                failed = true;
                let message = event["error"]["message"]
                    .as_str()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                login = message.contains("login")
                    || message.contains("unauthorized")
                    || message.contains("sign in");
            }
            _ => (),
        }
    }
    if http == 401 || http == 403 || login {
        anyhow::bail!(
            "{}",
            t(
                "인증 실패. 장치 권한과 로그인 상태를 확인하세요. 앱 인증 전달은 이 PC의 Codex 로그인이 필요합니다.",
                "Authentication failed. Check device access and the sign-in on the PC or Pod."
            )
        )
    }
    if http == 429 {
        anyhow::bail!(
            "{}",
            t(
                "모델 사용량 또는 요청 한도를 확인하세요. (429)",
                "Check model or rate limits (429)."
            )
        )
    }
    if http == 0 {
        anyhow::bail!(
            "{}",
            t(
                "CLI에서 이 Pod로 요청을 보내지 못했습니다. Codex 설치, 로그인과 모델 지원을 확인하세요.",
                "No request reached this Pod. Check CLI version, login and model support."
            )
        )
    }
    if !(200..300).contains(&http) {
        anyhow::bail!(
            "HTTP {http} · {}",
            t(
                "Pod 외부 DNS·HTTPS 또는 모델 제공자 상태를 확인하세요.",
                "Check outbound DNS / HTTPS and provider availability."
            )
        )
    }
    ensure!(
        success && finished && !failed,
        "{}",
        t(
            "모델이 응답을 완료하지 못했습니다. 로그인과 모델 상태를 확인하세요.",
            "The model did not finish. Check login and model availability."
        )
    );
    ensure!(
        matched,
        "{}",
        t(
            "응답을 받았으나 계산 결과가 일치하지 않았습니다.",
            "An answer arrived but did not match the expected value."
        )
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn require_verified_correct_final_answer() {
        let good=b"{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"501\"}}\n{\"type\":\"turn.completed\"}";
        assert!(validate(true, 200, good, "501").is_ok());
        for code in [0, 401, 403, 429, 502, u16::MAX] {
            assert!(validate(true, code, good, "501").is_err());
        }
        assert!(validate(false, 200, good, "501").is_err());
        assert!(validate(true, 200, good, "502").is_err());
        assert!(validate(true, 200, b"{\"type\":\"turn.completed\"}", "501").is_err());
        assert!(validate(true, 200, b"{\"type\":\"turn.failed\"}", "501").is_err());
    }
    #[test]
    fn model_must_be_available() {
        let rows = serde_json::json!({"models":[{"slug":"gone","visibility":"hidden"},{"slug":"base"},{"slug":"selected"}]});
        assert_eq!(choose(&rows, Some("gone")).unwrap(), "base");
        assert_eq!(choose(&rows, Some("selected")).unwrap(), "selected");
        assert!(choose(&serde_json::json!({"models":[]}), None).is_err());
    }
    #[test]
    #[ignore = "one explicitly approved real Codex request using the Windows profile"]
    fn active_codex_request() -> Result<()> {
        ensure!(
            std::env::var("CAVEMAN_LIVE_CHECK").ok().as_deref() == Some("explicit-one-request")
        );
        let message = execute(client::load()?)?;
        ensure!(message.contains("HTTP 200"));
        println!("active_profile_verified=true");
        Ok(())
    }
}

#[cfg(test)]
mod isolated_pod {
    use super::*;
    use crate::{image, network::Change, ssh};

    #[test]
    #[ignore = "one real request with the active profile and temporary per-Pod firewall approval"]
    fn existing_profile_reversible_test() -> Result<()> {
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let owner = std::env::var("CAVEMAN_TEST_OWNER")?;
        let name = std::env::var("CAVEMAN_TEST_POD")?;
        ensure!(
            std::env::var("CAVEMAN_CHECK_APPROVAL")?
                == format!("verify-then-remove/{host}/{owner}/{name}")
        );
        let target = setup::Target { host, owner };
        let pod = ssh::pods(&target.host, &target.owner)?
            .into_iter()
            .find(|p| p.name == name && p.active)
            .context("Missing test Pod")?;
        let report = check(&target, &pod, Change::Check, None)?;
        let p = profile_for(&report)?.context("Select the registered device first")?;
        ensure!(report.outbound.owned == 0 && report.outbound.can_apply && report.gateway.online());
        let active = check(
            &target,
            &pod,
            Change::AllowOutbound(report.outbound.review),
            Some(report.source),
        )?;
        let result = execute(p);
        let previous = check(
            &target,
            &pod,
            Change::RevokeOutbound(active.outbound.review),
            Some(report.source),
        )?;
        ensure!(
            previous.outbound.owned == 0
                && previous.gateway.online()
                && previous.can_revoke == report.can_revoke,
            "Unexpected network changes after cleanup"
        );
        ensure!(result?.contains("HTTP 200"), "No validated answer");
        println!("CHECK_E2E registered_profile_verified=true temporary_egress_removed=true");
        Ok(())
    }

    fn check(
        target: &setup::Target,
        pod: &ssh::Pod,
        change: Change,
        source: Option<std::net::Ipv4Addr>,
    ) -> Result<Report> {
        network::run(&target.host, &target.owner, pod, change, source)
    }
    fn exercise(target: &setup::Target, pod: &ssh::Pod) -> Result<()> {
        let mut state = check(target, pod, Change::Check, None)?;
        let ip = state.source;
        ensure!(
            profile_for_candidate(&state),
            "Unexpected production profile match"
        );
        println!(
            "CHECK_E2E initial gateway={:?} external={} policy={} nameservers={} destinations={}",
            state.gateway.state,
            state.outbound.state,
            state.outbound.policy,
            state.outbound.dns.len(),
            state.outbound.https.len()
        );
        if !state.gateway.online() {
            ensure!(state.can_offer(false), "No matched inbound rule plan");
            state = check(target, pod, Change::AllowGateway, Some(ip))?;
        }
        ensure!(
            state.gateway.online() && state.admin.is_none(),
            "Cold gateway unreachable"
        );
        ensure!(
            state.outbound.can_apply && state.outbound.owned == 0,
            "Expected an isolated, blocked Pod"
        );
        let next = Change::AllowOutbound(state.outbound.review);
        state = check(target, pod, next, Some(ip))?;
        ensure!(
            state.outbound.reachable() && state.outbound.owned > 0 && state.gateway.online(),
            "Egress unverified"
        );
        ensure!(profile_for(&state)?.is_none(), "Unexpected saved profile");
        println!(
            "CHECK_E2E tls_ok=true rules={} cold_grant=true",
            state.outbound.owned
        );
        let result = verify_selected(target.clone(), state.clone(), None);
        let revoke = check(
            target,
            pod,
            Change::RevokeOutbound(state.outbound.review),
            Some(ip),
        );
        if let Ok(ref reply) = revoke {
            ensure!(
                reply.outbound.owned == 0 && reply.gateway.online(),
                "Incorrect revoke"
            );
            println!("CHECK_E2E egress_removed=true ingress_preserved=true");
        }
        let detail = result?;
        ensure!(detail.contains("HTTP 200"), "No valid answer");
        println!("CHECK_E2E live_verified=true");
        revoke?;
        Ok(())
    }
    fn profile_for_candidate(report: &Report) -> bool {
        client::load().is_ok_and(|p| p.url != report.pod.endpoint())
    }
    #[test]
    #[ignore = "dedicated ephemeral LAN Pod including narrow firewall rules, one live request and cleanup"]
    fn install_check_and_archive() -> Result<()> {
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let owner = std::env::var("CAVEMAN_TEST_OWNER")?;
        let name = std::env::var("CAVEMAN_CHECK_NAME")?;
        let addr = std::env::var("CAVEMAN_TEST_LAN")?;
        let gate = std::env::var("CAVEMAN_CHECK_APPROVAL")?;
        ensure!(gate == format!("create-verify-and-retire/{host}/{owner}/{name}/{addr}"));
        ensure!(
            owner == "root" && name.starts_with("cvcheck") && name.len() == 15 && admin::pod(&name)
        );
        let original = ssh::pods(&host, &owner)?;
        ensure!(!original.iter().any(|s| s.name == name) && original.len() < 5);
        let command = admin::command(Action::Install, &name, &addr, image::TAG, true)
            .context("Invalid install")?;
        image::load_image(&host, &owner)?;
        println!("CHECK_E2E new_image_verified=true");
        let pod = ssh::pod_operation(&host, &owner, &command, Action::Install, &name)?;
        ensure!(
            pod.name == name
                && pod.ip.to_string() == addr
                && pod.forward
                && pod.fingerprint.is_some()
        );
        let target = setup::Target { host, owner };
        let result = exercise(&target, &pod);
        let receipt = ssh::delete_pod(&target.host, &target.owner, &pod, false)?;
        ensure!(receipt.name == name && ssh::pods(&target.host, &target.owner)? == original);
        println!("CHECK_E2E new_pod_retired=true original_inventory_unchanged=true");
        result
    }
}
