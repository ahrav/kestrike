//! The command's cases: the two words' arguments, what a run writes for the fixture files, and each exit status
//! with its sentence.

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use super::{Stated, USAGE, Word, admitted, arguments, decided};
use crate::measure::bounds::COUNT_MAX;
use crate::tools::measure_raw_pair::allowance::Given;
use crate::tools::measure_raw_pair::allowance::tests::{GIVEN, given};
use crate::tools::measure_raw_pair::plan;
use crate::tools::measure_raw_pair::raw::LINE_MAX_BYTES;
use crate::tools::measure_raw_pair::raw::tests::{WORKLOAD, paced};

fn words(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// Each word takes its flags once, in any order, and a missing word or flag, another word and another flag are
/// usage faults. `lines` takes the four values of the kind's value rules as given: each is required, a rate is
/// a whole number of 1 or more and the share two whole numbers around one `/` with the second of 1 or more,
/// each written in digits alone, and the name is one byte or more; a call that lacks one of the four or gives
/// one in another form is a usage fault, with status 2. So is a peak rate under the sustained rate, where an
/// equal pair is taken, a share whose first number is out of form, a value that begins with two hyphens,
/// which the flags' reader refuses, and a value of bytes that are no UTF-8 text.
#[test]
fn each_word_takes_its_flags_and_another_form_is_a_usage_fault() {
    let plan = arguments(&words(&["plan", "--workload", "w.json"]));
    assert_eq!(plan, Ok((Word::Plan, PathBuf::from("w.json"))));
    let files = [
        "lines",
        "--wire",
        "b",
        "--reference",
        "h",
        "--volume",
        "a",
        "--workload",
        "w",
    ];
    let passed = [&files[..], &GIVEN].concat();
    let word = Word::Lines {
        volume: PathBuf::from("a"),
        wire: PathBuf::from("b"),
        reference: PathBuf::from("h"),
        given: given(),
        record: None,
        stated: Stated::default(),
    };
    assert_eq!(arguments(&words(&passed)), Ok((word, PathBuf::from("w"))));
    let recorded = [&passed[..], &["--record", "r.json"]].concat();
    let Ok((Word::Lines { record, .. }, _)) = arguments(&words(&recorded)) else {
        panic!("the record's flag is taken");
    };
    assert_eq!(record, Some(PathBuf::from("r.json")));
    // Other values than the cases' move each member: the tool holds none of them.
    let other = [
        "--rule",
        "another rule",
        "--share",
        "0/7",
        "--peak-bits-per-s",
        "18446744073709551615",
        "--sustained-bits-per-s",
        "1",
    ];
    let Ok((Word::Lines { given: taken, .. }, _)) =
        arguments(&words(&[&files[..], &other].concat()))
    else {
        panic!("the four values are taken in any order");
    };
    let stated = Given {
        sustained_bits: 1,
        peak_bits: u64::MAX,
        share: (0, 7),
        rule: "another rule".to_owned(),
    };
    assert_eq!(taken, stated);
    let faults: [(&[&str], &str); 8] = [
        (&[], "the word is missing"),
        (&["tape", "--workload", "w"], "unknown word \"tape\""),
        (&["plan"], "--workload is missing"),
        (
            &["lines", "--workload", "w", "--volume", "a", "--wire", "b"],
            "--reference is missing",
        ),
        (
            &["lines", "--workload", "w", "--wire", "b"],
            "--volume is missing",
        ),
        (
            &["lines", "--workload", "w", "--volume", "a"],
            "--wire is missing",
        ),
        (
            &["lines", "--volume", "a", "--wire", "b", "--reference", "h"],
            "--workload is missing",
        ),
        (
            &["plan", "--workload", "w", "--seed", "3"],
            "unknown argument \"--seed\"",
        ),
    ];
    for (args, reason) in faults {
        let fault = arguments(&words(args)).expect_err("a usage fault");
        assert!(fault.contains(reason), "{args:?}: {fault}");
        assert_eq!(
            decided("linux", "aarch64", &words(args)).unwrap_err().0,
            2,
            "{args:?}"
        );
    }
    // A call without one of the four values, and one that gives a value in another form.
    let digits = "takes a whole number of 1 or more, in digits alone";
    let halves =
        "--share takes two whole numbers around one /, in digits alone, the second of 1 or more";
    for (flag, value, reason) in [
        ("--sustained-bits-per-s", None, "is missing"),
        ("--peak-bits-per-s", None, "is missing"),
        ("--share", None, "is missing"),
        ("--rule", None, "is missing"),
        ("--sustained-bits-per-s", Some("0"), digits),
        ("--sustained-bits-per-s", Some("+3750000000"), digits),
        ("--peak-bits-per-s", Some("015000000000"), digits),
        ("--peak-bits-per-s", Some("18446744073709551616"), digits),
        ("--peak-bits-per-s", Some("15e9"), digits),
        ("--share", Some("1/0"), halves),
        ("--share", Some("1"), halves),
        ("--share", Some("1/20/3"), halves),
        ("--share", Some("0.05"), halves),
        ("--share", Some("1/+20"), halves),
        ("--share", Some("+1/20"), halves),
        ("--share", Some("01/20"), halves),
        (
            "--peak-bits-per-s",
            Some("3749999999"),
            "takes a rate no lower than the sustained rate, and 3749999999 stands under 3750000000",
        ),
        (
            "--rule",
            Some(""),
            "--rule takes a name of one byte or more",
        ),
    ] {
        let mut args: Vec<&str> = files.to_vec();
        for pair in GIVEN.chunks(2) {
            match (pair[0] == flag, value) {
                (false, _) => args.extend(pair),
                (true, Some(value)) => args.extend([flag, value]),
                (true, None) => {}
            }
        }
        let fault = arguments(&words(&args)).expect_err("a usage fault");
        assert!(
            fault.starts_with(flag) && fault.contains(reason),
            "{args:?}: {fault}"
        );
        let ended = decided("linux", "aarch64", &words(&args));
        assert_eq!(ended.unwrap_err().0, 2, "{args:?}");
    }
    // A peak rate equal to the sustained rate is taken.
    let level = [
        "--sustained-bits-per-s",
        "3750000000",
        "--peak-bits-per-s",
        "3750000000",
        "--share",
        "1/20",
        "--rule",
        "level",
    ];
    let Ok((Word::Lines { given: taken, .. }, _)) =
        arguments(&words(&[&files[..], &level].concat()))
    else {
        panic!("a peak rate equal to the sustained rate is taken");
    };
    assert_eq!(
        (taken.sustained_bits, taken.peak_bits),
        (3_750_000_000, 3_750_000_000)
    );
    // A value that begins with two hyphens is refused by the flags' reader, a rule's name among them, and a
    // value of bytes that are no UTF-8 text is no text.
    let mut hyphens = words(&passed);
    *hyphens.last_mut().expect("the rule's name") = "--named".into();
    let mut bytes = words(&passed);
    *bytes.last_mut().expect("the rule's name") = OsString::from_vec(vec![0xff]);
    for (args, reason) in [
        (hyphens, "\"--rule\" takes a value"),
        (bytes, "--rule takes a text of UTF-8 bytes"),
    ] {
        assert_eq!(arguments(&args), Err(reason.to_owned()));
        assert_eq!(decided("linux", "aarch64", &args).unwrap_err().0, 2);
    }
    let bounds = format!("at most {LINE_MAX_BYTES} bytes and a part at most {COUNT_MAX} rows");
    let usage: Vec<&str> = USAGE.split_whitespace().collect();
    assert!(
        usage.join(" ").contains(&bounds),
        "the usage states the reader's two bounds"
    );
    let other = decided("macos", "aarch64", &words(&["plan", "--workload", "w"]));
    assert_eq!(
        other.unwrap_err(),
        (
            2,
            "the tool runs on 64-bit Linux for x86-64 and aarch64 alone".to_owned()
        ),
        "ahead of the arguments"
    );
}

/// `lines` takes two words more, each optional and each in one form: `--page-lines first-unit-form`, by
/// which an order names the volume's file as the first unit's form, and `--purpose pilot`, by which it
/// states a pilot. A call that leaves both out states neither, a call states either alone or both, in
/// either order behind the other flags, and another value of either flag is a usage fault at status 2 that
/// names the flag and its one word, the other flag's word and a word of another case among the values.
#[test]
fn the_two_words_of_a_pilot_are_taken_in_one_form_each() {
    let files = [
        "lines",
        "--wire",
        "b",
        "--reference",
        "h",
        "--volume",
        "a",
        "--workload",
        "w",
    ];
    let passed = |extra: &[&str]| words(&[&files[..], &GIVEN, extra].concat());
    let stated = |extra: &[&str]| match arguments(&passed(extra)) {
        Ok((Word::Lines { stated, .. }, _)) => Ok(stated),
        Ok(other) => panic!("{other:?} is no call of lines"),
        Err(fault) => Err(fault),
    };
    let said = |first_unit: bool, pilot: bool| Ok(Stated { first_unit, pilot });
    assert_eq!(stated(&[]), said(false, false));
    assert_eq!(
        stated(&["--page-lines", "first-unit-form"]),
        said(true, false)
    );
    assert_eq!(stated(&["--purpose", "pilot"]), said(false, true));
    assert_eq!(
        stated(&["--purpose", "pilot", "--page-lines", "first-unit-form"]),
        said(true, true)
    );
    let form = "--page-lines takes the word first-unit-form";
    let purpose = "--purpose takes the word pilot";
    for (flag, value, reason) in [
        ("--page-lines", "stateless", form),
        ("--page-lines", "first-unit", form),
        ("--page-lines", "pilot", form),
        ("--purpose", "ceiling", purpose),
        ("--purpose", "first-unit-form", purpose),
        ("--purpose", "Pilot", purpose),
    ] {
        assert_eq!(stated(&[flag, value]), Err(reason.to_owned()), "{value}");
        // Through the command the fault is a usage fault; the sentence is held above, where no target
        // stands ahead of the words.
        let fault = decided("linux", "aarch64", &passed(&[flag, value]));
        assert_eq!(fault.unwrap_err().0, 2, "{value}");
    }
}

/// `plan` writes the plan of a workload file, and a workload file that is missing or reads as no workload ends
/// the run at status 1 with a sentence that names its path and says why. The case writes no file: it reads the
/// made workload and the made samples file of the measure cases, which the checkout tracks, and a path that
/// holds no entry. The case reads files, which the tool reads on its supported targets alone.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn a_run_writes_the_plan_and_an_unread_or_refused_workload_exits_1() {
    let plan = |name: &str| {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/measure");
        let path = path.join(name);
        let mut args = words(&["plan", "--workload"]);
        args.push(path.clone().into());
        let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
        let written = decided(os, arch, &args);
        (path, written.map(|(text, ..)| text))
    };
    let (_, written) = plan("workload.json");
    let made = "object_bytes 4096 1048576
metadata_bytes 64 256
population_objects 8
volume_gib 1
concurrency 2
steady_s 2
saturation_s 1
raw_flush false
";
    assert_eq!(written.as_deref(), Ok(made));
    for (name, reason) in [
        ("absent.json", "No such file or directory (os error 2)"),
        ("samples.jsonl", "byte 138: bytes behind the value"),
    ] {
        let (path, refused) = plan(name);
        assert_eq!(refused, Err((1, format!("{path:?}: {reason}"))), "{name}");
    }
}

/// A workload is admitted where the workload reader takes its bytes and its open part holds no more rows than a
/// part of a raw samples file may: the fixture workload is admitted and planned, one of exactly 33,554,432 open
/// rows is admitted, and one of a row more is refused with the sentence the run prints behind the file's path.
/// Both rates stand under the rate's ceiling, 8,192 a second for 4,096 seconds and 12,153 for 2,761.
/// Bytes that are no workload are refused with the workload reader's sentence, and a flag given twice is a usage
/// fault with its sentence.
#[test]
fn a_workload_is_admitted_up_to_the_rows_of_a_part() {
    let fixture = admitted(WORKLOAD.as_bytes()).expect("the fixture workload is admitted");
    let text = plan::text(&fixture);
    assert!(text.starts_with("object_bytes 8192 15743 241011 8076\n"));
    assert!(text.ends_with("saturation_s 1\nraw_flush false\n"));
    assert_eq!(text.lines().count(), 8);
    let most = admitted(paced(8_192, 4_096).as_bytes());
    let most = most.expect("an open part of 33,554,432 rows is admitted");
    assert_eq!(
        (most.requests_per_second(), most.steady_s()),
        (8_192, 4_096)
    );
    assert!(plan::text(&most).contains("\nsteady_s 4096\n"));
    let over = admitted(paced(12_153, 2_761).as_bytes()).map(|_| ());
    let sentence = "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw \
                    samples file holds at most 33554432";
    assert_eq!(over, Err(sentence.to_owned()));
    let empty = admitted(b"{}").map(|_| ());
    assert_eq!(empty, Err("kind: the key is missing".to_owned()));
    let twice = words(&["plan", "--workload", "w", "--workload", "w"]);
    assert_eq!(arguments(&twice), Err("\"--workload\" repeats".to_owned()));
    assert_eq!(decided("linux", "aarch64", &twice).unwrap_err().0, 2);
}

