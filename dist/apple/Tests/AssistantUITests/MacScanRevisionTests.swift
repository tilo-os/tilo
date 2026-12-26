#if os(macOS)
import AssistantCore
@testable import AssistantMacContext
@testable import AssistantTilo
import ShellCore
@testable import TiloLive
import WebKit
import XCTest

/// The real coordinator, document-start script, native entry and page peer.
/// Only the collector and the peer's in-memory session are fixtures.
@MainActor
final class MacScanRevisionTests: XCTestCase {
    private let suite = "tilo.scan." + UUID().uuidString
    private let owner = String(repeating: "7d", count: 32)
    private let revision = String(repeating: "0bc9", count: 16)
    private var engine: TiloEngine!
    private var coordinator: MacContextCoordinator!
    private var primary = true
    private var source: TiloSource?

    override func tearDown() async throws {
        coordinator?.suspend()
        source = nil
        engine?.leave()
        UserDefaults.standard.removePersistentDomain(forName: suite)
    }

    private func open(_ sources: [String] = ["reminders"], version: Int = 3, roster: Bool = false, oldPage: Bool = false) async throws {
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.set("studio", forKey: "TiloMacContextDeviceId")
        defaults.set(sources, forKey: "TiloMacContextEnabledSources")
        let site = "https://tilo.test"
        engine = TiloEngine(settings: try ShellSettings(site: site), store: .keepsNothing)
        engine.loads = { _ in }
        coordinator = MacContextCoordinator(engine: engine, defaults: defaults) { XCTAssertFalse($0.localStarted) }
        if roster {
            source = TiloSource(engine: engine, mainChat: .assistant, livesInOwn: false, defaults: defaults)
            source?.macContextCoordinator = coordinator
        }
        engine.view.loadHTMLString("""
            <!doctype html><html>
            <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline' data:">
            <script type="importmap">\(try MacAnalysisPeer.imports.get())</script>
            <span id="status"></span><div id="semantics"></div>
            <script type="module">
            window.tiloMount = {semantics:document.getElementById('semantics')};
            const person = '\(owner)', workspace = 'press';
            const unknown = () => { throw Error('unanswered'); };
            const primary = {id:'studio-assistant'};
            window.records = {full:\(version), sent:[], created:true, oldPage:\(oldPage)};
            if (records.full === 3) records.revision = 'a'.repeat(64);
            const empty = {devices:[],hasContext:false,lifeSummary:'',distillationPending:false,briefingReady:false,introHeld:false};
            const done = value => ({output:{value}});
            const device = {async invoke({provider,address:{resource,action}}, args) {
              if (provider !== 'so.tilo.assistant' || resource !== 'assistant.context') return unknown();
              if (action === 'status' && records.offline && records.sent.length) return unknown();
              if (action === 'status' && args === null) return done({...(records.inventory ?? empty), scanRevision:records.revision});
              if (action === 'distill' && typeof args.holdIntro === 'boolean' && Object.keys(args).length === 1) {
                if (records.inventory) {
                  records.inventory.introHeld = args.holdIntro;
                  return done(records.inventory);
                }
                return done({...empty,introHeld:args.holdIntro,scanRevision:'c'.repeat(64)});
              }
              if (action === 'analysis-offer' && args.checkNoteOrigin === 'appleNotes' && !records.denyOrigin)
                return done({state:'noteOriginSupported',version:3,noteOrigin:'appleNotes'});
              if (action !== 'sync') return unknown();
              records.sent.push(args);
              if (records.refuseFinal && args.transfer?.index === 1) return {rejected:{Refused:{reason:'Phone review started'}}};
              if (records.acknowledge) return done(records.acknowledge(args));
              if (records.lost) return unknown();
              if (records.change) records.revision = 'd'.repeat(64);
              if (records.retire) records.retired = true;
              return done({...empty,scanRevision:records.badReply ? null : 'e'.repeat(64)});
            }};
            \(MacAnalysisPeer.start)
            location.hash = '#/w/press/so.tilo.chat';
            Object.assign(document.documentElement.dataset,{arrival:'done',entry:'open'});
            </script></html>
            """, baseURL: URL(string: site + "/app/"))
        let deadline = ContinuousClock.now.advanced(by: .seconds(10))
        while ContinuousClock.now < deadline {
            if case .open = engine.state { break }
            try await Task.sleep(for: .milliseconds(20))
        }
        guard case .open = engine.state else { throw TiloEngine.Problem.notOpen }
        if !roster {
            coordinator.handleSignedIn(personID: owner, workspaceID: "press") { [weak self] in self?.primary == true }
        }
        while !coordinator.currentState.allowsLocalContext, ContinuousClock.now < deadline {
            try await Task.sleep(for: .milliseconds(20))
        }
        guard coordinator.currentState.allowsLocalContext else { throw TiloEngine.Problem.noAnswer }
        if roster { XCTAssertEqual(source?.assistant, "studio-assistant") }
        try await run("records.revision = '\(revision)'")
    }

