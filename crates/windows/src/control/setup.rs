use super::*;
use crate::{bootstrap, ssh, transfer};

#[derive(Clone)]
pub(super) struct Target {
    pub host: String,
    pub owner: String,
}

struct Checked {
    target: Target,
    state: bootstrap::Readiness,
}
#[derive(Clone)]
pub(super) struct SavedFile {
    pub host: String,
    pub path: String,
}
static CHECKED: Mutex<Option<Checked>> = Mutex::new(None);
static FILE: Mutex<Option<SavedFile>> = Mutex::new(None);

// Suggest literal names only. OpenSSH resolves all configuration, including Include.
fn aliases(config: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in config.trim_start_matches('\u{feff}').lines() {
        let mut words = line
            .split('#')
            .next()
            .unwrap_or("")
            .split(|ch: char| ch == '=' || ch.is_ascii_whitespace())
            .filter(|word| !word.is_empty());
        if !words.next().is_some_and(|k| k.eq_ignore_ascii_case("Host")) {
            continue;
        }
        for name in words {
            let name = name.trim_matches('"');
            if admin::destination(name)
                && !name.contains('@')
                && !names.iter().any(|n| n.eq_ignore_ascii_case(name))
            {
                names.push(name.to_owned());
                if names.len() >= 512 {
                    return names;
                }
            }
        }
    }
    names
}
pub(super) fn load_aliases(h: HWND) {
    let Some(home) = std::env::var_os("USERPROFILE") else {
        return;
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    let Ok(config) = std::fs::read_to_string(path).map(Zeroizing::new) else {
        return;
    };
    for name in aliases(&config) {
        unsafe {
            SendMessageW(item(h, DEST), CB_ADDSTRING, 0, wide(name).as_ptr() as isize);
        }
    }
}
pub(super) fn address_changed(h: HWND) {
    pod::reset(h);
    lan::clear();
    *CHECKED.lock().unwrap() = None;
    *FILE.lock().unwrap() = None;
    for id in [
        ISSUE_PASS,
        CALLBACK,
        ISSUE_DEVICE,
        ISSUE_LINK,
        ISSUE_PATH,
        DEVICE,
        POD_NAME,
        GATEWAY_PORT,
        ADMIN_PORT,
        BIND,
        INSTALL_IMAGE,
        IMAGE,
        VERSION,
        REMOTE_FILE,
    ] {
        set(h, id, "");
    }
    set(h, ISSUE_PORT, "18788");
    check(h, ISSUE_ADMIN, false);
    check(h, PORT_FALLBACK, true);
    check(h, FORWARD, false);
    enable(h, RESUME_SETUP, false);
    unsafe {
        SendMessageW(item(h, POD), LB_RESETCONTENT, 0, 0);
    }
}

fn address(h: HWND) -> Result<String> {
    let host = text(h, DEST).trim().to_string();
    ensure!(
        admin::destination(&host),
        "{}",
        t(
            "SSH 주소를 user@host 형식 또는 등록된 별칭으로 입력하세요.",
            "Enter user@host or a registered SSH alias."
        )
    );
    Ok(host)
}

// Bind subsequent operations to the login observed during inspection. A change
// in the user's SSH config must not silently change the effective Pod owner.
pub(super) fn selected(h: HWND) -> Result<Target> {
    let host = address(h)?;
    let guard = CHECKED.lock().unwrap();
    guard
        .as_ref()
        .filter(|c| c.state.ready && c.target.host == host && !c.target.owner.is_empty())
        .map(|c| c.target.clone())
        .context(t(
            "서버 준비에서 SSH 연결과 Linux 환경을 먼저 확인하세요.",
            "Check SSH and the Linux environment in Server setup first.",
        ))
}

pub(super) fn first_target(h: HWND) -> Result<Target> {
    let host = address(h)?;
    CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .filter(|c| {
            c.state.supported
                && !c.state.ready
                && c.target.host == host
                && !c.target.owner.is_empty()
        })
        .map(|c| c.target.clone())
        .context(t("접속을 다시 확인하세요.", "Check the SSH target again."))
}
pub(super) fn first_available() -> bool {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|c| c.state.supported && !c.state.ready)
}

