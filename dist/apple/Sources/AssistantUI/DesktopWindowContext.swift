#if os(macOS)
import AppKit
import AssistantCore
import AssistantMacContext
import Observation

/// Owns the text belonging to exactly one pending screenshot. Only the user's
/// scope preference persists. Each capture starts with an empty set of readings.
@MainActor @Observable
package final class DesktopWindowContext {
    package enum Mode: String, CaseIterable {
        case image, window, nearby
        var title: String {
            switch self {
            case .image: "Image only"
            case .window: "This window"
            case .nearby: "Nearby apps"
            }
        }
    }

    private static let key = "AssistantWindowTextScope"
    package private(set) var mode: Mode = .image
    private(set) var sources: [CaptureWindow] = []
    private(set) var readings: [CGWindowID: MacWindowReading] = [:]
    private(set) var excluded = Set<CGWindowID>()
    private(set) var reading = Set<CGWindowID>()
    private(set) var needsAccess = false
    private(set) var requestedAccess = false
    @ObservationIgnored private var capture: WindowSnapshot?
    @ObservationIgnored private var tasks: [CGWindowID: Task<Void, Never>] = [:]
    @ObservationIgnored private var save: (Mode) -> Void = { _ in }
    @ObservationIgnored var trusted: @MainActor () -> Bool = { MacWindowReader.allowed }
    @ObservationIgnored var request: @MainActor () -> Void = MacWindowReader.requestAccess
    @ObservationIgnored var read: @Sendable (CaptureWindow) async -> MacWindowReading = MacWindowReader.read
    @ObservationIgnored var visible: @MainActor (WindowSnapshot) -> [CaptureWindow] = { image in
        guard let anchor = image.sources.first, anchor.primary else { return [] }
        return CaptureWindow.visible(around: anchor, displays: image.displays)
    }

    func restore(from preferences: UserDefaults) {
        mode = preferences.string(forKey: Self.key).flatMap(Mode.init(rawValue:)) ?? .image
        save = { mode in preferences.set(mode.rawValue, forKey: Self.key) }
    }

    var selected: [WindowContext] {
        sources.compactMap { window in
            guard !excluded.contains(window.id) else { return nil }
            return readings[window.id]?.context
        }
    }

    var pending: Bool { !reading.isEmpty }
    var summary: String {
        if pending { return "Reading window text…" }
        if needsAccess { return "Accessibility is off" }
        let count = selected.count
        if count == 0 { return "Screenshot only" }
        if count == 1 { return selected.first?.primary == true ? "Image and text" : "Text from 1 other window" }
        return "Text from \(count) windows"
    }

    func caption(for pictured: String) -> String {
        let windows = selected
        let others = windows.filter { !$0.primary }.map(\.application)
        guard !pending, !others.isEmpty else { return "\(pictured)  ·  \(summary)" }
        let apps = others.joined(separator: ", ")
        if !windows.contains(where: \.primary) { return "\(pictured)  ·  Text from \(apps)" }
        if others.allSatisfy({ $0 == pictured }) { return "\(pictured)  ·  \(summary)" }
        return "\(pictured)  ·  Also using \(apps)"
    }

    func choose(_ next: Mode) {
        guard next != mode else { return }
        mode = next
        save(next)
        refresh()
    }

    func attach(_ image: WindowSnapshot) {
        clear()
        capture = image
        refresh()
    }

    func takeSelection() -> [WindowContext] {
        defer { clear() }
        guard !selected.isEmpty, trusted() else { return [] }
        return selected
    }

    func clear() {
        cancel()
        capture = nil
        sources = []
        readings = [:]
        excluded = []
        needsAccess = false
    }

    private func cancel() {
        for job in tasks.values { job.cancel() }
        tasks.removeAll()
        reading = []
    }

    func refresh() {
        cancel()
        readings = [:]
        sources = []
        needsAccess = false
        guard mode != .image, let capture else { return }
        if capture.sources.first?.protected == true {
            sources = Array(capture.sources.prefix(1))
            if let id = sources.first?.id { readings[id] = .protected }
            return
        }
        guard trusted() else { needsAccess = true; return }
        let candidates = mode == .nearby ? capture.sources : capture.sources.filter(\.primary)
        sources = candidates
        let now = visible(capture)
        for window in sources where !excluded.contains(window.id) { start(window, visible: now) }
    }

    func allow() {
        guard !trusted() else { refresh(); return }
        if requestedAccess, let settings = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(settings)
        } else {
            requestedAccess = true
            request()
        }
        if trusted() { refresh() }
    }

    func toggle(_ window: CaptureWindow) {
        guard sources.contains(window), let capture else { return }
        if excluded.remove(window.id) != nil {
            start(window, visible: visible(capture))
        } else {
            excluded.insert(window.id)
            tasks.removeValue(forKey: window.id)?.cancel()
            reading.remove(window.id)
            readings.removeValue(forKey: window.id)
        }
    }

    private func start(_ window: CaptureWindow, visible current: [CaptureWindow]) {
        guard trusted() else { needsAccess = true; return }
        // Verify geometry and occlusion on both sides of each AX walk. A window
        // switched to another tab or newly hidden under another app is dropped.
        guard current.contains(window) else { readings[window.id] = .unavailable; return }
        reading.insert(window.id)
        tasks[window.id] = Task { [weak self, read] in
            guard !Task.isCancelled else { return }
            let result = await read(window)
            guard !Task.isCancelled, let self, let capture = self.capture else { return }
            self.tasks[window.id] = nil
            self.reading.remove(window.id)
            guard self.trusted(), result != .permission else {
                self.cancel()
                self.readings = [:]
                self.needsAccess = true
                return
            }
            self.readings[window.id] = self.visible(capture).contains(window) ? result : .unavailable
        }
    }

    /// The offscreen renderer supplies its own finished readings without asking
    /// the desktop for access or touching the app's preferences.
    package func showExample(_ samples: [(CaptureWindow, MacWindowReading)], mode: Mode, needsAccess: Bool = false) {
        clear()
        self.mode = mode
        self.needsAccess = needsAccess
        sources = samples.map(\.0)
        readings = Dictionary(uniqueKeysWithValues: samples.map { ($0.0.id, $0.1) })
    }

    isolated deinit { cancel() }
}
#endif
