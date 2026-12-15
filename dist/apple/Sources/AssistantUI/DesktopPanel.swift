#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct DesktopPlacement {
    let screen: CGRect
    let visible: CGRect
    var maximum: CGSize { CGSize(width: max(1, visible.width - 32), height: max(1, visible.height - 32)) }

    func rect(for size: CGSize, nearMenu: Bool) -> CGRect {
        let w = min(ceil(size.width), maximum.width), h = min(ceil(size.height), maximum.height)
        let x = nearMenu ? screen.maxX - min(109, screen.width * 109 / 1440) - w : screen.midX - w / 2
        let y = nearMenu ? visible.maxY - 12 - h : screen.minY + screen.height * 114 / 900
        return CGRect(x: min(max(x.rounded(), visible.minX + 12), visible.maxX - 12 - w),
                      y: min(max(y.rounded(), visible.minY + 12), visible.maxY - 12 - h),
                      width: w, height: h)
    }
}

extension DesktopLayer {
    package func surface(maximum: CGSize, live: (@MainActor (LiveThing) -> AnyView)? = nil,
                         resize: @escaping (CGSize) -> Void, focus: @escaping () -> Void = {}) -> some View {
        DesktopRoot(layer: self, maximum: maximum, live: live, resize: resize, focus: focus)
    }

    var nearMenu: Bool {
        switch page {
        case .item, .updates, .notificationSettings, .snoozed: true
        default: false
        }
    }

    package var preferredWidth: CGFloat {
        if voice != .off && snapshot == nil { return 456 }
        if captureFailure != nil { return 568 }
        switch page {
        case .shortcuts: return 454
        case .live: return 626
        case .detail: return document == .note ? 568 : 612
        case .preview: return 612
        case .updates: return 408
        case .notificationSettings: return 420
        case .snoozed: return 364
        case .item(let id, let chat):
            if let item = notice(id, in: chat) {
                if case .reminder = item.content { return 370 }
                if let review = DesktopReview(item) { return review.width }
            }
            return 408
        default: return 568
        }
    }
}

/// A single view hierarchy keeps keyboard focus, the draft and the live renderer
/// intact across layout changes. Oversize content scrolls inside the same surface.
struct DesktopContent: View {
    let layer: DesktopLayer
    let availableHeight: CGFloat
    var live: (@MainActor (LiveThing) -> AnyView)?
    var body: some View {
        VStack(spacing: 0) {
            if layer.voice != .off { DesktopVoiceView(layer: layer) }
            else if layer.captureFailure != nil { DesktopCaptureView(layer: layer) }
            else {
                DesktopProblem(layer: layer)
                switch layer.page {
                case .prompt: DesktopComposer(layer: layer)
                case .fresh:
                    DesktopHeader(layer: layer, title: "New chat", back: false)
                    DesktopLine()
                    DesktopComposer(layer: layer)
                case .conversation: DesktopConversation(layer: layer, availableHeight: availableHeight)
                case .recent: DesktopRecent(layer: layer)
                case .shortcuts: DesktopShortcuts(layer: layer)
                case .live: DesktopLiveViews(layer: layer)
                case .detail(let thing):
                    DesktopLiveDetail(layer: layer, thing: thing, live: live, availableHeight: availableHeight)
                case .preview(let file, let url, let chat):
                    DesktopFilePreview(layer: layer, file: file, url: url, chat: chat, availableHeight: availableHeight)
                case .updates: DesktopUpdates(layer: layer)
                case .notificationSettings: DesktopNotificationSettings(layer: layer)
                case .snoozed(let receipt): DesktopSnoozed(layer: layer, receipt: receipt)
                case .item(let id, let chat): DesktopNotice(layer: layer, id: id, chat: chat)
                case .emptyArtifact: DesktopLastArtifact(layer: layer)
                }
            }
        }
        .environment(layer.model)
    }
}

struct DesktopRoot: View {
    let layer: DesktopLayer
    let maximum: CGSize
    let live: (@MainActor (LiveThing) -> AnyView)?
    let resize: (CGSize) -> Void
    let focus: () -> Void
    @State private var contentHeight: CGFloat = 110
    @Environment(\.displayScale) private var scale

