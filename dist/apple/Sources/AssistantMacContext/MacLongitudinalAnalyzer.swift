#if os(macOS)
import Foundation
import TiloLive

/// Computes true 180-day (6-month) longitudinal trajectories directly from local SQLite databases,
/// Git history, and Calendar events BEFORE item caps truncate older months.
///
/// Gives the Chairman/CEO synthesizer macro context:
/// - 8-week weekly + 6-month monthly Git commit velocity & sprint-vs-recovery detection
/// - 180-day Apple Mail full-index org/stakeholder lifecycle (`0-30d` vs `31-90d` vs `91-180d`)
/// - 180-day Messages/WhatsApp per-contact velocity & median reply-latency drift
/// - 180-day Calendar (`-90d..+90d`) month-by-month meeting load & faded recurring syncs
public enum MacLongitudinalAnalyzer {
    public struct WeeklyGitBucket: Sendable, Equatable {
        public let weekIndex: Int // 0 = current 7d, 1 = prev 7d, ... 7 = 8 weeks ago
        public let commits: Int
    }

    public struct RepoArc: Sendable, Equatable {
        public let name: String
        public let commits180d: Int
        public let commits30d: Int
        public let commitsPrior150d: Int
        public let weeklyLast8: [Int] // index 0 = W-7 (oldest), index 7 = W0 (newest)
        public let monthlyLast6: [Int] // index 0 = M-5 (oldest), index 5 = M0 (newest)
    }

    public struct MailOrgArc: Sendable, Equatable {
        public let domain: String
        public let recent30d: Int
        public let mid31to90d: Int
        public let old91to180d: Int
        public var total180d: Int { recent30d + mid31to90d + old91to180d }
    }

    public struct ContactArc: Sendable, Equatable {
        public let name: String
        public let service: String
        public let recent14d: Int
        public let mid15to60d: Int
        public let old61to180d: Int
        public let recentMedianReplyMins: Int?
        public let baselineMedianReplyMins: Int?
        public var total180d: Int { recent14d + mid15to60d + old61to180d }
    }

    public struct CalendarMonthArc: Sendable, Equatable {
        public let label: String // e.g. "2026-10"
        public let meetingHours: Double
        public let eventCount: Int
    }

    public struct LongitudinalReport: Sendable, Equatable {
        public let capturedAt: Date
        public let totalWeeklyCommitsLast8: [Int] // [W-7 .. W0]
        public let totalMonthlyCommitsLast6: [Int] // [M-5 .. M0]
        public let principalWeeklyCommitsLast8: [Int] // [W-7 .. W0] filtered to principal's emails when multi-author
        public let sprintRecoveryNote: String
        public let repoArcs: [RepoArc]
        public let mailOrgArcs: [MailOrgArc]
        public let contactArcs: [ContactArc]
        public let calendarMonthlyArc: [CalendarMonthArc]
        public let fadedRecurringMeetings: [String]
        public let aiAugmentationNote: String
        public let aiUsageReport: MacAIUsageAnalyzer.AIUsageReport
        public let screenTimeHealth: MacContextScraper.ScreenTimeHealth
        public let verifiedHumanHours30d: [Int] // 24 local clock hours fusing switches, human AI prompts, browsing, sent comms & shell
        public let formattedPromptBlock: String
    }

    private static let gitEnv = ["PATH": "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin", "GIT_TERMINAL_PROMPT": "0", "GIT_OPTIONAL_LOCKS": "0"]

    private static let genericMailDomains: Set<String> = [
        "gmail.com", "googlemail.com", "icloud.com", "me.com", "mac.com",
        "outlook.com", "hotmail.com", "live.com", "yahoo.com", "proton.me", "protonmail.com",
        "gmx.de", "web.de", "t-online.de", "fastmail.com",
    ]

