#if os(macOS)
import enum AssistantCore.MacAnalysisHold
import enum AssistantCore.MacLearningLimit
import Foundation

/// A confirmation refers to exactly one read in this page. Only the engine
/// holds the opaque host offer ID, never the view or its restored snapshot.
package struct FullAnalysisReview: Equatable, Sendable, CustomReflectable, CustomStringConvertible {
    fileprivate let handle = UUID()
    package let generation: String
    package let recordedAtMs, expiresAtMs: Int64
    package let parts: UInt32
    package let enabledSources: [String]
    package let model, destination: String
    package let limit: MacLearningLimit
    enum Approval: String, CaseIterable, Decodable, Sendable {
        case learnFromSavedContextOnce, retryFailedSavedContextOnce
        case learnFromSavedContextOnceUnmetered, retryFailedSavedContextOnceUnmetered
    }
    fileprivate let approval: Approval
    package var retryFailedProfile: Bool {
        switch approval {
        case .learnFromSavedContextOnce, .learnFromSavedContextOnceUnmetered: false
        case .retryFailedSavedContextOnce, .retryFailedSavedContextOnceUnmetered: true
        }
    }

    package var description: String { "Private learning review" }
    package var customMirror: Mirror { Mirror(self, children: []) }
}

package enum FullAnalysisResult: Equatable, Sendable {
    case offered(FullAnalysisReview)
    case held(MacAnalysisHold), consumed, notStarted(MacAnalysisHold)
    case learned(facts: Int)
}

/// Decode exactly one version and one terminal state. In particular a summary
/// from an earlier protocol cannot attest to learning any facts.
enum FullAnalysisReply: Decodable, Sendable, CustomReflectable, CustomStringConvertible {
    case offered(Protected, FullAnalysisReview)
    case result(FullAnalysisResult)
    case noteOriginSupported

    var description: String { "Private learning reply" }
    var customMirror: Mirror { Mirror(self, children: []) }

    private struct Key: CodingKey, ExpressibleByStringLiteral {
        let stringValue: String
        var intValue: Int? { nil }
        init(stringValue: String) { self.stringValue = stringValue }
        init(stringLiteral value: String) { stringValue = value }
        init?(intValue: Int) { nil }
    }

    init(from decoder: Decoder) throws {
        let fields = try decoder.container(keyedBy: Key.self)
        let invalid = DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Invalid learning reply"))
        let bound = 9_007_199_254_740_991
        func text(_ key: Key) throws -> String {
            let value = try fields.decode(String.self, forKey: key)
            guard !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
                  value.rangeOfCharacter(from: .controlCharacters) == nil else { throw invalid }
            return value
        }
        switch (try text("state"), fields.allKeys.count) {
        case ("noteOriginSupported", 3):
            guard try fields.decode(Int.self, forKey: "version") == 3,
                  try fields.decode(DeviceNotePayload.Origin.self, forKey: "noteOrigin") == .appleNotes else { throw invalid }
            self = .noteOriginSupported
        case ("fullOffered", 13), ("fullOffered", 14):
            let approval = try fields.decode(FullAnalysisReview.Approval.self, forKey: "approval")
            let id = try text("offerId"), generation = try text("generation")
            let recorded = try fields.decode(Int64.self, forKey: "recordedAtMs")
            let expiry = try fields.decode(Int64.self, forKey: "expiresAtMs")
            let parts = try fields.decode(UInt32.self, forKey: "parts")
            let sources = try fields.decode([String].self, forKey: "enabledSources")
            // The same Notes switch covers multiple collectors. Its presence
            // must agree with the signed scope before the card can be shown.
            if sources.contains("notes") {
                guard fields.allKeys.count == 14, try text("notesScope") == "mixedSavedExcerpts" else { throw invalid }
            } else {
                guard fields.allKeys.count == 13 else { throw invalid }
            }
            let model = try text("model"), destination = try text("destination")
            // The intent and the mandatory limit must agree. Never derive an
            // approval from a setting, a missing field or an earlier review.
            let limit: MacLearningLimit
            switch approval {
            case .learnFromSavedContextOnce, .retryFailedSavedContextOnce:
                let micros = try fields.decode(UInt64.self, forKey: "dayLimitMicros")
                guard micros > 0, micros <= bound else { throw invalid }
                limit = .daily(micros: micros)
            case .learnFromSavedContextOnceUnmetered, .retryFailedSavedContextOnceUnmetered:
                guard try fields.decode(String.self, forKey: "dayLimitMicros") == "unmetered" else { throw invalid }
                limit = .unmetered
            }
            guard id.utf8.count == 64, id.utf8.allSatisfy({ (48...57).contains($0) || (97...102).contains($0) }),
                  try fields.decode(Int.self, forKey: "version") == 3,
                  try fields.decode(Int.self, forKey: "maxCalls") == 7,
                  let number = UInt64(generation), number > 0, String(number) == generation,
                  recorded > 0, recorded < expiry, expiry <= bound,
                  parts > 0, !sources.isEmpty, Set(sources).count == sources.count,
                  !sources.contains(where: { $0.isEmpty }), !model.contains(id), !destination.contains(id)
            else { throw invalid }
            self = .offered(Protected(id), FullAnalysisReview(generation: generation, recordedAtMs: recorded,
                expiresAtMs: expiry, parts: parts, enabledSources: sources, model: model,
                destination: destination, limit: limit, approval: approval))
        case ("held", 2):
            self = .result(.held(try fields.decode(MacAnalysisHold.self, forKey: "reason")))
        case ("notStarted", 2):
            let reason = try fields.decode(MacAnalysisHold.self, forKey: "reason")
            guard reason != .alreadyAttempted else { throw invalid }
            self = .result(.notStarted(reason))
        case ("consumed", 1): self = .result(.consumed)
        case ("learned", 2):
            let count = try fields.decode(Int.self, forKey: "facts")
            guard count > 0, count <= UInt32.max else { throw invalid }
            self = .result(.learned(facts: count))
        default: throw invalid
        }
    }
}

