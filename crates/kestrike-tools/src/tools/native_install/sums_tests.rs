use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::{archives, hashed, line, names, patch_set, patches, selected};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::red_green::evidence::tests::mkfifo;
use crate::tools::json_field::document::Stop;

type Listing = io::Result<std::vec::IntoIter<io::Result<OsString>>>;

#[track_caller]
fn refusal(answer: Result<String, Stop>) -> String {
    let stop = answer.expect_err("the word is refused");
    assert_eq!(
        (stop.code, stop.named, stop.stdout.as_str()),
        (1, true, ""),
        "{}",
        stop.stderr
    );
    stop.stderr
}

fn listing(names: &[&str]) -> Listing {
    let names: Vec<io::Result<OsString>> = names.iter().map(|name| Ok(name.into())).collect();
    Ok(names.into_iter())
}

#[test]
fn a_listing_gives_the_names_with_the_suffix_and_no_leading_dot_in_byte_order() {
    let listed = [
        "b.patch",
        "a.patch",
        ".hidden.patch",
        ".patch",
        "c.patch.orig",
        "patch",
        "B.patch",
        "-x.patch",
        "0004 spaced.patch",
        "\u{e9}.patch",
        "a\n.patch",
    ];
    let selected_patches = selected(Path::new("d"), ".patch", listing(&listed));
    let ordered = [
        "-x.patch",
        "0004 spaced.patch",
        "B.patch",
        "a\n.patch",
        "a.patch",
        "b.patch",
        "\u{e9}.patch",
    ];
    assert_eq!(selected_patches, Ok(ordered.map(str::to_owned).to_vec()));
    let none = selected(Path::new("d"), ".a", listing(&["a.patch", ".a", "a"]));
    assert_eq!(none, Ok(Vec::new()));
}

#[test]
fn a_listing_that_fails_at_its_open_or_at_an_entry_gives_no_name() {
    let closed: Listing = Err(io::Error::other("closed"));
    assert_eq!(
        selected(Path::new("lib"), ".a", closed),
        Err("lib cannot be listed: closed".to_owned())
    );
    for cut in 0..=3 {
        let mut entries: Vec<io::Result<OsString>> =
            vec![Ok("a.a".into()), Ok("b.a".into()), Ok("c.o".into())];
        entries.insert(cut, Err(io::Error::other("cut")));
        assert_eq!(
            selected(Path::new("lib"), ".a", Ok(entries.into_iter())),
            Err("lib cannot be listed: cut".to_owned()),
            "a failed read at entry {cut}"
        );
    }
}

#[test]
fn a_selected_name_that_is_not_utf_8_is_refused_and_another_is_passed_over() {
    let named =
        |bytes: &[u8]| -> Listing { Ok(vec![Ok(OsString::from_vec(bytes.to_vec()))].into_iter()) };
    assert_eq!(
        selected(Path::new("lib"), ".a", named(b"lib\xff.a")),
        Err("lib holds the entry `lib\\xff.a`, whose name is not UTF-8".to_owned())
    );
    assert_eq!(
        selected(Path::new("lib"), ".a", named(b"lib\xff.o")),
        Ok(Vec::new())
    );
}

#[test]
fn a_selected_name_that_holds_a_carriage_return_is_refused_and_another_is_passed_over() {
    assert_eq!(
        selected(Path::new("lib"), ".a", listing(&["a.a", "lib\rx.a"])),
        Err("lib holds the entry `lib\\rx.a`, whose name holds a carriage return".to_owned())
    );
    assert_eq!(
        selected(Path::new("lib"), ".a", listing(&["a.a", "lib\rx.o"])),
        Ok(vec!["a.a".to_owned()])
    );
}

#[test]
fn a_directory_that_is_absent_or_a_file_is_refused_by_its_listing() {
    let scratch = Scratch::new("sums-unlisted");
    let root = &scratch.0;
    fs::write(root.join("file"), "").unwrap();
    for name in ["absent", "file"] {
        let directory = root.join(name);
        let reason = names(&directory, ".a").expect_err("the listing is refused");
        let head = format!("{} cannot be listed: ", directory.display());
        assert!(reason.starts_with(&head), "{name}: {reason}");
        let reason = refusal(archives(directory.as_os_str()));
        assert!(reason.starts_with(&head), "{name}: {reason}");
    }
    let reason = refusal(patches(root.as_os_str()));
    let head = format!("{} cannot be listed: ", root.join("patches").display());
    assert!(reason.starts_with(&head), "{reason}");
}

#[test]
fn a_line_holds_the_digest_two_spaces_and_the_name_and_escapes_a_backslash_and_a_line_feed() {
    for (name, expected) in [
        ("librte_eal.a", "d  librte_eal.a\n"),
        (
            "patches/0004 spaced.patch",
            "d  patches/0004 spaced.patch\n",
        ),
        ("a\rb", "d  a\rb\n"),
        ("a\\b", "\\d  a\\\\b\n"),
        ("a\nb", "\\d  a\\nb\n"),
        ("\\n\n\\", "\\d  \\\\n\\n\\\\\n"),
    ] {
        assert_eq!(line("d", name), expected, "{name:?}");
    }
}

struct Short(Vec<u8>);

