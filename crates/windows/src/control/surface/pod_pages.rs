use super::*;
use Screen::*;

pub(super) fn render(f: &mut Flow<'_>) {
    match (page(), f.ui.screen) {
        (POD_HUB, Versions) => versions(f),
        (POD_HUB, Login) => login(f),
        (POD_HUB, DeviceLogin) => device_code(f),
        (POD_HUB, PodTest) => probe(f),
        (POD_HUB, _) => hub(f),
        (SHARED_PAGE, _) => shared(f),
        (MAINTENANCE, _) => maintenance(f),
        (ACCESS, _) => access(f),
        (ISSUE_PAGE, _) => issue(f),
        (TRANSFER, _) => transfer(f),
        (DELETE_PAGE, _) => delete(f),
        _ => {
            f.head(&server::owner(f.h), &f.field(HEADER), Some(back_btn()));
        }
    }
}
const COMPONENTS: [(&str, &str, &str); 3] = [
    ("OpenCodex", "opencodex", "2.100.22"),
    ("Caveman", "caveman", "5.1.0"),
    ("Codex CLI", "codex", "0.177.3"),
];
pub(super) fn bundle(f: &mut Flow<'_>, versions: Option<&Value>) {
    for (name, key, bundled) in COMPONENTS {
        let detail = versions.map_or(bundled, |v| v[key].as_str().unwrap_or("—"));
        f.row(name, detail, vec![]);
    }
}
fn pool(c: &Value) -> String {
    if c["mode"] == "direct" {
        return t("직접 연결 모드", "Direct mode").into();
    }
    if c["mode"] != "pool" {
        return t("모드 확인 필요", "Check account mode").into();
    }
    if c["roster"] != true {
        return t("풀 모드 · 계정 목록 미확인", "Pool mode · check roster").into();
    }
    let n = c["eligible"].as_u64().unwrap_or_default();
    if n == 0 {
        return t("풀 모드 · 계정 확인 필요", "Pool mode · check accounts").into();
    }
    format!(
        "{} {n}",
        t("풀 모드 · 사용 가능한 계정", "Pool · eligible accounts")
    )
}
fn hub(f: &mut Flow<'_>) {
    let host = server::owner(f.h);
    let title = t("Pod 구성 및 업데이트", "Pod & updates");
    let check = btn(
        t("업데이트 확인", "Check updates"),
        Tap::Open(HUB_CHECK, Versions),
    )
    .when(ready(f.h, HUB_CHECK));
    if setup::legacy_control() {
        f.head(&host, title, Some(check));
        f.notice(
            t("Linux 도구 갱신 필요", "Update the Linux tool"),
            &f.field(HUB_STATE),
            true,
        );
        f.buttons(vec![
            go(t("Pod 목록", "My Pods"), HUB_BACK).link(),
            go(t("도구 갱신…", "Update tool…"), HUB_UPGRADE).main(),
        ]);
        return;
    }
    let pod = setup::current(f.h);
    let active = pod.as_ref().is_some_and(|v| v.active);
    let forwarding = pod.as_ref().is_some_and(|v| v.forward);
    let c = pod::components().unwrap_or_default();
    f.head(&host, title, Some(check));
    f.line();
    if !active {
        f.notice(
            t("Pod 상태 확인", "Check Pod status"),
            &f.field(HUB_STATE),
            true,
        );
        f.buttons(vec![go(t("Pod 목록", "My Pods"), HUB_BACK).main()]);
        return;
    }
    let mode = if forwarding {
        t("각 기기에서 로그인한 계정 사용", "Per-device sign-in").into()
    } else {
        pool(&c)
    };
    let account = if forwarding {
        status_btn(t("기기 인증 전달", "Per-device"), true)
    } else if c.get("openai").is_none() {
        go(t("구성 확인", "Check status"), SHOW_COMPONENTS).main()
    } else {
        let b =
            show(t("Codex OAuth 로그인", "Codex OAuth login"), Login).when(ready(f.h, HUB_LOGIN));
        if c["eligible"].as_u64().unwrap_or_default() > 0 {
            b
        } else {
            b.main()
        }
    };
    f.row("OpenAI · openai", &mode, vec![account]);
    if forwarding {
        f.hint(t("기기 화면에서 Codex CLI 로그인을 진행하세요. 계정 풀은 개인 Pod 인증 방식에서 사용합니다.","Sign in from the device page. The account pool is available with Pod authentication."));
    } else {
        let login = match c["login"].as_str() {
            Some("signed") => t("기본 계정 로그인됨", "Main account signed in"),
            Some("missing") => t("기본 계정 미로그인", "Main account signed out"),
            _ => t("계정 상태 미확인", "Check account status"),
        };
        f.row(
            "Pod Codex CLI",
            login,
            vec![
                show(t("Pod 요청 검사", "Test Pod"), PodTest)
                    .link()
                    .when(ready(f.h, HUB_TEST)),
            ],
        );
    }
    f.row(
        t("공유 모델", "Shared model"),
        if c["shared"] == "configured" {
            t("등록됨", "Configured")
        } else {
            t("OpenAI 호환 API", "OpenAI-compatible API")
        },
        vec![go(t("공유 로컬 모델 연결", "Connect shared model"), HUB_SHARED).link()],
    );
    if f.fold(1, t("설치된 구성 요소", "Installed components")) {
        bundle(f, Some(&c));
        f.hint(t("업데이트 확인을 누르면 서버에서 npm 최신 안정 버전을 조회합니다. 각 기기의 Codex CLI는 따로 갱신합니다.","Check updates queries npm on the server. Each device's Codex CLI is updated separately."));
    }
    f.buttons(vec![
        go(t("Pod 목록", "My Pods"), HUB_BACK).link(),
        go(t("구성 확인", "Check status"), SHOW_COMPONENTS),
        go(t("서버 연결 검사", "Check connectivity"), TO_NETWORK),
    ]);
    if f.fold(2, t("고급 설정", "Advanced settings")) {
        f.buttons(vec![
            go(t("장치 및 로그인", "Devices & sign-in"), TO_ACCESS),
            go(t("구성 업데이트 및 복구", "Update or recover"), HUB_UPDATE),
        ]);
    }
}
fn versions(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("업데이트 확인", "Check updates"),
        Some(back_btn()),
    );
    if let Some(report) = pod::update_check() {
        f.hint(if report.changed {
            t(
                "업데이트할 항목이 있습니다. 적용할 때 npm에서 최신 안정 버전을 다시 확인합니다.",
                "Updates are available. The server checks npm again before applying them.",
            )
        } else {
            t("현재 적용할 업데이트가 없습니다.", "No updates are needed.")
        });
        for (label, installed, latest) in report.rows {
            let detail = format!(
                "{}    {installed}       ·       {}    {latest}",
                t("현재", "Installed"),
                if label == "Bun" {
                    t("OpenCodex 요구 버전", "Required by OpenCodex")
                } else {
                    t("npm 최신", "Latest on npm")
                }
            );
            f.row(label, &detail, vec![]);
        }
    } else {
        f.hint(t(
            "서버에서 npm 버전을 다시 확인하세요.",
            "Check npm versions on the server again.",
        ));
    }
    f.buttons(vec![
        btn(
            t("다시 확인", "Check again"),
            Tap::Open(HUB_CHECK, Versions),
        )
        .when(ready(f.h, HUB_CHECK)),
        go(
            t("업데이트 및 복구 검토", "Review update and recovery"),
            HUB_UPDATE,
        )
        .main(),
    ]);
}
fn login(f: &mut Flow<'_>) {
    let c = pod::components().unwrap_or_default();
    f.head(
        &server::owner(f.h),
        t("Codex OAuth 로그인", "Codex OAuth login"),
        Some(back_btn()),
    );
    let allow = setup::current(f.h).is_some_and(|p| p.active && !p.forward)
        && c["openai"] == true
        && !setup::legacy_control();
    let n = |key: &str| {
        c[key]
            .as_u64()
            .map(|n| n.to_string())
            .unwrap_or_else(|| "—".into())
    };
    let roster = format!("{} / {}   ·   {}", n("poolReady"), n("poolTotal"), pool(&c));
    f.row(
        t("OpenCodex 계정 풀", "OpenCodex account pool"),
        &roster,
        vec![
            btn(
                t("구성 확인", "Check status"),
                Tap::Open(SHOW_COMPONENTS, Login),
            )
            .link(),
        ],
    );
    let signed = c["login"] == "signed";
    let missing = c["login"] == "missing";
    let signed_in = if signed {
        t("로그인됨", "Signed in")
    } else if missing {
        t("로그인 안 됨", "Signed out")
    } else {
        t("확인 필요", "Check status")
    };
    f.row(
        t("Pod 기본 계정", "Pod main account"),
        "Codex CLI",
        vec![status_btn(signed_in, signed)],
    );
    if !allow {
        f.notice(
            t("개인 Pod의 구성을 확인하세요.", "Check your personal Pod."),
            &f.field(HUB_STATE),
            true,
        );
        return;
    }
    f.check_custom(
        t("이 Pod는 나만 사용합니다.", "Only I use this Pod."),
        f.ui.owner,
        Tap::Own,
        true,
    );
    if c["mode"] == "direct" {
        f.hint(t(
            "현재 직접 연결 모드입니다. 계정 풀을 사용하려면 모드를 변경하세요.",
            "This Pod is in direct mode. Switch modes to use the pool.",
        ));
        f.buttons(vec![
            btn(
                t("풀 모드로 전환…", "Enable pool mode…"),
                Tap::Open(HUB_POOL, Login),
            )
            .when(f.ui.owner)
            .main(),
        ]);
    } else if c["mode"] == "pool" {
        f.hint(t("기본 브라우저에서 승인합니다. 풀에 계정을 추가해도 기존 계정과 Pod 기본 로그인은 유지됩니다.","Approve in your browser. Adding a pool account keeps existing accounts and the Pod login."));
        let mut options = Vec::new();
        if missing {
            options.push(
                btn(
                    t("Pod 기본 계정 OAuth 로그인", "Pod main account OAuth"),
                    Tap::Open(HUB_MAIN_LOGIN, Login),
                )
                .when(f.ui.owner),
            );
        }
        options.push(
            btn(
                t("브라우저로 풀에 계정 추가", "Add pool account in browser"),
                Tap::Open(HUB_LOGIN, Login),
            )
            .when(f.ui.owner)
            .main(),
        );
        f.buttons(options);
        if signed {
            f.buttons(vec![
                btn(
                    t("기본 계정 로그아웃…", "Sign out main…"),
                    Tap::Open(HUB_LOGOUT, Login),
                )
                .danger()
                .when(f.ui.owner),
            ]);
        }
        if f.fold(3, t("다른 로그인 방법", "Other sign-in methods")) {
            if missing {
                f.buttons(vec![
                    btn(
                        t("기기 코드 로그인", "Device code sign-in"),
                        Tap::Open(HUB_DEVICE, DeviceLogin),
                    )
                    .when(f.ui.owner),
                ])
            }
            f.buttons(vec![go(
                t("기존 브라우저 콜백 방식", "Manual callback"),
                TO_ACCESS,
            )]);
        }
    }
    f.buttons(vec![
        go(t("서버 연결 검사", "Check connectivity"), TO_NETWORK).link(),
    ]);
}
fn device_code(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("브라우저 승인", "Browser approval"),
        Some(back_btn()),
    );
    f.notice(t("별도 로그인 창 확인","Check the sign-in window"),t("공식 브라우저 화면에서 직접 승인해 주세요. 기기 코드를 이 창에 다시 입력할 필요가 없습니다.","Approve in the official browser window. There is no need to enter the device code here."),false);
    f.buttons(vec![
        go(
            t("승인 후 계정 확인", "Check account after approval"),
            SHOW_COMPONENTS,
        )
        .main(),
    ]);
}
fn probe(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("Pod에서 응답을 확인할까요?", "Test response from Pod?"),
        Some(back_btn()),
    );
    f.row(
        t("요청 위치", "Request path"),
        "Pod Codex CLI → OpenCodex · openai",
        vec![],
    );
    f.input(HUB_MODEL, t("모델 ID", "Model ID"));
    f.notice(
        t("실제 요청 한 건", "One real request"),
        t(
            "모델 사용량이나 비용이 발생할 수 있습니다. 기기의 브리지와 압축 검사는 별도입니다.",
            "This can incur charges. Device bridge and compression testing are separate.",
        ),
        true,
    );
    f.buttons(vec![
        go(t("실제 요청 검사…", "Test response…"), HUB_TEST).main(),
    ]);
}
fn shared(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("공유 로컬 모델 연결", "Connect shared model"),
        Some(go(t("돌아가기", "Back"), SHARED_BACK)),
    );
    f.hint(t(
        "모델 ID를 바꿔 여러 모델을 연결할 수 있습니다. 검사할 때는 연결 후 표시된 전체 ID를 사용하세요.",
        "Enter a different model ID to add another model. Test using the full ID shown after connecting.",
    ));
    f.input(
        SHARED_URL,
        t("OpenAI 호환 API 주소", "OpenAI-compatible API URL"),
    );
    f.input(
        SHARED_KEY,
        t("이 사용자의 API 키 · 선택", "Your API key · optional"),
    );
    f.input(SHARED_MODEL, t("모델 ID · 선택", "Model ID · optional"));
    f.check(
        SHARED_RESPONSES,
        t(
            "Responses API 사용 · 기본값은 Chat Completions",
            "Use Responses API · default is Chat Completions",
        ),
    );
    f.check(
        SHARED_HTTP,
        t(
            "신뢰한 사설망의 HTTP 연결 허용",
            "Allow HTTP on a trusted private network",
        ),
    );
    f.buttons(vec![
        go(t("목록 확인", "Check models"), SHARED_TEST),
        go(t("모델 연결…", "Connect model…"), SHARED_ADD).main(),
    ]);
}
fn maintenance(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("업데이트 및 복구", "Update and recovery"),
        Some(go(t("돌아가기", "Back"), BACK_MAINT)),
    );
    f.notice(
        t("Pod 구성 요소 업데이트", "Update Pod components"),
        t(
            "서버에서 OpenCodex, Caveman, Codex CLI의 npm 최신 안정 버전과 OpenCodex가 요구하는 Bun 버전을 확인합니다. 변경이 있으면 새 이미지를 빌드하고 기존 상태를 백업한 뒤 전환합니다.",
            "The server checks npm for stable OpenCodex, Caveman and Codex CLI releases and the Bun version required by OpenCodex. If needed, it builds an image and backs up existing state before switching.",
        ),
        false,
    );
    f.input(
        IMAGE,
        t(
            "서버 이미지 · 비우면 npm 최신 안정 버전",
            "Server image · blank for latest stable npm releases",
        ),
    );
    f.buttons(vec![
        go(t("이전 이미지로 전환…", "Previous image…"), 217),
        go(t("백업 후 업데이트…", "Back up and update…"), 216).main(),
    ]);
    if f.fold(1, t("고급 복구", "Advanced recovery")) {
        f.notice(
            t("전체 복원", "Full restore"),
            t(
                "선택한 백업 시점의 로그인과 설정으로 돌아갑니다.",
                "This also restores the accounts and settings from the backup.",
            ),
            true,
        );
        f.buttons(vec![
            go(t("전체 복원…", "Full restore…"), RESTORE_SNAPSHOT).danger(),
        ]);
    }
    if f.fold(2, t("Linux 호스트 CLI 관리", "Linux host CLI")) {
        f.input(VERSION, t("호스트 버전", "Host version"));
        f.buttons(vec![
            go(t("버전 확인", "Check version"), 218),
            go(t("호스트 CLI 업데이트…", "Update host CLI…"), 219),
        ]);
    }
}
fn issue(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("연결 파일 발급", "Issue connection file"),
        Some(go(t("돌아가기", "Back"), BACK_ISSUE)),
    );
    f.hint(t(
        "다른 PC에 가져올 파일입니다. 이 PC는 Pod 목록에서 바로 연결할 수 있습니다.",
        "For another PC. Connect this one directly from the Pod list.",
    ));
    f.input(ISSUE_DEVICE, t("새 장치 ID", "New device ID"));
    f.input(
        ISSUE_LINK,
        t(
            "같은 사용자의 기존 장치 ID · 선택",
            "Existing device ID for the same user · optional",
        ),
    );
    f.input(
        ISSUE_PASS,
        t("파일 암호 · 선택", "File password · optional"),
    );
    if ready(f.h, ISSUE_ADMIN) {
        f.check(
            ISSUE_ADMIN,
            t("원본 웹 편집 권한 포함", "Allow editing in OpenCodex"),
        )
    }
    f.info(ISSUE_HINT);
    if f.fold(
        1,
        t("저장 경로와 로컬 포트", "File location and local port"),
    ) {
        f.input(ISSUE_PATH, t("Linux의 절대 경로", "Absolute path on Linux"));
        f.input(ISSUE_PORT, t("첫 로컬 포트 후보", "Preferred local port"));
    }
    let mut buttons = Vec::new();
    if setup::legacy_issuer() {
        buttons.push(go(
            t("발급 도구 업데이트…", "Update issuer…"),
            UPDATE_ISSUER,
        ));
    }
    buttons.push(go(t("암호화 파일 발급…", "Issue encrypted file…"), ISSUE).main());
    f.buttons(buttons);
}
fn transfer(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("연결 파일 준비 완료", "Connection file ready"),
        None,
    );
    f.notice(
        t("서버에 저장한 파일", "Saved on the server"),
        &f.field(REMOTE_FILE),
        false,
    );
    f.hint(t(
        "파일과 암호는 서로 다른 방법으로 안전하게 전달하세요.",
        "Share the file and its password separately.",
    ));
    f.buttons(vec![
        go(t("Pod 목록", "My Pods"), PODS).link(),
        go(t("다른 파일 발급", "Issue another"), ISSUE_MORE),
        go(t("이 PC에 저장…", "Save on this PC…"), DOWNLOAD).main(),
    ]);
}
fn access(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("장치 및 로그인", "Devices and login"),
        Some(go(t("뒤로", "Back"), BACK_ACCESS)),
    );
    f.row(
        t("장치 접근 권한", "Device access"),
        t(
            "이 Pod의 등록 기기를 확인합니다.",
            "Review registered devices.",
        ),
        vec![go(t("장치 목록", "Devices"), 220)],
    );
    if f.fold(1, t("기기 등록 해제", "Revoke device access")) {
        f.hint(t(
            "연결된 하위 기기도 접근할 수 없게 됩니다.",
            "Linked child devices will lose access as well.",
        ));
        f.input(DEVICE, t("장치 ID", "Device ID"));
        f.buttons(vec![go(t("권한 취소…", "Revoke…"), 221).danger()]);
    }
    if f.fold(2, t("브라우저 콜백 로그인", "Browser callback login")) {
        f.input(CALLBACK, t("콜백 주소", "Callback URL"));
        f.buttons(vec![
            go(t("로그인 시작…", "Start login…"), 222),
            go(t("콜백 전달…", "Submit callback…"), 223),
        ]);
    }
}
fn delete(f: &mut Flow<'_>) {
    f.head(
        &server::owner(f.h),
        t("이 Pod를 삭제할까요?", "Remove this Pod?"),
        None,
    );
    f.notice(&f.field(DELETE_DETAILS), &f.field(DELETE_IMPACT), true);
    f.info(DELETE_STORAGE);
    f.check(
        DELETE_IMAGE,
        t(
            "사용처가 없는 전용 이미지도 정리",
            "Remove the bundled image only if unused",
        ),
    );
    f.input(DELETE_NAME, &f.field(DELETE_LABEL));
    f.buttons(vec![
        go(t("취소", "Cancel"), DELETE_CANCEL),
        go(
            t("보관 후 Pod 삭제…", "Archive and remove…"),
            DELETE_CONFIRM,
        )
        .when(setup::deletion_confirmed(f.h))
        .danger(),
    ]);
}
