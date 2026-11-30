#if os(macOS)
import Foundation

/// Privacy-safe local AI / LLM coding-agent usage & leverage telemetry analyzer (180-day window).
///
/// Reads ONLY structural metadata (timestamps, provider/model names, token counters, human-prompt vs
/// autonomous-agent turn counts, orchestrator run/edit/command counts) — NEVER prompt or response text.
///
/// Supported local coding-agent telemetry stores:
/// - Claude Code: `~/.claude/projects/*/*.jsonl`
/// - Codex: `~/.codex/sessions/*/*/*/*.jsonl`
/// - Antigravity: `~/.t3/userdata/providers/antigravity/**/transcript.jsonl` & `~/.gemini/antigravity/**/transcript.jsonl`
/// - T3 Code Orchestrator: `~/.t3/userdata/statev2.sqlite` (non-overlapping provider tokens + total runs/subagents/edits/commands)
public enum MacAIUsageAnalyzer {
    public struct ProviderUsage30d: Sendable, Equatable {
        public let provider: String
        public let humanPrompts: Int
        public let agentTurns: Int
        public let outputTokens: Int64
        public let inputAndCacheTokens: Int64
    }

    public struct AIUsageReport: Sendable, Equatable {
        public let capturedAt: Date
        public let weeklyHumanPromptsLast8: [Int]      // [W-7 .. W0]
        public let weeklyAgentTurnsLast8: [Int]        // [W-7 .. W0]
        public let weeklyOutputTokensLast8: [Int64]    // [W-7 .. W0]
        public let monthlyOutputTokensLast6: [Int64]   // [M-5 .. M0]
        public let humanPromptHours30d: [Int]          // 24 local clock hours
        public let agentTurnHours30d: [Int]            // 24 local clock hours
        public let agentOutputTokensByHour30d: [Int64] // 24 local clock hours
        public let providers30d: [ProviderUsage30d]
        public let topModels30d: [(model: String, outputTokens: Int64)]
        public let total30dHumanPrompts: Int
        public let total30dAgentTurns: Int
        public let total30dOutputTokens: Int64
        public let total30dInputAndCacheTokens: Int64
        public let total180dOutputTokens: Int64
        public let orchestratorRuns30d: Int
        public let orchestratorSubagents30d: Int
        public let orchestratorFileChanges30d: Int
        public let orchestratorCommands30d: Int

        public static func == (lhs: AIUsageReport, rhs: AIUsageReport) -> Bool {
            lhs.capturedAt == rhs.capturedAt
                && lhs.weeklyHumanPromptsLast8 == rhs.weeklyHumanPromptsLast8
                && lhs.weeklyAgentTurnsLast8 == rhs.weeklyAgentTurnsLast8
                && lhs.weeklyOutputTokensLast8 == rhs.weeklyOutputTokensLast8
                && lhs.monthlyOutputTokensLast6 == rhs.monthlyOutputTokensLast6
                && lhs.humanPromptHours30d == rhs.humanPromptHours30d
                && lhs.agentTurnHours30d == rhs.agentTurnHours30d
                && lhs.agentOutputTokensByHour30d == rhs.agentOutputTokensByHour30d
                && lhs.providers30d == rhs.providers30d
                && lhs.total30dHumanPrompts == rhs.total30dHumanPrompts
                && lhs.total30dAgentTurns == rhs.total30dAgentTurns
                && lhs.total30dOutputTokens == rhs.total30dOutputTokens
                && lhs.total30dInputAndCacheTokens == rhs.total30dInputAndCacheTokens
                && lhs.total180dOutputTokens == rhs.total180dOutputTokens
                && lhs.orchestratorRuns30d == rhs.orchestratorRuns30d
                && lhs.orchestratorSubagents30d == rhs.orchestratorSubagents30d
                && lhs.orchestratorFileChanges30d == rhs.orchestratorFileChanges30d
                && lhs.orchestratorCommands30d == rhs.orchestratorCommands30d
        }

        public var hasData: Bool {
            total180dOutputTokens > 0 || total30dHumanPrompts > 0 || orchestratorRuns30d > 0
        }
    }

