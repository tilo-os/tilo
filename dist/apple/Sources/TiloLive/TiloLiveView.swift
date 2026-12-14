import Foundation
import SwiftUI
#if os(macOS)
import AppKit
#else
import UIKit
#endif

public struct TiloLiveView: View {
    public enum Size: Sendable { case compact, working }
    public typealias Says = @MainActor (LiveStage.Trouble) -> String
    struct Unshown: Equatable { var sentence: String; var asksAgain: Bool }

    @ObservedObject private var stage: LiveStage
    @State private var placeID = UUID()
    @State private var measuredSize: CGSize = .zero
    @State private var isVisible: Bool
    private let thing: LiveThing
    private let size: Size
    private let autoBrings: Bool
    private let openInTilo: (() -> Void)?
    private let onShowLive: (@MainActor () -> Bool)?
    private let says: Says?

    #if os(macOS)
    static let maxCompactMessageViewHeight: CGFloat = 360
    #else
    static let maxCompactMessageViewHeight: CGFloat = 320
    #endif
    static let minCompactMessageViewHeight: CGFloat = 44
    static let defaultCompactMessageViewHeight: CGFloat = 132

    public init(_ thing: LiveThing, on stage: LiveStage, size: Size = .compact, autoBrings: Bool = true,
                openInTilo: (() -> Void)? = nil, onShowLive: (@MainActor () -> Bool)? = nil, says: Says? = nil) {
        self.thing = thing; self.stage = stage; self.size = size; self.autoBrings = autoBrings
        self.openInTilo = openInTilo; self.onShowLive = onShowLive; self.says = says
        _isVisible = State(initialValue: size == .working)
    }

    @MainActor static func unshown(_ thing: LiveThing, on stage: LiveStage, says: Says?) -> Unshown? {
        guard case .failed = stage.state(of: thing) else { return nil }
        let trouble = stage.troubles[thing.id] ?? .notShown
        return Unshown(sentence: says?(trouble) ?? (trouble == .notOffered ? LiveWords.notOffered : LiveWords.failed).said,
                       asksAgain: trouble == .notShown)
    }

    static func compactMessageViewHeight(for reported: CGSize?) -> CGFloat {
        reported.map { min(max($0.height, minCompactMessageViewHeight), maxCompactMessageViewHeight) } ?? defaultCompactMessageViewHeight
    }

    static func askedHeight(for content: LiveThing.Content, size: Size, reported: CGSize?) -> CGFloat? {
        guard size == .compact, case .messageView = content else { return nil }
        return compactMessageViewHeight(for: reported)
    }

    private var asked: CGFloat? { Self.askedHeight(for: thing.content, size: size, reported: stage.sizes[thing.id]) }
    private var keepsShape: Bool {
        if size == .working || stage.picture(of: thing) != nil { return true }
        switch stage.state(of: thing) {
        case .live, .livePicture, .loading: return true
        case .asleep: return (autoBrings && !stage.hasWorkingView) || stage.isShowing(thing)
        case .offline: return stage.isShowing(thing) || stage.front == thing.id
        case .failed: return false
        }
    }

    public var body: some View {
        let shows = stage.isHolder(placeID, for: thing), isLivePic = !shows && stage.isLivePicture(placeID, for: thing), shaped = keepsShape
        ZStack {
            if shows || isLivePic || stage.picture(of: thing) != nil { pageGround }
            if shows {
                #if os(iOS)
                if size == .working { page.typing { [stage] h in stage.keyboardShown(h) }.ignoresSafeArea(.keyboard, edges: .bottom) } else { page }
                #else
                page
                #endif
            } else if isLivePic { livePictureView } else { resting }
        }
        .modifier(PageShape(keeps: shaped, ratio: size == .compact && asked == nil ? 1.0 : nil))
        .frame(height: shaped && size == .compact ? asked : nil)
        .clipShape(RoundedRectangle(cornerRadius: shaped && size == .compact ? 10 : 0, style: .continuous))
        .accessibilityElement(children: .contain).accessibilityLabel(thing.title)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { s in measuredSize = s; stage.updatePlace(placeID, size: s) }
        .onScrollVisibilityChange(threshold: 0.01) { v in isVisible = v; stage.updatePlace(placeID, visible: v) }
        .onAppear {
            stage.registerPlace(.init(placeID: placeID, thing: thing, mountKey: thing.id, size: measuredSize,
                                      visible: isVisible, working: size == .working, autoBrings: size == .working ? true : autoBrings))
        }
        .onChange(of: thing) { _, next in stage.updatePlace(placeID, thing: next) }
        .onChange(of: autoBrings) { _, next in stage.updatePlace(placeID, autoBrings: size == .working ? true : next) }
        .onDisappear { stage.unregisterPlace(placeID) }
        #if os(macOS)
        .background {
            if size == .working {
                LiveWindowFocus { stage.focusWorkingPlaces([placeID]) }
                    .allowsHitTesting(false).accessibilityHidden(true)
            }
        }
        #endif
    }

