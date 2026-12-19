//! One bounded turn. Both drivers run exactly this code.
use crate::layout::{Env, TextPort, Tree};
use crate::vm::{Effects, Request, Vm, VmFactory};
use crate::wire::{Batch, Format, Op, encode_batch};
use async_channel::{Receiver, Sender};
use async_executor::LocalExecutor;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub trait Clock: Send + Sync {
    fn monotonic_ms(&self) -> u64;
    fn wall_ms(&self) -> i64;
}

/// Durations in nanoseconds for one delivered batch.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    /// Press accepted to turn start, for the newest press in this batch.
    pub queued: u64,
    pub vm: u64,
    pub layout: u64,
    pub measure: u64,
    pub encode: u64,
    pub measure_calls: u32,
    pub measure_requests: u32,
}

pub trait Sink: Send + Sync {
    fn deliver(&self, batch: Vec<u8>, timing: Timing) -> Result<(), String>;
}

/// Runs jobs somewhere else. Must not block.
pub trait JobHost: Send + Sync {
    fn start(&self, name: &str, done: Completer);
}

/// Returned when the job really exits, whatever the caller did in the meantime.
pub struct Permit(Arc<AtomicUsize>);
impl Drop for Permit {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Completer {
    result: Sender<i32>,
    _permit: Permit,
}
impl Completer {
    /// Never blocks and never fails: the slot was reserved when the job was admitted.
    pub fn finish(self, value: i32) {
        let _ = self.result.try_send(value);
    }
}

pub enum Data {
    Press { node: u64, binding: u32, seq: u64, at: Instant },
    HostInput(i32),
}

/// Control needs no queue: every signal is the newest value or a flag, so it can't fill up.
#[derive(Default)]
pub struct Control {
    pub acked: AtomicU64,
    pub env: Mutex<Option<Env>>,
    pub revoke_jobs: AtomicBool,
    pub dispose: AtomicBool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// More work is ready. Run another turn at once.
    Ready,
    /// Nothing to do before this monotonic time.
    Until(u64),
    Idle,
    Stopped,
}

pub struct Limits {
    pub data: usize,
    pub events_per_turn: usize,
    pub timers_per_turn: usize,
    pub tasks_per_turn: usize,
    pub jobs: usize,
    pub unacked: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self { data: 32, events_per_turn: 8, timers_per_turn: 8, tasks_per_turn: 8, jobs: 2, unacked: 2 }
    }
}

pub struct Ports {
    pub clock: Arc<dyn Clock>,
    pub text: Arc<dyn TextPort>,
    pub sink: Arc<dyn Sink>,
    pub jobs: Arc<dyn JobHost>,
    pub vm: Arc<dyn VmFactory>,
    pub trace: Arc<Mutex<Vec<String>>>,
    /// Shared by the host, so it outlives an engine whose jobs are still running.
    pub permits: Arc<AtomicUsize>,
}

type Results = Rc<RefCell<VecDeque<(u32, Option<i32>)>>>;

pub struct Engine {
    // The VM drops first, on the owner thread.
    vm: Option<Box<dyn Vm>>,
    ports: Ports,
    limits: Limits,
    control: Arc<Control>,
    data: Receiver<Data>,
    pub executor: Rc<LocalExecutor<'static>>,
    results: Results,
    jobs: HashMap<u32, ()>,
    jobs_allowed: bool,
    timers: BinaryHeap<Reverse<(u64, u64, u32)>>,
    timer_seq: u64,
    pub tree: Tree,
    env: Env,
    pending: Vec<Op>,
    rev: u64,
    sent: u64,
    /// The renderer fell behind, so the next batch is a snapshot.
    collapsed: bool,
    last_seq: u64,
    started: bool,
    timing: Timing,
}

impl Engine {
    pub fn new(ports: Ports, limits: Limits, env: Env, format: Format, control: Arc<Control>, data: Receiver<Data>) -> Result<Self, String> {
        let vm = ports.vm.create()?;
        Ok(Self {
            vm: Some(vm),
            ports,
            limits,
            control,
            data,
            executor: Rc::new(LocalExecutor::new()),
            results: Results::default(),
            jobs: HashMap::new(),
            jobs_allowed: true,
            timers: BinaryHeap::new(),
            timer_seq: 0,
            tree: Tree::new(format),
            env,
            pending: Vec::new(),
            rev: 0,
            sent: 0,
            collapsed: false,
            last_seq: 0,
            started: false,
            timing: Timing::default(),
        })
    }

    fn note(&self, text: impl Into<String>) {
        self.ports.trace.lock().unwrap_or_else(|e| e.into_inner()).push(text.into());
    }

