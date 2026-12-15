#if os(macOS)
import AppKit
import AssistantCore
import Foundation
import UniformTypeIdentifiers

/// Standard workspace packages. A card opens the package's real primary resource on
/// the current device. Any other shared resource is reachable through open views.
struct DesktopApp: Identifiable {
    let name: String
    let symbol: String
    let package: String
    /// The app's viewport between the shared title and question controls.
    let previewHeight: CGFloat
    var id: String { "so.tilo." + package }

    init(_ name: String, _ symbol: String, _ package: String, _ previewHeight: CGFloat) {
        self.name = name
        self.symbol = symbol
        self.package = package
        self.previewHeight = previewHeight
    }

    static let all: [DesktopApp] = [
        .init("Writer", "pen-line", "word-processor", 293), .init("Notes", "file-text", "notes", 263),
        .init("Files", "folder", "file-explorer", 279), .init("Mail", "mail", "mail", 348),
        .init("Calendar", "calendar", "calendar", 237), .init("Tasks", "list-checks", "tasks", 280),
        .init("Sheets", "table-2", "sheets", 458), .init("Slides", "presentation", "slides", 314),
        .init("Board", "square-kanban", "lang.board", 240), .init("Browser", "globe", "browser", 331),
        .init("Contacts", "contact", "contacts", 320), .init("Today", "sun", "lang.today", 210),
        .init("Code Editor", "file-code", "code-editor", 309),
        .init("Terminal", "square-terminal", "terminal", 275), .init("Git", "git-branch", "git-client", 274),
        .init("PDF Viewer", "file-text", "pdf-viewer", 303), .init("Views", "layout-dashboard", "lang.views", 220),
    ]

    static func match(_ thing: LiveThing) -> DesktopApp? {
        all.first { thing.reference.hasPrefix("record:\($0.id):") } ??
            all.first { $0.name == thing.appName }
    }

    static func symbol(for thing: LiveThing) -> String {
        match(thing)?.symbol ?? (thing.reference.hasPrefix("view:") ? "layout-dashboard" : "file-text")
    }

    func primary(in chat: Chat) -> LiveThing {
        let reference = "record:\(id):\(OpenLink.primaryRecord)"
        return LiveThing(id: .init(reference), title: name, chat: chat, reference: reference, appName: name)
    }
}

extension Attachment {
    var desktopSymbol: String { Self.desktopSymbol(name: name, type: type) }

    static func desktopSymbol(name: String, type: String? = nil) -> String {
        let suffix = (name as NSString).pathExtension.lowercased()
        let kind = UTType(filenameExtension: suffix) ?? type.flatMap { UTType($0) }
        if suffix == "sheet" || kind?.conforms(to: .spreadsheet) == true { return "table-2" }
        if suffix == "slides" || kind?.conforms(to: .presentation) == true { return "presentation" }
        return "file-text"
    }
}

extension DesktopLayer {
    enum Artifact: Equatable {
        case live(LiveThing)
        case attachment(Attachment, Chat)
        case event(DesktopEntry)

        var title: String {
            switch self {
            case .live(let thing): thing.title
            case .attachment(let file, _): file.name
            case .event(let entry):
                if case .event(let event) = entry.item.content, entry.item.said.isEmpty {
                    event.automation.title
                } else { entry.item.said }
            }
        }

