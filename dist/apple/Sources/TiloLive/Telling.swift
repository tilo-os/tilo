import Foundation

public struct ToldThing: Sendable, Equatable, Identifiable, Decodable {
    public enum Kind: String, Sendable, Decodable {
        case question, reminder, brief, news
        public init(from decoder: Decoder) throws { self = Kind(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .news }
    }
    public struct Why: Sendable, Equatable { public let code, fact, value, words: String }
    public struct Offer: Sendable, Equatable, Identifiable {
        public let id, label, app, resource, action: String; public let isMain: Bool; public let arguments: JSON
    }

    public let id, title, words, offeredBy: String
    public let place, raised: Int
    public let at: Date
    public let kind: Kind
    public let message: String?
    public let isImportant, reaches, isSettled, isWithdrawn, waits, insists, pushHeld: Bool
    public let why: Why
    public let offers: [Offer]

    private struct AboutDTO: Decodable { let app, resource: String? }
    private struct MarkDTO: Decodable { let important: Bool?; let why: Why? }
    private struct TellerDTO: Decodable { let name: String? }
    private struct InsistsDTO: Decodable { let raised: Int? }
    private struct AckDTO: Decodable { let by: String? }
    private enum CodingKeys: String, CodingKey {
        case id, seq, atMs, kind, title, words, about, mark, reaches, withdrawnAtMs, acknowledged, resolved, actions, offeredBy, insists, pushHeld
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id); place = Int(clamping: try c.decode(Int64.self, forKey: .seq))
        at = Date(timeIntervalSince1970: Double(try c.value(.atMs, or: Int64(0))) / 1000)
        kind = try c.value(.kind, or: .news); title = try c.value(.title, or: ""); words = try c.value(.words, or: "")
        let about = try c.decodeIfPresent(AboutDTO.self, forKey: .about)
        let named = about?.app == "so.tilo.chat" ? about?.resource : nil
        message = named.flatMap { $0.hasPrefix("chat.messages/messages/") ? $0.split(separator: "/").last.map(String.init) : nil }
        let mark = try c.decodeIfPresent(MarkDTO.self, forKey: .mark)
        isImportant = mark?.important ?? false; why = mark?.why ?? Why(code: "", fact: "", value: "", words: "")
        reaches = try c.value(.reaches, or: false); isWithdrawn = try c.decodeIfPresent(Int64.self, forKey: .withdrawnAtMs) != nil
        let ack = try c.decodeIfPresent(AckDTO.self, forKey: .acknowledged), hasAck = ack != nil
        isSettled = hasAck || isWithdrawn
        let hasResolved = try c.decodeIfPresent(AckDTO.self, forKey: .resolved) != nil
        let ackBy = (ack?.by ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isResolved = hasResolved || (hasAck && !ackBy.isEmpty && ackBy != "opened" && ackBy != "dismissed")
        waits = reaches && !(isWithdrawn || (kind == .question ? isResolved : hasAck))
        offers = try c.value(.actions, or: []); offeredBy = try c.decodeIfPresent(TellerDTO.self, forKey: .offeredBy)?.name ?? ""
        let again = try c.decodeIfPresent(InsistsDTO.self, forKey: .insists)
        insists = again != nil; raised = again?.raised ?? 0; pushHeld = try c.value(.pushHeld, or: false)
    }

    init?(_ value: JSON) { guard let decoded = try? value.decode(Self.self) else { return nil }; self = decoded }
}

extension ToldThing.Why: Decodable {
    private enum CodingKeys: String, CodingKey { case code, fact, value, words }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(code: try c.value(.code, or: ""), fact: try c.value(.fact, or: ""), value: try c.value(.value, or: ""), words: try c.value(.words, or: ""))
    }
}

extension ToldThing.Offer: Decodable {
    private struct Target: Decodable { let app, resource, action: String }
    private enum CodingKeys: String, CodingKey { case id, label, main, target, arguments }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self); let target = try c.decode(Target.self, forKey: .target)
        self.init(id: try c.decode(String.self, forKey: .id), label: try c.value(.label, or: ""), app: target.app, resource: target.resource,
                  action: target.action, isMain: try c.value(.main, or: false), arguments: try c.value(.arguments, or: .object([:])))
    }
}

struct ToldListDTO: Sendable, Decodable { let told: [ToldThing]?; let newest: Int64? }

public enum ClosureState: String, Sendable, Equatable, Decodable {
    case clear = "clear", attentionNeeded = "attention-needed", uncertainDegradedSources = "uncertain-degraded-sources", unknown
    public init(from decoder: Decoder) throws { self = ClosureState(rawValue: try decoder.singleValueContainer().decode(String.self)) ?? .unknown }
}

