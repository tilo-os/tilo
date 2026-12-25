#if os(macOS)
import AppKit
import AssistantCore
import Contacts
import CryptoKit
import EventKit
import Foundation
import TiloLive

/// Orchestrates all 10 toggleable macOS context collectors into a privacy-scrubbed, bounded `SyncDeviceContextPayload`.
public enum MacContextScraper {
    public struct Environment: Sendable {
        public var homeDirectory: URL
        public var applicationDirectories: [URL]
        public var messagesDBPath, whatsAppDBPath, notesDBPath, mailRootPath, knowledgeDBPath, passesDBPath, financeLocalDBPath: String
        public var now: Date
        var includeDirectNoteOrigin = false

        public init(
            homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
            applicationDirectories: [URL]? = nil, messagesDBPath: String? = nil, whatsAppDBPath: String? = nil,
            notesDBPath: String? = nil, mailRootPath: String? = nil, knowledgeDBPath: String? = nil,
            passesDBPath: String? = nil, financeLocalDBPath: String? = nil, now: Date = Date()
        ) {
            let rel: (String) -> String = { homeDirectory.appendingPathComponent($0).path }
            self.homeDirectory = homeDirectory
            self.applicationDirectories = applicationDirectories ?? [URL(fileURLWithPath: "/Applications", isDirectory: true), homeDirectory.appendingPathComponent("Applications", isDirectory: true)]
            self.messagesDBPath = messagesDBPath ?? rel("Library/Messages/chat.db")
            self.whatsAppDBPath = whatsAppDBPath ?? rel("Library/Group Containers/group.net.whatsapp.WhatsApp.shared/ChatStorage.sqlite")
            self.notesDBPath = notesDBPath ?? rel("Library/Group Containers/group.com.apple.notes/NoteStore.sqlite")
            self.mailRootPath = mailRootPath ?? rel("Library/Mail")
            self.knowledgeDBPath = knowledgeDBPath ?? rel("Library/Application Support/Knowledge/knowledgeC.db")
            self.passesDBPath = passesDBPath ?? MacWalletCollector.defaultPassesDBPath(homeDirectory: homeDirectory)
            self.financeLocalDBPath = financeLocalDBPath ?? MacWalletCollector.defaultFinanceLocalDBPath(homeDirectory: homeDirectory)
            self.now = now
        }
    }

    public struct ScrapeResult: Sendable {
        public var payload: SyncDeviceContextPayload
        public var itemCounts: [MacContextSource: Int]
        public var permissions: MacContextPermissions
    }

    public static let maxSectionJSONBytes = 384 * 1024

    public static func stableDeviceId(defaults: UserDefaults = .standard) -> String {
        let key = "TiloMacContextDeviceId"
        if let ex = defaults.string(forKey: key), !ex.isEmpty { return ex }
        let id = "mac-\(UUID().uuidString.lowercased().prefix(16))"
        defaults.set(id, forKey: key); return id
    }

