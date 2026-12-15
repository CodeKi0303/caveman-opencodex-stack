//! Stand-ins for external programs, run only inside the tests' empty chroot.
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::exit,
};
fn put(p: &Path) {
    fs::write(p, b"ok").unwrap();
}
fn main() {
    assert!(Path::new("/test-fixture").is_file());
    let mut args = env::args();
    let exe = args.next().unwrap();
    let argv = args.collect::<Vec<_>>();
    let a: Vec<_> = argv.iter().map(String::as_str).collect();
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let root = home == Path::new("/root");
    let state = home.join("manager");
    let flag = |name: &str| state.join(name).is_file();
    let call = |what: &str| {
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(state.join("calls"))
            .unwrap();
        writeln!(log, "{what}").unwrap();
    };
    let unit_dir = if root {
        PathBuf::from("/etc/containers/systemd")
    } else {
        home.join(".config/containers/systemd")
    };
    // First release with the mapped listener layout, archived test reference.
    let id = if flag("alpha3") {
        "483bcb62bd3e4feae766ba2df0de773bc0427e07ad060fa6f1daac5cb62382dc".to_owned()
    } else {
        "1".repeat(64)
    };
    match Path::new(&exe).file_name().unwrap().to_str().unwrap() {
        "ufw" => {
            assert_eq!(a, ["status"]);
            println!(
                "Status: {}",
                if flag("disabled") {
                    "inactive"
                } else {
                    "active"
                }
            );
        }
        "journalctl" => {
            if !flag("no-log") {
                for dport in if flag("mapped") {
                    [18787, 21000]
                } else {
                    [8080, 8443]
                } {
                    println!(
                        "[UFW BLOCK] IN=lan0 OUT=podman0 SRC=192.168.70.153 DST=10.88.20.8 PROTO=TCP DPT={dport}"
                    );
                }
            }
        }
        "iptables" => {
            // Simulate a failed post-commit -C. The transaction must undo its live additions.
            assert!(a.contains(&"-C"));
            exit(1)
        }
        "systemctl" => {
            assert_eq!(a[0], if root { "--system" } else { "--user" });
            let op = a[1];
            if op == "daemon-reload" {
                call("reload");
                if flag("fail-reload") {
                    fs::remove_file(state.join("fail-reload")).unwrap();
                    exit(2)
                }
                return;
            }
            let unit = a.last().unwrap();
            if unit.starts_with("caveman-egress-") {
                assert!(root && !unit.contains('/'));
                let path = Path::new("/etc/systemd/system").join(unit);
                let enabled = state.join(format!("timer-{unit}"));
                match op {
                    "show" if a.contains(&"--value") => {
                        if path.is_file() || flag("foreign-timer") {
                            println!("loaded");
                        } else {
                            println!("not-found");
                            exit(4);
                        }
                    }
                    "show" => {
                        assert!(path.is_file());
                        println!("LoadState=loaded\nFragmentPath={}", path.display());
                        if flag("timer-dropin") {
                            println!("DropInPaths=/etc/other.conf");
                        }
                    }
                    "enable" => {
                        assert!(unit.ends_with(".timer") && a.contains(&"--now") && path.is_file());
                        if flag("timer-failed") {
                            exit(1)
                        }
                        put(&enabled);
                    }
                    "disable" => {
                        assert!(unit.ends_with(".timer") && a.contains(&"--now"));
                        if enabled.exists() {
                            fs::remove_file(enabled).unwrap();
                        }
                    }
                    "is-enabled" | "is-active" => {
                        if !enabled.is_file() || flag("timer-off") {
                            exit(3)
                        }
                    }
                    _ => exit(92),
                }
                return;
            }
            let base = unit.strip_suffix(".service").unwrap();
            let src = unit_dir.join(format!("{base}.container"));
            let incompatible = src.is_file()
                && flag("podman49")
                && fs::read_to_string(&src)
                    .unwrap()
                    .contains("\nHttpProxy=false\n");
            let registered = src.is_file() && !incompatible;
            let active = state.join(format!("active-{base}"));
            let ctr = state.join(format!("container-{base}"));
            let running = active.exists();
            match op {
                "show" if a.contains(&"--value") => {
                    if registered || flag("shadow-after") {
                        println!("loaded")
                    } else {
                        println!("not-found");
                        exit(4)
                    }
                }
                "show" => {
                    if flag("no-manager") {
                        exit(1)
                    }
                    if !registered {
                        println!("LoadState=not-found\nActiveState=inactive\nSubState=dead");
                        exit(4);
                    }
                    let uid = fs::metadata(&home)
                        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
                        .unwrap();
                    let run = if root {
                        "/run".to_string()
                    } else {
                        format!("/run/user/{uid}")
                    };
                    println!("SourcePath={}", src.display());
                    if flag("shadow") {
                        println!("FragmentPath=/etc/systemd/system/{unit}")
                    } else {
                        println!("FragmentPath={run}/systemd/generator/{unit}")
                    }
                    println!(
                        "LoadState={}",
                        if registered { "loaded" } else { "not-found" }
                    );
                    if flag("auto-restart") {
                        println!("ActiveState=activating\nSubState=auto-restart");
                        return;
                    }
                    if flag("failed") {
                        println!("ActiveState=failed\nSubState=failed");
                        return;
                    }
                    println!(
                        "ActiveState={}",
                        if flag("transition") {
                            "activating"
                        } else if running {
                            "active"
                        } else {
                            "inactive"
                        }
                    );
                }
                "is-active" => {
                    if !running {
                        exit(3)
                    }
                }
                "start" => {
                    assert!(registered);
                    call(&format!("start {base}"));
                    if flag("hold-start") {
                        put(&state.join("handoff"));
                        for _ in 0..600 {
                            if !flag("hold-start") {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(25));
                        }
                        assert!(!flag("hold-start"));
                    }
                    put(&active);
                    put(&ctr)
                }
                "reset-failed" => {
                    call("reset-failed");
                    fs::remove_file(state.join("failed")).unwrap()
                }
                "stop" => {
                    assert!(registered);
                    call(&format!("stop {base}"));
                    if flag("stop-fails") {
                        exit(1)
                    }
                    if flag("auto-restart") {
                        fs::remove_file(state.join("auto-restart")).unwrap();
                        return;
                    }
                    fs::remove_file(&active).unwrap();
                    if !flag("orphan") {
                        fs::remove_file(&ctr).unwrap();
                    }
                }
                _ => exit(90),
            }
        }
        "podman" => match a.as_slice() {
            ["image", "inspect", "--format", fmt, _] if fmt.contains("io.caveman.port-layout") => {
                if flag("mapped") {
                    println!("mapped-v1");
                }
            }
            ["image", "exists", value] if *value == id => {
                if flag("missing-image") {
                    exit(1);
                }
            }
            ["image", "inspect", "--format", fmt, value]
                if fmt.contains("RepoTags") && *value == id =>
            {
                if flag("metadata-error") {
                    exit(1);
                }
                let other = if flag("extra-tag") {
                    ",\"localhost/other:shared\""
                } else {
                    ""
                };
                println!("{id} [\"localhost/caveman-stack:v2.0.0-alpha.3\"{other}]");
            }
            ["ps", "--all", "--quiet", "--filter", filter]
                if *filter == format!("ancestor={id}") =>
            {
                if flag("foreign-consumer") {
                    println!("abcd1234");
                }
            }
            ["image", "rm", "--no-prune", value] if *value == id => {
                call("image exact id");
                if flag("image-rm-error") {
                    exit(2);
                }
                put(&state.join("missing-image"));
            }
            ["image", "inspect", ..] => println!("{id}"),
            ["exec", _, "cat", "/etc/resolv.conf"] => println!(
                "nameserver {}",
                if flag("untrusted-resolver") || flag("new-resolver") {
                    "192.168.70.154"
                } else {
                    "192.168.70.153"
                }
            ),
            ["exec", _, "/app/node_modules/.bin/bun", "-e", _] => {
                let rules = fs::read_to_string("/etc/ufw/after.rules").unwrap_or_default();
                println!(
                    "{}",
                    if rules.contains("caveman-out-v1-") && !flag("block-after") {
                        "tls 200"
                    } else {
                        "dns"
                    }
                );
            }
            ["run", ..] | ["exec", ..] => println!("fixture"),
            ["container", "exists", name] => {
                if !state.join(format!("container-{name}")).is_file() {
                    exit(1)
                }
            }
            ["container", "inspect", "--format", fmt, name] => {
                let ip = if flag("new-lease") {
                    "10.88.20.9"
                } else {
                    "10.88.20.8"
                };
                let mac = if flag("new-mac") {
                    "02:42:ac:11:00:09"
                } else {
                    "02:42:ac:11:00:08"
                };
                if fmt.contains("MacAddress") {
                    if fmt.contains(".Image") {
                        let image = if flag("wrong-image") {
                            "2".repeat(64)
                        } else {
                            id.clone()
                        };
                        println!(
                            "{image} {ip} {mac} {}",
                            name.strip_prefix("caveman-").unwrap()
                        );
                    } else {
                        println!("{ip} {mac}");
                    }
                    return;
                }
                if *fmt == "{{.NetworkSettings.IPAddress}}" {
                    println!("{}", if flag("bad-nat") { "10.88.20.9" } else { ip });
                    return;
                }
                let label = if flag("foreign") {
                    "foreign"
                } else {
                    name.strip_prefix("caveman-").unwrap()
                };
                if fmt.contains(".State.Status") {
                    let status = if flag("still-running") {
                        "running"
                    } else {
                        "exited"
                    };
                    let image = if flag("wrong-image") {
                        "2".repeat(64)
                    } else {
                        id.clone()
                    };
                    println!("{id} {label} {status} {image}");
                } else {
                    println!("{label}")
                }
            }
            ["container", "rm", value] if *value == id => {
                call("rm exact id");
                fs::remove_file(state.join("container-caveman-demo")).unwrap()
            }
            _ => exit(91),
        },
        "curl" => {
            if a.contains(&"--write-out") {
                println!("{}", if flag("admin-down") { "503" } else { "401" });
                return;
            }
            if flag("unhealthy") {
                exit(7)
            }
            let maint = ["demo", "other"].iter().any(|name| {
                home.join(format!(
                    ".local/share/caveman/instances/{name}/state/maintenance"
                ))
                .is_file()
            });
            let busy = maint && flag("in-flight");
            if busy {
                call("wait");
                fs::remove_file(state.join("in-flight")).unwrap();
            }
            println!(
                r#"{{"service":"caveman-lan-gateway","ok":true,"maintenance":{maint},"active_requests":{}}}"#,
                u8::from(busy)
            );
        }
        "openssl" => {
            if a.contains(&"-outform") {
                println!("fixture-cert")
            } else if a.contains(&"-pubkey") || a.contains(&"-pubout") {
                println!("sample")
            } else if a.first() == Some(&"req") {
                for arg in ["-out", "-keyout"] {
                    put(Path::new(a[a.iter().position(|x| *x == arg).unwrap() + 1]));
                }
            }
        }
        _ => exit(92),
    }
}
