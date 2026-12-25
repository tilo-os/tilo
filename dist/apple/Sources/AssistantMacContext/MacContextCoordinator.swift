#if os(macOS)
import AppKit
import AssistantCore
import Contacts
import EventKit
import Foundation
import TiloLive

/// The page can change while a local read is running. A new sign-in, even back into the
/// same workspace, must not finish work from the old page. Save the approved sources
/// separately from the onboarding flag and cached content hashes.
struct MacContextScope: Equatable {
    private let session = UUID()
    private let route: TiloEngine.State
    private let person: String
    private let workspace: String
    private let deviceID: String
    private let preference: String
    let key: String

    init?(personID: String, workspaceID: String, deviceID: String, site: String, route: TiloEngine.State) {
        let person = personID.trimmingCharacters(in: .whitespacesAndNewlines)
        let workspace = workspaceID.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !person.isEmpty, !workspace.isEmpty, !deviceID.isEmpty else { return nil }
        self.person = person
        self.workspace = workspace
        self.deviceID = deviceID
        self.route = route
        self.key = "\(person):\(workspace)"
        self.preference = "TiloMacContext.\(site).\(deviceID).\(person):\(workspace)"
    }

    func matches(_ state: TiloEngine.State) -> Bool {
        guard route == state, case .open(let path) = state, let here = EngineAddress.workspace(of: path) else { return false }
        return here == "/me" || here.split(separator: "/").last == workspace.split(separator: "/").last
    }

    @MainActor
    func status(using engine: TiloEngine) async throws -> DeviceContextStatusDTO {
        try await engine.deviceContextStatus(person: person, workspace: workspace)
    }

    @MainActor
    func hold(_ held: Bool, using engine: TiloEngine) async throws -> DeviceContextStatusDTO {
        try await engine.setDeviceOnboardingHold(held, person: person, workspace: workspace)
    }

    /// The status covers all of this person's devices. Only a complete, consistent
    /// answer can establish fresh setup or a completed review. A cold server may
    /// have lost the stage even though the input is still pending.
    static func check(_ status: DeviceContextStatusDTO) -> MacContextState.ContextCheck? {
        guard status.hasStatusFields,
              Set(status.devices.map(\.deviceId)).count == status.devices.count,
              status.devices.allSatisfy({ !$0.deviceId.isEmpty && $0.reportsPending }),
              status.distillationPending == status.devices.contains(where: \.distillationPending),
              status.hasContext == status.devices.contains(where: { !$0.presentSources.isEmpty })
        else { return .unavailable }
        if status.distillationStage == "failed" { return nil }
        guard status.retryId == nil else { return .unavailable }
        if status.distillationPending {
            switch status.distillationStage {
            case "queued", "extract", "sort", "projects", "company", "ceo", "profile", "chairman", "review", "briefing": return nil
            default: return .unfinished
            }
        }
        if status.devices.isEmpty && !status.hasContext && status.lifeSummary.isEmpty && !status.briefingReady &&
            status.distillationStage == nil && status.distillationDetail == nil { return status.introHeld ? .held : nil }
        guard status.hasContext,
              !status.lifeSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              status.devices.allSatisfy({ $0.presentSources.isEmpty || (!$0.contentHash.isEmpty && $0.contentHash != "uploading" && $0.distilledHash == $0.contentHash) })
        else { return .unavailable }
        // The review watermark can advance before the introduction finishes.
        if status.distillationStage == "briefing", !status.briefingReady { return nil }
        guard status.briefingReady, status.distillationStage == nil || status.distillationStage == "ready" else { return .unavailable }
        return status.introHeld ? .held : nil
    }

    // A ready briefing passes check only with explicit introHeld:false.
    // Missing/null is unavailable, true is held. Exclude the other nil-check
    // cases (empty, failed or in progress) before accepting a release.
    static func releasedBriefing(_ status: DeviceContextStatusDTO) -> [String: String]? {
        guard status.briefingReady, !status.distillationPending, status.distillationStage != "failed",
              check(status) == nil else { return nil }
        return briefing(status)
    }

    // Opaque comparison keys for dismissals and uncertain requests. The same
    // content can be uploaded again. Only status can establish its validity.
    static func revisions(_ status: DeviceContextStatusDTO) -> [String: String] {
        Dictionary(uniqueKeysWithValues: status.devices.map { ($0.deviceId, "\($0.updatedAtMs):\($0.contentHash)") })
    }

    static func briefing(_ status: DeviceContextStatusDTO) -> [String: String] {
        Dictionary(uniqueKeysWithValues: status.devices.map {
            ($0.deviceId, "\($0.updatedAtMs):\($0.distilledAtMs):\($0.distilledFactsCount):\($0.contentHash)")
        })
    }

    func retryOffer(for status: DeviceContextStatusDTO) -> MacReviewRetry? {
        guard status.distillationPending, !status.briefingReady, status.distillationStage == "failed",
              let id = status.retryId, !id.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return MacReviewRetry(id: id, session: session)
    }

    /// Only a new press can spend a new offer. A refused or interrupted request may
    /// already have changed the review, so read back the same owner's status once.
    @MainActor
    func retryReview(_ attempt: MacReviewRetry, using engine: TiloEngine, isCurrent: () -> Bool,
                     update: @MainActor (DeviceContextStatusDTO) async -> Void) async throws {
        guard session == attempt.session, isCurrent(), matches(engine.state) else { return }
        do {
            _ = try await engine.distillDeviceContext(retryId: attempt.id, person: person, workspace: workspace)
        } catch {
            guard isCurrent() else { return }
            let latest = try? await engine.deviceContextStatus(person: person, workspace: workspace)
            guard isCurrent() else { return }
            if let latest { await update(latest) }
            throw error
        }
        guard isCurrent() else { return }
        let latest = try await engine.deviceContextStatus(person: person, workspace: workspace)
        guard isCurrent() else { return }
        await update(latest)
    }

    @MainActor
    func learning(using engine: TiloEngine, approval: FullAnalysisReview? = nil) async throws -> FullAnalysisResult {
        guard matches(engine.state) else { throw CancellationError() }
        if let approval { return try await engine.learnOnce(approval, person: person, workspace: workspace) }
        return try await engine.fullAnalysisOffer(person: person, workspace: workspace)
    }

    @MainActor
    func noteOriginSupport(explicit: Bool, sources: Set<MacContextSource>, using engine: TiloEngine,
                           in defaults: UserDefaults) async -> TiloEngine.NoteOriginSupport? {
        guard explicit, sources.contains(.notes), attempt(in: defaults) == nil, matches(engine.state) else { return nil }
        return await engine.noteOriginSupport(person: person, workspace: workspace)
    }

    // Only watermarks and the receipt count survive a lost reply. No offer or consent can
    // be reconstructed after a relaunch.
    func attempt(in defaults: UserDefaults) -> [String: String]? {
        defaults.dictionary(forKey: preference + ".learning") as? [String: String]
    }

    func rememberAttempt(_ revisions: [String: String], in defaults: UserDefaults) {
        defaults.set(revisions, forKey: preference + ".learning")
    }

    func recordReceipt(_ count: Int, in defaults: UserDefaults) {
        defaults.set(count, forKey: preference + ".learningFacts")
    }

    func matchesReceipt(_ count: Int, in defaults: UserDefaults) -> Bool {
        let recorded = defaults.integer(forKey: preference + ".learningFacts")
        return recorded == 0 || count == recorded
    }

    func clearAttempt(in defaults: UserDefaults) {
        defaults.removeObject(forKey: preference + ".learningFacts")
        defaults.removeObject(forKey: preference + ".learning")
    }

    func confirmLearning(in defaults: UserDefaults) {
        defaults.set(true, forKey: preference + ".oneOff")
        clearAttempt(in: defaults)
    }

    // This Mac can remember dismissing the empty scan prompt or pressing
    // Continue on one released briefing. Neither records a completed intro.
    func rememberContinue(_ revisions: [String: String], in defaults: UserDefaults) {
        defaults.set(revisions, forKey: preference + ".continued")
    }

    func continued(_ status: DeviceContextStatusDTO, in defaults: UserDefaults) -> Bool {
        guard let saved = defaults.dictionary(forKey: preference + ".continued") as? [String: String] else { return false }
        if status.devices.isEmpty { return saved.isEmpty && Self.check(status) == nil && status.distillationStage == nil }
        return Self.releasedBriefing(status) == saved
    }

    func selected(in defaults: UserDefaults) -> Set<MacContextSource> {
        let names = defaults.stringArray(forKey: preference + ".selected") ?? defaults.stringArray(forKey: "TiloMacContextEnabledSources")
        return names.map { Set($0.compactMap(MacContextSource.init(rawValue:))) } ?? Set(MacContextSource.allCases)
    }

    func select(_ sources: Set<MacContextSource>, in defaults: UserDefaults) {
        defaults.set(sources.map(\.rawValue).sorted(), forKey: preference + ".selected")
    }

    private func allowBackground(_ sources: Set<MacContextSource>, in defaults: UserDefaults) {
        defaults.set(sources.map(\.rawValue).sorted(), forKey: preference + ".scanned")
    }

    func baseHash(in defaults: UserDefaults) -> String? {
        defaults.string(forKey: preference + ".baseHash")
    }

    /// Only a response for this device can confirm a baseline for later deltas.
    /// A server's hash is opaque. Its storage encoding differs from the Mac's.
    @discardableResult
    func acknowledge(_ response: DeviceContextStatusDTO, in defaults: UserDefaults) -> Bool {
        guard let own = response.devices.first(where: { $0.deviceId == deviceID }),
              !own.presentSources.isEmpty, !own.contentHash.isEmpty, own.contentHash != "uploading" else {
            revoke(nil, in: defaults)
            return false
        }
        defaults.set(own.contentHash, forKey: preference + ".baseHash")
        return true
    }

