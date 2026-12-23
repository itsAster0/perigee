//! One Luau state with a heap ceiling, a time budget and no way for scripts to hide a breach.

use std::cell::{Cell, RefCell};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use mlua::{
    ChunkMode, Compiler, Error, FromLuaMulti, Function, IntoLuaMulti, Lua, Table, Value, VmState,
};
use perigee_sdk::{Interests, Samples};
use perigee_types::error::FaultCode;
use perigee_types::{Clock, HandleMethods};

use crate::loader::Loader;
use crate::methods::Methods;
use crate::sampler::Sampler;
use crate::ui;

/// Everything else that Luau or `mlua` defines is removed: the rest reads clocks, loads code,
/// inspects other functions or writes to the process output.
const GLOBALS: &[&str] = &[
    "assert",
    "bit32",
    "buffer",
    "coroutine",
    "error",
    "getmetatable",
    "ipairs",
    "math",
    "next",
    "pairs",
    "pcall",
    "rawequal",
    "rawget",
    "rawlen",
    "rawset",
    "select",
    "setmetatable",
    "string",
    "table",
    "tonumber",
    "tostring",
    "type",
    "typeof",
    "unpack",
    "utf8",
    "vector",
    "xpcall",
];

/// What ends a context, whatever its script says afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Breach {
    Heap,
    Time,
    /// Our own code panicked while a script was calling it.
    Panic,
}

/// A structured fault raised from Rust into Luau (such as an import or grant refusal).
#[derive(Debug)]
pub struct FaultError {
    pub code: FaultCode,
    pub message: String,
}

impl FaultError {
    pub fn new(code: FaultCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(FaultCode::Denied, message)
    }
}

impl fmt::Display for FaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FaultError {}

/// Returns the structured [`FaultCode`] carried by `error` (or its wrapped cause), if any.
pub fn fault_code(error: &Error) -> Option<FaultCode> {
    match error {
        Error::ExternalError(cause) => cause.downcast_ref::<FaultError>().map(|e| e.code),
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => fault_code(cause),
        _ => None,
    }
}

/// Why a call into the sandbox didn't finish.
#[derive(Debug)]
pub enum Stop {
    Breach(Breach),
    Script(Error),
}

impl Stop {
    pub fn code(&self) -> FaultCode {
        match self {
            Self::Breach(Breach::Heap) => FaultCode::Limit,
            Self::Breach(Breach::Time) => FaultCode::Deadline,
            Self::Breach(Breach::Panic) => FaultCode::Internal,
            Self::Script(error) => fault_code(error).unwrap_or(FaultCode::Script),
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Breach(Breach::Heap) => "the script needs more memory than it may use".into(),
            Self::Breach(Breach::Time) => "the script ran for too long".into(),
            Self::Breach(Breach::Panic) => "the engine failed while serving the script".into(),
            Self::Script(error) => error.to_string(),
        }
    }
}

pub struct Sandbox {
    lua: Lua,
    globals: Table,
    watch: Rc<Watch>,
    pressure: Cell<HeapPressure>,
}

#[derive(Clone, Copy)]
enum HeapPressure {
    Normal,
    Growing,
    Busy(u8),
}

/// Maximum number of pack/plugin source modules held in the VM bytecode cache.
const SOURCE_CACHE_CAP: usize = 128;

/// Maximum combined source and compiled payload per VM, within its existing heap limit.
const SOURCE_CACHE_MAX_BYTES: usize = 1 << 20;

struct Watch {
    breach: Cell<Option<Breach>>,
    turn: Cell<Option<Turn>>,
    turn_ms: Cell<u64>,
    turn_elapsed_ms: Cell<u64>,
    heap_bytes: usize,
    gc_high_water: usize,
    last_gc_live_bytes: Cell<usize>,
    in_gc: Cell<bool>,
    /// Only while somebody wants samples.
    sampler: RefCell<Option<Sampler>>,
    /// The function of the pack that ran when the time was up.
    stopped_in: RefCell<Option<String>>,
    clock: Arc<dyn Clock>,
}

/// One call into the script, in monotonic time except for `cpu_start`.
#[derive(Clone, Copy)]
struct Turn {
    cpu_start: u64,
    turn_ms: u64,
    /// The CPU budget can't be spent before this.
    check_at: u64,
    end: u64,
}

impl Watch {
    /// The first breach stays. Nothing clears it.
    fn fail(&self, breach: Breach) {
        self.breach.set(self.breach.get().or(Some(breach)));
    }

    fn breach(&self) -> Option<Breach> {
        self.breach.get()
    }

    fn start_turn(&self, turn_ms: u64, turn_elapsed_ms: u64) {
        let now = self.clock.monotonic_ms();
        let end = now.saturating_add(turn_elapsed_ms);
        self.turn.set(Some(Turn {
            cpu_start: self.clock.thread_cpu_ms(),
            turn_ms,
            check_at: now.saturating_add(turn_ms).min(end),
            end,
        }));
    }

    /// A thread can't use more CPU time than has passed. So the CPU clock, which is slow to read,
    /// waits until the rest of the budget could have been spent.
    fn is_out_of_time(&self, now: u64) -> bool {
        let Some(turn) = self.turn.get() else {
            return false;
        };
        if now < turn.check_at {
            return false;
        }
        if now >= turn.end {
            return true;
        }
        let used = self.clock.thread_cpu_ms().saturating_sub(turn.cpu_start);
        let left = turn.turn_ms.saturating_sub(used);
        let check_at = now.saturating_add(left).min(turn.end);
        self.turn.set(Some(Turn { check_at, ..turn }));
        left == 0
    }

