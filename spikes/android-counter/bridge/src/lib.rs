//! Exports for the Android counter. Follows the rules from docs/spikes/boltffi.md.
boltffi::scaffolding!();
use boltffi::*;

use engine::driver::{Handle, Setup, spawn};
use engine::engine::{Clock, Completer, Data, JobHost, Limits, Ports, Sink, Timing};
use engine::layout::{Env, TextPort, TextReq, TextSize, Width};
use engine::vm::LuauFactory;
use engine::wire::{self, Format, Props, Reader, Value, Writer, prop};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[error]
#[derive(Clone, Debug)]
pub enum BridgeError {
    Failed { reason: String },
}
impl From<boltffi::UnexpectedFfiCallbackError> for BridgeError {
    fn from(e: boltffi::UnexpectedFfiCallbackError) -> Self {
        Self::Failed { reason: e.to_string() }
    }
}

#[data]
#[derive(Clone, Copy, Debug)]
pub struct HostEnv {
    pub width: i32,
    pub height: i32,
    pub density: f32,
    pub font_scale: f32,
    pub pad_h: i32,
    pub pad_v: i32,
    pub min_w: i32,
    pub min_h: i32,
}

#[data]
#[derive(Clone, Copy, Debug)]
pub struct TurnTiming {
    pub queued: i64,
    pub vm: i64,
    pub layout: i64,
    pub measure: i64,
    pub encode: i64,
    pub measure_calls: i32,
    pub measure_requests: i32,
}

/// Requests and answers are packed bytes, so one call can carry one text or four hundred.
#[export]
pub trait HostText: Send + Sync {
    fn measure(&self, requests: Vec<u8>) -> Result<Vec<u8>, BridgeError>;
}

#[export]
pub trait HostSink: Send + Sync {
    fn deliver(&self, batch: Vec<u8>, timing: TurnTiming) -> Result<(), BridgeError>;
    /// The engine thread ended. Empty when it was disposed normally.
    fn stopped(&self, reason: String) -> Result<(), BridgeError>;
}

struct Text(Arc<dyn HostText>);
impl TextPort for Text {
    fn measure(&self, requests: &[TextReq]) -> Result<Vec<TextSize>, String> {
        let mut w = Writer::default();
        w.u32(requests.len() as u32);
        for r in requests {
            w.u32(r.role as u32);
            w.u32(match r.width {
                Width::MaxContent => -1,
                Width::MinContent => -2,
                Width::Exact(n) => n.max(0),
            } as u32);
            w.bytes(r.text.as_bytes());
        }
        let reply = self.0.measure(w.0).map_err(|e| format!("{e:?}"))?;
        let mut r = Reader(&reply);
        let mut sizes = Vec::with_capacity(requests.len());
        for _ in requests {
            let mut next = || r.u32().map(|v| v as i32).map_err(|e| format!("{e:?}"));
            sizes.push(TextSize { w: next()?, h: next()?, lines: next()? });
        }
        r.finish().map_err(|e| format!("{e:?}"))?;
        Ok(sizes)
    }
}

struct Out(Arc<dyn HostSink>);
impl Sink for Out {
    fn deliver(&self, batch: Vec<u8>, t: Timing) -> Result<(), String> {
        let timing = TurnTiming {
            queued: t.queued as i64,
            vm: t.vm as i64,
            layout: t.layout as i64,
            measure: t.measure as i64,
            encode: t.encode as i64,
            measure_calls: t.measure_calls as i32,
            measure_requests: t.measure_requests as i32,
        };
        self.0.deliver(batch, timing).map_err(|e| format!("{e:?}"))
    }
}

struct RealClock(Instant);
impl Clock for RealClock {
    fn monotonic_ms(&self) -> u64 {
        self.0.elapsed().as_millis() as u64
    }
    fn wall_ms(&self) -> i64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
    }
}

struct NoJobs;
impl JobHost for NoJobs {
    fn start(&self, _: &str, done: Completer) {
        done.finish(0);
    }
}

fn guard<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, BridgeError> {
    catch_unwind(AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err("panic".into()))
        .map_err(|reason| BridgeError::Failed { reason })
}

impl From<HostEnv> for Env {
    fn from(e: HostEnv) -> Self {
        Env {
            width: e.width,
            height: e.height,
            density: e.density,
            font_scale: e.font_scale,
            button: [e.pad_h, e.pad_v, e.min_w, e.min_h],
        }
    }
}

#[export]
pub struct Counter {
    handle: Handle,
    watcher: Mutex<Option<JoinHandle<()>>>,
}

