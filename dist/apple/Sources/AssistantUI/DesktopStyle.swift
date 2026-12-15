#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

enum DesktopStyle {
    static let film = RosterColor.pair(0xfbfcff, 0x181a21, alpha: 223/255, darkAlpha: 237/255)
    static let wash = RosterColor.pair(0x151939, 0xf7f8ff, alpha: 13/255, darkAlpha: 20/255)
    static let line = RosterColor.pair(0x14151b, 0xffffff, alpha: 23/255, darkAlpha: 31/255)
    static let dim = RosterColor.pair(0x626574, 0xa2a5b4)
    static let lift = RosterColor.pair(0xffffff, 0xf4f7ff, alpha: 170/255, darkAlpha: 17/255)
    static let object = RosterColor.pair(0xffffff, 0x2b2d36, alpha: 242/255, darkAlpha: 230/255)
    static let caret = RosterColor.pair(0x2a3fd1, 0xa3b0ff)
    static let confirmed = RosterColor.pair(0x147a47, 0x62d193)
    static let openWindow = RosterColor.pair(0x18191d, 0xededf2)
    static let onPrimary = RosterColor.pair(0xffffff, 0x14151b)
    static let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)

    // Core Text already applies SF Pro's optical tracking. Subtract the font's
    // adjustment (2048 units/em) from the total spacing specified in points.
    static func type(_ size: CGFloat, _ weight: Font.Weight, tracking override: CGFloat? = nil) -> (height: CGFloat, tracking: CGFloat, spacing: CGFloat) {
        let height: CGFloat, tracking: CGFloat, automatic: CGFloat
        switch size {
        case 11: (height, tracking, automatic) = (14, 0, 12)
        case 12: (height, tracking, automatic) = (16, 0.05, 0)
        case 13: (height, tracking, automatic) = (18, weight == .regular ? -0.04 : -0.06, -12)
        case 14: (height, tracking, automatic) = (20, weight == .regular ? -0.10 : weight == .medium ? -0.12 : -0.13, -22)
        case 15: (height, tracking, automatic) = weight == .regular ? (22, -0.13, -32) : (21, -0.15, -32)
        case 16: (height, tracking, automatic) = weight == .regular ? (23, -0.20, -40) : (22, -0.21, -40)
        case 19: (height, tracking, automatic) = (25, -0.34, -48)
        case 21: (height, tracking, automatic) = (28, -0.35, -35)
        case 23: (height, tracking, automatic) = (30, -0.48, -9)
        default: (height, tracking, automatic) = (size + 6, 0, 0)
        }
        let spacing = override ?? tracking
        return (height, spacing - automatic * size / 2048, spacing)
    }
}

/// Auto-width labels in the desktop design occupy whole points. AppKit can
/// return half points on Retina, which compound across trailing button groups.
private struct DesktopLabelWidth: Layout {
    let natural: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let size = subviews[0].sizeThatFits(proposal)
        let proposed = min(proposal.width ?? natural, natural)
        return CGSize(width: max(ceil(size.width), proposed), height: size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, anchor: .topLeading, proposal: ProposedViewSize(bounds.size))
    }
}

// AppKit measures tracking after the final character too. Measure before
// pixel rounding and keep spacing only between letters, even on a 1× display.
struct DesktopLabel: View {
    let title: String
    let size: CGFloat
    let weight: Font.Weight
    let color: Color
    let tracking: CGFloat?

    init(_ title: String, _ size: CGFloat, _ weight: Font.Weight = .medium,
         color: Color = RosterColor.ink2, tracking: CGFloat? = nil) {
        self.title = title
        self.size = size
        self.weight = weight
        self.color = color
        self.tracking = tracking
    }

    var body: some View {
        let type = DesktopStyle.type(size, weight, tracking: tracking)
        let font = NSFont.systemFont(ofSize: size, weight: weight == .semibold ? .semibold : weight == .medium ? .medium : .regular)
        let width = (title as NSString).size(withAttributes: [.font: font, .kern: type.tracking]).width
        DesktopLabelWidth(natural: ceil(width - type.spacing)) {
            Text(title).desktopType(size, weight, color: color, tracking: tracking)
        }
    }
}