    private func triggerShowLive() { if onShowLive?() != true { stage.pressPlace(placeID) } }

    @ViewBuilder fileprivate static func platformImage(_ picture: LivePlatformImage, in size: CGSize) -> some View {
        #if os(macOS)
        Image(nsImage: picture).resizable().aspectRatio(contentMode: .fill).frame(width: size.width, height: size.height).clipped()
        #else
        Image(uiImage: picture).resizable().aspectRatio(contentMode: .fill).frame(width: size.width, height: size.height).clipped()
        #endif
    }

    @ViewBuilder private var livePictureView: some View {
        let hasPicture = stage.picture(of: thing) != nil
        GeometryReader { geo in
            ZStack { if let p = stage.picture(of: thing) { Self.platformImage(p, in: geo.size) } else { ProgressView() } }
                .frame(width: geo.size.width, height: geo.size.height).contentShape(Rectangle())
                .onTapGesture { triggerShowLive() }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(Self.plain(thing.title)), \((hasPicture ? LiveWords.showLive : LiveWords.loading).said)")
        .accessibilityAddTraits(.isButton).accessibilityAction { triggerShowLive() }
    }

    private var page: some View {
        HolderView(holder: Holder(made: { [stage, placeID] v in stage.stand(in: v, for: placeID) }, gone: { [stage] v in stage.leaves(v) }))
    }

    private var pageGround: some View {
        Rectangle().fill(.background.secondary)
            #if os(iOS)
            .modifier(GoesUnderKeyboard(mostly: size == .working))
            #endif
    }

    @ViewBuilder private var resting: some View {
        let state = stage.state(of: thing)
        if let picture = stage.picture(of: thing) {
            let pill = state == .loading
                || (state == .offline && (stage.isPending(thing) || stage.isShowingCachedPreview(of: thing)))
                || (state == .asleep && (size == .working || stage.isShowingCachedPreview(of: thing)))
            GeometryReader { geo in
                ZStack(alignment: pill ? .bottomTrailing : .center) {
                    Self.platformImage(picture, in: geo.size)
                    if pill {
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.mini)
                            Text(LiveWords.cachedConnecting.said).font(.caption).foregroundStyle(.secondary)
                        }
                        .padding(.horizontal, 10).padding(.vertical, 6)
                        .background(.regularMaterial, in: Capsule()).padding(12)
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel(LiveWords.cachedConnecting.said.replacingOccurrences(of: " · ", with: ", "))
                    } else {
                        said(state, inTheMiddle: true).padding(12)
                            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 10, style: .continuous)).padding(12)
                    }
                }
            }
        } else {
            let middle = keepsShape
            said(state, inTheMiddle: middle).padding(.horizontal, 14).padding(.vertical, 12)
                .frame(maxWidth: .infinity, maxHeight: middle ? .infinity : nil, alignment: middle ? .center : .leading)
        }
    }

    private func said(_ state: LiveStage.State, inTheMiddle: Bool) -> some View {
        let titled = (state == .offline || { if case .failed = state { true } else { false } }()) || size != .working
        let align: TextAlignment = inTheMiddle ? .center : .leading
        return VStack(alignment: inTheMiddle ? .center : .leading, spacing: 8) {
            if titled { Text(Self.plain(thing.title)).fontWeight(.semibold).lineLimit(2).multilineTextAlignment(align) }
            switch state {
            case .loading:
                if keepsShape, stage.state(of: thing) == .loading {
                    HStack(spacing: 8) { ProgressView(); Text(LiveWords.loading.said).foregroundStyle(.secondary) }
                        .accessibilityElement(children: .combine).accessibilityLabel(LiveWords.loading.said)
                } else { ProgressView().accessibilityLabel(LiveWords.loading.said) }
            case .asleep, .live, .livePicture: Button(LiveWords.showLive.said) { triggerShowLive() }
            case .offline:
                Text(LiveWords.offline.said).foregroundStyle(.secondary).multilineTextAlignment(align)
                Button(LiveWords.tryAgain.said) { triggerShowLive() }
            case .failed:
                if let unshown = Self.unshown(thing, on: stage, says: says) {
                    Text(unshown.sentence).foregroundStyle(.secondary).multilineTextAlignment(align)
                    if unshown.asksAgain { Button(LiveWords.tryAgain.said) { triggerShowLive() } }
                }
            }
            if let openInTilo, state != .loading, state != .asleep { Button(LiveWords.openInTilo.said, action: openInTilo) }
        }
    }

    private static func plain(_ raw: String) -> String {
        ["**", "__", "`", "*"].reduce(raw) { $0.replacingOccurrences(of: $1, with: "") }
    }
}

