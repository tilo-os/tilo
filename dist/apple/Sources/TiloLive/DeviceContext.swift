import Foundation

public struct DeviceContextSummaryDTO: Sendable, Equatable, Decodable {
    public let deviceId, deviceName, platform, osVersion, contentHash, distilledHash, lifeSummary: String
    public let updatedAtMs, distilledAtMs: Int64
    public let distilledFactsCount: Int
    public let distillationPending: Bool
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
        distilledFactsCount = try c.value(.distilledFactsCount, or: 0); distillationPending = try c.value(.distillationPending, or: false)
        enabledSources = try c.value(.enabledSources, or: []); presentSources = try c.value(.presentSources, or: [])
        itemCounts = try c.value(.itemCounts, or: [:]); lifeSummary = try c.value(.lifeSummary, or: "")
    }
}

public struct DeviceContextStatusDTO: Sendable, Equatable, Decodable {
    public let devices: [DeviceContextSummaryDTO]
    public let hasContext, distillationPending, briefingReady, introHeld: Bool
    public let lifeSummary: String
    public let distillationStage, distillationDetail: String?

    private enum CodingKeys: String, CodingKey {
        case devices, hasContext, lifeSummary, distillationPending, distillationStage, distillationDetail, briefingReady, introHeld
    }
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        devices = try c.value(.devices, or: []); hasContext = try c.value(.hasContext, or: false)
        lifeSummary = try c.value(.lifeSummary, or: ""); distillationPending = try c.value(.distillationPending, or: false)
        distillationStage = try c.decodeIfPresent(String.self, forKey: .distillationStage)
        distillationDetail = try c.decodeIfPresent(String.self, forKey: .distillationDetail)
        briefingReady = try c.value(.briefingReady, or: false); introHeld = try c.value(.introHeld, or: false)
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

public struct DeviceNotePayload: Sendable, Equatable, Encodable {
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
    public var deviceId, deviceName, platform, osVersion, contentHash: String
    public var enabledSources: [String]; public var clearDisabled: Bool; public var sections: DeviceContextSectionsPayload
    public init(deviceId: String, deviceName: String, platform: String, osVersion: String,
                contentHash: String, enabledSources: [String], clearDisabled: Bool, sections: DeviceContextSectionsPayload) {
        self.deviceId = deviceId; self.deviceName = deviceName; self.platform = platform; self.osVersion = osVersion
        self.contentHash = contentHash; self.enabledSources = enabledSources; self.clearDisabled = clearDisabled; self.sections = sections
    }
}

extension TiloEngine {
    public func deviceContextStatus() async throws -> DeviceContextStatusDTO {
        try await ask(.assistant, "status", of: "assistant.context", as: DeviceContextStatusDTO.self)
    }

    public func syncDeviceContext(_ payload: SyncDeviceContextPayload) async throws -> DeviceContextStatusDTO {
        let enc = JSONEncoder(), dec = JSONDecoder(), limit = 540 * 1024
        func send(_ data: Data) async throws -> DeviceContextStatusDTO {
            try await ask(.assistant, "sync", of: "assistant.context", try dec.decode([String: JSON].self, from: data), as: DeviceContextStatusDTO.self)
        }
        let fullData = try enc.encode(payload)
        if fullData.count <= limit { return try await send(fullData) }
        let batches = Self.packContextSections(payload.sections, limit: limit, encoder: enc)
        var lastStatus: DeviceContextStatusDTO?
        for (idx, sectionBatch) in batches.enumerated() {
            var chunk = payload
            chunk.contentHash = idx + 1 == batches.count ? payload.contentHash : "uploading"
            chunk.clearDisabled = idx == 0 && payload.clearDisabled
            chunk.sections = sectionBatch
            lastStatus = try await send(try enc.encode(chunk))
        }
        if let lastStatus { return lastStatus }
        return try await deviceContextStatus()
    }

    private static func packContextSections(_ s: DeviceContextSectionsPayload, limit: Int, encoder: JSONEncoder) -> [DeviceContextSectionsPayload] {
        var parts: [(Int, (inout DeviceContextSectionsPayload) -> Void)] = []
        func add<T: Encodable>(_ val: T?, _ kp: WritableKeyPath<DeviceContextSectionsPayload, T?>) {
            if let val { parts.append(((try? encoder.encode(val).count) ?? 0, { $0[keyPath: kp] = val })) }
        }
        add(s.profile, \.profile); add(s.contacts, \.contacts); add(s.calendar, \.calendar); add(s.reminders, \.reminders)
        add(s.messages, \.messages); add(s.notes, \.notes); add(s.mail, \.mail); add(s.browsing, \.browsing); add(s.apps, \.apps); add(s.files, \.files)
        add(s.aiChats, \.aiChats)
        var batches: [DeviceContextSectionsPayload] = [], cur = DeviceContextSectionsPayload(), curBytes = 0
        for (bytes, apply) in parts {
            if curBytes > 0 && curBytes + bytes > limit { batches.append(cur); cur = DeviceContextSectionsPayload(); curBytes = 0 }
            apply(&cur); curBytes += bytes
        }
        if curBytes > 0 || batches.isEmpty { batches.append(cur) }
        return batches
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

    @discardableResult
    public func setDeviceOnboardingHold(_ held: Bool) async throws -> DeviceContextStatusDTO {
        try await ask(.assistant, "distill", of: "assistant.context", ["holdIntro": .bool(held)], as: DeviceContextStatusDTO.self)
    }
}
