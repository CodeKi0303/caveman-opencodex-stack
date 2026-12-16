//! A Pod can be installed and healthy locally while Windows still cannot reach it.
//! Only a fresh, selected Pod and an explicit confirmation can change UFW.
use super::*;
use crate::{
    network::{self, Change, Endpoint, Report, State},
    ssh::Pod,
};
use caveman_pod_proxy::{Mode, Plan};
pub(super) mod ca;

static REPORT: Mutex<Option<Report>> = Mutex::new(None);
static DEPLOYMENT: Mutex<Option<crate::ssh::Deployment>> = Mutex::new(None);
pub(super) fn remember_deployment(receipt: crate::ssh::Deployment) {
    *DEPLOYMENT.lock().unwrap() = Some(receipt);
}
pub(super) fn deployment_note() -> Option<String> {
    DEPLOYMENT.lock().ok()?.as_ref().map(|d| d.note())
}

pub(super) fn clear() {
    ca::clear();
    *DEPLOYMENT.lock().unwrap() = None;
    *REPORT.lock().unwrap() = None
}
pub(super) fn after_install(action: Action, pod: &Pod) -> bool {
    matches!(
        action,
        Action::Install | Action::Restart | Action::Start | Action::Update | Action::Rollback
    ) && pod.active
}

fn label(e: Endpoint, admin: bool) -> String {
    let text = match e.state {
        State::Online if admin => t(
            "정상 · 인증서 일치 · 로그인 필요 (401)",
            "Verified · sign-in required (401)",
        ),
        State::Online => t("정상 · 인증서 일치 · HTTPS 200", "Verified · HTTPS 200"),
        State::Timeout if !e.healthy => t(
            "시간 초과 · 서버 내부 검사 실패",
            "Timeout · server check failed",
        ),
        State::Timeout if e.managed => t(
            "시간 초과 · 허용 규칙 있음",
            "Timeout · rule already active",
        ),
        State::Timeout if e.blocked => t(
            "시간 초과 · UFW 차단 기록 확인",
            "Timeout · UFW drop recorded",
        ),
        State::Timeout => t(
            "시간 초과 · 차단 원인 미확인",
            "Timeout · cause unconfirmed",
        ),
        State::Refused => t("연결 거부 · 서비스 상태 확인", "Refused · check service"),
        State::Unreachable => t("경로 없음 · LAN 연결 확인", "Unreachable · check LAN"),
        State::Tls => t(
            "TLS 오류 · 서버 인증서 확인",
            "TLS failed · check certificate",
        ),
        State::Unexpected => t("예상하지 못한 서버 응답", "Unexpected response"),
        State::Maintenance => t("서버 점검 중", "Under maintenance"),
        State::Http(n) => return format!("HTTP {n}"),
    };
    text.to_owned()
}

fn policy(report: &Report) -> &'static str {
    match report.policy.as_str() {
        "ready" => t("UFW 사용 중", "UFW active"),
        "owner" => t("일반 SSH 계정", "Non-root login"),
        "source" => t("SSH 경로 불일치", "SSH route mismatch"),
        "inactive" => t("UFW 꺼짐", "UFW inactive"),
        "mapping" => t("포트 전달 확인 필요", "Check port mapping"),
        "policy" => t("사용자 지정 방화벽", "Custom firewall"),
        "conflict" => t("기존 규칙 확인 필요", "Check rules"),
        _ => t("UFW 확인 불가", "UFW unavailable"),
    }
}

// Inbound reachability is per device. External reachability belongs to the Pod.
// Only navigate to review. The write still requires the saved plan, the same
// Pod and SSH source, a button click and a native confirmation.
fn review_first(r: &Report) -> bool {
    if proxy_first(r) {
        return true;
    }
    r.gateway.online()
        && r.same_source
        && !matches!(r.outbound.auto.as_str(), "conflict" | "on")
        && (r.outbound.can_apply
            || r.outbound.can_enable_auto()
                && matches!(r.outbound.auto.as_str(), "review" | "paused"))
        && r.outbound.policy == "ready"
        && (r.outbound.stale
            || matches!(r.outbound.state.as_str(), "dns" | "https")
            || matches!(r.outbound.auto.as_str(), "review" | "paused"))
        && matches!(
            r.change,
            Change::Check | Change::AllowGateway | Change::AllowBoth | Change::AllowAdmin
        )
}

pub(super) fn proxy_first(r: &Report) -> bool {
    r.gateway.online()
        && r.same_source
        && r.change == Change::Check
        && matches!(r.outbound.state.as_str(), "https" | "dns")
        && r.outbound.proxy.as_ref().is_some_and(Plan::can_set)
}

pub(super) fn proxy(h: HWND) -> Option<Plan> {
    current(h)?.outbound.proxy
}

pub(super) fn external_status(h: HWND) -> Option<serde_json::Value> {
    let r = current(h)?;
    let out = &r.outbound;
    Some(serde_json::json!({
      "online":r.gateway.online(),"state":out.state,"policy":out.policy,
      "stale":out.stale,"saved":out.owned,"canApply":out.can_apply,
      "auto":out.auto,"canEnableAuto":out.can_enable_auto(),"canDisableAuto":out.can_disable_auto(),
      "domains":out.domains()
    }))
}

