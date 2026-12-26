import Foundation

public struct DeviceContextSummaryDTO: Sendable, Equatable, Decodable {
    public let deviceId, deviceName, platform, osVersion, contentHash, distilledHash, lifeSummary: String
    public let updatedAtMs, distilledAtMs: Int64
    public let distilledFactsCount: Int
    public let distillationPending: Bool
    package let reportsPending: Bool
    public let enabledSources, presentSources: [String]
    public let itemCounts: [String: Int]

    private enum CodingKeys: String, CodingKey {
        case deviceId, deviceName, platform, osVersion, updatedAtMs, contentHash, distilledHash
        case distilledAtMs, distilledFactsCount, distillationPending, enabledSources, presentSources, itemCounts, lifeSummary
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        deviceId = try c.value(.deviceId, or: ""); deviceName = try c.value(.deviceName, or: "")
        platform = try c.value(.platform, or: ""); osVersion = try c.value(.osVersion, or: "")
        updatedAtMs = try c.value(.updatedAtMs, or: Int64(0)); contentHash = try c.value(.contentHash, or: "")
        distilledHash = try c.value(.distilledHash, or: ""); distilledAtMs = try c.value(.distilledAtMs, or: Int64(0))
        distilledFactsCount = try c.value(.distilledFactsCount, or: 0)
        let pending = try c.decodeIfPresent(Bool.self, forKey: .distillationPending)
        reportsPending = pending != nil; distillationPending = pending ?? false
        enabledSources = try c.value(.enabledSources, or: []); presentSources = try c.value(.presentSources, or: [])
        itemCounts = try c.value(.itemCounts, or: [:]); lifeSummary = try c.value(.lifeSummary, or: "")
    }
}

public struct DeviceContextStatusDTO: Sendable, Equatable, Decodable {
    public let devices: [DeviceContextSummaryDTO]
    public let hasContext, distillationPending, briefingReady, introHeld: Bool
    public let lifeSummary: String
    public let distillationStage, distillationDetail, retryId: String?
    // Older and partial replies remain displayable. Missing fields are not evidence
    // of an empty store or of permission to resume background reads.
    package let hasStatusFields: Bool
    package var hasConsistentInventory: Bool {
        hasStatusFields && Set(devices.map(\.deviceId)).count == devices.count &&
            devices.allSatisfy { !$0.deviceId.isEmpty && $0.reportsPending } &&
            distillationPending == devices.contains(where: \.distillationPending) &&
            hasContext == devices.contains(where: { !$0.presentSources.isEmpty })
    }
    package var hasMatchingSummary: Bool {
        hasContext && !lifeSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
            devices.allSatisfy { $0.presentSources.isEmpty || (!$0.contentHash.isEmpty && $0.contentHash != "uploading" && $0.distilledHash == $0.contentHash) }
    }

    // The scan may start with an empty store or a settled briefing. Staged
    // batches are invisible to this read until the whole transfer is committed.
    package var isSettledForScan: Bool {
        guard hasConsistentInventory, !distillationPending, retryId == nil else { return false }
        if devices.isEmpty {
            return lifeSummary.isEmpty && !briefingReady && distillationStage == nil && distillationDetail == nil
        }
        return hasMatchingSummary && briefingReady && (distillationStage == nil || distillationStage == "ready")
    }

    #if os(macOS)
    // Connected reads, classification setup and quick review preparation
    // can all precede the first handoff. These stages can also outlast it.
    // Only the receiver can check the writer and claim under the publication lock.
    fileprivate func onlyPhoneUpdate(since first: Self, mac: String) -> Bool {
        guard hasConsistentInventory, distillationPending,
              ["queued", "projects", "sort", "review"].contains(distillationStage ?? ""),
              !briefingReady, retryId == nil,
              devices.count == first.devices.count,
              let phone = devices.first(where: \.distillationPending),
              phone.deviceId != mac, phone.platform == "ios",
              let prior = first.devices.first(where: { $0.deviceId == phone.deviceId }),
              prior.platform == phone.platform, !prior.presentSources.isEmpty, !prior.enabledSources.isEmpty,
              prior.enabledSources == phone.enabledSources, prior.presentSources == phone.presentSources,
              phone.updatedAtMs >= prior.updatedAtMs, prior.updatedAtMs > 0,
              !phone.contentHash.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              phone.contentHash != "uploading", phone.contentHash != prior.contentHash,
              phone.distilledHash.isEmpty, phone.distilledAtMs == 0, phone.distilledFactsCount == 0 else { return false }
        return devices.allSatisfy { $0.deviceId == phone.deviceId || first.devices.contains($0) }
    }
    #endif

