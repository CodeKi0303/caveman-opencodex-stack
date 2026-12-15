mod portal;
mod probe;
mod remote_pc;
use crate::{
    Activity, COMPRESSION, DEVICE_HEADER, MAX_BYTES, Request, Response, Route, auth_mode,
    catalog::Catalog,
    fail, json_response,
    proxy::{self, Target},
    server, single,
    usage::Usage,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http::{HeaderValue, StatusCode, header};
use ipnet::IpNet;
use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    env,
    future::Future,
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{
    fs,
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
};
use zeroize::Zeroizing;

#[derive(Clone)]
pub struct GatewayConfig {
    pub bind: SocketAddr,
    pub admin_bind: Option<SocketAddr>,
    pub certificate: PathBuf,
    pub private_key: PathBuf,
    pub devices: PathBuf,
    pub admin_key: PathBuf,
    pub maintenance: PathBuf,
    pub catalog: PathBuf,
    pub usage_file: PathBuf,
    pub client_version: String,
    pub allowed_cidrs: Vec<IpNet>,
    pub max_request_bytes: usize,
    pub server_auth: bool,
    pub bypass_on_connect_failure: bool,
    pub opencodex: String,
    pub caveman: String,
    pub mcp: String,
    pub admin: String,
}

fn setting(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_owned())
}

impl GatewayConfig {
    pub fn from_env() -> Result<Self, &'static str> {
        let allowed_cidrs = setting("ALLOWED_CIDRS", "127.0.0.0/8,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,::1,fc00::/7,fe80::/10")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| {
                s.parse::<IpNet>()
                    .or_else(|_| s.parse::<IpAddr>().map(IpNet::from))
                    .map_err(|_| "invalid ALLOWED_CIDRS")
            })
            .collect::<Result<Vec<_>, _>>()?;
        if allowed_cidrs.is_empty() {
            return Err("empty ALLOWED_CIDRS");
        }
        Ok(Self {
            bind: setting("GATEWAY_BIND", "0.0.0.0:8080")
                .parse()
                .map_err(|_| "invalid GATEWAY_BIND")?,
            admin_bind: match setting("ADMIN_BIND", "").as_str() {
                "" => None,
                v => Some(v.parse().map_err(|_| "invalid ADMIN_BIND")?),
            },
            certificate: env::var_os("GATEWAY_TLS_CERT")
                .ok_or("GATEWAY_TLS_CERT required")?
                .into(),
            private_key: env::var_os("GATEWAY_TLS_KEY")
                .ok_or("GATEWAY_TLS_KEY required")?
                .into(),
            devices: setting("DEVICE_KEYS_FILE", "/run/secrets/devices.json").into(),
            admin_key: setting("ADMIN_KEY_FILE", "/run/secrets/admin-key").into(),
            maintenance: setting("MAINTENANCE_FILE", "/state/maintenance").into(),
            catalog: setting("CATALOG_PATH", "/state/catalog/models.json").into(),
            usage_file: setting("USAGE_FILE", "/state/usage.json").into(),
            client_version: setting("CODEX_CLIENT_VERSION", "0.177.3"),
            allowed_cidrs,
            max_request_bytes: setting("MAX_REQUEST_BYTES", "536870912")
                .parse()
                .map_err(|_| "invalid MAX_REQUEST_BYTES")?,
            server_auth: match setting("CLIENT_AUTH_MODE", "server").as_str() {
                "server" => true,
                "forward" => false,
                _ => return Err("invalid CLIENT_AUTH_MODE"),
            },
            bypass_on_connect_failure: setting("CAVEMAN_BYPASS_ON_CONNECT_FAILURE", "false")
                .parse()
                .map_err(|_| "invalid CAVEMAN_BYPASS_ON_CONNECT_FAILURE")?,
            opencodex: setting("OPENCODEX_URL", "http://127.0.0.1:10101"),
            caveman: setting("CAVEMAN_URL", "http://127.0.0.1:8787"),
            mcp: setting("MCP_URL", "http://127.0.0.1:8788/mcp"),
            admin: setting("ADMIN_URL", "http://127.0.0.1:10100"),
        })
    }
}

fn endpoint(value: &str, path: &str) -> Result<SocketAddr, &'static str> {
    let invalid = "upstream must be a loopback HTTP endpoint";
    let url = Url::parse(value).map_err(|_| invalid)?;
    let ip: IpAddr = url
        .host_str()
        .ok_or(invalid)?
        .trim_matches(['[', ']'])
        .parse()
        .map_err(|_| invalid)?;
    if !ip.is_loopback()
        || url.scheme() != "http"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
        || url.path() != path
    {
        return Err(invalid);
    }
    Ok(SocketAddr::new(
        ip,
        url.port_or_known_default().ok_or(invalid)?,
    ))
}

