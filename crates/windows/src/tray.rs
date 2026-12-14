//! Bridge.exe owns the only TCP listener and tray icon. Network I/O and
//! settings changes run off the Win32 event loop, including during outages.
use crate::{
    monitor::{Monitor, Status, probe_interval},
    native::*,
};
use caveman_client::{self as client, Profile};
use caveman_transport::{Bridge, BridgeConfig};
use std::{
    ptr::null_mut,
    sync::{
        OnceLock,
        atomic::{AtomicU32, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::Instant,
};
use tokio::{net::TcpListener, runtime::Runtime, sync::oneshot, task::JoinHandle};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell::*, WindowsAndMessaging::*},
};

const TRAY: u32 = WM_APP + 20;
const REFRESH: u32 = WM_APP + 21;
static COMMANDS: OnceLock<SyncSender<Request>> = OnceLock::new();
static GENERATION: AtomicUsize = AtomicUsize::new(0);
static CURRENT: AtomicUsize = AtomicUsize::new(Status::Checking as usize);
static EXPLORER: AtomicU32 = AtomicU32::new(0);

enum Request {
    Reload,
    Exit,
}

pub(crate) fn config(profile: &Profile) -> Result<BridgeConfig, &'static str> {
    let mut cfg = BridgeConfig::new(&profile.url, &profile.key)?;
    cfg.server_auth = profile.mode == "server";
    cfg.compression = profile.compression;
    cfg.ca_pem = Some(profile.ca_pem.as_bytes().to_vec());
    cfg.local_token = Some(profile.local_key.clone());
    Ok(cfg)
}

struct Listener {
    port: u16,
    bridge: Bridge,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<std::io::Result<()>>,
}

impl Listener {
    async fn start(port: u16, cfg: BridgeConfig) -> Result<Self, Status> {
        let bridge = Bridge::new(cfg).map_err(|_| Status::InvalidBridge)?;
        let socket = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
            .await
            .map_err(|e| Status::bind_failure(&e))?;
        let (shutdown, stop) = oneshot::channel();
        let server = bridge.clone();
        let task = tokio::spawn(async move {
            server
                .serve(socket, async move {
                    let _ = stop.await;
                })
                .await
        });
        Ok(Self {
            port,
            bridge,
            shutdown,
            task,
        })
    }

    fn stop(self) -> JoinHandle<std::io::Result<()>> {
        let _ = self.shutdown.send(());
        self.task
    }
}

fn post(hwnd: usize, state: Status) {
    let previous = CURRENT.swap(state as usize, Ordering::Relaxed);
    if previous != state as usize {
        unsafe {
            PostMessageW(hwnd as HWND, REFRESH, state as usize, 0);
        }
    }
}

fn same_profile(a: &Profile, b: &Profile) -> bool {
    a.name == b.name
        && a.port == b.port
        && a.url == b.url
        && a.key == b.key
        && a.local_key == b.local_key
        && a.ca_pem == b.ca_pem
        && a.mode == b.mode
}

fn assess(runtime: &Runtime, bridge: &Bridge, monitor: &mut Monitor, profile: &Profile) -> Status {
    let Ok(applied) = client::is_applied() else {
        monitor.clear();
        return Status::SettingsUnavailable;
    };
    match runtime.block_on(bridge.probe()) {
        Ok(()) => monitor.online(applied),
        Err("gateway unreachable" | "gateway unavailable") => {
            if let Some(state) = monitor.outage(Instant::now(), applied) {
                return state;
            }
            // Ignore an obsolete probe if another process selected a new device.
            if !client::load().is_ok_and(|p| same_profile(&p, profile)) {
                monitor.clear();
                return Status::Checking;
            }
            if client::restore().is_ok() {
                Status::Restored
            } else {
                Status::RestoreFailed
            }
        }
        Err(_) => {
            monitor.clear();
            Status::Rejected
        }
    }
}

