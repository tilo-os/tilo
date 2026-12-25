import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// A snapshot place a check keeps to itself: nothing is written to this Mac's caches, and a check
/// may open a window twice and see what the first one kept.
@MainActor
func cacheOfTheCheck() -> SnapshotCache {
    SnapshotCache(file: URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory)
        .appending(path: "snapshot-\(UUID().uuidString).json"))
}

/// Wait until something holds, a little while at most.
@MainActor
private func until(_ holds: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async throws {
    for _ in 0..<400 {
        if holds() { return }
        try await Task.sleep(for: .milliseconds(5))
    }
    XCTFail("it never came", file: file, line: line)
}

@MainActor
final class ModelTests: XCTestCase {
    #if os(macOS)
    /// Choosing the main chat's model is one ask of the person's server, for the answering and
    /// the working together: with two, the app said ready after the first.
    func testChoosingTheMainChatsModelIsOneAsk() async throws {
        var content = MemorySource.Content()
        content.session = .signedIn(Drawing.person)
        content.models = Drawing.models
        let started = try await Started.app(content)
        defer { started.end() }
        started.model.choose(Drawing.models[1].id)
        await started.drive.until("the choice to reach the source") { !started.source.calls("choose").isEmpty }
        await started.drive.settle(300)
        XCTAssertEqual(started.source.calls("choose").count, 1, "\(started.source.calls("choose"))")
    }
    #endif

    func testTheAppStartsEmptyAtTheWayIn() async {
        let model = AssistantModel(source: MemorySource(), snapshots: cacheOfTheCheck())
        XCTAssertNil(model.session, "until the source has spoken, the window shows nothing")
        await model.prime()
        XCTAssertEqual(model.session, .signedOut)
        XCTAssertNil(model.person)
        XCTAssertTrue(model.conversation(.main).items.isEmpty)
        XCTAssertTrue(model.subAgents.isEmpty && model.tasks.isEmpty && model.automations.isEmpty)
        XCTAssertNil(model.supervision.model)
        XCTAssertEqual(model.waiting, 0)
    }

    func testItHoldsWhatTheSourceHolds() async {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        await model.prime()
        XCTAssertEqual(model.person, Drawing.person)
        XCTAssertEqual(model.conversation(.main).items, Drawing.mainChat)
        XCTAssertEqual(model.conversation(.subAgent("usage-drop")).items, Drawing.usageDropChat)
        XCTAssertEqual(model.subAgents, Drawing.subAgents)
        XCTAssertEqual(model.tasks(.readyForReview).count, 2)
        XCTAssertEqual(model.waiting, 3, "two ready for review and one that needs input")
        XCTAssertEqual(model.supervision, Drawing.supervision)
    }

    func testSendingEmptiesTheFieldAndNothingIsLostWhenItFails() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.conversation(.main).isLoaded }
        model.drafts[.main] = Draft(text: "**thanks**")
        model.send(in: .main)
        XCTAssertNil(model.drafts[.main], "the field is empty at once")
        XCTAssertEqual(model.conversation(.main).items.count, Drawing.mainChat.count + 1)
        try await until { source.items().count == Drawing.mainChat.count + 1 }
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 1 }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(model.conversation(.main).items.count, Drawing.mainChat.count + 1)
        XCTAssertNil(model.problem)
        source.set(.unreachable)
        model.drafts[.main] = Draft(text: "are you there")
        model.send(in: .main)
        XCTAssertEqual(model.conversation(.main).items.count, Drawing.mainChat.count + 2)
        let failedItem = try XCTUnwrap(model.conversation(.main).items.last)
        model.drafts[.main] = Draft(text: "typing next message")
        try await until { model.failedSend(for: failedItem.id) != nil }
        XCTAssertTrue(model.problem == AssistantWords.unreachable.said && model.failedSend(for: failedItem.id)?.reason == AssistantWords.unreachable.said)
        XCTAssertTrue(model.drafts[.main]?.text == "typing next message" && source.items().count == Drawing.mainChat.count + 1)
        try await until { model.reach == .unreachable }

        let origSub = try XCTUnwrap(model.failedSend(for: failedItem.id)?.submissionID)
        model.retrySend(failedItem.id, in: .main); try await until { model.failedSend(for: failedItem.id) != nil }
        XCTAssertEqual(model.failedSend(for: failedItem.id)?.submissionID, origSub)
        model.dismissFailedSend(failedItem.id, in: .main)
        XCTAssertTrue(model.failedSend(for: failedItem.id) == nil && !model.conversation(.main).items.contains { $0.id == failedItem.id } && model.drafts[.main]?.text == "typing next message")

        model.send(in: .main)
        let retryItem = try XCTUnwrap(model.conversation(.main).items.last)
        try await until { model.failedSend(for: retryItem.id) != nil }
        XCTAssertNotEqual(model.failedSend(for: retryItem.id)?.submissionID, origSub)
        source.set(.reachable); model.retrySend(retryItem.id, in: .main)
        try await until { source.items().count == Drawing.mainChat.count + 2 && model.failedSend(for: retryItem.id) == nil }
        XCTAssertEqual(model.conversation(.main).items.count, Drawing.mainChat.count + 2)
    }

    func testRetryKeepsTheApprovedWindowSeparateFromTheNextDraftAndOtherEmptyPrompts() async throws {
        var content = Drawing.content()
        content.main = []
        let source = MemorySource(content)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.person != nil && model.conversation(.main).isLoaded }
        let approved = Draft(text: "", windowContext: [
            .init(application: "Notes", title: "Plan", outline: "Tuesday after three", primary: true)
        ])
        let other = Draft(text: "", windowContext: [
            .init(application: "Notes", title: "Plan", outline: "Wednesday at noon", primary: true)
        ])
        source.set(.unreachable)
        model.drafts[.main] = approved
        model.send(in: .main)
        let local = try XCTUnwrap(model.conversation(.main).items.first)
        XCTAssertNil(model.drafts[.main])
        let reference = try XCTUnwrap(local.message?.windowReference)
        XCTAssertTrue(reference.contains("Tuesday after three"))
        try await until { model.failedSend(for: local.id) != nil }
        model.drafts[.main] = Draft(text: "Next question")
        source.post(Item(id: "another-device", at: Drawing.now, .message(Message(.person, other.textForSending))))
        try await until { model.conversation(.main).items.count == 2 }
        source.set(.reachable)
        model.retrySend(local.id, in: .main)
        try await until {
            source.items().count == 2 && model.conversation(.main).items.allSatisfy { !$0.id.value.hasPrefix("local-") }
        }
        XCTAssertEqual(model.drafts[.main]?.text, "Next question")
        XCTAssertEqual(source.items().last?.message?.windowReference, reference)
        XCTAssertTrue(source.items().last?.message?.attachments.isEmpty == true)
        XCTAssertNil(model.failedSend(for: local.id))
    }

    func testLateReceiptWithAFallbackReplyAndNoPromptPreventsDuplicateRetry() async throws {
        var content = Drawing.content()
        content.main = []
        let source = MemorySource(content)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.person != nil && model.conversation(.main).isLoaded }
        let answer = Answered("earlier", words: "Which day?")
        let draft = Draft(text: "", answers: answer, windowContext: [
            .init(application: "Calendar", title: "Plan", outline: "Friday", primary: true)
        ])
        source.set(.unreachable)
        model.drafts[.main] = draft
        model.send(in: .main)
        let local = try XCTUnwrap(model.conversation(.main).items.first)
        try await until { model.failedSend(for: local.id) != nil }
        let delivered = Message(.person, answer.markdownQuoted(above: draft.textForSending))
        source.post(Item(id: "accepted", at: Drawing.now, .message(delivered)))
        try await until { model.conversation(.main).items.contains { $0.id == "accepted" } }
        source.set(.reachable)
        model.retrySend(local.id, in: .main)
        try await until { model.sendingTasks.isEmpty }
        XCTAssertNil(model.failedSend(for: local.id))
        XCTAssertNil(model.problem)
        XCTAssertEqual(model.conversation(.main).items.map(\.id), ["accepted"])
        XCTAssertEqual(source.items().map(\.id), ["accepted"])
    }

    func testOptimisticSendDeduplicationStageTabsAndSnapshotCacheLifecycle() async throws {
        // Identical short replies and attachment-only messages never collide.
        var c1 = Drawing.content(); c1.main = [Item(id: "earlier-ok", at: Drawing.now.addingTimeInterval(-30), .message(Message(.person, "ok")))]
        let s1 = MemorySource(c1, now: { Drawing.now }); let m1 = AssistantModel(source: s1, snapshots: cacheOfTheCheck())
        m1.start(); try await until { m1.conversation(.main).isLoaded }
        for _ in 0..<2 { m1.drafts[.main] = Draft(text: "ok"); m1.send(in: .main) }
        XCTAssertEqual(m1.conversation(.main).items.count, 3)
        try await until { s1.items().count == 3 && m1.conversation(.main).items.allSatisfy { !$0.id.value.hasPrefix("local-") } }
        XCTAssertEqual(m1.conversation(.main).items.count, 3)
        for name in ["alpha.pdf", "beta.pdf"] { m1.drafts[.main] = Draft(text: "", files: [.init(url: URL(fileURLWithPath: "/tmp/\(name)"))]); m1.send(in: .main) }
        try await until { s1.items().count == 5 && m1.conversation(.main).items.allSatisfy { !$0.id.value.hasPrefix("local-") } }
        XCTAssertEqual(m1.conversation(.main).items.suffix(2).map { $0.message?.attachments.map(\.name) }, [["alpha.pdf"], ["beta.pdf"]])

        // Stage deduplicates tabs, preserves stagedLive.id on reshare, survives retitle, caps split panes at 3, closes same-chat tabs.
        var c2 = MemorySource.Content(); c2.session = .signedIn(Drawing.person)
        let (docRef, sheetRef) = ("record:so.tilo.word-processor:doc-1", "record:so.tilo.sheets:sheet-1")
        let (olderDoc, sheet, newerDoc) = (LiveThing(id: "m1", title: "Draft Plan", chat: .main, reference: docRef),
                                           LiveThing(id: "m2", title: "Budget", chat: .main, reference: sheetRef),
                                           LiveThing(id: "m3", title: "Final Plan", chat: .main, reference: docRef))
        c2.main = [olderDoc, sheet, newerDoc].enumerated().map { i, d in Item(id: Item.ID(d.id.value), at: Drawing.now.addingTimeInterval(Double(i * 10)), .message(Message(.assistant, d.title, live: [d]))) }
        let s2 = MemorySource(c2); let m2 = AssistantModel(source: s2, snapshots: cacheOfTheCheck())
        var unstaged: [LiveThing.ID] = []; m2.stopsLive = { unstaged.append($0) }; m2.start()
        try await until { m2.conversation(.main).isLoaded }
        XCTAssertTrue(m2.liveThings(in: .main).map(\.reference) == [docRef, sheetRef] && m2.liveThings(in: .main).first?.title == "Final Plan")
        m2.show(olderDoc); let stagedID = try XCTUnwrap(m2.stagedLive?.id)
        XCTAssertTrue(m2.isStaged(olderDoc) && m2.isStaged(newerDoc) && !m2.isStaged(sheet))
        #if os(macOS)
        XCTAssertEqual(SplitStudioStage.tabs(staged: m2.stagedLive, opened: m2.openLiveTabs(in: .main), live: m2.liveThings(in: .main)).map(\.called), ["Final Plan", "Budget"])
        #endif
        m2.place = .assistantView
        let reshared = LiveThing(id: "m4", title: "Published Plan", chat: .main, reference: docRef, theirsToEnd: true)
        s2.post(Item(id: "m4", at: Drawing.now.addingTimeInterval(30), .message(Message(.assistant, "Pub.", live: [reshared]))))
        try await until { m2.stagedLive?.title == "Published Plan" }
        XCTAssertTrue(m2.stagedLive?.id == stagedID && m2.stagedLive?.theirsToEnd == true && m2.place == .assistantView && unstaged.isEmpty)
        m2.retitle(mountKey: docRef, title: "Product Vision")
        s2.change(Item(id: "m4", at: Drawing.now.addingTimeInterval(30), .message(Message(.assistant, "Edited.", live: [reshared]))))
        try await until { m2.conversation(.main).items.last?.message?.text == "Edited." }
        XCTAssertTrue(m2.stagedLive?.title == "Product Vision" && m2.openLiveTabs(in: .main).first?.title == "Product Vision")
        m2.signOut(); XCTAssertTrue(m2.liveTitlesByMountKey.isEmpty)

        var c3 = MemorySource.Content(); c3.session = .signedIn(Drawing.person)
        let subID = SubAgent.ID("sub-1"), subChat = Chat.subAgent(subID)
        c3.subAgents = [SubAgent(id: subID, title: "Sub", state: .working, started: Drawing.now)]
        let docs = ["a", "b", "c", "d"].map { LiveThing(id: .init("m-\($0)"), title: "Doc \($0.uppercased())", chat: .main, reference: "shared:doc-\($0)") }
        let docADup = LiveThing(id: "m-a-2", title: "Doc A2", chat: .main, reference: "shared:doc-a")
        let subs = ["a", "b"].map { LiveThing(id: .init("m-sub-\($0)"), title: "Sub \($0.uppercased())", chat: subChat, reference: "shared:sub-\($0)") }
        c3.main = docs.enumerated().map { i, d in Item(id: Item.ID(d.id.value), at: Drawing.now.addingTimeInterval(Double(i * 10)), .message(Message(.assistant, d.title, live: [d]))) }
        c3.subAgentChats[subID] = subs.enumerated().map { i, d in Item(id: Item.ID(d.id.value), at: Drawing.now.addingTimeInterval(Double(i * 10)), .message(Message(.assistant, d.title, live: [d]))) }
        let m3 = AssistantModel(source: MemorySource(c3), snapshots: cacheOfTheCheck())
        var stopped: [LiveThing.ID] = []; m3.stopsLive = { stopped.append($0) }; await m3.prime()
        m3.show(docs[0]); m3.show(docs[1]); m3.splitIntoStage(docs[0]); m3.splitIntoStage(docADup); m3.splitIntoStage(docs[2]); m3.splitIntoStage(docs[3])
        XCTAssertEqual(m3.stagePanes.map(\.mountKey), [docs[1].mountKey, docs[0].mountKey, docs[2].mountKey])
        m3.closeStagePane(docs[1].mountKey); XCTAssertTrue(m3.stagePanes.map(\.mountKey) == [docs[0].mountKey, docs[2].mountKey] && stopped.isEmpty)
        m3.closeLiveTab(LiveThing.ID(docs[2].mountKey)); try await until { stopped == [LiveThing.ID(docs[2].mountKey)] }
        m3.show(subs[0]); m3.show(subs[1]); m3.closeLiveTab(LiveThing.ID(subs[1].mountKey))
        XCTAssertEqual(m3.stagedLive?.mountKey, subs[0].mountKey)
        m3.closeLiveTab(LiveThing.ID(subs[0].mountKey))
        XCTAssertTrue(m3.stagedLive == nil && m3.openLiveTabs(in: .main).map(\.mountKey) == [docs[0].mountKey, docs[1].mountKey])

        // Optimistic send stands immediately and reconciles without duplicate or notification.
        let s4 = Drawing.source(); let m4 = AssistantModel(source: s4, snapshots: cacheOfTheCheck())
        var told: [Item.ID] = []; m4.told = { item, _ in told.append(item.id) }
        m4.start(); try await until { m4.conversation(.main).isLoaded }
        let before = m4.conversation(.main).items
        m4.drafts[.main] = Draft(text: "are you there"); m4.send(in: .main)
        let drawn = m4.conversation(.main).items
        XCTAssertTrue(drawn.count == before.count + 1 && Array(drawn.dropLast()) == before && drawn.last?.message?.author == .person && drawn.last?.message?.text == "are you there")
        try await until { s4.items().count == before.count + 1 && m4.conversation(.main).items.count == before.count + 1 }
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertTrue(m4.conversation(.main).items.count == before.count + 1 && told.isEmpty && m4.problem == nil)

        // Snapshot cache restores before source speaks, clears on signedOut, another person, and signOut.
        let cache = cacheOfTheCheck(); let first = AssistantModel(source: Drawing.source(), snapshots: cache)
        await first.prime(); first.loadModels(); try await until { first.models == Drawing.models }
        try await until { cache.read()?.keptModels == Drawing.models }
        let kept = try XCTUnwrap(cache.read())
        let again = AssistantModel(source: MemorySource(), snapshots: cache)
        XCTAssertTrue(again.person?.id == Drawing.person.id && again.conversation(.main).items == Drawing.mainChat && again.subAgents == Drawing.subAgents && again.tasks == Drawing.tasks && again.automations == Drawing.automations && again.models == Drawing.models && kept.person == Drawing.person.id)
        await again.prime(); XCTAssertTrue(again.session == .signedOut && again.conversation(.main).items.isEmpty)

        let cache2 = cacheOfTheCheck(); let p2 = AssistantModel(source: Drawing.source(), snapshots: cache2)
        await p2.prime(); try await until { cache2.read() != nil }
        var oc = MemorySource.Content(); oc.session = .signedIn(Person(id: "someone-else", name: "Someone Else", workspace: "another"))
        let other = AssistantModel(source: MemorySource(oc), snapshots: cache2)
        XCTAssertFalse(other.conversation(.main).items.isEmpty); other.start()
        try await until { other.person?.id == "someone-else" && other.conversation(.main).items.isEmpty }
        XCTAssertTrue(other.subAgents.isEmpty && other.tasks.isEmpty && other.automations.isEmpty)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertTrue(cache2.read()?.person != Drawing.person.id && (cache2.read()?.pieces.isEmpty ?? true))

        let cache3 = cacheOfTheCheck(); let p3 = AssistantModel(source: Drawing.source(), snapshots: cache3)
        await p3.prime(); try await until { cache3.read() != nil }
        p3.signOut(); XCTAssertTrue(p3.conversation(.main).items.isEmpty)
        try await until { cache3.read() == nil }
        let afterSignOut = AssistantModel(source: Drawing.source(), snapshots: cache3)
        XCTAssertTrue(afterSignOut.person == nil && afterSignOut.conversation(.main).items.isEmpty)
    }

    func testWhatArrivesIsToldOnceAndWhatWasThereIsNot() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        var told: [Item.ID] = []
        var settled: [Item.ID] = []
        model.told = { item, _ in told.append(item.id) }
        model.settled = { item, _ in settled.append(item.id) }
        model.start()
        try await until { model.conversation(.main).isLoaded }
        XCTAssertEqual(told, [], "what the conversation held before is not news")
        source.post(Drawing.reminder)
        try await until { told == [Drawing.reminder.id] }
        model.answer(Drawing.mayaQuestion.id, with: "send")
        try await until { settled == ["maya"] }
        XCTAssertFalse(try XCTUnwrap(model.conversation(.main).items.first { $0.id == "maya" }).waits)
    }

    func testAPieceItsServerLaterCallsAReminderIsToldThenAndNotAgain() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        var told: [Item.ID] = []
        var settled: [Item.ID] = []
        model.told = { item, _ in told.append(item.id) }
        model.settled = { item, _ in settled.append(item.id) }
        model.start()
        try await until { model.conversation(.main).isLoaded }
        // The assistant's answer arrives as plain words: it is handed on, and nothing is to tell of it.
        var stretch = Item(id: "stretch", at: Date(), .message(Message(.assistant, "Time to stretch.")))
        source.post(stretch)
        try await until { told == ["stretch"] }
        XCTAssertNil(NoticePlan.notice(for: stretch, in: .main))
        // A moment later the person's Tilo says it is their reminder: now it is told.
        stretch.content = .reminder("Time to stretch.")
        source.change(stretch)
        try await until { told == ["stretch", "stretch"] }
        XCTAssertEqual(NoticePlan.notice(for: stretch, in: .main)?.kind, .reminder)
        XCTAssertEqual(settled, [])
        // What changes on it afterwards without making another kind of thing of it is not told again.
        stretch.isImportant = true
        source.change(stretch)
        try await until { settled == ["stretch"] }
        XCTAssertEqual(told, ["stretch", "stretch"])
    }

    func testWhatDidNotNotifyIsListedOnceWhatInsistsIsToldAgainAndNewOffersAreBroughtWithoutTelling() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        var told: [Item.ID] = []
        var settled: [Item.ID] = []
        var offered: [Item.ID] = []
        model.told = { item, _ in told.append(item.id) }
        model.settled = { item, _ in settled.append(item.id) }
        model.offered = { item, _ in offered.append(item.id) }
        model.start()
        try await until { model.conversation(.main).isLoaded }
        // A report arrives as plain words; a moment later the person's Tilo says why it did not notify.
        var report = Item(id: "sorted", at: Date(), .report("Nine mails sorted."))
        source.post(report)
        try await until { told == ["sorted"] }
        XCTAssertNil(NoticePlan.notice(for: report, in: .main))
        report.keptQuiet = Quiet.line(about: "", code: "no-rule")
        source.change(report)
        try await until { told == ["sorted", "sorted"] }
        XCTAssertEqual(NoticePlan.notice(for: report, in: .main)?.interrupts, false)
        // The person makes it insist, so it is to reach them after all: now it is told to them.
        report.keptQuiet = nil
        report.isImportant = true
        source.change(report)
        try await until { told == ["sorted", "sorted", "sorted"] }

        // A reminder that insists is told again each time it is raised, and for nothing else.
        var reminder = Drawing.reminder
        source.post(reminder)
        try await until { told.count == 4 }
        reminder.raised = 1
        source.change(reminder)
        try await until { told.count == 5 }
        reminder.isImportant = true
        source.change(reminder)
        try await until { settled == ["remind-jonas"] }
        // Once the person saw it, the count is gone, and nothing is told for that.
        reminder.raised = 0
        source.change(reminder)
        try await until { settled == ["remind-jonas", "remind-jonas"] }
        XCTAssertEqual(told.count, 5)

        // What is offered with a question that was told already is brought to its notice, and not told again.
        var asked = try XCTUnwrap(model.conversation(.main).items.first { $0.id == "maya" })
        asked.offers = [Offer(id: "send", title: "Send it", isMain: true)]
        source.change(asked)
        try await until { offered == ["maya"] }
        XCTAssertEqual(told.count, 5)
        // The press goes to the source as the person's own, and what is not offered is refused there.
        model.press("send", of: "maya", in: .main)
        try await until { source.pressed == [MemorySource.Press(offer: "send", item: "maya", chat: .main)] }
        XCTAssertNil(model.problem)
        model.press("gone", of: "maya", in: .main)
        try await until { model.problem == "This is no longer offered." }
        // Answered, it offers nothing more: that settles it, and nothing is brought.
        asked.offers = []
        if case .question(var question) = asked.content {
            question.answer = "send"
            asked.content = .question(question)
        }
        source.change(asked)
        try await until { settled.last == "maya" }
        XCTAssertEqual(offered, ["maya"])
    }

    func testWhatCameWhileThePersonWasAwayIsHeldAndFollowsItsSource() async throws {
        var content = Drawing.content()
        content.sinceLeft = Drawing.sinceLeft
        let source = MemorySource(content, now: { Drawing.now })
        let primed = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        await primed.prime()
        XCTAssertEqual(primed.sinceLeft, Drawing.sinceLeft)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        XCTAssertNil(model.sinceLeft)
        model.start()
        try await until { model.sinceLeft == Drawing.sinceLeft }
        source.setSinceLeft(nil)
        try await until { model.sinceLeft == nil }
        // A source that keeps no such count says nothing of it.
        let plain = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        await plain.prime()
        XCTAssertNil(plain.sinceLeft)
    }

    func testSetupSurfacesTheOfferedFallbackAndCurrentModelWithoutReorderingTheMenu() {
        var list = ["gpt-4.1", "gpt-4.1-2025-04-14", "gpt-4.1-mini", "gpt-6.2-sol"].map {
            ModelChoice(id: .init("p-7/\($0)"), name: $0, provider: "Studio")
        }
        let original = list.map(\.id)
        XCTAssertEqual(SetupModelPicks(list).rows.map(\.id), Array(original.prefix(3)))
        list[3].isSetupFallback = true
        XCTAssertEqual(SetupModelPicks(list).rows.map(\.id), [original[3], original[0], original[1]])
        XCTAssertNil(SetupModelPicks(list).current)
        list[3].isRequestModel = true
        XCTAssertEqual(SetupModelPicks(list).rows.count, 3)
        XCTAssertEqual(SetupModelPicks(list).current, original[3])
        XCTAssertEqual(list.map(\.id), original)
        list[3].isRequestModel = false
        var other = ModelChoice(id: "p-8/gpt-6.2-sol", name: list[3].name, provider: "Other")
        other.isRequestModel = true
        list.append(other)
        XCTAssertEqual(SetupModelPicks(list).rows.map(\.id), [original[3], other.id, original[0]])
        XCTAssertEqual(SetupModelPicks(list).current, other.id)
        list[2].isRecommended = true
        XCTAssertEqual(SetupModelPicks(list).rows.map(\.id), [other.id, original[2]])
        list[4].isEnabled = false
        XCTAssertEqual(SetupModelPicks(list).rows.map(\.id), [original[2]])
        XCTAssertNil(SetupModelPicks(list).current)
    }

    #if os(macOS)
    func testRevisitingSetupOnlyChoosesAfterAPress() async throws {
        var content = MemorySource.Content()
        content.session = .signedIn(Drawing.person)
        content.models = [ModelChoice(id: "p-7/m", name: "One", provider: "Studio"),
                          ModelChoice(id: "p-8/m", name: "One", provider: "Other")]
        content.models[1].isRequestModel = true
        content.supervision.model = "One"
        let source = Recording(MemorySource(content))
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        await model.prime()
        model.macContext = MacContextState(isSupported: true, hasCompletedOnboardingStep: false)
        model.stepBackInSetup()
        await model.modelLoad?.value
        model.returnFromSetupBackStep()
        model.stepBackInSetup()
        XCTAssertNil(SetupModelPicks(model.models).current)
        await model.modelLoad?.value
        let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 1180, height: 1084), [.borderless])
        defer { window.contentView = nil; window.close() }
        window.contentView = NSHostingView(rootView: AssistantRoot(model: model) { MacWindow() })
        let drive = Drive(window)
        await drive.settle(300)
        XCTAssertFalse(try XCTUnwrap(drive.nodes("One, Studio").first).isSelected)
        XCTAssertTrue(try XCTUnwrap(drive.nodes("One, Other").first).isSelected)
        XCTAssertEqual(source.calls("choose"), [])
        drive.press("One, Studio", role: "AXButton")
        await drive.until("the selected provider and both kinds of work") { !source.calls("choose").isEmpty }
        XCTAssertEqual(source.calls("choose"), ["choose(p-7/m, request+task)"])
    }
    #endif

    func testTheModelStepNamesAProviderOnlyWhereThatSaysSomething() {
        let one = [ModelChoice(id: "a/large", name: "Large", provider: "Anthropic"), ModelChoice(id: "a/small", name: "Small", provider: "Anthropic")]
        let two = one + [ModelChoice(id: "o/large", name: "Large", provider: "OpenRouter")]
        XCTAssertEqual(ModelCard.note(chosen: nil, among: one), "Anthropic")
        XCTAssertEqual(ModelCard.note(chosen: nil, among: two), "", "of two providers the box names neither before a model is chosen")
        XCTAssertEqual(ModelCard.note(chosen: two[2], among: two), "OpenRouter")
        XCTAssertEqual(ModelCard.note(chosen: two[0], among: two), "Anthropic")
        XCTAssertEqual(ModelCard.providers(of: two), ["Anthropic", "OpenRouter"])
        XCTAssertEqual(ModelCard.note(chosen: nil, among: []), "")
    }

    func testASecretIsHandedOnAndHeldNowhere() async throws {
        var content = Drawing.content()
        content.main = Drawing.secretPiece
        let source = MemorySource(content)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.conversation(.main).isLoaded }
        let kept = await model.keep(Secret("correct horse battery staple"), for: "linkedin")
        XCTAssertTrue(kept)
        try await until { model.conversation(.main).items.first?.content.secret?.state == .kept }
        var held = ""
        dump(model.conversations, to: &held)
        dump(model.drafts, to: &held)
        XCTAssertFalse(held.contains("correct") || held.contains("staple"))
        XCTAssertEqual(source.kept(for: "linkedin")?.handOver(), "correct horse battery staple")
        let again = await model.keep(Secret("another"), for: "linkedin")
        XCTAssertFalse(again)
        XCTAssertNotNil(model.problem)
    }

    func testATasksRepliesOpenUnderItsLineAndArePutAwayAgain() async throws {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.conversation(.main).isLoaded }
        XCTAssertTrue(model.openReplies.isEmpty)
        model.toggleReplies(of: "maya", under: "maya", in: .main)
        try await until { model.openReplies["maya"] != nil }
        XCTAssertEqual(model.openReplies["maya"], Drawing.mayaReplies)
        XCTAssertEqual(model.conversation(.main).items, Drawing.mainChat, "the replies are no pieces of the conversation")
        model.toggleReplies(of: "maya", under: "maya", in: .main)
        XCTAssertNil(model.openReplies["maya"], "the same press puts them away, at once")
        // A task with none to show opens on nothing, and says so by holding none.
        model.toggleReplies(of: "morning-rundown", under: "rundown-1", in: .main)
        try await until { model.openReplies["rundown-1"] != nil }
        XCTAssertEqual(model.openReplies["rundown-1"], [])
    }

    func testRepliesThatCannotBeFetchedOpenNothingAndSayWhy() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.conversation(.main).isLoaded }
        source.set(.unreachable)
        model.toggleReplies(of: "maya", under: "maya", in: .main)
        try await until { model.problem != nil }
        XCTAssertEqual(model.problem, AssistantWords.unreachable.said)
        XCTAssertNil(model.openReplies["maya"])
    }

    func testWordsWithNoLinkInThemPairNothing() async {
        let model = AssistantModel(source: MemorySource(), snapshots: cacheOfTheCheck())
        await model.prime()
        model.pair(with: "nothing to open here")
        XCTAssertEqual(model.problem, AssistantWords.noLink.said)
        model.pair(with: "12345", scanned: true)
        XCTAssertEqual(model.problem, AssistantWords.codeNoLink.said)
        XCTAssertEqual(model.session, .signedOut)
    }

    func testALinkWhereTiloDoesNotAnswerLeavesTheDeviceOutAndSaysSo() async throws {
        let model = AssistantModel(source: MemorySource(), snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.session == .signedOut }
        model.pair(with: "https://tilo.example/pair#abc")
        try await until { model.problem != nil }
        XCTAssertEqual(model.problem, AssistantWords.unreachable.said)
        XCTAssertEqual(model.session, .signedOut)
    }

    /// A pairing that ends before the device is anybody's leaves it at its way in, and the way
    /// in says Tilo's own sentence for why, until another link is taken.
    func testAPairingThatEndsSaysTilosOwnSentenceAtTheWayInUntilAnotherLinkIsTaken() async throws {
        var content = MemorySource.Content()
        content.pairsAs = Drawing.person
        content.pairingAsk = PairingAsk(heading: "Add this device?", said: ["Whose devices this one joins.", "Which server adds it."],
                                        go: "Add this device", stop: "Stop", site: "https://tilo.example")
        let source = MemorySource(content)
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start()
        try await until { model.session == .signedOut }
        XCTAssertNil(model.problem)
        let why = "Lounge no longer exists. It was reset since this browser last opened it."
        source.endPairing(saying: why)
        try await until { model.problem == why }
        XCTAssertEqual(model.session, .signedOut, "a pairing that ended leaves the device at its way in")
        // Another link is taken: what the last pairing ended with is said no more.
        model.pair(with: "https://tilo.example/pair#abc")
        try await until { if case .asked = model.session { true } else { false } }
        try await until { model.problem == nil }
    }

    func testThePanelKeepsSeparateVisibilityForMainAndSubAgentChats() {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        XCTAssertTrue(model.showsPanel)
        model.open(.subAgent("usage-drop"))
        #if os(macOS)
        XCTAssertTrue(model.showsPanel)
        model.openedTask.open("maya")
        #else
        XCTAssertFalse(model.showsPanel)
        #endif
        model.showTasks(.scheduled)
        XCTAssertTrue(model.showsPanel)
        XCTAssertEqual(model.panelTab, .scheduled)
        #if os(macOS)
        XCTAssertEqual(model.chat, .main)
        XCTAssertNil(model.openedTask.id)
        #endif
        model.open(.main)
        XCTAssertTrue(model.showsPanel)
        model.showsPanel = false
        model.open(.subAgent("usage-drop"))
        XCTAssertTrue(model.showsPanel)
    }

    func testChangingWhatItSetUpBeginsWithItsNameInTheField() {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        model.place = .assistantView
        model.begin("Morning rundown: ")
        XCTAssertEqual(model.place, .chat(.main))
        XCTAssertEqual(model.drafts[.main]?.text, "Morning rundown: ")
        XCTAssertEqual(model.fieldCalls, 1)
        // What the person had begun is theirs: it is not written over.
        model.begin("Something else: ")
        XCTAssertEqual(model.drafts[.main]?.text, "Morning rundown: ")
    }

    func testAMessageNoTurnTakesUpInTimeGetsOneQuietLineWhichGoesWhenTheTurnBegins() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.takeUpPatience = .milliseconds(150)
        model.start()
        try await until { model.conversation(.main).isLoaded }
        model.drafts[.main] = Draft(text: "Are you there?")
        model.send(in: .main)
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 1 }
        XCTAssertFalse(model.isNotTakenUp(.main), "the line stood before any time had passed")
        try await until { model.isNotTakenUp(.main) }
        XCTAssertEqual(AssistantWords.notTakenUp.said, "Tilo has not taken this up yet.")
        // The turn begins: the line goes, and does not come back while or after the answer is written.
        source.setAnswering(true)
        try await until { !model.isNotTakenUp(.main) }
        source.post(Item(id: "there", at: Date(), .message(Message(.assistant, "I am."))))
        source.setAnswering(false)
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 2 }
        try await Task.sleep(for: .milliseconds(350))
        XCTAssertFalse(model.isNotTakenUp(.main))
    }

    func testAMessageATurnTakesUpInTimeGetsNoLineAndNeitherDoesOneThatIsAnsweredAtOnce() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.takeUpPatience = .milliseconds(200)
        model.start()
        try await until { model.conversation(.main).isLoaded }
        // A turn takes her message up before the time is over, and is still at work when it is.
        model.drafts[.main] = Draft(text: "One.")
        model.send(in: .main)
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 1 }
        source.setAnswering(true)
        try await Task.sleep(for: .milliseconds(450))
        XCTAssertFalse(model.isNotTakenUp(.main), "a message a turn is at work on was said not to be taken up")
        // The turn ends without a word of its own: nothing is said of the message then either.
        source.setAnswering(false)
        try await Task.sleep(for: .milliseconds(350))
        XCTAssertFalse(model.isNotTakenUp(.main))
        // An answer that comes whole, with no word that it was being written, is the turn as well.
        model.drafts[.main] = Draft(text: "Two.")
        model.send(in: .main)
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 2 }
        source.post(Item(id: "two", at: Date(), .message(Message(.assistant, "Two it is."))))
        try await Task.sleep(for: .milliseconds(450))
        XCTAssertFalse(model.isNotTakenUp(.main))
        source.setAnswering(false)
    }

    func testWhatSheWritesAgainBeginsTheWaitAnewAndTheLineStandsUnderHerNewestMessage() async throws {
        let source = Drawing.source()
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.takeUpPatience = .milliseconds(300)
        model.start()
        try await until { model.conversation(.main).isLoaded }
        model.drafts[.main] = Draft(text: "One.")
        model.send(in: .main)
        try await until { model.isNotTakenUp(.main) }
        // She writes again: the line goes with the wait for the message before, and comes again after its time.
        model.drafts[.main] = Draft(text: "Two.")
        model.send(in: .main)
        try await until { model.conversation(.main).items.count == Drawing.mainChat.count + 2 }
        XCTAssertFalse(model.isNotTakenUp(.main))
        try await until { model.isNotTakenUp(.main) }
        source.setAnswering(false)
    }
}

