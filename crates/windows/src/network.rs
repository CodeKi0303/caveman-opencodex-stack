//! Verify the Pod directly from this PC without invoking the user's bridge,
//! credentials, browser, proxy or desktop app settings.
use crate::{admin, bootstrap, native::t, ssh::Pod};
use anyhow::{Context, Result, ensure};
use reqwest::blocking::Client;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{ErrorKind, Read},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket},
    time::Duration,
};
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Check,
    AllowGateway,
    AllowAdmin,
    AllowBoth,
    Revoke,
    AllowOutbound([u8; 32]),
    EnableOutboundAuto([u8; 32]),
    DisableOutboundAuto([u8; 32]),
    RevokeOutbound([u8; 32]),
    BeginProbe([u8; 32]),
    EndProbe([u8; 32]),
    UseProxy([u8; 32]),
    SetProxy([u8; 32]),
    UndoProxy([u8; 32]),
    ApplyCa([u8; 32]),
    RemoveCa([u8; 32]),
}
impl Change {
    pub(crate) fn ca(self) -> bool {
        matches!(self, Self::ApplyCa(_) | Self::RemoveCa(_))
    }
    pub(crate) fn proxy(self) -> bool {
        matches!(
            self,
            Self::UseProxy(_) | Self::SetProxy(_) | Self::UndoProxy(_)
        )
    }
    fn word(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::AllowGateway => "allow-gateway",
            Self::AllowAdmin => "allow-admin",
            Self::AllowBoth => "allow-both",
            Self::Revoke => "revoke",
            Self::AllowOutbound(_) => "allow-outbound",
            Self::EnableOutboundAuto(_) => "enable-outbound-auto",
            Self::DisableOutboundAuto(_) => "disable-outbound-auto",
            Self::RevokeOutbound(_) => "revoke-outbound",
            Self::BeginProbe(_) => "begin-probe",
            Self::EndProbe(_) => "end-probe",
            Self::UseProxy(_) => "use-proxy",
            Self::SetProxy(_) => "set-proxy",
            Self::UndoProxy(_) => "undo-proxy",
            Self::ApplyCa(_) => "apply-ca",
            Self::RemoveCa(_) => "remove-ca",
        }
    }
}