    public static func scrape(
        deviceId: String, enabledSources: Set<MacContextSource>, environment env: Environment = Environment(),
        skipFrameworkPrompts: Bool = false, confirmedGrants: Set<MacContextPermissionKind> = []
    ) async -> ScrapeResult {
        let perms = MacContextPermissionsManager.probe(homeDirectory: env.homeDirectory, confirmedGrants: confirmedGrants)
        var sections = DeviceContextSectionsPayload()
        var contactsLookup: [String: String] = [:], meContact: DeviceContactPayload?, allContacts: [(baseScore: Int, payload: DeviceContactPayload)] = []
        if enabledSources.contains(.contacts), perms.contacts == .granted, !skipFrameworkPrompts {
            let c = collectContacts(); meContact = c.me; contactsLookup = c.handleLookup; allContacts = c.allRanked
        }
        if enabledSources.contains(.profile) {
            var p = collectProfile(homeDirectory: env.homeDirectory, meContact: meContact)
            p.walletSignals = MacWalletCollector.collectWalletSignals(passesDBPath: env.passesDBPath, financeLocalDBPath: env.financeLocalDBPath, sourceTag: "Mac", now: env.now)
            sections.profile = p
        }
        if enabledSources.contains(.calendar), perms.calendar == .granted, !skipFrameworkPrompts {
            let cal = collectCalendar(now: env.now)
            if !cal.calendars.isEmpty || !cal.events.isEmpty { sections.calendar = cal }
        }
        let dictation = !enabledSources.isDisjoint(with: [.messages, .notes, .reminders]) ? collectVoiceDictation(homeDirectory: env.homeDirectory, now: env.now) : DictationExtraction()
        if enabledSources.contains(.reminders) {
            var r = (perms.reminders == .granted && !skipFrameworkPrompts) ? await collectReminders(now: env.now) : []
            r += collectThingsTasks(homeDirectory: env.homeDirectory, now: env.now) + dictation.reminders
            if !r.isEmpty { sections.reminders = r }
        }
        if enabledSources.contains(.apps) {
            let apps = collectApps(applicationDirectories: env.applicationDirectories, knowledgeDBPath: perms.fullDiskAccess == .granted ? env.knowledgeDBPath : nil, now: env.now)
            if !apps.apps.isEmpty { sections.apps = apps }
        }
        if enabledSources.contains(.files) {
            let f = collectFiles(homeDirectory: env.homeDirectory); if !f.isEmpty { sections.files = f }
        }
        if enabledSources.contains(.messages) {
            let notifs = env.homeDirectory == FileManager.default.homeDirectoryForCurrentUser ? collectRecentNotifications(now: env.now) : []
            let merged = mergeMessageThreads(
                collectMessages(dbPath: env.messagesDBPath, contactsByHandle: contactsLookup, now: env.now)
                    + collectWhatsAppMessages(dbPath: env.whatsAppDBPath, contactsByHandle: contactsLookup, now: env.now)
                    + collectMacCallHistory(homeDirectory: env.homeDirectory, contactsByHandle: contactsLookup, now: env.now)
                    + notifs + dictation.messageThreads
            )
            if !merged.isEmpty { sections.messages = merged }
        }
        if enabledSources.contains(.notes) {
            var n = collectNotes(dbPath: env.notesDBPath, directScanAt: env.includeDirectNoteOrigin ? env.now : nil)
                + collectKnowledgeNotes(homeDirectory: env.homeDirectory, now: env.now)
                + collectAdditionalKnowledgeNotes(homeDirectory: env.homeDirectory, now: env.now) + dictation.notes
                + collectVoiceMemosTranscripts(homeDirectory: env.homeDirectory, now: env.now)
                + collectAIAgentContext(homeDirectory: env.homeDirectory, now: env.now)
                + collectRecentScreenshotOCR(homeDirectory: env.homeDirectory, now: env.now)
            if let media = collectReadingAndListening(homeDirectory: env.homeDirectory, now: env.now) { n.append(media) }
            // Sort combined notes newest-first across all sources so 250+ Apple Notes never starve
            // Voice Memos, Obsidian, Bear, Logseq, Screenshots OCR, or AI notes at the 250-item cap.
            n.sort { $0.modifiedIso > $1.modifiedIso }
            if !n.isEmpty { sections.notes = Array(n.prefix(250)) }
        }
        if enabledSources.contains(.mail) {
            let discoveredAccounts = MacMigration.discoverLocalEmailAccounts(
                homeDirectory: env.homeDirectory,
                meEmails: sections.profile?.emails ?? [],
                gitEmail: sections.profile?.gitEmail ?? "",
                displayName: sections.profile?.fullName ?? ""
            ).map(\.address)
            let ownEmails = Set(((sections.profile?.emails ?? []) + [sections.profile?.gitEmail ?? ""] + discoveredAccounts)
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }
                .filter { $0.contains("@") })
            if var prof = sections.profile {
                var mergedEmails = prof.emails
                var seen = Set(mergedEmails.map { $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() })
                for e in discoveredAccounts {
                    let norm = e.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    if norm.contains("@") && seen.insert(norm).inserted && mergedEmails.count < 12 {
                        mergedEmails.append(norm)
                    }
                }
                prof.emails = mergedEmails
                sections.profile = prof
            }
            let m = collectMail(mailRootPath: env.mailRootPath, ownEmails: ownEmails, now: env.now); if !m.isEmpty { sections.mail = m }
        }
        if enabledSources.contains(.browsing) {
            var b = collectBrowsing(homeDirectory: env.homeDirectory, now: env.now)
            let tabs = collectOpenBrowserTabs(homeDirectory: env.homeDirectory)
            if !tabs.isEmpty { b.bookmarks.insert(contentsOf: tabs, at: 0) }
            if b.topDomains.count + b.bookmarks.count > 0 { sections.browsing = b }
        }
        if !allContacts.isEmpty {
            let top = rankContactsByInteraction(allContacts, messages: sections.messages ?? [], mail: sections.mail ?? [], calendar: sections.calendar, mailVIPs: collectAppleMailVIPs(homeDirectory: env.homeDirectory))
            if !top.isEmpty { sections.contacts = top }
        }

