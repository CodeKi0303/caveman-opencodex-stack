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
    pub auth: &'a str,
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
        let admin = admin_port
            .map(|p| format!("PublishPort={ip}:{p}:8443\nEnvironment=ADMIN_BIND=0.0.0.0:8443\n"))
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
HttpProxy=false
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
PublishPort={ip}:{port}:8080
{admin}Environment=GATEWAY_TLS_CERT=/certs/server.crt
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
        }
    }
}
