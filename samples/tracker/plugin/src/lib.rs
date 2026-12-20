//! External Course & Attendance Tracker repository plugin (`@tracker/repo`).
//!
//! Demonstrates Rule 2 & Rule 8 (depends ONLY on `perigee-sdk` and `perigee-types`),
//! Rule 10 (named grants `tracker.read` / `tracker.write`, deny by default),
//! Rule 11 (sealed opaque session handles), and Rule 12 (owner-scoped cleanup).

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply, SDK_VERSION,
    StreamControl,
};
use perigee_types::{
    ContextGen, GrantEpoch, HandleRef, ModuleFault, ModuleSpec, OpId, SessionGen, Value,
    VersionRange,
};

use crate::modules::{Pending, RepoAdapter, RepoModule, Sender, Stream, Update, repo};

/// Minimum attendance percentage required to stay on target.
pub const ATTENDANCE_TARGET_PERCENT: i64 = 75;

/// Maximum number of retained write records per account.
pub const MAX_RETAINED_WRITES_PER_ACCOUNT: usize = 64;

/// Maximum number of released sessions retained for recent inspection.
pub const MAX_RETAINED_RELEASED_SESSIONS: usize = 32;

/// Maximum number of grant-change observations retained.
pub const MAX_RETAINED_GRANT_CHANGES: usize = 64;

/// Maximum number of session-change observations retained.
pub const MAX_RETAINED_SESSION_CHANGES: usize = 64;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn compute_percent(attended: i64, held: i64) -> i64 {
    if held <= 0 {
        100
    } else {
        (attended.saturating_mul(100)) / held
    }
}

/// Observable snapshot of one repository session handle for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSnapshot {
    pub context: ContextGen,
    pub handle: HandleRef,
    pub account: String,
    pub status: String,
    pub query_gen: i64,
    pub released: bool,
    pub released_count: usize,
    pub live_streams: usize,
    pub stream_cancels: usize,
}

#[derive(Clone, Debug)]
struct CourseRecord {
    id: String,
    code: String,
    title: String,
    attended: i64,
    held: i64,
    note: String,
    version: i64,
}

impl CourseRecord {
    fn new(id: &str, code: &str, title: &str, attended: i64, held: i64, note: &str) -> Self {
        Self {
            id: id.to_owned(),
            code: code.to_owned(),
            title: title.to_owned(),
            attended,
            held,
            note: note.to_owned(),
            version: 1,
        }
    }

    fn percent(&self) -> i64 {
        compute_percent(self.attended, self.held)
    }

