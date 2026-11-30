#if os(macOS)
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import XCTest

@MainActor
final class UpgradeTests: XCTestCase {
    func testSignOutWipesThumbnailsAndFirstWaitingOrdering() async {
        let folder = URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory).appending(path: "tilo-thumb-check-\(UUID().uuidString)", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: folder) }
        let cache = SnapshotCache(file: folder.appending(path: "snapshot.json"))
        cache.thumbnailStore.save(id: "artifact-1", data: Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x01, 0x02]))
        await cache.thumbnailStore.flush()
        XCTAssertNotNil(cache.thumbnailStore.loadData(id: "artifact-1"))
        let m0 = AssistantModel(source: Drawing.source(), snapshots: cache); await m0.prime()
        m0.signOut(); await cache.thumbnailStore.flush()
        XCTAssertTrue(cache.thumbnailStore.loadData(id: "artifact-1") == nil && !FileManager.default.fileExists(atPath: cache.thumbnailStore.directory.path))

        var c = Drawing.content()
        c.tasks = [AssistantTask(id: "review-1", title: "Review draft", state: .readyForReview, item: "maya"),
                   AssistantTask(id: "ask-1", title: "Pick version", state: .needsInput, item: "rundown-1")]
        let model = AssistantModel(source: MemorySource(c, now: { Drawing.now }), snapshots: cacheOfTheCheck())
        await model.prime(); model.showsPanel = true
        XCTAssertTrue(model.openFirstWaiting() && model.place == .chat(.main) && model.shownItem == "rundown-1" && !model.showsPanel)

        let (done, back, wait) = (SinceLeft.Line(id: "d", words: "Done", item: "maya", state: .done),
                                  SinceLeft.Line(id: "b", words: "Back", item: "dima", state: .takenBack),
                                  SinceLeft.Line(id: "w", words: "Wait", item: "rundown-1", state: .waiting))
        XCTAssertEqual(model.firstWaitingTarget(preferring: [done, back, wait]), .item("rundown-1", .main))

        var fb = MemorySource.Content(); fb.session = .signedIn(Drawing.person); fb.tasks = [AssistantTask(id: "orphan", title: "Check", state: .readyForReview)]
        let fm = AssistantModel(source: MemorySource(fb, now: { Drawing.now }), snapshots: cacheOfTheCheck())
        await fm.prime(); fm.showsPanel = false
        XCTAssertTrue(fm.firstWaitingTarget(preferring: [done, back]) == nil && !fm.openFirstWaiting() && fm.showsPanel && fm.panelTab == .active)
    }
}
#endif
