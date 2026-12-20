//! One Luau state with a heap ceiling, a time budget and no way for scripts to hide a breach.

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use mlua::{
    Buffer, ChunkMode, Compiler, Error, FromLuaMulti, Function, IntoLuaMulti, Lua, Table, Value,
    VmState,
};
use perigee_types::Clock;
use perigee_types::error::FaultCode;

const GUARD: &str = include_str!("guard.luau");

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
}

/// Interrupts between monotonic clock checks inside a tight pure-Luau loop.
const INTERRUPT_CLOCK_STRIDE: u32 = 64;

/// Maximum number of pack/plugin source modules held in the process-wide bytecode cache.
const SOURCE_CACHE_CAP: usize = 128;

/// Avoid pinning abnormally large one-off scripts in the process-wide cache.
const SOURCE_CACHE_MAX_BYTES: usize = 1 << 20;

struct Watch {
    /// Set to 1 by the guard when a script catches a refused allocation.
    denied: Buffer,
    breach: Cell<Option<Breach>>,
    turn: Cell<Option<Turn>>,
    /// Counts down interrupts until the next monotonic clock check; 0 checks immediately.
    clock_countdown: Cell<u32>,
    turn_ms: u64,
    turn_elapsed_ms: u64,
    clock: Arc<dyn Clock>,
}

/// One call into the script, in monotonic time except for `cpu_start`.
#[derive(Clone, Copy)]
struct Turn {
    cpu_start: u64,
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
        if self.denied.read_bytes::<1>(0) != [0] {
            self.fail(Breach::Heap);
        }
        self.breach.get()
    }

    fn start_turn(&self) {
        self.clock_countdown.set(0);
        let now = self.clock.monotonic_ms();
        let end = now.saturating_add(self.turn_elapsed_ms);
        self.turn.set(Some(Turn {
            cpu_start: self.clock.thread_cpu_ms(),
            check_at: now.saturating_add(self.turn_ms).min(end),
            end,
        }));
    }

    /// A thread can't use more CPU time than has passed. So the CPU clock, which is slow to read,
    /// waits until the rest of the budget could have been spent.
    fn is_out_of_time(&self) -> bool {
        let Some(turn) = self.turn.get() else {
            return false;
        };
        let now = self.clock.monotonic_ms();
        if now < turn.check_at {
            return false;
        }
        if now >= turn.end {
            return true;
        }
        let used = self.clock.thread_cpu_ms().saturating_sub(turn.cpu_start);
        let left = self.turn_ms.saturating_sub(used);
        let check_at = now.saturating_add(left).min(turn.end);
        self.turn.set(Some(Turn { check_at, ..turn }));
        left == 0
    }

    /// Runs at loops, calls and allocations. After a breach it fails every time, so a script
    /// that catches the error only meets it again.
    fn interrupt(&self) -> mlua::Result<VmState> {
        if self.breach().is_some() {
            return Err(Error::runtime("this script was stopped"));
        }
        let remaining = self.clock_countdown.get();
        if remaining == 0 {
            self.clock_countdown.set(INTERRUPT_CLOCK_STRIDE - 1);
            if self.is_out_of_time() {
                self.fail(Breach::Time);
                return Err(Error::runtime("this script was stopped"));
            }
        } else {
            self.clock_countdown.set(remaining - 1);
        }
        Ok(VmState::Continue)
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
        let outcome = match catch_unwind(AssertUnwindSafe(work)) {
            Ok(result) => self.0.inspect(result),
            Err(_) => {
                self.0.fail(Breach::Panic);
                Err(Error::runtime("this script was stopped"))
            }
        };
        // A host call may spend wall or CPU time, so re-check on the next interrupt.
        self.0.clock_countdown.set(0);
        outcome
    }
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
        let denied = lua.create_buffer([0u8])?;
        lua.load(guard_bytecode())
            .set_name("=@perigee/guard")
            .set_mode(ChunkMode::Binary)
            .call::<()>((denied.clone(), globals.clone()))?;
        lua.sandbox(true)?;
        let watch = Rc::new(Watch {
            denied,
            breach: Cell::new(None),
            turn: Cell::new(None),
            clock_countdown: Cell::new(0),
            turn_ms,
            turn_elapsed_ms,
            clock,
        });
        let seen = watch.clone();
        lua.set_interrupt(move |_| seen.interrupt());
        lua.set_memory_limit(heap_bytes)?;
        Ok(Self {
            lua,
            globals,
            watch,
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

    pub fn heap_bytes(&self) -> usize {
        self.lua.used_memory()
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

    /// The only way in. A breach is reported even if the script claims success.
    pub fn enter<T>(&self, work: impl FnOnce(&Lua) -> mlua::Result<T>) -> Result<T, Stop> {
        if let Some(breach) = self.watch.breach() {
            return Err(Stop::Breach(breach));
        }
        self.watch.start_turn();
        let result = self.watch.inspect(work(&self.lua));
        self.watch.turn.set(None);
        match self.watch.breach() {
            Some(breach) => Err(Stop::Breach(breach)),
            None => result.map_err(Stop::Script),
        }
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
        return Err(Error::runtime("failed to compile Luau source"));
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
    if let Some(bytecode) = cached_bytecode(source) {
        return evaluate_bytecode(lua, name, &bytecode, env, argument);
    }
    let chunk = lua.load(source).set_mode(ChunkMode::Text);
    let chunk = chunk.set_name(format!("={name}")).set_environment(env);
    chunk.call(argument)
}

/// Luau bytecode begins with a low format-version byte (`< '\t'`), never valid text syntax.
fn looks_like_binary(source: &str) -> bool {
    source.as_bytes().first().is_some_and(|&byte| byte < b'\t')
}

fn guard_bytecode() -> &'static [u8] {
    static BYTECODE: OnceLock<Vec<u8>> = OnceLock::new();
    BYTECODE.get_or_init(|| compile_trusted(GUARD).expect("embedded guard.luau must compile"))
}

struct SourceCache {
    entries: HashMap<Arc<str>, Arc<[u8]>>,
    order: VecDeque<Arc<str>>,
    #[cfg(test)]
    hits: u64,
}

impl SourceCache {
    fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(SOURCE_CACHE_CAP),
            order: VecDeque::with_capacity(SOURCE_CACHE_CAP),
            #[cfg(test)]
            hits: 0,
        }
    }
}

