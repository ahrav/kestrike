//! A lookup counts declarations in files the ancestor walk places, skips declarations in files
//! the walk finds undeclared, and refuses if the walk refuses, if the anchor's check cannot read
//! or list the declaring file, or if the crate's scan meets a `.rs` entry that is a symbolic link
//! to a regular file, an entry that is a symbolic link to a directory, or an entry whose listing,
//! kind or status fails with `EACCES` or `EPERM`.

use std::time::Duration;

use super::super::{Holders, crate_directory, filed, kept};
use super::*;
use crate::fixtures::tests::script;
use crate::hit_gate::Form;
use crate::measurement_frame::spelled_path;
use crate::sizing_worksheet::{WORKSHEET, check_input, load};

/// `checkout` writes and tracks `files` in an empty tree, stores each supplied stand-in reply, and
/// makes a link at each first path of `links` to the path at its second, which can name a file, a
/// directory or no entry.
fn checkout(files: &[Edit], links: &[(&str, &str)]) -> Planted {
    let planted = planted(&Object::new());
    edited(&planted, files);
    for (link, target) in links {
        symlink(planted.root.join(target), planted.root.join(link)).expect("the link is made");
    }
    planted
}

const SEVEN: &str = "production\titem\tpub const B\nproduction\tvalue\tpub const B = 7\n";
const NINE: &str = "production\titem\tpub const B\nproduction\tvalue\tpub const B = 9\n";
const UNPARSED: &str =
    "source-anchors: the source does not parse as Rust: cannot parse string into token stream";

/// A nested crate: `pkg/src/area` holds a manifest of its own, `leaf.rs` beside that manifest holds
/// the second declaration of `B`, and `pkg/src/area.rs`, which declares `leaf`, stands outside the
/// nested crate's directory.
const AREA: [Edit; 6] = [
    ("pkg/Cargo.toml", b"", None),
    (
        "pkg/src/lib.rs",
        b"mod area;\n",
        Some("production\tmodule\tmod area\n"),
    ),
    ("pkg/src/area.rs", b"mod leaf;\n// x\n", LEAF),
    ("pkg/src/area/Cargo.toml", b"", None),
    (
        "pkg/src/area/src/lib.rs",
        b"pub const MIDDLE: usize = crate::B;\npub const B: usize = 7;\n",
        Some(
            "production\titem\tpub const MIDDLE\nproduction\tvalue\tpub const MIDDLE = crate::B\n\
             production\titem\tpub const B\nproduction\tvalue\tpub const B = 7\n",
        ),
    ),
    (
        "pkg/src/area/leaf.rs",
        b"pub const B: usize = 9;\n",
        Some(NINE),
    ),
];
const LEAF: Option<&str> = Some("production\tmodule\tmod leaf\n");
const AREA_ASKED: &str = "pkg/src/area/src/lib.rs";
const AREA_LEAF: &str =
    "Rust source <root>/pkg/src/area/leaf.rs: source <root>/pkg/src/area/leaf.rs: ";

/// A crate in `p/src`, which holds a manifest of its own: `lib.rs` declares `inner` and holds the
/// first declaration of `B`, and `inner.rs` holds the second. `p/src.rs`, the file named for the
/// directory, stands above both and outside the crate's directory.
const NAMED: [Edit; 5] = [
    ("p/Cargo.toml", b"", None),
    ("p/src.rs", b"// x\n", Some("")),
    ("p/src/Cargo.toml", b"", None),
    (
        "p/src/lib.rs",
        b"mod inner;\npub const B: usize = 7;\npub const MIDDLE: usize = crate::inner::B;\n",
        Some(
            "production\tmodule\tmod inner\nproduction\titem\tpub const B\n\
             production\tvalue\tpub const B = 7\nproduction\titem\tpub const MIDDLE\n\
             production\tvalue\tpub const MIDDLE = crate::inner::B\n",
        ),
    ),
    ("p/src/inner.rs", b"pub const B: usize = 9;\n", Some(NINE)),
];
const NAMED_ASKED: &str = "p/src/lib.rs";
const NAMED_INNER: &str =
    "Rust source <root>/p/src/inner.rs: source <root>/p/src/inner.rs: its parent module p/src.rs: ";

/// Two packages: `p/src/lib.rs` declares `layout`, which holds the first declaration of `B`, and
/// `extra`. `q/src/a.rs` holds the second declaration, and `q/src/lib.rs` declares `a`. `LINKS`
/// makes `p/src/extra.rs` a link to `q/src/a.rs`.
const LINKED: [Edit; 6] = [
    ("p/Cargo.toml", b"", None),
    (
        "p/src/lib.rs",
        b"mod layout;\nmod extra;\npub const MIDDLE: usize = crate::extra::B;\n",
        Some(
            "production\tmodule\tmod layout\nproduction\tmodule\tmod extra\n\
             production\titem\tpub const MIDDLE\n\
             production\tvalue\tpub const MIDDLE = crate::extra::B\n",
        ),
    ),
    ("p/src/layout.rs", b"pub const B: usize = 7;\n", Some(SEVEN)),
    ("q/Cargo.toml", b"", None),
    (
        "q/src/lib.rs",
        b"mod a;\n// x\n",
        Some("production\tmodule\tmod a\n"),
    ),
    ("q/src/a.rs", b"pub const B: usize = 9;\n", Some(NINE)),
];
const LINKS: [(&str, &str); 1] = [("p/src/extra.rs", "q/src/a.rs")];
const LINKED_ASKED: &str = "p/src/lib.rs";
const LINKED_EXTRA: &str = "Rust source <root>/p/src/extra.rs: ";

fn with(files: &[Edit], added: &[Edit]) -> Vec<Edit> {
    [files, added].concat()
}

/// `refuse` stores `sentence` as the stand-in's refusal of the bytes of the file at `path`.
fn refuse(planted: &Planted, path: &str, sentence: &str) {
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    let reply = format!("{}.refused", digest(&planted.root, path));
    fs::write(rows.join(reply), format!("{sentence}\n")).expect("the refusal is written");
}

/// The crate's scan reads `leaf.rs` and `src/lib.rs` below `pkg/src/area`, and the walk of `leaf.rs`
/// reads `pkg/src/area.rs`. With `pkg/src/area.rs` in UTF-8, both declarations of `B` count and
/// `MIDDLE` has no value. With the byte 0xFF in the comment of `pkg/src/area.rs`, the lookup
/// refuses; `lib.rs`'s `B` counted alone would give 7. The stand-in holds a reply for the replaced
/// text of `pkg/src/area.rs`.
#[test]
fn a_parent_outside_the_crate_s_scan_that_is_not_utf_8_refuses_the_lookup() {
    assert_eq!(middle(&checkout(&AREA, &[]), AREA_ASKED), Ok(None));
    let replaced: Edit = (
        "pkg/src/area.rs",
        "mod leaf;\n// \u{fffd}\n".as_bytes(),
        LEAF,
    );
    let decoded = checkout(&with(&AREA, &[replaced]), &[]);
    assert_eq!(middle(&decoded, AREA_ASKED), Ok(None));
    let marred: Edit = ("pkg/src/area.rs", b"mod leaf;\n// \xff\n", LEAF);
    let planted = checkout(&with(&AREA, &[marred]), &[]);
    assert_eq!(
        refused_source(&planted, middle(&planted, AREA_ASKED)),
        format!(
            "{AREA_LEAF}its parent module pkg/src/area.rs: the bytes are not UTF-8 from byte 13"
        )
    );
}

/// `p/src/extra.rs` is a link to `q/src/a.rs`, and a structural input's own anchor that names the
/// link is judged at `q/src/a.rs`: the walk above the target reads `q/src/lib.rs`, which declares
/// `a`. With `q/src/lib.rs` in UTF-8 the anchor has no problem. With the byte 0xFF in the comment
/// of `q/src/lib.rs`, the anchor's problem names that file and the offset of the byte.
#[test]
fn a_parent_of_a_linked_anchor_s_target_that_is_not_utf_8_is_the_anchor_s_problem() {
    let (anchor, symbol) = (Text::from("p/src/extra.rs"), Text::from("pub const B"));
    let own = |planted: &Planted| {
        anchored(
            &mut planted.sources(),
            &mut Constants::new(),
            &anchor,
            &symbol,
        )
    };
    assert_eq!(own(&checkout(&LINKED, &LINKS)), Ok(None));
    let marred: Edit = ("q/src/lib.rs", b"mod a;\n// \xff\n", LINKED[4].2);
    let planted = checkout(&with(&LINKED, &[marred]), &LINKS);
    let problem = own(&planted)
        .expect("a parent that is not UTF-8 is a problem")
        .expect("the anchor has a problem");
    assert_eq!(
        word(&planted.shown(&problem)),
        "source p/src/extra.rs: its parent module q/src/lib.rs: the bytes are not UTF-8 from byte \
         10"
    );
}

const EXTRA: Edit = ("p/src/extra.rs", b"pub const B: usize = 9;\n", Some(NINE));

/// `ALONE` is a `p/src/lib.rs` that declares `layout` alone, so a build of `p` without `test`
/// takes `B` from `layout.rs`, where its value is 7.
const ALONE: Edit = (
    "p/src/lib.rs",
    b"mod layout;\npub const MIDDLE: usize = crate::layout::B;\n",
    Some(
        "production\tmodule\tmod layout\nproduction\titem\tpub const MIDDLE\n\
         production\tvalue\tpub const MIDDLE = crate::layout::B\n",
    ),
);

fn scanned(link: &str) -> String {
    format!(
        "Rust source <root>/{link}: the entry is a symbolic link, and the scan of a crate reads \
         regular files alone"
    )
}

/// `linked` plants `files` and asks for `MIDDLE` three times: with a link to `target` at the path
/// of `regular`, first untracked and then tracked, and with `regular` in the link's place. It
/// returns the sentence both asks of the link are refused with, and the answer for the regular
/// file.
fn linked(files: &[Edit], regular: Edit, target: &str) -> (String, Result<Option<u128>, Refusal>) {
    let planted = checkout(files, &[]);
    let link = planted.root.join(regular.0);
    fs::create_dir_all(link.parent().expect("a link has a directory"))
        .expect("the link's directory is made");
    symlink(planted.root.join(target), link).expect("the link is made");
    let untracked = refused_source(&planted, middle(&planted, LINKED_ASKED));
    git(&planted.root, &["add", "--", regular.0]);
    let tracked = refused_source(&planted, middle(&planted, LINKED_ASKED));
    assert_eq!(tracked, untracked, "{}", regular.0);
    let control = checkout(&with(files, &[regular]), &[]);
    (untracked, middle(&control, LINKED_ASKED))
}

/// `p/src/lib.rs` declares `extra`, so a build of `p` compiles the 9 of the link's target beside
/// the 7 of `layout.rs`: two declarations of `B`. With a regular file in the link's place both
/// declarations count and `MIDDLE` has no value.
#[test]
fn a_linked_file_that_its_crate_declares_refuses_the_lookup_whatever_its_target_s_tree_holds() {
    let marred: Edit = ("q/src/lib.rs", b"mod a;\n// \xff\n", LINKED[4].2);
    let undeclaring: Edit = ("q/src/lib.rs", b"// x\n", Some(""));
    let gating: Edit = (
        "q/src/lib.rs",
        b"#[cfg(test)]\nmod a;\n",
        Some("gated\tmodule\tmod a\n"),
    );
    let tested: Edit = ("q/tests/a.rs", EXTRA.1, EXTRA.2);
    let arms = [
        (LINKED[4], "q/src/a.rs"),
        (marred, "q/src/a.rs"),
        (undeclaring, "q/src/a.rs"),
        (gating, "q/src/a.rs"),
        (tested, "q/tests/a.rs"),
    ];
    for (added, target) in arms {
        let found = linked(&with(&LINKED, &[added]), EXTRA, target);
        assert_eq!(found, (scanned(EXTRA.0), Ok(None)), "{target}");
    }
}

/// Under `ALONE` a build of `p` without `test` compiles the 7 of `layout.rs` alone: the link of
/// the first arm stands below `p/tests`, and the link of the second arm is `p/src/spare.rs`, a
/// module `lib.rs` leaves undeclared. `q/src/lib.rs` declares the target of both for a build of
/// `q`. The scan of `p` refuses each link. With a regular file in the link's place `MIDDLE` is 7.
#[test]
fn a_linked_file_that_its_crate_does_not_compile_refuses_the_lookup() {
    for link in ["p/tests/extra.rs", "p/src/spare.rs"] {
        let regular: Edit = (link, EXTRA.1, EXTRA.2);
        let found = linked(&with(&LINKED, &[ALONE]), regular, "q/src/a.rs");
        assert_eq!(found, (scanned(link), Ok(Some(7))), "{link}");
    }
}

