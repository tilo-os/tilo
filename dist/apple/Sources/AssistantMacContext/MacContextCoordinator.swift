#if os(macOS)
import AppKit
import AssistantCore
import Contacts
import EventKit
import Foundation
import TiloLive

/// Ongoing macOS background sync coordinator for `so.tilo.assistant/assistant.context`.
@MainActor
public final class MacContextCoordinator {
    private static let enabledKey = "TiloMacContextEnabledSources"
    private static let onboardedWorkspacesKey = "TiloMacContextOnboardedWorkspaces"
    private static let lastHashesByWorkspaceKey = "TiloMacContextLastHashesByWorkspace"
    private static let legacyOnboardedKey = "TiloMacContextOnboarded"
    private static let legacyLastHashKey = "TiloMacContextLastHash"

    private let engine: TiloEngine
    private let defaults: UserDefaults
    private let deviceId: String
    private var state: MacContextState
    private var listeners: [UUID: AsyncStream<MacContextState>.Continuation] = [:]
    public var onDistillationCompleted: (@MainActor () async -> Void)?

    private var isSignedIn = false, pendingBWCLI = false
    private var activeWorkspaceKey: String?
    private var lastSyncedHash = "", lastGitEmail = "", lastDisplayName = ""
    private var lastSyncedSectionHashes: [MacContextSource: String] = [:]
    private var lastAutoScanAt: Date?
    private var periodicTask, distillPollTask, mcpPollTask, walDebounceTask: Task<Void, Never>?
    private var walWatchSources: [DispatchSourceFileSystemObject] = []
    private var observers: [NSObjectProtocol] = []
    private var eventStore: EKEventStore?
    private var confirmedGrants: Set<MacContextPermissionKind> = []

    private var stagedDevAuth: [String: MacMigration.LocalDevAuthCandidate] = [:]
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

    public init(engine: TiloEngine, defaults: UserDefaults = .standard) {
        self.engine = engine; self.defaults = defaults
        self.deviceId = MacContextScraper.stableDeviceId(defaults: defaults)
        let enabled = defaults.stringArray(forKey: Self.enabledKey).map { Set($0.compactMap(MacContextSource.init(rawValue:))) } ?? Set(MacContextSource.allCases)
        let perms = MacContextPermissionsManager.probe()
        self.state = MacContextState(
            isSupported: true, hasCompletedOnboardingStep: false, enabledSources: enabled, permissions: perms,
            vaultImport: MacVaultImportState(bwCLIAvailable: MacMigration.findBitwardenCLI() != nil)
        )
        ensureEventStoreIfGranted(for: perms)
        installSystemObservers()
    }

    isolated deinit {
        cancelBackgroundTasks()
        projectSyncTasks.values.forEach { $0.cancel() }
        for token in observers {
            NotificationCenter.default.removeObserver(token)
            NSWorkspace.shared.notificationCenter.removeObserver(token)
        }
    }

    private func cancelBackgroundTasks() {
        periodicTask?.cancel(); periodicTask = nil
        distillPollTask?.cancel(); distillPollTask = nil
        mcpPollTask?.cancel(); mcpPollTask = nil
        walDebounceTask?.cancel(); walDebounceTask = nil
        walWatchSources.forEach { $0.cancel() }; walWatchSources.removeAll()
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
    private func triggerQuietResyncIfNeeded() { if state.hasSyncedData && !state.isScanning { Task { [weak self] in try? await self?.scanAndSyncNow(forceUpload: false) } } }
    private func resetVaultStaging() { stagedVaultRecords.removeAll(); pendingEncryptedVaultData = nil; pendingBWCLI = false }
    private static func isAwaiting(_ c: PersonConnection) -> Bool { c.needsSignIn || c.state == "needs-sign-in" || c.state == "sign-in-ran-out" }

    // MARK: Workspace-scoped persistence & session lifecycle

    static func workspaceScopeKey(personID: String, workspaceID: String) -> String? {
        let p = personID.trimmingCharacters(in: .whitespacesAndNewlines), w = workspaceID.trimmingCharacters(in: .whitespacesAndNewlines)
        return w.isEmpty ? nil : (p.isEmpty ? w : "\(p):\(w)")
    }

    private func markCurrentWorkspaceOnboarded() {
        defaults.removeObject(forKey: Self.legacyOnboardedKey)
        guard let key = activeWorkspaceKey else { return }
        var saved = defaults.stringArray(forKey: Self.onboardedWorkspacesKey) ?? []
        if !saved.contains(key) { saved.append(key); defaults.set(Array(saved.suffix(64)), forKey: Self.onboardedWorkspacesKey) }
    }

    private func setLastSyncedHash(_ hash: String?) {
        defaults.removeObject(forKey: Self.legacyLastHashKey)
        guard let key = activeWorkspaceKey else { return }
        var hashes = defaults.dictionary(forKey: Self.lastHashesByWorkspaceKey) as? [String: String] ?? [:]
        hashes[key] = hash; defaults.set(hashes, forKey: Self.lastHashesByWorkspaceKey)
    }

    public func handleSignedIn(personID: String = "", workspaceID: String = "") {
        isSignedIn = true
        let key = Self.workspaceScopeKey(personID: personID, workspaceID: workspaceID)
        activeWorkspaceKey = key
        lastSyncedHash = key.flatMap { (defaults.dictionary(forKey: Self.lastHashesByWorkspaceKey) as? [String: String])?[$0] } ?? ""
        let onboarded = key.map { (defaults.stringArray(forKey: Self.onboardedWorkspacesKey) ?? []).contains($0) } ?? false
        publish { $0.hasCompletedOnboardingStep = onboarded }
        refreshPermissions(); startPeriodicLoopIfNeeded(); installLiveDatabaseWatchers()
        Task { [weak self] in
            guard let self else { return }
            if !onboarded, let held = try? await self.engine.setDeviceOnboardingHold(true) { self.applyRemoteStatus(held) }
            if let status = try? await self.engine.deviceContextStatus() {
                self.applyRemoteStatus(status)
                if !self.state.hasCompletedOnboardingStep && status.hasContext && !status.distillationPending && !status.lifeSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    self.markCurrentWorkspaceOnboarded(); self.publish { $0.hasCompletedOnboardingStep = true }
                    _ = try? await self.engine.setDeviceOnboardingHold(false)
                } else if self.state.isAnalyzing { self.pollDistillationCompletion() }
            }
            if self.state.hasCompletedOnboardingStep && !self.state.enabledSources.isEmpty { await self.autoScanIfDue(forceIfEmpty: !self.state.hasSyncedData) }
            else if !self.state.hasCompletedOnboardingStep { await self.autoConnectServices() }
        }
    }

