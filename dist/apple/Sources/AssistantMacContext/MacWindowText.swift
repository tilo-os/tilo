#if os(macOS)
import AssistantCore
import Foundation

package enum MacWindowReading: Equatable, Sendable {
    case ready(WindowContext, partial: Bool)
    /// Safe AX text may still be useful. Pixels from the same window would
    /// restore a protected control, credential or other redacted value.
    case redacted(WindowContext?)
    case protected, permission, unavailable, empty, timedOut

    package var context: WindowContext? {
        switch self {
        case .ready(let context, _): context
        case .redacted(let context): context
        default: nil
        }
    }

    package var blocksImage: Bool {
        switch self {
        case .protected, .redacted: true
        default: false
        }
    }
}

/// Keep value reads separate from structural attributes. Never request values,
/// selections or descendants of a secure or hidden control.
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
    var focused = false
    var invalid = false

    var sensitive: Bool {
        if protected || role == "AXSecureTextField" || subrole == "AXSecureTextField" { return true }
        let hint = (role + " " + subrole + " " + identifier + " " + label + " " + detail).lowercased()
        return ["password", "passwort", "passcode", "one-time-code", "one-time password", "security code",
                "verification code", "sicherheitscode", "bestätigungscode", "passphrase", "credit card",
                "card number", "secret key", "api key", "api_key", "recovery phrase"].contains(where: hint.contains)
    }

    var skip: Bool {
        if hidden || role.isEmpty || sensitive { return true }
        if ["AXMenuBar", "AXScrollBar", "AXMenu", "AXMenuItem", "AXGrowArea", "AXToolbar"].contains(role) { return true }
        return ["AXCloseButton", "AXZoomButton", "AXMinimizeButton", "AXFullScreenButton"].contains(subrole)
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

    var visual: Bool { ["AXImage", "AXCanvas", "AXDrawingArea", "AXGraphics", "AXMap"].contains(role) }

    var structural: Bool {
        ["AXTable", "AXList", "AXOutline", "AXRow", "AXColumn", "AXSheet", "AXDialog", "AXAlert"].contains(role)
    }
}

/// A single read of the visible text. The selected range is relative to its
/// first value, in AX's UTF-16 units. It is never a second copy of that value.
struct WindowContent {
    var values: [String]
    var selection: NSRange?
    var partial = false

    static func region(visible: NSRange, selected: NSRange?, limit: Int) -> (read: NSRange, selection: NSRange?) {
        let length = min(visible.length, limit)
        var start = visible.location
        guard let selected, selected.length > 0, selected.location >= visible.location,
              NSMaxRange(selected) <= NSMaxRange(visible) else {
            return (NSRange(location: start, length: length), nil)
        }
        let lead = max(0, length - selected.length) / 2
        start = max(start, min(NSMaxRange(visible) - length, selected.location - lead))
        return (NSRange(location: start, length: length),
                NSRange(location: selected.location - start, length: min(length, selected.length)))
    }
}

protocol WindowTreeSource {
    associatedtype Node: Hashable
    func info(_ node: Node) -> WindowElement?
    func values(_ node: Node, of element: WindowElement) -> [String]
    func content(_ node: Node, of element: WindowElement) -> WindowContent
    func children(_ node: Node, limit: Int) -> [Node]
}

extension WindowTreeSource {
    func content(_ node: Node, of element: WindowElement) -> WindowContent {
        WindowContent(values: values(node, of: element))
    }
}

