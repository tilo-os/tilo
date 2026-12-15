#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
@testable import AssistantUI
import ScreenCaptureKit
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

    func testWindowCaptureRequestsNativePixelsOnEachDisplay() {
        let windows: [(points: CGSize, scale: Float, width: Int, height: Int)] = [
            (CGSize(width: 2056, height: 1329), 2, 4112, 2658),
            (CGSize(width: 5120, height: 1440), 1, 5120, 1440),
            (CGSize(width: 900, height: 1720), 2, 1800, 3440),
            (CGSize(width: 810, height: 540), 1, 810, 540),
        ]
        for window in windows {
            let config = WindowSnapshot.configuration(windowSize: window.points, pointPixelScale: window.scale)
            XCTAssertEqual(config.width, window.width)
            XCTAssertEqual(config.height, window.height)
            XCTAssertEqual(config.captureResolution, .best)
            XCTAssertFalse(config.showsCursor)
            XCTAssertTrue(config.ignoreShadowsSingleWindow)
        }
    }

    func testWindowReviewOpensAtActualPixelsAndOnlyExplicitZoomChangesTheImage() async throws {
        let (layer, _) = try await started()
        let frame = CGRect(x: 0, y: 0, width: 1240, height: 840)
        let window = HeldWindow.make(frame, [.borderless])
        let drive = Drive(window)
        let bitmap = try XCTUnwrap(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4112, pixelsHigh: 2658,
            bitsPerSample: 8, samplesPerPixel: 1, hasAlpha: false, isPlanar: false, colorSpaceName: .deviceWhite,
            bytesPerRow: 0, bitsPerPixel: 0))
        let pixels = try XCTUnwrap(bitmap.bitmapData)
        memset(pixels, 255, bitmap.bytesPerRow * bitmap.pixelsHigh)
        for y in 0..<64 {
            for x in stride(from: 0, to: 256, by: 2) { pixels[y * bitmap.bytesPerRow + x] = 0 }
        }
        let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
        layer.begin(.ask, target: self.window)
        layer.text = "Read this"
        layer.stage(WindowSnapshot(application: "Writer", title: "Outline", png: png))
        var size = CGSize.zero
        let host = NSHostingView(rootView: layer.surface(maximum: frame.size) { size = $0 }
            .frame(width: frame.width, height: frame.height))
        window.contentView = host
        defer { layer.dismiss(); window.contentView = nil; window.close() }
        await drive.settle()
        let review = try XCTUnwrap(drive.node("Review Writer window and choose text to include"))
        XCTAssertEqual(review.frame.height, 68)
        XCTAssertEqual(review.frame.width, size.width - 30)
        let tile = host.convert(window.convertFromScreen(review.frame), from: nil)
        let remove = try XCTUnwrap(drive.node("Remove window and text"))
        XCTAssertTrue(review.frame.contains(remove.frame))
        // A smaller highlight inside the hit target leaves one or more edges unchanged.
        func edgeColors() throws -> [NSColor] {
            let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: tile))
            host.cacheDisplay(in: tile, to: bitmap)
            let w = bitmap.pixelsWide, h = bitmap.pixelsHigh
            return try [(0, h/2), (w-1, h/2), (w/2, 0), (w/2, h-1)].map { x, y in
                try XCTUnwrap(bitmap.colorAt(x: x, y: y))
            }
        }
        let before = try edgeColors()
        try drive.hover(at: CGPoint(x: remove.frame.minX - 30, y: review.frame.midY))
        await drive.until("the review highlight to reach all four edges") {
            guard let after = try? edgeColors() else { return false }
            return zip(before, after).allSatisfy { $0 != $1 }
        }
        XCTAssertEqual(drive.node(review.label)?.frame, review.frame)
        drive.press(review)
        await drive.settle()
        XCTAssertEqual(size, frame.size)
        XCTAssertFalse(drive.has("Enlarge screenshot"))
        func viewer(in root: NSView) -> NSScrollView? {
            if let scroll = root as? NSScrollView, scroll.documentView?.accessibilityLabel() == "Outline" { return scroll }
            for child in root.subviews { if let found = viewer(in: child) { return found } }
            return nil
        }
        let scroll = try XCTUnwrap(viewer(in: host))
        let image = try XCTUnwrap(scroll.documentView)
        func rendered() -> CGSize { host.convertToBacking(host.convert(image.bounds, from: image)).size }
        let original = CGSize(width: 4112, height: 2658)
        XCTAssertEqual(rendered(), original)
        // Check the actual paint at 100%. A downsampled bitmap stretched back
        // to the right document size would merge the one-pixel stripes.
        let scale = window.backingScaleFactor
        let strip = host.convert(CGRect(x: 0, y: 32 / scale, width: 256 / scale, height: 2), from: image)
        let sample = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: strip))
        host.cacheDisplay(in: strip, to: sample)
        var pixel = [Int](repeating: 0, count: 4)
        XCTAssertEqual(sample.pixelsWide, 256)
        for x in 0..<sample.pixelsWide {
            sample.getPixel(&pixel, atX: x, y: 0)
            if x.isMultiple(of: 2) ? pixel[0] > 10 : pixel[0] < 245 {
                XCTFail("The preview blurred a single-pixel line at column \(x)")
                break
            }
        }
        func pointer(_ type: NSEvent.EventType, _ x: CGFloat, _ y: CGFloat) throws -> NSEvent {
            try XCTUnwrap(NSEvent.mouseEvent(with: type, location: CGPoint(x: x, y: y), modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                context: nil, eventNumber: 1, clickCount: 1, pressure: 1))
        }
        image.mouseDown(with: try pointer(.leftMouseDown, 600, 300))
        image.mouseUp(with: try pointer(.leftMouseUp, 600, 300))
        await drive.settle()
        XCTAssertEqual(rendered(), original)
        XCTAssertEqual(size, frame.size)
        XCTAssertEqual(scroll.documentVisibleRect.origin, .zero)
        image.mouseDown(with: try pointer(.leftMouseDown, 600, 300))
        image.mouseDragged(with: try pointer(.leftMouseDragged, 420, 400))
        image.mouseUp(with: try pointer(.leftMouseUp, 420, 400))
        XCTAssertEqual(scroll.documentVisibleRect.origin, CGPoint(x: 180, y: 100))
        XCTAssertEqual(rendered(), original)
        drive.press("Fit to window")
        await drive.settle()
        XCTAssertLessThan(rendered().width, original.width)
        XCTAssertTrue(scroll.documentVisibleRect.insetBy(dx: -1, dy: -1).contains(image.bounds))
        drive.press("Actual size")
        await drive.settle()
        XCTAssertEqual(rendered(), original)
        drive.press("Zoom in")
        await drive.settle()
        XCTAssertGreaterThan(rendered().width, original.width)
        XCTAssertEqual(size, frame.size)
        drive.press("Done")
        await drive.settle()
        XCTAssertFalse(layer.inspecting)
        XCTAssertNil(layer.reviewImage)
        XCTAssertEqual(layer.snapshot?.png, png)
        XCTAssertEqual(layer.text, "Read this")
        XCTAssertEqual(size.width, 568)
        drive.press("Remove window and text")
        await drive.settle()
        XCTAssertNil(layer.snapshot)
        XCTAssertEqual(layer.text, "Read this")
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
        layer.go(.item(item.id, .main))
        let receipt = DesktopSnooze(item: item.id, chat: .main, request: "one", due: Date().addingTimeInterval(600))
        layer.snooze = { item, chat, interval in
            scheduled = (item.id, chat, interval)
            return receipt
        }
        var removed: DesktopSnooze?
        layer.cancelSnooze = { removed = $0 }
        layer.remindLater(item, in: .main)
        try await until { layer.page == .snoozed(receipt) }
        XCTAssertEqual(scheduled?.0, item.id)
        XCTAssertEqual(scheduled?.1, .main)
        XCTAssertEqual(scheduled?.2, 600)
        XCTAssertTrue(layer.showing)
        XCTAssertFalse(receipt.matches(identifier: "one", userInfo: ["snooze": "replaced"]))
        XCTAssertFalse(receipt.matches(identifier: "other", userInfo: ["snooze": receipt.token]))
        XCTAssertTrue(receipt.matches(identifier: "one", userInfo: ["snooze": receipt.token]))
        layer.undoReminder(receipt)
        try await until { removed == receipt && layer.page == .item(item.id, .main) }
    }

    func testSpotlightWaitsForColdStartOnlyWhileTheRequestIsOpen() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (layer, _) = try await started()
        let panel = HeldWindow.make(.init(x: 0, y: 0, width: 720, height: 735), [.borderless])
        let drive = Drive(panel)
        defer { layer.dismiss(); panel.contentView = nil; panel.close() }
        let size = panel.frame.size
        let slides = LiveThing(id: "deck", title: "Closing remarks", reference: "record:so.tilo.slides:deck")
        let brief = Brief(title: "Figures", text: "Check October.", live: [slides])
        let first = Item(id: "brief", at: Date(), .brief(brief))
        var loaded = Conversation()
        loaded.apply(.all([first]))
        layer.model.conversations[.main] = Conversation()
        layer.begin(.artifact, target: nil)
        panel.contentView = NSHostingView(rootView: layer.surface(maximum: size) { _ in }
            .frame(width: size.width, height: size.height))
        await drive.settle()
        XCTAssertEqual(layer.page, .emptyArtifact)
        layer.model.conversations[.main] = loaded
        try await until { layer.page == .detail(slides) }
        layer.back()
        XCTAssertEqual(layer.page, .prompt)

        layer.model.openLiveTabs = []
        layer.model.conversations[.main] = Conversation()
        layer.perform(.artifact)
        await drive.settle()
        layer.perform(.live)
        layer.model.conversations[.main] = loaded
        await drive.settle()
        XCTAssertEqual(layer.page, .live)
        layer.model.conversations[.main] = Conversation()
        layer.begin(.artifact, target: nil)
        await drive.settle()
        layer.dismiss()
        layer.model.conversations[.main] = loaded
        await drive.settle()
        XCTAssertFalse(layer.showing)
        XCTAssertEqual(layer.page, .prompt)
    }

    func testAskAboutThisCarriesOnlyTheChosenReferenceAndNeverSendsOnOpen() async throws {
        let (layer, source) = try await started()
        let first = LiveThing(id: "one", title: "Budget", reference: "record:so.tilo.slides:plan-a")
        let second = LiveThing(id: "two", title: "Budget", reference: "record:so.tilo.slides:plan-b")
        layer.begin(.live, target: nil)
        layer.go(.detail(second))
        layer.askAbout(first)
        XCTAssertEqual(layer.page, .detail(second))
        layer.askAbout(second)
        XCTAssertEqual(layer.page, .conversation(.main))
        XCTAssertEqual(layer.draft.liveTopic, second)
        XCTAssertFalse(layer.canSubmit)
        XCTAssertTrue(source.items().isEmpty)
        layer.text = "Can we change the title?"
        layer.draft.liveTopic = nil
        XCTAssertEqual(layer.draft.textForSending, layer.text)
        layer.back()
        layer.askAbout(second)
        XCTAssertEqual(layer.text, "Can we change the title?")
        XCTAssertTrue(layer.draft.textForSending.contains(second.reference))
        XCTAssertFalse(layer.draft.textForSending.contains(first.reference))
        layer.submit()
        try await until { source.items().count == 1 && layer.conversation.items.count == 1 }
        let sent = try XCTUnwrap(source.items().first?.message)
        XCTAssertEqual(sent.text, "Can we change the title?")
        XCTAssertTrue(try XCTUnwrap(sent.windowReference).contains(second.reference))
        XCTAssertNil(layer.draft.liveTopic)
        XCTAssertFalse(OpenLink.accepts(reference: "record:so.tilo.slides:deck\nExtra words"))
        XCTAssertTrue(OpenLink.accepts(reference: "view:m-1:thread-7"))
        XCTAssertTrue(OpenLink.accepts(reference: "record:so.tilo.notes:" + OpenLink.primaryRecord))
    }

    func testLiveViewsOfferPreviewAndAnIndependentResizableWindow() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (layer, _) = try await started()
        let windows = DesktopLiveWindows(model: layer.model, make: HeldWindow.make, draw: { AnyView(Text($0.called)) })
        layer.presentLiveWindow = windows.open
        let slides = try XCTUnwrap(DesktopApp.all.first { $0.name == "Slides" }).primary(in: .main)
        let notes = try XCTUnwrap(DesktopApp.all.first { $0.name == "Notes" }).primary(in: .main)
        let panel = HeldWindow.make(.init(x: 0, y: 0, width: 720, height: 735), [.borderless])
        let drive = Drive(panel)
        defer { layer.dismiss(); windows.closeAll(); panel.contentView = nil; panel.close() }
        layer.begin(.live, target: nil)
        let size = panel.frame.size
        panel.contentView = NSHostingView(rootView: layer.surface(maximum: size, live: { AnyView(Text($0.called)) }) { _ in }
            .frame(width: size.width, height: size.height))
        await drive.until("the application launcher") { drive.has("Slides", role: "AXButton") }
        drive.press("Slides", role: "AXButton")
        try await until { layer.page == .detail(slides) }
        XCTAssertTrue(windows.windows.isEmpty)
        await drive.until("the window action") { drive.has("Open in Window", role: "AXButton") }
        XCTAssertEqual(drive.nodes("Open in Window", role: "AXButton").count, 1)
        drive.press("Open in Window", role: "AXButton")
        try await until { !layer.showing }
        let editor = try XCTUnwrap(windows.windows[slides.mountKey] as? HeldWindow)
        XCTAssertEqual(editor.title, slides.called)
        XCTAssertTrue(editor.styleMask.isSuperset(of: [.titled, .closable, .resizable, .miniaturizable]))
        XCTAssertTrue(editor.collectionBehavior.contains(.fullScreenPrimary))
        XCTAssertEqual(editor.level, .normal)
        XCTAssertTrue(editor.asked.contains("makeKeyAndOrderFront"))
        XCTAssertNil(layer.model.stagedLive)
        let first = editor.contentView

        layer.begin(.live, target: nil)
        await drive.until("the direct Notes window action") { drive.has("Open Notes in Window", role: "AXButton") }
        drive.press("Open Notes in Window", role: "AXButton")
        try await until { !layer.showing }
        let second = try XCTUnwrap(windows.windows[notes.mountKey])
        XCTAssertFalse(editor === second)
        XCTAssertEqual(windows.windows.count, 2)
        let anotherLink = LiveThing(id: "elsewhere", title: "Slides", reference: slides.reference)
        let before = editor.asked.count
        layer.begin(.live, target: nil)
        layer.chooseLiveView(anotherLink, inWindow: true)
        XCTAssertTrue(windows.windows[slides.mountKey] === editor)
        XCTAssertTrue(editor.contentView === first)
        XCTAssertGreaterThan(editor.asked.count, before)
        layer.model.retitle(mountKey: slides.mountKey, title: "Annual review")
        try await until { editor.title == "Annual review" }

        // Closing the tab in Assistant must leave the window editable.
        var stopped: [LiveThing.ID] = []
        layer.model.stopsLive = { stopped.append($0) }
        layer.model.closeLiveTab(slides.id)
        await drive.settle()
        XCTAssertTrue(stopped.isEmpty)
        XCTAssertTrue(windows.windows[slides.mountKey] === editor)
        editor.close()
        try await until { stopped == [.init(slides.mountKey)] }
        XCTAssertNil(windows.windows[slides.mountKey])
        XCTAssertTrue(windows.windows[notes.mountKey] === second)
        XCTAssertTrue(windows.open(slides))
        XCTAssertFalse(windows.windows[slides.mountKey] === editor)
        layer.model.session = nil
        windows.followSession()
        XCTAssertTrue(windows.windows.isEmpty)
        XCTAssertNil(second.contentView)
    }

    func testLastArtifactAndLiveViewsUseTheDocumentAndAppLayoutsForTheSameNote() async throws {
        let note = LiveThing(id: "note", title: "Flight times", reference: "record:so.tilo.notes:itinerary")
        let item = Item(id: "share", at: Date(), .message(Message(.assistant, "The plan", live: [note])),
                        offers: [Offer(id: "calendar", title: "Add to calendar…", isMain: true)])
        let (layer, source) = try await started([item])
        let frame = CGRect(x: 0, y: 0, width: 720, height: 735)
        let window = HeldWindow.make(frame, [.borderless])
        let drive = Drive(window)
        var size = CGSize.zero
        var opened: LiveThing?
        layer.presentLiveWindow = { opened = $0; return true }
        layer.begin(.artifact, target: nil)
        window.contentView = NSHostingView(rootView: layer.surface(maximum: frame.size, live: { AnyView(Text($0.called)) }) {
            size = $0
        }.frame(width: frame.width, height: frame.height))
        defer { layer.dismiss(); window.contentView = nil; window.close() }
        await drive.until("the shared note with its calendar action") {
            size == CGSize(width: 568, height: 459) && drive.has("Add to calendar…")
        }
        drive.press("Open in Notes", role: "AXButton")
        try await until { !layer.showing }
        XCTAssertEqual(opened?.mountKey, note.mountKey)
        XCTAssertTrue(source.pressed.isEmpty)

        layer.begin(.live, target: nil)
        layer.chooseLiveView(note, inWindow: false)
        await drive.until("the Notes app header") { drive.has("Open in Window", role: "AXButton") }
        XCTAssertEqual(size.width, 612)
        XCTAssertTrue(drive.has("Ask about this", role: "AXButton"))
        drive.press("Ask about this", role: "AXButton")
        try await until { layer.draft.liveTopic?.mountKey == note.mountKey }
        XCTAssertTrue(source.pressed.isEmpty)
    }

    func testDocumentWindowStaysInsideVisibleFrameAndUnavailableAppKeepsPreview() async throws {
        for visible in [CGRect(x: -1_440, y: 35, width: 1_440, height: 870),
                        CGRect(x: 0, y: -768, width: 1_024, height: 718),
                        CGRect(x: 0, y: 0, width: 3_840, height: 2_100)] {
            let frame = DesktopLiveWindows.initialFrame(in: visible)
            XCTAssertTrue(visible.contains(frame))
            XCTAssertGreaterThan(frame.width, 800)
            XCTAssertGreaterThan(frame.height, 590)
        }
        let (layer, _) = try await started()
        let slides = try XCTUnwrap(DesktopApp.all.first { $0.name == "Slides" }).primary(in: .main)
        layer.begin(.live, target: nil)
        layer.chooseLiveView(slides, inWindow: false)
        layer.openInWindow(slides)
        XCTAssertTrue(layer.showing)
        XCTAssertEqual(layer.page, .detail(slides))
        XCTAssertNotNil(layer.explanation)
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

    func testReviewRequiresTheSameDraftAndScheduleEvenWhenActionIDsAreReused() async throws {
        let send = Offer(id: "send", title: "Send", isMain: true)
        func draft(_ text: String) -> Item {
            let mail = LiveThing(id: "mail", title: "Project", reference: "record:so.tilo.mail:project",
                preview: .mail(to: "June", address: "june@example.com", subject: "Project",
                               paragraphs: [text], attachment: nil))
            return Item(id: "draft", at: Date(), .message(Message(.assistant, "Please review.", live: [mail])),
                        offers: [send])
        }
        let approve = Choice(id: "accept", title: "Add", isMain: true)
        func schedule(_ time: String) -> Item {
            Item(id: "event", at: Date(), .event(EventCard(text: "",
                automation: Automation(id: "call", sort: .scheduled, title: "Call", summary: time),
                question: "review", choices: [approve])))
        }
        let old = draft("Original"), revised = draft("Revised")
        let morning = schedule("10:30"), afternoon = schedule("14:00")
        let (layer, source) = try await started([old, morning])
        layer.begin(.updates, target: nil)
        layer.go(.item(old.id, .main))
        source.change(revised)
        try await until { layer.notice(old.id, in: .main)?.content == revised.content }
        layer.take(send, for: old, in: .main)
        XCTAssertFalse(layer.busy)
        XCTAssertTrue(source.pressed.isEmpty)
        layer.take(send, for: revised, in: .main)
        try await until { layer.page == .conversation(.main) }
        XCTAssertEqual(source.pressed, [.init(offer: send.id, item: revised.id, chat: .main)])

        layer.go(.item(morning.id, .main))
        source.change(afternoon)
        try await until { layer.notice(morning.id, in: .main)?.content == afternoon.content }
        layer.respond(to: morning, in: .main, choice: approve)
        XCTAssertFalse(layer.busy)
        layer.respond(to: afternoon, in: .main, choice: approve)
        try await until {
            guard layer.page == .conversation(.main),
                  case .event(let card) = layer.notice(morning.id, in: .main)?.content else { return false }
            return card.answer == approve.id
        }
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
    func testReadOnlyArtifactActionsFollowTheOriginalShareAndRejectStaleOffers() async throws {
        let thing = LiveThing(id: "original", title: "Budget", reference: "record:so.tilo.sheets:sheet-7")
        let similar = LiveThing(id: "another", title: "Budget", reference: "record:so.tilo.sheets:sheet-8")
        let review = Offer(id: "review", title: "Review draft", isMain: true)
        let item = Item(id: "brief", at: Date(), .brief(Brief(title: "Budget", text: "Ready", live: [thing])), offers: [review])
        let other = Item(id: "other", at: Date(), .message(Message(.assistant, "Other", live: [similar])))
        let (layer, source) = try await started([item, other])
        layer.begin(.live, target: nil)
        layer.go(.detail(thing))
        XCTAssertEqual(layer.artifactEntry?.item.id, item.id)
        XCTAssertNil(layer.model.stagedLive)
        XCTAssertTrue(layer.model.openLiveTabs.contains(where: { $0.mountKey == thing.mountKey }))
        layer.go(.detail(similar))
        XCTAssertTrue(try XCTUnwrap(layer.artifactEntry).item.offers.isEmpty)
        layer.back()
        var changed = item
        changed.offers = [Offer(id: review.id, title: "Send now")]
        source.change(changed)
        try await until { layer.artifactEntry?.item.offers == changed.offers }
        layer.take(review, for: item, in: .main)
        XCTAssertFalse(layer.busy)
        XCTAssertTrue(source.pressed.isEmpty)
        source.change(item)
        try await until { layer.artifactEntry?.item.offers == item.offers }
        layer.take(review, for: item, in: .main)
        layer.take(review, for: item, in: .main)
        try await until { layer.page == .conversation(.main) }
        XCTAssertEqual(source.pressed, [.init(offer: review.id, item: item.id, chat: .main)])
    }

    func testAnAppLaunchedFromAThreadDoesNotBecomeTheLastSharedArtifact() async throws {
        let (layer, source) = try await started()
        let thread = try await source.newChat(title: "Weekly numbers")
        let chat = Chat.thread(thread.id)
        try await until { layer.model.threads[thread.id] != nil }
        layer.begin(.live, target: nil, from: chat)
        XCTAssertEqual(layer.originatingChat, chat)
        let notes = try XCTUnwrap(DesktopApp.all.first { $0.name == "Notes" }).primary(in: layer.originatingChat)
        layer.go(.detail(notes))
        XCTAssertEqual(layer.chat, chat)
        XCTAssertNil(layer.latestArtifact)
        layer.back()
        XCTAssertEqual(layer.liveViews.map(\.mountKey), [notes.mountKey])
        layer.go(.detail(notes))
        layer.makeRecording = { TestVoice() }
        layer.perform(.talk)
        try await until { layer.voice == .listening }
        layer.finishVoice()
        try await until { layer.voice == .off }
        XCTAssertEqual(layer.page, .conversation(chat))
        XCTAssertEqual(layer.model.drafts[chat]?.text, "a reply to Maya.")
        XCTAssertNil(layer.model.drafts[.main])
    }

    func testQuietReportsAndCatchUpAreMergedOnceAndReviewKeepsUnansweredChoices() async throws {
        let report = Item(id: "report", at: Date(), .report("Filed the invoices"))
        let decision = Item(id: "decision", at: Date(), .question(Question(id: "deck", text: "Which deck?", choices: [])))
        let (layer, source) = try await started([decision, report])
        let since = SinceLeft(left: Date().addingTimeInterval(-3600),
            waits: [.init(id: "deck", words: "Which deck?", item: decision.id)],
            didAlone: [.init(id: "files", words: report.said, item: report.id),
                       .init(id: "archive", words: "Sorted the inbox")],
            cameIn: [.init(id: "gone", words: "No longer relevant", state: .takenBack)])
        source.setSinceLeft(since)
        try await until { layer.model.sinceLeft == since }
        layer.begin(.updates, target: nil)
        XCTAssertEqual(Set(layer.updates.map(\.item.id)), [report.id, decision.id])
        XCTAssertEqual(layer.catchUp(beside: layer.updates).map(\.line.words), ["Sorted the inbox"])
        layer.quietArrival = report.at
        layer.finishReview(layer.updates)
        XCTAssertFalse(layer.hasQuietArrival)
        XCTAssertEqual(layer.updates.map(\.item.id), [decision.id])
        XCTAssertTrue(layer.catchUp(beside: layer.updates).isEmpty)
        let recent = Item(id: "new", at: report.at.addingTimeInterval(30), .report("Another review"))
        source.replace([decision, report, recent])
        try await until { layer.updates.first?.item == recent }
        XCTAssertEqual(layer.updates.map(\.item.id), [recent.id, decision.id])
    }

    func testDeliveryControlsRespectWorkspaceHoldsAndSurviveRelaunch() throws {
        let suite = "test.alerts.\(UUID().uuidString)"
        let prefs = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { prefs.removePersistentDomain(forName: suite) }
        let settings = DesktopNotifications()
        settings.restore(from: prefs)
        let decision = Item(id: "d", at: Date(), .question(Question(id: "yes", text: "Review?", choices: [])))
        var notice = try XCTUnwrap(NoticePlan.notice(for: decision, in: .main))
        XCTAssertEqual(settings.delivery(for: notice), .banner)
        notice.pushHeld = true
        XCTAssertEqual(settings.delivery(for: notice), .quiet)
        settings.toggle(.decision)
        notice.pushHeld = false
        XCTAssertEqual(settings.delivery(for: notice), .quiet)
        XCTAssertEqual(settings.delivery(for: .brief), .banner)
        XCTAssertEqual(settings.delivery(for: .quiet), .quiet)
        settings.toggle(.quiet)
        let restored = DesktopNotifications()
        restored.restore(from: prefs)
        XCTAssertEqual(restored.delivery(for: notice), .quiet)
        XCTAssertEqual(restored.delivery(for: .quiet), .inbox)
        restored.toggle(.decision)
        XCTAssertEqual(restored.delivery(for: notice), .banner)
        notice.pushHeld = true
        XCTAssertEqual(restored.delivery(for: notice), .quiet)
    }

    func testRefusedSnoozeDoesNotDismissOrPromiseAFalseReminder() async throws {
        let item = Item(id: "call", at: Date(), .reminder("Call Maya"))
        let (layer, _) = try await started([item])
        layer.begin(.updates, target: nil)
        layer.go(.item(item.id, .main))
        layer.snooze = { _, _, _ in throw SourceProblem.refused("Notifications are disabled") }
        layer.remindLater(item, in: .main)
        try await until { !layer.busy }
        XCTAssertEqual(layer.problem, "Notifications are disabled")
        XCTAssertTrue(layer.showing)
        XCTAssertEqual(layer.page, .item(item.id, .main))
    }

    private func notesAndMail(_ layer: DesktopLayer) -> WindowSnapshot {
        let sources = [
            CaptureWindow(id: 7, owner: 11, application: "Writer", title: "Outline",
                          frame: CGRect(x: 0, y: 0, width: 500, height: 500), primary: true),
            CaptureWindow(id: 9, owner: 12, application: "Mail", title: "Budget",
                          frame: CGRect(x: 500, y: 0, width: 500, height: 500), primary: false),
        ]
        layer.windowContext.trusted = { true }
        layer.windowContext.visible = { $0.sources }
        layer.windowContext.read = { window in
            .ready(WindowContext(application: window.application, title: window.title,
                                 outline: window.primary ? "Quarterly plan" : "Ask the team for totals.",
                                 primary: window.primary), partial: false)
        }
        return WindowSnapshot(application: snapshot.application, title: snapshot.title, png: snapshot.png, sources: sources)
    }

    func testAddingContextIsExplicitAndCanBeDeniedOrRestrictedToThePicturedApp() async throws {
        let (layer, _) = try await started()
        let image = notesAndMail(layer)
        let context = layer.windowContext
        let suite = "test.window.\(UUID().uuidString)"
        let prefs = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { prefs.removePersistentDomain(forName: suite) }
        context.restore(from: prefs)
        var requests = 0
        context.request = { requests += 1 }
        context.trusted = { false }
        layer.begin(.ask, target: window)
        layer.stage(image)
        XCTAssertEqual(context.mode, .image)
        XCTAssertTrue(context.sources.isEmpty)
        XCTAssertFalse(context.needsAccess)
        context.choose(.nearby)
        XCTAssertTrue(context.needsAccess)
        XCTAssertEqual(requests, 0)
        XCTAssertTrue(context.selected.isEmpty)
        context.allow()
        XCTAssertEqual(requests, 1)
        XCTAssertTrue(layer.canSubmit)
        context.trusted = { true }
        context.choose(.window)
        try await until { !context.pending }
        XCTAssertEqual(context.sources.map(\.application), ["Writer"])
        XCTAssertEqual(context.selected.map(\.application), ["Writer"])
        let restored = DesktopWindowContext()
        restored.restore(from: prefs)
        XCTAssertEqual(restored.mode, .window)
        XCTAssertTrue(restored.sources.isEmpty)
        XCTAssertTrue(restored.selected.isEmpty)
        XCTAssertEqual(prefs.persistentDomain(forName: suite)?.count, 1)
        context.choose(.image)
        XCTAssertTrue(context.readings.isEmpty)
        XCTAssertTrue(context.selected.isEmpty)
        layer.text = "Share the screenshot"
        layer.submit()
        try await until { layer.conversation.items.last?.id.value.hasPrefix("local-") == false }
        XCTAssertNil(layer.conversation.items.last?.message?.windowReference)
    }

    func testExcludingANeighborKeepsItOutOfTheNewThreadAndItsTitle() async throws {
        let (layer, _) = try await started()
        let image = notesAndMail(layer)
        layer.begin(.newChat, target: window)
        layer.text = "Compare these"
        layer.stage(image)
        let context = layer.windowContext
        context.choose(.nearby)
        try await until { !context.pending }
        XCTAssertEqual(context.selected.map(\.application), ["Writer", "Mail"])
        XCTAssertTrue(context.caption(for: "Writer").contains("Mail"))
        context.toggle(image.sources[1])
        XCTAssertNil(context.readings[9])
        XCTAssertFalse(context.caption(for: "Writer").contains("Mail"))
        layer.perform(.shortcuts)
        let input = TestVoice()
        layer.makeRecording = { input }
        layer.perform(.talk)
        try await until { layer.voice == .listening }
        XCTAssertEqual(layer.page, .fresh)
        XCTAssertNotNil(layer.snapshot)
        layer.inspecting = true
        layer.back()
        XCTAssertEqual(layer.voice, .listening)
        layer.cancelVoice()
        layer.submit()
        try await until { layer.model.threads.count == 1 && layer.conversation.items.last?.id.value.hasPrefix("local-") == false }
        XCTAssertEqual(layer.model.recentThreads.first?.title, "Compare these")
        let message = try XCTUnwrap(layer.conversation.items.last?.message)
        XCTAssertEqual(message.text, "Compare these")
        XCTAssertEqual(message.attachments.map(\.name), ["Writer window.png"])
        let reference = try XCTUnwrap(message.windowReference)
        XCTAssertTrue(reference.contains("Quarterly plan"))
        XCTAssertFalse(reference.contains("Mail"))
        XCTAssertFalse(reference.contains("totals"))
        XCTAssertTrue(context.selected.isEmpty)
        XCTAssertTrue(layer.model.conversation(.main).items.isEmpty)
    }

    func testNearbyTextTransfersIntoTheCorrectFullComposerAndCanStillBeRemoved() async throws {
        let (layer, source) = try await started()
        let thread = try await source.newChat(title: "Budget")
        let chat = Chat.thread(thread.id)
        let image = notesAndMail(layer)
        layer.takeWindow = { _ in image }
        layer.begin(.ask, target: window, from: chat)
        layer.text = "What changed?"
        layer.perform(.shortcuts)
        layer.perform(.capture)
        try await until { layer.snapshot != nil }
        XCTAssertEqual(layer.page, .conversation(chat))
        layer.windowContext.choose(.nearby)
        try await until { !layer.windowContext.pending }
        layer.perform(.live)
        layer.expand()
        XCTAssertEqual(layer.model.chat, chat)
        XCTAssertNil(layer.model.drafts[.main])
        let draft = try XCTUnwrap(layer.model.drafts[chat])
        XCTAssertEqual(draft.files.count, 1)
        XCTAssertEqual(draft.files[0].snapshot, image.png)
        XCTAssertEqual(draft.files[0].windowContext.map(\.application), ["Writer", "Mail"])
        XCTAssertFalse(FileManager.default.fileExists(atPath: draft.files[0].url.path))
        XCTAssertTrue(draft.textForSending.contains("Ask the team for totals"))
        XCTAssertNil(layer.snapshot)
        XCTAssertTrue(layer.windowContext.selected.isEmpty)
        layer.model.drafts[chat]?.files[0].windowContext.removeFirst()
        let sent = try XCTUnwrap(layer.model.drafts[chat]?.textForSending)
        XCTAssertTrue(sent.contains("Mail"))
        XCTAssertFalse(sent.contains("Quarterly plan"))
        XCTAssertTrue(layer.model.conversation(chat).items.isEmpty)
    }

    func testMovedWindowAndRevokedAccessCannotAddTextToTheDraft() async throws {
        let (layer, _) = try await started()
        let image = notesAndMail(layer)
        let context = layer.windowContext
        context.visible = { Array($0.sources.prefix(1)) }
        layer.begin(.ask, target: window)
        layer.stage(image)
        context.choose(.nearby)
        try await until { !context.pending }
        XCTAssertEqual(context.readings[9], .unavailable)
        XCTAssertEqual(context.selected.map(\.application), ["Writer"])
        context.trusted = { false }
        layer.expand()
        let file = try XCTUnwrap(layer.model.drafts[.main]?.files.first)
        XCTAssertTrue(file.windowContext.isEmpty)
        XCTAssertEqual(file.snapshot, image.png)
    }

    func testPendingReadsBlockSubmissionAndCannotCrossDismissalOrSignOut() async throws {
        let (layer, source) = try await started()
        let image = notesAndMail(layer)
        let gate = WindowGate()
        let context = layer.windowContext
        context.read = { window in await gate.wait(window) }
        layer.begin(.ask, target: window)
        layer.stage(image)
        context.choose(.nearby)
        try await until { gate.pending.count == 2 }
        XCTAssertFalse(layer.canSubmit)
        layer.expand()
        layer.submit()
        XCTAssertTrue(layer.showing)
        XCTAssertTrue(layer.conversation.items.isEmpty)
        context.toggle(image.sources[1])
        gate.release(9)
        try await until { gate.finished.contains(9) }
        XCTAssertNil(context.readings[9])
        layer.dismiss()
        layer.begin(.newChat, target: window)
        gate.release(7)
        try await until { gate.finished.contains(7) }
        XCTAssertTrue(context.selected.isEmpty)
        XCTAssertNil(layer.snapshot)
        XCTAssertTrue(layer.draft.files.isEmpty)
        layer.stage(image)
        try await until { gate.pending.count == 2 }
        source.set(Session.signedOut)
        try await until { layer.model.person == nil }
        layer.followSession()
        for id: CGWindowID in [7, 9] { gate.release(id) }
        await Task.yield()
        XCTAssertTrue(context.readings.isEmpty)
        XCTAssertTrue(context.sources.isEmpty)
        XCTAssertNil(layer.snapshot)
        XCTAssertFalse(layer.showing)
    }

}

@MainActor private final class WindowGate {
    var pending = [CGWindowID: CheckedContinuation<MacWindowReading, Never>]()
    var finished = Set<CGWindowID>()

    func wait(_ window: CaptureWindow) async -> MacWindowReading {
        let reading = await withCheckedContinuation { pending[window.id] = $0 }
        finished.insert(window.id)
        return reading
    }

    func release(_ id: CGWindowID) {
        pending.removeValue(forKey: id)?.resume(returning:
            .ready(WindowContext(application: "Old app", title: "Old draft", outline: "Private", primary: false),
                   partial: false))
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
