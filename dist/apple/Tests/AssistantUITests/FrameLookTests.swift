#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

@MainActor
final class FrameLookTests: XCTestCase {
    private static let size = CGSize(width: 1440, height: 560)

    private final class Seen {
        var scheme: ColorScheme?
    }

    /// The engine reads the macOS look to implement the workspace's "follow system" setting.
    private struct EnginePlace: View {
        let seen: Seen
        @Environment(\.colorScheme) private var scheme

        var body: some View {
            let _ = (seen.scheme = scheme)
            Color.clear
        }
    }

    private struct Held {
        let window: HeldWindow
        let hosting: NSHostingView<AnyView>
        let source: MemorySource
        let seen: Seen
    }

    /// The production frame, with a reply tall enough to cross the middle of the transcript.
    private func stand(system: ColorScheme, look: Look?) async -> Held {
        let size = Self.size
        var content = Drawing.content()
        let lines = (1...40).map { "Line \($0) of a reply that is far longer than the window is high." }
        content.main = [Item(id: "long", at: Drawing.now, .message(Message(.assistant, lines.joined(separator: "\n\n"))))]
        content.tasks = []
        content.look = look
        let source = MemorySource(content, now: { Drawing.now })
        let model = AssistantModel(source: source, snapshots: cacheOfTheCheck())
        await model.prime()
        model.start()
        let seen = Seen()
        let view = AssistantRoot(model: model, engine: AnyView(EnginePlace(seen: seen))) { MacWindow() }
            .environment(\.colorScheme, system)
            .frame(width: size.width, height: size.height)
        let hosting = NSHostingView(rootView: AnyView(view))
        hosting.frame = CGRect(origin: .zero, size: size)
        let window = HeldWindow.make(hosting.frame, [.borderless])
        let appearance = NSAppearance(named: system == .dark ? .darkAqua : .aqua)
        window.appearance = appearance
        hosting.appearance = appearance
        window.contentView = hosting
        return Held(window: window, hosting: hosting, source: source, seen: seen)
    }

    private func close(_ held: Held) {
        held.window.contentView = nil
        held.window.close()
    }

    /// Compare flat fills to the Roster stylesheet's sRGB values. Allow one level for colour conversion.
    private func check(_ held: Held, frame: ColorScheme, system: ColorScheme, kept name: String,
                       file: StaticString = #filePath, line: UInt = #line) async throws {
        // The first layout starts the transition. Draw again when the colours have settled.
        let drive = Drive(held.window)
        await drive.settle(400)
        await drive.settle(400)
        let picture = try RosterPicture(held.hosting, named: "frame-look-\(name)")
        let y = Self.size.height / 2
        func checkFill(_ name: String, _ x: CGFloat, light: [Int], dark: [Int]) throws {
            let expected = frame == .dark ? dark : light
            let actual = try picture.colour(x, y)
            XCTAssertTrue(zip(actual, expected).allSatisfy { abs($0 - $1) <= 1 },
                          "\(frame) frame on \(system) macOS: \(name) is \(actual), expected \(expected)", file: file, line: line)
        }
        // At this window size the rail is 300 points wide and the transcript gutter is 28 points.
        try checkFill("sidebar", 4, light: [244, 245, 248], dark: [17, 18, 22])
        try checkFill("conversation ground", 306, light: [255, 255, 255], dark: [24, 25, 30])
        try checkFill("assistant bubble", 334, light: [240, 241, 245], dark: [36, 38, 45])
        XCTAssertEqual(held.seen.scheme, system, "the engine should still see macOS in a \(frame) frame", file: file, line: line)
    }

    func testTheFrameDrawsInTheLookItsPersonsTiloHasWhateverTheSystemsIs() async throws {
        for system in [ColorScheme.light, .dark] {
            let opposite: Look = system == .light ? .dark : .light
            let inherited = await stand(system: system, look: nil)
            defer { close(inherited) }
            try await check(inherited, frame: system, system: system, kept: "system-\(system)")
            let overridden = await stand(system: system, look: opposite)
            defer { close(overridden) }
            try await check(overridden, frame: opposite == .light ? .light : .dark, system: system, kept: "tilo-\(opposite)-system-\(system)")
        }
    }

    /// Changing and clearing the workspace look recolours the same window while its engine keeps the system look.
    func testTheFrameFollowsTheLookAsItChanges() async throws {
        let held = await stand(system: .light, look: nil)
        defer { close(held) }
        try await check(held, frame: .light, system: .light, kept: "follows-1-nothing-said")
        held.source.set(look: .dark)
        try await check(held, frame: .dark, system: .light, kept: "follows-2-tilo-went-dark")
        held.source.set(look: .light)
        try await check(held, frame: .light, system: .light, kept: "follows-3-tilo-went-light")
        held.source.set(look: .dark)
        try await check(held, frame: .dark, system: .light, kept: "follows-4-tilo-went-dark-again")
        held.source.set(look: nil)
        try await check(held, frame: .light, system: .light, kept: "follows-5-nothing-said-again")
    }
}
#endif
