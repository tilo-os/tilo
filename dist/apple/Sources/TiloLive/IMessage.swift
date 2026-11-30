import Foundation

public struct IMessagePendingPairing: Sendable, Equatable, Decodable {
    public let code, smsUrl, messageBody: String; public let expiresAtMs: Int64
    private enum CodingKeys: String, CodingKey { case code, expiresAtMs, smsUrl, messageBody }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        code = try c.decode(String.self, forKey: .code); expiresAtMs = try c.value(.expiresAtMs, or: Int64(0))
        smsUrl = try c.value(.smsUrl, or: ""); messageBody = try c.value(.messageBody, or: "")
    }
}

public struct IMessageStatusDTO: Sendable, Equatable, Decodable {
    public let available, optedOut: Bool; public let assistantNumber, connectedPhone, workspace: String?; public let pending: IMessagePendingPairing?
    private enum CodingKeys: String, CodingKey { case available, assistantNumber, connectedPhone, workspace, optedOut, pending }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        available = try c.value(.available, or: false); assistantNumber = try c.decodeIfPresent(String.self, forKey: .assistantNumber)
        connectedPhone = try c.decodeIfPresent(String.self, forKey: .connectedPhone); workspace = try c.decodeIfPresent(String.self, forKey: .workspace)
        optedOut = try c.value(.optedOut, or: false); pending = try c.decodeIfPresent(IMessagePendingPairing.self, forKey: .pending)
    }
}

public struct IMessageClaimPreviewDTO: Sendable, Equatable, Decodable {
    public let token, phoneNumber: String; public let expiresAtMs: Int64
    private enum CodingKeys: String, CodingKey { case token, phoneNumber, expiresAtMs }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        token = try c.decode(String.self, forKey: .token); phoneNumber = try c.decode(String.self, forKey: .phoneNumber); expiresAtMs = try c.value(.expiresAtMs, or: Int64(0))
    }
}

extension TiloEngine {
    private func askIMessage(_ action: String, _ args: [String: JSON] = [:]) async throws -> IMessageStatusDTO { try await ask(.assistant, action, of: "assistant.imessage", args, as: IMessageStatusDTO.self) }
    public func iMessageStatus() async throws -> IMessageStatusDTO { try await askIMessage("status") }
    public func beginIMessagePairing(workspace: String? = nil) async throws -> IMessageStatusDTO { try await askIMessage("begin-pairing", workspace.flatMap { $0.isEmpty ? nil : ["workspace": .string($0)] } ?? [:]) }
    public func cancelIMessagePairing() async throws -> IMessageStatusDTO { try await askIMessage("cancel-pairing") }
    public func inspectIMessageClaim(token: String) async throws -> IMessageClaimPreviewDTO { try await ask(.assistant, "inspect-claim", of: "assistant.imessage", ["token": .string(token)], as: IMessageClaimPreviewDTO.self) }
    public func confirmIMessageClaim(token: String, workspace: String? = nil) async throws -> IMessageStatusDTO {
        var args: [String: JSON] = ["token": .string(token)]; if let workspace, !workspace.isEmpty { args["workspace"] = .string(workspace) }; return try await askIMessage("confirm-claim", args)
    }
    public func disconnectIMessage() async throws -> IMessageStatusDTO { try await askIMessage("disconnect") }
}
