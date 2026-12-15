//! One private browser session. Only the selected Pod or CLI holds the PKCE verifier and
//! credentials. Neither leg is a tunnel or a general-purpose HTTP proxy.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Url;
use serde_json::Value;
use sha2::{Digest, Sha256};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream},
    process::Child,
    sync::{
        atomic::AtomicU8,
        mpsc::{self, Receiver},
    },
    thread,
    time::Instant,
};
use zeroize::Zeroize;
mod device;
#[cfg(test)]
mod tests;

pub(super) const CHANGED: u32 = WM_APP + 103;
const IDLE: u8 = 0;
const PREPARE: u8 = 1;
const BROWSER: u8 = 2;
const EXCHANGE: u8 = 3;
const CANCELLING: u8 = 4;
const CLIENT_DIGEST: &str = "584341c2f0e88ad1f7c6856553d81dc4776ff42c43951daed3e2d8d91552eaa2";
const CALLBACK: &str = "http://localhost:1455/auth/callback";
const IPV4_CALLBACK: &str = "http://127.0.0.1:1455/auth/callback";
const AUTH: &str = "https://auth.openai.com/oauth/authorize?";
const LIMIT: usize = 16 * 1024;
static DEVICE: AtomicU8 = AtomicU8::new(0);
pub(super) fn device() -> u8 {
    DEVICE.load(Ordering::Acquire)
}
static PHASE: AtomicU8 = AtomicU8::new(IDLE);
pub(super) fn phase() -> u8 {
    PHASE.load(Ordering::Acquire)
}
pub(super) fn progress() -> Option<&'static str> {
    match phase() {
        PREPARE if device() != 0 => Some(t(
            "기기의 Codex 설치와 로그인 상태를 확인합니다.",
            "Checking Codex CLI and sign-in on this device.",
        )),
        EXCHANGE if device() != 0 => Some(t(
            "기기에서 Codex CLI 로그인을 확인합니다.",
            "Confirming Codex CLI sign-in on the device.",
        )),
        PREPARE => Some(t(
            "선택한 Pod에서 Codex OAuth를 준비합니다.",
            "Preparing OAuth in the selected Pod.",
        )),
        BROWSER => Some(t(
            "기본 브라우저에서 OpenAI 로그인을 완료하세요. 이 창에서 결과를 자동으로 확인합니다.",
            "Sign in with OpenAI in your browser. Results are checked automatically.",
        )),
        EXCHANGE => Some(t(
            "Pod에서 인증을 마치고 OpenCodex 계정을 확인합니다.",
            "Finishing sign-in on the Pod and checking the OpenCodex account.",
        )),
        CANCELLING => Some(t(
            "진행 중인 로그인만 취소합니다.",
            "Cancelling the pending sign-in.",
        )),
        _ => None,
    }
}
fn notify(h: usize) {
    unsafe {
        PostMessageW(h as HWND, CHANGED, 0, 0);
    }
}
pub(super) fn cancel(h: usize) -> bool {
    if PHASE
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |p| {
            matches!(p, PREPARE | BROWSER).then_some(CANCELLING)
        })
        .is_ok()
    {
        notify(h);
        return true;
    }
    false
}
struct Clear;
impl Drop for Clear {
    fn drop(&mut self) {
        DEVICE.store(0, Ordering::Release);
        PHASE.store(IDLE, Ordering::Release);
    }
}
fn transition(h: usize, from: u8, to: u8) -> Result<()> {
    PHASE
        .compare_exchange(from, to, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| anyhow::anyhow!(problem("cancelled")))?;
    notify(h);
    Ok(())
}
fn problem(code: &str) -> &'static str {
    match code {
        "transport" if device() != 0 => t(
            "기기 로그인 연결이 끊겼습니다. 대상 기기와 SSH 또는 WSL 상태를 확인하세요.",
            "The device login session ended. Check SSH or WSL.",
        ),
        "unconfirmed" if device() != 0 => t(
            "기기의 Codex 로그인 상태를 확인하지 못했습니다.",
            "Could not confirm device login.",
        ),
        "exchange" | "login_start" | "callback" if device() != 0 => t(
            "기기 로그인을 마치지 못했습니다. 대상 기기의 네트워크와 로그인 포트를 확인하세요.",
            "Check the selected device's network and login port.",
        ),
        "port" => t(
            "이 PC의 로그인 포트 1455를 사용할 수 없습니다. 다른 로그인 창의 작업을 마친 뒤 다시 시도하세요. 다른 프로그램은 종료하지 않았습니다.",
            "The local OAuth port 1455 is unavailable. Finish any other sign-in before retrying. No processes were stopped.",
        ),
        "transport" => t(
            "Pod의 로그인 세션이 끊겼습니다. SSH 접속과 설치 도구 버전을 확인하고 구성 확인을 눌러 주세요.",
            "Pod login connection lost. Check SSH, the installed tool and current account state.",
        ),
        "denied" => t(
            "브라우저 승인을 취소했거나 거부했습니다.",
            "Authorization was cancelled or declined in the browser.",
        ),
        _ => pod::problem(code),
    }
}
fn fail(code: &str) -> anyhow::Error {
    anyhow::anyhow!("{}", problem(code))
}