pub(super) fn route(h: HWND, requested: i32) {
    if requested == ISSUE_PAGE && FILE.lock().unwrap().is_some() {
        show_page(h, TRANSFER);
    } else if selected(h).is_err() {
        let inspected = CHECKED.lock().unwrap().is_some();
        show_page(h, if inspected { PREPARE } else { REMOTE });
    } else if count().is_none() {
        show_page(h, PREPARE);
    } else if count() == Some(0) {
        new_pod(h);
    } else if requested == ISSUE_PAGE && current(h).is_some() {
        show_page(h, ISSUE_PAGE);
    } else {
        show_page(h, PODS);
    }
}
fn inspect(h: HWND, login: bool) -> Result<()> {
    let host = address(h)?;
    let owner = if login {
        address_changed(h);
        String::new()
    } else {
        CHECKED
            .lock()
            .unwrap()
            .as_ref()
            .filter(|c| c.target.host == host)
            .map(|c| c.target.owner.clone())
            .unwrap_or_default()
    };
    let target = Target { host, owner };
    task(
        h,
        if login {
            t(
                "Windows OpenSSH로 연결하고 있습니다. 암호가 필요하면 입력창이 열립니다.",
                "Connecting via Windows OpenSSH. A prompt will appear if a password is required.",
            )
        } else {
            t(
                "Linux 운영체제, 계정, 패키지와 도구를 확인하고 있습니다.",
                "Checking the Linux system, account, packages and tools.",
            )
        },
        move || {
            let state = bootstrap::inspect(&target.host, &target.owner)?;
            Ok((String::new(), Next::Checked(target, state)))
        },
    );
    Ok(())
}

pub(super) fn inspected(h: HWND, mut target: Target, state: bootstrap::Readiness) {
    target.owner = state.owner.clone();
    let previous = name(h);
    let label = if state.owner.is_empty() {
        target.host.clone()
    } else {
        format!(
            "{}    ·    {}    ·    {}",
            target.host, state.owner, state.home
        )
    };
    set(h, PREP_TARGET, &label);
    set(h, PREP_INFO, &state.summary);
    enable(h, PREP_INSTALL, state.supported);
    enable(h, RESUME_SETUP, true);
    *CHECKED.lock().unwrap() = Some(Checked { target, state });
    refresh_labels(h);
    present_inventory(h, Some(&previous));
}

pub(super) fn refresh_labels(h: HWND) {
    let Some(ready) = CHECKED.lock().unwrap().as_ref().map(|c| c.state.ready) else {
        return;
    };
    set(
        h,
        PREP_INSTALL,
        if ready {
            t("목록 다시 확인", "Retry list")
        } else {
            t("설치 도구 설치", "Install management tools")
        },
    );
}

pub(super) fn prep_hint() -> &'static str {
    let state = CHECKED.lock().unwrap();
    if state.as_ref().is_some_and(|c| !c.state.supported) {
        t(
            "SSH 연결은 성공했습니다. 위 항목을 확인한 뒤 다시 확인을 누르세요.",
            "Connected via SSH. Resolve the issue above, then choose Check again.",
        )
    } else if state.as_ref().is_some_and(|c| c.state.ready) {
        t(
            "설치 도구는 준비됐습니다. 서버 목록을 다시 확인하세요.",
            "Management tools are ready. Retry the Pod list.",
        )
    } else {
        t(
            "이 단계에서는 설치 도구만 설치합니다. 설치 후 기존 서버를 확인하거나 첫 Pod를 만들 수 있습니다.",
            "This step installs the tools only. Next, choose an existing server or create the first Pod.",
        )
    }
}

fn install(h: HWND) -> Result<()> {
    let host = address(h)?;
    let (target, ready, summary) = {
        let guard = CHECKED.lock().unwrap();
        let c = guard
            .as_ref()
            .context(t("접속을 다시 확인하세요.", "Recheck the connection."))?;
        ensure!(
            c.state.supported && !c.target.owner.is_empty() && c.target.host == host,
            "{}",
            t("접속을 다시 확인하세요.", "Check the SSH connection again.")
        );
        (c.target.clone(), c.state.ready, c.state.summary.clone())
    };
    if ready {
        list(h);
        return Ok(());
    }
    let impact = if target.owner == "root" {
        t(
            "root로 필요한 시스템 패키지를 설치하고 /root/.local/bin에 Caveman 도구를 준비합니다. 다른 계정의 Pod는 변경하지 않습니다. 진행할까요?",
            "Install missing system packages and Caveman tools in /root/.local/bin as root? Other users' Pods are unchanged.",
        )
    } else {
        t(
            "필요한 패키지와 Caveman 도구를 로그인한 계정에 설치하고 로그아웃 후 사용자 서비스 실행을 설정할까요?",
            "Install missing packages and tools for this login and enable its user service after logout?",
        )
    };
    let next = t(
        "내 Pod는 다음 단계에서 별도 확인 후 생성합니다.",
        "Creating a Pod requires a separate confirmation in the next step.",
    );
    if !confirm(
        h,
        &format!("{}\n{summary}\n\n{impact}\n\n{next}", target.host),
    ) {
        return Ok(());
    }
    task(
        h,
        t(
            "Linux 구성 요소 설치 중입니다. 패키지 다운로드에 몇 분이 걸릴 수 있습니다.",
            "Installing Linux components. Package downloads can take several minutes.",
        ),
        move || {
            let state = bootstrap::install(&target.host, &target.owner)?;
            Ok((String::new(), Next::Checked(target, state)))
        },
    );
    Ok(())
}