    @discardableResult
    func recordLocalScan(_ sources: Set<MacContextSource>, response: DeviceContextStatusDTO, in defaults: UserDefaults) -> Bool {
        guard acknowledge(response, in: defaults),
              let own = response.devices.first(where: { $0.deviceId == deviceID }) else { return false }
        defaults.removeObject(forKey: preference + ".oneOff")
        allowBackground(sources.filter { own.enabledSources.contains($0.rawValue) }, in: defaults)
        return true
    }

    func revoke(_ source: MacContextSource?, in defaults: UserDefaults) {
        let allowed = defaults.stringArray(forKey: preference + ".scanned") ?? []
        var remaining = Set(allowed.compactMap(MacContextSource.init(rawValue:)))
        if let source { remaining.remove(source) } else { remaining.removeAll() }
        if remaining.isEmpty { defaults.removeObject(forKey: preference + ".baseHash") }
        allowBackground(remaining, in: defaults)
    }

    func allowsBackground(_ sources: Set<MacContextSource>, in defaults: UserDefaults) -> Bool {
        guard !defaults.bool(forKey: preference + ".oneOff"), attempt(in: defaults) == nil,
              baseHash(in: defaults) != nil, !sources.isEmpty,
              let allowed = defaults.stringArray(forKey: preference + ".scanned") else { return false }
        return sources.allSatisfy { allowed.contains($0.rawValue) }
    }
}

/// Ongoing macOS background sync coordinator for `so.tilo.assistant/assistant.context`.
@MainActor
public final class MacContextCoordinator {
    private static let enabledKey = "TiloMacContextEnabledSources"
    private static let lastHashesByWorkspaceKey = "TiloMacContextLastHashesByWorkspace"
    private static let legacyOnboardedKey = "TiloMacContextOnboarded"
    private static let legacyLastHashKey = "TiloMacContextLastHash"

    private let engine: TiloEngine
    private let defaults: UserDefaults
    private let deviceId: String
    private var state: MacContextState
    private var listeners: [UUID: AsyncStream<MacContextState>.Continuation] = [:]
    public var onDistillationCompleted: (@MainActor () async -> Void)?

    private var pendingBWCLI = false
    private var session: MacContextScope?
    private var verifyPrimary: @MainActor () async -> Bool = { false }
    private let startLocal: @MainActor (MacContextCoordinator) -> Void
    private var localStarted = false
    private var backgroundAllowed = false
    private var allowStartupScan = false
    private var learningOffer: MacLearningOffer?
    private var readingStatus = false
    private var continuing = false
    private var introHeld = false
    private var briefingRevisions: [String: String]?
    // A later poll for this upload cannot contradict the signed count we
    // just displayed. Only the host can establish readiness on a new session.
    private var learnedReceipt: (upload: [String: String], count: Int)?
    private var releaseUnconfirmed = false
    private var current: MacContextScope? {
        guard !Task.isCancelled, let session, session.matches(engine.state) else { return nil }
        return session
    }
    private var backgroundScope: MacContextScope? {
        guard let scope = current, localStarted, backgroundAllowed, state.allowsLocalContext, state.hasCompletedOnboardingStep,
              scope.allowsBackground(state.enabledSources, in: defaults) else { return nil }
        return scope
    }
    private var scanTask: Task<Void, Error>?
    private var scanID: UUID?
    private var retryingReview: MacReviewRetry?
    private var submittedOffers: Set<String> = []
    private var statusRevision = 0
    private var lastSyncedHash = "", lastGitEmail = "", lastDisplayName = ""
    private var lastSyncedSectionHashes: [MacContextSource: String] = [:]
    private var lastAutoScanAt: Date?
    private var periodicTask, distillPollTask, mcpPollTask, walDebounceTask: Task<Void, Never>?
    private var walWatchSources: [DispatchSourceFileSystemObject] = []
    private var observers: [NSObjectProtocol] = []
    private var eventStore: EKEventStore?
    private var confirmedGrants: Set<MacContextPermissionKind> = []

    private var stagedDevAuth: [String: URL] = [:]
    private var devAuthBindings: [DeviceDevAuthBindingPayload] = []
    private var stagedProjects: [String: MacProjectScanner.DiscoveredProject] = [:]
    private var projectSyncTasks: [String: Task<Void, Never>] = [:]
    private var projectBlobCaches: [String: [String: MacProjectScanner.CachedFileBlob]] = [:]
    private var stagedVaultRecords: [MacMigration.ParsedVaultRecord] = []
    private var pendingEncryptedVaultData: Data?
    private var stagedBackups: [String: MacIPhoneBackup.DiscoveredBackup] = [:]
    private var extractedBackups: [String: MacIPhoneBackup.ExtractedData] = [:]
    private var lastContactsLookup: [String: String] = [:]
    private var lastDiscoveredApps: [String] = [], lastDiscoveredDomains: [String] = []
    private var lastDiscoveredMailDomains: [String] = [], lastMeEmails: [String] = []

    private let periodicInterval: Duration = .seconds(15 * 60)
    private let minAutoScanGap: TimeInterval = 90
    private let walDebounceSeconds: UInt64 = 45

    public convenience init(engine: TiloEngine, defaults: UserDefaults = .standard) {
        self.init(engine: engine, defaults: defaults, startLocal: { $0.beginLocalWork() })
    }

    init(engine: TiloEngine, defaults: UserDefaults, startLocal: @escaping @MainActor (MacContextCoordinator) -> Void) {
        self.startLocal = startLocal
        self.engine = engine; self.defaults = defaults
        self.deviceId = MacContextScraper.stableDeviceId(defaults: defaults)
        let enabled = defaults.stringArray(forKey: Self.enabledKey).map { Set($0.compactMap(MacContextSource.init(rawValue:))) } ?? Set(MacContextSource.allCases)
        self.state = MacContextState(isSupported: true, hasCompletedOnboardingStep: false, enabledSources: enabled)
        self.state.contextCheck = .checking
    }

    isolated deinit {
        cancelBackgroundTasks()
        projectSyncTasks.values.forEach { $0.cancel() }
        removeObservers()
    }

    private func removeObservers() {
        for token in observers {
            NotificationCenter.default.removeObserver(token)
            NSWorkspace.shared.notificationCenter.removeObserver(token)
        }
        observers.removeAll()
    }

    private func cancelBackgroundTasks() {
        stopWatchingSources()
        cancelScan()
        distillPollTask?.cancel(); distillPollTask = nil
        mcpPollTask?.cancel(); mcpPollTask = nil
    }

    private func cancelScan() {
        scanTask?.cancel(); scanTask = nil; scanID = nil
        if state.isScanning { publish { $0.isScanning = false } }
    }

    private func stopWatchingSources() {
        periodicTask?.cancel(); periodicTask = nil
        walDebounceTask?.cancel(); walDebounceTask = nil
        walWatchSources.forEach { $0.cancel() }; walWatchSources.removeAll()
    }

    private func updateSourceWatchers() {
        stopWatchingSources()
        guard backgroundScope != nil else { return }
        startPeriodicLoopIfNeeded()
        installLiveDatabaseWatchers()
    }

    // MARK: Stream & state helpers

    public func stream() -> AsyncStream<MacContextState> {
        let id = UUID()
        return AsyncStream { c in
            c.yield(state); listeners[id] = c
            c.onTermination = { [weak self] _ in Task { @MainActor [weak self] in self?.listeners[id] = nil } }
        }
    }

    public var currentState: MacContextState { state }
    private func publish(_ mutate: (inout MacContextState) -> Void) { mutate(&state); listeners.values.forEach { $0.yield(state) } }
    private func updateItem<T: Identifiable>(_ kp: WritableKeyPath<MacContextState, [T]>, id: String, _ mutate: (inout T) -> Void) where T.ID == String {
        publish { s in if let i = s[keyPath: kp].firstIndex(where: { $0.id == id }) { mutate(&s[keyPath: kp][i]) } }
    }
    private func triggerQuietResyncIfNeeded() {
        guard let scope = backgroundScope, !state.isScanning else { return }
        Task { [weak self] in
            guard let self, self.backgroundScope == scope else { return }
            try? await self.scan(explicit: false, forceUpload: false)
        }
    }
    private func resetVaultStaging() { stagedVaultRecords.removeAll(); pendingEncryptedVaultData = nil; pendingBWCLI = false }
    private static func isAwaiting(_ c: PersonConnection) -> Bool { c.needsSignIn || c.state == "needs-sign-in" || c.state == "sign-in-ran-out" }

    // MARK: Workspace-scoped persistence & session lifecycle

    private func setLastSyncedHash(_ hash: String?) {
        defaults.removeObject(forKey: Self.legacyLastHashKey)
        guard let key = session?.key else { return }
        var hashes = defaults.dictionary(forKey: Self.lastHashesByWorkspaceKey) as? [String: String] ?? [:]
        hashes[key] = hash; defaults.set(hashes, forKey: Self.lastHashesByWorkspaceKey)
    }

    public func handleSignedIn(personID: String, workspaceID: String, allowStartupScan: Bool = true,
                               verifyPrimary: @escaping @MainActor () async -> Bool) {
        if session != nil { suspend() }
        guard let scope = MacContextScope(personID: personID, workspaceID: workspaceID, deviceID: deviceId,
                                          site: engine.settings.origin, route: engine.state) else { unavailable(); return }
        session = scope
        self.allowStartupScan = allowStartupScan
        self.verifyPrimary = verifyPrimary
        lastSyncedHash = (defaults.dictionary(forKey: Self.lastHashesByWorkspaceKey) as? [String: String])?[scope.key] ?? ""
        guard scope.matches(engine.state) else { unavailable(); return }
        publish {
            $0 = MacContextState(isSupported: true, hasCompletedOnboardingStep: false, enabledSources: scope.selected(in: defaults))
            $0.contextCheck = .checking
        }
        Task { [weak self] in
            guard let self, self.current == scope else { return }
            await self.refreshRemoteStatus()
        }
    }