    var body: some View {
        let review = layer.inspecting ? layer.snapshot : nil
        let size = review == nil
            ? CGSize(width: min(maximum.width, layer.preferredWidth), height: min(maximum.height, contentHeight + 2))
            : DesktopWindowReview.size(for: layer.reviewImage, scale: scale, maximum: maximum)
        DesktopSurface {
            if let review {
                DesktopWindowReview(layer: layer, image: review)
            } else {
                ScrollView {
                    DesktopContent(layer: layer, availableHeight: maximum.height, live: live)
                        .frame(width: size.width - 2)
                        .fixedSize(horizontal: false, vertical: true)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: { value in
                            if value > 0 { contentHeight = value }
                        }
                }
                .scrollBounceBehavior(.basedOnSize)
                .scrollIndicators(contentHeight > maximum.height - 2 ? .automatic : .hidden)
                .frame(width: size.width - 2, height: max(1, size.height - 2))
            }
        }
        .frame(width: size.width, height: size.height)
        .onChange(of: size, initial: true) { _, size in resize(size) }
        .onChange(of: layer.nearMenu) { _, _ in resize(size) }
        .onChange(of: layer.focusRequest, initial: true) { _, _ in focus() }
        .onChange(of: layer.handoff?.input(layer)) { _, _ in layer.handoff?.inputChanged(layer) }
        .onChange(of: layer.model.person) { _, _ in layer.followSession() }
        .onChange(of: layer.model.reach) { _, reach in
            if reach == .unreachable { layer.handoff?.invalidate() }
        }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            layer.windowContext.checkPermissions()
            layer.handoff?.inputChanged(layer)
        }
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.sessionDidResignActiveNotification)) { _ in
            layer.dismiss()
        }
        .onReceive(NSWorkspace.shared.notificationCenter.publisher(for: NSWorkspace.screensDidSleepNotification)) { _ in
            layer.dismiss()
        }
        .onReceive(DistributedNotificationCenter.default().publisher(for: .init("com.apple.screenIsLocked"))) { _ in
            layer.dismiss()
        }
    }
}

private final class AccessoryPanel: NSPanel {
    weak var layer: DesktopLayer?
    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

    override func sendEvent(_ event: NSEvent) {
        if event.type == .keyDown, let layer {
            let composing = (firstResponder as? NSTextView)?.hasMarkedText() ?? false
            let flags = event.modifierFlags.intersection([.command, .option, .control, .shift])
            if !composing, event.keyCode == 53, flags.isEmpty {
                if let field = firstResponder as? FieldTextView, field.onCancelStepping?() == true { return }
                layer.escape()
                return
            }
            // Option is also a text input modifier (for example ⌥L is @ in German).
            // Leave it with the editor once the person has started a message.
            let writing = (firstResponder as? NSTextView)?.string.isEmpty == false
            if !composing, !writing, flags == .option, let command = DesktopCommand.allCases.first(where: {
                $0.letter != nil && $0.keyCode == Int(event.keyCode)
            }) {
                if !event.isARepeat { layer.perform(command) }
                return
            }
            if flags == .command {
                let key = event.charactersIgnoringModifiers?.lowercased()
                if key == "w" { layer.dismiss(); return }
                if !composing, event.keyCode == 36 || event.keyCode == 76, case .detail(let thing) = layer.page {
                    if !event.isARepeat { layer.openInWindow(thing) }
                    return
                }
                if let text = firstResponder as? NSTextView {
                    switch key {
                    case "a": text.selectAll(nil); return
                    case "c": text.copy(nil); return
                    case "v": text.pasteAsPlainText(nil); return
                    case "x": text.cut(nil); return
                    case "z": text.undoManager?.undo(); return
                    default: break
                    }
                }
            }
        }
        super.sendEvent(event)
    }

    override func cancelOperation(_ sender: Any?) { layer?.escape() }
}

@MainActor
final class DesktopPanelController: NSObject, NSWindowDelegate {
    let layer: DesktopLayer
    let keys = DesktopKeys()
    private let live: (@MainActor (LiveThing) -> AnyView)?
    private var panel: AccessoryPanel?
    private var placement: DesktopPlacement?

    init(model: AssistantModel, live: (@MainActor (LiveThing) -> AnyView)?) {
        self.layer = DesktopLayer(model: model)
        self.live = live
        super.init()
        layer.dismissPanel = { [weak self] in self?.hide() }
        layer.adjustLetterKeys = { [weak self] enabled in
            guard let self else { return }
            UserDefaults.standard.set(enabled, forKey: DesktopKeys.preference)
            layer.openLetterKeys = enabled
            keys.install(for: layer)
        }
        keys.run = { [weak self] command in
            guard let self else { return }
            if command == .ask && layer.showing { layer.dismiss(); return }
            let startedClosed = !layer.showing
            present(command)
            if command == .talk { layer.voiceOnly = startedClosed }
        }
        keys.release = { [weak self] in self?.layer.finishVoice() }
    }

    func start() {
        layer.windowContext.restore(from: .standard)
        layer.notifications.restore(from: .standard)
        layer.openLetterKeys = UserDefaults.standard.bool(forKey: DesktopKeys.preference)
        keys.install(for: layer)
    }

