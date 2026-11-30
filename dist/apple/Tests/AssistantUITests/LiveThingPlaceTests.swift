#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// The card a live thing stands in, drawn and read pixel by pixel. Nothing is taken from a screen.
@MainActor
final class LiveThingPlaceTests: XCTestCase {
    /// A thing that does not say its own height, drawn by a source's view sixty points high: the
    /// card is as high as what is drawn in it, filled whole in the cards' tone, and cut round.
    ///
    /// Tolerance: 1 of 255 for each of red, green and blue.
    func testTheCardIsAsHighAsWhatIsDrawnInItAndFilledInTheCardsTone() async throws {
        let model = AssistantModel(source: Drawing.source(), snapshots: cacheOfTheCheck())
        await model.prime()
        let thing = LiveThing(id: "document", title: "Word Processor", reference: "shared:document")
        let view = AssistantRoot(model: model) {
            HStack(spacing: 0) {
                LiveThingPlace(thing: thing).frame(width: 300)
                Rectangle().fill(Token.raised).frame(width: 40, height: 40)
            }
            .padding(20)
            .background(Token.content)
        }
        .environment(\.liveThingView, { _ in AnyView(Color.clear.frame(height: 60)) })
        .environment(\.colorScheme, .dark)
        let hosting = NSHostingView(rootView: view)
        let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 380, height: 500), [.borderless])
        window.contentView = hosting
        defer { window.contentView = nil; window.close() }
        await Drive(window).settle(300)
        let size = hosting.fittingSize
        XCTAssertGreaterThan(size.height - 40, 60)
        XCTAssertLessThan(size.height - 40, 120)
        window.setContentSize(size)
        hosting.frame = CGRect(origin: .zero, size: size)
        await Drive(window).settle(200)
        let pixels = try XCTUnwrap(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
        hosting.cacheDisplay(in: hosting.bounds, to: pixels)
        let scale = CGFloat(pixels.pixelsWide) / size.width
        func colour(_ x: CGFloat, _ y: CGFloat) -> [Int] {
            guard let colour = pixels.colorAt(x: Int(x * scale), y: Int(y * scale)), colour.numberOfComponents >= 3 else { return [-1, -1, -1] }
            var parts = [CGFloat](repeating: 0, count: colour.numberOfComponents)
            colour.getComponents(&parts)
            return parts.prefix(3).map { Int(($0 * 255).rounded()) }
        }
        func far(_ one: [Int], _ other: [Int]) -> Int { zip(one, other).map { abs($0 - $1) }.max() ?? 255 }
        let ground = colour(4, 4), tone = colour(20 + 300 + 20, size.height / 2)
        XCTAssertGreaterThanOrEqual(far(tone, ground), 8)
        XCTAssertLessThanOrEqual(far(colour(20 + 150, size.height / 2), tone), 1)
        XCTAssertLessThanOrEqual(far(colour(20 + 150, 20 + 3), tone), 1)
        XCTAssertLessThanOrEqual(far(colour(20 + 1, 20 + 1), ground), 1)
    }

    /// A thing the person's own assistant shared for them carries no inline Stop sharing button.
    func testAThingTheirAssistantSharedForThemCarriesStopSharingAndNoOtherThingDoes() async throws {
        if let faces = ProcessInfo.processInfo.environment["TILO_FONTS_DIR"] { Typeface.register(in: URL(fileURLWithPath: faces)) }
        for scheme in [ColorScheme.light, .dark] {
            let model = AssistantModel(source: Recording(Drawing.source()), snapshots: cacheOfTheCheck())
            await model.prime()
            let theirs = LiveThing(id: "poem", title: "A poem", reference: "shared:poem", theirsToEnd: true)
            let other = LiveThing(id: "letter", title: "A letter", reference: "shared:letter")
            let view = AssistantRoot(model: model) {
                VStack(alignment: .leading, spacing: 16) {
                    LiveThingPlace(thing: theirs)
                    LiveThingPlace(thing: other)
                }
                .frame(width: 320).padding(20).background(Token.content)
            }
            .environment(\.liveThingView, { thing in AnyView(Lines(title: thing.title)) })
            .environment(\.colorScheme, scheme)
            let hosting = NSHostingView(rootView: view)
            let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 360, height: 420), [.borderless])
            window.contentView = hosting
            let drive = Drive(window)
            await drive.settle(300)
            window.setContentSize(hosting.fittingSize)
            await drive.settle(200)
            XCTAssertEqual(drive.nodes(AssistantWords.stopSharing.said, role: "AXButton").count, 0)
            window.contentView = nil
            window.close()
        }
    }

    func testOnlyNewestCardAndMessageCardMountInlinePerMountKey() async throws {
        var c = MemorySource.Content(); c.session = .signedIn(Drawing.person)
        let ref = "record:so.tilo.word-processor:doc-dup", aid = SubAgent.ID("a-1"), subChat = Chat.subAgent(aid)
        let (older, newer) = (LiveThing(id: "m-old", title: "Draft Plan", chat: .main, reference: ref), LiveThing(id: "m-new", title: "Final Plan", chat: .main, reference: ref))
        let (pinned, inMsg) = (LiveThing(id: "agent-pinned", title: "Spec", chat: subChat, reference: ref), LiveThing(id: "msg-live", title: "Spec v2", chat: subChat, reference: ref))
        c.main = [Item(id: "m-old", at: Drawing.now, .message(Message(.assistant, "First.", live: [older]))),
                  Item(id: "m-new", at: Drawing.now.addingTimeInterval(30), .message(Message(.assistant, "Updated.", live: [newer])))]
        c.subAgents = [SubAgent(id: aid, title: "Write spec", state: .working, started: Drawing.now, live: pinned)]
        c.subAgentChats[aid] = [Item(id: "msg-1", at: Drawing.now, .message(Message(.assistant, "Spec.", live: [inMsg])))]
        let model = AssistantModel(source: MemorySource(c), snapshots: cacheOfTheCheck()); await model.prime()

        for (chat, expectedID) in [(Chat.main, newer.id), (subChat, inMsg.id)] {
            let s = InlinePreviewState()
            let view = AssistantRoot(model: model) { ConversationView(chat: chat).frame(width: 480, height: 520).background(Token.content) }
                .environment(\.liveThingView, { live in AnyView(InlinePreviewStub(id: live.id, title: live.called, state: s)) })
            let window = HeldWindow.make(NSRect(x: 0, y: 0, width: 480, height: 520), [.borderless]); window.contentView = NSHostingView(rootView: view)
            let drive = Drive(window)
            await drive.until("only newest mounts") { s.activeIDs == [expectedID] }; await drive.settle(120)
            XCTAssertTrue(s.visibleCount == 1 && s.seenIDs == [expectedID])
            window.contentView = nil; window.close()
        }
    }
}

@MainActor private final class InlinePreviewState { var visibleCount = 0; var activeIDs: [LiveThing.ID] = []; var seenIDs: Set<LiveThing.ID> = [] }
private struct InlinePreviewStub: View {
    var id: LiveThing.ID; let title: String; let state: InlinePreviewState
    var body: some View {
        Text(title).frame(maxWidth: .infinity, minHeight: 90)
            .onAppear { state.visibleCount += 1; state.activeIDs.append(id); state.seenIDs.insert(id) }
            .onDisappear { state.visibleCount = max(0, state.visibleCount - 1); state.activeIDs.removeAll { $0 == id } }
    }
}

private struct Lines: View {
    let title: String
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.tilo(14, .medium)).foregroundStyle(Token.ink)
            Text("The page is shared, the cursor waits.").font(.small12).foregroundStyle(Token.ink3)
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .topLeading).frame(height: 80, alignment: .topLeading)
    }
}
#endif
