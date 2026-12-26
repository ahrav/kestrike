use std::ffi::OsString;
use std::path::Path;

use super::super::member::{Member, split};
use super::super::third::{ACKED, Composed};
use super::{Word, arguments, judged, short_of_full};
use crate::measure::judge;
use crate::measure::samples::Samples;
use crate::measure::sha256;
use crate::measure::workload::Workload;

const FIXTURES: &str =
    "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures";

fn golden(name: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = top.join(FIXTURES).join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{name}: {error}"))
}

struct Files {
    workload: String,
    samples: String,
    composed: String,
}

fn files() -> Files {
    Files {
        workload: golden("workload.json"),
        samples: golden("samples.jsonl"),
        composed: golden("composed.jsonl"),
    }
}

impl Files {
    fn judged(&self, targets: Option<&str>) -> Result<super::Judged, String> {
        let targets = targets.map(str::as_bytes);
        let mut samples = self.samples.clone().into_bytes();
        let composed = sealed(&self.composed, &self.samples);
        judged(
            self.workload.as_bytes(),
            &mut samples,
            composed.as_bytes(),
            targets,
        )
    }

    fn refusal(&self) -> String {
        match self.judged(None) {
            Ok(judged) => panic!("the files are judged: {judged:?}"),
            Err(refused) => refused,
        }
    }
}

fn sealed(composed: &str, samples: &str) -> String {
    format!(
        "{composed}{{\"composed_sha256\":\"{}\",\"samples_sha256\":\"{}\"}}\n",
        sha256::hex(composed.as_bytes()),
        sha256::hex(samples.as_bytes())
    )
}

fn changed(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

const RECOVERED: &str = "\"target\": \"made-composed.first-recovered-hit\"";
const NOT_FULL: &str = "the run is no run of a full volume and enters no row: ";
const UNEVICTED: &str = "load, steady and saturation evicted nothing";
const UNREPLACED: &str = "steady acknowledged no replace";
const UNINVALIDATED: &str = "steady acknowledged no invalidation of a held key";
const RESTART_REPLACES: &str = "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":5}},\"evicted\":0,\"held\":0,\"history\":9";

#[test]
fn the_golden_run_s_files_judge_to_the_lines_of_the_present_judge_for_its_samples() {
    let files = files();
    let judged = files.judged(None).unwrap();
    let plain = split(files.workload.as_bytes()).unwrap().plain;
    let workload = Workload::read(plain.as_bytes()).unwrap();
    let own = sha256::hex(files.workload.as_bytes());
    let samples = changed(&files.samples, &own, workload.sha256());
    let samples = Samples::read(samples.as_bytes()).unwrap();
    let present = judge::judge(&workload, &samples).unwrap();
    assert_eq!(judged.lines, present.text());
    let (first, others) = judged.notes.split_first().unwrap();
    assert_eq!(*first, format!("{NOT_FULL}{UNEVICTED}"));
    assert_eq!(others, present.notes());
    assert!(judged.lines.lines().count() >= 4, "{}", judged.lines);
    assert!(judged.lines.contains(RECOVERED));
    let unsplit = Workload::read(files.workload.as_bytes()).unwrap_err();
    assert_eq!(unsplit.to_string(), "composition: the key is unknown");
}

fn recovered(value: &str) -> String {
    format!(
        "MEASURE {{\"target\": \"made-composed.first-recovered-hit\", \"value\": {value}, \"low\": {value}, \"high\": {value}}}\n"
    )
}

fn spanning(files: &Files, seconds: u64) -> Files {
    let span = format!("\"restart_span_s\": {seconds}");
    let workload = changed(&files.workload, "\"restart_span_s\": 3", &span);
    let (was, is) = (
        sha256::hex(files.workload.as_bytes()),
        sha256::hex(workload.as_bytes()),
    );
    Files {
        samples: changed(&files.samples, &was, &is),
        composed: changed(&files.composed, &was, &is),
        workload,
    }
}

