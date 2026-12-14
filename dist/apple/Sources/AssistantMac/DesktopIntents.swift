#if os(macOS)
import AppIntents
import AssistantUI

// Only commands are discoverable. No message, recording, window or filename is
// indexed. A background intent lets the accessory panel leave the other app active.
struct AskTiloIntent: AppIntent {
    static let title: LocalizedStringResource = "Ask Tilo"
    static let description = IntentDescription("Open a prompt above the current app.")
    static let supportedModes: IntentModes = .background
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        MacApp.performDesktopCommand(.ask)
        return .result()
    }
}

struct TalkToTiloIntent: AppIntent {
    static let title: LocalizedStringResource = "Talk to Tilo"
    static let description = IntentDescription("Dictate an editable message on this Mac.")
    static let supportedModes: IntentModes = .background
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        MacApp.performDesktopCommand(.talk)
        return .result()
    }
}

struct LastArtifactIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Last Artifact"
    static let description = IntentDescription("Open the most recent item Tilo shared with you.")
    static let supportedModes: IntentModes = .background
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        MacApp.performDesktopCommand(.artifact)
        return .result()
    }
}

struct LiveViewsIntent: AppIntent {
    static let title: LocalizedStringResource = "Show Live Views"
    static let description = IntentDescription("Open your live work and workspace apps.")
    static let supportedModes: IntentModes = .background
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        MacApp.performDesktopCommand(.live)
        return .result()
    }
}

struct AssistantChatIntent: AppIntent {
    static let title: LocalizedStringResource = "Open Assistant Chat"
    static let description = IntentDescription("Continue your main conversation with Tilo.")
    static let supportedModes: IntentModes = .background
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication

    @MainActor func perform() async throws -> some IntentResult {
        MacApp.performDesktopCommand(.main)
        return .result()
    }
}
#endif