    public static func analyze(
        environment: MacContextScraper.Environment = MacContextScraper.Environment(),
        projects: [MacProjectScanner.DiscoveredProject],
        calendar: DeviceCalendarPayload?,
        apps: DeviceAppsPayload?,
        browsing: DeviceBrowsingPayload? = nil,
        mail: [DeviceMailThreadPayload]? = nil,
        contactsLookup: [String: String] = [:],
        authorEmails: Set<String> = [],
        runGitCLI: Bool = true
    ) -> LongitudinalReport {
        let now = environment.now
        let gitResult = analyzeGit180d(projects: projects, authorEmails: authorEmails, now: now, runGitCLI: runGitCLI)
        let mailArcs = analyzeMail180d(mailRootPath: environment.mailRootPath, now: now)
        let msgArcs = analyzeMessages180d(
            messagesDBPath: environment.messagesDBPath,
            whatsAppDBPath: environment.whatsAppDBPath,
            contactsLookup: contactsLookup,
            now: now
        )
        let (calMonthly, fadedRecurring) = analyzeCalendar180d(calendar: calendar, now: now)
        let aiNote = detectAIAugmentationContext(apps: apps, homeDirectory: environment.homeDirectory)
        let aiUsage = MacAIUsageAnalyzer.analyze(homeDirectory: environment.homeDirectory, now: now)
        let screenHealth = MacContextScraper.inspectScreenTimeHealth(knowledgeDBPath: environment.knowledgeDBPath, now: now)
        let verifiedHumanHrs = computeVerifiedHumanHours30d(
            appSwitchHours: screenHealth.appSwitchHours30d,
            aiPromptHours: aiUsage.humanPromptHours30d,
            browsing: browsing,
            mail: mail,
            homeDirectory: environment.homeDirectory,
            now: now
        )

        let block = formatBlock(
            totalWeekly: gitResult.totalWeekly,
            totalMonthly: gitResult.totalMonthly,
            principalWeekly: gitResult.principalWeekly,
            sprintNote: gitResult.sprintNote,
            repoArcs: gitResult.repoArcs,
            mailArcs: mailArcs,
            contactArcs: msgArcs,
            calMonthly: calMonthly,
            fadedRecurring: fadedRecurring,
            aiNote: aiNote,
            aiUsage: aiUsage,
            screenHealth: screenHealth,
            verifiedHumanHours: verifiedHumanHrs,
            rawAppHistogram: apps?.activeHoursHistogram ?? []
        )

        return LongitudinalReport(
            capturedAt: now,
            totalWeeklyCommitsLast8: gitResult.totalWeekly,
            totalMonthlyCommitsLast6: gitResult.totalMonthly,
            principalWeeklyCommitsLast8: gitResult.principalWeekly,
            sprintRecoveryNote: gitResult.sprintNote,
            repoArcs: gitResult.repoArcs,
            mailOrgArcs: mailArcs,
            contactArcs: msgArcs,
            calendarMonthlyArc: calMonthly,
            fadedRecurringMeetings: fadedRecurring,
            aiAugmentationNote: aiNote,
            aiUsageReport: aiUsage,
            screenTimeHealth: screenHealth,
            verifiedHumanHours30d: verifiedHumanHrs,
            formattedPromptBlock: block
        )
    }

    /// Fuses 5 independent proof-of-human-presence clocks (app focus switches, human AI prompts, browser page visits,
    /// sent emails, and interactive shell command timestamps) to verify WHICH hours the principal was genuinely active
    /// vs. passive/caffeinated machine uptime.
    private static func computeVerifiedHumanHours30d(
        appSwitchHours: [Int],
        aiPromptHours: [Int],
        browsing: DeviceBrowsingPayload?,
        mail: [DeviceMailThreadPayload]?,
        homeDirectory: URL,
        now: Date
    ) -> [Int] {
        var hours = [Int](repeating: 0, count: 24)
        let cal = Calendar.current
        let cut30 = now.addingTimeInterval(-30 * 86_400).timeIntervalSince1970

        if appSwitchHours.count == 24 {
            for h in 0..<24 { hours[h] += appSwitchHours[h] }
        }
        if aiPromptHours.count == 24 {
            for h in 0..<24 { hours[h] += aiPromptHours[h] * 2 }
        }
        for page in browsing?.recentPages ?? [] {
            if let ts = MacAIUsageAnalyzer.parseFastISO(page.visitedIso), ts >= cut30 {
                let hr = cal.component(.hour, from: Date(timeIntervalSince1970: ts))
                if (0..<24).contains(hr) { hours[hr] += 1 }
            }
        }
        for m in mail ?? [] where m.mailbox.lowercased().contains("sent") || m.sender.hasPrefix("To:") {
            if let ts = MacAIUsageAnalyzer.parseFastISO(m.dateIso), ts >= cut30 {
                let hr = cal.component(.hour, from: Date(timeIntervalSince1970: ts))
                if (0..<24).contains(hr) { hours[hr] += 2 }
            }
        }
        // Interactive ~/.zsh_history extended timestamps (`: 1732900000:0;cmd`)
        let zshURL = homeDirectory.appendingPathComponent(".zsh_history")
        if let data = try? Data(contentsOf: zshURL, options: .mappedIfSafe), !data.isEmpty {
            let tail = data.count > 262_144 ? data.suffix(262_144) : data
            if let text = String(data: tail, encoding: .utf8) ?? String(data: tail, encoding: .isoLatin1) {
                for line in text.split(whereSeparator: \.isNewline) where line.hasPrefix(": ") {
                    let rest = line.dropFirst(2)
                    if let colon = rest.firstIndex(of: ":"), let ts = Double(rest[..<colon]), ts >= cut30 {
                        let hr = cal.component(.hour, from: Date(timeIntervalSince1970: ts))
                        if (0..<24).contains(hr) { hours[hr] += 1 }
                    }
                }
            }
        }
        return hours
    }

    // MARK: 1. 180-Day Git Velocity, Anomaly & Burnout Forensics

