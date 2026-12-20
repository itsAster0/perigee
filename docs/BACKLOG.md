# Backlog

Open verification, platform coverage, and deferred roadmap work after M1–M4.

## Android

### Local emulator & host verification
- [ ] Run a full-sample quiet-host `samples/bench/bench.py` pass comparing `reference`, `cards` (`perigee-compose`), and `view` (`perigee-view`) for multi-round scroll and 60-mount memory stats.
- [ ] Verify live IME composition and selection handoff across a live `selectDesign` switch on `emulator-5554`.
- [ ] Verify a live cancelled predictive-back gesture on a hosted Activity (`perigee-compose` and `perigee-view`).
- [ ] Measure 10,000-row virtualized list release frame timings and fast fling behavior during a deliberate engine stall.
- [ ] Exercise Tracker live process-death kill and relaunch (`am kill`) on the emulator, beyond rotation and saved-state unit tests.
- [ ] Measure per-edit engine work vs native apply breakdown, keyed vs broad selectors, and split APK download breakdown.

### Environment, hardware & manual checks
- [ ] Test earlier Android API levels (API 28–34 AVDs; only API 37 is installed locally).
- [ ] Collect physical-device timings, Perfetto traces, and Luau codegen vs interpreter comparisons.
- [ ] Calibrate default `turn_ms`, `turn_elapsed_ms`, repair deadlines, and rolling caps from slow-device release traces.
- [ ] Perform manual spoken TalkBack audio review across Cards and Tracker.

## iOS

### Local simulator & host verification
- [ ] Run a quiet-host multi-run (`>= 3` runs each) release benchmark via `samples/bench/ios/run_bench.py` comparing Perigee, native UIKit, and SwiftUI.
- [ ] Build a standalone hosted iOS Tracker app (beyond `ios/BoltFFI-Tracker` XCTests) and run the full interaction walkthrough including typing across a design switch.
- [ ] Test multi-scene state restoration across process termination and independent failure recovery with two live Rust engines (current unit tests use fake engines).

### Environment, device & manual checks
- [ ] Run live iOS 17 fallback checks for pre–Liquid Glass materials, bars, and buttons (only iOS 27.3 simulator runtime is installed locally).
- [ ] Measure thinned arm64 device `.ipa` archive sizes and verify an end-to-end crash report capture and symbolication.
- [ ] Perform manual VoiceOver walkthrough (speech, focus order, rotor navigation) and verify reduced motion, reduced transparency, and non-colour cues interactively.

## Deferred roadmap

- [ ] Optional portability proofs: GPUI and Iroh evaluated independently outside the default host.
- [ ] Later milestones: OTA pack delivery plugins, migration and offline recovery tests, and web renderer experiment.
- [ ] Protocol and public API freeze decision.
