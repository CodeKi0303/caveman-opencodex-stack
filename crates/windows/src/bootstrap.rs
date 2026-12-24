//! First-run provisioning over the user's registered OpenSSH connection.
use crate::{admin, native::t, ssh};
use anyhow::{Context, Result, bail, ensure};
use std::{fs::File, os::windows::process::CommandExt, process::Stdio};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const ARCHIVE: &str = "caveman-linux-x86_64.tar.gz";
// Pin the Linux release that ships next to ControlRoom.exe.
const SHA256: &str = "1f95dae263cc54964dfc4b7c3fe5b804ad76d879f4f3a299b04f91ff908dca19";
const CAVECTL_SHA256: &str = "e914a8a47e33bbb513dfc58813853fe6a93be1bda05abc4a9b643aacd41ab9c3";
const ISSUER_SHA256: &str = "f75ffbd56d9b9fdfd0ce70c1cc2f230bb8607c377c191c2ce761ad805cfffccc";
const SCRIPT: &str = include_str!("bootstrap.sh");

pub struct Readiness {
    pub supported: bool,
    pub ready: bool,
    pub legacy_issuer: bool,
    pub legacy_control: bool,
    pub home: String,
    pub owner: String,
    pub summary: String,
    pub lan: Option<std::net::Ipv4Addr>,
    // None is unavailable or failed. Only a validated empty array means zero.
    pub pods: Option<Vec<ssh::Pod>>,
}

fn problem(code: &str) -> &'static str {
    match code {
        "invalid_owner" | "missing_owner" => t(
            "SSH 로그인 계정과 홈 디렉터리를 확인하세요.",
            "Check the SSH login and its home directory.",
        ),
        "wrong_owner" => t(
            "SSH 로그인 계정이 변경되었습니다. 서버 준비에서 다시 연결하세요.",
            "The SSH login has changed. Reconnect from Server setup.",
        ),
        "os" | "arch" => t(
            "Ubuntu 24.04·26.04 또는 Debian 13의 Linux x86-64가 필요합니다.",
            "Use Ubuntu 24.04 or 26.04, or Debian 13, on Linux x86-64.",
        ),
        "systemd" => t(
            "SSH로 접속한 Linux 서버에서 systemd가 실행 중인지 확인하세요.",
            "Check that systemd is running on the Linux SSH host.",
        ),
        "home" => t(
            "소유자 계정의 홈 디렉터리와 소유권을 확인하세요.",
            "Check the owner's home directory and its ownership.",
        ),
        "checksum" => t(
            "Linux 패키지 해시가 일치하지 않습니다. 같은 Windows 릴리스에 포함된 파일을 사용하세요.",
            "The Linux archive checksum did not match. Use the archive from this Windows release.",
        ),
        "apt_update" | "apt_install" => t(
            "필수 패키지 설치에 실패했습니다. APT 저장소·잠금과 비대화형 패키지 설치 권한을 확인하세요.",
            "Package installation failed. Check APT repositories, locks and noninteractive server owner privileges.",
        ),
        "quadlet" => t(
            "Podman의 Quadlet 생성기를 설치한 뒤 다시 확인하세요.",
            "Install the Podman Quadlet generator and check again.",
        ),
        "subids" => t(
            "소유자에게 겹치지 않는 65,536개 이상의 subuid와 subgid 범위를 할당한 뒤 다시 확인하세요.",
            "Assign the owner non-overlapping subuid and subgid ranges of at least 65,536 entries, then check again.",
        ),
        "linger" => t(
            "이 서버에서 해당 계정의 systemd linger가 필요합니다.",
            "Ask the host server owner to enable systemd linger for this account.",
        ),
        "session" => t(
            "사용자 systemd와 D-Bus 세션을 시작한 뒤 다시 확인하세요.",
            "Start the owner's systemd user manager and D-Bus session and check again.",
        ),
        "controller" => t(
            "이 계정의 설치 도구를 갱신할 수 없습니다. 설치 기록과 cavectl 소유자, 기존 Pod 목록을 확인하세요. 새 Pod를 만들지 않았습니다.",
            "Could not update cavectl. Check the installation receipt, owner and existing Pod list. No new Pod was created.",
        ),
        "issuer" => t(
            "발급 도구를 업데이트하지 못했습니다. SSH 계정과 기존 설치 기록, 저장 공간을 확인하고 다시 접속하세요.",
            "Could not update the issuer. Check the SSH account, installation receipt and free space, then reconnect.",
        ),
        "installer" => t(
            "Linux 설치기가 완료되지 않았습니다. 기존 실행 파일 변경 여부와 사용자별 홈·systemd를 확인하세요.",
            "The Linux installer did not complete. Check existing binaries, the owner's home and the user systemd session.",
        ),
        _ => t(
            "호스트 검사 응답을 확인할 수 없습니다. Linux 호스트와 Bash 실행 가능 여부를 확인하세요.",
            "The host check returned no valid result. Verify the Linux host and its Bash installation.",
        ),
    }
}

