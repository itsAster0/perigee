//! One engine with a scripted screen, and a renderer that a test moves step by step.

#![allow(dead_code, reason = "each test file uses its own part")]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use perigee_builtins::components;
use perigee_core::Observer;
use perigee_core::*;
use perigee_pack::{BundleSnapshot, bundle};
use perigee_sdk::limits::Limits;
use perigee_sdk::*;
use perigee_test::{FakeFactory, FakeMeasurer, ManualClock, Mirror, Script};
use perigee_types::env::{ControlMetrics, Metrics};
use perigee_types::error::{Diagnostic, FaultCode, Phase};
use perigee_types::pack::{Candidate, PackKind, PackManifest, Program};
use perigee_types::schema::*;
use perigee_types::shared::Group;
use perigee_types::wire::*;
use perigee_types::*;
use perigee_vm::{Host, ScriptInput, VmConfig, VmFault};

/// What happened, in order, across every part of the engine.
#[derive(Clone, Default)]
pub struct Journal(Arc<Mutex<Vec<String>>>);

impl Journal {
    pub fn add(&self, entry: impl Into<String>) {
        lock(&self.0).push(entry.into());
    }

    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.0))
    }

    pub fn count(&self, entry: &str) -> usize {
        lock(&self.0).iter().filter(|it| *it == entry).count()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub const PAD: &str = "@test/pad";
pub const TAP: EventId = EventId(1);

/// The four M1 built-ins used by recorded protocol sessions and `Client::find`.
struct RecordedComponents;

impl Plugin for RecordedComponents {
    fn id(&self) -> &str {
        "@perigee/builtins"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        const RECORDED: &[&str] = &[
            components::button::NAME,
            components::scroll::NAME,
            components::text::NAME,
            components::view::NAME,
        ];
        for spec in components::components() {
            if RECORDED.contains(&spec.name.as_ref()) {
                registrar.component(spec);
            }
        }
        registrar.script(components::SCRIPT);
        Ok(())
    }
}

/// A component whose event carries a point.
struct Pad;

impl Plugin for Pad {
    fn id(&self) -> &str {
        "@test/pad"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        let number = || Kind::Number { min: 0.0, max: 1e6 };
        registrar.component(ComponentSpec {
            name: PAD.into(),
            version: Version::new(1, 0),
            fingerprint: 7,
            groups: vec![Group::Item],
            props: vec![],
            events: vec![EventSpec {
                id: TAP,
                name: "on_tap".into(),
                payload: vec![
                    PropSpec::new(1, "x", number()).required(),
                    PropSpec::new(2, "y", number()).required(),
                ],
                positional: true,
            }],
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
        Ok(())
    }
}

/// Offers whatever the test puts in it.
#[derive(Clone, Default)]
pub struct Offer(Arc<Mutex<Option<Candidate>>>);

impl Offer {
    pub fn set(&self, candidate: Candidate) {
        *lock(&self.0) = Some(candidate);
    }
}

impl BundleProvider for Offer {
    fn id(&self) -> &str {
        "@test/offer"
    }

    fn resolve(&self, _request: &BundleRequest<'_>) -> Result<Candidate, ProviderError> {
        let offer = lock(&self.0).clone();
        offer.ok_or_else(|| ProviderError::Unavailable("nothing".to_owned()))
    }
}

impl Plugin for Offer {
    fn id(&self) -> &str {
        "@test/offer"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.bundle_provider(Arc::new(self.clone()));
        Ok(())
    }
}

/// A pack whose ID tells the screen what to do when it mounts.
pub fn pack(id: &str) -> Candidate {
    pack_with(id, |_| {})
}

pub fn pack_with(id: &str, change: impl FnOnce(&mut PackManifest)) -> Candidate {
    let range = |text: &str| text.parse().expect("a range");
    let mut manifest = PackManifest {
        id: id.to_owned(),
        version: Version::new(1, 0),
        kind: PackKind::Code,
        entry: Some("main.luau".to_owned()),
        api: range("0.1..1.0"),
        sdk: range("0.1..1.0"),
        std: range("0.1..1.0"),
        components: BTreeMap::new(),
        platform_components: Default::default(),
        optional_components: Default::default(),
        modules: BTreeMap::new(),
        optional: BTreeMap::new(),
        grants: vec![],
        codegen: Default::default(),
        files: vec![],
    };
    change(&mut manifest);
    let files = vec![("main.luau".to_owned(), b"return nil\n".to_vec())];
    bundle(id, vec![perigee_pack::PackSource { manifest, files }])
}

/// A label, a button that counts and a pad. Host data tells it what to do.
struct Screen {
    journal: Journal,
    components: Arc<ComponentTable>,
    root: NodeId,
    label: NodeId,
    button: NodeId,
    pad: NodeId,
    rows: Vec<NodeId>,
    count: usize,
    again: usize,
}

const ROOT: OwnerId = OwnerId(0);

fn sure<T>(result: Result<T, perigee_vm::HostError>) -> T {
    result.expect("the screen asks only for what is allowed")
}

fn only(event: EventId) -> EventSet {
    let mut events = EventSet::default();
    events.insert(event);
    events
}

impl Screen {
    fn make(&self, host: &mut dyn Host, name: &str) -> NodeId {
        let (kind, _) = self.components.find(name).expect("registered");
        sure(host.create(ROOT, kind))
    }

    fn text(&self, host: &mut dyn Host, text: &str) -> NodeId {
        let id = self.make(host, components::text::NAME);
        self.say(host, id, text);
        id
    }

    fn say(&self, host: &mut dyn Host, id: NodeId, text: &str) {
        let value = Value::Str(text.to_owned());
        sure(host.set(id, components::text::TEXT, &value));
    }

    fn run(&mut self, host: &mut dyn Host, command: &str) -> Result<(), VmFault> {
        let (verb, rest) = command.split_once(':').unwrap_or((command, ""));
        match verb {
            "set" => self.say(host, self.label, rest),
            "rows" => {
                for index in 0..rest.parse().expect("a number") {
                    let row = self.text(host, &format!("row {index}"));
                    sure(host.place(self.root, row, None));
                    self.rows.push(row);
                }
            }
            "churn" => {
                for row in self.rows.drain(..) {
                    sure(host.remove(row));
                }
                self.run(host, &format!("rows:{rest}"))?;
            }
            "rebind" => sure(host.bind(self.button, only(components::button::ON_PRESS))),
            "above" => {
                let row = self.text(host, "above");
                sure(host.place(self.root, row, Some(self.label)));
            }
            "again" => {
                self.again = rest.parse().expect("a number");
                host.request_turn();
            }
            "report" => {
                for _ in 0..rest.parse().expect("a number") {
                    host.warn("careful");
                }
            }
            "fault" => {
                self.say(host, self.label, "half done");
                return Err(VmFault::new(FaultCode::Script, Phase::Event, "broken"));
            }
            "panic" => panic!("on purpose"),
            _ => {}
        }
        Ok(())
    }
}

impl Script for Screen {
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        self.journal.add(format!("mount {}", program.pack));
        self.root = self.make(host, components::view::NAME);
        self.label = self.text(host, "0");
        self.button = self.make(host, components::button::NAME);
        let label = Value::Str("Add".to_owned());
        sure(host.set(self.button, components::button::LABEL, &label));
        sure(host.bind(self.button, only(components::button::ON_PRESS)));
        self.pad = self.make(host, PAD);
        sure(host.bind(self.pad, only(TAP)));
        for child in [self.label, self.button, self.pad] {
            sure(host.place(self.root, child, None));
        }
        sure(host.place(NodeId::SURFACE, self.root, None));
        match &*program.pack {
            "broken" => self.run(host, "fault"),
            _ => Ok(()),
        }
    }

    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        match input {
            ScriptInput::Event { node, payload, .. } if *node == self.button => {
                assert_eq!(*payload, Value::Null);
                self.journal.add("press");
                self.count += 1;
                let count = self.count.to_string();
                self.say(host, self.label, &count);
                Ok(())
            }
            ScriptInput::Event { payload, .. } => {
                let Value::Record(point) = payload else {
                    panic!("a point")
                };
                self.journal.add(format!("tap {:?}", point["x"]));
                Ok(())
            }
            ScriptInput::Data(Value::Str(command)) => {
                self.journal.add(format!("data {command}"));
                // The first value comes before the screen exists.
                if self.root == NodeId::SURFACE {
                    return Ok(());
                }
                self.run(host, command)
            }
            ScriptInput::Data(_) => Ok(()),
            ScriptInput::Env(_) => {
                self.journal.add("env");
                Ok(())
            }
            ScriptInput::Again => {
                self.journal.add("again");
                self.again = self.again.saturating_sub(1);
                if self.again > 0 {
                    host.request_turn();
                }
                Ok(())
            }
            ScriptInput::TaskResolved { .. } | ScriptInput::StreamUpdate { .. } => Ok(()),
        }
    }

    fn dispose(&mut self, _host: &mut dyn Host) {
        self.journal.add("dispose");
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if !thread::panicking() {
            self.journal.add("drop");
        }
    }
}

/// Keeps every message until the renderer looks.
pub struct Sink {
    journal: Journal,
    messages: Mutex<Vec<(Target, Vec<u8>)>>,
    pub broken: AtomicBool,
}

impl BatchSink for Sink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        if self.broken.load(Ordering::Relaxed) {
            return Err(SinkError);
        }
        self.journal.add("batch");
        lock(&self.messages).push((target, message));
        Ok(())
    }
}

