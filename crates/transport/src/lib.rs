//! Transport for the loopback client bridge and the TLS-only LAN gateway.
//! Routes and request policy are shared so a direct LAN caller cannot bypass them.
mod bridge;
mod catalog;
mod gateway;
mod proxy;
mod server;
mod usage;
mod web;

use axum_core::body::Body;
pub use bridge::{Bridge, BridgeConfig};
pub use gateway::{Gateway, GatewayConfig};
use http::{HeaderMap, Method, StatusCode, header};
use serde_json::json;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

type Request = http::Request<Body>;
type Response = http::Response<Body>;
/// Model choices are data, never a URL, configuration fragment or flag.
pub fn valid_model_slug(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:/+".contains(&b))
        && !s.contains("..")
        && !s.contains("//")
        && !s.ends_with('/')
}
const MAX_BYTES: usize = 536_870_912;
const DEVICE_HEADER: &str = "x-caveman-gateway-key";
const COMPRESSION: &str = "x-caveman-compression";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Route {
    Models,
    Responses,
    Tools,
    Messages,
    ClaudeModels,
    Mcp,
    Catalog,
    Info,
    Usage,
    Health,
    Admin,
}

impl Route {
    fn parse(req: &Request) -> Result<Self, StatusCode> {
        use Route::*;
        if req.headers().contains_key(header::UPGRADE) {
            return Err(StatusCode::UPGRADE_REQUIRED);
        }
        let uri = req.uri();
        if uri.authority().is_some() || uri.scheme().is_some() {
            return Err(StatusCode::BAD_REQUEST);
        }
        let (route, method) = match (uri.path(), uri.query()) {
            ("/healthz", None) => (Health, Method::GET),
            ("/v1/stack-info", None) => (Info, Method::GET),
            ("/v1/usage", None) => (Usage, Method::GET),
            ("/v1/catalog", None) if req.method() == Method::HEAD => return Ok(Catalog),
            ("/v1/catalog", None) => (Catalog, Method::GET),
            ("/v1/models", Some("beta=true")) => (ClaudeModels, Method::GET),
            ("/v1/models", None) => (Models, Method::GET),
            ("/v1/models", Some(query))
                if query.strip_prefix("client_version=").is_some_and(|v| {
                    !v.is_empty()
                        && v.len() <= 128
                        && v.bytes()
                            .all(|x| x.is_ascii_alphanumeric() || b".-_+".contains(&x))
                }) =>
            {
                (Models, Method::GET)
            }
            ("/v1/responses", None) => (Responses, Method::POST),
            ("/v1/messages" | "/v1/messages/count_tokens", None | Some("beta=true")) => {
                (Messages, Method::POST)
            }
            (
                "/v1/images/generations"
                | "/v1/images/edits"
                | "/v1/alpha/search"
                | "/v1/responses/compact",
                None,
            ) => (Tools, Method::POST),
            ("/mcp", None)
                if matches!(*req.method(), Method::GET | Method::DELETE | Method::POST) =>
            {
                return Ok(Mcp);
            }
            ("/mcp", None) => return Err(StatusCode::METHOD_NOT_ALLOWED),
            _ => return Err(StatusCode::NOT_FOUND),
        };
        if req.method() != method {
            return Err(StatusCode::METHOD_NOT_ALLOWED);
        }
        Ok(route)
    }

    fn needs_local_token(&self) -> bool {
        matches!(self, Self::Messages | Self::ClaudeModels | Self::Mcp)
    }

    fn validate_body(self, headers: &HeaderMap, limit: usize) -> Result<(), StatusCode> {
        if headers.contains_key(header::CONTENT_LENGTH) {
            let length = single(headers, "content-length")
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or(StatusCode::BAD_REQUEST)?;
            if length > limit as u64 {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
        }
        if self == Self::Admin {
            return Ok(());
        }
        if self == Self::Tools
            && !single(headers, "content-type")
                .and_then(|s| s.split(';').next())
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("application/json"))
        {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        if headers.contains_key(header::CONTENT_ENCODING) {
            let encoding = single(headers, "content-encoding")
                .ok_or(StatusCode::UNSUPPORTED_MEDIA_TYPE)?
                .to_ascii_lowercase();
            // Some Codex auth/provider combinations send every Responses
            // request as zstd. Keep both the frame and its header intact.
            let supported = match encoding.as_str() {
                "identity" => true,
                "zstd" => matches!(self, Self::Responses | Self::Tools),
                "gzip" | "deflate" => self == Self::Tools,
                _ => false,
            };
            if !supported {
                return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
            }
        }
        Ok(())
    }
}

fn single<'a>(headers: &'a HeaderMap, key: &str) -> Option<&'a str> {
    let mut values = headers.get_all(key).iter();
    let first = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(first)
}

fn json_response(status: StatusCode, value: serde_json::Value) -> Response {
    http::Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(value.to_string()))
        .unwrap()
}

fn fail(status: StatusCode) -> Response {
    // Some rejections occur before the request body is read (limits,
    // authentication or maintenance). A client must not reuse an HTTP/1
    // stream with unread bytes for a second request, especially a POST.
    let mut response = json_response(
        status,
        json!({"error":{"message":status.canonical_reason().unwrap_or("Request failed")}}),
    );
    response
        .headers_mut()
        .insert(header::CONNECTION, http::HeaderValue::from_static("close"));
    response
}

fn auth_mode(server_auth: bool) -> &'static str {
    if server_auth { "server" } else { "forward" }
}

#[derive(Clone, Default)]
struct Activity(Arc<AtomicUsize>);
impl Activity {
    fn enter(&self) -> Active {
        self.0.fetch_add(1, Ordering::SeqCst);
        Active(self.clone())
    }
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}
/// The response stream owns the guard until EOF or downstream cancellation.
struct Active(Activity);
impl Drop for Active {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::SeqCst);
    }
}
