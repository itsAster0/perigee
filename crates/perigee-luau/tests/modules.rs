//! Module calls, scoped imports, coroutine tasks, and owner-bound subscriptions.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use perigee_builtins::components::{button, text};
use perigee_luau::LuauFactory;
use perigee_sdk::limits::Pool;
use perigee_test::{ManualClock, Mirror};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::schema::ComponentTable;
use perigee_types::wire::{Changes, NodeRecord};
use perigee_types::{
    ComponentId, EventId, EventSet, Fault, HandleMethods, HandleRef, ModuleLimits, ModuleOpSpec,
    ModuleSpec, NodeId, OpId, OpMode, OwnerId, PropId, PropValue, StreamId, StreamMode, TaskId,
    Value, Version, handle_kind_hash,
};
use perigee_ui::{Tree, Txn, UiFault, UiLimits};
use perigee_vm::{
    Host, HostError, ModuleCallOutcome, ScriptInput, ScriptVm, StreamEvent, VmConfig, VmFactory,
    VmFault,
};

#[derive(Clone, Debug, PartialEq)]
struct RecordedCall {
    owner: OwnerId,
    module: String,
    op: OpId,
    args: Value,
    timeout_ms: Option<u64>,
}

type CallResponder =
    Box<dyn FnMut(OwnerId, &str, OpId, Value, Option<u64>) -> Result<ModuleCallOutcome, HostError>>;

struct MockState {
    available: BTreeSet<String>,
    grants: BTreeSet<String>,
    module_grants: BTreeMap<String, String>,
    access_checks: std::cell::RefCell<Vec<String>>,
    responder: CallResponder,
    calls: Vec<RecordedCall>,
    cancelled_tasks: Vec<TaskId>,
    closed_streams: Vec<StreamId>,
    snapshot_requests: Vec<StreamId>,
    reports: Vec<(Fault, Diagnostic)>,
    warnings: Vec<String>,
    again: bool,
}

impl Default for MockState {
    fn default() -> Self {
        Self {
            available: BTreeSet::new(),
            grants: BTreeSet::new(),
            module_grants: BTreeMap::new(),
            access_checks: std::cell::RefCell::new(Vec::new()),
            responder: Box::new(|_, _, _, _, _| {
                Err(HostError::new(
                    FaultCode::Unavailable,
                    "no mock module handler configured",
                ))
            }),
            calls: Vec::new(),
            cancelled_tasks: Vec::new(),
            closed_streams: Vec::new(),
            snapshot_requests: Vec::new(),
            reports: Vec::new(),
            warnings: Vec::new(),
            again: false,
        }
    }
}

struct MockTurn<'a, 'b> {
    txn: &'a mut Txn<'b>,
    state: &'a mut MockState,
}

fn refused<T>(result: Result<T, UiFault>) -> Result<T, HostError> {
    result.map_err(|fault| HostError::new(fault.code, fault.message))
}

impl Host for MockTurn<'_, '_> {
    fn open_owner(&mut self, parent: OwnerId) -> Result<OwnerId, HostError> {
        refused(self.txn.open_owner(parent))
    }
    fn release_owner(&mut self, owner: OwnerId) -> Result<(), HostError> {
        refused(self.txn.release_owner(owner))
    }
    fn create(&mut self, owner: OwnerId, kind: ComponentId) -> Result<NodeId, HostError> {
        refused(self.txn.create(owner, kind))
    }
    fn set(&mut self, id: NodeId, prop: PropId, value: &Value) -> Result<(), HostError> {
        refused(self.txn.set(id, prop, value))
    }
    fn reset(&mut self, id: NodeId, prop: PropId) -> Result<(), HostError> {
        refused(self.txn.reset(id, prop))
    }
    fn bind(&mut self, id: NodeId, events: EventSet) -> Result<(), HostError> {
        refused(self.txn.bind(id, events))
    }
    fn place(
        &mut self,
        parent: NodeId,
        id: NodeId,
        before: Option<NodeId>,
    ) -> Result<(), HostError> {
        refused(self.txn.place(parent, id, before))
    }
    fn remove(&mut self, id: NodeId) -> Result<(), HostError> {
        refused(self.txn.remove(id))
    }
    fn report(&mut self, fault: Fault, diagnostic: Diagnostic) {
        self.state.reports.push((fault, diagnostic));
    }
    fn warn(&mut self, message: &str) {
        self.state.warnings.push(message.to_owned());
    }
    fn request_turn(&mut self) {
        self.state.again = true;
    }
    fn has_module(&self, module: &str) -> bool {
        self.state.available.contains(module)
    }
    fn check_module_access(&self, module: &str) -> Result<(), HostError> {
        self.state
            .access_checks
            .borrow_mut()
            .push(module.to_owned());
        if let Some(required) = self.state.module_grants.get(module)
            && !self.state.grants.contains(required)
        {
            return Err(HostError::new(
                FaultCode::Denied,
                format!("grant `{required}` is not held"),
            ));
        }
        Ok(())
    }
    fn has_grant(&self, grant: &str) -> bool {
        self.state.grants.contains(grant)
    }
    fn call_module(
        &mut self,
        owner: OwnerId,
        module: &str,
        op: OpId,
        args: Value,
        timeout_ms: Option<u64>,
    ) -> Result<ModuleCallOutcome, HostError> {
        if let Some(required) = self.state.module_grants.get(module)
            && !self.state.grants.contains(required)
        {
            return Err(HostError::new(
                FaultCode::Denied,
                format!("grant `{required}` is not held"),
            ));
        }
        self.state.calls.push(RecordedCall {
            owner,
            module: module.to_owned(),
            op,
            args: args.clone(),
            timeout_ms,
        });
        (self.state.responder)(owner, module, op, args, timeout_ms)
    }
    fn cancel_task(&mut self, task: TaskId) {
        self.state.cancelled_tasks.push(task);
    }
    fn close_stream(&mut self, stream: StreamId) {
        self.state.closed_streams.push(stream);
    }
    fn request_stream_snapshot(&mut self, stream: StreamId) {
        self.state.snapshot_requests.push(stream);
    }
}

struct Harness {
    vm: Box<dyn ScriptVm>,
    tree: Tree,
    mirror: Mirror,
    state: MockState,
}

impl Harness {
    fn new(plugin_scripts: &[(&str, &str)], available: &[&str], responder: CallResponder) -> Self {
        Self::with_methods(
            plugin_scripts,
            available,
            HandleMethods::default(),
            responder,
        )
    }

    fn with_methods(
        plugin_scripts: &[(&str, &str)],
        available: &[&str],
        methods: HandleMethods,
        responder: CallResponder,
    ) -> Self {
        let components = perigee_builtins::components::components();
        let components = Arc::new(ComponentTable::new(components).expect("unique names"));
        let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
        let mut scripts: BTreeMap<String, Arc<str>> = BTreeMap::from([(
            "@perigee/builtins".to_owned(),
            perigee_builtins::components::SCRIPT.into(),
        )]);
        for (name, source) in plugin_scripts {
            scripts.insert((*name).to_owned(), (*source).into());
        }
        let vm = LuauFactory::new()
            .create(VmConfig {
                heap,
                turn_ms: 1_000,
                turn_elapsed_ms: 1_000,
                first_turn_ms: None,
                first_turn_elapsed_ms: None,
                clock: Arc::new(ManualClock::new()),
                components: components.clone(),
                scripts: Arc::new(scripts),
                methods: Arc::new(methods),
                debug: true,
            })
            .expect("vm");
        let limits = UiLimits {
            nodes: 5_000,
            depth: 50,
        };
        Self {
            vm,
            tree: Tree::new(components, limits),
            mirror: Mirror::default(),
            state: MockState {
                available: available.iter().map(|s| (*s).to_owned()).collect(),
                responder,
                ..MockState::default()
            },
        }
    }

    fn mount(
        &mut self,
        files: &[(&str, &str)],
        declared_modules: &[&str],
    ) -> Result<Changes, VmFault> {
        let program = Program {
            pack: "test".into(),
            entry: "main.luau".into(),
            sources: files
                .iter()
                .map(|(path, src)| ((*path).to_owned(), (*src).into()))
                .collect(),
            modules: declared_modules.iter().map(|s| (*s).to_owned()).collect(),
            ..Program::default()
        };
        self.turn(|vm, host| vm.mount(&program, host))
    }

    fn turn(
        &mut self,
        work: impl FnOnce(&mut dyn ScriptVm, &mut dyn Host) -> Result<(), VmFault>,
    ) -> Result<Changes, VmFault> {
        let mut txn = self.tree.begin();
        let mut turn = MockTurn {
            txn: &mut txn,
            state: &mut self.state,
        };
        work(&mut *self.vm, &mut turn)?;
        let changes = txn.commit();
        self.mirror.apply(&changes.ops);
        assert_eq!(self.mirror.records(), self.tree.snapshot());
        Ok(changes)
    }

    fn dispatch(&mut self, input: &ScriptInput) -> Result<Changes, VmFault> {
        self.turn(|vm, host| vm.dispatch(input, host))
    }

    fn dispose(&mut self) {
        let _ = self.turn(|vm, host| {
            vm.dispose(host);
            Ok(())
        });
    }

