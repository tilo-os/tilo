#if os(macOS)
import AppKit
import CoreGraphics
import Foundation

/// A snapshot of window identity and geometry, never a handle to an app's
/// focused element. CG, ScreenCaptureKit and AX use the same top-left origin.
package struct CaptureWindow: Identifiable, Equatable, Sendable {
    package let id: CGWindowID
    package let owner: pid_t
    package let application: String
    package private(set) var title: String
    package let bundle: String
    package let frame: CGRect
    package let primary: Bool
    var exposed: [CGRect]
    package let eligible: Bool
    package let sharing: Sharing
    private let browser: Bool
    package private(set) var confirmedWebWindow = false

    /// Without Screen Recording, Core Graphics filters the title and
    /// sharing state of other processes. Even an ordinary read-only window
    /// can report zero. Only Accessibility can supply text in this case.
    package enum Sharing: Equatable, Sendable {
        case available, textOnly, blocked

        package init(state: Int?, screenAccess: Bool) {
            guard screenAccess else { self = .textOnly; return }
            self = state == 1 || state == 2 ? .available : .blocked
        }
    }

    package init(id: CGWindowID, owner: pid_t, application: String, title: String, bundle: String = "",
                 frame: CGRect, primary: Bool, eligible: Bool = true, browser: Bool = false,
                 sharing: Sharing = .available) {
        self.id = id
        self.owner = owner
        self.application = application
        self.title = title.trimmingCharacters(in: .whitespacesAndNewlines)
        self.bundle = bundle
        self.frame = frame
        self.primary = primary
        self.sharing = sharing
        self.eligible = eligible && sharing != .blocked
        self.browser = browser
        exposed = [frame]
    }

    /// An editor can register for HTTP links too. This is a reason to ask
    /// about a window, never proof that it is private or safe to read.
    @MainActor package static func handlesWebLinks(_ app: NSRunningApplication) -> Bool? {
        guard let url = app.bundleURL, let bundle = Bundle(url: url),
              let identifier = bundle.bundleIdentifier, identifier == app.bundleIdentifier else { return nil }
        let types = bundle.object(forInfoDictionaryKey: "CFBundleURLTypes") as? [[String: Any]] ?? []
        return types.contains { type in
            let schemes = type["CFBundleURLSchemes"] as? [String] ?? []
            return schemes.contains { ["http", "https"].contains($0.lowercased()) }
        }
    }

    package static func privateTitle(_ title: String) -> Bool {
        let name = title.lowercased()
        return ["private browsing", "private window", "private mode", "private tab", "incognito", "inprivate",
                "privates fenster", "privater modus", "navigation privée", "navegación privada",
                "privat surfen", "privater tab", "mode privé", "finestra privata", "ventana privada", "incógnito"]
            .contains(where: name.contains)
    }

    private func belongs(to identifiers: [String]) -> Bool {
        let identifier = bundle.lowercased()
        return identifiers.contains { identifier == $0 || identifier.hasPrefix($0 + ".") }
    }

    private var alwaysProtected: Bool {
        sharing == .blocked || Self.privateTitle(title) || belongs(to: [
            "com.apple.passwords", "com.apple.keychainaccess", "com.apple.securityagent",
            "com.apple.coreauthui", "com.apple.security.keychain-circle-notification",
            "com.1password", "com.agilebits", "com.bitwarden", "com.dashlane",
            "org.keepassxc", "com.apple.loginwindow", "com.lastpass", "com.enpass",
            "me.proton.pass", "com.nordpass", "org.torproject.torbrowser"
        ])
    }

    private var mayBrowsePrivately: Bool {
        browser || belongs(to: [
            "com.apple.safari", "com.apple.safaritechnologypreview", "com.google.chrome",
            "org.mozilla.firefox", "org.chromium.chromium", "com.microsoft.edgemac",
            "com.brave.browser", "company.thebrowser.browser", "company.thebrowser.dia",
            "com.operasoftware.opera", "com.vivaldi.vivaldi"
        ])
    }

    package var protected: Bool { alwaysProtected || (mayBrowsePrivately && !confirmedWebWindow) }

    package var canConfirmRegularWindow: Bool {
        primary && eligible && !bundle.isEmpty && !alwaysProtected && mayBrowsePrivately && !confirmedWebWindow
    }

    /// One affirmative choice for this primary window only. There is no
    /// per-app preference, exception for neighbors or override for a denial.
    package func confirmingRegularWindow() -> Self? {
        guard canConfirmRegularWindow else { return nil }
        var copy = self
        copy.confirmedWebWindow = true
        return copy
    }

    func revalidated(for primary: Self) -> Self {
        guard primary.confirmedWebWindow, let confirmed = confirmingRegularWindow(),
              confirmed == primary else { return self }
        return confirmed
    }

    func withTitle(_ name: String) -> Self {
        var copy = self
        if !name.isEmpty { copy.title = name }
        return copy
    }

    func matches(_ other: Self) -> Bool {
        guard id == other.id, owner == other.owner, frame.isClose(to: other.frame),
              bundle.isEmpty || bundle == other.bundle else { return false }
        return title.isEmpty || title == other.title
    }

    /// Require the window behind a context chip to be the window that was
    /// available at capture. An app that moved, closed or changed tabs needs a fresh capture.
    @MainActor package static func visible(around primary: CaptureWindow, displays: [CGRect],
                                          nearby: Bool = true) -> [CaptureWindow] {
        let mine = ProcessInfo.processInfo.processIdentifier
        let options: CGWindowListOption = nearby ? [.optionOnScreenOnly, .excludeDesktopElements] : .optionIncludingWindow
        guard let rows = CGWindowListCopyWindowInfo(options, nearby ? kCGNullWindowID : primary.id)
                as? [[String: Any]] else { return [] }
        let screenAccess = CGPreflightScreenCaptureAccess()
        var apps: [pid_t: (app: NSRunningApplication, browser: Bool?)] = [:]
        let stack = rows.compactMap { row -> Self? in
            guard let pid = row[kCGWindowOwnerPID as String] as? pid_t,
                  let id = row[kCGWindowNumber as String] as? CGWindowID,
                  nearby || (id == primary.id && row[kCGWindowIsOnscreen as String] as? Bool == true),
                  let layer = row[kCGWindowLayer as String] as? Int, layer >= 0,
                  (pid != mine || layer == 0),
                  (row[kCGWindowAlpha as String] as? Double ?? 1) > 0,
                  let bounds = row[kCGWindowBounds as String] as? [String: Any],
                  let frame = CGRect(dictionaryRepresentation: bounds as CFDictionary),
                  !frame.isEmpty, !frame.isInfinite else { return nil }
            if apps[pid] == nil, let app = NSRunningApplication(processIdentifier: pid) {
                apps[pid] = (app, handlesWebLinks(app))
            }
            let app = apps[pid]?.app
            // Other floating panels and Tilo's own regular window can obscure
            // a neighbor. Only the transient capture overlay is ignored.
            let eligible = pid != mine && layer == 0 && app?.activationPolicy == .regular && app?.isTerminated == false &&
                app?.isHidden == false && app?.bundleIdentifier != "so.tilo.assistant" && apps[pid]?.browser != nil
            return Self(id: id, owner: pid, application: app?.localizedName ?? "App",
                        title: row[kCGWindowName as String] as? String ?? "", bundle: app?.bundleIdentifier ?? "",
                        frame: frame, primary: primary.id == id, eligible: eligible, browser: apps[pid]?.browser ?? true,
                        sharing: Sharing(state: row[kCGWindowSharingState as String] as? Int, screenAccess: screenAccess))
                .revalidated(for: primary)
        }
        if !nearby {
            return stack.filter { primary.matches($0) && $0.eligible }
        }
        let screens = displays.isEmpty ? NSScreen.screens.compactMap { screen -> CGRect? in
            guard let id = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? CGDirectDisplayID
                else { return nil }
            return CGDisplayBounds(id)
        } : displays
        return select(around: primary, stack: stack, displays: screens)
    }

    /// The stack is front to back. Subtract earlier windows, including windows
    /// ineligible for sharing, before measuring how much of a neighbor is visible.
    static func select(around primary: CaptureWindow, stack: [CaptureWindow], displays: [CGRect]) -> [CaptureWindow] {
        guard let anchor = stack.first(where: { primary.matches($0) }), anchor.eligible else { return [] }
        if anchor.protected { return [anchor] }
        var blockers: [CGRect] = []
        var neighbors: [(window: CaptureWindow, area: CGFloat)] = []
        for var row in stack.prefix(192) {
            defer { blockers.append(row.frame) }
            guard row.eligible, !row.protected, row.id != primary.id,
                  row.frame.width >= 160, row.frame.height >= 96 else { continue }
            var parts = displays.map { row.frame.intersection($0) }.filter { !$0.isEmpty }
            for other in blockers where other.intersects(row.frame) {
                parts = parts.flatMap { $0.subtracting(other) }
                if parts.isEmpty || parts.count > 64 { break }
            }
            guard !parts.isEmpty, parts.count <= 64 else { continue }
            let area = parts.reduce(0) { $0 + $1.area }
            guard area >= max(160 * 96, row.frame.area * 0.18) else { continue }
            row.exposed = parts
            neighbors.append((row, area))
        }

        // Two documents in one app are useful too, but give each visible app
        // a turn first. Stable ordering keeps a selection attached to its window.
        var seen: Set<pid_t> = [primary.owner]
        var picks: [CaptureWindow] = [], more: [CaptureWindow] = []
        for (window, _) in neighbors.sorted(by: { $0.area > $1.area }) {
            if seen.insert(window.owner).inserted { picks.append(window) }
            else { more.append(window) }
        }
        return [anchor] + (picks + more).prefix(3)
    }

    /// Accessibility can return controls scrolled out of view. Never include a
    /// control because its parent happens to be visible. Neighbors are stricter
    /// since the person only chose to share their exposed content.
    func containsContent(_ bounds: CGRect) -> Bool {
        guard !bounds.isEmpty, !bounds.isInfinite else { return false }
        let visible = bounds.intersection(frame)
        guard !visible.isEmpty else { return false }
        if primary { return true }
        let area = exposed.reduce(0) { $0 + $1.intersection(visible).area }
        return area >= bounds.area * 0.95
    }
}

extension CGRect {
    var area: CGFloat { isEmpty || isInfinite ? 0 : width * height }

    func isClose(to other: CGRect) -> Bool {
        abs(minX - other.minX) <= 2 && abs(minY - other.minY) <= 2 &&
            abs(width - other.width) <= 2 && abs(height - other.height) <= 2
    }

    func subtracting(_ other: CGRect) -> [CGRect] {
        let cut = intersection(other)
        guard !cut.isEmpty else { return [self] }
        return [
            CGRect(x: minX, y: minY, width: width, height: cut.minY - minY),
            CGRect(x: minX, y: cut.maxY, width: width, height: maxY - cut.maxY),
            CGRect(x: minX, y: cut.minY, width: cut.minX - minX, height: cut.height),
            CGRect(x: cut.maxX, y: cut.minY, width: maxX - cut.maxX, height: cut.height),
        ].filter { !$0.isEmpty }
    }
}
#endif
