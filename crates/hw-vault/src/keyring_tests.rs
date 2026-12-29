//! 1.x test_key_pipe_moves_exactly_the_key_and_drops_the_lf: a key counted and moved on,
//! never looked at.

use std::io::{Read, Write};

use super::*;

/// What comes out for a pipe that holds `data`, its writer gone.
fn moved(data: &[u8]) -> Option<Vec<u8>> {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(data).unwrap();
    drop(writer);
    let mut out = Vec::new();
    let mut key = std::fs::File::from(exact_key(&reader).ok()?);
    key.read_to_end(&mut out).unwrap();
    // What was not the key is still in the old pipe, unread.
    let left = rustix::io::ioctl_fionread(&reader).unwrap();
    assert_eq!(left as usize, data.len() - out.len());
    Some(out)
}

#[test]
fn exactly_the_key_goes_on() {
    let key = [b'a'; 64];
    assert_eq!(moved(&key).unwrap(), key);
    assert_eq!(moved(&[&key[..], b"\n"].concat()).unwrap(), key);
    for bad in [0, 1, 10, 63, 66, 128, 4000] {
        assert_eq!(moved(&vec![b'a'; bad]), None, "{bad}");
    }
}
