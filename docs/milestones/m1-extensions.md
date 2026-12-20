# External chip

The standalone workspace in `tests/external-plugin` uses only the SDK and types.
Its Android library imports the public Compose API. Both hosts link the same bridge
ABI from separate Cargo workspaces, using the neutral bridge crate name
`perigee-bridge` (`libperigee_bridge.so`, `perigeeEngine`) so BoltFFI emits identical
symbols.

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
The chip uses the public `textStyleFor(recipe)` typography helper in `perigee-compose`,
an accent pair and a fixed icon inset.
The host supplies an optional accent override and uses the standard pair otherwise.

The external host (`chip-host`) replayed all four shared sessions against the
generated registry through `perigee-compose`'s public renderer test seam. Tree
checkpoints and reply bytes matched. The registry passed the generated provider
fixtures for the built-ins and chip.

On the API 37 emulator at 420 dpi the chip had a 12 dp outer inset and a 48 dp
touch target. The measured label baseline matched the drawn text. Pixels changed
to the brand fill and back to the host accent. Replacing the item under the same
key reset its binding once. Removal and recreation gave two connections and two
disconnections. Replaying the retired emitters after reset and recreation added
no presses. These checks use the linked adapter separately from the recorded replay.
