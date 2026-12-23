//! The Luau implementation of the VM ports. The only crate that uses `mlua`.

#![forbid(unsafe_code)]

mod code;
mod convert;
mod loader;
mod methods;
mod sampler;
mod sandbox;
mod ui;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use mlua::{Function, IntoLuaMulti, Lua, Table, Value as LuaValue};
use perigee_sdk::limits::Reservation;
use perigee_sdk::{Interests, Samples, Scripts};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::{Value, ValueLimits, Version};
use perigee_vm::{Background, Host, ScriptInput, ScriptVm, VmConfig, VmFactory, VmFault};

pub use convert::SealedHandle;
pub use loader::{RUNTIME, RuntimeModule, cross_pack_path, pack_import};
pub use sandbox::{BYTECODE_COMPILER_FINGERPRINT, has_native_annotation, should_enable_native};

/// Compiles verified Luau source text into local `.luauc` bytecode using Perigee's canonical
/// compiler settings (O1, debug level 1). Refuses binary chunks.
pub fn compile_source(source: &str) -> Result<Vec<u8>, String> {
    sandbox::compile_trusted(source).map_err(|err| err.to_string())
}

/// Precompiles all verified source modules in `program` into `program.compiled_bytecode` on the
/// caller's thread (suitable for background standby preparation before hot-swapping an `Eager`
/// pack). Returns the number of modules precompiled.
pub fn prepare_program_bytecode(program: &mut Program) -> usize {
    let mut compiled = 0_usize;
    for (path, source) in &program.sources {
        if !program.compiled_bytecode.contains_key(path)
            && let Ok(bytes) = sandbox::compile_trusted(source)
        {
            program.compiled_bytecode.insert(path.clone(), bytes.into());
            compiled += 1;
        }
    }
    for (pack_id, files) in &program.extra_packs {
        for (path, source) in files {
            let key = perigee_types::pack::dependency_bytecode_key(pack_id, path);
            if !program.compiled_bytecode.contains_key(&key)
                && let Ok(bytes) = sandbox::compile_trusted(source)
            {
                program.compiled_bytecode.insert(key, bytes.into());
                compiled += 1;
            }
        }
    }
    compiled
}

use code::CodeStore;
use loader::Loader;
use methods::Methods;
use sandbox::{Sandbox, Stop};

/// What packs can rely on from `@perigee/std`.
pub const STD_VERSION: Version = Version::new(0, 1);

/// Makes contexts that interpret Luau.
#[derive(Clone, Debug, Default)]
pub struct LuauFactory {
    code: Arc<CodeStore>,
    #[cfg(feature = "codegen")]
    native: bool,
}

impl LuauFactory {
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps compiled scripts here between launches, so that only the first one after an update
    /// compiles. The folder must be private to the app, because Luau runs what it finds without
    /// checking it. A host passes `PerigeeHostConfig::cache_dir`. Without a folder nothing is kept.
    pub fn cache_dir(mut self, dir: Option<impl Into<PathBuf>>) -> Self {
        let store = dir.map(|dir| CodeStore::in_dir(dir.into()));
        self.code = Arc::new(store.unwrap_or_default());
        self
    }

    /// Compiles scripts to machine code. It helps long calculations and slows every load.
    #[cfg(feature = "codegen")]
    pub fn native_code(mut self) -> Self {
        self.native = true;
        self
    }