extension View {
    func desktopType(_ size: CGFloat = 15, _ weight: Font.Weight = .regular, color: Color = RosterColor.ink,
                     tracking: CGFloat? = nil) -> some View {
        let type = DesktopStyle.type(size, weight, tracking: tracking)
        return font(.system(size: size, weight: weight))
            .lineHeight(.exact(points: type.height))
            .tracking(type.tracking)
            .baselineOffset((13...16).contains(size) ? -1 : 0)
            .foregroundStyle(color)
    }

    func desktopStretch() -> some View {
        frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
    }
}

private struct DesktopMaterial: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .underWindowBackground
        view.blendingMode = .behindWindow
        view.state = .active
        view.isEmphasized = false
        return view
    }
    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
}

// AppKit draws the shadow outside a window. The desktop design also lets
// both shadows show through the translucent surface, under its fill.
private struct DesktopShadows: View {
    var body: some View {
        Canvas { context, size in
            let outline = DesktopStyle.shape.path(in: CGRect(origin: .zero, size: size))
            let color = Color(red: 0.025, green: 0.035, blue: 0.072)
            for (offset, blur, opacity) in [(12.0, 16.0, 0.21), (1.0, 1.0, 0.12)] {
                context.drawLayer { layer in
                    layer.addFilter(.shadow(color: color.opacity(opacity), radius: blur, y: offset, options: .shadowOnly))
                    layer.fill(outline, with: .color(.white))
                }
            }
        }
        .allowsHitTesting(false)
    }
}

struct DesktopSurface<Content: View>: View {
    @Environment(\.accessibilityReduceTransparency) private var solid
    @Environment(\.colorSchemeContrast) private var contrast
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(spacing: 0, content: content)
            .frame(maxWidth: .infinity)
            .padding(1)
            .background {
                if solid || contrast == .increased { RosterColor.ground }
                else {
                    DesktopMaterial()
                        .overlay { DesktopShadows() }
                        .overlay(DesktopStyle.film)
                }
            }
            .clipShape(DesktopStyle.shape)
            .overlay { DesktopStyle.shape.strokeBorder(contrast == .increased ? DesktopStyle.dim : DesktopStyle.line, lineWidth: 1) }
            .foregroundStyle(RosterColor.ink)
    }
}

struct DesktopLine: View {
    var inset: CGFloat = 20
    var body: some View { DesktopStyle.line.frame(height: 1).padding(.horizontal, inset).accessibilityHidden(true) }
}

struct DesktopPress: ButtonStyle {
    var radius: CGFloat = 8
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.isEnabled) private var enabled
    @State private var hovered = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .contentShape(RoundedRectangle(cornerRadius: radius))
            .background(DesktopStyle.wash.opacity(hovered || configuration.isPressed ? 1 : 0),
                        in: RoundedRectangle(cornerRadius: radius))
            .scaleEffect(configuration.isPressed && !reduceMotion ? 0.975 : 1)
            .opacity(enabled ? 1 : 0.52)
            .onHover { hovered = $0 }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.11), value: hovered)
            .animation(reduceMotion ? nil : .easeOut(duration: 0.09), value: configuration.isPressed)
    }
}

struct DesktopIcon: View {
    let name: String
    let size: CGFloat

    init(_ name: String, _ size: CGFloat = 18) { self.name = name; self.size = size }

    // Keep the original desktop vectors at native resolution in both appearances.
    private static let symbols: [String: NSImage] = {
        let urls = Bundle.module.urls(forResourcesWithExtension: "svg", subdirectory: "DesktopSymbols") ?? []
        return Dictionary(uniqueKeysWithValues: urls.map { url in
            (url.deletingPathExtension().lastPathComponent, NSImage(byReferencing: url))
        })
    }()

    var body: some View {
        if let symbol = Self.symbols[name] {
            Image(nsImage: symbol).renderingMode(.template).resizable()
                .frame(width: size, height: size).accessibilityHidden(true)
        } else if RosterSymbols.outlines["i-" + name] != nil {
            RosterIcon(name, size: size)
        } else {
            Image(systemName: name).font(.system(size: size * 0.9, weight: .regular))
                .frame(width: size, height: size).accessibilityHidden(true)
        }
    }
}

struct DesktopTool: View {
    let label: String
    let icon: String
    var side: CGFloat = 34
    var size: CGFloat = 18
    var tone: Tone = .quiet
    let action: () -> Void
    enum Tone { case quiet, muted, primary, secondary, external }

