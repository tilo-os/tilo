#if os(macOS)
import Foundation
import TiloLive

/// Workflow collectors: Things 3, Obsidian, Bear, Granola, open browser tabs, Mac call history, Notification Center.
extension MacContextScraper {
    private static let notifSkipPrefixes = [
        "com.apple.mobileSMS", "com.apple.mail", "com.apple.iCal", "com.apple.reminders",
        "com.apple.FaceTime", "net.whatsapp.WhatsApp", "com.apple.System", "com.apple.controlcenter",
        "com.apple.ScreenTime", "com.apple.SoftwareUpdate", "so.tilo.",
    ]
    private static let notifAppMap: [(String, String)] = [
        ("slack", "Slack"), ("discord", "Discord"), ("telegram", "Telegram"), ("signal", "Signal"),
        ("teams", "Microsoft Teams"), ("linear", "Linear"), ("notion", "Notion"), ("figma", "Figma"),
        ("linkedin", "LinkedIn"), ("spark", "Spark Mail"), ("superhuman", "Superhuman"), ("mimestream", "Mimestream"),
    ]

    public static func collectThingsTasks(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceReminderPayload] {
        guard let dbPath = findThingsDatabase(homeDirectory: homeDirectory) else { return [] }
        return SQLiteSnapshot.with(dbPath, default: []) { snap in
            guard snap.hasTable("TMTask") else { return [] }
            var containers: [String: String] = [:]
            let loadNames = { (sql: String) in
                snap.query(sql) { row in
                    let id = row.string(0) ?? "", title = row.clean(1, maxChars: 48)
                    if !id.isEmpty, !title.isEmpty { containers[id] = title }
                }
            }
            if snap.hasTable("TMArea") { loadNames("SELECT COALESCE(uuid, ''), COALESCE(title, '') FROM TMArea") }
            loadNames("SELECT COALESCE(uuid, ''), COALESCE(title, '') FROM TMTask WHERE type = 1 AND COALESCE(trashed, 0) = 0")

            let c = snap.tableColumns("TMTask")
            let stopExpr = SQLiteSnapshot.col(c, "stopdate", "COALESCE(stopDate, 0)", fallback: "0")
            let sql = """
                SELECT COALESCE(title, ''), status,
                       \(SQLiteSnapshot.col(c, "deadline", "COALESCE(deadline, 0)", fallback: "0")), \(stopExpr),
                       \(SQLiteSnapshot.col(c, "project", "COALESCE(project, '')")),
                       \(SQLiteSnapshot.col(c, "area", "COALESCE(area, '')")),
                       \(SQLiteSnapshot.col(c, "notes", "COALESCE(notes, '')"))
                FROM TMTask
                WHERE type = 0 AND COALESCE(trashed, 0) = 0
                  AND (status = 0 OR (status = 3 AND \(stopExpr) >= \(now.timeIntervalSince1970 - 14 * 86_400)))
                ORDER BY status ASC, \(c.contains("usermodificationdate") ? "COALESCE(userModificationDate, 0)" : "ROWID") DESC LIMIT 100
                """
            return Array(snap.queryMap(sql) { row -> DeviceReminderPayload? in
                let title = row.clean(0, maxChars: 140)
                guard !title.isEmpty else { return nil }
                let container = containers[row.string(4) ?? ""] ?? containers[row.string(5) ?? ""] ?? "Inbox"
                return DeviceReminderPayload(
                    title: title, list: "Things: \(container)", dueIso: decodeThingsDate(row.int64(2)),
                    priority: 0, completed: row.int64(1) == 3,
                    notesExcerpt: MacContextScrubber.cleanMessageSnippet(row.string(6) ?? "", maxChars: 240) ?? ""
                )
            }.prefix(80))
        }
    }

    private static func findThingsDatabase(homeDirectory: URL) -> String? {
        let fm = FileManager.default
        let container = homeDirectory.appendingPathComponent("Library/Group Containers/JLMPQHK86H.com.culturedcode.ThingsMac", isDirectory: true)
        for entry in ((try? fm.contentsOfDirectory(atPath: container.path)) ?? []).sorted().reversed() where entry.hasPrefix("ThingsData-") {
            let db = container.appendingPathComponent("\(entry)/Things Database.thingsdatabase/main.sqlite").path
            if fm.isReadableFile(atPath: db) { return db }
        }
        let legacy = container.appendingPathComponent("Things Database.thingsdatabase/main.sqlite").path
        return fm.isReadableFile(atPath: legacy) ? legacy : nil
    }

