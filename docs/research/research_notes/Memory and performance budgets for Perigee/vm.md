# Perigee VM memory

## What does a VM limit cover?

### Takeaway
Start from the donor caps, and keep a separate host ledger. A failed Lua allocation can be caught inside the same turn, making a successful outer return insufficient evidence of a healthy VM.

### Cited Findings
- vitapmate uses UI 12 MiB and Worker/SmokeTest 8 MiB. Its Cargo.lock resolves mlua 0.11.6, mlua-sys 0.10.0 and luau0-src 0.18.3+luau709. [Donor](https://github.com/itsAster0/vitap-mate/blob/601870496ab624ed32b185b3ecce4d4d803a64e0/rust/vmate-script/src/sandbox.rs#L16) Lockfile (`rust/Cargo.lock`)
- The Lua byte count tracks the custom allocator's requested byte totals. The internal last-allocation limit flag resets on a later allocator invocation. Error handling can temporarily relax the limit. Actual allocator failure can call handle_alloc_error. [Allocator](https://docs.rs/crate/mlua/0.11.6/source/src/memory.rs) [Error path](https://docs.rs/crate/mlua/0.11.6/source/src/util/error.rs) [Lua API](https://docs.rs/mlua/0.11.6/mlua/struct.Lua.html#method.set_memory_limit)
- Isolated Darwin arm64 release run, three fresh states, interpreter only, no Perigee code. Each empty sandbox 340,720 B, Rust Vec 16 MiB added **0 B** to Lua count, 200 toy records with closures reached 530,024 B at that sample, after dropping and two explicit diagnostic collections 342,768 B. Snapshots, not peaks or representative UI costs. An uncaught oversized allocation gave MemoryError, wrapping the same call in pcall returned false, ignoring the failure yielded Ok(42) in the same evaluation. This does not show the oversized table was allocated. [Reproduction](#reproduction)

### Reproduction
Rust 1.100.1, Cargo edition 2024, mlua={version="=0.11.6",features=["luau"]}, cargo run --offline --release. Exact main.rs below.
```rust
use mlua::{Lua,Result};
fn main()->Result<()> {
 for _ in 0..3 {
 let l=Lua::new(); l.sandbox(true)?; l.set_memory_limit(12<<20)?;
 println!("empty {}",l.used_memory());
 let b=l.used_memory();
 l.set_app_data(vec![0x55u8;16<<20]); println!("16MiB host delta {}",l.used_memory() as i64-b as i64);
 l.load(r#"rows=table.create(200)
 for i=1,200 do rows[i]={id=i,title="Course "..i, body=string.rep("a",120)..i, style={gap=12},on_press=function() return i end} end"#).exec()?;
 println!("rows {}",l.used_memory());
 l.load("rows=nil").exec()?; l.gc_collect()?;l.gc_collect()?;println!("collected {}",l.used_memory());
 let hidden=l.load("pcall(function() return table.create(2000000,1) end); return 42").eval::<i32>(); println!("hidden {:?}",hidden);
 let caught=l.load("local ok=pcall(function() return table.create(2000000,1) end); return ok").eval::<bool>();
 println!("pcall {:?}, after {}, next {:?}",caught,l.used_memory(),l.load("return 42").eval::<i32>());
 println!("uncaught {:?}",l.load("return table.create(2000000,1)").exec());
 }
 Ok(())
}
```

### Inferences
- Start with 12 MiB/UI and 8 MiB/headless VM for M0 calibration. Worker here means an actual Luau VM, never every plugin job. Admit contexts under a shared aggregate limit including overlapping replacements. Account separately for host-owned app data, compiler and codegen scratch, trees, payloads in transit, native caches and plugin allocations. Establish independent bounds before conversion.
- Make the existing [Task 2](../../../superpowers/plans/2026-12-18-m1-cards.md) heap test check denial followed by an attempted host command and apparent success, including coroutine variants. Require zero subsequent effects or publication and one disposal. Prove a sticky per-state host flag at the allocator denial site survives later successful allocations. If the chosen public API cannot expose it, resolve instrumentation or revise the guarantee before adopting the backend. Polling used_memory, wrapping only top-level errors or catching timeouts cannot establish this. A large rejected allocation can leave usage low.

### Gaps
- A supported way of surfacing every denied allocation on the final binding is unproven. Recheck both release modes on the chosen version and Android. The experiment says nothing about process footprint, time to return under pressure, or cache behavior.

## Which GC policy should M0 benchmark?

### Takeaway
Start with automatic incremental collection. Tune only if paired traces show a benefit.

### Cited Findings
- Luau schedules allocation assists and supports explicit steps. An indivisible atomic phase can still pause. [Luau GC](https://luau.org/performance/#improved-garbage-collector-pacing)
- Donor version has a 200% goal relative to live heap. In mlua gc_set_pause maps to Luau goal. [Version source](https://github.com/luau-lang/luau/blob/0.709/VM/src/lgc.h) [API](https://docs.rs/mlua/0.11.6/mlua/struct.Lua.html#method.gc_set_pause)

### Inferences
- Illustrative sizing guard for 12 MiB with 2 MiB burst reserve and 2× pacing goal gives ~5 MiB live, or 3 MiB live on 8 MiB. These are diagnostic flags only. VM allocator bytes and GC live data differ, and allocation bursts can overshoot pacing. Replace reserve with measured load and update bursts. Never force GC on the interactive path.
- Compare automatic vs one small gc_step_kbytes call after active turns with slack, never wake an idle VM to collect. Measure p99 and worst engine turn, input-to-present, missed deadlines, CPU and peak bytes. Work units are not time limits. If allocation hot spots dominate, fix table churn or retained references first. Compare post-collection plateaus in separate diagnostics and assert zero surviving owner registrations after teardown. Release subscriptions, handles, pending tasks and callback roots explicitly before retiring each context on its owner thread.

### Gaps
- No actual Cards live-set or latency data exists. Two diagnostic collections are a fixture protocol only, not a universal reclamation guarantee.
