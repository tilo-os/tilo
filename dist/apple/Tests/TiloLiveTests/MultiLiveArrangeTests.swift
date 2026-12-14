#if os(macOS)
import AppKit
import ShellCore
import SwiftUI
@testable import TiloLive
import WebKit
import XCTest

/// Regular AppKit containment, without putting a window on the user's display.
private final class LiveTestWindow: NSWindow {
    var key = false
    override var isKeyWindow: Bool { key }
    override var isVisible: Bool { true }
    override var occlusionState: NSWindow.OcclusionState { [.visible] }
    override func order(_ place: NSWindow.OrderingMode, relativeTo otherWin: Int) {}

    func focus(after previous: LiveTestWindow? = nil) {
        previous?.key = false
        key = true
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: self)
    }
}

@MainActor
final class MultiLiveArrangeTests: XCTestCase {
    private static let baseDate = Date(timeIntervalSince1970: 1_000)

    private func makePlace(_ id: String, mountKey: String? = nil, size: CGSize = CGSize(width: 320, height: 220),
                           visible: Bool = true, working: Bool = false, autoBrings: Bool? = nil,
                           pressedOffset: TimeInterval? = nil, offset: TimeInterval = 0, group: UUID? = nil, frame: CGRect? = nil) -> LiveStage.RegisteredPlace {
        .init(placeID: UUID(), thing: TiloLive.LiveThing(id: id, title: id, .messageView(message: id, conversation: "c-main")),
              mountKey: mountKey, size: size, visible: visible, working: working, autoBrings: autoBrings ?? working,
              lastPressedAt: pressedOffset.map { Self.baseDate.addingTimeInterval($0) }, registeredAt: Self.baseDate.addingTimeInterval(offset), groupID: group, frameInGroup: frame)
    }

    private func waitUntil(_ message: String = "timed out", file: StaticString = #filePath, line: UInt = #line, _ cond: @MainActor () async throws -> Bool) async throws {
        let end = ContinuousClock.now + .seconds(6)
        while !(try await cond()) { if ContinuousClock.now >= end { XCTFail(message, file: file, line: line); return }; try await Task.sleep(for: .milliseconds(20)) }
    }
    @discardableResult private func js<T>(_ e: TiloEngine, _ s: String) async throws -> T? { try await e.view.callAsyncJavaScript(s, arguments: [:], in: nil, contentWorld: .page) as? T }
    private func runJS(_ e: TiloEngine, _ s: String) async throws { _ = try await e.view.callAsyncJavaScript(s, arguments: [:], in: nil, contentWorld: .page) }

    private func holdAndRegister(_ e: TiloEngine, _ stage: LiveStage, _ p: LiveStage.RegisteredPlace, waitForLoading: Bool = false) async throws {
        let k = p.thing.id; try await runJS(e, "window.holdShow['\(k)'] = true"); stage.registerPlace(p)
        try await waitUntil("resolver \(k)") { let ready = (try? await self.js(e, "return typeof window.showResolvers['\(k)']")) == "function"; return waitForLoading ? (ready && stage.state(of: p.thing) == .loading) : ready }
    }

