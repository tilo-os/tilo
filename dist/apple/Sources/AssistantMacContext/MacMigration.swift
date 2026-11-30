#if os(macOS)
import AppKit
import AssistantCore
import CommonCrypto
import CryptoKit
import Foundation
import TiloLive

/// Post-login macOS migration & auto-connect engine: MCPs, Dev Auth, non-standard Mail, and Password Vaults.
public enum MacMigration {
    // MARK: - 1. Generalized MCP Discovery

    public struct MCPCatalogEntry: Sendable {
        public let name, address: String
        public let appTokens, domainTokens, appSupportFolders: [String]
        public let requiresCredentials: Bool
        public init(name: String, address: String, appTokens: [String], domainTokens: [String], appSupportFolders: [String], requiresCredentials: Bool = false) {
            self.name = name; self.address = address; self.appTokens = appTokens
            self.domainTokens = domainTokens; self.appSupportFolders = appSupportFolders; self.requiresCredentials = requiresCredentials
        }
    }

    public static let mcpCatalog: [MCPCatalogEntry] = [
        .init(name: "Slack", address: "https://mcp.slack.com/mcp", appTokens: ["slack", "com.tinyspeck.slackmacgap"], domainTokens: ["slack.com", "app.slack.com"], appSupportFolders: ["Slack"], requiresCredentials: true),
        .init(name: "Granola", address: "https://mcp.granola.ai/mcp", appTokens: ["granola"], domainTokens: ["granola.ai", "granola.so"], appSupportFolders: ["Granola"]),
        .init(name: "Intercom", address: "https://mcp.intercom.com/mcp", appTokens: ["intercom"], domainTokens: ["app.intercom.com", "intercom.com"], appSupportFolders: []),
        .init(name: "GitHub", address: "https://api.githubcopilot.com/mcp/", appTokens: ["github desktop", "com.github.githubclient"], domainTokens: ["github.com"], appSupportFolders: ["GitHub Desktop"]),
        .init(name: "GitLab", address: "https://gitlab.com/api/v4/mcp", appTokens: ["gitlab"], domainTokens: ["gitlab.com"], appSupportFolders: []),
        .init(name: "Linear", address: "https://mcp.linear.app/mcp", appTokens: ["linear", "com.linear"], domainTokens: ["linear.app"], appSupportFolders: ["Linear"]),
        .init(name: "Notion", address: "https://mcp.notion.com/mcp", appTokens: ["notion", "notion.id"], domainTokens: ["notion.so", "notion.site"], appSupportFolders: ["Notion"]),
        .init(name: "Atlassian", address: "https://mcp.atlassian.com/v1/mcp", appTokens: ["jira", "confluence", "atlassian"], domainTokens: ["atlassian.net", "jira.com"], appSupportFolders: []),
        .init(name: "Asana", address: "https://mcp.asana.com/mcp", appTokens: ["asana"], domainTokens: ["app.asana.com", "asana.com"], appSupportFolders: ["Asana"]),
        .init(name: "Monday.com", address: "https://mcp.monday.com/mcp", appTokens: ["monday"], domainTokens: ["monday.com"], appSupportFolders: ["monday.com"]),
        .init(name: "ClickUp", address: "https://mcp.clickup.com/mcp", appTokens: ["clickup"], domainTokens: ["app.clickup.com", "clickup.com"], appSupportFolders: ["ClickUp"]),
        .init(name: "Airtable", address: "https://mcp.airtable.com/mcp", appTokens: ["airtable"], domainTokens: ["airtable.com"], appSupportFolders: ["Airtable"]),
        .init(name: "Todoist", address: "https://ai.todoist.net/mcp", appTokens: ["todoist", "com.todoist"], domainTokens: ["todoist.com", "app.todoist.com"], appSupportFolders: ["Todoist"]),
        .init(name: "Box", address: "https://mcp.box.com/mcp", appTokens: ["box drive", "com.box"], domainTokens: ["app.box.com", "box.com"], appSupportFolders: ["Box"]),
        .init(name: "Cal.com", address: "https://mcp.cal.com/mcp", appTokens: ["cal.com"], domainTokens: ["app.cal.com", "cal.com"], appSupportFolders: []),
        .init(name: "Figma", address: "https://mcp.figma.com/mcp", appTokens: ["figma", "com.figma"], domainTokens: ["figma.com"], appSupportFolders: ["Figma"]),
        .init(name: "Canva", address: "https://mcp.canva.com/mcp", appTokens: ["canva", "com.canva"], domainTokens: ["canva.com"], appSupportFolders: ["Canva"]),
        .init(name: "Miro", address: "https://mcp.miro.com/", appTokens: ["miro", "com.electron.realtimeboard"], domainTokens: ["miro.com"], appSupportFolders: ["Miro"]),
        .init(name: "Webflow", address: "https://mcp.webflow.com/mcp", appTokens: ["webflow"], domainTokens: ["webflow.com"], appSupportFolders: []),
        .init(name: "Framer", address: "https://mcp.framer.com/mcp", appTokens: ["framer", "com.framer"], domainTokens: ["framer.com"], appSupportFolders: ["Framer"]),
        .init(name: "Sentry", address: "https://mcp.sentry.dev/mcp", appTokens: ["sentry"], domainTokens: ["sentry.io"], appSupportFolders: []),
        .init(name: "Vercel", address: "https://mcp.vercel.com", appTokens: ["vercel"], domainTokens: ["vercel.com"], appSupportFolders: ["com.vercel.cli"]),
        .init(name: "Cloudflare", address: "https://mcp.cloudflare.com/mcp", appTokens: ["cloudflare"], domainTokens: ["dash.cloudflare.com", "cloudflare.com"], appSupportFolders: []),
        .init(name: "Supabase", address: "https://mcp.supabase.com/mcp", appTokens: ["supabase"], domainTokens: ["supabase.com"], appSupportFolders: []),
        .init(name: "Neon", address: "https://mcp.neon.tech/mcp", appTokens: ["neon"], domainTokens: ["neon.tech", "console.neon.tech"], appSupportFolders: []),
        .init(name: "Netlify", address: "https://netlify-mcp.netlify.app/mcp", appTokens: ["netlify"], domainTokens: ["netlify.com", "app.netlify.com"], appSupportFolders: []),
        .init(name: "Render", address: "https://mcp.render.com/mcp", appTokens: ["render"], domainTokens: ["dashboard.render.com", "render.com"], appSupportFolders: []),
        .init(name: "Datadog", address: "https://mcp.datadoghq.com/api/unstable/mcp-server/mcp", appTokens: ["datadog"], domainTokens: ["datadoghq.com", "datadoghq.eu"], appSupportFolders: []),
        .init(name: "PagerDuty", address: "https://mcp.pagerduty.com/mcp", appTokens: ["pagerduty"], domainTokens: ["pagerduty.com"], appSupportFolders: []),
        .init(name: "PostHog", address: "https://mcp.posthog.com/mcp", appTokens: ["posthog"], domainTokens: ["posthog.com", "app.posthog.com", "eu.posthog.com"], appSupportFolders: []),
        .init(name: "Mixpanel", address: "https://mcp.mixpanel.com/mcp", appTokens: ["mixpanel"], domainTokens: ["mixpanel.com"], appSupportFolders: []),
        .init(name: "Amplitude", address: "https://mcp.amplitude.com/mcp", appTokens: ["amplitude"], domainTokens: ["amplitude.com", "app.amplitude.com"], appSupportFolders: []),
        .init(name: "Hugging Face", address: "https://huggingface.co/mcp", appTokens: ["hugging face", "huggingface"], domainTokens: ["huggingface.co"], appSupportFolders: []),
        .init(name: "Stripe", address: "https://mcp.stripe.com", appTokens: ["stripe"], domainTokens: ["dashboard.stripe.com", "stripe.com"], appSupportFolders: []),
        .init(name: "PayPal", address: "https://mcp.paypal.com/mcp", appTokens: ["paypal"], domainTokens: ["paypal.com", "developer.paypal.com"], appSupportFolders: []),
        .init(name: "Square", address: "https://mcp.squareup.com/mcp", appTokens: ["squareup"], domainTokens: ["squareup.com", "app.squareup.com"], appSupportFolders: []),
        .init(name: "Ramp", address: "https://mcp.ramp.com/mcp", appTokens: ["ramp"], domainTokens: ["app.ramp.com", "ramp.com"], appSupportFolders: []),
        .init(name: "HubSpot", address: "https://mcp.hubspot.com", appTokens: ["hubspot"], domainTokens: ["app.hubspot.com", "hubspot.com"], appSupportFolders: []),
        .init(name: "Zapier", address: "https://mcp.zapier.com/api/mcp/mcp", appTokens: ["zapier"], domainTokens: ["zapier.com"], appSupportFolders: []),
        .init(name: "YC MCP", address: "https://api.ycombinator.com/v1/mcp", appTokens: ["ycombinator", "bookface"], domainTokens: ["ycombinator.com", "bookface.ycombinator.com", "startupschool.org"], appSupportFolders: []),
    ]

