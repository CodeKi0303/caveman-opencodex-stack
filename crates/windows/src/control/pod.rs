//! Personal Pod and shared OpenAI-compatible model connections.
//! The only privileged channel is the existing owner-checked SSH session.
use super::*;
use crate::ssh;
use serde_json::Value;

pub(super) const POD_HUB: i32 = 530;
pub(super) const SHARED_PAGE: i32 = 531;
pub(super) const HUB_STATE: i32 = 532;
pub(super) const SHOW_COMPONENTS: i32 = 533;
pub(super) const HUB_LOGIN: i32 = 534;
pub(super) const HUB_MAIN_LOGIN: i32 = 577;
pub(super) const HUB_DEVICE: i32 = 578;
pub(super) const HUB_POOL: i32 = 579;
pub(super) const HUB_LOGOUT: i32 = 535;
pub(super) const HUB_UPDATE: i32 = 536;
pub(super) const HUB_SHARED: i32 = 537;
pub(super) const HUB_MODEL: i32 = 538;
pub(super) const HUB_TEST: i32 = 539;
pub(super) const HUB_UPGRADE: i32 = 540;
pub(super) const HUB_BACK: i32 = 541;
pub(super) const SHARED_URL: i32 = 542;
pub(super) const SHARED_KEY: i32 = 543;
pub(super) const SHARED_MODEL: i32 = 544;
pub(super) const SHARED_HTTP: i32 = 545;
pub(super) const SHARED_RESPONSES: i32 = 546;
pub(super) const SHARED_TEST: i32 = 547;
pub(super) const SHARED_ADD: i32 = 548;
pub(super) const SHARED_BACK: i32 = 549;
pub(super) const SHARED_OPEN: i32 = 550;
pub(super) const HUB_CHECK: i32 = 597;
static UPDATE_CHECK: Mutex<Option<ssh::UpdateCheck>> = Mutex::new(None);
pub(super) fn update_check() -> Option<ssh::UpdateCheck> {
    UPDATE_CHECK.lock().ok()?.clone()
}
static VERSIONS: Mutex<Option<Value>> = Mutex::new(None);
pub(super) fn components() -> Option<Value> {
    VERSIONS.lock().ok()?.clone()
}

pub(super) fn pair(h: HWND, report: crate::network::Report, allow_web: bool) -> Result<()> {
    let target = setup::selected(h)?;
    let web = allow_web && report.admin.is_some_and(crate::network::Endpoint::online);
    if !confirm(
        h,
        &quick::confirmation(
            &target,
            &report.pod.name,
            report.pod.forward,
            web,
            false,
            false,
            false,
        ),
    ) {
        return Ok(());
    }
    let handle = h as usize;
    task(
        h,
        t(
            "Codex 설치와 연결을 확인합니다.",
            "Checking Codex installation and connection.",
        ),
        move || {
            let message = pair_verified(&target, &report, web)?;
            Ok((quick::finish_login(handle, message), Next::Home))
        },
    );
    Ok(())
}

