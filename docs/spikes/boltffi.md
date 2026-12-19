# Spike: BoltFFI app bridge and engine-thread callbacks

**Verdict: go, with four rules for the adapter.** An app bridge can export its own constructor
through the facade alone. Kotlin callbacks work from a Rust thread in a shrunk release app. No JNI
adapter is needed.

Run on 20 December 2026 on `emulator-5554` (Android 17, arm64) with BoltFFI 0.32.1, Rust 1.100.1,
NDK r28c, Kotlin Toolchain 0.13.0 and its Android plugin 9.3.1. Code: `spikes/boltffi/`. The suite
has 25 checks. All passed in release in both orders, in five more release runs and in a debuggable
build with CheckJNI on. Emulator timings are provisional. 16 KB page devices, other ABIs and
physical hardware weren't tested.

## Rules for the adapter

1. **Never expose the generated `close()`.** Generated synchronous methods borrow the engine without
   keeping it alive, so `close()` during a call frees it under that call. The `race` case shows it.
   A read lock around calls and a write lock around `close()` fixed it. Never close from inside a
   call on the same thread, since that deadlocks the lock.
2. **Every callback returns a `Result`.** When a callback with no return value throws, BoltFFI
   clears the exception and tells nobody. Rust counted 10 deliveries as done although all 10 threw.
   `BatchSink.deliver` must return a typed result, or catch everything in Kotlin and report it.
3. **Guard every export.** A Rust panic that reaches the generated wrapper aborts the process.
   `catch_unwind` inside the export turned the same panic into a typed error. This needs
   `panic = "unwind"`.
4. **Errors carry codes, never class names.** R8 merged two exception classes, and after retrace
   the report named the wrong one. The function name was right.

## App bridge

`bridge` depends on `facade` and `appffi`, not on `boltffi`. It has to contain one line:

```rust
extern crate facade as boltffi;
```

The export macros write paths starting with `::boltffi`, and this alias points them at the facade.
The facade re-exports `export`, `data`, `error`, `scaffolding`, and the hidden modules `__private`
and `__dart_sync_ffi`. Those two are BoltFFI internals, so pin the exact version and rebuild the
bridge on every upgrade. Without the alias the bridge doesn't compile.

- One library holds the exports of all three crates. BoltFFI puts them in one Kotlin package.
- Native symbols contain the crate name, so they can't clash. Kotlin names can: two crates that both
  export `Engine`, `EngineConfig` or the same function fail at generation with a message naming
  both. Give Perigee's exported types distinctive names, so an app's own types don't collide.
- Either API may load the library first.

## Callbacks

| Check | Result |
|---|---|
| 10,000 `measure` and 1,000 `deliver` calls from the engine thread | 0 wrong replies, 45 to 100 ms |
| Deliveries posted to main | all 1,000, in order, bytes intact |
| Thread identity | one thread for every callback, no looper |
| Main blocked for 2 s | `measure` kept working, over 500,000 calls, longest gap 12 to 33 ms |
| Activity recreated, then 1,000 more calls | pass |
| 20 create and dispose cycles, half closed with work queued | no thread left, all 40 callback objects collected |
| Call after `stop` and after `close` | typed error, then `IllegalStateException` |

- The first callback attaches the Rust thread as a daemon. It detaches when the thread ends.
- Java shows the thread as `Thread-3`, not `perigee-engine`. Logs need the name added by hand.
- `stop()` joins the engine thread. Don't call it from main while a callback may wait for main.

## Failures

A valid `measure` call followed each failure and succeeded.

| Failure | Rust or Kotlin sees |
|---|---|
| Declared `MeasureError` from Kotlin | the same typed value |
| Undeclared exception, `OutOfMemoryError`, stack overflow | `Unexpected`, with the text of `toString()` |
| Exception whose `toString()` throws | `Unexpected`, with a generic text |
| Panic on the engine thread or in a guarded export | typed `Panicked` |
| Panic in an unguarded export | process abort |

No exception was left pending. The out-of-memory error was thrown by the test, not by a full heap.

## Release build

- R8 and resource shrinking are on by default. The unused test resources were removed.
- The default Android rules keep native methods. Only these are needed on top:

```
-keep class dev.perigee.spike.ffi.*Callbacks { public static <methods>; }
-keep class dev.perigee.spike.ffi.BoltFfiErrorBufferException { <init>(byte[]); }
```

- Without them the library refuses to load. The reason goes to `stderr`, which Android discards, so
  only `JNI_ERR returned from JNI_OnLoad` shows.
- With `export_c_symbols = false` the library exports only its JNI functions. It stays 16 KB aligned.
- BoltFFI sets no build ID. Add `-Wl,--build-id=sha1` to `extra_args`, or a crash can't be matched to
  its symbols.
- BoltFFI archives the unstripped library. The shipped copy is stripped to 472,152 bytes and has the
  same build ID. The archive resolved a crash to `facade::synthetic_fault_inner at lib.rs:210`.
- `retrace` with the archived `mapping.txt` resolved a Kotlin crash to `syntheticKotlinFault`.

## Run it again

`spikes/boltffi/run.sh build`, then `run.sh case suite engine` or `run.sh case suite app`. The other
cases are `race`, `panic_unguarded`, `crash` and `kotlin_crash`. Set `APK=app-debug.apk` for CheckJNI.
Each case reinstalls the spike app, because updating it brings back the previous activity.
