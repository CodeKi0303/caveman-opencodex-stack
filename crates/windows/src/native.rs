use crate::monitor::Status;
use anyhow::{Result, bail};
use std::{
    ffi::{OsStr, OsString},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    process::Command,
    ptr::{null, null_mut},
    sync::atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    Foundation::*,
    Globalization::GetUserDefaultUILanguage,
    Graphics::Gdi::COLOR_BTNFACE,
    System::{LibraryLoader::GetModuleHandleW, Registry::*, Threading::CreateMutexW},
    UI::WindowsAndMessaging::*,
};

#[cfg(not(test))]
pub const BRIDGE: &str = "Caveman.Bridge.2";
#[cfg(test)]
pub const BRIDGE: &str = "Caveman.Bridge.IsolatedTests.2";
pub const CONTROL: &str = "Caveman.ControlRoom.2";
pub const QUERY: u32 = WM_APP + 1;
pub const RELOAD: u32 = WM_APP + 2;
pub const STOP: u32 = WM_APP + 3;
const SETTINGS: &str = r"Software\Caveman\ControlRoom";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const START: &str = "Caveman Bridge";
static KOREAN: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
pub fn test_language(korean: bool) {
    KOREAN.store(korean, Ordering::Relaxed);
}

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

fn read_setting(path: &str, name: &str) -> Option<OsString> {
    let mut buffer = [0u16; 1024];
    let mut size = size_of_val(&buffer) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(path).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (result == ERROR_SUCCESS)
        .then(|| OsString::from_wide(&buffer[..(size as usize / 2).saturating_sub(1)]))
}

fn write_setting(path: &str, name: &str, value: Option<&OsStr>) -> Result<()> {
    let result = unsafe {
        if let Some(value) = value {
            let text = wide(value);
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(path).as_ptr(),
                wide(name).as_ptr(),
                REG_SZ,
                text.as_ptr().cast(),
                (text.len() * 2) as u32,
            )
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(path).as_ptr(), wide(name).as_ptr())
        }
    };
    if result != ERROR_SUCCESS && !(value.is_none() && result == ERROR_FILE_NOT_FOUND) {
        return Err(std::io::Error::from_raw_os_error(result as i32).into());
    }
    Ok(())
}

pub fn language() {
    KOREAN.store(
        read_setting(SETTINGS, "Language").map_or_else(
            || unsafe { GetUserDefaultUILanguage() & 0x03ff == 0x12 },
            |s| s == "ko",
        ),
        Ordering::Relaxed,
    );
}

pub fn t<'a>(ko: &'a str, en: &'a str) -> &'a str {
    if KOREAN.load(Ordering::Relaxed) {
        ko
    } else {
        en
    }
}

pub fn toggle_language() -> Result<()> {
    write_setting(SETTINGS, "Language", Some(OsStr::new(t("en", "ko"))))?;
    language();
    Ok(())
}

fn sibling(name: &str) -> Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(name))
}

fn startup_command() -> Result<OsString> {
    let mut value = OsString::from("\"");
    value.push(sibling("Bridge.exe")?);
    value.push("\"");
    Ok(value)
}

pub fn starts_on_login() -> bool {
    read_setting(RUN, START).is_some_and(|s| startup_command().is_ok_and(|command| command == s))
}

pub fn startup(enable: bool) -> Result<()> {
    if enable {
        if !sibling("Bridge.exe")?.is_file() {
            bail!("Bridge.exe missing");
        }
        write_setting(RUN, START, Some(&startup_command()?))
    } else {
        write_setting(RUN, START, None)
    }
}

pub fn launch(name: &str) -> Result<()> {
    Command::new(sibling(name)?).spawn()?;
    Ok(())
}

