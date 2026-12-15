//! User-scoped Windows Codex distribution. Reads OpenAI's native platform
//! archive directly. No package scripts, global Node installation or elevation.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Seek, Write};
use std::os::windows::fs::OpenOptionsExt;
use windows_sys::Win32::System::Registry::*;

pub(in crate::control) const VERSION: &str = "0.177.4";
const WIN_SHA: &str = "1974a4c0f4d21b92f01a957c4f98b638abf82c98232c66830743048e4dcbffb1";
pub(in crate::control) const LINUX_SHA: &str =
    "59e1a39c26fefa79dc757aaaa0bdcb5416d68b0cb27f0f810b63f653c3709182";
pub(in crate::control) const LINUX_FILE: &str = "codex-0.177.4-linux-x64.tgz";
const WIN_FILE: &str = "codex-0.177.4-win32-x64.tgz";
const MAX: u64 = 420 * 1024 * 1024;

fn issue() -> &'static str {
    t(
        "Codex 설치 패키지의 출처나 무결성을 확인하지 못했습니다. 배포 ZIP을 새 폴더에 풀어 주세요.",
        "Codex package verification failed. Extract the complete release to a fresh folder.",
    )
}
fn safe(p: &Path) -> Result<()> {
    ensure!(p.is_absolute(), "Invalid installation path");
    for dir in p.ancestors() {
        match dir.symlink_metadata() {
            Ok(m) => ensure!(
                m.file_attributes() & 0x400 == 0,
                "{}",
                t(
                    "바로 가기나 연결된 폴더에는 설치하지 않습니다.",
                    "Refusing a redirected install path."
                )
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
pub(super) fn root() -> Result<PathBuf> {
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local AppData missing")?);
    ensure!(base.is_absolute(), "Invalid AppData path");
    Ok(base.join("Caveman").join("CodexCLI"))
}

fn digest(file: &mut fs::File) -> Result<String> {
    file.rewind()?;
    let mut h = Sha256::new();
    std::io::copy(file, &mut h)?;
    file.rewind()?;
    Ok(format!("{:x}", h.finalize()))
}
fn verified(f: &Path, sha: &str) -> Result<fs::File> {
    safe(f)?;
    // Retain the same non-write-shared handle through extraction or transfer.
    let mut file = fs::OpenOptions::new().read(true).share_mode(1).open(f)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= MAX && digest(&mut file)? == sha,
        "{}",
        issue()
    );
    Ok(file)
}
fn sidecar(path: &Path, sha: &str) -> Result<Option<fs::File>> {
    if !path.try_exists()? && !path.is_symlink() {
        return Ok(None);
    }
    Ok(Some(verified(path, sha)?))
}
pub(in crate::control) fn bundled_linux() -> Result<Option<fs::File>> {
    sidecar(&assets()?.join(LINUX_FILE), LINUX_SHA)
}
fn assets() -> Result<PathBuf> {
    Ok(std::env::current_exe()?
        .parent()
        .context("Program folder missing")?
        .join("cli"))
}
pub(super) fn version(binary: &Path) -> Result<String> {
    // Even --version may create working files. Do not let a probe touch a
    // different profile when Control Room itself uses an isolated CODEX_HOME.
    let scratch = tempfile::tempdir()?;
    let out = program(binary)
        .env("CODEX_HOME", scratch.path())
        .current_dir(binary.parent().context("Missing executable directory")?)
        .arg("--version")
        .output()?;
    let v = std::str::from_utf8(&out.stdout)
        .ok()
        .and_then(|s| s.trim().strip_prefix("codex-cli "))
        .filter(|s| number(s).is_some())
        .context(issue())?;
    ensure!(out.status.success(), "{}", issue());
    Ok(v.into())
}
pub(super) fn installed(root: &Path) -> Result<Option<(PathBuf, String)>> {
    let current = root.join("current");
    safe(&current)?;
    if !current.try_exists()? {
        return Ok(None);
    }
    let receipt = current.join(".caveman-cli.json");
    safe(&receipt)?;
    ensure!(receipt.metadata()?.len() < 4096, "{}", issue());
    let meta: serde_json::Value = serde_json::from_slice(&fs::read(receipt)?)?;
    let path = current.join("bin/codex.exe");
    let file = verified(&path, meta["binary"].as_str().context(issue())?)?;
    let v = version(&path)?;
    ensure!(
        meta["version"] == v && meta["kind"] == "caveman.windows.native.1",
        "{}",
        issue()
    );
    drop(file);
    Ok(Some((path, v)))
}
fn http() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .no_proxy()
        .https_only(true)
        .http1_only()
        .user_agent("Caveman-Control-Room/2")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(300))
        .build()?)
}
fn metadata(v: &str) -> Result<serde_json::Value> {
    read_metadata(v)
        .or_else(|_| read_metadata(v))
        .context("Codex version lookup failed")
}
fn read_metadata(v: &str) -> Result<serde_json::Value> {
    let r = http()?
        .get(format!("https://registry.npmjs.org/@openai%2fcodex/{v}"))
        .send()?
        .error_for_status()?;
    let mut b = Vec::new();
    r.take(2 * 1024 * 1024 + 1).read_to_end(&mut b)?;
    ensure!(b.len() <= 2 * 1024 * 1024, "{}", issue());
    let row: serde_json::Value = serde_json::from_slice(&b)?;
    ensure!(row["name"] == "@openai/codex", "{}", issue());
    Ok(row)
}
pub(super) fn latest() -> Result<String> {
    Ok(metadata("latest")?["version"]
        .as_str()
        .filter(|s| number(s).is_some())
        .context(issue())?
        .into())
}
fn source(dir: &Path, assets: &Path, v: &str) -> Result<fs::File> {
    ensure!(number(v).is_some(), "Invalid CLI version");
    if v == VERSION
        && let Some(local) = sidecar(&assets.join(WIN_FILE), WIN_SHA)?
    {
        return Ok(local);
    }
    let platform = format!("{v}-win32-x64");
    let url = format!("https://registry.npmjs.org/@openai/codex/-/codex-{platform}.tgz");
    let meta = metadata(&platform)?;
    ensure!(
        meta["version"] == platform && meta["dist"]["tarball"] == url,
        "{}",
        issue()
    );
    let download = || -> Result<fs::File> {
        let response = http()?.get(&url).send()?.error_for_status()?;
        let mut file = tempfile::tempfile_in(dir)?;
        let size = std::io::copy(&mut response.take(MAX + 1), &mut file)?;
        ensure!(size > 0 && size <= MAX, "{}", issue());
        Ok(file)
    };
    let mut file = download()
        .or_else(|_| download())
        .context("Codex native package download failed")?;
    file.rewind()?;
    let mut hash = Sha512::new();
    std::io::copy(&mut file, &mut hash)?;
    ensure!(
        meta["dist"]["integrity"] == format!("sha512-{}", STANDARD.encode(hash.finalize())),
        "{}",
        issue()
    );
    if v == VERSION {
        ensure!(digest(&mut file)? == WIN_SHA, "{}", issue());
    }
    file.rewind()?;
    Ok(file)
}
fn safe_member(v: &str) -> bool {
    !v.is_empty()
        && v.len() < 240
        && v.split('/').all(|part| {
            let name = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.ends_with([' ', '.'])
                && !matches!(name.as_str(), "CON" | "PRN" | "AUX" | "NUL")
                && !(name.len() == 4
                    && (name.starts_with("COM") || name.starts_with("LPT"))
                    && name.as_bytes()[3].is_ascii_digit())
                && part
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-+ ".contains(&c))
        })
}
fn unpack(input: impl Read, dir: &Path) -> Result<()> {
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(input).take(1300 * 1024 * 1024));
    let mut bytes = 0u64;
    for (idx, entry) in archive.entries()?.enumerate() {
        ensure!(idx < 192, "{}", issue());
        let mut item = entry?;
        let raw = item.path_bytes();
        let path = std::str::from_utf8(&raw).context(issue())?;
        if matches!(
            path,
            "package/README.md" | "package/package.json" | "package/LICENSE" | "package/NOTICE"
        ) {
            ensure!(item.header().entry_type().is_file(), "{}", issue());
            continue;
        }
        let rel = path
            .strip_prefix("package/vendor/x86_64-pc-windows-msvc/")
            .context(issue())?;
        ensure!(
            safe_member(rel) && item.header().entry_type().is_file(),
            "{}",
            issue()
        );
        bytes = bytes.checked_add(item.size()).context(issue())?;
        ensure!(bytes <= 1200 * 1024 * 1024, "{}", issue());
        let file = dir.join(rel);
        fs::create_dir_all(file.parent().context(issue())?)?;
        let mut out = fs::File::create_new(&file)?;
        let n = std::io::copy(&mut item, &mut out)?;
        ensure!(n == item.size(), "{}", issue());
    }
    ensure!(dir.join("bin/codex.exe").is_file(), "{}", issue());
    Ok(())
}

