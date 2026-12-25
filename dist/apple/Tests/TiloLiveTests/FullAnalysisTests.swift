#if os(macOS)
import ShellCore
@testable import TiloLive
import WebKit
import XCTest

/// Exercise the production document-start bridge with an in-memory device.
@MainActor
final class FullAnalysisTests: XCTestCase {
    private var engine: TiloEngine!
    private let owner = String(repeating: "a", count: 64)
    private let id = String(repeating: "b", count: 64)

    override func setUp() async throws {
        let site = "https://tilo.test"
        engine = TiloEngine(settings: try ShellSettings(site: site), store: .keepsNothing)
        engine.loads = { _ in }
        engine.view.loadHTMLString(Self.page, baseURL: URL(string: "\(site)/app/"))
        try await until { if case .open = self.engine.state { true } else { false } }
    }

    override func tearDown() async throws {
        engine.leave()
        engine = nil
    }

    private static let page = #"""
    <!doctype html><html data-arrival="done" data-entry="open"><span id="status"></span><div id="semantics"></div>
    <script>
      location.hash = '#/w/studio/so.tilo.chat';
      window.tiloMount = {semantics:document.getElementById('semantics')};
      window.offer = {state:'fullOffered',version:3,maxCalls:7,generation:'2',recordedAtMs:Date.now()-4000,offerId:'b'.repeat(64),expiresAtMs:Date.now()+60000,parts:3,
        approval:'learnFromSavedContextOnce',notesScope:'mixedSavedExcerpts',
        enabledSources:['calendar','notes'],model:'Example',destination:'Example provider',dayLimitMicros:1000000};
      window.value = offer;
      window.calls = [];
      const ids = new Set();
      window.device = {person:'a'.repeat(64),workspace:'studio',analysisFullVersion:3,
        status() { calls.push('unexpected observation'); },
        async invoke({provider,address:{action,resource}}, args, options) {
          calls.push(action);
          const invocation = options?.invocation;
          if (provider !== 'so.tilo.assistant' || resource !== 'assistant.context' ||
              !options?.strict || !/^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(invocation) ||
              ids.has(invocation)) throw Error('unexpected invocation');
          ids.add(invocation);
          if (action === 'status' && args == null) {
            const result = {invocation,state:'succeeded',output:{value:{devices:[],hasContext:false,
              lifeSummary:'',distillationPending:false,briefingReady:false,introHeld:false}},...window.override};
            window.lastStatus = invocation;
            return result;
          }
          if (args.version !== 3) throw Error('wrong version');
          if (action === 'analysis-offer') {
            if (Object.keys(args).length !== 1 && !(args.checkNoteOrigin === 'appleNotes' &&
                Object.keys(args).length === 2)) throw Error('unexpected offer fields');
          } else if (action !== 'analyze-once' || Object.keys(args).length !== 4 || args.offerId !== offer.offerId ||
              args.expiresAtMs !== offer.expiresAtMs || args.approval !== offer.approval) throw Error('unexpected request');
          if (window.delay) await new Promise(resolve => { window.release = resolve; });
          if (window.deny) throw Error('private-sentinel ' + offer.offerId);
          if (window.move) device.workspace = 'different';
          return {invocation,state:'succeeded',output:{value},...window.override};
        }
      };
      tiloNativeHost.device(device);
    </script></html>
    """#

    private func until(_ ready: @MainActor () async throws -> Bool) async throws {
        let deadline = ContinuousClock.now.advanced(by: .seconds(10))
        while ContinuousClock.now < deadline {
            if try await ready() { return }
            try await Task.sleep(for: .milliseconds(25))
        }
        throw TiloEngine.Problem.noAnswer
    }

    @discardableResult
    private func run(_ script: String) async throws -> String {
        try await engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page) as? String ?? ""
    }


    private func read() async throws -> FullAnalysisResult {
        try await engine.fullAnalysisOffer(person: owner, workspace: "studio")
    }

    private func offer() async throws -> FullAnalysisReview {
        guard case .offered(let review) = try await read() else { throw TiloEngine.Problem.noAnswer }
        XCTAssertFalse(String(reflecting: review).contains(id))
        return review
    }

    private func submit(_ review: FullAnalysisReview) async throws -> FullAnalysisResult {
        try await engine.learnOnce(review, person: owner, workspace: "studio")
    }

    private func rejected<T>(_ work: @MainActor () async throws -> T, line: UInt = #line) async {
        do {
            _ = try await work()
            XCTFail("Accepted an invalid request or answer", line: line)
        } catch {
            XCTAssertTrue(error is TiloEngine.Problem || error is CancellationError, line: line)
            XCTAssertFalse(String(reflecting: error).contains(id), line: line)
            XCTAssertFalse(error.localizedDescription.contains("private-sentinel"), line: line)
        }
    }

    func testExactVersionOwnerFreshPressAndDurableRead() async throws {
        let first = try await offer()
        let next = try await offer()
        await rejected { try await self.submit(first) }
        await rejected { try await self.engine.learnOnce(next, person: self.owner, workspace: "elsewhere") }
        try await run("value = {state:'learned',facts:12}")
        let learned = try await submit(next)
        XCTAssertEqual(learned, .learned(facts: 12))
        await rejected { try await self.submit(next) }
        let durable = try await read()
        XCTAssertEqual(durable, learned)
        try await run("value = offer")
        await rejected { try await self.read() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analysis-offer,analyze-once,analysis-offer,analysis-offer")
    }

    func testMixedPeersAndGenericRequestsNeverDispatch() async throws {
        await rejected { try await self.engine.ask(.assistant, "analysis-offer", of: "assistant.context", ["version": 3]) }
        await rejected { try await self.engine.ask(.assistant, "analyze-once", of: "assistant.context", ["version": 3]) }
        try await run("device.analysisOnceVersion=1; device.analysisCurrentVersion=2; delete device.analysisFullVersion")
        await rejected { try await self.read() }
        try await run("device.analysisFullVersion=4")
        await rejected { try await self.read() }
        try await run("device.analysisFullVersion=3; device.workspace='different'")
        await rejected { try await self.read() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "")
    }

    func testOnlyTheCurrentOriginCheckCanProveSupportAndItCannotArmLearning() async throws {
        func check() async -> TiloEngine.NoteOriginSupport? {
            await engine.noteOriginSupport(person: owner, workspace: "studio")
        }
        try await run("window.proof = {state:'noteOriginSupported',version:3,noteOrigin:'appleNotes'}")
        for invalid in ["{state:'held',reason:'unverifiedUpload'}", "{state:'held',reason:'spendLimitRequired'}",
                        "offer", "{state:'consumed'}", "{state:'learned',facts:3}", "{state:'notStarted',reason:'changed'}",
                        "{...proof,version:2}", "{...proof,noteOrigin:null}", "{...proof,noteOrigin:'mixedSavedExcerpts'}",
                        "{...proof,version:undefined}", "{...proof,reason:'changed'}"] {
            try await run("value = " + invalid)
            let result = await check()
            XCTAssertNil(result, invalid)
            XCTAssertNil(engine.fullAnalysis.offer)
            XCTAssertFalse(engine.fullAnalysis.submitted)
        }
        try await run("value = proof; window.override = {invocation:'stale'}")
        let stale = await check()
        XCTAssertNil(stale)
        try await run("window.override = {}; window.delay = true")
        let pending = Task { await check() }
        try await until { try await self.run("return typeof window.release") == "function" }
        engine.discardFullAnalysis()
        try await run("window.delay = false; window.release()")
        let discarded = await pending.value
        XCTAssertNil(discarded)
        let current = await check()
        XCTAssertNotNil(current)
        await rejected { try await self.read() }
        try await run("value = offer")
        let review = try await offer()
        let blocked = await check()
        XCTAssertNil(blocked)
        try await run("value = proof")
        await rejected { try await self.submit(review) }
        XCTAssertTrue(engine.fullAnalysis.submitted)
        let spent = await check()
        XCTAssertNotNil(spent)
        XCTAssertTrue(engine.fullAnalysis.submitted)
        await rejected { try await self.submit(review) }
    }

    func testOwnerBriefingUsesFreshStrictReadsAndNeverDowngrades() async throws {
        func status() async throws -> DeviceContextStatusDTO {
            try await engine.deviceContextStatus(person: owner, workspace: "studio")
        }
        let current = try await status()
        XCTAssertTrue(current.hasStatusFields)
        let review = try await offer()
        _ = try await status()
        try await run("value = {state:'learned',facts:2}")
        _ = try await submit(review)
        for override in ["{invocation:lastStatus}", "{state:'accepted'}", "{error:{code:'denied'}}"] {
            try await run("window.override = " + override)
            await rejected { try await status() }
        }
        try await run("window.override = {}; delete device.analysisFullVersion")
        await rejected { try await status() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "status,analysis-offer,status,analyze-once,status,status,status")
    }

    func testStrictBriefingRejectsDecisionsWithoutClosingOrdinaryStatusToExtensions() async throws {
        let review = try await offer()
        try await run("value = {state:'consumed'}")
        _ = try await submit(review)
        try await run("""
            window.ready = {devices:[{deviceId:'studio',presentSources:['notes'],contentHash:'v4',distilledHash:'v4',
              distillationPending:false,distilledFactsCount:5}],hasContext:true,lifeSummary:'Print exhibition',
              distillationPending:false,briefingReady:true,introHeld:false,details:{state:'ready',facts:5}};
            window.override = {output:{value:ready}}
            """)
        let current = try await engine.deviceContextStatus(person: owner, workspace: "studio")
        XCTAssertTrue(current.briefingReady)
        for decision in ["state:'notStarted',reason:'changed'", "state:'notStarted'", "state:null",
                         "state:'learned',facts:5", "state:'held',reason:'paused'", "state:'consumed'",
                         "reason:'changed'", "facts:5", "offerId:offer.offerId", "approval:null",
                         "notesScope:'mixedSavedExcerpts'", "maxCalls:7", "dayLimitMicros:'unmetered'"] {
            try await run("window.override = {output:{value:{...ready," + decision + "}}}")
            await rejected { try await self.engine.deviceContextStatus(person: self.owner, workspace: "studio") }
        }
        try await run("window.override = {}; value = offer")
        await rejected { try await self.read() }
        try await run("device.invoke = async () => ({state:'succeeded',output:{value:{...ready,state:'ready'}}})")
        let ordinary = try await engine.deviceContextStatus()
        XCTAssertEqual(ordinary, current)
    }

    func testChangedScopeAndRetryRequireTheirOwnReview() async throws {
        try await run("delete offer.notesScope; offer.enabledSources = ['calendar']")
        let calendar = try await offer()
        XCTAssertFalse(calendar.retryFailedProfile)
        try await run("""
            offer.offerId = 'c'.repeat(64); offer.approval = 'retryFailedSavedContextOnce'
            offer.enabledSources.push('notes'); offer.notesScope = 'mixedSavedExcerpts'
            """)
        let retry = try await offer()
        XCTAssertTrue(retry.retryFailedProfile)
        XCTAssertEqual(retry.enabledSources, ["calendar", "notes"])
        await rejected { try await self.submit(calendar) }
        try await run("value = {state:'learned',facts:2}")
        let result = try await submit(retry)
        XCTAssertEqual(result, .learned(facts: 2))
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analysis-offer,analyze-once")
    }

    func testRemovingALimitNeedsANewOfferAndExplicitUnmeteredChoice() async throws {
        let capped = try await offer()
        XCTAssertEqual(capped.limit, .daily(micros: 1_000_000))
        try await run("""
            offer.offerId = 'c'.repeat(64); offer.dayLimitMicros = 'unmetered'
            offer.approval = 'learnFromSavedContextOnceUnmetered'
            """)
        let current = try await offer()
        XCTAssertEqual(current.limit, .unmetered)
        XCTAssertFalse(current.retryFailedProfile)
        await rejected { try await self.submit(capped) }
        try await run("value = {state:'notStarted',reason:'changed'}")
        let denied = try await submit(current)
        XCTAssertEqual(denied, .notStarted(.changed))
        try await run("""
            offer.offerId = 'd'.repeat(64); offer.approval = 'retryFailedSavedContextOnceUnmetered'
            delete offer.notesScope; offer.enabledSources = ['calendar']; value = offer
            """)
        let retry = try await offer()
        XCTAssertEqual(retry.limit, .unmetered)
        XCTAssertTrue(retry.retryFailedProfile)
        await rejected { try await self.submit(current) }
        try await run("value = {state:'learned',facts:3}")
        let result = try await submit(retry)
        XCTAssertEqual(result, .learned(facts: 3))
        await rejected { try await self.submit(retry) }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analysis-offer,analyze-once,analysis-offer,analyze-once")
    }

    func testNeitherIntentCanSupplyMissingOrContradictoryTerms() async throws {
        let old = try await offer()
        for intent in ["learnFromSavedContextOnce", "retryFailedSavedContextOnce"] {
            for amount in ["undefined", "null", "0", "-1", "1.5", "true", "''", "'0'", "'1'", "'unmetered '",
                           "'UNMETERED'", "Number.MAX_SAFE_INTEGER+1"] {
                for suffix in ["", "Unmetered"] {
                    try await run("value = {...offer,approval:'\(intent)\(suffix)',dayLimitMicros:\(amount)}")
                    await rejected { try await self.read() }
                }
            }
            try await run("value = {...offer,approval:'\(intent)',dayLimitMicros:'unmetered'}")
            await rejected { try await self.read() }
            try await run("value = {...offer,approval:'\(intent)Unmetered'}")
            await rejected { try await self.read() }
        }
        try await run("offer.dayLimitMicros = 'unmetered'; offer.approval = 'learnFromSavedContextOnceUnmetered'")
        for change in ["approval:null", "approval:undefined", "notesScope:undefined", "maxCalls:6",
                       "dayLimitMicros:{unmetered:true}", "expiresAtMs:Date.now()-1", "otherLimit:42"] {
            try await run("value = {...offer,\(change)}")
            await rejected { try await self.read() }
        }
        XCTAssertNil(engine.fullAnalysis.offer)
        await rejected { try await self.submit(old) }
        let writes = try await run("return calls.filter(a => a !== 'analysis-offer').join(',')")
        XCTAssertEqual(writes, "")
    }

    func testStrictReceiptAndReplyVariants() async throws {
        for invalid in [
            "{...offer,version:2}", "{...offer,state:'currentOffered'}", "{...offer,parts:0}",
            "{...offer,approval:undefined}", "{...offer,approval:null}", "{...offer,approval:'retry'}",
            "{...offer,approval:'learnFromCurrentSavedVersionOnce'}", "{...offer,approval:'retryFailedProfileOnce'}",
            "{...offer,maxCalls:6,approval:undefined,notesScope:undefined}",
            "{...offer,maxCalls:6,approval:'retryFailedProfileOnce',notesScope:undefined}",
            "{...offer,maxCalls:6}", "{...offer,maxCalls:8}", "{...offer,maxCalls:undefined}",
            "{...offer,notesScope:null}", "{...offer,notesScope:undefined}", "{...offer,notesScope:'appleNotes'}",
            "{...offer,enabledSources:['calendar']}", "{...offer,enabledSources:['calendar'],notesScope:null}",
            "{...offer,approval:'retryFailedSavedContextOnce',notesScope:undefined}",
            "{...offer,dayLimitMicros:0}",
            "{...offer,dayLimitMicros:Number.MAX_SAFE_INTEGER+1}", "{...offer,generation:'02'}",
            "{...offer,recordedAtMs:0}", "{...offer,expiresAtMs:Date.now()-1}",
            "{...offer,enabledSources:['notes','notes']}", "{...offer,destination:offer.offerId}",
            "{state:'ready',summary:'previous'}", "{state:'learned',facts:0}",
            "{state:'learned',facts:0.7}", "{state:'learned',facts:1,summary:'extra'}",
            "{state:'learned',facts:Number.MAX_SAFE_INTEGER+1}", "{state:'consumed',facts:1}",
            "{state:'notStarted',reason:'changed'}", "{state:'held',reason:'invented'}",
            "{state:'held'}", "{state:'held',reason:null}", "{state:'held',reason:'paused',facts:1}",
            "{state:'held',reason:'budget',detail:'private-sentinel'}", "{state:'consumed',reason:'paused'}",
            "{state:'learned',facts:4294967296}", "{...offer,offerId:'short'}",
        ] {
            try await run("value = " + invalid)
            await rejected { try await self.read() }
        }
        for override in ["{state:'accepted'}", "{state:'failed'}", "{invocation:'different'}", "{error:{code:'denied'}}"] {
            try await run("value = offer; window.override = " + override)
            await rejected { try await self.read() }
        }
        try await run("window.override = {}; value = {state:'held',reason:'unverifiedUpload'}")
        let held = try await read()
        XCTAssertEqual(held, .held(.unverifiedUpload))
        try await run("value = {state:'consumed'}")
        let consumed = try await read()
        XCTAssertEqual(consumed, .consumed)
    }

    func testAlreadyAttemptedIsAHoldThatCannotArmAnotherApproval() async throws {
        let earlier = try await offer()
        try await run("value = {state:'held',reason:'alreadyAttempted'}")
        let result = try await read()
        XCTAssertEqual(result, .held(.alreadyAttempted))
        try await run("value = offer")
        await rejected { try await self.submit(earlier) }
        await rejected { try await self.read() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analysis-offer,analysis-offer")
    }

    func testInterruptionNeverResendsOrArmsAnotherOffer() async throws {
        let review = try await offer()
        try await run("window.delay = true; value = {state:'learned',facts:8}")
        let pending = Task { try await self.submit(review) }
        try await until { try await self.run("return typeof window.release") == "function" }
        pending.cancel()
        await rejected { try await pending.value }
        try await run("window.delay = false; window.release(); value = offer")
        await rejected { try await self.submit(review) }
        await rejected { try await self.read() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analyze-once,analysis-offer")
    }

    func testOnlyAProvedPreclaimRefusalAllowsAnotherChoice() async throws {
        let denied = try await offer()
        try await run("value = {state:'notStarted',reason:'changed'}")
        let outcome = try await submit(denied)
        XCTAssertEqual(outcome, .notStarted(.changed))
        await rejected { try await self.submit(denied) }
        try await run("offer.offerId = 'c'.repeat(64); value = offer")
        let fresh = try await offer()
        await rejected { try await self.submit(denied) }
        try await run("value = {state:'notStarted',reason:'alreadyAttempted'}")
        await rejected { try await self.submit(fresh) }
        try await run("value = offer")
        await rejected { try await self.read() }
        let calls = try await run("return calls.join(',')")
        XCTAssertEqual(calls, "analysis-offer,analyze-once,analysis-offer,analyze-once,analysis-offer")
    }

    func testDifferentDeviceAfterSuspensionCannotSupplyReceipt() async throws {
        let review = try await offer()
        try await run("window.move = true; value = {state:'learned',facts:10}")
        await rejected { try await self.submit(review) }
        try await run("device.workspace = 'studio'; window.move = false")
        await rejected { try await self.submit(review) }
    }
}
#endif