    public static func analyzeGitTimestamps(
        _ timestampsByRepo: [(name: String, timestamps: [Double])],
        now: Date
    ) -> (totalWeekly: [Int], totalMonthly: [Int], sprintNote: String, repoArcs: [RepoArc]) {
        let nowSec = now.timeIntervalSince1970
        let secDay = 86_400.0
        var totalWeekly = [Int](repeating: 0, count: 8) // 0=W-7 .. 7=W0
        var totalMonthly = [Int](repeating: 0, count: 6) // 0=M-5 .. 5=M0
        var repoArcs: [RepoArc] = []

        for (name, timestamps) in timestampsByRepo {
            var w = [Int](repeating: 0, count: 8)
            var m = [Int](repeating: 0, count: 6)
            var c180 = 0, c30 = 0, cPrior = 0
            for ts in timestamps {
                let ageDays = (nowSec - ts) / secDay
                guard ageDays >= -1 && ageDays <= 180 else { continue }
                let clamped = max(0, ageDays)
                c180 += 1
                if clamped < 30 { c30 += 1 } else { cPrior += 1 }
                let weekAgo = Int(clamped / 7.0)
                if weekAgo < 8 {
                    let idx = 7 - weekAgo
                    w[idx] += 1
                    totalWeekly[idx] += 1
                }
                let monthAgo = min(5, Int(clamped / 30.0))
                let mIdx = 5 - monthAgo
                m[mIdx] += 1
                totalMonthly[mIdx] += 1
            }
            if c180 > 0 {
                repoArcs.append(RepoArc(
                    name: name,
                    commits180d: c180,
                    commits30d: c30,
                    commitsPrior150d: cPrior,
                    weeklyLast8: w,
                    monthlyLast6: m
                ))
            }
        }
        repoArcs.sort { $0.commits180d > $1.commits180d }

        let sprintNote = classifySprintRecovery(weekly: totalWeekly)
        return (totalWeekly, totalMonthly, sprintNote, repoArcs)
    }

    private static func classifySprintRecovery(weekly: [Int]) -> String {
        guard weekly.count == 8 else { return "" }
        let total = weekly.reduce(0, +)
        guard total >= 10 else { return "" }
        let currentW = weekly[7]
        let prevW = weekly[6]
        let priorWindow = Array(weekly[2...6]) // W-5..W-1
        let recentPrior4 = Array(weekly[3...6]) // W-4..W-1
        let peakPrior = priorWindow.max() ?? 0
        let avgPrior4 = Double(recentPrior4.reduce(0, +)) / Double(recentPrior4.count)
        let sortedNonZero = weekly.filter { $0 > 0 }.sorted()
        let median = sortedNonZero.isEmpty ? 0 : sortedNonZero[sortedNonZero.count / 2]

        // 2-week sustained drop after high-output sprint (possible compounding burnout or deep stall)
        if peakPrior >= 15,
           Double(currentW) <= Double(peakPrior) * 0.35,
           Double(prevW) <= Double(peakPrior) * 0.35,
           (weekly[2...5].max() ?? 0) >= 15
        {
            return "SUSTAINED 2-WEEK DROP-OFF / ANOMALY: Both W-1 (\(prevW)) and W0 (\(currentW)) dropped sharply below prior high-output weeks (peak \(peakPrior)/wk, 8-wk median \(median)/wk) — this is an unusual multi-week stall vs. baseline; diagnose root cause (post-sprint burnout, travel/event disruption, strategic blocker, or non-commit work) and define the concrete reset move."
        }
        // Steep 1-week anomaly drop immediately following productive prior weeks
        if peakPrior >= 15 && Double(currentW) <= max(Double(peakPrior) * 0.45, avgPrior4 * 0.55) {
            return "SHARP VELOCITY DROP-OFF / ANOMALY: Current week (\(currentW) commits) plunged sharply from prior high-output weeks (peak \(peakPrior)/wk, prior 4-wk avg \(Int(avgPrior4.rounded()))/wk, 8-wk median \(median)/wk) — this is an UNUSUAL STATE, not the baseline norm; interrogate why it happened (burnout/decompression after a heavy push, specific event/travel/meeting spike, unstated blocker, or non-code phase) and what fixes this state."
        }
        if currentW >= max(20, Int(Double(median) * 1.6)) {
            return "ACTIVE HIGH-OUTPUT SURGE: Current week (\(currentW) commits) is well above the 8-week median (\(median)/wk) — push to convert output into shippable milestones while watching for impending burnout or neglected strategic/stakeholder priorities."
        }
        return "Steady 8-week engineering cadence (current week \(currentW) commits, 8-wk median \(median)/wk, peak \(weekly.max() ?? 0)/wk)."
    }

