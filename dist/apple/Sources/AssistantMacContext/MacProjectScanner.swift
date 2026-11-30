#if os(macOS)
import Foundation
import TiloLive

/// Discovers active local software/work projects on macOS and syncs clean trees into Tilo Files.
public enum MacProjectScanner {
    public struct DiscoveredProject: Sendable, Equatable, Identifiable {
        public let id, name, displayPath, folder, branch, remoteURL, readmeExcerpt: String
        public let localURL: URL
        public let isGitRepo: Bool
        public let stack, recentCommits: [String]
        public let dirtyFiles, unpushedCommits, cleanFileCount, cleanBytes: Int
        public let modifiedAt: Date

        public var recommendedMigration: String {
            if !remoteURL.isEmpty && dirtyFiles == 0 && unpushedCommits == 0 { return "git-remote" }
            if cleanFileCount > 0 && cleanBytes <= maxUploadTotalBytes { return "upload-files" }
            return remoteURL.isEmpty ? "keep-local" : "git-remote"
        }

        public func toPayload() -> DeviceFileProjectPayload {
            DeviceFileProjectPayload(
                name: MacContextScrubber.cleanText(name, maxChars: 90), kind: isGitRepo ? "git-repo" : "folder",
                folder: MacContextScrubber.cleanText(folder, maxChars: 40),
                modifiedIso: modifiedAt > .distantPast ? MacIO.iso(modifiedAt) : "",
                detail: remoteURL.isEmpty ? stack.joined(separator: ", ") : remoteURL,
                branch: MacContextScrubber.cleanText(branch, maxChars: 60), remoteUrl: MacContextScrubber.cleanText(remoteURL, maxChars: 120),
                stack: Array(stack.prefix(6)), dirtyFiles: dirtyFiles, unpushedCommits: unpushedCommits,
                cleanFileCount: cleanFileCount, cleanBytes: cleanBytes, readmeExcerpt: readmeExcerpt,
                recentCommits: Array(recentCommits.prefix(8)), localPath: MacContextScrubber.cleanText(displayPath, maxChars: 120)
            )
        }
    }

    public struct MigrationOutcome: Sendable, Equatable {
        public let projectName, workspaceFolder: String
        public let totalFiles, uploadedFiles, reusedFiles, uploadedBytes, skippedFiles: Int
        public let truncated: Bool
    }

    public struct CachedFileBlob: Codable, Sendable, Equatable {
        public let size: Int
        public let mtimeMs: Int64
        public let blobHash: String
        public init(size: Int, mtimeMs: Int64, blobHash: String) { self.size = size; self.mtimeMs = mtimeMs; self.blobHash = blobHash }
    }

    public struct CleanFileEntry: Sendable, Equatable {
        public let relativePath: String
        public let url: URL
        public let size: Int
        public let mtimeMs: Int64
    }

    public static let excludedDirectoryNames: Set<String> = [
        ".git", ".hg", ".svn", "target", "node_modules", ".build", ".swiftpm", "dist", "build", "out", ".next", ".nuxt", ".turbo", ".cache",
        ".venv", "venv", "__pycache__", ".pytest_cache", ".mypy_cache", "DerivedData", "Pods", ".gradle", ".idea", "vendor", "tmp", ".tmp",
        "coverage", ".parcel-cache", ".svelte-kit", ".output",
    ]
    public static let excludedFileExtensions: Set<String> = [
        "pem", "key", "p12", "pfx", "jks", "keystore", "kdbx", "age", "gpg", "dmg", "pkg", "iso", "zip", "tar", "gz", "bz2", "xz", "7z",
        "sqlite", "sqlite3", "db", "db-wal", "db-shm", "exe", "dylib", "so", "dll", "a", "o", "wasm", "mov", "mp4",
    ]
    public static let maxUploadFiles = 2500
    public static let maxSingleFileBytes = 10 * 1024 * 1024
    public static let maxUploadTotalBytes = 150 * 1024 * 1024
    public static let uploadConcurrency = 4
    private static let putManyBatchBytes = 160 * 1024, putManyBatchFiles = 96, directWriteTextLimit = 240 * 1024
    private static let gitEnv = ["PATH": "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin", "GIT_TERMINAL_PROMPT": "0", "GIT_OPTIONAL_LOCKS": "0"]