    private struct Accumulator {
        let nowSec: Double
        let cal: Calendar
        var weeklyHuman = [Int](repeating: 0, count: 8)
        var weeklyAgent = [Int](repeating: 0, count: 8)
        var weeklyOut = [Int64](repeating: 0, count: 8)
        var monthlyOut = [Int64](repeating: 0, count: 6)
        var humanHours30d = [Int](repeating: 0, count: 24)
        var agentHours30d = [Int](repeating: 0, count: 24)
        var agentOutHours30d = [Int64](repeating: 0, count: 24)
        var byProvider30d: [String: (hp: Int, at: Int, out: Int64, inp: Int64)] = [:]
        var byModel30d: [String: Int64] = [:]
        var total30dHP = 0
        var total30dAT = 0
        var total30dOut: Int64 = 0
        var total30dInCache: Int64 = 0
        var total180dOut: Int64 = 0

        mutating func recordHumanPrompt(provider: String, timestamp: Double) {
            let ageDays = (nowSec - timestamp) / 86_400.0
            guard ageDays >= -1 && ageDays <= 180 else { return }
            let clamped = max(0, ageDays)
            let wAgo = Int(clamped / 7.0)
            if wAgo < 8 { weeklyHuman[7 - wAgo] += 1 }
            if clamped < 30 {
                total30dHP += 1
                var p = byProvider30d[provider] ?? (0, 0, 0, 0)
                p.hp += 1
                byProvider30d[provider] = p
                let hr = cal.component(.hour, from: Date(timeIntervalSince1970: timestamp))
                if (0..<24).contains(hr) { humanHours30d[hr] += 1 }
            }
        }

        mutating func recordAgentTurn(
            provider: String,
            model: String?,
            timestamp: Double,
            inputTokens: Int64,
            cacheTokens: Int64,
            outputTokens: Int64
        ) {
            let ageDays = (nowSec - timestamp) / 86_400.0
            guard ageDays >= -1 && ageDays <= 180 else { return }
            let clamped = max(0, ageDays)
            let safeOut = max(0, outputTokens)
            let safeInCache = max(0, inputTokens) + max(0, cacheTokens)
            total180dOut += safeOut

            let wAgo = Int(clamped / 7.0)
            if wAgo < 8 {
                let idx = 7 - wAgo
                weeklyAgent[idx] += 1
                weeklyOut[idx] += safeOut
            }
            let mAgo = min(5, Int(clamped / 30.0))
            monthlyOut[5 - mAgo] += safeOut

            if clamped < 30 {
                total30dAT += 1
                total30dOut += safeOut
                total30dInCache += safeInCache
                var p = byProvider30d[provider] ?? (0, 0, 0, 0)
                p.at += 1
                p.out += safeOut
                p.inp += safeInCache
                byProvider30d[provider] = p
                if let m = model?.trimmingCharacters(in: .whitespacesAndNewlines), !m.isEmpty, safeOut > 0 {
                    byModel30d[m, default: 0] += safeOut
                }
                let hr = cal.component(.hour, from: Date(timeIntervalSince1970: timestamp))
                if (0..<24).contains(hr) {
                    agentHours30d[hr] += 1
                    agentOutHours30d[hr] += safeOut
                }
            }
        }
    }

    public static func analyze(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        now: Date = Date()
    ) -> AIUsageReport {
        let cutoff180 = now.addingTimeInterval(-180 * 86_400)
        var acc = Accumulator(nowSec: now.timeIntervalSince1970, cal: Calendar.current)

        let scannedClaude = scanClaudeProjects(homeDirectory: homeDirectory, cutoff: cutoff180, acc: &acc)
        let scannedCodex = scanCodexSessions(homeDirectory: homeDirectory, cutoff: cutoff180, acc: &acc)
        let scannedAntigravity = scanAntigravityTranscripts(homeDirectory: homeDirectory, cutoff: cutoff180, acc: &acc)
        let orch = scanT3CodeSQLite(
            homeDirectory: homeDirectory,
            now: now,
            skipProviders: Set([
                scannedClaude ? "claudeagent" : "",
                scannedCodex ? "codex" : "",
                scannedAntigravity ? "antigravity" : "",
            ].filter { !$0.isEmpty }),
            acc: &acc
        )

        let providers = acc.byProvider30d
            .map { ProviderUsage30d(provider: $0.key, humanPrompts: $0.value.hp, agentTurns: $0.value.at, outputTokens: $0.value.out, inputAndCacheTokens: $0.value.inp) }
            .sorted { $0.outputTokens != $1.outputTokens ? $0.outputTokens > $1.outputTokens : $0.agentTurns > $1.agentTurns }

        let topModels = acc.byModel30d
            .sorted { $0.value > $1.value }
            .prefix(6)
            .map { (model: $0.key, outputTokens: $0.value) }

        return AIUsageReport(
            capturedAt: now,
            weeklyHumanPromptsLast8: acc.weeklyHuman,
            weeklyAgentTurnsLast8: acc.weeklyAgent,
            weeklyOutputTokensLast8: acc.weeklyOut,
            monthlyOutputTokensLast6: acc.monthlyOut,
            humanPromptHours30d: acc.humanHours30d,
            agentTurnHours30d: acc.agentHours30d,
            agentOutputTokensByHour30d: acc.agentOutHours30d,
            providers30d: providers,
            topModels30d: topModels,
            total30dHumanPrompts: acc.total30dHP,
            total30dAgentTurns: acc.total30dAT,
            total30dOutputTokens: acc.total30dOut,
            total30dInputAndCacheTokens: acc.total30dInCache,
            total180dOutputTokens: acc.total180dOut,
            orchestratorRuns30d: orch.runs30d,
            orchestratorSubagents30d: orch.subagents30d,
            orchestratorFileChanges30d: orch.fileChanges30d,
            orchestratorCommands30d: orch.commands30d
        )
    }

