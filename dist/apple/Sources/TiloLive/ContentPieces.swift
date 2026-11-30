import Foundation

/// A file's content on its way into the person's workspace.
///
/// Tilo's page hands a native app that holds it as its person's device a way to put one file
/// into the content store of the workspace the page is in: `begin` with the file's size,
/// `append` a piece at the offset the piece before it ended, `finish` for what the workspace
/// keeps the file under. Every step goes through the session the page holds, as the person on
/// this device, and the engine's script takes a step only with the pass this engine made.
/// A file is never whole in the page or in this app: whoever sends one reads it a piece at a
/// time. Nothing of a piece is kept here or said anywhere.
extension TiloEngine {
    /// The most bytes one piece carries: what one frame of the page's session takes.
    public static let mostPieceBytes = 384 * 1024

    /// How long one step may go unanswered: a piece crosses to the person's server.
    private static let putPatience = Duration.seconds(60)

    private func put(_ step: String, _ of: [String: Any] = [:]) async throws -> JSON {
        try await ask("return globalThis.__tiloLive.put(given, step, of)", patience: TiloEngine.putPatience,
                      ["given": pass, "step": step, "of": of])
    }

    /// Whether this page hands the app a way to put a file into its workspace. The page of a
    /// site whose code is older hands none, and neither does a page that hands a native app
    /// nothing at all. Nobody's server is asked.
    public func putIsOffered() async throws -> Bool {
        do {
            _ = try await put("offered")
            return true
        } catch Problem.refused(code: "unknown_action", reason: _) {
            return false
        } catch Problem.refused(code: "unavailable", reason: _) {
            return false
        }
    }

    /// Begin one file of `size` bytes and answer what its pieces are appended to. A file
    /// larger than a message may carry is refused here, by its size alone, with the page's
    /// own sentence (`invalid_request`): none of it crossed.
    public func putBegin(size: Int) async throws -> Int {
        guard let upload = try await put("begin", ["size": size])["upload"]?.number else { throw Problem.noAnswer }
        return Int(upload)
    }

    /// Append one piece, `mostPieceBytes` at most, at the offset the piece before it ended.
    public func putAppend(_ piece: Data, to upload: Int, at offset: Int) async throws {
        let answer = try await put("append", ["upload": upload, "offset": offset, "piece": piece.base64EncodedString()])
        guard answer["written"]?.number != nil else { throw Problem.noAnswer }
    }

    /// End the file and answer what the workspace keeps it under: the name alone, as a
    /// message names a file it carries (the page says it as `tilo.content:<name>`).
    public func putFinish(_ upload: Int) async throws -> String {
        guard let content = try await put("finish", ["upload": upload])["content"]?.string else { throw Problem.noAnswer }
        let address = "tilo.content:"
        let kept = content.hasPrefix(address) ? String(content.dropFirst(address.count)) : content
        guard !kept.isEmpty else { throw Problem.noAnswer }
        return kept
    }

    public func putMany(_ files: [Data]) async throws -> [String] {
        guard !files.isEmpty else { return [] }
        guard let list = try await put("many", ["files": files.map { $0.base64EncodedString() }])["contents"]?.array,
              list.count == files.count
        else { throw Problem.noAnswer }
        return try list.map { item in
            guard let raw = item.string else { throw Problem.noAnswer }
            let hash = raw.hasPrefix("tilo.content:") ? String(raw.dropFirst(13)) : raw
            guard !hash.isEmpty else { throw Problem.noAnswer }
            return hash
        }
    }

    public func writeWorkspaceTextFile(folder: String, name: String, text: String, replace: Bool = true) async throws {
        let answer = try await ask("return globalThis.__tiloLive.files(given, action, argument)", patience: .seconds(60),
                                   ["given": pass, "action": "write-file", "argument": ["folder": folder, "name": name, "text": text, "replace": replace]])
        _ = try unwrapEnvelope(answer, as: JSON.self)
    }

    public struct WorkspaceFileEntry: Sendable, Equatable {
        public let contentHash, dir, name: String
        public init(contentHash: String, dir: String, name: String) { self.contentHash = contentHash; self.dir = dir; self.name = name }
    }

    public func commitWorkspaceFiles(_ entries: [WorkspaceFileEntry], onProgress: (@MainActor (Int, Int) -> Void)? = nil) async throws {
        guard !entries.isEmpty else { return }
        var offset = 0
        while offset < entries.count {
            let end = min(offset + 120, entries.count)
            let batch = entries[offset..<end].map { entry in
                ["content": entry.contentHash.hasPrefix("tilo.content:") ? entry.contentHash : "tilo.content:\(entry.contentHash)",
                 "dir": entry.dir, "name": entry.name]
            }
            let data = try JSONSerialization.data(withJSONObject: batch, options: [])
            let upload = try await putBegin(size: data.count)
            for pos in stride(from: 0, to: data.count, by: Self.mostPieceBytes) {
                try await putAppend(data.subdata(in: pos..<min(pos + Self.mostPieceBytes, data.count)), to: upload, at: pos)
            }
            let listBlob = try await putFinish(upload)
            for attempt in 0..<2 {
                do {
                    let answer = try await ask("return globalThis.__tiloLive.files(given, action, argument)", patience: .seconds(90),
                                               ["given": pass, "action": "open", "argument": ["files": "tilo.content:\(listBlob)"]])
                    _ = try unwrapEnvelope(answer, as: JSON.self)
                    break
                } catch let error as Problem where attempt == 0 && isRetryableTreeCommitError(error) {
                    try? await Task.sleep(for: .seconds(1))
                }
            }
            offset = end
            onProgress?(offset, entries.count)
        }
    }

    private func isRetryableTreeCommitError(_ error: Problem) -> Bool {
        if case .noAnswer = error { return true }
        if case .refused(let code, _) = error { return ["unavailable", "unanswered", "timeout"].contains(code) }
        return false
    }
}
