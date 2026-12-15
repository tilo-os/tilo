import AssistantCore
import XCTest

@MainActor
final class SnapshotContractTests: XCTestCase {
    func testSignedOutSourcesRefuseAllThreeOperationsBeforeUsingTheRoute() async throws {
        var content = MemorySource.Content()
        content.snapshotRoute = SnapshotOptions(route: "here", model: "One", destination: "https://model.example", vision: false)
        content.relatedActivity = { _, _ in XCTFail("A signed-out search ran"); return [] }
        content.reviewSnapshot = { _ in XCTFail("A signed-out assessment ran"); throw SnapshotError.invalidRequest }
        let source: any AssistantSource = MemorySource(content)
        let request = SnapshotRequest(route: "here", observedAtMs: 0, request: "Check the count", observations: [])
        do {
            _ = try await source.snapshotOptions()
            XCTFail("A signed-out client learned the model destination")
        } catch SourceProblem.signedOut {}
        do {
            _ = try await source.snapshotContext(route: request.route, query: "Order", limit: 1)
            XCTFail("A signed-out client searched history")
        } catch SourceProblem.signedOut {}
        do {
            _ = try await source.assessSnapshot(request)
            XCTFail("A signed-out client submitted a snapshot")
        } catch SourceProblem.signedOut {}
    }

    func testUnsupportedSourcesRefuseAllThreeOperations() async throws {
        var content = MemorySource.Content()
        content.session = .signedIn(Person(id: "ada", name: "Ada", workspace: "Studio"))
        let source: any AssistantSource = MemorySource(content)
        let request = SnapshotRequest(route: "offline", observedAtMs: 0, request: "Check the count", observations: [])
        do {
            _ = try await source.snapshotOptions()
            XCTFail("No model is offered here")
        } catch SnapshotError.unsupported {}
        do {
            _ = try await source.snapshotContext(route: request.route, query: "Order", limit: 1)
            XCTFail("The source has no history lookup")
        } catch SnapshotError.unsupported {}
        do {
            _ = try await source.assessSnapshot(request)
            XCTFail("The source cannot assess snapshots")
        } catch SnapshotError.unsupported {}
    }

    func testWithdrawnConsentDoesNotReachEitherFixture() async throws {
        var content = MemorySource.Content()
        content.session = .signedIn(Person(id: "ada", name: "Ada", workspace: "Studio"))
        content.snapshotRoute = SnapshotOptions(route: "here", model: "One", destination: "https://model.example", vision: false)
        content.relatedActivity = { _, _ in XCTFail("An unapproved search ran"); return [] }
        content.reviewSnapshot = { _ in XCTFail("An unapproved assessment ran"); throw SnapshotError.invalidRequest }
        let source: any AssistantSource = MemorySource(content)
        let request = SnapshotRequest(route: "here", observedAtMs: 0, request: "Check the count", observations: [])
        do {
            _ = try await source.snapshotContext(route: "here", query: "Order", limit: 1, validating: { false })
            XCTFail("A withdrawn search was accepted")
        } catch SnapshotError.sourcesChanged {}
        do {
            _ = try await source.assessSnapshot(request, validating: { false })
            XCTFail("A withdrawn source was accepted")
        } catch SnapshotError.sourcesChanged {}
    }

    func testPrivateFieldsStayOutOfDescriptionsAndMirrors() async throws {
        let marker = "private-sentinel"
        let observation = SnapshotObservation(id: "note", kind: "pasted", label: marker, text: marker)
        let image = SnapshotImage(id: "crop", jpeg: marker, width: 1, height: 1, originalWidth: 1, originalHeight: 1,
                                  x: 0, y: 0, cropWidth: 1, cropHeight: 1)
        let request = SnapshotRequest(route: marker, observedAtMs: 0, request: marker, observations: [observation], image: image)
        let goal = SnapshotGoal(goal: marker, gap: marker, evidence: ["note"])
        let next = SnapshotNextStep(kind: "prepare", summary: marker, target: "crop", check: marker, draft: marker)
        let result = SnapshotAssessment(state: marker, evidence: ["crop"], goals: [goal], missing: marker, next: next, usedImage: true)
        let values: [any SnapshotValue] = [observation, image, request, goal, next, result]
        var diagnostics = ""
        dump(values, to: &diagnostics)
        XCTAssertFalse(diagnostics.contains(marker))
        XCTAssertFalse(String(describing: values).contains(marker))
        XCTAssertFalse(String(reflecting: values).contains(marker))
        XCTAssertTrue(values.allSatisfy { Mirror(reflecting: $0).children.isEmpty })
    }
}
