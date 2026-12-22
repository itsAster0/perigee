//! Numbers that an app can change without an update: the limits of the engine and the settings of
//! plugins, by name. What a pack saves counts at once where that is safe, and from the next start
//! on otherwise.
//!
//! The host decides which names may change and how far. If the app doesn't start well with saved
//! numbers, they are dropped, so a bad number can't lock its users out.
#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;
mod store;

use modules::{Pending, TuningAdapter, TuningModule, tuning::*};
use perigee_sdk::limits::{InvalidLimit, Limits, LiveTurns};
use perigee_sdk::{
    Call, ContextScope, LifecycleEvent, Module, ModuleFactory, Observer, Plugin, PluginError,
    Registrar, SDK_VERSION,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use store::{Saved, Store};

/// After this many starts without a screen that works, saved numbers are dropped.
const MAX_UNPROVEN: u32 = 3;
/// What names of the engine's limits start with. The rest is a field of [`Limits`].
const LIMITS: &str = "limits";
/// Limits that may change between two turns. The others were divided up when the app started or
/// may already be used beyond a lower number.
const TURNS: [&str; 4] = [
    "limits.turn_ms",
    "limits.turn_elapsed_ms",
    "limits.first_turn_ms",
    "limits.first_turn_elapsed_ms",
];

/// Numbers by name.
pub type Values = BTreeMap<String, f64>;

/// The numbers of this process. Clones share them.
#[derive(Clone)]
pub struct Tuning(Arc<Shared>);

struct Shared {
    base: Limits,
    allowed: BTreeMap<String, RangeInclusive<f64>>,
    built_in: Values,
    /// Shared with every engine that got [`Tuning::limits`].
    turns: LiveTurns,
    store: Store,
    /// By section.
    followers: Mutex<BTreeMap<String, Follower>>,
    /// Held during a whole change, so that two of them can't mix.
    state: Mutex<State>,
}

type Follower = Arc<dyn Fn(&str, Option<f64>) -> bool + Send + Sync>;

struct State {
    /// What counts for this run, without anything that isn't allowed.
    now: Values,
    saved: Saved,
    /// Whether this run still has to prove that the app works with the saved numbers.
    on_trial: bool,
    has_screen: bool,
}

pub struct TuningBuilder {
    file: PathBuf,
    base: Limits,
    allowed: BTreeMap<String, RangeInclusive<f64>>,
    built_in: Values,
}

impl TuningBuilder {
    /// The app's own limits. The defaults if it never says.
    pub fn limits(mut self, limits: Limits) -> Self {
        self.base = limits;
        self
    }

    /// Lets packs with the `tuning.write` grant change a number within a range. Engine limits are
    /// called `limits.` and their field, such as `limits.turn_ms`.
    pub fn allow(mut self, name: impl Into<String>, range: RangeInclusive<f64>) -> Self {
        self.allowed.insert(name.into(), range);
        self
    }

    /// Allows every setting of a plugin, as `section.name`.
    pub fn allow_all(mut self, section: &str, names: &[(&str, RangeInclusive<f64>)]) -> Self {
        for (name, range) in names {
            self = self.allow(format!("{section}.{name}"), range.clone());
        }
        self
    }

    /// The numbers that `perigee build --tune` or `perigee.json` put into this build, which are
    /// `option_env!("PERIGEE_TUNING")` in the bridge. They need no permission, and saved numbers
    /// win over them.
    pub fn built_in(mut self, text: Option<&str>) -> Self {
        for part in text
            .unwrap_or("")
            .split(',')
            .filter(|part| !part.is_empty())
        {
            let pair = part.split_once('=');
            match pair.and_then(|(name, value)| Some((name, value.parse::<f64>().ok()?))) {
                Some((name, value)) if value.is_finite() => {
                    self.built_in.insert(name.to_owned(), value);
                }
                _ => tracing::warn!(target: "perigee.tuning", "`{part}` isn't name=number"),
            }
        }
        self
    }

    /// Reads the saved numbers. Do it once, before the engine starts, and give the engine
    /// [`Tuning::limits`]. Without a readable file nothing is changed.
    pub fn open(self) -> Tuning {
        let store = Store(self.file);
        let mut saved = store.read().unwrap_or_else(|error| {
            tracing::warn!(target: "perigee.tuning", "can't read: {}", error.kind());
            Saved::default()
        });
        let on_trial = !saved.values.is_empty();
        if on_trial {
            saved.unproven += 1;
            if saved.unproven > MAX_UNPROVEN {
                tracing::warn!(target: "perigee.tuning", "dropped numbers that kept the app from starting");
                saved = Saved {
                    reverted: true,
                    ..Saved::default()
                };
            }
            if let Err(error) = store.write(&saved) {
                // Nobody would notice that the app doesn't start, so better not to try.
                tracing::warn!(target: "perigee.tuning", "can't write: {}", error.kind());
                saved.values.clear();
            }
        }
        let mut now = self.built_in.clone();
        for (name, value) in &saved.values {
            // An update may have narrowed what is allowed.
            if (self.allowed.get(name)).is_some_and(|range| range.contains(value)) {
                now.insert(name.clone(), *value);
            }
        }
        if let Err(error) = limits_with(&self.base, &now) {
            tracing::warn!(target: "perigee.tuning", "{error}; using the app's own limits");
            now.retain(|name, _| !is_limit(name));
        }
        Tuning(Arc::new(Shared {
            turns: self.base.live_turns.clone(),
            base: self.base,
            allowed: self.allowed,
            built_in: self.built_in,
            store,
            followers: Mutex::default(),
            state: Mutex::new(State {
                now,
                on_trial: on_trial && !saved.values.is_empty(),
                saved,
                has_screen: false,
            }),
        }))
    }
}

/// The names whose number is another one now, or will be after the next start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub applied: Vec<String>,
    pub next_start: Vec<String>,
}

