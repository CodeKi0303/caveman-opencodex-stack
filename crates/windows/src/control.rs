//! ControlRoom.exe is an on-demand window, independent of Bridge.exe.
//! All potentially blocking client or SSH operations run on worker threads.
use crate::{
    admin::{self, Action},
    monitor::Status,
    native::*,
    restart,
};
use anyhow::{Context, Result, ensure};
use caveman_client as client;
use std::{
    ffi::OsString,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI32, Ordering},
    },
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{
        SystemInformation::GetSystemDirectoryW, SystemServices::SS_NOPREFIX,
        Threading::CREATE_NO_WINDOW,
    },
    UI::{
        Controls::{BST_CHECKED, Dialogs::*, EM_SETLIMITTEXT},
        HiDpi::GetDpiForSystem,
        Input::KeyboardAndMouse::{EnableWindow, IsWindowEnabled, SetFocus},
        WindowsAndMessaging::*,
    },
};
use zeroize::Zeroizing;

mod desktop;
mod lan;
mod layout;
mod live;
mod local_bridge;
mod models;
mod oauth;
use models::*;
mod pc;
mod pod;
mod quick;
use pod::*;
mod setup;
mod surface;
#[cfg(test)]
mod tests;
mod win_cli;
use layout::Form;

static FAILED: AtomicBool = AtomicBool::new(false);
static DPI: AtomicI32 = AtomicI32::new(96);
static BUSY: AtomicBool = AtomicBool::new(false);
static PAGE: AtomicI32 = AtomicI32::new(LOCAL);
static DISTROS: Mutex<Vec<String>> = Mutex::new(Vec::new());
const CLIENTS: i32 = 12;
const SCAN: i32 = 301;
const PC_TARGET: i32 = 302;
const PC_STATUS: i32 = 303;
const PC_SYNC: i32 = 304;
const PC_VERSION: i32 = 305;
const PC_INSTALL: i32 = 306;
const PC_UPDATE: i32 = 307;
const PC_APPLY: i32 = 308;
const PC_RESTORE: i32 = 309;
const PC_COMPRESS: i32 = 310;
const PC_DIRECT: i32 = 311;
const PC_USER: i32 = 442;
const WINDOWS_VERSION: i32 = 488;
const WINDOWS_CLI: i32 = 489;
const WINDOWS_UPDATE: i32 = 490;
const ISSUE_DEVICE: i32 = 312;
const ISSUE_PATH: i32 = 313;
const ISSUE_PASS: i32 = 314;
const ISSUE: i32 = 315;
const ISSUE_ADMIN: i32 = 316;
const ISSUE_HINT: i32 = 447;
const RELEASES: i32 = 119;
const ADMIN_PORT: i32 = 225;
const GATEWAY_PORT: i32 = 514;
const GATEWAY_LABEL: i32 = 515;
const AUTO_ADMIN: i32 = 516;
const PORT_FALLBACK: i32 = 517;
const ADMIN_OPEN: i32 = 117;
const ADMIN_COPY: i32 = 118;

const FINISHED: u32 = WM_APP + 5;
const TITLE: i32 = 5;
const LANG: i32 = 6;
const LOCAL: i32 = 7;
const REMOTE: i32 = 8;
const STATE: i32 = 9;
const SUMMARY: i32 = 10;
const OUTPUT: i32 = 11;
const PICK: i32 = 101;
const PATH: i32 = 102;
const PASSWORD: i32 = 103;
const IMPORT: i32 = 104;
const PROFILES: i32 = 105;
const ACTIVATE: i32 = 106;
const REMOVE: i32 = 107;
const COMPRESS: i32 = 108;
const STARTUP: i32 = 109;
const RECONNECT: i32 = 110;
const APPLY: i32 = 111;
const SYNC: i32 = 112;
const RESTORE: i32 = 113;
const CODEX: i32 = 114;
const CLAUDE: i32 = 115;
const RESTART: i32 = 116;
const DEST: i32 = 201;
const POD: i32 = 202;
const BIND: i32 = 203;
const FORWARD: i32 = 204;
const IMAGE: i32 = 205;
const VERSION: i32 = 206;
const DEVICE: i32 = 207;
const CALLBACK: i32 = 208;
const RESTORE_SNAPSHOT: i32 = 580;
const FIRST_ADMIN: i32 = 210;
const ACTIONS: [Action; 14] = [
    Action::List,
    Action::Status,
    Action::Install,
    Action::Start,
    Action::Stop,
    Action::Restart,
    Action::Update,
    Action::Rollback,
    Action::HostStatus,
    Action::HostUpdate,
    Action::Devices,
    Action::Revoke,
    Action::Login,
    Action::Callback,
];

fn scale(x: i32) -> i32 {
    (x * DPI.load(Ordering::Relaxed) + 48) / 96
}
fn item(h: HWND, id: i32) -> HWND {
    surface::field(h, id)
}
fn set(h: HWND, id: i32, value: &str) {
    unsafe {
        SetWindowTextW(item(h, id), wide(value).as_ptr());
    }
}
fn text(h: HWND, id: i32) -> String {
    unsafe {
        let mut buffer = Zeroizing::new(vec![0u16; GetWindowTextLengthW(item(h, id)) as usize + 1]);
        let n = GetWindowTextW(item(h, id), buffer.as_mut_ptr(), buffer.len() as i32);
        String::from_utf16_lossy(&buffer[..n as usize])
    }
}
fn check(h: HWND, id: i32, on: bool) {
    unsafe {
        SendMessageW(item(h, id), BM_SETCHECK, on as usize, 0);
    }
}
fn checked(h: HWND, id: i32) -> bool {
    unsafe { SendMessageW(item(h, id), BM_GETCHECK, 0, 0) == BST_CHECKED as isize }
}

const HEADER: i32 = 13;
const DESCRIPTION: i32 = 14;
const NOTICE: i32 = 15;
const CONNECT: i32 = 16;
const DASH: i32 = 17;
const SAVED: i32 = 18;
const APPS: i32 = 19;
const PODS: i32 = 20;
const PREPARE: i32 = 21;
const NEW_POD: i32 = 22;
const ACCESS: i32 = 23;
const MAINTENANCE: i32 = 24;
const ISSUE_PAGE: i32 = 25;
const TRANSFER: i32 = 26;
const PERSONAL: i32 = 27;
const MODEL_EDITOR: i32 = 571;
const INCLUDE_CLAUDE: i32 = 572;
const QUICK_CONNECT: i32 = 573;
const PC_PROBE: i32 = 574;
const PC_MODEL: i32 = 575;
const LIVE_MODEL: i32 = 576;
const MODEL_BACK: i32 = 567;
const TO_MODELS: i32 = 568;
const DELETE_PAGE: i32 = 28;
const TO_DELETE: i32 = 464;
const DELETE_DETAILS: i32 = 465;
const DELETE_IMPACT: i32 = 466;
const DELETE_STORAGE: i32 = 467;
const DELETE_LABEL: i32 = 468;
const DELETE_NAME: i32 = 469;
const DELETE_CANCEL: i32 = 470;
const DELETE_CONFIRM: i32 = 471;
const DELETE_IMAGE: i32 = 518;
const NETWORK_PAGE: i32 = 29;
const OUTBOUND_PAGE: i32 = 30;
const NET_EXTERNAL: i32 = 501;
const NET_EGRESS: i32 = 502;
const NET_LIVE: i32 = 503;
const OUT_SOURCE: i32 = 504;
const OUT_STATE: i32 = 505;
const OUT_DNS: i32 = 506;
const OUT_HTTPS: i32 = 507;
const OUT_NOTICE: i32 = 508;
const OUT_ALLOW: i32 = 509;
const OUT_REVOKE: i32 = 510;
const OUT_BACK: i32 = 511;
const OUT_RETRY: i32 = 512;
const OUT_AUTO: i32 = 581;
const OUT_AUTO_STOP: i32 = 582;
const QUICK_NEW: i32 = 583;
const QUICK_EXISTING: i32 = 584;
const WINDOWS_LOGIN: i32 = 585;
const PC_LOGIN: i32 = 586;
const QUICK_FIRST: i32 = 587;
const PC_JOIN: i32 = 588;
const PROXY_URL: i32 = 589;
const PROXY_SAVE: i32 = 590;
const PROXY_UNDO: i32 = 591;
const CA_PICK: i32 = 592;
const CA_CLEAR: i32 = 593;
const CA_APPLY: i32 = 594;
const CA_REMOVE: i32 = 595;
const CA_ONLY: i32 = 596;
const LIVE_ACTIVE: i32 = 513;
const TO_NETWORK: i32 = 472;
const NET_PATH: i32 = 473;
const NET_SERVICE: i32 = 474;
const NET_ADMIN: i32 = 475;
const NET_GUIDE: i32 = 476;
const NET_CHECK_SERVICE: i32 = 477;
const NET_CHECK_ADMIN: i32 = 478;
const NET_ALLOW: i32 = 479;
const NET_REVOKE: i32 = 480;
const NET_BACK: i32 = 481;
const NET_RETRY: i32 = 482;
const NET_ISSUE: i32 = 483;
const CODEX_ONLY: i32 = 456;
const DASHBOARD_ACCESS: i32 = 457;
const WEB_OPEN: i32 = 458;
const DASHBOARD_SYNC: i32 = 459;
const APPLY_CODEX: i32 = 460;
const TO_PERSONAL: i32 = 461;
const PERSONAL_STATE: i32 = 462;
const ISSUE_LINK: i32 = 463;
const PRIMARY: i32 = 120;
const NEXT_STEP: i32 = 121;
const TO_SETUP: i32 = 122;
const TO_APPS: i32 = 123;
const ADD_PROFILE: i32 = 124;
const TO_SAVED: i32 = 125;
const ADD_SAVED: i32 = 126;
const APP_STATE: i32 = 127;
const RESUME_SETUP: i32 = 228;
const PREP_TARGET: i32 = 229;
const PREP_INFO: i32 = 230;
const PREP_INSTALL: i32 = 231;
const EDIT_TARGET: i32 = 232;
const RECHECK: i32 = 233;
const REFRESH_PODS: i32 = 234;
const TO_ISSUE: i32 = 235;
const TO_ACCESS: i32 = 236;
const TO_MAINT: i32 = 237;
const TO_NEW: i32 = 238;
const CHANGE_SERVER: i32 = 239;
const POD_NAME: i32 = 240;
const INSTALL_IMAGE: i32 = 241;
const SSH_CONNECT: i32 = 245;
const REFRESH_NEW: i32 = 246;
const UPDATE_ISSUER: i32 = 247;
const POD_CAPTION: i32 = 424;
const BACK_NEW: i32 = 242;
const BACK_ACCESS: i32 = 243;
const BACK_MAINT: i32 = 244;
const ISSUE_PORT: i32 = 321;
const BACK_ISSUE: i32 = 322;
const REMOTE_FILE: i32 = 323;
const DOWNLOAD: i32 = 324;
const ISSUE_MORE: i32 = 325;

