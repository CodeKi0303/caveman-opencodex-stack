//! Local Control Room presentation. Existing native command handlers remain
//! responsible for validation, credential storage, confirmations and workers.
//! No listener, shell interpreter or generic HWND API is exposed to the page.
use super::*;
use anyhow::bail;
use base64::{Engine, engine::general_purpose::STANDARD};
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    num::NonZeroIsize,
};
use wry::{WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};
use zeroize::Zeroize;

pub(super) const EVENT: u32 = WM_APP + 96;
pub(super) const RENDER: u32 = WM_APP + 97;
pub(super) const RESIZE: u32 = WM_APP + 98;
const ORIGIN: &str = "https://caveman.localhost/";
const SCRIPT: &str = include_str!("surface/app.js");
const CSS: &str = include_str!("surface/app.css");
const PICK_POD: i32 = 7001;
struct Browser {
    view: WebView,
    _context: WebContext,
    _profile: tempfile::TempDir,
    last: String,
}
thread_local! {
    static VIEW:RefCell<Option<Browser>>=const{RefCell::new(None)};
    static ENABLED:Cell<bool>=const{Cell::new(false)};
    static PENDING:RefCell<Option<Zeroizing<String>>>=const{RefCell::new(None)};
    static PENDING_SIZE:Cell<bool>=const{Cell::new(false)};
    static READY:Cell<bool>=const{Cell::new(false)};
    static RESULT_ID:Cell<i32>=const{Cell::new(0)};
    static EPOCH:Cell<u32>=const{Cell::new(0)};
    static RENDERED:Cell<u32>=const{Cell::new(0)};
    static PROCESSING:Cell<bool>=const{Cell::new(false)};
}
struct Parent(HWND);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> std::result::Result<WindowHandle<'_>, HandleError> {
        let h = NonZeroIsize::new(self.0 as isize).ok_or(HandleError::Unavailable)?;
        // SAFETY: the native parent lives through dispatch and owns this child.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(h))) })
    }
}
fn html() -> String {
    let js = SCRIPT.replace("\r\n", "\n");
    let hash = STANDARD.encode(Sha256::digest(js.as_bytes()));
    let mark = STANDARD.encode(include_bytes!("../../assets/hub-64.png"));
    format!(
        r#"<!doctype html><html lang="ko"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data:; style-src 'unsafe-inline'; script-src 'sha256-{hash}'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-src 'none'; connect-src 'none'">
<title>CaveCodex Hub</title><style>{CSS}
#root .monogram{{background-image:url(data:image/png;base64,{mark});background-size:contain}}</style></head><body><div id="root"></div><script>{js}</script></body></html>"#
    )
}
pub(super) fn active() -> bool {
    ENABLED.get()
}
fn bounds(h: HWND) -> wry::Rect {
    let mut r = RECT::default();
    unsafe { GetClientRect(h, &mut r) };
    wry::Rect {
        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
        size: wry::dpi::PhysicalSize::new(r.right.max(1) as u32, r.bottom.max(1) as u32).into(),
    }
}
pub(super) fn resize(h: HWND) {
    if active() && !PENDING_SIZE.replace(true) {
        unsafe {
            PostMessageW(h, RESIZE, 0, 0);
        }
    }
}
pub(super) fn resized(h: HWND) {
    PENDING_SIZE.set(false);
    VIEW.with_borrow(|slot| {
        if let Some(b) = slot {
            let _ = b.view.set_bounds(bounds(h));
        }
    });
}
fn source_is_local(uri: &str) -> bool {
    uri == ORIGIN
}
fn queue(h: usize, msg: String) {
    let input = Zeroizing::new(msg);
    if input.as_str() == "cancel-oauth" {
        oauth::cancel(h);
        return;
    }
    if input.len() > 262144 || BUSY.load(Ordering::Relaxed) || PROCESSING.get() {
        // A click racing a completion still needs a response or the renderer
        // will wait forever with all its commands gated on pending.
        unsafe {
            PostMessageW(h as HWND, RENDER, 1, 0);
        }
        return;
    }
    PENDING.with_borrow_mut(|pending| {
        if pending.is_none() {
            *pending = Some(input);
            if unsafe { PostMessageW(h as HWND, EVENT, 0, 0) } == 0 {
                pending.take();
            }
        }
    })
}
pub(super) fn start(h: HWND) -> Result<()> {
    READY.set(false);
    let profile = tempfile::Builder::new().prefix("caveman-view-").tempdir()?;
    let mut context = WebContext::new(Some(profile.path().to_owned()));
    let addr = h as usize;
    let parent = Parent(h);
    let page = html();
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_bounds(bounds(h))
        .with_devtools(false)
        .with_general_autofill_enabled(false)
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false)
        .with_hotkeys_zoom(false)
        .with_drag_drop_handler(|_| true)
        .with_permission_handler(|_| wry::PermissionResponse::Deny)
        .with_download_started_handler(|_, _| false)
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_https_scheme(true)
        .with_custom_protocol("caveman".into(), move |_, request| {
            if request.uri().path() != "/" || request.method() != "GET" {
                return wry::http::Response::builder()
                    .status(404)
                    .body(Cow::Owned(Vec::new()))
                    .unwrap();
            }
            wry::http::Response::builder()
                .header("content-type", "text/html; charset=utf-8")
                .header("cache-control", "no-store")
                .header("x-content-type-options", "nosniff")
                .body(Cow::Owned(page.as_bytes().to_vec()))
                .unwrap()
        })
        .with_navigation_handler(|uri| source_is_local(&uri))
        .with_ipc_handler(move |req| {
            if source_is_local(&req.uri().to_string()) {
                queue(addr, req.into_body())
            }
        })
        .with_url("caveman://localhost/")
        .build_as_child(&parent)
        .map_err(|_| anyhow::anyhow!("WebView2 initialization failed"))?;
    VIEW.with_borrow_mut(|slot| {
        *slot = Some(Browser {
            view,
            _context: context,
            _profile: profile,
            last: String::new(),
        })
    });
    ENABLED.set(true);
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            if GetDlgCtrlID(child) > 0 {
                ShowWindow(child, SW_HIDE);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
        let style = GetWindowLongW(h, GWL_STYLE) as u32;
        SetWindowLongW(
            h,
            GWL_STYLE,
            (style | WS_THICKFRAME | WS_MAXIMIZEBOX) as i32,
        );
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    resize(h);
    Ok(())
}
pub(super) fn input_pending() -> bool {
    PROCESSING.get() || PENDING.with_borrow(Option::is_some)
}
pub(super) fn initialized() -> bool {
    READY.get() && RENDERED.get() != 0
}