    fn to_wire(&self) -> repo::CoursesResultCourses {
        repo::CoursesResultCourses {
            id: self.id.clone(),
            code: self.code.clone(),
            title: self.title.clone(),
            attended: self.attended,
            held: self.held,
            percent: self.percent(),
            note: self.note.clone(),
            version: self.version,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WritePayload {
    course_id: String,
    delta_attended: i64,
    delta_held: i64,
    note: Option<String>,
}

#[derive(Clone, Debug)]
struct WriteRecord {
    payload: WritePayload,
    outcome: WriteOutcome,
    version: i64,
    reconciliation_pending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WriteOutcome {
    Confirmed,
    Rejected,
}

#[derive(Clone, Debug)]
enum NextWriteFault {
    BeforeCommit(ModuleFault),
    AfterCommit(ModuleFault),
}

struct AccountStore {
    courses: Vec<CourseRecord>,
    query_gen: i64,
    writes: BTreeMap<String, WriteRecord>,
    write_order: VecDeque<String>,
    applied_writes: usize,
}

impl AccountStore {
    fn student_a() -> Self {
        Self {
            courses: vec![
                CourseRecord::new(
                    "cs101",
                    "CS 101",
                    "Systems Programming",
                    18,
                    20,
                    "Lab 4 due Friday",
                ),
                CourseRecord::new(
                    "cs204",
                    "CS 204",
                    "Algorithms & Data Structures",
                    14,
                    20,
                    "Attend next 2 lectures to clear 75%",
                ),
                CourseRecord::new(
                    "ma110",
                    "MA 110",
                    "Linear Algebra",
                    16,
                    20,
                    "Midterm review slides posted",
                ),
                CourseRecord::new(
                    "ee215",
                    "EE 215",
                    "Digital Logic Design",
                    12,
                    18,
                    "Missed week 6 lab due to illness",
                ),
                CourseRecord::new(
                    "cs310",
                    "CS 310",
                    "Operating Systems",
                    19,
                    22,
                    "Scheduler project checkpoint",
                ),
                CourseRecord::new("st202", "ST 202", "Probability & Statistics", 15, 18, ""),
                CourseRecord::new(
                    "hu105",
                    "HU 105",
                    "Technical Writing",
                    14,
                    16,
                    "Draft peer review complete",
                ),
                CourseRecord::new(
                    "cs340",
                    "CS 340",
                    "Database Internals",
                    15,
                    20,
                    "On exact 75% threshold",
                ),
            ],
            query_gen: 1,
            writes: BTreeMap::new(),
            write_order: VecDeque::new(),
            applied_writes: 0,
        }
    }

    fn student_b() -> Self {
        Self {
            courses: vec![
                CourseRecord::new(
                    "bi101",
                    "BI 101",
                    "Cellular Biology",
                    17,
                    20,
                    "Microscopy report submitted",
                ),
                CourseRecord::new(
                    "ch210",
                    "CH 210",
                    "Organic Chemistry",
                    13,
                    20,
                    "Recitation attendance needed",
                ),
                CourseRecord::new("ph120", "PH 120", "Classical Mechanics", 18, 22, ""),
                CourseRecord::new(
                    "ma205",
                    "MA 205",
                    "Multivariable Calculus",
                    16,
                    18,
                    "Vector fields quiz next week",
                ),
                CourseRecord::new("ec115", "EC 115", "Microeconomics", 15, 18, ""),
                CourseRecord::new(
                    "ps140",
                    "PS 140",
                    "Cognitive Psychology",
                    19,
                    20,
                    "Seminar notes updated",
                ),
            ],
            query_gen: 1,
            writes: BTreeMap::new(),
            write_order: VecDeque::new(),
            applied_writes: 0,
        }
    }

    fn evict_settled_writes(&mut self, max_len: usize) {
        while self.writes.len() > max_len {
            let Some(pos) = self.write_order.iter().position(|op_id| {
                self.writes
                    .get(op_id)
                    .is_none_or(|record| !record.reconciliation_pending)
            }) else {
                break;
            };
            if let Some(op_id) = self.write_order.remove(pos) {
                self.writes.remove(&op_id);
            }
        }
    }

    fn admit_new_write(&mut self) -> Result<(), ModuleFault> {
        let cap = MAX_RETAINED_WRITES_PER_ACCOUNT;
        if self.writes.len() >= cap {
            self.evict_settled_writes(cap.saturating_sub(1));
        }
        if self.writes.len() >= cap {
            return Err(ModuleFault::limit(
                "pending write reconciliation limit reached",
            ));
        }
        Ok(())
    }

    fn record_write(&mut self, op_id: String, record: WriteRecord) {
        self.writes.insert(op_id.clone(), record);
        self.write_order.push_back(op_id);
        self.evict_settled_writes(MAX_RETAINED_WRITES_PER_ACCOUNT);
    }

    fn build_snapshot(
        &self,
        account: &str,
        status: repo::CoursesResultStatus,
        query_gen: i64,
    ) -> repo::CoursesResult {
        let courses: Vec<repo::CoursesResultCourses> =
            self.courses.iter().map(CourseRecord::to_wire).collect();
        let total_courses = courses.len() as i64;
        let below_target = courses
            .iter()
            .filter(|course| course.percent < ATTENDANCE_TARGET_PERCENT)
            .count() as i64;
        repo::CoursesResult {
            query_gen,
            account: account.to_owned(),
            status,
            total_courses,
            below_target,
            courses,
        }
    }
}

struct SessionEntry {
    account: String,
    status: repo::CoursesResultStatus,
    stream_version: u64,
    released: bool,
    released_count: usize,
    streams: Vec<Sender<repo::CoursesResult>>,
    stream_cancels: Arc<AtomicUsize>,
}

impl SessionEntry {
    fn new(account: String) -> Self {
        Self {
            account,
            status: repo::CoursesResultStatus::Ready,
            stream_version: 1,
            released: false,
            released_count: 0,
            streams: Vec::new(),
            stream_cancels: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn status_name(&self) -> &'static str {
        match self.status {
            repo::CoursesResultStatus::Ready => "ready",
            repo::CoursesResultStatus::Stale => "stale",
            repo::CoursesResultStatus::Offline => "offline",
        }
    }

    fn broadcast(&mut self, snapshot: repo::CoursesResult) {
        if self.released {
            return;
        }
        self.stream_version = self.stream_version.saturating_add(1);
        let version = self.stream_version;
        self.streams.retain(|sender| {
            if sender.is_closed() {
                return false;
            }
            sender
                .try_send(Update::Snapshot {
                    version,
                    value: snapshot.clone(),
                })
                .is_ok()
        });
    }

    fn close_streams(&mut self) {
        let streams = std::mem::take(&mut self.streams);
        for sender in streams {
            let _ = sender.try_send(Update::Closed(None));
        }
    }
}

struct TrackingStreamControl {
    cancels: Arc<AtomicUsize>,
}

impl StreamControl for TrackingStreamControl {
    fn cancel(&mut self) {
        self.cancels.fetch_add(1, Ordering::AcqRel);
    }
}

struct InnerState {
    accounts: BTreeMap<String, AccountStore>,
    next_op_seq: u64,
    next_write_fault: Option<NextWriteFault>,
    sessions: BTreeMap<(ContextGen, HandleRef), SessionEntry>,
    session_order: VecDeque<(ContextGen, HandleRef)>,
    grant_changes: VecDeque<(ContextGen, GrantEpoch, BTreeSet<String>)>,
    session_changes: VecDeque<(ContextGen, SessionGen)>,
}

impl Default for InnerState {
    fn default() -> Self {
        let mut accounts = BTreeMap::new();
        accounts.insert("student-a".to_owned(), AccountStore::student_a());
        accounts.insert("student-b".to_owned(), AccountStore::student_b());
        Self {
            accounts,
            next_op_seq: 0,
            next_write_fault: None,
            sessions: BTreeMap::new(),
            session_order: VecDeque::new(),
            grant_changes: VecDeque::new(),
            session_changes: VecDeque::new(),
        }
    }
}

impl InnerState {
    fn prune_released_sessions(&mut self) {
        let mut released_count = self
            .sessions
            .values()
            .filter(|entry| entry.released)
            .count();
        while released_count > MAX_RETAINED_RELEASED_SESSIONS {
            let Some(pos) = self
                .session_order
                .iter()
                .position(|key| self.sessions.get(key).is_none_or(|entry| entry.released))
            else {
                break;
            };
            if let Some(key) = self.session_order.remove(pos)
                && self.sessions.remove(&key).is_some_and(|e| e.released)
            {
                released_count = released_count.saturating_sub(1);
            }
        }
    }

    fn push_grant_change(&mut self, item: (ContextGen, GrantEpoch, BTreeSet<String>)) {
        self.grant_changes.push_back(item);
        while self.grant_changes.len() > MAX_RETAINED_GRANT_CHANGES {
            self.grant_changes.pop_front();
        }
    }

    fn push_session_change(&mut self, item: (ContextGen, SessionGen)) {
        self.session_changes.push_back(item);
        while self.session_changes.len() > MAX_RETAINED_SESSION_CHANGES {
            self.session_changes.pop_front();
        }
    }

    fn broadcast_account(&mut self, account: &str) {
        let Some(store) = self.accounts.get(account) else {
            return;
        };
        let query_gen = store.query_gen;
        let keys: Vec<(ContextGen, HandleRef)> = self
            .sessions
            .iter()
            .filter(|(_, entry)| !entry.released && entry.account == account)
            .map(|(&key, _)| key)
            .collect();
        for key in keys {
            if let Some(entry) = self.sessions.get_mut(&key) {
                let status = entry.status.clone();
                let snapshot = store.build_snapshot(account, status, query_gen);
                entry.broadcast(snapshot);
            }
        }
    }
}

/// Shared observable repository store injected into [`TrackerRepoPlugin`].
#[derive(Clone, Default)]
pub struct TrackerRepoState {
    inner: Arc<Mutex<InnerState>>,
}

impl TrackerRepoState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn session_snapshots(&self) -> Vec<SessionSnapshot> {
        let state = lock(&self.inner);
        state
            .session_order
            .iter()
            .filter_map(|&(context, handle)| {
                let entry = state.sessions.get(&(context, handle))?;
                let query_gen = state
                    .accounts
                    .get(&entry.account)
                    .map_or(0, |store| store.query_gen);
                Some(SessionSnapshot {
                    context,
                    handle,
                    account: entry.account.clone(),
                    status: entry.status_name().to_owned(),
                    query_gen,
                    released: entry.released,
                    released_count: entry.released_count,
                    live_streams: entry.streams.iter().filter(|s| !s.is_closed()).count(),
                    stream_cancels: entry.stream_cancels.load(Ordering::Acquire),
                })
            })
            .collect()
    }

    pub fn for_account(&self, account: &str) -> Vec<SessionSnapshot> {
        self.session_snapshots()
            .into_iter()
            .filter(|snap| snap.account == account)
            .collect()
    }

    pub fn total_writes_applied(&self, account: &str) -> usize {
        let state = lock(&self.inner);
        state
            .accounts
            .get(account)
            .map_or(0, |store| store.applied_writes)
    }

    pub fn course_state(
        &self,
        account: &str,
        course_id: &str,
    ) -> Option<repo::CoursesResultCourses> {
        let state = lock(&self.inner);
        state
            .accounts
            .get(account)?
            .courses
            .iter()
            .find(|course| course.id == course_id)
            .map(CourseRecord::to_wire)
    }

    pub fn grant_changes(&self) -> Vec<(ContextGen, GrantEpoch, BTreeSet<String>)> {
        lock(&self.inner).grant_changes.iter().cloned().collect()
    }

    pub fn session_changes(&self) -> Vec<(ContextGen, SessionGen)> {
        lock(&self.inner).session_changes.iter().copied().collect()
    }

    pub fn retained_write_count(&self, account: &str) -> usize {
        let state = lock(&self.inner);
        state
            .accounts
            .get(account)
            .map_or(0, |store| store.writes.len())
    }

    pub fn pending_reconciliation_count(&self, account: &str) -> usize {
        let state = lock(&self.inner);
        state.accounts.get(account).map_or(0, |store| {
            store
                .writes
                .values()
                .filter(|record| record.reconciliation_pending)
                .count()
        })
    }

    pub fn retained_session_count(&self) -> usize {
        lock(&self.inner).sessions.len()
    }

    /// Injects a one-shot post-dispatch fault before the next `mark_attendance` commits.
    pub fn fail_next_write_before_commit(&self, fault: ModuleFault) {
        lock(&self.inner).next_write_fault = Some(NextWriteFault::BeforeCommit(fault));
    }

    /// Injects a one-shot post-dispatch fault after the next `mark_attendance` commits.
    pub fn fail_next_write_after_commit(&self, fault: ModuleFault) {
        lock(&self.inner).next_write_fault = Some(NextWriteFault::AfterCommit(fault));
    }
}

/// External plugin registering `@tracker/repo`.
pub struct TrackerRepoPlugin {
    state: TrackerRepoState,
    spec: ModuleSpec,
}

impl Default for TrackerRepoPlugin {
    fn default() -> Self {
        Self::new(TrackerRepoState::new())
    }
}

impl TrackerRepoPlugin {
    pub fn new(state: TrackerRepoState) -> Self {
        Self {
            state,
            spec: repo::spec(),
        }
    }

    pub fn state(&self) -> &TrackerRepoState {
        &self.state
    }
}

impl Plugin for TrackerRepoPlugin {
    fn id(&self) -> &str {
        repo::NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(RepoFactory {
            state: self.state.clone(),
            spec: self.spec.clone(),
        }));
        registrar.script(repo::SCRIPT);
        Ok(())
    }
}

struct RepoFactory {
    state: TrackerRepoState,
    spec: ModuleSpec,
}

impl ModuleFactory for RepoFactory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(RepoModuleInstance(RepoAdapter(RepoInstance {
            state: self.state.clone(),
            context: scope.context,
        }))))
    }
}

