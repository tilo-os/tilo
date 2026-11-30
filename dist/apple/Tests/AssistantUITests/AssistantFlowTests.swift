#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class AssistantFlowTests: XCTestCase {
    @MainActor
    struct Run {
        let app: MacApp; let window: HeldWindow; let drive: Drive
        var model: AssistantModel { app.model }
        var sheets: [NSWindow] { window.heldSheets.reduce(into: []) { h, s in if !h.contains(where: { $0 === s }) { h.append(s) } } }
        var putAway: Int { window.asked.filter { $0 == "endSheet" }.count }
        func end(file: StaticString = #filePath, line: UInt = #line) {
            XCTAssertEqual(Drive.onScreen(), [], "a window of the run stood on a screen", file: file, line: line)
            window.contentView = nil; window.close()
        }
        func openSheet(_ trigger: () -> Void, file: StaticString = #filePath, line: UInt = #line) async throws -> NSWindow {
            trigger(); await drive.until("sheet", { sheets.count == 1 }, file: file, line: line); await drive.settle(300)
            return try XCTUnwrap(sheets.first, file: file, line: line)
        }
        func openSchedule(file: StaticString = #filePath, line: UInt = #line) async throws -> NSWindow {
            drive.press(AssistantWords.assistantView.said, role: "AXButton")
            await drive.until("assistant view", { model.place == .assistantView }, file: file, line: line)
            await drive.until("assistant on", { drive.shows(AssistantWords.assistantOn.said) }, file: file, line: line)
            return try await openSheet({ drive.press(AssistantWords.howIWorkChange.said, role: "AXButton") }, file: file, line: line)
        }
    }

    private func start(_ content: MemorySource.Content = Drawing.content(), file: StaticString = #filePath, line: UInt = #line) async throws -> Run {
        NSApplication.shared.setActivationPolicy(.prohibited)
        if let faces = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] { Typeface.register(in: URL(fileURLWithPath: faces)) }
        let app = MacApp(source: MemorySource(content, now: { Drawing.now }), window: { HeldWindow.make($0, $1) }); app.build()
        let window = try XCTUnwrap(app.window as? HeldWindow, file: file, line: line); window.setContentSize(CGSize(width: 1280, height: 820))
        let drive = Drive(window, menu: app.mainMenu), signedIn = { if case .signedIn = content.session { true } else { false } }()
        await drive.until("source ready", { app.model.session != nil && (!signedIn || app.model.conversation(.main).isLoaded) }, file: file, line: line)
        await drive.settle(300); return Run(app: app, window: window, drive: drive)
    }

    private func mac(_ change: (inout MacContextState) -> Void = { _ in }) -> MemorySource.Content {
        var c = MemorySource.Content(); c.session = .signedIn(Drawing.person); c.pairsAs = Drawing.person
        var s = MacContextState(isSupported: true, hasCompletedOnboardingStep: false, permissions: .init(contacts: .granted, calendar: .granted, reminders: .granted, fullDiskAccess: .granted))
        change(&s); c.macContext = s; return c
    }

    func testTaskReviewDiscussReopenActivePillAndEscapeFlows() async throws {
        var content = Drawing.content()
        content.tasks.append(AssistantTask(id: "invoice", title: "Send the October invoice", state: .resolved, number: 30))
        content.tasks[content.tasks.firstIndex { $0.id == "usage" }!].workingSince = Date().addingTimeInterval(-42)
        let run = try await start(content); defer { run.end() }; let d = run.drive
        XCTAssertEqual(run.model.tasks(.readyForReview).map(\.id), ["maya", "deck-draft"])
        XCTAssertEqual(run.model.tasks.filter(\.isActivelyWorking).map(\.id), ["usage"])
        let pill = "Find out why usage dropped, \(AssistantWords.atWork.said)"
        XCTAssertTrue(d.has(pill, role: "AXButton") && d.node(AssistantWords.active.said, role: "AXButton")?.value == "\(AssistantWords.atWork.said), \(AssistantWords.waitingCount.said(["count": "3"]))")

        // Review advances in-place and dismisses on last.
        let sheet = try await run.openSheet { d.press(AssistantWords.review.said, role: "AXButton") }
        XCTAssertTrue(d.shows("Reply to Maya at Northwind", in: sheet.contentView) && d.shows(AssistantWords.readyForReview.said, in: sheet.contentView))
        d.press(AssistantWords.markDone.said, role: "AXButton", in: sheet.contentView)
        await d.until("first resolved") { run.model.tasks.first { $0.id == "maya" }?.state == .resolved }
        await d.until("next in same sheet") { d.shows("Board deck for Friday: first draft", in: sheet.contentView) }
        XCTAssertTrue(run.sheets.count == 1 && run.sheets.first === sheet && run.putAway == 0)
        d.press(AssistantWords.markDone.said, role: "AXButton", in: sheet.contentView)
        await d.until("sheet dismissed") { run.window.heldSheets.isEmpty }
        XCTAssertTrue(run.putAway == 1 && run.model.tasks(.readyForReview).isEmpty && run.model.tasks(.resolved).map(\.id.value).sorted() == ["deck-draft", "invoice", "maya"])

        // Active task pill opens sheet, Escape closes sheet, Discuss populates draft.
        let pillSheet = try await run.openSheet { d.press(pill, role: "AXButton") }
        XCTAssertTrue(d.shows("Find out why usage dropped", in: pillSheet.contentView) && d.shows(AssistantWords.atWork.said, in: pillSheet.contentView))
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1, in: pillSheet)
        await d.until("pill sheet closed") { run.window.heldSheets.isEmpty }

        let usageSheet = try await run.openSheet { d.press(d.tree().first { $0.isButton && $0.label.hasPrefix("Find out why usage dropped") }) }
        d.press(AssistantWords.discussInChat.said, role: "AXButton", in: usageSheet.contentView)
        await d.until("draft populated") { run.window.heldSheets.isEmpty && run.model.drafts[.main]?.text == AssistantWords.taskDiscussDraft.said(["title": "Find out why usage dropped"]) + " " && run.model.place == .chat(.main) }

        // Resolved #30 Reopen moves to .upNext while keeping sheet open.
        d.press(AssistantWords.resolved.said, role: "AXButton"); await d.until("resolved tab") { d.shows("Send the October invoice") }
        let invSheet = try await run.openSheet { d.press(d.tree().first { $0.isButton && $0.label.hasPrefix("Send the October invoice") }) }
        XCTAssertTrue(d.shows("#30", in: invSheet.contentView))
        d.press(AssistantWords.reopen.said, role: "AXButton", in: invSheet.contentView)
        await d.until("reopened") { run.model.tasks.first { $0.id == "invoice" }?.state == .upNext }; XCTAssertEqual(run.sheets.count, 1)
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1, in: invSheet); await d.until("inv closed") { run.window.heldSheets.isEmpty }

        // Escape clears add-task field before hiding panel; active task pill works in assistant view.
        d.press(AssistantWords.active.said, role: "AXButton"); d.press(AssistantWords.addTask.said, role: "AXButton")
        await d.until("add field") { d.has(AssistantWords.add.said, role: "AXButton") }
        XCTAssertEqual(d.key(Drive.Key.escape.0, code: Drive.Key.escape.1), "the window")
        await d.until("field closed") { !d.has(AssistantWords.add.said, role: "AXButton") }; await d.settle(150); XCTAssertTrue(run.model.showsPanel)
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1); await d.until("panel closed") { !run.model.showsPanel }
        d.press(AssistantWords.assistantView.said, role: "AXButton"); await d.until("pill in bar") { run.model.place == .assistantView && d.has(pill, role: "AXButton") }
        _ = try await run.openSheet { d.press(pill, role: "AXButton") }; XCTAssertEqual(run.model.place, .assistantView)
    }

    func testScheduleControlsQuietHoursEscapeAndFormatting() async throws {
        let run = try await start(); defer { run.end() }; let d = run.drive
        let sheet = try await run.openSchedule()
        XCTAssertTrue(d.has(AssistantWords.scheduleTitle.said, role: "AXHeading", in: sheet.contentView) && run.model.place == .assistantView && run.model.drafts[.main] == nil)
        d.press(AssistantWords.dayWeekdays.said, role: "AXButton", in: sheet.contentView); await d.until("workdays") { run.model.day?.workdays == ScheduleEditor.weekdays }
        d.press(AssistantWords.scheduleSetHours.said, role: "AXButton", in: sheet.contentView); await d.until("hours") { run.model.day?.starts == 9 * 60 && run.model.day?.ends == 17 * 60 }
        XCTAssertTrue(d.has(AssistantWords.scheduleAskInChat.said, role: "AXButton", in: sheet.contentView))
        d.press(AssistantWords.scheduleAddQuiet.said, role: "AXButton", in: sheet.contentView); await d.until("quiet form") { d.has(AssistantWords.add.said, role: "AXButton", in: sheet.contentView) }
        d.press(AssistantWords.add.said, role: "AXButton", in: sheet.contentView); await d.until("quiet added") { run.model.day?.quiet.count == 1 }
        let night = try XCTUnwrap(run.model.day?.quiet.first); XCTAssertEqual([night.startMinute, night.endMinute, Int(night.weekdays)], [22 * 60, 7 * 60, 0])
        let remove = "\(AssistantWords.remove.said): \(AssistantWords.scheduleQuiet.said)"
        await d.until("remove") { d.has(remove, role: "AXButton", in: sheet.contentView) && !d.has(AssistantWords.add.said, role: "AXButton", in: sheet.contentView) }
        d.press(remove, role: "AXButton", in: sheet.contentView); await d.until("removed") { run.model.day?.quiet.isEmpty == true }
        d.press(AssistantWords.scheduleAddFocus.said, role: "AXButton", in: sheet.contentView); await d.until("focus form") { d.has(AssistantWords.add.said, role: "AXButton", in: sheet.contentView) }
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1, in: sheet); await d.until("form closed") { !d.has(AssistantWords.add.said, role: "AXButton", in: sheet.contentView) }
        XCTAssertTrue(run.putAway == 0 && (run.model.day?.focus.count ?? 0) == 0)
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1, in: sheet); await d.until("sheet closed") { run.putAway == 1 }
        XCTAssertTrue(run.model.place == .assistantView && run.model.drafts[.main] == nil)

        let gb = Locale(identifier: "en_GB")
        XCTAssertEqual(DaySpan.said(from: 600, to: 120, in: gb), "10:00 to 2:00 the next day"); XCTAssertEqual(DaySpan.length(from: 600, to: 120, in: gb), "16 hours")
        XCTAssertEqual(DaySpan.said(from: 540, to: 1020, in: gb), "9:00 to 17:00"); XCTAssertEqual(DaySpan.said(from: 0, to: 0, in: gb), AssistantWords.scheduleAllDay.said)
        XCTAssertEqual([DayChips.said(ScheduleEditor.weekdays, in: gb), DayChips.said(ScheduleEditor.everyDay, in: gb), DayChips.said(0, in: gb), DayChips.said(0b000_0101, in: gb)],
                       [AssistantWords.dayWeekdays.said, AssistantWords.dayEveryDay.said, AssistantWords.dayEveryDay.said, "Mon, Wed"])
    }

    func testMacStepAnalysisReadyHelpersQuotingProposalsAndWayIn() async throws {
        // Scan does not advance without briefing; Skip advances.
        var run = try await start(mac()); var d = run.drive
        await d.until("mac step") { run.model.needsMacContextSetup && d.has(AssistantWords.setupMacScanAndContinue.said, role: "AXButton") }
        XCTAssertTrue(!d.has(AssistantWords.setupMacContinue.said, role: "AXButton") && d.shows(AssistantWords.liveNone.said) && d.shows(AssistantWords.snapshotNote.said))
        d.press(AssistantWords.setupMacScanAndContinue.said, role: "AXButton"); await d.until("synced") { run.model.macContext.hasSyncedData }; await d.settle(300)
        await d.until("no briefing") { d.shows(AssistantWords.macNoBriefingYet.said) }
        XCTAssertTrue(run.model.needsMacContextSetup && run.model.showsSetupFunnel && !run.model.macContext.isBriefingReady && !d.has(AssistantWords.setupMacContinue.said, role: "AXButton") && d.has(AssistantWords.macScanAgain.said, role: "AXButton"))
        d.press(AssistantWords.setupSkipForNow.said, role: "AXButton"); await d.until("skipped") { !run.model.needsMacContextSetup }; run.end()

        // Analysis stage & workspace services + Ready Continue.
        var analyzing = mac { $0.lastSyncedAt = Drawing.now; $0.itemCounts = [.contacts: 214]; $0.distillationPending = true; $0.distillationStage = "profile"; $0.distillationDetail = "Reading 214 contacts" }
        analyzing.supervision.connections = [.init(id: "a", name: "Linear", added: Drawing.now, commands: 3), .init(id: "b", name: "Affinity", added: Drawing.now, commands: 1, needsSignIn: true)]
        run = try await start(analyzing); d = run.drive
        await d.until("profile") { d.shows(AssistantWords.macStageProfile.said) }
        XCTAssertTrue(d.shows("Reading 214 contacts") && d.has(AssistantWords.setupSkipForNow.said, role: "AXButton") && !d.has(AssistantWords.setupMacContinue.said, role: "AXButton") && d.shows(AssistantWords.liveCountOne.said) && d.shows(AssistantWords.needYouOne.said))
        d.press(d.tree().first { $0.isButton && $0.label.hasPrefix(AssistantWords.macApps.said) }); await d.until("apps") { d.shows("Linear") && d.shows("Affinity") && d.shows(AssistantWords.signInNeeded.said) }; run.end()

        run = try await start(mac { $0.lastSyncedAt = Drawing.now; $0.itemCounts = [.contacts: 214]; $0.distillationStage = "ready"; $0.briefingReady = true; $0.lifeSummary = "## Who you are\nYou work late." }); d = run.drive
        await d.until("ready") { d.shows(AssistantWords.macReadyTitle.said) }; d.press(AssistantWords.setupMacContinue.said, role: "AXButton"); await d.until("done") { !run.model.needsMacContextSetup }; run.end()

        // Pure helpers: MacAnalysis, LiveReach, MacSummary, MacLiveSection, SecondButtonView.
        var s = MacContextState(isSupported: true); XCTAssertNil(MacAnalysis.now(s)); s.isScanning = true; XCTAssertEqual(MacAnalysis.now(s), .scan)
        s.isScanning = false; s.distillationPending = true; XCTAssertTrue(MacAnalysis.now(s) == .projects && MacAnalysis.waits(s)); s.distillationPending = false
        for (said, step) in [("projects", MacAnalysis.projects), ("profile", .profile), ("review", .review), ("briefing", .briefing)] { s.distillationStage = said; XCTAssertTrue(MacAnalysis.now(s) == step && !MacAnalysis.waits(s)) }
        s.distillationStage = "failed"; XCTAssertTrue(MacAnalysis.now(s) == nil && MacAnalysis.stopped(s)); s.distillationStage = "ready"; XCTAssertTrue(MacAnalysis.now(s) == nil && !MacAnalysis.stopped(s))
        var facts = Supervision(); XCTAssertTrue(LiveReach(facts, s).line.first == AssistantWords.liveNone.said && LiveReach(facts, s).attention == nil)
        facts.connections = [.init(id: "a", name: "Linear", added: Drawing.now, commands: 3), .init(id: "b", name: "Affinity", added: Drawing.now, commands: 1, needsSignIn: true)]
        s.mcpConnections = [.init(id: "m", name: "Notion", address: "https://example.com", source: "x", status: .connected), .init(id: "n", name: "Other", address: "https://example.org", source: "x", status: .needsBrowserAuth)]
        s.mailAccounts = [.init(id: "p", address: "a@example.com", status: .needsPassword)]
        let reach = LiveReach(facts, s); XCTAssertTrue(reach.names == ["Linear", "Notion"] && reach.waits == 3 && reach.attention == AssistantWords.needYouMany.said(["count": "3"]))
        let read = MacSummary("## Who you are\nYou work late.\n\n## Open Calls to Action\n### Company\n- [OPEN] [Board] Send the numbers\n- [VERIFY] The offsite is in Lisbon")
        XCTAssertTrue(read.profile == "## Who you are\nYou work late." && read.groups.map(\.area) == ["Company"] && read.groups.first?.points.map(\.words) == ["Send the numbers", "The offsite is in Lisbon"] && read.groups.first?.points.map(\.verifies) == [false, true] && read.groups.first?.points.first?.under == "Board" && MacSummary("Just a profile.").groups.isEmpty)
        XCTAssertEqual([MacLiveSection.said(connected: 0, found: 0), MacLiveSection.said(connected: 0, found: 1), MacLiveSection.said(connected: 0, found: 2), MacLiveSection.said(connected: 2, found: 3)], [AssistantWords.liveNone.said, "None connected yet, 1 found", "None connected yet, 2 found", "2 connected"])
        XCTAssertTrue(MacLiveSection.pill(waits: 0) == nil && MacLiveSection.pill(waits: 2)?.words == AssistantWords.needYouMany.said(["count": "2"]))
        let plain = "Good morning. Today:\n• 10:30 Northwind, with a rundown.\n• 14:00 Atlas, moved from Wednesday."
        for (sel, ok) in [("with a rundown", true), ("a rundown.\n14:00 Atlas", true), ("Today:   10:30", true), ("Good Atlas", false), ("Thursday", false), ("", false)] { XCTAssertEqual(SecondButtonView.selectionMatches(sel, in: plain), ok, sel) }

        // Quoting / Copy, Proposals, Mac way-in stepper.
        let model = AssistantModel(source: MemorySource(Drawing.content(), now: { Drawing.now }), snapshots: cacheOfTheCheck()); await model.prime()
        let board = NSPasteboard(name: NSPasteboard.Name("so.tilo.assistant.tests.\(UUID().uuidString)")); defer { board.releaseGlobally() }; model.pasteboard = board
        let words = PieceWords(of: "piece", "Nine mails sorted since seven.")
        model.take(.quote, of: words, selectedText: " sorted since seven "); XCTAssertTrue(model.drafts[.main]?.answers?.line == "sorted since seven" && model.drafts[.main]?.answers?.isPart == true && model.selecting == nil)
        model.take(.quote, of: words, selectedText: nil); XCTAssertEqual(model.selecting?.quotes, true)
        model.take(.copy, of: words, selectedText: "since seven"); XCTAssertTrue(board.string(forType: .string) == "since seven" && MarkedWords().read() == nil)

        var prop = Drawing.content(); prop.proposals = [ProposedTask(id: "p1", kind: "plan", title: "Outline the week", why: "Three meetings moved.", proposedAt: Drawing.now)]
        run = try await start(prop); let choose = "\(AssistantWords.selectProposal.said): Outline the week"
        await run.drive.until("proposal") { run.drive.has(choose, role: "AXButton") }
        let cards = run.drive.nodes(choose, role: "AXButton").count
        XCTAssertEqual(run.drive.tree().filter { $0.isButton && ($0.label.contains("Outline the week") || $0.value.contains("Outline the week")) }.count, cards * 2)
        XCTAssertTrue(run.drive.nodes("\(AssistantWords.dismissProposal.said): Outline the week", role: "AXButton").count == cards && run.model.isProposalSelected("p1"))
        run.drive.press(choose, role: "AXButton"); await run.drive.until("deselected") { !run.model.isProposalSelected("p1") }; run.end()

        var wayIn = MemorySource.Content(); wayIn.macContext = MacContextState(isSupported: true, hasCompletedOnboardingStep: false)
        run = try await start(wayIn); defer { run.end() }
        await run.drive.until("way in") { run.drive.shows(AssistantWords.wayInTitle.said) }
        XCTAssertTrue(run.drive.shows("3. \(AssistantWords.setupStepMac.said)") && run.drive.shows("4. \(AssistantWords.setupStepPersonalize.said)"))
    }
}
#endif
