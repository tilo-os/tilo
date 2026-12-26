import Foundation
import ShellCore

/// A provider of the person's own on their host: what the host answers only the person, on a
/// device of theirs. These are the ones an app's own code may ask through the engine, and the
/// engine asks no other: not a workspace's governance, not a machine's commands, not pairing.
public enum PersonProvider: String, Sendable, CaseIterable {
    /// The model providers the person linked, and the model each kind of work runs on.
    case models = "tilo.models"
    /// What the person keeps to sign in with. A secret goes in and never comes back.
    case vault = "tilo.vault"
    /// What happens at a time, and when something else happens.
    case events = "tilo.events"
    /// The person's assistant: day, profiles, importance, tellings, push addresses,
    /// lasting permissions and waiting questions.
    case assistant = "so.tilo.assistant"
    /// The assistant finding work on its own, and what it proposed.
    case initiative = "tilo.initiative"
    /// The services the person connected by their address, and signing in to one.
    case connections = "tilo.connections"
    /// Workspace activity and away attention summaries.
    case activity = "tilo.activity"
    /// The workspace's account service, invoked by the signed-in person for mail setup.
    case accounts = "tilo.accounts"
}

/// What a person typed into a protected field, on its way to their host. It says nothing of
/// itself: printing it, describing it or looking into it shows no letter of what is inside.
public struct Protected: Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    private let letters: [UInt8]

    public init(_ typed: String) {
        letters = Array(typed.utf8)
    }

    public var isEmpty: Bool { letters.isEmpty }

    /// What was typed, for the engine alone: it goes into the one call that carries it to the
    /// person's host, and is kept nowhere.
    func handOver() -> String {
        String(decoding: letters, as: UTF8.self)
    }

    public var description: String { "Protected" }
    public var debugDescription: String { "Protected" }
    public var customMirror: Mirror { Mirror(self, children: [], displayStyle: .struct) }
}

/// The model providers a person linked, as their host says them. A provider's key is never
/// part of it: `hasKey` says whether the host's vault keeps one.
public struct ModelProviders: Sendable, Equatable, Decodable {
    public struct Preset: Sendable, Equatable, Decodable {
        public let id, name, description: String
        public let keyURL, docsURL: URL?

        public init(id: String, name: String, description: String = "", keyURL: URL? = nil, docsURL: URL? = nil) {
            self.id = id; self.name = name; self.description = description; self.keyURL = keyURL; self.docsURL = docsURL
        }

        private enum CodingKeys: String, CodingKey { case preset, id, name, description, keyURL = "keyUrl", docsURL = "docsUrl" }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            // The workspace catalogue calls this slug "preset". Older catalogues used "id".
            let key: CodingKeys = c.contains(.preset) ? .preset : .id
            let id = try c.decode(String.self, forKey: key)
            guard !id.isEmpty else { throw DecodingError.dataCorruptedError(forKey: key, in: c, debugDescription: "Preset id must not be empty") }
            self.id = id; name = try c.value(.name, or: id); description = try c.value(.description, or: "")
            keyURL = ModelProviders.httpURL(try c.decodeIfPresent(String.self, forKey: .keyURL))
            docsURL = ModelProviders.httpURL(try c.decodeIfPresent(String.self, forKey: .docsURL))
        }
    }

    public struct Model: Sendable, Equatable, Decodable {
        public let id, label: String
        public let isRecommended: Bool

        public init(id: String, label: String, isRecommended: Bool = false) {
            self.id = id; self.label = label; self.isRecommended = isRecommended
        }

        private enum CodingKeys: String, CodingKey { case id, label, isRecommended = "recommended" }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id); label = try c.value(.label, or: id); isRecommended = try c.value(.isRecommended, or: false)
        }
    }

    public struct Provider: Sendable, Equatable, Decodable {
        public let id, name, speaks, endpoint: String
        public let hasKey: Bool
        public let enabled: Bool?
        public let models: [Model]
        public let defaultModel: String?
        public let keyURL: URL?

        private enum CodingKeys: String, CodingKey { case id, name, speaks = "protocol", endpoint, hasKey = "configured", enabled, models, defaultModel, keyURL = "keyUrl" }

        public init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id); name = try c.value(.name, or: id)
            speaks = try c.value(.speaks, or: ""); endpoint = try c.value(.endpoint, or: "")
            enabled = try c.decodeIfPresent(Bool.self, forKey: .enabled)
            hasKey = try c.value(.hasKey, or: false); models = try c.value(.models, or: [])
            defaultModel = try c.decodeIfPresent(String.self, forKey: .defaultModel)
            keyURL = ModelProviders.httpURL(try c.decodeIfPresent(String.self, forKey: .keyURL))
        }
    }

    public struct Assignment: Sendable, Equatable, Decodable { public let kind, provider, model: String }

    public let providers: [Provider]
    public let defaultProvider: String?
    public let assignments: [Assignment]
    public let presets: [Preset]

    private enum CodingKeys: String, CodingKey { case providers, defaultProvider, assignments, presets }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        providers = try c.decode([Provider].self, forKey: .providers)
        defaultProvider = try c.decodeIfPresent(String.self, forKey: .defaultProvider)
        assignments = try c.value(.assignments, or: []); presets = try c.value(.presets, or: [])
    }

    private static func httpURL(_ raw: String?) -> URL? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty,
              let parsed = URL(string: trimmed), let scheme = parsed.scheme?.lowercased(), scheme == "https" || scheme == "http"
        else { return nil }
        return parsed
    }

    public func model(for kind: String) -> (provider: Provider, model: String)? {
        if let own = assignments.first(where: { $0.kind == kind }), let provider = providers.first(where: { $0.id == own.provider }) {
            return (provider, own.model)
        }
        guard let provider = providers.first(where: { $0.id == defaultProvider }), let model = provider.defaultModel else { return nil }
        return (provider, model)
    }
}

