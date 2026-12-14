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
        XCTAssertLessThanOrEqual(value.outline.utf8.count, 2_500)
        XCTAssertFalse(value.outline.contains("\u{fffd}"))
        XCTAssertLessThan(source.visited.count, 100)
    }
}

private final class Tree: WindowTreeSource {
    private var elements: [Int: WindowElement] = [:]
    private var values: [Int: String] = [:]
    private var descendants: [Int: [Int]] = [:]
    var requested: [Int] = []
    var visited: [Int] = []

    func add(_ id: Int, _ info: WindowElement, value: String = "", children: [Int] = []) {
        elements[id] = info
        values[id] = value
        descendants[id] = children
    }

    func info(_ node: Int) -> WindowElement? { visited.append(node); return elements[node] }
    func values(_ node: Int, of element: WindowElement) -> [String] {
        requested.append(node)
        return values[node].map { [$0] } ?? []
    }
    func children(_ node: Int, limit: Int) -> [Int] { Array((descendants[node] ?? []).prefix(limit)) }
}
#endif
