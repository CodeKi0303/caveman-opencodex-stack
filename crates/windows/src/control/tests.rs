use super::*;

static FORM_TEST: Mutex<()> = Mutex::new(());

fn visible(h: HWND, id: i32) -> bool {
    unsafe { (GetWindowLongW(item(h, id), GWL_STYLE) as u32 & WS_VISIBLE) != 0 }
}

fn check_bounds(h: HWND, page: i32) {
    show_page(h, page);
    assert!(!text(h, HEADER).is_empty());
    let mut widgets = vec![];
    unsafe {
        let mut frame = RECT::default();
        assert_ne!(GetClientRect(h, &mut frame), 0);
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            let id = GetDlgCtrlID(child);
            let group = GetWindowLongPtrW(child, GWLP_USERDATA) as i32;
            assert_eq!(
                visible(h, id),
                group == 0
                    || (group == page
                        && (id != UPDATE_ISSUER || setup::legacy_issuer())
                        && !matches!(id, PROXY_URL | PROXY_SAVE | PROXY_UNDO)),
                "page {page}, widget {id}"
            );
            if visible(h, id) {
                let mut r = RECT::default();
                assert_ne!(GetWindowRect(child, &mut r), 0);
                MapWindowPoints(null_mut(), h, (&mut r as *mut RECT).cast(), 2);
                assert!(
                    r.left >= 0 && r.top >= 0 && r.right <= frame.right && r.bottom <= frame.bottom,
                    "widget {id} outside page {page}"
                );
                let mut class = [0u16; 32];
                let n = GetClassNameW(child, class.as_mut_ptr(), class.len() as i32);
                if String::from_utf16_lossy(&class[..n as usize]).eq_ignore_ascii_case("BUTTON") {
                    let dc = GetDC(child);
                    let old = SelectObject(dc, SendMessageW(child, WM_GETFONT, 0, 0) as _);
                    let label = wide(text(h, id));
                    let mut size = SIZE::default();
                    let measured = GetTextExtentPoint32W(
                        dc,
                        label.as_ptr(),
                        label.len() as i32 - 1,
                        &mut size,
                    );
                    SelectObject(dc, old);
                    ReleaseDC(child, dc);
                    assert_ne!(measured, 0);
                    let inset = if r.left < scale(196) {
                        scale(20)
                    } else {
                        scale(10)
                    };
                    assert!(
                        size.cx + inset <= r.right - r.left,
                        "button {id} too narrow on page {page}"
                    );
                }
                for (other, rect) in &widgets {
                    let mut intersection = RECT::default();
                    assert_eq!(
                        IntersectRect(&mut intersection, rect, &r),
                        0,
                        "overlapping widgets {other} and {id} on page {page}"
                    );
                }
                widgets.push((id, r));
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    assert!(widgets.len() > 16);
}

// Render this test's ListBox into an in-memory surface. Checking the string
// count alone cannot detect a blank owner-drawn row.
fn check_inventory_render(h: HWND) {
    unsafe {
        let list = item(h, POD);
        let mut frame = RECT::default();
        assert_ne!(GetClientRect(list, &mut frame), 0);
        let device = GetDC(list);
        let dc = CreateCompatibleDC(device);
        let surface = CreateCompatibleBitmap(device, frame.right, frame.bottom);
        assert!(!dc.is_null() && !surface.is_null());
        let old = SelectObject(dc, surface);
        SendMessageW(
            list,
            WM_PRINTCLIENT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        let mut results = vec![];
        for index in [0, 1] {
            let top = index * scale(27);
            let bg = GetPixel(dc, scale(4), top + scale(3));
            for (from, to) in [(8, 170), (310, 400), (425, 593)] {
                let ink = (top + scale(4)..top + scale(23))
                    .any(|y| (scale(from)..scale(to)).any(|x| GetPixel(dc, x, y) != bg));
                results.push(ink);
            }
        }
        SelectObject(dc, old);
        DeleteObject(surface);
        DeleteDC(dc);
        ReleaseDC(list, device);
        assert_eq!(
            results, [true; 6],
            "Pod names, states and endpoints must be visible on both rows"
        );
    }
}

// Create only the test's own hidden Win32 controls. No client state, SSH,
// installer, transfer, app restart or WSL process participates in this test.
#[test]
fn first_run_and_existing_server() -> Result<()> {
    let _guard = FORM_TEST.lock().unwrap();
    for dpi in [96, 120, 144, 192, 84] {
        DPI.store(dpi, Ordering::Relaxed);
        for ko in [false, true] {
            test_language(ko);
            exercise_form(ko, dpi)?;
        }
    }
    DPI.store(96, Ordering::Relaxed);
    test_language(false);
    Ok(())
}

#[test]
#[ignore = "read-only model fetch and an isolated Windows Codex home using the selected device"]
fn isolated_windows_client_switch() -> Result<()> {
    ensure!(std::env::var("CAVEMAN_ISOLATED_PC_TEST")? == "windows-local-only");
    let base = PathBuf::from(std::env::var_os("CAVEMAN_CLIENT_HOME").context("isolated client")?);
    ensure!(
        base.is_absolute() && base.file_name().is_some_and(|n| n == "client") && !base.exists()
    );
    let temp = base.parent().context("isolated workspace")?;
    ensure!(
        temp.file_name()
            .is_some_and(|s| s.to_string_lossy().starts_with("gui-test-"))
    );
    let codex = temp.join("codex");
    ensure!(
        !codex.exists() && std::env::var_os("CODEX_HOME").as_deref() == Some(codex.as_os_str())
    );
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("local settings")?)
        .join("Caveman/v2");
    let active = std::fs::read_to_string(local.join("active"))?;
    ensure!(
        active
            .as_bytes()
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(b))
    );
    let metadata = std::fs::read(local.join(format!("profiles/{active}.json")))?;
    let public: serde_json::Value = serde_json::from_slice(&metadata)?;
    ensure!(public["key"] == "" && public["admin_key"].is_null());
    std::fs::create_dir_all(base.join("profiles"))?;
    std::fs::write(base.join("active"), active.as_bytes())?;
    std::fs::write(base.join(format!("profiles/{active}.json")), metadata)?;
    std::fs::create_dir(&codex)?;
    let config = codex.join("config.toml");
    let original = "# isolated local test\nmodel=\"user-selected\"\n";
    std::fs::write(&config, original)?;
    let p = client::load()?;
    let count = client::sync(&p)?;
    ensure!(count > 0);
    client::apply_codex(&p)?;
    let applied = Zeroizing::new(std::fs::read_to_string(&config)?);
    ensure!(
        client::is_applied()?
            && applied.contains(&format!("http://127.0.0.1:{}/v1", p.port))
            && applied.contains("model_catalog_json")
    );
    client::restore()?;
    ensure!(!client::is_applied()? && std::fs::read_to_string(config)? == original);
    println!("WINDOWS_CLIENT isolated on/off byte-exact restore, catalog={count}");
    Ok(())
}

fn exercise_network(h: HWND, row: &crate::ssh::Pod) -> Result<()> {
    use crate::network::{Change, Endpoint, Report, State};
    let enabled = |id| unsafe { IsWindowEnabled(item(h, id)) != 0 };
    assert!(lan::after_install(Action::Install, row));
    assert!(!lan::after_install(Action::Status, row));
    assert!(visible(h, TO_NETWORK) && enabled(TO_NETWORK));
    let mut pod = row.clone();
    pod.admin_port = Some(10100);
    setup::listed(h, Ok(vec![pod.clone()]), &pod.name);
    let down = Endpoint {
        state: State::Timeout,
        blocked: true,
        managed: false,
        healthy: true,
    };
    let up = Endpoint {
        state: State::Online,
        blocked: false,
        managed: true,
        healthy: true,
    };
    let mut result = Report {
        source: "192.168.1.10".parse()?,
        pod: pod.clone(),
        gateway: down,
        admin: Some(down),
        change: Change::Check,
        can_revoke: false,
        changed: 0,
        policy: "ready".into(),
        outbound: crate::network::Outbound::default(),
        certificate: vec![],
        same_source: true,
    };
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, NET_ALLOW) && visible(h, NET_CHECK_ADMIN));
    assert!(
        text(h, NET_PATH).contains("192.168.1.10") && text(h, NET_PATH).contains("192.168.1.20")
    );
    assert!(text(h, NET_ADMIN).contains("10100") && text(h, NET_SERVICE).contains("18788"));
    assert!(checked(h, NET_CHECK_SERVICE) && !checked(h, NET_CHECK_ADMIN));
    assert!(visible(h, NET_EGRESS) && enabled(NET_EGRESS) && !enabled(NET_LIVE));
    assert!(action(h, NET_LIVE).is_err());
    action(h, NET_EGRESS)?;
    assert!(!enabled(OUT_ALLOW) && !enabled(OUT_REVOKE));
    assert!(action(h, OUT_ALLOW).is_err() && action(h, OUT_REVOKE).is_err());
    action(h, OUT_BACK)?;
    assert!(enabled(NET_ALLOW) && !enabled(NET_REVOKE) && !enabled(NET_ISSUE));
    check(h, NET_CHECK_SERVICE, false);
    action(h, NET_CHECK_SERVICE)?;
    assert!(!enabled(NET_ALLOW) && action(h, NET_ALLOW).is_err());
    check(h, NET_CHECK_ADMIN, true);
    action(h, NET_CHECK_ADMIN)?;
    assert!(enabled(NET_ALLOW) && action(h, NET_ISSUE).is_err());
    action(h, NET_BACK)?;
    assert!(visible(h, POD) && action(h, NET_ALLOW).is_err());
    result.policy = "source".into();
    lan::finished_check(h, Ok(result.clone()));
    assert!(!enabled(NET_ALLOW) && !enabled(NET_CHECK_ADMIN));
    check(h, NET_CHECK_ADMIN, true);
    assert!(action(h, NET_ALLOW).is_err());
    result.policy = "ready".into();
    result.change = Change::AllowGateway;
    result.changed = 1;
    result.gateway = up;
    result.can_revoke = true;
    lan::finished_check(h, Ok(result.clone()));
    assert!(enabled(NET_ISSUE) && enabled(NET_REVOKE) && enabled(NET_CHECK_ADMIN));
    assert!(!checked(h, NET_CHECK_ADMIN) && !enabled(NET_ALLOW));
    assert!(text(h, NET_SERVICE).contains("200"));
    assert!(enabled(NET_LIVE));
    check_bounds(h, NETWORK_PAGE);
    result.outbound = crate::network::Outbound {
        oauth: true,
        auto: "off".into(),
        state: "dns".into(),
        policy: "ready".into(),
        can_apply: true,
        dns: vec!["192.168.1.1".parse()?],
        https: vec!["1.1.1.1".parse()?],
        ip: Some("10.88.0.10".parse()?),
        ..Default::default()
    };
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, OUT_ALLOW) && text(h, OUT_STATE).contains("DNS"));
    assert_eq!(lan::external_status(h).unwrap()["state"], "dns");
    assert!(FAILED.load(Ordering::Relaxed));
    check_bounds(h, OUTBOUND_PAGE);
    assert!(enabled(OUT_ALLOW) && !enabled(OUT_REVOKE));
    assert!(enabled(OUT_AUTO) && !enabled(OUT_AUTO_STOP));
    assert!(text(h, OUT_DNS).contains("192.168.1.1"));
    assert!(text(h, OUT_HTTPS).contains("chatgpt.com") && text(h, OUT_HTTPS).contains("1.1.1.1"));
    assert!(text(h, OUT_HTTPS).contains("auth.openai.com"));
    action(h, OUT_BACK)?;
    assert!(visible(h, NET_EGRESS) && text(h, NET_EXTERNAL).contains("DNS"));
    result.change = Change::Check;
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, OUT_ALLOW));
    result.change = Change::RevokeOutbound([0; 32]);
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, NET_EGRESS) && !visible(h, OUT_ALLOW));
    result.change = Change::Check;
    result.outbound.can_apply = false;
    result.outbound.policy = "owner".into();
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, NET_EGRESS) && FAILED.load(Ordering::Relaxed));
    result.outbound.policy = "ready".into();
    result.change = Change::AllowOutbound([0; 32]);
    result.outbound.state = "tls".into();
    result.outbound.status = Some(200);
    result.outbound.can_apply = false;
    result.outbound.owned = 3;
    result.outbound.auto = "on".into();
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, NET_EGRESS) && !FAILED.load(Ordering::Relaxed));
    result.change = Change::Check;
    result.outbound.can_apply = true;
    result.outbound.stale = true;
    lan::finished_check(h, Ok(result.clone()));
    assert!(visible(h, NET_EGRESS) && !visible(h, OUT_AUTO));
    action(h, NET_EGRESS)?;
    assert!(visible(h, OUT_AUTO) && enabled(OUT_AUTO) && !enabled(OUT_ALLOW));
    assert!(enabled(OUT_AUTO_STOP));
    action(h, OUT_BACK)?;
    result.outbound.can_apply = false;
    result.outbound.stale = false;
    lan::finished_check(h, Ok(result.clone()));
    action(h, NET_EGRESS)?;
    assert!(!enabled(OUT_ALLOW) && enabled(OUT_REVOKE));
    assert!(!enabled(OUT_AUTO) && enabled(OUT_AUTO_STOP));
    action(h, OUT_BACK)?;
    assert!(text(h, NET_EXTERNAL).contains("200"));
    result.admin = Some(up);
    result.change = Change::AllowBoth;
    lan::finished_check(h, Ok(result.clone()));
    assert!(text(h, NET_ADMIN).contains("401"));
    assert!(!enabled(NET_ALLOW) && !enabled(NET_CHECK_ADMIN));
    action(h, NET_ISSUE)?;
    assert!(visible(h, ISSUE_DEVICE));
    action(h, BACK_ISSUE)?;
    setup::listed(h, Ok(vec![row.clone()]), &row.name);
    lan::finished_check(h, Ok(result.clone()));
    assert!(FAILED.load(Ordering::Relaxed) && !enabled(NET_ALLOW) && !enabled(NET_ISSUE));
    assert!(!enabled(NET_REVOKE));
    result.pod = row.clone();
    result.admin = None;
    result.can_revoke = false;
    result.change = Change::Check;
    result.changed = 0;
    lan::finished_check(h, Ok(result));
    assert!(!enabled(NET_CHECK_ADMIN) && enabled(NET_ISSUE));
    assert!(text(h, NET_ADMIN).contains(t("사용 안 함", "Disabled")));
    action(h, NET_BACK)?;
    assert!(visible(h, POD) && setup::current(h).as_ref() == Some(row));
    Ok(())
}

