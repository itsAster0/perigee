//! Tables whose rows stay in Rust (`@perigee/table`).
//!
//! A script holds a handle and asks for the page that it shows. Filtering, searching, sorting and
//! totals run over columns here, in one call, instead of over Lua tables.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod load;
mod rows;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use perigee_sdk::{
    Call, CancelFlag, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, Reply,
    SDK_VERSION, StreamControl,
};
use perigee_types::{HandleRef, ModuleFault, ModuleSpec, OpId, SessionGen, Value, VersionRange};

use crate::modules::{Pending, Sender, Stream, TableAdapter, TableModule, Update, table};
use crate::rows::{Budget, Condition, FieldKind, Filter, Rows, SortBy, Test};

const RESOURCE: &str = "table";
const PAGE: usize = 100;

/// The plugin. Opt in by adding it to the engine.
#[derive(Clone, Debug)]
pub struct TablePlugin {
    max_bytes: usize,
}

impl Default for TablePlugin {
    fn default() -> Self {
        Self {
            max_bytes: 16 << 20,
        }
    }
}

impl TablePlugin {
    /// What all tables of one screen may hold together. 16 MB by default.
    pub fn max_bytes(mut self, bytes: usize) -> Self {
        self.max_bytes = bytes;
        self
    }
}

impl Plugin for TablePlugin {
    fn id(&self) -> &str {
        table::NAME
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar<'_>) -> Result<(), PluginError> {
        registrar.module(Arc::new(Factory {
            spec: table::spec(),
            max_bytes: self.max_bytes,
        }));
        registrar.script(table::SCRIPT);
        Ok(())
    }
}

struct Factory {
    spec: ModuleSpec,
    max_bytes: usize,
}

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.spec
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(Instance(TableAdapter(Tables {
            open: BTreeMap::new(),
            budget: Budget::new(self.max_bytes),
        }))))
    }
}

/// Shared with the workers that load into it.
struct Shared {
    rows: Rows,
    version: i64,
    watchers: Vec<Sender<table::WatchResult>>,
    closed: bool,
}

impl Shared {
    fn state(&self) -> table::WatchResult {
        table::WatchResult {
            version: self.version,
            count: self.rows.len() as i64,
        }
    }

    fn changed(&mut self) {
        self.version += 1;
        let (version, state) = (self.version as u64, self.state());
        self.watchers.retain(|watcher| {
            !watcher.is_closed()
                && (watcher.try_send(Update::Snapshot {
                    version,
                    value: state.clone(),
                }))
                .is_ok()
        });
    }
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Tables {
    open: BTreeMap<HandleRef, Arc<Mutex<Shared>>>,
    budget: Budget,
}

impl Tables {
    /// The engine already verified the handle.
    fn table(&self, handle: HandleRef) -> Result<&Arc<Mutex<Shared>>, ModuleFault> {
        (self.open.get(&handle)).ok_or_else(|| ModuleFault::stale_handle("the table is closed"))
    }
}

fn size(value: Option<i64>, default: usize) -> Result<usize, ModuleFault> {
    value.map_or(Ok(default), |value| {
        usize::try_from(value)
            .map_err(|_| ModuleFault::invalid_argument("offset and limit can't be negative"))
    })
}

/// The generated types of `where` differ by operation and have the same parts.
macro_rules! filter {
    ($args:expr, $op:path) => {{
        use $op as Op;
        Filter {
            conditions: ($args.r#where.unwrap_or_default().into_iter())
                .map(|it| Condition {
                    field: it.field,
                    test: match it.op {
                        Op::Eq => Test::Eq,
                        Op::Ne => Test::Ne,
                        Op::Lt => Test::Lt,
                        Op::Le => Test::Le,
                        Op::Gt => Test::Gt,
                        Op::Ge => Test::Ge,
                    },
                    value: it.value,
                })
                .collect(),
            search: ($args.search).map(|search| (search.text, search.fields)),
        }
    }};
}

struct NoControl;

impl StreamControl for NoControl {
    // A closed sender leaves the list with the next change.
    fn cancel(&mut self) {}
}

impl TableModule for Tables {
    fn create(
        &mut self,
        cx: &mut Call<'_>,
        args: table::CreateArgs,
    ) -> Result<table::CreateResult, ModuleFault> {
        let fields = (args.fields.into_iter())
            .map(|(name, kind)| {
                let kind = match kind {
                    table::CreateArgsFields::Number => FieldKind::Number,
                    table::CreateArgsFields::String => FieldKind::String,
                    table::CreateArgsFields::Boolean => FieldKind::Boolean,
                };
                (name, kind)
            })
            .collect();
        let rows = Rows::new(fields, &args.key, self.budget.clone())?;
        let handle = cx.register_handle(RESOURCE, &[])?;
        let shared = Shared {
            rows,
            version: 1,
            watchers: Vec::new(),
            closed: false,
        };
        self.open.insert(handle, Arc::new(Mutex::new(shared)));
        Ok(handle)
    }

    fn upsert(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::UpsertArgs,
    ) -> Result<table::UpsertResult, ModuleFault> {
        let mut shared = lock(self.table(args.table)?);
        let drafts = (args.rows.into_iter())
            .map(|row| shared.rows.draft(row))
            .collect::<Result<Vec<_>, _>>()?;
        let count = drafts.len();
        if shared.rows.upsert(drafts)? {
            shared.changed();
        }
        Ok(count as i64)
    }

    fn load_json(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::LoadJsonArgs,
    ) -> Result<Pending<table::LoadJsonResult>, ModuleFault> {
        let table = self.table(args.table)?.clone();
        let (shape, mut next) = {
            let shared = lock(&table);
            let shape = load::Shape {
                names: shared.rows.names().to_vec(),
                kinds: shared.rows.kinds(),
            };
            let replace = args.replace.unwrap_or(false);
            (shape, replace.then(|| shared.rows.like()))
        };
        Ok(Pending::worker(move |cancel: CancelFlag| {
            // Only the merge holds up the screen.
            let mut drafts = load::rows(&args.json, args.path.as_deref(), &shape, &cancel)?;
            let count = drafts.len();
            if let Some(next) = &mut next {
                next.upsert(std::mem::take(&mut drafts))?;
            }
            let mut shared = lock(&table);
            if shared.closed || cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("the table is closed"));
            }
            let changed = match &mut next {
                None => shared.rows.upsert(drafts)?,
                Some(next) => {
                    let differs = !shared.rows.same(next);
                    if differs {
                        std::mem::swap(&mut shared.rows, next);
                    }
                    differs
                }
            };
            if changed {
                shared.changed();
            }
            // The rows that were replaced go after the lock.
            drop(shared);
            Ok(count as i64)
        }))
    }

