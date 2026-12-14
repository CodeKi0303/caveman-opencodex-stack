//! Bind candidates on the actual host address. A kernel-scoped claim spans the
//! gap between giving up the TCP listener and Podman publishing the port.
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::HashSet,
    io,
    net::{Ipv4Addr, TcpListener},
    str::FromStr,
};

#[derive(Clone, Copy, Debug)]
pub enum Request {
    Auto,
    Number(u16),
}

impl FromStr for Request {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value == "auto" {
            return Ok(Self::Auto);
        }
        value
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1024 && value.bytes().all(|b| b.is_ascii_digit()))
            .map(Self::Number)
            .ok_or("expected auto or a port between 1024 and 65535")
    }
}

#[derive(Default)]
pub struct Reservations {
    listeners: Vec<TcpListener>,
    #[cfg(target_os = "linux")]
    claims: Vec<std::os::unix::net::UnixDatagram>,
}

impl Reservations {
    fn claim(&mut self, bind: Ipv4Addr, port: u16) -> io::Result<()> {
        // Abstract names belong to this network namespace, not a user's home.
        // The kernel releases the name on exit, including an interrupted install.
        #[cfg(target_os = "linux")]
        let claim = {
            use std::os::{
                linux::net::SocketAddrExt,
                unix::net::{SocketAddr, UnixDatagram},
            };
            let id = format!("caveman-v2.tcp.{bind}.{port}");
            UnixDatagram::bind_addr(&SocketAddr::from_abstract_name(id.as_bytes())?)?
        };
        self.listeners.push(TcpListener::bind((bind, port))?);
        #[cfg(target_os = "linux")]
        self.claims.push(claim);
        Ok(())
    }

    pub fn handoff(&mut self) {
        self.listeners.clear();
    }
}

pub struct Plan {
    pub gateway: u16,
    pub admin: Option<u16>,
    pub reservations: Reservations,
}

pub fn select(
    bind: Ipv4Addr,
    mut used: HashSet<u16>,
    gateway: Request,
    admin: Option<Request>,
    fallback: bool,
) -> Result<Plan> {
    let mut reservations = Reservations::default();
    let mut selected = [None; 2];
    let roles = ["gateway", "admin"];
    let mut candidate = |port: u16| -> Result<bool> {
        if used.contains(&port) {
            return Ok(false);
        }
        match reservations.claim(bind, port) {
            Ok(()) => {
                used.insert(port);
                Ok(true)
            }
            Err(err) if err.kind() == io::ErrorKind::AddrInUse => Ok(false),
            Err(err) => Err(err).with_context(|| format!("cannot bind {bind}:{port}")),
        }
    };
    // Respect both explicit choices before picking either automatic port.
    for (index, request) in [Some(gateway), admin].into_iter().enumerate() {
        if let Some(Request::Number(port)) = request {
            ensure!(port >= 1024, "privileged port");
            if candidate(port)? {
                selected[index] = Some(port);
            } else if !fallback {
                bail!(
                    "{} port {port} unavailable: already assigned or in use",
                    roles[index]
                );
            }
        }
    }
    for (index, first) in [18787u16, 18801].into_iter().enumerate() {
        if selected[index].is_some() || (index == 1 && admin.is_none()) {
            continue;
        }
        for port in first..first + 1000 {
            if candidate(port)? {
                selected[index] = Some(port);
                break;
            }
        }
        ensure!(
            selected[index].is_some(),
            "no available {} port on this LAN address",
            roles[index]
        );
    }
    Ok(Plan {
        gateway: selected[0].context("gateway port not selected")?,
        admin: selected[1],
        reservations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use Request::{Auto, Number};
    #[test]
    fn explicit_ports_take_priority_and_admin_is_opt_in() {
        let ip = Ipv4Addr::new(127, 0, 0, 31);
        let off = select(ip, HashSet::new(), Auto, None, true).unwrap();
        assert_eq!(off.admin, None);
        let first = off.gateway;
        drop(off);
        let fixed = select(ip, HashSet::new(), Auto, Some(Number(first)), false).unwrap();
        assert_eq!(fixed.admin, Some(first));
        assert_ne!(fixed.gateway, first);
        let used = HashSet::from([fixed.gateway, first]);
        let more = select(ip, used.clone(), Number(first), Some(Number(first)), true).unwrap();
        assert!(!used.contains(&more.gateway));
        assert!(!used.contains(&more.admin.unwrap()));
        assert_ne!(more.admin, Some(more.gateway));
        assert!(select(ip, used.clone(), Auto, Some(Number(first)), false).is_err());
        assert!(select(ip, used, Number(first), Some(Auto), false).is_err());
    }

    #[test]
    fn wildcard_listener_is_left_in_place() {
        let service = TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let busy = service.local_addr().unwrap().port();
        let ip = Ipv4Addr::new(127, 0, 0, 32);
        let plan = select(ip, HashSet::new(), Number(busy), Some(Number(busy)), true).unwrap();
        assert_ne!(plan.gateway, busy);
        assert_ne!(plan.admin, Some(busy));
        assert!(select(ip, HashSet::new(), Number(busy), None, false).is_err());
        assert!(service.local_addr().is_ok());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn concurrent_managers_cannot_claim_the_socket_handoff_gap() {
        let ip = Ipv4Addr::new(127, 0, 0, 33);
        let mut first = select(ip, HashSet::new(), Auto, Some(Auto), false).unwrap();
        first.reservations.handoff();
        // A plain TCP probe now reports free, while a second SSH user's
        // independent registry must still skip both candidates.
        for p in [first.gateway, first.admin.unwrap()] {
            drop(TcpListener::bind((ip, p)).unwrap());
            assert!(select(ip, HashSet::new(), Number(p), None, false).is_err());
        }
        let second = select(ip, HashSet::new(), Auto, Some(Auto), false).unwrap();
        assert_ne!(second.gateway, first.gateway);
        assert_ne!(second.admin, first.admin);
        let port = first.gateway;
        drop(first);
        assert!(select(ip, HashSet::new(), Number(port), None, false).is_ok());
    }

    #[test]
    fn invalid_ports_and_exhaustion_are_errors() {
        for v in ["", "0", "1023", "65536", "+8080", "8443 ", "automatic"] {
            assert!(v.parse::<Request>().is_err());
        }
        let ip = Ipv4Addr::new(127, 0, 0, 34);
        assert!(select(ip, (18787..=19786).collect(), Auto, None, true).is_err());
        assert!(select(ip, (18801..=19800).collect(), Auto, Some(Auto), true).is_err());
    }
}