#if os(iOS)
private struct GoesUnderKeyboard: ViewModifier {
    let mostly: Bool
    func body(content: Content) -> some View { if mostly { content.ignoresSafeArea(.keyboard, edges: .bottom) } else { content } }
}
private extension View {
    func typing(_ typing: @escaping @MainActor (CGFloat) -> Void) -> some View {
        ZStack { self; TypingPlace(typing: typing).frame(width: 0, height: 0).allowsHitTesting(false).accessibilityHidden(true) }
    }
}
#endif

private struct PageShape: ViewModifier {
    let keeps: Bool; let ratio: CGFloat?
    func body(content: Content) -> some View { if keeps, let ratio { content.aspectRatio(ratio, contentMode: .fit) } else { content } }
}

public struct TiloLiveGroupView: View {
    @ObservedObject private var stage: LiveStage
    private let panes: [LiveThing]
    private let says: TiloLiveView.Says?
    @State private var groupID = UUID()
    @State private var panePlaceIDs: [LiveThing.ID: UUID] = [:]
    @State private var containerSize: CGSize = .zero
    private static let dividerWidth: CGFloat = 1

    public init(_ panes: [LiveThing], on stage: LiveStage, says: TiloLiveView.Says? = nil) {
        self.panes = panes; self.stage = stage; self.says = says
    }

    public var body: some View {
        if !stage.supportsLivePicture {
            HStack(spacing: Self.dividerWidth) {
                ForEach(Array(panes.enumerated()), id: \.element.id) { idx, pane in
                    TiloLiveView(pane, on: stage, size: .working, autoBrings: idx == 0, says: says)
                }
            }.accessibilityElement(children: .contain)
        } else {
            GeometryReader { geo in
                let frames = Self.paneFrames(count: panes.count, in: geo.size, divider: Self.dividerWidth)
                ZStack(alignment: .topLeading) {
                    Rectangle().fill(.background.secondary)
                    if stage.activeGroupID == groupID {
                        HolderView(holder: Holder(made: { [stage, groupID] v in stage.stand(in: v, forGroup: groupID) }, gone: { [stage] v in stage.leaves(v) }))
                            .frame(width: geo.size.width, height: geo.size.height)
                    }
                    HStack(spacing: Self.dividerWidth) {
                        ForEach(Array(panes.enumerated()), id: \.element.id) { idx, pane in
                            let rect = idx < frames.count ? frames[idx] : .zero
                            paneOverlay(for: pane).frame(width: max(0, rect.width), height: max(0, rect.height))
                        }
                    }.frame(width: geo.size.width, height: geo.size.height, alignment: .topLeading)
                    if panes.count > 1 {
                        HStack(spacing: 0) {
                            ForEach(Array(panes.enumerated()), id: \.element.id) { idx, _ in
                                Color.clear.frame(width: max(0, idx < frames.count ? frames[idx].width : 0))
                                if idx + 1 < panes.count {
                                    Rectangle().fill(Color.primary.opacity(0.12)).frame(width: Self.dividerWidth, height: max(0, geo.size.height))
                                }
                            }
                        }.allowsHitTesting(false)
                    }
                }
                .onGeometryChange(for: CGSize.self) { $0.size } action: { s in containerSize = s; syncPanes(in: s) }
                .onAppear { containerSize = geo.size; syncPanes(in: geo.size) }
                .onChange(of: panes) { _, _ in syncPanes(in: containerSize) }
                .onDisappear { panePlaceIDs.values.forEach { stage.unregisterPlace($0) }; panePlaceIDs.removeAll() }
                #if os(macOS)
                .background {
                    LiveWindowFocus { stage.focusWorkingPlaces(panes.compactMap { panePlaceIDs[$0.id] }) }
                        .id(panes.map(\.id)).allowsHitTesting(false).accessibilityHidden(true)
                }
                #endif
            }.accessibilityElement(children: .contain)
        }
    }

