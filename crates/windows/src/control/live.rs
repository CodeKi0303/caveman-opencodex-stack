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
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};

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

fn authorize(h: HWND, url: &str, forward: bool, temporary: bool, model: Option<&str>) -> bool {
    let model = model.unwrap_or(t(
        "카탈로그의 첫 사용 가능 모델",
        "First available catalog model",
    ));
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
            "{}\n\n{url}\nopenai · {model}\n{scope}\n{account}\n\n{}",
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
    let selected = text(h, LIVE_MODEL).trim().to_owned();
    let model = if selected.is_empty() {
        client::diagnostic_model()
    } else {
        ensure!(
            caveman_transport::valid_model_slug(&selected),
            "{}",
            t("모델 ID를 확인하세요.", "Invalid model ID.")
        );
        Some(selected)
    };
    if !authorize(h, &p.url, p.mode == "forward", false, model.as_deref()) {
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
            Ok((execute(p, model.as_deref())?, Next::Stay))
        },
    );
    Ok(())
}

pub(super) fn selected(h: HWND, target: setup::Target, r: Report) -> Result<()> {
    win_cli::diagnostic_binary()?;
    let existing = profile_for(&r)?;
    let model = existing.as_ref().and_then(|_| client::diagnostic_model());
    if !authorize(
        h,
        &r.pod.endpoint(),
        r.pod.forward,
        existing.is_none(),
        model.as_deref(),
    ) {
        return Ok(());
    }
    task(
        h,
        t(
            "선택한 Pod를 통해 실제 Codex 응답을 확인합니다.",
            "Testing the selected Pod with Codex.",
        ),
        move || {
            Ok((
                verify_selected(target, r, existing, model.as_deref())?,
                Next::Stay,
            ))
        },
    );
    Ok(())
}

fn verify_selected(
    target: setup::Target,
    r: Report,
    existing: Option<client::Profile>,
    model: Option<&str>,
) -> Result<String> {
    if let Some(p) = existing {
        let current = profile_for(&r)?.context(invalid())?;
        ensure!(p.key == current.key, "{}", invalid());
        return execute(p, model);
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
    let result = execute(profile, model);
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

fn execute(p: client::Profile, model: Option<&str>) -> Result<String> {
    client::diagnostic::execute(p, &win_cli::diagnostic_binary()?, model, t)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "one explicitly approved real Codex request using the Windows profile"]
    fn active_codex_request() -> Result<()> {
        ensure!(
            std::env::var("CAVEMAN_LIVE_CHECK").ok().as_deref() == Some("explicit-one-request")
        );
        let message = execute(client::load()?, client::diagnostic_model().as_deref())?;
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
        let result = execute(p, client::diagnostic_model().as_deref());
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
        let result = verify_selected(target.clone(), state.clone(), None, None);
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
