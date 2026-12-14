import AssistantCore
import Foundation
import ShellCore

extension ShellCore.ClosedBuild {
    public static func current(info: [String: Any]? = Bundle.main.infoDictionary) -> ClosedBuild? {
        ClosedBuild(info: info)
    }

    public func activityTopic(bundleID: String = "") -> String {
        let b = bundleID.isEmpty ? app : bundleID
        return b.isEmpty ? "" : "\(b).push-type.liveactivity"
    }

    public func address(for use: AssistantCore.PushAddress.Use, token: Data, bundleID: String = "") -> AssistantCore.PushAddress {
        let b = bundleID.isEmpty ? app : bundleID
        let pushService: AssistantCore.PushAddress.Service = service == .development ? .development : .production
        return AssistantCore.PushAddress(use: use, token: token, service: pushService, app: use == .notices ? b : activityTopic(bundleID: b))
    }
}

public struct ClosedRoute: Equatable, Sendable {
    public enum Target: Equatable, Sendable { case item(Item.ID, chat: Chat), decision(Question.ID, chat: Chat), task(AssistantTask.ID), told(String, kind: String) }
    public enum Resolved: Equatable, Sendable { case item(Item.ID, chat: Chat), task(AssistantTask.ID, item: Item.ID?, state: AssistantTask.State?) }

    public let target: Target; public let told, kind: String?; public let question: Question.ID?; public let choice: Choice.ID?
    public var isPrivacyFiltered: Bool { if case .told = target { true } else { false } }
    private static let privateKeys: Set<String> = ["aps", "enc", "secret", "password", "token", "auth", "p256dh", "key", "body", "words", "text"]
    private static let routeContainers = ["tilo", "route", "target", "data"], maxIdentifierBytes = 256

    public init?(userInfo: [AnyHashable: Any], requestIdentifier: String? = nil) {
        if Self.flag("gone", in: userInfo) { return nil }
        let kind = Self.identifier(["kind", "notice_kind", "noticeKind"], in: userInfo)
        let told = Self.identifier(["told", "told_as", "toldAs"], in: userInfo) ?? ((kind != nil ? Self.cleanIdentifier(requestIdentifier) : nil).flatMap { $0.hasPrefix("assistant-") ? nil : $0 })
        let chat = Self.chat(in: userInfo), qID = Self.identifier(["question", "question_id", "questionId"], in: userInfo), cID = Self.identifier(["choice", "choice_id", "choiceId"], in: userInfo)
        let itemID = Self.identifier(["item", "item_id", "itemId", "message", "message_id", "messageId"], in: userInfo)
        let decisionID = Self.identifier(["decision", "decision_id", "decisionId"], in: userInfo) ?? qID, taskID = Self.identifier(["task", "task_id", "taskId"], in: userInfo)
        self.told = told; self.kind = kind; self.question = qID.map { Question.ID($0) }; self.choice = cID.map { Choice.ID($0) }
        if let itemID { target = .item(Item.ID(itemID), chat: chat ?? .main) }
        else if let decisionID { target = .decision(Question.ID(decisionID), chat: chat ?? .main) }
        else if let taskID { target = .task(AssistantTask.ID(taskID)) }
        else if let told { target = .told(told, kind: kind ?? "") } else { return nil }
    }

    public func resolve(conversations: [Chat: [Item]], tasks: [AssistantTask]) -> Resolved? {
        switch target {
        case .item(let id, let pref): return Self.findItem(id.value, in: conversations, preferring: pref, ids: { [$0.id.value] }) ?? told.flatMap { t in Self.findFirst(in: conversations, preferring: .main) { $0.toldAs == t } }
        case .decision(let id, let pref): return Self.findItem(id.value, in: conversations, preferring: pref, ids: Self.decisionIDs) ?? told.flatMap { t in Self.findFirst(in: conversations, preferring: .main) { $0.toldAs == t } }
        case .task(let id): if let t = tasks.first(where: { $0.id == id }) { return .task(t.id, item: t.item, state: t.state) }; return Self.findFirst(in: conversations, preferring: .main) { $0.task?.task == id }
        case .told(let name, _): return Self.findFirst(in: conversations, preferring: .main) { $0.toldAs == name }
        }
    }