    private func beginLocalWork() {
        guard current != nil, state.allowsLocalContext else { return }
        if backgroundAllowed { installSystemObservers() }
        if state.isBriefingReady && !backgroundAllowed { return }
        publish { $0.vaultImport.bwCLIAvailable = MacMigration.findBitwardenCLI() != nil }
        // Restore approved watchers without starting a scan on launch.
        updateSourceWatchers()
    }

    private func stopLocalWork() {
        localStarted = false
        backgroundAllowed = false
        stopWatchingSources()
        removeObservers()
    }

    public func suspend() {
        discardLearning()
        session = nil; retryingReview = nil; readingStatus = false; continuing = false; introHeld = false
        briefingRevisions = nil
        learnedReceipt = nil
        releaseUnconfirmed = false
        verifyPrimary = { false }
        statusRevision += 1
        stopLocalWork()
        cancelBackgroundTasks()
        projectSyncTasks.values.forEach { $0.cancel() }
        projectSyncTasks.removeAll()
        clearSessionData()
    }

    public func handleSignedOut() {
        suspend()
        defaults.removeObject(forKey: Self.legacyOnboardedKey)
        defaults.removeObject(forKey: Self.legacyLastHashKey)
    }

    private func clearSessionData() {
        projectBlobCaches.removeAll()
        lastSyncedHash = ""; lastSyncedSectionHashes = [:]; lastAutoScanAt = nil
        lastGitEmail = ""; lastDisplayName = ""
        lastDiscoveredApps = []; lastDiscoveredDomains = []; lastDiscoveredMailDomains = []; lastMeEmails = []
        stagedDevAuth.removeAll(); devAuthBindings.removeAll(); stagedProjects.removeAll()
        resetVaultStaging(); stagedBackups.removeAll(); extractedBackups.removeAll(); lastContactsLookup.removeAll()
        confirmedGrants.removeAll()
        publish {
            $0 = MacContextState(isSupported: true, hasCompletedOnboardingStep: false)
            $0.contextCheck = .unavailable
        }
    }

    // MARK: Permissions & Source controls

    private func ensureEventStoreIfGranted(for p: MacContextPermissions) {
        if (p.calendar == .granted || p.reminders == .granted) && eventStore == nil { eventStore = EKEventStore() }
    }

    public func refreshPermissions() {
        guard localStarted, state.allowsLocalContext, current != nil else { return }
        let rawOS = MacContextPermissionsManager.probe()
        if rawOS.contacts == .denied { confirmedGrants.remove(.contacts) }
        if rawOS.calendar == .denied { confirmedGrants.remove(.calendar) }
        if rawOS.reminders == .denied { confirmedGrants.remove(.reminders) }
        let probed = MacContextPermissionsManager.probe(confirmedGrants: confirmedGrants)
        ensureEventStoreIfGranted(for: probed)
        publish { $0.permissions = probed }
    }

    public func requestPermission(_ kind: MacContextPermissionKind) async {
        guard localStarted, state.allowsLocalContext, let scope = current else { return }
        if await MacContextPermissionsManager.request(kind), current == scope { confirmedGrants.insert(kind); eventStore?.reset() }
        refreshPermissions()
    }
    public func openSettings(_ kind: MacContextPermissionKind) { MacContextPermissionsManager.openSettings(for: kind) }

    public func completeOnboardingStep() async {
        guard let scope = current, !state.isScanning, !continuing, retryingReview == nil,
              state.allowsLocalContext || state.canReleaseIntroduction else { return }
        let wasHeld = state.canReleaseIntroduction
        let displayed = briefingRevisions
        // Continue can overlap the panel's passive refresh. Supersede that read
        // and confirm the exact briefing (or empty setup) shown on this press.
        continuing = true
        defer { if session == scope { continuing = false } }
        statusRevision += 1
        let revision = statusRevision
        guard let latest = try? await scope.status(using: engine), current == scope, statusRevision == revision,
              await verifyPrimary(), current == scope, statusRevision == revision else {
            if current == scope, statusRevision == revision { unavailable() }
            return
        }
        // A newly verified replacement may be shown for a new press. This
        // press can only release the exact briefing that was on screen.
        applyRemoteStatus(latest)
        guard briefingRevisions == displayed, state.canReleaseIntroduction == wasHeld else { return }
        if state.allowsLocalContext {
            finishOnboarding()
            return
        }
        guard wasHeld, let displayed else { return }
        // Never repeat a lost or refused write. Reconcile with a signed read.
        releaseUnconfirmed = true
        let receipt = try? await scope.hold(false, using: engine)
        guard current == scope else { return }
        let released = receipt.flatMap(MacContextScope.releasedBriefing) == displayed
        await reconcileStatus(in: scope, confirmed: released ? displayed : nil)
        if current == scope, !releaseUnconfirmed, state.allowsLocalContext, state.isBriefingReady {
            finishOnboarding()
        }
    }

    private func finishOnboarding() {
        guard let scope = current, state.allowsLocalContext else { return }
        defaults.removeObject(forKey: Self.legacyOnboardedKey)
        scope.rememberContinue(briefingRevisions ?? [:], in: defaults)
        publish { $0.hasCompletedOnboardingStep = true }
        if localStarted, !backgroundAllowed, scope.allowsBackground(state.enabledSources, in: defaults) {
            backgroundAllowed = true
            installSystemObservers()
        }
        updateSourceWatchers()
    }

    /// The owner may correct or forget a fact while Personalize is open.
    /// Status verifies published facts on the host, including on another Mac
    /// whose signer cannot inspect the original one-time approval.
    package func verifyIntroduction() async throws {
        guard let scope = current, state.hasCompletedOnboardingStep, state.allowsLocalContext else {
            throw TiloEngine.Problem.noAnswer
        }
        let revision = statusRevision, displayed = briefingRevisions
        guard await verifyPrimary(), current == scope, statusRevision == revision,
              let latest = try? await scope.status(using: engine), current == scope, statusRevision == revision,
              scope.continued(latest, in: defaults), MacContextScope.releasedBriefing(latest) == displayed else {
            if current == scope, statusRevision == revision { unavailable() }
            throw TiloEngine.Problem.noAnswer
        }
    }

    public func setSource(_ source: MacContextSource, enabled: Bool) async throws {
        guard let scope = current, state.allowsLocalContext, state.enabledSources.contains(source) != enabled else { return }
        cancelScan()
        var next = state.enabledSources
        if enabled { next.insert(source) } else { next.remove(source) }
        scope.select(next, in: defaults)
        publish { $0.enabledSources = next; $0.lastError = nil }
        updateSourceWatchers()
        if !enabled {
            try await clear(source: source)
        }
    }

    public func clear(source: MacContextSource?) async throws {
        guard let scope = current, state.allowsLocalContext else { return }
        cancelScan()
        scope.revoke(source, in: defaults)
        updateSourceWatchers()
        lastSyncedHash = ""; lastSyncedSectionHashes = [:]; setLastSyncedHash(nil)
        lastContactsLookup.removeAll()
        extractedBackups.removeAll()
        let status = try await engine.clearDeviceContext(deviceId: source == nil ? nil : deviceId, source: source?.rawValue)
        guard current == scope else { return }
        if source != nil && scope.baseHash(in: defaults) != nil {
            scope.acknowledge(status, in: defaults)
        }
        applyRemoteStatus(status)
        if source == nil {
            publish { $0.itemCounts = [:]; $0.lifeSummary = ""; $0.lastSyncedAt = nil; $0.lastDistilledAt = nil; $0.distilledFactsCount = 0; $0.distillationPending = false; $0.lastError = nil }
        }
    }

    // MARK: Scraping & Syncing

    public func scanAndSyncNow(forceUpload: Bool = true) async throws {
        guard let scope = current else { return }
        try await scan(explicit: true, forceUpload: forceUpload)
        // The first saved upload can be waiting for approval without a worker
        // or a retry grant. Read the offer just as we do on a later visit.
        if current == scope, !state.hasCompletedOnboardingStep, state.distillationPending,
           state.reviewRetry == nil, state.analysisFailed || state.contextCheck == .unfinished {
            await refreshRemoteStatus()
        }
    }

    private func scan(explicit: Bool, forceUpload: Bool) async throws {
        guard let scope = current, localStarted, state.allowsLocalContext, !state.isScanning,
              !readingStatus, !continuing, !state.enabledSources.isEmpty,
              explicit || backgroundScope == scope else { return }
        let id = UUID()
        scanID = id
        publish { $0.isScanning = true; $0.lastError = nil }
        let task = Task { @MainActor in
            try await self.performScan(in: scope, explicit: explicit, forceUpload: forceUpload)
        }
        scanTask = task
        defer {
            if scanID == id {
                scanID = nil; scanTask = nil
                publish { $0.isScanning = false }
            }
        }
        try await withTaskCancellationHandler { try await task.value } onCancel: { task.cancel() }
    }

