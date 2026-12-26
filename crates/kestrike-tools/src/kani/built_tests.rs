use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::{Built, LISTED, batch_record, is_batch_record};
use crate::genmc::refusal::{Code, Error};
use crate::kani::evidence::Evidence;
use crate::paths::tests::Scratch;

fn read(bytes: &[u8]) -> Result<Option<Built>, Error> {
    let scratch = Scratch::new("kani-built");
    fs::write(scratch.0.join(LISTED), bytes).expect("the record is written");
    Built::read(&Evidence::new(&scratch.0), LISTED)
}

fn record(text: &str) -> Built {
    read(text.as_bytes())
        .expect("the record reads")
        .expect("the record stands")
}

#[track_caller]
fn refused<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(Error::Refusal(refusal)) if refusal.code() == Code::ToolFailure => {
            refusal.reason().to_owned()
        }
        other => panic!("a tool failure, not {other:?}"),
    }
}

#[test]
fn a_rule_gives_its_paths_in_order_and_reads_only_a_backslash_and_a_space_as_a_space() {
    let built = record("/t/lib\\ a.rlib: /w/b.rs /w/c\\ d.rs /w/e\\f.rs /w/g\\\\ h\n");
    assert_eq!(
        built.paths(),
        ["/w/b.rs", "/w/c d.rs", "/w/e\\f.rs", "/w/g\\ h"]
    );
}

#[test]
fn an_absent_entry_is_no_record_and_each_entry_of_another_type_refuses() {
    let scratch = Scratch::new("kani-built");
    let evidence = Evidence::new(&scratch.0);
    assert_eq!(
        Built::read(&evidence, LISTED).expect("an absent entry"),
        None
    );
    fs::create_dir(scratch.0.join(LISTED)).expect("a directory takes the name");
    assert_eq!(
        refused(Built::read(&Evidence::new(&scratch.0), LISTED)),
        "kani-list.d is no regular file"
    );
    let linked = Scratch::new("kani-built");
    fs::write(linked.0.join("kept"), "/l: /a\n").expect("the target is written");
    symlink("kept", linked.0.join(LISTED)).expect("a link takes the name");
    assert_eq!(
        refused(Built::read(&Evidence::new(&linked.0), LISTED)),
        "kani-list.d is a symbolic link in the evidence directory"
    );
    let taken = Scratch::new("kani-built");
    fs::write(taken.0.join(LISTED), "/l: /a\n").expect("the record is written");
    let evidence = Evidence::new(&taken.0);
    evidence
        .take(std::ffi::OsStr::new(LISTED))
        .expect("the bytes are taken");
    assert_eq!(
        refused(Built::read(&evidence, LISTED)),
        "kani-list.d was taken"
    );
}

#[test]
fn each_text_of_another_form_refuses_by_the_part_of_the_rule_it_breaks() {
    let line = "is no one rule that ends in a line feed: Cargo writes `<library>: <path> ...` on \
                one line";
    let absolute = "which is not absolute: Cargo writes absolute paths unless its configuration \
                    sets a base directory for them";
    let cases: [(&[u8], String); 13] = [
        (b"", line.to_owned()),
        (b"\n", line.to_owned()),
        (b"/l: /a", line.to_owned()),
        (b"/l: /a\n/l: /b\n", line.to_owned()),
        (b"/l: /a\n\n", line.to_owned()),
        (
            b"/l /a\n",
            "opens with '/l', where Cargo writes the library's path and a colon".to_owned(),
        ),
        (
            b": /a\n",
            "opens with ':', where Cargo writes the library's path and a colon".to_owned(),
        ),
        (
            b"/l:  /a\n",
            "holds an empty name: Cargo parts its paths by one space".to_owned(),
        ),
        (
            b"/l: /a \n",
            "holds an empty name: Cargo parts its paths by one space".to_owned(),
        ),
        (b"/l:\n", "names no file".to_owned()),
        (b"/l: a/b.rs\n", format!("names 'a/b.rs', {absolute}")),
        (
            b"/l: /a\0b\n",
            "names '/a\\x00b', which holds a NUL".to_owned(),
        ),
        (b"/l: /a /b /a\n", "names '/a' twice".to_owned()),
    ];
    for (bytes, words) in cases {
        assert_eq!(refused(read(bytes)), format!("kani-list.d {words}"));
    }
    assert_eq!(
        refused(read(b"/l: /\xff\n")),
        "kani-list.d is not UTF-8: 'utf-8' codec can't decode byte 0xff in position 5: invalid \
         start byte"
    );
}

