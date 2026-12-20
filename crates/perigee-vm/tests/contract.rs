//! Unit tests for the language-neutral VM port contracts.

#![forbid(unsafe_code)]

use perigee_types::error::{Diagnostic, Fault, FaultCode, Phase};
use perigee_types::{
    ComponentId, EventSet, NodeId, OpId, OwnerId, PropId, StreamId, StreamMode, TaskId, Value,
};
use perigee_vm::{Host, HostError, ModuleCallOutcome, ScriptInput, StreamEvent};

struct MinimalHost;

impl Host for MinimalHost {
    fn open_owner(&mut self, _parent: OwnerId) -> Result<OwnerId, HostError> {
        Ok(OwnerId(1))
    }

    fn release_owner(&mut self, _owner: OwnerId) -> Result<(), HostError> {
        Ok(())
    }

    fn create(&mut self, _owner: OwnerId, _kind: ComponentId) -> Result<NodeId, HostError> {
        Ok(NodeId(1))
    }

    fn set(&mut self, _id: NodeId, _prop: PropId, _value: &Value) -> Result<(), HostError> {
        Ok(())
    }

    fn reset(&mut self, _id: NodeId, _prop: PropId) -> Result<(), HostError> {
        Ok(())
    }

    fn bind(&mut self, _id: NodeId, _events: EventSet) -> Result<(), HostError> {
        Ok(())
    }

    fn place(
        &mut self,
        _parent: NodeId,
        _id: NodeId,
        _before: Option<NodeId>,
    ) -> Result<(), HostError> {
        Ok(())
    }

    fn remove(&mut self, _id: NodeId) -> Result<(), HostError> {
        Ok(())
    }

    fn report(&mut self, _fault: Fault, _diagnostic: Diagnostic) {}

    fn warn(&mut self, _message: &str) {}

    fn request_turn(&mut self) {}
}

#[test]
fn host_default_module_methods_fail_safely_without_breaking_fakes() {
    let mut host = MinimalHost;
    assert!(!host.has_module("@acme/demo"));
    assert_eq!(host.check_module_access("@acme/demo"), Ok(()));
    assert!(!host.has_grant("camera.use"));
    let err = host
        .call_module(OwnerId(1), "@acme/demo", OpId(1), Value::Null, Some(100))
        .unwrap_err();
    assert_eq!(err.code, FaultCode::Unavailable);

    // Default control calls are no-ops.
    host.cancel_task(TaskId(1));
    host.close_stream(StreamId(1));
    host.request_stream_snapshot(StreamId(1));
}

#[test]
fn script_input_and_module_call_outcomes_carry_typed_ids_and_safe_faults() {
    let (fault, _) = Fault::new_redacted(FaultCode::Deadline, Phase::Task, "timed out");

    let resolved = ScriptInput::TaskResolved {
        task: TaskId(42),
        owner: OwnerId(3),
        result: Err(fault),
    };
    assert_eq!(
        resolved,
        ScriptInput::TaskResolved {
            task: TaskId(42),
            owner: OwnerId(3),
            result: Err(fault),
        }
    );

    let stream = ScriptInput::StreamUpdate {
        stream: StreamId(9),
        owner: OwnerId(3),
        event: StreamEvent::Patch {
            base: 1,
            version: 2,
            value: Value::Bool(true),
        },
    };
    assert!(matches!(
        stream,
        ScriptInput::StreamUpdate {
            stream: StreamId(9),
            owner: OwnerId(3),
            event: StreamEvent::Patch {
                base: 1,
                version: 2,
                ..
            }
        }
    ));

    let outcome = ModuleCallOutcome::Stream {
        id: StreamId(9),
        mode: StreamMode::State,
        initial: Some((1, Value::from("init"))),
    };
    assert!(matches!(
        outcome,
        ModuleCallOutcome::Stream {
            id: StreamId(9),
            mode: StreamMode::State,
            initial: Some((1, _)),
        }
    ));
}
