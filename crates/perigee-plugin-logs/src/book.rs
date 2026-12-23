//! The bounded store of lines and what may enter it.

use crate::modules::{Sender, Stream, Update, logs::*};
use crate::scrub::{HIDDEN, cut, is_secret_name, scrub};
use perigee_sdk::{StreamControl, StreamSendError, current_call};
use perigee_types::Clock;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tracing::{Level, level_filters::LevelFilter};

const DEFAULT_LINES: usize = 500;
const MAX_LINES: usize = 5_000;
const MAX_STORED_BYTES: usize = 1024 * 1024;
/// Leaves room in the module's result limit for names and numbers.
const MAX_READ_BYTES: usize = 192 * 1024;
/// Of a message before it is scrubbed. More than is stored, so that a secret at the cut is still
/// recognized.
pub(crate) const MAX_RAW: usize = 8 * 1024;
const MAX_TARGET: usize = 128;
const MAX_MESSAGE: usize = 1024;
const MAX_FIELD: usize = 256;
const MAX_FIELDS: usize = 8;

type Redact = dyn Fn(String) -> String + Send + Sync;

struct Shared {
    /// A target and everything below it. The longest match decides.
    rules: BTreeMap<String, LevelFilter>,
    fields: BTreeSet<String>,
    redact: Option<Box<Redact>>,
    max_lines: usize,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    lines: VecDeque<ReadResultLines>,
    bytes: usize,
    last_id: u64,
    watchers: Vec<Watcher>,
    last_watcher: u64,
}

struct Watcher {
    id: u64,
    sender: Sender<WatchResult>,
    /// It knows that there is something to read.
    told: bool,
}

/// Recent log lines that packs may read. Clones share the same lines. An app needs only one,
/// because `tracing` allows one subscriber per process.
#[derive(Clone)]
pub struct LogBook(Arc<Shared>);

impl fmt::Debug for LogBook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LogBook")
            .field("rules", &self.0.rules)
            .finish_non_exhaustive()
    }
}

/// Starts with no targets, so nothing is stored.
pub struct LogBookBuilder {
    rules: BTreeMap<String, LevelFilter>,
    fields: BTreeSet<String>,
    redact: Option<Box<Redact>>,
    max_lines: usize,
    clock: Arc<dyn Clock>,
}

impl LogBookBuilder {
    /// Stores lines of `target` and the targets below it, such as `net::dns` for `net`, up to
    /// `level`. A longer target overrides a shorter one, and [`LevelFilter::OFF`] leaves it out.
    pub fn allow(mut self, target: impl Into<String>, level: LevelFilter) -> Self {
        self.rules.insert(target.into(), level);
        self
    }

    /// Shows the value of a structured field. Other fields keep their name only. A name that
    /// sounds secret, such as `token`, never shows its value.
    pub fn field(mut self, name: impl Into<String>) -> Self {
        self.fields.insert(name.into());
        self
    }

    /// Removes what only the app knows to be private from each message and field value, after
    /// [`scrub`]. If it panics, the line is dropped.
    pub fn redact(mut self, redact: impl Fn(String) -> String + Send + Sync + 'static) -> Self {
        self.redact = Some(Box::new(redact));
        self
    }

    /// Lines kept, 500 by default and 5,000 at most. The oldest one makes room.
    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = lines.clamp(1, MAX_LINES);
        self
    }

    pub fn build(self) -> LogBook {
        LogBook(Arc::new(Shared {
            rules: self.rules,
            fields: self.fields,
            redact: self.redact,
            max_lines: self.max_lines,
            clock: self.clock,
            state: Mutex::default(),
        }))
    }
}

thread_local! {
    /// Set while a line is made, so that a redactor that logs can't call itself.
    static BUSY: Cell<bool> = const { Cell::new(false) };
}

struct Busy;

impl Busy {
    fn enter() -> Option<Self> {
        // `then_some` would make the guard either way, and dropping it would clear the flag.
        (!BUSY.replace(true)).then(|| Self)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.set(false);
    }
}

impl LogBook {
    /// `clock` dates the lines. An app passes the `SystemClock` of `perigee-core`.
    pub fn builder(clock: Arc<dyn Clock>) -> LogBookBuilder {
        LogBookBuilder {
            rules: BTreeMap::new(),
            fields: BTreeSet::new(),
            redact: None,
            max_lines: DEFAULT_LINES,
            clock,
        }
    }

    /// Whether a line would be stored.
    pub fn allows(&self, target: &str, level: Level) -> bool {
        let below = |rule: &str| {
            let rest = target.strip_prefix(rule);
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        };
        (self.0.rules.iter())
            .filter(|(rule, _)| below(rule))
            .max_by_key(|(rule, _)| rule.len())
            .is_some_and(|(_, most)| level <= *most)
    }

    pub(crate) fn most_verbose(&self) -> LevelFilter {
        let levels = self.0.rules.values().copied();
        levels.max().unwrap_or(LevelFilter::OFF)
    }

    /// Stores a line that doesn't come from `tracing`, such as one of the native host.
    pub fn write(&self, level: Level, target: &str, message: &str) {
        let end = message.floor_char_boundary(MAX_RAW);
        self.store(level, target, |_| message[..end].to_owned());
    }