    /// Runs a full GC cycle when heap usage nears `heap_bytes` so dead garbage alone cannot trip
    /// the sticky hard memory cap. Guarded against re-entrancy (`in_gc`) and rate-limited by an
    /// adaptive headroom margin so genuine OOM loops don't thrash GC on every tick.
    fn maybe_collect(&self, lua: &Lua) {
        if self.in_gc.get() || self.breach().is_some() || self.heap_bytes == 0 {
            return;
        }
        let used = lua.used_memory();
        if used < self.gc_high_water {
            return;
        }
        let min_margin = (self.heap_bytes / 16).clamp(4 * 1024, 64 * 1024);
        let margin = (self.heap_bytes.saturating_sub(used) / 2).max(min_margin);
        if used < self.last_gc_live_bytes.get().saturating_add(margin) {
            return;
        }
        self.in_gc.set(true);
        let _ = lua.gc_collect();
        self.last_gc_live_bytes.set(lua.used_memory());
        self.in_gc.set(false);
    }

    /// Runs at strided VM interrupts (64 ticks in C++, plus after host calls and GC). After a
    /// breach it fails every time, so a script that catches the error only meets it again.
    fn interrupt(&self, lua: &Lua) -> mlua::Result<VmState> {
        if self.breach().is_none() {
            // This runs so often that a second look at the clock would show.
            let now_us = self.clock.monotonic_us();
            if self.is_out_of_time(now_us / 1_000) {
                // The last chance to see what took so long.
                self.sample(lua, now_us);
                self.stopped_in.replace(running(lua));
                self.fail(Breach::Time);
            } else {
                self.maybe_collect(lua);
                self.sample(lua, now_us);
            }
        }
        self.check().map(|()| VmState::Continue)
    }

    fn sample(&self, lua: &Lua, now_us: u64) {
        if let Ok(mut sampler) = self.sampler.try_borrow_mut()
            && let Some(sampler) = &mut *sampler
        {
            sampler.look(lua, now_us);
        }
    }

    /// Marks the start or the end of a turn for the sampler.
    fn mark_turn(&self, mark: impl FnOnce(&mut Sampler, u64)) {
        if let Some(sampler) = &mut *self.sampler.borrow_mut() {
            mark(sampler, self.clock.monotonic_us());
        }
    }

    fn check(&self) -> mlua::Result<()> {
        match self.breach() {
            Some(_) => Err(Error::runtime("this script was stopped")),
            None => Ok(()),
        }
    }

    fn inspect<T>(&self, result: mlua::Result<T>) -> mlua::Result<T> {
        if let Err(error) = &result
            && is_heap(error)
        {
            self.fail(Breach::Heap);
        }
        result
    }
}

/// Serves calls from scripts. A stopped script gets nothing, and a panic never becomes an
/// ordinary error that it could catch.
#[derive(Clone)]
pub struct Gate(Rc<Watch>);

impl Gate {
    pub fn serve<T>(&self, work: impl FnOnce() -> mlua::Result<T>) -> mlua::Result<T> {
        self.0.check()?;
        match catch_unwind(AssertUnwindSafe(work)) {
            Ok(result) => self.0.inspect(result),
            Err(_) => {
                self.0.fail(Breach::Panic);
                Err(Error::runtime("this script was stopped"))
            }
        }
    }
}

/// The innermost function of the pack, by where it was written.
fn running(lua: &Lua) -> Option<String> {
    for level in 0.. {
        let found = lua.inspect_stack(level, |frame| {
            let source = frame.source();
            let file = source
                .short_src
                .as_deref()
                .filter(|file| ui::in_pack(file))?;
            let name = frame.names().name;
            Some(ui::function_name(
                file,
                source.line_defined,
                name.as_deref(),
            ))
        })?;
        if found.is_some() {
            return found;
        }
    }
    None
}

fn is_heap(error: &Error) -> bool {
    match error {
        Error::MemoryError(_) => true,
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => is_heap(cause),
        _ => false,
    }
}

