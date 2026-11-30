import os
import XCTest
@testable import ShellCore

final class ThumbnailStoreTests: XCTestCase {
    private let png = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])

    private func withTempStore(limit: Int = ThumbnailStore.defaultLimit, _ body: (ThumbnailStore, URL) async throws -> Void) async throws {
        let dir = URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory).appending(path: "tilo-shellcore-thumb-\(UUID().uuidString)", directoryHint: .isDirectory)
        defer { try? FileManager.default.removeItem(at: dir) }
        try await body(ThumbnailStore(directory: dir, limit: limit), dir)
    }

    func testRoundTripSpecialLongIDsPruningAndRemoveAll() async throws {
        // Normal & special-character IDs round-trip without index.json.
        try await withTempStore { store, dir in
            let ids = ["artifact-1", "../sheet:2026/Q3?draft", "record:so.tilo.notes:uuid:1f0e-22/sub#frag", "view:msg_1:direct:[{\"person\":\"ad\"}]", "café-🚀-日本語"]
            XCTAssertTrue(ThumbnailStore.safeID("") == "_" && ThumbnailStore.decodeSafeID("_") == nil && ThumbnailStore.decodeSafeID("") == nil)
            for (i, id) in ids.enumerated() {
                let safe = ThumbnailStore.safeID(id)
                XCTAssertTrue(!safe.contains("/") && !safe.contains("..") && !safe.contains(":") && ThumbnailStore.decodeSafeID(safe) == id)
                store.save(id: id, data: png + Data([UInt8(i)]))
            }
            store.save(id: "empty-payload", data: Data()); await store.flush()
            let all = store.loadAllData()
            XCTAssertTrue(all.count == ids.count && store.loadData(id: "empty-payload") == nil)
            for (i, id) in ids.enumerated() {
                let expected = png + Data([UInt8(i)])
                XCTAssertTrue(store.loadData(id: id) == expected && all[id] == expected && FileManager.default.fileExists(atPath: store.url(for: id).path))
            }
            XCTAssertFalse(FileManager.default.fileExists(atPath: dir.appending(path: "index.json").path))
        }

        // Long IDs (>180B) hash cleanly without collision and update index.json on wipe.
        try await withTempStore { store, _ in
            let prefix = String(repeating: "segment/with:special?chars-", count: 10)
            let (longA, longB) = ("\(prefix)alpha-tail", "\(prefix)beta-tail")
            let (stemA, stemB) = (ThumbnailStore.safeID(longA), ThumbnailStore.safeID(longB))
            XCTAssertTrue(stemA.hasPrefix("sha-") && stemB.hasPrefix("sha-") && stemA.count == 68 && stemA != stemB && ThumbnailStore.decodeSafeID(stemA) == nil)
            let (dA, dB, dC) = (png + Data([0xAA]), png + Data([0xBB]), png + Data([0xCC]))
            store.save(id: longA, data: dA); store.save(id: longB, data: dB); store.save(id: "short-id", data: dC); await store.flush()
            XCTAssertTrue(store.loadData(id: longA) == dA && store.loadData(id: longB) == dB && store.loadAllData() == [longA: dA, longB: dB, "short-id": dC])
            store.wipe(ids: [longA]); await store.flush()
            XCTAssertEqual(store.loadAllData(), [longB: dB, "short-id": dC])
        }

        // Pruning enforces limit and removes empty index.json.
        try await withTempStore(limit: 3) { store, dir in
            let oldest = String(repeating: "very-long-id-component-", count: 12) + "0"
            store.save(id: oldest, data: png + Data([0])); try await Task.sleep(for: .milliseconds(25))
            for i in 1...4 { store.save(id: "item-\(i)", data: png + Data([UInt8(i)])); try await Task.sleep(for: .milliseconds(25)) }
            await store.flush()
            XCTAssertEqual(Set(store.loadAllData().keys), ["item-2", "item-3", "item-4"])
            XCTAssertTrue(store.loadData(id: oldest) == nil && store.loadData(id: "item-1") == nil)
            XCTAssertFalse(FileManager.default.fileExists(atPath: dir.appending(path: "index.json").path))
        }

        // removeAll wipes & notifies; removeAll(notify: false) stays silent.
        try await withTempStore { store, dir in
            store.save(id: "doc-1", data: png + Data([1])); await store.flush()
            XCTAssertNotNil(store.loadData(id: "doc-1"))
            let expect = expectation(forNotification: ThumbnailStore.thumbnailsDidForgetNotification, object: store)
            store.removeAll(); await fulfillment(of: [expect], timeout: 2.0); await store.flush()
            XCTAssertTrue(store.loadData(id: "doc-1") == nil && !FileManager.default.fileExists(atPath: dir.path))

            store.save(id: "doc-2", data: png + Data([2])); await store.flush()
            let silent = OSAllocatedUnfairLock(initialState: false)
            let token = NotificationCenter.default.addObserver(forName: ThumbnailStore.thumbnailsDidForgetNotification, object: store, queue: nil) { _ in silent.withLock { $0 = true } }
            defer { NotificationCenter.default.removeObserver(token) }
            store.removeAll(notify: false); await store.flush()
            XCTAssertTrue(!silent.withLock { $0 } && !FileManager.default.fileExists(atPath: dir.path))
        }
    }
}
