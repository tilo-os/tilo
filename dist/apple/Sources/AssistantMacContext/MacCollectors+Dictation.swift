#if os(macOS)
import Foundation
import TiloLive

/// Local collectors for Wispr Flow (`flow.sqlite`) and Superwhisper (`recordings/*/meta.json`).
extension MacContextScraper {
    public struct DictationExtraction: Sendable {
        public var messageThreads: [DeviceMessageThreadPayload] = []
        public var notes: [DeviceNotePayload] = []
        public var reminders: [DeviceReminderPayload] = []
    }

    private static let dictationSkipApps = [
        "1password", "bitwarden", "keychain", "passwords", "keepass", "dashlane", "lastpass", "so.tilo.assistant",
    ]
    private static let dictationAppMap: [(String, String)] = [
        ("slack", "Slack"), ("mobilesms", "Messages"), ("messages", "Messages"), ("whatsapp", "WhatsApp"),
        ("cursor", "Cursor"), ("vscode", "VS Code"), ("t3code", "T3 Code"), ("t3.code", "T3 Code"), ("t3-code", "T3 Code"),
        ("codex", "Codex"), ("claude", "Claude"), ("chatgpt", "ChatGPT"), ("linear", "Linear"),
        ("notion", "Notion"), ("obsidian", "Obsidian"), ("discord", "Discord"), ("telegram", "Telegram"), ("signal", "Signal"),
    ]
    private static let browserTokens = ["chrome", "safari", "arc", "firefox", "brave", "dia"]