#[export]
impl Counter {
    pub fn new(host_env: HostEnv, tagged: bool, prefetch: bool, text: Arc<dyn HostText>, sink: Arc<dyn HostSink>) -> Result<Counter, BridgeError> {
        guard(move || {
            let clock = Arc::new(RealClock(Instant::now()));
            let now = clock.clone();
            let setup = Setup {
                ports: Ports {
                    clock,
                    text: Arc::new(Text(text)),
                    sink: Arc::new(Out(sink.clone())),
                    jobs: Arc::new(NoJobs),
                    vm: Arc::new(LuauFactory { source: include_str!("../../engine/lua/counter.luau").into() }),
                    trace: Arc::default(),
                    permits: Arc::new(AtomicUsize::new(0)),
                },
                limits: Limits::default(),
                env: host_env.into(),
                format: if tagged { Format::Tagged } else { Format::Schema },
                prefetch,
            };
            let wait = move |deadline: u64| Duration::from_millis(deadline.saturating_sub(now.monotonic_ms()));
            let (handle, thread) = spawn(setup, wait, None)?;
            let watcher = std::thread::spawn(move || {
                let reason = match thread.join() {
                    Ok(Ok(())) => String::new(),
                    Ok(Err(e)) => e,
                    Err(_) => "engine panicked".into(),
                };
                let _ = sink.stopped(reason);
            });
            Ok(Counter { handle, watcher: Mutex::new(Some(watcher)) })
        })
    }
    pub fn press(&self, node: i64, binding: i32, seq: i64) -> bool {
        self.handle.send(Data::Press { node: node as u64, binding: binding as u32, seq: seq as u64, at: Instant::now() })
    }
    pub fn host_input(&self, value: i32) -> bool {
        self.handle.send(Data::HostInput(value))
    }
    pub fn ack(&self, rev: i64) {
        self.handle.ack(rev as u64);
    }
    pub fn set_env(&self, host_env: HostEnv) {
        self.handle.set_env(host_env.into());
    }
    /// Asks the engine to stop. `stopped` reports the end, so main never waits.
    pub fn dispose(&self) {
        self.handle.dispose();
        drop(self.watcher.lock().unwrap_or_else(|e| e.into_inner()).take());
    }
}

fn cards(format: Format) -> (Vec<Vec<u8>>, Vec<Props>) {
    let props: Vec<Props> = (0..400)
        .map(|i| {
            Props::from([
                (prop::TEXT, Value::Str(format!("Card {i}: the room has moved to the second floor, next to the stairs."))),
                (prop::ROLE, Value::Int(i % 2)),
            ])
        })
        .collect();
    (props.iter().map(|p| wire::encode_props(format, &wire::TEXT, p)).collect(), props)
}

/// 400 payloads, each with a length prefix, for the Kotlin decoder.
#[export]
pub fn wire_samples(tagged: bool) -> Vec<u8> {
    let (payloads, _) = cards(if tagged { Format::Tagged } else { Format::Schema });
    let mut w = Writer::default();
    for p in payloads {
        w.bytes(&p);
    }
    w.0
}

#[export]
pub fn wire_bench(tagged: bool) -> String {
    let format = if tagged { Format::Tagged } else { Format::Schema };
    let (payloads, props) = cards(format);
    let bytes: usize = payloads.iter().map(Vec::len).sum();
    let time = |mut work: Box<dyn FnMut()>| {
        let mut runs: Vec<u128> = (0..101)
            .map(|_| {
                let start = Instant::now();
                work();
                start.elapsed().as_nanos()
            })
            .collect();
        runs.sort();
        runs[50] as f64 / 1e6
    };
    let encode = time(Box::new(move || {
        for p in &props {
            std::hint::black_box(wire::encode_props(format, &wire::TEXT, p));
        }
    }));
    let decode = time(Box::new(move || {
        for p in &payloads {
            let _ = std::hint::black_box(wire::decode_props(format, &wire::TEXT, p));
        }
    }));
    format!("{bytes} bytes, rust encode {encode:.3} ms, decode {decode:.3} ms")
}

/// Measures every text on a Rust thread, one call each or all in one call. Returns microseconds.
#[export]
pub fn measure_bench(text: Arc<dyn HostText>, texts: Vec<String>, width: i32, batched: bool) -> Result<i64, BridgeError> {
    guard(move || {
        std::thread::spawn(move || {
            let port = Text(text);
            let requests: Vec<_> =
                texts.into_iter().enumerate().map(|(i, text)| TextReq { text, role: (i % 2) as i32, width: Width::Exact(width) }).collect();
            let start = Instant::now();
            if batched {
                port.measure(&requests)?;
            } else {
                for r in &requests {
                    port.measure(std::slice::from_ref(r))?;
                }
            }
            Ok(start.elapsed().as_micros() as i64)
        })
        .join()
        .unwrap_or_else(|_| Err("panic".into()))
    })
}

static EMPTY_CALLS: AtomicUsize = AtomicUsize::new(0);
/// For the cost of one export call with no work in it.
#[export]
pub fn empty_call() -> i32 {
    EMPTY_CALLS.fetch_add(1, Ordering::Relaxed) as i32
}
