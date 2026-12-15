use super::super::inputs::tests::{COMMIT, complete, read};
use super::*;

const DEVICE: &str = "/dev/nvme1n1";
const SAMPLES: &[u8] = b"fio: bs_unaligned may not work with raw io\n{\n  \"fio version\" : \"fio-3.32\",\n  \"jobs\" : []\n}\n";

fn digits(digit: &str) -> String {
    digit.repeat(64)
}

fn device() -> String {
    format!(
        "{{\"path\": \"{DEVICE}\", \"word\": \"{DEVICE}\", \"dev\": 5, \"ino\": 77, \"rdev\": \
         66305, \"type\": \"block\", \"length\": 1073741824}}"
    )
}

fn receipt(output: &str) -> String {
    format!(
        "{{\"form\": 1, \"workload_sha256\": \"{}\", \"job_sha256\": \"{}\", \"arguments\": \
         [\"/usr/bin/fio\", \"--filename={DEVICE}\"], \"device\": {}, \"output_sha256\": \
         \"{output}\", \"status\": 0}}\n",
        digits("a"),
        digits("c"),
        device()
    )
}

fn held<'h>(workload: &'h str, job: &'h str) -> Held<'h> {
    Held {
        workload_sha256: workload,
        job_sha256: job,
        device: DEVICE,
    }
}

fn collected(samples: &[u8], receipt: &str) -> (Collected, Result<(), String>) {
    let (workload, job) = (digits("a"), digits("c"));
    Collected::of(Ok(samples), Ok(receipt.as_bytes()), &held(&workload, &job))
}

fn record(collected: &Collected, targets: Option<&str>, measures: usize, exit: u8) -> String {
    let inputs = read(&complete()).expect("the inputs are read");
    let (tools, workload) = (digits("b"), digits("a"));
    let facts = Facts {
        inputs: &inputs,
        kind: "made",
        tools_sha256: &tools,
        workload_sha256: &workload,
        targets_sha256: targets,
    };
    text(&facts, collected, measures, exit).expect("the record fits its bound")
}

fn opening(targets: &str) -> String {
    format!(
        "{{\"form\": 1, \"run\": \"noise-01\", \"kind\": \"made\", \"class\": \"noise\", \
         \"commit\": \"{COMMIT}\", \"tools_sha256\": \"{}\", \"workload_sha256\": \"{}\", \
         \"targets_sha256\": {targets}, ",
        digits("b"),
        digits("a")
    )
}

#[test]
fn a_judged_record_holds_its_members_on_one_line_with_exit_0() {
    let samples_sha256 = sha256::hex(SAMPLES);
    let (kept, refusal) = collected(SAMPLES, &receipt(&samples_sha256));
    assert_eq!(refusal, Ok(()));
    let record = record(&kept, None, 7, 0);
    let expected = format!(
        "{}\"samples_sha256\": \"{samples_sha256}\", \"job_sha256\": \"{}\", \"arguments\": \
         [\"/usr/bin/fio\", \"--filename={DEVICE}\"], \"device\": {}, \"output_sha256\": \
         \"{samples_sha256}\", \"status\": 0, \"fio_version\": \"fio-3.32\", \"measures\": 7, \
         \"exit\": 0}}\n",
        opening("null"),
        digits("c"),
        device()
    );
    assert_eq!(record, expected);
    assert_eq!(record.matches('\n').count(), 1);
    let parsed = reader::parse(record.trim_end().as_bytes());
    assert!(parsed.is_ok(), "{parsed:?}");
}

#[test]
fn a_record_with_nothing_collected_holds_null_members_and_its_targets_digest() {
    let targets = digits("d");
    let record = record(&Collected::default(), Some(&targets), 0, 1);
    let expected = format!(
        "{}\"samples_sha256\": null, \"job_sha256\": null, \"arguments\": null, \"device\": \
         null, \"output_sha256\": null, \"status\": null, \"fio_version\": null, \"measures\": \
         0, \"exit\": 1}}\n",
        opening(&format!("\"{targets}\""))
    );
    assert_eq!(record, expected);
}