/// `Constants` caches successful crate scans, so reusing the same instance tests whether a
/// refusal persists. The link sorts ahead of every other file of `p`, and its regular replacement
/// is the one holder of `B`, so a table kept from the refused scan would give no value.
#[test]
fn a_refused_scan_of_a_linked_entry_is_not_kept_and_the_crate_read_after_it_gives_its_value() {
    let bare: Edit = ("p/src/layout.rs", b"// x\n", Some(""));
    let planted = checkout(&with(&LINKED, &[bare]), &LINKS);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let (asked, name) = (planted.path(LINKED_ASKED), Text::from("MIDDLE"));
    let first = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(refused_source(&planted, first), scanned(EXTRA.0));
    assert!(constants.crates.is_empty(), "{:?}", constants.crates);
    let link = planted.root.join(EXTRA.0);
    fs::remove_file(&link).expect("the link is removed");
    fs::write(&link, EXTRA.1).expect("the regular file is written");
    let second = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(second, Ok(Some(9)));
}

/// The scan opens the crate's files in the order of their names. A file that is not UTF-8 ahead
/// of the link `p/src/extra.rs` gives its own refusal, and the same file behind the link leaves
/// the link's refusal.
#[test]
fn the_scan_refuses_a_linked_entry_at_its_turn_among_the_crate_s_files() {
    let ahead: Edit = ("p/src/ahead.rs", b"// \xff\n", None);
    let planted = checkout(&with(&LINKED, &[ahead]), &LINKS);
    assert_eq!(
        refused_source(&planted, middle(&planted, LINKED_ASKED)),
        "Rust source <root>/p/src/ahead.rs: the bytes are not UTF-8 from byte 3"
    );
    let behind: Edit = ("p/src/zeta.rs", b"// \xff\n", None);
    let planted = checkout(&with(&LINKED, &[behind]), &LINKS);
    assert_eq!(
        refused_source(&planted, middle(&planted, LINKED_ASKED)),
        scanned(EXTRA.0)
    );
}

/// If the process can open the mode-000 file, the test skips the refusal check. When permissions
/// deny read access, opening the file fails with `EACCES`, and the lookup gives the read's
/// refusal for that file, of kind refused.
#[test]
fn a_regular_entry_whose_open_is_denied_gives_the_read_s_refusal() {
    let planted = checkout(&LINKED, &[]);
    let sealed = planted.root.join("p/src/sealed.rs");
    fs::write(&sealed, EXTRA.1).expect("the file is written");
    fs::set_permissions(&sealed, fs::Permissions::from_mode(0o000)).expect("the mode is cleared");
    if fs::File::open(&sealed).is_ok() {
        eprintln!(
            "a_regular_entry_whose_open_is_denied_gives_the_read_s_refusal: this process opens a \
             mode-000 file; the refusal is not checked"
        );
        return;
    }
    let sentence = refused_source(&planted, middle(&planted, LINKED_ASKED));
    let unreadable = "Rust source PosixPath('<root>/p/src/sealed.rs') is unreadable: ";
    assert!(sentence.starts_with(unreadable), "{sentence}");
}

/// The link `p/src/extra.rs` holds the 9 and declares `child`, and the regular file
/// `p/src/extra/child.rs` holds the 7, so a build of `p` compiles two declarations of `B`. The
/// walk takes a regular file alone as a declaring file, so it reads `child.rs` as undeclared
/// below a link. The scan of `p` refuses the link. With a regular file in the link's place both
/// declarations count and `MIDDLE` has no value.
#[test]
fn a_linked_file_that_declares_a_child_module_refuses_the_lookup() {
    let parent: Edit = (
        "p/src/extra.rs",
        b"pub mod child;\npub const B: usize = 9;\n",
        Some(
            "production\tmodule\tpub mod child\nproduction\titem\tpub const B\n\
             production\tvalue\tpub const B = 9\n",
        ),
    );
    let files: [Edit; 5] = [
        (
            "p/src/lib.rs",
            b"mod layout;\nmod extra;\npub const MIDDLE: usize = crate::extra::child::B;\n",
            Some(
                "production\tmodule\tmod layout\nproduction\tmodule\tmod extra\n\
                 production\titem\tpub const MIDDLE\n\
                 production\tvalue\tpub const MIDDLE = crate::extra::child::B\n",
            ),
        ),
        ("p/src/layout.rs", b"// x\n", Some("")),
        (
            "p/src/extra/child.rs",
            b"pub const B: usize = 7;\n",
            Some(SEVEN),
        ),
        ("q/src/lib.rs", b"// x\n", Some("")),
        ("q/src/a.rs", parent.1, parent.2),
    ];
    let found = linked(&with(&LINKED, &files), parent, "q/src/a.rs");
    assert_eq!(found, (scanned(parent.0), Ok(None)));
}

/// The target of `p/src/extra.rs` declares `OTHER` alone, and `p/src/lib.rs` declares `layout`
/// and `extra`, so `layout.rs` holds the one declaration of `B` that a build of `p` compiles. The
/// scan refuses the link before reading the target's bytes. With a regular file in the link's
/// place, `MIDDLE` is 7.
#[test]
fn a_linked_file_that_holds_no_constant_of_the_name_asked_refuses_the_lookup() {
    let library: Edit = (
        "p/src/lib.rs",
        b"mod layout;\nmod extra;\npub const MIDDLE: usize = crate::layout::B;\n",
        Some(
            "production\tmodule\tmod layout\nproduction\tmodule\tmod extra\n\
             production\titem\tpub const MIDDLE\n\
             production\tvalue\tpub const MIDDLE = crate::layout::B\n",
        ),
    );
    let bare: Edit = (
        "p/src/extra.rs",
        b"pub const OTHER: usize = 1;\n",
        Some("production\titem\tpub const OTHER\nproduction\tvalue\tpub const OTHER = 1\n"),
    );
    let files = with(&LINKED, &[library, ("q/src/a.rs", bare.1, bare.2)]);
    let found = linked(&files, bare, "q/src/a.rs");
    assert_eq!(found, (scanned(bare.0), Ok(Some(7))));
}

/// The manifest of `p` and `p/src/layout.rs`, which holds the first declaration of `B`.
const CRATE: [Edit; 2] = [LINKED[0], LINKED[2]];

/// `library` is a `p/src/lib.rs` that declares `layout` and `linked` and gives `MIDDLE` the value
/// `path`, whose last name is `B`.
macro_rules! library {
    ($path:literal) => {
        (
            "p/src/lib.rs",
            concat!(
                "mod layout;\nmod linked;\npub const MIDDLE: usize = ",
                $path,
                ";\n"
            )
            .as_bytes(),
            Some(concat!(
                "production\tmodule\tmod layout\nproduction\tmodule\tmod linked\n",
                "production\titem\tpub const MIDDLE\nproduction\tvalue\tpub const MIDDLE = ",
                $path,
                "\n"
            )),
        )
    };
}

fn entered(link: &str) -> String {
    format!(
        "Rust source <root>/{link}: the entry is a symbolic link to a directory, and the scan of a \
         crate descends directories alone"
    )
}

type Asked = Result<Option<u128>, String>;

/// `asked` returns the value of `MIDDLE` in `p/src/lib.rs`, or the sentence of the lookup's
/// refusal.
fn asked(planted: &Planted) -> Asked {
    middle(planted, LINKED_ASKED).map_err(|refusal| refused_source(planted, Err(refusal)))
}

fn under(directory: &str, below: &[Edit]) -> Vec<(String, &'static [u8], Option<&'static str>)> {
    let placed = |(name, bytes, reply): &Edit| (format!("{directory}/{name}"), *bytes, *reply);
    below.iter().map(placed).collect()
}

/// `descended` plants `files` and asks for `MIDDLE` three times: with a link at `link` to a
/// directory that holds `below`, first untracked and then tracked, and with a directory that
/// holds `below` in the link's place. The link's target is `q/held` in the checkout, or a
/// directory outside the checkout for `outside`. It returns the answer both asks of the link
/// give, and the answer for the directory.
fn descended(files: &[Edit], link: &str, below: &[Edit], outside: bool) -> (Asked, Asked) {
    let planted = checkout(files, &[]);
    let target = if outside {
        let target = planted.cargo.with_file_name("held");
        for (name, bytes, _) in below {
            written(&target.join(name), bytes);
        }
        target
    } else {
        edited(&planted, &under("q/held", below));
        planted.root.join("q/held")
    };
    fs::create_dir_all(&target).expect("the link's target is made");
    let at = planted.root.join(link);
    fs::create_dir_all(at.parent().expect("a link has a directory"))
        .expect("the link's directory is made");
    symlink(&target, at).expect("the link is made");
    let untracked = asked(&planted);
    git(&planted.root, &["add", "--", link]);
    assert_eq!(asked(&planted), untracked, "{link}");
    let control = checkout(files, &[]);
    fs::create_dir_all(control.root.join(link)).expect("the directory is made");
    edited(&control, &under(link, below));
    (untracked, asked(&control))
}

fn nine(name: &'static str) -> Edit {
    (name, EXTRA.1, EXTRA.2)
}

/// In each arm a build of `p` compiles a file below `p/src/linked` that holds a second `B`, so
/// it computes `MIDDLE` as 9: `lib.rs` declares `linked`, whose file is `mod.rs` below the link
/// or `p/src/linked.rs` beside it, and the second `B` stands in that module or in a child of it.
/// The last arm's link leads out of the checkout. The scan refuses the link. With a directory in
/// the link's place both declarations count and `MIDDLE` has no value.
#[test]
fn a_linked_directory_that_holds_a_module_its_crate_compiles_refuses_the_lookup() {
    let beside: Edit = (
        "p/src/linked.rs",
        b"pub mod extra;\n",
        Some("production\tmodule\tpub mod extra\n"),
    );
    let parent: Edit = (
        "mod.rs",
        b"pub mod inner;\n",
        Some("production\tmodule\tpub mod inner\n"),
    );
    let arms: [(Vec<Edit>, Vec<Edit>, bool); 4] = [
        (
            vec![library!("crate::linked::B")],
            vec![nine("mod.rs")],
            false,
        ),
        (
            vec![library!("crate::linked::extra::B"), beside],
            vec![nine("extra.rs")],
            false,
        ),
        (
            vec![library!("crate::linked::inner::B")],
            vec![parent, nine("inner.rs")],
            false,
        ),
        (
            vec![library!("crate::linked::B")],
            vec![nine("mod.rs")],
            true,
        ),
    ];
    for (added, below, outside) in arms {
        let found = descended(&with(&CRATE, &added), "p/src/linked", &below, outside);
        let refused = Err(entered("p/src/linked"));
        assert_eq!(found, (refused, Ok(None)), "{}", added[0].0);
    }
}

/// In each arm a build of `p` takes `B` from `layout.rs` alone, where its value is 7. The linked
/// directory holds a module that `lib.rs` declares and that holds `OTHER` alone, a second `B`
/// outside the module tree (`stray.rs`), or `mod.rs` with a second `B` below `p/src/odd.rs` or
/// below `p/tests/common`. The scan refuses the link. With a directory in the link's place
/// `MIDDLE` is 7.
#[test]
fn a_linked_directory_whose_sources_add_no_declaration_refuses_the_lookup() {
    let other: Edit = (
        "mod.rs",
        b"pub const OTHER: usize = 1;\n",
        Some("production\titem\tpub const OTHER\nproduction\tvalue\tpub const OTHER = 1\n"),
    );
    let arms: [(Edit, &str, Edit); 4] = [
        (library!("crate::layout::B"), "p/src/linked", other),
        (ALONE, "p/src/linked", nine("stray.rs")),
        (ALONE, "p/src/odd.rs", nine("mod.rs")),
        (ALONE, "p/tests/common", nine("mod.rs")),
    ];
    for (library, link, below) in arms {
        let found = descended(&with(&CRATE, &[library]), link, &[below], false);
        assert_eq!(found, (Err(entered(link)), Ok(Some(7))), "{link}");
    }
    let marred: Edit = ("zz.rs", b"// \xff\n", None);
    let found = descended(&with(&CRATE, &[ALONE]), "p/src/odd.rs", &[marred], false);
    let child = "Rust source <root>/p/src/odd.rs/zz.rs: the bytes are not UTF-8 from byte 3";
    let refused = Err(entered("p/src/odd.rs"));
    assert_eq!(found, (refused, Err(child.to_owned())));
}

/// `lib.rs` declares only `layout`, so the build resolves `B` from `layout.rs`. The scan stops at
/// the link before listing the target directory, which is empty or holds two text files. The
/// scan reads `.rs` names alone, so with a directory in the link's place `notes.txt`, despite
/// containing a declaration of `B`, leaves `layout.rs` as the sole holder of `B` and `MIDDLE`
/// resolves to 7.
#[test]
fn a_linked_directory_that_holds_no_rust_source_refuses_the_lookup() {
    let notes: [Edit; 2] = [
        ("notes.txt", EXTRA.1, None),
        ("deep/notes.txt", b"x\n", None),
    ];
    for below in [&[][..], &notes[..]] {
        let found = descended(&with(&CRATE, &[ALONE]), "p/src/linked", below, false);
        let refused = Err(entered("p/src/linked"));
        assert_eq!(found, (refused, Ok(Some(7))), "{}", below.len());
    }
}