enum Next {
    Quick(Box<quick::ResultPage>),
    ModelGroup(models::Snapshot),
    PodSummary(String),
    ToolReady,
    Stay,
    Home,
    Checked(setup::Target, crate::bootstrap::Readiness),
    IssuerUpdated(setup::Target, crate::bootstrap::Readiness),
    Pods(Result<Vec<crate::ssh::Pod>>, String),
    PodChanged(crate::ssh::Pod, Action, Option<crate::ssh::Deployment>),
    Network(Box<Result<crate::network::Report>>),
    PodDeleted(Result<crate::ssh::Deleted>),
    DeleteRechecked(Vec<crate::ssh::Pod>, String),
    Issued(setup::SavedFile),
    Downloaded(PathBuf),
}
type Completion = Result<(String, Next)>;
static RESULT: Mutex<Option<(Completion, desktop::View)>> = Mutex::new(None);

fn enable(h: HWND, id: i32, enabled: bool) {
    unsafe {
        EnableWindow(item(h, id), enabled as i32);
    }
}
fn feedback(h: HWND, message: &str, error: bool) {
    FAILED.store(error, Ordering::Relaxed);
    let title = if error {
        t("확인 필요", "Needs attention")
    } else if BUSY.load(Ordering::Relaxed) {
        t("진행 중", "In progress")
    } else {
        t("안내", "Details")
    };
    set(h, NOTICE, title);
    set(h, OUTPUT, message);
    unsafe {
        InvalidateRect(item(h, NOTICE), null(), 1);
    }
}

fn primary_action(state: Status, applied: bool) -> (i32, &'static str, &'static str) {
    use Status::*;
    match state {
        Rejected => (
            ADD_PROFILE,
            t("새 연결 가져오기", "Import new profile"),
            t(
                "장치 권한을 확인하세요. 권한이 취소됐다면 새 연결 파일을 요청하세요.",
                "Check device access. If it was revoked, request a new file.",
            ),
        ),
        RestoreFailed => (
            RESTORE,
            t("복원 다시 시도", "Retry restore"),
            t(
                "앱 설정이 변경되어 자동 복원에 실패했습니다. 변경된 설정을 확인하세요.",
                "Automatic restore failed. Review local app changes first.",
            ),
        ),
        InvalidBridge => (
            ADD_PROFILE,
            t("연결 파일 가져오기", "Import profile"),
            local_bridge::guidance(state, applied),
        ),
        RuntimeFailed | SettingsUnavailable | BindFailed => (
            RECONNECT,
            t("브리지 다시 연결", "Reconnect Bridge"),
            local_bridge::guidance(state, applied),
        ),
        issue if issue.local_failure() && applied => (
            RESTORE,
            t("기존 설정 복원", "Restore settings"),
            local_bridge::guidance(issue, true),
        ),
        issue if issue.local_failure() => (
            TO_PERSONAL,
            t("Codex 연결 설정", "Connect Codex"),
            local_bridge::guidance(issue, false),
        ),
        Stopped | Unconfigured => (
            RECONNECT,
            t("브리지 시작", "Start Bridge"),
            t(
                "브리지를 시작해 저장된 서버에 연결하세요.",
                "Start Bridge to connect to the saved server.",
            ),
        ),
        Offline | Warning | Restored | Retry => (
            RECONNECT,
            t("다시 연결", "Reconnect"),
            t(
                "서버가 응답하지 않습니다. 네트워크와 Pod 실행 상태를 확인하세요.",
                "Check the network and whether the Pod is running.",
            ),
        ),
        Checking => (
            RECONNECT,
            t("연결 확인 중", "Checking…"),
            t(
                "서버 응답과 장치 권한을 확인하고 있습니다.",
                "Checking server availability and device access.",
            ),
        ),
        _ if !applied => (
            APPLY_CODEX,
            t("Codex만 연결", "Connect Codex"),
            t(
                "이 PC에서 Codex를 연결하세요. Claude는 앱별 설정에서 추가할 수 있습니다.",
                "Connect Codex here. Add Claude from App settings.",
            ),
        ),
        _ => (
            RECONNECT,
            t("다시 연결", "Reconnect"),
            t(
                "연결 설정이 적용되었습니다. 앱별 설정에서 필요한 앱을 다시 여세요.",
                "Settings applied. Open Apps to restart the clients you need.",
            ),
        ),
    }
}
fn status_line(h: HWND) {
    let view = desktop::current();
    let state = view.state;
    let applied = view.applied;
    let profile = view.account.as_ref();
    let access = profile.is_some_and(|p| p.web.is_some());
    enable(h, ADMIN_OPEN, access);
    enable(h, ADMIN_COPY, access);
    set(
        h,
        135,
        if access {
            t(
                "이 기기에서 원본 웹을 열어 계정과 모델을 변경할 수 있습니다.",
                "This device can open the dashboard to edit accounts and models.",
            )
        } else {
            t(
                "활성 연결에 웹 편집 권한이 없습니다.",
                "The active profile has no web access.",
            )
        },
    );
    let active = profile.is_some();
    let ready = matches!(state, Status::Online | Status::Ready);
    enable(h, WEB_OPEN, access);
    enable(h, DASHBOARD_SYNC, active && ready);
    set(
        h,
        DASHBOARD_ACCESS,
        if access {
            t(
                "이 기기에서 계정과 모델을 편집할 수 있습니다.",
                "Use this device's web access.",
            )
        } else {
            t(
                "웹 포트와 웹 편집 권한이 있는 연결이 필요합니다.",
                "A profile with an web port and web access is required.",
            )
        },
    );
    enable(h, APPLY_CODEX, active && !applied);
    set(
        h,
        PERSONAL_STATE,
        if !active {
            t(
                "‘이 PC’에서 연결 파일을 가져오세요.",
                "Import a profile in Connection.",
            )
        } else if state.local_failure() {
            local_bridge::guidance(state, applied)
        } else if !ready {
            t(
                "앱별 설정에서 브리지와 서버 연결을 확인하세요.",
                "Check Bridge and the server in Apps.",
            )
        } else if !applied {
            t(
                "설정은 이 PC의 Codex에만 적용됩니다.",
                "Apply the gateway to Codex on this PC.",
            )
        } else {
            t(
                "연결 설정 적용됨 · 새 세션에서 확인하세요.",
                "Connected. Check a new session.",
            )
        },
    );
    set(
        h,
        STATE,
        if active {
            describe(state)
        } else {
            t("연결 전", "Not connected")
        },
    );
    enable(h, RESTORE, applied);
    for id in [APPLY, RECONNECT, SYNC, COMPRESS] {
        enable(h, id, active);
    }
    set(
        h,
        APP_STATE,
        if state.local_failure() {
            local_bridge::guidance(state, applied)
        } else if applied {
            t(
                "앱에 적용됨 · 복원하면 기존 앱 설정으로 돌아갑니다.",
                "Applied. Restore to return to the original settings.",
            )
        } else if active {
            t(
                "저장된 연결을 앱에 적용할 수 있습니다.",
                "Apply your saved connection to your apps.",
            )
        } else {
            t(
                "이 PC에서 장치 파일을 먼저 가져오세요.",
                "Import a device file in Connection first.",
            )
        },
    );
    if let Some(p) = profile {
        set(
            h,
            SUMMARY,
            &format!(
                "{}    ·    {}\r\n127.0.0.1:{}    ·    {}",
                p.name,
                p.url,
                p.port,
                if p.mode == "forward" {
                    t("앱 인증 전달", "App authentication")
                } else {
                    t("서버 인증", "Server authentication")
                }
            ),
        );
        let (_, label, guide) = primary_action(state, applied);
        set(h, PRIMARY, label);
        set(h, NEXT_STEP, guide);
        enable(h, PRIMARY, state != Status::Checking);
    } else if PAGE.load(Ordering::Relaxed) == DASH {
        show_page(h, CONNECT);
    }
}