pub fn info(hwnd: HWND, text: &str) {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide("CaveCodex Hub").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub fn confirm(hwnd: HWND, text: &str) -> bool {
    unsafe {
        MessageBoxW(
            hwnd,
            wide(text).as_ptr(),
            wide("CaveCodex Hub").as_ptr(),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
}

fn bridge_class() -> &'static str {
    // The explicit owner-link integration check talks to an already running
    // release bridge. Other test binaries must remain isolated by default.
    #[cfg(test)]
    if std::env::var("CAVEMAN_PC_TEST").as_deref() == Ok("approved-owner-link-on-existing-pod") {
        return "Caveman.Bridge.2";
    }
    BRIDGE
}

pub fn send(message: u32) -> Option<usize> {
    unsafe {
        let hwnd = FindWindowW(wide(bridge_class()).as_ptr(), null());
        let mut result = 0;
        if hwnd.is_null()
            || SendMessageTimeoutW(
                hwnd,
                message,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                300,
                &mut result,
            ) == 0
        {
            None
        } else {
            Some(result)
        }
    }
}

pub fn bridge_pid() -> Option<u32> {
    let mut pid = 0;
    unsafe {
        let h = FindWindowW(wide(bridge_class()).as_ptr(), null());
        if h.is_null() || GetWindowThreadProcessId(h, &mut pid) == 0 {
            return None;
        }
    }
    (pid != 0).then_some(pid)
}

pub fn status() -> Status {
    use Status::*;
    let code = send(QUERY).unwrap_or_default();
    [
        Stopped,
        Unconfigured,
        Checking,
        Online,
        Retry,
        Offline,
        Warning,
        Restored,
        RestoreFailed,
        Ready,
        Rejected,
        LocalError,
        PortBusy,
        PortDenied,
        BindFailed,
        InvalidBridge,
        SettingsUnavailable,
        RuntimeFailed,
    ]
    .into_iter()
    .find(|s| *s as usize == code)
    .unwrap_or(Stopped)
}

pub fn reconnect() -> Result<()> {
    if send(RELOAD).is_none() {
        launch("Bridge.exe")?;
    }
    Ok(())
}

pub fn describe(status: Status) -> &'static str {
    use Status::*;
    match status {
        Stopped => t("브리지 꺼짐", "Bridge stopped"),
        Unconfigured => t("연결 파일 필요", "No active profile"),
        Checking => t("연결 확인 중", "Checking connection"),
        Online => t("연결됨", "Connected"),
        Retry => t("다시 확인 중", "Retrying"),
        Offline => t("서버 응답 없음", "Server unreachable"),
        Warning => t("30초 이상 응답 없음", "Offline for 30 seconds"),
        Restored => t("기존 설정으로 복원됨", "Original settings active"),
        RestoreFailed => t("설정 복원 실패", "Restore failed"),
        Ready => t("서버 정상 · 적용 대기", "Ready to reconnect"),
        Rejected => t("장치 인증 확인 필요", "Check device credentials"),
        LocalError => t("로컬 연결 오류", "Local bridge error"),
        PortBusy => t("로컬 포트 사용 중", "Port in use"),
        PortDenied => t("로컬 포트 차단", "Port denied"),
        BindFailed => t("포트 열기 실패", "Bind failed"),
        InvalidBridge => t("연결 정보 오류", "Profile error"),
        SettingsUnavailable => t("설정 접근 오류", "Settings error"),
        RuntimeFailed => t("브리지 시작 오류", "Bridge error"),
    }
}

/// Resource icons loaded via LoadIcon are shared for the lifetime of this module.
fn app_icon(module: HINSTANCE) -> HICON {
    unsafe {
        let icon = LoadIconW(module, 101usize as *const u16);
        if icon.is_null() {
            LoadIconW(null_mut(), IDI_APPLICATION)
        } else {
            icon
        }
    }
}

/// Keep the named mutex for the life of this GUI process. Names are local to
/// the current logon session. No IPC message contains a path or a credential.
pub fn window(
    class: &str,
    title: &str,
    proc: WNDPROC,
    dimensions: Option<(i32, i32)>,
) -> Result<HWND> {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide(format!("Local\\{class}")).as_ptr());
        if mutex.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            let existing = FindWindowW(wide(class).as_ptr(), null());
            if !existing.is_null() {
                if class == CONTROL {
                    ShowWindow(existing, SW_RESTORE);
                    SetForegroundWindow(existing);
                    let mut current = [0u16; 196];
                    let length =
                        GetWindowTextW(existing, current.as_mut_ptr(), current.len() as i32);
                    if length > 0 && String::from_utf16_lossy(&current[..length as usize]) != title
                    {
                        info(
                            existing,
                            t(
                                &format!(
                                    "다른 버전의 제어창이 이미 열려 있습니다.\n\n실행하려는 버전   {title}\n\n기존 창에서 작업을 마친 뒤 제어창만 닫고 다시 실행하세요. 브리지는 그대로 두셔도 됩니다."
                                ),
                                &format!(
                                    "A different Control Room is already open.\n\nRequested   {title}\n\nClose that window after finishing your work, then launch this version again. The Bridge may keep running."
                                ),
                            ),
                        );
                    }
                } else {
                    PostMessageW(existing, RELOAD, 0, 0);
                }
            }
            return Ok(null_mut());
        }
        let class_name = wide(class);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: proc,
            hInstance: instance,
            lpszClassName: class_name.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: app_icon(instance),
            hbrBackground: (COLOR_BTNFACE + 1) as _,
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let (w, h) = dimensions.unwrap_or((1, 1));
        let mut rect = RECT {
            right: w,
            bottom: h,
            ..Default::default()
        };
        AdjustWindowRect(&mut rect, style, 0);
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            wide(title).as_ptr(),
            style,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().into());
        }
        for (which, metric) in [(ICON_SMALL, SM_CXSMICON), (ICON_BIG, SM_CXICON)] {
            let px = GetSystemMetrics(metric);
            let icon = LoadImageW(
                instance,
                101usize as *const u16,
                IMAGE_ICON,
                px,
                px,
                LR_SHARED,
            );
            if !icon.is_null() {
                SendMessageW(hwnd, WM_SETICON, which as usize, icon as isize);
            }
        }
        Ok(hwnd)
    }
}

pub fn dispatch(dialog: HWND) {
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if dialog.is_null() || IsDialogMessageW(dialog, &msg) == 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
