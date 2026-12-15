#if os(macOS)
import AppKit
@testable import TiloLive
import XCTest

final class LiveThingTests: XCTestCase {
    func testAReferenceNamesAnAppOnARecordOrAMessagesView() {
        let document = LiveThing(id: "m1", title: "Report", reference: "record:so.tilo.word-processor:uuid:1f0e-22")
        XCTAssertEqual(document?.content, .record(app: "so.tilo.word-processor", record: "uuid:1f0e-22"))
        XCTAssertEqual(document?.reference, "record:so.tilo.word-processor:uuid:1f0e-22")
        let between = #"direct:[{"person":"ad"},{"agent":"assistant"}]"#
        let view = LiveThing(id: "m2", title: "Tasks", reference: "view:m2:\(between)")
        XCTAssertEqual(view?.content, .messageView(message: "m2", conversation: between))
        XCTAssertEqual(view?.reference, "view:m2:\(between)")
        for words in ["", "record:", "record:so.tilo.notes", "record::uuid:1", "record:so.tilo.notes:", "https://tilo.sh/#/me",
                      "view:", "view:m2", "view::c_chat", "view:m2:", "other:m2:c_chat"] {
            XCTAssertNil(LiveThing(id: "m", title: "", reference: words), words)
        }
    }

    func testEverySentenceOfALiveThingsPlaceHasItsWords() {
        for words in [LiveWords.loading, .offline, .failed, .showLive, .openInTilo, .tryAgain, .notOffered] {
            XCTAssertFalse(words.english.isEmpty)
            XCTAssertTrue(words.rawValue.hasPrefix("live-"))
            XCTAssertEqual(words.said, words.english)
        }
    }
}