public struct VaultItem: Sendable, Equatable, Identifiable, Decodable {
    public let reference, kind: String
    public let belongsTo: [String]
    public let added: Date
    public let lastUsed: Date?
    public var id: String { reference }

    private enum CodingKeys: String, CodingKey { case reference, kind, belongsTo, addedAt, lastUsedAt }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        reference = try c.decode(String.self, forKey: .reference); kind = try c.value(.kind, or: "")
        belongsTo = try c.value(.belongsTo, or: [])
        added = Date(timeIntervalSince1970: try c.value(.addedAt, or: 0.0))
        lastUsed = try c.decodeIfPresent(Double.self, forKey: .lastUsedAt).map(Date.init(timeIntervalSince1970:))
    }
}

enum ActionEnvelope<Value: Decodable>: Decodable {
    case succeeded(Value), failed(code: String, message: String), other
    private enum CodingKeys: String, CodingKey { case state, value, error }
    private struct Failure: Decodable { let code, message: String? }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        switch try c.decodeIfPresent(String.self, forKey: .state) {
        case "succeeded":
            self = .succeeded(Value.self == JSON.self
                ? ((try c.decodeIfPresent(JSON.self, forKey: .value) ?? .null) as! Value)
                : try c.decode(Value.self, forKey: .value))
        case "failed":
            let failure = (try? c.decodeIfPresent(Failure.self, forKey: .error)) ?? nil
            self = .failed(code: failure?.code ?? "failed", message: failure?.message ?? "")
        default: self = .other
        }
    }
}

extension ActionEnvelope: Sendable where Value: Sendable {}

struct KeptVaultItemsDTO: Sendable, Decodable { let items: [VaultItem] }
private struct WhoseDTO: Sendable, Decodable { let person, workspace: String }
private struct OwnWorkspaceDTO: Sendable, Decodable { let id: String; let name, origin: String? }
private struct ListedModelsDTO: Sendable, Decodable { let provider: ModelProviders.Provider?; let problem: String? }
private struct VaultUsesDTO: Sendable, Decodable { let uses: [JSON]? }

extension TiloEngine {
    func unwrapEnvelope<Value: Decodable>(_ answer: JSON, as type: Value.Type = Value.self) throws -> Value {
        guard let envelope = try? answer.decode(ActionEnvelope<Value>.self) else { throw Problem.noAnswer }
        switch envelope {
        case .succeeded(let value): return value
        case .failed(let code, let message): throw Problem.refused(code: code, reason: message)
        case .other: throw Problem.noAnswer
        }
    }