    private enum CodingKeys: String, CodingKey {
        case devices, hasContext, lifeSummary, distillationPending, distillationStage, distillationDetail, retryId, briefingReady, introHeld
        case scanRevision
    }

    // Validate the wire field even on passive reads, but never carry it into
    // the status that goes to the coordinator, the phone or other callers.
    fileprivate struct Observation: Decodable {
        let status: DeviceContextStatusDTO
        let scanRevision: String?

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            status = try DeviceContextStatusDTO(c)
            guard c.contains(.scanRevision) else { scanRevision = nil; return }
            let revision = try c.decode(String.self, forKey: .scanRevision)
            guard revision.utf8.count == 64, revision.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }) else {
                throw DecodingError.dataCorruptedError(forKey: .scanRevision, in: c, debugDescription: "Invalid scan revision")
            }
            scanRevision = revision
        }
    }

    public init(from decoder: Decoder) throws {
        self = try Observation(from: decoder).status
    }

    private init(_ c: KeyedDecodingContainer<CodingKeys>) throws {
        devices = try c.value(.devices, or: []); hasContext = try c.value(.hasContext, or: false)
        lifeSummary = try c.value(.lifeSummary, or: ""); distillationPending = try c.value(.distillationPending, or: false)
        distillationStage = try c.decodeIfPresent(String.self, forKey: .distillationStage)
        distillationDetail = try c.decodeIfPresent(String.self, forKey: .distillationDetail)
        retryId = try c.decodeIfPresent(String.self, forKey: .retryId)
        briefingReady = try c.value(.briefingReady, or: false); introHeld = try c.value(.introHeld, or: false)
        let required: [CodingKeys] = [.devices, .hasContext, .lifeSummary, .distillationPending, .briefingReady, .introHeld]
        hasStatusFields = try required.allSatisfy { key in
            guard c.contains(key) else { return false }
            return try !c.decodeNil(forKey: key)
        }
    }
}

public struct DeviceDevAuthBindingPayload: Sendable, Equatable, Encodable {
    public var kind, label, vaultRef: String; public var places: [String]
    public init(kind: String, label: String, places: [String], vaultRef: String = "") {
        self.kind = kind; self.label = label; self.places = places; self.vaultRef = vaultRef
    }
}

public struct DeviceProfilePayload: Sendable, Equatable, Encodable {
    public var fullName = "", nickname = "", organization = "", jobTitle = "", birthday = "", locale = ""
    public var timezone = "", appearance = "", computerName = "", osVersion = "", gitName = "", gitEmail = ""
    public var emails: [String] = [], languages: [String] = [], walletSignals: [String] = []
    public var devAuth: [DeviceDevAuthBindingPayload] = []
    public var longitudinalReport = "", companySignals = ""
    public init() {}
}

public struct DeviceAiChatCandidatePayload: Sendable, Equatable, Encodable {
    public var contentHash, source, project, dateIso, preview, fullText: String
    public init(contentHash: String, source: String, project: String, dateIso: String, preview: String, fullText: String) {
        self.contentHash = contentHash; self.source = source; self.project = project
        self.dateIso = dateIso; self.preview = preview; self.fullText = fullText
    }
}

public struct DeviceContactPayload: Sendable, Equatable, Encodable {
    public var name: String; public var nickname = "", organization = "", jobTitle = "", birthday = ""
    public var emails: [String] = [], phones: [String] = [], relationships: [String] = [], groups: [String] = []
    public var isMe = false
    public init(name: String) { self.name = name }
}