    fn press(&mut self, label: &str) {
        let id = self.find(label).expect("node with label");
        self.dispatch(&ScriptInput::Event {
            node: id,
            event: EventId(1),
            payload: Value::Null,
        })
        .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()));
    }

    fn resolve_task(
        &mut self,
        task: TaskId,
        owner: OwnerId,
        result: Result<Value, Fault>,
    ) -> Result<Changes, VmFault> {
        self.dispatch(&ScriptInput::TaskResolved {
            task,
            owner,
            result,
        })
    }

    fn send_stream(
        &mut self,
        stream: StreamId,
        owner: OwnerId,
        event: StreamEvent,
    ) -> Result<Changes, VmFault> {
        self.dispatch(&ScriptInput::StreamUpdate {
            stream,
            owner,
            event,
        })
    }

    fn find(&self, label: &str) -> Option<NodeId> {
        self.tree
            .snapshot()
            .into_iter()
            .find(|node| words(node) == Some(label))
            .map(|node| node.id)
    }

    fn texts(&self) -> Vec<String> {
        self.tree
            .snapshot()
            .iter()
            .filter_map(words)
            .map(str::to_owned)
            .collect()
    }

    fn reports(&mut self) -> Vec<String> {
        std::mem::take(&mut self.state.reports)
            .into_iter()
            .map(|(fault, diagnostic)| {
                format!(
                    "{} in {}: {}",
                    fault.code.name(),
                    fault.phase.name(),
                    diagnostic.message()
                )
            })
            .collect()
    }
}

fn words(node: &NodeRecord) -> Option<&str> {
    assert_eq!(text::TEXT, button::LABEL);
    match node.props.get(&text::TEXT) {
        Some(PropValue::Str(text)) => Some(text),
        _ => None,
    }
}

const ECHO_MODULE: &str = r#"--!strict
local ui = require("@perigee/std")
return table.freeze({
    echo = function(payload: any): any
        return ui.call_sync("@acme/echo", 1, payload)
    end,
    fetch = function(payload: any, timeout_ms: number?): ui.Pending<any>
        return ui.call_async("@acme/echo", 2, payload, timeout_ms)
    end,
    watch_state = function(payload: any): ui.StateStream<any>
        return ui.subscribe_state("@acme/echo", 3, payload)
    end,
    watch_ordered = function(payload: any, on_item: (any) -> (), opts: ui.OrderedOptions?): ui.OrderedStream
        return ui.subscribe_ordered("@acme/echo", 4, payload, on_item, opts)
    end,
})"#;

// ---------------------------------------------------------------------------
// 1. Scoped module imports & ui.has_module
// ---------------------------------------------------------------------------

#[test]
fn undeclared_module_import_fails_with_denied_and_has_module_reports_accurately() {
    // Module exists in app scripts AND on host, but is NOT in Program.modules.
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local echo = require("@acme/echo")
                return function() return require("@perigee/std").View({}) end"#,
            )],
            &[],
        )
        .expect_err("undeclared module must be denied");
    assert_eq!(fault.fault.code, FaultCode::Denied);
    assert_eq!(fault.fault.phase, Phase::Setup);

    // Declared in Program.modules, but unavailable on host (has_module == false).
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &[],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local echo = require("@acme/echo")
                return function() return require("@perigee/std").View({}) end"#,
            )],
            &["@acme/echo"],
        )
        .expect_err("unavailable module must be denied");
    assert_eq!(fault.fault.code, FaultCode::Denied);

    // Optional module check via ui.has_module at top-level and inside setup.
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE), ("@acme/secret", ECHO_MODULE)],
        &["@acme/echo", "@acme/secret"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local top_echo = ui.has_module("@acme/echo")
                local top_secret = ui.has_module("@acme/secret")
                local top_missing = ui.has_module("@acme/missing")
                return function()
                    return ui.Text({
                        text = `{top_echo},{top_secret},{top_missing},{ui.has_module("@acme/echo")}`,
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");
    assert_eq!(harness.texts(), ["true,false,false,true"]);

    // Lazy require of undeclared module inside Catch yields fault.code == "denied".
    let mut harness = Harness::new(
        &[("@acme/secret", ECHO_MODULE)],
        &["@acme/secret"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                return function()
                    return ui.Catch({
                        render = function()
                            local _ = require("@acme/secret")
                            return ui.Text({ text = "unreachable" })
                        end,
                        fallback = function(fault)
                            return ui.Text({ text = `{fault.code} in {fault.phase}` })
                        end,
                    })
                end"#,
            )],
            &[],
        )
        .expect("contained by Catch");
    assert_eq!(harness.texts(), ["denied in setup"]);
}

#[test]
fn component_plugin_script_imports_without_module_declaration() {
    // Plugin script ID `@example/chips` differs from component name `@example/chip`,
    // and is not a host Rust module, while `@acme/secret` is an undeclared Rust module.
    let mut harness = Harness::new(
        &[
            ("@example/chips", r#"return { tag = "chip-ok" }"#),
            ("@acme/secret", ECHO_MODULE),
        ],
        &["@acme/secret"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local chips = require("@example/chips")
                return function()
                    return ui.Text({ text = chips.tag })
                end"#,
            )],
            &[],
        )
        .expect("component plugin script must load without module declaration");
    assert_eq!(harness.texts(), ["chip-ok"]);
}

// ---------------------------------------------------------------------------
// 2. Bounded values & wrong reply modes on module calls
// ---------------------------------------------------------------------------

#[test]
fn bounded_values_on_module_calls_are_enforced() {
    let cases = [
        (
            "cycle",
            "local t = {} t.self = t return echo.echo(t)",
            "nests too deeply",
        ),
        (
            "depth",
            "local t = { 1 } for _ = 1, 40 do t = { t } end return echo.echo(t)",
            "nests too deeply",
        ),
        (
            "entries",
            "local t = { 1, 2 } for _ = 1, 15 do t = { t, t } end return echo.echo(t)",
            "too many entries",
        ),
        (
            "bytes",
            "local s = string.rep('a', 4096) local t = { s, s } for _ = 1, 8 do t = { t, t } end return echo.echo(t)",
            "too large",
        ),
        (
            "metatable",
            "return echo.echo(setmetatable({}, {}))",
            "metatable",
        ),
        ("nan", "return echo.echo(0 / 0)", "finite"),
        ("inf", "return echo.echo(math.huge)", "finite"),
        ("neg_inf", "return echo.echo(-math.huge)", "finite"),
        ("function", "return echo.echo(function() end)", "function"),
    ];

    for (label, expr, expected_msg) in cases {
        let mut harness = Harness::new(
            &[("@acme/echo", ECHO_MODULE)],
            &["@acme/echo"],
            Box::new(|_, _, _, value, _| Ok(ModuleCallOutcome::Ready(value))),
        );
        let main = format!(
            r#"local ui = require("@perigee/std")
            local echo = require("@acme/echo")
            return function()
                local _ = (function() {expr} end)()
                return ui.View({{}})
            end"#
        );
        let fault = harness
            .mount(&[("main.luau", &main)], &["@acme/echo"])
            .expect_err(label);
        assert_eq!(fault.fault.code, FaultCode::InvalidArgument, "{label}");
        assert!(
            fault.diagnostic.message().contains(expected_msg),
            "{label}: {}",
            fault.diagnostic.message()
        );
        assert!(
            harness.state.calls.is_empty(),
            "{label}: host must not be called for invalid value"
        );
    }
}

#[test]
fn call_id_names_module_calls_only() {
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Pending(TaskId(77)))),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local call = echo.fetch("hi")
                    assert(ui.call_id(call) == 77)
                    call.cancel()
                    assert(ui.call_id(call) == 77, "a cancelled call may have logged")
                    local ok, err = pcall(ui.call_id, {} :: any)
                    assert(not ok and (err :: any).code == "invalid_argument")
                    return ui.View({})
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");
}

#[test]
fn wrong_reply_modes_fail_cleanly_and_clean_up_resources() {
    // Sync call receiving Pending cancels the task and fails with Internal.
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Pending(TaskId(77)))),
    );
    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    echo.echo("hi")
                    return ui.View({})
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect_err("wrong reply mode");
    assert_eq!(fault.fault.code, FaultCode::Internal);
    assert_eq!(harness.state.cancelled_tasks, [TaskId(77)]);

    // Async call receiving Stream closes the stream and fails with Internal.
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| {
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(88),
                mode: StreamMode::State,
                initial: None,
            })
        }),
    );
    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    echo.fetch("hi")
                    return ui.View({})
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect_err("wrong reply mode");
    assert_eq!(fault.fault.code, FaultCode::Internal);
    assert_eq!(harness.state.closed_streams, [StreamId(88)]);

    // State subscription receiving Ordered stream closes stream and fails with Internal.
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| {
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(99),
                mode: StreamMode::Ordered,
                initial: None,
            })
        }),
    );
    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    echo.watch_state({})
                    return ui.View({})
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect_err("wrong stream mode");
    assert_eq!(fault.fault.code, FaultCode::Internal);
    assert_eq!(harness.state.closed_streams, [StreamId(99)]);
}

// ---------------------------------------------------------------------------
// 3. Interleaved coroutines, batching, Catch routing & stale drops
// ---------------------------------------------------------------------------

