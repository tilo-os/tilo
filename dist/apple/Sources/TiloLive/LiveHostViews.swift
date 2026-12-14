import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

struct Holder { let made: @MainActor (LivePlatformView) -> Void; let gone: @MainActor (LivePlatformView) -> Void }

#if os(macOS)
/// The editor can move between a preview, a split workspace and document
/// windows. Observe each working surface, even while it only shows a picture.
struct LiveWindowFocus: NSViewRepresentable {
    let focus: @MainActor () -> Void

    final class Observer: NSView {
        var focus: (@MainActor () -> Void)?

        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            let center = NotificationCenter.default
            center.removeObserver(self, name: NSWindow.didBecomeKeyNotification, object: nil)
            guard let window else { return }
            center.addObserver(self, selector: #selector(becameKey), name: NSWindow.didBecomeKeyNotification, object: window)
            if window.isKeyWindow { becameKey() }
        }

        @objc private func becameKey() {
            // Let SwiftUI register the place before transferring the web view.
            Task { @MainActor [weak self] in
                guard let self, window?.isKeyWindow == true else { return }
                focus?()
            }
        }
    }

    func makeNSView(context: Context) -> Observer { let view = Observer(); view.focus = focus; return view }
    func updateNSView(_ view: Observer, context: Context) { view.focus = focus }
    static func dismantleNSView(_ view: Observer, coordinator: ()) { view.focus = nil }
}

struct HolderView: NSViewRepresentable {
    let holder: Holder
    func makeNSView(context: Context) -> NSView { let v = NSView(); v.wantsLayer = true; v.layer?.masksToBounds = true; return v }
    func updateNSView(_ view: NSView, context: Context) { holder.made(view) }
    static func dismantleNSView(_ view: NSView, coordinator: Coordinator) { coordinator.gone(view) }
    func makeCoordinator() -> Holder { holder }
}
#else
private final class WindowedHolderView: UIView {
    var onWindow: ((UIView) -> Void)?
    override func didMoveToWindow() { super.didMoveToWindow(); if window != nil { onWindow?(self) } }
}

struct HolderView: UIViewRepresentable {
    let holder: Holder
    func makeUIView(context: Context) -> UIView { let v = WindowedHolderView(); v.clipsToBounds = true; v.onWindow = holder.made; holder.made(v); return v }
    func updateUIView(_ view: UIView, context: Context) { (view as? WindowedHolderView)?.onWindow = holder.made; holder.made(view) }
    static func dismantleUIView(_ view: UIView, coordinator: Coordinator) { coordinator.gone(view) }
    func makeCoordinator() -> Holder { holder }
}

@MainActor private func covered(_ frame: CGRect, of window: UIWindow) -> CGFloat {
    let box = window.bounds; guard frame.width > 0, frame.height > 0, box.width > 0, box.height > 0 else { return 0 }
    let cov = box.maxY - frame.minY; return (cov.isFinite && cov > 0) ? min(cov, box.height) : 0
}

struct TypingPlace: UIViewRepresentable {
    let typing: @MainActor (CGFloat) -> Void
    func makeUIView(context: Context) -> UIView {
        let view = UIView(); view.isUserInteractionEnabled = false; view.clipsToBounds = true
        let coordinator = context.coordinator, center = NotificationCenter.default
        coordinator.watching = [
            center.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: .main) { note in
                let frame = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue
                Task { @MainActor in guard let w = view.window else { return }; coordinator.say(covered(frame ?? .zero, of: w), in: w) }
            },
            center.addObserver(forName: UIResponder.keyboardWillHideNotification, object: nil, queue: .main) { _ in
                Task { @MainActor in guard let w = view.window else { return }; coordinator.say(0, in: w) }
            },
        ]
        return view
    }
    func updateUIView(_ view: UIView, context: Context) {
        guard let w = view.window else { return }
        let frame = w.windowScene?.windows.first { String(describing: type(of: $0)) == "UIRemoteKeyboardWindow" }?.frame ?? .zero
        context.coordinator.say(covered(frame, of: w), in: w)
    }
    static func dismantleUIView(_ view: UIView, coordinator: Coordinator) { coordinator.stop() }
    func makeCoordinator() -> Coordinator { Coordinator(typing: typing) }
    @MainActor final class Coordinator {
        private var said: (window: ObjectIdentifier, height: CGFloat)?; var watching: [NSObjectProtocol] = []
        private let typed: @MainActor (CGFloat) -> Void
        init(typing: @escaping @MainActor (CGFloat) -> Void) { typed = typing }
        func say(_ height: CGFloat, in window: UIWindow) {
            let h = height.isFinite ? max(0, height.rounded()) : 0, here = ObjectIdentifier(window)
            if let said, said.window == here, said.height == h { return }; said = (here, h); typed(h)
        }
        func stop() { watching.forEach { NotificationCenter.default.removeObserver($0) }; watching = [] }
    }
}
#endif

public struct EngineRest: View {
    private let stage: LiveStage
    public init(stage: LiveStage) { self.stage = stage }
    public var body: some View {
        let resting = HolderView(holder: Holder(made: { [stage] v in stage.rests(in: v) }, gone: { _ in })).frame(width: 1, height: 1).opacity(0.02).allowsHitTesting(false).accessibilityHidden(true)
        #if os(iOS)
        resting.ignoresSafeArea(.keyboard, edges: .bottom)
        #else
        resting
        #endif
    }
}