    /// Creates a concrete [`LuauVm`] for callers that also use debug-only inspection hooks.
    pub fn create_luau(&self, config: VmConfig) -> Result<LuauVm, VmFault> {
        let refuse = |stop: Stop| VmFault::new(stop.code(), Phase::Setup, &stop.message());
        let first_turn_ms = config.first_turn_ms.unwrap_or(config.turn_ms);
        let first_turn_elapsed_ms = config
            .first_turn_elapsed_ms
            .unwrap_or(config.turn_elapsed_ms)
            .max(first_turn_ms);
        let sandbox = Sandbox::new(
            config.heap.amount(),
            config.turn_ms,
            config.turn_elapsed_ms,
            config.clock,
        )
        .map_err(|error| refuse(Stop::Script(error)))?;
        #[cfg(feature = "codegen")]
        if self.native {
            sandbox.enable_codegen();
        }
        let sandbox = Rc::new(sandbox);
        let debug = config.debug;
        #[cfg(feature = "codegen")]
        let factory_native = self.native;
        #[cfg(not(feature = "codegen"))]
        let factory_native = false;
        let declared = Rc::new(RefCell::new(BTreeSet::new()));
        let (loader, init, functions) = sandbox
            .enter_with_budget(first_turn_ms, first_turn_elapsed_ms, |lua| {
                let functions = ui::table(lua, &sandbox, config.components, debug)?;
                let loader = Loader::new(
                    sandbox.clone(),
                    config.scripts,
                    functions.table(),
                    debug,
                    factory_native,
                    declared.clone(),
                    self.code.clone(),
                )?;
                let init = loader.init(lua)?;
                Ok((loader, init, functions))
            })
            .map_err(refuse)?;
        let methods = sandbox.install_methods(config.methods, loader.clone());
        Ok(LuauVm {
            init,
            functions,
            declared,
            debug,
            spans: false,
            first_turn_ms,
            first_turn_elapsed_ms,
            loader,
            _methods: methods,
            sandbox,
            state: State::New,
            _heap: config.heap,
        })
    }
}

impl VmFactory for LuauFactory {
    fn std_version(&self) -> Version {
        STD_VERSION
    }

    fn create(&self, config: VmConfig) -> Result<Box<dyn ScriptVm>, VmFault> {
        Ok(Box::new(self.create_luau(config)?))
    }

    fn prepare(&self, scripts: &Arc<Scripts>) -> Option<Background> {
        Some(self.code.prepare_runtime(scripts.clone()))
    }

    fn prepare_program(&self, program: &Program) -> Option<Background> {
        self.code.prepare_bundle(program)
    }

    fn trim(&self) {
        self.code.trim();
    }
}

enum State {
    New,
    Mounted,
    /// Nothing runs again, whatever the caller does.
    Retired(VmFault),
}

pub struct LuauVm {
    init: Table,
    functions: ui::HostTable,
    declared: Rc<RefCell<BTreeSet<String>>>,
    debug: bool,
    /// Somebody measures spans.
    spans: bool,
    first_turn_ms: u64,
    first_turn_elapsed_ms: u64,
    loader: Rc<Loader>,
    /// Handles only point at it. It goes before the VM that its functions belong to.
    _methods: Rc<Methods>,
    sandbox: Rc<Sandbox>,
    state: State,
    /// The last field, because fields drop in order and the heap has to go first.
    _heap: Reservation,
}

/// Bounds on a debug inspector snapshot read across the VM boundary.
const DEBUG_INSPECT_LIMITS: ValueLimits = ValueLimits {
    max_depth: 16,
    max_entries: 65_536,
    max_bytes: 4 << 20,
};

impl LuauVm {
    /// Captures the debug-only inspector snapshot (signal dependencies, winning style layers,
    /// theme roles, and active theme scopes). Always returns `Ok(None)` in release mode with
    /// zero VM work.
    pub fn debug_inspect(&self) -> Result<Option<Value>, VmFault> {
        if !self.debug || matches!(self.state, State::Retired(_)) {
            return Ok(None);
        }
        self.sandbox
            .enter(|_lua| {
                let hook: Function = self.init.raw_get("debug_inspect")?;
                let value: LuaValue = hook.call(())?;
                if value.is_nil() {
                    return Ok(None);
                }
                convert::read_with(&value, DEBUG_INSPECT_LIMITS)
                    .map(Some)
                    .map_err(mlua::Error::runtime)
            })
            .map_err(|stop| VmFault::new(stop.code(), Phase::Effect, &stop.message()))
    }
}

/// What ended the mount, if anything did: code, phase, message and whether that is safe to show.
type Ending = (Option<String>, Option<String>, Option<String>, Option<bool>);

