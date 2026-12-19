# Make optional features earn their bytes

**Ship one optimized release configuration and generate its contents from the capabilities the application selects.** Start with Rust optimization level 3 and ThinLTO, interpreted Luau with source compilation, and the target platform's release shrinker and linker. Keep development tools and unselected integrations out of the build. Load selected services on demand and dispatch once per operation or batch. In isolated ARM64 Mac builds, a reachable but idle extension added 33,024 bytes and including Luau native code generation added 501,488 bytes in a separate experiment. Neither result predicts a phone download or a speed improvement. Perigee can make a stronger promise by testing which dependencies ship, which start work and what each costs when used.

## A feature can cost space before it runs

Define zero cost for an omitted extension as **no attributable code, assets, platform registrations, permissions or runtime activity**. The core still pays for shared extension machinery. Measure that separately against a minimal direct implementation of the same work. A selected plugin pays for its linked code even if no user opens it. Attribute any necessary launch hooks to that plugin and keep its optional work dormant.

Generate a release manifest from the host target, renderer, selected control providers, pack entry points, literal imports and required capabilities. Include every supported conditional path. Require explicit declarations for runtime-selected modules that static analysis cannot resolve. Keep the union required by packs that the release promises to run. Validate compatibility before starting services. Drive Rust registration, native bindings, shrinker rules, platform registrations and packaged resources from that same selection. A camera plugin removed from Rust can still leave a permission or startup provider on Android.

