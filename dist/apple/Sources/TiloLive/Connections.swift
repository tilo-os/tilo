import Foundation

/// A service the person connected by its address, as their server keeps it. Nothing of its
/// sign-in is part of it: what the service issued is an item of the person's vault, and no
/// read answers it.
public struct PersonConnection: Sendable, Equatable, Identifiable, Decodable {
    /// One command the service offers.
    public struct Command: Sendable, Equatable {
        public let name: String
        /// What the service calls it for people, or its name where it says nothing: the
        /// service's own words.
        public let title: String
        /// Whether the assistant asks its person before it calls it.
        public let asks: Bool
    }

    /// The server's own id for it, which every ask about it names.
    public let id: String
    /// The service's address, as kept.
    public let address: String
    /// The name the service gives itself: its own word, shown as such.
    public let name: String
    public let added: Date
    /// How it stands, in the server's word: `ready`, `needs-sign-in`, `sign-in-ran-out`,
    /// `unreachable` or `refused`.
    public let state: String
    /// Whether its person has to sign in before it can be used: they never did, or the
    /// service no longer takes their sign-in.
    public let needsSignIn: Bool
    /// The site its sign-in happens at, by name, when it signs in.
    public let signInAt: String?
    public let commands: [Command]

    private enum CodingKeys: String, CodingKey { case id, address, name, addedAtMs, state, signIn, signInAt, commands }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id); address = try c.decode(String.self, forKey: .address)
        name = try c.value(.name, or: "")
        added = Date(timeIntervalSince1970: Double(try c.value(.addedAtMs, or: Int64(0))) / 1000)
        state = try c.value(.state, or: ""); needsSignIn = try c.decodeIfPresent(String.self, forKey: .signIn) == "needed"
        signInAt = try c.decodeIfPresent(String.self, forKey: .signInAt); commands = try c.value(.commands, or: [])
    }
}

extension PersonConnection.Command: Decodable {
    private enum CodingKeys: String, CodingKey { case name, title, asks }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        let name = try c.decode(String.self, forKey: .name), title: String = try c.value(.title, or: "")
        self.init(name: name, title: title.isEmpty ? name : title, asks: try c.value(.asks, or: true))
    }
}

struct ConnectionsDTO: Sendable, Decodable { let connections: [PersonConnection] }
private struct SignInStepDTO: Sendable, Decodable { let open: String }

extension TiloEngine {
    public func connections() async throws -> [PersonConnection] {
        try await ask(.connections, "list", of: "connections", as: ConnectionsDTO.self).connections
    }

    public func lookConnection(address: String) async throws -> JSON {
        try await ask(.connections, "look", of: "connections", ["address": .string(address)])
    }

    public func addConnection(address: String) async throws -> PersonConnection {
        try await ask(.connections, "add", of: "connections", ["address": .string(address)], as: PersonConnection.self)
    }

    public func beginSignIn(to connection: String, returnTo: String = "", clientId: String? = nil, clientSecret: Protected? = nil) async throws -> URL {
        var argument: [String: JSON] = ["connection": .string(connection)]
        if !returnTo.isEmpty { argument["returnTo"] = .string(returnTo) }
        if let cid = clientId?.trimmingCharacters(in: .whitespacesAndNewlines), !cid.isEmpty { argument["clientId"] = .string(cid) }
        let step = try await ask(.connections, "begin-sign-in", of: "connections", argument,
                                 protected: clientSecret.map { (field: "clientSecret", value: $0) }, as: SignInStepDTO.self)
        guard let page = URLComponents(string: step.open), let scheme = page.scheme?.lowercased(),
              scheme == "https" || scheme == "http", let url = page.url
        else { throw Problem.noAnswer }
        return url
    }

    @discardableResult
    public func setConnectionToken(to connection: String, token: Protected) async throws -> PersonConnection {
        try await ask(.connections, "set-token", of: "connections", ["connection": .string(connection)],
                      protected: (field: "token", value: token), as: PersonConnection.self)
    }

    @discardableResult
    public func finishSignIn(to connection: String, returned: Protected) async throws -> PersonConnection? {
        let answer = try await ask(.connections, "finish-sign-in", of: "connections", ["connection": .string(connection)],
                                   protected: (field: "returned", value: returned))
        return try? answer.decode(PersonConnection.self)
    }

    public func removeConnection(_ connection: String) async throws {
        try await ask(.connections, "remove", of: "connections", ["connection": .string(connection)])
    }
}
