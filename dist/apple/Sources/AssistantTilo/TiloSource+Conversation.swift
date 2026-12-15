import AssistantClosed
import AssistantCore
import Foundation
import TiloLive

extension TiloSource {
    public nonisolated func conversation(_ chat: Chat) -> AsyncStream<ConversationChange> {
        let (stream, cont) = AsyncStream.makeStream(of: ConversationChange.self, bufferingPolicy: .bufferingNewest(64)), id = UUID()
        Task { @MainActor [weak self] in
            guard let self else { cont.finish(); return }
            self.feeds[chat, default: Feed()].listeners[id] = cont
            if let feed = self.feeds[chat], feed.told { cont.yield(.all(feed.held)); if feed.answering { cont.yield(.answering(true)) } }
        }
        cont.onTermination = { [weak self] _ in Task { @MainActor in self?.feeds[chat]?.listeners[id] = nil } }
        return stream
    }

    public func earlier(in chat: Chat, before item: Item.ID) async throws -> [Item] { [] }

    func look() async {
        guard case .open = engine.state else { return }
        guard !looking else { again = true; return }; looking = true; defer { looking = false }
        repeat {
            again = false; let gen = sessionGen, wanted = feeds.compactMapValues(\.conversation); guard !wanted.isEmpty else { return }
            var now: [Chat: [Item]] = [:], atWork: [Chat: Bool] = [:], whole = true
            for (chat, id) in wanted {
                guard let read = try? await engine.chatConversation(id) else { whole = false; break }
                now[chat] = pieces(of: read, in: chat); atWork[chat] = read.contains(where: \.isWorkedOn)
            }
            if !whole {
                now = [:]; atWork = [:]
                guard let items = try? await engine.chatLatest(60) else { if case .open = engine.state { continue }; return }
                for id in items {
                    if !items.suffix(8).contains(id), let (chat, known) = held(id) { now[chat, default: []].append(known) }
                    else if let msg = try? await engine.chatMessage(id), let chat = wanted.first(where: { $0.value == msg.conversation })?.key {
                        now[chat, default: []].append(piece(of: msg, in: chat, isFirst: now[chat]?.isEmpty ?? true)); if msg.isWorkedOn { atWork[chat] = true }
                    }
                }
            }
            guard gen == sessionGen else { continue }
            for (chat, channel) in wanted where feeds[chat]?.conversation == channel {
                say(now[chat] ?? [], in: chat); answers(atWork[chat] ?? false, in: chat)
            }
            if atWork.values.contains(true) { engine.expectChanges(for: .seconds(30)) }
        } while again
    }

    private func answers(_ on: Bool, in chat: Chat) {
        guard var feed = feeds[chat], feed.answering != on else { return }
        feed.answering = on; feeds[chat] = feed; feed.listeners.values.forEach { $0.yield(.answering(on)) }
        if !on { Task { [weak self] in await self?.readTasks(); await self?.readProposals(); if chat == .main { await self?.readEvents() } } }
        if chat == .main { let wasIntro = supervisionNow.now.day?.intro == .going; Task { [weak self] in await self?.readDay(); if !on, wasIntro { await self?.survey(.server) } } }
        Task { [weak self] in await self?.survey(.records) }
    }

    private func held(_ id: String) -> (Chat, Item)? {
        for (chat, feed) in feeds { if let known = feed.held.first(where: { $0.id.value == id }) { return (chat, known) } }; return nil
    }

    func say(_ now: [Item], in chat: Chat, doubting: Bool = true) {
        guard var feed = feeds[chat] else { return }
        let now = chat == .main ? cards.carded(now) : now
        if doubting, now.isEmpty, !feed.held.isEmpty {
            guard let since = feed.emptySince else { feed.emptySince = .now; feeds[chat] = feed; lookAgain(after: emptyDoubt); return }
            if ContinuousClock.now - since < emptyDoubt { return }
        }
        feed.emptySince = nil; let before = feed.held; feed.held = now; defer { feeds[chat] = feed }
        if case .subAgent(let id) = chat, let index = agents.now.firstIndex(where: { $0.id == id }) {
            let window = Self.sharedWindow(in: now)
            if agents.now[index].live != window { agents.change { $0[index].live = window } }
        }
        let late = feed.saidEmptyAt.map { !now.isEmpty && ContinuousClock.now - $0 < settling } ?? false
        guard feed.told, !late else { feed.told = true; feed.saidEmptyAt = now.isEmpty ? .now : nil; feed.listeners.values.forEach { $0.yield(.all(now)) }; return }
        feed.saidEmptyAt = now.isEmpty ? feed.saidEmptyAt ?? .now : nil
        let known = Set(before.map(\.id)), present = Set(now.map(\.id))
        let surviving = before.map(\.id).filter { present.contains($0) }, added = now.filter { !known.contains($0.id) }
        if now.map(\.id) != surviving + added.map(\.id) { feed.listeners.values.forEach { $0.yield(.all(now)) } }
        else {
            for g in before where !present.contains(g.id) { feed.listeners.values.forEach { $0.yield(.removed(g.id)) } }
            for i in now where known.contains(i.id) && before.first(where: { $0.id == i.id }) != i { feed.listeners.values.forEach { $0.yield(.changed(i)) } }
            if !added.isEmpty { feed.listeners.values.forEach { $0.yield(.added(added)) } }
        }
        if chat == .main, !feed.answering, added.contains(where: { if case .message(let m) = $0.content { m.author == .assistant } else { false } }) {
            Task { [weak self] in await self?.readDay(); await self?.readProposals() }
        }
    }