/// The drawing's signs and colours, as the views are given them.
@MainActor
final class LookTests: XCTestCase {
    func testEverySignIsTheDrawingsPathInsideItsSquare() {
        for sign in Sign.allCases {
            let bounds = sign.path(side: 16).boundingRect
            XCTAssertFalse(bounds.isEmpty, sign.rawValue)
            XCTAssertTrue(CGRect(x: 0, y: 0, width: 16, height: 16).insetBy(dx: -0.01, dy: -0.01).contains(bounds), sign.rawValue)
        }
        // An arc as a drawing writes it: half a circle of radius 4 under its two ends.
        let arc = SVGPath.path("M4 8a4 4 0 0 0 8 0").boundingRect
        XCTAssertEqual(arc.minX, 4, accuracy: 0.01)
        XCTAssertEqual(arc.maxX, 12, accuracy: 0.01)
        XCTAssertEqual(arc.minY, 8, accuracy: 0.01)
        XCTAssertEqual(arc.maxY, 12, accuracy: 0.01)
        // Numbers written against one another, and a smooth curve after a curve.
        let eye = SVGPath.path("M2 8s2.2-4 6-4 6 4 6 4-2.2 4-6 4-6-4-6-4z").boundingRect
        XCTAssertEqual(eye.minX, 2, accuracy: 0.01)
        XCTAssertEqual(eye.maxX, 14, accuracy: 0.01)
        XCTAssertEqual(eye.midY, 8, accuracy: 0.01)
    }