fn guide(report: &Report) -> &'static str {
    if proxy_first(report) {
        return t(
            "Windows에서 Pod까지 연결됐습니다. 외부 통신에서 Linux 프록시를 검사하세요.",
            "The Pod is reachable. Check its Linux HTTPS proxy under outbound access.",
        );
    }
    let admin_ok = report.admin.is_none_or(Endpoint::online);
    if report.gateway.online() && report.outbound.auto == "on" && report.outbound.stale {
        return t(
            "기존 승인 범위에서 Linux가 자동 갱신을 시도합니다.\r\n다음 검사 후에도 실패하면 외부 통신 상태를 확인하세요.",
            "Linux will refresh the approved rules.\r\nIf the next check fails, review Pod outbound access.",
        );
    }
    if report.gateway.online()
        && matches!(
            report.outbound.auto.as_str(),
            "paused" | "conflict" | "review"
        )
    {
        return t(
            "자동 갱신 상태를 확인하세요. 저장된 허용 범위가 바뀌었다면\r\nPod 외부 통신에서 다시 검토하세요.",
            "Review automatic refresh for this Pod.\r\nChanges outside the approved scope require a new review.",
        );
    }
    if report.gateway.online() && report.outbound.stale {
        return t(
            "Pod 또는 목적지 주소가 변경됐습니다. 저장된 외부 통신 규칙을 확인하세요.",
            "Pod or destination addresses changed. Review Pod outbound access.",
        );
    }
    if report.gateway.online() && matches!(report.outbound.state.as_str(), "dns" | "https") {
        return t(
            "이 PC에서 Pod까지 연결됐습니다. 같은 Pod를 쓰는 모든 기기에서\r\n외부 모델 요청이 실패할 수 있습니다. Pod 외부 통신을 확인하세요.",
            "This PC can reach the Pod. External models may fail on all its devices.\r\nCheck the Pod's outbound connectivity.",
        );
    }
    if report.gateway.online() && admin_ok {
        return t(
            "이 PC에서 서버에 연결했습니다. 추가 허용은 필요하지 않습니다.\r\n이 PC를 바로 연결하거나 다른 PC용 파일을 발급하세요.",
            "This PC can reach the server. No new permissions needed.\r\nConnect this PC or issue a file for another device.",
        );
    }
    if report.can_offer(false) || report.can_offer(true) {
        if report.gateway.online() {
            return t(
                "일반 연결은 정상입니다. 원본 웹을 쓸 때만 웹 포트를 허용하세요.\r\n장치 파일은 지금 발급할 수 있습니다.",
                "Gateway ready. Allow admin only if you need the web page.\r\nYou can issue a device file now.",
            );
        }
        return t(
            "이 PC에서 사용할 포트를 선택하세요. 일반 연결만으로 앱을 쓸 수 있습니다.\r\n허용 후 HTTPS로 다시 검사합니다.",
            "Choose ports for this PC. Apps only need the gateway.\r\nAfter approval, HTTPS is checked again.",
        );
    }
    if std::iter::once(report.gateway)
        .chain(report.admin)
        .any(|e| !e.online() && !e.healthy)
    {
        return t(
            "서버 내부 확인에 실패했습니다. Pod 상태와 포트를 먼저 확인하세요.\r\n서버가 정상화되면 다시 검사하세요.",
            "The server-side check failed. Check Pod health and ports first.\r\nRetry once the service is ready.",
        );
    }
    if !std::iter::once(report.gateway)
        .chain(report.admin)
        .any(|e| e.state == State::Timeout)
    {
        return t(
            "인증서, 서비스 응답 또는 네트워크 경로를 확인하세요.\r\n위 오류에는 방화벽 규칙을 추가하지 않습니다.",
            "Check the certificate, server response or network route.\r\nNo firewall rule is suggested for this error.",
        );
    }
    match report.policy.as_str() {
        "owner" => t(
            "일반 계정은 서버 방화벽을 변경할 수 없습니다.\r\n위 PC 주소와 허용할 포트를 서버 담당자에게 알려 주세요.",
            "This login cannot change the server firewall.\r\nGive the PC address and required ports above to the host admin.",
        ),
        "source" => t(
            "SSH 접속 IP와 실제 경로가 달라 자동 허용을 중단했습니다.\r\n같은 LAN에서 직접 접속한 뒤 다시 검사하세요.",
            "The SSH source and LAN path differ. Automatic changes are off.\r\nUse a direct connection from the same LAN and retry.",
        ),
        "inactive" => t(
            "UFW가 꺼져 있습니다. 다른 방화벽이나 LAN 경로를 확인하세요.\r\n이 앱은 방화벽을 새로 켜지 않습니다.",
            "UFW is inactive. Check the LAN path or other firewalls.\r\nThis app does not turn on UFW.",
        ),
        "ready" => t(
            "허용 규칙이 있지만 연결되지 않습니다. 다른 방화벽과 경로를 확인하세요.",
            "A rule is present. Check other firewalls and the LAN route.",
        ),
        _ => t(
            "이 서버에서는 안전하게 자동 허용할 수 없습니다.\r\n서버에서 Podman 포트 전달과 UFW 정책을 확인하세요.",
            "Automatic access is unavailable on this server.\r\nAsk the host admin to review Podman routing and UFW policy.",
        ),
    }
}

fn current(h: HWND) -> Option<Report> {
    let pod = setup::current(h)?;
    REPORT
        .lock()
        .unwrap()
        .as_ref()
        .filter(|r| r.pod == pod)
        .cloned()
}
fn update_button(h: HWND) {
    let selected = current(h)
        .and_then(|r| r.selection(checked(h, NET_CHECK_SERVICE), checked(h, NET_CHECK_ADMIN)));
    enable(h, NET_ALLOW, selected.is_some());
}

pub(super) fn render(h: HWND) -> i32 {
    check(h, NET_CHECK_SERVICE, false);
    check(h, NET_CHECK_ADMIN, false);
    for id in [
        NET_CHECK_SERVICE,
        NET_CHECK_ADMIN,
        NET_ALLOW,
        NET_REVOKE,
        NET_ISSUE,
        QUICK_CONNECT,
        NET_EGRESS,
        NET_LIVE,
    ] {
        enable(h, id, false)
    }
    let Some(r) = current(h) else {
        set(
            h,
            NET_PATH,
            &setup::current(h).map(|p| p.endpoint()).unwrap_or_default(),
        );
        for id in [NET_SERVICE, NET_ADMIN, NET_EXTERNAL] {
            set(h, id, "")
        }
        set(
            h,
            NET_GUIDE,
            t(
                "검사 결과가 없습니다. ‘다시 검사’를 누르면 현재 상태를 확인합니다.",
                "No result yet. Choose Check again to test the current connection.",
            ),
        );
        return NET_RETRY;
    };
    set(
        h,
        NET_PATH,
        &format!(
            "{} {}   →   {}    ·    {}",
            t("이 PC", "This PC"),
            r.source,
            r.pod.ip,
            policy(&r)
        ),
    );
    set(
        h,
        NET_SERVICE,
        &format!(
            "{}  {}    ·    {}",
            t("일반", "Gateway"),
            r.pod.port,
            label(r.gateway, false)
        ),
    );
    if let Some((port, admin)) = r.pod.admin_port.zip(r.admin) {
        set(
            h,
            NET_ADMIN,
            &format!(
                "{}  {port}    ·    {}",
                t("관리", "Admin"),
                label(admin, true)
            ),
        );
    } else {
        set(
            h,
            NET_ADMIN,
            t("웹 포트    ·    사용 안 함", "Web port    ·    Disabled"),
        );
    }
    set(h, NET_GUIDE, guide(&r));
    set(h, NET_EXTERNAL, &external_label(&r));
    enable(h, NET_EGRESS, true);
    enable(h, NET_LIVE, r.gateway.online());
    enable(h, NET_CHECK_SERVICE, r.can_offer(false));
    check(h, NET_CHECK_SERVICE, r.can_offer(false));
    enable(h, NET_CHECK_ADMIN, r.can_offer(true));
    enable(h, NET_REVOKE, r.can_revoke);
    enable(h, NET_ISSUE, r.gateway.online());
    enable(h, QUICK_CONNECT, r.gateway.online());
    update_button(h);
    if r.gateway.online() && r.outbound.can_apply {
        NET_EGRESS
    } else if r.gateway.online() {
        NET_ISSUE
    } else if r.can_offer(false) {
        NET_CHECK_SERVICE
    } else {
        NET_RETRY
    }
}

