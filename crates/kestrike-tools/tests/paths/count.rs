//! One case holds the private types named `Scratch` to a list. It reads every Rust file under
//! `crates/`, leaves out the files that `frozen_paths` of `chaos/project.yaml` covers, and holds the
//! files that define a type of that name to the checked helper's file and the files of
//! `EXCEPTIONS`. Each listed file says at each such definition, in one sentence of the line
//! comment (`//` or `///` lines) directly above it, why the type stays apart from the helper. The
//! helper's own text alone builds its type, its entries that make a value in the `tools` test
//! executable check the parent, and its drop removes by the
//! path the directory was made at, whatever a holder writes into the first field; it ignores a
//! failed removal and removes nothing once an entry has taken that path. So the case reads
//! definitions and their sentences, and one use of the name: an import that gives another type
//! the name, a `use` item with `as Scratch`, which it refuses in a file that is neither the
//! helper's nor listed. Behind such an import each use of a suite's own type reads as a use of
//! the helper. The scan reads lines of text. A definition is a line that starts, behind its
//! indentation and an optional visibility, with `struct`, `enum`, `union` or `type` and the
//! name. An import under the name is a line that holds `as Scratch` in a `use` item, which runs
//! from a line that starts, behind the same two, with `use` to the next line that holds `;`; the
//! text of a line from its first `//` on is no part of an item.

use std::fs;
use std::io::{ErrorKind, Read as _};
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use kestrike_tools::chaos_contract::{under, yaml_list};
use kestrike_tools::json::Text;

use crate::paths::tests::{Scratch, private_dir};
use crate::pre_push_checks::push::top;
use crate::scratch_support::scratch_root;

/// The file of the checked helper, below the repository's top.
const HELPER: &str = "crates/kestrike-tools/tests/paths/scratch.rs";

/// The words that open an exception's sentence. The reason follows them and ends with a full stop.
const OPENING: &str = "This `Scratch` stays apart from the tools crate's checked helper: ";

/// The files outside the frozen paths that keep a type named `Scratch` of their own, below the
/// repository's top, in ascending order.
const EXCEPTIONS: &[&str] = &[
    "crates/kept-threads/src/descriptor_tests.rs",
    "crates/kestrike-reconciler/src/fixture.rs",
    "crates/kestrike-tools/src/verify_receipts/row_copy.rs",
    "crates/kestrike-tools/tests/process_support/mod.rs",
    "crates/kestrike/src/bind/changes_absent_tests.rs",
    "crates/kestrike/src/host/config_tests.rs",
    "crates/kestrike/src/host/exit_tests.rs",
    "crates/kestrike/src/native/pci_tests.rs",
    "crates/kestrike/src/net/takeover_history_tests/gameday_export.rs",
    "crates/kestrike/src/net/world_tests.rs",
    "crates/kestrike/src/storage/device/spdk/connect_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/batch/run_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/owner_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/gated/hold_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/gated/reading_tests.rs",
    "crates/kestrike/src/storage/device/spdk/hardware_tests/siblings/owners_tests.rs",
    "crates/kestrike/src/storage/marklog_replay_tests.rs",
    "crates/kestrike/src/worker.rs",
    "crates/kestrike/tests/record_cli.rs",
    "crates/kestrike/tests/soak_cli.rs",
];

/// The line that opens the tag Cargo writes into a build directory, `CACHEDIR.TAG`: the signature
/// of a cache directory tag and the newline that ends it.
const TAG_OPENING: &[u8; 44] = b"Signature: 8a477f597d28d172789f06886806bc55\n";

/// `tagged` holds where the entry `CACHEDIR.TAG` of `directory` is a regular file whose content
/// opens with `TAG_OPENING`. It opens the path once, with no link followed at that last name and
/// no wait for a writer, and reads the opening's 44 bytes and no more, through a descriptor that
/// reports a regular file. Every other entry of that name gives `false`: a directory, a link,
/// whatever it names, a FIFO, a file that holds fewer bytes or opens with others, and a name that
/// does not open.
fn tagged(directory: &Path) -> bool {
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let Ok(mut file) = options.open(directory.join("CACHEDIR.TAG")) else {
        return false;
    };
    let mut opening = [0; 44];
    file.metadata().is_ok_and(|status| status.is_file())
        && file.read_exact(&mut opening).is_ok()
        && opening == *TAG_OPENING
}