    func testTheColoursAreTheDrawings() throws {
        let space = try XCTUnwrap(CGColorSpace(name: CGColorSpace.sRGB))
        func parts(_ colour: PlatformColor) throws -> [Int] {
            let rgb = try XCTUnwrap(colour.cgColor.converted(to: space, intent: .defaultIntent, options: nil)?.components)
            return rgb.prefix(3).map { Int(($0 * 255).rounded()) }
        }
        // `--asst` is written in the drawing as it is here; the others were turned from OKLCH once.
        XCTAssertEqual(try parts(Token.asst.platform(.light)), [0x2a, 0x3f, 0xd1])
        XCTAssertEqual(try parts(Token.asst.platform(.dark)), [0x7f, 0x90, 0xff])
        XCTAssertEqual(try parts(Token.ink.platform(.light)), [0x14, 0x16, 0x19])
        XCTAssertEqual(try parts(Token.content.platform(.dark)), [0x14, 0x16, 0x19])
        XCTAssertEqual(Token.clear.platform(.light).cgColor.alpha, 0)
    }

    func testAChatIsNamedAndFoundAgainForANotification() {
        for chat in [Chat.main, .subAgent("usage-drop")] {
            XCTAssertEqual(Teller.chat(Teller.name(chat)), chat)
        }
        XCTAssertNil(Teller.chat("elsewhere"))
        XCTAssertNil(Teller.chat(nil))
    }

