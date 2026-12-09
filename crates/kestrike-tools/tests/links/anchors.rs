use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::process::{Command, Stdio};

use kestrike_tools::json::{Object, Value};
use kestrike_tools::links::Outcome;
use kestrike_tools::text::Text;

use super::deadline::{DEADLINE, within};
use super::support::{MODEL, Tree, ended, lines, object, string};

pub(super) const PLANTED: &str = "crates/planted/item.rs";
const BRACES: &str = "fn braces(x: u8) -> &'static str { let close = '}'; let open = \"{\"; if x > 0 { open } else { \"end\" } }";

fn sha256(text: &str) -> String {
    kestrike_tools::python::hexdigest(text.as_bytes())
}

fn zeros() -> String {
    "0".repeat(64)
}

fn anchor_of(path: &str, quote: &str, digest: Option<&str>) -> Value {
    anchor_at(string(path), quote, digest)
}

fn anchor_at(path: Value, quote: &str, digest: Option<&str>) -> Value {
    let mut anchor = Object::new();
    anchor.insert("path", path);
    anchor.insert("quote", string(quote));
    if let Some(digest) = digest {
        anchor.insert("digest", string(digest));
    }
    Value::Object(anchor)
}

fn anchors(row: &mut Object) -> &mut Vec<Value> {
    match row.get_mut("anchors") {
        Some(Value::Array(anchors)) => anchors,
        _ => panic!("the row holds anchors"),
    }
}

fn append(tree: &Tree, name: &str, anchor: Value) -> String {
    let mut number = 0;
    tree.change_row(name, |rows, at| {
        let anchors = anchors(object(&mut rows[at]));
        anchors.push(anchor);
        number = anchors.len() - 1;
    });
    format!("{MODEL} action {name} anchor {number}")
}

pub(super) fn add_anchor(tree: &Tree, path: &str, quote: &str, digest: Option<&str>) -> String {
    append(tree, "CAbandon", anchor_of(path, quote, digest))
}

fn planted(label: &str, name: &str, quote: &str, digest: Option<&str>) -> (Tree, String) {
    let tree = Tree::new(label);
    tree.file(name);
    let at = add_anchor(&tree, PLANTED, quote, digest);
    (tree, at)
}

fn holds(tree: &Tree, expected: &[&str]) {
    assert_eq!(tree.check(), lines(expected));
}

#[test]
fn absent_quote() {
    let (tree, at) = planted("absent", "file-item", "fn braced(", None);
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn braced(' occurs 0 times in {PLANTED}"
        )],
    );
}

#[test]
fn repeated_quote() {
    let (tree, at) = planted("repeated", "file-repeated", "fn braces(", None);
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn braces(' occurs 2 times in {PLANTED}"
        )],
    );
}

/// `aa` stands at offsets 0 and 1 of `aaa`, and the refusal counts both places.
#[test]
fn self_overlapping_quote() {
    let (tree, at) = planted("overlapping", "file-overlapping", "aa", None);
    holds(
        &tree,
        &[&format!("{at}: the quote 'aa' occurs 2 times in {PLANTED}")],
    );
}

#[test]
fn quote_only_in_a_comment() {
    let (tree, at) = planted("comment", "file-comment", "fn only_here()", None);
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn only_here()' occurs 0 times in {PLANTED}"
        )],
    );
}

#[test]
fn quote_only_inside_a_literal() {
    let arm = sha256("fn fake(\" => { 1 }");
    let rows = [
        ("fn fake(", None),
        (" fn fake(", None),
        ("fn fake(", None),
        ("fn fake(", None),
        ("Q", None),
        ("fn fake(", Some(arm.as_str())),
    ];
    for (at, (quote, digest)) in rows.into_iter().enumerate() {
        let record = format!("file-literal-{at}");
        let (tree, label) = planted("literal", &record, quote, digest);
        let refusal = format!(
            "{label}: the quote {} occurs 0 times in {PLANTED}",
            Text::from(quote).repr()
        );
        assert_eq!(tree.check(), lines(&[&refusal]), "{record}");
    }
}

#[test]
fn literal_that_repeats_a_quote_is_no_second_place() {
    let digest = sha256("fn fake() -> u8 { 1 }");
    let (tree, _) = planted("repeats", "file-repeats", "fn fake(", Some(&digest));
    holds(&tree, &[]);
}

#[test]
fn lone_carriage_return_stays_inside_a_line_comment() {
    let (tree, at) = planted("carriage", "file-carriage", "fn only_here()", None);
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn only_here()' occurs 0 times in {PLANTED}"
        )],
    );
    let (tree, _) = planted("crlf", "file-crlf", "fn braces(", Some(&sha256(BRACES)));
    add_anchor(&tree, PLANTED, "let close = '}';\n    let open", None);
    holds(&tree, &[]);
}

#[test]
fn rust_handling_follows_the_cited_path() {
    let tree = Tree::new("cited");
    tree.file("file-link");
    symlink("item.inc", tree.path("crates/planted/link.rs")).expect("the link is made");
    let at = add_anchor(&tree, "crates/planted/link.rs", "fn only_here()", None);
    let digest = sha256("fn real(x: u8) -> u8 { x }");
    add_anchor(&tree, "crates/planted/link.rs", "fn real(", Some(&digest));
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn only_here()' occurs 0 times in crates/planted/link.rs"
        )],
    );
}