    public func handleSignedOut() {
        isSignedIn = false; activeWorkspaceKey = nil; cancelBackgroundTasks()
        lastSyncedHash = ""; lastSyncedSectionHashes = [:]
        defaults.removeObject(forKey: Self.legacyOnboardedKey); defaults.removeObject(forKey: Self.legacyLastHashKey)
        stagedDevAuth.removeAll(); devAuthBindings.removeAll(); stagedProjects.removeAll()
        resetVaultStaging(); stagedBackups.removeAll(); extractedBackups.removeAll(); lastContactsLookup.removeAll()
        let enabled = state.enabledSources, perms = state.permissions
        publish { $0 = MacContextState(isSupported: true, hasCompletedOnboardingStep: false, enabledSources: enabled, permissions: perms, vaultImport: MacVaultImportState(bwCLIAvailable: MacMigration.findBitwardenCLI() != nil)) }
    }

    // MARK: Permissions & Source controls

    private func ensureEventStoreIfGranted(for p: MacContextPermissions) {
        if (p.calendar == .granted || p.reminders == .granted) && eventStore == nil { eventStore = EKEventStore() }
    }

    public func refreshPermissions() {
        let rawOS = MacContextPermissionsManager.probe()
        if rawOS.contacts == .denied { confirmedGrants.remove(.contacts) }
        if rawOS.calendar == .denied { confirmedGrants.remove(.calendar) }
        if rawOS.reminders == .denied { confirmedGrants.remove(.reminders) }
        let probed = MacContextPermissionsManager.probe(confirmedGrants: confirmedGrants)
        ensureEventStoreIfGranted(for: probed)
        let fdaJustGranted = state.permissions.fullDiskAccess != .granted && probed.fullDiskAccess == .granted
        publish { $0.permissions = probed }
        if probed.fullDiskAccess == .granted { Task { [weak self] in await self?.refreshDiscoveredBackups() } }
        if fdaJustGranted && isSignedIn && state.hasCompletedOnboardingStep && !state.enabledSources.isEmpty {
            Task { [weak self] in try? await self?.scanAndSyncNow(forceUpload: true) }
        }
    }

    public func requestPermission(_ kind: MacContextPermissionKind) async {
        if await MacContextPermissionsManager.request(kind) { confirmedGrants.insert(kind); eventStore?.reset() }
        refreshPermissions()
    }
    public func openSettings(_ kind: MacContextPermissionKind) { MacContextPermissionsManager.openSettings(for: kind) }

    public func completeOnboardingStep() {
        markCurrentWorkspaceOnboarded(); publish { $0.hasCompletedOnboardingStep = true }; startPeriodicLoopIfNeeded()
        if isSignedIn { Task { [weak self] in _ = try? await self?.engine.setDeviceOnboardingHold(false) } }
    }

    public func setSource(_ source: MacContextSource, enabled: Bool) async throws {
        var next = state.enabledSources
        if enabled { next.insert(source) } else { next.remove(source) }
        defaults.set(next.map(\.rawValue).sorted(), forKey: Self.enabledKey)
        publish { $0.enabledSources = next; $0.lastError = nil }
        guard isSignedIn else { return }
        if !enabled {
            applyRemoteStatus(try await engine.clearDeviceContext(deviceId: deviceId, source: source.rawValue))
            lastSyncedHash = ""; lastSyncedSectionHashes = [:]; setLastSyncedHash(nil)
        } else if state.hasCompletedOnboardingStep { try await scanAndSyncNow(forceUpload: true) }
    }

    public func clear(source: MacContextSource?) async throws {
        guard isSignedIn else { return }
        applyRemoteStatus(try await engine.clearDeviceContext(deviceId: source == nil ? nil : deviceId, source: source?.rawValue))
        lastSyncedHash = ""; lastSyncedSectionHashes = [:]; setLastSyncedHash(nil)
        if source == nil {
            publish { $0.itemCounts = [:]; $0.lifeSummary = ""; $0.lastSyncedAt = nil; $0.lastDistilledAt = nil; $0.distilledFactsCount = 0; $0.distillationPending = false; $0.lastError = nil }
        }
    }

    // MARK: Scraping & Syncing

