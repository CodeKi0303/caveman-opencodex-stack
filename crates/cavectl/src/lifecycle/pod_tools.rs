//! Owned container only. Secrets cross SSH and podman on stdin, never in a
//! command, a Quadlet environment variable, or a reusable Windows profile.
use super::*;
use zeroize::Zeroizing;

#[derive(clap::ValueEnum, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    /// Read installed versions, Codex login, and OpenCodex recognition separately.
    Components,
    /// Start interactive device authorization in this SSH terminal.
    Login,
    /// Add a separate OAuth account to the OpenCodex pool. Private UI pipe only.
    PoolLogin,
    /// Sign in the Pod's main Codex CLI using its browser flow. Private UI pipe only.
    BrowserLogin,
    /// Switch only the built-in OpenAI provider of a server-auth Pod to pool mode.
    EnablePool,
    /// End only the Pod's CLI login. Other registered accounts may remain.
    Logout,
    /// Validate an OpenAI-compatible URL and catalog. Read JSON on stdin.
    Test,
    /// Register one new provider, preserving existing providers. JSON on stdin.
    Add,
    /// Send one explicit Pod Codex diagnostic. Read the exact model on stdin.
    Probe,
}

const TOOL: &str = concat!(
    include_str!("pod_tools.cjs"),
    "\n",
    include_str!("pod_oauth.cjs")
);

pub(super) fn run(
    paths: &Layout,
    name: Name,
    task: Task,
    fingerprint: &str,
    json: bool,
) -> Result<()> {
    let instance = paths.read(&name)?;
    ensure!(
        hex_digest(fingerprint) && instance.fingerprint_sha256 == fingerprint,
        "Pod identity changed; refresh the Pod list"
    );
    check_system_unit(&name)?;
    ensure!(active(&name)?, "Pod not running");
    verify_container(&name, false)?;
    if matches!(
        task,
        Task::PoolLogin | Task::BrowserLogin | Task::EnablePool
    ) {
        ensure!(
            instance.auth == "server",
            "Pod uses per-device authentication"
        );
    }
    if matches!(task, Task::PoolLogin | Task::BrowserLogin) {
        // One private SSH channel for the whole transaction. Keep the owner
        // lock until exchange or cancellation. No desktop callback forwarding.
        ensure!(
            !json && !io::stdin().is_terminal() && !io::stdout().is_terminal(),
            "Start browser authorization from Control Room"
        );
        let mode = if task == Task::PoolLogin {
            "pool-login"
        } else {
            "browser-login"
        };
        let ok = pod_exec(&name, true)
            .args(["/usr/local/bin/node", "-e", TOOL, mode])
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::null())
            .status()?;
        ensure!(ok.success(), "Browser authorization stopped");
        return Ok(());
    }
    if matches!(task, Task::Login | Task::Logout) {
        ensure!(
            instance.auth == "server",
            "Pod uses per-device authentication"
        );
        let mut cmd = pod_exec(&name, false);
        cmd.arg(CODEX).stdin(Stdio::null());
        if task == Task::Login {
            ensure!(
                !json,
                "Device authorization requires a private login console"
            );
            cmd.args(["login", "--device-auth"]);
        } else {
            cmd.arg("logout")
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        ensure!(cmd.status()?.success(), "Pod Codex login operation failed");
        if task == Task::Logout && json {
            println!("{}", json!({"ok":true}));
        }
        return Ok(());
    }
    let action = match task {
        Task::Components => "components",
        Task::EnablePool => "enable-pool",
        Task::Test => "test",
        Task::Add => "add",
        Task::Probe => "probe",
        _ => unreachable!(),
    };
    let stdin = !matches!(task, Task::Components | Task::EnablePool);
    let mut payload = Zeroizing::new(Vec::new());
    if stdin {
        ensure!(
            !io::stdin().is_terminal(),
            "Use the app or provide JSON on a private stdin pipe"
        );
        io::stdin()
            .lock()
            .take(16385)
            .read_until(b'\n', &mut payload)?;
        ensure!(
            !payload.is_empty() && payload.len() <= 16384,
            "Invalid Pod request length"
        );
    }
    let mut child = pod_exec(&name, stdin)
        .args(["/usr/local/bin/node", "-e", TOOL, action])
        .stdin(if stdin { Stdio::piped() } else { Stdio::null() })
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let sent = child
        .stdin
        .take()
        .map(|mut pipe| pipe.write_all(&payload))
        .transpose();
    drop(payload);
    let result = child.wait_with_output()?;
    sent?;
    ensure!(
        result.status.success() && result.stdout.len() <= 4096,
        "Pod tool unavailable; verify the installed server image"
    );
    let report: Value =
        serde_json::from_slice(&result.stdout).context("Invalid Pod tool result")?;
    ensure!(report["ok"].is_boolean(), "Invalid Pod tool result");
    if json {
        println!("{report}");
    } else {
        ensure!(
            report["ok"] == true,
            "Pod operation failed ({})",
            report["code"].as_str().unwrap_or("unknown")
        );
        println!("{}", serde_json::to_string_pretty(&report)?);
    }
    Ok(())
}
