//! Single-request Codex diagnostics shared by Windows and Linux clients.
//! The input contains no user content. Check the HTTP status and final item,
//! keep stdout bounded in memory, and never relay CLI transcripts.
use crate as client;
use anyhow::{Context, Result, ensure};
use caveman_transport::{Bridge, BridgeConfig};
use rand::{Rng, rngs::OsRng};
use serde_json::Value;
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicU16, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::{Zeroize, Zeroizing};
pub type Localize = fn(&'static str, &'static str) -> &'static str;
fn choose(t: Localize, catalog: &Value, preference: Option<&str>) -> Result<String> {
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
    if let Some(model) = preference {
        ensure!(
            model == first || choices.any(|v| v == model),
            "{}",
            t(
                "선택한 모델을 사용할 수 없습니다. 기본 모델을 확인하세요. 다른 모델로 요청하지 않았습니다.",
                "Selected model unavailable. No request was sent to a different model."
            )
        );
        return Ok(model.to_owned());
    }
    Ok(first.to_owned())
}

pub fn execute(
    mut p: client::Profile,
    cli: &Path,
    preference: Option<&str>,
    t: Localize,
) -> Result<String> {
    let result = run_once(&p, cli, preference, t);
    p.key.zeroize();
    p.local_key.zeroize();
    p.admin_key.zeroize();
    result
}

fn run_once(
    p: &client::Profile,
    cli: &Path,
    preference: Option<&str>,
    t: Localize,
) -> Result<String> {
    let folder = tempfile::Builder::new()
        .prefix("caveman-check-")
        .tempdir()?;
    let config=client::diagnostic_catalog(p).map_err(|_|anyhow::anyhow!(t(
        "모델 목록을 받지 못했습니다. 기기 권한과 서버 버전을 확인하세요. 구버전 서버는 장치 파일을 먼저 가져오세요.",
        "Catalog unavailable. Check device access and gateway version. Older servers need a registered device first.")))?;
    let model = choose(t, &config, preference)?;
    let path = folder.path().join("catalog.json");
    fs::write(&path, serde_json::to_vec(&config)?)?;
    let mut cfg = BridgeConfig::new(&p.url, &p.key)
        .map_err(|_| anyhow::anyhow!("Invalid gateway configuration"))?;
    cfg.ca_pem = Some(p.ca_pem.as_bytes().to_vec());
    cfg.server_auth = p.mode == "server";
    cfg.compression = p.compression;
    let bridge = Bridge::new(cfg).map_err(|_| anyhow::anyhow!("Invalid gateway configuration"))?;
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
    let command = command_for(cli, &path, &model, port, p.mode == "forward")?;
    let result = invoke(t, command, input.as_bytes());
    let elapsed = now.elapsed().as_secs_f32();
    let _ = stop.send(());
    let _ = runtime.block_on(async { tokio::time::timeout(Duration::from_secs(2), task).await });
    runtime.shutdown_timeout(Duration::from_secs(1));
    let status = code.load(Ordering::SeqCst);
    let (success, output) = result?;
    validate(t, success, status, &output, &(left + right).to_string())?;
    Ok(format!(
        "{}   ·   openai   ·   HTTP {status}   ·   {elapsed:.2} s\r\n{model}    ·    {}    ·    {}",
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
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command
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
    options.push("model_provider=\"openai\"".into());
    options.push(format!("openai_base_url=\"{url}\""));
    if !forward {
        command.env_remove("OPENAI_API_KEY").env("CODEX_HOME", dir);
    }
    for opt in options {
        command.arg("-c").arg(opt);
    }
    command.arg("-");
    Ok(command)
}

fn invoke(t: Localize, mut cmd: Command, input: &[u8]) -> Result<(bool, Zeroizing<Vec<u8>>)> {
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

fn validate(t: Localize, success: bool, http: u16, raw: &[u8], answer: &str) -> Result<()> {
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
    fn en(_: &'static str, text: &'static str) -> &'static str {
        text
    }
    #[test]
    fn same_provider_with_or_without_forwarding() {
        for forward in [true, false] {
            let c = command_for(
                Path::new("codex"),
                Path::new("tmp/models.json"),
                "local/code",
                19100,
                forward,
            )
            .unwrap();
            let args = c
                .get_args()
                .map(|s| s.to_string_lossy().to_string())
                .collect::<Vec<_>>();
            assert!(args.contains(&r#"model_provider="openai""#.to_owned()));
            assert!(args.contains(&r#"openai_base_url="http://127.0.0.1:19100/v1""#.to_owned()));
            assert!(!args.iter().any(|s| s.contains("caveman_check")));
        }
    }
    #[test]
    fn require_verified_correct_final_answer() {
        let good=b"{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"501\"}}\n{\"type\":\"turn.completed\"}";
        assert!(validate(en, true, 200, good, "501").is_ok());
        for code in [0, 401, 403, 429, 502, u16::MAX] {
            assert!(validate(en, true, code, good, "501").is_err());
        }
        assert!(validate(en, false, 200, good, "501").is_err());
        assert!(validate(en, true, 200, good, "502").is_err());
        assert!(validate(en, true, 200, b"{\"type\":\"turn.completed\"}", "501").is_err());
        assert!(validate(en, true, 200, b"{\"type\":\"turn.failed\"}", "501").is_err());
    }
    #[test]
    fn model_must_be_available() {
        let rows = serde_json::json!({"models":[{"slug":"gone","visibility":"hidden"},{"slug":"base"},{"slug":"selected"}]});
        assert!(choose(en, &rows, Some("gone")).is_err());
        assert_eq!(choose(en, &rows, None).unwrap(), "base");
        assert_eq!(choose(en, &rows, Some("selected")).unwrap(), "selected");
        assert!(choose(en, &serde_json::json!({"models":[]}), None).is_err());
    }
}
