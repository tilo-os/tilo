#if os(macOS)
import AssistantCore
import AssistantDrawing
@testable import AssistantUI
import SwiftUI
import XCTest

/// The message field's formatting, as the system's text view is given it.
@MainActor
final class FieldStyleTests: XCTestCase {
    private func styled(_ text: String, caret: Int? = nil) -> NSTextStorage {
        let storage = NSTextStorage(string: text)
        FieldStyle.apply(to: storage, selection: caret.map { NSRange(location: $0, length: 0) }, scheme: .light)
        return storage
    }

    private func font(_ storage: NSTextStorage, at index: Int) throws -> NSFont {
        try XCTUnwrap(storage.attribute(.font, at: index, effectiveRange: nil) as? NSFont)
    }

    private func isBold(_ font: NSFont) -> Bool {
        NSFontManager.shared.traits(of: font).contains(.boldFontMask)
    }

    private func place(of words: String, in text: String) -> Int {
        (text as NSString).range(of: words).location
    }

    func testWhatTheDrawingTypesIsFormattedInPlaceAndEveryCharacterKept() throws {
        let typed = Drawing.typed
        let storage = styled(typed)
        XCTAssertEqual(storage.string, typed, "formatting changes how the words look, never the words")

        let word = place(of: "Tomorrow", in: typed)
        XCTAssertTrue(isBold(try font(storage, at: word)))
        XCTAssertEqual(try font(storage, at: word).pointSize, 14)
        XCTAssertFalse(isBold(try font(storage, at: 0)))
        XCTAssertFalse(isBold(try font(storage, at: place(of: "before", in: typed))))

        // The numbers start at the text margin. The words following them hang twenty points in.
        let entry = place(of: "1. pull", in: typed)
        let paragraph = try XCTUnwrap(storage.attribute(.paragraphStyle, at: entry, effectiveRange: nil) as? NSParagraphStyle)
        XCTAssertEqual(paragraph.firstLineHeadIndent, 0)
        XCTAssertEqual(paragraph.headIndent, 20)
        let face = try font(storage, at: entry)
        let signWidth = ("1. " as NSString).size(withAttributes: [.font: face]).width
        let after = storage.attribute(.kern, at: entry + 2, effectiveRange: nil) as? CGFloat ?? 0
        XCTAssertEqual(signWidth + after, paragraph.headIndent, accuracy: 0.1)

        // The backticks surround the padded code chip and remain ordinary visible text.
        let code = place(of: "billing#retry", in: typed)
        XCTAssertTrue(try font(storage, at: code).isFixedPitch)
        XCTAssertEqual(try font(storage, at: code).pointSize, 12)
        XCTAssertNotNil(storage.attribute(FieldStyle.ground, at: code, effectiveRange: nil))
        XCTAssertNil(storage.attribute(FieldStyle.ground, at: code - 1, effectiveRange: nil))
        XCTAssertNil(storage.attribute(FieldStyle.ground, at: code + "billing#retry".count, effectiveRange: nil))
        XCTAssertNil(storage.attribute(FieldStyle.ground, at: place(of: "is live", in: typed), effectiveRange: nil))
        XCTAssertNil(storage.attribute(FieldStyle.ground, at: place(of: "check", in: typed), effectiveRange: nil))
    }

    func testMarkdownSignsStayVisibleAndDimmedWhileTheCaretMoves() throws {
        let text = "**bold** and `code`"
        for caret: Int? in [nil, 4, text.utf16.count] {
            let storage = styled(text, caret: caret)
            for mark in [0, place(of: "`", in: text)] {
                XCTAssertEqual(try font(storage, at: mark).pointSize, 14)
                let color = try XCTUnwrap((storage.attribute(.foregroundColor, at: mark, effectiveRange: nil) as? NSColor)?
                    .usingColorSpace(.sRGB))
                XCTAssertEqual(color.redComponent, 0x62 / 255.0, accuracy: 0.005)
                XCTAssertEqual(color.greenComponent, 0x65 / 255.0, accuracy: 0.005)
                XCTAssertEqual(color.blueComponent, 0x74 / 255.0, accuracy: 0.005)
            }
        }
    }

