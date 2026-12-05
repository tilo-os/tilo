#if os(macOS)
import AppKit
import SwiftUI

/// Keep the fractional glyph advance of a short UI label across a row of adjacent controls.
/// SwiftUI normally rounds each Text's intrinsic width before laying out the next control.
struct RosterLabel: View {
    let title: String
    let size: CGFloat
    let weight: Int
    let tabular: Bool

    init(_ title: String, size: CGFloat, weight: Int = 400, tabular: Bool = false) {
        self.title = title
        self.size = size
        self.weight = weight
        self.tabular = tabular
    }

    var body: some View {
        let base = NSFont.roster(size: size, weight: weight)
        let font = tabular ? numbered(base) : base
        let advance = (title as NSString).size(withAttributes: [.font: font]).width
        let label = Text(title).font(Font(font))
        ViewThatFits(in: .horizontal) {
            label.fixedSize().frame(width: advance, alignment: .leading)
            label.fixedSize(horizontal: false, vertical: true)
        }
    }

    private func numbered(_ base: NSFont) -> NSFont {
        let features = [[NSFontDescriptor.FeatureKey.typeIdentifier: kNumberSpacingType,
                         .selectorIdentifier: kMonospacedNumbersSelector]]
        return NSFont(descriptor: base.fontDescriptor.addingAttributes([.featureSettings: features]), size: size) ?? base
    }
}
#endif