fn first_path(tree: &Tree, path: &str) {
    tree.change_row("CAbandon", |rows, at| {
        object(&mut anchors(object(&mut rows[at]))[0]).insert("path", string(path));
    });
}

fn anchor_target_directories(extension: &str, text: &str, quote: &str) {
    use std::os::unix::fs::DirBuilderExt;

    let tree = Tree::new("anchor-missing-component");
    let real = format!("real.{extension}");
    let cited = format!("docs/link.{extension}");
    fs::File::create_new(tree.path(&format!("docs/{real}")))
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    symlink(format!("missing/../{real}"), tree.path(&cited)).unwrap();
    let label = add_anchor(&tree, &cited, quote, None);
    assert_eq!(
        fs::read(tree.path(&cited)).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
    holds(
        &tree,
        &[&format!("{label}: {cited} is no file of the tree")],
    );
    fs::DirBuilder::new()
        .mode(0o700)
        .create(tree.path("docs/missing"))
        .unwrap();
    assert_eq!(fs::read(tree.path(&cited)).unwrap(), text.as_bytes());
    holds(&tree, &[]);
}

#[test]
fn a_rust_anchor_requires_every_directory_in_its_link_target() {
    anchor_target_directories("rs", "fn cited() {}\n", "fn cited()");
}

#[test]
fn a_text_anchor_requires_every_directory_in_its_link_target() {
    anchor_target_directories("txt", "cited text\n", "cited text");
}

#[test]
fn anchor_outside_the_tree() {
    for path in [
        "crates/link.rs",
        "crates/\u{0}.rs",
        "crates/absent.rs",
        "crates/loop.rs",
    ] {
        let tree = Tree::new("outside");
        let outside = tree.scratch.0.join("outside");
        fs::create_dir(&outside).expect("the outside directory is made");
        fs::write(outside.join("item.rs"), "fn braces() {}\n")
            .expect("the outside file is written");
        fs::create_dir(tree.path("crates")).expect("the crates directory is made");
        symlink(outside.join("item.rs"), tree.path("crates/link.rs")).expect("the link is made");
        symlink("loop2.rs", tree.path("crates/loop.rs")).expect("the loop is made");
        symlink("loop.rs", tree.path("crates/loop2.rs")).expect("the loop is made");
        first_path(&tree, path);
        let refusal = format!("{MODEL} action CAbandon anchor 0: {path} is no file of the tree");
        assert_eq!(tree.check(), lines(&[&refusal]), "{path:?}");
    }
}

fn shared(label: &str, record: &str) -> (Tree, String) {
    let tree = Tree::new(label);
    tree.file(record);
    let other = add_anchor(&tree, PLANTED, "fn braces(", None);
    let digest = sha256(BRACES);
    tree.change_row("CClose", |rows, at| {
        let row = object(&mut rows[at]);
        row.remove("abstraction");
        let held = vec![
            anchor_of(PLANTED, "fn braces(", None),
            anchor_of(PLANTED, "fn braces(", Some(&digest)),
        ];
        row.insert("anchors", Value::Array(held));
    });
    (tree, other)
}

#[test]
fn rows_that_share_a_quote_and_an_undigested_anchor_before_a_digested_one() {
    let (first, digested) = (
        format!("{MODEL} action CClose anchor 0"),
        format!("{MODEL} action CClose anchor 1"),
    );
    let (tree, _) = shared("shared", "file-item");
    holds(&tree, &[]);
    let (tree, _) = shared("shared-edited", "file-edited");
    let current = sha256(&BRACES.replace("x > 0", "x > 1"));
    holds(
        &tree,
        &[&format!(
            "{digested}: the item at {PLANTED} 'fn braces(' changed; read it and the row, then \
             record its current digest {current}"
        )],
    );
    let (tree, other) = shared("shared-renamed", "file-renamed");
    holds(
        &tree,
        &[
            &format!("{other}: the quote 'fn braces(' occurs 0 times in {PLANTED}"),
            &format!("{first}: the quote 'fn braces(' occurs 0 times in {PLANTED}"),
            &format!("{digested}: the quote 'fn braces(' occurs 0 times in {PLANTED}"),
        ],
    );
}

#[test]
fn anchor_path_spelling() {
    for path in [
        "../outside.rs",
        "/etc/hosts",
        "./crates/planted/item.rs",
        "crates//planted/item.rs",
        "crates/planted/item.rs/",
        "crates/planted/../planted/item.rs",
    ] {
        let tree = Tree::new("spelling");
        fs::create_dir_all(tree.path("crates/planted")).expect("the directory is made");
        fs::write(tree.path(PLANTED), "// fn only_here() {}\nfn other() {}\n")
            .expect("the file is written");
        let at = add_anchor(&tree, path, "fn only_here()", None);
        let refusal = format!(
            "{at}: {path} is no tree-relative path spelled without '.', '..' or empty parts"
        );
        assert_eq!(tree.check(), lines(&[&refusal]), "{path}");
    }
}

#[test]
fn digest_covers_the_item_with_braces_in_literals() {
    let (tree, _) = planted("braces", "file-item", "fn braces(", Some(&sha256(BRACES)));
    holds(&tree, &[]);
}

#[test]
fn digest_counts_bracket_depth() {
    let digest = sha256("fn arr(x: [u8; 4]) -> u8 { x[0] }");
    let (tree, _) = planted("bracket", "file-bracket", "fn arr(", Some(&digest));
    holds(&tree, &[]);
}

#[test]
fn digest_spans_written_by_hand() {
    let digest = sha256("fn ret(x: u8) -> [u8; 4] { [x; 4] }");
    let (tree, _) = planted("by-hand", "file-by-hand", "fn ret(", Some(&digest));
    let arm = sha256("R::Same { a, b } => { a + b }");
    add_anchor(&tree, PLANTED, "R::Same { a, b } =>", Some(&arm));
    holds(&tree, &[]);
}

#[test]
fn every_anchor_of_a_file_is_checked() {
    let (tree, _) = planted("every", "file-item", "fn braces(", Some(&sha256(BRACES)));
    let at = add_anchor(&tree, PLANTED, "fn other(", Some(&zeros()));
    let current = "fd02def4dcaf6360a053390f3c0f80035097bce97c45c230e4bc419bc21c2c38";
    assert_eq!(sha256("fn other() {}"), current);
    holds(
        &tree,
        &[&format!(
            "{at}: the item at {PLANTED} 'fn other(' changed; read it and the row, then record its \
             current digest {current}"
        )],
    );
}

#[test]
fn comment_whitespace_and_move_keep_the_digest() {
    for at in 0..3 {
        let record = format!("file-moved-{at}");
        let (tree, _) = planted("moved", &record, "fn braces(", Some(&sha256(BRACES)));
        assert_eq!(tree.check(), lines(&[]), "{record}");
    }
}

#[test]
fn edited_item_body_prints_the_current_digest() {
    let (tree, at) = planted("edited", "file-edited", "fn braces(", Some(&sha256(BRACES)));
    let current = sha256(&BRACES.replace("x > 0", "x > 1"));
    holds(
        &tree,
        &[&format!(
            "{at}: the item at {PLANTED} 'fn braces(' changed; read it and the row, then record \
             its current digest {current}"
        )],
    );
}

#[test]
fn digest_needs_an_item_body() {
    let rows = [
        (
            "fn decl(",
            "a ';' at bracket depth zero lies between the quote and the first '{'",
        ),
        (
            "A,",
            "a '}' at bracket depth zero lies between the quote and the first '{'",
        ),
        ("fn open(", "the braces after the quote never balance"),
        (
            "fn opened(x: u8) {",
            "the braces inside the quote do not balance",
        ),
        (
            "fn arr(",
            "the first '{' after the quote lies inside brackets",
        ),
        (
            "} else if c {",
            "the quote closes a brace or bracket it does not open",
        ),
        (
            "x) + (",
            "the quote closes a brace or bracket it does not open",
        ),
        (
            "fn k(x: u8) -> u8 { m(",
            "the braces inside the quote do not balance",
        ),
        ("fn first() {}", "the quote ends with a closed block"),
        (
            "Some(n) if",
            "the span closes inside a match pattern or guard, before its '=>'",
        ),
        (
            "Some(n) if n == S",
            "the expression continues after the span's closing brace",
        ),
        (
            "Some(_) =>",
            "the expression continues after the span's closing brace",
        ),
        (
            "Some(_) =>",
            "the expression continues after the span's closing brace",
        ),
        (
            "0 =>",
            "a second match arm lies between the quote and the first '{'",
        ),
        ("fn tail(", "no '{' follows the quote"),
        (
            "flagged",
            "a ')' after the quote closes a bracket the quote does not open",
        ),
    ];
    for (at, (quote, reason)) in rows.into_iter().enumerate() {
        let record = format!("file-body-{at}");
        let (tree, label) = planted("body", &record, quote, Some(&zeros()));
        let refusal = format!(
            "{label}: the quote {} carries a digest but has no item body: {reason}",
            Text::from(quote).repr()
        );
        assert_eq!(tree.check(), lines(&[&refusal]), "{record}");
    }
}

#[test]
fn digest_needs_a_rust_file() {
    let tree = Tree::new("no-rust");
    fs::write(tree.path("tla/Planted.txt"), "Fresh == {1}\n").expect("the file is written");
    let at = add_anchor(&tree, "tla/Planted.txt", "Fresh ==", Some(&zeros()));
    holds(
        &tree,
        &[&format!(
            "{at}: a digest needs a Rust item, and tla/Planted.txt is no Rust file"
        )],
    );
}

#[test]
fn a_quote_behind_a_literal_of_characters_of_several_bytes_keeps_its_place_and_its_digest() {
    let digest = sha256("fn target() -> &'static str { \"\u{fc}\" }");
    let (tree, _) = planted("several", "file-multibyte", "fn target(", Some(&digest));
    holds(&tree, &[]);
}

#[test]
fn a_second_anchor_on_one_path_reuses_the_first_read() {
    let (tree, _) = planted("reuse", "file-item", "fn braces(", None);
    add_anchor(&tree, PLANTED, "fn other(", None);
    assert_eq!(stopped_at(&tree, 11), (lines(&[]), 11));

    symlink("item.rs", tree.path("crates/planted/again.rs")).expect("the link is made");
    add_anchor(&tree, "crates/planted/again.rs", "fn other(", None);
    assert_eq!(stopped_at(&tree, 11), (Outcome::Stopped, 12));
    assert_eq!(stopped_at(&tree, 12), (lines(&[]), 12));
}

fn stopped_at(tree: &Tree, calls: usize) -> (Outcome, usize) {
    let mut asked = 0_usize;
    let outcome = tree.check_with(&mut || {
        asked += 1;
        asked > calls
    });
    (outcome, asked)
}

#[test]
fn the_probe_can_stop_at_every_checkpoint_through_the_first_rust_read() {
    let (tree, _) = planted("stop", "file-unclosed", "fn x(", None);
    for calls in 0..=10 {
        assert_eq!(
            stopped_at(&tree, calls),
            (Outcome::Stopped, calls + 1),
            "{calls}"
        );
    }
    assert!(matches!(stopped_at(&tree, 11), (Outcome::Ended(_), 11)));
    let (passing, _) = planted("stop-pass", "file-item", "fn braces(", None);
    assert_eq!(stopped_at(&passing, 11), (lines(&[]), 11));
}

/// For a path that does not end in `.rs`, the check reads the text itself and normalizes `\r\n`
/// and `\r` to `\n`. A `.rs` path keeps each lone `\r`.
#[test]
fn a_cited_file_that_is_no_rust_file_is_read_by_the_check() {
    let tree = Tree::new("text");
    fs::write(tree.path("docs/lines.txt"), "one\r\ntwo\rthree\n").expect("the file is written");
    add_anchor(&tree, "docs/lines.txt", "one\ntwo", None);
    add_anchor(&tree, "docs/lines.txt", "two\nthree", None);
    holds(&tree, &[]);
    let control = Tree::new("text-control");
    control.file("file-lines");
    add_anchor(&control, "docs/lines.rs", "one\ntwo", None);
    let at = add_anchor(&control, "docs/lines.rs", "two\nthree", None);
    holds(
        &control,
        &[&format!(
            "{at}: the quote 'two\\nthree' occurs 0 times in docs/lines.rs"
        )],
    );
}

#[test]
fn a_cited_file_that_is_no_utf8_ends_the_check_at_its_read() {
    let tree = Tree::new("no-utf8");
    fs::write(tree.path("docs/bad.txt"), b"\xff").expect("the file is written");
    let at = add_anchor(&tree, "docs/bad.txt", "one", None);
    assert_eq!(
        tree.check(),
        ended(&format!(
            "{at}: docs/bad.txt cannot be read: invalid utf-8 sequence of 1 bytes from index 0"
        ))
    );
}

/// The check rejects each FIFO while its write end remains closed.
#[test]
fn a_fifo_and_a_directory_are_no_file_of_the_tree() {
    for path in ["docs", "docs/dir.rs", "docs/pipe.rs", "docs/pipe.txt"] {
        let tree = Tree::new("fifo");
        fs::create_dir(tree.path("docs/dir.rs")).expect("the directory is made");
        for pipe in ["docs/pipe.txt", "docs/pipe.rs"] {
            let made = Command::new("/usr/bin/mkfifo")
                .args(["-m", "600"])
                .arg(tree.path(pipe))
                .stdin(Stdio::null())
                .output()
                .expect("/usr/bin/mkfifo starts");
            assert!(made.status.success(), "{made:?}");
        }
        let at = add_anchor(&tree, path, "one", None);
        let refusal = format!("{at}: {path} is no file of the tree");
        let (outcome, released) = within(&tree.path(path), || tree.check());
        assert!(
            !released,
            "{path}: the check returns with no writer opened on the FIFO, which {DEADLINE:?} allow"
        );
        assert_eq!(outcome, lines(&[&refusal]), "{path}");
    }
    let control = Tree::new("fifo-control");
    control.file("file-pipe");
    add_anchor(&control, "docs/pipe.rs", "one", None);
    holds(&control, &[]);
    let control = Tree::new("fifo-text-control");
    fs::write(control.path("docs/pipe.txt"), "one\n").expect("the file is written");
    add_anchor(&control, "docs/pipe.txt", "one", None);
    holds(&control, &[]);
}

#[test]
fn an_anchor_path_of_one_dot_passes_the_spelling_and_names_no_file() {
    let tree = Tree::new("dot");
    let at = add_anchor(&tree, ".", "one", None);
    holds(&tree, &[&format!("{at}: . is no file of the tree")]);
}

#[test]
fn an_unassigned_code_point_of_a_quote_stands_in_its_repr_as_itself() {
    let tree = Tree::new("unassigned");
    let at = add_anchor(&tree, "docs/anchors.txt", "CBegin \u{378}", None);
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'CBegin \u{378}' occurs 0 times in docs/anchors.txt"
        )],
    );
}

