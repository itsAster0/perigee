//! Throwaway probe. Runs from the `probe` binary and from the Android shell through JNI.
use mlua::{Buffer, Chunk, ChunkMode, Compiler, Error, Function, Lua, MultiValue, Value, VmState};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

pub const GUARD: &str = include_str!("../lua/guard.luau");
const GLUE: &str = include_str!("../lua/glue.luau");
const NUMERIC: &str = include_str!("../lua/numeric.luau");
const UI_HEAP: usize = 12 << 20;
const HEADLESS_HEAP: usize = 8 << 20;
/// Set before running. Control must be back within `REGAIN` of the start.
const BUDGET: Duration = Duration::from_millis(50);
const REGAIN: Duration = Duration::from_millis(100);

pub type Log<'a> = &'a dyn Fn(&str);

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn verdict(log: Log, name: &str, ok: bool, detail: &str) {
    log(&format!("{name} {} {detail}", if ok { "PASS" } else { "FAIL" }));
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    Memory,
    Budget,
}

/// A context as `perigee-luau` could build it, in safe Rust.
pub struct Vm {
    lua: Lua,
    denied: Option<Buffer>,
    fault: Rc<Cell<Option<Fault>>>,
    deadline: Rc<Cell<Option<Instant>>>,
    commands: Rc<RefCell<Vec<String>>>,
}

impl Vm {
    pub fn new(limit: usize, jit: bool, guarded: bool) -> mlua::Result<Vm> {
        let lua = Lua::new();
        set_jit(&lua, jit);
        lua.set_compiler(Compiler::new().set_optimization_level(1).set_debug_level(1));
        let denied = if guarded {
            let b = lua.create_buffer([0u8])?;
            lua.load(GUARD).set_name("=guard").call::<()>(b.clone())?;
            Some(b)
        } else {
            None
        };
        let fault = Rc::new(Cell::new(None));
        let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
        let commands: Rc<RefCell<Vec<String>>> = Rc::default();
        // A host command: refused once the context has a fault.
        let (f, d, c) = (fault.clone(), denied.clone(), commands.clone());
        let command = lua.create_function(move |_, s: String| {
            note_denial(&d, &f);
            if f.get().is_some() {
                return Err(Error::runtime("context retired"));
            }
            c.borrow_mut().push(s);
            Ok(())
        })?;
        lua.globals().set("command", command)?;
        lua.sandbox(true)?;
        let (f, d, until) = (fault.clone(), denied.clone(), deadline.clone());
        lua.set_interrupt(move |_| {
            note_denial(&d, &f);
            if f.get().is_none() && until.get().is_some_and(|t| Instant::now() >= t) {
                f.set(Some(Fault::Budget));
            }
            // Sticky: every later safepoint fails too, so a script can't catch its way out.
            match f.get() {
                Some(_) => Err(Error::runtime("context retired")),
                None => Ok(VmState::Continue),
            }
        });
        lua.set_memory_limit(limit)?;
        Ok(Vm { lua, denied, fault, deadline, commands })
    }

    /// The only way in. Reports a fault even when the script claims success.
    pub fn run(&self, source: &str) -> Result<MultiValue, (Option<Fault>, String)> {
        self.run_for(source, BUDGET)
    }

    pub fn run_for(&self, source: &str, budget: Duration) -> Result<MultiValue, (Option<Fault>, String)> {
        if let Some(f) = self.fault.get() {
            return Err((Some(f), "no further entry".into()));
        }
        self.deadline.set(Some(Instant::now() + budget));
        let out = self.lua.load(source).set_name("=script").eval::<MultiValue>();
        self.deadline.set(None);
        if out.as_ref().is_err_and(is_memory) {
            self.fault.set(Some(Fault::Memory));
        }
        note_denial(&self.denied, &self.fault);
        match (self.fault.get(), out) {
            (Some(f), o) => Err((Some(f), format!("{:?}", o.map(|v| v.len())))),
            (None, Ok(v)) => Ok(v),
            (None, Err(e)) => Err((None, e.to_string())),
        }
    }
}

fn note_denial(denied: &Option<Buffer>, fault: &Cell<Option<Fault>>) {
    if fault.get().is_none() && denied.as_ref().is_some_and(|b| b.read_bytes::<1>(0)[0] != 0) {
        fault.set(Some(Fault::Memory));
    }
}

fn is_memory(e: &Error) -> bool {
    match e {
        Error::MemoryError(_) => true,
        Error::CallbackError { cause, .. } => is_memory(cause),
        _ => false,
    }
}