        enforceSectionByteBudgets(&sections, maxBytesPerSection: maxSectionJSONBytes)
        let sortedEnabled = enabledSources.map(\.rawValue).sorted()
        let payload = SyncDeviceContextPayload(
            deviceId: deviceId,
            deviceName: MacContextScrubber.cleanText(Host.current().localizedName ?? ProcessInfo.processInfo.hostName, maxChars: 80),
            platform: "macos",
            osVersion: MacContextScrubber.cleanText(ProcessInfo.processInfo.operatingSystemVersionString, maxChars: 60),
            contentHash: computeContentHash(sections: sections, enabledSources: sortedEnabled),
            enabledSources: sortedEnabled, clearDisabled: true, sections: sections
        )
        return ScrapeResult(payload: payload, itemCounts: recomputeItemCounts(for: sections), permissions: perms)
    }

    public static func enforceSectionByteBudgets(_ sections: inout DeviceContextSectionsPayload, maxBytesPerSection: Int = maxSectionJSONBytes) {
        let enc = JSONEncoder(), limit = max(256, maxBytesPerSection)
        func bytes<T: Encodable>(_ v: T) -> Int { (try? enc.encode(v).count) ?? 0 }
        func fit(_ n: Int, _ ok: (Int) -> Bool) -> Int {
            var lo = 0, hi = n; while lo < hi { let mid = (lo + hi + 1) / 2; if ok(mid) { lo = mid } else { hi = mid - 1 } }; return lo
        }
        func trim<E: Encodable>(_ arr: inout [E]?) {
            guard let items = arr, bytes(items) > limit else { return }
            let k = fit(items.count) { bytes(Array(items.prefix($0))) <= limit }
            arr = k > 0 ? Array(items.prefix(k)) : nil
        }
        trim(&sections.contacts); trim(&sections.reminders); trim(&sections.messages)
        // Keep the same rows as the ordinary scan at the byte limit. Use
        // only remaining room for optional provenance before computing hashes.
        if let notes = sections.notes, notes.contains(where: { $0.origin != nil }), bytes(notes) > limit {
            var baseline = scanComparison(sections)
            trim(&baseline.notes)
            if let rows = baseline.notes {
                func marked(_ count: Int) -> [DeviceNotePayload] {
                    Array(notes.prefix(count) + rows.dropFirst(count))
                }
                sections.notes = marked(fit(rows.count) { bytes(marked($0)) <= limit })
            } else { sections.notes = nil }
        } else { trim(&sections.notes) }
        if var mail = sections.mail, bytes(mail) > limit {
            let half = mail.count / 2
            for i in half..<mail.count where mail[i].body.count > 400 {
                mail[i].body = String(mail[i].body.prefix(400))
            }
            if bytes(mail) > limit {
                for i in 0..<mail.count where mail[i].body.count > 900 {
                    mail[i].body = String(mail[i].body.prefix(900))
                }
            }
            if bytes(mail) > limit {
                let third = mail.count / 3
                for i in third..<mail.count where !mail[i].body.isEmpty {
                    mail[i].body = ""
                }
            }
            if bytes(mail) > limit {
                for i in 0..<mail.count where !mail[i].body.isEmpty {
                    mail[i].body = String(mail[i].body.prefix(240))
                }
            }
            if bytes(mail) > limit {
                for i in 0..<mail.count where !mail[i].body.isEmpty {
                    mail[i].body = ""
                }
            }
            sections.mail = mail
        }
        trim(&sections.mail); trim(&sections.files); trim(&sections.aiChats)
        if var cal = sections.calendar, bytes(cal) > limit {
            cal.events = Array(cal.events.prefix(fit(cal.events.count) { var c = cal; c.events = Array(cal.events.prefix($0)); return bytes(c) <= limit }))
            sections.calendar = (cal.calendars.isEmpty && cal.events.isEmpty) ? nil : cal
        }
        if var b = sections.browsing, bytes(b) > limit {
            while bytes(b) > limit {
                if !b.recentPages.isEmpty { b.recentPages.removeLast() }
                else if !b.bookmarks.isEmpty { b.bookmarks.removeLast() }
                else if !b.topDomains.isEmpty { b.topDomains.removeLast() } else { break }
            }
            sections.browsing = (b.topDomains.count + b.recentPages.count + b.bookmarks.count) > 0 ? b : nil
        }
        if var apps = sections.apps, bytes(apps) > limit {
            apps.apps = Array(apps.apps.prefix(fit(apps.apps.count) { var c = apps; c.apps = Array(apps.apps.prefix($0)); return bytes(c) <= limit }))
            sections.apps = apps.apps.isEmpty ? nil : apps
        }
    }

    public static func mergeBackupExtractions(_ extractions: [MacIPhoneBackup.ExtractedData], enabledSources: Set<MacContextSource>, into payload: inout SyncDeviceContextPayload) -> [MacContextSource: Int] {
        guard !extractions.isEmpty else { return recomputeItemCounts(for: payload.sections) }
        func dedupe<T>(_ items: [T], limit: Int = .max, key: (T) -> String) -> [T] {
            var seen: Set<String> = []; return Array(items.filter { seen.insert(key($0)).inserted }.prefix(limit))
        }
        if enabledSources.contains(.messages), !extractions.flatMap(\.messages).isEmpty {
            payload.sections.messages = mergeMessageThreads(dedupe((payload.sections.messages ?? []) + extractions.flatMap(\.messages)) { "\($0.service.lowercased())|\($0.handle.lowercased())|\($0.contactName.lowercased())" })
        }
        if enabledSources.contains(.notes), !extractions.flatMap(\.notes).isEmpty {
            payload.sections.notes = Array(dedupe((payload.sections.notes ?? []) + extractions.flatMap(\.notes)) { $0.title.lowercased() }.sorted { $0.modifiedIso > $1.modifiedIso }.prefix(250))
        }
        if enabledSources.contains(.browsing) {
            let d = extractions.flatMap(\.topDomains), p = extractions.flatMap(\.recentPages), b = extractions.flatMap(\.bookmarks)
            if !d.isEmpty || !p.isEmpty || !b.isEmpty {
                var br = payload.sections.browsing ?? DeviceBrowsingPayload(), doms: [String: DeviceDomainVisitPayload] = [:]
                for x in br.topDomains + d { if var ex = doms[x.domain] { ex.visitCount += x.visitCount; doms[x.domain] = ex } else { doms[x.domain] = x } }
                br.topDomains = Array(doms.values.sorted { $0.visitCount > $1.visitCount }.prefix(120))
                br.recentPages = dedupe((br.recentPages + p).sorted { $0.visitedIso > $1.visitedIso }, limit: 250) { "\($0.domain)|\($0.title.lowercased())" }
                br.bookmarks = dedupe(br.bookmarks + b, limit: 150) { "\($0.domain)|\($0.title.lowercased())" }
                payload.sections.browsing = br
            }
        }
        if enabledSources.contains(.profile), !extractions.flatMap(\.walletSignals).isEmpty {
            var p = payload.sections.profile ?? DeviceProfilePayload()
            p.walletSignals = dedupe(p.walletSignals + extractions.flatMap(\.walletSignals), limit: 60) { $0.lowercased() }
            payload.sections.profile = p
        }
        if enabledSources.contains(.apps), !extractions.flatMap(\.apps).isEmpty {
            var a = payload.sections.apps ?? DeviceAppsPayload()
            a.apps = dedupe(a.apps + extractions.flatMap(\.apps), limit: 120) { $0.bundleId.lowercased() }
            a.categories = Array(Set(a.apps.map(\.category))).sorted()
            payload.sections.apps = a
        }
        enforceSectionByteBudgets(&payload.sections, maxBytesPerSection: maxSectionJSONBytes)
        payload.contentHash = computeContentHash(sections: payload.sections, enabledSources: payload.enabledSources)
        return recomputeItemCounts(for: payload.sections)
    }

    private static func recomputeItemCounts(for s: DeviceContextSectionsPayload) -> [MacContextSource: Int] {
        var c: [MacContextSource: Int] = [:]
        if s.profile != nil { c[.profile] = 1 }
        if let v = s.contacts, !v.isEmpty { c[.contacts] = v.count }
        if let v = s.calendar, (!v.calendars.isEmpty || !v.events.isEmpty) { c[.calendar] = max(v.events.count, v.calendars.count) }
        if let v = s.reminders, !v.isEmpty { c[.reminders] = v.count }
        if let v = s.messages, !v.isEmpty { c[.messages] = v.count }
        if let v = s.notes, !v.isEmpty { c[.notes] = v.count }
        if let v = s.mail, !v.isEmpty { c[.mail] = v.count }
        if let v = s.browsing, v.topDomains.count + v.bookmarks.count > 0 { c[.browsing] = v.topDomains.count + v.bookmarks.count }
        if let v = s.apps, !v.apps.isEmpty { c[.apps] = v.apps.count }
        if let v = s.files, !v.isEmpty { c[.files] = v.count }
        return c
    }

    /// Background scans never carry the explicit scan's provenance. It must
    /// not itself look like an edit and trigger a new transfer on the next scan.
    static func scanComparison(_ sections: DeviceContextSectionsPayload) -> DeviceContextSectionsPayload {
        guard let notes = sections.notes, notes.contains(where: { $0.origin != nil }) else { return sections }
        var local = sections
        local.notes = notes.map { var row = $0; row.origin = nil; return row }
        return local
    }

    public static func computeContentHash(sections: DeviceContextSectionsPayload, enabledSources: [String]) -> String {
        let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
        var d = SHA256()
        if let data = try? enc.encode(sections) { d.update(data: data) }
        d.update(data: Data(enabledSources.joined(separator: ",").utf8))
        return d.finalize().map { String(format: "%02x", $0) }.joined()
    }

    public static func computeSectionHashes(sections s: DeviceContextSectionsPayload) -> [MacContextSource: String] {
        let enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
        func h<T: Encodable>(_ v: T?) -> String? { v.flatMap { try? enc.encode($0) }.map { SHA256.hash(data: $0).map { String(format: "%02x", $0) }.joined() } }
        let filesHash: String? = {
            guard s.files != nil || s.aiChats != nil else { return nil }
            var d = SHA256()
            if let f = s.files, let data = try? enc.encode(f) { d.update(data: data) }
            if let c = s.aiChats, let data = try? enc.encode(c) { d.update(data: data) }
            return d.finalize().map { String(format: "%02x", $0) }.joined()
        }()
        let pairs: [(MacContextSource, String?)] = [
            (.profile, h(s.profile)), (.contacts, h(s.contacts)), (.calendar, h(s.calendar)), (.reminders, h(s.reminders)), (.messages, h(s.messages)),
            (.notes, h(s.notes)), (.mail, h(s.mail)), (.browsing, h(s.browsing)), (.apps, h(s.apps)), (.files, filesHash),
        ]
        return Dictionary(uniqueKeysWithValues: pairs.compactMap { src, val in val.map { (src, $0) } })
    }

    public static func deltaPayload(from payload: SyncDeviceContextPayload, currentHashes: [MacContextSource: String], previousHashes: [MacContextSource: String]) -> SyncDeviceContextPayload {
        guard !previousHashes.isEmpty else { return payload }
        var filtered = payload, omitted = false
        func same(_ s: MacContextSource) -> Bool { guard let c = currentHashes[s], c == previousHashes[s] else { return false }; omitted = true; return true }
        if same(.profile) { filtered.sections.profile = nil }; if same(.contacts) { filtered.sections.contacts = nil }
        if same(.calendar) { filtered.sections.calendar = nil }; if same(.reminders) { filtered.sections.reminders = nil }
        if same(.messages) { filtered.sections.messages = nil }; if same(.notes) { filtered.sections.notes = nil }
        if same(.mail) { filtered.sections.mail = nil }; if same(.browsing) { filtered.sections.browsing = nil }
        if same(.apps) { filtered.sections.apps = nil }; if same(.files) { filtered.sections.files = nil; filtered.sections.aiChats = nil }
        if omitted { filtered.clearDisabled = false }
        return filtered
    }

    // MARK: 1. Profile & 2. Contacts

    public static func collectProfile(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser, meContact: DeviceContactPayload? = nil) -> DeviceProfilePayload {
        var p = DeviceProfilePayload()
        p.locale = Locale.current.identifier; p.languages = Array(Locale.preferredLanguages.prefix(5)); p.timezone = TimeZone.current.identifier
        p.computerName = MacContextScrubber.cleanText(Host.current().localizedName ?? ProcessInfo.processInfo.hostName, maxChars: 80)
        p.osVersion = MacContextScrubber.cleanText(ProcessInfo.processInfo.operatingSystemVersionString, maxChars: 60)
        p.appearance = (UserDefaults.standard.string(forKey: "AppleInterfaceStyle")?.lowercased() == "dark") ? "dark" : "light"
        if let raw = try? String(contentsOf: homeDirectory.appendingPathComponent(".gitconfig"), encoding: .utf8) {
            let g = parseGitUserSection(raw); p.gitName = g.name; p.gitEmail = g.email
        }
        if let me = meContact {
            p.fullName = me.name; p.nickname = me.nickname; p.organization = me.organization; p.jobTitle = me.jobTitle; p.emails = me.emails; p.birthday = me.birthday
        } else if !NSFullUserName().isEmpty { p.fullName = MacContextScrubber.cleanText(NSFullUserName(), maxChars: 80) }
        return p
    }

    static func parseGitUserSection(_ content: String) -> (name: String, email: String) {
        var inUser = false, name = "", email = ""
        for line in content.split(whereSeparator: \.isNewline) {
            let t = line.trimmingCharacters(in: .whitespaces)
            if t.hasPrefix("[") { inUser = (t.lowercased() == "[user]"); continue }
            guard inUser, let eq = t.firstIndex(of: "=") else { continue }
            let k = t[..<eq].trimmingCharacters(in: .whitespaces).lowercased(), v = t[t.index(after: eq)...].trimmingCharacters(in: .whitespaces)
            if k == "name", name.isEmpty { name = MacContextScrubber.cleanText(v, maxChars: 80) }
            else if k == "email", email.isEmpty { email = MacContextScrubber.cleanText(v, maxChars: 100) }
        }
        return (name, email)
    }

    struct ContactsResult {
        var me: DeviceContactPayload?, contacts: [DeviceContactPayload]
        var allRanked: [(baseScore: Int, payload: DeviceContactPayload)], handleLookup: [String: String]
    }

    static func collectContacts() -> ContactsResult {
        let store = CNContactStore()
        let keys: [CNKeyDescriptor] = [
            CNContactGivenNameKey, CNContactFamilyNameKey, CNContactNicknameKey, CNContactOrganizationNameKey, CNContactDepartmentNameKey,
            CNContactJobTitleKey, CNContactEmailAddressesKey, CNContactPhoneNumbersKey, CNContactPostalAddressesKey, CNContactRelationsKey, CNContactBirthdayKey, CNContactIdentifierKey,
        ].map { $0 as CNKeyDescriptor }
        var groupsByContact: [String: [String]] = [:]
        for g in (try? store.groups(matching: nil)) ?? [] {
            for m in (try? store.unifiedContacts(matching: CNContact.predicateForContactsInGroup(withIdentifier: g.identifier), keysToFetch: [CNContactIdentifierKey as CNKeyDescriptor])) ?? [] {
                groupsByContact[m.identifier, default: []].append(g.name)
            }
        }
        let me = try? store.unifiedMeContactWithKeys(toFetch: keys)
        let mePayload = me.map { makeContactPayload($0, isMe: true, groups: groupsByContact[$0.identifier] ?? []) }
        var ranked: [(baseScore: Int, payload: DeviceContactPayload)] = [], lookup: [String: String] = [:]
        try? store.enumerateContacts(with: CNContactFetchRequest(keysToFetch: keys)) { c, _ in
            let isMe = (c.identifier == me?.identifier), p = makeContactPayload(c, isMe: isMe, groups: groupsByContact[c.identifier] ?? [])
            guard !p.name.isEmpty else { return }
            p.emails.forEach { lookup[$0.lowercased()] = p.name }
            p.phones.map(normalizePhone).filter { !$0.isEmpty }.forEach { lookup[$0] = p.name }
            let score = (isMe ? 10_000 : 0) + (p.relationships.isEmpty ? 0 : 50) + (p.groups.isEmpty ? 0 : 25) + (p.organization.isEmpty ? 0 : 15)
                + (p.jobTitle.isEmpty ? 0 : 10) + (p.birthday.isEmpty ? 0 : 10) + (p.emails.isEmpty ? 0 : 8) + (p.phones.isEmpty ? 0 : 8) + (p.nickname.isEmpty ? 0 : 6)
            ranked.append((score, p))
        }
        ranked.sort { $0.baseScore != $1.baseScore ? $0.baseScore > $1.baseScore : $0.payload.name.localizedCaseInsensitiveCompare($1.payload.name) == .orderedAscending }
        return ContactsResult(me: mePayload, contacts: Array(ranked.prefix(80).map(\.payload)), allRanked: ranked, handleLookup: lookup)
    }

    public static func rankContactsByInteraction(
        _ allRanked: [(baseScore: Int, payload: DeviceContactPayload)], messages: [DeviceMessageThreadPayload],
        mail: [DeviceMailThreadPayload], calendar: DeviceCalendarPayload?, mailVIPs: Set<String> = []
    ) -> [DeviceContactPayload] {
        var nameB: [String: Int] = [:], emailB: [String: Int] = [:], phoneB: [String: Int] = [:]
        for vip in mailVIPs { if vip.contains("@") { emailB[vip, default: 0] += 600 } else { nameB[vip, default: 0] += 600 } }
        for t in messages {
            let w = min(600, max(60, t.messageCount30d * 10))
            if !t.contactName.isEmpty { nameB[t.contactName.lowercased(), default: 0] += w }
            let n = normalizePhone(t.handle); if !n.isEmpty { phoneB[n, default: 0] += w }
            if t.handle.contains("@") { emailB[t.handle.lowercased(), default: 0] += w }
        }
        for m in mail {
            let w = min(300, max(35, m.count30d * 12))
            if !m.senderAddress.isEmpty { emailB[m.senderAddress.lowercased(), default: 0] += w }
            if !m.sender.isEmpty { nameB[m.sender.lowercased(), default: 0] += w / 2 }
        }
        for who in calendar?.frequentCollaborators ?? [] {
            let l = who.lowercased()
            if let lt = l.firstIndex(of: "<"), let gt = l[lt...].firstIndex(of: ">") {
                let nm = l[..<lt].trimmingCharacters(in: .whitespacesAndNewlines)
                let em = l[l.index(after: lt)..<gt].trimmingCharacters(in: .whitespacesAndNewlines)
                if !nm.isEmpty { nameB[nm, default: 0] += 90 }
                if em.contains("@") { emailB[em, default: 0] += 90 }
            } else {
                nameB[l, default: 0] += 90
                if l.contains("@") { emailB[l, default: 0] += 90 }
            }
        }
        let rescored: [(Int, DeviceContactPayload)] = allRanked.map { entry in
            var s = entry.baseScore
            var p = entry.payload
            let ln = p.name.lowercased()
            let isVIP = mailVIPs.contains(ln) || p.emails.contains { mailVIPs.contains($0.lowercased()) }
            if isVIP && !p.groups.contains("Mail VIP") { p.groups.insert("Mail VIP", at: 0) }
            s += nameB[ln] ?? 0
            for e in p.emails { s += emailB[e.lowercased()] ?? 0 }
            for ph in p.phones {
                let n = normalizePhone(ph)
                if !n.isEmpty { s += phoneB[n] ?? 0 }
            }
            return (s, p)
        }
        return Array(rescored.sorted { $0.0 != $1.0 ? $0.0 > $1.0 : $0.1.name.localizedCaseInsensitiveCompare($1.1.name) == .orderedAscending }.prefix(250).map(\.1))
    }

    private static func makeContactPayload(_ c: CNContact, isMe: Bool, groups: [String]) -> DeviceContactPayload {
        let join: ([String], String) -> String = { $0.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: $1) }
        let name = join([c.givenName, c.familyName], " ")
        var item = DeviceContactPayload(name: MacContextScrubber.cleanText(name.isEmpty ? c.organizationName : name, maxChars: 80))
        item.nickname = MacContextScrubber.cleanText(c.nickname, maxChars: 40)
        item.organization = MacContextScrubber.cleanText(join([c.organizationName, c.departmentName], " / "), maxChars: 80)
        item.jobTitle = MacContextScrubber.cleanText(c.jobTitle, maxChars: 80)
        item.emails = Array(c.emailAddresses.prefix(3).map { MacContextScrubber.cleanText(String($0.value), maxChars: 100) })
        item.phones = Array(c.phoneNumbers.prefix(2).map { MacContextScrubber.cleanText($0.value.stringValue, maxChars: 32) })
        item.relationships = Array(c.contactRelations.prefix(isMe ? 12 : 6).map { r in
            let l = CNLabeledValue<CNContactRelation>.localizedString(forLabel: r.label ?? "")
            return MacContextScrubber.cleanText(l.isEmpty ? r.value.name : "\(l): \(r.value.name)", maxChars: 60)
        })
        var g = groups.map { MacContextScrubber.cleanText($0, maxChars: 40) }.filter { !$0.isEmpty }
        if let postal = c.postalAddresses.first?.value { let loc = join([postal.city, postal.country], ", "); if !loc.isEmpty { g.append(MacContextScrubber.cleanText(loc, maxChars: 40)) } }
        item.groups = Array(g.prefix(5))
        if let b = c.birthday, let m = b.month, let d = b.day { item.birthday = String(format: "%02d-%02d", m, d) }
        item.isMe = isMe; return item
    }

    static func normalizePhone(_ raw: String) -> String { let d = raw.filter(\.isNumber); return d.count >= 10 ? String(d.suffix(10)) : d }

    // MARK: 3. Calendar & 4. Reminders

    /// Formats a Calendar attendee or organizer preserving both display name and email address
    /// (`"Name <email@domain>"`) so downstream entity mastering and company/domain linking work
    /// automatically with zero setup.
    public static func formatCalendarParticipant(name: String?, mailtoURL: String) -> String {
        let rawName = MacContextScrubber.cleanText((name ?? "").trimmingCharacters(in: .whitespacesAndNewlines), maxChars: 42)
        let rawEmail = MacContextScrubber.cleanText(
            mailtoURL.replacingOccurrences(of: "mailto:", with: "", options: .caseInsensitive)
                .trimmingCharacters(in: .whitespacesAndNewlines)
                .lowercased(),
            maxChars: 54
        )
        let email = rawEmail.contains("@") ? rawEmail : ""
        if !rawName.isEmpty && !email.isEmpty && !rawName.lowercased().contains(email) {
            return "\(rawName) <\(email)>"
        }
        return rawName.isEmpty ? email : rawName
    }

    static func collectCalendar(now: Date) -> DeviceCalendarPayload {
        let store = EKEventStore(), cals = store.calendars(for: .event), cal = Calendar.current
        var out = DeviceCalendarPayload()
        out.calendars = Array(cals.map { MacContextScrubber.cleanText($0.title, maxChars: 60) }.filter { !$0.isEmpty }.prefix(20))
        guard let past = cal.date(byAdding: .day, value: -90, to: now), let future = cal.date(byAdding: .day, value: 90, to: now) else { return out }
        let events = store.events(matching: store.predicateForEvents(withStart: past, end: future, calendars: cals)).sorted { $0.startDate < $1.startDate }

        var recurring: [String: Int] = [:], collab: [String: Int] = [:], wdCounts = [Int](repeating: 0, count: 7), starts: [Int] = [], ends: [Int] = []
        for ev in events {
            let t = MacContextScrubber.cleanText(ev.title ?? "", maxChars: 100)
            if ev.hasRecurrenceRules, !t.isEmpty { recurring[t, default: 0] += 1 }
            for p in (ev.attendees ?? []) where !p.isCurrentUser {
                let who = formatCalendarParticipant(name: p.name, mailtoURL: p.url.absoluteString)
                if !who.isEmpty { collab[who, default: 0] += 1 }
            }
            if !ev.isAllDay {
                let s = cal.dateComponents([.weekday, .hour, .minute], from: ev.startDate), e = cal.dateComponents([.hour, .minute], from: ev.endDate)
                if let wd = s.weekday, let hr = s.hour, let min = s.minute, (7...20).contains(hr) {
                    wdCounts[(wd + 5) % 7] += 1; starts.append(hr * 60 + min)
                    if let eh = e.hour, let em = e.minute, eh * 60 + em > hr * 60 + min, eh * 60 + em <= 22 * 60 { ends.append(eh * 60 + em) }
                }
            }
        }
        let timed = wdCounts.reduce(0, +)
        if timed >= 8, starts.count >= 6, ends.count >= 6 {
            let mask = (0..<7).reduce(0) { wdCounts[$1] >= max(2, timed / 12) ? ($0 | (1 << $1)) : $0 }
            let ss = starts.sorted(), es = ends.sorted()
            let rs = (ss[ss.count * 15 / 100] / 30) * 30, re = ((es[min(es.count - 1, es.count * 85 / 100)] + 29) / 30) * 30
            if mask > 0 && re > rs && re < 1440 { out.inferredWorkdays = mask; out.inferredStartMinute = rs; out.inferredEndMinute = re }
        }
        out.recurringRoutines = recurring.sorted { $0.value > $1.value }.prefix(20).map(\.key)
        out.frequentCollaborators = collab.sorted { $0.value > $1.value }.prefix(20).map(\.key)
        let selected = Array(events.filter { $0.endDate < now }.suffix(120)) + Array(events.filter { $0.endDate >= now }.prefix(180))
        out.events = selected.prefix(300).compactMap { ev in
            let title = MacContextScrubber.cleanText(ev.title ?? "", maxChars: 130); guard !title.isEmpty else { return nil }
            let attendees: [String] = Array((ev.attendees ?? []).filter { !$0.isCurrentUser }.compactMap { p -> String? in
                let base = formatCalendarParticipant(name: p.name, mailtoURL: p.url.absoluteString)
                guard !base.isEmpty else { return nil }
                switch p.participantStatus {
                case .declined: return "\(base) [declined]"
                case .tentative: return "\(base) [tentative]"
                default: return base
                }
            }.prefix(8))
            var prefixes: [String] = []
            switch ev.attendees?.first(where: \.isCurrentUser)?.participantStatus {
            case .pending: prefixes.append("[RSVP: pending]")
            case .tentative: prefixes.append("[RSVP: tentative]")
            case .declined: prefixes.append("[RSVP: declined]")
            case .accepted: prefixes.append("[RSVP: accepted]")
            default: break
            }
            if let org = ev.organizer, !org.isCurrentUser {
                let orgLabel = formatCalendarParticipant(name: org.name, mailtoURL: org.url.absoluteString)
                if !orgLabel.isEmpty { prefixes.append("[Org: \(orgLabel)]") }
            }
            let prefixStr = prefixes.joined(separator: " ")
            let notes = MacContextScrubber.cleanMessageSnippet(ev.notes ?? "", maxChars: 340) ?? ""
            let combinedNotes = prefixStr.isEmpty ? notes : (notes.isEmpty ? prefixStr : "\(prefixStr) \(notes)")
            return DeviceCalendarEventPayload(
                title: title, calendar: MacContextScrubber.cleanText(ev.calendar.title, maxChars: 50), startIso: MacIO.iso(ev.startDate), endIso: MacIO.iso(ev.endDate),
                allDay: ev.isAllDay, recurring: ev.hasRecurrenceRules, location: MacContextScrubber.cleanText(ev.location ?? "", maxChars: 120),
                attendees: attendees, notesExcerpt: combinedNotes
            )
        }
        return out
    }

    static func collectReminders(now: Date) async -> [DeviceReminderPayload] {
        let store = EKEventStore(), cals = store.calendars(for: .reminder)
        guard !cals.isEmpty else { return [] }
        let cutoff = now.addingTimeInterval(-60 * 86_400)
        return await withCheckedContinuation { cont in
            store.fetchReminders(matching: store.predicateForReminders(in: cals)) { found in
                let sorted = (found ?? []).filter { !$0.isCompleted || (($0.completionDate ?? .distantPast) >= cutoff) }
                    .sorted { $0.isCompleted != $1.isCompleted ? !$0.isCompleted : ($0.dueDateComponents?.date ?? .distantFuture) < ($1.dueDateComponents?.date ?? .distantFuture) }
                cont.resume(returning: sorted.prefix(200).compactMap { rem in
                    let t = MacContextScrubber.cleanText(rem.title ?? "", maxChars: 160); guard !t.isEmpty else { return nil }
                    return DeviceReminderPayload(title: t, list: MacContextScrubber.cleanText(rem.calendar.title, maxChars: 50), dueIso: rem.dueDateComponents?.date.map(MacIO.iso) ?? "",
                                                 priority: rem.priority, completed: rem.isCompleted, notesExcerpt: MacContextScrubber.cleanMessageSnippet(rem.notes ?? "", maxChars: 320) ?? "")
                })
            }
        }
    }
}
#endif
