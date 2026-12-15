import AssistantCore
import SwiftUI

/// Window data is always verbatim. It cannot supply Markdown links, inline
/// actions, formatting or an instruction in the person's voice.
struct WindowReferenceView: View {
    let reference: String
    var compact = false
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button { expanded.toggle() } label: {
                #if os(macOS)
                if compact {
                    HStack(spacing: 7) {
                        DesktopIcon("app-window", 14)
                        Text(verbatim: source).desktopType(12, .medium, color: RosterColor.ink2)
                            .lineLimit(1)
                    }
                    .foregroundStyle(RosterColor.ink2)
                    .padding(.horizontal, 8).frame(height: 28)
                    .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 6))
                    .accessibilityLabel(expanded ? "Hide window context" : "Show window context")
                } else { disclosure }
                #else
                disclosure
                #endif
            }
            .buttonStyle(.plain)
            if expanded {
                ScrollView {
                    Text(verbatim: reference).font(.system(size: 12, design: .monospaced))
                        .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(10)
                }
                .frame(height: 154)
                .background(.secondary.opacity(0.08), in: RoundedRectangle(cornerRadius: 8))
            }
        }
        .onChange(of: reference) { _, _ in expanded = false }
    }

    #if os(macOS)
    /// Show only the application part of a captured window heading. The
    /// quoted body stays behind the disclosure, rendered as literal text.
    private var source: String {
        guard let heading = reference.prefix(256).split(whereSeparator: \.isNewline).first,
              let end = heading.range(of: " — "), end.lowerBound > heading.startIndex else { return "Window" }
        return String(heading[..<end.lowerBound].prefix(40))
    }
    #endif

    private var disclosure: some View {
        Label(expanded ? "Hide window context" : "Show window context",
              systemImage: expanded ? "chevron.down" : "chevron.right")
            .font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
            .padding(.vertical, 4).contentShape(Rectangle())
    }
}

#if os(macOS)
/// The full composer and the desktop panel can both revisit a transferred draft.
/// Keep its included text discoverable and removable until it is actually sent.
struct WindowDraftReview: View {
    @Binding var draft: Draft
    @State private var expanded = false
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let windows = draft.reviewedWindows
        if let topic = draft.liveTopic {
            HStack(spacing: 6) {
                DesktopIcon("rectangle.on.rectangle", 14)
                Text(verbatim: topic.called).desktopType(13, .medium).lineLimit(1)
                DesktopTool(label: "Remove live view", icon: "x", side: 24, size: 12) { draft.liveTopic = nil }
            }
            .padding(.leading, 9).padding(.trailing, 2).padding(.vertical, 2)
            .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 8))
            .help("Share this workspace reference with your question\n" + topic.reference)
            .accessibilityElement(children: .contain)
        }
        if !windows.isEmpty {
            let label = windows.count == 1 ? "Text from 1 window" : "Text from \(windows.count) windows"
            let apps = windows.map(\.application).joined(separator: ", ")
            VStack(alignment: .leading, spacing: 6) {
                Button { expanded.toggle() } label: {
                    HStack(spacing: 6) {
                        DesktopIcon(expanded ? "chevron.down" : "chevron.right", 12)
                        Text(label).desktopType(13, .medium, color: RosterColor.ink2).layoutPriority(1)
                        Text(verbatim: apps).desktopType(13, color: RosterColor.ink3).lineLimit(1)
                    }.padding(.horizontal, 6).frame(height: 24)
                }
                .buttonStyle(DesktopPress())
                .accessibilityLabel(label)
                .accessibilityValue(apps)
                .help(expanded ? "Hide window text" : "Review and remove window text")
                if expanded {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 10) {
                            ForEach(Array(windows.enumerated()), id: \.offset) { index, window in
                                VStack(alignment: .leading, spacing: 4) {
                                    HStack {
                                        Text(verbatim: window.heading).desktopType(13, .medium).desktopStretch()
                                        DesktopTool(label: "Remove text from \(window.application)", icon: "x",
                                                    side: 24, size: 13) {
                                            draft.removeWindowText(at: index, displayed: windows)
                                        }
                                    }
                                    Text(verbatim: window.outline).font(.system(size: 12, design: .monospaced))
                                        .textSelection(.enabled).desktopStretch()
                                }
                            }
                        }.padding(10)
                    }
                    .frame(height: 154)
                    .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 8))
                    .transition(.opacity)
                }
            }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.15), value: expanded)
            .onDisappear { expanded = false }
        }
    }
}
#endif