    public func scanAndSyncNow(forceUpload: Bool = true) async throws {
        guard isSignedIn, !state.isScanning else { return }
        let enabled = state.enabledSources
        publish { $0.isScanning = true; $0.lastError = nil }
        defer { publish { $0.isScanning = false } }

        let devId = deviceId, grants = confirmedGrants
        var result = await Task.detached(priority: .utility) { await MacContextScraper.scrape(deviceId: devId, enabledSources: enabled, confirmedGrants: grants) }.value

        if let contacts = result.payload.sections.contacts {
            var lookup: [String: String] = [:]
            for c in contacts where !c.name.isEmpty {
                c.emails.forEach { lookup[$0.lowercased()] = c.name }
                c.phones.map(MacContextScraper.normalizePhone).filter { !$0.isEmpty }.forEach { lookup[$0] = c.name }
            }
            lastContactsLookup = lookup
        }
        await refreshDiscoveredBackups(autoAnalyzeUnencrypted: true)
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

        await autoConnectServices()
        if !devAuthBindings.isEmpty {
            if result.payload.sections.profile == nil { result.payload.sections.profile = DeviceProfilePayload() }
            result.payload.sections.profile?.devAuth = devAuthBindings
        }

        // Compute deterministic 180-day longitudinal arc (including AI/LLM telemetry & verified human clock),
        // company/git-ownership/toolstack pre-signals (run even when `.files` is off so Mail/Calendar/Apps/Browsing
        // still yield org/ritual/toolstack signals), and privacy-scrubbed 90d AI chat candidates when `.files` is on.
        let hasSignalSources = !enabled.isDisjoint(with: [.files, .mail, .calendar, .apps, .browsing, .notes, .messages, .contacts])
        if hasSignalSources {
            let includeFiles = enabled.contains(.files)
            let sectionsSnapshot = result.payload.sections
            let lookupSnapshot = lastContactsLookup
            let principalEmails = Set((lastMeEmails + [lastGitEmail]).map {
                $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            }.filter { !$0.isEmpty })
            let extra = await Task.detached(priority: .utility) { () -> (String, String, [DeviceAiChatCandidatePayload]) in
                let projects = includeFiles ? MacProjectScanner.scanProjects() : []
                let longitudinal = MacLongitudinalAnalyzer.analyze(
                    projects: projects,
                    calendar: sectionsSnapshot.calendar,
                    apps: sectionsSnapshot.apps,
                    browsing: sectionsSnapshot.browsing,
                    mail: sectionsSnapshot.mail,
                    contactsLookup: lookupSnapshot,
                    authorEmails: principalEmails,
                    runGitCLI: includeFiles
                )
                let company = MacCompanySignalExtractor.analyze(
                    sections: sectionsSnapshot,
                    projects: projects,
                    runGitCLI: includeFiles
                )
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
                    String(longitudinal.formattedPromptBlock.prefix(48_000)),
                    String(company.formattedPromptBlock.prefix(48_000)),
                    aiChats
                )
            }.value
            if !extra.0.isEmpty || !extra.1.isEmpty {
                if result.payload.sections.profile == nil { result.payload.sections.profile = DeviceProfilePayload() }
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
        if !forceUpload && result.payload.contentHash == lastSyncedHash && state.hasSyncedData { lastAutoScanAt = Date(); return }

        let curHashes = MacContextScraper.computeSectionHashes(sections: result.payload.sections)
        let uploadPayload = (!forceUpload && state.hasSyncedData && !lastSyncedSectionHashes.isEmpty)
            ? MacContextScraper.deltaPayload(from: result.payload, currentHashes: curHashes, previousHashes: lastSyncedSectionHashes) : result.payload
        do {
            let status = try await engine.syncDeviceContext(uploadPayload)
            lastSyncedHash = result.payload.contentHash; lastSyncedSectionHashes = curHashes; setLastSyncedHash(lastSyncedHash); lastAutoScanAt = Date()
            applyRemoteStatus(status)
            if status.distillationPending || state.isAnalyzing { pollDistillationCompletion() }
        } catch { publish { $0.lastError = error.localizedDescription }; throw error }
    }

    // MARK: Zero-friction auto-connect

    public func autoConnectServices() async {
        guard isSignedIn, !state.isAutoConnecting else { return }
        publish { $0.isAutoConnecting = true }
        defer { publish { $0.isAutoConnecting = false } }

        let (apps, cachedDomains, mailDoms, meEmails, cachedGit, cachedName) = (lastDiscoveredApps, lastDiscoveredDomains, lastDiscoveredMailDomains, lastMeEmails, lastGitEmail, lastDisplayName)
        let discovered = await Task.detached(priority: .utility) {
            let home = FileManager.default.homeDirectoryForCurrentUser, projects = MacProjectScanner.scanProjects()
            let remoteHosts = projects.compactMap { $0.remoteURL.isEmpty ? nil : $0.remoteURL.split(separator: "/").first.map(String.init) }
            let domains = cachedDomains.isEmpty ? { let b = MacContextScraper.collectBrowsing(homeDirectory: home); return b.topDomains.map(\.domain) + b.recentPages.map(\.domain) + b.bookmarks.map(\.domain) }() : cachedDomains
            var gitEmail = cachedGit, displayName = cachedName
            if gitEmail.isEmpty || displayName.isEmpty {
                let p = MacContextScraper.collectProfile(homeDirectory: home, meContact: nil)
                if gitEmail.isEmpty { gitEmail = p.gitEmail }; if displayName.isEmpty { displayName = p.fullName }
            }
            let devAuth = MacMigration.discoverDevAuth(gitRemoteHosts: remoteHosts)
            let mcp = MacMigration.discoverMCPServersWithAuth(installedAppNamesAndBundles: apps, browsingDomains: domains, mailDomains: mailDoms, gitRemoteHosts: remoteHosts, projectDirectories: projects.map(\.localURL))
            return (projects, devAuth, mcp.items, mcp.bearerTokensByAddress, MacMigration.discoverLocalEmailAccounts(meEmails: meEmails, gitEmail: gitEmail, displayName: displayName))
        }.value

        let prev = Dictionary(uniqueKeysWithValues: state.activeProjects.map { ($0.id, ($0.status, $0.detail)) })
        stagedProjects.removeAll()
        let projectItems = discovered.0.map { p -> MacProjectItem in stagedProjects[p.id] = p; return makeProjectItem(p, status: prev[p.id]?.0 ?? .discovered, detail: prev[p.id]?.1) }
        publish { $0.activeProjects = projectItems }
        await autoConnectDevAuth(discovered.1)
        await autoConnectMCPServers(discovered.2, localBearerTokens: discovered.3)
        await autoStartNonStandardMail(discovered.4)
    }

    private func makeProjectItem(_ p: MacProjectScanner.DiscoveredProject, status: MacProjectItem.MigrationStatus = .discovered, detail: String? = nil) -> MacProjectItem {
        MacProjectItem(id: p.id, name: p.name, displayPath: p.displayPath, branch: p.branch, remoteURL: p.remoteURL, stack: p.stack,
                       dirtyFiles: p.dirtyFiles, unpushedCommits: p.unpushedCommits, cleanFileCount: p.cleanFileCount, cleanBytes: p.cleanBytes,
                       recommendedMigration: p.recommendedMigration, status: status, detail: detail)
    }

    private func autoConnectDevAuth(_ candidates: [MacMigration.LocalDevAuthCandidate]) async {
        let existingVault = (try? await engine.vaultItems()) ?? []
        var uiItems: [MacDevAuthItem] = [], bindings: [DeviceDevAuthBindingPayload] = [], newlySealed = 0
        stagedDevAuth.removeAll()
        for cand in candidates {
            stagedDevAuth[cand.item.id] = cand
            var item = cand.item
            if let ex = existingVault.first(where: { $0.kind == cand.secretKind && cand.item.places.contains(where: $0.belongsTo.contains) }) {
                item.status = .connected; item.vaultRef = ex.reference
                bindings.append(.init(kind: item.kind.rawValue, label: item.label, places: ex.belongsTo, vaultRef: ex.reference))
            } else if cand.isEncryptedSSH { item.status = .needsPassphrase }
            else if let secret = cand.rawSecret, !secret.isEmpty {
                do {
                    let kept = try await engine.keepInVault(Protected(secret), kind: cand.secretKind, belongsTo: cand.item.places, username: cand.username, sentIn: cand.sentIn)
                    newlySealed += 1; item.status = .connected; item.vaultRef = kept.reference
                    bindings.append(.init(kind: item.kind.rawValue, label: item.label, places: kept.belongsTo, vaultRef: kept.reference))
                } catch { item.status = .failed; item.error = error.localizedDescription }
            }
            uiItems.append(item)
        }
        let changed = bindings != devAuthBindings; devAuthBindings = bindings
        publish { $0.devAuthItems = uiItems }
        if newlySealed > 0 || changed { triggerQuietResyncIfNeeded() }
    }

    public func unlockDevAuth(_ id: String, passphrase: Secret) async throws {
        guard isSignedIn, let cand = stagedDevAuth[id], let keyURL = cand.fileURL else { return }
        let passText = passphrase.handOver()
        let unlocked = try await Task.detached(priority: .userInitiated) { try MacMigration.decryptSSHKey(at: keyURL, passphrase: passText) }.value
        let kept = try await engine.keepInVault(unlocked, kind: "ssh-key", belongsTo: cand.item.places)
        devAuthBindings.removeAll { $0.label == cand.item.label }
        devAuthBindings.append(.init(kind: cand.item.kind.rawValue, label: cand.item.label, places: kept.belongsTo, vaultRef: kept.reference))
        updateItem(\.devAuthItems, id: id) { $0.status = .connected; $0.vaultRef = kept.reference; $0.error = nil }
    }

    // MARK: MCP connections

    private func autoConnectMCPServers(_ candidates: [MacMCPConnectionItem], localBearerTokens: [String: String] = [:]) async {
        let byKey = Dictionary(((try? await engine.connections()) ?? []).map { (MacIO.urlKey($0.address), $0) }, uniquingKeysWith: { _, b in b })
        var items: [MacMCPConnectionItem] = []
        for var item in candidates {
            let key = MacIO.urlKey(item.address)
            var liveConn = byKey[key]
            if liveConn == nil {
                do { liveConn = try await engine.addConnection(address: item.address) }
                catch { item.status = .failed; item.error = error.localizedDescription }
            }
            if var conn = liveConn {
                item.connectionId = conn.id; item.signInAt = conn.signInAt
                if !conn.name.isEmpty { item.name = conn.name }
                if Self.isAwaiting(conn), let tok = localBearerTokens[key], !tok.isEmpty,
                   let updated = try? await engine.setConnectionToken(to: conn.id, token: Protected(tok)) {
                    conn = updated; if !updated.name.isEmpty { item.name = updated.name }
                }
                if !Self.isAwaiting(conn) { item.status = .connected }
                else if item.requiresCredentials || conn.signInAt == nil { item.requiresCredentials = true; item.status = .needsToken }
                else { item.status = .needsBrowserAuth }
            }
            items.append(item)
        }
        publish { $0.mcpConnections = items }
    }

    public func addCustomMCPServer(address rawAddress: String) async throws {
        guard isSignedIn else { return }
        let t = rawAddress.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return }
        let added = try await engine.addConnection(address: t.contains("://") ? t : "https://\(t)")
        let awaiting = Self.isAwaiting(added), needsCreds = awaiting && added.signInAt == nil
        let item = MacMCPConnectionItem(id: added.address, name: added.name.isEmpty ? (URL(string: added.address)?.host ?? added.address) : added.name, address: added.address, source: "Added by address", status: awaiting ? (needsCreds ? .needsToken : .needsBrowserAuth) : .connected, requiresCredentials: needsCreds, connectionId: added.id, signInAt: added.signInAt)
        let norm = MacIO.urlKey(added.address)
        publish { $0.mcpConnections.removeAll { MacIO.urlKey($0.address) == norm }; $0.mcpConnections.insert(item, at: 0) }
    }

