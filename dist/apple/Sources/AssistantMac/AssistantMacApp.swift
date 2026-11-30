#if os(macOS)
import AssistantCore
import AssistantUI

/// Where the program begins: asked with `--check` it says what it can tell of itself and
/// ends, with nothing on screen; asked with `--drive` it is driven with no window; otherwise
/// it is the app, `MacApp`, over the source `Source` names. The app's window, its menus and
/// its menu-bar item are in `AssistantUI`, where a check can hold them.
@main
enum Entry {
    @MainActor
    static func main() {
        if AssistantCheck.isAsked {
            AssistantCheck.run(source: Source.name)
        }
        if AssistantDrive.isAsked {
            AssistantDrive.run()
        }
        let ref = AppRef()
        let app = MacApp(
            source: Source.make(),
            engine: Source.engine,
            live: { thing in
                let newest = ref.app?.model.liveThings(in: thing.chat).first?.id
                return Source.live(thing, autoBrings: newest == nil || newest == thing.id, onShowLive: {
                    // When the Split Studio stage is already open on macOS, clicking "Show live"
                    // or "Try again" on a chat card opens that thing in the stage rather than
                    // stealing the shared web view away from the stage.
                    guard let model = ref.app?.model, model.stagedLive != nil else { return false }
                    model.show(thing)
                    return true
                })
            },
            liveStage: { Source.liveStage($0) },
            liveStageGroup: { Source.liveStageGroup($0) }
        )
        ref.app = app
        app.running()
    }
}

@MainActor
private final class AppRef {
    var app: MacApp?
}

extension MacApp {
    /// Be the app, with the live views a stage puts away taken down from Tilo's page with it.
    @MainActor
    func running() -> Never {
        model.stopsLive = { id in await Source.stopLive(id) }
        return run()
    }
}
#else
@main
enum NotThisPlatform {
    static func main() {
        print("AssistantMac is the Mac app. The iPhone app is AssistantPhone.")
    }
}
#endif
