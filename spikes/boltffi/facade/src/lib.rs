//! Reusable engine facade. The only crate here that plays the role of `perigee-ffi`.
boltffi::scaffolding!();

/// What an app bridge needs in order to export its constructor. The macros expand to
/// `::boltffi::…`, so the bridge aliases this module's crate (see `bridge/src/lib.rs`).
#[doc(hidden)]
pub use boltffi::{__dart_sync_ffi, __private};
pub use boltffi::{data, error, export, scaffolding};

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Instant;

static LIVE_THREADS: AtomicU32 = AtomicU32::new(0);
static BORROWS: AtomicU32 = AtomicU32::new(0);
static FREED_WHILE_BORROWED: AtomicU32 = AtomicU32::new(0);

#[data]
#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub name: String,
}

#[data]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSize {
    pub width: f32,
    pub height: f32,
}

#[data]
#[derive(Clone, Debug)]
pub struct RunReport {
    pub measured: u32,
    pub failed: u32,
    pub delivered: u32,
    pub micros: u64,
    pub thread_name: String,
    pub extensions: String,
}

/// Failures Kotlin reports from `measure`.
#[error]
#[derive(Clone, Debug, PartialEq)]
pub enum MeasureError {
    Rejected { reason: String },
    /// The callback threw something it did not declare.
    Unexpected { reason: String },
}

impl From<boltffi::UnexpectedFfiCallbackError> for MeasureError {
    fn from(error: boltffi::UnexpectedFfiCallbackError) -> Self {
        Self::Unexpected { reason: error.to_string() }
    }
}

#[error]
#[derive(Clone, Debug, PartialEq)]
pub enum EngineError {
    InvalidConfig { reason: String },
    Measure { reason: String },
    Panicked { reason: String },
    Stopped,
}

#[export]
pub trait TextPort: Send + Sync {
    fn measure(&self, text: String, max_width: f32) -> Result<TextSize, MeasureError>;
}

#[export]
pub trait BatchSink: Send + Sync {
    fn deliver(&self, sequence: u32, batch: Vec<u8>);
    fn finished(&self, report: RunReport);
}

/// What an app links in. Plain Rust: it never crosses the boundary.
pub trait Extension: Send + 'static {
    fn name(&self) -> String;
}

enum Command {
    Run { measures: u32, delivers: u32 },
    MeasureOnce { text: String, reply: mpsc::Sender<Result<TextSize, EngineError>> },
    Panic { reply: mpsc::Sender<Result<TextSize, EngineError>> },
    Stop,
}

#[export]
pub struct Engine {
    commands: mpsc::Sender<Command>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    /// Rust-only constructor for app bridges.
    pub fn with_extensions(
        config: EngineConfig,
        measurer: Arc<dyn TextPort>,
        sink: Arc<dyn BatchSink>,
        extensions: Vec<Box<dyn Extension>>,
    ) -> Result<Engine, EngineError> {
        if config.name.is_empty() {
            return Err(EngineError::InvalidConfig { reason: "name is empty".into() });
        }
        let (commands, inbox) = mpsc::channel();
        let names = extensions.iter().map(|e| e.name()).collect::<Vec<_>>().join(",");
        let thread = thread::Builder::new()
            .name("perigee-engine".into())
            .spawn(move || {
                LIVE_THREADS.fetch_add(1, Ordering::SeqCst);
                run(inbox, measurer, sink, names);
                LIVE_THREADS.fetch_sub(1, Ordering::SeqCst);
            })
            .map_err(|e| EngineError::InvalidConfig { reason: e.to_string() })?;
        Ok(Engine { commands, thread: Mutex::new(Some(thread)) })
    }