/// `rust_files` adds to `found` each regular file `*.rs` at or below `top/below`, as its path below
/// `top`. It reads an entry's type first, with no link followed, and passes over an entry that is
/// neither a directory nor a regular file `*.rs`, a link among them, whatever bytes its name
/// holds; a directory or a Rust file whose name is no UTF-8 text fails the walk, by a text that
/// names the directory and the name. It reads a listed directory by its path, so a directory that
/// a writer replaces by a link behind its listing is followed: the count's case reads a tree
/// where no writer does that meanwhile. The tree can hold directories that Git does not track and
/// that other processes write, a build directory among them, so the walk passes over a directory
/// that `tagged` holds for, and over a directory or an entry that is gone between its listing and
/// its read. It walks a directory that holds any other entry named `CACHEDIR.TAG`.
fn rust_files(top: &Path, below: &str, found: &mut Vec<String>) {
    let directory = top.join(below);
    if tagged(&directory) {
        return;
    }
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return,
        Err(error) => panic!("{below}: {error}"),
    };
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{below}: {error}"));
        let name = entry.file_name();
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => panic!("{below}/{name:?}: {error}"),
        };
        let rust = kind.is_file() && name.as_encoded_bytes().ends_with(b".rs");
        if !(kind.is_dir() || rust) {
            continue;
        }
        let Some(name) = name.to_str() else {
            panic!("{below}: the name {name:?} of a directory or a Rust file is no UTF-8 text");
        };
        let path = format!("{below}/{name}");
        if kind.is_dir() {
            rust_files(top, &path, found);
        } else {
            found.push(path);
        }
    }
}

/// `names` holds for a character of an identifier.
fn names(letter: char) -> bool {
    letter.is_alphanumeric() || letter == '_'
}

/// `item` returns `line` behind its indentation and an optional visibility, `pub` or `pub(..)`.
fn item(line: &str) -> &str {
    let rest = line.trim_start();
    let Some(public) = rest.strip_prefix("pub") else {
        return rest;
    };
    let public = public.trim_start();
    match public.strip_prefix('(') {
        Some(scope) => scope.split_once(')').map_or("", |(_, behind)| behind),
        None => public,
    }
    .trim_start()
}

/// `defines` holds where `line` starts a definition of a type named `Scratch`.
fn defines(line: &str) -> bool {
    let rest = item(line);
    ["struct", "enum", "union", "type"].iter().any(|keyword| {
        rest.strip_prefix(keyword)
            .filter(|behind| behind.starts_with(char::is_whitespace))
            .and_then(|behind| behind.trim_start().strip_prefix("Scratch"))
            .is_some_and(|behind| !behind.starts_with(names))
    })
}

/// `renames` holds where `code` holds the words `as Scratch`, by which an import takes a name as
/// `Scratch`: the word `as` and, behind white space, a word that starts with `Scratch` and holds
/// no character of an identifier behind it.
fn renames(code: &str) -> bool {
    let words: Vec<&str> = code.split_whitespace().collect();
    words.windows(2).any(|pair| {
        let named = pair[1].strip_prefix("Scratch");
        pair[0] == "as" && named.is_some_and(|behind| !behind.starts_with(names))
    })
}

/// `renamed` returns the lines of `lines` on which a `use` item takes a name as `Scratch`: the
/// lines of such an item whose code `renames` holds for. A line's code is its text ahead of its
/// first `//`, so a line comment opens no item, ends none and names nothing. An item opens at a
/// line whose code starts, behind its indentation and an optional visibility, with `use` and
/// white space, and runs to the next line whose code holds `;`, that line included.
fn renamed(lines: &[&str]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut open = false;
    for (at, line) in lines.iter().enumerate() {
        let code = line.split_once("//").map_or(*line, |(code, _)| code);
        let opens = item(code)
            .strip_prefix("use")
            .is_some_and(|behind| behind.starts_with(char::is_whitespace));
        open = open || opens;
        if open && renames(code) {
            found.push(at);
        }
        open = open && !code.contains(';');
    }
    found
}

