# Perigee `luau0-src` patch wrapper

Builds Luau from the pinned upstream `luau0-src 0.18.3+luau709` archive bundled in
`upstream/luau0-src-0.18.3+luau709.crate` without implicit network fetches during builds.

## How it works
1. Resolves `luau0-src-0.18.3+luau709.crate` offline from `PERIGEE_LUAU_CRATE`, the bundled
   `upstream/luau0-src-0.18.3+luau709.crate`, `target/luau-cache/`, or Cargo's local registry cache.
   Build scripts never invoke `curl` or touch the network.
2. Verifies the exact SHA-256 (`e73f7d752fe2ef0a41f132b83d0be154c6ae0ed84967b4df80a16901866be075`).
3. Unpacks `luau/` into Cargo's `OUT_DIR` and applies every `patches/*.patch` file with `patch -p1`.
4. Compiles the Luau libraries with `cc` and emits `LUAU_VERSION=0.709+perigee-vm1` so
   `perigee-luau` fails closed if a downstream workspace omits `[patch.crates-io]`.

## Active patches (`patches/0001-perigee-vm.patch`)
1. **C++-side interrupt stride (`lstate.h`, `lstate.cpp`, `lvmexecute.cpp`, `CodeGenA64.cpp`, `EmitCommonX64.cpp`, `CodeGenUtils.*`, `NativeState.*`):**
   Adds `uint32_t interrupt_ticks` to `global_State` (kept near `cb` for cache locality and A64
   immediate offsets). Both interpreter `VM_INTERRUPT()` and native codegen `emitInterrupt`
   invoke `cb.interrupt(L, -1)` once every 256 loop/call ticks instead of crossing C++ -> `mlua`
   -> Rust on every back-edge. Resets to `0` at `luau_execute` entry and after every C/host
   function call (`LOP_CALL`, `luau_precall`, `callEpilogC`, and `callFallback`), keeping
   host-driven turn time limits exact.
2. **Native uncatchable OOM (`lstate.h`, `lstate.cpp`, `ldo.cpp`, `lvmexecute.cpp`, `lbaselib.cpp`, `lcorolib.cpp`, `CodeGenA64.cpp`, `EmitCommonX64.cpp`, `CodeGenUtils.*`):**
   Adds sticky `uint8_t oom_breached` to `global_State`, set on `LUA_ERRMEM`. Skips `xpcall`
   error handlers and coroutine `resume_finish` handlers on OOM, and re-throws `LUA_ERRMEM` from
   `pcall`/`xpcall`/`coroutine.resume`/`coroutine.wrap`/`coroutine.close`/`VM_INTERRUPT`/`luau_execute`
   and native codegen interrupt and C-call paths.

## Upgrading Luau
Download the new upstream `luau0-src-<version>.crate` archive into `upstream/`, update
`UPSTREAM_*` constants in `src/lib.rs` (and `version` in `Cargo.toml`) to match `mlua`'s
pinned `luau0-src` version, then refresh `patches/0001-perigee-vm.patch` against the new archive.
