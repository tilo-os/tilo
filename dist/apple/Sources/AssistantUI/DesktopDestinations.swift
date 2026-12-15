#if os(macOS)
import AppKit
import AssistantCore
import SwiftUI

struct DesktopShortcuts: View {
    @Bindable var layer: DesktopLayer

    var body: some View {
        DesktopHeader(layer: layer, title: "Tilo")
        VStack(spacing: 0) {
            ForEach([DesktopCommand.ask, .talk, .capture], id: \.self) { command in row(command) }
        }.padding(.horizontal, 13).padding(.bottom, 10)
        DesktopLine()
        VStack(spacing: 0) {
            ForEach([DesktopCommand.main, .newChat, .recent, .artifact, .live, .assistant], id: \.self) { command in row(command) }
        }.padding(.horizontal, 13).padding(.vertical, 7)
        DesktopLine()
        HStack(spacing: 10) {
            DesktopIcon("keyboard", 16)
            Toggle("Use letter shortcuts in all apps", isOn: Binding(get: { layer.openLetterKeys }, set: layer.adjustLetterKeys))
                .toggleStyle(.switch).controlSize(.small)
                .desktopType(13, color: RosterColor.ink2)
                .help("Option with C, N, H, L, J or A will open Tilo instead of typing a character.")
            Spacer(minLength: 4)
            DesktopTool(label: "While you worked", icon: "bell", size: 16) { layer.perform(.updates) }
        }.padding(.horizontal, 20).frame(height: 56)
    }

    private func row(_ command: DesktopCommand) -> some View {
        let taken = layer.unavailable.contains(command == .talk ? .ask : command)
        return Button { layer.perform(command) } label: {
            HStack(spacing: 12) {
                DesktopIcon(command.symbol).foregroundStyle(RosterColor.ink2)
                Text(command.title).desktopType(15, .medium).lineLimit(1)
                Spacer(minLength: 4)
                if let hint = command.hint(extraControl: layer.extraControl) {
                    DesktopLabel(taken ? "In use" : hint, 12, color: DesktopStyle.dim)
                        .padding(.horizontal, 6).frame(height: 22)
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 6))
                }
            }.padding(.horizontal, 10).frame(height: 43).contentShape(Rectangle())
        }.buttonStyle(DesktopPress())
    }
}

/// Spotlight can arrive before the first conversation. Only the waiting
/// surface follows that request. Leaving it cancels any future navigation.
struct DesktopLastArtifact: View {
    let layer: DesktopLayer
    @State private var opened = false

    var body: some View {
        let model = layer.model
        let latest = model.person == nil ? nil : layer.latestArtifact
        DesktopHeader(layer: layer, title: "Last artifact")
        VStack(alignment: .leading, spacing: 0) {
            if let latest {
                DesktopEmpty(title: latest.title, detail: latest.caption)
            } else if layer.offline {
                DesktopEmpty(title: "You’re offline", detail: "Reconnect to load recent work.")
            } else if model.session != nil && model.person == nil {
                DesktopEmpty(title: "Connect your workspace", detail: "Open Assistant to finish setting up this Mac.")
            } else if model.session == nil || !model.conversation(.main).isLoaded {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Looking for the latest artifact…").desktopType(15, color: RosterColor.ink2)
                }.padding(.horizontal, 22).frame(height: 62)
            } else {
                DesktopEmpty(title: "No artifacts yet", detail: "When Tilo shares a file or live view, you can reopen it here.")
            }
            HStack {
                DesktopButton("Ask Tilo") { layer.perform(.ask) }
                Spacer()
                if let latest {
                    DesktopButton("Open", .secondary) { layer.open(latest, remembering: false) }.disabled(layer.busy)
                } else if layer.offline {
                    DesktopButton("Try again", .secondary) { model.retryConnection() }
                } else if model.session != nil && model.person == nil {
                    DesktopButton("Open Assistant", .secondary, action: layer.expand)
                } else {
                    DesktopButton("Live views", .secondary) { layer.perform(.live) }
                }
            }.padding(.horizontal, 16).frame(height: 58)
        }
        .onChange(of: latest, initial: true) { _, artifact in
            guard let artifact, !opened, layer.showing, layer.page == .emptyArtifact, !layer.busy else { return }
            opened = true
            layer.open(artifact, remembering: false)
        }
    }
}

struct DesktopRecent: View {
    let layer: DesktopLayer

