//! What a pack can reach and break, through the public factory.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread;

use perigee_luau::LuauFactory;
use perigee_sdk::Scripts;
use perigee_sdk::limits::Pool;
use perigee_test::{ManualClock, RecordingHost};
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::schema::{
    A11yRole, A11ySpec, ChildRule, ComponentSpec, ComponentTable, Kind, Measure, Platform,
    PropSpec, Version,
};
use perigee_types::{Clock, HandleRef, NodeId, PropId, Value};
use perigee_vm::{ScriptInput, ScriptVm, VmConfig, VmFactory, VmFault};

const HEAP: usize = 8 << 20;
const EMPTY: &str = "return function() return require('@perigee/std').View({}) end";

struct Setup {
    pool: Pool,
    heap: usize,
    clock: Arc<dyn Clock>,
    scripts: Scripts,
}

impl Default for Setup {
    fn default() -> Self {
        let builtins = perigee_builtins::components::SCRIPT.into();
        Self {
            pool: Pool::new(4 * HEAP),
            heap: HEAP,
            clock: Arc::new(ManualClock::ticking(1)),
            scripts: BTreeMap::from([("@perigee/builtins".to_owned(), builtins)]),
        }
    }
}

fn components() -> Arc<ComponentTable> {
    let components = perigee_builtins::components::components();
    Arc::new(ComponentTable::new(components).expect("unique names"))
}

impl Setup {
    fn create(&self) -> Result<Box<dyn ScriptVm>, VmFault> {
        self.create_with(&LuauFactory::new())
    }

    fn create_with(&self, factory: &LuauFactory) -> Result<Box<dyn ScriptVm>, VmFault> {
        factory.create(VmConfig {
            heap: self.pool.reserve(self.heap).expect("room for the heap"),
            turn_ms: 10_000,
            turn_elapsed_ms: 10_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: self.clock.clone(),
            components: components(),
            scripts: Arc::new(self.scripts.clone()),
            methods: Arc::default(),
            debug: true,
        })
    }
}

fn program(files: &[(&str, &str)]) -> Program {
    let sources = files.iter();
    Program {
        pack: "test".into(),
        entry: "main.luau".into(),
        sources: sources
            .map(|(path, source)| ((*path).to_owned(), (*source).into()))
            .collect(),
        ..Program::default()
    }
}

fn mount(files: &[(&str, &str)]) -> Result<Box<dyn ScriptVm>, VmFault> {
    let mut vm = Setup::default().create()?;
    vm.mount(&program(files), &mut RecordingHost::default())?;
    Ok(vm)
}

/// The message of the fault that ends the mount.
fn refused(files: &[(&str, &str)]) -> String {
    let fault = mount(files).err().expect("a fault");
    assert_eq!(fault.fault.code, FaultCode::Script);
    assert_eq!(fault.fault.phase, Phase::Setup);
    assert_eq!(fault.fault.incident, fault.diagnostic.incident);
    fault.diagnostic.message().to_owned()
}

const DATA: ScriptInput = ScriptInput::Data(Value::Null);

#[test]
fn modules_load_lazily_and_once() {
    let main = "
        local a, b = require('./screens/home'), require('./count')
        assert(b.add() == 2, 'the same copy')
        assert(not pcall(function() a.extra = 1 end), 'frozen')
        return function() assert(require('./late') == 'late') return require('@perigee/std').View({}) end";
    mount(&[
        ("main.luau", main),
        (
            "screens/home.luau",
            "require('../count').add() return { own = require('./own') }",
        ),
        ("screens/own.luau", "return 1"),
        (
            "count.luau",
            "local n = 0 return { add = function() n += 1 return n end }",
        ),
        ("late.luau", "return 'late'"),
        ("unused.luau", "error('nothing asked for this')"),
        ("broken.luau", "this isn't Luau"),
    ])
    .expect("a mount");
}

