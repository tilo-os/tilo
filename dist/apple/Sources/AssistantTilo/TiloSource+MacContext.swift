import AssistantCore
import Foundation
#if os(macOS)
import AssistantMacContext

extension TiloSource {
    public nonisolated func macContext() -> AsyncStream<MacContextState> {
        AsyncStream { continuation in
            let task = Task { @MainActor [weak self] in
                guard let coordinator = self?.macContextCoordinator else {
                    continuation.yield(.unsupported); continuation.finish(); return
                }
                for await state in coordinator.stream() { continuation.yield(state) }
                continuation.finish()
            }
            continuation.onTermination = { _ in task.cancel() }
        }
    }

    private func runMac(surveyAfter: Bool = false, _ body: @MainActor (MacContextCoordinator) async throws -> Void) async throws {
        guard let c = macContextCoordinator else { return }
        try await taken { try await body(c) }
        if surveyAfter { await survey(.server) }
    }

    public func refreshMacContextPermissions() async { macContextCoordinator?.refreshPermissions() }
    public func refreshMacContextStatus() async { await macContextCoordinator?.refreshRemoteStatus() }
    public func requestMacContextPermission(_ kind: MacContextPermissionKind) async { await macContextCoordinator?.requestPermission(kind) }
    public func openMacContextSettings(_ kind: MacContextPermissionKind) async { macContextCoordinator?.openSettings(kind) }
    public func completeMacContextOnboarding() async { await macContextCoordinator?.completeOnboardingStep() }
    public func cancelMacProjectSync(_ id: String) async { macContextCoordinator?.cancelProjectSync(id) }
    public func startMacVaultCLIImport() async { macContextCoordinator?.startBitwardenCLIImport() }
    public func toggleMacVaultCandidate(_ id: String, selected: Bool) async { macContextCoordinator?.toggleVaultCandidate(id, selected: selected) }
    public func clearMacVaultImport() async { macContextCoordinator?.clearVaultImport() }
    public func addMacProjectFolder(_ url: URL) async throws { try await macContextCoordinator?.addProjectFolder(url) }

    public func setMacContextSource(_ source: MacContextSource, enabled: Bool) async throws { try await runMac { try await $0.setSource(source, enabled: enabled) } }
    public func scanMacContextNow() async throws { try await runMac(surveyAfter: true) { try await $0.scanAndSyncNow(forceUpload: true) } }
    public func approveMacLearning(_ review: MacLearningReview) async { await macContextCoordinator?.approveLearning(review) }
    public func cancelMacLearning(_ review: MacLearningReview) { macContextCoordinator?.cancelLearning(review) }
    public func retryMacReview(_ attempt: MacReviewRetry) async throws { try await runMac { try await $0.retryReview(attempt) } }
    public func clearMacContext(source: MacContextSource?) async throws { try await runMac { try await $0.clear(source: source) } }
    public func autoConnectMacServices() async throws { try await runMac(surveyAfter: true) { await $0.autoConnectServices() } }
    public func authorizeMacMCP(_ id: String) async throws { try await runMac { try await $0.authorizeMCP(id) } }
    public func connectMacMCPWithToken(_ id: String, token: Secret) async throws { try await runMac(surveyAfter: true) { try await $0.connectMCPWithToken(id, token: token) } }
    public func authorizeMacMCP(_ id: String, clientId: String, clientSecret: Secret?) async throws { try await runMac { try await $0.authorizeMCP(id, clientId: clientId, clientSecret: clientSecret) } }
    public func authorizeAllMacMCPs() async throws { try await runMac { try await $0.authorizeAllMCPs() } }
    public func addCustomMacMCP(address: String) async throws { try await runMac(surveyAfter: true) { try await $0.addCustomMCPServer(address: address) } }
    public func addCustomMacDevAuth(origin: String, username: String, secret: Secret) async throws { try await runMac(surveyAfter: true) { try await $0.addCustomDevAuth(origin: origin, username: username, secret: secret) } }
    public func unlockMacDevAuth(_ id: String, passphrase: Secret) async throws { try await runMac { try await $0.unlockDevAuth(id, passphrase: passphrase) } }
    public func connectMacMail(_ address: String, password: Secret) async throws { try await runMac { try await $0.connectMail(address, password: password) } }
    public func migrateMacProject(_ id: String) async throws { try await runMac { try await $0.migrateProject(id) } }
    public func loadMacVaultExportFile(_ url: URL) async throws { try await runMac { try await $0.loadVaultExportFile(url) } }
    public func unlockMacVaultImport(masterPassword: Secret) async throws { try await runMac { try await $0.unlockVaultImport(masterPassword: masterPassword) } }
    public func commitMacVaultImport() async throws { try await runMac { try await $0.commitVaultImport() } }
    public func unlockLocalDeviceBackup(_ id: String, password: Secret) async throws { try await runMac(surveyAfter: true) { try await $0.unlockLocalBackup(id, password: password) } }
}
#endif