fn ssh_failure(stderr: &[u8]) -> &'static str {
    let reason = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    if reason.contains("host key verification failed")
        || reason.contains("host identification has changed")
    {
        t(
            "SSH 호스트 키를 확인하세요. 서버의 지문을 확인하고 Windows OpenSSH에 등록한 뒤 다시 시도하세요.",
            "Verify the server fingerprint with its server owner and register the host key in Windows OpenSSH before retrying.",
        )
    } else if reason.contains("permission denied") {
        ssh::auth_error(&reason)
    } else if reason.contains("could not resolve") || reason.contains("no such host") {
        t(
            "서버 이름을 찾을 수 없습니다. SSH 별칭이나 주소를 확인하세요.",
            "Could not resolve the server. Check the SSH alias or address.",
        )
    } else {
        t(
            "SSH에 연결하지 못했습니다. 서버 주소·네트워크·OpenSSH 서비스를 확인하세요.",
            "SSH could not connect. Check the server address, network and OpenSSH service.",
        )
    }
}

fn issue_label(code: &str) -> Option<&'static str> {
    Some(match code {
        "netavark" => "netavark",
        "iptables" => "iptables",
        "aardvark-dns" => "aardvark-dns",
        "quadlet" => "Podman Quadlet",
        "subuid" => "subuid",
        "subgid" => "subgid",
        "session" => "systemd / D-Bus",
        "linger" => "systemd linger",
        "cavectl" => "cavectl",
        "caveman-client" => "caveman-client",
        "ca-certificates" => "ca-certificates",
        "podman" => "podman",
        "slirp4netns" => "slirp4netns",
        "uidmap" => "uidmap",
        "fuse-overlayfs" => "fuse-overlayfs",
        "dbus-user-session" => "dbus-user-session",
        "curl" => "curl",
        "openssl" => "openssl",
        _ => return None,
    })
}

fn decode(line: &str) -> Result<Readiness> {
    let invalid = problem("");
    let mut parts = line.split('|');
    ensure!(parts.next() == Some("CAVE2_HOST"), "{invalid}");
    let owner = parts
        .next()
        .filter(|s| !s.is_empty() && admin::owner(s))
        .context(invalid)?;
    let distro = match parts.next() {
        Some("ubuntu") => "Ubuntu",
        Some("debian") => "Debian",
        _ => bail!("{invalid}"),
    };
    let version = parts.next().context(invalid)?;
    ensure!(
        !version.is_empty()
            && version.len() <= 16
            && version.bytes().all(|b| b.is_ascii_digit() || b == b'.'),
        "{invalid}"
    );
    let raw = parts.next().context(invalid)?;
    let home = parts
        .next()
        .filter(|s| admin::issue_path(s) && (*s == "/root") == (owner == "root"))
        .context(invalid)?;
    ensure!(parts.next().is_none(), "{invalid}");
    let issues: Vec<_> = raw
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| issue_label(s).context(invalid))
        .collect::<Result<_>>()?;
    let ready = issues.is_empty();
    let detail = if ready {
        t("설치 도구 준비됨", "Management tools ready").to_string()
    } else {
        format!(
            "{} {}",
            t("준비할 항목", "Required setup"),
            issues.join(", ")
        )
    };
    Ok(Readiness {
        supported: true,
        ready,
        legacy_issuer: false,
        legacy_control: false,
        home: home.to_owned(),
        owner: owner.to_owned(),
        summary: format!("{distro} {version} x86-64 · {owner} · {detail}"),
        lan: None,
        pods: None,
    })
}