#[test]
fn the_first_recovered_hit_is_the_first_hit_that_no_acknowledged_write_of_its_key_ended_ahead_of() {
    let whole = files().judged(None).unwrap();
    assert!(
        whole.lines.contains(&recovered("0.517500")),
        "key 4's hit ends at 8389250, 517500 us behind the command at 7871750"
    );
    let acked = RESTART_REPLACES.replace("\"acked\":0", "\"acked\":1");
    let acked = acked.replace("\"refused\":5", "\"refused\":4");
    let acked = acked.replace("\"history\":9", "\"history\":8");
    let summed = changed(&files().composed, RESTART_REPLACES, &acked);
    let with = |row: &str, acknowledged: &str| Files {
        composed: changed(&summed, row, acknowledged),
        ..files()
    };
    let first = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]";
    let note = "first-recovered-hit: the restart acknowledged 1 replaces inside its span; a hit that ends behind such a replace of its key is no recovered hit";

    let of_another_key = with(first, &first.replace("refused", "acked"));
    let judged = of_another_key.judged(None).unwrap();
    assert_eq!(judged.lines, whole.lines, "key 4's hit stays the first");
    let (last, others) = judged.notes.split_last().unwrap();
    assert_eq!((last.as_str(), others), (note, whole.notes.as_slice()));

    let of_its_key = with(
        first,
        "[7871750,7875250,7877500,\"replace\",4,200000,\"acked\"]",
    );
    let judged = of_its_key.judged(None).unwrap();
    let moved = whole
        .lines
        .replace(&recovered("0.517500"), &recovered("1.002000"));
    assert_eq!(judged.lines, moved, "key 0's hit ends at 8873750");

    let later = "[8705083,8706000,8709500,\"replace\",4,200000,\"refused\"]";
    let behind_the_hit = with(later, &later.replace("refused", "acked"));
    let judged = behind_the_hit.judged(None).unwrap();
    assert_eq!(
        judged.lines, whole.lines,
        "the replace ends behind key 4's hit"
    );

    let none = spanning(&of_its_key, 1).judged(None).unwrap();
    assert!(
        none.lines.contains(&recovered("1.000000")),
        "a span of 1 s ends at 8871750, ahead of key 0's hit: {}",
        none.lines
    );
    let left = format!("{note}, and none is left: the line reads restart_span_s");
    assert_eq!(none.notes.last(), Some(&left));

    let at_the_end = with(
        later,
        "[8705083,8706000,8871750,\"replace\",4,200000,\"acked\"]",
    );
    let judged = spanning(&at_the_end, 1).judged(None).unwrap();
    assert_eq!(
        judged.notes.last().map(String::as_str),
        Some(note),
        "8871750 ends the span of 1 s"
    );
    let past_the_end = with(
        later,
        "[8705083,8706000,8871751,\"replace\",4,200000,\"acked\"]",
    );
    let last = "[10705083,10707000,10709750,\"replace\",1,200000,\"refused\"]";
    let behind_the_span = with(last, &last.replace("refused", "acked"));
    let plain = spanning(&files(), 1).judged(None).unwrap();
    assert!(plain.lines.contains(&recovered("0.517500")));
    assert_eq!(
        spanning(&behind_the_span, 1).judged(None).as_ref(),
        Ok(&plain)
    );
    assert_eq!(spanning(&past_the_end, 1).judged(None).as_ref(), Ok(&plain));

    let targets = "{\"kind\": \"made-composed\", \"targets\": [{\"id\": \"made-composed.fill-throughput\", \"description\": \"d\", \"unit\": \"bytes/s\", \"direction\": \"higher\", \"value\": 1, \"noise_floor\": 0, \"rule\": \"median\", \"runs\": 5, \"phase\": \"load\"}]}";
    let selected = of_its_key.judged(Some(targets)).unwrap();
    assert_eq!(selected.lines.lines().count(), 1);
    assert!(!selected.lines.contains(RECOVERED));
}

