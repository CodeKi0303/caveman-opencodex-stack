//! One owner-checked enrollment. The native confirmation scopes the entire
//! operation to one Pod and this PC. No new inbound clients or arbitrary
//! outbound destinations can be supplied by the renderer.
use super::*;
use crate::{
    bootstrap, image,
    network::{self, Change, Report},
    ssh::{self, Pod},
};
use std::sync::atomic::AtomicU8;

pub(super) const CHANGED: u32 = WM_APP + 107;
static STEP: AtomicU8 = AtomicU8::new(0);
pub(super) fn phase() -> u8 {
    STEP.load(Ordering::Acquire)
}
pub(super) fn progress() -> Option<&'static str> {
    match phase() {
        1 => Some(t("Codex CLI를 준비합니다.", "Preparing Codex CLI.")),
        2 => Some(t(
            "서버와 설치 도구를 확인합니다.",
            "Checking the server and its tools.",
        )),
        3 => Some(t("개인 Pod를 시작합니다.", "Starting your personal Pod.")),
        4 => Some(t("서버 연결을 확인합니다.", "Verifying connectivity.")),
        5 => Some(t(
            "이 PC에 연결하고 모델을 동기화합니다.",
            "Connecting this PC and syncing models.",
        )),
        _ => None,
    }
}
fn step(window: usize, n: u8) {
    STEP.store(n, Ordering::Release);
    unsafe {
        PostMessageW(window as HWND, CHANGED, 0, 0);
    }
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        STEP.store(0, Ordering::Release);
    }
}

pub(super) struct ResultPage {
    target: setup::Target,
    state: bootstrap::Readiness,
    selected: Option<Pod>,
    created: bool,
    report: Option<Report>,
    connected: bool,
    notice: String,
    failed: bool,
}
pub(super) fn present(h: HWND, page: ResultPage) {
    setup::inspected(h, page.target, page.state);
    if let Some(pod) = page.selected {
        setup::pod_result(
            h,
            pod,
            if page.created {
                Action::Install
            } else {
                Action::Status
            },
        );
    }
    if page.connected && !page.report.as_ref().is_some_and(lan::proxy_first) {
        show_page(h, LOCAL)
    } else if let Some(r) = page.report {
        lan::finished_check(h, Ok(r));
    }
    if !page.notice.is_empty() {
        feedback(h, &page.notice, page.failed);
    }
}

pub(super) fn confirmation(
    target: &setup::Target,
    name: &str,
    forward: bool,
    web: bool,
    create: bool,
    network: bool,
    tools: bool,
) -> String {
    let mut parts = vec![format!("{}  ·  {}  ·  {name}", target.host, target.owner)];
    if tools {
        parts.push(
            t(
                "이 계정에 필요한 Linux 구성 요소를 설치합니다.",
                "Install missing Linux components for this account.",
            )
            .to_owned(),
        );
    }
    if create {
        parts.push(
            t(
                "개인 Pod를 만들고 이 PC를 연결할까요?",
                "Create a personal Pod and connect this PC?",
            )
            .to_owned(),
        );
    } else {
        parts.push(
            t(
                "이 PC를 선택한 Pod에 연결할까요?",
                "Connect this PC to the selected Pod?",
            )
            .to_owned(),
        );
    }
    parts.push(
        t(
            "Codex가 없으면 사용자 폴더에 설치하고 터미널 경로를 추가합니다.",
            "Install Codex for this user and add it to PATH if missing.",
        )
        .to_owned(),
    );
    if web {
        parts.push(
            t(
                "이 PC에 OpenCodex 웹 편집을 포함합니다.",
                "Include dashboard editing on this PC.",
            )
            .to_owned(),
        );
    }
    if network && target.owner == "root" {
        let destinations = if forward {
            "chatgpt.com"
        } else {
            "chatgpt.com, auth.openai.com"
        };
        let ports = if web {
            t("일반·웹", "gateway and web")
        } else {
            t("일반", "gateway")
        };
        parts.push(t(&format!("필요한 경우 이 PC의 {ports} 접속과 이 Pod의 DNS 및 {destinations} HTTPS를 허용하고 자동 갱신합니다."),
           &format!("If needed, allow {ports} access from this PC and auto-refresh DNS and HTTPS rules for {destinations} on this Pod.")).to_owned());
    }
    if forward {
        parts.push(t("기기 로그인 정보가 이 서버로 전달될 수 있습니다. 신뢰하는 서버인지 확인하세요.",
        "This server may receive the device’s Codex credentials. Use only a trusted server.").to_owned());
    }
    parts.join("\n")
}
pub(super) fn finish_login(window: usize, note: String) -> String {
    if win_cli::signed() == Some(false) && client::load().is_ok_and(|p| p.mode == "forward") {
        return match oauth::windows_login(window) {
            Ok(s) => format!("{note}\r\n{s}"),
            Err(_) => t(
                "Caveman 연결을 유지했습니다. 이 PC에서 Codex CLI 로그인을 마쳐 주세요.",
                "Caveman is connected. Complete Codex CLI sign-in on this PC.",
            )
            .into(),
        };
    }
    note
}
enum Destination {
    First,
    New { command: String, bundled: bool },
    Existing(Pod),
}
struct Plan {
    target: setup::Target,
    name: String,
    web: bool,
    forward: bool,
    destination: Destination,
}

