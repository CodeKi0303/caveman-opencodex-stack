use crate::{DEVICE_HEADER, Request, Response, fail, proxy};
use axum_core::body::Body;
use bytes::Bytes;
use http::{Method, StatusCode, header};
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, Write},
    path::PathBuf,
    time::Duration,
};
use tokio::{sync::Mutex, time::timeout};

const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;

#[derive(Deserialize)]
struct Document {
    models: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    slug: String,
    #[serde(rename = "display_name")]
    _display_name: String,
}

fn valid_catalog(bytes: &[u8]) -> bool {
    let Ok(doc) = serde_json::from_slice::<Document>(bytes) else {
        return false;
    };
    let mut seen = HashSet::new();
    !doc.models.is_empty()
        && doc
            .models
            .iter()
            .all(|m| !m.slug.is_empty() && seen.insert(&m.slug))
}

pub(crate) fn publish(path: PathBuf, data: Bytes) -> io::Result<()> {
    if std::fs::read(&path).is_ok_and(|old| old == data) {
        return Ok(());
    }
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&data)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

#[derive(Default)]
pub(crate) struct Catalog {
    // Coalesce reads that queued while a refresh was in progress. A later
    // conditional GET must refresh again, including after a failed refresh.
    snapshot: Mutex<(u64, Option<Bytes>)>,
    generation: std::sync::atomic::AtomicU64,
}

impl Catalog {
    async fn fetch(client: &Client, url: String, version: &str, path: PathBuf) -> Option<Bytes> {
        let res = client
            .get(url)
            .query(&[("client_version", version)])
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let bytes = Bytes::from(proxy::read_bounded(res, MAX_CATALOG_BYTES).await?);
        if !valid_catalog(&bytes) {
            return None;
        }
        let copy = bytes.clone();
        tokio::task::spawn_blocking(move || publish(path, copy))
            .await
            .ok()?
            .ok()?;
        Some(bytes)
    }

    pub(crate) async fn current(
        &self,
        client: &Client,
        url: String,
        version: &str,
        path: PathBuf,
    ) -> Option<Bytes> {
        use std::sync::atomic::Ordering;
        let generation = self.generation.load(Ordering::Acquire);
        let mut snapshot = self.snapshot.lock().await;
        if snapshot.0 == generation {
            snapshot.1 = timeout(
                Duration::from_secs(15),
                Self::fetch(client, url, version, path),
            )
            .await
            .ok()
            .flatten();
            snapshot.0 = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        }
        snapshot.1.clone()
    }

    pub(crate) async fn get(
        &self,
        req: Request,
        client: &Client,
        url: String,
        version: &str,
        path: PathBuf,
    ) -> Response {
        let Some(bytes) = self.current(client, url, version, path).await else {
            return fail(StatusCode::SERVICE_UNAVAILABLE);
        };
        let tag = format!("\"{:x}\"", Sha256::digest(&bytes));
        let matches = req
            .headers()
            .get_all(header::IF_NONE_MATCH)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .any(|s| s == "*" || s.strip_prefix("W/").unwrap_or(s) == tag);
        let mut res = http::Response::builder()
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::ETAG, tag)
            .header(header::CACHE_CONTROL, "private, no-cache")
            .header(header::VARY, DEVICE_HEADER);
        if matches {
            return res
                .status(StatusCode::NOT_MODIFIED)
                .body(Body::empty())
                .unwrap();
        }
        res = res.header(header::CONTENT_LENGTH, bytes.len());
        res.body(if req.method() == Method::HEAD {
            Body::empty()
        } else {
            Body::from(bytes)
        })
        .unwrap()
    }
}