pub(super) fn pair_verified(
    target: &setup::Target,
    report: &crate::network::Report,
    web: bool,
) -> Result<String> {
    use base64::{
        Engine,
        engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    };
    use rand::{Rng, RngCore, rngs::OsRng};
    use sha2::{Digest, Sha256};
    let pod = &report.pod;
    ensure!(
        pod.active
            && report.gateway.online()
            && !report.certificate.is_empty()
            && (!web || report.admin.is_some_and(crate::network::Endpoint::online)),
        "Cannot verify this Pod"
    );
    let fingerprint = Sha256::digest(&report.certificate);
    ensure!(
        pod.fingerprint
            .as_deref()
            .is_some_and(|id| id.eq_ignore_ascii_case(&format!("{fingerprint:x}"))),
        "{}",
        t(
            "서버 인증서가 변경되었습니다. 다시 검사하세요.",
            "Pod certificate changed. Check again."
        )
    );
    if let Ok(current) = client::load()
        && current.url == pod.endpoint()
        && current.mode == if pod.forward { "forward" } else { "server" }
        && crate::dashboard::cert_hash(&current.ca_pem)
            .is_ok_and(|fp| fp == STANDARD.encode(fingerprint))
    {
        // Validate managed settings on reconnect too. Older registrations
        // may have applied only Claude because no CLI had been detected.
        let codex_only = !client::is_applied()? || client::managed_codex_only()?;
        return connect_apps(codex_only);
    }
    let id = format!("winpc{:012x}", OsRng.r#gen::<u64>() & 0xffffffffffff);
    let mut random = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *random);
    let password = Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_slice()));
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let envelope = ssh::pair(
        &target.host,
        &target.owner,
        pod,
        &id,
        port,
        ssh::PairAccess::Personal { web },
        &password,
    )?;
    let mut imported = false;
    let result = switch(true, || {
        let p = client::import_checked(&envelope, &password, |p| {
            ensure!(
                p.url == pod.endpoint()
                    && p.name == id
                    && p.port == port
                    && (p.mode == "forward") == pod.forward
                    && p.admin_port == pod.admin_port
                    && p.admin_key.is_some() == web
                    && crate::dashboard::cert_hash(&p.ca_pem)? == STANDARD.encode(fingerprint),
                "Unexpected server identity or permissions"
            );
            Ok(())
        })?;
        imported = true;
        Ok(p)
    });
    if !imported {
        // Revoke only the freshly generated device after a confirmed issue.
        // Never guess which credential to revoke after an SSH timeout.
        let cmd = admin::command(Action::Revoke, &pod.name, "", &id, false)
            .context("Invalid enrollment")?;
        if ssh::run(
            &target.host,
            &target.owner,
            &cmd,
            Action::Revoke,
            Zeroizing::new(String::new()),
        )
        .is_err()
        {
            anyhow::bail!(
                "{id} · {}",
                t(
                    "등록 취소를 확인하지 못했습니다. 장치 목록을 확인하세요.",
                    "Could not verify cancellation. Check device access."
                )
            )
        }
    }
    let message = result.with_context(|| {
        if imported {
            format!(
                "{id} · {}",
                t(
                    "기기 등록은 저장됐습니다. 저장된 연결에서 다시 시도하세요.",
                    "Device saved. Retry from Profiles."
                )
            )
        } else {
            t("기기 연결을 중단했습니다.", "Device connection cancelled.").to_owned()
        }
    })?;
    Ok(message)
}

pub(super) fn reset(h: HWND) {
    *UPDATE_CHECK.lock().unwrap() = None;
    *VERSIONS.lock().unwrap() = None;
    for id in [HUB_STATE, HUB_MODEL, SHARED_URL, SHARED_KEY, SHARED_MODEL] {
        set(h, id, "")
    }
    for id in [SHARED_HTTP, SHARED_RESPONSES] {
        check(h, id, false)
    }
}
pub(super) fn prepare(h: HWND) {
    *UPDATE_CHECK.lock().unwrap() = None;
    *VERSIONS.lock().unwrap() = None;
    let pod = setup::current(h);
    let active = pod
        .as_ref()
        .is_some_and(|p| p.active && p.fingerprint.is_some());
    let upgrade = setup::legacy_control();
    let ready = active && !upgrade;
    let server = pod.as_ref().is_some_and(|p| !p.forward);
    for id in [SHOW_COMPONENTS, HUB_TEST, HUB_SHARED, HUB_MODEL] {
        enable(h, id, ready)
    }
    for id in [HUB_LOGIN, HUB_MAIN_LOGIN, HUB_DEVICE, HUB_POOL, HUB_LOGOUT] {
        enable(h, id, ready && server)
    }
    enable(h, HUB_UPGRADE, upgrade);
    let state = if !active {
        t(
            "서버가 실행 중인지 확인한 뒤 목록을 갱신하세요.",
            "Start the Pod, then refresh its entry.",
        )
    } else if upgrade {
        t(
            "구성 확인 전에 이 계정의 Linux 도구를 갱신하세요.",
            "Update the Linux tool for this SSH login first.",
        )
    } else if server {
        t(
            "OpenAI · openai   /   개인 Pod 로그인 사용",
            "OpenAI · openai   /   Personal Pod login",
        )
    } else {
        t(
            "OpenAI · openai   /   기기별 인증 전달 중",
            "OpenAI · openai   /   Per-device authentication",
        )
    };
    set(h, HUB_STATE, state);
}