#[test]
fn a_text_file_linked_from_outside_the_tree_is_no_file_of_the_tree() {
    for outside in [true, false] {
        let tree = Tree::new("text-outside");
        let away = tree.scratch.0.join("outside");
        fs::create_dir(&away).expect("the outside directory is made");
        fs::write(away.join("item.txt"), "CBegin site\n").expect("the outside file is written");
        let target = if outside {
            away.join("item.txt")
        } else {
            tree.path("docs/anchors.txt")
        };
        symlink(target, tree.path("docs/link.txt")).expect("the link is made");
        let at = add_anchor(&tree, "docs/link.txt", "CBegin site", None);
        let refusal = format!("{at}: docs/link.txt is no file of the tree");
        let expected: &[&str] = if outside { &[&refusal] } else { &[] };
        holds(&tree, expected);
    }
}

/// Where the process opens the mode-000 file anyway, as a privileged one does, the anchor passes;
/// the control at mode 0600 passes everywhere.
#[test]
fn a_regular_file_that_cannot_be_opened_ends_the_check_at_its_read() {
    use std::os::unix::fs::PermissionsExt;
    for mode in [0o000, 0o600] {
        let tree = Tree::new("locked");
        let locked = tree.path("docs/locked.txt");
        fs::write(&locked, "one\n").expect("the file is written");
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).expect("the mode is set");
        let at = add_anchor(&tree, "docs/locked.txt", "one", None);
        let expected = if fs::File::open(&locked).is_ok() {
            lines(&[])
        } else {
            ended(&format!(
                "{at}: docs/locked.txt cannot be read: Permission denied (os error 13)"
            ))
        };
        assert!(mode == 0 || expected == lines(&[]), "the control opens");
        assert_eq!(tree.check(), expected, "{mode:o}");
    }
}