// A hosted runner's desktop can be smaller than the 200% DPI test
// surface. Let the hidden fixture grow beyond that desktop without
// changing real window sizes or skipping the high-DPI layout checks.
unsafe extern "system" fn form_test_proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_GETMINMAXINFO && l != 0 {
        let limits = unsafe { &mut *(l as *mut MINMAXINFO) };
        limits.ptMaxTrackSize.x = limits.ptMaxTrackSize.x.max(scale(layout::WIDTH) + 256);
        limits.ptMaxTrackSize.y = limits.ptMaxTrackSize.y.max(scale(layout::HEIGHT) + 256);
        return 0;
    }
    unsafe { proc(h, message, w, l) }
}

#[test]
#[ignore = "Native offline UI test. No login, network, user settings or WSL."]
fn native_control_room() -> Result<()> {
    ensure!(std::env::var("CAVEMAN_UI_CHECK").as_deref() == Ok("empty-local-profile"));
    let isolated = PathBuf::from(
        std::env::var_os("CAVEMAN_CLIENT_HOME").context("isolated profile required")?,
    );
    ensure!(isolated.is_absolute() && !isolated.join("active").exists());
    let _guard = FORM_TEST.lock().unwrap();
    for dpi in [96, 120, 144, 192] {
        exercise_native_window(dpi)?;
    }
    Ok(())
}
fn exercise_native_window(dpi: i32) -> Result<()> {
    test_language(true);
    DPI.store(dpi, Ordering::Relaxed);
    desktop::replace(desktop::View::read());
    PAGE.store(LOCAL, Ordering::Relaxed);
    let h = window(
        &format!("CaveCodex.UI.NativeTest.{}.{dpi}", std::process::id()),
        "Control Room test",
        Some(form_test_proc),
        Some((scale(layout::WIDTH), scale(layout::HEIGHT))),
    )?;
    assert!(!h.is_null());
    let mut form = Form {
        h,
        normal: font(16, 400),
        heading: font(16, 650),
        title: font(26, 700),
        page: 0,
    };
    form.build();
    setup::address_changed(h);
    check(h, CODEX_ONLY, true);
    show_page(h, LOCAL);
    surface::start(h)?;
    let result = surface::tests::integration(h);
    surface::shutdown();
    unsafe {
        DestroyWindow(h);
        DeleteObject(form.normal);
        DeleteObject(form.heading);
        DeleteObject(form.title);
    }
    result
}

