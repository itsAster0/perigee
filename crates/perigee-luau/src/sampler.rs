//! Notes which functions run, at regular points in time.
//!
//! Only the engine thread may read a Lua stack, so this runs inside the interrupt that the sandbox
//! has anyway. It copies numbers. Others work out what they mean.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use mlua::Lua;
use perigee_sdk::{Frame, Samples, Stack};

/// Functions of one stack, from the innermost.
const MAX_DEPTH: usize = 32;
/// Different stacks of one turn.
const MAX_STACKS: usize = 64;
/// Different functions of one context. Their names are kept as long as it lives.
const MAX_FUNCTIONS: usize = 4096;
const MAX_NAME: usize = 64;

/// Points in time are `interval` apart. Whatever runs when one passes gets it, so a long call into
/// the engine counts for the function that made it.
pub(crate) struct Sampler {
    interval_us: u64,
    /// Points up to here are counted.
    seen_us: u64,
    /// By source and first line.
    ids: HashMap<Arc<str>, HashMap<u32, u32>>,
    functions: Vec<Frame>,
    /// Reused, so that most samples allocate nothing.
    stack: Vec<(u32, u32)>,
    stacks: Vec<Stack>,
    unknown: u32,
}

impl Sampler {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval_us: u64::try_from(interval.as_micros())
                .unwrap_or(u64::MAX)
                .max(1),
            seen_us: 0,
            ids: HashMap::new(),
            functions: Vec::new(),
            stack: Vec::with_capacity(MAX_DEPTH),
            stacks: Vec::new(),
            unknown: 0,
        }
    }

    pub fn start(&mut self, now_us: u64) {
        self.seen_us = now_us;
    }

    /// Too late to see what ran at the last points of the turn.
    pub fn stop(&mut self, now_us: u64) {
        self.unknown = self.unknown.saturating_add(self.points(now_us));
    }

    /// How many points have passed since the last call.
    fn points(&mut self, now_us: u64) -> u32 {
        let passed = (now_us / self.interval_us).saturating_sub(self.seen_us / self.interval_us);
        self.seen_us = self.seen_us.max(now_us);
        u32::try_from(passed).unwrap_or(u32::MAX)
    }

    pub fn look(&mut self, lua: &Lua, now_us: u64) {
        let points = self.points(now_us);
        if points == 0 {
            return;
        }
        self.read(lua);
        let found = (self.stacks.iter_mut()).find(|stack| stack.frames == self.stack);
        if let Some(stack) = found {
            stack.count = stack.count.saturating_add(points);
        } else if self.stack.is_empty() || self.stacks.len() >= MAX_STACKS {
            self.unknown = self.unknown.saturating_add(points);
        } else {
            self.stacks.push(Stack {
                frames: self.stack.clone(),
                count: points,
            });
        }
    }

    fn read(&mut self, lua: &Lua) {
        self.stack.clear();
        for level in 0.. {
            if self.stack.len() == MAX_DEPTH {
                break;
            }
            let (ids, functions) = (&mut self.ids, &mut self.functions);
            let frame = lua.inspect_stack(level, |frame| {
                let source = frame.source();
                let line = frame.current_line().unwrap_or(0);
                let name = source.short_src.as_deref().filter(|_| source.what != "C")?;
                let start = number(source.line_defined.unwrap_or(0));
                let known = ids.get(name).and_then(|lines| lines.get(&start)).copied();
                let id = known.or_else(|| {
                    if functions.len() >= MAX_FUNCTIONS {
                        return None;
                    }
                    let id = number(functions.len());
                    let source: Arc<str> = name.into();
                    let function = frame.names().name.map(|name| {
                        let end = name.floor_char_boundary(MAX_NAME);
                        name[..end].into()
                    });
                    functions.push(Frame {
                        source: source.clone(),
                        function,
                        line: start,
                    });
                    ids.entry(source).or_default().insert(start, id);
                    Some(id)
                })?;
                Some((id, number(line)))
            });
            match frame {
                None => break,
                Some(None) => {}
                Some(Some(frame)) => self.stack.push(frame),
            }
        }
    }

    /// Hands over what was found, with only the functions that it needs.
    pub fn take(&mut self) -> Option<Samples> {
        if self.stacks.is_empty() && self.unknown == 0 {
            return None;
        }
        let mut stacks = std::mem::take(&mut self.stacks);
        let mut frames = Vec::new();
        let mut moved: HashMap<u32, u32> = HashMap::new();
        for (id, _) in stacks.iter_mut().flat_map(|stack| &mut stack.frames) {
            *id = *moved.entry(*id).or_insert_with(|| {
                frames.push(self.functions[*id as usize].clone());
                number(frames.len() - 1)
            });
        }
        Some(Samples {
            interval_us: self.interval_us,
            frames,
            stacks,
            unknown: std::mem::take(&mut self.unknown),
        })
    }
}

fn number(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}