pub(super) fn hint() -> &'static str {
    t(
        "LAN과 외부 통신을 구분합니다. 실제 모델 사용은 ‘실제 Codex 요청’에서 승인해야 합니다.",
        "LAN and outbound checks are separate. A live model request requires approval.",
    )
}

fn confirmation(r: &Report, change: Change) -> String {
    let name = &r.pod.name;
    let addr = r.pod.ip;
    let client = r.source;
    if let Change::AllowOutbound(_)
    | Change::RevokeOutbound(_)
    | Change::EnableOutboundAuto(_)
    | Change::DisableOutboundAuto(_) = change
    {
        return outbound_question(r, change);
    }
    if change == Change::Revoke {
        return t(&format!("‘{name}’에서 이 PC의 허용 규칙을 취소할까요?\n\n{client} → {addr}\n\n이 앱이 이 PC에 추가한 일반·관리 규칙만 제거합니다. 연결이 끊길 수 있습니다."),
            &format!("Remove this PC's access rules for {name}?\n\n{client} → {addr}\n\nOnly rules added by this app for this PC will be removed. Connections may stop.")).to_owned();
    }
    let mut ports = Vec::new();
    if matches!(change, Change::AllowGateway | Change::AllowBoth) {
        ports.push(format!(
            "{}    TCP {}",
            t("일반 연결", "Gateway"),
            r.pod.port
        ))
    }
    if matches!(change, Change::AllowAdmin | Change::AllowBoth)
        && let Some(port) = r.pod.admin_port
    {
        ports.push(format!("{}    TCP {port}", t("웹 화면", "Admin page")))
    }
    let names = ports.join("\n");
    t(&format!("‘{name}’에서 이 PC의 접속을 허용할까요?\n\n접속 IP    {client}\n서버 IP    {addr}\n{names}\n\n이 IP에만 UFW 전달 규칙을 저장합니다. 이 IP가 다른 기기에 재할당되면 그 기기도 포트에 접속할 수 있습니다. 장치 인증과 웹 인증은 계속 필요합니다."),
        &format!("Allow this PC to reach {name}?\n\nSource IP    {client}\nServer IP    {addr}\n{names}\n\nUFW will save rules limited to this IP. Another PC assigned the same address could reach these ports. Device and admin authentication still apply.")).to_owned()
}

fn execute(h: HWND, change: Change, installed: bool) -> Result<()> {
    let target = setup::selected(h)?;
    let pod = setup::current(h)
        .filter(|p| {
            p.active
                && p.ip.is_private()
                && p.fingerprint.as_deref().is_some_and(admin::fingerprint)
        })
        .context(t(
            "목록을 갱신하고 실행 중인 LAN Pod를 선택하세요.",
            "Refresh the list and select a running LAN Pod.",
        ))?;
    let approved = if change == Change::Check {
        None
    } else {
        let report = current(h).context(t("먼저 다시 검사하세요.", "Run the check again."))?;
        let page = PAGE.load(Ordering::Relaxed);
        ensure!(
            target.owner == "root"
                && match change {
                    Change::AllowOutbound(key) =>
                        page == OUTBOUND_PAGE
                            && report.outbound.can_allow_fixed()
                            && report.outbound.review == key,
                    Change::EnableOutboundAuto(key) =>
                        page == OUTBOUND_PAGE
                            && report.outbound.can_enable_auto()
                            && report.outbound.review == key,
                    Change::DisableOutboundAuto(key) =>
                        page == OUTBOUND_PAGE
                            && report.outbound.can_disable_auto()
                            && report.outbound.review == key,
                    Change::RevokeOutbound(key) =>
                        page == OUTBOUND_PAGE
                            && report.outbound.auto != "conflict"
                            && report.outbound.owned > 0
                            && report.outbound.review == key,
                    Change::Revoke => page == NETWORK_PAGE && report.can_revoke,
                    _ =>
                        page == NETWORK_PAGE
                            && report.selection(
                                checked(h, NET_CHECK_SERVICE),
                                checked(h, NET_CHECK_ADMIN)
                            ) == Some(change),
                },
            "{}",
            t(
                "허용 범위를 다시 확인하세요.",
                "Check the permission scope again."
            )
        );
        if !confirm(h, &confirmation(&report, change)) {
            return Ok(());
        }
        Some(report.source)
    };
    let upgrade = matches!(change, Change::EnableOutboundAuto(_)) && setup::legacy_control();
    clear();
    show_page(h, NETWORK_PAGE);
    set(
        h,
        NET_GUIDE,
        t(
            "이 PC에서 Pod의 HTTPS 응답과 서버 방화벽을 확인하고 있습니다.",
            "Checking the Pod's HTTPS endpoints and server firewall from this PC.",
        ),
    );
    let note = match change {
        Change::Check if installed => t(
            "Pod를 설치했습니다. 장치 발급 전에 이 PC와의 연결을 확인합니다.",
            "Pod installed. Testing access from this PC before issuing a device file.",
        ),
        Change::Check => t(
            "연결 검사 중입니다. 서버 설정은 변경하지 않습니다.",
            "Checking the connection. Server settings will be preserved.",
        ),
        Change::Revoke => t(
            "이 PC에 추가한 규칙을 취소하고 연결을 다시 확인합니다.",
            "Removing this PC's rules and testing the connection again.",
        ),
        Change::AllowOutbound(_) => t(
            "승인한 목적지에만 규칙을 적용한 뒤 Pod 안에서 확인합니다.",
            "Applying the reviewed destinations and verifying from the Pod.",
        ),
        Change::EnableOutboundAuto(_) => t(
            "승인 범위를 확인하고 Linux에서 자동 갱신을 설정합니다.",
            "Verifying scope and enabling automatic refresh on Linux.",
        ),
        Change::DisableOutboundAuto(_) => t(
            "현재 허용 규칙을 유지하며 자동 갱신을 끕니다.",
            "Stopping automatic refresh and keeping current access.",
        ),
        Change::RevokeOutbound(_) => t(
            "이 Pod의 외부 통신 규칙만 취소하고 있습니다.",
            "Removing only this Pod's outbound rules.",
        ),
        _ => t(
            "승인한 포트를 허용하고 이 PC에서 다시 연결합니다.",
            "Allowing the approved ports and testing them again from this PC.",
        ),
    };
    task(h, note, move || {
        if upgrade {
            crate::bootstrap::update_controller(&target.host, &target.owner)?;
            setup::control_updated();
        }
        Ok((
            String::new(),
            Next::Network(Box::new(network::run(
                &target.host,
                &target.owner,
                &pod,
                change,
                approved,
            ))),
        ))
    });
    Ok(())
}