pub(super) fn begin(h: HWND, id: i32) -> Result<()> {
    let first = id == QUICK_FIRST;
    let target = if first {
        setup::first_target(h)?
    } else {
        setup::selected(h)?
    };
    let (name, web, forward, destination) = match (PAGE.load(Ordering::Relaxed), id) {
        (PREPARE, QUICK_FIRST) => ("opencodex".to_string(), true, false, Destination::First),
        (NEW_POD, QUICK_NEW) => {
            let name = text(h, POD_NAME).trim().to_owned();
            ensure!(
                admin::pod(&name)
                    && !setup::exists(&name)
                    && setup::count().is_some_and(|n| n < setup::MAX_PODS),
                "{}",
                t(
                    "서버 이름과 기존 Pod 목록을 확인하세요.",
                    "Check the Pod name and inventory."
                )
            );
            let custom = text(h, INSTALL_IMAGE);
            let bundled = custom.trim().is_empty();
            let image = if bundled { image::TAG } else { custom.trim() };
            let forward = checked(h, FORWARD);
            let web = !text(h, ADMIN_PORT).trim().is_empty();
            let mut command =
                admin::command(Action::Install, &name, text(h, BIND).trim(), image, forward)
                    .context(t(
                        "서버의 LAN 주소와 이미지를 확인하세요.",
                        "Check the LAN address and image.",
                    ))?;
            command.push_str(&setup::port_args(h)?);
            (name, web, forward, Destination::New { command, bundled })
        }
        (PODS, QUICK_EXISTING) => {
            let p = setup::current(h)
                .filter(|p| p.active && p.fingerprint.as_deref().is_some_and(admin::fingerprint))
                .context(t("실행 중인 Pod를 선택하세요.", "Choose a running Pod."))?;
            (
                p.name.clone(),
                p.admin_port.is_some(),
                p.forward,
                Destination::Existing(p),
            )
        }
        _ => anyhow::bail!("Setup selection changed"),
    };
    let mut approval = confirmation(
        &target,
        &name,
        forward,
        web,
        id != QUICK_EXISTING,
        true,
        first,
    );
    if let Destination::New { bundled: false, .. } = &destination {
        approval.push_str(&format!(
            "\n{}   {}",
            t("사용자 지정 이미지", "Custom image"),
            text(h, INSTALL_IMAGE)
        ));
    }
    if !first && (setup::legacy_control() || setup::legacy_issuer()) {
        approval.push_str(t(
            "\n필요한 서버 도구도 갱신합니다.",
            "\nUpdate the required server tools.",
        ));
    }
    if client::is_applied()? {
        approval.push_str(t(
            "\n기존 앱 연결을 전환할 수 있습니다.",
            "\nThis may switch the current app connection.",
        ));
    }
    if !confirm(h, &approval) {
        return Ok(());
    }
    let addr = h as usize;
    STEP.store(1, Ordering::Release);
    task(h, progress().unwrap(), move || {
        let _reset = Reset;
        let page = run(
            addr,
            Plan {
                target,
                name,
                web,
                forward,
                destination,
            },
        )?;
        Ok((String::new(), Next::Quick(Box::new(page))))
    });
    Ok(())
}