pub(super) fn problem(code: &str) -> &'static str {
    match code {
        "auth_mode" => t(
            "서버 인증과 OpenAI 풀 모드를 먼저 확인하세요. 기기별 인증 전달 Pod는 자동으로 변경하지 않습니다.",
            "Check server authentication and OpenAI pool mode. Forwarding Pods are not converted automatically.",
        ),
        "main_exists" => t(
            "이미 Pod 기본 계정이 있습니다. 기존 계정을 유지하려면 풀에 계정을 추가하세요.",
            "Main account already signed in. Add to the pool to keep this login.",
        ),
        "device_only" => t(
            "OpenCodex 설정에서 기기 코드만 허용합니다. 브라우저 OAuth를 허용하는지 원본 설정을 확인하세요.",
            "This OpenCodex server requires device codes. Check its sign-in policy.",
        ),
        "login_busy" => t(
            "이미 진행 중인 OAuth 로그인이 있습니다. 기존 요청이 끝나거나 만료된 뒤 다시 시도하세요.",
            "Another login is in progress. Finish it or wait for it to expire.",
        ),
        "login_url" | "login_start" => t(
            "공식 Codex 로그인 세션을 시작하지 못했습니다. Pod의 로그인 도구와 로컬 포트를 확인하세요.",
            "Could not start a verified Codex login. Check the Pod CLI and local port.",
        ),
        "duplicate" => t(
            "이미 등록된 계정입니다. 원본 OpenCodex에서 기존 계정을 확인하세요.",
            "This account already exists. Check it in OpenCodex.",
        ),
        "warmup" | "limited" => t(
            "브라우저 승인 뒤 계정 사용 가능 여부를 확인하지 못했습니다. 사용 한도와 Pod 외부 연결을 확인하세요.",
            "Account validation failed. Check usage limits and Pod connectivity.",
        ),
        "callback" | "exchange" => t(
            "OAuth 승인을 완료하지 못했습니다. 브라우저 승인을 확인하고 ‘서버 연결 검사 → 외부 통신 확인’에서 auth.openai.com 연결을 확인하세요.",
            "OAuth exchange failed. Check browser approval and auth.openai.com under Check connectivity → Review egress.",
        ),
        "expired" => t(
            "로그인 시간이 만료되었습니다. 새 요청을 시작하세요.",
            "Sign-in expired. Start a new request.",
        ),
        "cancelled" => t("OAuth 로그인을 취소했습니다.", "OAuth sign-in cancelled."),
        "unconfirmed" => t(
            "인증 결과를 확인할 수 없습니다. 다시 로그인하기 전에 구성 확인으로 계정 상태를 확인하세요.",
            "Sign-in could not be confirmed. Check status before starting again.",
        ),
        "provider" => t(
            "Pod의 Codex 공급자와 주소가 예상한 openai 설정과 다릅니다. 기존 설정은 변경하지 않았습니다.",
            "The Pod's Codex provider or address differs from openai. Existing settings were preserved.",
        ),
        "address" => t(
            "Pod에서 접근할 API 주소를 /v1까지 입력하세요. 루프백과 인증 정보가 포함된 주소는 사용할 수 없습니다.",
            "Enter the API address ending in /v1, without loopback or embedded credentials.",
        ),
        "https" => t(
            "HTTPS 주소를 사용하세요. 사설망의 HTTP는 위험을 확인한 뒤 직접 선택해야 합니다.",
            "Use HTTPS. Private HTTP requires explicit approval.",
        ),
        "dns" => t(
            "Pod에서 주소를 찾지 못했습니다. 서버가 해석할 수 있는 호스트 이름을 확인하세요.",
            "The Pod could not resolve that hostname.",
        ),
        "tls" => t(
            "서버 인증서 이름과 신뢰 체인을 확인하세요. 인증서 검증을 생략하지 않습니다.",
            "Check the TLS certificate name and trust chain.",
        ),
        "denied" | "key" => t(
            "모델 서비스의 API 키와 사용 권한을 확인하세요.",
            "Check the model service API key and access.",
        ),
        "catalog" | "models_path" | "too_large" => t(
            "OpenAI 호환 /v1/models 목록을 확인하세요. 지원하는 모델을 찾지 못했습니다.",
            "Check the OpenAI-compatible /v1/models endpoint and model IDs.",
        ),
        "select" => t(
            "모델이 20개 이상입니다. 사용할 모델 ID 한 개를 지정하세요.",
            "For 20 or more entries, choose one model ID.",
        ),
        "model" => t(
            "목록에 있는 정확한 모델 ID를 입력하세요. 요청 검사에는 공급자 접두어도 필요합니다.",
            "Enter an exact catalog ID. Include the provider prefix for a response test.",
        ),
        "redirect" => t(
            "리디렉션을 거부했습니다. 모델 서비스의 최종 주소를 사용하세요.",
            "Redirect rejected. Use the final endpoint.",
        ),
        "proxy" => t(
            "Pod의 NO_PROXY 예외에 모델 서비스 호스트를 먼저 추가하세요.",
            "Add the model host to the Pod's NO_PROXY list first.",
        ),
        "exists" => t(
            "이미 연결된 모델이거나 공급자 이름이 사용 중입니다. 기존 연결은 유지했습니다. 다른 모델 ID를 입력하세요.",
            "This model is already connected or the provider name is in use. Existing connections were kept. Enter another model ID.",
        ),
        "verify" => t(
            "등록 후 모델 노출을 확인하지 못했습니다. 다시 추가하기 전에 OpenCodex의 공급자와 모델 목록을 확인하세요.",
            "Provider may be saved. Inspect its visibility in OpenCodex before retrying.",
        ),
        "opencodex" => t(
            "Pod 안의 OpenCodex가 설정 요청을 처리하지 못했습니다.",
            "OpenCodex could not process this operation.",
        ),
        "account" => t(
            "OpenAI 풀의 계정 상태를 확인하세요. 공유 모델은 모델 목록에 표시된 공급자/모델ID를 입력합니다.",
            "Check eligible OpenAI pool accounts. For a shared model, use the full provider/model ID from the catalog.",
        ),
        "answer" => t(
            "응답은 받았지만 Codex 완료 또는 정답을 확인하지 못했습니다.",
            "Could not verify completion and the expected answer.",
        ),
        "response" => t(
            "모델 응답을 확인하지 못했습니다. 로그인과 모델 지원 범위를 확인하세요.",
            "No verified response. Check login and model compatibility.",
        ),
        _ => t(
            "Pod에서 모델 서버에 연결하지 못했습니다. 주소와 통신 허용 범위를 확인하세요.",
            "Check model endpoint reachability from this Pod.",
        ),
    }
}
fn version(v: &Value) -> &str {
    v.as_str()
        .filter(|v| {
            v.len() <= 49
                && v.starts_with(|c: char| c.is_ascii_digit())
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b))
        })
        .unwrap_or("—")
}
// Project only aggregate, typed fields from the pinned Pod. No URI,
// login challenge, raw reply or individual account identity is sent to the presentation layer.
pub(super) fn remember_components(v: &Value) -> Next {
    let mut fields = serde_json::Map::new();
    for k in ["opencodex", "codex", "caveman"] {
        fields.insert(k.into(), serde_json::json!(version(&v[k])));
    }
    for (k, allowed) in [
        ("login", &["signed", "missing", "unknown"][..]),
        ("mode", &["pool", "direct", "unknown"][..]),
        ("account", &["recognized", "unavailable", "unknown"][..]),
        ("shared", &["configured", "disabled", "absent"][..]),
    ] {
        if v[k].as_str().is_some_and(|s| allowed.contains(&s)) {
            fields.insert(k.into(), v[k].clone());
        }
    }
    for k in ["roster", "openai"] {
        if v[k].is_boolean() {
            fields.insert(k.into(), v[k].clone());
        }
    }
    for k in ["poolReady", "poolTotal", "eligible"] {
        if v[k].as_u64().is_some_and(|n| n < 1_000_000) {
            fields.insert(k.into(), v[k].clone());
        }
    }
    let info = Value::Object(fields);
    let text = describe(&info);
    *VERSIONS.lock().unwrap() = Some(info);
    Next::PodSummary(text)
}

