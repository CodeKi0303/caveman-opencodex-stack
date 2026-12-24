//! Device, profile and Codex preferences. These views have no server side effects.
use super::*;
use Screen::*;

fn value<'a>(row: &'a Value, key: &str) -> &'a str {
    row[key].as_str().unwrap_or("")
}
fn pc_name(pc: &str) -> &str {
    pc.strip_prefix("WSL · ").unwrap_or(pc)
}
fn kind(pc: &str) -> &str {
    if pc.starts_with("WSL · ") {
        "WSL"
    } else {
        "SSH"
    }
}
fn system(h: HWND, live: &desktop::View) -> String {
    if let Some(account) = &live.account {
        if let Some(pod) = setup::current(h)
            && pod.endpoint() == account.url
        {
            return pod.name;
        }
        return account.url.trim_start_matches("https://").to_owned();
    }
    setup::current(h)
        .map(|p| p.name)
        .unwrap_or_else(|| t("서버 선택", "Select server").into())
}
fn count(v: u64) -> String {
    let s = v.to_string();
    let mut result = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            result.push(',')
        }
        result.push(c)
    }
    result
}
fn model_label(id: &str, meta: &Value) -> String {
    let mut v = vec![if id.is_empty() {
        t("Codex 기본값", "Codex default").to_owned()
    } else {
        id.to_owned()
    }];
    if let Some(n) = meta["context"].as_u64() {
        v.push(format!("{} {}", count(n), t("토큰", "tokens")))
    }
    if let Some(reason) = meta["reasoning"].as_str() {
        v.push(format!("{} {reason}", t("추론", "Reasoning")))
    }
    v.join("  ·  ")
}

