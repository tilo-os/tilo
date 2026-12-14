#if os(macOS)
import AppKit
import AssistantMacContext
import SwiftUI

/// The same attachment stays visible while typing and while dictating.
struct DesktopWindowTile: View {
    let layer: DesktopLayer
    let image: WindowSnapshot

    var body: some View {
        HStack(spacing: 10) {
            Button { layer.inspecting = true } label: {
                HStack(spacing: 12) {
                    if let picture = NSImage(data: image.png) {
                        Image(nsImage: picture).resizable().aspectRatio(contentMode: .fill)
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
            }
            .buttonStyle(DesktopPress())
            .accessibilityLabel("Review \(image.application) window and choose text to include")
            .accessibilityValue(layer.windowContext.caption(for: image.application))
            .help(layer.windowContext.caption(for: image.application))
            DesktopTool(label: "Remove window and text", icon: "x", side: 28, size: 15, tone: .muted) {
                layer.cancelCapture(clear: true)
                layer.focusRequest += 1
            }
        }
        .padding(8).padding(.trailing, 4).frame(height: 68)
        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 12))
        .padding(.horizontal, 14).padding(.top, 14)
    }
}

struct DesktopWindowReview: View {
    let layer: DesktopLayer
    let image: WindowSnapshot
    private var context: DesktopWindowContext { layer.windowContext }
    @State private var enlarged = false
    @State private var expanded: CaptureWindow.ID?

    var body: some View {
        DesktopHeader(layer: layer, title: "\(image.application) window")
        VStack(alignment: .leading, spacing: 12) {
            if let picture = NSImage(data: image.png) {
                Button { enlarged.toggle() } label: {
                    Image(nsImage: picture).resizable().aspectRatio(contentMode: .fit)
                        .frame(maxWidth: .infinity, maxHeight: enlarged ? 350 : context.mode == .image ? 226 : 136)
                        .clipShape(RoundedRectangle(cornerRadius: 8))
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(enlarged ? "Shrink screenshot" : "Enlarge screenshot")
                .help(image.title)
            }
            VStack(alignment: .leading, spacing: 8) {
                Picker("Window context", selection: Binding(get: { context.mode }, set: {
                    expanded = nil
                    enlarged = false
                    context.choose($0)
                })) {
                    ForEach(DesktopWindowContext.Mode.allCases, id: \.self) { mode in
                        Text(mode.title).tag(mode)
                    }
                }
                .pickerStyle(.segmented).labelsHidden().controlSize(.large)
                Text(explanation).desktopType(13, color: DesktopStyle.dim)
                    .fixedSize(horizontal: false, vertical: true).desktopStretch()
            }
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
            HStack(spacing: 6) {
                DesktopButton("Remove") { layer.cancelCapture(clear: true); layer.focusRequest += 1 }
                Spacer(minLength: 0)
                if context.mode != .image {
                    Text(context.summary).desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                        .padding(.trailing, 6)
                }
                DesktopButton("Done", .primary, action: layer.back)
            }
        }
        .padding(.horizontal, 18).padding(.bottom, 16)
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