#[derive(Deserialize)]
struct Devices {
    devices: Vec<Device>,
}
#[derive(Deserialize)]
struct Device {
    id: String,
    member: Option<String>,
    sha256: String,
    admin_sha256: Option<String>,
    #[serde(default)]
    revoked: bool,
}

enum Role {
    Models,
    Admin,
}

struct Identity {
    device: String,
    member: String,
    digest: String,
    devices: Vec<(String, String)>,
    remote: bool,
}

async fn authenticate(path: &Path, key: &str, role: Role) -> Result<Option<Identity>, StatusCode> {
    if !(32..=1024).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Ok(None);
    }
    identify(path, format!("{:x}", Sha256::digest(key.as_bytes())), role).await
}

async fn identify(path: &Path, digest: String, role: Role) -> Result<Option<Identity>, StatusCode> {
    let data = fs::read(path)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let devices: Devices =
        serde_json::from_slice(&data).map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut ids = std::collections::HashSet::new();
    let mut allowed = None;
    let mut denied = false;
    let matches = |hash: &str| -> Result<bool, StatusCode> {
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(bool::from(
            digest
                .as_bytes()
                .ct_eq(hash.to_ascii_lowercase().as_bytes()),
        ))
    };
    for device in &devices.devices {
        if device.id.is_empty() || !ids.insert(&device.id) || device.member.as_deref() == Some("") {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let model = matches(&device.sha256)?;
        let admin = device
            .admin_sha256
            .as_deref()
            .map(matches)
            .transpose()?
            .unwrap_or(false);
        let (right_role, wrong_role) = match role {
            Role::Models => (model, admin),
            Role::Admin => (admin, model),
        };
        // Reject a digest reused across roles or duplicated on a revoked record.
        denied |= wrong_role || (right_role && (device.revoked || allowed.is_some()));
        if right_role {
            allowed = Some(device);
        }
    }
    let Some(record) = allowed.filter(|_| !denied) else {
        return Ok(None);
    };
    let member = record.member.as_ref().unwrap_or(&record.id);
    let siblings = devices
        .devices
        .iter()
        .filter(|d| !d.revoked && d.member.as_ref().unwrap_or(&d.id) == member)
        .map(|d| (d.id.clone(), d.sha256.to_ascii_lowercase()))
        .collect();
    Ok(Some(Identity {
        device: record.id.clone(),
        member: member.clone(),
        digest,
        devices: siblings,
        remote: false,
    }))
}

fn tls(config: &GatewayConfig) -> Result<TlsAcceptor, &'static str> {
    let cert = CertificateDer::pem_file_iter(&config.certificate)
        .map_err(|_| "cannot read TLS certificate")?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid TLS certificate")?;
    let key = PrivateKeyDer::from_pem_file(&config.private_key)
        .map_err(|_| "cannot read TLS private key")?;
    // Use the same ring provider as the HTTP client, including for Windows builds.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let mut tls = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|_| "TLS configuration failed")?
        .with_no_client_auth()
        .with_single_cert(cert, key)
        .map_err(|_| "invalid TLS certificate or key")?;
    tls.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(TlsAcceptor::from(Arc::new(tls)))
}

struct State {
    config: GatewayConfig,
    tls: TlsAcceptor,
    caveman_addr: SocketAddr,
    active: Activity,
    client: Client,
    catalog: Catalog,
    usage: Usage,
    portal: portal::Portal,
    pc_updates: tokio::sync::Mutex<()>,
    probe: probe::Gate,
}

#[derive(Clone)]
pub struct Gateway(Arc<State>);