fn decode_inspection(stdout: &str, owner: &str) -> Result<Readiness> {
    let mut reports = stdout.lines().filter(|s| s.starts_with("CAVE2_HOST|"));
    let host = reports
        .next()
        .filter(|s| s.len() < 1024)
        .context(problem(""))?;
    ensure!(reports.next().is_none(), "{}", problem(""));
    let mut report = decode(host)?;
    ensure!(
        owner.is_empty() || report.owner == owner,
        "{}",
        problem("wrong_owner")
    );
    report.legacy_control = stdout.lines().any(|s| s == "CAVE2_CONTROL|legacy");
    report.legacy_issuer = stdout.lines().any(|s| s == "CAVE2_ISSUER|legacy");
    report.lan = stdout
        .lines()
        .find_map(|line| line.strip_prefix("CAVE2_LAN|"))
        .and_then(|ip| ip.parse::<std::net::Ipv4Addr>().ok())
        .filter(|ip| ip.is_private());
    if report.ready {
        let mut lists = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("CAVE2_PODS|"));
        if let Some(list) = lists.next()
            && lists.next().is_none()
            && list.len() <= 65536
            && !stdout.lines().any(|line| line == "CAVE2_LIST_FAILED")
        {
            report.pods = ssh::parse_pods(list.as_bytes()).ok();
        }
    }
    Ok(report)
}

fn archive_path() -> Result<std::path::PathBuf> {
    #[cfg(not(test))]
    {
        Ok(std::env::current_exe()?.with_file_name(ARCHIVE))
    }
    #[cfg(test)]
    {
        Ok(std::env::var_os("CAVEMAN_TEST_BUNDLE")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .join(ARCHIVE))
    }
}

pub(crate) fn open_archive() -> Result<File> {
    File::open(archive_path()?).with_context(|| {
        format!(
            "{} {ARCHIVE}",
            t(
                "제어창 옆에 필요한 파일",
                "Required next to ControlRoom.exe"
            )
        )
    })
}
pub(crate) fn client_pins() -> (&'static str, &'static str) {
    (SHA256, ISSUER_SHA256)
}

fn maintenance_command(
    owner: &str,
    command: &str,
    action: admin::Action,
    expected: &str,
) -> Result<String> {
    ensure!(
        !owner.is_empty() && admin::owner(owner),
        "Invalid SSH account"
    );
    let reviewed = if matches!(
        action,
        admin::Action::CheckUpdates | admin::Action::Update | admin::Action::Rollback
    ) {
        let (base, pin) = command
            .rsplit_once(" --fingerprint ")
            .context("Missing Pod fingerprint")?;
        ensure!(admin::fingerprint(pin), "Invalid Pod fingerprint");
        if action == admin::Action::Rollback {
            base.strip_suffix(" --image-only").unwrap_or(base)
        } else {
            base
        }
    } else {
        command
    };
    let core = match reviewed.strip_suffix(" --remove-image") {
        Some(core) if action == admin::Action::Delete => core,
        Some(_) => bail!("Invalid image cleanup option"),
        None => reviewed,
    };
    let words = core.split_ascii_whitespace().collect::<Vec<_>>();
    let value = match words.as_slice() {
        ["cavectl", "update", pod, "--check"]
            if action == admin::Action::CheckUpdates && *pod == expected =>
        {
            ""
        }
        ["cavectl", "update", pod, "--latest"]
            if action == admin::Action::Update && *pod == expected =>
        {
            ""
        }
        ["cavectl", "update", pod, "--image", image]
            if action == admin::Action::Update && *pod == expected =>
        {
            *image
        }
        ["cavectl", "rollback", pod] if action == admin::Action::Rollback && *pod == expected => "",
        ["cavectl", "status", pod] if action == admin::Action::Status && *pod == expected => "",
        [
            "cavectl",
            "delete",
            pod,
            "--confirm",
            confirm,
            "--fingerprint",
            fingerprint,
        ] if action == admin::Action::Delete && *pod == expected && *confirm == expected => {
            *fingerprint
        }
        _ => bail!("Invalid maintenance operation"),
    };
    ensure!(
        admin::command(action, expected, "", value, false).as_deref() == Some(core),
        "Invalid maintenance arguments"
    );
    let args = command
        .strip_prefix("cavectl ")
        .context("Missing operation")?;
    Ok(format!("{} {args}", script_command("maintenance", owner)))
}

