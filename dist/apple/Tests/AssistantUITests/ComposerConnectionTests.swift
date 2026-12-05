#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import XCTest

@MainActor
final class ComposerConnectionTests: XCTestCase {
    func testAnEmptyOfflineChatKeepsItsRetryBesideTheMessageAndAboveTheEditor() async throws {
        var content = Drawing.content()
        content.main = []
        for size in [MacApp.smallest, CGSize(width: 1280, height: 820)] {
            let app = try await Started.app(content, size: size)
            defer { app.end() }
            app.source.inner.set(.unreachable)
            await app.drive.until("the retry button") { app.drive.has(AssistantWords.tryAgain.said, role: "AXButton") }
            let retry = try XCTUnwrap(app.drive.node(AssistantWords.tryAgain.said, role: "AXButton"))
            let message = try XCTUnwrap(app.drive.tree().first { $0.role == "AXStaticText" && $0.name == AssistantWords.notReachable.said })
            let scroll = try XCTUnwrap(try app.field().enclosingScrollView)
            let editor = app.window.convertToScreen(scroll.convert(scroll.bounds, to: nil))
            // The text starts 16 points inside the composer, whose edge lines up with the status message.
            XCTAssertEqual(message.frame.minX, editor.minX - 16, accuracy: 1)
            XCTAssertEqual(retry.frame.minX - message.frame.maxX, 8, accuracy: 1)
            XCTAssertEqual(retry.frame.midY, message.frame.midY, accuracy: 1)
            let composerTop = editor.maxY - FieldStyle.rise + 13
            XCTAssertEqual(retry.frame.minY - composerTop, 10, accuracy: 1)
            app.drive.press(retry)
            await app.drive.until("a retry on the connection") { app.source.calls("startOver").count == 1 }
            app.source.inner.set(.reachable)
            await app.drive.until("the notice to clear") { !app.drive.has(AssistantWords.tryAgain.said) }
        }
    }

    func testFocusingAnEmptyComposerChangesItsBorderWithoutAnOuterRing() async throws {
        var content = Drawing.content()
        content.main = []
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let app = try await Started.app(content)
            defer { app.end() }
            app.window.appearance = NSAppearance(named: appearance)
            app.source.inner.set(.unreachable)
            await app.drive.until("the offline notice") { app.drive.has(AssistantWords.tryAgain.said) }
            let field = try app.field()
            let scroll = try XCTUnwrap(field.enclosingScrollView)
            let view = try XCTUnwrap(app.window.contentView)
            let editor = scroll.convert(scroll.bounds, to: view)
            let top = editor.minY + FieldStyle.rise - 13
            let x = editor.midX
            app.window.makeFirstResponder(nil)
            await app.drive.settle()
            let idle = try RosterPicture(view, named: "offline-idle-\(appearance.rawValue)")
            app.model.focusComposer()
            await app.drive.until("the editor to have keyboard focus") { app.window.firstResponder === field }
            await app.drive.settle()
            let focused = try RosterPicture(view, named: "offline-focused-\(appearance.rawValue)")
            for offset in [-3.0, -2.0, -1.0] {
                XCTAssertEqual(try focused.colour(x, top + offset), try idle.colour(x, top + offset),
                               "focus should leave the shadow outside the field alone")
            }
            XCTAssertNotEqual(try focused.colour(x, top + 0.5), try idle.colour(x, top + 0.5),
                              "keyboard focus should be visible on the field's edge")
            app.drive.type("draft")
            XCTAssertEqual(field.string, "draft")
        }
    }
}
#endif