pub(super) fn compose(host: Host, ui: &State, live: &desktop::View) -> Tree {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(host.root, &mut r);
    }
    let width = paint::logical(r.right).max(382);
    let height = paint::logical(r.bottom).max(340);
    let dim = paint::Measure::new(host);
    let native = page();
    let waiting = busy();
    let oauth = if waiting { oauth::phase() } else { 0 };
    let step = if waiting { quick::phase() } else { 0 };
    let mode = if oauth > 0 {
        2
    } else if step > 0 {
        1
    } else {
        0
    };
    let attached = live.account.is_some();
    let shell = mode == 0
        && (attached
            || matches!(
                native,
                DASH | CLIENTS | APPS | PERSONAL | MODEL_EDITOR | SAVED
            ))
        && !matches!(ui.screen, Wsl | Ssh | Add | File | Recover);
    let rail_w = if shell && width >= 720 { 214 } else { 0 };
    let top = 61;
    let foot = 37;
    let mut tree = Tree {
        key: (native, ui.screen, ui.pc.clone(), mode),
        busy: waiting,
        main: rect(rail_w, top, width - rail_w, height - top - foot),
        rail: Box2 {
            x: 0,
            y: top,
            w: rail_w,
            h: height - top - foot,
        },
        ..Default::default()
    };
    let brand_w = if width < 530 { 204 } else { 220 };
    tree.button(
        Area::Window,
        rect(16, 8, brand_w, 45),
        btn(
            "CaveCodex Hub",
            if ui.screen == Settings {
                Tap::Back
            } else {
                Tap::View(Settings)
            },
        )
        .style(Style::Brand),
    );
    tree.ink(Area::Window, rect(0, top - 1, width, 1), Ink::Line(LINE));
    if shell {
        let menu = if rail_w == 0 { 96 } else { 0 };
        let w = (width - brand_w - menu - 44).clamp(84, 256);
        let title = if w < 160 {
            t("서버", "Server").into()
        } else {
            format!("{}  ·  {}  ›", t("서버", "Server"), system(host.root, live))
        };
        tree.button(
            Area::Window,
            rect(width - 18 - w, 12, w, 36),
            show(title, Server),
        );
        if rail_w == 0 {
            tree.button(
                Area::Window,
                rect(width - 18 - w - menu, 12, menu - 8, 36),
                show(t("내 기기", "Devices"), Menu).link(),
            );
        } else {
            rail(&mut tree, ui, live);
        }
    } else if mode == 0 && native != CONNECT {
        let label = if attached {
            t("이 PC", "This PC")
        } else {
            t("처음으로", "Start")
        };
        tree.button(
            Area::Window,
            rect(width - 137, 12, 118, 36),
            go(label, LOCAL).link(),
        );
    }
    let available = tree.main.w - BODY_GUTTER;
    let pad = if available < 540 { 16 } else { 28 };
    let limit = if rail_w > 0 { 940 } else { 706 };
    let body_width = (available - 2 * pad).min(limit);
    let mut f = Flow {
        h: host.root,
        ui,
        live,
        tree: &mut tree,
        dim: &dim,
        x: (available - body_width) / 2,
        w: body_width,
        y: 23,
    };
    if mode != 0 {
        progress(&mut f, step, oauth)
    } else {
        match ui.screen {
            Menu => menu(&mut f),
            Settings => settings(&mut f),
            Server => servers_menu(&mut f),
            File => file(&mut f),
            Tools => tools(&mut f),
            Probe => probe(&mut f),
            Add => add(&mut f),
            Ssh | Wsl => new_pc(&mut f),
            Recover => recover(&mut f),
            Models => choose_model(&mut f),
            Sync(index) => device_status(&mut f, index),
            Versions | Login | DeviceLogin | PodTest => pod_pages::render(&mut f),
            Details => {
                f.head("CaveCodex Hub", t("작업 결과", "Result"), Some(back_btn()));
                f.readout();
                f.buttons(vec![back_btn()]);
            }
            Main => match native {
                CONNECT if attached => file(&mut f),
                CONNECT => welcome(&mut f),
                DASH | CLIENTS => home(&mut f),
                APPS => apps(&mut f),
                SAVED => saved(&mut f),
                PERSONAL | MODEL_EDITOR => models_page(&mut f),
                POD_HUB | SHARED_PAGE | MAINTENANCE | ACCESS | ISSUE_PAGE | TRANSFER
                | DELETE_PAGE => pod_pages::render(&mut f),
                _ => server::render(&mut f),
            },
        }
    }
    f.tree.main_end = f.y + 10;
    let failed = FAILED.load(Ordering::Relaxed);
    let output = text(host.root, OUTPUT);
    let notice = if waiting || failed || ui.result {
        output.trim().to_string()
    } else if native == DASH {
        if live.applied {
            t(
                "연결됨  ·  새 Codex 세션에 적용됩니다.",
                "Connected. Open a new Codex session.",
            )
            .into()
        } else {
            t(
                "기존 Codex 설정을 사용 중입니다.",
                "Using the original Codex settings.",
            )
            .into()
        }
    } else if native == CONNECT {
        t(
            "연결 파일 또는 SSH로 시작하세요.",
            "Start with a connection file or SSH.",
        )
        .into()
    } else {
        t(
            "제어창을 닫아도 실행 중인 브리지는 유지됩니다.",
            "Closing this window leaves active bridges running.",
        )
        .into()
    };
    let detail = !waiting && !output.trim().is_empty() && (failed || ui.result);
    let caption = notice.lines().next().unwrap_or_default().to_owned();
    let mut b = btn(
        caption,
        if detail {
            Tap::View(Details)
        } else {
            Tap::None
        },
    )
    .style(Style::Foot(failed, waiting));
    if detail {
        b = b.note(t("자세히  ›", "Details  ›"))
    }
    tree.button(Area::Window, rect(0, height - foot, width, foot), b);
    tree
}
fn rail(tree: &mut Tree, ui: &State, live: &desktop::View) {
    let w = tree.rail.w;
    tree.ink(
        Area::Rail,
        rect(20, 16, w - 35, 22),
        Ink::Label(
            t("내 기기", "MY DEVICES").into(),
            Face::Small,
            DIM,
            DT_VCENTER | DT_SINGLELINE,
        ),
    );
    let mut y = 46;
    if let Some(ac) = &live.account {
        let local = matches!(page(), DASH | APPS) && !matches!(ui.screen, Settings | Server);
        tree.button(
            Area::Rail,
            rect(12, y, w - 25, 64),
            go(t("이 PC", "This PC"), LOCAL)
                .mark("PC")
                .note(if live.applied {
                    t("사용 중", "Connected")
                } else {
                    t("연결 꺼짐", "Off")
                })
                .style(Style::Nav(local)),
        );
        y += 70;
        for addr in &ac.recent {
            let state = &live.profile().unwrap()["remote"][addr];
            let msg = if state.is_null() {
                t("상태 확인 필요", "Check status")
            } else if state["verified"] == true {
                t("사용 중", "Connected")
            } else if state["applied"] == true {
                t("점검 필요", "Check connection")
            } else {
                t("연결 꺼짐", "Off")
            };
            tree.button(
                Area::Rail,
                rect(12, y, w - 25, 64),
                btn(pc_name(addr), Tap::Device(addr.clone()))
                    .mark(kind(addr))
                    .note(msg)
                    .style(Style::Nav(page() == CLIENTS && ui.pc == *addr)),
            );
            y += 70;
        }
        tree.button(
            Area::Rail,
            rect(13, y + 10, w - 27, 38),
            btn(t("＋ 기기 추가", "＋ Add device"), Tap::Add),
        );
    } else {
        tree.button(
            Area::Rail,
            rect(13, y + 10, w - 27, 38),
            go(t("이 PC 연결", "Connect this PC"), LOCAL),
        );
    }
    y += 69;
    tree.ink(Area::Rail, rect(16, y, w - 32, 1), Ink::Line(LINE));
    y += 12;
    for (id, label) in [
        (TO_MODELS, t("모델 및 동기화", "Models & sync")),
        (POD_HUB, t("Pod 구성 및 업데이트", "Pod & updates")),
    ] {
        tree.button(
            Area::Rail,
            rect(12, y, w - 25, 44),
            go(label, id)
                .style(Style::Nav(if id == TO_MODELS {
                    matches!(page(), MODEL_EDITOR | PERSONAL)
                } else {
                    page() == POD_HUB
                }))
                .when(id != TO_MODELS || live.account.is_some()),
        );
        y += 49;
    }
    tree.rail_end = y + 18;
}

