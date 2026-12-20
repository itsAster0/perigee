//! Calls from the engine thread into the host. Each one can fail, and no failure is lost: a
//! callback without a result would swallow the host's exception.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use boltffi::{UnexpectedFfiCallbackError, error, export};
use perigee_core::{BatchSink, MountEvent, MountId, Observer, SinkError};
use perigee_types::text::{MeasureError, TextMetrics, TextPort, TextRequest};
use perigee_types::wire::Target;

use crate::convert::{PerigeeEvent, PerigeeTarget};

/// What went wrong in the host.
#[error]
#[derive(Clone, Debug, PartialEq)]
pub enum PerigeeHostError {
    /// The host has gone, or doesn't know what it was asked about any more.
    Unavailable,
    Failed {
        reason: String,
    },
}

impl From<UnexpectedFfiCallbackError> for PerigeeHostError {
    fn from(error: UnexpectedFfiCallbackError) -> Self {
        let reason = error.to_string();
        Self::Failed { reason }
    }
}

#[export]
pub trait PerigeeTextPort: Send + Sync {
    /// Takes an encoded `TextRequest` and returns an encoded `TextMetrics`. It must not wait for
    /// the main thread.
    fn measure(&self, request: Vec<u8>) -> Result<Vec<u8>, PerigeeHostError>;

    /// Takes an encoded batch of `TextRequest`s and returns an encoded batch of `TextMetrics`.
    /// It must not wait for the main thread.
    fn measure_batch(&self, requests: Vec<u8>) -> Result<Vec<u8>, PerigeeHostError>;
}

#[export]
pub trait PerigeeSink: Send + Sync {
    /// Takes an encoded `ToRenderer`. It only passes the message on.
    fn deliver(&self, target: PerigeeTarget, message: Vec<u8>) -> Result<(), PerigeeHostError>;
}

#[export]
pub trait PerigeeHost: Send + Sync {
    fn notify(&self, event: PerigeeEvent) -> Result<(), PerigeeHostError>;
}

/// Neither an error nor a panic gets past it.
fn call<T>(
    what: &str,
    call: impl FnOnce() -> Result<T, PerigeeHostError>,
) -> Result<T, PerigeeHostError> {
    let result = catch_unwind(AssertUnwindSafe(call)).unwrap_or_else(|_| {
        let reason = "panicked".to_owned();
        Err(PerigeeHostError::Failed { reason })
    });
    if let Err(PerigeeHostError::Failed { reason }) = &result {
        tracing::error!(what, reason, "a host callback failed");
    }
    result
}

pub(crate) struct Text(pub Arc<dyn PerigeeTextPort>);

impl TextPort for Text {
    fn measure(&self, request: &TextRequest) -> Result<TextMetrics, MeasureError> {
        match call("measure", || self.0.measure(request.encode())) {
            Ok(answer) => TextMetrics::decode(&answer).map_err(|error| {
                tracing::error!(%error, "the host sent malformed metrics");
                MeasureError::Failed
            }),
            Err(PerigeeHostError::Unavailable) => Err(MeasureError::Unavailable),
            Err(PerigeeHostError::Failed { .. }) => Err(MeasureError::Failed),
        }
    }

    fn measure_batch(&self, requests: &[TextRequest]) -> Result<Vec<TextMetrics>, MeasureError> {
        let encoded = TextRequest::encode_batch(requests);
        match call("measure_batch", || self.0.measure_batch(encoded)) {
            Ok(answer) => {
                let metrics = TextMetrics::decode_batch(&answer).map_err(|error| {
                    tracing::error!(%error, "the host sent malformed metrics batch");
                    MeasureError::Failed
                })?;
                if metrics.len() != requests.len() {
                    tracing::error!(
                        expected = requests.len(),
                        got = metrics.len(),
                        "the host returned the wrong number of metrics"
                    );
                    return Err(MeasureError::Failed);
                }
                Ok(metrics)
            }
            Err(PerigeeHostError::Unavailable) => Err(MeasureError::Unavailable),
            Err(PerigeeHostError::Failed { .. }) => Err(MeasureError::Failed),
        }
    }
}

pub(crate) struct Sink(pub Arc<dyn PerigeeSink>);

impl BatchSink for Sink {
    fn deliver(&self, target: Target, message: Vec<u8>) -> Result<(), SinkError> {
        call("deliver", || self.0.deliver(target.into(), message)).map_err(|_| SinkError)
    }
}

pub(crate) struct Host(pub Arc<dyn PerigeeHost>);

impl Observer for Host {
    fn notify(&self, mount: MountId, event: MountEvent) {
        // Logged already, and there is nobody else to tell.
        let _ = call("notify", || self.0.notify(PerigeeEvent::new(mount, event)));
    }
}
