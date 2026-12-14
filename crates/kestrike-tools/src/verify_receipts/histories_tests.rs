//! A history name is the first string a constructor call passes inside a chained
//! `[History; N]` array. A chained module that `histories.rs` does not declare, and a chained
//! name that its file declares as another item, each end the read with a `Crash` fault.

use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use super::histories::history_names;
use crate::json::Text;
use crate::paths::tests::Scratch;

const WORLD: &str = "crates/kestrike/src/net/world_tests";

fn written(top: &Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = top.join(WORLD).join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        File::create_new(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }
}

const HISTORIES: &str = "\
mod hist;
#[path = \"other_file.rs\"]
mod elsewhere;
fn history(name: &'static str, steps: usize) -> History { todo!() }
fn r#raw(name: &'static str) -> History { todo!() }
fn tupled(name: &'static str, pair: (u8, fn(u8) -> u8)) -> History { todo!() }
fn not_a_constructor(name: &'static str) -> Histogram { todo!() }
fn no_return(name: &'static str) { }
fn booked(name: &'static str) -> HistoryBook { todo!() }
const LOCAL: [History; 1] = [history(\"local\", 1)];
pub fn every() -> impl Iterator<Item = &'static History> {
    hist::FIRST.iter().chain(hist::SECOND .iter()).chain(elsewhere::THIRD.iter()).chain(xLOWER.iter())
}
pub(crate) fn scenarios() -> Vec<&'static History> {
    hist::deeper::FOURTH.iter().collect() // hist::SKIPPED.iter()
}
";

const HIST: &str = "\
pub mod deeper;
pub const FIRST: [History; 5] = [
    history(\"first a\", 1),
    super::r#raw( \"first b\"),
    not_a_constructor(\"first c\"),
    no_return(\"first d\"),
    booked(\"first e\"),
];
pub const SECOND: [History; 2] = [raw(\"second a\"), tupled(r\"second b\", (1, f))];
pub const UNCHAINED: [History; 1] = [history(\"unchained\", 1)];
fn local(name: &'static str) -> History { todo!() }
";

fn planted(name: &str, histories: &str, hist: &str) -> Scratch {
    let scratch = Scratch::new(name);
    written(
        &scratch.0,
        &[
            ("histories.rs", histories),
            ("histories/hist/mod.rs", hist),
            (
                "histories/hist/deeper.rs",
                "pub const FOURTH: [History; 2] = [local(\"fourth a\"), rehistory(\"fourth b\")];\n",
            ),
            (
                "other_file.rs",
                "pub const THIRD: [History; 1] = [history(\n    \"third a\", 3)];\n",
            ),
        ],
    );
    scratch
}

#[test]
fn a_history_name_is_the_first_string_of_a_constructor_call_in_a_chained_array() {
    let scratch = planted("histories-names", HISTORIES, HIST);
    let mut names: Vec<Text> = history_names(&scratch.0).unwrap().into_iter().collect();
    names.sort();
    assert_eq!(
        names,
        ["first a", "first b", "fourth a", "second a", "third a"]
    );
    let bare = planted(
        "histories-bare",
        &HISTORIES.replace("-> History {", "-> Other {"),
        &HIST.replace("-> History {", "-> Other {"),
    );
    assert!(history_names(&bare.0).unwrap().is_empty());
}

#[test]
fn a_chained_array_no_source_declares_ends_the_read() {
    let told = |histories: &str, hist: &str, name: &str| {
        let scratch = planted(name, histories, hist);
        let fault = history_names(&scratch.0).unwrap_err();
        (fault.class(), fault.reason().to_str().unwrap().to_owned())
    };
    let undeclared = HISTORIES.replace("mod hist;\n", "");
    assert_eq!(
        told(&undeclared, HIST, "histories-undeclared"),
        (
            "Crash",
            "histories.rs chains hist::FIRST, whose module it does not declare".to_owned()
        )
    );
    let renamed = HIST.replace(
        "pub const SECOND: [History; 2]",
        "pub const SECOND: [Other; 2]",
    );
    assert_eq!(
        told(HISTORIES, &renamed, "histories-renamed"),
        (
            "Crash",
            "histories.rs chains SECOND, which mod.rs declares as no [History; N] array".to_owned()
        )
    );
    let open = format!("{HIST}/* never closes\n");
    let (class, reason) = told(HISTORIES, &open, "histories-open");
    assert_eq!(class, "Unreadable");
    assert!(
        reason.ends_with("mod.rs:12 opens a block comment that never closes"),
        "{reason}"
    );
    let scratch = Scratch::new("histories-absent");
    assert_eq!(history_names(&scratch.0).unwrap_err().class(), "Unreadable");
}