fn updated_path(old: &str, dir: &Path) -> Result<Option<String>> {
    let part = dir
        .to_str()
        .context("Invalid PATH entry")?
        .replace('/', "\\");
    ensure!(
        dir.is_absolute() && !part.contains([';', '%', '"', '\r', '\n', '\0']),
        "Invalid PATH entry"
    );
    if old.split(';').any(|item| {
        item.trim()
            .trim_matches('"')
            .replace('/', "\\")
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(part.trim_end_matches('\\'))
    }) {
        return Ok(None);
    }
    let next = if old.is_empty() {
        part
    } else {
        format!("{part};{old}")
    };
    ensure!(next.encode_utf16().count() < 32767, "User PATH is too long");
    Ok(Some(next))
}

fn user_path() -> Result<(String, u32)> {
    let mut kind = 0;
    let mut buf = vec![0u16; 32768];
    let mut len = (buf.len() * 2) as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide("Environment").as_ptr(),
            wide("Path").as_ptr(),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND,
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok((String::new(), REG_EXPAND_SZ));
    }
    ensure!(
        code == ERROR_SUCCESS
            && matches!(kind, REG_SZ | REG_EXPAND_SZ)
            && len >= 2
            && len as usize <= buf.len() * 2,
        "Cannot read user PATH"
    );
    let value = String::from_utf16(&buf[..len as usize / 2 - 1])?;
    ensure!(!value.contains('\0'), "Invalid user PATH");
    Ok((value, kind))
}
fn add_to_path(dir: &Path) -> Result<()> {
    let before = user_path()?;
    let Some(next) = updated_path(&before.0, dir)? else {
        return Ok(());
    };
    ensure!(
        user_path()? == before,
        "User PATH changed during installation"
    );
    let value = wide(next);
    let rc = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            wide("Environment").as_ptr(),
            wide("Path").as_ptr(),
            before.1,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    ensure!(rc == ERROR_SUCCESS, "Cannot update user PATH");
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            wide("Environment").as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            1200,
            null_mut(),
        );
    }
    Ok(())
}