impl Sandbox {
    pub fn new(
        heap_bytes: usize,
        turn_ms: u64,
        turn_elapsed_ms: u64,
        clock: Arc<dyn Clock>,
    ) -> mlua::Result<Self> {
        let lua = Lua::new();
        // Cargo ignores dependency-level patches in an external workspace.
        let version: String = lua.globals().raw_get("_VERSION")?;
        if !version.ends_with("+perigee-vm1") {
            return Err(Error::runtime(
                "Perigee requires the patched luau0-src VM. Configure [patch.crates-io] in the workspace root.",
            ));
        }
        #[cfg(feature = "codegen")]
        lua.enable_jit(false);
        lua.set_compiler(compiler());
        let globals = lua.globals();
        let names: Vec<Value> = globals
            .pairs::<Value, Value>()
            .map(|pair| pair.map(|(name, _)| name))
            .collect::<mlua::Result<_>>()?;
        for name in names {
            let keep = name.as_string().is_some_and(|name| {
                let allowed = |known: &&str| name.as_bytes() == known.as_bytes();
                GLOBALS.iter().any(allowed)
            });
            if !keep {
                globals.raw_remove(name)?;
            }
        }
        // Native Luau VM enforces uncatchable LUA_ERRMEM (see vendor/luau0-src/README.md).
        lua.sandbox(true)?;
        let watch = Rc::new(Watch {
            breach: Cell::new(None),
            turn: Cell::new(None),
            turn_ms: Cell::new(turn_ms),
            turn_elapsed_ms: Cell::new(turn_elapsed_ms),
            heap_bytes,
            gc_high_water: (heap_bytes / 4).saturating_mul(3),
            last_gc_live_bytes: Cell::new(0),
            in_gc: Cell::new(false),
            sampler: RefCell::new(None),
            stopped_in: RefCell::default(),
            clock,
        });
        let seen = watch.clone();
        lua.set_interrupt(move |lua| seen.interrupt(lua));
        lua.set_memory_limit(heap_bytes)?;
        // Capture the trusted builtin before any pack runs.
        lua.set_app_data(crate::convert::RawSet(globals.raw_get("rawset")?));
        lua.set_app_data(SourceCache {
            entries: lua.create_table()?,
            remaining: SOURCE_CACHE_MAX_BYTES.min(heap_bytes / 8),
            count: 0,
            #[cfg(test)]
            hits: 0,
        });
        Ok(Self {
            lua,
            globals,
            watch,
            pressure: Cell::new(HeapPressure::Normal),
        })
    }

    /// Packs stay source-only. This speeds up numeric code and slows down loading.
    #[cfg(feature = "codegen")]
    pub fn enable_codegen(&self) {
        self.lua.enable_jit(true);
    }

    pub fn gate(&self) -> Gate {
        Gate(self.watch.clone())
    }

    pub fn sample(&self, interval: Option<Duration>) {
        let sampler = interval.map(|it| Sampler::new(it.max(Interests::MIN_SAMPLE_INTERVAL)));
        self.watch.sampler.replace(sampler);
    }

    pub fn stopped_in(&self) -> Option<String> {
        self.watch.stopped_in.borrow().clone()
    }

    pub fn take_samples(&self) -> Option<Samples> {
        self.watch.sampler.borrow_mut().as_mut()?.take()
    }

    pub fn heap_bytes(&self) -> usize {
        self.lua.used_memory()
    }

    #[cfg(test)]
    pub(crate) fn gc_collect_for_test(&self) {
        let _ = self.lua.gc_collect();
    }

    /// A function that scripts can call, behind the gate.
    pub fn function<A, R>(
        &self,
        work: impl Fn(&Lua, A) -> mlua::Result<R> + 'static,
    ) -> mlua::Result<Function>
    where
        A: FromLuaMulti,
        R: IntoLuaMulti,
    {
        let gate = self.gate();
        self.lua
            .create_function(move |lua, args| gate.serve(|| work(lua, args)))
    }

    pub fn install_methods(
        &self,
        published: Arc<HandleMethods>,
        loader: Rc<Loader>,
    ) -> Rc<Methods> {
        Methods::install(&self.lua, published, loader, self.gate())
    }

    /// The globals plus `extra`, frozen. Each module gets its own.
    pub fn environment(&self, extra: &[(&str, &Function)]) -> mlua::Result<Table> {
        let env = self.lua.create_table()?;
        for (name, function) in extra {
            env.raw_set(*name, *function)?;
        }
        let meta = self.lua.create_table()?;
        meta.raw_set("__index", &self.globals)?;
        meta.set_readonly(true);
        env.set_metatable(Some(meta))?;
        env.set_readonly(true);
        // Nothing can change it any more, so Luau may resolve names once.
        env.set_safeenv(true);
        Ok(env)
    }

    // Ignore isolated growth during setup. Net growth can disappear on a sweep,
    // so wait several quiet turns before restoring Luau's default pacing.
    fn pace_gc(&self, before: usize) {
        use HeapPressure::{Busy, Growing, Normal};
        let growing = self.lua.used_memory().saturating_sub(before) >= 64 * 1024;
        let next = match (self.pressure.get(), growing) {
            (Normal, true) => Growing,
            (Growing, true) => {
                self.lua.gc_set_pause(130);
                self.lua.gc_set_step_multiplier(400);
                Busy(8)
            }
            (Busy(_), true) => Busy(8),
            (Busy(1), false) => {
                self.lua.gc_set_pause(200);
                self.lua.gc_set_step_multiplier(200);
                Normal
            }
            (Busy(left), false) => Busy(left - 1),
            (_, false) => Normal,
        };
        self.pressure.set(next);
    }

    /// The only way in. A breach is reported even if the script claims success.
    pub fn enter<T>(&self, work: impl FnOnce(&Lua) -> mlua::Result<T>) -> Result<T, Stop> {
        let (turn_ms, turn_elapsed_ms) = (&self.watch.turn_ms, &self.watch.turn_elapsed_ms);
        self.enter_with_budget(turn_ms.get(), turn_elapsed_ms.get(), work)
    }

    /// The budget of later turns.
    pub fn limit_turns(&self, turn_ms: u64, turn_elapsed_ms: u64) {
        self.watch.turn_ms.set(turn_ms);
        self.watch.turn_elapsed_ms.set(turn_elapsed_ms);
    }

