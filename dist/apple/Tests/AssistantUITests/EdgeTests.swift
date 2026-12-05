#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// A held view's own drawing, sampled in CSS sRGB coordinates from its top left.
@MainActor
struct RosterPicture {
    private let pixels: NSBitmapImageRep
    private let scale: CGFloat

    init(_ view: NSView, named name: String) throws {
        let captured = try XCTUnwrap(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: captured)
        // colorAt returns a generic RGB NSColor even when the bitmap carries a display profile.
        // Convert the bitmap itself before reading its component values.
        pixels = try XCTUnwrap(captured.converting(to: .sRGB, renderingIntent: .relativeColorimetric))
        scale = CGFloat(pixels.pixelsWide) / view.bounds.width
        if let folder = ProcessInfo.processInfo.environment["TILO_SHOTS_DIR"] {
            let directory = URL(fileURLWithPath: folder)
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let png = try XCTUnwrap(pixels.representation(using: .png, properties: [:]))
            try png.write(to: directory.appendingPathComponent("\(name).png"))
        }
    }

    func colour(_ x: CGFloat, _ y: CGFloat) throws -> [Int] {
        let pixel = try XCTUnwrap(pixels.colorAt(x: Int(x * scale), y: Int(y * scale)))
        return [pixel.redComponent, pixel.greenComponent, pixel.blueComponent].map { Int(($0 * 255).rounded()) }
    }
}

@MainActor
final class EdgeTests: XCTestCase {
    private static let size = CGSize(width: 429, height: 320)
    // The Roster transcript has a 28 pt gutter, a 10 pt top gradient and 10 pt bottom padding.
    private static let gutter: CGFloat = 28
    private static let fade: CGFloat = 10
    private static let paddingBelow: CGFloat = 10

    private func far(_ one: [Int], _ other: [Int]) -> Int {
        zip(one, other).map { abs($0 - $1) }.max()!
    }

    /// Scroll a reply taller than the window to its end, so the top gradient falls across the bubble.
    private func drawn(_ scheme: ColorScheme) async throws -> RosterPicture {
        let size = Self.size
        var content = Drawing.content()
        let lines = (1...40).map { "Line \($0) of a reply that is far longer than the window is high." }
        content.main = [Item(id: "long", at: Drawing.now, .message(Message(.assistant, lines.joined(separator: "\n\n"))))]
        content.tasks = []
        let model = AssistantModel(source: MemorySource(content, now: { Drawing.now }), snapshots: cacheOfTheCheck())
        await model.prime()
        let view = AssistantRoot(model: model) {
            ConversationView(chat: .main).background(RosterColor.ground)
        }
        .environment(\.colorScheme, scheme)
        .frame(width: size.width, height: size.height)
        let hosting = NSHostingView(rootView: view)
        hosting.frame = CGRect(origin: .zero, size: size)
        let window = HeldWindow.make(hosting.frame, [.borderless])
        let look = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
        window.appearance = look
        hosting.appearance = look
        window.contentView = hosting
        defer {
            window.contentView = nil
            window.close()
        }
        await Drive(window).settle(400)
        return try RosterPicture(hosting, named: "conversation-ends-\(scheme == .dark ? "dark" : "light")")
    }

    func testAPieceThatScrollsOutUnderTheBarIsNotCutFlat() async throws {
        for scheme in [ColorScheme.dark, .light] {
            let picture = try await drawn(scheme)
            let x = Self.gutter + 6, middle = Self.size.height / 2
            let ground = try picture.colour(6, middle), bubble = try picture.colour(x, middle)
            let whole = far(bubble, ground)
            XCTAssertGreaterThanOrEqual(whole, 8, "\(scheme): the bubble \(bubble) should stand out from the ground \(ground)")
            XCTAssertLessThanOrEqual(far(try picture.colour(Self.gutter - 1, middle), ground), 1)
            XCTAssertLessThanOrEqual(far(try picture.colour(Self.gutter + 1, middle), bubble), 1)

            let end = try picture.colour(x, 0.25)
            XCTAssertLessThanOrEqual(far(end, ground), 2, "\(scheme): the clipped edge should fade into the ground")
            let half = try picture.colour(x, Self.fade / 2)
            XCTAssertGreaterThan(far(half, ground), whole / 4, "\(scheme): the middle of the gradient still shows the bubble")
            XCTAssertGreaterThan(far(half, bubble), whole / 4, "\(scheme): the ground shows through the middle of the gradient")
            XCTAssertLessThanOrEqual(far(try picture.colour(x, Self.fade), bubble), 1, "\(scheme): below the gradient the bubble has its full colour")
        }
    }

    func testAtRestTheLastPieceKeepsItsColourToItsFoot() async throws {
        for scheme in [ColorScheme.dark, .light] {
            let picture = try await drawn(scheme)
            let middle = Self.size.height / 2
            let ground = try picture.colour(6, middle), bubble = try picture.colour(Self.gutter + 6, middle)
            XCTAssertGreaterThanOrEqual(far(bubble, ground), 8)
            let foot = Self.size.height - Self.paddingBelow
            // Sample the flat foot between the corners, below the text.
            XCTAssertLessThanOrEqual(far(try picture.colour(120, foot - 1), bubble), 1, "\(scheme): the last piece keeps its fill to its foot")
            XCTAssertLessThanOrEqual(far(try picture.colour(120, foot + 0.5), ground), 1, "\(scheme): the ten points under the last piece are clear")
        }
    }
}
#endif
