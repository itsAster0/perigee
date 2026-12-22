#if canImport(UIKit)
import CoreGraphics
import Foundation
import LocalAuthentication
import PerigeeAPI
import UIKit
import XCTest
@testable import PerigeeUIKit

final class ControlsIntegrationTests: XCTestCase {
    private func makeEnvironment(
        width: Int32 = 800,
        height: Int32 = 1600,
        density: Float = 2.0,
        themeRevision: Int32 = 1,
        fontRevision: Int32 = 1,
        rtl: Bool = false,
        controls: [String: ControlMetrics] = ButtonUIKitBinding.defaultMetrics
    ) -> Environment {
        Environment(
            width: width,
            height: height,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: density,
            fontScale: 1.0,
            locale: "en-US",
            rtl: rtl,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: fontRevision,
            themeRevision: themeRevision,
            metrics: Metrics(generation: 1, controls: controls)
        )
    }

    private func eventMask(_ events: UInt8...) -> UInt32 {
        events.reduce(0) { acc, event in acc | (UInt32(1) << UInt32(event - 1)) }
    }

    private func viewportEvents(from engine: FakeEngine) -> [Event] {
        engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.event == ListEvents.onViewport {
                return e
            }
            return nil
        }
    }

    private func editEvents(from engine: FakeEngine) -> [Event] {
        engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.event == TextInputEvents.onEdit {
                return e
            }
            return nil
        }
    }

    private func islandReports(from engine: FakeEngine) -> [IslandReport] {
        engine.sent.compactMap { msg in
            if case let .islandReport(r) = msg {
                return r
            }
            return nil
        }
    }

    // MARK: - 1. List Virtualization: windowOffset via childContainer, viewportTop on scrollRevision, initial & resize viewport

    @MainActor
    func testListVirtualizationWindowOffsetViaChildContainerVerticalAndHorizontal() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/list", control: "@perigee/uikit-list"),
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        4: .choice(ListAxis.vertical.rawValue),
                        5: .number(5000.0), // contentExtent (pt)
                        6: .number(1200.0), // windowOffset (pt)
                        7: .number(1200.0), // viewportTop (pt)
                        8: .whole(1),       // scrollRevision
                    ],
                    binding: Binding(generation: 1, events: eventMask(ListEvents.onViewport)),
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 120),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 2, parent: 1,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 120, width: 400, height: 160),
                    content: nil
                ),
            ]
        )))

        let listView = try XCTUnwrap(replay.node(1)?.view as? PerigeeListView)
        let row1 = try XCTUnwrap(replay.node(2)?.view)
        let row2 = try XCTUnwrap(replay.node(3)?.view)
        let listBinding = ListUIKitBinding()
        let container = listBinding.childContainer(for: listView)

        XCTAssertTrue(container !== listView, "List must host windowed rows inside a dedicated childContainer")
        XCTAssertTrue(row1.superview === container)
        XCTAssertTrue(row2.superview === container)
        XCTAssertEqual(listView.contentSize, CGSize(width: 200, height: 5000))
        XCTAssertEqual(container.frame.origin.x, 0, accuracy: 0.5)
        XCTAssertEqual(container.frame.origin.y, 1200, accuracy: 0.5)
        XCTAssertEqual(row1.convert(row1.bounds, to: listView).origin.y, 1200, accuracy: 0.5)
        XCTAssertEqual(row2.convert(row2.bounds, to: listView).origin.y, 1260, accuracy: 0.5)

        // Advance windowOffset to 2400 -> childContainer origin moves without remounting rows.
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .set(id: 1, props: [6: .number(2400.0)]),
            ]
        )))
        XCTAssertEqual(container.frame.origin.y, 2400, accuracy: 0.5)
        XCTAssertEqual(row1.convert(row1.bounds, to: listView).origin.y, 2400, accuracy: 0.5)
        XCTAssertEqual(row2.convert(row2.bounds, to: listView).origin.y, 2460, accuracy: 0.5)

        // Switch axis to horizontal with windowOffset = 800 -> childContainer shifts along X.
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [
                .set(id: 1, props: [
                    4: .choice(ListAxis.horizontal.rawValue),
                    5: .number(4000.0),
                    6: .number(800.0),
                ]),
                .place(id: 2, rect: PxRect(left: 80, top: 0, width: 120, height: 800), content: nil, measureRev: nil),
            ]
        )))
        XCTAssertEqual(listView.contentSize, CGSize(width: 4000, height: 400))
        XCTAssertEqual(container.frame.origin.x, 800, accuracy: 0.5)
        XCTAssertEqual(container.frame.origin.y, 0, accuracy: 0.5)
        XCTAssertEqual(row1.convert(row1.bounds, to: listView).origin.x, 840, accuracy: 0.5)
    }

    @MainActor
    func testListAppliesViewportTopOnMountAndScrollRevisionAndPreservesLiveScroll() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/list", control: "@perigee/uikit-list"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        4: .choice(ListAxis.vertical.rawValue),
                        5: .number(4000.0),
                        6: .number(200.0),
                        7: .number(300.0), // initial viewportTop
                        8: .whole(0),      // scrollRevision 0
                    ],
                    binding: Binding(generation: 1, events: eventMask(ListEvents.onViewport)),
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
            ]
        )))

        let listView = try XCTUnwrap(replay.node(1)?.view as? PerigeeListView)
        XCTAssertEqual(listView.contentOffset.y, 300, accuracy: 0.5, "Initial viewportTop must apply on mount")

        // User scrolls live to y = 650.
        engine.sent.removeAll()
        listView.setContentOffset(CGPoint(x: 0, y: 650), animated: false)
        let scrollEvents = viewportEvents(from: engine)
        XCTAssertEqual(scrollEvents.count, 1)
        XCTAssertEqual(scrollEvents.first?.payload[1], .whole(1300)) // 650pt * 2x
        XCTAssertEqual(scrollEvents.first?.payload[6], .whole(0))    // scrollRevision 0

        // Normal window response keeps scrollRevision = 0: must NOT overwrite live scroll offset!
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .set(id: 1, props: [
                    6: .number(500.0),
                    7: .number(300.0),
                    8: .whole(0),
                ]),
            ]
        )))
        XCTAssertEqual(listView.contentOffset.y, 650, accuracy: 0.5, "Same scrollRevision must preserve live scroll offset")

        // Anchor correction / jump advances scrollRevision to 1 -> applies new viewportTop = 1500!
        engine.sent.removeAll()
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [
                .set(id: 1, props: [
                    6: .number(1400.0),
                    7: .number(1500.0),
                    8: .whole(1),
                ]),
            ]
        )))
        XCTAssertEqual(listView.contentOffset.y, 1500, accuracy: 0.5, "Advancing scrollRevision must apply viewportTop")
        XCTAssertTrue(viewportEvents(from: engine).isEmpty, "Programmatic scrollRevision jump must not echo onViewport")

        // Out-of-range viewportTop clamps to max scroll (4000 - 400 = 3600).
        replay.deliver(.batch(Batch(
            target: target,
            base: 3,
            revision: 4,
            environment: 1,
            ops: [
                .set(id: 1, props: [
                    7: .number(99999.0),
                    8: .whole(2),
                ]),
            ]
        )))
        XCTAssertEqual(listView.contentOffset.y, 3600, accuracy: 0.5)
    }

    @MainActor
    func testListEmitsInitialAndResizeViewportEvents() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/list", control: "@perigee/uikit-list"),
        ])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        engine.sent.removeAll()

        // Initial mount with non-zero rect must emit onViewport without waiting for a scroll gesture.
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        3: .whole(6),       // overscan
                        4: .choice(ListAxis.vertical.rawValue),
                        5: .number(3000.0), // contentExtent
                        7: .number(100.0),  // viewportTop
                        8: .whole(0),       // scrollRevision
                    ],
                    binding: Binding(generation: 1, events: eventMask(ListEvents.onViewport)),
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
            ]
        )))

        let initialEvents = viewportEvents(from: engine)
        XCTAssertEqual(initialEvents.count, 1, "Initial non-zero list mount must emit onViewport")
        XCTAssertEqual(initialEvents.first?.payload[1], .whole(200))  // topPx = 100pt * 2
        XCTAssertEqual(initialEvents.first?.payload[2], .whole(800))  // heightPx
        XCTAssertEqual(initialEvents.first?.payload[4], .number(2.0)) // density
        XCTAssertEqual(initialEvents.first?.payload[5], .whole(6))    // overscan
        XCTAssertEqual(initialEvents.first?.payload[6], .whole(0))    // scrollRevision
        XCTAssertEqual(initialEvents.first?.payload[7], .whole(400))  // crossPx

        // Re-delivering the same rect must NOT emit a duplicate viewport event.
        engine.sent.removeAll()
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .place(id: 1, rect: PxRect(left: 0, top: 0, width: 400, height: 800), content: nil, measureRev: nil),
            ]
        )))
        XCTAssertTrue(viewportEvents(from: engine).isEmpty)

        // Resizing via engine placement must emit a fresh viewport event with the new heightPx & crossPx.
        engine.sent.removeAll()
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [
                .place(id: 1, rect: PxRect(left: 0, top: 0, width: 600, height: 1000), content: nil, measureRev: nil),
            ]
        )))
        let resizeEvents = viewportEvents(from: engine)
        XCTAssertEqual(resizeEvents.count, 1, "Resizing list viewport must emit onViewport")
        XCTAssertEqual(resizeEvents.first?.payload[2], .whole(1000)) // new heightPx
        XCTAssertEqual(resizeEvents.first?.payload[7], .whole(600))  // new crossPx

        // Direct UIKit bounds resize also reports updated viewport dimensions.
        let listView = try XCTUnwrap(replay.node(1)?.view as? PerigeeListView)
        engine.sent.removeAll()
        listView.frame = CGRect(x: 0, y: 0, width: 320, height: 480)
        listView.layoutIfNeeded()
        let boundsResizeEvents = viewportEvents(from: engine)
        XCTAssertEqual(boundsResizeEvents.count, 1)
        XCTAssertEqual(boundsResizeEvents.first?.payload[2], .whole(960))
        XCTAssertEqual(boundsResizeEvents.first?.payload[7], .whole(640))
    }

    // MARK: - 2. TextInput: IME pending engine values, editSeq monotonicity, UTF-16 surrogate clamping, reset

    @MainActor
    func testTextInputEditSeqGuardAndImePendingReplacement() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        let engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/text-input", control: "@perigee/uikit-text-input"),
        ])
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: window)
        window.makeKeyAndVisible()
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        1: .string("hello"),
                        2: .string("Type here"),
                        6: .whole(40), // initial editSeq = 40
                    ],
                    binding: Binding(generation: 1, events: eventMask(TextInputEvents.onEdit, TextInputEvents.onSubmit)),
                    rect: PxRect(left: 0, top: 0, width: 600, height: 88),
                    content: nil,
                    measureRev: 1
                ),
            ]
        )))

        let input = try XCTUnwrap(replay.node(1)?.view as? PerigeeTextInputView)
        XCTAssertEqual(input.text, "hello")
        XCTAssertEqual(input.localEditSeq, 40, "Programmatic initial editSeq must synchronize localEditSeq")
        XCTAssertTrue(input.becomeFirstResponder())
        defer { input.resignFirstResponder() }

        // User types two characters -> localEditSeq advances 41, 42.
        engine.sent.removeAll()
        input.insertText("!")
        input.insertText("!")
        let typed = editEvents(from: engine)
        XCTAssertEqual(typed.count, 2)
        XCTAssertEqual(typed[0].payload[1], .string("hello!"))
        XCTAssertEqual(typed[0].payload[2], .whole(41))
        XCTAssertEqual(typed[1].payload[1], .string("hello!!"))
        XCTAssertEqual(typed[1].payload[2], .whole(42))
        XCTAssertEqual(input.localEditSeq, 42)

        // Delayed stale clear at editSeq = 41 MUST be ignored while edit 42 is live!
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string(""), 6: .whole(41)]),
            ]
        )))
        XCTAssertEqual(input.text, "hello!!", "Stale editSeq must not clobber newer local edit")
        XCTAssertEqual(input.localEditSeq, 42)

        // Matching editSeq = 42 applies cleanly.
        replay.deliver(.batch(Batch(
            target: target,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("cleared"), 6: .whole(42)]),
            ]
        )))
        XCTAssertEqual(input.text, "cleared")
        XCTAssertEqual(input.localEditSeq, 42)

        // IME Subcase A: Active composition defers engine value; unmarking unchanged text applies pending value!
        engine.sent.removeAll()
        input.setMarkedText("ni", selectedRange: NSRange(location: 2, length: 0))
        XCTAssertNotNil(input.markedTextRange, "UITextField in key window must have active markedTextRange")
        let seqDuringCompose = input.localEditSeq
        XCTAssertEqual(seqDuringCompose, 43)

        replay.deliver(.batch(Batch(
            target: target,
            base: 3,
            revision: 4,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("from_script"), 6: .whole(seqDuringCompose)]),
            ]
        )))
        XCTAssertNotEqual(input.text, "from_script", "Engine update must defer while IME composition is active")
        XCTAssertNotNil(input.markedTextRange)

        engine.sent.removeAll()
        input.unmarkText()
        XCTAssertNil(input.markedTextRange)
        XCTAssertEqual(input.text, "from_script", "Deferred engine value must apply when composition ends without new edit")
        XCTAssertTrue(editEvents(from: engine).isEmpty, "Applying deferred engine value must not emit a bogus onEdit")

        // IME Subcase B: Engine sends replacement at seq 44 during composition, then IME commits new kanji -> kanji wins!
        input.setMarkedText("wo", selectedRange: NSRange(location: 2, length: 0))
        XCTAssertNotNil(input.markedTextRange)
        let seqBeforeKanji = input.localEditSeq
        XCTAssertEqual(seqBeforeKanji, 44)

        replay.deliver(.batch(Batch(
            target: target,
            base: 4,
            revision: 5,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("stale_override"), 6: .whole(seqBeforeKanji)]),
            ]
        )))
        engine.sent.removeAll()
        input.insertText("我") // Commits kanji, replacing marked "wo" and advancing localEditSeq to 45
        XCTAssertNil(input.markedTextRange)
        XCTAssertEqual(input.text, "from_script我", "Committed IME kanji must win over stale deferred engine value")
        XCTAssertEqual(input.localEditSeq, 45)
        let kanjiEdits = editEvents(from: engine)
        XCTAssertEqual(kanjiEdits.last?.payload[1], .string("from_script我"))
        XCTAssertEqual(kanjiEdits.last?.payload[2], .whole(45))

        // IME Subcase C: Engine sends a strictly NEWER editSeq (50) during composition -> applies even after commit (47).
        input.setMarkedText("hi", selectedRange: NSRange(location: 2, length: 0))
        XCTAssertEqual(input.localEditSeq, 46)
        replay.deliver(.batch(Batch(
            target: target,
            base: 5,
            revision: 6,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("force_reset"), 6: .whole(50)]),
            ]
        )))
        input.insertText("日")
        XCTAssertEqual(input.text, "force_reset", "Pending replacement with newer editSeq must apply on composition end")
        XCTAssertEqual(input.localEditSeq, 50)

        // Mid-surrogate UTF-16 clamping must never split a surrogate pair.
        XCTAssertEqual(PerigeeTextInputView.clampUTF16(7, in: "Hello 👋"), 6)
        XCTAssertEqual(PerigeeTextInputView.clampUTF16(8, in: "Hello 👋"), 8)
        XCTAssertEqual(PerigeeTextInputView.clampUTF16(0, in: "Hello 👋"), 0)

        // Binding generation reset clears sequence state and applies fresh props.
        replay.deliver(.batch(Batch(
            target: target,
            base: 6,
            revision: 7,
            environment: 1,
            ops: [
                .set(id: 1, props: [1: .string("fresh"), 6: .whole(0)]),
                .bind(id: 1, binding: Binding(generation: 2, events: eventMask(TextInputEvents.onEdit, TextInputEvents.onSubmit))),
            ]
        )))
        XCTAssertEqual(input.text, "fresh")
        XCTAssertEqual(input.localEditSeq, 0)

        // Acknowledging an edit with equal text must advance lastAppliedSeq and return false
        // without rewriting UITextField.text or queueing a deferred replacement while composing.
        input.text = "DEMO"
        input.sendActions(for: .editingChanged)
        let ackSeq = input.localEditSeq
        XCTAssertFalse(input.applyProgrammatic(value: "DEMO", editSeq: ackSeq))
        XCTAssertEqual(input.lastAppliedSeq, ackSeq)

        input.setMarkedText("2026", selectedRange: NSRange(location: 4, length: 0))
        let composingSeq = input.localEditSeq
        let currentMarked = input.text ?? ""
        XCTAssertFalse(input.applyProgrammatic(value: currentMarked, editSeq: composingSeq))
        XCTAssertEqual(input.lastAppliedSeq, composingSeq)
        input.insertText("2026")
        XCTAssertEqual(input.text, "DEMO2026")
    }

    // MARK: - 3. Paint-only updates across controls (especially Button)

    @MainActor
    func testPaletteOnlyUpdateSkipsLayoutForButtonAndAllControls() throws {
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
            ComponentChoice(name: "@perigee/image", control: "@perigee/uikit-image"),
            ComponentChoice(name: "@perigee/switch", control: "@perigee/uikit-switch"),
            ComponentChoice(name: "@perigee/slider", control: "@perigee/uikit-slider"),
            ComponentChoice(name: "@perigee/text-input", control: "@perigee/uikit-text-input"),
            ComponentChoice(name: "@perigee/list", control: "@perigee/uikit-list"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 400, height: 800))
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: window)
        window.makeKeyAndVisible()
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )

        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [SharedPropID.background: .color(.role(.surface, .fill))],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1600),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Palette Paint Test")],
                    binding: .none,
                    rect: PxRect(left: 20, top: 20, width: 400, height: 60),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [1: .string("Filled"), 2: .choice(ButtonVariant.filled.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(ButtonEvents.onPress)),
                    rect: PxRect(left: 20, top: 100, width: 240, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 3, parent: 1,
                    props: [1: .string("Tonal"), 2: .choice(ButtonVariant.tonal.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(ButtonEvents.onPress)),
                    rect: PxRect(left: 20, top: 200, width: 240, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 3, parent: 1,
                    props: [1: .string("Outlined"), 2: .choice(ButtonVariant.outlined.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(ButtonEvents.onPress)),
                    rect: PxRect(left: 20, top: 300, width: 240, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 6, kind: 4, parent: 1,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 20, top: 400, width: 400, height: 120),
                    content: PxSize(width: 400, height: 300)
                ),
                NodeRecord(
                    id: 7, kind: 5, parent: 1,
                    props: [1: .string("star.fill"), 3: .color(.role(.accent, .fill))],
                    binding: .none,
                    rect: PxRect(left: 20, top: 540, width: 64, height: 64),
                    content: nil
                ),
                NodeRecord(
                    id: 8, kind: 6, parent: 1,
                    props: [1: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(SwitchEvents.onChange)),
                    rect: PxRect(left: 20, top: 620, width: 102, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 9, kind: 7, parent: 1,
                    props: [1: .number(0.5), 2: .number(0.0), 3: .number(1.0)],
                    binding: Binding(generation: 1, events: eventMask(SliderEvents.onChange)),
                    rect: PxRect(left: 20, top: 720, width: 240, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 10, kind: 8, parent: 1,
                    props: [1: .string("Hello")],
                    binding: Binding(generation: 1, events: eventMask(TextInputEvents.onEdit)),
                    rect: PxRect(left: 20, top: 820, width: 320, height: 88),
                    content: nil,
                    measureRev: 1
                ),
                NodeRecord(
                    id: 11, kind: 9, parent: 1,
                    props: [5: .number(2000.0), 6: .number(0.0), 7: .number(0.0), 8: .whole(0)],
                    binding: Binding(generation: 1, events: eventMask(ListEvents.onViewport)),
                    rect: PxRect(left: 20, top: 920, width: 320, height: 200),
                    content: nil
                ),
            ]
        )))

        // Flush initial layout so every view starts clean.
        window.setNeedsLayout()
        window.layoutIfNeeded()

        let textView = try XCTUnwrap(replay.node(2)?.view as? PerigeeTextView)
        let filledButton = try XCTUnwrap(replay.node(3)?.view as? PerigeeButtonView)
        let tonalButton = try XCTUnwrap(replay.node(4)?.view as? PerigeeButtonView)
        let outlinedButton = try XCTUnwrap(replay.node(5)?.view as? PerigeeButtonView)
        let imageView = try XCTUnwrap(replay.node(7)?.view as? UIImageView)
        let switchView = try XCTUnwrap(replay.node(8)?.view as? PerigeeSwitchView)
        let sliderView = try XCTUnwrap(replay.node(9)?.view as? PerigeeSliderView)
        let textInput = try XCTUnwrap(replay.node(10)?.view as? PerigeeTextInputView)

        let allControlViews: [UIView] = (1...11).compactMap { replay.node(UInt64($0))?.view }
        XCTAssertEqual(allControlViews.count, 11)
        for v in allControlViews {
            XCTAssertFalse(v.layer.needsLayout(), "View \(type(of: v)) should be laid out cleanly before palette switch")
        }

        textView.resetDiagnostics()
        filledButton.resetDiagnostics()
        tonalButton.resetDiagnostics()
        outlinedButton.resetDiagnostics()
        replay.renderer.store.resetDiagnostics()
        textPort.resetDiagnostics()
        engine.sent.removeAll()

        let lightFilledBg = filledButton.resolvedBackgroundColor
        let lightFilledFg = filledButton.resolvedForegroundColor
        let lightTonalFg = tonalButton.resolvedForegroundColor
        let lightOutlinedStroke = outlinedButton.resolvedStrokeColor

        // Palette-only surroundings change + empty batch (0 ops).
        replay.offer(
            environment: makeEnvironment(density: 2.0, themeRevision: 2),
            palette: .defaultDark,
            textPort: textPort
        )
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 2, ops: [])))

        // Assert ZERO views requested layout during the palette-only switch (especially UIButton!).
        XCTAssertEqual(replay.renderer.store.layoutApplyCount, 0)
        XCTAssertEqual(replay.renderer.store.appearanceOnlyCount, 1)
        XCTAssertEqual(textPort.measureCalls, 0)
        XCTAssertTrue(islandReports(from: engine).isEmpty, "Palette-only switch must not trigger TextInput island report")
        for v in allControlViews {
            XCTAssertFalse(
                v.layer.needsLayout(),
                "Palette-only update must not dirty layout on \(type(of: v))"
            )
        }

        // Flush layout and verify TextView and Buttons still had 0 layout passes and updated paint colors!
        window.layoutIfNeeded()
        XCTAssertEqual(textView.layoutPassCount, 0)
        XCTAssertEqual(textView.displayInvalidateCount, 1)
        XCTAssertEqual(textView.defaultColor, UIKitPalette.defaultDark.surfaceInk)
        XCTAssertEqual(filledButton.layoutPassCount, 0)
        XCTAssertEqual(filledButton.displayInvalidateCount, 1)
        XCTAssertEqual(filledButton.resolvedBackgroundColor, UIKitPalette.defaultDark.accent)
        XCTAssertEqual(filledButton.resolvedForegroundColor, UIKitPalette.defaultDark.accentInk)
        XCTAssertNotEqual(filledButton.resolvedBackgroundColor, lightFilledBg)
        XCTAssertNotEqual(filledButton.resolvedForegroundColor, lightFilledFg)
        XCTAssertEqual(tonalButton.layoutPassCount, 0)
        XCTAssertEqual(tonalButton.displayInvalidateCount, 1)
        XCTAssertEqual(tonalButton.resolvedForegroundColor, UIKitPalette.defaultDark.tonalInk)
        XCTAssertNotEqual(tonalButton.resolvedForegroundColor, lightTonalFg)
        XCTAssertEqual(outlinedButton.layoutPassCount, 0)
        XCTAssertEqual(outlinedButton.displayInvalidateCount, 1)
        XCTAssertEqual(outlinedButton.resolvedStrokeColor, UIKitPalette.defaultDark.outline)
        XCTAssertNotEqual(outlinedButton.resolvedStrokeColor, lightOutlinedStroke)
        XCTAssertEqual(imageView.tintColor, UIKitPalette.defaultDark.accent)
        XCTAssertEqual(switchView.onTintColor, UIKitPalette.defaultDark.accent)
        XCTAssertEqual(sliderView.minimumTrackTintColor, UIKitPalette.defaultDark.accent)
        XCTAssertEqual(textInput.textColor, UIKitPalette.defaultDark.surfaceInk)
        XCTAssertEqual(textInput.tintColor, UIKitPalette.defaultDark.accent)
        // Filled, tonal and outlined buttons must still keep accessibility labels.
        XCTAssertEqual(filledButton.accessibilityLabel, "Filled")
        XCTAssertEqual(tonalButton.accessibilityLabel, "Tonal")
        XCTAssertEqual(outlinedButton.accessibilityLabel, "Outlined")
    }

    // MARK: - 4. TextKit 2 natural width cache reuse, alignment & thread safety

    func testTextKit2NaturalWidthCacheReuseAndAlignment() throws {
        let traits = UITraitCollection(preferredContentSizeCategory: .large)
        let port = TextKit2Port(traitCollection: traits, cacheCapacity: 128)
        port.update(traitCollection: traits, generation: 1)

        let spans = [MetricSpan(text: "Hello world")]
        let style = TextStyle(role: .body)

        // 1. Measure natural single-line width (.max).
        let maxReq = TextRequest(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        )
        let natural = try port.measure(maxReq)
        XCTAssertEqual(natural.lines, 1)
        XCTAssertFalse(natural.overflow)
        XCTAssertGreaterThan(natural.width, 0)
        XCTAssertEqual(port.measureCalls, 1)

        // 2. Drawing at wider width with .start LTR MUST reuse the natural layout without re-measuring!
        let widerWidth = natural.width + 160
        let startLayout = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: widerWidth,
            align: .start
        )
        XCTAssertEqual(port.measureCalls, 1, "Wider LTR .start draw must reuse .max natural layout")
        XCTAssertEqual(port.drawReuses, 1)
        XCTAssertEqual(startLayout.metrics.width, natural.width)

        // 3. Definite measure at wider width also reuses the natural cache!
        let defReq = TextRequest(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .definite(widerWidth)
        )
        let defMetrics = try port.measure(defReq)
        XCTAssertEqual(defMetrics, natural)
        XCTAssertEqual(port.measureCalls, 1)
        XCTAssertEqual(port.cacheHits, 1)

        // 4. Narrower width MUST miss so text wraps/truncates!
        let narrowWidth = max(1, natural.width / 2)
        let narrowLayout = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: narrowWidth,
            align: .start
        )
        XCTAssertEqual(port.measureCalls, 2, "Narrower width than natural must miss and re-layout")
        XCTAssertLessThanOrEqual(narrowLayout.metrics.width, narrowWidth)

        // 5. Center and End alignment at wider width MUST miss natural .start layout so text aligns properly!
        let centerLayout = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: widerWidth,
            align: .center
        )
        XCTAssertEqual(port.measureCalls, 3, "Centered wider text must not reuse left-aligned natural layout")
        XCTAssertEqual(centerLayout.key.align, .center)

        // Second identical .center draw hits the definite cache.
        _ = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: widerWidth,
            align: .center
        )
        XCTAssertEqual(port.measureCalls, 3)
        XCTAssertEqual(port.drawReuses, 2)

        let endLayout = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: widerWidth,
            align: .end
        )
        XCTAssertEqual(port.measureCalls, 4, "End-aligned wider text must not reuse left-aligned natural layout")
        XCTAssertEqual(endLayout.key.align, .end)

        // 6. RTL layout: exact natural width reuses natural cache, wider width misses for right alignment.
        let rtlNatural = try port.measure(TextRequest(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "ar",
            rtl: true,
            width: .max
        ))
        let callsAfterRtlNatural = port.measureCalls
        _ = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "ar",
            rtl: true,
            widthPx: rtlNatural.width,
            align: .start
        )
        XCTAssertEqual(port.measureCalls, callsAfterRtlNatural, "Exact width RTL draw reuses natural layout")

        _ = port.layoutForDrawing(
            spans: spans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "ar",
            rtl: true,
            widthPx: rtlNatural.width + 120,
            align: .start
        )
        XCTAssertEqual(port.measureCalls, callsAfterRtlNatural + 1, "Wider RTL draw must miss natural layout for right alignment")

        // 7. Auto-RTL Arabic content in LTR container also misses when wider than natural width.
        let arabic = [MetricSpan(text: "مرحبا")]
        let arabicNatural = try port.measure(TextRequest(
            spans: arabic,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        ))
        let callsAfterArabic = port.measureCalls
        _ = port.layoutForDrawing(
            spans: arabic,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: arabicNatural.width + 120,
            align: .start
        )
        XCTAssertEqual(port.measureCalls, callsAfterArabic + 1, "Auto-RTL content in wider box must not reuse natural layout")
    }

    func testTextKit2ConcurrentMeasureDrawAndInvalidationThreadSafety() throws {
        let traits = UITraitCollection(preferredContentSizeCategory: .large)
        let port = TextKit2Port(traitCollection: traits, cacheCapacity: 64)
        port.update(traitCollection: traits, generation: 1)
        port.update(traitCollection: UITraitCollection(preferredContentSizeCategory: .extraLarge), generation: 2)

        let sharedSpans = [
            MetricSpan(text: "Shared "),
            MetricSpan(text: "Label", weight: 700),
        ]
        let style = TextStyle(role: .body)

        // Pre-populate a shared cached layout that multiple threads will draw concurrently.
        let sharedLayout = port.layoutForDrawing(
            spans: sharedSpans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: 300,
            align: .start
        )

        let group = DispatchGroup()
        let errorLock = NSLock()
        var errors: [Error] = []

        for worker in 0..<8 {
            group.enter()
            DispatchQueue.global(qos: .userInitiated).async {
                defer { group.leave() }
                for iter in 0..<25 {
                    do {
                        let gen: Int32 = (iter % 2 == 0) ? 1 : 2
                        let req = TextRequest(
                            spans: [MetricSpan(text: "Item \(worker)-\(iter % 5) café")],
                            style: style,
                            ellipsis: true,
                            maxLines: 2,
                            density: 2.0,
                            fontScale: 1.0,
                            fontRevision: 1,
                            generation: gen,
                            locale: "en-US",
                            rtl: false,
                            width: (iter % 3 == 0) ? .max : .definite(280)
                        )
                        let m = try port.measure(req)
                        if m.width <= 0 || m.height <= 0 {
                            throw TextUnavailableError("Invalid metrics \(m)")
                        }
                        // Exercise concurrent draw on the same shared CachedTextLayout!
                        let colorSpace = CGColorSpaceCreateDeviceRGB()
                        if let ctx = CGContext(
                            data: nil,
                            width: 150,
                            height: 40,
                            bitsPerComponent: 8,
                            bytesPerRow: 0,
                            space: colorSpace,
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
                        ) {
                            let fg: UIColor = (worker % 2 == 0) ? .black : .white
                            sharedLayout.draw(in: ctx, defaultColor: fg, spanColors: [nil, .systemBlue])
                        }
                    } catch {
                        errorLock.lock()
                        errors.append(error)
                        errorLock.unlock()
                    }
                }
            }
        }

        XCTAssertEqual(group.wait(timeout: .now() + 15.0), .success)
        XCTAssertTrue(errors.isEmpty, "Concurrent TextKit2Port operations threw errors: \(errors)")

        // Invalidate generation 1 -> subsequent measure for generation 1 must throw TextUnavailableError.
        port.invalidateGeneration(1)
        let staleReq = TextRequest(
            spans: sharedSpans,
            style: style,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        )
        XCTAssertThrowsError(try port.measure(staleReq)) { err in
            XCTAssertTrue(err is TextUnavailableError)
        }
    }

    func testTextKit2GenerationRetentionBoundedAndNoFallbackOnReorderedOrInvalidated() throws {
        let smallTraits = UITraitCollection(preferredContentSizeCategory: .small)
        let hugeTraits = UITraitCollection(preferredContentSizeCategory: .accessibilityExtraExtraLarge)
        let port = TextKit2Port(traitCollection: smallTraits, cacheCapacity: 128)
        let spans = [MetricSpan(text: "Dynamic Type Generation")]
        let style = TextStyle(role: .body)

        func makeReq(generation: Int32) -> TextRequest {
            TextRequest(
                spans: spans,
                style: style,
                ellipsis: true,
                maxLines: nil,
                density: 2.0,
                fontScale: 1.0,
                fontRevision: 1,
                generation: generation,
                locale: "en-US",
                rtl: false,
                width: .max
            )
        }

        // Register gen 1 (small) then gen 2 (accessibility XXL).
        port.update(traitCollection: smallTraits, generation: 1)
        port.update(traitCollection: hugeTraits, generation: 2)

        // Reordered measurement for gen 1 after gen 2 must use gen 1's small traits, NOT newest huge traits!
        let m2 = try port.measure(makeReq(generation: 2))
        let m1 = try port.measure(makeReq(generation: 1))
        XCTAssertLessThan(m1.height, m2.height, "Older retained generation must use its own traits, not newest")

        // Unregistered future generation must throw, NOT fall back to newest traits.
        XCTAssertThrowsError(try port.measure(makeReq(generation: 99))) { err in
            XCTAssertTrue(err is TextUnavailableError)
        }

        // Invalidating ALL registered generations must still reject measurements (never fall back to newest traits).
        port.invalidateGeneration(1)
        port.invalidateGeneration(2)
        XCTAssertEqual(port.retainedGenerationCount, 0)
        XCTAssertThrowsError(try port.measure(makeReq(generation: 2))) { err in
            XCTAssertTrue(err is TextUnavailableError)
        }

        // Register 70 generations -> retention is bounded to 64 staged environments (oldest 6 evicted).
        for gen in Int32(101)...Int32(170) {
            port.update(traitCollection: smallTraits, generation: gen)
        }
        XCTAssertEqual(port.retainedGenerationCount, TextKit2Port.maxRetainedGenerations)
        XCTAssertEqual(TextKit2Port.maxRetainedGenerations, 64)

        // Oldest 6 (101...106) were evicted and must throw TextUnavailableError without falling back.
        for evicted in Int32(101)...Int32(106) {
            XCTAssertThrowsError(try port.measure(makeReq(generation: evicted))) { err in
                XCTAssertTrue(err is TextUnavailableError)
            }
        }
        // Newest 64 (107...170) remain valid.
        XCTAssertGreaterThan(try port.measure(makeReq(generation: 107)).height, 0)
        XCTAssertGreaterThan(try port.measure(makeReq(generation: 170)).height, 0)
    }

    // MARK: - 5. Distinct Retro button metrics

    func testRetroButtonMetricsAreDistinctAndCompatible() throws {
        let registry = try UIKitPlatformRegistry(
            plugins: [BuiltinsUIKitPlugin(), RetroUIKitPlugin()],
            design: BuiltinsUIKitPlugin.design
        )
        let defaultButton = try XCTUnwrap(registry.binding(for: "@perigee/uikit-button"))
        let retroButton = try XCTUnwrap(registry.binding(for: "@perigee/retro-button"))

        let requiredKeys = ["button.filled", "button.tonal", "button.outlined", "button.plain"]
        for key in requiredKeys {
            let defMetric = try XCTUnwrap(defaultButton.metrics[key], "Missing default metric \(key)")
            let retroMetric = try XCTUnwrap(retroButton.metrics[key], "Missing retro metric \(key)")
            XCTAssertNotEqual(
                retroMetric,
                defMetric,
                "Retro button metric for \(key) must be distinct from default UIKit button metric"
            )
            XCTAssertGreaterThanOrEqual(retroMetric.minHeight, 44, "Retro button \(key) must meet 44pt HIG minimum")
        }

        // Verify registry.resolve accepts switching from default to retro and yields distinct controlMetrics.
        let choices = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
        ]
        let defaultSelected = try registry.select(choices)
        let retroSelected = try registry.resolve(components: choices, design: RetroUIKitPlugin.design)
        XCTAssertNotEqual(
            UIKitPlatformRegistry.controlMetrics(for: retroSelected),
            UIKitPlatformRegistry.controlMetrics(for: defaultSelected)
        )
    }

    // MARK: - 6. Image data URI and sandbox file:// decoding

    @MainActor
    func testImageBindingDecodesDataUriAndSandboxFileUri() throws {
        let onePxPngBase64 =
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
        let onePxPngData = try XCTUnwrap(Data(base64Encoded: onePxPngBase64))
        let dataUri = "data:image/png;base64,\(onePxPngBase64)"

        let fm = FileManager.default
        let tempDir = fm.temporaryDirectory.appendingPathComponent("perigee-uikit-img-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: tempDir, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: tempDir) }
        let fileUrl = tempDir.appendingPathComponent("sample.png")
        try onePxPngData.write(to: fileUrl)

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/image", control: "@perigee/uikit-image"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 200, height: 200))
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil, props: [:], binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 200, height: 200), content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string(dataUri), 2: .choice(0), 4: .string("Inline PNG")],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 120, height: 48), content: nil
                ),
                NodeRecord(
                    id: 3, kind: 2, parent: 1,
                    props: [1: .string(fileUrl.absoluteString), 2: .choice(1)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 60, width: 120, height: 48), content: nil
                ),
                NodeRecord(
                    id: 4, kind: 2, parent: 1,
                    props: [1: .string("https://example.com/blocked.png")],
                    binding: .none,
                    rect: PxRect(left: 0, top: 120, width: 120, height: 48), content: nil
                ),
            ]
        )))

        let decodeSettled = expectation(description: "data and file URIs decode off-thread")
        PerigeeImageSources.decodeQueue.async {
            DispatchQueue.main.async { decodeSettled.fulfill() }
        }
        wait(for: [decodeSettled], timeout: 2.0)

        let dataImageView = try XCTUnwrap(replay.node(2)?.view as? UIImageView)
        let dataImg = try XCTUnwrap(dataImageView.image)
        XCTAssertEqual(Int(dataImg.size.width * dataImg.scale), 1)
        XCTAssertEqual(Int(dataImg.size.height * dataImg.scale), 1)
        XCTAssertEqual(dataImageView.contentMode, .scaleAspectFit)
        XCTAssertEqual(dataImageView.accessibilityLabel, "Inline PNG")

        let fileImageView = try XCTUnwrap(replay.node(3)?.view as? UIImageView)
        let fileImg = try XCTUnwrap(fileImageView.image)
        XCTAssertEqual(Int(fileImg.size.width * fileImg.scale), 1)
        XCTAssertEqual(Int(fileImg.size.height * fileImg.scale), 1)
        XCTAssertEqual(fileImageView.contentMode, .scaleAspectFill)

        let blockedImageView = try XCTUnwrap(replay.node(4)?.view as? UIImageView)
        XCTAssertNil(blockedImageView.image)
    }

    // MARK: - 7. Tonal button contrast on Liquid Glass with custom theme override & Tabs bottom safe area

    @MainActor
    func testTonalButtonWithThemeOverrideUsesReadableForegroundOnLiquidGlass() throws {
        let customAccentFill = UIColor(red: 0x0B / 255.0, green: 0x57 / 255.0, blue: 0xD0 / 255.0, alpha: 1.0)
        let customAccentInk = UIColor.white
        let overrideScopes: [ScopeMap] = [[
            .accent: ColorPair(
                fill: .literal(light: 0xFF0B_57D0, dark: 0xFFA8_C7FA, lightContrast: 0xFF0B_57D0, darkContrast: 0xFFA8_C7FA),
                ink: .literal(light: 0xFFFF_FFFF, dark: 0xFF0F_172A, lightContrast: 0xFFFF_FFFF, darkContrast: 0xFF0F_172A)
            ),
        ]]

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let rootView = UIView(frame: CGRect(x: 0, y: 0, width: 320, height: 200))
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootView)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [SharedPropID.scopes: .scopes(overrideScopes)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 320, height: 200),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Refresh"), 2: .choice(ButtonVariant.tonal.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(ButtonEvents.onPress)),
                    rect: PxRect(left: 16, top: 16, width: 160, height: 88),
                    content: nil
                ),
            ]
        )))

        let button = try XCTUnwrap(replay.node(2)?.view as? PerigeeButtonView)
        if PerigeeGlass.isLiquidGlassAvailable {
            XCTAssertEqual(button.resolvedBackgroundColor, .clear)
            XCTAssertEqual(button.resolvedForegroundColor, customAccentFill)
            XCTAssertNotEqual(button.resolvedForegroundColor, customAccentInk)
        } else {
            XCTAssertEqual(button.resolvedBackgroundColor, customAccentFill)
            XCTAssertEqual(button.resolvedForegroundColor, customAccentInk)
        }
    }

    @MainActor
    func testTabsViewReservesBottomSafeAreaAndLiquidGlassHeight() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/tabs", control: "@perigee/uikit-tabs"),
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let window = UIWindow(frame: CGRect(x: 0, y: 0, width: 390, height: 844))
        let rootVC = UIViewController()
        rootVC.additionalSafeAreaInsets = UIEdgeInsets(top: 0, left: 0, bottom: 34, right: 0)
        window.rootViewController = rootVC
        window.makeKeyAndVisible()
        let replay = try SurfaceReplay(engine: engine, registry: registry, rootView: rootVC.view)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [1: .string("TabA"), 2: .string("TabA|TabB")],
                    binding: Binding(generation: 1, events: eventMask(TabsEvents.onSelect)),
                    rect: PxRect(left: 0, top: 0, width: 780, height: 1688),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 780, height: 1500),
                    content: nil
                ),
            ]
        )))

        window.layoutIfNeeded()
        let tabs = try XCTUnwrap(replay.node(1)?.view as? PerigeeTabsView)
        tabs.layoutIfNeeded()
        let expectedMinHeight = PerigeeTabsView.defaultBarContentHeight + tabs.safeAreaInsets.bottom
        XCTAssertGreaterThanOrEqual(tabs.tabBar.frame.height, expectedMinHeight)
        XCTAssertEqual(tabs.tabBar.frame.maxY, tabs.bounds.height, accuracy: 0.5)
    }

    @MainActor
    func testSegmentedAndProgressControlsRenderAndEmit() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/segmented", control: "@perigee/uikit-segmented"),
            ComponentChoice(name: "@perigee/progress", control: "@perigee/uikit-progress"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 640, height: 400),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Day|Week|Month"), 2: .string("Week"), 4: .string("Range")],
                    binding: Binding(generation: 1, events: eventMask(SegmentedEvents.onChange)),
                    rect: PxRect(left: 20, top: 20, width: 480, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [1: .number(0.65), 2: .choice(ProgressVariant.linear.rawValue), 4: .string("Syncing")],
                    binding: .none,
                    rect: PxRect(left: 20, top: 140, width: 480, height: 24),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 3, parent: 1,
                    props: [2: .choice(ProgressVariant.circular.rawValue)],
                    binding: .none,
                    rect: PxRect(left: 20, top: 200, width: 80, height: 80),
                    content: nil
                ),
            ]
        )))

        let seg = try XCTUnwrap(replay.node(2)?.view as? PerigeeSegmentedView)
        XCTAssertEqual(seg.segmentedControl.numberOfSegments, 3)
        XCTAssertEqual(seg.segmentedControl.selectedSegmentIndex, 1)
        XCTAssertEqual(seg.segmentedControl.accessibilityLabel, "Range")

        // Simulate user selecting segment 2 ("Month").
        seg.segmentedControl.selectedSegmentIndex = 2
        seg.segmentedControl.sendActions(for: .valueChanged)
        let segEvents: [Event] = engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.node == 2, e.event == SegmentedEvents.onChange {
                return e
            }
            return nil
        }
        XCTAssertEqual(segEvents.count, 1)
        XCTAssertEqual(segEvents.first?.payload[1], .string("Month"))
        XCTAssertEqual(segEvents.first?.payload[2], .whole(2))

        let linearProgress = try XCTUnwrap(replay.node(3)?.view as? PerigeeProgressView)
        XCTAssertFalse(linearProgress.linearProgressView.isHidden)
        XCTAssertEqual(linearProgress.linearProgressView.progress, 0.65, accuracy: 0.01)
        XCTAssertEqual(linearProgress.accessibilityLabel, "Syncing")

        let circularProgress = try XCTUnwrap(replay.node(4)?.view as? PerigeeProgressView)
        XCTAssertTrue(circularProgress.linearProgressView.isHidden)
        XCTAssertFalse(circularProgress.activityIndicator.isHidden)
        XCTAssertEqual(circularProgress.accessibilityLabel, "Loading")
    }

    @MainActor
    func testCornerRadiusClampsToHalfShorterSideAndUpdatesOnResize() throws {
        XCTAssertEqual(SharedViewStyle.clampedCornerRadius(999, boundsSize: CGSize(width: 40, height: 40)), 20)
        XCTAssertEqual(SharedViewStyle.clampedCornerRadius(999, boundsSize: CGSize(width: 370, height: 44)), 22)
        XCTAssertEqual(SharedViewStyle.clampedCornerRadius(12, boundsSize: CGSize(width: 200, height: 80)), 12)
        XCTAssertEqual(SharedViewStyle.clampedCornerRadius(-5, boundsSize: CGSize(width: 100, height: 40)), 0)
        XCTAssertEqual(SharedViewStyle.clampedCornerRadius(Double.nan, boundsSize: CGSize(width: 100, height: 40)), 0)

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        // Pill view: 370x44pt (740x88px at 2x) with radius = 999 -> must clamp to 22pt.
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [SharedPropID.radius: .number(999)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 740, height: 88),
                    content: nil
                ),
            ]
        )))

        let pillView = try XCTUnwrap(replay.node(1)?.view)
        XCTAssertEqual(pillView.layer.cornerRadius, 22, accuracy: 0.01)
        XCTAssertTrue(pillView.clipsToBounds)

        // Resize to 370x60pt (740x120px at 2x) -> clamped radius updates to 30pt.
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [
                .place(id: 1, rect: PxRect(left: 0, top: 0, width: 740, height: 120), content: nil, measureRev: nil),
            ]
        )))

        XCTAssertEqual(pillView.layer.cornerRadius, 30, accuracy: 0.01)
    }

    @MainActor
    func testExpressiveLoadingToolbarSplitButtonAndFabRenderAndEmit() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/loading-indicator", control: "@perigee/uikit-loading-indicator"),
            ComponentChoice(name: "@perigee/floating-toolbar", control: "@perigee/uikit-floating-toolbar"),
            ComponentChoice(name: "@perigee/split-button", control: "@perigee/uikit-split-button"),
            ComponentChoice(name: "@perigee/fab", control: "@perigee/uikit-fab"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [:], binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 780, height: 1200),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .bool(true), 3: .string("Fetching schedule")],
                    binding: .none,
                    rect: PxRect(left: 20, top: 20, width: 96, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [2: .bool(true)],
                    binding: .none,
                    rect: PxRect(left: 20, top: 140, width: 400, height: 128),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 4, parent: 1,
                    props: [1: .string("Export"), 2: .choice(SplitButtonVariant.tonal.rawValue), 3: .bool(false)],
                    binding: Binding(generation: 1, events: eventMask(SplitButtonEvents.onPress, SplitButtonEvents.onToggle)),
                    rect: PxRect(left: 20, top: 300, width: 300, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 5, parent: 1,
                    props: [1: .string("Compose"), 2: .string("edit"), 3: .choice(FabSize.medium.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(FabEvents.onPress)),
                    rect: PxRect(left: 20, top: 420, width: 260, height: 112),
                    content: nil
                ),
            ]
        )))

        let loading = try XCTUnwrap(replay.node(2)?.view as? PerigeeLoadingIndicatorView)
        XCTAssertEqual(loading.accessibilityLabel, "Fetching schedule")

        let toolbar = try XCTUnwrap(replay.node(3)?.view as? PerigeeFloatingToolbarView)
        XCTAssertNotNil(toolbar.contentContainer)

        let split = try XCTUnwrap(replay.node(4)?.view as? PerigeeSplitButtonView)
        XCTAssertEqual(split.leadingButton.title(for: .normal), "Export")
        split.leadingButton.sendActions(for: .touchUpInside)
        split.trailingButton.sendActions(for: .touchUpInside)
        let splitPresses: [Event] = engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.node == 4, e.event == SplitButtonEvents.onPress { return e }
            return nil
        }
        let splitToggles: [Event] = engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.node == 4, e.event == SplitButtonEvents.onToggle { return e }
            return nil
        }
        XCTAssertEqual(splitPresses.count, 1)
        XCTAssertEqual(splitToggles.count, 1)
        XCTAssertEqual(splitToggles.first?.payload[1], .bool(true))

        let fab = try XCTUnwrap(replay.node(5)?.view as? PerigeeFabView)
        XCTAssertEqual(fab.accessibilityLabel, "Compose")
        fab.sendActions(for: .touchUpInside)
        let fabPresses: [Event] = engine.sent.compactMap { msg in
            if case let .event(e) = msg, e.node == 5, e.event == FabEvents.onPress { return e }
            return nil
        }
        XCTAssertEqual(fabPresses.count, 1)
    }

    @MainActor
    func testIconIconButtonCheckboxRadioChipAndOrganicShapeRenderAndEmit() throws {
        XCTAssertNotNil(PerigeeIcons.sfSymbolName(for: "graduation-cap", filled: true))
        XCTAssertNotNil(PerigeeIcons.sfSymbolName(for: "calendar-days", filled: false))
        XCTAssertNotNil(SharedViewStyle.organicShapePath(for: .cookie9, in: CGRect(x: 0, y: 0, width: 64, height: 64)))

        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/icon", control: "@perigee/uikit-icon"),
            ComponentChoice(name: "@perigee/icon-button", control: "@perigee/uikit-icon-button"),
            ComponentChoice(name: "@perigee/checkbox", control: "@perigee/uikit-checkbox"),
            ComponentChoice(name: "@perigee/radio", control: "@perigee/uikit-radio"),
            ComponentChoice(name: "@perigee/chip", control: "@perigee/uikit-chip"),
        ]
        let engine = FakeEngine(components: components)
        let textPort = TextKit2Port()
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [SharedPropID.shape: .choice(ShapeKind.cookie9.rawValue)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 640, height: 640),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("home"), 4: .bool(true), 5: .string("Home")],
                    binding: .none,
                    rect: PxRect(left: 16, top: 16, width: 48, height: 48),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [1: .string("bell"), 2: .choice(IconButtonVariant.tonal.rawValue), 5: .string("Alerts")],
                    binding: Binding(generation: 1, events: eventMask(IconButtonEvents.onPress)),
                    rect: PxRect(left: 80, top: 16, width: 96, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 4, parent: 1,
                    props: [1: .choice(CheckboxChecked.off.rawValue), 3: .string("Agree")],
                    binding: Binding(generation: 1, events: eventMask(CheckboxEvents.onChange)),
                    rect: PxRect(left: 16, top: 140, width: 96, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 5, parent: 1,
                    props: [1: .bool(false), 3: .string("Option A")],
                    binding: Binding(generation: 1, events: eventMask(RadioEvents.onSelect)),
                    rect: PxRect(left: 120, top: 140, width: 96, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 6, kind: 6, parent: 1,
                    props: [1: .string("Filter"), 2: .choice(ChipVariant.filter.rawValue), 3: .bool(true), 5: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(ChipEvents.onPress, ChipEvents.onDismiss)),
                    rect: PxRect(left: 16, top: 260, width: 220, height: 80),
                    content: nil
                ),
            ]
        )))

        let rootView = try XCTUnwrap(replay.node(1)?.view)
        XCTAssertTrue(rootView.layer.mask is CAShapeLayer)

        let iconBtn = try XCTUnwrap(replay.node(3)?.view as? PerigeeIconButtonView)
        iconBtn.sendActions(for: .touchUpInside)
        let checkbox = try XCTUnwrap(replay.node(4)?.view as? PerigeeCheckboxView)
        checkbox.sendActions(for: .touchUpInside)
        let radio = try XCTUnwrap(replay.node(5)?.view as? PerigeeRadioView)
        radio.sendActions(for: .touchUpInside)
        let chip = try XCTUnwrap(replay.node(6)?.view as? PerigeeChipView)
        chip.mainButton.sendActions(for: .touchUpInside)
        chip.dismissButton.sendActions(for: .touchUpInside)

        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 3, e.event == IconButtonEvents.onPress { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 4, e.event == CheckboxEvents.onChange { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 5, e.event == RadioEvents.onSelect { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 6, e.event == ChipEvents.onPress { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 6, e.event == ChipEvents.onDismiss { return true }; return false }.count, 1)
    }

    @MainActor
    func testDialogSnackbarSearchBarMenuPickerAndNavRailRenderAndEmit() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        XCTAssertEqual(registry.controls.count, 46)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/dialog", control: "@perigee/uikit-dialog"),
            ComponentChoice(name: "@perigee/snackbar", control: "@perigee/uikit-snackbar"),
            ComponentChoice(name: "@perigee/search-bar", control: "@perigee/uikit-search-bar"),
            ComponentChoice(name: "@perigee/menu", control: "@perigee/uikit-menu"),
            ComponentChoice(name: "@perigee/picker", control: "@perigee/uikit-picker"),
            ComponentChoice(name: "@perigee/nav-rail", control: "@perigee/uikit-nav-rail"),
        ]
        let engine = FakeEngine(components: components)
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: TextKit2Port()
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(id: 1, kind: 1, parent: nil, props: [:], binding: .none, rect: PxRect(left: 0, top: 0, width: 800, height: 1200), content: nil),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .bool(true), 2: .string("Confirm"), 3: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(DialogEvents.onDismiss)),
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1200),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [1: .bool(true), 2: .string("Saved"), 3: .string("Undo"), 4: .whole(0)],
                    binding: Binding(generation: 1, events: eventMask(SnackbarEvents.onAction)),
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1200),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 4, parent: 1,
                    props: [1: .string(""), 2: .string("Search courses")],
                    binding: Binding(generation: 1, events: eventMask(SearchBarEvents.onEdit, SearchBarEvents.onSubmit)),
                    rect: PxRect(left: 16, top: 16, width: 400, height: 112),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 5, parent: 1,
                    props: [1: .bool(true), 2: .string("Edit|Delete"), 3: .string("sparkles|x"), 4: .string("Edit")],
                    binding: Binding(generation: 1, events: eventMask(MenuEvents.onSelect, MenuEvents.onDismiss)),
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1200),
                    content: nil
                ),
                NodeRecord(
                    id: 6, kind: 6, parent: 1,
                    props: [1: .choice(PickerMode.date.rawValue), 2: .string("2026-12-20"), 6: .string("Exam Date")],
                    binding: Binding(generation: 1, events: eventMask(PickerEvents.onChange)),
                    rect: PxRect(left: 16, top: 160, width: 360, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 7, kind: 7, parent: 1,
                    props: [1: .string("Home"), 2: .string("Home|Schedule"), 3: .string("home|calendar"), 4: .string("|3"), 5: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(NavRailEvents.onSelect)),
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1200),
                    content: nil
                ),
            ]
        )))

        let dialog = try XCTUnwrap(replay.node(2)?.view as? PerigeeDialogView)
        dialog.scrimButton.sendActions(for: .touchUpInside)

        let snackbar = try XCTUnwrap(replay.node(3)?.view as? PerigeeSnackbarView)
        snackbar.actionButton.sendActions(for: .touchUpInside)

        let search = try XCTUnwrap(replay.node(4)?.view as? PerigeeSearchBarView)
        search.searchBar(search.searchBar, textDidChange: "CS101")
        search.searchBar.text = "CS101"
        search.searchBarSearchButtonClicked(search.searchBar)

        let menu = try XCTUnwrap(replay.node(5)?.view as? PerigeeMenuView)
        XCTAssertEqual(menu.rowButtons.count, 2)
        menu.rowButtons[1].sendActions(for: .touchUpInside)

        let picker = try XCTUnwrap(replay.node(6)?.view as? PerigeePickerView)
        picker.datePicker.sendActions(for: .valueChanged)

        let rail = try XCTUnwrap(replay.node(7)?.view as? PerigeeNavRailView)
        XCTAssertEqual(rail.itemButtons.count, 2)
        rail.itemButtons[1].sendActions(for: .touchUpInside)

        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 2, e.event == DialogEvents.onDismiss { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 3, e.event == SnackbarEvents.onAction { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 4, e.event == SearchBarEvents.onEdit { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 4, e.event == SearchBarEvents.onSubmit { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 5, e.event == MenuEvents.onSelect { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 6, e.event == PickerEvents.onChange { return true }; return false }.count, 1)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 7, e.event == NavRailEvents.onSelect { return true }; return false }.count, 1)
    }

    @MainActor
    func testPullToRefreshScreenSubtitleButtonExpressivePropsAndFiveTextRoles() throws {
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/screen", control: "@perigee/uikit-screen"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
            ComponentChoice(name: "@perigee/button", control: "@perigee/uikit-button"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
            ComponentChoice(name: "@perigee/text-input", control: "@perigee/uikit-text-input"),
        ]
        let engine = FakeEngine(components: components)
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: TextKit2Port()
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [1: .string("Courses"), 5: .string("Fall 2026")],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 800, height: 1400),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .choice(ScrollAxis.vertical.rawValue), 2: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(ScrollEvents.onRefresh)),
                    rect: PxRect(left: 0, top: 100, width: 800, height: 1200),
                    content: PxSize(width: 800, height: 2400)
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 2,
                    props: [
                        1: .string("Starred"),
                        2: .choice(ButtonVariant.tonal.rawValue),
                        5: .choice(ButtonSize.medium.rawValue),
                        6: .choice(ButtonShape.square.rawValue),
                        7: .string("star"),
                        8: .bool(true),
                    ],
                    binding: Binding(generation: 1, events: eventMask(ButtonEvents.onPress)),
                    rect: PxRect(left: 16, top: 16, width: 220, height: 112),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 4, parent: 2,
                    props: [
                        1: .string("92.5%"),
                        2: .choice(TextRole.display.rawValue),
                        12: .bool(true),
                        13: .bool(true),
                    ],
                    binding: .none,
                    rect: PxRect(left: 16, top: 140, width: 320, height: 96),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 5, parent: 2,
                    props: [
                        1: .string(""),
                        7: .string("Email"),
                        8: .string("Invalid address"),
                        9: .string("mail"),
                    ],
                    binding: .none,
                    rect: PxRect(left: 16, top: 260, width: 400, height: 96),
                    content: nil
                ),
            ]
        )))

        let screen = try XCTUnwrap(replay.node(1)?.view as? PerigeeScreenView)
        XCTAssertNotNil(screen.navigationBar.topItem?.titleView)

        let scroll = try XCTUnwrap(replay.node(2)?.view as? PerigeeScrollView)
        let rc = try XCTUnwrap(scroll.refreshControl)
        rc.sendActions(for: .valueChanged)
        XCTAssertEqual(engine.sent.filter { if case let .event(e) = $0, e.node == 2, e.event == ScrollEvents.onRefresh { return true }; return false }.count, 1)

        let input = try XCTUnwrap(replay.node(5)?.view as? PerigeeTextInputView)
        XCTAssertNotNil(input.leftView)
        XCTAssertGreaterThan(input.layer.borderWidth, 0)
        XCTAssertEqual(input.accessibilityHint, "Invalid address")
    }

    @MainActor
    func testIOSParityUpgradesTabularNumsOrganicBordersProgressThresholdSegmentedIconsFabAndBadges() throws {
        // 1. TextKit2Port caches tabularNums independently and applies monospaced digit font descriptor.
        let textPort = TextKit2Port()
        let baseLayout = textPort.layoutForDrawing(
            spans: [MetricSpan(text: "12:34:56")],
            style: TextStyle(role: .display),
            ellipsis: true,
            maxLines: 1,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: 400,
            align: .start,
            tabularNums: false
        )
        let tnumLayout = textPort.layoutForDrawing(
            spans: [MetricSpan(text: "12:34:56")],
            style: TextStyle(role: .display),
            ellipsis: true,
            maxLines: 1,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: 400,
            align: .start,
            tabularNums: true
        )
        XCTAssertNotEqual(baseLayout.key, tnumLayout.key)
        XCTAssertNotNil(tnumLayout.baseFont.fontDescriptor.object(forKey: .featureSettings))

        // 2. Render organic bordered shape, elevated card, segmented w/ icons, progress w/ threshold & showStop=false,
        //    FAB w/ calendar-days + secondary variant, NavRail w/ badge UILabels, and TextInput error clear.
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let components = [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/segmented", control: "@perigee/uikit-segmented"),
            ComponentChoice(name: "@perigee/progress", control: "@perigee/uikit-progress"),
            ComponentChoice(name: "@perigee/fab", control: "@perigee/uikit-fab"),
            ComponentChoice(name: "@perigee/nav-rail", control: "@perigee/uikit-nav-rail"),
            ComponentChoice(name: "@perigee/text-input", control: "@perigee/uikit-text-input"),
        ]
        let engine = FakeEngine(components: components)
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(
            environment: makeEnvironment(density: 2.0, themeRevision: 1),
            palette: .defaultLight,
            textPort: textPort
        )
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)

        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        SharedPropID.shape: .choice(ShapeKind.cookie7.rawValue),
                        SharedPropID.borderWidth: .number(2.0),
                        SharedPropID.borderColor: .color(.role(.accent, .fill)),
                    ],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 640, height: 1000),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("Day|Week"), 2: .string("Day"), 5: .string("sun|calendar-days")],
                    binding: Binding(generation: 1, events: eventMask(SegmentedEvents.onChange)),
                    rect: PxRect(left: 16, top: 16, width: 400, height: 88),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [1: .number(0.6), 2: .choice(ProgressVariant.linear.rawValue), 6: .bool(false), 7: .number(0.75)],
                    binding: .none,
                    rect: PxRect(left: 16, top: 120, width: 400, height: 24),
                    content: nil
                ),
                NodeRecord(
                    id: 4, kind: 4, parent: 1,
                    props: [1: .string("calendar-days"), 2: .string("Add"), 3: .choice(FabSize.medium.rawValue), 4: .choice(FabVariant.secondary.rawValue)],
                    binding: Binding(generation: 1, events: eventMask(FabEvents.onPress)),
                    rect: PxRect(left: 16, top: 160, width: 200, height: 112),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 5, parent: 1,
                    props: [1: .string("Home"), 2: .string("Home|Alerts"), 3: .string("home|bell"), 4: .string("|5"), 5: .bool(true)],
                    binding: Binding(generation: 1, events: eventMask(NavRailEvents.onSelect)),
                    rect: PxRect(left: 0, top: 300, width: 640, height: 400),
                    content: nil
                ),
                NodeRecord(
                    id: 6, kind: 6, parent: 1,
                    props: [1: .string("ok"), 8: .string("Bad")],
                    binding: .none,
                    rect: PxRect(left: 16, top: 720, width: 400, height: 88),
                    content: nil
                ),
            ]
        )))

        let rootView = try XCTUnwrap(replay.node(1)?.view)
        XCTAssertNotNil(rootView.layer.sublayers?.first(where: { $0.name == "perigee.organic.border" }))

        let seg = try XCTUnwrap(replay.node(2)?.view as? PerigeeSegmentedView)
        XCTAssertNotNil(seg.segmentedControl.imageForSegment(at: 0))
        XCTAssertNotNil(seg.segmentedControl.imageForSegment(at: 1))

        let progress = try XCTUnwrap(replay.node(3)?.view as? PerigeeProgressView)
        progress.layoutIfNeeded()
        XCTAssertTrue(progress.stopDotLayer.isHidden)
        XCTAssertFalse(progress.thresholdLayer.isHidden)

        let fab = try XCTUnwrap(replay.node(4)?.view as? PerigeeFabView)
        XCTAssertNotNil(fab.image(for: .normal))

        let rail = try XCTUnwrap(replay.node(5)?.view as? PerigeeNavRailView)
        XCTAssertEqual(rail.badgeLabels.count, 1)
        XCTAssertEqual(rail.badgeLabels[0].text, "5")

        // Clearing TextInput error removes border and accessibilityHint.
        let input = try XCTUnwrap(replay.node(6)?.view as? PerigeeTextInputView)
        XCTAssertGreaterThan(input.layer.borderWidth, 0)
        replay.deliver(.batch(Batch(
            target: target,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.set(id: 6, props: [8: .string("")])]
        )))
        XCTAssertEqual(input.layer.borderWidth, 0)
        XCTAssertNil(input.accessibilityHint)

        // New Lucide-style standard icons map to valid SF Symbols in both outlined and filled variants.
        for name in [
            "columns-3", "undo-2", "calendar-clock", "calendar-off", "chart-column", "files",
            "list-todo", "party-popper", "pen-line", "flag", "triangle-alert", "cloud-off",
            "ellipsis", "sun-medium",
        ] {
            XCTAssertNotNil(PerigeeIcons.sfSymbolName(for: name, filled: false), "missing outline SF Symbol for \(name)")
            XCTAssertNotNil(PerigeeIcons.sfSymbolName(for: name, filled: true), "missing filled SF Symbol for \(name)")
            XCTAssertNotNil(PerigeeIcons.uiImage(named: name, filled: false), "failed UIImage for \(name)")
            XCTAssertNotNil(PerigeeIcons.uiImage(named: name, filled: true), "failed filled UIImage for \(name)")
        }

        // Custom app SVG path icon registration renders a non-nil template UIImage.
        PerigeeIcons.registerSvgPath(name: "brand-diamond", pathData: "M12 2 L22 12 L12 22 L2 12 Z")
        defer { PerigeeIcons.unregisterSvgPath(name: "brand-diamond") }
        let customImg = PerigeeIcons.uiImage(named: "brand-diamond", filled: false, pointSize: 24)
        XCTAssertNotNil(customImg)
        XCTAssertEqual(customImg?.renderingMode, .alwaysTemplate)

        // Scroll content_inset = "safe_area" enables UIKit safe-area content inset adjustment.
        let scrollEngine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
        ])
        let scrollReplay = try SurfaceReplay(engine: scrollEngine, registry: registry)
        scrollReplay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)
        scrollReplay.deliver(.snapshot(Snapshot(
            target: Target(surface: 1, mountGeneration: 1, attachment: 1),
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [3: .choice(ScrollContentInset.safeArea.rawValue)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
            ]
        )))
        let safeScroll = try XCTUnwrap(scrollReplay.node(1)?.view as? PerigeeScrollView)
        XCTAssertEqual(safeScroll.contentInsetAdjustmentBehavior, .always)

        // Batch 2 UIKit integration: per-corner radius, dashed border, Progress track_color &
        // stroke_width, a11y role tab/tablist, Scroll on_scroll + sticky_indices, and Pager.
        let batch2Engine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/progress", control: "@perigee/uikit-progress"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
            ComponentChoice(name: "@perigee/pager", control: "@perigee/uikit-pager"),
        ])
        let batch2Replay = try SurfaceReplay(engine: batch2Engine, registry: registry)
        batch2Replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)
        let b2Target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        batch2Replay.deliver(.snapshot(Snapshot(
            target: b2Target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        SharedPropID.radiusTopStart: .number(22),
                        SharedPropID.radiusTopEnd: .number(22),
                        SharedPropID.radiusBottomStart: .number(6),
                        SharedPropID.radiusBottomEnd: .number(6),
                        SharedPropID.borderWidth: .number(2),
                        SharedPropID.borderStyle: .choice(BorderStyle.dashed.rawValue),
                        SharedPropID.borderDash: .number(6),
                        SharedPropID.borderGap: .number(3),
                        SharedPropID.role: .choice(RoleOverride.tab.rawValue),
                    ],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [
                        1: .number(0.5),
                        2: .choice(ProgressVariant.circular.rawValue),
                        8: .color(.literal(light: 0xFFE0E0E0, dark: 0xFF333333, lightContrast: 0xFFE0E0E0, darkContrast: 0xFF333333)),
                        9: .number(3.5),
                    ],
                    binding: .none,
                    rect: PxRect(left: 16, top: 16, width: 80, height: 80),
                    content: nil
                ),
                NodeRecord(
                    id: 3, kind: 3, parent: 1,
                    props: [4: .string("0")],
                    binding: Binding(generation: 1, events: eventMask(ScrollEvents.onScroll)),
                    rect: PxRect(left: 0, top: 100, width: 400, height: 300),
                    content: PxSize(width: 400, height: 1200)
                ),
                NodeRecord(
                    id: 4, kind: 1, parent: 3,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 40, width: 400, height: 60),
                    content: nil
                ),
                NodeRecord(
                    id: 5, kind: 4, parent: 1,
                    props: [1: .whole(1), 3: .number(12)],
                    binding: Binding(generation: 1, events: eventMask(PagerEvents.onPage)),
                    rect: PxRect(left: 0, top: 420, width: 400, height: 200),
                    content: nil
                ),
                NodeRecord(
                    id: 6, kind: 1, parent: 5,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 200),
                    content: nil
                ),
                NodeRecord(
                    id: 7, kind: 1, parent: 5,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 400, top: 0, width: 400, height: 200),
                    content: nil
                ),
            ]
        )))

        let cardView = try XCTUnwrap(batch2Replay.node(1)?.view)
        XCTAssertTrue(cardView.accessibilityTraits.contains(.button))
        XCTAssertNotNil(cardView.layer.sublayers?.first(where: { $0.name == "perigee.organic.border" }))

        let scroll = try XCTUnwrap(batch2Replay.node(3)?.view as? PerigeeScrollView)
        let stickyHeader = try XCTUnwrap(batch2Replay.node(4)?.view)
        scroll.layoutIfNeeded()
        scroll.contentOffset = CGPoint(x: 0, y: 120)
        scroll.scrollViewDidScroll(scroll)
        XCTAssertEqual(stickyHeader.transform.ty, 100, accuracy: 0.5)
        XCTAssertTrue(batch2Engine.sent.contains {
            if case let .event(e) = $0 { return e.node == 3 && e.event == ScrollEvents.onScroll }
            return false
        })

        let pager = try XCTUnwrap(batch2Replay.node(5)?.view as? PerigeePagerView)
        pager.layoutIfNeeded()
        let page1 = try XCTUnwrap(batch2Replay.node(7)?.view)
        XCTAssertEqual(page1.frame.minX, 212, accuracy: 0.5)

        // TextStyle.tabularNums is respected during TextKit2Port.measure and reused on draw.
        let tnumPort = TextKit2Port()
        tnumPort.update(traitCollection: UITraitCollection(preferredContentSizeCategory: .large), generation: 1)
        let tnumStyle = TextStyle(role: .body, size: 14, tabularNums: true)
        let tnumSpans = [MetricSpan(text: "34/39")]
        let tnumMetrics = try tnumPort.measure(TextRequest(
            spans: tnumSpans,
            style: tnumStyle,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        ))
        let measuresBeforeDraw = tnumPort.measureCalls
        _ = tnumPort.layoutForDrawing(
            spans: tnumSpans,
            style: tnumStyle,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: tnumMetrics.width,
            align: .start,
            generation: 1
        )
        XCTAssertEqual(tnumPort.measureCalls, measuresBeforeDraw, "tabularNums draw must reuse measured TextKit2 layout")

        // TextStyle.emphasized is carried through measurement and reused at draw time with identical weight.
        let emphStyle = TextStyle(role: .body, size: 16, emphasized: true)
        let emphSpans = [MetricSpan(text: "Emphasized Heading")]
        let emphMetrics = try tnumPort.measure(TextRequest(
            spans: emphSpans,
            style: emphStyle,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        ))
        let plainEmphMetrics = try tnumPort.measure(TextRequest(
            spans: emphSpans,
            style: TextStyle(role: .body, size: 16, emphasized: false),
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            generation: 1,
            locale: "en-US",
            rtl: false,
            width: .max
        ))
        XCTAssertGreaterThanOrEqual(emphMetrics.width, plainEmphMetrics.width)
        let emphBeforeDraw = tnumPort.measureCalls
        _ = tnumPort.layoutForDrawing(
            spans: emphSpans,
            style: emphStyle,
            ellipsis: true,
            maxLines: nil,
            density: 2.0,
            fontScale: 1.0,
            fontRevision: 1,
            locale: "en-US",
            rtl: false,
            widthPx: emphMetrics.width,
            align: .start,
            generation: 1
        )
        XCTAssertEqual(tnumPort.measureCalls, emphBeforeDraw, "emphasized draw must reuse measured TextKit2 layout")

        // Reactive Tabs.bar_visible hides UITabBar (visual, hit-testing, a11y) while keeping content mounted & scroll offset unchanged.
        let tabsEngine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/tabs", control: "@perigee/uikit-tabs"),
            ComponentChoice(name: "@perigee/scroll", control: "@perigee/uikit-scroll"),
        ])
        let tabsReplay = try SurfaceReplay(engine: tabsEngine, registry: registry)
        tabsReplay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)
        let tabsTarget = Target(surface: 1, mountGeneration: 1, attachment: 1)
        tabsReplay.deliver(.snapshot(Snapshot(
            target: tabsTarget,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [1: .string("A"), 2: .string("A|B")],
                    binding: Binding(generation: 1, events: eventMask(TabsEvents.onSelect)),
                    rect: PxRect(left: 0, top: 0, width: 400, height: 800),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [:],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 400, height: 676),
                    content: PxSize(width: 400, height: 4000)
                ),
            ]
        )))
        let tabsView = try XCTUnwrap(tabsReplay.node(1)?.view as? PerigeeTabsView)
        let scrollChild = try XCTUnwrap(tabsReplay.node(2)?.view as? PerigeeScrollView)
        tabsView.layoutIfNeeded()
        scrollChild.contentOffset = CGPoint(x: 0, y: 250)
        XCTAssertFalse(tabsView.tabBar.isHidden)
        XCTAssertTrue(tabsView.tabBar.isUserInteractionEnabled)
        XCTAssertFalse(tabsView.tabBar.accessibilityElementsHidden)
        XCTAssertGreaterThan(tabsView.tabBar.frame.height, 0)

        // Hide bar via reactive prop 5 (bar_visible = false).
        tabsReplay.deliver(.batch(Batch(
            target: tabsTarget,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.set(id: 1, props: [5: .bool(false)])]
        )))
        tabsView.layoutIfNeeded()
        XCTAssertTrue(tabsView.tabBar.isHidden)
        XCTAssertFalse(tabsView.tabBar.isUserInteractionEnabled)
        XCTAssertTrue(tabsView.tabBar.accessibilityElementsHidden)
        XCTAssertEqual(tabsView.tabBar.frame.height, 0, accuracy: 0.1)
        XCTAssertTrue(tabsView.activeChildView === scrollChild)
        XCTAssertEqual(scrollChild.contentOffset.y, 250, accuracy: 0.5)

        // Restore bar (bar_visible = true).
        tabsReplay.deliver(.batch(Batch(
            target: tabsTarget,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [.set(id: 1, props: [5: .bool(true)])]
        )))
        tabsView.layoutIfNeeded()
        XCTAssertFalse(tabsView.tabBar.isHidden)
        XCTAssertTrue(tabsView.tabBar.isUserInteractionEnabled)
        XCTAssertFalse(tabsView.tabBar.accessibilityElementsHidden)
        XCTAssertGreaterThan(tabsView.tabBar.frame.height, 0)
        XCTAssertEqual(scrollChild.contentOffset.y, 250, accuracy: 0.5)

        // PerigeeDocumentPicker MIME -> UTType mapping.
        let xlsxMime = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        let mapped = PerigeeDocumentPicker.contentTypes(for: [xlsxMime, "text/csv"])
        XCTAssertEqual(mapped.count, 2)
        XCTAssertEqual(mapped[0].preferredMIMEType, xlsxMime)
        let fallback = PerigeeDocumentPicker.contentTypes(for: [])
        XCTAssertEqual(fallback.count, 1)

        // Reactive display_scale (0xA002) at the surface root on iOS UIKit:
        // At screenScale = 3.0 and display_scale = 1.1:
        // - View(width=100) laid out by Rust at 330px renders at 110.0pt (330 / 3.0).
        // - Text(size=16) with OS fontScale=1.25 measures & draws at 16 * 1.1 * 1.25 = 22.0pt with zero re-measure.
        // - Decoration radius=10 scales to 11.0pt.
        let dsEngine = FakeEngine(components: [
            ComponentChoice(name: "@perigee/view", control: "@perigee/uikit-view"),
            ComponentChoice(name: "@perigee/text", control: "@perigee/uikit-text"),
        ])
        let dsPort = TextKit2Port()
        let dsWindow = UIWindow(frame: CGRect(x: 0, y: 0, width: 360, height: 800))
        let dsReplay = try SurfaceReplay(engine: dsEngine, registry: registry, rootView: dsWindow)
        let dsEnv = Environment(
            width: 1080,
            height: 2400,
            insets: Edges(start: 0, top: 0, end: 0, bottom: 0),
            density: 3.0,
            fontScale: 1.25,
            locale: "en",
            rtl: false,
            contrast: .standard,
            reducedMotion: false,
            reducedTransparency: false,
            differentiateWithoutColor: false,
            fontRevision: 0,
            themeRevision: 1,
            metrics: Metrics(generation: 0, controls: ButtonUIKitBinding.defaultMetrics)
        )
        dsReplay.attach(environment: dsEnv, palette: .defaultLight, textPort: dsPort)
        let dsTarget = Target(surface: 1, mountGeneration: 1, attachment: 1)

        // Pre-measure Text("ABC", size=16) at effective density Float(3.0) * Float(1.1) (matching Rust f32) and OS fontScale 1.25.
        let req = TextRequest(
            spans: [MetricSpan(text: "ABC")],
            style: TextStyle(role: .body, size: 16.0),
            ellipsis: true,
            maxLines: nil,
            density: Double(Float(3.0) * Float(1.1)),
            fontScale: 1.25,
            fontRevision: 0,
            generation: 0,
            locale: "en",
            rtl: false,
            width: .definite(330)
        )
        let measured = try dsPort.measure(req)
        let measureCountAfterEngine = dsPort.measureCalls

        dsReplay.deliver(.snapshot(Snapshot(
            target: dsTarget,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [
                        SharedPropID.displayScale: .number(1.1),
                        SharedPropID.radius: .number(10.0),
                    ],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 330, height: 150),
                    content: nil
                ),
                NodeRecord(
                    id: 2, kind: 2, parent: 1,
                    props: [1: .string("ABC"), 3: .number(16.0)],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 330, height: measured.height),
                    content: nil
                ),
            ]
        )))

        let rootBox = try XCTUnwrap(dsReplay.node(1)?.view)
        let textView = try XCTUnwrap(dsReplay.node(2)?.view as? PerigeeTextView)
        XCTAssertEqual(rootBox.frame.width, 110.0, accuracy: 0.2)
        XCTAssertEqual(rootBox.layer.cornerRadius, 11.0, accuracy: 0.2)
        XCTAssertEqual(dsPort.measureCalls, measureCountAfterEngine, "draw must reuse cached 110% layout")
        let drawnFont = try XCTUnwrap(textView.cachedLayout?.baseFont)
        XCTAssertEqual(drawnFont.pointSize, 22.0, accuracy: 0.1, "16 * 1.1 * 1.25 OS fontScale = 22.0pt")

        // Incremental Op.place and Op.shiftChildren must preserve displayScale = 1.1 on node.surroundings.
        dsReplay.deliver(.batch(Batch(
            target: dsTarget,
            base: 1,
            revision: 2,
            environment: 1,
            ops: [.place(id: 2, rect: PxRect(left: 0, top: 12, width: 330, height: measured.height), content: nil, measureRev: nil)]
        )))
        XCTAssertEqual(try XCTUnwrap(dsReplay.renderer.store.roots.first?.children.first?.surroundings?.displayScale), 1.1, accuracy: 0.001)

        dsReplay.deliver(.batch(Batch(
            target: dsTarget,
            base: 2,
            revision: 3,
            environment: 1,
            ops: [.shiftChildren(parent: 1, start: 0, count: 1, dx: 0, dy: 9)]
        )))
        XCTAssertEqual(try XCTUnwrap(dsReplay.renderer.store.roots.first?.children.first?.surroundings?.displayScale), 1.1, accuracy: 0.001)

        // Elevated .pill and per-corner views preserve drop shadows; cleared a11y props reset cleanly;
        // applyAppearanceOnly re-tints default borders and shadowOpacity.
        let lightTheme = UIKitTheme(palette: .from(traitCollection: UITraitCollection(userInterfaceStyle: .light)))
        let darkTheme = UIKitTheme(palette: .from(traitCollection: UITraitCollection(userInterfaceStyle: .dark)))
        let elevatedPill = PerigeeContainerView(frame: CGRect(x: 0, y: 0, width: 120, height: 40))
        let pillShared = SharedProps(
            background: .role(.surface, .fill),
            borderWidth: 1,
            elevation: 6,
            shape: .pill
        )
        SharedViewStyle.applyDecoration(to: elevatedPill, shared: pillShared, theme: lightTheme, scale: 2.0)
        XCTAssertFalse(elevatedPill.clipsToBounds, "elevated .pill must not clip its drop shadow")
        XCTAssertNotNil(elevatedPill.layer.shadowPath)
        XCTAssertEqual(elevatedPill.layer.shadowOpacity, 0.14, accuracy: 0.01)
        SharedViewStyle.applyAppearanceOnly(to: elevatedPill, shared: pillShared, theme: darkTheme)
        XCTAssertEqual(elevatedPill.layer.shadowOpacity, 0.36, accuracy: 0.01)

        let elevatedPerCorner = PerigeeContainerView(frame: CGRect(x: 0, y: 0, width: 160, height: 60))
        let perCornerShared = SharedProps(
            background: .role(.surface, .fill),
            elevation: 4,
            radiusTopStart: 20,
            radiusTopEnd: 20,
            radiusBottomStart: 6,
            radiusBottomEnd: 6
        )
        SharedViewStyle.applyDecoration(to: elevatedPerCorner, shared: perCornerShared, theme: lightTheme, scale: 2.0)
        XCTAssertNil(elevatedPerCorner.layer.mask, "elevated per-corner view uses fill sublayer instead of layer.mask")
        XCTAssertNotNil(elevatedPerCorner.layer.shadowPath)

        // Resetting shared.background to nil clears backgroundColor even on non-container views.
        let labelView = UILabel(frame: CGRect(x: 0, y: 0, width: 80, height: 24))
        SharedViewStyle.applyDecoration(to: labelView, shared: SharedProps(background: .role(.accent, .fill)), theme: lightTheme, scale: 2.0)
        XCTAssertNotNil(labelView.backgroundColor)
        SharedViewStyle.applyDecoration(to: labelView, shared: SharedProps(background: nil), theme: lightTheme, scale: 2.0)
        XCTAssertEqual(labelView.backgroundColor, .clear)

        // Accessibility properties reset cleanly when cleared (and .radio sets button trait).
        let a11yNode = try XCTUnwrap(dsReplay.renderer.store.roots.first)
        let a11yView = PerigeeContainerView(frame: CGRect(x: 0, y: 0, width: 100, height: 40))
        SharedViewStyle.applyAccessibility(
            to: a11yView,
            shared: SharedProps(label: "Choice A", value: "active", role: .radio, checked: .on, group: true),
            node: a11yNode,
            isContainer: true
        )
        XCTAssertEqual(a11yView.accessibilityLabel, "Choice A")
        XCTAssertEqual(a11yView.accessibilityValue, "active, checked")
        XCTAssertTrue(a11yView.shouldGroupAccessibilityChildren)
        XCTAssertTrue(a11yView.isAccessibilityElement)
        XCTAssertTrue(a11yView.accessibilityTraits.contains(.button))

        SharedViewStyle.applyAccessibility(
            to: a11yView,
            shared: SharedProps(label: nil, value: nil, role: .none, checked: .none, group: false),
            node: a11yNode,
            isContainer: true
        )
        XCTAssertNil(a11yView.accessibilityLabel)
        XCTAssertNil(a11yView.accessibilityValue)
        XCTAssertFalse(a11yView.shouldGroupAccessibilityChildren)
        XCTAssertFalse(a11yView.isAccessibilityElement)

        // PerigeeSystemActions materializes a hard-linked named alias preserving displayName.
        let tmpBlob = FileManager.default.temporaryDirectory.appendingPathComponent("f_\(UUID().uuidString).pdf")
        try Data("%PDF-1.7".utf8).write(to: tmpBlob)
        defer { try? FileManager.default.removeItem(at: tmpBlob) }
        let alias = PerigeeSystemActions.materializeNamedAlias(for: tmpBlob, displayName: "../Semester Report.pdf")
        defer { if let dir = alias.cleanupDir { try? FileManager.default.removeItem(at: dir) } }
        XCTAssertEqual(alias.url.lastPathComponent, "Semester Report.pdf")
        XCTAssertNotNil(alias.cleanupDir)
        XCTAssertEqual(try Data(contentsOf: alias.url), Data("%PDF-1.7".utf8))

        // SVG elliptical arcs (W3C F.6.5/F.6.6) produce true ~20x20 circle bounds (not a flat chord).
        let ringBounds = PerigeeIcons.svgPathBoundingBox("M22 12A10 10 0 1 1 2 12A10 10 0 1 1 22 12Z")
        XCTAssertEqual(ringBounds.minX, 2.0, accuracy: 0.25)
        XCTAssertEqual(ringBounds.minY, 2.0, accuracy: 0.25)
        XCTAssertEqual(ringBounds.width, 20.0, accuracy: 0.25)
        XCTAssertEqual(ringBounds.height, 20.0, accuracy: 0.25)

        // ui.Web cookie parser & command parser + BuiltinsUIKitPlugin registers @perigee/pdf and @perigee/web.
        let parsedCookies = PerigeeWebCookieParser.parse(
            "sid=abc123; Domain=example.org; Path=/portal; Secure; HttpOnly\ntheme=dark",
            defaultURL: URL(string: "https://example.org/")
        )
        XCTAssertEqual(parsedCookies.count, 2)
        XCTAssertEqual(parsedCookies[0].name, "sid")
        XCTAssertEqual(parsedCookies[0].value, "abc123")
        XCTAssertEqual(parsedCookies[0].path, "/portal")
        XCTAssertTrue(parsedCookies[0].isSecure)
        XCTAssertEqual(PerigeeWebCommand.parse("back"), .back)
        XCTAssertEqual(PerigeeWebCommand.parse("reload"), .reload)
        XCTAssertEqual(PerigeeWebCommand.parse("load:https://example.org"), .load("https://example.org"))
        let builtinsReg = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()])
        XCTAssertTrue(builtinsReg.controls.contains(where: { $0.component == "@perigee/pdf" }))
        XCTAssertTrue(builtinsReg.controls.contains(where: { $0.component == "@perigee/web" }))
        XCTAssertTrue(builtinsReg.controls.contains(where: { $0.component == "@perigee/canvas" }))
        XCTAssertTrue(builtinsReg.controls.contains(where: { $0.component == "@perigee/overlay" }))

        // Phase 3a: overlay anchor clamping, transition spring timings, and SharedProps transforms/pressed states.
        let overlayOrigin = resolveOverlayChildOrigin(
            parentSize: CGSize(width: 400, height: 800),
            childSize: CGSize(width: 120, height: 80),
            anchorX: 390,
            anchorY: 780,
            placement: .anchor
        )
        XCTAssertEqual(overlayOrigin.x, 280, accuracy: 0.01)
        XCTAssertEqual(overlayOrigin.y, 720, accuracy: 0.01)
        XCTAssertNil(MotionScheme().spring(.none))
        XCTAssertNotNil(MotionScheme().spring(.fastSpatial))
        var shared3a = SharedProps()
        shared3a = try shared3a.setting(SharedPropID.translateX, to: .number(12.0))
        shared3a = try shared3a.setting(SharedPropID.scaleX, to: .number(1.1))
        shared3a = try shared3a.setting(SharedPropID.rotation, to: .number(30.0))
        shared3a = try shared3a.setting(SharedPropID.ripple, to: .bool(true))
        shared3a = try shared3a.setting(SharedPropID.transition, to: .choice(1))
        shared3a = try shared3a.setting(SharedPropID.pressedScale, to: .number(0.95))
        XCTAssertEqual(shared3a.translateX, 12.0, accuracy: 0.001)
        XCTAssertEqual(shared3a.scaleX, 1.1, accuracy: 0.001)
        XCTAssertEqual(shared3a.rotation, 30.0, accuracy: 0.001)
        XCTAssertTrue(shared3a.ripple)
        XCTAssertEqual(shared3a.transition, .fastSpatial)
        XCTAssertEqual(shared3a.pressedScale, 0.95)

        // Phase 3b: new M3E components registered & badge formatting helper.
        for comp in ["@perigee/card", "@perigee/badge", "@perigee/divider", "@perigee/list-item", "@perigee/tooltip", "@perigee/navigation-drawer", "@perigee/bottom-app-bar", "@perigee/carousel"] {
            XCTAssertTrue(builtinsReg.controls.contains(where: { $0.component == comp }), "missing \(comp)")
        }
        XCTAssertNil(formatUIKitBadgeText(text: "", count: nil, maxCount: 99))
        XCTAssertEqual(formatUIKitBadgeText(text: "", count: 7, maxCount: 99), "7")
        XCTAssertEqual(formatUIKitBadgeText(text: "", count: 120, maxCount: 99), "99+")

        // Device-owner auth error classification distinguishes no_lock (passcodeNotSet) vs cancelled vs unavailable.
        let noLockErr = NSError(domain: LAErrorDomain, code: LAError.passcodeNotSet.rawValue)
        let cancelErr = NSError(domain: LAErrorDomain, code: LAError.userCancel.rawValue)
        let unavailErr = NSError(domain: LAErrorDomain, code: LAError.biometryNotAvailable.rawValue)
        XCTAssertEqual(PerigeeSystemActions.classifyAuthError(noLockErr), "no_lock")
        XCTAssertEqual(PerigeeSystemActions.classifyAuthError(cancelErr), "cancelled")
        XCTAssertEqual(PerigeeSystemActions.classifyAuthError(unavailErr), "unavailable")
        XCTAssertEqual(PerigeeSystemActions.classifyAuthError(nil), "unavailable")

        // Expanded M3E shapes (cookie12..heart) produce non-empty CGPaths.
        let box = CGRect(x: 0, y: 0, width: 48, height: 48)
        for shape: ShapeKind in [.cookie12, .cookie4, .cookie6, .clover8, .oval, .diamond, .pentagon, .gem, .flower, .burst, .heart] {
            let p = SharedViewStyle.organicShapePath(for: shape, in: box)
            XCTAssertNotNil(p, "missing organic path for \(shape)")
            XCTAssertFalse(p?.isEmpty ?? true, "empty organic path for \(shape)")
        }

        // Newly added Lucide built-in icons resolve to non-nil UIImages (SF Symbol or Lucide SVG).
        for icon in [
            "circle-user", "calendar-range", "bell-ring", "calendar-check", "wrench",
            "refresh-ccw", "refresh-cw", "bug", "sun-moon", "vibrate", "zoom-in",
            "sliders-horizontal", "github", "instagram", "radio", "bell-off", "calendar-sync",
            "hash", "award", "at-sign", "inbox", "rotate-cw",
        ] {
            XCTAssertNotNil(PerigeeIcons.uiImage(named: icon, filled: false), "missing iOS icon \(icon)")
        }

        // Every built-in Lucide icon draws at exactly the size asked for, outlined and filled.
        for icon in LucideIcons.paths.keys.sorted() {
            XCTAssertEqual(PerigeeIcons.canonicalName(icon), icon, "\(icon) is aliased away from its own glyph")
            for filled in [false, true] {
                let image = try XCTUnwrap(PerigeeIcons.uiImage(named: icon, filled: filled, pointSize: 24), icon)
                XCTAssertEqual(image.size, CGSize(width: 24, height: 24), icon)
                XCTAssertEqual(image.renderingMode, .alwaysTemplate, icon)
                XCTAssertFalse(image.isSymbolImage, "\(icon) falls back to an SF Symbol")
            }
        }
        XCTAssertTrue(PerigeeIcons.uiImage(named: "star.fill")?.isSymbolImage ?? false, "SF Symbol names still work")
    }

    @MainActor
    func testImageDrawsAStoredFileByItsId() throws {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("f_\(UUID().uuidString).png")
        let picture = UIGraphicsImageRenderer(size: CGSize(width: 4, height: 2), format: {
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return format
        }()).image { $0.fill(CGRect(x: 0, y: 0, width: 4, height: 2)) }
        try XCTUnwrap(picture.pngData()).write(to: url)
        defer {
            PerigeeImageSources.clearResolver()
            try? FileManager.default.removeItem(at: url)
        }
        let registry = try UIKitPlatformRegistry(plugins: [BuiltinsUIKitPlugin()], design: BuiltinsUIKitPlugin.design)
        let engine = FakeEngine(components: [ComponentChoice(name: "@perigee/image", control: "@perigee/uikit-image")])
        let replay = try SurfaceReplay(engine: engine, registry: registry)
        replay.attach(environment: makeEnvironment(density: 2.0), palette: .defaultLight)
        let target = Target(surface: 1, mountGeneration: 1, attachment: 1)
        var stored = false
        var resolverRanOffMain = false
        PerigeeImageSources.registerResolver { id in
            if !Thread.isMainThread { resolverRanOffMain = true }
            return stored && id == "f_01" ? url : nil
        }
        replay.deliver(.snapshot(Snapshot(
            target: target,
            revision: 1,
            environment: 1,
            nodes: [
                NodeRecord(
                    id: 1, kind: 1, parent: nil,
                    props: [5: .string("f_01")],
                    binding: .none,
                    rect: PxRect(left: 0, top: 0, width: 80, height: 40),
                    content: nil
                ),
            ]
        )))
        let view = try XCTUnwrap(replay.node(1)?.view as? PerigeeImageView)
        let missDone = expectation(description: "initial miss settles off-thread")
        PerigeeImageSources.decodeQueue.async {
            DispatchQueue.main.async { missDone.fulfill() }
        }
        wait(for: [missDone], timeout: 2.0)
        XCTAssertNil(view.image)
        XCTAssertTrue(resolverRanOffMain, "stored image decode must run off the main thread")
        // The file is written after its ID was first shown.
        stored = true
        replay.deliver(.batch(Batch(target: target, base: 1, revision: 2, environment: 1, ops: [
            .set(id: 1, props: [4: .string("Photo")]),
        ])))
        let hitDone = expectation(description: "stored image decodes off-thread")
        PerigeeImageSources.decodeQueue.async {
            DispatchQueue.main.async { hitDone.fulfill() }
        }
        wait(for: [hitDone], timeout: 2.0)
        XCTAssertEqual(view.image?.size, CGSize(width: 4, height: 2))
    }

    /// iOS refuses the general pasteboard to a test without an app, so this uses one of its own.
    func testReadTextTakesOnlyTextThatIsThereNow() {
        let pasteboard = UIPasteboard.withUniqueName()
        defer { UIPasteboard.remove(withName: pasteboard.name) }
        XCTAssertNil(PerigeeSystemActions.plainText(on: pasteboard))
        pasteboard.image = UIGraphicsImageRenderer(size: CGSize(width: 4, height: 4)).image { _ in }
        XCTAssertNil(PerigeeSystemActions.plainText(on: pasteboard), "a copied image")
        for code in ["48213", "77120"] {
            pasteboard.string = code
            XCTAssertEqual(PerigeeSystemActions.plainText(on: pasteboard), code)
        }
        pasteboard.string = ""
        XCTAssertNil(PerigeeSystemActions.plainText(on: pasteboard))
    }

    @MainActor
    func testPrintFileReturnsFalseForMissingFile() {
        let presenter = UIViewController()
        let actions = PerigeeSystemActions(presenter: presenter)
        let missing = FileManager.default.temporaryDirectory
            .appendingPathComponent("perigee-missing-\(UUID().uuidString).pdf")
        var result: Bool?
        actions.printFile(url: missing, displayName: "report.pdf") { ok in
            result = ok
        }
        XCTAssertEqual(result, false)
    }

    @MainActor
    func testDropdownMenuPlacementAndDestructiveStyling() {
        let rightEdge = computeDropdownMenuPlacement(
            anchorFrame: CGRect(x: 364, y: 8, width: 48, height: 48),
            windowFrame: CGRect(x: 0, y: 0, width: 412, height: 800),
            contentSize: CGSize(width: 140, height: 160),
            margin: 8,
            rtl: false
        )
        XCTAssertEqual(rightEdge.frame.minX, 264, accuracy: 0.01)
        XCTAssertEqual(rightEdge.frame.minY, 56, accuracy: 0.01)
        XCTAssertFalse(rightEdge.opensAbove)
        XCTAssertFalse(rightEdge.scrolls)
        XCTAssertEqual(rightEdge.pivotYFraction, 0, accuracy: 0.01)

        let flipAbove = computeDropdownMenuPlacement(
            anchorFrame: CGRect(x: 16, y: 720, width: 48, height: 48),
            windowFrame: CGRect(x: 0, y: 0, width: 412, height: 800),
            contentSize: CGSize(width: 140, height: 160),
            margin: 8,
            rtl: false
        )
        XCTAssertTrue(flipAbove.opensAbove)
        XCTAssertEqual(flipAbove.frame.minY, 560, accuracy: 0.01)
        XCTAssertEqual(flipAbove.pivotYFraction, 1, accuracy: 0.01)

        let rtl = computeDropdownMenuPlacement(
            anchorFrame: CGRect(x: 356, y: 8, width: 48, height: 48),
            windowFrame: CGRect(x: 0, y: 0, width: 412, height: 800),
            contentSize: CGSize(width: 140, height: 160),
            margin: 8,
            rtl: true
        )
        XCTAssertEqual(rtl.frame.minX, 264, accuracy: 0.01)

        let theme = UIKitTheme(palette: .defaultLight)
        let menu = PerigeeMenuView()
        let emitter = UIKitEmitter(link: nil, node: 1, binding: .none)
        let props = MenuProps(
            open: true, items: "Rename|Delete", icons: "", selected: "", vibrant: false, destructive: "Delete"
        )
        menu.configure(
            props: props,
            theme: theme,
            emitter: emitter,
            shared: SharedProps(),
            node: UIKitNode(
                id: 1, binding: AnyUIKitComponentBinding(MenuUIKitBinding()), props: props, shared: SharedProps(),
                children: [], emitter: emitter, place: NodePlace(rect: PxRect(x: 0, y: 0, width: 48, height: 48)),
                surroundings: nil, theme: theme
            )
        )
        XCTAssertEqual(menu.rowButtons.count, 2)
        XCTAssertEqual(menu.scrimButton.backgroundColor, .clear)
        XCTAssertEqual(menu.cardView.layer.cornerRadius, 4, accuracy: 0.01)
        XCTAssertEqual(menu.rowButtons[1].tintColor, theme.resolve(.critical, .fill))
    }
}
#endif