/// `else_x` and `else\u{e9}` are whole identifiers, so the span ends at the brace ahead of them.
#[test]
fn a_brace_followed_by_a_word_that_starts_with_else_closes_the_span() {
    for record in ["file-else-word", "file-else-letter"] {
        let digest = sha256("fn v() { 1 }");
        let (tree, _) = planted("else-word", record, "fn v(", Some(&digest));
        assert_eq!(tree.check(), lines(&[]), "{record}");
    }
}

#[test]
fn white_space_beyond_ascii_collapses_to_one_space_in_the_digest() {
    let digest = sha256("fn w() -> u8 { 1 + 2 }");
    let (tree, _) = planted("spaces", "file-spaces", "fn w(", Some(&digest));
    holds(&tree, &[]);
}

/// The quote starts inside a literal, where the masked span is blank, and ends in code behind it, so
/// its one place counts.
#[test]
fn a_place_whose_masked_span_starts_blank_counts() {
    let (tree, _) = planted("blank-start", "file-literal-0", "fake(\");", None);
    holds(&tree, &[]);
}

/// `cite` appends to the row `CAbandon` an anchor on the path `pieces[0]`, the code point `code`,
/// `pieces[1]`, and returns the no-file refusal of that anchor.
fn cite(tree: &Tree, pieces: &[&str], code: u32, quote: &str) -> Text {
    let path = super::support::text(pieces, code);
    let anchor = anchor_at(Value::String(path.clone()), quote, None);
    let at = append(tree, "CAbandon", anchor);
    let label = Text::from(format!("{at}: ").as_str());
    Text::join("", [&label, &path, &Text::from(" is no file of the tree")])
}

