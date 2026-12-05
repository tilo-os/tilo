import AssistantCore
import Foundation
import ShellCore

@MainActor
public final class SnapshotCache {
    public struct Snapshot: Codable, Equatable, Sendable {
        public static let shape = 2
        var shape = Snapshot.shape, person: Person.ID?, wrote: Date
        fileprivate var main: [PieceDTO]; fileprivate var subAgents: [SubAgentDTO]; fileprivate var keptTasks: [TaskDTO]
        fileprivate var automations: [AutomationDTO]; fileprivate var look: String?; fileprivate var models: [ChoiceDTO]
        public init(pieces: [Item], subAgents: [SubAgent], works: [AssistantTask], automations: [Automation], look: Look?, models: [ModelChoice], person: Person.ID?, wrote: Date = Date()) {
            self.person = person; self.main = pieces.map(PieceDTO.init); self.subAgents = subAgents.map(SubAgentDTO.init); self.keptTasks = works.map(TaskDTO.init)
            self.automations = automations.map(AutomationDTO.init); self.look = look == .dark ? "dark" : look == .light ? "light" : nil; self.models = models.map(ChoiceDTO.init); self.wrote = wrote
        }
        public var keptLook: Look? { look == "dark" ? .dark : look == "light" ? .light : nil }
        public var pieces: [Item] { main.map(\.value) }
        public var keptSubAgents: [SubAgent] { subAgents.map(\.value) }
        public var tasks: [AssistantTask] { keptTasks.map(\.value) }
        public var keptAutomations: [Automation] { automations.map(\.value) }
        public var keptModels: [ModelChoice] { models.map(\.model) }
    }

    public let file: URL; public let thumbnailStore: ThumbnailStore; public var settle: Duration = .milliseconds(300)
    private var waiting: Swift.Task<Void, Never>?

    public init() {
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first ?? URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory)
        file = caches.appending(path: "so.tilo.assistant", directoryHint: .isDirectory).appending(path: "snapshot.json"); thumbnailStore = .shared
    }
    public init(file: URL, thumbnails: URL? = nil) {
        self.file = file
        self.thumbnailStore = ThumbnailStore(directory: thumbnails ?? file.deletingLastPathComponent().appending(path: file.lastPathComponent == "snapshot.json" ? "thumbnails" : "thumbnails-\(file.deletingPathExtension().lastPathComponent)", directoryHint: .isDirectory))
    }

    public func read() -> Snapshot? { guard let d = try? Data(contentsOf: file), let k = try? JSONDecoder().decode(Snapshot.self, from: d), k.shape == Snapshot.shape else { return nil }; return k }
    public func keep(_ snapshot: @escaping @MainActor @Sendable () -> Snapshot) {
        waiting?.cancel(); let settle = settle, file = file
        waiting = Task { [weak self] in try? await Task.sleep(for: settle); guard !Task.isCancelled else { return }; self?.write(snapshot(), to: file); self?.waiting = nil }
    }
    public func write(_ snapshot: Snapshot) { waiting?.cancel(); waiting = nil; write(snapshot, to: file) }
    public func forget() {
        waiting?.cancel(); waiting = nil; let file = file
        Swift.Task.detached(priority: .utility) { try? FileManager.default.removeItem(at: file) }; thumbnailStore.removeAll()
    }
    private func write(_ snapshot: Snapshot, to file: URL) {
        guard let data = try? JSONEncoder().encode(snapshot) else { return }
        Swift.Task.detached(priority: .utility) { try? FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true); try? data.write(to: file, options: .atomic) }
    }
}

private struct LiveDTO: Codable, Equatable, Sendable {
    var id, title, reference: String, subAgent: String?, appName: String?, sizesItself = false, theirsToEnd = false
    init(_ t: LiveThing) { id = t.id.value; title = t.title; reference = t.reference; if case .subAgent(let s) = t.chat { subAgent = s.value }; sizesItself = t.sizesItself; theirsToEnd = t.theirsToEnd; appName = t.appName }
    var value: LiveThing { .init(id: .init(id), title: title, chat: subAgent.map { .subAgent(.init($0)) } ?? .main, reference: reference, sizesItself: sizesItself, theirsToEnd: theirsToEnd, appName: appName) }
}

private struct TaskLineDTO: Codable, Equatable, Sendable {
    enum State: Codable, Equatable, Sendable { case none, scheduled(String), actedAlone, replies(Int) }
    var id, title: String, state: State
    init(_ l: TaskLine) { id = l.task.value; title = l.title; state = switch l.state { case .none: .none; case .scheduled(let w): .scheduled(w); case .actedAlone: .actedAlone; case .replies(let n): .replies(n) } }
    var value: TaskLine { .init(task: .init(id), title: title, state: { switch state { case .none: .none; case .scheduled(let w): .scheduled(w); case .actedAlone: .actedAlone; case .replies(let n): .replies(n) } }()) }
}

private struct ChoiceDTO: Codable, Equatable, Sendable {
    var id, title: String, isMain = false, by: String? = nil, provider: String? = nil
    init(_ c: Choice) { id = c.id.value; title = c.title; isMain = c.isMain }
    init(_ o: Offer) { id = o.id.value; title = o.title; isMain = o.isMain; by = o.by }
    init(_ m: ModelChoice) { id = m.id.value; title = m.name; provider = m.provider }
    var choice: Choice { .init(id: .init(id), title: title, isMain: isMain) }
    var offer: Offer { .init(id: .init(id), title: title, isMain: isMain, by: by) }
    var model: ModelChoice { .init(id: .init(id), name: title, provider: provider ?? "") }
}

