//! `--read-dropped HEX` (1.x core/droppedfile.py, plan D63): the text of one file dropped
//! on the Chat tab. The path comes as lower-case hex, so argv holds nothing a shell could
//! misread; the reply is the text or a code, never the path.
//!
//! Only a small regular text file is read: the last path component may not be a link,
//! nothing but a regular file is opened, the size is 1..=131072 bytes (which also refuses
//! `/proc` files), and a file on a kernel pseudo-filesystem is refused by its type in
//! `mountinfo` before it is opened (opening some of them has effects). When mountinfo names
//! no filesystem for the file, nothing is read. Runs nothing, writes nothing.

use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use hw_core::dirops::{self, Meta};

use crate::base::{Fail, Res, refuse};
use crate::json::J;
use crate::mountinfo;

const MAX_BYTES: u64 = 131_072;
const MAX_CHARS: usize = 32_000;
const MAX_HEX: usize = 8192;

/// Kernel interfaces, never user files (sysfs files report 4096 bytes, efivarfs variables
/// their real size, so the size rule alone is not enough).
const PSEUDO_FILESYSTEMS: [&str; 19] = [
    "proc",
    "sysfs",
    "efivarfs",
    "securityfs",
    "pstore",
    "debugfs",
    "tracefs",
    "cgroup",
    "cgroup2",
    "bpf",
    "configfs",
    "fusectl",
    "devpts",
    "mqueue",
    "hugetlbfs",
    "binfmt_misc",
    "autofs",
    "rpc_pipefs",
    "nsfs",
];

/// The absolute path in lower-case hex, else `None`.
pub fn decode_path(hex: &str) -> Option<PathBuf> {
    if hex.len() > MAX_HEX || !hex.len().is_multiple_of(2) || !crate::base::is_hex(hex) {
        return None;
    }
    let bytes: Vec<u8> = hex
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            std::str::from_utf8(p)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
        })
        .collect::<Option<_>>()?;
    (bytes.first() == Some(&b'/') && !bytes.contains(&0))
        .then(|| PathBuf::from(OsString::from_vec(bytes)))
}

fn open_error(e: &io::Error) -> Fail {
    Fail::Code(match e.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => "absent",
        io::ErrorKind::PermissionDenied => "unreadable",
        _ if crate::base::is_loop(e) => "not-file",
        _ => "os-error",
    })
}

fn under(path: &[u8], point: &[u8]) -> bool {
    let trimmed = point.strip_suffix(b"/").unwrap_or(point);
    path == point
        || path
            .strip_prefix(trimmed)
            .is_some_and(|r| r.first() == Some(&b'/'))
}

/// `major:minor` of a Linux device number.
fn device(dev: u64) -> (u64, u64) {
    (
        (dev >> 8 & 0xfff) | (dev >> 32 & 0xffff_f000),
        (dev & 0xff) | (dev >> 12 & 0xffff_ff00),
    )
}

/// `not-file` when the file is on a pseudo-filesystem: any mount of its device (a bind
/// mount shares it), else (a btrfs subvolume's device is in no line) the mount with the
/// longest point above its real path. No mountinfo or no such mount is `os-error`.
fn check_filesystem(path: &Path, m: &Meta, mounts: &Path) -> Res<()> {
    let mut all = mountinfo::read(mounts)?;
    all.retain(|x| x.device.is_some());
    let own = device(m.dev);
    let mut kinds: Vec<&[u8]> = all
        .iter()
        .filter(|x| x.device == Some(own))
        .map(|x| x.kind.as_slice())
        .collect();
    if kinds.is_empty() {
        let real = std::fs::canonicalize(path).map_err(|_| Fail::Code("os-error"))?;
        let best = all
            .iter()
            .filter(|x| under(real.as_os_str().as_bytes(), &x.point))
            .max_by_key(|x| x.point.len()) // The last of equals, as mounted later.
            .ok_or(Fail::Code("os-error"))?;
        kinds.push(&best.kind);
    }
    if kinds
        .iter()
        .any(|k| PSEUDO_FILESYSTEMS.iter().any(|p| p.as_bytes() == *k))
    {
        return refuse("not-file");
    }
    Ok(())
}

