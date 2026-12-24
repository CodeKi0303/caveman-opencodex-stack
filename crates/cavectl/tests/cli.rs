#![cfg(target_os = "linux")]
use serde_json::Value;
use std::{
    fs::{self, Permissions},
    net::TcpListener,
    os::unix::{
        fs::{MetadataExt, PermissionsExt, symlink},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn script(path: &Path, body: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

// Only mock processes are available for service management. Every test uses a
// fresh HOME. Drop root in containerized CI to exercise the real user boundary.
struct Sandbox {
    _dir: tempfile::TempDir,
    home: PathBuf,
    bin: PathBuf,
}
fn controller_binary() -> PathBuf {
    let binary = Path::new(env!("CARGO_BIN_EXE_cavectl"));
    // The build host can be Windows when this test is copied into a Linux sandbox.
    if binary.is_absolute() {
        binary.to_path_buf()
    } else {
        std::env::current_exe().unwrap().with_file_name("cavectl")
    }
}
impl Sandbox {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let bin = temp.path().join("bin");
        let home = temp.path().join("home");
        fs::create_dir(&bin).unwrap();
        fs::create_dir(&home).unwrap();
        fs::set_permissions(temp.path(), Permissions::from_mode(0o755)).unwrap();
        if rustix::process::geteuid().is_root() {
            std::os::unix::fs::chown(&home, Some(65534), Some(65534)).unwrap();
        }
        fs::copy(controller_binary(), bin.join("cavectl")).unwrap();
        for binary in ["openssl", "touch", "rm", "mkdir", "ln", "chmod", "cat"] {
            symlink(format!("/usr/bin/{binary}"), bin.join(binary)).unwrap();
        }
        script(
            &bin.join("systemctl"),
            r#"
echo "$*" >> "$HOME/events"
case "$2" in
  show)
    if test "$4" = --value; then echo not-found; exit 4; fi
    base=$(printf %s "$4" | /usr/bin/cut -d. -f1)
    echo "SourcePath=$HOME/.config/containers/systemd/$base.container"
    echo "FragmentPath=/run/user/$(/usr/bin/id -u)/systemd/generator/$4"
    echo LoadState=loaded
    if test -f "$HOME/active"; then echo ActiveState=active; else echo ActiveState=inactive; fi ;;
  start|restart)
    if test -f "$HOME/reject"; then rm "$HOME/reject"; exit 1; fi
    if test -f "$HOME/rewrite-model"; then
      rm "$HOME/rewrite-model"
      printf 'replacement' > "$HOME/.local/share/caveman/instances/alpha/state/model"
      touch "$HOME/.local/share/caveman/instances/alpha/state/incompatible"
    fi
    touch "$HOME/active" ;;
  stop) rm -f "$HOME/active" "$HOME/busy" ;;
  is-active) test -f "$HOME/active" ;;
  daemon-reload|show-environment) ;;
  *) exit 99 ;;
esac"#,
        );
        script(
            &bin.join("podman"),
            r#"
if test "$1 $2" = 'exec --env'; then
    test "$3 $4 $5 $6" = 'HTTPS_PROXY --env https_proxy caveman-alpha' || exit 40
    test "$HTTPS_PROXY" = "$https_proxy" || exit 41
    case "$*" in *example.test*) exit 42;; esac
    if test -f "$HOME/reject-trial"; then echo 'https denied'; else echo 'tls 200'; fi
    exit
fi
if test "$1 $2" = 'exec caveman-alpha' && test "$3" = '/app/node_modules/.bin/bun'; then
    if test -f "$HOME/reject-live"; then echo 'https reset'; exit; fi
    case "$(cat "$HOME/.local/share/caveman/instances/alpha/runtime-proxy.env")" in
        *HTTPS_PROXY=*) echo 'tls 200';; *) echo 'https reset';;
    esac
    exit
fi
if test "$1 $2" = 'exec -i' && test "$4" = '/usr/local/bin/node'; then
    cat >/dev/null
    state="$HOME/.local/share/caveman/instances/alpha/state"
    test -f "$state/maintenance" && test -f "$HOME/active" || exit 31
    test ! -f "$HOME/probe-failed" || exit 32
    n=1
    if test -f "$state/incompatible"; then n=2; fi
    echo 'connection-check' >> "$HOME/events"
    printf '{"version":1,"providers":["%064d"],"accounts":[],"clients":[],"shared":true,"settings":"%064d","main":false}\n' "$n" 3
    exit
