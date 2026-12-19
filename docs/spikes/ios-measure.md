# Spike: iOS text measurement off the main thread

**Verdict: (a).** SwiftUI `Text` draws what TextKit 2 measures on a background queue, with the rules
below. No TextKit view is needed for `Text`. CoreText's framesetter doesn't match.

Run on 20 December 2026 on iOS 27.3 simulators at 3x (iPhone 17e) and 2x (iPad A16), release build,
Xcode 27.3. Code: `spikes/ios-measure/`. Strings: the 20 from task 1 plus one with no directional
letters.

## Rules for `TextPort` on iOS

- **Use TextKit 2** (`NSTextLayoutManager`), with zero line fragment padding. Create and use all its
  objects on the engine thread.
- **Line breaks:** set `lineBreakStrategy = .standard`. Without it, 2 cases broke differently at the
  default size and 12 at the largest.
- **Fonts:** `UIFont.preferredFont(forTextStyle:compatibleWith:)` works on the background queue with
  a trait collection captured on main. Draw with the same font through `Font(font as CTFont)`.
  `.font(.body)` also matches at both sizes tested.
- **Height:** subtract `max(0, font.leading)` from TextKit's height. SwiftUI leaves out the leading
  below the last line (1.67 pt for body). The leading is negative at the largest size.
- **Direction:** SwiftUI takes the base direction from the content and the alignment from the layout
  direction. Use `.natural` direction with an explicit left or right alignment.
- **Pixels:** measure at `widthPx / scale` points. SwiftUI puts baselines on whole pixels, so only
  custom drawing has to snap.

## Parity

252 cases per size and scale: body and title, LTR and RTL, at W−1, W and W+1 physical pixels around
the tightest width.

| TextKit 2 against SwiftUI `Text` | 3x | 2x |
|---|---|---|
| Line breaks, default and largest size | 0 wrong | 0 wrong |
| Baselines (within half a pixel) | 0 wrong | 0 wrong |
| Heights (within one pixel) | 0 wrong | 0 wrong |
| Two lines with truncation | 0 wrong | 0 wrong |
| Rendered images, ink edges per line, LTR and RTL | within 1 px | within 1 px |
| Pixel-identical images | 18 of 21 | 18 of 21 |

- 57 to 60 of 84 groups rewrap at W−1, so the widths sit on real wrap points.
- `Text` reports a different left edge for 18 RTL cases in each set. TextKit counts the trailing
  space there and `Text` doesn't. The rendered ink agrees.
- CoreText differed in line breaks in 33 cases at the default size and 64 at the largest, and in most
  baselines.
- A TextKit 2 view also matched the worker in all 252 cases, so it remains a fallback.
- Negative control: forcing the base direction from the layout kept the same line breaks but
  **reordered the words** of a mixed Arabic and English line. Comparing breaks and baselines alone
  misses this.

## Effect on the `Text` contract (task 6)

| `TextRecipe` field | iOS | Decision |
|---|---|---|
| Base direction | Content. Layout-based needs iOS 26 | Make it explicit and default to content. Compose must set `TextDirection.Content`, because it otherwise follows the layout direction |
| Exact line height | `lineHeight` needs iOS 26. `lineSpacing` only adds space | On iOS 17 to 25, draw text that overrides the leading with the TextKit view, or treat the override as extra spacing |
| Break strategy, hyphenation | Not settable on `Text` | Use the platform default on each side. Don't put them in the portable recipe |
| Tracking, max lines, tail truncation | Available | Keep |
| Text scale | Per role: body grows 3.12×, title2 2.55× at the largest size | Resolve per role on the host, never from one scale factor |

## Threads, palette and time

- With main blocked for 2 s, the worker measured 400 labels in 34 to 76 ms and finished about 1.7 s
  before main resumed.
- A colour-only change on 400 rows still made SwiftUI call `sizeThatFits` twice per row, with every
  size unchanged. The engine does nothing, but SwiftUI repeats native layout work. Look at this again
  in milestone 4.
- A font change called the same number and changed sizes, as expected.
- 400 labels on the worker (simulator, provisional): TextKit 2 took 52 to 446 ms cold and 37 to
  110 ms warm. CoreText took 25 to 78 ms warm. Both varied a lot between runs.

## Not covered

- iOS 17 and 18. Only the 27.3 runtime is installed, and `Text.LayoutKey` needs iOS 18. Repeat the
  image comparison on iOS 17 before milestone 4.
- Hardware timings, custom fonts and late font loads.
- Drawing with an exact line height.
