//! Every operation runs as the authenticated SSH user. Recheck the login on reconnect.
use crate::{
    admin::{self, Action},
    native::t,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{
    ffi::OsString,
    io::Write,
    net::Ipv4Addr,
    os::windows::{ffi::OsStringExt, process::CommandExt},
    path::PathBuf,
    process::{Command, Stdio},
};
use windows_sys::Win32::System::{
    SystemInformation::GetSystemDirectoryW,
    Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW},
};
use zeroize::Zeroizing;

// The first positional argument is the inspected login, never a switch request.
const SESSION: &str = r#"
umask 077
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
expected=$1
shift
uid=$(id -u) || exit 121
login=$(id -un) || exit 121
[ -z "$expected" ] || [ "$login" = "$expected" ] || exit 122
if [ "$uid" = 0 ]; then
    [ "$login" = root ] && [ "$HOME" = /root ] || exit 121
    unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS
elif [ -d "/run/user/$uid" ]; then
    export XDG_RUNTIME_DIR="/run/user/$uid"
    export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"
fi
cd "$HOME" || exit 121
export PATH="$HOME/.local/bin:$PATH"
"#;

// The probe has no arguments and only reports the effective username.
const REMOTE: &str = r#"
if [ "$#" = 0 ]; then
    command -v cavectl >/dev/null || exit 127
    command -v caveman-client >/dev/null || exit 126
    id -un
    exit
fi
command -v "$1" >/dev/null || exit 127
exec "$@"
"#;

/// Only constant shell code belongs here. Pass validated CLI words as
/// positional arguments after the resulting command, never as script text.
pub fn as_owner(owner: &str, script: &'static str) -> Result<String> {
    ensure!(admin::owner(owner), "Invalid SSH account");
    let script = script.replace('\'', r#"'"'"'"#);
    Ok(format!(
        "exec /bin/sh -c '{SESSION}{script}' caveman '{owner}'"
    ))
}

fn remote_command(owner: &str, command: &str) -> Result<String> {
    ensure!(
        command.is_empty()
            || (matches!(
                command.split_once(' '),
                Some(("cavectl" | "caveman-client", _))
            ) && command
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" ._/:@-".contains(&c))),
        "Invalid SSH operation"
    );
    Ok(format!("{} {command}", as_owner(owner, REMOTE)?))
}

