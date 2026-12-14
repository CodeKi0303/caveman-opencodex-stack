//! Host CLI management is deliberately independent from the container lifecycle.
//! Only update the existing npm package behind the selected codex symlink.
use crate::checked;
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use serde_json::{Value, json};
use std::{
    env,
    fs::{self, File},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Subcommand)]
pub enum Action {
    Status,
    /// Stage a stable @openai/codex release, then atomically switch the package.
    Update {
        /// Exact stable version. Defaults to npm's latest stable release.
        #[arg(long)]
        version: Option<String>,
    },
}

fn semver(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut version = [0; 3];
    for n in &mut version {
        let part = parts.next()?;
        *n = part.parse().ok()?;
        if n.to_string() != part {
            return None;
        }
    }
    parts.next().is_none().then_some(version)
}

fn locate(home: &Path) -> Result<PathBuf> {
    if let Some(path) = env::var_os("CAVEMAN_CODEX_PATH") {
        let path = PathBuf::from(path);
        ensure!(
            path.is_absolute()
                && path.file_name().is_some_and(|n| n == "codex")
                && path
                    .metadata()
                    .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0),
            "CAVEMAN_CODEX_PATH must be an absolute path to a preinstalled codex executable"
        );
        return Ok(path);
    }
    // Noninteractive SSH sessions typically do not source nvm.sh.
    let path = env::var_os("PATH").unwrap_or_default();
    let mut bins: Vec<_> = env::split_paths(&path)
        .filter(|p| p.is_absolute())
        .collect();
    bins.extend([
        home.join(".local/bin"),
        home.join(".npm-global/bin"),
        home.join("bin"),
    ]);
    let nvm = env::var_os("NVM_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home.join(".nvm"));
    if let Ok(versions) = fs::read_dir(nvm.join("versions/node")) {
        let mut versions = versions
            .flatten()
            .filter_map(|e| {
                let ver = semver(e.file_name().to_str()?.strip_prefix('v')?)?;
                Some((ver, e.path().join("bin")))
            })
            .collect::<Vec<_>>();
        versions.sort_by_key(|e| std::cmp::Reverse(e.0));
        bins.extend(versions.into_iter().map(|e| e.1));
    }

    bins.into_iter()
        .map(|p| p.join("codex"))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.mode() & 0o111 != 0)
        })
        .context("no preinstalled host Codex CLI in PATH, local npm or NVM")
}

fn command(program: &Path, bin: &Path) -> Result<Command> {
    let mut cmd = Command::new(program);
    let path = if rustix::process::geteuid().is_root() {
        cmd.env_remove("NODE_OPTIONS").env_remove("NODE_PATH");
        std::ffi::OsString::from("/usr/bin:/bin")
    } else {
        env::var_os("PATH").unwrap_or_default()
    };
    cmd.env(
        "PATH",
        env::join_paths(std::iter::once(bin.to_path_buf()).chain(env::split_paths(&path)))?,
    );
    Ok(cmd)
}

fn version(cli: &Path, bin: &Path) -> Result<String> {
    let output = checked(command(cli, bin)?.arg("--version"))?;
    let version = output
        .split_whitespace()
        .last()
        .context("host Codex version unavailable")?;
    ensure!(semver(version).is_some(), "expected stable Codex version");
    Ok(version.into())
}

fn package(prefix: &Path) -> PathBuf {
    prefix.join("lib/node_modules/@openai/codex")
}

fn validate_package(pkg: &Path, cli: &Path) -> Result<()> {
    let m = pkg.symlink_metadata()?;
    ensure!(
        m.is_dir() && m.uid() == rustix::process::geteuid().as_raw(),
        "npm package must be owned by the SSH user"
    );
    let manifest: Value = serde_json::from_slice(&fs::read(pkg.join("package.json"))?)?;
    ensure!(
        manifest["name"] == "@openai/codex"
            && cli.is_symlink()
            && cli.canonicalize()? == pkg.join("bin/codex.js").canonicalize()?
            && cli.canonicalize()?.starts_with(pkg.canonicalize()?),
        "unsupported host Codex package layout"
    );
    Ok(())
}