#[test]
fn a_cited_path_with_a_lone_high_surrogate_is_no_file_of_the_tree() {
    let tree = Tree::new("high");
    fs::create_dir(tree.path("crates")).expect("the crates directory is made");
    let lossy = std::ffi::OsStr::from_bytes(b"crates/\xed\xa0\x80.rs");
    fs::write(tree.root.join(lossy), "one\n").expect("the file of three bytes is written");
    let refusal = cite(&tree, &["crates/", ".rs"], 0xd800, "one");
    assert_eq!(tree.check(), Outcome::Refused(vec![refusal]));
}

#[test]
fn a_missing_text_file_and_a_dangling_link_are_no_file_of_the_tree() {
    for path in ["docs/absent.txt", "docs/dangling.txt"] {
        let tree = Tree::new("absent-text");
        symlink("absent.txt", tree.path("docs/dangling.txt")).expect("the link is made");
        let at = add_anchor(&tree, path, "one", None);
        holds(&tree, &[&format!("{at}: {path} is no file of the tree")]);
    }
}

/// A metadata lookup below a regular file fails with `ENOTDIR`. A 256-byte stem followed by `.txt`
/// or `.rs` makes the filename 260 or 259 bytes, respectively, and the lookup fails with
/// `ENAMETOOLONG`.
#[test]
fn a_cited_name_whose_status_fails_is_no_file_of_the_tree() {
    let long = "a".repeat(256);
    let rows = [
        ("docs/anchors.txt/below.txt".to_owned(), libc::ENOTDIR),
        ("docs/anchors.txt/below.rs".to_owned(), libc::ENOTDIR),
        (format!("docs/{long}.txt"), libc::ENAMETOOLONG),
        (format!("docs/{long}.rs"), libc::ENAMETOOLONG),
    ];
    for (path, errno) in rows {
        let tree = Tree::new("status");
        let status = fs::metadata(tree.path(&path)).expect_err("the status fails");
        assert_eq!(status.raw_os_error(), Some(errno), "{path}");
        let at = add_anchor(&tree, &path, "one", None);
        holds(&tree, &[&format!("{at}: {path} is no file of the tree")]);
    }
}

#[test]
fn an_absent_quote_on_a_text_file_with_a_digest_gives_the_count_line() {
    let tree = Tree::new("count-first");
    fs::write(tree.path("tla/Planted.txt"), "Fresh == {1}\n").expect("the file is written");
    let at = add_anchor(&tree, "tla/Planted.txt", "Stale ==", Some(&zeros()));
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'Stale ==' occurs 0 times in tla/Planted.txt"
        )],
    );
}

