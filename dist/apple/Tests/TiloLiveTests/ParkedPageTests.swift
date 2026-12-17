#if os(iOS)
import ShellCore
@testable import TiloLive
import UIKit
import WebKit
import XCTest

@MainActor
final class ParkedPageTests: XCTestCase {
    func testOnlyTheVisibleEditorCanTakeFocus() async throws {
        let engine = TiloEngine(settings: try ShellSettings(site: "https://tilo.test"), store: .keepsNothing)
        let stage = LiveStage(engine: engine)
        let rest = UIView(), editor = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 600))
        stage.rests(in: rest)
        let view = engine.view

        func checkFocus(_ expected: Bool, line: UInt = #line) async throws {
            let focused = try await view.callAsyncJavaScript("""
                const button = document.querySelector('button');
                button.focus();
                return document.activeElement === button;
                """, arguments: [:], in: nil, contentWorld: .page)
            XCTAssertEqual(focused as? Bool, expected, line: line)
            XCTAssertEqual(view.isUserInteractionEnabled, expected, line: line)
            XCTAssertEqual(view.accessibilityElementsHidden, !expected, line: line)
        }

        for page in 1...2 {
            view.loadHTMLString("<button>Example \(page)</button>", baseURL: URL(string: "https://tilo.test/app/"))
            let deadline = ContinuousClock.now + .seconds(5)
            while view.isLoading && ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(20)) }
            XCTAssertFalse(view.isLoading)
            // A background preview may draw frames without becoming interactive.
            engine.setSeen(true)
            try await checkFocus(false)
            stage.stand(in: editor)
            try await checkFocus(true)
            stage.leaves(editor)
            try await checkFocus(false)
        }
    }
}
#endif