#[test]
fn files_of_another_digest_run_seed_or_member_and_a_run_short_of_five_phases_are_refused() {
    let whole = files();
    let own = sha256::hex(whole.workload.as_bytes());
    let other = "0".repeat(64);
    let composed = |composed: String| Files {
        composed,
        ..files()
    };
    let samples = |samples: String| Files { samples, ..files() };
    assert_eq!(
        composed(changed(&whole.composed, &own, &other)).refusal(),
        "the composed file names another workload file's digest"
    );
    assert_eq!(
        samples(changed(&whole.samples, &own, &other)).refusal(),
        "the samples file names another workload file's digest"
    );
    let renamed = changed(
        &whole.samples,
        "\"run\":\"made-run-1\"",
        "\"run\":\"made-run-2\"",
    );
    assert_eq!(
        samples(renamed).refusal(),
        "the samples file and the composed file name two runs, kinds or seeds"
    );
    let seeded = changed(&whole.composed, "\"seed\":34", "\"seed\":35");
    assert_eq!(
        composed(seeded).refusal(),
        "the composed file names another kind, or a seed that is none of the workload's"
    );
    let retired = changed(
        &whole.composed,
        "\"retired_units\":150",
        "\"retired_units\":151",
    );
    assert_eq!(
        composed(retired).refusal(),
        "the composed file states another retired_units or attach_budget_bytes than the workload's"
    );
    let budgeted = changed(
        &whole.composed,
        "\"attach_budget_bytes\":268435456",
        "\"attach_budget_bytes\":536870912",
    );
    assert_eq!(
        composed(budgeted).refusal(),
        "the composed file states another retired_units or attach_budget_bytes than the workload's"
    );
    let two_seeds = of_workload(&whole, "\"seeds\": [34]", "\"seeds\": [34, 35]");
    assert!(
        two_seeds.judged(None).is_ok(),
        "the control: both files name seed 34"
    );
    let two_runs = "the samples file and the composed file name two runs, kinds or seeds";
    let of_the_composed = Files {
        composed: changed(&two_seeds.composed, "\"seed\":34", "\"seed\":35"),
        samples: two_seeds.samples.clone(),
        workload: two_seeds.workload.clone(),
    };
    assert_eq!(
        of_the_composed.refusal(),
        two_runs,
        "the composed file's seed alone"
    );
    let of_the_samples = Files {
        samples: changed(&two_seeds.samples, "\"seed\":34", "\"seed\":35"),
        composed: two_seeds.composed.clone(),
        workload: two_seeds.workload.clone(),
    };
    assert_eq!(
        of_the_samples.refusal(),
        two_runs,
        "the samples file's seed alone"
    );
    let cut = whole.composed.lines().count() - 1;
    let short: String = (whole.composed.split_inclusive('\n').take(cut)).collect();
    assert_eq!(
        composed(short).refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let open = changed(
        &whole.composed,
        "\"elapsed_us\":2838500",
        "\"elapsed_us\":null",
    );
    assert_eq!(
        composed(open).refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let counted = changed(&whole.composed, "\"hit\":211", "\"hit\":210");
    assert_eq!(
        composed(counted).refusal(),
        "the composed file counts the rows of phase saturation otherwise than the files hold them"
    );
    let rows = changed(
        &whole.composed,
        RESTART_REPLACES,
        &RESTART_REPLACES.replace("\"refused\":5", "\"refused\":6"),
    );
    assert_eq!(
        composed(rows).refusal(),
        "the composed file counts the rows of phase restart otherwise than the files hold them"
    );
    let unread = changed(&whole.composed, "\"rows\":8", "\"rows\":7");
    assert_eq!(composed(unread).refusal(), "the composed file: line 20");
    let swapped = changed(
        &whole.composed,
        "\"get\":{\"acked\":0,\"error\":0,\"hit\":211,\"mismatched\":0,\"miss\":1,",
        "\"get\":{\"acked\":0,\"error\":0,\"hit\":210,\"mismatched\":0,\"miss\":2,",
    );
    assert_eq!(
        composed(swapped).refusal(),
        "the composed file counts the rows of phase saturation otherwise than the files hold them"
    );
    let unacked = changed(
        &whole.composed,
        "[6856833,6858500,6860250,\"replace\",2,4096,\"acked\"]",
        "[6856833,6858500,6860250,\"replace\",2,4096,\"refused\"]",
    );
    assert_eq!(
        composed(unacked).refusal(),
        "the composed file counts the rows of phase steady otherwise than the files hold them"
    );
    let outside = "the composed file holds a row of phase steady intended ahead of the phase's command in the samples, or of its begin where it holds none, or ended behind its end, of a key outside the population or of a size of no class with a weight";
    for (from, to) in [
        ("[6856833,6858500,6860250,", "[6856833,6858500,6860251,"),
        ("[5023500,5024250,5026500,", "[5023499,5023499,5026500,"),
        ("[5023500,5024250,5026500,", "[5023499,5024250,5026500,"),
        (
            "\"replace\",2,4096,\"acked\"]\n{",
            "\"replace\",8,4096,\"acked\"]\n{",
        ),
        (
            "\"replace\",2,4096,\"acked\"]\n{",
            "\"replace\",2,4097,\"acked\"]\n{",
        ),
    ] {
        assert_eq!(
            composed(changed(&whole.composed, from, to)).refusal(),
            outside,
            "{to}"
        );
    }
    let long = changed(
        &whole.composed,
        "\"rows\":8",
        &format!("\"rows\":{}8", "0".repeat(1 << 16)),
    );
    assert_eq!(
        composed(long).refusal(),
        "the composed file: line 20 holds more than 65536 bytes"
    );
    let plain = Files {
        workload: split(whole.workload.as_bytes()).unwrap().plain,
        ..files()
    };
    assert_eq!(
        plain.refusal(),
        "the workload: composition: the key is missing"
    );
}

#[test]
fn a_targets_file_keeps_the_lines_it_names_and_notes_the_others() {
    let files = files();
    let targets = "{\"kind\": \"made-composed\", \"targets\": [{\"id\": \"made-composed.fill-throughput\", \"description\": \"d\", \"unit\": \"bytes/s\", \"direction\": \"higher\", \"value\": 1, \"noise_floor\": 0, \"rule\": \"median\", \"runs\": 5, \"phase\": \"load\"}]}";
    let judged = files.judged(Some(targets));
    let judged = judged.unwrap_or_else(|refused| panic!("{refused}"));
    assert_eq!(judged.lines.lines().count(), 1);
    assert!(judged.lines.contains("made-composed.fill-throughput"));
    let left = |note: &&String| note.contains("left out; the targets file holds no such target");
    assert_eq!(judged.notes.iter().filter(left).count(), 9);
    assert_eq!(
        judged.notes.first(),
        Some(&format!("{NOT_FULL}{UNEVICTED}")),
        "the full-volume note stands ahead of the notes on the lines the targets file leaves out"
    );
    let other = targets.replace("\"kind\": \"made-composed\"", "\"kind\": \"ebs\"");
    let refused = files.judged(Some(&other)).unwrap_err();
    assert!(refused.starts_with("the targets file: "), "{refused}");
}

#[test]
fn the_words_take_their_flags_and_refuse_a_missing_or_unknown_one() {
    let words = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    let tape = arguments(&words(&["tape", "--workload", "w.json", "--seed", "7"]));
    assert_eq!(
        tape,
        Ok(Word::Tape {
            workload: "w.json".into(),
            seed: Some(7)
        })
    );
    let judge = [
        "judge",
        "--workload",
        "w",
        "--samples",
        "s",
        "--composed",
        "c",
    ];
    let judge = arguments(&words(&judge));
    assert_eq!(
        judge,
        Ok(Word::Judge {
            workload: "w".into(),
            samples: "s".into(),
            composed: "c".into(),
            targets: None
        })
    );
    let refused = |given: &[&str]| arguments(&words(given)).unwrap_err();
    assert_eq!(refused(&[]), "the word is missing");
    assert_eq!(refused(&["samples"]), "unknown word \"samples\"");
    assert_eq!(refused(&["tape", "--workload", "w"]), "--seed is missing");
    assert_eq!(refused(&["tape", "--seed", "1"]), "--workload is missing");
    assert_eq!(
        refused(&["tape", "--workload", "w", "--seed", "x"]),
        "the seed \"x\" is no integer"
    );
    assert_eq!(
        refused(&["judge", "--workload", "w", "--samples", "s"]),
        "--composed is missing"
    );
    assert_eq!(refused(&["judge", "--gets"]), "unknown argument \"--gets\"");
}

#[test]
fn the_judge_restates_the_digest_in_the_samples_it_is_given_and_copies_no_row() {
    let files = files();
    let plain = split(files.workload.as_bytes()).unwrap().plain;
    let (own, inner) = (
        sha256::hex(files.workload.as_bytes()),
        sha256::hex(plain.as_bytes()),
    );
    let mut samples = files.samples.clone().into_bytes();
    let composed = sealed(&files.composed, &files.samples);
    let composed = composed.as_bytes();
    let whole = judged(files.workload.as_bytes(), &mut samples, composed, None).unwrap();
    assert_eq!(
        String::from_utf8(samples).unwrap(),
        changed(&files.samples, &own, &inner)
    );
    let spaced = Files {
        samples: changed(
            &files.samples,
            "\"workload_sha256\":\"",
            "\"workload_sha256\": \"",
        ),
        ..files
    };
    assert_eq!(
        spaced.judged(None),
        Ok(whole),
        "a header with a space behind a colon"
    );
}

#[test]
fn a_phase_that_counts_failed_writes_beside_revoked_fills_gets_a_note_and_either_alone_gets_none() {
    let files = files();
    let whole = files.judged(None).unwrap();
    let steady = "\"phase\":\"steady\",\"refused\":{},";
    let revoked = "\"phase\":\"steady\",\"refused\":{\"revoked\":2},";
    let failed = "\"rows\":7,\"writes_failed\":0}";
    let with = |causes: &str, writes: &str| {
        let mut composed = changed(&changed(&files.composed, steady, causes), failed, writes);
        if causes == revoked {
            for row in [
                "[5690166,5691250,5693500,\"replace\",2,4096,\"acked\"]",
                "[5856833,5858250,5861750,\"replace\",4,200000,\"acked\"]",
            ] {
                composed = changed(&composed, row, &row.replace("acked", "refused"));
            }
            composed = changed(
                &composed,
                "\"replace\":{\"acked\":4,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
                "\"replace\":{\"acked\":2,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":2}",
            );
        }
        Files {
            composed,
            ..self::files()
        }
    };
    let noted = with(revoked, "\"rows\":7,\"writes_failed\":3}")
        .judged(None)
        .unwrap();
    assert_eq!(noted.lines, whole.lines);
    let note = "phase steady: 3 payload write commands failed and 2 fills or replaces count as revoked; a failed write of a fill behind an accepted invalidation of its key reads as revoked";
    let added: Vec<&String> = (noted.notes.iter())
        .filter(|note| !whole.notes.contains(note))
        .collect();
    assert_eq!(added, [note]);
    let alone = with(steady, "\"rows\":7,\"writes_failed\":3}")
        .judged(None)
        .unwrap();
    assert_eq!(alone, whole);
    let alone = with(revoked, failed).judged(None).unwrap();
    assert_eq!(alone, whole);
}

#[test]
fn the_judge_holds_both_files_to_the_digests_of_the_composed_file_s_last_line() {
    let files = files();
    let whole = files.judged(None).unwrap();
    let by_the_cell = golden("composed-sealed.jsonl");
    assert_eq!(by_the_cell, sealed(&files.composed, &files.samples));
    let judge = |samples: &str, composed: &str| {
        let mut samples = samples.to_owned().into_bytes();
        judged(
            files.workload.as_bytes(),
            &mut samples,
            composed.as_bytes(),
            None,
        )
    };
    assert_eq!(judge(&files.samples, &by_the_cell), Ok(whole));
    let other = "the composed file's last line states another digest than its bytes hold";
    for (from, to) in [
        ("[5190166,5191250,5192250,", "[5190166,5191250,5192251,"),
        (
            "[8538416,8540250,8542500,\"replace\",2,4096,\"refused\"]\n[8705083,8706000,8709500,\"replace\",4,200000,\"refused\"]",
            "[8538416,8540250,8542500,\"replace\",4,200000,\"refused\"]\n[8705083,8706000,8709500,\"replace\",2,4096,\"refused\"]",
        ),
        ("\"us\":564500", "\"us\":564499"),
    ] {
        let edited = changed(&by_the_cell, from, to);
        assert_eq!(
            judge(&files.samples, &edited),
            Err(other.to_owned()),
            "{to}"
        );
    }
    let samples = changed(
        &files.samples,
        "[8371750,8373500,8389250,\"get\",4,200000,\"hit\"]",
        "[8371750,8373500,8389249,\"get\",4,200000,\"hit\"]",
    );
    assert_eq!(
        judge(&samples, &by_the_cell),
        Err("the composed file's last line states another samples file's digest".to_owned())
    );
    let unsealed = "the composed file: the last line states no digests";
    assert_eq!(
        judge(&files.samples, &files.composed),
        Err(unsealed.to_owned())
    );
    let upper = by_the_cell.replace(
        "\"composed_sha256\":\"57be633b",
        "\"composed_sha256\":\"57BE633B",
    );
    assert_ne!(upper, by_the_cell);
    assert_eq!(judge(&files.samples, &upper), Err(unsealed.to_owned()));
}

#[test]
fn a_mutation_row_intended_ahead_of_its_phase_s_command_is_refused_and_one_at_the_command_is_taken()
{
    let whole = files();
    assert!(
        whole
            .samples
            .contains("{\"phase\":\"restart\",\"begin_us\":7871250,\"command_us\":7871750}\n")
    );
    let at_the_command = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]\n";
    assert!(whole.composed.contains(at_the_command));
    assert!(whole.judged(None).is_ok(), "a row intended at 7871750");

    let ahead =
        format!("[7871250,7871300,7871500,\"replace\",4,200000,\"acked\"]\n{at_the_command}");
    let composed = changed(&whole.composed, at_the_command, &ahead);
    let acked = RESTART_REPLACES.replace("\"acked\":0", "\"acked\":1");
    let composed = changed(&composed, RESTART_REPLACES, &acked);
    let composed = changed(
        &composed,
        "\"invalidate\":3,\"replace\":5}",
        "\"invalidate\":3,\"replace\":6}",
    );
    let composed = changed(&composed, "\"rows\":8", "\"rows\":9");
    let between = Files {
        composed,
        ..files()
    };
    assert_eq!(
        between.refusal(),
        "the composed file holds a row of phase restart intended ahead of the phase's command in the samples, or of its begin where it holds none, or ended behind its end, of a key outside the population or of a size of no class with a weight",
        "a replace of key 4 acknowledged between the restart's begin at 7871250 and its command"
    );
}

