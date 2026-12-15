#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI
import UserNotifications

/// Local delivery can make an update quieter. It can never override a hold
/// from the workspace, a quiet item, or the user's macOS notification settings.
@MainActor @Observable
package final class DesktopNotifications {
    enum Delivery: String { case banner = "Banner", quiet = "Quiet", inbox = "In Tilo" }
    private static let key = "AssistantQuietNotificationKinds"
    private var muted: Set<Notice.Kind> = []
    @ObservationIgnored private var preferences: UserDefaults?
    @ObservationIgnored var status: (() async -> Status?)?

    struct Status {
        let allowsBanners: Bool
        let hidesWhenLocked: Bool

        init(_ settings: UNNotificationSettings) {
            allowsBanners = settings.authorizationStatus == .authorized &&
                settings.alertSetting == .enabled && settings.alertStyle != .none
            hidesWhenLocked = settings.lockScreenSetting != .enabled || settings.showPreviewsSetting != .always
        }
    }

    func restore(from preferences: UserDefaults) {
        self.preferences = preferences
        muted = Set((preferences.stringArray(forKey: Self.key) ?? []).compactMap(Notice.Kind.init))
    }

    func delivery(for kind: Notice.Kind) -> Delivery {
        if kind == .quiet { return muted.contains(.quiet) ? .inbox : .quiet }
        return muted.contains(kind) ? .quiet : .banner
    }

    func delivery(for notice: Notice) -> Delivery {
        if notice.kind == .quiet { return delivery(for: .quiet) }
        guard notice.interrupts else { return .quiet }
        return delivery(for: notice.kind)
    }

    func toggle(_ kind: Notice.Kind) {
        if !muted.insert(kind).inserted { muted.remove(kind) }
        preferences?.set(muted.map(\.rawValue).sorted(), forKey: Self.key)
    }

    func openSystemSettings() {
        guard let url = URL(string: "x-apple.systempreferences:com.apple.Notifications-Settings.extension?id=so.tilo.assistant")
        else { return }
        NSWorkspace.shared.open(url)
    }
}

/// Less common delivery rules stay reachable alongside macOS's preview settings.
struct DesktopNotificationMenu: View {
    let settings: DesktopNotifications

    var body: some View {
        Menu {
            delivery(.reminder, "Reminders")
            delivery(.important, "Important updates")
            Divider()
            Button("Open System Settings…", action: settings.openSystemSettings)
        } label: {
            DesktopIcon("ellipsis").foregroundStyle(RosterColor.ink2).frame(width: 34, height: 34)
        }
        .menuIndicator(.hidden).menuStyle(.borderlessButton).fixedSize()
        .accessibilityLabel("More notification settings")
        .help("Reminders, important updates and System Settings")
    }

    private func delivery(_ kind: Notice.Kind, _ title: String) -> some View {
        Picker(title, selection: Binding(get: { settings.delivery(for: kind) }, set: { value in
            if settings.delivery(for: kind) != value { settings.toggle(kind) }
        })) {
            Text("Banner").tag(DesktopNotifications.Delivery.banner)
            Text("Quiet").tag(DesktopNotifications.Delivery.quiet)
        }
    }
}

struct DesktopNotificationSettings: View {
    let layer: DesktopLayer
    @State private var status: DesktopNotifications.Status?
    @State private var refresh = 0
    private var settings: DesktopNotifications { layer.notifications }

    var body: some View {
        DesktopHeader(layer: layer, title: "Notifications")
        VStack(spacing: 0) {
            row(.decision, "Needs a decision", "A draft to review or a choice to make")
            row(.brief, "Upcoming meetings", "A brief before a call")
            row(.quiet, "Routine work", "Completed checks and sorted mail")
            Button(action: settings.openSystemSettings) {
                HStack(spacing: 5) {
                    label("When locked", "Keep names and message text private")
                    DesktopLabel(status.map { $0.hidesWhenLocked ? "Hidden" : "Visible" } ?? "Mac settings", 13)
                    DesktopIcon("cr", 14).foregroundStyle(DesktopStyle.dim)
                }.frame(minHeight: 64).contentShape(Rectangle())
            }
            .buttonStyle(DesktopPress())
            .help("Change notification previews in System Settings")
        }
        .padding(.horizontal, 22).padding(.top, 2).padding(.bottom, 17)
        Text(status?.allowsBanners == false
             ? "Banners are off in macOS. You can still review updates in While you worked."
             : "Focus and notification previews follow your Mac settings.")
            .desktopType(13, color: DesktopStyle.dim)
            .fixedSize(horizontal: false, vertical: true).desktopStretch()
            .padding(.horizontal, 22).padding(.bottom, 19)
            .task(id: refresh) {
                let updated = await settings.status?()
                if !Task.isCancelled { status = updated }
            }
            .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
                refresh += 1
            }
    }

    @ViewBuilder private func row(_ kind: Notice.Kind, _ title: String, _ detail: String) -> some View {
        let value = settings.delivery(for: kind)
        Button { settings.toggle(kind) } label: {
            HStack(spacing: 5) {
                label(title, detail)
                DesktopLabel(value.rawValue, 13)
                DesktopIcon("cr", 14).foregroundStyle(DesktopStyle.dim)
            }.frame(minHeight: 64).contentShape(Rectangle())
        }
        .buttonStyle(DesktopPress())
        .accessibilityLabel(title)
        .accessibilityValue(value.rawValue)
        .help(kind == .quiet ? "List quietly in Notification Center or keep only in Tilo" : "Switch between banners and quiet delivery")
        DesktopLine(inset: 0)
    }

    private func label(_ title: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).desktopType(15, .medium)
            Text(detail).desktopType(13, color: DesktopStyle.dim)
        }.desktopStretch()
    }
}

/// A receipt is returned only after macOS accepts a reminder. Its token keeps
/// Undo from removing a later reschedule of the same item on this Mac.
package struct DesktopSnooze: Equatable, Sendable {
    let item: Item.ID
    let chat: Chat
    let request: String
    let token: String
    let due: Date

    package init(item: Item.ID, chat: Chat, request: String, token: String = UUID().uuidString, due: Date) {
        self.item = item
        self.chat = chat
        self.request = request
        self.token = token
        self.due = due
    }

    func matches(identifier: String, userInfo: [AnyHashable: Any]) -> Bool {
        request == identifier && userInfo["snooze"] as? String == token
    }
}

struct DesktopSnoozed: View {
    let layer: DesktopLayer
    let receipt: DesktopSnooze

    var body: some View {
        DesktopHeader(layer: layer, title: "Reminder set", back: false, compact: true, mark: "clock")
        HStack(spacing: 8) {
            let today = Calendar.current.isDateInToday(receipt.due)
            let time = receipt.due.formatted(date: today ? .omitted : .abbreviated, time: .shortened)
            let item = layer.notice(receipt.item, in: receipt.chat)
            let subject = item.flatMap { entry -> String? in
                guard case .reminder = entry.content, let title = entry.notice, !title.isEmpty else { return nil }
                return title.trimmingCharacters(in: CharacterSet(charactersIn: "."))
            }
            Text("\(subject ?? "I’ll remind you") \(today ? "at" : "on") \(time).")
                .desktopType(15, color: RosterColor.ink2).desktopStretch()
            if layer.busy { ProgressView().controlSize(.small) }
            DesktopButton("Undo", .secondary) { layer.undoReminder(receipt) }.disabled(layer.busy)
        }
        .frame(minHeight: 39).padding(.leading, 20).padding(.trailing, 15).padding(.bottom, 13)
    }
}
#endif
