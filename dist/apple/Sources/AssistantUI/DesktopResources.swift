#if os(macOS)
import AppKit
import AssistantCore
import Quartz
import SwiftUI

struct DesktopArtifactCard: View {
    let layer: DesktopLayer
    let artifact: DesktopLayer.Artifact
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 13) {
                Group {
                    if case .live(let thing) = artifact {
                        DesktopPreview(layer: layer, thing: thing)
                    } else {
                        DesktopIcon(artifact.symbol, 24).foregroundStyle(RosterColor.ink2)
                            .frame(maxWidth: .infinity, maxHeight: .infinity).background(DesktopStyle.wash)
                    }
                }.frame(width: 84, height: 60).clipShape(RoundedRectangle(cornerRadius: 7))
                VStack(alignment: .leading, spacing: 3) {
                    Text(artifact.title).desktopType(16, .semibold).lineLimit(1)
                    Text(artifact.caption).desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                }.desktopStretch()
                DesktopIcon("cr").foregroundStyle(RosterColor.ink2)
            }
            .padding(.leading, 10).padding(.trailing, 15).frame(height: 78)
            .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 13))
            .overlay { RoundedRectangle(cornerRadius: 13).strokeBorder(DesktopStyle.line) }
        }
        .buttonStyle(DesktopPress(radius: 13))
    }
}

/// A calendar share may include a time or date on a separate line of its
/// label. Keep the current resource as the target even when its label changes.
struct DesktopCalendarRows: View {
    let layer: DesktopLayer
    let events: [LiveThing]
    var review = false

    var body: some View {
        VStack(spacing: 0) {
            ForEach(events) { thing in
                let current = layer.model.withLiveTitle(thing)
                if thing.id != events.first?.id { DesktopLine(inset: 0) }
                Button { layer.go(.detail(current)) } label: {
                    HStack(spacing: review ? 14 : 12) {
                        DesktopIcon("calendar", review ? 18 : 16).foregroundStyle(RosterColor.ink2)
                        let label = current.title.split(maxSplits: 1, whereSeparator: \.isNewline)
                        if label.count == 2 {
                            DesktopLabel(Markdown.plainTitle(String(label[0])), review ? 15 : 14, color: RosterColor.ink)
                                .lineLimit(2)
                            if review { Spacer(minLength: 0) }
                            DesktopLabel(Markdown.plainTitle(String(label[1])), 14, .regular).lineLimit(2)
                        } else {
                            Text(current.called).desktopType(review ? 15 : 14, .medium).lineLimit(2)
                        }
                        if !review {
                            Spacer(minLength: 0)
                            DesktopIcon("cr", 15).foregroundStyle(DesktopStyle.dim)
                        }
                    }
                    .frame(maxWidth: .infinity, minHeight: review ? 58 : 45, alignment: .leading)
                    .contentShape(Rectangle())
                }.buttonStyle(DesktopPress())
            }
        }
        .padding(.horizontal, review ? 15 : 14).padding(.vertical, review ? 0 : 3)
        .background(DesktopStyle.object, in: RoundedRectangle(cornerRadius: 12))
    }
}

extension Item {
    var desktopSymbol: String? {
        live.first.map(DesktopApp.symbol(for:)) ?? attachments.first?.desktopSymbol
    }

    var calendarOnly: Bool {
        !live.isEmpty && live.allSatisfy { DesktopApp.match($0)?.package == "calendar" }
    }
}

struct DesktopResources: View {
    let layer: DesktopLayer
    let item: Item
    let chat: Chat

    var body: some View {
        if layer.nearMenu && !(item.live.isEmpty && item.attachments.isEmpty) {
            rows.padding(.top, 6)
        } else {
            rows
        }
    }

    @ViewBuilder private var rows: some View {
        if !layer.nearMenu && item.calendarOnly {
            DesktopCalendarRows(layer: layer, events: item.live)
        } else {
            ForEach(item.live) { thing in
                let current = layer.model.withLiveTitle(thing)
                if !layer.nearMenu, case .draft = DesktopReview(item) {
                    DesktopArtifactCard(layer: layer, artifact: .live(current)) { layer.go(.item(item.id, chat)) }
                } else if layer.nearMenu {
                    DesktopRow(icon: DesktopApp.symbol(for: current), title: current.called,
                               detail: current.appName ?? "Live view", minimumHeight: 58) {
                        layer.go(.detail(current))
                    }
                } else {
                    DesktopArtifactCard(layer: layer, artifact: .live(current)) { layer.go(.detail(current)) }
                }
            }
        }
        ForEach(item.attachments) { file in
            let pending = item.id.value.hasPrefix(AssistantModel.Sent.prefix)
            DesktopRow(icon: file.desktopSymbol, title: file.name, detail: pending ? "" : "Quick Look",
                       minimumHeight: layer.nearMenu ? 58 : 52) {
                layer.openFile(file, in: chat)
            }.disabled(pending || layer.busy)
        }
    }
}

struct DesktopArtifactActions: View {
    let layer: DesktopLayer

    var body: some View {
        if let entry = layer.artifactEntry, !entry.item.offers.isEmpty {
            VStack(spacing: 4) {
                ForEach(entry.item.offers) { offer in
                    DesktopRow(icon: "arrow-up-right", title: offer.title, detail: offer.by ?? "",
                               minimumHeight: 40) {
                        layer.take(offer, for: entry.item, in: entry.chat)
                    }
                }
            }
            .disabled(layer.busy).padding(.horizontal, 16).padding(.top, 10)
        }
    }
}

/// Keep Quick Look in the panel. Opening a separate preview panel would resign
/// the key window and remove the view that owns the preview.
struct DesktopFilePreview: View {
    let layer: DesktopLayer
    let file: Attachment
    let url: URL
    let chat: Chat
    let availableHeight: CGFloat

    var body: some View {
        DesktopHeader(layer: layer, title: file.name)
        LocalPreview(url: url)
            .id(url)
            .frame(height: min(475, max(180, availableHeight - 185)))
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .padding(.horizontal, 16)
        DesktopArtifactActions(layer: layer)
        HStack {
            DesktopButton("Back to chat") { layer.go(.conversation(chat)) }
            Spacer()
            DesktopButton("Show in Finder", .secondary) {
                NSWorkspace.shared.activateFileViewerSelecting([url])
                layer.dismiss()
            }
        }.padding(.horizontal, 16).frame(height: 60)
    }

    private struct LocalPreview: NSViewRepresentable {
        let url: URL
        func makeNSView(context: Context) -> NSView {
            guard let view = QLPreviewView(frame: .zero, style: .normal) else {
                return NSTextField(labelWithString: String(localized: "Preview unavailable"))
            }
            view.shouldCloseWithWindow = false
            view.autostarts = false
            view.previewItem = url as NSURL
            return view
        }
        func updateNSView(_ view: NSView, context: Context) {}
        static func dismantleNSView(_ view: NSView, coordinator: ()) {
            (view as? QLPreviewView)?.close()
        }
    }
}
#endif
