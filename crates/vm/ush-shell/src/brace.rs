//! Brace expansion, bash's: `a{b,c}d` is `abd acd`, `{1..3}` is `1 2 3`,
//! `{01..10}` keeps the width, and a brace that is quoted, part of `${…}`,
//! or holds neither a comma nor a range is text.

const MAX_EXPANSIONS: usize = 16_384;
const MAX_OUTPUT_BYTES: usize = 4_194_304;
const MAX_STEPWISE_WORK: usize = MAX_OUTPUT_BYTES * 4;

/// Every word `text` stands for, in order; `text` itself when it has no
/// brace expression.
pub(crate) fn expand(text: &str) -> Vec<String> {
    if !text.as_bytes().contains(&b'{') {
        return vec![text.to_string()];
    }
    expand_stepwise(text).unwrap_or_else(|| vec![text.to_string()])
}

#[derive(Clone, Copy)]
enum Seq {
    Int(i64, u64, bool, usize, usize),
    Char(u8, u8, bool, usize),
}

impl Seq {
    const fn count(self) -> usize {
        match self {
            Self::Int(_, _, _, _, count) | Self::Char(_, _, _, count) => count,
        }
    }
    fn write_nth(self, idx: usize, out: &mut String) -> Option<()> {
        match self {
            Self::Int(start, step, asc, w, _) => {
                use std::fmt::Write;
                let d = u64::try_from(idx).ok()?.checked_mul(step)?;
                let n = if asc {
                    start.checked_add_unsigned(d)?
                } else {
                    start.checked_sub_unsigned(d)?
                };
                let _ = match (w > 0, n < 0) {
                    (true, true) => {
                        write!(out, "-{:0p$}", n.unsigned_abs(), p = w.saturating_sub(1))
                    }
                    (true, false) => write!(out, "{n:0w$}"),
                    (false, _) => write!(out, "{n}"),
                };
            }
            Self::Char(start, step, asc, _) => {
                let d = u8::try_from(idx).ok()?.checked_mul(step)?;
                let b = if asc {
                    start.checked_add(d)?
                } else {
                    start.checked_sub(d)?
                };
                out.push(char::from(b));
            }
        }
        Some(())
    }
}

enum FoundKind {
    Choice(Vec<usize>),
    Seq(Seq),
}

fn find_leftmost_brace(text: &str) -> (Option<(usize, usize, FoundKind)>, bool) {
    let bytes = text.as_bytes();
    let (mut stack, mut best, mut i) = (
        Vec::<(usize, Vec<usize>)>::new(),
        None::<(usize, usize, FoundKind)>,
        0_usize,
    );
    let (mut plain, mut ends_dollar) = (true, false);
    while let Some(&b) = bytes.get(i) {
        if let Some((next, ok)) = skip_quoted(text, i, b, true) {
            (plain, ends_dollar, i) = (plain && ok, false, next);
            continue;
        }
        match b {
            b'{' => {
                stack.push((i, Vec::new()));
                (ends_dollar, i) = (false, i.saturating_add(1));
            }
            b',' if !stack.is_empty() => {
                if let Some((_, c)) = stack.last_mut()
                    && c.len() <= MAX_EXPANSIONS
                {
                    c.push(i);
                }
                (ends_dollar, i) = (false, i.saturating_add(1));
            }
            b'}' if !stack.is_empty() => {
                if let Some((open, commas)) = stack.pop() {
                    let cand = if commas.is_empty() {
                        text.get(open.saturating_add(1)..i)
                            .and_then(parse_sequence)
                            .map(FoundKind::Seq)
                    } else {
                        Some(FoundKind::Choice(commas))
                    };
                    if let Some(kind) = cand
                        && best.as_ref().is_none_or(|b| open < b.0)
                    {
                        best = Some((open, i, kind));
                    }
                    if stack.is_empty() && best.is_some() {
                        return (best, false);
                    }
                }
                (ends_dollar, i) = (false, i.saturating_add(1));
            }
            _ => (ends_dollar, i) = (b == b'$', i.saturating_add(1)),
        }
    }
    (best, plain && stack.is_empty() && !ends_dollar)
}

fn next_chunk(text: &str, from: usize) -> usize {
    let bytes = text.as_bytes();
    let (mut depth, mut i) = (0_usize, from);
    while let Some(&b) = bytes.get(i) {
        if let Some((next, _)) = skip_quoted(text, i, b, true) {
            i = next;
            continue;
        }
        match b {
            b'{' if depth == 0 && i > from => return i,
            b'{' => (depth, i) = (depth.saturating_add(1), i.saturating_add(1)),
            b'}' if depth > 0 => {
                depth = depth.saturating_sub(1);
                i = i.saturating_add(1);
                if depth == 0 {
                    return i;
                }
            }
            _ => i = i.saturating_add(1),
        }
    }
    text.len()
}

