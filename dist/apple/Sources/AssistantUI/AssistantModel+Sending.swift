import AssistantCore
import Foundation

extension AssistantModel {
    public func failedSend(for item: Item.ID) -> FailedSend? { failedSends[item] }

    @discardableResult
    func call(_ body: () async throws -> Void) async -> Bool {
        do { try await body(); try Task.checkCancellation(); problem = nil; return true }
        catch SourceProblem.refused(let why) { if !Task.isCancelled { problem = why } }
        catch { if !Task.isCancelled { problem = AssistantWords.unreachable.said } }
        return false
    }

    public func send(in chat: Chat) {
        guard let draft = drafts[chat], !draft.isEmpty else { return }
        drafts[chat] = nil; turnBegan(in: chat)
        let sending = Sent(draft, in: chat, baselineIDs: serverItemIDs(in: chat))
        sent[chat, default: []].append(sending)
        conversations[chat, default: Conversation()].apply(.added([sending.item]))
        keepSnapshot(); dispatchSend(submissionID: sending.submissionID, in: chat)
    }

    public func retrySend(_ item: Item.ID, in chat: Chat) {
        guard var list = sent[chat], let i = list.firstIndex(where: { $0.item.id == item && $0.failedReason != nil }) else { return }
        list[i].failedReason = nil; list[i].said = Date(); list[i].baselineIDs = serverItemIDs(in: chat)
        let subID = list[i].submissionID; sent[chat] = list; failedSends[item] = nil
        dispatchSend(submissionID: subID, in: chat)
    }

    public func dismissFailedSend(_ item: Item.ID, in chat: Chat) {
        failedSends[item] = nil
        if var list = sent[chat], let i = list.firstIndex(where: { $0.item.id == item }) {
            for f in list.remove(at: i).draft.files where f.snapshot == nil { f.url.stopAccessingSecurityScopedResource() }
            sent[chat] = list.isEmpty ? nil : list
        }
        conversations[chat]?.apply(.removed(item)); keepSnapshot()
    }

    private func serverItemIDs(in chat: Chat) -> Set<Item.ID> {
        Set(conversation(chat).items.map(\.id).filter { !$0.value.hasPrefix(Sent.prefix) })
    }

    private func dispatchSend(submissionID: UUID, in chat: Chat) {
        guard let sending = sent[chat]?.first(where: { $0.submissionID == submissionID }) else { return }
        let draft = sending.draft, itemID = sending.item.id, previous = sendTail[chat]?.task, tailID = UUID()
        let task = Task { @MainActor in
            defer {
                self.sendingTasks[tailID] = nil
                if self.sendTail[chat]?.id == tailID { self.sendTail[chat] = nil }
            }
            if let previous { await previous.value }
            guard !Task.isCancelled else { return }
            let went = await self.call { try await self.source.send(draft, to: chat) }
            guard !Task.isCancelled else { return }
            if !went {
                let reason = self.problem ?? AssistantWords.unreachable.said
                if var list = self.sent[chat], let i = list.firstIndex(where: { $0.submissionID == submissionID }) {
                    list[i].failedReason = reason; self.sent[chat] = list
                    self.failedSends[itemID] = FailedSend(id: itemID, submissionID: submissionID, chat: chat, reason: reason)
                }
                self.keepSnapshot(); return
            }
            for f in draft.files where f.snapshot == nil { f.url.stopAccessingSecurityScopedResource() }
            if self.waitsForTurn(chat) { self.awaitTurn(in: chat) }
            Task { @MainActor in try? await Task.sleep(for: Sent.patience); self.reconcilePending(in: chat) }
        }
        sendingTasks[tailID] = task
        sendTail[chat] = (tailID, task)
    }

    private func reconcilePending(in chat: Chat) {
        guard let held = sent[chat], !held.isEmpty, var conv = conversations[chat] else { return }
        let r = Sent.reconcile(held, against: conv.items); guard !r.matchedLocalIDs.isEmpty else { return }
        for localID in r.matchedLocalIDs { conv.apply(.removed(localID)) }
        sent[chat] = r.remaining.isEmpty ? nil : r.remaining; conversations[chat] = conv; keepSnapshot()
    }

    struct Sent {
        static let patience = Duration.seconds(4), prefix = "local-"
        let submissionID: UUID; let draft: Draft; let text: String; let fileNames: [String]; let answers: Answered?; let item: Item
        var said: Date; var baselineIDs: Set<Item.ID>; var failedReason: String?