#[test]
fn a_samples_file_whose_first_line_passes_4096_bytes_or_holds_no_line_feed_is_refused_at_line_1() {
    let whole = files();
    let judged = whole.judged(None).unwrap();
    let header = whole.samples.lines().next().unwrap();
    let padded = |bytes: usize| {
        let spaces = " ".repeat(bytes - header.len());
        let line = header.replacen("\"kind\":", &format!("\"kind\":{spaces}"), 1);
        assert_eq!(line.len(), bytes);
        Files {
            samples: whole.samples.replacen(header, &line, 1),
            ..files()
        }
    };
    assert_eq!(padded(4096).judged(None).as_ref(), Ok(&judged));
    let long = "the samples file: line 1: is longer than 4096 bytes";
    assert_eq!(padded(4097).refusal(), long);
    for bytes in [4097, 1 << 20] {
        let numbers = format!("[{}]\n", "0,".repeat(bytes / 2 - 1) + "0");
        assert!(numbers.len() > bytes);
        let rows = Files {
            samples: format!("{numbers}{}", whole.samples),
            ..files()
        };
        assert_eq!(
            rows.refusal(),
            long,
            "a first line of {bytes} bytes of numbers"
        );
    }
    let unended = Files {
        samples: header.to_owned(),
        ..files()
    };
    assert_eq!(
        unended.refusal(),
        "the samples file: line 1: ends with no line feed"
    );
    let empty = Files {
        samples: String::new(),
        ..files()
    };
    assert_eq!(
        empty.refusal(),
        "the samples file: line 1: ends with no line feed"
    );
}