enum FrameKind {
    Split(Vec<String>, usize),
    Seq(Seq, usize),
}

struct Frame(String, String, String, usize, FrameKind);

fn pop_frame(stack: &mut Vec<Frame>) -> Option<(String, String, usize)> {
    while let Some(top) = stack.last_mut() {
        let mut work = top.1.clone();
        let last = match &mut top.4 {
            FrameKind::Split(alts, next) => {
                let Some(alt) = alts.get_mut(*next).map(std::mem::take) else {
                    stack.pop();
                    continue;
                };
                work.push_str(&alt);
                *next = next.saturating_add(1);
                *next >= alts.len()
            }
            FrameKind::Seq(seq, next) => {
                if *next >= seq.count() {
                    stack.pop();
                    continue;
                }
                seq.write_nth(*next, &mut work)?;
                *next = next.saturating_add(1);
                *next >= seq.count()
            }
        };
        work.push_str(&top.2);
        let tail = top.3;
        let done = if last { stack.pop()?.0 } else { top.0.clone() };
        return Some((done, work, tail));
    }
    None
}

fn expand_stepwise(text: &str) -> Option<Vec<String>> {
    let (mut out, mut total_bytes, mut work_bytes) = (Vec::new(), 0_usize, 0_usize);
    let mut stack = vec![Frame(
        String::new(),
        String::new(),
        String::new(),
        0,
        FrameKind::Split(vec![String::new()], 0),
    )];
    while let Some((mut done, mut work, mut tail)) = pop_frame(&mut stack) {
        loop {
            if work.is_empty() && tail < text.len() {
                let end = next_chunk(text, tail);
                work.push_str(text.get(tail..end)?);
                tail = end;
            }
            work_bytes = work_bytes.saturating_add(work.len().max(1));
            if work_bytes > MAX_STEPWISE_WORK {
                return None;
            }
            let (found, can_commit) = find_leftmost_brace(&work);
            let Some((open, close, found)) = found else {
                if tail < text.len() {
                    if can_commit {
                        done.push_str(&work);
                        if done.len() > MAX_OUTPUT_BYTES {
                            return None;
                        }
                        work.clear();
                    } else {
                        let end = next_chunk(text, tail);
                        work.push_str(text.get(tail..end)?);
                        tail = end;
                    }
                    continue;
                }
                done.push_str(&work);
                if out.len() >= MAX_EXPANSIONS {
                    return None;
                }
                total_bytes = total_bytes
                    .checked_add(done.len())
                    .filter(|&b| b <= MAX_OUTPUT_BYTES)?;
                out.push(done);
                break;
            };
            let kind = match found {
                FoundKind::Choice(commas) => {
                    if commas.len() >= MAX_EXPANSIONS {
                        return None;
                    }
                    let mut alts = Vec::with_capacity(commas.len().saturating_add(1));
                    let mut start = open.saturating_add(1);
                    for c in commas.into_iter().chain(std::iter::once(close)) {
                        alts.push(work.get(start..c)?.to_string());
                        start = c.saturating_add(1);
                    }
                    FrameKind::Split(alts, 0)
                }
                FoundKind::Seq(seq) => {
                    let min_w = match seq {
                        Seq::Int(_, _, _, w, _) if w > 20 => w,
                        _ => 1,
                    };
                    if seq.count() > MAX_EXPANSIONS
                        || seq
                            .count()
                            .checked_mul(min_w)
                            .is_none_or(|b| b > MAX_OUTPUT_BYTES)
                    {
                        return None;
                    }
                    FrameKind::Seq(seq, 0)
                }
            };
            stack.push(Frame(
                done,
                work.get(..open)?.to_string(),
                work.get(close.saturating_add(1)..)?.to_string(),
                tail,
                kind,
            ));
            break;
        }
    }
    Some(out)
}

