#if os(macOS)
import AssistantCore
@testable import AssistantMacContext
import Foundation
import TiloLive
import XCTest

/// No live Mac collectors, account, browser, or credential store.
@MainActor
final class ContextAccessTests: XCTestCase {
    private let route = TiloEngine.State.open(route: "/@site.example/w/one/so.tilo.chat")

    private func session(person: String = "ada", workspace: String = "one", device: String = "mac",
                         site: String = "https://site.example") throws -> MacContextScope {
        try XCTUnwrap(MacContextScope(personID: person, workspaceID: workspace, deviceID: device, site: site, route: route))
    }

    private func receipt(device: String, hash: String = "server-version") throws -> DeviceContextStatusDTO {
        try JSON.object([
            "hasContext": .bool(true), "lifeSummary": .string("A ready profile"),
            "devices": [["deviceId": .string(device), "contentHash": .string(hash),
                         "enabledSources": ["mail", "notes"], "presentSources": ["mail", "notes"]]],
        ]).decode()
    }

    func testOnlyACompleteRevisionFromThisMacAcknowledgesASnapshot() throws {
        let scope = try session()
        XCTAssertFalse(scope.acknowledgesSnapshot(try receipt(device: "phone")))
        for incomplete in ["", "uploading"] {
            XCTAssertFalse(scope.acknowledgesSnapshot(try receipt(device: "mac", hash: incomplete)))
        }
        XCTAssertTrue(scope.acknowledgesSnapshot(try receipt(device: "mac")))
    }

    func testManualSelectionIsScopedAndDoesNotGrantFutureScans() throws {
        let suite = "tilo.test.context-access.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let original = try session()
        original.select([.mail, .notes], in: defaults)
        XCTAssertTrue(original.acknowledgesSnapshot(try receipt(device: "mac")))
        XCTAssertEqual(try session().selected(in: defaults), [.mail, .notes])
        for other in [try session(device: "other-mac"), try session(person: "bo"),
                      try session(workspace: "two"), try session(site: "https://other.example")] {
            XCTAssertEqual(other.selected(in: defaults), Set(MacContextSource.allCases))
        }
        XCTAssertEqual(defaults.persistentDomain(forName: suite)?.keys.sorted(),
                       ["TiloMacContext.https://site.example.mac.ada:one.selected"])
    }

    func testRetiringInferredAccessPreservesTheOwnerAndUnfinishedReview() throws {
        let suite = "tilo.test.context-learning.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let key = "TiloMacContext.https://site.example.mac.ada:one"
        let other = "TiloMacContext.https://site.example.mac.ada:two"
        for prefix in [key, other] {
            defaults.set(["mail"], forKey: prefix + ".scanned")
            defaults.set("previous", forKey: prefix + ".baseHash")
        }
        let first = try session()
        first.select([.notes], in: defaults)
        first.rememberAttempt(["mac": "server-version"], in: defaults)
        first.recordReceipt(5, in: defaults)
        first.rememberContinue(["mac": "previous"], in: defaults)
        let reopened = try session()
        reopened.retireAutomaticScans(in: defaults)
        XCTAssertNil(defaults.object(forKey: key + ".scanned"))
        XCTAssertNil(defaults.object(forKey: key + ".baseHash"))
        XCTAssertEqual(defaults.stringArray(forKey: other + ".scanned"), ["mail"])
        XCTAssertEqual(defaults.string(forKey: other + ".baseHash"), "previous")
        XCTAssertEqual(reopened.selected(in: defaults), [.notes])
        XCTAssertEqual(reopened.attempt(in: defaults), ["mac": "server-version"])
        XCTAssertTrue(reopened.matchesReceipt(5, in: defaults))
        XCTAssertFalse(reopened.matchesReceipt(4, in: defaults))
        XCTAssertEqual(defaults.dictionary(forKey: key + ".continued") as? [String: String], ["mac": "previous"])
    }

    func testWorkCannotFinishInAnotherSessionEvenAtTheSameAddress() throws {
        let original = try session()
        XCTAssertTrue(original.matches(route))
        XCTAssertFalse(original.matches(.away))
        XCTAssertFalse(original.matches(.open(route: "/w/two/so.tilo.chat")))
        XCTAssertFalse(try session(workspace: "two").matches(route))
        XCTAssertNotEqual(try session(), original)
        XCTAssertNil(MacContextScope(personID: " ", workspaceID: "one", deviceID: "mac", site: "site", route: route))
        XCTAssertNil(MacContextScope(personID: "ada", workspaceID: "", deviceID: "mac", site: "site", route: route))
    }

    func testFindingMCPsPreservesManualSetupAndLeavesNewServicesDisconnected() throws {
        let custom = MacMCPConnectionItem(id: "added", name: "Private CI", address: "https://ci.example/mcp",
                                          source: "Added by address", status: .connected, connectionId: "ci")
        let live: PersonConnection = try JSON.object([
            "id": .string("ci"), "address": .string(custom.address), "state": .string("ready"),
        ]).decode()
        let found = MacMCPConnectionItem(id: "git", name: "Forge", address: "https://git.example/mcp", source: "Project")
        let token = MacMCPConnectionItem(id: "notes", name: "Notes", address: "https://notes.example/mcp",
                                         source: "Project", requiresCredentials: true)
        let items = MacContextCoordinator.discoveredConnections([found, custom, token], keeping: [custom], live: [live])
        XCTAssertEqual(items.map(\.status), [.connected, .discovered, .needsToken])
        XCTAssertEqual(items.map(\.connectionId), ["ci", nil, nil])
        XCTAssertEqual(items.first?.source, custom.source)
        let rescan = MacContextCoordinator.discoveredConnections([], keeping: items, live: nil)
        XCTAssertEqual(rescan, [custom])
    }

    func testFindingADeveloperLoginDoesNotStageItForImport() {
        let item = MacDevAuthItem(id: "git", kind: .gitHTTPS, label: "Git", places: ["https://git.example"])
        let local = MacMigration.LocalDevAuthCandidate(item: item, fileURL: URL(fileURLWithPath: "/fixture"),
            secretKind: "login", username: "ada", sentIn: "", rawSecret: "fixture-only", isEncryptedSSH: false)
        let shown = MacContextCoordinator.DiscoveredKey(local)
        XCTAssertEqual(shown.item.status, .discovered)
        XCTAssertNil(shown.item.vaultRef)
        XCTAssertNil(shown.encryptedKey)
    }
}
#endif