pub(crate) fn failure(
    code: Option<i32>,
    stderr: &[u8],
    command: &str,
    action: Action,
) -> &'static str {
    // Never embed remote output (including command errors or OAuth data) in UI messages.
    let message = String::from_utf8_lossy(stderr);
    match code {
        Some(255) if message.contains("Permission denied") => auth_error(&message),
        Some(255)
            if message.contains("Host key verification failed")
                || message.contains("HOST IDENTIFICATION HAS CHANGED") =>
        {
            t(
                "SSH 호스트 키 확인 실패. 서버 지문을 확인하고 Windows OpenSSH에 등록하세요.",
                "Host key verification failed. Verify the server fingerprint and register it with Windows OpenSSH.",
            )
        }
        Some(255) => t(
            "SSH 연결 실패. 서버 주소와 SSH 서비스, 등록된 키를 확인하세요.",
            "SSH connection failed. Check the host, SSH service and registered key.",
        ),
        Some(121) => t(
            "SSH 로그인 계정의 홈 경로를 확인하세요. root는 /root를 사용합니다.",
            "Check the SSH user's home directory. Root requires /root.",
        ),
        Some(122) => t(
            "SSH 로그인 계정이 변경되었습니다. 서버 준비에서 연결을 다시 확인하세요.",
            "The SSH login changed. Reconnect from Server setup.",
        ),
        Some(126) if action == Action::Probe => t(
            "cavectl은 확인했습니다. 같은 계정에 caveman-client를 설치하세요.",
            "Found cavectl. Install caveman-client under the same account.",
        ),
        Some(127) if command.starts_with("caveman-client ") => t(
            "SSH 연결 성공. 이 계정에서 caveman-client를 찾지 못했습니다. 계정과 ~/.local/bin 설치를 확인하세요.",
            "SSH connected, but caveman-client is missing. Check the account and its ~/.local/bin installation.",
        ),
        Some(127) => t(
            "SSH 연결 성공. 이 계정에서 cavectl을 찾지 못했습니다. Pod 소유자 계정과 ~/.local/bin 설치를 확인하세요.",
            "SSH connected, but cavectl is missing. Check the Pod owner's account and ~/.local/bin installation.",
        ),
        _ if matches!(
            action,
            Action::CheckUpdates | Action::Update | Action::Rollback
        ) && message.contains("Pod identity changed") =>
        {
            t(
                "같은 이름의 Pod 인증서가 바뀌었습니다. 이미지를 교체하지 않았습니다. 목록을 갱신하고 대상을 확인하세요.",
                "Pod identity changed. No image replacement was performed. Refresh the list and verify the target.",
            )
        }
        _ if matches!(action, Action::CheckUpdates | Action::Update)
            && message.contains("npm version check failed") =>
        {
            t(
                "npm 최신 안정 버전을 확인하지 못했습니다. 서버의 인터넷 연결과 프록시·CA 설정을 확인하세요.",
                "Could not check stable npm versions. Verify server connectivity, proxy and CA settings.",
            )
        }
        _ if action == Action::Update && message.contains("Pod package build failed") => t(
            "새 Pod 이미지 빌드에 실패했습니다. 패키지 호환성, 다운로드 경로와 서버 저장 공간을 확인하세요.",
            "Pod image build failed. Check package compatibility, download access and server disk space.",
        ),
        _ if action == Action::Delete && message.contains("selected Pod identity changed") => t(
            "Pod가 변경되어 삭제하지 않았습니다. 목록을 갱신한 뒤 다시 선택하세요.",
            "The selected Pod changed. Refresh the list and select it again.",
        ),
        _ if action == Action::Delete
            && (message.contains("refusing to") || message.contains("Quadlet differs")) =>
        {
            t(
                "서비스 또는 컨테이너가 선택한 Pod와 일치하지 않아 삭제를 중단했습니다.",
                "Deletion stopped because the service or container does not match this Pod.",
            )
        }
        _ if message.contains("Quadlet generation failed") => t(
            "서비스 생성에 실패했습니다. Podman과 Quadlet 버전을 확인하세요. 기존 등록은 복구했습니다.",
            "Unit generation failed. Check Podman and Quadlet versions. Registration was restored.",
        ),
        _ if message.contains("Pod service is changing state") => t(
            "서버가 시작 또는 종료 중입니다. 상태가 안정되면 목록을 갱신하고 다시 시도하세요.",
            "The service is changing state. Refresh after the transition and retry.",
        ),
        _ if action == Action::Delete
            && (message.contains("unrelated systemd")
                || message.contains("unrelated container")
                || message.contains("identity changed")
                || message.contains("Quadlet differs")) =>
        {
            t(
                "등록 정보와 서비스 또는 컨테이너가 일치하지 않아 삭제하지 않았습니다. 대상과 소유 계정을 확인하세요.",
                "Registration or ownership differs. Verify the Pod and its owner. Nothing was deleted.",
            )
        }
        _ if action == Action::Delete && message.contains("systemd service query unavailable") => {
            t(
                "서비스 관리자에 연결할 수 없어 삭제하지 않았습니다. 설치한 계정의 systemd 세션을 확인하세요.",
                "Cannot verify systemd. Check the owner's session before deleting.",
            )
        }
        _ if action == Action::Delete && message.contains("active requests remain") => t(
            "진행 중인 요청이 남아 있어 삭제하지 않았습니다. 요청이 끝나면 다시 시도하세요.",
            "Requests are still active. Try again when they finish.",
        ),
        _ if action == Action::Delete && message.contains("Pod registration recovery required") => {
            t(
                "데이터는 보존됐지만 서비스 등록을 확인해야 합니다. 같은 이름으로 재설치하지 마세요.",
                "Data was retained. Check the service registration before reusing this name.",
            )
        }
        _ if action == Action::Delete && message.contains("restart failed") => t(
            "Pod를 삭제하지 않았습니다. 목록에서 상태를 확인한 후 다시 시작하세요.",
            "The Pod was retained. Check its status and start it again.",
        ),
        _ if action == Action::Delete && message.contains("another cavectl operation") => t(
            "다른 서버 작업이 진행 중입니다. 작업이 끝나면 다시 시도하세요.",
            "Another operation is in progress. Try again when it finishes.",
        ),
        _ if action == Action::Delete => t(
            "삭제를 완료하지 못했습니다. 목록을 갱신하고 Pod 상태와 보관 폴더 권한을 확인하세요.",
            "Deletion could not be confirmed. Refresh the list and check Pod health and archive permissions.",
        ),
        _ if message.contains("refusing special file in state backup")
            || message.contains("state backup failed")
            || message.contains("state staging failed; original service restarted") =>
        {
            t(
                "상태 백업을 완료할 수 없어 업데이트를 중단했습니다. 기존 Pod 상태와 백업 대상의 특수 파일을 확인하세요.",
                "State backup failed. Check the current Pod and special files in its state directory.",
            )
        }
        _ if message.contains("recovery failed")
            || message.contains("old service could not restart") =>
        {
            t(
                "이미지 교체와 자동 복구를 모두 확인하지 못했습니다. 다시 설치하지 말고 Pod 상태와 보관된 백업부터 확인하세요.",
                "Could not verify deployment and recovery. Check Pod status and retained backups before retrying.",
            )
        }
        _ if message.contains("connection preflight failed") => t(
            "OpenCodex의 기존 연결을 확인할 수 없어 교체를 중단했습니다. Pod는 중지하지 않았습니다. 구성 확인에서 공급자 설정을 점검하세요.",
            "Unable to verify current OpenCodex connections. The Pod was not stopped. Check the current configuration.",
        ),
        _ if message.contains("deployment failed, previous instance restored")
            && (message.contains("OpenCodex connections changed")
                || message.contains("cannot verify preserved connections")) =>
        {
            t(
                "새 이미지에서 기존 연결을 확인할 수 없어 이전 이미지와 교체 직전 설정을 자동 복구했습니다. 로컬 모델을 다시 등록할 필요가 없습니다.",
                "Could not verify the same connections on the new image. The previous image and current settings were restored.",
            )
        }
        _ if message.contains("deployment failed, previous instance restored") => t(
            "새 이미지의 실행 확인에 실패해 이전 Pod를 복구했습니다.",
            "The new image failed its readiness check. The previous Pod has been restored.",
        ),
        _ if message.contains("instance directory or unit already exists")
            || message.contains("systemd service name already in use")
            || message.contains("container name in use") =>
        {
            t(
                "이 이름의 Pod나 서비스가 이미 있습니다. 목록을 다시 확인하거나 다른 이름을 입력하세요.",
                "A Pod or service already uses this name. Refresh the list or choose another name.",
            )
        }
        _ if message.contains("registered Pod port check failed") => t(
            "기존 Pod의 포트를 사용할 수 없습니다. 서버 LAN IP와 포트 점유 상태를 확인하세요. 기존 연결 주소는 변경하지 않았습니다.",
            "A registered endpoint is unavailable. Check the LAN address and port usage. Existing endpoints were not changed.",
        ),
        _ if message.contains("selected image does not support mapped Pod ports") => t(
            "이 이미지는 현재 Pod의 포트 배정을 지원하지 않습니다. 포함된 이미지나 호환 버전을 선택하세요.",
            "This image cannot use this Pod’s port layout. Choose the bundled image or a compatible version.",
        ),
        _ if message.contains("no available gateway port")
            || message.contains("no available admin port") =>
        {
            t(
                "자동 선택 범위에 빈 포트가 없습니다. 다른 사용 가능한 번호를 직접 입력하세요.",
                "No free port in the automatic range. Enter an available port manually.",
            )
        }
        _ if message.contains("already assigned or in use") => t(
            "지정한 포트를 이미 사용 중입니다. 다른 번호를 입력하거나 ‘충돌 시 자동 변경’을 켜세요.",
            "A requested port is busy. Use another number or select Switch if busy.",
        ),
        _ if message.contains("another cavectl operation") => t(
            "같은 계정의 서버 작업이 끝나지 않았습니다. 잠시 후 목록을 새로 고치고 다시 시도하세요.",
            "Another operation for this account is still running. Refresh the Pod list and retry.",
        ),
        _ if message.contains("cannot bind")
            || message.contains("no available port")
            || message.contains("is privileged or assigned") =>
        {
            t(
                "서버 LAN IP와 사용 가능한 포트를 확인하세요. 웹 포트는 비워 둘 수 있습니다.",
                "Check the server LAN IP and available ports. You can leave the web port blank.",
            )
        }
        _ if message.contains("installation retained for diagnosis") => t(
            "Pod가 등록됐지만 시작을 확인하지 못했습니다. 목록을 다시 확인하고 해당 Pod의 상태를 확인하세요.",
            "The Pod was registered but startup was not verified. Refresh the list and check its status.",
        ),
        _ if message.contains("maximum of five instances") => t(
            "이 SSH 계정에는 이미 Pod가 5개 있습니다. 서버 목록에서 기존 Pod를 선택하세요.",
            "This SSH account already owns five Pods. Choose one from the existing list.",
        ),
        _ if message.contains("No active device for this user")
            || message.contains("Invalid user link") =>
        {
            t(
                "같은 사용자의 기존 장치 ID를 찾을 수 없습니다. 이 Pod의 활성 장치인지 확인하세요.",
                "Use an active device ID belonging to this user on this Pod.",
            )
        }
        _ if message.contains("unexpected argument '--same-user-as'") => t(
            "서버 준비에서 발급 도구를 먼저 업데이트하세요.",
            "Update the issuer in Server setup before linking a device.",
        ),
        _ if message.contains("Admin endpoint not enabled") => t(
            "이 Pod에는 웹 포트가 없습니다. ‘원본 웹 편집 허용’을 끄고 일반 장치로 발급하세요.",
            "No web port is configured on this Pod. Clear Allow web editing and issue a regular device file.",
        ),
        _ if message.contains("Passphrase must have") => t(
            "서버의 이전 발급 도구가 암호를 거부했습니다. ‘발급 도구 업데이트’를 누른 뒤 다시 시도하세요.",
            "The old server tool rejected the password. Choose Update issuer and retry.",
        ),
        _ if message.contains("No passphrase line received") => t(
            "발급 도구에 암호 입력이 전달되지 않았습니다. SSH 연결을 확인하고 다시 시도하세요.",
            "The issuer did not receive the password input. Verify SSH connectivity and retry.",
        ),
        _ if message.contains("Invalid device or profile ID") => t(
            "장치 ID는 영문, 숫자, 하이픈, 밑줄로 1~52자까지 입력하세요.",
            "Use 1–52 letters, digits, hyphens or underscores for the device ID.",
        ),
        _ if action == Action::Issue
            && (message.contains("No space left") || message.contains("Disk quota exceeded")) =>
        {
            t(
                "Linux 계정의 여유 공간이나 디스크 할당량을 확인하세요.",
                "Check free space and disk quota for this Linux account.",
            )
        }
        _ if action == Action::Issue
            && (message.contains("Permission denied")
                || message.contains("Read-only file system")) =>
        {
            t(
                "SSH 계정에 쓰기 권한이 없습니다. 홈 폴더의 파일 경로와 Pod 장치 목록 권한을 확인하세요.",
                "The SSH account cannot write the file. Check the output folder and Pod registry permissions.",
            )
        }
        _ if action == Action::Issue
            && (message.contains("Invalid device registry")
                || message.contains("Missing or unsafe settings file")
                || message.contains("Invalid settings document")) =>
        {
            t(
                "Pod의 설정이나 장치 목록을 읽지 못했습니다. 선택한 서버의 상태와 파일 권한을 확인하세요.",
                "Could not read the Pod configuration or device registry. Check the selected Pod and file permissions.",
            )
        }
        _ if action == Action::Issue
            && (message.contains("Password derivation failed")
                || message.contains("Encryption failed")) =>
        {
            t(
                "서버에서 파일을 암호화하지 못했습니다. 사용 가능한 메모리를 확인하고 다시 시도하세요.",
                "The server could not encrypt the file. Check available memory and retry.",
            )
        }
        _ if message.contains("Device ID already exists") => t(
            "이미 등록된 장치 ID입니다. 새 ID를 입력하세요.",
            "That device ID already exists. Choose a new ID.",
        ),
        _ if message.contains("Will not overwrite") => t(
            "서버에 같은 이름의 파일이 있습니다. 새 경로를 입력하세요.",
            "The destination already exists. Choose a new server path.",
        ),
        _ if message.contains("Instance missing")
            || message.contains("No such file or directory") =>
        {
            t(
                "Pod 또는 경로를 찾지 못했습니다. 계정과 Pod 목록, 파일 경로를 확인하세요.",
                "Pod or path not found. Check the account, Pod list and file path.",
            )
        }
        _ if message.contains("systemctl") || message.contains("user manager unavailable") => t(
            "서비스 상태를 확인하지 못했습니다. 목록을 새로 고치고 서버에서 systemd 상태를 확인하세요.",
            "Service status could not be verified. Refresh the list and check systemd on the host.",
        ),
        _ if action == Action::Callback => t("로그인 콜백 전달 실패", "Login callback failed"),
        _ if action == Action::Issue => t(
            "발급 도구가 작업을 완료하지 못했습니다. 장치 목록에서 등록 여부를 먼저 확인한 뒤 서버 준비에서 도구를 확인하세요.",
            "The issuer did not finish. Check the device list before retrying, then verify the tools in Server setup.",
        ),
        _ => t(
            "원격 작업 실패. 실행 계정과 Pod 상태를 확인하세요.",
            "Remote operation failed. Check the account and Pod status.",
        ),
    }
}

