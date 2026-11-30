import Foundation

public struct InitiativeProposal: Sendable, Equatable, Identifiable, Decodable {
    public enum State: String, Sendable, Equatable, Decodable { case proposed, started, accepted, declined }
    public struct TaskRef: Sendable, Equatable, Decodable { public let issue: String; public let number: UInt64?; public init(issue: String, number: UInt64? = nil) { self.issue = issue; self.number = number } }
    public let id, kind, title, why: String; public let task: TaskRef?; public let hasEvent: Bool; public let state: State
    public let proposedAtMs: Int64; public let decidedAtMs: Int64?; public let look, setUp: String?

    public init(id: String, kind: String, title: String, why: String, task: TaskRef? = nil, hasEvent: Bool = false, state: State = .proposed,
                proposedAtMs: Int64 = 0, decidedAtMs: Int64? = nil, look: String? = nil, setUp: String? = nil) {
        self.id = id; self.kind = kind; self.title = title; self.why = why; self.task = task; self.hasEvent = hasEvent
        self.state = state; self.proposedAtMs = proposedAtMs; self.decidedAtMs = decidedAtMs; self.look = look; self.setUp = setUp
    }
    private enum CodingKeys: String, CodingKey { case id, kind, title, why, task, event, state, proposedAtMs, decidedAtMs, look, setUp }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id); kind = try c.value(.kind, or: ""); title = try c.decode(String.self, forKey: .title); why = try c.value(.why, or: "")
        task = try c.decodeIfPresent(TaskRef.self, forKey: .task); hasEvent = (try c.decodeIfPresent(JSON.self, forKey: .event)).map { !$0.isNull } ?? false
        state = try c.decode(State.self, forKey: .state); proposedAtMs = try c.value(.proposedAtMs, or: 0); decidedAtMs = try c.decodeIfPresent(Int64.self, forKey: .decidedAtMs)
        look = try c.decodeIfPresent(String.self, forKey: .look); setUp = try c.decodeIfPresent(String.self, forKey: .setUp)
    }
}

public struct InitiativeKind: Sendable, Equatable, Decodable {
    public let kind: String; public let declined: UInt32; public let quiet, always: Bool
    public init(kind: String, declined: UInt32 = 0, quiet: Bool = false, always: Bool = false) { self.kind = kind; self.declined = declined; self.quiet = quiet; self.always = always }
}

public struct InitiativeProposals: Sendable, Equatable, Decodable {
    public let proposals: [InitiativeProposal]; public let kinds: [InitiativeKind]
    public init(proposals: [InitiativeProposal] = [], kinds: [InitiativeKind] = []) { self.proposals = proposals; self.kinds = kinds }
    private enum CodingKeys: String, CodingKey { case proposals, kinds }
    public init(from decoder: Decoder) throws { let c = try decoder.container(keyedBy: CodingKeys.self); proposals = try c.decode([InitiativeProposal].self, forKey: .proposals); kinds = try c.value(.kinds, or: []) }
}

public struct InitiativeLookRound: Sendable, Equatable, Decodable {
    public let on: Bool; public let when, day: String; public let nextAtMs: Int64?; public let event: String?; public let dayLimitMicros, spentTodayMicros: UInt64
    public init(on: Bool = false, when: String = "", nextAtMs: Int64? = nil, event: String? = nil, dayLimitMicros: UInt64 = 0, spentTodayMicros: UInt64 = 0, day: String = "") {
        self.on = on; self.when = when; self.nextAtMs = nextAtMs; self.event = event; self.dayLimitMicros = dayLimitMicros; self.spentTodayMicros = spentTodayMicros; self.day = day
    }
    private enum CodingKeys: String, CodingKey { case on, when, nextAtMs, event, dayLimitMicros, spentTodayMicros, day }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        on = try c.decode(Bool.self, forKey: .on); when = try c.value(.when, or: ""); nextAtMs = try c.decodeIfPresent(Int64.self, forKey: .nextAtMs)
        event = try c.decodeIfPresent(String.self, forKey: .event); dayLimitMicros = try c.value(.dayLimitMicros, or: UInt64(0))
        spentTodayMicros = try c.value(.spentTodayMicros, or: UInt64(0)); day = try c.value(.day, or: "")
    }
}

extension TiloEngine {
    public func initiativeProposals() async throws -> InitiativeProposals { try await ask(.initiative, "list", of: "proposals", as: InitiativeProposals.self) }
    @discardableResult public func acceptProposal(_ id: String, always: Bool = false) async throws -> InitiativeProposal {
        var args: [String: JSON] = ["proposal": .string(id)]; if always { args["always"] = .bool(true) }
        return try await ask(.initiative, "accept", of: "proposals", args, as: InitiativeProposal.self)
    }
    @discardableResult public func declineProposal(_ id: String, why: String? = nil) async throws -> InitiativeProposal {
        var args: [String: JSON] = ["proposal": .string(id)]; if let why, !why.isEmpty { args["why"] = .string(why) }
        return try await ask(.initiative, "decline", of: "proposals", args, as: InitiativeProposal.self)
    }
    @discardableResult public func lookRoundNow() async throws -> InitiativeLookRound { try await ask(.initiative, "look-now", of: "look-round", as: InitiativeLookRound.self) }
}