#[test]
fn a_text_citation_of_a_rust_file_is_read_by_the_check() {
    let tree = Tree::new("inc-link");
    fs::create_dir_all(tree.path("crates/planted")).expect("the directory is made");
    fs::write(tree.path(PLANTED), "// only here\n").expect("the file is written");
    symlink("item.rs", tree.path("crates/planted/link.inc")).expect("the link is made");
    add_anchor(&tree, "crates/planted/link.inc", "only here", None);
    let at = add_anchor(
        &tree,
        "crates/planted/link.inc",
        "only here",
        Some(&zeros()),
    );
    holds(
        &tree,
        &[&format!(
            "{at}: a digest needs a Rust item, and crates/planted/link.inc is no Rust file"
        )],
    );
}

/// `docs/item.rs` and `crates/planted/item.rs` share a basename, and `crates/planted/again.rs` links
/// to `crates/planted/item.rs`. Each citation counts its quotes in its own source.
#[test]
fn each_citation_uses_its_own_source() {
    let tree = Tree::new("own-source");
    for record in ["file-item", "file-pipe", "file-same-name"] {
        tree.file(record);
    }
    symlink("item.rs", tree.path("crates/planted/again.rs")).expect("the link is made");
    let again = "crates/planted/again.rs";
    add_anchor(&tree, PLANTED, "fn braces(", None);
    add_anchor(&tree, "docs/pipe.rs", "one", None);
    add_anchor(&tree, "docs/item.rs", "two", None);
    add_anchor(&tree, again, "fn other(", None);
    let item = add_anchor(&tree, PLANTED, "two", None);
    let same_name = add_anchor(&tree, "docs/item.rs", "fn braces(", None);
    let pipe = add_anchor(&tree, "docs/pipe.rs", "two", None);
    let link = add_anchor(&tree, again, "one", None);
    holds(
        &tree,
        &[
            &format!("{item}: the quote 'two' occurs 0 times in {PLANTED}"),
            &format!("{same_name}: the quote 'fn braces(' occurs 0 times in docs/item.rs"),
            &format!("{pipe}: the quote 'two' occurs 0 times in docs/pipe.rs"),
            &format!("{link}: the quote 'one' occurs 0 times in {again}"),
        ],
    );
}

#[test]
fn an_ending_anchor_drops_earlier_refusals_and_stops_before_the_next_anchor() {
    for ends in [true, false] {
        let tree = Tree::new("ending");
        tree.file(if ends { "file-unclosed" } else { "file-item" });
        let first = add_anchor(&tree, "docs/anchors.txt", "absent site", None);
        let middle = add_anchor(&tree, PLANTED, "fn braces(", None);
        tree.file("file-pipe");
        add_anchor(&tree, "docs/pipe.rs", "one", None);
        let last = add_anchor(&tree, "docs/absent.rs", "one", None);
        let refused =
            format!("{first}: the quote 'absent site' occurs 0 times in docs/anchors.txt");
        if ends {
            let line = format!(
                "{middle}: {PLANTED} cannot be read: {PLANTED}:2 opens a block comment that never closes"
            );
            assert_eq!(stopped_at(&tree, usize::MAX), (ended(&line), 11));
        } else {
            assert_eq!(
                stopped_at(&tree, usize::MAX),
                (
                    lines(&[
                        &refused,
                        &format!("{last}: docs/absent.rs is no file of the tree")
                    ]),
                    12
                ),
            );
        }
    }
}

/// `copied` returns a `Tree` containing the Rust source file `docs/pipe.rs` and invalid UTF-8 in
/// `docs/bad.txt`. `copied` applies `change` to a copy of the `CBegin` row and appends the copy to
/// the registry.
fn copied(label: &str, change: impl FnOnce(&mut Object)) -> Tree {
    let tree = Tree::new(label);
    fs::write(tree.path("docs/pipe.rs"), "one\n").expect("the file is written");
    fs::write(tree.path("docs/bad.txt"), b"\xff").expect("the file is written");
    tree.change_row("CBegin", |rows, at| {
        let mut row = rows[at].clone();
        change(object(&mut row));
        rows.push(row);
    });
    tree
}

fn unread() -> Value {
    Value::Array(vec![
        anchor_of("docs/pipe.rs", "one", None),
        anchor_of("docs/bad.txt", "one", None),
    ])
}

fn absent(row: &mut Object) {
    anchors(row).push(anchor_of("docs/anchors.txt", "absent site", None));
}