pub(super) fn check_now(h: HWND, installed: bool) -> Result<()> {
    execute(h, Change::Check, installed)
}

pub(super) fn finished_check(h: HWND, result: Result<Report>) {
    ca::clear();
    let result = result.and_then(|r| {
        ensure!(
            setup::current(h).as_ref() == Some(&r.pod) && setup::selected(h).is_ok(),
            "{}",
            t(
                "선택이 달라졌습니다. 다시 검사하세요.",
                "Selection changed. Check again."
            )
        );
        Ok(r)
    });
    match result {
        Ok(r) => {
            let ok = r.gateway.online();
            let review = review_first(&r);
            let outbound_failed = ok && matches!(r.outbound.state.as_str(), "dns" | "https");
            let msg = match r.change {
                Change::ApplyCa(_) if ok && r.outbound.reachable() => t(
                    "CA 인증서를 적용하고 이 Pod의 외부 HTTPS 연결을 확인했습니다.",
                    "Applied the CA and verified outbound HTTPS from this Pod.",
                ),
                Change::ApplyCa(_) => t(
                    "CA 적용 후 연결을 다시 확인하세요.",
                    "Recheck connectivity after applying the CA.",
                ),
                Change::RemoveCa(_) => t(
                    "이 Pod에 Hub가 추가한 CA를 제거했습니다. 프록시 설정은 유지했습니다.",
                    "Removed the Hub-managed CA. The proxy settings were kept.",
                ),
                Change::UseProxy(_) | Change::SetProxy(_) if ok && r.outbound.reachable() => t(
                    "프록시를 적용하고 Pod를 다시 시작했습니다. 외부 HTTPS 연결이 정상입니다.",
                    "Applied the proxy and restarted the Pod. Outbound HTTPS is working.",
                ),
                Change::UseProxy(_) | Change::SetProxy(_) => t(
                    "프록시 적용 후 현재 연결 상태를 다시 확인하세요.",
                    "Recheck connectivity after applying the proxy.",
                ),
                Change::UndoProxy(_) => t(
                    "이 Pod의 이전 프록시 설정을 복원했습니다. 외부 통신 결과를 확인하세요.",
                    "Restored the previous proxy settings. Check outbound connectivity.",
                ),
                Change::EnableOutboundAuto(_) if r.outbound.auto == "on" => t(
                    "이 Pod의 자동 갱신을 켰습니다. 창을 닫아도 Linux에서 5분마다 확인합니다.",
                    "Auto-refresh is on. Linux checks every five minutes even with Control Room closed.",
                ),
                Change::EnableOutboundAuto(_) => t(
                    "자동 갱신을 확인하지 못했습니다. 다시 검사하세요.",
                    "Auto-refresh not confirmed. Check again.",
                ),
                Change::DisableOutboundAuto(_) => t(
                    "자동 갱신을 껐습니다. 현재 외부 통신 허용은 유지했습니다.",
                    "Auto-refresh is off. The current rules remain.",
                ),
                Change::AllowOutbound(_) => t(
                    "이 Pod의 UFW 규칙을 저장하고 HTTPS를 확인했습니다. 실제 모델 요청은 별도입니다.",
                    "Saved this Pod's UFW rules and verified HTTPS. Test a model separately.",
                ),
                Change::RevokeOutbound(_) => t(
                    "이 앱이 추가한 Pod 외부 규칙을 취소했습니다. PC 접속 규칙은 유지됩니다.",
                    "Outbound rules removed. PC access rules were preserved.",
                ),
                _ if ok && r.outbound.auto == "on" && r.outbound.stale => t(
                    "주소 변경 감지 · Linux 자동 갱신 대기 중입니다. 다시 승인할 필요가 없습니다.",
                    "Address change detected. Linux will refresh the approved scope automatically.",
                ),
                _ if r.outbound.auto == "conflict" => t(
                    "등록 정보가 변경되어 자동 갱신을 보류합니다. 서버 설정을 확인하세요.",
                    "Refresh registration changed. Check the server settings.",
                ),
                _ if proxy_first(&r) => t(
                    "이 PC의 연결은 정상입니다. Pod의 외부 HTTPS 경로를 확인하세요.",
                    "This PC can reach the Pod. Review the Pod's outbound HTTPS connection.",
                ),
                _ if review && r.outbound.stale => t(
                    "기존 규칙과 현재 주소가 다릅니다. 변경 범위를 확인하세요.",
                    "Addresses changed. Review the saved rules.",
                ),
                _ if review => t(
                    "PC 연결 정상 · 이 Pod의 외부 통신 허용 범위를 확인하세요.",
                    "PC connected. Review outbound access for this Pod.",
                ),
                _ if outbound_failed => t(
                    "이 PC는 연결됐습니다. Pod에서 OpenAI에 접속하지 못했습니다.",
                    "PC connected. The Pod could not reach OpenAI.",
                ),
                Change::Revoke => t(
                    "허용 규칙을 취소하고 현재 연결 상태를 다시 확인했습니다.",
                    "Rules removed. Current connectivity was checked again.",
                ),
                Change::Check if ok => t(
                    "일반 연결 정상. 장치 발급을 진행할 수 있습니다.",
                    "Gateway verified. You can issue a device file.",
                ),
                Change::Check => t(
                    "이 PC에서 일반 연결을 확인하지 못했습니다. 위의 검사 결과를 확인하세요.",
                    "Gateway access failed. Review the results above.",
                ),
                _ if r.changed == 0 => t(
                    "기존 규칙을 확인하고 다시 검사했습니다.",
                    "Existing rules checked. The connection was tested again.",
                ),
                _ if ok
                    && (r.change == Change::AllowGateway
                        || r.admin.is_some_and(Endpoint::online)) =>
                {
                    t(
                        "승인한 포트로 연결했습니다. UFW에 허용 규칙이 저장됐습니다.",
                        "Approved access verified. The rules are saved in UFW.",
                    )
                }
                _ => t(
                    "규칙을 저장했지만 연결 검사가 끝나지 않았습니다. 위의 포트별 결과를 확인하세요.",
                    "Rules saved. Some endpoints are still unavailable. Check the results above.",
                ),
            };
            let error = matches!(r.change, Change::EnableOutboundAuto(_))
                && r.outbound.auto != "on"
                || r.outbound.auto == "conflict"
                || !matches!(
                    r.change,
                    Change::Revoke
                        | Change::UndoProxy(_)
                        | Change::RemoveCa(_)
                        | Change::AllowOutbound(_)
                        | Change::RevokeOutbound(_)
                        | Change::DisableOutboundAuto(_)
                ) && (!ok
                    || outbound_failed
                    || review
                    || (matches!(r.change, Change::AllowAdmin | Change::AllowBoth)
                        && !r.admin.is_some_and(Endpoint::online)));
            *REPORT.lock().unwrap() = Some(r);
            show_page(h, if review { OUTBOUND_PAGE } else { NETWORK_PAGE });
            if let Some(note) = deployment_note() {
                let message = if ok && !error {
                    note
                } else {
                    format!("{note}\r\n{msg}")
                };
                feedback(h, &message, error);
            } else {
                feedback(h, msg, error);
            }
        }
        Err(e) => {
            // A failed LAN check must not hide the already confirmed server-side result.
            *REPORT.lock().unwrap() = None;
            show_page(h, NETWORK_PAGE);
            feedback(h, &e.to_string(), true);
        }
    }
}

