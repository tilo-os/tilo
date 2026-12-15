#if os(macOS)
import AppKit
import AssistantCore
import Observation
import SwiftUI

/// Shared entry points from the main Assistant window. Presentation-only
/// scenes can show the same controls without enabling shortcuts or AppKit.
@MainActor
package final class DesktopActions {
    private let present: @MainActor (DesktopCommand, Chat?) -> Void
    let openWindow: (@MainActor (LiveThing) -> Void)?

    package init(openWindow: (@MainActor (LiveThing) -> Void)? = nil,
                 present: @escaping @MainActor (DesktopCommand, Chat?) -> Void) {
        self.openWindow = openWindow
        self.present = present
    }

    func callAsFunction(_ command: DesktopCommand, _ chat: Chat?) { present(command, chat) }
}

extension EnvironmentValues {
    @Entry package var rosterDesktop: DesktopActions?
}

/// Native document windows use the same resource and workspace renderer as the
/// preview. A mount has at most one document window, regardless of which chat
/// linked to it. No second login, copied file or web session is involved.
@MainActor
final class DesktopLiveWindows: NSObject, NSWindowDelegate {
    typealias Make = @MainActor (NSRect, NSWindow.StyleMask) -> NSWindow
    typealias Draw = @MainActor (LiveThing) -> AnyView
    private let model: AssistantModel
    private let make: Make
    private let draw: Draw?
    private var owner: Person?
    private(set) var windows: [String: NSWindow] = [:]
    private var cascade: NSPoint?

    init(model: AssistantModel, make: @escaping Make, draw: Draw?) {
        self.model = model
        self.make = make
        self.draw = draw
        super.init()
        model.hasLiveWindow = { [weak self] key in self?.windows[key] != nil }
    }

    /// Keep a normal title bar and leave room for the Dock. The green button
    /// and the Window menu provide native zoom, tiling and full screen.
    static func initialFrame(in visible: CGRect) -> CGRect {
        let w = min(1_680, max(1, floor(visible.width * 0.88)))
        let h = min(1_100, max(1, floor(visible.height * 0.89)))
        return CGRect(x: floor(visible.midX - w / 2), y: floor(visible.midY - h / 2), width: w, height: h)
    }

