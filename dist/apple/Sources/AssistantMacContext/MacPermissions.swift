#if os(macOS)
import AppKit
import AssistantCore
import Contacts
import Darwin
import EventKit
import Foundation

/// Probes and requests macOS TCC permissions (Contacts, Calendars, Reminders) and Full Disk Access.
public enum MacContextPermissionsManager {
    public static func probe(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        confirmedGrants: Set<MacContextPermissionKind> = []
    ) -> MacContextPermissions {
        MacContextPermissions(
            contacts: resolvePermissionState(osState: probeContacts(), kind: .contacts, confirmedGrants: confirmedGrants),
            calendar: resolvePermissionState(osState: probeEventKit(.event), kind: .calendar, confirmedGrants: confirmedGrants),
            reminders: resolvePermissionState(osState: probeEventKit(.reminder), kind: .reminders, confirmedGrants: confirmedGrants),
            fullDiskAccess: probeFullDiskAccess(homeDirectory: homeDirectory)
        )
    }

    public static func resolvePermissionState(
        osState: MacContextPermissionState,
        kind: MacContextPermissionKind,
        confirmedGrants: Set<MacContextPermissionKind>
    ) -> MacContextPermissionState {
        (osState == .notDetermined && confirmedGrants.contains(kind)) ? .granted : osState
    }

    private static func probeContacts() -> MacContextPermissionState {
        switch CNContactStore.authorizationStatus(for: .contacts) {
        case .authorized: .granted
        case .notDetermined: .notDetermined
        case .denied, .restricted: .denied
        @unknown default: .unavailable
        }
    }

    private static func probeEventKit(_ entity: EKEntityType) -> MacContextPermissionState {
        switch EKEventStore.authorizationStatus(for: entity) {
        case .fullAccess: .granted
        case .notDetermined: .notDetermined
        case .denied, .restricted, .writeOnly: .denied
        @unknown default: .unavailable
        }
    }

    public static func probeFullDiskAccess(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser) -> MacContextPermissionState {
        let protectedFiles = [
            "Library/Messages/chat.db",
            "Library/Safari/Bookmarks.plist",
            "Library/Safari/History.db",
            "Library/Application Support/com.apple.TCC/TCC.db",
            "Library/Group Containers/group.com.apple.notes/NoteStore.sqlite",
            "Library/Application Support/Knowledge/knowledgeC.db",
        ]
        var sawEperm = false
        for rel in protectedFiles {
            let fd = Darwin.open(homeDirectory.appendingPathComponent(rel).path, O_RDONLY)
            if fd >= 0 { Darwin.close(fd); return .granted }
            if errno == EPERM || errno == EACCES { sawEperm = true }
        }
        if let dir = Darwin.opendir(homeDirectory.appendingPathComponent("Library/Mail").path) {
            Darwin.closedir(dir)
            return .granted
        } else if errno == EPERM || errno == EACCES {
            sawEperm = true
        }
        return sawEperm ? .denied : .notDetermined
    }

    @discardableResult
    public static func request(_ kind: MacContextPermissionKind) async -> Bool {
        switch kind {
        case .none: return true
        case .contacts:
            if probeContacts() == .denied { await openSettings(for: .contacts); return false }
            return (try? await CNContactStore().requestAccess(for: .contacts)) ?? false
        case .calendar, .reminders:
            let entity: EKEntityType = kind == .calendar ? .event : .reminder
            if probeEventKit(entity) == .denied { await openSettings(for: kind); return false }
            let store = EKEventStore()
            let granted = kind == .calendar
                ? ((try? await store.requestFullAccessToEvents()) ?? false)
                : ((try? await store.requestFullAccessToReminders()) ?? false)
            if granted { store.reset() }
            return granted
        case .fullDiskAccess:
            await openSettings(for: .fullDiskAccess)
            return probeFullDiskAccess() == .granted
        }
    }

    @MainActor
    public static func openSettings(for kind: MacContextPermissionKind) {
        let suffix: String
        switch kind {
        case .none: return
        case .contacts: suffix = "Privacy_Contacts"
        case .calendar: suffix = "Privacy_Calendars"
        case .reminders: suffix = "Privacy_Reminders"
        case .fullDiskAccess: suffix = "Privacy_AllFiles"
        }
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?\(suffix)") {
            NSWorkspace.shared.open(url)
        }
    }
}
#endif
