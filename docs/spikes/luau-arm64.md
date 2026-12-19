# Spike: Luau on arm64 Android release

**Verdict: go.** The interpreter runs in a shrunk arm64 release app. Rust can see every heap denial
a script catches, in safe code, through a small guard script. Codegen works but stays off by default.

Run on 20 December 2026 on `emulator-5554` (Android 17, arm64) and macOS arm64 with Rust 1.100.1,
`mlua` 0.11.6, `mlua-sys` 0.10.0, Luau 709 and NDK r28c. Code: `spikes/luau-arm64/`. Each suite ran
from `adb shell` and inside a release app. Emulator timings are provisional.

## Heap denials

`mlua` offers no usable hook. Its denial flag is private, and the next allocator call resets it.
Luau's own callbacks need `unsafe`, which `perigee-luau` forbids.

A script can only swallow the error through `pcall`, `xpcall`, `coroutine.resume` or
`coroutine.close`. `lua/guard.luau` wraps those before `sandbox(true)` freezes the globals. On
"not enough memory" the wrapper writes one byte to a `buffer` that Rust also holds. That write
allocates nothing. Rust reads the byte at each interrupt, before each host command and after each
return, then keeps the fault for good.

| 20 scripts that hide a denial, at 12 and 8 MiB | Interpreter | Codegen |
|---|---|---|
| Missed without the guard | 19 of 20 | 19 of 20 |
| Missed with the guard | 0 | 0 |
| Host commands accepted after the denial | 0 | 0 |
| Later entries accepted | 0 | 0 |

The scripts cover masking `xpcall` handlers, coroutines, yields inside `pcall`, metamethods, sort
and `gsub` callbacks, gradual growth, and small allocations or commands after the failure. Attempts
to replace the wrapped functions or the `buffer` library failed or had no effect. `pcall` results,
`nil` values and yields inside `pcall` behave as before.

Limits of the guard:
- A script that throws the exact string "not enough memory" and catches it retires its own context.
- It covers standard functions only. Any later host function that catches a Lua error must report
  `MemoryError` itself. Send all calls from Rust into Lua through one helper that checks for it.
- Repeat this suite on every `mlua` or Luau upgrade.

## Time budget

Set before running: a 50 ms budget, with control back within 100 ms.

- 12 runaway scripts returned control in 59 ms or less, in both modes. They include loops inside
  `pcall` and coroutines, sorting, `gsub`, and a backtracking pattern in its own process.
- The interrupt stays exhausted, so a script can't catch its way out. Later entry and host commands
  were refused every time.
- This doesn't cover a host function that blocks. Interrupts can't reach it.

## Size, start and speed

| | Interpreter | With codegen |
|---|---|---|
| Stripped `.so` | 1,908,080 bytes | 2,419,584 bytes (+500 KiB) |
| Same, gzipped | 780 KB | 994 KB |
| VM creation with guard, median | 0.05 ms | 0.09 ms |
| Numeric benchmark | 13.3 ms | 3.6 ms (3.7× faster) |
| UI glue benchmark, 2,000 rows | 0.60 ms | 0.48 ms (1.2× faster) |
| Load a 27 KB source pack | 0.5 ms | 4 to 16 ms |

- A Rust `.so` without Luau is about 320 KB, so Luau and the probe add about 1.6 MB.
- The first VM in a cold process usually took about 1 ms. One app launch took 99 ms.
- The numeric speedup shows that hot functions really run as native code, in the app as well.
- **`mlua` turns codegen on as soon as it's linked** and compiles every function while loading. Call
  `enable_jit(false)` unless an app opts in. UI code gains little.

Compiler levels 0, 1 and 2 at debug 1 gave equal results and correct fault lines. Level 2 was at most
5% faster than 1. **Keep optimization 1 and debug 1.** Compiling took about 0.01 ms per small file.

## Memory

- A new context uses 0.45 MiB. With 200 records it uses 0.6 MiB, and it peaks at 1.4 MiB while
  replacing them 200 times. That's far below the 5 MiB (UI) and 3 MiB (headless) review points.
- A 16 MiB Rust buffer left the VM's usage unchanged, so host bytes need their own accounting.

## Bytecode cache: not now

Compiling the 27 KB pack takes 0.46 ms. A verified cache would save about 0.4 ms. The key covered
the source, versions and flags, plus a hash of the bytecode. Changed, corrupt and missing entries all
fell back to source. Bytecode passed off as source was rejected.

## For later tasks

- **Task 8:** remove `loadstring`, `getfenv`, `setfenv`, `collectgarbage`, `gcinfo`, `newproxy`,
  `debug` and `print` from the ambient globals, or allow each on purpose. All exist by default.
- **Tasks 4b and 13, linking:** link `c++_static`, `c++abi` and, for codegen, the compiler runtime
  (`__clear_cache`). Always pass `-z defs`. Without it the `.so` links with C++ symbols missing and
  can only fail when loaded.
- **Tasks 4b and 13, packaging:** Kotlin Toolchain 0.13.0 didn't notice a changed file in `jniLibs/`
  and packaged the old library. Run `kotlin clean` after changing it, or compare the packaged CRC.
- The C++ code is built by the `cc` crate with NDK clang, following Cargo's optimization level. ThinLTO
  applies to the Rust code only.
