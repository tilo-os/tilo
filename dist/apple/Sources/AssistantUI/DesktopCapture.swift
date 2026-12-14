#if os(macOS)
import AppKit
import AssistantMacContext
import CoreGraphics
import Foundation
import ScreenCaptureKit
import ImageIO
import UniformTypeIdentifiers

/// Resolve the target while the person is still in the other app. Looking up the
/// application name and window number does not grant access to window contents.
struct WindowTarget: Equatable, Sendable {
    let owner: pid_t
    let number: CGWindowID
    let application: String

    struct Candidate {
        let owner: pid_t
        let number: CGWindowID
        let layer: Int
        let alpha: Double
        let bounds: CGRect
        let title: String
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
              !app.isTerminated, !app.isHidden,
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
                title: row[kCGWindowName as String] as? String ?? "")
        }
        guard let id = select(owner: pid, from: windows) else { return nil }
        return WindowTarget(owner: pid, number: id, application: app.localizedName ?? "App")
    }
}

package struct WindowSnapshot: Equatable, Sendable {
    let application: String
    let title: String
    let png: Data

    let sources: [CaptureWindow]
    let displays: [CGRect]

    package init(application: String, title: String, png: Data, sources: [CaptureWindow] = [], displays: [CGRect] = []) {
        self.application = application
        self.title = title
        self.png = png
        self.sources = sources
        self.displays = displays
    }

    package enum Failure: Error, Equatable { case permission, unavailable, capture }

    /// The window can be on a different display from the prompt. Use the capture
    /// filter's scale for the PNG and leave fitting the preview to the view.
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

    /// Captures only the explicit window. A closed or replaced window cannot silently
    /// broaden this request to a display or to a different document.
    static func capture(_ target: WindowTarget) async throws -> WindowSnapshot {
        guard CGPreflightScreenCaptureAccess() else { throw Failure.permission }
        let content = try await SCShareableContent.excludingDesktopWindows(true, onScreenWindowsOnly: true)
        try Task.checkCancellation()
        guard let window = content.windows.first(where: {
            $0.windowID == target.number && $0.owningApplication?.processID == target.owner &&
            $0.isOnScreen && $0.windowLayer == 0
        }), window.frame.width > 0, window.frame.height > 0 else { throw Failure.unavailable }
        let title = window.title?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let primary = CaptureWindow(id: target.number, owner: target.owner, application: target.application, title: title,
                                bundle: window.owningApplication?.bundleIdentifier ?? "", frame: window.frame, primary: true)
        let displays = content.displays.map(\.frame)
        let candidates = await CaptureWindow.visible(around: primary, displays: displays)
        try Task.checkCancellation()
        let filter = SCContentFilter(desktopIndependentWindow: window)
        let config = configuration(windowSize: window.frame.size, pointPixelScale: filter.pointPixelScale)
        let image = try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: config)
        try Task.checkCancellation()
        let bytes = NSMutableData()
        guard let dest = CGImageDestinationCreateWithData(bytes, UTType.png.identifier as CFString, 1, nil) else {
            throw Failure.capture
        }
        CGImageDestinationAddImage(dest, image, nil)
        guard CGImageDestinationFinalize(dest), bytes.length > 0 else { throw Failure.capture }
        return WindowSnapshot(application: target.application,
                              title: title.isEmpty ? "\(target.application) window" : title, png: bytes as Data,
                              sources: candidates, displays: displays)
    }
}
#endif
