#if os(macOS) && canImport(FluidAudio)
import AVFoundation
import FluidAudio
@testable import AssistantUI
import XCTest

/// Opt-in integration check for a locally packaged model. Use short synthetic
/// clips only. No microphone permission, remote models or Tilo login are needed.
@MainActor
final class DesktopSpeechTests: XCTestCase {
    func testBundledDecoderWithSyntheticAudioBuffers() async throws {
        let environment = ProcessInfo.processInfo.environment
        guard let inputs = environment["TILO_TEST_SPEECH_CLIPS"],
              let pack = environment["TILO_TEST_SPEECH_MODELS"] else {
            throw XCTSkip("Set TILO_TEST_SPEECH_CLIPS and TILO_TEST_SPEECH_MODELS to local directories")
        }
        let folder = URL(filePath: inputs, directoryHint: .isDirectory)
        let model = URL(filePath: pack, directoryHint: .isDirectory)
        let clips = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "aiff" }.sorted { $0.lastPathComponent < $1.lastPathComponent }
        XCTAssertFalse(clips.isEmpty)
        var extended: [Float] = []
        for clip in clips {
            let input = try AVAudioFile(forReading: clip)
            let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: input.processingFormat, frameCapacity: 2048))
            let audio = VoiceSamples()
            var peak = 0.0
            while input.framePosition < input.length {
                try input.read(into: buffer, frameCount: buffer.frameCapacity)
                guard buffer.frameLength > 0 else { break }
                let (meter, full) = audio.append(buffer)
                XCTAssertFalse(full)
                peak = max(peak, meter)
            }
            XCTAssertGreaterThan(peak, 0)
            let words = try await DesktopDecoder.shared.text(for: audio.snapshot(), at: model)
            XCTAssertFalse(words.isEmpty, clip.lastPathComponent)
            let reference = clip.deletingPathExtension().appendingPathExtension("words")
            if FileManager.default.fileExists(atPath: reference.path) {
                for token in try String(contentsOf: reference, encoding: .utf8).split(separator: "\n") {
                    XCTAssertTrue(words.localizedCaseInsensitiveContains(String(token)), clip.lastPathComponent + " missed " + token)
                }
            }
            if clip.lastPathComponent.hasPrefix("en") {
                extended.append(contentsOf: audio.snapshot())
                extended.append(contentsOf: repeatElement(0, count: 8_000))
            }
            audio.discard()
            XCTAssertTrue(audio.snapshot().isEmpty)
        }
        if !extended.isEmpty {
            while extended.count < 16_000 * 34 { extended += extended }
            let reuse = BatchWindowReuseContext()
            let preview = try await DesktopDecoder.shared.text(for: Array(extended.prefix(16_000 * 27)), at: model, reuse: reuse)
            let final = try await DesktopDecoder.shared.text(for: Array(extended.prefix(16_000 * 34)), at: model, reuse: reuse)
            let stats = await reuse.statistics()
            XCTAssertFalse(preview.isEmpty)
            XCTAssertGreaterThan(final.count, preview.count)
            XCTAssertGreaterThan(stats.hits, 0)
        }
    }
}
#endif