fi
if test "$1 $2" = 'run --rm'; then
    case "$*" in
        *'--entrypoint /app/node_modules/.bin/bun '*)
            case "$*" in *--network=none*startServer*) ;; *) exit 66;; esac
            echo opencodex-probe >> "$HOME/events"
            test ! -f "$HOME/probe-fail" || exit 67
            exit ;;
        *'--entrypoint /usr/local/bin/node '*)
            echo npm-check >> "$HOME/events"
            case "$*" in *--pull=never*--read-only*--env-file*runtime-proxy.env*' check') ;; *) exit 61;; esac
            case "$*" in *'/state:'*|*'/secrets:'*|*'fixture:password'*) exit 62;; esac
            if test -f "$HOME/npm-fail"; then echo private-npm-details >&2; exit 63; fi
            now='{"opencodex":"2.100.22","caveman":"5.1.0","codex":"0.177.3","bun":"1.4.4"}'
            next=$now
            changed=false
            if test -f "$HOME/new-version"; then
                next='{"opencodex":"2.100.35","caveman":"5.1.0","codex":"0.180.0","bun":"1.5.0"}'
                changed=true
            fi
            printf '{"ok":true,"changed":%s,"current":%s,"latest":%s}\n' "$changed" "$now" "$next"
            exit ;;
    esac
fi
if test "$1" = build; then
    case "$*" in *--pull=never*--http-proxy=false*'--secret id=runtime_proxy,src='*runtime-proxy.env*) ;; *) exit 64;; esac
    echo npm-build >> "$HOME/events"
    test ! -f "$HOME/build-fail" || exit 65
    while test "$1" != --iidfile; do shift; done
    printf 'sha256:%064d\n' 3 > "$2"
    for context in "$@"; do :; done
    cat "$context/Containerfile" > "$HOME/recipe"
    exit
fi
echo "$*" >> "$HOME/events"
case "$1 $2" in
  'exec -i') cat > "$HOME/callback" ;;
  'container exists') test -f "$HOME/active" ;;
  'container inspect') echo alpha ;;
  'image inspect') case "$*" in *localhost/caveman-stack:packages-*) printf '%064d\n' 3 ;; *) printf '%064d\n' 1 ;; esac ;;
  'image save') touch "$4" ;;
  'image load') test -f "$4" ;;
  'pull --quiet') printf '%064d\n' 2 ;;
  'run --rm'|'exec caveman-alpha') echo 'codex-cli 1.0.0' ;;
  *) exit 99 ;;
esac"#,
        );
        script(
            &bin.join("curl"),
            r#"
test ! -e "$HOME/unhealthy" || exit 22
flag=false
test ! -f "$HOME/.local/share/caveman/instances/alpha/state/maintenance" || flag=true
active=0
if test "$flag" = true && test -f "$HOME/busy"; then
  test ! -f "$HOME/polled" || exit 22
  touch "$HOME/polled"
  active=2
fi
printf '{"ok":true,"service":"caveman-lan-gateway","maintenance":%s,"active_requests":%s}\n' "$flag" "$active""#,
        );
        Self {
            _dir: temp,
            home,
            bin,
        }
    }

    fn cmd(&self) -> Command {
        let mut cmd = Command::new(self.bin.join("cavectl"));
        cmd.env_clear()
            .env("HOME", &self.home)
            .env("PATH", &self.bin)
            .arg("--json");
        if rustix::process::geteuid().is_root() {
            cmd.uid(65534).gid(65534);
        }
        cmd
    }

    fn output(&self, args: &[&str], ok: bool) -> Output {
        let out = self.cmd().args(args).output().unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    fn ok(&self, args: &[&str]) -> Value {
        let out = self.output(args, true);
        serde_json::from_slice(&out.stdout).unwrap()
    }

    fn dir(&self) -> PathBuf {
        self.home.join(".local/share/caveman/instances/alpha")
    }

    fn install(&self) -> Value {
        self.ok(&[
            "install",
            "alpha",
            "--bind",
            "127.0.0.1",
            "--image",
            "localhost/caveman:test",
        ])
    }
}