fn exercise_form(ko: bool, dpi: i32) -> Result<()> {
    let h = window(
        &format!(
            "Caveman.ControlRoom.Tests.{}.{ko}.{dpi}",
            std::process::id()
        ),
        "Form test",
        Some(form_test_proc),
        Some((scale(layout::WIDTH), scale(layout::HEIGHT))),
    )?;
    assert!(!h.is_null());
    let mut frame = RECT::default();
    assert_ne!(unsafe { GetClientRect(h, &mut frame) }, 0);
    assert_eq!(
        (frame.right, frame.bottom),
        (scale(layout::WIDTH), scale(layout::HEIGHT)),
        "unexpected hidden test surface at {dpi} DPI"
    );
    let mut form = Form {
        h,
        normal: font(16, 400),
        heading: font(16, 650),
        title: font(26, 700),
        page: 0,
    };
    form.build();
    // Exercise actual edit-control limits, not just the validation paths.
    let sample = "한".repeat(4096);
    for id in [PASSWORD, ISSUE_PASS] {
        use windows_sys::Win32::UI::Controls::{EM_GETLIMITTEXT, EM_REPLACESEL};
        let edit = item(h, id);
        unsafe {
            assert!(SendMessageW(edit, EM_GETLIMITTEXT, 0, 0) > 65536);
            SendMessageW(edit, EM_REPLACESEL, 0, wide(&sample).as_ptr() as isize);
        }
        assert!(text(h, id) == sample);
        set(h, id, "");
    }
    for page in [
        CONNECT,
        DASH,
        PERSONAL,
        MODEL_EDITOR,
        POD_HUB,
        SHARED_PAGE,
        SAVED,
        APPS,
        REMOTE,
        PREPARE,
        PODS,
        NETWORK_PAGE,
        OUTBOUND_PAGE,
        DELETE_PAGE,
        NEW_POD,
        ACCESS,
        MAINTENANCE,
        ISSUE_PAGE,
        TRANSFER,
        CLIENTS,
    ] {
        check_bounds(h, page);
    }
    // Exercise the actual Win32 controls without opening SSH, credentials,
    // a browser or a system account. All displayed values are synthetic.
    show_page(h, SHARED_PAGE);
    assert_ne!(
        unsafe { GetWindowLongW(item(h, SHARED_KEY), GWL_STYLE) } & ES_PASSWORD,
        0
    );
    set(h, SHARED_URL, "https://one.example.test/v1");
    set(h, SHARED_KEY, "fixture-value");
    set(h, SHARED_URL, "https://two.example.test/v1");
    assert!(
        text(h, SHARED_KEY).is_empty(),
        "Credential retained after changing destination"
    );
    set(h, SHARED_KEY, "fixture-value");
    show_page(h, MODEL_EDITOR);
    assert!(
        text(h, SHARED_KEY).is_empty(),
        "Credential retained on another page"
    );
    assert_eq!(unsafe { IsWindowEnabled(item(h, MODEL_SAVE)) }, 0);
    let mut data = serde_json::json!({
        "models":[{"slug":"caveman-local/lab-code","context":64000,"reasoning":"low"}],
        "devices":[{"current":true,"device":"testpc","state":"applied"},
            {"current":false,"device":"pcw01","state":"pending"}],
        "preference":{"revision":12,"model":"caveman-local/lab-code","automatic":false}
    });
    models::render(h, Some(models::fixture_group(data.clone())));
    assert!(text(h, MODEL_DETAILS).contains("64000") && text(h, MODEL_DETAILS).contains("low"));
    assert!(text(h, MODEL_STATES).contains("testpc") && text(h, MODEL_STATES).contains("WSL"));
    assert!(!checked(h, MODEL_AUTO));
    assert_ne!(unsafe { IsWindowEnabled(item(h, MODEL_SAVE)) }, 0);
    data["models"] = serde_json::json!([]);
    models::render(h, Some(models::fixture_group(data)));
    assert_eq!(
        unsafe { IsWindowEnabled(item(h, MODEL_SAVE)) },
        0,
        "Do not reset a missing choice silently"
    );
    show_page(h, CONNECT);
    assert!(visible(h, TO_SETUP) && !visible(h, SSH_CONNECT));
    action(h, TO_SETUP)?;
    assert!(visible(h, SSH_CONNECT) && !visible(h, PREP_INSTALL));
    let change_host = |host: &str| {
        set(h, DEST, host);
        unsafe {
            SendMessageW(
                h,
                WM_COMMAND,
                DEST as usize | ((CBN_EDITCHANGE as usize) << 16),
                item(h, DEST) as isize,
            );
        }
        assert_eq!(text(h, DEST), host);
    };
    unsafe {
        SendMessageW(
            item(h, DEST),
            CB_ADDSTRING,
            0,
            wide("192.168.1.20").as_ptr() as isize,
        );
        SendMessageW(item(h, DEST), CB_SETCURSEL, 0, 0);
        SendMessageW(
            h,
            WM_COMMAND,
            DEST as usize | ((CBN_SELCHANGE as usize) << 16),
            item(h, DEST) as isize,
        );
    }
    assert_eq!(text(h, DEST), "192.168.1.20");
    assert!(setup::selected(h).is_err());
    action(h, PODS)?;
    assert!(visible(h, SSH_CONNECT) && !visible(h, PREP_INSTALL));
    let inspected = |ready, pods| {
        setup::inspected(
            h,
            setup::Target {
                host: "192.168.1.20".into(),
                owner: String::new(),
            },
            crate::bootstrap::Readiness {
                supported: true,
                ready,
                legacy_issuer: false,
                legacy_control: false,
                home: "/root".into(),
                owner: "root".into(),
                summary: "Test".into(),
                lan: None,
                pods,
            },
        )
    };
    inspected(false, None);
    assert_eq!(
        text(h, PREP_INSTALL),
        t("설치 도구 설치", "Install management tools")
    );
    assert!(setup::selected(h).is_err());
    action(h, ISSUE_PAGE)?;
    assert!(visible(h, PREP_INSTALL) && !visible(h, ISSUE));
    inspected(true, None);
    assert_eq!(text(h, PREP_INSTALL), t("목록 다시 확인", "Retry list"));
    assert!(FAILED.load(Ordering::Relaxed));
    assert_eq!(setup::count(), None);
    action(h, PODS)?;
    assert!(visible(h, PREP_INSTALL) && !visible(h, POD_NAME));
    assert_eq!(setup::selected(h)?.owner, "root");
    inspected(true, Some(vec![]));
    assert_eq!(setup::count(), Some(0));
    assert!(visible(h, POD_NAME) && visible(h, 212) && visible(h, REFRESH_NEW));
    assert!(!visible(h, POD) && !visible(h, TO_ISSUE));
    assert_eq!(
        text(h, HEADER),
        t("첫 서버 만들기", "Create your first server")
    );
    assert!(text(h, DESCRIPTION).contains('0'));
    assert_eq!(text(h, BIND), "192.168.1.20");
    assert!(!checked(h, FORWARD));
    check_bounds(h, NEW_POD);
    action(h, BACK_NEW)?;
    assert!(visible(h, SSH_CONNECT));
    action(h, RESUME_SETUP)?;
    assert!(visible(h, POD_NAME));
    set(h, POD_NAME, "lab");
    assert!(checked(h, PORT_FALLBACK));
    assert!(setup::port_args(h)?.is_empty());
    action(h, AUTO_ADMIN)?;
    assert_eq!(setup::port_args(h)?, " --admin-port auto");
    set(h, GATEWAY_PORT, "8080");
    set(h, ADMIN_PORT, "8443");
    assert_eq!(
        setup::port_args(h)?,
        " --port 8080 --admin-port 8443 --allow-port-fallback"
    );
    let proposed = setup::install_confirmation(h, &setup::selected(h)?, "lab");
    assert!(
        proposed.contains(":8080")
            && proposed.contains(":8443")
            && proposed.contains(t("다른 빈 포트", "free ports"))
    );
    check(h, PORT_FALLBACK, false);
    assert_eq!(setup::port_args(h)?, " --port 8080 --admin-port 8443");
    for bad in [
        "--help",
        "0",
        "65536",
        "8080 --auth forward",
        "8080;id",
        "1234.5",
    ] {
        set(h, GATEWAY_PORT, bad);
        assert!(setup::port_args(h).is_err());
        set(h, GATEWAY_PORT, "");
        set(h, ADMIN_PORT, bad);
        assert!(setup::port_args(h).is_err());
        set(h, ADMIN_PORT, "");
    }
    check(h, PORT_FALLBACK, true);
    let confirm = setup::install_confirmation(h, &setup::selected(h)?, "lab");
    for expected in [
        "lab",
        "root",
        "/etc/containers/systemd",
        "192.168.1.20",
        t("사용 안 함", "Disabled"),
    ] {
        assert!(confirm.contains(expected));
    }
    set(h, ADMIN_PORT, "18801");
    assert!(
        setup::install_confirmation(h, &setup::selected(h)?, "lab")
            .contains("https://192.168.1.20:18801")
    );
    set(h, ADMIN_PORT, "");
    let row = crate::ssh::Pod {
        name: "lab".into(),
        fingerprint: Some("a".repeat(64)),
        inactive: None,
        active: true,
        ip: "192.168.1.20".parse()?,
        port: 18788,
        admin_port: None,
        forward: true,
    };
    setup::pod_result(h, row.clone(), Action::Install);
    assert!(visible(h, POD) && !visible(h, POD_NAME));
    assert_eq!(setup::name(h), "lab");
    assert_eq!(setup::count(), Some(1));
    assert!(text(h, POD_CAPTION).contains('1'));
    assert!(text(h, OUTPUT).contains(&row.endpoint()));
    assert!(text(h, POD_NAME).is_empty());
    assert_eq!(unsafe { IsWindowEnabled(item(h, 213)) }, 0);
    assert_ne!(unsafe { IsWindowEnabled(item(h, 214)) }, 0);
    assert_ne!(unsafe { IsWindowEnabled(item(h, TO_ISSUE)) }, 0);
    exercise_network(h, &row)?;
    let mut other = crate::ssh::Pod {
        name: "other".into(),
        port: 18789,
        active: false,
        ..row.clone()
    };
    setup::listed(h, Ok(vec![row.clone(), other.clone()]), "lab");
    assert_eq!(setup::name(h), "lab");
    unsafe {
        let list = item(h, POD);
        assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 2);
        assert_eq!(SendMessageW(list, LB_SETCURSEL, 1, 0), 1);
        SendMessageW(
            h,
            WM_COMMAND,
            POD as usize | ((LBN_SELCHANGE as usize) << 16),
            list as isize,
        );
    }
    assert_eq!(setup::name(h), "other");
    assert_eq!(unsafe { IsWindowEnabled(item(h, TO_NETWORK)) }, 0);
    assert!(action(h, TO_NETWORK).is_err());
    assert!(!BUSY.load(Ordering::Relaxed));
    if dpi == 96 {
        check_inventory_render(h);
    }
    assert_ne!(unsafe { IsWindowEnabled(item(h, 213)) }, 0);
    assert_eq!(unsafe { IsWindowEnabled(item(h, 214)) }, 0);
    assert!(visible(h, TO_DELETE));
    action(h, TO_DELETE)?;
    assert!(visible(h, DELETE_NAME) && visible(h, DELETE_CONFIRM));
    assert!(visible(h, DELETE_IMAGE) && checked(h, DELETE_IMAGE));
    check(h, DELETE_IMAGE, false);
    assert!(!checked(h, DELETE_IMAGE));
    assert!(text(h, DESCRIPTION).contains("root"));
    assert!(text(h, DESCRIPTION).contains("192.168.1.20"));
    assert!(text(h, DELETE_DETAILS).contains(&other.endpoint()));
    assert!(text(h, DELETE_LABEL).contains("other"));
    assert!(text(h, DELETE_STORAGE).contains("caveman/deleted/"));
    for invalid in ["", "lab", "OTHER", "other ", "other;echo"] {
        set(h, DELETE_NAME, invalid);
        assert_eq!(unsafe { IsWindowEnabled(item(h, DELETE_CONFIRM)) }, 0);
        assert!(action(h, DELETE_CONFIRM).is_err());
        assert!(!BUSY.load(Ordering::Relaxed));
    }
    set(h, DELETE_NAME, "other");
    assert_ne!(unsafe { IsWindowEnabled(item(h, DELETE_CONFIRM)) }, 0);
    action(h, DELETE_CANCEL)?;
    assert!(visible(h, POD) && text(h, DELETE_NAME).is_empty());
    assert_eq!(setup::name(h), "other");
    assert!(action(h, DELETE_CONFIRM).is_err());
    action(h, TO_DELETE)?;
    assert_eq!(unsafe { IsWindowEnabled(item(h, DELETE_CONFIRM)) }, 0);
    assert!(checked(h, DELETE_IMAGE));
    setup::deletion_rechecked(h, vec![row.clone()], "No receipt");
    assert_eq!(setup::count(), Some(1));
    assert_eq!(unsafe { SendMessageW(item(h, POD), LB_GETCOUNT, 0, 0) }, 1);
    assert!(setup::current(h).is_none());
    setup::deleted(h, Err(anyhow::anyhow!("Lost connection")));
    assert!(FAILED.load(Ordering::Relaxed));
    assert!(visible(h, PREP_INSTALL) && setup::count().is_none());
    assert!(setup::current(h).is_none() && action(h, TO_DELETE).is_err());
    setup::listed(h, Ok(vec![row.clone(), other.clone()]), "other");
    action(h, TO_DELETE)?;
    setup::deleted(
        h,
        Ok(crate::ssh::Deleted {
            name: "other".into(),
            archive: "other-123-f8a2v9Pcz8".into(),
            image_note: "shared image retained",
            pods: Some(vec![row.clone()]),
        }),
    );
    assert!(visible(h, POD) && setup::current(h).is_none());
    assert_eq!(setup::count(), Some(1));
    assert_eq!(unsafe { IsWindowEnabled(item(h, TO_DELETE)) }, 0);
    assert!(text(h, OUTPUT).contains("other-123-f8a2v9Pcz8"));
    assert!(text(h, OUTPUT).contains("shared image retained"));
    assert!(action(h, TO_DELETE).is_err());
    setup::listed(h, Ok(vec![row.clone()]), "lab");
    action(h, TO_DELETE)?;
    setup::deleted(
        h,
        Ok(crate::ssh::Deleted {
            name: "lab".into(),
            archive: "lab-123-abcdefghij".into(),
            image_note: "image removed",
            pods: Some(vec![]),
        }),
    );
    assert_eq!(setup::count(), Some(0));
    assert_eq!(unsafe { SendMessageW(item(h, POD), LB_GETCOUNT, 0, 0) }, 0);
    assert!(text(h, OUTPUT).contains("image removed"));
    assert!(visible(h, POD) && !visible(h, POD_NAME));
    assert_eq!(unsafe { IsWindowEnabled(item(h, TO_DELETE)) }, 0);
    assert_ne!(unsafe { IsWindowEnabled(item(h, TO_NEW)) }, 0);
    setup::listed(h, Ok(vec![row.clone(), other.clone()]), "other");
    other.active = true;
    setup::pod_result(h, other.clone(), Action::Start);
    assert_eq!(setup::count(), Some(2));
    assert_eq!(setup::current(h), Some(other));
    setup::listed(h, Err(anyhow::anyhow!("Unavailable")), "other");
    assert!(FAILED.load(Ordering::Relaxed));
    assert!(visible(h, PREP_INSTALL) && !visible(h, POD_NAME));
    assert_eq!(setup::count(), None);
    assert!(setup::name(h).is_empty());
    setup::listed(
        h,
        Ok((0..5)
            .map(|i| crate::ssh::Pod {
                name: format!("lab{i}"),
                port: row.port + i,
                ..row.clone()
            })
            .collect()),
        "lab4",
    );
    assert_eq!(setup::count(), Some(5));
    assert_eq!(unsafe { IsWindowEnabled(item(h, TO_NEW)) }, 0);
    action(h, TO_NEW)?;
    assert!(visible(h, POD) && !visible(h, POD_NAME));
    assert_eq!(setup::name(h), "lab4");
    unsafe {
        let list = item(h, POD);
        let mut frame = RECT::default();
        let mut last = RECT::default();
        assert_ne!(GetClientRect(list, &mut frame), 0);
        assert_eq!(SendMessageW(list, LB_GETCOUNT, 0, 0), 5);
        assert_eq!(
            SendMessageW(list, LB_GETITEMHEIGHT, 0, 0),
            scale(27) as isize
        );
        assert_ne!(
            SendMessageW(list, LB_GETITEMRECT, 4, (&mut last as *mut RECT) as isize),
            -1
        );
        assert!(last.bottom <= frame.bottom);
        assert_eq!(SendMessageW(list, LB_GETTOPINDEX, 0, 0), 0);
    }
    action(h, TO_ISSUE)?;
    assert!(visible(h, ISSUE_DEVICE));
    set(h, ISSUE_DEVICE, "testpc");
    assert_eq!(text(h, ISSUE_PATH), "/root/testpc.caveconn");
    assert!(!checked(h, ISSUE_ADMIN));
    assert!(!visible(h, UPDATE_ISSUER));
    assert_eq!(unsafe { IsWindowEnabled(item(h, ISSUE_ADMIN)) }, 0);
    assert!(text(h, ISSUE_HINT).contains(t("웹 포트", "web port")));
    assert!(text(h, OUTPUT).contains(t("인증 전달", "forwarding")));
    check(h, ISSUE_ADMIN, true);
    assert!(action(h, ISSUE).is_err());
    check(h, ISSUE_ADMIN, false);
    action(h, REMOTE)?;
    change_host("other");
    assert!(setup::selected(h).is_err());
    assert_eq!(unsafe { IsWindowEnabled(item(h, RESUME_SETUP)) }, 0);
    assert!(
        setup::name(h).is_empty() && text(h, BIND).is_empty() && text(h, ISSUE_PATH).is_empty()
    );
    setup::inspected(
        h,
        setup::Target {
            host: "other".into(),
            owner: String::new(),
        },
        crate::bootstrap::Readiness {
            supported: true,
            ready: true,
            legacy_issuer: true,
            legacy_control: false,
            home: "/srv/ordinary".into(),
            owner: "ordinary".into(),
            summary: String::new(),
            lan: Some("192.168.1.25".parse()?),
            pods: Some(vec![crate::ssh::Pod {
                name: "userpod".into(),
                ip: "192.168.1.25".parse()?,
                admin_port: Some(18801),
                forward: false,
                ..row
            }]),
        },
    );
    assert!(visible(h, POD) && !visible(h, SSH_CONNECT));
    assert_eq!(setup::selected(h)?.owner, "ordinary");
    assert_eq!(setup::name(h), "userpod");
    assert_ne!(unsafe { IsWindowEnabled(item(h, TO_NEW)) }, 0);
    action(h, TO_NEW)?;
    assert_eq!(text(h, BIND), "192.168.1.25");
    action(h, BACK_NEW)?;
    assert!(visible(h, POD));
    action(h, TO_ISSUE)?;
    assert_ne!(unsafe { IsWindowEnabled(item(h, ISSUE_ADMIN)) }, 0);
    assert!(visible(h, UPDATE_ISSUER));
    check_bounds(h, ISSUE_PAGE);
    set(h, ISSUE_DEVICE, "newpc");
    assert_eq!(text(h, ISSUE_PATH), "/srv/ordinary/newpc.caveconn");
    setup::issuer_updated(
        h,
        setup::selected(h)?,
        crate::bootstrap::Readiness {
            supported: true,
            ready: true,
            legacy_issuer: false,
            legacy_control: false,
            home: "/srv/ordinary".into(),
            owner: "ordinary".into(),
            summary: String::new(),
            lan: Some("192.168.1.25".parse()?),
            pods: Some(vec![setup::current(h).unwrap()]),
        },
    );
    assert!(visible(h, ISSUE_DEVICE) && !visible(h, UPDATE_ISSUER));
    assert_eq!(text(h, ISSUE_DEVICE), "newpc");
    assert_eq!(text(h, ISSUE_PATH), "/srv/ordinary/newpc.caveconn");
    action(h, EDIT_TARGET)?;
    assert!(visible(h, SSH_CONNECT));
    assert!(!BUSY.load(Ordering::Relaxed));
    unsafe {
        DestroyWindow(h);
        for handle in [form.normal, form.heading, form.title] {
            DeleteObject(handle);
        }
    }
    Ok(())
}

