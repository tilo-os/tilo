import AssistantCore
import Foundation

extension AssistantModel {
    private func perform(_ op: @escaping @MainActor () async throws -> Void) { Task { await self.call(op) } }
    private func fire(_ op: @escaping @MainActor () async -> Void) { Task { await op() } }
    private func callValue<T>(_ op: () async throws -> T) async -> T? { var r: T?; return await call { r = try await op() } ? r : nil }

    public func saw(_ item: Item.ID, in chat: Chat) { let s = source; Task { await s.seen(item, in: chat) } }
    public func press(_ offer: Offer.ID, of item: Item.ID, in chat: Chat) { perform { try await self.source.take(offer, of: item, in: chat) } }
    public var needsWayIn: Bool { joinStops && reach == .unreachable }
    public var onePressSetup: Setup? {
        guard person != nil, reach == .reachable else { return nil }
        return switch setup { case .noAssistant, .needsProvider, .needsModel: setup; case .unknown, .ready: keyStep != nil ? setup : nil; default: nil }
    }
    func retryConnection() { tryAgain(whereItStopped: joinApproved != nil) }

    public func tryAgain(whereItStopped itStopped: Bool = false) { guard reach == .unreachable else { return }; fire { if itStopped { await self.source.goOn() } else { await self.source.startOver() } } }
    public func mend() {
        guard let setup = onePressSetup else { return }; open(.main)
        switch setup { case .noAssistant: makeAssistant(); case .needsProvider, .needsModel: if keyStep == nil { loadModels() }; default: break }
    }
    public func dismissProblem() { problem = nil }; public func showProblem(_ message: String) { problem = message }
    public func isNotTakenUp(_ chat: Chat) -> Bool { notTakenUp.contains(chat) && waitsForTurn(chat) }
    nonisolated static func isOwnMessage(_ item: Item) -> Bool { if case .message(let m) = item.content { m.author == .person } else { false } }
    func waitsForTurn(_ chat: Chat) -> Bool { let held = conversation(chat); return !held.isAnswering && held.items.last.map { failedSends[$0.id] == nil && Self.isOwnMessage($0) } == true }
    func awaitTurn(in chat: Chat) {
        turnBegan(in: chat); let patience = takeUpPatience
        takeUpWaits[chat] = Task { [weak self] in
            try? await Task.sleep(for: patience); guard !Task.isCancelled, let self else { return }
            self.takeUpWaits[chat] = nil; if self.waitsForTurn(chat) { self.notTakenUp.insert(chat) }
        }
    }
    func turnBegan(in chat: Chat) { takeUpWaits[chat]?.cancel(); takeUpWaits[chat] = nil; notTakenUp.remove(chat) }

    public func repliesStandOpen(_ line: Item.ID) -> Bool { openReplies[line] != nil || readingReplies?.line == line }
    public func toggleReplies(of task: AssistantTask.ID, under line: Item.ID, in chat: Chat) {
        if openReplies[line] != nil { openReplies[line] = nil; if readingReplies?.line == line { readingReplies = nil }; return }
        if readingReplies?.line == line { readingReplies = nil; return }
        if chat != .main { readingReplies = Replies(line: line, task: task, chat: chat, items: nil) }
        Task {
            guard let found = await self.callValue({ try await self.source.replies(of: task, in: chat) }) else { if self.readingReplies?.line == line { self.readingReplies = nil }; return }
            self.openReplies[line] = found; if self.readingReplies?.line == line { self.readingReplies?.items = found }
        }
    }

    public func stopReadingReplies() { readingReplies = nil }
    public func stopAnswering(in chat: Chat) { perform { try await self.source.stopAnswering(in: chat) } }
    public func stopSharing(_ thing: LiveThing.ID) { perform { try await self.source.stopSharing(thing) } }
    public func answer(_ question: Question.ID, with choice: Choice.ID) { perform { try await self.source.answer(question, with: choice) } }
    public func keep(_ secret: Secret, for request: SecretRequest.ID) async -> Bool { await call { try await self.source.keep(secret, for: request) } }
    public func fetchSecret(for request: SecretRequest.ID) { perform { try await self.source.fetchSecret(for: request) } }
    public func decline(_ offer: ConnectionOffer.ID) { perform { try await self.source.decline(offer) } }
    public func authenticate(_ offer: ConnectionOffer.ID, returnTo: String = "") async -> URL? { (await callValue { returnTo.isEmpty ? try await self.source.authenticate(offer) : try await self.source.authenticate(offer, returnTo: returnTo) }) ?? nil }
    @discardableResult public func signedIn(_ offer: ConnectionOffer.ID, at returned: URL) async -> Bool { await call { try await self.source.signedIn(offer, at: returned) } }
    public func file(of attachment: Attachment.ID) async -> URL? { await callValue { try await self.source.file(of: attachment) } }