    private static func analyzeGit180d(
        projects: [MacProjectScanner.DiscoveredProject],
        authorEmails: Set<String>,
        now: Date,
        runGitCLI: Bool
    ) -> (totalWeekly: [Int], totalMonthly: [Int], principalWeekly: [Int], sprintNote: String, repoArcs: [RepoArc]) {
        let zeroW = [Int](repeating: 0, count: 8)
        let zeroM = [Int](repeating: 0, count: 6)
        guard runGitCLI else { return (zeroW, zeroM, [], "", []) }
        let normalizedEmails = Set(authorEmails.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }.filter { !$0.isEmpty })
        let repos = projects.filter(\.isGitRepo).prefix(8)
        var rawByRepo: [(String, [Double])] = []
        var principalByRepo: [(String, [Double])] = []
        for repo in repos {
            guard let res = MacIO.runProcess(
                "/usr/bin/git",
                args: ["-C", repo.localURL.path, "log", "--since=180 days ago", "--pretty=format:%ct\t%ae"],
                env: gitEnv,
                timeout: 1.8
            ), res.status == 0,
                let out = String(data: res.data, encoding: .utf8)
            else { continue }
            var allTs: [Double] = []
            var myTs: [Double] = []
            for line in out.split(whereSeparator: \.isNewline) {
                let parts = line.split(separator: "\t", maxSplits: 1)
                guard let ts = Double(parts[0].trimmingCharacters(in: .whitespaces)) else { continue }
                allTs.append(ts)
                if !normalizedEmails.isEmpty, parts.count == 2 {
                    let email = parts[1].trimmingCharacters(in: .whitespaces).lowercased()
                    if normalizedEmails.contains(email) { myTs.append(ts) }
                }
            }
            if !allTs.isEmpty { rawByRepo.append((repo.name, allTs)) }
            if !myTs.isEmpty { principalByRepo.append((repo.name, myTs)) }
        }
        let allResult = analyzeGitTimestamps(rawByRepo, now: now)
        if !principalByRepo.isEmpty {
            let myResult = analyzeGitTimestamps(principalByRepo, now: now)
            let isMultiAuthor = myResult.totalWeekly != allResult.totalWeekly
            let chosenSprintNote = isMultiAuthor && myResult.totalWeekly.reduce(0, +) >= 10
                ? myResult.sprintNote + " [measured on principal-authored commits]"
                : allResult.sprintNote
            return (allResult.totalWeekly, allResult.totalMonthly, isMultiAuthor ? myResult.totalWeekly : [], chosenSprintNote, allResult.repoArcs)
        }
        return (allResult.totalWeekly, allResult.totalMonthly, [], allResult.sprintNote, allResult.repoArcs)
    }

    // MARK: 2. 180-Day Apple Mail Full-Index Org Lifecycle

    public static func analyzeMail180d(mailRootPath: String, now: Date) -> [MailOrgArc] {
        guard let indexPath = MacContextScraper.findMailEnvelopeIndex(mailRootPath: mailRootPath) else { return [] }
        return SQLiteSnapshot.with(indexPath, default: []) { snap in
            guard snap.hasTable("messages"), snap.hasTable("addresses") else { return [] }
            let nowUnix = Int64(now.timeIntervalSince1970)
            let cut30 = nowUnix - 30 * 86_400
            let cut90 = nowUnix - 90 * 86_400
            let cut180 = nowUnix - 180 * 86_400
            let hasMB = snap.hasTable("mailboxes")
            let excl = hasMB
                ? "AND lower(COALESCE(mb.url, '')) NOT LIKE '%junk%' AND lower(COALESCE(mb.url, '')) NOT LIKE '%spam%' AND lower(COALESCE(mb.url, '')) NOT LIKE '%trash%' AND lower(COALESCE(mb.url, '')) NOT LIKE '%deleted%'"
                : ""
            let sql = """
                SELECT lower(COALESCE(a.address, '')),
                       SUM(CASE WHEN m.date_received >= \(cut30) THEN 1 ELSE 0 END),
                       SUM(CASE WHEN m.date_received < \(cut30) AND m.date_received >= \(cut90) THEN 1 ELSE 0 END),
                       SUM(CASE WHEN m.date_received < \(cut90) AND m.date_received >= \(cut180) THEN 1 ELSE 0 END)
                FROM messages m
                JOIN addresses a ON a.ROWID = m.sender
                \(hasMB ? "LEFT JOIN mailboxes mb ON mb.ROWID = m.mailbox" : "")
                WHERE COALESCE(m.deleted, 0) = 0 AND m.date_received >= \(cut180) \(excl)
                GROUP BY lower(COALESCE(a.address, ''))
                """
            var byDomain: [String: (r30: Int, m60: Int, o90: Int)] = [:]
            snap.query(sql) { r in
                let addr = r.trimmed(0)
                guard !addr.isEmpty,
                      !addr.contains("noreply"), !addr.contains("no-reply"), !addr.contains("newsletter"),
                      !addr.contains("marketing@"), !addr.contains("promo"), !addr.contains("unsubscribe"),
                      let at = addr.firstIndex(of: "@")
                else { return }
                let dom = String(addr[addr.index(after: at)...]).trimmingCharacters(in: .whitespaces)
                guard !dom.isEmpty, !genericMailDomains.contains(dom) else { return }
                let cur = byDomain[dom] ?? (0, 0, 0)
                byDomain[dom] = (cur.r30 + Int(r.int64(1)), cur.m60 + Int(r.int64(2)), cur.o90 + Int(r.int64(3)))
            }
            return byDomain
                .filter { $0.value.r30 + $0.value.m60 + $0.value.o90 >= 3 }
                .map { MailOrgArc(domain: $0.key, recent30d: $0.value.r30, mid31to90d: $0.value.m60, old91to180d: $0.value.o90) }
                .sorted { $0.total180d > $1.total180d }
        }
    }

    // MARK: 3. 180-Day Messages & WhatsApp Per-Contact Velocity + Reply Latency Drift

    public static func analyzeMessages180d(
        messagesDBPath: String,
        whatsAppDBPath: String,
        contactsLookup: [String: String] = [:],
        now: Date
    ) -> [ContactArc] {
        var arcs: [ContactArc] = []
        let appleNow = now.timeIntervalSince1970 - 978_307_200
        let cut14 = appleNow - 14 * 86_400
        let cut30 = appleNow - 30 * 86_400
        let cut60 = appleNow - 60 * 86_400
        let cut180 = appleNow - 180 * 86_400

        func resolveName(_ display: String, _ ident: String) -> String {
            let d = display.trimmingCharacters(in: .whitespacesAndNewlines)
            if !d.isEmpty { return MacContextScrubber.cleanText(d, maxChars: 60) }
            if let hit = contactsLookup[ident.lowercased()] { return hit }
            let digits = ident.filter(\.isNumber)
            let norm = digits.count >= 10 ? String(digits.suffix(10)) : digits
            if !norm.isEmpty, let hit = contactsLookup[norm] { return hit }
            return MacContextScrubber.cleanText(ident, maxChars: 60)
        }

        // iMessage 180d SQLite trajectory + reply-latency calculation
        SQLiteSnapshot.with(messagesDBPath) { snap in
            guard snap.hasTable("chat"), snap.hasTable("message"), snap.hasTable("chat_message_join") else { return }
            let cut180Nano = Int64(cut180 * 1_000_000_000)
            let chatSQL = """
                SELECT c.ROWID, COALESCE(c.display_name, ''), COALESCE(c.chat_identifier, ''), CASE WHEN c.style = 43 THEN 1 ELSE 0 END,
                       COUNT(*) AS cnt
                FROM chat c
                JOIN chat_message_join cmj ON cmj.chat_id = c.ROWID
                JOIN message m ON m.ROWID = cmj.message_id
                WHERE (m.date >= \(cut180Nano) OR (m.date > 0 AND m.date < 100000000000 AND m.date >= \(Int64(cut180))))
                GROUP BY c.ROWID
                HAVING cnt >= 6
                ORDER BY cnt DESC LIMIT 45
                """
            let topChats = snap.queryMap(chatSQL) { r -> (Int64, String, String, Bool)? in
                let ident = r.trimmed(2)
                if ident.count <= 6 && ident.allSatisfy(\.isNumber) { return nil }
                return (r.int64(0), r.trimmed(1), ident, r.int64(3) != 0)
            }
            for (chatId, disp, ident, isGroup) in topChats {
                var r14 = 0, m46 = 0, o120 = 0
                var recentLat: [Double] = [], baseLat: [Double] = []
                var lastThemTs: Double?
                let msgSQL = """
                    SELECT m.date, m.is_from_me FROM message m
                    JOIN chat_message_join cmj ON cmj.message_id = m.ROWID
                    WHERE cmj.chat_id = \(chatId)
                      AND (m.date >= \(cut180Nano) OR (m.date > 0 AND m.date < 100000000000 AND m.date >= \(Int64(cut180))))
                    ORDER BY m.date ASC LIMIT 600
                    """
                snap.query(msgSQL) { r in
                    let raw = r.int64(0)
                    let ts = raw > 100_000_000_000 ? Double(raw) / 1_000_000_000.0 : Double(raw)
                    let isMe = r.int64(1) != 0
                    if ts >= cut14 { r14 += 1 }
                    else if ts >= cut60 { m46 += 1 }
                    else if ts >= cut180 { o120 += 1 }
                    if !isGroup {
                        if !isMe {
                            if lastThemTs == nil { lastThemTs = ts }
                        } else if let t0 = lastThemTs {
                            let deltaMins = (ts - t0) / 60.0
                            if deltaMins >= 0.5 && deltaMins <= 48 * 60 {
                                if ts >= cut30 { recentLat.append(deltaMins) } else { baseLat.append(deltaMins) }
                            }
                            lastThemTs = nil
                        }
                    }
                }
                let name = resolveName(disp, ident)
                guard !name.isEmpty else { continue }
                arcs.append(ContactArc(
                    name: name,
                    service: isGroup ? "iMessage group" : "iMessage",
                    recent14d: r14,
                    mid15to60d: m46,
                    old61to180d: o120,
                    recentMedianReplyMins: medianInt(recentLat),
                    baselineMedianReplyMins: medianInt(baseLat)
                ))
            }
        }

        // WhatsApp 180d SQLite trajectory + reply-latency calculation
        SQLiteSnapshot.with(whatsAppDBPath) { snap in
            guard snap.hasTable("ZWACHATSESSION"), snap.hasTable("ZWAMESSAGE") else { return }
            let sc = snap.tableColumns("ZWACHATSESSION")
            let mc = snap.tableColumns("ZWAMESSAGE")
            guard sc.isSuperset(of: ["z_pk", "zcontactjid"]), mc.isSuperset(of: ["zchatsession", "zmessagedate"]) else { return }
            let chatSQL = """
                SELECT s.Z_PK, \(SQLiteSnapshot.col(sc, "zpartnername", "COALESCE(s.ZPARTNERNAME, '')")),
                       COALESCE(s.ZCONTACTJID, ''), COUNT(*) AS cnt
                FROM ZWACHATSESSION s JOIN ZWAMESSAGE m ON m.ZCHATSESSION = s.Z_PK
                WHERE m.ZMESSAGEDATE >= \(cut180)
                  AND COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@status'
                  AND COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@broadcast'
                  AND COALESCE(s.ZCONTACTJID, '') NOT LIKE '%@newsletter'
                GROUP BY s.Z_PK HAVING cnt >= 6 ORDER BY cnt DESC LIMIT 45
                """
            let chats = snap.queryMap(chatSQL) { r -> (Int64, String, String, Bool)? in
                let jid = r.trimmed(2)
                return (r.int64(0), r.trimmed(1), jid, jid.hasSuffix("@g.us"))
            }
            for (pk, partner, jid, isGroup) in chats {
                var r14 = 0, m46 = 0, o120 = 0
                var recentLat: [Double] = [], baseLat: [Double] = []
                var lastThemTs: Double?
                let isFromMeCol = SQLiteSnapshot.col(mc, "zisfromme", "COALESCE(ZISFROMME, 0)", fallback: "0")
                snap.query("SELECT ZMESSAGEDATE, \(isFromMeCol) FROM ZWAMESSAGE WHERE ZCHATSESSION = \(pk) AND ZMESSAGEDATE >= \(cut180) ORDER BY ZMESSAGEDATE ASC LIMIT 600") { r in
                    let ts = r.double(0)
                    let isMe = r.int64(1) != 0
                    if ts >= cut14 { r14 += 1 }
                    else if ts >= cut60 { m46 += 1 }
                    else if ts >= cut180 { o120 += 1 }
                    if !isGroup {
                        if !isMe {
                            if lastThemTs == nil { lastThemTs = ts }
                        } else if let t0 = lastThemTs {
                            let deltaMins = (ts - t0) / 60.0
                            if deltaMins >= 0.5 && deltaMins <= 48 * 60 {
                                if ts >= cut30 { recentLat.append(deltaMins) } else { baseLat.append(deltaMins) }
                            }
                            lastThemTs = nil
                        }
                    }
                }
                let bare = jid.split(separator: "@").first.map(String.init) ?? jid
                let handle = (!bare.isEmpty && bare.allSatisfy(\.isNumber) && bare.count >= 8) ? "+\(bare)" : bare
                let name = resolveName(partner, handle)
                guard !name.isEmpty else { continue }
                arcs.append(ContactArc(
                    name: name,
                    service: isGroup ? "WhatsApp group" : "WhatsApp",
                    recent14d: r14,
                    mid15to60d: m46,
                    old61to180d: o120,
                    recentMedianReplyMins: medianInt(recentLat),
                    baselineMedianReplyMins: medianInt(baseLat)
                ))
            }
        }

        return arcs.sorted { $0.total180d > $1.total180d }
    }

    private static func medianInt(_ xs: [Double]) -> Int? {
        guard xs.count >= 3 else { return nil }
        let s = xs.sorted()
        return Int(s[s.count / 2].rounded())
    }

    // MARK: 4. 180-Day Calendar (-90d..+90d) Month-by-Month Meeting Load & Faded Recurring Syncs

    public static func analyzeCalendar180d(
        calendar: DeviceCalendarPayload?,
        now: Date
    ) -> ([CalendarMonthArc], [String]) {
        guard let cal = calendar, !cal.events.isEmpty else { return ([], []) }
        let f1 = ISO8601DateFormatter(); f1.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let f2 = ISO8601DateFormatter(); f2.formatOptions = [.withInternetDateTime]
        func parse(_ s: String) -> Date? { f1.date(from: s) ?? f2.date(from: s) }

        var byMonth: [String: (mins: Int, count: Int)] = [:]
        var recOldCounts: [String: Int] = [:]
        var recRecentOrFuture: Set<String> = []
        let minus21 = now.addingTimeInterval(-21 * 86_400)
        let plus30 = now.addingTimeInterval(30 * 86_400)

        for ev in cal.events where !ev.allDay {
            guard let sDt = parse(ev.startIso) else { continue }
            let ym = String(ev.startIso.prefix(7))
            let dur: Int = {
                guard let eDt = parse(ev.endIso) else { return 30 }
                let m = Int(eDt.timeIntervalSince(sDt) / 60)
                return (m > 0 && m <= 480) ? m : 30
            }()
            if ym.count == 7 {
                let prev = byMonth[ym] ?? (0, 0)
                byMonth[ym] = (prev.mins + dur, prev.count + 1)
            }
            if ev.recurring {
                let key = ev.title.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !key.isEmpty else { continue }
                if sDt < minus21 {
                    recOldCounts[key, default: 0] += 1
                } else if sDt <= plus30 {
                    recRecentOrFuture.insert(key)
                }
            }
        }

        let monthly = byMonth.sorted { $0.key < $1.key }.map { k, v in
            CalendarMonthArc(label: k, meetingHours: (Double(v.mins) / 60.0 * 10).rounded() / 10, eventCount: v.count)
        }
        let faded = recOldCounts
            .filter { $0.value >= 2 && !recRecentOrFuture.contains($0.key) }
            .sorted { $0.value > $1.value }
            .prefix(6)
            .map { "\($0.key) (\($0.value)x earlier, 0 in -21d..+30d)" }
        return (monthly, faded)
    }

    // MARK: 5. AI-Augmented Execution Tooling Detection

    private static func detectAIAugmentationContext(apps: DeviceAppsPayload?, homeDirectory: URL) -> String {
        var tools: [String] = []
        let fm = FileManager.default
        if fm.fileExists(atPath: homeDirectory.appendingPathComponent(".claude").path) { tools.append("Claude Code") }
        if fm.fileExists(atPath: homeDirectory.appendingPathComponent(".codex").path) { tools.append("Codex") }
        if fm.fileExists(atPath: homeDirectory.appendingPathComponent(".t3").path) { tools.append("T3 Code") }
        for app in apps?.apps ?? [] {
            let low = app.name.lowercased()
            for (needle, label) in [("cursor", "Cursor"), ("windsurf", "Windsurf"), ("antigravity", "Antigravity"), ("claude", "Claude"), ("codex", "Codex")] {
                if low.contains(needle) && !tools.contains(label) { tools.append(label) }
            }
        }
        guard !tools.isEmpty else { return "" }
        return "AI-Augmented Execution Tooling Detected: [\(tools.joined(separator: ", "))] — routine git hygiene, uncommitted file cleanup, refactors, and test sweeps are typically 1–3 hour AI-agent tasks, NOT multi-week blockers."
    }

    // MARK: Formatting

    private static func formatBlock(
        totalWeekly: [Int],
        totalMonthly: [Int],
        principalWeekly: [Int],
        sprintNote: String,
        repoArcs: [RepoArc],
        mailArcs: [MailOrgArc],
        contactArcs: [ContactArc],
        calMonthly: [CalendarMonthArc],
        fadedRecurring: [String],
        aiNote: String,
        aiUsage: MacAIUsageAnalyzer.AIUsageReport,
        screenHealth: MacContextScraper.ScreenTimeHealth,
        verifiedHumanHours: [Int],
        rawAppHistogram: [Int]
    ) -> String {
        var lines: [String] = []
        if !aiNote.isEmpty { lines.append("- \(aiNote)") }

        if screenHealth.trimmedIdleSpanCount > 0 {
            let caffTag = screenHealth.appearsCaffeinated
                ? "Always-awake / caffeinated Mac pattern detected"
                : "Long unattended focus spans detected"
            let topAppTag = screenHealth.topIdleApp.isEmpty ? "" : " (most frequent unattended frontmost app: \(screenHealth.topIdleApp) \(screenHealth.topIdleAppHours)h)"
            lines.append("- Screen Time De-Contamination (30d): \(caffTag) — trimmed \(screenHealth.trimmedIdleSpanCount) unbroken >90m idle focus span(s) across ALL apps totaling \(screenHealth.trimmedIdleHours)h\(topAppTag) so passive unattended windows do NOT inflate app minutes or fake awake hours.")
        }
        let maxHuman = verifiedHumanHours.max() ?? 0
        if verifiedHumanHours.count == 24 && maxHuman >= 5 {
            let humanStr = verifiedHumanHours.enumerated()
                .filter { $0.element >= max(3, maxHuman / 20) }
                .map { String(format: "%02dh:%d", $0.offset, $0.element) }
                .joined(separator: ", ")
            let quietHrs = verifiedHumanHours.enumerated()
                .filter { $0.element <= max(2, maxHuman / 15) }
                .map { String(format: "%02dh", $0.offset) }
            if !humanStr.isEmpty {
                lines.append("- Verified Human-Presence Clock (30d, fused from window switches + human AI prompts + browsing clicks + sent comms + shell): \(humanStr)")
            }
            if !quietHrs.isEmpty && quietHrs.count <= 14 {
                lines.append("- Verified Low-Presence / True Sleep Hours (30d, near-zero human interactions): \(quietHrs.joined(separator: ", "))")
            }
            // Flag any hours where Screen Time claims heavy focus yet verified human presence is near zero!
            if rawAppHistogram.count == 24 {
                let passiveDiscrepancies = (0..<24).compactMap { h -> String? in
                    guard rawAppHistogram[h] >= 60, verifiedHumanHours[h] <= max(2, maxHuman / 20) else { return nil }
                    return String(format: "%02dh (screen=%dm vs human_events=%d)", h, rawAppHistogram[h], verifiedHumanHours[h])
                }
                if !passiveDiscrepancies.isEmpty {
                    lines.append("- Passive / Unattended Screen-Time Discrepancy (high Screen Time with ~0 human interaction — do NOT treat as active work/browsing): \(passiveDiscrepancies.joined(separator: ", "))")
                }
            }
        }

        let effectiveGitWeekly = principalWeekly.count == 8 ? principalWeekly : totalWeekly
        lines.append(contentsOf: MacAIUsageAnalyzer.formatSummaryLines(aiUsage, gitWeeklyLast8: effectiveGitWeekly))

        if totalWeekly.reduce(0, +) > 0 {
            let wStr = totalWeekly.enumerated().map { idx, c in "W-\(7 - idx):\(c)" }.joined(separator: ", ")
            let mStr = totalMonthly.enumerated().map { idx, c in "M-\(5 - idx):\(c)" }.joined(separator: ", ")
            lines.append("- 8-Week Weekly Git Commits (rolling 7d buckets, oldest -> W0=last 7d): \(wStr)")
            if !principalWeekly.isEmpty {
                let pStr = principalWeekly.enumerated().map { idx, c in "W-\(7 - idx):\(c)" }.joined(separator: ", ")
                lines.append("- Principal-Authored 8-Week Git Commits (multi-author repos separated): \(pStr)")
            }
            lines.append("- 6-Month Monthly Git Commits (180d arc): \(mStr)")
            if !sprintNote.isEmpty { lines.append("- \(sprintNote)") }
            let repoSummary = repoArcs.prefix(6).map { r in
                "\(r.name) (180d=\(r.commits180d), last30d=\(r.commits30d), prior150d=\(r.commitsPrior150d))"
            }
            if !repoSummary.isEmpty {
                lines.append("- 180d Engineering Repo Focus Shift: \(repoSummary.joined(separator: "; "))")
            }
        }

        if !mailArcs.isEmpty {
            let rising = mailArcs.filter { $0.recent30d >= 4 && Double($0.recent30d) >= max(3.0, Double($0.mid31to90d + $0.old91to180d) / 5.0 * 1.8) }.prefix(6)
                .map { "\($0.domain) (30d:\($0.recent30d), 31-90d:\($0.mid31to90d), 91-180d:\($0.old91to180d))" }
            let dormant = mailArcs.filter { $0.recent30d == 0 && ($0.mid31to90d + $0.old91to180d) >= 5 }.prefix(6)
                .map { "\($0.domain) (0 in 30d vs \($0.mid31to90d) in 31-90d, \($0.old91to180d) in 91-180d)" }
            let steady = mailArcs.filter { $0.recent30d >= 2 && $0.mid31to90d >= 2 && $0.old91to180d >= 2 }.prefix(6)
                .map { "\($0.domain) (\($0.total180d)/180d)" }
            if !steady.isEmpty { lines.append("- 180d Steady Core Mail Orgs (full index): \(steady.joined(separator: ", "))") }
            if !rising.isEmpty { lines.append("- 180d Newly Surging Mail Orgs: \(rising.joined(separator: "; "))") }
            if !dormant.isEmpty { lines.append("- 180d Faded / Dormant Mail Orgs (active earlier in 6mo, silent last 30d): \(dormant.joined(separator: "; "))") }
        }

        if !contactArcs.isEmpty {
            // Compare recent 14d rate against 15-180d baseline rate (per 14d) to spot TRUE cooling vs naturally monthly contacts!
            let cooled = contactArcs.compactMap { c -> (Double, String)? in
                let baselinePer14 = Double(c.mid15to60d + c.old61to180d) / (166.0 / 14.0)
                guard baselinePer14 >= 2.5, Double(c.recent14d) <= baselinePer14 * 0.30 else { return nil }
                return (baselinePer14, "\(c.name) [\(c.service)] (14d:\(c.recent14d) vs baseline ~\(Int(baselinePer14.rounded()))/14d; 180d total \(c.total180d))")
            }.sorted { $0.0 > $1.0 }.prefix(6).map(\.1)
            let latencyDrift = contactArcs.compactMap { c -> String? in
                guard let rec = c.recentMedianReplyMins, let base = c.baselineMedianReplyMins,
                      base >= 5, rec >= max(base * 2, base + 45)
                else { return nil }
                return "\(c.name) (median reply \(rec)m in 30d vs \(base)m baseline)"
            }.prefix(6)
            if !cooled.isEmpty { lines.append("- 180d True Relationship Cooling (velocity dropped >=70% vs 6mo baseline): \(cooled.joined(separator: "; "))") }
            if !latencyDrift.isEmpty { lines.append("- 180d Reply-Latency Widening (you are replying slower than baseline): \(latencyDrift.joined(separator: "; "))") }
        }

        if !calMonthly.isEmpty {
            let mStr = calMonthly.map { "\($0.label): \($0.meetingHours)h (\($0.eventCount) ev)" }.joined(separator: ", ")
            lines.append("- 180d Calendar Monthly Meeting Arc (-90d..+90d): \(mStr)")
        }
        if !fadedRecurring.isEmpty {
            lines.append("- Faded / Dropped Recurring Syncs (active -90d..-21d, absent recently): \(fadedRecurring.joined(separator: "; "))")
        }

        guard !lines.isEmpty else { return "" }
        return "\n## 180-Day Longitudinal Arc, Sprint/Recovery & Effort Context (Computed Over 6 Months Before Caps)\n" + lines.joined(separator: "\n") + "\n"
    }
}
#endif