#[test]
fn interleaved_coroutines_resume_independently_in_fresh_batches() {
    let mut next_id = 10u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, op, _, _| {
            assert_eq!(op, OpId(2));
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local a1, set_a1 = ui.signal("a0")
                    local a2, set_a2 = ui.signal("x0")
                    local b, set_b = ui.signal("b0")
                    local flushes = 0
                    ui.effect(function()
                        local _ = a1() .. a2()
                        flushes += 1
                    end)
                    ui.spawn(function()
                        local r1 = ui.await(echo.fetch("A1"))
                        -- Two writes in one resume must flush together once.
                        set_a1(r1)
                        set_a2(r1 .. "!")
                        local r2 = ui.await(echo.fetch("A2"))
                        set_a1(r2)
                    end)
                    ui.spawn(function()
                        local rb = ui.await(echo.fetch("B1"))
                        set_b(rb)
                    end)
                    return ui.View({
                        ui.Text({ text = function() return `{a1()}|{a2()}|{b()}|f={flushes}` end }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(harness.state.calls.len(), 2);
    let owner_a = harness.state.calls[0].owner;
    let owner_b = harness.state.calls[1].owner;
    // Initial binding runs during setup before the first effect flush (flushes becomes 1 at end of mount).
    assert_eq!(harness.texts(), ["a0|x0|b0|f=0"]);

    // Resolve B1 first (out of order relative to spawn): effect did not rerun (still f=1).
    harness
        .resolve_task(TaskId(12), owner_b, Ok(Value::Str("B_done".into())))
        .expect("resolve B1");
    assert_eq!(harness.texts(), ["a0|x0|B_done|f=1"]);

    // Resolve A1 next: both a1 and a2 update in one batch; effect (created before Text) runs ONCE
    // for both writes (1 -> 2, not 3), then Text observes f=2.
    harness
        .resolve_task(TaskId(11), owner_a, Ok(Value::Str("A1_done".into())))
        .expect("resolve A1");
    assert_eq!(harness.texts(), ["A1_done|A1_done!|B_done|f=2"]);
    // A spawned a second await (TaskId(13)).
    assert_eq!(harness.state.calls.len(), 3);
    let owner_a2 = harness.state.calls[2].owner;

    // Duplicate/stale completion of TaskId(11) is silently ignored.
    harness
        .resolve_task(TaskId(11), owner_a, Ok(Value::Str("STALE".into())))
        .expect("stale dropped");
    assert_eq!(harness.texts(), ["A1_done|A1_done!|B_done|f=2"]);

    // Resolve A2: effect runs once more (2 -> 3).
    harness
        .resolve_task(TaskId(13), owner_a2, Ok(Value::Str("A2_done".into())))
        .expect("resolve A2");
    assert_eq!(harness.texts(), ["A2_done|A1_done!|B_done|f=3"]);
}

#[test]
fn task_faults_route_to_catch_and_disposal_cancels_and_drops_stale_completions() {
    let mut next_id = 100u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local show_branch, set_show = ui.signal(true)
                    local stale_writes = 0
                    local branch_text, set_branch_text = ui.signal("waiting")
                    return ui.View({
                        ui.Button({ label = "Hide", on_press = function() set_show(false) end }),
                        ui.Show({
                            when = show_branch,
                            render = function()
                                ui.spawn(function()
                                    local r = ui.await(echo.fetch("branch"))
                                    stale_writes += 1
                                    set_branch_text(r)
                                end)
                                return ui.Text({ text = branch_text })
                            end,
                        }),
                        ui.Catch({
                            render = function()
                                local label, set_label = ui.signal("pending")
                                ui.spawn(function()
                                    local r = ui.await(echo.fetch("caught"))
                                    set_label(r)
                                end)
                                return ui.Text({ text = label })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `caught:{fault.code}:{fault.phase}` })
                            end,
                        }),
                        ui.Text({ text = function() return `stale={stale_writes}` end }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(harness.state.calls.len(), 2);
    let branch_owner = harness.state.calls[0].owner;
    let caught_owner = harness.state.calls[1].owner;

    // Hide Show branch -> cancels TaskId(101) exactly once!
    harness.press("Hide");
    assert_eq!(harness.state.cancelled_tasks, [TaskId(101)]);

    // Late success AND late error for cancelled TaskId(101) are silently dropped!
    harness
        .resolve_task(TaskId(101), branch_owner, Ok(Value::Str("LATE".into())))
        .expect("stale success dropped");
    let (err_fault, _) = Fault::new(FaultCode::Deadline, Phase::Task, "timed out");
    harness
        .resolve_task(TaskId(101), branch_owner, Err(err_fault))
        .expect("stale error dropped");
    assert!(harness.texts().contains(&"stale=0".to_owned()));

    // Live task failure inside Catch routes to fallback with phase == "task".
    let (deadline_fault, _) = Fault::new(FaultCode::Deadline, Phase::Task, "worker timeout");
    harness
        .resolve_task(TaskId(102), caught_owner, Err(deadline_fault))
        .expect("caught");
    assert!(harness.texts().contains(&"caught:deadline:task".to_owned()));
    assert_eq!(harness.reports().len(), 1);
}

// ---------------------------------------------------------------------------
// 4. State subscriptions: initial, updates, patch gap, refresh error, close, replacement
// ---------------------------------------------------------------------------

#[test]
fn state_subscription_lifecycle_patch_gap_refresh_error_and_replacement() {
    let mut next_stream = 200u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, args, _| {
            next_stream += 1;
            let initial = match &args {
                Value::Str(s) if s == "first" => Some((1, Value::Str("init-1".into()))),
                _ => Some((10, Value::Str("init-10".into()))),
            };
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(next_stream),
                mode: StreamMode::State,
                initial,
            })
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local key, set_key = ui.signal("first")
                    local shown_val, set_shown_val = ui.signal("none")
                    local shown_ver, set_shown_ver = ui.signal("none")
                    local shown_err, set_shown_err = ui.signal("none")
                    local shown_closed, set_shown_closed = ui.signal("false")

                    ui.effect(function()
                        local sub = echo.watch_state(key())
                        ui.effect(function()
                            set_shown_val(tostring(sub.value()))
                            set_shown_ver(tostring(sub.version()))
                            local err = sub.error()
                            set_shown_err(if err then err.code else "none")
                            set_shown_closed(tostring(sub.closed()))
                        end)
                    end)

                    return ui.View({
                        ui.Text({ text = function()
                            return `{shown_val()}|v={shown_ver()}|e={shown_err()}|c={shown_closed()}`
                        end }),
                        ui.Button({ label = "Replace", on_press = function() set_key("second") end }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(harness.texts(), ["init-1|v=1|e=none|c=false", "Replace"]);
    let owner1 = harness.state.calls[0].owner;

    // Matching patch (base 1 -> version 2) applies cleanly.
    harness
        .send_stream(
            StreamId(201),
            owner1,
            StreamEvent::Patch {
                base: 1,
                version: 2,
                value: Value::Str("patched-2".into()),
            },
        )
        .expect("patch");
    assert_eq!(harness.texts()[0], "patched-2|v=2|e=none|c=false");
    assert!(harness.state.snapshot_requests.is_empty());

    // Gapped patch (base 4 != current 2) is NOT applied and requests a full snapshot!
    harness
        .send_stream(
            StreamId(201),
            owner1,
            StreamEvent::Patch {
                base: 4,
                version: 5,
                value: Value::Str("bad-gap".into()),
            },
        )
        .expect("gap");
    assert_eq!(harness.texts()[0], "patched-2|v=2|e=none|c=false");
    assert_eq!(harness.state.snapshot_requests, [StreamId(201)]);

    // Recoverable RefreshError keeps live value & version intact while setting error().
    let (refresh_fault, _) = Fault::new(FaultCode::Unavailable, Phase::Subscription, "offline");
    harness
        .send_stream(
            StreamId(201),
            owner1,
            StreamEvent::RefreshError(refresh_fault),
        )
        .expect("refresh error");
    assert_eq!(harness.texts()[0], "patched-2|v=2|e=unavailable|c=false");

    // Fresh snapshot updates value & version and clears transient refresh error.
    harness
        .send_stream(
            StreamId(201),
            owner1,
            StreamEvent::Snapshot {
                version: 5,
                value: Value::Str("fresh-5".into()),
            },
        )
        .expect("snapshot");
    assert_eq!(harness.texts()[0], "fresh-5|v=5|e=none|c=false");

    // Replacing subscription closes old stream once and retires its ID.
    harness.press("Replace");
    assert_eq!(harness.state.closed_streams, [StreamId(201)]);
    assert_eq!(harness.texts()[0], "init-10|v=10|e=none|c=false");
    let owner2 = harness.state.calls[1].owner;

    // Late update for retired StreamId(201) cannot touch the new subscription!
    harness
        .send_stream(
            StreamId(201),
            owner1,
            StreamEvent::Snapshot {
                version: 99,
                value: Value::Str("STALE-OLD".into()),
            },
        )
        .expect("stale ignored");
    assert_eq!(harness.texts()[0], "init-10|v=10|e=none|c=false");

    // Producer Closed(None) marks closed() true; subsequent disposal must NOT double-close!
    harness
        .send_stream(StreamId(202), owner2, StreamEvent::Closed(None))
        .expect("closed");
    assert_eq!(harness.texts()[0], "init-10|v=10|e=none|c=true");
    harness.dispose();
    assert_eq!(harness.state.closed_streams, [StreamId(201)]);
}

// ---------------------------------------------------------------------------
// 5. Ordered subscriptions: 100 identical items + throw terminates visibly
// ---------------------------------------------------------------------------

#[test]
fn ordered_subscription_delivers_100_identical_items_in_order_and_throw_terminates_visibly() {
    let mut next_stream = 300u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_stream += 1;
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(next_stream),
                mode: StreamMode::Ordered,
                initial: None,
            })
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local count, set_count = ui.signal(0)
                    local log_len = 0
                    echo.watch_ordered("counter", function(item)
                        if item == "ping" then
                            log_len += 1
                            set_count(log_len)
                        end
                    end)
                    return ui.View({
                        ui.Text({ text = function() return `count={count()}` end }),
                        ui.Catch({
                            render = function()
                                local seen, set_seen = ui.signal(0)
                                local n = 0
                                echo.watch_ordered("thrower", function(item)
                                    n += 1
                                    set_seen(n)
                                    if item == "boom" then
                                        error("consumer failed")
                                    end
                                end)
                                return ui.Text({ text = function() return `seen={seen()}` end })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `sub_err:{fault.code}:{fault.phase}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let counter_owner = harness.state.calls[0].owner;
    let thrower_owner = harness.state.calls[1].owner;

    // Deliver 100 identical "ping" items in one batch: all 100 must invoke callback!
    let pings = vec![Value::Str("ping".into()); 100];
    harness
        .send_stream(StreamId(301), counter_owner, StreamEvent::Items(pings))
        .expect("100 pings");
    assert_eq!(harness.texts()[0], "count=100");

    // Deliver ["ok", "boom", "after"] to thrower: must stop on "boom", close stream once,
    // route to Catch with phase "subscription", and NEVER deliver "after"!
    let batch = vec![
        Value::Str("ok".into()),
        Value::Str("boom".into()),
        Value::Str("after".into()),
    ];
    harness
        .send_stream(StreamId(302), thrower_owner, StreamEvent::Items(batch))
        .expect("contained by Catch");
    assert_eq!(
        harness.texts(),
        ["count=100", "sub_err:script:subscription"]
    );
    assert_eq!(harness.state.closed_streams, [StreamId(302)]);

    // Late items for StreamId(302) are dropped silently.
    harness
        .send_stream(
            StreamId(302),
            thrower_owner,
            StreamEvent::Items(vec![Value::Str("late".into())]),
        )
        .expect("late dropped");
    assert_eq!(harness.state.closed_streams, [StreamId(302)]);

    // Disposal closes the surviving StreamId(301) exactly once.
    harness.dispose();
    assert_eq!(harness.state.closed_streams, [StreamId(302), StreamId(301)]);
}

// ---------------------------------------------------------------------------
// 6. Recycled For / Show cell identity change isolates stale events
// ---------------------------------------------------------------------------

#[test]
fn recycled_for_and_show_cell_cannot_be_updated_by_stale_owner_events() {
    let mut next_stream = 400u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, args, _| {
            next_stream += 1;
            let init = match &args {
                Value::Str(id) => Some((1, Value::Str(format!("live:{id}")))),
                _ => None,
            };
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(next_stream),
                mode: StreamMode::State,
                initial: init,
            })
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local items, set_items = ui.signal({ { id = "alpha" } })
                    return ui.View({
                        ui.Button({
                            label = "Swap",
                            on_press = function()
                                set_items({ { id = "beta" } })
                            end,
                        }),
                        ui.For({
                            each = items,
                            key = function(_) return "slot" end,
                            render = function(item)
                                local label, set_label = ui.signal("init")
                                ui.effect(function()
                                    local sub = echo.watch_state(item().id)
                                    ui.effect(function()
                                        set_label(tostring(sub.value()))
                                    end)
                                end)
                                return ui.Text({ text = label })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(harness.texts(), ["Swap", "live:alpha"]);
    let alpha_owner = harness.state.calls[0].owner;

    // Same key "slot", new item identity { id = "beta" }.
    harness.press("Swap");
    assert_eq!(harness.texts(), ["Swap", "live:beta"]);
    assert_eq!(harness.state.closed_streams, [StreamId(401)]);
    let beta_owner = harness.state.calls[1].owner;

    // Stale update from alpha's stream (even on old or new owner!) CANNOT touch recycled cell!
    harness
        .send_stream(
            StreamId(401),
            alpha_owner,
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("STALE:alpha".into()),
            },
        )
        .expect("stale ignored");
    harness
        .send_stream(
            StreamId(401),
            beta_owner,
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("STALE:alpha2".into()),
            },
        )
        .expect("stale ignored");
    assert_eq!(harness.texts(), ["Swap", "live:beta"]);

    // Live update for beta updates normally.
    harness
        .send_stream(
            StreamId(402),
            beta_owner,
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("updated:beta".into()),
            },
        )
        .expect("beta updated");
    assert_eq!(harness.texts(), ["Swap", "updated:beta"]);
}

// ---------------------------------------------------------------------------
// 7. Additional task, subscription, and fake-source edge cases
// ---------------------------------------------------------------------------

#[test]
fn spawn_from_event_handler_cancels_on_owner_disposal() {
    let mut next_id = 500u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local shown, set_shown = ui.signal(true)
                    local result, set_result = ui.signal("idle")
                    return ui.View({
                        ui.Button({ label = "Hide", on_press = function() set_shown(false) end }),
                        ui.Show({
                            when = shown,
                            render = function()
                                return ui.Button({
                                    label = "Run",
                                    on_press = function()
                                        ui.spawn(function()
                                            local val = ui.await(echo.fetch("from-event", 2500))
                                            set_result(val)
                                        end)
                                    end,
                                })
                            end,
                        }),
                        ui.Text({ text = result }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    harness.press("Run");
    assert_eq!(harness.state.calls.len(), 1);
    assert_eq!(harness.state.calls[0].timeout_ms, Some(2500));
    let owner = harness.state.calls[0].owner;

    // Hiding Show cancels the button-spawned task once and drops its late reply.
    harness.press("Hide");
    assert_eq!(harness.state.cancelled_tasks, [TaskId(501)]);
    harness
        .resolve_task(TaskId(501), owner, Ok(Value::Str("LATE".into())))
        .expect("stale dropped");
    assert_eq!(harness.texts(), ["Hide", "idle"]);
}

#[test]
fn pre_resolved_pending_handle_delivers_without_yielding() {
    let mut next_id = 600u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local out, set_out = ui.signal("wait")
                    ui.spawn(function()
                        local p1 = echo.fetch("one")
                        local p2 = echo.fetch("two")
                        local r1 = ui.await(p1)
                        local r2 = ui.await(p2)
                        set_out(`{r1}+{r2}`)
                    end)
                    return ui.Text({ text = out })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let owner = harness.state.calls[0].owner;
    // Resolve p2 BEFORE p1 is resolved (while task is suspended on p1).
    harness
        .resolve_task(TaskId(602), owner, Ok(Value::Str("TWO".into())))
        .expect("resolve p2 early");
    assert_eq!(harness.texts(), ["wait"]);

    // Now resolve p1: task consumes p1 AND immediately consumes pre-resolved p2!
    harness
        .resolve_task(TaskId(601), owner, Ok(Value::Str("ONE".into())))
        .expect("resolve p1");
    assert_eq!(harness.texts(), ["ONE+TWO"]);
}

#[test]
fn cancelling_an_awaited_pending_handle_finishes_its_waiter_once() {
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Pending(TaskId(650)))),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"--!strict
                local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local status, set_status = ui.signal("waiting")
                    local pending = echo.fetch("query")
                    local waiter = ui.spawn(function()
                        set_status(ui.await(pending))
                    end)
                    return ui.View({
                        ui.Text({ text = status }),
                        ui.Button({
                            label = "Cancel",
                            on_press = function()
                                pending.cancel()
                                pending.cancel()
                                set_status(if waiter.done() then "done" else "suspended")
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");
    let owner = harness.state.calls[0].owner;
    harness.press("Cancel");
    assert_eq!(harness.state.cancelled_tasks, [TaskId(650)]);
    assert_eq!(harness.texts()[0], "done");
    harness
        .resolve_task(TaskId(650), owner, Ok(Value::Str("late".into())))
        .expect("late completion");
    assert_eq!(harness.texts()[0], "done");
}

#[test]
fn manual_task_cancel_raw_yield_rejection_and_direct_undeclared_call_denial() {
    let mut next_id = 700u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local status, set_status = ui.signal("running")
                    local handle = ui.spawn(function()
                        local r = ui.await(echo.fetch("cancellable"))
                        set_status(r)
                    end)
                    return ui.View({
                        ui.Text({ text = function() return `{status()}:{handle.done()}` end }),
                        ui.Button({
                            label = "Cancel",
                            on_press = function()
                                handle.cancel()
                                handle.cancel()
                                set_status("cancelled")
                            end,
                        }),
                        ui.Catch({
                            render = function()
                                ui.spawn(function()
                                    coroutine.yield("forged")
                                end)
                                return ui.Text({ text = "ok" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `raw_yield:{fault.code}:{fault.phase}` })
                            end,
                        }),
                        ui.Catch({
                            render = function()
                                ui.call_sync("@acme/undeclared", 1, {})
                                return ui.Text({ text = "ok" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `direct:{fault.code}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let owner = harness.state.calls[0].owner;
    assert_eq!(
        harness.texts(),
        [
            "running:false",
            "Cancel",
            "raw_yield:script:task",
            "direct:denied"
        ]
    );

    // Double cancel invokes host.cancel_task only ONCE and sets done() true.
    harness.press("Cancel");
    assert_eq!(harness.state.cancelled_tasks, [TaskId(701)]);
    assert_eq!(harness.texts()[0], "cancelled:true");

    // Late completion after manual cancel is dropped silently.
    harness
        .resolve_task(TaskId(701), owner, Ok(Value::Str("LATE".into())))
        .expect("stale dropped");
    assert_eq!(harness.texts()[0], "cancelled:true");
}

#[test]
fn ordered_subscription_callbacks_on_error_on_close_mid_batch_close_and_fatal_overflow() {
    let mut next_stream = 800u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_stream += 1;
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(next_stream),
                mode: StreamMode::Ordered,
                initial: None,
            })
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local log, set_log = ui.signal("")
                    local entries = {}
                    local function add(s: string)
                        table.insert(entries, s)
                        set_log(table.concat(entries, ","))
                    end
                    local sub1: ui.OrderedStream
                    sub1 = echo.watch_ordered("s1", function(item)
                        add(tostring(item))
                        if item == "stop" then
                            sub1.close()
                        end
                    end, {
                        on_error = function(fault)
                            add("err:" .. fault.code)
                        end,
                        on_close = function(fault)
                            add("close:" .. (if fault then fault.code else "eof"))
                        end,
                    })
                    local sub2 = echo.watch_ordered("s2", function(item)
                        add("s2:" .. tostring(item))
                    end, {
                        on_close = function(fault)
                            add("s2close:" .. (if fault then fault.code else "eof"))
                        end,
                    })
                    return ui.View({
                        ui.Text({ text = function() return `{log()}|c1={sub1.closed()}|c2={sub2.closed()}` end }),
                        ui.Catch({
                            render = function()
                                echo.watch_ordered("overflow", function(_) end)
                                return ui.Text({ text = "alive" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `overflow:{fault.code}:{fault.phase}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let owner1 = harness.state.calls[0].owner;
    let owner2 = harness.state.calls[1].owner;
    let owner3 = harness.state.calls[2].owner;

    // RefreshError invokes on_error without closing sub1.
    let (refresh_err, _) = Fault::new(FaultCode::Unavailable, Phase::Subscription, "retry");
    harness
        .send_stream(
            StreamId(801),
            owner1,
            StreamEvent::RefreshError(refresh_err),
        )
        .expect("refresh error");
    assert_eq!(harness.texts()[0], "err:unavailable|c1=false|c2=false");

    // Mid-batch close: items ["a", "stop", "never"] stops immediately after "stop".
    harness
        .send_stream(
            StreamId(801),
            owner1,
            StreamEvent::Items(vec![
                Value::Str("a".into()),
                Value::Str("stop".into()),
                Value::Str("never".into()),
            ]),
        )
        .expect("mid-batch close");
    assert_eq!(
        harness.texts()[0],
        "err:unavailable,a,stop|c1=true|c2=false"
    );
    assert_eq!(harness.state.closed_streams, [StreamId(801)]);

    // Clean EOF on sub2 invokes on_close(nil) and sets closed() true.
    harness
        .send_stream(StreamId(802), owner2, StreamEvent::Closed(None))
        .expect("eof");
    assert_eq!(
        harness.texts()[0],
        "err:unavailable,a,stop,s2close:eof|c1=true|c2=true"
    );

    // Fatal overflow Closed(Some(fault)) on stream without on_close routes visibly to Catch!
    let (overflow, _) = Fault::new(FaultCode::Limit, Phase::Subscription, "queue full");
    harness
        .send_stream(StreamId(803), owner3, StreamEvent::Closed(Some(overflow)))
        .expect("overflow caught");
    assert_eq!(harness.texts()[1], "overflow:limit:subscription");
}

#[test]
fn show_toggle_recycling_isolates_stale_task_and_stream_events() {
    let mut next_id = 900u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, op, _, _| {
            next_id += 1;
            if op == OpId(2) {
                Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
            } else {
                Ok(ModuleCallOutcome::Stream {
                    id: StreamId(next_id),
                    mode: StreamMode::State,
                    initial: Some((1, Value::Str(format!("init-{next_id}")))),
                })
            }
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local open, set_open = ui.signal(true)
                    local task_val, set_task_val = ui.signal("t0")
                    return ui.View({
                        ui.Button({ label = "Toggle", on_press = function() set_open(not open()) end }),
                        ui.Show({
                            when = open,
                            render = function()
                                local sub = echo.watch_state({})
                                ui.spawn(function()
                                    set_task_val(ui.await(echo.fetch({})))
                                end)
                                return ui.Text({
                                    text = function() return `{sub.value()}|{task_val()}` end,
                                })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let old_stream_owner = harness.state.calls[0].owner;
    let old_task_owner = harness.state.calls[1].owner;
    assert_eq!(harness.texts(), ["Toggle", "init-901|t0"]);

    // Hide then re-show: old stream 901 closed, old task 902 cancelled; new 903/904 created.
    harness.press("Toggle");
    assert_eq!(harness.state.closed_streams, [StreamId(901)]);
    assert_eq!(harness.state.cancelled_tasks, [TaskId(902)]);
    harness.press("Toggle");
    assert_eq!(harness.texts(), ["Toggle", "init-903|t0"]);
    let new_stream_owner = harness.state.calls[2].owner;
    let new_task_owner = harness.state.calls[3].owner;

    // Stale events from old generation cannot update recycled Show branch!
    harness
        .send_stream(
            StreamId(901),
            old_stream_owner,
            StreamEvent::Snapshot {
                version: 9,
                value: Value::Str("STALE-S".into()),
            },
        )
        .expect("stale stream ignored");
    harness
        .resolve_task(
            TaskId(902),
            old_task_owner,
            Ok(Value::Str("STALE-T".into())),
        )
        .expect("stale task ignored");
    assert_eq!(harness.texts(), ["Toggle", "init-903|t0"]);

    // Live events for new generation update normally.
    harness
        .send_stream(
            StreamId(903),
            new_stream_owner,
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("live-903".into()),
            },
        )
        .expect("live stream");
    harness
        .resolve_task(
            TaskId(904),
            new_task_owner,
            Ok(Value::Str("live-904".into())),
        )
        .expect("live task");
    assert_eq!(harness.texts(), ["Toggle", "live-903|live-904"]);
}

#[test]
fn state_subscription_ignores_older_snapshots_and_handles_nil_initial_value() {
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, _, _| {
            Ok(ModuleCallOutcome::Stream {
                id: StreamId(950),
                mode: StreamMode::State,
                initial: Some((0, Value::Null)),
            })
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local sub = echo.watch_state({})
                    return ui.View({
                        ui.Text({
                            text = function()
                                local v = sub.value()
                                return `{if v == nil then "nil" else tostring(v)}@v{sub.version()}`
                            end,
                        }),
                        ui.Button({
                            label = "Close",
                            on_press = function()
                                sub.close()
                                sub.close()
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let owner = harness.state.calls[0].owner;
    assert_eq!(harness.texts(), ["nil@v0", "Close"]);

    // Snapshot v5 applies; older snapshot v3 is ignored.
    harness
        .send_stream(
            StreamId(950),
            owner,
            StreamEvent::Snapshot {
                version: 5,
                value: Value::Str("five".into()),
            },
        )
        .expect("v5");
    harness
        .send_stream(
            StreamId(950),
            owner,
            StreamEvent::Snapshot {
                version: 3,
                value: Value::Str("three".into()),
            },
        )
        .expect("stale v3 ignored");
    assert_eq!(harness.texts()[0], "five@v5");

    // Double close invokes host.close_stream exactly once.
    harness.press("Close");
    assert_eq!(harness.state.closed_streams, [StreamId(950)]);
}

#[test]
fn fake_lua_source_matches_module_behavior_without_casts() {
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, op, _, _| {
            if op == OpId(3) {
                Ok(ModuleCallOutcome::Stream {
                    id: StreamId(991),
                    mode: StreamMode::State,
                    initial: Some((1, Value::Str("hello".into()))),
                })
            } else {
                Ok(ModuleCallOutcome::Stream {
                    id: StreamId(992),
                    mode: StreamMode::Ordered,
                    initial: None,
                })
            }
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"--!strict
                local ui = require("@perigee/std")
                local echo = require("@acme/echo")

                type Source = {
                    read watch_state: () -> ui.StateStream<string>,
                    read watch_ordered: (on_item: (string) -> ()) -> ui.OrderedStream,
                }

                local function panel(tag: string, src: Source): ui.Node
                    local state = src.watch_state()
                    local count, set_count = ui.signal(0)
                    local n = 0
                    src.watch_ordered(function(_item: string)
                        n += 1
                        set_count(n)
                    end)
                    return ui.Text({
                        text = function()
                            return `{tag}:{state.value() or "none"}:{count()}`
                        end,
                    })
                end

                return function()
                    local fake_val, set_fake_val = ui.signal("hello" :: string?)
                    local fake_ver, _ = ui.signal(1 :: number?)
                    local fake_err, _ = ui.signal(nil :: ui.Fault?)
                    local fake_closed, _ = ui.signal(false)
                    local fake_emit: ((string) -> ())? = nil
                    local fake: Source = {
                        watch_state = function(): ui.StateStream<string>
                            return {
                                value = fake_val,
                                version = fake_ver,
                                error = fake_err,
                                closed = fake_closed,
                                close = function() end,
                            }
                        end,
                        watch_ordered = function(on_item: (string) -> ()): ui.OrderedStream
                            fake_emit = on_item
                            return { closed = fake_closed, close = function() end }
                        end,
                    }
                    local real: Source = {
                        watch_state = function(): ui.StateStream<string>
                            return echo.watch_state({})
                        end,
                        watch_ordered = function(on_item: (string) -> ()): ui.OrderedStream
                            return echo.watch_ordered({}, on_item)
                        end,
                    }
                    return ui.View({
                        panel("real", real),
                        panel("fake", fake),
                        ui.Button({
                            label = "UpdateFake",
                            on_press = function()
                                set_fake_val("world")
                                if fake_emit then
                                    fake_emit("x")
                                    fake_emit("x")
                                end
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(
        harness.texts(),
        ["real:hello:0", "fake:hello:0", "UpdateFake"]
    );

    let state_owner = harness.state.calls[0].owner;
    let ordered_owner = harness.state.calls[1].owner;
    harness
        .send_stream(
            StreamId(991),
            state_owner,
            StreamEvent::Snapshot {
                version: 2,
                value: Value::Str("world".into()),
            },
        )
        .expect("real state");
    harness
        .send_stream(
            StreamId(992),
            ordered_owner,
            StreamEvent::Items(vec![Value::Str("x".into()), Value::Str("x".into())]),
        )
        .expect("real ordered");
    harness.press("UpdateFake");

    assert_eq!(
        harness.texts(),
        ["real:world:2", "fake:world:2", "UpdateFake"]
    );
}

// ---------------------------------------------------------------------------
// 7. Sealed opaque handles & grant checks (M3)
// ---------------------------------------------------------------------------

#[test]
fn sealed_handle_round_trips_through_call_module_while_staying_opaque() {
    let h1 = HandleRef {
        slot: 3,
        generation: 7,
        kind_hash: 0xabcd_1234_5678_90ef,
    };
    let h2 = HandleRef {
        slot: 4,
        generation: 7,
        kind_hash: 0xabcd_1234_5678_90ef,
    };
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, op, args, _| match (op, args) {
            (OpId(1), Value::Str(cmd)) if cmd == "mint1" => {
                Ok(ModuleCallOutcome::Ready(Value::Handle(h1)))
            }
            (OpId(1), Value::Str(cmd)) if cmd == "mint2" => {
                Ok(ModuleCallOutcome::Ready(Value::Handle(h2)))
            }
            (OpId(1), other) => Ok(ModuleCallOutcome::Ready(other)),
            _ => Err(HostError::new(FaultCode::Unavailable, "unsupported op")),
        }),
    );

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local a = echo.echo("mint1")
                    local a_again = echo.echo("mint1")
                    local b = echo.echo("mint2")
                    assert(a == a)
                    assert(a == a_again)
                    assert(not rawequal(a, a_again))
                    assert(a ~= b)
                    assert(getmetatable(a) == false)

                    -- Opaque operations fail cleanly.
                    assert(not pcall(function() return a.slot end))
                    assert(not pcall(function() return a["slot"] end))
                    assert(not pcall(function() return a .. "x" end))
                    assert(not pcall(function() return "x" .. a end))
                    assert(not pcall(function() return tostring(a) end))
                    assert(not pcall(function() return #a end))
                    assert(not pcall(function() return a() end))
                    assert(not pcall(function() return pairs(a) end))
                    assert(not pcall(function() for _ in a do end end))
                    assert(not pcall(function() return a < b end))
                    assert(not pcall(function() return a <= b end))

                    -- Passing handles directly and nested in tables to call_module preserves identity.
                    local echoed = echo.echo(a)
                    assert(echoed == a)
                    local nested = echo.echo({ controller = a, backup = b })
                    assert(nested.controller == a and nested.backup == b)

                    -- Passing a handle to a non-handle prop fails cleanly with InvalidProp.
                    return ui.View({
                        ui.Text({ text = "handles-ok" }),
                        ui.Catch({
                            render = function()
                                return ui.Text({ text = a :: any })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `prop:{fault.code}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    assert_eq!(harness.texts(), ["handles-ok", "prop:invalid_prop"]);
    // Verify exact HandleRef values crossed into Host::call_module.
    assert_eq!(harness.state.calls[3].args, Value::Handle(h1));
    assert_eq!(
        harness.state.calls[4].args,
        Value::record([
            ("controller", Value::Handle(h1)),
            ("backup", Value::Handle(h2)),
        ])
    );
}

fn table_methods() -> HandleMethods {
    HandleMethods::new([&ModuleSpec {
        name: "@acme/echo".into(),
        version: Version::new(1, 0),
        doc: String::new(),
        platforms: vec![],
        grants: vec![],
        ops: vec![
            ModuleOpSpec::new(1, "echo", OpMode::Sync),
            ModuleOpSpec::new(2, "sort", OpMode::Sync).receiver("table", "table"),
            ModuleOpSpec::new(3, "load", OpMode::Async).receiver("table", "table"),
            ModuleOpSpec::new(4, "count", OpMode::Stream(StreamMode::State))
                .receiver("table", "table"),
            ModuleOpSpec::new(5, "changes", OpMode::Stream(StreamMode::Ordered))
                .receiver("table", "table"),
        ],
        limits: ModuleLimits::default(),
    }])
}

#[test]
fn a_handle_offers_what_its_module_published_and_nothing_else() {
    let table = HandleRef {
        slot: 3,
        generation: 7,
        kind_hash: handle_kind_hash("@acme/echo", "table"),
    };
    let plain = HandleRef {
        slot: 4,
        generation: 7,
        kind_hash: handle_kind_hash("@acme/echo", "row"),
    };
    let mut harness = Harness::with_methods(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        table_methods(),
        Box::new(move |_, _, op, args, _| match (op, args) {
            (OpId(1), Value::Str(kind)) if kind == "table" => {
                Ok(ModuleCallOutcome::Ready(Value::Handle(table)))
            }
            (OpId(1), _) => Ok(ModuleCallOutcome::Ready(Value::Handle(plain))),
            (OpId(2), args) => Ok(ModuleCallOutcome::Ready(args)),
            (OpId(3), _) => Ok(ModuleCallOutcome::Pending(TaskId(31))),
            (OpId(4), _) => Ok(ModuleCallOutcome::Stream {
                id: StreamId(41),
                mode: StreamMode::State,
                initial: Some((1, Value::Number(5.0))),
            }),
            (OpId(5), _) => Ok(ModuleCallOutcome::Stream {
                id: StreamId(51),
                mode: StreamMode::Ordered,
                initial: None,
            }),
            _ => Err(HostError::new(FaultCode::Unavailable, "unsupported op")),
        }),
    );

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                local function refused(fn, part)
                    local ok, err = pcall(fn)
                    assert(not ok, part)
                    local text = if type(err) == "table" then err.message else tostring(err)
                    assert(string.find(text, part, 1, true), text)
                end
                return function()
                    local t, row = echo.echo("table"), echo.echo("row")

                    local args = table.freeze({ by = "due" })
                    local sent = t:sort(args)
                    assert(sent.by == "due" and sent.table == t)
                    assert(args.table == nil, "the caller's table is untouched")
                    assert(t:sort().table == t)
                    -- Every handle of the kind shares one function, and it takes any of them.
                    assert(t.sort == echo.echo("table").sort)

                    refused(function() return t.sort({ by = "due" }) end, "with a colon")
                    refused(function() return t:sort({ table = row }) end, "already takes `table`")
                    refused(function() return t:sort("due") end, "a table with names")

                    -- What isn't published stays as closed as before.
                    for _, name in { "slot", "generation", "kind_hash", "echo", "__index", "Sort" } do
                        refused(function() return t[name] end, "opaque")
                        refused(function() return row[name] end, "opaque")
                    end
                    refused(function() return row:sort() end, "opaque")
                    refused(function() return t[1] end, "opaque")
                    refused(function() t.sort = print end, "opaque")
                    refused(function() for _ in t do end end, "opaque")
                    refused(function() return tostring(t) end, "opaque")
                    refused(function() return #t end, "opaque")
                    assert(getmetatable(t) == false)
                    refused(function() return require("@perigee/methods") end, "private")

                    ui.spawn(function() ui.await(t:load({ page = 2 })) end)
                    local count = t:count()
                    t:changes(function() end)
                    t:changes({ since = 4 }, function() end, {})
                    return ui.Text({ text = function() return `count {count.value()}` end })
                end"#,
            )],
            &["@acme/echo"],
        )
        .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()));

    assert_eq!(harness.texts(), ["count 5"]);
    let on = |more: &[(&'static str, Value)]| {
        let handle = [("table", Value::Handle(table))];
        Value::Record(
            (handle.iter().chain(more))
                .map(|(name, value)| ((*name).to_owned(), value.clone()))
                .collect(),
        )
    };
    let calls: Vec<_> = (harness.state.calls.iter())
        .filter(|call| call.op != OpId(1))
        .map(|call| (call.module.as_str(), call.op.0, call.args.clone()))
        .collect();
    let module = "@acme/echo";
    assert_eq!(calls.len(), 6);
    for expected in [
        (module, 2, on(&[("by", Value::Str("due".into()))])),
        (module, 2, on(&[])),
        (module, 3, on(&[("page", Value::Number(2.0))])),
        (module, 4, on(&[])),
        (module, 5, on(&[])),
        (module, 5, on(&[("since", Value::Number(4.0))])),
    ] {
        assert!(calls.contains(&expected), "{expected:?} in {calls:?}");
    }
}

const CAMERA_MODULE: &str = r#"--!strict
local ui = require("@perigee/std")
return table.freeze({
    capture = function(): string
        return ui.call_sync("@app/camera", 1, {})
    end,
})"#;

#[test]
fn require_checks_module_access_denies_without_caching_and_enforces_revocation() {
    // 1. Top-level require when grant is missing fails with FaultCode::Denied.
    let mut harness = Harness::new(
        &[("@app/camera", CAMERA_MODULE)],
        &["@app/camera"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Str("photo".into())))),
    );
    harness
        .state
        .module_grants
        .insert("@app/camera".into(), "camera".into());

    let fault = harness
        .mount(
            &[(
                "main.luau",
                r#"local _ = require("@app/camera")
                return function() return require("@perigee/std").View({}) end"#,
            )],
            &["@app/camera"],
        )
        .expect_err("missing grant must deny require");
    assert_eq!(fault.fault.code, FaultCode::Denied);
    assert_eq!(fault.fault.phase, Phase::Setup);
    assert_eq!(
        harness.state.access_checks.borrow().as_slice(),
        ["@app/camera"]
    );

    // 2. Denied require inside Catch sees fault.code == "denied", does NOT cache the denial,
    // succeeds once the grant is granted, and enforces revocation dynamically afterward.
    let mut harness = Harness::new(
        &[("@app/camera", CAMERA_MODULE)],
        &["@app/camera"],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Str("photo".into())))),
    );
    harness
        .state
        .module_grants
        .insert("@app/camera".into(), "camera".into());

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                return function()
                    local status, set_status = ui.signal("init")
                    local cached_cam: any = nil
                    return ui.View({
                        ui.Catch({
                            render = function()
                                local _ = require("@app/camera")
                                return ui.Text({ text = "unreachable" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `catch:{fault.code}:{fault.phase}` })
                            end,
                        }),
                        ui.Text({ text = status }),
                        ui.Button({
                            label = "RequireAndCapture",
                            on_press = function()
                                local ok, cam = pcall(require, "@app/camera")
                                if not ok then
                                    set_status("require-denied")
                                    return
                                end
                                cached_cam = cam
                                set_status(cam.capture())
                            end,
                        }),
                        ui.Button({
                            label = "CallCached",
                            on_press = function()
                                local ok, res = pcall(function() return cached_cam.capture() end)
                                set_status(if ok then res else "call-denied")
                            end,
                        }),
                    })
                end"#,
            )],
            &["@app/camera"],
        )
        .expect("mount");

    assert_eq!(
        harness.texts(),
        [
            "catch:denied:setup",
            "init",
            "RequireAndCapture",
            "CallCached"
        ]
    );

    // Still ungranted: require fails and is NOT cached.
    harness.press("RequireAndCapture");
    assert_eq!(harness.texts()[1], "require-denied");

    // Grant camera: subsequent require now succeeds and captures!
    harness.state.grants.insert("camera".into());
    harness.press("RequireAndCapture");
    assert_eq!(harness.texts()[1], "photo");

    // Revoke camera: both re-requiring AND calling the previously cached module are denied!
    harness.state.grants.remove("camera");
    harness.press("RequireAndCapture");
    assert_eq!(harness.texts()[1], "require-denied");
    harness.press("CallCached");
    assert_eq!(harness.texts()[1], "call-denied");
}

#[test]
fn ui_has_grant_reads_host_grants_dynamically_and_validates_argument() {
    let mut harness = Harness::new(
        &[],
        &[],
        Box::new(|_, _, _, _, _| Ok(ModuleCallOutcome::Ready(Value::Null))),
    );
    harness.state.grants.insert("camera".into());

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local top_cam = ui.has_grant("camera")
                local top_loc = ui.has_grant("location")
                return function()
                    local status, set_status = ui.signal(`{top_cam},{top_loc}`)
                    return ui.View({
                        ui.Text({ text = status }),
                        ui.Button({
                            label = "Refresh",
                            on_press = function()
                                set_status(`{ui.has_grant("camera")},{ui.has_grant("location")}`)
                            end,
                        }),
                        ui.Catch({
                            render = function()
                                local _ = (ui.has_grant :: any)(123)
                                return ui.Text({ text = "bad" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `arg:{fault.code}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &[],
        )
        .expect("mount");

    assert_eq!(
        harness.texts(),
        ["true,false", "Refresh", "arg:invalid_argument"]
    );

    harness.state.grants.remove("camera");
    harness.state.grants.insert("location".into());
    harness.press("Refresh");
    assert_eq!(harness.texts()[0], "false,true");
}

// ---------------------------------------------------------------------------
// 8. Nested coroutine await thread identity & task self-cancellation
// ---------------------------------------------------------------------------

#[test]
fn nested_coroutine_await_checks_thread_identity_without_mutating_pending_on_caught_and_uncaught_exits()
 {
    let mut next_id = 1100u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, op, _, _| {
            assert_eq!(op, OpId(2));
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local caught_res, set_caught_res = ui.signal("pending")
                    local cancel_res, set_cancel_res = ui.signal("pending")
                    local preresolved_res, set_preresolved_res = ui.signal("pending")
                    local outer_res, set_outer_res = ui.signal("pending")

                    -- 1. Caught exit via ui.batch (owner.protect inner coroutine):
                    --    must reject await without mutating pending or outer task, so outer task
                    --    can still await the same pending handle afterward.
                    local p_caught = echo.fetch("caught")
                    ui.spawn(function()
                        local ok, err = pcall(function()
                            ui.batch(function()
                                ui.await(p_caught)
                            end)
                        end)
                        assert(not ok, "await inside ui.batch must fail")
                        assert(type(err) == "table" and err.code == "invalid_argument", tostring(err))
                        local val = ui.await(p_caught)
                        set_caught_res(val)
                    end)

                    -- 2. Caught exit via ui.untrack and raw coroutine.create, followed by manual
                    --    cancellation of the untouched pending handle: cancelling p2 must cancel
                    --    host task once WITHOUT killing the outer task.
                    local p_cancel = echo.fetch("cancel")
                    local p_follow = echo.fetch("follow")
                    local cancel_task_handle = ui.spawn(function()
                        local ok1, err1 = pcall(function()
                            ui.untrack(function()
                                ui.await(p_cancel)
                            end)
                        end)
                        assert(not ok1 and type(err1) == "table" and err1.code == "invalid_argument")

                        local inner = coroutine.create(function()
                            return ui.await(p_cancel)
                        end)
                        local ok2, err2 = coroutine.resume(inner)
                        assert(not ok2 and type(err2) == "table" and err2.code == "invalid_argument")
                        assert(coroutine.status(inner) == "dead")

                        -- Cancelling p_cancel must NOT kill this outer task because it never awaited p_cancel.
                        p_cancel.cancel()
                        set_cancel_res(ui.await(p_follow))
                    end)

                    -- 3. Caught exit on an already-resolved handle inside ui.batch must NOT
                    --    consume the pre-resolved handle.
                    local p_pre = echo.fetch("preresolved")
                    local p_gate = echo.fetch("gate")
                    ui.spawn(function()
                        local _ = ui.await(p_gate)
                        local ok, err = pcall(function()
                            ui.batch(function()
                                ui.await(p_pre)
                            end)
                        end)
                        assert(not ok and type(err) == "table" and err.code == "invalid_argument")
                        set_preresolved_res(ui.await(p_pre))
                    end)

                    -- 4. Uncaught exit inside Catch:
                    --    (a) pending created inside Catch is cancelled once when Catch disposes;
                    --    (b) pending created in outer scope is NOT mutated by the inner failing await,
                    --        so the outer scope can still await it afterward!
                    local p_outer = echo.fetch("outer")
                    ui.spawn(function()
                        set_outer_res(ui.await(p_outer))
                    end)

                    return ui.View({
                        ui.Text({ text = function() return `caught:{caught_res()}` end }),
                        ui.Text({ text = function() return `cancel:{cancel_res()}:{cancel_task_handle.done()}` end }),
                        ui.Text({ text = function() return `pre:{preresolved_res()}` end }),
                        ui.Text({ text = function() return `outer:{outer_res()}` end }),
                        ui.Catch({
                            render = function()
                                local p_inner = echo.fetch("inner")
                                ui.spawn(function()
                                    ui.batch(function()
                                        ui.await(p_inner)
                                    end)
                                end)
                                return ui.Text({ text = "inner-alive" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `uncaught-inner:{fault.code}:{fault.phase}` })
                            end,
                        }),
                        ui.Catch({
                            render = function()
                                ui.spawn(function()
                                    ui.batch(function()
                                        ui.await(p_outer)
                                    end)
                                end)
                                return ui.Text({ text = "outer-ref-alive" })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `uncaught-outer:{fault.code}:{fault.phase}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    // Task IDs created in order:
    // 1101 = p_caught
    // 1102 = p_cancel (cancelled manually during mount)
    // 1103 = p_follow
    // 1104 = p_pre
    // 1105 = p_gate
    // 1106 = p_outer
    // 1107 = p_inner (cancelled when Catch disposes inner scope on uncaught exit)
    assert_eq!(harness.state.calls.len(), 7);
    assert_eq!(
        harness.state.cancelled_tasks,
        [TaskId(1102), TaskId(1107)],
        "p_cancel and p_inner must each be cancelled once; p_outer must NOT be cancelled"
    );
    assert_eq!(
        harness.texts(),
        [
            "caught:pending",
            "cancel:pending:false",
            "pre:pending",
            "outer:pending",
            "uncaught-inner:invalid_argument:task",
            "uncaught-outer:invalid_argument:task",
        ]
    );

    let owner = harness.state.calls[0].owner;
    // Resolve p_caught, p_follow, p_pre (before p_gate!), p_gate, and p_outer.
    harness
        .resolve_task(TaskId(1101), owner, Ok(Value::Str("ok-caught".into())))
        .expect("resolve p_caught");
    harness
        .resolve_task(TaskId(1103), owner, Ok(Value::Str("ok-follow".into())))
        .expect("resolve p_follow");
    harness
        .resolve_task(TaskId(1104), owner, Ok(Value::Str("ok-pre".into())))
        .expect("resolve p_pre before gate");
    harness
        .resolve_task(TaskId(1105), owner, Ok(Value::Str("go".into())))
        .expect("resolve p_gate");
    harness
        .resolve_task(TaskId(1106), owner, Ok(Value::Str("ok-outer".into())))
        .expect("resolve p_outer");

    assert_eq!(
        harness.texts(),
        [
            "caught:ok-caught",
            "cancel:ok-follow:true",
            "pre:ok-pre",
            "outer:ok-outer",
            "uncaught-inner:invalid_argument:task",
            "uncaught-outer:invalid_argument:task",
        ]
    );
}

#[test]
fn self_cancelling_task_rejects_later_await_and_closes_suspended_yield() {
    let mut next_id = 1200u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_, _, _, _, _| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local status, set_status = ui.signal("init")
                    local survivor, set_survivor = ui.signal("waiting")
                    local p1 = echo.fetch("first")
                    local p2 = echo.fetch("second")
                    local p3 = echo.fetch("third")

                    local h1: ui.TaskHandle
                    h1 = ui.spawn(function()
                        local _ = ui.await(p1)
                        h1.cancel()
                        local ok, err = pcall(ui.await, p2)
                        assert(not ok and type(err) == "table" and err.code == "cancelled")
                        set_status("self-cancel-await-rejected")
                    end)

                    -- Because h1's await(p2) was rejected without mutating p2, another task can await p2.
                    ui.spawn(function()
                        set_survivor(ui.await(p2))
                    end)

                    local h2: ui.TaskHandle
                    h2 = ui.spawn(function()
                        local _ = ui.await(p3)
                        h2.cancel()
                        -- Even a raw yield after self-cancellation must close cleanly without faulting Catch.
                        coroutine.yield("ignored-after-cancel")
                    end)

                    local pure_cancel = ui.computed(function()
                        h1.cancel()
                        return "never"
                    end)

                    return ui.View({
                        ui.Text({ text = status }),
                        ui.Text({ text = survivor }),
                        ui.Catch({
                            render = function()
                                return ui.Text({ text = pure_cancel })
                            end,
                            fallback = function(fault)
                                return ui.Text({ text = `pure:{fault.code}` })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    let owner = harness.state.calls[0].owner;
    harness
        .resolve_task(TaskId(1201), owner, Ok(Value::Str("step1".into())))
        .expect("resolve p1");
    harness
        .resolve_task(TaskId(1202), owner, Ok(Value::Str("p2-live".into())))
        .expect("resolve p2");
    harness
        .resolve_task(TaskId(1203), owner, Ok(Value::Str("step3".into())))
        .expect("resolve p3");

    assert_eq!(
        harness.texts(),
        [
            "self-cancel-await-rejected",
            "p2-live",
            "pure:invalid_argument"
        ]
    );
}

#[test]
fn spawn_root_and_captured_scope_survive_branch_unmount_while_default_warns_in_debug() {
    let mut next_id = 1300u64;
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(move |_owner, _module, _op, _args, _timeout| {
            next_id += 1;
            Ok(ModuleCallOutcome::Pending(TaskId(next_id)))
        }),
    );

    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local root_scope = ui.current_scope()
                    local busy_root, set_busy_root = ui.signal(false)
                    local done_root, set_done_root = ui.signal("idle")
                    local busy_cap, set_busy_cap = ui.signal(false)
                    local done_cap, set_done_cap = ui.signal("idle")
                    local busy_def, set_busy_def = ui.signal(false)
                    local done_def, set_done_def = ui.signal("idle")

                    return ui.View({
                        ui.Text({ text = function() return `root={done_root()}|cap={done_cap()}|def={done_def()}` end }),
                        ui.Show({
                            when = function() return not busy_root() end,
                            render = function()
                                return ui.Button({
                                    label = "GoRoot",
                                    on_press = function()
                                        set_busy_root(true)
                                        ui.spawn(function()
                                            set_done_root(ui.await(echo.fetch({})))
                                            set_busy_root(false)
                                        end, { scope = "root" })
                                    end,
                                })
                            end,
                        }),
                        ui.Show({
                            when = function() return not busy_cap() end,
                            render = function()
                                return ui.Button({
                                    label = "GoCap",
                                    on_press = function()
                                        set_busy_cap(true)
                                        ui.spawn_in(root_scope, function()
                                            set_done_cap(ui.await(echo.fetch({})))
                                            set_busy_cap(false)
                                        end)
                                    end,
                                })
                            end,
                        }),
                        ui.Show({
                            when = function() return not busy_def() end,
                            render = function()
                                return ui.Button({
                                    label = "GoDef",
                                    on_press = function()
                                        set_busy_def(true)
                                        ui.spawn(function()
                                            set_done_def(ui.await(echo.fetch({})))
                                            set_busy_def(false)
                                        end)
                                    end,
                                })
                            end,
                        }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount");

    harness.press("GoRoot");
    harness.press("GoCap");
    harness.press("GoDef");

    // GoDef's branch-scoped task (1303) was cancelled on branch unmount; GoRoot (1301) and GoCap (1302) survive.
    assert_eq!(harness.state.cancelled_tasks, [TaskId(1303)]);
    let root_owner = harness.state.calls[0].owner;
    let cap_owner = harness.state.calls[1].owner;
    let def_owner = harness.state.calls[2].owner;

    harness
        .resolve_task(TaskId(1301), root_owner, Ok(Value::Str("ok".into())))
        .expect("resolve root");
    harness
        .resolve_task(TaskId(1302), cap_owner, Ok(Value::Str("ok".into())))
        .expect("resolve cap");
    harness
        .resolve_task(TaskId(1303), def_owner, Ok(Value::Str("stale".into())))
        .expect("ignore cancelled def");

    let summary = harness
        .texts()
        .into_iter()
        .find(|t| t.starts_with("root="))
        .expect("summary text");
    assert_eq!(summary, "root=ok|cap=ok|def=idle");
    assert!(
        harness
            .state
            .warnings
            .iter()
            .any(|w| w.contains("cancelled while awaiting because its owning branch unmounted")),
        "expected debug warning when branch-scoped task is cancelled while awaiting; got: {:?}",
        harness.state.warnings
    );
}

#[test]
fn sync_native_module_call_succeeds_inside_getter_and_computed() {
    let mut harness = Harness::new(
        &[("@acme/echo", ECHO_MODULE)],
        &["@acme/echo"],
        Box::new(|_, _, _, args, _| match args {
            Value::Str(s) => Ok(ModuleCallOutcome::Ready(Value::Str(format!("sync:{s}")))),
            other => Ok(ModuleCallOutcome::Ready(other)),
        }),
    );
    harness
        .mount(
            &[(
                "main.luau",
                r#"local ui = require("@perigee/std")
                local echo = require("@acme/echo")
                return function()
                    local tag, set_tag = ui.signal("alpha")
                    local derived = ui.computed(function()
                        return echo.echo("c-" .. tag())
                    end)
                    return ui.View({
                        ui.Text({ text = function() return echo.echo(tag()) end }),
                        ui.Text({ text = derived }),
                        ui.Button({ label = "Next", on_press = function() set_tag("beta") end }),
                    })
                end"#,
            )],
            &["@acme/echo"],
        )
        .expect("mount with call_sync in getter and computed");

    assert!(harness.texts().contains(&"sync:alpha".to_owned()));
    assert!(harness.texts().contains(&"sync:c-alpha".to_owned()));
    harness.press("Next");
    assert!(harness.texts().contains(&"sync:beta".to_owned()));
    assert!(harness.texts().contains(&"sync:c-beta".to_owned()));
}