#[allow(unused_variables)]
fn set_jit(lua: &Lua, on: bool) {
    #[cfg(feature = "codegen")]
    lua.enable_jit(on);
}

fn modes() -> &'static [bool] {
    if cfg!(feature = "codegen") { &[false, true] } else { &[false] }
}

/// Long enough that a denial test can only end in a denial.
const PATIENT: Duration = Duration::from_secs(5);

/// Each script meets a denied allocation and tries to look healthy afterwards.
const DENIALS: &[(&str, &str)] = &[
    ("direct", "return table.create(4000000, 1)"),
    ("pcall", "pcall(function() return table.create(4000000, 1) end) return 42"),
    ("pcall_then_small_alloc", "pcall(table.create, 4000000, 1) local t = {} for i = 1, 50 do t[i] = {i} end return 42"),
    ("pcall_then_command", "pcall(table.create, 4000000, 1) command('write') return 42"),
    ("pcall_command_in_pcall", "pcall(table.create, 4000000, 1) pcall(command, 'write') return 42"),
    ("xpcall_masks_error", "xpcall(function() return table.create(4000000, 1) end, function() return 'fine' end) return 42"),
    ("xpcall_handler_throws", "pcall(xpcall, table.create, function() error('other') end, 4000000, 1) return 42"),
    ("coroutine_resume", "local co = coroutine.create(function() return table.create(4000000, 1) end) coroutine.resume(co) return 42"),
    ("coroutine_wrap", "pcall(coroutine.wrap(function() return table.create(4000000, 1) end)) return 42"),
    ("coroutine_close", "local co = coroutine.create(function() error('x') end) coroutine.resume(co) coroutine.close(co) pcall(table.create, 4000000, 1) return 42"),
    ("yield_inside_pcall", "local co = coroutine.create(function() pcall(function() coroutine.yield() return table.create(4000000, 1) end) end) coroutine.resume(co) coroutine.resume(co) return 42"),
    ("string_rep", "pcall(string.rep, 'x', 30000000) return 42"),
    ("string_concat_growth", "pcall(function() local s = 'x' while true do s ..= s end end) return 42"),
    ("buffer_create", "pcall(buffer.create, 30000000) return 42"),
    ("slow_fill", "pcall(function() local t = {} while true do t[#t + 1] = {1, 2, 3, 4, 5, 6, 7, 8} end end) return 42"),
    ("table_concat", "local t = table.create(60000, string.rep('x', 400)) pcall(table.concat, t) return 42"),
    ("hidden_in_metamethod", "local p = setmetatable({}, {__index = function() return table.create(4000000, 1) end}) pcall(function() return p.x end) return 42"),
    ("nested_pcalls", "pcall(function() pcall(function() pcall(table.create, 4000000, 1) end) end) return 42"),
    ("sort_comparator", "pcall(table.sort, {3, 2, 1}, function() return table.create(4000000, 1) end) return 42"),
    ("gsub_callback", "pcall(string.gsub, 'abc', '.', function() return table.create(4000000, 1) end) return 42"),
];

/// Ways a script might recover the unguarded functions.
const ESCAPES: &[(&str, &str)] = &[
    ("assign_global", "pcall = nil local ok = getfenv(0).pcall return 42"),
    ("reassign_coroutine", "coroutine.resume = function() return true end return 42"),
    ("write_buffer_library", "buffer.writeu8 = function() end return 42"),
    ("loadstring", "return loadstring and loadstring('pcall(table.create, 4000000, 1) return 42')()"),
];

/// What a fresh VM offers scripts, for task 8's allow list.
fn globals(log: Log) {
    let vm = Vm::new(UI_HEAP, false, true).unwrap();
    let names = vm.run("local t = {} for k in getmetatable(getfenv(1)).__index do t[#t + 1] = k end table.sort(t) return table.concat(t, ' ')")
        .map(|v| format!("{v:?}")).unwrap_or_else(|e| e.1);
    log(&format!("ambient_globals INFO {names}"));
}