    /// `fill` adds the fields and returns the message, both as they were logged.
    pub(crate) fn store(
        &self,
        level: Level,
        target: &str,
        fill: impl FnOnce(&mut BTreeMap<String, String>) -> String,
    ) {
        if !self.allows(target, level) {
            return;
        }
        let Some(_busy) = Busy::enter() else { return };
        // It runs a redactor of the app and `Debug` of any type.
        let made = catch_unwind(AssertUnwindSafe(|| {
            let mut fields = BTreeMap::new();
            let message = self.clean(&fill(&mut fields), MAX_MESSAGE);
            let fields = (fields.into_iter())
                .map(|(name, value)| {
                    let shown = self.0.fields.contains(&name) && !is_secret_name(&name);
                    let value = if shown {
                        self.clean(&value, MAX_FIELD)
                    } else {
                        HIDDEN.to_owned()
                    };
                    (name, value)
                })
                .collect();
            (message, fields)
        }));
        let Ok((message, fields)) = made else { return };
        let line = ReadResultLines {
            at_ms: self.0.clock.wall_ms() as f64,
            call: current_call().and_then(|call| i64::try_from(call.0).ok()),
            fields,
            id: 0,
            level: match level {
                Level::ERROR => ReadResultLinesLevel::Error,
                Level::WARN => ReadResultLinesLevel::Warn,
                Level::INFO => ReadResultLinesLevel::Info,
                Level::DEBUG => ReadResultLinesLevel::Debug,
                Level::TRACE => ReadResultLinesLevel::Trace,
            },
            message,
            // Long enough for `cut` to see that something is missing.
            target: cut(
                target[..target.floor_char_boundary(MAX_TARGET + 4)].to_owned(),
                MAX_TARGET,
            ),
        };
        self.push(line);
    }

    fn clean(&self, text: &str, most: usize) -> String {
        let text = scrub(text);
        let text = match &self.0.redact {
            Some(redact) => redact(text),
            None => text,
        };
        cut(text, most)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn push(&self, mut line: ReadResultLines) {
        let untold: Vec<_> = {
            let mut state = self.state();
            state.last_id += 1;
            line.id = state.last_id as i64;
            state.bytes += size(&line);
            state.lines.push_back(line);
            while state.lines.len() > self.0.max_lines || state.bytes > MAX_STORED_BYTES {
                let Some(oldest) = state.lines.pop_front() else {
                    break;
                };
                state.bytes -= size(&oldest);
            }
            let untold = state.watchers.iter_mut().filter(|watcher| !watcher.told);
            untold
                .map(|watcher| {
                    watcher.told = true;
                    (watcher.id, watcher.sender.clone())
                })
                .collect()
        };
        // The engine takes locks of its own here, and it may log while it holds them.
        for (id, sender) in untold {
            self.tell(id, &sender);
        }
    }

    fn tell(&self, id: u64, sender: &Sender<WatchResult>) {
        let latest = self.state().last_id as i64;
        let sent = sender.try_send(Update::Item(WatchResult { latest }));
        match sent {
            Ok(()) => {}
            // The next line tries again.
            Err(StreamSendError::Full) => {
                let mut state = self.state();
                let watcher = state.watchers.iter_mut().find(|watcher| watcher.id == id);
                if let Some(watcher) = watcher {
                    watcher.told = false;
                }
            }
            Err(_) => self.forget(id),
        }
    }

    fn forget(&self, id: u64) {
        self.state().watchers.retain(|watcher| watcher.id != id);
    }

    /// Up to `limit` lines with an ID above `after`, of one call or of all.
    pub fn read(&self, after: u64, call: Option<u64>, limit: usize) -> ReadResult {
        let mut state = self.state();
        for watcher in &mut state.watchers {
            watcher.told = false;
        }
        // An ID from before the app restarted.
        let after = if after > state.last_id { 0 } else { after };
        let first = state.last_id + 1 - state.lines.len() as u64;
        let mut result = ReadResult {
            lines: Vec::new(),
            missed: first.saturating_sub(after + 1) as i64,
            more: false,
            next: state.last_id as i64,
        };
        let mut bytes = 0;
        let skipped = (after + 1).saturating_sub(first) as usize;
        for line in state.lines.iter().skip(skipped) {
            if call.is_some_and(|call| line.call != Some(call as i64)) {
                continue;
            }
            bytes += size(line);
            if result.lines.len() == limit || bytes > MAX_READ_BYTES {
                result.more = true;
                result.next = line.id - 1;
                break;
            }
            result.lines.push(line.clone());
        }
        result
    }

    pub(crate) fn watch(&self) -> Stream<WatchResult> {
        let book = self.clone();
        Stream::ordered(move |sender, _| {
            let (id, stored) = {
                let mut state = book.state();
                state.last_watcher += 1;
                let id = state.last_watcher;
                let stored = !state.lines.is_empty();
                state.watchers.push(Watcher {
                    id,
                    sender: sender.clone(),
                    told: stored,
                });
                (id, stored)
            };
            if stored {
                book.tell(id, &sender);
            }
            Box::new(Watch(book, id))
        })
    }

    pub(crate) const fn max_fields() -> usize {
        MAX_FIELDS
    }
}

struct Watch(LogBook, u64);

impl StreamControl for Watch {
    fn cancel(&mut self) {
        self.0.forget(self.1);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn size(line: &ReadResultLines) -> usize {
    let fields = line.fields.iter();
    let fields: usize = fields.map(|(name, value)| name.len() + value.len()).sum();
    size_of::<ReadResultLines>() + line.target.len() + line.message.len() + fields
}

#[cfg(test)]
mod tests {
    use super::Busy;

    #[test]
    fn a_refused_guard_leaves_the_active_one_in_place() {
        let active = Busy::enter().expect("nothing is active");
        assert!(Busy::enter().is_none());
        assert!(Busy::enter().is_none(), "the refusal freed the guard");
        drop(active);
        assert!(Busy::enter().is_some());
    }
}
