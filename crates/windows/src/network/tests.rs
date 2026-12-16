use super::*;
use serde_json::json;
use std::{io::Write, net::TcpListener, sync::Arc};
use tokio_rustls::rustls::{
    ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer,
};

fn row(der: &[u8]) -> Pod {
    Pod {
        name: "lab".into(),
        fingerprint: Some(format!("{:x}", Sha256::digest(der))),
        inactive: None,
        ip: "192.168.70.61".parse().unwrap(),
        port: 18787,
        admin_port: Some(10100),
        active: true,
        forward: false,
    }
}

#[test]
fn check_and_changes_are_separate_and_bounded() {
    let mut pod = row(&[1]);
    let source = "192.168.70.153".parse().unwrap();
    let req = Request {
        pod: &pod,
        source,
        change: Change::Check,
    };
    assert!(req.args("owner").unwrap().ends_with("192.168.70.153 check"));
    for change in [
        Change::AllowGateway,
        Change::AllowAdmin,
        Change::AllowBoth,
        Change::Revoke,
    ] {
        let req = Request {
            pod: &pod,
            source,
            change,
        };
        assert!(req.args("owner").is_err());
        assert!(req.args("root").unwrap().ends_with(change.word()));
        let wrong = Request {
            source: pod.ip,
            ..req
        };
        assert!(wrong.args("root").is_err());
    }
    pod.admin_port = None;
    assert!(
        Request {
            pod: &pod,
            source,
            change: Change::AllowAdmin
        }
        .args("root")
        .is_err()
    );
    pod.name = "bad pod".to_owned();
    assert!(
        Request {
            pod: &pod,
            source,
            change: Change::Check
        }
        .args("root")
        .is_err()
    );
}

#[test]
fn a_reply_cannot_switch_the_pod_client_or_certificate() {
    let pod = row(&[1, 2, 3]);
    let req = Request {
        pod: &pod,
        source: "192.168.70.153".parse().unwrap(),
        change: Change::Check,
    };
    let e = json!({"healthy":true,"managed":false,"blocked":true});
    let v = json!({"version":1,"pod":"lab","bind":pod.ip,"port":pod.port,"admin_port":pod.admin_port,
        "client":req.source,"source_match":true,"certificate_der":"010203","changed":0,"owned":0,
        "fw":"ready","gateway":e,"admin":e});
    let parse = |j: &Value| decode(&req, "root", j.to_string().as_bytes());
    let (_, mut result) = parse(&v).unwrap();
    result.gateway.state = State::Timeout;
    result.admin.as_mut().unwrap().state = State::Timeout;
    assert_eq!(result.selection(true, false), Some(Change::AllowGateway));
    assert_eq!(result.selection(false, true), Some(Change::AllowAdmin));
    assert_eq!(result.selection(true, true), Some(Change::AllowBoth));
    assert_eq!(result.selection(false, false), None);
    for state in [
        State::Tls,
        State::Refused,
        State::Unreachable,
        State::Online,
        State::Maintenance,
        State::Http(503),
        State::Unexpected,
    ] {
        result.gateway.state = state;
        assert!(result.selection(true, false).is_none());
    }
    result.gateway.state = State::Timeout;
    result.gateway.healthy = false;
    assert!(!result.can_offer(false));
    result.gateway.healthy = true;
    result.gateway.managed = true;
    assert!(!result.can_offer(false));
    for (field, value) in [
        ("pod", json!("other")),
        ("bind", json!("127.0.0.1")),
        ("port", json!(10101)),
        ("admin_port", Value::Null),
        ("client", json!("192.168.70.154")),
        ("source_match", json!(false)),
        ("certificate_der", json!("010204")),
        ("certificate_der", json!("0102FF;0")),
        ("changed", json!(1)),
        ("version", json!(0)),
        ("admin", Value::Null),
        ("fw", json!("unknown")),
    ] {
        let mut changed = v.clone();
        changed[field] = value;
        assert!(parse(&changed).is_err(), "{field}");
    }
    assert!(decode(&req, "owner", v.to_string().as_bytes()).is_err());
}

fn fixture(admin: bool, status: u16, header: &str, body: &str, wrong_pin: bool) -> State {
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
    let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let der = cert.cert.der().clone();
    // Match the ring-only provider used by the shipped LAN gateway (test fixture).
    #[allow(deprecated)]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![der.clone()], key.into())
        .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let ip = Ipv4Addr::LOCALHOST;
    let client = http_client(&der, ip).unwrap();
    let reply = format!(
        "HTTP/1.1 {status} Test\r\nConnection: close\r\n{header}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let worker = std::thread::spawn(move || {
        let (socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let conn = ServerConnection::new(Arc::new(config)).unwrap();
        let mut stream = StreamOwned::new(conn, socket);
        let mut bytes = [0u8; 8192];
        let mut n = 0;
        while n < bytes.len() && !bytes[..n].ends_with(b"\r\n\r\n") {
            let used = stream.read(&mut bytes[n..]).unwrap();
            assert_ne!(used, 0);
            n += used;
        }
        let request = std::str::from_utf8(&bytes[..n])
            .unwrap()
            .to_ascii_lowercase();
        assert!(request.starts_with(if admin {
            "get / http/"
        } else {
            "get /healthz http/"
        }));
        assert!(
            !["authorization:", "cookie:", "x-caveman", "x-api-key"]
                .iter()
                .any(|s| request.contains(s))
        );
        stream.write_all(reply.as_bytes()).unwrap();
        stream.flush().unwrap();
    });
    let state = probe(
        &client,
        if wrong_pin {
            b"not this cert"
        } else {
            der.as_ref()
        },
        ip,
        port,
        admin,
    );
    worker.join().unwrap();
    state
}

