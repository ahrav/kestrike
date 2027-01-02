use std::ffi::OsString;
use std::fs;

use super::{Asked, judged};
use crate::paths::tests::Scratch;
use crate::selector::serve;
use crate::text::Text;

const LIBRARY: &str =
    "     Running unittests src/lib.rs (target/tsan/debug/deps/kestrike-0123abcd)\n";
const MOVED: &str =
    "     Running src/storage_unit.rs (target/tsan/debug/deps/storage_unit-4567cdef)\n";
const THREE: &str = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 6100 filtered out; finished in 9.10s";
const ONE: &str =
    "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.20s";
const NONE: &str =
    "test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s";
const DOCS: &str = "   Doc-tests kestrike\n\nrunning 2 tests\ntest src/lib.rs - (line 12) ... ok\n";
const GATE: &str = "storage::gate::tests::a_gate_case";
const CONTROL: &str = "storage::gate::tests::a_control";

fn asked() -> Asked {
    Asked {
        library: true,
        tests: vec!["storage_unit".to_owned()],
        ..Asked::default()
    }
}

fn refusal(run: &str, asked: &Asked) -> String {
    judged(run, asked)
        .expect_err("the run is refused")
        .to_string()
}

#[test]
fn a_run_whose_every_section_holds_one_passing_line_gives_each_section_s_lines() {
    let run = format!(
        "{LIBRARY}\nrunning 3 tests\ntest a ... ok\n\n{THREE}\n\n{MOVED}\n{ONE}\n\n{DOCS}\n{NONE}\n"
    );
    assert_eq!(
        judged(&run, &asked()).expect("the run passes"),
        [
            format!("result kestrike {THREE}"),
            "library target/tsan/debug/deps/kestrike-0123abcd".to_owned(),
            format!("result storage_unit {ONE}"),
        ]
    );
    let twice = format!("{LIBRARY}{THREE}\n{MOVED}{ONE}\n{MOVED}{ONE}\n");
    let lines = judged(&twice, &asked()).expect("the run passes");
    assert_eq!(lines.len(), 4, "{lines:?}");
    let moved = Asked {
        library: false,
        ..asked()
    };
    assert_eq!(
        judged(&format!("{LIBRARY}{NONE}\n{MOVED}{ONE}\n"), &moved).expect("the run passes"),
        [format!("result storage_unit {ONE}")]
    );
}