    private func performScan(in scope: MacContextScope, explicit: Bool, forceUpload: Bool) async throws {
        guard let latest = try? await scope.status(using: engine), current == scope,
              await verifyPrimary(), current == scope else {
            if current == scope { unavailable() }
            return
        }
        applyRemoteStatus(latest)
        guard state.allowsLocalContext, explicit || backgroundScope == scope else { return }
        // Hold the introduction only when the owner actually starts their first
        // scan. Signing in and checking status must never wake analysis.
        if explicit, !state.hasCompletedOnboardingStep, !introHeld {
            let held = try await scope.hold(true, using: engine)
            guard current == scope else { return }
            guard MacContextScope.check(held) == .held, held.introHeld, !held.distillationPending else {
                applyRemoteStatus(held); return
            }
            introHeld = true
        }
        let base = scope.baseHash(in: defaults)
        guard explicit || base != nil else { return }
        let enabled = state.enabledSources
        let support = await scope.noteOriginSupport(explicit: explicit, sources: enabled, using: engine, in: defaults)
        guard current == scope, state.allowsLocalContext, state.enabledSources == enabled,
              scope.attempt(in: defaults) == nil else { return }
        let devId = deviceId, grants = confirmedGrants
        var result = await Task.detached(priority: .utility) {
            var environment = MacContextScraper.Environment()
            environment.includeDirectNoteOrigin = support != nil
            return await MacContextScraper.scrape(deviceId: devId, enabledSources: enabled, environment: environment, confirmedGrants: grants)
        }.value
        guard current == scope else { return }

        lastContactsLookup.removeAll()
        if let contacts = result.payload.sections.contacts {
            var lookup: [String: String] = [:]
            for c in contacts where !c.name.isEmpty {
                c.emails.forEach { lookup[$0.lowercased()] = c.name }
                c.phones.map(MacContextScraper.normalizePhone).filter { !$0.isEmpty }.forEach { lookup[$0] = c.name }
            }
            lastContactsLookup = lookup
        }
        if explicit {
            await refreshDiscoveredBackups()
            guard current == scope else { return }
        }
        if !extractedBackups.isEmpty {
            result.itemCounts = MacContextScraper.mergeBackupExtractions(Array(extractedBackups.values), enabledSources: enabled, into: &result.payload)
        }

        lastDiscoveredApps = (result.payload.sections.apps?.apps ?? []).flatMap { [$0.name, $0.bundleId] }
        let br = result.payload.sections.browsing
        lastDiscoveredDomains = (br?.topDomains ?? []).map(\.domain) + (br?.recentPages ?? []).map(\.domain) + (br?.bookmarks ?? []).map(\.domain)
        lastDiscoveredMailDomains = (result.payload.sections.mail ?? []).compactMap { let p = $0.senderAddress.split(separator: "@", maxSplits: 1); return p.count == 2 ? String(p[1]).lowercased() : nil }
        lastMeEmails = result.payload.sections.profile?.emails ?? []
        lastGitEmail = result.payload.sections.profile?.gitEmail ?? ""
        lastDisplayName = result.payload.sections.profile?.fullName ?? ""

        if enabled.contains(.profile), !devAuthBindings.isEmpty {
            result.payload.sections.profile?.devAuth = devAuthBindings
        }

        if enabled.contains(.files) || enabled.contains(.profile) {
            let includeFiles = enabled.contains(.files)
            // The longitudinal analyzer reads additional databases directly. Do not run it
            // through a different enabled source when one of its inputs was deselected.
            let longitudinalEnabled = enabled.isSuperset(of: [.profile, .mail, .messages, .apps, .files, .browsing])
            let sectionsSnapshot = result.payload.sections
            let lookupSnapshot = lastContactsLookup
            let principalEmails = Set((lastMeEmails + [lastGitEmail]).map {
                $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            }.filter { !$0.isEmpty })
            let extra = await Task.detached(priority: .utility) { () -> (String, String, [DeviceAiChatCandidatePayload], [MacProjectScanner.DiscoveredProject]) in
                let projects = includeFiles ? MacProjectScanner.scanProjects() : []
                let longitudinal = longitudinalEnabled ? MacLongitudinalAnalyzer.analyze(
                    projects: projects,
                    calendar: sectionsSnapshot.calendar,
                    apps: sectionsSnapshot.apps,
                    browsing: sectionsSnapshot.browsing,
                    mail: sectionsSnapshot.mail,
                    contactsLookup: lookupSnapshot,
                    authorEmails: principalEmails,
                    runGitCLI: includeFiles
                ).formattedPromptBlock : ""
                let company = enabled.contains(.profile) ? MacCompanySignalExtractor.analyze(
                    sections: sectionsSnapshot,
                    projects: projects,
                    runGitCLI: includeFiles
                ).formattedPromptBlock : ""
                let aiChats: [DeviceAiChatCandidatePayload] = includeFiles
                    ? MacAIChatExtractor.extractCandidates(lookbackDays: 90, maxCandidates: 1_500).map { c in
                        DeviceAiChatCandidatePayload(
                            contentHash: c.contentHash,
                            source: c.source,
                            project: c.project,
                            dateIso: c.dateIso,
                            preview: c.previewForDecision,
                            fullText: String(c.fullScrubbedText.prefix(1_200))
                        )
                    }
                    : []
                return (
                    String(longitudinal.prefix(48_000)),
                    String(company.prefix(48_000)),
                    aiChats, projects
                )
            }.value
            guard current == scope else { return }
            if explicit && includeFiles { rememberProjects(extra.3) }
            if enabled.contains(.profile) {
                result.payload.sections.profile?.longitudinalReport = extra.0
                result.payload.sections.profile?.companySignals = extra.1
            }
            if !extra.2.isEmpty {
                result.payload.sections.aiChats = extra.2
            }
            MacContextScraper.enforceSectionByteBudgets(&result.payload.sections, maxBytesPerSection: MacContextScraper.maxSectionJSONBytes)
        }
        result.payload.contentHash = MacContextScraper.computeContentHash(sections: result.payload.sections, enabledSources: result.payload.enabledSources)

        publish { $0.permissions = result.permissions; $0.itemCounts = result.itemCounts }
        if !explicit && !forceUpload && result.payload.contentHash == lastSyncedHash && state.lastSyncedAt != nil {
            lastAutoScanAt = Date()
            return
        }

        let comparison = MacContextScraper.scanComparison(result.payload.sections)
        let curHashes = MacContextScraper.computeSectionHashes(sections: comparison)
        var uploadPayload = (!explicit && !forceUpload && !lastSyncedSectionHashes.isEmpty)
            ? MacContextScraper.deltaPayload(from: result.payload, currentHashes: curHashes, previousHashes: lastSyncedSectionHashes) : result.payload
        if !explicit {
            guard backgroundScope == scope, scope.baseHash(in: defaults) == base else { return }
            uploadPayload.baseHash = base
            uploadPayload.clearDisabled = false
        }
        do {
            guard current == scope else { return }
            let status = try await engine.syncDeviceContext(uploadPayload, noteOriginSupport: support)
            guard current == scope else { return }
            let confirmed = explicit
                ? scope.recordLocalScan(enabled, response: status, in: defaults)
                : scope.acknowledge(status, in: defaults)
            guard confirmed else {
                lastSyncedHash = ""; lastSyncedSectionHashes = [:]; setLastSyncedHash(nil)
                updateSourceWatchers()
                applyRemoteStatus(status)
                return
            }
            lastSyncedHash = support != nil
                ? MacContextScraper.computeContentHash(sections: comparison, enabledSources: result.payload.enabledSources)
                : result.payload.contentHash
            lastSyncedSectionHashes = curHashes; setLastSyncedHash(lastSyncedHash); lastAutoScanAt = Date()
            applyRemoteStatus(status)
            if explicit, state.allowsLocalContext {
                if !backgroundAllowed { backgroundAllowed = true; installSystemObservers() }
                updateSourceWatchers()
            }
            if state.isAnalyzing { pollDistillationCompletion() }
        } catch {
            guard current == scope else { throw CancellationError() }
            publish { $0.lastError = error.localizedDescription }; throw error
        }
    }

    // MARK: Discovery requested by “Find on this Mac”

    /// A discovered key contributes a label and, for encrypted keys, a location to unlock.
    /// The original candidate may hold a plaintext secret. Never stage it in the coordinator.
    struct DiscoveredKey: Sendable {
        let item: MacDevAuthItem
        let kind: String
        let encryptedKey: URL?

        init(_ candidate: MacMigration.LocalDevAuthCandidate) {
            item = candidate.item
            kind = candidate.secretKind
            encryptedKey = candidate.isEncryptedSSH ? candidate.fileURL : nil
        }
    }

    public func autoConnectServices() async {
        guard let scope = current, localStarted, state.allowsLocalContext, !state.isAutoConnecting else { return }
        publish { $0.isAutoConnecting = true }
        defer { if session == scope { publish { $0.isAutoConnecting = false } } }

        let (apps, domains, mailDoms, meEmails, gitEmail, displayName) = (lastDiscoveredApps, lastDiscoveredDomains, lastDiscoveredMailDomains, lastMeEmails, lastGitEmail, lastDisplayName)
        let discovered = await Task.detached(priority: .utility) {
            let projects = MacProjectScanner.scanProjects()
            let remoteHosts = projects.compactMap { $0.remoteURL.isEmpty ? nil : $0.remoteURL.split(separator: "/").first.map(String.init) }
            let devAuth = MacMigration.discoverDevAuth(gitRemoteHosts: remoteHosts).map(DiscoveredKey.init)
            let mcp = MacMigration.discoverMCPServers(installedAppNamesAndBundles: apps, browsingDomains: domains, mailDomains: mailDoms, gitRemoteHosts: remoteHosts, projectDirectories: projects.map(\.localURL))
            return (projects, devAuth, mcp, MacMigration.discoverLocalEmailAccounts(meEmails: meEmails, gitEmail: gitEmail, displayName: displayName))
        }.value
        guard current == scope else { return }

        rememberProjects(discovered.0)
        await showDeveloperSignIns(discovered.1, scope: scope)
        guard current == scope else { return }
        let connections = try? await engine.connections()
        guard current == scope else { return }
        publish { $0.mcpConnections = Self.discoveredConnections(discovered.2, keeping: $0.mcpConnections, live: connections) }
        await showMailAccounts(discovered.3, scope: scope)
    }

