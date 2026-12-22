//! Acts out the alarms that show, redraw and take down frames.
use super::{FakeNotifications, State};
use crate::modules::notifications::{PostArgs, PostArgsProgress};
use crate::{Frame, FrameSet};
use std::collections::BTreeMap;

/// One time that a frame was put on screen, replaced or redrawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    /// `group/id`.
    pub key: String,
    pub at_ms: f64,
    /// False when it changed in place.
    pub alerts: bool,
    /// Where a bar that follows the clock stood.
    pub progress: Option<f64>,
    pub notice: PostArgs,
}

pub(super) struct Group {
    frames: Vec<Frame>,
    redraw_every_ms: Option<f64>,
    /// The start of the frame that each ID showed last, even if it was dismissed since.
    drawn: BTreeMap<String, f64>,
    wake_ms: f64,
}

/// `None` unless the bar follows the clock.
fn bar(progress: &PostArgsProgress, now: f64) -> Option<f64> {
    let (from, to) = (progress.from_ms?, progress.to_ms?);
    Some((((now - from) / (to - from)).clamp(0.0, 1.0) * progress.bar_max()).floor())
}

impl State {
    pub(super) fn schedule(&mut self, set: FrameSet) -> bool {
        let known = |frame: &Frame| self.channels.contains_key(&frame.notice.channel);
        if !set.frames.iter().all(known) {
            return false;
        }
        let group = Group {
            frames: set.frames,
            redraw_every_ms: set.redraw_every_ms,
            drawn: (self.groups.remove(&set.group)).map_or_else(BTreeMap::new, |old| old.drawn),
            wake_ms: 0.0,
        };
        self.draw(&set.group, group, true);
        self.permission == "granted"
    }

    pub(super) fn clear(&mut self, name: &str) {
        for id in self.groups.remove(name).into_iter().flat_map(|g| g.drawn) {
            self.shown.remove(&format!("{name}/{}", id.0));
        }
    }

    /// Brings the screen in line with the clock and plans the next wakeup.
    fn draw(&mut self, name: &str, mut group: Group, scheduled: bool) {
        let now = self.clock_ms;
        group.frames.retain(|frame| frame.end_ms > now);
        let mut current: BTreeMap<&str, &Frame> = BTreeMap::new();
        for frame in group.frames.iter().filter(|frame| frame.from_ms <= now) {
            let shown = current.entry(&frame.notice.id).or_insert(frame);
            if frame.from_ms >= shown.from_ms {
                *shown = frame;
            }
        }
        if self.permission != "granted" {
            current.clear();
        }
        for id in group
            .drawn
            .keys()
            .filter(|id| !current.contains_key(id.as_str()))
        {
            self.shown.remove(&format!("{name}/{id}"));
        }
        let mut moving = false;
        for (id, frame) in &current {
            let key = format!("{name}/{id}");
            let on_screen = self.shown.contains_key(&key);
            let progress = frame.notice.progress.as_ref();
            let same = group.drawn.get(*id) == Some(&frame.from_ms);
            if same && !scheduled && !on_screen {
                continue; // It was dismissed.
            }
            moving |= progress.is_some_and(|p| p.to_ms.is_some_and(|to| now < to));
            let position = progress.and_then(|p| bar(p, now));
            if same && !scheduled && position.is_none() {
                continue; // It still looks right.
            }
            self.shown.insert(key.clone(), frame.notice.clone());
            self.draws.push(Draw {
                key,
                at_ms: now,
                alerts: !on_screen,
                progress: position,
                notice: frame.notice.clone(),
            });
        }
        group.drawn = (current.iter())
            .map(|(id, frame)| (id.to_string(), frame.from_ms))
            .collect();
        let edges = group.frames.iter().map(|frame| {
            if frame.from_ms > now {
                frame.from_ms
            } else {
                frame.end_ms
            }
        });
        let redraw = (group.redraw_every_ms.filter(|_| moving)).map(|every| now + every);
        if let Some(wake_ms) = edges.chain(redraw).reduce(f64::min) {
            group.wake_ms = wake_ms;
            self.groups.insert(name.into(), group);
        }
    }

    fn next_wakeup(&self) -> Option<f64> {
        self.groups
            .values()
            .map(|group| group.wake_ms)
            .reduce(f64::min)
    }
}

impl FakeNotifications {
    /// Moves the clock and runs every alarm on the way.
    pub fn advance_to_ms(&self, now: f64) {
        let mut state = self.state();
        while let Some(at) = state.next_wakeup().filter(|at| *at <= now) {
            state.clock_ms = state.clock_ms.max(at);
            state.wakeups.push(at);
            let due =
                |(name, group): (&String, &Group)| (group.wake_ms <= at).then(|| name.clone());
            for name in state.groups.iter().filter_map(due).collect::<Vec<_>>() {
                if let Some(group) = state.groups.remove(&name) {
                    state.draw(&name, group, false);
                }
            }
        }
        state.clock_ms = now;
    }

    /// When the next alarm is due. There is none without frames to come.
    pub fn next_wakeup_ms(&self) -> Option<f64> {
        self.state().next_wakeup()
    }

    /// Every alarm that ran so far.
    pub fn wakeups(&self) -> Vec<f64> {
        self.state().wakeups.clone()
    }

    /// Takes the record of what was drawn.
    pub fn take_draws(&self) -> Vec<Draw> {
        std::mem::take(&mut self.state().draws)
    }

    /// How many frames of a group are still stored.
    pub fn frames(&self, group: &str) -> usize {
        self.state()
            .groups
            .get(group)
            .map_or(0, |group| group.frames.len())
    }
}