pub(crate) struct Request<'a> {
    pod: &'a Pod,
    source: Ipv4Addr,
    change: Change,
}
impl Request<'_> {
    pub(crate) fn args(&self, owner: &str) -> Result<String> {
        let p = self.pod;
        let pin = p
            .fingerprint
            .as_deref()
            .filter(|s| admin::fingerprint(s))
            .context(invalid())?;
        ensure!(
            p.active
                && admin::pod(&p.name)
                && p.ip.is_private()
                && p.port >= 1024
                && p.admin_port
                    .is_none_or(|port| port >= 1024 && port != p.port)
                && !owner.is_empty()
                && admin::owner(owner),
            "{}",
            invalid()
        );
        if self.change != Change::Check {
            let permitted = match self.change {
                Change::BeginProbe(_)
                | Change::EndProbe(_)
                | Change::ApplyCa(_)
                | Change::RemoveCa(_) => true,
                action if action.proxy() => owner != "root",
                _ => owner == "root",
            };
            ensure!(
                permitted && self.source.is_private() && self.source != p.ip,
                "{}",
                invalid()
            );
            if matches!(self.change, Change::AllowAdmin | Change::AllowBoth) {
                ensure!(p.admin_port.is_some(), "{}", invalid())
            }
        }
        let mut args = format!(
            "network {} {pin} {} {} {} {} {}",
            p.name,
            p.ip,
            p.port,
            p.admin_port.unwrap_or(0),
            self.source,
            self.change.word()
        );
        match self.change {
            Change::AllowOutbound(d)
            | Change::EnableOutboundAuto(d)
            | Change::DisableOutboundAuto(d)
            | Change::RevokeOutbound(d)
            | Change::BeginProbe(d)
            | Change::UseProxy(d)
            | Change::SetProxy(d)
            | Change::UndoProxy(d)
            | Change::ApplyCa(d)
            | Change::RemoveCa(d)
            | Change::EndProbe(d) => {
                use std::fmt::Write;
                args.push(' ');
                for b in d {
                    write!(args, "{b:02x}")?;
                }
            }
            _ => {}
        }
        Ok(args)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Online,
    Timeout,
    Refused,
    Unreachable,
    Tls,
    Unexpected,
    Maintenance,
    Http(u16),
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Endpoint {
    pub state: State,
    pub healthy: bool,
    pub blocked: bool,
    pub managed: bool,
}
impl Endpoint {
    pub fn online(self) -> bool {
        self.state == State::Online
    }
    fn allowed(self) -> bool {
        self.state == State::Timeout && self.healthy && !self.managed
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Report {
    pub pod: Pod,
    pub source: Ipv4Addr,
    pub gateway: Endpoint,
    pub admin: Option<Endpoint>,
    pub policy: String,
    pub can_revoke: bool,
    pub change: Change,
    pub changed: usize,
    pub outbound: Outbound,
    pub certificate: Vec<u8>,
    pub same_source: bool,
}
#[derive(Clone, Debug, Default)]
pub(crate) struct Outbound {
    pub ca: Option<caveman_pod_proxy::ca::State>,
    pub proxy: Option<caveman_pod_proxy::Plan>,
    pub failure: String,
    pub oauth: bool,
    pub auto: String,
    pub state: String,
    pub status: Option<u16>,
    pub policy: String,
    pub ip: Option<Ipv4Addr>,
    pub dns: Vec<Ipv4Addr>,
    pub https: Vec<Ipv4Addr>,
    pub review: [u8; 32],
    pub owned: usize,
    pub stale: bool,
    pub can_apply: bool,
}
impl Outbound {
    pub fn can_enable_auto(&self) -> bool {
        matches!(self.auto.as_str(), "off" | "paused" | "review" | "on")
            && self.policy == "ready"
            && self.ip.is_some()
            && !self.https.is_empty()
            && (self.can_apply || self.owned > 0)
            && (self.auto != "on" || self.stale)
    }
    pub fn can_disable_auto(&self) -> bool {
        matches!(self.auto.as_str(), "on" | "review" | "paused")
    }
    pub fn can_allow_fixed(&self) -> bool {
        self.can_apply && matches!(self.auto.as_str(), "off" | "")
    }
    pub fn domains(&self) -> &'static str {
        if self.oauth {
            "chatgpt.com, auth.openai.com"
        } else {
            "chatgpt.com"
        }
    }
    pub fn reachable(&self) -> bool {
        self.state == "tls"
    }
    fn parse(v: &Value, root: bool) -> Result<Self> {
        let bad = protocol_error();
        if v.is_null() {
            return Ok(Self::default());
        }
        let state = v["state"].as_str().context(bad)?;
        let failure = match v.get("error") {
            None | Some(Value::Null) => "",
            Some(code) => code
                .as_str()
                .filter(|s| {
                    state == "https"
                        && matches!(
                            *s,
                            "cert"
                                | "expired"
                                | "future"
                                | "hostname"
                                | "revoked"
                                | "signature"
                                | "auth"
                                | "denied"
                                | "reset"
                                | "refused"
                                | "timeout"
                                | "bypass"
                                | "resolve"
                                | "settings"
                                | "failed"
                        )
                })
                .context(bad)?,
        };
        let auto = match v.get("auto") {
            None => "",
            Some(x) => x
                .as_str()
                .filter(|m| matches!(*m, "off" | "on" | "paused" | "review" | "conflict"))
                .context(bad)?,
        };
        let oauth = match v.get("oauth") {
            Some(value) => value.as_bool().context(bad)?,
            None => false,
        };
        let policy = v["policy"].as_str().context(bad)?;
        let ip: Option<Ipv4Addr> = serde_json::from_value(v["ip"].clone()).ok().context(bad)?;
        let dns: Vec<Ipv4Addr> = serde_json::from_value(v["dns"].clone()).ok().context(bad)?;
        let https: Vec<Ipv4Addr> = serde_json::from_value(v["https"].clone())
            .ok()
            .context(bad)?;
        let status: Option<u16> = serde_json::from_value(v["http"].clone())
            .ok()
            .context(bad)?;
        let count = v["owned"].as_u64().filter(|x| *x <= 128).context(bad)? as usize;
        let can_apply = v["can_apply"].as_bool().context(bad)?;
        let stale = v["stale"].as_bool().context(bad)?;
        ensure!(
            matches!(state, "dns" | "https" | "tls" | "unknown")
                && (root || matches!(auto, "" | "off"))
                && (!matches!(auto, "on" | "paused") || count > 0)
                && matches!(
                    policy,
                    "ready"
                        | "owner"
                        | "source"
                        | "conflict"
                        | "policy"
                        | "probe"
                        | "proxy"
                        | "resolver"
                        | "resolve"
                        | "mapping"
                )
                && (state == "tls") == status.is_some()
                && status.is_none_or(|n| (100..=599).contains(&n))
                && (root || (!can_apply && count == 0 && policy != "ready"))
                && (!can_apply || (root && policy == "ready" && !https.is_empty() && ip.is_some()))
                && ip.is_none_or(|v| v.is_private())
                && dns.len() <= 4
                && https.len() <= 16
                && dns.iter().chain(https.iter()).all(|v| !v.is_unspecified()
                    && !v.is_loopback()
                    && !v.is_multicast()
                    && !v.is_broadcast()
                    && !v.is_link_local())
                && https
                    .iter()
                    .all(|v| !v.is_private() && !v.is_documentation())
                && (!stale || count > 0),
            "{bad}"
        );
        let hash = v["review"]
            .as_str()
            .filter(|s| admin::fingerprint(s))
            .context(bad)?;
        let mut review = [0u8; 32];
        for (n, part) in review.iter_mut().enumerate() {
            *part = u8::from_str_radix(&hash[2 * n..2 * n + 2], 16)
                .ok()
                .context(bad)?
        }
        Ok(Self {
            proxy: None,
            ca: None,
            failure: failure.into(),
            oauth,
            auto: auto.into(),
            state: state.into(),
            status,
            policy: policy.into(),
            ip,
            dns,
            https,
            review,
            owned: count,
            stale,
            can_apply,
        })
    }
}
impl Report {
    pub fn can_offer(&self, admin: bool) -> bool {
        self.policy == "ready"
            && if admin {
                self.admin.is_some_and(Endpoint::allowed)
            } else {
                self.gateway.allowed()
            }
    }
    pub fn selection(&self, gateway: bool, admin: bool) -> Option<Change> {
        if (gateway && !self.can_offer(false)) || (admin && !self.can_offer(true)) {
            return None;
        }
        match (gateway, admin) {
            (true, true) => Some(Change::AllowBoth),
            (true, false) => Some(Change::AllowGateway),
            (false, true) => Some(Change::AllowAdmin),
            _ => None,
        }
    }
}

fn invalid() -> &'static str {
    t(
        "Pod 정보가 달라졌거나 인증서를 확인할 수 없습니다. 목록을 갱신한 뒤 다시 검사하세요.",
        "Pod identity or certificate could not be verified. Refresh the list and check again.",
    )
}

fn protocol_error() -> &'static str {
    t(
        "서버의 네트워크 검사 결과를 읽지 못했습니다. 제어창과 같은 버전의 Linux 패키지로 다시 검사하세요.",
        "Invalid network report. Recheck with the Linux archive shipped with this version of Hub.",
    )
}

