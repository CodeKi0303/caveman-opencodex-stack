//! Platform-independent systemd unit generation and ownership checks.
//! The authenticated Linux identity selects system mode, never CLI input.
use std::net::Ipv4Addr;
pub const SYSTEM_UNITS: &str = "/etc/containers/systemd";

pub struct Quadlet<'a> {
    pub system: bool,
    pub name: &'a str,
    pub path: &'a str,
    pub image: &'a str,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub admin_port: Option<u16>,
    pub mapped_ports: bool,
    pub auth: &'a str,
}
// New images can bind the published ports in their own network namespace.
// Keep internal-only services (including the loopback login callback) separate.
// Older images and existing units retain their original translation and rules.
pub fn listeners(mapped: bool, gateway: u16, admin: Option<u16>) -> (u16, Option<u16>) {
    if !mapped {
        return (8080, admin.map(|_| 8443));
    }
    let mut alternates = (21000..=21003).filter(|p| *p != gateway && Some(*p) != admin);
    let mut internal = |port| match port {
        1455 | 8080 | 8443 | 8787 | 8788 | 10100 | 10101 => {
            // Two published ports can exclude at most two of the four alternatives.
            alternates.next().expect("two spare internal ports")
        }
        _ => port,
    };
    (internal(gateway), admin.map(internal))
}
impl Quadlet<'_> {
    pub fn render(&self) -> String {
        let Self {
            name,
            path,
            image,
            ip,
            port,
            admin_port,
            auth,
            ..
        } = self;
        let (network, target) = if self.system {
            ("bridge", "multi-user.target")
        } else {
            ("slirp4netns:port_handler=slirp4netns", "default.target")
        };
        let (api, ui) = listeners(self.mapped_ports, *port, *admin_port);
        let gateway = if self.mapped_ports {
            format!("Environment=GATEWAY_BIND=0.0.0.0:{api}\n")
        } else {
            String::new()
        };
        let admin = admin_port
            .zip(ui)
            .map(|(p, target)| {
                format!("PublishPort={ip}:{p}:{target}\nEnvironment=ADMIN_BIND=0.0.0.0:{target}\n")
            })
            .unwrap_or_default();
        format!(
            "[Unit]
Description=Caveman LAN instance {name}
[Container]
Image={image}
Pull=never
ContainerName=caveman-{name}
Label=io.caveman.instance={name}
Network={network}
PodmanArgs=--http-proxy=false
EnvironmentFile={path}/runtime-proxy.env
Environment=CODEX_CA_CERTIFICATE=/state/company-ca-bundle.pem
Environment=NODE_EXTRA_CA_CERTS=/state/company-ca-bundle.pem
NoNewPrivileges=true
DropCapability=ALL
HealthCmd=/app/caveman-supervisor health
HealthStartPeriod=30s
HealthInterval=30s
HealthRetries=3
HealthTimeout=8s
HealthOnFailure=kill
Volume={path}/state:/state:Z
Volume={path}/secrets:/run/secrets:ro,Z
Volume={path}/certs:/certs:ro,Z
PublishPort={ip}:{port}:{api}
{gateway}{admin}Environment=GATEWAY_TLS_CERT=/certs/server.crt
Environment=GATEWAY_TLS_KEY=/run/secrets/server.key
Environment=DEVICE_KEYS_FILE=/run/secrets/devices.json
Environment=CLIENT_AUTH_MODE={auth}
Environment=OCX_TELEMETRY=0 DO_NOT_TRACK=1 CAVEMAN_TELEMETRY=0
[Service]
Restart=on-failure
RestartSec=5
TimeoutStartSec=120
[Install]
WantedBy={target}
",
        )
    }
}

