#if os(macOS)
import AppKit
import SwiftUI

enum DesktopStyle {
    static let film = RosterColor.pair(0xfbfcff, 0x17181e, alpha: 0.87, darkAlpha: 0.93)
    static let wash = RosterColor.pair(0x151939, 0xf7f8ff, alpha: 0.05, darkAlpha: 0.08)
    static let line = RosterColor.pair(0x14151b, 0xffffff, alpha: 0.09, darkAlpha: 0.12)
    static let dim = RosterColor.pair(0x626574, 0xa2a5b4)
    static let lift = RosterColor.pair(0xffffff, 0xf4f7ff, alpha: 0.66, darkAlpha: 0.07)
    static let shape = RoundedRectangle(cornerRadius: 22, style: .continuous)
}

extension View {
    func desktopType(_ size: CGFloat = 15, _ weight: Font.Weight = .regular, color: Color = RosterColor.ink) -> some View {
        font(.system(size: size, weight: weight))
            .tracking(size >= 16 ? -0.21 : size >= 14 ? -0.13 : -0.06)
            .foregroundStyle(color)
    }

    func desktopStretch() -> some View {
        frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
    }
}

struct DesktopMaterial: NSViewRepresentable {
    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.material = .popover
        view.blendingMode = .behindWindow
        view.state = .active
        view.isEmphasized = false
        return view
    }
    func updateNSView(_ view: NSVisualEffectView, context: Context) {}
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
                else { DesktopMaterial().overlay(DesktopStyle.film) }
            }
            .clipShape(DesktopStyle.shape)
            .overlay { DesktopStyle.shape.strokeBorder(contrast == .increased ? DesktopStyle.dim : DesktopStyle.line, lineWidth: 1) }
            .foregroundStyle(RosterColor.ink)
    }
}

struct DesktopLine: View {
    var body: some View { DesktopStyle.line.frame(height: 1).accessibilityHidden(true) }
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

    var body: some View {
        if name == "tilo" || RosterSymbols.outlines["i-" + name] != nil {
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
    enum Tone { case quiet, muted, primary, secondary }

    var body: some View {
        Button(action: action) {
            DesktopIcon(icon, size)
                .foregroundStyle(tone == .secondary ? DesktopStyle.dim :
                                    tone == .primary ? RosterColor.ground : tone == .muted ? RosterColor.ink2 : RosterColor.ink)
                .frame(width: side, height: side)
                .background(tone == .primary ? RosterColor.ink : tone == .muted ? DesktopStyle.wash : .clear, in: Circle())
        }
        .buttonStyle(DesktopPress(radius: tone == .quiet || tone == .secondary ? 8 : side / 2))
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
            Text(title).desktopType(14, .semibold, color: style == .primary ? RosterColor.ground : RosterColor.ink2)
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

    var body: some View {
        HStack(spacing: 6) {
            if back { DesktopTool(label: "Back", icon: "cl", side: 30, action: layer.back) }
            else { DesktopIcon("tilo", compact ? 22 : 24).frame(width: 30) }
            Text(title).desktopType(compact ? 14 : 16, .semibold)
                .lineLimit(1).accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            if layer.page == .recent {
                DesktopTool(label: "New chat", icon: "pen", side: 34, size: 16) { layer.perform(.newChat) }
            }
            if expands {
                if case .detail(let thing) = layer.page {
                    DesktopTool(label: "Open in Window", icon: "max", side: 34, size: 16) { layer.openInWindow(thing) }
                } else {
                    DesktopTool(label: "Open Assistant", icon: "max", side: 34, size: 16, action: layer.expand)
                        .disabled(layer.capturing || layer.windowContext.pending || layer.busy)
                }
            }
            DesktopTool(label: "Dismiss", icon: "x", side: 28, size: 15, tone: .muted, action: layer.dismiss)
        }
        .padding(.leading, 12).padding(.trailing, 14).padding(.top, compact ? 2 : 4)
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
