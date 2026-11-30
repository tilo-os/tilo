import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import Foundation
import XCTest

@MainActor
final class OpenLinkTests: XCTestCase {
    private func until(_ holds: () -> Bool) async throws {
        for _ in 0..<200 where !holds() { try await Task.sleep(for: .milliseconds(5)) }
    }

    private func signedInModel(_ mutate: (inout MemorySource.Content) -> Void = { _ in }) async -> AssistantModel {
        var content = MemorySource.Content(); content.session = .signedIn(Drawing.person); mutate(&content)
        let model = AssistantModel(source: MemorySource(content), snapshots: cacheOfTheCheck())
        await model.prime(); return model
    }

    func testParsesNativeAndUniversalLinksAndRejectsUntrustedHosts() throws {
        let u = try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&app=so.tilo.sheets&record=q4-budget"))
        XCTAssertEqual(OpenLink.parse(u, allowedHosts: ["tilo.sh"]), .record(app: "so.tilo.sheets", record: "q4-budget", chat: .main))
        XCTAssertNil(OpenLink.parse(u, allowedHosts: ["other.example"]))
        XCTAssertEqual(OpenLink.parse(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&view=m42&conv=dm-1")), allowedHosts: ["tilo.sh"]),
                       .messageView(message: "m42", conversation: "dm-1", chat: .main))
        XCTAssertEqual(OpenLink.parse(try XCTUnwrap(URL(string: "tilo-assistant://open?item=secret-7&chat=sub-agent:coder-1")), allowedHosts: ["tilo.sh"]),
                       .item(Item.ID("secret-7"), chat: .subAgent(SubAgent.ID("coder-1"))))
        XCTAssertNil(OpenLink.parse(try XCTUnwrap(URL(string: "tilo-assistant://open?app=../evil&record=r1"))))
        XCTAssertEqual(OpenLink.parse(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?connect=imessage&token=abc_123-XYZ")), allowedHosts: ["tilo.sh"]),
                       .connectIMessage(token: "abc_123-XYZ"))
        XCTAssertEqual(OpenLink.parse(try XCTUnwrap(URL(string: "tilo-assistant://open?connect=imessage&token=abc_123-XYZ"))),
                       .connectIMessage(token: "abc_123-XYZ"))
        XCTAssertNil(OpenLink.parse(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?connect=imessage&token=bad/token")), allowedHosts: ["tilo.sh"]))
    }

    func testStagingColdStartQueuingAndItemNavigation() async throws {
        let existing = LiveThing(id: "card-1", title: "Q4 Budget", chat: .main, reference: "record:so.tilo.sheets:q4-budget")
        let model = await signedInModel { $0.main = [Item(id: "m1", at: Date(), .message(Message(.assistant, "Updated it.", live: [existing])))] }

        AppAddress.open(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&app=so.tilo.sheets&record=q4-budget")), in: model, allowedHosts: ["tilo.sh"])
        XCTAssertEqual(model.stagedLive?.reference, "record:so.tilo.sheets:q4-budget"); XCTAssertEqual(model.stagedLive?.title, "Q4 Budget")

        AppAddress.open(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&app=so.tilo.word-processor&record=doc-9")), in: model, allowedHosts: ["tilo.sh"])
        XCTAssertEqual(model.stagedLive?.reference, "record:so.tilo.word-processor:doc-9"); XCTAssertEqual(model.stagedLive?.title, "Word Processor")

        let activity = NSUserActivity(activityType: NSUserActivityTypeBrowsingWeb)
        activity.webpageURL = try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&item=secret-42"))
        XCTAssertTrue(AppAddress.continueActivity(activity, in: model, allowedHosts: ["tilo.sh"]))
        XCTAssertTrue(model.stagedLive == nil && model.place == .chat(.main) && model.shownItem == Item.ID("secret-42"))

        // Cold-start deep link queues until signed in.
        let source = MemorySource(); let cold = AssistantModel(source: source, snapshots: cacheOfTheCheck()); cold.start()
        AppAddress.open(try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?w=ws1&view=m9&conv=dm-main")), in: cold, allowedHosts: ["tilo.sh"])
        XCTAssertNil(cold.stagedLive)
        source.set(.signedIn(Drawing.person)); try await until { cold.stagedLive != nil }
        XCTAssertEqual(cold.stagedLive?.reference, "view:m9:dm-main")
    }

    func testSelfServiceIMessageClaimLinkAndPairingFlow() async throws {
        let model = await signedInModel { $0.supervision.iMessage = Supervision.IMessage(available: true, assistantNumber: "+16282900092") }
        model.openIMessageSetup()
        try await until { model.supervision.iMessage?.pending != nil }
        XCTAssertTrue(model.showsIMessageSetup && model.supervision.iMessage?.pending?.code == "K7M9-P4X2")
        XCTAssertTrue(model.supervision.iMessage?.pending?.smsURL.hasPrefix("sms:+16282900092?&body=") == true)

        let claimURL = try XCTUnwrap(URL(string: "https://tilo.sh/open/v1?connect=imessage&token=abc_123-XYZ"))
        AppAddress.open(claimURL, in: model, allowedHosts: ["tilo.sh"])
        try await until { model.iMessageClaim != nil }
        XCTAssertTrue(model.iMessageClaim?.phoneNumber == "+14155550199" && model.supervision.iMessage?.isConnected != true)

        model.confirmIMessageClaim()
        try await until { model.supervision.iMessage?.isConnected == true }
        XCTAssertTrue(model.supervision.iMessage?.connectedPhone == "+14155550199" && model.iMessageClaim == nil)

        model.disconnectIMessage()
        try await until { model.supervision.iMessage?.isConnected == false }
        XCTAssertNil(model.supervision.iMessage?.connectedPhone)
    }
}
