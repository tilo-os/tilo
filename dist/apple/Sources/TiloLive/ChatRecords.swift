import Foundation

/// Who wrote a message, or whom a conversation is with: a person by their identity, an agent or
/// an automation by its id.
public struct ChatMember: Sendable, Equatable, Hashable, Codable {
    public enum Kind: String, Sendable, CaseIterable, Codable {
        case person, agent, automation = "bot"
    }

    /// Nil where the page says only an id: a page from before Chat named a member by its kind.
    public let kind: Kind?
    public let id: String

    public init(_ kind: Kind?, id: String) {
        self.kind = kind
        self.id = id
    }

    private enum CodingKeys: String, CodingKey { case person, agent, bot }

    public init(from decoder: Decoder) throws {
        if let single = try? decoder.singleValueContainer(), let id = try? single.decode(String.self) { self.init(nil, id: id); return }
        let c = try decoder.container(keyedBy: CodingKeys.self)
        for (kind, key) in [(Kind.person, CodingKeys.person), (.agent, .agent), (.automation, .bot)] {
            if let id = try c.decodeIfPresent(String.self, forKey: key) { self.init(kind, id: id); return }
        }
        throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Unrecognized ChatMember shape"))
    }

    public func encode(to encoder: Encoder) throws {
        guard let kind else { var single = encoder.singleValueContainer(); try single.encode(id); return }
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(id, forKey: kind == .person ? .person : kind == .agent ? .agent : .bot)
    }

    /// As Chat reads one: `{"person": "<identity>"}`, `{"agent": "<id>"}`, or the bare id.
    public init?(_ value: JSON?) {
        guard let value, let decoded = try? value.decode(Self.self) else { return nil }
        self = decoded
    }

    /// As Chat writes one into the id of a conversation between members.
    fileprivate var spelled: String {
        let id = JSON.string(self.id).text
        return kind.map { "{\"\($0.rawValue)\":\(id)}" } ?? id
    }
}

public enum ChatConversation {
    /// The id Chat keeps the one conversation of exactly `members` under: `direct:` and the
    /// members, sorted, as JSON. It is derived from who is in it, so two devices that open it
    /// at once make one, and it is known before it holds a message.
    public static func direct(_ members: [ChatMember]) -> String {
        let order = ChatMember.Kind.allCases
        let place = { (member: ChatMember) in member.kind.flatMap(order.firstIndex(of:)) ?? -1 }
        let sorted = members.sorted { place($0) == place($1) ? $0.id < $1.id : place($0) < place($1) }
        return "direct:[" + sorted.map(\.spelled).joined(separator: ",") + "]"
    }
}

/// One message as Chat keeps it (`chat.messages`, an item of its `messages`).
public struct ChatMessage: Sendable, Equatable, Identifiable {
    /// The item's resource, which its own actions are invoked on: `chat.messages/messages/<id>`.
    public let id: String
    /// The conversation it is in, by its id: one that Chat lists by name, or one between members.
    public let conversation: String
    public let author: ChatMember
    public let at: Date
    public let text: String
    /// Every field as Chat reads it: attachments, a shared window, an agent's work, a question,
    /// the view it carries.
    public let fields: JSON

    /// What a read of a conversation asks of each message: all that a client draws.
    static let drawn = ["channel", "author", "ts", "text", "question", "share", "attachments", "work", "parent", "stopped", "cause", "view", "quoted"]
    /// What a read of a conversation names: `drawn`, whom a message's author acted for, and the
    /// message it answers.
    static let wanted = drawn + ["acting", "answers"]
    /// The fields of `wanted` that a page's Chat may keep on no message yet.
    static let newer = ["acting", "view", "answers"]
    /// Chat's own name for the field that says which conversation a message is in.
    static let place = drawn[0]
    /// Where Chat keeps its messages: what a message's item is named under.
    static let collection = "chat.messages/messages"

    private struct HeaderDTO: Decodable {
        let channel, text: String
        let author: ChatMember
        let ts: Double
    }

    public init?(id: String, fields: JSON) {
        guard let header = try? fields.decode(HeaderDTO.self) else { return nil }
        self.id = id
        conversation = header.channel
        author = header.author
        at = Date(timeIntervalSince1970: header.ts)
        text = header.text
        self.fields = fields
    }

