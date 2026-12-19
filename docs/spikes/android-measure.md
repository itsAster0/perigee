# Spike: Compose text measurement off the main thread

**Verdict: (b).** `TextMeasurer` on the engine thread produces exactly the layout Compose draws,
provided it gets the setup below. Tasks 11 and 14 can rely on it.

Run on 20 December 2026 on `emulator-5554` (Android 17, arm64, density 2.625, 60 Hz) with Compose
1.12.1, Kotlin Toolchain 0.13.0 and an R8 release build. Emulator timings are provisional.
Code: `spikes/android-measure/`. Strings: `spikes/text-strings.json`.

## What the measurer needs

| Resource | Source | Notes |
|---|---|---|
| `FontFamily.Resolver` | `LocalFontFamilyResolver`, captured once | One resolver can be shared across threads |
| `Density` | `LocalDensity`, captured per environment | Immutable. Carries the nonlinear font scale table. A scalar `fontScale` isn't enough |
| `LayoutDirection` | Per request | |
| `TextStyle` | Fully resolved, the same value the renderer draws with | See below |
| `TextMeasurer` | One per thread | It isn't thread-safe. Construction needs no composition |

- **Resolve the style once and use it for both.** `Text(style = ...)` uses the given style as is and
  ignores `LocalTextStyle`. Measuring with the ambient style merged in moved baselines by 3 to 5 px
  (18 of 20 strings wrong). `textStyleFor(recipe, env)` must return the final style.
- **A late font changes metrics without changing the style.** Measurement returns the fallback first
  and the new font later, so an engine cache must include a font load revision. `TextMeasurer`'s own
  cache noticed the change by itself.
- **Fix the width on both sides.** Use `minWidth == maxWidth` in the measurer and in the renderer's
  `layout` modifier.

## Parity

480 cases per font scale: 20 strings, body and title, LTR and RTL, unlimited and two lines with
ellipsis, at W−1, W and W+1. W is the tightest width that holds the longest line, so the widths sit
on real wrap points. Compared: line count, line ends, visible ends, baselines, line edges, size and
overflow.

| Font scale | Mismatches | Groups that rewrap at W−1 |
|---|---|---|
| 1.0 | 0 of 480 | 73 of 80 |
| 2.0 (maximum) | 0 of 480 | 69 of 80 |

- Scaling at 2.0 is nonlinear: 14 sp grew 1.86×, 30 sp grew 1.27×.
- A string measured at its own intrinsic width never wrapped.
- The long URL breaks inside its box. One line reported a right edge 0.18 px past the box, which is
  below one pixel.
- Drawing the worker's own layout gave the same pixels as `Text` (0 differing).
- 8,000 runs on four threads, sharing one resolver while main drew, had 0 mismatches.

## Stall, fonts and palette

- With main blocked for 2 s, the worker measured 400 labels plus an unresolved font family in 20 to
  28 ms and finished about 1.8 s before main resumed.
- EmojiCompat loaded its font after the first measurement. Emoji metrics didn't change for these
  strings and still matched.
- Cost of a change to 400 visible labels at a fixed width:

| Change | Compose text layouts | Allocated |
|---|---|---|
| Colour through `BasicText(color = { ... })` | 0 | 64 KiB or less |
| Colour through `Text(color = ...)` | 0 (labels recompose) | about 0.5 MiB |
| Same, with a new `onTextLayout` lambda each time | 400 | about 10 MiB |
| Font family | 400, matching the engine's new metrics | about 10 MiB |

Renderers should read colour in the draw phase and keep `onTextLayout` lambdas stable.

## Time for 200 cards (400 labels), layout cache off

The budget was set before profiling: 100 ms cold, 32 ms warm.

| Run | Result | Budget |
|---|---|---|
| Cold, six launches at scale 1.0 | 56, 60, 66, 115, 127, 128 ms | **Missed in 3 of 6** |
| Warm, new text, medians | 11 to 28 ms | Met |
| Warm, repeated text, medians | 8 to 16 ms | |
| Warm, intrinsic width, medians | 10 to 13 ms | |

- Cold time is dominated by first use of fonts and code. It runs off main, so it delays the first
  frame and doesn't block input. Task 4b rechecks it, and measuring only visible cards first would
  reduce it.
- The worker allocates about 2 MiB per 400 labels.
- In a trace, worker measurement and Compose's own text layout were separate sections on separate
  threads. Compose lays out the same 400 labels again on main in 16 to 23 ms.

## Normal `Text` or premeasured drawing

Mounting 400 labels, four alternating rounds at each scale:

| | `Text` | Drawing the worker's layout |
|---|---|---|
| Worst frame, scale 1.0 | 50 to 67 ms | 17 to 34 ms |
| Allocated on mount | about 4.7 MiB | about 1.3 MiB |
| Semantics | Text, text layout result, text substitution | Text only |

**Keep standard `Text`.** Premeasured drawing is faster and pixel-identical, but loses the layout
result that accessibility services use to navigate by character, and the substitution hooks used for
translation. Revisit if task 16 shows mount time is the bottleneck.

## Not covered

- Hardware timings, other densities (task 16 covers 2.625 and 3.5) and fonts bundled with an app.
- JNI traffic (task 4b).
