import Foundation

public struct LastingPermission: Sendable, Equatable, Identifiable, Decodable {
    public enum Source: String, Sendable, Equatable, Decodable { case asking }
    public struct AgentName: Sendable, Equatable, Decodable { public let id, name: String; public init(id: String, name: String) { self.id = id; self.name = name } }
    public struct ActionName: Sendable, Equatable, Decodable {
        public let provider, kind, action: String
        public init(provider: String, kind: String, action: String) { self.provider = provider; self.kind = kind; self.action = action }
    }
    public struct Thing: Sendable, Equatable, Decodable { public let document, resource: String; public init(document: String, resource: String) { self.document = document; self.resource = resource } }
    public struct Words: Sendable, Equatable, Decodable {
        public let action, on, place: String
        public init(action: String, on: String = "", place: String) { self.action = action; self.on = on; self.place = place }
        private enum CodingKeys: String, CodingKey { case action, on, place }
        public init(from decoder: Decoder) throws { let c = try decoder.container(keyedBy: CodingKeys.self); action = try c.value(.action, or: ""); on = try c.value(.on, or: ""); place = try c.value(.place, or: "") }
    }
    public struct AskedBy: Sendable, Equatable, Decodable {
        public let workspace, conversation, message: String
        public init(workspace: String, conversation: String, message: String) { self.workspace = workspace; self.conversation = conversation; self.message = message }
    }
    public struct Call: Sendable, Equatable, Decodable {
        public let provider, resource, action: String; public let arguments: [String: JSON]
        public init(provider: String, resource: String, action: String, arguments: [String: JSON] = [:]) { self.provider = provider; self.resource = resource; self.action = action; self.arguments = arguments }
        private enum CodingKeys: String, CodingKey { case provider, resource, action, arguments }
        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            provider = try c.decode(String.self, forKey: .provider); resource = try c.decode(String.self, forKey: .resource); action = try c.decode(String.self, forKey: .action); arguments = try c.value(.arguments, or: [:])
        }
    }
    public let id, workspace: String; public let source: Source; public let agent: AgentName; public let action: ActionName
    public let on: Thing?; public let words: Words; public let sinceMs, usedTimes: UInt64; public let askedBy: AskedBy?; public let lastUsedMs: UInt64?; public let takeBack: Call
}

public struct WaitingQuestion: Sendable, Equatable, Decodable {
    public struct ActionTarget: Sendable, Equatable, Decodable {
        public let app, document, resource, action: String
        public init(app: String, document: String, resource: String, action: String) { self.app = app; self.document = document; self.resource = resource; self.action = action }
    }
    public struct Answer: Sendable, Equatable, Identifiable, Decodable {
        public let id, label: String; public let target: ActionTarget; public let arguments: [String: JSON]
        private enum CodingKeys: String, CodingKey { case id, label, target, arguments }
        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id); label = try c.value(.label, or: ""); target = try c.decode(ActionTarget.self, forKey: .target); arguments = try c.value(.arguments, or: [:])
        }
    }
    public let workspace, conversation, document, message, kind, words: String; public let by: LastingPermission.AgentName; public let askedAtMs: UInt64; public let answers: [Answer]
    private enum CodingKeys: String, CodingKey { case workspace, conversation, document, message, kind, words, by, askedAtMs, answers }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        workspace = try c.decode(String.self, forKey: .workspace); conversation = try c.decode(String.self, forKey: .conversation)
        document = try c.decode(String.self, forKey: .document); message = try c.decode(String.self, forKey: .message)
        kind = try c.value(.kind, or: ""); words = try c.value(.words, or: "")
        by = try c.decode(LastingPermission.AgentName.self, forKey: .by); askedAtMs = try c.value(.askedAtMs, or: 0); answers = try c.value(.answers, or: [])
    }
}

private struct LastingPermissionsDTO: Sendable, Decodable { let permissions: [LastingPermission] }

extension TiloEngine {
    public func lastingPermissions() async throws -> [LastingPermission] { try await ask(.assistant, "list", of: "assistant.asking", as: LastingPermissionsDTO.self).permissions }
    @discardableResult public func takeBackPermission(_ id: String) async throws -> [LastingPermission] {
        try await ask(.assistant, "take-back", of: "assistant.asking", ["permission": .string(id)], as: LastingPermissionsDTO.self).permissions
    }
}