    fn ask(
        &self,
        command: impl FnOnce(mpsc::Sender<Result<TextSize, EngineError>>) -> Command,
    ) -> Result<TextSize, EngineError> {
        let (reply, answer) = mpsc::channel();
        self.commands.send(command(reply)).map_err(|_| EngineError::Stopped)?;
        answer.recv().map_err(|_| EngineError::Stopped)?
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if BORROWS.load(Ordering::SeqCst) > 0 {
            FREED_WHILE_BORROWED.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// How often an engine was freed while one of its methods was still running.
#[export]
pub fn freed_while_borrowed() -> u32 {
    FREED_WHILE_BORROWED.load(Ordering::SeqCst)
}

#[export]
impl Engine {
    /// Stays inside a `&self` call for a while. It never reads `self` again, so a
    /// concurrent release is counted by `Drop` without touching freed memory.
    pub fn hold(&self, millis: u32) {
        BORROWS.fetch_add(1, Ordering::SeqCst);
        thread::sleep(std::time::Duration::from_millis(millis.into()));
        BORROWS.fetch_sub(1, Ordering::SeqCst);
    }
    pub fn new(
        config: EngineConfig,
        measurer: Arc<dyn TextPort>,
        sink: Arc<dyn BatchSink>,
    ) -> Result<Engine, EngineError> {
        Self::with_extensions(config, measurer, sink, Vec::new())
    }
    /// Starts the callback burst and returns at once. The report arrives at `finished`.
    pub fn start_run(&self, measures: u32, delivers: u32) -> Result<(), EngineError> {
        self.commands.send(Command::Run { measures, delivers }).map_err(|_| EngineError::Stopped)
    }
    /// One `measure` on the engine thread. Blocks the caller, so never call it from main.
    pub fn measure_once(&self, text: String) -> Result<TextSize, EngineError> {
        self.ask(|reply| Command::MeasureOnce { text, reply })
    }
    /// Panics on the engine thread. The engine's own guard turns it into a typed error.
    pub fn panic_on_engine(&self) -> Result<TextSize, EngineError> {
        self.ask(|reply| Command::Panic { reply })
    }
    /// Panics in the export, guarded by the facade.
    pub fn panic_guarded(&self) -> Result<u32, EngineError> {
        guard(|| deliberate_panic("guarded export"))
    }
    /// Panics in the export with nothing but the generated wrapper around it.
    pub fn panic_unguarded(&self) -> u32 {
        deliberate_panic("unguarded export")
    }
    /// Stops the engine and joins its thread. Safe to call twice.
    pub fn stop(&self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = thread.join();
        }
    }
}

#[export]
pub fn live_engine_threads() -> u32 {
    LIVE_THREADS.load(Ordering::SeqCst)
}

/// Aborts the process from a known function, to test symbolization after stripping.
#[export]
pub fn crash_for_symbols(depth: u32) -> u32 {
    synthetic_fault_outer(depth)
}

#[inline(never)]
fn synthetic_fault_outer(depth: u32) -> u32 {
    std::hint::black_box(synthetic_fault_inner(std::hint::black_box(depth)) + 1)
}

#[inline(never)]
fn synthetic_fault_inner(depth: u32) -> u32 {
    if std::hint::black_box(depth) > 0 {
        std::process::abort();
    }
    depth
}

#[inline(never)]
fn deliberate_panic(what: &str) -> u32 {
    if std::hint::black_box(true) {
        panic!("synthetic panic: {what}");
    }
    0
}

/// Converts a panic to a typed error before it reaches the boundary.
pub fn guard<T>(work: impl FnOnce() -> T) -> Result<T, EngineError> {
    catch_unwind(AssertUnwindSafe(work))
        .map_err(|payload| EngineError::Panicked { reason: panic_text(&*payload) })
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
        .unwrap_or_else(|| "unknown panic".into())
}

fn run(
    inbox: mpsc::Receiver<Command>,
    measurer: Arc<dyn TextPort>,
    sink: Arc<dyn BatchSink>,
    extensions: String,
) {
    while let Ok(command) = inbox.recv() {
        match command {
            Command::Stop => break,
            Command::Panic { reply } => {
                let _ = reply.send(guard(|| {
                    deliberate_panic("engine thread");
                    TextSize { width: 0.0, height: 0.0 }
                }));
            }
            Command::MeasureOnce { text, reply } => {
                let _ = reply.send(match measurer.measure(text, 100.0) {
                    Ok(size) => Ok(size),
                    Err(MeasureError::Rejected { reason }) => {
                        Err(EngineError::Measure { reason: format!("rejected: {reason}") })
                    }
                    Err(MeasureError::Unexpected { reason }) => {
                        Err(EngineError::Measure { reason: format!("unexpected: {reason}") })
                    }
                });
            }
            Command::Run { measures, delivers } => {
                let start = Instant::now();
                let every = (measures / delivers.max(1)).max(1);
                let (mut measured, mut failed, mut delivered) = (0, 0, 0);
                for i in 0..measures {
                    let text = format!("row {i} వార్త 👋");
                    let width = 1.0 + (i % 300) as f32;
                    match measurer.measure(text.clone(), width) {
                        // Kotlin echoes the width and the UTF-16 length, so a mixed-up reply shows.
                        Ok(s) if s.width == width && s.height == text.encode_utf16().count() as f32 => {
                            measured += 1
                        }
                        _ => failed += 1,
                    }
                    if i % every == every - 1 && delivered < delivers {
                        let mut batch = delivered.to_le_bytes().to_vec();
                        batch.resize(256, (delivered % 251) as u8);
                        sink.deliver(delivered, batch);
                        delivered += 1;
                    }
                }
                sink.finished(RunReport {
                    measured,
                    failed,
                    delivered,
                    micros: start.elapsed().as_micros() as u64,
                    thread_name: thread::current().name().unwrap_or("?").into(),
                    extensions: extensions.clone(),
                });
            }
        }
    }
}