    /// Order: control, finished jobs, due timers, inputs, layout, delivery.
    pub fn turn(&mut self) -> Result<Next, String> {
        if self.control.dispose.load(Ordering::SeqCst) {
            self.note("disposed");
            self.data.close();
            self.jobs.clear();
            self.vm = None;
            return Ok(Next::Stopped);
        }
        self.timing = Timing::default();
        let started = Instant::now();
        let mut more = false;
        if self.control.revoke_jobs.load(Ordering::SeqCst) && self.jobs_allowed {
            self.jobs_allowed = false;
            let n = self.jobs.len();
            self.jobs.clear();
            self.note(format!("revoked {n}"));
        }
        let env = self.control.env.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(env) = env.filter(|e| *e != self.env) {
            self.env = env;
            self.tree.env_changed(&self.env);
            self.rev += 1;
        }
        if !self.started {
            self.started = true;
            self.tree.env_changed(&self.env);
            self.enter("mount", |vm| vm.mount())?;
        }

        let mut polled = 0;
        while polled < self.limits.tasks_per_turn && self.executor.try_tick() {
            polled += 1;
        }
        more |= polled == self.limits.tasks_per_turn;
        loop {
            let Some((callback, value)) = self.results.borrow_mut().pop_front() else { break };
            if self.jobs.remove(&callback).is_none() {
                self.note(format!("late result {callback} dropped"));
                continue;
            }
            self.enter(&format!("job {callback} = {value:?}"), |vm| vm.call(callback, value))?;
        }

        let now = self.ports.clock.monotonic_ms();
        for fired in 0.. {
            let Some(Reverse((deadline, _, callback))) = self.timers.peek().copied().filter(|t| t.0.0 <= now) else { break };
            if fired == self.limits.timers_per_turn {
                more = true;
                break;
            }
            self.timers.pop();
            self.enter(&format!("timer {callback} due {deadline}"), |vm| vm.call(callback, None))?;
        }

        for taken in 0.. {
            if taken == self.limits.events_per_turn {
                more |= !self.data.is_empty();
                break;
            }
            match self.data.try_recv() {
                Err(_) => break,
                Ok(Data::HostInput(v)) => self.enter(&format!("input {v}"), |vm| vm.host_input(v))?,
                Ok(Data::Press { node, binding, seq, at }) => {
                    if seq <= self.last_seq {
                        self.note(format!("press {seq} duplicate"));
                        continue;
                    }
                    self.last_seq = seq;
                    let Some(handler) = self.tree.handler(node, binding) else {
                        self.note(format!("press {seq} stale"));
                        continue;
                    };
                    self.timing.queued = started.saturating_duration_since(at).as_nanos() as u64;
                    self.enter(&format!("press {seq}"), |vm| vm.call(handler, None))?;
                }
            }
        }

        self.publish()?;
        Ok(if more {
            Next::Ready
        } else if let Some(Reverse((deadline, ..))) = self.timers.peek() {
            Next::Until(*deadline)
        } else {
            Next::Idle
        })
    }

    fn enter(&mut self, what: &str, f: impl FnOnce(&mut Box<dyn Vm>) -> Result<Effects, String>) -> Result<(), String> {
        self.note(what);
        let start = Instant::now();
        let vm = self.vm.as_mut().ok_or("no vm")?;
        let effects = f(vm)?;
        self.timing.vm += start.elapsed().as_nanos() as u64;
        if !effects.ops.is_empty() {
            let ops = self.tree.apply(effects.ops, &self.env);
            self.pending.extend(ops);
            self.rev += 1;
        }
        for request in effects.requests {
            match request {
                Request::After { ms, callback } => {
                    self.timer_seq += 1;
                    let deadline = self.ports.clock.monotonic_ms() + ms;
                    self.timers.push(Reverse((deadline, self.timer_seq, callback)));
                }
                Request::Cancel { callback } => {
                    let found = self.jobs.remove(&callback).is_some();
                    self.note(format!("cancel {callback} {found}"));
                }
                Request::Job { name, callback } => self.start_job(&name, callback),
            }
        }
        Ok(())
    }

    fn start_job(&mut self, name: &str, callback: u32) {
        let limit = self.limits.jobs;
        let admitted = self.jobs_allowed
            && self.ports.permits.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < limit).then_some(n + 1)).is_ok();
        if !admitted {
            self.note(format!("refused {name}"));
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        self.jobs.insert(callback, ());
        let results = self.results.clone();
        // The task only queues the result. Nothing but a turn enters the VM.
        self.executor
            .spawn(async move {
                let value = rx.recv().await.ok();
                results.borrow_mut().push_back((callback, value));
            })
            .detach();
        self.note(format!("started {name}"));
        self.ports.jobs.start(name, Completer { result: tx, _permit: Permit(self.ports.permits.clone()) });
    }

    fn publish(&mut self) -> Result<(), String> {
        let behind = self.sent.saturating_sub(self.control.acked.load(Ordering::SeqCst));
        if self.rev != self.sent && behind < self.limits.unacked {
            let start = Instant::now();
            let timed = Timed { port: &*self.ports.text, nanos: AtomicU64::new(0) };
            (self.tree.port_calls, self.tree.port_requests) = (0, 0);
            let places = self.tree.layout(&timed)?;
            self.timing.layout = start.elapsed().as_nanos() as u64;
            self.timing.measure = timed.nanos.into_inner();
            self.timing.measure_calls = self.tree.port_calls;
            self.timing.measure_requests = self.tree.port_requests;
            let start = Instant::now();
            let mut ops = std::mem::take(&mut self.pending);
            if self.collapsed {
                ops = self.tree.snapshot();
            } else {
                ops.extend(places);
            }
            // Acks count batches, not revisions skipped while the renderer was behind.
            let base = self.sent;
            let batch = encode_batch(&Batch { base_rev: base, rev: base + 1, snapshot: self.collapsed, ops });
            self.timing.encode = start.elapsed().as_nanos() as u64;
            self.note(format!("batch {}{}", base + 1, if self.collapsed { " snapshot" } else { "" }));
            self.collapsed = false;
            self.sent = base + 1;
            self.rev = self.sent;
            self.ports.sink.deliver(batch, self.timing)?;
        } else if self.rev != self.sent && !self.pending.is_empty() {
            // Nothing queues up behind a stalled renderer: the tree already holds the result.
            self.pending.clear();
            self.collapsed = true;
        }
        Ok(())
    }
}

struct Timed<'a> {
    port: &'a dyn TextPort,
    nanos: AtomicU64,
}
impl TextPort for Timed<'_> {
    fn measure(&self, requests: &[crate::layout::TextReq]) -> Result<Vec<crate::layout::TextSize>, String> {
        let start = Instant::now();
        let out = self.port.measure(requests);
        self.nanos.fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        out
    }
}