struct FullAnalysisSession {
    var request = UUID()
    var noteOriginCheck: UUID?
    var offer: (person: String, workspace: String, id: Protected, review: FullAnalysisReview)?
    var submitted = false
}

extension TiloEngine {
    package func discardFullAnalysis() {
        fullAnalysis.request = UUID()
        fullAnalysis.noteOriginCheck = nil
        fullAnalysis.offer = nil
    }

    /// The signed peer checks the original invocation, even if it has to wait
    /// for the terminal answer. Status reads after dispatch cannot arm a retry.
    package func fullAnalysisOffer(person: String, workspace: String) async throws -> FullAnalysisResult {
        discardFullAnalysis()
        let request = fullAnalysis.request
        try Task.checkCancellation()
        guard case .open = state, !person.isEmpty, !workspace.isEmpty else { throw Problem.notOpen }
        let reply = try await ask(.assistant, "analysis-offer", of: "assistant.context", ["version": 3],
                                  reviewOwner: (person, workspace), as: FullAnalysisReply.self)
        try Task.checkCancellation()
        guard fullAnalysis.request == request else { throw Problem.noAnswer }
        switch reply {
        case .noteOriginSupported: throw Problem.noAnswer
        case .offered(let id, let review):
            guard !fullAnalysis.submitted, Double(review.expiresAtMs) > Date().timeIntervalSince1970 * 1000 else { throw Problem.noAnswer }
            fullAnalysis.offer = (person, workspace, id, review)
            return .offered(review)
        case .result(let result):
            switch result {
            case .notStarted, .offered: throw Problem.noAnswer
            case .consumed, .learned, .held(.alreadyAttempted): fullAnalysis.submitted = true
            case .held: break
            }
            return result
        }
    }

    package func learnOnce(_ displayed: FullAnalysisReview, person: String, workspace: String) async throws -> FullAnalysisResult {
        try Task.checkCancellation()
        guard case .open = state, !fullAnalysis.submitted, let offer = fullAnalysis.offer, offer.review == displayed,
              offer.person == person, offer.workspace == workspace, Double(displayed.expiresAtMs) > Date().timeIntervalSince1970 * 1000
        else { throw Problem.noAnswer }
        discardFullAnalysis()
        fullAnalysis.submitted = true
        let request = fullAnalysis.request
        let reply = try await ask(.assistant, "analyze-once", of: "assistant.context",
            ["version": 3, "expiresAtMs": .number(Double(displayed.expiresAtMs)),
             "approval": .string(offer.review.approval.rawValue)],
            protected: ("offerId", offer.id), reviewOwner: (person, workspace), as: FullAnalysisReply.self)
        try Task.checkCancellation()
        guard fullAnalysis.request == request, case .result(let result) = reply else { throw Problem.noAnswer }
        // Only a correlated denial before the host claimed this invocation
        // permits a fresh choice. The old offer was discarded before dispatch.
        if case .notStarted = result { fullAnalysis.submitted = false }
        return result
    }
}
#endif