    private static func decodeThingsDate(_ raw: Int64) -> String {
        guard raw > 0 else { return "" }
        if raw > 1_000_000_000 && raw < 4_000_000_000 { return MacIO.iso(Date(timeIntervalSince1970: Double(raw))) }
        let y = Int((raw >> 16) & 0x7FF), m = Int((raw >> 12) & 0xF), d = Int((raw >> 7) & 0x1F)
        return ((2000...2100).contains(y) && (1...12).contains(m) && (1...31).contains(d)) ? String(format: "%04d-%02d-%02d", y, m, d) : ""
    }

    public static func collectKnowledgeNotes(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceNotePayload] {
        collectObsidianNotes(homeDirectory: homeDirectory, now: now)
            + collectBearNotes(homeDirectory: homeDirectory)
            + collectGranolaLocalMeetings(homeDirectory: homeDirectory)
    }

    public static func collectObsidianNotes(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceNotePayload] {
        guard let json = MacIO.readJSON(homeDirectory.appendingPathComponent("Library/Application Support/obsidian/obsidian.json")),
              let vaults = json["vaults"] as? [String: [String: Any]] else { return [] }
        let fm = FileManager.default, cutoff = now.addingTimeInterval(-60 * 86_400)
        var candidates: [(date: Date, vault: String, url: URL)] = []
        for (_, info) in vaults {
            guard let rawPath = info["path"] as? String, !rawPath.isEmpty else { continue }
            let vaultURL = URL(fileURLWithPath: rawPath, isDirectory: true)
            let vaultName = MacContextScrubber.cleanText(vaultURL.lastPathComponent, maxChars: 36)
            guard fm.fileExists(atPath: vaultURL.path),
                  let enumerator = fm.enumerator(at: vaultURL, includingPropertiesForKeys: [.isDirectoryKey, .contentModificationDateKey, .fileSizeKey], options: [.skipsHiddenFiles, .skipsPackageDescendants]) else { continue }
            var inspected = 0
            while let item = enumerator.nextObject() as? URL {
                inspected += 1; if inspected > 600 { break }
                let low = item.lastPathComponent.lowercased()
                if low.hasPrefix(".") || low == "templates" || low == "attachments" { enumerator.skipDescendants(); continue }
                guard item.pathExtension.lowercased() == "md", !MacIO.isSensitiveFileName(low),
                      let v = try? item.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
                      let mod = v.contentModificationDate, mod >= cutoff,
                      let sz = v.fileSize, sz > 0, sz <= 256 * 1024 else { continue }
                candidates.append((mod, vaultName, item))
            }
        }
        return candidates.sorted { $0.date > $1.date }.prefix(20).compactMap { entry -> DeviceNotePayload? in
            guard let text = try? String(contentsOf: entry.url, encoding: .utf8) else { return nil }
            let lines = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
            let open = lines.filter { $0.hasPrefix("- [ ] ") || $0.hasPrefix("* [ ] ") }.prefix(8)
            let done = lines.filter { $0.hasPrefix("- [x] ") || $0.hasPrefix("- [X] ") }.prefix(4)
            let combined = (open.isEmpty ? "" : "Open tasks: \(open.joined(separator: " | "))\n")
                + (done.isEmpty ? "" : "Completed: \(done.joined(separator: " | "))\n") + text
            let title = MacContextScrubber.cleanText(entry.url.deletingPathExtension().lastPathComponent, maxChars: 120)
            guard !title.isEmpty, let excerpt = MacContextScrubber.cleanMessageSnippet(combined, maxChars: 1000) else { return nil }
            return DeviceNotePayload(title: title, folder: "Obsidian/\(entry.vault)", modifiedIso: MacIO.iso(entry.date), excerpt: excerpt)
        }
    }

