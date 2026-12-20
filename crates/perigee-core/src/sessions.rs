//! Which session is active, which are over, and what the engine hasn't applied yet.

use std::collections::{BTreeMap, BTreeSet};

use perigee_types::SessionGen;

use crate::engine::Refused;

/// Changes that may wait for one turn. A stalled engine refuses the rest. Each retirement is also
/// one notice, and this leaves most of an observer's queue to others.
const MAX_WAITING: usize = 64;
/// Separate runs of retired sessions to remember for the life of the engine. Consecutive ones
/// share a run, so only scattered IDs can use these up. Then a new run is refused: forgetting one
/// would let its sessions back in, and joining two would retire sessions that nobody ended.
const MAX_RUNS: usize = 256;

#[derive(Default)]
pub(crate) struct Sessions {
    active: SessionGen,
    retired: Retired,
    waiting: Waiting,
}

/// Accepted since the last turn. Every change comes before the retirements: a session is never
/// the target of a change after it was retired, and has no contexts left after it was replaced.
#[derive(Default)]
pub(crate) struct Waiting {
    changes: Vec<(SessionGen, SessionGen)>,
    pub retired: BTreeSet<SessionGen>,
}

impl Waiting {
    /// The newest session that replaced another.
    pub fn newest(&self) -> Option<SessionGen> {
        self.changes.last().map(|(_, to)| *to)
    }

    /// Where a context of `session` belongs now. `None` if it stays.
    pub fn moved(&self, session: SessionGen) -> Option<SessionGen> {
        let follow = |at, (from, to): &(_, _)| if at == *from { *to } else { at };
        let now = self.changes.iter().fold(session, follow);
        (now != session).then_some(now)
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.retired.is_empty()
    }
}

impl Sessions {
    pub fn active(&self) -> SessionGen {
        self.active
    }

    pub fn is_retired(&self, session: SessionGen) -> bool {
        self.retired.contains(session)
    }

    /// Contexts of the active session move to `next`. Others keep theirs.
    pub fn replace(&mut self, next: SessionGen) -> Result<(), Refused> {
        if next <= self.active {
            return Err(Refused::Retired);
        }
        if self.waiting.changes.len() >= MAX_WAITING {
            return Err(Refused::Full);
        }
        self.retired.insert(self.active)?;
        self.waiting.changes.push((self.active, next));
        self.active = next;
        Ok(())
    }

    /// Ends `session`, and advances the active one past it at once.
    pub fn retire(&mut self, session: SessionGen) -> Result<(), Refused> {
        let retired = &mut self.waiting.retired;
        if !retired.contains(&session) && retired.len() >= MAX_WAITING {
            return Err(Refused::Full);
        }
        self.retired.insert(session)?;
        retired.insert(session);
        self.active = self.active.max(SessionGen(session.0.saturating_add(1)));
        Ok(())
    }

    pub fn has_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// A context that waits to start may have to move first.
    pub fn has_changes(&self) -> bool {
        !self.waiting.changes.is_empty()
    }

    pub fn take_waiting(&mut self) -> Waiting {
        std::mem::take(&mut self.waiting)
    }
}

/// Runs of retired sessions, from the first to the last of each.
#[derive(Default)]
struct Retired(BTreeMap<u64, u64>);

impl Retired {
    fn contains(&self, SessionGen(session): SessionGen) -> bool {
        let run = self.0.range(..=session).next_back();
        run.is_some_and(|(_, last)| session <= *last)
    }

