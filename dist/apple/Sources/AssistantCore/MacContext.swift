import Foundation

public enum MacContextSource: String, CaseIterable, Identifiable, Hashable, Sendable {
    case profile, contacts, calendar, reminders, messages, notes, mail, browsing, apps, files
    public var id: String { rawValue }
    public var requiresFullDiskAccess: Bool { permissionKind == .fullDiskAccess }
    public var permissionKind: MacContextPermissionKind { info.0 }
    public var label: String { info.1 }
    public var detail: String { info.2 }

    private var info: (MacContextPermissionKind, String, String) {
        switch self {
        case .profile: (.none, "Mac profile & timezone", "Your name, timezone, languages, and Mac details")
        case .contacts: (.contacts, "Contacts", "Your Me card, key people, organizations, and relationships")
        case .calendar: (.calendar, "Calendars", "Recent and upcoming events, recurring routines, and work hours")
        case .reminders: (.reminders, "Reminders", "Your reminder lists and open items on your plate")
        case .messages: (.fullDiskAccess, "Messages", "Frequent recent contacts and topics (verification codes scrubbed)")
        case .notes: (.fullDiskAccess, "Apple Notes", "Folders, titles, and snippets of unlocked recent notes")
        case .mail: (.fullDiskAccess, "Apple Mail", "Frequent correspondents and recent subjects (codes scrubbed)")
        case .browsing: (.fullDiskAccess, "Safari & browsers", "Bookmarks and top domains (URL queries and tokens stripped)")
        case .apps: (.none, "Apps & usage", "Installed tools and Screen Time / active-hour rhythm")
        case .files: (.fullDiskAccess, "Recent files & projects", "Active project folders, git repos, and recent document names")
        }
    }
}

public enum MacContextPermissionKind: String, Equatable, Hashable, Sendable { case none, contacts, calendar, reminders, fullDiskAccess }
public enum MacContextPermissionState: String, Equatable, Hashable, Sendable { case granted, notDetermined, denied, unavailable }

public struct MacContextPermissions: Equatable, Sendable {
    public var contacts, calendar, reminders, fullDiskAccess: MacContextPermissionState
    public init(contacts: MacContextPermissionState = .notDetermined, calendar: MacContextPermissionState = .notDetermined,
                reminders: MacContextPermissionState = .notDetermined, fullDiskAccess: MacContextPermissionState = .notDetermined) {
        self.contacts = contacts; self.calendar = calendar; self.reminders = reminders; self.fullDiskAccess = fullDiskAccess
    }
    public func state(for kind: MacContextPermissionKind) -> MacContextPermissionState {
        switch kind { case .none: .granted; case .contacts: contacts; case .calendar: calendar; case .reminders: reminders; case .fullDiskAccess: fullDiskAccess }
    }
    public var officialPermissionsPending: Bool { contacts == .notDetermined || calendar == .notDetermined || reminders == .notDetermined }
}

public struct MacMCPConnectionItem: Identifiable, Equatable, Hashable, Sendable {
    public enum Status: String, Equatable, Hashable, Sendable { case discovered, connecting, needsBrowserAuth, needsToken, connected, failed }
    public var id, name, address, source: String; public var status: Status; public var requiresCredentials: Bool
    public var connectionId, signInAt, error: String?
    public init(id: String, name: String, address: String, source: String, status: Status = .discovered,
                requiresCredentials: Bool = false, connectionId: String? = nil, signInAt: String? = nil, error: String? = nil) {
        self.id = id; self.name = name; self.address = address; self.source = source; self.status = status
        self.requiresCredentials = requiresCredentials; self.connectionId = connectionId; self.signInAt = signInAt; self.error = error
    }
}

public struct MacDevAuthItem: Identifiable, Equatable, Hashable, Sendable {
    public enum Kind: String, Equatable, Hashable, Sendable {
        case sshKey = "ssh-key", tCLI = "t-cli", ghCLI = "gh-cli", fgjCLI = "fgj-cli", gitHTTPS = "git-https"
        case gitForge = "git-forge", netrc = "netrc", registry = "registry", cloudCLI = "cloud-cli", apiKey = "api-key"
    }
    public enum Status: String, Equatable, Hashable, Sendable { case discovered, needsPassphrase, connected, failed }
    public var id: String; public var kind: Kind; public var label: String; public var places: [String]
    public var status: Status; public var vaultRef, error: String?
    public init(id: String, kind: Kind, label: String, places: [String], status: Status = .discovered, vaultRef: String? = nil, error: String? = nil) {
        self.id = id; self.kind = kind; self.label = label; self.places = places; self.status = status; self.vaultRef = vaultRef; self.error = error
    }
}

