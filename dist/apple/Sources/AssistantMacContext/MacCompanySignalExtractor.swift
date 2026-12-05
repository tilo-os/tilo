#if os(macOS)
import Foundation
import TiloLive

/// Deterministically extracts structured company, team, workflow, toolstack, and goal-source
/// pre-signals from local Git history, Apple Mail, Calendar, Contacts, Apps, Browsing, and Files
/// BEFORE LLM synthesis runs.
///
/// Powers the `Company Mapper` mode in Context Profiler (and Tilo Assistant's company-setup
/// onboarding proposal) so the model maps real contributors, real internal vs. external orgs,
/// real operating rituals, and real tools rather than guessing from thin summaries.
public enum MacCompanySignalExtractor {
    public struct RepoContributor: Sendable, Equatable {
        public let name: String
        public let email: String
        public let commits180d: Int
        public let topAreas: [String]
    }

    public struct RepoOwnership: Sendable, Equatable {
        public let repoName: String
        public let remoteURL: String
        public let stack: [String]
        public let totalCommits180d: Int
        public let contributors: [RepoContributor]
    }

    public struct TeamMemberSignal: Sendable, Equatable {
        public let name: String
        public let email: String
        public let roleHint: String
        public let evidenceTags: [String] // e.g. ["git:142", "mail:38", "cal:19"]
    }

    public struct ExternalOrgSignal: Sendable, Equatable {
        public let domain: String
        public let mailTouches: Int
        public let calendarTouches: Int
        public let sampleContacts: [String]
    }

    public struct CompanySignalsReport: Sendable, Equatable {
        public let capturedAt: Date
        public let primaryWorkDomains: [String]
        public let repoOwnership: [RepoOwnership]
        public let internalTeam: [TeamMemberSignal]
        public let externalOrgs: [ExternalOrgSignal]
        public let recurringRituals: [String]
        public let toolstackByCategory: [String: [String]]
        public let goalBearingArtifacts: [String]
        public let formattedPromptBlock: String
    }

    private static let gitEnv = ["PATH": "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin", "GIT_TERMINAL_PROMPT": "0", "GIT_OPTIONAL_LOCKS": "0"]

    private static let genericDomains: Set<String> = [
        "gmail.com", "googlemail.com", "icloud.com", "me.com", "mac.com",
        "outlook.com", "hotmail.com", "live.com", "yahoo.com", "proton.me", "protonmail.com",
        "gmx.de", "web.de", "t-online.de", "fastmail.com", "hey.com",
        "users.noreply.github.com", "noreply.github.com", "github.com",
    ]

