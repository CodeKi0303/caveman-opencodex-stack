//! OpenCodex comparison values are valid only inside one update. Never put
//! them, the API reply, or provider names / addresses in a receipt or log.
use anyhow::{Result, ensure};
use serde::Deserialize;
use std::collections::BTreeSet;

const LIMIT: usize = 768 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Snapshot {
    version: u8,
    settings: String,
    providers: Vec<String>,
    clients: Vec<String>,
    accounts: Vec<String>,
    shared: bool,
    main: bool,
}

impl Snapshot {
    pub(super) fn decode(data: &[u8]) -> Result<Self> {
        ensure!(data.len() <= LIMIT, "connection snapshot too large");
        let s: Self = serde_json::from_slice(data)
            .map_err(|_| anyhow::anyhow!("invalid connection snapshot"))?;
        fn valid(v: &str) -> bool {
            v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit())
        }
        let rows = |v: &[String], max| {
            v.len() <= max
                && v.iter().all(|d| valid(d))
                && v.iter().collect::<BTreeSet<_>>().len() == v.len()
        };
        ensure!(
            s.version == 1
                && valid(&s.settings)
                && !s.providers.is_empty()
                && rows(&s.providers, 2048)
                && rows(&s.accounts, 4096)
                && rows(&s.clients, 4096),
            "invalid connection snapshot"
        );
        Ok(s)
    }
    fn retains(&self, before: &Self) -> bool {
        let includes = |new: &[String], old: &[String]| {
            let set = new.iter().collect::<BTreeSet<_>>();
            old.iter().all(|e| set.contains(e))
        };
        self.settings == before.settings
            && (!before.shared || self.shared)
            && (!before.main || self.main)
            && includes(&self.providers, &before.providers)
            && includes(&self.clients, &before.clients)
            && includes(&self.accounts, &before.accounts)
    }
}

#[cfg(unix)]
pub(super) use linux::Guard;
#[cfg(unix)]
mod linux {
    use super::{LIMIT, Snapshot};
    use crate::{instance::Name, tool};
    use anyhow::{Context, Result, ensure};
    use std::{
        fs::File,
        io::{Read, Write},
        process::Stdio,
        time::{Duration, Instant},
    };
    use zeroize::Zeroizing;

    const CHECK: &str = include_str!("connections.cjs");

    pub struct Guard {
        challenge: Zeroizing<[u8; 32]>,
        before: Snapshot,
    }

    fn capture(name: &Name, challenge: &[u8]) -> Result<Snapshot> {
        // Bound the Podman invocation as well as the in-container HTTP call.
        let mut proc = tool("/usr/bin/timeout")
            .args([
                "--kill-after=3s",
                "20s",
                "podman",
                "exec",
                "-i",
                &format!("caveman-{name}"),
            ])
            .args(["/usr/local/bin/node", "-e", CHECK])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let result = (|| -> Result<_> {
            proc.stdin
                .take()
                .context("missing input pipe")?
                .write_all(challenge)?;
            let mut raw = Zeroizing::new(Vec::new());
            proc.stdout
                .take()
                .context("missing result pipe")?
                .take(LIMIT as u64 + 1)
                .read_to_end(&mut raw)?;
            let snapshot = Snapshot::decode(&raw)?;
            ensure!(proc.wait()?.success(), "connection probe unavailable");
            Ok(snapshot)
        })();
        if result.is_err() {
            let _ = proc.kill();
            let _ = proc.wait();
        }
        result
    }

    impl Guard {
        pub fn capture(name: &Name) -> Result<Self> {
            let mut challenge = Zeroizing::new([0; 32]);
            File::open("/dev/urandom")?.read_exact(&mut *challenge)?;
            let before =
                capture(name, challenge.as_slice()).context("connection preflight failed")?;
            Ok(Self { challenge, before })
        }
        pub fn verify(&self, name: &Name) -> Result<()> {
            // A listening gateway can precede OpenCodex's management route.
            // Retry a transient read once, never accept a changed connection.
            let begin = Instant::now();
            let mut result = capture(name, self.challenge.as_slice());
            if result.is_err() && begin.elapsed() < Duration::from_secs(4) {
                std::thread::sleep(Duration::from_millis(500));
                result = capture(name, self.challenge.as_slice());
            }
            let after = result.context("cannot verify preserved connections")?;
            ensure!(after.retains(&self.before), "OpenCodex connections changed");
            Ok(())
        }
        pub fn count(&self) -> usize {
            self.before.providers.len()
        }
        pub fn shared(&self) -> bool {
            self.before.shared
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    fn row() -> Value {
        json!({"version":1,"providers":["a".repeat(64),"b".repeat(64)],"clients":["c".repeat(64)],
        "accounts":["d".repeat(64)],"settings":"e".repeat(64),"main":true,"shared":true})
    }
    fn decode(v: &Value) -> Result<Snapshot> {
        Snapshot::decode(&serde_json::to_vec(v).unwrap())
    }
    #[test]
    fn preserve_each_connection_not_just_the_count() {
        let old = decode(&row()).unwrap();
        let mut new = row();
        new["providers"] = json!(["b".repeat(64), "a".repeat(64), "f".repeat(64)]);
        assert!(decode(&new).unwrap().retains(&old));
        for (key, val) in [
            ("providers", json!(["f".repeat(64), "a".repeat(64)])),
            ("clients", json!([])),
            ("accounts", json!([])),
            ("main", json!(false)),
            ("settings", json!("f".repeat(64))),
            ("shared", json!(false)),
        ] {
            let mut bad = row();
            bad[key] = val;
            assert!(!decode(&bad).unwrap().retains(&old), "{key}");
        }
    }
    #[test]
    fn malformed_and_unprojected_results_are_rejected() {
        for (key, val) in [
            ("providers", json!([])),
            ("providers", json!(["a".repeat(64), "a".repeat(64)])),
            ("clients", json!(["bad"])),
            ("unknown", json!("unexpected")),
            ("version", json!(3)),
        ] {
            let mut bad = row();
            bad[key] = val;
            assert!(decode(&bad).is_err());
        }
        assert!(Snapshot::decode(&vec![b' '; LIMIT + 1]).is_err());
    }
}