#[test]
fn imports_find_only_what_is_offered() {
    for (name, why) in [
        ("@perigee/ui", "private"),
        ("@perigee/init", "private"),
        ("@acme/map", "doesn't have it"),
        ("@files/secret", "doesn't have it"),
        ("./missing", "no such file"),
        ("card", "starts with"),
        ("/etc/hosts", "starts with"),
        ("../outside", "stays in its pack"),
        ("./a/../../outside", "stays in its pack"),
        ("./", "stays in its pack"),
        ("./card.luau", "no such file"),
    ] {
        let main = format!("require({name:?})");
        let message = refused(&[
            ("main.luau", &main),
            ("card.luau", "return 1"),
            (".luaurc", "{\"aliases\": {\"files\": \"/\"}}"),
            ("secret.luau", "return 1"),
        ]);
        assert!(message.contains(why), "{name}: {message}");
        assert!(message.contains("main.luau:1"), "{name}: {message}");
    }
}

#[test]
fn packs_can_not_shadow_the_engine() {
    let fake = "return { fake = true }";
    let main = "
        assert(require('@perigee/component').fake == nil)
        return function() return require('@perigee/std').View({}) end";
    mount(&[
        ("main.luau", main),
        ("@perigee/component.luau", fake),
        ("@perigee/ui.luau", fake),
    ])
    .expect("the real module");

    let mut setup = Setup::default();
    setup.scripts.insert("@perigee/std".into(), fake.into());
    let fault = setup.create().err().expect("a plugin can't take the name");
    assert!(fault.diagnostic.message().contains("@perigee/std"));
}

#[test]
fn broken_modules_name_their_line() {
    let main = "\nreturn require('./screens/home')";
    let message = refused(&[
        ("main.luau", main),
        ("screens/home.luau", "local a = nil\n\nreturn a.b"),
    ]);
    assert!(message.contains("screens/home.luau:3"), "{message}");
    let message = refused(&[("main.luau", main), ("screens/home.luau", "\nlocal =")]);
    assert!(message.contains("screens/home.luau:2"), "{message}");
    let message = refused(&[("main.luau", main), ("screens/home.luau", "local a = 1")]);
    assert!(message.contains("returns nothing"), "{message}");
    let message = refused(&[
        ("main.luau", main),
        ("screens/home.luau", "require('../main')"),
    ]);
    assert!(message.contains("main.luau imports itself"), "{message}");
    let message = refused(&[("main.luau", "return {}")]);
    assert!(message.contains("setup function"), "{message}");
    let message = refused(&[("main.luau", "count = 1 return function() end")]);
    assert!(message.contains("main.luau:1"), "{message}");
}

#[test]
fn a_failed_module_can_be_tried_again() {
    let main = "
        local ok = pcall(function() return require('./flaky') end)
        assert(not ok)
        require('./switch').on = true";
    // `switch` is frozen too, so the only state that can change is behind a function.
    let message = refused(&[
        ("main.luau", main),
        ("switch.luau", "return { on = false }"),
        ("flaky.luau", "assert(require('./switch').on) return 'fine'"),
    ]);
    assert!(message.contains("readonly"), "{message}");

    let main = "
        local switch = require('./switch')
        assert(not pcall(function() return require('./flaky') end))
        switch.set()
        assert(require('./flaky') == 'fine')
        return function() return require('@perigee/std').View({}) end";
    mount(&[
        ("main.luau", main),
        (
            "switch.luau",
            "local on = false return { set = function() on = true end, get = function() return on end }",
        ),
        (
            "flaky.luau",
            "assert(require('./switch').get()) return 'fine'",
        ),
    ])
    .expect("the second try works");
}

#[test]
fn bytecode_is_refused() {
    // Compiled Luau starts with its format version.
    let message = refused(&[("main.luau", "\u{6}\u{3}\0\0\0")]);
    assert!(message.contains("binary chunk"), "{message}");
}