    public static func paneFrames(count: Int, in size: CGSize, divider: CGFloat = 1) -> [CGRect] {
        guard count > 0, size.width > 0, size.height > 0 else { return [] }
        let eachWidth = max(1, (size.width - divider * CGFloat(max(0, count - 1))) / CGFloat(count))
        return (0..<count).map { CGRect(x: CGFloat($0) * (eachWidth + divider), y: 0, width: eachWidth, height: size.height) }
    }

    @ViewBuilder private func paneOverlay(for pane: LiveThing) -> some View {
        let state = stage.state(of: pane)
        if state == .live && stage.activeGroupID == groupID {
            Color.clear.allowsHitTesting(false)
        } else if stage.activeGroupID != groupID, let picture = stage.picture(of: pane) {
            GeometryReader { geo in
                TiloLiveView.platformImage(picture, in: geo.size)
            }
        } else {
            ZStack {
                Rectangle().fill(.background.secondary)
                VStack(spacing: 8) {
                    switch state {
                    case .loading, .asleep, .livePicture, .live:
                        ProgressView(); Text(LiveWords.loading.said).foregroundStyle(.secondary)
                    case .offline:
                        Text(LiveWords.offline.said).foregroundStyle(.secondary).multilineTextAlignment(.center)
                        Button(LiveWords.tryAgain.said) { if let id = panePlaceIDs[pane.id] { stage.pressPlace(id) } }
                    case .failed:
                        if let unshown = TiloLiveView.unshown(pane, on: stage, says: says) {
                            Text(unshown.sentence).foregroundStyle(.secondary).multilineTextAlignment(.center)
                            if unshown.asksAgain { Button(LiveWords.tryAgain.said) { if let id = panePlaceIDs[pane.id] { stage.pressPlace(id) } } }
                        }
                    }
                }.padding(16)
            }
        }
    }

    private func syncPanes(in size: CGSize) {
        let frames = Self.paneFrames(count: panes.count, in: size, divider: Self.dividerWidth), wanted = Set(panes.map(\.id))
        for (tid, pid) in panePlaceIDs where !wanted.contains(tid) { stage.unregisterPlace(pid); panePlaceIDs.removeValue(forKey: tid) }
        let now = Date()
        for (idx, pane) in panes.enumerated() {
            let rect = idx < frames.count ? frames[idx] : CGRect(x: 0, y: 0, width: max(1, size.width), height: max(1, size.height))
            if let pid = panePlaceIDs[pane.id] {
                stage.updatePlace(pid, thing: pane, size: rect.size, visible: true, working: true, frameInGroup: rect)
            } else {
                let pid = UUID(); panePlaceIDs[pane.id] = pid
                stage.registerPlace(.init(placeID: pid, thing: pane, mountKey: pane.id, size: rect.size, visible: true, working: true,
                                          autoBrings: true, registeredAt: now.addingTimeInterval(Double(idx) * 0.001), groupID: groupID, frameInGroup: rect))
            }
        }
    }
}