fn check_size(m: &Meta) -> Res<()> {
    if !m.is_file() || m.size == 0 {
        return refuse("not-file");
    }
    if m.size > MAX_BYTES {
        return refuse("too-large");
    }
    Ok(())
}

/// The file's text. `between` runs after the checks and before the open (tests swap the
/// file there).
fn read_text(path: &Path, mounts: &Path, between: &dyn Fn()) -> Res<String> {
    let before = dirops::lstat(path)
        .map_err(|e| open_error(&e))?
        .ok_or(Fail::Code("absent"))?;
    check_size(&before)?;
    check_filesystem(path, &before, mounts)?;
    between();
    let file = dirops::open_path(path).map_err(|e| open_error(&e))?;
    let m = dirops::meta(&file).map_err(|e| open_error(&e))?;
    if !m.same(&before) {
        return refuse("not-file"); // Swapped between the check and the open.
    }
    check_size(&m)?;
    // Not a byte more than the size it had: a file that grew meanwhile is refused.
    let data = dirops::read_capped(&file, m.size)
        .map_err(|e| open_error(&e))?
        .ok_or(Fail::Code("too-large"))?;
    if data.is_empty() {
        return refuse("not-file");
    }
    let text = String::from_utf8(data).map_err(|_| Fail::Code("not-text"))?;
    if text.contains('\0') {
        return refuse("not-text");
    }
    if text.chars().count() > MAX_CHARS {
        return refuse("too-long");
    }
    Ok(text)
}