fn single(url: &Url, key: &str) -> Option<Zeroizing<String>> {
    let mut values = url.query_pairs().filter(|(k, _)| k == key);
    let (_, value) = values.next()?;
    if value.is_empty() || values.next().is_some() {
        return None;
    }
    Some(Zeroizing::new(value.into_owned()))
}
struct Authorization {
    state: Zeroizing<String>,
    callback: &'static str,
    host: &'static str,
}
fn authorization_state(raw: &str) -> Option<Authorization> {
    checked_authorization(raw, CLIENT_DIGEST)
}
fn checked_authorization(raw: &str, client_digest: &str) -> Option<Authorization> {
    if !raw.starts_with(AUTH)
        || raw.len() > 8192
        || !raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b":/?&=+._~%-".contains(&c))
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if url.as_str() != raw
        || url.host_str() != Some("auth.openai.com")
        || url.path() != "/oauth/authorize"
        || url.fragment().is_some()
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let client = single(&url, "client_id")?;
    let state = single(&url, "state")?;
    let (callback, host) = match single(&url, "redirect_uri")?.as_str() {
        CALLBACK => (CALLBACK, "localhost:1455"),
        IPV4_CALLBACK => (IPV4_CALLBACK, "127.0.0.1:1455"),
        _ => return None,
    };
    let challenge = single(&url, "code_challenge")?;
    if format!("{:x}", Sha256::digest(client.as_bytes())) != client_digest
        || single(&url, "response_type")?.as_str() != "code"
        || single(&url, "code_challenge_method")?.as_str() != "S256"
        || challenge.len() != 43
        || !challenge
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        || !(16..=256).contains(&state.len())
        || !state
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".~_-".contains(&c))
        || url.query_pairs().any(|(k, _)| {
            matches!(
                k.as_ref(),
                "code"
                    | "code_verifier"
                    | "access_token"
                    | "refresh_token"
                    | "client_secret"
                    | "id_token"
                    | "request_uri"
            )
        })
    {
        return None;
    }
    Some(Authorization {
        state,
        callback,
        host,
    })
}

enum Return {
    Code(Zeroizing<String>),
    Denied,
}
fn request_target<'a>(raw: &'a str, expected_host: &str) -> Option<&'a str> {
    let mut lines = raw.split("\r\n");
    let mut start = lines.next()?.split(' ');
    if start.next()? != "GET" {
        return None;
    }
    let target = start.next()?;
    if !matches!(start.next(), Some("HTTP/1.1" | "HTTP/1.0")) || start.next().is_some() {
        return None;
    }
    let mut host = false;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if line.starts_with([' ', '\t']) {
            return None;
        }
        let (k, v) = line.split_once(':')?;
        if k.eq_ignore_ascii_case("host") {
            if host || !v.trim().eq_ignore_ascii_case(expected_host) {
                return None;
            }
            host = true;
        }
        if k.eq_ignore_ascii_case("transfer-encoding")
            || k.eq_ignore_ascii_case("origin")
            || (k.eq_ignore_ascii_case("content-length") && v.trim() != "0")
        {
            return None;
        }
    }
    host.then_some(target)
}
fn parse_return(raw: &str, expected: &Authorization) -> Option<Return> {
    let query = request_target(raw, expected.host)?.strip_prefix("/auth/callback?")?;
    if query.len() > 4096
        || !query
            .bytes()
            .all(|c| c.is_ascii_graphic() && !b"#\\".contains(&c))
    {
        return None;
    }
    let mut url = Url::parse(expected.callback).ok()?;
    url.set_query(Some(query));
    if single(&url, "state")?.as_str() != expected.state.as_str() {
        return None;
    }
    let any = |key: &str| url.query_pairs().any(|(k, _)| k == key);
    if any("access_token") || any("refresh_token") || any("id_token") {
        return None;
    }
    if any("error") {
        return (!any("code")).then_some(Return::Denied);
    }
    let code = single(&url, "code")?;
    if code.len() > 3072 || !code.bytes().all(|c| c.is_ascii_graphic()) {
        return None;
    }
    // Do not forward arbitrary query arguments, headers, or user-controlled paths.
    url.set_query(None);
    url.query_pairs_mut()
        .append_pair("code", code.as_str())
        .append_pair("state", expected.state.as_str());
    (url.as_str().len() <= 4096).then(|| Return::Code(Zeroizing::new(url.into())))
}
fn listen(addr: SocketAddr) -> io::Result<TcpListener> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    socket.set_exclusive_address(true)?;
    if addr.is_ipv6() {
        socket.set_only_v6(true)?;
    }
    socket.bind(&addr.into())?;
    socket.listen(8)?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}
