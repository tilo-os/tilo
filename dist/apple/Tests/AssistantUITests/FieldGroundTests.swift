#if os(macOS)
import AppKit
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// The message field's ground and its shadow, read off the window's own drawing dot by dot,
/// light and dark. Nothing is taken from a screen.
@MainActor
final class FieldGroundTests: XCTestCase {
    /// A dot of the picture: its red, green and blue as the picture holds them, each of 255.
    private func dot(_ picture: NSBitmapImageRep, _ x: CGFloat, _ y: CGFloat, _ dots: CGFloat) throws -> [Int] {
        let across = Int((x * dots).rounded(.down)), down = Int((y * dots).rounded(.down))
        let held = across >= 0 && down >= 0 && across < picture.pixelsWide && down < picture.pixelsHigh
        XCTAssertTrue(held, "no dot at \(x), \(y)")
        XCTAssertEqual(picture.bitsPerSample, 8)
        var parts = [Int](repeating: 0, count: max(picture.samplesPerPixel, 4))
        guard held else { return [0, 0, 0] }
        picture.getPixel(&parts, atX: across, y: down)
        return picture.bitmapFormat.contains(.alphaFirst) ? Array(parts[1...3]) : Array(parts[0...2])
    }

    func testTheFieldHasAFlatInteriorAndASoftShadowInBothThemes() async throws {
        for dark in [false, true] {
            let theme = dark ? "dark" : "light"
            let started = try await Started.app()
            defer { started.end() }
            started.window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            let drive = started.drive, field = try started.field()
            started.window.makeFirstResponder(nil)
            await drive.settle(500)
            let content = try XCTUnwrap(started.window.contentView)
            XCTAssertTrue(content.isFlipped, "the window's content is measured from its top")
            let scroll = try XCTUnwrap(field.enclosingScrollView)
            let seen = scroll.convert(scroll.bounds, to: content)
            XCTAssertEqual(seen.height, 22, accuracy: 1.5, "an empty field is one line tall")
            // The 48-point field has thirteen points above and below its 22-point line.
            let top = seen.minY + FieldStyle.rise - 13, foot = top + 48, middle = seen.midX
            let picture = try XCTUnwrap(content.bitmapImageRepForCachingDisplay(in: content.bounds))
            content.cacheDisplay(in: content.bounds, to: picture)
            let dots = CGFloat(picture.pixelsWide) / content.bounds.width
            // Sample the flat interior away from the editor text.
            let ground = try dot(picture, middle, top + 29, dots)
            func apart(_ one: [Int], _ other: [Int]) -> Int { zip(one, other).map { abs($0 - $1) }.max() ?? 0 }
            func darker(_ one: [Int], than other: [Int]) -> Int { zip(one, other).map { $1 - $0 }.max() ?? 0 }

            // Inside, the ground is flat from under its top line to over its foot's line: no line casts a shadow onto it.
            var band = 0, where_ = CGFloat(0)
            for y in Array(stride(from: top + 2, through: top + 12, by: 0.5)) + Array(stride(from: foot - 12, through: foot - 1.5, by: 0.5)) {
                let off = apart(try dot(picture, middle, y, dots), ground)
                if off > band { (band, where_) = (off, y - top) }
            }
            XCTAssertLessThanOrEqual(band, 1, "\(theme): a band lies on the field's ground inside its line, \(where_) points under the field's top, \(band) of 255 off the ground's colour")

            // Compare the soft shadow just outside the border with the ground below the controls.
            let shadow = try dot(picture, middle, foot + 2, dots)
            let distant = try dot(picture, middle, foot + 22, dots)
            let shade = darker(shadow, than: distant)
            XCTAssertGreaterThan(shade, 0, "the unfocused field casts a visible shadow in both themes")
            XCTAssertLessThan(shade, 24, "the shadow falls off without a hard dark band")
        }
    }
}
#endif