fn certificate_failure(message: &str) -> Option<&'static str> {
    let notes = [
        (
            "CA already trusted",
            "이 CA는 Pod에서 이미 신뢰하고 있습니다. 프록시만 검사하거나 다른 CA를 선택하세요.",
            "This CA is already trusted. Check the proxy alone or choose another CA.",
        ),
        (
            "CA recovery required",
            "복구가 끝나지 않았습니다. Pod 상태와 앱에서 추가한 CA를 확인하세요.",
            "Recovery was not confirmed. Check the Pod and its Hub-managed CA.",
        ),
        (
            "CA restored",
            "변경 후 검사에 실패해 기존 CA와 프록시 설정을 복원했습니다.",
            "Verification failed. Restored the prior CA and proxy settings.",
        ),
        (
            "CA settings changed",
            "Pod 설정 또는 CA가 변경됐습니다. 기존 파일을 유지했습니다. 다시 검사하세요.",
            "The Pod or CA settings changed. Existing files were preserved. Check again.",
        ),
        (
            "CA already applied",
            "같은 CA가 이미 적용되어 있습니다.",
            "This CA is already installed.",
        ),
        (
            "CA expired",
            "첨부한 CA가 만료됐습니다. 유효한 CA와 서버 시각을 확인하세요.",
            "The CA has expired. Check the CA and the server clock.",
        ),
        (
            "CA not yet valid",
            "첨부한 CA의 유효기간이 시작되지 않았습니다. 서버 시각과 시작일을 확인하세요.",
            "Check the server clock. The CA is not yet valid.",
        ),
        (
            "invalid CA attachment",
            "공개 CA 파일을 검증하지 못했습니다. 인증서를 다시 선택하세요.",
            "Could not verify the public CA. Choose the certificate again.",
        ),
        (
            "CA store unavailable",
            "이 Pod의 기존 인증서 목록을 확인할 수 없습니다. Pod 상태를 확인하세요.",
            "Could not read this Pod’s current trust store. Check the Pod status.",
        ),
        (
            "CA test cert",
            "첨부한 CA로 인증서 체인을 검증하지 못했습니다. 조직에서 받은 루트 및 중간 CA를 확인하세요. 설정은 그대로입니다.",
            "The selected CA could not validate the chain. Check the organization’s root and intermediate CA certificates. Settings unchanged.",
        ),
        (
            "test expired",
            "접속 대상의 인증서가 만료됐습니다. 서버 시각과 프록시 인증서 유효기간을 확인하세요.",
            "An upstream certificate expired. Check server time and the proxy certificate’s validity.",
        ),
        (
            "test future",
            "접속 대상 인증서의 유효기간이 시작되지 않았습니다. 서버 시각을 확인하세요.",
            "An upstream certificate is not yet valid. Check server time.",
        ),
        (
            "test hostname",
            "인증서의 이름과 접속 주소가 다릅니다. 프록시 주소와 인증서를 확인하세요.",
            "The certificate name does not match the destination. Check the proxy address and certificate.",
        ),
        (
            "test signature",
            "인증서 서명을 검증하지 못했습니다. 인증서 체인과 중복된 CA 이름을 확인하세요.",
            "The certificate signature could not be verified. Check the chain and duplicate CA names.",
        ),
        (
            "test revoked",
            "폐기된 인증서입니다. 조직에 새 인증서를 요청하세요.",
            "A certificate has been revoked. Ask your organization for a replacement.",
        ),
        (
            "CA test dns",
            "Pod의 DNS 조회가 실패했습니다. 프록시 주소와 DNS를 확인하세요.",
            "DNS lookup failed. Check the proxy address and DNS.",
        ),
        (
            "CA test denied",
            "HTTPS 요청이 거부되었습니다. 프록시 정책을 확인하세요. 저장하지 않았습니다.",
            "HTTPS was denied. Check the proxy policy. Nothing saved.",
        ),
        (
            "CA test auth",
            "프록시가 인증을 요청했습니다. 첨부한 CA는 저장하지 않았습니다.",
            "Proxy authentication is required. The CA was not saved.",
        ),
        (
            "CA test reset",
            "HTTPS 연결이 끊겼습니다. 프록시 경로를 확인하세요. 저장하지 않았습니다.",
            "The HTTPS connection was reset. Check the proxy route. Nothing saved.",
        ),
        (
            "CA test timeout",
            "HTTPS 연결 시간이 초과됐습니다. 프록시 포트를 확인하세요. 저장하지 않았습니다.",
            "HTTPS timed out. Check the proxy port. Nothing saved.",
        ),
        (
            "CA test",
            "첨부한 CA로 HTTPS 연결을 확인하지 못했습니다. 기존 설정을 유지했습니다.",
            "HTTPS verification with this CA failed. Existing settings preserved.",
        ),
    ];
    notes
        .iter()
        .find_map(|(key, ko, en)| message.contains(key).then(|| t(ko, en)))
}