    /// Changes nothing when there is no room.
    fn insert(&mut self, session: SessionGen) -> Result<(), Refused> {
        if self.contains(session) {
            return Ok(());
        }
        let SessionGen(id) = session;
        let before = (self.0.range(..id).next_back())
            .filter(|(_, last)| last.checked_add(1) == Some(id))
            .map(|(first, _)| *first);
        let after = (id.checked_add(1)).and_then(|next| Some((next, *self.0.get(&next)?)));
        if before.is_none() && after.is_none() && self.0.len() >= MAX_RUNS {
            return Err(Refused::Full);
        }
        if let Some((next, _)) = after {
            self.0.remove(&next);
        }
        let last = after.map_or(id, |(_, last)| last);
        self.0.insert(before.unwrap_or(id), last);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_account_churn_takes_one_run() {
        let mut sessions = Sessions::default();
        for session in 0..10_000 {
            sessions.retire(SessionGen(session)).expect("room");
            sessions.take_waiting();
        }
        assert_eq!(sessions.retired.0.len(), 1);
        assert!(sessions.is_retired(SessionGen(9_999)));
        assert!(!sessions.is_retired(sessions.active()));
    }

    /// Retires 1, 4, 7 and so on, until there is no room for another run.
    fn scattered() -> Sessions {
        let mut sessions = Sessions::default();
        for index in 0..MAX_RUNS as u64 {
            sessions.retire(SessionGen(index * 3 + 1)).expect("room");
            sessions.take_waiting();
        }
        sessions
    }

    #[test]
    fn a_full_history_refuses_new_runs_and_changes_nothing() {
        let mut sessions = scattered();
        let (active, runs) = (sessions.active(), sessions.retired.0.clone());
        let far = SessionGen(1_000_000);
        assert_eq!(sessions.retire(far), Err(Refused::Full));
        assert_eq!(sessions.active(), active);
        assert_eq!(sessions.retired.0, runs);
        assert!(!sessions.has_waiting());

        // The active session is next to the last run, and the one after it isn't.
        sessions.replace(far).expect("it joins a run");
        sessions.take_waiting();
        let runs = sessions.retired.0.clone();
        let next = SessionGen(2_000_000);
        assert_eq!(sessions.replace(next), Err(Refused::Full));
        assert_eq!(sessions.active(), far);
        assert_eq!(sessions.retired.0, runs);
        assert!(!sessions.has_waiting());
    }

    #[test]
    fn a_full_history_retires_neighbours_and_never_unrelated_sessions() {
        let mut sessions = scattered();
        let total = MAX_RUNS as u64 * 3;
        for id in 0..total {
            assert_eq!(sessions.is_retired(SessionGen(id)), id % 3 == 1, "{id}");
        }
        // 2 extends the first run, and 3 joins it with the second.
        sessions.retire(SessionGen(2)).expect("a neighbour");
        sessions.retire(SessionGen(3)).expect("a neighbour");
        assert_eq!(sessions.retired.0.len(), MAX_RUNS - 1);
        for id in 0..total {
            let ended = id % 3 == 1 || id == 2 || id == 3;
            assert_eq!(sessions.is_retired(SessionGen(id)), ended, "{id}");
        }
    }

    #[test]
    fn neighbours_join_in_any_order() {
        let mut retired = Retired::default();
        for session in [4, 2, 3, 2, u64::MAX, u64::MAX - 1] {
            retired.insert(SessionGen(session)).expect("room");
        }
        assert_eq!(
            retired.0,
            BTreeMap::from([(2, 4), (u64::MAX - 1, u64::MAX)])
        );
        assert!(!retired.contains(SessionGen(5)));
    }

    #[test]
    fn a_context_follows_every_change_of_its_own_session() {
        let mut sessions = Sessions::default();
        sessions.replace(SessionGen(3)).expect("newer");
        sessions.replace(SessionGen(8)).expect("newer");
        let waiting = sessions.take_waiting();
        assert_eq!(waiting.moved(SessionGen(0)), Some(SessionGen(8)));
        assert_eq!(waiting.moved(SessionGen(3)), Some(SessionGen(8)));
        assert_eq!(waiting.moved(SessionGen(5)), None);
    }

    #[test]
    fn a_stalled_engine_refuses_more_changes() {
        let mut sessions = Sessions::default();
        let refused = (1..).find(|next| sessions.replace(SessionGen(*next)).is_err());
        assert_eq!(refused, Some(MAX_WAITING as u64 + 1));
        assert_eq!(sessions.active(), SessionGen(MAX_WAITING as u64));
        sessions.take_waiting();
        assert_eq!(sessions.replace(SessionGen(1_000)), Ok(()));
    }
}