pub(super) fn handle(h: HWND, id: i32) -> Result<()> {
    if PAGE.load(Ordering::Relaxed) == OUTBOUND_PAGE {
        match id {
            OUT_BACK => show_page(h, NETWORK_PAGE),
            CA_PICK | CA_CLEAR | CA_REMOVE | CA_APPLY | CA_ONLY => ca::handle(h, id)?,
            PROXY_SAVE | PROXY_UNDO => configure_proxy(h, id == PROXY_UNDO)?,
            OUT_RETRY => check_now(h, false)?,
            OUT_ALLOW | OUT_REVOKE | OUT_AUTO | OUT_AUTO_STOP => {
                let report = current(h).context(t("다시 검사하세요.", "Check again."))?;
                let key = report.outbound.review;
                execute(
                    h,
                    match id {
                        OUT_ALLOW => Change::AllowOutbound(key),
                        OUT_AUTO => Change::EnableOutboundAuto(key),
                        OUT_AUTO_STOP => Change::DisableOutboundAuto(key),
                        _ => Change::RevokeOutbound(key),
                    },
                    false,
                )?;
            }
            _ => anyhow::bail!(
                "{}",
                t("연결 검사로 돌아가세요.", "Return to the connection check.")
            ),
        }
        return Ok(());
    }
    if id == TO_NETWORK {
        ensure!(
            matches!(PAGE.load(Ordering::Relaxed), PODS | POD_HUB),
            "{}",
            t("서버 목록에서 선택하세요.", "Choose a Pod first.")
        );
        return check_now(h, false);
    }
    ensure!(
        PAGE.load(Ordering::Relaxed) == NETWORK_PAGE,
        "{}",
        t("먼저 연결을 검사하세요.", "Check connectivity first.")
    );
    match id {
        NET_EGRESS => {
            ensure!(
                current(h).is_some(),
                "{}",
                t("다시 검사하세요.", "Check again.")
            );
            show_page(h, OUTBOUND_PAGE);
        }
        NET_LIVE => {
            let r = current(h).filter(|r| r.gateway.online()).context(t(
                "먼저 일반 연결을 확인하세요.",
                "Verify gateway access first.",
            ))?;
            live::selected(h, setup::selected(h)?, r)?;
        }
        NET_BACK => show_page(h, PODS),
        NET_RETRY => check_now(h, false)?,
        NET_CHECK_ADMIN | NET_CHECK_SERVICE => update_button(h),
        NET_ALLOW => {
            let change = current(h)
                .and_then(|r| {
                    r.selection(checked(h, NET_CHECK_SERVICE), checked(h, NET_CHECK_ADMIN))
                })
                .context(t("허용할 포트를 선택하세요.", "Choose ports to allow."))?;
            execute(h, change, false)?;
        }
        NET_REVOKE => execute(h, Change::Revoke, false)?,
        NET_ISSUE => {
            ensure!(
                current(h).is_some_and(|r| r.gateway.online()),
                "{}",
                t("일반 연결을 먼저 확인하세요.", "Verify the gateway first.")
            );
            setup::handle(h, TO_ISSUE)?;
        }
        QUICK_CONNECT => {
            let report = current(h)
                .filter(|r| r.gateway.online() && !r.certificate.is_empty())
                .context(t(
                    "선택한 Pod 연결을 다시 검사하세요.",
                    "Check the selected Pod again.",
                ))?;
            let allow_web = report.admin.is_some_and(Endpoint::online);
            pod::pair(h, report, allow_web)?;
        }
        _ => {}
    }
    Ok(())
}

fn failure_reason(cause: &str) -> &'static str {
    match cause {
        "reset" => t(
            "HTTPS 연결 끊김 · ECONNRESET",
            "HTTPS connection reset · ECONNRESET",
        ),
        "cert" => t(
            "HTTPS 인증서 체인 확인 실패",
            "HTTPS certificate chain verification failed",
        ),
        "expired" => t("외부 인증서 만료", "Upstream certificate expired"),
        "future" => t(
            "외부 인증서 유효기간 시작 전",
            "Upstream certificate not yet valid",
        ),
        "hostname" => t("인증서와 접속 주소 불일치", "Certificate name mismatch"),
        "signature" => t("인증서 서명 오류", "Invalid certificate signature"),
        "revoked" => t("외부 인증서가 폐기됨", "Upstream certificate revoked"),
        "timeout" => t("HTTPS 연결 시간 초과", "HTTPS timeout"),
        "refused" => t("HTTPS 연결 거부", "HTTPS connection refused"),
        "resolve" => t(
            "프록시 또는 외부 주소 조회 실패",
            "Proxy or destination lookup failed",
        ),
        "auth" => t("프록시 인증 필요", "Proxy authentication required"),
        _ => t("HTTPS 연결 실패", "HTTPS connection failed"),
    }
}