#[test]
fn contexts_share_nothing() {
    let setup = Setup::default();
    let mut host = RecordingHost::default();
    let shared = |text: &str| {
        program(&[
            (
                "main.luau",
                "local shared = require('./shared') return function() shared() return require('@perigee/std').View({}) end",
            ),
            ("shared.luau", text),
        ])
    };
    let mut one = setup.create().expect("one");
    let mut two = setup.create().expect("two");
    let mut three = setup.create().expect("three");
    one.mount(&shared("return function() end"), &mut host)
        .expect("one works");
    // The same path with other content.
    let fault = two.mount(&shared("return function() error('broken') end"), &mut host);
    let fault = fault.expect_err("two is broken");
    assert!(fault.diagnostic.message().contains("shared.luau:1: broken"));
    two.dispose(&mut host);
    drop(two);
    one.dispatch(&DATA, &mut host).expect("one still works");
    three
        .mount(&shared("return function() end"), &mut host)
        .expect("three starts after it");
    assert_eq!(setup.pool.used(), 2 * HEAP);
    drop((one, three));
    assert_eq!(setup.pool.used(), 0);
}

#[test]
fn breaches_retire_the_context_for_good() {
    for (source, code) in [
        (
            "pcall(table.create, 40000000, 1) return function() end",
            FaultCode::Limit,
        ),
        (
            "return function() pcall(function() while true do end end) end",
            FaultCode::Deadline,
        ),
    ] {
        let setup = Setup::default();
        let mut host = RecordingHost::default();
        let mut vm = setup.create().expect("a context");
        let fault = vm.mount(&program(&[("main.luau", source)]), &mut host);
        let fault = fault.expect_err("it claimed success");
        assert_eq!(fault.fault.code, code);
        let press = ScriptInput::Event {
            node: NodeId(1),
            event: perigee_types::EventId(1),
            payload: Value::Null,
        };
        assert_eq!(vm.dispatch(&press, &mut host), Err(fault.clone()));
        assert_eq!(
            vm.mount(&program(&[]), &mut host),
            Err(fault),
            "no second chance"
        );
        vm.dispose(&mut host);
        assert_eq!(host.changes, []);
        drop(vm);
        assert_eq!(setup.pool.used(), 0);
    }
}

#[test]
fn a_failed_creation_returns_its_memory_once() {
    let setup = Setup {
        heap: 64 << 10,
        ..Setup::default()
    };
    let other = setup.pool.reserve(5).expect("room");
    let fault = setup.create().err().expect("too small for any context");
    assert_eq!(fault.fault.code, FaultCode::Limit);
    assert_eq!(setup.pool.used(), 5);
    drop(other);
    assert_eq!(setup.pool.used(), 0);
}

#[test]
fn a_context_mounts_once() {
    let mut vm = mount(&[("main.luau", EMPTY)]).expect("a mount");
    let again = program(&[("main.luau", EMPTY)]);
    let fault = vm.mount(&again, &mut RecordingHost::default());
    let fault = fault.expect_err("a remount needs a new context");
    assert_eq!(fault.fault.code, FaultCode::Internal);
}

/// Notes which threads look at it and when it goes.
struct Watched(ManualClock, thread::ThreadId);

impl Clock for Watched {
    fn monotonic_ms(&self) -> u64 {
        assert_eq!(thread::current().id(), self.1);
        self.0.monotonic_ms()
    }

    fn thread_cpu_ms(&self) -> u64 {
        assert_eq!(thread::current().id(), self.1);
        self.0.thread_cpu_ms()
    }

    fn wall_ms(&self) -> i64 {
        self.0.wall_ms()
    }
}

impl Drop for Watched {
    fn drop(&mut self) {
        assert_eq!(thread::current().id(), self.1);
    }
}

