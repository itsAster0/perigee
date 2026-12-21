# AGENTS.md

Perigee is a standalone application framework built with Rust and Luau. Screens and
features live in Lua packs. A Rust engine thread runs the VM, the UI tree and Taffy layout. Native
renderers draw the result using Android Views (`perigee-view`) and iOS UIKit (`PerigeeUIKit`).

**The Jetpack Compose renderer is deprecated.** Use `android/perigee-view` for all Android UI
work. Leave `android/perigee-compose` and Compose-specific samples and tests unchanged unless
the user explicitly requests Compose work. Skip Compose parity work even when older plans or
specs mention it. Keep running the required checks and report any Compose failures separately.

Status: **M0, M1 (`docs/milestones/m1-cards.md`), M1.5 (`docs/milestones/m1-extensions.md`), M2 (`docs/milestones/m2-interaction.md`), M3 (`docs/milestones/m3-applications.md`), and M4 (`docs/milestones/m4-renderers.md`) have implementations.** Results of the experiments are in `docs/spikes/`.

## Read first

| Doc | What it holds |
|---|---|
| `docs/superpowers/specs/2026-12-18-perigee-design.md` | What Perigee is: goals, protocol, layout, navigation, packs, milestones |
| `docs/ARCHITECTURE.md` | Crate layers, plugins, pack delivery, engine transport, 40 rules and CI guards |
| `docs/superpowers/plans/2026-12-18-m1-cards.md` | M0 experiments (1–4b), M1 Cards (5–16) and M1.5 extensions (17–20) |
| `docs/milestones/m1-cards.md` | M1 Cards gate results, deferred decision and open items |
| `docs/milestones/m1-extensions.md` | M1.5 extension gate results: external chip, workers, streams, lifecycle and cost matrix |
| `docs/milestones/m2-interaction.md` | M2 gate results: Protocol v2, islands, live design switch, controls, nav and reload |
| `docs/milestones/m3-applications.md` | M3 gate results: Protocol v3, grants, handles, controller leases, OS revocation and Tracker app |
| `docs/milestones/m4-renderers.md` | M4 gate results: retained Android View (`perigee-view`), iOS `PerigeeUIKit`, Swift codegen and BoltFFI |
| `docs/research/reports/Release optimization for Perigee.md` | Compiler probes, capability selection and shipped size |
| `docs/research/reports/Perigee extension lessons from history.md` | Control replacement, renderer compatibility and upgrades |
| `docs/research/reports/Perigee runtime and extensibility.md` | Owner loop, external runtimes, service lifetimes and Iroh |
| `docs/research/reports/Runtime customization for Perigee.md` | Independent plugin executors, reply tokens and dispatch measurements |
| `docs/research/reports/Memory and performance budgets for Perigee.md` | VM probes, memory accounting and native benchmark targets |
| `docs/research/reports/Error handling and recovery for Perigee.md` | Failure ownership, isolated probes, retry limits and recovery tests |
| `docs/research/reports/Styling and theming for Perigee.md` | Typed styles, nested themes, native defaults and palette benchmarks |
| `docs/research/reports/Luau developer experience for Perigee.md` | Typed modules, analyzer probes, counter, todo and attendance examples |
| `docs/research/reports/State management for Perigee.md` | Signal semantics, store and reducer examples, subscription and lifecycle tests |
| `docs/research/2026-12-18-prior-art.md` | What other engines got right and wrong, and why the design looks this way |

If docs disagree, the design spec wins, then ARCHITECTURE.md, then the plan. The plan's
"Pre-flight rulings" section settles known conflicts inside the plan.

## How to pick up work

1. Find the first task in the plan whose steps aren't ticked (`- [ ]`). Do tasks in order: the
   experiments include a disposable end-to-end counter before the production workspace.
2. Read that task, the plan's Global Constraints and its Pre-flight rulings. Nothing else in the
   plan is needed.
3. Do the task test-first as written. Tick its steps in the plan, and commit the ticks with the work.
4. **Stop after each task** and hand it to the user for review. Don't start the next task until the
   user says so.
5. If an experiment invalidates an assumption, stop and bring the evidence to the user.

