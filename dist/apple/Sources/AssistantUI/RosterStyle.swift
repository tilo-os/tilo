#if os(macOS)
import AppKit
import SwiftUI

extension Measure {
    /// The transcript, connection notice and message field share one horizontal inset.
    static let rosterConversationGutter: CGFloat = 28
}

extension NSFont {
    /// Use the CSS weight on the system font's variable axis. AppKit's medium and semibold
    /// select 510 and 590. The system descriptor also supplies size-dependent optical sizing.
    static func roster(size: CGFloat, weight: Int = 400) -> NSFont {
        let system = NSFont.systemFont(ofSize: size)
        let weightAxis = 0x7767_6874 // OpenType 'wght'
        let variation = NSFontDescriptor.AttributeName(rawValue: kCTFontVariationAttribute as String)
        let descriptor = system.fontDescriptor.addingAttributes([variation: [weightAxis: weight]])
        return NSFont(descriptor: descriptor, size: size) ?? system
    }
}

extension Font {
    static func roster(size: CGFloat, weight: Int = 400) -> Font {
        Font(NSFont.roster(size: size, weight: weight))
    }
}

/// sRGB values from the roster's light and dark style sheets.
enum RosterColor {
    private static func pair(_ light: UInt32, _ dark: UInt32, alpha: CGFloat = 1, darkAlpha: CGFloat = 1) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            let rgb = isDark ? dark : light
            return NSColor(srgbRed: CGFloat((rgb >> 16) & 255) / 255,
                           green: CGFloat((rgb >> 8) & 255) / 255,
                           blue: CGFloat(rgb & 255) / 255,
                           alpha: isDark ? darkAlpha : alpha)
        })
    }

    static let backdrop = pair(0xd5d7df, 0x070709)
    static let winEdge = pair(0x14151b, 0xffffff, alpha: 0.18, darkAlpha: 0.14)
    static let ground = pair(0xffffff, 0x18191e)
    static let sidebar = pair(0xf4f5f8, 0x111216)
    static let panel = pair(0xffffff, 0x18191e)
    static let hairline = pair(0xe8e9ee, 0x27282f)
    static let border = pair(0xd7d9e1, 0x363842)
    static let bubble = pair(0xf0f1f5, 0x24262d)
    static let bubbleHover = pair(0xe8e9ef, 0x2b2d36)
    static let tile = pair(0xe8e9ef, 0x2a2c35)
    static let select = pair(0xe2e4eb, 0x2a2c36)
    static let hover = pair(0xebecf1, 0x1d1e24)
    static let ink = pair(0x14151b, 0xededf2)
    static let ink2 = pair(0x444753, 0xb9bbc7)
    static let ink3 = pair(0x626574, 0x9698a7)
    static let main = pair(0x14151b, 0xdcdde6)
    static let mainInk = pair(0xffffff, 0x14151b)
    static let tip = pair(0x1b1c23, 0x3a3c48)
    static let tipInk = pair(0xffffff, 0xf3f3f7)
    static let me = pair(0x1d2142, 0x353d9c)
    static let meInk = pair(0xffffff, 0xf5f6ff)
    static let accent = pair(0x2a3fd1, 0x93a1ff)
    static let accentSolid = pair(0x2a3fd1, 0x5565ee)
    static let accentOn = pair(0xffffff, 0xffffff)
    static let accentTint = pair(0xe9ecfc, 0x23284e)
    static let live = pair(0x147a47, 0x62d193)
    static let liveTint = pair(0xe1f3e8, 0x163121)
    static let liveWash = pair(0x147a47, 0x62d193, alpha: 0.13, darkAlpha: 0.16)
    static let liveOn = pair(0xffffff, 0x0b1a11)
    static let warn = pair(0x8f5400, 0xe6b65c)
    static let warnTint = pair(0xfbefd6, 0x32280f)
    static let neg = pair(0xb93229, 0xff8d83)
    static let btn = pair(0x14151b, 0xededf2)
    static let btnInk = pair(0xffffff, 0x14151b)
    static let card = pair(0xffffff, 0x1d1e24)
    static let field = pair(0xffffff, 0x121317)
    static let paper = pair(0xffffff, 0x202128)
    static let canvas = pair(0xeef0f4, 0x121317)
    static let term = pair(0x15161c, 0x0d0e11)
    static let termInk = pair(0xd7d9e4, 0xd7d9e4)
    static let termDim = pair(0x8d90a0, 0x858898)
    static let hatch = pair(0x14151b, 0xffffff, alpha: 0.05, darkAlpha: 0.055)
    static let cursor = pair(0x14151b, 0x14151b)
    static let cursorEdge = pair(0xffffff, 0xffffff)
    static let termOk = pair(0x62d193, 0x62d193)
    static let tlR = pair(0xff5f57, 0xff5f57)
    static let tlY = pair(0xfebc2e, 0xfebc2e)
    static let tlG = pair(0x28c840, 0x28c840)
    static let tlEdge = pair(0x000000, 0x000000, alpha: 0.14, darkAlpha: 0.3)
}