fn menu(f: &mut Flow<'_>) {
    f.head(
        "CaveCodex Hub",
        t("내 기기", "My devices"),
        Some(back_btn()),
    );
    f.tile(go(t("이 PC", "This PC"), LOCAL).mark("PC"));
    if let Some(ac) = &f.live.account {
        for name in &ac.recent {
            f.tile(btn(pc_name(name), Tap::Device(name.clone())).mark(kind(name)));
        }
        f.tile(btn(t("기기 추가", "Add device"), Tap::Add).mark("+"));
        f.tile(go(t("모델 및 동기화", "Models & sync"), TO_MODELS));
    }
    f.tile(go(t("Pod 구성 및 업데이트", "Pod & updates"), POD_HUB));
}
fn welcome(f: &mut Flow<'_>) {
    f.y += 12;
    f.head(
        t("처음 사용", "First use"),
        t("어떻게 시작할까요?", "How would you like to start?"),
        None,
    );
    f.tile(
        show(t("연결 파일로 시작", "Use a connection file"), File)
            .mark(t("파일", "File"))
            .note(t(
                "받은 .caveconn 파일로 이 PC를 연결합니다.",
                "Connect this PC with your .caveconn file.",
            )),
    );
    f.tile(
        go(
            t("SSH로 내 서버 준비", "Set up my server via SSH"),
            TO_SETUP,
        )
        .mark("SSH")
        .note(t(
            "기존 Pod를 찾거나 Linux 서버에 새로 설치합니다.",
            "Find an existing Pod or install one on a Linux server.",
        )),
    );
    if !f.live.saved.is_empty() {
        f.buttons(vec![
            go(t("저장된 연결 선택", "Saved connections"), SAVED).link(),
        ])
    }
    if win_cli::signed() == Some(true) {
        f.buttons(vec![status_btn(
            t("Codex CLI 로그인됨", "Signed in to Codex CLI"),
            true,
        )]);
    } else {
        f.buttons(vec![
            go(
                t("Codex CLI 설치·로그인", "Install / sign in to Codex CLI"),
                WINDOWS_LOGIN,
            )
            .link(),
        ])
    }
}
fn file(f: &mut Flow<'_>) {
    f.head(
        t("연결 파일", "Connection file"),
        t("이 PC에 연결할 서버 확인", "Connect this PC"),
        Some(back_btn()),
    );
    f.input(
        PATH,
        t("연결 파일 (.caveconn)", "Connection file (.caveconn)"),
    );
    f.buttons(vec![btn(
        t("파일 선택…", "Choose file…"),
        Tap::Open(PICK, File),
    )]);
    f.input(PASSWORD, t("파일 암호 · 선택", "File password · optional"));
    f.check_custom(
        t("Claude도 함께 연결", "Also connect Claude"),
        !checked(f.h, CODEX_ONLY),
        Tap::Toggle(CODEX_ONLY),
        true,
    );
    f.buttons(vec![
        btn(t("이 PC 연결", "Connect this PC"), Tap::Open(IMPORT, File))
            .main()
            .when(!f.field(PATH).trim().is_empty()),
    ]);
}
fn settings(f: &mut Flow<'_>) {
    f.head(
        &format!("CaveCodex Hub · {}", env!("CARGO_PKG_VERSION")),
        t("제어창 설정", "Hub settings"),
        Some(back_btn()),
    );
    f.line();
    f.row(
        t("표시 언어", "Language"),
        t("한국어", "English"),
        vec![btn(t("English", "한국어"), Tap::Open(LANG, Settings))],
    );
    f.row(
        t("버전", "Version"),
        env!("CARGO_PKG_VERSION"),
        vec![
            btn(
                t("릴리스 보기 ↗", "Releases ↗"),
                Tap::Open(RELEASES, Settings),
            )
            .link(),
        ],
    );
    f.row(
        t("이 PC", "This PC"),
        &f.field(STATE),
        vec![go(t("저장된 연결", "Saved profiles"), SAVED).link()],
    );
}
fn servers_menu(f: &mut Flow<'_>) {
    f.head(
        t("연결 중인 서버", "Current server"),
        &system(f.h, f.live),
        Some(back_btn()),
    );
    f.line();
    if let Some(ac) = &f.live.account {
        f.row(
            t("이 서버의 내 기기", "Device on this server"),
            &ac.name,
            vec![go(t("서버 전환", "Switch server"), SAVED)],
        );
    }
    f.row(
        t("내 서버 준비", "My server"),
        t("기존 서버 찾기 또는 새로 설치", "Find or install a Pod"),
        vec![go(t("SSH로 시작", "Connect via SSH"), REMOTE)],
    );
    let host = setup::selected(f.h).map(|d| d.host).unwrap_or_default();
    f.row(
        t("내 Pod", "My Pods"),
        &host,
        vec![go(t("Pod 목록", "Pod list"), PODS)],
    );
    f.row(
        t("Pod 구성 및 업데이트", "Pod & updates"),
        t(
            "로그인 · 공유 모델 · 업데이트 · 복구",
            "Login, models and recovery",
        ),
        vec![go(t("구성 확인", "Configuration"), POD_HUB)],
    );
    if ready(f.h, WEB_OPEN) {
        f.buttons(vec![
            go(t("OpenCodex 열기 ↗", "Open OpenCodex ↗"), WEB_OPEN).main(),
        ])
    }
}
fn saved(f: &mut Flow<'_>) {
    f.head(
        t("이 PC", "This PC"),
        t("서버 전환", "Switch server"),
        Some(back_btn()),
    );
    f.line();
    for (idx, name) in f.live.saved.iter().enumerate() {
        let active = f.live.account.as_ref().is_some_and(|a| a.name == *name);
        let b = if active {
            status_btn(t("사용 중", "Active"), true)
        } else {
            btn(t("전환 검토", "Switch…"), Tap::Profile(idx, ACTIVATE))
        };
        f.row(
            name,
            "",
            vec![
                b,
                btn(t("삭제…", "Remove…"), Tap::Profile(idx, REMOVE)).danger(),
            ],
        );
    }
    if f.live.saved.is_empty() {
        f.hint(t("저장한 연결이 없습니다.", "No saved connections."))
    }
    f.buttons(vec![
        go(t("SSH로 준비", "Use SSH"), REMOTE),
        btn(t("새 연결 파일", "New file"), Tap::Open(ADD_PROFILE, File)).main(),
    ]);
}
fn apps(f: &mut Flow<'_>) {
    f.head(
        t("이 PC", "This PC"),
        t("연결할 앱 선택", "Choose apps"),
        Some(back_btn()),
    );
    f.row(
        "Codex",
        &system(f.h, f.live),
        vec![status_btn(t("기본 연결", "Default"), true)],
    );
    f.check(
        INCLUDE_CLAUDE,
        t("Claude도 함께 연결", "Also connect Claude"),
    );
    f.hint(t(
        "선택을 해제하면 Claude의 원래 설정을 복원합니다.",
        "Clearing this option restores the original Claude settings.",
    ));
    f.buttons(vec![
        go(t("변경 내용 확인", "Review changes"), APPLY).main(),
    ]);
}

