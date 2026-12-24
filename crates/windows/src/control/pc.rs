//! Same user-scoped client workflow for a selected WSL distribution or SSH host.
//! Do not serialize connection material to files, logs or command-line arguments.
use super::*;
use crate::{bootstrap, dashboard, ssh};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rand::{RngCore, rngs::OsRng};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

pub(super) mod recovery;
const AGENT: &str = include_str!("../pc_agent.py");
const RUN: &str = r#"import sys; b=sys.stdin.buffer; src=b.read(int(b.readline(10))); exec(compile(src,"<control-room>","exec"))"#;

#[derive(Clone, Debug)]
enum Target {
    Wsl(String),
    Ssh(String),
}

impl Target {
    fn title(&self) -> String {
        match self {
            Self::Wsl(d) => format!("WSL · {d}"),
            Self::Ssh(s) => format!("SSH · {s}"),
        }
    }
    fn address(&self) -> String {
        match self {
            Self::Wsl(_) => self.title(),
            Self::Ssh(host) => host.clone(),
        }
    }
    fn bind(&self) -> Result<Command> {
        match self {
            Self::Wsl(name) => {
                ensure!(
                    !name.is_empty()
                        && !name.starts_with('-')
                        && name.len() <= 140
                        && !name.chars().any(char::is_control),
                    "{}",
                    t(
                        "배포판 조회 후 대상을 선택하세요.",
                        "Select a WSL distribution first."
                    )
                );
                let mut cmd = wsl_program()?;
                cmd.args([
                    "--distribution",
                    name,
                    "--exec",
                    "/usr/bin/python3",
                    "-I",
                    "-B",
                    "-c",
                    RUN,
                ]);
                Ok(cmd)
            }
            Self::Ssh(host) => {
                ensure!(
                    admin::destination(host),
                    "{}",
                    t(
                        "원격 PC에 user@host 또는 SSH 별칭을 입력하세요.",
                        "Enter an SSH alias or user@host for the remote PC."
                    )
                );
                let mut cmd = ssh::openssh("ssh.exe", host)?;
                cmd.args([
                    "-T",
                    "--",
                    host,
                    &format!("exec /usr/bin/python3 -I -B -c '{RUN}'"),
                ])
                .creation_flags(CREATE_NO_WINDOW);
                Ok(cmd)
            }
        }
    }

    fn call(&self, request: &Value, bundle: Option<&[u8]>) -> Result<Value> {
        self.piped(AGENT, request, bundle)
    }
    fn login_child(&self, request: &Value) -> Result<std::process::Child> {
        let bytes = Zeroizing::new(serde_json::to_vec(request)?);
        ensure!(
            request["op"] == "cli-login" && bytes.len() < 512 * 1024,
            "Invalid CLI login"
        );
        let mut child = self
            .bind()?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let send = (|| -> std::io::Result<()> {
            let input = child.stdin.as_mut().unwrap();
            writeln!(input, "{}", AGENT.len())?;
            input.write_all(AGENT.as_bytes())?;
            input.write_all(&bytes)?;
            input.write_all(b"\n")?;
            input.flush()
        })();
        if send.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("{}", reason("login_start"));
        }
        Ok(child)
    }

    fn piped(&self, agent: &'static str, request: &Value, bundle: Option<&[u8]>) -> Result<Value> {
        self.transfer(agent, request, bundle, None)
    }
    fn transfer(
        &self,
        agent: &'static str,
        request: &Value,
        bundle: Option<&[u8]>,
        mut native: Option<std::fs::File>,
    ) -> Result<Value> {
        let message = Zeroizing::new(serde_json::to_vec(request)?);
        ensure!(message.len() < 512 * 1024, "Connection payload limit");
        let mut command = self.bind()?;
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context(t(
                "대상 PC 연결을 시작할 수 없습니다.",
                "Could not open target PC.",
            ))?;
        let mut pipe = child.stdin.take().context("Client pipe")?;
        let written = (|| -> std::io::Result<()> {
            writeln!(pipe, "{}", agent.len())?;
            pipe.write_all(agent.as_bytes())?;
            pipe.write_all(&message)?;
            pipe.write_all(b"\n")?;
            if let Some(bytes) = bundle {
                pipe.write_all(bytes)?;
            }
            if let Some(file) = native.as_mut() {
                std::io::copy(file, &mut pipe)?;
            }
            Ok(())
        })();
        drop(pipe);
        let mut output = child.wait_with_output()?;
        let wire = Zeroizing::new(std::mem::take(&mut output.stdout));
        if output.status.code() == Some(255) {
            anyhow::bail!(
                "{}",
                ssh::failure(Some(255), &output.stderr, "", Action::Status)
            );
        }
        let bad = t(
            "Linux 응답 확인 실패. SSH 계정, WSL 배포판 및 Python 3.11 이상을 확인하세요.",
            "Cannot verify the client response. Check SSH, WSL and Python 3.11+.",
        );
        ensure!(output.status.success() && wire.len() < 400 * 1024, "{bad}");
        let response: Value = serde_json::from_slice(&wire).ok().context(bad)?;
        if response["ok"] != true {
            let error = response["error"].as_str().unwrap_or("");
            let at = response["at"].as_u64().unwrap_or_default();
            let suffix = if at == 0 {
                String::new()
            } else {
                format!(" (L{at})")
            };
            anyhow::bail!("{}{suffix}", reason(error));
        }
        ensure!(written.is_ok(), "{bad}");
        Ok(response)
    }
}

