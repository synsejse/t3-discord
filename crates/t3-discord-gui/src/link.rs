//! What the background service is doing, as one value the monitor and every
//! page read, so they can never disagree about it.

use t3_ipc::{LinkState, ServiceStatus};

/// The background service as this window sees it right now.
pub enum Link {
    /// The first answer has not arrived yet.
    Checking,
    /// This window launched the service and is waiting for it to answer.
    Starting,
    Stopped,
    /// It is running but did not give a usable answer; holds the reason.
    Unresponsive(String),
    Up(Box<ServiceStatus>),
}

impl Link {
    pub fn status(&self) -> Option<&ServiceStatus> {
        match self {
            Link::Up(status) => Some(status),
            _ => None,
        }
    }
}

/// How far along the followed machines are, for a signed-in account.
pub enum Reach {
    /// T3 has not said yet which machines the account has.
    Finding,
    /// Connecting to the machine named, or to "3 machines".
    Reaching(String),
    NeedsApproval,
    NoneLinked,
    NoneOnline,
    /// At least one machine is connected.
    Ready,
}

impl Reach {
    pub fn of(s: &ServiceStatus) -> Self {
        if s.environments.is_empty() {
            return if s.listing_machines { Reach::Finding } else { Reach::NoneLinked };
        }
        let followed = || s.environments.iter().filter(|e| e.watched);
        if followed().any(|e| e.link == LinkState::Connected) {
            return Reach::Ready;
        }
        let connecting: Vec<&str> =
            followed().filter(|e| e.link == LinkState::Connecting).map(|e| e.name.as_str()).collect();
        match connecting.as_slice() {
            [] if followed().any(|e| matches!(e.link, LinkState::ApprovalPending { .. })) => Reach::NeedsApproval,
            [] => Reach::NoneOnline,
            [one] => Reach::Reaching((*one).to_owned()),
            many => Reach::Reaching(format!("{} machines", many.len())),
        }
    }

    /// Whether this is work in progress rather than a settled state.
    pub fn busy(&self) -> bool {
        matches!(self, Reach::Finding | Reach::Reaching(_))
    }

    /// One short line for it; `None` once a machine is connected.
    pub fn line(&self) -> Option<String> {
        Some(match self {
            Reach::Finding => "Finding your machines".into(),
            Reach::Reaching(what) => format!("Reaching {what}"),
            Reach::NeedsApproval => "Approve this device in T3 Code".into(),
            Reach::NoneLinked => "No machines are linked to this account".into(),
            Reach::NoneOnline => "None of your machines are online".into(),
            Reach::Ready => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use t3_ipc::EnvironmentStatus;

    use super::*;

    fn status(machines: &[(&str, bool, LinkState)], listing: bool) -> ServiceStatus {
        ServiceStatus {
            environments: machines
                .iter()
                .map(|(name, watched, link)| EnvironmentStatus {
                    id: (*name).into(),
                    name: (*name).into(),
                    watched: *watched,
                    link: link.clone(),
                })
                .collect(),
            listing_machines: listing,
            ..ServiceStatus::default()
        }
    }

    fn line(machines: &[(&str, bool, LinkState)], listing: bool) -> Option<String> {
        Reach::of(&status(machines, listing)).line()
    }

    #[test]
    fn loading_is_told_apart_from_empty() {
        assert_eq!(line(&[], true).as_deref(), Some("Finding your machines"));
        assert_eq!(line(&[], false).as_deref(), Some("No machines are linked to this account"));
        assert!(Reach::of(&status(&[], true)).busy());
        assert!(!Reach::of(&status(&[], false)).busy());
    }

    #[test]
    fn one_connected_machine_is_enough() {
        let machines = [("a", true, LinkState::Connected), ("b", true, LinkState::Connecting)];
        assert_eq!(line(&machines, false), None);
    }

    #[test]
    fn names_the_machine_being_reached() {
        let one = [("desk", true, LinkState::Connecting), ("b", true, LinkState::Offline)];
        assert_eq!(line(&one, false).as_deref(), Some("Reaching desk"));
        let two = [("a", true, LinkState::Connecting), ("b", true, LinkState::Connecting)];
        assert_eq!(line(&two, false).as_deref(), Some("Reaching 2 machines"));
    }

    #[test]
    fn only_followed_machines_count() {
        let machines = [("a", false, LinkState::Connected), ("b", true, LinkState::Offline)];
        assert_eq!(line(&machines, false).as_deref(), Some("None of your machines are online"));
        let approval = [("a", true, LinkState::ApprovalPending { code: "ABCD".into() })];
        assert_eq!(line(&approval, false).as_deref(), Some("Approve this device in T3 Code"));
    }
}