#[test]
fn a_run_whose_id_is_the_workload_file_s_digest_is_judged_and_a_second_digest_member_is_refused() {
    let whole = files();
    let judged = whole.judged(None).unwrap();
    let digest = sha256::hex(whole.workload.as_bytes());
    let named = format!("\"run\":\"{digest}\"");
    let of_the_digest = Files {
        samples: changed(&whole.samples, "\"run\":\"made-run-1\"", &named),
        composed: changed(&whole.composed, "\"run\":\"made-run-1\"", &named),
        ..files()
    };
    assert_eq!(of_the_digest.samples.matches(&digest).count(), 2);
    assert_eq!(of_the_digest.judged(None).as_ref(), Ok(&judged));

    let other = "the samples file names another workload file's digest";
    let member = format!("\"workload_sha256\":\"{digest}\"");
    let twice = Files {
        samples: changed(&whole.samples, &member, &format!("{member},{member}")),
        ..files()
    };
    assert_eq!(twice.refusal(), other);
    let another = Files {
        samples: changed(
            &of_the_digest.samples,
            &member,
            &format!("\"workload_sha256\":\"{}\"", "0".repeat(64)),
        ),
        ..files()
    };
    assert_eq!(
        another.refusal(),
        other,
        "the run's id alone holds the digest"
    );
}

fn lined(text: &str, number: usize, from: &str, to: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    lines[number - 1] = changed(&lines[number - 1], from, to);
    lines.join("\n") + "\n"
}

#[test]
fn a_run_short_of_the_full_volume_condition_is_named_ahead_of_the_other_notes_and_keeps_its_lines()
{
    let files = files();
    let whole = files.judged(None).unwrap();
    let (first, others) = whole.notes.split_first().unwrap();
    assert_eq!(
        *first,
        format!("{NOT_FULL}{UNEVICTED}"),
        "the golden run evicts nothing, and its steady acknowledges 4 replaces and 3 invalidations of held keys"
    );
    let with = |composed: String| {
        let files = Files {
            composed,
            ..self::files()
        };
        files.judged(None).unwrap()
    };
    let evicting = |line: usize| lined(&files.composed, line, "\"evicted\":0", "\"evicted\":1");
    for (line, phase) in [(2, "load"), (10, "steady"), (11, "saturation")] {
        let full = with(evicting(line));
        assert_eq!(full.notes, others, "an eviction of {phase}");
        assert_eq!(full.lines, whole.lines, "{phase}");
    }
    for (line, phase) in [(20, "restart"), (21, "refill")] {
        assert_eq!(with(evicting(line)), whole, "an eviction of {phase}");
    }
    let looked = |held: u64, absent: u64| {
        let line = lined(&evicting(2), 10, "\"held\":3", &format!("\"held\":{held}"));
        with(lined(
            &line,
            10,
            "\"absent\":0",
            &format!("\"absent\":{absent}"),
        ))
    };
    for (absent, what) in [(3, "an absent key"), (0, "a key whose lookup failed")] {
        assert_eq!(
            looked(0, absent).notes.first(),
            Some(&format!("{NOT_FULL}{UNINVALIDATED}")),
            "each of steady's three acknowledged invalidations is of {what}"
        );
    }
    assert_eq!(
        looked(1, 0).notes,
        others,
        "one of the three is of a held key"
    );
    let unheld = with(lined(&files.composed, 10, "\"held\":3", "\"held\":0"));
    assert_eq!(
        unheld.notes.first(),
        Some(&format!("{NOT_FULL}{UNEVICTED}; {UNINVALIDATED}"))
    );
    assert_eq!(unheld.lines, whole.lines);

    let sealed = sealed(&files.composed, &files.samples);
    let mut phases = Composed::read(sealed.as_bytes()).unwrap().phases;
    let member = split(files.workload.as_bytes()).unwrap().member;
    assert_eq!(short_of_full(&phases, &member), [UNEVICTED]);
    phases[2].evicted = 1;
    assert_eq!(short_of_full(&phases, &member), [""; 0]);
    assert_eq!(phases[1].ended[3][ACKED], 4);
    phases[1].ended[3][ACKED] = 0;
    assert_eq!(short_of_full(&phases, &member), [UNREPLACED]);
    let no_replaces = Member {
        replace_share: (0, 1),
        ..member
    };
    assert_eq!(short_of_full(&phases, &no_replaces), [""; 0]);
    assert_eq!((phases[1].held, phases[1].absent), (3, 0));
    phases[1].held = 0;
    assert_eq!(
        short_of_full(&phases, &member),
        [UNREPLACED, UNINVALIDATED],
        "the restart's acknowledged invalidation and its refused replaces meet neither part"
    );
    let no_invalidations = Member {
        invalidate_share: (0, 1),
        ..member
    };
    assert_eq!(short_of_full(&phases, &no_invalidations), [UNREPLACED]);
    phases[2].evicted = 0;
    assert_eq!(
        short_of_full(&phases, &member),
        [UNEVICTED, UNREPLACED, UNINVALIDATED]
    );
}