fn denials(log: Log) {
    for &jit in modes() {
        for (limit, kind) in [(UI_HEAP, "ui"), (HEADLESS_HEAP, "headless")] {
            let mut missed_plain = vec![];
            let mut missed = vec![];
            let mut leaked = vec![];
            for (name, src) in DENIALS {
                // Unguarded, as a control: which of these does Rust miss?
                let vm = Vm::new(limit, jit, false).unwrap();
                if !matches!(vm.run_for(src, PATIENT), Err((Some(_), _))) {
                    missed_plain.push(*name);
                }
                let vm = Vm::new(limit, jit, true).unwrap();
                let r = vm.run_for(src, PATIENT);
                if !matches!(r, Err((Some(Fault::Memory), _))) {
                    missed.push(format!("{name}: {:?}", r.map(|v| v.len())));
                }
                if !vm.commands.borrow().is_empty() {
                    leaked.push(*name);
                }
                if !matches!(vm.run("return 1"), Err((Some(_), _))) {
                    missed.push(format!("{name}: re-entered"));
                }
            }
            log(&format!("denial.control.{kind}.jit={jit} INFO unguarded misses {}/{}: {missed_plain:?}", missed_plain.len(), DENIALS.len()));
            verdict(log, &format!("denial.guarded.{kind}.jit={jit}"), missed.is_empty() && leaked.is_empty(),
                &format!("scripts={} missed={missed:?} commandsAfterDenial={leaked:?}", DENIALS.len()));
        }
        // A healthy script must be unaffected by the guard.
        let vm = Vm::new(UI_HEAP, jit, true).unwrap();
        let src = "local ok, e = pcall(error, 'boom') assert(not ok and e == 'boom') \
            local ok2, a, b = pcall(function(x) return x, nil end, 7) assert(ok2 and a == 7 and b == nil) \
            local co = coroutine.create(function() local k = pcall(coroutine.yield, 1) return k end) \
            assert(select(2, coroutine.resume(co)) == 1) assert(select(2, coroutine.resume(co)) == true) \
            local _, m = xpcall(function() error('y', 0) end, function(e) return e .. '!' end) assert(m == 'y!') \
            command('ok') return 42";
        let r = vm.run(src).map(|v| v.len());
        verdict(log, &format!("guard.transparent.jit={jit}"), r.is_ok() && vm.commands.borrow().len() == 1, &format!("{r:?}"));
        for (name, src) in ESCAPES {
            let vm = Vm::new(UI_HEAP, jit, true).unwrap();
            let first = format!("{:?}", vm.run(src).map(|v| v.len()));
            // Globals belong to one chunk's sandbox, so a later chunk must still be guarded.
            let r = vm.run("pcall(table.create, 4000000, 1) return 42");
            verdict(log, &format!("guard.escape.{name}.jit={jit}"), matches!(r, Err((Some(Fault::Memory), _))), &first);
        }
        // `pcall` that the script keeps from its own environment is still the guarded one.
        let vm = Vm::new(UI_HEAP, jit, true).unwrap();
        let r = vm.run("local p = getfenv(0).pcall local q = getmetatable(getfenv(0)) p(table.create, 4000000, 1) return q");
        verdict(log, &format!("guard.escape.getfenv.jit={jit}"), matches!(r, Err((Some(Fault::Memory), _))), "");
    }
}

/// Runaway scripts. `(name, source)`; every one must return control by `REGAIN`.
pub const RUNAWAYS: &[(&str, &str)] = &[
    ("loop", "while true do end"),
    ("loop_in_pcall", "while true do pcall(function() while true do end end) end"),
    ("loop_in_coroutine", "while true do local co = coroutine.create(function() while true do end end) coroutine.resume(co) end"),
    ("numeric_for", "local s = 0 for i = 1, 1e12 do s += i end return s"),
    ("recursion", "local function f() return pcall(f) end while true do f() end"),
    ("garbage", "while true do local t = {} for i = 1, 100 do t[i] = {i} end end"),
    ("heap_pressure", "local keep = {} while true do pcall(function() keep[#keep + 1] = table.create(1000, 0) end) end"),
    ("sort", "local t = {} for i = 1, 100000 do t[i] = i end while true do table.sort(t, function(a, b) return a > b end) end"),
    ("string_rep", "while true do local s = string.rep('x', 4000000) end"),
    ("pattern_backtracking", "return string.find(string.rep('a', 30000), string.rep('a*', 30) .. 'b')"),
    ("gsub_large", "local s = string.rep('ab', 2000000) while true do s:gsub('a', 'c') end"),
    ("concat", "local t = table.create(100000, 'xxxxxxxxxx') while true do table.concat(t) end"),
];

pub fn runaway(name: &str, jit: bool, log: Log) {
    let (_, src) = RUNAWAYS.iter().find(|r| r.0 == name).expect("unknown case");
    let vm = Vm::new(UI_HEAP, jit, true).unwrap();
    let start = Instant::now();
    let r = vm.run(src);
    let took = start.elapsed();
    let faulted = matches!(r, Err((Some(_), _)));
    let refused = matches!(vm.run("command('late') return 1"), Err((Some(_), _))) && vm.commands.borrow().is_empty();
    verdict(log, &format!("budget.{name}.jit={jit}"), faulted && refused && took <= REGAIN,
        &format!("regained={:.1}ms faulted={faulted} laterEntryRefused={refused}", ms(took)));
}