    public static func collectBearNotes(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> [DeviceNotePayload] {
        let dbPath = homeDirectory.appendingPathComponent("Library/Group Containers/9K33E3U3T4.net.shinyfrog.bear/Application Data/database.sqlite").path
        return SQLiteSnapshot.with(dbPath, default: []) { snap in
            guard snap.hasTable("ZSFNOTE") else { return [] }
            let sql = """
                SELECT COALESCE(ZTITLE, ''), COALESCE(ZTEXT, ''), COALESCE(ZMODIFICATIONDATE, 0)
                FROM ZSFNOTE
                WHERE COALESCE(ZTRASHED, 0) = 0 AND COALESCE(ZARCHIVED, 0) = 0 AND COALESCE(ZENCRYPTED, 0) = 0
                ORDER BY ZMODIFICATIONDATE DESC LIMIT 25
                """
            return snap.queryMap(sql) { row -> DeviceNotePayload? in
                let title = row.clean(0, maxChars: 120)
                guard !title.isEmpty else { return nil }
                let mod = row.double(2)
                return DeviceNotePayload(
                    title: title, folder: "Bear",
                    modifiedIso: mod > 0 ? MacIO.iso(MacIO.appleDate(mod)) : "",
                    excerpt: MacContextScrubber.cleanMessageSnippet(row.string(1) ?? "", maxChars: 900) ?? ""
                )
            }
        }
    }

    public static func collectGranolaLocalMeetings(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> [DeviceNotePayload] {
        let dir = homeDirectory.appendingPathComponent("Library/Application Support/Granola", isDirectory: true)
        let files = ((try? FileManager.default.contentsOfDirectory(atPath: dir.path)) ?? [])
            .filter { $0.hasPrefix("cache-") && $0.hasSuffix(".json") }.sorted().reversed()
        for file in files {
            guard let root = MacIO.readJSON(dir.appendingPathComponent(file), maxBytes: 32 * 1024 * 1024) else { continue }
            let stateDict: [String: Any]?
            if let s = root["cache"] as? String, let d = s.data(using: .utf8),
               let inner = try? JSONSerialization.jsonObject(with: d) as? [String: Any] {
                stateDict = inner["state"] as? [String: Any]
            } else {
                stateDict = ((root["cache"] as? [String: Any])?["state"] as? [String: Any]) ?? (root["state"] as? [String: Any])
            }
            guard let docs = stateDict?["documents"] as? [String: [String: Any]] else { continue }
            let meetings: [(String, DeviceNotePayload)] = docs.values.compactMap { doc in
                guard (doc["deleted_at"] as? String) == nil else { return nil }
                let title = MacContextScrubber.cleanText((doc["title"] as? String) ?? "", maxChars: 120)
                guard !title.isEmpty else { return nil }
                let updated = (doc["updated_at"] as? String) ?? (doc["created_at"] as? String) ?? ""
                let body = (doc["notes_markdown"] as? String) ?? (doc["notes_plain"] as? String) ?? (doc["overview"] as? String) ?? ""
                return (updated, DeviceNotePayload(
                    title: title, folder: "Granola Meetings", modifiedIso: MacContextScrubber.cleanText(updated, maxChars: 40),
                    excerpt: MacContextScrubber.cleanMessageSnippet(body, maxChars: 1000) ?? ""
                ))
            }
            return Array(meetings.sorted { $0.0 > $1.0 }.prefix(20).map(\.1))
        }
        return []
    }

    public static func collectOpenBrowserTabs(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> [DeviceBookmarkPayload] {
        var out: [DeviceBookmarkPayload] = []
        var seen: Set<String> = []
        func record(_ title: String, _ rawURL: String, _ browser: String) {
            guard let clean = MacContextScrubber.sanitizeURL(rawURL), !clean.domain.isEmpty else { return }
            let t = MacContextScrubber.cleanText(title.isEmpty ? clean.domain : title, maxChars: 120)
            if seen.insert("\(browser)|\(clean.domain)|\(t.lowercased())").inserted {
                out.append(DeviceBookmarkPayload(title: t, domain: clean.domain, folder: "Open Tab", browser: browser))
            }
        }
        SQLiteSnapshot.with(homeDirectory.appendingPathComponent("Library/Safari/CloudTabs.db").path) { snap in
            if snap.hasTable("cloud_tabs") {
                snap.query("SELECT COALESCE(title, ''), COALESCE(url, '') FROM cloud_tabs LIMIT 60") {
                    record($0.string(0) ?? "", $0.string(1) ?? "", "Safari")
                }
            }
        }
        if let root = MacIO.readJSON(homeDirectory.appendingPathComponent("Library/Application Support/Arc/StorableSidebar.json")),
           let containers = (root["sidebar"] as? [String: Any])?["containers"] as? [[String: Any]] {
            for container in containers {
                for case let dict as [String: Any] in (container["items"] as? [Any]) ?? [] where out.count < 60 {
                    guard let tab = (dict["data"] as? [String: Any])?["tab"] as? [String: Any],
                          let url = tab["savedURL"] as? String else { continue }
                    record((dict["title"] as? String) ?? (tab["savedTitle"] as? String) ?? "", url, "Arc")
                }
            }
        }
        for tab in collectExtendedOpenBrowserTabs(homeDirectory: homeDirectory) {
            if seen.insert("\(tab.browser)|\(tab.domain)|\(tab.title.lowercased())").inserted { out.append(tab) }
        }
        return Array(out.prefix(60))
    }

    public static func collectMacCallHistory(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        contactsByHandle: [String: String],
        now: Date = Date()
    ) -> [DeviceMessageThreadPayload] {
        let dbPath = homeDirectory.appendingPathComponent("Library/Application Support/CallHistoryDB/CallHistory.storedata").path
        guard FileManager.default.isReadableFile(atPath: dbPath) else { return [] }
        return MacIPhoneBackup.collectIOSCallHistory(dbPath: dbPath, contactsByHandle: contactsByHandle, now: now)
    }

    public static func collectRecentNotifications(dbPath: String? = nil, now: Date = Date()) -> [DeviceMessageThreadPayload] {
        guard let resolved = dbPath ?? locateNotificationCenterDB() else { return [] }
        return SQLiteSnapshot.with(resolved, default: []) { snap in
            guard snap.hasTable("record") && snap.hasTable("app") else { return [] }
            let sql = """
                SELECT COALESCE(a.identifier, ''), COALESCE(r.delivered_date, 0), r.data
                FROM record r JOIN app a ON a.app_id = r.app_id
                WHERE COALESCE(r.delivered_date, 0) >= \(MacIO.appleCutoff(now, days: 7)) AND r.data IS NOT NULL
                ORDER BY r.delivered_date DESC LIMIT 120
                """
            var byApp: [String: (lastDate: Date, snippets: [String], count: Int)] = [:]
            snap.query(sql) { row in
                let bundleId = row.string(0) ?? ""
                guard !bundleId.isEmpty, !notifSkipPrefixes.contains(where: bundleId.hasPrefix),
                      let blob = row.data(2), let req = MacIO.readPlist(blob)?["req"] as? [String: Any] else { return }
                let joined = ["titl", "subt", "body"].compactMap { req[$0] as? String }.filter { !$0.isEmpty }.joined(separator: " — ")
                guard let clean = MacContextScrubber.cleanMessageSnippet(joined, maxChars: 200) else { return }
                let delivered = MacIO.appleDate(row.double(1))
                let fallback = MacContextScrubber.cleanText(bundleId.split(separator: ".").last.map(String.init) ?? bundleId, maxChars: 40)
                let label = MacIO.matchLabel(bundleId, map: notifAppMap, fallback: fallback)
                var e = byApp[label] ?? (delivered, [], 0)
                e.count += 1
                if delivered > e.lastDate { e.lastDate = delivered }
                if e.snippets.count < 5 && !e.snippets.contains(clean) { e.snippets.append(clean) }
                byApp[label] = e
            }
            return byApp.sorted { $0.value.lastDate > $1.value.lastDate }.prefix(12).map { label, e in
                DeviceMessageThreadPayload(
                    contactName: "\(label) alerts", handle: label.lowercased(), service: "Notification",
                    isGroup: false, messageCount30d: e.count, lastMessageIso: MacIO.iso(e.lastDate), recentSnippets: e.snippets
                )
            }
        }
    }

    private static func locateNotificationCenterDB() -> String? {
        let fm = FileManager.default
        let modern = fm.homeDirectoryForCurrentUser.appendingPathComponent("Library/Group Containers/group.com.apple.usernoted/db2/db").path
        if fm.isReadableFile(atPath: modern) { return modern }
        if let tmp = ProcessInfo.processInfo.environment["TMPDIR"], !tmp.isEmpty {
            let legacy = URL(fileURLWithPath: tmp).deletingLastPathComponent().appendingPathComponent("0/com.apple.notificationcenter/db2/db").path
            if fm.isReadableFile(atPath: legacy) { return legacy }
        }
        return nil
    }
}
#endif
