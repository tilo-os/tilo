//! The pieces of JSON this reads: a field of the flat object the development session
//! writes where it runs (`session.json`: control, runtime, state, bin, pid).

/// The string `key` holds in `text`, a flat JSON object.
pub fn string_field(text: &str, key: &str) -> Option<String> {
    let quoted = format!("\"{key}\"");
    let (_, after) = text.split_once(&quoted)?;
    let value = after.trim_start().strip_prefix(':')?.trim_start();
    let mut chars = value.strip_prefix('"')?.chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                '/' => out.push('/'),
                'u' => {
                    let code: String = chars.by_ref().take(4).collect();
                    out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?)?);
                }
                other => out.push(other),
            },
            other => out.push(other),
        }
    }
    None
}

/// The whole number `key` holds in `text`, a flat JSON object.
pub fn number_field(text: &str, key: &str) -> Option<u64> {
    let quoted = format!("\"{key}\"");
    let (_, after) = text.split_once(&quoted)?;
    let value = after.trim_start().strip_prefix(':')?.trim_start();
    let digits: String = value.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{number_field, string_field};

    #[test]
    fn reads_the_fields_the_session_writes() {
        let text = "{\n  \"control\": \"/run/a b/control.sock\",\n  \"runtime\": \"/r\\\"x\",\n  \"bin\": \"/b\"\n}";
        assert_eq!(
            string_field(text, "control").as_deref(),
            Some("/run/a b/control.sock")
        );
        assert_eq!(string_field(text, "runtime").as_deref(), Some("/r\"x"));
        assert_eq!(string_field(text, "bin").as_deref(), Some("/b"));
        assert_eq!(string_field(text, "state"), None);
        let text = "{\"control\": \"/c\", \"pid\": 4321}";
        assert_eq!(number_field(text, "pid"), Some(4321));
        assert_eq!(number_field(text, "control"), None);
    }
}