    private func rememberProjects(_ found: [MacProjectScanner.DiscoveredProject]) {
        let prev = Dictionary(uniqueKeysWithValues: state.activeProjects.map { ($0.id, ($0.status, $0.detail)) })
        let projects = found.map { p -> MacProjectItem in
            stagedProjects[p.id] = p
            return makeProjectItem(p, status: prev[p.id]?.0 ?? .discovered, detail: prev[p.id]?.1)
        }
        let ids = Set(projects.map(\.id))
        publish { $0.activeProjects.removeAll { ids.contains($0.id) }; $0.activeProjects.append(contentsOf: projects) }
    }

    private func makeProjectItem(_ p: MacProjectScanner.DiscoveredProject, status: MacProjectItem.MigrationStatus = .discovered, detail: String? = nil) -> MacProjectItem {
        MacProjectItem(id: p.id, name: p.name, displayPath: p.displayPath, branch: p.branch, remoteURL: p.remoteURL, stack: p.stack,
                       dirtyFiles: p.dirtyFiles, unpushedCommits: p.unpushedCommits, cleanFileCount: p.cleanFileCount, cleanBytes: p.cleanBytes,
                       recommendedMigration: p.recommendedMigration, status: status, detail: detail)
    }

    private func showDeveloperSignIns(_ candidates: [DiscoveredKey], scope: MacContextScope) async {
        let existingVault = (try? await engine.vaultItems()) ?? []
        guard current == scope else { return }
        var uiItems = state.devAuthItems.filter { $0.id.hasPrefix("custom-") }
        stagedDevAuth.removeAll()
        for cand in candidates {
            var item = cand.item
            if let ex = existingVault.first(where: { $0.kind == cand.kind && cand.item.places.contains(where: $0.belongsTo.contains) }) {
                item.status = .connected; item.vaultRef = ex.reference
            } else if let url = cand.encryptedKey {
                stagedDevAuth[item.id] = url
                item.status = .needsPassphrase
            }
            uiItems.append(item)
        }
        publish { $0.devAuthItems = uiItems }
    }

    public func unlockDevAuth(_ id: String, passphrase: Secret) async throws {
        guard let scope = current, let keyURL = stagedDevAuth[id], let item = state.devAuthItems.first(where: { $0.id == id }) else { return }
        let passText = passphrase.handOver()
        let unlocked = try await Task.detached(priority: .userInitiated) { try MacMigration.decryptSSHKey(at: keyURL, passphrase: passText) }.value
        guard current == scope, stagedDevAuth[id] == keyURL else { throw CancellationError() }
        let kept = try await engine.keepInVault(unlocked, kind: "ssh-key", belongsTo: item.places)
        guard current == scope else { throw CancellationError() }
        devAuthBindings.removeAll { $0.label == item.label }
        devAuthBindings.append(.init(kind: item.kind.rawValue, label: item.label, places: kept.belongsTo, vaultRef: kept.reference))
        updateItem(\.devAuthItems, id: id) { $0.status = .connected; $0.vaultRef = kept.reference; $0.error = nil }
    }

    // MARK: MCP connections

    static func discoveredConnections(_ found: [MacMCPConnectionItem], keeping previous: [MacMCPConnectionItem],
                                      live: [PersonConnection]?) -> [MacMCPConnectionItem] {
        let byKey = Dictionary((live ?? []).map { (MacIO.urlKey($0.address), $0) }, uniquingKeysWith: { _, b in b })
        var seen = Set<String>()
        return (previous.filter { $0.connectionId != nil } + found).compactMap { candidate in
            let key = MacIO.urlKey(candidate.address)
            guard seen.insert(key).inserted else { return nil }
            var item = candidate
            if let conn = byKey[key] {
                item.connectionId = conn.id; item.signInAt = conn.signInAt
                if !conn.name.isEmpty { item.name = conn.name }
                if conn.state == "ready" && !Self.isAwaiting(conn) { item.status = .connected }
                else if !Self.isAwaiting(conn) { item.status = .failed }
                else if item.requiresCredentials || conn.signInAt == nil { item.requiresCredentials = true; item.status = .needsToken }
                else { item.status = .needsBrowserAuth }
            } else if live != nil || item.connectionId == nil {
                item.connectionId = nil; item.signInAt = nil
                item.status = item.requiresCredentials ? .needsToken : .discovered
            }
            return item
        }
    }

    public func addCustomMCPServer(address rawAddress: String) async throws {
        guard let scope = current else { return }
        let t = rawAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        let added = try await engine.addConnection(address: t.contains("://") ? t : "https://\(t)")
        guard current == scope else { throw CancellationError() }
        let awaiting = Self.isAwaiting(added), needsCreds = awaiting && added.signInAt == nil
        let item = MacMCPConnectionItem(id: added.address, name: added.name.isEmpty ? (URL(string: added.address)?.host ?? added.address) : added.name, address: added.address, source: "Added by address", status: awaiting ? (needsCreds ? .needsToken : .needsBrowserAuth) : .connected, requiresCredentials: needsCreds, connectionId: added.id, signInAt: added.signInAt)
        let norm = MacIO.urlKey(added.address)
        publish { $0.mcpConnections.removeAll { MacIO.urlKey($0.address) == norm }; $0.mcpConnections.insert(item, at: 0) }
    }

    public func addCustomDevAuth(origin rawOrigin: String, username: String, secret: Secret) async throws {
        guard let scope = current else { return }
        guard let origin = MacMigration.normalizeOrigin(rawOrigin), origin.hasPrefix("https://") else {
            throw TiloEngine.Problem.refused(code: "invalid_origin", reason: "Enter a valid https:// service address (for example https://api.example.com).")
        }
        let user = username.trimmingCharacters(in: .whitespacesAndNewlines), raw = secret.handOver().trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty else { return }
        let kind = user.isEmpty ? "key" : "login"
        let kept = try await engine.keepInVault(Protected(raw), kind: kind, belongsTo: [origin], username: user, sentIn: user.isEmpty ? "bearer" : "")
        guard current == scope else { throw CancellationError() }
        let host = URL(string: origin)?.host ?? origin
        let item = MacDevAuthItem(id: "custom-\(kind):\(origin):\(kept.reference)", kind: user.isEmpty ? .apiKey : .gitHTTPS, label: user.isEmpty ? "API key (\(host))" : "Login (\(host))", places: kept.belongsTo, status: .connected, vaultRef: kept.reference)
        devAuthBindings.append(.init(kind: item.kind.rawValue, label: item.label, places: kept.belongsTo, vaultRef: kept.reference))
        publish { $0.devAuthItems.insert(item, at: 0) }
        triggerQuietResyncIfNeeded()
    }

    private func ensureMCPConnection(_ id: String) async throws -> (connId: String, alreadyReady: Bool)? {
        guard let scope = current, let initial = state.mcpConnections.first(where: { $0.id == id }) else { return nil }
        updateItem(\.mcpConnections, id: id) { $0.status = .connecting; $0.error = nil }
        if let cid = initial.connectionId { return (cid, false) }
        let added = try await engine.addConnection(address: initial.address)
        guard current == scope else { throw CancellationError() }
        let ready = !added.needsSignIn && added.state == "ready"
        updateItem(\.mcpConnections, id: id) {
            $0.connectionId = added.id; $0.signInAt = added.signInAt
            if !added.name.isEmpty { $0.name = added.name }
            if ready { $0.status = .connected; $0.error = nil }
        }
        return (added.id, ready)
    }

    private func startMCPOAuth(_ id: String, clientId: String?, clientSecret: Secret?) async throws {
        guard let scope = current else { return }
        do {
            guard let (cid, ready) = try await ensureMCPConnection(id), !ready else { return }
            guard current == scope else { throw CancellationError() }
            let url = try await (clientId != nil
                ? engine.beginSignIn(to: cid, clientId: clientId!, clientSecret: clientSecret.map { Protected($0.handOver()) })
                : engine.beginSignIn(to: cid))
            guard current == scope else { throw CancellationError() }
            updateItem(\.mcpConnections, id: id) { $0.status = .needsBrowserAuth; $0.error = nil }
            NSWorkspace.shared.open(url); pollMCPConnectionsCompletion()
        } catch {
            guard current == scope else { throw CancellationError() }
            let msg = error.localizedDescription
            let noDCR = clientId == nil && ["automatic OAuth registration", "clientId", "did not say how to sign in"].contains { msg.localizedCaseInsensitiveContains($0) }
            updateItem(\.mcpConnections, id: id) {
                if noDCR { $0.requiresCredentials = true; $0.status = .needsToken; $0.error = nil }
                else { $0.status = clientId != nil ? .needsToken : .failed; $0.error = msg }
            }
            if !noDCR { throw error }
        }
    }

    public func authorizeMCP(_ id: String) async throws { try await startMCPOAuth(id, clientId: nil, clientSecret: nil) }
    public func authorizeMCP(_ id: String, clientId: String, clientSecret: Secret?) async throws { try await startMCPOAuth(id, clientId: clientId, clientSecret: clientSecret) }

    public func connectMCPWithToken(_ id: String, token: Secret) async throws {
        guard let scope = current else { return }
        do {
            guard let (cid, _) = try await ensureMCPConnection(id) else { return }
            guard current == scope else { throw CancellationError() }
            let updated = try await engine.setConnectionToken(to: cid, token: Protected(token.handOver()))
            guard current == scope else { throw CancellationError() }
            updateItem(\.mcpConnections, id: id) { if !updated.name.isEmpty { $0.name = updated.name }; $0.status = .connected; $0.error = nil }
        } catch {
            guard current == scope else { throw CancellationError() }
            updateItem(\.mcpConnections, id: id) { $0.status = .needsToken; $0.error = error.localizedDescription }
            throw error
        }
    }