    private static let toolDomainCategories: [(category: String, patterns: [(needle: String, label: String)])] = [
        ("Code & Infra", [
            ("github.com", "GitHub"), ("gitlab.com", "GitLab"), ("vercel.com", "Vercel"),
            ("cloudflare.com", "Cloudflare"), ("aws.amazon.com", "AWS"), ("console.cloud.google.com", "GCP"),
            ("fly.io", "Fly.io"), ("railway.app", "Railway"), ("render.com", "Render"),
            ("supabase.com", "Supabase"), ("sentry.io", "Sentry"), ("datadoghq.com", "Datadog"),
            ("docker", "Docker"), ("xcode", "Xcode"),
        ]),
        ("Issue & Project Tracking", [
            ("linear.app", "Linear"), ("atlassian.net", "Jira/Confluence"), ("asana.com", "Asana"),
            ("monday.com", "Monday"), ("height.app", "Height"), ("trello.com", "Trello"), ("clickup.com", "ClickUp"),
        ]),
        ("Docs & Knowledge", [
            ("notion.so", "Notion"), ("docs.google.com", "Google Docs/Sheets"), ("coda.io", "Coda"),
            ("obsidian", "Obsidian"), ("confluence", "Confluence"), ("dropbox.com", "Dropbox"),
        ]),
        ("Design & Product", [
            ("figma.com", "Figma"), ("miro.com", "Miro"), ("loom.com", "Loom"),
            ("posthog.com", "PostHog"), ("mixpanel.com", "Mixpanel"), ("amplitude.com", "Amplitude"),
        ]),
        ("Comms & Meetings", [
            ("slack.com", "Slack"), ("discord.com", "Discord"), ("zoom.us", "Zoom"),
            ("meet.google.com", "Google Meet"), ("granola.ai", "Granola"), ("cal.com", "Cal.com"),
            ("calendly.com", "Calendly"), ("whatsapp", "WhatsApp"), ("telegram", "Telegram"),
        ]),
        ("Sales, CRM & Support", [
            ("hubspot.com", "HubSpot"), ("attio.com", "Attio"), ("salesforce.com", "Salesforce"),
            ("pipedrive.com", "Pipedrive"), ("intercom.com", "Intercom"), ("zendesk.com", "Zendesk"),
            ("plain.com", "Plain"), ("pylon", "Pylon"), ("apollo.io", "Apollo"),
        ]),
        ("Finance, Legal & HR", [
            ("stripe.com", "Stripe"), ("mercury.com", "Mercury"), ("brex.com", "Brex"),
            ("ramp.com", "Ramp"), ("wise.com", "Wise"), ("quickbooks", "QuickBooks"),
            ("xero.com", "Xero"), ("datev", "DATEV"), ("carta.com", "Carta"),
            ("pulley.com", "Pulley"), ("deel.com", "Deel"), ("rippling.com", "Rippling"),
            ("gusto.com", "Gusto"), ("docusign", "DocuSign"), ("ashbyhq.com", "Ashby"),
            ("greenhouse.io", "Greenhouse"), ("lever.co", "Lever"),
        ]),
        ("AI & Coding Agents", [
            ("claude", "Claude / Claude Code"), ("codex", "Codex"), ("t3", "T3 Code"),
            ("cursor", "Cursor"), ("windsurf", "Windsurf"), ("antigravity", "Antigravity"),
            ("chatgpt", "ChatGPT"), ("openai.com", "OpenAI"), ("anthropic.com", "Anthropic"),
        ]),
    ]

    public static func analyze(
        sections: DeviceContextSectionsPayload,
        projects: [MacProjectScanner.DiscoveredProject],
        now: Date = Date(),
        runGitCLI: Bool = true
    ) -> CompanySignalsReport {
        let primaryDomains = detectPrimaryWorkDomains(sections: sections)
        let repoOwnership = extractGitRepoOwnership(projects: projects, runGitCLI: runGitCLI)
        let (internalTeam, externalOrgs) = buildOrgGraph(
            primaryDomains: primaryDomains,
            sections: sections,
            repoOwnership: repoOwnership
        )
        let rituals = extractRecurringRituals(calendar: sections.calendar)
        let toolstack = extractToolstack(sections: sections, projects: projects)
        let goalDocs = extractGoalBearingArtifacts(sections: sections, projects: projects)

        let block = formatBlock(
            primaryDomains: primaryDomains,
            repoOwnership: repoOwnership,
            internalTeam: internalTeam,
            externalOrgs: externalOrgs,
            rituals: rituals,
            toolstack: toolstack,
            goalDocs: goalDocs
        )

        return CompanySignalsReport(
            capturedAt: now,
            primaryWorkDomains: primaryDomains,
            repoOwnership: repoOwnership,
            internalTeam: internalTeam,
            externalOrgs: externalOrgs,
            recurringRituals: rituals,
            toolstackByCategory: toolstack,
            goalBearingArtifacts: goalDocs,
            formattedPromptBlock: block
        )
    }

    // MARK: 1. Primary Work Domains Detection