#[test]
fn the_factory_works_on_another_thread() {
    let factory: Arc<dyn VmFactory> = Arc::new(LuauFactory::new());
    let pool = Pool::new(HEAP);
    let engine = {
        let pool = pool.clone();
        thread::spawn(move || {
            let mut host = RecordingHost::default();
            let good = program(&[("main.luau", EMPTY)]);
            let bad = program(&[("main.luau", "return nil")]);
            for (heap, program) in [
                (HEAP, &good),
                (64 << 10, &good),
                (HEAP, &bad),
                (HEAP, &good),
            ] {
                let made = factory.create(VmConfig {
                    heap: pool.reserve(heap).expect("the last one is gone"),
                    turn_ms: 1_000_000,
                    turn_elapsed_ms: 1_000_000,
                    first_turn_ms: None,
                    first_turn_elapsed_ms: None,
                    clock: Arc::new(Watched(ManualClock::new(), thread::current().id())),
                    components: components(),
                    scripts: Arc::new(Setup::default().scripts),
                    methods: Arc::default(),
                    debug: false,
                });
                let Ok(mut vm) = made else {
                    assert_eq!(heap, 64 << 10);
                    continue;
                };
                assert!(vm.heap_bytes() > 0 && vm.heap_bytes() < HEAP);
                let mounted = vm.mount(program, &mut host).is_ok();
                assert_eq!(mounted, program == &good);
                assert_eq!(vm.dispatch(&DATA, &mut host).is_ok(), mounted);
                vm.dispose(&mut host);
            }
        })
    };
    engine.join().expect("everything stayed on that thread");
    assert_eq!(pool.used(), 0);
}

#[test]
fn scripts_from_another_descriptor_are_refused() {
    let mut setup = Setup::default();
    let script = &setup.scripts["@perigee/builtins"];
    let old = script.replace("fingerprint = \"", "fingerprint = \"0");
    (setup.scripts).insert("@perigee/builtins".into(), old.as_str().into());
    let mut vm = setup.create().expect("nothing uses it yet");
    let fault = vm.mount(
        &program(&[("main.luau", EMPTY)]),
        &mut RecordingHost::default(),
    );
    let fault = fault.expect_err("they disagree");
    let message = fault.diagnostic.message();
    assert!(
        message.contains("another version of its descriptor"),
        "{message}"
    );
}

#[test]
fn prop_dag_and_non_finite_numbers_are_refused() {
    let dag = "local ui = require('@perigee/std')
        return function()
            local t = { 1, 2 }
            for _ = 1, 15 do
                t = { t, t }
            end
            return ui.Text({ text = t })
        end";
    let fault = mount(&[("main.luau", dag)]).err().expect("DAG refused");
    assert_eq!(fault.fault.code, FaultCode::InvalidProp);
    assert!(
        fault.diagnostic.message().contains("too many entries"),
        "{}",
        fault.diagnostic.message()
    );

    for expr in ["0 / 0", "math.huge", "-math.huge"] {
        let source = format!(
            "local ui = require('@perigee/std')
             return function()
                 return ui.View({{ style = {{ width = {expr} }} }})
             end"
        );
        let fault = mount(&[("main.luau", &source)])
            .err()
            .expect("non-finite refused");
        assert_eq!(fault.fault.code, FaultCode::InvalidProp);
        assert!(
            fault.diagnostic.message().contains("finite"),
            "{expr}: {}",
            fault.diagnostic.message()
        );
    }
}