#[test]
fn real_https_requires_the_pinned_service_and_admin_challenge() {
    let healthy = r#"{"ok":true,"service":"caveman-lan-gateway","maintenance":false}"#;
    assert_eq!(fixture(false, 200, "", healthy, false), State::Online);
    assert_eq!(fixture(false, 200, "", healthy, true), State::Tls);
    assert_eq!(
        fixture(false, 200, "", &healthy.replace("false", "true"), false),
        State::Maintenance
    );
    assert_eq!(fixture(false, 200, "", "{}", false), State::Unexpected);
    assert_eq!(fixture(false, 503, "", "", false), State::Http(503));
    assert_eq!(
        fixture(
            true,
            401,
            "WWW-Authenticate: Basic realm=\"OpenCodex\"\r\n",
            "",
            false
        ),
        State::Online
    );
    assert_eq!(fixture(true, 401, "", "", false), State::Unexpected);
    assert_eq!(fixture(true, 200, "", "", false), State::Unexpected);
    assert_eq!(
        fixture(true, 302, "Location: https://127.0.0.1:9/\r\n", "", false),
        State::Http(302)
    );
}

#[test]
fn outbound_requires_confirmed_root_and_an_exact_review() {
    let doc = json!({"state":"dns","http":null,"policy":"ready","ip":"10.88.0.21","dns":["192.168.1.1"],
      "https":["1.1.1.1"],"stale":false,"can_apply":true,"owned":0,"review":"c".repeat(64)});
    let proposal = Outbound::parse(&doc, true).unwrap();
    assert_eq!(proposal.domains(), "chatgpt.com");
    assert!(!proposal.can_enable_auto());
    let mut auto = doc.clone();
    auto["auto"] = json!("off");
    assert!(Outbound::parse(&auto, true).unwrap().can_enable_auto());
    auto["auto"] = json!("on");
    assert!(Outbound::parse(&auto, true).is_err());
    auto["owned"] = json!(3);
    auto["can_apply"] = json!(false);
    let current = Outbound::parse(&auto, true).unwrap();
    assert!(current.can_disable_auto() && !current.can_enable_auto() && !current.can_allow_fixed());
    for state in ["paused", "review"] {
        auto["auto"] = json!(state);
        let row = Outbound::parse(&auto, true).unwrap();
        assert!(row.can_disable_auto() && row.can_enable_auto() && !row.can_allow_fixed());
    }
    auto["auto"] = json!("conflict");
    let conflict = Outbound::parse(&auto, true).unwrap();
    assert!(
        !conflict.can_enable_auto() && !conflict.can_disable_auto() && !conflict.can_allow_fixed()
    );
    let mut pool = doc.clone();
    pool["oauth"] = json!(true);
    assert_eq!(
        Outbound::parse(&pool, true).unwrap().domains(),
        "chatgpt.com, auth.openai.com"
    );
    assert!(proposal.can_apply && !proposal.reachable());
    assert!(Outbound::parse(&doc, false).is_err());
    for (field, value) in [
        ("https", json!(["10.88.0.1"])),
        ("ip", Value::Null),
        ("review", json!("bad")),
        ("oauth", json!("yes")),
        ("auto", json!("unexpected")),
        ("dns", json!(["127.0.0.1"])),
        ("https", json!([])),
        ("owned", json!(99999)),
        ("policy", json!("inactive")),
    ] {
        let mut changed = doc.clone();
        changed[field] = value;
        assert!(Outbound::parse(&changed, true).is_err(), "{field}")
    }
    let pod = row(&[2, 3, 4]);
    let mut r = Request {
        pod: &pod,
        source: "192.168.70.153".parse().unwrap(),
        change: Change::AllowOutbound(proposal.review),
    };
    assert!(r.args("user").is_err());
    assert!(
        r.args("root")
            .unwrap()
            .ends_with(&format!(" allow-outbound {}", "c".repeat(64)))
    );
    r.change = Change::RevokeOutbound(proposal.review);
    assert!(r.args("user").is_err());
    for (action, word) in [
        (
            Change::EnableOutboundAuto(proposal.review),
            "enable-outbound-auto",
        ),
        (
            Change::DisableOutboundAuto(proposal.review),
            "disable-outbound-auto",
        ),
    ] {
        r.change = action;
        assert!(r.args("user").is_err());
        assert!(
            r.args("root")
                .unwrap()
                .ends_with(&format!(" {word} {}", "c".repeat(64)))
        );
    }
    r.change = Change::BeginProbe([7; 32]);
    assert!(r.args("user").unwrap().contains("begin-probe"));
}