    private func lookAgain(after pause: Duration) { Task { [weak self] in try? await Task.sleep(for: pause + .milliseconds(50)); await self?.look() } }

    private func pieces(of read: [ChatMessage], in chat: Chat) -> [Item] {
        var causes: [String: String] = [:], lastAnswer: [String: String] = [:]
        for m in read {
            if m.author.id != me, let cause = m.fields["cause"], !cause.isNull { causes[m.name] = (cause["key"]?.string?.hasPrefix("question:") ?? false) ? "" : (cause["label"]?.string ?? "") }
            else if let parent = m.fields["parent"]?.string { lastAnswer[parent] = m.name }
        }
        var waiting: [Item.ID: String] = [:], offered: [Item.ID: ToldThing] = [:], shown: [String: Item.ID] = [:]
        if closedKey == nil, person != nil { closedKey = closedKeys?.read() }
        let held = Dictionary(read.map { ($0.name, $0) }, uniquingKeysWith: { first, _ in first })
        let made = read.compactMap { m -> Item? in
            guard causes[m.name] == nil else { return nil }
            var item = piece(of: m, in: chat, isFirst: m.id == read.first?.id, among: held)
            let cause = m.fields["parent"]?.string.flatMap { causes[$0] == nil ? nil : $0 }
            if let cause, let label = causes[cause], !label.isEmpty { item.task = TaskLine(task: .init(cause), title: label) }
            let answers = cause.flatMap { lastAnswer[$0] == m.name ? toldByMessage[$0] : nil }
            guard let told = toldByMessage[m.name] ?? answers else { return item }
            if answers != nil, case .message(let said) = item.content, said.author == .assistant {
                if told.kind == .reminder { item.content = .reminder(said.text) }
                else if told.kind == .brief {
                    let begins = briefBegins(for: m, cause: cause.flatMap { held[$0] }, told: told)
                    item.content = .brief(Brief(title: told.title, begins: begins, text: said.text,
                                                live: said.live, attachments: said.attachments))
                    item.task = nil
                }
            }
            item.isImportant = told.isImportant; Self.mark(&item, as: told, pushKey: closedKey); shown[told.id] = item.id
            if !item.offers.isEmpty { offered[item.id] = told }; if told.reaches, !told.isSettled { waiting[item.id] = told.id }
            return item
        }
        toldPieces[chat] = waiting; toldOffered[chat] = offered; if chat == .main { toldShown = shown; saySince() }; return made
    }

    private func briefBegins(for message: ChatMessage, cause: ChatMessage?, told: ToldThing) -> Date? {
        if let d = Self.briefTimestamp(in: cause?.fields["cause"]) { return d }
        if let d = Self.briefTimestamp(in: message.fields) { return d }
        if let sid = cause?.author.id,
           let next = cards.events.first(where: { $0.automation.id.value == sid })?.automation.next,
           next > message.at { return next }
        if !told.title.isEmpty,
           let next = cards.events.first(where: { $0.automation.sort == .scheduled && $0.automation.title == told.title })?.automation.next,
           next > message.at { return next }
        return nil
    }

