//! The picker and the upload share a validated, immutable snapshot. Never
//! reopen a path after approval or carry an attachment across Pod selections.
use super::*;
use caveman_pod_proxy::ca::{self, Bundle, Invalid};
use std::{ffi::OsString, io::Read, path::Path, sync::Arc};

static SELECTED: Mutex<Option<([u8; 32], Arc<Bundle>)>> = Mutex::new(None);

pub(in crate::control) fn clear() {
    *SELECTED.lock().unwrap() = None;
}

pub(in crate::control) fn state(h: HWND) -> Option<ca::State> {
    let r = current(h)?;
    if !r.same_source || !r.gateway.online() || !r.pod.active || r.certificate.is_empty() {
        return None;
    }
    r.outbound.ca
}

pub(in crate::control) fn needs_review(h: HWND) -> bool {
    current(h).is_some_and(|r| {
        r.same_source && r.gateway.online() && r.gateway.healthy && r.outbound.ca.is_none()
    })
}

fn active(state: &ca::State) -> Option<Arc<Bundle>> {
    SELECTED
        .lock()
        .unwrap()
        .as_ref()
        .filter(|(scope, _)| *scope == state.review)
        .map(|(_, file)| Arc::clone(file))
}

fn explain(reason: Invalid) -> &'static str {
    match reason {
        Invalid::Private => t(
            "개인키가 포함된 파일은 첨부할 수 없습니다. 조직이 배포한 공개 CA 인증서만 선택하세요.",
            "Private keys are not accepted. Choose a public CA certificate from your organization.",
        ),
        Invalid::NotCa => t(
            "CA 인증서가 아닙니다. 사이트 또는 서버 인증서 대신 조직의 루트 또는 중간 CA를 선택하세요.",
            "Choose a root or intermediate CA from your organization. Server certificates are not accepted.",
        ),
        Invalid::Expired => t(
            "첨부한 인증서가 만료됐습니다. 새 CA 인증서를 선택하세요.",
            "The selected certificate has expired. Choose a current CA.",
        ),
        Invalid::Future => t(
            "아직 유효하지 않은 인증서입니다. 인증서 시작일과 PC 시각을 확인하세요.",
            "The certificate is not yet valid. Check its start date and the PC clock.",
        ),
        Invalid::Count => t(
            "한 파일에 공개 CA 인증서를 4장까지 넣을 수 있습니다.",
            "Use a file containing up to four CA certificates.",
        ),
        Invalid::Size => t(
            "CA 인증서 파일은 PEM 변환 후에도 128 KiB 이하여야 합니다.",
            "The CA file must fit within 128 KiB before and after PEM conversion.",
        ),
        Invalid::Duplicate => t(
            "같은 인증서가 중복되어 있습니다. 한 장씩만 넣어 주세요.",
            "Duplicate certificates are not allowed.",
        ),
        Invalid::Format => t(
            "PEM 또는 DER 형식의 공개 CA 인증서를 선택하세요. PFX와 개인키는 지원하지 않습니다.",
            "Select a public PEM or DER CA certificate. PFX and private keys are not supported.",
        ),
    }
}

fn load(path: &Path) -> Result<Bundle> {
    let unavailable = t(
        "선택한 CA 파일을 읽을 수 없습니다. 로컬 인증서 파일을 확인하세요.",
        "Could not read the selected CA file.",
    );
    let mut data = Zeroizing::new(Vec::new());
    let file = std::fs::File::open(path).ok().context(unavailable)?;
    ensure!(file.metadata().is_ok_and(|m| m.is_file()), "{unavailable}");
    file.take(ca::MAX_FILE as u64 + 1)
        .read_to_end(&mut data)
        .ok()
        .context(unavailable)?;
    Bundle::parse(&data).map_err(|why| anyhow::anyhow!("{}", explain(why)))
}

