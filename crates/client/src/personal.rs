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

fn update(p: &Profile, pref: &Preference, refresh: bool, explicit: bool) -> Result<&'static str> {
    let model = match &pref.model {
        Value::Null => None,
        Value::String(s) if pref.revision > 0 && caveman_transport::valid_model_slug(s) => {
            Some(s.as_str())
        }
        _ => return Ok("unavailable"),
    };
    let Some(current) = settings::current_revision(p)? else {
        return Ok("waiting");
    };
    if pref.revision < current {
        return Ok("conflict");
    }
    if !(explicit || pref.automatic || pref.sync_now && current != pref.revision) {
        return if current == pref.revision && settings::set_model(p, pref.revision, model)? {
            Ok("applied")
        } else {
            Ok("waiting")
        };
    }
    if (refresh || current != pref.revision) && sync_catalog(p, model).is_err() {
        return Ok("unavailable");
    }
    Ok(if settings::set_model(p, pref.revision, model)? {
        "applied"
    } else {
        "waiting"
    })
}

/// Call from an ordinary thread, not a Tokio worker.
pub fn poll_models(p: &Profile, refresh: bool) -> Result<&'static str> {
    poll(p, refresh, false)
}

pub fn sync_now(p: &Profile) -> Result<&'static str> {
    poll(p, true, true)
}

fn poll(p: &Profile, refresh: bool, explicit: bool) -> Result<&'static str> {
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
    let pref: Preference = serde_json::from_value(value)?;
    let state = update(p, &pref, refresh, explicit).unwrap_or("conflict");
    let platform = if cfg!(windows) { "windows" } else { "linux" };
    let mut report = json!({"revision":pref.revision,"state":state,"platform":platform});
    if current && state == "applied" {
        report["catalog"] = json!(saved_fingerprint(p).ok());
    }
    let reply = api(p, "codex/status", 4096, Some(report))?;
    ensure!(reply["received"] == true, "Status not accepted");
    Ok(state)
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
    for d in group["devices"].as_array_mut().context("Invalid group")? {
        if d["state"] == "applied" && d["catalog"] != stamp {
            d["state"] = json!(if d["catalog"].is_null() {
                "unverified"
            } else {
                "pending"
            });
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