struct RepoInstance {
    state: TrackerRepoState,
    context: ContextGen,
}

impl RepoModule for RepoInstance {
    fn open_session(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::OpenSessionArgs,
    ) -> Result<repo::OpenSessionResult, ModuleFault> {
        let account_id = args.account_id.trim();
        if account_id.is_empty() {
            return Err(ModuleFault::invalid_argument(
                "account_id must not be empty",
            ));
        }
        {
            let state = lock(&self.state.inner);
            if !state.accounts.contains_key(account_id) {
                return Err(ModuleFault::invalid_argument("unknown account"));
            }
        }
        let handle = cx.register_handle("session", &["tracker.read"])?;
        let mut state = lock(&self.state.inner);
        state.sessions.insert(
            (self.context, handle),
            SessionEntry::new(account_id.to_owned()),
        );
        state.session_order.push_back((self.context, handle));
        state.prune_released_sessions();
        Ok(handle)
    }

    fn courses(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::CoursesArgs,
    ) -> Result<Stream<repo::CoursesResult>, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let (initial, cancels) = {
            let state = lock(&self.state.inner);
            let entry = state
                .sessions
                .get(&(self.context, args.session))
                .ok_or_else(|| ModuleFault::stale_handle("repository session not found"))?;
            if entry.released {
                return Err(ModuleFault::stale_handle(
                    "repository session already closed",
                ));
            }
            let store = state
                .accounts
                .get(&entry.account)
                .ok_or_else(|| ModuleFault::unavailable("account store missing"))?;
            let snapshot =
                store.build_snapshot(&entry.account, entry.status.clone(), store.query_gen);
            (
                (entry.stream_version, snapshot),
                entry.stream_cancels.clone(),
            )
        };
        let shared = self.state.clone();
        let context = self.context;
        let handle = args.session;
        Stream::state(Some(initial), move |sender, _cancel| {
            let mut state = lock(&shared.inner);
            if let Some(entry) = state.sessions.get_mut(&(context, handle)) {
                if entry.released {
                    let _ = sender.try_send(Update::Closed(None));
                } else {
                    entry.streams.retain(|existing| !existing.is_closed());
                    entry.streams.push(sender);
                }
            } else {
                let _ = sender.try_send(Update::Closed(None));
            }
            Box::new(TrackingStreamControl { cancels })
        })
    }

    fn refresh(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::RefreshArgs,
    ) -> Result<Pending<repo::RefreshResult>, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let shared = self.state.clone();
        let context = self.context;
        let handle = args.session;
        let simulate_offline = args.simulate_offline.unwrap_or(false);
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("refresh cancelled"));
            }
            let mut state = lock(&shared.inner);
            let account = {
                let entry = state
                    .sessions
                    .get(&(context, handle))
                    .ok_or_else(|| ModuleFault::stale_handle("repository session not found"))?;
                if entry.released {
                    return Err(ModuleFault::stale_handle(
                        "repository session already closed",
                    ));
                }
                entry.account.clone()
            };
            let query_gen = {
                let store = state
                    .accounts
                    .get_mut(&account)
                    .ok_or_else(|| ModuleFault::unavailable("account store missing"))?;
                store.query_gen = store.query_gen.saturating_add(1);
                store.query_gen
            };
            let (next_stream_status, reply_status) = if simulate_offline {
                (
                    repo::CoursesResultStatus::Stale,
                    repo::RefreshResultStatus::OfflineCached,
                )
            } else {
                (
                    repo::CoursesResultStatus::Ready,
                    repo::RefreshResultStatus::Refreshed,
                )
            };
            let snapshot = {
                let store = state
                    .accounts
                    .get(&account)
                    .ok_or_else(|| ModuleFault::unavailable("account store missing"))?;
                store.build_snapshot(&account, next_stream_status.clone(), query_gen)
            };
            if let Some(entry) = state.sessions.get_mut(&(context, handle)) {
                entry.status = next_stream_status;
                entry.broadcast(snapshot);
            }
            Ok(repo::RefreshResult {
                query_gen,
                status: reply_status,
            })
        }))
    }

    fn mark_attendance(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::MarkAttendanceArgs,
    ) -> Result<Pending<repo::MarkAttendanceResult>, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        if args.delta_attended < 0 || args.delta_held < args.delta_attended {
            return Err(ModuleFault::invalid_argument(
                "delta_attended must be >= 0 and delta_held must be >= delta_attended",
            ));
        }
        if args.op_id.trim().is_empty() {
            return Err(ModuleFault::invalid_argument("op_id must not be empty"));
        }
        if args.course_id.trim().is_empty() {
            return Err(ModuleFault::invalid_argument("course_id must not be empty"));
        }
        let shared = self.state.clone();
        let context = self.context;
        let handle = args.session;
        let payload = WritePayload {
            course_id: args.course_id,
            delta_attended: args.delta_attended,
            delta_held: args.delta_held,
            note: args.note,
        };
        let op_id = args.op_id;
        let simulate_unknown = args.simulate_unknown.unwrap_or(false);

        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("mark_attendance cancelled"));
            }
            let mut state = lock(&shared.inner);
            let account = {
                let entry = state
                    .sessions
                    .get(&(context, handle))
                    .ok_or_else(|| ModuleFault::stale_handle("repository session not found"))?;
                if entry.released {
                    return Err(ModuleFault::stale_handle(
                        "repository session already closed",
                    ));
                }
                entry.account.clone()
            };

            let injected_fault = state.next_write_fault.take();
            if let Some(NextWriteFault::BeforeCommit(fault)) = injected_fault {
                return Err(fault);
            }
            let post_commit_fault = match injected_fault {
                Some(NextWriteFault::AfterCommit(fault)) => Some(fault),
                _ => None,
            };

            let (result, should_broadcast) = {
                let store = state
                    .accounts
                    .get_mut(&account)
                    .ok_or_else(|| ModuleFault::unavailable("account store missing"))?;

                if let Some(existing) = store.writes.get_mut(&op_id) {
                    if existing.payload != payload {
                        return Err(ModuleFault::invalid_argument(
                            "op_id already used with a different write payload",
                        ));
                    }
                    let outcome = match existing.outcome {
                        WriteOutcome::Confirmed => repo::MarkAttendanceResultOutcome::Confirmed,
                        WriteOutcome::Rejected => repo::MarkAttendanceResultOutcome::Rejected,
                    };
                    let version = existing.version;
                    let mut broadcast = false;
                    if existing.reconciliation_pending && !simulate_unknown {
                        existing.reconciliation_pending = false;
                        broadcast = existing.outcome == WriteOutcome::Confirmed;
                        store.evict_settled_writes(MAX_RETAINED_WRITES_PER_ACCOUNT);
                    }
                    (
                        repo::MarkAttendanceResult {
                            op_id: op_id.clone(),
                            outcome,
                            version,
                        },
                        broadcast,
                    )
                } else {
                    store.admit_new_write()?;
                    if let Some(course) = store
                        .courses
                        .iter_mut()
                        .find(|course| course.id == payload.course_id)
                    {
                        course.attended = course.attended.saturating_add(payload.delta_attended);
                        course.held = course.held.saturating_add(payload.delta_held);
                        if let Some(next_note) = payload.note.clone() {
                            course.note = next_note;
                        }
                        course.version = course.version.saturating_add(1);
                        let version = course.version;
                        store.query_gen = store.query_gen.saturating_add(1);
                        store.applied_writes = store.applied_writes.saturating_add(1);
                        let reconciliation_pending =
                            simulate_unknown || post_commit_fault.is_some();
                        store.record_write(
                            op_id.clone(),
                            WriteRecord {
                                payload,
                                outcome: WriteOutcome::Confirmed,
                                version,
                                reconciliation_pending,
                            },
                        );
                        if let Some(fault) = post_commit_fault {
                            return Err(fault);
                        }
                        let reply_outcome = if simulate_unknown {
                            repo::MarkAttendanceResultOutcome::Unknown
                        } else {
                            repo::MarkAttendanceResultOutcome::Confirmed
                        };
                        (
                            repo::MarkAttendanceResult {
                                op_id: op_id.clone(),
                                outcome: reply_outcome,
                                version,
                            },
                            !simulate_unknown,
                        )
                    } else {
                        store.record_write(
                            op_id.clone(),
                            WriteRecord {
                                payload,
                                outcome: WriteOutcome::Rejected,
                                version: 0,
                                reconciliation_pending: false,
                            },
                        );
                        (
                            repo::MarkAttendanceResult {
                                op_id: op_id.clone(),
                                outcome: repo::MarkAttendanceResultOutcome::Rejected,
                                version: 0,
                            },
                            false,
                        )
                    }
                }
            };

            if should_broadcast {
                state.broadcast_account(&account);
            }
            Ok(result)
        }))
    }

    fn reconcile_write(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::ReconcileWriteArgs,
    ) -> Result<Pending<repo::ReconcileWriteResult>, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        if args.op_id.trim().is_empty() {
            return Err(ModuleFault::invalid_argument("op_id must not be empty"));
        }
        let shared = self.state.clone();
        let context = self.context;
        let handle = args.session;
        let op_id = args.op_id;
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("reconcile_write cancelled"));
            }
            let mut state = lock(&shared.inner);
            let account = {
                let entry = state
                    .sessions
                    .get(&(context, handle))
                    .ok_or_else(|| ModuleFault::stale_handle("repository session not found"))?;
                if entry.released {
                    return Err(ModuleFault::stale_handle(
                        "repository session already closed",
                    ));
                }
                entry.account.clone()
            };
            let outcome = {
                let store = state
                    .accounts
                    .get_mut(&account)
                    .ok_or_else(|| ModuleFault::unavailable("account store missing"))?;
                let outcome = match store.writes.get_mut(&op_id) {
                    Some(record) => {
                        record.reconciliation_pending = false;
                        match record.outcome {
                            WriteOutcome::Confirmed => repo::ReconcileWriteResultOutcome::Confirmed,
                            WriteOutcome::Rejected => repo::ReconcileWriteResultOutcome::Rejected,
                        }
                    }
                    None => repo::ReconcileWriteResultOutcome::NotSent,
                };
                store.evict_settled_writes(MAX_RETAINED_WRITES_PER_ACCOUNT);
                outcome
            };
            if outcome == repo::ReconcileWriteResultOutcome::Confirmed {
                state.broadcast_account(&account);
            }
            Ok(repo::ReconcileWriteResult { op_id, outcome })
        }))
    }

    fn close_session(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::CloseSessionArgs,
    ) -> Result<repo::CloseSessionResult, ModuleFault> {
        cx.close_handle(args.session)?;
        Ok(true)
    }

    fn next_op_id(
        &mut self,
        cx: &mut Call<'_>,
        args: repo::NextOpIdArgs,
    ) -> Result<repo::NextOpIdResult, ModuleFault> {
        cx.verify_handle(args.session, "session")?;
        let course_id = args.course_id.trim();
        if course_id.is_empty() {
            return Err(ModuleFault::invalid_argument("course_id must not be empty"));
        }
        let mut state = lock(&self.state.inner);
        let account = {
            let entry = state
                .sessions
                .get(&(self.context, args.session))
                .ok_or_else(|| ModuleFault::stale_handle("repository session not found"))?;
            if entry.released {
                return Err(ModuleFault::stale_handle(
                    "repository session already closed",
                ));
            }
            entry.account.clone()
        };
        state.next_op_seq = state.next_op_seq.saturating_add(1);
        Ok(format!("{account}-{course_id}-{}", state.next_op_seq))
    }

    fn on_session_change(&mut self, session: SessionGen) {
        lock(&self.state.inner).push_session_change((self.context, session));
    }
}

struct RepoModuleInstance(RepoAdapter<RepoInstance>);

impl Module for RepoModuleInstance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn release_handle(&mut self, handle: HandleRef) {
        let context = self.0.0.context;
        let mut state = lock(&self.0.0.state.inner);
        if let Some(entry) = state.sessions.get_mut(&(context, handle))
            && !entry.released
        {
            entry.released = true;
            entry.released_count += 1;
            entry.close_streams();
            state.prune_released_sessions();
        }
    }

    fn on_grants_changed(&mut self, epoch: GrantEpoch, grants: &BTreeSet<String>) {
        let context = self.0.0.context;
        let mut state = lock(&self.0.0.state.inner);
        state.push_grant_change((context, epoch, grants.clone()));
        if !grants.contains("tracker.read") {
            let keys: Vec<(ContextGen, HandleRef)> = state
                .sessions
                .keys()
                .filter(|&&(ctx, _)| ctx == context)
                .copied()
                .collect();
            for key in keys {
                if let Some(entry) = state.sessions.get_mut(&key) {
                    entry.status = repo::CoursesResultStatus::Offline;
                    entry.close_streams();
                }
            }
        }
    }
}
