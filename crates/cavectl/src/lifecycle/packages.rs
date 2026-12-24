//! Resolve in a disposable copy of the installed image. Only the ordinary
//! deployment transaction may ever attach the owner's state or credentials.
use super::*;
use serde::{Deserialize, Serialize};

const TOOL: &str = include_str!("packages.cjs");
const NODE: &str = "/usr/local/bin/node";
// These are the imports used by /app/src/opencodex.ts. Verify them without
// mounting the owner's state, credentials or the build's proxy secrets.
const PROBE: &str = r#"
import {getDefaultConfig,saveConfig} from './node_modules/@bitkyc08/opencodex/src/config';
import {startServer} from './node_modules/@bitkyc08/opencodex/src/server';
process.exit([getDefaultConfig,saveConfig,startServer].every(fn => typeof fn === 'function') ? 0 : 1);
"#;

#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Versions {
    opencodex: String,
    caveman: String,
    codex: String,
    bun: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    ok: bool,
    pub(super) changed: bool,
    current: Versions,
    latest: Versions,
}

fn version(value: &str) -> Result<[u64; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next().context("missing version component")?;
        *number = part.parse().context("invalid component version")?;
        ensure!(number.to_string() == part, "not an exact stable version");
    }
    ensure!(parts.next().is_none(), "not an exact stable version");
    Ok(numbers)
}

impl Plan {
    fn parse(data: &str) -> Result<Self> {
        ensure!(data.len() <= 1024, "unexpected npm response");
        let plan: Self = serde_json::from_str(data).context("invalid package report")?;
        ensure!(
            plan.ok && plan.changed == (plan.current != plan.latest),
            "invalid package comparison"
        );
        let (a, b) = (&plan.current, &plan.latest);
        for (old, new) in [
            (&a.opencodex, &b.opencodex),
            (&a.caveman, &b.caveman),
            (&a.codex, &b.codex),
            (&a.bun, &b.bun),
        ] {
            ensure!(version(new)? >= version(old)?, "refusing package downgrade");
        }
        Ok(plan)
    }

    pub(super) fn report(&self, json: bool) -> Result<()> {
        if json {
            println!("{}", serde_json::to_string(self)?);
        } else {
            println!("{}", serde_json::to_string_pretty(self)?);
        }
        Ok(())
    }

    pub(super) fn build(&self, dir: &Path, current: &Instance) -> Result<(String, String)> {
        let tmp = workspace(dir)?;
        let context = tmp.path().join("build");
        private_dir(&context)?;
        let tool_path = tmp.path().join("packages.cjs");
        write_new(&tool_path, TOOL.as_bytes())?;
        let ca = trust(dir, tmp.path())?;
        // Instance::load validated the local content ID. Never resolve a mutable
        // tag between checking npm and installing the reviewed exact versions.
        let base = current
            .image_id
            .strip_prefix("sha256:")
            .context("invalid base image")?;
        ensure!(hex_digest(base), "invalid base image");
        let recipe = format!(
            "FROM {base}\nWORKDIR /app\n\
             RUN --mount=type=secret,id=package_tool --mount=type=secret,id=runtime_proxy \
             --mount=type=secret,id=package_ca --mount=type=tmpfs,target=/tmp \
             HOME=/tmp NODE_EXTRA_CA_CERTS=/run/secrets/package_ca \
             {NODE} /run/secrets/package_tool install '{}'\n\
             ENV CODEX_CLIENT_VERSION={}\n",
            serde_json::to_string(&self.latest)?,
            self.latest.codex,
        );
        write_new(&context.join("Containerfile"), recipe.as_bytes())?;
        let tag = format!(
            "localhost/caveman-stack:packages-{}-{}",
            current.name,
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        );
        let iid = tmp.path().join("image-id");
        let mut cmd = tool("podman");
        cmd.args([
            "build",
            "--pull=never",
            "--no-cache",
            "--squash-all",
            "--http-proxy=false",
            "--force-rm",
            "--quiet",
            "--iidfile",
        ])
        .arg(&iid)
        .args(["--tag", &tag]);
        for (id, path) in [
            ("package_tool", tool_path),
            ("runtime_proxy", dir.join("runtime-proxy.env")),
            ("package_ca", ca),
        ] {
            cmd.arg("--secret")
                .arg(format!("id={id},src={}", path.display()));
        }
        checked(cmd.arg(context)).context("Pod package build failed")?;
        let id = pull(&tag)?;
        let built = fs::read_to_string(iid)?;
        ensure!(
            built.trim().trim_start_matches("sha256:") == id.strip_prefix("sha256:").unwrap_or(&id)
                && id != current.image_id,
            "unexpected package image ID"
        );
        checked(tool("podman").args([
            "run",
            "--rm",
            "--pull=never",
            "--network=none",
            "--http-proxy=false",
            "--security-opt=no-new-privileges",
            "--cap-drop=ALL",
            "--workdir",
            "/app",
            "--entrypoint",
            "/app/node_modules/.bin/bun",
            &id,
            "-e",
            PROBE,
        ]))
        .context("Pod package build failed: OpenCodex compatibility check")?;
        Ok((tag, id))
    }
}