    public func authorizeAllMCPs() async throws {
        guard let scope = current else { return }
        let pending = state.mcpConnections.filter { !$0.requiresCredentials && [.needsBrowserAuth, .discovered, .failed].contains($0.status) }.map(\.id)
        for (i, id) in pending.enumerated() {
            if i > 0 { try? await Task.sleep(for: .milliseconds(250)) }
            guard current == scope else { return }
            try? await authorizeMCP(id)
        }
    }

    private func pollMCPConnectionsCompletion() {
        guard let scope = current else { return }
        mcpPollTask?.cancel()
        mcpPollTask = Task { [weak self] in
            for d in [Duration.seconds(2), .seconds(3), .seconds(5), .seconds(8), .seconds(12), .seconds(15)] {
                try? await Task.sleep(for: d)
                guard let self, self.current == scope else { return }
                await self.refreshMCPConnectionStates()
                if !self.state.mcpConnections.contains(where: { $0.status == .needsBrowserAuth }) { return }
            }
        }
    }

    private func refreshMCPConnectionStates() async {
        guard let scope = current, !state.mcpConnections.isEmpty, let listed = try? await engine.connections(), current == scope else { return }
        let byId = Dictionary(listed.map { ($0.id, $0) }, uniquingKeysWith: { _, b in b })
        publish { s in
            for i in s.mcpConnections.indices {
                guard let cid = s.mcpConnections[i].connectionId, let live = byId[cid] else { continue }
                if !live.name.isEmpty { s.mcpConnections[i].name = live.name }
                if !Self.isAwaiting(live) { s.mcpConnections[i].status = live.state == "ready" ? .connected : .failed; s.mcpConnections[i].error = nil }
                else if s.mcpConnections[i].status != .needsBrowserAuth { s.mcpConnections[i].status = s.mcpConnections[i].requiresCredentials ? .needsToken : .needsBrowserAuth }
            }
        }
    }

    // MARK: Non-standard Mail & Projects

    private func showMailAccounts(_ localEmails: [MacMigration.DiscoveredLocalEmail], scope: MacContextScope) async {
        let existing: [String: PersonMailAccount]
        var problem: String?
        do {
            existing = Dictionary(try await engine.mailAccounts().map { ($0.address.lowercased(), $0) }, uniquingKeysWith: { _, b in b })
        } catch {
            existing = [:]
            problem = MacMailConnectItem.mailProblem(error, fallback: .macMailListFailed).said
        }
        guard current == scope else { return }
        var items: [MacMailConnectItem] = []
        for email in localEmails {
            let addr = email.address.lowercased()
            if let k = existing[addr], k.hasSecret {
                items.append(.init(id: addr, address: addr, displayName: k.displayName, username: addr, incomingHost: k.incomingHost, incomingPort: k.incomingPort, outgoingHost: k.outgoingHost, outgoingPort: k.outgoingPort, foundHow: "already connected", status: .connected))
            } else if MacMigration.isStandardOAuthDomain(addr) {
                items.append(.init(id: addr, address: addr, displayName: email.displayName, status: .standardOAuth))
            } else if let problem {
                items.append(.init(id: addr, address: addr, displayName: email.displayName, status: .failed, error: problem))
            } else {
                items.append(.init(id: addr, address: addr, displayName: email.displayName,
                                   incomingHost: email.localIncomingHost ?? "", outgoingHost: email.localOutgoingHost ?? "", status: .needsPassword))
            }
        }
        publish { $0.mailAccounts = items }
    }

    public func connectMail(_ address: String, password: Secret) async throws {
        let key = address.lowercased()
        guard let scope = current, !password.isEmpty,
              let item = state.mailAccounts.first(where: { $0.id == key }), item.status == .needsPassword else {
            throw CancellationError()
        }
        updateItem(\.mailAccounts, id: key) { $0.status = .connecting; $0.error = nil }
        let result = try await item.connect(using: engine, password: password) {
            self.current == scope && self.state.mailAccounts.contains { $0.id == key && $0.status == .connecting }
        }
        guard current == scope else { throw CancellationError() }
        updateItem(\.mailAccounts, id: key) { $0 = result }
        if let message = result.error { throw SourceProblem.refused(message) }
    }

    public func addProjectFolder(_ url: URL) async throws {
        guard let scope = current else { return }
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        let inspected = await Task.detached(priority: .userInitiated) { MacProjectScanner.inspectFolder(url) }.value
        guard current == scope else { throw CancellationError() }
        stagedProjects[inspected.id] = inspected
        let item = makeProjectItem(inspected)
        publish { $0.activeProjects.removeAll { $0.id == item.id }; $0.activeProjects.insert(item, at: 0) }
    }

    public func cancelProjectSync(_ id: String) {
        projectSyncTasks.removeValue(forKey: id)?.cancel()
        updateItem(\.activeProjects, id: id) { if $0.status == .migrating { $0.status = .discovered; $0.detail = "Sync cancelled" } }
    }

    public func migrateProject(_ id: String) async throws {
        guard let scope = current, let proj = stagedProjects[id], state.activeProjects.contains(where: { $0.id == id }) else { return }
        projectSyncTasks[id]?.cancel()
        updateItem(\.activeProjects, id: id) { $0.status = .migrating; $0.detail = "Preparing sync…" }
        let cache = projectBlobCaches[id] ?? [:]
        var capturedError: Error?
        let task = Task { @MainActor [weak self] in
            guard let self, self.current == scope else { return }
            do {
                let (o, nextCache) = try await MacProjectScanner.syncProjectToWorkspaceFiles(proj, through: self.engine, cachedBlobs: cache, onProgress: { [weak self] _, _, st in
                    guard let self, self.current == scope else { return }
                    self.updateItem(\.activeProjects, id: id) { $0.detail = st }
                })
                guard self.current == scope else { return }
                self.projectBlobCaches[id] = nextCache
                let summary = (o.reusedFiles > 0 && o.uploadedFiles == 0) ? "\(o.workspaceFolder) · \(o.totalFiles) files up to date"
                    : o.reusedFiles > 0 ? "\(o.workspaceFolder) · +\(o.uploadedFiles) updated (\(o.totalFiles) total)"
                    : o.truncated ? "\(o.workspaceFolder) · \(o.totalFiles) files synced (cap reached)" : "\(o.workspaceFolder) · \(o.totalFiles) files synced"
                self.updateItem(\.activeProjects, id: id) { $0.status = .migrated; $0.detail = summary }
            } catch is CancellationError {
                guard self.current == scope else { return }
                self.updateItem(\.activeProjects, id: id) { $0.status = .discovered; $0.detail = "Sync cancelled" }
            } catch {
                guard self.current == scope else { return }
                capturedError = error
                self.updateItem(\.activeProjects, id: id) { $0.status = .failed; $0.detail = error.localizedDescription }
            }
            self.projectSyncTasks.removeValue(forKey: id)
        }
        projectSyncTasks[id] = task; await task.value
        if let capturedError { throw capturedError }
    }

    // MARK: Password Vault Migration

    private func stageVaultPending(label: String, rawData: Data? = nil, bwCLI: Bool = false) {
        resetVaultStaging(); pendingEncryptedVaultData = rawData; pendingBWCLI = bwCLI
        publish { $0.vaultImport.sourceLabel = label; $0.vaultImport.pendingEncryptedLabel = label; $0.vaultImport.candidates = []; $0.vaultImport.lastError = nil }
    }

    public func loadVaultExportFile(_ url: URL) async throws {
        guard let scope = current else { return }
        let parsed = try await Task.detached(priority: .userInitiated) { try MacMigration.parsePasswordExportFile(url) }.value
        guard current == scope else { throw CancellationError() }
        switch parsed {
        case .ready(let label, let records):
            resetVaultStaging(); stagedVaultRecords = records
            publish { $0.vaultImport.sourceLabel = label; $0.vaultImport.pendingEncryptedLabel = nil; $0.vaultImport.candidates = records.map(\.candidate); $0.vaultImport.lastError = records.isEmpty ? "No credentials were found in that file." : nil }
        case .needsBitwardenPassword(let label, let rawData):
            stageVaultPending(label: label, rawData: rawData)
        }
    }

    public func startBitwardenCLIImport() { stageVaultPending(label: "Bitwarden CLI (`bw`)", bwCLI: true) }

    public func unlockVaultImport(masterPassword: Secret) async throws {
        guard let scope = current else { return }
        let pass = masterPassword.handOver(), rawData = pendingEncryptedVaultData, useCLI = pendingBWCLI
        do {
            let records = try await Task.detached(priority: .userInitiated) {
                if let rawData { return try MacMigration.decryptBitwardenEncryptedJSON(rawData, masterPassword: pass) }
                if useCLI { return try MacMigration.unlockAndReadBitwardenCLI(masterPassword: pass) }
                return [MacMigration.ParsedVaultRecord]()
            }.value
            guard current == scope else { throw CancellationError() }
            resetVaultStaging(); stagedVaultRecords = records
            publish { $0.vaultImport.pendingEncryptedLabel = nil; $0.vaultImport.candidates = records.map(\.candidate); $0.vaultImport.lastError = records.isEmpty ? "Unlocked vault contained no login items." : nil }
        } catch {
            guard current == scope else { throw CancellationError() }
            publish { $0.vaultImport.lastError = error.localizedDescription }; throw error
        }
    }

    public func toggleVaultCandidate(_ id: String, selected: Bool) { updateItem(\.vaultImport.candidates, id: id) { $0.selected = selected } }

