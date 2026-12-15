#if os(macOS)
import AssistantCore
import CoreGraphics
import Foundation
import Vision

/// The same on-device OCR service for an explicitly chosen image area and
/// for the separate screenshot collector. The handoff never consults files.
enum MacImageText {
    static func lines(in image: CGImage) -> [String]? {
        let request = VNRecognizeTextRequest()
        request.recognitionLevel = .fast
        request.usesLanguageCorrection = false
        guard (try? VNImageRequestHandler(cgImage: image, options: [:]).perform([request])) != nil else { return nil }
        return (request.results ?? []).compactMap {
            $0.topCandidates(1).first?.string.trimmingCharacters(in: .whitespacesAndNewlines)
        }.filter { !$0.isEmpty }
    }
}

extension MacWindowReader {
    package static func recognize(_ image: CGImage, in window: CaptureWindow) -> MacWindowReading {
        guard window.primary, window.eligible, !window.protected else { return .protected }
        guard !Task.isCancelled, let lines = MacImageText.lines(in: image), !Task.isCancelled else { return .unavailable }
        guard !lines.isEmpty else { return .empty }
        let raw = lines.prefix(128).joined(separator: "\n")
        guard let clean = WindowOutline.sanitized(raw) else { return .redacted(nil) }
        let text = WindowOutline.prefix(clean.text, bytes: 6_000)
        let context = WindowContext(application: WindowOutline.safe(window.application, limit: 72) ?? "App",
                                    title: WindowOutline.safe(window.title, limit: 140) ?? "",
                                    outline: "Text recognized on this Mac\n" + text, primary: true,
                                    partial: true, pictured: false)
        return clean.sensitive ? .redacted(context) : .ready(context, partial: true)
    }
}
#endif