    @discardableResult
    private func run(_ script: String) async throws -> String {
        try await engine.view.callAsyncJavaScript(script, arguments: [:], in: nil, contentWorld: .page) as? String ?? ""
    }

    private func sent() async throws -> [JSON] {
        let body = try await run("return JSON.stringify(records.sent)")
        return try XCTUnwrap(JSON(text: body)?.array)
    }

    // Pause the real peer after Accepted, before the observation returns
    // from the fixture session. Only reads after collection count as checks.
    private func pause(_ original: SyncDeviceContextPayload, during action: String, part: Int) async throws -> Task<Void, Error> {
        let task = Task {
            try await coordinator.scanAndSyncNow { _, _, _ in
                try await self.run("""
                    records.observeSync = true
                    records.onObserve = async (action, peer) => {
                      if (action !== '\(action)' || records.sent.length !== \(part + (action == "sync" ? 1 : 0))) return
                      delete records.onObserve
                      await new Promise(resolve => { records.resume = resolve; })
                    }
                    """)
                return original
            }
        }
        let end = ContinuousClock.now.advanced(by: .seconds(5))
        while ContinuousClock.now < end {
            if try await run("return typeof records.resume") == "function" { return task }
            try await Task.sleep(for: .milliseconds(10))
        }
        task.cancel()
        throw TiloEngine.Problem.noAnswer
    }

    private func expectInterruption(_ task: Task<Void, Error>, after count: Int) async throws {
        try await run("records.resume(); delete records.resume")
        do {
            try await task.value
            XCTFail("Accepted an interrupted scan")
        } catch {}
        let attempted = try await sent()
        XCTAssertEqual(attempted.count, count)
        let invocations = try await run("return String(wire.filter(a => a === 'sync').length)")
        XCTAssertEqual(invocations, String(count))
    }

    func testPauseOfTheSignedPrimaryDuringFirstOwnerReadbackStopsTheSend() async throws {
        try await open(roster: true)
        let task = try await pause(payload(), during: "status", part: 0)
        try await run("records.primaryState = 'paused'")
        try await expectInterruption(task, after: 0)
        XCTAssertNil(source?.assistant)
    }

    func testRetirementOfTheSignedPrimaryDuringFinalReadbackStopsTheCommit() async throws {
        try await open(["reminders", "notes"], roster: true)
        let task = try await pause(payload(notes: true, large: true), during: "status", part: 1)
        try await run("records.primaryState = 'retired'")
        try await expectInterruption(task, after: 1)
        XCTAssertNil(source?.assistant)
    }

    func testForeignReceiptDoesNotCompleteTheScan() async throws {
        try await open()
        // Even before the first withdrawal a capable page can bind a
        // deliberate scan. An ordinary phone or delta upload stays generic.
        for count in 1...2 {
            try await run("records.foreignSync = true")
            if count == 2 { try await run("delete records.revision") }
            let task = try await pause(payload(), during: "sync", part: count - 1)
            try await expectInterruption(task, after: count)
        }
    }