pub(super) const MAX_PODS: usize = 5;
pub(super) fn count() -> Option<usize> {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()?
        .state
        .pods
        .as_ref()
        .map(Vec::len)
}
pub(super) fn pod_at(index: usize) -> Option<ssh::Pod> {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()?
        .state
        .pods
        .as_ref()?
        .get(index)
        .cloned()
}
pub(super) fn current(h: HWND) -> Option<ssh::Pod> {
    let index = unsafe { SendMessageW(item(h, POD), LB_GETCURSEL, 0, 0) };
    pod_at(usize::try_from(index).ok()?)
}
pub(super) fn name(h: HWND) -> String {
    current(h).map(|p| p.name).unwrap_or_default()
}
pub(super) fn exists(name: &str) -> bool {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|c| c.state.pods.as_ref())
        .is_some_and(|pods| pods.iter().any(|p| p.name == name))
}

pub(super) fn list(h: HWND) {
    let target = match selected(h) {
        Ok(value) => value,
        Err(e) => {
            show_page(h, REMOTE);
            feedback(h, &e.to_string(), true);
            return;
        }
    };
    let previous = name(h);
    task(
        h,
        t(
            "서버 목록을 확인하고 있습니다.",
            "Checking this account's Pods.",
        ),
        move || {
            let result = if legacy_control() {
                bootstrap::registered_pods(&target.host, &target.owner)
            } else {
                ssh::pods(&target.host, &target.owner)
            };
            Ok((String::new(), Next::Pods(result, previous)))
        },
    );
}
pub(super) fn listed(h: HWND, result: Result<Vec<ssh::Pod>>, previous: &str) {
    match result {
        Ok(pods) => {
            if let Some(c) = CHECKED.lock().unwrap().as_mut() {
                c.state.pods = Some(pods);
            }
            present_inventory(h, Some(previous));
        }
        Err(error) => {
            if let Some(c) = CHECKED.lock().unwrap().as_mut() {
                c.state.pods = None;
            }
            present_inventory(h, Some(""));
            feedback(
                h,
                &format!(
                    "{}\r\n{}",
                    t(
                        "서버 목록을 확인하지 못했습니다.",
                        "Could not read the Pod list."
                    ),
                    error
                ),
                true,
            );
        }
    }
}

fn new_pod(h: HWND) {
    let hint = CHECKED.lock().unwrap().as_ref().and_then(|c| c.state.lan);
    let host = text(h, DEST);
    let ip = hint.or_else(|| {
        host.trim()
            .rsplit('@')
            .next()?
            .parse::<std::net::Ipv4Addr>()
            .ok()
            .filter(|v| v.is_private())
    });
    if text(h, BIND).is_empty()
        && let Some(ip) = ip
    {
        set(h, BIND, &ip.to_string());
    }
    show_page(h, NEW_POD);
}

pub(super) fn legacy_control() -> bool {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.state.legacy_control)
}
pub(super) fn control_updated() {
    if let Some(checked) = CHECKED.lock().unwrap().as_mut() {
        checked.state.legacy_control = false;
    }
}

fn automatic(value: &str) -> bool {
    value.eq_ignore_ascii_case("auto") || value == "자동"
}

pub(super) fn port_args(h: HWND) -> Result<String> {
    let mut args = String::new();
    let mut fixed = false;
    for (id, flag) in [(GATEWAY_PORT, "--port"), (ADMIN_PORT, "--admin-port")] {
        let input = text(h, id);
        let value = input.trim();
        if value.is_empty() {
            continue;
        }
        if automatic(value) {
            args.push_str(&format!(" {flag} auto"));
        } else {
            let port = admin::admin_port(value).context(if id == GATEWAY_PORT {
                t(
                    "일반 포트는 비우거나 1024~65535 번호를 입력하세요.",
                    "Leave Gateway port blank or enter 1024–65535.",
                )
            } else {
                t(
                    "웹 포트는 비우거나 ‘웹 자동’을 누르거나 1024~65535 번호를 입력하세요.",
                    "Leave Web port blank, choose Auto web or enter 1024–65535.",
                )
            })?;
            fixed = true;
            args.push_str(&format!(" {flag} {port}"));
        }
    }
    if fixed && checked(h, PORT_FALLBACK) {
        args.push_str(" --allow-port-fallback");
    }
    Ok(args)
}

