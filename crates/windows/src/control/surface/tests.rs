use super::*;
use serde_json::json;
fn pump_messages() {
    unsafe {
        let mut m = MSG::default();
        for _ in 0..400 {
            if PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
fn press(tap: Tap) {
    let scene = current();
    let index = scene
        .buttons
        .iter()
        .position(|b| b.tap == tap && b.enabled)
        .unwrap_or_else(|| panic!("unavailable {tap:?} in {:?}", scene.key));
    let hwnd = POOL.with_borrow(|v| v[index]);
    assert!(!hwnd.is_null());
    unsafe {
        SendMessageW(hwnd, BM_CLICK, 0, 0);
    }
    pump_messages();
}
fn start_page(h: HWND, p: i32, screen: Screen) {
    show_page(h, p);
    UI.with_borrow_mut(|s| {
        s.enter(screen);
        s.page = page();
        s.result = false;
        s.expanded = 0;
        if p == CLIENTS {
            s.pc = "lab@my-linux".to_owned();
        }
    });
    actions::prepare_page(h, p);
    push(h, true);
}
fn sample() {
    let recent = vec!["WSL · Ubuntu-24.04".to_string(), "lab@my-linux".to_string()];
    let public = json!({
        "applied":true,"online":true,"compression":true,"name":"fixture-pc","mode":"server","url":"https://192.168.44.17:18787",
        "port":19066,"web":18801,"model":"gpt-6.3-astra","metadata":{"context":272000,"reasoning":"low"},
        "remote":{"lab@my-linux":{"applied":true,"compression":true,"models":3,"verified":true,"local":19099,"version":"0.177.4","cli_signed":true}}
    });
    desktop::replace(desktop::View {
        state: Status::Online,
        applied: true,
        claude: false,
        account: Some(desktop::Account {
            name: "fixture-pc".into(),
            key_id: [0; 32],
            port: 19066,
            url: "https://192.168.44.17:18787".into(),
            mode: "server".into(),
            web: Some(18801),
            recent,
            compression: true,
            public,
        }),
        saved: vec!["fixture-pc".into(), "travel-pc".into()],
    });
}
fn pod_fixture(h: HWND, ready: bool) {
    let server = crate::ssh::Pod {
        name: "opencodex".into(),
        active: true,
        inactive: None,
        port: 18787,
        admin_port: Some(18801),
        forward: false,
        ip: "192.168.44.17".parse().unwrap(),
        fingerprint: Some("1".repeat(64)),
    };
    let stopped = crate::ssh::Pod {
        port: 18848,
        name: "spare".into(),
        active: false,
        ..server.clone()
    };
    set(h, DEST, "workshop");
    setup::inspected(
        h,
        setup::Target {
            host: "workshop".into(),
            owner: "user".into(),
        },
        crate::bootstrap::Readiness {
            supported: true,
            ready,
            legacy_issuer: false,
            legacy_control: false,
            home: "/home/user".into(),
            owner: "user".into(),
            summary: "Linux".into(),
            lan: Some(server.ip),
            pods: ready.then_some(vec![server, stopped]),
        },
    );
    push(h, true);
}
fn proxy_fixture(h: HWND) -> Result<()> {
    use crate::network::{Change, Endpoint, Outbound, Report, State};
    use caveman_pod_proxy::config;
    let ep = Endpoint {
        state: State::Online,
        healthy: true,
        managed: false,
        blocked: false,
    };
    let mut report = Report {
        pod: setup::current(h).context("initial Pod missing")?,
        source: "192.168.44.11".parse()?,
        gateway: ep,
        admin: Some(ep),
        policy: "owner".into(),
        can_revoke: false,
        change: Change::Check,
        changed: 0,
        certificate: vec![8],
        same_source: true,
        outbound: Outbound {
            ca: Some(caveman_pod_proxy::ca::State {
                review: [27; 32],
                pins: vec![],
            }),
            policy: "owner".into(),
            state: "https".into(),
            auto: "off".into(),
            oauth: true,
            failure: "reset".into(),
            proxy: Some(config::inspect("lab", "", "http://proxy.example.org:3128")),
            ..Default::default()
        },
    };
    let enabled = |id| {
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(id) && b.enabled)
    };
    lan::finished_check(h, Ok(report.clone()));
    start_page(h, OUTBOUND_PAGE, Screen::Main);
    check_layout(h);
    assert_eq!(text(h, PROXY_URL), "http://proxy.example.org:3128");
    assert!(enabled(PROXY_SAVE) && !enabled(PROXY_UNDO) && !enabled(OUT_AUTO));
    assert!(text(h, OUT_STATE).contains("ECONNRESET"));
    assert!(!format!("{:?}", current().drawings).contains("TCP 443"));
    preview("proxy")?;
    assert!(enabled(CA_PICK) && !enabled(CA_APPLY) && !enabled(CA_REMOVE));
    let cert = lan::ca::example_ca();
    let bundle = caveman_pod_proxy::ca::Bundle::parse(cert.der()).unwrap();
    lan::ca::fixture(h, bundle.clone())?;
    push(h, true);
    check_layout(h);
    assert!(enabled(CA_APPLY) && enabled(CA_ONLY) && enabled(CA_CLEAR) && !enabled(PROXY_SAVE));
    assert!(format!("{:?}", current().drawings).contains("Example Office CA"));
    assert!(!format!("{:?}", current()).contains("BEGIN CERTIFICATE"));
    preview("ca-attached")?;
    press(Tap::Run(CA_CLEAR));
    assert!(!enabled(CA_APPLY) && enabled(PROXY_SAVE));
    assert!(!current().fields.iter().any(|f| f.id == PROXY_URL));
    press(Tap::Fold(5));
    assert!(current().fields.iter().any(|f| f.id == PROXY_URL));
    check_layout(h);
    set(h, PROXY_URL, "");
    pump_messages();
    assert!(!enabled(PROXY_SAVE));
    set(h, PROXY_URL, "manual.example:3128");
    pump_messages();
    assert!(enabled(PROXY_SAVE));
    press(Tap::Fold(5));
    assert_eq!(text(h, PROXY_URL), "http://proxy.example.org:3128");
    press(Tap::Run(OUT_BACK));
    assert_eq!(page(), NETWORK_PAGE);
    assert!(text(h, PROXY_URL).is_empty());
    report.outbound.proxy = Some(config::inspect("lab", "", ""));
    lan::finished_check(h, Ok(report.clone()));
    assert_eq!(page(), OUTBOUND_PAGE);
    start_page(h, OUTBOUND_PAGE, Screen::Main);
    check_layout(h);
    assert!(!enabled(PROXY_SAVE) && text(h, PROXY_URL).is_empty());
    assert!(current().fields.iter().any(|f| f.id == PROXY_URL));
    preview("proxy-manual")?;
    lan::ca::fixture(h, bundle.clone())?;
    push(h, true);
    check_layout(h);
    assert!(enabled(CA_APPLY) && !enabled(CA_ONLY));
    press(Tap::Run(OUT_BACK));
    assert!(lan::ca::summary(&lan::ca::state(h).unwrap()).is_none());
    let file = config::install("lab", "", "http://proxy.example.org:3128").unwrap();
    report.outbound.proxy = Some(config::inspect("lab", &file, ""));
    report.outbound.state = "tls".into();
    report.outbound.status = Some(200);
    report.outbound.ca = Some(caveman_pod_proxy::ca::State {
        review: [35; 32],
        pins: bundle.pins(),
    });
    report.outbound.failure.clear();
    lan::finished_check(h, Ok(report.clone()));
    start_page(h, NETWORK_PAGE, Screen::Main);
    check_layout(h);
    assert!(enabled(NET_EGRESS));
    press(Tap::Run(NET_EGRESS));
    check_layout(h);
    assert!(enabled(PROXY_UNDO) && !enabled(PROXY_SAVE));
    assert!(enabled(CA_PICK) && enabled(CA_REMOVE));
    assert!(lan::ca::fixture(h, bundle).is_err());
    assert!(!current().fields.iter().any(|f| f.id == PROXY_URL));
    preview("proxy-saved")?;
    report.outbound.proxy = Some(config::inspect("lab", "HTTPS_PROXY=http://manual", ""));
    lan::finished_check(h, Ok(report));
    start_page(h, OUTBOUND_PAGE, Screen::Main);
    check_layout(h);
    assert!(!enabled(PROXY_UNDO) && !enabled(PROXY_SAVE));
    start_page(h, PODS, Screen::Main);
    assert!(lan::proxy(h).is_none());
    Ok(())
}

fn check_layout(h: HWND) {
    let tree = current();
    assert!(!tree.buttons.is_empty());
    let mut all = Vec::new();
    for (i, b) in tree.buttons.iter().enumerate() {
        if let Tap::Run(id) | Tap::Open(id, _) = b.tap {
            assert!(
                actions::permitted(page(), id),
                "invalid command {id} on {:?}",
                tree.key
            );
        }
        let window = POOL.with_borrow(|v| v[i]);
        assert!(!window.is_null(), "missing button at index {i}");
        assert!(unsafe { GetDlgCtrlID(window) } == BASE + i as i32);
        if b.area == Area::Body {
            all.push((b.pos, &b.text));
        }
    }
    for edit in &tree.fields {
        let handle = item(h, edit.id);
        assert!(!handle.is_null(), "missing field {}", edit.id);
        assert_eq!(unsafe { GetParent(handle) }, HOST.get().unwrap().body);
        all.push((edit.pos, &edit.label));
    }
    for (i, (a, name)) in all.iter().enumerate() {
        assert!(
            a.x >= 0 && a.x + a.w <= tree.main.w && a.end() <= tree.main_end && a.y >= 0,
            "clipped {name} {a:?} in {:?}",
            tree.key
        );
        for (b, n) in &all[i + 1..] {
            assert!(
                a.x >= b.x + b.w || b.x >= a.x + a.w || a.y >= b.end() || b.y >= a.end(),
                "overlapping {name} and {n} in {:?}",
                tree.key
            );
        }
    }
}
// Win32 skips repaint requests for hidden windows. Show only this synthetic
// fixture beyond the virtual desktop, without activating it or reading pixels.
fn check_scroll_repaint(h: HWND) {
    sample();
    start_page(h, DASH, Screen::Menu);
    unsafe {
        let width = scale(916);
        SetWindowPos(
            h,
            HWND_BOTTOM,
            GetSystemMetrics(SM_XVIRTUALSCREEN) - width - 16,
            0,
            width,
            scale(460),
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    pump_messages();
    let scene = current();
    for area in [Area::Body, Area::Rail] {
        let pane = area.handle(HOST.get().unwrap());
        assert!(scene.limit(area) >= 64);
        unsafe {
            SendMessageW(pane, WM_VSCROLL, SB_TOP as usize, 0);
        }
        let (index, button) = scene
            .buttons
            .iter()
            .enumerate()
            .find(|(_, b)| b.area == area && b.pos.y >= 64 && b.pos.end() <= scene.main.h)
            .expect("a button visible throughout the scroll");
        let child = POOL.with_borrow(|v| v[index]);
        for (msg, param, expected) in [
            (WM_VSCROLL, SB_LINEDOWN as usize, 33),
            (WM_VSCROLL, SB_LINEUP as usize, 0),
            (WM_MOUSEWHEEL, ((-120i16) as u16 as usize) << 16, 64),
            (WM_MOUSEWHEEL, 120 << 16, 0),
        ] {
            unsafe {
                ValidateRect(child, null());
                SendMessageW(pane, msg, param, 0);
                assert_eq!(area.offset(), expected);
                let mut at = POINT::default();
                MapWindowPoints(child, pane, &mut at, 1);
                assert_eq!(at.y, button.pos.win(expected).top);
                // The vertical scrollbar narrows the rail's client area.
                // Win32 may clip the dirty rectangle to that viewport.
                let mut pane_rect = RECT::default();
                GetClientRect(pane, &mut pane_rect);
                OffsetRect(&mut pane_rect, -at.x, -at.y);
                let mut client = RECT::default();
                GetClientRect(child, &mut client);
                let mut visible = RECT::default();
                assert_ne!(IntersectRect(&mut visible, &client, &pane_rect), 0);
                let mut dirty = RECT::default();
                assert_ne!(GetUpdateRect(child, &mut dirty, 0), 0, "{area:?}");
                assert!(
                    dirty.left <= visible.left
                        && dirty.top <= visible.top
                        && dirty.right >= visible.right
                        && dirty.bottom >= visible.bottom,
                    "partial repaint in {area:?} at offset {expected}, dirty {:?}, visible {:?}",
                    (dirty.left, dirty.top, dirty.right, dirty.bottom),
                    (visible.left, visible.top, visible.right, visible.bottom)
                );
                UpdateWindow(child);
            }
        }
    }
    unsafe {
        ShowWindow(h, SW_HIDE);
    }
}

pub(in crate::control) fn integration(h: HWND) -> Result<()> {
    use Screen::*;
    assert!(active());
    preview("welcome")?;
    assert_eq!(page(), CONNECT);
    assert!(current().buttons.iter().any(|b| b.tap == Tap::View(File)));
    press(Tap::View(File));
    check_layout(h);
    assert!(
        (unsafe { GetWindowLongW(item(h, PASSWORD), GWL_STYLE) } as u32 & ES_PASSWORD as u32) != 0
    );
    preview("file")?;
    let can_import = || {
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Open(IMPORT, File) && b.enabled)
    };
    assert!(!can_import());
    set(h, PATH, "offline-test.caveconn");
    pump_messages();
    assert!(can_import());
    set(h, PATH, "");
    pump_messages();
    assert!(!can_import());
    set(h, PASSWORD, "private-test-input");
    push(h, false);
    assert_eq!(text(h, PASSWORD), "private-test-input");
    assert!(!format!("{:?}", current()).contains("private-test-input"));
    press(Tap::Back);
    assert!(text(h, PASSWORD).is_empty());
    press(Tap::Run(TO_SETUP));
    preview("ssh")?;
    assert_eq!(page(), REMOTE);
    set(h, DEST, "workshop");
    assert_eq!(text(h, DEST), "workshop");
    pod_fixture(h, false);
    assert_eq!(page(), PREPARE);
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(QUICK_FIRST) && b.enabled)
    );
    pod_fixture(h, true);
    preview("pods")?;
    assert_eq!(page(), PODS);
    press(Tap::SelectPod(1));
    assert!(
        current()
            .buttons
            .iter()
            .all(|b| b.tap != Tap::Run(QUICK_EXISTING))
    );
    press(Tap::SelectPod(0));
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(QUICK_EXISTING) && b.enabled)
    );
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(TO_NETWORK) && b.enabled)
    );
    proxy_fixture(h)?;
    press(Tap::Run(TO_NEW));
    assert_eq!(text(h, POD_NAME), "opencodex2");
    assert!(!current().fields.iter().any(|f| f.id == GATEWAY_PORT));
    press(Tap::Fold(1));
    check_layout(h);
    press(Tap::Web);
    assert!(!current().fields.iter().any(|f| f.id == ADMIN_PORT));
    press(Tap::Run(BACK_NEW));
    press(Tap::Run(TO_ISSUE));
    set(h, ISSUE_DEVICE, "sparepc");
    assert!(text(h, ISSUE_PATH).ends_with("sparepc.caveconn"));
    check_layout(h);
    sample();
    refresh(h);
    start_page(h, LOCAL, Main);
    check_layout(h);
    assert_eq!(page(), DASH);
    preview("home")?;
    assert_eq!(
        current().limit(Area::Body),
        0,
        "Frequent controls should fit in the initial window."
    );
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.enabled && b.tap == Tap::Run(WEB_OPEN))
    );
    let identity = desktop::current();
    let mut no_web = (*identity).clone();
    no_web.account.as_mut().unwrap().web = None;
    desktop::replace(no_web);
    refresh(h);
    push(h, true);
    assert!(
        !current()
            .buttons
            .iter()
            .any(|b| b.enabled && b.tap == Tap::Run(WEB_OPEN))
    );
    desktop::replace((*identity).clone());
    refresh(h);
    push(h, true);

    for _ in 0..15 {
        press(Tap::Open(APPS, Tools));
        assert_eq!(current().key.1, Tools);
        press(Tap::Back);
        assert_eq!(page(), DASH);
    }
    press(Tap::Device("lab@my-linux".into()));
    preview("remote")?;
    assert_eq!(text(h, PC_TARGET), "lab@my-linux");
    assert_eq!(current().key.2, "lab@my-linux");

    pc::recovery::fixture_link(setup::current(h).unwrap());
    UI.with_borrow_mut(|s| {
        s.last_pc = s.pc.clone();
        s.started = Some((PC_STATUS, CLIENTS, Main));
    });
    finished(h);
    assert_eq!(current().key.1, Recover);
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.enabled && b.tap == Tap::Run(PC_JOIN))
    );
    preview("recovery")?;
    pc::recovery::clear();
    // An accepted group switch retains a target only if that address is
    // present in the new identity's verified history.
    let mut linked = (*desktop::current()).clone();
    linked.account.as_mut().unwrap().key_id = [1; 32];
    desktop::replace(linked);
    UI.with_borrow_mut(|s| s.started = Some((PC_JOIN, CLIENTS, Main)));
    finished(h);
    assert_eq!(current().key.1, Main);
    assert_eq!(current().key.2, "lab@my-linux");
    let mut unrelated = (*desktop::current()).clone();
    unrelated.account.as_mut().unwrap().key_id = [2; 32];
    unrelated.account.as_mut().unwrap().recent.clear();
    desktop::replace(unrelated);
    push(h, true);
    assert!(current().key.2.is_empty());
    sample();
    refresh(h);
    push(h, true);
    press(Tap::Add);
    press(Tap::Linux);
    assert!(combo(h, PC_TARGET).contains(&"lab@my-linux".to_string()));
    assert!(!combo(h, PC_TARGET).iter().any(|n| n.starts_with("WSL · ")));
    let can_check = || {
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(PC_STATUS) && b.enabled)
    };
    assert!(!can_check());
    set(h, PC_TARGET, "fixture@lab");
    unsafe {
        SendMessageW(
            h,
            WM_COMMAND,
            PC_TARGET as usize | ((CBN_EDITCHANGE as usize) << 16),
            item(h, PC_TARGET) as isize,
        );
    }
    pump_messages();
    assert!(can_check());
    for _ in 0..50 {
        push(h, false)
    }
    assert_eq!(text(h, PC_TARGET), "fixture@lab");
    press(Tap::Back);
    press(Tap::Back);
    assert_eq!(page(), DASH);
    let mut hits = 0;
    for _ in 0..100 {
        let old = POOL.with_borrow(Clone::clone);
        push(h, false);
        assert_eq!(old, POOL.with_borrow(Clone::clone));
        press(Tap::View(Probe));
        assert_eq!(current().key.1, Probe);
        press(Tap::Back);
        hits += 1;
    }
    assert_eq!(hits, 100);
    start_page(h, POD_HUB, Main);
    pod::prepare(h);
    let _ = pod::remember_components(
        &json!({"mode":"pool","roster":true,"openai":true,"login":"missing","eligible":1,
        "opencodex":"2.100.22","caveman":"5.1.0","codex":"0.177.3","poolReady":1,"poolTotal":2}),
    );
    push(h, true);
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Open(HUB_CHECK, Versions) && b.enabled)
    );
    assert!(!actions::permitted(MAINTENANCE, HUB_CHECK));
    press(Tap::View(Login));
    preview("login")?;
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Open(HUB_LOGIN, Login) && !b.enabled)
    );
    press(Tap::Own);
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Open(HUB_LOGIN, Login) && b.enabled)
    );
    start_page(h, SHARED_PAGE, Main);
    preview("shared")?;
    set(h, SHARED_KEY, "fixture-key");
    set(h, SHARED_URL, "https://models.example.org/v1");
    assert!(text(h, SHARED_KEY).is_empty());
    start_page(h, MODEL_EDITOR, Main);
    models::render(
        h,
        Some(models::fixture_group(
            json!({"preference":{"model":"test/model","automatic":true,"revision":1},
        "models":[{"slug":"test/model","context":872000,"effectivePercent":95,"autoCompact":784800,"reasoning":"low"}],
        "devices":[{"device":"fixture-pc","current":true,"state":"conflict","reason":"model_catalog_json","revision":1},
                    {"device":"fixture-remote","current":false,"state":"conflict","revision":1}]}),
        )),
    );
    push(h, true);
    press(Tap::Fold(5));
    let shown = format!("{:?}", current().drawings);
    for n in ["872,000", "828,400", "784,800"] {
        assert!(shown.contains(n), "missing context figure {n}");
    }
    preview("models")?;
    press(Tap::View(Sync(0)));
    assert!(format!("{:?}", current().drawings).contains("model_catalog_json"));
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(MODEL_FORCE))
    );
    press(Tap::Back);
    press(Tap::View(Sync(1)));
    assert!(
        !current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(MODEL_FORCE))
    );
    press(Tap::Back);
    press(Tap::View(Models));
    unsafe {
        SendMessageW(item(h, CHOOSE_MODEL), CB_SETCURSEL, 0, 0);
    }
    press(Tap::Back);
    assert_eq!(
        unsafe { SendMessageW(item(h, CHOOSE_MODEL), CB_GETCURSEL, 0, 0) },
        1
    );
    start_page(h, PODS, Main);
    press(Tap::Fold(1));
    press(Tap::Run(TO_DELETE));
    assert!(!checked(h, DELETE_IMAGE));
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(DELETE_CONFIRM) && !b.enabled)
    );
    set(h, DELETE_NAME, "unrelated");
    pump_messages();
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(DELETE_CONFIRM) && !b.enabled)
    );
    set(h, DELETE_NAME, "opencodex");
    pump_messages();
    assert!(
        current()
            .buttons
            .iter()
            .any(|b| b.tap == Tap::Run(DELETE_CONFIRM) && b.enabled)
    );
    press(Tap::Run(DELETE_CANCEL));
    assert_eq!(page(), PODS);
    assert!(text(h, DELETE_NAME).is_empty());
    assert!(actions::permitted(MODEL_EDITOR, MODEL_FORCE));
    assert!(actions::permitted(APPS, MODEL_FORCE));
    assert!(actions::permitted(CLIENTS, PC_FORCE));
    assert!(!actions::permitted(POD_HUB, PC_FORCE));
    assert!(!actions::permitted(CLIENTS, HUB_CHECK));
    assert!(!actions::permitted(CLIENTS, MODEL_FORCE));
    assert!(!actions::permitted(MODEL_EDITOR, PC_FORCE));
    assert!(!actions::permitted(DASH, DELETE_CONFIRM));
    assert!(!actions::permitted(CLIENTS, OUT_AUTO));
    assert!(!actions::permitted(CONNECT, PC_JOIN));
    assert!(!actions::permitted(REMOTE, QUICK_EXISTING));
    let demos = [
        (CONNECT, File),
        (DASH, Main),
        (DASH, Probe),
        (DASH, Server),
        (DASH, Settings),
        (DASH, Menu),
        (SAVED, Main),
        (APPS, Main),
        (APPS, Tools),
        (CLIENTS, Main),
        (CLIENTS, Tools),
        (CLIENTS, Add),
        (CLIENTS, Ssh),
        (CLIENTS, Wsl),
        (CLIENTS, Probe),
        (REMOTE, Main),
        (PREPARE, Main),
        (PODS, Main),
        (NEW_POD, Main),
        (NETWORK_PAGE, Main),
        (OUTBOUND_PAGE, Main),
        (ISSUE_PAGE, Main),
        (SHARED_PAGE, Main),
        (ACCESS, Main),
        (POD_HUB, Main),
        (POD_HUB, Login),
        (POD_HUB, PodTest),
        (POD_HUB, Versions),
        (POD_HUB, DeviceLogin),
        (DELETE_PAGE, Main),
        (MAINTENANCE, Main),
        (TRANSFER, Main),
        (MODEL_EDITOR, Main),
        (MODEL_EDITOR, Models),
        (MODEL_EDITOR, Sync(0)),
        (MODEL_EDITOR, Sync(1)),
        (DASH, Details),
    ];
    let catalog: Vec<_> = (1..=310)
        .map(|i| json!({"slug":format!("test-{i}"),"context":128000}))
        .collect();
    start_page(h, MODEL_EDITOR, Main);
    models::render(
        h,
        Some(models::fixture_group(json!({
            "models":catalog,"devices":[],"preference":{"revision":1,"automatic":true,"model":null}
        }))),
    );
    push(h, true);
    press(Tap::Fold(4));
    for n in 1..=6 {
        press(Tap::ListPage {
            devices: false,
            start: 50 * n,
        });
    }
    assert!(format!("{:?}", current().drawings).contains("test-310"));
    let mut layouts = 0;
    for ko in [true, false] {
        test_language(ko);
        for width in [445, 680, 745, 916, 1270] {
            unsafe {
                SetWindowPos(
                    h,
                    null_mut(),
                    0,
                    0,
                    scale(width),
                    scale(665),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            pump_messages();
            for (native, screen) in demos {
                start_page(h, native, screen);
                if native == MODEL_EDITOR {
                    models::render(
                        h,
                        Some(models::fixture_group(
                            json!({"preference":{"model":"test/model","automatic":true,"revision":1},
                    "models":[{"slug":"test/model","context":872000,"effectivePercent":95,"autoCompact":784800,"reasoning":"low"}],
                    "devices":[{"device":"fixture-pc","current":true,"state":"conflict","reason":"model_catalog_json","revision":1},
                    {"device":"fixture-remote","current":false,"state":"conflict","revision":1}]}),
                        )),
                    );
                }
                UI.with_borrow_mut(|s| s.expanded = u64::MAX);
                push(h, true);
                check_layout(h);
                layouts += 1;
            }
        }
    }
    check_scroll_repaint(h);
    println!(
        "Native Rust UI verified at {} DPI: {layouts} layouts, {hits} polling/click cycles, scrolling and child repaint, masked fields, registration, selection and login guards.",
        DPI.load(Ordering::Relaxed)
    );
    Ok(())
}

// Optional offline previews of the synthetic test fixture, never a screen
// capture of a user's desktop or any other process.
fn preview(name: &str) -> Result<()> {
    if DPI.load(Ordering::Relaxed) != 96 {
        return Ok(());
    }
    use std::io::Write;
    let Some(dir) = std::env::var_os("CAVECODEX_FIXTURE_OUTPUT").map(PathBuf::from) else {
        return Ok(());
    };
    ensure!(dir.is_absolute() && dir.is_dir() && !dir.is_symlink());
    let host = HOST.get().unwrap();
    let scene = current();
    let mut r = RECT::default();
    unsafe {
        GetClientRect(host.root, &mut r);
        let (width, height) = (r.right, r.bottom);
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let meta = BITMAPINFO {
            bmiHeader: header,
            ..Default::default()
        };
        let mut ptr = null_mut();
        let context = GetDC(host.root);
        let dc = CreateCompatibleDC(context);
        let bm = CreateDIBSection(context, &meta, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        ensure!(!ptr.is_null() && !dc.is_null() && !bm.is_null());
        let old = SelectObject(dc, bm);
        for (area, box2) in [
            (Area::Window, rect(0, 0, 9999, 9999)),
            (Area::Rail, scene.rail),
            (Area::Body, scene.main),
        ] {
            if box2.w == 0 {
                continue;
            }
            let state = SaveDC(dc);
            SetViewportOrgEx(dc, scale(box2.x), scale(box2.y), null_mut());
            IntersectClipRect(dc, 0, 0, scale(box2.w), scale(box2.h));
            paint::draw_canvas(dc, area.handle(host), area);
            for (index, b) in scene
                .buttons
                .iter()
                .enumerate()
                .filter(|(_, b)| b.area == area)
            {
                let p = b.pos.win(area.offset());
                let saved = SaveDC(dc);
                OffsetViewportOrgEx(dc, p.left, p.top, null_mut());
                let item = DRAWITEMSTRUCT {
                    CtlID: BASE as u32 + index as u32,
                    hDC: dc,
                    rcItem: RECT {
                        right: p.right - p.left,
                        bottom: p.bottom - p.top,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                paint::button(&item);
                RestoreDC(dc, saved);
            }
            if area == Area::Body {
                for f in &scene.fields {
                    let win = item(host.root, f.id);
                    let mut b = RECT::default();
                    GetWindowRect(win, &mut b);
                    MapWindowPoints(null_mut(), host.body, &mut b as *mut _ as *mut POINT, 2);
                    let saved = SaveDC(dc);
                    OffsetViewportOrgEx(dc, b.left, b.top, null_mut());
                    IntersectClipRect(dc, 0, 0, b.right - b.left, b.bottom - b.top);
                    SendMessageW(
                        win,
                        WM_PRINT,
                        dc as usize,
                        (PRF_CLIENT | PRF_NONCLIENT | PRF_CHILDREN | PRF_ERASEBKGND) as isize,
                    );
                    RestoreDC(dc, saved);
                }
            }
            RestoreDC(dc, state);
        }
        GdiFlush();
        let bytes = std::slice::from_raw_parts(ptr as *const u8, (width * height * 4) as usize);
        let mut out = std::fs::File::create(dir.join(format!("screen-{name}.bmp")))?;
        out.write_all(b"BM")?;
        out.write_all(&(54 + bytes.len() as u32).to_le_bytes())?;
        out.write_all(&[0, 0, 0, 0, 54, 0, 0, 0])?;
        out.write_all(std::slice::from_raw_parts(
            &header as *const _ as *const u8,
            40,
        ))?;
        out.write_all(bytes)?;
        SelectObject(dc, old);
        DeleteObject(bm);
        DeleteDC(dc);
        ReleaseDC(host.root, context);
    }
    Ok(())
}
