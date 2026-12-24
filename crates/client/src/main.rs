use anyhow::{Context, Result, ensure};
use caveman_client::*;
use clap::{Parser, Subcommand};
use serde_json::json;
use std::{
    io::{self, BufRead},
    path::PathBuf,
};
use zeroize::Zeroizing;

#[derive(Parser)]
#[command(version, about = "Caveman enrollment and client configuration")]
struct Args {
    #[command(subcommand)]
    command: Action,
}
#[derive(Subcommand)]
enum Action {
    /// Create an encrypted per-device profile in the instance owner's account.
    Issue {
        instance: String,
        device: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        admin: bool,
        #[arg(long, default_value_t = 18788)]
        port: u16,
        #[arg(long)]
        password_stdin: bool,
        /// Check the Pod, destination and encryption without registering a device or writing a file.
        #[arg(long)]
        dry_run: bool,
        /// Share model preferences with an active device owned by the same person.
        #[arg(long)]
        same_user_as: Option<String>,
    },
    Devices {
        instance: String,
        #[arg(long)]
        revoke: Option<String>,
    },
    Import {
        file: PathBuf,
        /// Allow this server to receive application account credentials.
        #[arg(long)]
        allow_forward: bool,
        #[arg(long)]
        password_stdin: bool,
    },
    Profiles,
    Activate {
        name: String,
    },
    Forget {
        name: String,
    },
    Apply {
        /// Configure only Codex, including a fresh CODEX_HOME.
        #[arg(long)]
        codex_only: bool,
    },
    /// Approve a short-lived code displayed on the personal OpenCodex page.
    Web {
        /// Read the code from standard input without echoing it.
        #[arg(long)]
        code_stdin: bool,
    },
    Restore,
    Status,
    /// Fetch aggregate counts from this instance.
    Usage,
    Sync,
    /// Apply the current user's catalog and model choice to this device now.
    SyncSettings {
        /// Inspect without changing files or reporting to the gateway.
        #[arg(long, conflicts_with = "force")]
        check: bool,
        /// Back up the local settings and replace conflicting managed fields.
        #[arg(long, requires = "confirm")]
        force: bool,
        /// Confirm replacing local overrides on this device only.
        #[arg(long, requires = "force")]
        confirm: bool,
    },
    /// Show my available models, effective context sizes and device reports.
    MyModels,
    /// Send a single, explicitly approved, billable Codex diagnostic.
    Probe {
        #[arg(long)]
        model: String,
        #[arg(long)]
        confirm: bool,
        #[arg(long)]
        allow_forward: bool,
    },
    /// Save one preference for the current member using the displayed revision.
    ChooseModel {
        #[arg(long)]
        revision: u64,
        #[arg(long, conflicts_with = "reset", required_unless_present = "reset")]
        model: Option<String>,
        #[arg(long)]
        reset: bool,
        #[arg(long)]
        manual: bool,
        #[arg(long)]
        sync_now: bool,
    },
    Compression {
        #[arg(value_parser=["on","off"])]
        mode: String,
    },
    Port {
        port: u16,
    },
    /// Foreground loopback bridge. Use a dedicated user systemd unit on Linux.
    Bridge,
}
fn password(stdin: bool, confirm: bool) -> Result<Zeroizing<String>> {
    if !stdin {
        let p = Zeroizing::new(rpassword::prompt_password("File passphrase: ")?);
        if confirm {
            ensure!(
                p == Zeroizing::new(rpassword::prompt_password("Confirm passphrase: ")?),
                "Passphrases differ"
            )
        }
        return Ok(p);
    }
    read_file_password(io::stdin().lock())
}

