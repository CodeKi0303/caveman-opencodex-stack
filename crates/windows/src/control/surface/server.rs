use super::*;

pub(super) fn owner(h: HWND) -> String {
    let host = text(h, DEST);
    let name = setup::name(h);
    match (host.is_empty(), name.is_empty()) {
        (false, false) => format!("{host}   /   {name}"),
        (false, true) => host,
        _ => t("내 서버", "My server").to_owned(),
    }
}
pub(super) fn render(f: &mut Flow<'_>) {
    match page() {
        REMOTE => ssh(f),
        PREPARE => prepare(f),
        PODS => pods(f),
        NEW_POD => create(f),
        NETWORK_PAGE => connectivity(f),
        OUTBOUND_PAGE => egress(f),
        _ => {
            f.head("CaveCodex Hub", &f.field(HEADER), Some(back_btn()));
            f.info(DESCRIPTION);
        }
    }
}
fn step(f: &mut Flow<'_>, n: u8, title: &str) {
    f.head(
        &format!(
            "{n} / 4   ·   {}",
            t("내 서버 준비", "Personal server setup")
        ),
        title,
        None,
    );
    f.meter(n, 4);
}
fn ssh(f: &mut Flow<'_>) {
    step(f, 1, t("SSH로 서버 찾기", "Find a server via SSH"));
    f.input(
        DEST,
        t("SSH 별칭 또는 접속 주소", "SSH alias or destination"),
    );
    f.hint(t(
        "Windows에 저장된 SSH 키를 먼저 사용합니다. 필요한 경우에만 암호를 묻습니다.",
        "Uses your Windows SSH keys and asks for a password only when needed.",
    ));
    let mut buttons = vec![go(t("이전", "Back"), LOCAL).link()];
    if ready(f.h, RESUME_SETUP) {
        buttons.push(go(t("이전 검사 결과", "Previous result"), RESUME_SETUP));
    }
    buttons.push(
        go(t("접속 확인", "Check connection"), SSH_CONNECT)
            .main()
            .when(!f.field(DEST).trim().is_empty()),
    );
    f.buttons(buttons);
}
fn prepare(f: &mut Flow<'_>) {
    let first = setup::first_available();
    step(
        f,
        2,
        if first {
            t("내 서버 준비", "Set up my server")
        } else {
            t("설치 환경 확인", "Check requirements")
        },
    );
    f.row(
        t("SSH 연결", "SSH connection"),
        &f.field(PREP_TARGET),
        vec![status_btn(t("연결됨", "Connected"), true)],
    );
    if first {
        if f.fold(0, t("고급 설정", "Advanced settings")) {
            f.info(PREP_INFO);
            f.buttons(vec![go(
                t("설치 도구만 준비", "Prepare tools only"),
                PREP_INSTALL,
            )]);
        }
        f.buttons(vec![
            go(t("이전", "Back"), EDIT_TARGET).link(),
            go(
                t("설치하고 이 PC 연결", "Install and connect this PC"),
                QUICK_FIRST,
            )
            .main(),
        ]);
    } else {
        f.y += 12;
        f.notice(
            t("Linux 도구", "Linux tools"),
            &f.field(PREP_INFO),
            !ready(f.h, PREP_INSTALL),
        );
        f.buttons(vec![
            go(t("접속 대상 변경", "Change host"), EDIT_TARGET).link(),
            go(t("다시 검사", "Check again"), RECHECK),
            go(f.field(PREP_INSTALL), PREP_INSTALL).main(),
        ]);
    }
}
fn pods(f: &mut Flow<'_>) {
    step(f, 3, t("내 서버 선택", "Choose my server"));
    let count = setup::count().unwrap_or_default();
    f.row(
        &format!("{}   ·   {count}", t("내 Pod", "My Pods")),
        &f.field(PREP_TARGET),
        vec![go(t("목록 갱신", "Refresh list"), REFRESH_PODS).link()],
    );
    f.y += 14;
    let selected = setup::current(f.h);
    for i in 0..count {
        if let Some(pod) = setup::pod_at(i) {
            let selected = selected.as_ref().is_some_and(|p| p.name == pod.name);
            f.tile(
                btn(&pod.name, Tap::SelectPod(i))
                    .mark("Pod")
                    .note(format!("{}    ·    {}", pod.endpoint(), pod.status()))
                    .style(Style::Choice(selected)),
            );
        }
    }
    if let Some(pod) = selected {
        let main = if pod.active {
            go(t("이 PC 연결", "Connect this PC"), QUICK_EXISTING)
        } else {
            go(t("시작", "Start"), 213)
        };
        f.buttons(vec![
            go(t("연결 파일 발급", "Issue file"), TO_ISSUE).link(),
            go(t("연결 검사", "Check connection"), TO_NETWORK),
            go(t("구성 및 로그인", "Pod & sign-in"), POD_HUB),
            main.main(),
        ]);
        if f.fold(1, t("서버 유지보수", "Maintenance")) {
            f.row(
                &pod.name,
                t(
                    "이 Pod를 사용하는 모든 기기에 영향을 줄 수 있습니다.",
                    "May affect every device on this Pod.",
                ),
                vec![go(t("상태 확인", "Status"), 211).link()],
            );
            f.buttons(vec![
                go(t("시작", "Start"), 213),
                go(t("중지…", "Stop…"), 214),
                go(t("다시 시작…", "Restart…"), 215),
                go(t("장치 및 로그인", "Devices and login"), TO_ACCESS),
                go(t("Pod 삭제…", "Delete Pod…"), TO_DELETE).danger(),
            ]);
        }
    } else if count == 0 {
        f.notice(
            t("등록된 Pod가 없습니다", "No registered Pods"),
            t(
                "이 계정에서 새 Pod를 설치할 수 있습니다.",
                "You can install a Pod with this login.",
            ),
            false,
        );
    }
    f.buttons(vec![
        go(t("접속 대상 변경", "Change host"), CHANGE_SERVER).link(),
        go(t("이 PC로", "This PC"), LOCAL).link(),
        go(t("＋ 새 Pod 설치", "＋ Install a Pod"), TO_NEW),
    ]);
}
fn create(f: &mut Flow<'_>) {
    f.head(
        &f.field(DEST),
        t("개인 서버 만들기", "Create a personal server"),
        Some(go(t("이전", "Back"), BACK_NEW)),
    );
    f.input(POD_NAME, t("서버 이름", "Pod name"));
    let missing = f.ui.manual_address;
    if missing {
        f.input(BIND, t("서버 LAN IP", "Server LAN IP"));
    }
    if f.fold(1, t("고급 설정", "Advanced settings")) {
        if !missing {
            f.input(BIND, t("서버 LAN IP", "Server LAN IP"));
        }
        f.check(
            FORWARD,
            t(
                "기기별 Codex 인증 전달",
                "Forward Codex sign-in from each device",
            ),
        );
        f.hint(if checked(f.h, FORWARD) {
            t(
                "기기에서 로그인한 계정 정보를 서버로 전달할 수 있습니다.",
                "The chosen server can receive device credentials.",
            )
        } else {
            t(
                "개인 Pod의 OpenCodex 계정 풀을 사용합니다.",
                "Uses your private Pod's OpenCodex account pool.",
            )
        });
        f.check_custom(
            t("OpenCodex 웹 화면 사용", "Enable OpenCodex dashboard"),
            f.ui.web,
            Tap::Web,
            true,
        );
        f.input(
            GATEWAY_PORT,
            t("일반 포트 · 비우면 자동", "Gateway port · blank for auto"),
        );
        if f.ui.web {
            f.input(
                ADMIN_PORT,
                t("웹 포트 · 비우면 자동", "Web port · blank for auto"),
            )
        }
        f.check(
            PORT_FALLBACK,
            t(
                "포트가 사용 중이면 다른 번호 선택",
                "Choose another port when occupied",
            ),
        );
        f.input(
            INSTALL_IMAGE,
            t(
                "서버 이미지 · 비우면 동봉 이미지",
                "Server image · blank for bundled image",
            ),
        );
        if f.fold(2, t("설치 버전", "Bundled versions")) {
            pod_pages::bundle(f, None)
        }
        f.buttons(vec![go(t("서버만 설치…", "Install server only…"), 212)]);
    }
    f.buttons(vec![
        go(
            t("설치하고 이 PC 연결", "Install and connect this PC"),
            QUICK_NEW,
        )
        .main(),
    ]);
}
fn connectivity(f: &mut Flow<'_>) {
    let selected = setup::current(f.h);
    let out = lan::external_status(f.h).unwrap_or_default();
    let ok = ready(f.h, QUICK_CONNECT);
    let blocked = out["stale"] == true
        || matches!(out["state"].as_str(), Some("dns" | "https"))
        || matches!(out["auto"].as_str(), Some("conflict" | "review" | "paused"));
    let deployed = lan::deployment_note();
    step(
        f,
        4,
        if deployed.is_some() {
            t("이미지 교체 후 연결 확인", "Verify image change")
        } else {
            t("연결 확인", "Connection check")
        },
    );
    if let Some(note) = &deployed {
        f.notice(t("이미지 작업 결과", "Image update"), note, false);
    }
    if let Some(p) = &selected {
        f.row(
            &p.name,
            &p.endpoint(),
            vec![status_btn(p.status(), p.active)],
        );
    }
    f.row(
        t("이 PC에서 서버로", "This PC to Pod"),
        &f.field(NET_SERVICE),
        vec![status_btn(
            if ok {
                t("정상", "Connected")
            } else {
                t("확인 필요", "Check")
            },
            ok,
        )],
    );
    if selected.is_some_and(|p| p.admin_port.is_some()) {
        f.row(t("원본 웹", "Dashboard"), &f.field(NET_ADMIN), vec![])
    }
    let mut transport = f.field(NET_EXTERNAL);
    if out["auto"] == "on" {
        transport.push_str(t(" · 자동 갱신 켜짐", " · Auto-refresh on"));
    }
    let review = go(
        if out["policy"] == "owner" && lan::proxy(f.h).is_some() {
            t("프록시 및 CA", "Proxy and CA")
        } else if blocked && out["canApply"] == true {
            t("허용 범위 검토", "Review access")
        } else {
            t("외부 통신 및 CA", "Outbound and CA")
        },
        NET_EGRESS,
    );
    f.row(
        t("서버에서 외부로", "Pod to Internet"),
        &transport,
        vec![if blocked {
            review.main()
        } else {
            review.link()
        }],
    );
    f.info(NET_GUIDE);
    if [NET_CHECK_SERVICE, NET_CHECK_ADMIN, NET_REVOKE]
        .iter()
        .any(|&id| ready(f.h, id))
        && (!ok
            || f.fold(
                2,
                t("이 PC의 방화벽 허용 범위", "Firewall access for this PC"),
            ))
    {
        f.info(NET_PATH);
        if ready(f.h, NET_CHECK_SERVICE) {
            f.check(NET_CHECK_SERVICE, t("일반 연결 허용", "Allow gateway"))
        }
        if ready(f.h, NET_CHECK_ADMIN) {
            f.check(NET_CHECK_ADMIN, t("관리 화면 허용", "Allow dashboard"))
        }
        let mut buttons = Vec::new();
        if ready(f.h, NET_REVOKE) {
            buttons.push(go(t("허용 취소…", "Revoke…"), NET_REVOKE).danger());
        }
        buttons.push(go(
            t("선택한 포트 허용…", "Allow selected ports…"),
            NET_ALLOW,
        ));
        f.buttons(buttons);
    }
    let mut buttons = vec![
        go(t("Pod 목록", "My Pods"), NET_BACK).link(),
        go(t("다시 검사", "Check again"), NET_RETRY),
    ];
    if deployed.is_none() {
        buttons.push(go(t("이 PC 바로 연결…", "Connect this PC…"), QUICK_CONNECT).main());
    }
    f.buttons(buttons);
    let mut actions = vec![go(t("Pod 구성 및 로그인", "Pod & sign-in"), POD_HUB).link()];
    if deployed.is_none() {
        actions.push(go(t("파일 발급", "Issue file"), NET_ISSUE))
    }
    actions.push(go(t("실제 Codex 요청…", "Test Codex…"), NET_LIVE));
    f.buttons(actions);
}
fn egress(f: &mut Flow<'_>) {
    let out = lan::external_status(f.h).unwrap_or_default();
    let auto = out["auto"].as_str().unwrap_or("");
    let status = match out["state"].as_str() {
        _ if out["stale"] == true => t("주소 변경", "Addresses changed"),
        Some("tls") => t("HTTPS 정상", "HTTPS OK"),
        Some("dns") => t("DNS 조회 실패", "DNS failed"),
        Some("https") => t("HTTPS 연결 실패", "HTTPS failed"),
        _ => t("검사 필요", "Check required"),
    };
    f.head(
        &owner(f.h),
        t("Pod 외부 통신", "Pod outbound access"),
        Some(go(t("연결 확인으로", "Back to checks"), OUT_BACK)),
    );
    f.row(
        "Pod → OpenAI",
        out["domains"].as_str().unwrap_or("—"),
        vec![status_btn(
            status,
            out["state"] == "tls" && out["stale"] != true,
        )],
    );
    f.y += 10;
    if out["policy"] == "owner" {
        personal_proxy(f, blocked_proxy(&out));
        return;
    }
    if certificate(f, false) {
        return;
    }
    let can = ready(f.h, OUT_AUTO);
    let fixed = ready(f.h, OUT_ALLOW);
    let title = match auto {
        "on" => t("자동 갱신 켜짐", "Automatic refresh enabled"),
        "conflict" => t("자동 갱신 설정 충돌", "Conflicting rules"),
        "review" => t("변경된 범위 확인 필요", "Review changed scope"),
        "paused" => t("자동 갱신 일시 중지", "Refresh paused"),
        _ => t("Pod 외부 통신 규칙", "Pod outbound rules"),
    };
    if can || auto == "on" {
        f.notice(title,t("제어창을 닫아도 Linux가 5분마다 이 Pod와 대상 주소를 확인해 승인 범위 안에서 UFW 규칙을 갱신합니다.","Linux checks this Pod and the approved destinations every five minutes, even after closing this window."),matches!(auto,"review"|"paused"));
    } else {
        f.notice(title, &f.field(OUT_NOTICE), out["state"] != "tls");
    }
    f.info(OUT_SOURCE);
    f.row(
        "DNS · UDP/TCP 53",
        f.field(OUT_DNS).lines().last().unwrap_or("—"),
        vec![],
    );
    f.row(
        "HTTPS · TCP 443",
        f.field(OUT_HTTPS).lines().last().unwrap_or("—"),
        vec![],
    );
    let mut choices = vec![go(t("다시 검사", "Recheck"), OUT_RETRY)];
    if fixed {
        let b = go(
            if can {
                t("현재 주소만 허용…", "Fixed addresses only…")
            } else {
                t("허용 후 재검사…", "Allow and recheck…")
            },
            OUT_ALLOW,
        );
        choices.push(if can { b } else { b.main() });
    }
    if can {
        let label = match auto {
            "on" => t("지금 갱신…", "Refresh now…"),
            "review" => t("다시 승인하고 갱신…", "Review and refresh…"),
            "paused" => t("자동 갱신 다시 켜기…", "Resume auto-refresh…"),
            _ if out["canApply"] == true => t("허용 및 자동 갱신…", "Allow and auto-refresh…"),
            _ => t("자동 갱신 켜기…", "Enable auto-refresh…"),
        };
        choices.push(go(label, OUT_AUTO).main());
    }
    f.buttons(choices);
    if fixed || can && out["state"] != "tls" {
        f.buttons(vec![
            go(
                t(
                    "지금은 건너뛰기 · 로컬 모델만 사용",
                    "Skip · local models only",
                ),
                OUT_BACK,
            )
            .link(),
        ])
    }
    if (ready(f.h, OUT_REVOKE) || ready(f.h, OUT_AUTO_STOP))
        && f.fold(4, t("저장한 외부 규칙 관리", "Manage saved rules"))
    {
        f.hint(t("자동 갱신을 끄면 현재 규칙은 유지됩니다. 허용을 취소하면 이 Pod의 외부 규칙과 자동 갱신을 제거합니다.","Stopping automatic refresh keeps current rules. Revoking access also removes managed outbound rules."));
        let mut buttons = Vec::new();
        if ready(f.h, OUT_AUTO_STOP) {
            buttons.push(go(
                t("자동 갱신 끄기…", "Stop auto-refresh…"),
                OUT_AUTO_STOP,
            ))
        }
        if ready(f.h, OUT_REVOKE) {
            buttons.push(go(t("외부 허용 취소…", "Revoke access…"), OUT_REVOKE).danger())
        }
        f.buttons(buttons);
    }
}