/// Walk only the matched window. Bound AX work as well as outgoing bytes.
/// Indentation represents the named or semantically significant ancestors,
/// independent of the anonymous layout wrappers used by any particular app.
package enum WindowOutline {
    static func read<Source: WindowTreeSource>(window: CaptureWindow, source: Source, root: Source.Node,
                                               until deadline: ContinuousClock.Instant) -> MacWindowReading {
        guard window.eligible, !window.protected else { return .protected }
        let maxNodes = window.primary ? 512 : 256
        let maxBytes = window.primary ? 6 * 1_024 : 2_500
        var seen = Set<Source.Node>()
        var queue: [(Source.Node, Int, Int)] = [(root, 0, 0)]
        var lines: [String] = []
        var used = 0, partial = false, redacted = false
        while let (node, depth, nesting) = queue.popLast() {
            if Task.isCancelled { return .unavailable }
            if ContinuousClock.now >= deadline || seen.count >= maxNodes { partial = true; break }
            guard seen.insert(node).inserted else { continue }
            guard let info = source.info(node) else { partial = true; continue }
            if info.hidden { continue }
            if let frame = info.bounds, !frame.intersects(window.frame) { continue }
            if depth == 0, CaptureWindow.privateTitle(info.label) { return .protected }
            if info.sensitive {
                if depth == 0 { return .protected }
                redacted = true
                continue
            }
            if info.skip { continue }
            var childNesting = nesting
            if depth > 0, let bounds = info.bounds, window.containsContent(bounds) {
                let content = source.content(node, of: info)
                partial = partial || content.partial
                let text = words(of: info, content: content, primary: window.primary,
                                 partial: &partial, redacted: &redacted)
                if !text.isEmpty || info.visual || info.structural || info.focused || info.invalid {
                    let indent = String(repeating: "  ", count: min(nesting, 8))
                    let status = (info.focused ? "Focused " : "") + (info.selected ? "Selected " : "")
                        + (info.invalid ? "Invalid " : "")
                    var line = indent + status + info.caption
                    if !text.isEmpty { line += " · " + text }
                    if info.visual || info.focused || info.invalid {
                        line += location(of: bounds, in: window.frame)
                    }
                    if lines.last != line {
                        let space = maxBytes - used
                        if line.utf8.count > space {
                            if space > 80 { lines.append(prefix(line, bytes: space - 3) + "…") }
                            partial = true
                            break
                        }
                        lines.append(line)
                        used += line.utf8.count + 1
                    }
                    childNesting += 1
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
            for child in children.prefix(limit).reversed() { queue.append((child, depth + 1, childNesting)) }
        }
        guard !Task.isCancelled else { return .unavailable }
        guard !lines.isEmpty else {
            if redacted { return .redacted(nil) }
            return partial ? .timedOut : .empty
        }
        partial = partial || redacted
        let context = WindowContext(application: safe(window.application, limit: 72) ?? "App",
                                    title: safe(window.title, limit: 140) ?? "",
                                    outline: lines.joined(separator: "\n"), primary: window.primary,
                                    partial: partial, pictured: false)
        return redacted ? .redacted(context) : .ready(context, partial: partial)
    }

    private static func location(of bounds: CGRect, in window: CGRect) -> String {
        let rect = bounds.intersection(window)
        guard !rect.isEmpty, !window.isEmpty else { return "" }
        let x = Int(((rect.minX - window.minX) / window.width * 100).rounded())
        let y = Int(((rect.minY - window.minY) / window.height * 100).rounded())
        let w = Int((rect.width / window.width * 100).rounded())
        let h = Int((rect.height / window.height * 100).rounded())
        return " [x \(x)%, y \(y)%, \(w)% × \(h)%]"
    }

    private static func words(of info: WindowElement, content: WindowContent, primary: Bool,
                              partial: inout Bool, redacted: inout Bool) -> String {
        var unique: [String] = []
        var seen = Set<String>()
        let limit = info.role == "AXTextArea" ? (primary ? 6 * 1_024 : 2_400) : (primary ? 720 : 360)
        // Values first so that a duplicate title cannot erase the selection.
        for (index, raw) in (content.values + [info.label, info.detail]).enumerated() {
            guard !raw.allSatisfy(\.isWhitespace) else { continue }
            guard let clean = sanitized(raw) else { redacted = true; continue }
            redacted = redacted || clean.sensitive
            partial = partial || clean.truncated || clean.text.utf8.count > limit
            guard seen.insert(clean.text).inserted else { continue }
            if index == 0, !content.values.isEmpty, let selection = content.selection,
               let match = match(selection, in: raw, sanitized: clean.text) {
                if clean.text.utf8.count + "⟦Selected text · ⟧".utf8.count > limit { partial = true }
                unique.append(marked(clean.text, range: match, limit: limit))
            } else {
                unique.append(prefix(clean.text, bytes: limit))
            }
        }
        return unique.joined(separator: " · ")
    }

    /// Sanitize the entire value first so a selection cannot split a
    /// credential. A changed value must still have an unambiguous match.
    private static func match(_ selection: NSRange, in raw: String, sanitized text: String) -> Range<String.Index>? {
        if text == raw { return Range(selection, in: text) }
        guard let original = Range(selection, in: raw),
              let selected = safe(String(raw[original]), limit: 24 * 1_024),
              let first = text.range(of: selected), text[first.upperBound...].range(of: selected) == nil
            else { return nil }
        return first
    }

    /// AX counts UTF-16 units. A multibyte selection at the end of a large
    /// viewport must also survive the separate UTF-8 presentation budget.
    private static func marked(_ text: String, range: Range<String.Index>, limit: Int) -> String {
        let marker = "⟦Selected text · "
        let capacity = limit - marker.utf8.count - "⟧".utf8.count
        let selected = prefix(String(text[range]), bytes: capacity)
        let available = capacity - selected.utf8.count
        let after = text[range.upperBound...]
        let before = text[..<range.lowerBound]
        let fits = before.utf8.count + after.utf8.count <= available
        let leading = fits ? before.utf8.count : min(before.utf8.count, available / 2)
        var bytes = before.utf8.suffix(leading)
        while String(validating: bytes, as: UTF8.self) == nil { bytes = bytes.dropFirst() }
        let start = String(decoding: bytes, as: UTF8.self)
        let end = prefix(String(after), bytes: available - bytes.count)
        return start + marker + selected + "⟧" + end
    }

    static func prefix(_ raw: String, bytes count: Int) -> String {
        guard raw.utf8.count > count else { return raw }
        var bytes = raw.utf8.prefix(count)
        while String(validating: bytes, as: UTF8.self) == nil { bytes = bytes.dropLast() }
        return String(decoding: bytes, as: UTF8.self)
    }

    private static let links = try! NSRegularExpression(pattern: #"(?i)https?://[^\s]+"#)

    static func safe(_ raw: String, limit: Int) -> String? {
        sanitized(raw).map { prefix($0.text, bytes: limit) }
    }

    /// Use the shared redaction rules before any truncation or line splitting.
    /// Keep code indentation, blank lines and paragraph boundaries intact.
    package static func sanitized(_ raw: String) -> (text: String, sensitive: Bool, truncated: Bool)? {
        guard !raw.isEmpty else { return nil }
        let bounded = prefix(raw, bytes: 24 * 1_024).filter {
            !$0.unicodeScalars.contains(where: \.properties.isBidiControl)
        }
        var text = MacContextScrubber.redactingSecrets(bounded)
        var sensitive = text.contains("[redacted]")
        for match in links.matches(in: text, range: NSRange(text.startIndex..., in: text)).reversed() {
            guard let range = Range(match.range, in: text) else { continue }
            let rawURL = String(text[range])
            let clean = MacContextScrubber.sanitizeURL(rawURL)
            if clean == nil || rawURL.contains(where: { "@?#".contains($0) }) { sensitive = true }
            text.replaceSubrange(range, with: clean.map { $0.domain + $0.path } ?? "[link]")
        }
        let normalized = text.replacingOccurrences(of: "\r\n", with: "\n")
            .replacingOccurrences(of: "\r", with: "\n")
        let flat = normalized.split(whereSeparator: \.isWhitespace).joined(separator: " ")
        guard !flat.isEmpty, !MacContextScrubber.looksLikeOTPOrAuthAlert(flat) else { return nil }
        return (normalized, sensitive, raw.utf8.count > 24 * 1_024)
    }
}
#endif
