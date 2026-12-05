#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import XCTest

@MainActor
final class ComposerConnectionTests: XCTestCase {
    func testConnectionChangesStayInTheHeaderOfEachChat() async throws {
        var content = Drawing.content()
        content.main = []
        let agent = try XCTUnwrap(content.subAgents.first)
        content.subAgentChats[agent.id] = []
        for size in [MacApp.smallest, CGSize(width: 1440, height: 900)] {
            let app = try await Started.app(content, size: size)
            defer { app.end() }
            let drive = app.drive

            func editorFrame() throws -> CGRect {
                let editor = try XCTUnwrap(try app.field().enclosingScrollView)
                return app.window.convertToScreen(editor.convert(editor.bounds, to: nil))
            }

            for chat in [Chat.main, .subAgent(agent.id)] {
                if chat != .main {
                    let row = try XCTUnwrap(drive.tree().first { $0.isButton && $0.label.hasPrefix(agent.title + ",") })
                    drive.press(row)
                    await drive.until("the sub-agent's chat") {
                        app.model.chat == chat && drive.has(AssistantWords.messageSubAgent.said, role: "AXTextArea")
                    }
                }
                let title = chat == .main ? AssistantWords.assistant.said : agent.title
                let heading = try XCTUnwrap(drive.tree().first { $0.isHeading && ($0.name == title || $0.name.hasPrefix(title + ",")) })
                let initialEditor = try editorFrame()
                let retryLabel = AssistantWords.tryAgain.said
                let waiting = AssistantWords.pairing.said
                app.source.inner.set(Reach.unknown)
                await drive.until("the connection to be pending") { drive.shows(waiting) }
                let pending = try XCTUnwrap(drive.tree().first { $0.name == waiting })
                XCTAssertLessThan(pending.frame.midY, heading.frame.midY)
                XCTAssertGreaterThan(pending.frame.midY, heading.frame.midY - 28)
                XCTAssertFalse(drive.has(retryLabel, role: "AXButton"))

                app.source.inner.set(.unreachable)
                await drive.until("the connection retry") { drive.has(retryLabel, role: "AXButton") }
                let retries = drive.nodes(retryLabel, role: "AXButton")
                XCTAssertEqual(retries.count, 1)
                let retry = try XCTUnwrap(retries.first)
                XCTAssertEqual(retry.value, AssistantWords.notReachable.said)
                XCTAssertEqual(retry.frame.midY, pending.frame.midY, accuracy: 2)
                // The interactive label extends its hit target slightly beyond the subtitle text.
                XCTAssertTrue((heading.frame.minX...pending.frame.minX + 1).contains(retry.frame.minX))
                XCTAssertFalse(drive.shows(waiting))
                XCTAssertEqual(try editorFrame(), initialEditor)

                let previousRetries = app.source.calls("startOver").count
                drive.press(retry)
                await drive.until("the source to retry") { app.source.calls("startOver").count == previousRetries + 1 }
                app.source.inner.set(.reachable)
                await drive.until("the header to recover") { !drive.has(retryLabel, role: "AXButton") }
                XCTAssertFalse(drive.shows(AssistantWords.notReachable.said))
                XCTAssertEqual(try editorFrame(), initialEditor)
            }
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