/// The cases of `lines`, which read files: the tool reads a file on its supported targets alone.
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod on_files {
    use std::ffi::OsString;
    use std::fs;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::words;
    use crate::heap::limited;
    use crate::measure::reader::{Value, parse};
    use crate::measure::sha256;
    use crate::measure::workload::Workload;
    use crate::paths::tests::Scratch;
    use crate::restart::{rerun, started_again};
    use crate::tools::measure_raw_pair::allowance::tests::{GIVEN, given};
    use crate::tools::measure_raw_pair::command::{
        Reference, Stated, USAGE, decided, judged, ran, recorded, stored,
    };
    use crate::tools::measure_raw_pair::derive::tests::{lost, printed as unmarked};
    use crate::tools::measure_raw_pair::raw::tests::{
        COMMIT, PATCHES, WORKLOAD, armed, bound, held_open, overdue, paged, plan_text, samples,
        samples_at, serial, silent, silent_from, tape_sha256, unstated, workload,
    };
    use crate::tools::measure_raw_pair::raw::{
        Opened, QUEUE, QUEUE_PER_OBJECT, SPAN_GIB_MAX, Which,
    };

    /// The two forms of the fixture pair's volume's file, by whether it holds its page lines: the file with
    /// no page line, and the file with both readings of the statistics page at every part.
    const FORMS: [bool; 2] = [false, true];

    /// A scratch directory with the fixture workload and both fixture files of seed 3, and beside them the
    /// reference the fixture files meet, their commit and their patch set, under the name `reference`. The
    /// volume's file is the one [`laid`] gives for `lined`.
    fn planted(label: &str, lined: bool) -> (Scratch, [PathBuf; 3]) {
        let form = if lined { "lined" } else { "plain" };
        let scratch = Scratch::new(&format!("{label}-{form}"));
        let paths =
            ["workload.json", "volume.samples", "wire.samples"].map(|name| scratch.0.join(name));
        put(&paths[0], WORKLOAD);
        put(&paths[1], &laid(Which::Volume, lined));
        put(&paths[2], &laid(Which::Wire, lined));
        put(&scratch.0.join("reference"), &stated(COMMIT, PATCHES));
        (scratch, paths)
    }

    /// `text`, a fixture file of `which` with no page line, in the form `lined`: for `lined` the volume's
    /// file gains both readings of the statistics page at every part, each one that returned a page, as
    /// [`paged`] writes them. The wire's file holds no page line in either form.
    fn formed(which: Which, lined: bool, text: String) -> String {
        match (which, lined) {
            (Which::Volume, true) => paged(&text),
            _ => text,
        }
    }

    /// The text that [`planted`] lays for the file of `which` in the form `lined`. A wrong file that a case
    /// makes from this text with one member exchanged differs from the file of the pair that is taken in
    /// that member alone, and holds its page lines where that file does.
    fn laid(which: Which, lined: bool) -> String {
        formed(which, lined, samples(which, 3))
    }

    /// `lines` with the mark `no_page_lines` at the number 1 as the one member of each line's `members`,
    /// behind its `high`.
    fn marked(lines: &str) -> String {
        let marked = |line: &str| {
            let body = line.strip_suffix('}').expect("a line ends its object");
            format!("{body}, \"members\": {{\"no_page_lines\": 1}}}}\n")
        };
        lines.lines().map(marked).collect()
    }

    /// The seven lines that the command prints of the fixture pair as [`planted`] lays it for `lined`: the
    /// lines that the derivation's case computes by hand, [`unmarked`], for the pair whose volume's file
    /// holds its page lines, and each of those lines [`marked`] for the pair whose volume's file holds none.
    fn printed(lined: bool) -> String {
        match lined {
            true => unmarked(),
            false => marked(&unmarked()),
        }
    }

    /// The count of the sentences that a run over the fixture pair of the form `lined` prepares ahead of its
    /// lines: one on each file's rows and the reference, and for the volume's file with no page line the
    /// sentence on it.
    fn ahead(lined: bool) -> usize {
        if lined { 3 } else { 4 }
    }

    /// The sentence that a run whose volume's file, at `volume`, holds no page line prepares for standard
    /// error: it names the file and the mark that each line of the pair carries.
    fn unpaged(volume: &Path) -> String {
        format!(
            "measure-raw-pair: {volume:?}: the file holds no page line, so each line of it carries the mark \
             no_page_lines, which a measure-compare that knows the mark turns away"
        )
    }

    /// `paths` with the volume's file exchanged for the fixture's with both readings of the statistics
    /// page at every part, each one that returned a page, as [`paged`] writes them, under the name `name`
    /// beside the workload: the pair whose lines carry no mark.
    fn with_page_lines(paths: &[PathBuf; 3], name: &str) -> [PathBuf; 3] {
        let mut lined = paths.clone();
        lined[1] = paths[0].with_file_name(name);
        put(&lined[1], &laid(Which::Volume, true));
        lined
    }

    /// Writes a case's own file `text` at `path`, and panics ahead of the write where the test process's
    /// soft file size limit is below its length: a write past the limit would end the whole test executable
    /// by SIGXFSZ in the place of failing the one case. The check is of a case's fixture alone, and covers
    /// no file that the command writes.
    fn put(path: &Path, text: &str) {
        crate::fixtures::fits(text.len()).expect("the soft RLIMIT_FSIZE admits the fixture file");
        fs::write(path, text).expect("the fixture file is written");
    }

    /// The text of a reference file for `commit` and its patch set's digest `patches`.
    fn stated(commit: &str, patches: &str) -> String {
        format!("{commit} {patches}\n")
    }

    /// The reference the fixture files meet.
    fn reference() -> Reference {
        Reference::read(stated(COMMIT, PATCHES).as_bytes()).expect("the fixture's reference")
    }

    /// Whether `path` names no entry: the lookup follows no link and ends at `NotFound`. A link that points
    /// nowhere is an entry, and a lookup that ends at another error tells nothing of one.
    fn absent(path: &Path) -> bool {
        let found = fs::symlink_metadata(path);
        found.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    }

    /// The words of `lines` over `paths`, with the reference file beside the workload's, `reference`.
    fn lines(paths: &[PathBuf; 3], record: Option<&Path>) -> Vec<OsString> {
        let mut args = words(&["lines", "--workload"]);
        args.push(paths[0].clone().into());
        args.push("--volume".into());
        args.push(paths[1].clone().into());
        args.push("--wire".into());
        args.push(paths[2].clone().into());
        args.push("--reference".into());
        args.push(paths[0].with_file_name("reference").into());
        args.extend(words(&GIVEN));
        if let Some(record) = record {
            args.push("--record".into());
            args.push(record.into());
        }
        args
    }

    /// The run of the words `args` on a supported target: its exit status, what it wrote to standard output
    /// and what it wrote to standard error, each captured whole.
    fn captured(args: &[OsString]) -> (u8, String, String) {
        let (mut out, mut err) = (String::new(), Vec::new());
        let written = |text: &str| {
            out.push_str(text);
            Ok(())
        };
        let status = ran(decided("linux", "aarch64", args), written, &mut err);
        let err = String::from_utf8(err).expect("the sentences are UTF-8");
        (status, out, err)
    }

    /// `plan` writes the workload's plan, and `lines` the seven lines of the fixture files with one note for each
    /// file's rows that count for no measure and, last of the notes ahead of the lines, the reference; behind
    /// the lines stand its observations, the arrival's form of the volume's open part and, behind
    /// that, the slot time that the rows of each of the wire's four rate parts occupied; and, with
    /// `--record`, the record for the path it names: the record is made only where the run asks for it. A record
    /// is created at a path that holds no entry alone, and one that is not created ends at status 1, a path under
    /// no directory among the causes. The arrival's form is one sentence on what it is and one for each of the
    /// fixture's four body sizes, in the classes' order: the counts of a size's four forms are its class's reads
    /// of the tape, 472, 577, 690 and 472, none of which ended otherwise; the tape's first row is a read of the
    /// second class, which lasts 2,000 microseconds from its intended send and 1,998 from its start, and is the
    /// one read with no predecessor; and each fixture row starts 2 microseconds behind its intended send. The
    /// four sentences of the wire's rate parts stand in the file's order behind the arrival's form, last of
    /// the observations: each fixture part holds its rows at equal gaps over its second, each row for half its gap,
    /// so each part's rows occupied 500,000 microseconds of its depth, 1 or 4, times 1,000,000.
    ///
    /// What `lines` writes is held for the fixture pair of each form, [`written`]: the pair whose volume's
    /// file holds its page lines gives the seven lines with no mark and three notes, and the pair whose
    /// volume's file holds none gives each of the seven with the mark and, ahead of the reference, the
    /// sentence on that file. The pair of the workload's second seed is laid in the same form.
    #[test]
    fn a_run_writes_the_plan_or_the_seven_lines_with_their_notes_and_the_record() {
        let (_scratch, paths) = planted("raw-pair-planned", false);
        let mut plan = words(&["plan", "--workload"]);
        plan.push(paths[0].clone().into());
        let (text, [notes, observed], record) = decided("linux", "x86_64", &plan).unwrap();
        assert!(
            text.starts_with("object_bytes 8192 15743 241011 8076\n")
                && text.ends_with("raw_flush false\n")
        );
        let sentences = notes.len() + observed.len();
        assert_eq!((text.lines().count(), sentences, record), (8, 0, None));
        FORMS.into_iter().for_each(written);
    }

    /// What `lines` writes of the fixture pair of the form `lined`, as the case above states it.
    fn written(lined: bool) {
        let (scratch, paths) = planted("raw-pair-written", lined);
        let (text, [notes, observed], record) =
            decided("linux", "aarch64", &lines(&paths, None)).unwrap();
        assert_eq!(
            text,
            printed(lined),
            "the seven lines the derivation's case computes by hand"
        );
        assert_eq!(
            (notes.len(), observed.len(), record),
            (ahead(lined), 9, None)
        );
        assert!(notes[0].starts_with("volume: ") && notes[1].starts_with("wire: "));
        assert!(observed[0].starts_with("arrival: the volume's open part by body size, "));
        let sizes = [(8192, 472), (15743, 577), (241_011, 690), (8076, 472)];
        for (note, (body, reads)) in observed[1..].iter().zip(sizes) {
            let figures = note.strip_prefix(&format!("arrival: {body} bytes: "));
            let figures = figures.unwrap_or_else(|| panic!("{note}"));
            let counted: usize = figures
                .split("; ")
                .filter_map(|form| form.split_once(" hits, median "))
                .map(|(form, _)| form.rsplit_once(' ').unwrap().1.parse::<usize>().unwrap())
                .sum();
            assert_eq!(counted, reads, "{note}");
            let first = match body {
                15743 => "first or with an unknown predecessor 1 hits, median 1998 us; ",
                _ => "first or with an unknown predecessor 0 hits, median none; ",
            };
            let tail = "; ended otherwise 0; lag of a start behind its intended time, median 2 us, p99 2 us, greatest 2 us";
            assert!(figures.contains(first) && figures.ends_with(tail), "{note}");
        }
        let parts = [("hit-1", 1), ("hit", 4), ("fill-1", 1), ("fill", 4)];
        for (note, (name, depth)) in observed[5..].iter().zip(parts) {
            let opening = format!(
                "slots: the wire's part {name}: 500000 of {depth} times 1000000 slot-microseconds occupied "
            );
            assert!(note.starts_with(&opening), "{note}");
        }
        let named = format!("reference: the commit {COMMIT} with the patch set {PATCHES}");
        assert_eq!(
            notes[ahead(lined) - 1],
            named,
            "the reference stands last of the notes ahead of the lines"
        );
        if !lined {
            assert_eq!(
                format!("measure-raw-pair: {}", notes[2]),
                unpaged(&paths[1]),
                "the sentence on the volume's file with no page line stands ahead of the reference"
            );
        }
        let output = judged(
            &workload(),
            &paths[1],
            &paths[2],
            &reference(),
            &given(),
            Stated::default(),
            true,
        )
        .unwrap();
        assert_eq!(
            (&output.lines, &output.notes, &output.observed),
            (&text, &notes, &observed)
        );
        let unasked = judged(
            &workload(),
            &paths[1],
            &paths[2],
            &reference(),
            &given(),
            Stated::default(),
            false,
        )
        .unwrap();
        assert_eq!(
            (
                unasked.lines,
                unasked.notes,
                unasked.observed,
                unasked.record
            ),
            (text, notes, observed, None),
            "the same lines and notes, and no record where the run asks for none"
        );
        let held = output.record.expect("the record the run asks for");
        let path = scratch.0.join("record.json");
        let (_, _, record) = decided("linux", "aarch64", &lines(&paths, Some(&path))).unwrap();
        assert_eq!(record, Some((path.clone(), held.clone())));
        let headers = r#"{"kind":"io2","volume":{"header":{"raw":"volume","#;
        assert!(
            held.starts_with(headers),
            "the volume's file under the volume's name"
        );
        for (which, name) in [
            (Which::Volume, "volume-5.samples"),
            (Which::Wire, "wire-5.samples"),
        ] {
            put(
                &scratch.0.join(name),
                &formed(which, lined, samples(which, 5)),
            );
        }
        let other = judged(
            &workload(),
            &scratch.0.join("volume-5.samples"),
            &scratch.0.join("wire-5.samples"),
            &reference(),
            &given(),
            Stated::default(),
            false,
        );
        assert_eq!(
            other.unwrap().lines.lines().count(),
            7,
            "the workload's second seed"
        );
        assert_eq!(recorded(&path, &held), Ok(()));
        assert_eq!(fs::read_to_string(&path).unwrap(), held);
        let (status, reason) = recorded(&path, "{}\n").unwrap_err();
        assert!(
            status == 1 && reason.contains("the record is not created"),
            "{reason}"
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            held,
            "the record keeps its bytes"
        );
        let under = scratch.0.join("no-directory").join("record.json");
        let (status, reason) = recorded(&under, &held).unwrap_err();
        assert!(
            status == 1 && reason.contains("the record is not created"),
            "{reason}"
        );
        assert!(absent(&under));
    }

    /// The variable that names a start of this file's case of the record's mode to its child.
    const MODE_CHILD: &str = "KESTRIKE_TOOLS_RAW_PAIR_RECORD_MODE_CHILD";

    /// The record is created with the mode 0644 whatever the umask leaves of a default mode: no group and no
    /// other account is given write on it. A umask is process-wide, so the case runs again in a child that
    /// `/bin/sh` starts behind `umask 0`, where a record created with the default mode would hold 0666, and
    /// asserts the mode there. A default ACL of the scratch directory would filter the record's mode in the
    /// umask's place, so the child clears that list ahead of the record: the umask of 0 then decides.
    #[test]
    fn the_record_is_created_with_no_write_bit_of_the_group_or_of_others() {
        const NAME: &str = "the_record_is_created_with_no_write_bit_of_the_group_or_of_others";
        if started_again(MODE_CHILD).is_none() {
            let scratch = Scratch::new("raw-pair-mode-parent");
            let mut command = Command::new("/bin/sh");
            command
                .arg("-c")
                .arg("umask 0 && exec \"$0\" \"$@\"")
                .arg(std::env::current_exe().expect("the test executable resolves"))
                .current_dir(&scratch.0);
            return rerun(command, module_path!(), NAME, MODE_CHILD);
        }
        let scratch = Scratch::new("raw-pair-mode");
        crate::paths::tests::clear_default_list(&scratch.0);
        let path = scratch.0.join("record.json");
        assert_eq!(recorded(&path, "{}\n"), Ok(()));
        let held = fs::metadata(&path).expect("the record's entry");
        assert_eq!(
            held.permissions().mode() & 0o7777,
            0o644,
            "the record's mode under a umask of 0"
        );
    }

    /// A record whose bytes are written and whose sync returns an error is not written whole, and ends the run
    /// at status 3 with the record's path in its sentence: the write end of a pipe takes the text and takes no
    /// sync. The pipe's other end reads the record's bytes whole, so the text was written ahead of the sync
    /// that failed.
    #[test]
    fn a_record_that_takes_its_bytes_and_no_sync_is_not_written_whole() {
        let (mut reader, writer) = io::pipe().expect("a pipe is made");
        let named = Path::new("record.json");
        let refused = stored(named, fs::File::from(OwnedFd::from(writer)), "{}\n");
        let (status, reason) = refused.expect_err("the sync's error is the record's");
        assert_eq!(
            status, 3,
            "a record that is not synced is not written whole"
        );
        let sentence = "\"record.json\": the record is not written whole: ";
        assert!(reason.starts_with(sentence), "{reason}");
        let mut written = String::new();
        io::Read::read_to_string(&mut reader, &mut written).expect("the pipe reads to its end");
        assert_eq!(written, "{}\n", "the bytes stand ahead of the sync");
        let scratch = Scratch::new("raw-pair-stored");
        let path = scratch.0.join("record.json");
        let file = fs::File::create_new(&path).unwrap();
        assert_eq!(stored(&path, file, "{}\n"), Ok(()));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{}\n");
    }

    /// What a run of `lines` writes on accepted files, in its order: the notes on standard error, the record at
    /// its path, then the seven lines on standard output and, behind them on standard error, the observations,
    /// at status 0. At a record path that holds an entry the
    /// run ends at status 1 with the notes, its sentence and the observations on standard error, standard
    /// output unwritten and the
    /// entry's bytes kept. Where standard output takes no write the run ends at status 3 with the record written
    /// whole, and its sentence stands between the notes and the observations. A usage fault ends at status 2
    /// with the usage behind its sentence. The record that the run writes states the paired figures ahead of
    /// the reference, for the fixture pair with every position paired and none left out, and the usage
    /// states the member, its rule and what a row leaves out. What the run writes is held for the fixture pair
    /// of each form, [`ordered`], with three notes for the pair whose volume's file holds its page lines and
    /// four for the pair whose volume's file holds none; the usage fault and the usage's sentences read no
    /// file of a pair.
    #[test]
    fn a_run_of_lines_writes_its_notes_then_the_record_then_the_lines() {
        FORMS.into_iter().for_each(ordered);
        for sentence in [
            "Ahead of reference the record states, under paired, one figure over both files for each of \
             the five latency rows, which no MEASURE line and no bound reads.",
            "The pairing is by the tape's position, and by states that rule's word, tape-position",
            "left_out, the count of the row's positions left out, which are each position whose row did \
             not end ok in one file or in both and each position that the volume's file does not hold",
            "A held read is no row, stands at no position and enters neither count.",
            "an object of reason, the word row-count, and the two counts, volume_rows and positions",
            "each row leaves out every position it counts and each figure is null",
            "lines refuses a volume's file of another count ahead of the record, so a record that it \
             writes states unpaired as null",
            "The reads of a run that wrote nothing ran with no write beside them, so a pair of such a \
             run states figures of another run than a pair whose volume's file holds every row, in the \
             hits' rows as well: the volume's header names the arm under reads_only, and the figures \
             of the two are never pooled",
        ] {
            assert!(usage().contains(sentence), "the usage states: {sentence}");
        }
        let mut err = Vec::new();
        let fault = decided("linux", "aarch64", &words(&["lines"]));
        let status = ran(fault, |_| panic!("a usage fault writes no text"), &mut err);
        let err = String::from_utf8(err).unwrap();
        assert_eq!(status, 2);
        assert!(
            err.starts_with("measure-raw-pair: ") && err.ends_with(&format!("{USAGE}\n")),
            "{err}"
        );
    }

    /// What a run of `lines` writes of the fixture pair of the form `lined`, in its order, as the case
    /// above states it.
    fn ordered(lined: bool) {
        let (scratch, paths) = planted("raw-pair-ran", lined);
        let run = |record: &Path, out: &mut String, fails: bool| {
            let mut err = Vec::new();
            let outcome = decided("linux", "aarch64", &lines(&paths, Some(record)));
            let written = |text: &str| match fails {
                true => Err(io::Error::other("no write")),
                false => {
                    out.push_str(text);
                    Ok(())
                }
            };
            let status = ran(outcome, written, &mut err);
            (
                status,
                String::from_utf8(err).expect("the sentences are UTF-8"),
            )
        };
        let expected = judged(
            &workload(),
            &paths[1],
            &paths[2],
            &reference(),
            &given(),
            Stated::default(),
            true,
        )
        .unwrap();
        let held = expected.record.expect("the record the run asks for");
        let said = |sentences: &[String]| -> String {
            let said = sentences.iter();
            said.map(|note| format!("measure-raw-pair: {note}\n"))
                .collect()
        };
        let (notes, observed) = (said(&expected.notes), said(&expected.observed));
        let fresh = scratch.0.join("record.json");
        let mut out = String::new();
        assert_eq!(
            run(&fresh, &mut out, false),
            (0, format!("{notes}{observed}"))
        );
        assert_eq!(out, printed(lined));
        assert_eq!(fs::read_to_string(&fresh).unwrap(), held);
        let paired = ",\"paired\":{\"by\":\"tape-position\",\"unpaired\":null,\"rows\":{\
                      \"hit-latency-p50\":{\"us\":7268,\"paired\":2211,\"left_out\":0},";
        let closing =
            "\"fill-latency-p99\":{\"us\":16343,\"paired\":789,\"left_out\":0}}},\"reference\":{";
        assert!(held.contains(paired) && held.contains(closing), "{held}");
        assert_eq!(
            (notes.lines().count(), observed.lines().count()),
            (ahead(lined), 9)
        );
        assert!(
            !notes.contains("MEASURE") && !observed.contains("MEASURE"),
            "no line on standard error"
        );
        let occupied = scratch.0.join("occupied.json");
        fs::write(&occupied, "an entry\n").unwrap();
        let mut out = String::new();
        let (status, err) = run(&occupied, &mut out, false);
        assert_eq!((status, out.as_str()), (1, ""));
        let sentence = format!("measure-raw-pair: {occupied:?}: the record is not created: ");
        assert!(
            err.starts_with(&notes)
                && err[notes.len()..].starts_with(&sentence)
                && err.ends_with(&observed),
            "{err}"
        );
        assert_eq!(err.lines().count(), ahead(lined) + 10);
        assert_eq!(fs::read_to_string(&occupied).unwrap(), "an entry\n");
        let unwritten = scratch.0.join("unwritten.json");
        let mut out = String::new();
        let (status, err) = run(&unwritten, &mut out, true);
        assert_eq!((status, out.as_str()), (3, ""));
        assert_eq!(
            err,
            format!(
                "{notes}measure-raw-pair: the output is not written whole: no write\n{observed}"
            )
        );
        assert_eq!(
            fs::read_to_string(&unwritten).unwrap(),
            held,
            "the record stands whole ahead of the lines"
        );
    }

    /// An input that is unread or refused ends the run at status 1 with a sentence that names its path: a workload
    /// file that is missing or reads as no workload, a samples file that is missing, that is no regular file, that
    /// stands at the other file's flag or that differs from the tape, and two files of two seeds. A samples path
    /// that names no regular file is refused by its name, ahead of any open of it. A volume's file whose first
    /// row's intended time is moved off the tape is refused at that row: at line 3 of the file with no page
    /// line, and at line 6 of the file with both readings of the statistics page at every part, where the
    /// three lines of the open part's open reading stand ahead of the part's opening line.
    ///
    /// The case runs over the fixture pair of each form, [`turned_down`]: the wire's file with a row off the tape,
    /// the wire's file of another seed and the wire's file of another commit each stand beside the volume's
    /// file of that form, and the pair with each stamp as the tape gives it is the control and gives its
    /// seven lines. A workload that is absent or reads as none ends the run ahead of every read of a samples
    /// file and is held once.
    #[test]
    fn an_input_unread_or_refused_exits_1_with_a_sentence_that_names_its_path() {
        FORMS.into_iter().for_each(turned_down);
    }

    /// The inputs that are unread or refused beside, or in, the volume's file of the form `lined`, as the
    /// case above states them.
    fn turned_down(lined: bool) {
        let (scratch, paths) = planted("raw-pair-refused", lined);
        let refusal = |paths: &[PathBuf; 3]| {
            let (status, reason) = decided("linux", "aarch64", &lines(paths, None)).unwrap_err();
            assert_eq!(status, 1, "{reason}");
            reason
        };
        let with = |at: usize, name: &str, text: Option<&str>| {
            let mut changed = paths.clone();
            changed[at] = scratch.0.join(name);
            if let Some(text) = text {
                fs::write(&changed[at], text).unwrap();
            }
            changed
        };
        let named = |path: &Path, rest: &str| format!("{path:?}: {rest}");
        // A workload that is absent or reads as none ends the run ahead of every read of a samples file: it
        // is held once, in the run over the file with no page line.
        if !lined {
            let missing = with(0, "no-workload.json", None);
            assert!(refusal(&missing).starts_with(&named(&missing[0], "")));
            let empty = with(0, "empty.json", Some("{}"));
            assert!(refusal(&empty).starts_with(&named(&empty[0], "")));
            let mut plan = words(&["plan", "--workload"]);
            plan.push(missing[0].clone().into());
            assert_eq!(decided("linux", "aarch64", &plan).unwrap_err().0, 1);
        }
        let unread = with(2, "no-wire.samples", None);
        assert!(refusal(&unread).starts_with(&named(&unread[2], "")));
        let directory = scratch.0.join("a-directory");
        fs::create_dir(&directory).unwrap();
        for at in [1, 2] {
            let mut held = paths.clone();
            held[at] = directory.clone();
            assert_eq!(
                refusal(&held),
                named(&directory, "the path names no regular file"),
                "the path is refused, and no opened file"
            );
        }
        let swapped = [paths[0].clone(), paths[2].clone(), paths[1].clone()];
        assert_eq!(
            refusal(&swapped),
            named(&swapped[1], "line 1: is no header of the volume's samples")
        );
        let moved = samples(Which::Wire, 3).replacen("[1000,1002,", "[1001,1002,", 1);
        let differs = with(2, "moved.samples", Some(&moved));
        assert_eq!(
            refusal(&differs),
            named(
                &differs[2],
                "line 3: is intended at 1001, and the tape gives 1000"
            )
        );
        // The same stamp moved in the volume's file: the header and the part's opening line stand ahead of the
        // row, and in the file with its page lines the three lines of the open part's open reading as well.
        let line = if lined { 6 } else { 3 };
        let moved = laid(Which::Volume, lined).replacen("[1000,1002,", "[1001,1002,", 1);
        let differs = with(1, "moved-volume.samples", Some(&moved));
        assert_eq!(
            refusal(&differs),
            named(
                &differs[1],
                &format!("line {line}: is intended at 1001, and the tape gives 1000")
            ),
            "a volume file refused in its rows is named by its own path"
        );
        let (text, ..) = decided("linux", "aarch64", &lines(&paths, None)).expect("the control");
        assert_eq!(
            text,
            printed(lined),
            "the pair with each stamp as the tape gives it"
        );
        let other = with(2, "seed-5.samples", Some(&samples(Which::Wire, 5)));
        assert_eq!(
            refusal(&other),
            format!(
                "{:?} names the seed 3 and {:?} the seed 5",
                other[1], other[2]
            )
        );
        let built = samples(Which::Wire, 3).replacen(COMMIT, &COMMIT.replace('0', "f"), 1);
        let mixed = with(2, "other-commit.samples", Some(&built));
        assert_eq!(
            refusal(&mixed),
            format!(
                "{:?} names the commit {COMMIT} and {:?} the commit {}",
                mixed[1],
                mixed[2],
                COMMIT.replace('0', "f")
            )
        );
    }

    /// `lines` refuses a samples path whose file name ends in `.pending`, the name a raw case's file holds until
    /// the case's verdict has passed, so it prints no line of record from the file of a run that failed or has
    /// not ended. The fixture pair gives the seven lines. With the volume's file or the wire's under such a
    /// name, the same bytes, the run ends at status 1 with the path and the reason on standard error, standard
    /// output unwritten and no record made, with `--record` and without it, and so does a run whose path of
    /// that name holds no entry: the refusal stands ahead of any read of the path. Back under their final names
    /// the two files give the seven lines and the record. The refusal goes by the file's name: a file below a
    /// directory of such a name and a file whose name holds the suffix ahead of its end are read. The usage of
    /// `lines` states the refusal, and that a file at the path a case was given is no proof that its case
    /// passed: the case's exit status is the verdict.
    ///
    /// The refusal reads the path's name and no byte of a file, so it is held once, over the fixture pair
    /// whose volume's file holds no page line. What the pair gives at its final names and under the two
    /// names that are read is held for the fixture pair of each form, [`pending`]: standard error of the
    /// run under those two names is that of the run at the final names byte for byte, but for the volume's
    /// path in the one sentence on a file with no page line, which the pair with its page lines does not
    /// hold.
    #[test]
    fn lines_refuses_a_samples_path_under_the_second_name_of_a_raw_case() {
        FORMS.into_iter().for_each(pending);
        let usage: Vec<&str> = USAGE.split_whitespace().collect();
        let stated =
            "lines refuses a --volume or --wire path whose file name ends in .pending, with exit 1";
        assert!(
            usage.join(" ").contains(stated),
            "the usage states the refusal"
        );
        let shown = "A file at the path a case was given is no proof that its case passed: the case's exit \
                     status is the verdict.";
        assert!(
            usage.join(" ").contains(shown),
            "the usage states what a file at its final name shows"
        );
    }

    /// The fixture pair of the form `lined` at its final names and under the names of the case above.
    fn pending(lined: bool) {
        let (scratch, paths) = planted("raw-pair-pending", lined);
        let record = scratch.0.join("record.json");
        let run = |paths: &[PathBuf; 3], record: Option<&Path>| captured(&lines(paths, record));
        let refused = |path: &Path| {
            format!(
                "measure-raw-pair: {path:?}: the path's file name ends in .pending, the name of the file of a \
                 run that failed or has not ended\n"
            )
        };
        let (status, out, notes) = run(&paths, None);
        assert_eq!(
            (status, out),
            (0, printed(lined)),
            "the pair at its final names"
        );
        // The refusal reads the name of a path and no byte of a file: it is held once, in the run over the
        // file with no page line.
        for at in [1, 2].into_iter().filter(|_| !lined) {
            let mut second = paths.clone();
            second[at].as_mut_os_string().push(".pending");
            fs::rename(&paths[at], &second[at]).unwrap();
            for asked in [None, Some(record.as_path())] {
                let (status, out, err) = run(&second, asked);
                assert_eq!((status, out.as_str()), (1, ""), "{:?}", second[at]);
                assert_eq!(err, refused(&second[at]));
                assert!(absent(&record), "no record for a refused path");
            }
            fs::rename(&second[at], &paths[at]).unwrap();
        }
        let mut vacant = paths.clone();
        vacant[2] = scratch.0.join("no-wire.samples.pending");
        if !lined {
            let (status, out, err) = run(&vacant, Some(&record));
            assert_eq!((status, out.as_str()), (1, ""));
            assert_eq!(err, refused(&vacant[2]), "ahead of the path's read");
            assert!(absent(&record));
        }
        let below = scratch.0.join("cell.pending");
        fs::create_dir(&below).unwrap();
        let mut named = paths.clone();
        named[1] = below.join("volume.samples");
        named[2] = scratch.0.join("wire.pending.samples");
        for at in [1, 2] {
            fs::copy(&paths[at], &named[at]).unwrap();
        }
        let (status, out, err) = run(&named, None);
        // The sentence on a volume's file with no page line names the path that the call gave, once, and
        // the pair with its page lines names no path: no other byte of standard error differs.
        let (old, new) = (format!("{:?}", paths[1]), format!("{:?}", named[1]));
        assert_eq!(
            notes.matches(&old).count(),
            usize::from(!lined),
            "the one sentence that names the volume's file"
        );
        let renamed = notes.replacen(&old, &new, 1);
        assert_eq!(
            (status, out, err),
            (0, printed(lined), renamed),
            "the suffix ends neither file's name"
        );
        let (status, out, err) = run(&paths, Some(&record));
        assert_eq!((status, out, err), (0, printed(lined), notes));
        assert!(fs::metadata(&record).unwrap().is_file());
    }

    /// A workload whose open part holds a row more than a part of a raw samples file may ends `lines` at status 1
    /// with the sentence `plan` ends with, which names the workload file. `lines` ends there ahead of the tape and
    /// of the samples files: its two files are absent, and the sentence names neither.
    #[test]
    fn a_workload_whose_open_part_passes_a_part_s_rows_ends_lines_ahead_of_its_files() {
        let scratch = Scratch::new("raw-pair-rows");
        let text = WORKLOAD
            .replace(
                "\"requests_per_second\":500",
                "\"requests_per_second\":12153",
            )
            .replace("\"steady_s\":6", "\"steady_s\":2761");
        let over = scratch.0.join("over.json");
        fs::write(&over, text).unwrap();
        let sentence = "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw \
                    samples file holds at most 33554432";
        let refused = Err((1, format!("{over:?}: {sentence}")));
        let absent = [
            over,
            scratch.0.join("no-volume.samples"),
            scratch.0.join("no-wire.samples"),
        ];
        assert_eq!(decided("linux", "aarch64", &lines(&absent, None)), refused);
    }

    /// A workload file above the span's or the rate's ceiling ends both words at status 1 with a sentence under
    /// the file's path, as a refusal of the workload reader does: a span of 96 GiB and a rate of 13,901
    /// requests a second, each named by its place in the file with its value and the ceiling. `lines` ends
    /// there ahead of its samples files, which are absent. The file at each ceiling, 95 GiB and 13,900 a
    /// second, gives its plan.
    #[test]
    fn a_workload_file_above_the_span_s_or_the_rate_s_ceiling_ends_both_words_under_its_path() {
        let scratch = Scratch::new("raw-pair-ceilings");
        for (place, key, fixture, ceiling) in [
            ("sizes", "volume_gib", 1, 95_u64),
            ("rates", "requests_per_second", 500, 13_900),
        ] {
            let stated = format!("\"{key}\":{fixture}");
            assert_eq!(WORKLOAD.matches(&stated).count(), 1, "{stated}");
            let planned = |value: u64| {
                let text = WORKLOAD.replace(&stated, &format!("\"{key}\":{value}"));
                let path = scratch.0.join(format!("{key}-{value}.json"));
                fs::write(&path, text).unwrap();
                let mut args = words(&["plan", "--workload"]);
                args.push(path.clone().into());
                (decided("linux", "aarch64", &args), path)
            };
            let (taken, _) = planned(ceiling);
            assert!(taken.is_ok(), "{key} at {ceiling}: {taken:?}");
            let above = ceiling + 1;
            let (refused, path) = planned(above);
            let sentence =
                format!("{path:?}: {place}.{key}: {above} is above the ceiling of {ceiling}");
            assert_eq!(refused, Err((1, sentence.clone())), "{key}");
            let absent = [
                path,
                scratch.0.join("no-volume.samples"),
                scratch.0.join("no-wire.samples"),
            ];
            let refused = decided("linux", "aarch64", &lines(&absent, None));
            assert_eq!(refused, Err((1, sentence)), "{key}");
        }
    }

    /// The wire's fixture file of seed 3 with the first `rows` rows of its part `hit`, at depth 4, started at
    /// the part's begin, each with the end the fixture gives it, and the line, counted from 1, of the last of
    /// them.
    fn started_together(rows: usize) -> (String, usize) {
        let text = samples(Which::Wire, 3);
        let opening = "{\"part\":\"hit\",\"depth\":4,\"begin_us\":";
        let at = text.lines().position(|line| line.starts_with(opening));
        let at = at.expect("the part's opening line");
        let line = text.lines().nth(at).expect("the part's opening line");
        let (begin, _) = line[opening.len()..]
            .split_once(',')
            .expect("the part's counters");
        let rewritten = |(index, line): (usize, &str)| match index.checked_sub(at + 1) {
            Some(row) if row < rows => {
                let rest = line.splitn(3, ',').nth(2).expect("a row's end");
                format!("[{begin},{begin},{rest}\n")
            }
            _ => format!("{line}\n"),
        };
        let text = text.lines().enumerate().map(rewritten).collect();
        (text, at + 1 + rows)
    }

    /// `lines` ends at status 1, with the file's path and line and no line of its own, at a file the reader
    /// refuses by a rule of its rows or of its workload: a part at depth 4 with five rows in flight, where one
    /// with four in flight gives the seven lines; a row of the wire that is `ok` a second behind its start; and
    /// a volume's file of a workload that asks for a flush. That pair matches its workload in all else: each
    /// header names the workload's digest and the digest of the plan the tool prints for it, and the rows
    /// follow the tape. The run ends at status 1 with the volume's path and line 1 on standard error, standard
    /// output unwritten and no record made. The case runs over the fixture pair of each form, [`ruled`]: each
    /// wrong wire's file stands beside the volume's file of that form, and the volume's file of the workload
    /// that asks for a flush is of that form itself.
    #[test]
    fn lines_ends_at_a_file_refused_by_its_depth_its_lost_second_or_its_flush() {
        FORMS.into_iter().for_each(ruled);
    }

    /// The files that the reader refuses by a rule of their rows or of their workload, beside or in the
    /// volume's file of the form `lined`, as the case above states them.
    fn ruled(lined: bool) {
        let (scratch, paths) = planted("raw-pair-rules", lined);
        let judge = |paths: &[PathBuf; 3]| decided("linux", "aarch64", &lines(paths, None));
        let with = |at: usize, name: &str, text: &str| {
            let mut changed = paths.clone();
            changed[at] = scratch.0.join(name);
            fs::write(&changed[at], text).unwrap();
            changed
        };
        let refused = |path: &Path, line: usize, reason: &str| {
            Err((1, format!("{path:?}: line {line}: {reason}")))
        };
        let (four, _) = started_together(4);
        let (text, ..) = judge(&with(2, "four.samples", &four)).expect("four rows in flight");
        assert_eq!(text, printed(lined), "the rows end where the fixture's do");
        let (five, line) = started_together(5);
        let five = with(2, "five.samples", &five);
        let reason = "starts with the 4 rows of the part hit in flight";
        assert_eq!(judge(&five), refused(&five[2], line, reason));
        let wire = samples(Which::Wire, 3);
        let first = wire.lines().nth(2).expect("the first open row");
        let fields: Vec<&str> = first.splitn(4, ',').collect();
        let late = format!("{},{},1001002,{}", fields[0], fields[1], fields[3]);
        assert_eq!(fields[1], "1002", "the row starts at 1,002");
        let late = with(2, "late.samples", &wire.replacen(first, &late, 1));
        let reason = "holds the outcome \"ok\" 1000000 microseconds behind its start, where the wire's row \
                      is \"lost\"";
        assert_eq!(judge(&late), refused(&late[2], 3, reason));
        let flushed = WORKLOAD.replace("\"raw_flush\":false", "\"raw_flush\":true");
        let asked = Workload::read(flushed.as_bytes()).expect("the workload reads");
        let planned = |text: String| sha256::hex(text.as_bytes());
        let plans = [
            planned(plan_text(4, 1)),
            planned(plan_text(4, 1).replace("raw_flush false", "raw_flush true")),
        ];
        let tapes = [tape_sha256(&workload(), 3), tape_sha256(&asked, 3)];
        let renamed = |which| {
            let text = laid(which, lined).replacen(workload().sha256(), asked.sha256(), 1);
            assert!(
                text.contains(&plans[0]) && text.contains(&tapes[0]),
                "the fixture's plan and tape"
            );
            let text = text.replacen(&plans[0], &plans[1], 1);
            text.replacen(&tapes[0], &tapes[1], 1)
        };
        let mut flush = with(0, "flush.json", &flushed);
        flush[1] = scratch.0.join("flush-volume.samples");
        flush[2] = scratch.0.join("flush-wire.samples");
        fs::write(&flush[1], renamed(Which::Volume)).unwrap();
        fs::write(&flush[2], renamed(Which::Wire)).unwrap();
        let record = scratch.0.join("flush-record.json");
        let (status, out, err) = recorded_run(&flush, &record);
        assert_eq!((status, out.as_str()), (1, ""));
        let reason =
            "belongs to a workload that asks for a flush, which the raw volume case refuses";
        assert_eq!(
            err,
            format!("measure-raw-pair: {:?}: line 1: {reason}\n", flush[1])
        );
        assert!(absent(&record), "no record for a refused pair");
        let opened = fs::File::open(&flush[2]).expect("the wire's file of the pair");
        let header = Opened::open(Which::Wire, io::BufReader::new(opened), &asked);
        assert!(
            header.is_ok(),
            "the wire's header of the pair is taken: the flush alone refuses the pair"
        );
    }

    /// `lines` holds its printed throughput lines to the cap of the sustained rate it is given, and its record
    /// states that rate and keeps the wire's rate uncapped. At 100,000,000 bits a second, 12,500,000 bytes a
    /// second on the wire, the hits' cap is 12,129,739 body bytes a second (12,500,000 times 273,022 over
    /// 281,356) and the fills' 12,089,520 (over 282,292): each throughput line of the fixture files, whose
    /// figures all stand above its cap, prints the cap three times, and a note names each row's figures and
    /// its cap. The five latency lines print as under the cases' own rates. The record states the given rate
    /// and each direction's cap, and the wire's part `hit`, the slower of the two hit parts, keeps its rate
    /// of 48,443,568, the value the line prints where no cap holds it. The case runs over the fixture pair
    /// of each form, [`under_the_cap`]: each of the seven lines of the pair whose volume's file holds no page line
    /// carries the mark, the two capped lines among them, and no line of the other pair does.
    #[test]
    fn lines_prints_the_cap_of_the_given_sustained_rate_and_records_the_rate_uncapped() {
        FORMS.into_iter().for_each(under_the_cap);
    }

    /// The capped lines and the record of the fixture pair of the form `lined`, as the case above states
    /// them.
    fn under_the_cap(lined: bool) {
        let (scratch, paths) = planted("raw-pair-capped", lined);
        let record = scratch.0.join("record.json");
        let mut args = lines(&paths, Some(&record));
        let flag = args.iter().position(|arg| arg == "--sustained-bits-per-s");
        args[flag.expect("the flag") + 1] = "100000000".into();
        let (text, [notes, _], written) = decided("linux", "aarch64", &args).unwrap();
        let uncapped = printed(lined);
        let capped = "MEASURE {\"target\": \"io2.hit-throughput\", \"value\": 12129739, \"low\": 12129739, \
                      \"high\": 12129739}\n\
                      MEASURE {\"target\": \"io2.fill-throughput\", \"value\": 12089520, \"low\": 12089520, \
                      \"high\": 12089520}\n";
        let capped = match lined {
            true => capped.to_owned(),
            false => marked(capped),
        };
        let expected: Vec<&str> = uncapped.lines().take(5).chain(capped.lines()).collect();
        assert_eq!(text.lines().collect::<Vec<_>>(), expected);
        for row in [
            "hit-throughput: the value 48443568, the low 42239240 and the high 56059680 bytes a second are \
             the part's figures, and each one above the cap of 12129739, the wire's limit at the sustained \
             rate, prints as the cap",
            "fill-throughput: the value 31073886, the low 22721330 and the high 41351490 bytes a second are \
             the part's figures, and each one above the cap of 12089520, the wire's limit at the sustained \
             rate, prints as the cap",
        ] {
            assert_eq!(notes.iter().filter(|note| *note == row).count(), 1, "{row}");
        }
        let (path, record) = written.expect("the record is asked");
        assert_eq!(path, scratch.0.join("record.json"));
        assert!(record.contains(
            "\"allowance\":{\"rule\":\"regime-by-counter-and-tenths\",\"sustained_bits_per_s\":100000000,"
        ));
        let caps = |cap: u64| {
            let stated = format!("\"cap_bytes_per_s\":{cap},\"regime\"");
            record.matches(&stated).count()
        };
        assert_eq!((caps(12_129_739), caps(12_089_520)), (2, 2));
        let wire = record.split_once("\"wire\":").expect("the wire's member").1;
        let hit = wire
            .split_once("{\"part\":\"hit\",")
            .expect("the part hit")
            .1;
        let hit = hit
            .split_once("{\"part\":\"fill-1\",")
            .expect("the next part")
            .0;
        assert!(hit.contains("\"bytes_per_s\":48443568}"), "{hit}");
    }

    /// `lines` ends at a wire's file whose rate part holds no counters on a line, or holds them in another
    /// form, at status 1 with the file's path, the line and the reader's sentence. A file that a raw wire case
    /// wrote ahead of the member holds each line of its rate parts in the stamps' form alone, so it ends at the
    /// opening line of its first rate part, line 3,004 of the fixture, as a file whose rate part lacks the
    /// member; a client port's array of four counts on that line ends there as a member of another form. The
    /// usage states both refusals. The case runs over the fixture pair of each form, [`uncounted`]: each
    /// wrong wire's file stands beside the volume's file of that form.
    #[test]
    fn lines_ends_at_a_wire_s_file_whose_rate_part_lacks_the_counters_or_holds_another_form() {
        FORMS.into_iter().for_each(uncounted);
    }

    /// The wire's files with no counters or with counters of another form beside the volume's file of the
    /// form `lined`, as the case above states them.
    fn uncounted(lined: bool) {
        let (scratch, paths) = planted("raw-pair-counters", lined);
        let judge = |name: &str, text: &str| {
            let mut changed = paths.clone();
            changed[2] = scratch.0.join(name);
            fs::write(&changed[2], text).unwrap();
            let ended = decided("linux", "aarch64", &lines(&changed, None));
            (ended.unwrap_err(), changed[2].clone())
        };
        let wire = samples(Which::Wire, 3);
        let member = bound(Which::Wire);
        assert_eq!(
            wire.matches(member).count(),
            8,
            "two lines of four rate parts"
        );
        let (ended, path) = judge("earlier.samples", &wire.replace(member, ""));
        let lacks = "holds no counters of the two ports, which each line of a rate part of the wire holds: \
                     the opening line of the part hit-1";
        assert_eq!(ended, (1, format!("{path:?}: line 3004: {lacks}")));
        let four = member.replacen("\"client\":[0,0,0,0,0]", "\"client\":[0,0,0,0]", 1);
        let (ended, path) = judge("four.samples", &wire.replacen(member, &four, 1));
        let formed = "holds counters that are not each port's five counts or null: the opening line of the \
                      part hit-1";
        assert_eq!(ended, (1, format!("{path:?}: line 3004: {formed}")));
        let usage = usage();
        for stated in [
            "lines refuses a wire's file whose rate part lacks the member on either line, or holds it there \
             in another form, with exit 1.",
            "A wire's file that a raw wire case wrote ahead of the member is refused so, as a file whose \
             rate part lacks it.",
        ] {
            assert!(usage.contains(stated), "the usage states: {stated}");
        }
    }

    /// The arrival's first sentence names a held read. A volume's file of a run that held a read gives the
    /// fixture's rows under its arm's header and the line of its held reads, so its sentences by body size are
    /// the default run's word for word, and its first sentence is the default run's with the clause that the
    /// held read is no row, that each form is of the rows alone and that none says the volume was idle. The
    /// default run's first sentence holds no such clause. The two runs are held so twice: each file with no
    /// page line, as the fixture lays it, where each run's notes hold one sentence more, on its own file,
    /// ahead of the reference; and each with both readings of the statistics page at every part, as
    /// [`paged`] writes them, the held run's over its arm's own text. No call states a purpose, and the two
    /// runs of a form differ in the held read alone. The two files of a form stand under two names: the
    /// held run's notes behind its first are the default run's, but for the path in the sentence on a file
    /// with no page line. Each run prints the seven lines of its form.
    #[test]
    fn the_arrival_s_first_sentence_names_the_held_read_of_a_run_that_held_one() {
        let (scratch, paths) = planted("raw-pair-held-arrival", false);
        let run = |volume: &Path, text: &str| {
            put(volume, text);
            let (given, stated) = (given(), Stated::default());
            judged(
                &workload(),
                volume,
                &paths[2],
                &reference(),
                &given,
                stated,
                false,
            )
            .unwrap()
        };
        let (default, armed) = (samples(Which::Volume, 3), armed(Some((7, 2)), false));
        let forms = [
            ("plain", default.clone(), armed.clone(), false),
            ("paged", paged(&default), paged(&armed), true),
        ];
        for (form, default, armed, lined) in forms {
            let ordinary = scratch.0.join(format!("{form}.samples"));
            let arm = scratch.0.join(format!("held-{form}.samples"));
            let (plain, held) = (run(&ordinary, &default), run(&arm, &armed));
            // The held run's first note names its arm, ahead of the two notes on the files' rows.
            let counts = (plain.notes.len(), held.notes.len());
            assert_eq!(counts, (ahead(lined), ahead(lined) + 1), "{form}");
            // The sentence on a file with no page line names its file, once; no other note names a path.
            let (old, new) = (format!("{ordinary:?}"), format!("{arm:?}"));
            let naming = plain.notes.iter().filter(|note| note.contains(&old));
            assert_eq!(naming.count(), usize::from(!lined), "{form}");
            let renamed: Vec<String> = plain
                .notes
                .iter()
                .map(|note| note.replacen(&old, &new, 1))
                .collect();
            assert_eq!(held.notes[1..], renamed[..], "{form}");
            assert_eq!(
                (&plain.lines, &held.lines),
                (&printed(lined), &printed(lined)),
                "{form}"
            );
            assert_eq!((plain.observed.len(), held.observed.len()), (9, 9));
            assert!(!plain.observed[0].contains("held"));
            let clause = "; the run held one read in flight through the part, which is no row and stands in \
                          no form, so each form is of the rows alone and none says that the volume was idle";
            assert_eq!(held.observed[0], format!("{}{clause}", plain.observed[0]));
            assert_eq!(held.observed[1..], plain.observed[1..], "{form}");
        }
    }

    /// The arrival's first sentence names the page lines that were not read. A volume's file whose failed
    /// page lines hold no `state` is read for its rows: the reader reads no reading from it and states no
    /// part of it as begun behind an unanswered reading, so its open part reads as that of a run with no
    /// page command, also where the run's opening reading timed out. Here the volume's file is the one whose
    /// first reading did not return inside the case's bound, with the `state` taken out of each failed
    /// line: its first sentence is the common one with the clause that its failed page lines hold no state
    /// and were not read, so that a page command may have stood unanswered beside the part's rows. The same
    /// file with its states keeps the warning of the known timeout and names no unread line. The common
    /// sentence, that of the fixture pair whose volume's file holds both readings of the statistics page at
    /// every part, each one that returned a page, says that none in flight is said of the sampled requests.
    /// A print that read the file with
    /// no state as a run with no page command gives the common sentence alone. A file with no state is of
    /// the first unit's form, which the command reads for a pilot alone, so the calls on the two such files
    /// state one; the file with its states is read by a call that states none.
    ///
    /// The clause is of the open part's own open reading, the run's first page request. In the file whose
    /// fourth reading came out of sequence, with its states taken out, that reading returned a page, at
    /// line 2, so no page command stood beside the open part's rows and the first sentence is the common
    /// one alone. A print that names the unread lines for every file with no state gives that file the
    /// clause.
    #[test]
    fn the_arrival_s_first_sentence_names_the_unread_page_lines_of_a_file_with_no_state() {
        let (scratch, mut paths) = planted("raw-pair-stateless-arrival", true);
        let plain = judged(
            &workload(),
            &paths[1],
            &paths[2],
            &reference(),
            &given(),
            Stated::default(),
            false,
        )
        .unwrap();
        let common = &plain.observed[0];
        assert!(common.ends_with(
            ", and none in flight says that no sampled request, a row of the part, was in flight"
        ));
        let late = "the reading asked at 994 did not return inside 1000000 microseconds";
        let words = ["not ended", "ended", "ended", "ended"];
        let timed_out = silent(&overdue(), ("unanswered", late), words);
        let older = unstated(&timed_out);
        assert!(older != timed_out && !older.contains("\"state\""));
        paths[1] = scratch.0.join("timed-out.samples");
        let first = |text: &str, pilot: bool| {
            put(&paths[1], text);
            let output = judged(
                &workload(),
                &paths[1],
                &paths[2],
                &reference(),
                &given(),
                Stated {
                    first_unit: false,
                    pilot,
                },
                false,
            );
            output.unwrap().observed[0].clone()
        };
        let unread = "; the file's failed page lines hold no state and were not read, so a page command may \
                      have stood unanswered beside the part's rows, which is no row and stands in no form: \
                      each form is of the rows alone and none says that the volume was idle";
        assert_eq!(first(&older, true), format!("{common}{unread}"));
        let command = "; the part began behind a reading of the statistics page that did not return or came \
                       out of sequence, so one page command may have stood unanswered beside its rows, which \
                       is no row and stands in no form: each form is of the rows alone and none says that \
                       the volume was idle";
        assert_eq!(first(&timed_out, false), format!("{common}{command}"));
        let stray = "the reading came out of sequence, as number 7 behind number 5";
        let later = ["not ended", "not ended", "ended"];
        let fourth = silent_from(
            &samples(Which::Volume, 3),
            3,
            ("out-of-sequence", stray),
            &later,
        );
        let returned = unstated(&fourth);
        assert!(returned != fourth && returned.lines().nth(1).unwrap().contains("\"returned_us\""));
        assert_eq!(&first(&returned, true), common);
    }

    /// A volume's file of the first unit's form gives pilot lines alone, and `lines` is told one purpose, a
    /// pilot. Two made files are of that form: the one whose first reading did not return, with the `state`
    /// taken out of each failed line, which shows its form, and the fixture with both readings returned at
    /// every part, which holds no failed line and which the call names. Each call that states no pilot ends
    /// at status 1 with one sentence on standard error that names the file, an empty standard output and
    /// no entry at the record's path, with `--record` and without it: the first file with neither word, by
    /// its own lines, and each of the two files under `--page-lines first-unit-form`, by the call's name.
    /// The refusal stands behind both files' reads: beside a wire's file with one row moved off the tape,
    /// each of the three calls ends with the wire's own sentence and names no pilot. Each pilot's call ends
    /// at status 0 with the seven lines that the derivation's case computes by hand, none with a mark, and a
    /// record that names the form with the rule's word and holds no page value in the volume's member.
    ///
    /// The two words fit no other file. The second file with neither word is a second unit's for the
    /// command, which no line of it gainsays: its lines are printed and its record keeps the page values
    /// and names no form, with `--purpose pilot` alone as without it. Under the form's word a failed page
    /// line with a `state` and a file with no page line are each refused at status 1, by the line, whether
    /// or not the call states a pilot: the reader's refusal of the form's word stands ahead of the purpose.
    ///
    /// The case rejects a command that derives lines for a file of that form whatever the call states,
    /// which ends each of the refused calls at status 0 with seven lines, one that refuses the form only
    /// where a record is asked, and one that refuses the form ahead of the wire's read.
    #[test]
    fn lines_gives_a_file_of_the_first_unit_s_form_no_line_and_no_record_unless_the_call_states_a_pilot()
     {
        let (scratch, mut paths) = planted("raw-pair-first-unit", false);
        let record = scratch.0.join("record.json");
        let late = "the reading asked at 994 did not return inside 1000000 microseconds";
        let words_of = ["not ended", "ended", "ended", "ended"];
        let quiet = silent(&overdue(), ("unanswered", late), words_of);
        let failed = unstated(&quiet);
        let plain = samples(Which::Volume, 3);
        let returned = paged(&plain);
        assert!(!failed.contains("\"state\"") && !returned.contains("\"failed\""));
        paths[1] = scratch.0.join("first-unit.samples");
        let run = |text: &str, stated: &[&str], recorded: bool| {
            put(&paths[1], text);
            let mut args = lines(&paths, recorded.then_some(record.as_path()));
            args.extend(words(stated));
            captured(&args)
        };
        let form = ["--page-lines", "first-unit-form"];
        let pilot = ["--purpose", "pilot"];
        let both = [form, pilot].concat();
        let path = &paths[1];
        let alone = "and a file of that form gives pilot lines alone: the call states no --purpose pilot, so \
                     no line and no record is made of it";
        let shown = format!(
            "measure-raw-pair: {path:?}: the file's failed page lines hold no state, the first unit's form, \
             {alone}\n"
        );
        let named = format!(
            "measure-raw-pair: {path:?}: the call names the file as the first unit's form, {alone}\n"
        );
        let unpiloted = [
            (&failed, &[][..], &shown),
            (&failed, &form[..], &named),
            (&returned, &form[..], &named),
        ];
        for (text, stated, sentence) in unpiloted {
            for recorded in [false, true] {
                let ended = run(text, stated, recorded);
                assert_eq!(ended, (1, String::new(), sentence.clone()), "{recorded}");
                assert!(absent(&record), "a refused file leaves no record");
            }
        }
        // The wire's file with its first row moved off the tape: the pair keeps the wire's sentence.
        let moved = samples(Which::Wire, 3).replacen("[1000,1002,", "[1001,1002,", 1);
        put(&paths[2], &moved);
        let off_tape = format!(
            "measure-raw-pair: {:?}: line 3: is intended at 1001, and the tape gives 1000\n",
            paths[2]
        );
        for (text, stated, _) in unpiloted {
            assert_eq!(
                run(text, stated, true),
                (1, String::new(), off_tape.clone())
            );
            assert!(absent(&record), "a refused file leaves no record");
        }
        put(&paths[2], &samples(Which::Wire, 3));
        let word = ",\"page_lines\":\"first-unit-form\",\"parts\":[";
        for (text, stated) in [
            (&failed, &pilot[..]),
            (&failed, &both[..]),
            (&returned, &both[..]),
        ] {
            let (status, out, err) = run(text, stated, true);
            assert_eq!((status, out), (0, unmarked()), "{err}");
            let written = fs::read_to_string(&record).unwrap();
            let (volume, _) = written.split_once(",\"wire\":").unwrap();
            assert!(volume.contains(word) && !volume.contains("\"sequence\""));
            assert_eq!(volume.matches("{\"failed\":").count(), 10);
            fs::remove_file(&record).unwrap();
        }
        for stated in [&[][..], &pilot[..]] {
            let (status, out, err) = run(&returned, stated, true);
            assert_eq!((status, out), (0, unmarked()), "{err}");
            let written = fs::read_to_string(&record).unwrap();
            assert!(written.contains("\"sequence\":1,") && !written.contains("page_lines"));
            fs::remove_file(&record).unwrap();
        }
        let stated = "line 2: is a failed page line with a state, and the call names the file as the first \
                      unit's form, whose failed page lines hold none";
        let unpaged = "line 2: holds no page line, and the call names the file as the first unit's form, \
                       which holds both readings of the statistics page at every part";
        for (text, reason) in [(&quiet, stated), (&plain, unpaged)] {
            let sentence = format!("measure-raw-pair: {path:?}: {reason}\n");
            for words in [&form[..], &both[..]] {
                assert_eq!(run(text, words, true), (1, String::new(), sentence.clone()));
                assert!(absent(&record), "a refused file leaves no record");
            }
        }
    }

    /// `value` with `unheld` in the place of each member `page_open` and `page_close` of an object in it, at
    /// any depth, and the count of the members so exchanged added to `exchanged`.
    fn failed_pages(value: &Value, unheld: &Value, exchanged: &mut usize) -> Value {
        match value {
            Value::Object(members) => {
                let members = members.iter().map(|(name, held)| {
                    let held = match name.as_str() {
                        "page_open" | "page_close" => {
                            *exchanged += 1;
                            unheld.clone()
                        }
                        _ => failed_pages(held, unheld, exchanged),
                    };
                    (name.clone(), held)
                });
                Value::Object(members.collect())
            }
            Value::Array(items) => {
                let items = items.iter();
                Value::Array(
                    items
                        .map(|item| failed_pages(item, unheld, exchanged))
                        .collect(),
                )
            }
            other => other.clone(),
        }
    }

    /// The value of the member `name` among the own members of the object `held`. It looks at no member
    /// below them, so a member that stands deeper in the object is not found.
    fn member<'a>(held: &'a Value, name: &str) -> &'a Value {
        let Value::Object(members) = held else {
            panic!("{name} is looked for in no object");
        };
        let found = members.iter().find(|(key, _)| key == name);
        &found
            .unwrap_or_else(|| panic!("the object holds no member {name} of its own"))
            .1
    }

    /// The parts of the volume in the record `record`, selected by name: the member `parts` of the record's
    /// member `volume`, an array of the volume's five parts.
    fn volume_parts(record: &Value) -> &[Value] {
        let Value::Array(parts) = member(member(record, "volume"), "parts") else {
            panic!("the volume's member parts is no array");
        };
        assert_eq!(parts.len(), 5, "the five parts of the volume");
        parts
    }

    /// A volume's file that holds no page line gives its lines and its record, and each line carries the
    /// mark of such a file. The case takes every page group out of the fixture with both readings returned
    /// at every part and first requires that what is left is the planted file, byte for byte. Four calls
    /// over the planted pair, without `--purpose pilot` and with it, each with `--record` and without it,
    /// end at status 0 with the seven lines that the derivation's case computes by hand, each with the one
    /// member `no_page_lines` at the number 1 under `members`, behind its `high`, and otherwise the line's
    /// own bytes. A call that names no record makes none.
    ///
    /// The control is the pair whose volume's file holds the same rows with both readings returned at every
    /// part, under a call that states no purpose and names no record: its seven lines hold no `members`,
    /// and its standard error holds three notes and nine observations. The standard error of each of the
    /// four calls is the control's byte for byte, line ends among them, with one sentence and its line feed
    /// more ahead of the reference, which names the file and the mark.
    ///
    /// The record is one text with the pilot's word and without it. It ends with the reference that the call
    /// gave, the fixture's commit and patch set. It states each of the ten readings of the volume's five
    /// parts as failed, since the file holds no page line, and names no form. The two readings of a part are
    /// held by place: the record's member `volume` holds `parts`, five of them, and each part holds
    /// `page_open` and `page_close` as its own members, that failure in the record of the file with no page
    /// line and, in the control's record, a page under the sequence number that the fixture gives the
    /// reading, 1 and 2 in the first part and on in the file's order. Read as one JSON value, the record is
    /// the control's record with that failure in the place of each of the control's ten page values. A read
    /// that refuses a file stands ahead of all of it: beside a wire's file with one row moved off the tape
    /// the call ends at status 1 with the wire's own sentence, no line and no record.
    ///
    /// The record does not tell the file with no page line from one whose page lines each failed with those
    /// words. The volume's file with one failed page line of that reason at each of its ten readings gives
    /// the same record byte for byte; its seven lines carry no mark and its standard error is the
    /// control's, with no sentence on the file.
    ///
    /// The case rejects a command that gives such a file no line or no record unless the call states a
    /// pilot, one that marks the lines of a call without the pilot's word alone, one that marks the first
    /// line alone, one that marks the control's lines, one that leaves the sentence out, one that writes
    /// another reference than the call's into the record of such a file, one that writes the two readings
    /// of a part below the part's `ops`, and one that writes a part's close reading in the place of its
    /// open reading.
    #[test]
    fn lines_gives_a_volume_s_file_with_no_page_line_its_lines_each_marked_and_its_record() {
        let (scratch, paths) = planted("raw-pair-no-page-line", false);
        let record = scratch.0.join("record.json");
        let lined = with_page_lines(&paths, "paged-volume.samples");
        // Each line of a page group opens with a member whose name begins with `page`.
        let stripped: String = fs::read_to_string(&lined[1])
            .unwrap()
            .lines()
            .filter(|line| !line.starts_with("{\"page"))
            .map(|line| format!("{line}\n"))
            .collect();
        let plain = fs::read_to_string(&paths[1]).unwrap();
        assert_eq!(stripped, plain, "the fixture with its page lines taken out");
        let run = |paths: &[PathBuf; 3], stated: &[&str], recorded: bool| {
            let mut args = lines(paths, recorded.then_some(record.as_path()));
            args.extend(words(stated));
            captured(&args)
        };
        let (status, out, control) = run(&lined, &[], false);
        assert_eq!((status, out), (0, unmarked()), "the control: {control}");
        assert!(absent(&record), "the control names no record");
        assert_eq!(
            control.lines().count(),
            12,
            "three notes and nine observations"
        );
        let (status, out, again) = run(&lined, &[], true);
        assert_eq!(
            (status, out, again.as_str()),
            (0, unmarked(), control.as_str())
        );
        let paged_record = fs::read_to_string(&record).unwrap();
        fs::remove_file(&record).unwrap();
        // The control's standard error, its bytes as they are, with the sentence on the file with no page
        // line and one line feed ahead of the reference, which is the control's third line.
        let opening = "measure-raw-pair: reference: ";
        assert_eq!(control.matches(opening).count(), 1);
        assert!(control.lines().nth(2).unwrap().starts_with(opening));
        let at = control.find(opening).expect("the reference's sentence");
        let sentence = unpaged(&paths[1]);
        let expected = format!("{}{sentence}\n{}", &control[..at], &control[at..]);
        let mut records = Vec::new();
        for stated in [&[][..], &["--purpose", "pilot"][..]] {
            for recorded in [true, false] {
                let (status, out, err) = run(&paths, stated, recorded);
                assert_eq!((status, out), (0, printed(false)), "{stated:?}: {err}");
                assert_eq!(err, expected, "{stated:?}, {recorded}");
                if recorded {
                    records.push(fs::read_to_string(&record).unwrap());
                    fs::remove_file(&record).unwrap();
                }
                assert!(absent(&record), "a call that names no record makes none");
            }
        }
        let [plain, piloted] = &records[..] else {
            panic!("two calls asked for the record");
        };
        assert_eq!(
            plain, piloted,
            "the pilot's word changes no byte of the record"
        );
        let named =
            format!(",\"reference\":{{\"commit\":\"{COMMIT}\",\"patches\":\"{PATCHES}\"}}}}\n");
        assert!(
            plain.ends_with(&named),
            "the record ends with the reference that the call gave"
        );
        let failure = "{\"failed\":\"the file holds no page line\"}";
        let (volume, _) = plain.split_once(",\"wire\":").unwrap();
        assert_eq!(volume.matches(failure).count(), 10, "each reading");
        assert!(!plain.contains("page_lines") && !volume.contains("\"sequence\""));
        let read = |text: &str| parse(text.as_bytes()).expect("the record is one JSON value");
        // The two readings of each of the volume's five parts, by place: each part's own members.
        let (whole, paged_whole, failed) = (read(plain), read(&paged_record), read(failure));
        let parts = volume_parts(&whole).iter().zip(volume_parts(&paged_whole));
        for (at, (part, control)) in parts.enumerate() {
            let first = u64::try_from(2 * at + 1).expect("a sequence number");
            for (reading, sequence) in [("page_open", first), ("page_close", first + 1)] {
                assert_eq!(member(part, reading), &failed, "{reading} of part {at}");
                let page = member(control, reading);
                assert_eq!(
                    member(page, "sequence"),
                    &Value::Integer(sequence),
                    "{reading} of the control's part {at}"
                );
            }
        }
        let mut exchanged = 0;
        let unheld = failed_pages(&paged_whole, &failed, &mut exchanged);
        assert_eq!(exchanged, 10, "the control's ten page values");
        assert_eq!(
            whole, unheld,
            "the control's record with each page value failed"
        );
        // One failed page line of the page-free file's reason at each of the ten readings, in the places in
        // which `paged` lays a reading: the record is the same bytes, and no line carries the mark.
        let failed_line = |at: &str| {
            format!(
                "{{\"page\":\"{at}\",\"state\":\"failed\",\"failed\":\"the file holds no page line\"}}\n"
            )
        };
        let mut tenfold = String::new();
        for line in fs::read_to_string(&paths[1]).unwrap().lines() {
            if line.contains(",\"begin_us\":") {
                tenfold.push_str(&failed_line("open"));
            }
            tenfold.push_str(&format!("{line}\n"));
            if line.starts_with("{\"part\":") && line.contains(",\"end_us\":") {
                tenfold.push_str(&failed_line("close"));
            }
        }
        assert_eq!(tenfold.matches("{\"page\":").count(), 10, "ten readings");
        let mut each_failed = paths.clone();
        each_failed[1] = scratch.0.join("failed-volume.samples");
        put(&each_failed[1], &tenfold);
        let (status, out, err) = run(&each_failed, &[], true);
        assert_eq!(
            (status, out),
            (0, unmarked()),
            "ten failed page lines: {err}"
        );
        assert_eq!(
            err, control,
            "no sentence on a file whose page lines failed"
        );
        assert_eq!(
            &fs::read_to_string(&record).unwrap(),
            plain,
            "the record of ten failed page lines is the record of the file with no page line"
        );
        fs::remove_file(&record).unwrap();
        // The wire's file with its first row moved off the tape: the pair keeps the wire's sentence.
        let mut off = paths.clone();
        off[2] = scratch.0.join("moved-wire.samples");
        let moved = samples(Which::Wire, 3).replacen("[1000,1002,", "[1001,1002,", 1);
        put(&off[2], &moved);
        let off_tape = format!(
            "measure-raw-pair: {:?}: line 3: is intended at 1001, and the tape gives 1000\n",
            off[2]
        );
        assert_eq!(run(&off, &[], true), (1, String::new(), off_tape));
        assert!(absent(&record), "a refused file leaves no record");
    }

    /// A run whose wire's file holds no counting hit of the first class, where the volume's holds 472 counting
    /// reads of it, ends at status 0 with four lines on standard output: the three hit quantiles of the mix are
    /// not printed, and standard error names each with the class, the operations and both counts ahead of the
    /// two sentences on the files' rows and the reference, with the five of the arrival's form and the four of
    /// the wire's rate parts last. The call names no record and the run makes none: the one decision that
    /// names no record is the one whose output is read.
    ///
    /// The case runs over the fixture pair of each form, [`bare`]. Each of the four lines of the pair whose
    /// volume's file holds no page line carries the mark, with `--purpose pilot` as without it, and the
    /// sentence on that file stands ahead of the reference; no line of the other pair carries it. A command
    /// that marked a run of seven lines alone fails the case.
    #[test]
    fn a_run_leaves_out_the_lines_of_a_class_with_no_transport_and_names_it() {
        FORMS.into_iter().for_each(bare);
    }

    /// The run of the case above beside the volume's file of the form `lined`.
    fn bare(lined: bool) {
        let (scratch, mut paths) = planted("raw-pair-bare", lined);
        paths[2] = scratch.0.join("lossy.samples");
        fs::write(&paths[2], lost(|line| line.contains("\"hit\",0,"))).unwrap();
        let printed = printed(lined);
        let kept: Vec<&str> = printed.lines().skip(3).collect();
        let mark = ", \"members\": {\"no_page_lines\": 1}}";
        let marks = kept.iter().filter(|line| line.ends_with(mark)).count();
        assert_eq!(
            (kept.len(), marks),
            (4, if lined { 0 } else { 4 }),
            "four lines, each marked for the pair with no page line and none for the other"
        );
        for stated in [&[][..], &["--purpose", "pilot"][..]] {
            let mut args = lines(&paths, None);
            args.extend(words(stated));
            let outcome = decided("linux", "aarch64", &args);
            assert!(
                matches!(&outcome, Ok((_, _, None))),
                "the run makes no record"
            );
            let (mut out, mut err) = (String::new(), Vec::new());
            let written = |text: &str| {
                out.push_str(text);
                Ok(())
            };
            assert_eq!(ran(outcome, written, &mut err), 0, "{stated:?}");
            let err = String::from_utf8(err).expect("the sentences are UTF-8");
            assert_eq!(out.lines().collect::<Vec<_>>(), kept, "{stated:?}");
            let sentences: Vec<&str> = err.lines().collect();
            let bare = "no line: class 0 holds 472 counting read rows on the volume and 0 counting hit rows on \
                        the wire; 0 of the volume's 2211 read rows and 472 of the wire's 2211 hit rows ended \
                        otherwise, more than one in a thousand on a side";
            assert_eq!(
                sentences[..3],
                ["p50", "p90", "p99"]
                    .map(|row| format!("measure-raw-pair: hit-latency-{row}: {bare}"))
            );
            // The three sentences on the lines with no value, then those that the run prepares ahead of its
            // lines for the form.
            let ahead = 3 + ahead(lined);
            if !lined {
                assert_eq!(sentences[5], unpaged(&paths[1]));
            }
            assert_eq!(sentences.len(), ahead + 9);
            assert!(
                sentences[ahead..ahead + 5]
                    .iter()
                    .all(|sentence| sentence.starts_with("measure-raw-pair: arrival: "))
            );
        }
    }

    /// Two files that were run by the plan the workload prints give the seven lines and the record. A file
    /// that was run by another plan, here the fixture workload's plan with a span of two seconds, ends the
    /// command at status 1 at its header, for the volume's file and for the wire's with the other file in
    /// order: no line stands on standard output and no record is created. The other plan gives the same tape,
    /// datagrams and commands, so its digest alone tells the file. The case runs over the fixture pair of each
    /// form, [`other_plan`]: the file of the other plan is of that form itself.
    #[test]
    fn lines_ends_at_a_file_that_was_run_by_another_plan() {
        FORMS.into_iter().for_each(other_plan);
    }

    /// The files of another plan in the form `lined`, as the case above states them.
    fn other_plan(lined: bool) {
        let (scratch, paths) = planted("raw-pair-plans", lined);
        let digest = |saturation_s: u64| sha256::hex(plan_text(4, saturation_s).as_bytes());
        let (planned, other) = (digest(1), digest(2));
        let record = scratch.0.join("record.json");
        let run = |paths: &[PathBuf; 3]| recorded_run(paths, &record);
        for (at, which) in [(1, Which::Volume), (2, Which::Wire)] {
            let text = laid(which, lined);
            let header = text.lines().next().expect("the header");
            assert!(header.contains(&planned), "the workload's plan");
            let mut stale = paths.clone();
            stale[at] = scratch.0.join(format!("stale-{at}.samples"));
            fs::write(&stale[at], text.replacen(&planned, &other, 1)).unwrap();
            let (status, out, err) = run(&stale);
            assert_eq!((status, out.as_str()), (1, ""), "{which:?}");
            let sentence = "line 1: was run by another plan than the workload's";
            assert_eq!(
                err,
                format!("measure-raw-pair: {:?}: {sentence}\n", stale[at])
            );
            assert!(absent(&record), "no record for a refused file");
        }
        let (status, out, _) = run(&paths);
        assert_eq!((status, out), (0, printed(lined)));
        assert!(record.exists(), "the record of the pair that is taken");
    }

    /// Two files that were run by the tape of the workload and their seed give the seven lines and the record.
    /// A file whose header names the digest of another tape, here the workload's tape of its other seed, ends
    /// the command at status 1 at its header, for the volume's file and for the wire's with the other file in
    /// order: no line stands on standard output and no record is created. The file's rows follow the tape of
    /// its seed, so the digest alone tells it. The case runs over the fixture pair of each form,
    /// [`other_tape`]: the file of the other tape is of that form itself.
    #[test]
    fn lines_ends_at_a_file_that_was_run_by_another_tape() {
        FORMS.into_iter().for_each(other_tape);
    }

    /// The files of another tape in the form `lined`, as the case above states them.
    fn other_tape(lined: bool) {
        let (scratch, paths) = planted("raw-pair-tapes", lined);
        let (taped, other) = (tape_sha256(&workload(), 3), tape_sha256(&workload(), 5));
        assert_ne!(taped, other, "two seeds give two tapes");
        let record = scratch.0.join("record.json");
        let run = |paths: &[PathBuf; 3]| recorded_run(paths, &record);
        for (at, which) in [(1, Which::Volume), (2, Which::Wire)] {
            let text = laid(which, lined);
            let header = text.lines().next().expect("the header");
            assert!(
                header.contains(&taped),
                "the tape of the workload and the seed"
            );
            let mut stale = paths.clone();
            stale[at] = scratch.0.join(format!("stale-{at}.samples"));
            fs::write(&stale[at], text.replacen(&taped, &other, 1)).unwrap();
            let (status, out, err) = run(&stale);
            assert_eq!((status, out.as_str()), (1, ""), "{which:?}");
            let sentence = "line 1: was run by another tape than the one of its workload and seed";
            assert_eq!(
                err,
                format!("measure-raw-pair: {:?}: {sentence}\n", stale[at])
            );
            assert!(absent(&record), "no record for a refused file");
        }
        let (status, out, _) = run(&paths);
        assert_eq!((status, out), (0, printed(lined)));
        assert!(record.exists(), "the record of the pair that is taken");
    }

    /// A run of `lines` on `paths` that asks for the record at `record`: its status, what it wrote to standard
    /// output and what it wrote to standard error.
    fn recorded_run(paths: &[PathBuf; 3], record: &Path) -> (u8, String, String) {
        captured(&lines(paths, Some(record)))
    }

    /// The usage's text with each run of white space as one space.
    fn usage() -> String {
        USAGE.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// `lines` prints no line of record from a file whose writer linked a native install of another patch set
    /// than its commit's. The fixture pair, whose headers each state one digest as the install's and as the
    /// commit's, gives the seven lines and the record. With the header of the volume's file or of the wire's
    /// changed in its two patch sets alone, the other file as it was, the run ends at status 1 with the file's
    /// path, line 1 and the sentence on standard error, standard output unwritten and no record made. A header
    /// that lacks `install_patches`, `commit_patches` or both, or holds the two in the other order, holds
    /// other facts, and the sentence names the two members and what the file states of each. A header that
    /// states two digests that differ, in either member, and one that states `null` for the install's are
    /// refused with both values and their cause. A member of another form names no patch set: a digest in
    /// capitals, of 63 digits or of 65, a number, which the sentence names by its digits, with a fraction
    /// as well, a boolean, which it names by its word, an array and an object, which it names by their
    /// kind, `null` for the commit's,
    /// one text in capitals in both members, which are equal and no digest, and a text with a control byte
    /// and a line feed, which the sentence names escaped, so a header's text writes no line of its own on
    /// standard error. A pair whose two files each state one patch set, and two between them, is refused
    /// with both paths and both digests, whichever of the two files states the other patch set. The usage
    /// states the members and the refusals. The case runs over the fixture pair of each form, [`patched`]:
    /// each file with a changed header is of that form itself.
    #[test]
    fn lines_refuses_a_file_whose_writer_linked_another_patch_set_than_its_commit_s() {
        FORMS.into_iter().for_each(patched);
    }

    /// The files whose headers state other patch sets, in the form `lined`, as the case above states them.
    fn patched(lined: bool) {
        let (scratch, paths) = planted("raw-pair-patches", lined);
        let record = scratch.0.join("record.json");
        let (status, out, _) = recorded_run(&paths, &record);
        assert_eq!(
            (status, out),
            (0, printed(lined)),
            "one patch set in both files"
        );
        fs::remove_file(&record).unwrap();
        let text = |digest: &str| format!("\"{digest}\"");
        let (held, other) = (text(PATCHES), text(&PATCHES.replace('9', "8")));
        let (capitals, short) = (held.to_uppercase(), text(&PATCHES[1..]));
        let long = text(&format!("{PATCHES}0"));
        let installed = format!("\"install_patches\":{held},");
        let committed = format!("\"commit_patches\":{held},");
        let both = format!("{installed}{committed}");
        let install = |value: &str| format!("\"install_patches\":{value},");
        let commit = |value: &str| format!("\"commit_patches\":{value},");
        let absent_member = "no member";
        let causes = [
            "its writer linked an install of another patch set than its commit's",
            "the install its writer linked gave no patch set",
            "a patch set is 64 lowercase hexadecimal digits, and the install's is null where the install gave \
             none",
        ];
        // What stands in the header, what the row puts in its place, what the sentence says the file states
        // of the install's patch set and of the commit's, and the cause, where the facts are the form's.
        let rows: [(&str, String, [&str; 2], Option<&str>); 19] = [
            (&installed, String::new(), [absent_member, &held], None),
            (&committed, String::new(), [&held, absent_member], None),
            (&both, String::new(), [absent_member, absent_member], None),
            (
                &both,
                format!("{committed}{installed}"),
                [&held, &held],
                None,
            ),
            (
                &installed,
                install(&other),
                [&other, &held],
                Some(causes[0]),
            ),
            (&committed, commit(&other), [&held, &other], Some(causes[0])),
            (
                &installed,
                install("null"),
                ["null", &held],
                Some(causes[1]),
            ),
            (
                &installed,
                install(&capitals),
                [&capitals, &held],
                Some(causes[2]),
            ),
            (
                &installed,
                install(&short),
                [&short, &held],
                Some(causes[2]),
            ),
            (&installed, install("7"), ["7", &held], Some(causes[2])),
            (&installed, install(&long), [&long, &held], Some(causes[2])),
            (&installed, install("1.5"), ["1.5", &held], Some(causes[2])),
            (
                &installed,
                install("true"),
                ["true", &held],
                Some(causes[2]),
            ),
            (
                &installed,
                install("[]"),
                ["an array", &held],
                Some(causes[2]),
            ),
            (
                &installed,
                install("{}"),
                ["an object", &held],
                Some(causes[2]),
            ),
            (
                &installed,
                install(r#""o\u001bk\n""#),
                [r#""o\u{1b}k\n""#, &held],
                Some(causes[2]),
            ),
            (&committed, commit("null"), [&held, "null"], Some(causes[2])),
            (
                &both,
                format!("{}{}", install("null"), commit("null")),
                ["null", "null"],
                Some(causes[2]),
            ),
            (
                &both,
                format!("{}{}", install(&capitals), commit(&capitals)),
                [&capitals, &capitals],
                Some(causes[2]),
            ),
        ];
        let forms = [
            (Which::Volume, "the volume's three, those of its arm"),
            (Which::Wire, "the wire's datagram counts"),
        ];
        for (at, (which, form)) in [1, 2].into_iter().zip(forms) {
            let whole = laid(which, lined);
            for (from, to, [first, second], cause) in &rows {
                assert!(whole.contains(*from), "{from}");
                let mut changed = paths.clone();
                changed[at] = scratch.0.join(format!("changed-{at}.samples"));
                put(&changed[at], &whole.replacen(*from, to, 1));
                let stated = format!("install_patches {first} and commit_patches {second}");
                let sentence = match cause {
                    Some(cause) => format!("states {stated}: {cause}"),
                    None => format!(
                        "holds other facts than {form}, install_patches, commit_patches and the digests of \
                         its plan and its tape; it states {stated}"
                    ),
                };
                let (status, out, err) = recorded_run(&changed, &record);
                assert_eq!(
                    (status, out.as_str()),
                    (1, ""),
                    "{to:?} in {:?}",
                    changed[at]
                );
                assert_eq!(
                    err,
                    format!("measure-raw-pair: {:?}: line 1: {sentence}\n", changed[at])
                );
                assert!(absent(&record), "no record for a refused file");
            }
        }
        // Each file states one patch set, and the pair two, whichever file states the other one.
        let digest = &other[1..65];
        for (at, which) in [(1, Which::Volume), (2, Which::Wire)] {
            let mut pair = paths.clone();
            pair[at] = scratch.0.join(format!("other-patches-{at}.samples"));
            fs::write(&pair[at], laid(which, lined).replace(PATCHES, digest)).unwrap();
            let (volume, wire) = match at {
                1 => (digest, PATCHES),
                _ => (PATCHES, digest),
            };
            let (status, out, err) = recorded_run(&pair, &record);
            assert_eq!((status, out.as_str()), (1, ""));
            assert_eq!(
                err,
                format!(
                    "measure-raw-pair: {:?} states the patch set {volume} and {:?} the patch set {wire}\n",
                    pair[1], pair[2]
                )
            );
            assert!(absent(&record), "no record for a refused pair");
        }
        let usage = usage();
        let members = "ahead of those two its facts state install_patches, the SHA-256 on the Patches line of \
                       the build record of the native install that the file's writer linked, or null where \
                       that install gave none, and commit_patches, the SHA-256 of the patch directory of \
                       the checkout that writer was built in, each 64 lowercase hexadecimal digits, and the \
                       two are one digest";
        assert!(usage.contains(members), "the usage states the two members");
        let refusals = "it refuses a file whose facts lack install_patches or commit_patches, state null for \
                        install_patches, the mark of an install that gave no patch set, or state two digests \
                        that differ, with exit 1, standard output empty and no record created, whichever of \
                        the two files it is";
        assert!(usage.contains(refusals), "the usage states the refusals");
        let formed = "A member of another form than 64 lowercase hexadecimal digits is refused the same way, \
                      also where both members hold one text.";
        assert!(usage.contains(formed), "the usage states the members' form");
        let paired = "It refuses a pair whose two files state two patch sets, with both paths and both \
                      digests";
        assert!(
            usage.contains(paired),
            "the usage states the pair's refusal"
        );
    }

    /// `lines` holds a pair of samples files to the run's reference, and agreement of the two files with each
    /// other is no fallback. The control: the fixture pair, whose files state the reference's commit and its
    /// patch set in both members, gives the seven lines as before, the record with the reference as its last
    /// member, and the reference in the last sentence on standard error ahead of the observations. The same
    /// pair with another digest
    /// in both members of both files, valid in every other respect, is refused with and without `--record`:
    /// status 1, the sentence with both paths, the commit and the digest the files state and the
    /// reference's commit and digest, no line and no record. So is a pair that states the reference's digest
    /// under a reference of another commit. A run with no `--reference` is a usage fault, and a reference
    /// that is absent, a directory, longer than its form or of another form ends at status 1 with the
    /// reference's path, ahead of any line: a form with no line feed, a tab between its two words, capitals,
    /// a commit of 39 or 41 digits, a digest of 63 digits or with a line feed inside, the two words in the
    /// other order and no byte; a second line feed and a second space make the file longer than its form.
    /// The usage states the flag, the form, who makes the reference and what it does not show.
    ///
    /// The control and the two pairs that their reference refuses are held for the fixture pair of each
    /// form, [`referenced`]: the volume's file of a refused pair is of that form itself, so a command that
    /// held a pair to its reference only where the volume's file holds no page line fails the case. A
    /// reference that is absent or of another form ends the run ahead of every read of a samples file and
    /// is held once, [`unreferenced`].
    #[test]
    fn lines_refuses_agreeing_pair_for_wrong_patch_set_at_named_commit() {
        FORMS.into_iter().for_each(referenced);
        unreferenced();
    }

    /// The fixture pair of the form `lined` under its reference, and the pairs of that form that their
    /// reference refuses, as the case above states them.
    fn referenced(lined: bool) {
        let (scratch, paths) = planted("raw-pair-reference", lined);
        let (record, reference) = (scratch.0.join("record.json"), scratch.0.join("reference"));
        let named = format!("reference: the commit {COMMIT} with the patch set {PATCHES}");
        let (status, out, err) = recorded_run(&paths, &record);
        assert_eq!(
            (status, out),
            (0, printed(lined)),
            "the pair meets its reference"
        );
        assert_eq!(
            err.lines().nth(ahead(lined) - 1),
            Some(format!("measure-raw-pair: {named}").as_str()),
            "{err}"
        );
        let member =
            format!(",\"reference\":{{\"commit\":\"{COMMIT}\",\"patches\":\"{PATCHES}\"}}}}\n");
        assert!(fs::read_to_string(&record).unwrap().ends_with(&member));
        fs::remove_file(&record).unwrap();
        // Both files state one other digest in both members: they agree with each other.
        let other = PATCHES.replace('9', "8");
        let mut pair = paths.clone();
        for (at, which) in [(1, Which::Volume), (2, Which::Wire)] {
            pair[at] = scratch.0.join(format!("agreeing-{at}.samples"));
            fs::write(&pair[at], laid(which, lined).replace(PATCHES, &other)).unwrap();
        }
        let refused = |stated: &str, expected: &str, patches: &str| {
            format!(
                "{:?} and {:?} name the commit {COMMIT} and state the patch set {stated}, and the reference \
                 names the commit {expected} with the patch set {patches}",
                pair[1], pair[2]
            )
        };
        let sentence = refused(&other, COMMIT, PATCHES);
        let (status, out, err) = recorded_run(&pair, &record);
        assert_eq!((status, out.as_str()), (1, ""));
        assert_eq!(err, format!("measure-raw-pair: {sentence}\n"));
        assert!(
            absent(&record),
            "no record for a pair its reference refuses"
        );
        let unrecorded = decided("linux", "aarch64", &lines(&pair, None));
        assert_eq!(unrecorded, Err((1, sentence)), "with no record asked");
        // The files' digest under a reference of another commit.
        let elsewhere = COMMIT.replace('0', "f");
        fs::write(&reference, stated(&elsewhere, &other)).unwrap();
        let (status, out, err) = recorded_run(&pair, &record);
        assert_eq!((status, out.as_str()), (1, ""));
        let sentence = refused(&other, &elsewhere, &other);
        assert_eq!(err, format!("measure-raw-pair: {sentence}\n"));
        assert!(absent(&record), "no record for a pair of another commit");
    }

    /// A run of `lines` with no reference: the flag left out, and a path that names no file, a directory or
    /// another form. Each ends ahead of every read of a samples file.
    fn unreferenced() {
        let (scratch, paths) = planted("raw-pair-no-reference", false);
        let (record, reference) = (scratch.0.join("record.json"), scratch.0.join("reference"));
        let mut flagless = lines(&paths, Some(&record));
        let at = flagless.iter().position(|word| word == "--reference");
        flagless.drain(at.expect("the flag")..at.unwrap() + 2);
        let fault = decided("linux", "aarch64", &flagless).unwrap_err();
        assert!(
            fault.0 == 2 && fault.1.contains("--reference is missing"),
            "{fault:?}"
        );
        let form = "holds no reference: one line of a commit of 40 lowercase hexadecimal digits, one space and \
                    a patch set's digest of 64 lowercase hexadecimal digits";
        let good = stated(COMMIT, PATCHES);
        let broken = format!("{}\n{}", &PATCHES[..31], &PATCHES[32..]);
        let forms = [
            good.trim_end().to_owned(),
            good.replace(' ', "\t"),
            good.to_uppercase(),
            stated(&COMMIT[1..], PATCHES),
            stated(&format!("{COMMIT}0"), &PATCHES[1..]),
            stated(COMMIT, &PATCHES[1..]),
            stated(COMMIT, &broken),
            stated(PATCHES, COMMIT),
            String::new(),
        ];
        let unread = |cause: &str| {
            let (status, out, err) = recorded_run(&paths, &record);
            assert_eq!((status, out.as_str()), (1, ""), "{cause}");
            let opening = format!("measure-raw-pair: {reference:?}: ");
            assert!(
                err.starts_with(&opening) && err.lines().count() == 1,
                "{err}"
            );
            assert!(err[opening.len()..].starts_with(cause), "{err}");
            assert!(absent(&record), "no record with no reference: {cause}");
        };
        for text in forms {
            fs::write(&reference, &text).unwrap();
            unread(form);
        }
        for longer in [format!("{good}\n"), good.replace(' ', "  ")] {
            fs::write(&reference, longer).unwrap();
            unread("the file is longer than 106 bytes");
        }
        fs::remove_file(&reference).unwrap();
        unread("No such file or directory");
        fs::create_dir(&reference).unwrap();
        unread("the path names no regular file");
        let usage = usage();
        for passage in [
            "measure-raw-pair lines --workload FILE --volume FILE --wire FILE --reference FILE [--record \
             FILE]",
            "--reference FILE is required. FILE holds one line of 106 bytes and no other byte: a commit of 40 \
             lowercase hexadecimal digits, one space, the SHA-256 of that commit's patch set, 64 lowercase \
             hexadecimal digits, and a line feed.",
            "a pair of samples files that names another commit than the reference's or states another patch \
             set than its digest, also where the two files agree with each other",
            "The digest of a reference is taken from the commit's objects, ahead of the samples and never \
             from the files of a build tree",
            "git --no-replace-objects ls-tree COMMIT crates/spdk-sys/native/patches/ lists the commit's \
             patches, each line as 100644 blob, an object's id and the path",
            "git --no-replace-objects cat-file blob ID writes each object's bytes into a file of its name \
             under NEW/crates/spdk-sys/native/patches, for a new directory NEW",
            "bash scripts/tool.sh native-install patches NEW/crates/spdk-sys/native then prints the digest",
            "An entry that is listed otherwise, a link or a directory among them, has no reference by this \
             recipe, which reads no attribute, no replacement object and no file of a work tree",
            "The tool checks no signature: a reference is as good as the party that wrote it",
            "in the record's last member, reference, an object of commit and patches",
        ] {
            assert!(usage.contains(passage), "the usage states: {passage}");
        }
    }

    /// `lines` ends at status 1 at a volume's file whose objects in flight take more commands than the queue
    /// the raw volume case asks its driver for, with the file's path, line 1 and the sentence on standard
    /// error, standard output unwritten and no record made. The fixture pair, whose header states a transfer
    /// of 4,096 bytes and the 59 commands its longest object then takes, is refused: 4 objects of 59 commands
    /// take 236 where the case asks for 64. At a concurrency of 16, where the case asks for 64 as well, a
    /// matching pair whose header states 5 commands at a transfer of 49,152 bytes is refused, 80 commands,
    /// and one that states 4 at 65,536 bytes, 64 commands, gives the seven lines and the record. At depth 16
    /// the volume's 400 writes are 25 batches that start 40,000 microseconds apart, so the ten tenths of the
    /// part's second hold two and three batches in turn, where the fixture pair's hold 40 rows each: the
    /// line `fill-throughput` keeps its value, and its least tenth is 17,183,060 bytes a second and its
    /// greatest 44,482,580. The six other lines are the fixture pair's. The usage
    /// states the queue. The case runs over the fixture pair of each form, [`queued`]: each volume's file of
    /// the case is of that form itself, the refused ones among them.
    #[test]
    fn lines_ends_at_a_volume_s_file_of_more_commands_than_the_case_s_queue_holds() {
        FORMS.into_iter().for_each(queued);
    }

    /// The volume's files whose headers state their commands, in the form `lined`, as the case above
    /// states them.
    fn queued(lined: bool) {
        let (scratch, paths) = planted("raw-pair-queue", lined);
        let record = scratch.0.join("record.json");
        let whole = "\"transfer_bytes\":262144,\"large_commands\":1";
        let stated = |text: String, transfer: u64, commands: u64| {
            let facts = format!("\"transfer_bytes\":{transfer},\"large_commands\":{commands}");
            assert!(text.contains(whole), "the fixture's facts");
            text.replacen(whole, &facts, 1)
        };
        let refused = |paths: &[PathBuf; 3], reason: &str| {
            let (status, out, err) = recorded_run(paths, &record);
            assert_eq!((status, out.as_str()), (1, ""), "{reason}");
            assert_eq!(
                err,
                format!("measure-raw-pair: {:?}: line 1: {reason}\n", paths[1])
            );
            assert!(absent(&record), "no record for a refused pair");
        };
        let mut split = paths.clone();
        split[1] = scratch.0.join("split-volume.samples");
        fs::write(&split[1], stated(laid(Which::Volume, lined), 4096, 59)).unwrap();
        refused(
            &split,
            "gives 4 objects of the longest class 236 commands, more than the 64 the raw volume case asks \
             its driver to hold",
        );
        let deep = ["deep.json", "deep-volume.samples", "deep-wire.samples"];
        let deep = deep.map(|name| scratch.0.join(name));
        let sixteen = WORKLOAD.replace("\"concurrency\":4", "\"concurrency\":16");
        fs::write(&deep[0], sixteen).unwrap();
        fs::write(&deep[2], samples_at(Which::Wire, 3, (16, 1))).unwrap();
        let volume = formed(Which::Volume, lined, samples_at(Which::Volume, 3, (16, 1)));
        fs::write(&deep[1], stated(volume.clone(), 65_536, 4)).unwrap();
        let mut above = deep.clone();
        above[1] = scratch.0.join("above-volume.samples");
        fs::write(&above[1], stated(volume, 49_152, 5)).unwrap();
        refused(
            &above,
            "gives 16 objects of the longest class 80 commands, more than the 64 the raw volume case asks \
             its driver to hold",
        );
        let (status, out, _) = recorded_run(&deep, &record);
        let (shallow, tenths) = (
            "\"low\": 22721330, \"high\": 41351490",
            "\"low\": 17183060, \"high\": 44482580",
        );
        assert_eq!(
            printed(lined).matches(shallow).count(),
            1,
            "the writes' tenths"
        );
        assert_eq!(
            (status, out),
            (0, printed(lined).replacen(shallow, tenths, 1)),
            "16 objects of 4 commands fill the queue of 64"
        );
        assert!(record.exists(), "the record of the pair that is taken");
        let queue =
            format!("{QUEUE_PER_OBJECT} for each object of the concurrency and {QUEUE} at least");
        assert!(usage().contains(&queue), "the usage states the queue");
    }

    /// `lines` ends at status 1 at a workload file whose span is above the 95 GiB the raw volume case prefills,
    /// with the file's path and the member, its value and the ceiling on standard error, standard output
    /// unwritten and no record made: the command refuses the workload ahead of the volume's file, whose reader
    /// holds the same span. A matching pair of the fixture workload with a span of 96 GiB is refused,
    /// and one with a span of 95 GiB gives the seven lines and the record. Each pair matches its workload in
    /// all else: each header names the workload's digest and the digests of its plan and of its tape. The
    /// usage states the span. The workload's refusal stands ahead of every read of the volume's file and is
    /// held once; the pair with a span of 95 GiB is held in each form of its volume's file.
    #[test]
    fn lines_ends_at_a_workload_file_of_a_span_above_the_case_s() {
        let (scratch, _) = planted("raw-pair-span", false);
        let record = scratch.0.join("record.json");
        let planned = |text: String| sha256::hex(text.as_bytes());
        let spanned = |gib: u64, lined: bool| {
            let text = WORKLOAD.replace("\"volume_gib\":1", &format!("\"volume_gib\":{gib}"));
            let wide = Workload::read(text.as_bytes()).expect("the workload reads");
            let plan = plan_text(4, 1).replace("volume_gib 1\n", &format!("volume_gib {gib}\n"));
            let plans = [planned(plan_text(4, 1)), planned(plan)];
            let tapes = [tape_sha256(&workload(), 3), tape_sha256(&wide, 3)];
            assert_ne!(plans[0], plans[1], "the plan of the other span");
            let renamed = |which| {
                let text = laid(which, lined).replacen(workload().sha256(), wide.sha256(), 1);
                assert!(
                    text.contains(&plans[0]) && text.contains(&tapes[0]),
                    "the fixture's plan and tape"
                );
                let text = text.replacen(&plans[0], &plans[1], 1);
                text.replacen(&tapes[0], &tapes[1], 1)
            };
            let names = ["span.json", "span-volume.samples", "span-wire.samples"];
            let paths = names.map(|name| scratch.0.join(format!("{gib}-{lined}-{name}")));
            fs::write(&paths[0], text).unwrap();
            fs::write(&paths[1], renamed(Which::Volume)).unwrap();
            fs::write(&paths[2], renamed(Which::Wire)).unwrap();
            paths
        };
        let above = spanned(96, false);
        let (status, out, err) = recorded_run(&above, &record);
        assert_eq!((status, out.as_str()), (1, ""));
        let reason = "sizes.volume_gib: 96 is above the ceiling of 95";
        assert_eq!(err, format!("measure-raw-pair: {:?}: {reason}\n", above[0]));
        assert!(absent(&record), "no record for a refused pair");
        for lined in FORMS {
            let (status, out, _) = recorded_run(&spanned(95, lined), &record);
            assert_eq!((status, out), (0, printed(lined)), "a span of 95 GiB");
            assert!(record.exists(), "the record of the pair that is taken");
            fs::remove_file(&record).unwrap();
        }
        let span = format!("no span of the volume above {SPAN_GIB_MAX} GiB");
        assert!(usage().contains(&span), "the usage states the span");
    }

    /// `lines` ends at status 1 at a row of a volume's open part that starts with as many rows in flight as the
    /// queue the raw volume case asks for holds commands, 64 at the fixture's concurrency, with the file's
    /// path, the row's line and the sentence on standard error, standard output unwritten and no record made.
    /// The volume's fixture file with every open row ended at the part's end is refused at its 65th open row,
    /// at line 67, which starts with 64 rows in flight, and so is the file whose first 64 open rows end there.
    /// The file whose first 63 open rows end there, with each row behind them ended as the next starts, gives
    /// seven lines and the record. Each of the three files is held so with no page line, and once more with
    /// both readings of the statistics page at every part, as [`paged`] writes them: there the header, the
    /// three lines of the open part's open reading and the part's opening line stand ahead of its rows, so
    /// the 65th open row is line 70. No call states a pilot. The usage states the count.
    #[test]
    fn lines_ends_at_a_volume_s_open_row_that_starts_with_the_case_s_queue_in_flight() {
        let (scratch, paths) = planted("raw-pair-flight", false);
        let record = scratch.0.join("record.json");
        for (form, line) in [("plain", 67), ("paged", 70)] {
            let held = |rows: usize| {
                let mut held = paths.clone();
                held[1] = scratch.0.join(format!("held-{rows}-{form}-volume.samples"));
                let text = held_open(Which::Volume, 4, rows);
                match form {
                    "paged" => put(&held[1], &paged(&text)),
                    _ => put(&held[1], &text),
                }
                held
            };
            for rows in [3000, 64] {
                let flown = held(rows);
                let (status, out, err) = recorded_run(&flown, &record);
                assert_eq!((status, out.as_str()), (1, ""), "{rows} rows, {form}");
                let reason = "starts with the 64 rows of the part open in flight";
                assert_eq!(
                    err,
                    format!("measure-raw-pair: {:?}: line {line}: {reason}\n", flown[1])
                );
                assert!(absent(&record), "no record for a refused file");
            }
            let (status, out, _) = recorded_run(&held(63), &record);
            assert_eq!(
                (status, out.lines().count()),
                (0, 7),
                "63 rows in flight at the start of each row behind them, {form}"
            );
            assert!(record.exists(), "the record of the pair that is taken");
            fs::remove_file(&record).unwrap();
        }
        let count =
            "than the commands of that queue on the volume, where a row takes a command or more";
        assert!(usage().contains(count), "the usage states the count");
    }

    /// `lines` ends at status 1 at a volume's rate part whose first rows, the part's depth of them, do not
    /// all start at or ahead of the first end among them, with the file's path, the row's line and the sentence on
    /// standard error, standard output unwritten and no record made. The volume's fixture file with the rows
    /// of its part `read`, at depth 4, one behind another is refused at the part's fourth row, at line 3,260.
    /// That file holds no page line. The same file with both readings of the statistics page at every part,
    /// as [`paged`] writes them, is turned down at that row with the same sentence, standard output unwritten
    /// and no record made. [`paged`] lays fifteen lines ahead of that row, the three lines of each reading of
    /// the parts `open` and `read-1` and of the open reading of the part `read`, so the row is line 3,275 of
    /// that file. The fixture pair, whose volume starts the rows of that part in batches of four, gives the
    /// seven lines and the record, with its page lines and without them. The usage states the rule.
    #[test]
    fn lines_ends_at_a_volume_s_rate_part_whose_rows_run_one_behind_another() {
        let (scratch, paths) = planted("raw-pair-batch", false);
        let record = scratch.0.join("record.json");
        let mut alone = paths.clone();
        alone[1] = scratch.0.join("serial-volume.samples");
        fs::write(&alone[1], serial("read")).unwrap();
        let (status, out, err) = recorded_run(&alone, &record);
        assert_eq!((status, out.as_str()), (1, ""));
        let reason = "starts behind the end of a row of the part read as one of its first 4 rows, which the \
                      raw volume case starts ahead of the part's first pick of completions";
        assert_eq!(
            err,
            format!("measure-raw-pair: {:?}: line 3260: {reason}\n", alone[1])
        );
        assert!(absent(&record), "no record for a refused file");
        let mut lined = paths.clone();
        lined[1] = scratch.0.join("lined-serial-volume.samples");
        put(&lined[1], &paged(&serial("read")));
        let (status, out, err) = recorded_run(&lined, &record);
        assert_eq!((status, out.as_str()), (1, ""), "with its page lines");
        assert_eq!(
            err,
            format!("measure-raw-pair: {:?}: line 3275: {reason}\n", lined[1])
        );
        assert!(absent(&record), "no record with its page lines");
        for whole in [
            paths.clone(),
            with_page_lines(&paths, "lined-volume.samples"),
        ] {
            let lined = whole[1] != paths[1];
            let (status, out, _) = recorded_run(&whole, &record);
            assert_eq!((status, out), (0, printed(lined)), "batches of four rows");
            assert!(record.exists(), "the record of the pair that is taken");
            fs::remove_file(&record).unwrap();
        }
        let rule = "none of them ended ahead of the start of the depth-th, since the raw volume case starts \
                    the depth's rows ahead of the part's first pick of completions";
        assert!(usage().contains(rule), "the usage states the first batch");
    }

    /// `lines` ends at status 1 at a volume's file whose header and opening line state the open part and that
    /// holds no row of it, with the file's path, line 3 and the sentence on standard error, standard output
    /// unwritten and no record made: the file that ends behind the opening line, and the one that closes the
    /// part there. The reader reserves the part's rows behind its first row, so neither run asks for the
    /// stated rows' memory, which the reader's own case counts. The case runs over both forms of the
    /// volume's file, [`rowless`]: in the file with its page lines the three lines of the open part's open
    /// reading stand ahead of the part's opening line, so the file's end and the closing line are line 6.
    #[test]
    fn lines_ends_at_a_volume_s_file_whose_open_part_holds_no_row() {
        FORMS.into_iter().for_each(rowless);
    }

    /// The volume's files of the form `lined` whose open part holds no row, as the case above states them.
    fn rowless(lined: bool) {
        let (scratch, paths) = planted("raw-pair-rowless", lined);
        let record = scratch.0.join("record.json");
        let text = laid(Which::Volume, lined);
        // The lines ahead of the open part's first row: the header and the part's opening line, and between
        // them, in the file with its page lines, the three lines of the part's open reading.
        let led = if lined { 5 } else { 2 };
        let opening: String = text
            .lines()
            .take(led)
            .map(|line| format!("{line}\n"))
            .collect();
        let closing = text
            .lines()
            .nth(3000 + led)
            .expect("the open part's closing line");
        assert!(closing.starts_with("{\"part\":\"open\",\"end_us\":"));
        let short = "the part open holds another count of rows than the open section's steady span";
        for (name, held, reason) in [
            ("ended", opening.clone(), "the part open is not closed"),
            ("closed", format!("{opening}{closing}\n"), short),
        ] {
            let mut rowless = paths.clone();
            rowless[1] = scratch.0.join(format!("{name}-volume.samples"));
            fs::write(&rowless[1], held).unwrap();
            let (status, out, err) = recorded_run(&rowless, &record);
            assert_eq!((status, out.as_str()), (1, ""), "{name}");
            assert_eq!(
                err,
                format!(
                    "measure-raw-pair: {:?}: line {}: {reason}\n",
                    rowless[1],
                    led + 1
                )
            );
            assert!(absent(&record), "no record for a refused file");
        }
    }

    /// `lines` ends at status 1 at a schedule whose room the allocator refuses, with the tape's seed and the
    /// sentence of what found no memory on standard error, standard output unwritten and no record made,
    /// where an allocation that cannot fail would end the run. The fixture's schedule asks for the 48,000
    /// bytes of its 3,000 open rows and for the 105,800 bytes that bound its tape's text. Under an allocator
    /// that refuses a request of the rows' bytes, and under one that takes them and refuses the text's, the
    /// run ends with that reservation's sentence. Under no limit the pair gives the seven lines and the
    /// record. The case runs over the fixture pair of each form, [`roomless`]: the schedule is built behind
    /// the two headers and ahead of the volume's rows.
    #[test]
    fn lines_ends_at_a_schedule_whose_room_the_allocator_refuses() {
        FORMS.into_iter().for_each(roomless);
    }

    /// The fixture pair of the form `lined` under the two limits of the case above, and under none.
    fn roomless(lined: bool) {
        let (scratch, paths) = planted("raw-pair-roomless", lined);
        let record = scratch.0.join("record.json");
        for (limit, what) in [
            (
                47_999,
                "the schedule's open section finds no memory for its 48000 bytes",
            ),
            (
                105_799,
                "the tape's text finds no memory for its 105800 bytes",
            ),
        ] {
            let (status, out, err) = limited(limit, || recorded_run(&paths, &record));
            assert_eq!((status, out.as_str()), (1, ""), "{what}");
            assert_eq!(
                err,
                format!("measure-raw-pair: the tape of the seed 3: {what}\n")
            );
            assert!(
                absent(&record),
                "no record for a schedule that is not built"
            );
        }
        let (status, out, _) = recorded_run(&paths, &record);
        assert_eq!((status, out), (0, printed(lined)));
        assert!(record.exists(), "the record of the pair that is taken");
    }
}