public struct SourceHealth: Sendable, Equatable, Decodable {
    public let source, status: String; public let detail: String?; public let lastOkMs: UInt64?; public let stale: Bool
    public init(source: String, status: String, detail: String? = nil, lastOkMs: UInt64? = nil, stale: Bool = false) {
        self.source = source; self.status = status; self.detail = detail; self.lastOkMs = lastOkMs; self.stale = stale
    }
    private enum CodingKeys: String, CodingKey { case source, status, detail, lastOkMs, stale }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        source = try c.value(.source, or: ""); status = try c.value(.status, or: "")
        detail = try c.decodeIfPresent(String.self, forKey: .detail); lastOkMs = try c.decodeIfPresent(UInt64.self, forKey: .lastOkMs)
        stale = try c.value(.stale, or: false)
    }
}

public struct AttentionSummary: Sendable, Equatable, Decodable {
    public let state: ClosureState; public let attentionCount, heldDrops: Int
    public let degradedSources: [String]; public let sources: [SourceHealth]
    public let waitingQuestions, tasksNeedingYou, tasksReadyForReview, tasksStopped: [JSON]
    public let waits, cameIn, didAlone: [ToldThing]; public let leftAtMs: UInt64?

    public init(state: ClosureState = .clear, attentionCount: Int = 0, degradedSources: [String] = [], sources: [SourceHealth] = [],
                waitingQuestions: [JSON] = [], waits: [ToldThing] = [], cameIn: [ToldThing] = [], didAlone: [ToldThing] = [],
                tasksNeedingYou: [JSON] = [], tasksReadyForReview: [JSON] = [], tasksStopped: [JSON] = [], heldDrops: Int = 0, leftAtMs: UInt64? = nil) {
        self.state = state; self.attentionCount = attentionCount; self.degradedSources = degradedSources; self.sources = sources
        self.waitingQuestions = waitingQuestions; self.waits = waits; self.cameIn = cameIn; self.didAlone = didAlone
        self.tasksNeedingYou = tasksNeedingYou; self.tasksReadyForReview = tasksReadyForReview; self.tasksStopped = tasksStopped
        self.heldDrops = heldDrops; self.leftAtMs = leftAtMs
    }
    private enum CodingKeys: String, CodingKey {
        case state, attentionCount, degradedSources, sources, waitingQuestions, waits, cameIn, didAlone
        case tasksNeedingYou, tasksReadyForReview, tasksStopped, heldDrops, leftAtMs, left_at_ms, since
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        state = try c.value(.state, or: .clear); attentionCount = try c.value(.attentionCount, or: 0)
        degradedSources = try c.value(.degradedSources, or: []); sources = try c.value(.sources, or: [])
        waitingQuestions = try c.value(.waitingQuestions, or: []); waits = try c.value(.waits, or: [])
        cameIn = try c.value(.cameIn, or: []); didAlone = try c.value(.didAlone, or: [])
        tasksNeedingYou = try c.value(.tasksNeedingYou, or: []); tasksReadyForReview = try c.value(.tasksReadyForReview, or: [])
        tasksStopped = try c.value(.tasksStopped, or: []); heldDrops = try c.value(.heldDrops, or: 0)
        leftAtMs = try c.decodeIfPresent(UInt64.self, forKey: .leftAtMs) ?? c.decodeIfPresent(UInt64.self, forKey: .left_at_ms) ?? c.decodeIfPresent(UInt64.self, forKey: .since)
    }
    func replacing(waits: [ToldThing], didAlone: [ToldThing], cameIn: [ToldThing]) -> AttentionSummary {
        AttentionSummary(state: state, attentionCount: attentionCount, degradedSources: degradedSources, sources: sources, waitingQuestions: waitingQuestions,
                         waits: waits, cameIn: cameIn, didAlone: didAlone, tasksNeedingYou: tasksNeedingYou, tasksReadyForReview: tasksReadyForReview,
                         tasksStopped: tasksStopped, heldDrops: heldDrops, leftAtMs: leftAtMs)
    }
}

public struct WorkspaceActivitySummary: Sendable, Equatable, Decodable {
    public let workspace: String; public let narrative: String?; public let away, pending: Bool
    public let leftAtMs, backAtMs: UInt64?; public let resumeAtMs: Int64?; public let attention: AttentionSummary?

    public init(workspace: String = "", narrative: String? = nil, away: Bool = false, pending: Bool = false,
                leftAtMs: UInt64? = nil, backAtMs: UInt64? = nil, resumeAtMs: Int64? = nil, attention: AttentionSummary? = nil) {
        self.workspace = workspace; self.narrative = narrative; self.away = away; self.pending = pending
        self.leftAtMs = leftAtMs; self.backAtMs = backAtMs; self.resumeAtMs = resumeAtMs; self.attention = attention
    }
    private struct ResumeDTO: Decodable { let at_ms: Int64? }
    private enum CodingKeys: String, CodingKey {
        case workspace, narrative, away, pending, resume, attention, back_at_ms, backAtMs, left_at_ms, leftAtMs, since
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        workspace = try c.value(.workspace, or: ""); narrative = try c.decodeIfPresent(String.self, forKey: .narrative)
        away = try c.value(.away, or: false); pending = try c.value(.pending, or: false)
        attention = try c.decodeIfPresent(AttentionSummary.self, forKey: .attention)
        backAtMs = try c.decodeIfPresent(UInt64.self, forKey: .back_at_ms) ?? c.decodeIfPresent(UInt64.self, forKey: .backAtMs)
        leftAtMs = try c.decodeIfPresent(UInt64.self, forKey: .leftAtMs) ?? c.decodeIfPresent(UInt64.self, forKey: .left_at_ms) ?? c.decodeIfPresent(UInt64.self, forKey: .since) ?? attention?.leftAtMs
        resumeAtMs = try c.decodeIfPresent(ResumeDTO.self, forKey: .resume)?.at_ms
    }
}