fn source_cache() -> &'static Mutex<SourceCache> {
    static CACHE: OnceLock<Mutex<SourceCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SourceCache::new()))
}

fn cached_bytecode(source: &str) -> Option<Arc<[u8]>> {
    if looks_like_binary(source) {
        return None;
    }
    {
        #[cfg(test)]
        let mut cache = source_cache().lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(not(test))]
        let cache = source_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(bytecode) = cache.entries.get(source).cloned() {
            #[cfg(test)]
            {
                cache.hits += 1;
            }
            return Some(bytecode);
        }
    }
    let compiled: Arc<[u8]> = compile_trusted(source).ok()?.into();
    if source.len() <= SOURCE_CACHE_MAX_BYTES {
        let mut cache = source_cache().lock().unwrap_or_else(|e| e.into_inner());
        if !cache.entries.contains_key(source) {
            while cache.entries.len() >= SOURCE_CACHE_CAP {
                if let Some(oldest) = cache.order.pop_front() {
                    cache.entries.remove(&oldest);
                } else {
                    break;
                }
            }
            let key: Arc<str> = Arc::from(source);
            cache.order.push_back(key.clone());
            cache.entries.insert(key, compiled.clone());
        }
    }
    Some(compiled)
}

/// Keeps line numbers and function names for error messages.
fn compiler() -> Compiler {
    let optimization = if cfg!(debug_assertions) { 1 } else { 2 };
    Compiler::new()
        .set_optimization_level(optimization)
        .set_debug_level(1)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use perigee_test::ManualClock;

    use super::*;

    const HEAP: usize = 8 << 20;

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
            let cached = source_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entries
                .contains_key(payload);
            assert!(!cached, "rejected binary payload must never be cached");
        }
    }

    #[test]
    fn repeated_loads_reuse_cached_bytecode_and_preserve_line_numbers() {
        let source = "-- unique cached_bytecode_line_check_1\nlocal a = nil\nreturn a.missing";
        let first = patient();
        let second = patient();

        let err1 = first
            .sandbox
            .enter(|lua| {
                let env = first.sandbox.environment(&[])?;
                evaluate(lua, "alpha.luau", source, env, None)
            })
            .expect_err("line 3 errors");
        let hits_before = source_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .hits;
        let err2 = second
            .sandbox
            .enter(|lua| {
                let env = second.sandbox.environment(&[])?;
                evaluate(lua, "beta.luau", source, env, None)
            })
            .expect_err("line 3 errors on cached load");
        let hits_after = source_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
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
}
