#if os(macOS)
import AssistantCore
import AssistantMacContext
import CryptoKit
import Foundation

/// One reviewed value and its local, non-transferable way to check that value.
/// Neither a title nor a citation returned by a model can select a new source.
@MainActor
struct DesktopSnapshotSource {
    let observation: SnapshotObservation
    let isCurrent: @MainActor () -> Bool

    func current() -> SnapshotObservation? { isCurrent() ? observation : nil }
}

@MainActor
enum DesktopSnapshotSources {
    static func owner(of model: AssistantModel) -> Person? {
        guard let owner = model.person, !owner.id.value.isEmpty, let workspace = owner.workspaceID,
              !workspace.isEmpty, model.reach == .reachable, model.setup == .ready, !model.joinStops,
              !model.standsFromSnapshot else { return nil }
        return owner
    }

    /// The title and identity of the exact editor are observable. Card previews
    /// can be older than the document and cannot describe unsaved edits.
    static func resource(_ thing: LiveThing, document: ActiveDocument) -> SnapshotObservation? {
        let ref = document.reference
        guard ref.utf8.count <= 512, OpenLink.accepts(reference: ref) else { return nil }
        let segments = ref.split(separator: ":", maxSplits: 2)
        guard segments.count == 3, segments[0] == "record", segments[2] != OpenLink.primaryRecord,
              ref == thing.reference || thing.reference == "record:\(segments[1]):" + OpenLink.primaryRecord,
              segments[2].allSatisfy({ $0.isLetter || $0.isNumber || "_.:-/".contains($0) }),
              !segments[2].contains(".."), !segments[2].contains("//"),
              !segments[1].split(separator: ".").contains(where: {
                  ["browser", "passwords", "password-manager", "vault", "authenticator", "keychain"].contains(String($0))
              }), safe(ref), safe(thing.title), !CaptureWindow.privateTitle(thing.title) else { return nil }
        let app = String(segments[1])
        let name = DesktopApp.all.first { $0.id == app }?.name ?? OpenLink.friendlyAppName(app)
        let title = LiveThing.sanitizedTitle(thing.called)
        guard !title.isEmpty, title.utf8.count <= 512, name.utf8.count <= 128, safe(title) else { return nil }
        return SnapshotObservation(id: "r_" + UUID().uuidString, kind: "resource",
                                   label: name + " · Open document title", text: title,
                                   partial: true, atMs: document.atMs, reference: ref)
    }

    /// Read only confirmed direct messages in the current chat. A previous
    /// answer can summarize excluded material even with no quotation marks.
    static func conversation(model: AssistantModel, chat: Chat, request: String,
                             observations: [SnapshotObservation]) -> [DesktopSnapshotSource] {
        guard let person = owner(of: model), model.conversation(chat).isLoaded,
              let feed = model.source.snapshotMessages(in: chat, owner: person) else { return [] }
        let references = Set(observations.filter { $0.kind == "resource" && !$0.id.hasPrefix("h_") }.compactMap(\.reference))
        let clues = Set(terms(request: request, observations: observations))
        guard !references.isEmpty || !clues.isEmpty else { return [] }

        let now = Date(), session = feed.session, visible = model.conversation(chat).items.suffix(24)
        func related(_ excerpt: Excerpt) -> Bool {
            if let link = excerpt.link {
                return references.contains(link)
            }
            let shared = clues.intersection(words(in: excerpt.text))
            return shared.count >= 2 || shared.contains(where: isIdentifier)
        }
        var sources: [DesktopSnapshotSource] = []
        var seen = Set<String>()
        func latest(in items: [Item], at now: Date) -> Excerpt? {
            for item in items.reversed() {
                if let excerpt = Excerpt(item, chat: chat, now: now), related(excerpt) { return excerpt }
            }
            return nil
        }
        let newest = latest(in: feed.items, at: now)
        for item in feed.items.reversed() {
            guard visible.contains(item), let excerpt = Excerpt(item, chat: chat, now: now), related(excerpt) else { continue }
            guard seen.insert(excerpt.text).inserted else { continue }
            let observation = SnapshotObservation(id: "c_" + UUID().uuidString, kind: "conversation",
                label: "You · Current chat", text: excerpt.text, partial: excerpt.partial,
                atMs: Int64((excerpt.date.timeIntervalSince1970 * 1_000).rounded()), reference: excerpt.link)
            sources.append(DesktopSnapshotSource(observation: observation) { [weak model] in
                guard let model, owner(of: model) == person, model.conversation(chat).isLoaded,
                      let current = model.source.snapshotMessages(in: chat, owner: person), current.session == session,
                      let item = current.items.first(where: { $0.id == excerpt.id }),
                      model.conversation(chat).items.suffix(24).contains(item) else { return false }
                let now = Date()
                return Excerpt(item, chat: chat, now: now) == excerpt && latest(in: current.items, at: now) == newest
            })
            if sources.count == 2 { break }
        }
        return sources.reversed()
    }

    /// Check the full original on re-read, even when only the opening passage
    /// fits. Do not retain its omitted text, attachments or live card contents.
    private struct Excerpt: Equatable {
        let id: Item.ID
        let date: Date
        let text: String
        let partial: Bool
        let link: String?
        let revision: SHA256.Digest

