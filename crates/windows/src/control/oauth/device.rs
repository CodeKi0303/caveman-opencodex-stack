//! Use the installed CLI's account API. It owns the local HTTP listener and
//! the credential store. No browser cookie or token is sent to the presentation layer.
use super::*;
use serde_json::json;
const FRAME: u64 = 128 * 1024;
struct Login {
    child: Child,
    events: Receiver<Zeroizing<Vec<u8>>>,
    pending: Option<String>,
}
impl Login {
    fn open(bin: &std::path::Path) -> Result<Self> {
        let mut child = win_cli::session_command(bin)
            .args([
                "app-server",
                "--stdio",
                "-c",
                "check_for_update_on_startup=false",
                "-c",
                "analytics.enabled=false",
                "-c",
                "features.apps=false",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| fail("login_start"))?;
        let stream = child.stdout.take().context("CLI channel unavailable")?;
        let (tx, events) = mpsc::sync_channel(12);
        thread::spawn(move || {
            let mut src = BufReader::new(stream);
            loop {
                let mut line = Zeroizing::new(Vec::new());
                if src
                    .by_ref()
                    .take(FRAME + 1)
                    .read_until(b'\n', &mut line)
                    .is_err()
                    || line.is_empty()
                    || line.len() > FRAME as usize
                    || line.last() != Some(&b'\n')
                    || tx.send(line).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            events,
            pending: None,
        })
    }
    fn send(&mut self, data: Value) -> Result<()> {
        let input = self.child.stdin.as_mut().ok_or_else(|| fail("transport"))?;
        serde_json::to_writer(&mut *input, &data).map_err(|_| fail("transport"))?;
        input
            .write_all(b"\n")
            .and_then(|_| input.flush())
            .map_err(|_| fail("transport"))
    }
    fn message(&mut self, deadline: Instant) -> Result<Value> {
        while Instant::now() < deadline {
            if phase() == CANCELLING {
                return Err(fail("cancelled"));
            }
            match self.events.recv_timeout(Duration::from_millis(100)) {
                Ok(bytes) => return serde_json::from_slice(&bytes).map_err(|_| fail("transport")),
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Err(fail("transport")),
            }
        }
        Err(fail("expired"))
    }
    fn rpc(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let until = Instant::now() + Duration::from_secs(30);
        loop {
            let mut event = self.message(until)?;
            if event["id"] != id {
                continue;
            }
            ensure!(event["result"].is_object(), "{}", problem("login_start"));
            return Ok(event["result"].take());
        }
    }
    fn begin(&mut self) -> Result<Option<Zeroizing<String>>> {
        self.rpc(
            1,
            "initialize",
            json!({"clientInfo":{"name":"caveman_login","version":"1.0"},"capabilities":{}}),
        )?;
        self.send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}))?;
        let prior = self.rpc(2, "account/read", json!({"refreshToken":false}))?;
        ensure!(prior.get("account").is_some(), "{}", problem("unconfirmed"));
        if !prior["account"].is_null() {
            return Ok(None);
        }
        let mut result = self.rpc(3, "account/login/start", json!({"type":"chatgpt"}))?;
        self.pending = Some(
            result["loginId"]
                .as_str()
                .filter(|v| !v.is_empty() && v.len() <= 256)
                .ok_or_else(|| fail("login_start"))?
                .to_owned(),
        );
        ensure!(result["type"] == "chatgpt", "{}", problem("login_start"));
        let Value::String(raw) = result["authUrl"].take() else {
            return Err(fail("login_url"));
        };
        let url = Zeroizing::new(raw);
        authorization_state(&url).ok_or_else(|| fail("login_url"))?;
        Ok(Some(url))
    }
    fn wait_for_approval(&mut self) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(240);
        loop {
            let e = self.message(until)?;
            if e["method"] == "account/login/completed"
                && e["params"]["loginId"].as_str() == self.pending.as_deref()
            {
                self.pending = None;
                ensure!(e["params"]["success"] == true, "{}", problem("denied"));
                return Ok(());
            }
        }
    }
}
impl Drop for Login {
    fn drop(&mut self) {
        if let Some(id) = self.pending.take() {
            let _=self.send(json!({"jsonrpc":"2.0","id":4,"method":"account/login/cancel","params":{"loginId":id}}));
        }
        drop(self.child.stdin.take());
        for _ in 0..45 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
pub(super) fn run(h: usize, bin: &std::path::Path) -> Result<()> {
    let mut channel = Login::open(bin)?;
    if let Some(url) = channel.begin()? {
        transition(h, PREPARE, BROWSER)?;
        open_browser(h as HWND, &url)?;
        drop(url);
        channel.wait_for_approval()?;
        transition(h, BROWSER, EXCHANGE)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires the bundled native CLI and a fresh isolated login profile. Never opens a browser"]
    fn native_browser_challenge_and_cancel() -> Result<()> {
        ensure!(std::env::var("CAVEMAN_TEST_CLI_BUNDLE").is_ok());
        let home = PathBuf::from(std::env::var_os("CODEX_HOME").context("temp home")?);
        ensure!(
            home.file_name().is_some_and(|s| s == "cli-empty-auth")
                && !home.join("auth.json").exists()
        );
        let bin =
            PathBuf::from(std::env::var_os("CAVEMAN_TEST_CLI_PROGRAM").context("CLI test file")?);
        ensure!(win_cli::login_status(&bin)? == Some(false));
        let mut channel = Login::open(&bin)?;
        let url = channel.begin()?.context("No sign-in request")?;
        ensure!(authorization_state(&url).is_some());
        let id = channel.pending.take().context("Missing request ID")?;
        let ack = channel.rpc(4, "account/login/cancel", json!({"loginId":id}))?;
        ensure!(ack["status"] == "canceled" || ack["status"] == "cancelled");
        drop(channel);
        ensure!(win_cli::login_status(&bin)? == Some(false) && !home.join("auth.json").exists());
        Ok(())
    }
}