/// Why numbers weren't saved.
#[derive(Clone, Debug, PartialEq)]
pub enum Refused {
    /// The host doesn't allow this name.
    Name(String),
    Range(String, RangeInclusive<f64>),
    /// Each number is fine, but they don't fit together.
    Limit(InvalidLimit),
    Storage(std::io::ErrorKind),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(name) => write!(f, "`{name}` may not be changed"),
            Self::Range(name, range) => {
                let (least, most) = (range.start(), range.end());
                write!(f, "`{name}` must be from {least} to {most}")
            }
            Self::Limit(error) => error.fmt(f),
            Self::Storage(kind) => write!(f, "can't write: {kind}"),
        }
    }
}

impl std::error::Error for Refused {}

impl Tuning {
    /// `file` is for this plugin alone, in the app's private storage.
    pub fn builder(file: impl Into<PathBuf>) -> TuningBuilder {
        TuningBuilder {
            file: file.into(),
            base: Limits::default(),
            allowed: BTreeMap::new(),
            built_in: Values::new(),
        }
    }

    /// The app's limits with the changes of this run. They passed [`Limits::validate`] if the
    /// app's own do. Give them to every engine: those of a turn follow later changes.
    pub fn limits(&self) -> Limits {
        let state = lock(&self.0.state);
        limits_with(&self.0.base, &state.now).unwrap_or_else(|_| self.0.base.clone())
    }

    /// Calls `apply` with each number of a section that changes from now on, or `None` for the
    /// app's own. It returns whether the number counts already. Without it, the changes of a
    /// section wait for the next start. `apply` must not call this object.
    pub fn follow(
        &self,
        section: &str,
        apply: impl Fn(&str, Option<f64>) -> bool + Send + Sync + 'static,
    ) {
        lock(&self.0.followers).insert(section.to_owned(), Arc::new(apply));
    }

    /// The changed numbers of one plugin, without `section.` in their names.
    pub fn section(&self, section: &str) -> Values {
        (lock(&self.0.state).now.iter())
            .filter_map(|(name, value)| {
                let name = name.strip_prefix(section)?.strip_prefix('.')?;
                Some((name.to_owned(), *value))
            })
            .collect()
    }

