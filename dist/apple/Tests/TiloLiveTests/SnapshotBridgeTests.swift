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
    private let note = SnapshotObservation(id: "selection", kind: "window", label: "Receipt",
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
        const operation = argument.lookup && JSON.parse(argument.lookup).operation;
        const checked = operation && operation !== 'recent' ? (window.checked ?? {state:'current'}) : {observations: rows};
        const value = action === 'snapshot-options' ? window.options : action === 'snapshot-context' ? checked : review;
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
            "observations": [["id": "selection", "kind": "window", "label": "Receipt",
                               "text": "Delivery to Åland\nOne crate", "partial": true]]
        ])
    }

    func testOnlyReopenableSourcesCanBeOfferedForARead() async throws {
        var input = request
        for kind in ["pasted", "resource"] {
            input.observations[0].kind = kind
            await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(input) }
        }
        input.observations[0].id = "r_receipt"
        try await run("review.evidence = review.goals[0].evidence = [review.next.target = 'r_receipt']")
        input.observations[0].reference = "record:so.example.ledger:@tilo:package-primary"
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(input) }
        input.observations[0].reference = "record:so.example.ledger:root-b7/entry"
        let suggested = try await source.assessSnapshot(input)
        XCTAssertEqual(suggested.next.target, "r_receipt")
        input.observations[0].kind = "window"
        input.observations[0].id = "image_text"
        try await run("review.evidence = review.goals[0].evidence = [review.next.target = 'image_text']")
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(input) }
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

    func testRecentWorkHasNoWindowAndReviewNeverAcceptsAnUnrequestedAuthority() async throws {
        let recent = SnapshotReview(route: route, operation: .recent)
        let result = try await source.inspectSnapshot(recent, validating: { true })
        guard case .recent(let items) = result else { return XCTFail("No recent items") }
        let read = SnapshotReview(route: route, operation: .verify, observations: items)
        let checked = try await source.inspectSnapshot(read, validating: { true })
        XCTAssertEqual(checked, .current)
        let recorded = try await calls()
        let requests = recorded.compactMap { $0["argument"]?["lookup"]?.string.flatMap { JSON(text: $0) } }
        XCTAssertEqual(requests, [try JSON.encode(recent), try JSON.encode(read)])
        XCTAssertEqual(requests.first, ["route":.string(route), "operation":"recent", "observations":[]])
        try await run("window.checked = {state:'current',agent:'unrequested'}")
        await rejected(.invalidResponse) { _ = try await self.source.inspectSnapshot(read, validating: { true }) }
        try await run("window.checked = {state:'current',invoke:'private-sentinel'}")
        await rejected(.invalidResponse) { _ = try await self.source.inspectSnapshot(read, validating: { true }) }
        await rejected(.sourcesChanged) { _ = try await self.source.inspectSnapshot(read, validating: { false }) }
        await rejected(.invalidRequest) {
            _ = try await self.source.inspectSnapshot(.init(route: self.route, operation: .watch, observations: items),
                                                       validating: { true })
        }
        let all = try await calls()
        XCTAssertEqual(all.filter { $0["argument"]?["lookup"] != nil }.count, 4)
        XCTAssertFalse(all.contains { $0["target"]?["address"]?["action"] == "assess" })
    }

    /// An independent device-side ledger. Responses may be lost, stale or
    /// misdirected. The test checks the writes and the final record itself.
    private func startTasks() async throws {
        try await run(#"""
        window.checked = {state:'current', agent:'scout'};
        window.writes = [];
        window.task = null;
        const invoke = device.invoke.bind(device);
        device.invoke = async (target, args, options) => {
          if (target.provider !== 'so.tilo.tasks') return invoke(target, args, options);
          const {action, resource} = target.address;
          const ok = value => ({invocation:options.invocation, state:'succeeded', output:{value}});
          if (action === 'recent_assignments') {
            return ok(JSON.stringify(task ? [{task:task.task, source:task.source, revision:task.revision,
                                               anchor:task.anchor, state:task.state}] : []));
          }
          if (action === 'submit_assignment' && resource === 'tl:so.tilo.tasks') {
            writes.push({action, args, invocation:options.invocation});
            window.task = {task:'root-tasks/i6',source:args.source,revision:args.revision,anchor:args.anchor,
                           limit_ms:args.seconds * 1000,
                           worker:{actor:{member:args.who}}, generation:'g1', state:'offered', independent:args.independent};
            if (window.loseReceipt) return {state:'unknown', invocation:options.invocation};
            return ok({app:target.provider, kind:'tl.so.tilo.tasks.Task', id:task.task});
          }
          if (!task || resource !== 'tl:so.tilo.tasks:' + task.task) throw Error('wrong task');
          if (action === 'assignment_status') return ok(JSON.stringify(task));
          if (!['answer_assignment', 'continue_assignment'].includes(action)) throw Error('unexpected write');
          writes.push({action, args, invocation:options.invocation});
          if (args.generation !== task.generation || args.run !== task.run) throw Error('stale attempt');
          task.generation += '1'; task.state = 'offered'; task.question = task.finding = task.run = null;
          return ok(null);
        };
        """#)
    }

    func testTaskWriteIsBoundedAndAnUncertainReceiptIsFoundWithoutSubmittingTwice() async throws {
        try await startTasks()
        try await run("window.loseReceipt = true")
        let submission = SnapshotAssignment(agent: "scout", goal: "Check the count", brief: "Two dimensions remain.")
        let item = SnapshotObservation(id: "h_a", kind: "resource", label: "Private", text: "private-sentinel",
                                       reference: "tl:example.solver:root-eq/i2")
        let action = SnapshotTask.Action.submit(submission, history: [item])
        await rejected(.unconfirmedTask) {
            _ = try await self.source.snapshotTask(action, route: self.route, validating: { true })
        }
        let result = try await source.snapshotTask(action, route: route, validating: { true })
        XCTAssertEqual(result.id, "root-tasks/i6")
        XCTAssertNil(result.reply)
        let raw = try await run("return JSON.stringify(writes)")
        XCTAssertFalse(raw.contains("private-sentinel"))
        XCTAssertFalse(raw.contains("root-eq"))
        let writes = try XCTUnwrap(JSON(text: raw)?.array)
        XCTAssertEqual(writes.count, 1)
        XCTAssertEqual(writes.first?["invocation"], .string(submission.id.uuidString.lowercased()))
        XCTAssertEqual(writes.first?["args"]?["seconds"], 90)
        XCTAssertEqual(writes.first?["args"]?["independent"], true)
        XCTAssertEqual(writes.first?["args"]?["snapshot"], .string(submission.brief))
        try await run("task.limit_ms = null")
        await rejected(.unconfirmedTask) {
            _ = try await self.source.snapshotTask(action, route: self.route, validating: { true })
        }
        try await run("task.limit_ms = 90000; task.worker.actor.member.agent.person = 'different-person'")
        await rejected(.unconfirmedTask) {
            _ = try await self.source.snapshotTask(action, route: self.route, validating: { true })
        }
    }

    func testReplyCanResumeOnlyTheQuestionAndWorkerAttemptActuallyReviewed() async throws {
        try await startTasks()
        let submission = SnapshotAssignment(agent: "scout", goal: "Compare", brief: "Check both results.")
        let task = try await source.snapshotTask(.submit(submission, history: []), route: route, validating: { true })
        try await run("Object.assign(task, {state:'needs_answer', run:'one', question:'Which version?'})")
        let question = try await source.snapshotTask(.status(id: task.id), route: route, validating: { true })
        XCTAssertEqual(question.reply, .answer)
        try await run("task.run = 'two'")
        await rejected(.sourcesChanged) {
            _ = try await self.source.snapshotTask(.reply(question, text: "Latest"), route: self.route, validating: { true })
        }
        try await run("task.independent = false")
        let changed = try await source.snapshotTask(.status(id: task.id), route: route, validating: { true })
        XCTAssertNil(changed.reply)
        try await run("task.independent = true")
        let fresh = try await source.snapshotTask(.status(id: task.id), route: route, validating: { true })
        let offered = try await source.snapshotTask(.reply(fresh, text: "Latest"), route: route, validating: { true })
        XCTAssertEqual(offered.id, task.id)
        XCTAssertNil(offered.reply)
        try await run("Object.assign(task, {state:'in_review',run:'three',finding:'Version 3 has two results.'})")
        let finding = try await source.snapshotTask(.status(id: task.id), route: route, validating: { true })
        XCTAssertEqual(finding.reply, .revise)
        _ = try await source.snapshotTask(.reply(finding, text: "Include the difference."), route: route, validating: { true })
        let ledger = try await run("return JSON.stringify(writes)")
        let writes = try XCTUnwrap(JSON(text: ledger)?.array)
        XCTAssertEqual(writes.compactMap { $0["action"]?.string }, ["submit_assignment","answer_assignment","continue_assignment"])
        XCTAssertEqual(writes[1]["args"], ["run":"two","generation":"g1","answer":"Latest"])
        XCTAssertEqual(writes[2]["args"], ["run":"three","generation":"g11","instruction":"Include the difference."])
    }

    func testTaskDenialAndStaleHistoryNeverReachAWrite() async throws {
        try await startTasks()
        let item = SnapshotAssignment(agent: "scout", goal: "Check", brief: "Only this.")
        for (result, refusal) in [("changed", SnapshotError.sourcesChanged), ("unavailable", .denied)] {
            try await run("window.checked = {state:'\(result)'}")
            await rejected(refusal) {
                _ = try await self.source.snapshotTask(.submit(item, history: []), route: self.route, validating: { true })
            }
        }
        await rejected(.sourcesChanged) {
            _ = try await self.source.snapshotTask(.submit(item, history: []), route: self.route, validating: { false })
        }
        let ledger = try await run("return JSON.stringify(writes)")
        XCTAssertEqual(ledger, "[]")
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

    func testTheReviewedQuestionIsSeparateFromTheAnswerAndCannotStartAQuestionLoop() async throws {
        var input = request
        input.question = "Which quantity do you mean?"
        await rejected(.invalidRequest) { _ = try await self.source.assessSnapshot(input) }
        input.request = "The second one"
        _ = try await source.assessSnapshot(input)
        let asked = try await calls()
        let body = try XCTUnwrap(asked.last?["argument"]?["snapshot"]?.string)
        let fields = try XCTUnwrap(JSON(text: body))
        XCTAssertEqual(fields["question"], "Which quantity do you mean?")
        XCTAssertEqual(fields["request"], "The second one")
        XCTAssertEqual(fields["observations"]?.array?.count, 1)
        try await run("""
            review.missing = 'Which quantity do you mean?';
            review.next = {kind:'ask', target:'', summary:'Ask again.', check:'Check the reply.'};
            """)
        await rejected(.invalidResponse) { _ = try await self.source.assessSnapshot(input) }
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