    // MARK: 1. Claude Code (~/.claude/projects/*/*.jsonl + */subagents/*.jsonl)

    private static func scanClaudeProjects(homeDirectory: URL, cutoff: Date, acc: inout Accumulator) -> Bool {
        let root = homeDirectory.appendingPathComponent(".claude/projects", isDirectory: true)
        // Include both top-level session JSONLs (depth 2) AND nested subagent JSONLs (depths 4 & 6).
        let files = recentMatchingFiles(in: root, maxDepth: 8, suffix: ".jsonl", cutoff: cutoff, limit: 4_000)
        guard !files.isEmpty else { return false }

        let needleUsage = Data("\"usage\"".utf8)
        let needleUser = Data("\"type\":\"user\"".utf8)
        let needleUserSp = Data("\"type\": \"user\"".utf8)
        let needleToolResult = Data("\"tool_result\"".utf8)
        let needleSidechain = Data("\"isSidechain\":true".utf8)
        let needleSidechainSp = Data("\"isSidechain\": true".utf8)

        struct ClaudeMsgUsage {
            var model: String?
            var ts: Double
            var inputTokens: Int64
            var cacheTokens: Int64
            var outputTokens: Int64
        }

        for file in files {
            let isSubagentFile = file.path.contains("/subagents/")
            // Claude Code writes one JSONL row per content block (thinking/text/tool_use) sharing the SAME `message.id`.
            // Deduplicate per `message.id` (taking max token counters per API call) so output tokens are never overcounted.
            var byMessageID: [String: ClaudeMsgUsage] = [:]
            var unkeyedTurns: [ClaudeMsgUsage] = []

            forEachLine(in: file) { line in
                if line.range(of: needleUsage) != nil {
                    guard let ts = extractISOTimestamp(in: line, key: "\"timestamp\"") else { return }
                    let inTok = extractInt64(in: line, key: "\"input_tokens\"") ?? 0
                    let outTok = extractInt64(in: line, key: "\"output_tokens\"") ?? 0
                    let cacheR = extractInt64(in: line, key: "\"cache_read_input_tokens\"") ?? 0
                    let cacheW = extractInt64(in: line, key: "\"cache_creation_input_tokens\"") ?? 0
                    guard inTok > 0 || outTok > 0 || cacheR > 0 else { return }
                    let model = extractString(in: line, key: "\"model\"")
                    let msgSlice = sliceAfter(line, key: "\"message\"") ?? line
                    let msgID = extractString(in: msgSlice, key: "\"id\"")
                    let entry = ClaudeMsgUsage(
                        model: model,
                        ts: ts,
                        inputTokens: inTok,
                        cacheTokens: cacheR + cacheW,
                        outputTokens: outTok
                    )
                    if let mid = msgID, !mid.isEmpty {
                        if var prev = byMessageID[mid] {
                            prev.inputTokens = max(prev.inputTokens, entry.inputTokens)
                            prev.cacheTokens = max(prev.cacheTokens, entry.cacheTokens)
                            prev.outputTokens = max(prev.outputTokens, entry.outputTokens)
                            if prev.model == nil { prev.model = entry.model }
                            byMessageID[mid] = prev
                        } else {
                            byMessageID[mid] = entry
                        }
                    } else {
                        unkeyedTurns.append(entry)
                    }
                } else if !isSubagentFile,
                          line.range(of: needleUser) != nil || line.range(of: needleUserSp) != nil
                {
                    // Exclude automatic tool_result callbacks & subagent/sidechain dispatches so only direct human prompts count.
                    guard line.range(of: needleToolResult) == nil,
                          line.range(of: needleSidechain) == nil,
                          line.range(of: needleSidechainSp) == nil,
                          let ts = extractISOTimestamp(in: line, key: "\"timestamp\"")
                    else { return }
                    acc.recordHumanPrompt(provider: "Claude Code", timestamp: ts)
                }
            }

            for entry in byMessageID.values {
                acc.recordAgentTurn(
                    provider: "Claude Code",
                    model: entry.model,
                    timestamp: entry.ts,
                    inputTokens: entry.inputTokens,
                    cacheTokens: entry.cacheTokens,
                    outputTokens: entry.outputTokens
                )
            }
            for entry in unkeyedTurns {
                acc.recordAgentTurn(
                    provider: "Claude Code",
                    model: entry.model,
                    timestamp: entry.ts,
                    inputTokens: entry.inputTokens,
                    cacheTokens: entry.cacheTokens,
                    outputTokens: entry.outputTokens
                )
            }
        }
        return true
    }

