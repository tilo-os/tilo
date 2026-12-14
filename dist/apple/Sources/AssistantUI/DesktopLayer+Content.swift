#if os(macOS)
import AppKit
import AssistantCore
import Foundation

/// Standard workspace packages. A card opens the package's real primary resource on
/// the current device. Any other shared resource is reachable through open views.
struct DesktopApp: Identifiable {
    let name: String
    let symbol: String
    let package: String
    var id: String { "so.tilo." + package }

    init(_ name: String, _ symbol: String, _ package: String) {
        self.name = name
        self.symbol = symbol
        self.package = package
    }

    static let all: [DesktopApp] = [
        .init("Writer", "pencil.line", "word-processor"), .init("Notes", "note.text", "notes"),
        .init("Files", "folder", "file-explorer"), .init("Mail", "envelope", "mail"),
        .init("Calendar", "calendar", "calendar"), .init("Tasks", "checklist", "tasks"),
        .init("Sheets", "tablecells", "sheets"), .init("Slides", "rectangle.on.rectangle", "slides"),
        .init("Board", "rectangle.split.3x1", "lang.board"), .init("Browser", "globe", "browser"),
        .init("Contacts", "person.2", "contacts"), .init("Today", "sun.max", "lang.today"),
        .init("Code Editor", "chevron.left.forwardslash.chevron.right", "code-editor"),
        .init("Terminal", "terminal", "terminal"), .init("Git", "arrow.triangle.branch", "git-client"),
        .init("PDF Viewer", "doc.richtext", "pdf-viewer"), .init("Views", "square.stack", "lang.views"),
    ]

    func primary(in chat: Chat) -> LiveThing {
        let reference = "record:\(id):\(OpenLink.primaryRecord)"
        return LiveThing(id: .init(reference), title: name, chat: chat, reference: reference, appName: name)
    }
}

extension DesktopLayer {
    enum Artifact {
        case live(LiveThing)
        case attachment(Attachment, Chat)
        case event(DesktopEntry)

        var title: String {
            switch self {
            case .live(let thing): thing.title
            case .attachment(let file, _): file.name
            case .event(let entry): entry.item.said
            }
        }

        var caption: String {
            switch self {
            case .live(let thing): thing.appName ?? "Live view"
            case .attachment: "File"
            case .event: "Schedule"
            }
        }
    }

    func title(of chat: Chat) -> String {
        switch chat {
        case .main: "Assistant"
        case .thread(let id): model.threads[id]?.title ?? "Chat"
        case .subAgent(let id): model.subAgent(id)?.title ?? "Sub-agent"
        }
    }

    var recent: [Chat] {
        let known = [Chat.main] + model.threads.keys.map(Chat.thread) + model.subAgents.map { .subAgent($0.id) }
        let dates = known.map { ($0, model.conversation($0).items.last?.at ?? .distantPast) }
        return dates.sorted { $0.1 == $1.1 ? $0.0.routeName < $1.0.routeName : $0.1 > $1.1 }.map(\.0)
    }

    var latestArtifact: Artifact? {
        var newest: (Date, Artifact)?
        for chat in recent {
            for item in model.conversation(chat).items.reversed() {
                if let newest, item.at <= newest.0 { break }
                if case .event = item.content {
                    newest = (item.at, .event(DesktopEntry(chat: chat, item: item)))
                    break
                }
                if item.message?.author != .person {
                    if let thing = item.live.last {
                        newest = (item.at, .live(model.withLiveTitle(thing)))
                        break
                    }
                    if let file = item.attachments.last {
                        newest = (item.at, .attachment(file, chat))
                        break
                    }
                }
            }
        }
        return newest?.1 ?? model.openLiveTabs.last.map(Artifact.live)
    }

    var liveViews: [LiveThing] {
        var seen = Set<String>()
        let shared = recent.flatMap { model.liveThings(in: $0) }
        return (model.openLiveTabs.reversed() + shared).filter { seen.insert($0.mountKey).inserted }
    }

    var updates: [DesktopEntry] {
        var entries: [DesktopEntry] = []
        for chat in recent {
            for item in model.conversation(chat).items.suffix(100).reversed() {
                guard let notice = NoticePlan.notice(for: item, in: chat) else { continue }
                if item.waits || !notice.interrupts || item.isImportant || notice.kind == .brief || notice.kind == .reminder {
                    entries.append(DesktopEntry(chat: chat, item: item))
                }
            }
        }
        return entries.sorted { $0.item.at > $1.item.at }
    }

    func open(_ artifact: Artifact) {
        switch artifact {
        case .live(let thing): go(.detail(thing))
        case .event(let entry): go(.item(entry.item.id, entry.chat))
        case .attachment(let file, let chat): openFile(file, in: chat)
        }
    }

    func openFile(_ file: Attachment, in chat: Chat) {
        performAsync { [self] in
            let url = try await model.source.file(of: file.id)
            try Task.checkCancellation()
            guard url.isFileURL else { throw SourceProblem.refused("This file is unavailable.") }
            go(.preview(file, url, chat))
        }
    }

    func notice(_ id: Item.ID, in chat: Chat) -> Item? {
        model.conversation(chat).items.first { $0.id == id }
    }

    func respond(to item: Item, in chat: Chat, choice: Choice) {
        guard let current = notice(item.id, in: chat),
              case .question(let question) = current.content, question.waits,
              question.choices.contains(where: { $0.id == choice.id }) else { return }
        performAsync { [self] in
            try await model.source.answer(question.id, with: choice.id)
            try Task.checkCancellation()
            go(.conversation(chat))
        }
    }

    func take(_ offer: Offer, for item: Item, in chat: Chat) {
        guard notice(item.id, in: chat)?.offers.contains(where: { $0.id == offer.id }) == true else { return }
        performAsync { [self] in
            try await model.source.take(offer.id, of: item.id, in: chat)
            try Task.checkCancellation()
            go(.conversation(chat))
        }
    }

    func remindLater(_ item: Item, in chat: Chat) {
        guard let snooze else { return }
        performAsync { [self] in
            try await snooze(item, chat, 600)
            try Task.checkCancellation()
            dismiss()
        }
    }
}
#endif