    public func refreshMacContextPermissions() { fire { await self.source.refreshMacContextPermissions() } }
    public func refreshMacContextStatus() { fire { await self.source.refreshMacContextStatus() } }
    public func requestMacContextPermission(_ kind: MacContextPermissionKind) { fire { await self.source.requestMacContextPermission(kind) } }
    public func openMacContextSettings(_ kind: MacContextPermissionKind) { fire { await self.source.openMacContextSettings(kind) } }
    public func setMacContextSource(_ source: MacContextSource, enabled: Bool) { perform { try await self.source.setMacContextSource(source, enabled: enabled) } }
    public func scanMacContextNow() { perform { try await self.source.scanMacContextNow() } }
    func retryMacReview(_ attempt: MacReviewRetry) {
        guard !retryingMacReview, MacAnalysis.stopped(macContext), macContext.reviewRetry == attempt else { return }
        retryingMacReview = true
        perform {
            defer { self.retryingMacReview = false }
            guard self.macContext.reviewRetry == attempt else { return }
            try await self.source.retryMacReview(attempt)
        }
    }
    public func scanMacContextAndContinue() { scanMacContextNow() }
    public func completeMacContextOnboarding() { setupBackStep = nil; fire { await self.source.completeMacContextOnboarding() } }
    public func clearMacContext(source: MacContextSource?) { perform { try await self.source.clearMacContext(source: source) } }
    public func autoConnectMacServices() { perform { try await self.source.autoConnectMacServices() } }
    public func authorizeMacMCP(_ id: String) { perform { try await self.source.authorizeMacMCP(id) } }
    public func connectMacMCPWithToken(_ id: String, token: Secret) async -> Bool { await call { try await self.source.connectMacMCPWithToken(id, token: token) } }
    public func authorizeMacMCP(_ id: String, clientId: String, clientSecret: Secret?) async -> Bool { await call { try await self.source.authorizeMacMCP(id, clientId: clientId, clientSecret: clientSecret) } }
    public func authorizeAllMacMCPs() { perform { try await self.source.authorizeAllMacMCPs() } }
    public func addCustomMacMCP(address: String) async -> Bool { await call { try await self.source.addCustomMacMCP(address: address) } }
    public func addCustomMacDevAuth(origin: String, username: String, secret: Secret) async -> Bool { await call { try await self.source.addCustomMacDevAuth(origin: origin, username: username, secret: secret) } }
    public func unlockMacDevAuth(_ id: String, passphrase: Secret) async -> Bool { await call { try await self.source.unlockMacDevAuth(id, passphrase: passphrase) } }
    public func connectMacMail(_ address: String, password: Secret) async -> Bool {
        // The account row owns the connection result. A second banner would repeat it.
        do {
            try await source.connectMacMail(address, password: password)
            return !Task.isCancelled
        } catch { return false }
    }
    public func migrateMacProject(_ id: String) { perform { try await self.source.migrateMacProject(id) } }
    public func cancelMacProjectSync(_ id: String) { fire { await self.source.cancelMacProjectSync(id) } }
    public func addMacProjectFolder(_ url: URL) { perform { try await self.source.addMacProjectFolder(url) } }
    public func loadMacVaultExportFile(_ url: URL) { perform { try await self.source.loadMacVaultExportFile(url) } }
    public func unlockMacVaultImport(masterPassword: Secret) async -> Bool { await call { try await self.source.unlockMacVaultImport(masterPassword: masterPassword) } }
    public func startMacVaultCLIImport() { fire { await self.source.startMacVaultCLIImport() } }
    public func toggleMacVaultCandidate(_ id: String, selected: Bool) { fire { await self.source.toggleMacVaultCandidate(id, selected: selected) } }
    public func commitMacVaultImport() { perform { try await self.source.commitMacVaultImport() } }
    public func unlockLocalDeviceBackup(_ id: String, password: Secret) async -> Bool { await call { try await self.source.unlockLocalDeviceBackup(id, password: password) } }
    public func clearMacVaultImport() { fire { await self.source.clearMacVaultImport() } }