#[test]
fn sealed_handle_is_opaque_in_sandbox_dedups_in_signals_and_passes_to_host_set() {
    let mut specs = perigee_builtins::components::components();
    specs.push(ComponentSpec {
        name: "@test/surface".into(),
        version: Version::new(1, 0),
        fingerprint: 0x1122_3344_5566_7788,
        groups: vec![],
        props: vec![PropSpec::new(
            1,
            "controller",
            Kind::Handle {
                provider: "@test/cam".into(),
                resource: "controller".into(),
            },
        )],
        events: vec![],
        children: ChildRule::None,
        measure: Measure::Container,
        a11y: A11ySpec {
            role: A11yRole::None,
            name_from: None,
        },
        platforms: vec![Platform::Android, Platform::Ios],
        behaviors: vec![],
        variants: None,
        grants: vec![],
    });
    let table = Arc::new(ComponentTable::new(specs).expect("unique component names"));
    let surface_script = r#"--!strict
local component = require("@perigee/component")
return table.freeze({
    Surface = component.define({
        name = "@test/surface",
        fingerprint = "1122334455667788",
        children = "none",
        props = { controller = { 1 } },
        required = {},
        style = {},
        a11y = {},
        events = {},
    }),
})"#;

    let mut setup = Setup::default();
    setup
        .scripts
        .insert("@test/surface".into(), surface_script.into());
    let mut vm = LuauFactory::new()
        .create(VmConfig {
            heap: setup.pool.reserve(setup.heap).expect("room"),
            turn_ms: 10_000,
            turn_elapsed_ms: 10_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: setup.clock.clone(),
            components: table,
            scripts: Arc::new(setup.scripts.clone()),
            methods: Arc::default(),
            debug: true,
        })
        .expect("vm");

    let h1 = HandleRef {
        slot: 5,
        generation: 11,
        kind_hash: 0xfeed_face_cafe_babe,
    };
    let h2 = HandleRef {
        slot: 6,
        generation: 12,
        kind_hash: 0xfeed_face_cafe_babe,
    };

    let main = r#"
        local ui = require("@perigee/std")
        local surface = require("@test/surface")
        return function(input)
            local runs, set_runs = ui.signal(0)
            local h = ui.untrack(input)
            assert(type(h) == "userdata")
            assert(h == h)
            assert(getmetatable(h) == false)

            local forbidden = {
                function() return h.slot end,
                function() return h["slot"] end,
                function() return h.generation end,
                function() return h.kind_hash end,
                function() h.slot = 1 end,
                function() return h .. "x" end,
                function() return "x" .. h end,
                function() return tostring(h) end,
                function() return `{h}` end,
                function() return #h end,
                function() return h() end,
                function() return pairs(h) end,
                function() for _ in h do end end,
                function() return h < h end,
                function() return h <= h end,
                function() return setmetatable(h, {}) end,
            }
            for i, fn in forbidden do
                local ok = pcall(fn)
                assert(not ok, `forbidden op {i} should fail on opaque handle`)
            end

            ui.effect(function()
                local _ = input()
                set_runs(ui.untrack(runs) + 1)
            end)

            return ui.View({
                surface.Surface({ controller = h }),
                surface.Surface({ controller = input }),
                ui.Text({ text = function() return `runs={runs()}` end }),
                ui.Catch({
                    render = function()
                        error(h)
                    end,
                    fallback = function(fault)
                        return ui.Text({ text = `caught:{fault.code}` })
                    end,
                }),
            })
        end
    "#;

    let mut host = RecordingHost::default();
    vm.dispatch(&ScriptInput::Data(Value::Handle(h1)), &mut host)
        .expect("initial handle data");
    vm.mount(&program(&[("main.luau", main)]), &mut host)
        .expect("mount with opaque handle");

    // Both static and reactive Surface props delivered exact Value::Handle(h1) to Host::set.
    let handle_sets: Vec<_> = host
        .changes
        .iter()
        .filter_map(|c| match c {
            perigee_test::Change::Set(_, prop, Value::Handle(href)) if *prop == PropId(1) => {
                Some(*href)
            }
            _ => None,
        })
        .collect();
    assert_eq!(handle_sets, [h1, h1]);

    // Catch contained `error(h)` cleanly without crashing `to_failure`.
    assert!(
        host.changes.iter().any(|c| matches!(
            c,
            perigee_test::Change::Set(_, _, Value::Str(s)) if s == "caught:script"
        )),
        "Catch fallback should see script fault when handle is thrown"
    );

    // Sending a fresh userdata wrapping the SAME HandleRef must deduplicate in the signal
    // (no new Host::set for controller, effect count stays 1).
    host.changes.clear();
    vm.dispatch(&ScriptInput::Data(Value::Handle(h1)), &mut host)
        .expect("same handle dedups");
    assert!(
        host.changes.is_empty(),
        "identical HandleRef should dedup in signal: {:?}",
        host.changes
    );

    // Sending a DIFFERENT HandleRef updates the reactive prop and reruns the effect.
    vm.dispatch(&ScriptInput::Data(Value::Handle(h2)), &mut host)
        .expect("new handle updates");
    assert!(
        host.changes.iter().any(|c| matches!(
            c,
            perigee_test::Change::Set(_, prop, Value::Handle(href))
                if *prop == PropId(1) && *href == h2
        )),
        "reactive handle prop should receive h2: {:?}",
        host.changes
    );
    assert!(
        host.changes.iter().any(|c| matches!(
            c,
            perigee_test::Change::Set(_, _, Value::Str(s)) if s == "runs=2"
        )),
        "effect should rerun once for h2: {:?}",
        host.changes
    );
}

