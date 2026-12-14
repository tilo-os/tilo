import Foundation

public enum OpenTarget: Equatable, Sendable {
    case record(app: String, record: String, chat: Chat = .main), messageView(message: String, conversation: String, chat: Chat = .main), item(Item.ID, chat: Chat = .main), connectIMessage(token: String)
    public var liveReference: String? {
        switch self { case .record(let a, let r, _): "record:\(a):\(r)"; case .messageView(let m, let c, _): "view:\(m):\(c)"; case .item, .connectIMessage: nil }
    }
}

public enum OpenLink {
    public static let scheme = "tilo-assistant", primaryRecord = "@tilo:package-primary"

    public static func parse(_ url: URL, allowedHosts: Set<String> = []) -> OpenTarget? {
        guard let parts = URLComponents(url: url, resolvingAgainstBaseURL: false), let scheme = parts.scheme?.lowercased(), let host = parts.host?.lowercased() else { return nil }
        let isNative = scheme == Self.scheme && host == "open"
        let isUniversal = scheme == "https" && !host.isEmpty && (parts.path == "/open" || parts.path == "/open/v1" || parts.path.hasPrefix("/open/")) && (allowedHosts.isEmpty || allowedHosts.contains { $0.lowercased() == host })
        guard isNative || isUniversal else { return nil }
        let items = parts.queryItems ?? []
        func val(_ name: String) -> String? { let s = items.first { $0.name == name }?.value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""; return s.isEmpty ? nil : s }
        let chat: Chat = val("chat").flatMap { $0.hasPrefix("sub-agent:") ? .subAgent(SubAgent.ID(String($0.dropFirst(10)))) : nil } ?? .main
        if val("connect") == "imessage", let t = val("token"), isSafeToken(t) { return .connectIMessage(token: t) }
        if let app = val("app"), isValidAppID(app) { let r = val("record") ?? primaryRecord; return isSafeSegment(r) ? .record(app: app, record: r, chat: chat) : nil }
        if let m = val("view"), let c = val("conv"), isSafeSegment(m), isSafeSegment(c) { return .messageView(message: m, conversation: c, chat: chat) }
        if let ref = val("ref") {
            let s = ref.split(separator: ":", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
            if s.count == 3, s[0] == "record", isValidAppID(s[1]), isSafeSegment(s[2]) { return .record(app: s[1], record: s[2], chat: chat) }
            if s.count == 3, s[0] == "view", isSafeSegment(s[1]), isSafeSegment(s[2]) { return .messageView(message: s[1], conversation: s[2], chat: chat) }
        }
        if let item = val("item"), isSafeSegment(item) { return .item(Item.ID(item), chat: chat) }
        return nil
    }

    /// Apply the same app and record validation to an in-app reference as to
    /// a universal link. In particular a document name is never its address.
    public static func accepts(reference: String) -> Bool {
        var link = URLComponents()
        link.scheme = scheme
        link.host = "open"
        link.queryItems = [URLQueryItem(name: "ref", value: reference)]
        guard let url = link.url else { return false }
        return parse(url)?.liveReference == reference
    }

    public static func friendlyAppName(_ appID: String) -> String {
        (appID.split(separator: ".").last.map(String.init) ?? appID).split(separator: "-").map { $0.prefix(1).uppercased() + $0.dropFirst() }.joined(separator: " ")
    }

    public static func allowedHosts(info: [String: Any]?) -> Set<String> {
        var hosts: Set<String> = []
        if let site = info?["TiloSite"] as? String, let h = URL(string: site)?.host?.lowercased(), !h.isEmpty { hosts.insert(h) }
        for e in (info?["TiloPasskeySites"] as? [String]) ?? [] { if let h = e.split(separator: "?").first.map(String.init)?.lowercased(), !h.isEmpty { hosts.insert(h) } }
        return hosts
    }

    private static func isValidAppID(_ app: String) -> Bool { app.wholeMatch(of: /[a-z0-9]+(\.[a-z0-9][a-z0-9-]*)+/) != nil }
    private static func isSafeSegment(_ s: String) -> Bool { !s.isEmpty && s.count <= 256 && !s.contains(where: \.isNewline) }
    private static func isSafeToken(_ s: String) -> Bool { !s.isEmpty && s.count <= 128 && s.wholeMatch(of: /[A-Za-z0-9_-]+/) != nil }
}