fn attach(state: &ca::State, bundle: Bundle) -> Result<()> {
    ensure!(
        bundle.pins() != state.pins,
        "{}",
        t(
            "같은 CA가 이 Pod에 이미 적용되어 있습니다.",
            "This CA is already installed on the Pod."
        )
    );
    *SELECTED.lock().unwrap() = Some((state.review, Arc::new(bundle)));
    Ok(())
}

#[cfg(test)]
pub(in crate::control) fn fixture(h: HWND, bundle: Bundle) -> Result<()> {
    attach(&state(h).context("CA fixture not ready")?, bundle)
}

fn pick(h: HWND, state: ca::State) -> Result<()> {
    let mut path = [0u16; 32768];
    let filter = wide(t(
        "공개 CA 인증서 (*.crt, *.cer, *.pem, *.der)\0*.crt;*.cer;*.pem;*.der\0모든 파일\0*.*\0",
        "Public CA certificates (*.crt, *.cer, *.pem, *.der)\0*.crt;*.cer;*.pem;*.der\0All files\0*.*\0",
    ));
    let title = wide(t(
        "이 Pod에서 신뢰할 CA 인증서 선택",
        "Choose a trusted CA for this Pod",
    ));
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrFilter: filter.as_ptr(),
        lpstrTitle: title.as_ptr(),
        Flags: OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_HIDEREADONLY,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        ensure!(
            unsafe { CommDlgExtendedError() } == 0,
            "{}",
            t(
                "인증서 파일 선택 창을 열 수 없습니다.",
                "Could not open the certificate picker."
            )
        );
        return Ok(());
    }
    let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
    let file = PathBuf::from(OsString::from_wide(&path[..len]));
    clear();
    task(
        h,
        t(
            "첨부한 CA를 이 PC에서 확인하고 있습니다.",
            "Checking the CA on this PC.",
        ),
        move || {
            attach(&state, load(&file)?)?;
            Ok((
                t(
                    "공개 CA를 확인했습니다. 적용 전까지 서버로 보내지 않습니다.",
                    "Public CA checked. Nothing is sent until you approve.",
                )
                .into(),
                Next::Stay,
            ))
        },
    );
    Ok(())
}

