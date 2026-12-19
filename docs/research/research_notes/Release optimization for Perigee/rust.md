# Rust release and extension cost

## Which optional costs disappear?

### Takeaway
Prove an optional feature's absence three ways. Inspect the production build's actual graph, inspect the final linked and packaged artifact and measure idle execution. Runtime switches alone cannot establish absence.

### Cited Findings
- Local release experiment [recipe below](#probe-recipe), macOS ARM64 rustc 1.100.1 20ddd0171 LLVM 23.1.5 Cargo 1.100.1. 21 stripped Mach-O builds, one per cell across seven profiles, five profiles at one codegen unit and two at sixteen. Three conditions in each row: no dependency, compiled dependency with no reachable call, reachable call guarded by an argument-count test never taken during measurement. Every run printed 544. All sizes are bytes. No speed tests.
- The unreferenced dependency appeared in cargo tree but matched the absent file size and code section size without its sentinel in every row. Reachable but idle added exactly 33,024 file bytes including a known 32,768-byte payload, with its sentinel present in every profile. This proves the difference between reachability and activation for this example. Size equality need not imply identical bytes. The repeated payload compresses very well and predicts no download cost. Static library size cannot substitute for packaged size. [Probe recipe](#probe-recipe)
- [Cargo feature unification](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification) means different dependency paths can reenable defaults. [Compiler monomorphization](https://rustc-dev-guide.rust-lang.org/backend/monomorph.html) can specialize code per type. An [earlier Perigee compiler experiment](../../reports/Perigee%20runtime%20and%20extensibility.md#reproducible-compiler-probe) saw direct and generic arithmetic loops vectorize identically, an erased loop call indirectly per element and a batch route take one indirect branch into concrete code.

| opt / LTO / CGUs | absent or unreferenced | reachable idle | absent __text |
|---|---:|---:|---:|
| 3 / false / 16 |359984|393008|220776|
| 3 / thin / 16 |340192|373216|214120|
| 3 / off / 1 |359984|393008|220712|
| 3 / thin / 1 |340192|373216|214120|
| 3 / fat / 1 |302736|335760|203984|
| s / thin / 1 |323776|356800|202584|
| z / thin / 1 |323904|356928|202584|

### Probe recipe
Create two ordinary binary and library Cargo packages host and addon with version 0.1.0 edition 2024, nesting addon/ under host/. Append to host Cargo.toml (single dependencies section):
```toml
[dependencies]
addon={path="addon",optional=true}
[features]
registered=["dep:addon"]
unregistered=["dep:addon"]
[profile.release]
codegen-units=1
strip="symbols"
```
Host src/main.rs:
```rust
fn main() {
    let n=std::env::args().count();
    #[cfg(feature="registered")]
    if n>1 { println!("{}",addon::run(n)); }
    println!("{}", (0..n).fold(17usize,|v,i|v.rotate_left(5)^i));
}
```
addon/src/lib.rs:
```rust
pub fn run(i: usize) -> u8 {
    let blob = include_bytes!("payload");
    blob[i % blob.len()]
}
```
Generate payload with Python open("addon/src/payload","wb").write(b"PERIGEE_OPTIONAL"*2048). For each row set CARGO_PROFILE_RELEASE_OPT_LEVEL, CARGO_PROFILE_RELEASE_LTO, CARGO_PROFILE_RELEASE_CODEGEN_UNITS and a distinct CARGO_TARGET_DIR per profile. Run cargo build --release --offline --features "$feat" for empty, unregistered and registered. After each inspect release/host file length, size -m __text, presence of PERIGEE_OPTIONAL in the bytes, and execute without arguments. Compare cargo tree -e features for each build.

### Inferences
- Separate optional packages with generated registration referencing only selected capabilities. Gate development code at compilation and exclude development assets from packaging. Check target production graph separately from host build tools, inspect link maps, final exports and packaged resources, then measure reachable idle vs active runtime cost. An unused dependency may still increase compilation or feature costs.
- Keep generic registration small, return one builder, use coarse calls per ready batch or operation. Extract common parsing/validation into non-generic bodies. Compare 0/1/10/50 artificial providers by linked code growth, allocations and build time. Preserve correctness when measuring.

### Gaps
- No linked Perigee, foreign symbols, app distribution, mobile performance or startup tested.

## Which release defaults should ship?

### Takeaway
Start with one release command. Use opt 3 ThinLTO, default 16 release CGUs as a candidate against stock release. Keep unwind where supported. Treat size and speed variants as internal experiments.

### Cited Findings
- [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) are set in the workspace root, ignoring dependency profile tables. false is local thin LTO where applicable, off disables LTO. z disables loop vectorization. s and z need measurement. Tests can ignore panic settings. [Rust catch_unwind](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html) cannot catch aborts.
- [Cross-language LTO](https://doc.rust-lang.org/rustc/linker-plugin-lto.html) needs a compatible LLVM pipeline and matched modes. Audit C++ compiler commands and final link separately for Luau, as a Rust profile alone cannot establish C++ link optimization. [Rust PGO](https://doc.rust-lang.org/rustc/profile-guided-optimization.html) requires instrumentation, training and profile reuse.

### Inferences
- Thin/16 matched Thin/1 file and code size here. Fat produced the smallest file here but s/thin had a smaller code section. z/thin was 128 file bytes bigger than s/thin. Never assume smaller file means faster or even smaller hot code. Test fat, 1 CGU, s/z, and later PGO on representative journeys and validate on held-out journeys. Compare clean build cost. Require repeatable improvement outside noise under existing time, size, memory and safety budgets. Retain symbols externally before stripping. Test actual linked release failure paths including plugin panic. Never switch to abort merely for file size.
- Use explicit checked arithmetic in parsers and resource accounting across profiles. Retain permissions, bounds, shutdown and minimal diagnostics.

### Gaps
- No Perigee-specific winner. Compiler, linker, target, build settings and workloads change outcomes.
