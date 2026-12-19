//! [`tree_id`] matches `git write-tree` for an index containing the selected regular files and
//! symbolic links. The owner-execute bit determines each regular file's Git mode. Selection skips
//! `.git` entries at any depth, any top-level entry named `target`, and cache-tagged subdirectories.

use std::fs;
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

/// The first bytes of a `CACHEDIR.TAG` file, as the Cache Directory Tagging Specification states them.
const TAGGED: &[u8] = b"Signature: 8a477f597d28d172789f06886806bc55";

pub(crate) fn tree_id(top: &Path) -> Result<String, String> {
    let id = tree(top, true)?.unwrap_or_else(|| object("tree", &[]));
    Ok(hex(&id))
}

/// `None` tells the caller to omit an empty subtree, as Git's index does.
fn tree(dir: &Path, top: bool) -> Result<Option<[u8; 20]>, String> {
    let failed =
        |path: &Path, error: io::Error| format!("{} cannot be read: {error}", path.display());
    let mut entries = Vec::new();
    for entry in fs::read_dir(dir).map_err(|error| failed(dir, error))? {
        let entry = entry.map_err(|error| failed(dir, error))?;
        let name = entry.file_name();
        let bytes = name.as_bytes().to_vec();
        if bytes == b".git" || (top && bytes == b"target") {
            continue;
        }
        let path = entry.path();
        let found = fs::symlink_metadata(&path).map_err(|error| failed(&path, error))?;
        let kind = found.file_type();
        let listed = if kind.is_dir() {
            if tagged(&path) {
                continue;
            }
            match tree(&path, false)? {
                Some(id) => (bytes, "40000", id),
                None => continue,
            }
        } else if kind.is_symlink() {
            let target = fs::read_link(&path).map_err(|error| failed(&path, error))?;
            (
                bytes,
                "120000",
                object("blob", target.as_os_str().as_bytes()),
            )
        } else if kind.is_file() {
            let mode = if found.permissions().mode() & 0o100 == 0 {
                "100644"
            } else {
                "100755"
            };
            (bytes, mode, blob(&path, found.len())?)
        } else {
            return Err(format!(
                "{} is a kind of entry that a Git tree holds no form of",
                path.display()
            ));
        };
        entries.push(listed);
    }
    if entries.is_empty() {
        return Ok(None);
    }
    // Git sorts a tree's entries by name and compares a directory's name with a `/` appended.
    let key = |(name, mode, _): &(Vec<u8>, &str, [u8; 20])| {
        let mut key = name.clone();
        if *mode == "40000" {
            key.push(b'/');
        }
        key
    };
    entries.sort_by_key(key);
    let mut body = Vec::new();
    for (name, mode, id) in &entries {
        body.extend_from_slice(mode.as_bytes());
        body.push(b' ');
        body.extend_from_slice(name);
        body.push(0);
        body.extend_from_slice(id);
    }
    Ok(Some(object("tree", &body)))
}

fn tagged(dir: &Path) -> bool {
    let mut head = Vec::new();
    fs::File::open(dir.join("CACHEDIR.TAG"))
        .and_then(|file| file.take(TAGGED.len() as u64).read_to_end(&mut head))
        .is_ok_and(|_| head == TAGGED)
}

fn blob(path: &Path, length: u64) -> Result<[u8; 20], String> {
    let failed = |error: io::Error| format!("{} cannot be read: {error}", path.display());
    let mut file = fs::File::open(path).map_err(failed)?;
    let mut hash = Sha1::new();
    hash.update(format!("blob {length}\0").as_bytes());
    let mut chunk = vec![0u8; 1 << 16];
    let mut read = 0u64;
    loop {
        let count = file.read(&mut chunk).map_err(failed)?;
        if count == 0 {
            break;
        }
        read = read.saturating_add(count as u64);
        hash.update(&chunk[..count]);
    }
    if read != length {
        return Err(format!(
            "{} changed its length while it was read",
            path.display()
        ));
    }
    Ok(hash.finish())
}

fn object(kind: &str, body: &[u8]) -> [u8; 20] {
    let mut hash = Sha1::new();
    hash.update(format!("{kind} {}\0", body.len()).as_bytes());
    hash.update(body);
    hash.finish()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) struct Sha1 {
    state: [u32; 5],
    block: [u8; 64],
    filled: usize,
    length: u64,
}

impl Sha1 {
    pub(crate) fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xefcd_ab89,
                0x98ba_dcfe,
                0x1032_5476,
                0xc3d2_e1f0,
            ],
            block: [0; 64],
            filled: 0,
            length: 0,
        }
    }

    pub(crate) fn update(&mut self, mut bytes: &[u8]) {
        self.length = self.length.wrapping_add(bytes.len() as u64);
        while !bytes.is_empty() {
            let take = (64 - self.filled).min(bytes.len());
            self.block[self.filled..self.filled + take].copy_from_slice(&bytes[..take]);
            self.filled += take;
            bytes = &bytes[take..];
            if self.filled == 64 {
                compress(&mut self.state, &self.block);
                self.filled = 0;
            }
        }
    }

    pub(crate) fn finish(mut self) -> [u8; 20] {
        let bits = self.length.wrapping_mul(8);
        let mut pad = vec![0x80u8];
        pad.resize((119 - self.filled) % 64 + 1, 0);
        self.update(&pad);
        self.update(&bits.to_be_bytes());
        let mut digest = [0u8; 20];
        for (word, out) in self.state.iter().zip(digest.as_chunks_mut::<4>().0) {
            out.copy_from_slice(&word.to_be_bytes());
        }
        digest
    }
}

fn compress(state: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (at, word) in block.as_chunks::<4>().0.iter().enumerate() {
        w[at] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
    }
    for at in 16..80 {
        w[at] = (w[at - 3] ^ w[at - 8] ^ w[at - 14] ^ w[at - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (at, word) in w.iter().enumerate() {
        let (f, k) = match at {
            0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
            20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
            _ => (b ^ c ^ d, 0xca62_c1d6),
        };
        let next = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(*word);
        (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
    }
    for (held, added) in state.iter_mut().zip([a, b, c, d, e]) {
        *held = held.wrapping_add(added);
    }
}