#[test]
fn personal_proxy_report_is_separate_from_firewall_and_certificate() {
    let pod = row(&[1, 2, 3]);
    let mut req = Request {
        pod: &pod,
        source: "192.168.70.153".parse().unwrap(),
        change: Change::Check,
    };
    let ep = json!({"healthy":true,"managed":false,"blocked":false});
    let plan = caveman_pod_proxy::config::inspect("pod", "", "http://office:3128");
    let mut row = json!({"version":1,"pod":"lab","bind":pod.ip,"port":pod.port,"admin_port":pod.admin_port,
        "client":req.source,"source_match":true,"certificate_der":"010203","changed":0,"owned":0,
        "fw":"owner","gateway":ep,"admin":ep,"proxy":plan,
        "outbound":{"policy":"owner","state":"https","error":"reset","auto":"off","oauth":true,
        "ip":null,"dns":[],"https":[],"http":null,"owned":0,"stale":false,"can_apply":false,"review":"f".repeat(64)}});
    let parse = |j: &Value, owner: &str| decode(&req, owner, j.to_string().as_bytes());
    let (_, report) = parse(&row, "owner").unwrap();
    assert_eq!(report.outbound.failure, "reset");
    assert!(report.outbound.proxy.unwrap().can_set());
    assert!(!report.outbound.can_apply);
    assert!(parse(&row, "root").is_err());
    for (field, value) in [
        ("client", json!("192.168.70.50")),
        ("source_match", json!(false)),
        ("fw", json!("ready")),
    ] {
        let mut tampered = row.clone();
        tampered[field] = value;
        assert!(parse(&tampered, "owner").is_err());
    }
    row["proxy"]["address"] = json!("http://name@host");
    assert_eq!(
        parse(&row, "owner").unwrap_err().to_string(),
        protocol_error()
    );
    row["proxy"] = Value::Null;
    row["outbound"]["error"] = json!("unexpected data");
    assert_eq!(
        parse(&row, "owner").unwrap_err().to_string(),
        protocol_error()
    );
    row["outbound"]["error"] = Value::Null;
    assert!(parse(&row, "owner").unwrap().1.outbound.proxy.is_none());
    for change in [
        Change::UseProxy(plan.review),
        Change::SetProxy(plan.review),
        Change::UndoProxy(plan.review),
    ] {
        req.change = change;
        let args = req.args("owner").unwrap();
        assert!(args.contains(change.word()) && !args.contains("office"));
        assert!(req.args("root").is_err());
        assert!(
            Request {
                source: pod.ip,
                ..req
            }
            .args("owner")
            .is_err()
        );
    }
}

#[test]
fn proxy_errors_never_display_external_output() {
    let sensitive = "hidden-fixture-string";
    for kind in [
        "test cert",
        "test reset",
        "test auth",
        "test settings",
        "plan changed",
        "recovery required",
        "restored",
    ] {
        let note = failure(format!("proxy {kind} {sensitive}").as_bytes());
        assert!(!note.contains(sensitive));
        assert_ne!(note, invalid());
        assert_ne!(note, failure(b"unknown"));
    }
}

#[test]
fn ca_receipts_are_scoped_and_never_echo_a_file_or_raw_failure() {
    let pod = row(&[1, 2, 3]);
    let mut req = Request {
        pod: &pod,
        source: "192.168.70.153".parse().unwrap(),
        change: Change::Check,
    };
    let ep = json!({"healthy":true,"managed":false,"blocked":false});
    let state = caveman_pod_proxy::ca::State {
        review: [4; 32],
        pins: vec![[3; 32]],
    };
    let mut row = json!({"version":1,"pod":"lab","bind":pod.ip,"port":pod.port,"admin_port":pod.admin_port,
       "client":req.source,"source_match":true,"certificate_der":"010203","changed":0,"owned":0,
       "fw":"owner","gateway":ep,"admin":ep,"ca":state});
    for owner in ["owner", "root"] {
        req.change = Change::ApplyCa([9; 32]);
        assert!(req.args(owner).unwrap().contains(" apply-ca "));
        assert_eq!(
            decode(&req, owner, row.to_string().as_bytes())
                .unwrap()
                .1
                .outbound
                .ca
                .as_ref()
                .unwrap(),
            &state
        );
        req.change = Change::RemoveCa(state.review);
        assert!(decode(&req, owner, row.to_string().as_bytes()).is_err());
    }
    req.change = Change::Check;
    row["ca"]["pins"] = json!(vec![[3u8; 32], [3u8; 32]]);
    assert!(decode(&req, "owner", row.to_string().as_bytes()).is_err());
    row["ca"] = json!(state);
    row["source_match"] = json!(false);
    assert!(decode(&req, "owner", row.to_string().as_bytes()).is_err());
    for cause in [
        "CA test cert",
        "CA restored",
        "CA test hostname",
        "CA test expired",
        "CA test future",
        "CA settings changed",
    ] {
        let msg = failure(format!("{cause} hidden-test-path").as_bytes());
        assert!(!msg.contains("hidden-test-path"));
        assert_ne!(msg, failure(b"unclassified"));
    }
}
