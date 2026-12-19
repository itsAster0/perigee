# Spike: end-to-end Android counter

**Verdict: go.** A press runs through Luau, Taffy, real text measurement, one BoltFFI batch and
Compose, and the native text matches the engine's rectangles. No thread or parity assumption broke.
One extension rule is needed: controls that grow by themselves share a native container with their
neighbours.

Run on 20 December 2026 on `emulator-5554` (Android 17, arm64, 60 Hz). Release build with R8, plus one
debuggable run with CheckJNI. Code: `spikes/android-counter/`. Emulator timings are provisional.

| Check | Result |
|---|---|
| Press updates the count | Pass. One batch, only the two labels that read the count |
| Growing text wraps and pushes the next line down | Pass, 0 of all texts differ from the engine's size |
| Updates while main is blocked for 2 s | Pass. 1,264 updates, 2 batches, newest state afterwards, next press works |
| Both loop drivers give the same ordered outcome | Pass, 50 threaded runs against the manual one |
| Text budget from task 1 | Pass here, see below |
| Button and chip recipe | Pass, 0 px difference |
| Growing control beside a neighbour | **Fails when the engine places both.** Passes in a shared container |
| Hardware, 120 Hz, API 28, TalkBack | Not tested |

## Round trip

1,000 presses after 50 warmup presses, milliseconds:

| Stage | Median | p95 |
|---|---|---|
| Press to frame commit | 18 to 33 | 36 |
| Press to delivery, in the engine | 1.3 | 3.3 |
| of that: queue wait | 0.2 | 0.6 |
| of that: Luau | 0.03 | 0.1 |
| of that: layout with three text calls | 0.3 | 0.7 |
| Delivery to main | 0.2 | 1.1 |
| Apply to frame commit | 16 to 31 | 33 |

The median jumps between one and two frames from run to run, depending on where the presses land.
Compare p95.

**Deliver with `Handler.createAsync`.** A press makes Android schedule a frame, and until that frame is
done an ordinary `Handler` message waits. The batch then missed the frame: delivery took 14 ms instead
of 0.2 ms and p95 was 50 ms instead of 36 ms, in both of two alternating runs.

## Text calls

400 labels, as in task 1:

| | Cold, 3 launches each | Warm median |
|---|---|---|
| One call per text | 59, 60, 60 ms | 10 to 11 ms |
| One call for all | 33, 52, 50 ms | 9 to 9.4 ms |
| No JNI | not run | 8.3 to 9.2 ms |
| Budget | 100 ms | 32 ms |

JNI costs about 4 µs per text, so it doesn't dominate. Asking for content widths in advance made
presses slightly slower, so leave it out. Cold measurement gains 8 to 27 ms from one call, which is
worth another look if mounting Cards misses its target. These cold runs waited 1.5 s after launch, so
they don't replace task 1's, which missed the budget in three of six launches.

Every text was measured at the exact pixel width it is placed at, at four densities.

## Loop

The manual and the threaded driver run the same `turn()`. Its order is control, finished jobs, due
timers, inputs, layout, delivery. What worked:

- **Control needs no queue.** Acks, environment, revocation and dispose are newest-value slots or flags.
  They can't fill up, and they overtake queued input.
- **Reserve the result slot when admitting a job.** Completion then never blocks or gets lost. The
  permit returns when the job exits, not when its caller cancels.
- **Only a turn enters the VM.** Executor tasks put results in a local queue.
- **Clear the wake flag, then look for work, then sleep.** 1,000 posts placed exactly between looking
  and sleeping all arrived. Swapping the first two steps made that test fail.
- Use a flag with a condition variable, not `thread::park`. Anything else that parks on the engine
  thread could use up its token.
- Keep polling the executor's `tick()` future while asleep, or a finished job can't wake the thread.
- If a cancel and a completion wait for the same turn, the completion wins. The callback runs once.

Also covered: equal deadlines, wall-clock rollback, a full inbox, stalled and dying jobs, revocation,
shutdown, stale and repeated presses, an idle engine that takes no turns, and one thread for the VM
from creation to drop.

## Property payloads

Both formats use the same envelope and carried a component the facade doesn't know.

| 400 text nodes | Tagged | Schema order |
|---|---|---|
| Bytes | 33,890 | 31,090 |
| Rust encode / decode | 0.027 / 0.023 ms | 0.033 / 0.028 ms |
| Kotlin decode | 0.10 ms | 0.07 ms |
| Kotlin allocation | 108 KB | 112 KB |
| A changed schema | Still decodes, or names the property | Silently swaps values |

**Choose tagged payloads**: property ID, type tag, value. They cost 9% more bytes and no meaningful
time, and a mismatch shows up as an error. Generated code is equally simple for both.

Both sides rejected truncation at every byte, trailing bytes, unknown properties, components, nodes and
operations, wrong types, bad tags, huge and negative lengths, and revision gaps. Nothing is allocated
before its length is checked. The spike's Kotlin side applies operations while reading, so a bad batch
leaves half an update behind. The real renderer must decode and check the whole batch first.

## Buttons and chips

Text size plus padding, then a minimum, equals the real control exactly: five button variants, a chip
and an icon chip, six labels in three scripts, at font scales 1.0, 1.3 and 2.0.

| dp | Sides | Top and bottom | Minimum |
|---|---|---|---|
| Filled, tonal, elevated, outlined | 24 | 8 | 58 × 40 |
| Text button | 12 | 8 | 58 × 40 |
| Chip | 16 | 0 | 32 high |
| Chip with icon | 8 before and 16 after, plus 26 for icon and gap | 0 | 32 high |

No bounded Rust measurement hook is needed for these.

- **Turn off `LocalMinimumInteractiveComponentSize` for placed controls.** With it on, a 40 dp button
  grows to 48 dp and leaves its rectangle.
- The touch area still reaches 4 dp beyond the button, so it is 48 dp high. With 0, 4, 8 and 16 dp
  between two buttons, each kept all its own presses and they split the gap evenly.
- Focus bounds equal the engine's rectangle.
- Test presses need a finger tool type. Compose doesn't widen the touch area for others.

## Controls that grow

A text field grew and shrank by one line 20 times above a label.

| | Frames with overlap | Frames with a gap | Worst |
|---|---|---|---|
| Engine places both, one round trip later | 29 | 30 | 63 px, one line |
| Both in one native column | 0 | 0 | 0 |

The field kept focus and cursor in both cases. A component that changes its own size must therefore
own a native container that also holds whatever has to move with it at once. Otherwise the neighbour
jumps one or two frames late.

## Build notes for task 13

- BoltFFI sets the C compiler for Android but not the C++ one. Set `CXX_aarch64_linux_android` and
  `CXXSTDLIB_aarch64_linux_android=c++_static`, and link `-lc++_static -lc++abi`. Don't set the plain
  `CXXSTDLIB`: BoltFFI also builds the crate for the computer.
- An exported parameter can't be called `env`. The generated C code already uses that name.
- A record with only fixed-size fields must be `Copy`.
- The library is 2,123,024 bytes stripped, with Luau, Taffy and BoltFFI.

## Run it again

`cargo test -p engine`, then `run.sh build` and `run.sh case <name>`. Names: `trip`, `wrap`, `stall`,
`text`, `wire`, `metrics`, `expand`. `run.sh case trip sync` shows the slow delivery, and
`run.sh case text batched` the single call. `metrics` and `expand` each print the expected `FAIL` for
the option this report rejects.
