#if os(macOS)
import AppKit
import AssistantMacContext
import SwiftUI

/// The same attachment stays visible while typing and while dictating.
struct DesktopWindowTile: View {
    let layer: DesktopLayer
    let image: WindowSnapshot

    var body: some View {
        ZStack(alignment: .trailing) {
            Button { layer.inspecting = true } label: {
                HStack(spacing: 12) {
                    if let picture = NSImage(data: image.png) {
                        Image(nsImage: picture).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
                            .frame(width: 86, height: 52).clipShape(RoundedRectangle(cornerRadius: 7))
                    }
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: image.title).desktopType(15, .medium).lineLimit(1)
                        Text(verbatim: layer.windowContext.caption(for: image.application))
                            .desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                    }.desktopStretch()
                    Text(layer.windowContext.mode == .image ? "Add context" : "Review")
                        .desktopType(13, .medium, color: RosterColor.ink2).fixedSize()
                        .padding(.horizontal, 10).frame(height: 28)
                        .background(DesktopStyle.lift, in: RoundedRectangle(cornerRadius: 7))
                }
                .padding(.leading, 8).padding(.trailing, 50)
                .frame(height: 68)
            }
            .buttonStyle(DesktopPress(radius: 12))
            .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 12))
            .accessibilityLabel("Review \(image.application) window and choose text to include")
            .accessibilityValue(layer.windowContext.caption(for: image.application))
            .help(layer.windowContext.caption(for: image.application))
            DesktopTool(label: "Remove window and text", icon: "x", side: 28, size: 15, tone: .muted) {
                layer.cancelCapture(clear: true)
                layer.focusRequest += 1
            }.padding(.trailing, 12)
        }
        .padding(.horizontal, 14).padding(.top, 14)
    }
}

struct DesktopWindowReview: View {
    let layer: DesktopLayer
    let image: WindowSnapshot
    private var context: DesktopWindowContext { layer.windowContext }
    @Environment(\.displayScale) private var scale
    @State private var expanded: CaptureWindow.ID?
    @State private var zoom: CGFloat? = 1
    @State private var viewport: CGSize = .zero
    @State private var detailsHeight: CGFloat = 110

    // Size the panel from the original once. Neither scrolling nor zooming
    // should change the outer frame or move the controls under the pointer.
    static func size(for picture: CGImage?, scale: CGFloat, maximum: CGSize) -> CGSize {
        let w = CGFloat(picture?.width ?? 0) / scale
        let h = CGFloat(picture?.height ?? 0) / scale
        return CGSize(width: min(maximum.width, max(800, ceil(w) + 26)),
                      height: min(maximum.height, max(550, ceil(h) + 118)))
    }

    private var magnification: CGFloat {
        if let zoom { return zoom }
        guard let picture = layer.reviewImage, viewport.width > 0, viewport.height > 0 else { return 1 }
        return min(8, viewport.width * scale / CGFloat(picture.width), viewport.height * scale / CGFloat(picture.height))
    }

    var body: some View {
        VStack(spacing: 0) {
            header
            if let picture = layer.reviewImage {
                DesktopPictureView(picture: picture, title: image.title, scale: scale, zoom: magnification) {
                    zoom = $0
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .onGeometryChange(for: CGSize.self) { $0.size } action: { viewport = $0 }
                .background(DesktopStyle.wash)
                .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                .padding(.horizontal, 12)
            } else {
                Text("Preview unavailable").desktopType(15, color: DesktopStyle.dim)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if layer.voice != .off {
                DesktopVoiceView(layer: layer).frame(maxWidth: 568)
            }
            controls
            if context.mode != .image {
                ScrollView {
                    details.padding(.bottom, 14)
                        .onGeometryChange(for: CGFloat.self) { $0.size.height.rounded(.up) } action: {
                            detailsHeight = $0
                        }
                }
                .scrollBounceBehavior(.basedOnSize)
                .frame(maxHeight: detailsHeight)
            }
        }
    }

    private var header: some View {
        let percent = Double(magnification).formatted(.percent.precision(.fractionLength(0)))
        return HStack(spacing: 6) {
            DesktopTool(label: "Back", icon: "cl", side: 30, action: layer.back)
            Text(verbatim: "\(image.application) window").desktopType(16, .semibold)
                .lineLimit(1).accessibilityAddTraits(.isHeader).layoutPriority(-1)
            if let picture = layer.reviewImage {
                ViewThatFits(in: .horizontal) {
                    Text(verbatim: "\(picture.width) × \(picture.height) px")
                        .desktopType(13, color: DesktopStyle.dim).fixedSize().padding(.leading, 4)
                    Color.clear.frame(width: 0, height: 1)
                }.layoutPriority(-2)
            }
            Spacer(minLength: 0)
            if layer.reviewImage != nil {
                HStack(spacing: 1) {
                    DesktopTool(label: "Zoom out", icon: "minus", side: 30, size: 15) {
                        zoom = max(0.05, magnification / 1.25)
                    }.disabled(magnification <= 0.05)
                    Button { zoom = 1 } label: {
                        Text(percent)
                            .monospacedDigit().desktopType(13, .medium).frame(width: 56, height: 30)
                    }
                    .buttonStyle(DesktopPress()).accessibilityLabel("Actual size")
                    .accessibilityValue(percent)
                    .help("Actual size (100%)")
                    DesktopTool(label: "Zoom in", icon: "plus", side: 30, size: 15) {
                        zoom = min(8, magnification * 1.25)
                    }.disabled(magnification >= 8)
                }
                .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 9))
                DesktopButton("Fit", zoom == nil ? .secondary : .plain) { zoom = nil }
                    .accessibilityLabel("Fit to window").help("Fit the whole screenshot")
            }
            DesktopButton("Done", .primary, action: layer.back).fixedSize()
        }
        .padding(.horizontal, 12).frame(height: 56)
    }