fn run(window: usize, plan: Plan) -> Result<ResultPage> {
    let Plan {
        target,
        name,
        web,
        forward,
        destination,
    } = plan;
    win_cli::prepare()?;
    step(window, 2);
    let first = matches!(destination, Destination::First);
    let created = !matches!(destination, Destination::Existing(_));
    let mut state = if first {
        bootstrap::install(&target.host, &target.owner)?
    } else {
        bootstrap::inspect(&target.host, &target.owner)?
    };
    ensure!(state.owner == target.owner, "SSH account changed");
    let mut selected = None;
    let mut report = None;
    let mut connected = false;
    let outcome = (|| -> Result<String> {
        if !state.ready || state.pods.is_none() {
            anyhow::bail!(
                "{}",
                t(
                    "설치 상태와 기존 서버를 확인한 뒤 다시 시도하세요.",
                    "Check the installation and Pod list first."
                )
            );
        }
        if first && state.pods.as_ref().is_some_and(|v| !v.is_empty()) {
            return Ok(t(
                "기존 Pod가 있습니다. 연결할 서버를 선택하세요.",
                "Found existing Pods. Choose one to connect.",
            )
            .into());
        }
        if state.legacy_control {
            bootstrap::update_controller(&target.host, &target.owner)?;
            state.legacy_control = false;
        }
        if state.legacy_issuer {
            state = bootstrap::update_issuer(&target.host, &target.owner)?;
        }
        let pods = state.pods.as_ref().context("Pod inventory unavailable")?;
        let p = match destination {
            Destination::Existing(expected) => {
                ensure!(
                    pods.contains(&expected),
                    "{}",
                    t(
                        "대상 Pod가 변경되었습니다. 다시 선택하세요.",
                        "Pod identity changed. Select it again."
                    )
                );
                expected
            }
            create => {
                ensure!(
                    pods.len() < setup::MAX_PODS && !pods.iter().any(|p| p.name == name),
                    "Pod already exists"
                );
                let (command, bundled) = match create {
                    Destination::New { command, bundled } => (command, bundled),
                    Destination::First => {
                        let Some(ip) = state.lan.filter(|ip| ip.is_private()) else {
                            return Ok(t(
                                "서버 LAN 주소를 입력하세요.",
                                "Enter the server LAN address.",
                            )
                            .into());
                        };
                        let cmd = admin::command(
                            Action::Install,
                            &name,
                            &ip.to_string(),
                            image::TAG,
                            false,
                        )
                        .context("Invalid Pod plan")?;
                        (format!("{cmd} --port auto --admin-port auto"), true)
                    }
                    _ => unreachable!(),
                };
                step(window, 3);
                if bundled {
                    image::load_image(&target.host, &target.owner)?;
                }
                let installed = ssh::pod_operation(
                    &target.host,
                    &target.owner,
                    &command,
                    Action::Install,
                    &name,
                )?;
                ensure!(
                    installed.forward == forward && installed.admin_port.is_some() == web,
                    "Unexpected Pod configuration"
                );
                installed
            }
        };
        ensure!(
            p.active,
            "{}",
            t("서버가 중지되어 있습니다.", "Pod is stopped.")
        );
        selected = Some(p.clone());
        step(window, 4);
        let mut r = network::run(&target.host, &target.owner, &p, Change::Check, None)?;
        let source = r.source;
        for direction in [Direction::Incoming, Direction::Outgoing] {
            if let Some(change) = permission(&r, &target.owner, web, direction) {
                report = Some(r.clone());
                r = network::run(&target.host, &target.owner, &p, change, Some(source))?;
            }
        }
        let edit = web && r.admin.is_some_and(network::Endpoint::online);
        let external = r.outbound.reachable();
        report = Some(r);
        let current = report.as_ref().unwrap();
        ensure!(
            current.gateway.online(),
            "{}",
            t(
                "이 PC의 서버 접속을 확인하세요.",
                "Check access from this PC."
            )
        );
        step(window, 5);
        let message = pod::pair_verified(&target, current, edit)?;
        connected = true;
        let note = finish_login(window, message);
        if !external || web && !edit {
            return Ok(format!(
                "{note}\r\n{}",
                t(
                    "서버 연결 검사에서 웹 또는 외부 통신을 확인하세요.",
                    "Review web or outbound connectivity under Check connection."
                )
            ));
        }
        Ok(note)
    })();
    let failed = outcome.is_err();
    let notice = outcome.unwrap_or_else(|e| e.to_string());
    if failed
        && selected.is_none()
        && let Ok(fresh) = bootstrap::inspect(&target.host, &target.owner)
        && fresh.owner == target.owner
    {
        state = fresh;
    }
    Ok(ResultPage {
        target,
        state,
        selected,
        created,
        report,
        connected,
        notice,
        failed,
    })
}

