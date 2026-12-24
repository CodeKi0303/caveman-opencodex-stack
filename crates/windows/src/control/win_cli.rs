//! First use installs a private native CLI. Existing npm installations still
//! use their own update flow. Never modify the Codex desktop package.
use super::*;
use std::{fs, os::windows::fs::MetadataExt, path::Path};
pub(super) mod native_cli;
static SIGNED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
static CURRENT_VERSION: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub(super) fn current_version() -> Option<String> {
    CURRENT_VERSION.lock().unwrap().clone()
}

fn remember(found: Option<&str>) {
    *CURRENT_VERSION.lock().unwrap() = found.map(str::to_owned);
    if found.is_none() {
        SIGNED.store(0, Ordering::Release);
    }
}

fn number(v: &str) -> Option<[u32; 3]> {
    if v.is_empty() || !pc::version_ok(v) {
        return None;
    }
    v.split('.')
        .map(|s| s.parse().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}
fn node() -> Result<(PathBuf, PathBuf)> {
    let root =
        PathBuf::from(std::env::var_os("ProgramFiles").context("Program Files")?).join("nodejs");
    let exe = root.join("node.exe");
    let cli = root.join("node_modules/npm/bin/npm-cli.js");
    ensure!(
        exe.is_file() && cli.is_file(),
        "{}",
        t(
            "Windows용 Node.js 및 npm 설치를 확인하세요.",
            "Install Node.js and npm for Windows first."
        )
    );
    Ok((exe, cli))
}
fn prefix() -> Result<PathBuf> {
    let roaming = PathBuf::from(std::env::var_os("APPDATA").context("AppData missing")?);
    ensure!(roaming.is_absolute(), "Invalid npm prefix");
    Ok(roaming.join("npm"))
}
fn npm_binary() -> Result<PathBuf> {
    let dir = prefix()?;
    checked_path(&dir)?;
    let pkg = dir.join("node_modules/@openai/codex");
    let missing = t(
        "앱 관리에서 Windows Codex CLI를 설치하거나 업데이트하세요.",
        "Install or update the Windows Codex CLI under Apps.",
    );
    let meta: serde_json::Value =
        serde_json::from_slice(&fs::read(pkg.join("package.json")).context(missing)?)
            .context(missing)?;
    ensure!(
        meta["name"] == "@openai/codex" && meta["version"].as_str().and_then(number).is_some(),
        "{missing}"
    );
    let native = pkg.join("node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc");
    for executable in ["bin/codex.exe", "codex/codex.exe"] {
        let p = native.join(executable);
        if !p.is_file() {
            continue;
        }
        let safe = p.ancestors().take_while(|part| *part != pkg).all(|part| {
            part.symlink_metadata()
                .is_ok_and(|md| md.file_attributes() & 0x400 == 0)
        });
        if safe {
            return Ok(p);
        }
    }
    anyhow::bail!("{missing}")
}
fn locate() -> Result<Option<(PathBuf, String)>> {
    let found = detect()?;
    remember(found.as_ref().map(|(_, version)| version.as_str()));
    Ok(found)
}

fn detect() -> Result<Option<(PathBuf, String)>> {
    if let Some(managed) = native_cli::installed(&native_cli::root()?)? {
        return Ok(Some(managed));
    }
    if let Ok(bin) = npm_binary()
        && let Ok(v) = native_cli::version(&bin)
    {
        return Ok(Some((bin, v)));
    }
    if let Some(user) = std::env::var_os("USERPROFILE") {
        let bin = PathBuf::from(user).join(".local/bin/codex.exe");
        if bin.is_absolute()
            && bin.is_file()
            && let Ok(v) = native_cli::version(&bin)
        {
            return Ok(Some((bin, v)));
        }
    }
    Ok(None)
}
pub(super) fn diagnostic_binary() -> Result<PathBuf> {
    locate()?.map(|x| x.0).context(t(
        "Codex CLI 설치 및 연결을 실행하세요.",
        "Install and connect the Codex CLI first.",
    ))
}
pub(super) fn signed() -> Option<bool> {
    match SIGNED.load(Ordering::Acquire) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}
pub(super) fn session_command(bin: &Path) -> Command {
    let mut cmd = program(bin);
    if let Some(home) = std::env::var_os("CODEX_HOME") {
        cmd.env("CODEX_HOME", home);
    }
    cmd.env_remove("BROWSER")
        .env("RUST_LOG", "off")
        .env("OTEL_SDK_DISABLED", "true")
        .env("DO_NOT_TRACK", "1")
        .env("NO_COLOR", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd
}
pub(super) fn login_status(bin: &Path) -> Result<Option<bool>> {
    let mut child = session_command(bin).args(["login", "status"]).spawn()?;
    let now = std::time::Instant::now();
    let state = loop {
        if let Some(status) = child.try_wait()? {
            break match status.code() {
                Some(0) => 2,
                Some(1) => 1,
                _ => 0,
            };
        }
        if now.elapsed() > Duration::from_secs(15) {
            let _ = child.kill();
            let _ = child.wait();
            break 0;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    SIGNED.store(state, Ordering::Release);
    Ok(signed())
}
fn other_cli() -> bool {
    // Do not execute an arbitrary PATH entry or give a second CLI precedence.
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            dir.is_absolute()
                && ["codex.exe", "codex.cmd", "codex.bat", "codex.ps1"]
                    .iter()
                    .any(|file| dir.join(file).is_file())
        })
    })
}
pub(super) fn ensure_cli() -> Result<PathBuf> {
    if let Some((bin, _)) = locate()? {
        return Ok(bin);
    }
    ensure!(
        !other_cli(),
        "{}",
        t(
            "기존 Codex CLI를 유지했습니다. 해당 CLI에서 로그인하세요.",
            "Kept the existing Codex CLI. Sign in from that CLI."
        )
    );
    let binary = native_cli::install(native_cli::VERSION)?;
    remember(Some(native_cli::VERSION));
    Ok(binary)
}
pub(super) fn prepare() -> Result<()> {
    SIGNED.store(0, Ordering::Release);
    let bin = ensure_cli()?;
    let _ = login_status(&bin);
    Ok(())
}
/// Run only after profile, bridge and settings succeeded. A missing installer
/// must not roll back a working device or trigger login with stale state.
pub(super) fn after_link(mut note: String) -> String {
    if prepare().is_err() {
        remember(None);
        note.push_str(if other_cli() {
            t(
                "\r\n기존 Codex CLI를 유지했습니다. 로그인은 해당 CLI에서 확인하세요.",
                "\r\nExisting Codex CLI kept. Check sign-in from that CLI.",
            )
        } else {
            t(
                "\r\nCodex 설정은 적용했습니다. CLI 설치 상태를 확인할 수 없어 기기 설정에서 별도로 설치해야 할 수 있습니다.",
                "\r\nCodex settings applied. CLI unavailable. Use Device settings to install it separately.",
            )
        });
    }
    note
}
fn program(node: &Path) -> Command {
    let mut cmd = Command::new(node);
    cmd.creation_flags(CREATE_NO_WINDOW).stdin(Stdio::null());
    for (k, _) in std::env::vars_os() {
        let name = k.to_string_lossy().to_ascii_uppercase();
        if name.starts_with("NPM_")
            || name.starts_with("NODE_")
            || name.starts_with("OPENAI_")
            || name.starts_with("CODEX_")
            || name.starts_with("CAVEMAN_")
            || name == "GITHUB_TOKEN"
        {
            cmd.env_remove(k);
        }
    }
    cmd
}
fn checked_path(dir: &Path) -> Result<()> {
    ensure!(
        dir.is_absolute() && dir.file_name().is_some_and(|s| s == "npm"),
        "Invalid npm destination"
    );
    for rel in [
        "",
        "node_modules",
        "node_modules/@openai",
        "node_modules/@openai/codex",
        "node_modules/@openai/codex/bin",
        "node_modules/@openai/codex/bin/codex.js",
        "node_modules/@openai/codex/package.json",
        "codex",
        "codex.cmd",
        "codex.ps1",
    ] {
        let path = dir.join(rel);
        if let Ok(md) = path.symlink_metadata() {
            ensure!(
                md.file_attributes() & 0x400 == 0,
                "{}",
                t(
                    "npm 경로가 다른 위치를 참조합니다. 자동 변경을 중단합니다.",
                    "Refusing a redirected npm path."
                )
            );
        }
    }
    Ok(())
}
fn read_version(dir: &Path) -> Result<Option<String>> {
    checked_path(dir)?;
    let pkg = dir.join("node_modules/@openai/codex");
    if !pkg.exists() {
        ensure!(
            !["codex", "codex.cmd", "codex.ps1"]
                .iter()
                .any(|n| dir.join(n).exists()),
            "Unknown CLI wrapper"
        );
        return Ok(None);
    }
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(pkg.join("package.json"))?)?;
    let v = manifest["version"]
        .as_str()
        .filter(|v| number(v).is_some())
        .context("Unexpected Codex version")?;
    ensure!(
        manifest["name"] == "@openai/codex" && pkg.join("bin/codex.js").is_file(),
        "Unrecognized npm installation"
    );
    let result = program(&node()?.0)
        .arg(pkg.join("bin/codex.js"))
        .arg("--version")
        .output()?;
    ensure!(
        result.status.success()
            && String::from_utf8_lossy(&result.stdout).trim() == format!("codex-cli {v}"),
        "{}",
        t(
            "npm 설치 기록과 CLI 실행 버전이 일치하지 않습니다.",
            "Installed CLI version differs from npm metadata."
        )
    );
    Ok(Some(v.into()))
}
fn install(dir: &Path, requested: &str) -> Result<String> {
    let before = read_version(dir)?;
    let ver = if requested.is_empty() {
        let http = reqwest::blocking::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .build()?;
        let row: serde_json::Value = http
            .get("https://registry.npmjs.org/@openai%2fcodex/latest")
            .send()?
            .error_for_status()?
            .json()?;
        ensure!(row["name"] == "@openai/codex", "Unexpected npm package");
        row["version"]
            .as_str()
            .context("Missing stable version")?
            .to_owned()
    } else {
        requested.into()
    };
    let after = number(&ver).context("Expected stable x.y.z")?;
    if let Some(prev) = &before {
        ensure!(
            number(prev) <= Some(after),
            "{}",
            t(
                "낮은 버전으로 변경하지 않습니다.",
                "Downgrades are disabled."
            )
        );
        if prev == &ver {
            return Ok(ver);
        }
    }
    let (node, npm) = node()?;
    let work = tempfile::tempdir()?;
    let config = work.path().join("empty.npmrc");
    fs::write(&config, [])?;
    let ok = program(&node)
        .current_dir(work.path())
        .arg(npm)
        .args(["install", "--global", "--prefix"])
        .arg(dir)
        .args([
            "--registry=https://registry.npmjs.org/",
            "--strict-ssl=true",
            "--ignore-scripts",
            "--include=optional",
            "--no-audit",
            "--no-fund",
            "--no-update-notifier",
            "--fetch-retries=1",
            "--fetch-timeout=120000",
            "--logs-max=0",
            "--userconfig",
        ])
        .arg(config)
        .arg(format!("@openai/codex@{ver}"))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    ensure!(
        ok.success() && read_version(dir)?.as_deref() == Some(&ver),
        "{}",
        t(
            "npm 설치를 확인하지 못했습니다. 실행 중인 CLI 작업과 네트워크를 확인하세요.",
            "npm update did not verify. Check running CLI jobs and network access."
        )
    );
    Ok(ver)
}