/// `reason` returns the reason of the exception's sentence in the line comment, of `//` or `///`
/// lines, that stands directly above line `at` of `lines`, outer attributes passed over, one that
/// wraps over lines included: the text between `OPENING` and the full stop that ends the
/// sentence. It reads no block comment. It returns `None` where the
/// comment holds no such sentence or the reason is empty. A line that ends in `)]` closes a
/// wrapped attribute only where it is no comment line: a comment line reads as a comment outside
/// such an attribute, whatever it ends in. An inner attribute, a line that starts with `#![`,
/// belongs to the item or the file around the definition and ends the walk: no line above it is
/// the definition's comment.
fn reason(lines: &[&str], at: usize) -> Option<String> {
    let mut comment = Vec::new();
    let mut attribute = false;
    for line in lines[..at].iter().rev() {
        let line = line.trim();
        if line.starts_with("#![") {
            break;
        }
        if line.starts_with("#[") {
            attribute = false;
        } else if !attribute {
            if let Some(text) = line.strip_prefix("//") {
                comment.push(text.trim_start_matches(['/', '!']).trim());
            } else if line.ends_with(")]") {
                attribute = true;
            } else {
                break;
            }
        }
    }
    comment.reverse();
    let comment = comment.join(" ");
    let (_, behind) = comment.split_once(OPENING)?;
    let reason = match behind.split_once(". ") {
        Some((reason, _)) => reason,
        None => behind.strip_suffix('.')?,
    };
    (!reason.trim().is_empty()).then(|| reason.to_owned())
}

/// `judged` reads the text of the file `path`: whether it defines a type named `Scratch`, and each
/// failure it holds as `<path>:<line>: <what>`. A definition fails in a file that is not `listed`,
/// and in a listed file where no sentence stands above it. An import that takes a name as
/// `Scratch` fails in a file that is not `listed`.
fn judged(path: &str, text: &str, listed: bool) -> (bool, Vec<String>) {
    let lines: Vec<&str> = text.lines().collect();
    let own: Vec<usize> = (0..lines.len()).filter(|&at| defines(lines[at])).collect();
    let mut failures = Vec::new();
    for &at in &own {
        if !listed {
            failures.push(format!("{path}:{}: an unlisted definition", at + 1));
        } else if reason(&lines, at).is_none() {
            failures.push(format!(
                "{path}:{}: no sentence above the definition",
                at + 1
            ));
        }
    }
    if !listed {
        for at in renamed(&lines) {
            failures.push(format!(
                "{path}:{}: an unlisted import as `Scratch`",
                at + 1
            ));
        }
    }
    (!own.is_empty(), failures)
}

