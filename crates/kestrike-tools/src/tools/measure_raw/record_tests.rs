use super::super::inputs::tests::{COMMIT, complete, read};
use super::*;
use crate::measure::fio;

const DEVICE: &str = "/dev/nvme1n1";
const WORD: &str = "/proc/self/fd/0/9";
const SAMPLES: &[u8] = b"fio: bs_unaligned may not work with raw io\n{\n  \"fio version\" : \"fio-3.32\",\n  \"jobs\" : []\n}\n";

fn digits(digit: &str) -> String {
    digit.repeat(64)
}

fn device() -> String {
    format!(
        "{{\"path\": \"{DEVICE}\", \"word\": \"{WORD}\", \"dev\": 5, \"ino\": 77, \"rdev\": \
         66305, \"type\": \"block\", \"length\": 1073741824}}"
    )
}

const COMMAND: &str = "[\"/usr/bin/fio\", \"--filename=/proc/self/fd/0/9\", \"--size=1073741824\", \
                       \"--output-format=json\", \"--output=./cell-samples\", \"./cell-job\"]";

fn golden() -> Workload {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json");
    let bytes = std::fs::read(&path).expect("the golden workload reads");
    Workload::read(&bytes).expect("the golden workload is taken")
}

fn receipt(output: &str) -> String {
    format!(
        "{{\"form\": 1, \"workload_sha256\": \"{}\", \"job_sha256\": \"{}\", \"arguments\": \
         {COMMAND}, \"device\": {}, \"output_sha256\": \"{output}\", \"status\": 0}}\n",
        golden().sha256(),
        digits("c"),
        device()
    )
}

fn held<'h>(workload: &'h Workload, job: &'h str) -> Held<'h> {
    Held {
        opened: Opened::Block { rdev: 66305 },
        workload,
        job_sha256: job,
        device: DEVICE,
        fio: "/usr/bin/fio",
        output: "./cell-samples",
        job: "./cell-job",
    }
}

fn collected(samples: &[u8], receipt: &str) -> (Collected, Result<(), String>) {
    let (workload, job) = (golden(), digits("c"));
    Collected::of(Ok(samples), Ok(receipt.as_bytes()), &held(&workload, &job))
}