pub(super) fn reason(code: &str) -> &'static str {
    match code {
        "login_start" | "login_url" | "expired" | "callback" | "exchange" | "unconfirmed" => t(
            "기기에서 Codex 로그인을 시작할 수 없습니다. 로그인 포트와 네트워크를 확인하세요.",
            "Check the device's Codex login, local port and network.",
        ),
        "live_check" => t(
            "원격 Codex 응답을 확인하지 못했습니다. 기기 연결, 모델 ID와 로그인 상태를 확인하세요.",
            "Check the remote connection, model ID and login.",
        ),
        "client_update" => t(
            "원격 기기의 연결 도구를 먼저 갱신하세요. ‘설치 및 연결’에서 기존 등록을 유지합니다.",
            "Refresh this device with Install and link first. Its registration is retained.",
        ),
        "model_sync" => t(
            "기기의 동기화 결과를 확인할 수 없습니다. 기기 설정에서 연결 도구 버전과 Pod 접속을 확인하세요.",
            "Cannot verify sync. Check the device client version and Pod connection.",
        ),
        "platform" => t(
            "Linux x86-64와 Python 3.11 이상이 필요합니다.",
            "Linux x86-64 and Python 3.11+ are required.",
        ),
        "home" | "unsafe" | "file" | "conflict" => t(
            "대상의 홈 경로, 파일 소유권 또는 기존 설치 폴더를 확인하세요.",
            "Check the target home, ownership and existing installation.",
        ),
        "identity" | "owner" => t(
            "선택한 Pod, SSH 로그인, 서버 인증서와 장치가 일치하지 않습니다.",
            "Pod, SSH login, certificate or device identity mismatch.",
        ),
        "issuer" => t(
            "서버의 장치 발급 도구를 확인하세요. 같은 버전의 설치 도구가 필요합니다.",
            "Check the issuer. Use matching management tools.",
        ),
        "systemd" | "unit_conflict" => t(
            "사용자 systemd 세션 또는 브리지 서비스 등록을 확인하세요.",
            "Check user systemd and the bridge service registration.",
        ),
        "payload" | "modified_client" => t(
            "클라이언트 또는 Linux 설치 파일이 변경됐습니다. 배포본을 확인하세요.",
            "The client or installer changed. Verify the release.",
        ),
        "certificate" | "gateway" | "unreachable" => t(
            "대상 PC에서 Pod에 연결하지 못했습니다. 대상 IP의 방화벽 허용과 인증서를 확인하세요.",
            "The target cannot reach the Pod. Check its firewall access and certificate.",
        ),
        "issue" | "import" => t(
            "장치 발급 또는 등록 실패. 선택한 서버와 연결 계정을 확인하세요.",
            "Enrollment failed. Check the Pod and the source profile.",
        ),
        "not_installed" | "not_linked" => t(
            "먼저 이 PC에서 ‘설치 및 연결’을 완료하세요.",
            "Run Install & connect on this PC first.",
        ),
        "registry" => t(
            "공식 Codex 패키지를 받을 수 없습니다. 버전과 네트워크를 확인하세요.",
            "Could not fetch the official Codex package. Check the version and network.",
        ),
        "shell_path" => t(
            "로그인 셸의 경로를 확인하세요. Codex 실행 경로가 중복됩니다.",
            "Check the login shell. Another Codex takes precedence.",
        ),
        "cli_conflict" => t(
            "Codex 경로가 다른 설치와 충돌합니다. 변경된 파일을 덮어쓰지 않습니다.",
            "The Codex path conflicts with another installation.",
        ),
        "integrity" | "package_layout" => t(
            "Codex 배포 파일 무결성 또는 구조 확인에 실패했습니다.",
            "Codex package verification failed.",
        ),
        "storage" => t("설치할 디스크 공간을 확인하세요.", "Check disk space."),
        "version" | "downgrade" => t(
            "버전은 x.y.z 형식입니다. 현재 또는 더 높은 안정 버전을 지정하세요.",
            "Use a stable x.y.z version at or above the current version.",
        ),
        "restore" | "config" | "apply" | "other_profile" => t(
            "Codex 설정 충돌입니다. 기존 설정과 다른 관리 프로필을 확인하세요.",
            "Codex config conflict. Check existing settings and any other managed profile.",
        ),
        "sync" | "catalog" => t(
            "카탈로그 갱신 실패. Pod 연결과 기기 권한을 확인하세요.",
            "Catalog sync failed. Check the gateway and device access.",
        ),
        "bind" => t(
            "로컬 브리지 포트를 이미 사용 중입니다.",
            "The local bridge port is already in use.",
        ),
        "bridge" => t(
            "브리지 서비스의 실행 PID와 상태를 확인할 수 없습니다.",
            "Bridge health or process verification failed.",
        ),
        "probe" => t(
            "브리지를 통한 서버 인증 또는 모델 조회에 실패했습니다.",
            "Gateway authentication or model discovery failed.",
        ),
        "cli_probe" => t(
            "Codex가 적용된 설정을 읽지 못했습니다.",
            "Codex did not accept the managed settings.",
        ),
        "wrong_user" => t(
            "Linux 기기의 사용자 등록이 다릅니다. 기기 추가에서 SSH 계정과 기존 등록을 확인하세요.",
            "This PC is not registered to the active user. Check the destination account and profile.",
        ),
        "pod_pin" => t(
            "기기의 저장된 인증서 지문이 현재 Pod와 다릅니다. Windows에서 원래 연결을 선택하세요. 기존 등록은 유지했습니다.",
            "The saved certificate fingerprint differs from the current Pod. Select the original Windows connection. Registration unchanged.",
        ),
        "pod_policy" => t(
            "기기와 Pod의 인증 방식이 다릅니다. 현재 연결의 인증 방식을 확인하세요. 기존 등록은 유지했습니다.",
            "The device and Pod use different sign-in modes. Check the selected connection. Registration unchanged.",
        ),
        "pod_address" => t(
            "IP 주소 또는 포트가 다르고 현재 기기 등록을 확인할 수 없습니다. 원래 연결과 SSH 계정을 확인하세요.",
            "The address or port changed and device membership could not be confirmed. Check the saved connection and SSH login.",
        ),
        "different_server" => t(
            "저장된 주소·인증서·인증 방식과 현재 Pod 정보를 대조할 수 없습니다. Windows의 저장된 연결과 대상 SSH 계정을 확인하세요. 기존 연결은 유지했습니다.",
            "Cannot match the saved address, certificate or sign-in mode to the active Pod. Check the saved Windows connection and SSH login. No changes made.",
        ),
        "binding_changed" => t(
            "확인 후 기기 등록 정보가 변경됐습니다. 상태 확인을 다시 실행하세요.",
            "Registration changed after inspection. Check the device again.",
        ),
        "recovery_failed" => t(
            "이전 설정 복원을 완료하지 못했습니다. 기기에서 브리지 상태와 저장된 연결을 확인하세요.",
            "Could not finish restoring settings. Check the bridge and saved connection on the device.",
        ),
        "busy_bridge" => t(
            "이 PC에 진행 중인 요청이 있습니다. 완료 후 다시 시도하세요.",
            "The bridge is serving a request. Retry when it finishes.",
        ),
        "busy" => t(
            "이 PC의 다른 작업이 끝나면 다시 시도하세요.",
            "Another task is running on this PC.",
        ),
        "timeout" => t(
            "시간 초과. 설정 확인으로 진행 상태를 확인하세요.",
            "Operation timed out. Check the PC status.",
        ),
        _ => t(
            "대상에서 작업을 마치지 못했습니다. 상태를 다시 확인하세요.",
            "Client operation failed. Check target status.",
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Task {
    Login,
    Probe,
    Install,
    Status,
    Sync,
    Force,
    On,
    Off,
    Update,
    Compress,
    Direct,
}
impl Task {
    fn name(self) -> &'static str {
        match self {
            Self::Login => "cli-login",
            Self::Probe => "probe",
            Self::Install => "install",
            Self::Status => "status",
            Self::Sync => "sync",
            Self::Force => "force-sync",
            Self::On => "on",
            Self::Off => "off",
            Self::Update => "update",
            Self::Compress => "compress",
            Self::Direct => "direct",
        }
    }
}

#[cfg(test)]
mod live {
    use super::*;
    #[test]
    #[ignore = "temporary encrypted registration on both opt-in test targets with immediate revocation"]
    fn remote_pc_guest_import() -> Result<()> {
        ensure!(std::env::var("CAVEMAN_PC_TEST")? == "approve-ephemeral-registration");
        let mut p = client::load()?;
        p.admin_key = None;
        p.admin_port = None;
        let scope = client::remote_pc::scope(&p)?;
        let (_, client_sha) = bootstrap::client_pins();
        for target in [
            Target::Wsl(std::env::var("CAVEMAN_PC_DISTRO")?),
            Target::Ssh(std::env::var("CAVEMAN_PC_SSH")?),
        ] {
            let mut wrong = context_for(&p, &scope)?;
            wrong["allowed"] = json!([]);
            wrong["op"] = json!("status");
            ensure!(
                target
                    .call(&wrong, None)
                    .is_err_and(|e| e.to_string() == reason("wrong_user")),
                "Foreign target should be refused"
            );
            let mut random = Zeroizing::new([0u8; 32]);
            OsRng.fill_bytes(random.as_mut());
            let pass = Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_ref()));
            let wsl = matches!(target, Target::Wsl(_));
            let (id, bytes) = client::remote_pc::register(&p, &scope, wsl, 19519, &pass)?;
            let mut msg = json!({"device":id,"client_sha":client_sha,"encrypted":STANDARD.encode(bytes.as_slice()),
                "passphrase":pass.as_str(),"forward":p.mode=="forward"});
            let actual = target.piped(
                include_str!("../../../../tests/v2/guest_import.py"),
                &msg,
                None,
            );
            use zeroize::Zeroize;
            for field in ["encrypted", "passphrase"] {
                if let Value::String(s) = &mut msg[field] {
                    s.zeroize();
                }
            }
            client::remote_pc::revoke(&p, &id)?;
            let answer = actual?;
            ensure!(answer["admin"] == false && answer["count"].as_u64().is_some_and(|c| c > 0));
            ensure!(!client::remote_pc::scope(&p)?.devices.contains(&id));
            println!(
                "{} ordinary registration, import, model sync, ownership rejection and revoke verified; models={}",
                if wsl { "WSL" } else { "Linux" },
                answer["count"]
            );
        }
        Ok(())
    }
    // Exercise the actual Control Room form, worker and completion path under
    // an explicit opt-in. Never run on any default target in the ordinary suite.
    #[test]
    #[ignore = "installs the official CLI and provisions non-admin clients on the named test PCs"]
    fn approved_pc_form() -> Result<()> {
        let env = |k| std::env::var(k);
        ensure!(env("CAVEMAN_PC_TEST")? == "approved-pc-install-and-restore");
        let distro = env("CAVEMAN_PC_DISTRO")?;
        let linux = env("CAVEMAN_PC_SSH")?;
        let sequence = env("CAVEMAN_PC_ACTIONS")?;
        ensure!(!distro.is_empty() && admin::destination(&linux));
        test_language(true);
        let h = window(
            &format!("Caveman.PcCheck.{}", std::process::id()),
            "Control Room PC verification",
            Some(proc),
            Some((layout::WIDTH, layout::HEIGHT)),
        )?;
        ensure!(!h.is_null());
        let mut form = Form {
            h,
            normal: font(16, 400),
            heading: font(16, 650),
            title: font(26, 700),
            page: 0,
        };
        form.build();
        ensure!(
            setup::selected(h).is_err(),
            "Remote PC must not require server SSH"
        );
        show_page(h, CLIENTS);
        let timeout = Duration::from_secs(420);
        let pump = || -> Result<()> {
            let deadline = std::time::Instant::now() + timeout;
            while BUSY.load(Ordering::Relaxed) {
                ensure!(std::time::Instant::now() < deadline, "PC workflow timeout");
                unsafe {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, h, 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Ok(())
        };
        super::action(h, SCAN)?;
        pump()?;
        let combo = item(h, PC_TARGET);
        unsafe {
            let index = SendMessageW(
                combo,
                CB_FINDSTRINGEXACT,
                usize::MAX,
                wide(format!("WSL · {distro}")).as_ptr() as isize,
            );
            ensure!(index >= 0, "Target distribution unavailable");
            SendMessageW(combo, CB_SETCURSEL, index as usize, 0);
        }
        ensure!(text(h, PC_TARGET) == format!("WSL · {distro}"));
        for token in sequence.split(',') {
            let (dest, operation) = token.split_once('.').context("Bad test step")?;
            let (verb, version) = operation.split_once('=').unwrap_or((operation, ""));
            ensure!(version_ok(version));
            let ids = [
                PC_INSTALL,
                PC_STATUS,
                PC_SYNC,
                PC_APPLY,
                PC_RESTORE,
                PC_UPDATE,
                PC_COMPRESS,
                PC_DIRECT,
            ];
            let address = match dest {
                "wsl" => format!("WSL · {distro}"),
                "linux" => linux.clone(),
                _ => anyhow::bail!("Unexpected target"),
            };
            set(h, PC_TARGET, &address);
            let index = match verb {
                "install" => 0,
                "status" => 1,
                "sync" => 2,
                "on" => 3,
                "off" => 4,
                "update" => 5,
                "compress" => 6,
                "direct" => 7,
                _ => anyhow::bail!("Unexpected action"),
            };
            let id = ids[index];
            let target = if dest == "wsl" { &distro } else { &linux };
            ensure!(unsafe { IsWindowEnabled(item(h, id)) } != 0);
            set(h, PC_VERSION, version);
            println!("PC_TEST start {dest} {verb}");
            run_form(h, id, |question| {
                question.contains(target) && (index != 0 || question.contains("https://"))
            })?;
            ensure!(BUSY.load(Ordering::Relaxed), "No task queued");
            pump()?;
            let note = text(h, OUTPUT);
            ensure!(!FAILED.load(Ordering::Relaxed), "{}", note);
            ensure!(note.contains(target), "Wrong PC result");
            if !version.is_empty() {
                ensure!(note.contains(version), "Wrong Codex version")
            }
            if index == 4 {
                ensure!(note.contains("원래 설정 확인"), "Original config differs")
            }
            if index == 0 || index == 3 {
                ensure!(note.contains("사용 중"), "Not connected")
            }
            if index >= 6 {
                ensure!(
                    note.contains(if index == 6 {
                        "압축 켜짐"
                    } else {
                        "압축 꺼짐"
                    }),
                    "Wrong compression flag"
                )
            }
            println!(
                "PC_TEST done {dest} {verb} {}",
                note.lines().skip(1).collect::<Vec<_>>().join(" / ")
            );
        }
        unsafe {
            DestroyWindow(h);
            DeleteObject(form.normal);
            DeleteObject(form.heading);
            DeleteObject(form.title);
        }
        Ok(())
    }
}

fn target_from(s: &str) -> Result<Target> {
    let s = s.trim();
    if let Some(distro) = s.strip_prefix("WSL · ") {
        ensure!(
            !distro.is_empty()
                && distro.len() <= 140
                && !distro.starts_with('-')
                && !distro.chars().any(char::is_control),
            "{}",
            t("WSL 대상을 확인하세요.", "Check the WSL target.")
        );
        return Ok(Target::Wsl(distro.to_owned()));
    }
    ensure!(
        admin::destination(s),
        "{}",
        t(
            "목록에서 WSL을 선택하거나 대상 PC의 SSH 주소 또는 별칭을 입력하세요.",
            "Select WSL or enter an SSH address or alias for the destination."
        )
    );
    Ok(Target::Ssh(s.into()))
}

pub(super) fn populate(h: HWND, discovered: Vec<String>) {
    let mut names: Vec<String> = discovered
        .into_iter()
        .map(|d| format!("WSL · {d}"))
        .collect();
    if let Some(profile) = &desktop::current().account {
        for address in &profile.recent {
            if target_from(address).is_ok() && !names.contains(address) {
                names.push(address.clone())
            }
        }
    }
    unsafe {
        let list = item(h, PC_TARGET);
        SendMessageW(list, CB_RESETCONTENT, 0, 0);
        for name in names {
            SendMessageW(list, CB_ADDSTRING, 0, wide(&name).as_ptr() as isize);
        }
        SendMessageW(list, CB_SETCURSEL, usize::MAX, 0);
    }
}

fn context_for(p: &client::Profile, scope: &client::remote_pc::Scope) -> Result<Value> {
    let address = p
        .url
        .strip_prefix("https://")
        .and_then(|s| s.parse::<std::net::SocketAddrV4>().ok())
        .context("No LAN profile")?;
    ensure!(
        address.ip().is_private() && address.port() >= 1024,
        "Invalid LAN endpoint"
    );
    let pin = STANDARD.decode(dashboard::cert_hash(&p.ca_pem)?)?;
    let fingerprint = pin.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let mut allowed = scope
        .devices
        .iter()
        .map(|id| format!("{:x}", Sha256::digest(format!("{}/{id}", scope.scope))))
        .collect::<Vec<_>>();
    allowed.sort_unstable();
    Ok(
        json!({"ip":address.ip(),"port":address.port(),"auth":p.mode,
        "scope":scope.scope,"allowed":allowed,"fingerprint":fingerprint}),
    )
}

fn provision(
    target: &Target,
    p: &client::Profile,
    scope: &client::remote_pc::Scope,
    mut q: Value,
) -> Result<Value> {
    let (archive_sha, client_sha) = bootstrap::client_pins();
    // A Hub update can leave the local list empty while the remote device
    // and its bridge are still healthy. Recover the entry without reinstalling.
    if q["reusable"] == true {
        let mut status = q.clone();
        status["op"] = json!("status");
        if let Ok(mut current) = target.call(&status, None)
            && current["configured"] == true
            && current["applied"] == true
            && current["running"] == true
            && current["verified"] == true
        {
            current["reused"] = json!(true);
            return Ok(current);
        }
    }
    let mut archive = Vec::new();
    bootstrap::open_archive()?
        .take(40 * 1024 * 1024)
        .read_to_end(&mut archive)?;
    ensure!(
        format!("{:x}", Sha256::digest(&archive)) == archive_sha,
        "{}",
        reason("payload")
    );
    q["cert"] = json!(p.ca_pem);
    q["bundle_sha"] = json!(archive_sha);
    q["client_sha"] = json!(client_sha);
    // Enrollment and settings use the verified client only. Never require a
    // native CLI archive, npm access or a writable shell profile to register.
    let prep = target.call(&q, Some(&archive))?;
    if prep["configured"] == true {
        return Ok(prep);
    }
    if let Some(token) = q.get("reconnect") {
        ensure!(
            q["strategy"] == "replace" && prep.get("pending") == Some(token),
            "{}",
            reason("binding_changed")
        );
    }
    let local = prep["local"]
        .as_u64()
        .filter(|n| (19000..20000).contains(n))
        .context("Invalid bridge port")?;
    let mut random = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(random.as_mut());
    let passphrase = Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_ref()));
    let (device, sealed) = client::remote_pc::register(
        p,
        scope,
        matches!(target, Target::Wsl(_)),
        local as u16,
        &passphrase,
    )
    .map_err(|_| {
        anyhow::anyhow!(
            "{}",
            t(
                "사용자 기기 등록에 실패했습니다. 활성 연결과 서버 버전을 확인하세요.",
                "Cannot enroll a user device. Check your active profile and gateway version."
            )
        )
    })?;
    q["device"] = json!(device);
    q["local"] = json!(local);
    q["passphrase"] = Value::String(passphrase.to_string());
    q["encrypted"] = Value::String(STANDARD.encode(sealed.as_slice()));
    q["op"] = json!("enroll");
    let result = target.call(&q, None);
    use zeroize::Zeroize;
    for field in ["passphrase", "encrypted"] {
        if let Value::String(s) = &mut q[field] {
            s.zeroize()
        }
    }
    if let Err(err) = &result {
        // Do not invalidate a completed import on a lost SSH reply. Verify
        // the target has no device before rolling back a pending enrollment.
        let unused = if let Some(token) = q.get("reconnect") {
            let mut probe = context_for(p, scope)?;
            probe["op"] = json!("check-binding");
            probe["recover"] = json!(true);
            target
                .call(&probe, None)
                .is_ok_and(|r| r["binding"] == "replace" && r.get("token") == Some(token))
        } else {
            q["op"] = json!("status");
            q["allowed"] = json!([format!(
                "{:x}",
                Sha256::digest(format!("{}/{device}", scope.scope))
            )]);
            target
                .call(&q, None)
                .is_ok_and(|r| r["configured"] == false)
        };
        if unused {
            client::remote_pc::revoke(p, &device).map_err(|_| {
                anyhow::anyhow!(
                    "{} ({device})",
                    t(
                        "등록 취소를 확인할 수 없습니다.",
                        "Unable to confirm revocation."
                    )
                )
            })?;
        }
        anyhow::bail!("{err}")
    }
    result
}