pub(crate) fn maintenance(
    host: &str,
    owner: &str,
    command: &str,
    action: admin::Action,
    expected: &str,
) -> Result<Vec<u8>> {
    ensure!(admin::destination(host), "Invalid SSH account");
    let remote = maintenance_command(owner, command, action, expected)?;
    bundle(host, &remote, command, action, None)
}

pub(crate) fn network(
    host: &str,
    owner: &str,
    request: &crate::network::Request<'_>,
    upload: crate::network::Upload<'_>,
) -> Result<Vec<u8>> {
    ensure!(
        admin::destination(host) && !owner.is_empty() && admin::owner(owner),
        "Invalid SSH account"
    );
    let remote = format!(
        "{} {}",
        script_command("maintenance", owner),
        request.args(owner)?
    );
    bundle(
        host,
        &remote,
        "cavectl network",
        admin::Action::Status,
        upload.header()?,
    )
}

fn bundle(
    host: &str,
    remote: &str,
    command: &str,
    action: admin::Action,
    header: Option<String>,
) -> Result<Vec<u8>> {
    let mut ssh = ssh::openssh("ssh.exe", host)?;
    ssh.args(["-o", "ControlPath=none", "-T", "--", host, remote])
        .creation_flags(CREATE_NO_WINDOW);
    let mut archive = open_archive()?;
    let output = if let Some(header) = header {
        use std::io::Write;
        ensure!(
            command == "cavectl network" && header.len() <= caveman_pod_proxy::ca::MAX_WIRE + 514,
            "Invalid network input"
        );
        let mut child = ssh
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        let mut pipe = child.stdin.take().context("SSH input unavailable")?;
        let sent = pipe
            .write_all(header.as_bytes())
            .and_then(|_| std::io::copy(&mut archive, &mut pipe));
        drop(pipe);
        let result = child.wait_with_output()?;
        if result.status.success() {
            sent.context("Incomplete SSH upload")?;
        }
        result
    } else {
        ssh.stdin(Stdio::from(archive)).output()?
    };
    if !output.status.success() {
        if output.stdout.starts_with(b"CAVE2_ERROR|") {
            bail!(
                "{}",
                t(
                    "Linux 로그인 계정과 설치 도구를 확인하세요. 배포 ZIP 전체를 같은 폴더에 풀어 주세요.",
                    "Verify the Linux login and tools. Extract the complete release ZIP to one folder."
                )
            );
        }
        if command == "cavectl network" && output.status.code() != Some(255) {
            bail!("{}", crate::network::failure(&output.stderr));
        }
        bail!(
            "{}",
            ssh::failure(output.status.code(), &output.stderr, command, action)
        );
    }
    Ok(output.stdout)
}

fn script_command(mode: &str, owner: &str) -> String {
    let script = SCRIPT.replace("\r\n", "\n").replace('\'', "'\\''");
    format!(
        "exec bash -c '{script}' bootstrap {mode} '{owner}' {SHA256} {CAVECTL_SHA256} {ISSUER_SHA256}"
    )
}

