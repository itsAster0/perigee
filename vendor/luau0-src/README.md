# Perigee `luau0-src` patch wrapper

Builds Luau from the pinned upstream `luau0-src 0.18.3+luau709` archive without vendoring
upstream C++ sources in git.

## How it works
1. Resolves `luau0-src-0.18.3+luau709.crate` from `PERIGEE_LUAU_CRATE`, `target/luau-cache/`,
   Cargo's local registry cache, or `static.crates.io` (cached into `target/luau-cache/`).
2. Verifies the exact SHA-256 (`e73f7d752fe2ef0a41f132b83d0be154c6ae0ed84967b4df80a16901866be075`).
3. Unpacks `luau/` into Cargo's `OUT_DIR` and applies every `patches/*.patch` file with `patch -p1`.
4. Compiles the Luau libraries with `cc` (zero changes required in `mlua` or `mlua-sys`).

## Active patches (`patches/0001-perigee-vm.patch`)
1. **C++-side interrupt stride (`lstate.h`, `lstate.cpp`, `lvmexecute.cpp`):**
   Adds `uint32_t interrupt_ticks` to `global_State`. `VM_INTERRUPT()` invokes `cb.interrupt(L, -1)`
   once every 64 loop/call ticks instead of crossing C++ -> `mlua` -> Rust on every back-edge.
   Resets to `0` at `luau_execute` entry and after every C/host function call (`LOP_CALL` and
   `luau_precall`), keeping host-driven turn time limits exact.
2. **Native uncatchable OOM (`lstate.h`, `lstate.cpp`, `ldo.cpp`, `lvmexecute.cpp`, `lbaselib.cpp`, `lcorolib.cpp`):**
   Adds sticky `uint8_t oom_breached` to `global_State`, set on `LUA_ERRMEM`. Skips `xpcall`
   error handlers and coroutine `resume_finish` handlers on OOM, and re-throws `LUA_ERRMEM` from
   `pcall`/`xpcall`/`coroutine.resume`/`coroutine.wrap`/`coroutine.close`/`VM_INTERRUPT`/`luau_execute`.
   Replaces the former Lua-level `guard.luau` wrappers completely.

## Upgrading Luau
Update `UPSTREAM_*` constants in `src/lib.rs` (and `version` in `Cargo.toml`) to match `mlua`'s
pinned `luau0-src` version, then refresh `patches/0001-perigee-vm.patch` against the new archive.
