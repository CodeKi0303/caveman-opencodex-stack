//! Windows OpenSSH asks this executable for a secret only when it needs one.
//! No credential is kept in the Control Room process or used as command stdin.
use crate::{
    admin,
    native::{t, wide},
    ssh,
};
use anyhow::Result;
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::Credentials::*,
    Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType, WriteFile},
    System::{
        Console::{GetStdHandle, STD_OUTPUT_HANDLE},
        Pipes::GetNamedPipeServerProcessId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};
use zeroize::Zeroizing;

const DESTINATION: &str = "CAVEMAN_SSH_UI_TARGET";

pub fn configure(command: &mut Command, host: &str) -> Result<()> {
    // Library tests using an already registered live target must stay noninteractive.
    if cfg!(test) {
        command.args(["-o", "BatchMode=yes"]);
    } else {
        configure_ui(command, host, &std::env::current_exe()?);
    }
    Ok(())
}

pub(super) fn configure_ui(command: &mut Command, host: &str, helper: &Path) {
    // Leave key selection, agent use, Port, User and HostName to Windows OpenSSH.
    // Use a single SSH connection. Never retry a remote command to prompt for a password.
    command
        .args([
            "-o",
            "BatchMode=no",
            "-o",
            "PreferredAuthentications=publickey,password,keyboard-interactive",
            "-o",
            "NumberOfPasswordPrompts=1",
        ])
        .env(DESTINATION, host)
        .env("SSH_ASKPASS", helper)
        .env("SSH_ASKPASS_REQUIRE", "force")
        .env_remove("SSH_ASKPASS_PROMPT");
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Login,
    Key,
}

fn classify(request: &str) -> Option<Kind> {
    let s = request.trim().to_ascii_lowercase();
    if s.starts_with("enter passphrase for key ") && s.ends_with(':') {
        Some(Kind::Key)
    } else if s.ends_with("'s password:") || s == "password:" || s.ends_with(") password:") {
        Some(Kind::Login)
    } else {
        // Never answer host trust, key confirmation, PIN or other interactive challenges.
        None
    }
}

fn secret_dialog(host: &str, kind: Kind) -> Option<Zeroizing<String>> {
    crate::native::language();
    let (title, detail) = match kind {
        Kind::Login => (
            t("SSH 로그인 암호", "SSH password"),
            t(
                "SSH 로그인 암호를 입력하세요. 이 암호는 저장되지 않습니다.",
                "Enter the SSH login password. It will not be saved.",
            ),
        ),
        Kind::Key => (
            t("SSH 키 암호", "SSH key passphrase"),
            t(
                "개인 키의 잠금을 해제하는 암호를 입력하세요. 이 암호는 저장되지 않습니다.",
                "Enter the passphrase to unlock the SSH key. It will not be saved.",
            ),
        ),
    };
    let caption = wide(format!("CaveCodex Hub  ·  {title}"));
    let message = wide(format!("{host}\n{detail}"));
    let target = wide(format!("Caveman SSH/{host}"));
    let ui = CREDUI_INFOW {
        cbSize: size_of::<CREDUI_INFOW>() as u32,
        pszMessageText: message.as_ptr(),
        pszCaptionText: caption.as_ptr(),
        ..Default::default()
    };
    let mut account = [0u16; CREDUI_MAX_USERNAME_LENGTH as usize + 1];
    let display = wide(host);
    account[..display.len()].copy_from_slice(&display);
    let mut password = Zeroizing::new([0u16; 257]);
    let flags = CREDUI_FLAGS_GENERIC_CREDENTIALS
        | CREDUI_FLAGS_ALWAYS_SHOW_UI
        | CREDUI_FLAGS_DO_NOT_PERSIST
        | CREDUI_FLAGS_EXCLUDE_CERTIFICATES
        | CREDUI_FLAGS_KEEP_USERNAME;
    let rc = unsafe {
        CredUIPromptForCredentialsW(
            &ui,
            target.as_ptr(),
            null(),
            0,
            account.as_mut_ptr(),
            account.len() as u32,
            password.as_mut_ptr(),
            password.len() as u32,
            null_mut(),
            flags,
        )
    };
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = password.iter().position(|c| *c == 0)?;
    Some(Zeroizing::new(String::from_utf16(&password[..len]).ok()?))
}

// Reject a terminal, file, or a pipe created by anything except the installed
// Windows OpenSSH client. Only the dedicated askpass channel carries the reply.
fn reply_pipe() -> Option<HANDLE> {
    let expected = ssh::system_openssh().ok()?.join("ssh.exe");
    unsafe {
        let pipe = GetStdHandle(STD_OUTPUT_HANDLE);
        let mut pid = 0;
        if GetFileType(pipe) != FILE_TYPE_PIPE || GetNamedPipeServerProcessId(pipe, &mut pid) == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&path[..n as usize]));
        (path.as_os_str().eq_ignore_ascii_case(expected.as_os_str())).then_some(pipe)
    }
}

fn reply(host: &str, prompt: impl FnOnce(&str, Kind) -> Option<Zeroizing<String>>) -> Option<()> {
    if !admin::destination(host) || std::env::var_os("SSH_ASKPASS_PROMPT").is_some() {
        return None;
    }
    let request = std::env::args_os()
        .skip(1)
        .map(|v| v.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    let kind = classify(&request)?;
    let pipe = reply_pipe()?;
    let secret = prompt(host, kind)?;
    if secret.is_empty() || secret.len() > 1023 || secret.contains(['\r', '\n', '\0']) {
        return None;
    }
    let mut sent = 0;
    let ok = unsafe {
        WriteFile(
            pipe,
            secret.as_ptr(),
            secret.len() as u32,
            &mut sent,
            null_mut(),
        )
    };
    (ok != 0 && sent as usize == secret.len()).then_some(())
}

pub fn dispatch() -> Option<i32> {
    let host = std::env::var_os(DESTINATION)?;
    Some(if reply(&host.to_string_lossy(), secret_dialog).is_some() {
        0
    } else {
        1
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_recognized_authentication_prompts() {
        assert_eq!(classify("user@host's password: "), Some(Kind::Login));
        assert_eq!(classify("(a@server) Password: "), Some(Kind::Login));
        assert_eq!(
            classify("Enter passphrase for key 'example': "),
            Some(Kind::Key)
        );
        for other in [
            "continue connecting (yes/no)?",
            "Confirm user presence",
            "Verification code:",
            "",
            "PIN:",
        ] {
            assert_eq!(classify(other), None);
        }
    }

    #[test]
    fn askpass_only_on_child_and_no_batch_override() {
        for name in ["ssh.exe", "scp.exe"] {
            let mut cmd = Command::new(name);
            configure_ui(&mut cmd, "test-alias", Path::new("ControlRoom.exe"));
            let options = cmd
                .get_args()
                .map(|v| v.to_string_lossy())
                .collect::<Vec<_>>();
            assert!(
                options
                    .iter()
                    .any(|v| v.starts_with("PreferredAuthentications=publickey,password"))
            );
            assert!(!options.iter().any(|v| v == "BatchMode=yes" || v == "-B"));
            assert!(
                cmd.get_envs()
                    .any(|(k, v)| k == "SSH_ASKPASS_REQUIRE" && v.is_some_and(|s| s == "force"))
            );
        }
    }
}
