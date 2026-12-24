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
// Compare parsed values, never their serialized TOML. A formatter may change
// quoting, comments, the order of keys or the representation of a table.
fn equal_value(left: &toml_edit::Value, right: &toml_edit::Value) -> bool {
    use toml_edit::Value::*;
    match (left, right) {
        (String(a), String(b)) => a.value() == b.value(),
        (Integer(a), Integer(b)) => a.value() == b.value(),
        (Float(a), Float(b)) => {
            a.value() == b.value() || (a.value().is_nan() && b.value().is_nan())
        }
        (Boolean(a), Boolean(b)) => a.value() == b.value(),
        (Datetime(a), Datetime(b)) => a.value() == b.value(),
        (Array(a), Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| equal_value(x, y))
        }
        (InlineTable(a), InlineTable(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, x)| b.get(key).is_some_and(|y| equal_value(x, y)))
        }
        _ => false,
    }
}
fn equal_item(left: Option<&Item>, right: Option<&Item>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(Item::Value(a)), Some(Item::Value(b))) => equal_value(a, b),
        (Some(a), Some(b)) => match (a.clone().into_value(), b.clone().into_value()) {
            (Ok(a), Ok(b)) => equal_value(&a, &b),
            _ => false,
        },
        _ => false,
    }
}
fn equal_at(a: &DocumentMut, b: &DocumentMut, path: &[String]) -> bool {
    equal_item(get(a.as_item(), path), get(b.as_item(), path))
}
fn is_mcp(path: &[String]) -> bool {
    path == ["mcp_servers", "caveman"]
}
// Older journals track the entire table. Only these three leaves are
// written by the Hub; user timeouts, tool lists and extra headers are local.
fn managed_paths(path: &[String]) -> Vec<Vec<String>> {
    if !is_mcp(path) {
        return vec![path.to_vec()];
    }
    [
        &["url"][..],
        &["enabled"][..],
        &["http_headers", "x-caveman-local-token"][..],
    ]
    .iter()
    .map(|suffix| {
        let mut full = path.to_vec();
        full.extend(suffix.iter().map(|s| s.to_string()));
        full
    })
    .collect()
}
fn managed_equal(a: &DocumentMut, b: &DocumentMut, path: &[String]) -> bool {
    managed_paths(path).iter().all(|key| equal_at(a, b, key))
}
fn retain_extra_mcp(now: &DocumentMut, old: &mut DocumentMut, path: &[String]) -> Result<()> {
    let mut headers = path.to_vec();
    headers.push("http_headers".into());
    for prefix in [path, headers.as_slice()] {
        if let Some(table) = get(now.as_item(), prefix).and_then(Item::as_table_like) {
            for (key, item) in table.iter() {
                if (prefix.len() == 2 && matches!(key, "url" | "enabled" | "http_headers"))
                    || (prefix.len() == 3 && key == "x-caveman-local-token")
                {
                    continue;
                }
                let mut full = prefix.to_vec();
                full.push(key.into());
                put(old.as_item_mut(), &full, Some(item.clone())).context(field_issue(path))?;
            }
        }
    }
    Ok(())
}
// Stable field identifiers only. Never put a value, token or user-supplied
// profile name in a status response.
fn field_issue(path: &[String]) -> SyncIssue {
    SyncIssue(match path {
        [s] if s == "model" => "model",
        [s] if s == "model_provider" => "model_provider",
        [s] if s == "model_catalog_json" => "model_catalog_json",
        [s] if s == "openai_base_url" => "openai_base_url",
        [a, b] if a == "features" && b == "enable_request_compression" => "compression",
        [a, b] if a == "mcp_servers" && b == "caveman" => "mcp_servers.caveman",
        [a, _, b] if a == "profiles" && b == "model" => "profile_model",
        [a, _, b] if a == "profiles" && b == "model_provider" => "profile_provider",
        [a, _, b] if a == "profiles" && b == "model_catalog_json" => "profile_catalog",
        [a, _, b, c] if a == "profiles" && b == "features" && c == "enable_request_compression" => {
            "profile_compression"
        }
        _ => "managed_field",
    })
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
    if let Some(mut value) = v {
        if let Some(existing) = tab.get_mut(last)
            && let (Some(old), Some(new)) = (existing.as_value(), value.as_value_mut())
        {
            // Replacing the key would strip leading comments. Also keep
            // the current value's spacing and trailing end-of-line comment.
            *new.decor_mut() = old.decor().clone();
            *existing = value;
        } else {
            tab.insert(last, value);
        }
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
        let mut old = toml(change.before.as_deref().unwrap_or(""))?;
        let new = toml(&change.after)?;
        for keys in &change.keys {
            ensure!(
                managed_equal(&now, &new, keys) || equal_at(&now, &old, keys),
                field_issue(keys)
            );
            if is_mcp(keys) && !equal_at(&now, &old, keys) {
                retain_extra_mcp(&now, &mut old, keys)?;
            }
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
    read_records(true)
}
fn read_records(commit_recovery: bool) -> Result<Vec<Change>> {
    let mut records: Vec<Change> = read_value(&journal()?)?;
    let mut changed = false;
    for c in &mut records {
        if c.pending.is_some() {
            recover(c, &contents(&c.path)?.context("Missing managed settings")?);
            changed = true;
        }
    }
    if changed && commit_recovery {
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
        if change.toml {
            let actual = toml(live.as_deref().unwrap_or_default())?;
            let expected = toml(&change.after)?;
            for path in &change.keys {
                ensure!(managed_equal(&actual, &expected, path), field_issue(path));
            }
        } else {
            ensure!(
                live.as_deref() == Some(change.after.as_str()) || codex_only,
                "Application settings changed. Restore before reapplying."
            );
        }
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
    ensure!(
        same_connection(p, &load().context(SyncIssue("active_changed"))?),
        SyncIssue("active_changed")
    );
    Ok(())
}
pub(super) fn current_revision(p: &Profile) -> Result<Option<u64>> {
    let dir = root().context(SyncIssue("lock"))?;
    let _guard = lock(&dir).context(SyncIssue("lock"))?;
    if !is_applied().context(SyncIssue("journal"))? {
        return Ok(None);
    }
    same(p)?;
    let path = codex_dir()
        .context(SyncIssue("config_read"))?
        .join("config.toml");
    Ok(records()
        .context(SyncIssue("journal"))?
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum SyncMode {
    Normal,
    Force,
    Check,
}

fn plan_model(
    c: &mut Change,
    live: &str,
    revision: u64,
    model: Option<&str>,
    mode: SyncMode,
) -> Result<Option<String>> {
    let force = mode == SyncMode::Force;
    ensure!(force || revision >= c.revision, SyncIssue("revision"));
    let mut shadow = toml(&c.after).context(SyncIssue("journal"))?;
    let mut now = toml(live).context(SyncIssue("config_parse"))?;
    let before = toml(c.before.as_deref().unwrap_or("")).context(SyncIssue("journal"))?;
    // A forced model change must not redirect a different Codex profile.
    ensure!(
        equal_item(shadow.get("profile"), now.get("profile")),
        SyncIssue("profile")
    );
    let mut keys = model_keys(&shadow);
    // With no Hub override there is no model to revert unless a previous
    // sync took ownership of the key. A device can keep its own default.
    if model.is_none() {
        keys.retain(|path| c.keys.contains(path));
    }
    for path in &c.keys {
        if managed_equal(&shadow, &now, path) {
            continue;
        }
        ensure!(force, field_issue(path));
        // The model is set from the Pod below. Other managed fields come
        // from the local connection journal, never from remote data.
        if !keys.contains(path) {
            ensure!(field_issue(path).0 != "managed_field", SyncIssue("journal"));
            for key in managed_paths(path) {
                if !equal_at(&shadow, &now, &key) {
                    put(
                        now.as_item_mut(),
                        &key,
                        get(shadow.as_item(), &key).cloned(),
                    )
                    .context(field_issue(path))?;
                }
            }
        }
    }
    if !force {
        for path in &keys {
            ensure!(equal_at(&shadow, &now, path), field_issue(path));
        }
        if revision == c.revision {
            let consistent = match model {
                Some(slug) => keys
                    .iter()
                    .all(|path| get(shadow.as_item(), path).and_then(Item::as_str) == Some(slug)),
                None => !keys.iter().any(|path| c.keys.contains(path)),
            };
            ensure!(consistent, SyncIssue("revision"));
            return Ok(None);
        }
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
        put(shadow.as_item_mut(), &path, target.clone()).context(SyncIssue("journal"))?;
        if !equal_item(get(now.as_item(), &path), target.as_ref()) {
            put(now.as_item_mut(), &path, target).context(field_issue(&path))?;
        }
    }
    let result = now.to_string();
    toml(&result).context(SyncIssue("config_parse"))?;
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

// Both files contain local secrets. Use the same private storage and atomic
// writes as the active journal. Retain a pair only when both writes succeed.
fn backup_model(dir: &Path, live: &str) -> Result<()> {
    let backups = dir.join("sync-backups");
    private_dir(&backups)?;
    let journal = Zeroizing::new(contents(&dir.join("managed.json"))?.context("Missing journal")?);
    let pair = tempfile::Builder::new()
        .prefix("sync-")
        .tempdir_in(&backups)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(pair.path(), fs::Permissions::from_mode(0o700))?;
    }
    atomic(&pair.path().join("config.toml"), live.as_bytes())?;
    atomic(&pair.path().join("managed.json"), journal.as_bytes())?;
    let _ = pair.keep();
    Ok(())
}

pub(super) fn set_model(p: &Profile, revision: u64, model: Option<&str>) -> Result<bool> {
    apply_model(p, revision, model, SyncMode::Normal)
}
pub(super) fn force_model(p: &Profile, revision: u64, model: Option<&str>) -> Result<bool> {
    apply_model(p, revision, model, SyncMode::Force)
}
/// Evaluate the same plan without committing a pending journal or writing
/// the configuration. False means unapplied or awaiting a newer revision.
pub(super) fn check_model(p: &Profile, revision: u64, model: Option<&str>) -> Result<bool> {
    apply_model(p, revision, model, SyncMode::Check)
}
fn apply_model(p: &Profile, revision: u64, model: Option<&str>, mode: SyncMode) -> Result<bool> {
    let dir = root().context(SyncIssue("lock"))?;
    let _guard = lock(&dir).context(SyncIssue("lock"))?;
    same(p)?;
    if !is_applied().context(SyncIssue("journal"))? {
        return Ok(false);
    }
    let path = codex_dir()
        .context(SyncIssue("config_read"))?
        .join("config.toml");
    let mut changes = read_records(mode != SyncMode::Check).context(SyncIssue("journal"))?;
    let Some(i) = changes.iter().position(|c| c.toml && c.path == path) else {
        return Ok(false);
    };
    let live = contents(&path)
        .context(SyncIssue("config_read"))?
        .context(SyncIssue("config_missing"))?;
    if let Some(next) = plan_model(&mut changes[i], &live, revision, model, mode)? {
        if mode == SyncMode::Check {
            return Ok(false);
        }
        if mode == SyncMode::Force {
            backup_model(&dir, &live).context(SyncIssue("backup"))?;
        }
        write_journal(&changes).context(SyncIssue("journal"))?;
        ensure!(
            contents(&path)
                .context(SyncIssue("config_read"))?
                .as_deref()
                == Some(live.as_str()),
            SyncIssue("concurrent_edit")
        );
        if live != next {
            write(&path, Some(&next)).context(SyncIssue("config_write"))?;
            ensure!(
                contents(&path)
                    .context(SyncIssue("config_read"))?
                    .as_deref()
                    == Some(next.as_str()),
                SyncIssue("concurrent_edit")
            );
        }
        recover(&mut changes[i], &next);
        write_journal(&changes).context(SyncIssue("journal"))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn plan_model(
        c: &mut Change,
        live: &str,
        revision: u64,
        model: Option<&str>,
    ) -> Result<Option<String>> {
        super::plan_model(c, live, revision, model, SyncMode::Normal)
    }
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
    fn parsed_equality_ignores_layout_not_type_or_array_order() -> Result<()> {
        let a = toml("x = { n = 1, list = [true, 'v'] } # one\n")?;
        let b = toml("[x]\nlist=[true,\"v\"]\nn = 0x1\n")?;
        let path = ["x".to_owned()];
        assert!(equal_at(&a, &b, &path));
        for other in [
            "x={ n=1.0, list=[true,'v'] }",
            "x={ n=1, list=['v', true] }",
            "x={ n=1, list=[true,'v'], extra=false }",
        ] {
            assert!(!equal_at(&a, &toml(other)?, &path));
        }
        Ok(())
    }
    #[test]
    fn model_formatting_does_not_trigger_conflict_or_lose_comments() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut c = codex(&fixture(), d.path().join("config.toml"), d.path())?;
        let initial = c.after.clone();
        let applied = plan_model(&mut c, &initial, 1, Some("lab/code"))?.unwrap();
        recover(&mut c, &applied);
        let formatted = applied
            .replace("model = \"lab/code\"", "model='lab/code' # keep")
            .replace(
                "model_provider = \"openai\"",
                "model_provider='openai' # chosen",
            )
            .replace("enabled = true", "enabled=true  # note");
        assert_ne!(applied, formatted);
        assert!(plan_model(&mut c, &formatted, 1, Some("lab/code"))?.is_none());
        let next = plan_model(&mut c, &formatted, 2, Some("lab/code"))?.unwrap();
        assert_eq!(next, formatted);
        recover(&mut c, &next);
        let after_restore = toml(&restored(&c, Some(&next))?.unwrap_or_default())?;
        assert!(
            c.keys
                .iter()
                .all(|path| get(after_restore.as_item(), path).is_none())
        );
        Ok(())
    }
    #[test]
    fn preserve_comments_when_changing_and_resetting_model() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("config.toml");
        let original = "# user settings\nmodel='fixture' # keep this\n";
        fs::write(&path, original)?;
        let mut c = codex(&fixture(), path, dir.path())?;
        let initial = c.after.clone();
        let synced = plan_model(&mut c, &initial, 1, Some("lab/code"))?.unwrap();
        assert!(synced.starts_with("# user settings\nmodel=\"lab/code\" # keep this\n"));
        recover(&mut c, &synced);
        let reset = super::plan_model(&mut c, &synced, 2, None, SyncMode::Force)?.unwrap();
        assert!(reset.starts_with(original));
        recover(&mut c, &reset);
        assert_eq!(restored(&c, Some(&reset))?.as_deref(), Some(original));
        Ok(())
    }
    #[test]
    fn force_reconciles_fields_at_same_revision_preserving_local_extras() -> Result<()> {
        let d = tempfile::tempdir()?;
        let path = d.path().join("config.toml");
        fs::write(
            &path,
            "profile='work'\nmodel='old'\n[profiles.work]\nmodel='prior'\n[profiles.spare]\nmodel='keep'\n",
        )?;
        let p = fixture();
        let mut c = codex(&p, path, d.path())?;
        let initial = c.after.clone();
        let first = plan_model(&mut c, &initial, 9, Some("lab/code"))?.unwrap();
        recover(&mut c, &first);
        let drift = first
            .replace("lab/code", "edited")
            .replace("18788", "19876")
            .replace(&p.local_key, "different-token")
            .replace("[mcp_servers.caveman]", "[mcp_servers.caveman]\ntimeout=90")
            .replace(
                "[mcp_servers.caveman.http_headers]",
                "[mcp_servers.caveman.http_headers]\ncustom='preserve'",
            );
        let e = plan_model(&mut c, &drift, 9, Some("lab/code")).unwrap_err();
        assert_eq!(e.downcast_ref::<SyncIssue>().unwrap().0, "openai_base_url");
        let fixed =
            super::plan_model(&mut c, &drift, 9, Some("lab/code"), SyncMode::Force)?.unwrap();
        recover(&mut c, &fixed);
        assert!(plan_model(&mut c, &fixed, 9, Some("lab/code"))?.is_none());
        assert!(!fixed.contains("different-token") && !fixed.contains("19876"));
        let parsed = toml(&fixed)?;
        assert_eq!(parsed["model"].as_str(), Some("lab/code"));
        assert_eq!(
            parsed["profiles"]["work"]["model"].as_str(),
            Some("lab/code")
        );
        assert_eq!(parsed["profiles"]["spare"]["model"].as_str(), Some("keep"));
        assert_eq!(
            parsed["mcp_servers"]["caveman"]["timeout"].as_integer(),
            Some(90)
        );
        assert_eq!(
            parsed["mcp_servers"]["caveman"]["http_headers"]["custom"].as_str(),
            Some("preserve")
        );
        let reset = super::plan_model(&mut c, &fixed, 0, None, SyncMode::Force)?.unwrap();
        recover(&mut c, &reset);
        assert_eq!(c.revision, 0);
        let parsed = toml(&reset)?;
        assert_eq!(parsed["model"].as_str(), Some("old"));
        assert_eq!(parsed["profiles"]["work"]["model"].as_str(), Some("prior"));
        let original = restored(&c, Some(&reset))?.unwrap();
        assert!(original.contains("preserve") && !original.contains(&p.local_key));
        Ok(())
    }
    #[test]
    fn report_only_safe_codes_and_refuse_bad_input_even_for_force() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut c = codex(&fixture(), d.path().join("config.toml"), d.path())?;
        let owner = c.after.clone();
        for (file, reason) in [
            (format!("profile='private-name'\n{owner}"), "profile"),
            ("model = [".to_string(), "config_parse"),
        ] {
            for mode in [SyncMode::Check, SyncMode::Normal, SyncMode::Force] {
                let e = super::plan_model(&mut c, &file, 1, Some("lab/code"), mode).unwrap_err();
                assert_eq!(e.downcast_ref::<SyncIssue>().unwrap().0, reason);
                assert!(!e.to_string().contains("private-name"));
                assert!(c.pending.is_none());
            }
        }
        let file = format!("model='private-name'\n{owner}");
        let e = super::plan_model(&mut c, &file, 1, Some("lab/code"), SyncMode::Check).unwrap_err();
        assert_eq!(e.downcast_ref::<SyncIssue>().unwrap().0, "model");
        Ok(())
    }
    #[test]
    fn untracked_device_defaults_survive_an_empty_server_choice() -> Result<()> {
        let d = tempfile::tempdir()?;
        let mut c = codex(&fixture(), d.path().join("config.toml"), d.path())?;
        let file = format!("model='private-name'\n{}", c.after);
        assert!(super::plan_model(&mut c, &file, 0, None, SyncMode::Check)?.is_none());
        let next = plan_model(&mut c, &file, 1, None)?.unwrap();
        assert_eq!(next, file);
        recover(&mut c, &next);
        let fixed = super::plan_model(&mut c, &file, 1, None, SyncMode::Force)?.unwrap();
        assert_eq!(fixed, file);
        Ok(())
    }
    #[test]
    fn backups_keep_both_original_files_private_and_do_not_overwrite() -> Result<()> {
        let d = tempfile::tempdir()?;
        fs::write(d.path().join("managed.json"), "[]\n")?;
        for _ in 0..2 {
            backup_model(d.path(), "model='old'\n")?;
        }
        let mut count = 0;
        for item in fs::read_dir(d.path().join("sync-backups"))? {
            let path = item?.path();
            assert_eq!(
                fs::read_to_string(path.join("config.toml"))?,
                "model='old'\n"
            );
            assert_eq!(fs::read_to_string(path.join("managed.json"))?, "[]\n");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                for file in [
                    path.clone(),
                    path.join("config.toml"),
                    path.join("managed.json"),
                ] {
                    assert_eq!(fs::metadata(file)?.permissions().mode() & 0o077, 0);
                }
            }
            count += 1;
        }
        assert_eq!(count, 2);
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
