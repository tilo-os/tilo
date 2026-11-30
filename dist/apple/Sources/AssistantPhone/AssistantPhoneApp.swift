#if os(iOS)
import AssistantClosed
import AssistantCore
import AssistantUI
import SwiftUI
import UIKit
import UserNotifications

/// Tilo Assistant on the iPhone: the same views arranged for a phone, the system's
/// notifications with their answers, and live activities.
struct AssistantPhoneApp: App {
    @UIApplicationDelegateAdaptor(PhoneDelegate.self) private var delegate
    @Environment(\.scenePhase) private var phase
    @State private var model: AssistantModel
    @State private var teller: Teller
    @State private var activities: LiveActivities

    init() {
        Typeface.registerBundled()
        let model = AssistantModel(source: Source.make())
        // On a phone the Tasks panel is a sheet: it comes when asked for.
        model.showsPanelInMain = false
        // A sheet put away takes the live view it showed down from Tilo's page with it.
        model.stopsLive = { id in await Source.stopLive(id) }
        model.start()
        _model = State(initialValue: model)
        _teller = State(initialValue: Teller(model: model))
        _activities = State(initialValue: LiveActivities(model: model))
    }

    var body: some Scene {
        WindowGroup {
            rootView
                .onOpenURL { AppAddress.open($0, in: model) }
                .onContinueUserActivity(NSUserActivityTypeBrowsingWeb) { activity in
                    _ = AppAddress.continueActivity(activity, in: model)
                }
        }
    }

    private var rootView: some View {
        AssistantRoot(model: model, engine: Source.engine) { PhoneRoot() }
            .environment(\.liveThingView, { thing in
                let newest = model.liveThings(in: thing.chat).first?.id
                return Source.live(thing, autoBrings: newest == nil || newest == thing.id)
            })
            .environment(\.liveStageView, { thing in Source.liveStage(thing) })
            .task(id: model.person?.id) {
                delegate.source = model.source
                teller.looksAt = { chat in
                    UIApplication.shared.applicationState == .active && model.place == .chat(chat)
                }
                guard model.person != nil else { return }
                // Apple's service is asked for an address only in a build that has the push right.
                if await teller.ask(), Source.closed != nil { UIApplication.shared.registerForRemoteNotifications() }
            }
            .onChange(of: model.waiting) { teller.setBadge(model.waiting) }
            .onChange(of: model.tasks) { activities.bring() }
            .onChange(of: model.subAgents) { activities.bring() }
            .onChange(of: model.automations) { activities.bring() }
            .onChange(of: model.conversation(.main).items.count) { activities.bring() }
            .onChange(of: phase) {
                if phase == .active { activities.bring() }
                // A person who leaves to answer someone else comes back to the conversation
                // they were in: the page is still theirs, and is loaded again only where the
                // system took it away while they were gone.
                Source.standsInFront(phase == .active)
            }
    }
}

final class PhoneDelegate: NSObject, UIApplicationDelegate {
    var source: (any AssistantSource)?

    /// Apple's address for this phone goes to the person's host, which tells them while the app is closed.
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        guard let source, let closed = Source.closed else { return }
        let address = closed.address(for: .notices, token: deviceToken, bundleID: Bundle.main.bundleIdentifier ?? "")
        Task { await source.register(address) }
    }

    /// A person leaving the app to answer someone else, and coming back: what they were in is
    /// still theirs, and is loaded again only where the system took the page while they were away.
    func applicationDidBecomeActive(_ application: UIApplication) { Source.standsInFront(true) }

    func applicationDidEnterBackground(_ application: UIApplication) { Source.standsInFront(false) }

    /// A push that shows nothing: a thing the person was told of waits no more, and its notice is taken away.
    func application(_ application: UIApplication, didReceiveRemoteNotification userInfo: [AnyHashable: Any],
                     fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void) {
        guard let push = ClosedPush(userInfo), push.isGone else { return completionHandler(.noData) }
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [push.name])
        completionHandler(.newData)
    }
}
/// Where the program begins: asked with `--check` it says what it can tell of itself and
/// ends, with nothing on screen; otherwise it is the app.
@main
enum Entry {
    @MainActor
    static func main() {
        if AssistantCheck.isAsked {
            AssistantCheck.run(source: Source.name)
        }
        AssistantPhoneApp.main()
    }
}
#else
@main
enum NotThisPlatform {
    static func main() {
        print("AssistantPhone is the iPhone app. The Mac app is AssistantMac.")
    }
}
#endif