fn proxy_failure(message: &str) -> Option<&'static str> {
    if let Some(reason) = certificate_failure(message) {
        return Some(reason);
    }
    let notes = [
        (
            "proxy recovery required",
            "프록시 설정 복구를 확인하지 못했습니다. Pod 상태와 upstream.env를 확인하세요.",
            "Proxy recovery could not be confirmed. Check the Pod and upstream.env.",
        ),
        (
            "proxy restored",
            "변경 후 검사에 실패해 이전 설정으로 복구했습니다. 기존 Pod를 다시 시작했습니다.",
            "Post-change verification failed. Restored the previous settings and restarted the Pod.",
        ),
        (
            "proxy startup check failed",
            "설정 변경 후 Pod의 준비 상태를 확인하지 못했습니다. 서버 상태를 다시 확인하세요.",
            "Could not confirm readiness after the change. Check the Pod status.",
        ),
        (
            "proxy test cert",
            "프록시 인증서 체인을 신뢰할 수 없습니다. ‘CA 인증서 첨부’에서 조직의 공개 CA를 선택한 뒤 다시 검사하세요.",
            "Untrusted proxy certificate chain. Choose Attach CA and select your organization’s public CA before retrying.",
        ),
        (
            "proxy test auth",
            "프록시 인증이 필요합니다. 인증정보가 없는 허용된 프록시를 사용하세요. 설정은 그대로입니다.",
            "The proxy requires authentication. Use an approved endpoint without credentials. Settings unchanged.",
        ),
        (
            "proxy test reset",
            "프록시를 사용해도 연결이 끊겼습니다. 이 Pod에서 허용된 프록시인지 확인하세요. 설정은 그대로입니다.",
            "The proxy connection was reset. Check access from this Pod. Settings unchanged.",
        ),
        (
            "proxy test timeout",
            "프록시 연결 시간이 초과됐습니다. 주소, 포트와 접속 경로를 확인하세요. 설정은 그대로입니다.",
            "Proxy timed out. Check the address, port and routing. Settings unchanged.",
        ),
        (
            "proxy test resolve",
            "Pod에서 프록시 이름을 찾지 못했습니다. 서버 DNS를 확인하세요. 설정은 그대로입니다.",
            "The Pod could not resolve the proxy. Check DNS. Settings unchanged.",
        ),
        (
            "proxy test refused",
            "프록시가 접속을 거부했습니다. Pod에서 접근 가능한 주소와 포트를 확인하세요. 설정은 그대로입니다.",
            "Proxy connection refused. Check the reachable address and port. Settings unchanged.",
        ),
        (
            "proxy test bypass",
            "기존 NO_PROXY가 검사 대상을 제외합니다. 기존 설정을 유지했습니다.",
            "Existing NO_PROXY excludes a test host. Settings unchanged.",
        ),
        (
            "proxy test denied",
            "프록시를 통한 HTTPS 요청이 거부됐습니다. 두 주소의 접근 정책을 확인하세요. 설정은 그대로입니다.",
            "HTTPS access was denied through the proxy. Check destination policies. Settings unchanged.",
        ),
        (
            "proxy test",
            "임시 프록시 검사에 실패했습니다. 기존 설정은 그대로입니다.",
            "The temporary proxy test failed. Settings unchanged.",
        ),
        (
            "proxy configuration",
            "서버에서 직접 관리하거나 변경한 프록시 설정을 덮어쓰지 않았습니다. 다시 검사하세요.",
            "Existing or modified proxy settings were preserved. Check again.",
        ),
        (
            "proxy plan changed",
            "서버 프록시 또는 Pod 정보가 변경됐습니다. 다시 검사하세요.",
            "The server proxy or Pod changed. Check again.",
        ),
        (
            "proxy permission denied",
            "해당 Pod를 만든 일반 Linux 계정으로 직접 SSH 연결한 뒤 다시 검사하세요.",
            "Connect directly using the non-root SSH account that owns this Pod.",
        ),
        (
            "invalid proxy input",
            "인증정보가 없는 HTTP 또는 HTTPS 프록시 주소만 입력하세요.",
            "Enter only an HTTP or HTTPS proxy address without credentials.",
        ),
    ];
    notes
        .iter()
        .find_map(|(key, ko, en)| message.contains(key).then(|| t(ko, en)))
}

