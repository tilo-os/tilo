//! Which page addresses can be handed directly to another of the person's devices.

use url::Url;

/// Keep the full address or decline the handoff. A query or fragment can select an
/// entirely different document, and the receiving browser uses its own profile.
#[must_use]
pub fn page_to_continue(address: &str) -> Option<String> {
    if address.len() > 2048
        || address.trim() != address
        || address.chars().any(char::is_control)
        || address.contains('\\')
    {
        return None;
    }
    let (_, rest) = address.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) {
        return None;
    }
    let url = Url::parse(address).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.as_str().len() > 2048
        || url.domain().is_some_and(sensitive)
        || !url
            .path_segments()?
            .all(|part| part.is_empty() || ordinary(part, "()"))
        || url.fragment().is_some_and(|part| !ordinary(part, "()"))
    {
        return None;
    }
    if let Some(query) = url.query() {
        // Only a single plain search. No signed links, forms, callback parameters,
        // nested URLs or opaque URL state, even when combined with a real search.
        let (key, value) = query.split_once('=')?;
        if !matches!(key, "q" | "query" | "search") || !ordinary(value, "()?'!,+") {
            return None;
        }
    }
    Some(url.into())
}

/// Read one path segment, anchor or search value. Reject nested escapes and separators.
fn ordinary(part: &str, punctuation: &str) -> bool {
    if part.is_empty() || part.len() > 384 || part.contains(['&', '=']) {
        return false;
    }
    let Some((text, _)) = url::form_urlencoded::parse(part.as_bytes()).next() else {
        return false;
    };
    if text.trim().is_empty()
        || sensitive(&text)
        || (text.len() >= 24 && text.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
    {
        return false;
    }
    text.chars().all(|c| {
        c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.' | '~') || punctuation.contains(c)
    }) && text.split(|c: char| !c.is_alphanumeric()).all(|word| {
        // Long opaque runs and mixed alphanumeric keys are not article names.
        word.chars().count() <= 32
            && !(word.len() >= 16
                && (word.bytes().all(|b| b.is_ascii_hexdigit())
                    || word.bytes().any(|b| b.is_ascii_digit())
                        && word.bytes().any(|b| b.is_ascii_alphabetic())))
    })
}

fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let compact: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    // Also catch spellings split across punctuation, such as sign-in and reset_password.
    let sensitive = [
        "callback",
        "login",
        "signin",
        "oauth",
        "authorize",
        "authenticate",
        "token",
        "apikey",
        "secret",
        "credential",
        "password",
        "passwd",
        "magiclink",
        "signature",
    ];
    sensitive.iter().any(|&marker| compact.contains(marker))
        || lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(
                word,
                "auth"
                    | "sso"
                    | "saml"
                    | "otp"
                    | "key"
                    | "reset"
                    | "recover"
                    | "recovery"
                    | "verify"
                    | "verification"
                    | "confirm"
                    | "magic"
                    | "invite"
                    | "session"
                    | "signed"
            )
        })
}

#[cfg(test)]
mod tests {
    use super::page_to_continue;

    #[test]
    fn continuing_a_page_preserves_the_document_search_and_section() {
        for address in [
            "https://example.org/read",
            "https://example.org/search?q=red+fox",
            "https://example.org/search?q=What+is+C%2B%2B%3F",
            "https://example.org/?q=Stra%C3%9Fen%20in%20Berlin#Kapitel-2",
            "http://[::1]:8080/article#section-2",
        ] {
            assert_eq!(page_to_continue(address).as_deref(), Some(address));
        }
    }

    #[test]
    fn a_sensitive_or_ambiguous_address_is_never_shortened_and_offered() {
        for address in [
            "https://person:secret@example.org/",
            "https://secret@example.org/",
            "https://@example.org/",
            "https:///example.org/",
            "file:///tmp/document",
            "tilo://open#item",
            "data:text/plain,hello",
            "about:blank",
            "javascript:alert(1)",
            "http:example.org",
            "https://exa\nmple.org/",
            "https://example.org/auth/callback",
            "https://login.example.org/",
            "https://example.org/sign-in/continue",
            "https://example.org/forgotPassword/short",
            "https://example.org/reset-password/9089da4",
            "https://example.org/%72eset/secret",
            "https://example.org/download?sig=secret",
            "https://example.org/?q=dogs&code=1",
            "https://example.org/?q=%26code%3D1",
            "https://example.org/#access_token=private",
            "https://example.org/#access_token",
            "https://example.org/#/login/user",
            "https://example.org/path/18e63649d0c64e8e",
            "https://example.org/0ec467a2-15d2-4184-92b2-e62faa363851",
            &format!("https://example.org/{}", "x".repeat(2048)),
        ] {
            assert!(page_to_continue(address).is_none(), "{address}");
        }
    }
}
