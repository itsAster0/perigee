//! A Do Not Disturb host in memory for tests. It outlives an engine, as the native store does.
use crate::DndActions;
use crate::modules::dnd::*;
use perigee_types::ModuleFault;
use std::sync::{Mutex, MutexGuard, PoisonError};

struct State {
    supported: bool,
    granted: bool,
    settings_exist: bool,
    settings_opened: usize,
    asked: usize,
    rule: Option<Rule>,
}

struct Rule {
    args: SetRuleArgs,
    enabled: bool,
}

/// Android with access by default. Ask it what a schedule does at any time, in Unix milliseconds.
pub struct FakeDndActions(Mutex<State>);

impl Default for FakeDndActions {
    fn default() -> Self {
        Self(Mutex::new(State {
            supported: true,
            granted: true,
            settings_exist: true,
            settings_opened: 0,
            asked: 0,
            rule: None,
        }))
    }
}

impl FakeDndActions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Acts like iOS.
    pub fn unsupported() -> Self {
        let fake = Self::default();
        fake.state().supported = false;
        fake.state().granted = false;
        fake
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The user gives or withdraws access. Android deletes the rule along with the access.
    pub fn set_granted(&self, granted: bool) {
        let mut state = self.state();
        state.granted = granted;
        if !granted {
            state.rule = None;
        }
    }

    /// The user turns the rule on or off in the system settings. Without a rule it returns false.
    pub fn set_rule_enabled(&self, enabled: bool) -> bool {
        let mut state = self.state();
        let Some(rule) = &mut state.rule else {
            return false;
        };
        rule.enabled = enabled;
        true
    }

    /// How often the plugin looked for access.
    pub fn asked(&self) -> usize {
        self.state().asked
    }

    /// Whether a system screen answers `open_access_settings`.
    pub fn set_settings_exist(&self, exist: bool) {
        self.state().settings_exist = exist;
    }

    pub fn settings_opened(&self) -> usize {
        self.state().settings_opened
    }

    /// What the last accepted `set_rule` asked for.
    pub fn rule(&self) -> Option<SetRuleArgs> {
        self.state().rule.as_ref().map(|rule| rule.args.clone())
    }

    /// The windows as sorted spans. Windows that overlap or touch share one.
    pub fn spans(&self) -> Vec<(i64, i64)> {
        spans(&self.windows())
    }

    /// Whether the rule silences the device. A rule that the user turned off never does.
    pub fn is_active_at(&self, now_ms: i64) -> bool {
        self.state().rule.as_ref().is_some_and(|rule| rule.enabled)
            && (self.spans().iter()).any(|&(from, to)| (from..to).contains(&now_ms))
    }

    /// The label of the window that is open. The one that started last wins.
    pub fn active_label_at(&self, now_ms: i64) -> Option<String> {
        if !self.is_active_at(now_ms) {
            return None;
        }
        let mut open: Vec<_> = (self.windows().into_iter())
            .filter(|w| (w.from_ms as i64..w.to_ms as i64).contains(&now_ms))
            .collect();
        open.sort_by(|a, b| b.from_ms.total_cmp(&a.from_ms));
        open.into_iter().next().map(|w| w.label)
    }

    /// When a host next wakes up: the end of the current span or the start of the next one.
    pub fn next_transition_after(&self, now_ms: i64) -> Option<i64> {
        let (from, to) = (self.spans().into_iter()).find(|&(_, to)| to > now_ms)?;
        Some(if from > now_ms { from } else { to })
    }

    fn windows(&self) -> Vec<SetRuleArgsWindows> {
        self.rule().map(|rule| rule.windows).unwrap_or_default()
    }
}

fn spans(windows: &[SetRuleArgsWindows]) -> Vec<(i64, i64)> {
    let mut sorted: Vec<_> = (windows.iter())
        .map(|w| (w.from_ms as i64, w.to_ms as i64))
        .collect();
    sorted.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (from, to) in sorted {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    merged
}

impl DndActions for FakeDndActions {
    fn status(&self) -> Result<StatusResult, ModuleFault> {
        let mut state = self.state();
        state.asked += 1;
        Ok(StatusResult {
            supported: state.supported,
            granted: state.granted,
        })
    }
    fn open_access_settings(&self) -> Result<bool, ModuleFault> {
        let mut state = self.state();
        if state.settings_exist {
            state.settings_opened += 1;
        }
        Ok(state.settings_exist)
    }
    fn set_rule(&self, args: SetRuleArgs) -> Result<bool, ModuleFault> {
        let mut state = self.state();
        if !state.granted {
            return Ok(false);
        }
        let enabled = state.rule.as_ref().is_none_or(|rule| rule.enabled);
        state.rule = Some(Rule { args, enabled });
        Ok(true)
    }
    fn remove_rule(&self) -> Result<bool, ModuleFault> {
        self.state().rule = None;
        Ok(true)
    }
}
