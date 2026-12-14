use super::{Active, COMPRESSION, DEVICE_HEADER, Request, Response, Route, fail};
use axum_core::body::Body;
use bytes::Bytes;
use futures_util::{StreamExt, stream};
use http::{HeaderMap, HeaderValue, StatusCode, header};
use reqwest::{Client, ClientBuilder};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::time::timeout;

const IDLE: Duration = Duration::from_secs(300);

pub(crate) fn client() -> ClientBuilder {
    // Never inherit HTTP(S)_PROXY for credentials or loopback RPC. Automatic
    // redirect/retry can replay a non-idempotent prompt or leak a device key.
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(IDLE)
        .http1_only()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
}

fn sanitize(headers: &mut HeaderMap, strip_auth: bool, admin: bool, response: bool) {
    let nominated: Vec<_> = headers
        .get_all(header::CONNECTION)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(','))
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let denied: Vec<_> = headers
        .keys()
        .filter(|key| {
            let name = key.as_str();
            matches!(
                name,
                "host"
                    | "connection"
                    | "proxy-connection"
                    | "keep-alive"
                    | "proxy-authenticate"
                    | "proxy-authorization"
                    | "te"
                    | "trailer"
                    | "transfer-encoding"
                    | "upgrade"
                    | "expect"
                    | "forwarded"
                    | "x-real-ip"
                    | "x-caveman-local-token"
                    | "x-caveman-session"
                    | "x-caveman-portal"
                    | DEVICE_HEADER
                    | COMPRESSION
            ) || nominated.iter().any(|v| v == name)
                || name.starts_with("x-forwarded-")
                || (!admin
                    && (name.starts_with("access-control-")
                        || matches!(
                            name,
                            "cookie"
                                | "cookie2"
                                | "set-cookie"
                                | "set-cookie2"
                                | "location"
                                | "origin"
                                | "referer"
                                | "refresh"
                                | "alt-svc"
                        )))
                || ((strip_auth || response)
                    && matches!(
                        name,
                        "authorization"
                            | "chatgpt-account-id"
                            | "x-api-key"
                            | "api-key"
                            | "openai-organization"
                            | "openai-project"
                            | "x-oai-attestation"
                            | "x-openai-agent-assertion"
                    ))
        })
        .cloned()
        .collect();
    for key in denied {
        headers.remove(key);
    }
}

pub(crate) struct Target<'a> {
    pub client: &'a Client,
    pub url: String,
    pub route: Route,
    pub strip_auth: bool,
    pub device: Option<(&'a HeaderValue, bool)>,
    pub limit: usize,
}

// Pull each upload chunk only when the HTTP client is ready. Never send the
// chunk that crosses the limit. Dropping this future also drops the upload.
fn upload(body: Body, limit: usize, oversized: Arc<AtomicBool>) -> reqwest::Body {
    let state = (body.into_data_stream(), limit, oversized);
    reqwest::Body::wrap_stream(stream::unfold(
        state,
        |(mut body, remaining, exceeded)| async move {
            let data: io::Result<Bytes> = match timeout(IDLE, body.next()).await {
                Ok(Some(Ok(chunk))) if chunk.len() <= remaining => {
                    let next = remaining - chunk.len();
                    return Some((Ok(chunk), (body, next, exceeded)));
                }
                Ok(Some(Ok(_))) => {
                    exceeded.store(true, Ordering::Release);
                    Err(io::ErrorKind::InvalidData.into())
                }
                Ok(Some(Err(_))) => Err(io::ErrorKind::ConnectionReset.into()),
                Ok(None) => return None,
                Err(_) => Err(io::ErrorKind::TimedOut.into()),
            };
            Some((data, (body, 0, exceeded)))
        },
    ))
}

pub(crate) async fn forward(req: Request, target: Target<'_>, active: Active) -> Response {
    let (mut parts, body) = req.into_parts();
    let admin = target.route == Route::Admin;
    let has_body = parts.headers.contains_key(header::TRANSFER_ENCODING)
        || parts
            .headers
            .get(header::CONTENT_LENGTH)
            .is_some_and(|h| h != "0")
        || matches!(
            parts.method,
            http::Method::POST | http::Method::PUT | http::Method::PATCH
        );
    sanitize(&mut parts.headers, target.strip_auth, admin, false);
    if let Some((key, compression)) = target.device {
        parts.headers.insert(DEVICE_HEADER, key.clone());
        parts.headers.insert(
            COMPRESSION,
            HeaderValue::from_static(if compression { "on" } else { "off" }),
        );
    } else if admin {
        parts
            .headers
            .insert("x-forwarded-proto", HeaderValue::from_static("https"));
    }
    let oversized = Arc::new(AtomicBool::new(false));
    let mut builder = target
        .client
        .request(parts.method, target.url)
        .headers(parts.headers);
    if has_body {
        builder = builder.body(upload(body, target.limit, oversized.clone()));
    }
    let sent = builder.send().await;
    if oversized.load(Ordering::Acquire) {
        return fail(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let upstream = match sent {
        Ok(res) => res,
        Err(e) if e.is_timeout() => return fail(StatusCode::GATEWAY_TIMEOUT),
        Err(_) => return fail(StatusCode::BAD_GATEWAY),
    };
    let status = upstream.status();
    if !admin && status.is_redirection() && status != StatusCode::NOT_MODIFIED {
        return fail(StatusCode::BAD_GATEWAY);
    }
    let mut headers = upstream.headers().clone();
    sanitize(&mut headers, true, admin, true);
    // No spawned copying task: a dropped downstream body drops reqwest's body
    // immediately. Backpressure flows all the way to the upstream SSE socket.
    let stream = upstream.bytes_stream().inspect(move |_| {
        let _ = &active;
    });
    let mut res = Response::new(Body::from_stream(stream));
    *res.status_mut() = status;
    *res.headers_mut() = headers;
    res
}

pub(crate) async fn read_bounded(mut res: reqwest::Response, limit: usize) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.ok()? {
        if chunk.len() > limit - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    Some(body)
}
