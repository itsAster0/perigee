# AGENTS.md

Perigee is a cross-platform UI engine, like React Native, built with Rust and Luau. Screens and
features live in Lua packs. A Rust engine thread runs the VM, the UI tree and Taffy layout. Native
renderers draw the result: Compose on Android now, SwiftUI on iOS later, maybe web. Rust is only an
engine: it never contains app features. Everything is added through plugins.

Status: **design done; milestone 1 (Cards, Android) not started.** No code exists yet.

## Read first

| Doc | What it holds |
|---|---|
| `docs/superpowers/specs/2026-12-18-perigee-design.md` | What Perigee is: goals, protocol, layout, navigation, packs, milestones |
| `docs/ARCHITECTURE.md` | The binding rules: crate layers, the plugin model, pack delivery, 32 rules and CI guards |
| `docs/superpowers/plans/2026-12-18-m1-cards.md` | The milestone 1 plan: 17 tasks (1, 1b, 2–16), with tests and steps |
| `docs/research/2026-12-18-prior-art.md` | What other engines got right and wrong, and why the design looks this way |

If docs disagree, the design spec wins, then ARCHITECTURE.md, then the plan. The plan's
"Pre-flight rulings" section settles known conflicts inside the plan.

## How to pick up work

1. Find the first task in the plan whose steps aren't ticked (`- [ ]`). Do tasks in order: the
   spikes (1, 1b, 2, 3) can change the design, so they come first.
2. Read that task, the plan's Global Constraints and its Pre-flight rulings. Nothing else in the
   plan is needed.
3. Do the task test-first as written. Tick its steps in the plan, and commit the ticks with the work.
4. **Stop after each task** and hand it to the user for review. Don't start the next task until the
   user says so.
5. If a spike's verdict is "doesn't work" (option c), stop and bring it to the user. Don't
   redesign on your own.

## Rules

- **Version control is `jj`**, colocated with git. Always pass `--no-pager`. No mutating `git`
  commands. Milestone 1 work goes on the bookmark `m1-cards` (`jj bookmark set m1-cards -r @-`
  after each commit), not on `main`. Conventional Commits, subject under 72 characters. Never push
  unless the user asks.
- **Dependencies:** only those in the plan's Tech Stack. Any other crate or library needs the
  user's OK first.
- **Devices:** use the Android emulator (`emulator-5554`) and the iOS simulator only. Never use a
  physical phone: the user's phone holds another app's real data. On the emulator, never uninstall
  or clear `com.vitap_pal.app` (another project's app). Restore any setting you change, such as
  font scale.
- **Toolchains** come from `mise`: Rust, the Kotlin Toolchain (no Gradle), Java. Use `pnpm` for JS,
  `uv` for Python, `brew` for global tools. Never `sudo`.
- **No secrets** in commits or logs.
- **No app features in Perigee.** Anything app-specific (an HTML parser, a protocol client) is an
  outside plugin. Perigee only gets mechanisms. See ARCHITECTURE.md.
- **Docs** don't mention AI tools or models, and stay plain and short.

## Commands

None yet. Task 5 adds `mise run check` (fmt, clippy, tests, the architecture test, the generated-code
check, the external plugin build). After that, run it before saying a task is done.
