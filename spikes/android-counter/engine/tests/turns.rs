//! The same scenarios through the manual driver and a real owner thread.
use engine::driver::*;
use engine::engine::*;
use engine::layout::*;
use engine::vm::*;
use engine::wire::*;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

#[derive(Default)]
struct ManualClock {
    mono: AtomicU64,
    wall: AtomicI64,
}
impl Clock for ManualClock {
    fn monotonic_ms(&self) -> u64 {
        self.mono.load(SeqCst)
    }
    fn wall_ms(&self) -> i64 {
        self.wall.load(SeqCst)
    }
}

/// 10 px per character, 20 px per line, wraps at words, breaks words that don't fit.
struct FakeText;
impl TextPort for FakeText {
    fn measure(&self, requests: &[TextReq]) -> Result<Vec<TextSize>, String> {
        Ok(requests.iter().map(|r| {
            let words: Vec<i32> = r.text.split(' ').map(|w| w.chars().count() as i32 * 10).collect();
            let limit = match r.width {
                Width::MaxContent => i32::MAX,
                Width::MinContent => words.iter().copied().max().unwrap_or(0),
                Width::Exact(w) => w.max(10),
            };
            let (mut lines, mut line, mut widest) = (1, 0, 0);
            for w in words {
                let joined = if line == 0 { w } else { line + 10 + w };
                if joined <= limit {
                    line = joined;
                } else {
                    if line > 0 { lines += 1 }
                    lines += (w - 1).max(0) / limit;
                    line = if w > limit { limit } else { w };
                }
                widest = widest.max(line);
            }
            TextSize { w: widest, h: lines * 20, lines }
        }).collect())
    }
}

/// Records batches. Acks them itself unless told to stall.
#[derive(Default)]
struct Recorder {
    batches: Mutex<Vec<Batch>>,
    changed: Condvar,
    bytes: AtomicUsize,
    auto_ack: Mutex<Option<Handle>>,
}
impl Sink for Recorder {
    fn deliver(&self, bytes: Vec<u8>, _: Timing) -> Result<(), String> {
        self.bytes.fetch_add(bytes.len(), SeqCst);
        let batch = decode_batch(&bytes).map_err(|e| format!("{e:?}"))?;
        if let Some(h) = &*self.auto_ack.lock().unwrap() {
            h.ack(batch.rev);
        }
        self.batches.lock().unwrap().push(batch);
        self.changed.notify_all();
        Ok(())
    }
}

/// Holds each job until the test finishes it.
#[derive(Default)]
struct FakeJobs(Mutex<Vec<(String, Completer)>>);
impl JobHost for FakeJobs {
    fn start(&self, name: &str, done: Completer) {
        self.0.lock().unwrap().push((name.into(), done));
    }
}
impl FakeJobs {
    fn finish(&self, name: &str, value: i32) {
        let mut jobs = self.0.lock().unwrap();
        let at = jobs.iter().position(|j| j.0 == name).expect("job");
        let (_, done) = jobs.remove(at);
        drop(jobs);
        done.finish(value);
    }
}