    /// The name Chat's own actions take for it: the last part of its item.
    public var name: String { id.split(separator: "/").last.map(String.init) ?? id }

    /// The one person the software that wrote it acted for, as Chat keeps who wrote a message
    /// for whom (`acting`: who acted, and under `for` whom they acted for, as a tree). Nil for a
    /// person's own message, for software that acted for nobody, and for what acted for several
    /// people at once. Chat's own check of who ends a share reads the same.
    public var actedFor: String? {
        guard var node = fields["acting"], !node.isNull else { return nil }
        if ChatMember(node["by"]?["member"])?.kind == .person { return nil }
        while true {
            if let member = ChatMember(node["by"]?["member"]), member.kind == .person {
                return member.id.isEmpty ? nil : member.id
            }
            guard let acted = node["for"]?.array, acted.count == 1 else { return nil }
            node = acted[0]
        }
    }

    /// Whether an agent is still at work on it: its work has not ended, and nobody stopped it.
    public var isWorkedOn: Bool {
        guard let work = fields["work"], !work.isNull, fields["stopped"]?.isNull ?? true else { return false }
        let holder = work["state"]
        let inner = holder?["state"]
        let state = (inner != nil && !(inner?.isNull ?? true)) ? inner : holder
        guard let step = state?.string ?? state?["$variant"]?.string ?? state?["state"]?.string else { return false }
        return !["done", "refused", "provider_finished"].contains(step)
    }
}

/// Whom Chat's own send goes to.
public struct ChatRecipient: Sendable, Equatable, Encodable {
    public enum Kind: String, Sendable, Encodable {
        /// A conversation, by its id.
        case conversation
        /// An agent the workspace keeps, by its id.
        case agent
        /// A person the workspace knows, by their identity.
        case person
    }

    public var kind: Kind
    public var id: String
    public var name: String

    public init(_ kind: Kind, id: String, name: String) {
        self.kind = kind
        self.id = id
        self.name = name
    }

    var json: JSON {
        (try? JSON.encode(self)) ?? ["kind": .string(kind.rawValue), "id": .string(id), "name": .string(name)]
    }
}

private struct ActionDescriptor: Sendable, Decodable {
    struct Address: Sendable, Decodable { let resource, action: String }
    struct Param: Sendable, Decodable { let name: String }
    let resourceKind: String?; let address: Address; let params: [Param]?
    private enum CodingKeys: String, CodingKey { case resourceKind = "resource_kind", address, params }
    var paramNames: Set<String> { Set((params ?? []).map(\.name)) }
}
private struct SendOutcome: Sendable, Decodable {
    struct Value: Sendable, Decodable { let accepted: Bool?; let message: String? }
    struct Output: Sendable, Decodable { let value: Value? }
    let output: Output?
}
private struct MessagesPageDTO: Sendable, Decodable { let messages: [JSON]? }

extension TiloEngine {
    /// The resource that holds Chat's messages, under the address the page publishes it at now.
    /// Nil while the page has not published it: a device that just got in holds nothing yet.
    public func chatMessagesResource() async throws -> String? {
        if let known = found["chat.messages"] { return known }
        let listed = try await actions().compactMap { try? $0.decode(ActionDescriptor.self) }
        guard let read = listed.first(where: { $0.resourceKind == "chat.messages" && $0.address.action == "read" }) else {
            return nil
        }
        let resource = read.address.resource
        found["chat.messages"] = resource
        // A page whose read takes `where` and `fields` reads one conversation whole in one ask.
        found["chat.messages.narrows"] = read.paramNames.isSuperset(of: ["where", "fields"]) ? "yes" : "no"
        // A Chat that keeps which message a message answers says so in what its post takes.
        // Do not cache "no" when `post` is absent (for example while the workspace role is still
        // resolving under the startup Viewer assumption): re-check once `post` is offered.
        if let post = listed.first(where: { $0.resourceKind == "chat.messages" && $0.address.action == "post" }) {
            found["chat.post.answers"] = post.paramNames.contains("answers") ? "yes" : "no"
        }
        return resource
    }