    public static func parseChat(_ name: String?) -> Chat? {
        guard let name = cleanIdentifier(name) else { return nil }
        if name == "main" { return .main }
        if name.hasPrefix("thread:") {
            let id = String(name.dropFirst("thread:".count))
            return id.isEmpty ? nil : .thread(.init(id))
        }
        guard name.hasPrefix("sub-agent:") else { return nil }
        let agent = String(name.dropFirst("sub-agent:".count)); return agent.isEmpty ? nil : .subAgent(SubAgent.ID(agent))
    }

    private static func orderedChats(of convs: [Chat: [Item]], preferring pref: Chat) -> [Chat] {
        var chats: [Chat] = []; if convs[pref] != nil { chats.append(pref) }; if pref != .main, convs[.main] != nil { chats.append(.main) }
        let key: (Chat) -> String = { $0.routeName }
        return chats + convs.keys.filter { $0 != pref && $0 != .main }.sorted { key($0) < key($1) }
    }
    private static func shortName(of id: String) -> String { id.split(separator: "/").last.map(String.init) ?? id }
    private static func decisionIDs(_ item: Item) -> [String] {
        switch item.content {
        case .question(let a): [item.id.value, a.id.value]; case .secret(let a): [item.id.value, a.id.value]
        case .connection(let o): [item.id.value, o.id.value]; default: [item.id.value]
        }
    }
    private static func findFirst(in convs: [Chat: [Item]], preferring pref: Chat, where pred: (Item) -> Bool) -> Resolved? {
        for chat in orderedChats(of: convs, preferring: pref) { if let m = convs[chat]?.first(where: pred) { return .item(m.id, chat: chat) } }; return nil
    }
    private static func findItem(_ id: String, in convs: [Chat: [Item]], preferring pref: Chat, ids: (Item) -> [String]) -> Resolved? {
        let wanted = shortName(of: id)
        return findFirst(in: convs, preferring: pref) { ids($0).contains(id) } ?? findFirst(in: convs, preferring: pref) { ids($0).contains { shortName(of: $0) == wanted } }
    }
    private static func chat(in userInfo: [AnyHashable: Any]) -> Chat? {
        if let raw = identifier(["chat"], in: userInfo), let parsed = parseChat(raw) { return parsed }
        return identifier(["sub_agent", "subAgent", "sub_agent_id", "subAgentId"], in: userInfo).map { .subAgent(SubAgent.ID($0)) }
    }
    private static func flag(_ key: String, in userInfo: [AnyHashable: Any]) -> Bool {
        candidateMaps(in: userInfo).contains { ($0[key] as? Bool) ?? ($0[key] as? NSNumber)?.boolValue ?? false }
    }
    private static func identifier(_ keys: [String], in userInfo: [AnyHashable: Any]) -> String? {
        for map in candidateMaps(in: userInfo) { for k in keys where !privateKeys.contains(k.lowercased()) { if let v = cleanIdentifier(map[k]) { return v } } }; return nil
    }
    private static func candidateMaps(in userInfo: [AnyHashable: Any]) -> [[AnyHashable: Any]] { [userInfo] + routeContainers.compactMap { userInfo[$0] as? [AnyHashable: Any] } }
    private static func cleanIdentifier(_ raw: Any?) -> String? {
        guard let t = (raw as? String)?.trimmingCharacters(in: .whitespacesAndNewlines), !t.isEmpty, t.utf8.count <= maxIdentifierBytes, !t.unicodeScalars.contains(where: { $0.value < 0x20 || $0.value == 0x7F }) else { return nil }; return t
    }
}
