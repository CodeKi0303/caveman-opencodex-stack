//! Verify the GUI bridge owns the IPv4 loopback listener before writing
//! Codex settings. Never send credentials or a health probe to an unknown port.
use super::*;
use anyhow::bail;
use std::{
    io,
    mem::{align_of, offset_of, size_of, size_of_val},
    net::{Ipv4Addr, TcpListener},
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetTcpTable2, MIB_TCP_STATE_LISTEN, MIB_TCPROW2, MIB_TCPTABLE2,
};

fn owns(port: u16, pid: u32) -> io::Result<bool> {
    const _: () = assert!(align_of::<MIB_TCPTABLE2>() <= align_of::<u32>());
    let mut table = vec![0u32; 4096];
    for _ in 0..4 {
        let mut n = size_of_val(table.as_slice()) as u32;
        // The allocation is aligned for the Windows table and is never
        // accessed as a row array until the API reports success.
        let code = unsafe { GetTcpTable2(table.as_mut_ptr().cast(), &mut n, 0) };
        if code == ERROR_INSUFFICIENT_BUFFER && (4..=64 * 1024 * 1024).contains(&n) {
            table.resize((n as usize).div_ceil(4) + 64, 0);
            continue;
        }
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code as i32));
        }
        let count = table[0] as usize;
        let start = offset_of!(MIB_TCPTABLE2, table);
        if count > size_of_val(table.as_slice()).saturating_sub(start) / size_of::<MIB_TCPROW2>() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // Windows stores the local address and port in network byte order.
        let rows = unsafe {
            std::slice::from_raw_parts(
                table.as_ptr().cast::<u8>().add(start).cast::<MIB_TCPROW2>(),
                count,
            )
        };
        return Ok(rows.iter().any(|row| {
            row.dwState == MIB_TCP_STATE_LISTEN as u32
                && row.dwOwningPid == pid
                && row.dwLocalAddr.to_ne_bytes() == Ipv4Addr::LOCALHOST.octets()
                && u16::from_be(row.dwLocalPort as u16) == port
        }));
    }
    Err(io::ErrorKind::WouldBlock.into())
}

pub(super) fn guidance(state: Status, applied: bool) -> &'static str {
    match state {
        Status::PortBusy | Status::PortDenied | Status::LocalError if applied => t(
            "연결 설정이 적용된 상태입니다. 앱별 설정에서 기존 설정을 복원한 뒤 다시 연결하세요.",
            "Settings are already applied. Restore them in Apps before reconnecting.",
        ),
        Status::PortBusy | Status::PortDenied => t(
            "이 PC의 포트를 열 수 없습니다. 연결을 적용하면 빈 포트를 자동으로 찾습니다.",
            "This local port is unavailable. Applying a connection will find a free port.",
        ),
        Status::BindFailed => t(
            "브리지가 이 PC의 로컬 주소를 열지 못했습니다.",
            "Bridge could not open the local address.",
        ),
        Status::InvalidBridge => t(
            "저장된 장치 정보나 인증서를 확인하세요. 필요하면 연결 파일을 다시 가져오세요.",
            "Check the device profile and certificate. Import the connection again if needed.",
        ),
        Status::SettingsUnavailable => t(
            "Caveman 설정 폴더의 접근 권한과 복원 기록을 확인하세요.",
            "Check access to the Caveman settings folder and recovery record.",
        ),
        Status::RuntimeFailed => t(
            "브리지를 시작하지 못했습니다. 트레이에서 종료하고 다시 시작하세요.",
            "Bridge could not initialize. Exit it from the tray and start it again.",
        ),
        _ => t(
            "저장된 연결과 브리지를 확인하세요. 이전 브리지는 트레이에서 종료한 뒤 다시 연결하세요.",
            "Check the saved profile. Exit an older Bridge from the tray, then reconnect.",
        ),
    }
}

fn verified(port: u16, pid: u32) -> Result<bool> {
    owns(port, pid).map_err(|_| {
        anyhow::anyhow!(t(
            "로컬 포트 소유자를 확인하지 못해 설정을 변경하지 않았습니다.",
            "Cannot verify the local port owner. App settings were left unchanged."
        ))
    })
}