    @discardableResult
    func open(_ thing: LiveThing) -> Bool {
        followSession()
        guard let person = model.person, let draw, !thing.mountKey.isEmpty else { return false }
        let current = model.withLiveTitle(thing)
        let key = current.mountKey
        if let existing = windows[key] {
            bringForward(existing)
            return true
        }
        owner = person
        let screen = NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1_440, height: 900)
        let frame = Self.initialFrame(in: visible)
        let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
        let window = make(NSWindow.contentRect(forFrameRect: frame, styleMask: style), style)
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.collectionBehavior.insert(.fullScreenPrimary)
        window.delegate = self
        window.contentMinSize = NSSize(width: min(560, frame.width), height: min(360, max(1, frame.height - 32)))
        window.setFrame(frame, display: false)
        if let next = cascade, !windows.isEmpty, visible.contains(next) {
            cascade = window.cascadeTopLeft(from: next)
        } else {
            cascade = window.cascadeTopLeft(from: NSPoint(x: frame.minX, y: frame.maxY))
        }
        let content = LiveDocument(model: model, thing: current, draw: draw)
        let host = NSHostingView(rootView: content)
        host.sizingOptions = []
        window.contentView = host
        windows[key] = window
        followTitle(in: window, for: key, fallback: current.called)
        model.openedOnDesktop(current)
        bringForward(window)
        return true
    }

    // Keep the system Window menu current even when SwiftUI isn't drawing a
    // minimized document. A later opening with the same key gets its own observer.
    private func followTitle(in window: NSWindow, for key: String, fallback: String) {
        window.title = withObservationTracking {
            model.liveTitlesByMountKey[key].map(Markdown.plainTitle) ?? fallback
        } onChange: { [weak self, weak window] in
            Task { @MainActor in
                guard let self, let window, self.windows[key] === window else { return }
                self.followTitle(in: window, for: key, fallback: fallback)
            }
        }
    }

    private func bringForward(_ window: NSWindow) {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        if NSApp.activationPolicy() == .regular { NSApp.activate() }
    }

    /// Resolve before the nonactivating panel becomes key. A sheet, a split
    /// stage or a different app in front gives us no unambiguous document.
    func frontmostResource(main: NSWindow?) -> DesktopSnapshotSource? {
        guard NSApp.isActive, NSWorkspace.shared.frontmostApplication?.processIdentifier ==
                ProcessInfo.processInfo.processIdentifier, let window = NSApp.keyWindow else { return nil }
        return resource(in: window, main: main, mounted: model.source.activeDocument)
    }

    func resource(in window: NSWindow, main: NSWindow?,
                  mounted: @escaping @MainActor (String, Int, Person) -> ActiveDocument?) -> DesktopSnapshotSource? {
        guard window.isKeyWindow, let person = DesktopSnapshotSources.owner(of: model) else { return nil }
        let number = window.windowNumber
        // Once the panel has focus, follow the same NSWindow and the same
        // renderer mount. A reopened window with the same reference is new.
        @MainActor func document(_ windows: DesktopLiveWindows, _ window: NSWindow, _ main: NSWindow?) -> LiveThing? {
            guard window.windowNumber == number, window.isVisible, !window.isMiniaturized,
                  window.attachedSheet == nil, window.contentView != nil,
                  DesktopSnapshotSources.owner(of: windows.model) == person else { return nil }
            if window === main {
                let panes = windows.model.stagePanes
                return panes.count == 1 ? panes.first : nil
            }
            guard windows.owner?.id == person.id, windows.owner?.workspaceID == person.workspaceID,
                  let host = window.contentView as? NSHostingView<LiveDocument>,
                  windows.windows[host.rootView.thing.mountKey] === window else { return nil }
            return windows.model.withLiveTitle(host.rootView.thing)
        }
        guard let thing = document(self, window, main),
              let identity = mounted(thing.reference, number, person),
              let observation = DesktopSnapshotSources.resource(thing, document: identity) else { return nil }
        let reference = thing.reference, title = thing.title
        return DesktopSnapshotSource(observation: observation) { [weak self, weak window, weak main] in
            guard let self, let window, let current = document(self, window, main),
                  current.reference == reference, current.title == title else { return false }
            return mounted(reference, number, person) == identity
        }
    }

    func followSession() {
        if let owner, !owner.continuesSession(with: model.person) { closeAll() }
    }

    func windowWillClose(_ notification: Notification) {
        guard let closing = notification.object as? NSWindow,
              let key = windows.first(where: { $0.value === closing })?.key else { return }
        windows[key] = nil
        closing.delegate = nil
        closing.contentView = nil
        if owner?.continuesSession(with: model.person) == true { model.stopIfUnused(key) }
        if windows.isEmpty { owner = nil; cascade = nil }
    }

    func closeAll() {
        for window in Array(windows.values) { window.close() }
        windows.removeAll()
        owner = nil
        cascade = nil
    }
}

private struct LiveDocument: View {
    let model: AssistantModel
    let thing: LiveThing
    let draw: DesktopLiveWindows.Draw

    var body: some View {
        let current = model.withLiveTitle(thing)
        draw(current)
            .id(current.mountKey)
            .environment(model)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(RosterColor.ground)
    }
}

/// A distinct hit target keeps the whole card available for quick preview.
struct OpenLiveWindowButton: View {
    let layer: DesktopLayer
    let thing: LiveThing

    var body: some View {
        DesktopTool(label: "Open \(thing.called) in Window", icon: "external-link",
                    side: 28, size: 15, tone: .external) { layer.openInWindow(thing) }
            .help("Open \(thing.called) in a resizable window. You can also ⌘-click the preview.")
    }
}
#endif