#[derive(Clone, Copy)]
enum Direction {
    Incoming,
    Outgoing,
}
fn permission(r: &Report, owner: &str, web: bool, direction: Direction) -> Option<Change> {
    if owner != "root"
        || !r.same_source
        || !r.pod.active
        || !r.source.is_private()
        || r.pod
            .fingerprint
            .as_deref()
            .is_none_or(|pin| !admin::fingerprint(pin))
    {
        return None;
    }
    match direction {
        Direction::Incoming => r.selection(r.can_offer(false), web && r.can_offer(true)),
        Direction::Outgoing
            if r.gateway.online()
                && r.outbound.oauth != r.pod.forward
                && r.outbound.auto == "off"
                && r.outbound.can_enable_auto()
                && r.outbound.can_apply
                && matches!(r.outbound.state.as_str(), "dns" | "https")
                && r.outbound.owned == 0 =>
        {
            Some(Change::EnableOutboundAuto(r.outbound.review))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::{Endpoint, Outbound, State};
    fn fixture() -> Report {
        let healthy = Endpoint {
            state: State::Timeout,
            healthy: true,
            blocked: true,
            managed: false,
        };
        Report {
            pod: Pod {
                name: "dev".into(),
                fingerprint: Some("a".repeat(64)),
                inactive: None,
                ip: "192.168.70.61".parse().unwrap(),
                port: 18787,
                admin_port: Some(18801),
                active: true,
                forward: false,
            },
            source: "192.168.70.153".parse().unwrap(),
            gateway: healthy,
            admin: Some(healthy),
            policy: "ready".into(),
            can_revoke: false,
            change: Change::Check,
            changed: 0,
            certificate: vec![1],
            same_source: true,
            outbound: Outbound {
                oauth: true,
                auto: "off".into(),
                state: "dns".into(),
                policy: "ready".into(),
                can_apply: true,
                ip: Some("10.88.0.2".parse().unwrap()),
                https: vec!["1.1.1.1".parse().unwrap()],
                review: [13; 32],
                ..Default::default()
            },
        }
    }
    #[test]
    fn first_link_is_scoped_to_the_confirmed_source_and_pod() {
        use Direction::*;
        let mut r = fixture();
        assert_eq!(
            permission(&r, "root", true, Incoming),
            Some(Change::AllowBoth)
        );
        assert_eq!(
            permission(&r, "root", false, Incoming),
            Some(Change::AllowGateway)
        );
        assert_eq!(permission(&r, "root", true, Outgoing), None);
        r.gateway.state = State::Online;
        assert_eq!(
            permission(&r, "root", true, Incoming),
            Some(Change::AllowAdmin)
        );
        assert_eq!(permission(&r, "root", false, Incoming), None);
        assert_eq!(
            permission(&r, "root", true, Outgoing),
            Some(Change::EnableOutboundAuto([13; 32]))
        );
        for dir in [Incoming, Outgoing] {
            assert_eq!(permission(&r, "user", true, dir), None);
            let mut bad = r.clone();
            bad.same_source = false;
            assert_eq!(permission(&bad, "root", true, dir), None);
            bad = r.clone();
            bad.pod.fingerprint = None;
            assert_eq!(permission(&bad, "root", true, dir), None);
        }
    }
    #[test]
    fn leave_existing_rules_and_custom_policies_alone() {
        let mut r = fixture();
        r.gateway.state = State::Online;
        for mode in ["on", "paused", "review", "conflict", ""] {
            r.outbound.auto = mode.into();
            assert_eq!(permission(&r, "root", true, Direction::Outgoing), None);
        }
        r.outbound.auto = "off".into();
        r.outbound.oauth = false;
        assert_eq!(permission(&r, "root", true, Direction::Outgoing), None);
        r.outbound.oauth = true;
        r.outbound.owned = 2;
        assert_eq!(permission(&r, "root", true, Direction::Outgoing), None);
        r.outbound.owned = 0;
        for policy in ["source", "conflict", "proxy", "mapping", "owner"] {
            r.outbound.policy = policy.into();
            assert_eq!(permission(&r, "root", true, Direction::Outgoing), None);
        }
        r.gateway.state = State::Tls;
        r.admin = None;
        assert_eq!(permission(&r, "root", true, Direction::Incoming), None);
    }
}
