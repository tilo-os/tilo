#if os(macOS)
import CryptoKit
import Foundation

/// Extracts substantial, privacy-scrubbed human user messages from local AI chat logs
/// (Claude Code, Codex, Antigravity, and T3 Code) so `gemini-decision-1` can cheaply rate
/// each message for strategic/company/executive importance (`>= 75%`) before any frontier
/// distillation model ever sees it.
public enum MacAIChatExtractor {
    public struct AIChatCandidate: Sendable, Equatable, Identifiable {
        public let id: String
        public let contentHash: String // SHA-256 hex for persistent Decision-1 score caching
        public let source: String      // "Claude Code" | "Codex" | "Antigravity" | "T3 Code"
        public let project: String
        public let dateIso: String
        public let timestamp: Double
        public let previewForDecision: String // <= 600 chars for fast Decision-1 scoring
        public let fullScrubbedText: String   // <= 1,600 chars promoted ONLY when Decision-1 >= threshold
    }

    public static func extractCandidates(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        lookbackDays: Double = 90,
        maxCandidates: Int = 3_000,
        now: Date = Date()
    ) -> [AIChatCandidate] {
        let cutoff = now.addingTimeInterval(-lookbackDays * 86_400)
        let cutoffSec = cutoff.timeIntervalSince1970
        var collected: [AIChatCandidate] = []
        var seenHashes: Set<String> = []

        func consider(source: String, project: String, ts: Double, rawText: String) {
            guard ts >= cutoffSec else { return }
            guard let normalized = cleanAndFilterHumanPrompt(rawText) else { return }
            guard let scrubbedFull = MacContextScrubber.cleanMessageSnippet(normalized, maxChars: 1_600),
                  scrubbedFull.count >= 60
            else { return }
            let preview = String(scrubbedFull.prefix(600))
            let dayIso = String(MacIO.iso(Date(timeIntervalSince1970: ts)).prefix(10))
            let hashInput = "\(source)|\(project)|\(scrubbedFull.lowercased())"
            let hash = sha256Hex(hashInput)
            guard seenHashes.insert(hash).inserted else { return }
            collected.append(AIChatCandidate(
                id: String(hash.prefix(16)),
                contentHash: hash,
                source: source,
                project: project,
                dateIso: dayIso,
                timestamp: ts,
                previewForDecision: preview,
                fullScrubbedText: scrubbedFull
            ))
        }

        // 1. Claude Code (~/.claude/projects/*/*.jsonl — top-level human sessions only, excluding subagents)
        let claudeRoot = homeDirectory.appendingPathComponent(".claude/projects", isDirectory: true)
        if let projectDirs = try? FileManager.default.contentsOfDirectory(
            at: claudeRoot, includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles]
        ) {
            for projDir in projectDirs where !projDir.lastPathComponent.contains("-private-tmp") {
                let project = friendlyProjectLabel(projDir.lastPathComponent)
                let files = MacIO.recentFiles(in: projDir, exts: ["jsonl"], cutoff: cutoff, minBytes: 64, maxBytes: .max)
                for (mod, file) in files.prefix(200) {
                    scanClaudeSessionFile(file, fallbackTs: mod.timeIntervalSince1970) { ts, text in
                        consider(source: "Claude Code", project: project, ts: ts, rawText: text)
                    }
                }
            }
        }