    func testArrangePolicyDedupGroupBudgetsAndLegacyFallback() {
        let (cardA, cardB, stagePlace) = (makePlace("doc-a", pressedOffset: 30), makePlace("doc-b", autoBrings: true, offset: 20), makePlace("doc-s", size: CGSize(width: 640, height: 500), working: true, offset: 10))
        let wp = LiveStage.arrange(places: [cardA, cardB, stagePlace], mountedOrder: [], drawingBudget: 6, keptMountLimit: 8)
        XCTAssertTrue(wp.holder == stagePlace.placeID && Set(wp.livePicturePlaces) == [cardA.placeID, cardB.placeID] && wp.specs.first { $0.id == "doc-s" }?.holds == true && wp.specs.first { $0.id == "doc-a" }?.holds == false)
        XCTAssertEqual(LiveStage.arrange(places: [makePlace("p-a", pressedOffset: 5), makePlace("p-b", autoBrings: true, offset: 20)], mountedOrder: [], drawingBudget: 6, keptMountLimit: 8).specs.first(where: \.holds)?.id, "p-a")

        let (sA, cA, oB, nB) = (makePlace("doc-a", mountKey: "doc-a", working: true), makePlace("doc-a", mountKey: "doc-a", autoBrings: true, offset: 10), makePlace("doc-b", mountKey: "doc-b", offset: 5), makePlace("doc-b", mountKey: "doc-b", offset: 15))
        let dedup = LiveStage.arrange(places: [sA, cA, oB, nB], mountedOrder: [], drawingBudget: 6, keptMountLimit: 8)
        XCTAssertTrue(dedup.holder == sA.placeID && dedup.livePicturePlaces == [nB.placeID] && dedup.specs.count == 2)

        let g = UUID(), left = makePlace("doc-left", size: CGSize(width: 400, height: 600), working: true, group: g, frame: CGRect(x: 0, y: 0, width: 400, height: 600))
        let right = makePlace("doc-right", size: CGSize(width: 400, height: 600), working: true, offset: 1, group: g, frame: CGRect(x: 401, y: 0, width: 400, height: 600)), inline = makePlace("doc-inline", offset: 2)
        let gp = LiveStage.arrange(places: [left, right, inline], mountedOrder: [], drawingBudget: 6, keptMountLimit: 8)
        XCTAssertTrue(gp.activeGroupID == g && gp.activePanes.map(\.id) == ["doc-left", "doc-right"] && gp.livePicturePlaces == [inline.placeID])
        XCTAssertEqual(gp.specs.first { $0.id == "doc-right" }, LiveLayoutSpec(id: "doc-right", x: 401, y: 0, width: 400, height: 600, holds: true, visible: true))

        let ev = LiveStage.arrange(places: [makePlace("doc-a", working: true), makePlace("doc-b", visible: false, offset: 5)], mountedOrder: ["doc-oldest", "doc-c", "doc-b", "doc-a"], drawingBudget: 6, keptMountLimit: 3)
        XCTAssertTrue(ev.livePicturePlaces.isEmpty && ev.closeMountIDs == ["doc-oldest"] && ev.pausedMountIDs == ["doc-b", "doc-c"] && ev.specs.first { $0.id == "doc-b" }?.visible == false && ev.specs.first { $0.id == "doc-b" }?.width == 0)
        let bud = LiveStage.arrange(places: (0..<5).map { makePlace("doc-\($0)", working: $0 == 0, offset: Double($0)) }, mountedOrder: [], drawingBudget: 3, keptMountLimit: 4)
        XCTAssertTrue(bud.livePicturePlaces.count == 2 && bud.specs.filter(\.visible).count == 3)
        let ph = LiveStage.arrange(places: [left, inline], mountedOrder: ["doc-inline"], drawingBudget: 3, keptMountLimit: 4, hidesInlineBehindWorking: true)
        XCTAssertTrue(ph.livePicturePlaces.isEmpty && ph.pausedMountIDs == ["doc-inline"])
        let leg = LiveStage.arrange(places: [left, right, inline], mountedOrder: [], drawingBudget: 6, keptMountLimit: 8, supportsLivePicture: false)
        XCTAssertTrue(leg.activeGroupID == nil && leg.activePanes.isEmpty && leg.livePicturePlaces.isEmpty && leg.holder != nil)
    }