    public func commitVaultImport() async throws {
        guard let scope = current else { return }
        let selectedIds = Set(state.vaultImport.candidates.filter(\.selected).map(\.id))
        let chosen = stagedVaultRecords.filter { selectedIds.contains($0.candidate.id) }
        guard !chosen.isEmpty else { return }
        publish { $0.vaultImport.isImporting = true; $0.vaultImport.lastError = nil }
        defer { if session == scope { resetVaultStaging(); publish { $0.vaultImport.isImporting = false } } }
        var imported = 0, skipped = 0
        for rec in chosen {
            guard current == scope else { throw CancellationError() }
            do {
                _ = try await engine.keepInVault(Protected(rec.password), kind: rec.candidate.kind, belongsTo: [rec.candidate.origin], username: rec.candidate.username)
                guard current == scope else { throw CancellationError() }
                imported += 1
                if let seed = rec.totpSeed, !seed.isEmpty { _ = try? await engine.keepInVault(Protected(seed), kind: "code-generator", belongsTo: [rec.candidate.origin], username: rec.candidate.username) }
            } catch { skipped += 1 }
        }
        guard current == scope else { throw CancellationError() }
        publish { $0.vaultImport.importedCount += imported; $0.vaultImport.skippedCount += skipped; $0.vaultImport.candidates = [] }
    }

    public func clearVaultImport() {
        resetVaultStaging()
        publish { $0.vaultImport = MacVaultImportState(bwCLIAvailable: MacMigration.findBitwardenCLI() != nil, importedCount: $0.vaultImport.importedCount, skippedCount: $0.vaultImport.skippedCount) }
    }

    // MARK: Local iPhone / iPad Backups

    private func analyzeAndRecordBackup(_ bak: MacIPhoneBackup.DiscoveredBackup, password: String?, priority: TaskPriority) async throws {
        guard let scope = current else { throw CancellationError() }
        let lookup = lastContactsLookup
        updateItem(\.localBackups, id: bak.id) { $0.status = .unlocking; $0.error = nil }
        do {
            let extracted = try await Task.detached(priority: priority) { try MacIPhoneBackup.analyzeBackup(bak, password: password, contactsByHandle: lookup) }.value
            guard current == scope else { throw CancellationError() }
            extractedBackups[bak.id] = extracted
            updateItem(\.localBackups, id: bak.id) { $0.status = .analyzed; $0.extractedCount = extracted.totalItemCount; $0.error = nil }
        } catch {
            guard current == scope else { throw CancellationError() }
            updateItem(\.localBackups, id: bak.id) { $0.status = bak.isEncrypted ? .needsPassword : .failed; $0.error = error.localizedDescription }
            throw error
        }
    }

    private func refreshDiscoveredBackups() async {
        guard let scope = current else { return }
        let discovered = await Task.detached(priority: .utility) { MacIPhoneBackup.discoverBackups() }.value
        guard current == scope else { return }
        let prevByID = Dictionary(state.localBackups.map { ($0.id, $0) }, uniquingKeysWith: { _, b in b })
        stagedBackups.removeAll()
        let uiItems = discovered.map { bak -> MacLocalBackupItem in
            stagedBackups[bak.id] = bak
            let ex = extractedBackups[bak.id], prev = prevByID[bak.id]
            let status: MacLocalBackupItem.Status = ex != nil ? .analyzed : (bak.isEncrypted ? (prev?.status == .unlocking ? .unlocking : .needsPassword) : .discovered)
            return MacLocalBackupItem(id: bak.id, deviceName: bak.deviceName, productType: bak.productType, iosVersion: bak.iosVersion, lastBackupDate: bak.lastBackupDate, isEncrypted: bak.isEncrypted, status: status, extractedCount: ex?.totalItemCount ?? 0, error: ex == nil && bak.isEncrypted ? prev?.error : nil)
        }
        publish { $0.localBackups = uiItems }
        for bak in discovered where !bak.isEncrypted && extractedBackups[bak.id] == nil {
            guard current == scope else { return }
            try? await analyzeAndRecordBackup(bak, password: nil, priority: .utility)
        }
    }

    public func unlockLocalBackup(_ id: String, password: Secret) async throws {
        guard let scope = current, let bak = stagedBackups[id] else { return }
        try await analyzeAndRecordBackup(bak, password: password.handOver(), priority: .userInitiated)
        guard current == scope else { throw CancellationError() }
        try await scan(explicit: false, forceUpload: true)
    }

    // MARK: Remote status, polling & live observers

    private func discardLearning() {
        learningOffer = nil
        engine.discardFullAnalysis()
        state.learning = .idle
    }

    public func cancelLearning(_ review: MacLearningReview) {
        guard learningOffer?.displayed == review else { return }
        discardLearning()
        publish { $0.learning = .idle }
    }

    /// The caller has verified the primary and read ordinary signed status.
    /// No legacy retry ID, model selection or local permission can stand in for
    /// the host's explicit full-version offer.
    private func readLearning(in scope: MacContextScope, status: DeviceContextStatusDTO, revision: Int) async -> Bool {
        guard !state.hasCompletedOnboardingStep, !releaseUnconfirmed else { return false }
        let attempted = scope.attempt(in: defaults)
        guard attempted != nil || MacLearningOffer.pending(status) != nil else { return false }
        if let offer = learningOffer, offer.matches(status), Date.now < offer.displayed.expires { return true }
        if learningOffer != nil { discardLearning() }
        let result = try? await scope.learning(using: engine)
        guard current == scope, statusRevision == revision else { return true }
        guard await verifyPrimary(), current == scope, statusRevision == revision else {
            if current == scope, statusRevision == revision { unavailable() }
            return true
        }
        if let attempted {
            acceptLearning(result, status: status, expected: attempted, in: scope)
            return true
        }
        // A pre-feature host can only provide the ordinary check or retry.
        guard let result else { return false }
        applyRemoteStatus(status)
        switch result {
        case .offered(let value):
            guard let offer = MacLearningOffer(value, status: status) else { engine.discardFullAnalysis(); return true }
            learningOffer = offer
            publish { $0.learning = .offered(offer.displayed) }
        case .consumed: publish { $0.learning = .consumed }
        case .held: publish { $0.learning = .held }
        case .spendLimitRequired: publish { $0.learning = .spendLimitRequired }
        case .notStarted: unavailable()
        case .learned: publish { $0.learning = .uncertain }
        }
        return true
    }

    public func approveLearning(_ displayed: MacLearningReview) async {
        guard let scope = current, !readingStatus, !continuing, !state.isScanning, retryingReview == nil,
              !state.hasCompletedOnboardingStep, !releaseUnconfirmed, scope.attempt(in: defaults) == nil,
              let offer = learningOffer, offer.displayed == displayed, state.learning == .offered(displayed) else { return }
        readingStatus = true
        defer { if session == scope { readingStatus = false } }
        let revision = statusRevision
        guard let latest = try? await scope.status(using: engine), current == scope, statusRevision == revision,
              await verifyPrimary(), current == scope, statusRevision == revision else {
            if current == scope, statusRevision == revision { unavailable() }
            return
        }
        // Back, Cancel and a new session all invalidate this particular press.
        guard learningOffer?.displayed == displayed else { return }
        guard offer.matches(latest), Date.now < displayed.expires else {
            unavailable()
            return
        }
        learningOffer = nil
        scope.rememberAttempt(offer.revisions, in: defaults)
        publish { $0.learning = .submitting }
        // The user can leave while WebKit is waiting. A cancelled waiter
        // must not strand the panel in its submitting state.
        defer {
            if session == scope, state.learning == .submitting {
                unavailable()
                publish { $0.learning = .uncertain }
            }
        }
        let reply = try? await scope.learning(using: engine, approval: offer.value)
        guard current == scope, statusRevision == revision else { return }
        if reply == .notStarted {
            // Nothing was claimed. Check can read a new offer, but cannot
            // carry this press over to that offer or repeat a submission.
            scope.clearAttempt(in: defaults)
            unavailable()
            publish { $0.learning = .held }
            return
        }
        if case .learned(let count) = reply { scope.recordReceipt(count, in: defaults) }
        // An invocation receipt alone is not evidence that the facts survived.
        // On interruption the same read path is available on Check and restart.
        let durable = try? await scope.learning(using: engine)
        guard current == scope, statusRevision == revision else { return }
        guard let status = try? await scope.status(using: engine), current == scope, statusRevision == revision,
              await verifyPrimary(), current == scope, statusRevision == revision else {
            if current == scope, statusRevision == revision { unavailable() }
            return
        }
        let confirmed = reply == nil || reply == durable ? durable : nil
        acceptLearning(confirmed, status: status, expected: offer.revisions, in: scope)
    }

    private func acceptLearning(_ result: FullAnalysisResult?, status: DeviceContextStatusDTO,
                                expected: [String: String], in scope: MacContextScope) {
        let check = MacContextScope.check(status)
        guard check != .unavailable, MacContextScope.revisions(status) == expected else {
            unavailable()
            return
        }
        if case .learned(let count) = result, scope.matchesReceipt(count, in: defaults),
           status.devices.count == 1, status.devices.first?.distilledFactsCount == count {
            if status.briefingReady, !status.distillationPending, check == nil || check == .held,
               status.distillationStage != "failed" {
                learnedReceipt = (expected, count)
                scope.confirmLearning(in: defaults)
                applyRemoteStatus(status)
                return
            }
            if check == nil, status.distillationStage == "briefing", !status.briefingReady {
                applyRemoteStatus(status)
                return
            }
        }
        // A consumed invocation can have an unknown outcome. Keep checking
        // passive status only, even when a host offers another approval.
        unavailable()
        publish {
            switch result {
            case .held: $0.learning = .held
            case .consumed: $0.learning = .consumed
            default: $0.learning = .uncertain
            }
        }
    }

