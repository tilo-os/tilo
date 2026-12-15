import Foundation

/// Privacy and secret-redaction filter applied to every string scraped from macOS.
public enum MacContextScrubber {
    private static let otpPhrases = [
        "verification code", "security code", "one-time code", "one time code",
        "one-time password", "one-time passcode", "login code", "sign-in code",
        "sign in code", "authentication code", "2fa code", "mfa code",
        "passcode is", "your code is", "use code ", "confirmation code",
        "confirm your email", "reset your password", "password reset", "magic link",
        "bestätigungscode", "sicherheitscode", "einmalcode", "verifizierungscode",
    ]

    private static let secretPatterns: [NSRegularExpression] = [
        #"\b(sk-(?:proj-|ant-)?[A-Za-z0-9_\-]{16,})\b"#,
        #"\b((?:sk|pk|rk)_(?:live|test)_[A-Za-z0-9]{16,})\b"#,
        #"\b(whsec_[A-Za-z0-9]{16,})\b"#,
        #"\b(gh[pousr]_[A-Za-z0-9]{20,})\b"#,
        #"\b(github_pat_[A-Za-z0-9_]{20,})\b"#,
        #"\b(xox[baprs]-[A-Za-z0-9\-]{12,})\b"#,
        #"\b(AKIA[0-9A-Z]{16})\b"#,
        #"\b(AIza[0-9A-Za-z_\-]{25,})\b"#,
        #"\b(glpat-[A-Za-z0-9_\-]{16,})\b"#,
        #"(?i)\bBearer\s+[A-Za-z0-9\-._~+/]+=*"#,
        #"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}\b"#,
        #"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)"#,
        #"(?i)\b(?:password|passwd|pwd|api[_-]?key|secret[_-]?key|access[_-]?token|refresh[_-]?token|client[_-]?secret)\s*[:=]\s*\S+"#,
        #"\b(?:\d[ -]*?){13,19}\b"#,
    ].compactMap { try? NSRegularExpression(pattern: $0) }

    private static let otpRegexes: [NSRegularExpression] = [
        #"(?i)^(?:G-)?\d{4,8}$"#,
        #"(?i)\b(?:code|pin|otp|tan)\s*(?:is|:|#)?\s*(?:G-)?\d{4,8}\b"#,
    ].compactMap { try? NSRegularExpression(pattern: $0) }

    public static func looksLikeOTPOrAuthAlert(_ text: String) -> Bool {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        let lower = trimmed.lowercased()
        if otpPhrases.contains(where: lower.contains) { return true }
        let range = NSRange(trimmed.startIndex..<trimmed.endIndex, in: trimmed)
        return otpRegexes.contains { $0.firstMatch(in: trimmed, range: range) != nil }
    }

    /// Redact before splitting a value into lines. A credential, including a
    /// private key block, can span more than one line in a visible editor.
    static func redactingSecrets(_ raw: String) -> String {
        var text = raw.replacingOccurrences(of: "\u{FFFC}", with: " ")
        for regex in secretPatterns {
            let range = NSRange(text.startIndex..<text.endIndex, in: text)
            text = regex.stringByReplacingMatches(in: text, range: range, withTemplate: "[redacted]")
        }
        return text
    }

    public static func cleanText(_ raw: String, maxChars: Int = 220) -> String {
        let text = redactingSecrets(raw)
        return truncate(text.split(whereSeparator: \.isWhitespace).joined(separator: " "), maxChars: maxChars)
    }

    public static func cleanMessageSnippet(_ raw: String, maxChars: Int = 180) -> String? {
        let cleaned = cleanText(raw, maxChars: maxChars)
        return (!cleaned.isEmpty && !looksLikeOTPOrAuthAlert(cleaned)) ? cleaned : nil
    }

    public static func sanitizeURL(_ raw: String) -> (domain: String, path: String)? {
        guard let url = URL(string: raw.trimmingCharacters(in: .whitespacesAndNewlines)),
              let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              var host = url.host?.lowercased(), !host.isEmpty else { return nil }
        if host.hasPrefix("www.") { host = String(host.dropFirst(4)) }
        if host == "localhost" || host == "127.0.0.1" || host == "::1" || host.hasSuffix(".local") { return nil }
        let lowerPath = url.path.lowercased()
        let authFragments = ["/oauth", "/callback", "/auth/", "/signin", "/login", "/sso", "/token", "/reset-password"]
        if authFragments.contains(where: lowerPath.contains) { return (host, "") }
        let safePath = cleanText(url.path, maxChars: 64)
        return (host, safePath == "/" ? "" : safePath)
    }

    public static func truncate(_ text: String, maxChars: Int) -> String {
        guard maxChars > 0 else { return "" }
        guard text.count > maxChars else { return text }
        return String(text[..<text.index(text.startIndex, offsetBy: maxChars)]).trimmingCharacters(in: .whitespaces)
    }
}