#[test]
fn a_closed_phase_s_issued_counts_refusals_span_and_place_of_its_rows_are_held_to_the_files() {
    let whole = files();
    let composed = |composed: String| Files {
        composed,
        ..files()
    };
    let counted = |phase: &str| {
        format!(
            "the composed file counts the issued rows or the refusals of phase {phase} otherwise than its ended rows: a closed phase ends each row it issued, and its refusals by cause and for history sum to its refused rows and its restarted fills"
        )
    };
    for (line, phase, from, to) in [
        (
            10,
            "steady",
            "\"invalidate\":3,\"replace\":4}",
            "\"invalidate\":3,\"replace\":5}",
        ),
        (
            10,
            "steady",
            "\"fill\":3,\"get\":5,",
            "\"fill\":3,\"get\":4,",
        ),
        (20, "restart", "\"history\":9", "\"history\":8"),
        (20, "restart", "\"history\":9", "\"history\":10"),
        (
            20,
            "restart",
            "\"refused\":{}",
            "\"refused\":{\"begin InProgress\":1}",
        ),
        (
            10,
            "steady",
            "\"refused\":{}",
            "\"refused\":{\"revoked\":1}",
        ),
        (2, "load", "\"restarted\":0", "\"restarted\":1"),
    ] {
        let other = lined(&whole.composed, line, from, to);
        assert_eq!(composed(other).refusal(), counted(phase), "{to}");
    }
    let turned = lined(&whole.composed, 20, "\"history\":9", "\"history\":8");
    let turned = lined(
        &turned,
        20,
        "\"refused\":{}",
        "\"refused\":{\"begin InProgress\":1}",
    );
    assert_eq!(
        composed(turned).judged(None),
        whole.judged(None),
        "eight refusals for history and one by a cause"
    );

    for (line, phase, from, to) in [
        (
            10,
            "steady",
            "\"elapsed_us\":1836750",
            "\"elapsed_us\":1836751",
        ),
        (
            10,
            "steady",
            "\"elapsed_us\":1836750",
            "\"elapsed_us\":1836749",
        ),
        (21, "refill", "\"elapsed_us\":19000", "\"elapsed_us\":0"),
    ] {
        let other = lined(&whole.composed, line, from, to);
        assert_eq!(
            composed(other).refusal(),
            format!(
                "the composed file states another elapsed_us for phase {phase} than the span the samples hold"
            ),
            "{to}"
        );
    }

    let row = "[6860500,6860600,6860700,\"invalidate\",0,4096,\"acked\"]\n";
    let saturation = whole.composed.lines().nth(10).unwrap();
    assert!(saturation.contains("\"phase\":\"saturation\""));
    let with_a_row = changed(saturation, "\"rows\":0", "\"rows\":1");
    let with_a_row = changed(
        &with_a_row,
        "\"invalidate\":{\"acked\":0,",
        "\"invalidate\":{\"acked\":1,",
    );
    let with_a_row = changed(&with_a_row, "\"invalidate\":0,", "\"invalidate\":1,");
    let placed = changed(&whole.composed, saturation, &format!("{row}{with_a_row}"));
    assert_eq!(
        composed(placed).refusal(),
        "the composed file holds an invalidate or a replace row in phase saturation, which replays no open row"
    );
}

#[test]
fn a_row_s_word_and_a_phase_s_tally_of_the_two_mutation_words_are_held_to_each_other() {
    let whole = files();
    let counts =
        "the composed file counts the rows of phase steady otherwise than the files hold them";
    let reworded = Files {
        composed: changed(
            &whole.composed,
            "[5190166,5191250,5192250,\"invalidate\",5,200000,\"acked\"]",
            "[5190166,5191250,5192250,\"replace\",5,200000,\"acked\"]",
        ),
        ..files()
    };
    assert_eq!(reworded.refusal(), counts);
    let moved = lined(
        &whole.composed,
        10,
        "\"invalidate\":{\"acked\":3,",
        "\"invalidate\":{\"acked\":2,",
    );
    let moved = lined(
        &moved,
        10,
        "\"replace\":{\"acked\":4,",
        "\"replace\":{\"acked\":5,",
    );
    let moved = lined(
        &moved,
        10,
        "\"invalidate\":3,\"replace\":4}",
        "\"invalidate\":2,\"replace\":5}",
    );
    let moved = Files {
        composed: moved,
        ..files()
    };
    assert_eq!(
        moved.refusal(),
        counts,
        "the line's sums stay and its words move"
    );
}

