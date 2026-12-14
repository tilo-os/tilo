#if os(macOS)
import AssistantCore
import Foundation

package enum MacWindowReading: Equatable, Sendable {
    case ready(WindowContext, partial: Bool)
    case protected, permission, unavailable, empty, timedOut

    package var context: WindowContext? {
        if case .ready(let context, _) = self { return context }
        return nil
    }
}

/// Keep value reads separate from structural attributes. In particular, never
/// request AXValue, AXSelectedText or descendants of a secure or hidden control.
struct WindowElement {
    let role: String
    var subrole = ""
    var label = ""
    var detail = ""
    var identifier = ""
    var bounds: CGRect?
    var hidden = false
    var protected = false
    var selected = false

    var skip: Bool {
        guard !hidden, !protected, !role.isEmpty else { return true }
        if ["AXMenuBar", "AXScrollBar", "AXMenu", "AXMenuItem", "AXGrowArea", "AXToolbar"].contains(role) { return true }
        if ["AXCloseButton", "AXZoomButton", "AXMinimizeButton", "AXFullScreenButton"].contains(subrole) { return true }
        if role == "AXSecureTextField" || subrole == "AXSecureTextField" { return true }
        let hint = (role + " " + subrole + " " + identifier + " " + label + " " + detail).lowercased()
        return ["password", "passwort", "passcode", "one-time-code", "one-time password", "security code",
                "verification code", "sicherheitscode", "bestätigungscode", "passphrase", "credit card",
                "card number", "secret key", "api key", "api_key", "recovery phrase"].contains(where: hint.contains)
    }

    var caption: String {
        switch role {
        case "AXStaticText": "Text"
        case "AXTextField": "Field"
        case "AXTextArea": "Editor"
        case "AXPopUpButton": "Menu"
        case "AXRadioButton": "Option"
        case "AXCheckBox": "Checkbox"
        case "AXWebArea": "Page"
        default: role.hasPrefix("AX") ? String(role.dropFirst(2)) : role
        }
    }
}

protocol WindowTreeSource {
    associatedtype Node: Hashable
    func info(_ node: Node) -> WindowElement?
    func values(_ node: Node, of element: WindowElement) -> [String]
    func children(_ node: Node, limit: Int) -> [Node]
}

/// A bounded, cycle-safe traversal of the chosen AX window. No system-wide
/// focused-element lookup and no reading the application's other windows.
enum WindowOutline {
    static func read<Source: WindowTreeSource>(window: CaptureWindow, source: Source, root: Source.Node,
                                              until deadline: ContinuousClock.Instant) -> MacWindowReading {
        guard !window.protected else { return .protected }
        let maxNodes = window.primary ? 512 : 256
        let maxBytes = window.primary ? 6_000 : 2_500
        var seen = Set<Source.Node>()
        var queue: [(Source.Node, Int)] = [(root, 0)]
        var lines: [String] = []
        var used = 0, partial = false
        while let (node, depth) = queue.popLast() {
            if Task.isCancelled { return .unavailable }
            if ContinuousClock.now >= deadline || seen.count >= maxNodes { partial = true; break }
            guard seen.insert(node).inserted, let info = source.info(node), !info.skip else { continue }
            if let frame = info.bounds, !frame.intersects(window.frame) { continue }
            if depth > 0, let bounds = info.bounds, window.containsContent(bounds) {
                let text = words(of: info, values: source.values(node, of: info), primary: window.primary)
                if !text.isEmpty {
                    let indent = String(repeating: "  ", count: min(depth - 1, 6))
                    let line = indent + (info.selected ? "Selected " : "") + info.caption + " · " + text
                    if lines.last != line {
                        let space = maxBytes - used
                        if line.utf8.count > space {
                            if space > 80 {
                                var bytes = line.utf8.prefix(space - 3)
                                while String(validating: bytes, as: UTF8.self) == nil { bytes = bytes.dropLast() }
                                lines.append(String(decoding: bytes, as: UTF8.self) + "…")
                            }
                            partial = true
                            break
                        }
                        lines.append(line)
                        used += line.utf8.count + 1
                    }
                }
            }
            if depth >= 28 { partial = true; continue }
            if ["AXStaticText", "AXTextArea", "AXTextField", "AXButton", "AXCheckBox", "AXRadioButton"].contains(info.role) {
                continue
            }
            if Task.isCancelled || ContinuousClock.now >= deadline { partial = true; break }
            let limit = min(96, maxNodes - seen.count)
            guard limit > 0 else { partial = true; break }
            let children = source.children(node, limit: limit + 1)
            if children.count > limit { partial = true }
            for child in children.prefix(limit).reversed() { queue.append((child, depth + 1)) }
        }
        guard !lines.isEmpty else { return partial ? .timedOut : .empty }
        let context = WindowContext(application: safe(window.application, limit: 72) ?? "App",
                                    title: safe(window.title, limit: 140) ?? "",
                                    outline: lines.joined(separator: "\n"), primary: window.primary)
        return .ready(context, partial: partial)
    }

    private static func words(of info: WindowElement, values: [String], primary: Bool) -> String {
        var unique: [String] = []
        let limit = info.role == "AXTextArea" ? (primary ? 2_200 : 900) : (primary ? 720 : 360)
        for word in [info.label, info.detail] + values {
            guard let text = safe(word, limit: limit), !unique.contains(text) else { continue }
            unique.append(text)
        }
        return unique.joined(separator: " · ")
    }

    /// Apply the same rules as the other Mac collectors, and drop URL credentials,
    /// fragments and query strings before a captured line can reach a draft.
    static func safe(_ raw: String, limit: Int) -> String? {
        guard !raw.isEmpty else { return nil }
        let bounded = String(raw.prefix(4_096)).filter { !$0.unicodeScalars.contains(where: \.properties.isBidiControl) }
        let text = bounded.split(whereSeparator: \.isWhitespace).map { part -> String in
            let word = String(part)
            guard let scheme = word.range(of: "https://", options: .caseInsensitive) ??
                    word.range(of: "http://", options: .caseInsensitive) else { return word }
            guard let url = MacContextScrubber.sanitizeURL(String(word[scheme.lowerBound...])) else { return "[link]" }
            return url.domain + url.path
        }.joined(separator: " ")
        guard !MacContextScrubber.looksLikeOTPOrAuthAlert(text) else { return nil }
        return MacContextScrubber.cleanMessageSnippet(text, maxChars: limit)
    }
}
#endif