/// A row with both an anchor and an abstraction, a row of an unknown name and a second row of one
/// name each take their row rule's line and the line of their absent quote. A row of a kind the
/// model does not enroll and a row for an unenrolled model take their one line, and their anchors
/// stay unread. On a row of an unknown name, the invalid UTF-8 ends the check.
#[test]
fn a_row_refused_by_a_row_rule_checks_its_anchors_and_an_unenrolled_row_checks_none() {
    let tree = Tree::new("row-rules");
    tree.change_row("CBegin", |rows, at| {
        object(&mut rows[at]).insert("abstraction", string("no code site"));
    });
    let at = append(
        &tree,
        "CBegin",
        anchor_of("docs/anchors.txt", "absent site", None),
    );
    holds(
        &tree,
        &[
            &format!(
                "{MODEL} action CBegin: the row holds both of an anchor and an abstraction text"
            ),
            &format!("{at}: the quote 'absent site' occurs 0 times in docs/anchors.txt"),
        ],
    );
    let tree = copied("row-unknown", |row| {
        row.insert("name", string("Bogus"));
        absent(row);
    });
    holds(
        &tree,
        &[
            &format!("{MODEL} action Bogus: the row names no action of {MODEL}"),
            &format!(
                "{MODEL} action Bogus anchor 1: the quote 'absent site' occurs 0 times in \
                 docs/anchors.txt"
            ),
        ],
    );
    let tree = copied("row-second", absent);
    holds(
        &tree,
        &[
            &format!("{MODEL} action CBegin: two rows name this action"),
            &format!(
                "{MODEL} action CBegin anchor 1: the quote 'absent site' occurs 0 times in \
                 docs/anchors.txt"
            ),
        ],
    );
    let tree = copied("row-kind", |row| {
        row.insert("kind", string("no-such-kind"));
        row.insert("anchors", unread());
    });
    holds(
        &tree,
        &[&format!(
            "{MODEL} no-such-kind CBegin: {MODEL} does not enroll no-such-kind rows"
        )],
    );
    let tree = copied("row-unenrolled", |row| {
        row.insert("model", string("tla/NotEnrolled.tla"));
        row.insert("anchors", unread());
    });
    holds(
        &tree,
        &["tla/NotEnrolled.tla action CBegin: the row's model is not enrolled"],
    );
    let control = copied("row-read", |row| {
        row.insert("name", string("Bogus"));
        row.insert("anchors", unread());
    });
    assert_eq!(
        control.check(),
        ended(&format!(
            "{MODEL} action Bogus anchor 1: docs/bad.txt cannot be read: invalid utf-8 sequence of \
             1 bytes from index 0"
        ))
    );
}

#[test]
fn line_feeds_in_a_literal_ahead_of_a_dot_and_behind_a_block_read_as_white_space() {
    let (tree, inside) = planted("newlines", "file-newlines", "x\ny", None);
    let behind = add_anchor(&tree, PLANTED, "let a = S", Some(&zeros()));
    holds(
        &tree,
        &[
            &format!("{inside}: the quote 'x\\ny' occurs 0 times in {PLANTED}"),
            &format!(
                "{behind}: the quote 'let a = S' carries a digest but has no item body: the \
                 expression continues after the span's closing brace"
            ),
        ],
    );
    let (tree, at) = planted("closed", "file-body-8", "fn first() {}\n", Some(&zeros()));
    holds(
        &tree,
        &[&format!(
            "{at}: the quote 'fn first() {{}}\\n' carries a digest but has no item body: the quote \
             ends with a closed block"
        )],
    );
}

#[test]
fn a_bracket_and_an_arrow_inside_literals_ahead_of_the_first_brace_read_in_the_mask() {
    let arm = "b92a3d087d00a5af086f0fcd4fd937bed1a316845fc2726a67d6433e98620e8b";
    let (tree, _) = planted(
        "arm-literal",
        "file-arm-literal",
        "\"=>\" | \"x\" =>",
        Some(arm),
    );
    holds(&tree, &[]);
    let bracket = "fba888b3b3402ef78db986d0893f0eaa381db8dc1847c75323ef44f3a47036a8";
    let (tree, _) = planted(
        "bracket-literal",
        "file-bracket-literal",
        "fn m(",
        Some(bracket),
    );
    holds(&tree, &[]);
}

/// The quotes hold a `]`, a `{` and a `}` inside literals. The mask blanks each of them, so each
/// quote's brackets and braces balance in the mask. The last quote leaves the parameter list open;
/// the check still digests the full item. The last quote ends between the two brace literals, so
/// its braces balance in the mask alone.
#[test]
fn a_digested_quote_that_holds_a_bracket_or_a_brace_inside_a_literal_balances_in_the_mask() {
    let bracket = "fba888b3b3402ef78db986d0893f0eaa381db8dc1847c75323ef44f3a47036a8";
    let (tree, _) = planted(
        "quote-bracket",
        "file-bracket-literal",
        "fn m(a: [u8; \"]\".len()])",
        Some(bracket),
    );
    holds(&tree, &[]);
    let brace = "ac19b67af6edb467306f0f7e88e36fe003cf74edaf3f089b7c7870f3e1525b05";
    let item = "fn p(a: [u8; \"{\".len()], b: [u8; '}' as usize]) -> u8 { 1 }";
    assert_eq!(sha256(item), brace);
    let (tree, _) = planted(
        "quote-brace",
        "file-brace-literal",
        "fn p(a: [u8; \"{\".len()], b: [u8; '}' as usize])",
        Some(brace),
    );
    add_anchor(&tree, PLANTED, "fn p(a: [u8; \"{\".len()]", Some(brace));
    holds(&tree, &[]);
}

/// The first `{` behind the quote opens a const generic argument, so the span ends at that
/// argument's `}` and the function's body lies outside the digest.
#[test]
fn a_brace_of_a_const_generic_argument_ahead_of_the_body_closes_the_span() {
    let digest = "fea4fcccd0add67bb52db601180530ad1d69db09ca3a52f374958f753dc80233";
    assert_eq!(sha256("fn c() -> Buf<{ 4 }"), digest);
    let (tree, _) = planted("const-generic", "file-const-generic", "fn c(", Some(digest));
    holds(&tree, &[]);
}

