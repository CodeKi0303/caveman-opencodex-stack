//! ssh.exe concatenates trailing arguments into a remote shell command.
//! Restrict every field independently before constructing that command.
use std::net::Ipv4Addr;

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Action {
    Probe,
    List,
    Install,
    Status,
    Start,
    Stop,
    Restart,
    Delete,
    CheckUpdates,
    Update,
    Rollback,
    HostStatus,
    HostUpdate,
    Devices,
    Revoke,
    Login,
    Callback,
    ClientStatus,
    ClientSync,
    ClientApply,
    ClientRestore,
    Issue,
}

pub fn destination(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value.split('@').count() <= 2
        && value.split('@').all(|part| {
            part.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
}

/// Empty before inspection, then the login reported by the SSH host.
pub fn owner(value: &str) -> bool {
    value.is_empty()
        || (value.len() <= 32
            && value.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
            && value
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-".contains(&c)))
}

pub fn pod(name: &str) -> bool {
    name.len() <= 31
        && name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn fingerprint(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|c| c.is_ascii_hexdigit())
}

pub fn device_id(id: &str) -> bool {
    (1..=52).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
pub fn issue_path(path: &str) -> bool {
    path.len() <= 512
        && path.starts_with('/')
        && !path.ends_with('/')
        && !path.split('/').any(|s| s == ".." || s == ".")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

fn image(value: &str) -> bool {
    value.len() <= 320
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/:@".contains(&b))
        && value.rsplit('/').next().is_some_and(|s| s.contains(':'))
}

pub fn exact_version(version: &str) -> bool {
    version.len() <= 48
        && version.split('.').count() == 3
        && version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

pub fn command(
    action: Action,
    name: &str,
    bind: &str,
    version: &str,
    forward: bool,
) -> Option<String> {
    use Action::*;
    match action {
        Probe => return Some(String::new()),
        List => return Some("cavectl list".into()),
        ClientStatus => return Some("caveman-client status".into()),
        ClientSync => return Some("caveman-client sync".into()),
        ClientApply => return Some("caveman-client apply".into()),
        ClientRestore => return Some("caveman-client restore".into()),
        HostStatus => return Some("cavectl host-codex status".into()),
        HostUpdate => {
            if !exact_version(version) {
                return None;
            }
            return Some(format!("cavectl host-codex update --version {version}"));
        }
        _ => {}
    }
    if !pod(name) {
        return None;
    }
    Some(match action {
        Install => {
            let ip = bind.parse::<Ipv4Addr>().ok()?;
            if !ip.is_private() {
                return None;
            }
            let auth = if forward { "forward" } else { "server" };
            let mut command = format!("cavectl install {name} --bind {ip} --auth {auth}");
            if !version.is_empty() {
                if !image(version) {
                    return None;
                }
                command.push_str(&format!(" --image {version}"));
            }
            command
        }
        Devices => format!("caveman-client devices {name}"),
        Revoke | Issue => {
            if !device_id(version) {
                return None;
            }
            if action == Issue {
                if !issue_path(bind) {
                    return None;
                }
                format!("caveman-client issue {name} {version} --out {bind} --password-stdin")
            } else {
                format!("caveman-client devices {name} --revoke {version}")
            }
        }
        Login => format!("cavectl login {name}"),
        Callback => format!("cavectl login-callback {name}"),
        Start => format!("cavectl start {name}"),
        Stop => format!("cavectl stop {name}"),
        Delete => {
            if !fingerprint(version) {
                return None;
            }
            format!("cavectl delete {name} --confirm {name} --fingerprint {version}")
        }
        Restart => format!("cavectl restart {name}"),
        Status => format!("cavectl status {name}"),
        Rollback => format!("cavectl rollback {name}"),
        CheckUpdates if version.is_empty() => format!("cavectl update {name} --check"),
        CheckUpdates => return None,
        Update if version.is_empty() => format!("cavectl update {name} --latest"),
        Update => {
            if !image(version) {
                return None;
            }
            format!("cavectl update {name} --image {version}")
        }
        _ => unreachable!(),
    })
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};
    #[test]
    fn delete_requires_both_a_pod_and_a_certificate_fingerprint() {
        let id = "f1".repeat(32);
        assert_eq!(
            command(Delete, "test-2", "", &id, false),
            Some(format!(
                "cavectl delete test-2 --confirm test-2 --fingerprint {id}"
            ))
        );
        for invalid in ["", "foo/bar", "../prod", "-all", "a b", "x;id", "lab-"] {
            assert!(command(Delete, invalid, "", &id, false).is_none());
        }
        for invalid in ["", &id[..63], &"z".repeat(64), &format!("{id};id")] {
            assert!(command(Delete, "test-2", "", invalid, false).is_none());
        }
    }

    #[test]
    fn client_settings_use_fixed_commands_without_remote_restart() {
        for (action, operation) in [
            (ClientStatus, "status"),
            (ClientSync, "sync"),
            (ClientApply, "apply"),
            (ClientRestore, "restore"),
        ] {
            assert_eq!(
                command(action, "unused;id", "ignored", "other", false).unwrap(),
                format!("caveman-client {operation}")
            );
        }
    }
    #[test]
    fn rejects_shell_and_option_injection() {
        for name in [
            "-oProxyCommand=bad",
            "foo@-bar",
            "u@foo@bar",
            "x;id",
            "x y",
            "x\n",
        ] {
            assert!(!destination(name));
        }
        assert!(destination("ops@nas-2.example.org"));
        assert!(command(Restart, "x;id", "", "", false).is_none());
        assert!(command(Install, "dev", "0.0.0.0", "", false).is_none());
        assert!(command(Update, "dev", "", "repo/name:tag$(whoami)", false).is_none());
        assert!(command(HostUpdate, "", "", "1.2.3;id", false).is_none());
    }
    #[test]
    fn owner_requires_a_local_login_name() {
        for invalid in [
            "0",
            "-u",
            ".user",
            "name@host",
            "a;id",
            "a b",
            "x\n",
            "$(id)",
        ] {
            assert!(!owner(invalid));
        }
        assert!(!owner(&"x".repeat(33)));
        for valid in ["", "user", "root", "cave-v2", "_service_3"] {
            assert!(owner(valid));
        }
        assert_eq!(command(Probe, "", "", "", false).as_deref(), Some(""));
    }
    #[test]
    fn install_image_is_optional_and_validated() {
        assert_eq!(
            command(Install, "dev", "192.168.1.2", "", false).unwrap(),
            "cavectl install dev --bind 192.168.1.2 --auth server"
        );
        assert_eq!(
            command(Install, "dev", "192.168.1.2", "localhost/stack:v2", false).unwrap(),
            "cavectl install dev --bind 192.168.1.2 --auth server --image localhost/stack:v2"
        );
        assert!(command(Install, "dev", "192.168.1.2", "foo:bar;id", false).is_none());
    }
    #[test]
    fn pod_updates_use_npm_by_default_and_only_accept_explicit_image_references() {
        for (action, flag) in [(CheckUpdates, "--check"), (Update, "--latest")] {
            assert_eq!(
                command(action, "dev", "", "", false),
                Some(format!("cavectl update dev {flag}"))
            );
            for bad in ["--check", "--latest", "latest", "org/app:v2 --force"] {
                assert!(command(action, "dev", "", bad, false).is_none());
            }
            assert!(command(action, "dev;id", "", "", false).is_none());
        }
        assert!(command(CheckUpdates, "dev", "", "org/app:v2", false).is_none());
    }
    #[test]
    fn separates_the_linux_host_and_pod() {
        assert_eq!(
            command(HostUpdate, "ignored", "", "1.2.3", false).unwrap(),
            "cavectl host-codex update --version 1.2.3"
        );
        assert_eq!(
            command(Update, "dev", "", "org/app:v2", false).unwrap(),
            "cavectl update dev --image org/app:v2"
        );
    }
}

#[cfg(test)]
mod remote_tests {
    use super::{Action::*, *};
    #[test]
    fn device_file_has_a_fixed_destination_and_stdin_password() {
        for path in ["opt/pc", "/tmp/../file", "/tmp/pc;id", "/tmp/pc file"] {
            assert!(command(Issue, "main", path, "pc", false).is_none());
        }
        assert_eq!(
            command(Issue, "main", "/home/admin/desk.cave", "desk", false).unwrap(),
            "caveman-client issue main desk --out /home/admin/desk.cave --password-stdin"
        );
    }
}

/// Rebuild the URL from a validated numeric LAN address. Never append query
/// strings, fragments, usernames or secrets from an enrollment document.
pub fn browser_url(origin: &str, port: u16) -> Option<String> {
    use std::net::{IpAddr, SocketAddr};
    if port < 1024 {
        return None;
    }
    let address = origin.strip_prefix("https://")?;
    let (ip, previous) = if let Ok(socket) = address.parse::<SocketAddr>() {
        (socket.ip(), socket.port())
    } else {
        let host = address
            .strip_prefix('[')
            .and_then(|value| value.strip_suffix(']'))
            .unwrap_or(address);
        (host.parse::<IpAddr>().ok()?, 443)
    };
    if previous == port
        || !match ip {
            IpAddr::V4(ip) => ip.is_private() || ip.is_loopback(),
            IpAddr::V6(ip) => ip.is_unique_local() || ip.is_loopback(),
        }
    {
        return None;
    }
    Some(format!("https://{}/", SocketAddr::new(ip, port)))
}

pub fn admin_port(input: &str) -> Option<u16> {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse::<u16>().ok().filter(|p| *p >= 1024)
}

#[cfg(test)]
mod console_tests {
    use super::*;
    #[test]
    fn opens_https_lan_ip_only_without_origin_credentials() {
        assert_eq!(
            browser_url("https://192.168.1.5:18787", 18801).as_deref(),
            Some("https://192.168.1.5:18801/")
        );
        assert_eq!(
            browser_url("https://[fd00::7]", 18801).as_deref(),
            Some("https://[fd00::7]:18801/")
        );
        for target in [
            "http://127.0.0.1",
            "https://192.168.0.2:18801",
            "https://user:pw@127.0.0.1",
            "https://10.1.2.3/?token=secret",
            "file:///C:/",
            "https://1.1.1.1",
        ] {
            assert!(browser_url(target, 18801).is_none());
        }
    }
    #[test]
    fn strict_port_validation() {
        assert_eq!(admin_port("18801"), Some(18801));
        for input in ["0", "80", "65536", "12 34", "1234;id", "-1024", ""] {
            assert_eq!(admin_port(input), None);
        }
    }
}
