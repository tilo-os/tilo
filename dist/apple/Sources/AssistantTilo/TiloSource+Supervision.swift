import AssistantCore
import Foundation
import TiloLive

extension TiloSource {
    public nonisolated func supervision() -> AsyncStream<Supervision> { supervisionNow.stream() }
    public func setAssistantOn(_ on: Bool) async throws { throw SourceProblem.refused("Tilo cannot pause an assistant yet") }
    func takenValue<T: Sendable>(_ call: @MainActor () async throws -> T) async throws -> T? { var r: T?; try await taken { r = try await call() }; return r }

    public func models() async throws -> [ModelChoice] {
        try await takenValue { Self.choices(of: try await self.engine.modelProviders()) } ?? []
    }

    @discardableResult
    public func link(provider preset: String, key: Secret, model: String? = nil) async throws -> [ModelChoice] {
        guard !key.isEmpty else { throw SourceProblem.refused("Nothing was typed") }
        try await taken {
            let linked = try await self.engine.modelProviders()
            let known = linked.providers.first { $0.id == preset || $0.name.lowercased() == preset.lowercased() }
            let p: ModelProviders.Provider
            if let known { p = known } else if let linked = try await self.engine.linkModelProvider(preset: preset) { p = linked } else { throw TiloEngine.Problem.noAnswer }
            try await self.engine.keepModelKey(Protected(key.handOver()), for: p.id)
            switch try await self.engine.refreshModels(of: p.id).problem {
            case nil, "no-list": break
            case "key-refused": throw TiloEngine.Problem.refused(code: "key-refused", reason: "\(p.name) did not accept this key")
            case "unreachable": throw TiloEngine.Problem.refused(code: "unreachable", reason: "\(p.name) did not answer")
            case let other?: throw TiloEngine.Problem.refused(code: other, reason: "\(p.name)'s models could not be read")
            }
            if let model { try await self.engine.chooseDefaultModel(model, of: p.id) }
        }
        let surveyed = await surveyReturningChoices(.server); maybeCheckIntroDay()
        if let surveyed { return surveyed }
        return (try? await engine.modelProviders()).map(Self.choices(of:)) ?? []
    }

    public func link(_ provider: ProviderChoice.ID, key: Secret) async throws -> [ModelChoice] { try await link(provider: provider.value, key: key) }
    private static let catalogue = [("anthropic", "Anthropic"), ("gemini", "Google Gemini"), ("openai", "OpenAI"), ("openrouter", "OpenRouter")]
    private static func setup(of linked: ModelProviders, choices: [ModelChoice]) -> Setup {
        if let task = linked.model(for: WorkKind.task.rawValue), task.provider.hasKey,
           task.provider.enabled != false, !task.model.isEmpty { return .ready }
        return choices.contains(where: \.isEnabled) ? .needsModel(choices) : .needsProvider(linkable(beside: linked))
    }

    private static func linkable(beside linked: ModelProviders) -> [ProviderChoice] {
        let same: (String, String, String, String) -> Bool = { $0.caseInsensitiveCompare($2) == .orderedSame || $1.caseInsensitiveCompare($3) == .orderedSame }
        var out = linked.providers.map { p in ProviderChoice(id: .init(p.id), name: p.name, isLinked: p.hasKey, keyURL: p.keyURL ?? linked.presets.first { same($0.id, $0.name, p.id, p.name) }?.keyURL) }
        if !linked.presets.isEmpty { for p in linked.presets where !out.contains(where: { same($0.id.value, $0.name, p.id, p.name) }) { out.append(.init(id: .init(p.id), name: p.name, keyURL: p.keyURL)) } }
        else { for (id, name) in catalogue where !out.contains(where: { $0.id.value == id || $0.name == name }) { out.append(.init(id: .init(id), name: name)) } }
        return out
    }

    public func providers() async throws -> [ProviderChoice] { try await takenValue { Self.linkable(beside: try await self.engine.modelProviders()) } ?? [] }

    public func choose(_ model: ModelChoice.ID, for work: [WorkKind]) async throws {
        let parts = model.value.split(separator: "/", maxSplits: 1).map(String.init)
        guard parts.count == 2 else { throw SourceProblem.refused("This is no model of a provider you linked") }
        try await taken { try await self.engine.chooseModel((id: parts[1], provider: parts[0]), for: work.map(\.rawValue)) }
        await survey(.server); maybeCheckIntroDay()
    }