    /// Whether the page's Chat keeps which message a message answers: its post takes `answers`.
    /// False while the page has not published Chat's messages or post action yet.
    public func chatKeepsAnswers() async throws -> Bool {
        guard let resource = try await chatMessagesResource() else { return false }
        if let known = found["chat.post.answers"] { return known == "yes" }
        let listed = try await actions(under: resource).compactMap { try? $0.decode(ActionDescriptor.self) }
        guard let post = listed.first(where: { $0.resourceKind == "chat.messages" && $0.address.action == "post" }) else {
            return false
        }
        let answers = post.paramNames.contains("answers")
        found["chat.post.answers"] = answers ? "yes" : "no"
        return answers
    }

    /// Chat's own post, as the person, into a conversation that is there: the words answer the
    /// message `answered` of that conversation, named as Chat's actions name a message, whole or
    /// the part of its words that `quoted` says (`text`, and where it stands as `start` and
    /// `end`). `attached` is what the message carries, as `chatSend` takes it. Only a Chat that
    /// keeps which message a message answers takes this (`chatKeepsAnswers`).
    public func chatPost(_ text: String, in conversation: String, answering answered: String, quoted: JSON? = nil,
                         carrying attached: [JSON] = []) async throws {
        guard let resource = try await chatMessagesResource() else { throw Problem.notOpen }
        var message: [String: JSON] = [ChatMessage.place: .string(conversation), "text": .string(text), "answers": .string(answered)]
        if let quoted { message["quoted"] = quoted }
        if !attached.isEmpty { message["attachments"] = .array(attached) }
        _ = try await whenPublished {
            try await self.invoke("post", on: resource, message)
        }
    }

    /// The newest messages' items, oldest first, at most `count` (Chat answers 200 at most).
    /// Empty while Chat's messages have not reached this device.
    public func chatLatest(_ count: Int = 50) async throws -> [String] {
        guard let resource = try await chatMessagesResource() else { return [] }
        let page = try await read(resource, ["pageSize": .number(Double(min(max(count, 1), 200)))])
        let rows = (try? page.decode(MessagesPageDTO.self))?.messages ?? []
        let items = rows.compactMap { $0.row(of: ChatMessage.collection)["item"]?.string }
        return items.reversed()
    }

    /// One message whole. Nil when Chat no longer has it.
    public func chatMessage(_ item: String) async throws -> ChatMessage? {
        ChatMessage(id: item, fields: try await read(item))
    }

    /// The newest messages of one conversation, oldest first, at most `count`, in one read of
    /// the page. Nil where the page's read cannot name a conversation: then `chatLatest` and
    /// `chatMessage` read what there is, message by message.
    public func chatConversation(_ id: String, newest count: Int = 60) async throws -> [ChatMessage]? {
        guard let resource = try await chatMessagesResource() else { return [] }
        guard found["chat.messages.narrows"] == "yes" else { return nil }
        // A read refuses a field its items do not have. A page whose Chat keeps a newer field on
        // no message yet (the view a message carries, whom its author acted for) is asked once
        // with it and from then on without: first without each alone, then without all of them.
        func asked(_ fields: [String]) async throws -> JSON {
            try await self.read(resource, ["where": ["channel": .string(id)], "fields": .array(fields.map(JSON.string)),
                                      "pageSize": .number(Double(min(max(count, 1), 200)))])
        }
        let kept = ChatMessage.wanted.filter { found["chat.messages.\($0)"] != "no" }
        let doubted = ChatMessage.newer.filter(kept.contains)
        var without: [[String]] = [[]] + doubted.map { [$0] }
        if doubted.count > 1 { without.append(doubted) }
        var page: JSON = .null
        for (index, left) in without.enumerated() {
            do {
                page = try await asked(kept.filter { !left.contains($0) })
                for field in left { found["chat.messages.\(field)"] = "no" }
                break
            } catch TiloEngine.Problem.refused where index + 1 < without.count {
                continue
            }
        }
        let rows = (try? page.decode(MessagesPageDTO.self))?.messages ?? []
        let read = rows.compactMap { listed -> ChatMessage? in
            let row = listed.row(of: ChatMessage.collection)
            return row["item"]?.string.flatMap { ChatMessage(id: $0, fields: row) }
        }
        return read.reversed()
    }