fn record(collected: &Collected, targets: Option<&str>, outcome: Outcome) -> String {
    let inputs = read(&complete()).expect("the inputs are read");
    let (tools, workload) = (digits("b"), digits("a"));
    let facts = Facts {
        inputs: &inputs,
        kind: "made",
        tools_sha256: &tools,
        workload_sha256: &workload,
        targets_sha256: targets,
    };
    text(&facts, collected, outcome).expect("the record fits its bound")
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
    let record = record(&kept, None, Outcome::Judged(7));
    let expected = format!(
        "{}\"samples_sha256\": \"{samples_sha256}\", \"job_sha256\": \"{}\", \"arguments\": \
         {COMMAND}, \"device\": {}, \"output_sha256\": \"{samples_sha256}\", \"status\": 0, \
         \"fio_version\": \"fio-3.32\", \"measures\": 7, \"exit\": 0}}\n",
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
    let record = record(&Collected::default(), Some(&targets), Outcome::Refused);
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
    let (workload, job) = (golden(), digits("c"));
    let held = held(&workload, &job);
    let (kept, refusal) = collected(SAMPLES, &receipt(&digits("d")));
    assert_eq!(
        refusal,
        Err("the receipt is of another output than the samples read".to_owned())
    );
    let record = record(&kept, None, Outcome::Refused);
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
    let version = |samples: &[u8]| stated(samples).0;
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
    let (workload, job) = (golden(), digits("c"));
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
    let unbound = "the receipt's arguments are not the fio command of this run for its device \
                   word and the span";
    let rows: [(&str, &str, &str); 23] = [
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
        (COMMAND, "[\"/usr/bin/fio\", 7]", unbound),
        (COMMAND, "[]", unbound),
        ("[\"/usr/bin/fio\", ", "[\"/usr/bin/fio2\", ", unbound),
        (
            "\"--filename=/proc/self/fd/0/9\"",
            "\"--filename=/proc/self/fd/0/8\"",
            unbound,
        ),
        ("\"--size=1073741824\"", "\"--size=1073741825\"", unbound),
        (
            "\"--output-format=json\"",
            "\"--output-format=terse\"",
            unbound,
        ),
        (
            "\"--output=./cell-samples\"",
            "\"--output=./cell-other\"",
            unbound,
        ),
        ("\"./cell-job\"]", "\"./cell-other\"]", unbound),
        ("\"./cell-job\"]", "\"./cell-job\", \"--loops=2\"]", unbound),
        (
            "\"path\": \"/dev/nvme1n1\"",
            "\"path\": \"/dev/nvme2n1\"",
            "the receipt is of the device \"/dev/nvme2n1\", not of KESTRIKE_CELL_DEVICE",
        ),
        (
            "\"word\": \"/proc/self/fd/0/9\"",
            "\"word\": \"/dev/nvme1n1\"",
            "the receipt's device.word \"/dev/nvme1n1\" is no /proc/self/fd/0/N of a descriptor \
             number N",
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
    let padded = good.replace("/proc/self/fd/0/9", "/proc/self/fd/0/09");
    assert_eq!(padded.matches("/proc/self/fd/0/09").count(), 2);
    assert_eq!(
        refused(&padded),
        "the receipt's device.word \"/proc/self/fd/0/09\" is no /proc/self/fd/0/N of a descriptor \
         number N",
        "a receipt whose command names its word is held to the word's one spelling"
    );
    let golden = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/measure/workload.json"),
    )
    .expect("the golden workload reads");
    assert_eq!(golden.matches("\"steady_s\": 2").count(), 1);
    let longer = golden.replacen("\"steady_s\": 2", "\"steady_s\": 3", 1);
    let longer = Workload::read(longer.as_bytes()).expect("the other workload is taken");
    let other = Held {
        workload: &longer,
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
    let rows: [(&str, &str, &str); 15] = [
        ("\"high\": 1.581", "\"high\": 1.582", form),
        ("MEASURE ", "NOTE ", "is no MEASURE line"),
        ("}\n", "}", "ends in no line feed"),
        ("}\n", "\n", "is not in the judge's form"),
        (
            "made.",
            "other.",
            "names a target of another kind than the workload's",
        ),
        ("\"made.raw-read-p50\"", "7", "is not in the judge's form"),
        (
            "made.raw-read-p50",
            "made.raw-read-\\u0070\\u0035\\u0030",
            "is not in the judge's form",
        ),
        (", \"high\": 1.581", "", "is not in the judge's form"),
        (
            "\"high\": 1.581",
            "\"high\": 1.581, \"members\": {}",
            "holds a number in another form than the judge's",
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
    let padded = refused(&first.replace("1.581", "01.581"));
    assert!(
        padded.ends_with("holds a number in another form than the judge's"),
        "{padded}"
    );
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
    let wide = rate.replacen("1258291200", "18446744073709551616", 1);
    assert_eq!(lines(wide.as_bytes(), "made", &["raw-read-rate"]), Ok(1));
    let wider = rate.replacen("1258291200", &"9".repeat(40), 1);
    let refusal = lines(wider.as_bytes(), "made", &["raw-read-rate"]).expect_err("above u128");
    assert!(
        refusal.ends_with("holds a number in another form than the judge's"),
        "{refusal}"
    );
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
    let program = format!("/{}", "w".repeat(RECORD_MAX_BYTES));
    let wide = receipt(&samples_sha256).replacen("/usr/bin/fio", &program, 1);
    let (golden, job) = (golden(), digits("c"));
    let held = Held {
        fio: &program,
        ..held(&golden, &job)
    };
    let (kept, fault) = Collected::of(Ok(SAMPLES), Ok(wide.as_bytes()), &held);
    assert_eq!(fault, Ok(()));
    let inputs = read(&complete()).expect("the inputs are read");
    let (tools, workload) = (digits("b"), digits("a"));
    let facts = Facts {
        inputs: &inputs,
        kind: "made",
        tools_sha256: &tools,
        workload_sha256: &workload,
        targets_sha256: None,
    };
    let reason =
        text(&facts, &kept, Outcome::Judged(7)).expect_err("the record is above its bound");
    assert!(
        reason.starts_with("the record of the run holds "),
        "{reason}"
    );
    assert!(reason.ends_with("bytes, above 65536"), "{reason}");
    let narrowed = refusal(&facts, &kept).expect("a refused run's record fits");
    let samples = format!("\"samples_sha256\": \"{samples_sha256}\", \"job_sha256\": null, ");
    assert!(narrowed.contains(&samples), "{narrowed}");
    assert!(
        narrowed.ends_with("\"fio_version\": null, \"measures\": 0, \"exit\": 1}\n"),
        "{narrowed}"
    );
    let version = Collected {
        fio_version: Some("w".repeat(RECORD_MAX_BYTES)),
        ..collected(SAMPLES, &receipt(&samples_sha256)).0
    };
    let narrowed = refusal(&facts, &version).expect("a refused run's record fits");
    let bound = format!(
        "\"arguments\": {COMMAND}, \"device\": {}, \"output_sha256\": \"{samples_sha256}\", \
         \"status\": 0, \"fio_version\": null, \"measures\": 0, \"exit\": 1}}\n",
        device()
    );
    assert!(narrowed.ends_with(&bound), "{narrowed}");
    let partial = text(&facts, &Collected::default(), Outcome::Judged(7));
    assert_eq!(
        partial,
        Err(
            "the record of a judged run states every member, and the run's files gave not all \
             of them"
                .to_owned()
        )
    );
    assert!(text(&facts, &Collected::default(), Outcome::Refused).is_ok());
    let whole = collected(SAMPLES, &receipt(&samples_sha256)).0;
    assert!(text(&facts, &whole, Outcome::Judged(7)).is_ok());
    let without = [
        Collected {
            samples_sha256: None,
            ..whole.clone()
        },
        Collected {
            receipt: None,
            ..whole.clone()
        },
        Collected {
            fio_version: None,
            ..whole
        },
    ];
    for (member, lacking) in without.iter().enumerate() {
        let judged = text(&facts, lacking, Outcome::Judged(7));
        assert_eq!(judged, partial, "a judged record without member {member}");
    }
}

#[test]
fn samples_that_name_another_device_than_the_receipt_s_word_leave_the_receipt_unbound() {
    let named = |name: &str| {
        format!(
            "{{\n  \"fio version\" : \"fio-3.32\",\n  \"global options\" : {{\n    \"filename\" : \
             \"{name}\"\n  }},\n  \"jobs\" : []\n}}\n"
        )
    };
    let own = named(WORD);
    let (kept, refusal) = collected(own.as_bytes(), &receipt(&sha256::hex(own.as_bytes())));
    assert_eq!(refusal, Ok(()));
    assert!(kept.receipt.is_some());
    let other = named("/proc/self/fd/0/8");
    let digest = sha256::hex(other.as_bytes());
    let (kept, refusal) = collected(other.as_bytes(), &receipt(&digest));
    assert_eq!(
        refusal,
        Err(
            "the samples' global file name \"/proc/self/fd/0/8\" is not the receipt's device word"
                .to_owned()
        )
    );
    assert_eq!(kept.receipt, None);
    assert_eq!(kept.samples_sha256.as_deref(), Some(digest.as_str()));
    assert_eq!(kept.fio_version.as_deref(), Some("fio-3.32"));
}

#[test]
fn samples_whose_global_file_name_does_not_read_leave_the_receipt_unbound() {
    let unbound = |samples: &str, fault: &str| {
        let digest = sha256::hex(samples.as_bytes());
        let (kept, refusal) = collected(samples.as_bytes(), &receipt(&digest));
        let refusal = refusal.expect_err("the samples are refused");
        assert!(refusal.starts_with(fault), "{samples}: {refusal}");
        assert_eq!(kept.receipt, None, "{samples}");
        assert_eq!(kept.samples_sha256.as_deref(), Some(digest.as_str()));
        kept.fio_version
    };
    let other = "{\"fio version\" : \"fio-3.32\", \"global options\" : {\"filename\" : \
                 \"/dev/nvme2n1\"}, \"jobs\" : []}\n";
    let noticed = format!("a line no job file of the workload predicts\n{other}");
    let version = unbound(
        &noticed,
        "the samples' global file name \"/dev/nvme2n1\" is not the receipt's device word",
    );
    assert_eq!(version.as_deref(), Some("fio-3.32"));
    let numbered = "{\"fio version\" : \"fio-3.32\", \"global options\" : {\"filename\" : 7}}\n";
    let version = unbound(numbered, "the samples' global file name is no string");
    assert_eq!(version.as_deref(), Some("fio-3.32"));
    let listed = "{\"fio version\" : \"fio-3.32\", \"global options\" : []}\n";
    let version = unbound(listed, "the samples' global options are no JSON object");
    assert_eq!(version.as_deref(), Some("fio-3.32"));
    assert_eq!(
        unbound("[1, 2, 3]\n", "the samples hold no JSON object"),
        None
    );
    let cut = "{\"fio version\" : \"fio-3.32\", \"global options\" : {\"filename\" : \"/dev/nvme";
    assert_eq!(unbound(cut, "the samples are unreadable: byte "), None);
}

#[test]
fn a_receipt_of_another_file_than_the_admission_opened_is_refused() {
    let samples_sha256 = sha256::hex(SAMPLES);
    let (workload, job) = (golden(), digits("c"));
    let block = held(&workload, &job);
    let good = receipt(&samples_sha256);
    assert!(bound(good.as_bytes(), &samples_sha256, &block).is_ok());
    let regular = good.replacen("\"type\": \"block\"", "\"type\": \"regular\"", 1);
    assert_ne!(regular, good);
    let file = Held {
        opened: Opened::Regular { dev: 5, ino: 77 },
        ..block
    };
    assert!(bound(regular.as_bytes(), &samples_sha256, &file).is_ok());
    let another = Err(
        "the receipt is of another file than the one the admission opened at KESTRIKE_CELL_DEVICE"
            .to_owned(),
    );
    for (receipt, opened) in [
        (&good, Opened::Block { rdev: 66306 }),
        (&good, Opened::Regular { dev: 5, ino: 77 }),
        (&regular, Opened::Block { rdev: 66305 }),
        (&regular, Opened::Regular { dev: 6, ino: 77 }),
        (&regular, Opened::Regular { dev: 5, ino: 78 }),
    ] {
        let held = Held { opened, ..block };
        assert_eq!(
            bound(receipt.as_bytes(), &samples_sha256, &held),
            another,
            "{opened:?}"
        );
    }
}