public struct DeviceCalendarEventPayload: Sendable, Equatable, Encodable {
    public var title, calendar, startIso, endIso, location, notesExcerpt: String
    public var allDay, recurring: Bool; public var attendees: [String]
    public init(title: String, calendar: String, startIso: String, endIso: String, allDay: Bool = false,
                recurring: Bool = false, location: String = "", attendees: [String] = [], notesExcerpt: String = "") {
        self.title = title; self.calendar = calendar; self.startIso = startIso; self.endIso = endIso
        self.allDay = allDay; self.recurring = recurring; self.location = location; self.attendees = attendees; self.notesExcerpt = notesExcerpt
    }
}

public struct DeviceCalendarPayload: Sendable, Equatable, Encodable {
    public var calendars: [String] = [], recurringRoutines: [String] = [], frequentCollaborators: [String] = []
    public var inferredWorkdays, inferredStartMinute, inferredEndMinute: Int?
    public var events: [DeviceCalendarEventPayload] = []
    public init() {}
}

public struct DeviceReminderPayload: Sendable, Equatable, Encodable {
    public var title, list, dueIso, notesExcerpt: String; public var priority: Int; public var completed: Bool
    public init(title: String, list: String, dueIso: String = "", priority: Int = 0, completed: Bool = false, notesExcerpt: String = "") {
        self.title = title; self.list = list; self.dueIso = dueIso; self.priority = priority; self.completed = completed; self.notesExcerpt = notesExcerpt
    }
}

public struct DeviceMessageThreadPayload: Sendable, Equatable, Encodable {
    public var contactName, handle, service, lastMessageIso: String; public var isGroup: Bool
    public var messageCount30d: Int; public var recentSnippets: [String]
    public init(contactName: String, handle: String, service: String, isGroup: Bool, messageCount30d: Int, lastMessageIso: String, recentSnippets: [String]) {
        self.contactName = contactName; self.handle = handle; self.service = service; self.isGroup = isGroup
        self.messageCount30d = messageCount30d; self.lastMessageIso = lastMessageIso; self.recentSnippets = recentSnippets
    }
}

public struct DeviceNotePayload: Sendable, Equatable, Codable {
    /// Collector only. Neither the author nor an assertion about the owner.
    package enum Origin: String, Sendable, Codable { case appleNotes }
    package var origin: Origin?
    public var title, folder, modifiedIso, excerpt: String
    public init(title: String, folder: String, modifiedIso: String, excerpt: String) {
        self.title = title; self.folder = folder; self.modifiedIso = modifiedIso; self.excerpt = excerpt
    }
}

public struct DeviceMailThreadPayload: Sendable, Equatable, Encodable {
    public var sender, senderAddress, subject, mailbox, dateIso, snippet, direction, body: String; public var count30d: Int
    public init(sender: String, senderAddress: String, subject: String, mailbox: String, dateIso: String, count30d: Int, snippet: String = "", direction: String = "", body: String = "") {
        self.sender = sender; self.senderAddress = senderAddress; self.subject = subject; self.mailbox = mailbox
        self.dateIso = dateIso; self.count30d = count30d; self.snippet = snippet; self.direction = direction; self.body = body
    }
}

public struct DeviceDomainVisitPayload: Sendable, Equatable, Encodable {
    public var domain, browser: String; public var visitCount: Int
    public init(domain: String, visitCount: Int, browser: String) { self.domain = domain; self.visitCount = visitCount; self.browser = browser }
}

public struct DeviceWebPagePayload: Sendable, Equatable, Encodable {
    public var title, domain, path, visitedIso, browser: String
    public init(title: String, domain: String, path: String, visitedIso: String, browser: String) {
        self.title = title; self.domain = domain; self.path = path; self.visitedIso = visitedIso; self.browser = browser
    }
}

public struct DeviceBookmarkPayload: Sendable, Equatable, Encodable {
    public var title, domain, folder, browser: String
    public init(title: String, domain: String, folder: String, browser: String) {
        self.title = title; self.domain = domain; self.folder = folder; self.browser = browser
    }
}

