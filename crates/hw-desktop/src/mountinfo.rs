//! Linux: the mounts of `/proc/self/mountinfo`.

use std::path::Path;

use hw_core::dirops;

use crate::base::{Fail, OS_ERROR, Res};

pub const MOUNTINFO: &str = "/proc/self/mountinfo";
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// One mount.
#[derive(Debug, PartialEq, Eq)]
pub struct Mount {
    /// `major:minor`.
    pub device: Option<(u64, u64)>,
    pub point: Vec<u8>,
    /// The mount's own options, comma separated.
    pub options: Vec<u8>,
    pub kind: Vec<u8>,
    pub source: Vec<u8>,
    /// The file system's options, comma separated.
    pub super_options: Vec<u8>,
}

/// The kernel's octal escapes (`\040` for a space) undone.
fn unescape(field: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(field.len());
    let mut i = 0;
    while i < field.len() {
        if let [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] = &field[i..] {
            out.push((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'));
            i += 4;
        } else {
            out.push(field[i]);
            i += 1;
        }
    }
    out
}

pub fn parse(text: &[u8]) -> Vec<Mount> {
    let number = |b: &[u8]| std::str::from_utf8(b).ok()?.parse::<u64>().ok();
    let device = |f: &[u8]| {
        let colon = f.iter().position(|b| *b == b':')?;
        Some((number(&f[..colon])?, number(&f[colon + 1..])?))
    };
    text.split(|b| *b == b'\n')
        .filter_map(|line| {
            let f: Vec<&[u8]> = line.split(|b| *b == b' ').collect();
            let dash = f.iter().skip(6).position(|x| *x == b"-")? + 6;
            let after = |i: usize| f.get(dash + i).copied();
            Some(Mount {
                device: device(f[2]),
                point: unescape(f[4]),
                options: f[5].to_vec(),
                kind: after(1)?.to_vec(),
                source: unescape(after(2).unwrap_or_default()),
                super_options: after(3).unwrap_or_default().to_vec(),
            })
        })
        .collect()
}

/// The mounts listed in `path`; `os-error` when it cannot be read.
pub fn read(path: &Path) -> Res<Vec<Mount>> {
    dirops::open_path(path)
        .and_then(|f| dirops::read_capped(&f, MAX_BYTES))
        .ok()
        .flatten()
        .map(|t| parse(&t))
        .ok_or::<Fail>(OS_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_optional_fields() {
        let text = b"901 30 0:99 / /run/user/1000/a\\040b\\134c rw,nosuid shared:1 master:2 - \
            fuse.gocryptfs /srv/u/x\\011y rw,user_id=1000\nbroken line\n";
        let want = Mount {
            device: Some((0, 99)),
            point: b"/run/user/1000/a b\\c".to_vec(),
            options: b"rw,nosuid".to_vec(),
            kind: b"fuse.gocryptfs".to_vec(),
            source: b"/srv/u/x\ty".to_vec(),
            super_options: b"rw,user_id=1000".to_vec(),
        };
        assert_eq!(parse(text), [want]);
        assert_eq!(unescape(b"\\04"), b"\\04");
    }
}
