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
}

fn update(p: &Profile, pref: &Preference, refresh: bool) -> Result<&'static str> {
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
    let pref: Preference = serde_json::from_value(fetch(p, "codex/preference", 4096)?)?;
    let state = update(p, &pref, refresh).unwrap_or("conflict");
    let platform = if cfg!(windows) { "windows" } else { "linux" };
    let reply = api(
        p,
        "codex/status",
        4096,
        Some(json!({"revision":pref.revision,"state":state,"platform":platform})),
    )?;
    ensure!(reply["received"] == true, "Status not accepted");
    Ok(state)
}

/// Dropping the sender wakes and terminates this profile's background worker.
/// Before any write, the settings lock verifies that this device is still active.
pub fn follow_models(p: Profile) -> mpsc::Sender<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut refreshed = None::<Instant>;
        loop {
            let refresh = refreshed.is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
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
