//! A real context over a real tree, one turn at a time.

#![allow(dead_code)]

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Arc;

use perigee_builtins::components::{button, text};
use perigee_luau::LuauFactory;
use perigee_sdk::Interests;
use perigee_sdk::limits::Pool;
use perigee_test::{ManualClock, Mirror};
use perigee_types::error::{Diagnostic, FaultCode};
use perigee_types::pack::Program;
use perigee_types::schema::ComponentTable;
use perigee_types::wire::{Changes, NodeRecord, Op};
use perigee_types::{
    ComponentId, EventId, EventSet, Fault, NodeId, OwnerId, PropId, PropValue, TaskId, Value,
};
use perigee_ui::{Tree, Txn, UiFault, UiLimits};
use perigee_vm::{
    Host, HostError, ScriptInput, ScriptSpan, ScriptVm, VmConfig, VmFactory, VmFault,
};

pub struct Screen {
    vm: Box<dyn ScriptVm>,
    pub tree: Tree,
    mirror: Mirror,
    notes: Notes,
    grants: Vec<String>,
}

#[derive(Default)]
pub struct Notes {
    pub reports: Vec<(Fault, Diagnostic)>,
    pub warnings: Vec<String>,
    pub again: bool,
    pub spans: Vec<ScriptSpan>,
    timers: Timers,
    /// Each look at the clock takes a microsecond.
    looks: Cell<u64>,
}

/// Time since the mount. It stands still until [`Screen::advance`].
#[derive(Default)]
struct Timers {
    now_ms: u64,
    last: u64,
    /// By when they are due, then by their number.
    waiting: BTreeMap<(u64, u64), OwnerId>,
    refused: bool,
}

struct Turn<'a, 'b> {
    txn: &'a mut Txn<'b>,
    notes: &'a mut Notes,
    grants: &'a [String],
}

fn refused<T>(result: Result<T, UiFault>) -> Result<T, HostError> {
    result.map_err(|fault| HostError::new(fault.code, fault.message))
}

impl Host for Turn<'_, '_> {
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
        self.notes.reports.push((fault, diagnostic));
    }
    fn warn(&mut self, message: &str) {
        self.notes.warnings.push(message.to_owned());
    }
    fn request_turn(&mut self) {
        self.notes.again = true;
    }
    fn schedule_timer(
        &mut self,
        owner: OwnerId,
        delay_ms: u64,
        _: bool,
    ) -> Result<TaskId, HostError> {
        let timers = &mut self.notes.timers;
        if timers.refused {
            return Err(HostError::new(FaultCode::Limit, "no timer is free"));
        }
        timers.last += 1;
        let due = timers.now_ms + delay_ms;
        timers.waiting.insert((due, timers.last), owner);
        Ok(TaskId(timers.last))
    }
    fn cancel_task(&mut self, task: TaskId) {
        (self.notes.timers.waiting).retain(|(_, number), _| *number != task.0);
    }
    fn wall_ms(&self) -> i64 {
        self.notes.timers.now_ms.cast_signed()
    }
    fn clock_us(&self) -> u64 {
        self.notes.looks.set(self.notes.looks.get() + 1);
        self.notes.timers.now_ms * 1_000 + self.notes.looks.get()
    }
    fn span(&mut self, span: ScriptSpan) {
        self.notes.spans.push(span);
    }
    fn has_grant(&self, name: &str) -> bool {
        self.grants.iter().any(|g| g == name)
    }
}

impl Screen {
    /// Not mounted yet.
    pub fn new(debug: bool) -> Self {
        Self::with_clock(debug, ManualClock::new())
    }