/// Wraps a factory and records every thread the VM is touched on.
struct Watched {
    inner: LuauFactory,
    seen: Arc<Mutex<Vec<(&'static str, ThreadId)>>>,
}
struct WatchedVm {
    inner: Box<dyn Vm>,
    seen: Arc<Mutex<Vec<(&'static str, ThreadId)>>>,
}
impl WatchedVm {
    fn see(&self, what: &'static str) {
        self.seen.lock().unwrap().push((what, std::thread::current().id()));
    }
}
impl VmFactory for Watched {
    fn create(&self) -> Result<Box<dyn Vm>, String> {
        let vm = WatchedVm { inner: self.inner.create()?, seen: self.seen.clone() };
        vm.see("create");
        Ok(Box::new(vm))
    }
}
impl Vm for WatchedVm {
    fn mount(&mut self) -> Result<Effects, String> {
        self.see("mount");
        self.inner.mount()
    }
    fn call(&mut self, c: u32, a: Option<i32>) -> Result<Effects, String> {
        self.see("call");
        self.inner.call(c, a)
    }
    fn host_input(&mut self, v: i32) -> Result<Effects, String> {
        self.see("input");
        self.inner.host_input(v)
    }
}
impl Drop for WatchedVm {
    fn drop(&mut self) {
        self.see("drop");
    }
}

struct World {
    clock: Arc<ManualClock>,
    sink: Arc<Recorder>,
    jobs: Arc<FakeJobs>,
    trace: Arc<Mutex<Vec<String>>>,
    permits: Arc<AtomicUsize>,
    threads: Arc<Mutex<Vec<(&'static str, ThreadId)>>>,
}

const COUNTER: &str = include_str!("../lua/counter.luau");

fn env() -> Env {
    Env { width: 400, height: 800, density: 2.0, font_scale: 1.0, button: [48, 16, 116, 80] }
}

fn world(source: &str, limits: Limits) -> (World, Setup) {
    let w = World {
        clock: Arc::default(),
        sink: Arc::default(),
        jobs: Arc::default(),
        trace: Arc::default(),
        permits: Arc::default(),
        threads: Arc::default(),
    };
    let ports = Ports {
        clock: w.clock.clone(),
        text: Arc::new(FakeText),
        sink: w.sink.clone(),
        jobs: w.jobs.clone(),
        vm: Arc::new(Watched { inner: LuauFactory { source: source.into() }, seen: w.threads.clone() }),
        trace: w.trace.clone(),
        permits: w.permits.clone(),
    };
    (w, Setup { ports, limits, env: env(), format: Format::Tagged, prefetch: false })
}

impl World {
    fn trace(&self) -> Vec<String> {
        self.trace.lock().unwrap().clone()
    }
    fn batches(&self) -> Vec<Batch> {
        self.sink.batches.lock().unwrap().clone()
    }
    fn ack_all(&self, handle: &Handle) {
        *self.sink.auto_ack.lock().unwrap() = Some(handle.clone());
    }
    fn until(&self, what: &str, ok: impl Fn(&World) -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok(self) {
            assert!(Instant::now() < end, "timed out waiting for {what}: {:?}", self.trace());
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn press(seq: u64, binding: u32, node: u64) -> Data {
    Data::Press { node, binding, seq, at: Instant::now() }
}

fn manual(source: &str, limits: Limits) -> (World, Manual) {
    let (w, setup) = world(source, limits);
    let m = Manual::new(setup).unwrap();
    w.ack_all(&m.handle);
    (w, m)
}

fn sets(batch: &Batch) -> usize {
    batch.ops.iter().filter(|o| matches!(o, Op::Set { .. })).count()
}

// --- the counter -----------------------------------------------------------------------------

#[test]
fn a_tap_updates_only_the_labels_that_read_the_count() {
    let (w, mut m) = manual(COUNTER, Limits::default());
    m.settle().unwrap();
    let texts = m.engine.tree.find(TEXT.kind);
    let button = m.engine.tree.find(BUTTON.kind)[0];
    let binding = m.engine.tree.binding(button).unwrap();
    assert_eq!(m.engine.tree.text(texts[0]), "Count: 0");
    assert!(m.handle.send(press(1, binding, button)));
    m.settle().unwrap();
    assert_eq!(m.engine.tree.text(texts[0]), "Count: 1");
    let batches = w.batches();
    assert_eq!(batches.len(), 2);
    assert_eq!((batches[1].base_rev, batches[1].rev), (1, 2));
    assert_eq!(sets(&batches[1]), 2, "the count and the growing line, not the host label");
}

#[test]
fn growing_text_wraps_and_pushes_the_next_line_down() {
    let (_, mut m) = manual(COUNTER, Limits::default());
    m.settle().unwrap();
    let texts = m.engine.tree.find(TEXT.kind);
    let button = m.engine.tree.find(BUTTON.kind)[0];
    let before = m.engine.tree.rect(texts[2]);
    let mut seq = 0;
    while m.engine.tree.rect(texts[1])[3] == 20 {
        seq += 1;
        assert!(seq < 30, "never wrapped");
        m.handle.send(press(seq, m.engine.tree.binding(button).unwrap(), button));
        m.settle().unwrap();
    }
    assert_eq!(m.engine.tree.rect(texts[1])[3], 40);
    assert_eq!(m.engine.tree.rect(texts[2])[1], before[1] + 20);
}

#[test]
fn a_stalled_renderer_gets_one_snapshot_of_the_newest_state() {
    let (w, setup) = world(COUNTER, Limits::default());
    let mut m = Manual::new(setup).unwrap();
    m.settle().unwrap();
    for i in 1..=10_000 {
        assert!(m.handle.send(Data::HostInput(i)));
        m.settle().unwrap();
    }
    let stalled = w.batches().len();
    assert_eq!(stalled, 2, "the unacknowledged limit");
    let bytes = w.sink.bytes.load(SeqCst);
    m.handle.ack(2);
    m.settle().unwrap();
    let batches = w.batches();
    assert_eq!(batches.len(), stalled + 1);
    let last = batches.last().unwrap();
    assert!(last.snapshot);
    assert!(w.sink.bytes.load(SeqCst) - bytes < 1000);
    let shown = last.ops.iter().filter_map(|o| match o {
        Op::Set { payload, format, .. } => decode_props(*format, &TEXT, payload).ok(),
        _ => None,
    }).any(|p| p.get(&prop::TEXT) == Some(&Value::Str("Host update 10000".into())));
    assert!(shown);
}

#[test]
fn every_text_is_measured_at_its_final_width() {
    struct Strict(Mutex<std::collections::HashSet<(String, i32)>>);
    impl TextPort for Strict {
        fn measure(&self, r: &[TextReq]) -> Result<Vec<TextSize>, String> {
            for r in r {
                if let Width::Exact(w) = r.width {
                    self.0.lock().unwrap().insert((r.text.clone(), w));
                }
            }
            FakeText.measure(r)
        }
    }
    for prefetch in [false, true] {
        for density in [1.0, 2.0, 2.625, 3.5] {
            let (_w, mut setup) = world(COUNTER, Limits::default());
            let strict = Arc::new(Strict(Mutex::default()));
            setup.ports.text = strict.clone();
            setup.env = Env { density, width: 411, button: [0, 0, 0, 0], ..env() };
            setup.prefetch = prefetch;
            let mut m = Manual::new(setup).unwrap();
            m.settle().unwrap();
            for id in m.engine.tree.find(TEXT.kind) {
                let key = (m.engine.tree.text(id), m.engine.tree.rect(id)[2]);
                assert!(strict.0.lock().unwrap().contains(&key), "{key:?} at density {density}");
            }
        }
    }
}

// --- the turn --------------------------------------------------------------------------------

const TIMERS: &str = r#"
local ui = require("@perigee/std")
return function()
    local log, setLog = ui.signal("")
    local function add(s) return function() setLog(log() .. s) end end
    ui.after(30, add("c"))
    ui.after(10, add("a"))
    ui.after(10, add("b"))
    ui.after(10, function() ui.after(0, add("z")) end)
    return ui.View { ui.Text { text = log } }
end
"#;

#[test]
fn equal_deadlines_fire_in_the_order_they_were_set() {
    let (_, mut m) = manual(TIMERS, Limits::default());
    let clock = match m.settle().unwrap() {
        Next::Until(10) => (),
        other => panic!("{other:?}"),
    };
    let () = clock;
    let (w, mut m) = manual(TIMERS, Limits { timers_per_turn: 1, ..Limits::default() });
    m.settle().unwrap();
    w.clock.mono.store(9, SeqCst);
    assert_eq!(m.settle().unwrap(), Next::Until(10));
    w.clock.mono.store(10, SeqCst);
    assert_eq!(m.settle().unwrap(), Next::Until(30));
    let text = m.engine.tree.find(TEXT.kind)[0];
    assert_eq!(m.engine.tree.text(text), "abz");
    w.clock.mono.store(31, SeqCst);
    assert_eq!(m.settle().unwrap(), Next::Idle);
    assert_eq!(m.engine.tree.text(text), "abzc");
}

#[test]
fn wall_clock_rollback_keeps_deadlines() {
    let (w, mut m) = manual(TIMERS, Limits::default());
    w.clock.wall.store(1_000_000, SeqCst);
    m.settle().unwrap();
    w.clock.wall.store(-5_000_000, SeqCst);
    assert_eq!(m.settle().unwrap(), Next::Until(10), "no timer fires early");
    w.clock.mono.store(10, SeqCst);
    m.settle().unwrap();
    assert_eq!(m.engine.tree.text(m.engine.tree.find(TEXT.kind)[0]), "abz", "and none is late");
}

#[test]
fn a_full_inbox_refuses_input_but_not_control() {
    let (w, mut m) = manual(COUNTER, Limits { data: 4, events_per_turn: 2, ..Limits::default() });
    m.settle().unwrap();
    let accepted = (0..10).filter(|i| m.handle.send(Data::HostInput(*i))).count();
    assert_eq!(accepted, 4);
    m.handle.set_env(Env { width: 300, ..env() });
    m.handle.dispose();
    assert_eq!(m.engine.turn().unwrap(), Next::Stopped, "dispose overtakes queued input");
    assert!(!w.trace().iter().any(|t| t.starts_with("input")));
}

#[test]
fn a_flood_is_split_into_turns() {
    let (w, mut m) = manual(COUNTER, Limits { data: 32, events_per_turn: 4, ..Limits::default() });
    m.settle().unwrap();
    for i in 1..=10 {
        m.handle.send(Data::HostInput(i));
    }
    assert_eq!(m.engine.turn().unwrap(), Next::Ready);
    assert_eq!(m.engine.turn().unwrap(), Next::Ready);
    assert_eq!(m.engine.turn().unwrap(), Next::Idle);
    assert_eq!(w.trace().iter().filter(|t| t.starts_with("input")).count(), 10);
}

#[test]
fn stale_and_repeated_presses_run_nothing() {
    let (w, mut m) = manual(COUNTER, Limits::default());
    m.settle().unwrap();
    let button = m.engine.tree.find(BUTTON.kind)[0];
    let binding = m.engine.tree.binding(button).unwrap();
    for data in [press(1, binding, button), press(1, binding, button), press(2, binding + 1, button), press(3, binding, 999)] {
        m.handle.send(data);
    }
    m.settle().unwrap();
    assert_eq!(m.engine.tree.text(m.engine.tree.find(TEXT.kind)[0]), "Count: 1");
    assert_eq!(w.trace().iter().filter(|t| t.ends_with("stale")).count(), 2);
}

/// Starts jobs a and b, then a third. The button cancels a.
const JOBS: &str = r#"
local ui = require("@perigee/std")
return function()
    local log, setLog = ui.signal("")
    local function add(s) return function(v) setLog(log() .. s .. tostring(v) .. " ") end end
    local cancelA = ui.job("a", add("a"))
    ui.job("b", add("b"))
    ui.job("c", add("c"))
    return ui.View {
        ui.Text { text = log },
        ui.Button { label = "Cancel a", on_press = cancelA },
        ui.Button { label = "Retry c", on_press = function() ui.job("c", add("c")) end },
    }
end
"#;

/// The outcome of a job script, whichever driver ran it.
type Outcome = (Vec<String>, usize);

fn job_script(w: &World, handle: &Handle, buttons: [(u64, u32); 2], settle: &mut dyn FnMut(&str)) -> Outcome {
    // Job a is stalled. Cancelling it answers the caller, but the permit stays taken.
    handle.send(press(1, buttons[0].1, buttons[0].0));
    settle("cancel 1 true");
    handle.send(press(2, buttons[1].1, buttons[1].0));
    settle("press 2");
    assert_eq!(w.permits.load(SeqCst), 2);
    assert!(w.trace().iter().filter(|t| *t == "refused c").count() == 2, "{:?}", w.trace());
    // b completes normally, a exits late.
    w.jobs.finish("b", 7);
    settle("job 2 = Some(7)");
    w.jobs.finish("a", 1);
    settle("late result 1 dropped");
    assert_eq!(w.permits.load(SeqCst), 0);
    handle.send(press(3, buttons[1].1, buttons[1].0));
    settle("started c");
    // Revocation beats a completion that is already on its way.
    handle.revoke_jobs();
    settle("revoked 1");
    w.jobs.finish("c", 9);
    settle("dropped");
    handle.send(press(4, buttons[1].1, buttons[1].0));
    settle("press 4");
    handle.dispose();
    settle("disposed");
    // Batches depend on how inputs group into turns, which real threads don't fix.
    (w.trace().into_iter().filter(|t| !t.starts_with("batch")).collect(), w.permits.load(SeqCst))
}

#[test]
fn both_drivers_give_the_same_ordered_outcome() {
    let (w, mut m) = manual(JOBS, Limits::default());
    m.settle().unwrap();
    let ids = m.engine.tree.find(BUTTON.kind);
    let buttons = [0, 1].map(|i| (ids[i], m.engine.tree.binding(ids[i]).unwrap()));
    let handle = m.handle.clone();
    let expected = job_script(&w, &handle, buttons, &mut |_| {
        m.settle().unwrap();
    });
    let owner = std::thread::current().id();
    drop(m);
    assert!(w.threads.lock().unwrap().iter().all(|t| t.1 == owner));
    println!("{:#?}", expected.0);

    for _ in 0..50 {
        let (w, setup) = world(JOBS, Limits::default());
        let (handle, thread) = spawn(setup, |_| Duration::ZERO, None).unwrap();
        w.ack_all(&handle);
        w.until("mount", |w| !w.batches().is_empty());
        let mut from = 0;
        let outcome = job_script(&w, &handle, buttons, &mut |what| {
            w.until(what, |w| w.trace()[from..].iter().any(|t| t.contains(what)));
            // A refused job is noted after the press that asked for it.
            if what.starts_with("press") {
                w.until("refusal", |w| w.trace().last().is_some_and(|t| t == "refused c"));
            }
            from = w.trace().len();
        });
        thread.join().unwrap().unwrap();
        assert_eq!(outcome, expected);
        let threads = w.threads.lock().unwrap();
        assert!(threads.iter().all(|t| t.1 == threads[0].1 && t.1 != owner), "one owner thread");
        assert_eq!((threads[0].0, threads.last().unwrap().0), ("create", "drop"));
    }
}

#[test]
fn cancelling_and_completing_at_once_calls_back_at_most_once() {
    for completion_first in [false, true] {
        let (w, mut m) = manual(JOBS, Limits::default());
        m.settle().unwrap();
        let button = m.engine.tree.find(BUTTON.kind)[0];
        let cancel = press(1, m.engine.tree.binding(button).unwrap(), button);
        // Both are queued before the next turn. The turn's fixed order decides, not arrival.
        if completion_first {
            w.jobs.finish("a", 5);
            m.handle.send(cancel);
        } else {
            m.handle.send(cancel);
            w.jobs.finish("a", 5);
        }
        m.settle().unwrap();
        assert_eq!(w.trace().iter().filter(|t| *t == "job 1 = Some(5)").count(), 1);
        assert!(w.trace().contains(&"cancel 1 false".to_string()));
        assert_eq!(w.permits.load(SeqCst), 1, "only b still runs");
    }
}

#[test]
fn a_job_that_dies_reports_instead_of_hanging() {
    let (w, mut m) = manual(JOBS, Limits::default());
    m.settle().unwrap();
    w.jobs.0.lock().unwrap().remove(0); // Dropped without a result, as a panic would.
    m.settle().unwrap();
    assert!(w.trace().contains(&"job 1 = None".to_string()));
    assert_eq!(w.permits.load(SeqCst), 1);
}

#[test]
fn disposal_does_not_wait_for_a_stalled_job() {
    let (w, setup) = world(JOBS, Limits::default());
    let (handle, thread) = spawn(setup, |_| Duration::ZERO, None).unwrap();
    w.ack_all(&handle);
    w.until("jobs", |w| w.jobs.0.lock().unwrap().len() == 2);
    handle.dispose();
    thread.join().unwrap().unwrap();
    assert_eq!(w.permits.load(SeqCst), 2, "still charged while they run");
    w.jobs.finish("a", 1);
    w.jobs.finish("b", 1);
    assert_eq!(w.permits.load(SeqCst), 0);
    assert!(!handle.send(Data::HostInput(1)), "a closed engine accepts nothing");
}

// --- sleeping --------------------------------------------------------------------------------

/// Posts exactly between the decision to sleep and the sleep.
#[test]
fn a_post_between_arming_and_sleeping_is_not_lost() {
    let (w, setup) = world(COUNTER, Limits::default());
    let slot: Arc<Mutex<Option<Handle>>> = Arc::default();
    let (from_hook, posted) = (slot.clone(), Arc::new(AtomicUsize::new(0)));
    let count = posted.clone();
    let hook: BeforeSleep = Box::new(move || {
        if count.load(SeqCst) < 1000
            && let Some(handle) = &*from_hook.lock().unwrap()
        {
            // A different thread, like a real producer.
            let handle = handle.clone();
            let n = count.fetch_add(1, SeqCst) as i32 + 1;
            std::thread::spawn(move || handle.send(Data::HostInput(n))).join().unwrap();
        }
    });
    let (handle, thread) = spawn(setup, |_| Duration::ZERO, Some(hook)).unwrap();
    w.ack_all(&handle);
    *slot.lock().unwrap() = Some(handle.clone());
    handle.send(Data::HostInput(0));
    // No timer exists, so one lost wakeup would stop the chain for good.
    w.until("1,000 hand-offs", |w| w.trace().iter().filter(|t| t.starts_with("input")).count() == 1001);
    handle.dispose();
    thread.join().unwrap().unwrap();
}

/// The check above can fail: clearing after the look loses the same post.
#[test]
fn clearing_after_the_look_would_lose_it() {
    let wakeup = Wakeup::default();
    let looked = false; // The inbox was empty.
    wakeup.notify(); // A producer posts here.
    wakeup.clear(); // Wrong order.
    assert!(!looked && !wakeup.wait(Some(Duration::from_millis(50))), "the post is gone");
    let wakeup = Wakeup::default();
    wakeup.clear();
    wakeup.notify();
    assert!(wakeup.wait(Some(Duration::from_secs(5))));
}

#[test]
fn a_finished_job_wakes_a_sleeping_engine() {
    for _ in 0..200 {
        let (w, setup) = world(JOBS, Limits::default());
        let (handle, thread) = spawn(setup, |_| Duration::ZERO, None).unwrap();
        w.ack_all(&handle);
        w.until("jobs", |w| w.jobs.0.lock().unwrap().len() == 2);
        w.jobs.finish("b", 3);
        w.until("result", |w| w.trace().contains(&"job 2 = Some(3)".to_string()));
        handle.dispose();
        thread.join().unwrap().unwrap();
    }
}

#[test]
fn an_idle_engine_takes_no_turns() {
    let (w, setup) = world(COUNTER, Limits::default());
    let sleeps = Arc::new(AtomicUsize::new(0));
    let n = sleeps.clone();
    let (handle, thread) = spawn(setup, |_| Duration::ZERO, Some(Box::new(move || { n.fetch_add(1, SeqCst); }))).unwrap();
    w.ack_all(&handle);
    w.until("mount", |w| !w.batches().is_empty());
    std::thread::sleep(Duration::from_millis(50));
    let before = sleeps.load(SeqCst);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(sleeps.load(SeqCst), before);
    handle.dispose();
    thread.join().unwrap().unwrap();
}
