//! The compact form a history entry takes in a change message.
//!
//! An entry is a tree of JSON values; written as JSON text it repeats every
//! key name, quotes every string and spells ids and times out in decimal and
//! hex. Here every value is a one-byte tag and its body:
//!
//! | tag | value |
//! |---|---|
//! | `n` `f` `t` | null, false, true |
//! | `u` *n* / `i` *n* | the integer *n* / −1 − *n* |
//! | `d` *len* *text* | any other number, as its JSON text |
//! | `s` *len* *bytes* | a string, UTF-8 |
//! | `k` *n* | the *n*th of `WORDS` (keys and values every entry uses) |
//! | `r` *n* | the *n*th string written with `s`, `U` or `H` before it |
//! | `U` 22 digits | a lowercase hyphenated UUID |
//! | `H` 22 digits | 32 lowercase hex digits (a gesture) |
//! | `[` *n* | an array of *n* values |
//! | `{` *n* | an object of *n* keys (string values) each followed by its value |
//!
//! Numbers *n* and lengths are written six bits a byte, low bits first: a
//! byte below `0x40` ends the number, `0x40 + bits` continues it. A digit is
//! `'0' + bits` (six bits). Every byte but those inside strings is below
//! `0x80`, so the whole is UTF-8 and travels as a change message does. Keys
//! keep their order; a value decodes to exactly the tree it was written
//! from.
//!
//! `WORDS` only grows: a word's index is part of every stored entry.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::Value;

/// Strings entries use so often that each is written as two bytes. Append
/// only.
const WORDS: &[&str] = &[
    // The entry's own keys.
    "p",
    "r",
    "i",
    "w",
    "wp",
    "k",
    "pu",
    "gr",
    "f",
    "by",
    "s",
    "a",
    "u",
    "g",
    "c",
    // What it did.
    "did",
    "edit",
    "verb",
    "group",
    "history",
    "ty",
    "field",
    "path",
    "op",
    "old",
    "new",
    "args",
    "members",
    "count",
    "distinct",
    "item",
    "key",
    "cell",
    "action",
    "steps",
    "of",
    "set",
    "splice",
    "replace",
    "add",
    "insert",
    "remove",
    "move-to",
    "set-cell",
    "insert-row",
    "insert-column",
    "remove-row",
    "remove-column",
    // Who.
    "actor",
    "kind",
    "on_behalf_of",
    "member",
    "id",
    "label",
    // The actions resources carry.
    "at",
    "ops",
    "field-edit",
    "value",
    "row",
    "column",
    "raw",
    "text",
    "index",
    // A bot run's cause.
    "cb",
    "installation",
    "event",
    "depth",
    // A bot's appearance.
    "appearance",
    "name",
    "avatar",
    "persona",
    "service",
    "account",
];

fn word_index(text: &str) -> Option<u64> {
    static INDEX: OnceLock<HashMap<&'static str, u64>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            WORDS
                .iter()
                .enumerate()
                .map(|(i, &w)| (w, i as u64))
                .collect()
        })
        .get(text)
        .copied()
}

mod writer;

/// The message form of `value`.
#[must_use]
pub fn encode(value: &Value) -> String {
    encode_from(value).unwrap_or_default()
}

/// The message form of the JSON value `value` serializes to: what [`encode`] writes of
/// `serde_json::to_value(value)`, written as `value` serializes, with no JSON value built on the
/// way. `None` where `to_value` fails: a map keyed by what no JSON object is keyed by, or a
/// number out of JSON's range.
pub fn encode_from<T: serde::Serialize + ?Sized>(value: &T) -> Option<String> {
    let mut writer = writer::Writer::default();
    value.serialize(&mut writer).ok()?;
    // Every byte written is below 0x80 but those copied from strings.
    String::from_utf8(writer.out).ok()
}

/// The JSON text of the value `text` was written from; `None` when it is
/// not one whole value.
#[must_use]
pub fn decode(text: &str) -> Option<String> {
    String::from_utf8(json_of(text)?).ok()
}

/// [`decode`] as bytes: what an entry's reader parses, straight from the
/// message without building a value tree first.
pub(crate) fn json_of(text: &str) -> Option<Vec<u8>> {
    let mut reader = Reader {
        bytes: text.as_bytes(),
        at: 0,
        strings: Vec::new(),
        out: Vec::with_capacity(text.len().saturating_mul(2).min(64 * 1024)),
        max_out: text
            .len()
            .saturating_mul(16)
            .clamp(64 * 1024, 8 * 1024 * 1024),
    };
    reader.value(0)?;
    (reader.at == reader.bytes.len()).then_some(reader.out)
}