    var body: some View {
        DesktopHeader(layer: layer, title: "Recent chats")
        if let latest = layer.latestArtifact {
            DesktopArtifactCard(layer: layer, artifact: latest) { layer.open(latest) }
                .padding(.horizontal, 21).padding(.top, 5).padding(.bottom, 11)
        }
        let chats = layer.recent
        ScrollView {
            LazyVStack(spacing: 2) {
                ForEach(chats, id: \.self) { chat in
                    Button { layer.go(.conversation(chat)) } label: {
                        HStack(spacing: 12) {
                            DesktopIcon(chat == .main ? "tilo" : "message").foregroundStyle(RosterColor.ink2)
                            Text(layer.title(of: chat)).desktopType(15, .medium).lineLimit(1)
                            Spacer(minLength: 0)
                            if let date = layer.model.conversation(chat).items.last?.at {
                                Text(date, format: .dateTime.hour().minute()).desktopType(13, color: DesktopStyle.dim)
                            }
                        }.padding(.horizontal, 10).frame(height: 43).contentShape(Rectangle())
                    }.buttonStyle(DesktopPress())
                }
            }.padding(.horizontal, 15)
        }.frame(height: min(CGFloat(chats.count) * 45 - 2, 178)).padding(.bottom, 12)
        DesktopLine()
        HStack {
            DesktopButton("New chat", .secondary) { layer.perform(.newChat) }
            Spacer()
            Button(action: layer.expand) {
                HStack(spacing: 8) {
                    DesktopLabel("Open Assistant", 14)
                    DesktopIcon("arrow-up-right", 16).foregroundStyle(RosterColor.ink2)
                }.frame(height: 34)
            }.buttonStyle(DesktopPress())
        }.padding(.horizontal, 21).frame(height: 60)
    }
}

/// Use a real thumbnail produced by TiloLive, and only for a resource the current
/// conversation holds. An unrendered resource shows its app mark and title.
struct DesktopPreview: View {
    let layer: DesktopLayer
    let thing: LiveThing
    @State private var cached: NSImage?

    var body: some View {
        ZStack {
            if let cached {
                GeometryReader { proxy in
                    Image(nsImage: cached).resizable().aspectRatio(contentMode: .fill)
                        .frame(width: proxy.size.width, height: proxy.size.height, alignment: .top)
                }
            } else {
                DesktopIcon(DesktopApp.symbol(for: thing), 24).foregroundStyle(RosterColor.ink2)
                    .frame(maxWidth: .infinity, maxHeight: .infinity).background(DesktopStyle.wash)
            }
        }
        .clipped()
        .task(id: thing.id) {
            cached = nil
            let store = layer.model.snapshots.thumbnailStore
            let id = thing.id.value
            let data = await Task.detached(priority: .utility) { store.loadData(id: id) }.value
            guard !Task.isCancelled else { return }
            cached = data.flatMap(NSImage.init(data:))
        }
    }
}

struct DesktopLiveViews: View {
    let layer: DesktopLayer

    var body: some View {
        DesktopHeader(layer: layer, title: "Live views", expands: true)
        let views = layer.liveViews
        if !views.isEmpty {
            ScrollView(.horizontal) {
                LazyHStack(spacing: 10) {
                    ForEach(views, id: \.mountKey) { thing in
                        VStack(alignment: .leading, spacing: 0) {
                            Button { choose(thing) } label: {
                                DesktopPreview(layer: layer, thing: thing).frame(height: 91)
                            }
                            .buttonStyle(DesktopPress()).accessibilityLabel("Preview \(thing.called)")
                            HStack(spacing: 6) {
                                Button { choose(thing) } label: {
                                    HStack(spacing: 6) {
                                        DesktopIcon(DesktopApp.symbol(for: thing), 15).foregroundStyle(RosterColor.ink2)
                                        Text(thing.called).desktopType(13, .semibold).lineLimit(1)
                                    }.desktopStretch().frame(height: 28)
                                }.buttonStyle(DesktopPress())
                                OpenLiveWindowButton(layer: layer, thing: thing)
                            }.padding(.leading, 12).padding(.trailing, 4).frame(height: 40)
                        }
                        .frame(width: 186).padding([.top, .horizontal], 1)
                        .background(DesktopStyle.object)
                        .clipShape(RoundedRectangle(cornerRadius: 11))
                        .overlay { RoundedRectangle(cornerRadius: 11).strokeBorder(DesktopStyle.line) }
                    }
                }.padding(.horizontal, 20)
            }.frame(height: 132).padding(.top, 4).padding(.bottom, 12)
        }
        HStack(spacing: 10) {
            Text("All apps").desktopType(13, .semibold, color: DesktopStyle.dim)
            Spacer()
            DesktopLabel("Open in Window", 12, color: DesktopStyle.dim, tracking: 0)
                .lineHeight(.exact(points: 17))
            DesktopIcon("external-link", 13).opacity(0.68)
        }
        .help("Use the arrow or ⌘-click an app to open it in a window")
        .padding(.horizontal, 25).frame(height: 33)
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 2), count: 3), spacing: 0) {
            ForEach(DesktopApp.all) { app in
                appButton(app.name, symbol: app.symbol, thing: app.primary(in: layer.originatingChat))
            }
            appButton("Custom view", symbol: "layout-dashboard",
                      thing: views.first(where: { $0.reference.hasPrefix("view:") }))
        }.padding(.horizontal, 13).padding(.bottom, 15)
    }

    private func choose(_ thing: LiveThing) {
        layer.chooseLiveView(thing, inWindow: NSApp.currentEvent?.modifierFlags.contains(.command) == true)
    }

    private func appButton(_ name: String, symbol: String, thing: LiveThing?) -> some View {
        HStack(spacing: 0) {
            Button {
                if let thing { choose(thing) }
                else {
                    layer.go(.fresh)
                    if layer.text.isEmpty { layer.text = "Create a live view of " }
                }
            } label: {
                HStack(spacing: 10) {
                    DesktopIcon(symbol, 18).foregroundStyle(RosterColor.ink2)
                    Text(name).desktopType(14, .medium).lineLimit(1)
                    Spacer(minLength: 0)
                }.padding(.horizontal, 12).frame(height: 43).contentShape(Rectangle())
            }
            .buttonStyle(DesktopPress())
            .help(thing == nil ? "Create a custom view" : "Preview \(name)")
            if let thing { OpenLiveWindowButton(layer: layer, thing: thing) }
        }
        .padding(.trailing, 4)
    }
}