public struct DeviceBrowsingPayload: Sendable, Equatable, Encodable {
    public var topDomains: [DeviceDomainVisitPayload] = []; public var recentPages: [DeviceWebPagePayload] = []; public var bookmarks: [DeviceBookmarkPayload] = []
    public init() {}
}

public struct DeviceAppUsagePayload: Sendable, Equatable, Encodable {
    public var name, bundleId, category: String; public var minutes30d: Int; public var installed: Bool
    public init(name: String, bundleId: String, category: String, minutes30d: Int = 0, installed: Bool = true) {
        self.name = name; self.bundleId = bundleId; self.category = category; self.minutes30d = minutes30d; self.installed = installed
    }
}

public struct DeviceAppsPayload: Sendable, Equatable, Encodable {
    public var apps: [DeviceAppUsagePayload] = []; public var activeHoursHistogram: [Int] = []; public var categories: [String] = []
    public init() {}
}

public struct DeviceFileProjectPayload: Sendable, Equatable, Encodable {
    public var name, kind, folder, modifiedIso, detail: String
    public var branch = "", remoteUrl = "", readmeExcerpt = "", localPath = ""
    public var stack: [String] = [], recentCommits: [String] = []
    public var dirtyFiles = 0, unpushedCommits = 0, cleanFileCount = 0, cleanBytes = 0
    public init(name: String, kind: String, folder: String, modifiedIso: String, detail: String = "",
                branch: String = "", remoteUrl: String = "", stack: [String] = [], dirtyFiles: Int = 0,
                unpushedCommits: Int = 0, cleanFileCount: Int = 0, cleanBytes: Int = 0,
                readmeExcerpt: String = "", recentCommits: [String] = [], localPath: String = "") {
        self.name = name; self.kind = kind; self.folder = folder; self.modifiedIso = modifiedIso; self.detail = detail
        self.branch = branch; self.remoteUrl = remoteUrl; self.stack = stack; self.dirtyFiles = dirtyFiles
        self.unpushedCommits = unpushedCommits; self.cleanFileCount = cleanFileCount; self.cleanBytes = cleanBytes
        self.readmeExcerpt = readmeExcerpt; self.recentCommits = recentCommits; self.localPath = localPath
    }
}

public struct DeviceContextSectionsPayload: Sendable, Equatable, Encodable {
    public var profile: DeviceProfilePayload?; public var contacts: [DeviceContactPayload]?
    public var calendar: DeviceCalendarPayload?; public var reminders: [DeviceReminderPayload]?
    public var messages: [DeviceMessageThreadPayload]?; public var notes: [DeviceNotePayload]?
    public var mail: [DeviceMailThreadPayload]?; public var browsing: DeviceBrowsingPayload?
    public var apps: DeviceAppsPayload?; public var files: [DeviceFileProjectPayload]?
    public var aiChats: [DeviceAiChatCandidatePayload]?
    public init() {}
}

public struct SyncDeviceContextPayload: Sendable, Equatable, Encodable {
    private struct Transfer: Sendable, Equatable, Encodable {
        let id: String
        let index, count: UInt32
    }

    private var transfer: Transfer?
    // Set on the outgoing full scan only, before measuring and splitting it.
    fileprivate var scanRevision: String?
    /// The server digest of the exact snapshot this update extends. It is
    /// independent of the local scan's contentHash and travels on every batch.
    public var baseHash: String?
    public var deviceId, deviceName, platform, osVersion, contentHash: String
    public var enabledSources: [String]; public var clearDisabled: Bool; public var sections: DeviceContextSectionsPayload
    public init(deviceId: String, deviceName: String, platform: String, osVersion: String,
                contentHash: String, enabledSources: [String], clearDisabled: Bool, sections: DeviceContextSectionsPayload) {
        self.deviceId = deviceId; self.deviceName = deviceName; self.platform = platform; self.osVersion = osVersion
        self.contentHash = contentHash; self.enabledSources = enabledSources; self.clearDisabled = clearDisabled; self.sections = sections
    }