    public static func detectPrimaryWorkDomains(sections: DeviceContextSectionsPayload) -> [String] {
        var counts: [String: Int] = [:]
        func addEmail(_ raw: String, weight: Int) {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard let at = trimmed.firstIndex(of: "@") else { return }
            let dom = String(trimmed[trimmed.index(after: at)...])
            guard !dom.isEmpty, dom.contains("."), !genericDomains.contains(dom) else { return }
            counts[dom, default: 0] += weight
        }
        if let p = sections.profile {
            for e in p.emails { addEmail(e, weight: 10) }
            addEmail(p.gitEmail, weight: 12)
        }
        if let contacts = sections.contacts {
            for c in contacts where c.isMe {
                for e in c.emails { addEmail(e, weight: 10) }
            }
        }
        return counts.sorted { $0.value != $1.value ? $0.value > $1.value : $0.key < $1.key }
            .prefix(4)
            .map(\.key)
    }

    // MARK: 2. Git Contributor & Code-Area Ownership (180d)

    private static func extractGitRepoOwnership(
        projects: [MacProjectScanner.DiscoveredProject],
        runGitCLI: Bool
    ) -> [RepoOwnership] {
        guard runGitCLI else { return [] }
        let gitRepos = projects.filter(\.isGitRepo).prefix(8)
        var results: [RepoOwnership] = []

        for repo in gitRepos {
            // Pull last 180d commit authors + top-level touched directory per commit (capped to 400 commits/repo for speed).
            guard let res = MacIO.runProcess(
                "/usr/bin/git",
                args: ["-C", repo.localURL.path, "log", "--since=180 days ago", "-n", "400", "--name-only", "--pretty=format:@@@%an\t%ae"],
                env: gitEnv,
                timeout: 2.2
            ), res.status == 0,
                let out = String(data: res.data, encoding: .utf8)
            else { continue }

            let parsed = parseGitOwnershipLog(out)
            guard parsed.totalCommits > 0 else { continue }
            results.append(RepoOwnership(
                repoName: repo.name,
                remoteURL: repo.remoteURL,
                stack: repo.stack,
                totalCommits180d: parsed.totalCommits,
                contributors: parsed.contributors
            ))
        }
        return results.sorted { $0.totalCommits180d > $1.totalCommits180d }
    }

    /// Parses `git log --name-only --pretty=format:@@@%an\t%ae` output into per-contributor commit counts and top directories.
    public static func parseGitOwnershipLog(_ output: String) -> (totalCommits: Int, contributors: [RepoContributor]) {
        struct AuthorAcc {
            var name: String
            var email: String
            var commits: Int
            var areas: [String: Int]
        }
        var byKey: [String: AuthorAcc] = [:]
        var currentKey: String?
        var totalCommits = 0

        for rawLine in output.split(whereSeparator: \.isNewline) {
            let line = String(rawLine).trimmingCharacters(in: .whitespaces)
            guard !line.isEmpty else { continue }
            if line.hasPrefix("@@@") {
                let body = line.dropFirst(3)
                let parts = body.split(separator: "\t", maxSplits: 1)
                let name = MacContextScrubber.cleanText(parts.first.map(String.init) ?? "", maxChars: 60)
                let email = (parts.count > 1 ? String(parts[1]) : "").trimmingCharacters(in: .whitespaces).lowercased()
                let key = !email.isEmpty ? email : name.lowercased()
                guard !key.isEmpty else { currentKey = nil; continue }
                // Skip automated bot accounts from human org ownership counts
                if email.contains("[bot]") || name.lowercased().hasSuffix("[bot]") || email.hasPrefix("dependabot") {
                    currentKey = nil
                    continue
                }
                totalCommits += 1
                if var ex = byKey[key] {
                    ex.commits += 1
                    if ex.name.isEmpty { ex.name = name }
                    byKey[key] = ex
                } else {
                    byKey[key] = AuthorAcc(name: name.isEmpty ? email : name, email: email, commits: 1, areas: [:])
                }
                currentKey = key
            } else if let ck = currentKey, var ex = byKey[ck] {
                let comps = line.split(separator: "/")
                let area: String
                if comps.count >= 2 {
                    area = "\(comps[0])/\(comps[1])"
                } else {
                    area = String(comps.first ?? Substring(line))
                }
                if !area.isEmpty && !area.hasPrefix(".") {
                    ex.areas[area, default: 0] += 1
                    byKey[ck] = ex
                }
            }
        }

        let contributors = byKey.values
            .sorted { $0.commits > $1.commits }
            .prefix(12)
            .map { acc in
                let topAreas = acc.areas.sorted { $0.value > $1.value }.prefix(4).map(\.key)
                return RepoContributor(name: acc.name, email: acc.email, commits180d: acc.commits, topAreas: topAreas)
            }
        return (totalCommits, contributors)
    }