    /// Keeps numbers, all of them or none, and applies those that may change while the app runs.
    /// Not for the main thread.
    pub fn save(&self, values: &Values) -> Result<Changed, Refused> {
        self.change(|saved| {
            for (name, value) in values {
                let range =
                    (self.0.allowed.get(name)).ok_or_else(|| Refused::Name(name.clone()))?;
                if !range.contains(value) {
                    return Err(Refused::Range(name.clone(), range.clone()));
                }
                saved.insert(name.clone(), *value);
            }
            Ok(())
        })
    }

    /// Forgets saved numbers, or all of them, in the same way.
    pub fn reset(&self, names: Option<&[String]>) -> Result<Changed, Refused> {
        self.change(|saved| {
            saved.retain(|name, _| names.is_some_and(|names| !names.contains(name)));
            Ok(())
        })
    }

    fn change(
        &self,
        edit: impl FnOnce(&mut Values) -> Result<(), Refused>,
    ) -> Result<Changed, Refused> {
        let shared = &*self.0;
        let mut state = lock(&shared.state);
        let mut values = state.saved.values.clone();
        edit(&mut values)?;
        let mut next = shared.built_in.clone();
        next.extend(values.clone());
        let limits = limits_with(&shared.base, &next).map_err(Refused::Limit)?;
        if values != state.saved.values || state.saved.reverted {
            // New numbers get all their tries. This run proves nothing about them, also if they
            // count already: the next starts do.
            let saved = Saved {
                values,
                ..Saved::default()
            };
            (shared.store.write(&saved)).map_err(|error| Refused::Storage(error.kind()))?;
            state.saved = saved;
            state.on_trial = false;
        }
        Ok(self.apply(&mut state, &next, &limits))
    }

    /// Makes `next` count now, as far as that is safe.
    fn apply(&self, state: &mut State, next: &Values, limits: &Limits) -> Changed {
        let names: BTreeSet<_> = state.now.keys().chain(next.keys()).cloned().collect();
        let differ: Vec<_> = (names.into_iter())
            .filter(|name| state.now.get(name) != next.get(name))
            .collect();
        let is_turn = |name: &str| TURNS.contains(&name);
        // Together, so that no turn sees them half changed.
        let turns_changed = differ.iter().any(|name| is_turn(name))
            && self.0.turns.set(limits.own_turn_times()).is_ok();
        let mut changed = Changed::default();
        for name in differ {
            let value = next.get(&name).copied();
            let counts = if is_limit(&name) {
                is_turn(&name) && turns_changed
            } else if let Some((section, setting)) = name.split_once('.') {
                let follower = lock(&self.0.followers).get(section).cloned();
                follower.is_some_and(|apply| apply(setting, value))
            } else {
                false
            };
            if !counts {
                changed.next_start.push(name);
                continue;
            }
            match value {
                Some(value) => state.now.insert(name.clone(), value),
                None => state.now.remove(&name),
            };
            changed.applied.push(name);
        }
        changed
    }

    /// Ends the trial of this run with this many starts that prove nothing.
    fn settle(&self, unproven: impl FnOnce(u32) -> u32) {
        let mut state = lock(&self.0.state);
        if !std::mem::replace(&mut state.on_trial, false) {
            return;
        }
        state.saved.unproven = unproven(state.saved.unproven);
        if let Err(error) = self.0.store.write(&state.saved) {
            tracing::warn!(target: "perigee.tuning", "can't write: {}", error.kind());
        }
    }
}

impl Observer for Tuning {
    fn id(&self) -> &str {
        "@perigee/tuning"
    }
    fn on_lifecycle(&self, event: LifecycleEvent) {
        match event {
            LifecycleEvent::MountStarted { .. } => lock(&self.0.state).has_screen = true,
            LifecycleEvent::MountHealthy { .. } => self.settle(|_| 0),
            // Work in the background says nothing about screens, so this start doesn't count.
            LifecycleEvent::HeadlessCompleted { .. } if !lock(&self.0.state).has_screen => {
                self.settle(|unproven| unproven.saturating_sub(1));
            }
            _ => {}
        }
    }
}

fn is_limit(name: &str) -> bool {
    name.strip_prefix(LIMITS)
        .is_some_and(|rest| rest.starts_with('.'))
}