    func testHostReplacementDuringTheFinalRosterReadStopsDispatch() async throws {
        try await open(roster: true)
        let task = try await pause(payload(), during: "status", part: 0)
        try await run("records.onRoster = peer => { peer.host.hostCert.device_public_key = [2]; records.changed = true }")
        try await expectInterruption(task, after: 0)
        let changed = try await run("return String(records.changed)")
        XCTAssertEqual(changed, "true")
    }

    func testOwnerRetirementDuringTheLastRosterReadStopsTheFinalBatch() async throws {
        try await open(["reminders", "notes"], roster: true)
        let task = try await pause(payload(notes: true, large: true), during: "status", part: 1)
        try await run("records.onRoster = () => { records.retired = true }")
        try await expectInterruption(task, after: 1)
        let retired = try await run("return String(records.retired)")
        XCTAssertEqual(retired, "true")
    }

    func testReplacingTheSelectedAgentDoesNotAdmitAnotherActivePrimary() async throws {
        try await open(roster: true)
        let task = try await pause(payload(), during: "status", part: 0)
        try await run("records.primaryID = 'other-assistant'")
        try await expectInterruption(task, after: 0)
        XCTAssertNil(source?.assistant)
    }

    func testSameAddressSignInDoesNotInheritAnAcceptedPart() async throws {
        try await open(["reminders", "notes"])
        let task = try await pause(payload(notes: true, large: true), during: "sync", part: 0)
        coordinator.handleSignedIn(personID: owner, workspaceID: "press") { true }
        try await expectInterruption(task, after: 1)
    }

    func testRevocationWhileTheOnlyReceiptIsPendingDoesNotCompleteOrRetry() async throws {
        try await open()
        let task = try await pause(payload(), during: "sync", part: 0)
        try await run("records.retired = true")
        try await expectInterruption(task, after: 1)
    }

    func testChangedOrRemovedObservationAfterCollectionStopsTheFirstBatch() async throws {
        try await open()
        let original = payload()
        for change in ["records.revision = 'b'.repeat(64)", "delete records.revision"] {
            try await run("records.revision = '\(revision)'")
            do {
                try await coordinator.scanAndSyncNow { _, _, _ in
                    try await self.run(change)
                    return original
                }
                XCTFail(change)
            } catch {}
        }
        let attempts = try await sent()
        XCTAssertTrue(attempts.isEmpty)
    }

    func testEveryPendingBatchCompletesByObservationOnly() async throws {
        try await open(["reminders", "notes"], roster: true)
        try await run("records.observeSync = true")
        let original = payload(notes: true, large: true)
        try await coordinator.scanAndSyncNow { _, _, _ in original }
        let calls = try await run("return wire.filter(a => a.endsWith('sync')).join(',')")
        XCTAssertEqual(calls, "sync,observe:sync,sync,observe:sync")
        let parts = try await sent()
        XCTAssertEqual(parts.map { $0["scanRevision"] }, [.string(revision), .string(revision)])
    }