fn root_owned(path: &Path) -> Result<()> {
    for entry in path.ancestors() {
        let m = entry.symlink_metadata()?;
        ensure!(
            m.uid() == 0
                && (m.is_symlink()
                    || m.mode() & 0o022 == 0
                    || (m.is_dir() && m.mode() & 0o1000 != 0)),
            "root update requires a trusted root-owned path: {}",
            entry.display()
        );
    }
    Ok(())
}

fn root_installation(cli: &Path, bin: &Path) -> Result<()> {
    ensure!(
        env::var_os("CAVEMAN_CODEX_PATH").is_some(),
        "root-owned CLI updates require explicit CAVEMAN_CODEX_PATH"
    );
    for path in [cli.to_path_buf(), bin.join("npm"), bin.join("node")] {
        root_owned(&path)?;
        root_owned(&path.canonicalize()?)?;
    }
    Ok(())
}

pub fn run(home: &Path, action: Action, as_json: bool) -> Result<()> {
    let cli = locate(home)?;
    let bin = cli.parent().context("invalid Codex executable")?;
    let prefix = bin.parent().context("missing npm prefix")?;
    let pkg = package(prefix);
    if rustix::process::geteuid().is_root() && matches!(action, Action::Update { .. }) {
        root_installation(&cli, bin)?;
    }
    let old = version(&cli, bin)?;
    let managed = validate_package(&pkg, &cli).is_ok();
    let mut current = old.clone();
    if let Action::Update { version: requested } = action {
        ensure!(
            managed,
            "unsupported installation, expected a user-owned npm @openai/codex package"
        );
        let scope = pkg.parent().unwrap();
        let lock = File::open(scope)?;
        lock.try_lock()
            .context("a host CLI update is already in progress")?;
        let npm = if bin.join("npm").is_file() {
            bin.join("npm")
        } else {
            PathBuf::from("npm")
        };
        let target = if let Some(v) = requested {
            v
        } else {
            checked(command(&npm, bin)?.args(["view", "@openai/codex@latest", "version"]))?
        };
        ensure!(semver(&target).is_some(), "supply a stable X.Y.Z version");
        if target != old {
            let stage = tempfile::Builder::new()
                .prefix(".cavectl-")
                .tempdir_in(scope)?;
            checked(
                command(&npm, bin)?
                    .args([
                        "install",
                        "--global",
                        "--no-fund",
                        "--no-audit",
                        "--ignore-scripts",
                        "--include=optional",
                        "--prefix",
                    ])
                    .arg(stage.path())
                    .arg(format!("@openai/codex@{target}")),
            )
            .context("staging host Codex failed, original installation unchanged")?;
            let staged = package(stage.path());
            let candidate = stage.path().join("bin/codex");
            validate_package(&staged, &candidate)?;
            ensure!(
                version(&candidate, bin)? == target,
                "staged version did not match the requested release"
            );
            let swap = || {
                rustix::fs::renameat_with(
                    rustix::fs::CWD,
                    &pkg,
                    rustix::fs::CWD,
                    &staged,
                    rustix::fs::RenameFlags::EXCHANGE,
                )
            };
            swap()?;
            if !version(&cli, bin).is_ok_and(|v| v == target) {
                if let Err(e) = swap() {
                    let previous = stage.keep();
                    anyhow::bail!(
                        "failed to restore previous CLI ({e}), retained at {}",
                        previous.display()
                    );
                }
                anyhow::bail!("host CLI verification failed, previous version restored");
            }
            current = target;
        }
    }
    if as_json {
        println!(
            "{}",
            json!({"path": cli, "executable":cli.canonicalize()?, "version":current, "previous":old, "managed_npm":managed})
        );
    } else {
        println!("Host Codex {current} ({})", cli.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_only() {
        assert_eq!(semver("0.121.2"), Some([0, 121, 2]));
        for v in [
            "latest",
            "@scope/foo",
            "1.2.3-rc1",
            "1.2.3;id",
            "1.2",
            "1.2.3.4",
            "+1.2.3",
            "01.2.3",
        ] {
            assert_eq!(semver(v), None);
        }
    }
}