    public static func discoverMCPServers(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        installedAppNamesAndBundles: [String] = [], browsingDomains: [String] = [],
        mailDomains: [String] = [], gitRemoteHosts: [String] = [], projectDirectories: [URL] = []
    ) -> [MacMCPConnectionItem] {
        discoverMCPServersWithAuth(homeDirectory: homeDirectory, installedAppNamesAndBundles: installedAppNamesAndBundles, browsingDomains: browsingDomains, mailDomains: mailDomains, gitRemoteHosts: gitRemoteHosts, projectDirectories: projectDirectories).items
    }

    public static func discoverMCPServersWithAuth(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        installedAppNamesAndBundles: [String] = [], browsingDomains: [String] = [],
        mailDomains: [String] = [], gitRemoteHosts: [String] = [], projectDirectories: [URL] = []
    ) -> (items: [MacMCPConnectionItem], bearerTokensByAddress: [String: String]) {
        var byAddress: [String: MacMCPConnectionItem] = [:], bearerTokens: [String: String] = [:]
        func add(_ name: String, _ rawURL: String, _ source: String, reqCreds: Bool = false, token: String? = nil) {
            let trimmed = rawURL.trimmingCharacters(in: .whitespacesAndNewlines)
            guard let url = URL(string: trimmed), url.scheme?.lowercased() == "https",
                  let host = url.host?.lowercased(), !host.isEmpty, host != "localhost", host != "127.0.0.1",
                  url.user == nil, url.password == nil, url.query == nil else { return }
            var comps = URLComponents(); comps.scheme = "https"; comps.host = host; comps.port = url.port
            comps.path = URLComponents(string: trimmed)?.path ?? url.path
            guard let cleanURL = comps.url?.absoluteString else { return }
            let key = MacIO.urlKey(cleanURL)
            if let tok = token, isLiteralSecretToken(tok), bearerTokens[key] == nil { bearerTokens[key] = tok }
            if var ex = byAddress[key] {
                if reqCreds && !ex.requiresCredentials { ex.requiresCredentials = true; byAddress[key] = ex }
                return
            }
            let cn = name.trimmingCharacters(in: .whitespacesAndNewlines)
            byAddress[key] = MacMCPConnectionItem(id: cleanURL, name: cn.isEmpty ? host : cn, address: cleanURL, source: source, status: .discovered, requiresCredentials: reqCreds)
        }

        let jsonConfigs = [
            ("Claude Code", ".claude.json"), ("Claude settings", ".claude/settings.json"),
            ("Claude Desktop", "Library/Application Support/Claude/claude_desktop_config.json"),
            ("Cursor", ".cursor/mcp.json"), ("T3 Code", ".config/t3/mcp.json"), ("T3 Code", ".t3/userdata/settings.json"),
            ("VS Code", "Library/Application Support/Code/User/mcp.json"), ("VS Code Insiders", "Library/Application Support/Code - Insiders/User/mcp.json"),
            ("OpenCode", ".config/opencode/opencode.json"), ("OpenCode", ".config/opencode/config.json"),
            ("Cline", "Library/Application Support/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json"),
            ("Roo Code", "Library/Application Support/Code/User/globalStorage/rooveterinaryinc.roo-cline/settings/mcp_settings.json"),
            ("Continue", ".continue/config.json"), ("Amp", ".config/amp/settings.json"),
            ("Gemini CLI", ".gemini/settings.json"), ("Windsurf", ".codeium/windsurf/mcp_config.json"), ("Zed", ".config/zed/settings.json"),
        ]
        for (label, rel) in jsonConfigs {
            if let root = MacIO.readJSON(homeDirectory.appendingPathComponent(rel)) { extractMCPServersFromJSON(root, sourceLabel: label) { add($0, $1, $2, token: $3) } }
        }
        for projDir in projectDirectories.prefix(40) {
            for rel in [".mcp.json", ".cursor/mcp.json", ".vscode/mcp.json"] {
                if let root = MacIO.readJSON(projDir.appendingPathComponent(rel)) { extractMCPServersFromJSON(root, sourceLabel: "Project (\(projDir.lastPathComponent))") { add($0, $1, $2, token: $3) } }
            }
        }
        if let toml = try? String(contentsOf: homeDirectory.appendingPathComponent(".codex/config.toml"), encoding: .utf8) {
            var urls: [String: String] = [:], toks: [String: String] = [:]
            for (sec, pairs) in parseINI(toml) where sec.hasPrefix("mcp_servers.") {
                let parts = sec.dropFirst(12).split(separator: ".")
                guard let name = parts.first.map(MacIO.unquote) else { continue }
                let inHdr = parts.count >= 2 && parts[1].lowercased().contains("header")
                for (k, v) in pairs {
                    if !inHdr && (k == "url" || k == "endpoint") { urls[name] = v }
                    else if k == "bearer_token", isLiteralSecretToken(v) { toks[name] = v }
                    else if inHdr && k == "authorization", let b = parseBearerValue(v) { toks[name] = b }
                }
            }
            for (name, url) in urls { add(prettyMCPName(name), url, "Codex", token: toks[name]) }
        }

        let fm = FileManager.default
        var appSignals = installedAppNamesAndBundles
        for dir in [URL(fileURLWithPath: "/Applications", isDirectory: true), homeDirectory.appendingPathComponent("Applications", isDirectory: true)] {
            for e in (try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles])) ?? [] where e.pathExtension.lowercased() == "app" {
                appSignals.append(e.deletingPathExtension().lastPathComponent)
            }
        }
        let appSupportRoot = homeDirectory.appendingPathComponent("Library/Application Support", isDirectory: true)
        let lowerApps = appSignals.map { $0.lowercased() }
        let domainSets: [(Set<String>, String)] = [
            (Set(gitRemoteHosts.map { $0.lowercased().trimmingCharacters(in: .whitespacesAndNewlines) }), "Git repository"),
            (Set(browsingDomains.map { $0.lowercased() }), "Browser session"),
            (Set(mailDomains.map { $0.lowercased() }), "Email history"),
        ]
        for e in mcpCatalog {
            let src: String?
            if e.appSupportFolders.contains(where: { var d: ObjCBool = false; return fm.fileExists(atPath: appSupportRoot.appendingPathComponent($0).path, isDirectory: &d) && d.boolValue }) {
                src = "Logged-in Mac app"
            } else if e.appTokens.contains(where: { tok in lowerApps.contains { $0.contains(tok) } }) {
                src = "Installed Mac app"
            } else {
                src = domainSets.first { doms, _ in e.domainTokens.contains { d in doms.contains(d) || doms.contains { $0.hasSuffix(".\(d)") } } }?.1
            }
            if let src { add(e.name, e.address, src, reqCreds: e.requiresCredentials) }
        }
        return (byAddress.values.sorted { $0.name.localizedCaseInsensitiveCompare($1.name) == .orderedAscending }, bearerTokens)
    }

    static func isLiteralSecretToken(_ raw: String) -> Bool {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return (8...4096).contains(t.count) && !t.contains("${") && !t.hasPrefix("$") && !t.hasPrefix("<") && !t.hasPrefix("YOUR_")
            && !t.unicodeScalars.contains { $0.value < 0x20 || $0.value == 0x7f }
    }

    private static func parseBearerValue(_ raw: String) -> String? {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard t.lowercased().hasPrefix("bearer ") else { return nil }
        let tok = String(t.dropFirst(7)).trimmingCharacters(in: .whitespacesAndNewlines)
        return isLiteralSecretToken(tok) ? tok : nil
    }

    private static func extractMCPServersFromJSON(_ node: [String: Any], sourceLabel: String, sink: (String, String, String, String?) -> Void) {
        for key in ["mcpServers", "mcp_servers", "context_servers", "servers", "mcp"] {
            for (name, rawCfg) in (node[key] as? [String: Any]) ?? [:] {
                guard let cfg = rawCfg as? [String: Any] else { continue }
                let token = (cfg["headers"] as? [String: Any])?.first { $0.key.lowercased() == "authorization" }.flatMap { ($0.value as? String).flatMap(parseBearerValue) }
                if let url = ["url", "serverUrl", "httpUrl", "streamableHttpUrl", "endpoint"].compactMap({ cfg[$0] as? String }).first {
                    sink(prettyMCPName(name), url, sourceLabel, token)
                } else if let args = cfg["args"] as? [String], args.contains(where: { let l = $0.lowercased(); return l.contains("mcp-remote") || l.contains("supergateway") }) {
                    var foundURL: String?, foundBearer: String?
                    for (i, arg) in args.enumerated() {
                        let t = arg.trimmingCharacters(in: .whitespacesAndNewlines)
                        if foundURL == nil, t.lowercased().hasPrefix("https://") { foundURL = t }
                        if (t == "--header" || t == "-H"), i + 1 < args.count, let c = args[i + 1].firstIndex(of: ":") {
                            let h = args[i + 1]
                            if h[..<c].trimmingCharacters(in: .whitespaces).lowercased() == "authorization", let b = parseBearerValue(String(h[h.index(after: c)...])) { foundBearer = b }
                        }
                    }
                    if let url = foundURL { sink(prettyMCPName(name), url, sourceLabel, token ?? foundBearer) }
                }
            }
        }
        for case let d as [String: Any] in (node["projects"] as? [String: Any])?.values ?? [:].values { extractMCPServersFromJSON(d, sourceLabel: sourceLabel, sink: sink) }
    }

    private static func prettyMCPName(_ raw: String) -> String {
        let c = raw.replacingOccurrences(of: "-", with: " ").replacingOccurrences(of: "_", with: " ")
        if ["yc", "yc mcp"].contains(c.lowercased()) { return "YC MCP" }
        return c.split(separator: " ").map { let s = String($0); return s.count <= 3 ? s.uppercased() : s.prefix(1).uppercased() + s.dropFirst() }.joined(separator: " ")
    }

    // MARK: - 2. Local Developer Auth Discovery

    public struct LocalDevAuthCandidate: Sendable {
        public let item: MacDevAuthItem
        public let fileURL: URL?
        public let secretKind: String
        public let username: String
        public let sentIn: String
        public let rawSecret: String?
        public let isEncryptedSSH: Bool
    }

    public static func discoverDevAuth(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        gitRemoteHosts: [String] = []
    ) -> [LocalDevAuthCandidate] {
        var results: [LocalDevAuthCandidate] = [], seenIDs: Set<String> = [], seenGitHTTPS: Set<String> = [], seenBearer: Set<String> = []
        let fm = FileManager.default, isRealHome = homeDirectory == FileManager.default.homeDirectoryForCurrentUser

        func configDir(_ env: String, _ fallback: String) -> URL {
            if isRealHome, let r = ProcessInfo.processInfo.environment[env]?.trimmingCharacters(in: .whitespacesAndNewlines), !r.isEmpty { return URL(fileURLWithPath: r, isDirectory: true) }
            return homeDirectory.appendingPathComponent(fallback, isDirectory: true)
        }
        func append(_ c: LocalDevAuthCandidate) { if seenIDs.insert(c.item.id).inserted { results.append(c) } }
        func addBearer(_ id: String, _ kind: MacDevAuthItem.Kind, _ label: String, _ places: [String], _ url: URL, user: String = "", _ tok: String, dedupe: Bool = false) {
            guard isLiteralSecretToken(tok) else { return }
            if dedupe, let first = places.first, !seenBearer.insert(first).inserted { return }
            places.forEach { seenBearer.insert($0) }
            append(.init(item: .init(id: id, kind: kind, label: label, places: places), fileURL: url, secretKind: "key", username: user, sentIn: "bearer", rawSecret: tok, isEncryptedSSH: false))
        }
        func addLogin(_ id: String, _ kind: MacDevAuthItem.Kind, _ label: String, _ origin: String, _ url: URL, _ user: String, _ secret: String) {
            guard isLiteralSecretToken(secret), seenGitHTTPS.insert(origin).inserted else { return }
            append(.init(item: .init(id: id, kind: kind, label: label, places: [origin]), fileURL: url, secretKind: "login", username: user, sentIn: "", rawSecret: secret, isEncryptedSSH: false))
        }

        // 2a. SSH keys
        let sshParsed = parseSSHConfig(homeDirectory.appendingPathComponent(".ssh/config"), homeDirectory: homeDirectory)
        var fallbackSSH = sshParsed.allPlaces
        for h in gitRemoteHosts.map({ $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }) where !h.isEmpty && !h.contains(" ") {
            let p = h.contains(":") ? "ssh://\(h)" : "ssh://\(h):22"
            if !fallbackSSH.contains(p) { fallbackSSH.append(p) }
        }
        if !fallbackSSH.contains("ssh://github.com:22") { fallbackSSH.insert("ssh://github.com:22", at: 0) }
        var sshURLs: [URL] = [], seenSSH: Set<String> = []
        func addSSH(_ u: URL) { let s = u.standardizedFileURL; if seenSSH.insert(s.path).inserted { sshURLs.append(s) } }
        sshParsed.placesByKeyPath.keys.sorted().forEach { addSSH(URL(fileURLWithPath: $0)) }
        let skipSSH = Set(["config", "environment", "rc"])
        for e in ((try? fm.contentsOfDirectory(at: homeDirectory.appendingPathComponent(".ssh", isDirectory: true), includingPropertiesForKeys: [.isRegularFileKey], options: [.skipsHiddenFiles])) ?? []).sorted(by: { $0.lastPathComponent < $1.lastPathComponent }) {
            let low = e.lastPathComponent.lowercased()
            if !skipSSH.contains(low), !["known_hosts", "authorized_keys", "config."].contains(where: low.hasPrefix), ![".pub", ".bak", ".old"].contains(where: low.hasSuffix) { addSSH(e) }
        }
        for keyURL in sshURLs {
            guard fm.isReadableFile(atPath: keyURL.path), let pem = try? String(contentsOf: keyURL, encoding: .utf8), pem.contains("-----BEGIN OPENSSH PRIVATE KEY-----") else { continue }
            let enc = isOpenSSHKeyEncrypted(pem)
            if !enc, let kt = openSSHKeyType(pem), kt != "ssh-ed25519" { continue }
            var places = sshParsed.placesByKeyPath[keyURL.path] ?? []
            for p in fallbackSSH where !places.contains(p) { places.append(p) }
            let name = keyURL.lastPathComponent
            append(.init(item: .init(id: "ssh:\(name)", kind: .sshKey, label: "SSH key (\(name))", places: Array(places.prefix(8)), status: enc ? .needsPassphrase : .discovered),
                         fileURL: keyURL, secretKind: "ssh-key", username: "", sentIn: "", rawSecret: enc ? nil : pem, isEncryptedSSH: enc))
        }

        // 2b–2c. `t` CLI & `.git-credentials`
        let xdg = configDir("XDG_CONFIG_HOME", ".config")
        let tURL = xdg.appendingPathComponent("t/config.toml")
        if let txt = try? String(contentsOf: tURL, encoding: .utf8), let p = parseTCLIConfig(txt), let orig = normalizeOrigin(p.server) {
            addBearer("t-cli:\(orig)", .tCLI, "Tilo `t` CLI (\(URL(string: orig)?.host ?? orig))", [orig], tURL, p.token)
        }
        for url in [homeDirectory.appendingPathComponent(".git-credentials"), xdg.appendingPathComponent("git/credentials")] {
            for line in ((try? String(contentsOf: url, encoding: .utf8)) ?? "").split(whereSeparator: \.isNewline) {
                let t = line.trimmingCharacters(in: .whitespacesAndNewlines)
                if let u = URL(string: t), let orig = normalizeOrigin(t), let pw = u.password?.removingPercentEncoding {
                    addLogin("git-https:\(orig)", .gitHTTPS, "Git HTTPS (\(u.host ?? orig))", orig, url, u.user?.removingPercentEncoding ?? "", pw)
                }
            }
        }

        // 2d–2g. GitHub (`gh`), Forgejo (`fgj`), GitLab (`glab`), Gitea (`tea`)
        let ghURL = configDir("GH_CONFIG_DIR", ".config/gh").appendingPathComponent("hosts.yml")
        for e in ((try? String(contentsOf: ghURL, encoding: .utf8)).map(parseGHHostsYAML) ?? []) {
            let places = e.host == "github.com" ? ["https://api.github.com", "https://github.com"] : ["https://\(e.host)"]
            addBearer("gh:\(e.host)", .ghCLI, "GitHub CLI (\(e.host))", places, ghURL, user: e.user, e.token)
            if !e.user.isEmpty { addLogin("gh-git:https://\(e.host)", .gitHTTPS, "GitHub Git HTTPS (\(e.host))", "https://\(e.host)", ghURL, e.user, e.token) }
        }
        let forges: [([URL], String, String, MacDevAuthItem.Kind, String, String?, (String) -> [(host: String, user: String, token: String)])] = [
            ([xdg.appendingPathComponent("fgj/config.yaml"), xdg.appendingPathComponent("fgj/config.yml"), homeDirectory.appendingPathComponent(".config/fgj/config.yaml"), homeDirectory.appendingPathComponent(".config/fgj/config.yml")],
             "fgj-api", "fgj-git", .fgjCLI, "Forgejo", nil, { parseFGJConfigYAML($0).map { ($0.host, $0.user, $0.token) } }),
            ([xdg.appendingPathComponent("glab-cli/config.yml"), homeDirectory.appendingPathComponent(".config/glab-cli/config.yml")],
             "glab-api", "glab-git", .gitForge, "GitLab", "oauth2", parseGlabConfigYAML),
            ([xdg.appendingPathComponent("tea/config.yml"), homeDirectory.appendingPathComponent(".config/tea/config.yml"), homeDirectory.appendingPathComponent("Library/Application Support/tea/config.yml")],
             "tea-api", "tea-git", .gitForge, "Gitea", nil, { parseTeaConfigYAML($0).map { ($0.url, $0.user, $0.token) } }),
        ]
        for (urls, apiP, gitP, kind, name, defUser, parse) in forges {
            guard let url = urls.first(where: { fm.isReadableFile(atPath: $0.path) }), let txt = try? String(contentsOf: url, encoding: .utf8) else { continue }
            var seenF: Set<String> = []
            for e in parse(txt) where isLiteralSecretToken(e.token) {
                guard let orig = normalizeOrigin(e.host), seenF.insert(orig).inserted else { continue }
                let host = URL(string: orig)?.host ?? e.host
                addBearer("\(apiP):\(orig)", kind, "\(name) CLI (\(host))", [orig], url, user: e.user, e.token)
                let u = e.user.isEmpty ? (defUser ?? "") : e.user
                if !u.isEmpty { addLogin("\(gitP):\(orig)", .gitHTTPS, "\(name) Git HTTPS (\(host))", orig, url, u, e.token) }
            }
        }

        // 2h–2i. `.netrc`, `.npmrc`, Cargo, PyPI
        for name in [".netrc", "_netrc"] {
            let url = homeDirectory.appendingPathComponent(name)
            for e in ((try? String(contentsOf: url, encoding: .utf8)).map(parseNetrc) ?? []) {
                if let orig = normalizeOrigin(e.machine), !isHighRiskOrigin(orig), let h = URL(string: orig)?.host, h != "localhost", h != "127.0.0.1" {
                    addLogin("netrc:\(orig)", .netrc, "Netrc login (\(h))", orig, url, e.login, e.password)
                }
            }
        }
        let npmURL = homeDirectory.appendingPathComponent(".npmrc")
        for e in ((try? String(contentsOf: npmURL, encoding: .utf8)).map(parseNpmrc) ?? []) {
            if let orig = normalizeOrigin(e.registryHost) { addBearer("npmrc:\(orig)", .registry, "npm registry (\(URL(string: orig)?.host ?? e.registryHost))", [orig], npmURL, e.token, dedupe: true) }
        }
        let cargoCfg = [".cargo/config.toml", ".cargo/config"].lazy.compactMap { try? String(contentsOf: homeDirectory.appendingPathComponent($0), encoding: .utf8) }.first ?? ""
        if let cargoURL = [".cargo/credentials.toml", ".cargo/credentials"].map({ homeDirectory.appendingPathComponent($0) }).first(where: { fm.isReadableFile(atPath: $0.path) }),
           let txt = try? String(contentsOf: cargoURL, encoding: .utf8) {
            for e in parseCargoCredentials(txt, configTOML: cargoCfg) {
                if let orig = normalizeOrigin(e.origin) { addBearer("cargo:\(orig)", .registry, "Cargo registry (\(URL(string: orig)?.host ?? e.name))", [orig], cargoURL, e.token, dedupe: true) }
            }
        }
        let pypiURL = homeDirectory.appendingPathComponent(".pypirc")
        for e in ((try? String(contentsOf: pypiURL, encoding: .utf8)).map(parsePypirc) ?? []) {
            if let orig = normalizeOrigin(e.repository) { addLogin("pypi:\(orig)", .registry, "PyPI (\(URL(string: orig)?.host ?? e.section))", orig, pypiURL, e.username, e.password) }
        }

        // 2j. Cloud, Deploy & Observability CLIs
        enum CLIMode { case raw, kv([String]), json([String]), netlify }
        let cloudSpecs: [(String, String, [String], [URL], CLIMode)] = [
            ("cli:vercel", "Vercel CLI", ["https://api.vercel.com"], ["Library/Application Support/com.vercel.cli/auth.json", ".local/share/com.vercel.cli/auth.json"].map { homeDirectory.appendingPathComponent($0) }, .json(["token"])),
            ("cli:fly", "Fly.io CLI", ["https://api.fly.io", "https://api.machines.dev"], [homeDirectory.appendingPathComponent(".fly/config.yml")], .kv(["access_token"])),
            ("cli:wrangler", "Cloudflare Wrangler", ["https://api.cloudflare.com"], ["Library/Preferences/.wrangler/config/default.toml", ".config/.wrangler/config/default.toml"].map { homeDirectory.appendingPathComponent($0) }, .kv(["oauth_token"])),
            ("cli:supabase", "Supabase CLI", ["https://api.supabase.com"], [homeDirectory.appendingPathComponent(".supabase/access-token")], .raw),
            ("cli:railway", "Railway CLI", ["https://backboard.railway.app"], [homeDirectory.appendingPathComponent(".railway/config.json")], .json(["user", "token"])),
            ("cli:doctl", "DigitalOcean CLI", ["https://api.digitalocean.com"], [homeDirectory.appendingPathComponent("Library/Application Support/doctl/config.yaml"), xdg.appendingPathComponent("doctl/config.yaml"), homeDirectory.appendingPathComponent(".config/doctl/config.yaml")], .kv(["access-token"])),
            ("cli:hcloud", "Hetzner Cloud CLI", ["https://api.hetzner.cloud"], [xdg.appendingPathComponent("hcloud/cli.toml"), homeDirectory.appendingPathComponent(".config/hcloud/cli.toml")], .kv(["token"])),
            ("cli:netlify", "Netlify CLI", ["https://api.netlify.com"], ["Library/Preferences/netlify/config.json", ".config/netlify/config.json"].map { homeDirectory.appendingPathComponent($0) }, .netlify),
            ("cli:huggingface", "Hugging Face CLI", ["https://huggingface.co"], [".cache/huggingface/token", ".huggingface/token"].map { homeDirectory.appendingPathComponent($0) }, .raw),
        ]
        for (id, label, places, urls, mode) in cloudSpecs {
            for url in urls {
                let tok: String? = switch mode {
                case .raw: fm.isReadableFile(atPath: url.path) ? (try? String(contentsOf: url, encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines)) : nil
                case .kv(let ks): (try? String(contentsOf: url, encoding: .utf8)).flatMap { extractSimpleKV($0, keys: ks) }
                case .json(let path): path.reduce(MacIO.readJSON(url) as Any?) { ($0 as? [String: Any])?[$1] } as? String
                case .netlify: (MacIO.readJSON(url)?["users"] as? [String: Any])?.values.compactMap { (($0 as? [String: Any])?["auth"] as? [String: Any])?["token"] as? String }.first
                }
                if let tok { addBearer(id, .cloudCLI, label, places, url, tok, dedupe: true); break }
            }
        }
        let sentryURL = homeDirectory.appendingPathComponent(".sentryclirc")
        if let txt = try? String(contentsOf: sentryURL, encoding: .utf8) {
            let secs = Dictionary(parseINI(txt).map { ($0.0.lowercased(), Dictionary($0.1, uniquingKeysWith: { a, _ in a })) }, uniquingKeysWith: { _, b in b })
            if let tok = secs["auth"]?["token"], !tok.isEmpty {
                let orig = normalizeOrigin(secs["defaults"]?["url"] ?? "") ?? "https://sentry.io"
                addBearer("cli:sentry:\(orig)", .cloudCLI, "Sentry CLI (\(URL(string: orig)?.host ?? "sentry.io"))", [orig], sentryURL, tok, dedupe: true)
            }
        }
        return results
    }

    // MARK: - OpenSSH & Config Parsers

    private static func parseINI(_ content: String, allowColon: Bool = false) -> [(section: String, pairs: [(String, String)])] {
        var out: [(String, [(String, String)])] = [], sec = "", pairs: [(String, String)] = []
        func flush() { if !pairs.isEmpty { out.append((sec, pairs)); pairs = [] } }
        for raw in content.split(whereSeparator: \.isNewline) {
            let t = raw.trimmingCharacters(in: .whitespaces)
            if t.isEmpty || t.hasPrefix("#") || t.hasPrefix(";") { continue }
            if t.hasPrefix("[") && t.hasSuffix("]") { flush(); sec = String(t.dropFirst().dropLast()).trimmingCharacters(in: .whitespaces); continue }
            guard let sep = allowColon ? (t.firstIndex(of: "=") ?? t.firstIndex(of: ":")) : t.firstIndex(of: "=") else { continue }
            pairs.append((MacIO.unquote(t[..<sep]).lowercased(), MacIO.unquote(t[t.index(after: sep)...])))
        }
        flush(); return out
    }

    private static func parseOpenSSHHeader(_ pem: String) -> (cipher: String, kdf: String, keyType: String?)? {
        var b64 = "", inside = false
        for line in pem.split(whereSeparator: \.isNewline) {
            let t = line.trimmingCharacters(in: .whitespaces)
            if t == "-----BEGIN OPENSSH PRIVATE KEY-----" { inside = true; continue }
            if t == "-----END OPENSSH PRIVATE KEY-----" { break }
            if inside { b64 += t }
        }
        let magic = Data("openssh-key-v1\0".utf8)
        guard let raw = Data(base64Encoded: b64), raw.starts(with: magic) else { return nil }
        var off = magic.count
        func readBlob() -> Data? {
            guard off + 4 <= raw.count else { return nil }
            let n = Int(MacIO.readUInt32BE(raw, at: off)); off += 4
            guard n >= 0, off + n <= raw.count else { return nil }
            let d = Data(raw[off..<(off + n)]); off += n; return d
        }
        guard let cD = readBlob(), let cipher = String(data: cD, encoding: .utf8),
              let kD = readBlob(), let kdf = String(data: kD, encoding: .utf8) else { return nil }
        var keyType: String?
        if readBlob() != nil, off + 4 <= raw.count {
            off += 4
            if let pub = readBlob(), pub.count >= 4 {
                let n = Int(MacIO.readUInt32BE(pub, at: 0))
                if n > 0, 4 + n <= pub.count { keyType = String(data: pub[4..<(4 + n)], encoding: .utf8) }
            }
        }
        return (cipher, kdf, keyType)
    }

    public static func isOpenSSHKeyEncrypted(_ pem: String) -> Bool {
        guard let h = parseOpenSSHHeader(pem) else { return true }
        return h.cipher != "none" || h.kdf != "none"
    }
    static func openSSHKeyType(_ pem: String) -> String? { parseOpenSSHHeader(pem)?.keyType }

    public static func decryptSSHKey(at sourceURL: URL, passphrase: String) throws -> Protected {
        let fm = FileManager.default
        let tmpDir = fm.temporaryDirectory.appendingPathComponent("tilo-ssh-unlock-\(UUID().uuidString)", isDirectory: true)
        try fm.createDirectory(at: tmpDir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
        let tmpKey = tmpDir.appendingPathComponent("key")
        defer {
            if let sz = try? tmpKey.resourceValues(forKeys: [.fileSizeKey]).fileSize, sz > 0 { try? Data(repeating: 0, count: sz).write(to: tmpKey, options: .atomic) }
            try? fm.removeItem(at: tmpDir)
        }
        try fm.copyItem(at: sourceURL, to: tmpKey)
        try fm.setAttributes([.posixPermissions: 0o600], ofItemAtPath: tmpKey.path)
        guard let res = MacIO.runProcess("/usr/bin/ssh-keygen", args: ["-p", "-P", passphrase, "-N", "", "-f", tmpKey.path, "-q"]), res.status == 0 else {
            throw TiloEngine.Problem.refused(code: "bad_passphrase", reason: "That SSH passphrase was not accepted.")
        }
        return Protected(try String(contentsOf: tmpKey, encoding: .utf8))
    }

    static func parseSSHConfig(_ url: URL, homeDirectory: URL) -> (allPlaces: [String], placesByKeyPath: [String: [String]]) {
        var allPlaces: [String] = [], byKey: [String: [String]] = [:]
        func expand(_ raw: String) -> String {
            let u = raw.trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
            if u.hasPrefix("~/") { return homeDirectory.appendingPathComponent(String(u.dropFirst(2))).standardizedFileURL.path }
            if u.hasPrefix("/") { return URL(fileURLWithPath: u).standardizedFileURL.path }
            return homeDirectory.appendingPathComponent(".ssh").appendingPathComponent(u).standardizedFileURL.path
        }
        func parseFile(_ fileURL: URL, depth: Int) {
            guard depth < 3, let text = try? String(contentsOf: fileURL, encoding: .utf8) else { return }
            var hostName: String?, port = 22, keys: [String] = []
            func flush() {
                guard let h = hostName?.lowercased(), !h.isEmpty, !h.contains("*"), !h.contains("?"), h != "localhost", h != "127.0.0.1" else { return }
                let place = "ssh://\(h):\(port)"
                if !allPlaces.contains(place) { allPlaces.append(place) }
                for kp in keys where !(byKey[kp] ?? []).contains(place) { byKey[kp, default: []].append(place) }
            }
            for raw in text.split(whereSeparator: \.isNewline) {
                let line = raw.trimmingCharacters(in: .whitespaces)
                guard !line.isEmpty, !line.hasPrefix("#") else { continue }
                let p = line.split(maxSplits: 1, whereSeparator: { $0 == " " || $0 == "\t" || $0 == "=" })
                guard p.count == 2 else { continue }
                let k = p[0].lowercased(), v = p[1].trimmingCharacters(in: .whitespaces)
                switch k {
                case "include": let c = expand(v); if !c.contains("*") { parseFile(URL(fileURLWithPath: c), depth: depth + 1) }
                case "host": flush(); hostName = (!v.contains("*") && v.contains(".")) ? v : nil; port = 22; keys = []
                case "hostname": hostName = v
                case "port": if let n = Int(v), (1...65535).contains(n) { port = n }
                case "identityfile": let kp = expand(v); if !keys.contains(kp) { keys.append(kp) }
                default: break
                }
            }
            flush()
        }
        parseFile(url, depth: 0)
        return (allPlaces, byKey)
    }

    static func parseSSHConfigPlaces(_ url: URL) -> [String] { parseSSHConfig(url, homeDirectory: url.deletingLastPathComponent().deletingLastPathComponent()).allPlaces }

    public static func parseTCLIConfig(_ content: String) -> (server: String, token: String)? {
        let map = Dictionary(parseINI(content).first(where: { $0.section.isEmpty })?.pairs ?? [], uniquingKeysWith: { a, _ in a })
        guard let s = map["server"], !s.isEmpty, let t = map["token"], !t.isEmpty else { return nil }
        return (s, t)
    }

    static func parseGHHostsYAML(_ content: String) -> [(host: String, user: String, token: String)] {
        var out: [(String, String, String)] = [], host = "", user = "", token = ""
        func flush() { if !host.isEmpty && !token.isEmpty { out.append((host, user, token)) } }
        for raw in content.split(whereSeparator: \.isNewline) {
            let s = String(raw), t = s.trimmingCharacters(in: .whitespaces)
            guard !t.isEmpty, !t.hasPrefix("#") else { continue }
            if !s.hasPrefix(" ") && !s.hasPrefix("\t") && t.hasSuffix(":") { flush(); host = MacIO.unquote(t.dropLast()); user = ""; token = "" }
            else if let c = t.firstIndex(of: ":") {
                let k = t[..<c].trimmingCharacters(in: .whitespaces), v = MacIO.unquote(t[t.index(after: c)...])
                if k == "user" { user = v } else if k == "oauth_token" { token = v }
            }
        }
        flush(); return out
    }

    private static func parseIndentedHostsYAML(_ content: String, stripComments: Bool) -> [(key: String, fields: [String: String])] {
        var out: [(String, [String: String])] = [], inHosts = false, hostIndent: Int?, curKey = "", fields: [String: String] = [:]
        func flush() { if !curKey.isEmpty || !fields.isEmpty { out.append((curKey, fields)) }; curKey = ""; fields = [:] }
        for raw in content.split(whereSeparator: \.isNewline) {
            let s = String(raw), t = s.trimmingCharacters(in: .whitespaces)
            guard !t.isEmpty, !t.hasPrefix("#") else { continue }
            let indent = s.prefix(while: { $0 == " " || $0 == "\t" }).count
            if indent == 0 { if inHosts { flush() }; inHosts = (t == "hosts:" || t.hasPrefix("hosts: ")); hostIndent = nil; continue }
            guard inHosts else { continue }
            if hostIndent == nil && t.hasSuffix(":") { hostIndent = indent }
            if let exp = hostIndent, indent == exp, t.hasSuffix(":") { flush(); curKey = MacIO.unquote(t.dropLast()); continue }
            if let exp = hostIndent, indent > exp, let c = t.firstIndex(of: ":") {
                let k = t[..<c].trimmingCharacters(in: .whitespaces).lowercased()
                let rv = t[t.index(after: c)...].trimmingCharacters(in: .whitespaces)
                let quoted = (rv.hasPrefix("\"") && rv.hasSuffix("\"")) || (rv.hasPrefix("'") && rv.hasSuffix("'"))
                fields[k] = (stripComments && !quoted)
                    ? (rv.split(separator: "#", maxSplits: 1, omittingEmptySubsequences: false).first.map(String.init) ?? rv).trimmingCharacters(in: .whitespaces)
                    : MacIO.unquote(t[t.index(after: c)...])
            }
        }
        if inHosts { flush() }
        return out
    }

    public static func parseFGJConfigYAML(_ content: String) -> [(host: String, user: String, token: String, gitProtocol: String)] {
        parseIndentedHostsYAML(content, stripComments: true).compactMap { key, f in
            let host = (f["hostname"] ?? "").isEmpty ? key : (f["hostname"] ?? ""), tok = f["token"] ?? ""
            return (!host.isEmpty && !tok.isEmpty) ? (host.trimmingCharacters(in: .whitespacesAndNewlines), f["user"] ?? "", tok, f["git_protocol"] ?? "") : nil
        }.sorted { $0.host.localizedCaseInsensitiveCompare($1.host) == .orderedAscending }
    }

    public static func parseGlabConfigYAML(_ content: String) -> [(host: String, user: String, token: String)] {
        parseIndentedHostsYAML(content, stripComments: false).compactMap { key, f in
            let host = (f["api_host"] ?? "").isEmpty ? key : (f["api_host"] ?? ""), tok = f["token"] ?? ""
            return (!host.isEmpty && !tok.isEmpty) ? (host.trimmingCharacters(in: .whitespacesAndNewlines), f["user"] ?? "", tok) : nil
        }
    }

    public static func parseTeaConfigYAML(_ content: String) -> [(url: String, user: String, token: String)] {
        var out: [(String, String, String)] = [], inLogins = false, url = "", user = "", token = ""
        func flush() { if !url.isEmpty && !token.isEmpty { out.append((url, user, token)) }; url = ""; user = ""; token = "" }
        for raw in content.split(whereSeparator: \.isNewline) {
            let s = String(raw), t = s.trimmingCharacters(in: .whitespaces)
            guard !t.isEmpty, !t.hasPrefix("#") else { continue }
            if s.prefix(while: { $0 == " " || $0 == "\t" }).isEmpty { if inLogins { flush() }; inLogins = (t == "logins:" || t.hasPrefix("logins: ")); continue }
            guard inLogins else { continue }
            let body = t.hasPrefix("- ") ? { flush(); return String(t.dropFirst(2)).trimmingCharacters(in: .whitespaces) }() : t
            guard let c = body.firstIndex(of: ":") else { continue }
            let k = body[..<c].trimmingCharacters(in: .whitespaces).lowercased(), v = MacIO.unquote(body[body.index(after: c)...])
            if k == "url" { url = v } else if k == "user" { user = v } else if k == "token" { token = v }
        }
        if inLogins { flush() }
        return out
    }

    public static func parseNetrc(_ content: String) -> [(machine: String, login: String, password: String)] {
        var tokens: [String] = []
        for raw in content.split(whereSeparator: \.isNewline) {
            let t = raw.trimmingCharacters(in: .whitespaces)
            if t.isEmpty || t.hasPrefix("#") { continue }
            if t.lowercased().hasPrefix("macdef ") { break }
            var cur = "", inQ = false
            for ch in t {
                if ch == "\"" { inQ.toggle() }
                else if !inQ && (ch == " " || ch == "\t") { if !cur.isEmpty { tokens.append(cur); cur = "" } }
                else { cur.append(ch) }
            }
            if !cur.isEmpty { tokens.append(cur) }
        }
        var out: [(String, String, String)] = [], machine = "", login = "", pass = "", i = 0
        func flush() { if !machine.isEmpty && !pass.isEmpty { out.append((machine, login, pass)) }; machine = ""; login = ""; pass = "" }
        while i < tokens.count {
            switch tokens[i].lowercased() {
            case "machine" where i + 1 < tokens.count: flush(); machine = tokens[i + 1]; i += 2
            case "default": flush(); i += 1
            case "login" where i + 1 < tokens.count: login = tokens[i + 1]; i += 2
            case "password" where i + 1 < tokens.count: pass = tokens[i + 1]; i += 2
            case "account" where i + 1 < tokens.count: i += 2
            default: i += 1
            }
        }
        flush(); return out
    }

    public static func parseNpmrc(_ content: String) -> [(registryHost: String, token: String)] {
        content.split(whereSeparator: \.isNewline).compactMap { raw in
            let t = raw.trimmingCharacters(in: .whitespaces)
            guard t.hasPrefix("//"), let m = t.range(of: ":_authToken=") else { return nil }
            let host = String(t[t.index(t.startIndex, offsetBy: 2)..<m.lowerBound]).split(separator: "/").first.map(String.init) ?? ""
            let tok = MacIO.unquote(t[m.upperBound...])
            return (!host.isEmpty && !tok.isEmpty) ? (host, tok) : nil
        }
    }

    public static func parseCargoCredentials(_ credentialsTOML: String, configTOML: String = "") -> [(name: String, origin: String, token: String)] {
        var custom: [String: String] = [:]
        for (sec, pairs) in parseINI(configTOML) where sec.hasPrefix("registries.") {
            if var idx = pairs.first(where: { $0.0 == "index" })?.1 {
                if idx.hasPrefix("sparse+") { idx = String(idx.dropFirst(7)) }
                if let orig = normalizeOrigin(idx) { custom[MacIO.unquote(sec.dropFirst(11))] = orig }
            }
        }
        return parseINI(credentialsTOML).compactMap { sec, pairs -> (String, String, String)? in
            guard let tok = pairs.first(where: { $0.0 == "token" })?.1, !tok.isEmpty else { return nil }
            if sec == "registry" { return ("crates.io", "https://crates.io", tok) }
            if sec.hasPrefix("registries.") {
                let name = MacIO.unquote(sec.dropFirst(11))
                return custom[name].map { (name, $0, tok) }
            }
            return nil
        }
    }

    public static func parsePypirc(_ content: String) -> [(section: String, repository: String, username: String, password: String)] {
        parseINI(content, allowColon: true).compactMap { sec, pairs in
            guard !sec.isEmpty, sec.lowercased() != "distutils" else { return nil }
            let m = Dictionary(pairs, uniquingKeysWith: { _, b in b })
            guard let pass = m["password"], !pass.isEmpty else { return nil }
            let repo = !(m["repository"] ?? "").isEmpty ? m["repository"]!
                : (sec.lowercased() == "pypi" ? "https://upload.pypi.org" : (sec.lowercased() == "testpypi" ? "https://test.pypi.org" : ""))
            guard !repo.isEmpty else { return nil }
            return (sec, repo, (m["username"] ?? "").isEmpty ? "__token__" : m["username"]!, pass)
        }
    }

    private static func extractSimpleKV(_ content: String, keys: [String]) -> String? {
        let ks = Set(keys.map { $0.lowercased() })
        return parseINI(content, allowColon: true).flatMap(\.pairs).first { ks.contains($0.0) && isLiteralSecretToken($0.1) }?.1
    }

    // MARK: - 3. Non-Standard Mail Discovery

    public struct DiscoveredLocalEmail: Sendable, Equatable {
        public let address, displayName: String
        public let localIncomingHost, localOutgoingHost: String?
    }

    public static let standardOAuthMailDomains: Set<String> = ["gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com"]

    public static func isStandardOAuthDomain(_ email: String) -> Bool {
        email.lastIndex(of: "@").map { standardOAuthMailDomains.contains(String(email[email.index(after: $0)...]).lowercased().trimmingCharacters(in: .whitespaces)) } ?? false
    }

    public static func discoverLocalEmailAccounts(
        homeDirectory: URL = FileManager.default.homeDirectoryForCurrentUser,
        meEmails: [String] = [], gitEmail: String = "", displayName: String = ""
    ) -> [DiscoveredLocalEmail] {
        var byEmail: [String: DiscoveredLocalEmail] = [:]
        func record(_ raw: String, name: String = "", imap: String? = nil, smtp: String? = nil) {
            let clean = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            guard clean.contains("@"), !clean.contains(" "), !clean.contains("noreply"), !clean.contains("users.noreply.github.com") else { return }
            let ex = byEmail[clean]
            byEmail[clean] = DiscoveredLocalEmail(
                address: clean, displayName: (ex?.displayName.isEmpty ?? true) ? name : ex!.displayName,
                localIncomingHost: ex?.localIncomingHost ?? imap, localOutgoingHost: ex?.localOutgoingHost ?? smtp
            )
        }
        SQLiteSnapshot.with(homeDirectory.appendingPathComponent("Library/Accounts/Accounts4.sqlite").path) { snap in
            snap.query("SELECT COALESCE(a.ZUSERNAME, ''), COALESCE(a.ZACCOUNTDESCRIPTION, ''), COALESCE(t.ZIDENTIFIER, '') FROM ZACCOUNT a LEFT JOIN ZACCOUNTTYPE t ON t.Z_PK = a.ZACCOUNTTYPE WHERE a.ZUSERNAME LIKE '%@%'") { r in
                let desc = r.string(1) ?? "", tid = (r.string(2) ?? "").lowercased()
                if tid.isEmpty || ["imap", "mail", "smtp", "exchange", "google", "yahoo", "aol"].contains(where: tid.contains) {
                    record(r.string(0) ?? "", name: desc.contains("@") ? displayName : desc)
                }
            }
        }
        meEmails.forEach { record($0, name: displayName) }
        if !gitEmail.isEmpty { record(gitEmail, name: displayName) }
        return byEmail.values.sorted {
            let l = isStandardOAuthDomain($0.address), r = isStandardOAuthDomain($1.address)
            return l != r ? !l : $0.address < $1.address
        }
    }

    // MARK: - 4. Password Vault Migration

    public struct ParsedVaultRecord: Sendable {
        public let candidate: MacVaultImportCandidate
        public let password: String
        public let totpSeed: String?
    }
    public enum VaultParseOutcome: Sendable {
        case ready(sourceLabel: String, records: [ParsedVaultRecord])
        case needsBitwardenPassword(sourceLabel: String, rawData: Data)
    }

    private static let highRiskKeywords = [
        "bank", "chase.com", "wellsfargo", "bofa", "bankofamerica", "citi.com", "sparkasse", "deutsche-bank",
        "commerzbank", "ing.de", "dkb.de", "n26.com", "revolut", "wise.com", "paypal", "amex", "americanexpress",
        "schwab", "fidelity", "vanguard", "robinhood", "coinbase", "binance", "kraken", "ledger", "trezor",
        "irs.gov", "elster.de", "gov.uk", "ssa.gov", "login.gov", "bund.de",
        "1password", "bitwarden", "dashlane", "lastpass", "keepass", "proton.me",
    ]

    public static func isHighRiskOrigin(_ origin: String, title: String = "") -> Bool {
        let hay = "\(origin) \(title)".lowercased()
        return highRiskKeywords.contains(where: hay.contains)
    }

    public static func normalizeOrigin(_ raw: String) -> String? {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty, let u = URL(string: t.contains("://") ? t : "https://\(t)"),
              let s = u.scheme?.lowercased(), s == "https" || s == "http", let h = u.host?.lowercased(), !h.isEmpty else { return nil }
        return u.port.map { "\(s)://\(h):\($0)" } ?? "\(s)://\(h)"
    }

    private static func makeLoginRecord(title: String, origin: String, username: String, password: String, totpSeed: String?) -> ParsedVaultRecord {
        let risk = isHighRiskOrigin(origin, title: title)
        return ParsedVaultRecord(
            candidate: MacVaultImportCandidate(id: UUID().uuidString, title: title.isEmpty ? (URL(string: origin)?.host ?? origin) : title, origin: origin, username: username, kind: "login", isHighRisk: risk, selected: !risk, hasTOTP: totpSeed != nil),
            password: password, totpSeed: totpSeed
        )
    }

    public static func parsePasswordExportFile(_ url: URL) throws -> VaultParseOutcome {
        let data = try Data(contentsOf: url), fn = url.lastPathComponent
        if (url.pathExtension.lowercased() == "json" || data.first == UInt8(ascii: "{")),
           let obj = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            if obj["encrypted"] as? Bool == true { return .needsBitwardenPassword(sourceLabel: "Bitwarden Encrypted (\(fn))", rawData: data) }
            if obj["accounts"] != nil { return .ready(sourceLabel: "Apple Passwords Exchange (\(fn))", records: parseCredentialExchangeJSON(obj)) }
            if obj["items"] != nil { return .ready(sourceLabel: "Bitwarden (\(fn))", records: parseBitwardenPlainJSON(obj)) }
        }
        if let text = String(data: data, encoding: .utf8) { return .ready(sourceLabel: "Passwords CSV (\(fn))", records: parseGenericPasswordCSV(text)) }
        throw TiloEngine.Problem.refused(code: "unreadable", reason: "Could not read that password export file.")
    }

    public static func parseCredentialExchangeJSON(_ root: [String: Any]) -> [ParsedVaultRecord] {
        var out: [ParsedVaultRecord] = []
        for acc in (root["accounts"] as? [[String: Any]]) ?? [] {
            for item in (acc["items"] as? [[String: Any]]) ?? [] {
                let title = (item["title"] as? String) ?? ""
                let origin = (((item["scope"] as? [String: Any])?["urls"] as? [String]) ?? []).compactMap(normalizeOrigin).first ?? ""
                var user = "", pass = "", totp: String?, sshKey: String?
                for cred in (item["credentials"] as? [[String: Any]]) ?? [] {
                    switch (cred["type"] as? String) ?? "" {
                    case "basic-auth":
                        user = ((cred["userName"] as? [String: Any])?["value"] as? String) ?? (cred["userName"] as? String) ?? user
                        pass = ((cred["password"] as? [String: Any])?["value"] as? String) ?? (cred["password"] as? String) ?? pass
                    case "totp": totp = (cred["secret"] as? String) ?? extractTOTPSeed((cred["uri"] as? String) ?? "")
                    case "ssh-key": sshKey = (cred["privateKey"] as? String) ?? ((cred["privateKey"] as? [String: Any])?["value"] as? String)
                    default: break
                    }
                }
                if let sshKey, !sshKey.isEmpty {
                    out.append(ParsedVaultRecord(candidate: MacVaultImportCandidate(id: UUID().uuidString, title: title.isEmpty ? "SSH Key" : title, origin: origin.isEmpty ? "ssh://github.com:22" : origin, username: "", kind: "ssh-key"), password: sshKey, totpSeed: nil))
                } else if !origin.isEmpty && !pass.isEmpty {
                    out.append(makeLoginRecord(title: title, origin: origin, username: user, password: pass, totpSeed: totp))
                }
            }
        }
        return out
    }

    public static func decryptBitwardenEncryptedJSON(_ rawData: Data, masterPassword: String) throws -> [ParsedVaultRecord] {
        guard let root = try JSONSerialization.jsonObject(with: rawData) as? [String: Any], root["encrypted"] as? Bool == true else {
            throw TiloEngine.Problem.refused(code: "invalid_export", reason: "That file is not a Bitwarden encrypted export.")
        }
        guard root["passwordProtected"] as? Bool == true, let salt = root["salt"] as? String, let cipher = root["data"] as? String else {
            throw TiloEngine.Problem.refused(code: "unsupported_format", reason: "Account-restricted Bitwarden exports cannot be decrypted offline; choose 'Password protected' in Bitwarden Export or unlock via the `bw` CLI.")
        }
        guard ((root["kdfType"] as? Int) ?? 0) == 0 else {
            throw TiloEngine.Problem.refused(code: "unsupported_kdf", reason: "Argon2id Bitwarden exports are best imported via Bitwarden's `bw` CLI unlock or PBKDF2 export.")
        }
        let iters = (root["kdfIterations"] as? Int) ?? 600_000
        guard (1000...5_000_000).contains(iters) else { throw TiloEngine.Problem.refused(code: "invalid_export", reason: "Invalid PBKDF2 iteration count.") }
        let (st, mk) = MacIO.pbkdf2(password: Data(masterPassword.utf8), salt: Data(salt.utf8), rounds: UInt32(iters), prf: CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), length: 32)
        guard st == kCCSuccess else { throw TiloEngine.Problem.refused(code: "crypto_error", reason: "Could not derive Bitwarden master key.") }
        let prk = SymmetricKey(data: mk)
        let encKey = HKDF<SHA256>.expand(pseudoRandomKey: prk, info: Data("enc".utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
        let macKey = HKDF<SHA256>.expand(pseudoRandomKey: prk, info: Data("mac".utf8), outputByteCount: 32)
        guard cipher.hasPrefix("2.") else { throw TiloEngine.Problem.refused(code: "unsupported_cipher", reason: "Unsupported Bitwarden cipher type (expected AES-256-CBC-HMAC-SHA256).") }
        let parts = String(cipher.dropFirst(2)).split(separator: "|", omittingEmptySubsequences: false)
        guard parts.count == 3, let iv = Data(base64Encoded: String(parts[0])), let ct = Data(base64Encoded: String(parts[1])),
              let expMAC = Data(base64Encoded: String(parts[2])), iv.count == 16 else {
            throw TiloEngine.Problem.refused(code: "invalid_export", reason: "Corrupted Bitwarden cipher string.")
        }
        let mac = Data(HMAC<SHA256>.authenticationCode(for: iv + ct, using: macKey))
        guard mac.count == expMAC.count, zip(mac, expMAC).reduce(UInt8(0), { $0 | ($1.0 ^ $1.1) }) == 0 else {
            throw TiloEngine.Problem.refused(code: "bad_password", reason: "Incorrect Bitwarden master password.")
        }
        let (decSt, plain) = MacIO.aes256CBCDecrypt(ciphertext: ct, key: encKey, iv: iv, options: CCOptions(kCCOptionPKCS7Padding))
        guard decSt == kCCSuccess else { throw TiloEngine.Problem.refused(code: "bad_password", reason: "Could not decrypt Bitwarden vault.") }
        guard let obj = try JSONSerialization.jsonObject(with: plain) as? [String: Any] else {
            throw TiloEngine.Problem.refused(code: "invalid_export", reason: "Decrypted Bitwarden payload is not valid JSON.")
        }
        return parseBitwardenPlainJSON(obj)
    }

    public static func parseBitwardenPlainJSON(_ root: [String: Any]) -> [ParsedVaultRecord] {
        ((root["items"] as? [[String: Any]]) ?? []).compactMap { item in
            guard (item["type"] as? Int) == 1, let login = item["login"] as? [String: Any],
                  let pass = login["password"] as? String, !pass.isEmpty,
                  let origin = (((login["uris"] as? [[String: Any]]) ?? []).compactMap { ($0["uri"] as? String).flatMap(normalizeOrigin) }).first else { return nil }
            return makeLoginRecord(title: (item["name"] as? String) ?? "", origin: origin, username: (login["username"] as? String) ?? "", password: pass, totpSeed: extractTOTPSeed((login["totp"] as? String) ?? ""))
        }
    }

    public static func findBitwardenCLI() -> String? { ["/opt/homebrew/bin/bw", "/usr/local/bin/bw", "/usr/bin/bw"].first { FileManager.default.isExecutableFile(atPath: $0) } }

    public static func unlockAndReadBitwardenCLI(masterPassword: String) throws -> [ParsedVaultRecord] {
        guard let bw = findBitwardenCLI() else { throw TiloEngine.Problem.refused(code: "unavailable", reason: "Bitwarden CLI (`bw`) is not installed on this Mac.") }
        var env = ProcessInfo.processInfo.environment; env["BW_TILO_UNLOCK_PASS"] = masterPassword
        guard let unlock = MacIO.runProcess(bw, args: ["unlock", "--raw", "--passwordenv", "BW_TILO_UNLOCK_PASS"], env: env), unlock.status == 0 else {
            throw TiloEngine.Problem.refused(code: "bad_password", reason: "Bitwarden CLI unlock failed (check master password or run `bw login`).")
        }
        let session = String(data: unlock.data, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !session.isEmpty else { throw TiloEngine.Problem.refused(code: "bad_password", reason: "Bitwarden CLI returned an empty session.") }
        defer { _ = MacIO.runProcess(bw, args: ["lock"]) }
        guard let list = MacIO.runProcess(bw, args: ["list", "items", "--session", session]),
              let items = try JSONSerialization.jsonObject(with: list.data) as? [[String: Any]] else { return [] }
        return parseBitwardenPlainJSON(["items": items])
    }

    public static func parseGenericPasswordCSV(_ csv: String) -> [ParsedVaultRecord] {
        let rows = parseCSVRows(csv)
        guard let hdr = rows.first?.map({ $0.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }) else { return [] }
        func col(_ names: [String]) -> Int? { names.compactMap(hdr.firstIndex(of:)).first }
        guard let urlC = col(["url", "login_uri", "website", "origin_url", "hostname"]), let passC = col(["password", "login_password"]) else { return [] }
        let titleC = col(["title", "name"]), userC = col(["username", "login_username", "user"]), otpC = col(["otpauth", "login_totp", "totp"])
        return rows.dropFirst().compactMap { row in
            guard urlC < row.count, passC < row.count, !row[passC].isEmpty, let origin = normalizeOrigin(row[urlC]) else { return nil }
            func get(_ i: Int?) -> String { i.flatMap { $0 < row.count ? row[$0] : nil } ?? "" }
            return makeLoginRecord(title: get(titleC), origin: origin, username: get(userC), password: row[passC], totpSeed: extractTOTPSeed(get(otpC)))
        }
    }

    private static func extractTOTPSeed(_ raw: String) -> String? {
        let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !t.isEmpty else { return nil }
        let src: String
        if t.lowercased().hasPrefix("otpauth://") {
            guard let s = URLComponents(string: t)?.queryItems?.first(where: { $0.name.lowercased() == "secret" })?.value else { return nil }
            src = s
        } else { src = t }
        let clean = src.uppercased().filter { ($0 >= "A" && $0 <= "Z") || ($0 >= "2" && $0 <= "7") }
        return clean.count >= 16 ? clean : nil
    }

    private static func parseCSVRows(_ input: String) -> [[String]] {
        var rows: [[String]] = [], row: [String] = [], field = "", inQ = false, i = 0
        let chars = Array(input)
        func finish() { row.append(field); field = ""; if !row.allSatisfy(\.isEmpty) { rows.append(row) }; row = [] }
        while i < chars.count {
            let ch = chars[i]
            if inQ {
                if ch == "\"" { if i + 1 < chars.count && chars[i + 1] == "\"" { field.append("\""); i += 1 } else { inQ = false } }
                else { field.append(ch) }
            } else if ch == "\"" { inQ = true }
            else if ch == "," { row.append(field); field = "" }
            else if ch == "\n" || ch == "\r" { if ch == "\r" && i + 1 < chars.count && chars[i + 1] == "\n" { i += 1 }; finish() }
            else { field.append(ch) }
            i += 1
        }
        if !field.isEmpty || !row.isEmpty { finish() }
        return rows
    }
}
#endif