fn describe(v: &Value) -> String {
    let login = match v["login"].as_str() {
        Some("signed") => t("로그인됨", "signed in"),
        Some("missing") => t("미로그인", "signed out"),
        _ => t("미확인", "unknown"),
    };
    let account = if v["mode"] == "direct" {
        t("기기별 인증", "per device")
    } else if v["mode"] == "pool" && v["eligible"].as_u64().unwrap_or_default() > 0 {
        t("계정 풀 인식됨", "pool recognized")
    } else {
        t("계정 미확인", "account unverified")
    };
    let local = match v["shared"].as_str() {
        Some("configured") => t("등록됨", "registered"),
        Some("disabled") => t("비활성", "disabled"),
        _ => t("없음", "none"),
    };
    let provider = if v["openai"] == true {
        "openai"
    } else {
        t("공급자 확인 필요", "check provider")
    };
    let main = t("기본", "main");
    let number = v["eligible"]
        .as_u64()
        .map(|x| x.to_string())
        .unwrap_or_else(|| "—".to_owned());
    format!(
        "OpenCodex {}    ·    Caveman {}    ·    Codex CLI {}\r\n{provider}  ·  {main} {login}  ·  {account} {number}  /  {} {local}",
        version(&v["opencodex"]),
        version(&v["caveman"]),
        version(&v["codex"]),
        t("공유 모델", "Shared")
    )
}

