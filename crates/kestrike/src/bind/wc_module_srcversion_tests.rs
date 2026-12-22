//! An approved module's file must declare the approved `srcversion`.
//!
//! The check of an approved module's file refuses `Module` naming the module for a file with no
//! `srcversion=` entry, or a first entry whose value differs from the module's or reaches the file's end
//! before its NUL.
//!
//! `declares` below states that rule over a whole file with a plain byte search and shares no code with
//! `bind::wc`. Each case is one module file with its label, refused or passing. A case is written
//! over the fixture host's approved module, the manifest's digest for it is recomputed from the same bytes,
//! and `Host::check_wc` runs, so the file's declaration is the only thing that can be at fault. A refused
//! file is followed by the same file with only its declaration repaired, which passes. The files are short
//! ones and ones longer than a read of `CHUNK` bytes, with the key or the value across a read's end.
//!
//! A premise is a statement a test needs and does not judge: the untouched fixture host passes, and
//! the rule gives each case its label. Each test collects its premise failures and its disagreements into a
//! list, lets the fixture go, and then asserts once that the list is empty.

use std::fs;

use super::fixture::{Fixture, SRCVERSION};
use super::host::CHUNK;
use super::wc::{WcError, WcModule, sha256};

/// The key of the entry that declares a module's `srcversion`.
const KEY: &[u8] = b"srcversion=";

/// A module file, what it shows, and whether its first `srcversion=` entry declares [`SRCVERSION`].
type Case = (String, Vec<u8>, bool);

#[unit_fixture]
/// The rule, over the whole file: the bytes after the first `srcversion=` up to the
/// first NUL equal `approved`. A file without the key, or without a NUL after it, declares nothing.
fn declares(file: &[u8], approved: &[u8]) -> bool {
    let Some(key) = file.windows(KEY.len()).position(|window| window == KEY) else {
        return false;
    };
    let value = &file[key + KEY.len()..];
    match value.iter().position(|&byte| byte == 0) {
        Some(nul) => &value[..nul] == approved,
        None => false,
    }
}

#[unit_fixture]
/// `len` bytes with the high bit set, which never form the ASCII key or a NUL.
fn filler(len: usize) -> Vec<u8> {
    (0..len).map(|at| (at % 251) as u8 | 0x80).collect()
}