/// Following `p/src/again` would revisit an ancestor directory. The scan stops at `p/src/again`
/// for both tracked and untracked links. The link-free checkout resolves `MIDDLE` to 7.
#[test]
fn a_linked_directory_that_leads_back_above_itself_refuses_the_lookup() {
    let files = with(&CRATE, &[ALONE]);
    let bare = checkout(&files, &[]);
    assert_eq!(asked(&bare), Ok(Some(7)));
    let root = bare.root.clone();
    let targets = [
        root.join("p/src"),
        root.join("p"),
        root,
        PathBuf::from("."),
        PathBuf::from(".."),
        PathBuf::from("../.."),
    ];
    for target in targets {
        let planted = checkout(&files, &[]);
        let target = match target.strip_prefix(&bare.root) {
            Ok(below) => planted.root.join(below),
            Err(_) => target,
        };
        symlink(&target, planted.root.join("p/src/again")).expect("the link is made");
        let refused = Err(entered("p/src/again"));
        assert_eq!(asked(&planted), refused, "{target:?}");
        git(&planted.root, &["add", "--", "p/src/again"]);
        assert_eq!(asked(&planted), refused, "{target:?}");
    }
}

#[test]
fn a_link_to_nothing_is_passed_over_beside_the_same_link_to_a_directory() {
    let planted = checkout(&with(&CRATE, &[ALONE]), &[("p/src/gone", "nowhere")]);
    assert_eq!(asked(&planted), Ok(Some(7)));
    git(&planted.root, &["add", "--", "p/src/gone"]);
    assert_eq!(asked(&planted), Ok(Some(7)));
    fs::create_dir(planted.root.join("nowhere")).expect("the directory is made");
    assert_eq!(asked(&planted), Err(entered("p/src/gone")));
}

fn barred(path: &str, query: &str) -> String {
    denied(
        Path::new("<root>").join(path).as_path(),
        query,
        libc::EACCES,
    )
    .to_string()
}

/// On drop, including during panic unwinding, `Modes` attempts mode 700 on every recorded
/// directory and ignores permission-setting errors.
struct Modes(Vec<PathBuf>);

impl Drop for Modes {
    fn drop(&mut self) {
        for folder in self.0.iter().rev() {
            let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o700));
        }
    }
}

/// `sealed` applies the requested modes and runs `ask`. On return or unwind, cleanup attempts
/// mode 700 on each recorded directory in reverse order and ignores errors.
fn sealed<T>(planted: &Planted, folders: &[(&str, u32)], ask: impl FnOnce() -> T) -> T {
    let mut set = Modes(Vec::new());
    for (folder, bits) in folders {
        let folder = planted.root.join(folder);
        set.0.push(folder.clone());
        fs::set_permissions(folder, fs::Permissions::from_mode(*bits)).expect("the mode is set");
    }
    ask()
}

fn forbidden(error: io::Error) -> bool {
    error.kind() == io::ErrorKind::PermissionDenied
}

fn unlisted(planted: &Planted, folder: &str) -> bool {
    fs::read_dir(planted.root.join(folder)).is_err_and(forbidden)
}

fn unsearched(planted: &Planted, path: &str) -> bool {
    fs::metadata(planted.root.join(path)).is_err_and(forbidden)
}

/// Like the walk, `unkinded` queries `DirEntry::file_type` on the entry that the listing of its
/// directory returns. A file system that reports each entry's type in the listing answers that
/// query whatever the directory's mode.
fn unkinded(planted: &Planted, path: &str) -> bool {
    let path = planted.root.join(path);
    let listing = path.parent().and_then(|parent| fs::read_dir(parent).ok());
    let mut entries = listing.into_iter().flatten().flatten();
    entries
        .find(|entry| entry.path() == path)
        .is_some_and(|entry| entry.file_type().is_err_and(forbidden))
}

#[test]
fn sealed_sets_each_mode_to_700_again_behind_a_panic_of_its_callback() {
    let planted = checkout(&with(&CRATE, &[ALONE]), &[]);
    let folders = [("p", 0o300), ("p/src", 0o000)];
    let ask = || sealed(&planted, &folders, || panic!("the callback panics"));
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask));
    assert!(caught.is_err());
    for (folder, _) in folders {
        let status = fs::metadata(planted.root.join(folder)).expect("the directory has a status");
        assert_eq!(status.permissions().mode() & 0o777, 0o700, "{folder}");
    }
}

/// If mode 000 on `vault` makes the metadata lookup for `p/src/linked` return `PermissionDenied`,
/// the scan refuses the link for its denied status whether Git tracks the link or not. With
/// `vault` at mode 700 the scan refuses the link as a link to a directory, and without the link
/// `MIDDLE` is 7. If the process can search the mode-000 directory, the test skips the
/// assertions on the mode-000 results.
#[test]
fn a_link_whose_status_is_denied_refuses_the_lookup_beside_the_same_link_once_its_status_is_read() {
    assert_eq!(asked(&checkout(&with(&CRATE, &[ALONE]), &[])), Ok(Some(7)));
    let planted = checkout(&with(&CRATE, &[ALONE]), &[("p/src/linked", "vault/held")]);
    fs::create_dir_all(planted.root.join("vault/held")).expect("the link's target is made");
    let (denied, untracked, tracked) = sealed(&planted, &[("vault", 0o000)], || {
        let denied = unsearched(&planted, "p/src/linked");
        let untracked = asked(&planted);
        git(&planted.root, &["add", "--", "p/src/linked"]);
        (denied, untracked, asked(&planted))
    });
    if denied {
        let refused = Err(barred("p/src/linked", "status"));
        assert_eq!((untracked, tracked), (refused.clone(), refused));
    } else {
        eprintln!(
            "a_link_whose_status_is_denied_refuses_the_lookup_beside_the_same_link_once_its_status_is_read: \
             this process searches a mode-000 directory; the denied status is not checked"
        );
    }
    assert_eq!(asked(&planted), Err(entered("p/src/linked")));
}

/// The scan refuses `again` ahead of `linked` regardless of creation order. When `aaa` sorts
/// first, the test expects a status refusal if metadata returns `PermissionDenied` and a
/// directory-link refusal otherwise.
#[test]
fn of_a_readable_linked_directory_and_a_link_whose_status_is_denied_the_scan_refuses_the_first_by_name()
 {
    for (shut, first) in [
        ("linked", "linked"),
        ("linked", "again"),
        ("aaa", "aaa"),
        ("aaa", "again"),
    ] {
        let planted = checkout(&with(&CRATE, &[ALONE]), &[]);
        let vault = planted.root.join("vault");
        fs::create_dir_all(vault.join("held")).expect("the denied target is made");
        fs::create_dir_all(planted.root.join("q/held")).expect("the readable target is made");
        let mut links = [
            (shut, vault.join("held")),
            ("again", planted.root.join("q/held")),
        ];
        if first == "again" {
            links.reverse();
        }
        for (name, target) in links {
            symlink(target, planted.root.join("p/src").join(name)).expect("the link is made");
        }
        let (denied, found) = sealed(&planted, &[("vault", 0o000)], || {
            let denied = unsearched(&planted, &format!("p/src/{shut}"));
            (denied, asked(&planted))
        });
        let expected = if shut == "aaa" && denied {
            barred("p/src/aaa", "status")
        } else if shut == "aaa" {
            entered("p/src/aaa")
        } else {
            entered("p/src/again")
        };
        assert_eq!(found, Err(expected), "{shut} {first}");
    }
}

/// `SUB` declares `mod sub`, so a build of `p` compiles `p/src/sub/mod.rs`.
const SUB: Edit = (
    "p/src/lib.rs",
    b"mod layout;\nmod sub;\npub const MIDDLE: usize = crate::sub::B;\n",
    Some(
        "production\tmodule\tmod layout\nproduction\tmodule\tmod sub\n\
         production\titem\tpub const MIDDLE\nproduction\tvalue\tpub const MIDDLE = crate::sub::B\n",
    ),
);