#[test]
fn cross_pack_identity_survives_precompilation_and_relative_imports() {
    let mut app = program(&[
        (
            "main.luau",
            r#"--!strict
local ui = require("@perigee/std")
local a = require("@mod-a")
assert(a == require("@mod-a/main"))
assert(a == require("@mod-b/lib"))
assert(a.value == 42 and require("./mod-b/lib") == 1)
return function() return ui.View({}) end"#,
        ),
        ("mod-b/lib.luau", "return 1"),
    ]);
    app.pack_entries.insert("mod-a".into(), "main.luau".into());
    app.extra_packs.insert(
        "mod-a".into(),
        [("main.luau".into(), "return require('@mod-b/lib')".into())].into(),
    );
    app.extra_packs.insert(
        "mod-b".into(),
        [
            (
                "lib.luau".into(),
                "--!native\nreturn {value=require('./value')}".into(),
            ),
            ("value.luau".into(), "return 42".into()),
        ]
        .into(),
    );
    for compiled in [false, true] {
        if compiled {
            assert_eq!(perigee_luau::prepare_program_bytecode(&mut app), 5);
            assert_eq!(perigee_luau::prepare_program_bytecode(&mut app), 0);
        }
        Setup::default()
            .create()
            .unwrap()
            .mount(&app, &mut RecordingHost::default())
            .unwrap();
    }
}

#[test]
fn dependencies_cannot_escape_or_resolve_missing_sources() {
    for name in [
        "@missing/foo",
        "@mod-b/missing",
        "@mod-b/../private",
        "@mod-b//private",
        "../private",
        "@perigee/ui",
        "@mod-b/loop",
    ] {
        let mut app = program(&[
            ("main.luau", "return require('@mod-b/loop')"),
            ("private.luau", EMPTY),
        ]);
        app.extra_packs.insert(
            "mod-b".into(),
            [(
                "loop.luau".into(),
                format!("return require('{name}')").into(),
            )]
            .into(),
        );
        let err = Setup::default()
            .create()
            .unwrap()
            .mount(&app, &mut RecordingHost::default())
            .unwrap_err();
        assert!(
            err.diagnostic.message().contains("import"),
            "{name}: {err:?}"
        );
    }
}

/// Whether a module was compiled ahead, on demand or by the context alone, scripts can't tell.
#[test]
fn shared_code_behaves_like_the_source() {
    let good = "return function() assert(require('./late') == 7) return require('@perigee/std').View({}) end";
    let missing = "local a = nil\n\nreturn a.missing";
    let cases = [
        (good, "return 7", None),
        (missing, "", Some("main.luau:3")),
        ("return 1 +", "", Some("main.luau:1")),
        (
            "return require('./late')",
            "\nreturn return",
            Some("late.luau:2"),
        ),
    ];
    for (main, late, error) in cases {
        let loose = program(&[("main.luau", main), ("late.luau", late)]);
        let bundled = Program {
            bundle: Some(perigee_types::pack::Hash([1; 32])),
            ..loose.clone()
        };
        let mut messages = Vec::new();
        for (program, ahead) in [(&loose, false), (&bundled, false), (&bundled, true)] {
            let factory = LuauFactory::new();
            let work = factory.prepare_program(program);
            assert_eq!(work.is_some(), program.bundle.is_some());
            if let (Some(work), true) = (work, ahead) {
                work(&Default::default());
            }
            for _ in 0..2 {
                let mut vm = Setup::default().create_with(&factory).unwrap();
                let result = vm.mount(program, &mut RecordingHost::default());
                messages.push(result.err().map(|it| it.diagnostic.message().to_owned()));
            }
        }
        assert!(messages.iter().all(|it| *it == messages[0]), "{messages:?}");
        match error {
            None => assert_eq!(messages[0], None),
            Some(part) => assert!(messages[0].as_ref().unwrap().contains(part), "{messages:?}"),
        }
    }
}