public struct ToldSince: Sendable, Equatable {
    public let left: Date; public let back: Date?; public let waits, didAlone, cameIn: [ToldThing]; public let attention: AttentionSummary?
    public init(left: Date, back: Date? = nil, waits: [ToldThing], didAlone: [ToldThing], cameIn: [ToldThing], attention: AttentionSummary? = nil) {
        self.left = left; self.back = back; self.waits = waits; self.didAlone = didAlone; self.cameIn = cameIn; self.attention = attention
    }
    public func updated(with newer: [ToldThing]) -> ToldSince {
        guard !newer.isEmpty else { return self }
        var latest: [String: ToldThing] = [:]
        for t in newer where (latest[t.id]?.place ?? .min) < t.place { latest[t.id] = t }
        func rep(_ list: [ToldThing]) -> [ToldThing] { list.map { old in (latest[old.id].flatMap { $0.place > old.place ? $0 : nil }) ?? old } }
        let (nw, nd, nc) = (rep(waits), rep(didAlone), rep(cameIn))
        return ToldSince(left: left, back: back, waits: nw, didAlone: nd, cameIn: nc, attention: attention?.replacing(waits: nw, didAlone: nd, cameIn: nc))
    }
}

extension TiloEngine {
    public func told(after place: Int = 0, waiting: Duration? = nil, device: String = "") async throws -> (told: [ToldThing], newest: Int) {
        var args: [String: JSON] = ["after": .number(Double(place))]
        if let waiting { args["waitMs"] = .number(Double(min(max(waiting.components.seconds, 0), 10)) * 1000) }
        if !device.isEmpty { args["device"] = .string(device) }
        let answer = try await ask(.assistant, "list", of: "assistant.told", args, as: ToldListDTO.self)
        return (answer.told ?? [], answer.newest.map { Int(clamping: $0) } ?? place)
    }

    public func acknowledge(told id: String, by how: String = "opened", device: String = "") async throws {
        var args: [String: JSON] = ["told": .string(id), "by": .string(how)]
        if !device.isEmpty { args["device"] = .string(device) }
        try await ask(.assistant, "acknowledge", of: "assistant.told", args)
    }

    public func workspaceActivitySummary(leftAtMs: UInt64? = nil, backAtMs: UInt64? = nil) async throws -> WorkspaceActivitySummary {
        var args: [String: JSON] = [:]
        if let leftAtMs { args["leftAtMs"] = .number(Double(leftAtMs)) }
        if let backAtMs { args["backAtMs"] = .number(Double(backAtMs)) }
        return try await ask(.activity, "summary", of: "workspace.activity", args, as: WorkspaceActivitySummary.self)
    }

    public func toldSinceLeft(leftAtMs: UInt64? = nil, backAtMs: UInt64? = nil) async throws -> ToldSince? {
        let s = try await workspaceActivitySummary(leftAtMs: leftAtMs, backAtMs: backAtMs)
        guard let att = s.attention, s.away || s.leftAtMs != nil || s.backAtMs != nil else { return nil }
        let dateFrom: (Double) -> Date = { Date(timeIntervalSince1970: $0 / 1000) }
        guard let leftDate = s.leftAtMs.map({ dateFrom(Double($0)) })
            ?? (s.resumeAtMs.flatMap { $0 > 0 ? dateFrom(Double($0)) : nil })
            ?? (att.waits + att.didAlone + att.cameIn).map(\.at).filter({ $0.timeIntervalSince1970 > 0 }).min()
            ?? s.backAtMs.map({ dateFrom(Double($0)) }) else { return nil }
        return ToldSince(left: leftDate, back: s.backAtMs.map { dateFrom(Double($0)) }, waits: att.waits, didAlone: att.didAlone, cameIn: att.cameIn, attention: att)
    }

    public func registerAddress(token: Data, service: String, app: String, p256dh: String, auth: String) async throws {
        try await ask(.assistant, "register", of: "assistant.push-addresses", [
            "token": .string(token.map { String(format: "%02x", $0) }.joined()), "environment": .string(service),
            "topic": .string(app), "key": .object(["p256dh": .string(p256dh), "auth": .string(auth)]),
        ])
    }

    public func unregisterAddress() async throws { try await ask(.assistant, "unregister", of: "assistant.push-addresses") }

    public func leaveForgettingAddress() {
        leave(asking: (script: "return globalThis.__tiloLive.person(given, provider, resource, action, argument, hidden)",
                       arguments: ["given": pass, "provider": PersonProvider.assistant.rawValue, "resource": "assistant.push-addresses",
                                   "action": "unregister", "argument": [String: Any](), "hidden": NSNull()]))
    }
}