pub(crate) fn failure(stderr: &[u8]) -> &'static str {
    let message = String::from_utf8_lossy(stderr);
    if let Some(note) = proxy_failure(&message) {
        return note;
    }
    if message.contains("invalid public certificate") {
        return t(
            "Pod의 공개 인증서 파일 소유자 또는 쓰기 권한이 올바르지 않습니다. 설치 계정에서 certs/server.crt 권한을 확인하세요.",
            "Check the owner and write permissions of certs/server.crt under the Pod login.",
        );
    }
    if message.contains("recovery required") {
        return t(
            "외부 통신 변경을 되돌렸는지 확인할 수 없습니다. 서버에서 UFW와 자동 갱신 상태를 확인하세요.",
            "Check the UFW rules and refresh timer on the server. Recovery was not confirmed.",
        );
    }
    if message.contains("outbound auto tool unavailable") {
        return t(
            "자동 갱신에 필요한 Linux 도구를 확인하지 못했습니다. Pod 구성에서 도구를 갱신하고 다시 검사하세요.",
            "The installed Linux tool could not be verified. Update it under Pod settings and recheck.",
        );
    }
    if message.contains("outbound auto registration conflict") || message.contains("outbound timer")
    {
        return t(
            "자동 갱신의 등록 상태와 systemd 설정을 확인하세요. 직접 편집한 설정은 덮어쓰지 않습니다.",
            "Check the managed timer and systemd configuration. Custom unit files will not be overwritten.",
        );
    }
    if message.contains("outbound plan changed") || message.contains("outbound plan unavailable") {
        return t(
            "Pod 또는 목적지 주소가 바뀌었습니다. 다시 검사한 뒤 허용 범위를 확인하세요.",
            "The Pod or destination changed. Check again before approving.",
        );
    }
    if message.contains("outbound HTTPS failed") {
        return t(
            "허용 후에도 HTTPS에 연결되지 않아 외부 통신 규칙을 복원했습니다. DNS 및 상위 방화벽을 확인하세요.",
            "HTTPS still failed. Outbound rules were reverted. Check DNS and upstream firewalls.",
        );
    }
    if message.contains("test in progress") {
        return t(
            "이 Pod에서 다른 검사가 진행 중입니다. 2분 후 다시 시도하세요.",
            "Another test is running. Try again in two minutes.",
        );
    }
    if message.contains("identity changed") || message.contains("certificate") {
        return invalid();
    }
    if message.contains("not active") || message.contains("managed container") {
        return t(
            "Pod 실행 상태를 확인하고 시작한 뒤 다시 검사하세요.",
            "Verify the Pod is running, then check again.",
        );
    }
    if message.contains("firewall recovery required") {
        return t(
            "방화벽 변경을 모두 되돌리지 못했습니다. 서버에서 UFW 규칙을 확인하세요.",
            "Could not undo every change. Review the server's UFW rules.",
        );
    }
    if message.contains("permission denied") || message.contains("prerequisites changed") {
        return t(
            "SSH 접속 IP 또는 방화벽 상태가 달라졌습니다. 다시 검사하세요.",
            "The SSH source or firewall changed. Check the connection again.",
        );
    }
    if message.contains("another cavectl operation") {
        return t(
            "다른 서버 작업이 끝난 뒤 다시 검사하세요.",
            "Wait for the other Pod operation, then retry.",
        );
    }
    t(
        "연결 검사 또는 방화벽 작업을 완료하지 못했습니다. 다시 검사하고 서버의 UFW 상태를 확인하세요.",
        "Could not complete the network operation. Run the check again and verify UFW on the server.",
    )
}

