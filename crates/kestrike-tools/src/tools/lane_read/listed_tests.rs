use std::ffi::OsString;
use std::fs::File;
use std::io::Write;

use super::differing;
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;
use crate::tools::lane_read::answer;

const WHOLE: &str =
    "a v1 [x]\nb v2 (/checkout/b) [y,z]\n\nb v2 (/checkout/b) [y,z] (*)\nc v3 (proc-macro) []\n";

const WAITING: &str = "    Blocking waiting for file lock on package cache\n";

fn no_package() -> Stop {
    Stop::exit(1, "").after("the listing names no package\n".to_owned())
}

#[test]
fn a_part_whose_package_lines_the_whole_holds_gives_an_empty_line() {
    for part in [
        "b v2 (/checkout/b) [y,z] (*)\n\na v1 [x]\na v1 [x]\nc v3 (proc-macro) []\n",
        &format!("{WAITING}a v1 [x]\n"),
        "a v1 [x]",
    ] {
        assert_eq!(differing(WHOLE, part), Ok("\n".to_owned()), "{part:?}");
    }
}

/// Features, version, and parenthesized notes distinguish package lines.
#[test]
fn each_package_line_the_whole_lacks_is_named_once_in_the_part_s_order() {
    let rows = [
        (
            "a v1 [x]\nb v2 (/checkout/b) [y]\nb v2 (/checkout/b) [y] (*)\nc v3 []\n",
            "b v2 (/checkout/b) [y]; c v3 []\n",
        ),
        ("a v1 [x,w]\n", "a v1 [x,w]\n"),
        ("a v2 [x]\n", "a v2 [x]\n"),
        ("b v2 [y,z]\n", "b v2 [y,z]\n"),
        (
            "c v3 (proc-macro) (/checkout/c) []\n",
            "c v3 (proc-macro) (/checkout/c) []\n",
        ),
    ];
    for (part, named) in rows {
        assert_eq!(differing(WHOLE, part), Ok(named.to_owned()), "{part:?}");
    }
    assert_eq!(
        differing("", "a v1 [x]\nb v2 [y]\n"),
        Ok("a v1 [x]; b v2 [y]\n".to_owned())
    );
}

/// With zero package lines every whole would hold the part, so `differing` returns exit 1.
#[test]
fn a_part_with_no_package_line_is_refused() {
    for part in ["", "\n", WAITING, &format!("\n{WAITING}\n")] {
        assert_eq!(differing(WHOLE, part), Err(no_package()), "{part:?}");
    }
}

#[test]
fn a_line_of_another_form_is_no_package_line() {
    for line in [
        "a 1 [x]",
        "a v [x]",
        "a v1",
        "a v1 x",
        "a v1 [x] more",
        "a v1 (note [x]",
        "a v1 (no)te) [x]",
        "a v1 [x]]",
        " a v1 [x]",
        "a  v1 [x]",
        "[build-dependencies]",
    ] {
        assert_eq!(
            differing(WHOLE, &format!("{line}\n")),
            Err(no_package()),
            "{line:?}"
        );
        let beside = format!("a v1 [x]\n{line}\n");
        assert_eq!(differing(WHOLE, &beside), Ok("\n".to_owned()), "{line:?}");
    }
}

#[test]
fn the_word_compares_two_files_and_refuses_one_it_cannot_read_as_either_operand() {
    let scratch = Scratch::new("other-features");
    let file = |name: &str, text: &str| {
        let path = scratch.0.join(name);
        File::create_new(&path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        path.into_os_string()
    };
    let whole = file("whole", WHOLE);
    let same = file("same", "a v1 [x]\n");
    let other = file("other", "a v1 []\n");
    let absent = scratch.0.join("absent").into_os_string();
    let word = |whole: &OsString, part: &OsString| {
        let args = [
            OsString::from("other-features"),
            whole.clone(),
            part.clone(),
        ];
        answer(&args, "absent.json".as_ref())
    };
    assert_eq!(word(&whole, &same), Ok("\n".to_owned()));
    assert_eq!(word(&whole, &other), Ok("a v1 []\n".to_owned()));
    for (whole, part) in [(&absent, &same), (&whole, &absent)] {
        let refused = word(whole, part).expect_err("an absent listing is refused");
        assert_eq!(refused.code, 1);
        assert_eq!(refused.stdout, "");
        assert!(refused.stderr.contains("/absent: "), "{}", refused.stderr);
    }
}
