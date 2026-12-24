//! An order-keeping JSON tree for rewriting another tool's credential file (Claude's
//! `.credentials.json`). 1.x loaded the file with `json.loads` (a dict keeps its key
//! order) and wrote it back with `json.dumps(..., ensure_ascii=False,
//! separators=(",", ":"))`. serde_json's map sorts keys, so the write-back would reorder
//! the other tool's file; this tree keeps the order and every number exactly as written.
//!
//! Only documents that already passed the strict reader (`hw_core::json`: size, depth,
//! no duplicate key, finite numbers) are parsed here. String values may be secrets: the
//! tree is held in a `Secret` by its users and never printed (no `Debug` of values).

use hw_core::secret::Zeroize;

/// A JSON value with object keys in file order and numbers as their text.
pub enum Node {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Node>),
    Obj(Vec<(String, Node)>),
}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Node([redacted])")
    }
}

impl Zeroize for Node {
    fn zeroize(&mut self) {
        match self {
            Self::Num(s) | Self::Str(s) => s.zeroize(),
            Self::Arr(v) => v.iter_mut().for_each(Zeroize::zeroize),
            Self::Obj(v) => v.iter_mut().for_each(|(k, n)| {
                k.zeroize();
                n.zeroize();
            }),
            Self::Null | Self::Bool(_) => {}
        }
    }
}

struct P<'a> {
    b: &'a [u8],
    i: usize,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Option<()> {
        self.ws();
        (self.b.get(self.i) == Some(&c)).then(|| self.i += 1)
    }

    fn hex4(&mut self) -> Option<u32> {
        let s = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(s, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        self.eat(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let cp = if (0xd800..0xdc00).contains(&hi) {
                                if self.b.get(self.i..self.i + 2) != Some(b"\\u") {
                                    return None;
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xdc00..0xe000).contains(&lo) {
                                    return None;
                                }
                                0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
                            } else {
                                hi
                            };
                            char::from_u32(cp)?
                        }
                        _ => return None,
                    };
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return None,
                c => out.push(c),
            }
        }
        String::from_utf8(out).ok()
    }

    fn value(&mut self, depth: usize) -> Option<Node> {
        if depth > 64 {
            return None;
        }
        self.ws();
        match *self.b.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b'}').is_some() {
                    return Some(Node::Obj(v));
                }
                loop {
                    let k = self.string()?;
                    self.eat(b':')?;
                    v.push((k, self.value(depth + 1)?));
                    if self.eat(b',').is_some() {
                        continue;
                    }
                    self.eat(b'}')?;
                    return Some(Node::Obj(v));
                }
            }
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b']').is_some() {
                    return Some(Node::Arr(v));
                }
                loop {
                    v.push(self.value(depth + 1)?);
                    if self.eat(b',').is_some() {
                        continue;
                    }
                    self.eat(b']')?;
                    return Some(Node::Arr(v));
                }
            }
            b'"' => self.string().map(Node::Str),
            b't' if self.b[self.i..].starts_with(b"true") => {
                self.i += 4;
                Some(Node::Bool(true))
            }
            b'f' if self.b[self.i..].starts_with(b"false") => {
                self.i += 5;
                Some(Node::Bool(false))
            }
            b'n' if self.b[self.i..].starts_with(b"null") => {
                self.i += 4;
                Some(Node::Null)
            }
            _ => {
                let start = self.i;
                while self.i < self.b.len()
                    && matches!(
                        self.b[self.i],
                        b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
                    )
                {
                    self.i += 1;
                }
                let t = std::str::from_utf8(&self.b[start..self.i]).ok()?;
                // The strict reader already checked the number; keep its exact text.
                t.parse::<f64>().ok()?;
                Some(Node::Num(t.to_owned()))
            }
        }
    }
}

/// Parses a JSON document (already checked by the strict reader).
pub fn parse(bytes: &[u8]) -> Option<Node> {
    let mut p = P { b: bytes, i: 0 };
    let v = p.value(0)?;
    p.ws();
    (p.i == bytes.len()).then_some(v)
}

fn escape(s: &str, out: &mut Vec<u8>) {
    out.push(b'"');
    for ch in s.chars() {
        match ch {
            '"' => out.extend_from_slice(b"\\\""),
            '\\' => out.extend_from_slice(b"\\\\"),
            '\n' => out.extend_from_slice(b"\\n"),
            '\r' => out.extend_from_slice(b"\\r"),
            '\t' => out.extend_from_slice(b"\\t"),
            '\u{8}' => out.extend_from_slice(b"\\b"),
            '\u{c}' => out.extend_from_slice(b"\\f"),
            c if (c as u32) < 0x20 => {
                out.extend_from_slice(format!("\\u{:04x}", c as u32).as_bytes());
            }
            c => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    out.push(b'"');
}

impl Node {
    /// Compact text, as 1.x `json.dumps(doc, ensure_ascii=False, separators=(",", ":"))`.
    pub fn write_compact(&self, out: &mut Vec<u8>) {
        match self {
            Self::Null => out.extend_from_slice(b"null"),
            Self::Bool(true) => out.extend_from_slice(b"true"),
            Self::Bool(false) => out.extend_from_slice(b"false"),
            Self::Num(t) => out.extend_from_slice(t.as_bytes()),
            Self::Str(s) => escape(s, out),
            Self::Arr(v) => {
                out.push(b'[');
                for (i, n) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    n.write_compact(out);
                }
                out.push(b']');
            }
            Self::Obj(v) => {
                out.push(b'{');
                for (i, (k, n)) in v.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    escape(k, out);
                    out.push(b':');
                    n.write_compact(out);
                }
                out.push(b'}');
            }
        }
    }

    /// The member `key` of an object.
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Node> {
        match self {
            Self::Obj(v) => v.iter_mut().find(|(k, _)| k == key).map(|(_, n)| n),
            _ => None,
        }
    }

    /// Sets `key` (in place when present, else appended, as a Python dict does).
    pub fn set(&mut self, key: &str, value: Node) -> bool {
        let Self::Obj(v) = self else {
            return false;
        };
        if let Some((_, n)) = v.iter_mut().find(|(k, _)| k == key) {
            *n = value;
        } else {
            v.push((key.to_owned(), value));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_numbers_and_text() {
        let src = "{ \"z\": 1, \"a\": [1.50, -0, 2e3, true, null], \"\u{e9}\": \"x\\\"y\\n\\u00e9\\ud83d\\ude00\\u0001\" }";
        let n = parse(src.as_bytes()).unwrap();
        let mut out = Vec::new();
        n.write_compact(&mut out);
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "{\"z\":1,\"a\":[1.50,-0,2e3,true,null],\"\u{e9}\":\"x\\\"y\\n\u{e9}\u{1f600}\\u0001\"}"
        );
        let mut n = parse(b"{\"o\":{\"a\":1,\"b\":2}}").unwrap();
        assert!(n.get_mut("o").unwrap().set("a", Node::Str("v".into())));
        assert!(n.get_mut("o").unwrap().set("c", Node::Num("3".into())));
        let mut out = Vec::new();
        n.write_compact(&mut out);
        assert_eq!(out, b"{\"o\":{\"a\":\"v\",\"b\":2,\"c\":3}}");
        for bad in [
            &b"{"[..],
            b"{\"a\":}",
            b"[1,]",
            b"\"\\ud800\"",
            b"{} x",
            b"\"a\x01\"",
        ] {
            assert!(parse(bad).is_none(), "{:?}", String::from_utf8_lossy(bad));
        }
        assert_eq!(
            format!("{:?}", Node::Str("fixture-secret".into())),
            "Node([redacted])"
        );
    }
}