fn source_for(ip: Ipv4Addr, port: u16) -> Result<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    socket.connect((ip, port))?;
    match socket.local_addr()?.ip() {
        IpAddr::V4(addr) if !addr.is_unspecified() => Ok(addr),
        _ => anyhow::bail!("IPv4 unavailable"),
    }
}

fn tcp(ip: Ipv4Addr, port: u16) -> Option<State> {
    let addr = SocketAddr::from((ip, port));
    let e = TcpStream::connect_timeout(&addr, Duration::from_millis(2200)).err()?;
    Some(match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => State::Timeout,
        ErrorKind::ConnectionRefused => State::Refused,
        _ => State::Unreachable,
    })
}

fn http_client(der: &[u8], local: Ipv4Addr) -> Result<Client> {
    let ca = reqwest::Certificate::from_der(der)
        .ok()
        .context(invalid())?;
    Client::builder()
        .use_rustls_tls()
        .no_proxy()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .tls_built_in_root_certs(false)
        .add_root_certificate(ca)
        .tls_info(true)
        .local_address(IpAddr::V4(local))
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(5))
        .build()
        .ok()
        .context(invalid())
}

fn probe(client: &Client, der: &[u8], ip: Ipv4Addr, port: u16, admin: bool) -> State {
    let path = if admin { "/" } else { "/healthz" };
    let response = match client.get(format!("https://{ip}:{port}{path}")).send() {
        Ok(r) => r,
        Err(e) if e.is_timeout() || e.is_connect() => {
            return tcp(ip, port).unwrap_or(if e.is_timeout() {
                State::Unexpected
            } else {
                State::Tls
            });
        }
        Err(_) => return State::Unexpected,
    };
    if response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(|i| i.peer_certificate())
        != Some(der)
    {
        return State::Tls;
    }
    let status = response.status().as_u16();
    if admin {
        let challenge = response
            .headers()
            .get(reqwest::header::WWW_AUTHENTICATE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|s| s.get(..6).is_some_and(|v| v.eq_ignore_ascii_case("Basic ")));
        return if status == 401 && challenge {
            State::Online
        } else if status == 200 || status == 401 {
            State::Unexpected
        } else {
            State::Http(status)
        };
    }
    if status != 200 {
        return State::Http(status);
    }
    let mut body = Vec::new();
    if response.take(65537).read_to_end(&mut body).is_err() || body.len() > 65536 {
        return State::Unexpected;
    }
    match serde_json::from_slice::<Value>(&body) {
        Ok(v)
            if v["service"] == "caveman-lan-gateway"
                && v["ok"] == true
                && v["maintenance"].is_boolean() =>
        {
            if v["maintenance"] == true {
                State::Maintenance
            } else {
                State::Online
            }
        }
        _ => State::Unexpected,
    }
}