/// The reply (module docs).
pub fn run(path: &Path, mounts: &Path) -> J {
    match read_text(path, mounts, &|| {}) {
        Ok(text) => J::obj([("ok", J::Bool(true)), ("text", J::Str(text))]),
        Err(Fail::Code(c)) => crate::base::error_reply(c),
        Err(Fail::Stopped) => crate::base::error_reply("os-error"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::{chmod, scratch, write};
    use std::os::unix::fs::symlink;

    fn word(path: &Path, info: &Path) -> String {
        let r = run(path, info);
        let key = if r.get("ok") == Some(&J::Bool(true)) {
            "text"
        } else {
            "error"
        };
        r.get(key).unwrap().as_str().unwrap().to_owned()
    }

    fn real(path: &Path) -> String {
        word(path, Path::new(mountinfo::MOUNTINFO))
    }

    #[test]
    fn a_text_file_is_read() {
        let d = scratch("drop-read");
        let f = d.join("notes \u{2013} \u{fc}n\u{ef}code.txt");
        let text = "Line one\nzwei \u{2013} drei\n".repeat(400);
        write(&f, text.as_bytes());
        assert_eq!(real(&f), text);
        // The caps: 32000 characters (not bytes), 131072 bytes.
        write(&f, "\u{20ac}".repeat(32_000).as_bytes());
        assert_eq!(real(&f), "\u{20ac}".repeat(32_000));
        for (n, want) in [
            (32_001, "too-long"),
            (131_072, "too-long"),
            (131_073, "too-large"),
            (10 << 20, "too-large"),
        ] {
            write(&f, &vec![b'a'; n]);
            assert_eq!(real(&f), want, "{n}");
        }
        for bad in [
            &b"\xff\xfe\x00binary"[..],
            b"abc\x00def",
            b"\xc3",
            b"\xed\xa0\x80",
        ] {
            write(&f, bad);
            assert_eq!(real(&f), "not-text", "{bad:?}");
        }
        let reply = run(&d.join("missing-name"), Path::new(mountinfo::MOUNTINFO)).text();
        assert_eq!(reply, r#"{"ok":false,"error":"absent"}"#);
    }

    #[test]
    fn only_a_plain_file_is_opened() {
        let d = scratch("drop-kind");
        write(&d.join("real.txt"), b"fine");
        symlink(d.join("real.txt"), d.join("link")).unwrap();
        symlink("/proc/self/environ", d.join("environ")).unwrap();
        write(&d.join("empty"), b"");
        for p in ["link", "environ", "empty", "."] {
            assert_eq!(real(&d.join(p)), "not-file", "{p}");
        }
        for p in [
            "/proc/self/environ",
            "/proc/self/status",
            "/sys/kernel/mm/transparent_hugepage/enabled",
            "/dev/null",
            "/dev/zero",
        ] {
            if Path::new(p).exists() {
                assert_eq!(real(Path::new(p)), "not-file", "{p}");
            }
        }
        assert_eq!(real(&d.join("nope/x.txt")), "absent");
        assert_eq!(real(&d.join("real.txt/x")), "absent");
        chmod(&d.join("real.txt"), 0);
        let root = hw_core::storage::Owner::current().0 == 0;
        assert_eq!(real(&d.join("real.txt")) == "unreadable", !root);
    }

    #[test]
    fn a_file_swapped_after_the_check_is_refused() {
        let d = scratch("drop-swap");
        let (a, b) = (d.join("a"), d.join("b"));
        write(&a, b"first");
        write(&b, b"second");
        let got = read_text(&a, Path::new(mountinfo::MOUNTINFO), &|| {
            std::fs::rename(&b, &a).unwrap();
        });
        assert_eq!(got, Err(Fail::Code("not-file")));
        // And one that grew.
        let got = read_text(&a, Path::new(mountinfo::MOUNTINFO), &|| {
            write(&a, &[b'x'; 131_073]);
        });
        assert_eq!(got, Err(Fail::Code("too-large")));
    }

    #[test]
    fn the_hex_rules() {
        for bad in [
            "", "2F746d70", "2f7", "zz", "2f 74", "746d70", "2f0074", "-2f", "0x2f", "2f\n",
        ] {
            assert_eq!(decode_path(bad), None, "{bad:?}");
        }
        assert_eq!(decode_path(&"2f".repeat(4097)), None);
        let longest = "2f".to_owned() + &"61".repeat(4095);
        assert_eq!(decode_path(&longest).unwrap().as_os_str().len(), 4096);
        assert_eq!(decode_path("2f746d70"), Some("/tmp".into()));
        assert_eq!(
            decode_path("2fff").unwrap().as_os_str().as_bytes(),
            b"/\xff"
        );
    }

    /// The filesystem rule on made-up mount tables.
    #[test]
    fn the_filesystem_is_looked_up_first() {
        let d = scratch("drop-mounts");
        let f = d.join("with space/x.txt");
        write(&f, b"hello");
        let info = d.join("mountinfo");
        let own = device(dirops::stat(&f).unwrap().dev);
        let other = (4095, 4095);
        let line = |dev: (u64, u64), point: &str, kind: &str| {
            let point = point.replace(' ', "\\040");
            let (a, b) = dev;
            format!("30 1 {a}:{b} / {point} rw,relatime shared:1 - {kind} none rw\n")
        };
        let ask = |text: &str| {
            write(&info, text.as_bytes());
            word(&f, &info)
        };
        for kind in PSEUDO_FILESYSTEMS {
            let t = line((0, 1), "/", "ext4") + &line(own, "/sys/x", kind);
            assert_eq!(ask(&t), "not-file", "{kind}");
        }
        assert_eq!(ask(&line(own, "/", "ext4")), "hello");
        // A bind mount: any line of the device decides.
        let t = line(own, "/", "ext4") + &line(own, d.to_str().unwrap(), "efivarfs");
        assert_eq!(ask(&t), "not-file");
        // An unlisted device: the longest mount point above the real path.
        let folder = f.parent().unwrap().to_str().unwrap().to_owned();
        let t = line(other, "/", "ext4") + &line(other, &folder, "debugfs");
        assert_eq!(ask(&t), "not-file");
        let t = line(other, "/", "efivarfs")
            + &line(other, &folder, "btrfs")
            + &line(other, &(folder.clone() + "-sibling"), "sysfs");
        assert_eq!(ask(&t), "hello");
        for none in [
            "",
            "garbage without fields\n",
            "1 2 x:y / / rw - ext4 a rw\n",
            &line(other, "/elsewhere", "ext4"),
        ] {
            assert_eq!(ask(none), "os-error", "{none}");
        }
        std::fs::remove_file(&info).unwrap();
        assert_eq!(word(&f, &info), "os-error");
    }
}
