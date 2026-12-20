//! Names for the stages of a turn, the same in every trace.

use tracing::span::EnteredSpan;
use tracing::trace_span;

use crate::lifecycle::MountId;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Stage {
    Vm,
    Layout,
    Encode,
    Deliver,
}

/// Carries identity only, never a value from the app.
pub(crate) fn enter(stage: Stage, mount: MountId, rev: u64) -> EnteredSpan {
    let (surface, generation) = (mount.surface.0, mount.mount_gen.0);
    match stage {
        Stage::Vm => trace_span!("perigee.vm", surface, generation, rev),
        Stage::Layout => trace_span!("perigee.layout", surface, generation, rev),
        Stage::Encode => trace_span!("perigee.encode", surface, generation, rev),
        Stage::Deliver => trace_span!("perigee.deliver", surface, generation, rev),
    }
    .entered()
}
