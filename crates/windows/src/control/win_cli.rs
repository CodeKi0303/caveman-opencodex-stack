//! CLI-only updates through the installed Node.js distribution. The desktop
//! package, its bundled CLI, PATH, other npm packages and user auth are separate.
use super::*;
use std::{fs, os::windows::fs::MetadataExt, path::Path};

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
pub(super) fn diagnostic_binary() -> Result<PathBuf> {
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
            "이 PC의 npm Codex CLI만 설치 또는 업데이트할까요? Codex 데스크톱과 WSL은 유지합니다.",
            "Install or update this PC's npm Codex CLI? Codex Desktop and WSL will be preserved.",
        );
        if !confirm(h, &format!("{label}\n\nCodex    {v}\n{}", dir.display())) {
            return Ok(());
        }
    }
    job(h, move || {
        let version = if update {
            Some(install(&dir, &requested)?)
        } else {
            read_version(&dir)?
        };
        Ok(format!(
            "Windows · npm Codex CLI    {}\r\n{}",
            version.as_deref().unwrap_or(t("미설치", "Not installed")),
            dir.display()
        ))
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