fn stage_install(
    root: &Path,
    assets: &Path,
    v: &str,
    set_path: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    safe(root)?;
    fs::create_dir_all(root)?;
    safe(&root.join(".install.lock"))?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join(".install.lock"))?;
    lock.try_lock()
        .context("Another Codex installation is running")?;
    let prior = installed(root)?;
    if let Some((ref file, ref old)) = prior {
        ensure!(number(old) <= number(v), "Codex downgrade refused");
        if old == v {
            set_path(file.parent().unwrap())?;
            return Ok(file.clone());
        }
    }
    let work = tempfile::Builder::new()
        .prefix("install-")
        .tempdir_in(root)?;
    unpack(source(root, assets, v)?, work.path())?;
    let test = work.path().join("bin/codex.exe");
    ensure!(version(&test)? == v, "{}", issue());
    let hash = digest(&mut fs::File::open(test)?)?;
    let receipt = serde_json::json!({"kind":"caveman.windows.native.1","version":v,"binary":hash});
    fs::File::create_new(work.path().join(".caveman-cli.json"))?
        .write_all(&serde_json::to_vec(&receipt)?)?;
    let current = root.join("current");
    let previous = tempfile::Builder::new()
        .prefix("previous-")
        .tempdir_in(root)?;
    let previous_path = previous.path().join("cli");
    if prior.is_some() {
        fs::rename(&current, &previous_path).context(t(
            "사용 중인 Codex CLI를 닫고 다시 시도하세요.",
            "Close running Codex CLI sessions and retry.",
        ))?;
    }
    let mut placed = false;
    let result = (|| -> Result<PathBuf> {
        fs::rename(work.path(), &current)?;
        placed = true;
        let (path, found) = installed(root)?.context(issue())?;
        ensure!(found == v, "{}", issue());
        set_path(path.parent().context(issue())?)?;
        Ok(path)
    })();
    if result.is_err() {
        if placed && fs::rename(&current, work.path()).is_err() {
            let _ = previous.keep();
            anyhow::bail!("Could not restore the previous CLI. Retained the original folder.");
        }
        if prior.is_some() && fs::rename(&previous_path, &current).is_err() {
            let _ = previous.keep();
            anyhow::bail!("Could not restore the previous CLI. Retained the original folder.");
        }
    } else if prior.is_some() {
        // Preserve the older version and any user-created files alongside it.
        let _ = previous.keep();
    }
    result
}