    // The phone's profile changes from Europe/Berlin to Europe/Paris. Only
    // the opaque bases cross owner status. A first Mac scan has no row yet.
    private func phoneUpdate(existingMac: Bool = false, afterPrefix change: String = "") async throws {
        try await run("""
            const prior = (deviceId, platform, hash, sources) => ({
              deviceId, platform, deviceName:deviceId, osVersion:'26', updatedAtMs:1700000000000,
              contentHash:hash, distilledHash:hash, distilledAtMs:1700000000100, distilledFactsCount:2,
              distillationPending:false, enabledSources:sources, presentSources:sources, itemCounts:{}, lifeSummary:'Studio'
            })
            const phone = prior('iphone-main','ios','1'.repeat(64),['profile'])
            const mac = prior('studio','macos','2'.repeat(64),['notes','reminders'])
            records.inventory = {devices:\(existingMac ? "[mac,phone]" : "[phone]"), hasContext:true, lifeSummary:'Studio', briefingReady:true,
              introHeld:false, distillationPending:false}
            const pending = (device, hash) => ({...device,contentHash:hash,distilledHash:'',updatedAtMs:1700000001000,
              distilledAtMs:0,distilledFactsCount:0,distillationPending:true,lifeSummary:''})
            records.publishPhone = () => {
              const next = pending(phone,'3'.repeat(64))
              const current = {...records.inventory,devices:\(existingMac ? "[next,{...mac}]" : "[next]"),briefingReady:false,
                distillationPending:true,distillationStage:'queued'}
              \(change)
              records.inventory = current
            }
            records.acknowledge = args => {
              if (args.transfer.index === 0) {
                const sealed = records.inventory
                records.publishPhone()
                return sealed
              }
              const uploaded = pending(mac,'4'.repeat(64))
              records.inventory = {...records.inventory,devices:[uploaded,records.inventory.devices[0]],
                briefingReady:false,distillationPending:true,distillationStage:'queued'}
              records.revision = 'b'.repeat(64)
              if (records.loseFinal) throw Error('reply lost')
              return records.inventory
            }
            records.observeSync = true
            """)
    }

    func testPendingPhoneAfterSealedPrefixDoesNotStrandMacScan() async throws {
        try await finishDuringPhoneUpdate("queued")
    }

    func testConnectedSourceReadAfterSealedPrefixStillSubmitsToReceiver() async throws {
        try await finishDuringPhoneUpdate("projects")
    }

    func testQuickReviewPreparationAfterSealedPrefixStillSubmitsToReceiver() async throws {
        try await finishDuringPhoneUpdate("review")
    }

    func testClassificationPreparationAfterSealedPrefixStillSubmitsToReceiver() async throws {
        try await finishDuringPhoneUpdate("sort")
    }

