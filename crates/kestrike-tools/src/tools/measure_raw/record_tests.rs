use std::collections::BTreeMap;
use std::ffi::OsString;

use super::*;
use crate::measure::sha256;

const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";
const SAMPLES: &[u8] = b"fio: bs_unaligned may not work with raw io\n{\n  \"fio version\" : \"fio-3.32\",\n  \"jobs\" : []\n}\n";

fn inputs() -> Inputs {
    let variables: BTreeMap<&str, &str> = [
        ("KESTRIKE_CELL_RUN", "noise-01"),
        ("KESTRIKE_CELL_CLASS", "noise"),
        ("KESTRIKE_CELL_COMMIT", COMMIT),
        ("KESTRIKE_CELL_DEVICE", "/dev/nvme1n1"),
        ("KESTRIKE_CELL_BYTES", "1073741824"),
        ("KESTRIKE_CELL_STATE", "/var/lib/cell/state"),
        ("KESTRIKE_CELL_LIMIT_S", "3600"),
        ("KESTRIKE_CELL_WORKLOAD", "/cell/workload.json"),
        ("KESTRIKE_CELL_FIO", "/usr/bin/fio"),
        ("KESTRIKE_CELL_TOOLS", "/cell/kestrike-tools"),
    ]
    .into_iter()
    .collect();
    Inputs::read(&|name| variables.get(name).map(OsString::from)).expect("the inputs are read")
}

fn receipt(output: &str, workload: &str) -> String {
    format!(
        "{{\"form\": 1, \"workload_sha256\": \"{workload}\", \"job_sha256\": \"{}\", \
         \"arguments\": [\"/usr/bin/fio\", \"--filename=/dev/nvme1n1\"], \"device\": \
         {{\"path\": \"/dev/nvme1n1\", \"dev\": 5, \"type\": \"block\"}}, \
         \"output_sha256\": \"{output}\", \"status\": 0}}\n",
        "c".repeat(64)
    )
}

#[test]
fn a_judged_record_holds_its_members_on_one_line_with_exit_0() {
    let (workload, tools) = ("a".repeat(64), "b".repeat(64));
    let samples_sha256 = sha256::hex(SAMPLES);
    let bound = receipt(&samples_sha256, &workload);
    let judged = Judged::read(SAMPLES, bound.as_bytes(), &workload, 7).expect("the run is judged");
    let record = text(&inputs(), "made", &tools, &workload, Some(&judged));
    let expected = format!(
        "{{\"form\": 1, \"run\": \"noise-01\", \"kind\": \"made\", \"class\": \"noise\", \
         \"commit\": \"{COMMIT}\", \"tools_sha256\": \"{tools}\", \"workload_sha256\": \
         \"{workload}\", \"samples_sha256\": \"{samples_sha256}\", \"job_sha256\": \"{}\", \
         \"arguments\": [\"/usr/bin/fio\", \"--filename=/dev/nvme1n1\"], \"device\": \
         {{\"path\": \"/dev/nvme1n1\", \"dev\": 5, \"type\": \"block\"}}, \
         \"output_sha256\": \"{samples_sha256}\", \"status\": 0, \"fio_version\": \
         \"fio-3.32\", \"measures\": 7, \"exit\": 0}}\n",
        "c".repeat(64)
    );
    assert_eq!(record, expected);
    assert_eq!(record.matches('\n').count(), 1);
    let parsed = crate::measure::reader::parse(record.trim_end().as_bytes());
    assert!(parsed.is_ok(), "{parsed:?}");
}

#[test]
fn an_unjudged_record_holds_null_members_and_exit_1() {
    let (workload, tools) = ("a".repeat(64), "b".repeat(64));
    let record = text(&inputs(), "made", &tools, &workload, None);
    let expected = format!(
        "{{\"form\": 1, \"run\": \"noise-01\", \"kind\": \"made\", \"class\": \"noise\", \
         \"commit\": \"{COMMIT}\", \"tools_sha256\": \"{tools}\", \"workload_sha256\": \
         \"{workload}\", \"samples_sha256\": null, \"job_sha256\": null, \"arguments\": \
         null, \"device\": null, \"output_sha256\": null, \"status\": null, \"fio_version\": \
         null, \"measures\": 0, \"exit\": 1}}\n"
    );
    assert_eq!(record, expected);
}

#[test]
fn a_receipt_or_samples_of_another_run_or_form_is_refused() {
    let workload = "a".repeat(64);
    let samples_sha256 = sha256::hex(SAMPLES);
    let bound = receipt(&samples_sha256, &workload);
    let read = |samples: &[u8], receipt: &str| {
        Judged::read(samples, receipt.as_bytes(), &workload, 7).expect_err("the pair is refused")
    };
    assert_eq!(
        read(SAMPLES, &receipt(&"d".repeat(64), &workload)),
        "the receipt is of another output than the samples read"
    );
    assert_eq!(
        read(SAMPLES, &receipt(&samples_sha256, &"e".repeat(64))),
        "the receipt is of another workload file than the one read"
    );
    let one_line = "the receipt is not one line of UTF-8 ended by a line feed";
    assert_eq!(read(SAMPLES, bound.trim_end()), one_line);
    assert_eq!(read(SAMPLES, &format!("{bound}{bound}")), one_line);
    assert_eq!(read(SAMPLES, "[1]\n"), "the receipt is no JSON object");
    assert_eq!(
        read(SAMPLES, "{\"workload_sha256\": 1}\n"),
        "the receipt holds no string output_sha256"
    );
    assert!(read(SAMPLES, "{\"form\": 1,\n").starts_with("the receipt is"));
    let partial = format!(
        "{{\"workload_sha256\": \"{workload}\", \"output_sha256\": \"{samples_sha256}\"}}\n"
    );
    assert_eq!(read(SAMPLES, &partial), "the receipt holds no job_sha256");
    let notice = b"fio: a notice alone\n";
    let bound_to = |samples: &[u8]| receipt(&sha256::hex(samples), &workload);
    assert_eq!(
        read(notice, &bound_to(notice)),
        "the samples hold no JSON object"
    );
    let versionless = b"{\"jobs\" : []}\n";
    assert_eq!(
        read(versionless, &bound_to(versionless)),
        "the samples hold no string fio version"
    );
    let numbered = b"{\"fio version\" : 3}\n";
    assert_eq!(
        read(numbered, &bound_to(numbered)),
        "the samples hold no string fio version"
    );
    let cut = b"{\"fio version\" : \"fio-3.32\",\n";
    assert!(read(cut, &bound_to(cut)).starts_with("the samples are unreadable"));
}