fn proxy_note(mode: &Mode) -> &'static str {
    match mode {
        Mode::Available => t(
            "Linux SSH 계정에서 프록시를 찾았습니다. 아래 주소를 확인하세요.",
            "Found an HTTPS proxy for this SSH login. Check the address below.",
        ),
        Mode::None => t(
            "자동으로 찾지 못했습니다. 프록시가 필요하면 Linux에서 쓰는 주소를 입력하세요.",
            "No proxy in this SSH session. If your network requires one, enter the proxy used on the server.",
        ),
        Mode::Protected => t(
            "인증정보가 포함된 프록시는 가져오지 않습니다. 인증정보가 없는 승인된 주소만 입력하세요.",
            "A saved proxy contains credentials and was not imported. Use an approved address without credentials.",
        ),
        Mode::Local => t(
            "서버의 localhost 주소는 Pod 안에서 사용할 수 없습니다. Pod에서 접근할 수 있는 프록시 주소를 입력하세요.",
            "The server's loopback address cannot be used inside the Pod. Enter a proxy reachable from the Pod.",
        ),
        Mode::Unsupported => t(
            "기존 주소 형식을 지원하지 않습니다. HTTP 또는 HTTPS 프록시를 입력하세요.",
            "The detected address is unsupported. Enter an HTTP or HTTPS proxy.",
        ),
        Mode::Managed => t(
            "이 Pod에 Hub가 저장한 프록시입니다. 필요할 때 이전 설정으로 복원할 수 있습니다.",
            "Hub manages this Pod's HTTPS proxy. You can restore the previous settings.",
        ),
        Mode::Custom => t(
            "Linux에서 직접 설정한 프록시를 사용 중입니다. Hub는 해당 설정을 변경하지 않습니다.",
            "A manually configured proxy is present. Hub will preserve it.",
        ),
        Mode::Conflict => t(
            "서버 설정이 변경되었거나 파일을 검증하지 못했습니다. 기존 설정을 유지합니다.",
            "The settings changed or could not be verified. Existing settings are kept.",
        ),
    }
}

fn proxy_address(raw: &str) -> Result<String> {
    caveman_pod_proxy::endpoint(raw.trim()).map_err(|why| {
        use caveman_pod_proxy::Invalid;
        anyhow::anyhow!(
            "{}",
            match why {
                Invalid::Credentials => t(
                    "아이디와 암호가 없는 프록시 주소만 입력하세요.",
                    "Enter a proxy address without a username or password."
                ),
                Invalid::Local => t(
                    "Pod에서 접근 가능한 프록시 주소를 입력하세요. localhost는 사용할 수 없습니다.",
                    "Use a reachable proxy. Loopback addresses are not supported."
                ),
                _ => t(
                    "프록시 주소를 확인하세요. 예시  http://proxy.example.org:3128",
                    "Check the address, e.g. http://proxy.example.org:3128"
                ),
            }
        )
    })
}

fn proxy_choice(plan: &Plan, raw: &str, undo: bool) -> Result<(Change, Option<String>)> {
    let invalid = t(
        "먼저 프록시 설정을 다시 확인하세요.",
        "Recheck the current proxy settings first.",
    );
    if undo {
        ensure!(plan.can_undo(), "{invalid}");
        return Ok((Change::UndoProxy(plan.review), None));
    }
    ensure!(plan.can_set(), "{invalid}");
    let endpoint = proxy_address(raw)?;
    if plan.address.as_ref() == Some(&endpoint) {
        Ok((Change::UseProxy(plan.review), None))
    } else {
        Ok((Change::SetProxy(plan.review), Some(endpoint)))
    }
}

fn configure_proxy(h: HWND, undo: bool) -> Result<()> {
    ensure!(
        ca::state(h).as_ref().and_then(ca::summary).is_none(),
        "{}",
        t(
            "첨부한 CA를 적용하거나 첨부를 취소하세요.",
            "Apply or clear the attached CA first."
        )
    );
    let target = setup::selected(h)?;
    let r = current(h).context(t("먼저 다시 검사하세요.", "Check again first."))?;
    ensure!(
        PAGE.load(Ordering::Relaxed) == OUTBOUND_PAGE
            && !target.owner.is_empty()
            && target.owner != "root"
            && r.gateway.online()
            && r.same_source
            && r.policy == "owner"
            && r.outbound.policy == "owner"
            && r.pod.active
            && !r.certificate.is_empty(),
        "{}",
        t(
            "해당 Pod의 소유자 계정으로 다시 검사하세요.",
            "Recheck as the owner of the selected Pod."
        )
    );
    let plan = r
        .outbound
        .proxy
        .as_ref()
        .context("Proxy settings unavailable")?;
    let raw = zeroize::Zeroizing::new(text(h, PROXY_URL));
    let choice = proxy_choice(plan, &raw, undo);
    if choice.is_err() {
        set(h, PROXY_URL, "")
    }
    let (change, manual) = choice?;
    let name = &r.pod.name;
    let link = manual
        .as_ref()
        .or(plan.address.as_ref())
        .context("Proxy address missing")?;
    let dest = r.outbound.domains();
    let note = if undo {
        t(&format!("‘{name}’의 기존 설정을 복원하고 이 Pod만 다시 시작할까요?\n\n제거할 프록시    {link}\n프록시가 필요한 환경에서는 외부 통신이 중지될 수 있습니다."),
            &format!("Restore the previous settings and restart only {name}?\n\nRemove    {link}\nOutbound connections may stop if a proxy is required.")).to_owned()
    } else {
        t(&format!("‘{name}’에서 이 프록시를 검사하고 적용할까요?\n\n{link}\n검사 대상    {dest}\n\n검사에 성공하면 이 Pod의 HTTPS 요청에 적용하고 Pod를 다시 시작합니다. 다른 모델 서비스도 영향을 받을 수 있습니다. 기존 로그인과 방화벽은 유지합니다."),
            &format!("Test this proxy and apply it to {name}?\n\n{link}\nTest hosts    {dest}\n\nIf the test passes, the Pod will restart with this HTTPS proxy. Other model providers on this Pod may be affected. Sign-ins and firewall rules are preserved.")).to_owned()
    };
    if !confirm(h, &note) {
        return Ok(());
    }
    let heading = if undo {
        t(
            "기존 프록시 설정을 복원하고 Pod를 다시 시작합니다.",
            "Restoring the previous proxy settings and restarting the Pod.",
        )
    } else {
        t(
            "임시 연결을 검사합니다. 성공하면 이 Pod만 다시 시작하고 HTTPS를 재검사합니다.",
            "Testing the proxy. On success, only this Pod will restart before HTTPS is checked again.",
        )
    };
    task(h, heading, move || {
        let report = network::run_with_input(
            &target.host,
            &target.owner,
            &r.pod,
            change,
            Some(r.source),
            network::Upload {
                proxy: manual.as_deref(),
                ca: None,
            },
        )?;
        Ok((String::new(), Next::Network(Box::new(Ok(report)))))
    });
    Ok(())
}

