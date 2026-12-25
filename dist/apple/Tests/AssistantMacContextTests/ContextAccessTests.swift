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

    func testSkippingSetupAndRemoteProfilesCannotAuthorizeLocalSync() throws {
        let suite = "tilo.test.context-access.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let original = try session()
        defaults.set([original.key], forKey: "TiloMacContextOnboardedWorkspaces")
        defaults.set([original.key: "old hash"], forKey: "TiloMacContextLastHashesByWorkspace")
        original.select([.mail, .notes], in: defaults)
        XCTAssertFalse(original.allowsBackground([.mail], in: defaults))
        original.recordLocalScan([.mail, .notes], response: try receipt(device: "phone"), in: defaults)
        XCTAssertFalse(original.allowsBackground([.mail], in: defaults))

        original.recordLocalScan([.mail, .notes], response: try receipt(device: "mac"), in: defaults)
        let again = try session()
        XCTAssertEqual(again.baseHash(in: defaults), "server-version")
        XCTAssertTrue(again.allowsBackground(again.selected(in: defaults), in: defaults))
        XCTAssertFalse(again.allowsBackground([.mail, .files], in: defaults))
        for other in [try session(device: "other-mac"), try session(person: "bo"),
                      try session(workspace: "two"), try session(site: "https://other.example")] {
            XCTAssertFalse(other.allowsBackground([.mail], in: defaults))
        }
        again.revoke(.notes, in: defaults)
        XCTAssertFalse(again.allowsBackground([.notes], in: defaults))
        XCTAssertTrue(again.allowsBackground([.mail], in: defaults))
        again.revoke(nil, in: defaults)
        XCTAssertNil(again.baseHash(in: defaults))
        XCTAssertFalse(original.allowsBackground([.mail], in: defaults))
    }

    func testOnlyAConfirmedLocalRevisionCanEnableBackgroundDeltas() throws {
        let suite = "tilo.test.context-base.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let scope = try session()
        for incomplete in ["", "uploading"] {
            XCTAssertFalse(scope.recordLocalScan([.mail], response: try receipt(device: "mac", hash: incomplete), in: defaults))
            XCTAssertFalse(scope.allowsBackground([.mail], in: defaults))
        }
        XCTAssertTrue(scope.recordLocalScan([.mail, .files], response: try receipt(device: "mac"), in: defaults))
        XCTAssertTrue(scope.allowsBackground([.mail], in: defaults))
        XCTAssertFalse(scope.allowsBackground([.files], in: defaults))
        XCTAssertTrue(scope.acknowledge(try receipt(device: "mac", hash: "next"), in: defaults))
        XCTAssertEqual(scope.baseHash(in: defaults), "next")
        XCTAssertNil(try session(site: "https://other.example").baseHash(in: defaults))
        XCTAssertFalse(scope.acknowledge(try receipt(device: "phone"), in: defaults))
        XCTAssertFalse(scope.allowsBackground([.mail], in: defaults))
    }

    func testLearningFromSavedDataCannotResumeLocalCollectionOnRestart() throws {
        let suite = "tilo.test.context-learning.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let first = try session()
        XCTAssertTrue(first.recordLocalScan([.notes], response: try receipt(device: "mac"), in: defaults))
        XCTAssertTrue(first.allowsBackground([.notes], in: defaults))
        first.rememberAttempt(["mac": "server-version"], in: defaults)
        XCTAssertFalse(try session().allowsBackground([.notes], in: defaults))
        first.confirmLearning(in: defaults)
        let reopened = try session()
        XCTAssertFalse(reopened.allowsBackground([.notes], in: defaults))
        XCTAssertTrue(reopened.acknowledge(try receipt(device: "mac"), in: defaults))
        XCTAssertFalse(reopened.allowsBackground([.notes], in: defaults))
        XCTAssertTrue(reopened.recordLocalScan([.notes], response: try receipt(device: "mac", hash: "new"), in: defaults))
        XCTAssertTrue(reopened.allowsBackground([.notes], in: defaults))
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