/// The concatenation of `parts`.
fn file(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// The approved entry closed by its NUL.
fn entry() -> Vec<u8> {
    file(&[KEY, SRCVERSION.as_bytes(), b"\0"])
}

#[unit_fixture]
/// The result the rule gives a file of `module` with label `passes`.
fn ruled(module: &str, passes: bool) -> Result<(), WcError> {
    if passes {
        Ok(())
    } else {
        Err(WcError::Module(module.to_owned()))
    }
}

#[unit_fixture]
/// Writes each case over the fixture host's approved module with the manifest's digest recomputed, and
/// returns every failed premise and every case where `Host::check_wc` and the rule disagree.
fn disagreements(cases: &[Case]) -> Vec<String> {
    let fixture = Fixture::new(512);
    let manifest = Fixture::manifest_of(&fixture.host);
    let module = fixture
        .root
        .join(manifest.modules[0].file.strip_prefix("/").unwrap());
    let name = manifest.modules[0].name.clone();
    let mut found = Vec::new();
    let untouched = fixture.host.check_wc(&manifest);
    if untouched != Ok(()) {
        found.push(format!(
            "premise: the untouched fixture host returned {untouched:?}"
        ));
    }
    for (what, bytes, passes) in cases {
        if declares(bytes, SRCVERSION.as_bytes()) != *passes {
            found.push(format!(
                "premise: the rule does not give `{what}` the label {passes}"
            ));
            continue;
        }
        if let Err(error) = fs::write(&module, bytes) {
            found.push(format!("premise: `{what}` was not written: {error}"));
            continue;
        }
        let mut approved = manifest.clone();
        approved.modules[0].sha256 = sha256(bytes);
        let (got, expected) = (fixture.host.check_wc(&approved), ruled(&name, *passes));
        if got != expected {
            found.push(format!(
                "`{what}`: check_wc returned {got:?}, the rule gives {expected:?}"
            ));
        }
    }
    drop(fixture);
    found
}

/// A file with no `srcversion=` entry refuses `Module`, whatever else it holds: nothing, a module's other
/// bytes, the approved value alone, the key short of its `=`, or the key in another case. The same file with
/// the approved entry added passes.
#[test]
fn a_file_with_no_srcversion_entry_refuses_module() {
    let approved = SRCVERSION.as_bytes();
    let entry = entry();
    let long = filler(3 * CHUNK + 17);
    // The key's first nine bytes end the first read and `n` opens the second, with no `=` after it.
    let straddled = file(&[&filler(CHUNK - 9), b"srcversion", &filler(CHUNK)]);
    let cases: Vec<Case> = vec![
        ("an empty file".into(), Vec::new(), false),
        ("the approved entry alone".into(), entry.clone(), true),
        (
            "a module header and no entry".into(),
            file(&[b"\x7fELF\0", &filler(300), b"\0license=GPL\0"]),
            false,
        ),
        (
            "a module header and the approved entry".into(),
            file(&[b"\x7fELF\0", &filler(300), b"\0license=GPL\0", &entry]),
            true,
        ),
        (
            "the approved value with no key".into(),
            file(&[b"\x7fELF\0", approved, b"\0"]),
            false,
        ),
        (
            "the key without its `=`".into(),
            file(&[b"srcversion\0", approved, b"\0"]),
            false,
        ),
        (
            "the key in capitals".into(),
            file(&[b"SRCVERSION=", approved, b"\0"]),
            false,
        ),
        (
            "a file that ends inside the key".into(),
            file(&[b"\x7fELF\0", &KEY[..KEY.len() - 1]]),
            false,
        ),
        (
            "more than three reads with no entry".into(),
            long.clone(),
            false,
        ),
        (
            "more than three reads, then the approved entry".into(),
            file(&[&long, &entry]),
            true,
        ),
        (
            "the key without its `=` across a read's end".into(),
            straddled.clone(),
            false,
        ),
        (
            "the key without its `=` across a read's end, then the approved entry".into(),
            file(&[&straddled, &entry]),
            true,
        ),
    ];
    let found = disagreements(&cases);
    assert!(found.is_empty(), "{found:#?}");
}

/// A first entry whose value is not the approved one refuses `Module`: another value, the approved value
/// with a byte more or a byte fewer, an empty value, another case, each also when a later entry declares the
/// approved value. With the two entries in the other order the file passes.
#[test]
fn a_first_entry_with_another_value_refuses_module() {
    let approved = SRCVERSION.as_bytes();
    let entry = entry();
    let decoy: &[u8] = b"srcversion=FFFF\0";
    let lower = SRCVERSION.to_ascii_lowercase();
    // The differing byte is the value's last, and the value lies across the first read's end.
    let mut near = approved.to_vec();
    *near.last_mut().unwrap() ^= 1;
    let lead = filler(CHUNK - KEY.len() - 4);
    let cases: Vec<Case> = vec![
        ("another value".into(), decoy.to_vec(), false),
        (
            "another value, then the approved entry".into(),
            file(&[b"\x7fELF\0", decoy, &entry]),
            false,
        ),
        (
            "the approved entry, then another value".into(),
            file(&[b"\x7fELF\0", &entry, decoy]),
            true,
        ),
        (
            "the approved value and one byte more".into(),
            file(&[KEY, approved, b"X\0", &entry]),
            false,
        ),
        (
            "the approved value short of its last byte, closed by a NUL".into(),
            file(&[KEY, &approved[..approved.len() - 1], b"\0", &entry]),
            false,
        ),
        ("an empty value".into(), file(&[KEY, b"\0", &entry]), false),
        (
            "the approved value in lower case".into(),
            file(&[KEY, lower.as_bytes(), b"\0"]),
            false,
        ),
        (
            "a value that differs in its last byte, across a read's end".into(),
            file(&[&lead, KEY, &near, b"\0", &filler(CHUNK), &entry]),
            false,
        ),
        (
            "the approved value across a read's end".into(),
            file(&[&lead, KEY, approved, b"\0", &filler(CHUNK), decoy]),
            true,
        ),
    ];
    let found = disagreements(&cases);
    assert!(found.is_empty(), "{found:#?}");
}

/// A first entry that reaches the file's end before its NUL refuses `Module`: the approved value whole, each
/// of its prefixes down to the empty one, and the value across a read's end. The same file closed by a NUL
/// after the whole approved value passes.
#[test]
fn a_first_entry_cut_off_before_its_nul_refuses_module() {
    let approved = SRCVERSION.as_bytes();
    let mut cases: Vec<Case> = Vec::new();
    for kept in 0..=approved.len() {
        cases.push((
            format!(
                "the file ends after {kept} of the value's {} bytes",
                approved.len()
            ),
            file(&[b"\x7fELF\0", KEY, &approved[..kept]]),
            false,
        ));
    }
    cases.push((
        "the whole value, then a NUL".into(),
        file(&[b"\x7fELF\0", KEY, approved, b"\0"]),
        true,
    ));
    // The value starts in the first read and the file ends in the second.
    let lead = filler(CHUNK - KEY.len() - 4);
    cases.push((
        "the whole value across a read's end, then the file's end".into(),
        file(&[&lead, KEY, approved]),
        false,
    ));
    cases.push((
        "the whole value across a read's end, then a NUL".into(),
        file(&[&lead, KEY, approved, b"\0"]),
        true,
    ));
    // The key ends the second read, so the value would open the third.
    let lead = filler(2 * CHUNK - KEY.len());
    cases.push((
        "the key at a read's end, then the file's end".into(),
        file(&[&lead, KEY]),
        false,
    ));
    cases.push((
        "the key at a read's end, then half the value and the file's end".into(),
        file(&[&lead, KEY, &approved[..approved.len() / 2]]),
        false,
    ));
    cases.push((
        "the key at a read's end, then the whole value and a NUL".into(),
        file(&[&lead, KEY, approved, b"\0"]),
        true,
    ));
    let found = disagreements(&cases);
    assert!(found.is_empty(), "{found:#?}");
}

/// A file whose first entry is the approved value closed by a NUL passes: wherever the entry lies against
/// the end of a read, after a broken-off copy of the key, and before a later entry with another value.
#[test]
fn the_first_entry_with_the_approved_value_and_a_nul_passes() {
    let entry = entry();
    let mut cases: Vec<Case> = Vec::new();
    for at in (CHUNK - entry.len() - 1)..=(CHUNK + 1) {
        cases.push((
            format!("the approved entry at byte {at}"),
            file(&[&filler(at), &entry, &filler(2 * CHUNK)]),
            true,
        ));
    }
    cases.push((
        "the key's first nine bytes, a space, then the approved entry".into(),
        file(&[b"\x7fELF srcversio ", &entry]),
        true,
    ));
    cases.push((
        "the key's first six bytes run into the approved entry".into(),
        file(&[b"srcver", &entry]),
        true,
    ));
    cases.push((
        "the approved entry, then an entry with another value and one cut off".into(),
        file(&[&entry, b"srcversion=FFFF\0", KEY, b"FF"]),
        true,
    ));
    let found = disagreements(&cases);
    assert!(found.is_empty(), "{found:#?}");
}

/// With three approved modules, the refusal names the module whose file is at fault, and the first of them
/// in manifest order when two are: a second module's file with no entry, a third's cut off before its NUL.
#[test]
fn the_refusal_names_the_module_whose_file_is_at_fault() {
    let fixture = Fixture::new(512);
    let mut manifest = Fixture::manifest_of(&fixture.host);
    let others = [
        ("vfio", "/lib/vfio.ko"),
        ("vfio_pci_core", "/lib/vfio-pci-core.ko"),
    ];
    let sound = |name: &str| file(&[b"\x7fELF ", name.as_bytes(), b"\0", &entry()]);
    for (name, path) in others {
        fixture.file(
            &format!("sys/module/{name}/srcversion"),
            &format!("{SRCVERSION}\n"),
        );
        fixture.file(&format!("sys/module/{name}/initstate"), "live\n");
        manifest.modules.push(WcModule {
            name: name.into(),
            file: path.into(),
            sha256: String::new(),
            srcversion: SRCVERSION.into(),
        });
    }
    let no_entry = file(&[b"\x7fELF vfio\0license=GPL\0"]);
    let cut_off = file(&[b"\x7fELF vfio_pci_core\0", KEY, SRCVERSION.as_bytes()]);
    /// A label, the files of the second and third modules, and the module the rule names for the pair.
    type Pair = (&'static str, Vec<u8>, Vec<u8>, Option<&'static str>);
    let cases: [Pair; 4] = [
        (
            "both files sound",
            sound("vfio"),
            sound("vfio_pci_core"),
            None,
        ),
        (
            "the second module's file has no entry",
            no_entry.clone(),
            sound("vfio_pci_core"),
            Some("vfio"),
        ),
        (
            "the third module's file is cut off before its NUL",
            sound("vfio"),
            cut_off.clone(),
            Some("vfio_pci_core"),
        ),
        (
            "the second has no entry and the third is cut off",
            no_entry,
            cut_off,
            Some("vfio"),
        ),
    ];
    let mut found = Vec::new();
    for (what, second, third, named) in &cases {
        let mut approved = manifest.clone();
        let mut written = Ok(());
        for (index, bytes) in [(1, second), (2, third)] {
            let path = fixture.root.join(&others[index - 1].1[1..]);
            written = written
                .and(fs::create_dir_all(path.parent().unwrap()))
                .and(fs::write(&path, bytes));
            approved.modules[index].sha256 = sha256(bytes);
        }
        if let Err(error) = written {
            found.push(format!("premise: `{what}` was not written: {error}"));
            continue;
        }
        let labels = [
            declares(second, SRCVERSION.as_bytes()),
            declares(third, SRCVERSION.as_bytes()),
        ];
        let first = labels.iter().position(|declared| !declared);
        if first.map(|index| others[index].0) != *named {
            found.push(format!(
                "premise: the rule does not name {named:?} for `{what}`"
            ));
            continue;
        }
        let expected = named.map_or(Ok(()), |name| Err(WcError::Module(name.to_owned())));
        let got = fixture.host.check_wc(&approved);
        if got != expected {
            found.push(format!(
                "`{what}`: check_wc returned {got:?}, the rule gives {expected:?}"
            ));
        }
    }
    drop(fixture);
    assert!(found.is_empty(), "{found:#?}");
}
