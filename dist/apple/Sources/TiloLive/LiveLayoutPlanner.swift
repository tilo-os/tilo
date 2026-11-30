import CoreGraphics
import Foundation

extension LiveStage {
    public struct RegisteredPlace: Equatable, Sendable {
        public let placeID: UUID
        public var thing: LiveThing; public var mountKey: String; public var size: CGSize
        public var visible, working, autoBrings: Bool
        public var lastPressedAt: Date?; public var registeredAt: Date
        public var groupID: UUID?; public var frameInGroup: CGRect?
        public init(placeID: UUID, thing: LiveThing, mountKey: String? = nil, size: CGSize = .zero,
                    visible: Bool = true, working: Bool = false, autoBrings: Bool = true,
                    lastPressedAt: Date? = nil, registeredAt: Date = Date(), groupID: UUID? = nil, frameInGroup: CGRect? = nil) {
            self.placeID = placeID; self.thing = thing; self.mountKey = mountKey ?? thing.id
            self.size = size; self.visible = visible; self.working = working; self.autoBrings = autoBrings
            self.lastPressedAt = lastPressedAt; self.registeredAt = registeredAt; self.groupID = groupID; self.frameInGroup = frameInGroup
        }
    }

    public struct ActivePane: Equatable, Sendable {
        public let placeID: UUID; public let id: LiveThing.ID; public let rect: CGRect
        public init(placeID: UUID, id: LiveThing.ID, rect: CGRect) { self.placeID = placeID; self.id = id; self.rect = rect }
    }

    public struct LayoutPlan: Equatable, Sendable {
        public var holder, activeGroupID: UUID?; public var activePanes: [ActivePane]; public var livePicturePlaces: [UUID]
        public var pausedMountIDs: Set<LiveThing.ID>; public var closeMountIDs: [LiveThing.ID]; public var specs: [LiveLayoutSpec]
        public init(holder: UUID? = nil, activeGroupID: UUID? = nil, activePanes: [ActivePane] = [], livePicturePlaces: [UUID] = [],
                    pausedMountIDs: Set<LiveThing.ID> = [], closeMountIDs: [LiveThing.ID] = [], specs: [LiveLayoutSpec] = []) {
            self.holder = holder; self.activeGroupID = activeGroupID; self.activePanes = activePanes; self.livePicturePlaces = livePicturePlaces
            self.pausedMountIDs = pausedMountIDs; self.closeMountIDs = closeMountIDs; self.specs = specs
        }
    }

