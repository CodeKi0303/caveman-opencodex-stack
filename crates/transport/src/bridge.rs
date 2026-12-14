use crate::{
    Activity, DEVICE_HEADER, MAX_BYTES, Request, Response, Route, auth_mode, fail, json_response,
    proxy::{self, Target},
    server, single,
};
use http::{HeaderMap, HeaderValue, StatusCode};
use reqwest::{Client, Url};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    io,
    net::SocketAddr,
    sync::{Arc, RwLock},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    net::TcpListener,
    sync::{Mutex, Semaphore},
    time::{Instant, sleep, timeout},
};
use zeroize::Zeroize;

#[derive(Clone)]
pub struct BridgeConfig {
    origin: String,
    key: HeaderValue,
    pub compression: bool,
    pub server_auth: bool,
    pub ca_pem: Option<Vec<u8>>,
    pub max_request_bytes: usize,
    /// Required only for local MCP and Claude endpoints, distinct from the LAN key.
    pub local_token: Option<String>,
}

impl Drop for BridgeConfig {
    fn drop(&mut self) {
        self.local_token.zeroize();
    }
}

impl BridgeConfig {
    pub fn new(upstream: &str, key: &str) -> Result<Self, &'static str> {
        let mut url = Url::parse(upstream).map_err(|_| "invalid gateway URL")?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !matches!(url.path(), "/" | "/v1" | "/v1/")
        {
            return Err("expected a credential-free HTTPS gateway origin");
        }
        url.set_path("");
        if !valid_token(key) {
            return Err("invalid device key");
        }
        let mut key = HeaderValue::from_str(key).map_err(|_| "invalid device key")?;
        key.set_sensitive(true);
        Ok(Self {
            origin: url.as_str().trim_end_matches('/').to_owned(),
            key,
            compression: true,
            server_auth: true,
            ca_pem: None,
            max_request_bytes: MAX_BYTES,
            local_token: None,
        })
    }
}

fn valid_token(s: &str) -> bool {
    (32..=1024).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic())
}

struct Session {
    config: BridgeConfig,
    local_digest: Option<[u8; 32]>,
    client: Client,
    admission: Mutex<Option<(Instant, bool)>>,
    waiters: Semaphore,
}

impl Session {
    fn new(mut config: BridgeConfig) -> Result<Self, &'static str> {
        if !(1..=MAX_BYTES).contains(&config.max_request_bytes) {
            return Err("invalid request limit");
        }
        let local_digest = if let Some(token) = config.local_token.as_mut() {
            if !valid_token(token) || token.as_bytes() == config.key.as_bytes() {
                return Err("invalid local token");
            }
            let digest = Sha256::digest(token.as_bytes());
            token.zeroize();
            Some(digest.into())
        } else {
            None
        };
        let mut builder = proxy::client().https_only(true);
        if let Some(pem) = config.ca_pem.as_ref() {
            let certs =
                reqwest::Certificate::from_pem_bundle(pem).map_err(|_| "invalid gateway CA")?;
            if certs.is_empty() {
                return Err("invalid gateway CA");
            }
            builder = builder.tls_built_in_root_certs(false);
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
        let client = builder.build().map_err(|_| "failed to configure HTTPS")?;
        Ok(Self {
            config,
            local_digest,
            client,
            admission: Mutex::new(None),
            waiters: Semaphore::new(16),
        })
    }

    fn local_auth(&self, headers: &HeaderMap) -> bool {
        let Some(digest) = self.local_digest else {
            return false;
        };
        [
            single(headers, "x-caveman-local-token"),
            single(headers, "x-api-key"),
            single(headers, "authorization").and_then(|value| value.strip_prefix("Bearer ")),
        ]
        .into_iter()
        .flatten()
        .any(|s| digest.ct_eq(&Sha256::digest(s.as_bytes())).into())
    }