    private static func briefTimestamp(in value: JSON?) -> Date? {
        guard let value, !value.isNull else { return nil }
        for k in ["begins_at_ms", "beginsAtMs", "starts_at_ms", "startsAtMs", "event_at_ms", "eventAtMs", "until_ms", "untilMs"] { if let ms = value[k]?.number, ms > 0 { return Date(timeIntervalSince1970: ms / 1000) } }
        for k in ["begins", "starts_at", "startsAt"] {
            if let n = value[k]?.number, n > 0 { return Date(timeIntervalSince1970: n > 1_000_000_000_000 ? n / 1000 : n) }
            if let text = value[k]?.string, !text.isEmpty {
                let p = ISO8601DateFormatter(); p.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
                if let d = p.date(from: text) { return d }; p.formatOptions = [.withInternetDateTime]; if let d = p.date(from: text) { return d }
            }
        }
        return nil
    }

    func piece(of message: ChatMessage, in chat: Chat, isFirst: Bool, among held: [String: ChatMessage] = [:]) -> Item {
        let id = Item.ID(message.id); cards.see(message, as: id); let fields = message.fields
        if let q = fields["question"], !q.isNull {
            let answered = Self.variant(q["answered"]?["answer"]), withdrawn = !(q["withdrawn"]?.isNull ?? true)
            if Self.variant(q["kind"]) == "secret" {
                let detail = Self.detail(of: q), refused = Self.variant(q["outcome"]?["outcome"]) == "failed"
                let state: SecretRequest.State = refused ? .refused(q["outcome"]?["detail"]?.string ?? "") : answered == "filled" ? .kept : answered == "declined" || withdrawn ? .declined : .waiting
                return Item(id: id, at: message.at, .secret(SecretRequest(id: .init(message.id), text: message.text, name: Self.placeNames(detail?["belongsTo"]), manager: Self.secretManager(offeredBy: detail, connected: connectedPasswordManager), state: state)))
            }
            if let asked = Self.connectionAsk(of: message) {
                let (offer, askAgain) = connected.card(asked, of: message.id, text: message.text, site: Self.placeName(asked.address))
                if askAgain { Task { [weak self] in await self?.survey(.server) } }
                return Item(id: id, at: message.at, .connection(offer))
            }
            let choices = (q["answers"]?.array ?? []).enumerated().compactMap { i, a in a["id"]?.string.map { Choice(id: .init($0), title: (a["label"]?.string ?? "").isEmpty ? $0 : a["label"]!.string!, isMain: i == 0) } }
            return Item(id: id, at: message.at, .question(Question(id: .init(message.id), text: message.text, choices: choices, answer: answered.map { .init($0) })))
        }
        var live: [AssistantCore.LiveThing] = []
        if let share = fields["share"], !share.isNull, share["ended"]?.bool != true,
           let shared = (fields["attachments"]?.array ?? []).compactMap({ $0["at"] ?? $0["resource"]?["at"] }).first, let app = shared["app"]?.string {
            live.append(.init(id: .init(message.id), title: shared["reference"]?["label"]?.string ?? message.text, chat: chat, reference: "record:\(app):\(shared["record"]?.string ?? "@tilo:package-primary")", theirsToEnd: message.author.kind == .agent && me != nil && message.actedFor == me,
                              appName: OpenLink.friendlyAppName(app)))
        }
        if live.isEmpty, let view = fields["view"], !view.isNull {
            let apps = (view["reads"]?.array ?? []).compactMap(\.string).map { $0.replacingOccurrences(of: "_", with: " ").capitalized }
            live.append(.init(id: .init(message.id), title: apps.isEmpty ? message.text : apps.joined(separator: ", "), chat: chat, reference: "view:\(message.name):\(message.conversation)", sizesItself: true))
        }
        let author: Message.Author = if message.author.id == me, message.author.kind != .agent { .person } else if case .subAgent(let a) = chat, message.author.id != a.value { .mainAgent(isFirst ? .job : .instruction) } else { .assistant }
        return Item(id: id, at: message.at, .message(Message(
            author, message.text, attachments: TiloFiles.attachments(of: message), live: live,
            keyFault: author == .assistant ? Self.keyFault(of: fields["work"]) : nil,
            turn: author == .assistant ? turns.read(work: fields["work"], words: message.text, of: message.id, began: message.at, going: message.isWorkedOn, now: Date()) : nil,
            answers: answered(by: message, among: held))))
    }