        // 2. Codex (~/.codex/sessions/*/*/*/*.jsonl)
        let codexRoot = homeDirectory.appendingPathComponent(".codex/sessions", isDirectory: true)
        if let en = FileManager.default.enumerator(
            at: codexRoot,
            includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey],
            options: [.skipsHiddenFiles]
        ) {
            var files: [(Date, URL)] = []
            while let url = en.nextObject() as? URL {
                guard url.pathExtension == "jsonl",
                      let v = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
                      let mod = v.contentModificationDate, mod >= cutoff, (v.fileSize ?? 0) > 64
                else { continue }
                files.append((mod, url))
            }
            for (mod, file) in files.sorted(by: { $0.0 > $1.0 }).prefix(250) {
                scanCodexSessionFile(file, fallbackTs: mod.timeIntervalSince1970) { ts, text in
                    consider(source: "Codex", project: "codex", ts: ts, rawText: text)
                }
            }
        }

        // 3. Antigravity (`transcript.jsonl` — skips `transcript_full.jsonl`)
        let agRoots = [
            homeDirectory.appendingPathComponent(".t3/userdata/providers/antigravity", isDirectory: true),
            homeDirectory.appendingPathComponent(".gemini/antigravity/brain", isDirectory: true),
        ]
        for agRoot in agRoots where FileManager.default.fileExists(atPath: agRoot.path) {
            if let en = FileManager.default.enumerator(
                at: agRoot,
                includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey],
                options: [.skipsPackageDescendants]
            ) {
                var files: [(Date, URL)] = []
                while let url = en.nextObject() as? URL {
                    guard url.lastPathComponent == "transcript.jsonl",
                          let v = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
                          let mod = v.contentModificationDate, mod >= cutoff, (v.fileSize ?? 0) > 64
                    else { continue }
                    files.append((mod, url))
                }
                for (mod, file) in files.sorted(by: { $0.0 > $1.0 }).prefix(350) {
                    scanAntigravityTranscript(file, fallbackTs: mod.timeIntervalSince1970) { ts, text in
                        consider(source: "Antigravity", project: "antigravity", ts: ts, rawText: text)
                    }
                }
            }
        }

        // 4. T3 Code SQLite user messages for providers without JSONL transcripts (e.g. `pi`)
        let t3DB = homeDirectory.appendingPathComponent(".t3/userdata/statev2.sqlite").path
        SQLiteSnapshot.with(t3DB) { snap in
            guard snap.hasTable("orchestration_v2_projection_messages"),
                  snap.hasTable("orchestration_v2_projection_threads")
            else { return }
            let cutISO = MacIO.iso(cutoff)
            let sql = """
                SELECT COALESCE(t.default_provider, ''), COALESCE(t.title, ''), COALESCE(m.created_at, ''), COALESCE(m.payload_json, '')
                FROM orchestration_v2_projection_messages m
                JOIN orchestration_v2_projection_threads t ON t.thread_id = m.thread_id
                WHERE m.role = 'user' AND m.created_at >= '\(cutISO)'
                  AND lower(COALESCE(t.default_provider, '')) NOT IN ('antigravity', 'claudeagent', 'codex')
                ORDER BY m.created_at DESC LIMIT 400
                """
            snap.query(sql) { r in
                let prov = r.trimmed(0)
                let title = MacContextScrubber.cleanText(r.trimmed(1), maxChars: 44)
                let ts = MacAIUsageAnalyzer.parseFastISO(r.trimmed(2)) ?? now.timeIntervalSince1970
                guard let data = r.trimmed(3).data(using: .utf8),
                      let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
                      let text = (obj["text"] as? String) ?? (obj["content"] as? String)
                else { return }
                consider(source: "T3 Code/\(prov)", project: title.isEmpty ? "t3" : title, ts: ts, rawText: text)
            }
        }

        collected.sort { $0.timestamp > $1.timestamp }
        return Array(collected.prefix(maxCandidates))
    }

    // MARK: Per-Format Scanners

    private static func scanClaudeSessionFile(_ url: URL, fallbackTs: Double, emit: (Double, String) -> Void) {
        let needleUser1 = Data("\"type\":\"user\"".utf8)
        let needleUser2 = Data("\"type\": \"user\"".utf8)
        let needleToolResult = Data("\"tool_result\"".utf8)
        let needleSidechain1 = Data("\"isSidechain\":true".utf8)
        let needleSidechain2 = Data("\"isSidechain\": true".utf8)

        forEachLine(in: url) { line in
            guard line.range(of: needleUser1) != nil || line.range(of: needleUser2) != nil else { return }
            guard line.range(of: needleToolResult) == nil,
                  line.range(of: needleSidechain1) == nil,
                  line.range(of: needleSidechain2) == nil,
                  line.count < 250_000,
                  let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  (obj["type"] as? String) == "user",
                  (obj["isSidechain"] as? Bool) != true,
                  let msg = obj["message"] as? [String: Any]
            else { return }
            let text: String
            if let s = msg["content"] as? String {
                text = s
            } else if let arr = msg["content"] as? [[String: Any]] {
                text = arr.compactMap { ($0["type"] as? String) == "text" ? ($0["text"] as? String) : nil }.joined(separator: " ")
            } else {
                return
            }
            let ts = (obj["timestamp"] as? String).flatMap(MacAIUsageAnalyzer.parseFastISO) ?? fallbackTs
            emit(ts, text)
        }
    }

    private static func scanCodexSessionFile(_ url: URL, fallbackTs: Double, emit: (Double, String) -> Void) {
        let needleUserMsg = Data("\"user_message\"".utf8)
        let needleRoleUser1 = Data("\"role\":\"user\"".utf8)
        let needleRoleUser2 = Data("\"role\": \"user\"".utf8)
        var lastTs: Double = -1_000

        forEachLine(in: url) { line in
            guard line.range(of: needleUserMsg) != nil || line.range(of: needleRoleUser1) != nil || line.range(of: needleRoleUser2) != nil,
                  line.count < 250_000,
                  let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  let payload = obj["payload"] as? [String: Any]
            else { return }
            var text: String?
            if (obj["type"] as? String) == "event_msg" && (payload["type"] as? String) == "user_message" {
                text = payload["message"] as? String
            } else if (obj["type"] as? String) == "response_item" && (payload["role"] as? String) == "user",
                      let arr = payload["content"] as? [[String: Any]]
            {
                text = arr.compactMap { $0["text"] as? String }.joined(separator: " ")
            }
            guard let t = text, !t.isEmpty else { return }
            let ts = (obj["timestamp"] as? String).flatMap(MacAIUsageAnalyzer.parseFastISO) ?? fallbackTs
            if abs(ts - lastTs) < 1.5 { return }
            lastTs = ts
            emit(ts, t)
        }
    }

    private static func scanAntigravityTranscript(_ url: URL, fallbackTs: Double, emit: (Double, String) -> Void) {
        let needleUI = Data("\"USER_INPUT\"".utf8)
        let needleExplicit = Data("\"USER_EXPLICIT\"".utf8)

        forEachLine(in: url) { line in
            guard line.range(of: needleUI) != nil && line.range(of: needleExplicit) != nil,
                  line.count < 250_000,
                  let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  (obj["type"] as? String) == "USER_INPUT",
                  (obj["source"] as? String) == "USER_EXPLICIT",
                  let raw = obj["content"] as? String
            else { return }
            let extracted = stripAntigravityEnvelope(raw)
            let ts = (obj["created_at"] as? String).flatMap(MacAIUsageAnalyzer.parseFastISO) ?? fallbackTs
            emit(ts, extracted)
        }
    }

    // MARK: Zero-Cost Noise Filter & Envelope Stripping

    /// Extracts `<user_request>...</user_request>` from T3 Code / Antigravity XML wrappers and removes harness tags.
    public static func stripAntigravityEnvelope(_ raw: String) -> String {
        var s = raw
        if let open = s.range(of: "<user_request>"),
           let close = s.range(of: "</user_request>", range: open.upperBound..<s.endIndex)
        {
            s = String(s[open.upperBound..<close.lowerBound])
        }
        // Strip remaining XML harness blocks like <t3_code_instructions>...</t3_code_instructions> or <runtime_info>...
        s = s.replacingOccurrences(of: "<(t3_code_instructions|runtime_info|SYSTEM_MESSAGE|ADDITIONAL_METADATA)>[\\s\\S]*?</\\1>", with: " ", options: .regularExpression)
        return s.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    /// Rejects short commands, system prompts, and raw code/log dumps BEFORE spending any Decision-1 call.
    public static func cleanAndFilterHumanPrompt(_ raw: String) -> String? {
        let collapsed = raw
            .replacingOccurrences(of: "\\s+", with: " ", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard collapsed.count >= 60 else { return nil }
        if collapsed.hasPrefix("<") || collapsed.hasPrefix("# AGENTS.md")
            || collapsed.hasPrefix("This session is being continued")
            || collapsed.hasPrefix("Implement the following plan")
        {
            return nil
        }
        let words = collapsed.split(whereSeparator: \.isWhitespace)
        guard words.count >= 12 else { return nil }
        // Reject raw code / stack trace / JSON dumps where syntax punctuation dominates the text.
        let sample = collapsed.prefix(1_200)
        var codeChars = 0
        for ch in sample {
            if ch == "{" || ch == "}" || ch == "[" || ch == "]" || ch == ";" || ch == "<" || ch == ">" || ch == "`" {
                codeChars += 1
            }
        }
        if Double(codeChars) > Double(sample.count) * 0.12 { return nil }
        return collapsed
    }

    private static func friendlyProjectLabel(_ encodedDir: String) -> String {
        let parts = encodedDir.split(separator: "-").map(String.init)
        if let idx = parts.firstIndex(where: { ["dev", "Projects", "Code", "src"].contains($0) }), idx + 1 < parts.count {
            return MacContextScrubber.cleanText(parts[(idx + 1)...].joined(separator: "-"), maxChars: 36)
        }
        return MacContextScrubber.cleanText(parts.last ?? encodedDir, maxChars: 36)
    }

    private static func forEachLine(in url: URL, _ body: (Data) -> Void) {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe), !data.isEmpty else { return }
        var start = data.startIndex
        let end = data.endIndex
        while start < end {
            let nl = data[start..<end].firstIndex(of: 0x0A) ?? end
            if nl > start { body(data[start..<nl]) }
            start = nl < end ? data.index(after: nl) : end
        }
    }

    private static func sha256Hex(_ string: String) -> String {
        let digest = SHA256.hash(data: Data(string.utf8))
        return digest.map { String(format: "%02x", $0) }.joined()
    }
}
#endif
