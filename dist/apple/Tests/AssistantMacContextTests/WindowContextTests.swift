#if os(macOS)
import AssistantCore
@testable import AssistantMacContext
import CoreGraphics
import XCTest

/// A synthetic desktop and AX provider. No screen data, permissions, running
/// applications or credentials on the test machine are used.
final class WindowContextTests: XCTestCase {
    private let desktop = CGRect(x: 0, y: 0, width: 1_600, height: 900)

    private func window(_ id: UInt32, _ x: CGFloat, _ width: CGFloat,
                        app: Int32? = nil, title: String = "Work", bundle: String = "",
                        eligible: Bool = true) -> CaptureWindow {
        CaptureWindow(id: id, owner: app ?? Int32(id), application: "App \(id)", title: title,
                      bundle: bundle, frame: CGRect(x: x, y: 0, width: width, height: 800),
                      primary: id == 1, eligible: eligible)
    }

    func testVisibleWindowsSpanDisplaysFavorDistinctAppsAndRespectOcclusion() throws {
        let front = window(1, 0, 500)
        let duplicate = window(2, 500, 300, app: front.owner)
        let mail = window(3, 800, 360)
        let covered = window(4, 810, 360)
        let calendar = window(5, 1160, 440)
        let sheets = window(6, -800, 800)
        let otherScreen = CGRect(x: -800, y: 0, width: 800, height: 900)
        let stack = [front, duplicate, mail, covered, calendar, sheets, window(7, 1_605, 500)]
        let scope = CaptureWindow.select(around: front, stack: stack, displays: [desktop, otherScreen])
        XCTAssertEqual(scope.map(\.id), [1, 6, 5, 3])
        XCTAssertEqual(CaptureWindow.select(around: front, stack: stack, displays: [desktop]).map(\.id), [1, 5, 3, 2])

        let moved = window(1, 500, 500)
        let changed = window(1, 0, 500, title: "Another tab")
        let foreign = window(1, 0, 500, app: 42)
        for replacement in [moved, changed, foreign] {
            XCTAssertTrue(CaptureWindow.select(around: front, stack: [replacement, mail], displays: [desktop]).isEmpty)
        }
    }

    func testPrivateOrUnshareableWindowsStillCoverAnythingUnderneath() throws {
        let front = window(1, 0, 500)
        let password = window(2, 500, 480, bundle: "com.1password.1password")
        let other = window(3, 980, 380, eligible: false)
        let notes = window(4, 500, 1_100)
        let scope = CaptureWindow.select(around: front, stack: [front, password, other, notes], displays: [desktop])
        XCTAssertEqual(scope.map(\.id), [1, 4])
        let exposed = try XCTUnwrap(scope.last)
        XCTAssertFalse(exposed.containsContent(CGRect(x: 520, y: 50, width: 180, height: 25)))
        XCTAssertFalse(exposed.containsContent(CGRect(x: 1300, y: 50, width: 100, height: 25)))
        XCTAssertTrue(exposed.containsContent(CGRect(x: 1390, y: 50, width: 180, height: 25)))
        let protected = window(1, 0, 500, bundle: "com.apple.Passwords")
        XCTAssertEqual(CaptureWindow.select(around: protected, stack: [protected, notes], displays: [desktop]), [protected])
        let source = Tree()
        XCTAssertEqual(WindowOutline.read(window: protected, source: source, root: 0,
                                          until: .now.advanced(by: .seconds(1))), .protected)
        XCTAssertTrue(source.visited.isEmpty)
    }

    func testTitleAndFrameMustResolveOneAccessibilityWindow() {
        let front = window(1, 0, 500)
        let near = front.frame.offsetBy(dx: 1, dy: -1)
        let other = front.frame.offsetBy(dx: 150, dy: 0)
        XCTAssertEqual(MacWindowReader.match(front, candidates: [(other, "Work"), (near, "Work")]), 1)
        XCTAssertEqual(MacWindowReader.match(front, candidates: [(near, "Other"), (near, "Work")]), 1)
        XCTAssertNil(MacWindowReader.match(front, candidates: [(near, "Work"), (near, "Work")]))
        XCTAssertNil(MacWindowReader.match(front, candidates: [(near, "Another tab")]))
        XCTAssertNil(MacWindowReader.match(front, candidates: [(other, "Work")]))
        XCTAssertNil(MacWindowReader.match(front, candidates: [(near, ""), (near, "")]))
    }