fn localhost(port: u16) -> Result<Vec<TcpListener>> {
    let mut bound = vec![listen((Ipv4Addr::LOCALHOST, port).into()).map_err(|_| fail("port"))?];
    let port = bound[0].local_addr()?.port();
    match listen((Ipv6Addr::LOCALHOST, port).into()) {
        Ok(sock) => bound.push(sock),
        // IPv6 or the IPv6 loopback may not be installed on this machine.
        Err(e) if matches!(e.raw_os_error(), Some(10047 | 10049)) => {}
        Err(_) => return Err(fail("port")),
    }
    Ok(bound)
}
fn read_request<T>(
    stream: &mut TcpStream,
    parse: impl FnOnce(&str) -> Option<T>,
) -> io::Result<Option<T>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_millis(700)))?;
    stream.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut buffer = Zeroizing::new([0u8; LIMIT]);
    let mut size = 0;
    let started = Instant::now();
    while size < LIMIT && started.elapsed() < Duration::from_secs(2) {
        let n = stream.read(&mut buffer[size..])?;
        if n == 0 {
            break;
        }
        size += n;
        if buffer[..size].windows(4).any(|s| s == b"\r\n\r\n") {
            break;
        }
    }
    Ok(std::str::from_utf8(&buffer[..size])
        .ok()
        .filter(|s| s.ends_with("\r\n\r\n"))
        .and_then(parse))
}

// Return an empty redirect, never a document on the URL containing the code.
// The page is served only at a clean local address, without client-side JS.
const CLEAN_REDIRECT: &[u8] = b"HTTP/1.1 303 See Other\r\nLocation: /auth/complete\r\nContent-Length: 0\r\nCache-Control: no-store, no-transform\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'\r\nConnection: close\r\n\r\n";
const REJECT: &[u8] = b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nCache-Control: no-store, no-transform\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n";
fn receive_request(stream: &mut TcpStream, expected: &Authorization) -> io::Result<Option<Return>> {
    let answer = read_request(stream, |s| parse_return(s, expected))?;
    // A closed tab must not discard a validated authorization.
    let _ = stream.write_all(if answer.is_some() {
        CLEAN_REDIRECT
    } else {
        REJECT
    });
    Ok(answer)
}

fn browser_page(accepted: bool) -> String {
    let (title, text) = if accepted {
        (
            t("브라우저 승인 완료", "Authorization received"),
            t(
                "이 탭을 닫고 Caveman 제어창에서 계정 등록 결과를 확인하세요.",
                "Close this tab and check account registration in Caveman Control Room.",
            ),
        )
    } else {
        (
            t("로그인 취소됨", "Sign-in cancelled"),
            t("이 탭을 닫아도 됩니다.", "You can close this tab."),
        )
    };
    let style = "body{margin:0;background:#f5f8f8;color:#13242d;font:16px/1.55 system-ui,sans-serif}main{max-width:440px;margin:16vh auto;padding:36px}strong{color:#08675f}h1{font-size:26px;letter-spacing:-.04em;margin:24px 0 8px}p{margin:0;color:#415560;word-break:keep-all}";
    let digest = STANDARD.encode(Sha256::digest(style.as_bytes()));
    let page = format!(
        "<!doctype html><html lang=\"{}\"><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>Caveman</title><style>{style}</style><main><strong>Caveman</strong><h1>{title}</h1><p>{text}</p></main></html>",
        t("ko", "en")
    );
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store, no-transform\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none';style-src 'sha256-{digest}';frame-ancestors 'none';base-uri 'none'\r\n\r\n{page}",
        page.len()
    )
}

// During this short grace period no second callback can be processed.
fn finish_tab(sockets: &[TcpListener], host: &str, accepted: bool) -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        for listener in sockets {
            let Ok((mut stream, peer)) = listener.accept() else {
                continue;
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let result = read_request(&mut stream, |s| {
                (request_target(s, host)? == "/auth/complete").then_some(())
            });
            if matches!(result, Ok(Some(()))) {
                return stream.write_all(browser_page(accepted).as_bytes()).is_ok();
            }
            let _ = stream.write_all(REJECT);
        }
        thread::sleep(Duration::from_millis(10));
    }
    false
}