#[test]
fn root_instance_commands_refuse_redirected_home_before_access() {
    if !rustix::process::geteuid().is_root() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    for args in [
        &["list"][..],
        &["install", "alpha", "--bind", "127.0.0.1", "--dry-run"],
        &["start", "alpha"],
    ] {
        let output = Command::new(controller_binary())
            .env_clear()
            .env("HOME", temp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains("HOME=/root"));
    }
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn dry_run_and_port_policy() {
    let s = Sandbox::new();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let busy = listener.local_addr().unwrap().port().to_string();
    let valid = s.ok(&["install", "alpha", "--bind", "127.0.0.1", "--dry-run"]);
    assert_eq!(valid["dry_run"], true);
    assert!(valid["admin_port"].is_null());
    let fallback = s.ok(&[
        "install",
        "alpha",
        "--bind",
        "127.0.0.1",
        "--port",
        &busy,
        "--admin-port",
        &busy,
        "--allow-port-fallback",
        "--dry-run",
    ]);
    let gateway = fallback["port"].as_u64().unwrap();
    let admin = fallback["admin_port"].as_u64().unwrap();
    assert_ne!(gateway, admin);
    assert!((18787..19787).contains(&gateway) && (18801..19801).contains(&admin));
    assert_ne!(gateway.to_string(), busy);
    assert_ne!(admin.to_string(), busy);
    let auto = s.ok(&[
        "install",
        "alpha",
        "--bind",
        "127.0.0.1",
        "--port",
        "auto",
        "--admin-port",
        "auto",
        "--dry-run",
    ]);
    assert_ne!(auto["port"], auto["admin_port"]);
    s.output(
        &[
            "install",
            "alpha",
            "--bind",
            "127.0.0.1",
            "--admin-port",
            &busy,
            "--dry-run",
        ],
        false,
    );
    assert!(valid["port"].as_u64().unwrap() >= 18787);
    for args in [
        vec!["install", "alpha", "--bind", "0.0.0.0", "--dry-run"],
        vec!["install", "alpha", "--bind", "8.8.8.8", "--dry-run"],
        vec!["install", "../alpha", "--bind", "127.0.0.1", "--dry-run"],
        vec![
            "install",
            "alpha",
            "--bind",
            "127.0.0.1",
            "--port",
            &busy,
            "--dry-run",
        ],
        vec![
            "install",
            "alpha",
            "--bind",
            "127.0.0.1",
            "--port",
            "18800",
            "--admin-port",
            "18800",
            "--dry-run",
        ],
        vec![
            "install",
            "alpha",
            "--bind",
            "127.0.0.1",
            "--image",
            "localhost/myimage:tag\nExec=evil",
            "--dry-run",
        ],
    ] {
        s.output(&args, false);
    }
    assert_eq!(fs::read_dir(&s.home).unwrap().count(), 0);
}

#[test]
fn isolated_install_no_clobber_and_rollback() {
    let s = Sandbox::new();
    let new = s.install();
    let dir = s.dir();
    assert_eq!(new["active"], true);
    assert_eq!(new["fingerprint_sha256"].as_str().unwrap().len(), 64);
    let secrets = dir.join("secrets");
    let key = fs::read(secrets.join("gateway-key")).unwrap();
    assert_eq!(key.len(), 64);
    assert_ne!(key, fs::read(secrets.join("admin-key")).unwrap());
    for file in ["server.key", "gateway-key", "admin-key", "devices.json"] {
        assert_eq!(fs::metadata(secrets.join(file)).unwrap().mode() & 0o077, 0);
    }
    let unit = fs::read_to_string(
        s.home
            .join(".config/containers/systemd/caveman-alpha.container"),
    )
    .unwrap();
    assert!(unit.contains("Network=slirp4netns"));
    assert!(unit.contains("WantedBy=default.target"));
    let events = fs::read_to_string(s.home.join("events")).unwrap();
    assert!(events.contains("--user start caveman-alpha.service"));
    assert!(!events.contains("--system"));
    assert!(unit.contains("HealthCmd=/app/caveman-supervisor health"));
    assert!(unit.contains("HealthOnFailure=kill"));
    assert!(unit.contains("Restart=on-failure"));
    assert_eq!(unit.matches("PublishPort=").count(), 1);
    assert!(!unit.contains("1455"));
    assert!(!unit.contains(std::str::from_utf8(&key).unwrap()));
    s.output(&["install", "alpha", "--bind", "127.0.0.1"], false);
    s.ok(&["stop", "alpha"]);
    let beta = s.ok(&["install", "beta", "--bind", "127.0.0.1", "--dry-run"]);
    assert_ne!(beta["port"], new["port"]);
    s.ok(&["start", "alpha"]);
    assert_eq!(s.ok(&["list"])[0]["name"], "alpha");
    let state = dir.join("state");
    fs::write(state.join("sentinel"), "before").unwrap();
    let fresh = s.ok(&["update", "alpha", "--image", "ghcr.io/example/caveman:v2"]);
    assert_ne!(new["image_id"], fresh["image_id"]);
    assert!(!state.join("maintenance").exists());
    fs::write(state.join("sentinel"), "after").unwrap();
    let restored = s.ok(&["rollback", "alpha"]);
    assert_eq!(restored["image_id"], new["image_id"]);
    assert_eq!(
        fs::read_to_string(state.join("sentinel")).unwrap(),
        "before"
    );
    assert_eq!(fs::read(secrets.join("gateway-key")).unwrap(), key);
    assert_eq!(fs::read_dir(dir.join("backups")).unwrap().count(), 2);
    fs::write(s.home.join("reject"), "simulate startup failure").unwrap();
    s.output(
        &["update", "alpha", "--image", "ghcr.io/example/caveman:v3"],
        false,
    );
    assert_eq!(s.ok(&["status", "alpha"])["image_id"], new["image_id"]);
    assert_eq!(
        fs::read_to_string(state.join("sentinel")).unwrap(),
        "before"
    );
    assert!(s.home.join("active").exists());
}

#[test]
fn package_preview_noop_and_upgrade_use_live_resolution_and_normal_recovery() {
    let s = Sandbox::new();
    let before = s.install();
    let pin = before["fingerprint_sha256"].as_str().unwrap();
    let preview = ["update", "alpha", "--check", "--fingerprint", pin];
    let apply = ["update", "alpha", "--latest", "--fingerprint", pin];
    let receipt = s.dir().join("instance.json");
    let original = fs::read(&receipt).unwrap();
    let events = || fs::read_to_string(s.home.join("events")).unwrap();
    s.output(&["update", "alpha", "--check", "--force"], false);
    s.output(
        &[
            "update",
            "alpha",
            "--latest",
            "--image",
            "localhost/fake:dev",
        ],
        false,
    );
    s.output(
        &[
            "update",
            "alpha",
            "--check",
            "--fingerprint",
            &"a".repeat(64),
        ],
        false,
    );
    assert!(!events().contains("npm-check"));
    assert_eq!(s.ok(&preview)["changed"], false);
    assert_eq!(s.ok(&apply)["deployment"]["mode"], "unchanged");
    fs::write(s.home.join("new-version"), "").unwrap();
    let check = s.ok(&preview);
    assert_eq!(check["changed"], true);
    assert_eq!(check["latest"]["bun"], "1.5.0");
    assert_eq!(fs::read(&receipt).unwrap(), original);
    assert!(!events().contains("npm-build"));
    assert_eq!(fs::read_dir(s.dir().join("backups")).unwrap().count(), 0);
    let updated = s.ok(&apply);
    assert_eq!(updated["deployment"]["mode"], "preserved");
    assert_eq!(updated["image_id"], format!("sha256:{:064}", 3));
    assert_eq!(events().matches("npm-check").count(), 4);
    assert_eq!(events().matches("npm-build").count(), 1);
    assert_eq!(events().matches("opencodex-probe").count(), 1);
    let recipe = fs::read_to_string(s.home.join("recipe")).unwrap();
    assert!(recipe.starts_with(&format!("FROM {:064}\n", 1)));
    assert!(recipe.contains("ENV CODEX_CLIENT_VERSION=0.180.0"));
    assert!(recipe.contains("\"bun\":\"1.5.0\""));
    assert!(!recipe.contains("admin-key"));
    assert_eq!(
        s.ok(&["rollback", "alpha", "--image-only"])["image_id"],
        before["image_id"]
    );
}

#[test]
fn package_lookup_and_build_fail_before_maintenance_and_never_fall_back() {
    let s = Sandbox::new();
    let before = s.install();
    fs::write(s.home.join("new-version"), "").unwrap();
    for marker in ["npm-fail", "build-fail", "probe-fail"] {
        let file = s.home.join(marker);
        fs::write(&file, "").unwrap();
        let result = s.output(&["update", "alpha"], false);
        assert!(!String::from_utf8_lossy(&result.stderr).contains("private-npm-details"));
        assert_eq!(s.ok(&["status", "alpha"])["image_id"], before["image_id"]);
        assert_eq!(fs::read_dir(s.dir().join("backups")).unwrap().count(), 0);
        assert!(!s.dir().join("state/maintenance").exists());
        assert!(
            !fs::read_dir(s.dir())
                .unwrap()
                .flatten()
                .any(|p| p.file_name().to_string_lossy().starts_with(".packages-"))
        );
        assert!(
            !fs::read_to_string(s.home.join("events"))
                .unwrap()
                .contains(" stop ")
        );
        fs::remove_file(file).unwrap();
    }
}

#[test]
fn image_only_rollback_keeps_new_connections_and_rejects_changed_identity() {
    let s = Sandbox::new();
    let original = s.install();
    let pin = original["fingerprint_sha256"].as_str().unwrap();
    let dir = s.dir();
    let state = dir.join("state");
    let devices = fs::read(dir.join("secrets/devices.json")).unwrap();
    let update = [
        "update",
        "alpha",
        "--image",
        "ghcr.io/example/caveman:next",
        "--fingerprint",
        pin,
    ];
    s.output(
        &[
            "update",
            "alpha",
            "--image",
            "ghcr.io/example/caveman:other",
            "--fingerprint",
            &"a".repeat(64),
        ],
        false,
    );
    assert!(s.home.join("active").exists() && !state.join("maintenance").exists());
    assert_eq!(fs::read_dir(dir.join("backups")).unwrap().count(), 0);
    let same = s.ok(&["update", "alpha", "--fingerprint", pin]);
    assert_eq!(same["deployment"]["mode"], "unchanged");
    let next = s.ok(&update);
    assert_eq!(next["deployment"]["mode"], "preserved");
    assert_eq!(next["deployment"]["shared"], true);
    assert_eq!(next["port"], original["port"]);
    assert_eq!(next["auth"], original["auth"]);
    fs::write(state.join("model"), "added-after-update").unwrap();
    let image = s.ok(&["rollback", "alpha", "--image-only", "--fingerprint", pin]);
    assert_eq!(image["deployment"]["mode"], "preserved");
    assert_eq!(image["image_id"], original["image_id"]);
    assert_eq!(image["fingerprint_sha256"], pin);
    assert_eq!(
        fs::read_to_string(state.join("model")).unwrap(),
        "added-after-update"
    );
    assert_eq!(fs::read(dir.join("secrets/devices.json")).unwrap(), devices);
    assert!(!state.join("maintenance").exists());
    assert!(s.home.join("active").exists());
}

#[test]
fn failed_verification_reverts_the_trial_tree_and_keeps_the_service() {
    let s = Sandbox::new();
    let old = s.install();
    let dir = s.dir();
    let state = dir.join("state");
    let model = state.join("model");
    fs::write(&model, "original").unwrap();
    let original = state.metadata().unwrap().ino();
    let args = ["update", "alpha", "--image", "ghcr.io/example/caveman:bad"];
    fs::write(s.home.join("probe-failed"), "").unwrap();
    let pre = s.output(&args, false);
    assert!(String::from_utf8_lossy(&pre.stderr).contains("connection preflight failed"));
    assert!(
        !fs::read_to_string(s.home.join("events"))
            .unwrap()
            .contains("--user stop")
    );
    assert!(!state.join("maintenance").exists());
    fs::remove_file(s.home.join("probe-failed")).unwrap();
    fs::write(s.home.join("rewrite-model"), "").unwrap();
    let failed = s.output(&args, false);
    let error = String::from_utf8_lossy(&failed.stderr);
    assert!(
        error.contains("OpenCodex connections changed")
            && error.contains("previous instance restored")
    );
    assert_eq!(state.metadata().unwrap().ino(), original);
    assert_eq!(fs::read_to_string(model).unwrap(), "original");
    assert!(!state.join("incompatible").exists() && !state.join("maintenance").exists());
    assert!(s.home.join("active").exists());
    assert_eq!(fs::read_dir(dir.join("backups")).unwrap().count(), 0);
    assert_eq!(s.ok(&["status", "alpha"])["image_id"], old["image_id"]);
}

#[test]
fn isolated_host_codex_nvm_update() {
    let s = Sandbox::new();
    let mut setup = s.cmd();
    let fixture = s.bin.join("fixture");
    script(
        &fixture,
        r#"
prefix="$HOME/.nvm/versions/node/v24.0.0"
pkg="$prefix/lib/node_modules/@openai/codex"
mkdir -p "$prefix/bin" "$pkg/bin"
echo '{"name":"@openai/codex"}' > "$pkg/package.json"
printf '#!/bin/sh\necho codex-cli 1.0.0\n' > "$pkg/bin/codex.js"
chmod 755 "$pkg/bin/codex.js"
ln -s ../lib/node_modules/@openai/codex/bin/codex.js "$prefix/bin/codex""#,
    );
    let mut bootstrap = Command::new(&fixture);
    bootstrap
        .env_clear()
        .env("HOME", &s.home)
        .env("PATH", &s.bin);
    if rustix::process::geteuid().is_root() {
        bootstrap.uid(65534).gid(65534);
    }
    assert!(bootstrap.status().unwrap().success());
    script(
        &s.bin.join("npm"),
        r#"
test "$1" = install
while test "$1" != --prefix; do shift; done
prefix="$2"
pkg="$prefix/lib/node_modules/@openai/codex"
mkdir -p "$prefix/bin" "$pkg/bin"
echo '{"name":"@openai/codex"}' > "$pkg/package.json"
printf '#!/bin/sh\necho codex-cli 2.0.0\n' > "$pkg/bin/codex.js"
chmod 755 "$pkg/bin/codex.js"
ln -s ../lib/node_modules/@openai/codex/bin/codex.js "$prefix/bin/codex""#,
    );
    assert_eq!(s.ok(&["host-codex", "status"])["version"], "1.0.0");
    s.output(&["host-codex", "update", "--version", "1.0.0;true"], false);
    s.output(&["host-codex", "update", "--version", "3.0.0"], false);
    assert_eq!(s.ok(&["host-codex", "status"])["version"], "1.0.0");
    let row = s.ok(&["host-codex", "update", "--version", "2.0.0"]);
    assert_eq!(row["version"], "2.0.0");
    assert_eq!(row["previous"], "1.0.0");
    setup
        .env("CAVEMAN_CODEX_PATH", "/bin/sh")
        .args(["host-codex", "status"]);
    assert!(!setup.output().unwrap().status.success());
}

#[test]
fn root_owned_host_update_requires_explicit_safe_path() {
    if !rustix::process::geteuid().is_root() {
        return;
    }
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let pkg = root.join("lib/node_modules/@openai/codex");
    let bin = root.join("bin");
    fs::create_dir_all(pkg.join("bin")).unwrap();
    fs::create_dir_all(&bin).unwrap();
    fs::write(pkg.join("package.json"), r#"{"name":"@openai/codex"}"#).unwrap();
    script(&pkg.join("bin/codex.js"), "echo codex-cli 1.0.0");
    script(&bin.join("node"), "exit 97");
    script(
        &bin.join("npm"),
        r#"
case " $* " in *" --ignore-scripts "*) ;; *) exit 98 ;; esac
while test "$1" != --prefix; do shift; done
prefix="$2"
pkg="$prefix/lib/node_modules/@openai/codex"
mkdir -p "$prefix/bin" "$pkg/bin"
echo '{"name":"@openai/codex"}' > "$pkg/package.json"
printf '#!/bin/sh\necho codex-cli 2.0.0\n' > "$pkg/bin/codex.js"
chmod 755 "$pkg/bin/codex.js"
ln -s ../lib/node_modules/@openai/codex/bin/codex.js "$prefix/bin/codex""#,
    );
    symlink(
        "../lib/node_modules/@openai/codex/bin/codex.js",
        bin.join("codex"),
    )
    .unwrap();
    let mut cmd = Command::new(controller_binary());
    cmd.env_clear().env("HOME", root).env("PATH", &bin).args([
        "host-codex",
        "update",
        "--version",
        "2.0.0",
    ]);
    assert!(!cmd.output().unwrap().status.success());
    cmd.env("CAVEMAN_CODEX_PATH", bin.join("codex"));
    fs::set_permissions(&bin, Permissions::from_mode(0o777)).unwrap();
    assert!(!cmd.output().unwrap().status.success());
    fs::set_permissions(&bin, Permissions::from_mode(0o755)).unwrap();
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("2.0.0"));
}

