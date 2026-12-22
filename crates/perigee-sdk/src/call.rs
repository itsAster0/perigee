//! Which script call the current thread works for, so that a log line can name its cause.
//!
//! The engine sets it while it runs [`Module::call`](crate::Module::call), a worker job and the
//! start of deferred work. A plugin that continues elsewhere carries it along: [`with_call`] for a
//! future, [`enter_call`] for a thread of its own.

use std::cell::Cell;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::task::{Context, Poll};

use perigee_types::CallId;

thread_local! {
    static CURRENT: Cell<Option<CallId>> = const { Cell::new(None) };
}

/// The call this thread works for, if any.
pub fn current_call() -> Option<CallId> {
    CURRENT.get()
}

/// Works for `call` until the scope is dropped. Then the thread returns to the call it had before.
#[must_use = "the scope ends when this is dropped"]
pub fn enter_call(call: Option<CallId>) -> CallScope {
    CallScope {
        before: CURRENT.replace(call),
        on_this_thread: PhantomData,
    }
}

#[derive(Debug)]
pub struct CallScope {
    before: Option<CallId>,
    on_this_thread: PhantomData<*const ()>,
}

impl Drop for CallScope {
    fn drop(&mut self) {
        CURRENT.set(self.before);
    }
}

/// Keeps the current call with a future, whichever thread polls it.
pub fn with_call<F: Future>(future: F) -> WithCall<F> {
    WithCall {
        call: current_call(),
        future: Box::pin(future),
    }
}

/// Made by [`with_call`].
#[derive(Debug)]
pub struct WithCall<F> {
    call: Option<CallId>,
    future: Pin<Box<F>>,
}

impl<F: Future> Future for WithCall<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let _scope = enter_call(self.call);
        self.future.as_mut().poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::catch_unwind;
    use std::task::Waker;

    #[test]
    fn scopes_nest_and_end_after_a_panic() {
        assert_eq!(current_call(), None);
        let outer = enter_call(Some(CallId(1)));
        let panicked = catch_unwind(|| {
            let _inner = enter_call(Some(CallId(2)));
            assert_eq!(current_call(), Some(CallId(2)));
            panic!("a plugin panicked");
        });
        assert!(panicked.is_err());
        assert_eq!(current_call(), Some(CallId(1)));
        drop(outer);
        assert_eq!(current_call(), None);
    }

    #[test]
    fn a_future_takes_its_call_to_another_thread() {
        let future = {
            let _scope = enter_call(Some(CallId(7)));
            with_call(async { current_call() })
        };
        let seen = std::thread::spawn(move || {
            let mut future = std::pin::pin!(future);
            let polled = future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()));
            (polled, current_call())
        });
        assert_eq!(seen.join().unwrap(), (Poll::Ready(Some(CallId(7))), None));
    }
}