pub(super) fn install_confirmation(h: HWND, target: &Target, name: &str) -> String {
    let ip = text(h, BIND);
    let host = &target.host;
    let owner = &target.owner;
    let gateway = text(h, GATEWAY_PORT);
    let admin_input = text(h, ADMIN_PORT);
    let admin = match admin_input.trim() {
        "" => t("사용 안 함", "Disabled").to_owned(),
        v if automatic(v) => t("자동 선택 (18801부터)", "Automatic (from 18801)").to_owned(),
        port => format!("https://{ip}:{port}"),
    };
    let service = match gateway.trim() {
        v if v.is_empty() || automatic(v) => format!(
            "{ip}  {}",
            t(
                "(일반 포트 자동 선택, 18787부터)",
                "(automatic gateway from 18787)"
            )
        ),
        port => format!("https://{ip}:{port}"),
    };
    let collision = if [gateway.trim(), admin_input.trim()]
        .iter()
        .any(|v| admin::admin_port(v).is_some())
    {
        if checked(h, PORT_FALLBACK) {
            t(
                "\n지정한 포트가 사용 중이면 다른 빈 포트로 설치합니다. 설치 후 연결 검사에서 실제 번호를 확인하세요.",
                "\nBusy requested ports will be replaced with free ports. Check the assigned numbers in Check network.",
            )
        } else {
            t(
                "\n지정한 포트가 사용 중이면 설치를 중단합니다.",
                "\nInstallation stops if a requested port is busy.",
            )
        }
    } else {
        ""
    };
    let upgrade = if legacy_control() {
        t(
            "\n이 계정의 기존 cavectl과 설치 기록만 먼저 갱신합니다. 기존 Pod와 발급 도구는 유지합니다.",
            "\nFirst update only this account's managed cavectl and receipt. Existing Pods and the issuer stay unchanged.",
        )
    } else {
        ""
    };
    let image = match text(h, INSTALL_IMAGE) {
        image if image.trim().is_empty() => t(
            "ZIP에 포함된 이미지 (필요 시 전송)",
            "Bundled image (uploaded only if needed)",
        )
        .to_owned(),
        image => image,
    };
    let auth = if checked(h, FORWARD) {
        t("앱 계정 인증 전달", "Forward app credentials")
    } else {
        t("개인 Pod 로그인", "Personal Pod login")
    };
    let scope = if owner == "root" {
        t(
            "root 소유 시스템 서비스를 /etc/containers/systemd에 등록하고 /root에 데이터를 저장합니다. 신뢰하는 이미지만 사용하세요.",
            "A root-owned system service will be registered in /etc/containers/systemd with data under /root. Use only trusted images.",
        )
    } else {
        t(
            "로그인 계정의 사용자 서비스로 등록하고 해당 계정의 홈에 데이터를 저장합니다.",
            "A user service will be registered with data stored in the SSH account's home directory.",
        )
    };
    t(
        &format!("‘{name}’ 서버를 설치하고 시작할까요?\n\nSSH 대상    {host}\n소유 계정    {owner}\n서버 주소    {service}\n웹 화면    {admin}\n인증 방식    {auth}\n구성    OpenCodex · Caveman · Codex CLI\n이미지    {image}{collision}{upgrade}\n\n{scope}\n\n설치 후 이 PC의 접속과 Pod의 외부 DNS·HTTPS를 검사합니다. 방화벽 변경과 실제 Codex 요청은 각각 승인한 경우에만 진행합니다."),
        &format!("Install and start the server “{name}”?\n\nSSH target    {host}\nOwner    {owner}\nServer    {service}\nAdmin page    {admin}\nAuthentication    {auth}\nImage    {image}{collision}{upgrade}\n\n{scope}\n\nSetup checks PC access and outbound DNS / HTTPS. Firewall changes and a live Codex request each require approval."),
    ).to_owned()
}

pub(super) fn pod_result(h: HWND, pod: ssh::Pod, action: Action) {
    let name = pod.name.clone();
    {
        let mut guard = CHECKED.lock().unwrap();
        let Some(pods) = guard.as_mut().and_then(|c| c.state.pods.as_mut()) else {
            return;
        };
        if let Some(entry) = pods.iter_mut().find(|p| p.name == name) {
            *entry = pod.clone();
        } else {
            pods.push(pod.clone());
            pods.sort_by(|a, b| a.name.cmp(&b.name));
        }
    }
    if matches!(action, Action::Start | Action::Install)
        && let Some(c) = CHECKED.lock().unwrap().as_mut()
    {
        c.state.legacy_control = false;
    }
    if action == Action::Install {
        set(h, POD_NAME, "");
        set(h, GATEWAY_PORT, "");
        set(h, ADMIN_PORT, "");
        check(h, PORT_FALLBACK, true);
        set(h, INSTALL_IMAGE, "");
        check(h, FORWARD, false);
    }
    present_inventory(h, Some(&name));
    let guide = match (action, pod.active) {
        (Action::Install, true) => t(
            "Pod 설치와 시작을 확인했습니다. 연결 확인 후 이 PC를 바로 연결할 수 있습니다.",
            "Pod installed and running. Connect this PC after verification.",
        ),
        (Action::Install, false) => t(
            "Pod가 등록됐지만 현재 중지 상태입니다. 상태를 확인한 뒤 시작하세요.",
            "The Pod was registered but is stopped. Check its status and start it.",
        ),
        (_, true) => t(
            "선택한 서버가 실행 중입니다.",
            "The selected server is running.",
        ),
        (_, false) => t(
            "중지된 Pod는 시작한 뒤 연결할 수 있습니다.",
            "Start the stopped Pod before connecting.",
        ),
    };
    feedback(
        h,
        &format!("{}\r\n{guide}", pod.label()),
        action == Action::Install && !pod.active,
    );
}