## Rules

- **Version control is `jj`**, colocated with git. Always pass `--no-pager`. No mutating `git`
  commands. Advance `main` (or the active feature bookmark) after each commit (`jj --no-pager
  bookmark set main -r @-`). Conventional Commits, subject under 72 characters. Never push unless
  the user asks.
- **Dependencies:** only those in the plan's Tech Stack. Any other crate or library needs the
  user's OK first.
- **Devices:** use the Android emulator (`emulator-5554`) and the iOS simulator only. Never use a
  physical phone: it holds the user's real data. On the emulator, only install, change or remove
  apps you built for this repo; never uninstall or clear other apps. Restore any setting you
  change, such as font scale.
- **Toolchains** come from `mise`: Rust, the Kotlin Toolchain (no Gradle), Java. Use `pnpm` for JS,
  `uv` for Python, `brew` for global tools. Never `sudo`.
- **No secrets** in commits or logs.
- **Design for new applications.** Consumers adapt to Perigee. Use earlier projects as evidence
  and fixtures. Correct experimental APIs when needed instead of preserving legacy constraints.
- **[Keep releases lean](docs/ARCHITECTURE.md#release-composition).** Exclude unused packages and
  development tools, defer selected work and verify the final artifact. Preserve safety checks.
- **Keep app features outside the engine.** Perigee owns the mechanisms and guarantees. Apps
  extend it through public APIs. If a built-in plugin needs a private hook, improve the public SDK
  for everyone and test it with an outside plugin. See [rule 8](docs/ARCHITECTURE.md#extension-path).
- **Use [strict Luau](docs/superpowers/specs/2026-12-18-perigee-design.md#the-lua-side).** Import
  `@perigee/std`, bind the getter and setter separately, and pass lazy builders to boundaries.
  Keep imports identical in the editor, CLI, headless tests and packaged app.
- **Keep [theme roles](docs/superpowers/specs/2026-12-18-perigee-design.md#styling-and-theming)
  symbolic.** Native controls resolve paint. Rust resolves geometry. Share typography inputs
  between measurement and drawing. A palette change alone must skip engine layout.
- **[Recover at the smallest trustworthy scope](docs/superpowers/specs/2026-12-18-perigee-design.md#errors-and-budgets).**
  A UI reset must never repeat a command. Apps reconcile uncertain writes. Keep an independent
  native exit for terminal failures.
- **[Bound resource use](docs/ARCHITECTURE.md#resource-accounting).** Charge live work until
  release. Enforce cleanup and queue limits in tests. Treat emulator timings as provisional.
- **Give state one owner.** Use [scoped signals](docs/ARCHITECTURE.md#reactive-graph) and
  named actions in Luau, pure reducers for workflows and app repositories for shared records.
  Preserve ordered events through delivery. Keep renderer attachment and mount lifetimes separate.
- **Prove portability one change at a time.** Use the [renderer contract](docs/ARCHITECTURE.md#renderer-compatibility)
  for built-ins and external controls. Inject typed service clients. Track caller cancellation
  separately from [job exit](docs/ARCHITECTURE.md#external-service-lifetimes).
- **Keep the transport replaceable.** Confine BoltFFI to `perigee-ffi` and the native adapters.
  Follow the [transport rules](docs/ARCHITECTURE.md#engine-transport) for every backend.
- **Native capabilities are opt-in.** Use the public [native integration hooks](docs/ARCHITECTURE.md#native-integrations)
  for platform registration, lifecycle and headless work.
- **Docs** don't mention AI tools or models, and stay plain and short.

## Commands

`mise install` sets up the tools. `mise run check` runs formatting, lint, tests, architecture and
dependency checks, generated code and strict Luau. Run it before saying a task is done.

- `mise run check-android` compiles and tests the Kotlin modules. Run it after changing `android/`,
  the protocol, its vectors or a descriptor.
- `mise run generate` after changing a descriptor or `lua/std`.
- `mise run cards-assets` builds the Cards pack into the app. `perigee test samples/cards/lua` replays it headless.
- `mise run check-completions` after changing the generator or the Luau tools.

`mise run check` includes the external plugin and extension host checks.