fn decode(req: &Request<'_>, owner: &str, bytes: &[u8]) -> Result<(Vec<u8>, Report)> {
    let bad = invalid();
    ensure!(bytes.len() <= 80 * 1024, "{bad}");
    let row: Value = serde_json::from_slice(bytes).ok().context(bad)?;
    let pod = req.pod;
    req.args(owner)?;
    ensure!(
        row["version"] == 1
            && row["pod"] == pod.name
            && row["bind"] == pod.ip.to_string()
            && row["port"] == pod.port
            && row.get("admin_port") == Some(&serde_json::json!(pod.admin_port))
            && row["client"] == req.source.to_string(),
        "{bad}"
    );
    let cert = row["certificate_der"].as_str().context(bad)?;
    ensure!(
        !cert.is_empty()
            && cert.len() <= 65536
            && cert.len().is_multiple_of(2)
            && cert.bytes().all(|b| b.is_ascii_hexdigit()),
        "{bad}"
    );
    let der = (0..cert.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&cert[n..n + 2], 16))
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()
        .context(bad)?;
    let hash = format!("{:x}", Sha256::digest(&der));
    ensure!(
        pod.fingerprint
            .as_deref()
            .is_some_and(|pin| pin.eq_ignore_ascii_case(&hash)),
        "{bad}"
    );
    let bad = protocol_error();
    let policy = row["fw"].as_str().context(bad)?;
    ensure!(
        matches!(
            policy,
            "ready"
                | "source"
                | "owner"
                | "inactive"
                | "unsupported"
                | "policy"
                | "mapping"
                | "conflict"
        ),
        "{bad}"
    );
    let source_ok = row["source_match"].as_bool().context(bad)?
        && req.source.is_private()
        && req.source != pod.ip;
    let root = owner == "root" && source_ok;
    let changed = row["changed"].as_u64().context(bad)?;
    let owned = row["owned"].as_u64().context(bad)?;
    ensure!(
        (root || (policy != "ready" && owned == 0))
            && (req.change != Change::Check || changed == 0)
            && changed <= 1024
            && owned <= 1024,
        "{bad}"
    );
    let parse = |node: &Value| -> Result<Endpoint> {
        Ok(Endpoint {
            state: State::Unreachable,
            healthy: node["healthy"].as_bool().context(bad)?,
            blocked: node["blocked"].as_bool().context(bad)?,
            managed: node["managed"].as_bool().context(bad)?,
        })
    };
    let gateway = parse(&row["gateway"])?;
    let admin = pod.admin_port.map(|_| parse(&row["admin"])).transpose()?;
    ensure!(admin.is_some() || row["admin"].is_null(), "{bad}");
    let mut outbound = Outbound::parse(&row["outbound"], root)?;
    if !row["proxy"].is_null() {
        let plan: caveman_pod_proxy::Plan = serde_json::from_value(row["proxy"].clone())
            .ok()
            .context(bad)?;
        ensure!(
            owner != "root"
                && source_ok
                && gateway.healthy
                && policy == "owner"
                && outbound.policy == "owner"
                && plan.valid()
                && (req.change == Change::Check || req.change.proxy() || req.change.ca()),
            "{bad}"
        );
        outbound.proxy = Some(plan);
    }
    if !row["ca"].is_null() {
        let state: caveman_pod_proxy::ca::State = serde_json::from_value(row["ca"].clone())
            .ok()
            .context(bad)?;
        ensure!(state.valid() && source_ok && gateway.healthy, "{bad}");
        outbound.ca = Some(state);
    }
    if req.change.ca() {
        ensure!(changed==0 && outbound.ca.as_ref().is_some_and(|s|s.pins.is_empty()==matches!(req.change,Change::RemoveCa(_))),"{bad}");
    }
    Ok((
        der.clone(),
        Report {
            pod: pod.clone(),
            source: req.source,
            gateway,
            admin,
            policy: policy.into(),
            can_revoke: root && owned > 0,
            change: req.change,
            changed: changed as usize,
            outbound,
            certificate: der,
            same_source: source_ok,
        },
    ))
}