/// Each arm sets a mode intended to deny listing. Mode 300 grants search permission on
/// `p/src/sub`, on the crate's own directory or on `p/src`, mode 000 grants none, and mode 400
/// on `p/src/sub` grants read permission only. With every directory
/// listed, the second `B` of `sub/mod.rs` counts beside the 7 of `layout.rs` and `MIDDLE` has
/// no value; only declared modules contribute, so `MIDDLE` stays 7 with `B` in
/// `sub/deep/mod.rs`. With the mode set, the test checks listing only if the kind check permits
/// it. The test expects a `kind` refusal if the kind query returns `PermissionDenied`, which
/// the mode-400 arm gives on a file system that reports no entry type for `p/src/sub/deep`, and
/// otherwise a `listing` refusal if `fs::read_dir` returns `PermissionDenied`. Every file of
/// the tree is tracked.
#[test]
fn a_directory_whose_listing_is_denied_refuses_the_lookup_beside_the_same_directory_listed() {
    let arms: [(&'static str, &str, u32, &str, Asked); 5] = [
        (
            "p/src/sub/mod.rs",
            "p/src/sub",
            0o300,
            "p/src/sub",
            Ok(None),
        ),
        (
            "p/src/sub/mod.rs",
            "p/src/sub",
            0o000,
            "p/src/sub",
            Ok(None),
        ),
        (
            "p/src/sub/deep/mod.rs",
            "p/src/sub",
            0o400,
            "p/src/sub/deep",
            Ok(Some(7)),
        ),
        ("p/src/sub/mod.rs", "p", 0o300, "p", Ok(None)),
        ("p/src/sub/mod.rs", "p/src", 0o300, "p/src", Ok(None)),
    ];
    for (second, folder, mode, named, listed) in arms {
        let planted = checkout(&with(&CRATE, &[SUB, nine(second)]), &[]);
        assert_eq!(asked(&planted), listed, "{named} {mode:o}");
        let (query, found) = sealed(&planted, &[(folder, mode)], || {
            let query = if unkinded(&planted, named) {
                Some("kind")
            } else {
                unlisted(&planted, named).then_some("listing")
            };
            (query, asked(&planted))
        });
        if let Some(query) = query {
            let refused = Err(barred(named, query));
            assert_eq!(found, refused, "{named} {mode:o}");
        } else {
            eprintln!(
                "a_directory_whose_listing_is_denied_refuses_the_lookup_beside_the_same_directory_listed: \
                 this process lists {named} at mode {mode:o}; the refusal is not checked"
            );
        }
        assert_eq!(asked(&planted), listed, "{named} {mode:o}");
    }
}

/// `p/src/aaa` links into `vault`, and the real directory `p/src/sub` holds the module with the
/// second `B`. With `vault` at mode 000 the test expects a `status` refusal for `p/src/aaa` if
/// `fs::metadata` returns `PermissionDenied`, whichever of the link and the directory was made
/// first. With `vault` at mode 700 the scan refuses the link as a link to a directory, and
/// without the link both declarations count and `MIDDLE` has no value.
#[test]
fn a_directory_beside_a_link_whose_status_is_denied_refuses_the_lookup_in_either_order_of_creation()
{
    for first in ["link", "directory"] {
        let planted = checkout(&with(&CRATE, &[SUB]), &[]);
        fs::create_dir_all(planted.root.join("vault/held")).expect("the link's target is made");
        let link = planted.root.join("p/src/aaa");
        let steps: [&dyn Fn(); 2] = [
            &|| symlink(planted.root.join("vault/held"), &link).expect("the link is made"),
            &|| edited(&planted, &[nine("p/src/sub/mod.rs")]),
        ];
        let order = if first == "link" { [0, 1] } else { [1, 0] };
        for step in order {
            steps[step]();
        }
        let (denied, found) = sealed(&planted, &[("vault", 0o000)], || {
            (unsearched(&planted, "p/src/aaa"), asked(&planted))
        });
        if denied {
            assert_eq!(found, Err(barred("p/src/aaa", "status")), "{first}");
        } else {
            eprintln!(
                "a_directory_beside_a_link_whose_status_is_denied_refuses_the_lookup_in_either_order_of_creation: \
                 this process searches a mode-000 directory; the denied status is not checked"
            );
        }
        assert_eq!(asked(&planted), Err(entered("p/src/aaa")), "{first}");
        fs::remove_file(&link).expect("the link is removed");
        assert_eq!(asked(&planted), Ok(None), "{first}");
    }
}

fn faulting(planted: &Planted) -> String {
    let fault = middle(planted, LINKED_ASKED).expect_err("the lookup ends with a fault");
    assert_eq!(fault.kind(), Kind::Fault);
    word(&planted.shown(fault.sentence())).to_owned()
}

/// The regular-file test of a `.rs` name that fails with `EACCES` is the walk's fault, and the
/// lookup returns it ahead of the refusal of a denied entry that sorts first. Mode 300 on
/// `p/src/aaa` grants the owner write and search permissions. In the first tree mode 400 grants
/// read permission on `p/src/sub`; if the process lacks search permission, the test of
/// `p/src/sub/mod.rs` fails. In the second tree `p/src/held.rs` links into `vault` at mode 000.
/// With the second directory at mode 700 the scan refuses `p/src/aaa`. The test checks fault
/// precedence only if listing `p/src/aaa` fails with `PermissionDenied` and `fs::metadata`
/// returns `PermissionDenied` for the `.rs` path. The baseline assertion runs in either case.
#[test]
fn a_rust_name_whose_regular_file_test_is_denied_is_a_fault_ahead_of_a_denied_entry() {
    let stray = nine("p/src/aaa/stray.rs");
    let files = with(&CRATE, &[SUB, nine("p/src/sub/mod.rs"), stray]);
    for (second, mode, named) in [
        ("p/src/sub", 0o400, "p/src/sub/mod.rs"),
        ("vault", 0o000, "p/src/held.rs"),
    ] {
        let planted = checkout(&files, &[("p/src/held.rs", "vault/held.rs")]);
        written(&planted.root.join("vault/held.rs"), EXTRA.1);
        if second == "vault" {
            assert_eq!(asked(&planted), Err(scanned("p/src/held.rs")));
        } else {
            fs::remove_file(planted.root.join("p/src/held.rs")).expect("the link is removed");
            assert_eq!(asked(&planted), Ok(None));
        }
        let (denied, found) = sealed(&planted, &[("p/src/aaa", 0o300), (second, mode)], || {
            let denied = unsearched(&planted, named);
            let found = (denied && unlisted(&planted, "p/src/aaa")).then(|| faulting(&planted));
            (denied, found)
        });
        let Some(found) = found else {
            eprintln!(
                "a_rust_name_whose_regular_file_test_is_denied_is_a_fault_ahead_of_a_denied_entry: \
                 this process lists or searches the directories ({denied}); the fault is not checked"
            );
            continue;
        };
        let error = io::Error::from_raw_os_error(libc::EACCES);
        assert_eq!(found, format!("<root>/{named}: {error}"));
        let listed = sealed(&planted, &[("p/src/aaa", 0o300)], || asked(&planted));
        assert_eq!(listed, Err(barred("p/src/aaa", "listing")));
    }
}

/// `Constants` caches successful crate scans, so reusing the same instance tests whether a
/// refusal persists. `p/src/sub/mod.rs` holds the one declaration of `B`, so a table kept from
/// the refused scan would give no value once the directory is listed.
#[test]
fn a_refused_scan_of_a_denied_entry_is_not_kept_and_the_crate_read_after_it_gives_its_value() {
    let bare: Edit = ("p/src/layout.rs", b"// x\n", Some(""));
    let planted = checkout(&with(&CRATE, &[bare, SUB, nine("p/src/sub/mod.rs")]), &[]);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let (path, name) = (planted.path(LINKED_ASKED), Text::from("MIDDLE"));
    let (denied, first) = sealed(&planted, &[("p/src/sub", 0o300)], || {
        let first = constant(&mut sources, &mut constants, &path, &name);
        (unlisted(&planted, "p/src/sub"), first)
    });
    if denied {
        let refused = barred("p/src/sub", "listing");
        assert_eq!(refused_source(&planted, first), refused);
        assert!(constants.crates.is_empty(), "{:?}", constants.crates);
    } else {
        eprintln!(
            "a_refused_scan_of_a_denied_entry_is_not_kept_and_the_crate_read_after_it_gives_its_value: \
             this process lists a mode-300 directory; the refusal is not checked"
        );
        constants = Constants::new();
    }
    let second = constant(&mut sources, &mut constants, &path, &name);
    assert_eq!(second, Ok(Some(9)));
}

/// The scan refuses the first failing entry by name, and a fault of the walk comes ahead of
/// every refusal. `p/src/m_sub` is at mode 300, and the test runs only if listing it fails with
/// `PermissionDenied`. Invalid UTF-8 in `ahead.rs` and the directory link `k_link` sort ahead
/// of `m_sub` and take precedence; invalid UTF-8 in `zeta.rs` and the directory link `z_link`
/// sort after it and leave its refusal. The status of `zz_long` fails with `ENAMETOOLONG`, the
/// walk's fault, though the name sorts last.
#[test]
fn the_scan_refuses_a_denied_entry_at_its_turn_among_the_crate_s_entries() {
    let planted = checkout(&with(&CRATE, &[ALONE]), &[]);
    let source = planted.root.join("p/src");
    fs::create_dir_all(source.join("m_sub")).expect("the directory is made");
    fs::create_dir_all(planted.root.join("q/held")).expect("the links' target is made");
    let shut = [("p/src/m_sub", 0o300)];
    if !sealed(&planted, &shut, || unlisted(&planted, "p/src/m_sub")) {
        eprintln!(
            "the_scan_refuses_a_denied_entry_at_its_turn_among_the_crate_s_entries: this process \
             lists a mode-300 directory; the refusal is not checked"
        );
        return;
    }
    let ask = || sealed(&planted, &shut, || asked(&planted));
    let refused = Err(barred("p/src/m_sub", "listing"));
    assert_eq!(ask(), refused);
    fs::write(source.join("ahead.rs"), b"// \xff\n").expect("the file is written");
    let undecoded = "Rust source <root>/p/src/ahead.rs: the bytes are not UTF-8 from byte 3";
    assert_eq!(ask(), Err(undecoded.to_owned()));
    fs::remove_file(source.join("ahead.rs")).expect("the file is removed");
    fs::write(source.join("zeta.rs"), b"// \xff\n").expect("the file is written");
    assert_eq!(ask(), refused);
    symlink(planted.root.join("q/held"), source.join("k_link")).expect("the link is made");
    assert_eq!(ask(), Err(entered("p/src/k_link")));
    fs::remove_file(source.join("k_link")).expect("the link is removed");
    symlink(planted.root.join("q/held"), source.join("z_link")).expect("the link is made");
    assert_eq!(ask(), refused);
    symlink("x".repeat(300), source.join("zz_long")).expect("the link is made");
    let error = io::Error::from_raw_os_error(libc::ENAMETOOLONG);
    let fault = format!("'<root>/p/src/zz_long': {error}");
    assert_eq!(sealed(&planted, &shut, || faulting(&planted)), fault);
}

type Plant<'p> = (&'p str, &'p str, i32);

/// `planted_scan` files the entries of a walk of `p` as the scan does. The walk lists by `list`,
/// and its query named in a plant fails for the plant's path with the plant's error code.
fn planted_scan(planted: &Planted, list: Lister, plants: &[Plant]) -> Result<Holders, Refusal> {
    let (root, shown) = (planted.root.join("p"), planted.path("p"));
    let hit = |query: &str, path: &Path| {
        let at = |(asked, target, _): &&Plant| *asked == query && path == planted.root.join(target);
        match plants.iter().find(at) {
            Some((_, _, code)) => Err(io::Error::from_raw_os_error(*code)),
            None => Ok(()),
        }
    };
    let listing = |folder: &Path| hit("listing", folder).and_then(|()| list(folder));
    let kind = |entry: &fs::DirEntry| hit("kind", &entry.path()).and_then(|()| entry.file_type());
    let status = |path: PathBuf| hit("status", &path).and_then(|()| fs::metadata(&path));
    filed(walked(&root, listing, kind, status)?, &shown, READ_LIMIT)
}

/// For `EACCES` and `EPERM`, in either listing order, the refusal names the entry, the query
/// and the error. With no denial planted both declarations of `B` stand in the table.
#[test]
fn a_denial_planted_at_each_query_of_the_walk_is_the_scan_s_refusal_in_either_listing_order() {
    let files = with(&CRATE, &[SUB, nine("p/src/sub/mod.rs")]);
    let links = [
        ("p/note", "p/src/layout.rs"),
        ("p/src/note", "p/src/layout.rs"),
    ];
    let planted = checkout(&files, &links);
    let holders = ["p/src/layout.rs", "p/src/sub/mod.rs"].map(|file| planted.path(file));
    let rows = [
        ("listing", "p"),
        ("listing", "p/src/sub"),
        ("kind", "p/Cargo.toml"),
        ("kind", "p/src"),
        ("kind", "p/src/sub"),
        ("status", "p/note"),
        ("status", "p/src/note"),
    ];
    for list in [sorted, reversed] {
        let table = planted_scan(&planted, list, &[]).expect("the crate is read");
        assert_eq!(table.get(&Text::from("B")), Some(&holders.to_vec()));
        for (query, target) in rows {
            for code in [libc::EACCES, libc::EPERM] {
                let refusal = planted_scan(&planted, list, &[(query, target, code)])
                    .expect_err("the scan refuses the denied entry");
                let sentence = denied(&planted.root.join(target), query, code);
                assert_eq!(
                    (refusal.kind(), refusal.sentence()),
                    (Kind::Refused, &sentence),
                    "{query} {target} {code}"
                );
            }
        }
    }
}

/// Reversing the listing order preserves refusal precedence, including when `plants` is empty.
/// For the same path, a `kind` denial takes precedence over invalid UTF-8.
#[test]
fn of_planted_denials_and_sources_that_are_not_utf_8_the_scan_refuses_the_first_by_name() {
    let files = with(&CRATE, &[SUB, nine("p/src/sub/mod.rs")]);
    let links = [
        ("p/src/note", "p/src/layout.rs"),
        ("p/src/tail", "p/src/layout.rs"),
    ];
    let planted = checkout(&files, &links);
    let refused = |list: Lister, plants: &[Plant]| {
        let refusal = planted_scan(&planted, list, plants).expect_err("the scan is refused");
        assert_eq!(refusal.kind(), Kind::Refused);
        word(&planted.shown(refusal.sentence())).to_owned()
    };
    let lost = |path: &str, query: &str, code: i32| {
        denied(&Path::new("<root>").join(path), query, code).to_string()
    };
    let (sub, note, tail) = ("p/src/sub", "p/src/note", "p/src/tail");
    for list in [sorted, reversed] {
        for (one, other) in [(libc::EACCES, libc::EPERM), (libc::EPERM, libc::EACCES)] {
            let plants = [("listing", sub, one), ("status", note, other)];
            assert_eq!(refused(list, &plants), lost(note, "status", other));
            let plants = [("listing", sub, one), ("status", tail, other)];
            assert_eq!(refused(list, &plants), lost(sub, "listing", one));
            let plants = [
                ("listing", sub, one),
                ("status", note, one),
                ("kind", "p/Cargo.toml", other),
            ];
            assert_eq!(refused(list, &plants), lost("p/Cargo.toml", "kind", other));
        }
    }
    let undecoded = |name: &str| {
        format!("Rust source <root>/p/src/{name}: the bytes are not UTF-8 from byte 3")
    };
    let listing = [("listing", sub, libc::EACCES)];
    fs::write(planted.root.join("p/src/zeta.rs"), b"// \xff\n").expect("the file is written");
    for list in [sorted, reversed] {
        assert_eq!(refused(list, &[]), undecoded("zeta.rs"));
        assert_eq!(refused(list, &listing), lost(sub, "listing", libc::EACCES));
        let own = [("kind", "p/src/zeta.rs", libc::EPERM)];
        assert_eq!(
            refused(list, &own),
            lost("p/src/zeta.rs", "kind", libc::EPERM)
        );
    }
    fs::write(planted.root.join("p/src/ahead.rs"), b"// \xff\n").expect("the file is written");
    for list in [sorted, reversed] {
        assert_eq!(refused(list, &listing), undecoded("ahead.rs"));
        let own = [("kind", "p/src/ahead.rs", libc::EACCES)];
        assert_eq!(
            refused(list, &own),
            lost("p/src/ahead.rs", "kind", libc::EACCES)
        );
    }
}

/// The walk marks directory links as `Entry::Linked` and returns them sorted among the crate's
/// files for a listing in either order, and the scan refuses the first failing entry by name.
/// Invalid UTF-8 in `zeta.rs` sorts after `k_link`, so the scan reports `k_link`. Invalid UTF-8
/// in `ahead.rs` takes precedence over `k_link`, as does the file link `extra.rs`.
#[test]
fn the_scan_refuses_a_linked_directory_at_its_turn_among_the_crate_s_entries() {
    let planted = checkout(&with(&CRATE, &[ALONE]), &[]);
    let source = planted.root.join("p/src");
    fs::create_dir_all(planted.root.join("q/held")).expect("the links' target is made");
    for name in ["z_link", "m_link", "k_link"] {
        symlink(planted.root.join("q/held"), source.join(name)).expect("the link is made");
    }
    let expected = [
        ("src/k_link", Entry::Linked),
        ("src/layout.rs", Entry::Source),
        ("src/lib.rs", Entry::Source),
        ("src/m_link", Entry::Linked),
        ("src/z_link", Entry::Linked),
    ]
    .map(|(name, entry)| (name.to_owned(), entry));
    for list in [sorted, reversed] {
        let found = walked(
            &planted.root.join("p"),
            list,
            fs::DirEntry::file_type,
            fs::metadata,
        );
        let found: Vec<(String, Entry)> = found
            .expect("the walk reads the crate")
            .into_iter()
            .map(|(names, _, entry)| (Text::join("/", &names).to_string(), entry))
            .collect();
        assert_eq!(found, expected);
    }
    assert_eq!(asked(&planted), Err(entered("p/src/k_link")));
    fs::write(source.join("ahead.rs"), b"// \xff\n").expect("the file is written");
    let undecoded = "Rust source <root>/p/src/ahead.rs: the bytes are not UTF-8 from byte 3";
    assert_eq!(asked(&planted), Err(undecoded.to_owned()));
    let links = ["p/src/k_link", "p/src/m_link", "p/src/z_link"];
    git(&planted.root, &[&["add", "--"][..], &links[..]].concat());
    assert_eq!(asked(&planted), Err(undecoded.to_owned()));
    fs::remove_file(source.join("ahead.rs")).expect("the file is removed");
    assert_eq!(asked(&planted), Err(entered("p/src/k_link")));
    fs::write(source.join("zeta.rs"), b"// \xff\n").expect("the file is written");
    assert_eq!(asked(&planted), Err(entered("p/src/k_link")));
    symlink(source.join("layout.rs"), source.join("extra.rs")).expect("the link is made");
    assert_eq!(asked(&planted), Err(scanned(EXTRA.0)));
}

/// `p/src/linked` is a link to `q/src`, and a structural input names `p/src/linked/lib.rs`. The
/// checker uses `q/src/lib.rs` as the anchor and checks the recorded value there: `MIDDLE` is
/// the `B` of `q/src/layout.rs`, 7, and an input that records 7 passes by the linked and direct
/// spellings. The checker rejects 9 for either path. A lookup across `p` fails when the scan
/// reaches `p/src/linked`.
#[test]
fn a_structural_input_whose_path_crosses_a_linked_directory_is_judged_at_the_path_it_resolves_to() {
    let other: [Edit; 3] = [
        ("q/Cargo.toml", b"", None),
        ("q/src/lib.rs", ALONE.1, ALONE.2),
        ("q/src/layout.rs", LINKED[2].1, LINKED[2].2),
    ];
    let files = with(&with(&CRATE, &[ALONE]), &other);
    let planted = checkout(&files, &[("p/src/linked", "q/src")]);
    let checked = |path: &str, value: &str| {
        let mut entry = Object::new();
        for (key, word) in [
            ("kind", "structural"),
            ("unit", "bytes"),
            ("path", path),
            ("symbol", "pub const MIDDLE"),
        ] {
            entry.insert(key, Value::String(Text::from(word)));
        }
        let value = Integer::from_digits(false, value).expect("the value is decimal digits");
        entry.insert("value", Value::Integer(value));
        let found = check_input(
            &Text::from("unit"),
            &Value::Object(entry),
            &Value::Object(Object::new()),
            &mut planted.sources(),
            &mut Constants::new(),
            &[],
        );
        found.map_err(|refusal| word(&planted.shown(refusal.sentence())).to_owned())
    };
    for path in ["p/src/linked/lib.rs", "q/src/lib.rs"] {
        assert_eq!(checked(path, "7"), Ok(()), "{path}");
        let other = format!(
            "malformed sizing worksheet: structural input unit records 9, but {path} declares \
             MIDDLE as 7"
        );
        assert_eq!(checked(path, "9"), Err(other), "{path}");
    }
    assert_eq!(asked(&planted), Err(entered("p/src/linked")));
}

/// `Constants` caches successful crate scans, so reusing the same instance tests whether a
/// refusal persists. The module below the link holds the one declaration of `B`, so a table kept
/// from the refused scan would give no value once a directory stands in the link's place.
#[test]
fn a_refused_scan_of_a_linked_directory_is_not_kept_and_the_crate_read_after_it_gives_its_value() {
    let bare: Edit = ("p/src/layout.rs", b"// x\n", Some(""));
    let files = with(&CRATE, &[bare, library!("crate::linked::B")]);
    let planted = checkout(&files, &[]);
    edited(&planted, &under("q/held", &[nine("mod.rs")]));
    let link = planted.root.join("p/src/linked");
    symlink(planted.root.join("q/held"), &link).expect("the link is made");
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let (path, name) = (planted.path(LINKED_ASKED), Text::from("MIDDLE"));
    let first = constant(&mut sources, &mut constants, &path, &name);
    assert_eq!(refused_source(&planted, first), entered("p/src/linked"));
    assert!(constants.crates.is_empty(), "{:?}", constants.crates);
    fs::remove_file(&link).expect("the link is removed");
    written(&link.join("mod.rs"), EXTRA.1);
    let second = constant(&mut sources, &mut constants, &path, &name);
    assert_eq!(second, Ok(Some(9)));
}

/// The anchor's check judges the link `p/src/extra.rs` at its target and reads the files above
/// that target. The value of `B` in these trees is an integer literal, so the lookup resolves
/// `B` directly in the target file. A lookup across `p` meets the same link in the crate's scan,
/// which refuses it whatever its target is.
fn in_link(planted: &Planted) -> Result<Option<u128>, Refusal> {
    let across = refused_source(planted, middle(planted, LINKED_ASKED));
    assert_eq!(across, scanned(EXTRA.0));
    let (path, name) = (planted.path("p/src/extra.rs"), Text::from("B"));
    constant(&mut planted.sources(), &mut Constants::new(), &path, &name)
}

/// The Rust lister reads `HASHED` as a constant and Python reads it as a comment. A link to
/// `a.txt` or `a.py` that holds `HASHED` refuses the lookup in the linked file: `p/src/extra.rs`
/// resolves to a name ending in `.txt` or `.py`, so the lookup reports that the target `is no
/// Rust file`. A link outside the checkout gives the path-resolution problem `is outside the
/// repository`. With the link of `LINKS`, the lookup gives the 9 of `q/src/a.rs`.
#[test]
fn a_linked_file_whose_target_is_no_rust_file_of_the_checkout_refuses_the_lookup() {
    const HASHED: &[u8] = b"#[allow(dead_code)] pub const B: usize = 9;\n";
    assert_eq!(in_link(&checkout(&LINKED, &LINKS)), Ok(Some(9)));
    let planted = checkout(&LINKED, &[]);
    let outside = planted.cargo.with_file_name("outside.rs");
    fs::write(&outside, LINKED[5].1).expect("the file outside is written");
    symlink(&outside, planted.root.join("p/src/extra.rs")).expect("the link is made");
    assert_eq!(
        refused_source(&planted, in_link(&planted)),
        format!("{LINKED_EXTRA}path <root>/p/src/extra.rs is outside the repository")
    );
    fs::write(&outside, b"pub(in crate) const B: usize = 9;\n").expect("the file outside changes");
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    let scoped = "production\titem\tpub(in crate) const B\n\
                  production\tvalue\tpub(in crate) const B = 9\n";
    replied(rows, &planted.root, "p/src/extra.rs", scoped);
    assert_eq!(
        refused_source(&planted, in_link(&planted)),
        format!("{LINKED_EXTRA}path <root>/p/src/extra.rs is outside the repository"),
        "an item under `pub(in crate)` in a file outside the repository refuses the lookup"
    );
    for target in ["q/src/a.txt", "q/src/a.py"] {
        let held: Edit = (target, HASHED, Some(NINE));
        let planted = checkout(&with(&LINKED, &[held]), &[("p/src/extra.rs", target)]);
        assert_eq!(
            refused_source(&planted, in_link(&planted)),
            format!(
                "{LINKED_EXTRA}source <root>/p/src/extra.rs resolves to <root>/{target}, which is \
                 no Rust file"
            )
        );
    }
}

/// A lookup of a name through a link that leads outside the checkout is refused by the path's
/// place ahead of the file's read and of the lister, whether or not the file declares the name.
/// The file outside declares `B` and no `C`, holds more bytes than the blob limit of 128, and has
/// a stand-in reply for its bytes: a lookup of `C` that read the file first would refuse its size
/// under that limit, and one that listed it under the default limit would start the lister and
/// answer no declaration. One `Constants` keeps the refusal behind a link retargeted to a Rust
/// file of the checkout, where a fresh `Constants` lists that file and finds no `C`. A link that
/// leads to itself, and whose name ends in the containment problem's last words, does not resolve:
/// the read names its problem, and behind the link's repair the same `Constants` reads the
/// value. An `unlisted` that told the containment problem by its ending kept the resolver's
/// sentence for that path.
#[test]
fn a_lookup_through_a_link_to_a_file_outside_the_checkout_is_refused_ahead_of_the_read() {
    let planted = checkout(&LINKED, &[]);
    let outside = planted.cargo.with_file_name("outside.rs");
    let link = planted.root.join("p/src/extra.rs");
    fs::write(&outside, [LINKED[5].1, LONG].concat()).expect("the file outside is written");
    symlink(&outside, &link).expect("the link is made");
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    replied(rows, &planted.root, "p/src/extra.rs", NINE);
    let (asked, name) = (planted.path("p/src/extra.rs"), Text::from("C"));
    let refused = format!("{LINKED_EXTRA}path <root>/p/src/extra.rs is outside the repository");
    let (mut limited, mut constants) = (planted.sources().with_blob_limit(128), Constants::new());
    let first = constant(&mut limited, &mut constants, &asked, &name);
    assert_eq!(refused_source(&planted, first), refused);
    let listed = constant(&mut planted.sources(), &mut Constants::new(), &asked, &name);
    assert_eq!(
        refused_source(&planted, listed),
        refused,
        "the default limit"
    );
    assert_eq!(planted.starts(), 0, "the refusals start no lister");
    fs::remove_file(&link).expect("the link is removed");
    symlink(planted.root.join("q/src/a.rs"), &link).expect("the link is made again");
    let second = constant(&mut limited, &mut constants, &asked, &name);
    assert_eq!(
        refused_source(&planted, second),
        refused,
        "behind the retargeted link"
    );
    assert_eq!(planted.starts(), 0, "the kept refusal starts no lister");
    let fresh = constant(&mut limited, &mut Constants::new(), &asked, &name);
    assert_eq!(fresh, Ok(None));
    assert!(
        planted.starts() > 0,
        "the Rust file of the checkout is listed"
    );
    let named = "p/src/x is outside the repository";
    let looped = planted.root.join(named);
    symlink(&looped, &looped).expect("the link leads to itself");
    let (asked, name, mut kept) = (planted.path(named), Text::from("B"), Constants::new());
    let unread = constant(&mut limited, &mut kept, &asked, &name);
    assert_eq!(
        refused_source(&planted, unread),
        format!(
            "Rust source <root>/{named}: Rust source '<root>/{named}' is unreadable: Too many \
             levels of symbolic links"
        ),
        "the read names the problem of a path that does not resolve"
    );
    fs::remove_file(&looped).expect("the link is removed");
    symlink(planted.root.join("q/src/a.rs"), &looped).expect("the link is repaired");
    let repaired = constant(&mut limited, &mut kept, &asked, &name);
    assert_eq!(repaired, Ok(Some(9)), "behind the link's repair");
}

/// A direct lookup through a link whose target is no Rust file by its name is refused, and one
/// `Constants` keeps that refusal behind a link retargeted to a Rust file: for the lookup, and for
/// an anchor on the same path text, which gets the lookup's problem and starts no lister. A fresh
/// `Constants` resolves the retargeted link for both. A `kept` that read the anchors' table alone
/// would resolve the link anew, list the Rust file and pass the anchor, where the lookup of the
/// same path is still refused; one that resolved and listed the file ahead of the kept refusal
/// would give the anchor its problem and start the lister. The target `q/src/a.txt` holds more
/// bytes than the blob limit of the case's `Sources`, and the lister's log holds no start right
/// behind the first lookup: a lookup that read the linked target ahead of the name's refusal
/// would refuse the target's size, and one that listed it would start the lister.
#[test]
fn a_refusal_of_a_target_that_is_no_rust_file_is_kept_behind_a_retargeted_link() {
    let held: Edit = ("q/src/a.txt", LONG, None);
    let links = [("p/src/extra.rs", "q/src/a.txt")];
    let planted = checkout(&with(&LINKED, &[held]), &links);
    let (mut sources, mut constants) = (planted.sources().with_blob_limit(128), Constants::new());
    let (asked, name) = (planted.path("p/src/extra.rs"), Text::from("B"));
    let problem =
        "source <root>/p/src/extra.rs resolves to <root>/q/src/a.txt, which is no Rust file";
    let first = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(
        refused_source(&planted, first),
        format!("{LINKED_EXTRA}{problem}")
    );
    assert_eq!(
        planted.starts(),
        0,
        "a lookup that reads the linked target ahead of the name's refusal starts the lister"
    );
    let (anchor, symbol) = (Text::from("p/src/extra.rs"), Text::from("pub const B"));
    let own = anchored(&mut sources, &mut Constants::new(), &anchor, &symbol)
        .expect("a target that is no Rust file is a problem")
        .expect("the anchor has a problem");
    assert_eq!(
        word(&planted.shown(&own)),
        "source p/src/extra.rs resolves to <root>/q/src/a.txt, which is no Rust file"
    );
    let link = planted.root.join("p/src/extra.rs");
    fs::remove_file(&link).expect("the link is removed");
    symlink(planted.root.join("q/src/a.rs"), &link).expect("the link is made again");
    let second = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(
        refused_source(&planted, second),
        format!("{LINKED_EXTRA}{problem}")
    );
    let starts = planted.starts();
    let again = anchored(&mut sources, &mut constants, &asked, &symbol);
    assert_eq!(
        planted.starts(),
        starts,
        "the kept refusal starts no lister"
    );
    let again = again
        .expect("a kept refusal is a problem")
        .expect("the anchor keeps the lookup's refusal");
    assert_eq!(word(&planted.shown(&again)), problem);
    let anew = anchored(&mut sources, &mut Constants::new(), &asked, &symbol);
    assert_eq!(anew, Ok(None));
    let fresh = constant(&mut sources, &mut Constants::new(), &asked, &name);
    assert_eq!(fresh, Ok(Some(9)));
    let placed = anchored(&mut sources, &mut Constants::new(), &anchor, &symbol);
    assert_eq!(placed, Ok(None));
}

/// An anchor's refusal of a target that is no Rust file by its name is kept for the path as well as
/// for the pair of path and symbol. The anchor on `p/src/extra.rs` and `pub const A` is refused
/// while the link leads to `q/src/a.txt`. Behind the link's retarget to `q/src/a.rs`, which
/// declares `A` and `B`, one `Constants` gives a second symbol of the same path text the first
/// problem and refuses a lookup of the path with it, and neither starts the lister; a fresh
/// `Constants` resolves both. A `kept` that files its refusal under the pair alone resolves the
/// new target for the second symbol and passes it, and the lookup reads the new file. The same
/// order then runs with the link leading outside the checkout first: the containment problem is
/// kept for the path as the name refusal is.
#[test]
fn an_anchor_s_name_refusal_is_kept_for_its_path_behind_a_retargeted_link() {
    let held: Edit = ("q/src/a.txt", LINKED[5].1, None);
    let two: Edit = ("q/src/a.rs", SECOND.1, SECOND.2);
    let links = [("p/src/extra.rs", "q/src/a.txt")];
    let planted = checkout(&with(&LINKED, &[held, two]), &links);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let (asked, name) = (planted.path("p/src/extra.rs"), Text::from("B"));
    let [first, second] = ["pub const A", "pub const B"].map(Text::from);
    let problem =
        "source <root>/p/src/extra.rs resolves to <root>/q/src/a.txt, which is no Rust file";
    let own = anchored(&mut sources, &mut constants, &asked, &first)
        .expect("a target that is no Rust file is a problem")
        .expect("the anchor has a problem");
    assert_eq!(word(&planted.shown(&own)), problem);
    let link = planted.root.join("p/src/extra.rs");
    fs::remove_file(&link).expect("the link is removed");
    symlink(planted.root.join("q/src/a.rs"), &link).expect("the link is made again");
    let again = anchored(&mut sources, &mut constants, &asked, &second);
    assert_eq!(planted.starts(), 0, "the kept refusal starts no lister");
    let again = again
        .expect("a kept refusal is a problem")
        .expect("a `kept` that files its refusal under the pair alone passes the second symbol");
    assert_eq!(word(&planted.shown(&again)), problem);
    let looked = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(
        refused_source(&planted, looked),
        format!("{LINKED_EXTRA}{problem}")
    );
    assert_eq!(planted.starts(), 0, "the refused lookup starts no lister");
    let anew = anchored(&mut sources, &mut Constants::new(), &asked, &second);
    assert_eq!(anew, Ok(None));
    let fresh = constant(&mut sources, &mut Constants::new(), &asked, &name);
    assert_eq!(fresh, Ok(Some(7)));
    let outside = planted.cargo.with_file_name("outside.rs");
    fs::write(&outside, SECOND.1).expect("the file outside is written");
    fs::remove_file(&link).expect("the link is removed");
    symlink(&outside, &link).expect("the link leads outside");
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let left = "path <root>/p/src/extra.rs is outside the repository";
    let own = anchored(&mut sources, &mut constants, &asked, &first)
        .expect("a path outside the repository is a problem")
        .expect("the anchor has a problem");
    assert_eq!(word(&planted.shown(&own)), left);
    fs::remove_file(&link).expect("the link is removed");
    symlink(planted.root.join("q/src/a.rs"), &link).expect("the link is made again");
    let starts = planted.starts();
    let again = anchored(&mut sources, &mut constants, &asked, &second);
    let looked = constant(&mut sources, &mut constants, &asked, &name);
    assert_eq!(
        planted.starts(),
        starts,
        "the kept problem starts no lister"
    );
    let again = again
        .expect("a kept problem is a problem")
        .expect("a `kept` that files the problem under the pair alone passes the second symbol");
    assert_eq!(word(&planted.shown(&again)), left);
    assert_eq!(
        refused_source(&planted, looked),
        format!("{LINKED_EXTRA}{left}")
    );
}

/// A direct lookup in a file whose name ends in anything other than `.rs` is refused by that name
/// ahead of the file's read and of the lister, with the sentence a structural input's anchor on
/// the file gets. `q/src/a.txt` holds a declaration of `B`, and the stand-in holds a reply for its
/// bytes: a lookup that listed the file first would start the lister and then refuse the
/// declaration's anchor with the same sentence. The same lookup in `q/src/a.rs`, which holds the
/// same bytes, starts the lister and gives 9.
#[test]
fn a_lookup_in_a_file_that_is_no_rust_file_by_its_name_starts_no_lister() {
    let held: Edit = ("q/src/a.txt", LINKED[5].1, None);
    let planted = checkout(&with(&LINKED, &[held]), &[]);
    let (mut sources, name) = (planted.sources(), Text::from("B"));
    let named = constant(
        &mut sources,
        &mut Constants::new(),
        &planted.path("q/src/a.txt"),
        &name,
    );
    assert_eq!(
        refused_source(&planted, named),
        "Rust source <root>/q/src/a.txt: source <root>/q/src/a.txt resolves to \
         <root>/q/src/a.txt, which is no Rust file"
    );
    assert_eq!(planted.starts(), 0);
    let listed = constant(
        &mut sources,
        &mut Constants::new(),
        &planted.path("q/src/a.rs"),
        &name,
    );
    assert_eq!(listed, Ok(Some(9)));
    assert!(planted.starts() > 0, "the Rust file is listed");
}

/// A file named `.rs` alone is no Rust file for a lookup, and a crate that holds an entry of that
/// name refuses a lookup across it. A direct lookup in `q/src/.rs`, which holds a declaration of
/// `B` and has a stand-in reply for its bytes, is refused by that name and starts no lister, beside
/// the same bytes in `q/src/a.rs`, which give 9: a lookup that tested the name's ending alone would
/// list the file. The scan of a crate takes each name that ends in `.rs`, a name of `.rs` alone
/// among them. `p/src/.rs` as a link to `q/src/a.rs` is refused by the scan as a symbolic link.
/// `p/src/.rs` as a regular file with a second declaration of `B`, beside the one in
/// `p/src/layout.rs`, is refused by the lookup in it, by its name. A walk that left such a name
/// out would count the declaration of `layout.rs` alone and give 7 for both trees. With the second
/// declaration in `p/src/extra.rs`, a Rust file, `MIDDLE` has no value.
#[test]
fn a_file_named_rs_alone_is_refused_by_a_lookup_and_refuses_a_lookup_across_its_crate() {
    let dotted: [Edit; 2] = [
        ("q/src/.rs", LINKED[5].1, None),
        ("p/src/.rs", LINKED[5].1, None),
    ];
    let planted = checkout(&with(&LINKED, &dotted), &[]);
    let (mut sources, name) = (planted.sources(), Text::from("B"));
    let named = constant(
        &mut sources,
        &mut Constants::new(),
        &planted.path("q/src/.rs"),
        &name,
    );
    assert_eq!(
        refused_source(&planted, named),
        "Rust source <root>/q/src/.rs: source <root>/q/src/.rs resolves to <root>/q/src/.rs, \
         which is no Rust file",
        "a name test of the suffix alone lists the file and refuses its declaration's anchor"
    );
    assert_eq!(planted.starts(), 0);
    let listed = constant(
        &mut sources,
        &mut Constants::new(),
        &planted.path("q/src/a.rs"),
        &name,
    );
    assert_eq!(listed, Ok(Some(9)));
    assert!(planted.starts() > 0, "the Rust file is listed");
    let linked = checkout(&LINKED, &[("p/src/.rs", "q/src/a.rs")]);
    let across = [
        middle(&linked, LINKED_ASKED),
        middle(&planted, LINKED_ASKED),
    ];
    assert!(
        across.iter().all(Result::is_err),
        "a walk that leaves the name out gives the 7 of `layout.rs`: {across:?}"
    );
    let [link, file] = across;
    assert_eq!(
        refused_source(&linked, link),
        "Rust source <root>/p/src/.rs: the entry is a symbolic link, and the scan of a crate reads \
         regular files alone"
    );
    assert_eq!(
        refused_source(&planted, file),
        "Rust source <root>/p/src/.rs: source <root>/p/src/.rs resolves to <root>/p/src/.rs, \
         which is no Rust file"
    );
    let control = checkout(&with(&LINKED, &[EXTRA]), &[]);
    assert_eq!(middle(&control, LINKED_ASKED), Ok(None));
}

/// The crate's scan reads `lib.rs` and `inner.rs` below `p/src`. The walk of `inner.rs` reads
/// `lib.rs`, which places it, and then `p/src.rs`. With `p/src.rs` in UTF-8, both declarations of
/// `B` count and `MIDDLE` has no value. With the byte 0xFF in `p/src.rs`, the lookup refuses;
/// `lib.rs`'s `B` counted alone would give 7.
#[test]
fn a_file_named_for_the_scanned_directory_that_is_not_utf_8_refuses_the_lookup() {
    assert_eq!(middle(&checkout(&NAMED, &[]), NAMED_ASKED), Ok(None));
    let marred: Edit = ("p/src.rs", b"// \xff\n", Some(""));
    let planted = checkout(&with(&NAMED, &[marred]), &[]);
    assert_eq!(
        refused_source(&planted, middle(&planted, NAMED_ASKED)),
        format!("{NAMED_INNER}the bytes are not UTF-8 from byte 3")
    );
}

/// 200 slashes are one comment line. `LONG` is longer than the blob limit of 128 bytes, and every
/// other file of `NAMED` is shorter.
const LONG: &[u8] = &[b'/'; 200];

/// With `LONG` in `p/src.rs` under the default blob limit, the lister lists `p/src.rs` and `MIDDLE`
/// has no value. The walk of `inner.rs` refuses, and the lookup with it, when the lister refuses
/// the text of `p/src.rs` and when `p/src.rs` passes a blob limit of 128 bytes.
#[test]
fn a_file_above_a_declaration_that_the_lister_refuses_or_that_passes_the_limit_refuses_the_lookup()
{
    let unparsed = checkout(&with(&NAMED, &[("p/src.rs", b"fn (\n", None)]), &[]);
    refuse(&unparsed, "p/src.rs", UNPARSED);
    assert_eq!(
        refused_source(&unparsed, middle(&unparsed, NAMED_ASKED)),
        format!("{NAMED_INNER}{UNPARSED}")
    );
    let planted = checkout(&with(&NAMED, &[("p/src.rs", LONG, Some(""))]), &[]);
    assert_eq!(middle(&planted, NAMED_ASKED), Ok(None));
    let mut limited = planted.sources().with_blob_limit(128);
    assert_eq!(
        refused_source(&planted, middle_under(&planted, &mut limited, NAMED_ASKED)),
        format!("{NAMED_INNER}source PosixPath('<root>/p/src.rs') exceeds 128 bytes")
    );
}

/// The first lookup lists each file under the default limit and gives no value for `MIDDLE`.
/// Changing `p/src.rs` forces `Sources` to request fresh rows.
#[test]
fn a_lister_that_does_not_start_or_passes_its_limit_above_a_declaration_refuses_the_lookup() {
    let planted = checkout(&NAMED, &[]);
    let mut sources = planted.sources();
    let default = sources.limit();
    assert_eq!(middle_under(&planted, &mut sources, NAMED_ASKED), Ok(None));
    fs::write(planted.root.join("p/src.rs"), "// y\n").expect("the file changes");
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    let (lister, aside) = (rows.join("replay"), rows.join("aside"));
    let unrun = |reason: &str| format!("{NAMED_INNER}`{}` did not run: {reason}", lister.display());
    fs::rename(&lister, &aside).expect("the lister is moved away");
    assert_eq!(
        refused_source(&planted, middle_under(&planted, &mut sources, NAMED_ASKED)),
        unrun("No such file or directory (os error 2)")
    );
    script(&lister, "#!/bin/sh\nexec /usr/bin/sleep 30\n");
    sources.limit_to(Duration::from_secs(3));
    assert_eq!(
        refused_source(&planted, middle_under(&planted, &mut sources, NAMED_ASKED)),
        unrun("timed out after 3 seconds")
    );
    fs::rename(&aside, &lister).expect("the lister is put back");
    sources.limit_to(default);
    replied(rows, &planted.root, "p/src.rs", "");
    assert_eq!(middle_under(&planted, &mut sources, NAMED_ASKED), Ok(None));
}

/// The walk of `leaf.rs` goes up through `pkg/src/area.rs` to `pkg/src/lib.rs` and reads
/// `pkg/Cargo.toml` to determine whether `pkg/src/lib.rs` is a crate root. Under the default blob
/// limit the walk reads the 200-byte manifest and `MIDDLE` has no value. At 128 bytes, the blob
/// limit blocks the manifest read, so the lookup refuses.
#[test]
fn a_manifest_above_a_declaration_that_passes_the_limit_refuses_the_lookup() {
    let planted = checkout(&with(&AREA, &[("pkg/Cargo.toml", &[b'#'; 200], None)]), &[]);
    assert_eq!(middle(&planted, AREA_ASKED), Ok(None));
    let mut limited = planted.sources().with_blob_limit(128);
    assert_eq!(
        refused_source(&planted, middle_under(&planted, &mut limited, AREA_ASKED)),
        format!(
            "{AREA_LEAF}its manifest pkg/Cargo.toml: manifest PosixPath('<root>/pkg/Cargo.toml') \
             exceeds 128 bytes"
        )
    );
}

const HELD: &str = "c/src/held.rs";

/// `held.rs` and `layout.rs` both declare `B`. With `sources` limited to `limit` bytes, `kept`
/// caches anchors for `MIDDLE` and `layout.rs`'s `B`, each source file's items, and the crate's
/// table. Looking up `B` in `held.rs` requires a fresh anchor lookup.
fn warmed(limit: u64) -> (Planted, Sources, Constants) {
    let files: [Edit; 4] = [
        ("c/Cargo.toml", b"", None),
        (
            "c/src/lib.rs",
            b"mod held;\nmod layout;\npub const FIRST: usize = crate::A;\n\
              pub const MIDDLE: usize = crate::B;\n",
            Some(
                "production\tmodule\tmod held\nproduction\tmodule\tmod layout\n\
                 production\titem\tpub const FIRST\nproduction\tvalue\tpub const FIRST = crate::A\n\
                 production\titem\tpub const MIDDLE\nproduction\tvalue\tpub const MIDDLE = crate::B\n",
            ),
        ),
        (
            HELD,
            b"pub const A: usize = 1;\npub const B: usize = 9;\n",
            Some(
                "production\titem\tpub const A\nproduction\tvalue\tpub const A = 1\n\
                 production\titem\tpub const B\nproduction\tvalue\tpub const B = 9\n",
            ),
        ),
        ("c/src/layout.rs", b"pub const B: usize = 7;\n", Some(SEVEN)),
    ];
    let planted = checkout(&files, &[]);
    let mut sources = planted.sources().with_blob_limit(limit);
    let mut kept = Constants::new();
    let lib = planted.path("c/src/lib.rs");
    let first = constant(&mut sources, &mut kept, &lib, &Text::from("FIRST"));
    assert_eq!(first, Ok(Some(1)));
    for (file, name) in [("c/src/lib.rs", "MIDDLE"), ("c/src/layout.rs", "B")] {
        let found = declared(
            &mut sources,
            &mut kept,
            &planted.path(file),
            &Text::from(name),
        );
        assert_eq!(found.map(|found| found.len()), Ok(1), "{file}");
    }
    (planted, sources, kept)
}

fn kept_middle(planted: &Planted, sources: &mut Sources, kept: &mut Constants) -> String {
    let (lib, name) = (planted.path("c/src/lib.rs"), Text::from("MIDDLE"));
    let sentence = refused_source(planted, constant(sources, kept, &lib, &name));
    let held = format!("Rust source <root>/{HELD}: source <root>/{HELD}");
    let cause = sentence.strip_prefix(&held);
    cause.unwrap_or_else(|| panic!("{sentence}")).to_owned()
}

/// Behind the kept tables, the lookup of `MIDDLE` checks the anchor of `held.rs`'s `B` afresh. With
/// `held.rs` unchanged both declarations count and `MIDDLE` has no value. The lookup refuses when
/// that check cannot read `held.rs`, cannot list it, runs under a `Sources` whose Cargo does not
/// start, or runs in a tree Git cannot list; `layout.rs`'s `B` counted alone would give 7.
#[test]
fn an_anchor_s_check_that_is_refused_behind_kept_tables_refuses_the_lookup() {
    let limit = 1 << 12;
    let (planted, mut sources, mut kept) = warmed(limit);
    let (lib, name) = (planted.path("c/src/lib.rs"), Text::from("MIDDLE"));
    assert_eq!(constant(&mut sources, &mut kept, &lib, &name), Ok(None));

    let (planted, mut sources, mut kept) = warmed(limit);
    let held = planted.root.join(HELD);
    fs::remove_file(&held).expect("the file is removed");
    over(&held, limit);
    assert_eq!(
        kept_middle(&planted, &mut sources, &mut kept),
        format!(" PosixPath('<root>/{HELD}') exceeds {limit} bytes")
    );

    let (planted, mut sources, mut kept) = warmed(limit);
    fs::write(planted.root.join(HELD), "fn (\n").expect("the file changes");
    refuse(&planted, HELD, UNPARSED);
    assert_eq!(
        kept_middle(&planted, &mut sources, &mut kept),
        format!(": {UNPARSED}")
    );

    let (planted, _, mut kept) = warmed(limit);
    let absent = planted.cargo.with_file_name("absent-cargo");
    let unbuilt = planted.sources().with_cargo(absent.clone().into());
    assert_eq!(
        kept_middle(&planted, &mut unbuilt.with_blob_limit(limit), &mut kept),
        format!(
            ": `{} build --quiet --release --message-format=json-render-diagnostics --package \
             source-anchors --target host-tuple` did not run: No such file or directory (os error 2)",
            absent.display()
        )
    );

    let (planted, _, mut kept) = warmed(limit);
    fs::remove_dir_all(planted.root.join(".git")).expect("the repository is removed");
    assert_eq!(
        kept_middle(
            &planted,
            &mut planted.sources().with_blob_limit(limit),
            &mut kept
        ),
        ": the tracked files cannot be listed: git ls-files exited 128: fatal: not a git repository \
         (or any of the parent directories): .git"
    );
}

/// Each `LIBRARY` entry edits `rooted`'s `crate/src/lib.rs` by adding one `mod` line, which
/// declares the module named in the first field.
const LIBRARY: [(&str, Edit); 2] = [
    (
        "stray",
        (
            "crate/src/lib.rs",
            b"mod layout;\nmod outer;\nmod stray;\npub const MIDDLE: usize = crate::outer::inner::B;\n",
            Some(
                "production\tmodule\tmod layout\nproduction\tmodule\tmod outer\n\
                 production\tmodule\tmod stray\nproduction\titem\tpub const MIDDLE\n\
                 production\tvalue\tpub const MIDDLE = crate::outer::inner::B\n",
            ),
        ),
    ),
    (
        "orphan",
        (
            "crate/src/lib.rs",
            b"mod layout;\nmod outer;\nmod orphan;\npub const MIDDLE: usize = crate::outer::inner::B;\n",
            Some(
                "production\tmodule\tmod layout\nproduction\tmodule\tmod outer\n\
                 production\tmodule\tmod orphan\nproduction\titem\tpub const MIDDLE\n\
                 production\tvalue\tpub const MIDDLE = crate::outer::inner::B\n",
            ),
        ),
    ),
];

/// The recorded tree gives `MIDDLE` the value 9 from the `B` of `outer/inner.rs`. A tracked file
/// with a second `B` makes the lookup return `Ok(None)` when `lib.rs` declares the file's module.
/// The walk finds the `stray` module undeclared both in `crate/src` with the original `lib.rs` and
/// in `crate/loose`.
#[test]
fn a_file_that_no_file_declares_is_left_out_of_a_lookup_across_the_crate() {
    let second: Edit = (
        "crate/src/stray.rs",
        b"pub const B: usize = 7;\n",
        Some(SEVEN),
    );
    assert_eq!(rooted(&[second, LIBRARY[0].1]).1, Ok(None));
    assert_eq!(rooted(&[second]).1, Ok(Some(9)));
    let loose: Edit = ("crate/loose/stray.rs", second.1, second.2);
    assert_eq!(rooted(&[loose]).1, Ok(Some(9)));
}

/// `orphan.rs` declares `orphan/part.rs`, which holds a second `B`. Where `lib.rs` declares
/// `orphan`, both declarations count and `MIDDLE` has no value. Where no file declares
/// `orphan.rs`, walking `part.rs` propagates the error from checking whether `lib.rs` declares
/// `orphan`.
#[test]
fn a_file_that_only_an_undeclared_file_declares_refuses_the_lookup_though_no_crate_holds_it() {
    let files: [Edit; 2] = [
        (
            "crate/src/orphan.rs",
            b"mod part;\n",
            Some("production\tmodule\tmod part\n"),
        ),
        (
            "crate/src/orphan/part.rs",
            b"pub const B: usize = 7;\n",
            Some(SEVEN),
        ),
    ];
    assert_eq!(rooted(&with(&files, &[LIBRARY[1].1])).1, Ok(None));
    let (planted, found) = rooted(&files);
    assert_eq!(
        refused_source(&planted, found),
        "Rust source <root>/crate/src/orphan/part.rs: source <root>/crate/src/orphan/part.rs: no \
         `mod orphan;` line in crate/src/lib.rs declares crate/src/orphan.rs"
    );
}

/// `declaring` plants a crate whose `layout.rs` declares `B` as 7 and whose `lib.rs` holds `lines`
/// between `mod layout;` and `MIDDLE`, uses `rows` as the listing for `lines`, applies the `added`
/// edits, and asks for `MIDDLE`.
fn declaring(lines: &str, rows: &str, added: &[Edit]) -> Result<Option<u128>, Refusal> {
    let library = format!("mod layout;\n{lines}pub const MIDDLE: usize = crate::B;\n");
    let listed = format!(
        "production\tmodule\tmod layout\n{rows}production\titem\tpub const MIDDLE\n\
         production\tvalue\tpub const MIDDLE = crate::B\n"
    );
    let files: [Edit; 2] = [
        ("c/Cargo.toml", b"", None),
        ("c/src/layout.rs", b"pub const B: usize = 7;\n", Some(SEVEN)),
    ];
    let planted = checkout(&with(&files, added), &[]);
    let file = planted.root.join("c/src/lib.rs");
    fs::write(file, library).expect("the library is written");
    git(&planted.root, &["add", "--", "c/src/lib.rs"]);
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    replied(rows, &planted.root, "c/src/lib.rs", &listed);
    middle(&planted, "c/src/lib.rs")
}

/// A build compiles a file that a `mod` line inside an inline module declares and one that a
/// `#[path]` line names in another directory, so it compiles two declarations of `B` in each of
/// those trees. The walk lists candidates above each target and scans sibling files for targets
/// other than `mod.rs`. It finds
/// neither declaration and ends at an absence end, so the lookup counts one `B` and returns 7. The
/// same `B` in a file that a `mod` line of a file above declares, or that a `#[path]` line of its
/// own directory names in the case of `far/leaf.rs`, counts, and `MIDDLE` has no value.
#[test]
fn a_compiled_file_whose_declaration_the_walk_skips_is_left_out() {
    let nine = |path: &'static str| -> Edit { (path, b"pub const B: usize = 9;\n", Some(NINE)) };
    let module = "production\tmodule\tmod ";
    let shelf: Edit = (
        "c/src/shelf.rs",
        b"mod inner;\n",
        Some("production\tmodule\tmod inner\n"),
    );
    let inner = nine("c/src/shelf/inner.rs");
    let placed = declaring("mod shelf;\n", &format!("{module}shelf\n"), &[shelf, inner]);
    assert_eq!(placed, Ok(None));
    let inline = declaring(
        "mod shelf {\n    mod inner;\n}\n",
        "production\titem\tmod shelf\nproduction\titem\tmod inner\n",
        &[inner],
    );
    assert_eq!(inline, Ok(Some(7)));
    let placed = declaring(
        "mod leaf;\n",
        &format!("{module}leaf\n"),
        &[nine("c/src/leaf.rs")],
    );
    assert_eq!(placed, Ok(None));
    let far = "#[path = \"../far/leaf.rs\"]\nmod leaf;\n";
    let listed = "production\titem\tmod leaf\nproduction\tpath\tmod leaf = ../far/leaf.rs\n";
    let pathed = declaring(far, listed, &[nine("c/far/leaf.rs")]);
    assert_eq!(pathed, Ok(Some(7)));
    let near: [Edit; 3] = [
        nine("c/far/leaf.rs"),
        (
            "c/far.rs",
            b"mod near;\n",
            Some("production\tmodule\tmod near\n"),
        ),
        (
            "c/far/near.rs",
            b"#[path = \"leaf.rs\"]\nmod held;\n",
            Some("production\titem\tmod held\nproduction\tpath\tmod held = leaf.rs\n"),
        ),
    ];
    assert_eq!(declaring(far, listed, &near), Ok(None));
}

/// `lib.rs` declares `deep/side.rs` by a `#[path]` line, and `side.rs` declares `mod.rs` of its
/// own directory by another, so a build compiles two declarations of `B`. For a target named
/// `mod.rs`, the walk checks only ancestor files for `mod deep;`. When `lib.rs` declares `side`,
/// the walk ends at an absence end, and the lookup counts one `B` and returns 7. With `mod deep;`
/// in `lib.rs`, both count and `MIDDLE` has no value.
#[test]
fn a_mod_rs_that_a_path_line_of_its_own_directory_declares_is_left_out() {
    let side: Edit = (
        "c/src/deep/side.rs",
        b"#[path = \"mod.rs\"]\nmod held;\n",
        Some("production\titem\tmod held\nproduction\tpath\tmod held = mod.rs\n"),
    );
    let deep: [Edit; 2] = [
        side,
        (
            "c/src/deep/mod.rs",
            b"pub const B: usize = 9;\n",
            Some(NINE),
        ),
    ];
    let placed = declaring("mod deep;\n", "production\tmodule\tmod deep\n", &deep);
    assert_eq!(placed, Ok(None));
    let beside = declaring(
        "#[path = \"deep/side.rs\"]\nmod side;\n",
        "production\titem\tmod side\nproduction\tpath\tmod side = deep/side.rs\n",
        &deep,
    );
    assert_eq!(beside, Ok(Some(7)));
}

/// `p/src/first.rs` and `p/src/side.rs` each hold the ungated line that names `helper.rs`, which
/// holds the second `B`. `p/src/lib.rs` declares `side`, and `p/src/mod.rs` declares `first`, so
/// the walk above `first.rs` reaches `p/lib.rs`, outside the crate's scan of `p/src`. With
/// `p/lib.rs` in UTF-8, both declarations of `B` count and `MIDDLE` has no value. With the byte
/// 0xFF in `p/lib.rs`, the lookup refuses.
#[test]
fn a_file_above_a_file_beside_a_declaring_file_that_is_not_utf_8_refuses_the_lookup() {
    let line: &[u8] = b"#[path = \"helper.rs\"]\nmod support;\n";
    let listed = Some("production\titem\tmod support\nproduction\tpath\tmod support = helper.rs\n");
    let above = Some("production\tmodule\tmod src\n");
    let files: [Edit; 8] = [
        ("p/Cargo.toml", b"", None),
        ("p/lib.rs", b"mod src;\n// x\n", above),
        ("p/src/Cargo.toml", b"", None),
        (
            "p/src/mod.rs",
            b"mod first;\n",
            Some("production\tmodule\tmod first\n"),
        ),
        (
            "p/src/lib.rs",
            b"mod side;\npub const B: usize = 7;\npub const MIDDLE: usize = crate::B;\n",
            Some(
                "production\tmodule\tmod side\nproduction\titem\tpub const B\n\
                 production\tvalue\tpub const B = 7\nproduction\titem\tpub const MIDDLE\n\
                 production\tvalue\tpub const MIDDLE = crate::B\n",
            ),
        ),
        ("p/src/first.rs", line, listed),
        ("p/src/side.rs", line, listed),
        ("p/src/helper.rs", b"pub const B: usize = 9;\n", Some(NINE)),
    ];
    assert_eq!(middle(&checkout(&files, &[]), "p/src/lib.rs"), Ok(None));
    let marred: Edit = ("p/lib.rs", b"mod src;\n// \xff\n", above);
    let planted = checkout(&with(&files, &[marred]), &[]);
    assert_eq!(
        refused_source(&planted, middle(&planted, "p/src/lib.rs")),
        "Rust source <root>/p/src/helper.rs: source <root>/p/src/helper.rs: its parent module \
         p/lib.rs: the bytes are not UTF-8 from byte 12"
    );
}

/// The table of `Constants` keeps the kind of each anchor of `B`: `outer/inner.rs` is declared,
/// `stray.rs` has no declaring line in `lib.rs`, `tests/held.rs` is test code by its path, and
/// `orphan/part.rs` is declared by `orphan.rs` alone, whose own walk ends undeclared.
#[test]
fn the_kept_anchor_holds_one_of_the_four_kinds_with_its_problem() {
    let second = |path: &'static str| -> Edit { (path, b"pub const B: usize = 7;\n", Some(SEVEN)) };
    let orphan: Edit = (
        "crate/src/orphan.rs",
        b"mod part;\n",
        Some("production\tmodule\tmod part\n"),
    );
    let (planted, _) = rooted(&[
        second("crate/src/stray.rs"),
        second("crate/src/tests/held.rs"),
        orphan,
        second("crate/src/orphan/part.rs"),
    ]);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let symbol = Text::from("pub const B");
    let mut kind = |file: &str| {
        let path = planted.path(&format!("crate/src/{file}"));
        let anchor = kept(&mut sources, &mut constants, &path, &symbol);
        let shown = |text: Text| word(&planted.shown(&text)).to_owned();
        match anchor.expect("the anchor is judged") {
            Anchor::Production => ("production", String::new()),
            Anchor::Excluded(text) => ("excluded", shown(text)),
            Anchor::Unplaced(text) => ("unplaced", shown(text)),
            Anchor::Refused(text) => ("refused", shown(text)),
        }
    };
    assert_eq!(kind("outer/inner.rs"), ("production", String::new()));
    let source = |file: &str| format!("source <root>/crate/src/{file}: no `mod ");
    let stray = "stray;` line in crate/src/lib.rs declares crate/src/stray.rs";
    assert_eq!(kind("stray.rs"), ("unplaced", source("stray.rs") + stray));
    let tested = "producer <root>/crate/src/tests/held.rs is test code";
    assert_eq!(kind("tests/held.rs"), ("excluded", tested.to_owned()));
    let part = "orphan;` line in crate/src/lib.rs declares crate/src/orphan.rs";
    assert_eq!(
        kind("orphan/part.rs"),
        ("refused", source("orphan/part.rs") + part)
    );
}

/// `undecided` returns each matching line's 1-based number and its text without leading white
/// space. A trimmed line that begins with `#[cfg_attr(` starts an attribute whose text runs to
/// its close, the first `)` that only white space separates from a `]`. Where the text reaches no
/// close, it ends ahead of the next line that begins with `#[`, or with the last line. The line
/// matches when a `path` in that text stands ahead of `=` with only white space between them, a
/// line break included. A trimmed line that begins with `#[path`, optional white space and `=`
/// matches unless its trimmed value starts with `"`, `r"` or `r#`. An empty value matches.
/// `undecided` reads a `#[path` line on its own.
fn undecided(source: &str) -> Vec<(usize, &str)> {
    fn valued(text: &str) -> Option<&str> {
        text.trim_start().strip_prefix('=').map(str::trim_start)
    }
    let literal = |value: &str| {
        ["\"", "r\"", "r#"]
            .iter()
            .any(|open| value.starts_with(open))
    };
    let lines: Vec<&str> = source.lines().map(str::trim_start).collect();
    let attribute = |at: usize| {
        let mut text = String::new();
        let mut closing = false;
        for (behind, line) in lines[at..].iter().enumerate() {
            if behind > 0 && line.starts_with("#[") {
                break;
            }
            for (index, character) in line.char_indices() {
                if closing && character == ']' {
                    text.push_str(&line[..index]);
                    return text;
                }
                closing = character == ')' || (closing && character.is_whitespace());
            }
            text.push_str(line);
            text.push('\n');
        }
        text
    };
    let matched = |at: usize, line: &str| match line.strip_prefix("#[path") {
        Some(rest) => valued(rest).is_some_and(|value| !literal(value)),
        None => {
            line.starts_with("#[cfg_attr(")
                && attribute(at)
                    .split("path")
                    .skip(1)
                    .any(|rest| valued(rest).is_some())
        }
    };
    let numbered = lines.iter().enumerate();
    numbered
        .filter(|(at, line)| matched(*at, line))
        .map(|(at, line)| (at + 1, *line))
        .collect()
}

/// The walk reads as undeclared a file that a `mod` line declares by a `path` under a `cfg_attr`
/// whose predicate the lister leaves undecided, or by a `path` value that is no string literal.
/// The worksheet omits `const` items from such files. The case reports each line that `undecided`
/// matches in a tracked Rust source of a crate that holds the resolved source of a committed
/// structural input, even when the lister can decide the `cfg_attr` predicate.
#[test]
fn the_crates_of_the_committed_structural_inputs_hold_no_cfg_attr_path_and_no_computed_path() {
    let planted = [
        "#[cfg_attr(unix, path = \"a.rs\")]",
        "mod a;",
        "    #[path = concat!(\"b\", \".rs\")]",
        "\"#[cfg_attr(unix, path = \\\"c.rs\\\")] mod c;\"",
        "#[path = \"d.rs\"]",
        "// #[cfg_attr(unix, path = \"e.rs\")]",
        "#[cfg_attr(test, allow(dead_code))]",
        "#[cfg_attr(",
        "    unix,",
        "    path = \"f.rs\"",
        ")]",
        "mod f;",
        "#[cfg_attr(",
        "    test,",
        "    allow(dead_code)",
        ")]",
        "#[path = \"g.rs\"]",
        "mod g;",
        "#[cfg_attr(",
        "    test,",
        "    allow(dead_code)",
        ")] // path = \"h.rs\"",
        "#[cfg_attr(test, allow(dead_code)) ]",
        "#[path = \"i.rs\"]",
        "mod i;",
        "#[cfg_attr(",
        "    unix,",
        "    path",
        "        = \"j.rs\"",
        ")]",
        "mod j;",
        "#[cfg_attr(unix, allow(dead_code)",
        "#[path = \"k.rs\"]",
        "mod k;",
        "#[cfg_attr(",
        "    unix,",
        "    path = \"l.rs\"",
    ]
    .join("\n");
    let found: Vec<(usize, &str)> = undecided(&planted);
    assert_eq!(
        found,
        [
            (1, "#[cfg_attr(unix, path = \"a.rs\")]"),
            (3, "#[path = concat!(\"b\", \".rs\")]"),
            (8, "#[cfg_attr("),
            (26, "#[cfg_attr("),
            (35, "#[cfg_attr(")
        ]
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = root.canonicalize().expect("the checkout resolves");
    let worksheet = load(&root.join(WORKSHEET), Form::Path).expect("the worksheet loads");
    let inputs = members(&worksheet).get("inputs");
    let inputs = members(inputs.expect("the worksheet holds inputs"));
    let paths = inputs
        .iter()
        .filter_map(|(_, input)| members(input).get("path"));
    let mut crates: Vec<PathBuf> = paths
        .map(|path| {
            let (_, source) = spelled_path(&root, &Text::from(word(path)))
                .unwrap_or_else(|problem| panic!("{problem}"));
            let held = crate_directory(&root, &source).expect("the manifests are looked up");
            held.expect("a structural input's source stands in a crate")
                .0
        })
        .collect();
    crates.sort();
    crates.dedup();
    assert!(!crates.is_empty(), "the worksheet holds a structural input");
    let mut unread = Vec::new();
    for directory in &crates {
        let mut git = std::process::Command::new("git");
        git.args(["ls-files", "-z", "--"]).arg(directory);
        git.current_dir(&root);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                git.env_remove(name);
            }
        }
        let listed = git.output().expect("git starts");
        let failed = String::from_utf8_lossy(&listed.stderr);
        assert!(listed.status.success(), "git ls-files: {failed}");
        let names = listed.stdout.split(|byte| *byte == 0);
        let sources: Vec<&[u8]> = names.filter(|name| name.ends_with(b".rs")).collect();
        assert!(!sources.is_empty(), "{directory:?} tracks a Rust source");
        for file in sources {
            let file = Path::new(OsStr::from_bytes(file));
            let source = fs::read_to_string(root.join(file)).expect("a tracked source reads");
            for (at, line) in undecided(&source) {
                unread.push(format!(
                    "{}:{at}: read this line: where the lister leaves its predicate undecided or \
                     its path value is no string literal, the walk reads the file this line \
                     declares as undeclared: {line}",
                    file.display()
                ));
            }
        }
    }
    assert!(unread.is_empty(), "{}", unread.join("\n"));
}