    private func answered(by message: ChatMessage, among held: [String: ChatMessage]) -> Answered? {
        guard let name = message.fields["answers"]?.string, !name.isEmpty else { return nil }
        let piece = held[name]?.id ?? (message.id.split(separator: "/").dropLast().map(String.init) + [name]).joined(separator: "/")
        if let q = message.fields["quoted"], let part = q["text"]?.string, !part.isEmpty {
            return Answered(Item.ID(piece), words: part, isPart: true, span: q["start"]?.number.flatMap { s in q["end"]?.number.map { Int(s)..<max(Int(s), Int($0)) } })
        }
        let words = held[name].map { original in
            guard original.author.id == me, original.author.kind != .agent else { return original.text }
            return Message(.person, original.text, attachments: TiloFiles.attachments(of: original)).text
        }
        return Answered(Item.ID(piece), words: words ?? "")
    }
    static func quote(of answered: Answered) -> JSON? {
        guard answered.isPart, let s = answered.span, s.lowerBound < s.upperBound else { return nil }
        return ["text": .string(Markdown.copied(answered.words)), "start": .number(Double(s.lowerBound)), "end": .number(Double(s.upperBound))]
    }
    static func name(of piece: Item.ID) -> String { piece.value.split(separator: "/").last.map(String.init) ?? piece.value }
    static func quoting(_ answered: Answered, above text: String) -> String { answered.markdownQuoted(above: text) }
    static func keyFault(of work: JSON?) -> Message.KeyFault? {
        guard let cause = work?["failure_cause"], !cause.isNull, let kind = variant(cause["kind"]) else { return nil }
        if kind == "no_provider" { return .noProvider }
        guard ["authentication", "permission_denied", "credits_exhausted"].contains(kind), let id = cause["provider"]?["id"]?.string, !id.isEmpty else { return nil }
        let name = cause["provider"]?["name"]?.string ?? ""; return .key(.init(id), name: name.isEmpty ? id : name)
    }
    private static func detail(of q: JSON) -> JSON? { q["detail"].flatMap { $0.string.flatMap(JSON.init(text:)) ?? ($0.object == nil ? nil : $0) } }

    public func send(_ draft: Draft, to chat: Chat) async throws {
        guard !draft.isEmpty else { return }
        let generation = sessionGen
        await tried(); if chat == .main { await found() }
        try Task.checkCancellation()
        guard generation == sessionGen else { throw SourceProblem.signedOut }
        let to: ChatRecipient
        switch chat {
        case .thread(let id): return try await sendToThread(draft, id: id)
        case .main: guard let recipient else { throw person == nil ? SourceProblem.signedOut : reaches.now == .unreachable ? SourceProblem.unreachable : noAssistant }; to = recipient
        case .subAgent(let a): guard let id = feeds[chat]?.conversation else { throw SourceProblem.refused("This sub-agent has no conversation yet") }; to = ChatRecipient(.conversation, id: id, name: a.value)
        }
        let conversation = feeds[chat]?.conversation ?? (to.kind == .conversation ? to.id : nil)
        try await taken {
            self.sentRecently = ContinuousClock.now.advanced(by: .seconds(30)); self.engine.expectChanges(for: .seconds(30))
            try await self.deliver(draft, to: to, in: conversation, generation: generation)
        }
        sentRecently = ContinuousClock.now.advanced(by: .seconds(30)); engine.expectChanges(for: .seconds(30)); Task { [weak self] in await self?.look() }
    }

    /// Threads and the main conversation share the approved text, attachment
    /// transport and reply fallback. A fileless thread keeps its own ask action.
    func deliver(_ draft: Draft, to recipient: ChatRecipient, in conversation: String?, generation: Int,
                 thread: (actions: ThreadActions, reference: JSON)? = nil) async throws {
        try Task.checkCancellation()
        guard sessionGen == generation else { throw SourceProblem.signedOut }
        let files = try await TiloFiles.carried(draft.files, through: engine)
        try Task.checkCancellation()
        guard sessionGen == generation else { throw SourceProblem.signedOut }
        var words = draft.textForSending
        if let answer = draft.answers, let conversation {
            let keepsAnswers = try await engine.chatKeepsAnswers()
            try Task.checkCancellation()
            guard sessionGen == generation else { throw SourceProblem.signedOut }
            if keepsAnswers {
                return try await engine.chatPost(words, in: conversation, answering: Self.name(of: answer.piece),
                                                 quoted: Self.quote(of: answer), carrying: files)
            }
            words = Self.quoting(answer, above: words)
        }
        if let thread, files.isEmpty {
            try await engine.invoke(thread.actions.ask, on: thread.actions.root,
                                    ["thread": thread.reference, "body": .string(words)], in: thread.actions.mount)
        } else {
            try await engine.chatSend(words, to: recipient, carrying: files)
        }
    }

