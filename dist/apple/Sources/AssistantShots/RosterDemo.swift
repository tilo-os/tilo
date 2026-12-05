#if os(macOS)
import AppKit
import AssistantDrawing
import AssistantUI
import SwiftUI

/// An explicitly launched, local demonstration of the same window the Mac app uses.
@MainActor
final class RosterDemo: NSObject, NSApplicationDelegate {
    private let initial: RosterDrawing
    private let scratch: URL
    private let present: @MainActor (NSWindow) -> Void
    private var window: NSWindow?
    private var opening: Task<Void, Never>?
    private var views: [RosterDrawing: NSHostingView<AnyView>] = [:]
    private var selection: RosterDrawing

    init(_ scene: RosterDrawing, scratch: URL, window: NSWindow? = nil, present: @escaping @MainActor (NSWindow) -> Void = { window in
        window.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }) {
        self.window = window
        self.present = present
        initial = scene
        selection = scene
        self.scratch = scratch
    }

    func run() -> Never {
        let app = NSApplication.shared
        app.setActivationPolicy(.regular)
        app.delegate = self
        withExtendedLifetime(self) { app.run() }
        exit(0)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let window = self.window ?? NSWindow(contentRect: CGRect(origin: .zero, size: RosterScenes.size),
                              styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
                              backing: .buffered, defer: true)
        MacApp.configureRosterWindow(window)
        window.isReleasedWhenClosed = false
        window.isRestorable = false
        window.contentMinSize = MacApp.smallest
        window.center()
        self.window = window
        NSApp.mainMenu = menus()
        choose(initial)
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        choose(selection)
        return true
    }

    func applicationWillTerminate(_ notification: Notification) {
        opening?.cancel()
        try? FileManager.default.removeItem(at: scratch)
    }

    private func choose(_ scene: RosterDrawing) {
        opening?.cancel()
        selection = scene
        opening = Task {
            do {
                if views[scene] == nil {
                    let root = try await RosterScenes.view(scene, scratch: scratch, pictured: false)
                    guard !Task.isCancelled else { return }
                    let host = NSHostingView(rootView: root)
                    host.sizingOptions = []
                    views[scene] = host
                }
                guard !Task.isCancelled else { return }
                guard let window else { return }
                window.contentView = views[scene]
                present(window)
            } catch {
                NSApp.presentError(error)
            }
        }
    }

    @objc private func selectScene(_ sender: NSMenuItem) {
        guard let raw = sender.representedObject as? String, let scene = RosterDrawing(rawValue: raw) else { return }
        choose(scene)
    }

    private func menus() -> NSMenu {
        let main = NSMenu()
        func submenu(_ title: String) -> NSMenu {
            let menu = NSMenu(title: title)
            let item = NSMenuItem()
            item.submenu = menu
            main.addItem(item)
            return menu
        }
        let app = submenu("Tilo Assistant")
        app.addItem(withTitle: "Quit Tilo Assistant", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let edit = submenu("Edit")
        for (name, selector, key) in [("Undo", "undo:", "z"), ("Cut", "cut:", "x"), ("Copy", "copy:", "c"), ("Paste", "paste:", "v"), ("Select All", "selectAll:", "a")] {
            edit.addItem(withTitle: name, action: Selector(selector), keyEquivalent: key)
        }
        let view = submenu("View")
        let scenes: [(RosterDrawing, String)] = [(.main, "Main chat"), (.board, "Board update for Friday"), (.usage, "Usage drop: investigate")]
        for (index, entry) in scenes.enumerated() {
            let item = view.addItem(withTitle: entry.1, action: #selector(selectScene(_:)), keyEquivalent: String(index + 1))
            item.target = self
            item.representedObject = entry.0.rawValue
        }
        let windows = submenu("Window")
        windows.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        NSApp.windowsMenu = windows
        return main
    }
}
#endif