    public static func arrange(places: [RegisteredPlace], mountedOrder: [LiveThing.ID], drawingBudget: Int,
                               keptMountLimit: Int, hidesInlineBehindWorking: Bool = false, supportsLivePicture: Bool = true) -> LayoutPlan {
        let budget = max(1, drawingBudget), keepLimit = max(1, keptMountLimit)
        let hideInline = hidesInlineBehindWorking && places.contains { $0.visible && $0.working }
        var winnerByKey: [String: RegisteredPlace] = [:]
        for p in places where p.visible && (!hideInline || p.working) {
            if winnerByKey[p.mountKey].map({ PlaceSortKey.dedup(for: p) > PlaceSortKey.dedup(for: $0) }) ?? true { winnerByKey[p.mountKey] = p }
        }
        let visibleWinners = Array(winnerByKey.values)
        var holderPlace: RegisteredPlace?, activeGroupID: UUID?, activePanes: [ActivePane] = []
        if let best = visibleWinners.filter({ $0.working || $0.lastPressedAt != nil || $0.autoBrings })
            .max(by: { PlaceSortKey.holder(for: $0) < PlaceSortKey.holder(for: $1) }) {
            holderPlace = best
            if best.working, supportsLivePicture, let group = best.groupID {
                activeGroupID = group
                activePanes = visibleWinners.filter { $0.working && $0.groupID == group }
                    .sorted { ($0.frameInGroup?.minX ?? 0, $0.registeredAt, $0.placeID.uuidString) < ($1.frameInGroup?.minX ?? 0, $1.registeredAt, $1.placeID.uuidString) }
                    .map { ActivePane(placeID: $0.placeID, id: $0.thing.id, rect: $0.frameInGroup ?? CGRect(origin: .zero, size: $0.size)) }
            }
        }
        let activeHolderPlaceIDs = Set(activePanes.isEmpty ? (holderPlace.map { [$0.placeID] } ?? []) : activePanes.map(\.placeID))
        let activeHolderThingIDs = Set(activePanes.isEmpty ? (holderPlace.map { [$0.thing.id] } ?? []) : activePanes.map(\.id))
        let remainingBudget = supportsLivePicture ? max(0, budget - (activePanes.isEmpty ? (holderPlace == nil ? 0 : 1) : activePanes.count)) : 0
        let mountedSet = Set(mountedOrder)
        let chosenLivePictures = Array(visibleWinners
            .filter { !activeHolderPlaceIDs.contains($0.placeID) && !activeHolderThingIDs.contains($0.thing.id) }
            .sorted { PlaceSortKey.livePicture(for: $0, mounted: mountedSet.contains($0.thing.id)) > PlaceSortKey.livePicture(for: $1, mounted: mountedSet.contains($0.thing.id)) }
            .prefix(remainingBudget))

        let drawingIDs = activeHolderThingIDs.union(chosenLivePictures.map(\.thing.id))
        let pausedCandidates = mountedOrder.filter { !drawingIDs.contains($0) }
        let evictCount = max(0, pausedCandidates.count - max(0, max(keepLimit, drawingIDs.count) - drawingIDs.count))
        let closeMountIDs = Array(pausedCandidates.prefix(evictCount)), pausedMountIDs = Set(pausedCandidates.dropFirst(evictCount))

        var specs: [LiveLayoutSpec] = !activePanes.isEmpty
            ? activePanes.map { LiveLayoutSpec(id: $0.id, x: Double($0.rect.origin.x), y: Double($0.rect.origin.y), width: Double($0.rect.width), height: Double($0.rect.height), holds: true, visible: true) }
            : (holderPlace.map { [LiveLayoutSpec(id: $0.thing.id, x: 0, y: 0, width: 0, height: 0, holds: true, visible: true)] } ?? [])
        specs += chosenLivePictures.map {
            LiveLayoutSpec(id: $0.thing.id, x: 0, y: 0, width: Double($0.size.width >= 1 ? $0.size.width : 320), height: Double($0.size.height >= 1 ? $0.size.height : 240), holds: false, visible: true)
        }
        specs += pausedMountIDs.sorted().map { LiveLayoutSpec(id: $0, x: 0, y: 0, width: 0, height: 0, holds: false, visible: false) }
        return LayoutPlan(holder: holderPlace?.placeID, activeGroupID: activeGroupID, activePanes: activePanes,
                          livePicturePlaces: chosenLivePictures.map(\.placeID), pausedMountIDs: pausedMountIDs, closeMountIDs: closeMountIDs, specs: specs)
    }

    private struct PlaceSortKey: Comparable, Sendable {
        let tier, secondary: Int; let pressedAt: Date?; let registeredAt: Date; let placeID: String; let ascendingID: Bool
        private init(tier: Int, secondary: Int, place: RegisteredPlace, ascendingID: Bool = false) {
            self.tier = tier; self.pressedAt = place.lastPressedAt; self.secondary = secondary
            self.registeredAt = place.registeredAt; self.placeID = place.placeID.uuidString; self.ascendingID = ascendingID
        }
        static func dedup(for p: RegisteredPlace) -> Self { Self(tier: p.working ? 1 : 0, secondary: p.autoBrings ? 1 : 0, place: p) }
        static func holder(for p: RegisteredPlace) -> Self { Self(tier: p.working ? 3 : (p.lastPressedAt != nil ? 2 : (p.autoBrings ? 1 : 0)), secondary: 0, place: p) }
        static func livePicture(for p: RegisteredPlace, mounted: Bool) -> Self { Self(tier: 0, secondary: mounted ? 1 : 0, place: p, ascendingID: true) }
        static func < (lhs: Self, rhs: Self) -> Bool {
            if lhs.tier != rhs.tier { return lhs.tier < rhs.tier }
            if lhs.pressedAt != rhs.pressedAt { if let l = lhs.pressedAt, let r = rhs.pressedAt { return l < r }; return lhs.pressedAt == nil }
            if lhs.secondary != rhs.secondary { return lhs.secondary < rhs.secondary }
            if lhs.registeredAt != rhs.registeredAt { return lhs.registeredAt < rhs.registeredAt }
            return lhs.ascendingID ? (lhs.placeID > rhs.placeID) : (lhs.placeID < rhs.placeID)
        }
    }
}