pub(in crate::control) fn fingerprint(pin: &[u8; 32]) -> String {
    pin.iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

pub(in crate::control) fn summary(state: &ca::State) -> Option<String> {
    let bundle = active(state)?;
    Some(
        bundle
            .identities()
            .iter()
            .map(|i| {
                format!(
                    "{}   ·   {} {} UTC",
                    i.name,
                    t("만료", "Expires"),
                    i.expires
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn fingerprint_lines(pins: &[[u8; 32]]) -> String {
    pins.iter()
        .map(|p| {
            let hex = fingerprint(p);
            format!("{}\n{}", &hex[..47], &hex[48..])
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub(super) fn handle(h: HWND, id: i32) -> Result<()> {
    let r = current(h).context(t("다시 검사하세요.", "Recheck the connection."))?;
    let state = state(h).context(t(
        "Pod 연결과 SSH 계정, 인증서 파일 상태를 확인하세요.",
        "Check the Pod, SSH account and CA files.",
    ))?;
    ensure!(
        PAGE.load(Ordering::Relaxed) == OUTBOUND_PAGE,
        "Check the selected Pod."
    );
    match id {
        CA_PICK => return pick(h, state),
        CA_CLEAR => {
            clear();
            feedback(
                h,
                t(
                    "첨부를 취소했습니다. 서버 설정은 그대로입니다.",
                    "Attachment cleared. Server settings unchanged.",
                ),
                false,
            );
            return Ok(());
        }
        CA_APPLY | CA_REMOVE | CA_ONLY => {}
        _ => anyhow::bail!("Unknown CA action"),
    }
    let target = setup::selected(h)?;
    let name = &r.pod.name;
    let address = Zeroizing::new(text(h, PROXY_URL));
    let mut manual = None;
    let mut upload = None;
    let (change, note) = if id == CA_REMOVE {
        ensure!(
            active(&state).is_none() && !state.pins.is_empty(),
            "Recheck the current CA."
        );
        let pins = fingerprint_lines(&state.pins);
        let note=t(&format!("‘{name}’에서 Hub가 추가한 CA만 제거하고 이 Pod를 다시 시작할까요?\n\nSHA-256\n{pins}\n\n프록시 주소는 유지합니다. 이 CA가 필요한 서비스는 연결이 끊길 수 있습니다."),
            &format!("Remove the Hub-managed CA from {name} and restart this Pod?\n\nSHA-256\n{pins}\n\nThe proxy address stays in place. Services requiring this CA may lose access.")).to_owned();
        (Change::RemoveCa(state.review), note)
    } else {
        let bundle = active(&state).context(t(
            "먼저 CA 인증서를 첨부하세요.",
            "Attach a CA certificate first.",
        ))?;
        if id != CA_ONLY
            && target.owner != "root"
            && r.outbound.proxy.as_ref().is_some_and(Plan::can_set)
            && !address.trim().is_empty()
        {
            manual = Some(proxy_address(&address)?);
        }
        let pins = fingerprint_lines(&bundle.pins());
        let route = manual
            .as_deref()
            .unwrap_or_else(|| t("현재 경로 유지", "Keep the current route"));
        let replace = if state.pins.is_empty() {
            ""
        } else {
            t(
                "이전에 Hub에서 추가한 CA를 교체합니다.\n",
                "This replaces the CA previously added by Hub.\n",
            )
        };
        let note=t(&format!("‘{name}’에 이 CA를 적용할까요?\n\nHTTPS    {route}\nSHA-256\n{pins}\n\n{replace}조직이 제공한 지문과 일치하는지 확인하세요. 검사 성공 후 이 Pod만 다시 시작합니다. 이 Pod의 다른 HTTPS 서비스도 이 CA를 신뢰할 수 있습니다."),
            &format!("Apply this CA to {name}?\n\nHTTPS    {route}\nSHA-256\n{pins}\n\n{replace}Compare the fingerprints with your organization's records. If the test passes, only this Pod restarts. All HTTPS services on this Pod may trust this CA.")).to_owned();
        let change = Change::ApplyCa(state.approval(manual.as_deref(), &bundle));
        upload = Some(bundle);
        (change, note)
    };
    if !confirm(h, &note) {
        return Ok(());
    }
    let title = if upload.is_some() {
        t(
            "첨부한 CA로 HTTPS를 검사합니다. 성공하면 이 Pod만 다시 시작합니다.",
            "Testing HTTPS with the selected CA. On success, only this Pod restarts.",
        )
    } else {
        t(
            "Hub에서 추가한 CA를 제거하고 이 Pod만 다시 시작합니다.",
            "Removing the Hub-managed CA and restarting this Pod.",
        )
    };
    task(h, title, move || {
        let report = network::run_with_input(
            &target.host,
            &target.owner,
            &r.pod,
            change,
            Some(r.source),
            network::Upload {
                proxy: manual.as_deref(),
                ca: upload.as_deref(),
            },
        )?;
        Ok((String::new(), Next::Network(Box::new(Ok(report)))))
    });
    Ok(())
}

#[cfg(test)]
pub(in crate::control) fn example_ca() -> rcgen::Certificate {
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, KeyPair, KeyUsagePurpose};
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params
        .distinguished_name
        .push(DnType::CommonName, "Example Office CA");
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.not_after = rcgen::date_time_ymd(2045, 12, 31);
    params.self_signed(&KeyPair::generate().unwrap()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};
    #[test]
    fn pem_der_and_wire_are_the_same_certificate() {
        let a = example_ca();
        let der = Bundle::parse(a.der()).unwrap();
        let pem = Bundle::parse(format!("\u{feff}{}\n", a.pem().replace('\n', "\r\n")).as_bytes())
            .unwrap();
        assert_eq!(pem.pem(), der.pem());
        assert_eq!(pem.pins(), der.pins());
        assert_eq!(pem.identities()[0].expires, "2045-12-31");
        assert_eq!(pem.identities()[0].name, "Example Office CA");
        assert_eq!(fingerprint(&pem.pins()[0]).len(), 95);
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("임시 인증서.cer");
        std::fs::write(&path, a.der()).unwrap();
        let frozen = load(&path).unwrap();
        std::fs::write(&path, example_ca().pem()).unwrap();
        assert_eq!(frozen.pins(), pem.pins());
        assert_ne!(load(&path).unwrap().pins(), pem.pins());
        assert!(!format!("{frozen:?}").contains("BEGIN"));
        let header = network::Upload {
            proxy: Some("http://proxy.example:3128"),
            ca: Some(&frozen),
        }
        .header()
        .unwrap()
        .unwrap();
        let lines: Vec<_> = header.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0], "http://proxy.example:3128");
        assert_eq!(
            Bundle::from_wire(lines[1].as_bytes()).unwrap().pem(),
            pem.pem()
        );
        let state = ca::State {
            review: [7; 32],
            pins: vec![],
        };
        assert_ne!(
            state.approval(None, &pem),
            state.approval(Some(lines[0]), &pem)
        );
        assert_ne!(
            state.approval(None, &pem),
            state.approval(None, &load(&path).unwrap())
        );
        let header = network::Upload {
            proxy: None,
            ca: Some(&frozen),
        }
        .header()
        .unwrap()
        .unwrap();
        assert!(header.starts_with('\n'));
    }

    #[test]
    fn ca_file_rejects_mixed_private_leaf_malformed_duplicate_and_outdated_input() {
        let ca = example_ca();
        let leaf = rcgen::generate_simple_self_signed(vec!["example.test".into()]).unwrap();
        assert_eq!(Bundle::parse(leaf.cert.der()).unwrap_err(), Invalid::NotCa);
        assert_eq!(
            Bundle::parse((ca.pem() + &leaf.cert.pem()).as_bytes()).unwrap_err(),
            Invalid::NotCa
        );
        assert_eq!(
            Bundle::parse((ca.pem() + &ca.pem()).as_bytes()).unwrap_err(),
            Invalid::Duplicate
        );
        assert_eq!(
            Bundle::parse((ca.pem() + "-----BEGIN ENCRYPTED PRIVATE KEY-----\n").as_bytes())
                .unwrap_err(),
            Invalid::Private
        );
        let mut invalid = ca.der().to_vec();
        invalid.push(0);
        assert_eq!(Bundle::parse(&invalid).unwrap_err(), Invalid::Format);
        assert!(Bundle::parse((ca.pem() + "not a PEM block").as_bytes()).is_err());
        assert!(Bundle::parse((ca.pem() + &example_ca().pem()).as_bytes()).is_ok());
        let many = (0..5).map(|_| example_ca().pem()).collect::<String>();
        assert_eq!(Bundle::parse(many.as_bytes()).unwrap_err(), Invalid::Count);
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        params.not_after = rcgen::date_time_ymd(2005, 1, 1);
        let expired = params.self_signed(&key).unwrap();
        assert_eq!(Bundle::parse(expired.der()).unwrap_err(), Invalid::Expired);
        assert!(Bundle::stored(expired.pem().replace("\r\n", "\n").as_bytes()).is_ok());
        params.not_before = rcgen::date_time_ymd(2090, 1, 1);
        params.not_after = rcgen::date_time_ymd(2091, 1, 1);
        assert_eq!(
            Bundle::parse(params.self_signed(&key).unwrap().der()).unwrap_err(),
            Invalid::Future
        );
        params.not_before = rcgen::date_time_ymd(2019, 1, 1);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        assert_eq!(
            Bundle::parse(params.self_signed(&key).unwrap().der()).unwrap_err(),
            Invalid::NotCa
        );
    }
}
