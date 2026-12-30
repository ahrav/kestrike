#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

fn ran(args: &[&str]) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("timeout")
        .args(["-k", "5", "300", BINARY])
        .arg(top)
        .arg("measure-symbols")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("the tools binary starts");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn the_tool_prints_each_refusal_of_a_linked_image_with_its_digest_and_exits_1() {
    let digest = hexdigest(&std::fs::read(BINARY).expect("the tools binary reads"));
    let line = format!("{digest}  refused kestrike: the table defines no function of the crate\n");
    assert_eq!(
        ran(&[BINARY]),
        (Some(1), line, String::new()),
        "the tools binary defines main and no function of the measured crates"
    );
}

#[test]
fn a_usage_or_a_read_that_yields_no_symbol_table_exits_2_with_one_line() {
    let usage =
        "measure-symbols: usage: measure-symbols BINARY; on the measurement road this tool \
                 stands behind measure-composed and ahead of kestrike-measure: \
                 docs/agents/tools.md, section The measurement road.\n"
            .to_owned();
    assert_eq!(ran(&[]), (Some(2), String::new(), usage.clone()));
    assert_eq!(ran(&["a", "b"]), (Some(2), String::new(), usage.clone()));
    // A help word is no BINARY: it is answered with the usage on standard output. The tool that
    // opens a file of the word's name ends 2 with
    // `measure-symbols: -h: No such file or directory (os error 2)` where none stands.
    let help = "usage: measure-symbols BINARY; on the measurement road this tool stands behind \
                measure-composed and ahead of kestrike-measure: docs/agents/tools.md, section \
                The measurement road.\n";
    for word in ["-h", "--help"] {
        assert_eq!(
            ran(&[word]),
            (Some(0), help.to_owned(), String::new()),
            "{word}"
        );
    }
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let refused = format!("measure-symbols: {manifest}: not an ELF file\n");
    assert_eq!(ran(&[manifest]), (Some(2), String::new(), refused));
    let directory = env!("CARGO_MANIFEST_DIR");
    let refused = format!("measure-symbols: {directory}: not a regular file\n");
    assert_eq!(ran(&[directory]), (Some(2), String::new(), refused));
}