fn workspace(dir: &Path) -> Result<tempfile::TempDir> {
    let tmp = tempfile::Builder::new()
        .prefix(".packages-")
        .tempdir_in(dir)?;
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700))?;
    Ok(tmp)
}

// Copy public trust anchors only. Never mount the Pod's state or relabel
// certificates that its running Quadlet is already using.
fn trust(dir: &Path, tmp: &Path) -> Result<PathBuf> {
    let certs = dir.join("certs");
    private(&certs, true)?;
    let mut ca = vec![b'\n'];
    for entry in fs::read_dir(certs)? {
        let file = entry?.path();
        if file.file_name().is_some_and(|s| s == "server.crt")
            || !matches!(
                file.extension().and_then(|s| s.to_str()),
                Some("crt" | "pem")
            )
        {
            continue;
        }
        private(&file, false)?;
        ensure!(
            file.metadata()?.len() <= 256 * 1024 && ca.len() <= 4 * 1024 * 1024,
            "invalid CA bundle"
        );
        ca.extend(fs::read(file)?);
        ca.push(b'\n');
    }
    let path = tmp.join("ca.pem");
    write_new(&path, &ca)?;
    Ok(path)
}

pub(super) fn discover(dir: &Path, current: &Instance) -> Result<Plan> {
    let tmp = workspace(dir)?;
    let ca = trust(dir, tmp.path())?;
    let data = checked(
        tool("podman")
            .args([
                "run",
                "--rm",
                "--pull=never",
                "--http-proxy=false",
                "--read-only",
                "--tmpfs",
                "/tmp:rw,size=256m",
                "--security-opt=no-new-privileges",
                "--cap-drop=ALL",
                "--env",
                "HOME=/tmp",
                "--env",
                "NODE_EXTRA_CA_CERTS=/package-ca.pem",
                "--volume",
                &format!("{}:/package-ca.pem:ro,Z", ca.display()),
                "--env-file",
            ])
            .arg(dir.join("runtime-proxy.env"))
            .args([
                "--workdir",
                "/app",
                "--entrypoint",
                NODE,
                &current.image_id,
                "-e",
                TOOL,
                "check",
            ]),
    )
    .context("npm version check failed")?;
    Plan::parse(&data).context("npm version check failed")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_report_before_using_versions_in_a_build() {
        let versions =
            json!({"opencodex":"2.100.35","codex":"0.180.0","caveman":"5.1.0","bun":"1.5.0"});
        let mut row = json!({"ok":true,"changed":false,"current":versions,"latest":versions});
        assert!(!Plan::parse(&row.to_string()).unwrap().changed);
        row["changed"] = true.into();
        assert!(Plan::parse(&row.to_string()).is_err());
        for bad in [
            "0.99.0",
            "1.0",
            "1.2.3-beta.1",
            "01.0.0",
            "1.2.3'",
            "1.2.3\nRUN x",
        ] {
            row["latest"]["codex"] = bad.into();
            assert!(Plan::parse(&row.to_string()).is_err());
        }
        row["latest"]["codex"] = "0.181.0".into();
        assert!(Plan::parse(&row.to_string()).unwrap().changed);
    }
}