    func present(_ command: DesktopCommand, from origin: Chat? = nil) {
        if command == .assistant { layer.expand(); return }
        if layer.showing { layer.perform(command) }
        else {
            // Resolve a Tilo editor before the nonactivating panel becomes key.
            // An unrecognized in-app surface must not fall through to some other app.
            layer.resourceTarget = layer.frontmostResource()
            let own = NSWorkspace.shared.frontmostApplication?.processIdentifier == ProcessInfo.processInfo.processIdentifier
            let target = layer.resourceTarget == nil && !own ? layer.frontWindow() : nil
            layer.begin(command, target: target, from: origin)
        }
        show()
    }

    func presentItem(_ id: Item.ID, chat: Chat) -> Bool {
        guard layer.model.person != nil, let item = layer.notice(id, in: chat),
              NoticePlan.notice(for: item, in: chat) != nil else { return false }
        if !layer.showing { layer.begin(.updates, target: nil) }
        layer.go(.item(id, chat), remembering: false)
        show()
        return true
    }

    private func show() {
        if let panel { panel.makeKeyAndOrderFront(nil); focus(); return }
        let mouse = NSEvent.mouseLocation
        guard let screen = NSScreen.screens.first(where: { $0.frame.contains(mouse) }) ?? NSScreen.main else {
            layer.dismiss()
            return
        }
        let layout = DesktopPlacement(screen: screen.frame, visible: screen.visibleFrame)
        placement = layout
        let size = CGSize(width: layer.preferredWidth, height: 112)
        let made = AccessoryPanel(contentRect: layout.rect(for: size, nearMenu: layer.nearMenu),
            styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        made.title = "Ask Tilo"
        made.identifier = .init("TiloDesktop")
        made.layer = layer
        made.delegate = self
        made.level = .floating
        made.isReleasedWhenClosed = false
        made.isRestorable = false
        made.hidesOnDeactivate = false
        made.becomesKeyOnlyIfNeeded = false
        made.collectionBehavior = [.canJoinAllSpaces, .transient, .fullScreenAuxiliary, .ignoresCycle]
        made.backgroundColor = .clear
        made.isOpaque = false
        made.hasShadow = true
        made.animationBehavior = .none
        panel = made
        let host = NSHostingView(rootView: root(layout))
        host.sizingOptions = []
        made.contentView = host
        if !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion { made.alphaValue = 0 }
        made.makeKeyAndOrderFront(nil)
        made.orderFrontRegardless()
        focus()
        if made.alphaValue == 0 {
            NSAnimationContext.runAnimationGroup { context in
                context.duration = 0.12
                context.timingFunction = CAMediaTimingFunction(name: .easeOut)
                made.animator().alphaValue = 1
            }
        }
    }

    private func root(_ layout: DesktopPlacement) -> DesktopRoot {
        DesktopRoot(layer: layer, maximum: layout.maximum, live: live,
                    resize: { [weak self] size in self?.resize(size) }, focus: { [weak self] in self?.focus() })
    }

    func screensChanged() {
        guard let panel, let screen = panel.screen ?? NSScreen.main,
              let host = panel.contentView as? NSHostingView<DesktopRoot> else { return }
        let next = DesktopPlacement(screen: screen.frame, visible: screen.visibleFrame)
        placement = next
        host.rootView = root(next)
        resize(panel.frame.size)
    }

    private func resize(_ size: CGSize) {
        guard let panel, let placement else { return }
        let next = placement.rect(for: size, nearMenu: layer.nearMenu)
        if panel.frame != next {
            panel.setFrame(next, display: true)
            panel.invalidateShadow()
        }
    }

    private func focus() {
        Task { @MainActor [weak self] in
            guard let self, let panel, layer.page.hasField, layer.voice == .off,
                  !layer.inspecting, let root = panel.contentView else { return }
            @MainActor func field(_ view: NSView) -> FieldTextView? {
                if let text = view as? FieldTextView { return text }
                for child in view.subviews { if let found = field(child) { return found } }
                return nil
            }
            root.layoutSubtreeIfNeeded()
            guard let editor = field(root), panel.firstResponder !== editor else { return }
            panel.makeFirstResponder(editor)
            editor.setSelectedRange(NSRange(location: (editor.string as NSString).length, length: 0))
        }
    }

    private func hide() {
        let old = panel
        panel = nil
        old?.delegate = nil
        old?.orderOut(nil)
        old?.contentView = nil
        old?.close()
        placement = nil
    }

    func windowDidResignKey(_ notification: Notification) {
        guard let changed = notification.object as? NSWindow, changed === panel else { return }
        Task { @MainActor [weak self, weak changed] in
            guard let self, let changed, changed === self.panel, !changed.isKeyWindow else { return }
            self.layer.dismiss()
        }
    }
}
#endif
