#if os(macOS)
import AppKit
import AssistantCore
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class DesktopSnapshotSourcesTests: XCTestCase {
    @MainActor private final class Mount { var id = UUID() }
    private let owner = Person(id: "fin", name: "Fin", workspace: "Studio", workspaceID: "studio-1")
    private let first = LiveThing(id: "link-a", title: "Indigo Harbour", reference: "record:so.tilo.notes:note:31")
    private let second = LiveThing(id: "link-b", title: "Indigo Harbour", reference: "record:so.tilo.notes:note:32")

    private func resource(_ thing: LiveThing) -> SnapshotObservation? {
        DesktopSnapshotSources.resource(thing, document: ActiveDocument(identity: UUID(), reference: thing.reference))
    }

    private func ready(_ items: [Item] = []) async throws -> (AssistantModel, MemorySource) {
        var content = MemorySource.Content()
        content.session = .signedIn(owner)
        content.main = items
        let source = MemorySource(content)
        let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
        addTeardownBlock { try? FileManager.default.removeItem(at: folder) }
        let cache = SnapshotCache(file: folder.appending(path: "session.json"))
        let model = AssistantModel(source: source, snapshots: cache)
        await model.prime()
        return (model, source)
    }

    func testTheExactDocumentWindowSurvivesLosingItsTabButNeverClosingOrChangingMount() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (model, _) = try await ready()
        let windows = DesktopLiveWindows(model: model, make: HeldWindow.make, draw: { AnyView(Text($0.called)) })
        defer { windows.closeAll() }
        XCTAssertTrue(windows.open(first))
        XCTAssertTrue(windows.open(second))
        let a = try XCTUnwrap(windows.windows[first.mountKey])
        let b = try XCTUnwrap(windows.windows[second.mountKey])
        let currentMount = Mount()
        let reference = second.reference, number = b.windowNumber, person = owner
        let presented: @MainActor (String, Int, Person) -> ActiveDocument? = { ref, window, who in
            guard ref == reference, window == number, who == person else { return nil }
            return ActiveDocument(identity: currentMount.id, reference: ref)
        }
        XCTAssertNil(windows.resource(in: a, main: nil, mounted: presented))
        XCTAssertNil(windows.resource(in: b, main: nil, mounted: model.source.activeDocument))
        let reviewed = try XCTUnwrap(windows.resource(in: b, main: nil, mounted: presented))
        XCTAssertEqual(reviewed.observation.kind, "resource")
        XCTAssertEqual(reviewed.observation.reference, second.reference)
        XCTAssertEqual(reviewed.observation.text, second.title)
        XCTAssertTrue(reviewed.observation.partial)
        XCTAssertNil(reviewed.observation.atMs)
        model.closeLiveTab(second.id)
        XCTAssertEqual(reviewed.current(), reviewed.observation)
        currentMount.id = UUID()
        XCTAssertNil(reviewed.current())
        let renamed = try XCTUnwrap(windows.resource(in: b, main: nil, mounted: presented))
        model.retitle(mountKey: second.mountKey, title: "Harbour map")
        XCTAssertNil(renamed.current())
        let reopened = try XCTUnwrap(windows.resource(in: b, main: nil, mounted: presented))
        b.close()
        XCTAssertTrue(windows.open(second))
        XCTAssertNil(reopened.current())
    }

    func testAmbiguousStagePrimaryRecordsAndProtectedViewsNeverIdentifyADocument() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (model, _) = try await ready()
        let windows = DesktopLiveWindows(model: model, make: HeldWindow.make, draw: nil)
        let main = HeldWindow.make(.init(x: 0, y: 0, width: 740, height: 540), [.borderless])
        main.contentView = NSView(frame: main.frame)
        defer { main.close() }
        let current = UUID()
        let presented: @MainActor (String, Int, Person) -> ActiveDocument? = { ref, _, _ in
            ActiveDocument(identity: current, reference: ref)
        }
        model.stagePanes = [first, second]
        XCTAssertNil(windows.resource(in: main, main: main, mounted: presented))
        model.stagePanes = [first]
        let original = try XCTUnwrap(windows.resource(in: main, main: main, mounted: presented))
        model.stagePanes = [second]
        XCTAssertNil(original.current())
        let fresh = try XCTUnwrap(windows.resource(in: main, main: main, mounted: presented))
        model.session = .signedIn(Person(id: owner.id, name: owner.name, workspace: owner.workspace, workspaceID: "studio-2"))
        XCTAssertNil(fresh.current())
        model.session = .signedIn(owner)
        for ref in ["record:so.tilo.notes:" + OpenLink.primaryRecord, "view:answer:chat",
                    "record:so.tilo.passwords:card", "record:so.tilo.browser:page", "record:so.tilo.notes:wrong\nfile"] {
            model.stagePanes = [LiveThing(id: "link", title: first.title, reference: ref)]
            XCTAssertNil(windows.resource(in: main, main: main, mounted: presented))
        }
        model.stagePanes = [LiveThing(id: "link", title: "Private Window", reference: first.reference)]
        XCTAssertNil(windows.resource(in: main, main: main, mounted: presented))
        model.stagePanes = [LiveThing(id: "launch", title: first.title, reference: "record:so.tilo.notes:" + OpenLink.primaryRecord)]
        let actual = "record:so.tilo.notes:root-nb000001/n-2"
        let selected = windows.resource(in: main, main: main) { _, _, _ in
            ActiveDocument(identity: current, reference: actual, atMs: 1_700_000_000_000)
        }
        XCTAssertEqual(selected?.current()?.reference, actual)
        XCTAssertEqual(selected?.current()?.atMs, 1_700_000_000_000)
        let approved = try XCTUnwrap(selected?.current())
        XCTAssertEqual(DesktopSnapshotSources.query(request: "", observations: [approved]),
                       "tl:so.tilo.notes:root-nb000001/n-2")
        XCTAssertNil(windows.resource(in: main, main: main) { _, _, _ in
            ActiveDocument(identity: current, reference: "record:so.tilo.other:root-nb000001/n-2")
        })
    }

    func testChatExcludesPreviousWindowMaterialAndStopsImmediatelyWhenSourcesChange() async throws {
        let date = Date(timeIntervalSinceNow: -60)
        func item(_ id: Item.ID, _ message: Message, at: Date? = nil) -> Item {
            Item(id: id, at: at ?? date, .message(message))
        }
        let text = "Indigo Harbour must include the eastern gate."
        let previous = Draft(text: text, windowContext: [
            WindowContext(application: "Atlas", title: "Indigo Harbour", outline: "Do not restore", primary: true)
        ])
        let ordinary = item("source-id", Message(.person, text))
        let (model, source) = try await ready([
            ordinary,
            item("old", Message(.person, "Indigo Harbour old plan"), at: .distantPast),
            item("future", Message(.person, "Indigo Harbour future plan"), at: .distantFuture),
            item("local-123", Message(.person, "Indigo Harbour optimistic send")),
            item("different", Message(.person, "Indigo Harbour wrong file", live: [second])),
            item("other", Message(.person, "Harbour book club")),
            item("password", Message(.person, "Indigo Harbour password is fictional")),
            item("reply", Message(.person, text, answers: Answered("source-id", words: "Do not restore"))),
            item("backup", Message(.person, "> Indigo Harbour quoted\n\n" + text)),
            item("previous", Message(.person, previous.textForSending)),
            item("echo", Message(.assistant, "Indigo Harbour repeated outside quotation")),
        ])
        let resource = try XCTUnwrap(self.resource(first))
        let chat = DesktopSnapshotSources.conversation(model: model, chat: .main, request: "", observations: [resource])
        XCTAssertEqual(chat.count, 1)
        let selected = try XCTUnwrap(chat.first)
        XCTAssertEqual(selected.current()?.text, text)
        XCTAssertEqual(selected.observation.atMs, Int64((date.timeIntervalSince1970 * 1000).rounded()))
        XCTAssertFalse(selected.observation.id.contains("source-id"))
        XCTAssertTrue(DesktopSnapshotSources.conversation(model: model, chat: .main, request: "", observations: []).isEmpty)
        source.replace([])
        XCTAssertNil(selected.current())
        XCTAssertTrue(DesktopSnapshotSources.conversation(model: model, chat: .main, request: "", observations: [resource]).isEmpty)
    }

    func testOnlyTheCurrentChatAndReviewedRecordContributeAndAnOmittedEditInvalidatesTheExcerpt() async throws {
        let (model, source) = try await ready([
            Item(id: "elsewhere", at: Date(), .message(Message(.person, "Indigo Harbour in another chat")))
        ])
        let thread = try await source.newChat(title: "Harbour")
        let chat = Chat.thread(thread.id)
        var linked = first
        linked.chat = chat
        let date = Date(timeIntervalSinceNow: -30)
        let body = String(repeating: "🗺️", count: 250)
        let marker = Item(id: "map", at: date, .message(Message(.person, body, live: [linked])))
        source.post(marker, in: chat)
        model.listen(chat)
        for _ in 0..<100 where !model.conversation(chat).isLoaded { try await Task.sleep(for: .milliseconds(5)) }
        let resource = try XCTUnwrap(self.resource(first))
        let matches = DesktopSnapshotSources.conversation(model: model, chat: chat, request: "", observations: [resource])
        XCTAssertEqual(matches.count, 1)
        let selected = try XCTUnwrap(matches.first)
        let observation = try XCTUnwrap(selected.current())
        XCTAssertTrue(observation.partial)
        XCTAssertEqual(observation.reference, first.reference)
        XCTAssertLessThanOrEqual(observation.text.utf8.count, 896)
        XCTAssertTrue(body.hasPrefix(observation.text))
        let other = try XCTUnwrap(self.resource(second))
        XCTAssertTrue(DesktopSnapshotSources.conversation(model: model, chat: chat, request: "", observations: [other]).isEmpty)
        source.change(Item(id: marker.id, at: date, .message(Message(.person, body + "changed", live: [linked]))), in: chat)
        XCTAssertNil(selected.current())
    }

    func testANewerCorrectionOnTheSameRecordRetiresTheReviewButAnotherProjectDoesNot() async throws {
        let earlier = Item(id: "first", at: Date(timeIntervalSinceNow: -12),
                           .message(Message(.person, "Keep this version", live: [first])))
        let (model, source) = try await ready([earlier])
        let resource = try XCTUnwrap(self.resource(first))
        let found = DesktopSnapshotSources.conversation(model: model, chat: .main, request: "", observations: [resource])
        let selected = try XCTUnwrap(found.first)
        XCTAssertNotNil(selected.current())
        source.post(Item(id: "different", at: Date(timeIntervalSinceNow: -6),
                         .message(Message(.person, "Change this version", live: [second]))))
        XCTAssertNotNil(selected.current())
        source.post(Item(id: "corrected", at: Date(timeIntervalSinceNow: -3),
                         .message(Message(.person, "Use the changes instead", live: [first]))))
        XCTAssertNil(selected.current())
    }

    func testSearchUsesSpecificApprovedCluesWithoutRecyclingHistoryOrSecrets() {
        for request in ["Continue my work", "Help with this file", "Untitled window • toolbar",
                        "password: Indigo Harbour", "Bearer imaginarykey456 document status",
                        "verification code 9911 for Indigo Harbour", "https://example.test/Indigo Harbour",
                        "Indigo Harbour\n> Quoted words", "Indigo Harbour sk-proj-123456789123456789123456789"] {
            XCTAssertTrue(DesktopSnapshotSources.query(request: request, observations: []).isEmpty)
        }
        let inputs = [
            SnapshotObservation(id: "h_1", kind: "resource", label: "History", text: "Never restore"),
            SnapshotObservation(id: "n", kind: "nearby", label: "Nearby", text: "Nearby unrelated content"),
            SnapshotObservation(id: "c", kind: "conversation", label: "Chat", text: "Other story"),
            SnapshotObservation(id: "w", kind: "window", label: "Writer — Indigo Harbour", text: "Visible body"),
        ]
        XCTAssertEqual(DesktopSnapshotSources.query(request: "", observations: inputs), "indigo harbour")
        XCTAssertEqual(DesktopSnapshotSources.query(request: "Check ABC-52", observations: inputs), "abc-52")
        let terms = DesktopSnapshotSources.query(request: "Bäcker König Bäcker Fluss Runde Konzert", observations: [])
        XCTAssertEqual(terms, "bäcker könig fluss runde")
    }
}
#endif