fn home(f: &mut Flow<'_>) {
    let other = page() == CLIENTS;
    if other && f.ui.pc.is_empty() {
        add(f);
        return;
    }
    let address = &f.ui.pc;
    let name = if other {
        pc_name(address)
    } else {
        t("이 PC", "This PC")
    };
    let ctx = format!(
        "{}   /   {}",
        if other { kind(address) } else { "Windows" },
        system(f.h, f.live)
    );
    let Some(p) = f.live.profile() else {
        f.head(&ctx, name, None);
        f.hint(t(
            "이 PC의 연결을 먼저 준비하세요.",
            "Connect this PC first.",
        ));
        f.buttons(vec![go(t("이 PC 연결", "Connect this PC"), LOCAL).main()]);
        return;
    };
    let d = if other { &p["remote"][address] } else { p };
    let applied = d["applied"] == true;
    let online = if other {
        d["verified"] == true
    } else {
        p["online"] == true
    };
    let status = f.field(STATE);
    let disconnected = !other && !applied && f.live.state == Status::Stopped;
    let note = if disconnected {
        t("연결 꺼짐", "Disconnected")
    } else if online {
        t("서버 연결 정상", "Connected")
    } else if other {
        t("상태 확인 필요", "Check status")
    } else {
        &status
    };
    f.head(&ctx, name, Some(status_btn(note, online)));
    f.line();
    if other && d.is_null() {
        f.row(
            t("기기 상태", "Device status"),
            t(
                "확인할 때만 이 계정으로 접속합니다.",
                "Connect only when you ask to check.",
            ),
            vec![go(t("상태 확인", "Check status"), PC_STATUS).main()],
        );
        f.row(
            t("기기 연결 도구", "Device setup"),
            "Codex · Caveman",
            vec![go(t("설치 및 연결…", "Install and link…"), PC_INSTALL).link()],
        );
    } else {
        let apps = if !applied {
            t("원래 설정 사용 중", "Original settings")
        } else if !other && p["claude"] == true {
            t("Codex · Claude 설정 적용됨", "Codex and Claude configured")
        } else {
            t("Codex 설정 적용됨", "Codex configured")
        };
        let mut actions = vec![];
        if !other && applied {
            actions.push(btn(t("앱 선택", "Choose apps"), Tap::LocalApps).link());
        }
        let tap = if other {
            Tap::Run(if applied { PC_RESTORE } else { PC_APPLY })
        } else if applied {
            Tap::Run(RESTORE)
        } else {
            Tap::LocalApps
        };
        actions.push(toggle(t("앱 연결", "App connection"), applied, tap));
        f.row(t("앱 연결", "App connection"), apps, actions);
        if !online && !other && !disconnected {
            f.notice(&f.field(STATE), &f.field(NEXT_STEP), true);
            f.buttons(vec![f.cmd(f.field(PRIMARY), PRIMARY).main()]);
        }
        let signed = if other {
            d["cli_signed"].as_bool()
        } else {
            win_cli::signed()
        };
        let ver = if other {
            value(d, "version").to_string()
        } else {
            win_cli::current_version().unwrap_or_default()
        };
        let version = if other && d["external_cli"] == true {
            t(
                "기존 CLI 유지 · 해당 CLI에서 로그인 확인",
                "Existing CLI · sign in from that CLI",
            )
            .into()
        } else if ver.is_empty() {
            t("설치 상태 확인 필요", "Check installation").into()
        } else {
            format!("{}   ·   {ver}", if other { name } else { "Windows" })
        };
        let login = if signed == Some(true) {
            status_btn(t("로그인됨", "Signed in"), true)
        } else {
            let login = go(
                t("Codex CLI 로그인", "Sign in to Codex CLI"),
                if other { PC_LOGIN } else { WINDOWS_LOGIN },
            );
            if p["mode"] == "forward" {
                login.main()
            } else {
                login.link()
            }
        };
        f.row(
            t("기기 Codex CLI", "Device Codex CLI"),
            &version,
            if other && ver.is_empty() {
                vec![]
            } else {
                vec![login]
            },
        );
        if !other && p["mode"] == "server" && applied {
            f.row(
                t("Pod 계정", "Pod account"),
                t("OpenCodex 계정 풀", "OpenCodex account pool"),
                vec![btn(t("Pod 로그인", "Pod sign-in"), Tap::Open(POD_HUB, Login)).link()],
            );
        }
        if applied {
            let on = d["compression"] == true;
            f.row(
                t("요청 압축", "Compression"),
                t("이 기기에만 적용", "Only on this device"),
                vec![toggle(
                    t("요청 압축", "Compression"),
                    on,
                    if other {
                        Tap::Run(if on { PC_DIRECT } else { PC_COMPRESS })
                    } else {
                        Tap::Toggle(COMPRESS)
                    },
                )],
            );
            let model = if other {
                t("기기별 설정 반영 상태 확인", "Review device sync status").into()
            } else {
                model_label(value(p, "model"), &p["metadata"])
            };
            f.row(
                t("내 기본 모델", "Default model"),
                &model,
                vec![go(t("기기별 상태", "Sync status"), TO_MODELS).link()],
            );
            let passed = if other {
                d["response"] == true
            } else {
                f.ui.last_live.as_ref().is_some_and(|(who, m)| {
                    who == value(p, "name") && (m == value(p, "model") || m.is_empty())
                })
            };
            let test = show(t("실제 요청 검사", "Test a request"), Probe);
            f.row(
                t("모델 응답", "Model response"),
                if passed {
                    t("openai · 응답 확인", "openai · Verified")
                } else {
                    t("openai · 아직 검사하지 않음", "openai · Not tested")
                },
                vec![if passed { test } else { test.main() }],
            );
        } else if disconnected {
            f.row(
                t("로컬 브리지", "Local bridge"),
                t(
                    "시작해도 앱 연결은 꺼진 상태로 유지됩니다.",
                    "Starting the bridge leaves app routing off.",
                ),
                vec![f.cmd(t("브리지 시작", "Start bridge"), PRIMARY)],
            );
        } else {
            f.y += 10;
            f.notice(
                t(
                    "이 기기의 연결이 꺼져 있습니다",
                    "This device is disconnected",
                ),
                t(
                    "기기 등록과 Codex 설치는 유지됩니다.",
                    "Device registration and Codex are retained.",
                ),
                false,
            );
        }
    }
    let secondary = if other {
        go(t("상태 다시 확인", "Refresh status"), PC_STATUS).link()
    } else if ready(f.h, WEB_OPEN) {
        go(t("OpenCodex 열기 ↗", "Open OpenCodex ↗"), WEB_OPEN).link()
    } else {
        btn(t("웹 편집 권한 필요", "Web access needed"), Tap::None)
            .link()
            .when(false)
    };
    let options = if other {
        Tap::View(Tools)
    } else {
        Tap::Open(APPS, Tools)
    };
    f.buttons(vec![
        btn(t("기기 설정", "Device settings"), options).link(),
        secondary,
    ]);
    if f.fold(0, t("연결 정보", "Connection details")) {
        f.row(t("서버 주소", "Server address"), value(p, "url"), vec![]);
        if let Some(port) = p["web"].as_u64() {
            f.row(
                t("OpenCodex 웹 포트", "Web port"),
                &port.to_string(),
                vec![],
            );
        }
        let port = if other {
            d["local"].as_u64()
        } else {
            p["port"].as_u64()
        };
        if let Some(n) = port {
            f.row(
                t("로컬 브리지", "Local bridge"),
                &format!("127.0.0.1:{n}"),
                vec![],
            )
        }
        f.row(
            t("인증 방식", "Authentication"),
            if p["mode"] == "forward" {
                t("기기별 인증 전달", "Per-device sign-in")
            } else {
                t("개인 Pod 계정", "Pod account")
            },
            vec![],
        );
    }
}
fn tools(f: &mut Flow<'_>) {
    let remote = page() == CLIENTS;
    let name = if remote {
        pc_name(&f.ui.pc)
    } else {
        t("이 PC", "This PC")
    };
    f.head(name, t("기기 설정", "Device settings"), Some(back_btn()));
    f.line();
    let ver = if remote {
        f.live
            .profile()
            .and_then(|p| p["remote"][&f.ui.pc]["version"].as_str())
            .map(str::to_owned)
    } else {
        win_cli::current_version()
    };
    let (check, check_id, version, update_id, sync) = if remote {
        (
            t("상태 확인", "Check status"),
            PC_STATUS,
            PC_VERSION,
            PC_UPDATE,
            PC_SYNC,
        )
    } else {
        (
            t("버전 확인", "Check version"),
            WINDOWS_CLI,
            WINDOWS_VERSION,
            WINDOWS_UPDATE,
            DASHBOARD_SYNC,
        )
    };
    f.row(
        "Codex CLI",
        ver.as_deref().unwrap_or("—"),
        vec![btn(check, Tap::Open(check_id, Tools))],
    );
    if f.fold(1, t("특정 버전 선택", "Choose a version")) {
        f.input(
            version,
            t(
                "설치할 버전 · 비우면 최신 안정 버전",
                "Version · leave blank for latest stable",
            ),
        );
    }
    f.buttons(vec![btn(
        t("CLI 설치 및 업데이트…", "Install / update CLI…"),
        Tap::Open(update_id, Tools),
    )]);
    f.row(
        t("모델 목록", "Model catalog"),
        t(
            "이 기기의 설정과 목록을 갱신합니다.",
            "Sync this device’s settings and catalog.",
        ),
        vec![btn(t("동기화", "Sync"), Tap::Open(sync, Tools)).link()],
    );
    if remote {
        if let Some(code) = f
            .live
            .profile()
            .and_then(|p| p["remote"][&f.ui.pc]["sync_reason"].as_str())
        {
            f.notice(
                t("모델 설정 · 마지막 확인", "Last model check"),
                models::reason(code),
                code != "applied",
            );
        } else {
            f.hint(t(
                "강제 동기화 전에 이 기기의 상태를 확인하세요.",
                "Check this device's status before forcing a sync.",
            ));
        }
    }
    f.buttons(vec![
        btn(
            t("강제 동기화…", "Force sync…"),
            Tap::Open(if remote { PC_FORCE } else { MODEL_FORCE }, Tools),
        )
        .danger(),
    ]);
    if remote {
        f.row(
            t("기기 등록", "Registration"),
            &f.ui.pc,
            vec![btn(
                t("설치 및 연결…", "Install and link…"),
                Tap::Open(PC_INSTALL, Tools),
            )],
        );
    } else {
        f.row(
            t("브리지", "Bridge"),
            &f.field(STATE),
            vec![btn(t("다시 연결", "Reconnect"), Tap::Open(RECONNECT, Tools)).link()],
        );
        f.row(
            t("로그인할 때 시작", "Start at sign-in"),
            t(
                "Windows 로그인 시 브리지 실행",
                "Start Bridge when signing in to Windows",
            ),
            vec![toggle(
                t("자동 시작", "Auto start"),
                checked(f.h, STARTUP),
                Tap::Toggle(STARTUP),
            )],
        );
        if f.fold(2, t("데스크톱 앱 다시 열기", "Restart desktop apps")) {
            f.check(CODEX, "Codex");
            f.check(CLAUDE, "Claude Desktop");
            f.buttons(vec![btn(
                t("선택한 앱 다시 시작…", "Restart selected…"),
                Tap::Open(RESTART, Tools),
            )]);
        }
        f.buttons(vec![
            btn(t("앱 선택", "Choose apps"), Tap::LocalApps),
            f.cmd(t("기존 설정 복원…", "Restore settings…"), RESTORE)
                .danger(),
        ]);
    }
}
fn probe(f: &mut Flow<'_>) {
    let remote = page() == CLIENTS;
    let who = if remote {
        pc_name(&f.ui.pc)
    } else {
        t("이 PC", "This PC")
    };
    f.head(
        who,
        t(
            "실제 모델 응답을 확인할까요?",
            "Test a real model response?",
        ),
        Some(back_btn()),
    );
    f.notice(
        t("실제 Codex 요청 1건", "One real Codex request"),
        t(
            "사용량이나 비용이 발생할 수 있습니다. 짧은 응답을 받아 정답을 확인합니다.",
            "This uses model quota and may incur charges. A short answer will be checked.",
        ),
        true,
    );
    if f.live.account.as_ref().is_some_and(|p| p.mode == "forward") {
        f.hint(t(
            "이 Pod가 해당 기기의 Codex 인증 정보를 전달받습니다.",
            "This Pod will receive this device’s Codex credentials.",
        ));
    }
    f.input(
        if remote { PC_MODEL } else { LIVE_MODEL },
        t("검사할 모델 ID", "Model ID"),
    );
    f.buttons(vec![
        go(
            t("실제 요청 검사…", "Send test request…"),
            if remote { PC_PROBE } else { LIVE_ACTIVE },
        )
        .main(),
    ]);
}
fn add(f: &mut Flow<'_>) {
    f.head(
        &system(f.h, f.live),
        t(
            "어떤 기기를 추가할까요?",
            "Which device would you like to add?",
        ),
        Some(back_btn()),
    );
    if f.live.account.is_none() {
        f.buttons(vec![
            go(t("먼저 이 PC 연결", "Connect this PC first"), LOCAL).main(),
        ]);
        return;
    }
    f.tile(
        btn(t("이 PC의 WSL", "WSL on this PC"), Tap::Wsl)
            .mark("WSL")
            .note(t(
                "설치된 Linux 배포판에서 선택",
                "Choose an installed distribution.",
            )),
    );
    f.tile(
        btn(t("다른 Linux PC", "Another Linux PC"), Tap::Linux)
            .mark("SSH")
            .note(t(
                "본인의 SSH 계정으로 접속",
                "Connect using your SSH account.",
            )),
    );
    f.tile(
        go(
            t("다른 Windows PC에서 사용", "Another Windows PC"),
            ISSUE_PAGE,
        )
        .mark("PC")
        .note(t(
            "새 기기용 연결 파일 발급",
            "Issue a new connection file.",
        )),
    );
    f.hint(t(
        "WSL과 Linux는 한 목록에서 관리합니다.",
        "Manage WSL and Linux from the same device list.",
    ));
}
fn new_pc(f: &mut Flow<'_>) {
    let wsl = f.ui.screen == Wsl;
    f.head(
        &system(f.h, f.live),
        t("연결할 기기", "Connect a device"),
        Some(back_btn()),
    );
    if wsl
        && !combo(f.h, PC_TARGET)
            .iter()
            .any(|v| v.starts_with("WSL · "))
    {
        f.hint(t(
            "설치된 WSL 배포판을 찾을 수 없습니다.",
            "No WSL distributions found.",
        ));
        f.buttons(vec![btn(t("WSL 다시 찾기", "Find WSL"), Tap::Wsl).main()]);
        return;
    }
    f.input(
        PC_TARGET,
        if wsl {
            t("배포판", "Distribution")
        } else {
            t("SSH 별칭 또는 접속 주소", "SSH alias or address")
        },
    );
    if f.fold(3, t("고급 설정", "Advanced settings")) {
        f.input(
            PC_VERSION,
            t(
                "CLI가 없을 때 설치할 버전 · 선택",
                "Version to install if missing · optional",
            ),
        );
    }
    let input = f.field(PC_TARGET);
    let valid = !input.trim().is_empty() && input.starts_with("WSL · ") == wsl;
    f.buttons(vec![
        go(t("상태 확인", "Check status"), PC_STATUS).when(valid),
        go(t("설치 및 연결…", "Install and link…"), PC_INSTALL)
            .main()
            .when(valid),
    ]);
}
fn recover(f: &mut Flow<'_>) {
    let Some(r) = pc::recovery::visible().filter(|r| r["host"] == f.ui.pc) else {
        add(f);
        return;
    };
    f.head(
        value(&r, "pod"),
        t("기존 Linux 기기와 연결", "Link an existing Linux device"),
        Some(back_btn()),
    );
    f.row(
        t("Linux 계정", "Linux account"),
        &format!("{}  ·  {}", value(&r, "account"), value(&r, "host")),
        vec![],
    );
    f.row(
        t("이미 연결된 기기", "Registered device"),
        value(&r, "device"),
        vec![status_btn(t("등록됨", "Registered"), true)],
    );
    f.y += 12;
    f.notice(t("이 PC와 사용자 그룹이 다릅니다","Different user groups"),t("내 기기라면 이 PC를 해당 그룹에 추가해서 모델 설정을 함께 관리할 수 있습니다. 기존 기기와 로그인은 유지됩니다.","Join this PC to the group only if both devices are yours. Existing devices and logins are retained."),true);
    if r["web"] == true {
        f.hint(t(
            "웹 편집 권한은 기존 프로필에 남습니다.",
            "Dashboard editing stays with your previous profile.",
        ));
    }
    f.buttons(vec![
        btn(t("다른 계정 선택", "Change login"), Tap::Linux),
        go(
            t("이 PC를 같은 그룹에 추가…", "Join this PC to the group…"),
            PC_JOIN,
        )
        .main(),
    ]);
}