    /// Runs one turn with an explicit CPU and wall-clock budget (used for initial mount).
    pub fn enter_with_budget<T>(
        &self,
        turn_ms: u64,
        turn_elapsed_ms: u64,
        work: impl FnOnce(&Lua) -> mlua::Result<T>,
    ) -> Result<T, Stop> {
        if let Some(breach) = self.watch.breach() {
            return Err(Stop::Breach(breach));
        }
        self.watch.maybe_collect(&self.lua);
        let before = self.lua.used_memory();
        self.watch.start_turn(turn_ms, turn_elapsed_ms);
        self.watch.mark_turn(Sampler::start);
        let result = self.watch.inspect(work(&self.lua));
        self.watch.mark_turn(Sampler::stop);
        self.watch.turn.set(None);
        match self.watch.breach() {
            Some(breach) => Err(Stop::Breach(breach)),
            None => {
                if result.is_ok() {
                    self.pace_gc(before);
                }
                self.watch.maybe_collect(&self.lua);
                result.map_err(Stop::Script)
            }
        }
    }
}

/// Stands for everything that decides the output of [`compile_trusted`] besides the source: the
/// Luau release with our patches, and the settings of [`compiler`]. Bytecode on disk is only used
/// while this stays the same.
pub const BYTECODE_COMPILER_FINGERPRINT: &str = "luau-0.709+perigee-vm1-o1-d1";

/// Returns true when Luau source explicitly opts into native codegen via a leading `--!native`
/// pragma or an `@native` function attribute.
pub fn has_native_annotation(source: &str) -> bool {
    let mut in_header = true;
    for line in source.lines() {
        let trimmed = line.trim();
        if in_header {
            if trimmed == "--!native" || trimmed.starts_with("--!native ") {
                return true;
            }
            if !trimmed.is_empty() && !trimmed.starts_with("--") {
                in_header = false;
            }
        }
        if trimmed == "@native"
            || trimmed.starts_with("@native ")
            || trimmed.starts_with("@native\t")
        {
            return true;
        }
    }
    false
}

/// Decides whether native codegen should be enabled when loading a pack module, honoring the
/// pack's [`perigee_types::pack::CodegenPreference`]:
/// - `Never`: always stay on the bytecode interpreter (even if `--!native` or factory default is set).
/// - `Auto`: enable native codegen selectively for modules annotated `--!native` / `@native` (or
///   all modules if the host explicitly enabled `LuauFactory::native_code()`).
/// - `Eager`: enable native codegen for all modules in the pack.
pub fn should_enable_native(
    factory_native: bool,
    preference: perigee_types::pack::CodegenPreference,
    source: &str,
) -> bool {
    use perigee_types::pack::CodegenPreference;
    match preference {
        CodegenPreference::Never => false,
        CodegenPreference::Auto => factory_native || has_native_annotation(source),
        CodegenPreference::Eager => true,
    }
}

/// Compiles trusted embedded or pack Luau text into bytecode with our compiler.
/// Untrusted binary chunks are refused.
pub fn compile_trusted(source: &str) -> mlua::Result<Vec<u8>> {
    if looks_like_binary(source) {
        return Err(Error::runtime("attempt to load a binary chunk"));
    }
    let bytes = compiler().compile(source)?;
    if bytes.is_empty() || bytes[0] == 0 {
        let detail = bytes
            .get(1..)
            .map(|msg| String::from_utf8_lossy(msg).trim().to_owned())
            .filter(|msg| !msg.is_empty())
            .unwrap_or_else(|| "failed to compile Luau source".to_owned());
        return Err(Error::runtime(detail));
    }
    Ok(bytes)
}

/// Loads and runs bytecode that was compiled in-process by [`compile_trusted`].
pub fn evaluate_bytecode(
    lua: &Lua,
    name: &str,
    bytecode: &[u8],
    env: Table,
    argument: Option<&Table>,
) -> mlua::Result<Value> {
    let chunk = lua.load(bytecode).set_mode(ChunkMode::Binary);
    let chunk = chunk.set_name(format!("={name}")).set_environment(env);
    chunk.call(argument)
}

/// Compiles and runs one module, reusing trusted in-process bytecode for identical sources.
/// Only text is accepted: Luau trusts bytecode without checking it.
pub fn evaluate(
    lua: &Lua,
    name: &str,
    source: &str,
    env: Table,
    argument: Option<&Table>,
) -> mlua::Result<Value> {
    if looks_like_binary(source) {
        return Err(Error::SyntaxError {
            message: format!("{name}: attempt to load a binary chunk (mode is 'text')"),
            incomplete_input: false,
        });
    }
    if let Some(bytecode) = cached_bytecode(lua, source)? {
        return evaluate_bytecode(lua, name, &bytecode.as_bytes(), env, argument);
    }
    let chunk = lua.load(source).set_mode(ChunkMode::Text);
    let chunk = chunk.set_name(format!("={name}")).set_environment(env);
    chunk.call(argument)
}

/// Luau bytecode begins with a low format-version byte (`< '\t'`), never valid text syntax.
fn looks_like_binary(source: &str) -> bool {
    source.as_bytes().first().is_some_and(|&byte| byte < b'\t')
}

// Luau owns both keys and bytecode strings, so its allocator charges all retained
// payload and table storage against the VM heap. Never expose this table to scripts.
struct SourceCache {
    entries: Table,
    remaining: usize,
    count: usize,
    #[cfg(test)]
    hits: u64,
}

