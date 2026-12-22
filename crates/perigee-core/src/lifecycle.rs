//! What a mount reports about itself, and how often its renderer may be repaired.

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};

use perigee_layout::Recovery;
use perigee_types::error::Diagnostic;
use perigee_types::wire::Target;
use perigee_types::{Fault, MountGen, Rev, SurfaceId};
use perigee_vm::VmFault;

use crate::headless::HeadlessId;

/// One mount of one surface. A later mount of the same surface is another one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MountId {
    pub surface: SurfaceId,
    pub mount_gen: MountGen,
}

impl MountId {
    pub(crate) fn of(target: &Target) -> Self {
        Self {
            surface: target.surface,
            mount_gen: target.mount_gen,
        }
    }
}

/// Every mount ends with exactly one `Failed` or `Disposed`. By then all it held is released.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MountEvent {
    /// The scripts have built their screen.
    Started,
    /// A renderer published the first frame. Nobody has judged it yet.
    FirstFrameApplied,
    /// The host confirmed a usable screen.
    Healthy,
    /// There is no layout for the current state. Presses are ignored until `Resumed`.
    Blocked {
        fault: Fault,
        diagnostic: Diagnostic,
        recovery: Recovery,
    },
    Resumed,
    /// The renderer refused a batch. The mount waits for another attachment.
    RendererLost,
    /// A script boundary dealt with it.
    Contained {
        fault: Fault,
        diagnostic: Diagnostic,
    },
    /// For the author, in debug builds.
    Warning(String),
    /// More reports in one turn than anyone would read.
    ReportsDropped(usize),
    Failed {
        fault: Fault,
        diagnostic: Diagnostic,
    },
    Disposed,
}

/// Called on the engine thread. It should only pass the event on.
pub trait Observer: Send + Sync {
    fn notify(&self, mount: MountId, event: MountEvent);

    /// A renderer-free context ended early. Plugin observers get the fault alone.
    fn headless_failed(&self, _id: HeadlessId, _fault: Fault, _diagnostic: Diagnostic) {}
}

/// A broken observer can't hold up the engine.
pub(crate) fn notify(observer: &dyn Observer, mount: MountId, event: MountEvent) {
    guarded(|| observer.notify(mount, event));
}

pub(crate) fn notify_headless(observer: &dyn Observer, id: HeadlessId, failure: VmFault) {
    guarded(|| observer.headless_failed(id, failure.fault, failure.diagnostic));
}

fn guarded(call: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(call)).is_err() {
        tracing::error!("an observer panicked");
    }
}

/// The allowance lives on the mount, so rotating the device doesn't refill it.
#[derive(Debug, Default)]
pub(crate) struct Repairs {
    /// When the latest incidents began.
    recent: VecDeque<u64>,
    incident: Option<Incident>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Incident {
    /// The snapshot hasn't been sent.
    Waiting,
    Sent {
        rev: Rev,
        deadline: u64,
    },
    /// Closes with the first revision after this one.
    Published {
        rev: Rev,
    },
}

/// The host has to take over.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Exhausted;

impl Repairs {
    const WINDOW_MS: u64 = 60_000;

    /// The renderer missed something that no snapshot already on its way will bring.
    pub fn request(&mut self, now: u64, allowed: usize) -> Result<(), Exhausted> {
        match self.incident {
            Some(Incident::Waiting) => Ok(()),
            // It got the repair and asks again.
            Some(_) => Err(Exhausted),
            None => {
                self.recent
                    .retain(|began| now.saturating_sub(*began) < Self::WINDOW_MS);
                if self.recent.len() >= allowed {
                    return Err(Exhausted);
                }
                self.recent.push_back(now);
                self.incident = Some(Incident::Waiting);
                Ok(())
            }
        }
    }

    pub fn sent(&mut self, rev: Rev, deadline: u64) {
        if self.incident.is_some() {
            self.incident = Some(Incident::Sent { rev, deadline });
        }
    }

    /// A snapshot that was sent for another reason also has to arrive.
    pub fn expect(&mut self, rev: Rev, deadline: u64) {
        self.incident
            .get_or_insert(Incident::Sent { rev, deadline });
    }

    pub fn acked(&mut self, acked: Rev) {
        self.incident = match self.incident {
            Some(Incident::Sent { rev, .. } | Incident::Published { rev }) if acked > rev => None,
            Some(Incident::Sent { rev, .. }) if acked == rev => Some(Incident::Published { rev }),
            other => other,
        };
    }

    /// The next renderer gets a snapshot anyway, and this incident still isn't over.
    pub fn detached(&mut self) {
        if self.incident.is_some() {
            self.incident = Some(Incident::Waiting);
        }
    }

    pub fn deadline(&self) -> Option<u64> {
        match self.incident {
            Some(Incident::Sent { deadline, .. }) => Some(deadline),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_repair_per_incident() {
        let mut repairs = Repairs::default();
        assert_eq!(repairs.request(0, 3), Ok(()));
        assert_eq!(repairs.request(1, 3), Ok(()), "still the same request");
        repairs.sent(Rev(5), 100);
        assert_eq!(repairs.deadline(), Some(100));
        assert_eq!(repairs.request(2, 3), Err(Exhausted));
    }

    #[test]
    fn an_incident_closes_with_progress() {
        let mut repairs = Repairs::default();
        repairs.request(0, 3).expect("the first");
        repairs.sent(Rev(5), 100);
        repairs.acked(Rev(4));
        assert_eq!(repairs.deadline(), Some(100), "an older one proves nothing");
        repairs.acked(Rev(5));
        assert_eq!(repairs.deadline(), None);
        assert_eq!(repairs.request(1, 3), Err(Exhausted), "nothing moved since");
        repairs.acked(Rev(6));
        assert_eq!(repairs.request(2, 3), Ok(()));
    }

    #[test]
    fn rotation_keeps_the_incident_open() {
        let mut repairs = Repairs::default();
        repairs.request(0, 3).expect("the first");
        repairs.sent(Rev(5), 100);
        repairs.detached();
        assert_eq!(repairs.deadline(), None);
        repairs.sent(Rev(6), 200);
        assert_eq!(repairs.request(1, 3), Err(Exhausted));
    }

    #[test]
    fn incidents_are_limited_over_a_minute() {
        let mut repairs = Repairs::default();
        let mut incident = |now| {
            let allowed = repairs.request(now, 2);
            repairs.sent(Rev(now), now + 10);
            repairs.acked(Rev(now + 1));
            allowed
        };
        assert_eq!(incident(0), Ok(()));
        assert_eq!(incident(30_000), Ok(()));
        assert_eq!(incident(59_999), Err(Exhausted));
        assert_eq!(incident(60_000), Ok(()), "the first one is a minute ago");
    }
}
