//! Join a pre-existing Linux registration through its *own* SSH issuer.
//! This operation only issues a fresh Windows device. The Linux client,
//! original Windows enrollment, account store and firewall are untouched.
use super::*;

#[derive(Clone, PartialEq, Eq)]
struct Offer {
    host: String,
    owner: String,
    device: String,
    pod: ssh::Pod,
    identity: [u8; 32],
    web: bool,
}
static OFFER: Mutex<Option<Offer>> = Mutex::new(None);

#[cfg(test)]
pub(in crate::control) fn fixture_link(pod: ssh::Pod) {
    *OFFER.lock().unwrap() = Some(Offer {
        host: "lab@my-linux".into(),
        owner: "lab".into(),
        device: "linux-fixture".into(),
        pod,
        identity: [0; 32],
        web: true,
    });
}
pub(in crate::control) fn clear() {
    *OFFER.lock().unwrap() = None;
}
pub(in crate::control) fn visible() -> Option<Value> {
    if PAGE.load(Ordering::Relaxed) != CLIENTS {
        return None;
    }
    let view = desktop::current();
    let id = view.account.as_ref()?.key_id;
    OFFER
        .lock()
        .ok()?
        .as_ref()
        .filter(|o| o.identity == id)
        .map(|o| {
            json!({"host":o.host,"account":o.owner,"device":o.device,"pod":o.pod.name,
               "forward":o.pod.forward,"web":o.web})
        })
}
fn changed() -> &'static str {
    t(
        "등록이나 SSH 대상이 변경됐습니다. 기기 상태를 다시 확인하세요.",
        "The registration or SSH target changed. Check the device again.",
    )
}
fn mismatch() -> &'static str {
    t(
        "이 Linux 계정에는 다른 사용자 그룹의 연결이 있습니다. 해당 그룹의 저장된 연결로 전환하거나 다른 SSH 계정을 선택하세요. 기존 등록은 유지했습니다.",
        "This Linux login is linked to another user group. Select a saved connection in that group or a different SSH login. The registration is unchanged.",
    )
}
fn matches_pod(pod: &ssh::Pod, p: &client::Profile, pin: &str) -> bool {
    pod.active
        && admin::pod(&pod.name)
        && pod.endpoint() == p.url
        && pod.forward == (p.mode == "forward")
        && admin::fingerprint(pin)
        && pod
            .fingerprint
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case(pin))
}