// After a deletion leave the list unselected, including the empty list.
fn present_inventory(h: HWND, previous: Option<&str>) {
    let (ready, inventory) = {
        let guard = CHECKED.lock().unwrap();
        let Some(c) = guard.as_ref() else {
            return;
        };
        (c.state.ready, c.state.pods.clone())
    };
    let list = item(h, POD);
    unsafe {
        SendMessageW(list, LB_RESETCONTENT, 0, 0);
    }
    let Some(pods) = inventory.filter(|_| ready) else {
        update_selection(h);
        show_page(h, PREPARE);
        if ready {
            feedback(
                h,
                t(
                    "설치 도구는 준비됐지만 서버 목록을 읽지 못했습니다. ‘목록 다시 확인’을 누르세요.",
                    "Management tools are ready, but the Pod list was unavailable. Retry the list.",
                ),
                true,
            );
        }
        return;
    };
    enable(h, TO_NEW, pods.len() < MAX_PODS);
    if pods.is_empty() && previous.is_some() {
        update_selection(h);
        new_pod(h);
        return;
    }
    unsafe {
        for pod in &pods {
            SendMessageW(list, LB_ADDSTRING, 0, wide(pod.label()).as_ptr() as isize);
        }
        if let Some(previous) = previous {
            let index = pods
                .iter()
                .position(|pod| pod.name == previous)
                .unwrap_or(0);
            SendMessageW(list, LB_SETCURSEL, index, 0);
        }
    }
    update_selection(h);
    show_page(h, PODS);
}
pub(super) fn update_selection(h: HWND) {
    pod::reset(h);
    lan::clear();
    *FILE.lock().unwrap() = None;
    set(h, ISSUE_DEVICE, "");
    set(h, ISSUE_LINK, "");
    set(h, ISSUE_PATH, "");
    let pod = current(h);
    let chosen = pod.is_some();
    set(h, DELETE_NAME, "");
    enable(h, DELETE_CONFIRM, false);
    enable(
        h,
        TO_DELETE,
        pod.as_ref()
            .is_some_and(|p| p.inactive != Some(ssh::Inactive::Changing)),
    );
    enable(h, TO_NETWORK, pod.as_ref().is_some_and(|p| p.active));
    for id in [211, TO_ACCESS, TO_MAINT, TO_ISSUE] {
        enable(h, id, chosen);
    }
    enable(
        h,
        213,
        pod.as_ref().is_some_and(|p| {
            !p.active
                && !matches!(
                    p.inactive,
                    Some(ssh::Inactive::Retrying | ssh::Inactive::Changing)
                )
        }),
    );
    for id in [214, 215] {
        enable(h, id, pod.as_ref().is_some_and(|p| p.active));
    }
    for id in [216, 217, RESTORE_SNAPSHOT] {
        enable(
            h,
            id,
            pod.as_ref().is_some_and(|p| {
                p.active && p.fingerprint.as_deref().is_some_and(admin::fingerprint)
            }),
        );
    }
    set(h, ISSUE_PASS, "");
    set(h, CALLBACK, "");
    set(h, DEVICE, "");
    set(h, IMAGE, "");
    check(h, ISSUE_ADMIN, false);
    unsafe {
        InvalidateRect(item(h, TO_ISSUE), null(), 1);
        InvalidateRect(item(h, 213), null(), 1);
    }
}
pub(super) fn deletion_confirmed(h: HWND) -> bool {
    PAGE.load(Ordering::Relaxed) == DELETE_PAGE
        && current(h).is_some_and(|pod| {
            pod.name == text(h, DELETE_NAME)
                && pod.fingerprint.as_deref().is_some_and(admin::fingerprint)
        })
}

fn prepare_deletion(h: HWND) -> Result<()> {
    selected(h)?;
    ensure!(
        PAGE.load(Ordering::Relaxed) == PODS
            && current(h).is_some_and(|p| p.fingerprint.as_deref().is_some_and(admin::fingerprint)),
        "{}",
        t(
            "Pod를 식별할 수 없습니다. 목록을 갱신한 뒤 삭제할 Pod를 선택하세요.",
            "Refresh the list and select a Pod with a verified identity.",
        )
    );
    check(h, DELETE_IMAGE, true);
    show_page(h, DELETE_PAGE);
    Ok(())
}