const ROOT: &str = "/w/top/crates/kestrike/src/lib.rs";

fn below(paths: &[&str], top: &Path) -> Result<Vec<String>, Error> {
    record(&format!("/t/l.rlib: {}\n", paths.join(" "))).below(top)
}

/// The judge requires `crates/spdk-sys` to exist before it can resolve the first path's `..` step.
#[test]
fn the_paths_below_the_top_come_back_folded_sorted_and_once_and_the_others_stay_out() {
    let scratch = Scratch::new("kani-built");
    std::fs::create_dir_all(scratch.0.join("crates/spdk-sys")).expect("the directory is made");
    let named = [
        "/w/top/crates/spdk-sys/../kestrike-tools/src/x.rs",
        "/usr/local/lib/libspdk_log.a",
        ROOT,
        "/w/top/crates/./kestrike/src/lib.rs",
        "/w/topmost/crates/kestrike/src/a.rs",
        "/w/top/crates/kestrike/src/a.rs",
        "/w/top/crates/spdk-sys/native",
    ];
    assert_eq!(
        below(&named, &scratch.0).expect("the record places"),
        [
            "crates/kestrike-tools/src/x.rs",
            "crates/kestrike/src/a.rs",
            "crates/kestrike/src/lib.rs",
            "crates/spdk-sys/native",
        ]
    );
}

#[test]
fn a_record_that_states_no_one_top_refuses() {
    let scratch = Scratch::new("kani-built");
    assert_eq!(
        refused(below(&["/w/top/crates/kestrike/src/a.rs"], &scratch.0)),
        "kani-list.d names no crates/kestrike/src/lib.rs, the root of the library the lane builds"
    );
    assert_eq!(
        refused(below(&[ROOT, "/v/crates/kestrike/src/lib.rs"], &scratch.0)),
        "kani-list.d names 2 files crates/kestrike/src/lib.rs, so it does not state the \
         checkout's top"
    );
    assert_eq!(
        refused(below(&[ROOT, "/w/../../x.rs"], &scratch.0)),
        "kani-list.d names '/w/../../x.rs', which climbs above the root"
    );
}

/// Lexical folding reduces `crates/spdk-sys/..` to `crates`; the kernel follows the symlink to
/// `elsewhere/deep` and resolves `..` to `elsewhere`.
#[test]
fn a_step_behind_a_link_or_from_outside_the_top_refuses_by_the_path() {
    let scratch = Scratch::new("kani-built");
    fs::create_dir_all(scratch.0.join("elsewhere/deep")).expect("the target is made");
    fs::create_dir(scratch.0.join("crates")).expect("the directory is made");
    symlink("../elsewhere/deep", scratch.0.join("crates/spdk-sys")).expect("the link is made");
    let stepped = "/w/top/crates/spdk-sys/../kestrike-tools/src/x.rs";
    assert_eq!(
        refused(below(&[ROOT, stepped], &scratch.0)),
        format!(
            "kani-list.d names '{stepped}', which passes through the symbolic link \
             crates/spdk-sys, so the judge cannot place the file"
        )
    );
    let plain = "/w/top/crates/spdk-sys/src/lib.rs";
    assert_eq!(
        below(&[ROOT, plain], &scratch.0).expect("a path with no step places by its name"),
        ["crates/kestrike/src/lib.rs", "crates/spdk-sys/src/lib.rs"]
    );
    let entered = "/w/other/../top/crates/kestrike/src/a.rs";
    assert_eq!(
        refused(below(&[ROOT, entered], &scratch.0)),
        format!(
            "kani-list.d names '{entered}', which reaches the checkout through a step outside \
             it, so the judge cannot place the file"
        )
    );
}

