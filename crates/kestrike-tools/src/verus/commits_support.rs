//! `commits_recorded.txt` holds one Git object a line: its kind, `commit` or `tree`, a space and the
//! hexadecimal of its bytes. An object's id is the SHA-1 of its kind, a space, the count of its bytes, a
//! NUL and the bytes. The caller supplies a commit's id and a path. [`blob_at`] reads the root tree by
//! the id in the commit and each directory's tree by the id in its parent tree, so the blob id it
//! returns depends on `path`, the supplied commit id and the object records. Changing an object's bytes
//! changes its computed id, and the lookup fails when it asks for the original id and no record
//! supplies it.

use std::collections::BTreeMap;

use sha1::{Digest, Sha1};

/// The commit, the root tree and the `scripts` tree of each commit a recorded document's head names.
pub const OBJECTS: &str = include_str!("commits_recorded.txt");

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes `digits` spell, two lowercase hexadecimal digits a byte.
fn unhex(digits: &str) -> Result<Vec<u8>, String> {
    let digit = |at: usize| match digits.as_bytes()[at] {
        byte @ b'0'..=b'9' => Ok(byte - b'0'),
        byte @ b'a'..=b'f' => Ok(byte - b'a' + 10),
        _ => Err(format!("a digit outside 0-9a-f at {at}")),
    };
    if !digits.len().is_multiple_of(2) {
        return Err("an odd count of digits".into());
    }
    (0..digits.len() / 2)
        .map(|at| Ok(digit(2 * at)? << 4 | digit(2 * at + 1)?))
        .collect()
}

/// `stored` maps each object's computed id to its kind and bytes. Each line holds the kind, one space
/// and lowercase hexadecimal byte pairs. A kind other than `commit` and `tree`, a line without the
/// space, a digit outside `0-9a-f`, an odd count of digits and an id that two lines give are errors.
fn stored(objects: &str) -> Result<BTreeMap<String, (&str, Vec<u8>)>, String> {
    let mut store = BTreeMap::new();
    for (number, line) in objects.lines().enumerate() {
        let fault = |words: String| format!("line {}: {words}", number + 1);
        let (kind, digits) = line
            .split_once(' ')
            .filter(|(kind, _)| matches!(*kind, "commit" | "tree"))
            .ok_or_else(|| fault("a kind, a space and the object's bytes".into()))?;
        let bytes = unhex(digits).map_err(fault)?;
        let mut digest = Sha1::new();
        digest.update(format!("{kind} {}\0", bytes.len()).as_bytes());
        digest.update(&bytes);
        let id = hex(&digest.finalize());
        if store.insert(id.clone(), (kind, bytes)).is_some() {
            return Err(fault(format!("the object {id} stands twice")));
        }
    }
    Ok(store)
}

/// The mode and the id of the entry `name` of the tree `bytes`: each entry is its mode, a space, its
/// name, a NUL and the 20 bytes of its id. The search reads the entries in order and compares each
/// whole name. A truncated entry that the search reaches is an error, and so is a tree whose entries
/// end before one is named `name`.
fn entry<'a>(bytes: &'a [u8], name: &str) -> Result<(&'a [u8], String), String> {
    let mut rest = bytes;
    while !rest.is_empty() {
        let space = rest.iter().position(|byte| *byte == b' ');
        let (mode, behind) = space
            .map(|at| (&rest[..at], &rest[at + 1..]))
            .ok_or("a tree ends inside an entry's mode")?;
        let nul = behind.iter().position(|byte| *byte == 0);
        let (found, behind) = nul
            .map(|at| (&behind[..at], &behind[at + 1..]))
            .ok_or("a tree ends inside an entry's name")?;
        let (id, behind) = behind
            .split_at_checked(20)
            .ok_or("a tree ends inside an entry's id")?;
        if found == name.as_bytes() {
            return Ok((mode, hex(id)));
        }
        rest = behind;
    }
    Err(format!("a tree holds no entry {name}"))
}

/// The id of the blob at `path` in the commit `commit`, read from `objects` alone: the commit under
/// its id, the tree its first line names, the tree of each directory of `path` under the id its entry
/// names, and the entry of the last component. Each directory's entry has mode `40000`, and the last
/// component's has mode `100644` or `100755`. The lookup fails on a line [`stored`] refuses, on a
/// commit or a tree that no line holds or that a line holds under the other kind, on a commit whose
/// first line is no `tree` line, on an entry of another mode and on a tree [`entry`] refuses.
pub fn blob_at(objects: &str, commit: &str, path: &str) -> Result<String, String> {
    let store = stored(objects)?;
    let object = |id: &str, kind: &str| match store.get(id) {
        Some((found, bytes)) if *found == kind => Ok(bytes.as_slice()),
        Some((found, _)) => Err(format!("{id} is a {found}, not a {kind}")),
        None => Err(format!("no {kind} {id}")),
    };
    let text = object(commit, "commit")?;
    let mut tree = text
        .strip_prefix(b"tree ")
        .and_then(|rest| rest.split_at_checked(40))
        .filter(|(_, rest)| rest.first() == Some(&b'\n'))
        .and_then(|(id, _)| std::str::from_utf8(id).ok())
        .ok_or("the commit opens with no tree line")?
        .to_owned();
    let (directories, file) = match path.rsplit_once('/') {
        Some((directories, file)) => (directories.split('/').collect(), file),
        None => (Vec::new(), path),
    };
    for directory in directories {
        let (mode, id) = entry(object(&tree, "tree")?, directory)?;
        if mode != b"40000" {
            return Err(format!("{directory} is no directory"));
        }
        tree = id;
    }
    let (mode, id) = entry(object(&tree, "tree")?, file)?;
    if !matches!(mode, b"100644" | b"100755") {
        return Err(format!("{file} is no regular file"));
    }
    Ok(id)
}
