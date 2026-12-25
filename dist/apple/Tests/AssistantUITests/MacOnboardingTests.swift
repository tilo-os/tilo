#if os(macOS)
import AppKit
import AssistantCore
@testable import AssistantMacContext
@testable import AssistantTilo
@testable import AssistantUI
import ShellCore
import SwiftUI
@testable import TiloLive
import WebKit
import XCTest

/// A new owner, the real Mac window and desktop prompt, and a disposable WebKit
/// page. Only the server records and this device's own preferences survive restart.
@MainActor
final class MacOnboardingTests: XCTestCase {
    private let suite = "assistant.setup." + UUID().uuidString
    private let snapshot = cacheOfTheCheck()

    override func tearDown() async throws {
        snapshot.forget()
        UserDefaults.standard.removePersistentDomain(forName: suite)
    }

    @MainActor private final class Visit {
        let engine: TiloEngine
        let source: TiloSource
        let model: AssistantModel
        let window: HeldWindow
        let drive: Drive

        init(defaults: UserDefaults, snapshot: SnapshotCache, records: String) throws {
            let site = "https://tilo.test"
            let engine = TiloEngine(settings: try ShellSettings(site: site), store: .keepsNothing)
            self.engine = engine
            engine.loads = { _ in }
            source = TiloSource(engine: engine, mainChat: .assistant, livesInOwn: true, defaults: defaults)
            source.macContextCoordinator = MacContextCoordinator(engine: engine, defaults: defaults) { _ in }
            model = AssistantModel(source: source, snapshots: snapshot)
            model.start()
            window = HeldWindow.make(NSRect(x: 0, y: 0, width: 1180, height: 900), [.borderless])
            drive = Drive(window)
            let host = NSHostingView(rootView: AssistantRoot(model: model) { MacWindow() })
            host.sizingOptions = []
            window.contentView = host
            engine.view.loadHTMLString("""
                <!doctype html><html data-arrival="done" data-entry="open">
                <span id="status"></span><div id="semantics"></div>
                <script>
                window.records = \(records);
                \(MacOnboardingTests.page)
                </script></html>
                """, baseURL: URL(string: site + "/app/"))
        }

        func close() {
            window.contentView = nil
            window.close()
            source.macContextCoordinator?.suspend()
            engine.leave()
        }

        @discardableResult func run(_ script: String) async throws -> String {
            try await engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page) as? String ?? ""
        }

        func assertWrites(_ expected: [String], file: StaticString = #filePath, line: UInt = #line) async throws {
            let writes = try await run("return writes.join(',')")
            XCTAssertEqual(writes, expected.joined(separator: ","), file: file, line: line)
        }

        func chooseModel() async throws {
            let label = "Cedar, Example"
            await drive.until("the new owner's model") { self.drive.has(label, role: "AXButton") }
            try await assertWrites(["create-agent"])
            drive.press(label, role: "AXButton")
            await drive.until("the Mac step") { self.model.needsMacContextSetup && self.model.day?.intro == .notStarted }
            try await assertWrites(["create-agent", "set-assignments"])
        }

        func finish() async throws {
            let finish = AssistantWords.setupFinish.said
            await drive.until("Personalize with Finish") { self.drive.has(finish, role: "AXButton") }
            XCTAssertEqual(model.setupStepIndex, 4)
            XCTAssertTrue(model.isInSetupProcess)
            drive.press(finish, role: "AXButton")
            await drive.until("completed introduction") { self.model.day?.intro == .done && !self.model.showsSetupFunnel }
        }

        func askFromDesktop() async throws {
            let layer = DesktopLayer(model: model)
            var redirects = 0
            layer.openAssistant = { redirects += 1 }
            layer.begin(.ask, target: nil)
            let rect = NSRect(x: 0, y: 0, width: 720, height: 735)
            let panel = HeldWindow.make(rect, [.borderless])
            defer { layer.dismiss(); panel.contentView = nil; panel.close() }
            let host = NSHostingView(rootView: layer.surface(maximum: rect.size) { _ in }
                .frame(width: rect.width, height: rect.height))
            panel.contentView = host
            let prompt = Drive(panel)
            func editor(_ root: NSView) -> FieldTextView? {
                if let field = root as? FieldTextView { return field }
                for child in root.subviews { if let field = editor(child) { return field } }
                return nil
            }
            await prompt.until("the desktop prompt") { editor(host) != nil }
            XCTAssertFalse(layer.setupRequired)
            XCTAssertFalse(prompt.shows("Finish setting up Tilo to send messages."))
            XCTAssertTrue(panel.makeFirstResponder(try XCTUnwrap(editor(host))))
            prompt.type("What is on my print schedule?")
            await prompt.settle()
            prompt.key("\r", code: 36)
            await prompt.until("the real Main send") { layer.page == .conversation(.main) && self.model.drafts[.main] == nil }
            await prompt.settle()
            XCTAssertEqual(redirects, 0)
            let sent = try await run("return JSON.stringify(sent.map(({to,attached,text}) => [to.map(t => [t.kind,t.id]),attached,text]))")
            XCTAssertEqual(sent, #"[[[["agent","assistant"]],[],"What is on my print schedule?"]]"#)
        }
    }

