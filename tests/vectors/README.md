# Protocol vectors

Bytes and behaviour that every renderer and transport has to share. They name no binding generator.

- `messages.json` lists encoded messages. `type` says which decoder to use. A good one has a `value`,
  and encoding that value gives the same bytes. A bad one has an `error` and must change nothing.
- `sessions.json` lists conversations between an engine and one renderer, in order.
- `shared.json` lists the properties that every component accepts.
- `icons.json` lists the built-in icons: Lucide's path data in a 24x24 box, and the areas painted under
  a filled icon. Both renderers compare their own tables with it.

Steps of a session:

| Step | Meaning for a renderer |
|---|---|
| `engine` | This message arrives. Apply it |
| `lost` | The engine sent this message, and it must not arrive |
| `attach`, `environment`, `press`, `tap`, `healthy` | The host or the user does this. Send exactly these bytes |
| `ack`, `resync` | Send exactly these bytes as a reaction to what arrived |
| `tell` | The host gives the scripts data. Nothing for the renderer to do |
| `nodes` | What has to be on screen now, parents first |

Run `UPDATE_VECTORS=1 cargo test -p perigee-ffi --test vectors` after a change to the protocol.

`lucide_icons.py` writes `icons.json` and both renderers' tables from an unpacked `lucide-static`
package. The command is at the top of the script.