fn supervise(hwnd: usize, commands: Receiver<Request>) {
    let Ok(runtime) = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
    else {
        post(hwnd, Status::RuntimeFailed);
        return;
    };
    let mut listener: Option<Listener> = None;
    let mut watcher: Option<std::sync::mpsc::Sender<()>> = None;
    let mut current: Option<Profile> = None;
    let mut monitor = Monitor::default();
    let mut reload = true;
    let mut draining = Vec::new();
    loop {
        draining.retain(|task: &JoinHandle<std::io::Result<()>>| !task.is_finished());
        let generation = GENERATION.load(Ordering::Acquire);
        let next = client::load().ok();
        let changed = !matches!((&current,&next), (Some(a),Some(b)) if same_profile(a,b));
        if changed {
            monitor.clear();
            watcher = None;
        }
        if listener
            .as_ref()
            .is_some_and(|s| s.task.is_finished() || next.as_ref().map(|p| p.port) != Some(s.port))
            && let Some(s) = listener.take()
        {
            draining.push(s.stop());
        }
        let mut local_error = Status::InvalidBridge;
        if let Some(p) = &next
            && (reload
                || changed
                || current.as_ref().map(|a| a.compression) != Some(p.compression)
                || listener.is_none())
        {
            post(hwnd, Status::Checking);
            match (config(p), listener.as_ref()) {
                (Ok(cfg), Some(s)) if s.bridge.update(cfg.clone()).is_ok() => {}
                (Ok(cfg), None) => match runtime.block_on(Listener::start(p.port, cfg)) {
                    Ok(server) => listener = Some(server),
                    Err(reason) => local_error = reason,
                },
                _ => {
                    if let Some(s) = listener.take() {
                        draining.push(s.stop());
                    }
                }
            }
        }
        current = next;
        let state = match (&current, &listener) {
            (Some(p), Some(s)) => assess(&runtime, &s.bridge, &mut monitor, p),
            (None, _) => Status::Unconfigured,
            _ => {
                monitor.clear();
                local_error
            }
        };
        if let Some(p) = &current
            && matches!(state, Status::Online | Status::Ready)
        {
            if let Some(worker) = &watcher {
                if reload {
                    let _ = worker.send(());
                }
            } else {
                watcher = Some(client::follow_models(p.clone()));
            }
        } else if listener.is_none() || state == Status::Rejected {
            watcher = None;
        }
        if generation == GENERATION.load(Ordering::Acquire) {
            post(hwnd, state);
        }
        reload = false;
        match commands.recv_timeout(probe_interval(state)) {
            Ok(Request::Reload) => {
                reload = true;
                language();
            }
            Ok(Request::Exit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    if let Some(s) = listener {
        draining.push(s.stop());
    }
    // A close request stops accepting work, then waits for open responses.
    for task in draining {
        let _ = runtime.block_on(task);
    }
    unsafe {
        PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0);
    }
}

fn copy(buffer: &mut [u16], text: &str) {
    let len = buffer.len() - 1;
    for (out, unit) in buffer[..len].iter_mut().zip(text.encode_utf16()) {
        *out = unit;
    }
}

fn icon(hwnd: HWND, state: Status, operation: u32, notify: bool) {
    use Status::*;
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY,
        ..Default::default()
    };
    if operation == NIM_DELETE {
        unsafe {
            Shell_NotifyIconW(operation, &data);
        }
        return;
    }
    let color = match state {
        Online => 0xff16ac72u32,
        Retry | Warning | Ready => 0xfff4ae31,
        Offline | Rejected | RestoreFailed | Restored => 0xffd9414c,
        s if s.local_failure() => 0xffd9414c,
        _ => 0xff8796aa,
    };
    let mut pixels = [0u32; 16 * 16];
    let mut mask = [0xff; 32];
    for y in 0..16i32 {
        for x in 0..16i32 {
            let r = (2 * x - 15).pow(2) + (2 * y - 15).pow(2);
            if r <= 216 {
                let i = (16 * y + x) as usize;
                pixels[i] = if (41..=91).contains(&r) && !(x >= 9 && (6..=9).contains(&y)) {
                    0xffffffff
                } else {
                    color
                };
                mask[i / 8] &= !(0x80 >> (i % 8));
            }
        }
    }
    data.hIcon = unsafe {
        CreateIcon(
            null_mut(),
            16,
            16,
            1,
            32,
            mask.as_ptr(),
            pixels.as_ptr().cast(),
        )
    };
    copy(&mut data.szTip, &format!("Caveman • {}", describe(state)));
    if notify {
        let text = match state {
            Warning => t(
                "60초 동안 연결되지 않으면 이 PC의 기존 앱 설정을 복원합니다.",
                "After 60 seconds offline, original app settings will be restored.",
            ),
            Restored => t(
                "설정을 복원했습니다. 실행 중인 앱은 직접 다시 시작하세요.",
                "Original settings restored. Restart open apps when ready.",
            ),
            Ready => t(
                "제어창에서 연결을 적용하고 원하는 앱만 다시 시작하세요.",
                "Open Control Room to apply the connection and restart selected apps.",
            ),
            Rejected => t(
                "서버와 이 장치의 등록 정보를 확인하세요.",
                "Verify the server and device registration.",
            ),
            RestoreFailed => describe(state),
            s if s.local_failure() => describe(s),
            _ => "",
        };
        if !text.is_empty() {
            data.uFlags |= NIF_INFO;
            data.dwInfoFlags = if state == Ready {
                NIIF_INFO
            } else {
                NIIF_WARNING
            };
            copy(&mut data.szInfoTitle, "Caveman");
            copy(&mut data.szInfo, text);
        }
    }
    unsafe {
        Shell_NotifyIconW(operation, &data);
        DestroyIcon(data.hIcon);
    }
}

fn open(hwnd: HWND) {
    if let Err(e) = launch("ControlRoom.exe") {
        info(hwnd, &e.to_string());
    }
}

fn menu(hwnd: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        let mut p = POINT::default();
        GetCursorPos(&mut p);
        for (id, text) in [
            (1, t("제어창 열기", "Open Control Room")),
            (2, t("다시 연결", "Reconnect")),
            (3, t("브리지 종료", "Exit Bridge")),
        ] {
            AppendMenuW(menu, MF_STRING, id, wide(text).as_ptr());
        }
        SetForegroundWindow(hwnd);
        let choice = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD,
            p.x,
            p.y,
            0,
            hwnd,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        PostMessageW(hwnd, WM_NULL, 0, 0);
        match choice {
            1 => open(hwnd),
            2 => {
                PostMessageW(hwnd, RELOAD, 0, 0);
            }
            3 if confirm(
                hwnd,
                t(
                    "새 연결을 중단합니다. 현재 요청은 최대 30초간 기다립니다. 계속할까요?",
                    "Stop new connections and allow up to 30 seconds for active requests?",
                ),
            ) =>
            {
                if let Some(tx) = COMMANDS.get() {
                    let _ = tx.try_send(Request::Exit);
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        QUERY => {
            let code = CURRENT.load(Ordering::Relaxed);
            #[cfg(test)]
            if std::env::var_os("CAVEMAN_FIXTURE_LEGACY").is_some()
                && (code == Status::PortBusy as usize || code == Status::PortDenied as usize)
            {
                return Status::LocalError as isize;
            }
            return code as isize;
        }
        STOP => {
            return COMMANDS
                .get()
                .is_some_and(|tx| tx.try_send(Request::Exit).is_ok()) as isize;
        }
        RELOAD => {
            GENERATION.fetch_add(1, Ordering::AcqRel);
            CURRENT.store(Status::Checking as usize, Ordering::Relaxed);
            if let Some(tx) = COMMANDS.get() {
                let _ = tx.try_send(Request::Reload);
            }
        }
        #[cfg(not(test))]
        REFRESH => icon(hwnd, status(), NIM_MODIFY, true),
        #[cfg(test)]
        REFRESH => {}
        TRAY => match l as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => open(hwnd),
            WM_RBUTTONUP => menu(hwnd),
            _ => {}
        },
        WM_DESTROY => unsafe {
            icon(hwnd, Status::Stopped, NIM_DELETE, false);
            PostQuitMessage(0);
        },
        _ if msg != 0 && msg == EXPLORER.load(Ordering::Relaxed) => {
            icon(hwnd, status(), NIM_ADD, false)
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}

#[test]
#[ignore = "hidden child for the loopback integration test"]
fn isolated_loopback_worker() {
    assert_eq!(
        std::env::var("CAVEMAN_PORT_TEST").as_deref(),
        Ok("isolated-only")
    );
    let hwnd = window(BRIDGE, "Caveman test", Some(proc), None).unwrap();
    assert!(!hwnd.is_null());
    let (tx, rx) = mpsc::sync_channel(8);
    assert!(COMMANDS.set(tx).is_ok());
    let handle = hwnd as usize;
    let worker = std::thread::spawn(move || supervise(handle, rx));
    dispatch(null_mut());
    worker.join().unwrap();
}

fn stop() -> i32 {
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    };
    unsafe {
        let hwnd = FindWindowW(wide(BRIDGE).as_ptr(), std::ptr::null());
        if hwnd.is_null() {
            return 0;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return 1;
        }
        let done = send(STOP) == Some(1) && WaitForSingleObject(process, 120_000) == WAIT_OBJECT_0;
        CloseHandle(process);
        if done { 0 } else { 1 }
    }
}

pub fn run() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--stop")
    {
        std::process::exit(stop());
    }
    language();
    let hwnd = match window(BRIDGE, "Caveman Bridge", Some(proc), None) {
        Ok(h) if h.is_null() => return,
        Ok(h) => h,
        Err(e) => return info(null_mut(), &e.to_string()),
    };
    EXPLORER.store(
        unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
        Ordering::Relaxed,
    );
    icon(hwnd, Status::Checking, NIM_ADD, false);
    let (tx, rx) = mpsc::sync_channel(8);
    let _ = COMMANDS.set(tx);
    let address = hwnd as usize;
    std::thread::spawn(move || supervise(address, rx));
    dispatch(null_mut());
}