pub(super) fn action(h: HWND, update: bool) -> Result<()> {
    let dir = prefix()?;
    let requested = text(h, WINDOWS_VERSION).trim().to_owned();
    if update {
        ensure!(
            pc::version_ok(&requested),
            "{}",
            t(
                "x.y.z 버전 또는 빈칸을 사용하세요.",
                "Enter x.y.z or leave blank."
            )
        );
        let v = if requested.is_empty() {
            t("최신 안정 버전", "Latest stable")
        } else {
            &requested
        };
        let label = t(
            "이 PC의 Codex CLI를 설치 또는 업데이트할까요? 새 설치는 사용자 PATH에 추가합니다.",
            "Install or update Codex CLI on this PC? A new installation is added to your user PATH.",
        );
        if !confirm(h, &format!("{label}\n\nCodex    {v}")) {
            return Ok(());
        }
    }
    job(h, move || {
        let found = locate()?;
        let prior = found.as_ref().map(|(_, v)| v.clone());
        let choice = if !update {
            found
        } else if found.as_ref().is_some_and(|(f, _)| f.starts_with(&dir)) && node().is_ok() {
            let version = install(&dir, &requested)?;
            Some((npm_binary()?, version))
        } else {
            // A manual "latest" request always resolves the registry tag.
            // Only an automatic first setup uses our pinned offline payload.
            let version = if requested.is_empty() {
                native_cli::latest()?
            } else {
                requested
            };
            if let Some((_, prior)) = &found {
                ensure!(number(prior) <= number(&version), "Codex downgrade refused");
            }
            Some((native_cli::install(&version)?, version))
        };
        if let Some((bin, v)) = choice {
            remember(Some(&v));
            let _ = login_status(&bin);
            let message = match prior {
                Some(old) if update && old != v => format!("{old} → {v}"),
                Some(_) if update => format!("{v} · {}", t("이미 설치됨", "Already installed")),
                None if update => format!("{v} · {}", t("설치 완료", "Installed")),
                _ => format!("{v}\r\n{}", bin.display()),
            };
            Ok(format!("Windows · Codex CLI    {message}"))
        } else {
            Ok(t(
                "Windows · Codex CLI 미설치",
                "Windows · Codex CLI not installed",
            )
            .into())
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "downloads and runs official Codex packages only in an isolated temporary npm prefix"]
    fn isolated_cli_upgrade() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("npm");
        let prior = read_version(&prefix()?)?;
        ensure!(read_version(&path)?.is_none());
        for v in ["0.177.3", "0.177.4"] {
            ensure!(install(&path, v)? == v && read_version(&path)?.as_deref() == Some(v));
            println!("WINDOWS_CLI isolated prefix verified {v}");
        }
        ensure!(install(&path, "0.177.3").is_err() && install(&path, "")? == "0.177.4");
        ensure!(read_version(&prefix()?)? == prior);
        Ok(())
    }
}