    func testAPiecesNoticeIsKeptUnderTheNameAPushGivesItWhereItHasOne() {
        var item = Item(id: .init("m-1"), at: Date(timeIntervalSince1970: 0), .reminder("Stretch"))
        XCTAssertEqual(Teller.request(item), "assistant-m-1")
        // Told of while the app is closed, the push and the app's own notice are one notice.
        item.toldAs = "rf-qsLfA_59buuS5z2pKfA"
        XCTAssertEqual(Teller.request(item), "rf-qsLfA_59buuS5z2pKfA")
    }

    func testALiveActivitysPressLeadsToWhatItWasAbout() throws {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        LiveLink.open(try XCTUnwrap(LiveLink.url(for: "sub-agent-usage-drop")), in: model)
        XCTAssertEqual(model.place, .chat(.subAgent("usage-drop")))
        LiveLink.open(try XCTUnwrap(LiveLink.url(for: "reminder-remind-jonas")), in: model)
        XCTAssertEqual(model.place, .chat(.main))
        XCTAssertEqual(model.panelTab, .scheduled)
        LiveLink.open(try XCTUnwrap(LiveLink.url(for: "brief-brief")), in: model)
        XCTAssertEqual(model.shownItem, "brief")
        // An address that is not the app's own changes nothing.
        model.place = .assistantView
        LiveLink.open(try XCTUnwrap(URL(string: "https://example.com/live/task-maya")), in: model)
        XCTAssertEqual(model.place, .assistantView)
    }