    // MARK: 2. Codex (~/.codex/sessions/*/*/*/*.jsonl)

    private static func scanCodexSessions(homeDirectory: URL, cutoff: Date, acc: inout Accumulator) -> Bool {
        let root = homeDirectory.appendingPathComponent(".codex/sessions", isDirectory: true)
        let files = recentMatchingFiles(in: root, maxDepth: 5, suffix: ".jsonl", cutoff: cutoff, limit: 500)
        guard !files.isEmpty else { return false }

        let needleRecord = Data("\"token_usage_record\"".utf8)
        let needleTokenCount = Data("\"token_count\"".utf8)
        let needleUserMsg = Data("\"user_message\"".utf8)
        let needleRoleUser = Data("\"role\":\"user\"".utf8)
        let needleRoleUserSp = Data("\"role\": \"user\"".utf8)
        let needleLastUsage = Data("\"last_token_usage\"".utf8)

        for file in files {
            var sawUsageRecord = false
            var lastUserPromptTs: Double = -1_000
            forEachLine(in: file) { line in
                if line.range(of: needleRecord) != nil {
                    sawUsageRecord = true
                    guard let ts = extractISOTimestamp(in: line, key: "\"timestamp\""),
                          let usageSlice = sliceAfter(line, key: "\"usage\"")
                    else { return }
                    let inTok = extractInt64(in: usageSlice, key: "\"input_tokens\"") ?? 0
                    let cacheTok = extractInt64(in: usageSlice, key: "\"cached_input_tokens\"") ?? 0
                    let outTok = extractInt64(in: usageSlice, key: "\"output_tokens\"") ?? 0
                    let reasTok = extractInt64(in: usageSlice, key: "\"reasoning_output_tokens\"") ?? 0
                    guard inTok > 0 || outTok > 0 else { return }
                    acc.recordAgentTurn(
                        provider: "Codex",
                        model: "codex",
                        timestamp: ts,
                        inputTokens: inTok,
                        cacheTokens: cacheTok,
                        outputTokens: outTok + reasTok
                    )
                } else if !sawUsageRecord && line.range(of: needleTokenCount) != nil,
                          let lastSlice = sliceAfter(line, key: "\"last_token_usage\""),
                          line.range(of: needleLastUsage) != nil,
                          let ts = extractISOTimestamp(in: line, key: "\"timestamp\"")
                {
                    let inTok = extractInt64(in: lastSlice, key: "\"input_tokens\"") ?? 0
                    let cacheTok = extractInt64(in: lastSlice, key: "\"cached_input_tokens\"") ?? 0
                    let outTok = extractInt64(in: lastSlice, key: "\"output_tokens\"") ?? 0
                    let reasTok = extractInt64(in: lastSlice, key: "\"reasoning_output_tokens\"") ?? 0
                    guard inTok > 0 || outTok > 0 else { return }
                    acc.recordAgentTurn(
                        provider: "Codex",
                        model: "codex",
                        timestamp: ts,
                        inputTokens: inTok,
                        cacheTokens: cacheTok,
                        outputTokens: outTok + reasTok
                    )
                } else if line.range(of: needleUserMsg) != nil || line.range(of: needleRoleUser) != nil || line.range(of: needleRoleUserSp) != nil {
                    guard let ts = extractISOTimestamp(in: line, key: "\"timestamp\"") else { return }
                    // Deduplicate multi-part user context frames emitted within 2 seconds of one prompt.
                    if abs(ts - lastUserPromptTs) >= 2.0 {
                        lastUserPromptTs = ts
                        acc.recordHumanPrompt(provider: "Codex", timestamp: ts)
                    }
                }
            }
        }
        return true
    }