    private func maybeCheckIntroDay() {
        guard setups.now == .ready, supervisionNow.now.day?.intro == .notStarted else { return }
        let gen = sessionGen
        Task { [weak self] in
            for d in [Duration.milliseconds(350), .milliseconds(900)] {
                try? await Task.sleep(for: d); guard let self, gen == self.sessionGen, self.supervisionNow.now.day?.intro == .notStarted else { return }
                await self.readDay()
            }
        }
    }

    private func mutateDay(_ op: @MainActor () async throws -> TiloLive.PersonDay) async throws { if let u = try await takenValue(op) { applyDay(Self.day(from: u)) } }
    public func startIntro() async throws { try await mutateDay { try await self.engine.startPersonDayIntro() } }
    public func pauseIntro() async throws { try await mutateDay { try await self.engine.pausePersonDayIntro() } }
    public func finishIntro() async throws {
        let session = sessionGen, roster = rosterRevision
        let profile = supervisionNow.now.activeProfile?.id
        func current() -> Bool {
            !Task.isCancelled && sessionGen == session && rosterRevision == roster &&
                supervisionNow.now.activeProfile?.id == profile
        }
        try await taken {
            guard current() else { throw SourceProblem.signedOut }
            #if os(macOS)
            let mac = self.macContextCoordinator
            try await mac?.verifyIntroduction()
            guard current(), mac === self.macContextCoordinator else { throw SourceProblem.signedOut }
            #endif
            let receipt = try await self.engine.finishPersonDayIntro()
            guard current() else { throw SourceProblem.signedOut }
            guard case .done = receipt.intro else { throw TiloEngine.Problem.noAnswer }
            #if os(macOS)
            if let mac {
                // Finish must survive a cold read by this profile. A partial
                // acknowledgement cannot dismiss Personalize on its own.
                let saved = try await self.engine.personDay()
                guard current() else { throw SourceProblem.signedOut }
                guard saved.intro == receipt.intro else { throw TiloEngine.Problem.noAnswer }
                try await mac.verifyIntroduction()
                guard current(), mac === self.macContextCoordinator else { throw SourceProblem.signedOut }
                self.applyDay(Self.day(from: saved))
                return
            }
            #endif
            self.applyDay(Self.day(from: receipt))
        }
    }
    public func setDayZone(_ zone: String) async throws { try await mutateDay { try await self.engine.setPersonDayZone(zone, origin: .person) } }
    public func setDayHours(workdays: UInt8, starts: Int?, ends: Int?) async throws { try await mutateDay { try await self.engine.setPersonDayHours(workdays: workdays, starts: starts, ends: ends) } }
    public func addDayWindow(kind: String, label: String, startMinute: Int, endMinute: Int, weekdays: UInt8) async throws { try await mutateDay { try await self.engine.addPersonDayWindow(kind: kind, label: label, startMinute: startMinute, endMinute: endMinute, weekdays: weekdays) } }
    public func removeDayWindow(kind: String, id: String) async throws { try await mutateDay { try await self.engine.removePersonDayWindow(kind: kind, id: id) } }

    public func switchWorkspace(_ workspaceID: String) async throws {
        let trimmed = workspaceID.trimmingCharacters(in: .whitespacesAndNewlines); guard !trimmed.isEmpty else { return }
        let switched = try await takenValue { try await self.engine.switchAssistantWorkspace(trimmed, keepProfile: true) }
        if let switched { applyProfiles(switched) }
        let targetRoute = Self.workspaceRoute(for: trimmed, beside: ownRoute ?? heldIn)
        chosenWorkspaceRoute = targetRoute; soughtOwn = true; heldIn = targetRoute
        defaults.set(targetRoute, forKey: Self.chosenWorkspaceKey); defaults.set(targetRoute, forKey: Self.routeKey)
        if var cur = person {
            cur.workspaceID = trimmed
            cur.workspace = switched?.workspaces.first(where: { $0.id == trimmed })?.name ?? ""
            person = cur
            defaults.set([cur.id.value, cur.name, cur.workspace], forKey: Self.personKey)
            sessions.set(.signedIn(cur))
        }
        clearWorkspaceState(); supervisionNow.change { $0.day = nil }; setups.set(.findingAssistant)
        try await taken { try self.engine.open(route: targetRoute) }
    }