fn refresh(h: HWND) {
    status_line(h);
    let view = desktop::current();
    let active = view.account.as_ref();
    let saved = !view.saved.is_empty();
    for id in [REMOVE, ACTIVATE, PROFILES] {
        enable(h, id, saved);
    }
    check(h, COMPRESS, active.is_some_and(|p| p.compression));
    check(h, STARTUP, starts_on_login());
    unsafe {
        let combo = item(h, PROFILES);
        SendMessageW(combo, CB_RESETCONTENT, 0, 0);
        let mut index = 0;
        for name in &view.saved {
            let position = SendMessageW(combo, CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
            if active.is_some_and(|p| &p.name == name) {
                index = position as usize;
            }
        }
        SendMessageW(combo, CB_SETCURSEL, index, 0);
    }
}

fn show_page(h: HWND, requested: i32) {
    let page = match requested {
        LOCAL if desktop::current().account.is_some() => DASH,
        LOCAL => CONNECT,
        other => other,
    };
    let previous = PAGE.load(Ordering::Relaxed);
    if previous != page {
        if previous == DASH {
            set(h, LIVE_MODEL, "");
        }
        if matches!(previous, NETWORK_PAGE | OUTBOUND_PAGE)
            && !matches!(page, NETWORK_PAGE | OUTBOUND_PAGE)
        {
            lan::clear();
        }
        if previous == DELETE_PAGE || page == DELETE_PAGE {
            set(h, DELETE_NAME, "");
            enable(h, DELETE_CONFIRM, false);
        }
        if previous == CONNECT {
            set(h, PASSWORD, "");
        }
        if previous == ISSUE_PAGE {
            set(h, ISSUE_PASS, "");
            check(h, ISSUE_ADMIN, false);
        }
        if previous == ACCESS {
            set(h, CALLBACK, "");
        }
        if previous == SHARED_PAGE {
            set(h, SHARED_KEY, "");
        }
        if previous == OUTBOUND_PAGE {
            lan::ca::clear();
            set(h, PROXY_URL, "");
        }
    }
    if page == CLIENTS && previous != CLIENTS {
        pc::populate(h, vec![]);
    }
    if page == APPS && previous != APPS {
        check(h, INCLUDE_CLAUDE, desktop::current().claude);
    }
    if previous != page && (previous == MODEL_EDITOR || page == MODEL_EDITOR) {
        models::render(h, None);
    }
    layout::present(h, page);
    let hint = match page {
        POD_HUB if setup::legacy_control() => t(
            "이전 Linux 도구를 사용 중입니다. ‘도구 갱신’으로 해당 계정의 cavectl만 업데이트하세요.",
            "Choose Update tool to replace only the current login's older cavectl.",
        ),
        POD_HUB => t(
            "개인 Pod에서만 로그인하세요. 이 Pod에 등록된 기기들이 계정을 사용할 수 있습니다.",
            "Sign in only to a personal Pod. Its registered devices may use the account.",
        ),
        SHARED_PAGE => t(
            "같은 모델 API 주소를 각 Pod에 등록합니다. 키가 필요한 경우 해당 사용자에게 발급된 키를 입력하세요.",
            "Register the same endpoint in each Pod. Use each person's own key when required.",
        ),
        CONNECT => t(
            "처음 사용한다면 연결할 앱을 설치해 한 번 실행하세요. 서버를 직접 운영할 때만 서버 준비가 필요합니다.",
            "Install and open your apps once. Use SSH setup if you need a server.",
        ),
        REMOTE => t(
            "서버의 호스트 키는 Windows OpenSSH에서 미리 확인하고 등록해 주세요. 연결 확인은 서버를 변경하지 않습니다.",
            "Verify and register the host key first in Windows OpenSSH. This check is read-only.",
        ),
        PERSONAL => t(
            "내 기본 모델과 자동 동기화를 선택할 수 있습니다. 원본 웹은 제어창을 닫으면 종료됩니다.",
            "After saving, sync each PC's catalog. Closing Control Room ends dashboard access.",
        ),
        PREPARE => setup::prep_hint(),
        NETWORK_PAGE => lan::hint(),
        OUTBOUND_PAGE => t(
            "이 Pod의 DNS와 HTTPS 전달만 관리합니다. 이 PC의 접속 권한은 별도입니다.",
            "Only manages this Pod's outbound DNS and HTTPS. PC access is separate.",
        ),
        DELETE_PAGE => t(
            "이 PC의 연결 프로필과 앱 설정은 유지됩니다. 다른 Pod와 공유 이미지는 변경하지 않습니다.",
            "Local profiles, app settings, other Pods and shared images will be kept.",
        ),
        PODS if setup::count().is_some_and(|n| n >= setup::MAX_PODS) => t(
            "이 SSH 계정에는 서버가 5개 있습니다. 계정당 최대 5개까지 설치할 수 있습니다.",
            "This SSH account has reached the limit of five servers.",
        ),
        PODS => t(
            "이 SSH 계정의 Caveman v2 서버만 표시됩니다. 다른 계정으로 만든 서버는 해당 계정으로 접속하세요.",
            "Only this login's Caveman v2 Pods are listed. Sign in as the owner to see a different account's servers.",
        ),
        NEW_POD if setup::count() == Some(0) => t(
            "OpenCodex · Caveman · Codex CLI를 함께 준비합니다. 웹 화면이 필요하면 웹 자동을 선택하세요.",
            "Check the name and LAN IP. A free gateway port is selected automatically. The dashboard is off by default.",
        ),
        NEW_POD => t(
            "Pod 이름은 소문자로 시작하고 소문자, 숫자, 하이픈으로 31자까지 입력하세요. 기본 이미지는 ZIP에 포함됩니다.",
            "Start the name with a lowercase letter. Use up to 31 lowercase letters, digits or hyphens. The default image is bundled.",
        ),
        ISSUE_PAGE => setup::issue_hint(h),
        ACCESS => t(
            "장치 권한 취소는 이 서버를 사용하는 해당 장치의 접근을 차단합니다.",
            "Revoking access prevents that device from using this server.",
        ),
        MAINTENANCE => t(
            "현재 연결을 유지하고 교체 후 확인합니다. 백업 당시 설정은 전체 복원에서만 적용합니다.",
            "Keep and verify current connections. Only full restore reverts settings to the backup.",
        ),
        SAVED => t(
            "연결 파일을 가져온 뒤 목록에서 선택해 전환할 수 있습니다.",
            "After importing a profile, select it here to switch servers.",
        ),
        CLIENTS => t(
            "원격 PC에는 별도 기기를 등록합니다. 이 PC의 로그인과 웹 편집 권한은 복사하지 않습니다.",
            "Use your login on the destination. The new PC receives its own non-admin device access.",
        ),
        _ => t(
            "제어창을 닫아도 실행 중인 브리지는 연결을 유지합니다.",
            "Closing Control Room leaves a running Bridge connected.",
        ),
    };
    feedback(h, hint, false);
}

fn choose(h: HWND) {
    let mut path = [0u16; 32768];
    let filter = wide(t(
        "연결 파일\0*.caveconn\0모든 파일\0*.*\0",
        "Connection files\0*.caveconn\0All files\0*.*\0",
    ));
    let mut open = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrFilter: filter.as_ptr(),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut open) } != 0 {
        unsafe {
            SetWindowTextW(item(h, PATH), path.as_ptr());
            SetFocus(item(h, PASSWORD));
        }
    }
}