    var body: some View {
        Button(action: action) {
            DesktopIcon(icon, size)
                .foregroundStyle(tone == .secondary ? DesktopStyle.dim :
                                    tone == .primary ? DesktopStyle.onPrimary :
                                    icon == "tilo" || tone == .external ? RosterColor.ink : RosterColor.ink2)
                .opacity(tone == .external ? 0.66 : 1)
                .frame(width: side, height: side)
                .background(tone == .primary ? RosterColor.ink : tone == .muted ? DesktopStyle.wash : .clear, in: Circle())
        }
        .buttonStyle(DesktopPress(radius: tone == .external ? 7 : tone == .quiet || tone == .secondary ? 8 : side / 2))
        .accessibilityLabel(label)
        .help(label)
    }
}

struct DesktopButton: View {
    enum Style { case plain, secondary, primary }
    let title: String
    let style: Style
    let action: () -> Void

    init(_ title: String, _ style: Style = .plain, action: @escaping () -> Void) {
        self.title = title
        self.style = style
        self.action = action
    }

    var body: some View {
        Button(action: action) {
            DesktopLabel(title, 14, .semibold, color: style == .primary ? DesktopStyle.onPrimary :
                         style == .secondary ? RosterColor.ink : RosterColor.ink2)
                .lineLimit(1).padding(.horizontal, 14).frame(height: 34)
                .background(style == .primary ? RosterColor.ink : style == .secondary ? DesktopStyle.wash : .clear,
                            in: RoundedRectangle(cornerRadius: 9))
        }
        .buttonStyle(DesktopPress(radius: 9))
    }
}

struct DesktopHeader: View {
    let layer: DesktopLayer
    let title: String
    var back = true
    var expands = false
    var compact = false
    var mark = "tilo"

    var detail: LiveThing?

    var body: some View {
        HStack(spacing: compact || detail != nil ? 8 : 6) {
            if back { DesktopTool(label: "Back", icon: "cl", side: 30, size: 19, action: layer.back) }
            else if compact {
                DesktopIcon(mark, mark == "tilo" ? 24 : 18)
                    .foregroundStyle(mark == "circle-check" ? DesktopStyle.confirmed : RosterColor.ink)
            }
            else { DesktopIcon(mark, 32).frame(width: 36) }
            if let detail { DesktopIcon(DesktopApp.symbol(for: detail), 19) }
            Text(title).desktopType(compact ? 14 : 16, .semibold)
                .lineLimit(1).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            if layer.page == .notificationSettings { DesktopNotificationMenu(settings: layer.notifications) }
            if layer.page == .recent {
                DesktopTool(label: "New chat", icon: "pen") { layer.perform(.newChat) }
            }
            if let detail {
                Button { layer.openInWindow(detail) } label: {
                    Text("Open in Window")
                        .desktopType(13, .semibold, color: DesktopStyle.onPrimary, tracking: 0)
                        .lineLimit(1).frame(width: 104, alignment: .leading).frame(width: 130, height: 32)
                        .background(DesktopStyle.openWindow, in: RoundedRectangle(cornerRadius: 9))
                }
                .buttonStyle(DesktopPress(radius: 9)).disabled(layer.busy)
                .keyboardShortcut(.return, modifiers: .command)
                .help("Open this live view in a resizable window (⌘↩)")
            }
            if expands {
                DesktopTool(label: "Open Assistant", icon: "max", action: layer.expand)
                    .disabled(layer.capturing || layer.windowContext.pending || layer.busy)
            }
            DesktopTool(label: "Dismiss", icon: "x", side: 28, size: 16, tone: .muted, action: layer.dismiss)
        }
        .padding(.leading, compact ? 17 : detail != nil ? 10 : 12)
        .padding(.trailing, compact || detail != nil ? 15 : 14)
        .padding(.top, compact || detail != nil ? 3 : 4)
        .frame(height: compact ? 52 : 56)
    }
}

struct DesktopEmpty: View {
    let title: String
    let detail: String
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).desktopType(16, .semibold)
            Text(detail).desktopType(15, color: RosterColor.ink2).fixedSize(horizontal: false, vertical: true)
        }.desktopStretch().padding(.horizontal, 22).padding(.vertical, 18)
    }
}
#endif
