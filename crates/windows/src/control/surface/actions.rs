use super::*;
pub(super) fn permitted(page: i32, cmd: i32) -> bool {
    match cmd {
        LANG | RELEASES | LOCAL | SAVED | CLIENTS | APPS | TO_MODELS | POD_HUB | REMOTE | PODS
        | ADD_PROFILE | WEB_OPEN => true,
        _ => match page {
            CONNECT => matches!(cmd, PICK | IMPORT | TO_SETUP | RESUME_SETUP | WINDOWS_LOGIN),
            DASH => matches!(
                cmd,
                APPLY_CODEX
                    | WINDOWS_LOGIN
                    | RESTORE
                    | COMPRESS
                    | LIVE_ACTIVE
                    | SYNC
                    | RECONNECT
                    | PRIMARY
                    | STARTUP
            ),
            CLIENTS => matches!(
                cmd,
                SCAN | PC_PROBE
                    | PC_LOGIN
                    | PC_JOIN
                    | PC_STATUS
                    | PC_SYNC
                    | PC_FORCE
                    | PC_UPDATE
                    | PC_INSTALL
                    | PC_APPLY
                    | PC_RESTORE
                    | PC_COMPRESS
                    | PC_DIRECT
                    | ISSUE_PAGE
            ),
            PERSONAL | MODEL_EDITOR => matches!(
                cmd,
                LOAD_MODELS
                    | MODEL_PUSH
                    | MODEL_SAVE
                    | DASHBOARD_SYNC
                    | MODEL_FORCE
                    | SHARED_OPEN
                    | APPLY_CODEX
            ),
            SAVED => matches!(cmd, ACTIVATE | REMOVE | ISSUE_PAGE),
            APPS => matches!(
                cmd,
                APPLY
                    | RESTORE
                    | RECONNECT
                    | WINDOWS_UPDATE
                    | WINDOWS_LOGIN
                    | WINDOWS_CLI
                    | RESTART
                    | STARTUP
                    | DASHBOARD_SYNC
                    | MODEL_FORCE
            ),
            REMOTE => matches!(cmd, SSH_CONNECT | RESUME_SETUP),
            PREPARE => matches!(cmd, PREP_INSTALL | RECHECK | EDIT_TARGET | QUICK_FIRST),
            PODS => matches!(
                cmd,
                211 | 213
                    ..=215
                        | TO_NEW
                        | TO_ACCESS
                        | TO_ISSUE
                        | TO_NETWORK
                        | QUICK_EXISTING
                        | REFRESH_PODS
                        | TO_DELETE
                        | CHANGE_SERVER
            ),
            NEW_POD => matches!(cmd, BACK_NEW | REFRESH_NEW | 212 | QUICK_NEW),
            NETWORK_PAGE => matches!(
                cmd,
                NET_BACK
                    | NET_RETRY
                    | NET_ISSUE
                    | NET_LIVE
                    | NET_REVOKE
                    | NET_ALLOW
                    | NET_EGRESS
                    | QUICK_CONNECT
            ),
            OUTBOUND_PAGE => matches!(
                cmd,
                OUT_BACK
                    | OUT_RETRY
                    | OUT_ALLOW
                    | OUT_REVOKE
                    | OUT_AUTO
                    | OUT_AUTO_STOP
                    | PROXY_SAVE
                    | PROXY_UNDO
                    | CA_PICK
                    | CA_CLEAR
                    | CA_APPLY
                    | CA_ONLY
                    | CA_REMOVE
            ),
            ISSUE_PAGE => matches!(cmd, ISSUE | UPDATE_ISSUER | BACK_ISSUE),
            TRANSFER => matches!(cmd, DOWNLOAD | ISSUE_MORE),
            ACCESS => matches!(cmd, 220..=223 | BACK_ACCESS),
            DELETE_PAGE => matches!(cmd, DELETE_CONFIRM | DELETE_CANCEL),
            MAINTENANCE => matches!(cmd, 216..=219 | BACK_MAINT | RESTORE_SNAPSHOT),
            POD_HUB => matches!(
                cmd,
                SHOW_COMPONENTS
                    | HUB_CHECK
                    | HUB_LOGIN
                    | HUB_MAIN_LOGIN
                    | HUB_DEVICE
                    | HUB_POOL
                    | HUB_LOGOUT
                    | HUB_UPDATE
                    | HUB_SHARED
                    | HUB_TEST
                    | HUB_UPGRADE
                    | HUB_BACK
                    | TO_NETWORK
                    | TO_ACCESS
            ),
            SHARED_PAGE => matches!(cmd, SHARED_TEST | SHARED_ADD | SHARED_BACK),
            _ => false,
        },
    }
}

