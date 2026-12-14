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
        }.padding(.horizontal, 12).padding(.bottom, 10)
        DesktopLine()
        VStack(spacing: 0) {
            ForEach([DesktopCommand.main, .newChat, .recent, .artifact, .live, .assistant], id: \.self) { command in row(command) }
        }.padding(.horizontal, 12).padding(.vertical, 7)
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
                DesktopIcon(command.symbol).frame(width: 20)
                Text(command.title).desktopType(15, .medium).lineLimit(1)
                Spacer(minLength: 4)
                if let hint = command.hint(extraControl: layer.extraControl) {
                    Text(taken ? "In use" : hint)
                        .desktopType(12, .medium, color: RosterColor.ink2)
                        .padding(.horizontal, 7).frame(height: 22)
                        .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 5))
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
            Button { layer.open(latest) } label: {
                HStack(spacing: 12) {
                    if case .live(let thing) = latest {
                        DesktopPreview(layer: layer, thing: thing).frame(width: 86, height: 52)
                    } else { DesktopIcon("file", 24).frame(width: 50, height: 52) }
                    VStack(alignment: .leading, spacing: 4) {
                        Text(latest.title).desktopType(16, .semibold).lineLimit(1)
                        Text(latest.caption).desktopType(13, color: DesktopStyle.dim).lineLimit(1)
                    }.desktopStretch()
                    DesktopIcon("arrow-up-right", 16)
                }.padding(9).frame(minHeight: 92).background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 12))
            }.buttonStyle(DesktopPress(radius: 12)).padding(.horizontal, 15).padding(.bottom, 2)
        }
        let chats = layer.recent
        ScrollView {
            LazyVStack(spacing: 2) {
                ForEach(chats, id: \.self) { chat in
                    Button { layer.go(.conversation(chat)) } label: {
                        HStack(spacing: 13) {
                            DesktopIcon(chat == .main ? "tilo" : "bubble.left", 18)
                            Text(layer.title(of: chat)).desktopType(15, .medium).lineLimit(1)
                            Spacer(minLength: 0)
                            if let date = layer.model.conversation(chat).items.last?.at {
                                Text(date, format: .dateTime.hour().minute()).desktopType(13, color: DesktopStyle.dim)
                            }
                        }.padding(.horizontal, 12).frame(height: 43).contentShape(Rectangle())
                    }.buttonStyle(DesktopPress())
                }
            }.padding(.horizontal, 15)
        }.frame(height: min(CGFloat(chats.count) * 45 - 2, 178)).padding(.bottom, 12)
        DesktopLine()
        HStack {
            DesktopButton("New chat") { layer.perform(.newChat) }
            Spacer()
            DesktopButton("Open Assistant", .secondary, action: layer.expand)
        }.padding(.horizontal, 16).frame(height: 60)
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
            DesktopStyle.lift
            if let cached {
                GeometryReader { proxy in
                    Image(nsImage: cached).resizable().aspectRatio(contentMode: .fill)
                        .frame(width: proxy.size.width, height: proxy.size.height, alignment: .top)
                }
            } else {
                let app = DesktopApp.all.first { thing.reference.hasPrefix("record:\($0.id):") }
                DesktopIcon(app?.symbol ?? "file", 24).foregroundStyle(RosterColor.ink2)
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 8))
        .overlay { RoundedRectangle(cornerRadius: 8).strokeBorder(DesktopStyle.line) }
        .task(id: thing.id) {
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
                LazyHStack(spacing: 12) {
                    ForEach(views, id: \.mountKey) { thing in
                        VStack(alignment: .leading, spacing: 2) {
                            Button { choose(thing) } label: {
                                DesktopPreview(layer: layer, thing: thing).frame(height: 88)
                            }
                            .buttonStyle(DesktopPress()).accessibilityLabel("Preview \(thing.called)")
                            HStack(spacing: 4) {
                                Button { choose(thing) } label: {
                                    HStack(spacing: 6) {
                                        DesktopIcon("file", 14)
                                        Text(thing.called).desktopType(13, .medium).lineLimit(1)
                                    }.desktopStretch().frame(height: 28)
                                }.buttonStyle(DesktopPress())
                                OpenLiveWindowButton(layer: layer, thing: thing)
                            }.padding(.leading, 4)
                        }.frame(width: 174).padding(7)
                            .background(DesktopStyle.wash, in: RoundedRectangle(cornerRadius: 11))
                    }
                }.padding(.horizontal, 18)
            }.frame(height: 148)
        }
        HStack(spacing: 8) {
            Text("All apps").desktopType(13, .medium, color: DesktopStyle.dim)
            Spacer()
            Text("⌘-click to open in a window").desktopType(12, color: DesktopStyle.dim)
        }
        .padding(.horizontal, 24).frame(height: 34)
        LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: 3), spacing: 4) {
            ForEach(DesktopApp.all) { app in
                appButton(app.name, symbol: app.symbol, thing: app.primary(in: layer.originatingChat))
            }
            appButton("Custom view", symbol: "square.dashed",
                      thing: views.first(where: { $0.reference.hasPrefix("view:") }))
        }.padding(.horizontal, 15).padding(.bottom, 18)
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
                }.padding(.leading, 10).frame(height: 39).contentShape(Rectangle())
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
        DesktopHeader(layer: layer, title: thing.called, expands: true)
        if let live {
            live(thing)
                .id(thing.mountKey)
                .frame(height: min(475, max(180, availableHeight - 185)))
                .background(RosterColor.ground)
                .clipShape(RoundedRectangle(cornerRadius: 12))
                .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(DesktopStyle.line) }
                .padding(.horizontal, 16)
        } else {
            DesktopEmpty(title: "Open in Assistant", detail: "Continue with this live view in the full window.")
        }
        DesktopArtifactActions(layer: layer)
        HStack {
            DesktopButton("Ask about this") { layer.askAbout(thing) }
            Spacer(minLength: 0)
            DesktopButton("Open in Assistant", action: layer.expand)
            DesktopButton("Open in Window", .primary) { layer.openInWindow(thing) }
                .keyboardShortcut(.return, modifiers: .command)
                .help("Open this live view in a resizable window (⌘↩)")
        }.padding(.horizontal, 16).frame(height: 60)
    }
}
#endif
