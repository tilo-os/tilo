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
            source.macContextCoordinator = MacContextCoordinator(engine: engine, defaults: defaults) { coordinator in
                XCTAssertFalse(coordinator.localStarted, "This visit must never activate Mac permission probes or collectors")
            }
            model = AssistantModel(source: source, snapshots: snapshot)
            model.start()
            window = HeldWindow.make(NSRect(x: 0, y: 0, width: 1180, height: 900), [.borderless])
            drive = Drive(window)
            let host = NSHostingView(rootView: AssistantRoot(model: model) { MacWindow() })
            host.sizingOptions = []
            window.contentView = host
            engine.view.loadHTMLString("""
                <!doctype html><html>
                <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' data:">
                <script type="importmap">\(try MacAnalysisPeer.imports.get())</script>
                <span id="status"></span><div id="semantics"></div>
                <script>
                window.records = \(records);
                \(MacOnboardingTests.page)
                </script>
                <script type="module">
                try {
                  if (records.full) {
                    \(MacAnalysisPeer.start)
                  } else if (records.legacy) {
                    const {analysisFullVersion, ...entry} = device;
                    entry.analysisOnceVersion = 1;
                    tiloNativeHost.device(records.mutable ? entry : Object.freeze(entry));
                  } else tiloNativeHost.device(device);
                  location.hash = '#/w/press/so.tilo.chat';
                  Object.assign(document.documentElement.dataset,{arrival:'done',entry:'open'});
                } catch (error) { window.fixtureFailure = String(error); }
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

        func chooseModel(intro: AssistantCore.DayIntro = .notStarted) async throws {
            let label = "Cedar, Example"
            await drive.until("the new owner's model") { self.drive.has(label, role: "AXButton") }
            if !drive.has(label, role: "AXButton") {
                let error = try await run("return window.fixtureFailure || 'No page peer'")
                throw NSError(domain: error, code: 1)
            }
            try await assertWrites(["create-agent"])
            drive.press(label, role: "AXButton")
            await drive.until("the Mac step") { self.model.needsMacContextSetup && self.model.day?.intro == intro }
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
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        let prefix = "TiloMacContext.https://tilo.test.studio." + String(repeating: "7d", count: 32) + ":press"
        defaults.set("studio", forKey: "TiloMacContextDeviceId")
        defaults.set(["notes"], forKey: prefix + ".selected")
        defaults.set(["notes"], forKey: prefix + ".scanned")
        defaults.set("v4", forKey: prefix + ".baseHash")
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
        XCTAssertNil(defaults.object(forKey: prefix + ".scanned"))
        XCTAssertNil(defaults.object(forKey: prefix + ".baseHash"))
        XCTAssertEqual(defaults.stringArray(forKey: prefix + ".selected"), ["notes"])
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

    private func paired(_ options: String) throws -> Visit {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.set("studio", forKey: "TiloMacContextDeviceId")
        defaults.set([String(repeating: "7d", count: 32), "Noor", "Press"], forKey: "TiloLivePerson")
        defaults.set("/w/press", forKey: "TiloLiveRoute")
        return try open("""
            {created:true,held:true,stopped:true,failedProfile:true,
             models:['request','task'].map(kind=>({kind,provider:'p',model:'cedar'})),\(options)}
            """)
    }

    func testOnlyAnAdmittedLegacyPageExplainsReopeningAndNeverNavigates() async throws {
        let visit = try paired("legacy:true")
        defer { visit.close() }
        let check = AssistantWords.checkAssistant.said
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        await visit.drive.until("older page") { visit.drive.shows(AssistantWords.learnLegacyTitle.said) }
        XCTAssertTrue(visit.drive.shows(AssistantWords.learnLegacy.said))
        XCTAssertNil(defaults.string(forKey: "TiloLiveChosenWorkspace"))
        visit.engine.loads = { _ in XCTFail("Checking status must not repeat workspace discovery") }
        let before = try await visit.run("records.own = 'elsewhere'; records.corrected = true; return String(ownReads)")
        XCTAssertGreaterThan(try XCTUnwrap(Int(before)), 0)
        visit.model.drafts[.main] = Draft(text: "Keep this draft")
        visit.drive.press(check, role: "AXButton")
        await visit.drive.until("unavailable status") { visit.drive.shows(AssistantWords.macUnavailable.said) }
        XCTAssertFalse(visit.drive.shows(AssistantWords.learnLegacyTitle.said))
        try await visit.run("records.corrected = false")
        visit.drive.press(check, role: "AXButton")
        await visit.drive.until("deliberate read after recovery") { visit.model.macContext.learning == .legacyPage }
        let after = try await visit.run("return String(ownReads)")
        XCTAssertEqual(before, after)
        XCTAssertEqual(visit.model.drafts[.main]?.text, "Keep this draft")
        XCTAssertEqual(visit.source.person?.workspaceID, "press")
        let offered = try await visit.run("return String(!!records.askedLegacyPage)")
        XCTAssertEqual(offered, "false")
        for label in [approve, AssistantWords.tryAgain.said, AssistantWords.setupMacContinue.said, AssistantWords.setupFinish.said] {
            XCTAssertFalse(visit.drive.has(label, role: "AXButton"))
        }
        try await visit.assertWrites([])
    }

    func testLegacyStatusPreservesAcknowledgedTurnAndAnswerArrivingDuringCheck() async throws {
        let visit = try paired("legacy:true,turn:true")
        defer { visit.close() }
        let model = visit.model, check = AssistantWords.checkAssistant.said
        await visit.drive.until("connected") { model.macContext.learning == .legacyPage && model.conversation(.main).isLoaded }
        visit.engine.loads = { _ in XCTFail("An active turn must keep its page") }
        model.drafts[.main] = Draft(text: "When is the exhibition?")
        model.send(in: .main)
        await visit.drive.until("acknowledged, awaiting answer") {
            model.sendingTasks.isEmpty && model.sent[.main] == nil && model.waitsForTurn(.main)
        }
        model.drafts[.main] = Draft(text: "Unsaved follow-up")
        try await visit.run("records.empty = true")
        await visit.source.look()
        XCTAssertNotNil(visit.source.feeds[.main]?.emptySince)
        XCTAssertTrue(model.waitsForTurn(.main))
        try await visit.run("""
            records.empty = false;
            window.waiting = new Promise(resolve=>window.checking=resolve);
            window.pauseStatus = new Promise(resolve=>window.releaseStatus=resolve)
            """)
        visit.drive.press(check, role: "AXButton")
        let paused = try await visit.run("return await Promise.race([window.waiting, new Promise(r=>setTimeout(()=>r('timeout'),1500))])")
        XCTAssertEqual(paused, "checking")
        try await visit.run("records.answering=true")
        await visit.source.look()
        await visit.drive.until("answer streaming") { model.isWriting(.main) }
        let before = try XCTUnwrap(model.macContext.lastSyncedAt)
        try await visit.run("records.replaced = true; window.releaseStatus(); delete window.pauseStatus")
        await visit.drive.until("reconciled the newer saved status") {
            guard let returned = model.macContext.lastSyncedAt else { return false }
            return returned > before && model.macContext.learning == .legacyPage
        }
        XCTAssertTrue(model.isWriting(.main))
        XCTAssertEqual(model.drafts[.main]?.text, "Unsaved follow-up")
        XCTAssertEqual(model.macContext.learning, .legacyPage)
        try await visit.assertWrites(["send"])
    }

    func testUnverifiedPageAndOldHostStayGenericAndCapablePageRecoversWithoutNavigation() async throws {
        let check = AssistantWords.checkAssistant.said
        for (options, capable) in [("legacy:true,mutable:true", false), ("full:3,oldHost:true", true)] {
            let visit = try paired(options)
            defer { visit.close() }
            await visit.drive.until("ordinary failure") { visit.drive.shows(AssistantWords.macFailedTitle.said) }
            XCTAssertFalse(visit.drive.shows(AssistantWords.learnLegacyTitle.said))
            try await visit.assertWrites([])
            guard capable else { continue }
            visit.engine.loads = { _ in XCTFail("An admitted page can check again in place") }
            try await visit.run("records.oldHost = false; records.decision = {state:'held',reason:'changed'}")
            visit.drive.press(check, role: "AXButton")
            await visit.drive.until("current refusal") { visit.drive.shows(AssistantWords.learnChangedTitle.said) }
            try await visit.run("delete records.decision")
            visit.drive.press(check, role: "AXButton")
            await visit.drive.until("fresh choice") { visit.drive.has(self.approve, role: "AXButton") }
            try await visit.assertWrites([])
        }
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

    func testFinishMustPersistInThisProfileBeforeDismissingPersonalization() async throws {
        let visit = try open("{held:false,receiptOnly:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        let next = AssistantWords.setupMacContinue.said, finish = AssistantWords.setupFinish.said
        await visit.drive.until("released briefing") { visit.drive.has(next, role: "AXButton") }
        visit.drive.press(next, role: "AXButton")
        await visit.drive.until("Personalize") { visit.drive.has(finish, role: "AXButton") }
        visit.drive.press(finish, role: "AXButton")
        await visit.drive.until("the read disagrees with the receipt") { visit.model.problem != nil }
        XCTAssertEqual(visit.model.day?.intro, .notStarted)
        XCTAssertTrue(visit.model.isInSetupProcess)
        try await visit.assertWrites(["create-agent", "set-assignments", "finish-intro"])
        try await visit.run("records.receiptOnly = false")
        try await visit.finish()
        try await visit.assertWrites(["create-agent", "set-assignments", "finish-intro", "finish-intro"])
    }

    private var approve: String { AssistantWords.learnApprove.said(["version": "7"]) }

    private func review(_ visit: Visit, intro: AssistantCore.DayIntro = .notStarted, retry: Bool = false,
                        notes: Bool = true, unmetered: Bool = false) async throws {
        try await visit.chooseModel(intro: intro)
        await visit.drive.until("review of the current saved version") { visit.drive.has(self.approve, role: "AXButton") }
        guard visit.drive.has(approve, role: "AXButton") else {
            let calls = try await visit.run("return wire.join(',')")
            throw NSError(domain: "No approval after " + calls, code: 1)
        }
        await visit.drive.settle()
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnCost.said), !unmetered)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnNoLimit.said), unmetered)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnUnmeteredCost.said), unmetered && !retry)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnUnmeteredRetryCost.said), unmetered && retry)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnScope.said), !notes)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnNotesScope.said), notes)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnNotes.said), notes)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnVerified.said(["version": "7"])), !retry)
        XCTAssertEqual(visit.drive.shows(AssistantWords.learnFailedProfile.said(["version": "7"])), retry)
        XCTAssertFalse(visit.drive.has(AssistantWords.tryAgain.said, role: "AXButton"))
        XCTAssertFalse(visit.drive.has(AssistantWords.setupMacContinue.said, role: "AXButton"))
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testFailedProfileDisclosesRepeatChargesAndWaitsForANewChoice() async throws {
        if let fonts = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] {
            Typeface.register(in: URL(fileURLWithPath: fonts))
        }
        let visit = try open("{held:true,stopped:true,full:3,failedProfile:true}")
        defer { visit.close() }
        try await review(visit, retry: true)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            visit.window.appearance = NSAppearance(named: appearance)
            for size in [NSSize(width: 1180, height: 1084), NSSize(width: 880, height: 560)] {
                visit.window.setContentSize(size)
                await visit.drive.settle(280)
                visit.drive.picture("retry-\(Int(size.width))-\(appearance.rawValue)", of: visit.window.contentView)
                XCTAssertTrue(visit.drive.shows(AssistantWords.learnFailedProfile.said(["version": "7"])))
            }
        }
        visit.drive.press(AssistantWords.cancel.said, role: "AXButton")
        await visit.drive.until("review dismissed") { visit.model.macContext.learning == .idle }
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("a new review") { visit.drive.has(self.approve, role: "AXButton") }
        try await visit.assertWrites(["create-agent", "set-assignments"])
        visit.drive.press(approve, role: "AXButton")
        await visit.drive.until("a verified briefing") { visit.model.macContext.canReleaseIntroduction }
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
    }

    func testCalendarAloneNeverRequestsNotesAndPreservesTheOfferedIntent() async throws {
        for retry in [false, true] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let visit = try open("{held:true,stopped:true,full:3,calendarOnly:true,failedProfile:\(retry)}")
            defer { visit.close() }
            visit.window.appearance = NSAppearance(named: retry ? .aqua : .darkAqua)
            visit.window.setContentSize(NSSize(width: 880, height: 560))
            try await review(visit, retry: retry, notes: false)
            XCTAssertTrue(visit.drive.shows(AssistantWords.learnCalendar.said))
            visit.drive.picture(retry ? "calendar-retry" : "calendar-review", of: visit.window.contentView)
            visit.drive.press(approve, role: "AXButton")
            await visit.drive.until("calendar briefing") { visit.model.macContext.canReleaseIntroduction }
            let approval = try await visit.run("return records.approved")
            XCTAssertEqual(approval, retry ? "retryFailedSavedContextOnce" : "learnFromSavedContextOnce")
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
        }
    }

    func testUnmeteredReviewAndRetryNeedADeliberatePressAndFinishOnce() async throws {
        if let fonts = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] {
            Typeface.register(in: URL(fileURLWithPath: fonts))
        }
        for (retry, notes) in [(false, true), (true, true), (false, false), (true, false)] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let visit = try open("{held:false,stopped:true,full:3,unmetered:true,failedProfile:\(retry),calendarOnly:\(!notes)}")
            defer { visit.close() }
            visit.window.setContentSize(NSSize(width: 880, height: 560))
            try await review(visit, retry: retry, notes: notes, unmetered: true)
            guard case .offered(let first) = visit.model.macContext.learning else { return XCTFail("No review") }
            XCTAssertEqual(first.limit, .unmetered)
            if notes {
                for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                    visit.window.appearance = NSAppearance(named: appearance)
                    await visit.drive.settle(280)
                    visit.drive.picture("unmetered-\(retry ? "retry" : "first")-\(appearance.rawValue)", of: visit.window.contentView)
                }
            }
            visit.drive.key("\r", code: 36)
            await visit.drive.settle()
            XCTAssertEqual(visit.model.macContext.learning, .offered(first))
            if notes { visit.drive.key("\u{1b}", code: 53) }
            else { visit.drive.key(" ", code: 49) }
            await visit.drive.until("Escape or Space on the focused Cancel button dismisses the offer") {
                visit.model.macContext.learning == .idle
            }
            visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
            await visit.drive.until("a fresh decision") { visit.drive.has(self.approve, role: "AXButton") }
            await visit.source.approveMacLearning(first)
            try await visit.assertWrites(["create-agent", "set-assignments"])
            visit.drive.press(approve, role: "AXButton")
            let next = AssistantWords.setupMacContinue.said
            await visit.drive.until("the verified briefing") { visit.drive.has(next, role: "AXButton") }
            let approval = try await visit.run("return records.approved")
            XCTAssertEqual(approval, retry ? "retryFailedSavedContextOnceUnmetered" : "learnFromSavedContextOnceUnmetered")
            visit.drive.press(next, role: "AXButton")
            try await visit.finish()
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "finish-intro"])
        }
    }

    func testFreshApprovalLearnsOnceFinishesAndOpensMainAfterRestart() async throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.set("notebook", forKey: "TiloMacContextDeviceId")
        let visit = try open("{held:true,stopped:true,full:3}")
        let records: String
        do {
            defer { visit.close() }
            try await review(visit)
            let next = AssistantWords.setupMacContinue.said
            visit.drive.key("\r", code: 36)
            await visit.drive.settle()
            try await visit.assertWrites(["create-agent", "set-assignments"])
            visit.drive.press(approve, role: "AXButton")
            await visit.drive.until("same-version durable facts and ordinary briefing") { visit.drive.has(next, role: "AXButton") }
            XCTAssertTrue(visit.model.macContext.canReleaseIntroduction)
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
            visit.drive.press(next, role: "AXButton")
            try await visit.finish()
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "distill", "finish-intro"])
            let observations = try await visit.run("""
                return wire.filter(a => a.startsWith('observe:') || a === 'finish-intro').join(',')
                """)
            XCTAssertTrue(observations.contains("observe:analyze-once,observe:status"))
            XCTAssertTrue(observations.contains("observe:status,finish-intro,observe:status"))
            // A later explicit scan is independent of the spent learning decision.
            let scope = try XCTUnwrap(MacContextScope(personID: String(repeating: "7d", count: 32), workspaceID: "press",
                deviceID: "notebook", site: "https://tilo.test", route: visit.engine.state))
            XCTAssertNil(scope.attempt(in: defaults))
            XCTAssertTrue(visit.engine.fullAnalysis.submitted)
            let support = try await scope.noteOriginSupport(explicit: true, sources: [.notes], using: visit.engine,
                                                            in: defaults, verifyPrimary: { true })
            XCTAssertNotNil(support)
            XCTAssertTrue(visit.engine.fullAnalysis.submitted)
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "distill", "finish-intro"])
            records = try await visit.run("return JSON.stringify(records)")
        }
        try await checkRestart(records)
    }

    func testNormalIntroductionResumesAfterContinueWithoutReauthorizing() async throws {
        let visit = try open("{held:false,stopped:true,full:3,intro:'going',noStage:true}")
        let saved: String
        do {
            defer { visit.close() }
            try await review(visit, intro: .going)
            visit.drive.press(approve, role: "AXButton")
            let next = AssistantWords.setupMacContinue.said
            await visit.drive.until("ready without an introduction hold") { visit.drive.has(next, role: "AXButton") }
            visit.drive.press(next, role: "AXButton")
            await visit.drive.until("ordinary conversational introduction") { visit.model.isInSetupProcess }
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
            saved = try await visit.run("return JSON.stringify(records)")
        }
        let resumed = try open(saved)
        let finished: String
        do {
            defer { resumed.close() }
            await resumed.drive.until("resumed introduction") {
                resumed.model.isInSetupProcess && resumed.model.macContext.isBriefingReady
            }
            try await resumed.assertWrites([])
            try await resumed.finish()
            try await resumed.assertWrites(["finish-intro"])
            finished = try await resumed.run("return JSON.stringify(records)")
        }
        try await checkRestart(finished)
    }

    func testCancelInvalidatesApprovalAndChangingTheCopyRequiresANewPress() async throws {
        let visit = try open("{held:false,stopped:true,full:3}")
        defer { visit.close() }
        try await review(visit)
        guard case .offered(let stale) = visit.model.macContext.learning else { return XCTFail("No review") }
        visit.drive.key(" ", code: 49)
        await visit.drive.until("Space activates Cancel") { visit.model.macContext.learning == .idle }
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("new review") { visit.drive.has(self.approve, role: "AXButton") }
        await visit.source.approveMacLearning(stale)
        try await visit.run("records.changed = true")
        visit.drive.press(approve, role: "AXButton")
        await visit.drive.until("changed version") { visit.model.macContext.contextCheck == .unavailable }
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testLearningNeedsMatchingReadbackAndCurrentReviewOnRelaunch() async throws {
        for failure in ["lost", "different", "uncertain", "changedAfter", "wrongCount", "mixedStatus"] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let unmetered = failure == "uncertain"
            let visit = try open("{held:false,stopped:true,full:3,unmetered:\(unmetered),\(failure):true}")
            let records: String
            do {
                defer { visit.close() }
                try await review(visit, unmetered: unmetered)
                visit.drive.press(approve, role: "AXButton")
                await visit.drive.until("hold or uncertain result") {
                    visit.model.macContext.contextCheck == .unavailable
                }
                XCTAssertFalse(visit.model.macContext.isBriefingReady)
                XCTAssertFalse(visit.model.macContext.hasCompletedOnboardingStep)
                XCTAssertTrue(DesktopLayer(model: visit.model).setupRequired)
                try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
                records = try await visit.run("return JSON.stringify(records)")
            }
            let reopened = try open(records)
            defer { reopened.close() }
            await reopened.drive.until("passive reconciliation") {
                reopened.model.setup == .ready && reopened.model.macContext.contextCheck == .unavailable
            }
            await reopened.drive.settle()
            XCTAssertFalse(reopened.drive.has(approve, role: "AXButton"))
            XCTAssertFalse(reopened.drive.has(AssistantWords.setupMacContinue.said, role: "AXButton"))
            XCTAssertFalse(reopened.drive.has(AssistantWords.tryAgain.said, role: "AXButton"))
            if failure == "lost" {
                XCTAssertEqual(reopened.model.macContext.learning, .consumed)
                try await reopened.run("records.lost = false; records.stopped = false")
                reopened.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
                await reopened.drive.until("the original learned result") { reopened.model.macContext.isBriefingReady }
                XCTAssertFalse(reopened.model.macContext.hasCompletedOnboardingStep)
            }
            try await reopened.assertWrites([])
        }
    }

    func testContinueRejectsChangedCountUntilTheOriginalBriefingIsVerified() async throws {
        let visit = try open("{held:true,stopped:true,full:3}")
        defer { visit.close() }
        try await review(visit)
        visit.drive.press(approve, role: "AXButton")
        let next = AssistantWords.setupMacContinue.said
        await visit.drive.until("published briefing") { visit.drive.has(next, role: "AXButton") }
        try await visit.run("records.wrongCount = true")
        visit.drive.press(next, role: "AXButton")
        await visit.drive.until("changed count blocked") { visit.model.macContext.contextCheck == .unavailable }
        await visit.source.macContextCoordinator?.refreshRemoteStatus()
        await visit.drive.settle()
        XCTAssertFalse(visit.drive.has(next, role: "AXButton"))
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
        try await visit.run("records.wrongCount = false")
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("consistent briefing") { visit.drive.has(next, role: "AXButton") }
        visit.drive.press(next, role: "AXButton")
        try await visit.finish()
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "distill", "finish-intro"])
    }

    func testFinishObservesCorrectionDuringIntroductionAndNeverUsesTheCachedBriefing() async throws {
        for change in ["corrected", "wrongCount", "replaced", "correctDuringFinish", "mixedStatus"] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let visit = try open("{held:false,stopped:true,full:3}")
            defer { visit.close() }
            try await review(visit)
            visit.drive.press(approve, role: "AXButton")
            let next = AssistantWords.setupMacContinue.said, finish = AssistantWords.setupFinish.said
            await visit.drive.until("published briefing") { visit.drive.has(next, role: "AXButton") }
            visit.drive.press(next, role: "AXButton")
            await visit.drive.until("Personalize") { visit.drive.has(finish, role: "AXButton") }
            try await visit.run("records." + change + " = true")
            visit.drive.press(finish, role: "AXButton")
            await visit.drive.until("back to verifying the Mac review") {
                visit.model.needsMacContextSetup && !visit.model.finishingIntro
            }
            XCTAssertTrue(visit.model.showsSetupFunnel)
            let dayWrite = change == "correctDuringFinish" ? ["finish-intro"] : []
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"] + dayWrite)
        }
    }

    func testFinishedLearningSurvivesFreshPreferencesAndStaleFlagsCannotSkipReview() async throws {
        let first = try open("{held:false,stopped:true,full:3,unmetered:true}")
        let saved: String
        do {
            defer { first.close() }
            try await review(first, unmetered: true)
            first.drive.press(approve, role: "AXButton")
            let next = AssistantWords.setupMacContinue.said
            await first.drive.until("learned and released") { first.drive.has(next, role: "AXButton") }
            first.drive.press(next, role: "AXButton")
            try await first.finish()
            saved = try await first.run("return JSON.stringify(records)")
        }
        // Even the exact local Continue cannot finish a different profile.
        let missing = try open("({...\(saved),intro:'unknown'})")
        do {
            defer { missing.close() }
            await missing.drive.until("no shared completion") {
                missing.model.day?.intro == .unknown && missing.model.isInSetupProcess
            }
            XCTAssertTrue(missing.model.showsSetupFunnel)
            try await missing.assertWrites([])
        }

        // Cold restore on a different Mac with no local dismissal or snapshot.
        snapshot.forget()
        UserDefaults.standard.removePersistentDomain(forName: suite)
        let fresh = try open(saved)
        do {
            defer { fresh.close() }
            await fresh.drive.until("the owner's finished introduction and released briefing") {
                fresh.model.setup == .ready && fresh.model.day?.intro == .done &&
                    fresh.model.macContext.isBriefingReady && fresh.model.macContext.allowsLocalContext
            }
            await fresh.drive.settle()
            XCTAssertFalse(fresh.model.macContext.hasCompletedOnboardingStep)
            XCTAssertFalse(fresh.model.needsMacContextSetup)
            XCTAssertFalse(fresh.model.showsSetupFunnel)
            try await fresh.assertWrites([])
        }

        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.set([String(repeating: "7d", count: 32) + ":press"], forKey: "TiloMacContextOnboardedWorkspaces")
        for changed in ["held:true", "stopped:true,attempt:false", "stale:true", "mixedStatus:true"] {
            let restored = try open("({...\(saved),\(changed)})")
            defer { restored.close() }
            await restored.drive.until("verified review still required") {
                restored.model.setup == .ready && restored.model.day?.intro == .done &&
                restored.model.macContext.isSupported && restored.model.macContext.contextCheck != .checking
            }
            await restored.drive.settle()
            XCTAssertTrue(restored.model.needsMacContextSetup, changed)
            XCTAssertFalse(restored.model.macContext.hasCompletedOnboardingStep, changed)
            XCTAssertFalse(restored.drive.has(AssistantWords.setupFinish.said, role: "AXButton"))
            try await restored.assertWrites([])
        }
    }

    func testSignedHoldStaysDistinctFromConsumedAndCannotStartLearning() async throws {
        for version in [2, 3] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let visit = try open("{held:false,stopped:true,full:\(version),refused:true}")
            defer { visit.close() }
            try await visit.chooseModel()
            let check = AssistantWords.checkAssistant.said
            await visit.drive.until("status only") { visit.drive.has(check, role: "AXButton") }
            await visit.drive.settle()
            XCTAssertEqual(visit.model.macContext.learning, version == 3 ? .held(.unverifiedUpload) : .idle)
            XCTAssertTrue(visit.drive.shows((version == 3 ? AssistantWords.learnUnverified : .macFailedTitle).said))
            XCTAssertFalse(visit.drive.has(approve, role: "AXButton"))
            try await visit.assertWrites(["create-agent", "set-assignments"])
        }
    }

    func testOwnerChecksExplainEachSignedHoldWithoutWriting() async throws {
        if let fonts = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] {
            Typeface.register(in: URL(fileURLWithPath: fonts))
        }
        let visit = try open("{held:false,stopped:true,noStage:true,full:3,decision:{state:'held',reason:'unavailable'}}")
        defer { visit.close() }
        try await visit.chooseModel()
        visit.window.setContentSize(NSSize(width: 880, height: 560))
        let check = AssistantWords.checkAssistant.said
        let cases = [
            ("unavailable", "Analysis is unavailable", "Tilo can’t analyze this saved copy in the current setup."),
            ("unverifiedUpload", "Can’t verify the saved copy", "Tilo couldn’t confirm a complete copy for this workspace."),
            ("deltaUpload", "This upload only contains changes", "Analysis needs a complete saved copy."),
            ("withdrawn", "A source was withdrawn", "Tilo can no longer use this saved copy for analysis."),
            ("paused", "Analysis is paused", "Analysis requires an active assistant."),
            ("changed", "The analysis details changed", "The previous review no longer applies. Check status for current details."),
            ("expired", "The offer expired", "Check status to see whether a new offer is available."),
            ("incomplete", "Analysis can’t proceed", "There may be too little usable information, pending work, or insufficient capacity."),
            ("budget", "Analysis is on hold", "The remaining daily allowance is too low, or Tilo couldn’t verify the cost."),
            ("alreadyAttempted", "Analysis was already requested", "Check for a result without sending another request."),
        ]
        for (reason, heading, detail) in cases {
            if reason != "unavailable" {
                try await visit.run("wire.length = 0; records.decision.reason = '\(reason)'")
                visit.drive.press(check, role: "AXButton")
            }
            await visit.drive.until(reason) { visit.drive.shows(detail) }
            guard case .held(let hold) = visit.model.macContext.learning else { return XCTFail(reason) }
            XCTAssertEqual(hold.rawValue, reason)
            let reads = try await visit.run("return wire.filter(a => ['status','observe:status','analysis-offer'].includes(a)).join(',')")
            XCTAssertTrue(reads.hasSuffix("status,observe:status,analysis-offer"), reads)
            for appearance in [NSAppearance.Name.aqua, .darkAqua] {
                visit.window.appearance = NSAppearance(named: appearance)
                await visit.drive.settle(280)
                visit.drive.picture("hold-\(reason)-\(appearance.rawValue)", of: visit.window.contentView)
                XCTAssertTrue(visit.drive.shows(heading))
                XCTAssertTrue(visit.drive.shows(detail))
                XCTAssertFalse(visit.drive.shows("original private workspace"))
                let checks = visit.drive.nodes(check, role: "AXButton")
                XCTAssertEqual(checks.count, 1)
                XCTAssertTrue(try XCTUnwrap(checks.first).isEnabled)
                for action in [approve, AssistantWords.tryAgain.said, AssistantWords.setupMacScanAndContinue.said,
                               AssistantWords.setupMacContinue.said, AssistantWords.setupSkipForNow.said] {
                    XCTAssertFalse(visit.drive.has(action, role: "AXButton"))
                }
            }
        }
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testMissingOrMixedOwnerRepliesCannotSupplyAHold() async throws {
        let visit = try open("{held:false,stopped:true,full:3,oldHost:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        await visit.drive.until("legacy failure") { visit.drive.shows(AssistantWords.macFailedTitle.said) }
        XCTAssertEqual(visit.model.macContext.learning, .idle)
        try await visit.run("records.oldHost = false; records.decision = {state:'held',reason:'paused',facts:1}")
        await visit.source.refreshMacContextStatus()
        XCTAssertEqual(visit.source.macContextCoordinator?.currentState.learning, .idle)
        try await visit.run("delete records.decision.facts; records.mixedHold = true")
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("unverified owner status") { visit.drive.shows(AssistantWords.macUnavailable.said) }
        XCTAssertEqual(visit.model.macContext.learning, .idle)
        XCTAssertFalse(visit.drive.shows(AssistantWords.learnPaused.said))
        XCTAssertFalse(visit.drive.shows(AssistantWords.learnHeld.said))
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testSubmittedHoldsRequireMatchingReadbackAndNeverRearmOnRestart() async throws {
        let visit = try open("{held:false,stopped:true,full:3,submittedHold:'changed'}")
        let records: String
        do {
            defer { visit.close() }
            try await review(visit)
            try await visit.run("records.decision = {state:'held',reason:'budget'}")
            visit.drive.press(approve, role: "AXButton")
            await visit.drive.until("different signed reasons leave the outcome unknown") {
                visit.drive.shows(AssistantWords.learnUncertain.said)
            }
            XCTAssertTrue(visit.drive.shows(AssistantWords.learnResult.said))
            XCTAssertTrue(visit.engine.fullAnalysis.submitted)
            visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
            await visit.drive.until("current signed reason") { visit.drive.shows(AssistantWords.learnBudget.said) }
            XCTAssertEqual(visit.model.macContext.learning, .held(.budget))
            try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
            records = try await visit.run("records.decision.reason = 'spendLimitRequired'; return JSON.stringify(records)")
        }
        let reopened = try open(records)
        defer { reopened.close() }
        await reopened.drive.until("current limit after restart") { reopened.drive.shows(AssistantWords.learnLimit.said) }
        XCTAssertEqual(reopened.model.macContext.learning, .held(.spendLimitRequired))
        try await reopened.run("records.oldHost = true")
        reopened.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await reopened.drive.until("lost reply after submission") { reopened.drive.shows(AssistantWords.learnUncertain.said) }
        try await reopened.run("records.oldHost = false; delete records.decision; records.uncertain = true")
        await reopened.source.refreshMacContextStatus()
        XCTAssertEqual(reopened.source.macContextCoordinator?.currentState.learning, .uncertain)
        XCTAssertFalse(reopened.drive.has(approve, role: "AXButton"))
        try await reopened.assertWrites([])
    }

    func testPeerRejectsAChangedOwnerExpiredOfferOldHostAndForeignStatus() async throws {
        for scenario in ["oldHost", "expired", "move", "foreign", "legacyOffer", "legacyRetry", "missingScope",
                         "zeroLimit", "removedWithoutConsent", "retryWithoutFailure"] {
            snapshot.forget()
            UserDefaults.standard.removePersistentDomain(forName: suite)
            let visit = try open("{held:false,stopped:true,full:3,\(scenario):\(scenario != "move")}")
            defer { visit.close() }
            if scenario == "foreign" || scenario == "move" {
                try await review(visit)
                if scenario == "move" { try await visit.run("records.move = true") }
                visit.drive.press(approve, role: "AXButton")
                await visit.drive.until("foreign status observation refused") {
                    visit.model.macContext.contextCheck == .unavailable
                }
            } else {
                try await visit.chooseModel()
                await visit.drive.until("only a passive check") {
                    visit.drive.has(AssistantWords.checkAssistant.said, role: "AXButton")
                }
            }
            XCTAssertFalse(visit.drive.has(approve, role: "AXButton"))
            XCTAssertFalse(visit.drive.has(AssistantWords.setupMacContinue.said, role: "AXButton"))
            try await visit.assertWrites(["create-agent", "set-assignments"] + (scenario == "foreign" ? ["analyze-once"] : []))
        }
    }

    func testExplicitNoteTransferRequiresCurrentSignedHostSupport() async throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        let beforeCollection = ["oldPeer", "oldWasm", "oldHost", "legacyHold", "limitMissing", "offerInstead",
                                "retireDuringProbe", "foreignProbe", "probeTimeout", "newPrimary"]
        let beforeSend = ["moveAfterProbe", "retireAfterProbe", "mixAfterProbe", "partialAfterProbe", "invalidInventory", "staleSummary"]
        for scenario in beforeCollection + beforeSend + ["refused", "firstScan", "observeProbe", "retireBetweenBatches"] {
            snapshot.forget()
            defaults.removePersistentDomain(forName: suite)
            let visit = try open("{held:false,full:\(scenario == "oldPeer" ? 2 : 3),\(scenario):true}")
            defer { visit.close() }
            try await visit.chooseModel()
            await visit.drive.until("current owner") { visit.model.macContext.allowsLocalContext }
            let scope = try XCTUnwrap(MacContextScope(personID: String(repeating: "7d", count: 32), workspaceID: "press",
                deviceID: "notebook", site: "https://tilo.test", route: visit.engine.state))
            func probe(_ explicit: Bool, _ sources: Set<MacContextSource>) async throws -> TiloEngine.NoteOriginSupport? {
                try await scope.noteOriginSupport(explicit: explicit, sources: sources, using: visit.engine,
                                                  in: defaults, verifyPrimary: { scenario != "newPrimary" })
            }
            let background = try await probe(false, [.notes]), disabled = try await probe(true, [.reminders])
            XCTAssertNil(background)
            XCTAssertNil(disabled)
            scope.rememberAttempt(["notebook": "earlier"], in: defaults)
            do { _ = try await probe(true, [.notes]); XCTFail("Uncertain attempt allowed collection") }
            catch TiloEngine.Problem.noAnswer {}
            scope.clearAttempt(in: defaults)
            let before = try await visit.run("return wire.filter(a => a === 'analysis-offer').join(',')")
            XCTAssertEqual(before, "")
            let support: TiloEngine.NoteOriginSupport
            do {
                let result = try await probe(true, [.notes])
                support = try XCTUnwrap(result, scenario)
                XCTAssertFalse(beforeCollection.contains(scenario), scenario)
            } catch TiloEngine.Problem.noAnswer {
                XCTAssertTrue(beforeCollection.contains(scenario), scenario)
                let probes = try await visit.run("return wire.filter(a => a === 'analysis-offer').join(',')")
                XCTAssertEqual(probes, ["oldPeer", "oldWasm"].contains(scenario) ? "" : "analysis-offer", scenario)
                try await visit.assertWrites(["create-agent", "set-assignments"])
                continue
            }
            XCTAssertNil(visit.engine.fullAnalysis.offer)
            XCTAssertFalse(visit.engine.fullAnalysis.submitted)
            var note = DeviceNotePayload(title: "Workshop", folder: "Studio", modifiedIso: "2026-01-05T12:00:00Z",
                excerpt: "Proof sheets are stored in the violet drawer.")
            note.origin = .appleNotes
            var sections = DeviceContextSectionsPayload()
            sections.notes = [note]
            sections.reminders = [DeviceReminderPayload(title: "Trim sheets", list: "Studio")]
            let enabled = ["notes", "reminders"]
            var payload = SyncDeviceContextPayload(deviceId: "notebook", deviceName: "Notebook", platform: "macos",
                osVersion: "", contentHash: MacContextScraper.computeContentHash(sections: sections, enabledSources: enabled),
                enabledSources: enabled, clearDisabled: true, sections: sections)
            if scenario == "retireBetweenBatches" {
                payload.sections.reminders?[0].notesExcerpt = String(repeating: "a", count: 300_000)
                payload.sections.notes?[0].excerpt = String(repeating: "b", count: 300_000)
                payload.contentHash = MacContextScraper.computeContentHash(sections: payload.sections, enabledSources: enabled)
            }
            do { _ = try await visit.engine.syncDeviceContext(payload); XCTFail("Unbound provenance") } catch {}
            try await visit.assertWrites(["create-agent", "set-assignments"])
            try await visit.run("""
                records.move = records.moveAfterProbe; records.mixedStatus = records.mixAfterProbe
                records.retired = records.retireAfterProbe; records.afterProbe = true
                """)
            do {
                _ = try await visit.engine.syncDeviceContext(payload, noteOriginSupport: support)
                XCTAssertTrue(["firstScan", "observeProbe"].contains(scenario), scenario)
            } catch { XCTAssertTrue(beforeSend.contains(scenario) || ["refused", "retireBetweenBatches"].contains(scenario), scenario) }
            do {
                _ = try await visit.engine.syncDeviceContext(payload, noteOriginSupport: support)
                XCTFail("Reused obsolete support")
            } catch {}
            if beforeSend.contains(scenario) {
                try await visit.assertWrites(["create-agent", "set-assignments"])
                continue
            }
            let wire = try await visit.run("return records.received")
            XCTAssertEqual(wire, scenario == "retireBetweenBatches" ? "reminders:uploading" :
                "appleNotes:3d3f7cb65f8dd77f9d8ed1866cbaddfe3fb69a2ac82c72393fb9b64ed0569e87")
            try await visit.assertWrites(["create-agent", "set-assignments", "sync"])
        }
    }

    func testPeerPreclaimRefusalRequiresFreshOfferAndSeparatePress() async throws {
        let visit = try open("{held:false,stopped:true,full:3,preclaim:true}")
        defer { visit.close() }
        try await review(visit)
        guard case .offered(let first) = visit.model.macContext.learning else { return XCTFail("No offer") }
        visit.drive.press(approve, role: "AXButton")
        await visit.drive.until("proved no start") { visit.drive.shows(AssistantWords.learnChanged.said) }
        XCTAssertEqual(visit.model.macContext.learning, .held(.changed))
        XCTAssertFalse(visit.engine.fullAnalysis.submitted)
        try await visit.run("offer.dayLimitMicros = 'unmetered'; offer.approval = 'learnFromSavedContextOnceUnmetered'")
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("new spending terms") { visit.drive.shows(AssistantWords.learnUnmeteredCost.said) }
        await visit.source.approveMacLearning(first)
        let refused = try await visit.run("return records.approved")
        XCTAssertEqual(refused, "learnFromSavedContextOnce")
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once"])
        visit.drive.press(approve, role: "AXButton")
        await visit.drive.until("one accepted review") { visit.model.macContext.isBriefingReady }
        let accepted = try await visit.run("return records.approved")
        XCTAssertEqual(accepted, "learnFromSavedContextOnceUnmetered")
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "analyze-once"])
    }

    func testPeerDeadlineRecoversOnlyFromVerifiedReadsAndThenFinishes() async throws {
        let visit = try open("{held:false,stopped:true,full:3,late:true}")
        defer { visit.close() }
        try await review(visit)
        visit.drive.press(approve, role: "AXButton")
        await visit.drive.until("pending after the peer deadline") { visit.model.macContext.learning == .consumed }
        XCTAssertFalse(visit.drive.has(approve, role: "AXButton"))
        try await visit.run("records.published = true")
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        let next = AssistantWords.setupMacContinue.said
        await visit.drive.until("a passive receipt and signed briefing") { visit.drive.has(next, role: "AXButton") }
        visit.drive.press(next, role: "AXButton")
        try await visit.finish()
        try await visit.assertWrites(["create-agent", "set-assignments", "analyze-once", "finish-intro"])
        let observations = try await visit.run("return wire.filter(a => a.startsWith('observe:')).join(',')")
        XCTAssertTrue(observations.contains("observe:status"))
        XCTAssertFalse(observations.contains("observe:analyze-once"))
    }

    func testLimitHoldCannotDistinguishZeroFromAnOlderHostOrAuthorizeSpend() async throws {
        let visit = try open("{held:false,stopped:true,full:3,limitMissing:true}")
        defer { visit.close() }
        try await visit.chooseModel()
        await visit.drive.until("owner's daily limit decision") { visit.drive.shows(AssistantWords.learnLimit.said) }
        XCTAssertTrue(visit.drive.shows("Analysis is blocked"))
        XCTAssertFalse(visit.drive.shows("USD 0.00"))
        XCTAssertFalse(visit.drive.shows(AssistantWords.learnNoLimit.said))
        XCTAssertFalse(visit.drive.has(approve, role: "AXButton"))
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            visit.window.appearance = NSAppearance(named: appearance)
            visit.window.setContentSize(NSSize(width: 880, height: 560))
            await visit.drive.settle(280)
            visit.drive.picture("limit-\(appearance.rawValue)", of: visit.window.contentView)
        }
        try await visit.run("records.limitMissing = false")
        visit.drive.press(AssistantWords.checkAssistant.said, role: "AXButton")
        await visit.drive.until("a separate decision after an external limit change") {
            visit.drive.has(self.approve, role: "AXButton")
        }
        try await visit.assertWrites(["create-agent", "set-assignments"])
    }

    func testApprovalCardAtBothMacSizesAndAppearances() async throws {
        if let fonts = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] {
            Typeface.register(in: URL(fileURLWithPath: fonts))
        }
        let visit = try open("{held:false,stopped:true,full:3}")
        defer { visit.close() }
        try await review(visit)
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            visit.window.appearance = NSAppearance(named: appearance)
            for size in [NSSize(width: 1180, height: 1084), NSSize(width: 880, height: 560)] {
                visit.window.setContentSize(size)
                await visit.drive.settle(280)
                visit.drive.picture("learning-\(Int(size.width))-\(appearance.rawValue)", of: visit.window.contentView)
                for word in [AssistantWords.learnSaved, .learnSources, .model, .learnDestination, .learnCap, .learnExpiry] {
                    XCTAssertTrue(visit.drive.shows(word.said), word.said)
                }
                XCTAssertTrue(visit.drive.has(approve, role: "AXButton"))
                XCTAssertTrue(visit.drive.has(AssistantWords.cancel.said, role: "AXButton"))
            }
        }
        try await visit.assertWrites(["create-agent", "set-assignments"])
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
    const person = '7d'.repeat(32), workspace = 'press';
    const primary = {id:'assistant', keeper:{person}, state:'active', on_host:true};
    const done = value => ({state:'succeeded',invocation:'receipt',output:{value}});
    const unknown = () => { throw Object.assign(Error('no action'), {code:'unknown_action'}); };
    const day = () => ({zone:'',intro:{state:records.intro ?? 'not-started'}});
    const models = () => ({providers:[{id:'p',name:'Example',configured:true,enabled:true,
      models:[{id:'cedar',label:'Cedar'}]}],assignments:records.models ?? []});
    records.savedAt ??= Date.now()-400000;
    const context = () => ({devices:[{deviceId:'studio',presentSources:records.calendarOnly ? ['calendar'] : ['notes'],contentHash:'v4',
      updatedAtMs:records.savedAt + (records.replaced ? 1 : 0),
      distilledFactsCount:records.attempt && !records.stopped ? (records.wrongCount ? 4 : factCount) : 0,
      distilledHash:'v4',distillationPending:false}],hasContext:true,distillationPending:false,
      briefingReady:true,introHeld:records.held,lifeSummary:'Print exhibition'});
    window.writes = []; window.sent = []; window.reads = 0;
    const offer = {state:'fullOffered',version:3,generation:'7',recordedAtMs:records.savedAt,
      offerId:'ab'.repeat(32),expiresAtMs:Date.now()+60000,parts:3,enabledSources:['calendar','notes'],
      model:'Cedar',destination:'Example provider',dayLimitMicros:1000000,maxCalls:7,
      approval:'learnFromSavedContextOnce',notesScope:'mixedSavedExcerpts'};
    const factCount = records.failedProfile ? 2 : 5;
    if (records.failedProfile) Object.assign(offer, {
      approval:'retryFailedSavedContextOnce',parts:1,enabledSources:['notes'],dayLimitMicros:5000000});
    if (records.unmetered) Object.assign(offer, {
      offerId:(records.failedProfile ? 'ed' : 'ef').repeat(32),dayLimitMicros:'unmetered',
      approval:records.failedProfile ? 'retryFailedSavedContextOnceUnmetered' : 'learnFromSavedContextOnceUnmetered'});
    if (records.calendarOnly) {
      offer.enabledSources = ['calendar'];
      delete offer.notesScope;
    }
    window.ownReads = 0;
    const device = {person,workspace,analysisFullVersion:records.full,
      ownWorkspace:async()=>{ ownReads++; return {id:records.own ?? workspace,name:'Press'}; },
      async invoke({provider,address:{resource,action}}, args, options) {
        if (!['list','read','status','summary','analysis-offer'].includes(action)) writes.push(action);
        switch (resource + ' ' + action) {
        case 'chat.agent read': return done({agents:records.created ? [primary] : []});
        case 'chat.agent create-agent': records.created = true; return done({agent:primary.id});
        case 'models list': return done(models());
        case 'models set-assignments':
          records.models = args.kinds.map(kind=>({kind,provider:args.provider,model:args.model}));
          return done(models());
        case 'assistant.day read': return done(day());
        case 'assistant.day finish-intro':
          if (records.correctDuringFinish) records.corrected = true;
          if (records.partial) return done({zone:''});
          if (records.receiptOnly) return done({zone:'',intro:{state:'done'}});
          records.intro = 'done'; return done(day());
        case 'assistant.context analysis-offer':
        case 'assistant.context analyze-once': {
          if (records.legacy) records.askedLegacyPage = true;
          if (records.full !== 3 || records.oldHost || args.version !== 3) return unknown();
          const receipt = done;
          if (action === 'analysis-offer') {
            if (args.checkNoteOrigin === 'appleNotes' && Object.keys(args).length === 2) {
              if (records.legacyHold) return receipt({state:'held',reason:'unverifiedUpload'});
              if (records.limitMissing) return receipt({state:'held',reason:'spendLimitRequired'});
              if (records.offerInstead) return receipt(offer);
              return receipt({state:'noteOriginSupported',version:3,noteOrigin:'appleNotes'});
            }
            if (records.legacyOffer || records.legacyRetry) {
              const old = {...offer,maxCalls:6};
              delete old.notesScope;
              if (records.legacyRetry) old.approval = 'retryFailedProfileOnce';
              else delete old.approval;
              return receipt(old);
            }
            if (records.missingScope) return receipt({...offer,notesScope:undefined});
            if (records.zeroLimit) return receipt({...offer,dayLimitMicros:0});
            if (records.removedWithoutConsent) return receipt({...offer,dayLimitMicros:'unmetered'});
            if (records.retryWithoutFailure) return receipt({...offer,dayLimitMicros:'unmetered',
              approval:'retryFailedSavedContextOnceUnmetered'});
            if (records.expired) return receipt({...offer,expiresAtMs:Date.now()-1});
            if (records.decision) return receipt(records.decision);
            if (records.limitMissing) return receipt({state:'held',reason:'spendLimitRequired'});
            if (records.refused) return receipt({state:'held',reason:'unverifiedUpload'});
            if (records.attempt && records.late && !records.published) return receipt({state:'consumed'});
            if (records.attempt && !records.uncertain) return receipt(records.lost ? {state:'consumed'} :
              {state:'learned',facts:records.different ? 2 : factCount});
            return receipt(offer);
          }
          if (records.attempt || Object.keys(args).sort().join() !== 'approval,expiresAtMs,offerId,version' ||
              args.offerId !== offer.offerId || args.expiresAtMs !== offer.expiresAtMs ||
              args.approval !== offer.approval) return unknown();
          records.approved = args.approval;
          if (records.preclaim) {
            records.preclaim = false;
            offer.offerId = 'cd'.repeat(32);
            return receipt({state:'notStarted',reason:'changed'});
          }
          records.attempt = true;
          if (records.submittedHold) return receipt({state:'held',reason:records.submittedHold});
          if (records.lost || records.uncertain) return unknown();
          records.stopped = false;
          if (records.changedAfter) records.changed = true;
          return receipt({state:'learned',facts:factCount});
        }
        case 'assistant.context sync':
          if (records.retireBetweenBatches && args.sections.reminders && !args.sections.notes) {
            records.received = 'reminders:' + args.contentHash;
            records.retired = true;
            return done(context());
          }
          records.received = args.sections.notes[0].origin + ':' + args.contentHash;
          if (records.refused) return unknown();
          return done(context());
        case 'assistant.context status': {
          reads++;
          if (window.pauseStatus) { window.checking('checking'); await window.pauseStatus; }
          if (records.corrected) return unknown();
          if (records.firstScan) return done({devices:[],hasContext:false,distillationPending:false,
            briefingReady:false,introHeld:false,lifeSummary:''});
          const status = context();
          if (records.afterProbe && records.partialAfterProbe) delete status.introHeld;
          if (records.afterProbe && records.invalidInventory) status.hasContext = false;
          if (records.afterProbe && records.staleSummary) status.devices[0].distilledHash = 'older';
          status.devices[0].enabledSources = offer.enabledSources;
          if (records.changed) Object.assign(status.devices[0], {contentHash:'v5',distilledHash:'v5'});
          if (records.stale) status.devices[0].distilledHash = 'v3';
          if (records.writing) Object.assign(status, {distillationStage:'briefing',briefingReady:false});
          if (records.stopped) {
            Object.assign(status, {distillationPending:true,distillationStage:'failed',briefingReady:false,
              distillationDetail:'Analysis is on hold. The original private workspace has not been verified.'});
            if (records.noStage) delete status.distillationStage;
            Object.assign(status.devices[0], {distillationPending:true,distilledHash:records.failedProfile ? '' : 'v3'});
            if (records.failedProfile) status.distillationDetail = "I couldn't use the model's answer to prepare your plan.";
          }
          if (records.mixedStatus && status.briefingReady) Object.assign(status, {state:'notStarted',reason:'changed'});
          if (records.mixedHold) Object.assign(status, {state:'held',reason:'paused'});
          if (args != null) return unknown();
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
          if (resource === 'chain:messages') {
            const messages = [];
            if (records.turn && sent.length && !records.empty) {
              const channel = args.where.channel;
              messages.push({id:'m1',value:{channel,ts:1794900000,author:{person},text:sent[0].text,attachments:[]}});
              if (records.answering) messages.unshift({id:'m2',value:{channel,ts:1794900001,author:{agent:primary.id},
                text:'Working',attachments:[],parent:'m1',work:{state:{state:{$variant:'working'},since:1794900001},
                trace:[],stream:null,failure_detail:null}}});
            }
            return said({kind:'chat.messages',messages});
          }
        } else {
          writes.push(action);
          if (resource === 'chat.workspace' && action === 'send') {
            sent.push(args); return said({accepted:true,message:'m1'});
          }
        }
        return unknown();
      }};
    """#
}
#endif