    public func stopAnswering(in chat: Chat) async throws {
        await tried()
        guard let id = feeds[chat]?.conversation else { if case .open = engine.state { throw noAssistant } else { throw notOpen } }
        try await taken {
            guard case .open = self.engine.state else { throw TiloEngine.Problem.notOpen }
            var read = try await self.engine.chatConversation(id)
            if read == nil { var found: [ChatMessage] = []; for i in try await self.engine.chatLatest(60) { if let m = try await self.engine.chatMessage(i), m.conversation == id { found.append(m) } }; read = found }
            guard let atWork = read?.last(where: \.isWorkedOn) else { throw TiloEngine.Problem.alreadyDone }
            try await self.engine.chatStop(atWork)
        }
    }

    public func stopSharing(_ thing: AssistantCore.LiveThing.ID) async throws { try await taken { try await self.engine.chatStopSharing(thing.value) } }
    public func answer(_ question: Question.ID, with choice: Choice.ID) async throws {
        if let event = EventCards.event(of: question) { return try await answer(event: event, with: choice) }
        try await answer(question.value, choice.value, detail: nil)
    }
    func answer(_ message: String, _ words: String, detail: JSON?) async throws { try await taken { try await self.engine.chatAnswer(message, with: words, detail: detail) } }

    private func secretRequestMeta(for id: SecretRequest.ID) async throws -> (kind: String, belongsTo: [String], username: String) {
        guard let msg = try await engine.chatMessage(id.value), let q = msg.fields["question"], !q.isNull else { throw TiloEngine.Problem.refused(code: "gone", reason: "This question is no longer there") }
        let detail = Self.detail(of: q), belongsTo = (detail?["belongsTo"]?.array ?? []).compactMap(\.string)
        guard !belongsTo.isEmpty else { throw TiloEngine.Problem.refused(code: "no-place", reason: "The question does not say where this secret belongs") }
        return (Self.variant(detail?["kind"]) ?? "value", belongsTo, detail?["username"]?.string ?? "")
    }

    public func keep(_ secret: Secret, for request: SecretRequest.ID) async throws {
        guard !secret.isEmpty else { throw SourceProblem.refused("Nothing was typed") }
        try await taken {
            let meta = try await self.secretRequestMeta(for: request)
            let item = try await self.engine.keepInVault(Protected(secret.handOver()), kind: meta.kind, belongsTo: meta.belongsTo, username: meta.username)
            try await self.answer(request.value, "filled", detail: ["reference": .string(item.reference)])
        }
        await survey(.server)
    }

    static func secretManager(offeredBy detail: JSON?, connected: String?) -> String? {
        guard let c = connected?.trimmingCharacters(in: .whitespacesAndNewlines), !c.isEmpty else { return nil }
        let r = detail?["manager"]?.string?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""; return r.isEmpty ? c : r
    }

    public func fetchSecret(for request: SecretRequest.ID) async throws {
        guard let manager = connectedPasswordManager else { throw SourceProblem.refused("No password manager is connected to Tilo yet") }
        var unsupported = false
        do {
            try await taken {
                let meta = try await self.secretRequestMeta(for: request), fetched: JSON
                do { fetched = try await self.engine.ask(.vault, "fetch", of: "vault", ["kind": .string(meta.kind), "belongsTo": .array(meta.belongsTo.map(JSON.string)), "username": .string(meta.username)]) }
                catch TiloEngine.Problem.refused(let code, _) where Self.offersNone(code) { unsupported = true; throw TiloEngine.Problem.refused(code: code, reason: "\(manager) fetch is not supported by this Tilo server yet. Type the secret into the protected field to save it directly in your vault.") }
                guard let ref = fetched["reference"]?.string, !ref.isEmpty else { throw TiloEngine.Problem.refused(code: "no-reference", reason: "\(manager) returned no vault reference. Type the secret into the protected field to save it directly in your vault.") }
                try await self.answer(request.value, "filled", detail: ["reference": .string(ref)])
            }
            await survey(.server)
        } catch { if unsupported { connectedPasswordManager = nil; await look() }; throw error }
    }

    public func decline(_ request: SecretRequest.ID) async throws { try await answer(request.value, "declined", detail: nil) }

    private static func connectionAsk(of message: ChatMessage) -> ConnectionAsk? {
        guard let q = message.fields["question"], !q.isNull, variant(q["kind"]) == "action" else { return nil }
        return ConnectionAsk(detail: detail(of: q), answered: variant(q["answered"]?["answer"]), outcome: variant(q["outcome"]?["outcome"]), why: q["outcome"]?["detail"]?.string ?? "", withdrawn: !(q["withdrawn"]?.isNull ?? true))
    }
    private func connectionAsk(_ offer: ConnectionOffer.ID) async throws -> ConnectionAsk {
        guard let asked = try await engine.chatMessage(offer.value).flatMap(Self.connectionAsk(of:)) else { throw TiloEngine.Problem.refused(code: "gone", reason: "This question is no longer there") }
        return asked
    }