/// The case fails for a definition in a file that is neither the helper's nor listed, for a listed
/// file that holds no definition outside the frozen paths, for a definition in a listed file
/// with no sentence above it, and for an import that takes a name as `Scratch` in a file that is
/// neither the helper's nor listed. Its failure states the rule and the sentence's form.
#[test]
fn a_private_type_named_scratch_stands_in_a_listed_file_alone_and_says_why() {
    let top = top();
    let project = fs::read_to_string(top.join("chaos/project.yaml")).expect("the project reads");
    let frozen = yaml_list(&Text::from(project.as_str()), "frozen_paths", None);
    assert!(
        !frozen.is_empty(),
        "the project file names its frozen paths"
    );
    let mut files = Vec::new();
    rust_files(top, "crates", &mut files);
    files.sort_unstable();
    let mut failures = Vec::new();
    let mut holding = Vec::new();
    for path in files {
        if path == HELPER || under(&Text::from(path.as_str()), &frozen) {
            continue;
        }
        let Some(bytes) = source(top, &path, SOURCE_LIMIT) else {
            continue;
        };
        let listed = EXCEPTIONS.contains(&path.as_str());
        let (defined, found) = judged(&path, &String::from_utf8_lossy(&bytes), listed);
        failures.extend(found);
        if defined {
            holding.push(path);
        }
    }
    for listed in EXCEPTIONS {
        if !holding.iter().any(|path| path == listed) {
            failures.push(format!("{listed}: listed, and it holds no definition"));
        }
    }
    assert!(
        failures.is_empty(),
        "{}\nA type named `Scratch` is defined, in the Rust files under crates/ outside the frozen \
         paths of chaos/project.yaml, in {HELPER} and in the files that EXCEPTIONS of \
         crates/kestrike-tools/tests/paths/count.rs lists, and nowhere else, and no other file \
         takes a name as `Scratch` in a `use` item. Test code of the tools \
         crate takes `crate::paths::tests::Scratch`. A definition that stays is listed there, and the \
         line comment directly above it, of `//` or `///` lines, holds one sentence that begins \
         \"{OPENING}\", gives the reason and ends with a full stop.",
        failures.join("\n")
    );
    assert!(
        EXCEPTIONS.is_sorted(),
        "EXCEPTIONS stands in ascending order"
    );
}

/// The most bytes the case reads of one source file. The largest Rust file under `crates/` holds
/// under a mebibyte.
const SOURCE_LIMIT: u64 = 8 << 20;

/// `source` reads the file `path` below `top` that the walk listed as a regular file. It opens
/// the path once, with no link followed at the file's own name and no wait for a writer, and
/// reads only where that descriptor reports a regular file, and no more than `limit` bytes. The
/// open judges that last name alone: a directory above it that a writer replaces by a link is
/// followed, and the count's case reads a tree where no writer does that meanwhile. A file that
/// is gone since its listing gives `None`. A name that then holds a link, a FIFO or another file
/// that is no regular one, and a file past the bound, fail the case by a text that names the
/// path; none of them holds the case.
fn source(top: &Path, path: &str, limit: u64) -> Option<Vec<u8>> {
    let mut options = fs::OpenOptions::new();
    options
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = match options.open(top.join(path)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return None,
        Err(error) => panic!("{path}: a link, or a file that does not open: {error}"),
    };
    let regular = file.metadata().is_ok_and(|status| status.is_file());
    assert!(regular, "{path}: no regular file behind its listing");
    let mut bytes = Vec::new();
    let read = file.take(limit.saturating_add(1)).read_to_end(&mut bytes);
    read.unwrap_or_else(|error| panic!("{path}: {error}"));
    let within = u64::try_from(bytes.len()).is_ok_and(|length| length <= limit);
    assert!(within, "{path}: past the bound of {limit} bytes");
    Some(bytes)
}

/// `fixture` makes the scratch directory of one case under the scratch root, the build tree's
/// temporary directory, and not in the one that `TMPDIR` names. The count's case walks `crates/`
/// of the checkout while these cases run, and their fixtures hold what fails it: a definition and
/// a Rust file whose name is no text. A `TMPDIR` below `crates/` would put them into that walk.
fn fixture(label: &str) -> Scratch {
    Scratch::within(scratch_root(), label)
}

/// `made` makes the directory `path` of a fixture by the checked helper's `private_dir`, at mode
/// 0700 whatever the umask. The directory above it stands.
fn made(path: &Path) {
    private_dir(path).expect("the directory is made");
}

/// `owned` sets the mode of a fixture's file or FIFO to 0600, so that a later open of it by the
/// case reads whatever the umask took from the mode of its making.
fn owned(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("the mode is set");
}

/// `written` makes the file `path` of a fixture with `text` and sets its mode as `owned` does.
fn written(path: &Path, text: &str) {
    fs::write(path, text).expect("the file is written");
    owned(path);
}

/// `piped` makes a FIFO at `path` of a fixture and sets its mode as `owned` does.
fn piped(path: &Path) {
    use std::os::unix::ffi::OsStrExt as _;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    owned(path);
}