    public func startSubAgent(job: String) { perform { try await self.source.startSubAgent(job: job) } }
    public func stop(_ subAgent: SubAgent.ID) { perform { try await self.source.stop(subAgent) } }
    public func addTask(_ title: String) { perform { try await self.source.addTask(title) } }
    public func readTaskDetail(_ id: AssistantTask.ID) async -> TaskDetail? { await callValue { try await self.source.readTaskDetail(id) } }
    @discardableResult public func setTaskStatus(_ id: AssistantTask.ID, status: String) async -> Bool { await call { try await self.source.setTaskStatus(id, status: status) } }
    @discardableResult public func commentOnTask(_ id: AssistantTask.ID, text: String) async -> Bool { await call { try await self.source.commentOnTask(id, text: text) } }
    @discardableResult public func setDayZone(_ zone: String) async -> Bool { await call { try await self.source.setDayZone(zone) } }
    @discardableResult public func setDayHours(workdays: UInt8, starts: Int?, ends: Int?) async -> Bool { await call { try await self.source.setDayHours(workdays: workdays, starts: starts, ends: ends) } }
    @discardableResult public func addDayWindow(kind: String, label: String, startMinute: Int, endMinute: Int, weekdays: UInt8) async -> Bool { await call { try await self.source.addDayWindow(kind: kind, label: label, startMinute: startMinute, endMinute: endMinute, weekdays: weekdays) } }
    @discardableResult public func removeDayWindow(kind: String, id: String) async -> Bool { await call { try await self.source.removeDayWindow(kind: kind, id: id) } }

    public func isProposalSelected(_ id: ProposedTask.ID) -> Bool { selectedProposals.contains(id) }
    public func toggleProposal(_ id: ProposedTask.ID) { if selectedProposals.remove(id) == nil { selectedProposals.insert(id) } }
    public var selectedProposalCount: Int { proposals.filter { selectedProposals.contains($0.id) }.count }
    public func startSelectedProposals() {
        let chosen = proposals.filter { selectedProposals.contains($0.id) }.map(\.id); guard !chosen.isEmpty, !isStartingProposals else { return }
        isStartingProposals = true; Task { defer { self.isStartingProposals = false }; _ = await self.call { try await self.source.acceptProposals(chosen) } }
    }
    public func declineProposal(_ id: ProposedTask.ID) { selectedProposals.remove(id); perform { try await self.source.declineProposal(id) } }
    public func proposeTasksForToday() { guard !isRequestingProposals else { return }; isRequestingProposals = true; Task { defer { self.isRequestingProposals = false }; _ = await self.call { try await self.source.requestProposalsNow() } } }
    public func setOn(_ on: Bool, for automation: Automation.ID) { perform { try await self.source.setOn(on, for: automation) } }
    public func setAssistantOn(_ on: Bool) { perform { try await self.source.setAssistantOn(on) } }
    public func loadModels() {
        modelLoad?.cancel()
        // A previous visit is not confirmation of the current Request assignment.
        for index in models.indices where models[index].isRequestModel { models[index].isRequestModel = false }
        let owner = person
        modelLoad = Task {
            guard let pair = await self.callValue({
                let choices = try await self.source.models()
                try Task.checkCancellation()
                return (choices, try await self.source.providers())
            }), self.person == owner else { return }
            self.models = pair.0; self.providers = pair.1; self.keepSnapshot()
        }
    }
    public var keyWays: [KeyWay] { let linked = providers.filter(\.isLinked); return linked.isEmpty ? [] : linked.map(KeyWay.anotherKey) + (providers.contains { !$0.isLinked } ? [.anotherProvider] : []) }
    public func take(_ way: KeyWay) {
        let picked: ProviderChoice.ID? = switch way { case .anotherKey(let p): providers.first { $0.id == p.id }?.id; case .anotherProvider: providers.first { !$0.isLinked }?.id }
        if let picked { keyStep = KeyStep(providers: providers, picked: picked); open(.main) }
    }
    public func putAwayKeyStep() { keyStep = nil }