private struct PieceDTO: Codable, Equatable, Sendable {
    enum Author: String, Codable, Sendable { case person, assistant, job, instruction }
    enum Content: Codable, Equatable, Sendable { case message(Author, String, [LiveDTO], String?, String?), report(String), reminder(String), brief(String, Date?, String), question(String, String, [ChoiceDTO]) }
    var id: String, at: Date, content: Content, task: TaskLineDTO?, isImportant: Bool, keptQuiet, notice: String?, offers: [ChoiceDTO], raised: Int
    var activity: Item.Activity?
    init(_ item: Item) {
        activity = item.activity
        id = item.id.value; at = item.at; task = item.task.map(TaskLineDTO.init); isImportant = item.isImportant; keptQuiet = item.keptQuiet; notice = item.notice; offers = item.offers.map(ChoiceDTO.init); raised = item.raised
        content = switch item.content {
        case .message(let m): .message(m.author == .person ? .person : m.author == .assistant ? .assistant : m.author == .mainAgent(.job) ? .job : .instruction, m.text, m.live.map(LiveDTO.init), m.answers?.piece.value, m.answers?.words)
        case .report(let t): .report(t); case .reminder(let t): .reminder(t); case .brief(let b): .brief(b.title, b.begins, b.text); case .question(let q): .question(q.id.value, q.text, q.choices.map(ChoiceDTO.init))
        case .secret(let s): .message(.assistant, s.text, [], nil, nil); case .connection(let o): .message(.assistant, o.text, [], nil, nil); case .event(let c): .message(.assistant, c.text, [], nil, nil)
        }
    }
    var value: Item {
        let c: Item.Content = switch content {
        case let .message(w, text, live, piece, words): .message(Message(w == .person ? .person : w == .assistant ? .assistant : .mainAgent(w == .job ? .job : .instruction), text, live: live.map(\.value), answers: piece.map { Answered(.init($0), words: words ?? "") }))
        case .report(let t): .report(t); case .reminder(let t): .reminder(t); case let .brief(title, begins, text): .brief(Brief(title: title, begins: begins, text: text))
        case let .question(qid, text, choices): .question(Question(id: .init(qid), text: text, choices: choices.map(\.choice)))
        }
        var item = Item(id: .init(id), at: at, c, task: task?.value, isImportant: isImportant, keptQuiet: keptQuiet, notice: notice, offers: offers.map(\.offer), raised: raised)
        item.activity = activity
        return item
    }
}

private struct TaskDTO: Codable, Equatable, Sendable {
    enum State: String, Codable, Sendable { case readyForReview, needsInput, inProgress, upNext, resolved }
    var id, title: String, state: State, isImportant: Bool, note, item: String?
    var steps: [AssistantTask.Step]?
    init(_ t: AssistantTask) { steps = t.steps.isEmpty ? nil : t.steps; id = t.id.value; title = t.title; isImportant = t.isImportant; note = t.note; item = t.item?.value; state = switch t.state { case .readyForReview: .readyForReview; case .needsInput: .needsInput; case .inProgress: .inProgress; case .upNext: .upNext; case .resolved: .resolved } }
    var value: AssistantTask { .init(id: .init(id), title: title, state: { switch state { case .readyForReview: .readyForReview; case .needsInput: .needsInput; case .inProgress: .inProgress; case .upNext: .upNext; case .resolved: .resolved } }(), isImportant: isImportant, note: note, item: item.map { Item.ID($0) }, steps: steps ?? []) }
}

private struct AutomationDTO: Codable, Equatable, Sendable {
    var id, title, summary: String, isEvent: Bool, next: Date?, once: Bool, filter, note: String?, threshold: Int?, actsAlone, isOn: Bool
    init(_ a: Automation) { id = a.id.value; title = a.title; summary = a.summary; isEvent = a.sort == .event; next = a.next; once = a.once; filter = a.filter; note = a.note; threshold = a.threshold; actsAlone = a.actsAlone; isOn = a.isOn }
    var value: Automation { .init(id: .init(id), sort: isEvent ? .event : .scheduled, title: title, summary: summary, next: next, once: once, filter: filter, threshold: threshold, note: note, actsAlone: actsAlone, isOn: isOn) }
}

private struct SubAgentDTO: Codable, Equatable, Sendable {
    enum State: String, Codable, Sendable { case working, needsYou, done, failed, stopped }
    var id, title, role, runsOn: String, state: State, started: Date, finished: Date?, live: LiveDTO?
    var starter: SubAgent.Starter?
    init(_ a: SubAgent) { id = a.id.value; title = a.title; role = a.role; runsOn = a.runsOn; started = a.started; starter = a.startedBy; finished = a.finished; live = a.live.map(LiveDTO.init); state = switch a.state { case .working: .working; case .needsYou: .needsYou; case .done: .done; case .failed: .failed; case .stopped: .stopped } }
    var value: SubAgent { .init(id: .init(id), title: title, role: role, state: { switch state { case .working: .working; case .needsYou: .needsYou; case .done: .done; case .failed: .failed; case .stopped: .stopped } }(), runsOn: runsOn, started: started, startedBy: starter ?? .unspecified, finished: finished, live: live?.value) }
}
