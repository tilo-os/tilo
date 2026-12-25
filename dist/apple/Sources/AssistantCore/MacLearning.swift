#if os(macOS)
import Foundation

/// The review has a unique, local identity even when a later offer looks
/// identical. Neither this view data nor the approval belongs in a snapshot.
public struct MacLearningReview: Equatable, Sendable, CustomReflectable, CustomStringConvertible {
    package let id = UUID()
    package let generation: String
    package let recorded, expires: Date
    package let parts: UInt32
    package let sources: [MacContextSource]
    package let model, destination: String
    package let dayLimitMicros: UInt64
    package let retryFailedProfile: Bool

    package init(generation: String, recorded: Date, expires: Date, parts: UInt32, sources: [MacContextSource],
                 model: String, destination: String, dayLimitMicros: UInt64, retryFailedProfile: Bool) {
        self.generation = generation; self.recorded = recorded; self.expires = expires
        self.parts = parts; self.sources = sources; self.model = model; self.destination = destination
        self.dayLimitMicros = dayLimitMicros
        self.retryFailedProfile = retryFailedProfile
    }

    public var description: String { "Private learning review" }
    public var customMirror: Mirror { Mirror(self, children: []) }
}

package enum MacLearning: Equatable, Sendable {
    case idle, offered(MacLearningReview), submitting, held, spendLimitRequired, consumed, uncertain
}
#endif