    private static let stackMarkers: [(file: String, label: String?)] = [
        (".obsidian", "Obsidian"), ("Cargo.toml", "Rust"), ("Package.swift", "Swift"), ("tsconfig.json", "TypeScript"), ("package.json", "JavaScript"),
        ("pyproject.toml", "Python"), ("requirements.txt", "Python"), ("go.mod", "Go"), ("mix.exs", "Elixir"), ("composer.json", "PHP"),
        ("build.zig", "Zig"), ("flake.nix", "Nix"), ("pom.xml", "Java"), ("build.gradle", "Java/Kotlin"), ("build.gradle.kts", "Kotlin"),
        ("Dockerfile", "Docker"), ("docker-compose.yml", "Docker"), ("Chart.yaml", "Helm"), ("Gemfile", "Ruby"), ("CMakeLists.txt", "C/C++"),
        ("terraform.tf", "Terraform"), ("Makefile", nil),
    ]

    public static func isSensitiveOrExcludedFile(_ url: URL) -> Bool {
        let low = url.lastPathComponent.lowercased()
        let exact: Set<String> = [".env", ".ds_store", ".localized", ".npmrc", ".netrc", ".git-credentials", "id_ed25519", "id_rsa", "id_ecdsa"]
        if exact.contains(low) || low.hasPrefix(".env.") || low.hasSuffix(".env") || low.hasPrefix("id_ed25519.") || low.hasPrefix("id_rsa.") { return true }
        return ["secret", "credential", "private_key", "private-key", "password"].contains(where: low.contains) || excludedFileExtensions.contains(url.pathExtension.lowercased())
    }