@MainActor
final class LiveStageTests: XCTestCase {
    private static let testPage = #"""
    <!doctype html><html data-arrival="load"><title>Tilo</title><body style="background:#2a3fd1;margin:0;height:100vh"></body><script>
    window.resolvers={};window.enter=()=>{globalThis.tiloOpen=async(_el,what)=>{if(what&&what.record==='doc-slow')await new Promise(r=>{window.resolvers['doc-slow']=r;});return{semantics:document.createElement('div'),state:()=>({phase:'presented'}),actions:()=>[],invokeAction:async()=>({state:'completed'}),cleanup:async()=>{}};};document.documentElement.dataset.arrival='done';document.documentElement.dataset.entry='open';globalThis.tiloMount={semantics:document.createElement('div'),actions:()=>[],invokeAction:async()=>({state:'completed'})};};
    </script></html>
    """#

    private func openTestEngine(host: NSView? = nil) async throws -> (TiloEngine, LiveStage) {
        let engine = TiloEngine(settings: try .init(site: "https://tilo.test"), store: .keepsNothing); engine.loads = { _ in }
        let stage = LiveStage(engine: engine); if let host { stage.stand(in: host) }
        engine.view.loadHTMLString(Self.testPage, baseURL: URL(string: "https://tilo.test/app/"))
        for _ in 0..<240 where (try? await engine.view.callAsyncJavaScript("return typeof window.enter", arguments: [:], in: nil, contentWorld: .page)) as? String != "function" { try await Task.sleep(for: .milliseconds(25)) }
        _ = try await engine.view.callAsyncJavaScript("location.hash = '#/w/ws-1/so.tilo.chat'; enter()", arguments: [:], in: nil, contentWorld: .page)
        for _ in 0..<240 { if case .open = engine.state { return (engine, stage) }; try await Task.sleep(for: .milliseconds(25)) }
        XCTFail("engine did not open"); return (engine, stage)
    }

    private func doc(_ id: String) -> LiveThing { LiveThing(id: "record:so.tilo.word-processor:\(id)", title: id, .record(app: "so.tilo.word-processor", record: id)) }

    func testOnlyTheExactPresentedRecordInTheWorkingWindowIsCurrent() async throws {
        let (engine, stage) = try await openTestEngine()
        let frame = NSRect(x: 0, y: 0, width: 560, height: 360)
        let window = NSWindow(contentRect: frame, styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let view = NSView(frame: frame)
        window.contentView = view
        defer { window.contentView = nil; window.close() }
        let document = doc("doc-3"), place = UUID()
        let script = #"""
            globalThis.tiloOpen = async (_, what) => {
                const state = {phase: 'presented', app: what.app, record: what.record};
                window.move = record => { state.record = record; what.onStatus(state); };
                window.protect = () => { state.captureProtected = true; what.onStatus(state); };
                return {state: () => state, cleanup: async () => {}};
            };
            """#
        _ = try await engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page)
        stage.registerPlace(.init(placeID: place, thing: document, size: frame.size, working: true))
        stage.stand(in: view, for: place)
        await stage.waitUntilSettled(document.id)
        @MainActor func active() -> UUID? { stage.activeDocument(document.id, inWindow: window.windowNumber)?.identity }
        let original = try XCTUnwrap(active())
        XCTAssertNil(stage.activeDocument(document.id, inWindow: window.windowNumber + 1))
        XCTAssertNil(stage.activeDocument(doc("doc-4").id, inWindow: window.windowNumber))
        _ = try await engine.view.callAsyncJavaScript("window.move('doc-4')", arguments: [:], in: nil, contentWorld: .page)
        XCTAssertNil(active())
        _ = try await engine.view.callAsyncJavaScript("window.move('doc-3')", arguments: [:], in: nil, contentWorld: .page)
        let returned = try XCTUnwrap(active())
        XCTAssertNotEqual(original, returned)
        _ = try await engine.view.callAsyncJavaScript("window.protect()", arguments: [:], in: nil, contentWorld: .page)
        XCTAssertNil(active())
        stage.unregisterPlace(place)
        XCTAssertNil(active())
        await stage.close(document.id)
    }

    func testAThingThatCannotBeShownSaysWhy() async throws {
        let stage = LiveStage(engine: TiloEngine(settings: try .init(site: "https://tilo.test"), store: .keepsNothing))
        let view = LiveThing(id: "v", title: "Tasks", .messageView(message: "m2", conversation: "c_chat"))
        await stage.bring(view); XCTAssertTrue(stage.state(of: view) == .offline && stage.sizes[view.id] == nil)
        let d = LiveThing(id: "d", title: "Report", .record(app: "so.tilo.word-processor", record: "uuid:1"))
        XCTAssertEqual(stage.state(of: d), .asleep); await stage.bring(d); XCTAssertTrue(stage.state(of: d) == .offline && stage.front == nil)
    }

    func testSnapshotGuardOvertakenBringIsolationAndStandTransfer() async throws {
        // Snapshot guard rejects restView & tiny bounds and preserves good thumbnail.
        let (engine, stage) = try await openTestEngine()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 400), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 640, height: 400))
        let (restV, realV, tinyV, newV) = (NSView(frame: NSRect(x: 0, y: 0, width: 1, height: 1)), NSView(frame: NSRect(x: 0, y: 0, width: 320, height: 240)),
                                           NSView(frame: NSRect(x: 0, y: 0, width: 20, height: 20)), NSView(frame: NSRect(x: 320, y: 0, width: 320, height: 240)))
        [restV, realV, tinyV, newV].forEach(root.addSubview); window.contentView = root
        defer { window.contentView = nil; window.close() }

        stage.rests(in: restV); XCTAssertFalse(stage.canCaptureSnapshot)
        restV.frame = NSRect(x: 0, y: 0, width: 300, height: 300); engine.view.frame = restV.bounds; XCTAssertFalse(stage.canCaptureSnapshot)
        stage.stand(in: tinyV); XCTAssertFalse(stage.canCaptureSnapshot)
        stage.stand(in: realV); XCTAssertTrue(stage.canCaptureSnapshot)
        stage.leaves(realV); XCTAssertFalse(stage.canCaptureSnapshot)
        stage.storeThumbnail(NSImage(size: NSSize(width: 240, height: 180)), for: doc("doc-1").id)
        stage.storeThumbnail(NSImage(size: NSSize(width: 1, height: 1)), for: doc("doc-1").id)
        XCTAssertEqual(stage.pictures[doc("doc-1").id]?.size, NSSize(width: 240, height: 180))

        // Overtaken bring clears isBringing and resets slow doc to asleep.
        let (slow, fast) = (doc("doc-slow"), doc("doc-fast"))
        stage.wants(slow); let firstBring = Task { await stage.bring(slow) }
        for _ in 0..<240 {
            let ready = (try? await engine.view.callAsyncJavaScript("return typeof window.resolvers['doc-slow']", arguments: [:], in: nil, contentWorld: .page)) as? String == "function"
            if ready && stage.isBringing && stage.state(of: slow) == .loading { break }
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertTrue(stage.isBringing); await stage.bring(fast); XCTAssertEqual(stage.front, fast.id)
        _ = try await engine.view.callAsyncJavaScript("window.resolvers['doc-slow']?.()", arguments: [:], in: nil, contentWorld: .page)
        await firstBring.value
        XCTAssertTrue(!stage.isBringing && !stage.isShowing(slow) && !stage.isComing(slow) && stage.state(of: slow) == .asleep && stage.front == fast.id && stage.state(of: fast) == .live)

        // Never-shown card never returns another document's remembered picture.
        let (docA, docB, neverShown) = (doc("doc-a"), doc("doc-b"), doc("doc-never"))
        stage.stand(in: realV); stage.tookPicture(); stage.wants(docB)
        for _ in 0..<100 where stage.picture(of: docB) == nil { try await Task.sleep(for: .milliseconds(25)) }
        XCTAssertTrue(stage.picture(of: docB) != nil && stage.state(of: neverShown) == .asleep && stage.picture(of: neverShown) == nil)
        await stage.bring(docA); XCTAssertNil(stage.picture(of: neverShown))

        // stand transfers activePlace so old card rest does not sleep live document.
        let (shared, oldPlace, newPlace) = (doc("doc-same"), UUID(), UUID())
        await stage.bring(shared, for: oldPlace); stage.stand(in: realV, for: oldPlace); stage.stand(in: newV, for: newPlace)
        XCTAssertTrue(engine.view.superview === newV)
        stage.leaves(realV); await stage.rest(shared.id, from: oldPlace)
        XCTAssertTrue(stage.front == shared.id && stage.state(of: shared) == .live && engine.view.superview === newV)
        await stage.rest(shared.id, from: newPlace)
        XCTAssertTrue(stage.front == nil && stage.state(of: shared) == .asleep)
    }
}
#endif
