#if os(macOS)
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import XCTest

@MainActor
final class SubAgentSteeringTests: XCTestCase {
    func testSubAgentStripPlanAndMidFlightSteeringSend() async throws {
        var idle = Drawing.content()
        idle.subAgents = [SubAgent(id: "done-1", title: "Release notes", role: "Writer", state: .done, runsOn: "Server", started: Drawing.now),
                          SubAgent(id: "fail-1", title: "Nightly check", role: "Coder", state: .failed, runsOn: "Sandbox", started: Drawing.now),
                          SubAgent(id: "stop-1", title: "Old draft", role: "Researcher", state: .stopped, runsOn: "Mac", started: Drawing.now)]
        let idleModel = AssistantModel(source: MemorySource(idle, now: { Drawing.now }), snapshots: cacheOfTheCheck()); await idleModel.prime()
        XCTAssertTrue(idleModel.subAgentStripPlan(in: .main).isEmpty)

        let pm = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck()); await pm.prime()
        let main = pm.subAgentStripPlan(in: .main)
        XCTAssertTrue(main.entries.map(\.agent.id) == ["board-deck", "usage-drop", "yc-batch"] && main.groupPill?.count == 3 && main.groupPill?.needsYouCount == 1 && main.groupPill?.workingCount == 2 && main.groupPill?.target == "board-deck")
        let bd = pm.subAgentStripPlan(in: .subAgent("board-deck"))
        XCTAssertTrue(bd.entries[0].isSelected && !bd.entries[1].isSelected && bd.groupPill?.target == "usage-drop")

        let recorded = Recording(Drawing.source()); let model = AssistantModel(source: recorded, snapshots: cacheOfTheCheck())
        model.start(); let chat = Chat.subAgent("usage-drop"); model.open(chat)
        for _ in 0..<200 where !model.conversation(chat).isLoaded { try await Task.sleep(for: .milliseconds(5)) }
        recorded.inner.setAnswering(true, in: chat)
        for _ in 0..<200 where !model.isWriting(chat) { try await Task.sleep(for: .milliseconds(5)) }
        model.drafts[chat] = Draft(text: "Focus on Safari 18 cookies"); model.send(in: chat)
        for _ in 0..<200 where recorded.calls("send").isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(recorded.calls("send"), ["send(\"Focus on Safari 18 cookies\", files: [], subAgent(usage-drop))"])
        XCTAssertTrue(recorded.calls("stop").isEmpty && recorded.calls("stopAnswering").isEmpty)
    }
}
#endif