    public static func scanProjects(homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser, runGitCLI: Bool = true) -> [DiscoveredProject] {
        let fm = FileManager.default, dirKeys: [URLResourceKey] = [.isDirectoryKey, .contentModificationDateKey]
        var candidates: [(url: URL, name: String, folder: String, modDate: Date)] = [], seen: Set<String> = []
        func consider(_ dir: URL, _ name: String, _ folder: String, force: Bool = false) {
            let std = dir.standardizedFileURL.path
            guard seen.insert(std).inserted, let v = try? dir.resourceValues(forKeys: Set(dirKeys)), v.isDirectory == true else { return }
            if force || fm.fileExists(atPath: dir.appendingPathComponent(".git").path) || hasProjectManifest(in: dir) {
                candidates.append((dir, name, folder, v.contentModificationDate ?? .distantPast))
            }
        }
        let scanGroups: [([String], Bool, Int)] = [
            (["dev", "Developer", "Projects", "Code", "Work", "src", "repos", "workspace", "workspaces", "git", "github", "gitlab"], true, 80),
            (["Documents", "Desktop"], false, 60),
        ]
        for (roots, recurse, cap) in scanGroups {
            for rootName in roots {
                let rootURL = homeDirectory.appendingPathComponent(rootName, isDirectory: true)
                for child in ((try? fm.contentsOfDirectory(at: rootURL, includingPropertiesForKeys: dirKeys, options: [.skipsHiddenFiles])) ?? []).prefix(cap) {
                    if recurse, (try? child.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true,
                       !fm.fileExists(atPath: child.appendingPathComponent(".git").path), !hasProjectManifest(in: child) {
                        for nested in ((try? fm.contentsOfDirectory(at: child, includingPropertiesForKeys: dirKeys, options: [.skipsHiddenFiles])) ?? []).prefix(30) {
                            consider(nested, "\(child.lastPathComponent)/\(nested.lastPathComponent)", rootName)
                        }
                    } else { consider(child, child.lastPathComponent, rootName) }
                }
            }
        }
        for recent in discoverToolWorkspaces(homeDirectory: homeDirectory) { consider(recent.url, recent.name, recent.source, force: recent.forceInclude) }
        return candidates.sorted { $0.modDate > $1.modDate }.prefix(40).map {
            inspectProjectDirectory($0.url, displayName: $0.name, folder: $0.folder, modifiedAt: $0.modDate, homeDirectory: homeDirectory, runGitCLI: runGitCLI)
        }
    }

    public static func inspectFolder(_ url: URL, homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser, runGitCLI: Bool = true) -> DiscoveredProject {
        let std = url.standardizedFileURL, mod = (try? std.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? Date()
        return inspectProjectDirectory(std, displayName: std.lastPathComponent, folder: std.deletingLastPathComponent().lastPathComponent, modifiedAt: mod, homeDirectory: homeDirectory, runGitCLI: runGitCLI)
    }

    private static func inspectProjectDirectory(_ dir: URL, displayName: String, folder: String, modifiedAt: Date, homeDirectory: URL, runGitCLI: Bool) -> DiscoveredProject {
        let std = dir.standardizedFileURL.path, home = homeDirectory.standardizedFileURL.path
        let rel = std.hasPrefix(home) ? "~" + String(std.dropFirst(home.count)) : std
        let gitDir = dir.appendingPathComponent(".git"), isGit = FileManager.default.fileExists(atPath: gitDir.path)
        let listed = enumerateCleanFileEntries(in: dir, isGitRepo: isGit, runGitCLI: runGitCLI)
        let git = (isGit && runGitCLI) ? inspectGitCLI(at: dir) : (0, 0, [String]())
        return DiscoveredProject(
            id: rel, name: displayName, displayPath: rel, folder: folder, branch: isGit ? parseGitBranch(gitDir) : "",
            remoteURL: isGit ? MacContextScraper.parseGitRemoteSlug(gitDir.appendingPathComponent("config")) : "",
            readmeExcerpt: readScrubbedReadme(in: dir), localURL: dir, isGitRepo: isGit, stack: detectStack(in: dir),
            recentCommits: git.2, dirtyFiles: git.0, unpushedCommits: git.1, cleanFileCount: listed.files.count,
            cleanBytes: listed.files.reduce(0) { $0 + $1.size }, modifiedAt: modifiedAt
        )
    }

    static func discoverToolWorkspaces(homeDirectory: URL) -> [(url: URL, name: String, source: String, forceInclude: Bool)] {
        let fm = FileManager.default, homeStd = homeDirectory.standardizedFileURL.path, isRealHome = homeStd.hasPrefix("/Users/")
        var out: [(URL, String, String, Bool)] = []
        func add(_ raw: String, _ src: String, force: Bool = false) {
            let s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            let url: URL
            if s.hasPrefix("file://"), let u = URL(string: s), u.isFileURL { url = u.standardizedFileURL }
            else if s.hasPrefix("/") { url = URL(fileURLWithPath: s).standardizedFileURL } else { return }
            let p = url.path
            var isDir: ObjCBool = false
            guard p != homeStd, p != "/", !["/System", "/Library", "/usr"].contains(where: p.hasPrefix),
                  !(isRealHome && ["/tmp", "/var", "/private/tmp", "/private/var"].contains(where: p.hasPrefix)),
                  fm.fileExists(atPath: p, isDirectory: &isDir), isDir.boolValue else { return }
            out.append((url, url.lastPathComponent, src, force))
        }
        if let v = MacIO.readJSON(homeDirectory.appendingPathComponent("Library/Application Support/obsidian/obsidian.json"))?["vaults"] as? [String: Any] {
            for case let d as [String: Any] in v.values { if let p = d["path"] as? String { add(p, "Obsidian", force: true) } }
        }
        if let p = MacIO.readJSON(homeDirectory.appendingPathComponent(".claude.json"))?["projects"] as? [String: Any] { p.keys.prefix(40).forEach { add($0, "Claude Code") } }
        for (lbl, rel) in [("VS Code", "Library/Application Support/Code/User/globalStorage/storage.json"), ("Cursor", "Library/Application Support/Cursor/User/globalStorage/storage.json"), ("Windsurf", "Library/Application Support/Windsurf/User/globalStorage/storage.json")] {
            guard let root = MacIO.readJSON(homeDirectory.appendingPathComponent(rel)) else { continue }
            ((root["profileAssociations"] as? [String: Any])?["workspaces"] as? [String: Any])?.keys.prefix(40).forEach { add($0, lbl) }
            ((root["backupWorkspaces"] as? [String: Any])?["folders"] as? [[String: Any]])?.prefix(20).compactMap { $0["folderUri"] as? String }.forEach { add($0, lbl) }
        }
        return out
    }

    static func hasProjectManifest(in dir: URL) -> Bool { stackMarkers.contains { FileManager.default.fileExists(atPath: dir.appendingPathComponent($0.file).path) } }

    public static func detectStack(in dir: URL) -> [String] {
        let fm = FileManager.default
        var found: [String] = []
        for (file, lbl) in stackMarkers where lbl != nil && fm.fileExists(atPath: dir.appendingPathComponent(file).path) && !found.contains(lbl!) { found.append(lbl!) }
        if !found.contains("Swift"), ((try? fm.contentsOfDirectory(atPath: dir.path)) ?? []).contains(where: { $0.hasSuffix(".xcodeproj") || $0.hasSuffix(".xcworkspace") }) { found.append("Swift") }
        return found
    }

    static func parseGitBranch(_ gitDir: URL) -> String {
        guard let t = try? String(contentsOf: gitDir.appendingPathComponent("HEAD"), encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines) else { return "" }
        return t.hasPrefix("ref: refs/heads/") ? String(t.dropFirst(16)) : String(t.prefix(10))
    }

    static func readScrubbedReadme(in dir: URL) -> String {
        func readCondensed(_ relPath: String, maxChars: Int) -> String? {
            guard let fh = try? FileHandle(forReadingFrom: dir.appendingPathComponent(relPath)) else { return nil }
            defer { try? fh.close() }
            guard let data = try? fh.read(upToCount: 16_384), let text = String(data: data, encoding: .utf8) else { return nil }
            let s = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty && !$0.hasPrefix("![") && !$0.hasPrefix("[![") }.prefix(16).joined(separator: " ")
            return MacContextScrubber.cleanMessageSnippet(s, maxChars: maxChars)
        }
        var parts: [String] = []
        for name in ["README.md", "readme.md", "README.MD", "README.txt", "README"] {
            if let snippet = readCondensed(name, maxChars: 520), !snippet.isEmpty {
                parts.append(snippet)
                break
            }
        }
        for planFile in ["ROADMAP.md", "PLAN.md", "GOALS.md", "TODO.md", "docs/ROADMAP.md", "docs/PLAN.md"] {
            if let snippet = readCondensed(planFile, maxChars: 340), !snippet.isEmpty {
                parts.append("Plan (\(planFile)): \(snippet)")
                break
            }
        }
        guard !parts.isEmpty else { return "" }
        return MacContextScrubber.cleanText(parts.joined(separator: " | "), maxChars: 900)
    }

    public static func enumerateCleanFiles(in dir: URL, maxFiles: Int = maxUploadFiles, maxTotalBytes: Int = maxUploadTotalBytes, isGitRepo: Bool = false, runGitCLI: Bool = false) -> [(relativePath: String, url: URL, size: Int)] {
        enumerateCleanFileEntries(in: dir, maxFiles: maxFiles, maxTotalBytes: maxTotalBytes, isGitRepo: isGitRepo, runGitCLI: runGitCLI).files.map { ($0.relativePath, $0.url, $0.size) }
    }

    public static func enumerateCleanFileEntries(in dir: URL, maxFiles: Int = maxUploadFiles, maxTotalBytes: Int = maxUploadTotalBytes, isGitRepo: Bool = false, runGitCLI: Bool = false) -> (files: [CleanFileEntry], truncated: Bool) {
        let basePath = dir.standardizedFileURL.path, fileKeys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey, .contentModificationDateKey]
        var results: [CleanFileEntry] = [], totalBytes = 0, truncated = false
        func add(_ rel: String, _ url: URL, _ vals: URLResourceValues?) -> Bool {
            guard vals?.isRegularFile == true, vals?.isSymbolicLink != true, !isSensitiveOrExcludedFile(url) else { return true }
            let sz = vals?.fileSize ?? 0
            guard sz > 0, sz <= maxSingleFileBytes else { return true }
            if totalBytes + sz > maxTotalBytes || results.count >= maxFiles { truncated = true; return false }
            results.append(CleanFileEntry(relativePath: rel, url: url, size: sz, mtimeMs: Int64((vals?.contentModificationDate ?? .distantPast).timeIntervalSince1970 * 1000)))
            totalBytes += sz; return true
        }
        if isGitRepo && runGitCLI, let r = MacIO.runProcess("/usr/bin/git", args: ["-C", dir.path, "ls-files", "-z", "--cached", "--others", "--exclude-standard"], env: gitEnv), r.status == 0 {
            for slice in r.data.split(separator: 0) {
                guard let rel = String(data: slice, encoding: .utf8), !rel.isEmpty,
                      !rel.split(separator: "/").dropLast().contains(where: { excludedDirectoryNames.contains(String($0)) }) else { continue }
                let u = dir.appendingPathComponent(rel).standardizedFileURL
                if u.path.hasPrefix(basePath + "/"), !add(rel, u, try? u.resourceValues(forKeys: fileKeys)) { break }
            }
            return (results, truncated)
        }
        guard let en = FileManager.default.enumerator(at: dir, includingPropertiesForKeys: Array(fileKeys) + [.isDirectoryKey], options: [.skipsPackageDescendants]) else { return ([], false) }
        while let next = en.nextObject() as? URL {
            let v = try? next.resourceValues(forKeys: fileKeys.union([.isDirectoryKey]))
            if v?.isSymbolicLink == true { en.skipDescendants(); continue }
            if v?.isDirectory == true { let n = next.lastPathComponent; if excludedDirectoryNames.contains(n) || (n.hasPrefix(".") && n != ".github") { en.skipDescendants() }; continue }
            let full = next.standardizedFileURL.path
            if full.hasPrefix(basePath + "/"), !add(String(full.dropFirst(basePath.count + 1)), next, v) { break }
        }
        return (results, truncated)
    }