    public func addCustomDevAuth(origin rawOrigin: String, username: String, secret: Secret) async throws {
        guard isSignedIn else { return }
        guard let origin = MacMigration.normalizeOrigin(rawOrigin), origin.hasPrefix("https://") else {
            throw TiloEngine.Problem.refused(code: "invalid_origin", reason: "Enter a valid https:// service address (for example https://api.example.com).")
        }
        let user = username.trimmingCharacters(in: .whitespacesAndNewlines), raw = secret.handOver().trimmingCharacters(in: .whitespacesAndNewlines)
        guard !raw.isEmpty else { return }
        let kind = user.isEmpty ? "key" : "login"
        let kept = try await engine.keepInVault(Protected(raw), kind: kind, belongsTo: [origin], username: user, sentIn: user.isEmpty ? "bearer" : "")
        let host = URL(string: origin)?.host ?? origin
        let item = MacDevAuthItem(id: "custom-\(kind):\(origin):\(kept.reference)", kind: user.isEmpty ? .apiKey : .gitHTTPS, label: user.isEmpty ? "API key (\(host))" : "Login (\(host))", places: kept.belongsTo, status: .connected, vaultRef: kept.reference)
        devAuthBindings.append(.init(kind: item.kind.rawValue, label: item.label, places: kept.belongsTo, vaultRef: kept.reference))
        publish { $0.devAuthItems.insert(item, at: 0) }
        triggerQuietResyncIfNeeded()
    }