    pub fn with_clock(debug: bool, clock: ManualClock) -> Self {
        let components = perigee_builtins::components::components();
        let components = Arc::new(ComponentTable::new(components).expect("unique names"));
        let heap = Pool::new(8 << 20).reserve(8 << 20).expect("room");
        let script = perigee_builtins::components::SCRIPT.into();
        let vm = LuauFactory::new().create(VmConfig {
            heap,
            turn_ms: 1_000,
            turn_elapsed_ms: 1_000,
            first_turn_ms: None,
            first_turn_elapsed_ms: None,
            clock: Arc::new(clock),
            components: components.clone(),
            scripts: Arc::new([("@perigee/builtins".to_owned(), script)].into()),
            methods: Arc::default(),
            debug,
        });
        let limits = UiLimits {
            nodes: 5_000,
            depth: 50,
        };
        Self {
            vm: vm.expect("a context"),
            tree: Tree::new(components, limits),
            mirror: Mirror::default(),
            notes: Notes::default(),
            grants: Vec::new(),
        }
    }

    pub fn measure(&mut self, spans: bool) {
        self.vm.measure(Interests {
            spans,
            cpu: false,
            samples: None,
        });
    }

    /// What was measured since the last time, as `kind name`, with the wait in ms and the code of
    /// a failure if there is one.
    pub fn spans(&mut self) -> Vec<String> {
        let show = |span: ScriptSpan| {
            let mut line = format!("{} {}", span.kind.name(), span.name);
            if span.wait_us > 0 {
                line += &format!(" waited {}", span.wait_us / 1_000);
            }
            if let Some(code) = span.fault {
                line += &format!(" {}", code.name());
            }
            line
        };
        let spans = std::mem::take(&mut self.notes.spans);
        spans.into_iter().map(show).collect()
    }

    pub fn with_grants(mut self, grants: &[&str]) -> Self {
        self.grants = grants.iter().map(|g| (*g).to_owned()).collect();
        self
    }

    /// Each file by its path. The entry is `main.luau`.
    pub fn mount(files: &[(&str, &str)]) -> Result<Self, VmFault> {
        Self::mount_with(files, None)
    }

    pub fn mount_with(files: &[(&str, &str)], data: Option<Value>) -> Result<Self, VmFault> {
        let mut screen = Self::new(true);
        if let Some(data) = data {
            screen.dispatch(&ScriptInput::Data(data))?;
        }
        screen.start(files)?;
        Ok(screen)
    }