    private func unavailable() {
        discardLearning()
        briefingRevisions = nil
        stopLocalWork()
        introHeld = false
        cancelScan()
        publish {
            $0.contextCheck = .unavailable
            $0.hasCompletedOnboardingStep = false
            $0.reviewRetry = nil
            $0.distillationDetail = nil
            $0.distillationStage = nil
            $0.briefingReady = false
            $0.lifeSummary = ""
        }
    }

    public func refreshRemoteStatus() async {
        guard let scope = current, !readingStatus, !continuing, retryingReview == nil, !state.isScanning else { return }
        readingStatus = true
        defer { if session == scope { readingStatus = false } }
        await reconcileStatus(in: scope)
    }

    private func reconcileStatus(in scope: MacContextScope, confirmed: [String: String]? = nil) async {
        let revision = statusRevision
        let status = try? await scope.status(using: engine)
        guard current == scope, statusRevision == revision else { return }
        guard let status, await verifyPrimary() else {
            if current == scope, statusRevision == revision { unavailable() }
            return
        }
        guard current == scope, statusRevision == revision else { return }
        if await readLearning(in: scope, status: status, revision: revision) { return }
        let starting = state.contextCheck == .checking
        applyRemoteStatus(status, confirmed: confirmed)
        if state.allowsLocalContext, !localStarted {
            localStarted = true
            // A status check after a stop must not resume a previous scan.
            // A new launch or a newly approved local scan can restore watchers.
            backgroundAllowed = starting && allowStartupScan && scope.allowsBackground(state.enabledSources, in: defaults)
            startLocal(self)
        }
        if starting, state.isAnalyzing { pollDistillationCompletion() }
    }

    public func retryReview(_ attempt: MacReviewRetry) async throws {
        guard let scope = current, !state.isScanning, !readingStatus, !continuing, state.analysisFailed, state.distillationPending,
              state.reviewRetry == attempt, retryingReview == nil else { return }
        retryingReview = attempt
        statusRevision += 1
        let revision = statusRevision
        defer { if retryingReview == attempt { retryingReview = nil } }
        // The displayed offer may have been withdrawn or replaced while the
        // window was open. A new offer always needs a new press.
        guard let latest = try? await scope.status(using: engine), current == scope, statusRevision == revision,
              await verifyPrimary(), current == scope, statusRevision == revision else {
            if current == scope, statusRevision == revision { unavailable() }
            return
        }
        guard MacContextScope.check(latest) == nil, scope.retryOffer(for: latest) == attempt,
              submittedOffers.insert(attempt.id).inserted else {
            applyRemoteStatus(latest)
            return
        }
        publish { $0.reviewRetry = nil }
        defer { if current == scope, statusRevision == revision { unavailable() } }
        try await scope.retryReview(attempt, using: engine, isCurrent: {
            current == scope && statusRevision == revision && !state.isScanning
        }) { status in
            // A receipt can outlive the primary's activation on the same page.
            // Revalidate after the read on both success and refusal. The defer
            // above clears unverified results only for the original session.
            guard await verifyPrimary(), current == scope, statusRevision == revision else { return }
            applyRemoteStatus(status)
            if state.isAnalyzing { pollDistillationCompletion() }
        }
    }

    private func applyRemoteStatus(_ status: DeviceContextStatusDTO, confirmed: [String: String]? = nil) {
        statusRevision += 1
        if learningOffer != nil { discardLearning() }
        state.learning = .idle
        // A later poll cannot substitute for our receipt. A still-held
        // briefing remains available for another explicit Continue.
        if releaseUnconfirmed, !status.introHeld {
            guard let confirmed, MacContextScope.releasedBriefing(status) == confirmed else {
                unavailable()
                return
            }
            releaseUnconfirmed = false
        }
        let check = MacContextScope.check(status)
        guard check != .unavailable else { unavailable(); return }
        if let learnedReceipt, status.briefingReady, MacContextScope.revisions(status) == learnedReceipt.upload,
           status.devices.first?.distilledFactsCount != learnedReceipt.count {
            unavailable()
            return
        }
        let offer = check == nil ? current?.retryOffer(for: status).flatMap { submittedOffers.contains($0.id) ? nil : $0 } : nil
        briefingRevisions = status.briefingReady && !status.distillationPending ? MacContextScope.briefing(status) : nil
        introHeld = status.introHeld
        let own = status.devices.first { $0.deviceId == deviceId }
        if let scope = current, !status.distillationPending, check == nil,
           status.distillationStage != "failed", let base = scope.baseHash(in: defaults), own?.contentHash != base {
            // A remote deletion or replacement must not be reversed by an
            // automatic full upload. A new explicit scan can establish consent.
            scope.revoke(nil, in: defaults)
            lastSyncedHash = ""; lastSyncedSectionHashes = [:]; setLastSyncedHash(nil)
            updateSourceWatchers()
        }
        let counts = Dictionary(uniqueKeysWithValues: (own?.itemCounts ?? [:]).compactMap { k, v in MacContextSource(rawValue: k).map { ($0, v) } })
        let continued = current?.continued(status, in: defaults) == true
        publish {
            $0.hasCompletedOnboardingStep = continued
            $0.distillationPending = status.distillationPending; $0.distillationStage = status.distillationStage
            $0.contextCheck = check; $0.reviewRetry = offer
            $0.distillationDetail = status.distillationDetail; $0.briefingReady = status.briefingReady; $0.lifeSummary = check == nil || check == .held ? status.lifeSummary : ""
            if let own {
                if own.updatedAtMs > 0 { $0.lastSyncedAt = Date(timeIntervalSince1970: Double(own.updatedAtMs) / 1000.0) }
                $0.lastDistilledAt = own.distilledAtMs > 0 ? Date(timeIntervalSince1970: Double(own.distilledAtMs) / 1000.0) : nil
                $0.distilledFactsCount = own.distilledFactsCount
                $0.itemCounts = counts
            } else {
                $0.lastSyncedAt = nil; $0.lastDistilledAt = nil; $0.distilledFactsCount = 0; $0.itemCounts = [:]
            }
        }
        if !state.allowsLocalContext { stopLocalWork() }
    }

    private func pollDistillationCompletion() {
        guard let scope = current else { return }
        distillPollTask?.cancel()
        distillPollTask = Task { [weak self] in
            var elapsed = 0
            while elapsed < 720 {
                let wait = elapsed < 30 ? 3 : 5; try? await Task.sleep(for: .seconds(wait)); elapsed += wait
                guard let self, self.current == scope else { return }
                await self.refreshRemoteStatus()
                if self.current == scope, !self.state.isAnalyzing {
                    if self.state.isBriefingReady { await self.onDistillationCompleted?() }
                    return
                }
            }
        }
    }

    private func installSystemObservers() {
        func observe(_ c: NotificationCenter, _ n: Notification.Name, _ f: @escaping @MainActor (MacContextCoordinator) async -> Void) {
            observers.append(c.addObserver(forName: n, object: nil, queue: .main) { [weak self] _ in Task { @MainActor [weak self] in if let self { await f(self) } } })
        }
        observe(.default, NSApplication.didBecomeActiveNotification) { me in
            guard me.backgroundScope != nil else { return }
            me.refreshPermissions(); await me.refreshMCPConnectionStates()
            if let scope = me.current, me.state.isAnalyzing || me.state.distillationPending {
                await me.refreshRemoteStatus()
                if me.current == scope, me.state.isBriefingReady { await me.onDistillationCompleted?() }
            }
        }
        observe(.default, .EKEventStoreChanged) { await $0.autoScanIfDue() }
        observe(.default, .CNContactStoreDidChange) { await $0.autoScanIfDue() }
        observe(NSWorkspace.shared.notificationCenter, NSWorkspace.didWakeNotification) { await $0.autoScanIfDue() }
    }

    private func installLiveDatabaseWatchers() {
        guard let scope = backgroundScope else { return }
        let home = FileManager.default.homeDirectoryForCurrentUser
        var paths: [String] = []
        if state.enabledSources.contains(.messages) {
            paths += ["Library/Messages/chat.db-wal", "Library/Messages", "Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite-wal", "Library/Group Containers/group.com.apple.usernoted/db2"]
        }
        if !state.enabledSources.isDisjoint(with: [.messages, .notes, .reminders]) { paths.append("Library/Application Support/Wispr Flow/flow.sqlite-wal") }
        for rel in paths {
            let fd = open(home.appendingPathComponent(rel).path, O_EVTONLY)
            guard fd >= 0 else { continue }
            let src = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .extend, .attrib, .rename], queue: .main)
            src.setEventHandler { [weak self] in if self?.backgroundScope == scope { self?.scheduleDebouncedWALSync() } }
            src.setCancelHandler { close(fd) }; src.resume(); walWatchSources.append(src)
        }
    }

    private func scheduleDebouncedWALSync() {
        guard let scope = backgroundScope, walDebounceTask == nil else { return }
        let wait = walDebounceSeconds
        walDebounceTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard let self, self.backgroundScope == scope else { return }
            self.walDebounceTask = nil; await self.autoScanIfDue()
        }
    }

    private func startPeriodicLoopIfNeeded() {
        guard periodicTask == nil, let scope = backgroundScope else { return }
        periodicTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: self?.periodicInterval ?? .seconds(1800))
                guard let self, self.backgroundScope == scope else { return }
                await self.autoScanIfDue()
            }
        }
    }

    private func autoScanIfDue() async {
        guard backgroundScope != nil else { return }
        if let last = lastAutoScanAt, Date().timeIntervalSince(last) < minAutoScanGap { return }
        try? await scan(explicit: false, forceUpload: false)
    }
}
#endif