    func testEmphasisHeadingsLinksAndStruckWords() throws {
        let text = "# Head\n*slanted* ~~gone~~ [site](https://tilo.sh) **_both_**"
        let storage = styled(text)
        XCTAssertEqual(try font(storage, at: place(of: "Head", in: text)).pointSize, 20)
        XCTAssertTrue(isBold(try font(storage, at: place(of: "Head", in: text))))
        let slanted = place(of: "slanted", in: text)
        let traits = NSFontManager.shared.traits(of: try font(storage, at: slanted))
        XCTAssertTrue(traits.contains(.italicFontMask) || storage.attribute(.obliqueness, at: slanted, effectiveRange: nil) != nil)
        XCTAssertNotNil(storage.attribute(.strikethroughStyle, at: place(of: "gone", in: text), effectiveRange: nil))
        let link = try XCTUnwrap((storage.attribute(.foregroundColor, at: place(of: "site", in: text), effectiveRange: nil) as? NSColor)?
            .usingColorSpace(.sRGB))
        XCTAssertEqual(link.blueComponent, 0xd1 / 255.0, accuracy: 0.005)
        XCTAssertTrue(isBold(try font(storage, at: place(of: "both", in: text))))
    }

    func testTheFieldIsAsTallAsItsLines() {
        let one = FieldStyle.height(of: styled("one"), width: 300, scheme: .light)
        XCTAssertEqual(one, 22, accuracy: 1, "one line of the drawing: 14-point text on a 22-point line")
        XCTAssertEqual(FieldStyle.height(of: styled(""), width: 300, scheme: .light), one, "an empty field is one line tall")
        XCTAssertEqual(FieldStyle.height(of: styled("one\ntwo\nthree"), width: 300, scheme: .light), 3 * one, accuracy: 1)
        let long = String(repeating: "words ", count: 40)
        XCTAssertGreaterThan(FieldStyle.height(of: styled(long), width: 300, scheme: .light), 2 * one)
    }

    func testBulletsAndWrapSelectionFormatting() throws {
        let text = "- **first** item\n* *second* `code` item", away = styled(text), secondLine = place(of: "* *second*", in: text), secondWord = place(of: "second", in: text)
        XCTAssertTrue(away.string == text && away.attribute(FieldStyle.bullet, at: 0, effectiveRange: nil) != nil && (away.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor) == .clear && away.attribute(FieldStyle.bullet, at: secondLine, effectiveRange: nil) != nil)
        XCTAssertTrue(try isBold(font(away, at: place(of: "first", in: text))) && font(away, at: place(of: "code", in: text)).isFixedPitch)
        XCTAssertTrue(NSFontManager.shared.traits(of: try font(away, at: secondWord)).contains(.italicFontMask) || away.attribute(.obliqueness, at: secondWord, effectiveRange: nil) != nil)
        let editing = styled(text, caret: 0)
        XCTAssertNil(editing.attribute(FieldStyle.bullet, at: 0, effectiveRange: nil))
        XCTAssertNotEqual(editing.attribute(.foregroundColor, at: 0, effectiveRange: nil) as? NSColor, .clear)
        XCTAssertNotNil(editing.attribute(FieldStyle.bullet, at: secondLine, effectiveRange: nil))

        let v = FieldTextView(frame: NSRect(x: 0, y: 0, width: 200, height: 40))
        v.string = "hello world"; v.setSelectedRange(NSRange(location: 6, length: 5))
        v.wrapSelection(with: "**"); XCTAssertTrue(v.string == "hello **world**" && v.selectedRange() == NSRange(location: 8, length: 5))
        v.wrapSelection(with: "*"); XCTAssertEqual(v.string, "hello ***world***")
        v.string = "check status"; v.setSelectedRange(NSRange(location: 6, length: 6))
        v.wrapSelection(with: "`"); XCTAssertEqual(v.string, "check `status`")
    }
}
#endif
