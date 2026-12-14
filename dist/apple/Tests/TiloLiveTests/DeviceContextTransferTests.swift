import Foundation
@testable import TiloLive
import XCTest

/// Exercise the requests sent to assistant.context#sync without a device, account or network.
@MainActor
final class DeviceContextTransferTests: XCTestCase {
    private let limit = 1_400

    private func scan() -> SyncDeviceContextPayload {
        let excerpt = String(repeating: "🌱", count: 192)
        var sections = DeviceContextSectionsPayload()
        sections.notes = [.init(title: "Plan", folder: "Work", modifiedIso: "", excerpt: excerpt)]
        sections.files = [.init(name: "Plan", kind: "text", folder: "Work", modifiedIso: "", detail: excerpt)]
        sections.aiChats = [.init(contentHash: "one", source: "fixture", project: "Plan", dateIso: "",
                                  preview: "A question", fullText: excerpt)]
        return SyncDeviceContextPayload(deviceId: "fixture", deviceName: "Mac", platform: "macos", osVersion: "test",
                                        contentHash: String(repeating: "a", count: 64), enabledSources: ["files", "notes"],
                                        clearDisabled: true, sections: sections)
    }

    private func status(_ number: Int) throws -> DeviceContextStatusDTO {
        try JSON.object(["lifeSummary": .string("response \(number)")]).decode()
    }

    func testSingleRequestKeepsOriginalShapeAtExactLimit() async throws {
        let payload = scan()
        let bytes = try JSONEncoder().encode(payload)
        var requests: [[String: JSON]] = []
        let answer = try await payload.upload(limit: bytes.count) { input in
            requests.append(input)
            return try self.status(requests.count)
        }
        XCTAssertEqual(requests, [try JSONDecoder().decode([String: JSON].self, from: bytes)])
        XCTAssertNil(requests.first?["transfer"])
        XCTAssertEqual(answer.lifeSummary, "response 1")
    }

    func testWholeSectionsTravelOnceWithOneIdentityAndOneFinalHash() async throws {
        let payload = scan()
        var requests: [[String: JSON]] = []
        let answer = try await payload.upload(limit: limit) { input in
            requests.append(input)
            return try self.status(requests.count)
        }
        XCTAssertEqual(requests.count, 3)
        let id = try XCTUnwrap(requests.first?["transfer"]?["id"]?.string)
        XCTAssertNotNil(UUID(uuidString: id))
        var received: [String: JSON] = [:]
        for (i, input) in requests.enumerated() {
            XCTAssertEqual(input["transfer"], ["id": .string(id), "index": .number(Double(i)), "count": 3])
            XCTAssertLessThanOrEqual(try JSONEncoder().encode(input).count, limit)
            XCTAssertEqual(input["deviceId"], "fixture")
            XCTAssertEqual(input["enabledSources"], ["files", "notes"])
            XCTAssertEqual(input["clearDisabled"], .bool(i == 0))
            XCTAssertEqual(input["contentHash"], .string(i == 2 ? payload.contentHash : "uploading"))
            let group = try XCTUnwrap(input["sections"]?.object)
            XCTAssertFalse(group.isEmpty)
            for (name, value) in group {
                XCTAssertNil(received.updateValue(value, forKey: name))
            }
        }
        XCTAssertEqual(JSON.object(received), try JSON.encode(payload.sections))
        XCTAssertEqual(answer.lifeSummary, "response 3")
    }

    func testHeaderCanForceSplitAndADeltaNeverClearsOtherSources() async throws {
        var payload = scan()
        payload.clearDisabled = false
        payload.baseHash = "the-host-digest"
        let bound = try JSONEncoder().encode(payload).count - 1
        var requests: [[String: JSON]] = []
        _ = try await payload.upload(limit: bound) { input in
            requests.append(input)
            return try self.status(requests.count)
        }
        XCTAssertEqual(requests.count, 2)
        for request in requests {
            XCTAssertLessThanOrEqual(try JSONEncoder().encode(request).count, bound)
            XCTAssertEqual(request["clearDisabled"], false)
            XCTAssertEqual(request["baseHash"], "the-host-digest")
        }
    }

