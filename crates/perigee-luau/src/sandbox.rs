//! One Luau state with a heap ceiling, a time budget and no way for scripts to hide a breach.

use std::cell::Cell;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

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

/// An import or module access refused by pack declaration or host availability.
#[derive(Debug)]
pub struct DeniedError(pub String);

impl fmt::Display for DeniedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DeniedError {}

/// Returns whether `error` (or its wrapped cause) is a [`DeniedError`].
pub fn is_denied(error: &Error) -> bool {
    match error {
        Error::ExternalError(cause) => cause.is::<DeniedError>(),
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => is_denied(cause),
        _ => false,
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
            Self::Script(error) if is_denied(error) => FaultCode::Denied,
            Self::Script(_) => FaultCode::Script,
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
    turn_ms: u64,
}

struct Watch {
    /// Set to 1 by the guard when a script catches a refused allocation.
    denied: Buffer,
    breach: Cell<Option<Breach>>,
    deadline: Cell<Option<u64>>,
    clock: Arc<dyn Clock>,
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

    /// Runs at loops, calls and allocations. After a breach it fails every time, so a script
    /// that catches the error only meets it again.
    fn interrupt(&self) -> mlua::Result<VmState> {
        if self.breach().is_none()
            && (self.deadline.get()).is_some_and(|end| self.clock.monotonic_ms() >= end)
        {
            self.fail(Breach::Time);
        }
        self.check().map(|()| VmState::Continue)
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

fn is_heap(error: &Error) -> bool {
    match error {
        Error::MemoryError(_) => true,
        Error::CallbackError { cause, .. } | Error::WithContext { cause, .. } => is_heap(cause),
        _ => false,
    }
}

impl Sandbox {
    pub fn new(heap_bytes: usize, turn_ms: u64, clock: Arc<dyn Clock>) -> mlua::Result<Self> {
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
        lua.load(GUARD)
            .set_name("=@perigee/guard")
            .set_mode(ChunkMode::Text)
            .call::<()>((denied.clone(), globals.clone()))?;
        lua.sandbox(true)?;
        let watch = Rc::new(Watch {
            denied,
            breach: Cell::new(None),
            deadline: Cell::new(None),
            clock,
        });
        let seen = watch.clone();
        lua.set_interrupt(move |_| seen.interrupt());
        lua.set_memory_limit(heap_bytes)?;
        Ok(Self {
            lua,
            globals,
            watch,
            turn_ms,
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
        let end = self.watch.clock.monotonic_ms().saturating_add(self.turn_ms);
        self.watch.deadline.set(Some(end));
        let result = self.watch.inspect(work(&self.lua));
        self.watch.deadline.set(None);
        match self.watch.breach() {
            Some(breach) => Err(Stop::Breach(breach)),
            None => result.map_err(Stop::Script),
        }
    }
}

/// Compiles and runs one module. Only text is accepted: Luau trusts bytecode without checking it.
pub fn evaluate(
    lua: &Lua,
    name: &str,
    source: &str,
    env: Table,
    argument: Option<&Table>,
) -> mlua::Result<Value> {
    let chunk = lua.load(source).set_mode(ChunkMode::Text);
    let chunk = chunk.set_name(format!("={name}")).set_environment(env);
    chunk.call(argument)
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
            let sandbox = Sandbox::new(HEAP, 1_000, Arc::new(clock)).expect("a sandbox");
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
}
