import CoreGraphics
import Foundation
import WebKit
#if os(macOS)
import AppKit
#else
import UIKit
#endif

extension LiveStage {
    #if os(macOS)
    /// Validate the actual editor in this window. Other visible places can be
    /// inactive copies of the same card. A group has no single focused record.
    package func activeDocument(_ reference: String, inWindow number: Int) -> TiloEngine.PresentedDocument? {
        guard case .open = engine.state, front == reference, states[reference] == .live,
              !mountingIDs.contains(reference), mounted.contains(reference),
              let holder = activeHolderPlace, holder == activePlace, holder == currentPlan.holder,
              currentPlan.activePanes.count <= 1, let place = places[holder],
              place.visible, place.working, place.mountKey == reference, place.thing.id == reference,
              place.thing.reference == reference, case .record = place.thing.content,
              canCaptureSnapshot, !engine.view.isHiddenOrHasHiddenAncestor,
              engine.view.window?.windowNumber == number else { return nil }
        return engine.presentedDocument(reference, title: place.thing.title)
    }
    #endif

    func rests(in place: LivePlatformView) { self.restPlace = place; if front == nil { home() } }

    func stand(in place: LivePlatformView, for owner: UUID? = nil) {
        if let owner {
            // A delayed layout of the previous window cannot reclaim the editor.
            if let holder = currentPlan.holder, holder != owner || currentPlan.activeGroupID != nil { return }
            activePlace = owner
        }
        let view = engine.view
        func snap(_ ms: Int) { if let front, states[front] == .live, activeGroupID == nil, canCaptureSnapshot { scheduleSnapshot(for: front, delay: .milliseconds(ms)) } }
        if view.superview === place {
            let b = place.bounds
            if view.frame.origin != b.origin || abs(view.frame.width - b.width) >= 0.5 || abs(view.frame.height - b.height) >= 0.5 { view.frame = b; snap(500) }
            return
        }
        #if os(iOS)
        view.isUserInteractionEnabled = true; view.scrollView.isScrollEnabled = false; view.scrollView.bounces = false
        view.scrollView.contentInset = .zero; view.scrollView.contentInsetAdjustmentBehavior = .never
        view.scrollView.keyboardDismissMode = .none; place.isUserInteractionEnabled = true
        #endif
        view.removeFromSuperview(); view.frame = place.bounds; view.autoresizingMask = [.flexibleWidth, .flexibleHeight]; place.addSubview(view); snap(600)
    }

    func stand(in place: LivePlatformView, forGroup groupID: UUID) { guard activeGroupID == groupID else { return }; stand(in: place, for: nil) }

    #if os(iOS)
    public func keyboardShown(_ height: CGFloat) {
        let inset = height.isFinite ? max(0, height) : 0
        engine.view.callAsyncJavaScript(Self.keyboardScript, arguments: ["inset": Double(inset.rounded())], in: nil, in: .page, completionHandler: nil)
    }
    private static let keyboardScript = #"""
    (()=>{const i=Number(inset)||0,k=globalThis.__tiloLiveKeyboard??={inset:0,focused:null};
    const f=e=>e?.closest?.("textarea, input, [contenteditable='true'], [contenteditable='']")??null;
    if(!k.listening){k.listening=true;document.addEventListener('focusin',e=>{const o=f(e.target);if(o)k.focused=o;},true);document.addEventListener('focusout',e=>{if(k.focused&&e.target===k.focused)k.focused=null;},true);}
    const w=k.inset;k.inset=i;if(i===w)return;
    const o=k.focused&&document.contains(k.focused)?k.focused:f(document.activeElement);if(!o)return;
    const h=document.activeElement;if(h!==o&&h!==document.body&&h!==document.documentElement&&f(h)!==o&&!o.contains(h))return;
    if(!o.isContentEditable&&typeof o.scrollIntoView==='function'&&Number(getComputedStyle(o).opacity)<=0.02){window.dispatchEvent(new Event('resize'));return;}
    if(i===0){o.scrollIntoView({block:'nearest',inline:'nearest',behavior:'smooth'});return;}
    const b=o.getBoundingClientRect(),l=window.innerHeight-i,g=Math.max(b.height,24)+12;if(b.bottom>l-12)window.scrollBy({top:b.bottom-(l-g),behavior:'smooth'});})();
    """#
    #endif

    public func putKeyboardAway() {
        #if os(iOS)
        if engine.view.isFirstResponder { engine.view.resignFirstResponder() }
        #endif
    }

    func leaves(_ place: LivePlatformView) { if engine.view.superview === place { snapshotTask?.cancel(); snapshotTask = nil; home() } }

    func home() {
        let view = engine.view
        guard let restPlace else {
            #if os(macOS)
            view.removeFromSuperview()
            #endif
            return
        }
        #if os(iOS)
        if view.isFirstResponder { view.resignFirstResponder() }
        #endif
        guard view.superview !== restPlace else { return }
        view.removeFromSuperview(); view.autoresizingMask = []
        view.frame = CGRect(x: 0, y: 0, width: restPlace.bounds.width == 0 ? 390 : restPlace.bounds.width, height: restPlace.bounds.height == 0 ? 600 : restPlace.bounds.height)
        restPlace.addSubview(view)
    }
}

#if os(macOS)
private extension NSView.AutoresizingMask { static let flexibleWidth: Self = .width; static let flexibleHeight: Self = .height }
#endif