fn blocked_proxy(out: &serde_json::Value) -> bool {
    matches!(out["state"].as_str(), Some("dns" | "https"))
}

fn certificate(f: &mut Flow<'_>, with_proxy: bool) -> bool {
    let Some(state) = lan::ca::state(f.h) else {
        if lan::ca::needs_review(f.h) {
            f.hint(t("CA 파일 상태를 확인할 수 없습니다. 직접 변경한 파일과 권한을 확인한 뒤 다시 검사하세요.",
              "Cannot verify the Pod’s CA files. Review manual changes and permissions, then recheck."));
        }
        return false;
    };
    let applied = !state.pins.is_empty();
    if let Some(info) = lan::ca::summary(&state) {
        f.row(
            t("첨부한 공개 CA", "Attached public CA"),
            &info,
            vec![
                go(t("파일 변경…", "Change file…"), CA_PICK).link(),
                go(t("첨부 취소", "Clear"), CA_CLEAR),
            ],
        );
        let action = if with_proxy {
            t("프록시와 CA 검사 후 적용…", "Test and apply proxy and CA…")
        } else {
            t("CA 검사 후 적용…", "Test and apply CA…")
        };
        let mut buttons = Vec::new();
        if with_proxy {
            buttons.push(go(t("CA만 적용…", "Apply CA only…"), CA_ONLY).link());
        }
        buttons.push(go(action, CA_APPLY).main());
        f.buttons(buttons);
        return true;
    }
    let mut buttons = vec![go(
        if applied {
            t("CA 교체…", "Replace CA…")
        } else {
            t("CA 인증서 첨부…", "Attach CA…")
        },
        CA_PICK,
    )];
    let note = if applied {
        buttons.push(go(t("CA 제거…", "Remove CA…"), CA_REMOVE).link());
        format!(
            "{} · SHA-256  {}…",
            t(
                &format!("{}장 적용됨", state.pins.len()),
                &format!("{} installed", state.pins.len())
            ),
            &lan::ca::fingerprint(&state.pins[0])[..17]
        )
    } else {
        t(
            "조직에서 받은 공개 인증서 · CRT, CER, PEM, DER",
            "Public CA from your organization · CRT, CER, PEM, DER",
        )
        .to_owned()
    };
    f.row(t("신뢰할 CA 인증서", "Trusted CA"), &note, buttons);
    false
}