fn delete_pod(h: HWND) -> Result<()> {
    let target = selected(h)?;
    ensure!(
        deletion_confirmed(h),
        "{}",
        t(
            "선택한 Pod 이름을 정확히 입력하세요.",
            "Enter the selected Pod name exactly.",
        )
    );
    let pod = current(h).context("No selected Pod")?;
    let remove_image = checked(h, DELETE_IMAGE);
    set(h, DELETE_NAME, "");
    enable(h, DELETE_CONFIRM, false);
    task(
        h,
        t(
            "요청이 끝나기를 기다린 뒤 Pod를 중지하고 데이터를 보관합니다.",
            "Waiting for active requests, stopping the Pod and archiving its data.",
        ),
        move || {
            let mut result = ssh::delete_pod(&target.host, &target.owner, &pod, remove_image);
            // A transport error may happen after the remote commit. Query the
            // registry once, never repeat the deletion or guess an empty list.
            if !result.as_ref().is_ok_and(|r| r.pods.is_some())
                && let Ok(rows) = bootstrap::registered_pods(&target.host, &target.owner)
            {
                let present = rows
                    .iter()
                    .any(|p| p.name == pod.name && p.fingerprint == pod.fingerprint);
                match result.as_mut() {
                    Ok(receipt) if !present => receipt.pods = Some(rows),
                    Err(e) => {
                        let message = if present {
                            e.to_string()
                        } else {
                            t("목록을 다시 확인했습니다. 선택한 Pod는 더 이상 등록되어 있지 않습니다. 보관 및 이미지 정리 결과는 확인하지 못했습니다.",
                              "Refreshed the list. This Pod is no longer registered. The archive and image outcome could not be confirmed.").to_owned()
                        };
                        return Ok((String::new(), Next::DeleteRechecked(rows, message)));
                    }
                    _ => {}
                }
            }
            Ok((String::new(), Next::PodDeleted(result)))
        },
    );
    Ok(())
}

pub(super) fn deletion_rechecked(h: HWND, rows: Vec<ssh::Pod>, message: &str) {
    if let Some(c) = CHECKED.lock().unwrap().as_mut() {
        c.state.pods = Some(rows);
    }
    present_inventory(h, None);
    feedback(h, message, true);
}
pub(super) fn deleted(h: HWND, result: Result<ssh::Deleted>) {
    let receipt = match result {
        Ok(receipt) => receipt,
        Err(error) => {
            // A dropped SSH connection can hide an already committed deletion.
            // Require a fresh list before another operation on this instance.
            if let Some(c) = CHECKED.lock().unwrap().as_mut() {
                c.state.pods = None;
            }
            present_inventory(h, None);
            feedback(h, &error.to_string(), true);
            return;
        }
    };
    let count = receipt.pods.as_ref().map(Vec::len);
    if let Some(c) = CHECKED.lock().unwrap().as_mut() {
        c.state.pods = receipt.pods;
    }
    present_inventory(h, None);
    let note = match count {
        None => t(
            "목록 다시 확인을 눌러 주세요.",
            "Choose Retry list to refresh.",
        ),
        Some(0) => t("남은 Pod가 없습니다.", "No Pods remain."),
        _ => t("서버 목록을 갱신했습니다.", "Pod list refreshed."),
    };
    let message = format!(
        "{}  ·  {}    {note}\r\n{}\r\n~/.local/share/caveman/deleted/{}/",
        receipt.name,
        t("삭제 및 보관 완료", "Deleted and archived"),
        receipt.image_note,
        receipt.archive
    );
    feedback(h, &message, count.is_none());
}

pub(super) fn issued(h: HWND, file: SavedFile) {
    set(h, REMOTE_FILE, &format!("{}\r\n{}", file.host, file.path));
    *FILE.lock().unwrap() = Some(file);
    show_page(h, TRANSFER);
}
fn download(h: HWND) -> Result<()> {
    let file = FILE.lock().unwrap().clone().context("No issued file")?;
    let mut path = [0u16; 32768];
    let default_name = wide(file.path.rsplit('/').next().unwrap_or("device.caveconn"));
    path[..default_name.len()].copy_from_slice(&default_name);
    let filter = wide(t(
        "연결 파일\0*.caveconn\0",
        "Connection file\0*.caveconn\0",
    ));
    let ext = wide("caveconn");
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: ext.as_ptr(),
        Flags: OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
        return Ok(());
    }
    let n = path.iter().position(|c| *c == 0).context("Invalid path")?;
    let destination = PathBuf::from(OsString::from_wide(&path[..n]));
    ensure!(
        !destination.exists(),
        "{}",
        t(
            "이미 있는 파일입니다. 다른 파일명을 선택하세요.",
            "File already exists. Choose a new name."
        )
    );
    task(
        h,
        t(
            "암호화 파일을 복사하고 있습니다.",
            "Copying the encrypted file.",
        ),
        move || {
            transfer::download(&file.host, &file.path, &destination)?;
            Ok((
                t(
                    "파일을 저장했습니다. 암호를 정했다면 같은 암호를 입력하세요.",
                    "File saved. Enter the same password if you set one.",
                )
                .into(),
                Next::Downloaded(destination),
            ))
        },
    );
    Ok(())
}
pub(super) fn downloaded(h: HWND, path: PathBuf) {
    *FILE.lock().unwrap() = None;
    show_page(h, CONNECT);
    unsafe {
        SetWindowTextW(item(h, PATH), wide(path).as_ptr());
        SetFocus(item(h, PASSWORD));
    }
}

pub(super) fn legacy_issuer() -> bool {
    CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|s| s.state.legacy_issuer)
}

