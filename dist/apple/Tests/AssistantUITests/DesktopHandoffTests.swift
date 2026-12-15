#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class DesktopHandoffTests: XCTestCase {
    private let owner = Person(id: "una", name: "Una", workspace: "Atelier", workspaceID: "atelier-1")
    private let window = CaptureWindow(id: 17, owner: 5, application: "Atelier", title: "Indigo Harbour",
                                       frame: CGRect(x: 0, y: 0, width: 640, height: 480), primary: true)

    private actor Recorder {
        var requests: [SnapshotRequest] = []
        var queries: [String] = []
        var cancelled = false
        var changed = false
        let wait: Bool
        let verifyWindow: Bool
        init(wait: Bool = false, verifyWindow: Bool = false) {
            self.wait = wait
            self.verifyWindow = verifyWindow
        }

        func change() { changed = true }

        func search(_ terms: String) -> [SnapshotObservation] {
            queries.append(terms)
            return [
                .init(id: "h_proof", kind: "activity", label: "Earlier export",
                      text: changed ? "A newer export succeeded." : "Indigo Harbour export failed.",
                      atMs: 1_740_575_100_000, reference: "activity:export"),
                .init(id: "h_other", kind: "synced", label: "Other source",
                      text: "Not approved for sending", reference: "note:other")
            ]
        }

        func assess(_ request: SnapshotRequest) async throws -> SnapshotAssessment {
            requests.append(request)
            if wait {
                do { try await Task.sleep(for: .seconds(30)) }
                catch { cancelled = true; throw error }
            }
            let ids = request.observations.map(\.id) + (request.image.map { [$0.id] } ?? [])
            let read = verifyWindow || ids.contains("h_proof")
            return SnapshotAssessment(state: "The cover is open.", evidence: ids,
                goals: [SnapshotGoal(goal: "Finish the cover", gap: "Confirm the final export.", evidence: ids)],
                missing: "", next: .init(kind: read ? "read" : "prepare",
                    summary: read ? "Check the export." : "Prepare a note for review.",
                    target: verifyWindow ? "window_0" : (read ? "h_proof" : ""), check: "Check the last result.",
                    draft: read ? "" : "Please review the new cover."),
                usedImage: request.image != nil)
        }
    }

    private func start(_ recorder: Recorder = Recorder(), vision: Bool = true) async throws -> (DesktopLayer, MemorySource) {
        var content = MemorySource.Content()
        content.session = .signedIn(owner)
        content.snapshotRoute = SnapshotOptions(route: String(repeating: "a", count: 64), model: "Test",
                                                destination: "https://model.example", vision: vision)
        content.relatedActivity = { terms, _ in await recorder.search(terms) }
        content.reviewSnapshot = { try await recorder.assess($0) }
        let source = MemorySource(content)
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
        addTeardownBlock { try? FileManager.default.removeItem(at: root) }
        let model = AssistantModel(source: source, snapshots: SnapshotCache(file: root.appending(path: "session.json")))
        await model.prime()
        let layer = DesktopLayer(model: model)
        layer.begin(.ask, target: nil)
        layer.windowContext.trusted = { true }
        layer.windowContext.visible = { $0.sources }
        layer.windowContext.screenAccess = { false }
        layer.windowContext.read = { source in
            .ready(.init(application: source.application, title: source.title,
                         outline: "Indigo Harbour cover\nWidth 180", primary: true), partial: true)
        }
        return (layer, source)
    }

    private func until(_ condition: @MainActor () async -> Bool) async throws {
        for _ in 0..<300 {
            if await condition() { return }
            try await Task.sleep(for: .milliseconds(10))
        }
        XCTFail("Timed out waiting for the synthetic review")
        throw CancellationError()
    }

    func testEmptyReturnUsesReviewedTextExactlyOnceWithoutSendingChatOrPixels() async throws {
        let recorder = Recorder()
        let (layer, source) = try await start(recorder)
        defer { layer.dismiss() }
        layer.stage(WindowSnapshot(source: window))
        try await until { layer.canSubmit }
        let review = try XCTUnwrap(layer.handoff)
        let before = await recorder.requests
        XCTAssertTrue(before.isEmpty)
        let queries = await recorder.queries
        XCTAssertTrue(queries.isEmpty)
        layer.submit()
        layer.submit()
        try await until { review.answer != nil }
        let calls = await recorder.requests
        XCTAssertEqual(calls.count, 1)
        let sent = try XCTUnwrap(calls.first)
        XCTAssertNil(sent.image)
        XCTAssertEqual(sent.request, "")
        XCTAssertEqual(sent.observations.map(\.kind), ["window"])
        XCTAssertEqual(sent.observations.first?.partial, true)
        XCTAssertEqual(sent.observations.first?.text, "Indigo Harbour cover\nWidth 180")
        XCTAssertFalse(layer.canSubmit)
        XCTAssertEqual(review.proposedText, "Please review the new cover.")
        review.proposedText = "Edited by the person"
        XCTAssertTrue(source.items().isEmpty)
        XCTAssertTrue(layer.draft.isEmpty)
        layer.text = "Check the schedule instead"
        XCTAssertNil(review.answer)
        XCTAssertEqual(review.proposedText, "")
    }

    func testEmptyReturnInTheRealPanelAndExplicitLocalCopyInBothAppearances() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let board = NSPasteboard.withUniqueName()
        defer { board.releaseGlobally() }
        for scheme in [ColorScheme.light, .dark] {
            board.clearContents()
            board.setString("Clipboard before review", forType: .string)
            let recorder = Recorder()
            let (layer, source) = try await start(recorder)
            layer.model.pasteboard = board
            layer.stage(WindowSnapshot(source: window))
            let frame = CGRect(x: 0, y: 0, width: 640, height: 824)
            let panel = HeldWindow.make(frame, [.borderless])
            let drive = Drive(panel)
            var size = CGSize.zero
            let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { size = $0 }
                .environment(\.colorScheme, scheme)
                .frame(width: frame.width, height: frame.height))
            panel.contentView = host
            defer { layer.dismiss(); panel.contentView = nil; panel.close() }
            func field(_ view: NSView) -> FieldTextView? {
                if let text = view as? FieldTextView { return text }
                return view.subviews.lazy.compactMap { field($0) }.first
            }
            await drive.until("the review to be ready") { layer.canSubmit && field(host) != nil }
            let editor = try XCTUnwrap(field(host))
            XCTAssertTrue(panel.makeFirstResponder(editor))
            XCTAssertEqual(editor.string, "")
            let look = scheme == .dark ? "dark" : "light"
            drive.picture("mac-snapshot-ready-\(look)", of: host)
            drive.key("\r", code: 36)
            await drive.until("the private draft to be ready") { drive.has("Copy draft") }
            await drive.settle(260)
            drive.picture("mac-snapshot-draft-\(look)", of: host)
            XCTAssertLessThanOrEqual(size.width, frame.width)
            XCTAssertLessThanOrEqual(size.height, frame.height)
            XCTAssertEqual(board.string(forType: .string), "Clipboard before review")
            drive.press("Copy draft")
            XCTAssertEqual(board.string(forType: .string), "Please review the new cover.")
            XCTAssertTrue(source.items().isEmpty)
            let count = await recorder.requests.count
            XCTAssertEqual(count, 1)
            layer.escape()
            XCTAssertNil(layer.snapshot)
            XCTAssertNil(layer.handoff)
        }
    }

    func testExplicitPasteRequiresNoWindowPermissionAndNeverRestoresDeletedEvidence() async throws {
        let (layer, source) = try await start()
        let board = NSPasteboard.withUniqueName()
        defer { layer.dismiss(); board.releaseGlobally() }
        layer.model.pasteboard = board
        layer.windowContext.request = { XCTFail("A paste does not require permission.") }
        layer.takeWindow = { _ in XCTFail("No screen access needed"); throw WindowSnapshot.Failure.permission }
        let excerpt = String(repeating: "Indigo Harbour 🌊\n", count: 550)
        board.setString(excerpt, forType: .string)
        layer.captureFailure = .permission
        layer.usePastedContext()
        try await until { layer.canSubmit }
        let paste = try XCTUnwrap(layer.handoff?.paste)
        XCTAssertTrue(paste.partial)
        XCTAssertLessThanOrEqual(paste.text.utf8.count, 6_144)
        XCTAssertNil(layer.captureFailure)
        board.clearContents()
        XCTAssertEqual(layer.handoff?.paste, paste)
        layer.cancelCapture(clear: true)
        XCTAssertNil(layer.handoff)
        XCTAssertTrue(source.items().isEmpty)
        XCTAssertTrue(layer.draft.isEmpty)
    }

    func testHistoryRequiresAnExplicitChoiceAndRechecksTheActualRead() async throws {
        let recorder = Recorder()
        let (layer, source) = try await start(recorder)
        defer { layer.dismiss() }
        layer.startHandoff(pasted: "Indigo Harbour export")
        let review = try XCTUnwrap(layer.handoff)
        try await until { layer.canSubmit }
        review.findContext(layer)
        try await until { !review.searching }
        XCTAssertEqual(review.selected(layer).map(\.kind), ["pasted"])
        let earlier = try XCTUnwrap(review.candidates.first { $0.id == "h_proof" })
        review.toggle(earlier)
        layer.submit()
        try await until { review.answer != nil }
        let calls = await recorder.requests
        XCTAssertEqual(calls.first?.observations.map(\.id), ["paste", "h_proof"])
        XCTAssertNil(calls.first?.image)
        review.checkSource(layer)
        try await until { !review.verifying }
        XCTAssertNotNil(review.notice)
        XCTAssertNil(review.failure)
        await recorder.change()
        review.checkSource(layer)
        try await until { !review.verifying }
        XCTAssertNil(review.answer)
        XCTAssertNotNil(review.failure)
        XCTAssertTrue(review.candidates.isEmpty)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testWithdrawalAndDismissalCancelAssessmentAndCannotCarryResultsToAnotherWorkspace() async throws {
        let recorder = Recorder(wait: true)
        let (layer, source) = try await start(recorder)
        layer.stage(WindowSnapshot(source: window))
        let review = try XCTUnwrap(layer.handoff)
        try await until { layer.canSubmit }
        layer.submit()
        try await until { await recorder.requests.count == 1 }
        layer.windowContext.toggle(window)
        review.inputChanged(layer)
        try await until { await recorder.cancelled }
        XCTAssertNil(review.answer)
        XCTAssertFalse(layer.canSubmit)
        layer.startHandoff(pasted: "Another excerpt")
        layer.model.session = .signedIn(Person(id: owner.id, name: owner.name, workspace: "Archive", workspaceID: "archive-2"))
        layer.followSession()
        XCTAssertNil(layer.handoff)
        XCTAssertNil(layer.snapshot)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testResourceChangesBeforeReturnPreventDispatch() async throws {
        final class State { var active = true }
        let recorder = Recorder()
        let (layer, _) = try await start(recorder)
        defer { layer.dismiss() }
        let state = State()
        let item = SnapshotObservation(id: "r_item", kind: "resource", label: "Current page",
            text: "Indigo Harbour", reference: "record:so.tilo.notes:example")
        layer.resourceTarget = DesktopSnapshotSource(observation: item, isCurrent: { state.active })
        layer.perform(.capture)
        try await until { layer.canSubmit }
        state.active = false
        layer.submit()
        let requests = await recorder.requests
        XCTAssertTrue(requests.isEmpty)
        XCTAssertNotNil(layer.handoff?.failure)
        XCTAssertNil(layer.snapshot)
    }

    func testExpiryDoesNotTurnAReturnIntoAChatSendOrOverwriteAnotherDraft() async throws {
        let recorder = Recorder()
        let (layer, source) = try await start(recorder)
        let original = Draft(text: "Unsent note", files: [.init(snapshot: Data([1, 2]), name: "other.png")])
        layer.model.drafts[.main] = original
        layer.stage(WindowSnapshot(source: window))
        try await until { layer.canSubmit }
        XCTAssertEqual(layer.text, "")
        layer.text = "A correction for the review only"
        let review = try XCTUnwrap(layer.handoff)
        XCTAssertEqual(layer.model.drafts[.main], original)
        layer.expireSnapshot()
        layer.submit()
        XCTAssertFalse(layer.showing)
        XCTAssertNil(layer.handoff)
        XCTAssertTrue(review.prompt.isEmpty)
        XCTAssertNil(layer.snapshot)
        XCTAssertEqual(layer.model.drafts[.main], original)
        XCTAssertTrue(source.items().isEmpty)
        let calls = await recorder.requests
        XCTAssertTrue(calls.isEmpty)
    }

    func testExpiryFollowsAWindowMovedToTheChatComposer() async throws {
        let (layer, source) = try await start()
        layer.stage(WindowSnapshot(source: window))
        try await until { layer.canSubmit }
        layer.useChatInstead()
        XCTAssertNil(layer.handoff)
        XCTAssertNotNil(layer.snapshot)
        layer.expireSnapshot()
        layer.submit()
        XCTAssertNil(layer.snapshot)
        XCTAssertFalse(layer.showing)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testAProtectedRereadDiscardsTheSnapshotBeforeAnotherReturn() async throws {
        let recorder = Recorder(verifyWindow: true)
        let (layer, source) = try await start(recorder)
        defer { layer.dismiss() }
        layer.stage(WindowSnapshot(source: window))
        let review = try XCTUnwrap(layer.handoff)
        try await until { layer.canSubmit }
        layer.submit()
        try await until { review.answer != nil }
        layer.windowContext.read = { _ in .protected }
        review.checkSource(layer)
        try await until { !review.verifying }
        XCTAssertNil(layer.handoff)
        XCTAssertNil(layer.snapshot)
        XCTAssertTrue(layer.windowContext.selected.isEmpty)
        XCTAssertNotNil(layer.captureFailure)
        layer.submit()
        let calls = await recorder.requests.count
        XCTAssertEqual(calls, 1)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testOnlyTheApprovedRegionIsSentAndAnIncapableModelCannotSilentlyDropIt() async throws {
        for vision in [false, true] {
            let recorder = Recorder()
            let (layer, source) = try await start(recorder, vision: vision)
            let space = CGColorSpaceCreateDeviceRGB()
            let canvas = try XCTUnwrap(CGContext(data: nil, width: 320, height: 180, bitsPerComponent: 8,
                bytesPerRow: 0, space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
            canvas.setFillColor(CGColor(red: 0.1, green: 0.6, blue: 0.8, alpha: 1))
            canvas.fill(CGRect(x: 0, y: 0, width: 320, height: 180))
            let frame = WindowSnapshot.Frame(try XCTUnwrap(canvas.makeImage()))
            let context = layer.windowContext
            context.screenAccess = { true }
            context.trusted = { false }
            context.captureFrame = { _ in frame }
            layer.stage(WindowSnapshot(source: window))
            let review = try XCTUnwrap(layer.handoff)
            try await until { context.image != nil && review.options != nil }
            XCTAssertFalse(context.includesImage)
            context.setRegion(CGRect(x: 12, y: 5, width: 130, height: 80))
            context.setIncludesImage(true)
            XCTAssertEqual(layer.canSubmit, vision)
            layer.submit()
            if vision { try await until { review.answer != nil } }
            let requests = await recorder.requests
            XCTAssertEqual(requests.count, vision ? 1 : 0)
            if vision {
                let approved = try XCTUnwrap(requests.first?.image)
                XCTAssertTrue(requests[0].observations.isEmpty)
                XCTAssertEqual([approved.originalWidth, approved.originalHeight], [320, 180])
                XCTAssertEqual([approved.x, approved.y, approved.width, approved.height], [12, 5, 130, 80])
                XCTAssertEqual(review.answer?.usedImage, true)
            }
            XCTAssertTrue(source.items().isEmpty)
            layer.dismiss()
        }
    }
}
#endif
