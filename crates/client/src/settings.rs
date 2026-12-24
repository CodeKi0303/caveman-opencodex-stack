use super::*;
const MAX_MANAGED_BYTES: usize = 4 * 1024 * 1024;
use toml_edit::{DocumentMut, Item, Table, value};

#[derive(Serialize, Deserialize)]
struct Change {
    path: PathBuf,
    before: Option<String>,
    after: String,
    keys: Vec<Vec<String>>,
    toml: bool,
    #[serde(default)]
    revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<Pending>,
}

/// The journal is written before config.toml. On recovery, commit the new
/// shadow only if the intended bytes actually reached the settings file.
#[derive(Serialize, Deserialize)]
struct Pending {
    live_hash: String,
    after: String,
    keys: Vec<Vec<String>>,
    revision: u64,
}
const DESKTOP_ID: &str = "7adfa560-ec64-41cb-9fcc-60d115aaf716";
fn contents(p: &Path) -> Result<Option<String>> {
    ensure!(!p.is_symlink(), "Refusing to edit a linked settings file");
    if !p.try_exists()? {
        return Ok(None);
    }
    ensure!(
        p.is_file() && p.metadata()?.len() <= 4 * 1024 * 1024,
        "Invalid settings file"
    );
    Ok(Some(fs::read_to_string(p)?))
}
fn toml(s: &str) -> Result<DocumentMut> {
    s.parse()
        .map_err(|_| anyhow::anyhow!("Cannot parse Codex settings"))
}
fn object(s: Option<&str>) -> Result<Value> {
    let v: Value = serde_json::from_str(s.unwrap_or("{}").trim_start_matches('\u{feff}'))
        .map_err(|_| anyhow::anyhow!("Cannot parse Claude settings"))?;
    ensure!(v.is_object(), "Expected a JSON object");
    Ok(v)
}
fn get<'a>(t: &'a Item, path: &[String]) -> Option<&'a Item> {
    path.iter().try_fold(t, |v, k| v.get(k.as_str()))
}
fn put(t: &mut Item, keys: &[String], v: Option<Item>) -> Result<()> {
    let (last, prefix) = keys.split_last().context("Empty path")?;
    let mut target = t;
    for k in prefix {
        let tab = target
            .as_table_like_mut()
            .context("Incompatible TOML table")?;
        if !tab.contains_key(k) {
            if v.is_none() {
                return Ok(());
            }
            let mut table = Table::new();
            table.set_implicit(true);
            tab.insert(k, Item::Table(table));
        }
        target = tab.get_mut(k).context("Invalid TOML")?;
    }
    let tab = target.as_table_like_mut().context("Expected a table")?;
    if let Some(value) = v {
        tab.insert(last, value);
    } else {
        tab.remove(last);
    }
    Ok(())
}
fn codex(p: &Profile, path: PathBuf, cat: &Path) -> Result<Change> {
    let before = contents(&path)?;
    let mut doc = toml(before.as_deref().unwrap_or(""))?;
    let mut changes = vec![];
    let base = format!("http://127.0.0.1:{}", p.port);
    let profile = doc.get("profile").and_then(Item::as_str).map(str::to_owned);
    let mut set = |fields: &[&str], v: Item| -> Result<()> {
        let key: Vec<_> = fields.iter().map(|x| x.to_string()).collect();
        put(doc.as_item_mut(), &key, Some(v))?;
        changes.push(key);
        Ok(())
    };
    set(&["model_provider"], value("openai"))?;
    set(&["openai_base_url"], value(format!("{base}/v1")))?;
    set(&["features", "enable_request_compression"], value(false))?;
    if let Some(profile) = &profile {
        set(&["profiles", profile, "model_provider"], value("openai"))?;
        set(
            &[
                "profiles",
                profile,
                "features",
                "enable_request_compression",
            ],
            value(false),
        )?;
    }
    if cat.is_file() {
        let here = cat.to_string_lossy().replace('\\', "/");
        set(&["model_catalog_json"], value(here.clone()))?;
        if let Some(profile) = &profile {
            set(&["profiles", profile, "model_catalog_json"], value(here))?;
        }
    }
    let mut mcp = Table::new();
    mcp.insert("url", value(format!("{base}/mcp")));
    mcp.insert("enabled", value(true));
    let mut headers = Table::new();
    headers.insert("x-caveman-local-token", value(&p.local_key));
    mcp.insert("http_headers", Item::Table(headers));
    set(&["mcp_servers", "caveman"], Item::Table(mcp))?;
    let after = doc.to_string();
    toml(&after)?;
    Ok(Change {
        path,
        before,
        after,
        keys: changes,
        toml: true,
        revision: 0,
        pending: None,
    })
}
fn json_patch(path: PathBuf, items: Vec<(Vec<&str>, Value)>) -> Result<Change> {
    let before = contents(&path)?;
    let mut doc = object(before.as_deref())?;
    let mut keys = vec![];
    for (key, value) in items {
        let mut node = &mut doc;
        for segment in &key[..key.len() - 1] {
            node = node
                .as_object_mut()
                .context("Unexpected settings type")?
                .entry(segment.to_string())
                .or_insert(json!({}));
        }
        let object = node.as_object_mut().context("Invalid settings type")?;
        let last = key.last().context("Missing JSON field")?;
        if value.is_null() {
            object.remove(*last);
        } else {
            object.insert(last.to_string(), value);
        }
        keys.push(key.iter().map(|s| s.to_string()).collect());
    }
    Ok(Change {
        path,
        before,
        after: serde_json::to_string_pretty(&doc)?,
        keys,
        toml: false,
        revision: 0,
        pending: None,
    })
}
fn desktop(dir: &Path, p: &Profile) -> Result<Vec<Change>> {
    let meta = dir.join("_meta.json");
    let original = contents(&meta)?;
    let v = object(original.as_deref())?;
    let mut entries = if let Some(e) = v.get("entries") {
        e.as_array()
            .context("Invalid Claude profile library")?
            .clone()
    } else {
        vec![]
    };
    let file = dir.join(format!("{DESKTOP_ID}.json"));
    ensure!(
        !entries.iter().any(|row| row["id"] == DESKTOP_ID) && !file.try_exists()?,
        "A managed Claude profile already exists. Restore it first."
    );
    entries.push(json!({"id":DESKTOP_ID,"name":"Caveman"}));
    Ok(vec![
        json_patch(
            file,
            vec![
                (vec!["inferenceProvider"], json!("gateway")),
                (vec!["inferenceCredentialKind"], json!("static")),
                (
                    vec!["inferenceGatewayBaseUrl"],
                    json!(format!("http://127.0.0.1:{}", p.port)),
                ),
                (vec!["inferenceGatewayApiKey"], json!(p.local_key)),
                (vec!["modelDiscoveryEnabled"], json!(true)),
            ],
        )?,
        json_patch(
            meta,
            vec![
                (vec!["entries"], Value::Array(entries)),
                (vec!["appliedId"], json!(DESKTOP_ID)),
            ],
        )?,
    ])
}
fn restored(change: &Change, current: Option<&str>) -> Result<Option<String>> {
    if current == change.before.as_deref() || current == Some(&change.after) {
        return Ok(change.before.clone());
    }
    let conflict = "Managed settings were changed outside Control Room. Nothing was overwritten.";
    let raw = current.context(conflict)?;
    if change.toml {
        let mut now = toml(raw)?;
        let old = toml(change.before.as_deref().unwrap_or(""))?;
        let new = toml(&change.after)?;
        for keys in &change.keys {
            let value_at = |d: &DocumentMut| get(d.as_item(), keys).map(Item::to_string);
            ensure!(
                value_at(&now) == value_at(&new) || value_at(&now) == value_at(&old),
                conflict
            );
            put(now.as_item_mut(), keys, get(old.as_item(), keys).cloned())?;
        }
        Ok(Some(now.to_string()))
    } else {
        let mut now = object(Some(raw))?;
        let old = object(change.before.as_deref())?;
        let new = object(Some(&change.after))?;
        for keys in &change.keys {
            let (last, pre) = keys.split_last().context("Invalid managed field")?;
            let (mut n, mut a, mut b) = (&mut now, &old, &new);
            for path in pre {
                n = n.get_mut(path).context(conflict)?;
                a = &a[path];
                b = &b[path];
            }
            let obj = n.as_object_mut().context(conflict)?;
            if last == "entries" && change.path.file_name().is_some_and(|f| f == "_meta.json") {
                let entries = obj
                    .get_mut(last)
                    .and_then(Value::as_array_mut)
                    .context(conflict)?;
                ensure!(
                    !entries
                        .iter()
                        .any(|r| r["id"] == DESKTOP_ID && r["name"] != "Caveman"),
                    conflict
                );
                entries.retain(|r| r["id"] != DESKTOP_ID);
                continue;
            }
            ensure!(
                obj.get(last) == a.get(last) || obj.get(last) == b.get(last),
                conflict
            );
            if let Some(value) = a.get(last) {
                obj.insert(last.clone(), value.clone());
            } else {
                obj.remove(last);
            }
        }
        Ok(Some(serde_json::to_string_pretty(&now)?))
    }
}
fn write(path: &Path, target: Option<&str>) -> Result<()> {
    if let Some(v) = target {
        atomic(path, v.as_bytes())?
    } else if path.try_exists()? {
        fs::remove_file(path)?;
    }
    Ok(())
}
fn journal() -> Result<PathBuf> {
    Ok(root()?.join("managed.json"))
}
fn write_journal(records: &[Change]) -> Result<()> {
    let backup = Zeroizing::new(serde_json::to_vec(records)?);
    ensure!(
        backup.len() <= MAX_MANAGED_BYTES,
        "Settings backup is too large. No application was modified."
    );
    atomic(&journal()?, &backup)
}
fn recover(c: &mut Change, live: &str) {
    if let Some(pending) = c.pending.take()
        && mac(live.as_bytes()) == pending.live_hash
    {
        c.after = pending.after;
        c.keys = pending.keys;
        c.revision = pending.revision;
    }
}
fn records() -> Result<Vec<Change>> {
    let mut records: Vec<Change> = read_value(&journal()?)?;
    let mut changed = false;
    for c in &mut records {
        if c.pending.is_some() {
            recover(c, &contents(&c.path)?.context("Missing managed settings")?);
            changed = true;
        }
    }
    if changed {
        write_journal(&records)?;
    }
    Ok(records)
}
pub fn is_applied() -> Result<bool> {
    Ok(journal()?.try_exists()?)
}
/// Preserve the original app selection when a profile switch fails.
pub fn managed_codex_only() -> Result<bool> {
    let _guard = lock(&root()?)?;
    if !is_applied()? {
        return Ok(false);
    }
    let active = records()?;
    Ok(!active.is_empty() && active.iter().all(|record| record.toml))
}
pub fn restore() -> Result<()> {
    let _guard = lock(&root()?)?;
    if !is_applied()? {
        return Ok(());
    }
    let records = records()?;
    let plan = records
        .iter()
        .rev()
        .map(|c| {
            let before = contents(&c.path)?;
            let target = restored(c, before.as_deref())?;
            Ok((&c.path, before, target))
        })
        .collect::<Result<Vec<_>>>()?;
    for (p, original, target) in plan {
        ensure!(contents(p)? == original, "Settings changed during restore");
        write(p, target.as_deref())?;
    }
    fs::remove_file(journal()?)?;
    Ok(())
}
fn command_exists(name: &str) -> bool {
    env::var_os("PATH").is_some_and(|p| {
        env::split_paths(&p).any(|d| {
            d.is_absolute()
                && ["", ".cmd", ".exe"]
                    .iter()
                    .any(|s| d.join(format!("{name}{s}")).is_file())
        })
    })
}
pub fn apply(p: &Profile) -> Result<()> {
    install(p, false, false)
}
pub fn apply_codex(p: &Profile) -> Result<()> {
    install(p, true, true)
}
/// Hub device enrollment always configures Codex, including on a fresh PC.
/// Keep detected Claude apps in the same transaction and recovery journal.
#[cfg(windows)]
pub fn apply_codex_and_detected_claude(p: &Profile) -> Result<()> {
    install(p, false, true)
}
fn install(p: &Profile, codex_only: bool, require_codex: bool) -> Result<()> {
    let dir = root()?;
    let _guard = lock(&dir)?;
    ensure!(
        same_connection(&load()?, p),
        "Active profile changed before applying settings"
    );
    let mut changes = if is_applied()? { records()? } else { vec![] };
    let has_codex = changes.iter().any(|c| c.toml);
    let has_claude = changes.iter().any(|c| !c.toml);
    // Check the managed keys and allow unrelated edits. A missing key or an
    // interrupted write must never be reported as a successful application.
    for change in &changes {
        let live = contents(&change.path)?;
        let ok = if change.toml {
            let actual = toml(live.as_deref().unwrap_or_default())?;
            let expected = toml(&change.after)?;
            change.keys.iter().all(|path| {
                get(actual.as_item(), path).map(Item::to_string)
                    == get(expected.as_item(), path).map(Item::to_string)
            })
        } else {
            live.as_deref() == Some(change.after.as_str()) || codex_only
        };
        ensure!(
            ok,
            "Application settings changed. Restore before reapplying."
        );
    }
    if codex_only && has_claude {
        ensure!(
            has_codex,
            "Restore the active connection before adding Codex"
        );
        let plan = changes
            .iter()
            .rev()
            .filter(|c| !c.toml)
            .map(|c| {
                let live = contents(&c.path)?;
                let original = restored(c, live.as_deref())?;
                Ok((&c.path, live, original))
            })
            .collect::<Result<Vec<_>>>()?;
        for (path, live, original) in plan {
            ensure!(contents(path)? == live, "Claude settings changed");
            write(path, original.as_deref())?;
            ensure!(contents(path)? == original, "Could not restore Claude");
        }
        changes.retain(|c| c.toml);
        write_journal(&changes)?;
        return Ok(());
    }
    let prior = changes.len();
    let cat = dir.join(format!("catalog-{}.json", p.name));
    let codex_home = codex_dir()?;
    if !has_codex && (require_codex || codex_home.is_dir() || command_exists("codex")) {
        changes.push(codex(p, codex_home.join("config.toml"), &cat)?);
    }
    if !codex_only && !has_claude {
        let claude_home = env::var_os("CLAUDE_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or(home()?.join(".claude"));
        ensure!(claude_home.is_absolute(), "Invalid Claude home");
        if claude_home.is_dir() || command_exists("claude") {
            changes.push(json_patch(
                claude_home.join("settings.json"),
                vec![
                    (
                        vec!["env", "ANTHROPIC_BASE_URL"],
                        json!(format!("http://127.0.0.1:{}", p.port)),
                    ),
                    (vec!["env", "ANTHROPIC_AUTH_TOKEN"], json!(p.local_key)),
                    (vec!["env", "ANTHROPIC_API_KEY"], Value::Null),
                ],
            )?);
        }
        if cfg!(windows) {
            let local = PathBuf::from(env::var_os("LOCALAPPDATA").context("LOCALAPPDATA missing")?);
            let roaming = PathBuf::from(env::var_os("APPDATA").context("APPDATA missing")?);
            let data = env::var_os("CLAUDE_USER_DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or(local.join("Claude-3p"));
            if data.is_dir()
                || roaming.join("Claude").is_dir()
                || local.join("AnthropicClaude").is_dir()
            {
                changes.extend(desktop(&data.join("configLibrary"), p)?);
            }
        }
    }
    ensure!(
        !changes.is_empty(),
        "No installed client detected. Open the app once before connecting."
    );
    if changes.len() == prior {
        return Ok(());
    }
    // Write the recovery journal first, even if the process exits mid-install.
    write_journal(&changes)?;
    for c in &changes[prior..] {
        ensure!(
            contents(&c.path)? == c.before,
            "Settings changed during operation"
        );
        if let Err(e) = write(&c.path, Some(&c.after)).and_then(|_| {
            ensure!(
                contents(&c.path)?.as_deref() == Some(c.after.as_str()),
                "Application did not retain settings"
            );
            Ok(())
        }) {
            // An extension must not undo the original working Codex setup.
            for added in changes[prior..].iter().rev() {
                let live = contents(&added.path)?;
                let original = restored(added, live.as_deref())?;
                if original != live {
                    write(&added.path, original.as_deref())?;
                }
            }
            if prior == 0 {
                fs::remove_file(journal()?)?
            } else {
                write_journal(&changes[..prior])?
            }
            return Err(e);
        }
    }
    Ok(())
}
fn codex_dir() -> Result<PathBuf> {
    let dir = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or(home()?.join(".codex"));
    ensure!(dir.is_absolute(), "Invalid Codex home");
    Ok(dir)
}
pub(super) fn selected_model() -> Option<String> {
    let contents = Zeroizing::new(contents(&codex_dir().ok()?.join("config.toml")).ok()??);
    let config = toml(&contents).ok()?;
    let active = config
        .get("profile")
        .and_then(Item::as_str)
        .and_then(|key| config.get("profiles")?.get(key)?.get("model")?.as_str());
    active
        .or_else(|| config.get("model")?.as_str())
        .filter(|s| caveman_transport::valid_model_slug(s))
        .map(str::to_owned)
}
fn same(p: &Profile) -> Result<()> {
    ensure!(same_connection(p, &load()?), "Active device changed");
    Ok(())
}
pub(super) fn current_revision(p: &Profile) -> Result<Option<u64>> {
    let _guard = lock(&root()?)?;
    if !is_applied()? {
        return Ok(None);
    }
    same(p)?;
    let path = codex_dir()?.join("config.toml");
    Ok(records()?
        .into_iter()
        .find(|c| c.toml && c.path == path)
        .map(|c| c.revision))
}
fn model_keys(doc: &DocumentMut) -> Vec<Vec<String>> {
    let mut keys = vec![vec!["model".into()]];
    if let Some(profile) = doc.get("profile").and_then(Item::as_str) {
        keys.push(vec!["profiles".into(), profile.to_owned(), "model".into()]);
    }
    keys
}
fn plan_model(
    c: &mut Change,
    live: &str,
    revision: u64,
    model: Option<&str>,
) -> Result<Option<String>> {
    let conflict = "Local Codex settings changed. Review them before reconnecting.";
    ensure!(revision >= c.revision, "Refusing an older model preference");
    let mut shadow = toml(&c.after)?;
    let mut now = toml(live)?;
    let before = toml(c.before.as_deref().unwrap_or(""))?;
    let keys = model_keys(&shadow);
    ensure!(keys == model_keys(&now), conflict);
    for path in c.keys.iter().chain(&keys) {
        let at = |d: &DocumentMut| get(d.as_item(), path).map(Item::to_string);
        ensure!(at(&shadow) == at(&now), conflict);
    }
    if revision == c.revision {
        if let Some(slug) = model {
            ensure!(
                keys.iter()
                    .all(|path| get(shadow.as_item(), path).and_then(Item::as_str) == Some(slug)),
                conflict
            );
        } else {
            ensure!(!keys.iter().any(|path| c.keys.contains(path)), conflict);
        }
        return Ok(None);
    }
    let mut tracked = c.keys.clone();
    for path in keys {
        let target = match model {
            Some(slug) => {
                ensure!(caveman_transport::valid_model_slug(slug), "Invalid model");
                if !tracked.contains(&path) {
                    tracked.push(path.clone());
                }
                Some(value(slug))
            }
            None => {
                tracked.retain(|key| key != &path);
                get(before.as_item(), &path).cloned()
            }
        };
        put(shadow.as_item_mut(), &path, target.clone())?;
        put(now.as_item_mut(), &path, target)?;
    }
    let result = now.to_string();
    toml(&result)?;
    // Never absorb unrelated edits into the managed shadow, so restoration
    // can preserve new settings that came from the user or another app.
    c.pending = Some(Pending {
        live_hash: mac(result.as_bytes()),
        after: shadow.to_string(),
        keys: tracked,
        revision,
    });
    Ok(Some(result))
}
pub(super) fn set_model(p: &Profile, revision: u64, model: Option<&str>) -> Result<bool> {
    let _guard = lock(&root()?)?;
    same(p)?;
    if !is_applied()? {
        return Ok(false);
    }
    let path = codex_dir()?.join("config.toml");
    let mut changes = records()?;
    let Some(i) = changes.iter().position(|c| c.toml && c.path == path) else {
        return Ok(false);
    };
    let live = contents(&path)?.context("Missing managed settings")?;
    if let Some(next) = plan_model(&mut changes[i], &live, revision, model)? {
        write_journal(&changes)?;
        ensure!(
            contents(&path)?.as_deref() == Some(live.as_str()),
            "Concurrent edit"
        );
        if live != next {
            write(&path, Some(&next))?;
        }
        recover(&mut changes[i], &next);
        write_journal(&changes)?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Profile {
        Profile {
            name: "pc".into(),
            url: String::new(),
            key: "remote-secret".into(),
            ca_pem: String::new(),
            mode: "server".into(),
            port: 18788,
            compression: true,
            local_key: token(),
            admin_key: None,
            admin_port: None,
        }
    }
    #[test]
    fn preserves_unrelated_and_refuses_conflict() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("config.toml");
        fs::write(&path,"# keep\nmodel = 'old'\nopenai_base_url = 'https://example.org/v1'\n[mcp_servers.other]\ncommand = 'ok'\n").unwrap();
        let c = codex(&fixture(), path, d.path()).unwrap();
        assert!(!c.after.contains("remote-secret"));
        let now = c.after.replace("'old'", "'new'");
        let result = restored(&c, Some(&now)).unwrap().unwrap();
        assert!(
            result.contains("'new'")
                && result.contains("example.org")
                && result.contains("command = 'ok'")
                && !result.contains("127.0.0.1")
        );
        assert!(restored(&c, Some(&c.after.replace("18788", "19999"))).is_err());
        assert_eq!(restored(&c, Some(&c.after)).unwrap(), c.before);
    }
    #[test]
    fn model_changes_are_narrow_reversible_and_crash_safe() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("config.toml");
        let before = "profile='work'\nmodel='before'\n[profiles.work]\nmodel='old'\n[profiles.personal]\nmodel='keep'\n";
        fs::write(&path, before)?;
        let mut c = codex(&fixture(), path, tmp.path())?;
        let current = format!("{}[custom]\nsaved = true\n", c.after);
        let mut target = plan_model(&mut c, &current, 1, Some("trial/one"))?.unwrap();
        let mut interrupted: Change = serde_json::from_slice(&serde_json::to_vec(&c)?)?;
        recover(&mut interrupted, &current);
        assert!(interrupted.revision == 0 && interrupted.pending.is_none());
        recover(&mut c, &target);
        assert!(c.revision == 1 && c.pending.is_none());
        assert!(plan_model(&mut c, &target, 1, Some("trial/one"))?.is_none());
        assert!(plan_model(&mut c, &target, 0, None).is_err());
        let doc = toml(&target)?;
        assert!(doc["model"].as_str() == Some("trial/one"));
        assert!(doc["profiles"]["work"]["model"].as_str() == Some("trial/one"));
        assert!(doc["profiles"]["personal"]["model"].as_str() == Some("keep"));
        assert!(
            plan_model(
                &mut c,
                &target.replace("trial/one", "manual"),
                2,
                Some("trial/two")
            )
            .is_err()
        );
        assert!(
            plan_model(
                &mut c,
                &target.replace("18788", "19876"),
                2,
                Some("trial/two")
            )
            .is_err()
        );
        assert!(plan_model(&mut c, &target, 2, Some("model\n[bad]")).is_err());
        target = plan_model(&mut c, &target, 2, Some("trial/two"))?.unwrap();
        recover(&mut c, &target);
        let full_restore = restored(&c, Some(&target))?.unwrap();
        assert!(full_restore.contains("saved = true") && !full_restore.contains("127.0.0.1"));
        target = plan_model(&mut c, &target, 3, None)?.unwrap();
        recover(&mut c, &target);
        let reset = toml(&target)?;
        assert!(reset["model"].as_str() == Some("before"));
        assert!(reset["profiles"]["work"]["model"].as_str() == Some("old"));
        assert!(reset["custom"]["saved"].as_bool() == Some(true));
        assert!(reset["openai_base_url"].as_str() == Some("http://127.0.0.1:18788/v1"));
        Ok(())
    }
    #[test]
    fn fresh_codex_profile_can_remove_a_synced_model() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut c = codex(&fixture(), tmp.path().join("config.toml"), tmp.path())?;
        let live = c.after.clone();
        let first = plan_model(&mut c, &live, 3, Some("winlab/demo"))?.unwrap();
        recover(&mut c, &first);
        let second = plan_model(&mut c, &first, 4, None)?.unwrap();
        recover(&mut c, &second);
        assert!(toml(&second)?.get("model").is_none());
        assert!(restored(&c, Some(&second))?.is_none());
        Ok(())
    }
    #[test]
    fn preserve_added_claude_entries() {
        let tmp = tempfile::tempdir().unwrap();
        let c = desktop(tmp.path(), &fixture()).unwrap();
        let mut current = object(Some(&c[1].after)).unwrap();
        current["entries"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"new"}));
        let restored = restored(&c[1], Some(&current.to_string()))
            .unwrap()
            .unwrap();
        assert_eq!(
            object(Some(&restored)).unwrap()["entries"],
            json!([{"id":"new"}])
        );
    }
}
