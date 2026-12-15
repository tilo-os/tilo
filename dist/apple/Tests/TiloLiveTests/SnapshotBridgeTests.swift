#if os(macOS)
import AppKit
import AssistantCore
@testable import AssistantTilo
import ShellCore
@testable import TiloLive
import WebKit
import XCTest

/// The authenticated production bridge against a recording device. There is
/// no server, model, personal profile, window capture or saved conversation.
@MainActor
final class SnapshotBridgeTests: XCTestCase {
    private let suite = "so.tilo.assistant.snapshot.tests.\(UUID().uuidString)"
    private var source: TiloSource!
    private var approved = false
    private let route = String(repeating: "a", count: 64)
    private let note = SnapshotObservation(id: "selection", kind: "pasted", label: "Receipt",
                                           text: "Delivery to Åland\nOne crate", partial: true)
    private var request: SnapshotRequest {
        SnapshotRequest(route: route, observedAtMs: 1_798_000_000_000, request: "", observations: [note])
    }

    private static let page = #"""
    <!doctype html><html data-arrival="load"><title>Tilo</title><span id="status"></span><div id="semantics"></div>
    <script>
    window.calls = [];
    window.aborts = 0;
    window.options = {route: 'a'.repeat(64), model: 'research/one', destination: 'https://model.example:8443', vision: true};
    window.rows = [{id: 'h_order', kind: 'activity', label: 'Order', text: 'A second crate was added.',
                    atMs: 1797999999999, reference: 'order:7', partial: false}];
    window.review = {
      state: 'The receipt lists one crate.', evidence: ['selection'],
      goals: [{goal: 'Check the delivery', gap: 'Compare the latest order.', evidence: ['selection']}],
      missing: '', next: {kind: 'read', summary: 'Check the receipt', target: 'selection', check: 'Count the crates.'},
      usedImage: false
    };
    window.device = {
      person: 'ad'.repeat(32), workspace: 'studio', snapshotCancellation: true,
      async invoke(target, argument, options) {
        const action = target.address.action;
        if (!['snapshot-options', 'snapshot-context', 'assess'].includes(action)) {
          throw Object.assign(new Error('No such action is offered'), {code: 'unknown_action'});
        }
        calls.push({target, argument, cancellable: options?.signal instanceof AbortSignal, fields: Object.keys(options ?? {})});
        if (action === 'snapshot-options' && window.pauseOptions) {
          await new Promise(resolve => { window.releaseOptions = resolve; });
        }
        if (action === 'assess' && window.hold) await new Promise(resolve => {
          const timeout = setTimeout(resolve, 3000);
          options.signal.addEventListener('abort', () => { aborts++; clearTimeout(timeout); resolve(); }, {once: true});
        });
        if (window.move === action) device.workspace = 'other';
        if (window.refuse === action) return {state: 'failed', error: {code: window.code, message: 'private-sentinel'}};
        const value = action === 'snapshot-options' ? window.options : action === 'snapshot-context' ? {observations: rows} : review;
        return {state: 'succeeded', output: {value}};
      }
    };
    window.enter = () => {
      location.hash = '#/w/studio/so.tilo.chat';
      globalThis.tiloNativeHost.device(device);
      document.documentElement.dataset.arrival = 'done';
      document.documentElement.dataset.entry = 'open';
      globalThis.tiloMount = {
        semantics: document.getElementById('semantics'), state: () => ({workspaceName: 'Studio'}),
        actions: () => [{address: {resource: 'chain:messages', action: 'read'}, resource_kind: 'chat.messages',
                         params: [{name: 'cursor'}, {name: 'pageSize'}, {name: 'fields'}, {name: 'where'}]}],
        invokeAction: async resource => ({state: 'completed', output: {value: resource.startsWith('chat.workspace/people/')
          ? {name: 'Ada', id: device.person} : {kind: 'chat.messages', messages: []}}})
      };
    };
    </script></html>
    """#

    override func setUp() async throws {
        let site = "https://tilo.test"
        let engine = TiloEngine(settings: try ShellSettings(site: site), store: .keepsNothing)
        engine.loads = { _ in }
        source = TiloSource(engine: engine, mainChat: .conversation(id: "chat", name: "Chat"),
                            livesInOwn: false, defaults: try XCTUnwrap(UserDefaults(suiteName: suite)))
        engine.view.loadHTMLString(Self.page, baseURL: URL(string: "\(site)/app/"))
        try await until { (try? await self.run("return typeof window.enter")) == "function" }
        try await run("enter()")
        try await until {
            guard let person = self.source.person else { return false }
            return self.source.ownsSnapshot(person)
        }
    }

    override func tearDown() async throws {
        source = nil
        UserDefaults.standard.removePersistentDomain(forName: suite)
    }

    @discardableResult
    private func run(_ script: String) async throws -> String {
        try await source.engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page) as? String ?? ""
    }

    private func calls() async throws -> [JSON] {
        let text = try await run("return JSON.stringify(calls)")
        return try XCTUnwrap(JSON(text: text)?.array)
    }

    private func until(_ ready: @MainActor () async -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(12))
        while ContinuousClock.now < deadline {
            if await ready() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        XCTFail("The recording device did not reach the expected state")
        throw CancellationError()
    }

    private func rejected(_ expected: SnapshotError, _ perform: @MainActor () async throws -> Void,
                          file: StaticString = #filePath, line: UInt = #line) async {
        do {
            try await perform()
            XCTFail("An invalid request or response was accepted", file: file, line: line)
        } catch {
            XCTAssertEqual(error as? SnapshotError, expected, file: file, line: line)
            XCTAssertFalse(error.localizedDescription.contains("private-sentinel"), file: file, line: line)
            XCTAssertFalse(String(reflecting: error).contains("private-sentinel"), file: file, line: line)
        }
    }

    func testOnlyTheReviewedEvidenceAndExplicitSearchCrossThePersonBridge() async throws {
        let assistant: any AssistantSource = source
        let options = try await assistant.snapshotOptions()
        XCTAssertEqual(options, SnapshotOptions(route: route, model: "research/one", destination: "https://model.example:8443", vision: true))
        let history = try await assistant.snapshotContext(route: options.route, query: "Order", limit: 2)
        XCTAssertEqual(history, [SnapshotObservation(id: "h_order", kind: "activity", label: "Order",
                                                     text: "A second crate was added.", atMs: 1_797_999_999_999, reference: "order:7")])
        // The person omitted the lookup result before approving this assessment.
        let result = try await assistant.assessSnapshot(request)
        XCTAssertEqual(result.next.kind, "read")
        XCTAssertEqual(result.next.draft, "")
        XCTAssertEqual(result.goals.first?.evidence, ["selection"])
        let recorded = try await calls()
        XCTAssertEqual(recorded.compactMap { $0["target"]?["address"]?["action"]?.string },
                       ["snapshot-options", "snapshot-options", "snapshot-context", "snapshot-options", "assess"])
        guard recorded.count == 5 else { return XCTFail("Unexpected number of calls") }
        for call in recorded {
            XCTAssertEqual(call["target"]?["provider"], "tilo.initiative")
            XCTAssertEqual(call["target"]?["address"]?["resource"], "proposals")
            XCTAssertEqual(call["cancellable"], true)
            XCTAssertEqual(call["fields"], ["signal"])
        }
        for index in [0, 1, 3] { XCTAssertEqual(recorded[index]["argument"], .object([:])) }
        let lookup = try XCTUnwrap(recorded[2]["argument"]?["lookup"]?.string)
        XCTAssertEqual(recorded[2]["argument"], ["lookup": .string(lookup)])
        XCTAssertEqual(JSON(text: lookup), ["route": .string(route), "query": "Order", "limit": 2])
        let protected = try XCTUnwrap(recorded[4]["argument"]?["snapshot"]?.string)
        XCTAssertEqual(recorded[4]["argument"], ["snapshot": .string(protected)])
        XCTAssertEqual(JSON(text: protected), [
            "route": .string(route), "request": "", "observedAtMs": 1_798_000_000_000,
            "observations": [["id": "selection", "kind": "pasted", "label": "Receipt",
                               "text": "Delivery to Åland\nOne crate", "partial": true]]
        ])
    }

    func testPreflightRejectsChangedRouteUnsupportedHostAndUnknownPerson() async throws {
        let initial = try await source.snapshotOptions()
        try await run("window.options.route = 'b'.repeat(64)")
        await rejected(.routeChanged) { _ = try await self.source.assessSnapshot(self.request) }
        await rejected(.routeChanged) {
            _ = try await self.source.snapshotContext(route: initial.route, query: "Order", limit: 2)
        }
        try await run("window.options.destination = 'https://example.test/path?token=private-sentinel'")
        await rejected(.invalidResponse) { _ = try await self.source.snapshotOptions() }
        try await run("window.options.destination = 'https://model.example'; window.options.model = 'x\\u202Ey'")
        await rejected(.invalidResponse) { _ = try await self.source.snapshotOptions() }
        try await run("device.snapshotCancellation = false")
        await rejected(.unsupported) { _ = try await self.source.assessSnapshot(self.request) }
        try await run("device.snapshotCancellation = true; device.person = null")
        await rejected(.routeChanged) { _ = try await self.source.assessSnapshot(self.request) }
        let recorded = try await calls()
        XCTAssertEqual(recorded.count, 5)
        XCTAssertTrue(recorded.allSatisfy { $0["argument"] == .object([:]) })
    }

    func testRevokingConsentDuringPreflightPreventsBothPrivateDispatches() async throws {
        let assistant: any AssistantSource = source
        let approvedInput: SnapshotValidation = { [weak self] in self?.approved == true }
        try await run("window.pauseOptions = true")
        for lookup in [true, false] {
            approved = true
            let task = Task { @MainActor in
                if lookup {
                    _ = try await assistant.snapshotContext(route: self.route, query: "Order", limit: 2,
                                                            validating: approvedInput)
                } else {
                    _ = try await assistant.assessSnapshot(self.request, validating: approvedInput)
                }
            }
            defer { task.cancel() }
            try await until { (try? await self.run("return typeof window.releaseOptions")) == "function" }
            approved = false
            try await run("window.releaseOptions(); delete window.releaseOptions")
            await rejected(.sourcesChanged) { try await task.value }
        }
        let recorded = try await calls()
        XCTAssertEqual(recorded.compactMap { $0["target"]?["address"]?["action"]?.string },
                       ["snapshot-options", "snapshot-options"])
        XCTAssertTrue(recorded.allSatisfy { $0["argument"] == .object([:]) })
    }

    func testADescriptionCanStandAloneAndOnlyReviewedHistoryCanBeCited() async throws {
        var draft = request
        draft.request = "Check the count"
        draft.observations = []
        try await run("""
            review = {state: 'The count is unknown.', evidence: [], goals: [], missing: 'Which order?',
                      next: {kind: 'ask', summary: 'Identify the order.', target: '', check: 'One order is selected.'},
                      usedImage: false};
            """)
        let question = try await source.assessSnapshot(draft)
        XCTAssertEqual(question.missing, "Which order?")
        try await run("""
            review.state = 'The order has shipped.'; review.missing = '';
            review.next = {kind: 'done', summary: 'Shipped.', target: '', check: 'Confirm dispatch.'};
            """)
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(draft) }
        let items = try await source.snapshotContext(route: route, query: "Order", limit: 2)
        try await run("""
            review.evidence = ['h_order']; review.state = 'A crate was added.'; review.missing = '';
            review.next = {kind: 'read', summary: 'Check the change.', target: 'h_order', check: 'Count the crates.'};
            """)
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(draft) }
        draft.observations = items
        let checked = try await source.assessSnapshot(draft)
        XCTAssertEqual(checked.next.target, "h_order")
        let recorded = try await calls()
        let body = try XCTUnwrap(recorded.last?["argument"]?["snapshot"]?.string)
        XCTAssertEqual(JSON(text: body)?["observations"]?[0]?["reference"], "order:7")
        XCTAssertEqual(JSON(text: body)?["observations"]?[0]?["atMs"], 1_797_999_999_999)
    }

    func testAnImageOnlyAnswerMustUseAndCiteTheApprovedCrop() async throws {
        // Keep each colour wider than a JPEG chroma block and sample well inside it.
        let pixels = try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 32, pixelsHigh: 16, bitsPerSample: 8,
                                                   samplesPerPixel: 3, hasAlpha: false, isPlanar: false, colorSpaceName: .deviceRGB,
                                                   bytesPerRow: 96, bitsPerPixel: 24))
        let rgb = try XCTUnwrap(pixels.bitmapData)
        for y in 0..<pixels.pixelsHigh {
            for x in 0..<pixels.pixelsWide {
                let offset = y * pixels.bytesPerRow + x * 3
                rgb[offset] = x < 16 ? 255 : 0
                rgb[offset + 1] = 0
                rgb[offset + 2] = x < 16 ? 0 : 255
            }
        }
        let jpeg = try XCTUnwrap(pixels.representation(using: .jpeg, properties: [.compressionFactor: 0.95])).base64EncodedString()
        var crop = request
        crop.observations = []
        crop.image = SnapshotImage(id: "detail", jpeg: jpeg, width: 32, height: 16, originalWidth: 160, originalHeight: 128,
                                   x: 48, y: 16, cropWidth: 64, cropHeight: 32)
        try await run("""
            review.state = 'Red is to the left of blue.'; review.evidence = ['detail'];
            review.goals = [{goal: 'Check the order', gap: '', evidence: ['detail']}];
            review.next = {kind: 'done', summary: 'Swatches match.', target: '', check: 'Red precedes blue.'};
            review.usedImage = true;
            """)
        let answer = try await source.assessSnapshot(crop)
        XCTAssertTrue(answer.usedImage)
        let recorded = try await calls()
        let body = try XCTUnwrap(recorded.last?["argument"]?["snapshot"]?.string)
        let image = try XCTUnwrap(JSON(text: body)?["image"])
        XCTAssertEqual(image, [
            "id": "detail", "jpeg": .string(jpeg), "width": 32, "height": 16, "originalWidth": 160, "originalHeight": 128,
            "x": 48, "y": 16, "cropWidth": 64, "cropHeight": 32
        ])
        let encoded = try XCTUnwrap(image["jpeg"]?.string)
        let received = try XCTUnwrap(NSBitmapImageRep(data: try XCTUnwrap(Data(base64Encoded: encoded))))
        // Sample the decoded bytes directly. Converting through AppKit's display
        // colour space can tint a primary even when the JPEG is unchanged.
        guard received.pixelsWide == 32, received.pixelsHigh == 16,
              received.bitsPerSample == 8, (3...4).contains(received.samplesPerPixel),
              received.colorSpace.colorSpaceModel == .rgb else {
            return XCTFail("Expected the reviewed 32 × 16 RGB crop")
        }
        var left = [Int](repeating: 0, count: received.samplesPerPixel)
        var right = left
        received.getPixel(&left, atX: 8, y: 8)
        received.getPixel(&right, atX: 24, y: 8)
        XCTAssertGreaterThan(left[0], 204)
        XCTAssertLessThan(max(left[1], left[2]), 51)
        XCTAssertGreaterThan(right[2], 204)
        XCTAssertLessThan(max(right[0], right[1]), 51)
        try await run("review.evidence = []")
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(crop) }
        try await run("review.evidence = ['detail']; review.goals[0].evidence = []")
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(crop) }
        try await run("review.goals[0].evidence = ['detail']; review.usedImage = false")
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(crop) }
        try await run("window.options.vision = false")
        await rejected(.visionUnavailable) { _ = try await self.source.assessSnapshot(crop) }
        crop.image?.x = Int.max
        await rejected(.invalidImage) { _ = try await self.source.assessSnapshot(crop) }
        let attempts = try await calls()
        XCTAssertEqual(attempts.filter { $0["target"]?["address"]?["action"] == "assess" }.count, 4)
    }

    func testInputAndHistoryBoundsRejectInvalidEvidenceWithoutAnAssessment() async throws {
        var invalid = request
        invalid.observations = [note, note]
        await rejected(.invalidRequest) { _ = try await self.source.assessSnapshot(invalid) }
        invalid.observations = []
        await rejected(.invalidRequest) { _ = try await self.source.assessSnapshot(invalid) }
        invalid.request = String(repeating: "🙃", count: 1025)
        await rejected(.invalidRequest) { _ = try await self.source.assessSnapshot(invalid) }
        await rejected(.invalidRequest) {
            _ = try await self.source.snapshotContext(route: self.route, query: String(repeating: "é", count: 257), limit: 1)
        }
        let before = try await calls()
        XCTAssertTrue(before.isEmpty)
        try await run("rows[0].id = 'selection'")
        await rejected(.invalidResponse) { _ = try await self.source.snapshotContext(route: self.route, query: "Order", limit: 1) }
        try await run("rows[0].id = 'h_order'; rows[0].text = 'é'.repeat(2049)")
        await rejected(.invalidResponse) { _ = try await self.source.snapshotContext(route: self.route, query: "Order", limit: 1) }
        try await run("window.rows = []")
        let refreshed = try await source.snapshotContext(route: route, query: "Order", limit: 1)
        XCTAssertTrue(refreshed.isEmpty)
    }

    func testRejectsUnsupportedStepsInventedCitationsAndUnapprovedFields() async throws {
        try await run("window.good = JSON.stringify(review)")
        for mutation in [
            "review.evidence = ['h_order']", "review.goals[0].evidence = []", "review.evidence = ['selection','selection']",
            "review.goals[0].evidence = ['other']", "review.next.target = 'other'", "review.next.kind = 'send'",
            "review.next.arguments = {to:'other'}", "review.next.draft = 'not a preparation'",
            "review.next.kind = 'prepare'", "review.next.kind = 'prepare'; review.next.draft = '   '",
            "review.next.kind = 'prepare'; review.next.draft = 'é'.repeat(2049)", "review.next.summary = 'x\\u202Ey'",
            "review.goals = Array(4).fill(review.goals[0])", "review.usedImage = true"
        ] {
            try await run("window.review = JSON.parse(window.good); \(mutation)")
            await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(self.request) }
        }
        try await run("window.review = JSON.parse(window.good); review.next.kind = 'prepare'; review.next.draft = 'Count two crates.'")
        let prepared = try await source.assessSnapshot(request)
        XCTAssertEqual(prepared.next.draft, "Count two crates.")
        try await run("window.move = 'assess'")
        await rejected(.routeChanged) { _ = try await self.source.assessSnapshot(self.request) }
    }

    func testNoReplayOrLeakedRefusalAndNoUnprotectedInvocation() async throws {
        try await run("window.refuse = 'assess'; window.code = 'not_permitted'")
        await rejected(.denied) { _ = try await self.source.assessSnapshot(self.request) }
        try await run("window.code = 'sources_changed'")
        await rejected(.sourcesChanged) { _ = try await self.source.assessSnapshot(self.request) }
        do {
            _ = try await source.engine.ask(.initiative, "assess", of: "proposals", ["snapshot": "private-sentinel"])
            XCTFail("The unscoped call reached the person provider")
        } catch TiloEngine.Problem.refused(code: "unknown_action", reason: _) {}
        let recorded = try await calls()
        XCTAssertEqual(recorded.count, 4)
    }

    func testCancellationAbortsThePendingCallAndDropsItsLateAnswer() async throws {
        try await run("window.hold = true")
        let task = Task { try await self.source.assessSnapshot(self.request) }
        defer { task.cancel() }
        try await until { (try? await self.run("return calls.at(-1)?.target.address.action")) == "assess" }
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("A cancelled review returned an assessment")
        } catch is CancellationError {}
        try await until { (try? await self.run("return String(aborts)")) == "1" }
        let recorded = try await calls()
        XCTAssertEqual(recorded.count, 2)
    }
}
#endif