impl Write for Short {
    fn write(&mut self, block: &[u8]) -> io::Result<usize> {
        let taken = block.len().min(7);
        self.0.extend_from_slice(&block[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("no space"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_hash_covers_the_bytes_of_the_opened_regular_file_and_the_sink_takes_the_same_bytes() {
    let scratch = Scratch::new("sums-hashed");
    let root = &scratch.0;
    let bytes: Vec<u8> = (0..100_000u32).map(|at| (at % 251) as u8).collect();
    fs::write(root.join("file"), &bytes).unwrap();
    fs::write(root.join("empty"), "").unwrap();
    symlink("file", root.join("link")).unwrap();
    let mut copy = Vec::new();
    assert_eq!(hashed(&root.join("file"), &mut copy), Ok(hexdigest(&bytes)));
    assert_eq!(copy, bytes);
    let mut short = Short(Vec::new());
    assert_eq!(
        hashed(&root.join("link"), &mut short),
        Ok(hexdigest(&bytes))
    );
    assert_eq!(short.0, bytes);
    assert_eq!(hashed(&root.join("empty"), io::sink()), Ok(hexdigest(b"")));
    let file = root.join("file");
    let reason = hashed(&file, Full).expect_err("the failed copy is refused");
    let expected = format!(
        "{} cannot be hashed: writing its copy failed: no space",
        file.display()
    );
    assert_eq!(reason, expected);
}

#[test]
fn a_hash_refuses_an_entry_that_is_no_regular_file_or_does_not_open() {
    let scratch = Scratch::new("sums-unhashed");
    let root = &scratch.0;
    fs::create_dir(root.join("directory")).unwrap();
    mkfifo(&root.join("fifo"));
    symlink("nowhere", root.join("link-to-nothing")).unwrap();
    symlink("directory", root.join("link-to-directory")).unwrap();
    for name in ["directory", "fifo", "link-to-directory"] {
        let file = root.join(name);
        let expected = format!(
            "{} cannot be hashed: the entry is no regular file",
            file.display()
        );
        assert_eq!(hashed(&file, io::sink()), Err(expected), "{name}");
    }
    for name in ["link-to-nothing", "absent"] {
        let file = root.join(name);
        let reason = hashed(&file, io::sink()).expect_err("the open is refused");
        let head = format!("{} cannot be hashed: ", file.display());
        assert!(reason.starts_with(&head), "{name}: {reason}");
    }
}

#[test]
fn the_patch_set_digest_is_the_sha_256_of_the_lines_of_its_patches_in_byte_order() {
    let scratch = Scratch::new("sums-patches");
    let root = &scratch.0;
    let directory = root.join("patches");
    fs::create_dir(&directory).unwrap();
    let empty = format!("{}\n", hexdigest(b""));
    assert_eq!(patches(root.as_os_str()), Ok(empty));
    let set = [
        ("0002-second.patch", "second"),
        ("0001-first.patch", "first"),
        ("-extra.patch", "extra"),
        ("a\\b.patch", "escaped"),
    ];
    for (name, contents) in set {
        fs::write(directory.join(name), contents).unwrap();
    }
    fs::write(directory.join(".hidden.patch"), "hidden").unwrap();
    fs::write(directory.join("README"), "no patch").unwrap();
    let lines = format!(
        "{}  patches/-extra.patch\n{}  patches/0001-first.patch\n{}  patches/0002-second.patch\n\
         \\{}  patches/a\\\\b.patch\n",
        hexdigest(b"extra"),
        hexdigest(b"first"),
        hexdigest(b"second"),
        hexdigest(b"escaped"),
    );
    let digest = format!("{}\n", hexdigest(lines.as_bytes()));
    assert_eq!(patches(root.as_os_str()), Ok(digest.clone()));
    let mut sunk = Vec::new();
    let (names, set_digest) = patch_set(root, |name| {
        sunk.push(name.to_owned());
        Ok(io::sink())
    })
    .unwrap();
    let ordered = [
        "-extra.patch",
        "0001-first.patch",
        "0002-second.patch",
        "a\\b.patch",
    ];
    assert_eq!(names, ordered);
    assert_eq!(sunk, ordered);
    assert_eq!(format!("{set_digest}\n"), digest);
    let refused = patch_set(root, |name| match name {
        "0001-first.patch" => Err("no copy".to_owned()),
        _ => Ok(io::sink()),
    });
    assert_eq!(refused, Err("no copy".to_owned()));
    fs::create_dir(directory.join("0003-entry.patch")).unwrap();
    let reason = refusal(patches(root.as_os_str()));
    let expected = format!(
        "{} cannot be hashed: the entry is no regular file",
        directory.join("0003-entry.patch").display()
    );
    assert_eq!(reason, expected);
}

#[test]
fn archives_prints_one_line_for_each_static_archive_in_byte_order() {
    let scratch = Scratch::new("sums-archives");
    let root = &scratch.0;
    assert_eq!(archives(root.as_os_str()), Ok(String::new()));
    let set = [
        ("libspdk_nvme.a", "nvme"),
        ("libspdk_Log.a", "log"),
        ("librte_eal.a", "eal"),
        ("libisal.a", "isal"),
    ];
    for (name, contents) in set {
        fs::write(root.join(name), contents).unwrap();
    }
    fs::write(root.join("libspdk_nvme.so"), "shared").unwrap();
    fs::write(root.join(".libspdk_hidden.a"), "hidden").unwrap();
    fs::create_dir(root.join("pkgconfig")).unwrap();
    let lines = format!(
        "{}  libisal.a\n{}  librte_eal.a\n{}  libspdk_Log.a\n{}  libspdk_nvme.a\n",
        hexdigest(b"isal"),
        hexdigest(b"eal"),
        hexdigest(b"log"),
        hexdigest(b"nvme"),
    );
    assert_eq!(archives(root.as_os_str()), Ok(lines));
    fs::create_dir(root.join("libspdk_entry.a")).unwrap();
    let reason = refusal(archives(root.as_os_str()));
    let expected = format!(
        "{} cannot be hashed: the entry is no regular file",
        root.join("libspdk_entry.a").display()
    );
    assert_eq!(reason, expected);
}