#[test]
fn a_refused_run_keeps_the_members_its_samples_and_receipt_give() {
    let samples_sha256 = sha256::hex(SAMPLES);
    let (workload, job) = (digits("a"), digits("c"));
    let held = held(&workload, &job);
    let (kept, refusal) = collected(SAMPLES, &receipt(&digits("d")));
    assert_eq!(
        refusal,
        Err("the receipt is of another output than the samples read".to_owned())
    );
    let record = record(&kept, None, 0, 1);
    let stated = format!(
        "\"samples_sha256\": \"{samples_sha256}\", \"job_sha256\": null, \"arguments\": null, \
         \"device\": null, \"output_sha256\": null, \"status\": null, \"fio_version\": \
         \"fio-3.32\", \"measures\": 0, \"exit\": 1}}\n"
    );
    assert!(record.ends_with(&stated), "{record}");
    let absent = || Err("cell-receipt: No such file or directory".to_owned());
    let (kept, refusal) = Collected::of(Ok(SAMPLES), absent(), &held);
    assert_eq!(refusal, absent().map(|_: &[u8]| ()));
    assert_eq!(
        kept.samples_sha256.as_deref(),
        Some(samples_sha256.as_str())
    );
    assert_eq!(kept.fio_version.as_deref(), Some("fio-3.32"));
    assert_eq!(kept.receipt, None);
    let bound = receipt(&samples_sha256);
    let unread = || Err("cell-samples: No such file or directory".to_owned());
    let (kept, refusal) = Collected::of(unread(), Ok(bound.as_bytes()), &held);
    assert_eq!(refusal, unread().map(|_: &[u8]| ()));
    assert_eq!(kept, Collected::default());
    let versionless = b"{\"jobs\" : []}\n";
    let (kept, refusal) = collected(versionless, &receipt(&sha256::hex(versionless)));
    assert_eq!(
        refusal,
        Err("the samples hold no string fio version".to_owned())
    );
    assert_eq!(kept.fio_version, None);
    assert!(kept.receipt.is_some(), "the receipt binds the samples read");
}

#[test]
fn the_samples_give_their_fio_version_from_their_first_brace() {
    let refused = |samples: &[u8]| version(samples).expect_err("the samples are refused");
    assert_eq!(version(SAMPLES), Ok("fio-3.32".to_owned()));
    assert_eq!(
        refused(b"fio: a notice alone\n"),
        "the samples hold no JSON object"
    );
    assert_eq!(
        refused(b"{\"fio version\" : 3}\n"),
        "the samples hold no string fio version"
    );
    assert_eq!(refused(b"[1]\n"), "the samples hold no JSON object");
    let cut = refused(b"{\"fio version\" : \"fio-3.32\",\n");
    assert!(
        cut.starts_with("the samples are unreadable: byte "),
        "{cut}"
    );
}