    private func finishDuringPhoneUpdate(_ stage: String) async throws {
        try await open(["reminders", "notes"], roster: true)
        try await phoneUpdate(afterPrefix: "current.distillationStage = '\(stage)'")
        let original = payload(notes: true, large: true)
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in original }
        } catch {
            let calls = try await run("return wire.join(',')")
            XCTFail("Transfer stopped after \(calls) with \(error)")
            return
        }
        let parts = try await sent()
        XCTAssertEqual(parts.map { $0["scanRevision"] }, [.string(revision), .string(revision)])
        XCTAssertEqual(parts.first?["transfer"]?["id"], parts.last?["transfer"]?["id"])
        XCTAssertEqual(parts.last?["sections"]?["notes"]?[0]?["origin"], "appleNotes")
        XCTAssertTrue(coordinator.currentState.distillationPending)
        let calls = try await run("return wire.filter(a => a.endsWith('sync') || ['analysis-offer','distill','analyze-once'].includes(a)).join(',')")
        XCTAssertEqual(calls, "analysis-offer,distill,sync,observe:sync,sync,observe:sync")
    }

    func testPhoneCannotOpenTheFirstBatchOrConcealOtherChanges() async throws {
        try await open(["reminders", "notes"])
        let original = payload(notes: true, large: true)
        try await phoneUpdate(afterPrefix: "current.distillationStage = 'projects'")
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in
                try await self.run("records.publishPhone()")
                return original
            }
            XCTFail("Opened a scan over pending work")
        } catch {}
        let before = try await sent()
        XCTAssertTrue(before.isEmpty)

        for change in [
            "current.devices[1].contentHash = '5'.repeat(64)",
            "current.devices[1].enabledSources = ['reminders']",
            "current.devices.pop()",
            "current.devices[1] = pending(mac,'5'.repeat(64))",
            "next.platform = 'macos'",
            "next.deviceId = 'somebody-else'",
            "next.enabledSources.push('notes')",
            "next.contentHash = phone.contentHash",
            "delete next.distillationPending",
            "current.introHeld = false",
            "current.retryId = 'different-review'",
            "current.distillationStage = 'extract'",
            "current.distillationStage = 'offline'",
            "current.distillationStage = 'unavailable'",
            "delete current.distillationStage",
            "current.distillationStage = 'failed'",
            "current.briefingReady = true",
            "records.revision = 'd'.repeat(64)",
            "delete records.revision",
            "beforeWithdrawal"
        ] {
            try await run("records.sent = []; records.revision = '\(revision)'")
            if change == "beforeWithdrawal" { try await run("delete records.revision") }
            let drift = change == "beforeWithdrawal" ? "" : change
            try await phoneUpdate(existingMac: true, afterPrefix: "current.distillationStage = 'projects'; \(drift)")
            do {
                try await coordinator.scanAndSyncNow { _, _, _ in original }
                XCTFail(change)
            } catch {}
            let writes = try await sent()
            XCTAssertEqual(writes.map { $0["contentHash"] }, ["uploading"], change)
        }
    }

    func testAlreadySettledPhoneCanChangeWithoutChangingTheMacBase() async throws {
        try await open(["reminders", "notes"])
        try await phoneUpdate(afterPrefix: """
            next.distillationPending = false
            next.distilledHash = next.contentHash
            next.distilledAtMs = next.updatedAtMs + 100
            current.briefingReady = true
            current.distillationPending = false
            current.distillationStage = 'ready'
            """)
        let original = payload(notes: true, large: true)
        try await coordinator.scanAndSyncNow { _, _, _ in original }
        let writes = try await sent()
        XCTAssertEqual(writes.map { $0["contentHash"] }, ["uploading", .string(original.contentHash)])
    }

    func testPrimaryPauseVetoesContinuationEvenWithOnlyAPhoneChange() async throws {
        try await open(["reminders", "notes"], roster: true)
        try await phoneUpdate(afterPrefix: "records.primaryState = 'paused'")
        let original = payload(notes: true, large: true)
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in original }
            XCTFail("Retired primary submitted the final batch")
        } catch {}
        XCTAssertNil(source?.assistant)
        let writes = try await sent()
        XCTAssertEqual(writes.map { $0["contentHash"] }, ["uploading"])
    }

    func testPhoneClaimRefusalNeverResendsOrReportsAMacCommit() async throws {
        try await open(["reminders", "notes"], roster: true)
        try await phoneUpdate(afterPrefix: "current.distillationStage = 'projects'")
        try await run("records.refuseFinal = true")
        let original = payload(notes: true, large: true)
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in original }
            XCTFail("Accepted an unverified outcome")
        } catch {}
        XCTAssertNotNil(coordinator.currentState.lastError)
        // A press on the previous briefing must recheck the owner and
        // cannot release the hold while the phone answer is outstanding.
        await coordinator.completeOnboardingStep()
        XCTAssertFalse(coordinator.currentState.hasCompletedOnboardingStep)
        await coordinator.refreshRemoteStatus()
        XCTAssertTrue(coordinator.currentState.isAnalyzing)
        XCTAssertNil(coordinator.currentState.lastSyncedAt)
        XCTAssertNil(coordinator.currentState.reviewRetry)
        try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Collected over a claimed review"); return original }
        let calls = try await run("return wire.filter(a => a === 'sync' || a === 'analyze-once').join(',')")
        XCTAssertEqual(calls, "sync,sync")
        let current = try await run("return records.inventory.devices.map(d => d.deviceId).join(',')")
        XCTAssertEqual(current, "iphone-main")

        // The late phone answer belongs to its own held briefing. Only a
        // new deliberate scan may replace the refused transfer.
        try await run("""
            const phone = records.inventory.devices[0]
            Object.assign(phone, {distilledHash:phone.contentHash,distilledAtMs:phone.updatedAtMs+100,
                distillationPending:false,lifeSummary:'Paris'})
            Object.assign(records.inventory, {distillationStage:'ready',distillationPending:false,
                briefingReady:true,lifeSummary:'Paris'})
            records.refuseFinal = false
            records.publishPhone = () => {}
            """)
        await coordinator.refreshRemoteStatus()
        XCTAssertTrue(coordinator.currentState.canReleaseIntroduction)
        XCTAssertFalse(coordinator.currentState.hasCompletedOnboardingStep)
        XCTAssertNil(coordinator.currentState.lastSyncedAt)
        await coordinator.completeOnboardingStep()
        XCTAssertTrue(coordinator.currentState.hasCompletedOnboardingStep)
        let before = try await sent()
        XCTAssertEqual(before.count, 2)
        try await coordinator.scanAndSyncNow { _, _, marked in
            XCTAssertTrue(marked)
            return original
        }
        let parts = try await sent()
        XCTAssertEqual(parts.map { $0["transfer"]?["index"] }, [0, 1, 0, 1])
        XCTAssertNotEqual(parts.first?["transfer"]?["id"], parts.last?["transfer"]?["id"])
        let writes = try await run("return wire.filter(a => ['analysis-offer','distill','sync','analyze-once'].includes(a)).join(',')")
        XCTAssertEqual(writes, "analysis-offer,distill,sync,sync,distill,analysis-offer,sync,sync")
        XCTAssertNotNil(coordinator.currentState.lastSyncedAt)
    }

    func testLostFinalReplyCanObserveTheCommitWithoutRepeatingIt() async throws {
        try await open(["reminders", "notes"])
        try await phoneUpdate()
        try await run("records.loseFinal = true")
        let original = payload(notes: true, large: true)
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in original }
            XCTFail("Accepted a lost reply")
        } catch {}
        XCTAssertNotNil(coordinator.currentState.lastError)
        await coordinator.refreshRemoteStatus()
        XCTAssertTrue(coordinator.currentState.distillationPending)
        XCTAssertFalse(coordinator.currentState.isBriefingReady)
        let calls = try await run("return wire.filter(a => a === 'sync' || a === 'analyze-once').join(',')")
        XCTAssertEqual(calls, "sync,sync")
        let current = try await run("return records.inventory.devices.find(d => d.deviceId === 'studio').contentHash")
        XCTAssertEqual(current, String(repeating: "4", count: 64))
    }

    func testEarlierV3PageCanReadStatusAndSendOnlyLegacyUnrevisedNotes() async throws {
        try await open(["reminders", "notes"], oldPage: true)
        let original = payload(notes: true)
        await coordinator.refreshRemoteStatus()
        XCTAssertTrue(coordinator.currentState.allowsLocalContext)
        try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Unscoped page started collection"); return original }
        XCTAssertEqual(coordinator.currentState.contextCheck, .unavailable)
        let calls = try await run("return wire.filter(a => !a.endsWith('status')).join(',')")
        XCTAssertEqual(calls, "")
        try await run("delete records.revision")
        await coordinator.refreshRemoteStatus()
        try await coordinator.scanAndSyncNow { _, _, marked in
            XCTAssertTrue(marked)
            return original
        }
        let writes = try await sent()
        XCTAssertEqual(writes, [try JSON.encode(original)])
        try await run("records.move = true")
        try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Stale person"); return original }
        XCTAssertEqual(coordinator.currentState.contextCheck, .unavailable)
        let unchanged = try await sent()
        XCTAssertEqual(unchanged, writes)
    }

    private func payload(notes: Bool = false, large: Bool = false) -> SyncDeviceContextPayload {
        var sections = DeviceContextSectionsPayload()
        let text = large ? String(repeating: "a", count: 300_000) : "Proof by Friday"
        sections.reminders = [.init(title: "Print proofs", list: "Studio", notesExcerpt: text)]
        let enabled = notes ? ["notes", "reminders"] : ["reminders"]
        if notes {
            var note = DeviceNotePayload(title: "Workshop", folder: "Studio", modifiedIso: "", excerpt: text)
            note.origin = .appleNotes
            sections.notes = [note]
        }
        return .init(deviceId: "studio", deviceName: "Studio", platform: "macos", osVersion: "",
            contentHash: MacContextScraper.computeContentHash(sections: sections, enabledSources: enabled),
            enabledSources: enabled, clearDisabled: true, sections: sections)
    }

    func testOnlyManualScanUsesItsFirstReadAndGenericUploadsCannotInheritIt() async throws {
        try await open()
        await coordinator.refreshRemoteStatus()
        try await run("records.revision = 'f'.repeat(64)")
        let original = payload()
        try await coordinator.scanAndSyncNow { _, sources, marked in
            XCTAssertEqual(sources, [.reminders])
            XCTAssertFalse(marked)
            return original
        }
        var expected = try XCTUnwrap(JSON.encode(original).object)
        expected["scanRevision"] = .string(String(repeating: "f", count: 64))
        let actual = try await sent()
        XCTAssertEqual(actual, [.object(expected)])
        let calls = try await run("return wire.join(',')")
        XCTAssertEqual(calls, "status,observe:status,status,observe:status,status,observe:status,distill,status,observe:status,sync")
        var phone = original
        phone.platform = "ios"
        phone.clearDisabled = false
        _ = try await engine.syncDeviceContext(phone)
        var delta = original
        delta.clearDisabled = false
        delta.baseHash = "server-hash"
        _ = try await engine.syncDeviceContext(delta)
        let all = try await sent()
        XCTAssertEqual(Array(all.dropFirst()), [try JSON.encode(phone), try JSON.encode(delta)])
        let defaults = UserDefaults.standard.persistentDomain(forName: suite)
        XCTAssertFalse(String(describing: defaults).contains(String(repeating: "f", count: 64)))
    }

    func testEveryPartUsesTheFirstObservationAndStillProvesNotes() async throws {
        try await open(["reminders", "notes"])
        let original = payload(notes: true, large: true)
        try await coordinator.scanAndSyncNow { _, _, marked in
            XCTAssertTrue(marked)
            return original
        }
        let parts = try await sent()
        XCTAssertEqual(parts.count, 2)
        for (index, part) in parts.enumerated() {
            XCTAssertEqual(part["scanRevision"], .string(revision))
            XCTAssertEqual(part["transfer"]?["index"], .number(Double(index)))
            XCTAssertEqual(part["transfer"]?["id"], parts.first?["transfer"]?["id"])
            XCTAssertEqual(part["contentHash"], .string(index == 0 ? "uploading" : original.contentHash))
            XCTAssertNil(part["sections"]?["scanRevision"])
        }
        XCTAssertEqual(parts.last?["sections"]?["notes"]?[0]?["origin"], "appleNotes")
        let writes = try await run("return wire.filter(a=>a !== 'status' && a !== 'observe:status').join(',')")
        XCTAssertEqual(writes, "analysis-offer,distill,sync,sync")
    }

    func testLostReplyCannotRepeatOrStripAndNextPressReadsAgain() async throws {
        try await open()
        try await run("records.lost = true")
        let original = payload()
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in original }
            XCTFail("Lost reply accepted")
        } catch {}
        try await run("records.lost = false; records.revision = 'b'.repeat(64)")
        await coordinator.refreshRemoteStatus()
        let beforePress = try await sent()
        XCTAssertEqual(beforePress.map { $0["scanRevision"] }, [.string(revision)])
        try await coordinator.scanAndSyncNow { _, _, _ in original }
        let after = try await sent()
        XCTAssertEqual(after.map { $0["scanRevision"] }, [.string(revision), .string(String(repeating: "b", count: 64))])
    }

    func testChangedRevisionOrSessionStopsBeforeFinalPart() async throws {
        try await open(["reminders", "notes"])
        let original = payload(notes: true, large: true)
        for cause in ["change", "badReply", "offline", "retire"] {
            try await run("records.sent = []; records.revision = '\(revision)'; records.\(cause) = true")
            do {
                try await coordinator.scanAndSyncNow { _, _, _ in original }
                XCTFail(cause)
            } catch {}
            let attempted = try await sent()
            XCTAssertEqual(attempted.map { $0["contentHash"] }, ["uploading"], cause)
            XCTAssertEqual(attempted.first?["scanRevision"], .string(revision))
            try await run("records.\(cause) = false")
        }
    }

    func testMalformedOrForeignStatusCannotStartCollection() async throws {
        try await open()
        for value in ["null", "false", "42", "''", "'A'.repeat(64)", "'1'.repeat(63)", "'0'.repeat(65)", "'g'.repeat(64)", "[]", "{}"] {
            try await run("records.revision = \(value)")
            try await coordinator.scanAndSyncNow { _, _, _ in XCTFail(value); throw CancellationError() }
            XCTAssertEqual(coordinator.currentState.contextCheck, .unavailable, value)
            try await run("records.revision = '\(revision)'")
            await coordinator.refreshRemoteStatus()
            XCTAssertTrue(coordinator.currentState.allowsLocalContext)
        }
        try await run("records.attempt = true; records.foreign = true")
        try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Uncorrelated read"); throw CancellationError() }
        XCTAssertEqual(coordinator.currentState.contextCheck, .unavailable)
        let writes = try await sent()
        XCTAssertTrue(writes.isEmpty)
    }

    func testOldPageCanOnlySendTheOldShapeBeforeWithdrawal() async throws {
        try await open(version: 2)
        let original = payload()
        try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Old entry started a scan"); return original }
        XCTAssertEqual(coordinator.currentState.contextCheck, .unavailable)
        let calls = try await run("return wire.join(',')")
        XCTAssertEqual(calls, "status,observe:status,status,observe:status")
        try await run("delete records.revision")
        await coordinator.refreshRemoteStatus()
        try await coordinator.scanAndSyncNow { _, _, _ in original }
        let writes = try await sent()
        XCTAssertEqual(writes, [try JSON.encode(original)])
    }

    func testScanCannotBecomeADeltaOrFollowADifferentDeviceOrOwner() async throws {
        try await open()
        let original = payload()
        var delta = original, other = original, partial = original
        delta.baseHash = "an-earlier-snapshot"
        partial.clearDisabled = false
        other.deviceId = "second-mac"
        for invalid in [delta, other, partial] {
            do {
                try await coordinator.scanAndSyncNow { _, _, _ in invalid }
                XCTFail("Accepted an unrelated upload")
            } catch {}
        }
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in
                try await self.run("records.move = true")
                return original
            }
            XCTFail("Owner changed after collection")
        } catch {}
        let writes = try await sent()
        XCTAssertTrue(writes.isEmpty)
    }

    func testAnInterruptedScanDoesNotResumeFromAnUnchangedRoute() async throws {
        try await open()
        let original = payload()
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in
                self.coordinator.suspend()
                self.coordinator.handleSignedIn(personID: self.owner, workspaceID: "press") { true }
                return original
            }
            XCTFail("Reused an observation after reconnect")
        } catch is CancellationError {}
        let writes = try await sent()
        XCTAssertTrue(writes.isEmpty)
    }

    func testRevisionCannotReplaceNotesProofOrSurvivePrimaryChange() async throws {
        try await open(["reminders", "notes"])
        try await run("records.denyOrigin = true")
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in XCTFail("Missing origin proof"); throw CancellationError() }
            XCTFail("Unverified Notes")
        } catch {}
        try await run("records.denyOrigin = false")
        let original = payload(notes: true)
        do {
            try await coordinator.scanAndSyncNow { _, _, _ in self.primary = false; return original }
            XCTFail("Retired primary")
        } catch {}
        let writes = try await sent()
        XCTAssertTrue(writes.isEmpty)
    }
}
#endif