struct DesktopLiveDetail: View {
    let layer: DesktopLayer
    let thing: LiveThing
    let live: (@MainActor (LiveThing) -> AnyView)?
    let availableHeight: CGFloat

    var body: some View {
        let app = DesktopApp.match(thing)
        if let document = layer.document, let live {
            DesktopHeader(layer: layer, title: layer.model.withLiveTitle(thing).called, expands: true)
            let note = document == .note
            viewport(live, height: note ? 310 : 332, controls: note ? 149 : 119)
                .padding(.horizontal, note ? 18 : 20)
                .padding(.top, note ? 4 : 5).padding(.bottom, note ? 18 : 13)
            if note { DesktopLine() }
            documentActions(note: note)
        } else {
            DesktopHeader(layer: layer, title: app?.name ?? thing.appName ?? thing.called, expands: true, detail: thing)
            if let live {
                let height = app?.previewHeight ?? (thing.reference.hasPrefix("view:") ? 332 : 475)
                viewport(live, height: height, controls: 157)
                    .padding(.horizontal, 19).padding(.top, 5).padding(.bottom, 17)
            } else {
                DesktopEmpty(title: "Open in Assistant", detail: "Continue with this live view in the full window.")
            }
            DesktopArtifactActions(layer: layer)
            DesktopLine()
            ask
        }
    }

    private func viewport(_ live: @MainActor (LiveThing) -> AnyView, height: CGFloat, controls: CGFloat) -> some View {
        live(thing)
            .id(thing.mountKey)
            .frame(height: min(height, max(180, availableHeight - controls)))
            .background(DesktopStyle.object)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(DesktopStyle.line) }
    }

    @ViewBuilder private func documentActions(note: Bool) -> some View {
        let entry = layer.artifactEntry
        let single = entry?.item.offers.count == 1
        if !single { DesktopArtifactActions(layer: layer) }
        HStack(spacing: 10) {
            if note { openDocument(note: true); Spacer(minLength: 0) }
            if single, let entry, let offer = entry.item.offers.first {
                DesktopButton(offer.title, offer.isMain ? .primary : .plain) {
                    layer.take(offer, for: entry.item, in: entry.chat)
                }
                DesktopTool(label: "Ask about this", icon: "message", side: 28, size: 16) { layer.askAbout(thing) }
            } else {
                DesktopButton("Ask about this", .secondary) { layer.askAbout(thing) }
            }
            if !note { Spacer(minLength: 0); openDocument(note: false) }
        }
        .disabled(layer.busy)
        .padding(.horizontal, note ? 18 : 20).frame(minHeight: note ? 68 : 34)
        .padding(.bottom, note ? 0 : 9)
    }

    private func openDocument(note: Bool) -> some View {
        Button { layer.openInWindow(thing) } label: {
            HStack(spacing: 7) {
                DesktopIcon(note ? "square-pen" : "external-link", 17)
                Text(note ? "Open in Notes" : "Open in Window").desktopType(14, .semibold, color: RosterColor.ink2)
                    .lineLimit(1)
            }.foregroundStyle(RosterColor.ink2).padding(.horizontal, 5).frame(height: 34)
        }.buttonStyle(DesktopPress()).keyboardShortcut(.return, modifiers: .command)
        .help("Open this document in a resizable window (⌘↩)")
    }

    private var ask: some View {
        Button { layer.askAbout(thing) } label: {
            HStack(spacing: 11) {
                DesktopIcon("tilo", 26)
                Text("Ask about \(thing.called)…").desktopType(15, .medium, color: RosterColor.ink2).lineLimit(1)
                Spacer(minLength: 0)
                DesktopIcon("arrow-up-right", 17).foregroundStyle(RosterColor.ink2)
            }
            .frame(height: 52).contentShape(Rectangle())
        }
        .buttonStyle(DesktopPress()).padding(.horizontal, 20).frame(height: 76)
        .accessibilityLabel("Ask about this")
        .accessibilityValue(thing.called)
    }
}
#endif