fn both<T: Send>(pod: &Pod, probe: impl Fn(u16, bool) -> T + Sync) -> (T, Option<T>) {
    std::thread::scope(|scope| {
        let admin = pod.admin_port.map(|port| {
            let test = &probe;
            scope.spawn(move || test(port, true))
        });
        (
            probe(pod.port, false),
            admin.map(|worker| worker.join().expect("network worker")),
        )
    })
}

pub(crate) fn run(
    host: &str,
    owner: &str,
    pod: &Pod,
    change: Change,
    approved: Option<Ipv4Addr>,
) -> Result<Report> {
    run_with_input(host, owner, pod, change, approved, Upload::default())
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Upload<'a> {
    pub proxy: Option<&'a str>,
    pub ca: Option<&'a caveman_pod_proxy::ca::Bundle>,
}

impl Upload<'_> {
    pub(crate) fn header(self) -> Result<Option<String>> {
        ensure!(
            self.proxy
                .is_none_or(|s| caveman_pod_proxy::endpoint(s).is_ok_and(|v| v == s)),
            "Invalid proxy selection"
        );
        Ok(match self.ca {
            Some(ca) => Some(format!(
                "{}\n{}\n",
                self.proxy.unwrap_or_default(),
                ca.wire()
            )),
            None => self.proxy.map(|s| format!("{s}\n")),
        })
    }
}

pub(crate) fn run_with_input(
    host: &str,
    owner: &str,
    pod: &Pod,
    change: Change,
    approved: Option<Ipv4Addr>,
    upload: Upload<'_>,
) -> Result<Report> {
    ensure!(
        matches!(change, Change::ApplyCa(_)) == upload.ca.is_some()
            && (matches!(change, Change::ApplyCa(_))
                || matches!(change, Change::SetProxy(_)) == upload.proxy.is_some())
            && (owner != "root" || upload.proxy.is_none()),
        "Invalid proxy selection"
    );
    let source = source_for(pod.ip, pod.port).ok().context(t(
        "이 PC에서 서버로 가는 네트워크 경로가 없습니다. LAN 연결을 확인하세요.",
        "No route from this PC to the Pod. Check the LAN connection.",
    ))?;
    ensure!(
        change == Change::Check || approved == Some(source),
        "{}",
        t(
            "이 PC의 IP가 바뀌었습니다. 다시 검사하세요.",
            "This PC's IP changed. Check again."
        )
    );
    let req = Request {
        pod,
        source,
        change,
    };
    req.args(owner)?;
    // Run TCP first so a just-created Pod can produce a matching UFW record.
    // Never infer TLS success from a listening TCP port.
    if change == Change::Check {
        let _ = both(pod, |port, _| tcp(pod.ip, port));
    }
    let bytes = bootstrap::network(host, owner, &req, upload)?;
    let (der, mut report) = decode(&req, owner, &bytes)?;
    if let Some(ca) = upload.ca {
        ensure!(
            report
                .outbound
                .ca
                .as_ref()
                .is_some_and(|r| r.pins == ca.pins()),
            "{}",
            protocol_error()
        );
    }
    let client = http_client(&der, source)?;
    let (gateway, admin) = both(pod, |port, admin| probe(&client, &der, pod.ip, port, admin));
    report.gateway.state = gateway;
    if let (Some(a), Some(state)) = (&mut report.admin, admin) {
        a.state = state
    }
    Ok(report)
}

pub(crate) fn lease(
    host: &str,
    owner: &str,
    report: &Report,
    digest: [u8; 32],
    begin: bool,
) -> Result<()> {
    ensure!(
        report.same_source && source_for(report.pod.ip, report.pod.port)? == report.source,
        "{}",
        invalid()
    );
    let req = Request {
        pod: &report.pod,
        source: report.source,
        change: if begin {
            Change::BeginProbe(digest)
        } else {
            Change::EndProbe(digest)
        },
    };
    let raw = bootstrap::network(host, owner, &req, Upload::default())?;
    let v: Value = serde_json::from_slice(&raw).ok().context(invalid())?;
    ensure!(
        v["test_lease"] == true
            && v["pod"] == report.pod.name
            && v["forward"] == report.pod.forward,
        "{}",
        invalid()
    );
    Ok(())
}