#[test]
fn a_batch_record_is_named_by_its_batch_stem_and_the_listing_record_is_none() {
    assert_eq!(batch_record("kani-12"), "kani-12.d");
    for name in ["kani.d", "kani-1.d", "kani-12.d"] {
        assert!(is_batch_record(name), "{name}");
    }
    for name in [
        LISTED,
        "kani-.d",
        "kani-1.txt",
        "kani-1x.d",
        "kani.d ",
        "x-kani.d",
    ] {
        assert!(!is_batch_record(name), "{name}");
    }
}

#[test]
fn a_path_written_below_the_top_that_steps_above_it_refuses_whether_it_returns_or_not() {
    let scratch = Scratch::new("kani-built");
    for stepped in [
        "/w/top/../top/crates/kestrike/src/a.rs",
        "/w/top/crates/../../top/x.rs",
        "/w/top/crates/../../other/x.rs",
        "/w/top/..",
    ] {
        assert_eq!(
            refused(below(&[ROOT, stepped], &scratch.0)),
            format!(
                "kani-list.d names '{stepped}', which steps above the checkout's top from below \
                 it, so the judge cannot place the file"
            )
        );
    }
    let kept = [
        ROOT,
        "/w/other/x.rs",
        "/w/top/crates/./kestrike/../spdk-sys/y.rs",
    ];
    let plain = "kani-list.d names '/w/top/crates/./kestrike/../spdk-sys/y.rs', which steps up \
                 from crates/kestrike, no directory of the checkout, so the judge cannot place \
                 the file";
    assert_eq!(refused(below(&kept, &scratch.0)), plain, "a missing name");
    std::fs::create_dir(scratch.0.join("crates")).expect("the directory is made");
    std::fs::write(scratch.0.join("crates/kestrike"), b"").expect("the file is written");
    assert_eq!(refused(below(&kept, &scratch.0)), plain, "a regular file");
    std::fs::remove_file(scratch.0.join("crates/kestrike")).expect("the file is removed");
    std::fs::create_dir(scratch.0.join("crates/kestrike")).expect("the directory is made");
    assert_eq!(
        below(&kept, &scratch.0).expect("the steps stay below the top"),
        ["crates/kestrike/src/lib.rs", "crates/spdk-sys/y.rs"]
    );
}

#[test]
fn a_backslash_a_space_and_a_slash_in_a_row_refuse_as_two_readings() {
    let words = "holds a backslash, a space and a slash in a row, which one name with a space \
                 and two names both spell";
    for text in [
        "/l: /outside/a\\ /w/top/crates/kestrike/src/lib.rs\n",
        "/l: /w/c\\ /d.rs\n",
    ] {
        assert_eq!(
            refused(read(text.as_bytes())),
            format!("kani-list.d {words}")
        );
    }
    assert_eq!(
        record("/l: /w/c\\ d.rs /w/g\\\\ h\n").paths(),
        ["/w/c d.rs", "/w/g\\ h"]
    );
}

#[test]
fn a_record_above_sixteen_mebibytes_refuses_by_its_size() {
    let mut text = String::from("/l:");
    let name = "x".repeat(1 << 16);
    while text.len() <= 16 << 20 {
        text.push_str(" /a/");
        text.push_str(&name);
    }
    text.push('\n');
    assert_eq!(
        refused(read(text.as_bytes())),
        "kani-list.d is larger than 16777216 bytes"
    );
}