public struct MacMailConnectItem: Identifiable, Equatable, Hashable, Sendable {
    public enum Status: String, Equatable, Hashable, Sendable { case discovering, needsPassword, connecting, connected, standardOAuth, failed }
    public var id, address, displayName, username, incomingHost, outgoingHost, foundHow: String
    public var incomingPort, outgoingPort: Int; public var status: Status; public var error: String?
    public init(id: String, address: String, displayName: String = "", username: String = "",
                incomingHost: String = "", incomingPort: Int = 993, outgoingHost: String = "", outgoingPort: Int = 465,
                foundHow: String = "", status: Status = .discovering, error: String? = nil) {
        self.id = id; self.address = address; self.displayName = displayName; self.username = username.isEmpty ? address : username
        self.incomingHost = incomingHost; self.incomingPort = incomingPort; self.outgoingHost = outgoingHost; self.outgoingPort = outgoingPort
        self.foundHow = foundHow; self.status = status; self.error = error
    }
}

public struct MacProjectItem: Identifiable, Equatable, Hashable, Sendable {
    public enum MigrationStatus: String, Equatable, Hashable, Sendable { case discovered, migrating, migrated, failed }
    public var id, name, displayPath, branch, remoteURL, recommendedMigration: String; public var stack: [String]
    public var dirtyFiles, unpushedCommits, cleanFileCount, cleanBytes: Int; public var status: MigrationStatus; public var detail: String?
    public init(id: String, name: String, displayPath: String, branch: String = "", remoteURL: String = "", stack: [String] = [],
                dirtyFiles: Int = 0, unpushedCommits: Int = 0, cleanFileCount: Int = 0, cleanBytes: Int = 0,
                recommendedMigration: String = "git-remote", status: MigrationStatus = .discovered, detail: String? = nil) {
        self.id = id; self.name = name; self.displayPath = displayPath; self.branch = branch; self.remoteURL = remoteURL
        self.stack = stack; self.dirtyFiles = dirtyFiles; self.unpushedCommits = unpushedCommits; self.cleanFileCount = cleanFileCount
        self.cleanBytes = cleanBytes; self.recommendedMigration = recommendedMigration; self.status = status; self.detail = detail
    }
}

public struct MacVaultImportCandidate: Identifiable, Equatable, Hashable, Sendable {
    public var id, title, origin, username, kind: String; public var isHighRisk, selected, hasTOTP: Bool
    public init(id: String, title: String, origin: String, username: String, kind: String = "login",
                isHighRisk: Bool = false, selected: Bool = true, hasTOTP: Bool = false) {
        self.id = id; self.title = title; self.origin = origin; self.username = username; self.kind = kind
        self.isHighRisk = isHighRisk; self.selected = selected; self.hasTOTP = hasTOTP
    }
}

public struct MacVaultImportState: Equatable, Sendable {
    public var sourceLabel: String; public var pendingEncryptedLabel, lastError: String?; public var bwCLIAvailable, isImporting: Bool
    public var candidates: [MacVaultImportCandidate]; public var importedCount, skippedCount: Int
    public init(sourceLabel: String = "", pendingEncryptedLabel: String? = nil, bwCLIAvailable: Bool = false,
                candidates: [MacVaultImportCandidate] = [], isImporting: Bool = false,
                importedCount: Int = 0, skippedCount: Int = 0, lastError: String? = nil) {
        self.sourceLabel = sourceLabel; self.pendingEncryptedLabel = pendingEncryptedLabel; self.bwCLIAvailable = bwCLIAvailable
        self.candidates = candidates; self.isImporting = isImporting; self.importedCount = importedCount; self.skippedCount = skippedCount; self.lastError = lastError
    }
}

public struct MacLocalBackupItem: Identifiable, Equatable, Hashable, Sendable {
    public enum Status: String, Equatable, Hashable, Sendable { case discovered, needsPassword, unlocking, analyzed, failed }
    public var id, deviceName, productType, iosVersion: String; public var lastBackupDate: Date?
    public var isEncrypted: Bool; public var status: Status; public var extractedCount: Int; public var error: String?
    public init(id: String, deviceName: String, productType: String = "", iosVersion: String = "", lastBackupDate: Date? = nil,
                isEncrypted: Bool = false, status: Status = .discovered, extractedCount: Int = 0, error: String? = nil) {
        self.id = id; self.deviceName = deviceName; self.productType = productType; self.iosVersion = iosVersion
        self.lastBackupDate = lastBackupDate; self.isEncrypted = isEncrypted; self.status = status; self.extractedCount = extractedCount; self.error = error
    }
}

