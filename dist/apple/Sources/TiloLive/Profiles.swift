import Foundation

public struct AssistantProfile: Sendable, Equatable, Identifiable, Decodable {
    public let id, name: String; public let isDefault: Bool; public let createdAtMs: Int64; public let workspaceCount: Int
    public init(id: String, name: String, isDefault: Bool, createdAtMs: Int64 = 0, workspaceCount: Int = 0) {
        self.id = id; self.name = name; self.isDefault = isDefault; self.createdAtMs = createdAtMs; self.workspaceCount = workspaceCount
    }
    private enum CodingKeys: String, CodingKey { case id, name, isDefault, createdAtMs, workspaceCount }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self); let id = try c.decode(String.self, forKey: .id)
        guard !id.isEmpty else { throw DecodingError.dataCorruptedError(forKey: .id, in: c, debugDescription: "Profile id must not be empty") }
        self.id = id; name = try c.value(.name, or: id); isDefault = try c.value(.isDefault, or: id == "default")
        createdAtMs = try c.value(.createdAtMs, or: 0); workspaceCount = try c.value(.workspaceCount, or: 0)
    }
}

public struct AssistantWorkspace: Sendable, Equatable, Identifiable, Decodable {
    public let id, name, profileId, profileName: String; public let isOwn, isCurrent: Bool
    public init(id: String, name: String, isOwn: Bool, isCurrent: Bool, profileId: String, profileName: String) {
        self.id = id; self.name = name; self.isOwn = isOwn; self.isCurrent = isCurrent; self.profileId = profileId; self.profileName = profileName
    }
    private enum CodingKeys: String, CodingKey { case id, name, isOwn, isCurrent, profileId, profileName }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self); let id = try c.decode(String.self, forKey: .id)
        guard !id.isEmpty else { throw DecodingError.dataCorruptedError(forKey: .id, in: c, debugDescription: "Workspace id must not be empty") }
        self.id = id; name = try c.value(.name, or: id); isOwn = try c.value(.isOwn, or: false); isCurrent = try c.value(.isCurrent, or: false)
        profileId = try c.value(.profileId, or: "default"); profileName = try c.value(.profileName, or: "Default")
    }
}

public struct AssistantProfilesState: Sendable, Equatable, Decodable {
    public let currentWorkspace: String; public let activeProfile: AssistantProfile; public let profiles: [AssistantProfile]; public let workspaces: [AssistantWorkspace]
    public init(currentWorkspace: String, activeProfile: AssistantProfile, profiles: [AssistantProfile], workspaces: [AssistantWorkspace]) {
        self.currentWorkspace = currentWorkspace; self.activeProfile = activeProfile; self.profiles = profiles; self.workspaces = workspaces
    }
    private enum CodingKeys: String, CodingKey { case currentWorkspace, activeProfile, profiles, workspaces }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        currentWorkspace = try c.decode(String.self, forKey: .currentWorkspace); activeProfile = try c.decode(AssistantProfile.self, forKey: .activeProfile)
        profiles = try c.value(.profiles, or: []); workspaces = try c.value(.workspaces, or: [])
    }
}

extension TiloEngine {
    private func askProfiles(_ action: String, _ args: [String: JSON] = [:]) async throws -> AssistantProfilesState { try await ask(.assistant, action, of: "assistant.profiles", args, as: AssistantProfilesState.self) }
    public func assistantProfiles() async throws -> AssistantProfilesState { try await askProfiles("list") }
    @discardableResult public func switchAssistantWorkspace(_ workspaceID: String, keepProfile: Bool = true) async throws -> AssistantProfilesState {
        try await askProfiles("switch-workspace", ["workspace": .string(workspaceID), "keepProfile": .bool(keepProfile)])
    }
    @discardableResult public func createAssistantProfile(name: String, workspace: String? = nil) async throws -> AssistantProfilesState {
        var args: [String: JSON] = ["name": .string(name)]; if let workspace, !workspace.isEmpty { args["workspace"] = .string(workspace) }; return try await askProfiles("create", args)
    }
    @discardableResult public func assignAssistantProfile(_ profileID: String, to workspace: String? = nil) async throws -> AssistantProfilesState {
        var args: [String: JSON] = ["profile": .string(profileID)]; if let workspace, !workspace.isEmpty { args["workspace"] = .string(workspace) }; return try await askProfiles("assign", args)
    }
    @discardableResult public func deleteAssistantProfile(_ profileID: String) async throws -> AssistantProfilesState { try await askProfiles("delete", ["profile": .string(profileID)]) }
}