fn low_bits(n: impl Into<u128>) -> u8 {
    u8::try_from(n.into() & 0x3f).unwrap_or_default()
}

/// How many six-bit digits hold 128 bits.
const DIGITS: usize = 22;

/// The bits of a lowercase hyphenated UUID, which it is written back as: 32 lowercase hex
/// digits, with a hyphen after the 8th, 12th, 16th and 20th.
fn uuid_bits(text: &str) -> Option<u128> {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return None;
    }
    let mut bits = 0_u128;
    for (at, &byte) in bytes.iter().enumerate() {
        if matches!(at, 8 | 13 | 18 | 23) {
            if byte != b'-' {
                return None;
            }
        } else {
            bits = (bits << 4) | u128::from(lower_hex(byte)?);
        }
    }
    Some(bits)
}

/// The bits of 32 lowercase hex digits.
fn hex_bits(text: &str) -> Option<u128> {
    let bytes = text.as_bytes();
    if bytes.len() != 32 {
        return None;
    }
    bytes.iter().try_fold(0_u128, |bits, &byte| {
        Some((bits << 4) | u128::from(lower_hex(byte)?))
    })
}

/// What a lowercase hex digit stands for.
fn lower_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => byte.checked_sub(b'a').map(|digit| digit.wrapping_add(10)),
        _ => None,
    }
}

/// Deepest nesting a message is read to.
const MAX_DEPTH: usize = 64;

/// Reads a message and writes the JSON text of its value.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    /// Where each string written with `s`, `U` or `H` sits in `out`, quoted.
    strings: Vec<(usize, usize)>,
    out: Vec<u8>,
    max_out: usize,
}

impl Reader<'_> {
    fn check_out(&self, add: usize) -> Option<()> {
        (self.out.len().checked_add(add)? <= self.max_out).then_some(())
    }

    fn push_byte(&mut self, byte: u8) -> Option<()> {
        self.check_out(1)?;
        self.out.push(byte);
        Some(())
    }

    fn push_bytes(&mut self, bytes: &[u8]) -> Option<()> {
        self.check_out(bytes.len())?;
        self.out.extend_from_slice(bytes);
        Some(())
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at = self.at.checked_add(1)?;
        Some(byte)
    }

    fn number(&mut self) -> Option<u64> {
        let mut n = 0u64;
        let mut shift = 0u32;
        loop {
            let byte = self.byte()?;
            if byte >= 0x80 || shift >= 64 || (shift == 60 && byte > 0x0f) {
                return None;
            }
            n |= u64::from(byte & 0x3f).checked_shl(shift)?;
            if byte < 0x40 {
                return Some(n);
            }
            shift = shift.checked_add(6)?;
        }
    }

    fn length(&mut self) -> Option<usize> {
        let n = usize::try_from(self.number()?).ok()?;
        (n <= self.bytes.len().checked_sub(self.at)?).then_some(n)
    }

    fn text(&mut self) -> Option<&str> {
        let len = self.length()?;
        let end = self.at.checked_add(len)?;
        let text = std::str::from_utf8(self.bytes.get(self.at..end)?).ok()?;
        self.at = end;
        Some(text)
    }

    fn digits(&mut self) -> Option<u128> {
        let mut bits = 0u128;
        for step in 0..DIGITS {
            let digit = self.byte()?.checked_sub(b'0').filter(|d| *d < 0x40)?;
            let shift = u32::try_from(step.checked_mul(6)?).ok()?;
            if shift == 126 && digit > 0x03 {
                return None;
            }
            bits |= u128::from(digit).checked_shl(shift)?;
        }
        Some(bits)
    }

    fn decimal(&mut self, n: impl std::fmt::Display) -> Option<()> {
        use std::io::Write as _;
        let _ = write!(self.out, "{n}");
        (self.out.len() <= self.max_out).then_some(())
    }

    /// Write the string tagged `tag` as a JSON string.
    fn string(&mut self, tag: u8) -> Option<()> {
        let start = self.out.len();
        match tag {
            b'k' => {
                let word = WORDS.get(usize::try_from(self.number()?).ok()?)?;
                self.check_out(word.len().checked_add(2)?)?;
                self.out.push(b'"');
                self.out.extend_from_slice(word.as_bytes());
                self.out.push(b'"');
                return Some(());
            }
            b'r' => {
                let earlier = usize::try_from(self.number()?).ok()?;
                let (from, to) = *self.strings.get(earlier)?;
                self.check_out(to.checked_sub(from)?)?;
                self.out.extend_from_within(from..to);
                return Some(());
            }
            b'U' => {
                let mut buffer = uuid::Uuid::encode_buffer();
                let uuid = uuid::Uuid::from_u128(self.digits()?);
                let text = uuid.hyphenated().encode_lower(&mut buffer);
                self.check_out(text.len().checked_add(2)?)?;
                self.out.push(b'"');
                self.out.extend_from_slice(text.as_bytes());
                self.out.push(b'"');
            }
            b'H' => {
                let mut buffer = uuid::Uuid::encode_buffer();
                let uuid = uuid::Uuid::from_u128(self.digits()?);
                let text = uuid.simple().encode_lower(&mut buffer);
                self.check_out(text.len().checked_add(2)?)?;
                self.out.push(b'"');
                self.out.extend_from_slice(text.as_bytes());
                self.out.push(b'"');
            }
            b's' => {
                let len = self.length()?;
                let end = self.at.checked_add(len)?;
                let text = std::str::from_utf8(self.bytes.get(self.at..end)?).ok()?;
                self.at = end;
                quote(&mut self.out, text, self.max_out)?;
            }
            _ => return None,
        }
        self.strings.push((start, self.out.len()));
        Some(())
    }

    fn value(&mut self, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.byte()? {
            b'n' => self.push_bytes(b"null")?,
            b'f' => self.push_bytes(b"false")?,
            b't' => self.push_bytes(b"true")?,
            b'u' => {
                let n = self.number()?;
                self.decimal(n)?;
            }
            b'i' => {
                let n = (!self.number()?).cast_signed();
                self.decimal(n)?;
            }
            b'd' => {
                let text = self.text()?;
                if text.len() > 128 {
                    return None;
                }
                // Only a JSON number, so the text stays one value.
                let number: serde_json::Number = text.parse().ok()?;
                self.decimal(number)?;
            }
            b'[' => {
                let count = self.length()?;
                self.push_byte(b'[')?;
                for index in 0..count {
                    if index > 0 {
                        self.push_byte(b',')?;
                    }
                    self.value(depth.checked_add(1)?)?;
                }
                self.push_byte(b']')?;
            }
            b'{' => {
                let count = self.length()?;
                self.push_byte(b'{')?;
                for index in 0..count {
                    if index > 0 {
                        self.push_byte(b',')?;
                    }
                    let tag = self.byte()?;
                    self.string(tag)?;
                    self.push_byte(b':')?;
                    self.value(depth.checked_add(1)?)?;
                }
                self.push_byte(b'}')?;
            }
            tag => self.string(tag)?,
        }
        Some(())
    }
}