impl Sink {
    pub fn waiting(&self) -> usize {
        lock(&self.messages).len()
    }

    pub fn waiting_bytes(&self) -> usize {
        lock(&self.messages).iter().map(|(_, it)| it.len()).sum()
    }

    pub fn take(&self, target: Target) -> Vec<ToRenderer> {
        let mut messages = lock(&self.messages);
        let (mine, others): (Vec<_>, Vec<_>) =
            messages.drain(..).partition(|(to, _)| *to == target);
        *messages = others;
        let decode = |(_, bytes): (_, Vec<u8>)| ToRenderer::decode(&bytes).expect("valid");
        mine.into_iter().map(decode).collect()
    }
}

#[derive(Default)]
pub struct Events(Mutex<Vec<(MountId, MountEvent)>>, pub Mutex<Vec<String>>);

impl Observer for Events {
    fn notify(&self, mount: MountId, event: MountEvent) {
        lock(&self.0).push((mount, event));
    }
    fn headless_failed(&self, id: HeadlessId, _: Fault, diagnostic: Diagnostic) {
        lock(&self.1).push(format!("{} {}", id.context.0, diagnostic.message()));
    }
}

/// A short name for each event, which most tests compare.
fn name(event: &MountEvent) -> String {
    match event {
        MountEvent::Failed { fault, .. } => format!("failed {:?} {:?}", fault.phase, fault.code),
        MountEvent::Blocked { recovery, .. } => format!("blocked {recovery:?}"),
        MountEvent::Warning(text) => format!("warning {text}"),
        MountEvent::ReportsDropped(count) => format!("dropped {count}"),
        other => format!("{other:?}").to_lowercase(),
    }
}