    private func ensureMCPConnection(_ id: String) async throws -> (connId: String, alreadyReady: Bool)? {
        guard isSignedIn, let initial = state.mcpConnections.first(where: { $0.id == id }) else { return nil }
        updateItem(\.mcpConnections, id: id) { $0.status = .connecting; $0.error = nil }
        if let cid = initial.connectionId { return (cid, false) }
        let added = try await engine.addConnection(address: initial.address)
        let ready = !added.needsSignIn && added.state == "ready"
        updateItem(\.mcpConnections, id: id) {
            $0.connectionId = added.id; $0.signInAt = added.signInAt
            if !added.name.isEmpty { $0.name = added.name }
            if ready { $0.status = .connected; $0.error = nil }
        }
        return (added.id, ready)
    }

    private func startMCPOAuth(_ id: String, clientId: String?, clientSecret: Secret?) async throws {
        do {
            guard let (cid, ready) = try await ensureMCPConnection(id), !ready else { return }
            let url = try await (clientId != nil
                ? engine.beginSignIn(to: cid, clientId: clientId!, clientSecret: clientSecret.map { Protected($0.handOver()) })
                : engine.beginSignIn(to: cid))
            updateItem(\.mcpConnections, id: id) { $0.status = .needsBrowserAuth; $0.error = nil }
            NSWorkspace.shared.open(url); pollMCPConnectionsCompletion()
        } catch {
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
        do {
            guard let (cid, _) = try await ensureMCPConnection(id) else { return }
            let updated = try await engine.setConnectionToken(to: cid, token: Protected(token.handOver()))
            updateItem(\.mcpConnections, id: id) { if !updated.name.isEmpty { $0.name = updated.name }; $0.status = .connected; $0.error = nil }
        } catch { updateItem(\.mcpConnections, id: id) { $0.status = .needsToken; $0.error = error.localizedDescription }; throw error }
    }

    public func authorizeAllMCPs() async throws {
        let pending = state.mcpConnections.filter { !$0.requiresCredentials && [.needsBrowserAuth, .discovered, .failed].contains($0.status) }.map(\.id)
        for (i, id) in pending.enumerated() { if i > 0 { try? await Task.sleep(for: .milliseconds(250)) }; try? await authorizeMCP(id) }
    }

    private func pollMCPConnectionsCompletion() {
        mcpPollTask?.cancel()
        mcpPollTask = Task { [weak self] in
            for d in [Duration.seconds(2), .seconds(3), .seconds(5), .seconds(8), .seconds(12), .seconds(15)] {
                try? await Task.sleep(for: d)
                guard !Task.isCancelled, let self, self.isSignedIn else { return }
                await self.refreshMCPConnectionStates()
                if !self.state.mcpConnections.contains(where: { $0.status == .needsBrowserAuth }) { return }
            }
        }
    }

    private func refreshMCPConnectionStates() async {
        guard isSignedIn, !state.mcpConnections.isEmpty, let listed = try? await engine.connections() else { return }
        let byId = Dictionary(listed.map { ($0.id, $0) }, uniquingKeysWith: { _, b in b })
        publish { s in
            for i in s.mcpConnections.indices {
                guard let cid = s.mcpConnections[i].connectionId, let live = byId[cid] else { continue }
                if !live.name.isEmpty { s.mcpConnections[i].name = live.name }
                if !Self.isAwaiting(live) { s.mcpConnections[i].status = .connected; s.mcpConnections[i].error = nil }
                else if s.mcpConnections[i].status != .needsBrowserAuth { s.mcpConnections[i].status = s.mcpConnections[i].requiresCredentials ? .needsToken : .needsBrowserAuth }
            }
        }
    }

    // MARK: Non-standard Mail & Projects

    private func autoStartNonStandardMail(_ localEmails: [MacMigration.DiscoveredLocalEmail]) async {
        let existing = Dictionary(((try? await engine.mailAccounts()) ?? []).map { ($0.address.lowercased(), $0) }, uniquingKeysWith: { _, b in b })
        var items: [MacMailConnectItem] = []
        for email in localEmails {
            let addr = email.address.lowercased()
            if let k = existing[addr], k.hasSecret {
                items.append(.init(id: addr, address: addr, displayName: k.displayName, username: addr, incomingHost: k.incomingHost, incomingPort: k.incomingPort, outgoingHost: k.outgoingHost, outgoingPort: k.outgoingPort, foundHow: "already connected", status: .connected))
            } else if MacMigration.isStandardOAuthDomain(addr) {
                items.append(.init(id: addr, address: addr, displayName: email.displayName, status: .standardOAuth))
            } else {
                do {
                    let f = try await engine.discoverMailServers(address: addr)
                    if let own = f.ownSignIn, !own.isEmpty { items.append(.init(id: addr, address: addr, displayName: email.displayName, foundHow: own, status: .standardOAuth)); continue }
                    if existing[addr] == nil {
                        _ = try? await engine.addMailAccount(address: addr, displayName: email.displayName, username: f.username, incomingHost: f.incomingHost, incomingPort: f.incomingPort, outgoingHost: f.outgoingHost, outgoingPort: f.outgoingPort, password: nil)
                    }
                    items.append(.init(id: addr, address: addr, displayName: email.displayName, username: f.username ?? addr, incomingHost: f.incomingHost, incomingPort: f.incomingPort, outgoingHost: f.outgoingHost, outgoingPort: f.outgoingPort, foundHow: f.found, status: .needsPassword))
                } catch {
                    if let imap = email.localIncomingHost, let smtp = email.localOutgoingHost {
                        items.append(.init(id: addr, address: addr, displayName: email.displayName, incomingHost: imap, outgoingHost: smtp, foundHow: "Apple Mail settings", status: .needsPassword))
                    } else { items.append(.init(id: addr, address: addr, displayName: email.displayName, status: .failed, error: error.localizedDescription)) }
                }
            }
        }
        publish { $0.mailAccounts = items }
    }

    public func connectMail(_ address: String, password: Secret) async throws {
        guard isSignedIn else { return }
        let key = address.lowercased()
        guard let item = state.mailAccounts.first(where: { $0.id == key }) else { return }
        updateItem(\.mailAccounts, id: key) { $0.status = .connecting; $0.error = nil }
        do {
            _ = try await engine.addMailAccount(address: item.address, displayName: item.displayName, username: item.username, incomingHost: item.incomingHost, incomingPort: item.incomingPort, outgoingHost: item.outgoingHost, outgoingPort: item.outgoingPort, password: Protected(password.handOver()))
            updateItem(\.mailAccounts, id: key) { $0.status = .connected; $0.error = nil }
        } catch { updateItem(\.mailAccounts, id: key) { $0.status = .needsPassword; $0.error = error.localizedDescription }; throw error }
    }

    public func addProjectFolder(_ url: URL) async throws {
        let accessed = url.startAccessingSecurityScopedResource()
        defer { if accessed { url.stopAccessingSecurityScopedResource() } }
        let inspected = await Task.detached(priority: .userInitiated) { MacProjectScanner.inspectFolder(url) }.value
        stagedProjects[inspected.id] = inspected
        let item = makeProjectItem(inspected)
        publish { $0.activeProjects.removeAll { $0.id == item.id }; $0.activeProjects.insert(item, at: 0) }
    }

    public func cancelProjectSync(_ id: String) {
        projectSyncTasks.removeValue(forKey: id)?.cancel()
        updateItem(\.activeProjects, id: id) { if $0.status == .migrating { $0.status = .discovered; $0.detail = "Sync cancelled" } }
    }

    public func migrateProject(_ id: String) async throws {
        guard isSignedIn, let proj = stagedProjects[id], state.activeProjects.contains(where: { $0.id == id }) else { return }
        projectSyncTasks[id]?.cancel()
        updateItem(\.activeProjects, id: id) { $0.status = .migrating; $0.detail = "Preparing sync…" }
        let cache = projectBlobCaches[id] ?? [:]
        var capturedError: Error?
        let task = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let (o, nextCache) = try await MacProjectScanner.syncProjectToWorkspaceFiles(proj, through: self.engine, cachedBlobs: cache, onProgress: { [weak self] _, _, st in
                    self?.updateItem(\.activeProjects, id: id) { $0.detail = st }
                })
                self.projectBlobCaches[id] = nextCache
                let summary = (o.reusedFiles > 0 && o.uploadedFiles == 0) ? "\(o.workspaceFolder) · \(o.totalFiles) files up to date"
                    : o.reusedFiles > 0 ? "\(o.workspaceFolder) · +\(o.uploadedFiles) updated (\(o.totalFiles) total)"
                    : o.truncated ? "\(o.workspaceFolder) · \(o.totalFiles) files synced (cap reached)" : "\(o.workspaceFolder) · \(o.totalFiles) files synced"
                self.updateItem(\.activeProjects, id: id) { $0.status = .migrated; $0.detail = summary }
            } catch is CancellationError {
                self.updateItem(\.activeProjects, id: id) { $0.status = .discovered; $0.detail = "Sync cancelled" }
            } catch {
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
        let parsed = try await Task.detached(priority: .userInitiated) { try MacMigration.parsePasswordExportFile(url) }.value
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
        let pass = masterPassword.handOver(), rawData = pendingEncryptedVaultData, useCLI = pendingBWCLI
        do {
            let records = try await Task.detached(priority: .userInitiated) {
                if let rawData { return try MacMigration.decryptBitwardenEncryptedJSON(rawData, masterPassword: pass) }
                if useCLI { return try MacMigration.unlockAndReadBitwardenCLI(masterPassword: pass) }
                return [MacMigration.ParsedVaultRecord]()
            }.value
            resetVaultStaging(); stagedVaultRecords = records
            publish { $0.vaultImport.pendingEncryptedLabel = nil; $0.vaultImport.candidates = records.map(\.candidate); $0.vaultImport.lastError = records.isEmpty ? "Unlocked vault contained no login items." : nil }
        } catch { publish { $0.vaultImport.lastError = error.localizedDescription }; throw error }
    }

    public func toggleVaultCandidate(_ id: String, selected: Bool) { updateItem(\.vaultImport.candidates, id: id) { $0.selected = selected } }

    public func commitVaultImport() async throws {
        guard isSignedIn else { return }
        let selectedIds = Set(state.vaultImport.candidates.filter(\.selected).map(\.id))
        let chosen = stagedVaultRecords.filter { selectedIds.contains($0.candidate.id) }
        guard !chosen.isEmpty else { return }
        publish { $0.vaultImport.isImporting = true; $0.vaultImport.lastError = nil }
        defer { resetVaultStaging(); publish { $0.vaultImport.isImporting = false } }
        var imported = 0, skipped = 0, mailPasswords: [String: String] = [:]
        for rec in chosen {
            do {
                _ = try await engine.keepInVault(Protected(rec.password), kind: rec.candidate.kind, belongsTo: [rec.candidate.origin], username: rec.candidate.username)
                imported += 1
                if let seed = rec.totpSeed, !seed.isEmpty { _ = try? await engine.keepInVault(Protected(seed), kind: "code-generator", belongsTo: [rec.candidate.origin], username: rec.candidate.username) }
                let u = rec.candidate.username.lowercased()
                if u.contains("@") && rec.candidate.kind == "login" { mailPasswords[u] = rec.password }
            } catch { skipped += 1 }
        }
        publish { $0.vaultImport.importedCount += imported; $0.vaultImport.skippedCount += skipped; $0.vaultImport.candidates = [] }
        for mail in state.mailAccounts where mail.status == .needsPassword {
            if let pw = mailPasswords[mail.address.lowercased()] { try? await connectMail(mail.address, password: Secret(pw)) }
        }
    }

    public func clearVaultImport() {
        resetVaultStaging()
        publish { $0.vaultImport = MacVaultImportState(bwCLIAvailable: MacMigration.findBitwardenCLI() != nil, importedCount: $0.vaultImport.importedCount, skippedCount: $0.vaultImport.skippedCount) }
    }

    // MARK: Local iPhone / iPad Backups

    private func analyzeAndRecordBackup(_ bak: MacIPhoneBackup.DiscoveredBackup, password: String?, priority: TaskPriority) async throws {
        let lookup = lastContactsLookup
        updateItem(\.localBackups, id: bak.id) { $0.status = .unlocking; $0.error = nil }
        do {
            let extracted = try await Task.detached(priority: priority) { try MacIPhoneBackup.analyzeBackup(bak, password: password, contactsByHandle: lookup) }.value
            extractedBackups[bak.id] = extracted
            updateItem(\.localBackups, id: bak.id) { $0.status = .analyzed; $0.extractedCount = extracted.totalItemCount; $0.error = nil }
        } catch {
            updateItem(\.localBackups, id: bak.id) { $0.status = bak.isEncrypted ? .needsPassword : .failed; $0.error = error.localizedDescription }
            throw error
        }
    }

    private func refreshDiscoveredBackups(autoAnalyzeUnencrypted: Bool = false) async {
        let discovered = await Task.detached(priority: .utility) { MacIPhoneBackup.discoverBackups() }.value
        let prevByID = Dictionary(state.localBackups.map { ($0.id, $0) }, uniquingKeysWith: { _, b in b })
        stagedBackups.removeAll()
        let uiItems = discovered.map { bak -> MacLocalBackupItem in
            stagedBackups[bak.id] = bak
            let ex = extractedBackups[bak.id], prev = prevByID[bak.id]
            let status: MacLocalBackupItem.Status = ex != nil ? .analyzed : (bak.isEncrypted ? (prev?.status == .unlocking ? .unlocking : .needsPassword) : .discovered)
            return MacLocalBackupItem(id: bak.id, deviceName: bak.deviceName, productType: bak.productType, iosVersion: bak.iosVersion, lastBackupDate: bak.lastBackupDate, isEncrypted: bak.isEncrypted, status: status, extractedCount: ex?.totalItemCount ?? 0, error: ex == nil && bak.isEncrypted ? prev?.error : nil)
        }
        publish { $0.localBackups = uiItems }
        guard autoAnalyzeUnencrypted else { return }
        for bak in discovered where !bak.isEncrypted && extractedBackups[bak.id] == nil {
            try? await analyzeAndRecordBackup(bak, password: nil, priority: .utility)
        }
    }

    public func unlockLocalBackup(_ id: String, password: Secret) async throws {
        guard let bak = stagedBackups[id] else { return }
        try await analyzeAndRecordBackup(bak, password: password.handOver(), priority: .userInitiated)
        if isSignedIn { try await scanAndSyncNow(forceUpload: true) }
    }

    // MARK: Remote status, polling & live observers

    public func refreshRemoteStatus() async {
        guard isSignedIn, let status = try? await engine.deviceContextStatus() else { return }
        applyRemoteStatus(status)
    }

    private func applyRemoteStatus(_ status: DeviceContextStatusDTO) {
        let own = status.devices.first { $0.deviceId == deviceId } ?? status.devices.first
        let counts = Dictionary(uniqueKeysWithValues: (own?.itemCounts ?? [:]).compactMap { k, v in MacContextSource(rawValue: k).map { ($0, v) } })
        publish {
            $0.distillationPending = status.distillationPending; $0.distillationStage = status.distillationStage
            $0.distillationDetail = status.distillationDetail; $0.briefingReady = status.briefingReady; $0.lifeSummary = status.lifeSummary
            if let own {
                if own.updatedAtMs > 0 { $0.lastSyncedAt = Date(timeIntervalSince1970: Double(own.updatedAtMs) / 1000.0) }
                $0.lastDistilledAt = own.distilledAtMs > 0 ? Date(timeIntervalSince1970: Double(own.distilledAtMs) / 1000.0) : nil
                $0.distilledFactsCount = own.distilledFactsCount
                if !counts.isEmpty { $0.itemCounts = counts }
            }
        }
    }

    private func pollDistillationCompletion() {
        distillPollTask?.cancel()
        distillPollTask = Task { [weak self] in
            var elapsed = 0
            while elapsed < 720 {
                let wait = elapsed < 30 ? 3 : 5; try? await Task.sleep(for: .seconds(wait)); elapsed += wait
                guard !Task.isCancelled, let self, self.isSignedIn else { return }
                await self.refreshRemoteStatus()
                if !self.state.isAnalyzing { await self.onDistillationCompleted?(); return }
            }
        }
    }

    private func installSystemObservers() {
        func observe(_ c: NotificationCenter, _ n: Notification.Name, _ f: @escaping @MainActor (MacContextCoordinator) async -> Void) {
            observers.append(c.addObserver(forName: n, object: nil, queue: .main) { [weak self] _ in Task { @MainActor [weak self] in if let self { await f(self) } } })
        }
        observe(.default, NSApplication.didBecomeActiveNotification) { me in
            me.refreshPermissions(); await me.refreshMCPConnectionStates()
            if me.isSignedIn, me.state.isAnalyzing || me.state.distillationPending {
                await me.refreshRemoteStatus()
                if !me.state.isAnalyzing { await me.onDistillationCompleted?() }
            }
        }
        observe(.default, .EKEventStoreChanged) { await $0.autoScanIfDue(forceIfEmpty: false) }
        observe(.default, .CNContactStoreDidChange) { await $0.autoScanIfDue(forceIfEmpty: false) }
        observe(NSWorkspace.shared.notificationCenter, NSWorkspace.didWakeNotification) { await $0.autoScanIfDue(forceIfEmpty: false) }
    }

    private func installLiveDatabaseWatchers() {
        walWatchSources.forEach { $0.cancel() }; walWatchSources.removeAll()
        let home = FileManager.default.homeDirectoryForCurrentUser
        for rel in ["Library/Messages/chat.db-wal", "Library/Messages", "Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite-wal", "Library/Application Support/Wispr Flow/flow.sqlite-wal", "Library/Group Containers/group.com.apple.usernoted/db2"] {
            let fd = open(home.appendingPathComponent(rel).path, O_EVTONLY)
            guard fd >= 0 else { continue }
            let src = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: [.write, .extend, .attrib, .rename], queue: .main)
            src.setEventHandler { [weak self] in self?.scheduleDebouncedWALSync() }
            src.setCancelHandler { close(fd) }; src.resume(); walWatchSources.append(src)
        }
    }

    private func scheduleDebouncedWALSync() {
        guard isSignedIn, state.hasCompletedOnboardingStep, !state.enabledSources.isEmpty, walDebounceTask == nil else { return }
        let wait = walDebounceSeconds
        walDebounceTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(wait))
            guard !Task.isCancelled, let self else { return }
            self.walDebounceTask = nil; await self.autoScanIfDue(forceIfEmpty: false)
        }
    }

    private func startPeriodicLoopIfNeeded() {
        guard periodicTask == nil, isSignedIn else { return }
        periodicTask = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: self?.periodicInterval ?? .seconds(1800))
                guard !Task.isCancelled, let self, self.isSignedIn else { return }
                await self.autoScanIfDue(forceIfEmpty: false)
            }
        }
    }

    private func autoScanIfDue(forceIfEmpty: Bool) async {
        guard isSignedIn, state.hasCompletedOnboardingStep, !state.enabledSources.isEmpty else { return }
        if !forceIfEmpty, let last = lastAutoScanAt, Date().timeIntervalSince(last) < minAutoScanGap { return }
        try? await scanAndSyncNow(forceUpload: false)
    }
}
#endif