    public static func collectVoiceDictation(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> DictationExtraction {
        var result = DictationExtraction()
        collectWisprFlow(homeDirectory: homeDirectory, now: now, into: &result)
        collectSuperwhisper(homeDirectory: homeDirectory, now: now, into: &result)
        return result
    }

    private static func groupDictations(
        _ entries: [(app: String, iso: String, line: String)],
        service: String,
        handlePrefix: String,
        maxSnippets: Int,
        maxThreads: Int
    ) -> [DeviceMessageThreadPayload] {
        var byApp: [String: (lastIso: String, count: Int, snippets: [String])] = [:]
        for item in entries {
            var agg = byApp[item.app] ?? (item.iso, 0, [])
            agg.count += 1
            if item.iso > agg.lastIso { agg.lastIso = item.iso }
            if agg.snippets.count < maxSnippets && !agg.snippets.contains(item.line) { agg.snippets.append(item.line) }
            byApp[item.app] = agg
        }
        return byApp.sorted { $0.value.lastIso > $1.value.lastIso }.prefix(maxThreads).map { app, agg in
            DeviceMessageThreadPayload(
                contactName: "Dictated in \(app)",
                handle: "\(handlePrefix):\(app.lowercased())",
                service: service,
                isGroup: false,
                messageCount30d: agg.count,
                lastMessageIso: MacContextScrubber.cleanText(agg.lastIso, maxChars: 32),
                recentSnippets: agg.snippets
            )
        }
    }

    private static func collectWisprFlow(homeDirectory: URL, now: Date, into out: inout DictationExtraction) {
        let dbPath = homeDirectory.appendingPathComponent("Library/Application Support/Wispr Flow/flow.sqlite").path
        SQLiteSnapshot.with(dbPath) { snap in
            let cutoffPrefix = MacIO.dayISO(now.addingTimeInterval(-60 * 86_400))

            // 1. History (never reads audio, screenshot, or textboxContents)
            if snap.hasTable("History") {
                let c = snap.tableColumns("History")
                let sql = """
                    SELECT COALESCE(\(SQLiteSnapshot.col(c, "editedtext", "NULLIF(TRIM(COALESCE(editedText, '')), '')", fallback: "NULL")),
                                    \(SQLiteSnapshot.col(c, "formattedtext", "NULLIF(TRIM(COALESCE(formattedText, '')), '')", fallback: "NULL")),
                                    \(SQLiteSnapshot.col(c, "asrtext", "NULLIF(TRIM(COALESCE(asrText, '')), '')", fallback: "NULL")), ''),
                           \(SQLiteSnapshot.col(c, "timestamp", "COALESCE(timestamp, '')")),
                           \(SQLiteSnapshot.col(c, "app", "COALESCE(app, '')")),
                           \(SQLiteSnapshot.col(c, "url", "COALESCE(url, '')")),
                           \(SQLiteSnapshot.col(c, "numwords", "COALESCE(numWords, 0)", fallback: "0"))
                    FROM History
                    WHERE \(c.contains("timestamp") ? "timestamp >= '\(cutoffPrefix)'" : "1=1")
                      \(SQLiteSnapshot.clause(c, "isarchived", "AND (isArchived IS NULL OR isArchived = 0)"))
                    ORDER BY \(c.contains("timestamp") ? "timestamp" : "ROWID") DESC LIMIT 260
                    """
                let items = snap.queryMap(sql) { row -> (String, String, String)? in
                    let raw = row.trimmed(0), words = row.int64(4), appRaw = row.trimmed(2), low = appRaw.lowercased()
                    guard raw.count >= 12, !(words > 0 && words < 3),
                          !dictationSkipApps.contains(where: low.contains),
                          let clean = MacContextScrubber.cleanMessageSnippet(raw, maxChars: 280) else { return nil }
                    let ts = row.string(1) ?? "", day = String(ts.prefix(10)), url = row.string(3) ?? ""
                    let app = friendlyDictationApp(appRaw, domain: url.isEmpty ? nil : MacContextScrubber.sanitizeURL(url)?.domain)
                    return (app, ts, day.isEmpty ? "Me: \(clean)" : "Me [\(day)]: \(clean)")
                }
                out.messageThreads.append(contentsOf: groupDictations(items, service: "Wispr Flow", handlePrefix: "wispr", maxSnippets: 10, maxThreads: 16))
            }

            // 2. Meetings
            if snap.hasTable("Meetings") {
                let c = snap.tableColumns("Meetings")
                let modExpr = SQLiteSnapshot.col(c, "modifiedat", "COALESCE(modifiedAt, '')")
                let sql = """
                    SELECT COALESCE(title, ''), \(modExpr), \(SQLiteSnapshot.col(c, "participantnames", "COALESCE(participantNames, '')")),
                           COALESCE(\(SQLiteSnapshot.col(c, "deliveredsummary", "NULLIF(TRIM(COALESCE(deliveredSummary, '')), '')", fallback: "NULL")),
                                    \(SQLiteSnapshot.col(c, "summary", "NULLIF(TRIM(COALESCE(summary, '')), '')", fallback: "NULL")),
                                    \(SQLiteSnapshot.col(c, "summarypreview", "NULLIF(TRIM(COALESCE(summaryPreview, '')), '')", fallback: "NULL")),
                                    \(SQLiteSnapshot.col(c, "notes", "NULLIF(TRIM(COALESCE(notes, '')), '')", fallback: "NULL")), '')
                    FROM Meetings
                    WHERE LENGTH(TRIM(COALESCE(title, ''))) > 0
                      \(SQLiteSnapshot.clause(c, "isdeleted", "AND COALESCE(isDeleted, 0) = 0"))
                      \(SQLiteSnapshot.clause(c, "istourdemo", "AND COALESCE(isTourDemo, 0) = 0"))
                      \(SQLiteSnapshot.clause(c, "contentwithheld", "AND COALESCE(contentWithheld, 0) = 0"))
                    ORDER BY \(modExpr) DESC LIMIT 20
                    """
                out.notes.append(contentsOf: snap.queryMap(sql) { row -> DeviceNotePayload? in
                    let title = row.clean(0, maxChars: 120), parts = row.clean(2, maxChars: 140)
                    guard !title.isEmpty else { return nil }
                    let body = (parts.isEmpty ? "" : "Participants: \(parts). ") + (row.string(3) ?? "")
                    return DeviceNotePayload(
                        title: title, folder: "Wispr Flow Meetings", modifiedIso: row.clean(1, maxChars: 32),
                        excerpt: MacContextScrubber.cleanMessageSnippet(body, maxChars: 1200) ?? ""
                    )
                })
            }

            // 3. Notes
            if snap.hasTable("Notes") {
                let c = snap.tableColumns("Notes")
                let modExpr = SQLiteSnapshot.col(c, "modifiedat", "COALESCE(modifiedAt, '')")
                let sql = """
                    SELECT COALESCE(title, ''), \(modExpr),
                           COALESCE(NULLIF(TRIM(\(SQLiteSnapshot.col(c, "content", "COALESCE(content, '')"))), ''),
                                    \(SQLiteSnapshot.col(c, "contentpreview", "COALESCE(contentPreview, '')")), '')
                    FROM Notes WHERE 1=1 \(SQLiteSnapshot.clause(c, "isdeleted", "AND COALESCE(isDeleted, 0) = 0"))
                    ORDER BY \(SQLiteSnapshot.clause(c, "pinned", "COALESCE(pinned, 0) DESC, "))\(modExpr) DESC LIMIT 20
                    """
                out.notes.append(contentsOf: snap.queryMap(sql) { row -> DeviceNotePayload? in
                    let excerpt = MacContextScrubber.cleanMessageSnippet(row.string(2) ?? "", maxChars: 1000) ?? ""
                    let rawTitle = row.clean(0, maxChars: 120)
                    let title = rawTitle.isEmpty ? String(excerpt.prefix(60)) : rawTitle
                    guard !title.isEmpty else { return nil }
                    return DeviceNotePayload(title: title, folder: "Wispr Flow Notes", modifiedIso: row.clean(1, maxChars: 32), excerpt: excerpt)
                })
            }

            // 4. Dictionary
            if snap.hasTable("Dictionary") {
                let c = snap.tableColumns("Dictionary")
                let sql = """
                    SELECT COALESCE(phrase, ''), \(SQLiteSnapshot.col(c, "replacement", "COALESCE(replacement, '')"))
                    FROM Dictionary WHERE LENGTH(TRIM(COALESCE(phrase, ''))) > 0
                    ORDER BY \(c.contains("frequencyused") ? "COALESCE(frequencyUsed, 0) DESC" : "ROWID DESC") LIMIT 45
                    """
                var terms: [String] = []
                snap.query(sql) { row in
                    let p = row.clean(0, maxChars: 50), r = row.clean(1, maxChars: 50)
                    let term = (!r.isEmpty && r != p) ? "\(p) -> \(r)" : p
                    if !term.isEmpty && !terms.contains(term) { terms.append(term) }
                }
                if !terms.isEmpty {
                    out.notes.append(DeviceNotePayload(
                        title: "Personal Vocabulary (Wispr Flow)", folder: "Wispr Flow",
                        modifiedIso: MacIO.iso(now), excerpt: "Custom terms, names & projects: " + terms.joined(separator: ", ")
                    ))
                }
            }

            // 5. Todos
            if snap.hasTable("Todos") {
                let c = snap.tableColumns("Todos")
                let modExpr = SQLiteSnapshot.col(c, "modifiedat", "COALESCE(modifiedAt, '')")
                let sql = """
                    SELECT COALESCE(title, ''), \(SQLiteSnapshot.col(c, "status", "COALESCE(status, 'open')", fallback: "'open'")), \(modExpr)
                    FROM Todos WHERE LENGTH(TRIM(COALESCE(title, ''))) > 0
                      \(SQLiteSnapshot.clause(c, "isdeleted", "AND COALESCE(isDeleted, 0) = 0"))
                      \(SQLiteSnapshot.clause(c, "isarchived", "AND COALESCE(isArchived, 0) = 0"))
                    ORDER BY \(modExpr) DESC LIMIT 50
                    """
                out.reminders.append(contentsOf: snap.queryMap(sql) { row -> DeviceReminderPayload? in
                    let title = row.clean(0, maxChars: 140)
                    guard !title.isEmpty else { return nil }
                    let st = row.trimmed(1).lowercased()
                    return DeviceReminderPayload(
                        title: title, list: "Wispr Flow", dueIso: "", priority: 0,
                        completed: st == "done" || st == "completed" || st == "closed", notesExcerpt: ""
                    )
                })
            }
        }
    }

    private static func friendlyDictationApp(_ rawApp: String, domain: String?) -> String {
        let low = rawApp.lowercased()
        let base: String
        if low.isEmpty { base = domain ?? "General" }
        else if low.contains("mail") && !low.contains("gmail") { base = "Mail" }
        else if browserTokens.contains(where: low.contains) { base = domain ?? "Browser" }
        else if let hit = dictationAppMap.first(where: { low.contains($0.0) }) { base = hit.1 }
        else if rawApp.contains(".") { base = rawApp.split(separator: ".").last.map(String.init) ?? rawApp }
        else { base = rawApp }
        return MacContextScrubber.cleanText(base, maxChars: 42)
    }

    private static func collectSuperwhisper(homeDirectory: URL, now: Date, into out: inout DictationExtraction) {
        let root = homeDirectory.appendingPathComponent("Documents/superwhisper/recordings", isDirectory: true)
        guard let dirs = try? FileManager.default.contentsOfDirectory(
            at: root, includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey], options: [.skipsHiddenFiles]
        ) else { return }
        let cutoff = now.addingTimeInterval(-60 * 86_400)
        var entries: [(date: Date, app: String, text: String)] = []
        for dir in dirs.prefix(200) {
            let meta = dir.appendingPathComponent("meta.json")
            guard let mod = (try? meta.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate), mod >= cutoff,
                  let obj = MacIO.readJSON(meta, maxBytes: 256 * 1024) else { continue }
            let llm = (obj["llmResult"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let raw = llm.isEmpty ? ((obj["result"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") : llm
            guard raw.count >= 12, let clean = MacContextScrubber.cleanMessageSnippet(raw, maxChars: 280) else { continue }
            let app = MacContextScrubber.cleanText((obj["appName"] as? String) ?? "General", maxChars: 40)
            let low = app.lowercased()
            guard !dictationSkipApps.contains(where: low.contains) else { continue }
            entries.append((mod, app.isEmpty ? "General" : app, clean))
        }
        guard !entries.isEmpty else { return }
        let mapped = entries.sorted { $0.date > $1.date }.prefix(120).map {
            ($0.app, MacIO.iso($0.date), "Me [\(MacIO.dayISO($0.date))]: \($0.text)")
        }
        out.messageThreads.append(contentsOf: groupDictations(mapped, service: "Superwhisper", handlePrefix: "superwhisper", maxSnippets: 8, maxThreads: 10))
    }
}
#endif