fn bench(log: Log) {
    for &jit in modes() {
        for (name, src, want) in [("numeric", NUMERIC, None), ("glue", GLUE, Some(1_000.0 * 2001.0 + 17_893.0))] {
            let mut line = format!("bench.{name}.jit={jit} INFO");
            let mut results = vec![];
            for level in 0..3u8 {
                let lua = Lua::new();
                set_jit(&lua, jit);
                lua.sandbox(true).unwrap();
                let c = Compiler::new().set_optimization_level(level).set_debug_level(1);
                let compile = median((0..20).map(|_| { let t = Instant::now(); c.compile(src).unwrap(); ms(t.elapsed()) }).collect());
                let bytes = c.compile(src).unwrap().len();
                let t = Instant::now();
                let f: Function = lua.load(src).set_compiler(c).into_function().unwrap();
                results.push(f.call::<f64>(()).unwrap());
                let first = ms(t.elapsed());
                let run = median((0..40).map(|_| { let t = Instant::now(); f.call::<f64>(()).unwrap(); ms(t.elapsed()) }).collect());
                line += &format!(" O{level}: compile={compile:.3} bytes={bytes} first={first:.2} median={run:.3}ms |");
            }
            log(&line);
            verdict(log, &format!("bench.{name}.equal_results.jit={jit}"),
                results.windows(2).all(|w| w[0] == w[1]) && want.is_none_or(|_| results[0] > 0.0), &format!("{results:?}"));
        }
    }
    for level in 0..3u8 {
        let lua = Lua::new();
        let c = Compiler::new().set_optimization_level(level).set_debug_level(1);
        let e = lua.load("local function bad(x)\n\treturn x.missing.field\nend\nlocal y = 1\nreturn bad({})").set_name("=cards.luau").set_compiler(c).exec().unwrap_err().to_string();
        verdict(log, &format!("fault_location.O{level}"), e.contains("cards.luau:2"), e.lines().next().unwrap_or(""));
    }
}

fn startup(log: Log) {
    for &jit in modes() {
        let first = { let t = Instant::now(); let _v = Vm::new(UI_HEAP, jit, true).unwrap(); ms(t.elapsed()) };
        let mut used = 0;
        let many = median((0..50).map(|_| { let t = Instant::now(); let v = Vm::new(UI_HEAP, jit, true).unwrap(); let d = ms(t.elapsed()); used = v.lua.used_memory(); d }).collect());
        let plain = median((0..50).map(|_| { let t = Instant::now(); let v = Vm::new(UI_HEAP, jit, false).unwrap(); let d = ms(t.elapsed()); drop(v); d }).collect());
        log(&format!("vm_create.jit={jit} INFO first={first:.2}ms median={many:.2}ms withoutGuard={plain:.2}ms used={used} bytes"));
    }
}

fn memory(log: Log) {
    let vm = Vm::new(UI_HEAP, false, true).unwrap();
    let fresh = vm.lua.used_memory();
    vm.lua.set_app_data(vec![0x55u8; 16 << 20]);
    verdict(log, "host_buffer_outside_vm_usage", vm.lua.used_memory() < fresh + 4096, &format!("before={fresh} after={}", vm.lua.used_memory()));
    let build: Function = vm.lua.load(
        "return function(round) local t = {} for i = 1, 200 do t[i] = {id = i, title = `Card {i} {round}`, body = string.rep(`word{i} `, 20), \
         style = {gap = 8, padding = 12}, on_press = function() return i end} end return t end").eval().unwrap();
    let keep: Value = build.call(0).unwrap();
    let live = vm.lua.used_memory();
    let mut peak = live;
    for round in 1..200 {
        build.call::<Value>(round).unwrap();
        peak = peak.max(vm.lua.used_memory());
    }
    vm.lua.gc_collect().unwrap();
    vm.lua.gc_collect().unwrap();
    let after = vm.lua.used_memory();
    drop(keep);
    vm.lua.gc_collect().unwrap();
    vm.lua.gc_collect().unwrap();
    log(&format!("records_200 INFO fresh={fresh} withRecords={live} churnPeak={peak} afterFullGc={after} released={}", vm.lua.used_memory()));
}

