//! A device polls its own preference over the same pinned connection used
//! for catalogs. No local path, application credential or config is uploaded.
use super::*;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

pub fn portal_url(p: &Profile) -> String {
    format!("http://127.0.0.1:{}/opencodex/", p.port)
}

pub fn authorize_browser(p: &Profile, code: &str) -> Result<()> {
    let compact = Zeroizing::new(code.trim().replace(['-', ' '], "").to_ascii_uppercase());
    ensure!(
        compact.len() == 10
            && compact
                .bytes()
                .all(|x| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&x)),
        "Invalid browser code"
    );
    let value = api(
        p,
        "codex/authorize",
        4096,
        Some(json!({"code":compact.as_str()})),
    )?;
    ensure!(value["approved"] == true, "Browser not approved");
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preference {
    revision: u64,
    // A null resets the model. A missing field is an invalid response.
    model: Value,
    #[serde(default = "default_auto")]
    automatic: bool,
    #[serde(default)]
    sync_now: bool,
}
fn default_auto() -> bool {
    true
}

#[derive(Debug, Serialize)]
pub struct SyncReport {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
    pub revision: u64,
}
impl SyncReport {
    fn error(revision: u64, e: &anyhow::Error) -> Self {
        let code = e
            .downcast_ref::<SyncIssue>()
            .map_or("sync", |issue| issue.0);
        let state = match code {
            "model"
            | "profile"
            | "profile_model"
            | "model_provider"
            | "profile_provider"
            | "model_catalog_json"
            | "profile_catalog"
            | "openai_base_url"
            | "compression"
            | "profile_compression"
            | "mcp_servers.caveman"
            | "managed_field"
            | "revision"
            | "concurrent_edit"
            | "active_changed" => "conflict",
            "unavailable" => "unavailable",
            _ => "error",
        };
        Self {
            state,
            reason: Some(code),
            revision,
        }
    }
    fn from_result(revision: u64, result: Result<&'static str>) -> Self {
        match result {
            Err(error) => Self::error(revision, &error),
            Ok(state) => Self {
                state,
                reason: None,
                revision,
            },
        }
    }
}

fn selection(pref: &Preference) -> Result<Option<&str>> {
    match &pref.model {
        Value::Null => Ok(None),
        Value::String(s) if pref.revision > 0 && caveman_transport::valid_model_slug(s) => {
            Ok(Some(s))
        }
        _ => Err(SyncIssue("unavailable").into()),
    }
}

fn update(
    p: &Profile,
    pref: &Preference,
    refresh: bool,
    explicit: bool,
    force: bool,
) -> Result<&'static str> {
    let model = selection(pref)?;
    let Some(current) = settings::current_revision(p)? else {
        return Ok("waiting");
    };
    if pref.revision < current && !force {
        return Err(SyncIssue("revision").into());
    }
    if !(explicit || pref.automatic || pref.sync_now && current != pref.revision) {
        return if current == pref.revision && settings::set_model(p, pref.revision, model)? {
            Ok("applied")
        } else {
            Ok("waiting")
        };
    }
    if refresh || current != pref.revision {
        if let Err(e) = sync_catalog(p, model) {
            if e.is::<SyncIssue>() {
                return Err(e);
            }
            if e.is::<std::io::Error>() {
                return Err(e.context(SyncIssue("catalog_write")));
            }
            return Err(e.context(SyncIssue("unavailable")));
        }
    }
    let applied = if force {
        settings::force_model(p, pref.revision, model)?
    } else {
        settings::set_model(p, pref.revision, model)?
    };
    Ok(if applied { "applied" } else { "waiting" })
}