pub fn auth_error(error: &str) -> &'static str {
    if error.to_ascii_lowercase().contains("password") {
        t(
            "SSH 인증을 취소했거나 거부되었습니다. 계정, SSH 키 또는 로그인 암호를 확인하고 다시 시도하세요.",
            "SSH authentication was cancelled or denied. Check the login, key or password and retry.",
        )
    } else {
        t(
            "SSH 인증이 거부되었습니다. 로그인 계정과 등록된 키를 확인하세요. 서버에서 암호 로그인을 허용하지 않을 수 있습니다.",
            "SSH authentication denied. Check the login and registered key. Password login may be disabled.",
        )
    }
}

pub fn system_openssh() -> Result<PathBuf> {
    let mut directory = [0u16; 1024];
    let len =
        unsafe { GetSystemDirectoryW(directory.as_mut_ptr(), directory.len() as u32) } as usize;
    ensure!(
        len > 0 && len < directory.len(),
        "Windows system directory unavailable"
    );
    Ok(PathBuf::from(OsString::from_wide(&directory[..len])).join("OpenSSH"))
}

pub fn openssh(binary: &str, host: &str) -> Result<Command> {
    ensure!(
        matches!(binary, "ssh.exe" | "scp.exe") && admin::destination(host),
        "Invalid OpenSSH program"
    );
    let folder = system_openssh()?;
    let mut ssh = Command::new(folder.join(binary));
    if binary == "scp.exe" {
        ssh.arg("-S").arg(folder.join("ssh.exe"));
    }
    crate::askpass::configure(&mut ssh, host)?;
    ssh.args([
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "UpdateHostKeys=no",
        "-o",
        "PermitLocalCommand=no",
        "-o",
        "ProxyCommand=none",
        "-o",
        "ProxyJump=none",
        "-o",
        "ControlPath=none",
        "-o",
        "ConnectTimeout=10",
        "-o",
        "ServerAliveInterval=15",
        "-o",
        "ServerAliveCountMax=2",
        "-o",
        "ForwardAgent=no",
        "-o",
        "ClearAllForwardings=yes",
    ]);
    Ok(ssh)
}