    private var scope: some View {
        Picker("Window context", selection: Binding(get: { context.mode }, set: {
            expanded = nil
            context.choose($0)
        })) {
            ForEach(DesktopWindowContext.Mode.allCases, id: \.self) { mode in
                Text(mode.title).tag(mode)
            }
        }.labelsHidden().controlSize(.large)
    }

    private var controls: some View {
        HStack(spacing: 12) {
            ViewThatFits(in: .horizontal) {
                scope.pickerStyle(.segmented).fixedSize()
                scope.pickerStyle(.menu).fixedSize()
            }
            ViewThatFits(in: .horizontal) {
                Text(context.mode == .image ? "Send just the screenshot." : context.summary)
                    .desktopType(13, color: DesktopStyle.dim).fixedSize()
                Color.clear.frame(width: 0, height: 1)
            }.layoutPriority(-1)
            Spacer(minLength: 0)
            DesktopButton("Remove") { layer.cancelCapture(clear: true); layer.focusRequest += 1 }.fixedSize()
        }
        .padding(.horizontal, 14).frame(height: 60)
    }

    private var details: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(explanation).desktopType(13, color: DesktopStyle.dim)
                .fixedSize(horizontal: false, vertical: true).desktopStretch()
            if context.needsAccess {
                HStack(spacing: 10) {
                    DesktopIcon("lock", 16)
                    Text("Allow Accessibility to read text.").desktopType(14, .medium).desktopStretch()
                    DesktopButton(context.requestedAccess ? "Open Settings…" : "Allow access…",
                                  .secondary, action: context.allow)
                }
                .padding(10).background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
            } else if context.mode != .image {
                if context.sources.isEmpty {
                    Text("No matching window. Capture again to include text.")
                        .desktopType(14, color: RosterColor.ink2)
                } else {
                    VStack(spacing: 0) {
                        ForEach(context.sources) { window in
                            if window.id != context.sources.first?.id { DesktopLine() }
                            row(window)
                        }
                    }.background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
                }
            }
        }.padding(.horizontal, 16)
    }

    private var explanation: String {
        if context.needsAccess { return "Only the screenshot will be sent. After granting access, capture the window again." }
        switch context.mode {
        case .image: return "Send just this screenshot, or choose which windows to read. Tilo remembers your choice."
        case .window: return "Include readable text from this window with the screenshot. Tilo remembers this choice."
        case .nearby: return "Only \(image.application) is pictured. Include text from up to three other visible windows on each capture."
        }
    }

    @ViewBuilder private func row(_ window: CaptureWindow) -> some View {
        let reading = context.readings[window.id]
        let included = !context.excluded.contains(window.id)
        let pending = context.reading.contains(window.id)
        let available = pending || reading?.context != nil || !included
        HStack(spacing: 10) {
            Toggle("Include text from \(window.application)", isOn: Binding(
                get: { included && available },
                set: { _ in
                    if expanded == window.id { expanded = nil }
                    context.toggle(window)
                }
            )).toggleStyle(.checkbox).labelsHidden().disabled(!available)
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: window.application).desktopType(14, .medium).lineLimit(1)
                Text(verbatim: caption(window, reading, included: included))
                    .desktopType(12, color: DesktopStyle.dim).lineLimit(1)
            }.desktopStretch()
            if pending { ProgressView().controlSize(.small).padding(.trailing, 6) }
            else if included, reading?.context != nil {
                DesktopButton(expanded == window.id ? "Hide text" : "Show text") {
                    expanded = expanded == window.id ? nil : window.id
                }
            }
        }
        .padding(.horizontal, 12).frame(height: 50)
        if included, let result = reading?.context, expanded == window.id {
            ScrollView {
                Text(verbatim: result.reference).font(.system(size: 12, design: .monospaced))
                    .foregroundStyle(RosterColor.ink2).textSelection(.enabled).desktopStretch().padding(10)
            }
            .frame(height: 128)
            .background(DesktopStyle.lift, in: RoundedRectangle(cornerRadius: 7))
            .padding(.horizontal, 9).padding(.bottom, 9)
        }
    }

    private func caption(_ window: CaptureWindow, _ reading: MacWindowReading?, included: Bool) -> String {
        if !included { return "Text excluded" }
        switch reading {
        case .ready(let result, let partial):
            let name = result.title.isEmpty ? (window.primary ? "Pictured window" : "Visible window") : result.title
            return partial ? "Partial text  ·  \(name)" : name
        case .protected: return "Protected window. No text included."
        case .permission: return "Accessibility is off."
        case .unavailable: return "Window changed or unavailable. No text included."
        case .empty: return "No readable text."
        case .timedOut: return "App didn’t respond. No text included."
        case nil: return "Reading window text…"
        }
    }
}
#endif