        var symbol: String {
            switch self {
            case .live(let thing): DesktopApp.symbol(for: thing)
            case .attachment(let file, _): file.desktopSymbol
            case .event: "calendar"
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
        return newest?.1 ?? model.openLiveTabs.last(where: { !$0.reference.hasSuffix(":" + OpenLink.primaryRecord) }).map(Artifact.live)
    }

    var liveViews: [LiveThing] {
        var seen = Set<String>()
        let shared = recent.flatMap { model.liveThings(in: $0) }
        return (model.openLiveTabs.reversed() + shared).filter { seen.insert($0.mountKey).inserted }
    }

    /// Only offer actions belonging to this exact share. Another document with
    /// the same name, or a later share in a different chat, is not a match.
    var artifactEntry: DesktopEntry? {
        let match: Item?
        switch page {
        case .detail(let thing):
            match = conversation.items.last { item in
                item.live.contains { $0.id == thing.id && $0.mountKey == thing.mountKey }
            }
        case .preview(let file, _, _):
            match = conversation.items.last { item in item.attachments.contains { $0.id == file.id } }
        default: return nil
        }
        return match.map { DesktopEntry(chat: chat, item: $0) }
    }

    var updates: [DesktopEntry] {
        var entries: [DesktopEntry] = []
        for chat in recent {
            for (offset, item) in model.conversation(chat).items.reversed().enumerated() {
                if !item.waits {
                    guard offset < 100 && item.at > (reviewedThrough ?? .distantPast) else { continue }
                    switch item.content {
                    case .report: break
                    case .message(let message) where message.author == .person: continue
                    default:
                        guard !item.offers.isEmpty || NoticePlan.notice(for: item, in: chat) != nil else { continue }
                    }
                }
                entries.append(DesktopEntry(chat: chat, item: item))
            }
        }
        return entries.sorted { $0.item.at > $1.item.at }
    }

    struct CatchUp: Identifiable {
        let line: SinceLeft.Line
        let detail: String
        var id: String { line.id }
    }

    /// The workspace may summarize work done while the Mac was closed. A line
    /// already represented by its original item should appear only once.
    func catchUp(beside updates: [DesktopEntry]) -> [CatchUp] {
        guard let since = model.sinceLeft else { return [] }
        var shown = Set(updates.filter { $0.chat == .main }.map(\.item.id))
        var seen = Set<String>()
        let reviewed = reviewedSummary?.left == since.left ? reviewedSummary?.ids ?? [] : []
        var rows: [CatchUp] = []
        func add(_ lines: [SinceLeft.Line], _ detail: String, waiting: Bool = false) {
            for line in lines where line.state != .takenBack && !line.words.isEmpty {
                guard seen.insert(line.id).inserted, waiting || !reviewed.contains(line.id) else { continue }
                if let id = line.item {
                    guard shown.insert(id).inserted else { continue }
                    if let item = notice(id, in: .main) {
                        if case .question = item.content, !item.waits { continue }
                        if item.message?.author == .person { continue }
                    }
                }
                rows.append(CatchUp(line: line, detail: detail))
            }
        }
        add(since.waiting, "Waiting for you", waiting: true)
        add(since.didAlone, "Completed by Tilo")
        add(since.cameIn, "While you were away")
        return rows
    }

    func finishReview(_ entries: [DesktopEntry]) {
        reviewedThrough = [reviewedThrough, quietArrival, entries.first?.item.at].compactMap { $0 }.max()
        if let since = model.sinceLeft {
            reviewedSummary = (since.left, Set((since.didAlone + since.cameIn).map(\.id)))
        }
        dismiss()
    }

    func askAbout(_ thing: LiveThing) {
        guard !busy, page == .detail(thing), model.person != nil else { return }
        guard OpenLink.accepts(reference: thing.reference) else {
            explanation = "This view can’t be linked to a question."
            return
        }
        go(.conversation(thing.chat))
        draft.liveTopic = model.withLiveTitle(thing)
    }

    func open(_ artifact: Artifact, remembering: Bool = true) {
        switch artifact {
        case .live(let thing): go(.detail(thing), remembering: remembering)
        case .event(let entry): go(.item(entry.item.id, entry.chat), remembering: remembering)
        case .attachment(let file, let chat): openFile(file, in: chat, remembering: remembering)
        }
    }

    func openFile(_ file: Attachment, in chat: Chat, remembering: Bool = true) {
        performAsync { [self] in
            let url = try await model.source.file(of: file.id)
            try Task.checkCancellation()
            guard url.isFileURL else { throw SourceProblem.refused("This file is unavailable.") }
            go(.preview(file, url, chat), remembering: remembering)
        }
    }

    func notice(_ id: Item.ID, in chat: Chat) -> Item? {
        model.conversation(chat).items.first { $0.id == id }
    }

    func respond(to item: Item, in chat: Chat, choice: Choice) {
        guard let current = notice(item.id, in: chat), current.content == item.content else { return }
        let id: Question.ID
        switch current.content {
        case .question(let question) where question.waits && question.choices.contains(choice):
            id = question.id
        case .event(let event) where event.answer == nil && event.settled == nil && event.choices.contains(choice):
            id = event.question
        default: return
        }
        performAsync { [self] in
            try await model.source.answer(id, with: choice.id)
            try Task.checkCancellation()
            go(.conversation(chat))
        }
    }

    func take(_ offer: Offer, for item: Item, in chat: Chat) {
        guard let current = notice(item.id, in: chat), current.content == item.content,
              current.offers.contains(offer) else { return }
        performAsync { [self] in
            try await model.source.take(offer.id, of: item.id, in: chat)
            try Task.checkCancellation()
            go(.conversation(chat))
        }
    }

    func remindLater(_ item: Item, in chat: Chat) {
        guard let snooze else { return }
        performAsync { [self] in
            let receipt = try await snooze(item, chat, 600)
            try Task.checkCancellation()
            go(.snoozed(receipt), remembering: false)
        }
    }

    func undoReminder(_ receipt: DesktopSnooze) {
        guard page == .snoozed(receipt), let cancelSnooze else { return }
        performAsync { [self] in
            try await cancelSnooze(receipt)
            try Task.checkCancellation()
            go(.item(receipt.item, receipt.chat), remembering: false)
        }
    }
}
#endif