    // MARK: 3. Antigravity (transcript.jsonl — skips transcript_full.jsonl to avoid double-counting)

    private static func scanAntigravityTranscripts(homeDirectory: URL, cutoff: Date, acc: inout Accumulator) -> Bool {
        let roots = [
            homeDirectory.appendingPathComponent(".t3/userdata/providers/antigravity", isDirectory: true),
            homeDirectory.appendingPathComponent(".gemini/antigravity/brain", isDirectory: true),
        ]
        var files: [URL] = []
        for r in roots {
            files.append(contentsOf: recentMatchingFiles(in: r, maxDepth: 7, exactFileName: "transcript.jsonl", cutoff: cutoff, limit: 500))
        }
        guard !files.isEmpty else { return false }

        let needlePlanner = Data("\"PLANNER_RESPONSE\"".utf8)
        let needleUserInput = Data("\"USER_INPUT\"".utf8)
        let needleUserExplicit = Data("\"USER_EXPLICIT\"".utf8)

        for file in files {
            forEachLine(in: file) { line in
                if line.range(of: needlePlanner) != nil {
                    guard let ts = extractISOTimestamp(in: line, key: "\"created_at\"") else { return }
                    let inTok = extractInt64(in: line, key: "\"input_tokens\"") ?? 0
                    let outTok = extractInt64(in: line, key: "\"output_tokens\"") ?? 0
                    let cacheR = extractInt64(in: line, key: "\"cache_read_tokens\"") ?? 0
                    guard inTok > 0 || outTok > 0 || cacheR > 0 else { return }
                    let model = extractString(in: line, key: "\"model\"")
                    acc.recordAgentTurn(
                        provider: "Antigravity",
                        model: model,
                        timestamp: ts,
                        inputTokens: inTok,
                        cacheTokens: cacheR,
                        outputTokens: outTok
                    )
                } else if line.range(of: needleUserInput) != nil && line.range(of: needleUserExplicit) != nil {
                    guard let ts = extractISOTimestamp(in: line, key: "\"created_at\"") else { return }
                    acc.recordHumanPrompt(provider: "Antigravity", timestamp: ts)
                }
            }
        }
        return true
    }

    // MARK: 4. T3 Code SQLite (~/.t3/userdata/statev2.sqlite)

    private static func scanT3CodeSQLite(
        homeDirectory: URL,
        now: Date,
        skipProviders: Set<String>,
        acc: inout Accumulator
    ) -> (runs30d: Int, subagents30d: Int, fileChanges30d: Int, commands30d: Int) {
        let dbPath = homeDirectory.appendingPathComponent(".t3/userdata/statev2.sqlite").path
        return SQLiteSnapshot.with(dbPath, default: (0, 0, 0, 0)) { snap in
            let cut30ISO = MacIO.iso(now.addingTimeInterval(-30 * 86_400))
            let cut180ISO = MacIO.iso(now.addingTimeInterval(-180 * 86_400))

            var runs30d = 0, subagents30d = 0, fileChanges30d = 0, commands30d = 0

            if snap.hasTable("orchestration_v2_projection_runs") {
                snap.query("SELECT COUNT(*) FROM orchestration_v2_projection_runs WHERE requested_at >= '\(cut30ISO)'") { r in
                    runs30d = Int(r.int64(0))
                }
            }
            if snap.hasTable("orchestration_v2_projection_subagents") {
                snap.query("SELECT COUNT(*) FROM orchestration_v2_projection_subagents WHERE started_at >= '\(cut30ISO)'") { r in
                    subagents30d = Int(r.int64(0))
                }
            }
            if snap.hasTable("orchestration_v2_projection_turn_items") {
                snap.query("""
                    SELECT type, COUNT(*) FROM orchestration_v2_projection_turn_items
                    WHERE updated_at >= '\(cut30ISO)' AND type IN ('file_change', 'command_execution')
                    GROUP BY type
                    """) { r in
                    let tp = r.trimmed(0)
                    if tp == "file_change" { fileChanges30d = Int(r.int64(1)) }
                    else if tp == "command_execution" { commands30d = Int(r.int64(1)) }
                }
            }

            // Pull provider turns for any provider NOT already covered by the JSONL scanners (e.g. `pi`, `opencode`)
            // so we capture 100% of T3 Code LLM token usage with ZERO double counting!
            if snap.hasTable("orchestration_v2_projection_provider_turns"),
               snap.hasTable("orchestration_v2_projection_provider_threads")
            {
                let sql = """
                    SELECT lower(COALESCE(pt.provider, '')), COALESCE(t.started_at, t.completed_at, ''), COALESCE(t.payload_json, '')
                    FROM orchestration_v2_projection_provider_turns t
                    JOIN orchestration_v2_projection_provider_threads pt ON pt.provider_thread_id = t.provider_thread_id
                    WHERE COALESCE(t.started_at, t.completed_at, '') >= '\(cut180ISO)'
                      AND (t.payload_json LIKE '%TokenUsage%' OR t.payload_json LIKE '%tokenUsage%')
                    """
                snap.query(sql) { r in
                    let provRaw = r.trimmed(0)
                    guard !provRaw.isEmpty, !skipProviders.contains(provRaw) else { return }
                    let tsStr = r.trimmed(1)
                    guard let ts = parseFastISO(tsStr) else { return }
                    let payload = Data(r.trimmed(2).utf8)
                    let usageSlice = sliceAfter(payload, key: "\"turnTokenUsage\"") ?? sliceAfter(payload, key: "\"tokenUsage\"") ?? payload
                    let inTok = extractInt64(in: usageSlice, key: "\"inputTokens\"") ?? 0
                    let cacheTok = (extractInt64(in: usageSlice, key: "\"cachedInputTokens\"") ?? 0)
                        + (extractInt64(in: usageSlice, key: "\"cacheCreationTokens\"") ?? 0)
                    let outTok = (extractInt64(in: usageSlice, key: "\"outputTokens\"") ?? 0)
                        + (extractInt64(in: usageSlice, key: "\"reasoningTokens\"") ?? 0)
                    guard inTok > 0 || outTok > 0 else { return }
                    let label = "T3/\(provRaw)"
                    let model = extractString(in: payload, key: "\"model\"")
                    acc.recordAgentTurn(provider: label, model: model, timestamp: ts, inputTokens: inTok, cacheTokens: cacheTok, outputTokens: outTok)
                    acc.recordHumanPrompt(provider: label, timestamp: ts)
                }
            }

            return (runs30d, subagents30d, fileChanges30d, commands30d)
        }
    }

