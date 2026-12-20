# External chip

The standalone workspace in `tests/external-plugin` uses only the SDK and types.
Its Android library imports the public Compose API. The host links the same bridge
ABI in a separate Cargo workspace. BoltFFI includes the crate name in its symbols,
so both hosts deliberately call their bridge crate `cards-bridge`.

Run `mise run check`, `mise run check-android` and `mise run check-completions`.
Run `mise run extension-build` and then
`mise exec -- uv run --no-project tests/extension-host/emulator.py` on emulator-5554.
The build compares generated Kotlin bindings, the packaged bundle and native build ID.
An incremental build reused a 765-byte asset after the input grew to 1,934 bytes.
The build retries with fresh output for this Android task alone when inputs disagree.

Registration rejected missing, duplicate and mismatched controls. Reversing plugin
order selected the same binding. Both codecs rejected invalid values. Strict Luau
and editor completion accepted the chip and optional press handler.

On API 37 the first attachment was refused deliberately. Retry received a snapshot.
Three presses produced three increments across theme changes, removal and recreation.
The chip uses the public typography helper, an accent pair and a fixed icon inset.
The host supplies an optional accent override and uses the standard pair otherwise.

Still open are direct baseline and pixel checks, stale emitter and listener accounting,
and replay of the complete renderer suite through the external host.