    async fn probe(&self) -> Result<bool, &'static str> {
        let res = self
            .client
            .get(format!("{}/v1/stack-info", self.config.origin))
            .header(DEVICE_HEADER, self.config.key.clone())
            .send()
            .await
            .map_err(|_| "gateway unreachable")?;
        match res.status() {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err("gateway rejected device");
            }
            status if status.is_server_error() => return Err("gateway unavailable"),
            StatusCode::OK => {}
            _ => return Err("unexpected gateway response"),
        }
        let data = proxy::read_bounded(res, 65536)
            .await
            .ok_or("unexpected gateway response")?;
        let info: serde_json::Value =
            serde_json::from_slice(&data).map_err(|_| "unexpected gateway response")?;
        if info["service"] != "caveman-lan-gateway"
            || info["clientAuthMode"] != auth_mode(self.config.server_auth)
        {
            return Err("unexpected gateway response");
        }
        Ok(info["maintenance"] != true)
    }

    // A short cache and a single inflight probe avoid serializing concurrent
    // requests behind separate network round trips. Only a pre-send wait is
    // allowed: after forward() starts the result is final, even for HTTP 503.
    async fn admit(&self) -> Result<(), StatusCode> {
        let _slot = self
            .waiters
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        timeout(Duration::from_secs(60), async {
            loop {
                let mut state = self.admission.lock().await;
                if let Some((time, ready)) = *state
                    && time.elapsed() < Duration::from_secs(1)
                {
                    if ready {
                        return Ok(());
                    }
                } else {
                    let ready = match timeout(Duration::from_secs(5), self.probe()).await {
                        Ok(Ok(ready)) => ready,
                        Ok(Err("gateway rejected device")) => return Err(StatusCode::UNAUTHORIZED),
                        Ok(Err("unexpected gateway response")) => {
                            return Err(StatusCode::BAD_GATEWAY);
                        }
                        _ => false,
                    };
                    *state = Some((Instant::now(), ready));
                    if ready {
                        return Ok(());
                    }
                }
                drop(state);
                sleep(Duration::from_millis(500)).await;
            }
        })
        .await
        .unwrap_or(Err(StatusCode::SERVICE_UNAVAILABLE))
    }
}

#[derive(Clone)]
pub struct Bridge {
    session: Arc<RwLock<Arc<Session>>>,
    active: Activity,
}