fn read_file_password(mut input: impl BufRead) -> Result<Zeroizing<String>> {
    let mut raw = Zeroizing::new(String::new());
    // A submitted blank line is intentional. A closed/missing pipe isn't.
    ensure!(
        input.read_line(&mut raw)? != 0,
        "No passphrase line received"
    );
    if raw.ends_with('\n') {
        raw.pop();
        if raw.ends_with('\r') {
            raw.pop();
        }
    }
    Ok(raw)
}
fn dir(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
        "Invalid instance ID"
    );
    let dir = PathBuf::from(std::env::var_os("HOME").context("No HOME")?)
        .join(".local/share/caveman/instances")
        .join(name);
    ensure!(dir.is_dir() && !dir.is_symlink(), "Instance missing");
    Ok(dir)
}
fn main() -> Result<()> {
    let result = match Args::parse().command {
        Action::Issue {
            instance,
            device,
            out,
            admin,
            port,
            password_stdin,
            dry_run,
            same_user_as,
        } => {
            let dir = dir(&instance)?;
            let pass = password(password_stdin, true)?;
            if dry_run {
                check_issue_for(
                    &dir,
                    &device,
                    &out,
                    &pass,
                    admin,
                    port,
                    same_user_as.as_deref(),
                )?;
                json!({"dry_run":true,"valid":true})
            } else {
                if pass.is_empty() && !password_stdin {
                    eprintln!(
                        "No file password set. Anyone with this file can use its device access."
                    );
                }
                issue_for(
                    &dir,
                    &device,
                    &out,
                    &pass,
                    admin,
                    port,
                    same_user_as.as_deref(),
                )?;
                json!({"issued":device,"admin":admin})
            }
        }
        Action::Devices { instance, revoke } => json!(
            device_status(&dir(&instance)?, revoke.as_deref())?
                .into_iter()
                .map(|(device, revoked)| json!({"device":device,"revoked":revoked}))
                .collect::<Vec<_>>()
        ),
        Action::Profiles => json!(profiles()?),
        Action::Activate { name } => json!({"active":activate(&name)?.name}),
        Action::Import {
            file,
            allow_forward,
            password_stdin,
        } => {
            json!({"imported":import(&file,&password(password_stdin,false)?, |_|allow_forward)?.name})
        }
        Action::Forget { name } => {
            forget(&name)?;
            json!({"removed":name})
        }
        Action::Web { code_stdin } => {
            let p = load()?;
            let code = if code_stdin {
                read_file_password(io::stdin().lock())?
            } else {
                eprintln!(
                    "Open {} on this PC, or {}/opencodex/ with a verified certificate.",
                    portal_url(&p),
                    p.url
                );
                Zeroizing::new(rpassword::prompt_password(
                    "Approve only your own browser. Code: ",
                )?)
            };
            authorize_browser(&p, &code)?;
            json!({"approved":true})
        }
        Action::Apply { codex_only } => {
            let p = load()?;
            if codex_only {
                sync(&p)?;
                apply_codex(&p)?;
            } else {
                apply(&p)?;
            }
            json!({"applied":true,"restartNeeded":true})
        }
        Action::Restore => {
            restore()?;
            json!({"restored":true,"restartNeeded":true})
        }
        Action::Sync => json!({"models":sync(&load()?)?}),
        Action::SyncSettings {
            check,
            force,
            confirm,
        } => {
            let p = load()?;
            if check {
                json!(check_sync(&p)?)
            } else if force {
                ensure!(confirm, "Explicit confirmation required");
                json!(force_sync(&p, None)?)
            } else {
                json!(sync_detailed(&p)?)
            }
        }
        Action::MyModels => model_group(&load()?)?,
        Action::Probe {
            model,
            confirm,
            allow_forward,
        } => {
            ensure!(confirm, "A model request requires --confirm");
            let p = load()?;
            ensure!(
                p.mode != "forward" || allow_forward,
                "Credential forwarding requires --allow-forward"
            );
            let _ =
                diagnostic::execute(p, std::path::Path::new("codex"), Some(&model), |_, en| en)?;
            json!({"verified":true,"provider":"openai"})
        }
        Action::ChooseModel {
            revision,
            model,
            reset: _,
            manual,
            sync_now,
        } => {
            json!({"revision":save_model_group(&load()?,revision,model.as_deref(),!manual,sync_now)?})
        }
        Action::Compression { mode } => {
            set_compression(mode == "on")?;
            json!({"compression":mode,"restartBridge":true})
        }
        Action::Port { port } => {
            set_port(port)?;
            json!({"port":port})
        }
        Action::Usage => usage(&load()?)?,
        Action::Status => {
            let p = load()?;
            json!({"profile":p.name,"mode":p.mode,"applied":is_applied()?,"port":p.port,"compression":p.compression,"admin":p.admin_key.is_some()})
        }
        Action::Bridge => {
            let p = load()?;
            let mut cfg =
                caveman_transport::BridgeConfig::new(&p.url, &p.key).map_err(anyhow::Error::msg)?;
            cfg.compression = p.compression;
            cfg.server_auth = p.mode == "server";
            cfg.local_token = Some(p.local_key.clone());
            cfg.ca_pem = Some(p.ca_pem.as_bytes().to_vec());
            let bridge = caveman_transport::Bridge::new(cfg).map_err(anyhow::Error::msg)?;
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(async move {
                    let socket = tokio::net::TcpListener::bind(("127.0.0.1", p.port)).await?;
                    let _worker = follow_models(p);
                    bridge
                        .serve(socket, async {
                            #[cfg(unix)]
                            if let Ok(mut signal) = tokio::signal::unix::signal(
                                tokio::signal::unix::SignalKind::terminate(),
                            ) {
                                tokio::select! {_=signal.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
                                return;
                            }
                            let _ = tokio::signal::ctrl_c().await;
                        })
                        .await
                })?;
            return Ok(());
        }
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_password_reads_one_exact_line_without_a_length_policy() -> Result<()> {
        for candidate in [
            String::new(),
            (0..6).map(|i| char::from(b'0' + i)).collect(),
            " 한글 ".repeat(2048),
        ] {
            for end in ["\n", "\r\n"] {
                let input = format!("{candidate}{end}");
                let value = read_file_password(input.as_bytes())?;
                assert!(value.as_str() == candidate);
            }
        }
        assert!(read_file_password(&[][..]).is_err());
        Ok(())
    }
}
