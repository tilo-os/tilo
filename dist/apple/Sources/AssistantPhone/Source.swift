import AssistantClosed
import AssistantCore
import AssistantTilo
import Foundation
import ShellCore
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// Where the app's views get everything from. This is the one place that names an
/// implementation of `AssistantSource`: Tilo itself, with the app as a device of its person
/// (`TiloSource`).
///
/// The site is the build's (`TiloSite` in its `Info.plist`), or what `-TiloSite <origin>` named
/// once on the command line. Until a device is paired the app stands at the way in.
@MainActor
enum Source {
    /// The key of the store the device's key is kept in: named once, the same at every launch.
    static let storeKey = "TiloLiveStore"
    /// The key of one conversation to hold as the main chat, for a site whose Chat keeps no
    /// agents yet. Without it the main chat is the person's conversation with their assistant.
    static let mainChatKey = "TiloMainChat"

    /// What this device is called where its person lets it in and lists their devices.
    static var deviceName: String {
        #if canImport(UIKit)
        "Tilo Assistant on \(UIDevice.current.name)"
        #else
        "Tilo Assistant"
        #endif
    }

    /// What this build says of being told while the app is closed. Nil in a build without the
    /// push right, which asks Apple's service for nothing and keeps no key.
    static let closed = ClosedBuild(info: Bundle.main.infoDictionary)

    static let tilo: TiloSource = {
        ShellSettings.keepArguments()
        let defaults = UserDefaults.standard
        let settings = (try? ShellSettings.load().get()) ?? (try! ShellSettings(site: ShellSettings.productionSite))
        let store = defaults.string(forKey: storeKey).flatMap(UUID.init(uuidString:)) ?? {
            let made = UUID()
            defaults.set(made.uuidString, forKey: storeKey)
            return made
        }()
        let chat = defaults.string(forKey: mainChatKey).flatMap { $0.isEmpty ? nil : $0 }
        // Without one the app finds its person's assistant by itself, and makes it where they keep none.
        let mainChat: TiloSource.MainChat = chat.map { .conversation(id: $0, name: $0) } ?? .assistant
        return TiloSource(settings: settings, store: store, mainChat: mainChat, deviceName: deviceName, closedKeys: closed?.keys)
    }()

    static func make() -> any AssistantSource { tilo }

    /// What the source is called, for the app's own check: said without making one.
    static let name = String(describing: TiloSource.self)

    /// What stands in the window for the source to do its work, though it shows nothing.
    static var engine: AnyView { tilo.engineRest }

    /// The system's word of the app coming back into the front, or leaving it: the page the
    /// person was in is theirs again where the system took it while they were away.
    static func standsInFront(_ now: Bool) { tilo.standsInFront(now) }

    /// What takes a live view down from Tilo's page when nothing shows it any more: a stage put
    /// away, or come to show another thing.
    static func stopLive(_ id: LiveThing.ID) async { await tilo.stage.close(id.value) }

    /// The view of a live Tilo thing in a message.
    static func live(_ thing: LiveThing, autoBrings: Bool = true, onShowLive: (@MainActor () -> Bool)? = nil) -> AnyView {
        tilo.liveView(thing, autoBrings: autoBrings, onShowLive: onShowLive)
    }

    /// The full-size interactive view of a live Tilo thing in a full-screen sheet.
    static func liveStage(_ thing: LiveThing) -> AnyView { tilo.liveView(thing, size: .working) }
}
