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

struct DesktopNotificationSettings: View {
    let layer: DesktopLayer
    @State private var status: DesktopNotifications.Status?
    private var settings: DesktopNotifications { layer.notifications }

    var body: some View {
        DesktopHeader(layer: layer, title: "Notifications", compact: true)
        VStack(spacing: 0) {
            row(.decision, "Needs a decision", "A request or a choice to make")
            row(.brief, "Briefs and meetings", "A briefing before a call")
            row(.reminder, "Reminders", "Reminders you’ve set")
            row(.important, "Important updates", "Work Tilo flagged for you")
            row(.quiet, "Routine work", "Completed checks and sorted mail")
            Button(action: settings.openSystemSettings) {
                HStack(spacing: 8) {
                    label("When locked", "Names and message previews")
                    Text(status.map { $0.hidesWhenLocked ? "Hidden" : "Visible" } ?? "Mac settings")
                        .desktopType(13, .medium, color: RosterColor.ink2)
                    DesktopIcon("arrow-up-right", 13)
                }.padding(.horizontal, 9).frame(minHeight: 55).contentShape(Rectangle())
            }
            .buttonStyle(DesktopPress())
            .help("Change notification previews in System Settings")
        }
        .padding(.horizontal, 12)
        DesktopLine()
        VStack(alignment: .leading, spacing: 6) {
            Text(status?.allowsBanners == false
                 ? "Banners are off in macOS. You can still review updates in While you worked."
                 : "Applies while Tilo is running on this Mac. Focus and previews follow your Mac settings.")
                .desktopType(13, color: DesktopStyle.dim)
                .fixedSize(horizontal: false, vertical: true).desktopStretch()
            Button("Open System Settings…", action: settings.openSystemSettings)
                .buttonStyle(.plain).desktopType(13, .medium)
        }
        .padding(.horizontal, 21).padding(.vertical, 16)
        .task { status = await settings.status?() }
    }

    @ViewBuilder private func row(_ kind: Notice.Kind, _ title: String, _ detail: String) -> some View {
        let value = settings.delivery(for: kind)
        Button { settings.toggle(kind) } label: {
            HStack(spacing: 8) {
                label(title, detail)
                Text(value.rawValue).desktopType(13, .medium, color: RosterColor.ink2)
                    .padding(.horizontal, 10).frame(height: 27)
                    .background(DesktopStyle.wash, in: Capsule())
            }.padding(.horizontal, 9).frame(minHeight: 55).contentShape(Rectangle())
        }
        .buttonStyle(DesktopPress())
        .accessibilityLabel(title)
        .accessibilityValue(value.rawValue)
        .help(kind == .quiet ? "List quietly in Notification Center or keep only in Tilo" : "Switch between banners and quiet delivery")
        DesktopLine().padding(.horizontal, 9)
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
        DesktopHeader(layer: layer, title: "Reminder set", back: false, compact: true)
        HStack(spacing: 10) {
            let time = receipt.due.formatted(date: .omitted, time: .shortened)
            Text("I’ll remind you at \(time).").desktopType(15, color: RosterColor.ink2).desktopStretch()
            if layer.busy { ProgressView().controlSize(.small) }
            DesktopButton("Undo", .secondary) { layer.undoReminder(receipt) }.disabled(layer.busy)
        }
        .padding(.leading, 22).padding(.trailing, 16).padding(.bottom, 16)
    }
}
#endif