    private static func inspectGitCLI(at dir: URL) -> (dirty: Int, unpushed: Int, commits: [String]) {
        func git(_ args: [String]) -> String? {
            guard let r = MacIO.runProcess("/usr/bin/git", args: ["-C", dir.path] + args, env: gitEnv, timeout: 1.5), r.status == 0 else { return nil }
            return String(data: r.data, encoding: .utf8)
        }
        let porcelainLines = (git(["status", "--porcelain"]) ?? "").split(whereSeparator: \.isNewline)
        let dirty = porcelainLines.count
        let untracked = porcelainLines.filter { $0.hasPrefix("??") }.count
        let trackedDirty = max(0, dirty - untracked)
        let unpushed = Int(git(["rev-list", "--count", "@{u}..HEAD"])?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") ?? 0
        var commits = (git(["log", "-n", "10", "--pretty=format:%s"]) ?? "").split(whereSeparator: \.isNewline)
            .compactMap { MacContextScrubber.cleanMessageSnippet(String($0), maxChars: 140) }
        // Operational momentum: 7d vs prior-7d commit velocity, dirty tracked vs untracked breakdown, and branches.
        let nowSec = Date().timeIntervalSince1970, weekAgo = nowSec - 7 * 86_400, twoWeeksAgo = nowSec - 14 * 86_400
        var last7 = 0, prev7 = 0
        for raw in (git(["log", "--since=14 days ago", "--pretty=format:%ct"]) ?? "").split(whereSeparator: \.isNewline) {
            if let ts = Double(raw.trimmingCharacters(in: .whitespaces)) {
                if ts >= weekAgo { last7 += 1 } else if ts >= twoWeeksAgo { prev7 += 1 }
            }
        }
        let branches = (git(["branch", "--format=%(refname:short)"]) ?? "").split(whereSeparator: \.isNewline)
            .map { MacContextScrubber.cleanText(String($0), maxChars: 36) }.filter { !$0.isEmpty }
        var meta: [String] = []
        if last7 > 0 || prev7 > 0 { meta.append("velocity \(last7)/7d vs \(prev7) prev-7d") }
        if dirty > 0 {
            meta.append("dirty=\(dirty) (\(trackedDirty) tracked, \(untracked) untracked)")
            if trackedDirty > 0, let stat = git(["diff", "--shortstat"])?.trimmingCharacters(in: .whitespacesAndNewlines), !stat.isEmpty {
                meta.append("diff: \(MacContextScrubber.cleanText(stat, maxChars: 80))")
            }
        }
        if branches.count > 1 { meta.append("\(branches.count) branches: \(branches.prefix(4).joined(separator: ", "))") }
        if !meta.isEmpty { commits.insert("[git-ops: \(meta.joined(separator: "; "))]", at: 0) }
        return (dirty, unpushed, commits)
    }

    public static func workspaceFolderName(for projectName: String) -> String {
        let c = projectName.replacingOccurrences(of: "/", with: "-").replacingOccurrences(of: "\\", with: "-").trimmingCharacters(in: .whitespacesAndNewlines)
        return (c.isEmpty || c == "." || c == "..") ? "Project" : c
    }

    @MainActor
    public static func syncProjectToWorkspaceFiles(
        _ project: DiscoveredProject, through engine: TiloEngine,
        cachedBlobs: [String: CachedFileBlob] = [:], onProgress: (@MainActor (Int, Int, String) -> Void)? = nil
    ) async throws -> (outcome: MigrationOutcome, updatedCache: [String: CachedFileBlob]) {
        let supportsPut = (try? await engine.putIsOffered()) ?? false
        onProgress?(0, max(project.cleanFileCount, 1), "Scanning clean project files…")
        let isGit = project.isGitRepo, rootURL = project.localURL
        let listed = await Task.detached(priority: .utility) { enumerateCleanFileEntries(in: rootURL, maxFiles: maxUploadFiles, maxTotalBytes: maxUploadTotalBytes, isGitRepo: isGit, runGitCLI: isGit) }.value
        try Task.checkCancellation()
        guard !listed.files.isEmpty else { throw TiloEngine.Problem.refused(code: "empty", reason: "No clean source files were found in \(project.name).") }
        let rootFolder = "Projects/\(workspaceFolderName(for: project.name))"
        func directFallback() async throws -> (MigrationOutcome, [String: CachedFileBlob]) {
            try await syncViaDirectTextWrites(project: project, rootFolder: rootFolder, files: listed.files, truncated: listed.truncated, cachedBlobs: cachedBlobs, engine: engine, onProgress: onProgress)
        }
        guard supportsPut else { return try await directFallback() }

        let total = listed.files.count
        var nextCache: [String: CachedFileBlob] = [:], treeEntries: [TiloEngine.WorkspaceFileEntry] = []
        var smallFiles: [CleanFileEntry] = [], largeFiles: [CleanFileEntry] = []
        var reused = 0, uploaded = 0, uploadedBytes = 0, skipped = 0
        for item in listed.files {
            if let p = cachedBlobs[item.relativePath], p.size == item.size, p.mtimeMs == item.mtimeMs, !p.blobHash.isEmpty, p.blobHash != "written" {
                reused += 1; nextCache[item.relativePath] = p; treeEntries.append(makeEntry(rootFolder, item.relativePath, p.blobHash))
            } else if item.size <= putManyBatchBytes / 2 { smallFiles.append(item) } else { largeFiles.append(item) }
        }
        var done = reused
        onProgress?(done, total, (smallFiles.isEmpty && largeFiles.isEmpty) ? "All \(total) files unchanged — verifying Tilo Files…" : "Uploading \(done)/\(total) files…")
        func record(_ item: CleanFileEntry, _ hash: String) {
            uploaded += 1; uploadedBytes += item.size
            nextCache[item.relativePath] = CachedFileBlob(size: item.size, mtimeMs: item.mtimeMs, blobHash: hash)
            treeEntries.append(makeEntry(rootFolder, item.relativePath, hash))
        }

        var putManyOK = true, putManyFails = 0, firstErr: Error?, sc = 0
        while sc < smallFiles.count {
            try Task.checkCancellation()
            var bItems: [CleanFileEntry] = [], bDatas: [Data] = [], bBytes = 0
            while sc < smallFiles.count && bItems.count < putManyBatchFiles {
                let c = smallFiles[sc]; if !bItems.isEmpty && bBytes + c.size > putManyBatchBytes { break }; sc += 1
                guard let d = try? Data(contentsOf: c.url), d.count == c.size else { done += 1; skipped += 1; continue }
                bItems.append(c); bDatas.append(d); bBytes += d.count
            }
            guard !bItems.isEmpty else { continue }
            if putManyOK {
                do {
                    for (it, h) in zip(bItems, try await engine.putMany(bDatas)) { done += 1; record(it, h) }
                    putManyFails = 0; onProgress?(done, total, "Uploading \(done)/\(total) files…"); continue
                } catch TiloEngine.Problem.refused(code: "unknown_action", reason: _) { putManyOK = false }
                catch {
                    if firstErr == nil { firstErr = error }; putManyFails += 1
                    if uploaded == 0 && reused == 0 && isPutUnsupportedError(error) { return try await directFallback() }
                    if putManyFails >= 2 { putManyOK = false }
                }
            }
            largeFiles.append(contentsOf: bItems)
        }

        var cursor = 0, singleFails = 0
        while cursor < largeFiles.count {
            try Task.checkCancellation()
            let wave = Array(largeFiles[cursor..<min(cursor + uploadConcurrency, largeFiles.count)]); cursor += wave.count
            for task in wave.map({ item in Task { @MainActor in (item, await uploadSingleFile(item, through: engine)) } }) {
                let (item, res) = await task.value; done += 1
                if let h = res.hash { singleFails = 0; record(item, h) }
                else { if firstErr == nil { firstErr = res.error }; singleFails += 1; skipped += 1 }
            }
            onProgress?(done, total, "Uploading \(done)/\(total) files…")
            if uploaded == 0 && reused == 0 && singleFails >= uploadConcurrency {
                if let e = firstErr, isPutUnsupportedError(e) { return try await directFallback() }; break
            }
        }
        try Task.checkCancellation()
        guard !treeEntries.isEmpty else {
            throw TiloEngine.Problem.refused(code: "upload-failed", reason: firstErr.map { "Could not upload files from \(project.name): \($0.localizedDescription)" } ?? "Could not upload any files from \(project.name).")
        }
        onProgress?(total, total, "Writing 0/\(treeEntries.count) files into Tilo Files (\(rootFolder))…")
        try await engine.commitWorkspaceFiles(treeEntries) { w, n in onProgress?(total, total, "Writing \(w)/\(n) files into Tilo Files (\(rootFolder))…") }
        return (MigrationOutcome(projectName: project.name, workspaceFolder: rootFolder, totalFiles: treeEntries.count, uploadedFiles: uploaded, reusedFiles: reused, uploadedBytes: uploadedBytes, skippedFiles: skipped, truncated: listed.truncated), nextCache)
    }

    @MainActor
    private static func syncViaDirectTextWrites(
        project: DiscoveredProject, rootFolder: String, files: [CleanFileEntry], truncated: Bool,
        cachedBlobs: [String: CachedFileBlob], engine: TiloEngine, onProgress: (@MainActor (Int, Int, String) -> Void)?
    ) async throws -> (MigrationOutcome, [String: CachedFileBlob]) {
        let total = files.count
        var nextCache: [String: CachedFileBlob] = [:], written = 0, reused = 0, bytes = 0, skipped = 0, done = 0, lastErr: Error?
        for item in files {
            try Task.checkCancellation()
            if let p = cachedBlobs[item.relativePath], p.size == item.size, p.mtimeMs == item.mtimeMs { reused += 1; done += 1; nextCache[item.relativePath] = p; continue }
            if item.size <= directWriteTextLimit, let d = try? Data(contentsOf: item.url), let text = String(data: d, encoding: .utf8) {
                let e = makeEntry(rootFolder, item.relativePath, "")
                do {
                    try await engine.writeWorkspaceTextFile(folder: e.dir, name: e.name, text: text, replace: true)
                    written += 1; bytes += item.size; nextCache[item.relativePath] = CachedFileBlob(size: item.size, mtimeMs: item.mtimeMs, blobHash: "written")
                } catch { lastErr = error; skipped += 1 }
            } else { skipped += 1 }
            done += 1
            if done % 5 == 0 || done == total { onProgress?(done, total, "Syncing \(done)/\(total) files to Tilo Files…") }
        }
        if written == 0 && reused == 0 {
            if let lastErr { throw lastErr }
            throw TiloEngine.Problem.refused(code: "upload-failed", reason: "No text source files could be synced from \(project.name).")
        }
        return (MigrationOutcome(projectName: project.name, workspaceFolder: rootFolder, totalFiles: written + reused, uploadedFiles: written, reusedFiles: reused, uploadedBytes: bytes, skippedFiles: skipped, truncated: truncated), nextCache)
    }

    private static func makeEntry(_ root: String, _ rel: String, _ hash: String) -> TiloEngine.WorkspaceFileEntry {
        let parts = rel.split(separator: "/").map(String.init), sub = parts.dropLast().joined(separator: "/")
        return TiloEngine.WorkspaceFileEntry(contentHash: hash, dir: sub.isEmpty ? root : "\(root)/\(sub)", name: parts.last ?? rel)
    }

    private static func isPutUnsupportedError(_ error: Error) -> Bool {
        guard case TiloEngine.Problem.refused(let code, let reason) = error, code == "unknown_action" || code == "unavailable" else { return false }
        let low = reason.lowercased()
        return ["keeps no content", "no content upload", "no action addressed", "does not answer", "not serve"].contains(where: low.contains)
    }

    @MainActor
    private static func uploadSingleFile(_ item: CleanFileEntry, through engine: TiloEngine) async -> (hash: String?, error: Error?) {
        guard !Task.isCancelled else { return (nil, nil) }
        guard let fh = try? FileHandle(forReadingFrom: item.url) else { return (nil, TiloEngine.Problem.refused(code: "read-failed", reason: "Could not read \(item.relativePath)")) }
        defer { try? fh.close() }
        do {
            let up = try await engine.putBegin(size: item.size); var off = 0
            while off < item.size {
                if Task.isCancelled { return (nil, nil) }
                guard let chunk = try? fh.read(upToCount: min(TiloEngine.mostPieceBytes, item.size - off)), !chunk.isEmpty else { break }
                try await engine.putAppend(chunk, to: up, at: off); off += chunk.count
            }
            guard off == item.size else { return (nil, TiloEngine.Problem.refused(code: "short-read", reason: "File \(item.relativePath) changed while reading.")) }
            return (try await engine.putFinish(up), nil)
        } catch { return (nil, error) }
    }
}
#endif