fn external_label(r: &Report) -> String {
    let out = &r.outbound;
    let status = match out.state.as_str() {
        "dns" => t("DNS 확인 실패", "DNS lookup failed").to_owned(),
        "https" => failure_reason(&out.failure).to_owned(),
        "tls" => format!(
            "{} · HTTP {}",
            t("DNS·TLS 정상", "DNS and TLS OK"),
            out.status.unwrap_or_default()
        ),
        _ => t("확인 불가", "Unavailable").to_owned(),
    };
    format!("{}    ·    {status}", t("Pod 외부 통신", "Pod outbound"))
}

fn addresses(values: &[std::net::Ipv4Addr]) -> String {
    values
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn outbound_question(r: &Report, action: Change) -> String {
    let m = &r.outbound;
    let name = &r.pod.name;
    if matches!(action, Change::DisableOutboundAuto(_)) {
        return t(&format!("‘{name}’의 자동 갱신을 끌까요?\n\n현재 UFW 허용 규칙은 유지합니다. 이후 주소가 바뀌면 앱에서 직접 갱신해야 합니다."),
        &format!("Stop automatic refresh for {name}?\n\nKeep the current UFW rules. Future address changes will require a manual refresh.")).to_owned();
    }
    if matches!(action, Change::RevokeOutbound(_)) {
        return t(&format!("‘{name}’의 외부 통신 허용 규칙 {}개를 취소할까요?\n\n자동 갱신도 함께 제거됩니다. 이 Pod를 사용하는 모든 PC에서 외부 모델 요청이 실패할 수 있습니다. PC 접속 규칙은 유지합니다.",m.owned),
            &format!("Remove {} outbound rules for {name}?\n\nStops automatic refresh too. All PCs using this Pod may lose model access. Incoming access is preserved.",m.owned)).to_owned();
    }
    let source = m.ip.map(|ip| ip.to_string()).unwrap_or_default();
    let dns = if m.dns.is_empty() {
        t("변경 없음", "No change").to_owned()
    } else {
        addresses(&m.dns)
    };
    let dst = addresses(&m.https);
    let domains = m.domains();
    if matches!(action, Change::EnableOutboundAuto(_)) {
        let upgrade = if setup::legacy_control() {
            t(
                "\n설치 기록 확인 후 이 계정의 cavectl도 갱신합니다.",
                "\nThe managed cavectl will also be updated after checking its receipt.",
            )
        } else {
            ""
        };
        return t(&format!("‘{name}’에 외부 통신을 허용하고 자동 갱신을 켤까요?\n\nPod    {source}  (IP 및 MAC 한정)\nDNS    UDP/TCP 53    {dns}\n{domains}    TCP 443    {dst}\n\nLinux에 이 Pod 전용 systemd 타이머를 등록합니다. 시작 시와 5분마다 확인해 Pod IP·MAC과 위 도메인의 공인 IPv4 변경을 UFW에 반영합니다. 같은 IP의 다른 서비스도 연결될 수 있습니다. 새 DNS 서버와 PC 접속은 자동 허용하지 않습니다.{upgrade}"),
          &format!("Allow and automatically refresh outbound access for {name}?\n\nPod    {source}  (IP and MAC)\nDNS    UDP/TCP 53    {dns}\n{domains}    TCP 443    {dst}\n\nInstall a per-Pod systemd timer on Linux. At startup and every five minutes update UFW for this Pod's IP/MAC and the public IPv4 addresses of the listed hosts. Other services at those IPs may be reachable. New resolvers and inbound clients are not authorized.{upgrade}")).to_owned();
    }
    let replace = if m.stale {
        t(
            "이 앱이 이전에 등록한 외부 규칙을 교체합니다.\n",
            "Replaces previous outbound rules from this app.\n",
        )
    } else {
        ""
    };
    t(&format!("‘{name}’에 다음 목적지로의 외부 통신을 허용할까요?\n\nPod    {source}  (IP 및 MAC 한정)\nDNS    UDP/TCP 53    {dns}\n{domains}    TCP 443    {dst}\n\n{replace}UFW에 저장합니다. IP 기반 허용이므로 같은 IP를 쓰는 다른 서비스도 연결될 수 있습니다. 주소가 바뀌면 재검사하세요."),
      &format!("Allow outbound access from {name}?\n\nPod    {source}  (IP and MAC)\nDNS    UDP/TCP 53    {dns}\n{domains}    TCP 443    {dst}\n\n{replace}Saves UFW rules. Other services at these IPs may also be reachable. Recheck after address changes.")).to_owned()
}

pub(super) fn render_outbound(h: HWND) -> i32 {
    for id in [OUT_SOURCE, OUT_STATE, OUT_DNS, OUT_HTTPS, OUT_NOTICE] {
        set(h, id, "")
    }
    enable(h, OUT_ALLOW, false);
    enable(h, OUT_AUTO, false);
    enable(h, OUT_AUTO_STOP, false);
    enable(h, OUT_REVOKE, false);
    enable(h, PROXY_SAVE, false);
    enable(h, PROXY_UNDO, false);
    enable(h, PROXY_URL, false);
    set(h, PROXY_URL, "");
    let Some(r) = current(h) else {
        return OUT_RETRY;
    };
    let m = &r.outbound;
    if m.policy == "owner" {
        set(h, OUT_STATE, &external_label(&r));
        if let Some(plan) = &m.proxy {
            let can_set = r.gateway.online() && plan.can_set();
            let can_undo = r.gateway.online() && plan.can_undo();
            enable(h, PROXY_SAVE, can_set);
            enable(h, PROXY_URL, can_set);
            enable(h, PROXY_UNDO, can_undo);
            if can_set && let Some(endpoint) = &plan.address {
                set(h, PROXY_URL, endpoint)
            }
            set(h, OUT_NOTICE, proxy_note(&plan.mode));
            if can_set {
                return if plan.address.is_some() {
                    PROXY_SAVE
                } else {
                    PROXY_URL
                };
            }
        } else {
            set(
                h,
                OUT_NOTICE,
                t(
                    "이 Pod의 소유자 계정과 같은 LAN의 직접 SSH 연결을 확인한 뒤 다시 검사하세요.",
                    "Recheck from a direct LAN connection with the SSH account that owns the Pod.",
                ),
            );
        }
        return OUT_RETRY;
    }
    let ip =
        m.ip.map(|i| i.to_string())
            .unwrap_or_else(|| t("사용 불가", "Unavailable").into());
    set(
        h,
        OUT_SOURCE,
        &format!(
            "Pod  {ip}    ·    {}    ·    {}  {}",
            policy(&r),
            t("저장된 규칙", "Saved rules"),
            m.owned
        ),
    );
    let automation = match m.auto.as_str() {
        "on" => t("자동 갱신 켜짐", "Auto-refresh on"),
        "review" => t("승인 범위 확인 필요", "Review approval"),
        "paused" => t("자동 갱신 중단됨", "Timer inactive"),
        "conflict" => t("타이머 설정 확인 필요", "Timer conflict"),
        _ => t("자동 갱신 꺼짐", "Auto-refresh off"),
    };
    set(
        h,
        OUT_STATE,
        &format!("{}  ·  {automation}", external_label(&r)),
    );
    let dns = if m.dns.is_empty() {
        t("추가 허용 없음", "No rule requested").to_owned()
    } else {
        addresses(&m.dns)
    };
    set(h, OUT_DNS, &format!("DNS     UDP / TCP 53\r\n{dns}"));
    let web = if m.https.is_empty() {
        t("대상 확인 불가", "Destinations unavailable").to_owned()
    } else {
        addresses(&m.https)
    };
    set(
        h,
        OUT_HTTPS,
        &format!("{}     TCP 443\r\n{web}", m.domains()),
    );
    let note = match m.policy.as_str() {
        "ready" if m.stale => t(
            "Pod 또는 목적지 주소가 변경됐습니다. 새 규칙을 확인해 갱신하세요.",
            "The Pod or destination changed. Review and refresh its rules.",
        ),
        "ready" if m.can_apply => t(
            "이 Pod에만 적용하고 UFW에 저장합니다. 기기를 추가할 때마다 다시\r\n허용할 필요가 없습니다. 주소가 바뀌면 재검사하세요.",
            "Saved to UFW for this Pod. No repeat approval for new devices.\r\nRecheck if addresses change.",
        ),
        "ready" if m.reachable() => t(
            "외부 HTTPS까지 연결됩니다. 연결 검사에서 실제 Codex 요청도 보낼 수 있습니다.",
            "HTTPS is reachable. Run a live Codex test from the check page.",
        ),
        "owner" => t(
            "일반 계정으로는 검사만 가능합니다. 서버에서 허용이 필요합니다.",
            "This account can inspect only. Check access on the server.",
        ),
        "proxy" => t(
            "Pod에 별도 프록시가 있어 직접 통신 규칙을 추가하지 않습니다.",
            "The Pod has its own proxy. Direct firewall changes are disabled.",
        ),
        "resolver" => t(
            "Pod DNS를 호스트 DNS와 대조하지 못했습니다. 대상 주소를 확인하세요.",
            "The resolver is not a verified host DNS server. Check its address.",
        ),
        "resolve" => t(
            "Linux 호스트의 DNS로 목적지 IP를 확인하지 못했습니다.",
            "The Linux host could not resolve the destination.",
        ),
        "source" => t(
            "SSH 연결과 실제 PC의 주소가 다릅니다. 직접 연결로 다시 검사하세요.",
            "The SSH source differs. Recheck on a direct connection.",
        ),
        "conflict" => t(
            "저장된 규칙이 수정됐습니다. 기존 규칙을 확인하세요.",
            "A saved rule was edited. Check the existing rules.",
        ),
        _ => t(
            "자동 허용 불가. Pod 상태, 전달 경로와 Linux의 UFW 설정을 확인하세요.",
            "Cannot apply rules. Check the Pod, routing and UFW configuration.",
        ),
    };
    set(h, OUT_NOTICE, note);
    set(
        h,
        OUT_ALLOW,
        if m.stale {
            t("규칙 갱신…", "Refresh rules…")
        } else {
            t("현재 주소만 허용…", "Fixed rules…")
        },
    );
    set(
        h,
        OUT_AUTO,
        if m.can_apply {
            t("허용 및 자동 갱신…", "Allow and refresh…")
        } else {
            t("자동 갱신 켜기…", "Enable auto-refresh…")
        },
    );
    enable(h, OUT_AUTO, m.can_enable_auto());
    enable(h, OUT_AUTO_STOP, m.can_disable_auto());
    enable(h, OUT_ALLOW, m.can_allow_fixed());
    enable(h, OUT_REVOKE, m.owned > 0 && m.auto != "conflict");
    if m.can_enable_auto() {
        OUT_AUTO
    } else if m.can_allow_fixed() {
        OUT_ALLOW
    } else {
        OUT_BACK
    }
}

#[cfg(test)]
mod proxy_tests {
    use super::*;
    #[test]
    fn select_only_a_reviewed_proxy_action() {
        let plan = caveman_pod_proxy::config::inspect("pod", "", "proxy:3128");
        assert_eq!(
            proxy_choice(&plan, "HTTP://PROXY:3128/", false).unwrap(),
            (Change::UseProxy(plan.review), None)
        );
        assert_eq!(
            proxy_choice(&plan, "office:3128", false).unwrap(),
            (
                Change::SetProxy(plan.review),
                Some("http://office:3128".into())
            )
        );
        for invalid in [
            "",
            "http://u:p@service",
            "localhost:1337",
            "http://127.0.0.1:8080",
            "https://a\nKEY=X",
        ] {
            assert!(proxy_choice(&plan, invalid, false).is_err());
        }
        assert!(proxy_choice(&plan, "", true).is_err());
        let file = caveman_pod_proxy::config::install("pod", "", "http://proxy:3128").unwrap();
        let saved = caveman_pod_proxy::config::inspect("pod", &file, "");
        assert_eq!(
            proxy_choice(&saved, "", true).unwrap(),
            (Change::UndoProxy(saved.review), None)
        );
        assert!(proxy_choice(&saved, "new:3128", false).is_err());
        let custom = caveman_pod_proxy::config::inspect("pod", "HTTPS_PROXY=http://corp", "");
        assert!(
            proxy_choice(&custom, "", true).is_err()
                && proxy_choice(&custom, "new:3128", false).is_err()
        );
    }
}