/// Append `text` as a JSON string.
fn quote(out: &mut Vec<u8>, text: &str, max_out: usize) -> Option<()> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let hex = |nibble: u8| HEX.get(usize::from(nibble)).copied().unwrap_or(b'0');
    let bytes = text.as_bytes();
    let mut needed = 2_usize;
    for &b in bytes {
        needed = needed.checked_add(match b {
            b'"' | b'\\' | b'\n' | b'\r' | b'\t' => 2,
            0..0x20 => 6,
            _ => 1,
        })?;
    }
    if out.len().checked_add(needed)? > max_out {
        return None;
    }
    out.push(b'"');
    let mut plain = 0;
    for (at, &byte) in bytes.iter().enumerate() {
        let escape: &[u8] = match byte {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0..0x20 => b"",
            _ => continue,
        };
        out.extend_from_slice(bytes.get(plain..at).unwrap_or_default());
        if escape.is_empty() {
            out.extend_from_slice(b"\\u00");
            out.push(hex(byte >> 4));
            out.push(hex(byte & 0xf));
        } else {
            out.extend_from_slice(escape);
        }
        plain = at.saturating_add(1);
    }
    out.extend_from_slice(bytes.get(plain..).unwrap_or_default());
    out.push(b'"');
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(value: &Value) -> String {
        let text = encode(value);
        let json = decode(&text).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&json).ok().as_ref(),
            Some(value),
            "{text:?}"
        );
        text
    }

    tilo_test_env::scenario! {
        fn compact_values_read_back_as_written;

        phase appearance_keys_are_known_words;
        {
            for word in [
                "appearance",
                "name",
                "avatar",
                "persona",
                "service",
                "account",
            ] {
                // A word reference: `k` and the word's index, never the text.
                let encoded = encode(&serde_json::json!(word));
                assert!(
                    encoded.starts_with('k') && encoded.len() <= 3,
                    "{word}: {encoded:?}"
                );
            }
        }

        phase every_kind_of_value_reads_back_as_written;
        {
            let value = serde_json::json!({
                "did": "edit",
                "n": [null, true, false, 0, 63, 64, 4095, u64::MAX, -1, i64::MIN, 1.5, -0.25, 1e300],
                "s": ["", "plain", "größe ✓", "with \"quotes\" and \n", "\u{1}\t\\ \u{1f}", "a".repeat(5000)],
                "id": "00000000-0000-4000-8000-000000000001",
                "upper": "00000000-0000-4000-8000-00000000000A",
                "g": "3637f0e9bb384e6baa8092a0224f4267",
                "nested": {"z": 1, "a": {"b": [[], {}]}},
                "again": ["plain", "00000000-0000-4000-8000-000000000001"],
            });
            let text = round_trip(&value);
            assert!(
                text.bytes().filter(|b| *b >= 0x80).count() < 20,
                "only string content leaves ASCII"
            );
        }

        phase repeated_strings_and_known_words_take_two_bytes;
        {
            let once = encode(&serde_json::json!(["sheets.workbook"]));
            let twice = encode(&serde_json::json!(["sheets.workbook", "sheets.workbook"]));
            assert_eq!(twice.len(), once.len() + 2);
            assert_eq!(encode(&serde_json::json!("field-edit")).len(), 2);
            assert_eq!(
                encode(&serde_json::json!("3637f0e9bb384e6baa8092a0224f4267")).len(),
                23
            );
        }

        phase written_as_it_serializes_is_written_as_its_value;
        {
            /// Bytes, serialized as bytes rather than as a sequence.
            struct Bytes(Vec<u8>);
            impl serde::Serialize for Bytes {
                fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
                    to.serialize_bytes(&self.0)
                }
            }
            #[derive(serde::Serialize)]
            enum Kind {
                Unit,
                Newtype(u8),
                Tuple(i32, String),
                Struct { at: f32, ids: Vec<u128> },
            }
            #[derive(serde::Serialize)]
            struct Typed {
                #[serde(rename = "by")]
                name: String,
                again: &'static str,
                none: Option<u8>,
                #[serde(skip_serializing_if = "Option::is_none")]
                skipped: Option<u8>,
                kinds: Vec<Kind>,
                by_number: std::collections::BTreeMap<i64, char>,
                by_flag: std::collections::BTreeMap<bool, Option<()>>,
                bytes: Bytes,
                raw: Box<serde_json::value::RawValue>,
                floats: (f64, f64, f32),
                tuple: ((), u64, i128),
                #[serde(flatten)]
                flat: std::collections::BTreeMap<String, Value>,
            }
            let typed = Typed {
                name: "00000000-0000-4000-8000-000000000001".to_owned(),
                again: "00000000-0000-4000-8000-000000000001",
                none: None,
                skipped: None,
                kinds: vec![
                    Kind::Unit,
                    Kind::Newtype(7),
                    Kind::Tuple(-3, "edit".to_owned()),
                    Kind::Struct {
                        at: 0.1,
                        ids: vec![0, u128::from(u64::MAX)],
                    },
                ],
                by_number: [(-1, 'x'), (64, 'ß')].into(),
                by_flag: [(true, Some(()))].into(),
                bytes: Bytes(vec![0, 63, 64, 255]),
                raw: serde_json::value::RawValue::from_string(
                    r#"{"did": "edit", "z": [1, 2.5, "3637f0e9bb384e6baa8092a0224f4267"], "a": {}}"#
                        .to_owned(),
                )
                .unwrap(),
                floats: (f64::NAN, 1e300, -2.5),
                tuple: ((), u64::MAX, i128::from(i64::MIN)),
                flat: [("flat".to_owned(), serde_json::json!({"k": [true, null]}))].into(),
            };
            let value = serde_json::to_value(&typed).unwrap();
            assert_eq!(encode_from(&typed), Some(encode(&value)));
            round_trip(&value);
            // What a JSON value cannot hold has no message either.
            assert!(serde_json::to_value(u128::MAX).is_err());
            assert_eq!(encode_from(&u128::MAX), None);
            let keyed_by_list = std::collections::BTreeMap::from([(vec![1_u8], 1_u8)]);
            assert!(serde_json::to_value(&keyed_by_list).is_err());
            assert_eq!(encode_from(&keyed_by_list), None);
        }

        phase what_is_not_one_whole_value_is_refused;
        {
            let text = encode(&serde_json::json!({"a": [1, "two"]}));
            for end in 0..text.len() {
                if text.is_char_boundary(end) {
                    assert_eq!(decode(&text[..end]), None, "{end}");
                }
            }
            assert_eq!(decode(&format!("{text}n")), None);
            assert_eq!(decode("k\x68\x0f"), None, "no such word");
            assert_eq!(decode("r\x00"), None, "no earlier string");
            assert_eq!(decode("Z"), None);
            assert_eq!(decode(&"[\x01".repeat(100)), None, "nested too deep");
            assert_eq!(
                decode("s\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x7f\x03"),
                None
            );
        }
    }
}