Isolate optional backends in separate packages. Compile the inspector, reload server, verbose tracing and test harnesses only in designated development builds. Keep generators, type stubs and analyzers on the build machine. Check the target dependency tree of each release host independently, since Cargo can unify features requested by multiple paths. Follow unexpected dependencies back to the package that enabled them ([Cargo features](https://doc.rust-lang.org/cargo/reference/features.html#feature-unification)).

| Comparison | What to verify |
|---|---|
| A. Minimal app with the optional package absent | Save the production dependency graph, linked sections, package inventory and idle trace. |
| B. Same app with the package available but disabled | Compare with A. Require no extension-specific dependency, registration, asset or work. Explain metadata and alignment differences. |
| C. Extension selected, never opened | Compare with B. Attribute download bytes, startup allocations, threads, wakeups and first-frame cost. |
| D. Exercise the exact C binary | Measure first use, repeat use, peak memory, cancellation and cleanup. Disable the package again and reproduce B. |

Seed the checks with an intentionally retained payload and registration. A size-only test can miss a leaked permission. A graph-only test can miss an asset copied by a packaging script.

## Reachability mattered across seven compiler profiles

A local experiment built **21 stripped Mach-O executables** on macOS ARM64 with rustc 1.100.1 and LLVM 23.1.5. Each profile had an absent dependency, a compiled dependency without a reachable call and a reachable call behind an argument check. Every executable printed 544 when invoked without arguments. The middle build matched the absent build's file and code section lengths and lacked the payload marker. It still incurred dependency build work. The reachable version retained the marker in every profile. The repeated payload compresses easily, so its file cost says little about distribution size.

| Rust optimization / LTO / codegen units | Absent or unreferenced, bytes | Reachable idle, bytes |
|---|---:|---:|
| 3 / false / 16 | 359,984 | 393,008 |
| 3 / thin / 16 | 340,192 | 373,216 |
| 3 / off / 1 | 359,984 | 393,008 |
| 3 / thin / 1 | 340,192 | 373,216 |
| 3 / fat / 1 | 302,736 | 335,760 |
| s / thin / 1 | 323,776 | 356,800 |
| z / thin / 1 | 323,904 | 356,928 |

To reproduce, create a Rust 2024 binary named `host` with a nested library named `addon`. In the host manifest set `addon = { path = "addon", optional = true }` under dependencies, define features `registered` and `unregistered` each equal to `["dep:addon"]`, and set `strip = "symbols"` in the release profile. Write the bytes of ASCII `PERIGEE_OPTIONAL` repeated 2,048 times to `addon/src/payload`.

```rust
// addon/src/lib.rs
pub fn run(i: usize) -> u8 {
    let blob = include_bytes!("payload");
    blob[i % blob.len()]
}

// host/src/main.rs
fn main() {
    let n = std::env::args().count();
    #[cfg(feature = "registered")]
    if n > 1 { println!("{}", addon::run(n)); }
    println!("{}", (0..n).fold(17usize, |v, i| v.rotate_left(5) ^ i));
}
```

For each row set `CARGO_PROFILE_RELEASE_OPT_LEVEL`, `CARGO_PROFILE_RELEASE_LTO` and `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` respectively. Use a fresh target directory per profile. Run `cargo build --release` first without features and then with each feature separately. Inspect the executable length, marker bytes and `size -m` output after each build. Record the matching `cargo tree -e features` output.

**Start with ThinLTO and Cargo's default 16 release codegen units.** This keeps parallel compilation available. Reducing to one unit saved no bytes with ThinLTO here. Full LTO produced the smallest file, while size optimization s with ThinLTO produced a smaller code section than full LTO. No timing data establishes a winner. Cargo's false setting still permits local thin LTO, and z disables loop vectorization. Set profiles at the workspace root and benchmark stock, full LTO and size-oriented alternatives internally before exposing more user choices ([Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)).

Keep generic registration small. Share validation and decoding bodies across providers. Specialize concrete loops where useful and make one indirect call per ready batch or service request. A [compiler probe](Perigee%20runtime%20and%20extensibility.md#reproducible-compiler-probe) found vectorization in concrete and generic loops but repeated indirect calls in the erased version. Test 0, 1, 10 and 50 generated providers for growth in code, build time and allocations. Rust can generate a separate implementation for each concrete type ([monomorphization](https://rustc-dev-guide.rust-lang.org/backend/monomorph.html)). Inspect Luau's C++ compilation separately. Cross-language LTO requires compatible LLVM tooling and modes ([rustc linker plugin](https://doc.rust-lang.org/rustc/linker-plugin-lto.html)).

## Luau native code generation added 490 KiB

A second macOS ARM64 probe used Rust 1.100.1, mlua 0.11.6, mlua-sys 0.10.0 and Luau 709. The stripped executable grew from **1,572,576 to 2,074,064 bytes** with the luau-jit feature. The two builds used identical external source. This measures feature inclusion and its transitive effects. It establishes neither native execution nor a latency benefit.

The fixture builds 200 rows and calls a button callback in each. Both builds returned 21,992 throughout. With debug level 1, compiled chunks occupied 677, 627 and 651 bytes at optimization levels 0, 1 and 2 respectively. These are in-memory bytecode lengths. A source pack still ships its source. Start at **optimization 1 and debug 1** to retain line and function information. Test level 2 inlining against real update time, compile cost and useful diagnostics ([compiler controls](https://docs.rs/mlua/0.11.6/mlua/struct.Compiler.html), [Luau optimization](https://luau.org/performance/#function-inlining-and-loop-unrolling)).

To reproduce, create a separate Rust 2024 binary with `mlua = { version = "=0.11.6", features = ["luau"] }`, feature `native = ["mlua/luau-jit"]` and release `strip = "symbols"`. Use stock release settings otherwise. Save this fixture as `card.luau` and compare `cargo build --release` with `cargo build --release --features native`. Run each binary and record its length before rebuilding.

```luau
local function label(n)
    return "Course " .. tostring(n)
end
local function row(i)
    return {
        kind = "View",
        style = { gap = 8, padding = 12 },
        children = {
            {kind = "Text", text = label(i)},
            {kind = "Button", label = "Open", on_press = function() return i end},
        },
    }
end
local sum = 0
for i = 1, 200 do
    local r = row(i)
    sum += #r.children[1].text + r.children[2].on_press()
end
return sum
```

```rust
fn main() -> mlua::Result<()> {
    let lua = mlua::Lua::new();
    lua.sandbox(true)?;
    let src = std::fs::read_to_string("card.luau")?;
    for o in 0..3 {
        for g in 0..3 {
            let b = mlua::Compiler::new().set_optimization_level(o)
                .set_debug_level(g).compile(src.as_bytes())?;
            let n = lua.load(&b).set_mode(mlua::ChunkMode::Binary).eval::<u32>()?;
            println!("{o} {g} {} {n}", b.len());
        }
    }
    Ok(())
}
```

The probe executes only bytes it just compiled. Keep source-only packs and reject supplied bytecode. The vendored build includes the compiler and AST alongside the VM. Removing them would require changing the trusted loading path ([Luau build](https://github.com/mlua-rs/luau-src-rs/blob/5acbc9d0dd40d0f7e7d6bfe5d74cda4887eb9180/src/lib.rs), [sandbox assumptions](https://luau.org/sandbox/)). Load reachable modules on demand and measure first interaction before prewarming. Start with in-memory reuse. Defer persistent caching until provenance, integrity, source identity, compiler version and flags can be verified before loading.

## The shipped app decides the release profile

On Android, Kotlin Toolchain 0.13 documents automatic release minification and resource shrinking with module-level ProGuard rules. Pin and verify the selected version. Generate narrow keep rules for actual BoltFFI callbacks, descriptors and constructors. Inspect the final dynamic export table before hiding symbols. Name-based JNI needs matching exports. Test callbacks after reattachment and recovery after a thrown callback in the minified app ([Kotlin Toolchain](https://kotlin-toolchain.org/0.13/user-guide/product-types/android-app/#code-shrinking), [JNI keep rules](https://developer.android.com/topic/performance/app-optimization/jni-keep-rules), [NDK visibility](https://developer.android.com/ndk/guides/symbol-visibility)).

Compare split APK sets with the same arm64 device specification using `bundletool get-size total --apks=app.apks --device-spec=arm64.json`. Report estimated compressed download, installed footprint, DEX, native libraries, resources and packs separately. On Apple enable dead stripping, inspect link maps and compare thinned archive variants. Simulator binaries and whole XCFrameworks cannot predict customer downloads ([bundletool](https://developer.android.com/tools/bundletool), [Xcode settings](https://developer.apple.com/documentation/xcode/build-settings-reference), [app thinning](https://developer.apple.com/documentation/xcode/reducing-your-app-s-size)).

Generate symbols before stripping. Archive private native symbols, R8 mappings and matching Apple dSYMs. Require a synthetic release fault to resolve to the correct function. Keep unwinding where recovery depends on it and test the actual linked panic strategy. Preserve checked arithmetic, validation, permissions, redaction, resource limits and cancellation across configurations ([native symbols](https://developer.android.com/build/include-native-symbols), [Apple symbol matching](https://developer.apple.com/documentation/xcode/locating-a-missing-debug-symbol-file), [Rust unwind limits](https://doc.rust-lang.org/std/panic/fn.catch_unwind.html)).

| [Cards milestone](../../superpowers/plans/2026-12-18-m1-cards.md) | Decision evidence |
|---|---|
| M0, Tasks 2–4 | Verify Android code generation actually runs hot functions and preserves interruption and allocator denial. Exercise shrunk JNI callbacks. Freeze a plain Compose reference. |
| M1, Tasks 5–16 | Enforce exclusion checks. Compare empty host, counter and 200 Cards across profiles. Record build time, first usable frame, tap latency, memory, idle activity and bytes. |
| M1.5 | Run A through D with an independent plugin. Verify removal, cancellation and teardown. Attribute provider growth and compare direct versus batched calls. |
| M2–M4 | Repeat on scrolling, animation and real application journeys. Check Apple archive sizes separately from simulator behavior. Keep native Luau code generation off iOS. |

Investigate the [existing thresholds](Memory%20and%20performance%20budgets%20for%20Perigee.md#compare-the-same-visible-work-at-native-speed), including over 3 MiB extra estimated arm64 download or 100 ms extra median cold startup versus Compose. Require improvement beyond run-to-run noise on held-out journeys before adding Rust PGO or Android Baseline Profiles. Verify profile inclusion and installation through the exact packaging pipeline first ([Rust PGO](https://doc.rust-lang.org/rustc/profile-guided-optimization.html), [Android profile verification](https://developer.android.com/topic/performance/baselineprofiles/debug-baseline-profiles)). Mobile performance and the complete Perigee binary remain unmeasured.

## Conclusion

Make each release explain why an optional dependency ships and when it first does work. A useful build report would trace an unexpected library back to a pack requirement, provider registration or transitive feature. That gives developers a concrete way to remove cost without learning the compiler flags or losing diagnostics when something fails.