    public func createProfile(name: String) async throws {
        let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines); guard !trimmed.isEmpty else { throw SourceProblem.refused("Give the profile a name") }
        if let created = try await takenValue({ try await self.engine.createAssistantProfile(name: trimmed) }) { applyProfiles(created) }
        await survey(.server); let gen = sessionGen
        for d in [Duration.milliseconds(200), .milliseconds(400), .milliseconds(600), .milliseconds(600)] {
            if supervisionNow.now.day?.intro == .going { break }
            try? await Task.sleep(for: d); guard gen == sessionGen else { return }; await readDay()
        }
        if gen == sessionGen, supervisionNow.now.day?.intro != .going { try? await startIntro() }
        engine.expectChanges(for: .seconds(30)); await look()
    }

    private func updateProfiles(_ op: @MainActor () async throws -> TiloLive.AssistantProfilesState) async throws {
        if let u = try await takenValue(op) { applyProfiles(u) }; await readDay(); await survey(.server)
    }
    public func assignProfile(_ profileID: String, to workspaceID: String?) async throws { try await updateProfiles { try await self.engine.assignAssistantProfile(profileID, to: workspaceID) } }
    public func deleteProfile(_ profileID: String) async throws { try await updateProfiles { try await self.engine.deleteAssistantProfile(profileID) } }

    private static func workspaceRoute(for id: String, beside ref: String?) -> String {
        if let ref, ref.hasPrefix("/@"), let m = ref.range(of: "/w/") { return String(ref[..<m.upperBound]) + id }; return "/w/\(id)"
    }
    private func applyProfiles(_ state: TiloLive.AssistantProfilesState) { profilesRefused = false; supervisionNow.change { Self.fillProfiles(state, into: &$0) } }
    private func applyIMessage(_ dto: TiloLive.IMessageStatusDTO) -> Supervision.IMessage { iMessageRefused = false; let m = Self.iMessage(from: dto); supervisionNow.change { $0.iMessage = m }; return m }
    private static func iMessage(from d: TiloLive.IMessageStatusDTO) -> Supervision.IMessage {
        .init(available: d.available, assistantNumber: d.assistantNumber, connectedPhone: d.connectedPhone, workspace: d.workspace, optedOut: d.optedOut,
              pending: d.pending.map { .init(code: $0.code, expiresAt: Date(timeIntervalSince1970: Double($0.expiresAtMs) / 1000), smsURL: $0.smsUrl, messageBody: $0.messageBody) })
    }
    private func callIMessage(_ fallback: String, _ op: @MainActor () async throws -> TiloLive.IMessageStatusDTO) async throws -> Supervision.IMessage {
        guard let dto = try await takenValue(op) else { throw SourceProblem.refused(fallback) }; return applyIMessage(dto)
    }
    public func refreshIMessage() async throws -> Supervision.IMessage { try await callIMessage("iMessage status could not be read") { try await self.engine.iMessageStatus() } }
    public func beginIMessagePairing() async throws -> Supervision.IMessage { try await callIMessage("Could not start iMessage pairing") { try await self.engine.beginIMessagePairing() } }
    public func cancelIMessagePairing() async throws -> Supervision.IMessage { try await callIMessage("Could not cancel iMessage pairing") { try await self.engine.cancelIMessagePairing() } }
    public func inspectIMessageClaim(_ token: String) async throws -> IMessageClaim {
        guard let d = try await takenValue({ try await self.engine.inspectIMessageClaim(token: token) }) else { throw SourceProblem.refused("That iMessage link is no longer valid") }
        return IMessageClaim(token: d.token, phoneNumber: d.phoneNumber, expiresAt: Date(timeIntervalSince1970: Double(d.expiresAtMs) / 1000))
    }
    public func confirmIMessageClaim(_ token: String) async throws -> Supervision.IMessage { try await callIMessage("Could not connect iMessage") { try await self.engine.confirmIMessageClaim(token: token) } }
    public func disconnectIMessage() async throws -> Supervision.IMessage { try await callIMessage("Could not disconnect iMessage") { try await self.engine.disconnectIMessage() } }

    private static func fillProfiles(_ state: TiloLive.AssistantProfilesState, into seen: inout Supervision) {
        seen.workspaceOptions = state.workspaces.map { .init(id: $0.id, name: $0.name, isOwn: $0.isOwn, isCurrent: $0.isCurrent, profileId: $0.profileId, profileName: $0.profileName) }
        seen.profiles = state.profiles.map { .init(id: $0.id, name: $0.name, isDefault: $0.isDefault, workspaceCount: $0.workspaceCount) }
        seen.activeProfile = .init(id: state.activeProfile.id, name: state.activeProfile.name, isDefault: state.activeProfile.isDefault, workspaceCount: state.activeProfile.workspaceCount)
        if let cur = state.workspaces.first(where: \.isCurrent), !cur.name.isEmpty { seen.workspaces = [cur.name] }
    }
    private func applyDay(_ day: AssistantCore.PersonDay) { dayRefused = false; supervisionNow.change { $0.day = day } }
    public func forget(_ learned: Supervision.Learned.ID) async throws { try await taken { try await self.engine.invoke("forget", on: "person:chat.learned", ["fact": .string(learned.value)]) }; await survey(.records) }
    static func choices(of linked: ModelProviders) -> [ModelChoice] {
        let requests = linked.assignments.filter { $0.kind == WorkKind.request.rawValue }
        let request = requests.count == 1 ? requests.first : nil
        return linked.providers.filter(\.hasKey).flatMap { p in
            // Presets create profiles with fresh IDs. Match the official preset by protocol
            // and endpoint, then keep the actual profile ID for both display and selection.
            let official = p.speaks == "open-ai-compatible" &&
                (p.endpoint == "https://api.openai.com/v1" || p.endpoint == "https://api.openai.com/v1/")
            let verified = p.enabled == true && !p.id.isEmpty && !p.id.contains("/")
            return p.models.map { offered in
                var choice = ModelChoice(id: .init("\(p.id)/\(offered.id)"), name: offered.label,
                                         provider: p.name, isRecommended: offered.isRecommended)
                choice.isEnabled = p.enabled != false && !p.id.isEmpty && !p.id.contains("/") && !offered.id.isEmpty
                choice.isSetupFallback = verified && official && offered.id == "gpt-6.2-sol"
                choice.isRequestModel = verified && request?.provider == p.id && request?.model == offered.id && !offered.id.isEmpty
                return choice
            }
        }
    }
    private static func day(from w: TiloLive.PersonDay) -> AssistantCore.PersonDay {
        let intro: AssistantCore.DayIntro = switch w.intro { case .notStarted: .notStarted; case .going: .going; case .paused: .paused; case .done: .done; case .unknown: .unknown }
        let win: (TiloLive.DayWindow) -> AssistantCore.PersonDay.Window = { .init(id: $0.id, label: $0.label, startMinute: $0.startMinute, endMinute: $0.endMinute, weekdays: $0.weekdays) }
        return .init(zone: w.zone, workdays: w.workdays, starts: w.starts, ends: w.ends, quiet: w.quiet.map(win), focus: w.focus.map(win), intro: intro)
    }

    private func readAndSyncDay(gen: Int) async throws -> AssistantCore.PersonDay {
        var effective = try await engine.personDay()
        #if os(macOS)
        // Restoring Mac setup is a read. Leave an unset zone for the owner to choose.
        if macContextCoordinator != nil { return Self.day(from: effective) }
        #endif
        if effective.zone.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            let id = TimeZone.current.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
            if !id.isEmpty, rejectedDayZone != id, gen == sessionGen {
                do { effective = try await engine.setPersonDayZone(id, origin: .device); if gen == sessionGen { rejectedDayZone = nil } }
                catch TiloEngine.Problem.notOpen { throw TiloEngine.Problem.notOpen } catch { if gen == sessionGen { rejectedDayZone = id } }
            }
        }
        return Self.day(from: effective)
    }

    func readDay() async {
        guard !dayRefused, case .open = engine.state else { return }; let gen = sessionGen
        do { let day = try await readAndSyncDay(gen: gen); guard gen == sessionGen, case .open = engine.state else { return }; applyDay(day) }
        catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { if gen == sessionGen { dayRefused = true } } catch {}
    }

    enum Survey { case records, server, everything }
    private struct ServerSurveyResult { var unanswered: Bool; var choices: [ModelChoice]?; var fetchedDay, fetchedProfiles, fetchedIMessage: Bool }
    func survey(_ what: Survey) async { _ = await surveyReturningChoices(what) }

    private func surveyReturningChoices(_ what: Survey) async -> [ModelChoice]? {
        guard case .open = engine.state else { return nil }
        guard !surveying else { surveyAgain = surveyAgain == nil || surveyAgain == what ? what : .everything; return nil }
        surveying = true; defer { surveying = false }
        var next: Survey? = what, unanswered: Bool?, latestChoices: [ModelChoice]?
        defer { if let unanswered { if unanswered { serverAgain.later(first: firstPause) { [weak self] in await self?.survey(.server) } } else { serverAgain.settle() } } }
        while let now = next {
            surveyAgain = nil; let gen = sessionGen, before = supervisionNow.now; var seen = before
            guard await checkPrimary(), gen == sessionGen else { unanswered = nil; return nil }
            if now != .server { await surveyRecords(&seen, gen: gen) }
            var (fetchedDay, fetchedProfiles, fetchedIMessage) = (false, false, false)
            if now != .records {
                let r = await surveyServer(&seen, gen: gen)
                (unanswered, fetchedDay, fetchedProfiles, fetchedIMessage) = (r.unanswered, r.fetchedDay, r.fetchedProfiles, r.fetchedIMessage)
                if let c = r.choices { latestChoices = c }
                if now == .server, gen == sessionGen { refreshAgentPermissions() }
            }
            guard gen == sessionGen else { unanswered = nil; return nil }
            let cur = supervisionNow.now
            if !fetchedDay || cur.day != before.day { seen.day = cur.day }
            if !fetchedProfiles || cur.workspaceOptions != before.workspaceOptions || cur.profiles != before.profiles || cur.activeProfile != before.activeProfile {
                seen.workspaceOptions = cur.workspaceOptions; seen.profiles = cur.profiles; seen.activeProfile = cur.activeProfile
            }
            if !fetchedIMessage || cur.iMessage != before.iMessage { seen.iMessage = cur.iMessage }
            seen.learned = learnedInChat; seen.learnedCount = max(seen.learned.count, seen.learnedCount)
            seen.workspaces = (seen.workspaceOptions.first(where: \.isCurrent).flatMap { $0.name.isEmpty ? nil : [$0.name] }) ?? worksIn
            supervisionNow.set(seen); next = surveyAgain
        }
        return latestChoices
    }

    private func surveyRecords(_ seen: inout Supervision, gen: Int) async {
        if let me, let all = await agentsInPage() {
            guard gen == sessionGen, self.me == me else { return }
            var listed: [SubAgent] = []
            let prior = Dictionary(agents.now.map { ($0.id, $0.permissions) }, uniquingKeysWith: { first, _ in first })
            let kept = all.filter { ChatMember($0["keeper"])?.id == me }
            let agentNames = Dictionary(kept.compactMap { a -> (String, String)? in
                guard let id = a["id"]?.string, let name = a["name"]?.string, !name.isEmpty else { return nil }
                return (id, name)
            }, uniquingKeysWith: { first, _ in first })
            for a in kept {
                guard let sub = a["sub"], !sub.isNull, Self.variant(a["state"]) == "active", let id = a["id"]?.string else { continue }
                let origin = starter(of: sub, person: me, agentNames: agentNames)
                var agent = subAgent(id: id, record: a, sub: sub, startedBy: origin)
                agent.permissions = prior[agent.id] ?? []
                let chat = Chat.subAgent(agent.id)
                let channel = sub["conversation"]?.string.flatMap { $0.isEmpty ? nil : $0 }
                if feeds[chat]?.conversation != channel {
                    say([], in: chat, doubting: false)
                    feeds[chat, default: Feed()].conversation = channel
                    again = true
                } else if channel != nil {
                    agent.live = Self.sharedWindow(in: feeds[chat]?.held ?? [])
                }
                listed.append(agent)
            }
            agents.set(listed.sorted { $0.started > $1.started })
            refreshAgentPermissions()
            if let record = all.first(where: { $0["id"]?.string == assistant }) {
                seen.usage = assistantDay.usage(of: record, before: seen.usage); seen.isOn = Self.variant(record["state"]) == "active"
                seen.places = AssistantPlaces.places(among: all, assistant: assistant, keptBy: me); assistantDay.atNextDay { [weak self] in await self?.survey(.records) }
            }
            if again { await look() }
        }
        guard !keepsNothingLearned else { return }
        guard let learned = try? await engine.read("person:chat.learned") else { keepsNothingLearned = true; return }
        if let facts = learned["facts"]?.array {
            var read: [Supervision.Learned] = []
            for listed in facts.suffix(40) {
                let row = listed.row(of: "chat.learned/facts")
                if listed["value"]?.object != nil, let t = row["text"]?.string, let id = row["id"]?.string { read.append(.init(id: .init(id), text: t)) }
                else if let item = row["item"]?.string, let f = try? await engine.read(item), let t = f["text"]?.string { read.append(.init(id: .init(item.split(separator: "/").last.map(String.init) ?? item), text: t)) }
                else if let t = row["text"]?.string, let id = row["id"]?.string { read.append(.init(id: .init(id), text: t)) }
            }
            learnedInChat = read.reversed(); seen.learnedCount = facts.count
        }
    }

    private func answered<Value: Sendable>(_ unanswered: inout Bool, _ ask: @MainActor () async throws -> Value) async -> Value? {
        do { let v = try await ask(); if let j = v as? JSON, j.isNull { unanswered = true; return nil }; return v }
        catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { return nil } catch TiloEngine.Problem.notOpen { return nil } catch { unanswered = true; return nil }
    }
    private func fetchOptional<T: Sendable>(gen: Int, refused: Bool, setRefused: @MainActor (Bool) -> Void, unanswered: inout Bool, _ op: @MainActor () async throws -> T) async -> T? {
        guard !refused else { return nil }
        do { let val = try await op(); guard gen == sessionGen else { return nil }; setRefused(false); return val }
        catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { if gen == sessionGen { setRefused(true) }; return nil }
        catch TiloEngine.Problem.notOpen { return nil } catch { unanswered = true; return nil }
    }

    private func surveyServer(_ seen: inout Supervision, gen: Int) async -> ServerSurveyResult {
        var unanswered = false, surveyedChoices: [ModelChoice]?
        if let linked = await answered(&unanswered, { try await self.engine.modelProviders() }) {
            let readChoices = Self.choices(of: linked); surveyedChoices = readChoices
            seen.model = linked.model(for: WorkKind.request.rawValue).map { c in c.provider.models.first { $0.id == c.model }?.label ?? c.model }
            providerSetup = Self.setup(of: linked, choices: readChoices); saySetup()
        }
        if let items = await answered(&unanswered, { try await self.engine.vaultItems() }) {
            seen.logins = items.map { .init(id: .init($0.reference), name: Self.placeName($0.belongsTo.first ?? $0.kind), typed: $0.added, lastUsed: $0.lastUsed) }
        }
        if let rule = await answered(&unanswered, { try await self.engine.ask(.assistant, "read", of: "assistant.importance") }) {
            seen.importance = (rule["lines"]?.array ?? []).compactMap { $0["words"]?.string }
            seen.situations = (rule["facts"]?.array ?? []).compactMap { f in f["name"]?.string.map { .init(name: $0, value: f["value"]?.string ?? "") } }
        }
        let fetchedDay = (await fetchOptional(gen: gen, refused: dayRefused, setRefused: { self.dayRefused = $0 }, unanswered: &unanswered, { try await self.readAndSyncDay(gen: gen) })).map { seen.day = $0; return true } ?? false
        if let events = await answered(&unanswered, { try await self.engine.ask(.events, "list", of: "events") })?["events"]?.array { take(events: events) }
        let awaited = connected.awaited
        if let listed = await answered(&unanswered, { try await self.engine.connections() }) { seen.connections = Connected.lines(of: listed, site: Self.placeName); if connected.heard(listed, for: awaited) { await look() } }
        let fetchedProfiles = (await fetchOptional(gen: gen, refused: profilesRefused, setRefused: { self.profilesRefused = $0 }, unanswered: &unanswered, { try await self.engine.assistantProfiles() })).map { Self.fillProfiles($0, into: &seen); return true } ?? false
        let fetchedIMessage = (await fetchOptional(gen: gen, refused: iMessageRefused, setRefused: { self.iMessageRefused = $0 }, unanswered: &unanswered, { try await self.engine.iMessageStatus() })).map { seen.iMessage = Self.iMessage(from: $0); return true } ?? false
        await readTasks(); await readProposals()
        return .init(unanswered: unanswered, choices: surveyedChoices, fetchedDay: fetchedDay, fetchedProfiles: fetchedProfiles, fetchedIMessage: fetchedIMessage)
    }

    private var worksIn: [String] { guard assistant != nil else { return [] }; if let name = person?.workspace, !name.isEmpty { return [name] }; return standsInOwn ? [AssistantWords.ownWorkspace.said] : [] }
}