    /// Prepare the whole transfer before sending anything. Sections are indivisible because a
    /// second copy of a section would overwrite the first on hosts that merge by section.
    private func batches(limit: Int) throws -> [Data] {
        let partial = "uploading"
        guard contentHash.trimmingCharacters(in: .whitespacesAndNewlines) != partial else {
            throw TiloEngine.Problem.refused(code: "invalid_request", reason: "The final context hash cannot be a transfer marker.")
        }
        let encoder = JSONEncoder()
        let whole = try encoder.encode(self)
        // A single section has a separate host limit (MAX_SECTION_JSON_BYTES).
        let sectionLimit = 512 * 1024
        if whole.count <= min(limit, sectionLimit) { return [whole] }
        let tooLarge = TiloEngine.Problem.refused(code: "invalid_request", reason: "A context section is too large to sync.")
        var parts: [(inout DeviceContextSectionsPayload) -> Void] = []
        func add<T: Encodable>(_ key: WritableKeyPath<DeviceContextSectionsPayload, T?>) throws {
            guard let value = sections[keyPath: key] else { return }
            if whole.count > sectionLimit, try encoder.encode(value).count > sectionLimit { throw tooLarge }
            parts.append { $0[keyPath: key] = value }
        }
        try add(\.profile); try add(\.contacts); try add(\.calendar); try add(\.reminders); try add(\.messages); try add(\.notes)
        try add(\.mail); try add(\.browsing); try add(\.apps); try add(\.files); try add(\.aiChats)
        if whole.count <= limit { return [whole] }
        guard parts.count > 1 else { throw tooLarge }

        let id = UUID().uuidString
        func encode(_ group: DeviceContextSectionsPayload, index: Int, count: Int, final: Bool) throws -> Data {
            var chunk = self
            chunk.transfer = Transfer(id: id, index: UInt32(index), count: UInt32(count))
            chunk.clearDisabled = index == 0 && clearDisabled
            chunk.contentHash = final ? contentHash : partial
            chunk.sections = group
            return try encoder.encode(chunk)
        }

        // Include the header, field names and separators. The section count is an upper
        // bound for the number of batches until we know the actual count.
        var groups: [DeviceContextSectionsPayload] = [], current = DeviceContextSectionsPayload()
        for (i, apply) in parts.enumerated() {
            var next = current
            apply(&next)
            if try encode(next, index: groups.count, count: parts.count, final: i + 1 == parts.count).count > limit {
                guard current != DeviceContextSectionsPayload() else { throw tooLarge }
                groups.append(current)
                current = DeviceContextSectionsPayload()
                apply(&current)
            } else {
                current = next
            }
        }
        groups.append(current)
        return try groups.enumerated().map { i, group in
            let data = try encode(group, index: i, count: groups.count, final: i + 1 == groups.count)
            guard data.count <= limit else { throw tooLarge }
            return data
        }
    }

    /// Send in order, stopping at the first refusal or cancellation. A retry starts at
    /// zero with a fresh identity, so a partially received upload cannot be completed by it.
    @MainActor
    func upload(limit: Int = 540 * 1024,
                send: @MainActor ([String: JSON]) async throws -> DeviceContextStatusDTO) async throws -> DeviceContextStatusDTO {
        try Task.checkCancellation()
        let decoder = JSONDecoder()
        var response: DeviceContextStatusDTO?
        for batch in try batches(limit: limit) {
            try Task.checkCancellation()
            response = try await send(decoder.decode([String: JSON].self, from: batch))
        }
        guard let response else { throw TiloEngine.Problem.noAnswer }
        return response
    }
}

extension TiloEngine {
    public func deviceContextStatus() async throws -> DeviceContextStatusDTO {
        try await ask(.assistant, "status", of: "assistant.context", as: DeviceContextStatusDTO.self)
    }

    package struct NoteOriginSupport: Sendable {
        fileprivate let request: UUID
        fileprivate let person, workspace: String
    }