fn personal_proxy(f: &mut Flow<'_>, failed: bool) {
    let plan = lan::proxy(f.h);
    let save = ready(f.h, PROXY_SAVE);
    let undo = ready(f.h, PROXY_UNDO);
    if failed {
        f.info(OUT_STATE);
    }
    let detected = plan
        .as_ref()
        .and_then(|p| p.address.as_deref())
        .filter(|_| save);
    let title = if undo {
        t("HTTPS 프록시 사용 중", "Using an HTTPS proxy")
    } else if detected.is_some() {
        t(
            "Linux에서 감지한 HTTPS 프록시",
            "Detected Linux HTTPS proxy",
        )
    } else {
        t("이 Pod의 HTTPS 프록시", "HTTPS proxy for this Pod")
    };
    let note = f.field(OUT_NOTICE);
    f.notice(
        title,
        detected.unwrap_or(&note),
        failed && detected.is_none(),
    );
    if save {
        if detected.is_none() || f.fold(5, t("다른 주소 입력", "Enter another address")) {
            f.input(PROXY_URL, t("프록시 주소", "Proxy address"));
            f.hint(t(
                "주소와 포트만 입력하세요. 아이디와 암호는 사용할 수 없습니다.",
                "Enter a host and port without credentials.",
            ));
        }
        f.hint(t(
            "임시 연결이 성공하면 이 Pod에만 적용하고 다시 시작합니다.",
            "A successful trial will save the setting and restart only this Pod.",
        ));
    } else if undo && let Some(address) = plan.and_then(|p| p.address) {
        f.hint(&address);
    }
    if certificate(f, save && !f.field(PROXY_URL).trim().is_empty()) {
        return;
    }
    let mut choices = vec![go(t("다시 검사", "Recheck"), OUT_RETRY)];
    if save {
        choices.push(
            go(t("검사 후 적용…", "Test and apply…"), PROXY_SAVE)
                .main()
                .when(!f.field(PROXY_URL).trim().is_empty()),
        );
    } else if undo {
        choices.push(go(
            t("이전 설정 복원…", "Restore previous settings…"),
            PROXY_UNDO,
        ));
    }
    f.buttons(choices);
}