/// The text of the tag that Cargo writes into a build directory, whole.
const CARGO_TAG: &str = "Signature: 8a477f597d28d172789f06886806bc55\n\
    # This file is a cache directory tag created by cargo.\n\
    # For information about cache directory tags see https://bford.info/cachedir/\n";

/// The walk reads an entry's type ahead of its name. Under a directory of the checked helper it
/// finds the Rust file of a plain subdirectory and passes over a file that is no Rust file, whose
/// name is no UTF-8 text, and over a directory that holds Cargo's tag of a build directory; a
/// Rust file of a name that is no text fails it, by a text that names the
/// directory it stands in.
#[cfg(target_os = "linux")]
#[test]
fn the_walk_passes_over_a_name_that_is_no_text_unless_it_is_a_rust_file() {
    use std::os::unix::ffi::OsStrExt as _;
    let scratch = fixture("paths-count-walk");
    let top = scratch.0.as_path();
    for directory in ["crates", "crates/plain", "crates/built"] {
        made(&top.join(directory));
    }
    written(&top.join("crates/plain/one.rs"), "");
    written(&top.join("crates/built/CACHEDIR.TAG"), CARGO_TAG);
    written(&top.join("crates/built/made.rs"), "");
    let odd = |name: &[u8]| top.join("crates").join(std::ffi::OsStr::from_bytes(name));
    written(&odd(b"odd-\xff.txt"), "");
    let mut found = Vec::new();
    rust_files(top, "crates", &mut found);
    assert_eq!(found, ["crates/plain/one.rs"]);
    written(&odd(b"odd-\xff.rs"), "");
    let walked = std::panic::catch_unwind(|| rust_files(top, "crates", &mut Vec::new()));
    let payload = walked.expect_err("a Rust file of such a name fails the walk");
    let said = payload
        .downcast_ref::<String>()
        .expect("a formatted message");
    assert!(said.starts_with("crates: the name "), "{said}");
}

/// The walk passes over a directory for Cargo's tag alone. Each of seven directories holds a file
/// that defines the type, beside an entry `CACHEDIR.TAG` that is no such tag: a directory, a
/// link to no file, a link to a file that holds the tag's text, a FIFO, an empty file, a file
/// that holds the signature without the newline that ends its line, and a file whose signature
/// differs in one digit. The walk lists the file of each, and its judgment as an unlisted file
/// finds the definition. An eighth directory, whose entry is a regular file that holds the tag's
/// text, is passed over. The walk runs on a thread whose answer the case awaits for five
/// seconds, so a walk that waited for a writer of the FIFO would fail the case and not hang it.
#[test]
fn the_walk_passes_over_a_directory_for_cargo_s_tag_alone() {
    use std::os::unix::fs::symlink;
    let scratch = fixture("paths-count-tag");
    let top = scratch.0.clone();
    made(&top.join("crates"));
    let tag = |name: &str| {
        let directory = top.join("crates").join(name);
        made(&directory);
        written(&directory.join("planted.rs"), "struct Scratch;\n");
        directory.join("CACHEDIR.TAG")
    };
    made(&tag("directory"));
    symlink("absent", tag("dangling")).expect("the link is made");
    written(&top.join("tag"), CARGO_TAG);
    symlink(top.join("tag"), tag("linked")).expect("the link is made");
    piped(&tag("fifo"));
    written(&tag("empty"), "");
    written(&tag("short"), &CARGO_TAG[..43]);
    written(&tag("other"), &CARGO_TAG.replacen("8a", "8b", 1));
    written(&tag("built"), CARGO_TAG);
    let (answer, walk) = std::sync::mpsc::channel();
    let walked = top.clone();
    std::thread::spawn(move || {
        let mut found = Vec::new();
        rust_files(&walked, "crates", &mut found);
        answer.send(found)
    });
    let answered = walk.recv_timeout(std::time::Duration::from_secs(5));
    let mut found = answered.expect("the walk waits");
    found.sort_unstable();
    let planted = [
        "dangling",
        "directory",
        "empty",
        "fifo",
        "linked",
        "other",
        "short",
    ]
    .map(|name| format!("crates/{name}/planted.rs"));
    assert_eq!(found, planted);
    for path in &found {
        let text = source(&top, path, SOURCE_LIMIT).expect("the file reads");
        let read = judged(path, &String::from_utf8_lossy(&text), false);
        let unlisted = format!("{path}:1: an unlisted definition");
        assert_eq!(read, (true, vec![unlisted]));
    }
}

