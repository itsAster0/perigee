//! The Luau implementation of the VM ports. The only crate that uses `mlua`.

#![forbid(unsafe_code)]

mod convert;
mod loader;
mod sandbox;
mod ui;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use mlua::{Function, IntoLuaMulti, Lua, Table, Value as LuaValue};
use perigee_sdk::limits::Reservation;
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_types::{Value, ValueLimits, Version};
use perigee_vm::{Host, ScriptInput, ScriptVm, VmConfig, VmFactory, VmFault};

pub use convert::SealedHandle;
pub use loader::{RUNTIME, RuntimeModule};

use loader::Loader;
use sandbox::{Sandbox, Stop};

/// What packs can rely on from `@perigee/std`.
pub const STD_VERSION: Version = Version::new(0, 1);

/// Makes contexts that interpret Luau.
#[derive(Clone, Copy, Debug, Default)]
pub struct LuauFactory {
    #[cfg(feature = "codegen")]
    native: bool,
}

impl LuauFactory {
    pub fn new() -> Self {
        Self::default()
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
        let declared = Rc::new(RefCell::new(BTreeSet::new()));
        let (loader, init, functions) = sandbox
            .enter(|lua| {
                let functions = ui::table(lua, &sandbox, config.components, debug)?;
                let loader = Loader::new(
                    sandbox.clone(),
                    config.scripts,
                    functions.clone(),
                    declared.clone(),
                )?;
                let init = loader.init(lua)?;
                Ok((loader, init, functions))
            })
            .map_err(refuse)?;
        Ok(LuauVm {
            init,
            functions,
            declared,
            debug,
            loader,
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
}

enum State {
    New,
    Mounted,
    /// Nothing runs again, whatever the caller does.
    Retired(VmFault),
}

pub struct LuauVm {
    init: Table,
    functions: Table,
    declared: Rc<RefCell<BTreeSet<String>>>,
    debug: bool,
    loader: Rc<Loader>,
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
        if let State::Retired(fault) = &self.state {
            return Err(fault.clone());
        }
        let mut ended = None;
        let result = self.sandbox.enter(|lua| {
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
        });
        // A breach wins over whatever the script reported.
        let fault = match result {
            Ok(()) => ended,
            Err(stop) => {
                let message = match &stop {
                    Stop::Script(_) if !self.debug => ui::redact(&stop.message()),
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

impl ScriptVm for LuauVm {
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        if let State::Mounted = self.state {
            let message = "a context mounts one program";
            return Err(VmFault::new(FaultCode::Internal, Phase::Setup, message));
        }
        self.run(Phase::Setup, "mount", host, |vm, lua| {
            vm.loader.entry(lua, program)
        })?;
        self.state = State::Mounted;
        Ok(())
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
            ScriptInput::Env(env) => self.run(Phase::Effect, "env", host, |_, lua| {
                convert::write(lua, &convert::environment(env))
            }),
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

    fn heap_bytes(&self) -> usize {
        self.sandbox.heap_bytes()
    }
}
