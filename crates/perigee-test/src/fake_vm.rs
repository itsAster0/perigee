use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

use perigee_types::Version;
use perigee_types::pack::Program;
use perigee_vm::{Host, ScriptInput, ScriptVm, VmConfig, VmFactory, VmFault};

/// A screen written in Rust, so an engine test needs no script language.
pub trait Script {
    fn mount(&mut self, _program: &Program, _host: &mut dyn Host) -> Result<(), VmFault> {
        Ok(())
    }

    fn dispatch(&mut self, _input: &ScriptInput, _host: &mut dyn Host) -> Result<(), VmFault> {
        Ok(())
    }

    fn dispose(&mut self, _host: &mut dyn Host) {}
}

/// What happened to a context.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Life {
    Created,
    Mounted,
    Dispatched,
    Disposed,
    Dropped,
}

type Make = dyn Fn(&VmConfig) -> Result<Box<dyn Script>, VmFault> + Send + Sync;
type Log = Arc<Mutex<Vec<(Life, ThreadId)>>>;

/// Makes a [`Script`] for each context and notes every step with its thread.
pub struct FakeFactory {
    make: Box<Make>,
    log: Log,
}

impl FakeFactory {
    pub fn new(
        make: impl Fn(&VmConfig) -> Result<Box<dyn Script>, VmFault> + Send + Sync + 'static,
    ) -> Self {
        Self {
            make: Box::new(make),
            log: Log::default(),
        }
    }

    pub fn log(&self) -> Vec<(Life, ThreadId)> {
        self.log.lock().expect("no panic while noting").clone()
    }
}

fn note(log: &Log, life: Life) {
    let mut log = log.lock().expect("no panic while noting");
    log.push((life, thread::current().id()));
}

impl VmFactory for FakeFactory {
    fn std_version(&self) -> Version {
        Version::new(0, 1)
    }

    fn create(&self, config: VmConfig) -> Result<Box<dyn ScriptVm>, VmFault> {
        let script = (self.make)(&config)?;
        note(&self.log, Life::Created);
        Ok(Box::new(FakeVm {
            script,
            log: self.log.clone(),
            _config: config,
        }))
    }
}

struct FakeVm {
    script: Box<dyn Script>,
    log: Log,
    /// Keeps the heap reservation as long as a real context would.
    _config: VmConfig,
}

impl ScriptVm for FakeVm {
    fn mount(&mut self, program: &Program, host: &mut dyn Host) -> Result<(), VmFault> {
        note(&self.log, Life::Mounted);
        self.script.mount(program, host)
    }

    fn dispatch(&mut self, input: &ScriptInput, host: &mut dyn Host) -> Result<(), VmFault> {
        note(&self.log, Life::Dispatched);
        self.script.dispatch(input, host)
    }

    fn dispose(&mut self, host: &mut dyn Host) {
        note(&self.log, Life::Disposed);
        self.script.dispose(host);
    }

    fn heap_bytes(&self) -> usize {
        0
    }
}

impl Drop for FakeVm {
    fn drop(&mut self) {
        note(&self.log, Life::Dropped);
    }
}
