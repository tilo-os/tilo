#if os(macOS)
import AppKit
import AssistantMacContext
import CoreGraphics
import Foundation
import ScreenCaptureKit

/// Resolve the target while the person is still in the other app. Looking up the
/// application name and window number does not grant access to window contents.
struct WindowTarget: Equatable, Sendable {
    let owner: pid_t
    let number: CGWindowID
    let application: String
    var source: CaptureWindow?

    struct Candidate {
        let owner: pid_t
        let number: CGWindowID
        let layer: Int
        let alpha: Double
        let bounds: CGRect
        let title: String
        var sharingState: Int?

        func target(application: String, bundle: String, browser: Bool, screenAccess: Bool) -> WindowTarget {
            let source = CaptureWindow(id: number, owner: owner, application: application, title: title,
                                       bundle: bundle, frame: bounds, primary: true, browser: browser,
                                       sharing: .init(state: sharingState, screenAccess: screenAccess))
            return WindowTarget(owner: owner, number: number, application: application, source: source)
        }
    }

    /// The list is ordered front to back. Some apps publish narrow decoration windows
    /// above the document. Ignore a strip only if it lines up with a window behind it.
    static func select(owner: pid_t, from rows: [Candidate]) -> CGWindowID? {
        let windows = rows.filter {
            $0.owner == owner && $0.layer == 0 && $0.alpha > 0 && $0.bounds.width > 0 && $0.bounds.height > 0
        }
        for (index, window) in windows.enumerated() {
            let frame = window.bounds
            if frame.width < 100 && frame.height < 28 { continue }
            if window.title.isEmpty && windows.dropFirst(index + 1).contains(where: { behind in
                let base = behind.bounds
                return (frame.width == base.width && frame.minX == base.minX &&
                    frame.height < min(base.height, frame.width) * 0.1 &&
                    (abs(frame.maxY - base.maxY) < 3 || abs(frame.minY - base.minY) < 3)) ||
                    (frame.height == base.height && frame.minY == base.minY &&
                    frame.width < min(base.width, frame.height) * 0.1 &&
                    (abs(frame.maxX - base.maxX) < 3 || abs(frame.minX - base.minX) < 3))
            }) { continue }
            return window.number
        }
        return nil
    }

    @MainActor static func frontmost() -> WindowTarget? {
        guard let app = NSWorkspace.shared.frontmostApplication,
              app.processIdentifier != ProcessInfo.processInfo.processIdentifier,
              !app.isTerminated, !app.isHidden, app.activationPolicy == .regular,
              let bundle = app.bundleIdentifier, bundle != "so.tilo.assistant",
              let browser = CaptureWindow.handlesWebLinks(app),
              let rows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements],
                                                     kCGNullWindowID) as? [[String: Any]] else { return nil }
        let pid = app.processIdentifier
        let windows = rows.compactMap { row -> Candidate? in
            guard let owner = row[kCGWindowOwnerPID as String] as? pid_t, owner == pid,
                  let number = row[kCGWindowNumber as String] as? CGWindowID,
                  let layer = row[kCGWindowLayer as String] as? Int,
                  let bounds = row[kCGWindowBounds as String] as? [String: Any],
                  let rect = CGRect(dictionaryRepresentation: bounds as CFDictionary) else { return nil }
            return Candidate(owner: owner, number: number, layer: layer,
                alpha: row[kCGWindowAlpha as String] as? Double ?? 1, bounds: rect,
                title: row[kCGWindowName as String] as? String ?? "",
                sharingState: row[kCGWindowSharingState as String] as? Int)
        }
        // Check eligibility after choosing the front window. A protected sheet
        // can never turn this into permission to capture the document behind it.
        guard let id = select(owner: pid, from: windows), let row = windows.first(where: { $0.number == id })
            else { return nil }
        return row.target(application: app.localizedName ?? "App", bundle: bundle,
                          browser: browser, screenAccess: CGPreflightScreenCaptureAccess())
    }
}

