#if os(macOS)
import Compression
import Foundation
import ImageIO
import TiloLive
import Vision

/// Extended collectors: Chromium SNSS & Firefox/Zen open tabs, Mail VIPs, Voice Memos `tsrp`,
/// Podcasts & Books, Logseq/Raycast Notes, and on-device Vision OCR for recent screenshots/receipts.
extension MacContextScraper {
    public static func collectExtendedOpenBrowserTabs(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser
    ) -> [DeviceBookmarkPayload] {
        var out: [DeviceBookmarkPayload] = []
        var seen: Set<String> = []
        func record(_ title: String, _ rawURL: String, _ browser: String) {
            guard let clean = MacContextScrubber.sanitizeURL(rawURL), !clean.domain.isEmpty else { return }
            let t = MacContextScrubber.cleanText(title.isEmpty ? clean.domain : title, maxChars: 120)
            if seen.insert("\(browser)|\(clean.domain)|\(t.lowercased())").inserted {
                out.append(DeviceBookmarkPayload(title: t, domain: clean.domain, folder: "Open Tab", browser: browser))
            }
        }
        let fm = FileManager.default
        let chromiumRoots = [
            ("Chrome", "Library/Application Support/Google/Chrome"),
            ("Brave", "Library/Application Support/BraveSoftware/Brave-Browser"),
            ("Edge", "Library/Application Support/Microsoft Edge"),
            ("Dia", "Library/Application Support/Dia/User Data"),
        ]
        for (browser, rel) in chromiumRoots {
            let rootDir = homeDirectory.appendingPathComponent(rel, isDirectory: true)
            let profiles = ((try? fm.contentsOfDirectory(atPath: rootDir.path)) ?? [])
                .filter { $0 == "Default" || $0.hasPrefix("Profile ") }.sorted().prefix(4)
            for profile in profiles {
                let sessDir = rootDir.appendingPathComponent("\(profile)/Sessions", isDirectory: true)
                guard let files = try? fm.contentsOfDirectory(
                    at: sessDir, includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey], options: [.skipsHiddenFiles]
                ) else { continue }
                let sorted = files.filter { $0.lastPathComponent.hasPrefix("Tabs_") || $0.lastPathComponent.hasPrefix("Session_") }
                    .sorted {
                        ((try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast)
                            > ((try? $1.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast)
                    }
                for file in sorted.prefix(2) {
                    guard let sz = (try? file.resourceValues(forKeys: [.fileSizeKey]).fileSize), sz > 8, sz <= 16 * 1024 * 1024,
                          let data = try? Data(contentsOf: file) else { continue }
                    for tab in parseChromiumSNSS(data) where out.count < 60 { record(tab.title, tab.url, browser) }
                }
            }
        }
        let geckoRoots = [
            ("Firefox", "Library/Application Support/Firefox/Profiles"),
            ("Zen", "Library/Application Support/zen/Profiles"),
        ]
        for (browser, rel) in geckoRoots {
            let profilesDir = homeDirectory.appendingPathComponent(rel, isDirectory: true)
            guard let profiles = try? fm.contentsOfDirectory(at: profilesDir, includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles]) else { continue }
            for profile in profiles.prefix(4) {
                let rec = profile.appendingPathComponent("sessionstore-backups/recovery.jsonlz4")
                guard let raw = try? Data(contentsOf: rec), raw.count <= 16 * 1024 * 1024,
                      let jsonData = decodeMozLz4(raw),
                      let root = try? JSONSerialization.jsonObject(with: jsonData) as? [String: Any],
                      let windows = root["windows"] as? [[String: Any]] else { continue }
                for win in windows {
                    for tab in (win["tabs"] as? [[String: Any]]) ?? [] where out.count < 80 {
                        guard let entries = tab["entries"] as? [[String: Any]], !entries.isEmpty else { continue }
                        let idx = max(0, min(((tab["index"] as? Int) ?? entries.count) - 1, entries.count - 1))
                        record((entries[idx]["title"] as? String) ?? "", (entries[idx]["url"] as? String) ?? "", browser)
                    }
                }
            }
        }
        return Array(out.prefix(50))
    }

