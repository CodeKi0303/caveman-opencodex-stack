//! The browser only receives a short-lived web session. The local bridge
//! forwards a fixed set of web requests over the pinned TLS connection. It
//! never attaches its device credentials or forwards browser cookies.
use crate::{Request, Response, fail, proxy, single};
use axum_core::body::Body;
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, StatusCode, header};
use reqwest::Client;
use std::time::Duration;
use tokio::time::timeout;

pub(crate) const SESSION: &str = "x-caveman-session";
const LIMIT: usize = 2048;

pub(crate) fn is_portal(req: &Request) -> bool {
    let path = req.uri().path();
    path == "/opencodex" || path.starts_with("/opencodex/")
}

pub(crate) fn simple(req: &Request) -> Result<(), StatusCode> {
    if req.uri().authority().is_some()
        || req.uri().scheme().is_some()
        || req.uri().query().is_some()
        || req.headers().contains_key(header::UPGRADE)
        || req.headers().contains_key(header::CONTENT_ENCODING)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok(())
}

pub(crate) fn check(req: &Request, scheme: &str) -> Result<Option<Response>, StatusCode> {
    simple(req)?;
    let headers = req.headers();
    let host = single(headers, "host").ok_or(StatusCode::FORBIDDEN)?;
    let expected = format!("{scheme}://{host}");
    if (headers.contains_key(header::ORIGIN) || *req.method() == Method::POST)
        && single(headers, "origin") != Some(&expected)
    {
        return Err(StatusCode::FORBIDDEN);
    }
    if headers.contains_key("sec-fetch-site")
        && !matches!(
            single(headers, "sec-fetch-site"),
            Some("none" | "same-origin")
        )
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let (mime, source) = match (req.method(), req.uri().path()) {
        (&Method::GET, "/opencodex" | "/opencodex/") => {
            ("text/html", include_str!("web/index.html"))
        }
        (&Method::GET, "/opencodex/app.css") => ("text/css", include_str!("web/app.css")),
        (&Method::GET, "/opencodex/app.js") => ("text/javascript", include_str!("web/app.js")),
        (&Method::GET, "/opencodex/me" | "/opencodex/models")
        | (&Method::POST, "/opencodex/start" | "/opencodex/save" | "/opencodex/logout") => {
            if single(headers, "x-caveman-portal") != Some("1") {
                return Err(StatusCode::FORBIDDEN);
            }
            return Ok(None);
        }
        _ => return Err(StatusCode::NOT_FOUND),
    };
    Ok(Some(http::Response::builder()
        .header(header::CONTENT_TYPE,format!("{mime}; charset=utf-8"))
        .header(header::CACHE_CONTROL,"no-store")
        .header("referrer-policy", "no-referrer")
        .header("x-frame-options","DENY")
        .header("x-content-type-options","nosniff")
        .header("cross-origin-resource-policy","same-origin")
        .header("content-security-policy","default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'; object-src 'none'")
        .body(Body::from(source)).unwrap()))
}

pub(crate) async fn body(req: Request) -> Result<Bytes, StatusCode> {
    if single(req.headers(), "content-type") != Some("application/json") {
        return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
    let mut stream = req.into_body().into_data_stream();
    timeout(Duration::from_secs(5), async move {
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
            if bytes.len() + chunk.len() > LIMIT {
                return Err(StatusCode::PAYLOAD_TOO_LARGE);
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes.into())
    })
    .await
    .map_err(|_| StatusCode::REQUEST_TIMEOUT)?
}

pub(crate) async fn relay(req: Request, client: &Client, origin: &str) -> Response {
    match check(&req, "http") {
        Ok(Some(res)) => return res,
        Ok(None) => {}
        Err(e) => return fail(e),
    }
    let mut out = client
        .request(
            req.method().clone(),
            format!("{origin}{}", req.uri().path()),
        )
        .timeout(Duration::from_secs(22))
        .header("x-caveman-portal", "1")
        .header(header::ORIGIN, origin);
    if let Some(session) = single(req.headers(), SESSION) {
        let Ok(mut secret) = http::HeaderValue::from_str(session) else {
            return fail(StatusCode::BAD_REQUEST);
        };
        secret.set_sensitive(true);
        out = out.header(SESSION, secret);
    }
    if req.method() == Method::POST {
        let data = match body(req).await {
            Ok(b) => b,
            Err(e) => return fail(e),
        };
        out = out
            .header(header::CONTENT_TYPE, "application/json")
            .body(data);
    }
    let Ok(res) = out.send().await else {
        return fail(StatusCode::BAD_GATEWAY);
    };
    let status = res.status();
    if !status.is_success() {
        return fail(status);
    }
    let Some(data) = proxy::read_bounded(res, 2 * 1024 * 1024).await else {
        return fail(StatusCode::BAD_GATEWAY);
    };
    http::Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-content-type-options", "nosniff")
        .body(Body::from(data))
        .unwrap()
}