        init(_ draft: Draft, in chat: Chat, baselineIDs: Set<Item.ID>) {
            let said = Date(), sid = UUID()
            submissionID = sid; self.draft = draft; text = draft.text; fileNames = draft.files.map(\.name); answers = draft.answers; self.said = said; self.baselineIDs = baselineIDs
            let files = draft.files.enumerated().map { Attachment(id: .init("\(Self.prefix)\(sid.uuidString)-file-\($0)"), name: $1.name, type: "") }
            item = Item(id: Item.ID("\(Self.prefix)\(sid.uuidString)"), at: said, .message(Message(.person, draft.textForSending, attachments: files, answers: draft.answers)))
        }

        func matches(_ piece: Item) -> Bool {
            guard !piece.id.value.hasPrefix(Self.prefix) else { return false }
            if piece.id == item.id || piece.id.value == submissionID.uuidString { return true }
            guard !baselineIDs.contains(piece.id), case .message(let m) = piece.content, m.author == .person, m.attachments.map(\.name) == fileNames else { return false }
            return (m.text == text && m.answers?.piece == answers?.piece) || (answers.map { m.answers == nil && m.text == $0.markdownQuoted(above: text) } ?? false)
        }

        struct Reconciliation { var remaining: [Sent]; var matchedLocalIDs, matchedServerIDs: Set<Item.ID>; var matchedPairs: [(local: Item.ID, server: Item)] }
        static func reconcile(_ waiting: [Sent], against pieces: [Item]) -> Reconciliation {
            let server = pieces.filter { !$0.id.value.hasPrefix(Self.prefix) }
            var consumed: Set<Item.ID> = [], remaining: [Sent] = [], localIDs: Set<Item.ID> = [], pairs: [(Item.ID, Item)] = []
            for s in waiting {
                if s.failedReason != nil { remaining.append(s); continue }
                if let m = server.first(where: { !consumed.contains($0.id) && s.matches($0) }) { consumed.insert(m.id); localIDs.insert(s.item.id); pairs.append((s.item.id, m)) }
                else { remaining.append(s) }
            }
            return Reconciliation(remaining: remaining, matchedLocalIDs: localIDs, matchedServerIDs: consumed, matchedPairs: pairs)
        }
    }

    func take(_ snapshots: SnapshotCache) {
        guard let kept = snapshots.read(), let person = kept.person else { return }
        snapshotPerson = person; standsFromSnapshot = true
        if case .signedOut = session { return }
        session = .signedIn(Person(id: person, name: "", workspace: ""))
        var conv = Conversation(); conv.apply(.all(kept.pieces + (sent[.main] ?? []).map(\.item)))
        conversations[.main] = conv; subAgents = kept.keptSubAgents; tasks = kept.tasks; automations = kept.keptAutomations; look = kept.keptLook; models = kept.keptModels
    }

    func putAwaySnapshot() {
        guard standsFromSnapshot || snapshotPerson != nil else { return }
        standsFromSnapshot = false; snapshotPerson = nil; conversations[.main] = Conversation()
        subAgents = []; tasks = []; automations = []; releasePendingFiles(); sent = [:]; failedSends = [:]; liveTitlesByMountKey = [:]; snapshots.forget()
    }

    func releasePendingFiles() {
        for task in sendingTasks.values { task.cancel() }
        sendingTasks = [:]
        sendTail = [:]
        for list in sent.values {
            for submission in list {
                for file in submission.draft.files where file.snapshot == nil { file.url.stopAccessingSecurityScopedResource() }
            }
        }
    }

    func clearChatSession() {
        resetDraftOwner = nil
        releasePendingFiles()
        for draft in drafts.values {
            for file in draft.files where file.snapshot == nil { file.url.stopAccessingSecurityScopedResource() }
        }
        for task in takeUpWaits.values { task.cancel() }
        takeUpWaits = [:]
        notTakenUp = []
        for id in threads.keys { chats.removeValue(forKey: .thread(id))?.cancel() }
        drafts = [:]
        sent = [:]
        failedSends = [:]
        threads = [:]
        conversations = [:]
        shownItem = nil
        openReplies = [:]
        readingReplies = nil
        putAwayStage()
        openLiveTabs = []
        liveTitlesByMountKey = [:]
        if case .thread = chat { place = .chat(.main) }
    }

    func keepSnapshot() {
        guard let person, case .signedIn = session else { return }; snapshotPerson = person.id
        let (pieces, agents, work, meetings, look, models) = (conversation(.main).items.filter { !$0.id.value.hasPrefix(Sent.prefix) }, subAgents, tasks, automations, self.look, self.models)
        snapshots.keep { .init(pieces: pieces, subAgents: agents, works: work, automations: meetings, look: look, models: models, person: person.id) }
    }
}