    // MARK: Formatting for 180-Day Longitudinal Prompt Block

    public static func formatSummaryLines(_ r: AIUsageReport, gitWeeklyLast8: [Int]) -> [String] {
        guard r.hasData else { return [] }
        var lines: [String] = []

        let hpStr = r.weeklyHumanPromptsLast8.enumerated().map { "W-\(7 - $0.offset):\($0.element)" }.joined(separator: ", ")
        let outStr = r.weeklyOutputTokensLast8.enumerated().map { "W-\(7 - $0.offset):\(formatTokens($0.element))" }.joined(separator: ", ")
        let mStr = r.monthlyOutputTokensLast6.enumerated().map { "M-\(5 - $0.offset):\(formatTokens($0.element))" }.joined(separator: ", ")

        let leverageStr: String = {
            guard r.total30dHumanPrompts > 0 else { return "" }
            let ratio = Double(r.total30dAgentTurns) / Double(r.total30dHumanPrompts)
            return String(format: " (%.1fx autonomous agent turns per human prompt)", ratio)
        }()

        lines.append("- AI / LLM Coding-Agent Telemetry (30d): \(r.total30dHumanPrompts) human steering prompts -> \(r.total30dAgentTurns) agent turns\(leverageStr), \(formatTokens(r.total30dOutputTokens)) output tokens, \(formatTokens(r.total30dInputAndCacheTokens)) input+cache tokens (180d output: \(formatTokens(r.total180dOutputTokens)))")
        lines.append("- 8-Week Human Steering Prompts (oldest -> W0=last 7d): \(hpStr)")
        lines.append("- 8-Week AI Output Tokens (oldest -> W0=last 7d): \(outStr)")
        if r.monthlyOutputTokensLast6.reduce(0, +) > 0 {
            lines.append("- 6-Month Monthly AI Output Tokens (180d arc): \(mStr)")
        }

        if !r.providers30d.isEmpty {
            let pStr = r.providers30d.prefix(5).map {
                "\($0.provider): \(formatTokens($0.outputTokens)) out / \($0.agentTurns) turns (\($0.humanPrompts) prompts)"
            }.joined(separator: "; ")
            lines.append("- AI Provider Breakdown (30d): \(pStr)")
        }
        if r.orchestratorRuns30d > 0 {
            lines.append("- Local Agent Orchestrator Activity (30d, T3 Code): \(r.orchestratorRuns30d) runs, \(r.orchestratorSubagents30d) subagents, \(r.orchestratorFileChanges30d) file edits, \(r.orchestratorCommands30d) shell commands")
        }

        // Cross-check AI output velocity against Git commit velocity in W0 vs prior 4-week average!
        let curOut = r.weeklyOutputTokensLast8[7]
        let prior4OutAvg = Double(r.weeklyOutputTokensLast8[3...6].reduce(0, +)) / 4.0
        if gitWeeklyLast8.count == 8 {
            let curGit = gitWeeklyLast8[7]
            let prior4GitAvg = Double(gitWeeklyLast8[3...6].reduce(0, +)) / 4.0
            if prior4GitAvg >= 12, Double(curGit) <= prior4GitAvg * 0.50, prior4OutAvg > 0 {
                if Double(curOut) >= prior4OutAvg * 0.70 {
                    lines.append("- AI-vs-Git Production Cross-Check: Git commits dipped in W0 (\(curGit) vs \(Int(prior4GitAvg.rounded()))/wk avg), YET AI output tokens stayed strong (\(formatTokens(curOut)) vs \(formatTokens(Int64(prior4OutAvg)))/wk avg) — heavy active AI-assisted building/refactoring/research is happening even if uncommitted or unshipped!")
                } else if Double(curOut) <= prior4OutAvg * 0.50 {
                    lines.append("- AI-vs-Git Production Cross-Check: BOTH Git commits (\(curGit) vs \(Int(prior4GitAvg.rounded()))/wk avg) AND AI output tokens (\(formatTokens(curOut)) vs \(formatTokens(Int64(prior4OutAvg)))/wk avg) dropped sharply in W0 — confirms a genuine step-back / anomaly (burnout, travel/event, or blocker) rather than uncommitted coding.")
                }
            }
        }

        // Separate Human Active Steering Hours vs Autonomous Background Agent Hours (30d)
        let activeHumanHrs = r.humanPromptHours30d.enumerated().filter { $0.element >= 3 }.map { String(format: "%02dh:%d", $0.offset, $0.element) }
        if !activeHumanHrs.isEmpty {
            lines.append("- Human AI-Steering Clock (30d prompts/hr): \(activeHumanHrs.joined(separator: ", "))")
        }
        let autoOnlyHrs = (0..<24).compactMap { h -> String? in
            let at = r.agentTurnHours30d[h], hp = r.humanPromptHours30d[h], out = r.agentOutputTokensByHour30d[h]
            guard at >= 15, out >= 100_000, (hp == 0 || Double(at) / Double(max(1, hp)) >= 25.0) else { return nil }
            return String(format: "%02dh(%@ out, %d turns, %d human prompts)", h, formatTokens(out), at, hp)
        }
        if !autoOnlyHrs.isEmpty {
            lines.append("- Autonomous / Unattended AI Agent Hours (30d, high agent compute with minimal human steering): \(autoOnlyHrs.joined(separator: ", "))")
        }

        return lines
    }