impl Events {
    pub fn take(&self, mount: MountId) -> Vec<String> {
        let mut all = lock(&self.0);
        let (mine, others): (Vec<_>, Vec<_>) = all.drain(..).partition(|(id, _)| *id == mount);
        *all = others;
        mine.iter().map(|(_, event)| name(event)).collect()
    }
}

/// What surrounds an engine. It outlives the engine, so a test can look at it later.
#[derive(Clone)]
pub struct World {
    pub admission: Admission,
    pub journal: Journal,
    pub clock: Arc<ManualClock>,
    pub text: Arc<FakeMeasurer>,
    pub sink: Arc<Sink>,
    pub events: Arc<Events>,
    pub offer: Offer,
}

impl World {
    pub fn new(limits: Limits) -> Self {
        Self::sharing(Admission::new(limits).expect("valid limits"))
    }

    pub fn sharing(admission: Admission) -> Self {
        let journal = Journal::default();
        let sink = Sink {
            journal: journal.clone(),
            messages: Mutex::default(),
            broken: AtomicBool::new(false),
        };
        let offer = Offer::default();
        offer.set(pack("cards"));
        Self {
            admission,
            journal,
            clock: Arc::default(),
            text: Arc::default(),
            sink: Arc::new(sink),
            events: Arc::default(),
            offer,
        }
    }

    pub fn builder(&self, renderer: Option<Renderer>) -> EngineBuilder {
        let journal = self.journal.clone();
        let factory = FakeFactory::new(move |config: &VmConfig| {
            Ok(Box::new(Screen {
                journal: journal.clone(),
                components: config.components.clone(),
                root: NodeId::SURFACE,
                label: NodeId::SURFACE,
                button: NodeId::SURFACE,
                pad: NodeId::SURFACE,
                rows: vec![],
                count: 0,
                again: 0,
            }) as Box<dyn Script>)
        });
        EngineBuilder::new(EngineConfig {
            admission: self.admission.clone(),
            platform: Platform::Android,
            renderer,
            debug: true,
        })
        .vm_factory(factory)
        .plugin(RecordedComponents)
        .plugin(Pad)
        .plugin(self.offer.clone())
        .provider("@test/offer")
        .text_port(self.text.clone())
        .batch_sink(self.sink.clone())
        .observer(self.events.clone())
        .clock(self.clock.clone())
    }