fn local_request(h: HWND) -> Result<Zeroizing<String>> {
    let url = text(h, SHARED_URL).trim().to_owned();
    let http = checked(h, SHARED_HTTP);
    let parsed = reqwest::Url::parse(&url).ok();
    ensure!(
        parsed.as_ref().is_some_and(
            |u| (u.scheme() == "https" || (u.scheme() == "http" && http))
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && u.path().trim_end_matches('/').ends_with("/v1")
        ) && !url.contains('@')
            && !url.contains('\\'),
        "{}",
        problem("address")
    );
    let model = text(h, SHARED_MODEL).trim().to_owned();
    ensure!(
        model.is_empty() || caveman_transport::valid_model_slug(&format!("caveman-local/{model}")),
        "{}",
        problem("model")
    );
    let key = Zeroizing::new(text(h, SHARED_KEY));
    ensure!(
        key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic()),
        "{}",
        problem("key")
    );
    let adapter = if checked(h, SHARED_RESPONSES) {
        "openai-responses"
    } else {
        "openai-chat"
    };
    let mut bytes = Vec::with_capacity(key.len() * 2 + 2048);
    serde_json::to_writer(
        &mut bytes,
        &serde_json::json!({"base_url":url,"adapter":adapter,
        "model":model,"allow_http":http}),
    )?;
    bytes.pop();
    bytes.extend_from_slice(b",\"api_key\":");
    serde_json::to_writer(&mut bytes, key.as_str())?;
    bytes.push(b'}');
    Ok(Zeroizing::new(
        String::from_utf8(bytes).context("Invalid model request")?,
    ))
}
pub(super) fn handle(h: HWND, id: i32) -> Result<()> {
    if matches!(id, SHARED_RESPONSES | SHARED_HTTP) {
        return Ok(());
    }
    if id == HUB_BACK {
        setup::route(h, PODS);
        return Ok(());
    }
    let Some(selected) = setup::current(h) else {
        setup::route(h, PODS);
        return Ok(());
    };
    let target = setup::selected(h)?;
    if matches!(id, POD_HUB | SHARED_BACK) {
        show_page(h, POD_HUB);
        prepare(h);
        if selected.active && selected.fingerprint.is_some() && !setup::legacy_control() {
            return handle(h, SHOW_COMPONENTS);
        }
        return Ok(());
    }
    if id == HUB_UPDATE {
        show_page(h, MAINTENANCE);
        return Ok(());
    }
    if id == HUB_CHECK {
        // The read-only check uses the verified tool in this release. Do not
        // replace the SSH user's controller just to preview npm versions.
        *UPDATE_CHECK.lock().unwrap() = None;
        task(
            h,
            t(
                "서버에서 npm 최신 안정 버전을 확인하고 있습니다.",
                "Checking npm releases on the server.",
            ),
            move || {
                let report = ssh::check_updates(&target.host, &target.owner, &selected)?;
                *UPDATE_CHECK.lock().unwrap() = Some(report);
                Ok((
                    t(
                        "설치 버전과 npm 최신 안정 버전을 확인했습니다.",
                        "Checked installed and latest stable npm versions.",
                    )
                    .into(),
                    Next::Stay,
                ))
            },
        );
        return Ok(());
    }
    if id == HUB_UPGRADE {
        if confirm(
            h,
            t(
                "선택한 SSH 계정의 cavectl만 갱신할까요? Pod와 기기 설정은 유지합니다.",
                "Update only this SSH login's cavectl? Pod and device settings stay unchanged.",
            ),
        ) {
            task(h, t("도구 갱신 중", "Updating tool"), move || {
                crate::bootstrap::update_controller(&target.host, &target.owner)?;
                Ok((
                    t(
                        "갱신했습니다. 구성 확인을 눌러 주세요.",
                        "Updated. Choose Check versions.",
                    )
                    .into(),
                    Next::ToolReady,
                ))
            });
        }
        return Ok(());
    }
    if setup::legacy_control() {
        show_page(h, POD_HUB);
        prepare(h);
        return Ok(());
    }
    ensure!(
        selected.active,
        "{}",
        t("Pod를 먼저 시작하세요.", "Start the Pod first.")
    );
    if matches!(id, HUB_SHARED | SHARED_OPEN) {
        show_page(h, SHARED_PAGE);
        return Ok(());
    }
    let mut input = Zeroizing::new(String::new());
    let action = match id {
        SHOW_COMPONENTS => "components",
        HUB_LOGIN | HUB_MAIN_LOGIN => {
            return oauth::begin(h, target, selected, id == HUB_MAIN_LOGIN);
        }
        HUB_POOL => {
            ensure!(!selected.forward, "{}", problem("auth_mode"));
            if !confirm(
                h,
                &format!(
                    "{}  ·  {}\n\n{}",
                    target.host,
                    selected.name,
                    t(
                        "이 Pod의 OpenAI 공급자를 풀 모드로 전환할까요? 기존 로그인은 유지하며 계정 선택과 대화별 연결이 다시 계산됩니다. 이 Pod의 모든 기기에 영향을 줍니다.",
                        "Switch this Pod to the OpenAI account pool? Existing logins stay in place. Account and thread routing will be recalculated for all its devices."
                    )
                ),
            ) {
                return Ok(());
            }
            "enable-pool"
        }
        HUB_DEVICE | HUB_LOGOUT => {
            ensure!(!selected.forward, "{}", problem("account"));
            let message = if id == HUB_DEVICE {
                t(
                    "본인만 쓰는 Pod인가요? 이 Pod의 기기들이 계정을 사용할 수 있습니다.\n\n별도 창에서 Codex 로그인을 시작합니다. 본인이 요청한 코드만 공식 브라우저 화면에서 승인하세요.",
                    "Only use your private Pod. Its devices can use this account. Approve your own device request in the official browser page.",
                )
            } else {
                t(
                    "이 Pod에서 Codex 로그인을 해제할까요? 해당 계정을 쓰는 기기의 요청이 중단될 수 있습니다. 다른 등록 계정은 유지됩니다.",
                    "Sign out Pod Codex? Devices relying on this account may stop working. Other registered accounts remain.",
                )
            };
            if !confirm(
                h,
                &format!("{}  ·  {}\n\n{message}", target.host, selected.name),
            ) {
                return Ok(());
            }
            if id == HUB_DEVICE { "login" } else { "logout" }
        }
        HUB_TEST => {
            let model = text(h, HUB_MODEL).trim().to_owned();
            ensure!(
                caveman_transport::valid_model_slug(&model),
                "{}",
                problem("model")
            );
            if !confirm(
                h,
                &format!(
                    "{}  ·  {model}\n\n{}",
                    selected.name,
                    t(
                        "Pod 안의 Codex CLI로 응답 검사를 한 번 실행할까요? 사용량이 발생할 수 있습니다. 기기의 브리지와 압축 검사는 별도입니다.",
                        "Send one Pod Codex diagnostic? Usage may be billed. This does not test your device bridge."
                    )
                ),
            ) {
                return Ok(());
            }
            *input = serde_json::json!({"model":model}).to_string();
            "probe"
        }
        SHARED_TEST | SHARED_ADD => {
            input = local_request(h)?;
            let endpoint = text(h, SHARED_URL);
            let model = text(h, SHARED_MODEL);
            let selection = if model.trim().is_empty() {
                t("목록의 모든 모델", "All models in this catalog")
            } else {
                model.trim()
            };
            let scope = if id == SHARED_ADD {
                t(
                    "이 Pod에 별도 공급자로 연결합니다. 기존 모델, OpenAI 로그인과 기본 모델은 유지합니다.",
                    "Connect under a separate provider. Keep existing models, OpenAI login and the default model.",
                )
            } else {
                t(
                    "Pod에서 모델 목록만 확인합니다. 공급자 설정을 저장하지 않습니다.",
                    "Read the model catalog from this Pod without saving the provider.",
                )
            };
            let warning = if endpoint.trim().starts_with("http:") {
                t(
                    "HTTP는 API 키와 요청을 암호화하지 않습니다. 신뢰하는 사설망에서만 계속하세요.",
                    "HTTP exposes keys and requests. Proceed only on a trusted private network.",
                )
            } else {
                t(
                    "입력한 키가 있으면 위 모델 서비스로 전송됩니다.",
                    "Only the supplied API key is sent to this service.",
                )
            };
            if !confirm(
                h,
                &format!(
                    "{}  ·  {}\n{}\n{selection}\n\n{scope}\n\n{warning}",
                    target.host, selected.name, endpoint
                ),
            ) {
                return Ok(());
            }
            if id == SHARED_ADD {
                set(h, SHARED_KEY, "")
            }
            if id == SHARED_ADD { "add" } else { "test" }
        }
        _ => return Ok(()),
    };
    task(
        h,
        t(
            "선택한 Pod를 확인하고 있습니다.",
            "Checking the selected Pod.",
        ),
        move || {
            let v = ssh::pod_tools(&target.host, &target.owner, &selected, action, input)?;
            ensure!(
                v["ok"] == true,
                "{}",
                problem(v["code"].as_str().unwrap_or_default())
            );
            let next = if matches!(id, SHOW_COMPONENTS | HUB_POOL) {
                remember_components(&v)
            } else if id == HUB_LOGOUT {
                *VERSIONS.lock().unwrap() = None;
                Next::PodSummary(
                    t(
                        "로그아웃 처리됨 · 계정 상태를 다시 확인하세요.",
                        "Signed out. Check account state again.",
                    )
                    .into(),
                )
            } else {
                Next::Stay
            };
            let msg = operation_message(id, &v)?;
            Ok((msg, next))
        },
    );
    Ok(())
}