    public static func parseChromiumSNSS(_ data: Data) -> [(url: String, title: String)] {
        guard data.count > 8, data[0] == 0x53, data[1] == 0x4E, data[2] == 0x53, data[3] == 0x53 else { return [] }
        var offset = 8, seq = 0
        var latestByTab: [Int32: (order: Int, url: String, title: String)] = [:]
        while offset + 3 <= data.count {
            let cmdSize = Int(MacIO.readUInt16LE(data, at: offset))
            offset += 2
            guard cmdSize >= 1, offset + cmdSize <= data.count else { break }
            let cmdId = data[offset], payloadStart = offset + 1, payloadEnd = offset + cmdSize
            offset = payloadEnd
            guard (cmdId == 1 || cmdId == 6), payloadStart + 12 <= payloadEnd else { continue }
            let tabId = Int32(bitPattern: MacIO.readUInt32LE(data, at: payloadStart + 4))
            guard let (url, afterUrl) = readPickleString(data, at: payloadStart + 12, limit: payloadEnd, utf16: false) else { continue }
            let title = readPickleString(data, at: afterUrl, limit: payloadEnd, utf16: true)?.0 ?? ""
            if url.hasPrefix("http://") || url.hasPrefix("https://") {
                seq += 1
                latestByTab[tabId] = (seq, url, title)
            }
        }
        return latestByTab.values.sorted { $0.order > $1.order }.map { ($0.url, $0.title) }
    }

    public static func decodeMozLz4(_ data: Data) -> Data? {
        guard data.count > 12, data.prefix(8) == Data("mozLz40\0".utf8) else { return nil }
        let expectedLen = Int(MacIO.readUInt32LE(data, at: 8))
        guard expectedLen > 0, expectedLen <= 32 * 1024 * 1024 else { return nil }
        return MacIO.decompress(data.subdata(in: 12..<data.count), algorithm: COMPRESSION_LZ4_RAW, capacity: expectedLen)
    }

    private static func readPickleString(_ data: Data, at start: Int, limit: Int, utf16: Bool) -> (String, Int)? {
        guard start + 4 <= limit else { return nil }
        let count = Int(MacIO.readUInt32LE(data, at: start))
        let byteLen = utf16 ? count * 2 : count
        let strStart = start + 4
        guard count >= 0, byteLen >= 0, strStart + byteLen <= limit else { return nil }
        let str = String(data: data[strStart..<(strStart + byteLen)], encoding: utf16 ? .utf16LittleEndian : .utf8) ?? ""
        return (str, min(limit, strStart + ((byteLen + 3) / 4) * 4))
    }