pub(super) fn restore_native(h: HWND) {
    shutdown();
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            if GetDlgCtrlID(child) > 0 && GetWindowLongPtrW(child, GWLP_USERDATA) == 0 {
                ShowWindow(child, SW_SHOWNA);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    show_page(h, PAGE.load(Ordering::Relaxed));
    refresh(h);
}
pub(super) fn shutdown() {
    ENABLED.set(false);
    READY.set(false);
    PENDING.with_borrow_mut(|slot| {
        slot.take();
    });
    let browser = VIEW.with_borrow_mut(|slot| slot.take());
    drop(browser);
}
pub(super) fn finished(h: HWND) {
    if active() {
        unsafe {
            PostMessageW(h, RENDER, 1, 0);
        }
    }
}
fn combo(h: HWND, id: i32) -> Vec<String> {
    let ctl = item(h, id);
    let count = unsafe { SendMessageW(ctl, CB_GETCOUNT, 0, 0) }.clamp(0, 512);
    (0..count as usize)
        .filter_map(|i| unsafe {
            let len = SendMessageW(ctl, CB_GETLBTEXTLEN, i, 0);
            if !(1..=512).contains(&len) {
                return None;
            }
            let mut s = vec![0u16; len as usize + 1];
            let n = SendMessageW(ctl, CB_GETLBTEXT, i, s.as_mut_ptr() as isize);
            (n == len).then(|| String::from_utf16_lossy(&s[..n as usize]))
        })
        .collect()
}
fn snapshot(h: HWND) -> Value {
    let page = PAGE.load(Ordering::Relaxed);
    let mut props = Map::new();
    let mut disabled = vec![];
    let mut flags = Map::new();
    // Never serialize password controls, access keys, auth files or stdout.
    for id in [
        STATE,
        HEADER,
        DESCRIPTION,
        NOTICE,
        OUTPUT,
        PATH,
        APP_STATE,
        SUMMARY,
        NEXT_STEP,
        PRIMARY,
        POD_CAPTION,
        PREP_TARGET,
        PREP_INFO,
        NET_PATH,
        NET_SERVICE,
        NET_ADMIN,
        NET_EXTERNAL,
        NET_GUIDE,
        OUT_SOURCE,
        OUT_STATE,
        OUT_DNS,
        OUT_HTTPS,
        OUT_NOTICE,
        ISSUE_HINT,
        REMOTE_FILE,
        DELETE_DETAILS,
        DELETE_IMPACT,
        DELETE_STORAGE,
        PERSONAL_STATE,
        DASHBOARD_ACCESS,
        HUB_STATE,
        MODEL_DETAILS,
        MODEL_STATES,
        PREP_INSTALL,
        SSH_CONNECT,
        NET_ALLOW,
        DELETE_CONFIRM,
        PC_USER,
        PC_TARGET,
        DEST,
        BIND,
        POD_NAME,
        GATEWAY_PORT,
        ADMIN_PORT,
        INSTALL_IMAGE,
        ISSUE_DEVICE,
        ISSUE_PORT,
        ISSUE_PATH,
        ISSUE_LINK,
        IMAGE,
        VERSION,
        HUB_MODEL,
        SHARED_URL,
        SHARED_MODEL,
    ] {
        props.insert(id.to_string(), Value::String(text(h, id)));
    }
    for id in [
        INCLUDE_CLAUDE,
        CODEX_ONLY,
        COMPRESS,
        STARTUP,
        MODEL_AUTO,
        NET_CHECK_ADMIN,
        NET_CHECK_SERVICE,
        ISSUE_ADMIN,
        FORWARD,
        PORT_FALLBACK,
        SHARED_HTTP,
        SHARED_RESPONSES,
    ] {
        flags.insert(id.to_string(), json!(checked(h, id)));
    }
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            let id = GetDlgCtrlID(child);
            if id > 0 && IsWindowEnabled(child) == 0 {
                disabled.push(id)
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    let live = desktop::current();
    let profile = live.profile();
    let pods=(0..setup::count().unwrap_or_default()).filter_map(|n|{
        let pod=setup::pod_at(n)?;
        Some(json!({"name":pod.name,"endpoint":pod.endpoint(),"port":pod.port,"web":pod.admin_port,
         "active":pod.active,"forward":pod.forward,"status":pod.status()}))
    }).collect::<Vec<_>>();
    let selected = unsafe { SendMessageW(item(h, POD), LB_GETCURSEL, 0, 0) };
    let ssh = setup::selected(h)
        .ok()
        .map(|target| json!({"host":target.host,"owner":target.owner}));
    let group = if page == MODEL_EDITOR {
        models::display_group()
    } else {
        None
    };
    json!({
        "page":page,"ko":t("ko","en")=="ko","version":env!("CARGO_PKG_VERSION"),"busy":BUSY.load(Ordering::Relaxed),
        "bundle":crate::image::TAG,"oauth":oauth::phase(),
        "recovery":pc::recovery::visible(),
        "deviceOAuth":oauth::device(),"windowsSigned":win_cli::signed(),"windowsVersion":win_cli::current_version(),
        "firstSetup":setup::first_available(),"setupStage":quick::phase(),
        "deployment":if page==NETWORK_PAGE {lan::deployment_note()}else{None},
        "outbound":if matches!(page,NETWORK_PAGE|OUTBOUND_PAGE){lan::external_status(h)}else{None},
        "failed":FAILED.load(Ordering::Relaxed),"fields":props,"disabled":disabled,"checked":flags,"profile":profile,
        "profiles":combo(h,PROFILES),"aliases":combo(h,DEST),"targets":combo(h,PC_TARGET),
        "selected":selected,"pods":pods,"ssh":ssh,"group":group,"components":pod::components(),
        "upgrade":setup::legacy_control(),"issuer":setup::legacy_issuer(),"last":RESULT_ID.get(),
    })
}
pub(super) fn push(h: HWND, force: bool) {
    if !active() || !READY.get() || PROCESSING.get() {
        return;
    }
    let mut state = snapshot(h);
    let signature = state.to_string();
    VIEW.with_borrow_mut(|slot| {
        let Some(b) = slot.as_mut() else { return };
        if !force && b.last == signature {
            return;
        }
        let epoch = if force || RENDERED.get() == 0 {
            EPOCH.get().wrapping_add(1)
        } else {
            RENDERED.get()
        };
        state["passive"] = json!(!force);
        EPOCH.set(epoch);
        state["epoch"] = json!(epoch);
        if b.view
            .evaluate_script(&format!("window.caveman && window.caveman({state})"))
            .is_ok()
        {
            b.last = signature;
            RENDERED.set(epoch);
        }
    });
}

fn permitted(page: i32, cmd: i32) -> bool {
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
                LOAD_MODELS | MODEL_PUSH | MODEL_SAVE | DASHBOARD_SYNC | SHARED_OPEN | APPLY_CODEX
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
            ),
            REMOTE => matches!(cmd, SSH_CONNECT | RESUME_SETUP),
            PREPARE => matches!(cmd, PREP_INSTALL | RECHECK | EDIT_TARGET | QUICK_FIRST),
            PODS => matches!(
                cmd,
                PICK_POD | 211 | 213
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
                OUT_BACK | OUT_RETRY | OUT_ALLOW | OUT_REVOKE | OUT_AUTO | OUT_AUTO_STOP
            ),
            ISSUE_PAGE => matches!(cmd, ISSUE | UPDATE_ISSUER | BACK_ISSUE),
            TRANSFER => matches!(cmd, DOWNLOAD | ISSUE_MORE),
            ACCESS => matches!(cmd, 220..=223 | BACK_ACCESS),
            DELETE_PAGE => matches!(cmd, DELETE_CONFIRM | DELETE_CANCEL),
            MAINTENANCE => matches!(cmd, 216..=219 | BACK_MAINT | RESTORE_SNAPSHOT),
            POD_HUB => matches!(
                cmd,
                SHOW_COMPONENTS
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
fn permitted_input(cmd: i32, id: i32) -> bool {
    match cmd {
        IMPORT => matches!(id, PATH | PASSWORD | CODEX_ONLY),
        ACTIVATE | REMOVE => id == PROFILES,
        COMPRESS => id == COMPRESS,
        STARTUP => id == STARTUP,
        LIVE_ACTIVE => id == LIVE_MODEL,
        APPLY => id == INCLUDE_CLAUDE,
        RESTART => matches!(id, CODEX | CLAUDE),
        WINDOWS_UPDATE => id == WINDOWS_VERSION,
        PC_LOGIN => id == PC_TARGET,
        PC_INSTALL | PC_STATUS | PC_UPDATE | PC_SYNC | PC_PROBE | PC_APPLY | PC_RESTORE
        | PC_DIRECT | PC_COMPRESS => matches!(id, PC_TARGET | PC_VERSION | PC_MODEL),
        MODEL_SAVE | MODEL_PUSH => matches!(id, CHOOSE_MODEL | MODEL_AUTO),
        SSH_CONNECT => id == DEST,
        PICK_POD => id == POD,
        212 | QUICK_NEW => matches!(
            id,
            POD_NAME | BIND | GATEWAY_PORT | ADMIN_PORT | INSTALL_IMAGE | PORT_FALLBACK | FORWARD
        ),
        216 => id == IMAGE,
        219 => id == VERSION,
        221 => id == DEVICE,
        223 => id == CALLBACK,
        NET_ALLOW => matches!(id, NET_CHECK_SERVICE | NET_CHECK_ADMIN),
        DELETE_CONFIRM => matches!(id, DELETE_NAME | DELETE_IMAGE),
        ISSUE => matches!(
            id,
            ISSUE_DEVICE | ISSUE_PORT | ISSUE_LINK | ISSUE_PATH | ISSUE_PASS | ISSUE_ADMIN
        ),
        SHARED_TEST | SHARED_ADD => matches!(
            id,
            SHARED_URL | SHARED_MODEL | SHARED_KEY | SHARED_RESPONSES | SHARED_HTTP
        ),
        HUB_TEST => id == HUB_MODEL,
        _ => false,
    }
}
fn apply_field(h: HWND, id: i32, v: &Value) -> Result<()> {
    if matches!(
        id,
        CODEX_ONLY
            | INCLUDE_CLAUDE
            | CODEX
            | CLAUDE
            | STARTUP
            | COMPRESS
            | MODEL_AUTO
            | PORT_FALLBACK
            | FORWARD
            | NET_CHECK_SERVICE
            | NET_CHECK_ADMIN
            | DELETE_IMAGE
            | ISSUE_ADMIN
            | SHARED_HTTP
            | SHARED_RESPONSES
    ) {
        let flag = v.as_bool().context("Invalid option")?;
        if flag && unsafe { IsWindowEnabled(item(h, id)) } == 0 {
            bail!("Option unavailable")
        }
        check(h, id, flag);
        return Ok(());
    }
    let input = v.as_str().context("Invalid field")?;
    ensure!(
        !input.contains(['\0', '\r', '\n']) && input.len() <= 131072,
        "Invalid input"
    );
    if matches!(id, PROFILES | CHOOSE_MODEL) {
        let index = if id == CHOOSE_MODEL {
            usize::try_from(input.parse::<u32>()?)?
        } else {
            combo(h, id)
                .iter()
                .position(|s| s == input)
                .context("Unknown profile")?
        };
        ensure!(
            index <= 10000 && unsafe { SendMessageW(item(h, id), CB_SETCURSEL, index, 0) } >= 0,
            "Unknown item"
        );
        if id == CHOOSE_MODEL {
            models::selection(h)
        }
    } else if id == POD {
        let idx = (0..setup::count().unwrap_or_default())
            .position(|i| setup::pod_at(i).is_some_and(|pod| pod.name == input))
            .context("Pod unavailable")?;
        ensure!(
            unsafe { SendMessageW(item(h, id), LB_SETCURSEL, idx, 0) } >= 0,
            "Unknown Pod"
        );
        setup::update_selection(h);
    } else {
        if id == DEST && text(h, id) != input {
            setup::address_changed(h)
        }
        set(h, id, input);
        ensure!(
            Zeroizing::new(text(h, id)).as_str() == input,
            "Field too long"
        );
    }
    Ok(())
}
fn handle(h: HWND, m: &Value) -> Result<()> {
    let page = PAGE.load(Ordering::Relaxed);
    let cmd = m["cmd"]
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .context("Invalid action")?;
    ensure!(
        m["page"] == page && m["epoch"] == RENDERED.get() && permitted(page, cmd),
        "{}",
        t(
            "화면이 변경됐습니다. 대상을 다시 확인하세요.",
            "The view changed. Check the target again."
        )
    );
    let fields = m["fields"].as_object().context("Invalid input")?;
    for key in fields.keys() {
        ensure!(
            permitted_input(cmd, key.parse::<i32>()?),
            "Unexpected field"
        )
    }
    // URL changes and editing the new device ID clear dependent fields.
    for id in [SHARED_URL, ISSUE_DEVICE] {
        if let Some(v) = fields.get(&id.to_string()) {
            apply_field(h, id, v)?
        }
    }
    for (k, v) in fields {
        let id = k.parse()?;
        if !matches!(id, SHARED_URL | ISSUE_DEVICE) {
            apply_field(h, id, v)?
        }
    }
    if cmd == PICK_POD {
        let target = setup::current(h).context("Select a Pod first")?;
        feedback(h, &target.label(), false);
        return Ok(());
    }
    if cmd == NET_ALLOW {
        lan::handle(h, NET_CHECK_SERVICE)?;
    }
    if cmd == DELETE_CONFIRM {
        enable(h, cmd, setup::deletion_confirmed(h))
    }
    ensure!(
        unsafe {
            IsWindowEnabled(item(
                h,
                match cmd {
                    PC_JOIN => PC_STATUS,
                    QUICK_FIRST => PREP_INSTALL,
                    QUICK_NEW => 212,
                    QUICK_EXISTING => TO_NETWORK,
                    _ => cmd,
                },
            ))
        } != 0,
        "{}",
        t(
            "이 작업을 실행할 수 없습니다. 연결 상태를 확인하세요.",
            "Check the current connection."
        )
    );
    RESULT_ID.set(cmd);
    action(h, cmd)
}
pub(super) fn pump(h: HWND) {
    let Some(raw) = PENDING.with_borrow_mut(Option::take) else {
        return;
    };
    if !active() {
        return;
    }
    if raw.as_str() == "ready" {
        READY.set(true);
        push(h, true);
        return;
    }
    if BUSY.load(Ordering::Relaxed) {
        push(h, true);
        return;
    }
    if let Ok(mut msg) = serde_json::from_str::<Value>(&raw) {
        // Native confirmation dialogs pump their own message loop. A status
        // timer must not acknowledge the action before the user decides.
        PROCESSING.set(true);
        let result = handle(h, &msg);
        PROCESSING.set(false);
        if let Some(values) = msg["fields"].as_object_mut() {
            for v in values.values_mut() {
                if let Value::String(s) = v {
                    s.zeroize()
                }
            }
        }
        for id in [PASSWORD, ISSUE_PASS, CALLBACK, SHARED_KEY] {
            set(h, id, "")
        }
        if let Err(e) = result {
            feedback(h, &e.to_string(), true);
            refresh(h);
        }
    }
    push(h, true);
}

#[cfg(test)]
pub(super) fn integration(h: HWND) -> Result<()> {
    fn flush() {
        unsafe {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    fn js(source: &str) -> Result<Value> {
        let (tx, rx) = std::sync::mpsc::channel();
        VIEW.with_borrow(|view| {
            view.as_ref()
                .unwrap()
                .view
                .evaluate_script_with_callback(source, move |s| {
                    let _ = tx.send(s);
                })
        })
        .map_err(|_| anyhow::anyhow!("Cannot evaluate fixture"))?;
        let now = std::time::Instant::now();
        loop {
            flush();
            if let Ok(s) = rx.try_recv() {
                return Ok(serde_json::from_str(&s)?);
            }
            ensure!(
                now.elapsed() < Duration::from_secs(4),
                "Test renderer timeout"
            );
        }
    }
    let now = std::time::Instant::now();
    while !READY.get() && now.elapsed() < Duration::from_secs(12) {
        flush()
    }
    let cold = js(
        "[location.origin,!!window.ipc,typeof window.caveman,document.querySelector('h2')?.textContent,document.querySelectorAll('.choice').length,document.querySelectorAll('nav').length]",
    )?;
    ensure!(
        READY.get()
            && cold[0] == "https://caveman.localhost"
            && cold[3] == "어떻게 시작할까요?"
            && cold[4] == 2
            && cold[5] == 0,
        "Unexpected initial screen {cold}"
    );
    js("document.querySelectorAll('.choice')[0].click();true")?;
    assert_eq!(
        js("!!document.querySelector('input[type=password]')")?,
        true
    );
    js(
        "document.querySelector('main .buttons button').click();document.querySelectorAll('.choice')[1].click();true",
    )?;
    for _ in 0..80 {
        flush();
        if PAGE.load(Ordering::Relaxed) == REMOTE {
            break;
        }
    }
    assert_eq!(PAGE.load(Ordering::Relaxed), REMOTE);
    assert_eq!(
        js("document.querySelector('h2').textContent")?,
        "SSH로 서버 찾기"
    );
    assert_eq!(js("document.querySelectorAll('.steps span').length")?, 4);
    js("document.querySelector('main .buttons button').click();true")?;
    for _ in 0..80 {
        flush();
        if PAGE.load(Ordering::Relaxed) == CONNECT {
            break;
        }
    }
    assert_eq!(PAGE.load(Ordering::Relaxed), CONNECT);
    assert_eq!(js("document.querySelectorAll('.choice').length")?, 2);
    assert_eq!(
        js("!!document.querySelector('[data-action=\"585\"]')")?,
        true
    );
    set(h, SHARED_KEY, "fixture-private-value");
    set(h, PASSWORD, "fixture-private-value");
    assert!(!snapshot(h).to_string().contains("fixture-private-value"));
    // Exercise the browser OAuth screens on the real local WebView2 renderer.
    // Use only synthetic state. No login IPC, SSH or user browser is started.
    let mut demo = snapshot(h);
    demo["page"] = json!(POD_HUB);
    demo["disabled"] = json!([]);
    demo["pods"] = json!([{"active":true,"name":"fixture","forward":false,"status":"OK"}]);
    demo["selected"] = json!(0);
    demo["components"] = json!({"mode":"pool","login":"missing","roster":true,"openai":true,
        "eligible":1,"poolReady":1,"poolTotal":1});
    assert_eq!(
        js(&format!(
            "window.caveman({demo});Array.from(document.querySelectorAll('button')).find(x=>x.textContent==='Codex OAuth 로그인').click();document.querySelector('h2').textContent"
        ))?,
        "Codex OAuth 로그인"
    );
    assert_eq!(
        js("document.querySelector('button[data-action=\"534\"]').disabled")?,
        true
    );
    assert_eq!(
        js(
            "document.querySelector('#f900').click(); document.querySelectorAll('button[data-action=\"534\"]:enabled,button[data-action=\"577\"]:enabled').length"
        )?,
        2
    );
    demo["busy"] = json!(true);
    demo["oauth"] = json!(2);
    assert_eq!(
        js(&format!(
            "window.caveman({demo});document.querySelector('h2').textContent"
        ))?,
        "브라우저 승인 대기"
    );
    demo["oauth"] = json!(3);
    assert_eq!(
        js(&format!(
            "window.caveman({demo});document.querySelector('h2').textContent"
        ))?,
        "계정 등록 확인 중"
    );
    assert_eq!(
        js("document.querySelector('main').innerText.includes('로그인 취소')")?,
        false
    );
    demo["busy"] = json!(false);
    demo["oauth"] = json!(0);
    demo["page"] = json!(OUTBOUND_PAGE);
    demo["disabled"] = json!([OUT_REVOKE]);
    demo["outbound"] =
        json!({"state":"dns","online":true,"canApply":true,"stale":false,"domains":"chatgpt.com"});
    assert_eq!(
        js(&format!(
            "window.caveman({demo});document.querySelector('main .main').dataset.action"
        ))?,
        "509"
    );
    assert_eq!(
        js("document.querySelector('main').innerText.includes('DNS 조회 실패')")?,
        true
    );
    demo["outbound"]["canEnableAuto"] = json!(true);
    demo["outbound"]["auto"] = json!("off");
    assert_eq!(
        js(&format!(
            "window.caveman({demo});document.querySelector('main .main').dataset.action"
        ))?,
        "581"
    );
    demo["outbound"] = json!({"state":"tls","online":true,"auto":"on","canDisableAuto":true,"canApply":false,"stale":false,"domains":"chatgpt.com"});
    assert_eq!(
        js(&format!(
            "window.caveman({demo});!!document.querySelector('button[data-action=\"582\"]')&&!document.querySelector('button[data-action=\"581\"]')"
        ))?,
        true
    );
    demo["page"] = json!(MODEL_EDITOR);
    demo["group"] = json!({"preference":{"model":"gpt-6.3-astra","revision":1,"automatic":true},
        "devices":[],"models":[{"slug":"gpt-6.3-astra","context":872000,"effectivePercent":95,"autoCompact":784800}]});
    assert_eq!(
        js(&format!(
            "window.caveman({demo}); ['828,400','784,800'].every(n=>document.querySelector('main').textContent.includes(n))"
        ))?,
        true
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_ui_has_one_local_origin_and_scoped_operations() {
        assert!(source_is_local(ORIGIN));
        for origin in [
            "https://caveman.localhost.evil.invalid/",
            "https://caveman.localhost/?x=1",
            "about:blank",
            "file:///",
        ] {
            assert!(!source_is_local(origin))
        }
        assert!(!permitted(CONNECT, DELETE_CONFIRM));
        assert!(permitted(CONNECT, WINDOWS_LOGIN));
        assert!(permitted(PREPARE, QUICK_FIRST) && !permitted(PODS, QUICK_FIRST));
        assert!(permitted(NEW_POD, QUICK_NEW) && !permitted(CONNECT, QUICK_NEW));
        assert!(permitted(PODS, QUICK_EXISTING) && !permitted(REMOTE, QUICK_EXISTING));
        assert!(permitted(CLIENTS, PC_LOGIN) && !permitted(PODS, PC_LOGIN));
        assert!(
            permitted(CLIENTS, PC_JOIN) && !permitted(PODS, PC_JOIN) && !permitted(DASH, PC_JOIN)
        );
        for id in [
            PC_TARGET,
            ISSUE_DEVICE,
            ISSUE_LINK,
            SSH_CONNECT,
            PC_VERSION,
            ISSUE_ADMIN,
            PASSWORD,
        ] {
            assert!(!permitted_input(PC_JOIN, id));
        }
        assert!(permitted_input(PC_LOGIN, PC_TARGET) && !permitted_input(PC_LOGIN, PC_VERSION));
        for action in [
            QUICK_FIRST,
            QUICK_NEW,
            QUICK_EXISTING,
            WINDOWS_LOGIN,
            PC_LOGIN,
        ] {
            assert!(!permitted_input(action, NET_CHECK_ADMIN));
            assert!(!permitted_input(action, CALLBACK));
            assert!(!permitted_input(action, PASSWORD));
        }
        for action in [OUT_AUTO, OUT_AUTO_STOP] {
            assert!(!permitted(CONNECT, action));
            assert!(!permitted(NETWORK_PAGE, action));
            assert!(permitted(OUTBOUND_PAGE, action));
            assert!(!permitted_input(action, BIND));
        }
        assert!(permitted(MAINTENANCE, RESTORE_SNAPSHOT));
        assert!(!permitted(POD_HUB, RESTORE_SNAPSHOT));
        assert!(!permitted_input(RESTORE_SNAPSHOT, IMAGE));
        assert!(!permitted_input(217, IMAGE));
        for id in [HUB_LOGIN, HUB_MAIN_LOGIN, HUB_POOL, HUB_DEVICE] {
            assert!(permitted(POD_HUB, id));
            assert!(!permitted(CONNECT, id));
            assert!(!permitted_input(id, CALLBACK));
        }
        assert!(permitted(POD_HUB, TO_NETWORK));
        assert!(permitted(DELETE_PAGE, DELETE_CONFIRM));
        assert!(!permitted_input(SSH_CONNECT, SHARED_KEY));
        assert!(permitted_input(SHARED_ADD, SHARED_KEY));
        assert!(!permitted_input(PC_STATUS, PASSWORD));
        assert!(!SCRIPT.contains("localhost:18787"));
        assert!(!SCRIPT.contains("fixture-private-value"));
    }
}