    fn remove(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::RemoveArgs,
    ) -> Result<table::RemoveResult, ModuleFault> {
        let mut shared = lock(self.table(args.table)?);
        let count = shared.rows.remove(&args.keys);
        if count > 0 {
            shared.changed();
        }
        Ok(count as i64)
    }

    fn query(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::QueryArgs,
    ) -> Result<table::QueryResult, ModuleFault> {
        let offset = size(args.offset, 0)?;
        let limit = size(args.limit, PAGE)?;
        let filter = filter!(args, table::QueryArgsWhereOp);
        let sort: Vec<_> = (args.sort.unwrap_or_default().into_iter())
            .map(|by| SortBy {
                field: by.field,
                descending: by.descending.unwrap_or(false),
            })
            .collect();
        let mut shared = lock(self.table(args.table)?);
        let columns = shared.rows.pick(args.fields.as_deref())?;
        let (total, page) = shared.rows.select(&filter, &sort, offset, limit)?;
        Ok(table::QueryResult {
            total: total as i64,
            rows: (page.into_iter())
                .map(|id| shared.rows.row(id, &columns))
                .collect(),
        })
    }

    fn get(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::GetArgs,
    ) -> Result<table::GetResult, ModuleFault> {
        Ok(lock(self.table(args.table)?).rows.get(&args.key))
    }

    fn totals(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::TotalsArgs,
    ) -> Result<table::TotalsResult, ModuleFault> {
        let filter = filter!(args, table::TotalsArgsWhereOp);
        let totals = lock(self.table(args.table)?)
            .rows
            .totals(&args.field, &filter)?;
        Ok(table::TotalsResult {
            count: totals.count as i64,
            sum: totals.sum,
            min: totals.min,
            max: totals.max,
        })
    }

    fn watch(
        &mut self,
        _cx: &mut Call<'_>,
        args: table::WatchArgs,
    ) -> Result<Stream<table::WatchResult>, ModuleFault> {
        let table = self.table(args.table)?.clone();
        let (seen, state) = {
            let shared = lock(&table);
            (shared.version, shared.state())
        };
        Stream::state(Some((seen as u64, state)), move |sender, _cancel| {
            let mut shared = lock(&table);
            if shared.closed {
                let _ = sender.try_send(Update::Closed(None));
            } else {
                // A worker may have finished since the first value was read.
                if shared.version != seen {
                    let _ = sender.try_send(Update::Snapshot {
                        version: shared.version as u64,
                        value: shared.state(),
                    });
                }
                shared.watchers.push(sender);
            }
            Box::new(NoControl)
        })
    }

    fn close(
        &mut self,
        cx: &mut Call<'_>,
        args: table::CloseArgs,
    ) -> Result<table::CloseResult, ModuleFault> {
        cx.close_handle(args.table)?;
        Ok(true)
    }
}

/// Adds the end of a handle to what the generated adapter forwards.
struct Instance(TableAdapter<Tables>);

impl Module for Instance {
    fn call(&mut self, cx: &mut Call<'_>, op: OpId, args: Value) -> Result<Reply, ModuleFault> {
        self.0.call(cx, op, args)
    }

    fn on_session_change(&mut self, session: SessionGen) {
        self.0.on_session_change(session);
    }

    fn release_handle(&mut self, handle: HandleRef) {
        let Some(table) = self.0.0.open.remove(&handle) else {
            return;
        };
        let mut shared = lock(&table);
        shared.closed = true;
        for watcher in std::mem::take(&mut shared.watchers) {
            let _ = watcher.try_send(Update::Closed(None));
        }
        // A worker that still loads keeps only an empty table alive.
        shared.rows.clear();
    }
}