    public static func collectAppleMailVIPs(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> Set<String> {
        let fm = FileManager.default
        var vips: Set<String> = []
        let bases = [
            ("Library/Mail", "MailData/VIPs.plist"),
            ("Library/Mobile Documents/com~apple~mail/Data", "VIPs.plist"),
        ]
        for (dirRel, tail) in bases {
            let dir = homeDirectory.appendingPathComponent(dirRel, isDirectory: true)
            for entry in ((try? fm.contentsOfDirectory(atPath: dir.path)) ?? []) where entry.hasPrefix("V") {
                guard let plist = MacIO.readPlist(dir.appendingPathComponent("\(entry)/\(tail)")) else { continue }
                for case let dict as [String: Any] in plist.values {
                    let candidates = ([dict["Name"] as? String].compactMap { $0 }) + ((dict["EmailAddresses"] as? [String]) ?? [])
                    for raw in candidates {
                        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        if !cleaned.isEmpty { vips.insert(cleaned) }
                    }
                }
            }
        }
        return vips
    }

    public static func collectVoiceMemosTranscripts(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceNotePayload] {
        let baseDirs = [
            "Library/Group Containers/group.com.apple.VoiceMemos.shared/Recordings",
            "Library/Application Support/com.apple.voicememos/Recordings",
        ].map { homeDirectory.appendingPathComponent($0, isDirectory: true) }
        guard let recDir = baseDirs.first(where: { FileManager.default.isReadableFile(atPath: $0.appendingPathComponent("CloudRecordings.db").path) }) else {
            return []
        }
        return SQLiteSnapshot.with(recDir.appendingPathComponent("CloudRecordings.db").path, default: []) { snap in
            guard snap.hasTable("ZCLOUDRECORDING") else { return [] }
            let c = snap.tableColumns("ZCLOUDRECORDING")
            let dateCol = SQLiteSnapshot.col(c, "zdate", "COALESCE(ZDATE, 0)", fallback: "0")
            let durCol = c.contains("zdurations") ? "COALESCE(ZDURATIONS, 0)" : SQLiteSnapshot.col(c, "zduration", "COALESCE(ZDURATION, 0)", fallback: "0")
            let sql = """
                SELECT \(SQLiteSnapshot.col(c, "zcustomlabel", "COALESCE(ZCUSTOMLABEL, '')")),
                       \(SQLiteSnapshot.col(c, "zcustomlabelforsorting", "COALESCE(ZCUSTOMLABELFORSORTING, '')")),
                       \(SQLiteSnapshot.col(c, "zpath", "COALESCE(ZPATH, '')")), \(dateCol), \(durCol)
                FROM ZCLOUDRECORDING
                WHERE \(dateCol) >= \(MacIO.appleCutoff(now, days: 90))
                  \(SQLiteSnapshot.clause(c, "zevictiondate", "AND ZEVICTIONDATE IS NULL"))
                ORDER BY \(dateCol) DESC LIMIT 16
                """
            return snap.queryMap(sql) { row -> DeviceNotePayload? in
                let rawTitle = (row.string(0) ?? "").isEmpty ? (row.string(1) ?? "") : (row.string(0) ?? "")
                let relPath = row.trimmed(2), dateRaw = row.double(3), dur = Int(row.double(4))
                let transcript = relPath.isEmpty ? "" : (extractVoiceMemoTsrpTranscript(fileURL: recDir.appendingPathComponent(relPath))
                    .flatMap { MacContextScrubber.cleanMessageSnippet($0, maxChars: 1000) } ?? "")
                guard !transcript.isEmpty || !rawTitle.isEmpty else { return nil }
                return DeviceNotePayload(
                    title: MacContextScrubber.cleanText(rawTitle.isEmpty ? "Voice Memo" : rawTitle, maxChars: 120),
                    folder: "Voice Memos",
                    modifiedIso: dateRaw > 0 ? MacIO.iso(MacIO.appleDate(dateRaw)) : "",
                    excerpt: transcript.isEmpty ? "Voice memo (\(dur)s)" : "Voice memo (\(dur)s): \(transcript)"
                )
            }
        }
    }

    public static func extractVoiceMemoTsrpTranscript(fileURL: URL) -> String? {
        guard FileManager.default.isReadableFile(atPath: fileURL.path),
              let sz = try? fileURL.resourceValues(forKeys: [.fileSizeKey]).fileSize, sz > 64, sz <= 40 * 1024 * 1024,
              let data = try? Data(contentsOf: fileURL, options: .mappedIfSafe),
              let range = data.range(of: Data("tsrp".utf8)), range.lowerBound >= 4 else { return nil }
        let atomSize = Int(MacIO.readUInt32BE(data, at: range.lowerBound - 4))
        let start = range.upperBound
        let end = (atomSize > 8 && range.lowerBound - 4 + atomSize <= data.count)
            ? (range.lowerBound - 4 + atomSize) : min(data.count, start + 512 * 1024)
        guard start < end, let brace = data[start..<end].firstIndex(of: UInt8(ascii: "{")),
              let obj = try? JSONSerialization.jsonObject(with: Data(data[brace..<end])) as? [String: Any] else { return nil }
        if let runs = (obj["attributedString"] as? [String: Any])?["runs"] as? [Any] {
            let joined = runs.compactMap { $0 as? String }.joined()
            if !joined.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return joined }
        }
        return (obj["text"] as? String).flatMap { $0.isEmpty ? nil : $0 }
    }