/// Never send a stop signal to an unrelated listener that occupied the saved
/// port. Offline restoration must remain possible even without the service.
pub(super) fn disconnect() -> Result<String> {
    let owned = client::load().ok().and_then(|p| {
        let pid = bridge_pid()?;
        if !owns(p.port, pid).ok()? {
            return None;
        }
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(2))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        let value: serde_json::Value = http
            .get(format!("http://127.0.0.1:{}/healthz", p.port))
            .send()
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .ok()?;
        if value["service"] != "caveman-native-bridge" || value["pid"] != pid {
            return None;
        }
        Some((pid, p.port, value["active_requests"].as_u64()?))
    });
    ensure!(
        owned.is_none_or(|(_, _, active)| active == 0),
        "{}",
        t(
            "이 PC의 요청이 끝난 뒤 다시 시도하세요.",
            "Retry after this PC's requests finish."
        )
    );
    client::restore()?;
    if let Some((pid, port, _)) = owned
        && bridge_pid() == Some(pid)
        && owns(port, pid).unwrap_or(false)
        && send(STOP) == Some(1)
    {
        for _ in 0..50 {
            if bridge_pid() != Some(pid) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(if bridge_pid().is_none() {
        t(
            "기존 설정으로 복원했고 브리지는 꺼져 있습니다.",
            "Original settings restored. Bridge is off.",
        )
    } else {
        t(
            "설정은 복원했습니다. 브리지 종료는 확인하지 못했습니다.",
            "Settings restored. Bridge shutdown could not be verified.",
        )
    }
    .to_owned())
}

fn probe_conflict(port: u16) -> bool {
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_err_and(|e| {
        matches!(
            Status::bind_failure(&e),
            Status::PortBusy | Status::PortDenied
        )
    })
}

fn reserve_free(old: u16) -> Result<TcpListener> {
    let first = rand::random::<u16>() % 1000;
    for step in 0..1000u16 {
        let port = 19000 + (first + step) % 1000;
        if port == old {
            continue;
        }
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(guard) => return Ok(guard),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) => {}
            Err(_) => break,
        }
    }
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).context(t(
        "빈 로컬 포트를 열지 못했습니다. 이 PC의 포트 제한을 확인하세요.",
        "No free loopback port could be opened. Check local port restrictions.",
    ))?;
    ensure!(
        socket.local_addr()?.port() >= 1024,
        "Unexpected system port"
    );
    Ok(socket)
}

fn choose_if_busy(p: &client::Profile, state: Status, pid: u32) -> Result<TcpListener> {
    ensure!(
        matches!(
            state,
            Status::LocalError | Status::PortBusy | Status::PortDenied
        ),
        "{}",
        guidance(state, false)
    );
    let applied = client::is_applied().context(guidance(Status::SettingsUnavailable, false))?;
    ensure!(!applied, "{}", guidance(state, true));
    // A legacy tray combines port, profile and settings errors. Recheck
    // the local bind and validate the complete config before any change.
    ensure!(
        !verified(p.port, pid)? && probe_conflict(p.port),
        "{}",
        guidance(Status::LocalError, false)
    );
    let invalid = || anyhow::anyhow!(guidance(Status::InvalidBridge, false));
    let config = crate::tray::config(p).map_err(|_| invalid())?;
    caveman_transport::Bridge::new(config).map_err(|_| invalid())?;
    reserve_free(p.port)
}

fn wait_for_listener(p: &mut client::Profile) -> Result<()> {
    let mut moves = 0;
    let mut wrong_owner = 0;
    for _ in 0..80 {
        let state = status();
        if matches!(state, Status::Ready | Status::Online) {
            if let Some(pid) = bridge_pid()
                && verified(p.port, pid)?
                && bridge_pid() == Some(pid)
                && matches!(status(), Status::Ready | Status::Online)
            {
                return Ok(());
            }
            wrong_owner += 1;
            ensure!(
                wrong_owner < 6,
                "{}",
                t(
                    "이 PC의 브리지와 포트 소유자가 다릅니다. 앱별 설정에서 브리지를 다시 연결하세요.",
                    "Port owner mismatch. Use Reconnect Bridge in Apps."
                )
            );
        } else if state.local_failure() {
            let pid = bridge_pid().context(t(
                "브리지 실행 상태를 확인하세요.",
                "Check that Bridge is running.",
            ))?;
            ensure!(
                moves < 3,
                "{}",
                t(
                    "다른 로컬 포트도 열지 못했습니다. 이 PC의 포트 제한을 확인하세요.",
                    "Several local ports were unavailable. Check this PC's port restrictions."
                )
            );
            let guard = choose_if_busy(p, state, pid)?;
            *p = client::set_port_for(p, guard.local_addr()?.port()).context(t(
                "프로필이 변경됐거나 포트를 저장할 수 없습니다. 저장된 연결을 다시 확인하세요.",
                "The profile changed or the port could not be saved. Check the active profile.",
            ))?;
            drop(guard);
            moves += 1;
            wrong_owner = 0;
            reconnect()?;
        } else if matches!(state, Status::Rejected | Status::RestoreFailed) {
            bail!("{}", describe(state));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "{} · {} (127.0.0.1:{})",
        t(
            "브리지 연결을 확인하지 못했습니다",
            "Could not confirm Bridge"
        ),
        describe(status()),
        p.port
    )
}

pub(super) fn wait(p: &mut client::Profile) -> Result<()> {
    let original = p.port;
    let result = wait_for_listener(p);
    if result.is_err() && p.port != original {
        if client::set_port_for(p, original).is_err() {
            bail!(
                "{}",
                t(
                    "연결이 중단됐습니다. 활성 프로필의 로컬 포트를 확인하세요.",
                    "Connection interrupted. Check the active profile’s local port."
                )
            );
        }
        p.port = original;
        let _ = send(RELOAD);
    }
    result
}

#[cfg(test)]
mod tests;