fn task(h: HWND, heading: &str, work: impl FnOnce() -> Completion + Send + 'static) {
    if BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    desktop::invalidate();
    feedback(h, heading, false);
    let addr = h as usize;
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            if (1..8000).contains(&GetDlgCtrlID(child))
                && GetDlgCtrlID(child) != OUTPUT
                && IsWindowEnabled(child) != 0
            {
                SetPropW(child, wide("Caveman.Enabled").as_ptr(), 1 as _);
                EnableWindow(child, 0);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    std::thread::spawn(move || {
        let result = work();
        let view = desktop::View::read();
        *RESULT.lock().unwrap() = Some((result, view));
        unsafe {
            PostMessageW(addr as HWND, FINISHED, 0, 0);
        }
    });
}
fn job(h: HWND, work: impl FnOnce() -> Result<String> + Send + 'static) {
    task(h, t("처리 중입니다.", "Working…"), move || {
        Ok((work()?, Next::Stay))
    });
}
fn finished(h: HWND) {
    let Some((result, view)) = RESULT.lock().unwrap().take() else {
        return;
    };
    desktop::replace(view);
    BUSY.store(false, Ordering::Relaxed);
    unsafe {
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            if !RemovePropW(child, wide("Caveman.Enabled").as_ptr()).is_null() {
                EnableWindow(child, 1);
            }
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
    refresh(h);
    match result {
        Ok((notice, step)) => {
            match step {
                Next::Quick(outcome) => quick::present(h, *outcome),
                Next::ModelGroup(snapshot) => models::render(h, Some(snapshot)),
                Next::PodSummary(value) => set(h, HUB_STATE, &value),
                Next::ToolReady => {
                    setup::control_updated();
                    pod::prepare(h);
                }
                Next::Stay => {}
                Next::Home => show_page(h, LOCAL),
                Next::Checked(target, state) => setup::inspected(h, target, state),
                Next::IssuerUpdated(target, state) => setup::issuer_updated(h, target, state),
                Next::Pods(result, prev) => setup::listed(h, result, &prev),
                Next::PodChanged(pod, action, deployment) => {
                    let inspect = lan::after_install(action, &pod);
                    setup::pod_result(h, pod, action);
                    if inspect && let Err(e) = lan::check_now(h, action == Action::Install) {
                        feedback(h, &e.to_string(), true);
                    }
                    if let Some(result) = deployment {
                        lan::remember_deployment(result);
                    }
                }
                Next::Network(report) => lan::finished_check(h, *report),
                Next::PodDeleted(result) => setup::deleted(h, result),
                Next::DeleteRechecked(rows, message) => {
                    setup::deletion_rechecked(h, rows, &message)
                }
                Next::Issued(file) => setup::issued(h, file),
                Next::Downloaded(path) => setup::downloaded(h, path),
            }
            if !notice.is_empty() {
                feedback(h, &notice, false);
            }
        }
        Err(e) => feedback(h, &e.to_string(), true),
    }
}
fn apply_active(codex_only: bool) -> Result<String> {
    let mut p = client::load().context(t(
        "활성 프로필을 읽지 못했습니다. 저장된 연결과 Windows 자격 증명을 확인하세요.",
        "Cannot read the active profile. Check saved connections and Windows credentials.",
    ))?;
    reconnect()?;
    let models = client::sync(&p).context(t(
        "모델 목록 동기화에 실패했습니다. 서버 연결과 장치 권한을 확인하세요.",
        "Model sync failed. Check the server connection and this device's access.",
    ))?;
    local_bridge::wait(&mut p)?;
    if codex_only {
        if let Err(e) = client::apply_codex(&p) {
            let reason = e.to_string();
            let hint = if reason.contains("TOML")
                || reason.contains("parse Codex settings")
                || reason.contains("Expected a table")
            {
                t(
                    "Codex 설정 파일의 TOML 형식을 확인하세요. 기존 파일은 변경하지 않았습니다.",
                    "Check the TOML syntax in Codex config.toml. The original file is unchanged.",
                )
            } else if reason.contains("linked settings") {
                t(
                    "Codex 설정이 링크된 파일이어서 변경하지 않았습니다. 실제 설정 파일 위치를 확인하세요.",
                    "Linked Codex settings were left unchanged. Check the config file location.",
                )
            } else if reason.contains("changed") || reason.contains("Restore") {
                t(
                    "설정이나 프로필이 변경됐습니다. 기존 연결을 확인한 뒤 다시 적용하세요.",
                    "The profile or settings changed. Check the active connection before retrying.",
                )
            } else {
                t(
                    "Codex 설정을 적용하지 못했습니다. 설정 폴더 접근 권한과 파일 잠금을 확인하세요.",
                    "Could not apply Codex settings. Check permissions and file locks.",
                )
            };
            anyhow::bail!("127.0.0.1:{} · {hint}", p.port);
        }
    } else {
        client::apply(&p)?;
    }
    reconnect()?;
    let apps = if codex_only {
        "Codex"
    } else {
        "Codex · Claude"
    };
    Ok(format!(
        "{apps} {}  ·  {models} {}",
        t("연결 완료", "connected"),
        t("개 모델", "models")
    ))
}

fn switch(codex_only: bool, operation: impl FnOnce() -> Result<client::Profile>) -> Result<String> {
    // A missing CLI or broken package must not disconnect a working profile.
    win_cli::prepare()?;
    switch_prepared(codex_only, operation)
}
fn switch_prepared(
    codex_only: bool,
    operation: impl FnOnce() -> Result<client::Profile>,
) -> Result<String> {
    let previous = if client::is_applied()? {
        Some((client::load()?, client::managed_codex_only()?))
    } else {
        None
    };
    client::restore()?;
    // Each profile has its own catalog. A failed switch can reuse the old one even offline.
    let outcome = operation().and_then(|_| apply_active(codex_only));
    if outcome.is_err()
        && let Some((p, was_codex_only)) = previous
    {
        client::restore()?;
        let live = client::activate(&p.name)?;
        ensure!(
            live.key == p.key && live.local_key == p.local_key && live.url == p.url,
            "Active device changed"
        );
        if was_codex_only {
            client::apply_codex(&live)?;
        } else {
            client::apply(&live)?;
        }
        reconnect()?;
    }
    outcome
}

fn wsl_program() -> Result<Command> {
    let mut directory = [0u16; 1024];
    let len =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    ensure!(
        len > 0 && len < directory.len(),
        "Windows system directory unavailable"
    );
    let path = PathBuf::from(OsString::from_wide(&directory[..len])).join("wsl.exe");
    let mut cmd = Command::new(path);
    cmd.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    Ok(cmd)
}

fn scan() -> Result<String> {
    let output = wsl_program()?.args(["--list", "--quiet"]).output()?;
    ensure!(
        output.status.success(),
        "{}",
        t("WSL을 확인하세요.", "Check your WSL installation.")
    );
    let list = if output.stdout.contains(&0) {
        String::from_utf16_lossy(
            &output
                .stdout
                .as_chunks::<2>()
                .0
                .iter()
                .map(|x| u16::from_le_bytes([x[0], x[1]]))
                .collect::<Vec<_>>(),
        )
    } else {
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let names: Vec<_> = list
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .collect();
    ensure!(
        !names.is_empty(),
        "{}",
        t("WSL 배포판이 없습니다.", "No WSL distributions found.")
    );
    let n = names.len();
    *DISTROS.lock().unwrap_or_else(|e| e.into_inner()) = names;
    Ok(format!(
        "{n} {}",
        t(
            "개 배포판을 찾았습니다. 목록에서 선택하세요.",
            "distributions found. Select one from the list."
        )
    ))
}

fn administer(h: HWND, action: Action, full_restore: bool) -> Result<()> {
    use Action::*;
    let target = setup::selected(h)?;
    let name = if action == Install {
        ensure!(
            setup::count().is_some_and(|n| n < setup::MAX_PODS),
            "{}",
            t(
                "서버 목록을 확인하세요. 계정당 최대 5개까지 설치할 수 있습니다.",
                "Check the Pod list. Each account can have up to five Pods."
            )
        );
        let name = text(h, POD_NAME).trim().to_owned();
        ensure!(
            admin::pod(&name),
            "{}",
            t(
                "Pod 이름은 소문자로 시작해 소문자·숫자·하이픈으로 31자 이내로 입력하세요. 마지막에 하이픈은 쓸 수 없습니다.",
                "Use 1–31 lowercase letters, digits or hyphens. Start with a letter and do not end with a hyphen."
            )
        );
        ensure!(
            !setup::exists(&name),
            "{}",
            t(
                "이미 등록된 이름입니다. 목록에서 서버를 선택하거나 새 이름을 입력하세요.",
                "A Pod with that name already exists. Select it from the list or choose a new name."
            )
        );
        ensure!(
            text(h, BIND)
                .parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| ip.is_private()),
            "{}",
            t(
                "이 서버에 할당된 사설 LAN IPv4 주소를 입력하세요.",
                "Enter a private LAN IPv4 address assigned to this server."
            )
        );
        name
    } else {
        setup::name(h)
    };
    let bundled = action == Install && text(h, INSTALL_IMAGE).trim().is_empty();
    let value = match action {
        Install if bundled => crate::image::TAG.into(),
        Install => text(h, INSTALL_IMAGE),
        Update => text(h, IMAGE).trim().to_owned(),
        HostUpdate => text(h, VERSION),
        Revoke => text(h, DEVICE),
        _ => text(h, IMAGE),
    };
    let mut command = admin::command(action, &name, &text(h, BIND), &value, checked(h, FORWARD))
        .context(t(
            "Pod 이름, 사설 IP, 이미지:태그, 장치 ID 또는 CLI 버전(x.y.z)을 확인하세요.",
            "Check Pod name, private IP, image:tag, device ID or CLI version (x.y.z).",
        ))?;
    let latest = action == Update && value.is_empty();
    let update_controller =
        (matches!(action, Install | Start) || latest) && setup::legacy_control();
    let deployment = if matches!(action, Update | Rollback) {
        let selected = setup::current(h)
            .filter(|p| {
                p.name == name
                    && p.active
                    && p.fingerprint.as_deref().is_some_and(admin::fingerprint)
            })
            .context(t(
                "Pod 목록을 갱신하고 실행 중인 Pod를 선택하세요.",
                "Refresh the list and choose a running Pod.",
            ))?;
        if action == Rollback && !full_restore {
            command.push_str(" --image-only");
        }
        Some(selected)
    } else {
        None
    };
    if action == Install {
        command.push_str(&setup::port_args(h)?);
    }
    let mut secret = Zeroizing::new(String::new());
    if action == Callback {
        secret = Zeroizing::new(text(h, CALLBACK));
        set(h, CALLBACK, "");
        ensure!(
            (secret.starts_with("http://localhost:1455/auth/callback?")
                || secret.starts_with("http://127.0.0.1:1455/auth/callback?"))
                && !secret.contains(['\r', '\n']),
            "{}",
            t(
                "localhost 또는 127.0.0.1의 1455 포트로 돌아온 전체 콜백 주소를 입력하세요.",
                "Enter the full local callback at localhost or 127.0.0.1 on port 1455."
            )
        );
    }
    if action == Install && !confirm(h, &setup::install_confirmation(h, &target, &name)) {
        return Ok(());
    }
    let setup::Target { host, owner } = target;
    if !matches!(action, Install | List | Status | HostStatus | Devices) {
        let explanation = match action {
            Start if update_controller => t(
                "이 계정의 설치 기록을 확인하고 설치 도구 cavectl을 먼저 갱신합니다. 기존 Pod의 서비스가 생성되지 않았다면 호환 설정으로 복구하고 시작합니다. 주소와 저장된 데이터는 유지됩니다.",
                "Verify this account’s installation receipt and update cavectl. Recreate a missing service from the verified registration before starting it. Addresses and data are preserved.",
            ),
            Start
                if setup::current(h)
                    .is_some_and(|pod| pod.inactive == Some(crate::ssh::Inactive::Missing)) =>
            {
                t(
                    "등록된 설정을 확인한 뒤 누락된 서비스를 다시 만들고 시작합니다. 주소와 저장된 데이터는 유지됩니다.",
                    "Rebuild the missing service from the verified registration and start it. Addresses and data are preserved.",
                )
            }
            HostUpdate => t(
                "Linux 호스트의 기존 Codex CLI를 변경합니다. Windows 앱과 Pod에는 영향이 없습니다.",
                "Changes the existing Codex CLI on the Linux host. Windows apps and the Pod are unaffected.",
            ),
            Rollback if full_restore => t(
                "이미지와 데이터를 백업 시점으로 되돌릴까요? 그 뒤 추가한 로컬 모델, 계정, 원격 기기와 설정 변경이 사라지거나 예전 로그인이 복구될 수 있습니다. 현재 연결을 유지하려면 취소 후 ‘이전 이미지로 전환’을 선택하세요.",
                "Restore the backed-up image and data? Later model, account and remote device changes may be lost, and older credentials may return. Cancel and choose Previous image to keep current connections.",
            ),
            Rollback => t(
                "현재 계정과 로컬 모델 설정을 유지하며 이전 이미지로 전환할까요? 연결 설정을 확인할 수 없으면 지금 이미지와 상태를 자동 복구합니다. 잠시 접속이 중단됩니다.",
                "Switch to the previous image while keeping current accounts and model connections? If verification fails, the current image and data will be recovered. Expect a brief interruption.",
            ),
            Update if latest => t(
                "서버에서 npm 최신 안정 버전을 다시 확인합니다. 변경이 있으면 새 이미지를 빌드하고, 요청이 끝난 뒤 백업하고 이 Pod만 재시작합니다. 기존 계정과 모델 연결을 확인할 수 없으면 이전 상태로 복구합니다.",
                "Check npm again for stable releases. If needed, build an image, wait for requests, back up and restart only this Pod. Restore the previous state if account or model connection checks fail.",
            ),
            Update => t(
                "요청이 끝나면 백업 후 이 Pod만 재시작합니다. 계정과 로컬 모델 설정을 유지하고, 연결 설정을 확인할 수 없으면 이전 상태로 복구합니다. 새 이미지에서 이 Pod의 데이터와 인증 정보를 사용할 수 있으니 신뢰하는 이미지만 선택하세요.",
                "Wait for current requests, back up and restart this Pod. Restore the previous state if connection checks fail. Only use a trusted image because it has access to this Pod's data and credentials.",
            ),
            Stop | Restart => t(
                "이 Pod를 사용하는 다른 PC의 작업이 중단될 수 있습니다.",
                "This can interrupt work on every PC using this Pod.",
            ),
            Revoke => t(
                "해당 장치의 서버 접근 권한이 취소됩니다.",
                "This revokes the device’s server access.",
            ),
            Login | Callback => t(
                "이 서버의 계정 로그인을 진행합니다.",
                "Continue account login on this server.",
            ),
            _ => t(
                "선택한 서버의 Pod를 변경합니다.",
                "This will change the Pod on the selected server.",
            ),
        };
        let upgrade = if latest && update_controller {
            t(
                "\n이 SSH 계정의 설치 기록을 검증한 후 cavectl도 갱신합니다.",
                "\nThis also updates cavectl after verifying this SSH account's installation receipt.",
            )
        } else {
            ""
        };
        if !confirm(
            h,
            &format!("{host}   {owner}\n{command}\n\n{explanation}{upgrade}"),
        ) {
            return Ok(());
        }
    }
    let progress = if bundled {
        t(
            "서버 이미지 검증 및 전송 후 Pod를 시작합니다. 몇 분이 걸릴 수 있습니다.",
            "Verifying the image, uploading if needed and starting the Pod. This may take several minutes.",
        )
    } else if latest {
        t(
            "서버에서 npm 최신 안정 버전을 확인하고 있습니다. 이미지 빌드에는 몇 분이 걸릴 수 있습니다.",
            "Checking npm releases on the server. Building an image may take several minutes.",
        )
    } else {
        t(
            "서버 작업을 처리하고 있습니다.",
            "Running server operation.",
        )
    };
    task(h, progress, move || {
        if update_controller {
            crate::bootstrap::update_controller(&host, &owner)?;
            setup::control_updated();
        }
        if bundled {
            crate::image::load_image(&host, &owner)?;
        }
        if let Some(expected) = deployment {
            let (state, receipt) = crate::ssh::deploy(&host, &owner, &command, action, &expected)?;
            return Ok((
                String::new(),
                Next::PodChanged(state, action, Some(receipt)),
            ));
        }
        if matches!(action, Install | Status | Start | Stop | Restart) {
            let state = crate::ssh::pod_operation(&host, &owner, &command, action, &name)?;
            return Ok((String::new(), Next::PodChanged(state, action, None)));
        }
        let message = crate::ssh::run(&host, &owner, &command, action, secret)?;
        Ok((message, Next::Stay))
    });
    Ok(())
}

fn action(h: HWND, id: i32) -> Result<()> {
    if BUSY.load(Ordering::Relaxed) {
        return Ok(());
    }
    match id {
        PC_JOIN => pc::recovery::begin(h)?,
        QUICK_NEW | QUICK_EXISTING | QUICK_FIRST => quick::begin(h, id)?,
        POD_HUB | SHOW_COMPONENTS | HUB_CHECK | HUB_LOGIN | HUB_MAIN_LOGIN | HUB_DEVICE
        | HUB_POOL | HUB_LOGOUT | HUB_UPDATE | HUB_SHARED | HUB_TEST | HUB_UPGRADE
        | SHARED_TEST | SHARED_ADD | SHARED_BACK | SHARED_OPEN | HUB_BACK | SHARED_HTTP
        | SHARED_RESPONSES => pod::handle(h, id)?,
        LOCAL | SAVED | APPS | CLIENTS | PERSONAL => show_page(h, id),
        TO_MODELS => {
            show_page(h, MODEL_EDITOR);
            models::action(h, LOAD_MODELS)?;
        }
        MODEL_BACK => show_page(h, PERSONAL),
        LOAD_MODELS | MODEL_AUTO | MODEL_SAVE | MODEL_PUSH => models::action(h, id)?,
        TO_PERSONAL => show_page(h, PERSONAL),
        WEB_OPEN => open_admin(h, false)?,
        WINDOWS_CLI | WINDOWS_UPDATE => win_cli::action(h, id == WINDOWS_UPDATE)?,
        WINDOWS_LOGIN => {
            let owner = h as usize;
            job(h, move || oauth::windows_login(owner));
        }
        DASHBOARD_SYNC => job(h, || {
            let p = client::load()?;
            if !client::is_applied()? {
                let n = client::sync(&p)?;
                return Ok(format!(
                    "{} {n} · {}",
                    t("모델", "Models"),
                    t(
                        "목록만 갱신됨 · Codex 연결 전",
                        "Catalog only · Codex not connected"
                    )
                ));
            }
            let result = client::sync_now(&p).context(t(
                "설정 동기화에 실패했습니다. Pod 연결을 확인하세요.",
                "Check Pod connectivity.",
            ))?;
            ensure!(result == "applied", "{}", models::state(result));
            Ok(t(
                "설정과 목록을 확인했습니다. 새 Codex 세션에서 사용하세요.",
                "Settings and catalog verified. Use a new Codex session.",
            )
            .into())
        }),
        APPLY_CODEX => task(
            h,
            t("Codex에 연결 중입니다.", "Connecting Codex."),
            || {
                win_cli::prepare()?;
                Ok((apply_active(true)?, Next::Stay))
            },
        ),
        ADD_PROFILE | ADD_SAVED => show_page(h, CONNECT),
        TO_APPS => show_page(h, APPS),
        TO_SAVED => show_page(h, SAVED),
        PRIMARY => action(h, primary_action(status(), client::is_applied()?).0)?,
        TO_SETUP => show_page(h, REMOTE),
        AUTO_ADMIN => set(h, ADMIN_PORT, t("자동", "auto")),
        PORT_FALLBACK | DELETE_IMAGE => {}
        QUICK_CONNECT | TO_NETWORK | NET_BACK | NET_CHECK_SERVICE | NET_CHECK_ADMIN | NET_RETRY
        | NET_ISSUE | NET_ALLOW | NET_REVOKE | NET_EGRESS | NET_LIVE | OUT_ALLOW | OUT_REVOKE
        | OUT_BACK | OUT_RETRY | OUT_AUTO | OUT_AUTO_STOP | PROXY_SAVE | PROXY_UNDO | CA_PICK
        | CA_CLEAR | CA_APPLY | CA_ONLY | CA_REMOVE => lan::handle(h, id)?,
        LIVE_ACTIVE => live::active(h)?,
        UPDATE_ISSUER | ISSUE | ISSUE_PAGE | PODS | REMOTE | SSH_CONNECT | RESUME_SETUP
        | PREP_INSTALL | RECHECK | EDIT_TARGET | REFRESH_PODS | REFRESH_NEW | TO_ISSUE
        | TO_ACCESS | TO_MAINT | TO_NEW | CHANGE_SERVER | BACK_NEW | BACK_ISSUE | BACK_MAINT
        | BACK_ACCESS | DOWNLOAD | ISSUE_MORE | TO_DELETE | DELETE_CANCEL | DELETE_CONFIRM => {
            setup::handle(h, id)?
        }
        SCAN..=PC_DIRECT | PC_PROBE | PC_LOGIN => pc::action(h, id)?,
        RELEASES => open_browser(
            h,
            "https://github.com/CodeKi0303/caveman-opencodex-stack/releases",
        )?,
        LANG => {
            toggle_language()?;
            let mut form = Form {
                h,
                normal: unsafe { SendMessageW(item(h, LANG), WM_GETFONT, 0, 0) } as _,
                heading: unsafe { SendMessageW(item(h, STATE), WM_GETFONT, 0, 0) } as _,
                title: unsafe { SendMessageW(item(h, TITLE), WM_GETFONT, 0, 0) } as _,
                page: 0,
            };
            // Build updates captions in place so typed fields and selections survive.
            form.build();
            setup::refresh_labels(h);
            show_page(h, PAGE.load(Ordering::Relaxed));
            status_line(h);
            let _ = send(RELOAD);
        }
        PICK => choose(h),
        ADMIN_OPEN | ADMIN_COPY => open_admin(h, id == ADMIN_COPY)?,
        IMPORT | ACTIVATE => {
            let name = text(h, PROFILES);
            if id == ACTIVATE {
                ensure!(
                    !name.is_empty(),
                    "{}",
                    t("서버를 선택하세요.", "Select a profile.")
                );
            }
            let path = PathBuf::from(text(h, PATH));
            if id == IMPORT {
                ensure!(
                    !path.as_os_str().is_empty(),
                    "{}",
                    t("파일을 선택하세요.", "Choose a file.")
                );
            }
            if id == ACTIVATE
                && client::is_applied()?
                && !confirm(
                    h,
                    t(
                        "현재 설정을 복원한 뒤 선택한 앱을 새 서버로 연결할까요?",
                        "Restore current settings and switch the selected apps?",
                    ),
                )
            {
                return Ok(());
            }
            let password = Zeroizing::new(text(h, PASSWORD));
            if id == IMPORT {
                ensure!(
                    path.is_file(),
                    "{}",
                    t(
                        "이 PC의 연결 파일을 선택하세요.",
                        "Select a local connection file."
                    )
                );
            }
            set(h, PASSWORD, "");
            let owner = h as usize;
            let codex_only = if id == IMPORT {
                checked(h, CODEX_ONLY)
            } else {
                !client::is_applied()? || client::managed_codex_only()?
            };
            task(
                h,
                t(
                    "장치 확인, 모델 동기화 및 앱 설정 적용 중입니다.",
                    "Checking device, syncing models and applying settings.",
                ),
                move || {
                    let mut imported = false;
                    let mut encrypted = Zeroizing::new(Vec::new());
                    let approved = if id == IMPORT {
                        use std::io::Read;
                        std::fs::File::open(&path)?
                            .take(128 * 1024 + 1)
                            .read_to_end(&mut encrypted)?;
                        let (device, server, forward) =
                            client::inspect_import(&encrypted, &password).map_err(|_| {
                                anyhow::anyhow!(t(
                                    "파일 암호 또는 연결 파일을 확인하세요.",
                                    "Check the file and password."
                                ))
                            })?;
                        ensure!(
                            !client::profiles()?
                                .iter()
                                .any(|p| p.eq_ignore_ascii_case(&device)),
                            "{}",
                            t(
                                "이미 등록된 기기입니다. 저장된 연결에서 선택하세요.",
                                "Select this existing device under Saved connections."
                            )
                        );
                        let warning = if forward {
                            t(
                                "이 서버는 Codex 계정 인증 정보를 전달받습니다. 신뢰하는 서버인지 확인하세요.",
                                "This server receives Codex credentials. Continue only if you trust it.",
                            )
                        } else {
                            t(
                                "이 서버에 등록된 계정을 사용합니다.",
                                "Use the account registered on this Pod.",
                            )
                        };
                        let scope = if codex_only {
                            "Codex"
                        } else {
                            "Codex · Claude"
                        };
                        let label = t(
                            "Codex CLI가 없으면 설치하고 이 PC를 연결할까요? 기존 연결은 전환됩니다.",
                            "Install Codex CLI if needed and connect this PC? This replaces the current connection.",
                        );
                        if !confirm(
                            owner as HWND,
                            &format!("{server}\n{device}  ·  {scope}\n\n{warning}\n\n{label}"),
                        ) {
                            return Ok((
                                t(
                                    "취소했습니다. 연결과 앱 설정을 유지했습니다.",
                                    "Cancelled. Existing settings were kept.",
                                )
                                .into(),
                                Next::Stay,
                            ));
                        }
                        Some((device, server, forward))
                    } else {
                        None
                    };
                    let result = switch(codex_only, || {
                        if let Some((device, server, forward)) = approved {
                            client::import_checked(&encrypted, &password, |p| {
                                ensure!(
                                    p.name == device
                                        && p.url == server
                                        && (p.mode == "forward") == forward,
                                    "Connection changed"
                                );
                                Ok(())
                            })
                            .inspect(|_| imported = true)
                        } else {
                            client::activate(&name)
                        }
                    });
                    match result {
                        Ok(message) => Ok((quick::finish_login(owner, message), Next::Home)),
                        Err(e) => {
                            let reason = e.to_string();
                            if imported && codex_only {
                                let state = status();
                                let detail = if state.local_failure() {
                                    local_bridge::guidance(
                                        state,
                                        client::is_applied().unwrap_or(true),
                                    )
                                } else if reason.starts_with("127.0.0.1:") {
                                    reason.as_str()
                                } else {
                                    t(
                                        "서버 연결과 장치 권한을 확인하고 OpenCodex에서 다시 시도하세요.",
                                        "Check the server and device permissions, then retry in OpenCodex.",
                                    )
                                };
                                anyhow::bail!(
                                    "{} {}",
                                    t("프로필은 저장됐습니다.", "Profile saved."),
                                    detail
                                );
                            }
                            if imported {
                                anyhow::bail!(
                                    "{}",
                                    t(
                                        "프로필은 저장됐습니다. 서버 상태를 확인한 뒤 저장된 연결에서 해당 프로필을 다시 선택하세요.",
                                        "The profile was saved. Check the server and select the profile again under Profiles."
                                    )
                                );
                            }
                            match reason.as_str() {
                                "Incorrect password or damaged file"
                                | "Invalid connection file" => anyhow::bail!(
                                    "{}",
                                    t(
                                        "파일 암호 또는 연결 파일을 확인하세요.",
                                        "Check the password and connection file."
                                    )
                                ),
                                "Profile already exists" => anyhow::bail!(
                                    "{}",
                                    t(
                                        "이미 저장된 연결입니다. 저장된 연결에서 선택하세요.",
                                        "Already imported. Choose it under Profiles."
                                    )
                                ),
                                _ => Err(e),
                            }
                        }
                    }
                },
            );
        }
        REMOVE => {
            let name = text(h, PROFILES);
            ensure!(
                !name.is_empty(),
                "{}",
                t("서버를 선택하세요.", "Select a profile.")
            );
            if confirm(
                h,
                &format!(
                    "{name}\n\n{}",
                    t(
                        "이 PC에서만 장치 자격 증명을 삭제할까요? 서버 권한은 내 Pod에서 취소하세요.",
                        "Remove credentials on this PC? Revoke server access separately in My Pods."
                    )
                ),
            ) {
                job(h, move || {
                    if client::load().is_ok_and(|p| p.name == name) {
                        client::restore()?;
                    }
                    client::forget(&name)?;
                    let _ = send(RELOAD);
                    Ok(t("이 PC에서 삭제했습니다.", "Removed from this PC.").into())
                });
            }
        }
        COMPRESS => {
            client::set_compression(checked(h, COMPRESS))?;
            reconnect()?;
        }
        STARTUP => startup(checked(h, STARTUP))?,
        RECONNECT => {
            reconnect()?;
            set(
                h,
                OUTPUT,
                t("브리지 상태를 확인하고 있습니다.", "Checking Bridge…"),
            );
        }
        INCLUDE_CLAUDE => {}
        APPLY => {
            let include = checked(h, INCLUDE_CLAUDE);
            let info = if include {
                t(
                    "이 PC의 Codex와 감지된 Claude 앱을 연결할까요?",
                    "Connect Codex and detected Claude apps on this PC?",
                )
            } else {
                t(
                    "Codex만 연결할까요? 연결한 Claude 앱은 원래 설정으로 복원합니다.",
                    "Connect only Codex and restore managed Claude apps?",
                )
            };
            if confirm(h, info) {
                task(
                    h,
                    t("연결을 적용하고 있습니다.", "Applying app settings."),
                    move || {
                        win_cli::prepare()?;
                        Ok((apply_active(!include)?, Next::Home))
                    },
                );
            }
        }
        SYNC => action(h, DASHBOARD_SYNC)?,
        RESTORE => {
            if confirm(
                h,
                t(
                    "이 PC의 앱 설정을 복원하고 이 연결의 브리지를 중지할까요? 다른 기기와 등록 정보는 유지됩니다.",
                    "Restore this PC's apps and stop its verified Bridge? Registration and other devices stay unchanged.",
                ),
            ) {
                job(h, local_bridge::disconnect);
            }
        }
        RESTART => {
            let codex = checked(h, CODEX);
            let claude = checked(h, CLAUDE);
            ensure!(
                codex || claude,
                "{}",
                t("앱을 선택하세요.", "Select an app.")
            );
            if confirm(
                h,
                t(
                    "열린 작업을 먼저 저장하세요. Codex 데스크톱이 Windows에서 ChatGPT로 표시될 수 있습니다. 선택한 앱을 정상 종료한 뒤 다시 열까요?",
                    "Save your work first. Codex Desktop may appear as ChatGPT in Windows. Close and reopen the selected apps?",
                ),
            ) {
                job(h, move || restart::selected(codex, claude));
            }
        }
        RESTORE_SNAPSHOT => administer(h, Action::Rollback, true)?,
        _ => {
            if let Some(action) = ACTIONS.get(id.wrapping_sub(FIRST_ADMIN) as usize) {
                administer(h, *action, false)?;
            }
        }
    }
    Ok(())
}

unsafe extern "system" fn proc(h: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        surface::EVENT => surface::pump(h),
        surface::RENDER => surface::push(h, w != 0),
        surface::RESIZE => surface::resized(h),
        WM_SIZE if surface::active() => surface::resize(h),
        WM_GETMINMAXINFO if surface::active() && l != 0 => unsafe {
            let limits = &mut *(l as *mut MINMAXINFO);
            limits.ptMinTrackSize.x = scale(440);
            limits.ptMinTrackSize.y = scale(490);
        },
        WM_ERASEBKGND => return 1,
        WM_PAINT if surface::active() => surface::paint_host(h),
        WM_PAINT => layout::background(h),
        WM_DRAWITEM if l != 0 => {
            unsafe {
                let draw = &*(l as *const windows_sys::Win32::UI::Controls::DRAWITEMSTRUCT);
                if surface::active() && draw.CtlID >= 10000 {
                    surface::draw(draw);
                } else {
                    layout::draw(h, draw);
                }
            }
            return 1;
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => return layout::color(w as HDC, l as HWND),
        WM_COMMAND
            if surface::active() && (w >> 16) as u32 == BN_SETFOCUS && (w & 0xffff) >= 10000 =>
        {
            surface::keyboard_focus((w & 0xffff) as i32);
        }
        WM_COMMAND if surface::active() && (w >> 16) as u32 == EN_SETFOCUS => {
            surface::keyboard_focus((w & 0xffff) as i32);
        }
        WM_COMMAND if surface::active() && (w & 0xffff) >= 10000 && (w >> 16) == 0 => {
            surface::clicked(h, (w & 0xffff) as i32, l as HWND);
        }
        WM_COMMAND
            if surface::active()
                && ((w >> 16) as u32 == CBN_CLOSEUP
                    && matches!((w & 0xffff) as i32, DEST | PC_TARGET | CHOOSE_MODEL)
                    || (w >> 16) as u32 == EN_CHANGE
                        && matches!((w & 0xffff) as i32, PATH | PROXY_URL)) =>
        {
            surface::edited(h)
        }
        WM_COMMAND
            if (w & 0xffff) as i32 == PC_TARGET
                && matches!((w >> 16) as u32, CBN_EDITCHANGE | CBN_SELCHANGE)
                && !BUSY.load(Ordering::Relaxed) =>
        {
            surface::edited(h);
            feedback(
                h,
                t(
                    "선택한 대상의 상태를 확인한 후 작업하세요.",
                    "Check the selected PC before making changes.",
                ),
                false,
            );
        }
        WM_COMMAND
            if (w & 0xffff) as i32 == DEST
                && matches!((w >> 16) as u32, CBN_EDITCHANGE | CBN_SELCHANGE)
                && !BUSY.load(Ordering::Relaxed) =>
        {
            setup::address_changed(h);
            surface::edited(h);
        }
        WM_COMMAND
            if (w >> 16) as u32 == EN_CHANGE
                && (w & 0xffff) as i32 == DELETE_NAME
                && !BUSY.load(Ordering::Relaxed) =>
        {
            enable(h, DELETE_CONFIRM, setup::deletion_confirmed(h));
            surface::edited(h);
        }
        WM_COMMAND
            if (w >> 16) as u32 == EN_CHANGE
                && !BUSY.load(Ordering::Relaxed)
                && (w & 0xffff) as i32 == ISSUE_DEVICE =>
        {
            setup::suggest_path(h)
        }
        WM_COMMAND if (w >> 16) as u32 == EN_CHANGE && (w & 0xffff) as i32 == SHARED_URL => {
            set(h, SHARED_KEY, "");
        }
        WM_COMMAND if (w >> 16) as u32 == CBN_SELCHANGE && (w & 0xffff) as i32 == CHOOSE_MODEL => {
            models::selection(h);
            surface::edited(h);
        }
        WM_COMMAND if (w >> 16) as u32 == LBN_SELCHANGE && (w & 0xffff) as i32 == POD => {
            setup::update_selection(h);
            if let Some(pod) = setup::current(h) {
                feedback(h, &pod.label(), false);
            }
        }
        WM_COMMAND if surface::active() && (w >> 16) == 0 => {
            if (w & 0xffff) as i32 == IDCANCEL {
                surface::back(h);
            }
        }
        WM_COMMAND if (w >> 16) == 0 => {
            let id = (w & 0xffff) as i32;
            if id == IDCANCEL {
                unsafe {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                }
            } else if let Err(e) = action(h, id) {
                feedback(h, &e.to_string(), true);
                refresh(h);
            }
        }
        FINISHED => {
            let mut scanned = DISTROS.lock().unwrap_or_else(|e| e.into_inner());
            if !scanned.is_empty() {
                pc::populate(h, scanned.drain(..).collect());
            }
            drop(scanned);
            finished(h);
            surface::finished(h);
        }
        WM_TIMER if w == crate::clipboard::TIMER => crate::clipboard::clear(h),
        WM_TIMER if w == desktop::TIMER => desktop::schedule(h),
        desktop::CHANGED => desktop::deliver(h),
        quick::CHANGED => {
            if BUSY.load(Ordering::Relaxed)
                && oauth::phase() == 0
                && let Some(text) = quick::progress()
            {
                feedback(h, text, false);
                surface::push(h, true);
            }
        }
        oauth::CHANGED => {
            if BUSY.load(Ordering::Relaxed)
                && let Some(note) = oauth::progress()
            {
                feedback(h, note, false);
                surface::push(h, true);
            }
        }
        WM_CLOSE if BUSY.load(Ordering::Relaxed) && oauth::cancel(h as usize) => {}
        WM_CLOSE if BUSY.load(Ordering::Relaxed) => info(
            h,
            t(
                "작업을 마친 뒤 닫으세요.",
                "Wait for the current action to finish.",
            ),
        ),
        WM_DESTROY => unsafe {
            crate::clipboard::clear(h);
            KillTimer(h, 1);
            PostQuitMessage(0);
        },
        _ => return unsafe { DefWindowProcW(h, message, w, l) },
    }
    0
}

fn font(size: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -scale(size),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide(t("Malgun Gothic", "Segoe UI")).as_ptr(),
        )
    }
}
pub fn run() {
    if let Some(code) = crate::askpass::dispatch() {
        std::process::exit(code);
    }
    language();
    let mut work = RECT::default();
    let system = unsafe { GetDpiForSystem() } as i32;
    let fit =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT).cast(), 0) };
    let density = if fit != 0 {
        system
            .min((work.right - work.left - 20) * 96 / layout::WIDTH)
            .min((work.bottom - work.top - 52 * system / 96) * 96 / layout::HEIGHT)
            .max(60)
    } else {
        system
    };
    DPI.store(density, Ordering::Relaxed);
    let h = match window(
        CONTROL,
        concat!("CaveCodex Hub  ·  v", env!("CARGO_PKG_VERSION")),
        Some(proc),
        Some((scale(layout::WIDTH), scale(layout::HEIGHT))),
    ) {
        Ok(h) if h.is_null() => return,
        Ok(h) => h,
        Err(e) => return info(null_mut(), &e.to_string()),
    };
    let mut form = Form {
        h,
        normal: font(16, 400),
        heading: font(16, 650),
        title: font(26, 700),
        page: 0,
    };
    form.build();
    check(h, CODEX_ONLY, true);
    setup::load_aliases(h);
    set(h, ISSUE_PORT, "18788");
    enable(h, RESUME_SETUP, false);
    refresh(h);
    // Open the first SSH step without connecting, switching or clearing profiles.
    let setup_server = std::env::args_os()
        .skip(1)
        .any(|arg| arg == "--server-setup");
    show_page(h, if setup_server { REMOTE } else { LOCAL });
    // Do not block startup or open WSL/SSH to discover sign-in. Only inspect
    // a locally installed CLI, and never start a login here.
    std::thread::spawn(|| {
        if let Ok(bin) = win_cli::diagnostic_binary() {
            let _ = win_cli::login_status(&bin);
        }
    });
    let modern = !std::env::args_os().skip(1).any(|x| x == "--classic");
    if modern && let Err(e) = surface::start(h) {
        info(
            h,
            &format!(
                "{}\n{e}",
                t(
                    "새 제어창을 열 수 없습니다. 기본 화면으로 전환합니다.",
                    "Using the basic native layout."
                )
            ),
        );
    }
    unsafe {
        SetTimer(h, desktop::TIMER, 2500, None);
        ShowWindow(h, SW_SHOW);
    }
    if std::env::args_os().skip(1).any(|a| a == "--dashboard") {
        show_page(h, PERSONAL);
        if let Err(e) = open_admin(h, false) {
            feedback(h, &e.to_string(), true)
        }
    }
    if surface::active() {
        surface::push(h, true);
        surface::dispatch(h)
    } else {
        dispatch(h)
    }
    surface::shutdown();
    unsafe {
        DeleteObject(form.normal);
        DeleteObject(form.heading);
        DeleteObject(form.title);
    }
}