impl LuauVm {
    /// Calls one of the runtime's entries, which handle a whole turn.
    fn run<A: IntoLuaMulti>(
        &mut self,
        phase: Phase,
        entry: &str,
        host: &mut dyn Host,
        arguments: impl FnOnce(&Self, &Lua) -> mlua::Result<A>,
    ) -> Result<(), VmFault> {
        self.run_with_budget(phase, entry, None, host, arguments)
    }

    fn run_with_budget<A: IntoLuaMulti>(
        &mut self,
        phase: Phase,
        entry: &str,
        budget: Option<(u64, u64)>,
        host: &mut dyn Host,
        arguments: impl FnOnce(&Self, &Lua) -> mlua::Result<A>,
    ) -> Result<(), VmFault> {
        if let State::Retired(fault) = &self.state {
            return Err(fault.clone());
        }
        let mut ended = None;
        let started = (self.spans).then(|| (host.clock_us(), host.cpu_us()));
        let work = |lua: &Lua| {
            let gate = self.sandbox.gate();
            ui::with_host(
                lua,
                &self.functions,
                &gate,
                self.debug,
                &self.declared,
                host,
                || {
                    let entry: Function = self.init.raw_get(entry)?;
                    let ending: Ending = entry.call(arguments(self, lua)?)?;
                    if let (Some(code), Some(phase), Some(message), safe) = ending {
                        let keep = self.debug || safe == Some(true);
                        let (fault, diagnostic) = ui::fault(&code, &phase, &message, keep)?;
                        ended = Some(VmFault { fault, diagnostic });
                    }
                    Ok(())
                },
            )
        };
        let result = match budget {
            Some((turn_ms, turn_elapsed_ms)) => {
                self.sandbox
                    .enter_with_budget(turn_ms, turn_elapsed_ms, work)
            }
            None => self.sandbox.enter(work),
        };
        let failed = (result.as_ref().err()).zip(started).map(|(stop, started)| {
            let mut name = turn_name(entry).to_owned();
            if let Some(function) = self.sandbox.stopped_in() {
                name = format!("{name} {function}");
            }
            (stop.code(), ui::TurnSpan { name, started })
        });
        self.functions.end_spans(failed, host);
        // A breach wins over whatever the script reported.
        let fault = match result {
            Ok(()) => ended,
            Err(stop) => {
                let message = match &stop {
                    // An error with a code is our own refusal of an import. It names the module and
                    // its grants only.
                    Stop::Script(error) if !self.debug && sandbox::fault_code(error).is_none() => {
                        ui::redact(&stop.message())
                    }
                    _ => stop.message(),
                };
                Some(VmFault::new(stop.code(), phase, &message))
            }
        };
        match fault {
            None => Ok(()),
            Some(fault) => {
                self.state = State::Retired(fault.clone());
                Err(fault)
            }
        }
    }
}

/// What a measurement calls the turn of an entry.
fn turn_name(entry: &str) -> &str {
    match entry {
        "input" => "data",
        "on_task_resolved" => "task",
        "on_stream_update" => "subscription",
        other => other,
    }
}