    /// Chat's own send, as the person: the words go to the recipient's conversation, which is
    /// made when it is the first to them. Returns the new message's id. On a device that just
    /// got in it waits, for a few seconds at most, until Chat offers its send. `attached` is
    /// what the message carries beside its words, each as Chat names it: a file by its name,
    /// by what the workspace keeps its content under and by its size.
    @discardableResult
    public func chatSend(_ text: String, to recipient: ChatRecipient, carrying attached: [JSON] = []) async throws -> String {
        let answer = try await whenPublished {
            try await self.invoke("send", on: "chat.workspace",
                                  ["to": [recipient.json], "attached": .array(attached), "text": .string(text)])
        }
        let outcome = try? answer.decode(SendOutcome.self)
        guard outcome?.output?.value?.accepted == true, let message = outcome?.output?.value?.message else {
            throw Problem.refused(code: "not-sent", reason: "Chat did not take the message")
        }
        return message
    }

    /// Stop the agent that is at work on a message, as the person: Chat's own `stop-agent`.
    public func chatStop(_ message: ChatMessage) async throws {
        guard let resource = try await chatMessagesResource() else { throw Problem.notOpen }
        _ = try await whenPublished {
            try await self.invoke("stop-agent", on: resource, ["message": .string(message.name)])
        }
    }

    /// End the share the message `item` carries, as the person: Chat's own `stop-sharing`. Chat
    /// decides whose it is to end: its sharer's, or the person their agent shared it for.
    public func chatStopSharing(_ item: String) async throws {
        guard let resource = try await chatMessagesResource() else { throw Problem.notOpen }
        let name = item.split(separator: "/").last.map(String.init) ?? item
        _ = try await whenPublished {
            try await self.invoke("stop-sharing", on: resource, ["message": .string(name)])
        }
    }

    /// Answer a question on a Chat message, as the person: Chat's own `answer-question`.
    /// Waits briefly via `whenPublished` when the page has just connected and its workspace role
    /// or action surface is still arriving (`not_ready` / `unknown_action`), while surfacing
    /// confirmed permission denials immediately.
    public func chatAnswer(_ item: String, with answer: String, detail: JSON? = nil) async throws {
        guard let resource = try await chatMessagesResource() else { throw Problem.notOpen }
        let name = item.split(separator: "/").last.map(String.init) ?? item
        var arguments: [String: JSON] = ["message": .string(name), "answer": .string(answer)]
        if let detail { arguments["detail"] = detail }
        _ = try await whenPublished {
            try await self.invoke("answer-question", on: resource, arguments)
        }
    }
}

extension TiloEngine {
    /// Ask the workspace's server about the agents the workspace keeps (Chat's `chat.agent`), as
    /// the person on this device: `read` or `create-agent`, and with
    /// `agent` the read of that one agent. The server knows what the workspace keeps also where
    /// this page does not hold it yet, so its answer is what says that a person keeps no
    /// assistant. Nothing else of Chat's document is asked this way: the page's own mount
    /// publishes the rest.
    ///
    /// - Throws: `Problem.refused` with the server's own code and sentence; `unavailable` for a
    ///   page that hands a native app no way to its workspace's server, `unknown_action` for a
    ///   server that offers no such thing.
    @discardableResult
    public func askAgents(_ action: String, _ arguments: [String: JSON] = [:], agent: String? = nil) async throws -> JSON {
        try await askAgents(action, arguments, agent: agent, owner: nil)
    }

    /// Keep a signed roster read or creation bound to the workspace that requested it.
    package func askAgents(_ action: String, _ arguments: [String: JSON] = [:], agent: String? = nil,
                           owner: (person: String, workspace: String)?) async throws -> JSON {
        let scope: Any = owner.map { ["person": $0.person, "workspace": $0.workspace] as Any } ?? NSNull()
        let answer = try await ask("return globalThis.__tiloLive.agents(given, action, argument, item, owner)",
                                   ["given": pass, "action": action, "argument": JSON.object(arguments).any,
                                    "item": agent.map { $0 as Any } ?? NSNull(), "owner": scope])
        return try unwrapEnvelope(answer, as: JSON.self)
    }
}