/// Identifies a single handoff. Live pixels belong to DesktopWindowContext and
/// are never serialized into this descriptor. An explicit, already encoded
/// attachment can also be supplied by previews and the offline renderer.
package struct WindowSnapshot: Equatable, Sendable, Identifiable {
    package let id = UUID()
    let observedAt = Date()
    let live: Bool
    let application: String
    let title: String
    let png: Data

    let sources: [CaptureWindow]
    let displays: [CGRect]

    package init(application: String, title: String, png: Data, sources: [CaptureWindow] = [], displays: [CGRect] = []) {
        live = false
        self.application = application
        self.title = title
        self.png = png
        self.sources = sources
        self.displays = displays
    }

    init(source: CaptureWindow) {
        live = true
        application = source.application
        title = source.title.isEmpty ? "\(source.application) window" : source.title
        png = Data()
        sources = [source]
        displays = []
    }

    package enum Failure: Error, Equatable { case permission, unavailable, protected, confirmWindow, capture }

    /// The window can be on a different display from the prompt. Use the capture
    /// filter's scale for the frame and leave fitting the preview to the view.
    static func configuration(windowSize: CGSize, pointPixelScale: Float) -> SCStreamConfiguration {
        let config = SCStreamConfiguration()
        let scale = CGFloat(pointPixelScale)
        config.width = max(1, Int((windowSize.width * scale).rounded()))
        config.height = max(1, Int((windowSize.height * scale).rounded()))
        config.captureResolution = .best
        config.showsCursor = false
        config.ignoreShadowsSingleWindow = true
        return config
    }

    /// Preparing the panel needs neither a screen request nor an image encode.
    /// The owner starts the two independent reads together when it attaches this.
    static func capture(_ target: WindowTarget) async throws -> WindowSnapshot {
        try Task.checkCancellation()
        return try prepare(target, accessibility: MacWindowReader.allowed, screen: CGPreflightScreenCaptureAccess())
    }

    static func prepare(_ target: WindowTarget, accessibility: Bool, screen: Bool) throws -> WindowSnapshot {
        guard let source = target.source, source.primary, source.owner == target.owner, source.id == target.number
            else { throw Failure.unavailable }
        guard source.eligible, !source.protected || source.canConfirmRegularWindow else { throw Failure.protected }
        guard accessibility || (screen && source.sharing == .available) else { throw Failure.permission }
        if source.canConfirmRegularWindow { throw Failure.confirmWindow }
        return WindowSnapshot(source: source)
    }

    /// Never broaden a failed match to the focused window, a display, or another
    /// window belonging to the same process.
    @concurrent static func captureFrame(_ source: CaptureWindow) async throws -> Frame {
        try Task.checkCancellation()
        guard source.primary, source.eligible, !source.protected else { throw Failure.protected }
        guard source.sharing == .available, CGPreflightScreenCaptureAccess() else { throw Failure.permission }
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        try Task.checkCancellation()
        guard let window = content.windows.first(where: {
            $0.windowID == source.id && $0.owningApplication?.processID == source.owner &&
            $0.owningApplication?.bundleIdentifier == source.bundle && $0.isOnScreen && $0.windowLayer == 0
        }), window.frame.width > 0, window.frame.height > 0 else { throw Failure.unavailable }
        let title = (window.title ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        guard !CaptureWindow.privateTitle(title) else { throw Failure.protected }
        guard title == source.title, window.frame == source.frame else { throw Failure.unavailable }
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let config = configuration(windowSize: window.frame.size, pointPixelScale: filter.pointPixelScale)
        guard CGPreflightScreenCaptureAccess() else { throw Failure.permission }
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        try Task.checkCancellation()
        guard CGPreflightScreenCaptureAccess() else { throw Failure.permission }
        return Frame(image)
    }
}
#endif