    func testOptimisticSendDoesNotInvertOrderWhenServerMessageArrivesBeforeEcho() async throws {
        var c = MemorySource.Content(); c.session = .signedIn(Drawing.person)
        let first = Item(id: "m1", at: Drawing.now.addingTimeInterval(-60), .message(Message(.assistant, "Welcome")))
        c.main = [first]
        let source = MemorySource(c, now: { Drawing.now }); let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        model.start(); try await until { model.conversation(.main).isLoaded }
        model.drafts[.main] = Draft(text: "Connect my calendar"); model.send(in: .main)
        XCTAssertTrue(model.conversation(.main).items.count == 2 && model.conversation(.main).items.last?.id.value.hasPrefix("local-") == true)

        let card = Item(id: "m2-card", at: Drawing.now.addingTimeInterval(-5), .question(Question(id: "m2-card", text: "Which account?", choices: [])))
        source.post(card, in: .main); try await until { model.conversation(.main).items.contains { $0.id == "m2-card" } }
        try await until { model.conversation(.main).items.allSatisfy { !$0.id.value.hasPrefix("local-") } }
        let items = model.conversation(.main).items
        XCTAssertTrue(items.count == 3 && items[0].id == "m1" && items[1].message?.text == "Connect my calendar" && items[2].id == "m2-card")

        var notified: [Item.ID] = []; model.told = { item, _ in notified.append(item.id) }
        let inserted = Item(id: "m1#event:e1", at: Drawing.now.addingTimeInterval(-59), .reminder("Morning brief"))
        source.replace([first, inserted, card, items[1]], in: .main)
        try await until { model.conversation(.main).items.map(\.id) == [first.id, inserted.id, card.id, items[1].id] }
        XCTAssertEqual(notified, [inserted.id])
    }
}