/// A retry is valid only on the signed-in page that offered it, even after signing
/// back into the same workspace. Keep it out of persisted snapshots.
public struct MacReviewRetry: Equatable, Sendable {
    package let id: String
    package let session: UUID
    package init(id: String, session: UUID) { self.id = id; self.session = session }
}

public struct MacContextState: Equatable, Sendable {
    public var isSupported, hasCompletedOnboardingStep, isScanning, distillationPending, briefingReady, isAutoConnecting: Bool
    public var enabledSources: Set<MacContextSource>; public var permissions: MacContextPermissions
    public var distillationStage, distillationDetail, lastError: String?; public var lastSyncedAt, lastDistilledAt: Date?
    #if os(macOS)
    package var learning = MacLearning.idle
    #endif
    package var reviewRetry: MacReviewRetry?
    package enum ContextCheck: Sendable { case checking, unavailable, held, unfinished }
    package var contextCheck: ContextCheck?
    package var allowsLocalContext: Bool {
        contextCheck == nil && !analysisFailed && !isAnalyzing && !distillationPending
    }
    public var distilledFactsCount: Int; public var itemCounts: [MacContextSource: Int]; public var lifeSummary: String
    public var mcpConnections: [MacMCPConnectionItem]; public var devAuthItems: [MacDevAuthItem]; public var mailAccounts: [MacMailConnectItem]
    public var activeProjects: [MacProjectItem]; public var localBackups: [MacLocalBackupItem]; public var vaultImport: MacVaultImportState

    public init(isSupported: Bool = false, hasCompletedOnboardingStep: Bool = true, enabledSources: Set<MacContextSource> = Set(MacContextSource.allCases),
                permissions: MacContextPermissions = MacContextPermissions(), isScanning: Bool = false, distillationPending: Bool = false,
                distillationStage: String? = nil, distillationDetail: String? = nil, briefingReady: Bool = false, lastSyncedAt: Date? = nil,
                lastDistilledAt: Date? = nil, distilledFactsCount: Int = 0, itemCounts: [MacContextSource: Int] = [:], lifeSummary: String = "",
                lastError: String? = nil, isAutoConnecting: Bool = false, mcpConnections: [MacMCPConnectionItem] = [], devAuthItems: [MacDevAuthItem] = [],
                mailAccounts: [MacMailConnectItem] = [], activeProjects: [MacProjectItem] = [], localBackups: [MacLocalBackupItem] = [],
                vaultImport: MacVaultImportState = MacVaultImportState()) {
        self.isSupported = isSupported; self.hasCompletedOnboardingStep = hasCompletedOnboardingStep; self.enabledSources = enabledSources
        self.permissions = permissions; self.isScanning = isScanning; self.distillationPending = distillationPending
        self.distillationStage = distillationStage; self.distillationDetail = distillationDetail; self.briefingReady = briefingReady
        self.lastSyncedAt = lastSyncedAt; self.lastDistilledAt = lastDistilledAt; self.distilledFactsCount = distilledFactsCount
        self.itemCounts = itemCounts; self.lifeSummary = lifeSummary; self.lastError = lastError; self.isAutoConnecting = isAutoConnecting
        self.mcpConnections = mcpConnections; self.devAuthItems = devAuthItems; self.mailAccounts = mailAccounts
        self.activeProjects = activeProjects; self.localBackups = localBackups; self.vaultImport = vaultImport
    }

    public static let unsupported = MacContextState(isSupported: false, hasCompletedOnboardingStep: true)
    public var hasSyncedData: Bool { lastSyncedAt != nil || !itemCounts.isEmpty || !lifeSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
    public var analysisFailed: Bool { distillationStage == "failed" }
    public var isAnalyzing: Bool {
        guard contextCheck == nil, !analysisFailed else { return false }
        return distillationPending || ["queued", "extract", "sort", "projects", "company", "ceo", "profile", "chairman", "review", "briefing"].contains(distillationStage ?? "")
    }
    package var canReleaseIntroduction: Bool {
        contextCheck == .held && !distillationPending && isBriefingReady
    }
    public var isBriefingReady: Bool {
        (contextCheck == nil || contextCheck == .held) && !isScanning && !analysisFailed && !isAnalyzing &&
            !distillationPending && (briefingReady || distillationStage == "ready") &&
            !lifeSummary.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
    public var activeSourceCount: Int { enabledSources.filter { permissions.state(for: $0.permissionKind) == .granted }.count }
    public var totalItemsCount: Int { itemCounts.values.reduce(0, +) }
}