fn execute(
    destination: &str,
    owner: &str,
    command: &str,
    action: Action,
    secret: Zeroizing<String>,
) -> Result<Vec<u8>> {
    ensure!(
        admin::destination(destination),
        "{}",
        t("SSH 주소를 확인하세요.", "Check the SSH host.")
    );
    let mut ssh = openssh("ssh.exe", destination)?;
    ssh.args(["-T", "--", destination, &remote_command(owner, command)?]);
    let missing = t(
        "Windows OpenSSH 클라이언트를 확인하세요.",
        "Check the Windows OpenSSH client.",
    );
    if action == Action::Login {
        ssh.creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .context(missing)?;
        return Ok(Vec::new());
    }
    let mut child = ssh
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(
            if !secret.is_empty() || matches!(action, Action::Issue | Action::Callback) {
                Stdio::piped()
            } else {
                Stdio::null()
            },
        )
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context(missing)?;
    let sent = if let Some(mut pipe) = child.stdin.take() {
        pipe.write_all(secret.as_bytes())
            .and_then(|_| pipe.write_all(b"\n"))
    } else {
        Ok(())
    };
    drop(secret);
    let output = child.wait_with_output()?;
    if !output.status.success() {
        bail!(
            "{}",
            failure(output.status.code(), &output.stderr, command, action)
        );
    }
    sent?;
    Ok(output.stdout)
}

// This one-use encrypted file travels inside SSH. The password is generated
// on Windows and passed by stdin. Never print it, the file or SSH diagnostics.
const PAIR: &str = r#"
set -eu
umask 077
pod=$1
device=$2
port=$3
web=$4
linked=${5:-}
tmp=$(mktemp -d "$HOME/.caveman-pair.XXXXXXXX") || exit 121
trap 'rm -f -- "$tmp/device.caveconn"; rmdir -- "$tmp"' EXIT
set -- "$HOME/.local/bin/caveman-client" issue "$pod" "$device" --out "$tmp/device.caveconn" --port "$port" --password-stdin
if [ "$web" = yes ];then set -- "$@" --admin;fi
if [ -n "$linked" ];then set -- "$@" --same-user-as "$linked";fi
"$@" >/dev/null
cat "$tmp/device.caveconn"
"#;
pub(crate) enum PairAccess<'a> {
    Personal { web: bool },
    SameUser(&'a str),
}

/// Only an authenticated owner on the Pod host can confirm an original
/// registration. A remote child or a revoked entry must never authorize this.
pub(crate) fn has_registration(host: &str, owner: &str, pod: &Pod, device: &str) -> Result<bool> {
    ensure!(
        admin::device_id(device)
            && admin::pod(&pod.name)
            && !owner.is_empty()
            && admin::owner(owner),
        "Invalid registration check"
    );
    let cmd = admin::command(Action::Devices, &pod.name, "", "", false).context(invalid_reply())?;
    let raw = execute(host, owner, &cmd, Action::Devices, Zeroizing::default())?;
    let rows: Value = serde_json::from_slice(&raw).context(invalid_reply())?;
    let mut entries = rows
        .as_array()
        .context(invalid_reply())?
        .iter()
        .filter(|item| item["device"] == device);
    Ok(entries.next().is_some_and(|row| row["revoked"] == false) && entries.next().is_none())
}
pub(crate) fn pair(
    host: &str,
    owner: &str,
    pod: &Pod,
    device: &str,
    port: u16,
    access: PairAccess<'_>,
    password: &str,
) -> Result<Vec<u8>> {
    let (web, linked) = match access {
        PairAccess::Personal { web } => (web, ""),
        PairAccess::SameUser(id) => {
            ensure!(admin::device_id(id) && id != device, "Invalid group device");
            (false, id)
        }
    };
    ensure!(
        admin::destination(host)
            && !owner.is_empty()
            && admin::owner(owner)
            && admin::pod(&pod.name)
            && pod.active
            && device.starts_with("winpc")
            && admin::device_id(device)
            && port >= 1024
            && (!web || pod.admin_port.is_some()),
        "Invalid enrollment"
    );
    let command = format!(
        "{} {} {device} {port} {} {linked}",
        as_owner(owner, PAIR)?,
        pod.name,
        if web { "yes" } else { "no" }
    );
    let mut child = openssh("ssh.exe", host)?
        .args(["-T", "--", host, &command])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .map(|mut pipe| {
            pipe.write_all(password.as_bytes())
                .and_then(|_| pipe.write_all(b"\n"))
        })
        .transpose();
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "{}",
            failure(
                out.status.code(),
                &out.stderr,
                "caveman-client issue",
                Action::Issue
            )
        )
    }
    sent?;
    ensure!(
        (8..=128 * 1024).contains(&out.stdout.len()),
        "Invalid enrollment file"
    );
    Ok(out.stdout)
}

fn invalid_reply() -> &'static str {
    t(
        "서버 결과를 확인할 수 없습니다. 설치한 CLI 버전을 확인하세요.",
        "Could not interpret the result. Check the installed CLI version.",
    )
}

// The endpoint, model and optional credential are never interpolated in SSH.
// Bind even a read-only inspection to the selected Pod certificate.
pub(crate) fn oauth_child(
    host: &str,
    owner: &str,
    pod: &Pod,
    main: bool,
) -> Result<std::process::Child> {
    let fp = pod
        .fingerprint
        .as_deref()
        .filter(|s| admin::fingerprint(s))
        .context(invalid_reply())?;
    ensure!(
        pod.active
            && !pod.forward
            && admin::pod(&pod.name)
            && !owner.is_empty()
            && admin::owner(owner)
            && admin::destination(host),
        "{}",
        invalid_reply()
    );
    let operation = if main { "browser-login" } else { "pool-login" };
    let command = remote_command(
        owner,
        &format!(
            "cavectl pod-tools {} {operation} --fingerprint {fp}",
            pod.name
        ),
    )?;
    Ok(openssh("ssh.exe", host)?
        .args(["-T", "--", host, &command])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?)
}
pub fn pod_tools(
    host: &str,
    owner: &str,
    pod: &Pod,
    operation: &str,
    payload: Zeroizing<String>,
) -> Result<Value> {
    let fingerprint = pod
        .fingerprint
        .as_deref()
        .filter(|s| admin::fingerprint(s))
        .context(invalid_reply())?;
    ensure!(
        pod.active
            && admin::pod(&pod.name)
            && !owner.is_empty()
            && admin::owner(owner)
            && matches!(
                operation,
                "components" | "login" | "logout" | "test" | "add" | "probe" | "enable-pool"
            ),
        "{}",
        invalid_reply()
    );
    let mut command = format!(
        "cavectl pod-tools {} {operation} --fingerprint {fingerprint}",
        pod.name
    );
    if operation == "login" {
        execute(host, owner, &command, Action::Login, payload)?;
        return Ok(serde_json::json!({"ok":true}));
    }
    command.push_str(" --json");
    let reply = execute(host, owner, &command, Action::Status, payload)?;
    ensure!(reply.len() <= 4096, "{}", invalid_reply());
    json(&reply)
}

