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
        var sheets: [NSWindow] { window.sheets }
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
        let workingTitle = "Find out why usage dropped"
        let workingPill = "\(workingTitle), \(AssistantWords.atWork.said)"
        let waiting = AssistantWords.waitingCount.said(["count": "3"])
        XCTAssertEqual(d.node(AssistantWords.active.said, role: "AXButton")?.value, "\(AssistantWords.atWork.said), \(waiting)")

        // Review two tasks in the same inspector, then return to the list.
        let first = try XCTUnwrap(d.tree().first {
            $0.isButton && $0.label == "Reply to Maya at Northwind, Important" && $0.value == AssistantWords.readyForReview.said
        })
        d.press(first)
        await d.until("first task details") { run.model.openedTask.id == "maya" && d.has(AssistantWords.markDone.said, role: "AXButton") }
        d.press(AssistantWords.markDone.said, role: "AXButton")
        await d.until("second task details") {
            run.model.tasks(.resolved).contains { $0.id == "maya" } && run.model.openedTask.id == "deck-draft" &&
                d.tree().contains { $0.name == "Board deck for Friday: first draft" }
        }
        XCTAssertTrue(run.sheets.isEmpty)
        d.press(AssistantWords.markDone.said, role: "AXButton")
        await d.until("both tasks resolved") { run.model.openedTask.id == nil && run.model.tasks(.readyForReview).isEmpty }
        XCTAssertEqual(run.model.tasks(.resolved).map(\.id.value).sorted(), ["deck-draft", "invoice", "maya"])

        // Escape returns from a running task to the list.
        let row = try XCTUnwrap(d.tree().first { $0.isButton && $0.label.hasPrefix(workingTitle) })
        d.press(row)
        await d.until("running task") { run.model.openedTask.id == "usage" && d.has(AssistantWords.markDone.said, role: "AXButton") }
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1)
        await d.until("back to tasks") { run.model.openedTask.id == nil && d.has(AssistantWords.active.said, role: "AXButton") }

        // Invoke the running task's VoiceOver action and verify the draft in the conversation.
        d.press(try XCTUnwrap(d.tree().first { $0.isButton && $0.label.hasPrefix(workingTitle) }))
        await d.until("running task details") { run.model.openedTask.id == "usage" && d.has(AssistantWords.markDone.said, role: "AXButton") }
        let actions = d.tree().flatMap { node -> [NSAccessibilityCustomAction] in
            guard node.object.responds(to: Selector(("accessibilityCustomActions"))) else { return [] }
            return node.object.value(forKey: "accessibilityCustomActions") as? [NSAccessibilityCustomAction] ?? []
        }
        let discuss = try XCTUnwrap(actions.first { $0.name == AssistantWords.discussInChat.said }, d.said())
        if let handler = discuss.handler {
            XCTAssertTrue(handler())
        } else {
            let target = try XCTUnwrap(discuss.target as? NSObject)
            XCTAssertTrue(target.responds(to: discuss.selector))
            _ = target.perform(discuss.selector)
        }
        await d.until("draft in conversation") {
            run.model.openedTask.id == nil && run.model.place == .chat(.main) &&
                run.model.drafts[.main]?.text == AssistantWords.taskDiscussDraft.said(["title": workingTitle]) + " "
        }

        // Reopening the invoice moves it to Up next while leaving its details open.
        d.press(AssistantWords.resolved.said, role: "AXButton")
        await d.until("resolved invoice") { d.has("Send the October invoice", role: "AXButton") }
        d.press("Send the October invoice", role: "AXButton")
        await d.until("numbered invoice and reopen action") { d.shows("#30") && d.has(AssistantWords.reopen.said, role: "AXButton") }
        d.press(AssistantWords.reopen.said, role: "AXButton")
        await d.until("reopened invoice") { run.model.tasks(.upNext).contains { $0.id == "invoice" } }
        XCTAssertEqual(run.model.openedTask.id, "invoice")
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1)
        await d.until("invoice closed") { run.model.openedTask.id == nil && d.has(AssistantWords.upNext.said, role: "AXButton") }

        // The first Escape dismisses the addition field, the second hides the inspector.
        d.press(AssistantWords.upNext.said, role: "AXButton")
        await d.until("add task control") { d.has(AssistantWords.addTask.said, role: "AXButton") }
        d.press(AssistantWords.addTask.said, role: "AXButton")
        await d.until("add field") { d.has(AssistantWords.add.said, role: "AXButton") }
        XCTAssertEqual(d.key(Drive.Key.escape.0, code: Drive.Key.escape.1), "the window")
        await d.until("field closed") { !d.has(AssistantWords.add.said, role: "AXButton") }
        XCTAssertTrue(run.model.showsPanel)
        d.key(Drive.Key.escape.0, code: Drive.Key.escape.1)
        await d.until("panel closed") { !run.model.showsPanel }

        // The supervision view also offers its active work without leaving that view.
        d.press(AssistantWords.assistantView.said, role: "AXButton")
        await d.until("active task in assistant view") { run.model.place == .assistantView && d.has(workingPill, role: "AXButton") }
        let sheet = try await run.openSheet { d.press(workingPill, role: "AXButton") }
        XCTAssertTrue(d.shows(workingTitle, in: sheet.contentView))
        XCTAssertEqual(run.model.place, .assistantView)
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
        XCTAssertTrue(d.shows("Reading 214 contacts"))
        XCTAssertFalse(d.has(AssistantWords.setupSkipForNow.said, role: "AXButton"))
        XCTAssertFalse(d.has(AssistantWords.setupMacContinue.said, role: "AXButton"))
        XCTAssertFalse(d.tree().contains { $0.isButton && $0.label.hasPrefix(AssistantWords.macApps.said) })
        run.end()

        var services = mac()
        services.supervision.connections = analyzing.supervision.connections
        run = try await start(services); d = run.drive
        await d.until("available services") { d.shows(AssistantWords.liveCountOne.said) && d.shows(AssistantWords.needYouOne.said) }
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