fn run(host: &str, owner: &str, mode: &str) -> Result<Readiness> {
    ensure!(
        admin::destination(host),
        "{}",
        t(
            "SSH 주소나 별칭을 확인하세요.",
            "Check the SSH destination or alias."
        )
    );
    ensure!(admin::owner(owner), "{}", problem("invalid_owner"));
    let stdin = if mode == "inspect" {
        Stdio::null()
    } else {
        Stdio::from(open_archive()?)
    };
    let remote = script_command(mode, owner);
    let output = ssh::openssh("ssh.exe", host)?
        .args(["-o", "ControlPath=none", "-T", "--", host, &remote])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(stdin)
        .output()
        .context(t(
            "Windows OpenSSH 클라이언트를 확인하세요.",
            "Check the Windows OpenSSH client.",
        ))?;
    if output.status.code() == Some(255) {
        bail!("{}", ssh_failure(&output.stderr));
    }
    let stdout = std::str::from_utf8(&output.stdout).unwrap_or_default();
    let protocol = stdout
        .lines()
        .rev()
        .find(|line| line.starts_with("CAVE2_ERROR|") && line.len() < 512);
    if !output.status.success() {
        let code = protocol
            .and_then(|s| s.strip_prefix("CAVE2_ERROR|"))
            .unwrap_or("");
        let detail = problem(code);
        if mode == "inspect" {
            return Ok(Readiness {
                supported: false,
                ready: false,
                legacy_issuer: false,
                legacy_control: false,
                home: String::new(),
                owner: owner.into(),
                summary: detail.into(),
                lan: None,
                pods: None,
            });
        }
        bail!("{detail}");
    }
    decode_inspection(stdout, owner)
}

pub(crate) fn registered_pods(host: &str, owner: &str) -> Result<Vec<ssh::Pod>> {
    ensure!(
        admin::destination(host) && !owner.is_empty() && admin::owner(owner),
        "Invalid SSH account"
    );
    let remote = format!("{} list", script_command("maintenance", owner));
    let reply = bundle(host, &remote, "cavectl list", admin::Action::List, None)?;
    ssh::parse_pods(&reply)
}

pub fn inspect(host: &str, owner: &str) -> Result<Readiness> {
    let mut state = run(host, owner, "inspect")?;
    // An older controller cannot always list a Pod for which systemd
    // rejected the Quadlet. Inspect it with this ZIP without installing.
    if state.ready
        && state.legacy_control
        && state
            .pods
            .as_ref()
            .is_none_or(|items| items.iter().any(|p| !p.active))
        && let Ok(items) = registered_pods(host, &state.owner)
    {
        state.pods = Some(items);
    }
    Ok(state)
}

pub fn install(host: &str, owner: &str) -> Result<Readiness> {
    ensure!(!owner.is_empty(), "{}", problem("wrong_owner"));
    run(host, owner, "install")
}

pub fn update_controller(host: &str, owner: &str) -> Result<()> {
    ensure!(!owner.is_empty(), "{}", problem("wrong_owner"));
    let state = run(host, owner, "controller")?;
    ensure!(
        state.ready && !state.legacy_control && state.pods.is_some(),
        "{}",
        problem("controller")
    );
    Ok(())
}