#[test]
fn a_receipt_is_held_to_form_1_and_to_the_admitted_values() {
    let samples_sha256 = sha256::hex(SAMPLES);
    let good = receipt(&samples_sha256);
    let (workload, job) = (digits("a"), digits("c"));
    let held = held(&workload, &job);
    let refused = |receipt: &str| {
        bound(receipt.as_bytes(), &samples_sha256, &held).expect_err("the receipt is refused")
    };
    assert!(bound(good.as_bytes(), &samples_sha256, &held).is_ok());
    let one_line = "the receipt is not one line of UTF-8 ended by a line feed";
    assert_eq!(refused(good.trim_end()), one_line);
    assert_eq!(refused(&format!("{good}{good}")), one_line);
    assert_eq!(refused("[1]\n"), "the receipt is no JSON object");
    let cut = refused("{\"form\": 1,\n");
    assert!(cut.starts_with("the receipt is unreadable: byte "), "{cut}");
    let device = device();
    let rows: [(&str, &str, &str); 16] = [
        (
            "\"form\": 1",
            "\"form\": 2",
            "the receipt is of form 2, not 1",
        ),
        (
            "\"form\": 1",
            "\"form\": \"1\"",
            "the receipt holds no integer form",
        ),
        ("\"form\": 1, ", "", "the receipt holds no integer form"),
        (", \"status\": 0", "", "the receipt holds no status"),
        (
            "\"status\": 0",
            "\"status\": 0, \"note\": 1",
            "the receipt holds a member that form 1 does not name",
        ),
        (
            "\"status\": 0",
            "\"status\": 1",
            "the receipt's status is not fio's exit status 0",
        ),
        (
            "[\"/usr/bin/fio\", \"--filename=/dev/nvme1n1\"]",
            "[\"/usr/bin/fio\", 7]",
            "the receipt's arguments are no array of one string or more",
        ),
        (
            "[\"/usr/bin/fio\", \"--filename=/dev/nvme1n1\"]",
            "[]",
            "the receipt's arguments are no array of one string or more",
        ),
        (
            "\"path\": \"/dev/nvme1n1\", \"word\": \"/dev/nvme1n1\"",
            "\"path\": \"/dev/nvme2n1\", \"word\": \"/dev/nvme2n1\"",
            "the receipt is of the device \"/dev/nvme2n1\", not of KESTRIKE_CELL_DEVICE",
        ),
        (
            "\"word\": \"/dev/nvme1n1\"",
            "\"word\": \"/dev/nvme1\"",
            "the receipt's device.word is not the word of its device.path",
        ),
        (
            "\"ino\": 77",
            "\"ino\": \"77\"",
            "the receipt's device.ino is no whole number",
        ),
        (
            "\"type\": \"block\"",
            "\"type\": \"fifo\"",
            "the receipt's device.type is neither block nor regular",
        ),
        (
            ", \"length\": 1073741824",
            "",
            "the receipt's device holds no length",
        ),
        (
            device.as_str(),
            "\"/dev/nvme1n1\"",
            "the receipt's device is no JSON object",
        ),
        (
            "\"job_sha256\": \"cccccccc",
            "\"job_sha256\": \"CCCCCCCC",
            "the receipt's job_sha256 is no SHA-256 in lowercase hexadecimal digits",
        ),
        (
            "\"job_sha256\": \"c",
            "\"job_sha256\": \"e",
            "the receipt is of another fio-job text than the workload derives",
        ),
    ];
    for (from, to, reason) in rows {
        assert_eq!(good.matches(from).count(), 1, "{from}");
        assert_eq!(
            refused(&good.replacen(from, to, 1)),
            reason,
            "{from} to {to}"
        );
    }
    assert_eq!(
        refused(&receipt(&digits("d"))),
        "the receipt is of another output than the samples read"
    );
    let other = Held {
        workload_sha256: &job,
        ..held
    };
    assert_eq!(
        bound(good.as_bytes(), &samples_sha256, &other),
        Err("the receipt is of another workload file than the one read".to_owned())
    );
}

fn judged() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure");
    std::fs::read_to_string(path.join("raw-measures.txt")).expect("the judge's lines read")
}

#[test]
fn the_judge_s_own_lines_are_taken_for_the_targets_the_run_names() {
    let printed = judged();
    assert_eq!(lines(printed.as_bytes(), "made", &fio::MEASURES), Ok(7));
    let kept: String = printed
        .split_inclusive('\n')
        .filter(|line| line.contains("raw-read-p50") || line.contains("raw-write-rate"))
        .collect();
    let named = ["raw-read-p50", "raw-write-rate"];
    assert_eq!(lines(kept.as_bytes(), "made", &named), Ok(2));
    assert_eq!(lines(b"", "made", &[]), Ok(0));
}