    /// The body of a setup function, with `ui` in reach.
    pub fn of(body: &str) -> Self {
        Self::try_of(body).unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()))
    }

    pub fn try_of(body: &str) -> Result<Self, VmFault> {
        Self::mount(&[("main.luau", &setup(body))])
    }

    pub fn try_of_with_grants(body: &str, grants: &[&str]) -> Result<Self, VmFault> {
        let mut screen = Self::new(true).with_grants(grants);
        screen.start(&[("main.luau", &setup(body))])?;
        Ok(screen)
    }

    pub fn of_with_grants(body: &str, grants: &[&str]) -> Self {
        Self::try_of_with_grants(body, grants)
            .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()))
    }

    pub fn start(&mut self, files: &[(&str, &str)]) -> Result<Changes, VmFault> {
        let program = Program {
            pack: "test".into(),
            entry: "main.luau".into(),
            sources: (files.iter())
                .map(|(path, source)| ((*path).to_owned(), (*source).into()))
                .collect(),
            ..Program::default()
        };
        self.turn(|vm, host| vm.mount(&program, host))
    }

    fn turn(
        &mut self,
        work: impl FnOnce(&mut dyn ScriptVm, &mut dyn Host) -> Result<(), VmFault>,
    ) -> Result<Changes, VmFault> {
        let mut txn = self.tree.begin();
        let mut turn = Turn {
            txn: &mut txn,
            notes: &mut self.notes,
            grants: &self.grants,
        };
        work(&mut *self.vm, &mut turn)?;
        let changes = txn.commit();
        self.mirror.apply(&changes.ops);
        assert_eq!(self.mirror.records(), self.tree.snapshot());
        Ok(changes)
    }

    pub fn dispatch(&mut self, input: &ScriptInput) -> Result<Changes, VmFault> {
        self.turn(|vm, host| vm.dispatch(input, host))
    }

    /// From now on no timer is given out, as when the app has too many.
    pub fn refuse_timers(&mut self) {
        self.notes.timers.refused = true;
    }

    /// Lets time pass and completes each timer in its own turn.
    pub fn advance(&mut self, ms: u64) -> Result<(), VmFault> {
        let end = self.notes.timers.now_ms + ms;
        while let Some(first) = self.notes.timers.waiting.first_entry()
            && first.key().0 <= end
        {
            let ((due, number), owner) = first.remove_entry();
            self.notes.timers.now_ms = due;
            self.dispatch(&ScriptInput::TaskResolved {
                task: TaskId(number),
                owner,
                result: Ok(Value::Number(due as f64)),
            })?;
        }
        self.notes.timers.now_ms = end;
        Ok(())
    }

    pub fn dispose(&mut self) -> Changes {
        self.turn(|vm, host| {
            vm.dispose(host);
            Ok(())
        })
        .expect("disposal never fails")
    }

    /// Presses the button or view with this text in it.
    pub fn press(&mut self, label: &str) -> Vec<Op> {
        self.try_press(label)
            .unwrap_or_else(|fault| panic!("{}", fault.diagnostic.message()))
    }

    pub fn try_press(&mut self, label: &str) -> Result<Vec<Op>, VmFault> {
        let node = self.find(label).expect("a node with this label");
        self.press_node(node)
    }

    pub fn press_node(&mut self, node: NodeId) -> Result<Vec<Op>, VmFault> {
        let event = ScriptInput::Event {
            node,
            event: EventId(1),
            payload: Value::Null,
        };
        Ok(self.dispatch(&event)?.ops)
    }

    /// The turn that scripts asked for, if they did.
    pub fn again(&mut self) -> Result<Vec<Op>, VmFault> {
        assert!(std::mem::take(&mut self.notes.again), "nobody asked");
        Ok(self.dispatch(&ScriptInput::Again)?.ops)
    }

    pub fn records(&self) -> Vec<NodeRecord> {
        self.tree.snapshot()
    }

    pub fn find(&self, label: &str) -> Option<NodeId> {
        let records = self.records();
        let found = records.iter().find(|node| words(node) == Some(label))?;
        Some(found.id)
    }

    /// Every text and label in order.
    pub fn texts(&self) -> Vec<String> {
        let records = self.records();
        let all = records.iter().filter_map(words);
        all.map(str::to_owned).collect()
    }

    pub fn prop(&self, label: &str, prop: PropId) -> Option<PropValue> {
        let id = self.find(label)?;
        let records = self.records();
        let node = records.iter().find(|node| node.id == id)?;
        node.props.get(&prop).cloned()
    }

    /// What was reported since the last time, as `code in phase: message`.
    pub fn reports(&mut self) -> Vec<String> {
        let reports = std::mem::take(&mut self.notes.reports);
        let show = |(fault, diagnostic): (Fault, Diagnostic)| {
            assert_eq!(fault.incident, diagnostic.incident);
            let (code, phase) = (fault.code.name(), fault.phase.name());
            format!("{code} in {phase}: {}", diagnostic.message())
        };
        reports.into_iter().map(show).collect()
    }

    pub fn warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes.warnings)
    }
}

pub fn setup(body: &str) -> String {
    // On one line, so that messages count lines from the body.
    format!("local ui = require('@perigee/std') return function(input) {body}\nend")
}

fn words(node: &NodeRecord) -> Option<&str> {
    // Texts and buttons both keep it in their first prop.
    assert_eq!(text::TEXT, button::LABEL);
    match node.props.get(&text::TEXT) {
        Some(PropValue::Str(text)) => Some(text),
        _ => None,
    }
}

/// `code in phase: message`.
pub fn ending<T>(result: Result<T, VmFault>) -> String {
    let fault = result.err().expect("the mount ended");
    let (code, phase) = (fault.fault.code.name(), fault.fault.phase.name());
    format!("{code} in {phase}: {}", fault.diagnostic.message())
}