fn owner_offer(target: &Target, p: &client::Profile, q: &Value, v: &Value) -> Result<Offer> {
    let Target::Ssh(host) = target else {
        anyhow::bail!("{}", mismatch())
    };
    let owner = v["account"]
        .as_str()
        .filter(|s| !s.is_empty() && admin::owner(s))
        .context(changed())?;
    let device = v["device"]
        .as_str()
        .filter(|s| admin::device_id(s) && *s != p.name)
        .context(changed())?;
    let pin = q["fingerprint"].as_str().context(changed())?;
    let pods = ssh::pods(host, owner).context(mismatch())?;
    let mut same = pods.into_iter().filter(|pod| matches_pod(pod, p, pin));
    let pod = same.next().context(mismatch())?;
    ensure!(
        same.next().is_none() && ssh::has_registration(host, owner, &pod, device)?,
        "{}",
        mismatch()
    );
    Ok(Offer {
        host: host.clone(),
        owner: owner.into(),
        device: device.into(),
        pod,
        identity: models::identify(p),
        web: p.admin_key.is_some(),
    })
}
fn check(target: &Target, p: &client::Profile, request: &Value) -> Result<Option<Offer>> {
    let mut q = request.clone();
    q["op"] = json!("check-binding");
    let info = target.call(&q, None)?;
    match info["binding"].as_str() {
        Some("new" | "current" | "manual") => Ok(None),
        Some("owner") => Ok(Some(owner_offer(target, p, &q, &info)?)),
        Some("other") => anyhow::bail!("{}", mismatch()),
        _ => anyhow::bail!("{}", changed()),
    }
}
pub(super) fn inspect(
    target: &Target,
    p: &client::Profile,
    request: &Value,
) -> Result<Option<String>> {
    clear();
    let Some(offer) = check(target, p, request)? else {
        return Ok(None);
    };
    let note = t(
        "이 Linux 기기는 같은 Pod에 다른 사용자 그룹으로 등록돼 있습니다.",
        "This Linux device is already registered in another group on this Pod.",
    )
    .to_owned();
    *OFFER.lock().unwrap() = Some(offer);
    Ok(Some(note))
}
fn recheck(o: &Offer) -> Result<client::Profile> {
    let p = client::load()?;
    ensure!(models::identify(&p) == o.identity, "{}", changed());
    let scope = client::remote_pc::scope(&p)?;
    ensure!(scope.can_enroll, "{}", changed());
    let q = context_for(&p, &scope)?;
    let renewed = check(&Target::Ssh(o.host.clone()), &p, &q)?;
    ensure!(renewed.as_ref() == Some(o), "{}", changed());
    Ok(p)
}
pub(in crate::control) fn begin(h: HWND) -> Result<()> {
    let offer = OFFER.lock().unwrap().clone().context(changed())?;
    ensure!(
        PAGE.load(Ordering::Relaxed) == CLIENTS
            && text(h, PC_TARGET) == offer.host
            && visible().is_some(),
        "{}",
        changed()
    );
    let mut prompt = format!(
        "{} · {} · {}\n{}\n\n{}",
        offer.host,
        offer.owner,
        offer.pod.name,
        offer.device,
        t(
            "이 Windows PC를 위 Linux 기기의 사용자 그룹에 추가하고 Codex를 연결할까요?\n기존 Windows 등록은 저장된 연결에 남습니다. Linux 기기와 로그인은 유지됩니다.",
            "Add this Windows PC to the Linux device’s group and connect Codex?\nThe previous Windows profile stays saved. The Linux device and its login are unchanged."
        )
    );
    if offer.web {
        prompt.push_str(t("\n새 등록은 일반 기기입니다. 웹 편집은 이전 프로필에서 사용할 수 있습니다.",
            "\nThe new registration is a standard device. Use the previous profile for dashboard editing."));
    }
    if offer.pod.forward {
        prompt.push_str(t(
            "\n이 Pod가 Codex의 인증 정보를 전달받을 수 있습니다. 신뢰하는 서버에서만 계속하세요.",
            "\nThis Pod may receive Codex credentials. Continue only if you trust this server.",
        ));
    }
    if !confirm(h, &prompt) {
        return Ok(());
    }
    task(
        h,
        t(
            "기존 Linux 기기를 확인하고 이 PC를 추가합니다.",
            "Verifying Linux and linking this PC.",
        ),
        move || {
            let note = join(&offer)?;
            clear();
            Ok((note, Next::Stay))
        },
    );
    Ok(())
}
fn join(o: &Offer) -> Result<String> {
    let prior = recheck(o)?;
    let already_applied = client::is_applied()?;
    let codex_only = !already_applied || client::managed_codex_only()?;
    let mut random = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(&mut *random);
    let pass = Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_slice()));
    let id = format!("winpc{:012x}", OsRng.next_u64() & 0xffffffffffff);
    let port = std::net::TcpListener::bind(("127.0.0.1", 0))?
        .local_addr()?
        .port();
    let sealed = Zeroizing::new(ssh::pair(
        &o.host,
        &o.owner,
        &o.pod,
        &id,
        port,
        ssh::PairAccess::SameUser(&o.device),
        &pass,
    )?);
    let mut imported = false;
    let mut receipt = None;
    let target = Target::Ssh(o.host.clone());
    let operation = || -> Result<client::Profile> {
        let p = client::import_checked(&sealed, &pass, |next| {
            ensure!(
                next.name == id
                    && next.url == prior.url
                    && next.port == port
                    && next.mode == prior.mode
                    && next.admin_key.is_none()
                    && next.admin_port == o.pod.admin_port
                    && dashboard::cert_hash(&prior.ca_pem)? == dashboard::cert_hash(&next.ca_pem)?,
                "{}",
                changed()
            );
            let scope = client::remote_pc::scope(next)?;
            ensure!(
                scope.can_enroll && scope.devices.contains(&o.device),
                "{}",
                mismatch()
            );
            let mut request = context_for(next, &scope)?;
            request["op"] = json!("status");
            let reply = target.call(&request, None)?;
            ensure!(
                reply["configured"] == true && reply["account"] == o.owner,
                "{}",
                changed()
            );
            render(&target, Task::Status, &reply)?;
            receipt = Some(reply);
            ensure!(
                models::identify(&client::load()?) == o.identity,
                "{}",
                changed()
            );
            Ok(())
        })?;
        imported = true;
        Ok(p)
    };
    let result = switch(codex_only, operation);
    if let Err(e) = result {
        if !imported {
            let cmd =
                admin::command(Action::Revoke, &o.pod.name, "", &id, false).context(changed())?;
            ssh::run(
                &o.host,
                &o.owner,
                &cmd,
                Action::Revoke,
                Zeroizing::new(String::new()),
            )
            .with_context(|| {
                format!(
                    "{} · {id}",
                    t(
                        "새 기기의 등록 취소를 확인하세요.",
                        "Check revocation for the fresh enrollment."
                    )
                )
            })?;
        } else {
            if !already_applied
                && !client::is_applied()?
                && client::load().is_ok_and(|active| active.name == id)
            {
                client::activate(&prior.name)?;
            }
            return Err(e.context(format!(
                "{} · {id}",
                t(
                    "새 등록을 보관했습니다. 저장된 연결에서 다시 시도하세요.",
                    "Device saved. Retry it in Saved connections."
                )
            )));
        }
        return Err(e);
    }
    let linked = client::load()?;
    ensure!(linked.name == id, "{}", changed());
    let reply = receipt.context(changed())?;
    remember(&linked, &target, &reply)?;
    Ok(format!(
        "{}\r\n{}",
        result?,
        t(
            "이 PC를 Linux 기기와 같은 그룹에 연결했습니다. 기존 Windows 등록도 보관했습니다.",
            "This PC now shares the Linux device’s group. The previous Windows profile is saved.",
        )
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_original_pinned_pod_can_offer_a_join() {
        let fp = "a".repeat(64);
        let mut pod = ssh::Pod {
            name: "lab".into(),
            active: true,
            ip: "192.168.77.42".parse().unwrap(),
            port: 18787,
            forward: true,
            admin_port: Some(18801),
            inactive: None,
            fingerprint: Some(fp.clone()),
        };
        let p = client::Profile {
            name: "pc".into(),
            url: pod.endpoint(),
            mode: "forward".into(),
            key: String::new(),
            local_key: String::new(),
            port: 19912,
            ca_pem: String::new(),
            compression: true,
            admin_port: None,
            admin_key: None,
        };
        assert!(matches_pod(&pod, &p, &fp));
        assert!(!matches_pod(&pod, &p, &"b".repeat(64)));
        pod.forward = false;
        assert!(!matches_pod(&pod, &p, &fp));
        pod.forward = true;
        pod.active = false;
        assert!(!matches_pod(&pod, &p, &fp));
        pod.active = true;
        pod.port += 1;
        assert!(!matches_pod(&pod, &p, &fp));
        pod.port -= 1;
        pod.fingerprint = None;
        assert!(!matches_pod(&pod, &p, &fp));
    }
    #[test]
    #[ignore = "Read-only membership and endpoint check for one explicitly selected SSH device"]
    fn check_registered_ssh_target() -> Result<()> {
        ensure!(std::env::var("CAVEMAN_PC_TEST")? == "read-only-membership");
        let host = std::env::var("CAVEMAN_PC_SSH")?;
        let p = client::load()?;
        let scope = client::remote_pc::scope(&p)?;
        ensure!(scope.can_enroll);
        let request = context_for(&p, &scope)?;
        let target = target_from(&host)?;
        let state = check(&target, &p, &request)?;
        match std::env::var("CAVEMAN_EXPECT_GROUP")?.as_str() {
            "other" => {
                let plan = state.context("Missing ownership check")?;
                ensure!(
                    plan.host == host
                        && plan.pod.endpoint() == p.url
                        && plan.owner == std::env::var("CAVEMAN_TEST_OWNER")?
                );
                recheck(&plan)?;
                println!(
                    "Verified preflight: different group, SSH issuer, Pod, certificate, original registration and recheck."
                );
            }
            "same" => {
                ensure!(state.is_none());
                let mut q = request;
                q["op"] = json!("status");
                let reply = target.call(&q, None)?;
                ensure!(
                    reply["configured"] == true
                        && reply["verified"] == true
                        && reply["running"] == true
                        && reply["applied"] == true
                );
                ensure!(reply["models"].as_u64().unwrap_or_default() > 0);
                ensure!(reply["account"] == std::env::var("CAVEMAN_TEST_OWNER")?);
                println!(
                    "Verified shared membership: Linux service, port, model catalog, Codex configuration and live gateway."
                );
            }
            _ => anyhow::bail!("test not enabled"),
        }
        Ok(())
    }

    #[test]
    #[ignore = "Explicit opt-in only: issue a non-admin registration and connect the real Windows CLI"]
    fn approved_ordinary_windows_link() -> Result<()> {
        let env = |name| std::env::var(name);
        ensure!(env("CAVEMAN_PC_TEST")? == "approved-owner-link-on-existing-pod");
        ensure!(std::env::var_os("CAVEMAN_CLIENT_HOME").is_none());
        let target = target_from(&env("CAVEMAN_PC_SSH")?)?;
        let original = client::load()?;
        ensure!(
            original.name == env("CAVEMAN_SOURCE_DEVICE")?
                && original.url == env("CAVEMAN_POD_EXPECTED")?
                && original.mode == env("CAVEMAN_APPROVED_MODE")?
                && !client::is_applied()?
        );
        ensure!(
            bridge_pid() == Some(env("CAVEMAN_LINK_PID")?.parse()?)
                && matches!(status(), Status::Online | Status::Ready)
        );
        win_cli::diagnostic_binary()?;
        let scope = client::remote_pc::scope(&original)?;
        ensure!(scope.can_enroll);
        let q = context_for(&original, &scope)?;
        let offer = check(&target, &original, &q)?.context("Source group has already changed")?;
        ensure!(
            offer.owner == env("CAVEMAN_TEST_OWNER")?
                && offer.device == env("CAVEMAN_REMOTE_DEVICE")?
                && offer.pod.name == env("CAVEMAN_TEST_POD")?
        );
        let approved_pin = dashboard::cert_hash(&original.ca_pem)?;
        let prior = client::profiles()?;
        join(&offer)?;
        let linked = client::load()?;
        ensure!(
            linked.name != original.name
                && linked.admin_key.is_none()
                && linked.url == original.url
                && linked.mode == original.mode
                && client::managed_codex_only()?
        );
        let profiles = client::profiles()?;
        ensure!(profiles.len() == prior.len() + 1 && prior.iter().all(|p| profiles.contains(p)));
        let current = client::remote_pc::scope(&linked)?;
        ensure!(
            current.can_enroll
                && current.devices.contains(&offer.device)
                && current.devices.contains(&linked.name)
                && !current.devices.contains(&original.name)
        );
        ensure!(dashboard::cert_hash(&linked.ca_pem)? == approved_pin);
        let models = client::model_group(&linked)?;
        ensure!(models["models"].as_array().is_some_and(|m| !m.is_empty()));
        println!(
            "Linked Windows as a standard device. Saved previous profile. Verified Linux membership, Windows CLI configuration, live bridge and catalog."
        );
        Ok(())
    }
}
