#if os(macOS)
import AppKit
import AssistantUI
import Foundation
import SwiftUI

/// Window-relative boxes measured from the roster design's three 1440 × 900 windows with
/// getBoundingClientRect(), using each .win as the origin. The reference's tools/lib.mjs
/// selects Chromium headless shell 1248 on macOS at scale 2. Its light and dark boxes agree.
/// The probes below read the actual SwiftUI views that the shot renderer paints.
@MainActor
final class RosterLayoutCheck {
    private var measured: [String: CGRect] = [:]
    private var contents: [Element] = []

    func observing(_ view: AnyView) -> some View {
        view.observingRosterBounds { [self] name, rect in measured[name] = rect }
    }

    /// Read only the scene's own offscreen host, in VoiceOver order. SwiftUI's accessibility
    /// elements answer the AppKit selectors even when they do not declare the formal protocol.
    func readContents(_ host: NSView) {
        NSApp.accessibilitySetValue(true as NSNumber, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
        guard let window = host.window else { return }
        func visit(_ node: NSObject, depth: Int) {
            guard depth < 60 else { return }
            func value(_ key: String) -> Any? {
                node.responds(to: Selector(key)) ? node.value(forKey: key) : nil
            }
            func words(_ key: String) -> String? {
                let raw = value(key)
                let text = (raw as? String) ?? (raw as? NSAttributedString)?.string
                return text?.isEmpty == false ? text : nil
            }
            let role = words("accessibilityRole")
            let label = words("accessibilityLabel")
            let title = words("accessibilityTitle")
            let help = words("accessibilityHelp")
            let secure = words("accessibilitySubrole") == NSAccessibility.Subrole.secureTextField.rawValue
            let text = secure ? nil : words("accessibilityValue")
            if label != nil || title != nil || text != nil || help != nil {
                let screen = (value("accessibilityFrame") as? NSValue)?.rectValue
                let bounds = screen.map { rect -> Bounds in
                    let local = host.convert(window.convertFromScreen(rect), from: nil)
                    return Bounds(local.minX, host.isFlipped ? local.minY : host.bounds.height - local.maxY,
                                  local.width, local.height)
                }
                contents.append(Element(role: role, label: label, title: title, value: text, help: help, frame: bounds))
            }
            if !secure, let children = value("accessibilityChildren") as? [NSObject] {
                for child in children { visit(child, depth: depth + 1) }
            }
        }
        contents.removeAll()
        visit(host, depth: 0)
    }

    private struct Element: Encodable {
        var role, label, title, value, help: String?
        var frame: Bounds?
    }

    private struct Bounds: Encodable {
        var x, y, width, height: CGFloat

        init(_ x: CGFloat, _ y: CGFloat, _ width: CGFloat, _ height: CGFloat) {
            self.x = x
            self.y = y
            self.width = width
            self.height = height
        }

        init(_ rect: CGRect) {
            self.init(rect.minX, rect.minY, rect.width, rect.height)
        }

        func difference(from other: Bounds) -> CGFloat {
            max(abs(x - other.x), abs(y - other.y), abs(width - other.width), abs(height - other.height))
        }
    }

    private struct Measurement: Encodable {
        var expected: Bounds
        var actual: Bounds?
        var maximumDifference: CGFloat?
        var passed: Bool
    }

    private struct Report: Encodable {
        var window: String
        var tolerancePoints: CGFloat
        var landmarks: [String: Measurement]
        var accessibility: [Element]
        var requiredText: [String: Bool]
        var excludedText: [String: Bool]
    }

    private func expected(in window: String) throws -> (bounds: [String: Bounds], text: [String], excluded: [String]) {
        let review = "2 ready for review"
        let text, excluded: [String]
        var bounds: [String: Bounds] = [
            "sidebar.main": Bounds(8, 54, 283, 69),
            "sidebar.agent.0": Bounds(8, 165, 283, 69),
            "header.badge": Bounds(328, 11.5, 28, 28),
            "composer.send": Bounds(1028, 826, 28, 28),
            "composer.field": Bounds(328, 816, 740, 48),
        ]
        switch window {
        case "w1":
            text = ["Dima at Juniper reached out.", "Maya Okonkwo, maya@northlight.example", "October metrics.sheet",
                    "Remind: call Jonas", review, "Terminal · harbor-app"]
            excluded = []
            bounds["transcript.actions"] = Bounds(722.96875, 291, 205.234375, 28)
            bounds["card.mail"] = Bounds(328, 408, 548, 196)
            bounds["transcript.review"] = Bounds(328, 774, 548, 32)
            bounds["panel.dock"] = Bounds(1097, 708, 343, 192)
        case "w2":
            text = ["Writing section 2 of 4.", "as the reason they", "You decide, and tell me why", "metrics.harbor.example",
                    "Get it from Bitwarden", "alder-contract.pdf", "Assistant pulled 14 numbers from October metrics"]
            excluded = [review]
            bounds["composer.field"] = Bounds(328, 772, 740, 92)
            bounds["transcript.workerTip"] = Bounds(674.90625, 117, 193.078125, 24)
            bounds["card.writer"] = Bounds(328, 254, 740, 265)
            bounds["transcript.question"] = Bounds(328, 527, 556.71875, 72)
            bounds["card.secret"] = Bounds(328, 663, 548, 99)
            bounds["panel.todo"] = Bounds(1109, 174, 319, 121)
        case "w3":
            text = ["is it only Safari?", "Fix: keep the session on Safari", "212 tests passed",
                    "Running the full tests on build 4813", "Runs on the cloud machine", "Claude Opus 5.5", "session-drop.md"]
            excluded = [review]
            bounds["transcript.job"] = Bounds(520, 90, 548, 51)
            bounds["card.pull"] = Bounds(328, 404, 548, 115)
            bounds["panel.terminal"] = Bounds(1115, 114, 307, 118)
            bounds["panel.todo"] = Bounds(1109, 442, 319, 126)
        default:
            throw CheckError("Unknown roster window \(window)")
        }
        return (bounds, text, excluded)
    }

    func verify(_ window: String, report file: URL) throws {
        // Chromium's fractional CSS line boxes and SwiftUI's display-scale rounding can differ.
        let tolerance: CGFloat = 0.125
        let reference = try expected(in: window)
        let results = reference.bounds.map { name, expected in
            let actual = measured[name].map(Bounds.init)
            let error = actual.map { $0.difference(from: expected) }
            return (name, Measurement(expected: expected, actual: actual, maximumDifference: error,
                                      passed: error.map { $0 <= tolerance } ?? false))
        }
        let strings = contents.flatMap { [$0.label, $0.title, $0.value, $0.help].compactMap { $0 } }
        func contains(_ phrase: String) -> Bool { strings.contains { $0.contains(phrase) } }
        let required = Dictionary(uniqueKeysWithValues: reference.text.map { ($0, contains($0)) })
        let excluded = Dictionary(uniqueKeysWithValues: reference.excluded.map { ($0, !contains($0)) })
        let report = Report(window: window, tolerancePoints: tolerance, landmarks: Dictionary(uniqueKeysWithValues: results),
                            accessibility: contents, requiredText: required, excludedText: excluded)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
        try encoder.encode(report).write(to: file, options: .atomic)
        var failures = results.compactMap { name, result -> String? in
            guard !result.passed else { return nil }
            let difference = result.maximumDifference.map { String(format: "%.2f pt", $0) } ?? "missing"
            return "\(name) (\(difference))"
        }.sorted()
        guard !contents.isEmpty else {
            throw CheckError("\(window) has no accessibility content in its offscreen window. See \(file.path)")
        }
        failures += required.filter { !$0.value }.keys.sorted().map { "missing text ‘\($0)’" }
        failures += excluded.filter { !$0.value }.keys.sorted().map { "unexpected text ‘\($0)’" }
        guard failures.isEmpty else {
            throw CheckError("\(window) differs: \(failures.joined(separator: ", ")). See \(file.path)")
        }
    }

    private struct CheckError: LocalizedError, CustomStringConvertible {
        let description: String
        init(_ message: String) { description = message }
        var errorDescription: String? { description }
    }
}
#endif