    pub fn engine(&self) -> Engine {
        self.builder(Some(controls())).build().expect("it fits")
    }
}

/// One control for each component.
pub fn controls() -> Renderer {
    let mut specs = components::components();
    specs.push(ComponentSpec {
        name: PAD.into(),
        fingerprint: 7,
        behaviors: vec![],
        ..components::view::spec()
    });
    let control = |spec: &ComponentSpec| ProviderSpec {
        id: format!("{}.test", spec.name).into(),
        design: "@test/design".into(),
        component: spec.name.clone(),
        fingerprint: spec.fingerprint,
        behaviors: spec.behaviors.clone(),
        variants: match &spec.variants {
            Some(variants) => {
                let prop = spec.props.iter().find(|prop| prop.id == variants.prop);
                match prop.map(|prop| &prop.kind) {
                    Some(Kind::Choice(names)) => names.clone(),
                    _ => vec![],
                }
            }
            None => vec![],
        },
    };
    Renderer {
        controls: specs.iter().map(control).collect(),
        design: Some("@test/design".into()),
        overrides: BTreeMap::new(),
    }
}

pub fn env() -> Env {
    let button = ControlMetrics {
        min_width: 58.0,
        min_height: 40.0,
        ..ControlMetrics::default()
    };
    let names = [
        "button.filled",
        "button.tonal",
        "button.outlined",
        "button.plain",
    ];
    Env {
        viewport_px: (400, 800),
        metrics: Arc::new(Metrics {
            generation: 1,
            controls: names.map(|name| (name.to_owned(), button)).into(),
        }),
        ..Env::default()
    }
}

/// An engine that takes a turn only when told, with one mount and its renderer.
pub struct Rig {
    pub world: World,
    pub engine: Manual,
    pub bundle: Arc<BundleSnapshot>,
}

impl Rig {
    pub fn new() -> Self {
        Self::with(Limits::default())
    }

    pub fn with(limits: Limits) -> Self {
        Self::of(World::new(limits))
    }

    pub fn of(world: World) -> Self {
        let engine = world.engine().manual();
        let bundle = engine.handle.load_bundle(&BTreeMap::new());
        Self {
            world,
            bundle: bundle.expect("a good bundle"),
            engine,
        }
    }

    pub fn request(&self, surface: u32) -> MountRequest {
        MountRequest {
            surface: SurfaceId(surface),
            kind: MountKind::Ui,
            bundle: self.bundle.clone(),
            env: env(),
            input: None,
        }
    }

    /// Mounted and attached, with the first frame on screen.
    pub fn show(&mut self, surface: u32) -> Client {
        let mount = self.engine.handle.mount(self.request(surface));
        let mut client = Client::new(self, mount.expect("room for it"));
        client.attach(env());
        self.settle();
        client.publish();
        self.settle();
        self.world.journal.take();
        client
    }

    pub fn settle(&mut self) -> Next {
        self.engine.settle()
    }

    /// Host data that the screen understands as a command.
    pub fn tell(&mut self, mount: MountId, command: &str) {
        let value = Value::Str(command.to_owned());
        (self.engine.handle.update_input(mount, value)).expect("the mount takes data");
        self.settle();
    }

    pub fn events(&self, mount: MountId) -> Vec<String> {
        self.world.events.take(mount)
    }
}

/// A renderer. It refuses what a real one would refuse.
pub struct Client {
    pub handle: EngineHandle,
    pub mount: MountId,
    pub target: Target,
    pub mirror: Mirror,
    /// What it has published.
    pub rev: Rev,
    pub env_rev: EnvRev,
    /// What the last message was made for.
    pub shown_env: EnvRev,
    sink: Arc<Sink>,
    seq: u64,
}

impl Client {
    pub fn new(rig: &Rig, mount: MountId) -> Self {
        Self {
            handle: rig.engine.handle.clone(),
            mount,
            target: Target {
                surface: mount.surface,
                mount_gen: mount.mount_gen,
                attachment: AttachmentId(0),
            },
            mirror: Mirror::default(),
            rev: Rev(0),
            env_rev: EnvRev(0),
            shown_env: EnvRev(0),
            sink: rig.world.sink.clone(),
            seq: 0,
        }
    }

    /// Looks at the batches of another engine.
    pub fn watch(&mut self, world: &World) {
        self.sink = world.sink.clone();
    }