fn update_cli(target: &Target, mut request: Value) -> Result<Value> {
    request["op"] = json!("update");
    if request["version"] == win_cli::native_cli::VERSION
        && let Some(pkg) = win_cli::native_cli::bundled_linux()?
    {
        request["cli_size"] = json!(pkg.metadata()?.len());
        target.transfer(AGENT, &request, None, Some(pkg))
    } else {
        target.call(&request, None)
    }
}

type DeviceReports = std::collections::BTreeMap<String, Value>;
static REPORTS: Mutex<Option<([u8; 32], DeviceReports)>> = Mutex::new(None);
pub(super) fn reports(p: &client::Profile) -> DeviceReports {
    let key: [u8; 32] = Sha256::digest(p.key.as_bytes()).into();
    REPORTS
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(stored, _)| stored == &key)
        .map(|(_, records)| records.clone())
        .unwrap_or_default()
}
fn perform(
    window: usize,
    target: &Target,
    task: Task,
    requested: &str,
    p: client::Profile,
) -> Result<String> {
    let live = client::load()?;
    ensure!(
        live.name == p.name && live.key == p.key && live.url == p.url,
        "{}",
        t("활성 연결이 바뀌었습니다.", "Active profile changed.")
    );
    let scope = client::remote_pc::scope(&p).map_err(|_| {
        anyhow::anyhow!(
            "{}",
            t(
                "사용자 연결을 확인하지 못했습니다. 서버 연결 및 원격 PC 지원 버전을 확인하세요.",
                "Check your active device and that the gateway supports Remote PC."
            )
        )
    })?;
    ensure!(
        scope.can_enroll,
        "{}",
        t(
            "원래 등록한 PC에서 다른 PC를 관리하세요.",
            "Use an original device to manage remote PCs."
        )
    );
    let mut q = context_for(&p, &scope)?;
    q["op"] = json!(task.name());
    if matches!(task, Task::Probe | Task::Status | Task::Sync | Task::Force) {
        q["client_sha"] = json!(bootstrap::client_pins().1);
    }
    if task == Task::Force {
        ensure!(
            admin::device_id(requested)
                && scope.devices.iter().any(|v| v == requested)
                && reports(&p)
                    .get(&target.address())
                    .is_some_and(|v| v["device"] == requested),
            "{}",
            reason("binding_changed")
        );
        q["expected_device"] = json!(requested);
        q["confirmed"] = json!(true);
    } else if task == Task::Probe {
        q["model"] = json!(requested);
    } else {
        q["version"] = json!(requested);
    }
    if matches!(task, Task::Status | Task::Install)
        && let Some(note) = recovery::inspect(target, &p, &mut q, window)?
    {
        return Ok(note);
    }
    let recovered = q["strategy"] == "repair";
    let replaced = q["strategy"] == "replace";
    if recovered || replaced {
        // Recheck the signed-in account and live membership after review.
        let current = client::remote_pc::scope(&p)?;
        ensure!(
            current.can_enroll
                && models::identify(&client::load()?) == models::identify(&p)
                && current.scope == scope.scope
                && context_for(&p, &current)?["allowed"] == q["allowed"],
            "{}",
            reason("binding_changed")
        );
    }
    let mut reply = if task == Task::Install {
        provision(target, &p, &scope, q)?
    } else if task == Task::Update {
        update_cli(target, q)?
    } else if task == Task::Login {
        oauth::remote_login(window, || target.login_child(&q))?;
        q["op"] = json!("status");
        let updated = target.call(&q, None)?;
        ensure!(updated["cli_signed"] == true, "{}", reason("unconfirmed"));
        updated
    } else {
        target.call(&q, None)?
    };
    if task == Task::Force {
        ensure!(
            reply["device"] == requested,
            "{}",
            reason("binding_changed")
        );
    }
    if reply["sync_reason"].is_string() && reply["sync_state"] != "applied" {
        // Keep safe reason codes on the individual device row even on failure.
        remember(&p, target, &reply)?;
        let note = diagnostics(&reply);
        if task == Task::Status || task == Task::Install {
            return Ok(format!("{}\r\n{note}", target.title()));
        }
        anyhow::bail!("{note}");
    }
    let reused = reply["reused"] == true;
    let mut summary = render(target, task, &reply)?;
    if task == Task::Install && reply["cli_state"] == "missing" {
        let install = (|| -> Result<(Value, String)> {
            // A freshly issued device is absent from the original allowlist.
            let current = client::remote_pc::scope(&p)?;
            ensure!(
                current.can_enroll && current.scope == scope.scope,
                "{}",
                reason("wrong_user")
            );
            let mut request = context_for(&p, &current)?;
            request["auto_install"] = json!(true);
            request["version"] = json!(if requested.is_empty() {
                win_cli::native_cli::VERSION
            } else {
                requested
            });
            let updated = update_cli(target, request)?;
            let note = render(target, task, &updated)?;
            Ok((updated, note))
        })();
        match install {
            Ok(updated) => (reply, summary) = updated,
            Err(error) => summary.push_str(&format!("\r\nCodex CLI · {error}")),
        }
    }
    if task == Task::Install && p.mode == "forward" && reply["cli_signed"] == false {
        let login = (|| -> Result<()> {
            let current = client::remote_pc::scope(&p)?;
            ensure!(
                current.can_enroll && current.scope == scope.scope,
                "{}",
                reason("wrong_user")
            );
            let mut request = context_for(&p, &current)?;
            request["op"] = json!("cli-login");
            oauth::remote_login(window, || target.login_child(&request))
        })();
        if login.is_ok() {
            reply["cli_signed"] = json!(true);
        } else {
            summary.push_str(t(
                "\r\n기기 연결은 유지했습니다. ‘Codex CLI 로그인’으로 다시 시도하세요.",
                "\r\nDevice connected. Retry Codex CLI sign-in on its device page.",
            ));
        }
    }
    if reused {
        summary.push_str(t(
            "\r\n기존 등록과 브리지를 확인해 이 기기를 목록에 다시 추가했습니다.",
            "Existing registration and bridge verified. Device restored to the list.",
        ));
    } else if recovered {
        summary.push_str(t(
            "\r\n기존 기기 ID를 유지하고 연결 정보를 복구했습니다.",
            "Reconnected with the existing device ID.",
        ));
    } else if replaced {
        summary.push_str(t(
            "\r\n이전 프로필을 보관하고 새 등록으로 연결했습니다.",
            "New registration connected. Previous profile saved.",
        ));
    }
    remember(&p, target, &reply)?;
    Ok(summary)
}
fn remember(p: &client::Profile, target: &Target, reply: &Value) -> Result<()> {
    if reply["configured"] == true || reply.get("legacy").is_some() {
        let address = target.address();
        client::remote_pc::remember(p, address.clone())?;
        let mut cached = reports(p);
        if reply["configured"] == true {
            let mut state = serde_json::Map::new();
            for k in [
                "verified",
                "running",
                "applied",
                "compression",
                "response",
                "cli_signed",
            ] {
                if let Some(flag) = reply[k].as_bool() {
                    state.insert(k.to_owned(), json!(flag));
                }
            }
            for k in ["models", "local"] {
                state.insert(k.to_owned(), json!(reply[k].as_u64()));
            }
            state.insert(
                "version".to_owned(),
                json!(
                    reply["version"]
                        .as_str()
                        .filter(|s| !s.is_empty() && version_ok(s))
                ),
            );
            state.insert(
                "external_cli".to_owned(),
                json!(reply["cli_state"] == "external"),
            );
            if let Some(device) = reply["device"].as_str().filter(|v| admin::device_id(v)) {
                state.insert("device".into(), json!(device));
                for key in ["sync_reason", "sync_state"] {
                    if let Some(value) = reply[key].as_str().filter(|v| {
                        v.len() <= 40
                            && v.bytes()
                                .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'.')
                    }) {
                        state.insert(key.into(), json!(value));
                    }
                }
            }
            cached.insert(address, Value::Object(state));
        } else {
            cached.remove(&address);
        }
        *REPORTS.lock().unwrap() = Some((Sha256::digest(p.key.as_bytes()).into(), cached));
    }
    Ok(())
}

