use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Status {
    Stopped,
    Unconfigured,
    Checking,
    Online,
    Retry,
    Offline,
    Warning,
    Restored,
    RestoreFailed,
    Ready,
    Rejected,
    // Existing numeric values are the bridge/control-room IPC protocol.
    LocalError,
    PortBusy,
    PortDenied,
    BindFailed,
    InvalidBridge,
    SettingsUnavailable,
    RuntimeFailed,
}

impl Status {
    pub fn bind_failure(error: &std::io::Error) -> Self {
        use std::io::ErrorKind;
        match error.kind() {
            ErrorKind::AddrInUse => Self::PortBusy,
            ErrorKind::PermissionDenied => Self::PortDenied,
            _ => Self::BindFailed,
        }
    }

    pub fn local_failure(self) -> bool {
        matches!(
            self,
            Self::LocalError
                | Self::PortBusy
                | Self::PortDenied
                | Self::BindFailed
                | Self::InvalidBridge
                | Self::SettingsUnavailable
                | Self::RuntimeFailed
        )
    }
}

#[derive(Default)]
pub struct Monitor {
    first_failure: Option<Instant>,
    previous_probe: Option<Instant>,
}

impl Monitor {
    pub fn clear(&mut self) {
        self.first_failure = None;
        self.previous_probe = None;
    }

    /// Only the caller's authenticated network/availability failures count.
    /// A successful restoration makes is_applied() false, including after
    /// a reboot. Recovery never writes configuration on its own.
    pub fn outage(&mut self, now: Instant, applied: bool) -> Option<Status> {
        // Sleep and hibernation are gaps in the evidence of an outage.
        if self
            .previous_probe
            .is_some_and(|previous| now.duration_since(previous) > Duration::from_secs(24))
        {
            self.clear();
        }
        self.previous_probe = Some(now);
        let elapsed = now.duration_since(*self.first_failure.get_or_insert(now));
        Some(match elapsed.as_secs() {
            0..10 => Status::Retry,
            10..30 => Status::Offline,
            30..60 => Status::Warning,
            _ if applied => return None, // settings still need restoration
            _ => Status::Restored,
        })
    }

    pub fn online(&mut self, applied: bool) -> Status {
        self.clear();
        if applied {
            Status::Online
        } else {
            Status::Ready
        }
    }
}

pub fn probe_interval(status: Status) -> Duration {
    Duration::from_secs(match status {
        Status::Retry | Status::Offline | Status::Warning => 2,
        Status::RestoreFailed => 15,
        _ => 5,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridge_protocol_keeps_legacy_codes_and_classifies_only_bind_errors() {
        use std::io::ErrorKind;
        assert_eq!(Status::LocalError as usize, 11);
        assert_eq!(
            Status::bind_failure(&ErrorKind::AddrInUse.into()),
            Status::PortBusy
        );
        assert_eq!(
            Status::bind_failure(&ErrorKind::PermissionDenied.into()),
            Status::PortDenied
        );
        assert_eq!(
            Status::bind_failure(&ErrorKind::Other.into()),
            Status::BindFailed
        );
        assert!(!Status::Rejected.local_failure() && !Status::Ready.local_failure());
    }
    #[test]
    fn restore_only_after_a_continuous_minute() {
        let mut monitor = Monitor::default();
        let start = Instant::now();
        for n in 0..=60 {
            let expected = match n {
                0..10 => Some(Status::Retry),
                10..30 => Some(Status::Offline),
                30..60 => Some(Status::Warning),
                _ => None,
            };
            assert_eq!(
                monitor.outage(start + Duration::from_secs(n), true),
                expected
            );
        }
        assert_eq!(
            monitor.outage(start + Duration::from_secs(61), false),
            Some(Status::Restored)
        );
        assert_eq!(monitor.online(false), Status::Ready);
        assert_eq!(monitor.online(false), Status::Ready);
        assert_eq!(monitor.online(true), Status::Online);
    }
    #[test]
    fn sleep_or_rejected_probes_break_the_outage() {
        let mut monitor = Monitor::default();
        let now = Instant::now();
        monitor.outage(now, true);
        monitor.outage(now + Duration::from_secs(20), true);
        assert_eq!(
            monitor.outage(now + Duration::from_secs(90), true),
            Some(Status::Retry)
        );
        monitor.clear();
        assert_eq!(
            monitor.outage(now + Duration::from_secs(105), true),
            Some(Status::Retry)
        );
    }
}
