import AssistantCore
import Foundation

extension AssistantModel {
    public var openLiveTabs: [LiveThing] {
        get { openTabStore.map(withLiveTitle) }
        set {
            var seen: Set<String> = []
            openTabStore = newValue.filter { seen.insert($0.mountKey).inserted }
            let valid = Set(openTabStore.map(\.mountKey)); activePaneKeys.removeAll { !valid.contains($0) }
        }
    }

    public var stagePanes: [LiveThing] {
        get { activePaneKeys.compactMap { k in openTabStore.first { $0.mountKey == k }.map(withLiveTitle) } }
        set {
            var seen: Set<String> = [], keys: [String] = []
            for pane in newValue where seen.insert(pane.mountKey).inserted {
                upsertOpenTab(pane, preserveID: false); keys.append(pane.mountKey); if keys.count >= Self.maxStagePanes { break }
            }
            activePaneKeys = keys
        }
    }

    public var stagedLive: LiveThing? { get { stagePanes.first } set { setStagedLive(newValue) } }

    private func upsertOpenTab(_ thing: LiveThing, preserveID: Bool = true) {
        if let i = openTabStore.firstIndex(where: { $0.mountKey == thing.mountKey }) {
            var updated = preserveID ? openTabStore[i] : thing
            if preserveID {
                updated.title = thing.title
                updated.theirsToEnd = thing.theirsToEnd
                updated.preview = thing.preview
                updated.appName = thing.appName
            }
            if openTabStore[i] != updated { openTabStore[i] = updated }
        } else { openTabStore.append(thing) }
    }

    #if os(macOS)
    /// Reuse the regular list of open resources without moving the main window
    /// or replacing the panes a person was working in there.
    func openedOnDesktop(_ thing: LiveThing) {
        upsertOpenTab(thing)
    }
    #endif

    private func setStagedLive(_ thing: LiveThing?) {
        guard let thing else { activePaneKeys = []; return }
        let switched = activePaneKeys.first != thing.mountKey; upsertOpenTab(thing)
        if switched { activePaneKeys = [thing.mountKey]; if place != .chat(thing.chat) { open(thing.chat) } }
    }

    public func withLiveTitle(_ thing: LiveThing) -> LiveThing {
        guard let title = liveTitlesByMountKey[thing.mountKey], thing.title != title else { return thing }
        var u = thing; u.title = title; return u
    }
    public func isStaged(_ thing: LiveThing) -> Bool { activePaneKeys.contains(thing.mountKey) }
    public func splitIntoStage(_ thing: LiveThing) {
        let resolved = liveThings(in: thing.chat).first { $0.mountKey == thing.mountKey } ?? thing
        if activePaneKeys.contains(resolved.mountKey) { upsertOpenTab(resolved); return }
        if activePaneKeys.isEmpty { show(resolved); return }
        guard activePaneKeys.count < Self.maxStagePanes else { return }
        upsertOpenTab(resolved); activePaneKeys.append(resolved.mountKey)
    }
    public func closeStagePane(_ mountKey: String) { activePaneKeys.removeAll { $0 == mountKey } }
    public func putAwayStage() { activePaneKeys = [] }
    public func openLiveTabs(in chat: Chat) -> [LiveThing] { openTabStore.filter { $0.chat == chat }.map(withLiveTitle) }

    public func liveThings(in chat: Chat) -> [LiveThing] {
        var seen: Set<String> = [], result: [LiveThing] = []
        for item in conversation(chat).items.reversed() {
            for t in item.live.reversed() where t.chat == chat && seen.insert(t.mountKey).inserted { result.append(withLiveTitle(t)) }
        }
        return result
    }

    public func open(_ target: OpenTarget) {
        guard case .signedIn = session else { pendingOpen = target; return }; pendingOpen = nil
        switch target {
        case .record(let app, let record, let chat):
            let ref = "record:\(app):\(record)"
            show(liveThings(in: chat).first { $0.mountKey == ref } ?? LiveThing(id: .init(ref), title: OpenLink.friendlyAppName(app), chat: chat, reference: ref))
        case .messageView(let msg, let conv, let chat):
            let ref = "view:\(msg):\(conv)"
            show(liveThings(in: chat).first { $0.mountKey == ref } ?? LiveThing(id: .init(ref), title: "Live view", chat: chat, reference: ref, sizesItself: true))
        case .item(let itemID, let chat): putAwayStage(); show(itemID, in: chat)
        case .connectIMessage(let token): inspectIMessageClaim(token)
        }
    }

    public func show(_ thing: LiveThing) {
        let resolved = liveThings(in: thing.chat).first { $0.mountKey == thing.mountKey } ?? thing
        if activePaneKeys.contains(resolved.mountKey) { upsertOpenTab(resolved); if place != .chat(resolved.chat) { open(resolved.chat) }; return }
        setStagedLive(resolved)
    }
    public func showNextLive(in chat: Chat) {
        let list = liveThings(in: chat); guard !list.isEmpty else { return }
        setStagedLive(list[stagedLive.flatMap { s in list.firstIndex { $0.mountKey == s.mountKey } }.map { ($0 + 1) % list.count } ?? 0])
    }
    public func freshen(_ thing: LiveThing) {
        guard openTabStore.contains(where: { $0.mountKey == thing.mountKey }) else { return }
        upsertOpenTab(liveThings(in: thing.chat).first { $0.mountKey == thing.mountKey } ?? thing)
    }
    public func retitle(mountKey: String, title: String) {
        let cleaned = LiveThing.sanitizedTitle(title)
        guard !mountKey.isEmpty, !cleaned.isEmpty, liveTitlesByMountKey[mountKey] != cleaned else { return }
        liveTitlesByMountKey[mountKey] = cleaned
    }
    public func unstage(_ thing: LiveThing) {}

    public func closeLiveTab(_ id: LiveThing.ID) {
        guard let index = openTabStore.firstIndex(where: { $0.id == id || $0.mountKey == id.value }) else { return }
        let closed = openTabStore[index], chatIndex = openTabStore.filter { $0.chat == closed.chat }.map(\.mountKey).firstIndex(of: closed.mountKey) ?? 0
        openTabStore.remove(at: index)
        let chatAfter = openTabStore.filter { $0.chat == closed.chat }.map(\.mountKey)
        let replacement = chatAfter.isEmpty ? nil : chatAfter[min(chatIndex, chatAfter.count - 1)]
        if activePaneKeys.contains(closed.mountKey) {
            var remaining = activePaneKeys.filter { $0 != closed.mountKey }
            if remaining.isEmpty, let replacement { remaining = [replacement] }
            activePaneKeys = remaining
        }
        stopIfUnused(closed.mountKey)
    }

    /// The Assistant stage and a native document window can own the same
    /// mount. Close it only when the last editor lets go of it.
    func stopIfUnused(_ key: String) {
        guard let stops = stopsLive, !openTabStore.contains(where: { $0.mountKey == key }) else { return }
        #if os(macOS)
        if hasLiveWindow?(key) == true { return }
        #endif
        Task { [weak self] in
            guard let self, !openTabStore.contains(where: { $0.mountKey == key }) else { return }
            #if os(macOS)
            if hasLiveWindow?(key) == true { return }
            #endif
            await stops(LiveThing.ID(key))
        }
    }
}