    public static func formatTokens(_ n: Int64) -> String {
        if n >= 1_000_000_000 { return String(format: "%.1fB", Double(n) / 1_000_000_000.0) }
        if n >= 1_000_000 { return String(format: "%.1fM", Double(n) / 1_000_000.0) }
        if n >= 1_000 { return String(format: "%.1fK", Double(n) / 1_000.0) }
        return "\(n)"
    }

    // MARK: Fast Zero-Allocation Line & JSON-Field Extraction Helpers

    private static func recentMatchingFiles(
        in root: URL,
        maxDepth: Int,
        suffix: String? = nil,
        exactFileName: String? = nil,
        cutoff: Date,
        limit: Int
    ) -> [URL] {
        let fm = FileManager.default
        guard fm.fileExists(atPath: root.path) else { return [] }
        let baseComps = root.standardizedFileURL.pathComponents.count
        var found: [(Date, URL)] = []
        let keys: [URLResourceKey] = [.isDirectoryKey, .contentModificationDateKey, .fileSizeKey]
        guard let en = fm.enumerator(at: root, includingPropertiesForKeys: keys, options: [.skipsPackageDescendants]) else { return [] }
        while let url = en.nextObject() as? URL {
            let depth = url.standardizedFileURL.pathComponents.count - baseComps
            let v = try? url.resourceValues(forKeys: Set(keys))
            if v?.isDirectory == true {
                if depth >= maxDepth { en.skipDescendants() }
                continue
            }
            let name = url.lastPathComponent
            if let exact = exactFileName, name != exact { continue }
            if let suf = suffix, !name.hasSuffix(suf) { continue }
            let mod = v?.contentModificationDate ?? .distantPast
            guard mod >= cutoff, (v?.fileSize ?? 0) > 16 else { continue }
            found.append((mod, url))
        }
        return found.sorted { $0.0 > $1.0 }.prefix(limit).map(\.1)
    }