    private func failedByKey(in chat: Chat) -> (item: Item.ID, fault: Message.KeyFault)? {
        guard let newest = conversation(chat).items.last(where: { !Self.isOwnMessage($0) }), case .message(let m) = newest.content, m.author == .assistant, let fault = m.keyFault else { return nil }
        return (newest.id, fault)
    }
    public func replyWay(in chat: Chat) -> ReplyWay? {
        guard chat == .main, keyStep == nil, setup == .ready || setup == .unknown, let f = failedByKey(in: chat), !mended.contains(f.item) else { return nil }
        return switch f.fault {
        case .key(let id, let name): ReplyWay(item: f.item, way: .anotherKey(providers.first { $0.id == id } ?? ProviderChoice(id: id, name: name, isLinked: true)))
        case .noProvider: ReplyWay(item: f.item, way: .anotherProvider)
        }
    }
    public func take(_ offered: ReplyWay) {
        Task {
            guard let listed = await self.callValue({ try await self.source.providers() }) else { return }; self.providers = listed
            let asked: ProviderChoice.ID? = if case .anotherKey(let p) = offered.way { p.id } else { nil }
            guard let picked = listed.first(where: { $0.id == asked })?.id ?? listed.first(where: { !$0.isLinked })?.id ?? listed.first?.id else { return }
            self.keyStep = KeyStep(providers: listed, picked: picked); self.open(.main)
        }
    }

    public func choose(_ model: ModelChoice.ID) { choose(model, for: ModelRole.mainThread.workKinds) }
    public func choose(_ model: ModelChoice.ID, for role: ModelRole) { let name = models.first { $0.id == model }?.name; Task { if await self.chooseModel(model, for: role.workKinds), role == .subAgentTask { self.subAgentModel = name } } }
    public func choose(_ model: ModelChoice.ID, for work: [WorkKind]) { Task { _ = await self.chooseModel(model, for: work) } }

    @discardableResult
    public func chooseModel(_ model: ModelChoice.ID, for work: [WorkKind] = [.request, .task]) async -> Bool {
        let wasNeedsModel: Bool = if case .needsModel = setup { true } else { false }, prevHandoff = pairingHandoff
        if wasNeedsModel { pairingHandoff = .waitingForSupervision }; isChoosingModel = true
        guard await call({ try await self.source.choose(model, for: work) }) else {
            isChoosingModel = false; if wasNeedsModel { pairingHandoff = prevHandoff; refreshPairingHandoff() }; return false
        }
        if !wasNeedsModel { isChoosingModel = false } else if case .needsModel = setup {} else { isChoosingModel = false }
        if setupBackStep == .model { setupBackStep = nil }; return true
    }

    public func forget(_ learned: Supervision.Learned.ID) { perform { try await self.source.forget(learned) } }
    public func startIntro() { open(.main); perform { try await self.source.startIntro() } }
    public func pauseIntro() { setupBackStep = nil; perform { try await self.source.pauseIntro() } }
    public func finishIntro() {
        guard !finishingIntro, let owner = person else { return }
        finishingIntro = true
        setupBackStep = nil
        perform {
            defer { self.finishingIntro = false }
            guard self.person == owner else { return }
            try await self.source.finishIntro()
        }
    }
    public func switchWorkspace(_ workspaceID: String) { open(.main); conversations = [:]; clearProposals(); putAwayStage(); openLiveTabs = []; perform { try await self.source.switchWorkspace(workspaceID) } }
    @discardableResult public func createProfile(name: String) async -> Bool { let ok = await call { try await self.source.createProfile(name: name) }; if ok { open(.main) }; return ok }
    public func assignProfile(_ profileID: String, to workspaceID: String? = nil) { perform { try await self.source.assignProfile(profileID, to: workspaceID) } }
    public func deleteProfile(_ profileID: String) { perform { try await self.source.deleteProfile(profileID) } }
    public func earlier(in chat: Chat) { guard let first = conversation(chat).items.first else { return }; Task { if let older = await self.callValue({ try await self.source.earlier(in: chat, before: first.id) }) { self.conversations[chat]?.prepend(older) } } }
    public func answerPairing(goOn: Bool) { fire { await self.source.answerPairing(goOn: goOn) } }
    public func makeAssistant() { perform { try await self.source.makeAssistant() } }