/// The registry spells the byte `0xff` of a file name as U+DCFF. The check reads the text file of
/// that name and accepts the Rust citation by its filesystem bytes.
#[test]
fn a_cited_name_that_is_no_utf8_names_the_file_of_its_bytes() {
    for stands in [true, false] {
        let tree = Tree::new("bytes-text");
        if stands {
            let name = std::ffi::OsStr::from_bytes(b"docs/\xff.txt");
            fs::write(tree.root.join(name), "one\n").expect("the file is written");
        }
        let refusal = cite(&tree, &["docs/", ".txt"], 0xdcff, "one");
        let refusals = if stands { Vec::new() } else { vec![refusal] };
        assert_eq!(tree.check(), Outcome::Refused(refusals), "{stands}");
    }
    let tree = Tree::new("bytes-rust");
    tree.file("file-bytes-name");
    cite(&tree, &["crates/planted/", ".rs"], 0xdcff, "fn bytes(");
    holds(&tree, &[]);
}

#[test]
fn an_unclosed_comment_names_the_citation_as_written() {
    let tree = Tree::new("unclosed-spelling");
    fs::write(tree.path("docs/é.rs"), "fn x() {}\n/* open\n").expect("the source is written");
    let mut points: Vec<u32> = "docs/".chars().map(u32::from).collect();
    points.extend([0xdcc3, 0xdca9]);
    points.extend(".rs".chars().map(u32::from));
    let path = Text::from_code_points(points).expect("the registry path is a text");
    let label = append(
        &tree,
        "CAbandon",
        anchor_at(Value::String(path), "fn x(", None),
    );
    let Outcome::Ended(line) = tree.check() else {
        panic!("the block comment ends the check");
    };
    assert_eq!(
        line.to_string(),
        format!(
            "{label}: docs/\\udcc3\\udca9.rs cannot be read: docs/\\udcc3\\udca9.rs:2 opens a block comment that never closes"
        )
    );
}

#[test]
fn a_quote_of_characters_of_several_bytes_counts_once_and_keeps_its_digest() {
    let digest = "5b53c5f77388cbb52865f1e96551060cb333002a8596429ee9def4b666561ae8";
    let (tree, _) = planted("wide", "file-wide-quote", "\u{e9}t\u{e9}", None);
    add_anchor(&tree, PLANTED, "fn \u{e9}t\u{e9}(", Some(digest));
    holds(&tree, &[]);
}

#[test]
fn white_space_inside_a_literal_collapses_in_the_digest() {
    let digest = "497f0b8da43866b12875d2a9fd98d0e745aeef68230d26e9852ae58b76930feb";
    let (tree, _) = planted(
        "literal-spaces",
        "file-literal-spaces",
        "fn t(",
        Some(digest),
    );
    holds(&tree, &[]);
}

#[test]
fn a_quote_that_starts_with_white_space_keeps_one_space_in_the_digest() {
    let digest = "24c949363b5c213ea74443399e38f3b1242dd1f946195feceb12b7236a40ecff";
    let (tree, _) = planted("leading", "file-item", "\nfn other(", Some(digest));
    holds(&tree, &[]);
}

/// `docs/loop` links to itself, so path resolution stops at `docs/loop`. A cited link whose
/// target passes through `docs/loop` is no file of the tree, whether the rest of the target names a
/// link out of the tree, a file of the tree, or that file by its absolute path. A link that names
/// `docs/in.txt` directly passes. The check refuses a direct citation of `docs/out.txt`. Under the
/// name `docs/via.rs`, the check rejects the link through `docs/loop` at path resolution.
#[test]
fn a_link_behind_a_looping_link_is_no_file_of_the_tree() {
    let rows = [
        ("loop/../out.txt", "docs/via.txt", false),
        ("loop/../out.txt", "docs/out.txt", false),
        ("loop/../in.txt", "docs/via.txt", false),
        ("loop/../in.txt", "docs/via.rs", false),
        ("loop//", "docs/via.txt", false),
        ("in.txt", "docs/via.txt", true),
        ("", "docs/via.txt", true),
    ];
    for (via, cited, passes) in rows {
        let tree = Tree::new("behind-loop");
        let away = tree.scratch.0.join("outside");
        fs::create_dir(&away).expect("the outside directory is made");
        fs::write(away.join("item.txt"), "outside site\n").expect("the outside file is written");
        symlink("loop", tree.path("docs/loop")).expect("the loop is made");
        symlink(away.join("item.txt"), tree.path("docs/out.txt")).expect("the link is made");
        fs::write(tree.path("docs/in.txt"), "outside site\n").expect("the file is written");
        let mut target = std::ffi::OsString::from(via);
        if via.is_empty() || via.ends_with('/') {
            target.push(tree.path("docs/in.txt"));
        }
        for link in ["docs/via.txt", "docs/via.rs"] {
            symlink(&target, tree.path(link)).expect("the link is made");
        }
        let at = add_anchor(&tree, cited, "outside site", None);
        let refusal = format!("{at}: {cited} is no file of the tree");
        let expected: &[&str] = if passes { &[] } else { &[&refusal] };
        assert_eq!(tree.check(), lines(expected), "{via:?} {cited}");
    }
}
