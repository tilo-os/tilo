import AssistantCore
import Foundation
import TiloLive

/// The two actions must come from the same Assistant root. Never turn a failed thread
/// creation into a post to the main conversation, or create an agent in its place.
struct ThreadActions {
    let root: String
    let create: String
    let ask: String
    let mount: String?

    init?(_ actions: [JSON], mount: String? = nil) {
        let own = actions.filter { $0["resource_kind"]?.string == "tl.so.tilo.assistant.Assistant" }
        let roots = Dictionary(grouping: own) { $0["address"]?["resource"]?.string ?? "" }
        // Stable verb ids and source names are published by different versions of the catalogue.
        for (resource, rows) in roots where !resource.isEmpty {
            let keys = rows.compactMap { $0["address"]?["action"]?.string }
            guard let create = keys.first(where: { ["new_chat", "byxs7gw6"].contains($0) }),
                  let ask = keys.first(where: { ["ask_in_thread", "b7madbju"].contains($0) }) else { continue }
            self.root = resource
            self.create = create
            self.ask = ask
            self.mount = mount
            return
        }
        return nil
    }

    static func reference(_ value: JSON) -> JSON? {
        let ref = value["reference"] ?? value
        guard ref["kind"]?.string == "tl.so.tilo.chat.Thread",
              ref["app"]?.string == "so.tilo.chat", let id = ref["id"]?.string,
              !id.isEmpty, ref["label"]?.string != nil else { return nil }
        return ref
    }
}

extension TiloSource {
    public nonisolated func threads() -> AsyncStream<[AssistantThread]> { threadList.stream() }

    private static let unavailableThread = SourceProblem.refused("This workspace doesn’t offer separate chats yet. Your draft is still here.")

    /// Rebuild recents from the authorized direct conversation. A catalogue
    /// can also contain unrelated direct messages and public channel threads.
    /// Never enumerate those as the person's Assistant conversations.
    func readThreads() async {
        guard let direct = feeds[.main]?.conversation, person != nil else { return }
        let generation = sessionGen
        let prefix = "tl:so.tilo.chat:"
        guard let actions = try? await engine.actions(), generation == sessionGen,
              let root = actions.first(where: { action in
                  guard let resource = action["address"]?["resource"]?.string else { return false }
                  return action["resource_kind"]?.string == "tl.so.tilo.chat.Direct" &&
                      action["address"]?["action"]?.string == "read" &&
                      (resource == direct || resource == prefix + direct)
              })?["address"]?["resource"]?.string,
              let record = try? await engine.read(root), let rows = record["threads"]?.array else { return }
        let published = Set(actions.compactMap { action -> String? in
            guard action["resource_kind"]?.string == "tl.so.tilo.chat.Thread",
                  action["address"]?["action"]?.string == "read" else { return nil }
            return action["address"]?["resource"]?.string
        })
        var found: [AssistantThread] = []
        for row in rows {
            guard generation == sessionGen, !Task.isCancelled, direct == feeds[.main]?.conversation else { return }
            let ref: JSON
            if let value = ThreadActions.reference(row) { ref = value }
            else if let item = row["item"]?.string, item.hasPrefix(prefix), published.contains(item) {
                ref = ["app": "so.tilo.chat", "kind": "tl.so.tilo.chat.Thread",
                       "id": .string(String(item.dropFirst(prefix.count))), "label": ""]
            } else { continue }
            guard let id = ref["id"]?.string, !id.isEmpty, id != direct,
                  threadReferences[.init(id)] == nil else { continue }
            let details: JSON
            if let archived = row["archived"]?.bool, !archived { details = row }
            else if row["archived"]?.bool == true { continue }
            else if let value = try? await engine.read(prefix + id) { details = value }
            else { continue }
            guard generation == sessionGen, direct == feeds[.main]?.conversation,
                  details["archived"]?.bool == false else { continue }
            let name = LiveThing.sanitizedTitle(details["name"]?.string ?? ref["label"]?.string ?? "")
            let thread = AssistantThread(id: .init(id), title: name.isEmpty ? "Chat" : name)
            guard threadReferences[thread.id] == nil else { continue }
            threadReferences[thread.id] = ref
            feeds[.thread(thread.id), default: Feed()].conversation = id
            found.append(thread)
        }
        guard !found.isEmpty, sessionGen == generation else { return }
        threadList.change { $0.append(contentsOf: found) }
        await look()
    }

    private func threadActions() async throws -> ThreadActions {
        if let actions = ThreadActions(try await engine.actions()) { return actions }
        // The hidden page normally holds Chat. Ask the same device for Assistant's
        // published actions without taking over a live view the person is using.
        let mount = "assistant-threads"
        if !threadMount {
            try await engine.show(live: mount, .record(app: "so.tilo.assistant", record: OpenLink.primaryRecord), bringToFront: false)
            threadMount = true
        }
        guard let actions = ThreadActions(try await engine.actions(in: mount), mount: mount) else {
            throw Self.unavailableThread
        }
        return actions
    }

    public func newChat(title: String) async throws -> AssistantThread {
        await tried()
        guard let owner = person?.id else { throw SourceProblem.signedOut }
        let generation = sessionGen
        var created: AssistantThread?
        try await taken {
            let actions = try await self.threadActions()
            try Task.checkCancellation()
            guard self.sessionGen == generation, self.person?.id == owner else { throw SourceProblem.signedOut }
            let answer = try await self.engine.invoke(actions.create, on: actions.root, ["title": .string(title)], in: actions.mount)
            guard self.sessionGen == generation, self.person?.id == owner else { throw SourceProblem.signedOut }
            guard let value = answer["output"]?["value"], let ref = ThreadActions.reference(value),
                  let id = ref["id"]?.string, id != self.feeds[.main]?.conversation else { throw Self.unavailableThread }
            let label = LiveThing.sanitizedTitle(ref["label"]?.string ?? "")
            let thread = AssistantThread(id: .init(id), title: label.isEmpty ? title : label)
            self.threadReferences[thread.id] = ref
            self.feeds[.thread(thread.id), default: Feed()].conversation = id
            self.threadList.change {
                $0.removeAll { $0.id == thread.id }
                $0.append(thread)
            }
            created = thread
        }
        guard let created else { throw Self.unavailableThread }
        return created
    }

    func sendToThread(_ draft: Draft, id: AssistantThread.ID) async throws {
        guard let ref = threadReferences[id], feeds[.thread(id)]?.conversation == id.value else {
            throw Self.unavailableThread
        }
        let generation = sessionGen
        try await taken {
            let actions = try await self.threadActions()
            try Task.checkCancellation()
            guard self.sessionGen == generation else { throw SourceProblem.signedOut }
            if draft.files.isEmpty && draft.answers == nil {
                try await self.engine.invoke(actions.ask, on: actions.root,
                                             ["thread": ref, "body": .string(draft.text)], in: actions.mount)
            } else {
                // Use Chat's existing attachment and quote transport, always addressed
                // to the server-issued conversation, including on retry.
                let files = try await TiloFiles.carried(draft.files, through: self.engine)
                try Task.checkCancellation()
                guard self.sessionGen == generation else { throw SourceProblem.signedOut }
                if let quote = draft.answers {
                    try await self.engine.chatPost(draft.textForSending, in: id.value, answering: Self.name(of: quote.piece),
                                                   quoted: Self.quote(of: quote), carrying: files)
                } else {
                    try await self.engine.chatSend(draft.textForSending, to: ChatRecipient(.conversation, id: id.value,
                        name: ref["label"]?.string ?? ""), carrying: files)
                }
            }
        }
        engine.expectChanges(for: .seconds(30))
        await look()
    }
}