pub(in crate::control) fn edited(h: HWND) {
    if active() && !busy() && !PROCESSING.get() && !LAYOUT.get() {
        unsafe {
            PostMessageW(h, RENDER, 0, 0);
        }
    }
}
pub(in crate::control) fn clicked(h: HWND, id: i32, source: HWND) {
    if LAYOUT.get() || PROCESSING.get() || id < BASE || source.is_null() {
        return;
    }
    let i = (id - BASE) as usize;
    let scene = current();
    if let Some(b) = scene.buttons.get(i)
        && b.enabled
        && b.tap != Tap::None
        && POOL.with_borrow(|v| v.get(i) == Some(&source))
        && unsafe {
            (GetWindowLongW(source, GWL_STYLE) as u32 & WS_VISIBLE) != 0
                && IsWindowEnabled(source) != 0
        }
    {
        enqueue(h, b.tap.clone());
    }
}
pub(super) fn enqueue(h: HWND, tap: Tap) {
    if busy() {
        if tap == Tap::Cancel {
            oauth::cancel(h as usize);
        }
        return;
    }
    if PROCESSING.get() || LAYOUT.get() {
        return;
    }
    PENDING.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Some(tap);
            if unsafe { PostMessageW(h, EVENT, 0, 0) } == 0 {
                slot.take();
            }
        }
    })
}
pub(in crate::control) fn back(h: HWND) {
    enqueue(h, Tap::Back)
}
fn update(f: impl FnOnce(&mut State)) {
    UI.with_borrow_mut(f)
}
fn screen() -> Screen {
    UI.with_borrow(|s| s.screen)
}
fn enter(h: HWND, dest: Screen) {
    let previous = screen();
    if previous != dest && matches!(dest, Screen::Settings | Screen::Server | Screen::Menu) {
        for id in [SHARED_KEY, CALLBACK, ISSUE_PASS] {
            set(h, id, "");
        }
    }
    if previous == Screen::Models
        && dest != Screen::Models
        && let Some(group) = models::display_group()
    {
        let saved = &group["preference"]["model"];
        let index = if saved.is_null() {
            0
        } else {
            group["models"]
                .as_array()
                .and_then(|rows| rows.iter().position(|row| row["slug"] == *saved))
                .map_or(usize::MAX, |i| i + 1)
        };
        unsafe {
            SendMessageW(item(h, CHOOSE_MODEL), CB_SETCURSEL, index, 0);
        }
        models::selection(h);
    }
    if previous == Screen::File && dest != Screen::File {
        set(h, PASSWORD, "");
    }
    if dest == Screen::Probe {
        let id = if page() == CLIENTS {
            PC_MODEL
        } else {
            LIVE_MODEL
        };
        if text(h, id).is_empty()
            && let Some(model) = desktop::current()
                .profile()
                .and_then(|p| p["model"].as_str())
        {
            set(h, id, model)
        }
    }
    if dest == Screen::Details {
        update(|s| s.details_from = previous);
    }
    update(|s| {
        s.enter(dest);
        s.result = false;
    });
}
fn route_back(h: HWND) -> Result<()> {
    use Screen::*;
    let from = screen();
    if from == Details {
        let old = UI.with_borrow(|s| s.details_from);
        update(|s| s.screen = old);
        return Ok(());
    }
    let native = page();
    match from {
        Settings | Menu | Server | Versions | Login | PodTest | Models | Sync(_) | Probe => enter(
            h,
            if native == CLIENTS && UI.with_borrow(|s| s.pc.is_empty()) {
                Add
            } else {
                Main
            },
        ),
        DeviceLogin => enter(h, Login),
        Wsl | Ssh | Recover => enter(h, Add),
        File if desktop::current().account.is_none() => enter(h, Main),
        File => run(h, SAVED, Main)?,
        Tools if native == CLIENTS => enter(h, Main),
        Main if native == CONNECT && desktop::current().account.is_none() => {}
        Main if native == DASH => {}
        Main if native == PREPARE => run(h, EDIT_TARGET, Main)?,
        Main if native == NEW_POD => run(h, BACK_NEW, Main)?,
        Main if native == SHARED_PAGE => run(h, SHARED_BACK, Main)?,
        Main if native == DELETE_PAGE => run(h, DELETE_CANCEL, Main)?,
        Main if native == NETWORK_PAGE => run(h, NET_BACK, Main)?,
        Main if native == OUTBOUND_PAGE => run(h, OUT_BACK, Main)?,
        Main if matches!(
            native,
            POD_HUB | ACCESS | MAINTENANCE | TRANSFER | ISSUE_PAGE
        ) =>
        {
            run(h, PODS, Main)?
        }
        _ => run(h, LOCAL, Main)?,
    }
    Ok(())
}
fn load_pc(h: HWND, address: &str) {
    set(h, PC_TARGET, address);
    set(h, PC_VERSION, "");
    set(h, PC_MODEL, "");
    update(|s| {
        s.pc = address.to_owned();
    });
}
fn select_pod(h: HWND, index: usize) -> Result<()> {
    ensure!(
        page() == PODS && setup::pod_at(index).is_some(),
        "Check the Pod selection."
    );
    ensure!(
        unsafe { SendMessageW(item(h, POD), LB_SETCURSEL, index, 0) } >= 0,
        "Check the Pod selection."
    );
    setup::update_selection(h);
    update(|s| {
        s.expanded = 0;
        s.owner = false;
        s.result = false;
    });
    Ok(())
}
pub(super) fn prepare_page(h: HWND, dest: i32) {
    match dest {
        NEW_POD => {
            if text(h, POD_NAME).trim().is_empty() {
                let mut name = "opencodex".to_owned();
                for i in 2..=setup::MAX_PODS + 1 {
                    if !setup::exists(&name) {
                        break;
                    }
                    name = format!("opencodex{i}")
                }
                set(h, POD_NAME, &name);
            }
            let manual_address = text(h, BIND).trim().is_empty();
            update(|s| {
                s.web = true;
                s.manual_address = manual_address;
            });
            if text(h, ADMIN_PORT).is_empty() {
                set(h, ADMIN_PORT, "auto");
            }
            check(h, PORT_FALLBACK, true);
        }
        CONNECT => {
            check(h, CODEX_ONLY, true);
        }
        DELETE_PAGE => check(h, DELETE_IMAGE, false),
        CLIENTS => {
            pc::recovery::clear();
        }
        _ => {}
    }
}
fn auth_cmd(id: i32) -> bool {
    matches!(
        id,
        HUB_LOGIN | HUB_MAIN_LOGIN | HUB_DEVICE | HUB_LOGOUT | HUB_POOL
    )
}
fn run(h: HWND, id: i32, dest: Screen) -> Result<()> {
    let before = page();
    ensure!(
        permitted(before, id) && ready(h, id),
        "{}",
        t(
            "현재 연결 상태에서 실행할 수 없습니다.",
            "This action is not available for the current connection."
        )
    );
    if auth_cmd(id) {
        ensure!(
            before == POD_HUB
                && !setup::current(h).is_some_and(|p| p.forward)
                && UI.with_borrow(|s| s.owner),
            "{}",
            t(
                "개인 Pod인지 먼저 확인하세요.",
                "Confirm that this is your own Pod."
            )
        );
    }
    if matches!(id, QUICK_NEW | 212) {
        ensure!(
            !text(h, POD_NAME).trim().is_empty(),
            "{}",
            t("서버 이름을 입력하세요.", "Enter the Pod name.")
        );
        if text(h, GATEWAY_PORT).trim().is_empty() {
            set(h, GATEWAY_PORT, "auto");
        }
        if !UI.with_borrow(|s| s.web) {
            set(h, ADMIN_PORT, "");
        } else if text(h, ADMIN_PORT).trim().is_empty() {
            set(h, ADMIN_PORT, "auto");
        }
    }
    if matches!(id, PC_STATUS | PC_INSTALL) {
        let input = text(h, PC_TARGET).trim().to_owned();
        if matches!(screen(), Screen::Ssh | Screen::Wsl) {
            let is_wsl = screen() == Screen::Wsl;
            ensure!(
                !input.is_empty() && input.starts_with("WSL · ") == is_wsl,
                "{}",
                t(
                    "대상에 맞는 SSH 주소 또는 WSL 배포판을 선택하세요.",
                    "Select a matching SSH host or WSL distribution."
                )
            );
        }
        update(|s| s.last_pc = input);
    }
    if id == PC_JOIN {
        ensure!(
            screen() == Screen::Recover,
            "Review the existing device first."
        );
        update(|s| s.last_pc = s.pc.clone())
    }
    if id == DELETE_CONFIRM {
        ensure!(setup::deletion_confirmed(h), "Confirm the Pod name.")
    }
    if id == NET_ALLOW {
        lan::handle(h, NET_CHECK_SERVICE)?;
    }
    if id == MODEL_SAVE || id == MODEL_PUSH {
        models::selection(h);
    }
    let from = screen();
    let outcome = action(h, id);
    if matches!(id, ISSUE | IMPORT | SHARED_ADD | SHARED_TEST | 223) {
        for field in [PASSWORD, ISSUE_PASS, SHARED_KEY, CALLBACK] {
            set(h, field, "")
        }
    }
    outcome?;
    if busy() {
        update(|s| {
            s.started = Some((id, before, dest));
            s.result = true;
        });
    } else {
        let next = if before != page() && !matches!(id, APPS | CLIENTS | ADD_PROFILE) {
            Screen::Main
        } else {
            dest
        };
        if before != page() {
            prepare_page(h, page())
        }
        let next = if matches!(
            id,
            PC_JOIN
                | PC_STATUS
                | PC_INSTALL
                | PC_RESTORE
                | PC_FORCE
                | MODEL_FORCE
                | PC_APPLY
                | PC_LOGIN
                | PC_UPDATE
                | PC_DIRECT
                | PC_COMPRESS
                | PC_PROBE
                | LIVE_ACTIVE
                | APPLY
                | RESTORE
                | HUB_LOGIN
                | HUB_MAIN_LOGIN
                | HUB_POOL
                | HUB_DEVICE
                | HUB_LOGOUT
                | HUB_TEST
                | MODEL_SAVE
                | MODEL_PUSH
                | ISSUE
                | QUICK_NEW
                | QUICK_FIRST
                | QUICK_EXISTING
        ) && before == page()
        {
            from
        } else {
            next
        };
        update(|s| {
            s.enter(next);
            if page() != CLIENTS {
                s.pc.clear()
            }
            if before != page() {
                s.owner = false;
                s.expanded = 0
            }
            s.result = matches!(id, WEB_OPEN | STARTUP | RECONNECT | COMPRESS | RELEASES);
        });
    }
    Ok(())
}
fn toggle_field(h: HWND, id: i32) -> Result<()> {
    let legal = match page() {
        CONNECT => id == CODEX_ONLY,
        APPS => matches!(id, INCLUDE_CLAUDE | CODEX | CLAUDE | STARTUP),
        DASH => id == COMPRESS,
        NEW_POD => matches!(id, FORWARD | PORT_FALLBACK),
        ISSUE_PAGE => id == ISSUE_ADMIN,
        DELETE_PAGE => id == DELETE_IMAGE,
        SHARED_PAGE => matches!(id, SHARED_HTTP | SHARED_RESPONSES),
        MODEL_EDITOR => id == MODEL_AUTO,
        NETWORK_PAGE => matches!(id, NET_CHECK_SERVICE | NET_CHECK_ADMIN),
        _ => false,
    };
    ensure!(legal && ready(h, id), "Invalid option.");
    let old = checked(h, id);
    check(h, id, !old);
    let outcome = match id {
        NET_CHECK_SERVICE | NET_CHECK_ADMIN => lan::handle(h, id),
        MODEL_AUTO => run(h, MODEL_SAVE, screen()),
        COMPRESS | STARTUP => run(h, id, screen()),
        _ => Ok(()),
    };
    if outcome.is_err() || (id == MODEL_AUTO && !busy()) {
        check(h, id, old)
    }
    outcome
}
fn limit_pc_choices(h: HWND, wsl: bool) {
    let mut names = combo(h, PC_TARGET);
    if !wsl {
        names.extend(combo(h, DEST));
        if let Some(ac) = &desktop::current().account {
            names.extend(ac.recent.clone());
        }
    }
    let ctl = item(h, PC_TARGET);
    let mut seen = std::collections::HashSet::new();
    unsafe {
        SendMessageW(ctl, CB_RESETCONTENT, 0, 0);
        for name in names {
            if name.starts_with("WSL · ") == wsl && seen.insert(name.clone()) {
                SendMessageW(ctl, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
            }
        }
        if wsl {
            SendMessageW(ctl, CB_SETCURSEL, 0, 0);
        }
    }
}
fn handle(h: HWND, intent: Tap) -> Result<()> {
    use Screen::*;
    match intent {
        Tap::Run(id) => run(h, id, Main)?,
        Tap::Open(id, to) => run(h, id, to)?,
        Tap::Back => route_back(h)?,
        Tap::View(to) => enter(h, to),
        Tap::Device(address) => {
            ensure!(
                desktop::current()
                    .account
                    .as_ref()
                    .is_some_and(|p| p.recent.contains(&address)),
                "Unknown device."
            );
            run(h, CLIENTS, Main)?;
            load_pc(h, &address);
        }
        Tap::Add => {
            run(h, CLIENTS, Add)?;
            load_pc(h, "");
        }
        Tap::Wsl => {
            load_pc(h, "");
            enter(h, Wsl);
            run(h, SCAN, Wsl)?;
        }
        Tap::Linux => {
            limit_pc_choices(h, false);
            load_pc(h, "");
            enter(h, Ssh);
        }
        Tap::SelectPod(i) => select_pod(h, i)?,
        Tap::Profile(idx, cmd) => {
            ensure!(
                page() == SAVED && matches!(cmd, ACTIVATE | REMOVE),
                "Unknown profile."
            );
            let names = combo(h, PROFILES);
            ensure!(
                names.get(idx) == desktop::current().saved.get(idx) && idx < names.len(),
                "Profile selection changed."
            );
            ensure!(
                unsafe { SendMessageW(item(h, PROFILES), CB_SETCURSEL, idx, 0) } >= 0,
                "Unknown profile."
            );
            run(h, cmd, Main)?;
        }
        Tap::Toggle(id) => toggle_field(h, id)?,
        Tap::Fold(i) => {
            if i == 5
                && page() == OUTBOUND_PAGE
                && let Some(address) = lan::proxy(h)
                    .filter(|p| p.can_set())
                    .and_then(|p| p.address)
            {
                // A collapsed override must never silently change the visible proposal.
                set(h, PROXY_URL, &address);
            }
            update(|s| s.expanded ^= 1u64 << i)
        }
        Tap::ListPage { devices, start } => {
            ensure!(page() == MODEL_EDITOR, "Model group not selected");
            update(|s| {
                if devices {
                    s.device_start = start
                } else {
                    s.model_start = start
                }
            });
            OFFSET.set(0);
        }
        Tap::LocalApps => run(h, APPS, Main)?,
        Tap::Web => update(|s| s.web = !s.web),
        Tap::Own => update(|s| s.owner = !s.owner),
        Tap::Cancel | Tap::None => {}
    }
    Ok(())
}
pub(in crate::control) fn pump(h: HWND) {
    let Some(tap) = PENDING.with_borrow_mut(Option::take) else {
        return;
    };
    if !active() || busy() || PROCESSING.replace(true) {
        return;
    }
    FAILED.store(false, Ordering::Relaxed);
    let result = handle(h, tap);
    if let Err(e) = result {
        feedback(h, &e.to_string(), true);
        update(|s| s.result = true);
    }
    PROCESSING.set(false);
    push(h, true);
}
pub(in crate::control) fn finished(h: HWND) {
    if !active() {
        return;
    }
    if !busy()
        && let Some((id, old, dest)) = UI.with_borrow_mut(|s| s.started.take())
    {
        let failed = FAILED.load(Ordering::Acquire);
        let native = page();
        if native != old {
            prepare_page(h, native);
        }
        let mut next = if native != old {
            Screen::Main
        } else if failed {
            screen()
        } else {
            dest
        };
        if id == DOWNLOAD && native == CONNECT {
            next = Screen::File
        }
        if id == POD_HUB
            && dest == Screen::Login
            && native == POD_HUB
            && !setup::legacy_control()
            && setup::current(h).is_some_and(|p| !p.forward)
        {
            next = Screen::Login;
        }
        if id == SCAN && native == CLIENTS {
            limit_pc_choices(h, true);
        }
        if matches!(id, PC_STATUS | PC_INSTALL | PC_JOIN) && native == CLIENTS && !failed {
            update(|s| s.pc = s.last_pc.clone());
            if pc::recovery::visible().is_some() {
                next = Screen::Recover;
            }
        }
        update(|s| {
            if native != CLIENTS {
                s.pc.clear()
            }
            if native != old {
                s.expanded = 0;
            }
            s.enter(next);
            s.owner = false;
            s.result = true;
            if id == LIVE_ACTIVE && !failed {
                s.last_live = desktop::current()
                    .account
                    .as_ref()
                    .map(|p| (p.name.clone(), text(h, LIVE_MODEL)));
            }
        });
    }
    push(h, true);
}