fn limits_with(base: &Limits, values: &Values) -> Result<Limits, InvalidLimit> {
    let mut limits = base.clone();
    let named = || {
        (values.iter()).filter_map(|(name, value)| {
            let name = name.strip_prefix(LIMITS)?.strip_prefix('.')?;
            Some((name, *value))
        })
    };
    // Those of a plugin start from the general ones.
    let is_general = |name: &str| !name.starts_with("plugins.");
    let ordered = (named().filter(|(name, _)| is_general(name)))
        .chain(named().filter(|(name, _)| !is_general(name)));
    for (name, value) in ordered {
        let invalid = |why| InvalidLimit { name: LIMITS, why };
        if value < 0.0 || value.fract() != 0.0 {
            return Err(invalid("must be whole numbers"));
        }
        if !limits.set(name, value as u64) {
            return Err(invalid("have no such name"));
        }
    }
    limits.validate()?;
    Ok(limits)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone)]
pub struct TuningPlugin(Tuning);

impl TuningPlugin {
    pub fn new(tuning: Tuning) -> Self {
        Self(tuning)
    }
}

impl Plugin for TuningPlugin {
    fn id(&self) -> &'static str {
        "@perigee/tuning"
    }
    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }
    fn register(&self, r: &mut Registrar) -> Result<(), PluginError> {
        r.module(Arc::new(Factory(spec(), self.0.clone())));
        r.observer(Arc::new(self.0.clone()));
        r.script(SCRIPT);
        Ok(())
    }
}

struct Factory(ModuleSpec, Tuning);

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }
    fn open(&self, _: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(TuningAdapter(Instance(self.1.clone()))))
    }
}

struct Instance(Tuning);

impl Instance {
    fn write<T: modules::ModuleValue + 'static>(
        &self,
        work: impl FnOnce(&Tuning) -> Result<Changed, Refused> + Send + 'static,
        answer: impl FnOnce(Changed) -> T + Send + 'static,
    ) -> Result<Pending<T>, ModuleFault> {
        let tuning = self.0.clone();
        Ok(Pending::worker(move |_| {
            work(&tuning).map(answer).map_err(|refused| {
                tracing::warn!(target: "perigee.tuning", "{refused}");
                match refused {
                    Refused::Name(_) => {
                        ModuleFault::invalid_argument("tuning: a name may not be changed")
                    }
                    Refused::Range(..) => {
                        ModuleFault::invalid_argument("tuning: a number is out of its range")
                    }
                    Refused::Limit(_) => {
                        ModuleFault::invalid_argument("tuning: the limits don't fit together")
                    }
                    Refused::Storage(_) => ModuleFault::internal("tuning: storage failed"),
                }
            })
        }))
    }
}

impl TuningModule for Instance {
    fn status(&mut self, _: &mut Call<'_>, _: ()) -> Result<StatusResult, ModuleFault> {
        let shared = &*self.0.0;
        let state = lock(&shared.state);
        Ok(StatusResult {
            reverted: state.saved.reverted,
            values: (shared.allowed.iter())
                .map(|(name, range)| StatusResultValues {
                    name: name.clone(),
                    min: *range.start(),
                    max: *range.end(),
                    now: state.now.get(name).copied(),
                    next: (state.saved.values.get(name))
                        .or_else(|| shared.built_in.get(name))
                        .copied(),
                })
                .collect(),
        })
    }

    fn save(
        &mut self,
        _: &mut Call<'_>,
        args: SaveArgs,
    ) -> Result<Pending<SaveResult>, ModuleFault> {
        self.write(
            move |tuning| tuning.save(&args.values),
            |Changed {
                 applied,
                 next_start,
             }| SaveResult {
                applied,
                next_start,
            },
        )
    }

    fn reset(
        &mut self,
        _: &mut Call<'_>,
        args: ResetArgs,
    ) -> Result<Pending<ResetResult>, ModuleFault> {
        self.write(
            move |tuning| tuning.reset(args.names.as_deref()),
            |Changed {
                 applied,
                 next_start,
             }| ResetResult {
                applied,
                next_start,
            },
        )
    }
}
