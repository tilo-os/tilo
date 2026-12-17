import Foundation
@testable import TiloLive
import XCTest

final class WireCodableTests: XCTestCase {
    private func decode<T: Decodable>(_ type: T.Type = T.self, _ json: String) throws -> T {
        try JSONDecoder().decode(type, from: Data(json.utf8))
    }

    func testJSONStrictnessInt64EnvelopesProvidersAndPersonDay() throws {
        let value: JSON = ["flagTrue": true, "flagFalse": false, "one": 1, "zero": 0, "timestampMs": 1_794_900_000_123, "nested": [true, 1, false, 0, nil]]
        let data = try JSONEncoder().encode(value)
        XCTAssertEqual(try JSONDecoder().decode(JSON.self, from: data), value)
        XCTAssertNotEqual(try decode(JSON.self, "[true,false]"), try decode(JSON.self, "[1,0]"))
        let text = try XCTUnwrap(String(data: data, encoding: .utf8))
        XCTAssertTrue(text.contains("1794900000123") && !text.contains("1794900000123.0"))

        let exact: Int64 = 9_007_199_254_740_993
        XCTAssertEqual(try decode(AssistantProfile.self, #"{"id":"p_work","name":"Work","isDefault":false,"createdAtMs":9007199254740993,"workspaceCount":1}"#).createdAtMs, exact)
        XCTAssertEqual(try decode(DayIntro.self, #"{"state":"going","sinceMs":9007199254740993}"#), .going(sinceMs: exact))

        guard case .failed("forbidden", "This event is not yours") = try decode(ActionEnvelope<PersonDay>.self, #"{"state":"failed","value":null,"error":{"code":"forbidden","message":"This event is not yours"}}"#) else { return XCTFail("expected failed") }
        guard case .succeeded(.null) = try decode(ActionEnvelope<JSON>.self, #"{"state":"succeeded","value":null,"error":null}"#) else { return XCTFail("expected succeeded") }
        guard case .other = try decode(ActionEnvelope<JSON>.self, #"{"state":"accepted","value":null,"error":null}"#) else { return XCTFail("expected other") }

        let sanitized = try decode(ModelProviders.self, #"{"providers":[{"id":"p","name":"P","protocol":"anthropic","endpoint":"https://a.test","configured":false,"models":[],"keyUrl":"javascript:alert(1)"}],"presets":[{"id":"x","name":"X","keyUrl":"file:///etc/passwd","docsUrl":"http://docs.example.test"}]}"#)
        XCTAssertTrue(sanitized.providers[0].keyURL == nil && sanitized.presets[0].keyURL == nil && sanitized.presets[0].docsURL == URL(string: "http://docs.example.test"))
        XCTAssertThrowsError(try decode(ModelProviders.self, "{}"))
        XCTAssertThrowsError(try decode(ModelProviders.Preset.self, #"{"id":"","name":"Bad"}"#))
        XCTAssertThrowsError(try decode(PersonDay.self, "{}"))
        XCTAssertThrowsError(try decode(PersonDay.self, #"{"unrelated":true}"#))
        XCTAssertEqual(try decode(DayIntro.self, #"{"state":"future-phase"}"#), .unknown)
    }

    func testWorkspaceModelCatalogueKeepsTheDefaultWithCurrentAndLegacyPresets() throws {
        let catalogue = try decode(ModelProviders.self, #"""
        {
          "providers": [{"id":"p1","name":"OpenAI","protocol":"open-ai-compatible","endpoint":"https://api.openai.com/v1",
                         "configured":true,"enabled":true,"models":[{"id":"m1","label":"Example"}],"defaultModel":"m1"}],
          "defaultProvider":"p1",
          "presets":[{"preset":"openai","name":"OpenAI","description":"Hosted","protocol":"open-ai-compatible"},
                     {"id":"legacy","name":"Legacy"}]
        }
        """#)
        XCTAssertEqual(catalogue.presets.map(\.id), ["openai", "legacy"])
        let selection = try XCTUnwrap(catalogue.model(for: "request"))
        XCTAssertEqual(selection.provider.id, "p1")
        XCTAssertEqual(selection.model, "m1")
    }

    func testModelPresetDoesNotSubstituteAnOldIDForAnInvalidPreset() throws {
        XCTAssertThrowsError(try decode(ModelProviders.Preset.self, #"{"preset":"","id":"legacy"}"#))
        XCTAssertThrowsError(try decode(ModelProviders.Preset.self, #"{"name":"Missing"}"#))
    }

    func testWorkspaceActivityPermissionsQuestionsAndInitiativeContracts() throws {
        let actWire = #"{"workspace":"Team","away":true,"back_at_ms":1794900500000,"resume":{"target":{"id":"m-1","kind":"chat","label":"Chat"},"author":{"name":"Ada","rgb":[0,0,0],"identity":"ad","relation":"reader","for_reader":false},"at_ms":1794899000000},"attention":{"state":"uncertain-degraded-sources","attentionCount":1,"degradedSources":["workspace.tasks: unreachable"],"sources":[{"source":"workspace.tasks","status":"unreachable","detail":"timeout","lastOkMs":1000,"stale":true}],"waitingQuestions":[{"id":"q1"}],"waits":[{"seq":2,"id":"turn:ws-1:q5:0","atMs":1794900000000,"kind":"question","words":"Send?","reaches":true}],"cameIn":[],"didAlone":[],"tasksNeedingYou":[{"id":"t1"}],"tasksReadyForReview":[],"tasksStopped":[],"heldDrops":2}}"#
        let s = try decode(WorkspaceActivitySummary.self, actWire)
        let att = try XCTUnwrap(s.attention)
        XCTAssertTrue(s.workspace == "Team" && s.away && s.backAtMs == 1_794_900_500_000 && s.resumeAtMs == 1_794_899_000_000)
        XCTAssertTrue(att.state == .uncertainDegradedSources && att.attentionCount == 1 && att.degradedSources == ["workspace.tasks: unreachable"] && att.heldDrops == 2)
        XCTAssertEqual(att.sources, [SourceHealth(source: "workspace.tasks", status: "unreachable", detail: "timeout", lastOkMs: 1_000, stale: true)])
        XCTAssertTrue(att.waitingQuestions == [["id": "q1"]] && att.waits.map(\.id) == ["turn:ws-1:q5:0"] && att.tasksNeedingYou == [["id": "t1"]])
        XCTAssertEqual(try XCTUnwrap(JSON(text: actWire)).decode(WorkspaceActivitySummary.self), s)
        let plain = try decode(WorkspaceActivitySummary.self, #"{"workspace":"Team","away":false}"#)
        XCTAssertTrue(!plain.away && plain.backAtMs == nil && plain.attention == nil)
        XCTAssertEqual(try decode(ClosureState.self, #""future-state""#), .unknown)

        let perm = try decode(LastingPermission.self, #"{"id":"00000000000000000000000000000000","source":"asking","agent":{"id":"scout","name":"Scout"},"workspace":"w","action":{"provider":"so.tilo.mail","kind":"mail.accounts","action":"send"},"words":{"action":"Send mail","place":"Team"},"sinceMs":7,"usedTimes":0,"takeBack":{"provider":"so.tilo.assistant","resource":"assistant.asking","action":"take-back","arguments":{}}}"#)
        XCTAssertTrue(perm.source == .asking && perm.takeBack.provider == "so.tilo.assistant" && perm.takeBack.resource == "assistant.asking" && perm.takeBack.action == "take-back")
        XCTAssertEqual(try decode(LastingPermission.Source.self, #""asking""#), .asking)
        XCTAssertThrowsError(try decode(LastingPermission.Source.self, #""vault""#))
        XCTAssertThrowsError(try decode(LastingPermission.Source.self, #""other""#))

        let q = try decode(WaitingQuestion.self, #"{"workspace":"ws-1","conversation":"c-1","document":"doc-1","message":"m-1","kind":"choice","words":"Send the reply?","by":{"id":"assistant","name":"Assistant"},"askedAtMs":1794900000000,"answers":[{"id":"allow","label":"Allow","target":{"app":"so.tilo.chat","document":"doc-1","resource":"chain:messages","action":"answer-question"},"arguments":{"message":"m-1","answer":"allow"}}]}"#)
        XCTAssertTrue(q.message == "m-1" && q.answers.first?.target.app == "so.tilo.chat")

        let initP = try decode(InitiativeProposals.self, #"{"proposals":[{"id":"p-1","kind":"morning-plan","title":"Summarize unread threads","why":"Three threads arrived overnight.","task":{"issue":"tasks.issues/issues/iss-1","number":42},"state":"proposed","proposedAtMs":1794900000123},{"id":"p-2","kind":"weekly-brief","title":"Send Monday overview","why":"Keeps your week structured.","event":{"name":"Monday overview","when":"every Monday at 09:00","instruction":"Summarize the week."},"state":"accepted","proposedAtMs":1794900000000,"decidedAtMs":1794900100000,"setUp":"evt-9"}],"kinds":[{"kind":"morning-plan","declined":1,"quiet":false,"always":false}]}"#)
        XCTAssertTrue(initP.proposals.count == 2 && initP.proposals[0].id == "p-1" && initP.proposals[0].state == .proposed && initP.proposals[0].task?.issue == "tasks.issues/issues/iss-1" && initP.proposals[0].task?.number == 42 && !initP.proposals[0].hasEvent && initP.proposals[0].proposedAtMs == 1_794_900_000_123)
        XCTAssertTrue(initP.proposals[1].hasEvent && initP.proposals[1].state == .accepted && initP.proposals[1].setUp == "evt-9")
        XCTAssertEqual(initP.kinds, [InitiativeKind(kind: "morning-plan", declined: 1, quiet: false, always: false)])

        let lr = try decode(InitiativeLookRound.self, #"{"on":false,"when":"every 1800 seconds","dayLimitMicros":1000000,"spentTodayMicros":2500,"day":"2026-11-24","looks":[]}"#)
        XCTAssertTrue(!lr.on && lr.dayLimitMicros == 1_000_000 && lr.spentTodayMicros == 2_500 && lr.day == "2026-11-24")
    }
}