fn update_issuer(h: HWND) -> Result<()> {
    let target = selected(h)?;
    if !legacy_issuer() {
        return Ok(());
    }
    let impact = t(
        "이 계정의 장치 발급 도구와 설치 기록을 업데이트할까요? 기존 Pod와 장치를 유지하며 서비스를 재시작하지 않습니다.",
        "Update the device issuer and installation receipt for this account? Existing Pods and devices are preserved. No services will restart.",
    );
    if !confirm(
        h,
        &format!("{}   ·   {}\n\n{impact}", target.host, target.owner),
    ) {
        return Ok(());
    }
    task(
        h,
        t(
            "장치 발급 도구를 업데이트하고 있습니다.",
            "Updating the device issuer.",
        ),
        move || {
            let state = bootstrap::update_issuer(&target.host, &target.owner)?;
            Ok((String::new(), Next::IssuerUpdated(target, state)))
        },
    );
    Ok(())
}

pub(super) fn issuer_updated(h: HWND, target: Target, state: bootstrap::Readiness) {
    let same_inventory = CHECKED.lock().unwrap().as_ref().is_some_and(|c| {
        c.target.host == target.host
            && c.target.owner == state.owner
            && c.state.home == state.home
            && state.ready
            && !state.legacy_issuer
            && c.state.pods == state.pods
    });
    if same_inventory && current(h).is_some() {
        *CHECKED.lock().unwrap() = Some(Checked { target, state });
        show_page(h, ISSUE_PAGE);
        feedback(
            h,
            t(
                "발급 도구 업데이트를 마쳤습니다. 암호 길이나 문자 조합에 제한 없이 장치 파일을 발급할 수 있습니다.",
                "The issuer was updated. You can now issue a file with any password or leave it blank.",
            ),
            false,
        );
    } else {
        inspected(h, target, state);
    }
}

pub(super) fn issue_hint(h: HWND) -> &'static str {
    let pod = current(h);
    let admin_port = pod.as_ref().and_then(|p| p.admin_port);
    if admin_port.is_none() {
        check(h, ISSUE_ADMIN, false);
    }
    enable(h, ISSUE_ADMIN, admin_port.is_some());
    set(
        h,
        ISSUE_HINT,
        if admin_port.is_some() {
            t(
                "원본 웹 편집을 선택하면 이 Pod의 계정과 모델도 변경할 수 있습니다. 본인 기기에만 허용하세요.",
                "Web editing changes Pod accounts and models. Grant it only to a personal device.",
            )
        } else {
            t(
                "이 Pod에는 웹 포트가 없어 일반 장치로만 발급할 수 있습니다.",
                "This Pod has no web port. Only regular device access is available.",
            )
        },
    );
    if legacy_issuer() {
        t(
            "서버에 이전 발급 도구가 있습니다. 암호 제한을 없애려면 ‘발급 도구 업데이트’를 누르세요.",
            "An older issuer is installed. Choose Update issuer to remove the password restrictions.",
        )
    } else if pod.is_some_and(|p| p.forward) {
        t(
            "이 Pod는 앱 계정 인증 전달을 사용합니다. 연결하면 앱 인증 정보가 이 서버로 전송될 수 있습니다. 신뢰하는 서버인지 확인하세요.",
            "This Pod uses app authentication forwarding. Connecting can send app credentials to the server. Use only a trusted server.",
        )
    } else {
        t(
            "파일 암호는 가져올 때 사용합니다. 비워 두면 이 파일을 가진 사람이 암호 없이 장치를 등록할 수 있습니다.",
            "The password protects the file during transfer. If left empty, anyone with the file can import it.",
        )
    }
}

fn issue_question(admin: bool, empty: bool) -> String {
    let question = if admin {
        t(
            "이 기기에서 Pod 전체의 계정과 모델을 변경할 수 있도록 원본 웹 편집을 허용할까요?",
            "Allow this device to edit accounts and models for the entire Pod?",
        )
    } else {
        t(
            "이 장치에 일반 연결 권한을 발급할까요?",
            "Issue a regular device profile?",
        )
    };
    if empty {
        let warning = t(
            "파일 암호를 비워 두었습니다. 이 파일을 가진 사람은 누구나 암호 없이 장치 권한을 사용할 수 있습니다.",
            "No file password was set. Anyone with this file can use its device permissions without a password.",
        );
        format!("{warning}\n\n{question}")
    } else {
        question.to_owned()
    }
}