    private static func forEachLine(in url: URL, _ body: (Data) -> Void) {
        guard let data = try? Data(contentsOf: url, options: .mappedIfSafe), !data.isEmpty else { return }
        var start = data.startIndex
        let end = data.endIndex
        while start < end {
            let nl = data[start..<end].firstIndex(of: 0x0A) ?? end
            if nl > start {
                body(data[start..<nl])
            }
            start = nl < end ? data.index(after: nl) : end
        }
    }

    private static func sliceAfter(_ data: Data, key: String) -> Data? {
        let needle = Data(key.utf8)
        guard let r = data.range(of: needle) else { return nil }
        return data[r.upperBound...]
    }

    private static func extractInt64(in data: Data, key: String) -> Int64? {
        let needle = Data(key.utf8)
        guard let r = data.range(of: needle) else { return nil }
        var i = r.upperBound
        let end = data.endIndex
        // Seek ':'
        while i < end && data[i] != 0x3A { i = data.index(after: i) }
        guard i < end else { return nil }
        i = data.index(after: i)
        // Skip whitespace
        while i < end && (data[i] == 0x20 || data[i] == 0x09) { i = data.index(after: i) }
        guard i < end else { return nil }
        var value: Int64 = 0
        var digits = 0
        while i < end {
            let b = data[i]
            if b >= 0x30 && b <= 0x39 {
                let d = Int64(b - 0x30)
                if value <= (Int64.max - d) / 10 {
                    value = value * 10 + d
                }
                digits += 1
                i = data.index(after: i)
            } else {
                break
            }
        }
        return digits > 0 ? value : nil
    }

    private static func extractString(in data: Data, key: String) -> String? {
        let needle = Data(key.utf8)
        guard let r = data.range(of: needle) else { return nil }
        var i = r.upperBound
        let end = data.endIndex
        while i < end && data[i] != 0x3A { i = data.index(after: i) }
        guard i < end else { return nil }
        i = data.index(after: i)
        while i < end && (data[i] == 0x20 || data[i] == 0x09) { i = data.index(after: i) }
        guard i < end && data[i] == 0x22 else { return nil } // '"'
        i = data.index(after: i)
        let strStart = i
        var count = 0
        while i < end && count < 96 {
            let b = data[i]
            if b == 0x22 || b == 0x5C { break }
            i = data.index(after: i)
            count += 1
        }
        guard count > 0 else { return nil }
        return String(data: data[strStart..<i], encoding: .utf8)
    }

    private static func extractISOTimestamp(in data: Data, key: String) -> Double? {
        guard let raw = extractString(in: data, key: key) else { return nil }
        return parseFastISO(raw)
    }

    /// Ultra-fast ISO-8601 UTC timestamp parser (`YYYY-MM-DDTHH:MM:SS[.fff]Z`) avoiding ISO8601DateFormatter overhead in hot loops.
    static func parseFastISO(_ s: String) -> Double? {
        let b = Array(s.utf8)
        guard b.count >= 19, b[4] == 0x2D, b[7] == 0x2D, (b[10] == 0x54 || b[10] == 0x20), b[13] == 0x3A, b[16] == 0x3A else {
            return nil
        }
        func d2(_ i: Int) -> Int? {
            let a = Int(b[i]) - 48, c = Int(b[i + 1]) - 48
            return (0...9).contains(a) && (0...9).contains(c) ? a * 10 + c : nil
        }
        guard let yHi = d2(0), let yLo = d2(2), let mo = d2(5), let da = d2(8),
              let hr = d2(11), let mi = d2(14), let se = d2(17)
        else { return nil }
        let yr = yHi * 100 + yLo
        guard (2000...2100).contains(yr), (1...12).contains(mo), (1...31).contains(da),
              (0...23).contains(hr), (0...59).contains(mi), (0...60).contains(se)
        else { return nil }
        var tmVal = tm()
        tmVal.tm_year = Int32(yr - 1900)
        tmVal.tm_mon = Int32(mo - 1)
        tmVal.tm_mday = Int32(da)
        tmVal.tm_hour = Int32(hr)
        tmVal.tm_min = Int32(mi)
        tmVal.tm_sec = Int32(se)
        let unix = timegm(&tmVal)
        return unix > 0 ? Double(unix) : nil
    }
}
#endif
