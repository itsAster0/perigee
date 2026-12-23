//! A calendar host in memory for tests. It outlives an engine, as the device's calendar does.
use crate::CalendarActions;
use crate::modules::calendar::*;
use perigee_types::ModuleFault;
use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Clone, Debug, PartialEq)]
pub struct FakeCalendar {
    pub name: String,
    pub color: Option<String>,
    pub time_zone: String,
    /// In the order they were added, history included.
    pub events: Vec<FakeEvent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FakeEvent {
    pub event: SyncArgsEvents,
    /// `UTC` for an all-day event.
    pub time_zone: String,
}

struct State {
    status: StatusResult,
    answer: RequestResult,
    prompts: usize,
    asked: usize,
    calendar: Option<FakeCalendar>,
}

/// Android with access by default.
pub struct FakeCalendarActions(Mutex<State>);

impl Default for FakeCalendarActions {
    fn default() -> Self {
        Self(Mutex::new(State {
            status: StatusResult::Granted,
            answer: RequestResult::Granted,
            prompts: 0,
            asked: 0,
            calendar: None,
        }))
    }
}

impl FakeCalendarActions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acts like iOS.
    pub fn unsupported() -> Self {
        let fake = Self::default();
        fake.set_status(StatusResult::Unsupported);
        fake
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The calendar stays when the user withdraws access.
    pub fn set_status(&self, status: StatusResult) {
        self.state().status = status;
    }

    /// What the user picks in the next prompts.
    pub fn set_answer(&self, answer: RequestResult) {
        self.state().answer = answer;
    }

    /// How often the user saw a prompt. With access there is none.
    pub fn prompts(&self) -> usize {
        self.state().prompts
    }

    /// How often the plugin looked for access.
    pub fn asked(&self) -> usize {
        self.state().asked
    }

    pub fn calendar(&self) -> Option<FakeCalendar> {
        self.state().calendar.clone()
    }

    /// The newest event under this key.
    pub fn event(&self, key: &str) -> Option<SyncArgsEvents> {
        let events = self.calendar()?.events;
        (events.into_iter().rev().map(|e| e.event)).find(|event| event.key == key)
    }
}

/// An absent field and its empty value mean the same.
fn stored(mut event: SyncArgsEvents, time_zone: &str) -> FakeEvent {
    let all_day = event.all_day.unwrap_or_default();
    event.all_day = Some(all_day);
    event.location = event.location.filter(|s| !s.is_empty());
    event.description = event.description.filter(|s| !s.is_empty());
    FakeEvent {
        event,
        time_zone: if all_day { "UTC" } else { time_zone }.into(),
    }
}

impl CalendarActions for FakeCalendarActions {
    fn status(&self) -> Result<StatusResult, ModuleFault> {
        let mut state = self.state();
        state.asked += 1;
        Ok(state.status.clone())
    }
    fn request(&self) -> Result<RequestResult, ModuleFault> {
        let mut state = self.state();
        if state.status == StatusResult::Granted {
            return Ok(RequestResult::Granted);
        }
        state.prompts += 1;
        state.status = match state.answer {
            RequestResult::Granted => StatusResult::Granted,
            RequestResult::Denied => StatusResult::Denied,
        };
        Ok(state.answer.clone())
    }
    fn sync(&self, args: SyncArgs) -> Result<SyncResult, ModuleFault> {
        let mut state = self.state();
        let old = state.calendar.take();
        let (old_color, old_events) = old.map(|c| (c.color, c.events)).unwrap_or_default();
        let (mut events, mut live): (Vec<_>, Vec<_>) =
            (old_events.into_iter()).partition(|stored| stored.event.end_ms < args.from_ms);
        let (mut inserted, mut updated, mut unchanged) = (0, 0, 0);
        for event in args.events {
            let wanted = stored(event, &args.time_zone);
            let same_key = |e: &FakeEvent| e.event.key == wanted.event.key;
            let at =
                (live.iter().position(|e| *e == wanted)).or_else(|| live.iter().position(same_key));
            match at.map(|at| live.remove(at)) {
                Some(kept) if kept == wanted => unchanged += 1,
                Some(_) => updated += 1,
                None if wanted.event.end_ms < args.from_ms => continue,
                None => inserted += 1,
            }
            events.push(wanted);
        }
        state.calendar = Some(FakeCalendar {
            name: args.name,
            color: args.color.or(old_color),
            time_zone: args.time_zone,
            events,
        });
        Ok(SyncResult {
            inserted: f64::from(inserted),
            updated: f64::from(updated),
            deleted: live.len() as f64,
            unchanged: f64::from(unchanged),
        })
    }
    fn remove(&self) -> Result<bool, ModuleFault> {
        Ok(self.state().calendar.take().is_some())
    }
}