fn json(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| anyhow::anyhow!(invalid_reply()))
}

fn pod_name(row: &Value) -> Result<&str> {
    row["name"]
        .as_str()
        .filter(|s| admin::pod(s))
        .context(invalid_reply())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inactive {
    Missing,
    Failed,
    Retrying,
    Changing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pod {
    pub name: String,
    pub fingerprint: Option<String>,
    pub active: bool,
    pub inactive: Option<Inactive>,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub admin_port: Option<u16>,
    pub forward: bool,
}

impl Pod {
    fn parse(row: &Value) -> Result<Self> {
        let name = pod_name(row)?.to_owned();
        let ip = row["bind"]
            .as_str()
            .and_then(|s| s.parse::<Ipv4Addr>().ok())
            .filter(|ip| ip.is_private() || ip.is_loopback())
            .context(invalid_reply())?;
        let port = row["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .filter(|p| *p >= 1024)
            .context(invalid_reply())?;
        let active = row["active"].as_bool().context(invalid_reply())?;
        let inactive = match (active, &row["service_state"]) {
            (_, Value::Null) => None,
            (true, Value::String(s)) if s == "running" => None,
            (false, Value::String(s)) => match s.as_str() {
                "stopped" => None,
                "missing" => Some(Inactive::Missing),
                "failed" => Some(Inactive::Failed),
                "retrying" => Some(Inactive::Retrying),
                "changing" => Some(Inactive::Changing),
                _ => bail!("{}", invalid_reply()),
            },
            _ => bail!("{}", invalid_reply()),
        };
        let admin_port = match &row["admin_port"] {
            Value::Null => None,
            value => Some(
                value
                    .as_u64()
                    .and_then(|p| u16::try_from(p).ok())
                    .filter(|p| *p >= 1024 && *p != port)
                    .context(invalid_reply())?,
            ),
        };
        let forward = match row["auth"].as_str() {
            Some("forward") => true,
            Some("server") | None => false,
            _ => bail!("{}", invalid_reply()),
        };
        Ok(Self {
            name,
            fingerprint: row["fingerprint_sha256"]
                .as_str()
                .filter(|v| admin::fingerprint(v))
                .map(str::to_owned),
            active,
            inactive,
            ip,
            port,
            admin_port,
            forward,
        })
    }
    pub fn status(&self) -> &'static str {
        if self.active {
            t("실행 중", "Running")
        } else {
            match self.inactive {
                None => t("중지됨", "Stopped"),
                Some(Inactive::Missing) => t("생성 실패", "No unit"),
                Some(Inactive::Failed) => t("시작 실패", "Failed"),
                Some(Inactive::Retrying) => t("재시도 중", "Retrying"),
                Some(Inactive::Changing) => t("전환 중", "Changing"),
            }
        }
    }
    pub fn endpoint(&self) -> String {
        format!("https://{}:{}", self.ip, self.port)
    }
    pub fn label(&self) -> String {
        let admin = self
            .admin_port
            .map(|p| format!("  ·  {} {p}", t("웹 포트", "Web port")))
            .unwrap_or_default();
        format!(
            "{}  ·  {}  ·  {}{admin}",
            self.name,
            self.status(),
            self.endpoint()
        )
    }
}

pub fn parse_pods(bytes: &[u8]) -> Result<Vec<Pod>> {
    let rows = json(bytes)?;
    pod_rows(&rows)
}

fn pod_rows(rows: &Value) -> Result<Vec<Pod>> {
    let mut pods = Vec::<Pod>::new();
    for row in rows.as_array().context(invalid_reply())? {
        let pod = Pod::parse(row)?;
        ensure!(
            !pods.iter().any(|p| p.name == pod.name),
            "{}",
            invalid_reply()
        );
        pods.push(pod);
    }
    Ok(pods)
}

pub struct Deleted {
    pub name: String,
    pub archive: String,
    pub image_note: &'static str,
    pub pods: Option<Vec<Pod>>,
}

fn delete_receipt(bytes: &[u8], expected: &str) -> Result<Deleted> {
    let row = json(bytes)?;
    ensure!(
        row["deleted"].as_str() == Some(expected) && admin::pod(expected),
        "{}",
        invalid_reply()
    );
    let archive = row["archive"].as_str().context(invalid_reply())?;
    let (stamp, nonce) = archive
        .strip_prefix(&format!("{expected}-"))
        .and_then(|suffix| suffix.split_once('-'))
        .context(invalid_reply())?;
    ensure!(
        !stamp.is_empty()
            && stamp.len() <= 20
            && stamp.bytes().all(|b| b.is_ascii_digit())
            && nonce.len() == 10
            && nonce.bytes().all(|b| b.is_ascii_alphanumeric()),
        "{}",
        invalid_reply()
    );
    let pods = pod_rows(&row["pods"])
        .ok()
        .filter(|pods| !pods.iter().any(|pod| pod.name == expected));
    Ok(Deleted {
        name: expected.to_owned(),
        archive: archive.to_owned(),
        image_note: match row["image_cleanup"].as_str() {
            Some("removed") => t("서버 이미지 삭제 완료", "Server image removed"),
            Some("absent") => t("서버에 해당 이미지가 없습니다.", "Image already absent."),
            Some("shared_pod") => t(
                "다른 Pod가 사용해 이미지를 유지했습니다.",
                "Image kept for another Pod.",
            ),
            Some("shared_container") => t(
                "다른 컨테이너가 참조해 이미지를 유지했습니다.",
                "Another container still uses the image.",
            ),
            Some("other_tags") => t(
                "별도 태그가 있는 이미지는 유지했습니다.",
                "Image kept because it has other tags.",
            ),
            Some("custom") => t(
                "별도 설치한 이미지는 유지했습니다.",
                "Custom image retained.",
            ),
            Some("kept") | None => t("이미지를 유지했습니다.", "Image retained."),
            Some("failed") => t(
                "Pod는 삭제됐지만 이미지 정리에 실패했습니다.",
                "Pod deleted. Image removal failed.",
            ),
            _ => t(
                "Pod는 삭제됐습니다. 이미지 사용 여부를 확인하지 못했습니다.",
                "Pod deleted. Could not verify image cleanup.",
            ),
        },
        pods,
    })
}

pub fn delete_pod(host: &str, owner: &str, pod: &Pod, remove_image: bool) -> Result<Deleted> {
    let fingerprint = pod.fingerprint.as_deref().context(invalid_reply())?;
    let mut command = admin::command(Action::Delete, &pod.name, "", fingerprint, false)
        .context(invalid_reply())?;
    if remove_image {
        command.push_str(" --remove-image");
    }
    let bytes = crate::bootstrap::maintenance(host, owner, &command, Action::Delete, &pod.name)?;
    delete_receipt(&bytes, &pod.name).map_err(|_| {
        anyhow::anyhow!(t(
            "삭제 결과를 확인하지 못했습니다. 다시 시도하기 전에 서버 목록을 갱신하세요.",
            "Could not verify the deletion. Refresh the Pod list before retrying.",
        ))
    })
}

pub fn pods(host: &str, owner: &str) -> Result<Vec<Pod>> {
    let bytes = execute(
        host,
        owner,
        "cavectl list --json",
        Action::List,
        Zeroizing::default(),
    )?;
    parse_pods(&bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Deployment {
    Unchanged,
    Preserved { providers: usize, shared: bool },
    Restored,
}
impl Deployment {
    pub(crate) fn note(self) -> String {
        match self {
            Self::Unchanged => t(
                "이미 같은 이미지입니다. Pod를 재시작하지 않았습니다.",
                "Already on this image. No restart was needed.",
            )
            .into(),
            Self::Preserved { providers, shared } => {
                if shared {
                    t(&format!("기존 공급자 {providers}개와 공유 로컬 모델 연결 설정을 유지했습니다."),
                      &format!("Kept {providers} providers, including your shared local model connection.")).to_owned()
                } else {
                    t(
                        &format!("기존 공급자 {providers}개와 기기 연결 설정을 유지했습니다."),
                        &format!("Kept {providers} providers and this Pod's device settings."),
                    )
                    .to_owned()
                }
            }
            Self::Restored => t(
                "백업 당시 이미지와 설정을 복원했습니다. 계정과 모델을 확인하세요.",
                "Restored the backed-up image and settings. Check accounts and models.",
            )
            .into(),
        }
    }
    fn parse(data: &Value, action: Action, full: bool) -> Result<Self> {
        match data["mode"].as_str() {
            Some("unchanged") if action == Action::Update && !full => Ok(Self::Unchanged),
            Some("preserved") if !full && matches!(action, Action::Update | Action::Rollback) => {
                Ok(Self::Preserved {
                    providers: data["providers"]
                        .as_u64()
                        .filter(|n| (1..=2048).contains(n))
                        .context(invalid_reply())? as usize,
                    shared: data["shared"].as_bool().context(invalid_reply())?,
                })
            }
            Some("restored") if full && action == Action::Rollback => Ok(Self::Restored),
            _ => bail!("{}", invalid_reply()),
        }
    }
}
#[derive(Clone)]
pub(crate) struct UpdateCheck {
    pub changed: bool,
    pub rows: Vec<(&'static str, String, String)>,
}

impl UpdateCheck {
    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 4096, "{}", invalid_reply());
        let report = json(bytes)?;
        ensure!(report["ok"] == true, "{}", invalid_reply());
        let changed = report["changed"].as_bool().context(invalid_reply())?;
        let mut rows = Vec::new();
        for (label, key) in [
            ("OpenCodex", "opencodex"),
            ("Caveman", "caveman"),
            ("Codex CLI", "codex"),
            ("Bun", "bun"),
        ] {
            let read = |field: &str| {
                report[field][key]
                    .as_str()
                    .filter(|s| admin::exact_version(s))
                    .map(str::to_owned)
                    .context(invalid_reply())
            };
            rows.push((label, read("current")?, read("latest")?));
        }
        ensure!(
            changed == rows.iter().any(|(_, from, to)| from != to),
            "{}",
            invalid_reply()
        );
        Ok(Self { changed, rows })
    }
}

pub(crate) fn check_updates(host: &str, owner: &str, pod: &Pod) -> Result<UpdateCheck> {
    let pin = pod
        .fingerprint
        .as_deref()
        .filter(|v| pod.active && admin::fingerprint(v))
        .context(invalid_reply())?;
    let action = Action::CheckUpdates;
    let command = admin::command(action, &pod.name, "", "", false).context(invalid_reply())?;
    let bytes = crate::bootstrap::maintenance(
        host,
        owner,
        &format!("{command} --fingerprint {pin}"),
        action,
        &pod.name,
    )?;
    UpdateCheck::parse(&bytes)
}

pub(crate) fn deploy(
    host: &str,
    owner: &str,
    command: &str,
    action: Action,
    expected: &Pod,
) -> Result<(Pod, Deployment)> {
    let pin = expected
        .fingerprint
        .as_deref()
        .filter(|v| admin::fingerprint(v))
        .context(invalid_reply())?;
    ensure!(
        expected.active && matches!(action, Action::Update | Action::Rollback),
        "{}",
        invalid_reply()
    );
    let full = action == Action::Rollback && !command.ends_with(" --image-only");
    let command = format!("{command} --fingerprint {pin}");
    let bytes = crate::bootstrap::maintenance(host, owner, &command, action, &expected.name)?;
    let row = json(&bytes)?;
    let pod = Pod::parse(&row)?;
    ensure!(&pod == expected, "{}", invalid_reply());
    let result = Deployment::parse(&row["deployment"], action, full)?;
    Ok((pod, result))
}

pub fn pod_operation(
    host: &str,
    owner: &str,
    command: &str,
    action: Action,
    expected: &str,
) -> Result<Pod> {
    use Action::*;
    ensure!(
        matches!(action, Install | Status | Start | Stop | Restart)
            && admin::pod(expected)
            && command.starts_with("cavectl "),
        "Invalid Pod operation"
    );
    let bytes = if action == Status {
        crate::bootstrap::maintenance(host, owner, command, action, expected)?
    } else {
        execute(
            host,
            owner,
            &format!("{command} --json"),
            action,
            Zeroizing::default(),
        )?
    };
    let pod = Pod::parse(&json(&bytes)?)?;
    ensure!(pod.name == expected, "{}", invalid_reply());
    Ok(pod)
}

fn identifier(value: &Value) -> Result<&str> {
    value
        .as_str()
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 64
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        })
        .context(invalid_reply())
}

fn list(records: &Value, devices: bool) -> Result<String> {
    let rows = records.as_array().context(invalid_reply())?;
    if rows.is_empty() {
        let empty = if devices {
            t("등록된 장치가 없습니다.", "No devices registered.")
        } else {
            t(
                "이 계정에 설치된 Pod가 없습니다.",
                "No Pods installed for this user.",
            )
        };
        return Ok(empty.to_owned());
    }
    let mut lines = Vec::new();
    for row in rows {
        if devices {
            let id = identifier(&row["device"])?;
            let state = if row["revoked"].as_bool().context(invalid_reply())? {
                t("취소됨", "Revoked")
            } else {
                t("활성", "Active")
            };
            lines.push(format!("{id}  ·  {state}"));
        } else {
            lines.push(Pod::parse(row)?.label());
        }
    }
    Ok(lines.join("\r\n"))
}

pub fn run(
    destination: &str,
    owner: &str,
    command: &str,
    action: Action,
    secret: Zeroizing<String>,
) -> Result<String> {
    use Action::*;
    let mut command = command.to_owned();
    if command.starts_with("cavectl ") && !matches!(action, Login | Callback) {
        command.push_str(" --json");
    }
    let bytes = execute(destination, owner, &command, action, secret)?;
    summary(action, owner, &bytes)
}

pub fn summary(action: Action, owner: &str, bytes: &[u8]) -> Result<String> {
    use Action::*;
    match action {
        Probe => {
            let account = std::str::from_utf8(bytes).unwrap_or_default().trim();
            ensure!(
                !account.is_empty()
                    && admin::owner(account)
                    && (owner.is_empty() || owner == account),
                "{}",
                invalid_reply()
            );
            Ok(format!(
                "{}  ·  {account}\r\n{}",
                t("SSH 연결됨", "SSH connected"),
                t(
                    "cavectl과 caveman-client 확인 완료. Pod 목록을 확인하세요.",
                    "Found cavectl and caveman-client. Check the Pod list.",
                )
            ))
        }
        Login => Ok(t(
            "로그인 창의 주소를 브라우저에서 여세요. 완료 후 리디렉션 URL을 붙여 넣으세요.",
            "Open the URL in the login console, then paste the redirect URL.",
        )
        .into()),
        Callback => Ok(t(
            "콜백을 전달했습니다. 로그인 창에서 결과를 확인하세요.",
            "Callback submitted. Check the login console for the result.",
        )
        .into()),
        Issue => Ok(t(
            "서버에 암호화 파일을 저장했습니다.",
            "Encrypted file saved on the server.",
        )
        .into()),
        Revoke => Ok(t("장치 권한을 취소했습니다.", "Device access revoked.").into()),
        ClientApply | ClientRestore => Ok(t("완료", "Done").to_owned()),
        ClientSync => {
            let count = json(bytes)?["models"].as_u64().context(invalid_reply())?;
            Ok(format!(
                "{} {count}",
                t("동기화한 모델 수", "Models synced")
            ))
        }
        ClientStatus => {
            let record = json(bytes)?;
            let name = identifier(&record["profile"])?;
            let state = if record["applied"].as_bool().context(invalid_reply())? {
                t("설정 적용됨", "Settings applied")
            } else {
                t("기존 설정", "Original settings")
            };
            let port = record["port"].as_u64().context(invalid_reply())?;
            Ok(format!("{name}  ·  127.0.0.1:{port}  ·  {state}"))
        }
        HostStatus | HostUpdate => Ok(format!(
            "Codex CLI  {}",
            identifier(&json(bytes)?["version"])?
        )),
        List | Devices => list(&json(bytes)?, action == Devices),
        Delete | CheckUpdates => bail!("{}", invalid_reply()), // Require a bound maintenance request.
        Install | Start | Stop | Restart | Status | Update | Rollback => {
            Ok(Pod::parse(&json(bytes)?)?.label())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_preview_requires_all_four_exact_versions() -> Result<()> {
        let current = serde_json::json!({
            "opencodex":"2.100.22","caveman":"5.1.0","codex":"0.177.3","bun":"1.4.4"
        });
        let mut report =
            serde_json::json!({"ok":true,"changed":false,"current":current,"latest":current});
        let parse = |value: &Value| UpdateCheck::parse(value.to_string().as_bytes());
        assert!(!parse(&report)?.changed);
        report["changed"] = true.into();
        assert!(parse(&report).is_err());
        report["latest"]["codex"] = "0.180.0".into();
        let result = parse(&report)?;
        assert!(result.changed);
        assert_eq!(result.rows.len(), 4);
        assert_eq!(
            result.rows[2],
            ("Codex CLI", "0.177.3".into(), "0.180.0".into())
        );
        for invalid in ["", "latest", "5.0.1-beta", "1.2.3\nprivate"] {
            report["latest"]["bun"] = invalid.into();
            assert!(parse(&report).is_err());
        }
        report["latest"]["bun"] = "1.5.0".into();
        report["current"]["codex"] = Value::Null;
        assert!(parse(&report).is_err());
        Ok(())
    }

    #[test]
    fn require_explicit_recovery_and_a_verified_connection_receipt() -> Result<()> {
        use Action::*;
        let saved = serde_json::json!({"mode":"preserved","providers":2,"shared":true,"private":"ignore-me"});
        let full = serde_json::json!({"mode":"restored"});
        let same = serde_json::json!({"mode":"unchanged"});
        for action in [Update, Rollback] {
            let note = Deployment::parse(&saved, action, false)?;
            assert_eq!(
                note,
                Deployment::Preserved {
                    providers: 2,
                    shared: true
                }
            );
            assert!(!note.note().contains("ignore-me"));
            assert!(Deployment::parse(&full, action, false).is_err());
            assert!(Deployment::parse(&saved, action, true).is_err());
            assert!(Deployment::parse(&Value::Null, action, false).is_err());
            assert!(
                Deployment::parse(
                    &serde_json::json!({"mode":"preserved","providers":0,"shared":true}),
                    action,
                    false
                )
                .is_err()
            );
        }
        assert_eq!(
            Deployment::parse(&full, Rollback, true)?,
            Deployment::Restored
        );
        assert_eq!(
            Deployment::parse(&same, Update, false)?,
            Deployment::Unchanged
        );
        assert!(Deployment::parse(&full, Update, true).is_err());
        assert!(Deployment::parse(&same, Rollback, false).is_err());
        Ok(())
    }

    #[test]
    fn only_the_inspected_ssh_login_can_run_commands() {
        for name in ["", "root", "cave-v2"] {
            let cmd = remote_command(name, "cavectl list").unwrap();
            assert!(cmd.contains("exit 122"));
            assert!(cmd.ends_with(&format!("caveman '{name}' cavectl list")));
            assert!(!cmd.contains("runuser") && !cmd.contains("sudo "));
        }
        assert!(remote_command("name;id", "cavectl list").is_err());
        assert!(remote_command("user", "cavectl list;id").is_err());
    }

    #[test]
    fn deletion_checks_the_receipt_and_never_displays_untrusted_text() -> Result<()> {
        let ok = serde_json::json!({
            "deleted":"lab", "archive":"lab-1780000000-aB12345678","pods":[]
        });
        let parse = |v: &Value| delete_receipt(v.to_string().as_bytes(), "lab");
        assert_eq!(parse(&ok)?.pods, Some(vec![]));
        for (field, value) in [
            ("deleted", "other"),
            ("archive", "lab-1780000000-../private"),
            ("archive", "x-1780000000-aB12345678"),
            ("archive", "lab--abcdefghij"),
        ] {
            let mut bad = ok.clone();
            bad[field] = value.into();
            assert!(parse(&bad).is_err());
        }
        let mut notes = std::collections::HashSet::new();
        for key in [
            "removed",
            "absent",
            "shared_pod",
            "shared_container",
            "other_tags",
            "custom",
            "kept",
            "failed",
            "private-diagnostic",
        ] {
            let mut v = ok.clone();
            v["image_cleanup"] = key.into();
            let receipt = parse(&v)?;
            assert_eq!(receipt.pods, Some(vec![]));
            assert!(!receipt.image_note.contains("private-diagnostic"));
            assert!(notes.insert(receipt.image_note));
        }
        let mut incomplete = ok;
        incomplete["pods"] = Value::Null;
        assert!(parse(&incomplete)?.pods.is_none());
        incomplete["pods"] =
            serde_json::json!([{"name":"lab","active":true,"port":18788,"bind":"127.0.0.1"}]);
        assert!(parse(&incomplete)?.pods.is_none());
        assert!(
            !failure(Some(1), b"private-diagnostic", "", Action::Delete)
                .contains("private-diagnostic")
        );
        Ok(())
    }

    #[test]
    fn only_display_complete_validated_inventory() -> Result<()> {
        let row = r#"{"name":"lab","bind":"192.168.1.20","port":18788,"active":false}"#;
        let pods = parse_pods(format!("[{row}]").as_bytes())?;
        assert!(!pods[0].active);
        assert_eq!(pods[0].endpoint(), "https://192.168.1.20:18788");
        assert!(parse_pods(format!("[{row},{row}]").as_bytes()).is_err());
        for bad in [
            row.replace("lab", "B!"),
            row.replace("192.168.1.20", "0.0.0.0"),
            row.replace("18788", "80"),
            row.replace("18788", "65536"),
            row.replace("false", "1"),
        ] {
            assert!(parse_pods(format!("[{row},{bad}]").as_bytes()).is_err());
        }
        Ok(())
    }

    #[test]
    fn stopped_restarting_and_unregistered_units_are_distinct() -> Result<()> {
        let mut v =
            serde_json::json!({"name":"lab","bind":"127.0.0.1","port":18787,"active":false});
        let mut labels = std::collections::HashSet::new();
        for state in ["stopped", "missing", "failed", "retrying", "changing"] {
            v["service_state"] = state.into();
            let p = Pod::parse(&v)?;
            assert!(!p.active && labels.insert(p.status()));
        }
        v["service_state"] = "running".into();
        assert!(Pod::parse(&v).is_err());
        v["active"] = true.into();
        assert!(Pod::parse(&v)?.active);
        Ok(())
    }

    #[test]
    fn distinguish_missing_admin_port_from_other_issuance_failures() -> Result<()> {
        let base = serde_json::json!({"name":"lab", "active":true, "bind":"192.168.1.10",
            "port":18788, "auth":"forward", "admin_port":null});
        let regular = Pod::parse(&base)?;
        assert!(regular.forward && regular.admin_port.is_none());
        let mut admin = base.clone();
        admin["admin_port"] = 18801.into();
        assert_eq!(Pod::parse(&admin)?.admin_port, Some(18801));
        for bad in [0, 80, 18788, 70000] {
            admin["admin_port"] = bad.into();
            assert!(Pod::parse(&admin).is_err());
        }
        let mut messages = std::collections::HashSet::new();
        for reason in [
            "Admin endpoint not enabled",
            "Device ID already exists",
            "Will not overwrite an existing file",
            "Permission denied",
            "Passphrase must have",
            "Invalid device registry",
            "No space left on device",
            "Unknown",
        ] {
            let error = format!("{reason} private-diagnostic");
            let msg = failure(
                Some(1),
                error.as_bytes(),
                "caveman-client issue",
                Action::Issue,
            );
            assert!(!msg.contains("private-diagnostic"));
            assert!(messages.insert(msg));
        }
        Ok(())
    }
    #[test]
    fn diagnoses_missing_cli_and_rejects_raw_errors() {
        let untrusted = b"Permission denied: redacted-example";
        for exit in [120, 122, 123, 126, 127, 255, 1] {
            let diagnosis = failure(Some(exit), untrusted, "cavectl list", Action::List);
            assert!(!diagnosis.contains("redacted-example"));
        }
        assert!(failure(Some(127), b"", "cavectl list", Action::List).contains("cavectl"));
        assert!(
            failure(
                Some(127),
                b"",
                "caveman-client status",
                Action::ClientStatus
            )
            .contains("caveman-client")
        );
    }

    #[test]
    #[ignore = "requires a previously registered SSH target and a known test Pod"]
    fn live_ssh_probe_list_status() -> Result<()> {
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let owner = std::env::var("CAVEMAN_TEST_OWNER").unwrap_or_default();
        let pod = std::env::var("CAVEMAN_TEST_POD")?;
        ensure!(
            admin::destination(&host) && admin::owner(&owner) && admin::pod(&pod),
            "Invalid target"
        );
        let check = |action| {
            let command = admin::command(action, &pod, "", "", false).unwrap();
            run(&host, &owner, &command, action, Zeroizing::default())
        };
        let probe = check(Action::Probe)?;
        ensure!(owner.is_empty() || probe.contains(&owner), "Owner mismatch");
        ensure!(
            pods(&host, &owner)?.iter().any(|p| p.name == pod),
            "Test Pod not listed"
        );
        ensure!(check(Action::List)?.contains(&pod), "Pod list mismatch");
        let status = check(Action::Status)?;
        ensure!(
            status.starts_with(&pod)
                && (status.contains(t("실행 중", "Running"))
                    || status.contains(t("중지됨", "Stopped"))),
            "Pod status mismatch"
        );
        Ok(())
    }
}
