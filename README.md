# Perigee

An application framework built with Rust and Luau. Screens and features live in Lua packs. A Rust
engine thread runs the scripts, the UI tree and layout. Native renderers draw the result with
Compose on Android, and SwiftUI on iOS later.

It isn't usable yet. The [design](docs/superpowers/specs/2026-12-18-perigee-design.md) says what it
will be, the [architecture](docs/ARCHITECTURE.md) how the parts fit, and the
[plan](docs/superpowers/plans/2026-12-18-m1-cards.md) what works so far.

## Develop

Install [mise](https://mise.jdx.dev), then:

```sh
mise install
mise run check
```

## License

[MIT](LICENSE)