#[test]
fn fail_closed_on_uid_or_health_errors_and_keep_callback_private() {
    use std::io::Write;
    use std::process::Stdio;
    let s = Sandbox::new();
    s.install();
    let input = b"http://localhost:1455/auth/callback?code=unit-test-only&state=opaque";
    let mut child = s
        .cmd()
        .args(["login-callback", "alpha"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(input).unwrap();
    // Leave the pipe open to model an interactive terminal after Enter.
    stdin.write_all(b"\n").unwrap();
    assert!(child.wait().unwrap().success());
    assert_eq!(fs::read(s.home.join("callback")).unwrap(), input);
    assert!(
        !fs::read_to_string(s.home.join("events"))
            .unwrap()
            .contains("opaque")
    );
    let marker = s.dir().join("state/maintenance");
    fs::write(s.home.join("unhealthy"), "simulate failed probe").unwrap();
    s.output(&["stop", "alpha"], false);
    assert!(s.home.join("active").exists());
    assert!(!marker.exists());
    if rustix::process::geteuid().is_root() {
        std::os::unix::fs::chown(s.dir().join("instance.json"), Some(0), Some(0)).unwrap();
    } else {
        fs::set_permissions(s.dir().join("instance.json"), Permissions::from_mode(0o644)).unwrap();
    }
    let result = s.output(&["status", "alpha"], false);
    assert!(String::from_utf8_lossy(&result.stderr).contains("user-owned"));
}

#[test]
fn private_proxy_and_trust_survive_image_changes() {
    let s = Sandbox::new();
    let source = s.home.join("office.env");
    let ca = s.home.join("office.crt");
    let key = s.home.join("office.key");
    let proxy = "HTTPS_PROXY=http://user:private-test@proxy.example.test:3128\nNO_PROXY=.example.test,localhost\n";
    fs::write(&source, proxy).unwrap();
    fs::set_permissions(&source, Permissions::from_mode(0o600)).unwrap();
    if rustix::process::geteuid().is_root() {
        std::os::unix::fs::chown(&source, Some(65534), Some(65534)).unwrap();
    }
    let openssl = Command::new("openssl")
        .args([
            "req",
            "-new",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-subj",
            "/CN=Internal integration test CA",
            "-days",
            "1",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-keyout",
        ])
        .arg(&key)
        .arg("-out")
        .arg(&ca)
        .output()
        .unwrap();
    assert!(openssl.status.success());
    let args = [
        "install",
        "alpha",
        "--bind",
        "127.0.0.1",
        "--image",
        "localhost/caveman:test",
        "--proxy-file",
        source.to_str().unwrap(),
        "--ca-cert",
        ca.to_str().unwrap(),
    ];
    let info = s.ok(&args);
    let dir = s.dir();
    let saved = dir.join("upstream.env");
    let rendered = dir.join("runtime-proxy.env");
    let trust = dir.join("certs/upstream-0.crt");
    assert_eq!(fs::read(&trust).unwrap(), fs::read(&ca).unwrap());
    for p in [&saved, &rendered, &trust] {
        assert_eq!(p.metadata().unwrap().mode() & 0o077, 0);
    }
    let unit = fs::read_to_string(
        s.home
            .join(".config/containers/systemd/caveman-alpha.container"),
    )
    .unwrap();
    assert!(unit.contains("PodmanArgs=--http-proxy=false\nEnvironmentFile="));
    assert!(!unit.contains("allow_host_loopback=true"));
    for text in [
        unit,
        info.to_string(),
        fs::read_to_string(s.home.join("events")).unwrap(),
    ] {
        assert!(!text.contains("private-test"));
    }
    let env = fs::read_to_string(&rendered).unwrap();
    assert!(env.contains("https_proxy=http://user:private-test@proxy.example.test:3128"));
    assert!(
        env.contains("NO_PROXY=localhost,127.0.0.1,::1,host.containers.internal,.example.test\n")
    );
    s.ok(&["update", "alpha", "--image", "ghcr.io/example/caveman:v2"]);
    s.ok(&["rollback", "alpha"]);
    assert_eq!(fs::read_to_string(&saved).unwrap(), proxy);
    assert_eq!(fs::read_to_string(&rendered).unwrap(), env);
    assert_eq!(fs::read(&trust).unwrap(), fs::read(&ca).unwrap());
    for invalid in [
        "HTTP_PROXY",
        "HTTP_PROXY=$(touch /tmp/bad)",
        "PATH=/bin",
        "NO_PROXY=x\nNO_PROXY=y",
    ] {
        fs::write(&saved, invalid).unwrap();
        s.output(&["restart", "alpha"], false);
        assert!(s.home.join("active").exists());
        assert_eq!(fs::read_to_string(&rendered).unwrap(), env);
    }
    fs::write(&saved, "NO_PROXY=192.168.0.0/16\n").unwrap();
    s.ok(&["restart", "alpha"]);
    let changed = fs::read_to_string(rendered).unwrap();
    assert!(!changed.contains("private-test"));
    assert!(changed.contains("host.containers.internal,192.168.0.0/16"));
}

#[test]
fn force_requires_explicit_update_and_maintenance_acknowledgement() {
    let s = Sandbox::new();
    let old = s.install();
    // A second drain probe fails in the mock so an accidental 30-minute wait
    // fails promptly. Only the explicit --force path may proceed on probe one.
    fs::write(s.home.join("busy"), "two active streams").unwrap();
    let update = [
        "update",
        "alpha",
        "--image",
        "ghcr.io/example/caveman:force-test",
    ];
    s.output(&update, false);
    assert!(s.home.join("active").exists());
    assert!(s.home.join("polled").exists());
    assert!(!s.dir().join("state/maintenance").exists());
    assert_eq!(s.ok(&["status", "alpha"])["image_id"], old["image_id"]);
    let mut forced = update.to_vec();
    forced.push("--force");
    // Maintenance probe fails. Even a forced update must leave the service up.
    s.output(&forced, false);
    assert!(s.home.join("active").exists());
    fs::remove_file(s.home.join("polled")).unwrap();
    let result = s.output(&forced, true);
    assert!(String::from_utf8_lossy(&result.stderr).contains("interrupts 2 active requests"));
    assert_ne!(s.ok(&["status", "alpha"])["image_id"], old["image_id"]);
    assert_eq!(fs::read_dir(s.dir().join("backups")).unwrap().count(), 1);
    assert!(!s.dir().join("state/maintenance").exists());
    for action in ["rollback", "stop", "restart", "start"] {
        s.output(&[action, "alpha", "--force"], false);
    }
}

#[test]
fn provided_server_leaf_and_matching_key_persist_across_update() {
    let s = Sandbox::new();
    let cert = s.home.join("lan-leaf.pem");
    let key = s.home.join("lan-key.pem");
    let make_leaf = |ip: &str| {
        let output = Command::new("openssl")
            .args([
                "req",
                "-new",
                "-x509",
                "-newkey",
                "rsa:2048",
                "-nodes",
                "-subj",
                "/CN=LAN test endpoint",
                "-days",
                "1",
                "-addext",
                "basicConstraints=critical,CA:FALSE",
                "-addext",
                "extendedKeyUsage=serverAuth",
                "-addext",
                &format!("subjectAltName=IP:{ip}"),
                "-keyout",
            ])
            .arg(&key)
            .arg("-out")
            .arg(&cert)
            .output()
            .unwrap();
        assert!(output.status.success());
        if rustix::process::geteuid().is_root() {
            std::os::unix::fs::chown(&key, Some(65534), Some(65534)).unwrap();
        }
    };
    let args = [
        "install",
        "alpha",
        "--bind",
        "127.0.0.1",
        "--image",
        "localhost/caveman:test",
        "--cert",
        cert.to_str().unwrap(),
        "--key",
        key.to_str().unwrap(),
    ];
    make_leaf("127.0.0.2");
    s.output(&args, false);
    assert!(!s.dir().exists());
    make_leaf("127.0.0.1");
    let first = s.ok(&args);
    let cert_bytes = fs::read(&cert).unwrap();
    let key_bytes = fs::read(&key).unwrap();
    fs::remove_file(cert).unwrap();
    fs::remove_file(key).unwrap();
    let updated = s.ok(&["update", "alpha", "--image", "ghcr.io/example/caveman:v2"]);
    assert_eq!(first["fingerprint_sha256"], updated["fingerprint_sha256"]);
    assert_eq!(
        fs::read(s.dir().join("certs/server.crt")).unwrap(),
        cert_bytes
    );
    assert!(fs::read(s.dir().join("secrets/server.key")).unwrap() == key_bytes);
}

#[test]
fn user_proxy_trial_commit_restore_and_precondition_checks() {
    use std::{io::Write, process::Stdio};
    let s = Sandbox::new();
    let pod = s.install();
    let dir = s.dir();
    let data = dir.join("upstream.env");
    let runtime = dir.join("runtime-proxy.env");
    let cert = dir.join("certs/server.crt");
    assert_eq!(cert.metadata().unwrap().mode() & 0o777, 0o600);
    // The mock service exposes a selected LAN address without binding any
    // machine interface. Preserve the recorded certificate and both ports.
    for file in [
        dir.join("instance.json"),
        s.home
            .join(".config/containers/systemd/caveman-alpha.container"),
    ] {
        let updated = fs::read_to_string(&file)
            .unwrap()
            .replace("127.0.0.1", "192.168.70.61");
        fs::write(&file, updated).unwrap();
    }
    let before = || (fs::read(&data).unwrap(), fs::read(&runtime).unwrap());
    let initial = before();
    let hint = "http://proxy.example.test:3128";
    let call = |op: &str, review: &str, host: &str, manual: &str, expected: Option<&str>| {
        let mut command = s.cmd();
        command
            .env("SSH_CONNECTION", "192.168.70.153 45455 192.168.70.61 22")
            .args([
                "network",
                "alpha",
                pod["fingerprint_sha256"].as_str().unwrap(),
                "192.168.70.61",
                &pod["port"].to_string(),
                "0",
                "192.168.70.153",
                op,
            ]);
        if !review.is_empty() {
            command.arg(review);
        }
        let mut child = command
            .arg("--proxy-input")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let message = format!("{host}\0{manual}\0");
        let _ = child.stdin.take().unwrap().write_all(message.as_bytes());
        let out = child.wait_with_output().unwrap();
        if let Some(error) = expected {
            assert!(!out.status.success() && out.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&out.stderr).contains(error),
                "unexpected failure during {op}"
            );
            Value::Null
        } else {
            assert!(out.status.success(), "unexpected failure during {op}");
            serde_json::from_slice(&out.stdout).unwrap()
        }
    };
    let review = |v: &Value| {
        v["proxy"]["review"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| format!("{:02x}", b.as_u64().unwrap()))
            .collect::<String>()
    };
    let inspect = || call("check", "", hint, "", None);
    let first = inspect();
    assert_eq!(first["outbound"]["error"], "reset");
    assert_eq!(first["proxy"]["mode"], "available");
    let key = review(&first);
    let protected = call("check", "", "http://user@proxy.example.test", "", None);
    assert_eq!(protected["proxy"]["mode"], "protected");
    assert!(protected["proxy"]["address"].is_null());
    call("use-proxy", &key, "", "", Some("proxy plan changed"));
    call(
        "set-proxy",
        &key,
        hint,
        "http://127.0.0.1:8080",
        Some("invalid proxy input"),
    );
    for (flag, expect) in [
        ("reject-trial", "proxy test denied"),
        ("reject-live", "proxy restored"),
    ] {
        fs::write(s.home.join(flag), b"1").unwrap();
        call("use-proxy", &key, hint, "", Some(expect));
        fs::remove_file(s.home.join(flag)).unwrap();
        assert_eq!(before(), initial);
        assert!(!dir.join("state/maintenance").exists());
    }
    let applied = call("use-proxy", &key, hint, "", None);
    assert_eq!(applied["outbound"]["state"], "tls");
    assert_eq!(applied["proxy"]["mode"], "managed");
    assert_eq!(applied["changed"], 0);
    call("undo-proxy", &review(&applied), hint, "", None);
    assert_eq!(before(), initial);
    let plan = call("check", "", "", "", None);
    let manual = call("set-proxy", &review(&plan), "", hint, None);
    assert_eq!(manual["proxy"]["mode"], "managed");
    fs::write(&data, "# New manual edit\n").unwrap();
    call(
        "undo-proxy",
        &review(&manual),
        "",
        "",
        Some("proxy configuration conflict"),
    );
    assert_eq!(fs::read(&data).unwrap(), b"# New manual edit\n");
}