/// Call from an ordinary thread, not a Tokio worker.
pub fn poll_models(p: &Profile, refresh: bool) -> Result<&'static str> {
    Ok(poll(p, refresh, false, false, None)?.state)
}
pub fn sync_now(p: &Profile) -> Result<&'static str> {
    Ok(sync_detailed(p)?.state)
}
pub fn sync_detailed(p: &Profile) -> Result<SyncReport> {
    poll(p, true, true, false, None)
}
/// Force applies only to this client and never changes the user's group policy.
pub fn force_sync(p: &Profile, expected: Option<(u64, Option<&str>)>) -> Result<SyncReport> {
    poll(p, true, true, true, expected)
}
fn preference(p: &Profile) -> Result<(Preference, bool)> {
    let (value, current) = match fetch(p, "codex/sync", 4096) {
        Ok(v) => (v, true),
        Err(e)
            if e.downcast_ref::<reqwest::Error>()
                .and_then(|e| e.status())
                .is_some_and(|s| matches!(s.as_u16(), 403..=405)) =>
        {
            (fetch(p, "codex/preference", 4096)?, false)
        }
        Err(e) => return Err(e),
    };
    Ok((serde_json::from_value(value)?, current))
}

fn diagnose(p: &Profile, pref: &Preference) -> SyncReport {
    let check = || -> Result<&'static str> {
        let model = selection(pref)?;
        Ok(if settings::check_model(p, pref.revision, model)? {
            "applied"
        } else {
            "waiting"
        })
    };
    SyncReport::from_result(pref.revision, check())
}
/// Read only: no sync, catalog replacement or status submission.
pub fn check_sync(p: &Profile) -> Result<SyncReport> {
    Ok(diagnose(p, &preference(p)?.0))
}
fn poll(
    p: &Profile,
    refresh: bool,
    explicit: bool,
    force: bool,
    expected: Option<(u64, Option<&str>)>,
) -> Result<SyncReport> {
    let (pref, current) = preference(p)?;
    if let Some((revision, model)) = expected {
        ensure!(
            pref.revision == revision && selection(&pref)? == model,
            "Model preference changed"
        );
    }
    let result = SyncReport::from_result(pref.revision, update(p, &pref, refresh, explicit, force));
    // Alpha.14 and earlier gateways accept only four states. Keep details
    // on the device and obtain them directly via the verified client.
    let state = if result.state == "error" {
        "conflict"
    } else {
        result.state
    };
    let platform = if cfg!(windows) { "windows" } else { "linux" };
    let mut report = json!({"revision":pref.revision,"state":state,"platform":platform});
    if current && state == "applied" {
        report["catalog"] = json!(saved_fingerprint(p).ok());
    }
    let reply = api(p, "codex/status", 4096, Some(report))?;
    ensure!(reply["received"] == true, "Status not accepted");
    Ok(result)
}

// The digest describes the behavior of the public model catalog, never a
// user's config, credential, or prompt. Ignore server timestamps and ordering.
fn fingerprint(v: &Value) -> Result<String> {
    let mut rows = std::collections::BTreeMap::new();
    for m in v["models"].as_array().context("Invalid catalog")? {
        let slug = m["slug"].as_str().context("Missing model ID")?;
        let shape = json!([
            m["visibility"],
            m["supported_in_api"],
            m["context_window"],
            m["max_context_window"],
            m["effective_context_window_percent"],
            m["default_reasoning_level"],
            m["supported_reasoning_levels"],
            m["display_name"]
        ]);
        ensure!(rows.insert(slug, shape).is_none(), "Duplicate model ID");
    }
    Ok(format!("{:x}", Sha256::digest(serde_json::to_vec(&rows)?)))
}
fn saved_fingerprint(p: &Profile) -> Result<String> {
    let path = root()?.join(format!("catalog-{}.json", p.name));
    let meta = fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && meta.len() <= 16 * 1024 * 1024,
        "Invalid catalog"
    );
    fingerprint(&serde_json::from_slice(&fs::read(path)?)?)
}