pub fn managed_system_unit(name: &str, properties: &str) -> bool {
    let source = format!("SourcePath={SYSTEM_UNITS}/caveman-{name}.container");
    let fragment = format!("FragmentPath=/run/systemd/generator/caveman-{name}.service");
    properties.lines().any(|line| line == source) && properties.lines().any(|line| line == fragment)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dynamic_listeners_keep_admin_optional_and_never_steal_internal_services() {
        assert_eq!(listeners(false, 18787, Some(10100)), (8080, Some(8443)));
        assert_eq!(listeners(true, 18787, Some(18801)), (18787, Some(18801)));
        assert_eq!(listeners(true, 18789, None), (18789, None));
        let reserved = [1455, 8080, 8443, 8787, 8788, 10100, 10101];
        for public in reserved.into_iter().chain([21000, 21001, 65535]) {
            for admin in reserved.into_iter().chain([21000, 21001, 65535]) {
                if public == admin {
                    continue;
                }
                let (a, b) = listeners(true, public, Some(admin));
                let b = b.unwrap();
                assert!(a != b && !reserved.contains(&a) && !reserved.contains(&b));
            }
        }
        for system in [false, true] {
            let mut q = Quadlet {
                system,
                name: "test",
                path: "/data/test",
                image: "sha256:x",
                ip: Ipv4Addr::LOCALHOST,
                port: 18787,
                admin_port: Some(10100),
                mapped_ports: true,
                auth: "server",
            };
            let unit = q.render();
            assert!(unit.contains("PublishPort=127.0.0.1:18787:18787"));
            assert!(unit.contains("Environment=GATEWAY_BIND=0.0.0.0:18787"));
            assert!(unit.contains("PublishPort=127.0.0.1:10100:21000"));
            assert!(unit.contains("Environment=ADMIN_BIND=0.0.0.0:21000"));
            assert!(!unit.contains(":8080") && !unit.contains(":8443"));
            q.admin_port = None;
            assert!(
                !q.render().contains("ADMIN_BIND")
                    && q.render().matches("PublishPort=").count() == 1
            );
        }
    }

    #[test]
    fn system_service_must_be_generated_from_its_own_quadlet() {
        let name = "alpha";
        let source = "SourcePath=/etc/containers/systemd/caveman-alpha.container";
        let fragment = "FragmentPath=/run/systemd/generator/caveman-alpha.service";
        assert!(managed_system_unit(
            name,
            &format!("{fragment}\n{source}\n")
        ));
        for other in [
            format!("{source}\nFragmentPath=/etc/systemd/system/caveman-alpha.service"),
            format!("{fragment}\nSourcePath=/run/containers/systemd/caveman-alpha.container"),
            format!("{fragment}\n{source}.old"),
            format!("{fragment}\n{}", source.replace("alpha", "other")),
            fragment.to_string(),
            source.to_string(),
        ] {
            assert!(!managed_system_unit(name, &other));
        }
    }

    #[test]
    fn root_and_user_services_are_distinct() {
        for system in [true, false] {
            let home = if system { "/root" } else { "/home/lab" };
            let path = format!("{home}/.local/share/caveman/instances/alpha");
            let rendered = Quadlet {
                system,
                name: "alpha",
                path: &path,
                image: "sha256:test",
                ip: Ipv4Addr::LOCALHOST,
                port: 18787,
                admin_port: Some(18801),
                mapped_ports: false,
                auth: "server",
            }
            .render();
            let has = |line: &str| rendered.lines().any(|l| l == line);
            assert_eq!(has("Network=bridge"), system);
            assert_eq!(has("WantedBy=multi-user.target"), system);
            assert_eq!(has("Network=slirp4netns:port_handler=slirp4netns"), !system);
            assert_eq!(has("WantedBy=default.target"), !system);
            assert!(has(&format!("Volume={path}/state:/state:Z")));
            assert!(has("PublishPort=127.0.0.1:18787:8080"));
            assert!(has("PublishPort=127.0.0.1:18801:8443"));
            assert!(has("NoNewPrivileges=true") && has("DropCapability=ALL"));
            assert!(has("PodmanArgs=--http-proxy=false") && !has("HttpProxy=false"));
        }
    }
}
