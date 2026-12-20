//! The Luau implementation of the VM ports. The only crate that uses `mlua`.

#![forbid(unsafe_code)]

mod loader;
mod sandbox;

use std::rc::Rc;

use mlua::{Function, Table};
use perigee_sdk::limits::Reservation;
use perigee_types::Version;
use perigee_types::error::{FaultCode, Phase};
use perigee_types::pack::Program;
use perigee_vm::{Host, ScriptInput, ScriptVm, VmConfig, VmFactory, VmFault};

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
}

impl VmFactory for LuauFactory {
    fn std_version(&self) -> Version {
        STD_VERSION
    }

    fn create(&self, config: VmConfig) -> Result<Box<dyn ScriptVm>, VmFault> {
        let refuse = |stop: Stop| VmFault::new(stop.code(), Phase::Setup, &stop.message());
        let sandbox = Sandbox::new(config.heap.amount(), config.turn_ms, config.clock)
            .map_err(|error| refuse(Stop::Script(error)))?;
        #[cfg(feature = "codegen")]
        if self.native {
            sandbox.enable_codegen();
        }
        let sandbox = Rc::new(sandbox);
        let (loader, init) = sandbox
            .enter(|lua| {
                let loader = Loader::new(sandbox.clone(), config.scripts, &lua.create_table()?)?;
                let init = loader.init(lua)?;
                Ok((loader, init))
            })
            .map_err(refuse)?;
        Ok(Box::new(LuauVm {
            init,
            loader,
            sandbox,
            state: State::New,
            _heap: config.heap,
        }))
    }
}

enum State {
    New,
    Mounted,
    /// Nothing runs again, whatever the caller does.
    Retired(VmFault),
}

struct LuauVm {
    init: Table,
    loader: Rc<Loader>,
    sandbox: Rc<Sandbox>,
    state: State,
    /// The last field, because fields drop in order and the heap has to go first.
    _heap: Reservation,
}

impl LuauVm {
    fn run(
        &mut self,
        phase: Phase,
        work: impl FnOnce(&Self, &mlua::Lua) -> mlua::Result<()>,
    ) -> Result<(), VmFault> {
        let result = self.sandbox.enter(|lua| work(self, lua));
        result.map_err(|stop| {
            let fault = VmFault::new(stop.code(), phase, &stop.message());
            self.state = State::Retired(fault.clone());
            fault
        })
    }
}

impl ScriptVm for LuauVm {
    fn mount(&mut self, program: &Program, _host: &mut dyn Host) -> Result<(), VmFault> {
        match &self.state {
            State::New => {}
            State::Retired(fault) => return Err(fault.clone()),
            State::Mounted => {
                let message = "a context mounts one program";
                return Err(VmFault::new(FaultCode::Internal, Phase::Setup, message));
            }
        }
        self.state = State::Mounted;
        self.run(Phase::Setup, |vm, lua| {
            let setup = vm.loader.entry(lua, program)?;
            vm.init.raw_get::<Function>("mount")?.call(setup)
        })
    }

    fn dispatch(&mut self, input: &ScriptInput, _host: &mut dyn Host) -> Result<(), VmFault> {
        if let State::Retired(fault) = &self.state {
            return Err(fault.clone());
        }
        let (phase, kind) = match input {
            ScriptInput::Event { .. } => (Phase::Event, "event"),
            ScriptInput::Data(_) => (Phase::Effect, "data"),
            ScriptInput::Env(_) => (Phase::Effect, "env"),
        };
        self.run(phase, |vm, _| {
            vm.init.raw_get::<Function>("dispatch")?.call(kind)
        })
    }

    fn dispose(&mut self, _host: &mut dyn Host) {
        if matches!(self.state, State::Mounted) {
            // The tree goes either way, so there is nobody to tell.
            let _ = self.run(Phase::Effect, |vm, _| {
                vm.init.raw_get::<Function>("dispose")?.call(())
            });
        }
    }

    fn heap_bytes(&self) -> usize {
        self.sandbox.heap_bytes()
    }
}