        @MainActor init?(_ item: Item, chat: Chat, now: Date) {
            guard (0...86_400).contains(now.timeIntervalSince(item.at)),
                  !item.id.value.isEmpty, !item.id.value.hasPrefix(AssistantModel.Sent.prefix),
                  item.task == nil, item.activity == nil, case .message(let message) = item.content,
                  message.author == .person, message.turn == nil, message.keyFault == nil,
                  message.answers == nil, message.windowReference == nil, message.attachments.isEmpty,
                  message.live.count <= 1, message.live.allSatisfy({ $0.chat == chat }),
                  DesktopSnapshotSources.safe(message.text) else { return nil }
            id = item.id
            date = item.at
            link = message.live.first?.reference
            revision = SHA256.hash(data: Data(message.text.utf8))
            let body = message.text.trimmingCharacters(in: .whitespacesAndNewlines)
            var remaining = 896
            text = String(body.prefix { character in
                remaining -= character.utf8.count
                return remaining >= 0
            })
            guard !text.isEmpty else { return nil }
            partial = text.utf8.count != body.utf8.count
        }
    }

    /// An exact editor identity disambiguates documents that share a title.
    /// Only a verified local resource can supply a typed lookup address.
    static func query(request: String, observations: [SnapshotObservation]) -> String {
        let chosen = terms(request: request, observations: [])
        if !chosen.isEmpty { return chosen.joined(separator: " ") }
        if observations.count == 1, let item = observations.first, let exact = resourceQuery(item) { return exact }
        return terms(request: "", observations: observations).joined(separator: " ")
    }

    static func resourceQuery(_ item: SnapshotObservation) -> String? {
        guard let reference = item.reference, safe(reference) else { return nil }
        return item.savedRecord
    }

    /// A short suggestion for a separate, opt-in lookup. Never feed history,
    /// nearby apps or previous assessments back into it.
    private static func terms(request: String, observations: [SnapshotObservation]) -> [String] {
        var fields = [request]
        for item in observations.prefix(12) where !item.id.hasPrefix("h_") {
            switch item.kind {
            case "resource", "pasted": fields.append(item.text)
            case "window":
                // Strip the application name from a standard window heading.
                if safe(item.label) { fields.append(item.label.components(separatedBy: " — ").last ?? "") }
                fields.append(item.text)
            default: continue
            }
        }
        for field in fields where safe(field) {
            let terms = words(in: field)
            if let identifier = terms.first(where: isIdentifier) { return [identifier] }
            if terms.count >= 2 { return Array(terms.prefix(4)) }
        }
        return []
    }

    /// Reject the whole field before splitting, including malformed old
    /// disclosures, reply fallbacks, credentials and multi-line key material.
    private static func safe(_ raw: String) -> Bool {
        guard !raw.isEmpty, raw.utf8.count <= 6_144,
              !raw.contains(">"), !raw.contains("://"), !raw.contains("@"),
              !raw.localizedCaseInsensitiveContains("Window context from Tilo"),
              !raw.localizedCaseInsensitiveContains("Tilo live view ·"),
              !raw.localizedCaseInsensitiveContains("[redacted]"),
              raw.range(of: #"(?i)\b(password|passwd|pwd|passcode|passphrase|pin|otp|secret|bearer|credentials?|token|authorization|api[ _-]?key|private[ _-]?key|recovery[ _-]?phrase)\b"#,
                        options: .regularExpression) == nil,
              let clean = MacContextScrubber.cleanMessageSnippet(raw, maxChars: 6_144) else { return false }
        return !clean.contains("[redacted]")
    }

    private static let generic: Set<String> = [
        "about", "after", "again", "also", "another", "assistant", "before", "button", "cancel", "chat",
        "check", "click", "close", "complete", "context", "continue", "could", "current", "document", "draft",
        "edit", "email", "field", "file", "files", "find", "finish", "focused", "folder", "from", "group",
        "header", "heading", "help", "here", "history", "image", "input", "label", "link", "list",
        "into", "item", "just", "last", "latest", "look", "make", "menu", "message", "more", "name", "need",
        "next", "notes", "only", "open", "page", "partial", "paste", "pasted", "pictured", "please", "project",
        "recent", "review", "save", "screen", "search", "select", "selected", "selection", "send", "should",
        "show", "some", "something", "start", "status", "task", "text", "that", "their", "there", "these",
        "they", "thing", "this", "title", "tilo", "today", "toolbar", "untitled", "update", "view", "want",
        "what", "when", "where", "which", "window", "with", "work", "working", "workspace", "would", "your",
        "arbeit", "bitte", "datei", "diese", "diesem", "dieser", "dieses", "dokument", "eine", "einen",
        "fenster", "fortsetzen", "hier", "jetzt", "kannst", "machen", "meine", "meiner", "soll", "weiter"
    ]

    nonisolated private static func isIdentifier(_ token: String) -> Bool {
        token.wholeMatch(of: /[a-z]{2,8}-[0-9]{1,6}/) != nil
    }

    private static func words(in text: String) -> [String] {
        var result: [String] = [], seen = Set<String>()
        for raw in text.split(whereSeparator: \.isWhitespace) {
            let token = raw.trimmingCharacters(in: .punctuationCharacters).lowercased()
            guard token.utf8.count <= 48, !generic.contains(token), seen.insert(token).inserted,
                  isIdentifier(token) || (!raw.hasPrefix("AX") && (4...24).contains(token.count)
                                          && token.allSatisfy(\.isLetter)) else { continue }
            result.append(token)
        }
        return result
    }
}
#endif
