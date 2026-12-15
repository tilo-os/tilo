import AssistantCore
import Foundation
import ImageIO
import ShellCore
import UniformTypeIdentifiers

/// Check the material before it crosses the device boundary, and bind every
/// citation in a reply to that exact request. The host checks it independently.
enum SnapshotChecks {
    static func isDigest(_ text: String) -> Bool {
        text.utf8.count == 64 && text.allSatisfy { $0.isASCII && $0.isHexDigit && !$0.isUppercase }
    }

    private static func hasText(_ text: String) -> Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// A returned label or proposal cannot use control codes or direction
    /// overrides to disguise the destination or the text under review.
    static func safe(_ text: String, bytes: Int, required: Bool = true, multiline: Bool = true) -> Bool {
        guard text.utf8.count <= bytes, !required || hasText(text) else { return false }
        return text.unicodeScalars.allSatisfy { scalar in
            switch scalar.value {
            case 0x09, 0x0A: multiline
            case 0x202A...0x202E, 0x2066...0x2069: false
            case 0x061C, 0x200E...0x200F, 0x2028...0x2029: multiline
            default: scalar.properties.generalCategory != .control
            }
        }
    }

    static func options(_ options: SnapshotOptions) throws {
        let model = options.model
        guard isDigest(options.route), safe(model, bytes: 256, multiline: false),
              model == model.trimmingCharacters(in: .whitespacesAndNewlines),
              !model.contains("://"), model.rangeOfCharacter(from: .init(charactersIn: "?#@")) == nil,
              options.destination.utf8.count <= 320,
              let url = URL(string: options.destination, encodingInvalidCharacters: false),
              SitePolicy.origin(of: url) == options.destination else { throw SnapshotError.invalidResponse }
    }

    private static func validID(_ id: String) -> Bool {
        (1...48).contains(id.utf8.count) && id.allSatisfy {
            $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == "-")
        }
    }

    private static func validObservations(_ items: [SnapshotObservation]) -> Bool {
        guard items.count <= 12, Set(items.map(\.id)).count == items.count else { return false }
        var total = 0, historyCount = 0, historyBytes = 0
        for item in items {
            let reference = item.reference ?? ""
            guard validID(item.id), item.label.utf8.count <= 384, item.text.utf8.count <= 6144,
                  reference.utf8.count <= 512,
                  hasText(item.label) || hasText(item.text) || hasText(reference) else { return false }
            if item.id.hasPrefix("h_") {
                guard ["activity", "synced", "assignment", "resource"].contains(item.kind),
                      hasText(reference) else { return false }
                historyCount += 1
                historyBytes += item.text.utf8.count
            } else if !["window", "nearby", "resource", "conversation", "pasted"].contains(item.kind) {
                return false
            }
            total += item.text.utf8.count
        }
        return total <= 12_288 && historyCount <= 6 && historyBytes <= 4096
    }

    static func history(_ items: [SnapshotObservation], limit: Int) throws {
        guard items.count <= limit, items.allSatisfy({ $0.id.hasPrefix("h_") }),
              validObservations(items) else { throw SnapshotError.invalidResponse }
    }

    static func input(_ snapshot: SnapshotRequest) throws {
        if let question = snapshot.question, !hasText(snapshot.request) || !safe(question, bytes: 1_024) {
            throw SnapshotError.invalidRequest
        }
        guard snapshot.observedAtMs >= 0, snapshot.request.utf8.count <= 4096,
              validObservations(snapshot.observations),
              snapshot.image != nil || !snapshot.observations.isEmpty || hasText(snapshot.request) else {
            throw SnapshotError.invalidRequest
        }
        guard let image = snapshot.image else { return }
        guard validID(image.id), !image.id.hasPrefix("h_"),
              !snapshot.observations.contains(where: { $0.id == image.id }) else { throw SnapshotError.invalidRequest }
        guard validImage(image) else { throw SnapshotError.invalidImage }
    }

    private static func validImage(_ image: SnapshotImage) -> Bool {
        // Bound every product below before computing the aspect ratio. A resize
        // can round one dimension by up to one transmitted pixel.
        guard (1...1280).contains(image.width), (1...1280).contains(image.height),
              UInt32(exactly: image.originalWidth) != nil, UInt32(exactly: image.originalHeight) != nil,
              image.width <= image.cropWidth, image.height <= image.cropHeight,
              image.x >= 0, image.y >= 0,
              image.x <= image.originalWidth - image.cropWidth, image.y <= image.originalHeight - image.cropHeight,
              abs(image.width * image.cropHeight - image.height * image.cropWidth) <= max(image.cropWidth, image.cropHeight),
              image.jpeg.utf8.count <= 256 * 1024, let bytes = Data(base64Encoded: image.jpeg),
              bytes.count <= 192 * 1024, bytes.suffix(2).elementsEqual([0xff, 0xd9]),
              bytes.base64EncodedString() == image.jpeg,
              let source = CGImageSourceCreateWithData(bytes as CFData, nil),
              CGImageSourceGetType(source) as String? == UTType.jpeg.identifier,
              let metadata = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              metadata[kCGImagePropertyPixelWidth] as? Int == image.width,
              metadata[kCGImagePropertyPixelHeight] as? Int == image.height else { return false }
        return true
    }

    static func answer(_ answer: SnapshotAssessment, for request: SnapshotRequest) throws {
        let observations = Set(request.observations.map(\.id))
        var offered = observations
        if let image = request.image { offered.insert(image.id) }
        let direct = hasText(request.request)
        func grounded(_ evidence: [String]) -> Bool {
            (direct || !evidence.isEmpty) && evidence.count <= offered.count &&
                evidence.allSatisfy { validID($0) && offered.contains($0) } && Set(evidence).count == evidence.count
        }
        let next = answer.next
        guard answer.usedImage == (request.image != nil),
              safe(answer.state, bytes: 2048), grounded(answer.evidence),
              answer.goals.count <= 3, answer.goals.allSatisfy({
                  safe($0.goal, bytes: 1024) && safe($0.gap, bytes: 1024, required: false) && grounded($0.evidence)
              }),
              safe(answer.missing, bytes: 1024, required: next.kind == "ask"),
              next.target.isEmpty || validID(next.target),
              safe(next.draft, bytes: 4096, required: next.kind == "prepare"), next.draft.isEmpty || next.kind == "prepare",
              safe(next.summary, bytes: 1024), safe(next.check, bytes: 1024) else { throw SnapshotError.invalidResponse }
        let cited = answer.evidence.contains(next.target) || answer.goals.contains { $0.evidence.contains(next.target) }
        switch next.kind {
        case "read" where cited:
            guard request.observations.contains(where: { $0.id == next.target && $0.canRecheck }) else {
                throw SnapshotError.invalidResponse
            }
        case "prepare" where !answer.goals.isEmpty && (next.target.isEmpty || cited): return
        case "done" where next.target.isEmpty:
            guard answer.evidence.contains(where: { id in
                request.image?.id == id || request.observations.contains { item in
                    item.id == id && item.kind != "activity" &&
                        !(item.kind == "resource" && item.partial && !item.id.hasPrefix("h_"))
                }
            }) else { throw SnapshotError.invalidResponse }
        case "ask", "wait":
            guard next.target.isEmpty, next.kind != "ask" || request.question == nil else {
                throw SnapshotError.invalidResponse
            }
        default: throw SnapshotError.invalidResponse
        }
    }
}