fn list_range(f: &mut Flow<'_>, devices: bool, count: usize) -> std::ops::Range<usize> {
    const PER_PAGE: usize = 50;
    let requested = if devices {
        f.ui.device_start
    } else {
        f.ui.model_start
    };
    let start = if requested < count { requested } else { 0 };
    let end = (start + PER_PAGE).min(count);
    if count > PER_PAGE {
        f.buttons(vec![
            btn(
                t("이전 목록", "Previous"),
                Tap::ListPage {
                    devices,
                    start: start.saturating_sub(PER_PAGE),
                },
            )
            .when(start > 0),
            btn(format!("{}–{end} / {count}", start + 1), Tap::None).link(),
            btn(
                t("다음 목록", "Next"),
                Tap::ListPage {
                    devices,
                    start: end,
                },
            )
            .when(end < count),
        ]);
    }
    start..end
}
// Older Pods use one conflict status for both local edits and I/O errors.
// Only associate a cached check with a known device in this account.
fn remote_check<'a>(live: &'a desktop::View, row: &Value) -> Option<(&'a String, &'a Value)> {
    let device = row["device"].as_str()?;
    let account = live.account.as_ref()?;
    if row["current"] == true {
        return None;
    }
    live.profile()?["remote"]
        .as_object()?
        .iter()
        .find(|(address, report)| account.recent.contains(address) && report["device"] == device)
}
fn sync_label(live: &desktop::View, row: &Value) -> &'static str {
    if row["state"] == "conflict" && !row["reason"].is_string() {
        if let Some((_, report)) = remote_check(live, row) {
            match value(report, "sync_state") {
                "error" | "conflict" | "unverified" => {
                    return models::state(value(report, "sync_state"));
                }
                _ => {}
            }
        }
        return t("동기화 확인 필요", "Check sync");
    }
    models::state(value(row, "state"))
}
fn models_page(f: &mut Flow<'_>) {
    let group = models::display_group();
    let heading = if group.is_some() {
        go(t("지금 동기화", "Sync now"), MODEL_PUSH).main()
    } else if page() == PERSONAL {
        go(t("모델 확인", "Check models"), TO_MODELS).main()
    } else {
        go(t("목록 다시 확인", "Reload models"), LOAD_MODELS).main()
    };
    f.head(
        &format!("{}   ·   OpenCodex", system(f.h, f.live)),
        t("모델 및 동기화", "Models & sync"),
        Some(heading),
    );
    let Some(g) = group else {
        if !busy() {
            f.notice(
                t("기기 그룹 확인 필요", "Review the group"),
                &f.field(OUTPUT),
                true,
            )
        }
        f.buttons(vec![
            go(t("이 PC 동기화", "Sync this PC"), DASHBOARD_SYNC),
            go(t("내 기기로", "My device"), LOCAL),
        ]);
        return;
    };
    let items = g["models"].as_array().map_or(&[][..], Vec::as_slice);
    let devices = g["devices"].as_array().map_or(&[][..], Vec::as_slice);
    let pref = &g["preference"];
    let chosen = value(pref, "model");
    let selected = items.iter().find(|m| m["slug"] == chosen);
    f.line();
    let title = t(
        &format!("사용 모델 {}개", items.len()),
        &format!("{} available models", items.len()),
    )
    .to_owned();
    let web = if ready(f.h, WEB_OPEN) {
        go(t("모델 설정 변경 ↗", "Edit models ↗"), WEB_OPEN).link()
    } else {
        status_btn(t("웹 연결 필요", "Web access needed"), false)
    };
    f.row(
        &title,
        t(
            "서버 공통 · 사용 여부, 컨텍스트 크기, 추론 강도",
            "Server availability, context and reasoning",
        ),
        vec![web],
    );
    if f.fold(
        4,
        t(
            "모델별 사용 여부와 변경값",
            "Model availability and settings",
        ),
    ) {
        for i in list_range(f, false, items.len()) {
            let m = &items[i];
            let context = m["context"]
                .as_u64()
                .map(count)
                .unwrap_or_else(|| "—".into());
            let reasoning = m["reasoning"].as_str().unwrap_or("—");
            f.row(
                value(m, "slug"),
                &format!(
                    "{context} {}  ·  {} {reasoning}",
                    t("토큰", "tokens"),
                    t("추론", "Reasoning")
                ),
                vec![],
            );
        }
    }
    f.row(
        t("내 기본 모델", "Default model"),
        &model_label(chosen, selected.unwrap_or(&Value::Null)),
        vec![show(t("기본 모델 선택", "Choose model"), Models).link()],
    );
    if let Some(model) = selected
        && let (Some(limit), Some(pct), Some(auto)) = (
            model["context"].as_u64(),
            model["effectivePercent"].as_u64(),
            model["autoCompact"].as_u64(),
        )
        && f.fold(
            5,
            t(
                "Codex 컨텍스트와 자동 압축 기준",
                "Codex context and auto-compaction",
            ),
        )
    {
        let usable = (u128::from(limit) * u128::from(pct) / 100).min(u64::MAX.into()) as u64;
        let threshold = auto.min((u128::from(limit) * 9 / 10) as u64);
        for (label, n) in [
            (t("카탈로그 컨텍스트", "Catalog context"), limit),
            (t("유효 컨텍스트", "Usable context"), usable),
            (t("자동 압축 기준", "Auto-compaction"), threshold),
        ] {
            f.row(
                label,
                &format!("{} {}", count(n), t("토큰", "tokens")),
                vec![],
            );
        }
        f.hint(t("Codex CLI 0.177.4의 카탈로그 기준입니다. 기기별 설정과 세션에 따라 달라집니다. Caveman 요청 압축은 별도입니다.","Codex CLI 0.177.4 catalog defaults. Session overrides may differ. Caveman request compression is separate."));
    }
    f.row(
        t("자동 동기화", "Automatic sync"),
        t(
            "원본 웹의 변경 사항을 내 기기에 반영",
            "Apply model changes on my devices",
        ),
        vec![toggle(
            t("자동 동기화", "Auto-sync"),
            pref["automatic"] == true,
            Tap::Toggle(MODEL_AUTO),
        )],
    );
    let done = devices.iter().filter(|d| d["state"] == "applied").count();
    f.heading(&format!(
        "{}     {done} / {}",
        t("내 기기별 반영 상태", "Device sync"),
        devices.len()
    ));
    for i in list_range(f, true, devices.len()) {
        let d = &devices[i];
        let name = if d["current"] == true {
            t("이 PC", "This PC")
        } else {
            value(d, "device")
        };
        let label = if d["current"] == true {
            "Windows"
        } else if name.starts_with("pcw") {
            "WSL"
        } else if name.starts_with("pcl") {
            "Linux"
        } else {
            t("등록 기기", "Registered device")
        };
        let row = show(format!("{}   ›", sync_label(f.live, d)), Sync(i)).link();
        f.row(name, label, vec![row]);
    }
    f.hint(t(
        "동기화 후 새 Codex 세션에서 확인하세요.",
        "Start a new Codex session after syncing.",
    ));
    f.buttons(vec![
        go(t("내 기기로", "My device"), LOCAL).link(),
        go(t("공유 모델 연결", "Shared model"), SHARED_OPEN),
        go(t("상태 새로고침", "Refresh status"), LOAD_MODELS),
    ]);
}
fn choose_model(f: &mut Flow<'_>) {
    f.head(
        &system(f.h, f.live),
        t("내 기본 모델 선택", "Choose my model"),
        Some(back_btn()),
    );
    f.input(CHOOSE_MODEL, t("사용 가능한 모델", "Available models"));
    f.info(MODEL_DETAILS);
    f.buttons(vec![
        go(t("내 기본 모델 저장", "Save my default model"), MODEL_SAVE).main(),
    ]);
}
fn device_status(f: &mut Flow<'_>, i: usize) {
    let g = models::display_group().unwrap_or_default();
    let row = &g["devices"][i];
    let state = value(row, "state");
    f.head(
        value(row, "device"),
        t("동기화 상태", "Sync status"),
        Some(back_btn()),
    );
    let checked = remote_check(f.live, row);
    let message = match row["reason"].as_str() {
        Some(code) => models::reason(code),
        None => match state {
            "applied" | "unavailable" => models::reason(state),
            "conflict" | "error" | "unverified" => t(
                "기기 설정에서 ‘상태 확인’을 누르세요. 이전 연결 도구는 ‘설치 및 연결…’로 갱신하세요.",
                "Check status in Device settings. Use Install and link to update an older client.",
            ),
            _ => t(
                "기기에서 브리지가 실행 중인지 확인하세요.",
                "Check whether this device’s bridge is running.",
            ),
        },
    };
    f.notice(sync_label(f.live, row), message, state != "applied");
    if row["current"] == true {
        f.buttons(vec![
            go(t("이 PC 동기화", "Sync this PC"), DASHBOARD_SYNC).main(),
            go(t("강제 동기화…", "Force sync…"), MODEL_FORCE).danger(),
        ]);
    } else if let Some((address, report)) = checked {
        if let Some(code) = report["sync_reason"].as_str() {
            f.notice(
                t("기기에서 마지막으로 확인한 결과", "Last device check"),
                models::reason(code),
                code != "applied",
            );
        }
        f.buttons(vec![
            btn(t("기기 열기", "Open device"), Tap::Device(address.clone())).main(),
        ]);
    } else {
        f.buttons(vec![go(t("내 기기 목록", "My devices"), LOCAL).main()]);
    }
}
fn progress(f: &mut Flow<'_>, step: u8, oauth: u8) {
    if oauth > 0 {
        let subject = match oauth::device() {
            1 => t("이 PC · Codex CLI", "This PC · Codex CLI").to_owned(),
            2 => format!("{} · Codex CLI", f.ui.pc),
            _ => server::owner(f.h),
        };
        let title = match oauth {
            1 => t("로그인 준비 중", "Preparing sign-in"),
            2 => t("브라우저 승인 대기", "Waiting for browser approval"),
            3 => t("계정 등록 확인 중", "Verifying account"),
            _ => t("취소 중", "Cancelling"),
        };
        f.head(&subject, title, None);
        f.meter(oauth.min(3), 3);
        f.notice("", &f.field(OUTPUT), false);
        if matches!(oauth, 1 | 2) {
            f.buttons(vec![btn(t("로그인 취소", "Cancel sign-in"), Tap::Cancel)])
        }
    } else {
        f.head(t("자동 설정", "Automatic setup"), &f.field(OUTPUT), None);
        f.meter(step, 5);
        for (index, name) in [
            "Codex CLI",
            t("서버 준비", "Server setup"),
            t("Pod 확인", "Pod check"),
            t("연결 검사", "Connection check"),
            t("모델 동기화", "Sync models"),
        ]
        .iter()
        .enumerate()
        {
            let n = index as u8 + 1;
            f.row(
                name,
                "",
                vec![status_btn(
                    if n < step {
                        t("완료", "Done")
                    } else if n == step {
                        t("진행 중", "Running")
                    } else {
                        t("대기", "Waiting")
                    },
                    n <= step,
                )],
            );
        }
    }
}