pub(super) fn install(v: &str) -> Result<PathBuf> {
    #[cfg(test)]
    if std::env::var("CAVEMAN_PORT_TEST").as_deref() == Ok("isolated-only") {
        let cli_root = root()?;
        let home = PathBuf::from(std::env::var_os("CODEX_HOME").context("Test home missing")?);
        let area = home.parent().context("Test area missing")?;
        ensure!(
            area.file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with("port-test-"))
                && cli_root.starts_with(area)
        );
        let offline = PathBuf::from(
            std::env::var_os("CAVEMAN_TEST_CLI_BUNDLE").context("Missing native packages")?,
        );
        return stage_install(&cli_root, &offline, v, |dir| {
            let synthetic_path =
                updated_path(r"C:\Windows\System32", dir)?.context("Missing CLI path")?;
            ensure!(
                std::env::split_paths(&synthetic_path)
                    .next()
                    .is_some_and(|p| p == dir)
            );
            Ok(())
        });
    }
    stage_install(&root()?, &assets()?, v, add_to_path).context(t(
        "Windows Codex CLI 설치에 실패했습니다. ZIP 전체와 사용자 폴더의 여유 공간을 확인하세요.",
        "Windows Codex CLI installation failed. Check the complete ZIP and available space.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_scope_and_path() {
        for path in [
            "..",
            "a/./b",
            "a/../b",
            "abc//c",
            "d\\codex",
            "/abs",
            "C:/root",
            "aux",
            "NUL.exe",
            "con.out",
            "cmd:stream",
            "a./b",
            "",
        ] {
            assert!(!safe_member(path), "unexpected entry");
        }
        assert!(safe_member("bin/codex.exe"));
        let dir = Path::new(r"C:\Users\Test User\Programs\Codex\bin");
        let text = r"%USERPROFILE%\bin;C:\Tools";
        let next = updated_path(text, dir).unwrap().unwrap();
        assert!(next.ends_with(text) && updated_path(&next, dir).unwrap().is_none());
        assert!(updated_path(text, Path::new(r"C:\invalid;path")).is_err());
    }

    #[test]
    #[ignore = "requires the packaged platform payload and isolated CODEX_HOME"]
    fn cold_native_install() -> Result<()> {
        let assets =
            PathBuf::from(std::env::var_os("CAVEMAN_TEST_CLI_BUNDLE").context("fixture required")?);
        ensure!(std::env::var_os("CODEX_HOME").is_some());
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("test app");
        let before = user_path()?;
        ensure!(installed(&root)?.is_none());
        let binary = stage_install(&root, &assets, VERSION, |path| {
            ensure!(path.ends_with("current/bin") && path.join("codex.exe").is_file());
            Ok(())
        })?;
        ensure!(version(&binary)? == VERSION);
        ensure!(stage_install(&root, &assets, VERSION, |_| Ok(()))? == binary);
        ensure!(stage_install(&root, &assets, "0.100.0", |_| Ok(())).is_err());
        ensure!(super::super::login_status(&binary)? == Some(false));
        ensure!(before == user_path()?);
        Ok(())
    }

    #[test]
    #[ignore = "official native packages in a disposable folder, no registry writes"]
    fn verified_native_update_and_recovery() -> Result<()> {
        let assets =
            PathBuf::from(std::env::var_os("CAVEMAN_TEST_CLI_BUNDLE").context("fixture required")?);
        ensure!(std::env::var_os("CODEX_HOME").is_some());
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("native");
        let old = "0.177.3";
        let before = user_path()?;
        let file = stage_install(&root, &assets, old, |_| Ok(()))?;
        ensure!(version(&file)? == old);
        let v = latest()?;
        ensure!(number(&v) >= number(VERSION));
        let fail = stage_install(&root, &assets, VERSION, |_| {
            anyhow::bail!("simulated publish failure")
        });
        ensure!(fail.is_err() && version(&file)? == old);
        // Exercise the actual online update, with no platform sidecar present.
        let online = tmp.path().join("no-sidecars");
        let new = stage_install(&root, &online, &v, |_| Ok(()))?;
        ensure!(version(&new)? == v && installed(&root)?.is_some_and(|r| r.1 == v));
        ensure!(stage_install(&root, &assets, old, |_| Ok(())).is_err());
        ensure!(version(&new)? == v && before == user_path()?);
        println!("verified native update {old} -> {v}, rollback and downgrade guard");
        Ok(())
    }
}