pub fn update_issuer(host: &str, owner: &str) -> Result<Readiness> {
    ensure!(!owner.is_empty(), "{}", problem("wrong_owner"));
    let state = run(host, owner, "issuer")?;
    ensure!(!state.legacy_issuer, "{}", problem("issuer"));
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deletion_is_bound_to_the_checked_account_and_instance() -> Result<()> {
        use admin::Action::*;
        let id = "af".repeat(32);
        let command = admin::command(Delete, "demo", "", &id, false).unwrap();
        for user in ["root", "owner"] {
            let clean =
                maintenance_command(user, &format!("{command} --remove-image"), Delete, "demo")?;
            assert!(clean.ends_with(" --remove-image"));
            for opt in [
                " --remove-image --remove-image",
                " --force",
                " --remove-image;exit",
                "  --remove-image",
            ] {
                assert!(
                    maintenance_command(user, &format!("{command}{opt}"), Delete, "demo").is_err()
                );
            }
            assert!(
                maintenance_command(
                    user,
                    "cavectl rollback demo --remove-image",
                    Rollback,
                    "demo"
                )
                .is_err()
            );
            let remote = maintenance_command(user, &command, Delete, "demo")?;
            assert!(remote.starts_with("exec bash -c '"));
            assert!(remote.ends_with(&format!(
                "bootstrap maintenance '{user}' {SHA256} {CAVECTL_SHA256} {ISSUER_SHA256} delete demo --confirm demo --fingerprint {id}"
            )));
            assert!(remote.encode_utf16().count() < 30000);
        }
        for other in ["", "root x", "root'"] {
            assert!(maintenance_command(other, &command, Delete, "demo").is_err());
        }
        assert!(maintenance_command("root", &command, Delete, "other").is_err());
        assert!(maintenance_command("root", &command, Update, "demo").is_err());
        for bad in [
            command.replace("--confirm demo", "--confirm other"),
            command.replace("--fingerprint", "--image"),
            command.replace(&id, "short"),
            format!("{command} --force"),
            format!("{command}\n"),
        ] {
            assert!(maintenance_command("owner", &bad, Delete, "demo").is_err());
        }
        for (action, value) in [
            (Rollback, ""),
            (Update, "localhost/sample:v2"),
            (Update, ""),
            (CheckUpdates, ""),
        ] {
            let existing = admin::command(action, "demo", "", value, false).unwrap();
            assert!(maintenance_command("owner", &existing, action, "demo").is_err());
            assert!(
                maintenance_command(
                    "owner",
                    &format!("{existing} --fingerprint {id}"),
                    action,
                    "demo"
                )
                .is_ok()
            );
            for suffix in [
                " --force",
                " --remove-image",
                " --latest",
                " --check",
                " --image-only --image-only",
                ";exit",
            ] {
                assert!(
                    maintenance_command(
                        "owner",
                        &format!("{existing}{suffix} --fingerprint {id}"),
                        action,
                        "demo"
                    )
                    .is_err()
                );
            }
            assert_eq!(
                maintenance_command(
                    "owner",
                    &format!("{existing} --image-only --fingerprint {id}"),
                    action,
                    "demo"
                )
                .is_ok(),
                action == Rollback
            );
        }
        for (action, flag) in [(CheckUpdates, "--latest"), (Update, "--check")] {
            let mismatched = format!("cavectl update demo {flag} --fingerprint {id}");
            assert!(maintenance_command("owner", &mismatched, action, "demo").is_err());
        }
        Ok(())
    }

    #[test]
    fn root_and_regular_login_report_their_own_home() -> Result<()> {
        let root = decode("CAVE2_HOST|root|ubuntu|24.04|netavark,cavectl|/root")?;
        ensure!(root.supported && !root.ready && root.owner == "root" && root.home == "/root");
        let installed = decode("CAVE2_HOST|root|debian|13||/root")?;
        ensure!(installed.ready);
        let regular = decode("CAVE2_HOST|lab|ubuntu|24.04||/srv/lab")?;
        ensure!(regular.ready && regular.home == "/srv/lab");
        for path in ["/root/../home/other", "/home/other", "/tmp", "/root|junk"] {
            ensure!(decode(&format!("CAVE2_HOST|root|ubuntu|24.04||{path}")).is_err());
        }
        ensure!(decode("CAVE2_HOST|lab|ubuntu|24.04||/root").is_err());
        Ok(())
    }

    #[test]
    fn distinguish_empty_inventory_from_failed_or_incomplete_checks() -> Result<()> {
        let host = "CAVE2_HOST|root|ubuntu|24.04||/root";
        let decode = |tail: &str| decode_inspection(&format!("{host}\n{tail}"), "root");
        let empty = decode("CAVE2_LAN|192.168.1.5\nCAVE2_PODS|[]")?;
        assert!(!empty.legacy_issuer && !empty.legacy_control);
        let older = decode("CAVE2_CONTROL|legacy\nCAVE2_PODS|[]")?;
        assert!(older.legacy_control && !older.legacy_issuer && older.ready);
        let previous = decode("CAVE2_ISSUER|legacy\nCAVE2_PODS|[]")?;
        assert!(previous.legacy_issuer && previous.ready && previous.pods.is_some());
        assert_eq!(empty.lan, Some("192.168.1.5".parse()?));
        assert_eq!(empty.pods, Some(vec![]));
        for bad in [
            "",
            "CAVE2_LIST_FAILED",
            "CAVE2_PODS|[",
            "CAVE2_PODS|[{}]",
            "CAVE2_PODS|[]\nCAVE2_LIST_FAILED",
            "CAVE2_PODS|[]\nCAVE2_PODS|[]",
        ] {
            assert!(decode(bad)?.pods.is_none());
        }
        for bad in [
            "127.0.0.1",
            "0.0.0.0",
            "2001:db8::1",
            "203.0.113.5",
            "192.168.1.300",
        ] {
            assert!(decode(&format!("CAVE2_LAN|{bad}"))?.lan.is_none());
        }
        assert!(decode_inspection(host, "ordinary").is_err());
        assert!(decode(host).is_err());
        let missing = decode_inspection(
            "CAVE2_HOST|lab|debian|13|cavectl|/home/lab\nCAVE2_PODS|[]",
            "lab",
        )?;
        assert!(!missing.ready && missing.pods.is_none());
        let populated = decode(
            r#"CAVE2_PODS|[{"name":"lab","bind":"192.168.1.20","port":18788,"active":true}]"#,
        )?;
        assert_eq!(populated.pods.unwrap()[0].name, "lab");
        Ok(())
    }

    #[test]
    #[ignore = "requires a registered Linux SSH connection"]
    fn live_login_inspection() -> Result<()> {
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let owner = std::env::var("CAVEMAN_TEST_OWNER")?;
        let initial = inspect(&host, "")?;
        ensure!(
            initial.supported && initial.owner == owner,
            "Unexpected login or unsupported host: {}",
            initial.summary
        );
        let repeated = inspect(&host, &owner)?;
        ensure!(
            repeated.supported && initial.home == repeated.home && initial.ready == repeated.ready
        );
        if initial.ready {
            let pods = initial.pods.as_ref().context("Inventory unavailable")?;
            ensure!(repeated.pods.as_ref() == Some(pods), "Inventory mismatch");
            ensure!(
                ssh::pods(&host, &owner)? == *pods,
                "List and inspection mismatch"
            );
            println!(
                "Verified inventory size {}. Private LAN address detected = {}",
                pods.len(),
                initial.lan.is_some()
            );
        }
        if owner == "root" {
            ensure!(initial.home == "/root");
            ensure!(
                !["subuid", "subgid", "linger", "user session"]
                    .iter()
                    .any(|p| initial.summary.contains(p))
            );
        }
        let other = inspect(&host, "some-other-login")?;
        ensure!(
            !other.supported && other.summary == problem("wrong_owner"),
            "Account substitution should be rejected"
        );
        println!(
            "Verified owner: {}; home: {}; {}",
            initial.owner, initial.home, initial.summary
        );
        Ok(())
    }

    #[test]
    #[ignore = "read-only release validation on a registered Linux SSH connection"]
    fn live_verify_release_stream() -> Result<()> {
        use sha2::{Digest, Sha256};
        let host = std::env::var("CAVEMAN_TEST_SSH")?;
        let owner = std::env::var("CAVEMAN_TEST_OWNER")?;
        let path = archive_path()?;
        ensure!(
            format!("{:x}", Sha256::digest(std::fs::read(&path)?)) == SHA256,
            "Bundled archive mismatch"
        );
        // -O sends individual archive members only to the next reader. No
        // extraction to disk, installation, account changes or service calls.
        for script in [
            r#"test "$(tar -xzOf - bin/cavectl | sha256sum | cut -d' ' -f1)" = "$1""#,
            r#"test "$(tar -xzOf - bin/caveman-client | sha256sum | cut -d' ' -f1)" = "$2""#,
            r#"tar -xzOf - scripts/v2/install-linux.sh | bash -n"#,
        ] {
            let command = format!(
                "{} {CAVECTL_SHA256} {ISSUER_SHA256}",
                ssh::as_owner(&owner, script)?
            );
            let status = ssh::openssh("ssh.exe", &host)?
                .args(["-T", "--", &host, &command])
                .stdin(File::open(&path)?)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW)
                .status()?;
            ensure!(status.success(), "Archive check failed");
        }
        let mismatch = ssh::as_owner("some-other-login", "exit 0")?;
        let status = ssh::openssh("ssh.exe", &host)?
            .args(["-T", "--", &host, &mismatch])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()?;
        ensure!(status.code() == Some(122), "SSH account binding failed");
        Ok(())
    }
}