fn operation_message(id: i32, v: &Value) -> Result<String> {
    let message=match id{
        SHOW_COMPONENTS=>t("설치 버전과 계정 상태를 확인했습니다. 실제 모델 응답은 별도로 검사하세요.",
            "Versions and account status checked. Test a model separately.").to_owned(),
        HUB_POOL=>t("OpenAI 계정 풀 모드를 확인했습니다.","OpenAI pool mode confirmed.").into(),
        HUB_DEVICE=>t("승인을 마칠 때까지 로그인 창을 열어 두세요. 완료 후 ‘구성 확인’으로 계정 인식을 확인하세요.",
            "Keep the login window open until approved. Then check status.").into(),
        HUB_LOGOUT=>t("Pod의 Codex 로그인 해제를 완료했습니다.","Pod Codex signed out.").into(),
        HUB_TEST=>{
            let status=v["http"].as_u64().filter(|s|(200..300).contains(s)).context(problem("response"))?;
            ensure!(v["provider"]=="openai" && v["local"].is_boolean(),"{}",problem("response"));
            format!("{} · openai · HTTP {status} · {}", t("Pod Codex 응답 정상","Pod response verified"),
                if v["local"]==true{t("공유 로컬 모델","Shared model")}else{t("OpenCodex 계정","OpenCodex account")})
        }
        SHARED_TEST|SHARED_ADD=>{
            let count=v["count"].as_u64().filter(|c|*c>0).context(problem("catalog"))?;
            ensure!(v["registered"]==(id==SHARED_ADD),"{}",problem("verify"));
            let provider = if id == SHARED_ADD {
                let name=v["provider"].as_str().filter(|s| !s.is_empty() && s.len()<=64 &&
                    s.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'-')).context(problem("verify"))?;
                format!("{name}/")
            } else {
                String::new()
            };
            let items=v["preview"].as_array().into_iter().flatten()
               .filter_map(Value::as_str).map(|id|format!("{provider}{id}"))
               .filter(|id|caveman_transport::valid_model_slug(id))
               .take(12).collect::<Vec<_>>().join(", ");
            ensure!(!items.is_empty(), "{}", problem("verify"));
            let outcome=if id==SHARED_ADD{
                return Ok(format!("{}  ·  {items}\r\n{}", t("연결됨", "Connected"),
                    t("기기 동기화 후 위 전체 ID로 검사하세요.",
                      "Sync devices and test with the full ID above.")));
            }else if v["exists"]==true{problem("exists")}else{
                t("목록 확인 완료 · 저장하지 않았습니다.","Catalog checked. No changes saved.")
            };
            format!("{} {count}    ·    {outcome}\r\n{items}",t("모델","Models"))
        }
        _=>String::new(),
    };
    Ok(message)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn probe_result_is_strict() {
        assert!(
            operation_message(
                HUB_TEST,
                &serde_json::json!({"http":200,"provider":"other","local":true})
            )
            .is_err()
        );
        assert!(
            operation_message(
                HUB_TEST,
                &serde_json::json!({"http":403,"provider":"openai","local":true})
            )
            .is_err()
        );
        assert!(
            operation_message(
                HUB_TEST,
                &serde_json::json!({"http":200,"provider":"openai","local":true})
            )
            .is_ok()
        );
    }
    #[test]
    fn discovery_is_not_registration() {
        let v = serde_json::json!({"registered":false,"count":2,"preview":["useful-model","bad input"]});
        assert!(operation_message(SHARED_ADD, &v).is_err());
        let msg = operation_message(SHARED_TEST, &v).unwrap();
        assert!(msg.contains("useful-model") && !msg.contains("bad input"));
    }

    #[test]
    fn registration_shows_the_qualified_model_id() {
        let mut v = serde_json::json!({"registered":true,"count":1,
            "provider":"caveman-local-team-code","preview":["Team/Code:Q4"]});
        let msg = operation_message(SHARED_ADD, &v).unwrap();
        assert!(
            msg.lines()
                .next()
                .unwrap()
                .contains("caveman-local-team-code/Team/Code:Q4")
        );
        v["provider"] = serde_json::json!("bad/name");
        assert!(operation_message(SHARED_ADD, &v).is_err());
    }
}
