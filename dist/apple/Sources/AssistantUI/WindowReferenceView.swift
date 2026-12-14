import AssistantCore
import SwiftUI

/// Window data is always verbatim. It cannot supply Markdown links, inline
/// actions, formatting or an instruction in the person's voice.
struct WindowReferenceView: View {
    let reference: String
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Button { expanded.toggle() } label: {
                Label(expanded ? "Hide window context" : "Show window context",
                      systemImage: expanded ? "chevron.down" : "chevron.right")
                    .font(.system(size: 12, weight: .medium)).foregroundStyle(.secondary)
                    .padding(.vertical, 4).contentShape(Rectangle())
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
}

#if os(macOS)
/// The full composer and the desktop panel can both revisit a transferred draft.
/// Keep its included text discoverable and removable until it is actually sent.
struct WindowDraftReview: View {
    @Binding var draft: Draft
    @State private var expanded = false

    var body: some View {
        let files = draft.files.filter { !$0.windowContext.isEmpty }
        let count = files.reduce(0) { $0 + $1.windowContext.count }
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
        if count > 0 {
            VStack(alignment: .leading, spacing: 6) {
                Button { expanded.toggle() } label: {
                    HStack(spacing: 6) {
                        DesktopIcon(expanded ? "chevron.down" : "chevron.right", 12)
                        Text(count == 1 ? "Text from 1 window" : "Text from \(count) windows")
                            .desktopType(13, .medium, color: RosterColor.ink2)
                    }.padding(.horizontal, 6).frame(height: 24)
                }
                .buttonStyle(DesktopPress())
                if expanded {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 10) {
                            ForEach(files) { file in
                                ForEach(Array(file.windowContext.enumerated()), id: \.offset) { index, window in
                                    VStack(alignment: .leading, spacing: 4) {
                                        HStack {
                                            Text(verbatim: window.heading).desktopType(13, .medium).desktopStretch()
                                            DesktopTool(label: "Remove text from \(window.application)", icon: "x",
                                                        side: 24, size: 13) {
                                                guard let i = draft.files.firstIndex(where: { $0.id == file.id }),
                                                      draft.files[i].windowContext == file.windowContext else { return }
                                                draft.files[i].windowContext.remove(at: index)
                                            }
                                        }
                                        Text(verbatim: window.outline).font(.system(size: 12, design: .monospaced))
                                            .textSelection(.enabled).desktopStretch()
                                    }
                                }
                            }
                        }.padding(10)
                    }
                    .frame(height: 154)
                    .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 8))
                }
            }
        }
    }
}
#endif