#[test]
fn a_section_without_one_complete_passing_line_is_refused_by_its_executable() {
    let unpassed = |name: &str| format!("the run reported no passing test result of {name}");
    let several =
        "the run reported several test results in one section of storage_unit, and one is required";
    let cut = &ONE[..ONE.len() - 20];
    for (run, words) in [
        (format!("{LIBRARY}{THREE}\n"), unpassed("storage_unit")),
        (format!("{MOVED}{ONE}\n"), unpassed("the library")),
        (
            format!(
                "{LIBRARY}{THREE}\n     Running tests/other.rs (target/tsan/debug/deps/other-89ab)\n{ONE}\n"
            ),
            unpassed("storage_unit"),
        ),
        (
            format!("     Running unittests src/lib.rs ()\n{THREE}\n{MOVED}{ONE}\n"),
            "the run names no executable of the library".to_owned(),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{NONE}\n"),
            unpassed("storage_unit"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{NONE}\n{DOCS}{ONE}\n"),
            unpassed("storage_unit"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}running 1 test\n{DOCS}{ONE}\n"),
            unpassed("storage_unit"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{ONE}\n{ONE}\n"),
            several.to_owned(),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{NONE}\n{ONE}\n"),
            several.to_owned(),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{cut}\n"),
            unpassed("storage_unit"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{ONE}"),
            unpassed("storage_unit"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{LIBRARY}\n{MOVED}{ONE}\n"),
            unpassed("kestrike"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{ONE}\n{MOVED}running 0 tests\n"),
            unpassed("storage_unit"),
        ),
        (
            format!(
                "{LIBRARY}{}\n{MOVED}{ONE}\n",
                THREE.replace("0 failed", "1 failed")
            ),
            unpassed("kestrike"),
        ),
        (
            format!("{LIBRARY}{THREE}\n{MOVED}{ONE}\n\0"),
            "the run holds a NUL byte".to_owned(),
        ),
        (
            format!("\0{LIBRARY}{THREE}\n"),
            "the run holds a NUL byte".to_owned(),
        ),
    ] {
        assert_eq!(refusal(&run, &asked()), words, "{run}");
    }
}

#[test]
fn the_positive_test_the_skipped_text_and_each_filter_are_judged_on_the_run_s_lines() {
    let sections = format!(
        "{LIBRARY}test {GATE} ... ok\ntest index::a ... ok\n{THREE}\n{MOVED}test storage::hit_tests::b ... ok\n{ONE}\n"
    );
    let full = Asked {
        positive: Some(GATE.to_owned()),
        skipped: Some(CONTROL.to_owned()),
        filters: vec!["storage::".to_owned(), "index::".to_owned()],
        ..asked()
    };
    let lines = judged(&sections, &full).expect("the run passes");
    assert_eq!(lines[3..], ["filter storage:: 2", "filter index:: 1"]);
    for (run, words) in [
        (
            sections.replace(&format!("test {GATE} ... ok\n"), ""),
            format!("the run holds no passing line for {GATE}"),
        ),
        (
            sections.replace(
                &format!("test {GATE} ... ok"),
                &format!("test {GATE} ... ignored"),
            ),
            format!("the run holds no passing line for {GATE}"),
        ),
        (
            sections.replace(
                &format!("test {GATE} ... ok"),
                &format!("test {GATE} ... ok "),
            ),
            format!("the run holds no passing line for {GATE}"),
        ),
        (
            format!("{sections}test {CONTROL} ... ok\n"),
            format!("the run executed {CONTROL}"),
        ),
        (
            format!("{sections}a note on {CONTROL}\n"),
            format!("the run executed {CONTROL}"),
        ),
        (
            sections.replace("test index::a ... ok", "test index::a ... ignored"),
            "the run passed no test that starts with the filter index::".to_owned(),
        ),
        (
            sections.replace("test index::a ... ok", "test storage::index::a ... ok"),
            "the run passed no test that starts with the filter index::".to_owned(),
        ),
    ] {
        assert_eq!(refusal(&run, &full), words, "{run}");
    }
}

/// An `ok` line counts for `--positive` and for a `--filter` where it stands inside a section that the
/// tool reads for `--lib` or a `--test`. Each refused run holds a passing section of the library and
/// of `storage_unit`, and the test
/// the option asks passes nowhere in them: it passes in the section of `other`, an executable that was
/// not asked, or among the doc-tests. A filter counts the tests of the asked sections and no other.
#[test]
fn an_ok_line_outside_the_asked_sections_meets_neither_the_positive_test_nor_a_filter() {
    const OTHER: &str = "     Running tests/other.rs (target/tsan/debug/deps/other-89ab)\n";
    const DOC_TESTS: &str = "   Doc-tests kestrike\n";
    let asked_sections = format!(
        "{LIBRARY}test storage::a ... ok\n{THREE}\n{MOVED}test storage::hit_tests::b ... ok\n{ONE}\n"
    );
    let positive = Asked {
        positive: Some(GATE.to_owned()),
        ..asked()
    };
    let filter = Asked {
        filters: vec!["index::".to_owned()],
        ..asked()
    };
    let mut found = Vec::new();
    let mut refused = Vec::new();
    for outside in [OTHER, DOC_TESTS] {
        let run = format!("{asked_sections}{outside}test {GATE} ... ok\n{ONE}\n");
        found.push(judged(&run, &positive));
        refused.push(Err(Text::from(format!(
            "the run holds no passing line for {GATE}"
        ))));
        let run = format!("{asked_sections}{outside}test index::a ... ok\n{ONE}\n");
        found.push(judged(&run, &filter));
        refused.push(Err(Text::from(
            "the run passed no test that starts with the filter index::",
        )));
    }
    assert_eq!(found, refused);
    let both = format!(
        "{LIBRARY}test index::a ... ok\n{THREE}\n{MOVED}{ONE}\n{OTHER}test index::z ... ok\n{ONE}\n"
    );
    let lines = judged(&both, &filter).expect("the run passes");
    assert_eq!(lines[3..], ["filter index:: 1"]);
}

/// `--lib` reads each section whose `Running` line stands in the library's form, and the judge holds
/// no library's name beside that form. A run with two such sections, of the executables `kestrike`
/// and `other`, passes: each section gives its result line and a `library` line with its path, in the
/// run's order, and a test that passes in either section counts for `--positive` and for a
/// `--filter`. The two `library` lines are what a caller that needs one library reads.
#[test]
fn each_section_in_the_library_s_form_is_read_whichever_executable_its_line_names() {
    const OTHER: &str = "     Running unittests src/lib.rs (target/tsan/debug/deps/other-89ab)\n";
    let run =
        format!("{LIBRARY}test storage::a ... ok\n{THREE}\n{OTHER}test {GATE} ... ok\n{ONE}\n");
    let asked = Asked {
        library: true,
        positive: Some(GATE.to_owned()),
        filters: vec!["storage::".to_owned()],
        ..Asked::default()
    };
    assert_eq!(
        judged(&run, &asked).expect("the run passes"),
        [
            format!("result kestrike {THREE}"),
            "library target/tsan/debug/deps/kestrike-0123abcd".to_owned(),
            format!("result other {ONE}"),
            "library target/tsan/debug/deps/other-89ab".to_owned(),
            "filter storage:: 2".to_owned(),
        ]
    );
}

fn served(args: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(std::path::Path::new("."), &args, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8 streams");
    (code, text(out), text(err))
}

#[test]
fn the_sections_command_prints_the_lines_or_one_refusal() {
    let scratch = Scratch::new("selector-sections");
    let path = scratch.0.join("run.txt");
    let output = path.to_str().expect("UTF-8");
    let library = "--lib";
    let moved = "--test=storage_unit";
    fs::write(
        &path,
        format!("{LIBRARY}test {GATE} ... ok\n{THREE}\n{MOVED}{ONE}\n"),
    )
    .expect("the run is written");
    let positive = format!("--positive={GATE}");
    assert_eq!(
        served(&[
            "sections",
            "--output",
            output,
            library,
            moved,
            &positive,
            "--skipped",
            CONTROL,
            "--filter=storage::"
        ]),
        (
            0,
            format!(
                "result kestrike {THREE}\nlibrary target/tsan/debug/deps/kestrike-0123abcd\nresult storage_unit {ONE}\nfilter storage:: 1\n"
            ),
            String::new()
        )
    );
    fs::write(&path, format!("{LIBRARY}{THREE}\n{MOVED}{ONE}")).expect("the run is written");
    assert_eq!(
        served(&["sections", "--output", output, library, moved]),
        (
            2,
            String::new(),
            "select-tests: the run reported no passing test result of storage_unit\n".to_owned()
        )
    );
    fs::write(&path, format!("{LIBRARY}{THREE}\n\0{MOVED}{ONE}\n")).expect("the run is written");
    assert_eq!(
        served(&["sections", "--output", output, library, moved]),
        (
            2,
            String::new(),
            "select-tests: the run holds a NUL byte\n".to_owned()
        )
    );
    assert_eq!(
        served(&["sections", "--output", output]),
        (
            2,
            String::new(),
            "select-tests: sections needs --lib or a --test\n".to_owned()
        )
    );
    let (code, out, err) = served(&["sections", "--output", output, "--test", ""]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("is no nonempty UTF-8 text"), "{err}");
    let absent = scratch.0.join("absent.txt");
    let (code, out, err) = served(&[
        "sections",
        "--output",
        absent.to_str().expect("UTF-8"),
        library,
    ]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.starts_with("select-tests: "), "{err}");
}