/// The blur and spread are the CSS box-shadow values, in points.
enum RosterShadow {
    case s, m, field, page, window

    fileprivate struct Layer {
        var y: CGFloat
        var blur: CGFloat
        var spread: CGFloat
        var opacity: Double

        init(_ y: CGFloat, _ blur: CGFloat, _ spread: CGFloat, _ opacity: Double) {
            self.y = y
            self.blur = blur
            self.spread = spread
            self.opacity = opacity
        }
    }

    fileprivate func layers(dark: Bool) -> [Layer] {
        switch self {
        case .s:
            [Layer(1, 2, 0, dark ? 0.4 : 0.06)]
        case .m:
            dark ? [Layer(6, 18, -6, 0.7), Layer(1, 2, 0, 0.4)]
                 : [Layer(4, 14, -4, 0.14), Layer(1, 2, 0, 0.06)]
        case .field:
            dark ? [Layer(2, 12, -2, 0.5)]
                 : [Layer(2, 10, -2, 0.10), Layer(1, 2, 0, 0.04)]
        case .page:
            [Layer(3, dark ? 12 : 10, -3, dark ? 0.6 : 0.12)]
        case .window:
            [Layer(36, 80, -24, dark ? 0.8 : 0.38), Layer(10, 24, -10, dark ? 0.6 : 0.22)]
        }
    }
}

private struct RosterShadowModifier: ViewModifier {
    @Environment(\.colorScheme) private var scheme
    let shadow: RosterShadow
    let radius: CGFloat

    func body(content: Content) -> some View {
        let layers = shadow.layers(dark: scheme == .dark)
        // Allow three Gaussian standard deviations around each layer before rasterizing.
        let margin = layers.map { $0.blur * 1.5 + max(0, $0.y + $0.spread) }.max() ?? 0
        let ink: Color = scheme == .dark ? .black : Color(.sRGB, red: 20/255, green: 22/255, blue: 40/255)
        content.background {
            ZStack {
                ForEach(layers.indices.reversed(), id: \.self) { i in
                    let layer = layers[i]
                    RoundedRectangle(cornerRadius: max(0, radius + layer.spread), style: .circular)
                        .fill(ink.opacity(layer.opacity))
                        .padding(-layer.spread)
                        .blur(radius: layer.blur / 2)
                        .offset(y: layer.y)
                }
            }
            // AppKit's offscreen window drawing otherwise omits SwiftUI's blur filter.
            .padding(margin)
            .drawingGroup()
            .padding(-margin)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
        }
    }
}

extension View {
    func rosterShadow(_ shadow: RosterShadow, cornerRadius: CGFloat) -> some View {
        modifier(RosterShadowModifier(shadow: shadow, radius: cornerRadius))
    }
}
#endif
