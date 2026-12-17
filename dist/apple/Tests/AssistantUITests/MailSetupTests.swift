#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class MailSetupTests: XCTestCase {
    func testMailSetupClearsTheFieldAndShowsTheFailureOnlyInItsRow() async throws {
        let address = "reader@example.test"
        let marker = "throwaway"
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let source = Recording(MemorySource(Drawing.content())) { target, secret in
                XCTAssertEqual(target, address)
                XCTAssertTrue(secret.handOver() == marker)
                throw SourceProblem.refused(AssistantWords.macMailCheck.said)
            }
            let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
            let row = MacMailConnectItem(id: address, address: address, status: .needsPassword)
            model.macContext = MacContextState(isSupported: true, mailAccounts: [row])
            let view = AssistantRoot(model: model) {
                MacLiveSection(open: .constant(.mail), withWorkspace: false)
            }.environment(\.coversSecrets, false)
            let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 510, height: 600), [.borderless])
            defer { window.contentView = nil; window.close() }
            window.appearance = NSAppearance(named: appearance)
            window.contentView = NSHostingView(rootView: view)
            let drive = Drive(window)
            await drive.settle(300)
            func field(_ view: NSView) -> NSSecureTextField? {
                if let found = view as? NSSecureTextField { return found }
                for child in view.subviews { if let found = field(child) { return found } }
                return nil
            }
            let connect = AssistantWords.connect.said
            let input = try XCTUnwrap(window.contentView.flatMap(field))
            XCTAssertFalse(try XCTUnwrap(drive.nodes(connect, role: "AXButton").first).isEnabled)
            drive.click(input)
            drive.type(marker)
            await drive.until("Connect enabled") { drive.nodes(connect, role: "AXButton").first?.isEnabled == true }
            drive.press(connect, role: "AXButton")
            await drive.until("one submission and an empty field") {
                source.calls("connectMacMail").count == 1 && input.stringValue.isEmpty
            }
            model.macContext.mailAccounts[0].error = AssistantWords.macMailCheck.said
            await drive.settle()
            XCTAssertNil(model.problem)
            func occurrences(_ words: AssistantWords) -> Int {
                drive.tree().filter { $0.label == words.said || $0.value == words.said }.count
            }
            XCTAssertEqual(occurrences(.macMailCheck), 1)
            XCTAssertFalse(try XCTUnwrap(drive.nodes(connect, role: "AXButton").first).isEnabled)
            model.macContext.mailAccounts[0].status = .failed
            model.macContext.mailAccounts[0].error = AssistantWords.macMailDenied.said
            await drive.settle()
            XCTAssertEqual(occurrences(.macMailDenied), 1)
            XCTAssertFalse(drive.has(connect, role: "AXButton"))
            XCTAssertNil(window.contentView.flatMap(field))
            model.macContext.mailAccounts[0].status = .connected
            model.macContext.mailAccounts[0].error = nil
            await drive.settle()
            XCTAssertTrue(drive.shows(AssistantWords.connected.said))
            XCTAssertFalse(drive.shows(AssistantWords.macMailDenied.said))
            XCTAssertEqual(source.calls("connectMacMail").count, 1)
        }
    }
}
#endif
