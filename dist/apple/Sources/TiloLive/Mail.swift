import Foundation

public struct PersonMailAccount: Sendable, Equatable, Identifiable, Decodable {
    public let id, address, displayName, incomingHost, outgoingHost: String; public let incomingPort, outgoingPort: Int; public let hasSecret: Bool
    private enum CodingKeys: String, CodingKey { case id, address, displayName, incomingHost, incomingPort, outgoingHost, outgoingPort, hasSecret }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id); address = try c.value(.address, or: id); displayName = try c.value(.displayName, or: "")
        incomingHost = try c.value(.incomingHost, or: ""); incomingPort = try c.value(.incomingPort, or: 993)
        outgoingHost = try c.value(.outgoingHost, or: ""); outgoingPort = try c.value(.outgoingPort, or: 465); hasSecret = try c.value(.hasSecret, or: false)
    }
}

public struct DiscoveredMailServersDTO: Sendable, Equatable, Decodable {
    public let address, incomingHost, outgoingHost, found: String; public let incomingPort, outgoingPort: Int; public let username, ownSignIn: String?
    private enum CodingKeys: String, CodingKey { case address, incomingHost, incomingPort, outgoingHost, outgoingPort, username, found, ownSignIn }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        address = try c.value(.address, or: ""); incomingHost = try c.value(.incomingHost, or: ""); incomingPort = try c.value(.incomingPort, or: 993)
        outgoingHost = try c.value(.outgoingHost, or: ""); outgoingPort = try c.value(.outgoingPort, or: 465)
        username = try c.decodeIfPresent(String.self, forKey: .username); found = try c.value(.found, or: ""); ownSignIn = try c.decodeIfPresent(String.self, forKey: .ownSignIn)
    }
}

private struct MailAccountsDTO: Sendable, Decodable { let accounts: [PersonMailAccount] }

extension TiloEngine {
    public func mailAccounts() async throws -> [PersonMailAccount] { try await ask(.mail, "list", of: "mail.accounts", as: MailAccountsDTO.self).accounts }
    public func discoverMailServers(address: String) async throws -> DiscoveredMailServersDTO { try await ask(.mail, "discover", of: "mail.accounts", ["address": .string(address)], as: DiscoveredMailServersDTO.self) }

    private func mailAccountArgs(address: String, displayName: String, username: String?, incomingHost: String, incomingPort: Int, outgoingHost: String, outgoingPort: Int) -> [String: JSON] {
        var args: [String: JSON] = ["address": .string(address), "displayName": .string(displayName), "incomingHost": .string(incomingHost), "incomingPort": .number(Double(incomingPort)), "outgoingHost": .string(outgoingHost), "outgoingPort": .number(Double(outgoingPort))]
        if let username, !username.isEmpty { args["username"] = .string(username) }; return args
    }

    @discardableResult public func addMailAccount(address: String, displayName: String = "", username: String? = nil, incomingHost: String, incomingPort: Int = 993, outgoingHost: String, outgoingPort: Int = 465, password: Protected? = nil) async throws -> PersonMailAccount {
        var args = mailAccountArgs(address: address, displayName: displayName, username: username, incomingHost: incomingHost, incomingPort: incomingPort, outgoingHost: outgoingHost, outgoingPort: outgoingPort)
        if let password, !password.isEmpty { return try await ask(.mail, "add-mail", of: "mail.accounts", args, protected: (field: "password", value: password), as: PersonMailAccount.self) }
        args["password"] = .string(""); return try await ask(.mail, "add-mail", of: "mail.accounts", args, as: PersonMailAccount.self)
    }

    @discardableResult public func addMailAccountWithVaultItem(address: String, displayName: String = "", username: String? = nil, incomingHost: String, incomingPort: Int = 993, outgoingHost: String, outgoingPort: Int = 465, vaultRef: String) async throws -> PersonMailAccount {
        var args = mailAccountArgs(address: address, displayName: displayName, username: username, incomingHost: incomingHost, incomingPort: incomingPort, outgoingHost: outgoingHost, outgoingPort: outgoingPort)
        args["password"] = .string(vaultRef); return try await ask(.mail, "add-mail", of: "mail.accounts", args, as: PersonMailAccount.self)
    }
}