impl Gateway {
    pub fn new(mut cfg: GatewayConfig) -> Result<Self, &'static str> {
        if !(1..=MAX_BYTES).contains(&cfg.max_request_bytes) {
            return Err("invalid request limit");
        }
        let caveman_addr = endpoint(&cfg.caveman, "/")?;
        endpoint(&cfg.opencodex, "/")?;
        endpoint(&cfg.admin, "/")?;
        endpoint(&cfg.mcp, "/mcp")?;
        for url in [&mut cfg.caveman, &mut cfg.opencodex, &mut cfg.admin] {
            *url = url.trim_end_matches('/').to_owned();
        }
        let tls = tls(&cfg)?;
        let client = proxy::client()
            .build()
            .map_err(|_| "could not configure upstream client")?;
        Ok(Self(Arc::new(State {
            usage: Usage::new(cfg.usage_file.clone()),
            config: cfg,
            tls,
            caveman_addr,
            active: Activity::default(),
            client,
            catalog: Catalog::default(),
            portal: portal::Portal::default(),
            pc_updates: tokio::sync::Mutex::new(()),
            probe: probe::Gate::default(),
        })))
    }

    pub async fn run(&self, shutdown: impl Future<Output = ()> + Send) -> io::Result<()> {
        let public = TcpListener::bind(self.0.config.bind).await?;
        let Some(addr) = self.0.config.admin_bind else {
            return self.serve(public, false, shutdown).await;
        };
        let admin = TcpListener::bind(addr).await?;
        let (tx, rx) = tokio::sync::watch::channel(());
        let stop = move || {
            let mut rx = rx.clone();
            async move {
                let _ = rx.changed().await;
            }
        };
        let both = async {
            tokio::try_join!(
                self.serve(public, false, stop()),
                self.serve(admin, true, stop())
            )
        };
        tokio::pin!(both);
        tokio::select! {
            res = &mut both => res.map(|_|()),
            _ = shutdown => { let _ = tx.send(()); both.await.map(|_|()) }
        }
    }

    pub async fn serve(
        &self,
        listener: TcpListener,
        admin: bool,
        shutdown: impl Future<Output = ()> + Send,
    ) -> io::Result<()> {
        if admin && self.0.config.admin_bind.is_none() {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let state = self.0.clone();
        let service = server::serve(
            listener,
            Some(state.tls.clone()),
            move |req, peer| {
                let state = state.clone();
                async move { state.handle(req, peer, admin).await }
            },
            shutdown,
        );
        if admin {
            service.await
        } else {
            self.0.usage.serve(service).await
        }
    }
}

#[derive(Clone)]
struct CompressionRoute;

impl State {
    async fn maintenance(&self) -> bool {
        fs::try_exists(&self.config.maintenance)
            .await
            .unwrap_or(true)
    }

    async fn handle(&self, req: Request, peer: SocketAddr, admin: bool) -> Response {
        let cfg = &self.config;
        if !cfg.allowed_cidrs.is_empty()
            && !cfg
                .allowed_cidrs
                .iter()
                .any(|net| net.contains(&peer.ip().to_canonical()))
        {
            return fail(StatusCode::FORBIDDEN);
        }
        if admin {
            return self.handle_admin(req).await;
        }
        if Route::parse(&req) == Ok(Route::Health) {
            return json_response(
                StatusCode::OK,
                json!({"service":"caveman-lan-gateway","ok":true,
                "maintenance":self.maintenance().await,"active_requests":self.active.count()}),
            );
        }
        if crate::web::is_portal(&req) {
            return self.personal(req, None).await;
        }
        let Some(key) = single(req.headers(), DEVICE_HEADER) else {
            return fail(StatusCode::UNAUTHORIZED);
        };
        let diagnostic = key.starts_with("cvcheck1_") && key.len() == 52;
        if diagnostic {
            let route = match Route::parse(&req) {
                Ok(r @ (Route::Info | Route::Catalog | Route::Models | Route::Responses)) => r,
                _ => return fail(StatusCode::FORBIDDEN),
            };
            if !self
                .probe
                .accept(&cfg.devices, peer.ip().to_canonical(), key, route)
                .await
            {
                return fail(StatusCode::UNAUTHORIZED);
            }
            if route == Route::Info {
                return json_response(
                    StatusCode::OK,
                    json!({"service":"caveman-lan-gateway",
                    "clientAuthMode":auth_mode(cfg.server_auth),"maintenance":self.maintenance().await,
                    "probeOnly":true}),
                );
            }
            let result = self.dispatch(req, route).await;
            self.usage.record(
                result.status(),
                result.extensions().get::<CompressionRoute>().is_some(),
            );
            return result;
        }
        let identity = match self.model_identity(key).await {
            Err(s) => return fail(s),
            Ok(None) => return fail(StatusCode::UNAUTHORIZED),
            Ok(Some(id)) => id,
        };
        if req.uri().path().starts_with("/v1/codex/") {
            return self.personal(req, Some(identity)).await;
        }
        let route = match Route::parse(&req) {
            Ok(r) => r,
            Err(s) => return fail(s),
        };
        if route == Route::Info {
            return json_response(
                StatusCode::OK,
                json!({"service":"caveman-lan-gateway",
                "capabilities":{"personalModels":true,"groupModelSync":true,"remotePcEnrollment":true,"compressionSwitch":true,"catalogRefreshOnRead":true,"claudeMessages":true},
                "clientAuthMode":auth_mode(cfg.server_auth),"active_requests":self.active.count(),
                "maintenance":self.maintenance().await}),
            );
        }
        if route == Route::Usage {
            return json_response(StatusCode::OK, json!(self.usage.snapshot()));
        }
        let response = self.dispatch(req, route).await;
        self.usage.record(
            response.status(),
            response.extensions().get::<CompressionRoute>().is_some(),
        );
        response
    }