pub(super) fn version_ok(s: &str) -> bool {
    s.is_empty()
        || (s.split('.').count() == 3
            && s.split('.')
                .all(|p| !p.is_empty() && p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit())))
}
fn op(id: i32) -> Option<Task> {
    Some(match id {
        PC_INSTALL => Task::Install,
        PC_LOGIN => Task::Login,
        PC_STATUS => Task::Status,
        PC_SYNC => Task::Sync,
        PC_FORCE => Task::Force,
        PC_PROBE => Task::Probe,
        PC_APPLY => Task::On,
        PC_RESTORE => Task::Off,
        PC_UPDATE => Task::Update,
        PC_COMPRESS => Task::Compress,
        PC_DIRECT => Task::Direct,
        _ => return None,
    })
}
fn diagnostics(reply: &Value) -> String {
    let code = reply["sync_reason"].as_str().unwrap_or("sync");
    let reason = if code == "client_update" {
        reason("client_update")
    } else {
        models::reason(code)
    };
    format!("{} · {reason}", t("모델 동기화", "Model sync"))
}
fn render(target: &Target, action: Task, reply: &Value) -> Result<String> {
    if let Some(legacy) = reply.get("legacy") {
        let kind = match action {
            Task::Status => Action::ClientStatus,
            Task::On => Action::ClientApply,
            Task::Off => Action::ClientRestore,
            Task::Sync => Action::ClientSync,
            _ => anyhow::bail!("Unexpected legacy client reply"),
        };
        return Ok(format!(
            "{} · {}\r\n{}",
            target.title(),
            t(
                "수동 설치 · 브리지는 직접 관리",
                "Manual installation · external bridge"
            ),
            ssh::summary(kind, "", &serde_json::to_vec(legacy)?)?
        ));
    }
    let v = reply["version"]
        .as_str()
        .filter(|x| version_ok(x))
        .context("Invalid CLI version")?;
    let account = reply["account"]
        .as_str()
        .filter(|u| !u.is_empty() && admin::owner(u))
        .context("Invalid login")?;
    let header = format!("{}  ·  {account}", target.title());
    if reply["configured"] != true {
        ensure!(
            !matches!(action, Task::Install | Task::On | Task::Force),
            "{}",
            reason("not_linked")
        );
        return Ok(format!(
            "{header}\r\n{}",
            t(
                "관리 대상 미등록 · ‘설치 및 연결’로 시작하세요.",
                "Not enrolled. Choose Install & connect."
            )
        ));
    }
    let n = reply["models"].as_u64().context("Missing catalog count")?;
    if action == Task::Update {
        ensure!(!v.is_empty(), "{}", reason("cli_probe"));
    }
    let _port = reply["local"]
        .as_u64()
        .filter(|n| (19000..20000).contains(n))
        .context("Invalid bridge port")?;
    let ok = reply["verified"] == true && reply["applied"] == true && reply["running"] == true;
    if action == Task::Force {
        ensure!(
            ok && reply["sync_state"] == "applied",
            "{}",
            reason("model_sync")
        );
    }
    if action == Task::Probe {
        ensure!(
            ok && reply["response"] == true && reply["provider"] == "openai",
            "{}",
            reason("live_check")
        );
    }
    let off = reply["applied"] == false && reply["running"] == false;
    if matches!(action, Task::Install | Task::On) {
        ensure!(ok, "{}", reason("probe"));
    }
    if action == Task::Off {
        ensure!(off, "{}", reason("restore"));
    }
    let state = if ok {
        t("사용 중 · 연결 확인", "On · verified")
    } else if off && reply["restored"] == true {
        t("꺼짐 · 원래 설정 확인", "Off · original settings verified")
    } else if off {
        t("꺼짐 · 로컬 변경 유지", "Off · local edits retained")
    } else {
        t(
            "확인 필요 · ‘켜기’로 복구",
            "Check connection · use On to recover",
        )
    };
    let compression = reply["compression"]
        .as_bool()
        .context("Missing compression status")?;
    if matches!(action, Task::Compress | Task::Direct) {
        ensure!(
            compression == (action == Task::Compress),
            "{}",
            reason("bridge")
        );
    }
    let mode = if compression {
        t("압축 켜짐", "Compression on")
    } else {
        t("압축 꺼짐", "Compression off")
    };
    let details = if action == Task::Status && reply["sync_state"] == "applied" {
        format!("\r\n{}", diagnostics(reply))
    } else {
        String::new()
    };
    let action = match action {
        Task::Login => t("기기 Codex CLI 로그인 확인", "Device Codex CLI signed in"),
        Task::Probe => t("Codex 응답 정상 · openai", "Codex verified · openai"),
        Task::Install => t("기기 등록 및 설정 완료", "Device registered and configured"),
        Task::Status => t("상태 확인", "Status"),
        Task::Sync => t("카탈로그 동기화 완료", "Catalog synced"),
        Task::Force => t("모델 강제 동기화 완료", "Model force sync verified"),
        Task::Update => t("Codex 버전 적용 완료", "Codex version verified"),
        Task::On => t("Codex 연결 완료", "Codex connected"),
        Task::Off => t("Codex 연결 해제", "Codex disconnected"),
        Task::Compress | Task::Direct => t("요청 압축 설정 완료", "Compression verified"),
    };
    let cli = if !v.is_empty() {
        v
    } else if reply["cli_state"] == "external" {
        t(
            "기존 CLI 유지 · 해당 CLI에서 로그인 확인",
            "Existing CLI kept · sign in from that CLI",
        )
    } else {
        t(
            "CLI 확인 필요 · 기기 설정에서 설치 가능",
            "CLI unavailable · install from Device settings",
        )
    };
    Ok(format!(
        "{header}    ·    {action}\r\nCaveman {state}    ·    Codex {cli}    ·    {n} {}    ·    {mode}{details}",
        t("개 모델", "models")
    ))
}