#[test]
fn the_first_recovered_hit_leaves_out_the_keys_of_an_acknowledged_fill_and_of_an_acknowledged_replace_together()
 {
    let whole = files();
    let restart = "{\"phase\":\"restart\",\"begin_us\":7871250,\"command_us\":7871750}\n";
    let filled = format!(
        "{restart}[8038416,8039000,8039500,\"get\",0,4096,\"miss\"]\n[8038416,8040000,8042000,\"fill\",0,4096,\"acked\"]\n"
    );
    let samples = changed(&whole.samples, restart, &filled);
    let tallied = |composed: &str, replaces: [u64; 2]| {
        let [acked, history] = replaces;
        let line = lined(
            composed,
            20,
            "\"fill\":{\"acked\":0,",
            "\"fill\":{\"acked\":1,",
        );
        let line = lined(
            &line,
            20,
            "\"hit\":8,\"mismatched\":0,\"miss\":2,",
            "\"hit\":8,\"mismatched\":0,\"miss\":3,",
        );
        let line = lined(
            &line,
            20,
            "\"issued\":{\"fill\":2,\"get\":10,",
            "\"issued\":{\"fill\":3,\"get\":11,",
        );
        let line = lined(
            &line,
            20,
            "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":5}",
            &format!(
                "\"replace\":{{\"acked\":{acked},\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":{}}}",
                5 - acked
            ),
        );
        lined(
            &line,
            20,
            "\"history\":9",
            &format!("\"history\":{history}"),
        )
    };
    let fill_alone = Files {
        samples: samples.clone(),
        composed: tallied(&whole.composed, [0, 9]),
        ..files()
    };
    let judged = fill_alone.judged(None).unwrap();
    assert!(
        judged.lines.contains(&recovered("0.517500")),
        "key 4's hit at 8389250 stays the first behind a fill of key 0"
    );
    let first = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]";
    let replaced = changed(
        &whole.composed,
        first,
        "[7871750,7875250,7877500,\"replace\",4,200000,\"acked\"]",
    );
    let both = Files {
        samples,
        composed: tallied(&replaced, [1, 8]),
        ..files()
    };
    let judged = both.judged(None).unwrap();
    assert!(
        judged.lines.contains(&recovered("1.683250")),
        "key 0's hit at 8873750 stands behind its fill and key 4's behind its replace, so key 5's at 9555000 is the first: {}",
        judged.lines
    );
}

fn of_workload(files: &Files, from: &str, to: &str) -> Files {
    let workload = changed(&files.workload, from, to);
    let (was, is) = (
        sha256::hex(files.workload.as_bytes()),
        sha256::hex(workload.as_bytes()),
    );
    Files {
        samples: changed(&files.samples, &was, &is),
        composed: changed(&files.composed, &was, &is),
        workload,
    }
}

#[test]
fn restarted_fills_stand_in_the_load_alone_and_a_closed_load_acknowledges_the_population_s_fills() {
    let whole = files();
    let judged = whole.judged(None).unwrap();
    let composed = |composed: String| Files {
        composed,
        ..files()
    };
    for (line, phase, history) in [
        (10, "steady", None),
        (11, "saturation", None),
        (20, "restart", Some(("\"history\":9", "\"history\":10"))),
        (21, "refill", None),
    ] {
        let other = lined(&whole.composed, line, "\"restarted\":0", "\"restarted\":1");
        let other = match history {
            Some((from, to)) => lined(&other, line, from, to),
            None => lined(
                &other,
                line,
                "\"refused\":{}",
                "\"refused\":{\"begin InProgress\":1}",
            ),
        };
        assert_eq!(
            composed(other).refusal(),
            format!(
                "the composed file counts restarted fills in phase {phase}, and the load alone starts a refused fill again"
            )
        );
    }
    let retried = lined(&whole.composed, 2, "\"restarted\":0", "\"restarted\":2");
    let retried = lined(
        &retried,
        2,
        "\"refused\":{}",
        "\"refused\":{\"reserve CleanReserve\":2}",
    );
    assert_eq!(
        composed(retried).judged(None).as_ref(),
        Ok(&judged),
        "a load that started two refused fills again and acknowledged every fill"
    );

    let unfilled = "the composed file holds a closed load that issued another count of fills than the population, or that ended one of them unacknowledged";
    let first = "[5005500,5005500,5007750,\"fill\",0,4096,\"acked\"]";
    for (outcome, cause) in [("refused", "{\"reserve CleanReserve\":1}"), ("error", "{}")] {
        let tallied = lined(
            &whole.composed,
            2,
            "\"fill\":{\"acked\":8,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
            match outcome {
                "refused" => {
                    "\"fill\":{\"acked\":7,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":1}"
                }
                _ => {
                    "\"fill\":{\"acked\":7,\"error\":1,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}"
                }
            },
        );
        let ended = Files {
            samples: changed(&whole.samples, first, &first.replace("acked", outcome)),
            composed: lined(
                &tallied,
                2,
                "\"refused\":{}",
                &format!("\"refused\":{cause}"),
            ),
            ..files()
        };
        assert_eq!(ended.refusal(), unfilled, "a load fill that ends {outcome}");
    }
    let fewer = Files {
        samples: changed(&whole.samples, &format!("{first}\n"), ""),
        composed: lined(
            &lined(&whole.composed, 2, "\"acked\":8,", "\"acked\":7,"),
            2,
            "\"issued\":{\"fill\":8,",
            "\"issued\":{\"fill\":7,",
        ),
        ..files()
    };
    assert_eq!(
        fewer.refusal(),
        unfilled,
        "a load of seven fills for eight objects"
    );
}

