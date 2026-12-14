#if os(macOS)
import AppKit
import AssistantCore
@testable import AssistantUI
import SwiftUI
import XCTest

/// Exercise the same entry points as Spotlight, Carbon and the menu bar, with
/// no global shortcuts registered and no access to the desktop or microphone.
@MainActor
final class DesktopLayerTests: XCTestCase {
    private let window = WindowTarget(owner: 11, number: 7, application: "Writer")
    private let snapshot = WindowSnapshot(application: "Writer", title: "Outline", png: Data([1, 2, 3]))
    private let owner = Person(id: "ada", name: "Ada", workspace: "Studio", workspaceID: "studio-1")

    private func started(_ items: [Item] = [], files: [Attachment.ID: URL] = [:]) async throws -> (DesktopLayer, MemorySource) {
        var content = MemorySource.Content()
        content.session = .signedIn(owner)
        content.main = items
        content.files = files
        let source = MemorySource(content)
        let scratch = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: false)
        addTeardownBlock { try? FileManager.default.removeItem(at: scratch) }
        let model = AssistantModel(source: source, snapshots: SnapshotCache(file: scratch.appending(path: "session.json")))
        model.start()
        try await until { model.person != nil && model.conversation(.main).isLoaded && model.setup == .ready }
        return (DesktopLayer(model: model), source)
    }

    private func until(file: StaticString = #filePath, line: UInt = #line, _ condition: () -> Bool) async throws {
        for _ in 0..<300 {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("The desktop layer did not reach the expected state", file: file, line: line)
        throw CancellationError()
    }

    func testTypingAndReturnInTheRealPromptResizeAndSendOnceOffscreen() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (layer, _) = try await started()
        layer.begin(.ask, target: nil)
        let frame = CGRect(x: 0, y: 0, width: 720, height: 735)
        let window = HeldWindow.make(frame, [.borderless])
        let drive = Drive(window)
        var size = CGSize.zero
        let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { size = $0 }
            .frame(width: frame.width, height: frame.height))
        window.contentView = host
        defer { layer.dismiss(); window.contentView = nil; window.close() }
        func field(in root: NSView) -> FieldTextView? {
            if let text = root as? FieldTextView { return text }
            for child in root.subviews { if let text = field(in: child) { return text } }
            return nil
        }
        await drive.until("the prompt to be ready") { field(in: host) != nil && size.height == 112 }
        let editor = try XCTUnwrap(field(in: host))
        XCTAssertTrue(window.makeFirstResponder(editor))
        let words = "Please draft\nthree short\nlines"
        drive.type(words)
        await drive.settle()
        XCTAssertEqual(layer.text, words)
        XCTAssertGreaterThan(size.height, 112)
        XCTAssertTrue(layer.conversation.items.isEmpty)
        drive.key("\r", code: 36)
        try await until { layer.page == .conversation(.main) && layer.conversation.items.count == 1 }
        XCTAssertEqual(layer.conversation.items.first?.message?.text, words)
        XCTAssertTrue(layer.draft.isEmpty)
    }

    func testOnePressDoesOneThingEvenWithAutoRepeat() async throws {
        let keys = DesktopKeys()
        defer { keys.remove() }
        var events: [DesktopCommand] = []
        var releases = 0
        keys.run = { events.append($0) }
        keys.release = { releases += 1 }
        keys.receive(.ask, down: true)
        keys.receive(.ask, down: true)
        keys.receive(.ask, down: false)
        keys.receive(.ask, down: false)
        XCTAssertEqual(events, [.ask])
        keys.receive(.ask, down: true)
        try await until { events.contains(.talk) }
        keys.receive(.ask, down: true)
        keys.receive(.ask, down: false)
        keys.receive(.capture, down: true)
        keys.receive(.capture, down: true)
        keys.receive(.capture, down: false)
        XCTAssertEqual(events, [.ask, .talk, .capture])
        XCTAssertEqual(releases, 1)
    }

    func testPanelRemainsOnTheSelectedDisplayWithDockAndNegativeOrigin() {
        let screen = CGRect(x: 0, y: 0, width: 1440, height: 900)
        let layout = DesktopPlacement(screen: screen, visible: screen.insetBy(dx: 0, dy: 28))
        XCTAssertEqual(layout.rect(for: .init(width: 568, height: 112), nearMenu: false),
                       CGRect(x: 436, y: 114, width: 568, height: 112))
        let secondary = CGRect(x: -800, y: -450, width: 800, height: 450)
        let visible = CGRect(x: -733, y: -450, width: 733, height: 424)
        let small = DesktopPlacement(screen: secondary, visible: visible)
        for menu in [true, false] {
            let frame = small.rect(for: .init(width: 1000, height: 640), nearMenu: menu)
            XCTAssertTrue(visible.insetBy(dx: 11, dy: 11).contains(frame))
        }
    }

    func testWindowSelectionSkipsDecorationAndNeverBorrowsAnotherAppsWindow() {
        let document = CGRect(x: 80, y: 70, width: 1050, height: 735)
        func row(_ pid: pid_t, _ id: CGWindowID, _ bounds: CGRect, layer: Int = 0) -> WindowTarget.Candidate {
            .init(owner: pid, number: id, layer: layer, alpha: 1, bounds: bounds, title: "")
        }
        let list = [row(3, 10, document), row(11, 11, document, layer: 5),
                    row(11, 12, CGRect(x: 80, y: 70, width: 1050, height: 12)), row(11, 7, document)]
        XCTAssertEqual(WindowTarget.select(owner: 11, from: list), 7)
        XCTAssertNil(WindowTarget.select(owner: 42, from: list))
    }

    func testCaptureRequiresPermissionAndAnExplicitSendAndCanBeInspectedAndRemoved() async throws {
        let (layer, _) = try await started()
        layer.begin(.ask, target: window)
        layer.text = "Review this"
        layer.takeWindow = { _ in throw WindowSnapshot.Failure.permission }
        layer.perform(.capture)
        try await until { layer.captureFailure == .permission }
        XCTAssertFalse(layer.capturing)
        layer.escape()
        XCTAssertTrue(layer.showing)
        layer.takeWindow = { [window, snapshot] target in
            XCTAssertEqual(target, window)
            return snapshot
        }
        layer.perform(.capture)
        try await until { layer.snapshot != nil }
        layer.inspecting = true
        layer.escape()
        XCTAssertEqual(layer.snapshot?.title, "Outline")
        XCTAssertEqual(layer.text, "Review this")
        XCTAssertTrue(layer.draft.files.isEmpty)
        XCTAssertTrue(layer.conversation.items.isEmpty)
        layer.dismiss()
        XCTAssertNil(layer.snapshot)
        layer.begin(.capture, target: window)
        try await until { layer.snapshot != nil }
        layer.submit()
        try await until { layer.conversation.items.first?.id.value.hasPrefix("local-") == false }
        let message = try XCTUnwrap(layer.conversation.items.first?.message)
        XCTAssertEqual(message.text, "Review this")
        XCTAssertEqual(message.attachments.map(\.name), ["Writer window.png"])
        XCTAssertNil(layer.snapshot)
        XCTAssertTrue(layer.draft.isEmpty)
    }

    func testExpansionCarriesTheWindowAndDraftWithoutSendingToEitherChat() async throws {
        let (layer, _) = try await started()
        layer.takeWindow = { [snapshot] _ in snapshot }
        layer.begin(.capture, target: window)
        try await until { layer.snapshot != nil }
        layer.text = "Review this"
        layer.perform(.shortcuts)
        layer.back()
        layer.expand()
        let main = try XCTUnwrap(layer.model.drafts[.main])
        XCTAssertEqual(main.text, "Review this")
        XCTAssertEqual(main.files.first?.snapshot, snapshot.png)
        XCTAssertTrue(layer.model.conversation(.main).items.isEmpty)
        layer.begin(.newChat, target: window)
        layer.text = "Other conversation"
        layer.expand()
        try await until { !layer.showing }
        let chat = try XCTUnwrap(layer.model.chat)
        XCTAssertNotEqual(chat, .main)
        XCTAssertEqual(layer.model.drafts[chat]?.text, "Other conversation")
        XCTAssertEqual(layer.model.drafts[chat]?.files, [])
        XCTAssertTrue(layer.model.conversation(chat).items.isEmpty)
        XCTAssertEqual(layer.model.drafts[.main], main)
    }

    func testResultAfterDismissalCannotEnterTheNextChat() async throws {
        let (layer, _) = try await started()
        var pending: CheckedContinuation<WindowSnapshot, Never>?
        layer.takeWindow = { _ in await withCheckedContinuation { pending = $0 } }
        layer.begin(.capture, target: window)
        try await until { pending != nil }
        layer.dismiss()
        layer.begin(.newChat, target: window)
        pending?.resume(returning: snapshot)
        await Task.yield()
        XCTAssertNil(layer.snapshot)
        XCTAssertFalse(layer.canSubmit)
        layer.dismiss()
        layer.begin(.capture, target: nil)
        XCTAssertEqual(layer.captureFailure, .unavailable)
    }

    func testNewChatKeepsTheOriginalDraftAndExpandsIntoTheSameConversation() async throws {
        let (layer, _) = try await started()
        layer.begin(.ask, target: nil)
        layer.text = "Unsent in main"
        layer.perform(.newChat)
        XCTAssertTrue(layer.text.isEmpty)
        layer.text = "Schedule review"
        layer.submit()
        layer.submit()
        try await until { layer.model.threads.count == 1 && !layer.conversation.items.isEmpty }
        let thread = try XCTUnwrap(layer.model.recentThreads.first)
        XCTAssertEqual(thread.title, "Schedule review")
        XCTAssertEqual(layer.page, .conversation(.thread(thread.id)))
        XCTAssertEqual(layer.conversation.items.count, 1)
        XCTAssertEqual(layer.model.drafts[.main]?.text, "Unsent in main")
        XCTAssertEqual(layer.model.conversation(.main).items, [])
        layer.expand()
        XCTAssertEqual(layer.model.chat, .thread(thread.id))
        XCTAssertFalse(layer.showing)
        layer.begin(.recent, target: nil)
        XCTAssertEqual(layer.recent.first, .thread(thread.id))
        layer.perform(.main)
        XCTAssertEqual(layer.text, "Unsent in main")
    }

    func testVoiceIsEditableNeverAutoSendsAndEscapeDiscardsPartialSpeech() async throws {
        let (layer, _) = try await started()
        let input = TestVoice()
        layer.makeRecording = { input }
        layer.begin(.ask, target: nil)
        layer.text = "Draft"
        layer.perform(.talk)
        try await until { layer.voice == .listening }
        input.heard("tentative")
        input.level(0.7)
        XCTAssertEqual(layer.levels.last, 0.7)
        XCTAssertEqual(layer.transcript, "tentative")
        layer.escape()
        XCTAssertTrue(input.cancelled)
        XCTAssertEqual(layer.voice, .off)
        input.heard("stale")
        XCTAssertEqual(layer.text, "Draft")
        XCTAssertTrue(layer.transcript.isEmpty)
        layer.perform(.talk)
        try await until { layer.voice == .listening }
        layer.finishVoice()
        try await until { layer.voice == .off }
        XCTAssertEqual(layer.text, "Draft a reply to Maya.")
        XCTAssertTrue(layer.conversation.items.isEmpty)
    }

    func testOfflineAndPermissionFailuresKeepTheDraft() async throws {
        let (layer, source) = try await started()
        layer.begin(.ask, target: window)
        layer.text = "Keep this"
        let voice = TestVoice()
        voice.denied = true
        layer.makeRecording = { voice }
        layer.startVoice()
        try await until { layer.explanation != nil }
        XCTAssertEqual(layer.voice, .off)
        XCTAssertTrue(voice.cancelled)
        source.set(Reach.unreachable)
        try await until { layer.offline }
        layer.submit()
        XCTAssertEqual(layer.text, "Keep this")
        XCTAssertTrue(layer.conversation.items.isEmpty)
    }

    func testBriefResourcesAreReachableFromUpdatesAndLastArtifact() async throws {
        let sheet = Attachment(id: "sheet", name: "October.csv", type: "public.comma-separated-values-text")
        let file = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString + ".csv")
        let item = Item(id: "brief", at: Date(), .brief(Brief(title: "Figures", text: "Check October.", attachments: [sheet])))
        let (layer, _) = try await started([item], files: [sheet.id: file])
        layer.begin(.updates, target: nil)
        XCTAssertEqual(layer.updates.first?.item.id, item.id)
        layer.perform(.artifact)
        try await until { layer.page == .preview(sheet, file, .main) }
        layer.back()
        XCTAssertEqual(layer.page, .updates)
        var scheduled: (Item.ID, Chat, TimeInterval)?
        layer.snooze = { item, chat, interval in scheduled = (item.id, chat, interval) }
        layer.remindLater(item, in: .main)
        try await until { !layer.showing }
        XCTAssertEqual(scheduled?.0, item.id)
        XCTAssertEqual(scheduled?.1, .main)
        XCTAssertEqual(scheduled?.2, 600)
    }

    func testLiveViewsDeduplicateAndRecentArtifactsSkipMyOwnAttachments() async throws {
        let thing = try XCTUnwrap(DesktopApp.all.first?.primary(in: .main))
        let brief = Brief(title: "Figures", text: "Check October.", live: [thing])
        let file = Attachment(id: "own", name: "Mine", type: "public.data")
        let (layer, _) = try await started([
            Item(id: "brief", at: Date(), .brief(brief)),
            Item(id: "sent", at: Date().addingTimeInterval(1), .message(Message(.person, "Thanks", attachments: [file]))),
        ])
        layer.model.show(thing)
        layer.begin(.live, target: nil)
        XCTAssertEqual(layer.liveViews.map(\.mountKey), [thing.mountKey])
        layer.perform(.artifact)
        XCTAssertEqual(layer.page, .detail(thing))
        layer.expand()
        XCTAssertEqual(layer.model.stagedLive?.mountKey, thing.mountKey)
    }

    func testAQuestionAnsweredElsewhereCannotBeAnsweredAgain() async throws {
        let choice = Choice(id: "deck", title: "Board deck")
        let question = Question(id: "choose", text: "Which deck?", choices: [choice])
        let item = Item(id: "item", at: Date(), .question(question))
        let (layer, source) = try await started([item])
        layer.begin(.updates, target: nil)
        layer.go(.item(item.id, .main))
        try await source.answer(question.id, with: choice.id)
        try await until { layer.notice(item.id, in: .main)?.waits == false }
        layer.respond(to: item, in: .main, choice: choice)
        XCTAssertFalse(layer.busy)
        XCTAssertEqual(layer.page, .item(item.id, .main))
    }

    func testSwitchingWorkspacesCancelsRecordingAndDropsPrivateDrafts() async throws {
        let (layer, source) = try await started()
        layer.begin(.ask, target: window)
        layer.text = "Private"
        layer.perform(.newChat)
        layer.text = "Another draft"
        let voice = TestVoice()
        layer.makeRecording = { voice }
        layer.startVoice()
        try await until { layer.voice == .listening }
        source.set(Session.signedIn(Person(id: owner.id, name: owner.name, workspace: owner.workspace, workspaceID: "studio-2")))
        try await until { layer.model.person?.workspaceID == "studio-2" }
        layer.followSession()
        XCTAssertTrue(voice.cancelled)
        XCTAssertFalse(layer.showing)
        XCTAssertTrue(layer.model.drafts.isEmpty)
        XCTAssertTrue(layer.fresh.isEmpty)
        XCTAssertNil(layer.target)
    }
}

@MainActor
private final class TestVoice: DesktopRecording {
    var heard: (String) -> Void = { _ in }
    var level: (Double) -> Void = { _ in }
    var ended: () -> Void = {}
    var cancelled = false
    var denied = false
    func start() async throws {
        cancelled = false
        if denied { throw SourceProblem.refused("No audio") }
    }
    func finish() async throws -> String { " a reply to Maya. " }
    func cancel() { cancelled = true }
}
#endif