pub(super) fn action(h: HWND, id: i32) -> Result<()> {
    run_form(h, id, |question| confirm(h, question))
}
fn run_form(h: HWND, id: i32, approve: impl FnOnce(&str) -> bool) -> Result<()> {
    if id == SCAN {
        job(h, scan);
        return Ok(());
    }
    let task = op(id).context("Unknown PC command")?;
    let target = target_from(&text(h, PC_TARGET))?;
    let version = if task == Task::Probe {
        text(h, PC_MODEL).trim().to_owned()
    } else if matches!(task, Task::Install | Task::Update) {
        text(h, PC_VERSION).trim().to_owned()
    } else {
        String::new()
    };
    if task == Task::Probe {
        ensure!(
            caveman_transport::valid_model_slug(&version),
            "{}",
            t(
                "검사할 모델 ID를 입력하세요.",
                "Enter the model ID to test."
            )
        )
    } else {
        ensure!(version_ok(&version), "{}", reason("version"));
    }
    let _ = target.bind()?;
    let profile = client::load().context(t(
        "먼저 이 PC에서 일반 기기 프로필을 가져오세요.",
        "Import a personal device profile under Connection first.",
    ))?;
    let title = target.title();
    let version = if task == Task::Force {
        reports(&profile)
            .get(&target.address())
            .and_then(|r| r["device"].as_str())
            .filter(|v| admin::device_id(v))
            .context(t(
                "이 기기의 ‘상태 확인’을 먼저 실행하세요.",
                "Check this device’s status first.",
            ))?
            .to_owned()
    } else {
        version
    };
    let ver = if version.is_empty() && task == Task::Install {
        t(
            "기존 CLI 유지 · 없으면 동봉 버전 설치 시도",
            "Keep existing CLI · try bundled version if missing",
        )
    } else if version.is_empty() {
        t("최신 안정 버전", "Latest stable")
    } else {
        &version
    };
    if !matches!(task, Task::Status | Task::Sync | Task::Login) {
        let what = match task {
            Task::Force => format!("{}\n{}\n\n{}",profile.url,version,
                t("이 기기만 모델 설정을 강제 동기화할까요? 기기에서 현재 설정을 백업한 뒤 Pod의 기본 모델과 Hub가 관리하는 연결 설정을 다시 적용합니다. 해당 항목의 직접 수정 내용은 덮어쓸 수 있습니다. 다른 기기와 Pod 설정은 변경하지 않습니다.",
                  "Force sync only this device? After a local backup, apply the Pod default model and Hub-managed connection settings. Local changes to those fields can be overwritten. Other devices and Pod settings are unchanged.")),
            Task::Probe=>format!("{}\n{}  ·  openai  ·  {version}\n{}",profile.url,
                if profile.mode=="forward"{t("이 기기의 인증 정보를 Pod에 전달합니다.","Forward this device's credentials to the Pod.")}
                else{t("Pod 인증 사용","Pod authentication")},
                t("선택한 기기에서 실제 Codex 요청을 한 번 보낼까요? 사용량 또는 요금이 발생할 수 있습니다.",
                "Send one real Codex request from this device? Usage or charges may apply.")),
            Task::Install => {
                let s = &profile;
                let auth = if s.mode=="forward" {
                    t(
                        "이 Pod는 Codex의 앱 인증 정보를 전달받을 수 있습니다.",
                        "This Pod may receive Codex app credentials.",
                    )
                } else {
                    ""
                };
                format!(
                    "{}\n\n{}   ·   {}\nCodex    {ver}\n{}\n\n{auth}",
                    t(
                        "이 PC를 등록하고 Codex 연결을 설정할까요?",
                        "Register this PC and configure Codex?"
                    ),
                    s.name,
                    s.url,
                    t(
                        "Codex 설정과 전용 브리지를 적용합니다. CLI가 없으면 설치를 시도하고 필요한 경우 Bash 경로를 추가합니다. CLI 설치 실패 시에도 연결은 유지됩니다.",
                        "Apply Codex settings and the user bridge. If the CLI is missing, try installing it and adjusting Bash PATH as needed. The connection survives a CLI installation failure."
                    )
                )
            }
            Task::Update => format!(
                "{}   {ver}",
                t(
                    "이 PC의 관리형 Codex CLI를 설치하거나 업데이트할까요?",
                    "Install or update this managed Codex CLI?"
                )
            ),
            Task::On => t(
                "이 PC에서 브리지를 시작하고 Codex에 연결할까요?",
                "Start this PC's bridge and connect Codex?",
            )
            .into(),
            Task::Compress=>t("이 PC에서 Caveman 요청 압축을 켤까요? 실행 중인 전용 브리지만 다시 시작합니다.",
                "Enable compression on this PC? Only its active bridge will restart.").into(),
            Task::Direct=>t("이 PC에서 요청 압축을 끌까요? OpenCodex 연결은 유지하고 실행 중인 전용 브리지만 다시 시작합니다.",
                "Disable compression but keep OpenCodex connected? Only this bridge will restart.").into(),
            Task::Off => t(
                "이 PC만 기존 Codex 설정으로 복원하고 전용 브리지를 끌까요?",
                "Restore this PC's previous Codex settings and stop its managed bridge?",
            )
            .into(),
            _ => unreachable!(),
        };
        if !approve(&format!("{title}\n\n{what}")) {
            return Ok(());
        }
    }
    let note = if matches!(task, Task::Install | Task::Update) {
        t(
            "공식 Codex 패키지를 확인하고 있습니다. 내려받는 데 몇 분이 걸릴 수 있습니다.",
            "Checking the official Codex package. Download may take several minutes.",
        )
    } else {
        t(
            "설정과 브리지 상태를 확인하고 있습니다.",
            "Checking settings and bridge status.",
        )
    };
    let window = h as usize;
    super::task(h, &format!("{title}\r\n{note}"), move || {
        let summary = perform(window, &target, task, &version, profile)
            .map_err(|error| anyhow::anyhow!("{title}\r\n{error}"))?;
        Ok((summary, Next::Stay))
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn enrollment_requires_verified_settings_but_not_a_cli() {
        for target in [Target::Ssh("myhost".into()), Target::Wsl("Ubuntu".into())] {
            let mut reply = json!({
                "configured":true, "account":"member", "version":"", "local":19500,
                "models":2, "verified":true, "running":true, "applied":true,
                "compression":true, "cli_state":"external"
            });
            let existing = render(&target, Task::Install, &reply).unwrap();
            reply["cli_state"] = json!("missing");
            let fresh = render(&target, Task::Install, &reply).unwrap();
            assert_ne!(existing, fresh);
            assert!(render(&target, Task::Update, &reply).is_err());
            for key in ["configured", "applied", "running", "verified"] {
                reply[key] = json!(false);
                assert!(render(&target, Task::Install, &reply).is_err());
                reply[key] = json!(true);
            }
        }
    }
    #[test]
    fn force_requires_verified_settings_and_a_successful_sync() {
        assert_eq!(op(PC_FORCE), Some(Task::Force));
        assert_eq!(Task::Force.name(), "force-sync");
        let t = Target::Ssh("test@testhost".to_owned());
        let mut reply = json!({"configured":true,"account":"test","version":"","local":19111,
            "models":2,"verified":true,"running":true,"applied":true,"compression":true});
        assert!(render(&t, Task::Force, &reply).is_err());
        reply["sync_state"] = json!("applied");
        assert!(render(&t, Task::Force, &reply).is_ok());
        reply["verified"] = json!(false);
        assert!(render(&t, Task::Force, &reply).is_err());
        reply["sync_reason"] = json!("untrusted-file-path");
        assert!(!diagnostics(&reply).contains("untrusted-file-path"));
    }
    #[test]
    fn linux_targets_remain_independent() {
        assert!(matches!(
            target_from("WSL · Ubuntu-24.04"),
            Ok(Target::Wsl(_))
        ));
        assert!(matches!(target_from("member@myhost"), Ok(Target::Ssh(_))));
        for bad in ["", "WSL · --shutdown", "a b", "root@foo;id", "-C test"] {
            assert!(target_from(bad).is_err())
        }
        for id in [
            PC_INSTALL,
            PC_STATUS,
            PC_SYNC,
            PC_FORCE,
            PC_APPLY,
            PC_RESTORE,
            PC_UPDATE,
            PC_COMPRESS,
            PC_DIRECT,
        ] {
            assert!(op(id).is_some())
        }
        for v in ["", "0.177.3", "0.177.4"] {
            assert!(version_ok(v))
        }
        for v in ["x", "1.1", "latest", "1.2.3-rc", "1.2.3 echo", "0..0"] {
            assert!(!version_ok(v))
        }
    }
}