    /// A press from a renderer that hasn't shown anything.
    pub fn press_blind(&self) {
        let event = Event {
            target: self.target,
            node: NodeId(3),
            binding_gen: BindingGen(1),
            observed_rev: Rev(1),
            name: EventId(1),
            seq: 1,
            payload: PropSet::new(),
        };
        self.send(event).expect("room");
    }

    pub fn control(&self, kind: ControlKind) -> Result<(), Refused> {
        self.handle.send(ToEngine::Control(Control {
            target: self.target,
            kind,
            seen: self.rev,
        }))
    }

    /// Starts over, as after a rotation.
    pub fn attach(&mut self, env: Env) {
        self.target.attachment.0 += 1;
        (self.rev, self.seq) = (Rev(0), 0);
        self.mirror = Mirror::default();
        self.control(ControlKind::Attach).expect("a new attachment");
        self.set_env(env);
    }

    pub fn set_env(&mut self, env: Env) {
        self.env_rev.0 += 1;
        let update = EnvUpdate {
            target: self.target,
            env_rev: self.env_rev,
            env,
        };
        self.handle.send(ToEngine::Env(update)).expect("current");
    }

    /// Everything that arrived, without publishing it.
    pub fn take(&self) -> Vec<ToRenderer> {
        self.sink.take(self.target)
    }

    pub fn apply(&mut self, message: ToRenderer) {
        match message {
            ToRenderer::Snapshot(snapshot) => {
                assert!(snapshot.rev > self.rev);
                self.mirror = Mirror::from_snapshot(&snapshot.nodes);
                (self.rev, self.shown_env) = (snapshot.rev, snapshot.env_rev);
            }
            ToRenderer::Batch(batch) => {
                assert_eq!(batch.base_rev, self.rev, "no gap");
                self.mirror.apply(&batch.ops);
                (self.rev, self.shown_env) = (batch.rev, batch.env_rev);
            }
        }
    }

    pub fn ack(&self, rev: Rev) -> Result<(), Refused> {
        let target = self.target;
        self.handle.send(ToEngine::Ack(Ack { target, rev }))
    }

    /// Applies and acknowledges everything that arrived. Returns how many messages that was.
    pub fn publish(&mut self) -> usize {
        let messages = self.take();
        let count = messages.len();
        for message in messages {
            self.apply(message);
        }
        if count > 0 {
            self.ack(self.rev).expect("current");
        }
        count
    }

    pub fn find(&self, name: &str) -> NodeRecord {
        // IDs follow the order of the names.
        let names = [components::button::NAME, components::scroll::NAME]
            .into_iter()
            .chain([components::text::NAME, components::view::NAME, PAD]);
        let at = names.into_iter().position(|it| it == name).expect("known");
        let records = self.mirror.records();
        let mut found = records
            .into_iter()
            .filter(|it| usize::from(it.kind.0) == at + 1);
        found.next().expect("on screen")
    }

    pub fn label(&self) -> String {
        let label = self.find(components::text::NAME);
        match &label.props[&components::text::TEXT] {
            PropValue::Str(text) => text.to_string(),
            PropValue::Spans(spans) => spans.iter().map(|span| &*span.text).collect(),
            other => panic!("not a text: {other:?}"),
        }
    }

    /// A press on a specific node on screen.
    pub fn press_node(&mut self, node: &NodeRecord) -> Event {
        self.event_on(node, PropSet::new())
    }

    /// An event on a specific node on screen.
    pub fn event_on(&mut self, node: &NodeRecord, payload: PropSet) -> Event {
        self.seq += 1;
        Event {
            target: self.target,
            node: node.id,
            binding_gen: node.binding_gen,
            observed_rev: self.rev,
            name: EventId(1),
            seq: self.seq,
            payload,
        }
    }

    /// A press on what is on screen now.
    pub fn event(&mut self, name: &str) -> Event {
        let node = self.find(name);
        let payload = match name {
            PAD => [1, 2].map(|id| (PropId(id), PropValue::Number(5.0))).into(),
            _ => PropSet::new(),
        };
        self.event_on(&node, payload)
    }

    pub fn send(&self, event: Event) -> Result<(), Refused> {
        self.handle.send(ToEngine::Event(event))
    }

    pub fn press(&mut self) {
        let event = self.event(components::button::NAME);
        self.send(event).expect("room for a press");
    }
}

pub fn snapshots(messages: &[ToRenderer]) -> usize {
    let is_snapshot = |message: &&ToRenderer| matches!(message, ToRenderer::Snapshot(_));
    messages.iter().filter(is_snapshot).count()
}