    func testTreeSkipsSecretsHiddenControlsAndOffscreenTextBeforeRequestingValues() throws {
        let source = Tree()
        let box = CGRect(x: 10, y: 10, width: 240, height: 20)
        source.add(0, WindowElement(role: "AXWindow"), children: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])
        source.add(1, WindowElement(role: "AXTextField", subrole: "AXSecureTextField", bounds: box), children: [20])
        source.add(2, WindowElement(role: "AXGroup", bounds: box, hidden: true), children: [20])
        source.add(3, WindowElement(role: "AXTextField", label: "Verification code", bounds: box))
        source.add(4, WindowElement(role: "AXStaticText", bounds: box.offsetBy(dx: 700, dy: 0)))
        source.add(5, WindowElement(role: "AXGroup", bounds: box, protected: true), children: [20])
        source.add(6, WindowElement(role: "AXTextField", identifier: "passwort", bounds: box))
        source.add(7, WindowElement(role: "AXRow", label: "Maya", bounds: box, selected: true), children: [0, 8])
        source.add(8, WindowElement(role: "AXStaticText", bounds: box), value: "Review October figures")
        source.add(9, WindowElement(role: "AXStaticText", bounds: box), value: "Your login code is 445026")
        source.add(10, WindowElement(role: "AXStaticText", bounds: box),
                   value: "Visit (https://ada:private@example.org/team?session=hidden#token)")
        source.add(11, WindowElement(role: "AXStaticText", bounds: box), value: "Bearer some-private-access-token")
        source.add(12, WindowElement(role: "AXStaticText"), value: "no-geometry")
        source.add(20, WindowElement(role: "AXStaticText", bounds: box), value: "secret-child")
        let reading = WindowOutline.read(window: window(1, 0, 500), source: source, root: 0,
                                         until: .now.advanced(by: .seconds(1)))
        let text = try XCTUnwrap(reading.context?.outline)
        XCTAssertTrue(reading.blocksImage)
        XCTAssertEqual(reading.context?.partial, true)
        XCTAssertEqual(source.requested, [7, 8, 9, 10, 11])
        XCTAssertEqual(source.visited.filter { $0 == 0 }.count, 1)
        XCTAssertFalse(source.visited.contains(20))
        XCTAssertTrue(text.contains("Selected Row · Maya"))
        XCTAssertTrue(text.contains("Review October figures"))
        XCTAssertTrue(text.contains("example.org/team"))
        for hidden in ["445026", "private", "session=", "#token", "no-geometry", "secret-child"] {
            XCTAssertFalse(text.contains(hidden))
        }
    }

    func testNearbyWindowReadsOnlyExposedLeavesEvenWhenItsParentIsCovered() throws {
        let source = Tree()
        let front = window(1, 0, 480)
        let notes = window(2, 0, 960)
        let scope = CaptureWindow.select(around: front, stack: [front, notes], displays: [desktop])
        let neighbor = try XCTUnwrap(scope.last)
        source.add(0, WindowElement(role: "AXWindow"), children: [1])
        source.add(1, WindowElement(role: "AXGroup", label: "Whole document", bounds: notes.frame), children: [2, 3])
        source.add(2, WindowElement(role: "AXStaticText", bounds: .init(x: 300, y: 50, width: 120, height: 21)),
                   value: "Obscured column")
        source.add(3, WindowElement(role: "AXStaticText", bounds: .init(x: 580, y: 50, width: 120, height: 21)),
                   value: "Visible column")
        let reading = WindowOutline.read(window: neighbor, source: source, root: 0, until: .now.advanced(by: .seconds(1)))
        XCTAssertEqual(source.requested, [3])
        XCTAssertTrue(try XCTUnwrap(reading.context?.outline).contains("Visible column"))
        XCTAssertEqual(reading.context?.primary, false)
    }

    func testBoundedMultilingualTreeAndUnresponsiveApps() throws {
        let source = Tree()
        let notes = window(2, 0, 600)
        source.add(0, WindowElement(role: "AXWindow"), children: Array(1...500))
        for index in 1...500 {
            source.add(index, WindowElement(role: "AXStaticText", bounds: notes.frame),
                       value: "\(index) " + String(repeating: "週🙂", count: 150))
        }
        XCTAssertEqual(WindowOutline.read(window: notes, source: source, root: 0, until: .now), .timedOut)
        XCTAssertTrue(source.visited.isEmpty)
        let reading = WindowOutline.read(window: notes, source: source, root: 0, until: .now.advanced(by: .seconds(1)))
        guard case .ready(let value, let partial) = reading else { return XCTFail("No partial text") }
        XCTAssertTrue(partial)
        XCTAssertTrue(value.partial)
        XCTAssertLessThanOrEqual(value.outline.utf8.count, 2_500)
        XCTAssertFalse(value.outline.contains("\u{fffd}"))
        XCTAssertLessThan(source.visited.count, 100)
    }

    func testUnverifiedBrowserAndPrivateWindowAreRejectedBeforeAnyNodeRead() {
        let ordinary = window(1, 0, 800)
        let unknownBrowser = CaptureWindow(id: 1, owner: 1, application: "New app", title: "Untitled",
                                          frame: ordinary.frame, primary: true, browser: true)
        let source = Tree()
        for protected in [unknownBrowser, window(1, 0, 800, title: "Untitled — Private Browsing"),
                          window(1, 0, 800, title: "An ordinary title", bundle: "com.apple.Safari"),
                          window(1, 0, 800, eligible: false)] {
            XCTAssertEqual(WindowOutline.read(window: protected, source: source, root: 0,
                                              until: .now.advanced(by: .seconds(1))), .protected)
        }
        XCTAssertTrue(source.visited.isEmpty)
        let neighbor = window(2, 800, 600, title: "Incognito")
        XCTAssertEqual(CaptureWindow.select(around: ordinary, stack: [ordinary, neighbor], displays: [desktop]), [ordinary])
    }

    func testARegularWindowConfirmationIsBoundToOneExactPrimaryAndCannotOverrideProtection() throws {
        let open = window(1, 0, 800, bundle: "com.apple.Safari")
        let confirmed = try XCTUnwrap(open.confirmingRegularWindow())
        XCTAssertFalse(confirmed.protected)
        XCTAssertEqual(open.revalidated(for: confirmed), confirmed)
        XCTAssertTrue(open.protected)
        let tree = Tree()
        tree.add(0, WindowElement(role: "AXWindow"), children: [1])
        tree.add(1, WindowElement(role: "AXStaticText", bounds: .init(x: 10, y: 30, width: 125, height: 20)),
                 value: "Sample document")
        let readable = WindowOutline.read(window: confirmed.withTitle("Work"), source: tree, root: 0,
                                          until: .now.advanced(by: .seconds(1)))
        XCTAssertTrue(try XCTUnwrap(readable.context?.outline).contains("Sample document"))
        let privateTitle = confirmed.withTitle("Private Browsing")
        XCTAssertEqual(WindowOutline.read(window: privateTitle, source: tree, root: 0,
                                          until: .now.advanced(by: .seconds(1))), .protected)
        XCTAssertEqual(tree.requested, [1])
        for changed in [window(1, 0, 800, app: 9, bundle: open.bundle),
                        window(1, 0, 800, title: "Another tab", bundle: open.bundle),
                        window(1, 0, 801, bundle: open.bundle),
                        window(1, 0, 800, bundle: "org.mozilla.firefox")] {
            XCTAssertTrue(changed.revalidated(for: confirmed).protected)
        }
        for locked in [window(2, 800, 600, bundle: open.bundle), privateTitle,
                       window(1, 0, 800, title: "Incognito", bundle: open.bundle),
                       window(1, 0, 800, bundle: open.bundle, eligible: false),
                       window(1, 0, 800, bundle: "com.apple.Passwords"),
                       window(1, 0, 800, bundle: "org.torproject.torbrowser")] {
            XCTAssertNil(locked.confirmingRegularWindow())
            XCTAssertTrue(locked.revalidated(for: confirmed).protected)
        }
    }

    func testMultilineSelectionAppearsOnceInItsFocusedEditorWithAVisibleParent() throws {
        let source = Tree()
        let box = CGRect(x: 50, y: 80, width: 400, height: 240)
        let content = "First line\n  Blue 🟦 sample\n\nLast line"
        let selection = (content as NSString).range(of: "Blue 🟦 sample")
        source.add(0, WindowElement(role: "AXWindow"), children: [1])
        source.add(1, WindowElement(role: "AXGroup", bounds: box), children: [2])
        source.add(2, WindowElement(role: "AXSheet", label: "Measurements", bounds: box), children: [3, 4])
        source.add(3, WindowElement(role: "AXTextArea", label: content, bounds: box, focused: true),
                   value: content, selection: selection)
        source.add(4, WindowElement(role: "AXCanvas", bounds: box))
        let result = WindowOutline.read(window: window(1, 0, 500), source: source, root: 0,
                                        until: .now.advanced(by: .seconds(1)))
        let text = try XCTUnwrap(result.context?.outline)
        XCTAssertFalse(result.blocksImage)
        XCTAssertEqual(result.context?.pictured, false)
        XCTAssertTrue(text.contains("Sheet · Measurements\n  Focused Editor"))
        XCTAssertTrue(text.contains("First line\n  ⟦Selected text · Blue 🟦 sample⟧\n\nLast line"))
        XCTAssertEqual(text.components(separatedBy: "Blue 🟦 sample").count, 2)
        XCTAssertTrue(text.contains("Canvas [x 10%, y 10%, 80% × 30%]"))
    }

    func testRangeNeverReadsOffscreenSelectionAndRetainsVisibleSelectionNearTheEnd() throws {
        let visible = NSRange(location: 5_000, length: 20_000)
        let selection = NSRange(location: 24_800, length: 100)
        let slice = WindowContent.region(visible: visible, selected: selection, limit: 6_144)
        let relative = try XCTUnwrap(slice.selection)
        XCTAssertEqual(relative.location + slice.read.location, selection.location)
        XCTAssertEqual(relative.length, selection.length)
        XCTAssertLessThanOrEqual(NSMaxRange(slice.read), NSMaxRange(visible))
        XCTAssertGreaterThanOrEqual(slice.read.location, visible.location)
        XCTAssertLessThanOrEqual(slice.read.length, 6_144)
        for outside in [NSRange(location: 4_990, length: 40), NSRange(location: 24_950, length: 90)] {
            XCTAssertNil(WindowContent.region(visible: visible, selected: outside, limit: 6_144).selection)
        }
        let source = Tree()
        let document = window(1, 0, 900)
        let value = String(repeating: "文章", count: 2_000) + "龍 🌍"
        source.add(0, WindowElement(role: "AXWindow"), children: [1])
        source.add(1, WindowElement(role: "AXTextArea", bounds: document.frame, focused: true), value: value,
                   selection: (value as NSString).range(of: "龍 🌍"))
        let result = WindowOutline.read(window: document, source: source, root: 0,
                                        until: .now.advanced(by: .seconds(1)))
        let context = try XCTUnwrap(result.context)
        XCTAssertTrue(context.partial)
        XCTAssertTrue(context.outline.contains("⟦Selected text · 龍 🌍⟧"))
        XCTAssertLessThanOrEqual(context.outline.utf8.count, 6_144)
        XCTAssertFalse(context.outline.contains("\u{fffd}"))
    }

    func testLineBreaksArePreservedAfterRedactingMultilineSecretsAndURLArguments() throws {
        let raw = "Heading\r\n\r\n  -----BEGIN PRIVATE KEY-----\nsecret material\n-----END PRIVATE KEY-----\n" // Placeholder for the multiline redaction example.
            + "Next https://example.org/reference?token=sensitive#private"
        let safe = try XCTUnwrap(WindowOutline.safe(raw, limit: 6_144))
        XCTAssertTrue(safe.contains("Heading\n\n  [redacted]\nNext example.org/reference"))
        XCTAssertFalse(safe.contains("secret material"))
        XCTAssertFalse(safe.contains("sensitive"))
        XCTAssertNil(WindowOutline.safe("Your verification\ncode is 400094", limit: 6_144))
    }
}

private final class Tree: WindowTreeSource {
    private var elements: [Int: WindowElement] = [:]
    private var values: [Int: String] = [:]
    private var selections: [Int: NSRange] = [:]
    private var descendants: [Int: [Int]] = [:]
    var requested: [Int] = []
    var visited: [Int] = []

    func add(_ id: Int, _ info: WindowElement, value: String = "", selection: NSRange? = nil, children: [Int] = []) {
        elements[id] = info
        values[id] = value
        selections[id] = selection
        descendants[id] = children
    }

    func info(_ node: Int) -> WindowElement? { visited.append(node); return elements[node] }
    func values(_ node: Int, of element: WindowElement) -> [String] {
        requested.append(node)
        return values[node].map { [$0] } ?? []
    }
    func content(_ node: Int, of element: WindowElement) -> WindowContent {
        WindowContent(values: values(node, of: element), selection: selections[node])
    }
    func children(_ node: Int, limit: Int) -> [Int] { Array((descendants[node] ?? []).prefix(limit)) }
}
#endif
