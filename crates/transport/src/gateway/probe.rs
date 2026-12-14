//! Short-lived capability created by the SSH owner for a cold setup.
//! Never added to the device database, and never admitted to admin, MCP,
//! browser authorization, remote enrollment or the settings APIs.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct Gate(tokio::sync::Mutex<Option<String>>);
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lease {
    created: u64,
    client: IpAddr,
    digest: String,
}

impl Gate {
    pub(super) async fn accept(
        &self,
        devices: &Path,
        from: IpAddr,
        key: &str,
        route: Route,
    ) -> bool {
        if !matches!(
            route,
            Route::Catalog | Route::Models | Route::Info | Route::Responses
        ) || !key.starts_with("cvcheck1_")
            || key.len() != 52
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            return false;
        }
        let Some(parent) = devices.parent() else {
            return false;
        };
        let path = parent.join("codex-probe.json");
        let mut used = self.0.lock().await;
        if !fs::symlink_metadata(&path)
            .await
            .is_ok_and(|m| m.is_file() && m.len() <= 1024)
        {
            return false;
        }
        let Ok(data) = fs::read(&path).await else {
            return false;
        };
        let Ok(lease) = serde_json::from_slice::<Lease>(&data) else {
            return false;
        };
        let Ok(now) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return false;
        };
        let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
        if now
            .as_secs()
            .checked_sub(lease.created)
            .is_none_or(|age| age >= 120)
            || lease.client != from
            || !bool::from(digest.as_bytes().ct_eq(lease.digest.as_bytes()))
        {
            return false;
        }
        if route == Route::Responses {
            if used.as_ref() == Some(&digest) {
                return false;
            }
            *used = Some(digest);
        }
        true
    }
}
