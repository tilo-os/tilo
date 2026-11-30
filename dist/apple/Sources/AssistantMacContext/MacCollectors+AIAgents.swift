#if os(macOS)
import Foundation
import TiloLive

/// Local collectors for AI/coding-agent instructions, memory, sessions, T3 threads, and verb-only shell profile.
extension MacContextScraper {
    public static func collectAIAgentContext(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> [DeviceNotePayload] {
        var notes: [DeviceNotePayload] = []
        collectAIInstructionFiles(homeDirectory: homeDirectory, into: &notes)
        collectClaudeProjectMemory(homeDirectory: homeDirectory, now: now, into: &notes)
        collectRecentAISessions(homeDirectory: homeDirectory, now: now, into: &notes)
        collectT3CodeThreads(homeDirectory: homeDirectory, now: now, into: &notes)
        if let shell = collectScrubbedShellToolProfile(homeDirectory: homeDirectory, now: now) { notes.append(shell) }
        return notes
    }

    private static func collectAIInstructionFiles(homeDirectory: URL, into out: inout [DeviceNotePayload]) {
        let singleFiles = [
            ("Claude Code Global Instructions", ".claude/CLAUDE.md"),
            ("Codex Global Instructions", ".codex/AGENTS.md"),
            ("Codex Instructions", ".codex/instructions.md"),
            ("Gemini Global Instructions", ".gemini/GEMINI.md"),
            ("OpenCode Global Instructions", ".config/opencode/AGENTS.md"),
        ]
        for (title, rel) in singleFiles {
            let url = homeDirectory.appendingPathComponent(rel)
            guard let text = MacIO.readBoundedUTF8(url, maxBytes: 128 * 1024),
                  let clean = MacContextScrubber.cleanMessageSnippet(text, maxChars: 1200) else { continue }
            let mod = (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? Date()
            out.append(DeviceNotePayload(title: title, folder: "AI Memory & Instructions", modifiedIso: MacIO.iso(mod), excerpt: clean))
        }
        let ruleDirs = [
            ("Cursor Rules", ".cursor/rules"),
            ("Cursor Plans", ".cursor/plans"),
            ("Windsurf Memory", ".codeium/windsurf/memories"),
        ]
        for (label, relDir) in ruleDirs {
            let files = MacIO.recentFiles(
                in: homeDirectory.appendingPathComponent(relDir, isDirectory: true),
                exts: ["md", "mdc", "txt"], maxBytes: 64 * 1024, skipSensitive: true
            )
            for (mod, file) in files.prefix(4) {
                guard let text = MacIO.readBoundedUTF8(file, maxBytes: 64 * 1024),
                      let clean = MacContextScrubber.cleanMessageSnippet(text, maxChars: 800) else { continue }
                let base = MacContextScrubber.cleanText(file.deletingPathExtension().lastPathComponent, maxChars: 60)
                out.append(DeviceNotePayload(title: "\(label): \(base)", folder: "AI Memory & Instructions", modifiedIso: MacIO.iso(mod), excerpt: clean))
            }
        }
    }

    private static func collectClaudeProjectMemory(homeDirectory: URL, now: Date, into out: inout [DeviceNotePayload]) {
        let root = homeDirectory.appendingPathComponent(".claude/projects", isDirectory: true)
        guard let projectDirs = try? FileManager.default.contentsOfDirectory(
            at: root, includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles]
        ) else { return }
        let cutoff = now.addingTimeInterval(-120 * 86_400)
        var candidates: [(date: Date, isIndex: Bool, project: String, url: URL)] = []
        for projDir in projectDirs {
            let name = projDir.lastPathComponent
            guard !name.contains("--claude-worktrees-"), !name.contains("--worktrees-"), !name.contains("-private-tmp") else { continue }
            let label = friendlyClaudeProjectName(name)
            for (mod, file) in MacIO.recentFiles(in: projDir.appendingPathComponent("memory", isDirectory: true), exts: ["md"], cutoff: cutoff, minBytes: 11, maxBytes: 64 * 1024, skipSensitive: true) {
                candidates.append((mod, file.lastPathComponent.lowercased() == "memory.md", label, file))
            }
        }
        candidates.sort { $0.isIndex != $1.isIndex ? $0.isIndex : $0.date > $1.date }
        var seen: Set<String> = []
        var added = 0
        for item in candidates where added < 14 {
            guard let raw = MacIO.readBoundedUTF8(item.url, maxBytes: 64 * 1024),
                  let clean = MacContextScrubber.cleanMessageSnippet(stripYAMLFrontmatter(raw), maxChars: 900),
                  clean.count >= 16 else { continue }
            let stem = MacContextScrubber.cleanText(item.url.deletingPathExtension().lastPathComponent, maxChars: 60)
            let title = item.isIndex ? "Claude Memory (\(item.project))" : "Claude Memory (\(item.project)): \(stem)"
            guard seen.insert(title.lowercased()).inserted else { continue }
            out.append(DeviceNotePayload(title: title, folder: "AI Memory & Instructions", modifiedIso: MacIO.iso(item.date), excerpt: clean))
            added += 1
        }
    }

    private static func collectRecentAISessions(homeDirectory: URL, now: Date, into out: inout [DeviceNotePayload]) {
        let fm = FileManager.default
        let cutoff = now.addingTimeInterval(-30 * 86_400)
        var lines: [(date: Date, line: String)] = []

        // Claude Code JSONLs
        let claudeRoot = homeDirectory.appendingPathComponent(".claude/projects", isDirectory: true)
        if let projectDirs = try? fm.contentsOfDirectory(at: claudeRoot, includingPropertiesForKeys: [.isDirectoryKey], options: [.skipsHiddenFiles]) {
            var jsonls: [(date: Date, project: String, url: URL)] = []
            for projDir in projectDirs where !projDir.lastPathComponent.contains("-private-tmp") {
                let label = friendlyClaudeProjectName(projDir.lastPathComponent)
                for (mod, file) in MacIO.recentFiles(in: projDir, exts: ["jsonl"], cutoff: cutoff, minBytes: 65, maxBytes: .max) {
                    jsonls.append((mod, label, file))
                }
            }
            for item in jsonls.sorted(by: { $0.date > $1.date }).prefix(18) {
                if let prompt = extractFirstUserPromptFromJSONL(item.url, maxReadBytes: 96 * 1024) {
                    lines.append((item.date, "[\(MacIO.dayISO(item.date)) | Claude Code · \(item.project)] \(prompt)"))
                }
            }
        }

        // Codex JSONLs
        let codexRoot = homeDirectory.appendingPathComponent(".codex/sessions", isDirectory: true)
        if let enumerator = fm.enumerator(at: codexRoot, includingPropertiesForKeys: [.contentModificationDateKey, .fileSizeKey], options: [.skipsHiddenFiles]) {
            var codexFiles: [(date: Date, url: URL)] = []
            var inspected = 0
            while let url = enumerator.nextObject() as? URL {
                inspected += 1
                if inspected > 500 { break }
                guard url.pathExtension == "jsonl",
                      let v = try? url.resourceValues(forKeys: [.contentModificationDateKey, .fileSizeKey]),
                      let mod = v.contentModificationDate, mod >= cutoff, (v.fileSize ?? 0) > 64 else { continue }
                codexFiles.append((mod, url))
            }
            for item in codexFiles.sorted(by: { $0.date > $1.date }).prefix(14) {
                if let prompt = extractFirstUserPromptFromJSONL(item.url, maxReadBytes: 96 * 1024) {
                    lines.append((item.date, "[\(MacIO.dayISO(item.date)) | Codex] \(prompt)"))
                }
            }
        }

        guard !lines.isEmpty else { return }
        lines.sort { $0.date > $1.date }
        var seen: Set<String> = []
        let deduped = lines.map(\.line).filter { seen.insert($0.lowercased()).inserted }.prefix(18)
        out.append(DeviceNotePayload(
            title: "Recent AI Coding & Research Sessions", folder: "AI Activity",
            modifiedIso: MacIO.iso(lines.first?.date ?? now), excerpt: deduped.joined(separator: "\n")
        ))
    }

    private static func collectT3CodeThreads(homeDirectory: URL, now: Date, into out: inout [DeviceNotePayload]) {
        SQLiteSnapshot.with(homeDirectory.appendingPathComponent(".t3/userdata/statev2.sqlite").path) { snap in
            var table: String?
            snap.query("SELECT name FROM sqlite_master WHERE type='table' AND lower(name) LIKE '%thread%' LIMIT 8") { row in
                let name = row.string(0) ?? ""
                if table == nil, !name.isEmpty, snap.tableColumns(name).contains("title") { table = name }
            }
            guard let rawTable = table else { return }
            let safe = rawTable.filter { $0.isLetter || $0.isNumber || $0 == "_" }
            guard !safe.isEmpty else { return }
            let cols = snap.tableColumns(safe)
            let updatedCol = [("updated_at", "updated_at"), ("updatedat", "updatedAt"), ("created_at", "created_at"), ("createdat", "createdAt")]
                .first { cols.contains($0.0) }?.1
            let archivedClause = cols.contains("archived_at") ? "AND archived_at IS NULL"
                : (cols.contains("deleted_at") ? "AND deleted_at IS NULL" : "")
            let sql = """
                SELECT COALESCE(title, ''), \(SQLiteSnapshot.col(cols, "branch", "COALESCE(branch, '')")),
                       \(updatedCol.map { "COALESCE(\($0), '')" } ?? "''")
                FROM \(safe) WHERE LENGTH(TRIM(COALESCE(title, ''))) > 0 \(archivedClause)
                ORDER BY \(updatedCol ?? "ROWID") DESC LIMIT 20
                """
            var lines: [String] = []
            snap.query(sql) { row in
                guard let title = MacContextScrubber.cleanMessageSnippet(row.string(0) ?? "", maxChars: 110) else { return }
                let branch = row.clean(1, maxChars: 40), ts = MacContextScrubber.cleanText(String((row.string(2) ?? "").prefix(10)), maxChars: 16)
                let line = "\(ts.isEmpty ? "" : "[\(ts)] ")\(title)\(branch.isEmpty ? "" : " (\(branch))")"
                if !lines.contains(line) { lines.append(line) }
            }
            guard !lines.isEmpty else { return }
            out.append(DeviceNotePayload(
                title: "Recent Active Threads (T3 Code)", folder: "AI Activity",
                modifiedIso: MacIO.iso(now), excerpt: lines.prefix(16).joined(separator: "\n")
            ))
        }
    }

    /// Verb-only shell history profiler (NEVER emits arguments, paths, URLs, flags, or tokens).
    private static func collectScrubbedShellToolProfile(homeDirectory: URL, now: Date) -> DeviceNotePayload? {
        let ignored: Set<String> = [
            "cd", "ls", "ll", "la", "pwd", "cat", "echo", "clear", "exit", "rm", "cp", "mv",
            "mkdir", "touch", "head", "tail", "less", "more", "grep", "rg", "find", "fd",
            "sed", "awk", "wc", "sort", "uniq", "chmod", "chown", "sudo", "export", "unset",
            "env", "which", "type", "open", "pbcopy", "pbpaste", "true", "false", "sleep",
            "history", "man", "kill", "ps", "top", "df", "du", "curl", "wget", "for", "if", "while",
        ]
        var counts: [String: Int] = [:]
        var latestMod: Date?
        for rel in [".zsh_history", ".bash_history", ".local/share/fish/fish_history"] {
            let url = homeDirectory.appendingPathComponent(rel)
            guard let fh = try? FileHandle(forReadingFrom: url) else { continue }
            defer { try? fh.close() }
            let size = (try? fh.seekToEnd()) ?? 0
            guard size > 0 else { continue }
            try? fh.seek(toOffset: size - min(size, 96 * 1024))
            guard let data = try? fh.readToEnd(),
                  let text = String(data: data, encoding: .utf8) ?? String(data: data, encoding: .isoLatin1) else { continue }
            if let mod = try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate,
               latestMod == nil || mod > latestMod! { latestMod = mod }
            let isFish = rel.hasSuffix("fish_history")
            for rawLine in text.split(whereSeparator: \.isNewline) {
                var line = String(rawLine).trimmingCharacters(in: .whitespaces)
                if isFish {
                    guard line.hasPrefix("- cmd:") else { continue }
                    line = String(line.dropFirst(6)).trimmingCharacters(in: .whitespaces)
                } else if line.hasPrefix(":"), let semi = line.firstIndex(of: ";") {
                    line = String(line[line.index(after: semi)...]).trimmingCharacters(in: .whitespaces)
                }
                guard !line.isEmpty, !line.hasPrefix("#"),
                      let tok = line.split(whereSeparator: \.isWhitespace).first(where: { !$0.contains("=") && $0 != "sudo" && $0 != "env" }) else { continue }
                let verb = URL(fileURLWithPath: String(tok)).lastPathComponent.lowercased()
                guard (2...28).contains(verb.count), !ignored.contains(verb),
                      verb.allSatisfy({ $0.isLetter || $0.isNumber || $0 == "-" || $0 == "_" }) else { continue }
                counts[verb, default: 0] += 1
            }
        }
        let top = counts.filter { $0.value >= 2 }.sorted { $0.value > $1.value }.prefix(24).map { "\($0.key) (\($0.value)x)" }
        guard !top.isEmpty else { return nil }
        return DeviceNotePayload(
            title: "Developer & Shell Tools Used Recently", folder: "AI Activity",
            modifiedIso: MacIO.iso(latestMod ?? now),
            excerpt: "Top recurring CLI tools from shell history (tool names only): " + top.joined(separator: ", ")
        )
    }

    private static func stripYAMLFrontmatter(_ text: String) -> String {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard trimmed.hasPrefix("---") else { return trimmed }
        let lines = trimmed.split(separator: "\n", omittingEmptySubsequences: false)
        if lines.count > 2, let end = lines.dropFirst().firstIndex(where: { $0.trimmingCharacters(in: .whitespaces) == "---" }) {
            return lines[(end + 1)...].joined(separator: "\n")
        }
        return trimmed
    }

    private static func friendlyClaudeProjectName(_ encodedDir: String) -> String {
        let parts = encodedDir.split(separator: "-").map(String.init)
        if let idx = parts.firstIndex(where: { ["dev", "Projects", "Code", "src"].contains($0) }), idx + 1 < parts.count {
            return MacContextScrubber.cleanText(parts[(idx + 1)...].joined(separator: "-"), maxChars: 40)
        }
        return MacContextScrubber.cleanText(parts.last ?? encodedDir, maxChars: 40)
    }

    private static func extractFirstUserPromptFromJSONL(_ url: URL, maxReadBytes: Int) -> String? {
        guard let fh = try? FileHandle(forReadingFrom: url) else { return nil }
        defer { try? fh.close() }
        guard let data = try? fh.read(upToCount: maxReadBytes), let text = String(data: data, encoding: .utf8) else { return nil }
        for line in text.split(whereSeparator: \.isNewline).prefix(40) {
            guard let lineData = line.data(using: .utf8),
                  let obj = try? JSONSerialization.jsonObject(with: lineData) as? [String: Any] else { continue }
            var candidate: String?
            if (obj["type"] as? String) == "user", let msg = obj["message"] as? [String: Any] {
                candidate = (msg["content"] as? String)
                    ?? (msg["content"] as? [[String: Any]])?.first(where: {
                        ($0["type"] as? String) == "text" && !(($0["text"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
                    })?["text"] as? String
            } else if let payload = obj["payload"] as? [String: Any] {
                if (payload["type"] as? String) == "user_message" {
                    candidate = payload["message"] as? String
                } else if (payload["role"] as? String) == "user", let arr = payload["content"] as? [[String: Any]] {
                    candidate = arr.compactMap { $0["text"] as? String }.first { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
                }
            }
            guard let raw = candidate?.trimmingCharacters(in: .whitespacesAndNewlines),
                  raw.count >= 8, !raw.hasPrefix("<"), !raw.hasPrefix("# AGENTS.md"),
                  !raw.hasPrefix("This session is being continued") else { continue }
            let firstLine = raw.split(whereSeparator: \.isNewline).first.map(String.init) ?? raw
            if let clean = MacContextScrubber.cleanMessageSnippet(firstLine, maxChars: 140), clean.count >= 8 { return clean }
        }
        return nil
    }
}
#endif