/// The read of a listed file opens its path once, with no link followed at the file's own name
/// and no wait. A file that is gone since its listing gives none, and a file within the bound
/// gives its bytes, under the limit of its own length and under the limit `u64::MAX`; a link and
/// a FIFO at the name, and a file past the bound, each fail the read by a text that begins with
/// the path. The reads run on a thread whose answer the case awaits for five seconds, so a read
/// that waited on the FIFO would fail the case and not hang it.
#[test]
fn the_read_of_a_listed_file_refuses_a_link_a_fifo_and_a_file_past_the_bound() {
    let scratch = fixture("paths-count-read");
    let top = scratch.0.clone();
    written(&top.join("plain.rs"), "four");
    std::os::unix::fs::symlink("plain.rs", top.join("link.rs")).expect("the link is made");
    piped(&top.join("fifo.rs"));
    let (answer, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let refused = |path: &str, limit: u64| {
            let read = std::panic::catch_unwind(|| source(&top, path, limit));
            let said = read
                .err()
                .and_then(|payload| payload.downcast::<String>().ok());
            said.map_or_else(String::new, |said| *said)
        };
        let read = (
            source(&top, "absent.rs", 8),
            source(&top, "plain.rs", 4),
            source(&top, "plain.rs", u64::MAX),
        );
        let refusals = [
            refused("link.rs", 8),
            refused("fifo.rs", 8),
            refused("plain.rs", 3),
        ];
        let _ = answer.send((read, refusals));
    });
    let answered = read.recv_timeout(std::time::Duration::from_secs(5));
    let ((gone, whole, unbounded), [link, fifo, long]) = answered.expect("a read waits");
    assert_eq!(gone, None);
    assert_eq!(whole.as_deref(), Some(&b"four"[..]));
    assert_eq!(unbounded.as_deref(), Some(&b"four"[..]));
    assert!(
        link.starts_with("link.rs: a link, or a file that does not open"),
        "{link}"
    );
    assert!(fifo.starts_with("fifo.rs: no regular file"), "{fifo}");
    assert!(
        long.starts_with("plain.rs: past the bound of 3 bytes"),
        "{long}"
    );
}