fn open_admin(h: HWND, copy: bool) -> Result<()> {
    let mut profile = client::load()?;
    let unavailable = t(
        "이 연결에 웹 편집 권한이 없습니다. 웹 포트와 장치 권한을 확인하세요.",
        "Web access unavailable. Check the web port and this device's permissions.",
    );
    let secret = Zeroizing::new(profile.admin_key.take().context(unavailable)?);
    ensure!(
        (32..=128).contains(&secret.len()) && secret.bytes().all(|c| c.is_ascii_graphic()),
        "{unavailable}"
    );
    let url = admin::browser_url(&profile.url, profile.admin_port.context(unavailable)?)
        .context(unavailable)?;
    if copy {
        if !confirm(
            h,
            &format!(
                "{}\n{url}\n\n{}",
                profile.name,
                t(
                    "이 장치의 웹 암호를 클립보드에 복사할까요? 다른 앱에서도 읽을 수 있습니다. 브라우저에서 서버 인증서를 확인한 후 사용자 admin으로 로그인하세요.",
                    "Copy this device's admin password? Other apps may read the clipboard. Verify the browser certificate before signing in as admin."
                )
            ),
        ) {
            return Ok(());
        }
        crate::clipboard::copy(h, &secret)?;
        set(
            h,
            OUTPUT,
            t(
                "암호를 복사했습니다. 사용자 이름은 admin입니다. 30초 뒤에 클립보드에서 삭제를 시도합니다.",
                "Password copied for user admin. Control Room will try to clear it after 30 seconds.",
            ),
        );
    } else {
        crate::dashboard::open(&url, &profile.ca_pem, &secret)?;
        feedback(
            h,
            t(
                "OpenCodex 대시보드를 열었습니다. 웹 연결은 이 창이 열려 있는 동안 유지됩니다.",
                "Opening the OpenCodex dashboard with this device's web access.",
            ),
            false,
        );
    }
    Ok(())
}

fn open_browser(h: HWND, url: &str) -> Result<()> {
    let result = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            h,
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        )
    };
    ensure!(
        result as usize > 32,
        "{}",
        t(
            "기본 브라우저를 확인하세요.",
            "Unable to open the default browser."
        )
    );
    Ok(())
}
