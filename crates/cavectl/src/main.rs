//! Per-account management. All external commands have fixed executables
//! and argument boundaries. No shell or service reachable over the network.
#[cfg(all(test, not(unix)))]
#[path = "lifecycle/connections.rs"]
mod connections;
#[cfg(unix)]
mod host;
#[cfg(unix)]
mod instance;
#[cfg(unix)]
mod lifecycle;
#[cfg(unix)]
mod ports;
#[cfg(any(unix, test))]
mod quadlet;

#[cfg(unix)]
use {
    anyhow::{Context, Result, ensure},
    clap::{Parser, Subcommand},
    instance::{Install, Layout, Name},
    std::{env, process::Command},
};

#[cfg(unix)]
#[derive(Parser)]
#[command(version, about = "Manage isolated Caveman instances as the SSH user")]
struct Cli {
    #[arg(long, global = true, help = "Print machine-readable results")]
    json: bool,
    #[command(subcommand)]
    action: Action,
}

#[cfg(unix)]
#[derive(Subcommand)]
enum Action {
    /// Create an account-owned Quadlet and start the pinned image.
    Install(Install),
    List,
    Status {
        name: Name,
    },
    /// Check local dependencies, permissions, ports and health.
    Doctor,
    Start {
        name: Name,
    },
    Stop {
        name: Name,
    },
    /// Inspect a Pod's LAN path or manage explicitly approved access from this SSH client.
    Network(lifecycle::network::Request),
    /// Reconcile only a previously approved outbound policy (system timer).
    RefreshOutbound {
        name: Name,
        #[arg(long)]
        fingerprint: String,
    },
    /// Unregister one Pod. Retain its complete data in the owner's private archive.
    Delete {
        name: Name,
        /// Repeat the exact Pod name to confirm.
        #[arg(long)]
        confirm: Name,
        /// Remove the bundled image only when no remaining Pod or container needs it.
        #[arg(long)]
        remove_image: bool,
        /// Certificate fingerprint of the selected instance from list --json.
        #[arg(long)]
        fingerprint: String,
    },
    Restart {
        name: Name,
    },
    /// Start browser login in the container and keep this session open.
    Login {
        name: Name,
    },
    /// Read a single localhost redirect URL from stdin in a second session.
    LoginCallback {
        name: Name,
    },
    LoginStatus {
        name: Name,
    },
    /// Inspect or connect one person's Pod without exposing a new HTTP listener.
    PodTools {
        name: Name,
        #[arg(value_enum)]
        task: lifecycle::pod_tools::Task,
        /// Pinned DER SHA-256 returned by list --json. Fails closed after replacement.
        #[arg(long)]
        fingerprint: String,
    },
    /// Discover and apply stable Pod packages, or deploy an explicit image.
    Update {
        name: Name,
        /// Use an explicit local/registry image instead of resolving npm packages.
        #[arg(long, conflicts_with_all = ["latest", "check"])]
        image: Option<String>,
        /// Resolve the latest stable Pod packages at execution time (default).
        #[arg(long)]
        latest: bool,
        /// Compare installed versions with npm without building or restarting.
        #[arg(long, conflicts_with_all = ["latest", "force"])]
        check: bool,
        /// Refuse a replacement Pod with the same name.
        #[arg(long)]
        fingerprint: Option<String>,
        /// Interrupt active requests after maintenance begins. Default waits up to 30 minutes.
        #[arg(long)]
        force: bool,
    },
    /// Restore the most recent known-good backup.
    Rollback {
        name: Name,
        /// Retain the current connection settings and data, changing only the image.
        #[arg(long)]
        image_only: bool,
        /// Refuse a replacement Pod with the same name.
        #[arg(long)]
        fingerprint: Option<String>,
    },
    /// Inspect or update the SSH user's preinstalled CLI, independently of Pod Codex.
    HostCodex {
        #[command(subcommand)]
        action: host::Action,
    },
}

#[cfg(unix)]
fn tool(program: &str) -> Command {
    if !rustix::process::geteuid().is_root() {
        return Command::new(program);
    }
    // Root's system units must use the local system manager and rootful
    // Podman store, irrespective of SSH PATH or remote connection overrides.
    let mut cmd = Command::new(std::path::Path::new("/usr/bin").join(program));
    cmd.env_clear()
        .env("HOME", "/root")
        .env("USER", "root")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("LC_ALL", "C");
    cmd
}

#[cfg(unix)]
fn checked(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command
        .output()
        .with_context(|| format!("could not run {program}"))?;
    // Never echo subprocess output on failure. It may contain secrets or OAuth URLs.
    ensure!(
        output.status.success(),
        "{program} failed ({})",
        output.status
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(unix)]
fn main() -> Result<()> {
    let cli = Cli::parse();
    ensure!(
        cfg!(all(target_os = "linux", target_arch = "x86_64")),
        "Linux x86_64 required"
    );
    let paths = Layout::new(env::var_os("HOME").context("HOME is missing")?.into())?;
    if let Action::HostCodex { action } = cli.action {
        return host::run(&paths.home, action, cli.json);
    }
    lifecycle::run(paths, cli)
}

#[cfg(not(unix))]
fn main() {
    eprintln!("cavectl requires Linux x86_64");
    std::process::exit(1);
}