    private static let multiLivePage = #"""
    <!doctype html><html data-arrival="load"><title>Tilo</title><span id="status"></span><script>
    window.cleanedUp=[];window.holdShow={};window.showResolvers={};
    window.enter=()=>{globalThis.tiloOpen=async el=>{const k=el.dataset.tiloLive;
    if(window.holdShow[k])await new Promise(r=>{window.showResolvers[k]=r;});
    return{semantics:document.createElement('div'),state:()=>({phase:'presented'}),
    actions:()=>[{address:{resource:`chat.workspace/messages/${k}`,action:'show-view'},view:{id:'view',open_action:'show-view'}}],
    invokeAction:async()=>({state:'completed'}),cleanup:async()=>{window.cleanedUp.push(k);},
    picture:async()=>{const c=document.createElement('canvas');c.width=60;c.height=60;c.getContext('2d').fillRect(0,0,60,60);return{width:60,height:60,pngBase64:c.toDataURL('image/png').split(',')[1]};}};};
    document.documentElement.dataset.arrival='done';document.documentElement.dataset.entry='open';
    globalThis.tiloMount={semantics:document.createElement('div'),actions:()=>[],invokeAction:async()=>({state:'completed'})};};
    </script></html>
    """#

    private func openTestEngine() async throws -> (TiloEngine, LiveStage) {
        let site = "https://tilo.test", e = TiloEngine(settings: try ShellSettings(site: site), store: .keepsNothing); e.loads = { _ in }
        let s = LiveStage(engine: e); e.view.loadHTMLString(Self.multiLivePage, baseURL: URL(string: "\(site)/app/"))
        try await waitUntil("enter") { (try? await self.js(e, "return typeof window.enter")) == "function" }
        try await runJS(e, "location.hash = '#/w/ws-1/so.tilo.chat'; enter()")
        try await waitUntil("open") { if case .open = e.state { true } else { false } }
        return (e, s)
    }

    func testDocumentWindowsAndSplitPreviewShareOneEditableMountAcrossKeyChanges() async throws {
        NSApplication.shared.setActivationPolicy(.prohibited)
        let (engine, stage) = try await openTestEngine()
        let slides = makePlace("slides", working: true).thing
        let notes = makePlace("notes", working: true).thing

        func window<V: View>(_ root: V) -> LiveTestWindow {
            let frame = CGRect(x: 0, y: 0, width: 900, height: 600)
            let window = LiveTestWindow(contentRect: frame, styleMask: [.titled, .resizable], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            let host = NSHostingView(rootView: root)
            host.sizingOptions = []
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            return window
        }
        let preview = window(TiloLiveView(slides, on: stage, size: .working))
        defer { preview.contentView = nil; preview.close() }
        preview.focus()
        try await waitUntil("initial slide preview") { engine.view.window === preview && stage.front == slides.id }
        // A local edit must outlive a reparent, including the case where
        // both windows show the same mount and the layout specs are identical.
        try await runJS(engine, """
            const field = document.createElement('textarea');
            field.id = 'edit'; field.value = 'Q4 revision';
            document.querySelector('[data-tilo-live="slides"]').append(field);
            """)
        let large = window(TiloLiveView(slides, on: stage, size: .working))
        defer { large.contentView = nil; large.close() }
        large.focus(after: preview)
        try await waitUntil("slides in normal window") { engine.view.window === large && stage.front == slides.id }
        let notebook = window(TiloLiveView(notes, on: stage, size: .working))
        defer { notebook.contentView = nil; notebook.close() }
        notebook.focus(after: large)
        try await waitUntil("independent Notes editor") { engine.view.window === notebook && stage.front == notes.id }
        large.focus(after: notebook)
        try await waitUntil("return to earlier Slides window") { engine.view.window === large && stage.front == slides.id }
        let group = window(TiloLiveGroupView([notes, slides], on: stage))
        defer { group.contentView = nil; group.close() }
        group.focus(after: large)
        try await waitUntil("both panes back in Assistant") {
            engine.view.window === group && stage.currentPlan.activePanes.map(\.id) == [notes.id, slides.id]
        }
        preview.focus(after: group)
        try await waitUntil("single preview active again") { engine.view.window === preview && stage.front == slides.id }
        large.focus(after: preview)
        try await waitUntil("normal editor after preview") { engine.view.window === large && stage.front == slides.id }
        preview.contentView = nil
        try await waitUntil { stage.places.count == 4 }
        let revision: String? = try await js(engine, "return document.getElementById('edit')?.value")
        let closed: [String]? = try await js(engine, "return window.cleanedUp")
        XCTAssertEqual(revision, "Q4 revision")
        XCTAssertEqual(closed, [])
        XCTAssertTrue(engine.view.window === large)
    }

    func testSingleFlightPicturePullAndMountRaces() async throws {
        let (_, stage) = try await openTestEngine(); stage.picturePullInterval = .zero
        let (a, b, c) = (makePlace("m-a", working: true), makePlace("m-b", offset: 1), makePlace("m-c", offset: 2))
        var (concurrent, maxC, bCalls) = (0, 0, 0)
        var (r1, r2, r3): (CheckedContinuation<Void, Never>?, CheckedContinuation<Void, Never>?, CheckedContinuation<Void, Never>?)
        defer { r1?.resume(); r2?.resume(); r3?.resume() }
        stage.fetchPicture = { id, _ in
            guard id == b.thing.id else { return NSImage(size: NSSize(width: 90, height: 90)) }
            bCalls += 1; let call = bCalls; concurrent += 1; maxC = max(maxC, concurrent); defer { concurrent -= 1 }
            if call == 1 { await withCheckedContinuation { r1 = $0 }; return NSImage(size: NSSize(width: 80, height: 80)) }
            if call == 2 { await withCheckedContinuation { r2 = $0 }; return NSImage(size: NSSize(width: 100, height: 100)) }
            if call == 3 { await withCheckedContinuation { r3 = $0 } }
            return NSImage(size: NSSize(width: 120, height: 120))
        }
        [a, b, c].forEach(stage.registerPlace)
        try await waitUntil { stage.state(of: b.thing) == .livePicture && stage.state(of: c.thing) == .livePicture && r1 != nil }
        for pull in (0..<3).map({ _ in Task { await stage.pullPicture(for: b.thing.id) } }) { await pull.value }; XCTAssertEqual(maxC, 1)
        let resetBefore = stage.pageResetGen, bCloseBefore = stage.closeGenByID[b.thing.id, default: 0]
        stage.updatePlace(a.placeID, size: CGSize(width: 480, height: 320)); stage.unregisterPlace(c.placeID); await stage.close(c.thing.id)
        XCTAssertTrue(stage.pageResetGen == resetBefore && stage.closeGenByID[b.thing.id, default: 0] == bCloseBefore && stage.closeGenByID[c.thing.id, default: 0] > 0)
        r1?.resume(); r1 = nil; try await waitUntil { stage.pictures[b.thing.id]?.size == NSSize(width: 80, height: 80) && r2 != nil }; XCTAssertEqual(maxC, 1)
        await stage.close(b.thing.id); XCTAssertGreaterThan(stage.closeGenByID[b.thing.id, default: 0], bCloseBefore)
        try await waitUntil { stage.state(of: b.thing) == .livePicture && r3 != nil }
        r2?.resume(); r2 = nil; try await Task.sleep(for: .milliseconds(40))
        XCTAssertTrue(stage.pictures[b.thing.id]?.size == NSSize(width: 80, height: 80) && stage.inFlightPictures.contains(b.thing.id))
        r3?.resume(); r3 = nil; try await waitUntil { stage.pictures[b.thing.id]?.size == NSSize(width: 120, height: 120) }

        // Stale show after page reset drops cleanly.
        let (e1, s1) = try await openTestEngine(); let slow = makePlace("m-slow", working: true)
        try await holdAndRegister(e1, s1, slow); s1.resetLiveFeeds(markOffline: true); try await runJS(e1, "window.showResolvers['m-slow']?.()"); try await Task.sleep(for: .milliseconds(80))
        XCTAssertTrue(s1.front == nil && s1.state(of: slow.thing) != .live)

        // Closing unrelated mount keeps opening; self-close runs JS cleanup; close+reopen keeps second mount.
        let (e2, s2) = try await openTestEngine(); let (ma, mb, mc) = (makePlace("m-a", working: true), makePlace("m-b", working: true, offset: 1), makePlace("m-c", offset: 2))
        s2.registerPlace(ma); try await waitUntil { s2.state(of: ma.thing) == .live }
        try await holdAndRegister(e2, s2, mb, waitForLoading: true); s2.unregisterPlace(ma.placeID); await s2.close(ma.thing.id)
        try await runJS(e2, "window.showResolvers['m-b']?.()"); try await waitUntil { s2.state(of: mb.thing) == .live && s2.mounted.contains(mb.thing.id) && s2.front == mb.thing.id }
        try await holdAndRegister(e2, s2, mc, waitForLoading: true); s2.unregisterPlace(mc.placeID); await s2.close(mc.thing.id); try await runJS(e2, "window.showResolvers['m-c']?.()")
        try await waitUntil { (try? await self.js(e2, "return window.cleanedUp.includes('m-c')")) == true }
        let cleanedState: String? = try await js(e2, "return JSON.stringify([window.cleanedUp.includes('m-c'), document.querySelector('[data-tilo-live=\"m-c\"]') === null])")
        XCTAssertTrue(cleanedState == "[true,true]" && !s2.mounted.contains(mc.thing.id) && s2.front == mb.thing.id)

        let (e3, s3) = try await openTestEngine(); let ra = makePlace("m-a", working: true)
        try await holdAndRegister(e3, s3, ra, waitForLoading: true); try await runJS(e3, "window.__firstResolveA = window.showResolvers['m-a']; delete window.showResolvers['m-a']; window.holdShow['m-a'] = false;")
        await s3.close(ra.thing.id); try await waitUntil { s3.state(of: ra.thing) == .live && s3.mounted.contains(ra.thing.id) }
        try await runJS(e3, "window.__firstResolveA?.()"); try await Task.sleep(for: .milliseconds(100))
        let hasLiveA: Bool? = try await js(e3, "return document.querySelector('[data-tilo-live=\"m-a\"]') !== null")
        XCTAssertTrue(hasLiveA == true && s3.state(of: ra.thing) == .live && s3.front == ra.thing.id)

        // Switching mid-mount hides pending element; leave & crash reset feeds.
        let (e4, s4) = try await openTestEngine(); let (ta, tb, tc) = (makePlace("m-a", working: true), makePlace("m-b", working: true, offset: 1), makePlace("m-c", offset: 2))
        try await holdAndRegister(e4, s4, ta); s4.unregisterPlace(ta.placeID); s4.registerPlace(tb); try await waitUntil { s4.state(of: tb.thing) == .live }
        let hiddenStyle: String? = try await js(e4, "const el=document.querySelector('[data-tilo-live=\"m-a\"]');return el?JSON.stringify([el.style.visibility,el.style.pointerEvents,el.style.zIndex,el.style.display]):'missing';")
        XCTAssertEqual(hiddenStyle, #"["hidden","none","10","block"]"#)
        try await runJS(e4, "window.showResolvers['m-a']?.()"); try await Task.sleep(for: .milliseconds(80)); XCTAssertTrue(s4.front == tb.thing.id && s4.state(of: ta.thing) == .asleep)
        s4.registerPlace(tc); try await waitUntil { s4.state(of: tc.thing) == .livePicture }; let genLeave = s4.layoutGen; e4.leave()
        try await waitUntil { s4.front == nil && s4.state(of: tb.thing) == .offline }
        XCTAssertTrue(s4.activeHolderPlace == nil && s4.activeLivePicturePlaces.isEmpty && s4.inFlightPictures.isEmpty && s4.state(of: tc.thing) == .offline && s4.layoutGen > genLeave)

        let (e5, s5) = try await openTestEngine(); s5.registerPlace(ta); try await waitUntil { s5.state(of: ta.thing) == .live }
        let genCrash = s5.layoutGen; e5.webViewWebContentProcessDidTerminate(e5.view)
        try await waitUntil { s5.front == nil && s5.state(of: ta.thing) == .offline }; XCTAssertTrue(s5.inFlightPictures.isEmpty && s5.layoutGen > genCrash)
    }
}
#endif
