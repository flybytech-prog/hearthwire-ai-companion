//! A small Rust source scanner for the workspace tests (messages.rs, url_hosts.rs).
//!
//! It splits a file into code, comments and string literals (normal, raw and byte
//! strings, char literals vs lifetimes), so the tests look only at real string literals
//! in non-test code: every `#[cfg(test)]` item (a `mod` block or a single item) is cut out
//! by brace matching on the code tokens.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

/// The workspace root.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `.rs` file below `crates/*/src`, sorted.
pub fn source_files() -> Vec<PathBuf> {
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<_> = fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    let mut crates: Vec<_> = fs::read_dir(root().join("crates"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    crates.sort();
    for c in crates {
        if c.join("src").is_dir() {
            walk(&c.join("src"), &mut out);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tok {
    /// Code text (no comments, no literals).
    Code(String),
    /// A normal or raw string literal's contents (not byte strings).
    Str(String),
    /// Anything else that is not code (comments, byte strings, char literals).
    Other,
}

/// Splits `src` into tokens.
pub fn lex(src: &str) -> Vec<Tok> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut code = String::new();
    let mut i = 0;
    let flush = |code: &mut String, out: &mut Vec<Tok>| {
        if !code.is_empty() {
            out.push(Tok::Code(std::mem::take(code)));
        }
    };
    while i < b.len() {
        let c = b[i];
        let prev_ident = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        if c == b'/' && b.get(i + 1) == Some(&b'/') {
            flush(&mut code, &mut out);
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            out.push(Tok::Other);
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            flush(&mut code, &mut out);
            let mut depth = 0;
            while i < b.len() {
                if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if b[i] == b'*' && b.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    i += 1;
                }
            }
            out.push(Tok::Other);
            continue;
        }
        // Raw strings: r"..", r#".."#, br#".."#.
        let raw_start = if !prev_ident && c == b'r' {
            Some((i + 1, false))
        } else if !prev_ident && c == b'b' && b.get(i + 1) == Some(&b'r') {
            Some((i + 2, true))
        } else {
            None
        };
        if let Some((mut j, byte)) = raw_start {
            let mut hashes = 0;
            while b.get(j) == Some(&b'#') {
                hashes += 1;
                j += 1;
            }
            if b.get(j) == Some(&b'"') {
                flush(&mut code, &mut out);
                let start = j + 1;
                let close: String = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let end = src[start..].find(&close).map_or(b.len(), |k| start + k);
                if byte {
                    out.push(Tok::Other);
                } else {
                    out.push(Tok::Str(src[start..end].to_owned()));
                }
                i = (end + close.len()).min(b.len());
                continue;
            }
        }
        if c == b'"' || (!prev_ident && c == b'b' && b.get(i + 1) == Some(&b'"')) {
            flush(&mut code, &mut out);
            let byte = c == b'b';
            let mut j = i + if byte { 2 } else { 1 };
            let mut s = String::new();
            while j < b.len() && b[j] != b'"' {
                if b[j] == b'\\' {
                    s.push_str(&src[j..j + 2.min(b.len() - j)]);
                    j += 2;
                    continue;
                }
                let ch = src[j..].chars().next().unwrap();
                s.push(ch);
                j += ch.len_utf8();
            }
            out.push(if byte { Tok::Other } else { Tok::Str(s) });
            i = j + 1;
            continue;
        }
        if c == b'\'' {
            // A char literal ('x', '\n', '\u{..}', b'x') or a lifetime ('a).
            let rest = &src[i + 1..];
            let lit_len = if let Some(r) = rest.strip_prefix('\\') {
                r.find('\'').map(|k| k + 2)
            } else {
                let mut it = rest.chars();
                match (it.next(), it.next()) {
                    (Some(ch), Some('\'')) => Some(ch.len_utf8() + 1),
                    _ => None,
                }
            };
            if let Some(n) = lit_len {
                flush(&mut code, &mut out);
                out.push(Tok::Other);
                i += 1 + n;
                continue;
            }
        }
        let ch = src[i..].chars().next().unwrap();
        code.push(ch);
        i += ch.len_utf8();
    }
    flush(&mut code, &mut out);
    out
}

/// The tokens of `src` without its `#[cfg(test)]` items: a `mod` block (to its matching
/// `}`) or a single item (to its `;` when no `{` comes first).
pub fn non_test(src: &str) -> Vec<Tok> {
    const ATTR: &str = "#[cfg(test)]";
    let mut out = Vec::new();
    // Some((depth, seen_brace)) while inside a test item.
    let mut state: Option<(i32, bool)> = None;
    for t in lex(src) {
        let Tok::Code(c) = t else {
            if state.is_none() {
                out.push(t);
            }
            continue;
        };
        let mut kept = String::new();
        let mut rest = c.as_str();
        loop {
            if let Some((depth, seen)) = state.as_mut() {
                let mut end = None;
                for (idx, ch) in rest.char_indices() {
                    match ch {
                        '{' => {
                            *depth += 1;
                            *seen = true;
                        }
                        '}' => {
                            *depth -= 1;
                            if *seen && *depth == 0 {
                                end = Some(idx + 1);
                                break;
                            }
                        }
                        ';' if !*seen => {
                            end = Some(idx + 1);
                            break;
                        }
                        _ => {}
                    }
                }
                match end {
                    Some(k) => {
                        state = None;
                        rest = &rest[k..];
                    }
                    None => break,
                }
            } else if let Some(k) = rest.find(ATTR) {
                kept.push_str(&rest[..k]);
                rest = &rest[k + ATTR.len()..];
                state = Some((0, false));
            } else {
                kept.push_str(rest);
                break;
            }
        }
        if !kept.is_empty() {
            out.push(Tok::Code(kept));
        }
    }
    out
}

/// The non-test source files: test modules kept in their own file (`*_tests.rs`, pulled
/// in with `#[cfg(test)] #[path = ...]`) are skipped whole.
pub fn non_test_files() -> Vec<PathBuf> {
    source_files()
        .into_iter()
        .filter(|p| {
            !p.file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with("_tests.rs")
        })
        .collect()
}

/// `(name, value)` of every `const NAME: &str = "value";` in the tokens.
pub fn str_consts(toks: &[Tok]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for w in toks.windows(2) {
        if let (Tok::Code(c), Tok::Str(s)) = (&w[0], &w[1]) {
            let c = c.trim_end();
            let Some(head) = c.strip_suffix('=') else {
                continue;
            };
            let head = head.trim_end();
            let Some(head) = head
                .strip_suffix("&str")
                .or_else(|| head.strip_suffix("&'static str"))
            else {
                continue;
            };
            let head = head.trim_end().strip_suffix(':').unwrap_or("").trim_end();
            let Some(k) = head.rfind("const ") else {
                continue;
            };
            let name = head[k + 6..].trim();
            if !name.is_empty()
                && name
                    .chars()
                    .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            {
                out.push((name.to_owned(), s.clone()));
            }
        }
    }
    out
}

/// Every string literal in the tokens.
pub fn strings(toks: &[Tok]) -> Vec<String> {
    toks.iter()
        .filter_map(|t| match t {
            Tok::Str(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// The code text of the tokens (no comments, no literals).
pub fn code(toks: &[Tok]) -> String {
    toks.iter()
        .filter_map(|t| match t {
            Tok::Code(c) => Some(c.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn the_scanner_itself() {
    let src = r##"
const MSG_A: &str = "first sentence";
pub const MSG_B: &'static str = "second";
// const MSG_C: &str = "in a comment";
const URL: &str = r#"https://raw.example/x"#;
fn f() -> char { let _x = '{'; let _y: &'static str = "}"; '}' }
#[cfg(test)]
mod tests {
    const MSG_T: &str = "test only {";
    fn g() { let _ = "}"; }
}
const MSG_D: &str = "after the tests";
#[cfg(test)]
const MSG_E: &str = "single test item";
const MSG_F: &str = "last";
"##;
    let t = non_test(src);
    let names: Vec<String> = str_consts(&t).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names, ["MSG_A", "MSG_B", "URL", "MSG_D", "MSG_F"]);
    assert!(strings(&t).contains(&"https://raw.example/x".to_owned()));
    assert!(!strings(&t).iter().any(|s| s.contains("test only")));
}
