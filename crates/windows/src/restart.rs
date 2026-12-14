//! Only visible desktop windows are eligible. Never target terminal sessions,
//! process trees or background workers by executable name.
use crate::native::{t, wide};
use anyhow::{Result, bail, ensure};
use std::{
    ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, process::Command, ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::*,
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::Threading::*,
    UI::{Shell::ShellExecuteW, WindowsAndMessaging::*},
};

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

struct App {
    process: Process,
    path: PathBuf,
    name: &'static str,
    package: Option<String>,
    windows: Vec<HWND>,
    pid: u32,
}

#[derive(Default)]
struct Desktop(Vec<App>);

fn desktop_name(file: &str, package: Option<&str>) -> Option<&'static str> {
    if file.eq_ignore_ascii_case("codex.exe")
        || (file.eq_ignore_ascii_case("chatgpt.exe")
            && package == Some("OpenAI.Codex_2p2nqsd0c76g0!App"))
    {
        Some("Codex")
    } else if file.eq_ignore_ascii_case("claude.exe") {
        Some("Claude")
    } else {
        None
    }
}

unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> i32 {
    unsafe {
        if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
            return 1;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let apps = &mut (*(param as *mut Desktop)).0;
        if let Some(app) = apps.iter_mut().find(|a| a.pid == pid) {
            app.windows.push(hwnd);
            return 1;
        }
        let handle = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if handle.is_null() {
            return 1;
        }
        let process = Process(handle);
        let mut buffer = [0u16; 1024];
        let mut n = buffer.len() as u32;
        if QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut n) == 0 {
            return 1;
        }
        let path = PathBuf::from(OsString::from_wide(&buffer[..n as usize]));
        let Some(file) = path.file_name().and_then(|n| n.to_str()) else {
            return 1;
        };
        if !file.eq_ignore_ascii_case("chatgpt.exe") && desktop_name(file, None).is_none() {
            return 1;
        }
        let mut id = [0u16; 1024];
        let mut len = id.len() as u32;
        let package = if GetApplicationUserModelId(handle, &mut len, id.as_mut_ptr())
            == ERROR_SUCCESS
            && len > 1
        {
            String::from_utf16(&id[..len as usize - 1]).ok()
        } else {
            None
        };
        if let Some(name) = desktop_name(file, package.as_deref()) {
            apps.push(App {
                process,
                path,
                name,
                package,
                windows: vec![hwnd],
                pid,
            });
        }
        1
    }
}

fn reopen(app: &App) -> Result<()> {
    for hwnd in &app.windows {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(*hwnd, &mut pid);
            ensure!(
                pid == app.pid && PostMessageW(*hwnd, WM_CLOSE, 0, 0) != 0,
                "Could not request window close"
            );
        }
    }
    ensure!(
        unsafe { WaitForSingleObject(app.process.0, 15_000) } == WAIT_OBJECT_0,
        "{}",
        t(
            "앱이 계속 실행 중입니다. 저장 후 메뉴에서 종료하고 직접 다시 여세요.",
            "App is still running. Save your work, quit the app from its menu and reopen it."
        )
    );
    if let Some(id) = &app.package {
        let target = wide(format!(r"shell:AppsFolder\{id}"));
        let result = unsafe {
            ShellExecuteW(
                null_mut(),
                std::ptr::null(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        ensure!(
            result as usize > 32,
            "Unable to reopen packaged desktop app"
        );
    } else {
        Command::new(&app.path).spawn()?;
    }
    Ok(())
}

pub fn selected(codex: bool, claude: bool) -> Result<String> {
    let mut desktop = Desktop::default();
    unsafe {
        EnumWindows(Some(collect), (&mut desktop as *mut Desktop) as isize);
    }
    let mut messages = vec![];
    for (name, requested) in [("Codex", codex), ("Claude", claude)] {
        if !requested {
            continue;
        }
        let mut matches = desktop.0.iter().filter(|a| a.name == name);
        let result = match (matches.next(), matches.next()) {
            (None, _) => t("열린 창 없음", "No visible window").to_owned(),
            (Some(a), None) => match reopen(a) {
                Ok(()) => t("다시 시작함", "Restarted").into(),
                Err(error) => error.to_string(),
            },
            _ => t(
                "여러 인스턴스가 있습니다. 직접 다시 시작하세요.",
                "Multiple instances. Please restart manually.",
            )
            .into(),
        };
        messages.push(format!("{name}  {result}"));
    }
    if messages.is_empty() {
        bail!("{}", t("앱을 선택하세요.", "Select an app."));
    }
    Ok(messages.join("\r\n"))
}

#[cfg(test)]
mod tests {
    use super::desktop_name;
    #[test]
    fn codex_package_requires_exact_identity_for_renamed_executable() {
        assert_eq!(desktop_name("ChatGPT.exe", None), None);
        assert_eq!(desktop_name("ChatGPT.exe", Some("Other.Package!App")), None);
        assert_eq!(
            desktop_name("ChatGPT.exe", Some("OpenAI.Codex_2p2nqsd0c76g0!App")),
            Some("Codex")
        );
        assert_eq!(desktop_name("Codex.exe", None), Some("Codex"));
        assert_eq!(desktop_name("Claude.exe", None), Some("Claude"));
    }
}