    func testMultipartTransferPreservesExplicitEmptySections() async throws {
        var payload = scan()
        payload.enabledSources = ["profile", "contacts", "calendar", "reminders", "messages",
                                  "notes", "mail", "browsing", "apps", "files"]
        payload.sections.profile = .init()
        payload.sections.contacts = []
        payload.sections.calendar = .init()
        payload.sections.reminders = []
        payload.sections.messages = []
        payload.sections.mail = []
        payload.sections.browsing = .init()
        payload.sections.apps = .init()
        var received: [String: JSON] = [:]
        _ = try await payload.upload(limit: limit) { input in
            let sections = try XCTUnwrap(input["sections"]?.object)
            XCTAssertFalse(sections.isEmpty)
            for (key, value) in sections { XCTAssertNil(received.updateValue(value, forKey: key)) }
            return try self.status(1)
        }
        XCTAssertEqual(JSON.object(received), try JSON.encode(payload.sections))
    }

    func testRefusalStopsBeforeCommitAndRetryStartsANewTransfer() async throws {
        let payload = scan()
        var failed: [[String: JSON]] = []
        do {
            _ = try await payload.upload(limit: limit) { input in
                failed.append(input)
                guard failed.count < 2 else { throw TiloEngine.Problem.notOpen }
                return try self.status(failed.count)
            }
            XCTFail("The failed upload should have stopped")
        } catch TiloEngine.Problem.notOpen {}
        XCTAssertEqual(failed.count, 2)
        XCTAssertTrue(failed.allSatisfy { $0["contentHash"] == "uploading" })

        var retried: [[String: JSON]] = []
        _ = try await payload.upload(limit: limit) { input in
            retried.append(input)
            return try self.status(retried.count)
        }
        XCTAssertNotEqual(retried.first?["transfer"]?["id"], failed.first?["transfer"]?["id"])
        XCTAssertEqual(retried.first?["transfer"]?["index"], 0)
        XCTAssertEqual(retried.last?["contentHash"], .string(payload.contentHash))
    }

    func testCancellationStopsBeforeNextBatch() async throws {
        var sent = 0
        let attempt = Task { @MainActor in
            try await self.scan().upload(limit: self.limit) { _ in
                sent += 1
                withUnsafeCurrentTask { $0?.cancel() }
                return try self.status(sent)
            }
        }
        do {
            _ = try await attempt.value
            XCTFail("A cancelled upload must not send the final hash")
        } catch is CancellationError {}
        XCTAssertEqual(sent, 1)
    }

    func testOversizedSectionRefusedBeforeSendingEarlierBatches() async throws {
        var payload = scan()
        payload.sections.aiChats?[0].fullText = String(repeating: "x", count: limit)
        do {
            _ = try await payload.upload(limit: limit) { _ in
                XCTFail("An impossible transfer should not start")
                return try self.status(1)
            }
            XCTFail("An entire section must fit in one request")
        } catch TiloEngine.Problem.refused(let code, _) {
            XCTAssertEqual(code, "invalid_request")
        }
    }

    func testSectionLimitAppliesEvenWhenEntirePayloadFitsInOneRequest() async throws {
        var payload = scan()
        payload.sections.notes?[0].excerpt = String(repeating: "a", count: 513 * 1024)
        XCTAssertLessThan(try JSONEncoder().encode(payload).count, 540 * 1024)
        do {
            _ = try await payload.upload { _ in
                XCTFail("The host cannot store this section")
                return try self.status(1)
            }
            XCTFail("An oversized section must be refused")
        } catch TiloEngine.Problem.refused(let code, _) {
            XCTAssertEqual(code, "invalid_request")
        }
    }
}