    private func open(_ records: String) throws -> Visit {
        try Visit(defaults: XCTUnwrap(UserDefaults(suiteName: suite)), snapshot: snapshot, records: records)
    }

    func testMatchedBriefingFinishesFromDefaultDayAndReopensInDesktop() async throws {
        let visit = try open("{held:true}")
        let records: String
        do {
            defer { visit.close() }
            try await visit.chooseModel()
            let next = AssistantWords.setupMacContinue.said
            await visit.drive.until("matched briefing") { visit.drive.has(next, role: "AXButton") }
            visit.drive.press(next, role: "AXButton")
            await visit.drive.until("final step without a generated introduction") { visit.model.isInSetupProcess }
            try await visit.assertWrites(["create-agent", "set-assignments", "distill"])
            try await visit.finish()
            try await visit.assertWrites(["create-agent", "set-assignments", "distill", "finish-intro"])
            records = try await visit.run("return JSON.stringify(records)")
        }
        try await checkRestart(records)
    }

    func testPreFeatureHoldOnlyChecksStatusAndCannotAdvanceOnAnOlderSummary() async throws {
        let visit = try open("{held:false,stopped:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        let check = AssistantWords.checkAssistant.said
        await visit.drive.until("stopped with no authorized retry") {
            visit.drive.has(check, role: "AXButton") && visit.drive.shows(AssistantWords.macFailedTitle.said)
        }
        let count = try await visit.run("return String(reads)")
        visit.drive.press(check, role: "AXButton")
        await visit.drive.settle()
        let next = try await visit.run("return String(reads)")
        XCTAssertGreaterThan(try XCTUnwrap(Int(next)), try XCTUnwrap(Int(count)))
        for action in [AssistantWords.tryAgain, .setupMacContinue, .setupSkipForNow, .setupFinish, .setupMacScanAndContinue] {
            XCTAssertFalse(visit.drive.has(action.said, role: "AXButton"))
        }
        XCTAssertFalse(visit.model.macContext.hasCompletedOnboardingStep)
        XCTAssertTrue(DesktopLayer(model: visit.model).setupRequired)
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testWritingIntroductionContinuesPollingAfterReviewWatermarkAdvances() async throws {
        let visit = try open("{held:false,writing:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        let next = AssistantWords.setupMacContinue.said
        await visit.drive.until("writing the introduction") { visit.model.macContext.isAnalyzing }
        XCTAssertFalse(visit.model.macContext.allowsLocalContext)
        XCTAssertFalse(visit.drive.has(next, role: "AXButton"))
        try await visit.run("records.writing = false")
        await visit.drive.until("ready through passive polling") { visit.drive.has(next, role: "AXButton") }
        try await visit.assertWrites(["create-agent", "set-assignments"])
        try await visit.run("records.stopped = true")
        visit.drive.press(next, role: "AXButton")
        await visit.drive.until("review changed before Continue") { visit.model.macContext.analysisFailed }
        XCTAssertTrue(visit.model.needsMacContextSetup)
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testMissingFinishReceiptKeepsPersonalizationOpenUntilAnotherPress() async throws {
        let visit = try open("{held:false,partial:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        let next = AssistantWords.setupMacContinue.said, finish = AssistantWords.setupFinish.said
        await visit.drive.until("released briefing") { visit.drive.has(next, role: "AXButton") }
        visit.drive.press(next, role: "AXButton")
        await visit.drive.until("last step") { visit.drive.has(finish, role: "AXButton") }
        visit.drive.press(finish, role: "AXButton")
        await visit.drive.until("unconfirmed finish") { visit.model.problem != nil }
        XCTAssertEqual(visit.model.day?.intro, .notStarted)
        XCTAssertTrue(visit.model.isInSetupProcess)
        try await visit.assertWrites(["create-agent", "set-assignments", "finish-intro"])
        try await visit.run("records.partial = false")
        try await visit.finish()
        try await visit.assertWrites(["create-agent", "set-assignments", "finish-intro", "finish-intro"])
    }

    private func checkRestart(_ records: String) async throws {
        let reopened = try open(records)
        defer { reopened.close() }
        let model = reopened.model
        await reopened.drive.until("live setup after restart") {
            model.reach == .reachable && model.setup == .ready && model.day?.intro == .done &&
            model.macContext.isSupported && model.macContext.contextCheck != .checking && model.conversation(.main).isLoaded
        }
        await reopened.drive.settle()
        XCTAssertTrue(model.macContext.hasCompletedOnboardingStep)
        XCTAssertFalse(model.showsSetupFunnel)
        try await reopened.assertWrites([])
        try await reopened.askFromDesktop()
        try await reopened.assertWrites(["send"])
    }

    private static let page = #"""
    location.hash = '#/w/press/so.tilo.chat';
    const person = '7d'.repeat(32), workspace = 'press';
    const primary = {id:'assistant', keeper:{person}, state:'active', on_host:true};
    const done = value => ({state:'succeeded',invocation:'receipt',output:{value}});
    const unknown = () => { throw Object.assign(Error('no action'), {code:'unknown_action'}); };
    const day = () => ({zone:'',intro:{state:records.intro ?? 'not-started'}});
    const models = () => ({providers:[{id:'p',name:'Example',configured:true,enabled:true,
      models:[{id:'cedar',label:'Cedar'}]}],assignments:records.models ?? []});
    const context = () => ({devices:[{deviceId:'studio',presentSources:['notes'],contentHash:'v4',
      distilledHash:'v4',distillationPending:false}],hasContext:true,distillationPending:false,
      briefingReady:true,introHeld:records.held,lifeSummary:'Print exhibition'});
    window.writes = []; window.sent = []; window.reads = 0;
    const device = {person,workspace,ownWorkspace:async()=>({id:workspace,name:'Press'}),
      async invoke({provider,address:{resource,action}}, args, options) {
        if (!['list','read','status','summary'].includes(action)) writes.push(action);
        switch (resource + ' ' + action) {
        case 'chat.agent read': return done({agents:records.created ? [primary] : []});
        case 'chat.agent create-agent': records.created = true; return done({agent:primary.id});
        case 'models list': return done(models());
        case 'models set-assignments':
          records.models = args.kinds.map(kind=>({kind,provider:args.provider,model:args.model}));
          return done(models());
        case 'assistant.day read': return done(day());
        case 'assistant.day finish-intro':
          if (records.partial) return done({zone:''});
          records.intro = 'done'; return done(day());
        case 'assistant.context status': {
          reads++;
          const status = context();
          if (records.writing) Object.assign(status, {distillationStage:'briefing',briefingReady:false});
          if (records.stopped) {
            Object.assign(status, {distillationPending:true,distillationStage:'failed',briefingReady:false,
              distillationDetail:'Analysis is on hold. The original private workspace has not been verified.'});
            Object.assign(status.devices[0], {distillationPending:true,distilledHash:'v3'});
          }
          return done(status);
        }
        case 'assistant.context distill':
          if (JSON.stringify(args) !== '{"holdIntro":false}' || !records.held) return unknown();
          records.held = false; return done(context());
        default: return unknown();
        }
      }};
    window.tiloMount = {semantics:document.getElementById('semantics'),state:()=>({workspaceName:'Press'}),
      actions:()=>[{address:{resource:'chain:messages',action:'read'},resource_kind:'chat.messages',
        params:[{name:'where'},{name:'fields'},{name:'pageSize'}]}],
      async invokeAction(resource, action, args) {
        const said = value => ({state:'completed',output:{value}});
        if (action === 'read') {
          if (resource === 'chat.workspace/people/' + person) return said({id:{person},name:'Noor'});
          if (resource === 'chain:messages') return said({kind:'chat.messages',messages:[]});
        } else {
          writes.push(action);
          if (resource === 'chat.workspace' && action === 'send') {
            sent.push(args); return said({accepted:true,message:'m1'});
          }
        }
        return unknown();
      }};
    tiloNativeHost.device(device);
    """#
}
#endif