    async fn dispatch(&self, req: Request, route: Route) -> Response {
        let cfg = &self.config;
        // Register before checking maintenance so a drain cannot observe zero
        // between admission and opening the upstream socket.
        let active = self.active.enter();
        if self.maintenance().await {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        }
        if let Err(s) = route.validate_body(req.headers(), cfg.max_request_bytes) {
            return fail(s);
        }
        if route == Route::Catalog {
            return self
                .catalog
                .get(
                    req,
                    &self.client,
                    format!("{}/v1/models", cfg.opencodex),
                    &cfg.client_version,
                    cfg.catalog.clone(),
                )
                .await;
        }
        let compression = match single(req.headers(), COMPRESSION) {
            Some("off") => false,
            Some("on") => true,
            None if !req.headers().contains_key(COMPRESSION) => true,
            _ => return fail(StatusCode::BAD_REQUEST),
        };
        let compressed = route == Route::Responses && compression && self.use_caveman().await;
        let url = if route == Route::Mcp {
            cfg.mcp.clone()
        } else if compressed {
            format!("{}/compat/opencodex/v1/responses", cfg.caveman)
        } else {
            format!("{}{}", cfg.opencodex, req.uri())
        };
        let mut response = proxy::forward(
            req,
            Target {
                client: &self.client,
                url,
                route,
                strip_auth: cfg.server_auth || route.needs_local_token(),
                device: None,
                limit: cfg.max_request_bytes,
            },
            active,
        )
        .await;
        if compressed {
            response.extensions_mut().insert(CompressionRoute);
        }
        response
    }

    async fn use_caveman(&self) -> bool {
        // Only a preflight TCP refusal/timeout can select the bypass. A
        // response failure after this decision NEVER retries a prompt.
        !self.config.bypass_on_connect_failure
            || matches!(
                timeout(
                    Duration::from_secs(2),
                    TcpStream::connect(self.caveman_addr)
                )
                .await,
                Ok(Ok(_))
            )
    }

    async fn handle_admin(&self, mut req: Request) -> Response {
        if req.uri().authority().is_some()
            || req.uri().scheme().is_some()
            || req.uri().path().starts_with("//")
            || req.headers().contains_key(header::UPGRADE)
            || req.method() == http::Method::CONNECT
        {
            return fail(StatusCode::BAD_REQUEST);
        }
        let cfg = &self.config;
        let active = self.active.enter();
        if self.maintenance().await {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        }
        let Ok(secret) = fs::read_to_string(&cfg.admin_key).await.map(Zeroizing::new) else {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        };
        if secret.trim().len() < 32 {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        }
        let authorization = single(req.headers(), "authorization").unwrap_or_default();
        let basic = authorization
            .strip_prefix("Basic ")
            .and_then(|s| STANDARD.decode(s).ok())
            .map(Zeroizing::new);
        let token = authorization
            .strip_prefix("Bearer ")
            .or_else(|| {
                std::str::from_utf8(basic.as_deref()?)
                    .ok()?
                    .strip_prefix("admin:")
            })
            .unwrap_or_default();
        let owner = bool::from(token.as_bytes().ct_eq(secret.trim().as_bytes()));
        let permitted = if owner {
            true
        } else {
            match authenticate(&cfg.devices, token, Role::Admin).await {
                Ok(value) => value.is_some(),
                Err(status) => return fail(status),
            }
        };
        if !permitted {
            let mut res = fail(StatusCode::UNAUTHORIZED);
            res.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static("Basic realm=\"OpenCodex\""),
            );
            return res;
        }
        if let Some(origin) = req.headers().get(header::ORIGIN) {
            let Some(host) = single(req.headers(), "host") else {
                return fail(StatusCode::FORBIDDEN);
            };
            if origin != format!("https://{host}").as_str() {
                return fail(StatusCode::FORBIDDEN);
            }
        }
        if let Err(s) = Route::Admin.validate_body(req.headers(), cfg.max_request_bytes) {
            return fail(s);
        }
        // OpenCodex only sees the instance secret. Never forward a device admin key.
        let bearer = Zeroizing::new(format!("Bearer {}", secret.trim()));
        let Ok(mut credential) = HeaderValue::from_str(&bearer) else {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        };
        credential.set_sensitive(true);
        req.headers_mut().insert(header::AUTHORIZATION, credential);
        let url = format!("{}{}", cfg.admin, req.uri());
        proxy::forward(
            req,
            Target {
                client: &self.client,
                url,
                route: Route::Admin,
                strip_auth: false,
                device: None,
                limit: cfg.max_request_bytes,
            },
            active,
        )
        .await
    }
}
