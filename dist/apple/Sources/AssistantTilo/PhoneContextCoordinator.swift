#if os(iOS)
import Contacts
import CryptoKit
import EventKit
import Foundation
import HealthKit
import ShellCore
import TiloLive
import UIKit

@MainActor
final class PhoneContextCoordinator {
    private static let deviceIdKey = "TiloPhoneContextDeviceID", lastHashesKey = "TiloPhoneContextLastHashesByWorkspace"
    private let engine: TiloEngine; private let defaults: UserDefaults; private let deviceId: String
    private var isSignedIn = false, isSyncing = false, activeWorkspaceKey: String?, lastSyncedHash = "", lastSyncAt: Date?
    private var observers: [NSObjectProtocol] = [], periodicTask: Task<Void, Never>?

    init(engine: TiloEngine, defaults: UserDefaults = .standard) {
        self.engine = engine; self.defaults = defaults
        if let saved = defaults.string(forKey: Self.deviceIdKey), !saved.isEmpty { deviceId = saved }
        else { let made = "iphone-\(UUID().uuidString.lowercased())"; defaults.set(made, forKey: Self.deviceIdKey); deviceId = made }
        for name: Notification.Name in [UIApplication.didBecomeActiveNotification, .EKEventStoreChanged, .CNContactStoreDidChange, .NSSystemTimeZoneDidChange] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in await self?.syncIfDue(force: name == .NSSystemTimeZoneDidChange) }
            })
        }
    }

    isolated deinit { periodicTask?.cancel(); observers.forEach { NotificationCenter.default.removeObserver($0) } }

    func handleSignedIn(personID: String, workspaceID: String) {
        isSignedIn = true
        let key = workspaceID.isEmpty ? nil : (personID.isEmpty ? workspaceID : "\(personID):\(workspaceID)")
        activeWorkspaceKey = key; lastSyncedHash = key.flatMap { (defaults.dictionary(forKey: Self.lastHashesKey) as? [String: String])?[$0] } ?? ""
        if periodicTask == nil {
            periodicTask = Task { [weak self] in
                while !Task.isCancelled { try? await Task.sleep(for: .seconds(30 * 60)); guard !Task.isCancelled, let self, self.isSignedIn else { return }; await self.syncIfDue(force: false) }
            }
        }
        Task { [weak self] in await self?.syncIfDue(force: false) }
    }

    func handleSignedOut() { isSignedIn = false; activeWorkspaceKey = nil; lastSyncedHash = ""; lastSyncAt = nil; periodicTask?.cancel(); periodicTask = nil }

    func syncIfDue(force: Bool) async {
        guard isSignedIn, !isSyncing else { return }
        if !force, let last = lastSyncAt, Date().timeIntervalSince(last) < 180 { return }
        isSyncing = true; defer { isSyncing = false }
        let payload = await collectPayload(deviceName: Self.clean(UIDevice.current.name, 80), osVersion: Self.clean("iOS \(UIDevice.current.systemVersion)", 60))
        guard !payload.enabledSources.isEmpty else { return }
        if !force && payload.contentHash == lastSyncedHash { lastSyncAt = Date(); return }
        do {
            _ = try await engine.syncDeviceContext(payload); lastSyncedHash = payload.contentHash; lastSyncAt = Date()
            if let key = activeWorkspaceKey { var d = defaults.dictionary(forKey: Self.lastHashesKey) as? [String: String] ?? [:]; d[key] = payload.contentHash; defaults.set(d, forKey: Self.lastHashesKey) }
        } catch {}
    }

    private func collectPayload(deviceName: String, osVersion: String) async -> SyncDeviceContextPayload {
        var sections = DeviceContextSectionsPayload(), enabled = ["profile"], profile = DeviceProfilePayload()
        profile.computerName = deviceName; profile.osVersion = osVersion; profile.timezone = TimeZone.current.identifier
        profile.locale = Locale.current.identifier; profile.languages = Array(Locale.preferredLanguages.prefix(4))
        if let sleep = await collectSleepNote() { sections.notes = [sleep]; enabled.append("notes") }
        sections.profile = profile
        let calOk = [EKAuthorizationStatus.fullAccess, .authorized].contains(EKEventStore.authorizationStatus(for: .event))
        let remOk = [EKAuthorizationStatus.fullAccess, .authorized].contains(EKEventStore.authorizationStatus(for: .reminder))
        if calOk || remOk {
            let store = EKEventStore(), now = Date()
            if calOk { let cal = collectCalendar(store, now: now); if !cal.calendars.isEmpty || !cal.events.isEmpty { sections.calendar = cal; enabled.append("calendar") } }
            if remOk { let rems = await collectReminders(store, now: now); if !rems.isEmpty { sections.reminders = rems; enabled.append("reminders") } }
        }
        if [CNAuthorizationStatus.authorized, .limited].contains(CNContactStore.authorizationStatus(for: .contacts)) {
            let contacts = collectContacts(); if !contacts.isEmpty { sections.contacts = contacts; enabled.append("contacts") }
        }
        let sorted = Array(Set(enabled)).sorted(), enc = JSONEncoder(); enc.outputFormatting = [.sortedKeys]
        var h = SHA256(); if let d = try? enc.encode(sections) { h.update(data: d) }; h.update(data: Data(sorted.joined(separator: ",").utf8))
        return SyncDeviceContextPayload(deviceId: deviceId, deviceName: deviceName, platform: "ios", osVersion: osVersion, contentHash: h.finalize().map { String(format: "%02x", $0) }.joined(), enabledSources: sorted, clearDisabled: false, sections: sections)
    }

    private func collectCalendar(_ store: EKEventStore, now: Date) -> DeviceCalendarPayload {
        let events = store.events(matching: store.predicateForEvents(withStart: now.addingTimeInterval(-14 * 86400), end: now.addingTimeInterval(60 * 86400), calendars: nil)).sorted { $0.startDate < $1.startDate }
        var p = DeviceCalendarPayload(), collabs: [String: Int] = [:]
        p.calendars = Array(Set(store.calendars(for: .event).map { Self.clean($0.title, 60) }).sorted().prefix(20))
        for ev in events.prefix(120) {
            let title = Self.clean(ev.title ?? "", 140); guard !title.isEmpty else { continue }
            let attendees = (ev.attendees ?? []).prefix(8).compactMap { a -> String? in let n = Self.clean(a.name ?? "", 60); if !n.isEmpty { collabs[n, default: 0] += 1; return n }; return nil }
            p.events.append(.init(title: title, calendar: Self.clean(ev.calendar.title, 48), startIso: Self.iso(ev.startDate), endIso: Self.iso(ev.endDate), allDay: ev.isAllDay, recurring: ev.hasRecurrenceRules, location: Self.clean(ev.location ?? "", 100), attendees: attendees, notesExcerpt: Self.clean(ev.notes ?? "", 200)))
        }
        p.frequentCollaborators = collabs.sorted { $0.value > $1.value }.prefix(20).map(\.key); return p
    }

    private func collectReminders(_ store: EKEventStore, now: Date) async -> [DeviceReminderPayload] {
        let cutoff = now.addingTimeInterval(-14 * 86400)
        return await withCheckedContinuation { cont in
            store.fetchReminders(matching: store.predicateForReminders(in: nil)) { items in
                var out: [DeviceReminderPayload] = []
                for rem in items ?? [] {
                    if rem.isCompleted, (rem.completionDate ?? .distantPast) < cutoff { continue }
                    let title = Self.clean(rem.title ?? "", 140); guard !title.isEmpty else { continue }
                    out.append(.init(title: title, list: Self.clean(rem.calendar.title, 48), dueIso: rem.dueDateComponents?.date.map(Self.iso) ?? "", priority: rem.priority, completed: rem.isCompleted, notesExcerpt: Self.clean(rem.notes ?? "", 200)))
                    if out.count >= 100 { break }
                }
                cont.resume(returning: out)
            }
        }
    }

    private func collectContacts() -> [DeviceContactPayload] {
        let keys: [CNKeyDescriptor] = [CNContactGivenNameKey, CNContactFamilyNameKey, CNContactNicknameKey, CNContactOrganizationNameKey, CNContactJobTitleKey, CNContactEmailAddressesKey, CNContactPhoneNumbersKey, CNContactBirthdayKey, CNContactRelationsKey].map { $0 as CNKeyDescriptor }
        var out: [DeviceContactPayload] = []
        try? CNContactStore().enumerateContacts(with: CNContactFetchRequest(keysToFetch: keys)) { c, stop in
            let full = [c.givenName, c.familyName].map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }.joined(separator: " ")
            let name = Self.clean(full.isEmpty ? c.organizationName : full, 80); guard !name.isEmpty else { return }
            var item = DeviceContactPayload(name: name)
            item.nickname = Self.clean(c.nickname, 40); item.organization = Self.clean(c.organizationName, 80); item.jobTitle = Self.clean(c.jobTitle, 80)
            item.emails = c.emailAddresses.prefix(3).map { Self.clean(String($0.value), 100) }; item.phones = c.phoneNumbers.prefix(2).map { Self.clean($0.value.stringValue, 32) }
            item.relationships = c.contactRelations.prefix(6).map { let l = CNLabeledValue<CNContactRelation>.localizedString(forLabel: $0.label ?? ""); return Self.clean(l.isEmpty ? $0.value.name : "\(l): \($0.value.name)", 60) }
            if let b = c.birthday, let m = b.month, let d = b.day { item.birthday = String(format: "%02d-%02d", m, d) }
            out.append(item); if out.count >= 150 { stop.pointee = true }
        }
        return out
    }

    private func collectSleepNote() async -> DeviceNotePayload? {
        guard HKHealthStore.isHealthDataAvailable(), let sleepType = HKObjectType.categoryType(forIdentifier: .sleepAnalysis) else { return nil }
        let store = HKHealthStore(), now = Date(), pred = HKQuery.predicateForSamples(withStart: now.addingTimeInterval(-14 * 86400), end: now, options: .strictStartDate)
        let intervals: [(Date, Date)] = await withCheckedContinuation { cont in
            store.execute(HKSampleQuery(sampleType: sleepType, predicate: pred, limit: 120, sortDescriptors: [NSSortDescriptor(key: HKSampleSortIdentifierStartDate, ascending: false)]) { _, res, _ in
                cont.resume(returning: ((res as? [HKCategorySample]) ?? []).filter { $0.endDate.timeIntervalSince($0.startDate) >= 1800 }.map { ($0.startDate, $0.endDate) })
            })
        }
        guard intervals.count >= 3 else { return nil }
        let cal = Calendar.current; var bed: [Int] = [], wake: [Int] = []
        for (s, e) in intervals {
            let sc = cal.dateComponents([.hour, .minute], from: s), ec = cal.dateComponents([.hour, .minute], from: e)
            if let h = sc.hour, let m = sc.minute { let r = h * 60 + m; bed.append(r < 720 ? r + 1440 : r) }
            if let h = ec.hour, let m = ec.minute { wake.append(h * 60 + m) }
        }
        guard !bed.isEmpty, !wake.isEmpty else { return nil }
        bed.sort(); wake.sort(); let mb = bed[bed.count / 2] % 1440, mw = wake[wake.count / 2] % 1440
        return DeviceNotePayload(title: "iPhone Sleep Schedule (HealthKit)", folder: "iPhone Rhythm", modifiedIso: Self.iso(now),
                                 excerpt: String(format: "Observed median local sleep window (14d): %02d:%02d–%02d:%02d (%@).", mb / 60, mb % 60, mw / 60, mw % 60, TimeZone.current.identifier))
    }

    private nonisolated static func clean(_ raw: String, _ maxChars: Int) -> String {
        let s = ["\r\n", "\n", "\t"].reduce(raw) { $0.replacingOccurrences(of: $1, with: " ") }.trimmingCharacters(in: .whitespacesAndNewlines)
        return s.count <= maxChars ? s : String(s.prefix(maxChars))
    }
    private nonisolated static func iso(_ date: Date) -> String { ISO8601DateFormatter().string(from: date) }
}
#endif
