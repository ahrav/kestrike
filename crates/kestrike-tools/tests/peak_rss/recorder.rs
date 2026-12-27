//! Each case checks one committed document in process against the corpus and the replay's pinned
//! script, blob and base. The four documents hold what `scripts/peak-rss.py` of that base printed
//! and wrote for each case of the corpus, under the interpreter release each document's head
//! names. No code of the tree records a document again. A new expectation stands as a stated
//! difference of its row or in a case of its own, and never in a row's recorded output fields.

use kestrike_tools::json::Object;

use super::corpus;
use super::replay::{DOCUMENTS, STREAMS, case_inputs, loaded, rows, verdict_inputs};

fn command_document(index: usize, cases: &[corpus::Case]) {
    let file = DOCUMENTS[index].1;
    let mut outputs = STREAMS.to_vec();
    outputs.push("files");
    let inputs: Vec<Object> = cases.iter().map(case_inputs).collect();
    rows(&loaded(file), &inputs, &outputs).unwrap_or_else(|reason| panic!("{file}: {reason}"));
}

#[test]
fn the_library_document_holds_the_script_s_check_of_each_record() {
    let file = DOCUMENTS[0].1;
    let inputs: Vec<Object> = corpus::library().iter().map(verdict_inputs).collect();
    rows(&loaded(file), &inputs, &STREAMS).unwrap_or_else(|reason| panic!("{file}: {reason}"));
}

#[test]
fn the_run_document_holds_the_script_s_run_of_each_case() {
    command_document(1, &corpus::run());
}

#[test]
fn the_check_document_holds_the_script_s_check_of_each_case() {
    command_document(2, &corpus::check());
}

#[test]
fn the_holds_document_holds_the_script_s_probe_of_each_case() {
    command_document(3, &corpus::holds());
}
