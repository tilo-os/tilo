#if os(macOS)
import AppKit
import AssistantCore
import Quartz
import SwiftUI

struct DesktopResources: View {
    let layer: DesktopLayer
    let item: Item
    let chat: Chat

    var body: some View {
        if layer.nearMenu && !(item.live.isEmpty && item.attachments.isEmpty) {
            rows.padding(.top, 3)
        } else {
            rows
        }
    }

    @ViewBuilder private var rows: some View {
        ForEach(item.live) { thing in
            let current = layer.model.withLiveTitle(thing)
            DesktopRow(icon: "file", title: current.called, detail: current.appName ?? "Live view",
                       minimumHeight: layer.nearMenu ? 64 : 52) {
                layer.go(.detail(current))
            }
        }
        ForEach(item.attachments) { file in
            let pending = item.id.value.hasPrefix(AssistantModel.Sent.prefix)
            DesktopRow(icon: "paperclip", title: file.name, detail: pending ? "" : "Quick Look",
                       minimumHeight: layer.nearMenu ? 64 : 52) {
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