    public func link(_ provider: ProviderChoice.ID, key: Secret) async -> Bool {
        let wasNeedsProvider: Bool = if case .needsProvider = setup { true } else { false }, wasKeyStep = keyStep != nil; isLinkingProvider = true
        guard let offered = await callValue({ try await self.source.link(provider, key: key) }) else { isLinkingProvider = false; return false }
        modelLoad?.cancel()
        models = offered; keepSnapshot(); if let listed = try? await source.providers() { providers = listed }
        if let failed = failedByKey(in: .main) { if case .key(let asked, _) = failed.fault, asked != provider {} else { mended.insert(failed.item) } }
        keyStep = nil
        if setupBackStep == .provider { if case .needsModel = setup { setupBackStep = nil } else { setupBackStep = .model } }
        if wasKeyStep || !wasNeedsProvider { isLinkingProvider = false } else if case .needsProvider = setup {} else { isLinkingProvider = false }
        return true
    }

    @discardableResult public func takeHanded(_ words: String) -> Bool {
        switch session {
        case .signedOut, .reset: pair(with: words); return true; case nil: handed = words; return true
        case .signedIn: guard reach == .unknown else { return false }; handed = words; return true
        case .asked, .pairing, .confirming: return false
        }
    }
    public func pair(with words: String, scanned: Bool = false) {
        guard let link = PairingLink(in: words) else { problem = (scanned ? AssistantWords.codeNoLink : AssistantWords.noLink).said; return }
        perform { try await self.source.pair(with: link) }
    }
    public func goOn() { problem = nil; fire { await self.source.goOn() } }
    public func signOut() {
        modelLoad?.cancel()
        pendingOpen = nil; showsIMessageSetup = false; iMessageClaim = nil; iMessageProblem = nil; isWorkingIMessage = false
        pairingHandoff = .idle; setupBackStep = nil; isLinkingProvider = false; isChoosingModel = false
        snapshots.forget(); standsFromSnapshot = false; snapshotPerson = nil
        clearChatSession(); subAgentModel = nil
        subAgents = []; tasks = []; clearProposals(); automations = []; supervision = Supervision()
        fire { await self.source.signOut(); self.place = .chat(.main) }
    }

    private func runIMessage(onSheet: Bool = true, _ op: @escaping @MainActor () async throws -> Void) {
        iMessageProblem = nil; isWorkingIMessage = true
        Task { defer { self.isWorkingIMessage = false }; do { try await op() } catch { if onSheet { self.iMessageProblem = error.localizedDescription } else { self.problem = error.localizedDescription } } }
    }
    public func openIMessageSetup() { iMessageProblem = nil; showsIMessageSetup = true; if supervision.iMessage?.isConnected != true { beginIMessagePairing() } else { fire { _ = try? await self.source.refreshIMessage() } } }
    public func beginIMessagePairing() { runIMessage { self.supervision.iMessage = try await self.source.beginIMessagePairing() } }
    public func refreshIMessage() async { if let u = try? await source.refreshIMessage() { supervision.iMessage = u } }
    public func cancelIMessagePairing() { fire { if let u = try? await self.source.cancelIMessagePairing() { self.supervision.iMessage = u } } }
    public func inspectIMessageClaim(_ token: String) { runIMessage(onSheet: false) { self.iMessageClaim = try await self.source.inspectIMessageClaim(token) } }
    public func confirmIMessageClaim() { guard let c = iMessageClaim else { return }; runIMessage { self.supervision.iMessage = try await self.source.confirmIMessageClaim(c.token); self.iMessageClaim = nil } }
    public func disconnectIMessage() { runIMessage { self.supervision.iMessage = try await self.source.disconnectIMessage() } }
}