    func ask<Value: Decodable>(_ provider: PersonProvider, _ action: String, of resource: String,
                               _ arguments: [String: JSON] = [:], protected: (field: String, value: Protected)? = nil,
                               snapshot: SnapshotScope? = nil, reviewOwner: (person: String, workspace: String)? = nil,
                               scanRequest: UUID? = nil, as type: Value.Type) async throws -> Value {
        let secret = protected?.value.handOver()
        var passed: [String: Any] = ["given": pass, "provider": provider.rawValue, "resource": resource, "action": action,
                                     "argument": JSON.object(arguments).any, "hidden": NSNull(), "scope": NSNull(), "owner": NSNull()]
        if let protected, let secret { passed["hidden"] = ["field": protected.field, "value": secret] }
        var abort: (@MainActor @Sendable () -> Void)?
        var checkScan: (@MainActor @Sendable () throws -> Void)?
        if let scanRequest {
            #if os(macOS)
            guard provider == .assistant, resource == "assistant.context", action == "status" || action == "sync",
                  let reviewOwner, snapshot == nil, protected == nil else { throw Problem.noAnswer }
            // This flag stays inside the document-start bridge. Neither the
            // request nor the flag belongs to the signed action argument.
            passed["owner"] = ["person": reviewOwner.person, "workspace": reviewOwner.workspace, "scan": true]
            checkScan = { [weak self] in
                try Task.checkCancellation()
                guard self?.fullAnalysis.request == scanRequest else { throw Problem.noAnswer }
            }
            abort = {}
            #else
            throw Problem.noAnswer
            #endif
        } else if let reviewOwner {
            passed["owner"] = ["person": reviewOwner.person, "workspace": reviewOwner.workspace]
        }
        if provider == .assistant, resource == "assistant.context", action == "analysis-offer" || action == "analyze-once" {
            #if os(macOS)
            guard reviewOwner != nil, snapshot == nil, arguments["version"] == 3,
                  Value.self == FullAnalysisReply.self else { throw Problem.noAnswer }
            // Detach the waiter on cancellation. Only a passive read can
            // reconcile the outcome of an already accepted submission.
            abort = {}
            #else
            throw Problem.noAnswer
            #endif
        }
        if let snapshot {
            passed["scope"] = ["person": snapshot.person, "workspace": snapshot.workspace, "token": snapshot.token]
            abort = { [weak self, token = snapshot.token] in self?.abortSnapshot(token) }
        }
        // The browser follows the original receipt for up to 85 seconds after acceptance.
        let patience: Duration? = provider == .accounts || reviewOwner != nil || (snapshot != nil && action == "assess") ? .seconds(105) : nil
        let answer = try await ask("return globalThis.__tiloLive.person(given, provider, resource, action, argument, hidden, scope, owner)",
                                   patience: patience, passed, hiding: secret, abort: abort, beforeDispatch: checkScan ?? snapshot?.beforeDispatch)
        try checkScan?()
        return try unwrapEnvelope(answer, as: type)
    }

    /// Ask one of the person's own providers on their host, as the person on this device, and
    /// answer what the action answered.
    ///
    /// The ask goes through the session Tilo's page holds with the workspace's host, and the
    /// host decides it by this device's certificate: an app, an agent and anyone else's device
    /// are answered what an unknown action is answered. Only the app's own code reaches this:
    /// the page hands its device's entry to the engine alone, and the engine's script takes an
    /// ask only with the pass this engine made.
    ///
    /// - Parameter protected: a field of the action's argument, and what the person typed into
    ///   a protected field for it. It goes into this one call and comes back in no answer.
    /// - Throws: `Problem.refused` with the host's own code and sentence; `unavailable` for a
    ///   page that hands a native app no way to its host.
    @discardableResult
    public func ask(_ provider: PersonProvider, _ action: String, of resource: String, _ arguments: [String: JSON] = [:],
                    protected: (field: String, value: Protected)? = nil) async throws -> JSON {
        try await ask(provider, action, of: resource, arguments, protected: protected, as: JSON.self)
    }

    /// Whose device this is, as the page's session says it: the person's root key, hex, and
    /// the workspace the page stands in. Nil for a page that hands a native app nothing.
    public func whose() async throws -> (person: String, workspace: String)? {
        do {
            let answer = try await ask("return globalThis.__tiloLive.whose(given)", ["given": pass])
            guard let who = try? answer.decode(WhoseDTO.self) else { return nil }
            return (who.person, who.workspace)
        } catch Problem.refused(code: "unavailable", reason: _) {
            return nil
        }
    }

    /// The person's own workspace on this host, which the host makes the first time it is asked
    /// for, with this device in it: its route for `open(route:)`, and its name.
    public func ownWorkspace() async throws -> (route: String, name: String) {
        let answer = try await ask("return globalThis.__tiloLive.own(given)", patience: ownPatience, ["given": pass])
        guard let own = try? answer.decode(OwnWorkspaceDTO.self), !own.id.isEmpty else { throw Problem.noAnswer }
        // The link grammar requires the short route when the site itself hosts this workspace.
        var route = "/w/\(own.id)"
        if let origin = own.origin {
            guard let host = try? ShellSettings(site: origin), let name = host.site.host() else { throw Problem.noAnswer }
            if host.origin != settings.origin {
                let authority = host.site.port.map { "\(name):\($0)" } ?? name
                route = "/@\(authority)\(route)"
            }
        }
        return (route, own.name ?? "")
    }