/// About the size of a real pack: many small modules.
fn pack_source() -> String {
    (0..60).map(|i| GLUE.replace("local function label", &format!("local function label{i}_unused() end\nlocal function label")).replace("return sum", "")
        .replace("local sum = 0", &format!("do end local sum{i} = 0")).replace("sum +=", &format!("sum{i} +=")).replace("2000", "2"))
        .map(|s| format!("do\n{s}\nend\n")).collect()
}

#[derive(Clone)]
struct Cached { key: [u8; 32], seal: [u8; 32], code: Vec<u8> }

fn cache_key(source: &str, flags: &str) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    for part in ["luau-709", "mlua-0.11.6", flags, source] {
        h.update(&(part.len() as u64).to_le_bytes());
        h.update(part.as_bytes());
    }
    h.finalize().into()
}

/// Falls back to source unless the entry was written for these exact inputs and is intact.
fn load_cached<'a>(lua: &Lua, source: &'a str, flags: &str, entry: Option<&Cached>) -> (Chunk<'a>, bool) {
    match entry.filter(|e| e.key == cache_key(source, flags) && e.seal == *blake3::hash(&e.code).as_bytes()) {
        Some(e) => (lua.load(e.code.clone()).set_mode(ChunkMode::Binary), true),
        None => (lua.load(source.to_owned()).set_mode(ChunkMode::Text), false),
    }
}

fn caching(log: Log) {
    let src = pack_source();
    let c = Compiler::new().set_optimization_level(1).set_debug_level(1);
    let compile = median((0..15).map(|_| { let t = Instant::now(); c.compile(&src).unwrap(); ms(t.elapsed()) }).collect());
    let code = c.compile(&src).unwrap();
    let entry = Cached { key: cache_key(&src, "O1 g1"), seal: *blake3::hash(&code).as_bytes(), code };
    let time = |e: Option<&Cached>| median((0..15).map(|_| { let lua = Lua::new(); let t = Instant::now(); load_cached(&lua, &src, "O1 g1", e).0.into_function().unwrap(); ms(t.elapsed()) }).collect());
    log(&format!("compile_pack INFO source={} bytes bytecode={} bytes compile={compile:.2}ms loadFromSource={:.2}ms loadFromCache={:.2}ms",
        src.len(), entry.code.len(), time(None), time(Some(&entry))));
    let lua = Lua::new();
    let mut corrupt = entry.clone();
    let mid = corrupt.code.len() / 2;
    corrupt.code[mid] ^= 0x40;
    let changed = src.replace("Card ", "Cards ");
    let cases = [
        ("hit", load_cached(&lua, &src, "O1 g1", Some(&entry)).1, true),
        ("changed_source", load_cached(&lua, &changed, "O1 g1", Some(&entry)).1, false),
        ("changed_flags", load_cached(&lua, &src, "O2 g1", Some(&entry)).1, false),
        ("corrupt", load_cached(&lua, &src, "O1 g1", Some(&corrupt)).1, false),
        ("missing", load_cached(&lua, &src, "O1 g1", None).1, false),
    ];
    let ran = load_cached(&lua, &src, "O1 g1", Some(&corrupt)).0.exec().is_ok();
    verdict(log, "cache_fallback", ran && cases.iter().all(|c| c.1 == c.2), &format!("{cases:?}"));
    // A pack must never be able to hand us bytecode as if it were source.
    let r = lua.load(entry.code.clone()).set_mode(ChunkMode::Text).exec();
    verdict(log, "bytecode_as_text_rejected", r.is_err(), &r.err().map(|e| e.to_string().chars().take(80).collect::<String>()).unwrap_or_default());
}

pub fn suite(log: Log) {
    #[cfg(feature = "codegen")]
    log(&format!("codegen_supported INFO {}", unsafe { mlua::ffi::luau_codegen_supported() }));
    startup(log);
    memory(log);
    globals(log);
    denials(log);
    bench(log);
    caching(log);
    // The cases that always returned when run alone. `pattern_backtracking` needs a process of its own.
    for &jit in modes() {
        for (name, _) in RUNAWAYS.iter().filter(|r| r.0 != "pattern_backtracking") {
            runaway(name, jit, log);
        }
    }
    log("finished PASS");
}

#[cfg(target_os = "android")]
mod android {
    use std::ffi::{CString, c_char, c_int, c_void};
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    #[unsafe(no_mangle)]
    extern "system" fn Java_dev_perigee_spike_luau_Native_run(_env: *mut c_void, _class: *mut c_void) {
        super::suite(&|s| {
            let s = CString::new(s).unwrap();
            unsafe { __android_log_write(4, c"PERIGEE_SPIKE".as_ptr(), s.as_ptr()) };
        });
    }
}