    /// Only the first owner read of a deliberate Mac scan can supply its
    /// observation. A background status or a receipt cannot be used instead.
    package struct MacScan: ~Copyable {
        package var status: DeviceContextStatusDTO { observation.status }
        fileprivate let observation: DeviceContextStatusDTO.Observation
        fileprivate let request: UUID
        fileprivate let person, workspace, deviceId: String
    }

    #if os(macOS)
    package func beginMacScan(person: String, workspace: String, deviceId: String) async throws -> MacScan {
        let request = fullAnalysis.request
        try Task.checkCancellation()
        let observation = try await ownerContext(person: person, workspace: workspace, scanRequest: request)
        try Task.checkCancellation()
        guard request == fullAnalysis.request else { throw Problem.noAnswer }
        return MacScan(observation: observation, request: request, person: person, workspace: workspace, deviceId: deviceId)
    }

    /// Older v3 hosts can return the same holds while dropping the marker.
    /// Check the receiver without reading or changing the owner's review.
    package func noteOriginSupport(person: String, workspace: String) async -> NoteOriginSupport? {
        guard case .open = state, !person.isEmpty, !workspace.isEmpty, !Task.isCancelled,
              fullAnalysis.offer == nil else { return nil }
        let request = UUID()
        fullAnalysis.noteOriginCheck = request
        let reply = try? await ask(.assistant, "analysis-offer", of: "assistant.context",
            ["version": 3, "checkNoteOrigin": .string(DeviceNotePayload.Origin.appleNotes.rawValue)],
            reviewOwner: (person, workspace), as: FullAnalysisReply.self)
        guard case .noteOriginSupported = reply, !Task.isCancelled, fullAnalysis.noteOriginCheck == request,
              fullAnalysis.offer == nil else { return nil }
        return NoteOriginSupport(request: request, person: person, workspace: workspace)
    }
    #endif

    public func syncDeviceContext(_ payload: SyncDeviceContextPayload) async throws -> DeviceContextStatusDTO {
        try await syncDeviceContext(payload, noteOriginSupport: nil)
    }