    // MARK: The person's models

    /// The providers the person linked and the model each kind of work runs on.
    public func modelProviders() async throws -> ModelProviders {
        try await ask(.models, "list", of: "models", as: ModelProviders.self)
    }

    /// Link a provider the host's catalogue knows (`anthropic`, `gemini`, `openai`, `openrouter`).
    @discardableResult
    public func linkModelProvider(preset: String) async throws -> ModelProviders.Provider? {
        let answer = try await ask(.models, "add-preset", of: "models", ["preset": .string(preset)])
        return try? answer.decode(ModelProviders.Provider.self)
    }

    /// Keep a provider's key in the person's vault on their host. The key goes from the
    /// protected field to the host and is said to nobody else.
    @discardableResult
    public func keepModelKey(_ key: Protected, for provider: String) async throws -> ModelProviders.Provider? {
        let answer = try await ask(.models, "set-key", of: "models", ["provider": .string(provider)],
                                   protected: (field: "key", value: key))
        return try? answer.decode(ModelProviders.Provider.self)
    }

    /// Ask a provider for the models it offers, with the key the vault keeps for it. The second
    /// value says why its list could not be read (`no-key`, `key-refused`, …), nil when it was.
    public func refreshModels(of provider: String) async throws -> (provider: ModelProviders.Provider?, problem: String?) {
        let answer = try await ask(.models, "refresh-models", of: "models", ["provider": .string(provider)], as: ListedModelsDTO.self)
        return (answer.provider, answer.problem)
    }

    /// Choose the provider and model work runs on when its kind names none.
    @discardableResult
    public func chooseDefaultModel(_ model: String, of provider: String) async throws -> ModelProviders {
        try await ask(.models, "set-default", of: "models", ["provider": .string(provider), "model": .string(model)],
                      as: ModelProviders.self)
    }

    /// Choose one model for several kinds of work together (`request`, `task`, `subtask`,
    /// `classifier`). With no model, those kinds follow the default again.
    @discardableResult
    public func chooseModel(_ model: (id: String, provider: String)?, for kinds: [String]) async throws -> ModelProviders {
        var arguments: [String: JSON] = ["kinds": .array(kinds.map(JSON.string))]
        if let model {
            arguments["provider"] = .string(model.provider)
            arguments["model"] = .string(model.id)
        }
        return try await ask(.models, "set-assignments", of: "models", arguments, as: ModelProviders.self)
    }

    // MARK: The person's events

    /// Set up something that happens at a time, or when something else does: what its person
    /// reads it by, what starts it (`once at 2026-11-17T11:32:00Z`, `every day at 09:00`, or a
    /// change in the workspace), and what their assistant is told to do then.
    @discardableResult
    public func setUpEvent(name: String, when: String, instruction: String) async throws -> JSON {
        try await ask(.events, "set-up", of: "events",
                      ["name": .string(name), "when": .string(when), "instruction": .string(instruction)])
    }

    // MARK: The person's vault

    /// What is safe to say of every item the vault keeps, oldest first.
    public func vaultItems() async throws -> [VaultItem] {
        try await ask(.vault, "list", of: "vault", as: KeptVaultItemsDTO.self).items
    }

    /// Keep what the person typed into a protected field in their vault on their host, and
    /// answer the item by its reference. The secret travels in and never back.
    public func keepInVault(
        _ secret: Protected,
        kind: String,
        belongsTo: [String],
        username: String = "",
        sentIn: String = ""
    ) async throws -> VaultItem {
        var arguments: [String: JSON] = ["kind": .string(kind), "belongsTo": .array(belongsTo.map(JSON.string))]
        if !username.isEmpty { arguments["username"] = .string(username) }
        if !sentIn.isEmpty { arguments["sentIn"] = .string(sentIn) }
        return try await ask(.vault, "add", of: "vault", arguments, protected: (field: "secret", value: secret), as: VaultItem.self)
    }

    /// When and where an item was handed to something that signs in.
    public func vaultUses(of reference: String) async throws -> [JSON] {
        let answer = try await ask(.vault, "uses", of: "vault", ["item": .string(reference)])
        return (try? answer.decode(VaultUsesDTO.self))?.uses ?? []
    }

    /// Forget an item.
    public func forgetInVault(_ reference: String) async throws {
        try await ask(.vault, "remove", of: "vault", ["item": .string(reference)])
    }
}