impl ScriptVm for LuauVm {
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        if let State::Mounted = self.state {
            let message = "a context mounts one program";
            return Err(VmFault::new(FaultCode::Internal, Phase::Setup, message));
        }
        let budget = Some((self.first_turn_ms, self.first_turn_elapsed_ms));
        self.run_with_budget(Phase::Setup, "mount", budget, host, |vm, lua| {
            vm.loader.entry(lua, program)
        })?;
        self.state = State::Mounted;
        Ok(())
    }

    fn dispatch_wire(
        &mut self,
        input: &perigee_types::wire::WireInput,
        host: &mut dyn Host,
    ) -> Result<(), VmFault> {
        self.run(Phase::Effect, "input", host, |_, lua| {
            convert::write_wire(lua, input)
        })
    }
    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Event {
                node,
                event,
                payload,
            } => self.run(Phase::Event, "event", host, |_, lua| {
                Ok((node.0, event.0, convert::write(lua, payload)?))
            }),
            ScriptInput::Data(value) => self.run(Phase::Effect, "input", host, |_, lua| {
                convert::write(lua, value)
            }),
            ScriptInput::Env(env) => {
                let system_density = host.system_density().unwrap_or(env.density);
                let display_scale = host.display_scale();
                let platform = host.platform();
                self.run(Phase::Effect, "env", host, |_, lua| {
                    convert::write(
                        lua,
                        &convert::environment(env, system_density, display_scale, platform),
                    )
                })
            }
            ScriptInput::Again => self.run(Phase::Setup, "again", host, |_, _| Ok(())),
            ScriptInput::TaskResolved {
                task,
                owner,
                result,
            } => self.run(
                Phase::Task,
                "on_task_resolved",
                host,
                |_, lua| match result {
                    Ok(value) => Ok((task.0, owner.0, true, convert::write(lua, value)?)),
                    Err(fault) => Ok((task.0, owner.0, false, ui::fault_table(lua, *fault)?)),
                },
            ),
            ScriptInput::StreamUpdate {
                stream,
                owner,
                event,
            } => self.run(Phase::Subscription, "on_stream_update", host, |_, lua| {
                Ok((stream.0, owner.0, ui::stream_event_table(lua, event)?))
            }),
        }
    }

    fn dispose(&mut self, host: &mut dyn Host) {
        if matches!(self.state, State::Mounted) {
            // The tree goes either way, so there is nobody to tell.
            let _ = self.run(Phase::Effect, "dispose", host, |_, _| Ok(()));
        }
    }

    fn export_state(&mut self, host: &mut dyn Host) -> Option<Value> {
        if !matches!(self.state, State::Mounted) {
            return None;
        }
        let mut exported = None;
        let ok = self
            .sandbox
            .enter(|lua| {
                let gate = self.sandbox.gate();
                ui::with_host(
                    lua,
                    &self.functions,
                    &gate,
                    self.debug,
                    &self.declared,
                    host,
                    || {
                        let hook: Function = self.init.raw_get("export_state")?;
                        let value: LuaValue = hook.call(())?;
                        if !value.is_nil() {
                            exported = Some(
                                convert::read_with(&value, ValueLimits::SCRIPT)
                                    .map_err(mlua::Error::runtime)?,
                            );
                        }
                        Ok(())
                    },
                )
            })
            .is_ok();
        if ok { exported } else { None }
    }

    fn restore(&mut self, state: &Value, host: &mut dyn Host) -> Result<(), VmFault> {
        self.run(Phase::Setup, "restore", host, |_, lua| {
            convert::write(lua, state)
        })
    }

    fn heap_bytes(&self) -> usize {
        self.sandbox.heap_bytes()
    }

    fn limit_turns(&mut self, turn_ms: u64, turn_elapsed_ms: u64) {
        self.sandbox.limit_turns(turn_ms, turn_elapsed_ms);
    }

    fn measure(&mut self, interests: Interests) {
        self.spans = interests.spans;
        self.sandbox.sample(interests.samples);
        // If this fails the context is out of memory, and the mount says so.
        let _ = self.sandbox.enter(|_| {
            let entry: Function = self.init.raw_get("measure")?;
            entry.call::<()>(interests.spans)
        });
    }

    fn take_samples(&mut self) -> Option<Samples> {
        self.sandbox.take_samples()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use perigee_sdk::limits::Pool;
    use perigee_test::{ManualClock, RecordingHost};
    use perigee_types::pack::Program;
    use perigee_types::schema::ComponentTable;
    use perigee_types::{EventId, NodeId, OpId, OwnerId, StreamId, StreamMode, Value};
    use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, ScriptVm};

    use super::*;

    fn test_vm(debug: bool) -> LuauVm {
        let components = Arc::new(
            ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
        );
        let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
        let scripts = Arc::new(BTreeMap::from([(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]));
        LuauFactory::new()
            .create_luau(VmConfig {
                heap,
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: None,
                first_turn_elapsed_ms: None,
                clock: Arc::new(ManualClock::new()),
                components,
                scripts,
                methods: Arc::default(),
                debug,
            })
            .expect("vm")
    }

    fn program(source: &str, modules: Vec<String>) -> Program {
        Program {
            pack: "test".into(),
            entry: "main.luau".into(),
            sources: BTreeMap::from([("main.luau".to_owned(), source.into())]),
            modules,
            ..Program::default()
        }
    }

    #[test]
    fn minimal_release_screen_skips_heavy_optional_stdlib_modules() {
        let mut vm = test_vm(false);
        let mut host = RecordingHost::default();
        let source = r#"
            local ui = require("@perigee/std")
            return function()
                local count, _ = ui.signal(1)
                local style = ui.merge({ padding = ui.md }, { gap = ui.sm })
                assert(ui.debug_inspect() == nil)
                return ui.View({
                    style = style,
                    ui.Text({ text = function() return tostring(count()) end }),
                })
            end
        "#;
        vm.mount(&program(source, vec![]), &mut host)
            .expect("minimal screen mounts");
        assert_eq!(vm.debug_inspect().expect("release inspect"), None);

        let loaded = vm.loader.loaded_runtime_modules();
        for skipped in [
            "@perigee/list",
            "@perigee/nav",
            "@perigee/streams",
            "@perigee/tasks",
            "@perigee/inspect",
        ] {
            assert!(
                !loaded.iter().any(|name| name == skipped),
                "{skipped} should not be loaded on minimal release mount; loaded = {loaded:?}"
            );
        }
    }

    struct StreamHost {
        inner: RecordingHost,
    }

    impl Host for StreamHost {
        fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
            self.inner.open_owner(parent)
        }
        fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
            self.inner.release_owner(owner)
        }
        fn create(
            &mut self,
            owner: OwnerId,
            kind: perigee_types::ComponentId,
        ) -> Result<NodeId, HostError> {
            self.inner.create(owner, kind)
        }
        fn set(
            &mut self,
            id: NodeId,
            prop: perigee_types::PropId,
            value: &Value,
        ) -> Result<(), HostError> {
            self.inner.set(id, prop, value)
        }
        fn reset(&mut self, id: NodeId, prop: perigee_types::PropId) -> Result<(), HostError> {
            self.inner.reset(id, prop)
        }
        fn bind(&mut self, id: NodeId, events: perigee_types::EventSet) -> Result<(), HostError> {
            self.inner.bind(id, events)
        }
        fn place(
            &mut self,
            parent: NodeId,
            id: NodeId,
            before: Option<NodeId>,
        ) -> Result<(), HostError> {
            self.inner.place(parent, id, before)
        }
        fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
            self.inner.remove(id)
        }
        fn report(
            &mut self,
            fault: perigee_types::Fault,
            diagnostic: perigee_types::error::Diagnostic,
        ) {
            self.inner.report(fault, diagnostic)
        }
        fn warn(&mut self, message: &str) {
            self.inner.warn(message)
        }
        fn request_turn(&mut self) {
            self.inner.request_turn()
        }
        fn has_module(&self, name: &str) -> bool {
            name == "@test/feed"
        }
        fn call_module(
            &mut self,
            _owner: OwnerId,
            module: &str,
            _op: OpId,
            _args: Value,
            _timeout_ms: Option<u64>,
        ) -> Result<ModuleCallOutcome, HostError> {
            assert_eq!(module, "@test/feed");
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(7),
                mode: StreamMode::State,
                initial: Some((1, Value::Str("hello".into()))),
            })
        }
    }

    #[test]
    fn lazy_stdlib_modules_load_on_demand_and_work() {
        let mut vm = test_vm(false);
        let mut host = StreamHost {
            inner: RecordingHost::default(),
        };
        let source = r#"
            local ui = require("@perigee/std")
            return function()
                return ui.Button({
                    label = "Run",
                    on_press = function()
                        local stack = ui.nav.create_stack({
                            routes = { home = true, detail = true },
                            initial = "home",
                        })
                        stack.push("detail")
                        assert(stack.top().route == "detail")

                        assert(ui.utf16.len("hi") == 2)
                        local list = ui.virtual_list.create({
                            key = function(item: { id: string }) return item.id end,
                        })
                        list.set_items({ { id = "a" }, { id = "b" } })
                        assert(list.item_count() == 2)

                        assert(ui.has_module("@test/feed") == true)
                        assert(ui.has_module("@test/missing") == false)
                    end,
                })
            end
        "#;
        vm.mount(&program(source, vec!["@test/feed".into()]), &mut host)
            .expect("mount");

        let before = vm.loader.loaded_runtime_modules();
        assert!(!before.iter().any(|m| m == "@perigee/nav"));
        assert!(!before.iter().any(|m| m == "@perigee/list"));
        assert!(!before.iter().any(|m| m == "@perigee/tasks"));
        assert!(!before.iter().any(|m| m == "@perigee/streams"));
        assert!(!before.iter().any(|m| m == "@perigee/inspect"));

        let button_id = host
            .inner
            .changes
            .iter()
            .find_map(|c| match c {
                perigee_test::Change::Create(id, _, _) => Some(*id),
                _ => None,
            })
            .expect("button node");
        vm.dispatch(
            &ScriptInput::Event {
                node: button_id,
                event: EventId(1),
                payload: Value::Null,
            },
            &mut host,
        )
        .expect("on_press exercises lazy nav/list/tasks");

        let after_press = vm.loader.loaded_runtime_modules();
        assert!(after_press.iter().any(|m| m == "@perigee/nav"));
        assert!(after_press.iter().any(|m| m == "@perigee/list"));
        assert!(after_press.iter().any(|m| m == "@perigee/tasks"));
        assert!(!after_press.iter().any(|m| m == "@perigee/streams"));
        assert!(!after_press.iter().any(|m| m == "@perigee/inspect"));

        // Verify subscribe_state loads @perigee/streams lazily and receives updates cleanly.
        let mut stream_vm = test_vm(false);
        let mut stream_host = StreamHost {
            inner: RecordingHost::default(),
        };
        let stream_source = r#"
            local ui = require("@perigee/std")
            return function()
                local s = ui.subscribe_state("@test/feed", 1, {})
                assert(s.value() == "hello")
                return ui.Text({ text = function() return s.value() or "" end })
            end
        "#;
        stream_vm
            .mount(
                &program(stream_source, vec!["@test/feed".into()]),
                &mut stream_host,
            )
            .expect("stream mount");
        let stream_loaded = stream_vm.loader.loaded_runtime_modules();
        assert!(stream_loaded.iter().any(|m| m == "@perigee/streams"));
        assert!(!stream_loaded.iter().any(|m| m == "@perigee/nav"));
        assert!(!stream_loaded.iter().any(|m| m == "@perigee/list"));
        assert!(!stream_loaded.iter().any(|m| m == "@perigee/tasks"));
        assert!(!stream_loaded.iter().any(|m| m == "@perigee/inspect"));
    }

    #[test]
    fn debug_for_churn_reclaims_signal_info_and_keeps_heap_bounded() {
        let mut vm = test_vm(true);
        let mut host = RecordingHost::default();
        let source = r#"
            local ui = require("@perigee/std")
            return function()
                local n, set_n = ui.signal(0)
                return ui.View({
                    ui.Button({
                        label = "Next",
                        on_press = function()
                            set_n(n() + 1)
                        end,
                    }),
                    ui.For({
                        each = function() return { n() } end,
                        key = function(k) return k end,
                        render = function()
                            local local_sig, _ = ui.signal("ephemeral")
                            local derived = ui.computed(function() return local_sig() end)
                            local kids = {}
                            for i = 1, 40 do
                                kids[i] = ui.Text({ text = function() return derived() .. tostring(i) end })
                            end
                            return ui.View(kids)
                        end,
                    }),
                })
            end
        "#;
        vm.mount(&program(source, vec![]), &mut host)
            .expect("debug mount");
        let signal_count_of = |vm: &LuauVm| -> usize {
            let snap = vm
                .debug_inspect()
                .expect("debug inspect")
                .expect("debug snapshot present");
            match &snap {
                Value::Record(map) => match map.get("signal_count") {
                    Some(Value::Number(n)) => *n as usize,
                    other => panic!("unexpected signal_count: {other:?}"),
                },
                other => panic!("unexpected snapshot: {other:?}"),
            }
        };
        let initial_signals = signal_count_of(&vm);
        let button_id = host
            .changes
            .iter()
            .find_map(|c| match c {
                perigee_test::Change::Bind(id, events) if events.0 != 0 => Some(*id),
                _ => None,
            })
            .expect("button id");

        for _ in 0..80 {
            host.changes.clear();
            vm.dispatch(
                &ScriptInput::Event {
                    node: button_id,
                    event: EventId(1),
                    payload: Value::Null,
                },
                &mut host,
            )
            .expect("churn event succeeds without hitting heap limit");
        }
        // Force a full GC via sandbox to verify weak signal_info drops all retired row signals.
        vm.sandbox.gc_collect_for_test();
        let after_signals = signal_count_of(&vm);
        assert_eq!(
            after_signals, initial_signals,
            "expected zero leaked signal_info entries after 80 debug For churn rounds"
        );
        assert!(
            vm.heap_bytes() < 4 << 20,
            "expected bounded heap after 80 debug For churn rounds, got {} bytes",
            vm.heap_bytes()
        );
    }

    #[test]
    fn proactive_gc_prevents_garbage_from_tripping_heap_cap_while_live_oom_still_faults() {
        let components = Arc::new(
            ComponentTable::new(perigee_builtins::components::components()).expect("unique names"),
        );
        let scripts = Arc::new(BTreeMap::from([(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]));
        let heap = Pool::new(2 << 20).reserve(2 << 20).expect("room");
        let mut vm = LuauFactory::new()
            .create_luau(VmConfig {
                heap,
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: None,
                first_turn_elapsed_ms: None,
                clock: Arc::new(ManualClock::new()),
                components: components.clone(),
                scripts: scripts.clone(),
                methods: Arc::default(),
                debug: false,
            })
            .expect("vm");
        let mut host = RecordingHost::default();
        // Allocate ~6 MiB of distinct short-lived garbage inside a 2 MiB heap limit.
        let garbage_source = r#"
            local ui = require("@perigee/std")
            return function()
                local last = ""
                for i = 1, 200 do
                    local tmp = tostring(i) .. string.rep("a", 32 * 1024)
                    last = tostring(#tmp) .. ":" .. tostring(i)
                end
                return ui.Text({ text = last })
            end
        "#;
        vm.mount(&program(garbage_source, vec![]), &mut host)
            .expect("short-lived garbage should be collected before tripping the 2 MiB heap cap");

        // Now verify genuinely retained live memory exceeding 2 MiB still cleanly faults with Limit.
        let heap2 = Pool::new(2 << 20).reserve(2 << 20).expect("room");
        let mut vm2 = LuauFactory::new()
            .create_luau(VmConfig {
                heap: heap2,
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: None,
                first_turn_elapsed_ms: None,
                clock: Arc::new(ManualClock::new()),
                components,
                scripts,
                methods: Arc::default(),
                debug: false,
            })
            .expect("vm2");
        let oom_source = r#"
            local ui = require("@perigee/std")
            return function()
                local retained = {}
                for i = 1, 200 do
                    retained[i] = tostring(i) .. string.rep("b", 32 * 1024)
                end
                return ui.Text({ text = tostring(#retained) })
            end
        "#;
        let err = vm2
            .mount(&program(oom_source, vec![]), &mut host)
            .expect_err("genuinely retained memory over cap must fault");
        assert_eq!(err.fault.code, perigee_types::error::FaultCode::Limit);
    }
}
