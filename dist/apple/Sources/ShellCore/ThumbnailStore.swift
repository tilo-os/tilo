import CryptoKit
import Foundation

public final class ThumbnailStore: Sendable {
    public static let defaultLimit = 24, shared = ThumbnailStore()
    public static let thumbnailsDidForgetNotification = Notification.Name("so.tilo.assistant.thumbnails.forgotten")
    private static let ioQueue = DispatchQueue(label: "so.tilo.thumbnails", qos: .utility)
    private static let maxEncodedStemLength = 180, hashPrefix = "sha-", indexFilename = "index.json"

    public static var defaultDirectory: URL {
        (FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first ?? URL(filePath: NSTemporaryDirectory(), directoryHint: .isDirectory))
            .appending(path: "so.tilo.assistant", directoryHint: .isDirectory).appending(path: "thumbnails", directoryHint: .isDirectory)
    }

    public let directory: URL; public let limit: Int
    public init(directory: URL = ThumbnailStore.defaultDirectory, limit: Int = ThumbnailStore.defaultLimit) { self.directory = directory; self.limit = limit }

    public static func safeID(_ id: String) -> String {
        guard !id.isEmpty else { return "_" }
        let encoded = Data(id.utf8).base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        guard encoded.count > maxEncodedStemLength else { return encoded }
        return "\(hashPrefix)\(SHA256.hash(data: Data(id.utf8)).map { $0 < 16 ? "0" + String($0, radix: 16) : String($0, radix: 16) }.joined())"
    }

    public static func decodeSafeID(_ stem: String) -> String? {
        guard !stem.isEmpty, stem != "_", !stem.hasPrefix(hashPrefix) else { return nil }
        var b64 = stem.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
        let rem = b64.count % 4; guard rem != 1 else { return nil }; if rem > 0 { b64 += String(repeating: "=", count: 4 - rem) }
        return Data(base64Encoded: b64).flatMap { String(data: $0, encoding: .utf8) }
    }

    public func url(for id: String) -> URL { directory.appending(path: "\(Self.safeID(id)).png") }

    public func save(id: String, data: Data) {
        guard !data.isEmpty else { return }
        let (dir, stem, cap) = (directory, Self.safeID(id), limit), target = dir.appending(path: "\(stem).png")
        Self.ioQueue.async {
            let fm = FileManager.default
            try? fm.createDirectory(at: dir, withIntermediateDirectories: true)
            try? data.write(to: target, options: .atomic); try? fm.setAttributes([.modificationDate: Date()], ofItemAtPath: target.path)
            if stem.hasPrefix(Self.hashPrefix) { var idx = Self.readIndexLocked(in: dir); if idx[stem] != id { idx[stem] = id; Self.writeIndexLocked(idx, in: dir) } }
            Self.pruneLocked(in: dir, limit: cap)
        }
    }

    public func loadData(id: String) -> Data? { let t = url(for: id); return Self.ioQueue.sync { try? Data(contentsOf: t) } }
    public func loadAllData() -> [String: Data] {
        let dir = directory
        return Self.ioQueue.sync {
            let idx = Self.readIndexLocked(in: dir); var out: [String: Data] = [:]
            for file in Self.pngFiles(in: dir) {
                let stem = file.deletingPathExtension().lastPathComponent
                if let id = stem.hasPrefix(Self.hashPrefix) ? idx[stem] : Self.decodeSafeID(stem), let d = try? Data(contentsOf: file), !d.isEmpty { out[id] = d }
            }
            return out
        }
    }

    public func wipe(ids: some Sequence<String>) {
        let stems = Set(ids.map(Self.safeID)); guard !stems.isEmpty else { return }; let dir = directory
        Self.ioQueue.async {
            let fm = FileManager.default, hashed = stems.filter { $0.hasPrefix(Self.hashPrefix) }
            for s in stems { try? fm.removeItem(at: dir.appending(path: "\(s).png")) }
            if !hashed.isEmpty { var idx = Self.readIndexLocked(in: dir); hashed.forEach { idx.removeValue(forKey: $0) }; Self.writeIndexLocked(idx, in: dir) }
        }
    }

    public func removeAll(notify: Bool = true) {
        let dir = directory; Self.ioQueue.async { try? FileManager.default.removeItem(at: dir) }
        if notify { NotificationCenter.default.post(name: Self.thumbnailsDidForgetNotification, object: self) }
    }
    public func prune() { let (dir, cap) = (directory, limit); Self.ioQueue.async { Self.pruneLocked(in: dir, limit: cap) } }
    public func flush() async { await withCheckedContinuation { c in Self.ioQueue.async { c.resume() } } }

    private static func pngFiles(in dir: URL) -> [URL] {
        ((try? FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey], options: [.skipsHiddenFiles])) ?? []).filter { $0.pathExtension.lowercased() == "png" }
    }
    private static func readIndexLocked(in dir: URL) -> [String: String] {
        (try? Data(contentsOf: dir.appending(path: indexFilename))).flatMap { try? JSONDecoder().decode([String: String].self, from: $0) } ?? [:]
    }
    private static func writeIndexLocked(_ index: [String: String], in dir: URL) {
        let url = dir.appending(path: indexFilename)
        if index.isEmpty { try? FileManager.default.removeItem(at: url); return }
        if let d = try? JSONEncoder().encode(index) { try? d.write(to: url, options: .atomic) }
    }
    private static func pruneLocked(in dir: URL, limit: Int) {
        guard limit > 0 else { return }; let pngs = pngFiles(in: dir); guard pngs.count > limit else { return }
        let modDate: (URL) -> Date = { (try? $0.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast }
        let sorted = pngs.sorted { modDate($0) > modDate($1) }; var removedHashed = false
        for stale in sorted.dropFirst(limit) { if stale.deletingPathExtension().lastPathComponent.hasPrefix(hashPrefix) { removedHashed = true }; try? FileManager.default.removeItem(at: stale) }
        if removedHashed { let kept = Set(sorted.prefix(limit).map { $0.deletingPathExtension().lastPathComponent }); writeIndexLocked(readIndexLocked(in: dir).filter { kept.contains($0.key) }, in: dir) }
    }
}