    public static func collectReadingAndListening(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> DeviceNotePayload? {
        var parts: [String] = []
        let podcastsDB = homeDirectory.appendingPathComponent("Library/Group Containers/243LU875E5.groups.com.apple.podcasts/Documents/MTLibrary.sqlite").path
        SQLiteSnapshot.with(podcastsDB) { snap in
            guard snap.hasTable("ZMTEPISODE") && snap.hasTable("ZMTPODCAST") else { return }
            var eps: [String] = []
            snap.query("SELECT COALESCE(p.ZTITLE, ''), COALESCE(e.ZTITLE, '') FROM ZMTEPISODE e JOIN ZMTPODCAST p ON p.Z_PK = e.ZPODCAST WHERE COALESCE(e.ZLASTDATEPLAYED, 0) > 0 ORDER BY e.ZLASTDATEPLAYED DESC LIMIT 8") { row in
                let line = [row.clean(0, maxChars: 50), row.clean(1, maxChars: 70)].filter { !$0.isEmpty }.joined(separator: " — ")
                if !line.isEmpty && !eps.contains(line) { eps.append(line) }
            }
            if !eps.isEmpty { parts.append("Recent Podcasts: " + eps.joined(separator: "; ")) }
        }
        let bkDir = homeDirectory.appendingPathComponent("Library/Containers/com.apple.iBooksX/Data/Documents/BKLibrary", isDirectory: true)
        if let dbURL = (try? FileManager.default.contentsOfDirectory(at: bkDir, includingPropertiesForKeys: nil))?.first(where: { $0.pathExtension == "sqlite" }) {
            SQLiteSnapshot.with(dbURL.path) { snap in
                guard snap.hasTable("ZBKLIBRARYASSET") else { return }
                var books: [String] = []
                snap.query("SELECT COALESCE(ZTITLE, ''), COALESCE(ZAUTHOR, '') FROM ZBKLIBRARYASSET WHERE LENGTH(TRIM(COALESCE(ZTITLE, ''))) > 0 ORDER BY COALESCE(ZLASTOPENDATE, 0) DESC LIMIT 10") { row in
                    let t = row.clean(0, maxChars: 65), a = row.clean(1, maxChars: 40)
                    let line = a.isEmpty ? t : "\(t) (\(a))"
                    if !line.isEmpty && !books.contains(line) { books.append(line) }
                }
                if !books.isEmpty { parts.append("Recent Books: " + books.joined(separator: "; ")) }
            }
        }
        guard !parts.isEmpty else { return nil }
        return DeviceNotePayload(title: "Reading & Listening", folder: "Media", modifiedIso: MacIO.iso(now), excerpt: parts.joined(separator: "\n"))
    }

    public static func collectAdditionalKnowledgeNotes(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceNotePayload] {
        let fm = FileManager.default, cutoff = now.addingTimeInterval(-60 * 86_400)
        var out: [DeviceNotePayload] = []
        func appendNotes(from files: [(date: Date, url: URL)], folder: String, fallbackTitle: String? = nil) {
            for (mod, file) in files.prefix(10) {
                guard let text = try? String(contentsOf: file, encoding: .utf8),
                      let clean = MacContextScrubber.cleanMessageSnippet(text, maxChars: 900) else { continue }
                let stem = MacContextScrubber.cleanText(file.deletingPathExtension().lastPathComponent, maxChars: 110)
                let title = stem.isEmpty ? (fallbackTitle ?? "") : stem
                if !title.isEmpty { out.append(DeviceNotePayload(title: title, folder: folder, modifiedIso: MacIO.iso(mod), excerpt: clean)) }
            }
        }
        for rel in ["Documents/Logseq", "Logseq"] {
            let root = homeDirectory.appendingPathComponent(rel, isDirectory: true)
            guard fm.fileExists(atPath: root.appendingPathComponent("journals").path) else { continue }
            let files = ["journals", "pages"].flatMap {
                MacIO.recentFiles(in: root.appendingPathComponent($0, isDirectory: true), exts: ["md"], cutoff: cutoff, minBytes: 11, maxBytes: 256 * 1024)
            }.sorted { $0.date > $1.date }
            appendNotes(from: files, folder: "Logseq")
        }
        let raycast = MacIO.recentFiles(
            in: homeDirectory.appendingPathComponent("Library/Application Support/com.raycast.macos/raycast-notes", isDirectory: true),
            exts: ["md", "txt"], cutoff: cutoff, minBytes: 6, maxBytes: 128 * 1024
        )
        appendNotes(from: raycast, folder: "Raycast Notes", fallbackTitle: "Raycast Note")
        return out
    }

    public static func collectRecentScreenshotOCR(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date(),
        maxImages: Int = 6
    ) -> [DeviceNotePayload] {
        let cutoff = now.addingTimeInterval(-14 * 86_400)
        let imageExts: Set<String> = ["png", "jpg", "jpeg", "heic", "webp"]
        let keywords = [
            "screenshot", "screen shot", "bildschirmfoto", "capture d'écran", "capture d’écran",
            "captura de pantalla", "istantanea", "schermata", "schermafbeelding",
            "receipt", "quittung", "reçu", "recibo", "ricevuta",
            "invoice", "rechnung", "facture", "factura", "fattura",
            "ticket", "boarding", "confirmation", "bestaetigung", "bestätigung",
        ]
        var candidates: [(date: Date, folder: String, url: URL)] = []
        for folder in ["Desktop", "Downloads"] {
            let dir = homeDirectory.appendingPathComponent(folder, isDirectory: true)
            for (mod, file) in MacIO.recentFiles(in: dir, exts: imageExts, cutoff: cutoff, minBytes: 1025, maxBytes: 8 * 1024 * 1024) {
                let low = file.lastPathComponent.lowercased()
                guard keywords.contains(where: low.contains),
                      (try? file.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else { continue }
                candidates.append((mod, folder, file))
            }
        }
        return candidates.sorted { $0.date > $1.date }.prefix(maxImages).compactMap { item -> DeviceNotePayload? in
            guard let text = recognizeTextOnDevice(imageURL: item.url), text.count >= 20,
                  let clean = MacContextScrubber.cleanMessageSnippet(text, maxChars: 700), clean.count >= 20 else { return nil }
            let stem = MacContextScrubber.cleanText(item.url.deletingPathExtension().lastPathComponent, maxChars: 110)
            return DeviceNotePayload(
                title: stem.isEmpty ? "Screenshot" : stem,
                folder: "Screenshots & Receipts (\(item.folder))",
                modifiedIso: MacIO.iso(item.date),
                excerpt: clean
            )
        }
    }

    private static func recognizeTextOnDevice(imageURL: URL) -> String? {
        guard let src = CGImageSourceCreateWithURL(imageURL as CFURL, nil),
              let cg = CGImageSourceCreateImageAtIndex(src, 0, nil) else { return nil }
        let req = VNRecognizeTextRequest()
        req.recognitionLevel = .fast
        req.usesLanguageCorrection = false
        guard (try? VNImageRequestHandler(cgImage: cg, options: [:]).perform([req])) != nil else { return nil }
        let lines = (req.results ?? []).compactMap { $0.topCandidates(1).first?.string.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
        return lines.isEmpty ? nil : lines.prefix(35).joined(separator: " | ")
    }
}
#endif