fn skip_quoted(text: &str, at: usize, b: u8, param: bool) -> Option<(usize, bool)> {
    match b {
        b'\\' => Some(skip_escape(text, at)),
        b'\'' | b'"' => Some(skip_quote(text, at, b)),
        b'$' if param && text.as_bytes().get(at.saturating_add(1)) == Some(&b'{') => {
            Some(skip_param(text, at.saturating_add(1)))
        }
        _ => None,
    }
}
fn skip_escape(text: &str, at: usize) -> (usize, bool) {
    let next = at.saturating_add(1);
    text.get(next..)
        .and_then(|s| s.chars().next())
        .map_or((text.len(), false), |c| {
            (next.saturating_add(c.len_utf8()), true)
        })
}
fn skip_quote(text: &str, at: usize, quote: u8) -> (usize, bool) {
    let bytes = text.as_bytes();
    let mut j = at.saturating_add(1);
    while let Some(&b) = bytes.get(j) {
        if b == b'\\' && quote == b'"' {
            j = skip_escape(text, j).0;
        } else if b == quote {
            return (j.saturating_add(1), true);
        } else {
            j = j.saturating_add(1);
        }
    }
    (text.len(), false)
}
fn skip_param(text: &str, open: usize) -> (usize, bool) {
    let bytes = text.as_bytes();
    let (mut depth, mut j) = (0_usize, open);
    while let Some(&b) = bytes.get(j) {
        if let Some((next, _)) = skip_quoted(text, j, b, false) {
            j = next;
            continue;
        }
        j = j.saturating_add(1);
        match b {
            b'{' => depth = depth.saturating_add(1),
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return (j, true);
                }
            }
            _ => {}
        }
    }
    (text.len(), false)
}

fn parse_sequence(inner: &str) -> Option<Seq> {
    let (start, rest) = inner.split_once("..")?;
    let (end, step) = match rest.split_once("..") {
        Some((_, c)) if c.contains("..") => return None,
        Some((b, c)) => (b, Some(c)),
        None => (rest, None),
    };
    let step: i64 = match step {
        Some(s) => s.parse().ok()?,
        None => 1,
    };
    let step = step.unsigned_abs().max(1);
    if let (Ok(a), Ok(b)) = (start.parse::<i64>(), end.parse::<i64>()) {
        let padded = |t: &str| {
            let digits = t.trim_start_matches(['-', '+']);
            digits.len() > 1 && digits.starts_with('0')
        };
        let width = if padded(start) || padded(end) {
            start.len().max(end.len())
        } else {
            0
        };
        let count = usize::try_from(
            a.abs_diff(b)
                .checked_div(step)
                .unwrap_or(0)
                .saturating_add(1),
        )
        .unwrap_or(usize::MAX);
        return Some(Seq::Int(a, step, a <= b, width, count));
    }
    let one = |t: &str| match t.as_bytes() {
        [b] if b.is_ascii_alphabetic() => Some(*b),
        _ => None,
    };
    let (a, b) = (one(start)?, one(end)?);
    let step = u8::try_from(usize::try_from(step).unwrap_or(1)).unwrap_or(u8::MAX);
    let count = usize::from(a.abs_diff(b))
        .checked_div(usize::from(step))
        .unwrap_or(0)
        .saturating_add(1);
    Some(Seq::Char(a, step, a <= b, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_ranges_and_widths() {
        assert_eq!(expand("a{b,c}d"), ["abd", "acd"]);
        assert_eq!(expand("{1..3}"), ["1", "2", "3"]);
        assert_eq!(expand("-{01..03}-"), ["-01-", "-02-", "-03-"]);
        assert_eq!(expand("{a,{1...3}}"), ["a", "{1...3}"]);
        assert_eq!(expand("{x}"), ["{x}"]);
        assert_eq!(expand("'{a,b}'"), ["'{a,b}'"]);
        assert_eq!(expand("${x}{a,b}"), ["${x}a", "${x}b"]);
        assert_eq!(expand("{a..e..2}"), ["a", "c", "e"]);
        assert_eq!(expand("{a,b}{1,2}"), ["a1", "a2", "b1", "b2"]);
    }

    #[test]
    fn nested_ranges_and_pathological_caps() {
        assert_eq!(expand("{1..{2,3}}"), ["1", "2", "1", "2", "3"]);
        assert_eq!(expand("{a,{b,c}}"), ["a", "b", "c"]);
        assert_eq!(expand("{$,x}{a,b}"), ["${a,b}", "xa", "xb"]);
        assert_eq!(expand("{a,b}".repeat(30).as_str()), ["{a,b}".repeat(30)]);
        assert_eq!(expand("{1..1000000000}"), ["{1..1000000000}"]);
        let deep_open = "{".repeat(10_000);
        assert_eq!(expand(&deep_open), [deep_open]);
        let over_deep = format!("{}b{}", "{a,".repeat(20_000), "}".repeat(20_000));
        assert_eq!(expand(&over_deep), [over_deep]);
    }
}
