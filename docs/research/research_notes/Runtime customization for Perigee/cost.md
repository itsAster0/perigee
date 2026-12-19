# Dispatch costs in Perigee

## Which implementation boundaries should be static?

### Takeaway
Use typed concrete code inside each provider and one erased call at each open plugin operation or bounded batch. Avoid making every part of Engine generic over every backend.

### Cited Findings
- Rust specializes generic implementations at compile time. More instantiations can increase build time and code size — [Compiler guide](https://rustc-dev-guide.rust-lang.org/backend/monomorph.html).
- A borrowed &dyn Trait and owned Box<dyn Trait> both allow indirect calls through the vtable. Borrowing a trait object does not itself require a heap allocation — [Rust Reference](https://doc.rust-lang.org/reference/types/trait-object.html).
- A dispatchable method on dyn Trait cannot be an async fn or return impl Future under current dyn compatibility rules — [Rust Reference](https://doc.rust-lang.org/reference/items/traits.html#dyn-compatibility). A BoxFuture is a pinned, boxed, erased Send future — [futures-core](https://docs.rs/futures-core/latest/futures_core/future/type.BoxFuture.html).
- The plan already uses ModuleFactory::open returning Box<dyn Module>, erased Module::call, generated typed operation dispatch and a closed Reply enum with Ready, Pending and Stream — [Architecture](../../../ARCHITECTURE.md).
- Cargo can enable the union of features requested through multiple dependency paths — [Cargo reference](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification).

### Inferences
- Register concrete types through a generic builder that returns the same non-generic builder. Erase providers at registration/open, then use compact typed IDs and generated matches inside. Favor closed enums for engine-owned finite state or commands. Avoid a central enum of third-party providers requiring engine edits. Narrow typed functions or generics for hot loops over layout inputs, patches, signal diffs and plugin data. Keep large non-type-dependent code in shared functions.
- Preserve the existing immediate dispatch API. Let a plugin submit a typed command to its service, receive a tracked completion ticket and deliver an owned reply through the engine. If the only Pending variant requires occupying a worker, add a completion registration alternative for external work. Never park a worker waiting for the service. Avoid exporting Tokio handles or generic futures across the SDK. Concrete futures inside adapters. Box if a genuinely heterogeneous task boundary requires this once per submitted task, avoid one box per node or update. A batch of ordered events still requires per-item liveness and authorization checks and every duplicate delivered.
- Prefer optional adapter crates. Inspect cargo tree -e features in a minimal sample and a plugin sample separately, with release binary sizes and idle resources. The core can avoid requiring Tokio while another dependency still brings it in.

### Gaps
- No engine exists to demonstrate release costs. Track compilation time, linked text size, allocations, latency and queue pressure with one and several providers on target devices.

## What did optimized code show?

### Takeaway
Local assembly shows one case of zero additional instructions from a generic abstraction. It also shows why a single indirect batch call can be preferable to an indirect call per element.

### Cited Findings
- Original local experiment, reproduced below. rustc 1.100.1 (20ddd0171), LLVM 23.1.5, aarch64-apple-darwin. In a fresh temporary directory save as probe.rs and run `rustc --edition=2024 --crate-type=lib -O --emit=asm probe.rs`. [Reproduction](#probe)
- The direct and generic function bodies matched after normalizing local label numbers. Both included SIMD add.4s. In erased the compiler loaded the method pointer before the loop but retained blr x21 inside the loop. In batched the wrapper did one indirect tail branch br x4, and Plus::process contained vectorized additions. All dynamic variants used borrowed trait objects. [Probe](#probe)

### Probe
```rust
pub trait Map { fn apply(&self, x: u32) -> u32; }
pub struct Plus;
impl Map for Plus {
    fn apply(&self, x: u32) -> u32 { x.wrapping_add(1) }
}
fn run<M: Map + ?Sized>(m: &M, xs: &mut [u32]) {
    for x in xs { *x = m.apply(*x) }
}
#[unsafe(no_mangle)]
pub fn direct(xs: &mut [u32]) {
    for x in xs { *x = x.wrapping_add(1) }
}
#[unsafe(no_mangle)]
pub fn generic(xs: &mut [u32]) { run(&Plus, xs) }
#[unsafe(no_mangle)]
pub fn erased(m: &dyn Map, xs: &mut [u32]) { run(m, xs) }
pub trait Batch { fn process(&self, xs: &mut [u32]); }
impl Batch for Plus {
    fn process(&self, xs: &mut [u32]) { run(self, xs) }
}
#[unsafe(no_mangle)]
pub fn batched(m: &dyn Batch, xs: &mut [u32]) { m.process(xs) }
```
Verification after compilation:
```python
from pathlib import Path
import re
s = Path("probe.s").read_text()
def body(name):
    return re.sub("LBB[0-9]+_", "LBB_", s.split("_"+name+":\n")[1].split(".cfi_endproc")[0])
print(body("direct")==body("generic"))  # True
```

### Inferences
- For a 200-item contiguous batch a single indirect dispatch is enough if the provider handles the whole batch. Do not delay a single interactive action to fill a batch. Make this a target-device experiment on realistic updates.

### Gaps
- Assembly of a simple arithmetic loop is not an Android benchmark, proof that all generics are free or a measurement of actual frame latency. The unknown receiver was intentional. Visibility, LTO, devirtualization, code folding, compiler and architecture may change results.