/// The scan takes each form of a definition and, of the uses of the name, an import that takes a
/// name as `Scratch` alone, on the line of its `use` item that holds the words. It reads a
/// sentence that the comment wraps over lines and that attributes stand below, one of them
/// wrapped.
#[test]
fn the_scan_finds_each_form_of_a_definition_and_the_sentence_above_it() {
    for line in [
        "struct Scratch(PathBuf);",
        "    pub(crate) struct Scratch {",
        "pub(in crate::bind) enum Scratch {",
        "pub type Scratch = PathBuf;",
        "\tunion  Scratch {",
    ] {
        assert!(defines(line), "{line}");
    }
    for line in [
        "// struct Scratch(PathBuf);",
        "struct Scratched(PathBuf);",
        "struct BuildScratch(PathBuf);",
        "impl Drop for Scratch {",
        "use crate::paths::tests::Scratch;",
        "let scratch = Scratch::new(\"label\");",
        "pub(crate struct Scratch;",
    ] {
        assert!(!defines(line), "{line}");
    }
    for (text, found) in [
        ("use Tree as Scratch;", vec![0]),
        ("    pub(crate) use super::Tree as Scratch;", vec![0]),
        ("use super::{Tree as Scratch, directory};", vec![0]),
        (
            "use super::{\n    directory,\n    Tree as Scratch,\n};",
            vec![2],
        ),
        (
            "use super::{\n    directory, // the suite's; its own\n    Tree as Scratch,\n};",
            vec![2],
        ),
        (
            "use super::{\n    // taken as Scratch\n    Tree, // as Scratch\n};",
            vec![],
        ),
        ("use crate::paths::tests::Scratch;", vec![]),
        ("use super::{Tree, Scratch};", vec![]),
        ("use crate::paths::tests::Scratch as Checked;", vec![]),
        ("use super::Tree as Scratched;", vec![]),
        ("use super::{asScratch, directory};", vec![]),
        ("// use Tree as Scratch;", vec![]),
        ("use super::Tree;\nlet tree = other as Scratch;", vec![]),
        ("user as Scratch;", vec![]),
    ] {
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(renamed(&lines), found, "{text}");
    }
    let wrapped = [
        "/// A directory of one case. This `Scratch` stays apart from the tools",
        "/// crate's checked helper: a case asserts its name. It is removed on drop.",
        "#[derive(Debug)]",
        "#[expect(",
        "    dead_code,",
        "    reason = \"a sample\"",
        ")]",
        "struct Scratch(PathBuf);",
    ];
    assert_eq!(
        reason(&wrapped, 7).as_deref(),
        Some("a case asserts its name")
    );
    let last = [
        "// This `Scratch` stays apart from the tools crate's checked helper: it holds buffers.",
        "",
    ];
    assert_eq!(reason(&last, 1).as_deref(), Some("it holds buffers"));
    let closing = [
        "/// This `Scratch` stays apart from the tools crate's checked helper: it keeps [a list (of)]",
        "/// names.",
        "struct Scratch(PathBuf);",
    ];
    assert_eq!(
        reason(&closing, 2).as_deref(),
        Some("it keeps [a list (of)] names")
    );
    let inner = [
        "/// This `Scratch` stays apart from the tools crate's checked helper: a module's reason.",
        "#[cfg(test)]",
        "mod cases {",
        "    #![allow(dead_code)]",
        "    struct Scratch(PathBuf);",
    ];
    assert_eq!(reason(&inner, 4), None, "a sentence above the module");
    assert_eq!(
        reason(&inner, 2).as_deref(),
        Some("a module's reason"),
        "an item behind its outer attribute"
    );
    let opening = "/// This `Scratch` stays apart from the tools crate's checked helper:";
    for (lines, at) in [
        (vec!["/// A directory of one case.".to_owned()], 1),
        (vec![format!("{opening} .")], 1),
        (vec![format!("{opening} no stop")], 1),
        (vec![format!("{opening} a reason."), String::new()], 2),
    ] {
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(reason(&lines, at), None, "{lines:?}");
    }
}

/// One file is judged by its definitions, their sentences and its imports under the name: each
/// failure the count's case can give for a file, by its line, and the texts that give none.
#[test]
fn a_file_is_judged_by_its_definitions_and_their_sentences() {
    let sentence =
        "/// This `Scratch` stays apart from the tools crate's checked helper: a reason.";
    let defined = "use std::path::PathBuf;\n\nstruct Scratch(PathBuf);\n";
    let said = format!("{sentence}\nstruct Scratch(PathBuf);\n");
    let used = "fn moved(scratch: &mut Scratch) {\n    scratch.0 = PathBuf::new();\n}\n";
    let aliased = "struct Tree(PathBuf);\nuse Tree as Scratch;\n";
    let case = "crates/kestrike-tools/tests/suite.rs";
    let other = "crates/kestrike/src/suite_tests.rs";
    let unlisted = format!("{other}:3: an unlisted definition");
    let unsaid = format!("{other}:3: no sentence above the definition");
    let imported = format!("{case}:2: an unlisted import as `Scratch`");
    for (path, text, listed, expected) in [
        (other, defined, false, (true, vec![unlisted])),
        (other, defined, true, (true, vec![unsaid])),
        (other, said.as_str(), true, (true, vec![])),
        (case, used, false, (false, vec![])),
        (case, said.as_str(), true, (true, vec![])),
        (case, aliased, false, (false, vec![imported])),
        (other, aliased, true, (false, vec![])),
    ] {
        assert_eq!(judged(path, text, listed), expected, "{path}: {text}");
    }
}