#[test]
fn a_refill_at_its_cap_a_saturation_short_of_its_span_and_other_opens_or_absent_counts_are_refused()
{
    let whole = files();
    let judged = whole.judged(None).unwrap();
    let ending = |end_us: u64| Files {
        samples: changed(
            &whole.samples,
            "{\"phase\":\"refill\",\"end_us\":10732750}",
            &format!("{{\"phase\":\"refill\",\"end_us\":{end_us}}}"),
        ),
        composed: lined(
            &whole.composed,
            21,
            "\"elapsed_us\":19000",
            &format!("\"elapsed_us\":{}", end_us - 10_713_750),
        ),
        ..files()
    };
    let cap = 10_714_250 + 60_000_000;
    assert_eq!(
        ending(cap - 1).judged(None).as_ref(),
        Ok(&judged),
        "a refill that ends one microsecond inside 60 s from its command at 10714250"
    );
    let capped = "the composed file holds a closed refill that ends at or behind refill_cap_s from its command, where the run is cut";
    assert_eq!(ending(cap).refusal(), capped);
    assert_eq!(ending(cap + 1).refusal(), capped);

    let longer = of_workload(&whole, "\"saturation_s\": 1", "\"saturation_s\": 2");
    assert_eq!(
        longer.refusal(),
        "the composed file holds a closed saturation that ends ahead of saturation_s from its begin",
        "the saturation spans 1009750 us"
    );

    let composed = |composed: String| Files {
        composed,
        ..files()
    };
    let past = format!("\"absent\":{}", u64::MAX - 2);
    for (line, phase, from, to) in [
        (20, "restart", "\"absent\":1", "\"absent\":2"),
        (20, "restart", "\"held\":0", "\"held\":1"),
        (10, "steady", "\"held\":3", "\"held\":4"),
        (10, "steady", "\"absent\":0", past.as_str()),
    ] {
        assert_eq!(
            composed(lined(&whole.composed, line, from, to)).refusal(),
            format!(
                "the composed file counts more held and absent keys in phase {phase} than acknowledged invalidations"
            ),
            "{to}: steady acknowledges 3 invalidations and holds the keys of all 3, and the restart acknowledges 1, of an absent key"
        );
    }
    let revoked = "the composed file counts more revoked writes in phase steady than its refused fills and replaces, or one in a phase that replays no invalidation";
    let two = "[5690166,5691250,5693500,\"replace\",2,4096,\"acked\"]";
    let refused = changed(&whole.composed, two, &two.replace("acked", "refused"));
    let refused = lined(
        &refused,
        10,
        "\"replace\":{\"acked\":4,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
        "\"replace\":{\"acked\":3,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":1}",
    );
    let one = lined(
        &refused,
        10,
        "\"refused\":{}",
        "\"refused\":{\"revoked\":1}",
    );
    assert_eq!(
        composed(one).judged(None).as_ref(),
        Ok(&judged),
        "one refused replace, revoked"
    );
    let gets = lined(
        &whole.composed,
        10,
        "\"hit\":2,\"mismatched\":0,\"miss\":3,\"refused\":0}",
        "\"hit\":1,\"mismatched\":0,\"miss\":3,\"refused\":1}",
    );
    let gets = lined(&gets, 10, "\"refused\":{}", "\"refused\":{\"revoked\":1}");
    let read = Files {
        samples: changed(
            &whole.samples,
            "[5523500,5524500,5540250,\"get\",4,200000,\"hit\"]",
            "[5523500,5524500,5540250,\"get\",4,200000,\"refused\"]",
        ),
        composed: gets,
        ..files()
    };
    assert_eq!(
        read.refusal(),
        revoked,
        "a refused get under the cause revoked"
    );
    let refill = lined(
        &whole.composed,
        21,
        "\"refused\":{}",
        "\"refused\":{\"revoked\":1}",
    );
    let refill = lined(
        &refill,
        21,
        "\"fill\":{\"acked\":8,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
        "\"fill\":{\"acked\":7,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":1}",
    );
    let last = "[10730000,10730000,10732750,\"fill\",7,200000,\"acked\"]";
    let refilled = Files {
        samples: changed(&whole.samples, last, &last.replace("acked", "refused")),
        composed: refill,
        ..files()
    };
    assert_eq!(
        refilled.refusal(),
        revoked.replace("steady", "refill"),
        "a refused fill of the refill under the cause revoked"
    );
    let opens = "the composed file names other opens for its phases than the first for load, steady and saturation, the second for the restart and the third for the refill";
    for (line, from, to) in [
        (20, "\"open\":1,", "\"open\":2,"),
        (21, "\"open\":2,", "\"open\":1,"),
        (10, "\"open\":0,", "\"open\":1,"),
    ] {
        assert_eq!(
            composed(lined(&whole.composed, line, from, to)).refusal(),
            opens,
            "{to}"
        );
    }
}

#[test]
fn a_row_of_a_word_with_a_share_of_zero_and_a_size_of_a_class_with_no_weight_are_refused() {
    let whole = files();
    let disabled = |phase: &str| {
        format!(
            "the composed file holds a row of phase {phase} of a word whose share in the workload's composition is 0"
        )
    };
    for zero in ["0", "0.0", "0.000000000"] {
        let invalidates = of_workload(
            &whole,
            "\"invalidate_share\": 0.25",
            &format!("\"invalidate_share\": {zero}"),
        );
        assert_eq!(invalidates.refusal(), disabled("steady"), "{zero}");
        let replaces = of_workload(
            &whole,
            "\"replace_share\": 0.3",
            &format!("\"replace_share\": {zero}"),
        );
        assert_eq!(replaces.refusal(), disabled("steady"), "{zero}");
    }
    let unclassed = |phase: &str| {
        format!("the samples file holds a row of phase {phase} of a size of no class with a weight")
    };
    let unweighted = of_workload(&whole, "\"weights\": [1, 3]", "\"weights\": [1, 0]");
    assert_eq!(
        unweighted.refusal(),
        unclassed("load"),
        "the load's fill of key 1 holds 200000 bytes, the class of weight 0"
    );
    let behind_a_miss = "[5356833,5359000,5361000,\"fill\",8,4096,\"acked\"]";
    assert!(
        whole.samples.contains(behind_a_miss) && whole.judged(None).is_ok(),
        "the control: key 8 stands outside the population of 8, and its fill behind a miss is taken at 4096 bytes"
    );
    let sized = |bytes: u64| Files {
        samples: changed(
            &whole.samples,
            behind_a_miss,
            &behind_a_miss.replace("4096", &bytes.to_string()),
        ),
        ..files()
    };
    assert_eq!(
        sized(4097).refusal(),
        unclassed("steady"),
        "4097 is none of sizes.object_bytes"
    );
    assert!(sized(200_000).judged(None).is_ok(), "the second class");
    let hit = "[5523500,5524500,5540250,\"get\",4,200000,\"hit\"]";
    let of_a_get = Files {
        samples: changed(&whole.samples, hit, &hit.replace("200000", "200001")),
        ..files()
    };
    assert_eq!(
        of_a_get.refusal(),
        unclassed("steady"),
        "a hit's bytes enter hit-throughput"
    );
}