fn issue(h: HWND) -> Result<()> {
    let target = selected(h)?;
    let selected_pod =
        current(h).context(t("서버를 먼저 선택하세요.", "Select a server first."))?;
    let pod = selected_pod.name;
    let device = text(h, ISSUE_DEVICE);
    let remote = text(h, ISSUE_PATH);
    let mut command = admin::command(Action::Issue, &pod, &remote, &device, false).context(t(
        "고유한 장치 ID와 Linux의 절대 경로를 확인하세요. 경로에 공백을 사용할 수 없습니다.",
        "Check the device ID and absolute Linux path. Spaces are not supported.",
    ))?;
    ensure!(
        remote.ends_with(".caveconn"),
        "{}",
        t(
            "파일 이름을 .caveconn으로 끝내세요.",
            "Use a .caveconn file name."
        )
    );
    let port = admin::admin_port(&text(h, ISSUE_PORT)).context(t(
        "로컬 포트는 1024~65535 사이로 입력하세요.",
        "Use a local port between 1024 and 65535.",
    ))?;
    command.push_str(&format!(" --port {port}"));
    let link = text(h, ISSUE_LINK).trim().to_owned();
    if !link.is_empty() {
        ensure!(
            admin::device_id(&link) && link != device,
            "{}",
            t(
                "같은 사용자의 유효한 기존 장치 ID를 입력하거나 비워 두세요.",
                "Enter a different valid ID owned by the same user or leave it blank."
            )
        );
        ensure!(
            !legacy_issuer(),
            "{}",
            t(
                "같은 사용자의 기기를 추가하려면 먼저 발급 도구를 업데이트하세요.",
                "Update the issuer before linking devices."
            )
        );
        command.push_str(&format!(" --same-user-as {link}"));
    }
    let admin = checked(h, ISSUE_ADMIN);
    if admin {
        ensure!(
            selected_pod.admin_port.is_some(),
            "{}",
            t(
                "이 Pod에는 웹 포트가 없습니다. 일반 장치로 발급하세요.",
                "No web port is configured. Issue a regular device file.",
            )
        );
        command.push_str(" --admin");
    }
    let secret = Zeroizing::new(text(h, ISSUE_PASS));
    let mut question = issue_question(admin, secret.is_empty());
    if !link.is_empty() {
        question.push_str(&format!("\n\n{link} · {}",t("이 장치와 개인 모델 및 기기 목록을 공유합니다. 두 장치가 같은 사용자 소유인지 확인하세요.","These devices share model preferences and device lists. Confirm they belong to the same user.")));
    }
    if !confirm(
        h,
        &format!(
            "{}  ·  {pod}  ·  {device}\n{remote}\n\n{question}",
            target.host
        ),
    ) {
        return Ok(());
    }
    set(h, ISSUE_PASS, "");
    check(h, ISSUE_ADMIN, false);
    task(
        h,
        t("장치 파일을 발급하고 있습니다.", "Issuing the device file."),
        move || {
            let message = ssh::run(&target.host, &target.owner, &command, Action::Issue, secret)?;
            Ok((
                message,
                Next::Issued(SavedFile {
                    host: target.host,
                    path: remote,
                }),
            ))
        },
    );
    Ok(())
}
pub(super) fn handle(h: HWND, id: i32) -> Result<()> {
    match id {
        REMOTE | CHANGE_SERVER | EDIT_TARGET => show_page(h, REMOTE),
        SSH_CONNECT => inspect(h, true)?,
        RECHECK => inspect(h, false)?,
        PREP_INSTALL => install(h)?,
        RESUME_SETUP => route(h, PODS),
        ISSUE_PAGE | TO_ISSUE => route(h, ISSUE_PAGE),
        PODS | BACK_ACCESS | BACK_MAINT | BACK_ISSUE => route(h, PODS),
        BACK_NEW if count() == Some(0) => show_page(h, REMOTE),
        BACK_NEW => route(h, PODS),
        REFRESH_PODS | REFRESH_NEW => list(h),
        DOWNLOAD => download(h)?,
        ISSUE_MORE => {
            *FILE.lock().unwrap() = None;
            set(h, ISSUE_DEVICE, "");
            set(h, ISSUE_LINK, "");
            set(h, ISSUE_PATH, "");
            route(h, ISSUE_PAGE);
        }
        UPDATE_ISSUER => update_issuer(h)?,
        ISSUE => issue(h)?,
        TO_NEW if count().is_some_and(|n| n < MAX_PODS) => new_pod(h),
        TO_NEW => route(h, PODS),
        TO_ACCESS => show_page(h, ACCESS),
        TO_MAINT => pod::handle(h, POD_HUB)?,
        TO_DELETE => prepare_deletion(h)?,
        DELETE_CANCEL => show_page(h, PODS),
        DELETE_CONFIRM => delete_pod(h)?,
        _ => {}
    }
    Ok(())
}

pub(super) fn suggest_path(h: HWND) {
    let device = text(h, ISSUE_DEVICE);
    let home = CHECKED
        .lock()
        .unwrap()
        .as_ref()
        .map(|c| c.state.home.clone());
    if let Some(home) = home {
        let path = if device.is_empty() {
            String::new()
        } else {
            format!("{home}/{device}.caveconn")
        };
        set(h, ISSUE_PATH, &path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_concrete_aliases_are_offered() {
        let sample = "\u{feff}Host * !ignored alpha lab-1 # host comment\n HostName internal.invalid\n\tUser labuser\nHost=ALPHA\nHost \"beta\" 10.*.0.1\nInclude file";
        assert_eq!(aliases(sample), ["alpha", "lab-1", "beta"]);
    }
}
