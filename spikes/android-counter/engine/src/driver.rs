//! Two ways to run the same turns: an owner thread that sleeps, and a test that steps by hand.
use crate::engine::{Control, Data, Engine, Limits, Next, Ports};
use crate::layout::Env;
use crate::wire::Format;
use async_channel::Sender;
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::JoinHandle;
use std::time::Duration;

/// A sticky flag. A post between the last check and the sleep leaves it set, so the sleep ends at
/// once. `thread::park` has the same property, but anything else that parks on this thread, such
/// as a blocking channel, could use up its token.
#[derive(Default)]
pub struct Wakeup {
    set: Mutex<bool>,
    changed: Condvar,
}

impl Wakeup {
    pub fn notify(&self) {
        *self.set.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.changed.notify_one();
    }
    pub fn clear(&self) {
        *self.set.lock().unwrap_or_else(|e| e.into_inner()) = false;
    }
    /// Returns whether it was notified, as opposed to timing out.
    pub fn wait(&self, limit: Option<Duration>) -> bool {
        let set = self.set.lock().unwrap_or_else(|e| e.into_inner());
        match limit {
            None => *self.changed.wait_while(set, |s| !*s).unwrap_or_else(|e| e.into_inner()),
            Some(limit) => *self.changed.wait_timeout_while(set, limit, |s| !*s).unwrap_or_else(|e| e.into_inner()).0,
        }
    }
}

impl Wake for Wakeup {
    fn wake(self: Arc<Self>) {
        self.notify();
    }
}

#[derive(Clone)]
pub struct Handle {
    data: Sender<Data>,
    pub control: Arc<Control>,
    pub wakeup: Arc<Wakeup>,
}

impl Handle {
    /// Never blocks. `false` means the inbox is full or closed, and nothing was accepted.
    pub fn send(&self, data: Data) -> bool {
        let sent = self.data.try_send(data).is_ok();
        self.wakeup.notify();
        sent
    }
    pub fn ack(&self, rev: u64) {
        self.control.acked.fetch_max(rev, Ordering::SeqCst);
        self.wakeup.notify();
    }
    pub fn set_env(&self, env: Env) {
        *self.control.env.lock().unwrap_or_else(|e| e.into_inner()) = Some(env);
        self.wakeup.notify();
    }
    pub fn revoke_jobs(&self) {
        self.control.revoke_jobs.store(true, Ordering::SeqCst);
        self.wakeup.notify();
    }
    pub fn dispose(&self) {
        self.control.dispose.store(true, Ordering::SeqCst);
        self.wakeup.notify();
    }
}

/// Called on the owner thread after it decided to sleep and before it sleeps.
pub type BeforeSleep = Box<dyn FnMut() + Send>;

pub struct Setup {
    pub ports: Ports,
    pub limits: Limits,
    pub env: Env,
    pub format: Format,
    pub prefetch: bool,
}

impl Setup {
    fn parts(self) -> (Handle, impl FnOnce() -> Result<Engine, String>) {
        let (tx, rx) = async_channel::bounded(self.limits.data);
        let control = Arc::new(Control::default());
        let handle = Handle { data: tx, control: control.clone(), wakeup: Arc::default() };
        let prefetch = self.prefetch;
        (handle, move || {
            let mut engine = Engine::new(self.ports, self.limits, self.env, self.format, control, rx)?;
            engine.tree.prefetch = prefetch;
            Ok(engine)
        })
    }
}

pub struct Manual {
    pub engine: Engine,
    pub handle: Handle,
}

impl Manual {
    pub fn new(setup: Setup) -> Result<Self, String> {
        let (handle, build) = setup.parts();
        Ok(Self { engine: build()?, handle })
    }
    /// Runs turns until there is nothing left to do at the current time.
    pub fn settle(&mut self) -> Result<Next, String> {
        loop {
            match self.engine.turn()? {
                Next::Ready => continue,
                // A turn may finish a task's wait without seeing its result.
                next if self.engine.executor.is_empty() || next == Next::Stopped => return Ok(next),
                next => {
                    let mut tick = pin!(self.engine.executor.tick());
                    if tick.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending() {
                        return Ok(next);
                    }
                }
            }
        }
    }
}

/// The engine builds, runs and drops its VM on this one thread.
pub fn spawn(setup: Setup, clock_wait: impl Fn(u64) -> Duration + Send + 'static, mut before_sleep: Option<BeforeSleep>) -> Result<(Handle, JoinHandle<Result<(), String>>), String> {
    let (handle, build) = setup.parts();
    let wakeup = handle.wakeup.clone();
    let thread = std::thread::Builder::new()
        .name("perigee-engine".into())
        .spawn(move || {
            let mut engine = build()?;
            let waker = Waker::from(wakeup.clone());
            loop {
                // Clear first, look second. The other order loses a post that lands in between.
                wakeup.clear();
                let next = engine.turn()?;
                let limit = match next {
                    Next::Stopped => return Ok(()),
                    Next::Ready => continue,
                    Next::Until(deadline) => Some(clock_wait(deadline)),
                    Next::Idle => None,
                };
                let executor = engine.executor.clone();
                // Held while sleeping, so a finished job wakes this thread.
                let mut tick = pin!(executor.tick());
                if let Poll::Ready(()) = tick.as_mut().poll(&mut Context::from_waker(&waker)) {
                    continue;
                }
                if let Some(hook) = &mut before_sleep {
                    hook();
                }
                wakeup.wait(limit);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((handle, thread))
}