impl Bridge {
    /// A diagnostic listener is not a general-purpose local bridge. The only
    /// forwarded operation is the single Responses POST containing this run's
    /// unpredictable challenge. Other local clients cannot consume its slot.
    pub async fn serve_check(
        &self,
        listener: TcpListener,
        challenge: String,
        outcome: Arc<std::sync::atomic::AtomicU16>,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        use futures_util::StreamExt;
        use std::sync::atomic::Ordering;
        let local = listener.local_addr()?;
        if !local.ip().is_loopback()
            || !(20..=80).contains(&challenge.len())
            || !challenge.is_ascii()
        {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "Invalid probe"));
        }
        let bridge = self.clone();
        server::serve(
            listener,
            None,
            move |req, peer| {
                let bridge = bridge.clone();
                let nonce = challenge.clone();
                let status = outcome.clone();
                async move {
                    if !peer.ip().is_loopback()
                        || !same_origin(req.headers(), local)
                        || req.headers().contains_key("origin")
                        || req.headers().contains_key("sec-fetch-site")
                    {
                        return fail(StatusCode::FORBIDDEN);
                    }
                    if Route::parse(&req) != Ok(Route::Responses) {
                        return fail(StatusCode::NOT_FOUND);
                    }
                    let (parts, body) = req.into_parts();
                    let mut data = zeroize::Zeroizing::new(Vec::new());
                    let mut stream = body.into_data_stream();
                    while let Some(piece) = stream.next().await {
                        let Ok(piece) = piece else {
                            return fail(StatusCode::BAD_REQUEST);
                        };
                        if data.len() + piece.len() > 2 * 1024 * 1024 {
                            return fail(StatusCode::PAYLOAD_TOO_LARGE);
                        }
                        data.extend_from_slice(&piece);
                    }
                    if !data.windows(nonce.len()).any(|s| s == nonce.as_bytes()) {
                        return fail(StatusCode::FORBIDDEN);
                    }
                    if status
                        .compare_exchange(0, u16::MAX, Ordering::SeqCst, Ordering::SeqCst)
                        .is_err()
                    {
                        return fail(StatusCode::CONFLICT);
                    }
                    let req = http::Request::from_parts(
                        parts,
                        axum_core::body::Body::from(std::mem::take(&mut *data)),
                    );
                    let reply = bridge.handle(req, peer, local).await;
                    status.store(reply.status().as_u16(), Ordering::SeqCst);
                    reply
                }
            },
            shutdown,
        )
        .await
    }

    pub fn new(config: BridgeConfig) -> Result<Self, &'static str> {
        Ok(Self {
            session: Arc::new(RwLock::new(Arc::new(Session::new(config)?))),
            active: Activity::default(),
        })
    }
    /// New requests use the replacement. An already streaming request owns its old session.
    pub fn update(&self, config: BridgeConfig) -> Result<(), &'static str> {
        let next = Arc::new(Session::new(config)?);
        *self.session.write().unwrap_or_else(|e| e.into_inner()) = next;
        Ok(())
    }
    fn current(&self) -> Arc<Session> {
        self.session
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn active_requests(&self) -> usize {
        self.active.count()
    }
    pub async fn probe(&self) -> Result<(), &'static str> {
        timeout(Duration::from_secs(5), self.current().probe())
            .await
            .map_err(|_| "gateway unreachable")?
            .map(|_| ())
    }

    pub async fn serve(
        &self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        let local = listener.local_addr()?;
        if !local.ip().is_loopback() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "bridge requires loopback",
            ));
        }
        let bridge = self.clone();
        server::serve(
            listener,
            None,
            move |req, peer| {
                let bridge = bridge.clone();
                async move { bridge.handle(req, peer, local).await }
            },
            shutdown,
        )
        .await
    }

    async fn handle(&self, req: Request, peer: SocketAddr, local: SocketAddr) -> Response {
        if !peer.ip().is_loopback() || !same_origin(req.headers(), local) {
            return fail(StatusCode::FORBIDDEN);
        }
        if crate::web::is_portal(&req) {
            let session = self.current();
            return crate::web::relay(req, &session.client, &session.config.origin).await;
        }
        let route = match Route::parse(&req) {
            Ok(r) => r,
            Err(s) => return fail(s),
        };
        let session = self.current();
        let cfg = &session.config;
        if route == Route::Health {
            return json_response(
                StatusCode::OK,
                json!({"service":"caveman-native-bridge","status":"ok",
                "ok":true,"controlVersion":2,"pid":std::process::id(),"max_request_bytes":cfg.max_request_bytes,
                "clientAuthMode":auth_mode(cfg.server_auth),"compression":cfg.compression,
                "active_requests":self.active_requests()}),
            );
        }
        let local_auth = session.local_auth(req.headers());
        if route.needs_local_token() && !local_auth {
            return fail(StatusCode::UNAUTHORIZED);
        }
        if let Err(s) = route.validate_body(req.headers(), cfg.max_request_bytes) {
            return fail(s);
        }
        if !matches!(route, Route::Info | Route::Usage)
            && let Err(status) = session.admit().await
        {
            return fail(status);
        }
        let url = format!("{}{}", cfg.origin, req.uri());
        proxy::forward(
            req,
            Target {
                client: &session.client,
                url,
                route,
                strip_auth: cfg.server_auth || local_auth,
                device: Some((&cfg.key, cfg.compression)),
                limit: cfg.max_request_bytes,
            },
            self.active.enter(),
        )
        .await
    }
}

fn same_origin(headers: &HeaderMap, local: SocketAddr) -> bool {
    let Some(host) = single(headers, "host") else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    if host != local.to_string() && host != format!("localhost:{}", local.port()) {
        return false;
    }
    if headers.contains_key("origin")
        && single(headers, "origin") != Some(&format!("http://{host}"))
    {
        return false;
    }
    !headers.contains_key("sec-fetch-site")
        || matches!(
            single(headers, "sec-fetch-site"),
            Some("same-origin" | "none")
        )
}