fn cached_bytecode(lua: &Lua, source: &str) -> mlua::Result<Option<mlua::String>> {
    let Some(mut cache) = lua.app_data_mut::<SourceCache>() else {
        return Ok(None);
    };
    if source.len() > SOURCE_CACHE_MAX_BYTES {
        return Ok(None);
    }
    if let Some(bytes) = cache.entries.raw_get::<Option<mlua::String>>(source)? {
        #[cfg(test)]
        {
            cache.hits += 1;
        }
        return Ok(Some(bytes));
    }
    if cache.count >= SOURCE_CACHE_CAP || source.len() >= cache.remaining {
        return Ok(None);
    }
    // Fall back to the named text loader for syntax errors and uncached chunks.
    let Ok(compiled) = compile_trusted(source) else {
        return Ok(None);
    };
    let size = source.len().saturating_add(compiled.len());
    if size > cache.remaining {
        return Ok(None);
    }
    let bytes = lua.create_string(compiled)?;
    cache.entries.raw_set(source, bytes.clone())?;
    cache.count += 1;
    cache.remaining -= size;
    Ok(Some(bytes))
}

/// Keeps line numbers and function names for error messages.
fn compiler() -> Compiler {
    Compiler::new().set_optimization_level(1).set_debug_level(1)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use perigee_test::ManualClock;

    use super::*;

    const HEAP: usize = 8 << 20;

    #[test]
    fn adaptive_gc_responds_to_sustained_growth_then_backs_off() {
        let sandbox = Probe::new().sandbox;
        let grow = || {
            sandbox
                .enter(|lua| lua.create_buffer(vec![0; 96 * 1024]))
                .unwrap()
        };
        let _first = grow();
        assert_eq!(sandbox.lua.gc_set_pause(200), 200);
        let _second = grow();
        assert_eq!(sandbox.lua.gc_set_pause(130), 130);
        assert_eq!(sandbox.lua.gc_set_step_multiplier(400), 400);
        for _ in 0..7 {
            sandbox.enter(|_| Ok(())).unwrap();
        }
        assert_eq!(sandbox.lua.gc_set_pause(130), 130);
        sandbox.enter(|_| Ok(())).unwrap();
        assert_eq!(sandbox.lua.gc_set_pause(200), 200);
        assert_eq!(sandbox.lua.gc_set_step_multiplier(200), 200);
    }

    /// A sandbox whose scripts can call `command`, which notes its argument.
    struct Probe {
        sandbox: Sandbox,
        command: Function,
        accepted: Rc<RefCell<Vec<String>>>,
    }

    impl Probe {
        /// The budget is 1,000 looks at the clock.
        fn new() -> Self {
            Self::with_clock(ManualClock::ticking(1))
        }

        fn with_clock(clock: ManualClock) -> Self {
            Self::with_limits(1_000, 1_000, Arc::new(clock))
        }

        fn with_limits(turn_ms: u64, turn_elapsed_ms: u64, clock: Arc<ManualClock>) -> Self {
            let sandbox = Sandbox::new(HEAP, turn_ms, turn_elapsed_ms, clock).expect("a sandbox");
            let accepted: Rc<RefCell<Vec<String>>> = Rc::default();
            let seen = accepted.clone();
            let command = sandbox.function(move |_, text: String| {
                assert_ne!(text, "panic", "a bug in a host function");
                seen.borrow_mut().push(text);
                Ok(())
            });
            Self {
                command: command.expect("a function"),
                sandbox,
                accepted,
            }
        }

        fn run(&self, source: &str) -> Result<Value, Stop> {
            self.sandbox.enter(|lua| {
                let env = self.sandbox.environment(&[("command", &self.command)])?;
                evaluate(lua, "test.luau", source, env, None)
            })
        }

        /// Breaks off with `breach`, accepts nothing afterwards and can't be entered again.
        fn expect(&self, breach: Breach, source: &str) {
            let result = self.run(source);
            let stopped = matches!(&result, Err(Stop::Breach(found)) if *found == breach);
            assert!(stopped, "{source}: {result:?}");
            let result = self.run("command('later') return 1");
            assert!(
                matches!(result, Err(Stop::Breach(_))),
                "{source}: {result:?}"
            );
            assert_eq!(*self.accepted.borrow(), [""; 0], "{source}");
        }
    }

    /// Never spends its time budget.
    fn patient() -> Probe {
        Probe::with_clock(ManualClock::new())
    }

    #[test]
    fn a_refused_allocation_can_not_be_hidden() {
        for source in [
            "return table.create(4000000, 1)",
            "pcall(function() return table.create(4000000, 1) end) return 42",
            "pcall(table.create, 4000000, 1) local t = {} for i = 1, 50 do t[i] = {i} end return 42",
            "pcall(table.create, 4000000, 1) command('write') return 42",
            "pcall(table.create, 4000000, 1) pcall(command, 'write') return 42",
            "xpcall(function() return table.create(4000000, 1) end, function() return 'fine' end) return 42",
            "pcall(xpcall, table.create, function() error('other') end, 4000000, 1) return 42",
            "local co = coroutine.create(function() return table.create(4000000, 1) end) coroutine.resume(co) return 42",
            "pcall(coroutine.wrap(function() return table.create(4000000, 1) end)) return 42",
            "local co = coroutine.create(function() error('x') end) coroutine.resume(co) coroutine.close(co) pcall(table.create, 4000000, 1) return 42",
            "local co = coroutine.create(function() pcall(function() coroutine.yield() return table.create(4000000, 1) end) end) coroutine.resume(co) coroutine.resume(co) return 42",
            "pcall(string.rep, 'x', 30000000) return 42",
            "pcall(function() local s = 'x' while true do s ..= s end end) return 42",
            "pcall(buffer.create, 30000000) return 42",
            "pcall(function() local t = {} while true do t[#t + 1] = {1, 2, 3, 4, 5, 6, 7, 8} end end) return 42",
            "local t = table.create(60000, string.rep('x', 400)) pcall(table.concat, t) return 42",
            "local p = setmetatable({}, {__index = function() return table.create(4000000, 1) end}) pcall(function() return p.x end) return 42",
            "pcall(function() pcall(function() pcall(table.create, 4000000, 1) end) end) return 42",
            "pcall(table.sort, {3, 2, 1}, function() return table.create(4000000, 1) end) return 42",
            "pcall(string.gsub, 'abc', '.', function() return table.create(4000000, 1) end) return 42",
        ] {
            patient().expect(Breach::Heap, source);
            #[cfg(feature = "codegen")]
            {
                let native = patient();
                native.sandbox.enable_codegen();
                native.expect(Breach::Heap, source);
            }
        }
    }

    #[test]
    fn a_spent_budget_can_not_be_hidden() {
        for source in [
            "while true do end",
            "while true do pcall(function() while true do end end) end",
            "while true do local co = coroutine.create(function() while true do end end) coroutine.resume(co) end",
            "local function f() return pcall(f) end while true do f() end",
            "pcall(function() while true do end end) return 42",
            "pcall(function() while true do end end) command('write') return 42",
            "pcall(function() while true do end end) pcall(command, 'write') return 42",
            "xpcall(function() while true do end end, function() command('write') end) return 42",
        ] {
            Probe::new().expect(Breach::Time, source);
        }
    }

    /// Runs `source` in a loop whose every step uses `cpu` ms and then waits for `idle` ms.
    fn steps(limits: (u64, u64), steps: u32, cpu: u64, idle: u64) -> (Result<Value, Stop>, u64) {
        let clock = Arc::new(ManualClock::new());
        let probe = Probe::with_limits(limits.0, limits.1, clock.clone());
        let time = clock.clone();
        let step = probe.sandbox.function(move |_, ()| {
            time.work(cpu);
            time.advance(idle);
            Ok(())
        });
        let step = step.expect("a function");
        let before = clock.monotonic_ms();
        let result = probe.sandbox.enter(|lua| {
            let env = probe.sandbox.environment(&[("step", &step)])?;
            let source = format!("for i = 1, {steps} do step() end return 42");
            evaluate(lua, "test.luau", &source, env, None)
        });
        (result, clock.monotonic_ms() - before)
    }

    fn timed_out(result: &Result<Value, Stop>) -> bool {
        matches!(result, Err(Stop::Breach(Breach::Time)))
    }

    #[test]
    fn waiting_for_the_cpu_does_not_spend_the_budget() {
        let (result, elapsed) = steps((250, 2_000), 10, 8, 52);
        assert!(result.is_ok(), "80 ms of work in 600 ms: {result:?}");
        assert_eq!(elapsed, 600);
    }

    #[test]
    fn cpu_time_stops_a_busy_script() {
        let (result, elapsed) = steps((250, 2_000), 1_000, 1, 0);
        assert!(timed_out(&result), "{result:?}");
        assert!((250..=252).contains(&elapsed), "{elapsed}");
        // Half of the time it waits, so the later checks have to find the moment.
        let (result, elapsed) = steps((250, 2_000), 1_000, 1, 1);
        assert!(timed_out(&result), "{result:?}");
        assert!((500..=504).contains(&elapsed), "{elapsed}");
    }

    #[test]
    fn elapsed_time_stops_a_script_that_hardly_runs() {
        let (result, elapsed) = steps((250, 2_000), 1_000, 1, 99);
        assert!(timed_out(&result), "{result:?}");
        assert!((2_000..=2_100).contains(&elapsed), "{elapsed}");
    }

    #[test]
    fn a_host_can_choose_both_limits() {
        assert!(steps((400, 2_000), 300, 1, 0).0.is_ok());
        assert!(timed_out(&steps((100, 2_000), 300, 1, 0).0));
        assert!(steps((250, 4_000), 30, 1, 99).0.is_ok());
        assert!(timed_out(&steps((250, 1_000), 30, 1, 99).0));
    }

    #[test]
    fn checks_rarely_read_the_cpu_clock() {
        let clock = Arc::new(ManualClock::new());
        let probe = Probe::with_limits(250, 2_000, clock.clone());
        probe
            .run("for i = 1, 10000 do end return 42")
            .expect("a fast turn");
        assert_eq!(clock.cpu_looks(), 1, "only where the turn starts");

        // Past the first 250 ms it looks again only when the rest could have been spent.
        let wait = {
            let clock = clock.clone();
            probe.sandbox.function(move |_, ()| {
                clock.advance(300);
                Ok(())
            })
        };
        let wait = wait.expect("a function");
        let result = probe.sandbox.enter(|lua| {
            let env = probe.sandbox.environment(&[("wait", &wait)])?;
            let source = "wait() for i = 1, 10000 do end return 42";
            evaluate(lua, "test.luau", source, env, None)
        });
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(clock.cpu_looks(), 3);
    }

    #[test]
    fn a_panic_can_not_be_caught() {
        for source in [
            "command('panic')",
            "pcall(command, 'panic') command('write') return 42",
            "coroutine.resume(coroutine.create(command), 'panic') return 42",
            "pcall(coroutine.wrap(command), 'panic') return 42",
        ] {
            patient().expect(Breach::Panic, source);
        }
    }

    #[test]
    fn each_call_has_its_own_budget() {
        let probe = Probe::new();
        for _ in 0..20 {
            probe
                .run("for i = 1, 100 do end")
                .expect("well inside the budget");
        }
    }

    #[test]
    fn healthy_scripts_do_not_notice_the_guard() {
        let probe = patient();
        let source = "
            local ok, e = pcall(error, 'boom') assert(not ok and e == 'boom')
            local ok, a, b = pcall(function(x) return x, nil end, 7) assert(ok and a == 7 and b == nil)
            local co = coroutine.create(function() return (pcall(coroutine.yield, 1)) end)
            assert(select(2, coroutine.resume(co)) == 1)
            assert(select(2, coroutine.resume(co)) == true)
            local _, m = xpcall(function() error('y', 0) end, function(e) return e .. '!' end)
            assert(m == 'y!')
            command('ok')";
        probe.run(source).expect("no breach");
        assert_eq!(*probe.accepted.borrow(), ["ok"]);
    }

    #[test]
    fn the_guard_can_not_be_replaced() {
        for source in [
            "pcall = nil",
            "coroutine.resume = function() return true end",
            "buffer.writeu8 = function() end",
            "string.format = nil",
            "getmetatable('').__index = nil",
            "rawset(string, 'format', nil)",
        ] {
            let probe = patient();
            let result = probe.run(source);
            assert!(
                matches!(result, Err(Stop::Script(_))),
                "{source}: {result:?}"
            );
            probe.expect(Breach::Heap, "pcall(table.create, 4000000, 1) return 42");
        }
    }

    #[test]
    fn only_the_listed_globals_exist() {
        let probe = patient();
        for name in [
            "loadstring",
            "getfenv",
            "setfenv",
            "collectgarbage",
            "gcinfo",
            "newproxy",
            "debug",
            "print",
            "os",
            "io",
            "require",
            "_G",
        ] {
            let found = probe
                .run(&format!("return {name}"))
                .expect("a name is fine");
            assert!(found.is_nil(), "{name}");
        }
        for name in GLOBALS {
            let found = probe
                .run(&format!("return {name}"))
                .expect("a name is fine");
            assert!(!found.is_nil(), "{name}");
        }
    }

    #[test]
    fn bytecode_is_not_source() {
        let code = compiler().compile("return 1").expect("bytecode");
        let probe = patient();
        let result = probe.sandbox.enter(|lua| {
            let chunk = lua.load(code.as_slice()).set_mode(ChunkMode::Text);
            chunk.eval::<Value>()
        });
        assert!(matches!(result, Err(Stop::Script(_))), "{result:?}");
    }

    #[test]
    fn untrusted_bytecode_passed_to_evaluate_is_rejected() {
        let probe = patient();
        for payload in ["\u{6}\u{3}\0\0\0", "\u{5}\0\0\0", "\u{0}bad"] {
            let result = probe.sandbox.enter(|lua| {
                let env = probe.sandbox.environment(&[])?;
                evaluate(lua, "evil.luau", payload, env, None)
            });
            let Err(Stop::Script(err)) = result else {
                panic!("expected script error for binary payload, got {result:?}");
            };
            assert!(err.to_string().contains("binary chunk"), "{err}");
            let cached = probe
                .sandbox
                .lua
                .app_data_ref::<SourceCache>()
                .unwrap()
                .entries
                .contains_key(payload)
                .unwrap();
            assert!(!cached, "rejected binary payload must never be cached");
        }
    }

    #[test]
    fn repeated_loads_reuse_cached_bytecode_and_preserve_line_numbers() {
        let source = "-- unique cached_bytecode_line_check_1\nlocal a = nil\nreturn a.missing";
        let first = patient();

        let err1 = first
            .sandbox
            .enter(|lua| {
                let env = first.sandbox.environment(&[])?;
                evaluate(lua, "alpha.luau", source, env, None)
            })
            .expect_err("line 3 errors");
        let hits_before = first
            .sandbox
            .lua
            .app_data_ref::<SourceCache>()
            .unwrap()
            .hits;
        let err2 = first
            .sandbox
            .enter(|lua| {
                let env = first.sandbox.environment(&[])?;
                evaluate(lua, "beta.luau", source, env, None)
            })
            .expect_err("line 3 errors on cached load");
        let hits_after = first
            .sandbox
            .lua
            .app_data_ref::<SourceCache>()
            .unwrap()
            .hits;

        assert!(
            hits_after > hits_before,
            "second load of identical source should hit bytecode cache"
        );
        assert!(
            err1.message().contains("alpha.luau:3"),
            "first load lost line info: {}",
            err1.message()
        );
        assert!(
            err2.message().contains("beta.luau:3"),
            "cached load lost chunk name or line info: {}",
            err2.message()
        );
    }

    #[test]
    fn tight_loop_throttles_monotonic_clock_reads() {
        use std::sync::atomic::{AtomicU64, Ordering};

        struct CountingClock {
            monotonic_reads: AtomicU64,
        }

        impl Clock for CountingClock {
            fn monotonic_ms(&self) -> u64 {
                self.monotonic_reads.fetch_add(1, Ordering::Relaxed);
                0
            }

            fn thread_cpu_ms(&self) -> u64 {
                0
            }

            fn wall_ms(&self) -> i64 {
                0
            }
        }

        let clock = Arc::new(CountingClock {
            monotonic_reads: AtomicU64::new(0),
        });
        let sandbox = Sandbox::new(HEAP, 1_000, 1_000, clock.clone()).expect("sandbox");
        let value = sandbox
            .enter(|lua| {
                let env = sandbox.environment(&[])?;
                evaluate(
                    lua,
                    "loop.luau",
                    "local s = 0 for i = 1, 10000 do s += i end return s",
                    env,
                    None,
                )
            })
            .expect("loop completes");
        assert!(matches!(value, Value::Number(_) | Value::Integer(_)));
        let reads = clock.monotonic_reads.load(Ordering::Relaxed);
        assert!(
            reads < 500,
            "expected far fewer monotonic_ms calls than 10,000 iterations, got {reads}"
        );
    }

    #[test]
    fn compiler_uses_optimization_level_one() {
        let source = "local function add(a, b) return a + b end return add(1, 2)";
        let expected_o1 = Compiler::new()
            .set_optimization_level(1)
            .set_debug_level(1)
            .compile(source)
            .expect("o1 compiles");
        let o2 = Compiler::new()
            .set_optimization_level(2)
            .set_debug_level(1)
            .compile(source)
            .expect("o2 compiles");
        assert_ne!(
            expected_o1, o2,
            "fixture must distinguish Luau O1 from O2 bytecode"
        );
        let actual = compiler().compile(source).expect("sandbox compiler");
        assert_eq!(
            actual, expected_o1,
            "sandbox compiler must stay on opt level 1"
        );
    }

    #[test]
    fn patched_vm_version_marker_is_present() {
        let lua = Lua::new();
        let version: Option<String> = lua.globals().raw_get("_VERSION").expect("_VERSION lookup");
        assert!(
            version
                .as_deref()
                .is_some_and(|v| v.contains("+perigee-vm1")),
            "expected Perigee patched VM version marker in _VERSION, got {version:?}"
        );
    }

    #[test]
    fn bytecode_cache_is_scoped_per_context_bounded_and_accounted() {
        let source = "-- unique context_isolation_check\nreturn 1 + 2";
        let first = patient();
        let second = patient();

        let heap_before = first.sandbox.heap_bytes();
        first.run(source).expect("first context loads source");
        let heap_after = first.sandbox.heap_bytes();
        assert!(
            heap_after > heap_before,
            "retained bytecode must be accounted in sandbox heap_bytes"
        );

        second.run(source).expect("second context loads source");
        assert_eq!(
            second
                .sandbox
                .lua
                .app_data_ref::<SourceCache>()
                .unwrap()
                .hits,
            0
        );
        for n in 0..=SOURCE_CACHE_CAP {
            first.run(&format!("return {n}")).unwrap();
        }
        let cache = first.sandbox.lua.app_data_ref::<SourceCache>().unwrap();
        assert_eq!(cache.count, SOURCE_CACHE_CAP);
        assert!(cache.remaining < SOURCE_CACHE_MAX_BYTES);
        assert_eq!(
            second
                .sandbox
                .lua
                .app_data_ref::<SourceCache>()
                .unwrap()
                .count,
            1
        );
    }

    #[cfg(feature = "codegen")]
    #[test]
    fn native_codegen_throttles_monotonic_clock_reads() {
        use std::sync::atomic::{AtomicU64, Ordering};

        struct CountingClock {
            monotonic_reads: AtomicU64,
        }

        impl Clock for CountingClock {
            fn monotonic_ms(&self) -> u64 {
                self.monotonic_reads.fetch_add(1, Ordering::Relaxed);
                0
            }

            fn thread_cpu_ms(&self) -> u64 {
                0
            }

            fn wall_ms(&self) -> i64 {
                0
            }
        }

        let clock = Arc::new(CountingClock {
            monotonic_reads: AtomicU64::new(0),
        });
        let sandbox = Sandbox::new(HEAP, 1_000, 1_000, clock.clone()).expect("sandbox");
        sandbox.enable_codegen();
        let value = sandbox
            .enter(|lua| {
                let env = sandbox.environment(&[])?;
                evaluate(
                    lua,
                    "loop_codegen.luau",
                    "local s = 0 for i = 1, 10000 do s += i end return s",
                    env,
                    None,
                )
            })
            .expect("codegen loop completes");
        assert!(matches!(value, Value::Number(_) | Value::Integer(_)));
        let reads = clock.monotonic_reads.load(Ordering::Relaxed);
        assert!(
            reads < 500,
            "expected codegen loop to throttle monotonic_ms reads (< 500), got {reads}"
        );
    }
}
