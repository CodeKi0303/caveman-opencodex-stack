//! All sockets are ephemeral loopback listeners. No production secrets or upstreams.
use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::Request,
    response::Response,
};
use caveman_transport::{Bridge, BridgeConfig, Gateway, GatewayConfig};
use futures_util::{StreamExt, stream};
use http::{HeaderMap, StatusCode};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    convert::Infallible,
    fs,
    future::pending,
    net::SocketAddr,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    time::{sleep, timeout},
};

const KEY: &str = "fixture-01-012345678901234567890123456789";
const LOCAL: &str = "fixture-local-012345678901234567890123456789";
const ADMIN: &str = "fixture-admin-012345678901234567890123456789";
const CATALOG: &str = r#"{"models":[{"slug":"test","display_name":"Test","visibility":"list"}]}"#;

#[derive(Clone)]
struct Seen {
    path: String,
    headers: HeaderMap,
    body: Bytes,
}
#[derive(Clone, Default)]
struct Backend {
    seen: Arc<Mutex<Vec<Seen>>>,
    fail_catalog: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}
struct Dropped(Arc<AtomicBool>);
impl Drop for Dropped {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Backend {
    async fn listen(&self) -> SocketAddr {
        let listener = listen().await;
        let addr = listener.local_addr().unwrap();
        let state = self.clone();
        let router = Router::new().fallback(move |req: Request| {
            let state = state.clone();
            async move {
                let (parts, body) = req.into_parts();
                let Ok(body) = to_bytes(body, 2048).await else {
                    return Response::new(Body::empty());
                };
                let path = parts.uri.to_string();
                state.seen.lock().unwrap().push(Seen {
                    path: path.clone(),
                    headers: parts.headers,
                    body: body.clone(),
                });
                if path == "/v1/models?client_version=5.6.7" {
                    return Response::new(Body::from(
                        if state.fail_catalog.load(Ordering::SeqCst) {
                            r#"{"models":[]}"#
                        } else {
                            CATALOG
                        },
                    ));
                }
                if body == "stream" {
                    let dropped = Dropped(state.cancelled);
                    let chunks = stream::once(async {
                        Ok::<_, Infallible>(Bytes::from_static(b"data: start\n\n"))
                    })
                    .chain(stream::pending())
                    .inspect(move |_| {
                        let _ = &dropped;
                    });
                    return http::Response::builder()
                        .header("content-type", "text/event-stream")
                        .body(Body::from_stream(chunks))
                        .unwrap();
                }
                if body == "redirect" {
                    return http::Response::builder()
                        .status(307)
                        .header("location", "https://invalid.invalid/")
                        .body(Body::empty())
                        .unwrap();
                }
                http::Response::builder()
                    .status(if body == "fail" { 503 } else { 200 })
                    .header("set-cookie", "secret=never")
                    .header("x-caveman-gateway-key", KEY)
                    .header("x-oai-attestation", "should-be-removed")
                    .header("access-control-allow-origin", "*")
                    .header("x-request-id", "keep")
                    .body(Body::from(body))
                    .unwrap()
            }
        });
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        addr
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    fn last(&self) -> Seen {
        self.seen().last().unwrap().clone()
    }
}

async fn listen() -> TcpListener {
    TcpListener::bind("127.0.0.1:0").await.unwrap()
}
fn devices(path: &Path, revoked: bool) {
    let digest = format!("{:x}", Sha256::digest(KEY.as_bytes()));
    fs::write(
        path,
        json!({"devices":[{"id":"fixture","sha256":digest,"revoked":revoked}]}).to_string(),
    )
    .unwrap();
}

struct Fixture {
    _dir: tempfile::TempDir,
    backend: Backend,
    client: Client,
    bridge: Bridge,
    cfg: BridgeConfig,
    local: String,
    remote: String,
    admin: String,
    server: GatewayConfig,
}

impl Fixture {
    async fn new(configure: impl FnOnce(&mut GatewayConfig)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let backend = Backend::default();
        let addr = backend.listen().await;
        let public = listen().await;
        let admin = listen().await;
        let remote = format!("https://{}", public.local_addr().unwrap());
        let admin_url = format!("https://{}", admin.local_addr().unwrap());
        let signed = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).unwrap();
        let ca = signed.cert.pem().into_bytes();
        fs::write(path.join("server.crt"), &ca).unwrap();
        fs::write(path.join("server.key"), signed.signing_key.serialize_pem()).unwrap();
        fs::write(path.join("admin-key"), ADMIN).unwrap();
        devices(&path.join("devices.json"), false);
        let mut server = GatewayConfig {
            bind: public.local_addr().unwrap(),
            admin_bind: Some(admin.local_addr().unwrap()),
            certificate: path.join("server.crt"),
            private_key: path.join("server.key"),
            devices: path.join("devices.json"),
            admin_key: path.join("admin-key"),
            maintenance: path.join("maintenance"),
            catalog: path.join("catalog/models.json"),
            usage_file: path.join("usage.json"),
            client_version: "5.6.7".to_owned(),
            allowed_cidrs: vec![],
            max_request_bytes: 1024,
            server_auth: true,
            bypass_on_connect_failure: false,
            opencodex: format!("http://{addr}"),
            caveman: format!("http://{addr}"),
            mcp: format!("http://{addr}/mcp"),
            admin: format!("http://{addr}"),
        };
        configure(&mut server);
        let gateway = Gateway::new(server.clone()).unwrap();
        tokio::spawn(async move {
            tokio::try_join!(
                gateway.serve(public, false, pending()),
                gateway.serve(admin, true, pending())
            )
            .unwrap();
        });
        let client = Client::builder()
            .no_proxy()
            .add_root_certificate(reqwest::Certificate::from_pem(&ca).unwrap())
            .timeout(Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let mut cfg = BridgeConfig::new(&remote, KEY).unwrap();
        cfg.ca_pem = Some(ca);
        cfg.local_token = Some(LOCAL.to_owned());
        cfg.max_request_bytes = 1024;
        let bridge = Bridge::new(cfg.clone()).unwrap();
        let local = listen().await;
        let addr = local.local_addr().unwrap();
        let handle = bridge.clone();
        tokio::spawn(async move {
            handle.serve(local, pending()).await.unwrap();
        });
        Self {
            _dir: dir,
            backend,
            client,
            bridge,
            cfg,
            local: format!("http://{addr}"),
            remote,
            admin: admin_url,
            server,
        }
    }
    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        self.client.post(format!("{}{path}", self.local))
    }
    async fn health(&self) -> Value {
        let bytes = self
            .client
            .get(format!("{}/healthz", self.remote))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }
}

#[tokio::test]
async fn tls_auth_revocation_and_policy() {
    let f = Fixture::new(|_| {}).await;
    assert!(BridgeConfig::new("http://127.0.0.1:8080", KEY).is_err());
    assert!(BridgeConfig::new("https://user:pass@host", KEY).is_err());
    let untrusted = Bridge::new(BridgeConfig::new(&f.remote, KEY).unwrap()).unwrap();
    assert_eq!(untrusted.probe().await, Err("gateway unreachable"));
    f.bridge.probe().await.unwrap();
    assert_eq!(
        f.client
            .get(format!("{}/v1/models", f.remote))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(f.post("/v1/admin").send().await.unwrap().status(), 404);
    assert_eq!(
        f.post("/v1/responses")
            .header("host", "other.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.post("/v1/responses")
            .header("origin", "https://other.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.post("/v1/responses")
            .header("sec-fetch-site", "cross-site")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.post("/v1/responses")
            .header("content-encoding", "gzip")
            .send()
            .await
            .unwrap()
            .status(),
        415
    );
    devices(&f.server.devices, true);
    assert_eq!(f.bridge.probe().await, Err("gateway rejected device"));
    assert_eq!(f.post("/v1/responses").send().await.unwrap().status(), 401);
    assert!(f.backend.seen().is_empty());
}

#[tokio::test]
async fn routing_and_credential_boundaries() {
    let mut f = Fixture::new(|_| {}).await;
    let body = br#"{"input":"hello","client_metadata":{"session":"opaque"}}"#;
    let response = f
        .post("/v1/responses")
        .header("authorization", "Bearer caller")
        .header("x-api-key", "caller")
        .header("x-caveman-gateway-key", "caller-key")
        .header("x-caveman-compression", "off")
        .header("cookie", "auth=caller")
        .header("x-oai-attestation", "caller")
        .header("x-openai-agent-assertion", "caller")
        .header("chatgpt-account-id", "caller")
        .header("x-forwarded-for", "invalid")
        .header("x-codex-turn-metadata", "keep")
        .header("connection", "x-dynamic")
        .header("x-dynamic", "caller")
        .body(body.as_slice())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["x-request-id"], "keep");
    for key in [
        "set-cookie",
        "x-oai-attestation",
        "x-caveman-gateway-key",
        "access-control-allow-origin",
    ] {
        assert!(!response.headers().contains_key(key));
    }
    assert_eq!(response.bytes().await.unwrap(), body.as_slice());
    let seen = f.backend.last();
    assert_eq!(seen.path, "/compat/opencodex/v1/responses");
    assert_eq!(seen.body, body.as_slice());
    assert_eq!(seen.headers["x-codex-turn-metadata"], "keep");
    for key in [
        "authorization",
        "x-api-key",
        "x-caveman-gateway-key",
        "x-caveman-compression",
        "cookie",
        "x-oai-attestation",
        "x-openai-agent-assertion",
        "chatgpt-account-id",
        "x-forwarded-for",
        "x-dynamic",
    ] {
        assert!(!seen.headers.contains_key(key), "{key}");
    }
    f.cfg.compression = false;
    f.bridge.update(f.cfg.clone()).unwrap();
    assert_eq!(
        f.post("/v1/responses")
            .body("direct")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(f.backend.last().path, "/v1/responses");
    for path in [
        "/v1/images/generations",
        "/v1/images/edits",
        "/v1/alpha/search",
        "/v1/responses/compact",
    ] {
        assert_eq!(
            f.post(path).body("bad mime").send().await.unwrap().status(),
            415
        );
        assert_eq!(
            f.post(path)
                .header("content-type", "application/json; charset=UTF-8")
                .body("{}")
                .send()
                .await
                .unwrap()
                .status(),
            200
        );
        assert_eq!(f.backend.last().path, path);
    }
    assert_eq!(
        f.post("/v1/responses")
            .body("redirect")
            .send()
            .await
            .unwrap()
            .status(),
        502
    );
}

#[tokio::test]
async fn local_mcp_and_anthropic_require_a_distinct_secret() {
    let f = Fixture::new(|_| {}).await;
    for path in [
        "/v1/messages",
        "/v1/messages?beta=true",
        "/v1/messages/count_tokens",
        "/v1/messages/count_tokens?beta=true",
        "/mcp",
    ] {
        assert_eq!(
            f.post(path).bearer_auth(KEY).send().await.unwrap().status(),
            401
        );
        let req = f
            .post(path)
            .header("anthropic-version", "2023-06-01")
            .body("{}");
        let req = if path == "/mcp" {
            req.bearer_auth(LOCAL)
        } else {
            req.header("x-api-key", LOCAL)
        };
        assert_eq!(req.send().await.unwrap().status(), 200);
        let seen = f.backend.last();
        assert_eq!(seen.path, path);
        assert_eq!(seen.headers["anthropic-version"], "2023-06-01");
        for key in [
            "authorization",
            "x-api-key",
            "x-caveman-local-token",
            "x-caveman-gateway-key",
        ] {
            assert!(!seen.headers.contains_key(key));
        }
    }
    let models = format!("{}/v1/models?beta=true", f.local);
    assert_eq!(
        f.client
            .get(&models)
            .header("x-caveman-local-token", LOCAL)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(f.backend.last().path, "/v1/models?beta=true");
}

#[tokio::test]
async fn catalog_is_fresh_atomic_and_conditional() {
    let f = Fixture::new(|_| {}).await;
    let path = format!("{}/v1/catalog", f.local);
    let first = f.client.get(&path).send().await.unwrap();
    assert_eq!(first.status(), 200);
    let tag = first.headers()["etag"].clone();
    assert_eq!(first.text().await.unwrap(), CATALOG);
    assert_eq!(f.client.head(&path).send().await.unwrap().status(), 200);
    assert_eq!(
        f.client
            .get(&path)
            .header("if-none-match", tag.clone())
            .send()
            .await
            .unwrap()
            .status(),
        304
    );
    f.backend.fail_catalog.store(true, Ordering::SeqCst);
    assert_eq!(
        f.client
            .get(&path)
            .header("if-none-match", tag)
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    assert_eq!(fs::read_to_string(&f.server.catalog).unwrap(), CATALOG);
}

#[tokio::test]
async fn sse_backpressure_disconnect_and_drain() {
    let f = Fixture::new(|_| {}).await;
    let mut res = f.post("/v1/responses").body("stream").send().await.unwrap();
    assert_eq!(res.chunk().await.unwrap().unwrap(), "data: start\n\n");
    assert_eq!(f.bridge.active_requests(), 1);
    fs::write(&f.server.maintenance, "drain").unwrap();
    let health = f.health().await;
    assert_eq!(health["maintenance"], true);
    assert_eq!(health["active_requests"], 1);
    assert_eq!(
        f.client
            .post(format!("{}/v1/responses", f.remote))
            .header("x-caveman-gateway-key", KEY)
            .body("blocked")
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    drop(res);
    timeout(Duration::from_secs(3), async {
        while !f.backend.cancelled.load(Ordering::SeqCst) {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("downstream cancellation reached upstream");
    assert_eq!(f.bridge.active_requests(), 0);
    assert_eq!(f.health().await["active_requests"], 0);
    fs::remove_file(&f.server.maintenance).unwrap();
    assert_eq!(
        f.post("/v1/responses")
            .body("back")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn limits_apply_to_chunked_and_known_length_bodies() {
    let f = Fixture::new(|_| {}).await;
    assert_eq!(
        f.post("/v1/responses")
            .body(vec![0; 1025])
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    let chunks = stream::iter([Ok::<_, Infallible>(vec![0; 1024]), Ok(vec![1; 8])]);
    assert_eq!(
        f.post("/v1/responses")
            .body(reqwest::Body::wrap_stream(chunks))
            .send()
            .await
            .unwrap()
            .status(),
        413
    );
    assert_eq!(
        f.post("/v1/responses")
            .body(vec![0; 1024])
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn bypass_only_before_submission_and_forward_mode_preserves_credentials() {
    let dead = listen().await.local_addr().unwrap();
    let mut f = Fixture::new(|c| {
        c.caveman = format!("http://{dead}");
        c.bypass_on_connect_failure = true;
        c.server_auth = false;
    })
    .await;
    f.cfg.server_auth = false;
    f.bridge.update(f.cfg.clone()).unwrap();
    assert_eq!(
        f.post("/v1/responses")
            .bearer_auth("client")
            .body("direct")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(f.backend.last().headers["authorization"], "Bearer client");
    assert_eq!(f.backend.last().path, "/v1/responses");
    let available = Fixture::new(|c| c.bypass_on_connect_failure = true).await;
    assert_eq!(
        available
            .post("/v1/responses")
            .body("fail")
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    assert_eq!(available.backend.seen().len(), 1);
    assert_eq!(
        available.backend.last().path,
        "/compat/opencodex/v1/responses"
    );
}

#[tokio::test]
async fn admin_is_separate_and_authenticated() {
    let f = Fixture::new(|_| {}).await;
    let url = format!("{}/api/status", f.admin);
    assert_eq!(f.client.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(KEY)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        f.client
            .get(&url)
            .basic_auth("admin", Some(ADMIN))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        f.backend.last().headers["authorization"],
        format!("Bearer {ADMIN}")
    );
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(ADMIN)
            .header("origin", "https://other.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.client
            .get(format!("{}/api/status", f.remote))
            .header("x-caveman-gateway-key", KEY)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn maintenance_holds_new_work_without_replaying_uploads() {
    let f = Fixture::new(|_| {}).await;
    fs::write(&f.server.maintenance, "maintenance").unwrap();
    let pending = f.post("/v1/responses").body("once").send();
    tokio::pin!(pending);
    assert!(
        timeout(Duration::from_millis(150), &mut pending)
            .await
            .is_err()
    );
    assert!(f.backend.seen().is_empty());
    fs::remove_file(&f.server.maintenance).unwrap();
    assert_eq!(pending.await.unwrap().status(), 200);
    assert_eq!(f.backend.seen().len(), 1);
}

#[tokio::test]
async fn usage_summary_has_no_paths_credentials_or_prompt_data() {
    let f = Fixture::new(|_| {}).await;
    assert_eq!(
        f.post("/v1/responses")
            .body("never store this request")
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        f.post("/v1/responses")
            .body("fail")
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    let url = format!("{}/v1/usage", f.remote);
    assert_eq!(f.client.get(&url).send().await.unwrap().status(), 401);
    let raw = f
        .client
        .get(&url)
        .header("x-caveman-gateway-key", KEY)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for private in [KEY, LOCAL, "/v1/", "never store", "127.0.0.1", "fixture"] {
        assert!(!raw.contains(private));
    }
    let json: Value = serde_json::from_str(&raw).unwrap();
    let day = json["days"].as_object().unwrap().values().next().unwrap();
    assert_eq!(
        day,
        &json!({"requests":2,"compression_route":2,"errors":1,"error_codes":{"503":1}})
    );
}

#[tokio::test]
async fn forward_mode_does_not_send_local_credentials_on_generic_model_lookup() {
    let mut f = Fixture::new(|config| config.server_auth = false).await;
    f.cfg.server_auth = false;
    f.bridge.update(f.cfg).unwrap();
    let response = f
        .client
        .get(format!("{}/v1/models", f.local))
        .bearer_auth(LOCAL)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(!f.backend.last().headers.contains_key("authorization"));
}

#[tokio::test]
async fn network_policy_applies_to_health_and_admin_and_public_routes() {
    let f =
        Fixture::new(|config| config.allowed_cidrs = vec!["192.168.0.0/16".parse().unwrap()]).await;
    for url in [
        format!("{}/v1/usage", f.remote),
        format!("{}/healthz", f.remote),
        format!("{}/", f.admin),
    ] {
        assert_eq!(
            f.client
                .get(url)
                .header("x-caveman-gateway-key", KEY)
                .bearer_auth(ADMIN)
                .send()
                .await
                .unwrap()
                .status(),
            403
        );
    }
}

#[tokio::test]
async fn malformed_registry_fails_closed_and_ambiguous_revocation_wins() {
    let f = Fixture::new(|_| {}).await;
    fs::write(&f.server.devices, "malformed").unwrap();
    assert_eq!(f.bridge.probe().await, Err("gateway unavailable"));
    let digest = format!("{:x}", Sha256::digest(KEY.as_bytes()));
    fs::write(&f.server.devices,json!({"devices":[{"id":"original","sha256":digest},{"id":"duplicate","sha256":digest,"revoked":true}]}).to_string()).unwrap();
    assert_eq!(f.bridge.probe().await, Err("gateway rejected device"));
}

#[tokio::test]
async fn device_admin_credentials_are_distinct_revocable_and_never_forwarded() {
    const DEVICE_ADMIN: &str = "fixture-admin-device-012345678901234567890123456789";
    let f = Fixture::new(|_| {}).await;
    let url = format!("{}/api/status", f.admin);
    let write_device = |revoked, admin: &str| {
        let digest = |secret: &str| format!("{:x}", Sha256::digest(secret.as_bytes()));
        let entry = json!({"id":"fixture","sha256":digest(KEY),"admin_sha256":digest(admin),"revoked":revoked});
        fs::write(&f.server.devices, json!({"devices":[entry]}).to_string()).unwrap();
    };
    write_device(false, DEVICE_ADMIN);
    for request in [
        f.client.get(&url).bearer_auth(DEVICE_ADMIN),
        f.client.get(&url).basic_auth("admin", Some(DEVICE_ADMIN)),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 200);
        assert_eq!(
            f.backend.last().headers["authorization"],
            format!("Bearer {ADMIN}")
        );
    }
    f.bridge.probe().await.unwrap();
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(KEY)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        f.client
            .get(&url)
            .basic_auth("user", Some(DEVICE_ADMIN))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        f.client
            .get(format!("{}/v1/stack-info", f.remote))
            .header("x-caveman-gateway-key", DEVICE_ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    write_device(true, DEVICE_ADMIN);
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(DEVICE_ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(f.bridge.probe().await, Err("gateway rejected device"));
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(ADMIN)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    write_device(false, KEY);
    assert_eq!(
        f.client
            .get(&url)
            .bearer_auth(KEY)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(f.bridge.probe().await, Err("gateway rejected device"));
}

#[tokio::test]
async fn codex_zstd_frames_survive_both_auth_and_compression_settings() {
    // A real zstd frame generated using Node's zstdCompressSync on the JSON
    // payload {"model":"test","input":"fixture"}. Transport never decodes it.
    const FRAME: &[u8] = &[
        40, 181, 47, 253, 32, 34, 17, 1, 0, 123, 34, 109, 111, 100, 101, 108, 34, 58, 34, 116, 101,
        115, 116, 34, 44, 34, 105, 110, 112, 117, 116, 34, 58, 34, 102, 105, 120, 116, 117, 114,
        101, 34, 125,
    ];
    for server_auth in [true, false] {
        let mut f = Fixture::new(|cfg| cfg.server_auth = server_auth).await;
        f.cfg.server_auth = server_auth;
        for compression in [true, false] {
            f.cfg.compression = compression;
            f.bridge.update(f.cfg.clone()).unwrap();
            let res = f
                .post("/v1/responses")
                .header("content-type", "application/json")
                .header("content-encoding", "zstd")
                .bearer_auth("client-fixture")
                .body(FRAME)
                .send()
                .await
                .unwrap();
            assert_eq!(res.status(), 200);
            assert_eq!(res.bytes().await.unwrap(), FRAME);
            let seen = f.backend.last();
            assert_eq!(
                seen.path,
                if compression {
                    "/compat/opencodex/v1/responses"
                } else {
                    "/v1/responses"
                }
            );
            assert_eq!(seen.body, FRAME);
            assert_eq!(seen.headers["content-encoding"], "zstd");
            assert_eq!(seen.headers.contains_key("authorization"), !server_auth);
        }
        assert_eq!(
            f.post("/v1/messages")
                .header("x-api-key", LOCAL)
                .header("content-encoding", "zstd")
                .body(FRAME)
                .send()
                .await
                .unwrap()
                .status(),
            415
        );
        assert_eq!(f.backend.seen().len(), 2);
    }
}

async fn value_only(response: reqwest::Response) -> Value {
    assert!(response.status().is_success());
    serde_json::from_slice(&response.bytes().await.unwrap()).unwrap()
}

#[tokio::test]
async fn personal_web_pairing_is_scoped_versioned_and_revocable() {
    use base64::Engine;
    let f = Fixture::new(|_| {}).await;
    let cred =
        || base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>());
    let sibling = cred();
    let other = cred();
    let hash = |value: &str| format!("{:x}", Sha256::digest(value));
    let mut registry = json!({"devices":[
        {"id":"a","sha256":hash(KEY)},
        {"id":"b","sha256":hash(&sibling),"member":"a"},
        {"id":"other","sha256":hash(&other)},
    ]});
    let write = |db: &Value| fs::write(&f.server.devices, db.to_string()).unwrap();
    write(&registry);
    let web = |path: &str, key: &str, data: Option<Value>| {
        let url = format!("{}/opencodex/{path}", f.local);
        let req = if let Some(body) = data {
            f.client
                .post(url)
                .header("origin", &f.local)
                .header("content-type", "application/json")
                .body(body.to_string())
        } else {
            f.client.get(url)
        };
        req.header("x-caveman-portal", "1")
            .header("x-caveman-session", key)
    };
    let device = |path: &str, key: &str, data: Option<Value>| {
        let url = format!("{}/v1/codex/{path}", f.remote);
        let req = if let Some(body) = data {
            f.client
                .post(url)
                .header("content-type", "application/json")
                .body(body.to_string())
        } else {
            f.client.get(url)
        };
        req.header("x-caveman-gateway-key", key)
    };
    let local = web("", "", None).send().await.unwrap();
    assert_eq!(local.status(), 200);
    assert!(local.headers().contains_key("content-security-policy"));
    assert!(local.headers().get("set-cookie").is_none());
    assert_eq!(
        f.post("/opencodex/start")
            .header("origin", "https://example.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.post("/v1/codex/authorize").send().await.unwrap().status(),
        404
    );
    assert_eq!(
        f.client
            .get(format!("{}/v1/codex/preference", f.remote))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(web("me", "", None).send().await.unwrap().status(), 401);
    let challenge = value_only(web("start", "", Some(json!({}))).send().await.unwrap()).await;
    let session = challenge["session"].as_str().unwrap();
    let authorization = Some(json!({"code":challenge["code"]}));
    assert_eq!(web("me", session, None).send().await.unwrap().status(), 202);
    assert_eq!(
        web("models", session, None).send().await.unwrap().status(),
        401
    );
    assert_eq!(
        device("authorize", ADMIN, authorization.clone())
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        device("authorize", KEY, authorization.clone())
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        device("authorize", &other, authorization)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let mine = value_only(web("me", session, None).send().await.unwrap()).await;
    assert!(mine["devices"].as_array().unwrap().len() == 2 && mine["devices"][1]["device"] == "b");
    assert!(mine["preference"]["revision"] == 0 && mine["preference"]["model"].is_null());
    let models = value_only(web("models", session, None).send().await.unwrap()).await;
    assert!(models["models"][0]["slug"] == "test");
    for (invalid, status) in [
        (json!({"revision":0,"member":"other","model":"test"}), 400),
        (json!({"revision":0}), 400),
        (json!({"revision":0,"model":"unknown"}), 422),
        (json!({"revision":0,"model":"x\n[tools]"}), 422),
        (json!({"revision":0,"model":"https://host/"}), 422),
    ] {
        assert_eq!(
            web("save", session, Some(invalid))
                .send()
                .await
                .unwrap()
                .status(),
            status
        );
    }
    let change = Some(json!({"model":"test","revision":0}));
    let (one, two) = tokio::join!(
        web("save", session, change.clone()).send(),
        web("save", session, change).send()
    );
    let mut statuses = [
        one.unwrap().status().as_u16(),
        two.unwrap().status().as_u16(),
    ];
    statuses.sort();
    assert_eq!(statuses, [200, 409]);
    let sibling_pref = value_only(device("preference", &sibling, None).send().await.unwrap()).await;
    let other_pref = value_only(device("preference", &other, None).send().await.unwrap()).await;
    assert!(sibling_pref["model"] == "test" && sibling_pref["revision"] == 1);
    assert!(other_pref["model"].is_null() && other_pref["revision"] == 0);
    let ack = Some(json!({"platform":"linux","revision":1,"state":"applied"}));
    assert_eq!(
        device("status", &sibling, ack)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let mine = value_only(web("me", session, None).send().await.unwrap()).await;
    assert!(mine["devices"][1]["state"] == "applied");
    let reset = Some(json!({"model":null,"revision":1}));
    assert_eq!(
        web("save", session, reset).send().await.unwrap().status(),
        200
    );
    assert!(
        value_only(device("preference", &sibling, None).send().await.unwrap()).await["model"]
            .is_null()
    );
    registry["devices"][0]["revoked"] = true.into();
    write(&registry);
    assert_eq!(web("me", session, None).send().await.unwrap().status(), 401);
    assert_eq!(
        device("preference", KEY, None)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        device("preference", &sibling, None)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn personal_web_direct_https_uses_origin_and_explicit_logout() {
    let f = Fixture::new(|_| {}).await;
    let post = |path: &str, origin: &str| {
        f.client
            .post(format!("{}/opencodex/{path}", f.remote))
            .header("content-type", "application/json")
            .header("x-caveman-portal", "1")
            .header("origin", origin)
            .body("{}")
    };
    assert_eq!(
        post("start", "http://localhost")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let challenge = value_only(post("start", &f.remote).send().await.unwrap()).await;
    let key = challenge["session"].as_str().unwrap();
    let logout = post("logout", &f.remote)
        .header("x-caveman-session", key)
        .send()
        .await
        .unwrap();
    assert_eq!(logout.status(), 200);
    let res = f
        .client
        .get(format!("{}/opencodex/me", f.remote))
        .header("x-caveman-portal", "1")
        .header("x-caveman-session", key)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 401);
}

#[tokio::test]
async fn remote_pc_membership_is_not_admin_or_redelegatable() {
    use base64::Engine;
    let f = Fixture::new(|_| {}).await;
    let secret = || {
        format!(
            "cvpc1_{}",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
        )
    };
    let child = secret();
    let sibling = "another-unit-test-device-only-12345678";
    let other = "another-user-device-example-12345678";
    let hash = |s: &str| format!("{:x}", Sha256::digest(s.as_bytes()));
    let mut rows = json!({"devices":[
      {"id":"parent","sha256":hash(KEY)},{"id":"sibling","sha256":hash(sibling),"member":"parent"},
      {"id":"someone","sha256":hash(other)}]});
    fs::write(&f.server.devices, rows.to_string()).unwrap();
    let get = |key: &str| {
        f.client
            .get(format!("{}/v1/codex/remote-pcs", f.remote))
            .header("x-caveman-gateway-key", key)
    };
    let send = |key: &str, path: &str, data: Value| {
        f.client
            .post(format!("{}/v1/codex/remote-pcs/{path}", f.remote))
            .header("x-caveman-gateway-key", key)
            .header("content-type", "application/json")
            .body(data.to_string())
    };
    let grant = json!({"platform":"linux","digest":hash(&child)});
    assert_eq!(get(&child).send().await.unwrap().status(), 401);
    assert_eq!(
        send(KEY, "enroll", grant.clone())
            .header("origin", "https://example.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    for field in ["member", "admin", "device", "parent"] {
        let mut altered = grant.clone();
        altered[field] = json!("someone");
        assert_eq!(
            send(KEY, "enroll", altered).send().await.unwrap().status(),
            400
        );
    }
    let issued = value_only(send(KEY, "enroll", grant.clone()).send().await.unwrap()).await;
    assert_eq!(issued["admin"], false);
    let id = &issued["device"];
    assert!(id.as_str().unwrap().starts_with("pcl"));
    let scope = value_only(get(&child).send().await.unwrap()).await;
    assert_eq!(scope["can_enroll"], false);
    assert_eq!(scope["scope"], issued["scope"]);
    assert!(scope["devices"].as_array().unwrap().is_empty());
    // A profile can change only its own user's personal default. A remote
    // seat can consume it and acknowledge it, never enumerate or write it.
    let personal = |key: &str, path: &str, data: Option<Value>| {
        let url = format!("{}/v1/codex/{path}", f.remote);
        let req = if let Some(v) = data {
            f.client
                .post(url)
                .header("content-type", "application/json")
                .body(v.to_string())
        } else {
            f.client.get(url)
        };
        req.header("x-caveman-gateway-key", key)
    };
    let change = json!({"model":"test","revision":0,"automatic":false,"sync_now":true});
    for request in [
        personal(&child, "group", None),
        personal(&child, "group", Some(change.clone())),
        personal(KEY, "group", Some(change.clone())).header("origin", "https://unrelated.invalid"),
    ] {
        assert_eq!(request.send().await.unwrap().status(), 403);
    }
    let mut forged = change.clone();
    forged["member"] = json!("someone");
    assert_eq!(
        personal(KEY, "group", Some(forged))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let saved = value_only(
        personal(KEY, "group", Some(change.clone()))
            .send()
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(saved["revision"], 1);
    assert_eq!(
        personal(KEY, "group", Some(change))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let applied = value_only(personal(&child, "sync", None).send().await.unwrap()).await;
    assert!(applied == saved && applied["automatic"] == false && applied["sync_now"] == true);
    let legacy = value_only(personal(sibling, "preference", None).send().await.unwrap()).await;
    assert_eq!(legacy, json!({"model":"test","revision":1}));
    let outsider = value_only(personal(other, "group", None).send().await.unwrap()).await;
    assert_eq!(outsider["preference"]["revision"], 0);
    assert!(
        outsider["devices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["device"] != *id)
    );
    let report =
        json!({"revision":1,"state":"applied","platform":"linux","catalog":"5b".repeat(32)});
    assert_eq!(
        personal(&child, "status", Some(report))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let own = value_only(personal(sibling, "group", None).send().await.unwrap()).await;
    assert!(
        own["devices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["device"] == *id && r["state"] == "applied")
    );
    assert!(!own.to_string().contains(&child));
    let invalid = json!({"model":"not-available","revision":1,"automatic":true,"sync_now":false});
    assert_eq!(
        personal(KEY, "group", Some(invalid))
            .send()
            .await
            .unwrap()
            .status(),
        422
    );
    for key in [KEY, sibling, other] {
        let binding = value_only(get(key).send().await.unwrap()).await;
        assert_eq!(
            binding["devices"].as_array().unwrap().contains(id),
            key != other
        );
        assert_eq!(binding["scope"] == issued["scope"], key != other);
    }
    assert_eq!(
        send(&child, "enroll", grant.clone())
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let revoke = json!({"device":id});
    assert_eq!(
        send(other, "revoke", revoke.clone())
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        send(&child, "revoke", revoke.clone())
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.client
            .get(&f.admin)
            .bearer_auth(&child)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        send(KEY, "enroll", grant.clone())
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    assert_eq!(
        send(sibling, "revoke", revoke)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(get(&child).send().await.unwrap().status(), 401);
    assert_eq!(
        send(KEY, "enroll", grant).send().await.unwrap().status(),
        200
    );
    rows["devices"][0]["revoked"] = json!(true);
    fs::write(&f.server.devices, rows.to_string()).unwrap();
    assert_eq!(get(&child).send().await.unwrap().status(), 401);
    assert_eq!(get(sibling).send().await.unwrap().status(), 200);
}

#[tokio::test]
async fn ephemeral_probe_is_bound_limited_and_never_an_admin() {
    use base64::Engine;
    use std::time::{SystemTime, UNIX_EPOCH};
    let app = Fixture::new(|_| {}).await;
    let secret = format!(
        "cvcheck1_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
    );
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let path = app.server.devices.with_file_name("codex-probe.json");
    let create = |ip: &str, stamp: u64| {
        let r = json!({"created":stamp,"client":ip,"digest":format!("{:x}",Sha256::digest(secret.as_bytes()))});
        fs::write(&path, r.to_string()).unwrap();
    };
    let get = |path: &str| {
        app.client
            .get(format!("{}{path}", app.remote))
            .header("x-caveman-gateway-key", &secret)
    };
    let post = || {
        app.client
            .post(format!("{}/v1/responses", app.remote))
            .header("x-caveman-gateway-key", &secret)
            .header("content-type", "application/json")
            .body("{}")
    };
    assert_eq!(get("/v1/stack-info").send().await.unwrap().status(), 401);
    create("127.0.0.2", now);
    assert_eq!(post().send().await.unwrap().status(), 401);
    create("127.0.0.1", now - 121);
    assert_eq!(post().send().await.unwrap().status(), 401);
    create("127.0.0.1", now + 1000);
    assert_eq!(post().send().await.unwrap().status(), 401);
    create("127.0.0.1", now);
    assert_eq!(get("/v1/stack-info").send().await.unwrap().status(), 200);
    assert_eq!(get("/v1/catalog").send().await.unwrap().status(), 200);
    assert_eq!(
        get("/v1/codex/remote-pcs").send().await.unwrap().status(),
        403
    );
    assert_eq!(get("/v1/usage").send().await.unwrap().status(), 403);
    assert_eq!(
        app.client
            .get(&app.admin)
            .bearer_auth(&secret)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let (a, b) = tokio::join!(post().send(), post().send());
    let mut codes = [a.unwrap().status().as_u16(), b.unwrap().status().as_u16()];
    codes.sort();
    assert_eq!(codes, [200, 401]);
    fs::remove_file(&path).unwrap();
    assert_eq!(get("/v1/stack-info").send().await.unwrap().status(), 401);
}

#[tokio::test]
async fn check_listener_forwards_only_the_intended_codex_post() {
    use std::sync::atomic::AtomicU16;
    let f = Fixture::new(|_| {}).await;
    let listener = listen().await;
    let url = format!("http://{}/v1/responses", listener.local_addr().unwrap());
    let challenge = "diagnostic-marker-for-this-test";
    let observed = Arc::new(AtomicU16::new(0));
    let state = observed.clone();
    let local = f.bridge.clone();
    let handle = tokio::spawn(async move {
        local
            .serve_check(listener, challenge.to_string(), state, pending())
            .await
    });
    let call = |text: &str| {
        f.client
            .post(&url)
            .header("content-type", "application/json")
            .body(json!({"input":text}).to_string())
    };
    assert_eq!(call("wrong").send().await.unwrap().status(), 403);
    assert_eq!(
        call(challenge)
            .header("origin", "https://example.invalid")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        f.client
            .get(url.replace("responses", "models"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(observed.load(Ordering::SeqCst), 0);
    assert_eq!(call(challenge).send().await.unwrap().status(), 200);
    assert_eq!(observed.load(Ordering::SeqCst), 200);
    assert_eq!(call(challenge).send().await.unwrap().status(), 409);
    handle.abort();
}