    package func syncDeviceContext(_ payload: SyncDeviceContextPayload, noteOriginSupport support: NoteOriginSupport?,
                                   scan: consuming MacScan? = nil,
                                   verifyPrimary: @MainActor () async -> Bool = { false }) async throws -> DeviceContextStatusDTO {
        let source = state
        guard case .open = source else { throw Problem.notOpen }
        var payload = payload
        var owner = support.map { (person: $0.person, workspace: $0.workspace) }
        let tagged = payload.sections.notes?.contains { $0.origin != nil } == true
        guard !tagged || (support != nil && payload.baseHash == nil && payload.enabledSources.contains("notes")) else {
            throw Problem.noAnswer
        }
        #if os(macOS)
        // Consume before suspending. A scan can outlast its admitted entry,
        // and a refused or interrupted transfer must not reuse this proof.
        let request = fullAnalysis.request
        let scanRequest = scan == nil ? nil : request
        let originalDevice: DeviceContextSummaryDTO?
        var firstBatch: DeviceContextStatusDTO?
        if let scan = consume scan {
            guard scan.request == request, scan.status.isSettledForScan,
                  payload.deviceId == scan.deviceId, payload.platform == "macos",
                  payload.clearDisabled, payload.baseHash == nil,
                  !payload.enabledSources.contains("notes") || support != nil,
                  support == nil || (support?.person == scan.person && support?.workspace == scan.workspace)
            else { throw Problem.noAnswer }
            payload.scanRevision = scan.observation.scanRevision
            owner = (scan.person, scan.workspace)
            originalDevice = scan.status.devices.first { $0.deviceId == scan.deviceId }
        } else {
            originalDevice = nil
        }
        if let support {
            guard support.request == fullAnalysis.noteOriginCheck, fullAnalysis.offer == nil else { throw Problem.noAnswer }
            fullAnalysis.noteOriginCheck = nil
        }
        func checkScan() async throws {
            try Task.checkCancellation()
            guard request == fullAnalysis.request, await verifyPrimary(), request == fullAnalysis.request else { throw Problem.noAnswer }
            try Task.checkCancellation()
        }
        #else
        let scanRequest: UUID? = nil
        #endif
        let result = try await payload.upload { arguments in
            guard state == source else { throw Problem.notOpen }
            #if os(macOS)
            if let owner {
                guard request == fullAnalysis.request else { throw Problem.noAnswer }
                if tagged || scanRequest != nil {
                    // This last strict owner read can veto a batch, never
                    // replace the observation taken before collection.
                    let current = try await ownerContext(person: owner.person, workspace: owner.workspace, scanRequest: scanRequest)
                    let status = current.status
                    guard current.scanRevision == payload.scanRevision, request == fullAnalysis.request,
                          firstBatch == nil || status.introHeld == firstBatch?.introHeld,
                          scanRequest == nil || status.devices.first(where: { $0.deviceId == payload.deviceId }) == originalDevice
                    else { throw Problem.noAnswer }
                    if !status.isSettledForScan {
                        guard let firstBatch, payload.scanRevision != nil,
                              status.onlyPhoneUpdate(since: firstBatch, mac: payload.deviceId) else { throw Problem.noAnswer }
                    }
                    // upload calls this closure again only after the previous
                    // part's correlated terminal receipt. Never advance the base.
                    if scanRequest != nil, firstBatch == nil { firstBatch = status }
                    try Task.checkCancellation()
                }
            }
            // The signed primary can pause or disappear during the owner
            // read. Make its live roster check the last await before sync.
            if scanRequest != nil { try await checkScan() }
            #endif
            let status = try await ask(.assistant, "sync", of: "assistant.context", arguments,
                reviewOwner: owner, scanRequest: scanRequest, as: DeviceContextStatusDTO.self)
            guard state == source else { throw Problem.notOpen }
            #if os(macOS)
            if scanRequest != nil, arguments["contentHash"] == "uploading" {
                guard status.hasConsistentInventory,
                      status.devices.first(where: { $0.deviceId == payload.deviceId }) == originalDevice else { throw Problem.noAnswer }
            }
            #endif
            return status
        }
        #if os(macOS)
        if scanRequest != nil { try await checkScan() }
        #endif
        return result
    }

    public func clearDeviceContext(deviceId: String? = nil, source: String? = nil) async throws -> DeviceContextStatusDTO {
        var args: [String: JSON] = [:]
        if let deviceId, !deviceId.isEmpty { args["deviceId"] = .string(deviceId) }
        if let source, !source.isEmpty { args["source"] = .string(source) }
        return try await ask(.assistant, "clear", of: "assistant.context", args, as: DeviceContextStatusDTO.self)
    }

    public func distillDeviceContext() async throws -> DeviceContextStatusDTO {
        try await ask(.assistant, "distill", of: "assistant.context", as: DeviceContextStatusDTO.self)
    }

    package func distillDeviceContext(retryId: String, person: String, workspace: String) async throws -> DeviceContextStatusDTO {
        guard !retryId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { throw Problem.noAnswer }
        return try await ask(.assistant, "distill", of: "assistant.context", ["retryId": .string(retryId)],
                             reviewOwner: (person, workspace), as: DeviceContextStatusDTO.self)
    }

    package func deviceContextStatus(person: String, workspace: String) async throws -> DeviceContextStatusDTO {
        try await ownerContext(person: person, workspace: workspace).status
    }

    private func ownerContext(person: String, workspace: String, scanRequest: UUID? = nil) async throws -> DeviceContextStatusDTO.Observation {
        try await ask(.assistant, "status", of: "assistant.context",
                      reviewOwner: (person, workspace), scanRequest: scanRequest, as: DeviceContextStatusDTO.Observation.self)
    }

    @discardableResult
    package func setDeviceOnboardingHold(_ held: Bool, person: String, workspace: String) async throws -> DeviceContextStatusDTO {
        try await ask(.assistant, "distill", of: "assistant.context", ["holdIntro": .bool(held)], reviewOwner: (person, workspace), as: DeviceContextStatusDTO.self)
    }
}