    // MARK: 3. Internal Team vs. External Org Graph

    private static func buildOrgGraph(
        primaryDomains: [String],
        sections: DeviceContextSectionsPayload,
        repoOwnership: [RepoOwnership]
    ) -> ([TeamMemberSignal], [ExternalOrgSignal]) {
        let workDomainSet = Set(primaryDomains)
        struct PersonAcc {
            var name: String
            var email: String
            var roleHint: String
            var gitCommits: Int = 0
            var mailCount: Int = 0
            var calCount: Int = 0
            var repos: Set<String> = []
        }
        var teamByKey: [String: PersonAcc] = [:]
        var extByDom: [String: (mail: Int, cal: Int, contacts: Set<String>)] = [:]

        func domainOf(_ email: String) -> String? {
            let low = email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let unwrapped: String = {
                if let lt = low.firstIndex(of: "<"), let gt = low[lt...].firstIndex(of: ">") {
                    return String(low[low.index(after: lt)..<gt]).trimmingCharacters(in: .whitespacesAndNewlines)
                }
                return low
            }()
            guard let at = unwrapped.firstIndex(of: "@") else { return nil }
            let d = String(unwrapped[unwrapped.index(after: at)...]).trimmingCharacters(in: CharacterSet(charactersIn: " <>()\"',;"))
            return d.contains(".") ? d : nil
        }

        func splitParticipant(_ raw: String) -> (name: String, email: String) {
            let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            if let lt = trimmed.firstIndex(of: "<"), let gt = trimmed[lt...].firstIndex(of: ">") {
                let name = String(trimmed[..<lt]).trimmingCharacters(in: .whitespacesAndNewlines)
                let email = String(trimmed[trimmed.index(after: lt)..<gt]).trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                return (name.isEmpty ? email : name, email)
            }
            if trimmed.contains("@") {
                return (trimmed, trimmed.lowercased())
            }
            return (trimmed, "")
        }

        func upsertTeam(email: String, name: String, role: String = "", git: Int = 0, mail: Int = 0, cal: Int = 0, repo: String? = nil) {
            let lowEmail = email.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let cleanName = MacContextScrubber.cleanText(name, maxChars: 60)
            let key = !lowEmail.isEmpty ? lowEmail : cleanName.lowercased()
            guard !key.isEmpty else { return }
            var acc = teamByKey[key] ?? PersonAcc(name: cleanName.isEmpty ? lowEmail : cleanName, email: lowEmail, roleHint: role)
            if acc.name.isEmpty || acc.name.contains("@"), !cleanName.isEmpty, !cleanName.contains("@") { acc.name = cleanName }
            if acc.roleHint.isEmpty && !role.isEmpty { acc.roleHint = role }
            acc.gitCommits += git
            acc.mailCount += mail
            acc.calCount += cal
            if let r = repo { acc.repos.insert(r) }
            teamByKey[key] = acc
        }

        // Seed from Git contributors (anyone committing to active repos is core engineering/team!)
        for repo in repoOwnership {
            for c in repo.contributors {
                upsertTeam(email: c.email, name: c.name, role: "Engineering/Contributor", git: c.commits180d, repo: repo.repoName)
            }
        }

        // Seed from Contacts sharing a primary work domain or explicit org match
        let myOrg = (sections.profile?.organization ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        for c in sections.contacts ?? [] {
            let roleStr = [c.jobTitle, c.organization].filter { !$0.isEmpty }.joined(separator: " @ ")
            let matchingWorkEmail = c.emails.first { e in domainOf(e).map { workDomainSet.contains($0) } == true }
            let sameOrg = !myOrg.isEmpty && c.organization.lowercased() == myOrg
            if let workEmail = matchingWorkEmail {
                upsertTeam(email: workEmail, name: c.name, role: roleStr)
            } else if sameOrg {
                upsertTeam(email: c.emails.first ?? "", name: c.name, role: roleStr)
            }
        }

        // Scan Mail threads for same-domain colleagues & external orgs
        for m in sections.mail ?? [] {
            let addr = m.senderAddress.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard let dom = domainOf(addr), !genericDomains.contains(dom) else { continue }
            if addr.contains("noreply") || addr.contains("no-reply") || addr.contains("newsletter") || addr.contains("mailer-daemon") {
                continue
            }
            let cleanSender = m.sender.replacingOccurrences(of: "To: ", with: "").replacingOccurrences(of: "Draft to: ", with: "")
            if workDomainSet.contains(dom) {
                upsertTeam(email: addr, name: cleanSender, mail: max(1, m.count30d))
            } else {
                var ex = extByDom[dom] ?? (0, 0, [])
                ex.mail += max(1, m.count30d)
                if !cleanSender.isEmpty && ex.contacts.count < 4 {
                    ex.contacts.insert(MacContextScrubber.cleanText(cleanSender, maxChars: 44))
                }
                extByDom[dom] = ex
            }
        }

        // Scan Calendar attendees for internal vs external org touches
        for ev in sections.calendar?.events ?? [] where !ev.allDay {
            for att in ev.attendees {
                let cleanAtt = att.replacingOccurrences(of: " [declined]", with: "").replacingOccurrences(of: " [tentative]", with: "")
                let parsed = splitParticipant(cleanAtt)
                let emailTarget = parsed.email.isEmpty ? cleanAtt : parsed.email
                if let dom = domainOf(emailTarget), !genericDomains.contains(dom) {
                    if workDomainSet.contains(dom) {
                        upsertTeam(email: parsed.email.isEmpty ? cleanAtt : parsed.email, name: parsed.name, cal: 1)
                    } else {
                        var ex = extByDom[dom] ?? (0, 0, [])
                        ex.cal += 1
                        if ex.contacts.count < 4 { ex.contacts.insert(MacContextScrubber.cleanText(parsed.name, maxChars: 44)) }
                        extByDom[dom] = ex
                    }
                } else {
                    // Match display name against already-identified internal team members
                    let low = parsed.name.lowercased()
                    if let hitKey = teamByKey.first(where: { !$0.value.name.isEmpty && $0.value.name.lowercased() == low })?.key {
                        teamByKey[hitKey]?.calCount += 1
                    }
                }
            }
        }

        let team = teamByKey.values
            .sorted { ($0.gitCommits * 3 + $0.mailCount + $0.calCount * 2) > ($1.gitCommits * 3 + $1.mailCount + $1.calCount * 2) }
            .prefix(25)
            .map { acc -> TeamMemberSignal in
                var tags: [String] = []
                if acc.gitCommits > 0 { tags.append("git:\(acc.gitCommits) [\(acc.repos.sorted().joined(separator: ","))]") }
                if acc.mailCount > 0 { tags.append("mail:\(acc.mailCount)") }
                if acc.calCount > 0 { tags.append("cal:\(acc.calCount)") }
                return TeamMemberSignal(name: acc.name, email: acc.email, roleHint: acc.roleHint, evidenceTags: tags)
            }

        let externals = extByDom
            .filter { ($0.value.mail + $0.value.cal * 2) >= 2 }
            .sorted { ($0.value.mail + $0.value.cal * 3) > ($1.value.mail + $1.value.cal * 3) }
            .prefix(20)
            .map { ExternalOrgSignal(domain: $0.key, mailTouches: $0.value.mail, calendarTouches: $0.value.cal, sampleContacts: Array($0.value.contacts.sorted().prefix(3))) }

        return (team, externals)
    }

    // MARK: 4. Recurring Operating Rituals (Calendar)

    private static func extractRecurringRituals(calendar: DeviceCalendarPayload?) -> [String] {
        guard let events = calendar?.events, !events.isEmpty else { return [] }
        var byTitle: [String: (count: Int, attendees: Set<String>)] = [:]
        for ev in events where !ev.allDay && ev.recurring && !ev.attendees.isEmpty {
            let title = ev.title.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !title.isEmpty else { continue }
            var acc = byTitle[title] ?? (0, [])
            acc.count += 1
            for a in ev.attendees.prefix(6) {
                let clean = a.replacingOccurrences(of: " [declined]", with: "").replacingOccurrences(of: " [tentative]", with: "")
                if !clean.isEmpty { acc.attendees.insert(clean) }
            }
            byTitle[title] = acc
        }
        return byTitle
            .sorted { $0.value.count > $1.value.count }
            .prefix(15)
            .map { title, v in
                let who = v.attendees.sorted().prefix(5).joined(separator: ", ")
                return "\(title) (\(v.count)x, with \(who))"
            }
    }

    // MARK: 5. Categorized Company Toolstack

    private static func extractToolstack(
        sections: DeviceContextSectionsPayload,
        projects: [MacProjectScanner.DiscoveredProject]
    ) -> [String: [String]] {
        var corpus: [String] = []
        for a in sections.apps?.apps ?? [] { corpus.append("\(a.name.lowercased()) \(a.bundleId.lowercased())") }
        for d in sections.browsing?.topDomains ?? [] { corpus.append(d.domain.lowercased()) }
        for p in sections.browsing?.recentPages.prefix(120) ?? [] { corpus.append(p.domain.lowercased()) }
        for b in sections.profile?.devAuth ?? [] { corpus.append("\(b.label.lowercased()) \(b.places.joined(separator: " ").lowercased())") }
        for pr in projects { corpus.append(pr.remoteURL.lowercased()) }
        let joined = corpus.joined(separator: "\n")

        var byCat: [String: [String]] = [:]
        for (cat, patterns) in toolDomainCategories {
            var hits: [String] = []
            for (needle, label) in patterns {
                if joined.contains(needle) && !hits.contains(label) {
                    hits.append(label)
                }
            }
            if !hits.isEmpty { byCat[cat] = hits }
        }
        return byCat
    }

    // MARK: 6. Goal-Bearing Documents, Decks, Sheets & Notes

    private static func extractGoalBearingArtifacts(
        sections: DeviceContextSectionsPayload,
        projects: [MacProjectScanner.DiscoveredProject]
    ) -> [String] {
        let keywords = [
            "goal", "okr", "roadmap", "plan", "strategy", "vision", "mission", "board", "investor",
            "pitch", "deck", "budget", "forecast", "runway", "kpi", "metric", "milestone", "launch",
            "release", "hiring", "org", "pricing", "gtm", "sales", "pipeline", "q1", "q2", "q3", "q4",
            "2026", "2027", "priority", "priorities", "retro", "sprint",
        ]
        var hits: [String] = []
        for f in sections.files ?? [] where f.kind == "document" {
            let low = "\(f.name) \(f.folder) \(f.readmeExcerpt)".lowercased()
            let ext = f.detail.lowercased()
            if ["pptx", "key", "xlsx", "numbers"].contains(ext) || keywords.contains(where: low.contains) {
                hits.append("[Doc] \(f.name) (\(f.folder), \(String(f.modifiedIso.prefix(10))))")
            }
        }
        for n in sections.notes ?? [] {
            let low = "\(n.title) \(n.folder)".lowercased()
            if keywords.contains(where: low.contains) {
                hits.append("[Note] \(n.title) (\(n.folder), \(String(n.modifiedIso.prefix(10))))")
            }
        }
        for pr in projects where pr.readmeExcerpt.contains("Plan (") || !pr.readmeExcerpt.isEmpty {
            if pr.readmeExcerpt.contains("Plan (") {
                hits.append("[Repo Plan] \(pr.name)")
            }
        }
        return Array(hits.prefix(24))
    }

    // MARK: Formatting

    private static func formatBlock(
        primaryDomains: [String],
        repoOwnership: [RepoOwnership],
        internalTeam: [TeamMemberSignal],
        externalOrgs: [ExternalOrgSignal],
        rituals: [String],
        toolstack: [String: [String]],
        goalDocs: [String]
    ) -> String {
        var lines: [String] = []
        if !primaryDomains.isEmpty {
            lines.append("- Detected Principal Work Email Domain(s): \(primaryDomains.joined(separator: ", "))")
        }
        if !repoOwnership.isEmpty {
            lines.append("- 180-Day Git Repository & Code-Area Ownership (who actually builds what):")
            for r in repoOwnership.prefix(8) {
                let stackStr = r.stack.isEmpty ? "" : " [\(r.stack.joined(separator: ","))]"
                let contribStr = r.contributors.prefix(8).map { c in
                    let areas = c.topAreas.isEmpty ? "" : " -> \(c.topAreas.joined(separator: ", "))"
                    return "\(c.name) <\(c.email)> (\(c.commits180d) commits\(areas))"
                }.joined(separator: "; ")
                lines.append("  * \(r.repoName)\(stackStr) (\(r.totalCommits180d) commits/180d): \(contribStr)")
            }
        }
        if !internalTeam.isEmpty {
            let teamStr = internalTeam.prefix(18).map { m in
                let role = m.roleHint.isEmpty ? "" : " (\(m.roleHint))"
                let ev = m.evidenceTags.isEmpty ? "" : " [\(m.evidenceTags.joined(separator: ", "))]"
                return "\(m.name)\(role)\(ev)"
            }.joined(separator: "; ")
            lines.append("- Identified Internal Team / Active Builders (same work domain, org, or git committers): \(teamStr)")
        }
        if !externalOrgs.isEmpty {
            let extStr = externalOrgs.prefix(15).map { o in
                let who = o.sampleContacts.isEmpty ? "" : " (\(o.sampleContacts.joined(separator: ", ")))"
                return "\(o.domain) [mail:\(o.mailTouches), cal:\(o.calendarTouches)]\(who)"
            }.joined(separator: "; ")
            lines.append("- External Organizations (customers/leads, investors, vendors, advisors, partners): \(extStr)")
        }
        if !rituals.isEmpty {
            lines.append("- Recurring Company Operating Rituals (Calendar): \(rituals.joined(separator: "; "))")
        }
        if !toolstack.isEmpty {
            let stackLines = toolstack.sorted { $0.key < $1.key }.map { "\($0.key): \($0.value.joined(separator: ", "))" }
            lines.append("- Observed Operational Toolstack by Function: \(stackLines.joined(separator: " | "))")
        }
        if !goalDocs.isEmpty {
            lines.append("- Goal-Bearing Docs, Decks, Sheets & Notes Spotted (mine ALL of these + Mail/Messages/MCPs for company goals): \(goalDocs.joined(separator: "; "))")
        }
        guard !lines.isEmpty else { return "" }
        return "\n## Deterministic Company, Team, Ownership & Toolstack Pre-Signals (For Company Mapping & Agent Architecture)\n" + lines.joined(separator: "\n") + "\n"
    }
}
#endif