/// A control device sees only its own membership. Never project a stale
/// catalog or an offline device as applied, even when revisions match.
pub fn model_group(p: &Profile) -> Result<Value> {
    let v = diagnostic_catalog(p)?;
    let stamp = fingerprint(&v)?;
    let mut group = fetch(p, "codex/group", 512 * 1024)?;
    let mut rows = Vec::new();
    for m in v["models"].as_array().context("Invalid catalog")? {
        if matches!(m["visibility"].as_str(), Some("hide" | "hidden"))
            || m["supported_in_api"] == false
        {
            continue;
        }
        rows.push(
            json!({"slug":m["slug"],"context":m["context_window"].as_u64(),
            "effectivePercent":m["effective_context_window_percent"].as_u64().filter(|v|(1..=100).contains(v)),
            "autoCompact":m["auto_compact_token_limit"].as_u64().filter(|v|*v>0),
            "reasoning":m["default_reasoning_level"].as_str().filter(|s|
                s.len()<=24 && s.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'-'))}),
        );
    }
    let pref: Preference = serde_json::from_value(group["preference"].clone())?;
    for d in group["devices"].as_array_mut().context("Invalid group")? {
        if d["state"] == "applied" && d["catalog"] != stamp {
            d["state"] = json!(if d["catalog"].is_null() {
                "unverified"
            } else {
                "pending"
            });
        }
        if d["current"] == true {
            let check = diagnose(p, &pref);
            if let Some(reason) = check.reason {
                d["state"] = json!(check.state);
                d["reason"] = json!(reason);
            } else if check.state == "waiting" {
                d["state"] = json!("waiting");
                d["reason"] = json!("waiting");
            } else if d["state"] == "conflict"
                || (d["state"] == "applied" && saved_fingerprint(p).as_ref().ok() != Some(&stamp))
            {
                // A prior report may predate an upgrade or a local change.
                // Require a fresh report before claiming success.
                d["state"] = json!("pending");
                d["reason"] = json!("pending");
            }
        }
        if let Some(obj) = d.as_object_mut() {
            obj.remove("catalog");
        }
    }
    group["models"] = json!(rows);
    Ok(group)
}

pub fn save_model_group(
    p: &Profile,
    revision: u64,
    model: Option<&str>,
    automatic: bool,
    sync_now: bool,
) -> Result<u64> {
    ensure!(
        model.is_none_or(caveman_transport::valid_model_slug),
        "Invalid model ID"
    );
    ensure!(same_connection(p, &load()?), "Active connection changed");
    let reply = api(
        p,
        "codex/group",
        4096,
        Some(json!({
            "revision":revision,"model":model,"automatic":automatic,"sync_now":sync_now
        })),
    )?;
    let next = reply["revision"]
        .as_u64()
        .context("Missing model revision")?;
    ensure!(
        revision.checked_add(1) == Some(next)
            && reply["model"] == json!(model)
            && reply["automatic"] == automatic
            && reply["sync_now"] == sync_now,
        "Model selection was not confirmed"
    );
    Ok(next)
}

/// Dropping the sender wakes and terminates this profile's background worker.
/// Before any write, the settings lock verifies that this device is still active.
pub fn follow_models(p: Profile) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut refreshed = None::<Instant>;
        loop {
            let refresh = refreshed.is_none_or(|t| t.elapsed() >= Duration::from_secs(60));
            let result = poll_models(&p, refresh);
            let interval = match result {
                Ok("applied") => {
                    if refresh {
                        refreshed = Some(Instant::now());
                    }
                    10
                }
                Ok("waiting") => {
                    refreshed = None;
                    5
                }
                Ok(_) => {
                    refreshed = None;
                    10
                }
                Err(_) => 30,
            };
            match rx.recv_timeout(Duration::from_secs(interval)) {
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(()) => refreshed = None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_configuration_changes_even_with_same_slug() {
        let before =
            json!({"models":[{"slug":"local/x","context_window":128000},{"slug":"native"}]});
        let sorted = json!({"timestamp":23,"models":[{"slug":"native"},{"slug":"local/x","context_window":128000}]});
        assert_eq!(fingerprint(&before).unwrap(), fingerprint(&sorted).unwrap());
        for (key, value) in [
            ("context_window", json!(64000)),
            ("visibility", json!("hide")),
            ("supported_in_api", json!(false)),
            ("default_reasoning_level", json!("high")),
        ] {
            let mut next = before.clone();
            next["models"][0][key] = value;
            assert_ne!(fingerprint(&before).unwrap(), fingerprint(&next).unwrap());
        }
    }
}
