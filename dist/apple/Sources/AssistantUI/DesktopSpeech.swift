#if os(macOS)
import AVFoundation
import Foundation
import ShellWeb
#if canImport(FluidAudio)
import FluidAudio
import os
#endif

/// One press owns one recording. Neither decoder has a network fallback.
@MainActor
protocol DesktopRecording: AnyObject {
    var heard: (String) -> Void { get set }
    var level: (Double) -> Void { get set }
    var ended: () -> Void { get set }
    func start() async throws
    func finish() async throws -> String
    func cancel()
}

@MainActor
enum DesktopSpeech {
    static func make() -> any DesktopRecording {
        #if canImport(FluidAudio)
        if let url = Bundle.main.url(forResource: "ParakeetUltra", withExtension: nil) {
            return UltraRecording(directory: url)
        }
        #endif
        return SystemRecording()
    }

    static func message(for error: Error) -> String {
        if let issue = error as? Dictation.Problem, issue == .notAllowed {
            return "Allow microphone access in System Settings to talk to Tilo."
        }
        return "Dictation isn’t available on this Mac right now. You can still type."
    }
}

@MainActor
private final class SystemRecording: DesktopRecording {
    var heard: (String) -> Void = { _ in }
    var level: (Double) -> Void = { _ in }
    var ended: () -> Void = {}
    private let dictation = Dictation()
    private var cancelled = false

    func start() async throws {
        dictation.heard = { [weak self] in self?.heard($0) }
        dictation.ended = { [weak self] in self?.ended() }
        try await dictation.start()
        if cancelled || Task.isCancelled { dictation.stop(); throw CancellationError() }
    }

    func finish() async throws -> String {
        dictation.stop()
        return dictation.words
    }

    func cancel() {
        cancelled = true
        dictation.stop()
    }
}

#if canImport(FluidAudio)
/// Load only from the signed bundle. A short idle grace period avoids loading the
/// encoder for every follow-up while releasing its memory when the person moves on.
actor DesktopDecoder {
    static let shared = DesktopDecoder()
    private var model: Task<AsrManager, Error>?
    private var clear: Task<Void, Never>?

    private func ready(at url: URL) async throws -> AsrManager {
        if let model { return try await model.value }
        let loading = Task.detached(priority: .userInitiated) {
            let weights = try AsrModels.loadLocal(from: url, version: .ultra, encoderComputeUnits: .cpuAndGPU)
            let manager = AsrManager()
            try await manager.loadModels(weights)
            return manager
        }
        model = loading
        do { return try await loading.value } catch { model = nil; throw error }
    }

    func text(for samples: [Float], at url: URL, reuse: BatchWindowReuseContext? = nil) async throws -> String {
        clear?.cancel()
        defer {
            clear = Task { [weak self] in
                do { try await Task.sleep(for: .seconds(90)) } catch { return }
                await self?.unload()
            }
        }
        let manager = try await ready(at: url)
        try Task.checkCancellation()
        var state = try TdtDecoderState(decoderLayers: await manager.decoderLayerCount)
        let result = try await manager.transcribe(samples, decoderState: &state, reuse: reuse)
        return result.text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func unload() { model = nil }
}

/// The audio tap owns the converter. A bounded, mono sample buffer is the only
/// retained audio. It is discarded on cancellation and never touches the file system.
final class VoiceSamples: Sendable {
    private let converter = AudioConverter(sampleRate: 16_000)
    private let values = OSAllocatedUnfairLock(initialState: [Float]())
    private let maximum = 16_000 * 120

    func append(_ buffer: AVAudioPCMBuffer) -> (Double, Bool) {
        guard let sample = try? converter.resampleBuffer(buffer), !sample.isEmpty else { return (0, false) }
        let energy = sample.reduce(Float(0)) { $0 + $1 * $1 } / Float(sample.count)
        let full = values.withLock { stored in
            stored.append(contentsOf: sample.prefix(maximum - stored.count))
            return stored.count == maximum
        }
        return (min(1, sqrt(Double(energy)) * 8), full)
    }

    func snapshot() -> [Float] { values.withLock { $0 } }
    func discard() { values.withLock { $0 = [] } }
}

@MainActor
private final class UltraRecording: DesktopRecording {
    var heard: (String) -> Void = { _ in }
    var level: (Double) -> Void = { _ in }
    var ended: () -> Void = {}
    private let directory: URL
    private let engine = AVAudioEngine()
    private let audio = VoiceSamples()
    // Reuse completed windows within one recording only. Previews keep
    // progressing for the full recording, and the final pass gets all samples.
    private let reuse = BatchWindowReuseContext()
    private var partials: Task<Void, Never>?
    private var cancelled = false
    private var installed = false

    init(directory: URL) { self.directory = directory }

    func start() async throws {
        guard await AVAudioApplication.requestRecordPermission() else { throw Dictation.Problem.notAllowed }
        guard !cancelled, !Task.isCancelled else { throw CancellationError() }
        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.channelCount > 0, format.sampleRate > 0 else { throw Dictation.Problem.unavailable }
        Self.tap(input, format: format, samples: audio) { [weak self] value, full in
            Task { @MainActor in
                guard let self, self.installed else { return }
                self.level(value)
                if full { self.ended() }
            }
        }
        installed = true
        engine.prepare()
        do { try engine.start() } catch { cancel(); throw error }
        partials = Task { [weak self, directory, audio, reuse] in
            var previous = 0
            while !Task.isCancelled {
                do {
                    try await Task.sleep(for: .milliseconds(previous < 16_000 * 15 ? 520 : 900))
                    let samples = audio.snapshot()
                    guard samples.count >= previous + 6_400 else { continue }
                    previous = samples.count
                    let words = try await DesktopDecoder.shared.text(for: samples, at: directory, reuse: reuse)
                    guard !Task.isCancelled else { return }
                    self?.heard(words)
                } catch { return }
            }
        }
    }

    private nonisolated static func tap(_ input: AVAudioInputNode, format: AVAudioFormat, samples: VoiceSamples,
                                       meter: @escaping @Sendable (Double, Bool) -> Void) {
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in
            let sample = samples.append(buffer)
            meter(sample.0, sample.1)
        }
    }

    private func stop() {
        partials?.cancel()
        if installed {
            installed = false
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
        }
    }

    func finish() async throws -> String {
        stop()
        let samples = audio.snapshot()
        audio.discard()
        await partials?.value
        try Task.checkCancellation()
        guard !cancelled, samples.count > 2_400, samples.contains(where: { abs($0) > 0.003 }) else { return "" }
        return try await DesktopDecoder.shared.text(for: samples, at: directory, reuse: reuse)
    }

    func cancel() { cancelled = true; stop(); audio.discard() }
}
#endif
#endif