// Read bounded single-line frames privately, never using a raw response as an error.
struct Pipe {
    child: Child,
    rx: Receiver<Zeroizing<Vec<u8>>>,
}
impl Pipe {
    fn new(mut child: Child) -> Result<Self> {
        let stream = child.stdout.take().context("Missing OAuth pipe")?;
        let (tx, rx) = mpsc::sync_channel(2);
        thread::spawn(move || {
            let mut input = BufReader::new(stream);
            for _ in 0..2 {
                let mut msg = Zeroizing::new(Vec::new());
                if input
                    .by_ref()
                    .take((LIMIT + 1) as u64)
                    .read_until(b'\n', &mut msg)
                    .is_err()
                    || msg.is_empty()
                    || msg.len() > LIMIT
                    || msg.last() != Some(&b'\n')
                    || tx.send(msg).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self { child, rx })
    }
    fn read(&mut self, seconds: u64) -> Result<Value> {
        let start = Instant::now();
        loop {
            if phase() == CANCELLING {
                return Err(fail("cancelled"));
            }
            if start.elapsed() >= Duration::from_secs(seconds) {
                return Err(fail("expired"));
            }
            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(bytes) => return serde_json::from_slice(&bytes).map_err(|_| fail("transport")),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(fail("transport")),
            }
        }
    }
    fn submit(&mut self, answer: &str) -> Result<()> {
        let mut stdin = self.child.stdin.take().ok_or_else(|| fail("transport"))?;
        stdin
            .write_all(answer.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .map_err(|_| fail("transport"))
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        if self.child.stdin.is_some() {
            let _ = self.submit("cancel");
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(4) {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        // Only the SSH child created by this operation can be terminated.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn wait_for_browser(
    pipe: &mut Pipe,
    sockets: &[TcpListener],
    state: &Authorization,
) -> Result<Zeroizing<String>> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(240) {
        if phase() == CANCELLING {
            return Err(fail("cancelled"));
        }
        if pipe.child.try_wait()?.is_some() {
            return Err(fail("transport"));
        }
        for listener in sockets {
            match listener.accept() {
                Ok((mut stream, peer)) if peer.ip().is_loopback() => {
                    if let Ok(Some(reply)) = receive_request(&mut stream, state) {
                        drop(stream);
                        return match reply {
                            Return::Code(url) => Ok(url),
                            Return::Denied => {
                                finish_tab(sockets, state.host, false);
                                Err(fail("denied"))
                            }
                        };
                    }
                }
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return Err(fail("port")),
            }
        }
        thread::sleep(Duration::from_millis(45));
    }
    Err(fail("expired"))
}
fn start_device(h: usize, remote: bool) -> Result<Clear> {
    PHASE
        .compare_exchange(IDLE, PREPARE, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| fail("login_busy"))?;
    DEVICE.store(if remote { 2 } else { 1 }, Ordering::Release);
    notify(h);
    Ok(Clear)
}

pub(super) fn windows_login(h: usize) -> Result<String> {
    let _clear = start_device(h, false)?;
    let cli = win_cli::ensure_cli()?;
    match win_cli::login_status(&cli)? {
        Some(true) => {
            return Ok(t(
                "이 PC의 Codex CLI는 이미 로그인돼 있습니다.",
                "Codex CLI is already signed in on this PC.",
            )
            .into());
        }
        Some(false) => {}
        None => anyhow::bail!(
            "{}",
            t(
                "Codex 로그인 상태를 확인하지 못했습니다.",
                "Could not verify Codex login status."
            )
        ),
    }
    device::run(h, &cli)?;
    ensure!(
        win_cli::login_status(&cli)? == Some(true),
        "{}",
        problem("unconfirmed")
    );
    Ok(t(
        "이 PC의 Codex CLI 로그인을 확인했습니다.",
        "Codex CLI is signed in on this PC.",
    )
    .into())
}

pub(super) fn remote_login(h: usize, spawn: impl FnOnce() -> Result<Child>) -> Result<()> {
    let _clear = start_device(h, true)?;
    let sockets = localhost(1455)?;
    let mut pipe = Pipe::new(spawn()?)?;
    let first = pipe.read(65)?;
    if first["ok"] == true && first["existing"] == true && first["cli_signed"] == true {
        return Ok(());
    }
    if first["ok"] == false {
        return Err(anyhow::anyhow!(
            "{}",
            pc::reason(first["error"].as_str().unwrap_or("login_start"))
        ));
    }
    let result = exchange(h, pipe, sockets, first)?;
    ensure!(result["cli_signed"] == true, "{}", problem("unconfirmed"));
    Ok(())
}

fn exchange(
    h: usize,
    mut pipe: Pipe,
    sockets: Vec<TcpListener>,
    mut first: Value,
) -> Result<Value> {
    ensure!(first["step"] == "authorize", "{}", problem("login_start"));
    let Value::String(url) = first["url"].take() else {
        return Err(fail("login_url"));
    };
    let mut url = Zeroizing::new(url);
    let state = authorization_state(&url).ok_or_else(|| fail("login_url"))?;
    transition(h, PREPARE, BROWSER)?;
    open_browser(h as HWND, &url)?;
    url.zeroize();
    let answer = wait_for_browser(&mut pipe, &sockets, &state)?;
    transition(h, BROWSER, EXCHANGE)?;
    pipe.submit(&answer)?;
    drop(answer);
    finish_tab(&sockets, state.host, true);
    drop(sockets);
    let result = pipe.read(130)?;
    if result["ok"] != true {
        return Err(fail(
            result["code"]
                .as_str()
                .or_else(|| result["error"].as_str())
                .unwrap_or("unconfirmed"),
        ));
    }
    Ok(result)
}

fn perform(h: usize, target: setup::Target, selected: crate::ssh::Pod, main: bool) -> Completion {
    let _clear = Clear;
    let sockets = localhost(1455)?;
    let child = crate::ssh::oauth_child(&target.host, &target.owner, &selected, main)
        .map_err(|_| fail("transport"))?;
    let mut pipe = Pipe::new(child)?;
    let first = pipe.read(65)?;
    if first["ok"] == false {
        return Err(fail(first["code"].as_str().unwrap_or("transport")));
    }
    let result = exchange(h, pipe, sockets, first)?;
    ensure!(
        result["registered"] == true && result["openai"] == true && result["mode"] == "pool",
        "{}",
        problem("unconfirmed")
    );
    let note = if result["pending"] != false {
        t(
            "로그인은 저장됐습니다. 계정 사용 가능 여부를 원본 OpenCodex에서 확인하세요.",
            "Login saved. Check account eligibility in OpenCodex.",
        )
    } else if main {
        t(
            "Pod의 기본 Codex 로그인과 OpenCodex 계정 인식을 확인했습니다.",
            "Pod Codex signed in and recognized by OpenCodex.",
        )
    } else {
        t(
            "OpenCodex 풀에 계정을 추가했습니다. 기존 기본 로그인은 유지했습니다.",
            "Account added to the OpenCodex pool. Main login preserved.",
        )
    };
    Ok((note.to_owned(), pod::remember_components(&result)))
}
pub(super) fn begin(
    h: HWND,
    target: setup::Target,
    selected: crate::ssh::Pod,
    main: bool,
) -> Result<()> {
    ensure!(!selected.forward, "{}", problem("auth_mode"));
    let c = pod::components().ok_or_else(|| fail("unconfirmed"))?;
    ensure!(
        c["mode"] == "pool" && c["openai"] == true,
        "{}",
        problem("auth_mode")
    );
    if main && c["login"] != "missing" {
        return Err(fail("main_exists"));
    }
    let action = if main {
        t(
            "이 Pod의 기본 Codex CLI에 브라우저로 로그인할까요? 풀의 다른 계정은 유지합니다.",
            "Sign in to the main Pod Codex CLI in your browser? Other pool accounts will be kept.",
        )
    } else {
        t(
            "브라우저에서 승인한 계정을 이 개인 Pod의 OpenCodex 풀에 추가할까요? OpenCodex가 계정 확인 요청을 보낼 수 있습니다.",
            "Add an account to this personal Pod's OpenCodex pool? OpenCodex may send an account validation request.",
        )
    };
    let warning = t(
        "이 Pod를 쓰는 기기들이 해당 계정을 사용할 수 있습니다. 본인 전용 Pod인지 확인하세요.",
        "Devices on this Pod may use the account. Only continue with your own private Pod.",
    );
    if !confirm(
        h,
        &format!(
            "{}  ·  {}\n\n{action}\n\n{warning}",
            target.host, selected.name
        ),
    ) {
        return Ok(());
    }
    PHASE
        .compare_exchange(IDLE, PREPARE, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| fail("login_busy"))?;
    let addr = h as usize;
    task(h, progress().unwrap_or("Codex OAuth"), move || {
        perform(addr, target, selected, main)
    });
    Ok(())
}