// Exercise the actual login result in a private hidden test window. Never
// retrieve a local profile, issue a device, install a Pod or launch a bridge.
#[test]
#[ignore = "requires a previously registered, prepared SSH target"]
fn live_confirmed_ui() -> Result<()> {
    let _guard = FORM_TEST.lock().unwrap();
    let host = std::env::var("CAVEMAN_TEST_SSH")?;
    let owner = std::env::var("CAVEMAN_TEST_OWNER")?;
    let report = crate::bootstrap::inspect(&host, &owner)?;
    ensure!(
        report.ready && report.owner == owner,
        "Unexpected SSH login or missing tools"
    );
    let expected = report.pods.clone().context("Inventory unavailable")?;
    let ip = report.lan;
    test_language(true);
    let h = window(
        &format!("Caveman.ControlRoom.LiveCheck.{}", std::process::id()),
        "Read-only SSH test",
        Some(proc),
        Some((layout::WIDTH, layout::HEIGHT)),
    )?;
    ensure!(!h.is_null());
    let mut form = Form {
        h,
        normal: font(16, 400),
        heading: font(16, 650),
        title: font(26, 700),
        page: 0,
    };
    form.build();
    set(h, DEST, &host);
    setup::address_changed(h);
    setup::inspected(
        h,
        setup::Target {
            host: host.clone(),
            owner: String::new(),
        },
        report,
    );
    ensure!(setup::selected(h)?.owner == owner && text(h, DESCRIPTION).contains(&owner));
    ensure!(setup::count() == Some(expected.len()));
    if expected.is_empty() {
        ensure!(visible(h, POD_NAME) && visible(h, 212) && visible(h, REFRESH_NEW));
        ensure!(!visible(h, POD) && text(h, HEADER) == "첫 서버 만들기");
        ensure!(text(h, DESCRIPTION).contains("서버 0개"));
        if let Some(ip) = ip {
            ensure!(text(h, BIND) == ip.to_string());
            if let Ok(expected_ip) = std::env::var("CAVEMAN_TEST_LAN") {
                ensure!(ip.to_string() == expected_ip, "Unexpected LAN address");
            }
        } else {
            ensure!(
                std::env::var_os("CAVEMAN_TEST_LAN").is_none(),
                "Expected LAN address"
            );
        }
        ensure!(text(h, ADMIN_PORT).is_empty() && text(h, INSTALL_IMAGE).is_empty());
        ensure!(!checked(h, FORWARD));
    } else {
        ensure!(visible(h, POD) && !visible(h, POD_NAME));
        ensure!(setup::current(h).as_ref() == expected.first());
        let selected = setup::current(h).context("No selected Pod")?;
        action(h, TO_ISSUE)?;
        ensure!(visible(h, ISSUE_DEVICE) && visible(h, ISSUE_HINT));
        ensure!(
            (unsafe { IsWindowEnabled(item(h, ISSUE_ADMIN)) } != 0)
                == selected.admin_port.is_some()
        );
        ensure!(visible(h, UPDATE_ISSUER) == setup::legacy_issuer());
        if std::env::var_os("CAVEMAN_TEST_ISSUER_CURRENT").is_some() {
            ensure!(!setup::legacy_issuer());
            ensure!(selected.admin_port.is_none() && selected.forward);
            ensure!(text(h, ISSUE_HINT).contains("웹 포트"));
            ensure!(text(h, OUTPUT).contains("인증 전달"));
            set(h, ISSUE_DEVICE, "testpc");
            ensure!(text(h, ISSUE_PATH) == "/root/testpc.caveconn");
            println!(
                "Current issuer, regular-only device access, forwarding notice and root path verified"
            );
        }
    }
    ensure!(!BUSY.load(Ordering::Relaxed));
    println!(
        "Checked SSH inventory in hidden Win32 window. Pods = {}, page = {}, LAN prefill = {}",
        expected.len(),
        text(h, HEADER),
        ip.is_some() && text(h, BIND) == ip.unwrap().to_string()
    );
    unsafe {
        DestroyWindow(h);
        for handle in [form.normal, form.heading, form.title] {
            DeleteObject(handle);
        }
    }
    test_language(false);
    Ok(())
}
