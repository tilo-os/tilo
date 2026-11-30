import Foundation

public enum DayOrigin: String, Sendable, Equatable, Codable { case device, person, agent }

public enum DayIntro: Sendable, Equatable, Decodable {
    case notStarted, going(sinceMs: Int64), paused(atMs: Int64, reoffered: Bool), done(atMs: Int64), unknown
    private enum CodingKeys: String, CodingKey { case state, sinceMs, atMs, reoffered }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self = switch try c.decodeIfPresent(String.self, forKey: .state) {
        case "not-started": .notStarted; case "going": .going(sinceMs: try c.value(.sinceMs, or: 0))
        case "paused": .paused(atMs: try c.value(.atMs, or: 0), reoffered: try c.value(.reoffered, or: false))
        case "done": .done(atMs: try c.value(.atMs, or: 0)); default: .unknown
        }
    }
    init(_ value: JSON?) { self = value.flatMap { try? $0.decode(Self.self) } ?? .unknown }
}

public struct DayWindow: Sendable, Equatable, Identifiable, Decodable {
    public let id, label, by: String; public let startMinute, endMinute: Int; public let weekdays: UInt8; public let atMs: Int64
    public init(id: String, label: String, startMinute: Int, endMinute: Int, weekdays: UInt8 = 0, by: String = "", atMs: Int64 = 0) {
        self.id = id; self.label = label; self.startMinute = startMinute; self.endMinute = endMinute; self.weekdays = weekdays; self.by = by; self.atMs = atMs
    }
    private enum CodingKeys: String, CodingKey { case id, label, startMinute, endMinute, weekdays, by, atMs }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id); label = try c.value(.label, or: "")
        startMinute = try c.value(.startMinute, or: 0); endMinute = try c.value(.endMinute, or: 0)
        weekdays = UInt8(clamping: max(0, try c.value(.weekdays, or: Int(0)))) & 0b0111_1111
        by = try c.value(.by, or: ""); atMs = try c.value(.atMs, or: 0)
    }
}

public struct PersonDay: Sendable, Equatable, Decodable {
    public let zone: String; public let zoneBy: DayOrigin; public let workdays: UInt8
    public let starts, ends: Int?; public let quiet, focus: [DayWindow]; public let intro: DayIntro
    public init(zone: String = "", zoneBy: DayOrigin = .device, workdays: UInt8 = 0, starts: Int? = nil, ends: Int? = nil,
                quiet: [DayWindow] = [], focus: [DayWindow] = [], intro: DayIntro = .notStarted) {
        self.zone = zone; self.zoneBy = zoneBy; self.workdays = workdays & 0b0111_1111; self.starts = starts; self.ends = ends; self.quiet = quiet; self.focus = focus; self.intro = intro
    }
    private enum CodingKeys: String, CodingKey { case zone, zoneBy, workdays, starts, ends, quiet, focus, intro }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        guard !c.allKeys.isEmpty else { throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "PersonDay payload has no recognized fields")) }
        zone = try c.value(.zone, or: ""); zoneBy = (try c.decodeIfPresent(String.self, forKey: .zoneBy)).flatMap(DayOrigin.init(rawValue:)) ?? .device
        workdays = UInt8(clamping: max(0, try c.value(.workdays, or: Int(0)))) & 0b0111_1111
        starts = try c.decodeIfPresent(Int.self, forKey: .starts); ends = try c.decodeIfPresent(Int.self, forKey: .ends)
        quiet = try c.value(.quiet, or: []); focus = try c.value(.focus, or: []); intro = try c.value(.intro, or: .unknown)
    }
}

extension TiloEngine {
    private func askDay(_ action: String, _ args: [String: JSON] = [:]) async throws -> PersonDay { try await ask(.assistant, action, of: "assistant.day", args, as: PersonDay.self) }
    public func personDay() async throws -> PersonDay { try await askDay("read") }
    @discardableResult public func setPersonDayZone(_ zone: String, origin: DayOrigin = .device) async throws -> PersonDay { try await askDay("set-zone", ["zone": .string(zone), "origin": .string(origin.rawValue)]) }
    @discardableResult public func startPersonDayIntro() async throws -> PersonDay { try await askDay("start-intro") }
    @discardableResult public func pausePersonDayIntro() async throws -> PersonDay { try await askDay("pause-intro") }
    @discardableResult public func finishPersonDayIntro() async throws -> PersonDay { try await askDay("finish-intro") }
    @discardableResult public func setPersonDayHours(workdays: UInt8, starts: Int?, ends: Int?) async throws -> PersonDay {
        var args: [String: JSON] = ["workdays": .number(Double(workdays & 0b0111_1111))]
        if let starts, let ends { args["starts"] = .number(Double(starts)); args["ends"] = .number(Double(ends)) }
        return try await askDay("set-hours", args)
    }
    @discardableResult public func addPersonDayWindow(kind: String, label: String, startMinute: Int, endMinute: Int, weekdays: UInt8 = 0) async throws -> PersonDay {
        try await askDay("add-window", ["kind": .string(kind), "label": .string(label), "startMinute": .number(Double(startMinute)), "endMinute": .number(Double(endMinute)), "weekdays": .number(Double(weekdays & 0b0111_1111))])
    }
    @discardableResult public func removePersonDayWindow(kind: String, id: String) async throws -> PersonDay {
        try await askDay("remove-window", ["kind": .string(kind), "id": .string(id)])
    }
}