    public func authenticate(_ offer: ConnectionOffer.ID) async throws -> URL? { try await authenticate(offer, returnTo: "") }
    public func authenticate(_ offer: ConnectionOffer.ID, returnTo: String) async throws -> URL? {
        var page: URL?, failure: (any Error)?; connected.press(offer.value, begins: true)
        do { try await taken { page = try await self.connect(offer, returnTo: returnTo) } } catch { failure = error }
        if failure != nil { connected.pressFailed(offer.value) }; await survey(.server); connected.press(offer.value, begins: false)
        if let failure { throw failure }; return page
    }

    private func connect(_ offer: ConnectionOffer.ID, returnTo: String) async throws -> URL? {
        var asked = try await connectionAsk(offer); if asked.waits { try await answer(offer.value, "allow", detail: nil) }
        let patient = ContinuousClock.now + connected.patience
        while !asked.added {
            if asked.failed { throw TiloEngine.Problem.refused(code: "failed", reason: asked.why.isEmpty ? "Tilo could not connect this service" : asked.why) }
            if asked.withdrawn || (asked.answered != nil && asked.answered != "allow") { throw TiloEngine.Problem.refused(code: "settled", reason: "This question no longer waits for an answer") }
            guard ContinuousClock.now < patient else { throw TiloEngine.Problem.refused(code: "not-yet", reason: "Tilo has not connected this service yet. Try again in a moment.") }
            try await Task.sleep(for: .milliseconds(250)); asked = try await connectionAsk(offer)
        }
        guard let kept = try await engine.connections().first(where: { $0.address == asked.address }) else { throw TiloEngine.Problem.refused(code: "gone", reason: "This service is no longer among your connections") }
        guard kept.needsSignIn else { return nil }
        let page = try await engine.beginSignIn(to: kept.id, returnTo: returnTo); connected.signingIn[offer] = kept.id; return page
    }

    public func signedIn(_ offer: ConnectionOffer.ID, at returned: URL) async throws {
        guard let c = connected.signingIn[offer] else { throw SourceProblem.refused(Self.signInBeganElsewhere) }
        var failure: (any Error)?
        do { try await taken { try await self.engine.finishSignIn(to: c, returned: Protected(returned.absoluteString)) }; connected.signingIn.removeValue(forKey: offer) } catch { failure = error }
        await survey(.server); if let failure { throw failure }
    }
    static let signInBeganElsewhere = "That sign-in began in another session, so this one could not finish it. Your connection is still in your workspace: ask your assistant for it again, and sign in from that card."

    public func decline(_ offer: ConnectionOffer.ID) async throws {
        guard let asked = try await takenValue({ try await self.connectionAsk(offer) }) else { return }
        if asked.waits { return try await answer(offer.value, "deny", detail: nil) }
        guard asked.added else { throw SourceProblem.refused("This question no longer waits for an answer") }
        connected.signingIn[offer] = nil; var failure: (any Error)?
        do {
            try await taken {
                guard let kept = try await self.engine.connections().first(where: { $0.address == asked.address }), kept.state == "needs-sign-in" else { return }
                try await self.engine.removeConnection(kept.id); self.connected.readAgain(for: offer.value)
            }
        } catch { failure = error }
        await survey(.server); if let failure { throw failure }
    }

    public func file(of attachment: Attachment.ID) async throws -> URL {
        let fetched: URL?
        do {
            fetched = try await takenValue {
                guard try await self.engine.linkIsOffered() else { throw SourceProblem.refused(TiloFiles.cannotOpen) }
                return try await TiloFiles.fetch(attachment, through: self.engine, by: self.download)
            }
        } catch SourceProblem.unreachable {
            if case .open = engine.state, let cut = attachment.value.lastIndex(of: "#") {
                do { _ = try await engine.chatMessage(String(attachment.value[..<cut])) } catch TiloEngine.Problem.refused { throw SourceProblem.refused("This file is no longer in the conversation") } catch {}
            }
            throw SourceProblem.unreachable
        }
        guard let fetched else { if case .open = engine.state { throw SourceProblem.unreachable } else { throw notOpen } }
        return fetched
    }
}
