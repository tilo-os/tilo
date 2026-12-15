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

    private func start(_ recorder: Recorder = Recorder(), vision: Bool = true,
                       configure: (inout MemorySource.Content) -> Void = { _ in }) async throws -> (DesktopLayer, MemorySource) {
        var content = MemorySource.Content()
        content.session = .signedIn(owner)
        content.snapshotRoute = SnapshotOptions(route: String(repeating: "a", count: 64), model: "Test",
                                                destination: "https://model.example", vision: vision)
        content.relatedActivity = { terms, _ in await recorder.search(terms) }
        content.reviewSnapshot = { try await recorder.assess($0) }
        configure(&content)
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
            await drive.until("the private result to be ready") { drive.has("Copy result") }
            await drive.settle(260)
            drive.picture("mac-snapshot-draft-\(look)", of: host)
            XCTAssertLessThanOrEqual(size.width, frame.width)
            XCTAssertLessThanOrEqual(size.height, frame.height)
            XCTAssertEqual(board.string(forType: .string), "Clipboard before review")
            drive.press("Copy result")
            XCTAssertEqual(board.string(forType: .string), "Please review the new cover.")
            XCTAssertTrue(source.items().isEmpty)
            let count = await recorder.requests.count
            XCTAssertEqual(count, 1)
            layer.escape()
            XCTAssertNil(layer.snapshot)
            XCTAssertNil(layer.handoff)
        }
    }

    func testAWebLinkHandlerNeedsAnExplicitFreshConfirmationBeforeAnyRead() async throws {
        for scheme in [ColorScheme.light, .dark] {
            let recorder = Recorder()
            let (layer, source) = try await start(recorder)
            layer.dismiss()
            let row = WindowTarget.Candidate(owner: 11, number: 44, layer: 0, alpha: 1,
                                             bounds: window.frame, title: "", sharingState: 0)
            let editor = row.target(application: "T3 Code", bundle: "com.t3tools.t3code",
                                    browser: true, screenAccess: false)
            // Same application, same redacted title and same position.
            // Only the window number distinguishes the replacement.
            let other = WindowTarget.Candidate(owner: row.owner, number: 45, layer: 0, alpha: 1,
                                               bounds: row.bounds, title: "", sharingState: 0)
                .target(application: "T3 Code", bundle: "com.t3tools.t3code", browser: true, screenAccess: false)
            layer.frontWindow = { other }
            layer.takeWindow = { try WindowSnapshot.prepare($0, accessibility: true, screen: false) }
            layer.windowContext.captureFrame = { _ in XCTFail("No image grant"); throw CancellationError() }
            let frame = CGRect(x: 0, y: 0, width: 640, height: 640)
            let panel = HeldWindow.make(frame, [.borderless])
            let drive = Drive(panel)
            let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { _ in }
                .environment(\.colorScheme, scheme)
                .frame(width: frame.width, height: frame.height))
            panel.contentView = host
            defer { layer.dismiss(); panel.contentView = nil; panel.close() }
            layer.begin(.capture, target: editor)
            await drive.until("the regular window choice") { drive.has("Review non-private window") }
            let look = scheme == .light ? "light" : "dark"
            drive.picture("mac-confirm-window-\(look)", of: host)
            layer.submit()
            XCTAssertNil(layer.snapshot)
            XCTAssertNil(layer.handoff)
            drive.press("Review non-private window")
            try await until { layer.captureFailure == .unavailable }
            XCTAssertNil(layer.snapshot)
            layer.frontWindow = { editor }
            layer.perform(.capture)
            await drive.until("the original window choice") { drive.has("Review non-private window") }
            drive.press("Review non-private window")
            try await until { layer.canSubmit && layer.handoff != nil }
            XCTAssertEqual(layer.windowContext.selected.first?.application, "T3 Code")
            XCTAssertTrue(layer.handoff?.expanded == true)
            layer.perform(.capture)
            try await until { layer.captureFailure == .confirmWindow }
            XCTAssertNil(layer.snapshot, "The previous confirmation must not apply twice")
            layer.takeWindow = { try WindowSnapshot.prepare($0, accessibility: false, screen: false) }
            layer.perform(.capture)
            await drive.until("independent access choices") { drive.has("Allow text…") && drive.has("Allow images…") }
            drive.picture("mac-window-access-\(look)", of: host)
            XCTAssertFalse(drive.has("Review non-private window"))
            drive.press("Continue without it")
            XCTAssertNil(layer.snapshot)
            XCTAssertTrue(layer.windowContext.selected.isEmpty)
            XCTAssertTrue(source.items().isEmpty)
            let sent = await recorder.requests
            XCTAssertTrue(sent.isEmpty)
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

    private actor Ledger {
        var requests: [SnapshotRequest] = []
        var reads: [SnapshotReview] = []
        var submissions: [SnapshotAssignment] = []
        var cancelled = false
        let hold: Bool

        init(hold: Bool = false) { self.hold = hold }

        func inspect(_ review: SnapshotReview) async throws -> SnapshotReview.Result {
            reads.append(review)
            switch review.operation {
            case .recent:
                return .recent([
                    .init(id: "h_job", kind: "assignment", label: "Unfinished pass", text: "Two samples left.",
                          reference: "tl:so.tilo.tasks:root-tasks/i6"),
                    .init(id: "h_other", kind: "activity", label: "Other project", text: "Unrelated action", reference: "calls/2"),
                    .init(id: "h_auth", kind: "activity", label: "Verification code 333333", text: "Hidden", reference: "calls/4")
                ])
            case .assignment: return .assignment(agent: "scout")
            case .verify: return .current
            case .watch:
                if hold {
                    do { try await Task.sleep(for: .seconds(30)) }
                    catch { cancelled = true; throw error }
                }
                return .changed
            }
        }

        func ask(_ request: SnapshotRequest) -> SnapshotAssessment {
            requests.append(request)
            let ids = request.observations.map(\.id)
            let clarify = request.request.isEmpty
            return SnapshotAssessment(state: "Two samples remain.", evidence: ids, goals: [],
                missing: clarify ? "Which tolerance applies?" : "",
                next: .init(kind: clarify ? "ask" : "wait", summary: "Check for the run result.",
                            target: "", check: "Inspect both observations."), usedImage: false)
        }

        func apply(_ action: SnapshotTask.Action) throws -> SnapshotTask {
            switch action {
            case .submit(let input, let selected):
                XCTAssertTrue(selected.isEmpty)
                submissions.append(input)
            case .status(let id): XCTAssertEqual(id, "root-tasks/i6")
            case .reply: XCTFail("No response was approved.")
            }
            return SnapshotTask(id: "root-tasks/i6", binding: "generation-1", status: "Assigned · Waiting for the assistant")
        }
    }

    /// Two different starting screens must lead to the same *selected*
    /// evidence. Check both invocations against the recorded transport.
    func testMissingPermissionsAndAnIncidentalWindowLeadToTheSameApprovedWork() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let ledger = Ledger()
        for incidental in [false, true] {
            let (layer, source) = try await start { content in
                content.inspectSnapshot = { try await ledger.inspect($0) }
                content.reviewSnapshot = { await ledger.ask($0) }
                content.relatedActivity = { _, _ in XCTFail("No query was approved"); return [] }
            }
            defer { layer.dismiss() }
            layer.windowContext.request = { XCTFail("No access was requested") }
            if incidental {
                layer.stage(WindowSnapshot(source: window))
                try await until { layer.canSubmit }
            } else {
                layer.windowContext.trusted = { false }
                layer.captureFailure = .permission
            }
            let frame = CGRect(x: 0, y: 0, width: 640, height: 824)
            let panel = HeldWindow.make(frame, [.borderless])
            let drive = Drive(panel)
            let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { _ in }
                .environment(\.colorScheme, incidental ? .dark : .light)
                .frame(width: frame.width, height: frame.height))
            panel.contentView = host
            defer { panel.contentView = nil; panel.close() }
            await drive.until("recent work without window access") { drive.has("Recent work") }
            drive.press("Recent work")
            await drive.until("the available workspace sources") { drive.has("Unfinished pass") }
            let review = try XCTUnwrap(layer.handoff)
            try await until { !review.preparing && !review.searching }
            XCTAssertNil(layer.snapshot)
            XCTAssertNil(layer.target)
            XCTAssertFalse(layer.canSubmit)
            XCTAssertTrue(review.selected(layer).isEmpty)
            XCTAssertEqual(review.candidates.map(\.id), ["h_job", "h_other"])
            XCTAssertFalse(drive.shows("Indigo Harbour"))
            XCTAssertFalse(drive.shows("333333"))
            drive.press("Unfinished pass")
            await drive.until("only the chosen task") { layer.canSubmit && drive.has("Check status") }
            XCTAssertEqual(review.taskIDs(layer), ["root-tasks/i6"])
            let look = incidental ? "dark" : "light"
            await drive.settle(200)
            drive.picture("mac-recent-\(look)", of: host)
            drive.press("Continue my work ↵")
            await drive.until("one clarifying question") { drive.shows("Which tolerance applies?") }
            XCTAssertEqual(review.answer?.next.kind, "ask")
            layer.text = "Use"
            XCTAssertEqual(review.question, "Which tolerance applies?")
            layer.text = "Use the earlier tolerance"
            XCTAssertNil(review.answer)
            XCTAssertEqual(review.selected(layer).map(\.id), ["h_job"])
            layer.submit()
            try await until { review.answer?.next.kind == "wait" }
            XCTAssertNil(review.question)
            XCTAssertFalse(review.canOfferTask(layer))
            await drive.until("a bounded check of that task") { drive.has("Wait for a change · 30s") }
            await drive.settle(200)
            drive.picture("mac-wait-\(look)", of: host)
            drive.press("Wait for a change · 30s")
            try await until { !review.verifying }
            XCTAssertNil(review.answer)
            XCTAssertNotNil(review.failure)
            XCTAssertTrue(review.candidates.isEmpty)
            XCTAssertTrue(source.items().isEmpty)
            XCTAssertTrue(panel.asked.isEmpty)
        }
        let calls = await ledger.requests
        XCTAssertEqual(calls.map(\.request), ["", "Use the earlier tolerance", "", "Use the earlier tolerance"])
        XCTAssertEqual(calls.map(\.question), [nil, "Which tolerance applies?", nil, "Which tolerance applies?"])
        for call in calls {
            XCTAssertEqual(call.observations.map(\.id), ["h_job"])
            XCTAssertNil(call.image)
        }
        let reads = await ledger.reads
        XCTAssertEqual(reads.map(\.operation), [.recent, .watch, .recent, .watch])
        XCTAssertEqual(reads.map { $0.observations.map(\.id) }, [[], ["h_job"], [], ["h_job"]])
    }

    func testAnExcludedSourceCannotRideAlongInThePreviousQuestion() async throws {
        let ledger = Ledger()
        let (layer, _) = try await start { content in
            content.inspectSnapshot = { try await ledger.inspect($0) }
            content.reviewSnapshot = { await ledger.ask($0) }
        }
        defer { layer.dismiss() }
        layer.withoutWindow(recent: true)
        let review = try XCTUnwrap(layer.handoff)
        try await until { !review.preparing && !review.searching }
        let original = try XCTUnwrap(review.candidates.first)
        review.toggle(original)
        layer.submit()
        try await until { review.answer?.next.kind == "ask" }
        layer.text = "The second one"
        XCTAssertNotNil(review.question)
        review.toggle(original)
        XCTAssertNil(review.question)
        layer.submit()
        try await until { review.answer != nil }
        let calls = await ledger.requests
        let last = try XCTUnwrap(calls.last)
        XCTAssertNil(last.question)
        XCTAssertTrue(last.observations.isEmpty)
    }

    func testASavedVersionIsReadByIdentityAndStaysUncheckedUntilReviewed() async throws {
        let reference = "record:example.layout:root-frames/plate"
        let record = SnapshotObservation(id: "r_visible", kind: "resource", label: "Untitled", text: "Untitled",
                                         partial: true, reference: reference)
        let current = SnapshotObservation(id: "h_stored", kind: "resource", label: "Untitled",
                                          text: "Last changed by you", partial: true,
                                          reference: "tl:example.layout:root-frames/plate")
        let (layer, source) = try await start { content in
            content.relatedActivity = { terms, _ in
                XCTAssertEqual(terms, current.reference)
                return [.init(id: "h_elsewhere", kind: "resource", label: "Untitled", text: "Other project",
                              reference: "tl:example.layout:root-frames/other"), current]
            }
            content.reviewSnapshot = { request in
                XCTAssertEqual(request.observations, [record])
                return SnapshotAssessment(state: "An editor is open.", evidence: [record.id], goals: [], missing: "",
                    next: .init(kind: "read", summary: "Check for a saved revision.", target: record.id,
                                check: "Inspect the last change."), usedImage: false)
            }
        }
        defer { layer.dismiss() }
        layer.startHandoff(resource: DesktopSnapshotSource(observation: record) { true })
        let review = try XCTUnwrap(layer.handoff)
        try await until { layer.canSubmit }
        layer.submit()
        try await until { review.answer != nil }
        review.checkSource(layer)
        try await until { !review.verifying }
        XCTAssertEqual(review.candidates, [current])
        XCTAssertEqual(review.selected(layer), [record])
        XCTAssertFalse(layer.canSubmit)
        XCTAssertNil(review.checked)
        review.toggle(current)
        XCTAssertNil(review.answer)
        XCTAssertEqual(review.selected(layer), [record, current])
        XCTAssertTrue(layer.canSubmit)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testFirstUseWithoutAnyHistoryCanStartFromOneRequestAndRejectsAnUnsafePaste() async throws {
        let recorder = Recorder()
        let (layer, source) = try await start(recorder)
        defer { layer.dismiss() }
        layer.windowContext.trusted = { false }
        layer.windowContext.request = { XCTFail("No permission was requested.") }
        layer.begin(.capture, target: nil)
        XCTAssertNotNil(layer.captureFailure)
        layer.withoutWindow(recent: false)
        try await until { layer.handoff?.options != nil }
        XCTAssertFalse(layer.canSubmit)
        layer.text = "Compare the two options I described."
        XCTAssertTrue(layer.canSubmit)
        layer.submit()
        try await until { layer.handoff?.answer != nil }
        let sent = await recorder.requests
        XCTAssertEqual(sent.count, 1)
        XCTAssertTrue(try XCTUnwrap(sent.first).observations.isEmpty)
        XCTAssertNil(sent.first?.image)
        let queries = await recorder.queries
        XCTAssertTrue(queries.isEmpty)
        layer.startHandoff(pasted: "Verification code 843201")
        let next = try XCTUnwrap(layer.handoff)
        try await until { next.options != nil }
        XCTAssertNil(next.paste)
        XCTAssertNotNil(next.notice)
        XCTAssertFalse(layer.canSubmit)
        XCTAssertTrue(source.items().isEmpty)
    }

    func testDismissingAWaitCancelsTheSubscriptionAndAnExistingTaskDoesNotStartANewOne() async throws {
        let ledger = Ledger(hold: true)
        let (layer, _) = try await start { content in
            content.inspectSnapshot = { try await ledger.inspect($0) }
            content.reviewSnapshot = { await ledger.ask($0) }
            content.snapshotTask = { try await ledger.apply($0) }
        }
        defer { layer.dismiss() }
        layer.withoutWindow(recent: true)
        let review = try XCTUnwrap(layer.handoff)
        try await until { !review.preparing && !review.searching }
        review.toggle(try XCTUnwrap(review.candidates.first))
        review.checkTask("root-tasks/i6", in: layer)
        try await until { review.receipt != nil }
        XCTAssertFalse(layer.canSubmit)
        review.cancelWork()
        layer.text = "Inspect the pass"
        layer.submit()
        try await until { review.watchable(layer) != nil }
        review.waitForChange(layer)
        try await until { await ledger.reads.count == 2 }
        layer.dismiss()
        try await until { await ledger.cancelled }
        XCTAssertNil(review.answer)
        XCTAssertNil(review.receipt)
        let writes = await ledger.submissions
        XCTAssertTrue(writes.isEmpty)
    }

    func testOnlyTheReviewedTextPersistsAndReturnCannotAssignItInEitherAppearance() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        for scheme in [ColorScheme.light, .dark] {
            let ledger = Ledger()
            let (layer, source) = try await start { content in
                content.inspectSnapshot = { try await ledger.inspect($0) }
                content.snapshotTask = { try await ledger.apply($0) }
            }
            layer.startHandoff(pasted: "Reference withheld from Tasks\npassword=private-sentinel")
            let review = try XCTUnwrap(layer.handoff)
            XCTAssertFalse(try XCTUnwrap(review.paste).text.contains("private-sentinel"))
            try await until { layer.canSubmit }
            layer.submit()
            try await until { review.answer != nil }
            review.proposedText = "Check the cover against the updated dimensions."
            let frame = CGRect(x: 0, y: 0, width: 640, height: 824)
            let panel = HeldWindow.make(frame, [.borderless])
            let drive = Drive(panel)
            let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { _ in }
                .environment(\.colorScheme, scheme).frame(width: frame.width, height: frame.height))
            panel.contentView = host
            defer { layer.dismiss(); panel.contentView = nil; panel.close() }
            await drive.until("the optional task action") { drive.has("Review task…") }
            drive.press("Review task…")
            await drive.until("the actual confirmation") { drive.has("Assign in Tasks") }
            let approved = try XCTUnwrap(review.assignment)
            XCTAssertTrue(approved.brief.contains(review.proposedText))
            XCTAssertFalse(approved.brief.contains("withheld"))
            let look = scheme == .dark ? "dark" : "light"
            await drive.settle(200)
            drive.picture("mac-review-task-\(look)", of: host)
            drive.key("\r", code: 36)
            await drive.settle(40)
            let before = await ledger.submissions
            XCTAssertTrue(before.isEmpty)
            drive.press("Assign in Tasks")
            await drive.until("the actual task receipt") { drive.has("Open in Tasks") }
            let after = await ledger.submissions
            XCTAssertEqual(after, [approved])
            XCTAssertTrue(source.items().isEmpty)
            XCTAssertNil(review.assignment)
            XCTAssertEqual(review.receipt?.id, "root-tasks/i6")
            XCTAssertTrue(panel.asked.isEmpty)
        }
    }

    func testStaleWindowAndWithdrawnConfirmationBothStopBeforeTasks() async throws {
        for closing in [false, true] {
            let ledger = Ledger()
            let (layer, _) = try await start { content in
                content.inspectSnapshot = { try await ledger.inspect($0) }
                content.snapshotTask = { try await ledger.apply($0) }
            }
            defer { layer.dismiss() }
            layer.stage(WindowSnapshot(source: window))
            let review = try XCTUnwrap(layer.handoff)
            try await until { layer.canSubmit }
            layer.submit()
            try await until { review.answer != nil }
            review.reviewTask(layer)
            try await until { review.assignment != nil }
            if closing { layer.dismiss() }
            else { layer.windowContext.read = { _ in .protected } }
            review.confirmTask(layer)
            try await until { !review.verifying }
            let writes = await ledger.submissions
            XCTAssertTrue(writes.isEmpty)
            XCTAssertNil(review.assignment)
            XCTAssertNil(layer.snapshot)
        }
    }
}
#endif