#[test]
fn lines_of_another_form_or_of_other_targets_are_refused() {
    let printed = judged();
    let first = printed.split_inclusive('\n').next().expect("a first line");
    assert_eq!(
        first,
        "MEASURE {\"target\": \"made.raw-read-p50\", \"value\": 1.581, \"low\": 1.581, \
         \"high\": 1.581}\n"
    );
    let named = ["raw-read-p50"];
    let refused = |output: &str| lines(output.as_bytes(), "made", &named).expect_err("refused");
    assert_eq!(lines(first.as_bytes(), "made", &named), Ok(1));
    let form = "holds numbers in another form than the judge prints for its target";
    let rows: [(&str, &str, &str); 14] = [
        ("\"high\": 1.581", "\"high\": 1.582", form),
        ("MEASURE ", "NOTE ", "is no MEASURE line"),
        ("}\n", "}", "ends in no line feed"),
        ("}\n", "\n", "holds no JSON object"),
        (
            "made.",
            "other.",
            "names a target of another kind than the workload's",
        ),
        (
            "\"made.raw-read-p50\"",
            "7",
            "holds a target that is no string",
        ),
        (
            ", \"high\": 1.581",
            "",
            "holds other members than target, value, low and high",
        ),
        (
            "\"high\": 1.581",
            "\"high\": 1.581, \"members\": {}",
            "holds other members than target, value, low and high",
        ),
        (
            "\"low\": 1.581",
            "\"low\": 1.582",
            "holds a value outside low to high",
        ),
        (
            "\"high\": 1.581",
            "\"high\": 1.580",
            "holds a value outside low to high",
        ),
        (
            "\"low\": 1.581",
            "\"low\": 1",
            "holds numbers of several precisions",
        ),
        (
            "\"value\": 1.581",
            "\"value\": 1.58",
            "holds a number in another form than the judge's",
        ),
        (
            "\"value\": 1.581",
            "\"value\": \"1.581\"",
            "holds a number in another form than the judge's",
        ),
        (
            "\"value\": 1.581",
            "\"value\":1.581",
            "is not in the judge's form",
        ),
    ];
    for (from, to, reason) in rows {
        assert_eq!(first.matches(from).count(), 1, "{from}");
        let refusal = refused(&first.replacen(from, to, 1));
        assert!(refusal.ends_with(reason), "{from} to {to}: {refusal}");
    }
    for other in ["1.581000", "1581"] {
        let refusal = refused(&first.replace("1.581", other));
        assert!(refusal.ends_with(form), "{other}: {refusal}");
    }
    let rate = printed.split_inclusive('\n').nth(5).expect("a rate line");
    assert_eq!(lines(rate.as_bytes(), "made", &["raw-read-rate"]), Ok(1));
    let mut parted = rate.to_owned();
    for whole in ["1046485120", "524288000", "1258291200"] {
        assert_eq!(parted.matches(whole).count(), 1, "{whole}");
        parted = parted.replacen(whole, &format!("{whole}.000"), 1);
    }
    let refusal = lines(parted.as_bytes(), "made", &["raw-read-rate"]).expect_err("fractions");
    assert!(refusal.ends_with(form), "{refusal}");
    let twice = refused(&format!("{first}{first}"));
    assert!(
        twice.starts_with("the judge printed the targets"),
        "{twice}"
    );
    let other = refused(&first.replacen("raw-read-p50", "raw-read-p90", 1));
    assert!(
        other.starts_with("the judge printed the targets"),
        "{other}"
    );
    assert!(refused("").starts_with("the judge printed the targets []"));
    let missing = lines(first.as_bytes(), "made", &fio::MEASURES).expect_err("six are missing");
    assert!(
        missing.starts_with("the judge printed the targets"),
        "{missing}"
    );
    assert_eq!(
        lines(b"\xff\n", "made", &named),
        Err("the judge's standard output is not UTF-8".to_owned())
    );
}

#[test]
fn a_record_above_its_bound_is_refused() {
    let samples_sha256 = sha256::hex(SAMPLES);
    let long = format!(
        "\"--filename={DEVICE}\", \"{}\"",
        "w".repeat(RECORD_MAX_BYTES)
    );
    let wide = receipt(&samples_sha256).replacen(&format!("\"--filename={DEVICE}\""), &long, 1);
    let (kept, refusal) = collected(SAMPLES, &wide);
    assert_eq!(refusal, Ok(()));
    let inputs = read(&complete()).expect("the inputs are read");
    let (tools, workload) = (digits("b"), digits("a"));
    let facts = Facts {
        inputs: &inputs,
        kind: "made",
        tools_sha256: &tools,
        workload_sha256: &workload,
        targets_sha256: None,
    };
    let reason = text(&facts, &kept, 7, 0).expect_err("the record is above its bound");
    assert!(
        reason.starts_with("the record of the run holds "),
        "{reason}"
    );
    assert!(reason.ends_with("bytes, above 65536"), "{reason}");
    assert!(text(&facts, &Collected::default(), 0, 1).is_ok());
}
