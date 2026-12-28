use std::ffi::OsString;
use std::path::Path;

use super::super::member::{Member, split};
use super::super::third::{ACKED, Composed};
use super::{Word, arguments, judged, recorded, void};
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

fn unedited() -> Files {
    Files {
        workload: golden("workload.json"),
        samples: golden("samples.jsonl"),
        composed: golden("composed.jsonl"),
    }
}

fn files() -> Files {
    let golden = unedited();
    Files {
        composed: lined(&golden.composed, 2, "\"evicted\":0", "\"evicted\":3"),
        ..golden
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
const VOID: &str = "the run is void and gives no figure: ";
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
    assert_eq!(judged.notes, present.notes());
    assert_eq!(
        judged.lines,
        include_str!("fixtures/measures.txt"),
        "the lines the judge printed for the golden run ahead of the void rule"
    );
    for (load, reads) in [(true, false), (false, true), (true, true)] {
        let with_fills = Files {
            composed: with_fills(&files.composed, load, reads),
            ..spaced()
        };
        assert_eq!(
            with_fills.judged(None).as_ref(),
            Ok(&judged),
            "fills-load {load}, fills-reads {reads}"
        );
    }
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

const FILLS_LOAD: &str = include_str!("fixtures/fills-load.jsonl");
const FILLS_READS: &str = include_str!("fixtures/fills-reads.jsonl");

const GOLDEN_SAMPLES: &str = "dd15da487288adfe64b163dd60d37657746207c04cae7575fb2b9710b0c8cfbd";
const SPACED_SAMPLES: &str = "96082c38305d62fac2f0b38b8eb81652663297cb4811337db5faa63410a20199";
const STEADY_US: u64 = 5_023_500;
const RESTART_US: u64 = 7_871_250;
const LOAD_ROOM_US: u64 = 120_004_512;
const READS_ROOM_US: u64 = 120_001_250;

fn later(at: u64) -> u64 {
    match at {
        RESTART_US.. => at + LOAD_ROOM_US + READS_ROOM_US,
        STEADY_US.. => at + LOAD_ROOM_US,
        _ => at,
    }
}

fn spaced_text(text: &str) -> String {
    let moved = |line: &str| -> String {
        if let Some(row) = line.strip_prefix('[') {
            let mut fields = row.splitn(4, ',');
            let times: Vec<String> = (fields.by_ref().take(3))
                .map(|time| later(time.parse().unwrap()).to_string())
                .collect();
            return format!("[{},{}", times.join(","), fields.next().unwrap());
        }
        let mut line = line.to_owned();
        if !line.starts_with("{\"phase\":") {
            return line;
        }
        for key in ["\"begin_us\":", "\"command_us\":", "\"end_us\":"] {
            if let Some(at) = line.find(key) {
                let from = at + key.len();
                let digits = line[from..].bytes().take_while(u8::is_ascii_digit).count();
                let time: u64 = line[from..from + digits].parse().unwrap();
                line.replace_range(from..from + digits, &later(time).to_string());
            }
        }
        line
    };
    text.split_inclusive('\n').map(moved).collect()
}

fn spaced() -> Files {
    let whole = files();
    Files {
        samples: spaced_text(&whole.samples),
        composed: spaced_text(&whole.composed),
        ..whole
    }
}

fn with_fills(composed: &str, load: bool, reads: bool) -> String {
    let mut lines = String::new();
    for (at, line) in spaced_text(composed).split_inclusive('\n').enumerate() {
        lines.push_str(line);
        match at + 1 {
            2 if load => lines.push_str(FILLS_LOAD),
            11 if reads => lines.push_str(FILLS_READS),
            _ => {}
        }
    }
    lines
}

/// The line of a `fills-back` that filled `population` keys, each acknowledged at its first ask.
fn fills_back(population: u64) -> String {
    let causes = "\"refused\":{\"reserve CleanReserve\":40,\"reserve ObjectSlotsFull\":2,\"reserve PayloadFull\":7,\"reserve RetiredPressure\":11,\"unrepeated\":5}";
    let bytes = format!("\"fill_bytes\":{},", 126_536 * population);
    [
        (
            "\"phase\":\"fills-load\"",
            "\"phase\":\"fills-back\"".to_owned(),
        ),
        ("\"acked\":900,", format!("\"acked\":{population},")),
        (
            "\"miss\":0,\"refused\":3}",
            "\"miss\":0,\"refused\":0}".to_owned(),
        ),
        ("\"fill\":903,", format!("\"fill\":{population},")),
        ("\"restarted\":62,", "\"restarted\":0,".to_owned()),
        ("\"fill_bytes\":113784448,", bytes),
        ("\"evicted\":880,", format!("\"evicted\":{population},")),
        (causes, "\"refused\":{}".to_owned()),
    ]
    .iter()
    .fold(FILLS_LOAD.to_owned(), |line, (from, to)| {
        changed(&line, from, to)
    })
}

/// The golden run evicts nothing in its sampled phases, as a run whose gets all hit does. A `fills-back` line behind `fills-load` shows the volume full by its own evictions.
#[test]
fn a_fills_back_of_the_population_stands_for_the_evictions_of_the_sampled_phases_and_another_count_is_refused()
 {
    let roomy = || spaced_text(&unedited().samples);
    let led = |back: &str| Files {
        composed: lined_behind(
            &spaced_text(&unedited().composed),
            2,
            &format!("{FILLS_LOAD}{back}"),
        ),
        samples: roomy(),
        ..unedited()
    };
    let loaded = Files {
        composed: with_fills(&unedited().composed, true, false),
        samples: roomy(),
        ..unedited()
    };
    assert_eq!(loaded.refusal(), format!("{VOID}{UNEVICTED}"));
    let whole = files().judged(None).unwrap();
    assert_eq!(led(&fills_back(8)).judged(None).as_ref(), Ok(&whole));
    let unevicted = changed(&fills_back(8), "\"evicted\":8,", "\"evicted\":0,");
    assert_eq!(
        led(&unevicted).refusal(),
        format!("{VOID}phase fills-back evicted nothing")
    );
    for other in [7, 9] {
        assert_eq!(
            led(&fills_back(other)).refusal(),
            "the composed file holds a phase fills-back of another count of acknowledged fills than the population of 8",
            "{other} fills"
        );
    }
}

fn lined_behind(composed: &str, line: usize, added: &str) -> String {
    let mut lines = String::new();
    for (at, held) in composed.split_inclusive('\n').enumerate() {
        lines.push_str(held);
        if at + 1 == line {
            lines.push_str(added);
        }
    }
    lines
}

fn departs(lines: usize, departure: &str) -> String {
    format!(
        "the files depart from the tape, where a line past {lines} is the composed file's line of that number less {lines}: {departure}"
    )
}

fn untaped(line: usize) -> String {
    departs(
        260,
        &format!("line {line}: is no row that its phase takes of the tape"),
    )
}

fn misended(phase: &str) -> String {
    format!(
        "the samples file ends phase {phase} elsewhere than at the end of the phase's last row in the two files, or for the saturation at the later of that end and saturation_s from its begin"
    )
}

fn missized(phase: &str) -> String {
    format!(
        "the files hold a row of phase {phase} of another size than that of the class the tape draws for its key"
    )
}

fn tallied(composed: &str, [refused, history]: [u64; 2], acked: u64) -> String {
    let tally = |acked: u64, refused: u64, history: u64| {
        format!(
            "\"replace\":{{\"acked\":{acked},\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":{refused}}}}},\"evicted\":0,\"held\":0,\"history\":{history}"
        )
    };
    changed(
        composed,
        &tally(0, refused, history),
        &tally(acked, refused - acked, history - acked),
    )
}

fn two_seconds(files: &Files) -> Files {
    let cut = of_workload(files, "\"restart_span_s\": 3", "\"restart_span_s\": 2");
    let below = |text: &str| -> String {
        let intended = |line: &str| {
            let row = line.strip_prefix('[')?;
            row.split(',').next()?.parse::<u64>().ok()
        };
        let behind =
            |line: &&str| intended(line).is_some_and(|at| (9_871_750..10_713_750).contains(&at));
        let kept = text.split_inclusive('\n').filter(|line| !behind(line));
        kept.collect()
    };
    let samples = changed(
        &below(&cut.samples),
        "{\"phase\":\"restart\",\"end_us\":10709750}",
        "{\"phase\":\"restart\",\"end_us\":9708250}",
    );
    let mut composed = below(&cut.composed);
    for (from, to) in [
        ("\"elapsed_us\":2838500", "\"elapsed_us\":1837000"),
        (
            "\"fill\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":2}",
            "\"fill\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
        ),
        (
            "\"hit\":8,\"mismatched\":0,\"miss\":2,",
            "\"hit\":5,\"mismatched\":0,\"miss\":0,",
        ),
        (
            "\"refused\":5}},\"evicted\":0,\"held\":0,\"history\":9",
            "\"refused\":4}},\"evicted\":0,\"held\":0,\"history\":6",
        ),
        (
            "\"issued\":{\"fill\":2,\"get\":10,\"invalidate\":3,\"replace\":5}",
            "\"issued\":{\"fill\":0,\"get\":5,\"invalidate\":3,\"replace\":4}",
        ),
        ("\"rows\":8", "\"rows\":7"),
    ] {
        composed = lined(&composed, 19, from, to);
    }
    Files {
        samples,
        composed,
        workload: cut.workload,
    }
}

#[test]
fn the_first_recovered_hit_is_the_first_hit_that_no_acknowledged_write_of_its_key_ended_ahead_of() {
    let whole = files().judged(None).unwrap();
    assert!(
        whole.lines.contains(&recovered("0.517500")),
        "key 4's hit ends at 8389250, 517500 us behind the command at 7871750"
    );
    let first = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]";
    let later = "[8705083,8706000,8709500,\"replace\",4,200000,\"refused\"]";
    let hit = "[8371750,8373500,8389250,\"get\",4,200000,\"hit\"]";
    let slow = hit.replace("8389250", "8709501");
    let acked = |row: &str| row.replace("refused", "acked");
    let one = tallied(&files().composed, [5, 9], 1);
    let note = "first-recovered-hit: the restart acknowledged 1 replaces inside its span; a hit that ends behind such a replace of its key is no recovered hit";

    let of_another_key = Files {
        composed: changed(&one, first, &acked(first)),
        ..files()
    };
    let judged = of_another_key.judged(None).unwrap();
    assert_eq!(judged.lines, whole.lines, "key 4's hit stays the first");
    let (last, others) = judged.notes.split_last().unwrap();
    assert_eq!((last.as_str(), others), (note, whole.notes.as_slice()));

    let behind_the_hit = Files {
        composed: changed(&one, later, &acked(later)),
        ..files()
    };
    let judged = behind_the_hit.judged(None).unwrap();
    assert_eq!(
        judged.lines, whole.lines,
        "the replace of key 4 ends at 8709500, behind key 4's hit"
    );

    let of_its_key = Files {
        samples: changed(&files().samples, hit, &slow),
        ..behind_the_hit
    };
    let judged = of_its_key.judged(None).unwrap();
    let moved = whole
        .lines
        .replace(&recovered("0.517500"), &recovered("1.002000"));
    assert_eq!(
        judged.lines, moved,
        "key 4's hit ends at 8709501, behind its replace, so key 0's hit at 8873750 is the first"
    );

    let two = two_seconds(&files());
    let plain = two.judged(None).unwrap();
    let restart_end = "{\"phase\":\"restart\",\"end_us\":9708250}";
    let ending = |samples: &str, composed: &str, end_us: u64| Files {
        samples: changed(
            samples,
            restart_end,
            &format!("{{\"phase\":\"restart\",\"end_us\":{end_us}}}"),
        ),
        composed: lined(
            composed,
            19,
            "\"elapsed_us\":1837000",
            &format!("\"elapsed_us\":{}", end_us - 7_871_250),
        ),
        workload: two.workload.clone(),
    };
    let last = "[9705083,9706000,9708250,\"replace\",2,4096,\"refused\"]";
    let ended = |end_us: u64| {
        let row = format!("[9705083,9706000,{end_us},\"replace\",2,4096,\"acked\"]");
        let composed = changed(&tallied(&two.composed, [4, 6], 1), last, &row);
        ending(&two.samples, &composed, end_us)
    };
    let at_the_end = ended(9_871_750).judged(None).unwrap();
    assert_eq!(
        at_the_end.notes.last().map(String::as_str),
        Some(note),
        "9871750 ends the span of 2 s behind the command at 7871750"
    );
    assert_eq!(at_the_end.lines, plain.lines, "the restart gets no key 2");
    assert_eq!(
        ended(9_871_751).judged(None).as_ref(),
        Ok(&plain),
        "a replace that ends one microsecond behind the span"
    );

    let key_five = "[9538416,9539250,9555000,\"get\",5,200000,\"hit\"]";
    let samples = changed(&two.samples, hit, &slow);
    let samples = changed(&samples, key_five, &key_five.replace("9555000", "9871751"));
    let composed = tallied(&two.composed, [4, 6], 2);
    let composed = changed(&composed, first, &acked(first));
    let composed = changed(&composed, later, &acked(later));
    let none = ending(&samples, &composed, 9_871_751);
    let none = none.judged(None).unwrap();
    assert!(
        none.lines.contains(&recovered("2.000000")),
        "key 0's hit and key 4's end behind a replace of their keys, and key 5's ends at 9871751, behind the span: {}",
        none.lines
    );
    let left = "first-recovered-hit: the restart acknowledged 2 replaces inside its span; a hit that ends behind such a replace of its key is no recovered hit, and none is left: the line reads restart_span_s";
    assert_eq!(none.notes.last().map(String::as_str), Some(left));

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
    for (from, to, refusal) in [
        (
            "[6856833,6858500,6860250,",
            "[6856833,6858500,6860251,",
            misended("steady"),
        ),
        (
            "[5023500,5024250,5026500,",
            "[5023499,5023499,5026500,",
            untaped(263),
        ),
        (
            "[5023500,5024250,5026500,",
            "[5023499,5024250,5026500,",
            untaped(263),
        ),
        (
            "\"replace\",2,4096,\"acked\"]\n{",
            "\"replace\",8,4096,\"acked\"]\n{",
            untaped(269),
        ),
        (
            "\"replace\",2,4096,\"acked\"]\n{",
            "\"replace\",2,4097,\"acked\"]\n{",
            missized("steady"),
        ),
    ] {
        assert_eq!(
            composed(changed(&whole.composed, from, to)).refusal(),
            refusal,
            "{to}: steady begins at 5023500 and ends at 6860250, its first row is the composed file's line 3 and its last the line 9, and key 8 stands outside the population of 8"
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
    let whole = files.judged(None).unwrap();
    assert_eq!(judged.notes.len(), whole.notes.len() + 9);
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
    let record = [
        "record",
        "--record",
        "r",
        "--composed",
        "c",
        "--samples",
        "s",
        "--workload",
        "w",
    ];
    assert_eq!(
        arguments(&words(&record)),
        Ok(Word::Record {
            workload: "w".into(),
            samples: "s".into(),
            composed: "c".into(),
            record: "r".into(),
        })
    );
    assert_eq!(refused(&record[..7]), "--workload is missing");
    assert_eq!(
        refused(&[
            "record",
            "--workload",
            "w",
            "--samples",
            "s",
            "--composed",
            "c"
        ]),
        "--record is missing"
    );
    assert_eq!(
        refused(&["record", "--targets", "t"]),
        "unknown argument \"--targets\""
    );
    let files = ["--workload", "w", "--samples", "s", "--composed", "c"];
    let line = |more: &[&str]| {
        let given: Vec<&str> = ["invalidations"].into_iter().chain(files).collect();
        arguments(&words(&[&given[..], more].concat()))
    };
    let taken = |beside: Option<[&str; 3]>| {
        Ok(Word::Invalidations {
            workload: "w".into(),
            samples: "s".into(),
            composed: "c".into(),
            record: "r".into(),
            beside: beside.map(|files| files.map(Into::into)),
        })
    };
    assert_eq!(line(&["--record", "r"]), taken(None));
    assert_eq!(
        line(&[]).unwrap_err(),
        "--record is missing",
        "the journal's word stands in the run's record alone"
    );
    let second = [
        "--beside",
        "b",
        "--beside-composed",
        "d",
        "--beside-record",
        "e",
    ];
    let both: Vec<&str> = ["--record", "r"].into_iter().chain(second).collect();
    assert_eq!(line(&both), taken(Some(["b", "d", "e"])));
    let apart = "--beside, --beside-composed and --beside-record name the three files of one run and are given together";
    for cut in [2, 4] {
        assert_eq!(line(&both[..cut + 2]).unwrap_err(), apart);
    }
    let unsampled = ["--record", "r", "--beside-record", "e"];
    assert_eq!(line(&unsampled).unwrap_err(), apart);
    assert_eq!(
        line(&["--targets", "t"]).unwrap_err(),
        "unknown argument \"--targets\""
    );
    assert_eq!(
        refused(&["invalidations", "--workload", "w", "--composed", "c"]),
        "--samples is missing"
    );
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
    let files = unedited();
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
    assert_eq!(
        judge(&files.samples, &by_the_cell),
        Err(format!("{VOID}{UNEVICTED}")),
        "the cell's sealed file holds both digests, and its run evicts nothing"
    );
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
        untaped(272),
        "a replace of key 4 acknowledged between the restart's begin at 7871250 and its command, the composed file's line 12"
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
fn a_run_that_evicted_nothing_replaced_nothing_or_removed_no_held_key_is_void_and_gives_no_figure()
{
    let golden = unedited();
    assert_eq!(
        golden.refusal(),
        format!("{VOID}{UNEVICTED}"),
        "the golden run evicts nothing, and its steady acknowledges 4 replaces and 3 invalidations of held keys"
    );
    let whole = files().judged(None).unwrap();
    let with = |composed: String| Files {
        composed,
        ..unedited()
    };
    let evicting = |line: usize| lined(&golden.composed, line, "\"evicted\":0", "\"evicted\":1");
    for (line, phase) in [(2, "load"), (10, "steady"), (11, "saturation")] {
        let judged = with(evicting(line)).judged(None);
        assert_eq!(judged.as_ref(), Ok(&whole), "an eviction of {phase}");
    }
    for (line, phase) in [(20, "restart"), (21, "refill")] {
        let refused = with(evicting(line)).refusal();
        assert_eq!(refused, format!("{VOID}{UNEVICTED}"), "{phase}");
    }
    let looked = |held: u64, absent: u64| {
        let line = lined(&evicting(2), 10, "\"held\":3", &format!("\"held\":{held}"));
        let absent = format!("\"absent\":{absent}");
        with(lined(&line, 10, "\"absent\":0", &absent))
    };
    for (absent, what) in [(3, "an absent key"), (0, "a key whose lookup failed")] {
        assert_eq!(
            looked(0, absent).refusal(),
            format!("{VOID}{UNINVALIDATED}"),
            "each of steady's three acknowledged invalidations is of {what}"
        );
    }
    let one = looked(1, 0).judged(None);
    assert_eq!(
        one.as_ref(),
        Ok(&whole),
        "one of the three is of a held key"
    );
    let unheld = with(lined(&golden.composed, 10, "\"held\":3", "\"held\":0"));
    assert_eq!(
        unheld.refusal(),
        format!("{VOID}{UNEVICTED}; {UNINVALIDATED}")
    );

    let mut unreplaced = files().composed;
    for row in [
        "[5023500,5024250,5026500,\"replace\",0,4096,\"acked\"]",
        "[5690166,5691250,5693500,\"replace\",2,4096,\"acked\"]",
        "[5856833,5858250,5861750,\"replace\",4,200000,\"acked\"]",
        "[6856833,6858500,6860250,\"replace\",2,4096,\"acked\"]",
    ] {
        unreplaced = changed(&unreplaced, row, &row.replace("acked", "refused"));
    }
    for (from, to) in [
        (
            "\"replace\":{\"acked\":4,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
            "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":4}",
        ),
        ("\"refused\":{}", "\"refused\":{\"begin InProgress\":4}"),
    ] {
        unreplaced = lined(&unreplaced, 10, from, to);
    }
    assert_eq!(
        with(unreplaced).refusal(),
        format!("{VOID}{UNREPLACED}"),
        "steady's four replaces end refused for a cause, and its load evicts"
    );

    let sealed = sealed(&files().composed, &golden.samples);
    let mut third = Composed::read(sealed.as_bytes()).unwrap();
    let member = split(golden.workload.as_bytes()).unwrap().member;
    assert_eq!(void(&third, &member), [""; 0]);
    assert_eq!(third.phases[1].ended[3][ACKED], 4);
    third.phases[1].ended[3][ACKED] = 0;
    assert_eq!(void(&third, &member), [UNREPLACED]);
    let no_replaces = Member {
        replace_share: (0, 1),
        ..member
    };
    assert_eq!(void(&third, &no_replaces), [""; 0]);
    third.phases[1].held = 0;
    assert_eq!(void(&third, &member), [UNREPLACED, UNINVALIDATED]);
    let no_invalidations = Member {
        invalidate_share: (0, 1),
        ..member
    };
    assert_eq!(void(&third, &no_invalidations), [UNREPLACED]);
}

#[test]
fn a_phase_of_fills_that_evicted_nothing_voids_the_run_for_both_words() {
    let both = with_fills(&files().composed, true, true);
    let unevicted = |composed: &str, from: &str| Files {
        composed: changed(composed, from, "\"evicted\":0,\"fill_bytes\""),
        ..spaced()
    };
    let load = unevicted(&both, "\"evicted\":880,\"fill_bytes\"");
    let part = "phase fills-load evicted nothing";
    assert_eq!(load.refusal(), format!("{VOID}{part}"));
    assert_eq!(load.recorded(RECORD), Err(format!("{VOID}{part}")));
    let neither = unevicted(&load.composed, "\"evicted\":245,\"fill_bytes\"");
    assert_eq!(
        neither.refusal(),
        format!("{VOID}{part}; phase fills-reads evicted nothing")
    );
    let golden = Files {
        composed: with_fills(&unedited().composed, true, true),
        ..spaced()
    };
    assert_eq!(
        golden.recorded(RECORD),
        Err(format!("{VOID}{UNEVICTED}")),
        "the evictions of the phases of fills are none of load, steady or saturation"
    );
}

const RECORD: &str = include_str!("fixtures/record.json");
const ASKED_BOTH: &str =
    "\"fills\":[\"load\",\"reads\"],\"fills_s\":120,\"spare_slots\":152,\"min_free_slots\":153";
const ASKED_NONE: &str = "\"fills\":[],\"fills_s\":null,\"spare_slots\":0,\"min_free_slots\":1";
const RECORDED: &str = include_str!("fixtures/recorded.json");

impl Files {
    fn recorded(&self, record: &str) -> Result<String, String> {
        let mut samples = self.samples.clone().into_bytes();
        let composed = sealed(&self.composed, &self.samples);
        let (workload, composed) = (self.workload.as_bytes(), composed.as_bytes());
        recorded(workload, &mut samples, composed, record.as_bytes())
    }
}

fn with_both() -> Files {
    Files {
        composed: with_fills(&files().composed, true, true),
        ..spaced()
    }
}

fn phase_entries(line: &str) -> (&str, Vec<&str>) {
    let (head, phases) = line.split_once("\"phases\":[{\"phase\":").unwrap();
    let phases = phases.strip_suffix("}]}\n").unwrap();
    (head, phases.split("},{\"phase\":").collect())
}

fn of_entries(head: &str, entries: &[&str]) -> String {
    let entries = entries.join("},{\"phase\":");
    format!("{head}\"phases\":[{{\"phase\":{entries}}}]}}\n")
}

#[test]
fn the_record_of_five_phases_with_both_phases_of_fills_is_the_line_written_by_hand() {
    assert_eq!(with_both().recorded(RECORD), Ok(RECORDED.to_owned()));
    let (head, entries) = phase_entries(RECORDED);
    assert_eq!(of_entries(head, &entries), RECORDED);
    let sampled = [entries[0], entries[2], entries[3], entries[5], entries[6]];
    let mut record = RECORD.to_owned();
    for commands in [
        "\"fills-load\":{\"reads\":0,\"writes\":1806},",
        "\"fills-reads\":{\"reads\":0,\"writes\":500},",
    ] {
        record = changed(&record, commands, "");
    }
    let record = changed(&record, ASKED_BOTH, ASKED_NONE);
    let record = changed(&record, SPACED_SAMPLES, GOLDEN_SAMPLES);
    let unfilled = changed(head, ASKED_BOTH, ASKED_NONE);
    assert_eq!(
        files().recorded(&record),
        Ok(of_entries(&unfilled, &sampled)),
        "a file of five phases with no phase of fills"
    );
    let unset = changed(&record, "\"executable_sha256\":\"5e1f", "\"x\":\"5e1f");
    let unset = changed(
        &unset,
        "\"shape\":{\"units\":64,\"ratio\":0.5}",
        "\"shape\":null",
    );
    let unset = changed(&unset, "\"exit\":0", "\"executable_sha256\":null");
    let line = files().recorded(&unset).unwrap();
    for member in [
        "\"executable_sha256\":null,\"shape\":null,",
        "\"fills_s\":null,",
    ] {
        assert_eq!(line.matches(member).count(), 1, "{member}: {line}");
    }
}

fn filled() -> Files {
    Files {
        workload: golden("filled/workload.json"),
        samples: golden("filled/samples.jsonl"),
        composed: golden("filled/composed.jsonl"),
    }
}

fn filled_record(samples: &str, phases: &[&str], commands: &str) -> String {
    let phases: Vec<String> = phases.iter().map(|phase| format!("\"{phase}\"")).collect();
    format!(
        concat!(
            "{{\"form\":1,\"run\":\"made-run-2\",\"seed\":7,\"kind\":\"made-filled\",\"commit\":\"0123abc\",",
            "\"executable_sha256\":null,",
            "\"workload_sha256\":\"7798aea9d7a6c73aa2c3d77b35b80d35724bad1b433061815783ec9ef20c5c61\",",
            "\"samples_sha256\":\"{samples}\",\"shape\":null,\"compare\":\"whole\",\"clock\":\"scripted\",",
            "\"shape_selected\":true,\"shape_run\":{{\"queue_pairs\":8}},\"shape_product\":{{\"queue_pairs\":8}},",
            "\"clock_cause\":null,",
            "\"journal\":\"closed\",\"phases\":[{phases}],\"cut\":null,\"exit\":0,",
            "\"full\":{{\"drive\":{{\"serial\":\"vol0\",\"namespace\":\"1\"}},\"boot\":\"b\",\"span_bytes\":1073741824,",
            "\"condition\":\"c\",\"marks\":\"m\",\"settings\":{{\"ends\":\"{ends}\",\"fills\":[\"reads\"],\"fills_s\":1,",
            "\"spare_slots\":539,\"min_free_slots\":540,\"retired_units\":531,\"reserve_units\":1,\"low_units\":1004,",
            "\"attach_budget_bytes\":268435456}},\"commands\":{{{commands}}}}}}}\n"
        ),
        samples = sha256::hex(samples.as_bytes()),
        ends = match phases.len() {
            3 => "saturation",
            _ => "refill",
        },
        phases = phases.join(","),
        commands = commands,
    )
}

#[test]
fn the_filled_run_s_files_give_a_record_with_its_phase_of_fills_and_no_judgment() {
    let files = filled();
    assert_eq!(
        files.refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let commands = concat!(
        "\"load\":{\"reads\":0,\"writes\":964},\"steady\":{\"reads\":997,\"writes\":643},",
        "\"saturation\":{\"reads\":2243,\"writes\":525},\"fills-reads\":{\"reads\":0,\"writes\":3371}"
    );
    let sampled = ["load", "steady", "saturation"];
    let record = filled_record(&files.samples, &sampled, commands);
    let line = files.recorded(&record).unwrap();
    let (head, entries) = phase_entries(&line);
    assert!(
        head.starts_with("{\"form\":1,\"kind\":\"made-filled\",\"run\":\"made-run-2\",\"seed\":7,"),
        "{head}"
    );
    let load = "\"load\",\"open\":0,\"evicted\":51,\"replaces\":0,\"removals\":0,\"refused\":{},\"read_commands\":0,\"write_commands\":964,\"hit_bytes\":0,\"fill_bytes\":14492855,\"elapsed_us\":285750";
    let steady = "\"steady\",\"open\":0,\"evicted\":109,\"replaces\":39,\"removals\":13,\"refused\":{},\"read_commands\":997,\"write_commands\":643,\"hit_bytes\":15007700,\"fill_bytes\":7539225,\"elapsed_us\":3993750";
    let saturation = "\"saturation\",\"open\":0,\"evicted\":109,\"replaces\":0,\"removals\":0,\"refused\":{},\"read_commands\":2243,\"write_commands\":525,\"hit_bytes\":33889199,\"fill_bytes\":7986592,\"elapsed_us\":1015500";
    let fills = "\"fills-reads\",\"open\":0,\"evicted\":819,\"replaces\":0,\"removals\":0,\"refused\":{},\"read_commands\":0,\"write_commands\":3371,\"hit_bytes\":0,\"fill_bytes\":50600235,\"elapsed_us\":1001250";
    assert_eq!(entries, [load, steady, saturation, fills]);
    let product = "\"shape\":null,\"shape_selected\":true,\"shape_run\":{\"queue_pairs\":8},\"shape_product\":{\"queue_pairs\":8},\"compare\":\"whole\",\"clock\":\"scripted\",\"clock_cause\":null,";
    assert_eq!(head.matches(product).count(), 1, "{head}");
    let fewer = changed(
        &record,
        "\"shape_selected\":true,\"shape_run\":{\"queue_pairs\":8}",
        "\"shape_selected\":false,\"shape_run\":{\"queue_pairs\":2}",
    );
    let line = files.recorded(&fewer).unwrap();
    let other = "\"shape\":null,\"shape_selected\":false,\"shape_run\":{\"queue_pairs\":2},\"shape_product\":{\"queue_pairs\":8},";
    assert_eq!(line.matches(other).count(), 1, "{line}");
    let unknown = changed(
        &record,
        "\"shape_selected\":true,\"shape_run\":{\"queue_pairs\":8},\"shape_product\":{\"queue_pairs\":8}",
        "\"shape_selected\":null,\"shape_run\":null,\"shape_product\":null",
    );
    let line = files.recorded(&unknown).unwrap();
    let absent = "\"shape_selected\":null,\"shape_run\":null,\"shape_product\":null,";
    assert_eq!(line.matches(absent).count(), 1, "{line}");
    let another = "the record states another form than 1";
    for form in ["\"form\":2,", "\"form\":\"1\",", ""] {
        let formed = changed(&record, "\"form\":1,", form);
        assert_eq!(files.recorded(&formed), Err(another.to_owned()), "{form}");
    }
    let form =
        |member: &str| format!("the record: the member {member} is missing or of another form");
    for (member, from, to) in [
        (
            "shape_selected",
            "\"shape_selected\":true,",
            "\"shape_selected\":\"true\",",
        ),
        ("shape_selected", "\"shape_selected\":true,", ""),
        (
            "shape_run",
            "\"shape_run\":{\"queue_pairs\":8}",
            "\"shape_run\":8",
        ),
        (
            "shape_product",
            "\"shape_product\":{\"queue_pairs\":8},",
            "",
        ),
        ("clock_cause", "\"clock_cause\":null,", "\"clock_cause\":0,"),
    ] {
        let formed = changed(&record, from, to);
        assert_eq!(files.recorded(&formed), Err(form(member)), "{to}");
    }
    let unevicted = Files {
        composed: changed(&files.composed, "\"evicted\":819,", "\"evicted\":0,"),
        ..filled()
    };
    assert_eq!(
        unevicted.recorded(&record),
        Err(format!("{VOID}phase fills-reads evicted nothing"))
    );
}

fn short(files: &Files) -> Files {
    let cut =
        |text: &str, lines: usize| -> String { text.split_inclusive('\n').take(lines).collect() };
    Files {
        samples: cut(&files.samples, 236),
        composed: cut(&files.composed, 11),
        workload: files.workload.clone(),
    }
}

fn short_record(samples: &str) -> String {
    let mut record = RECORD.to_owned();
    for (from, to) in [
        ("\"fills-load\":{\"reads\":0,\"writes\":1806},", ""),
        ("\"fills-reads\":{\"reads\":0,\"writes\":500},", ""),
        (",\"restart\":{\"reads\":10,\"writes\":0}", ""),
        (",\"refill\":{\"reads\":0,\"writes\":16}", ""),
        (",\"restart\",\"refill\"]", "]"),
        (ASKED_BOTH, ASKED_NONE),
        ("\"ends\":\"refill\"", "\"ends\":\"saturation\""),
        (SPACED_SAMPLES, &sha256::hex(samples.as_bytes())),
    ] {
        record = changed(&record, from, to);
    }
    record
}

#[test]
fn a_short_run_of_three_phases_gives_a_record_and_one_with_mismatched_gets_is_refused() {
    let short = short(&files());
    assert_eq!(
        sha256::hex(short.samples.as_bytes()),
        "677d8b53cc376ae95b48941b298561047e92bb13345283c6c4b9bfa630f54060",
        "the digest of the golden samples' first 236 lines"
    );
    let record = short_record(&short.samples);
    let (head, entries) = phase_entries(RECORDED);
    let head = changed(head, ASKED_BOTH, ASKED_NONE);
    let head = changed(&head, "\"ends\":\"refill\"", "\"ends\":\"saturation\"");
    let three = of_entries(&head, &[entries[0], entries[2], entries[3]]);
    assert_eq!(short.recorded(&record), Ok(three));
    assert_eq!(
        short.refusal(),
        "the composed file holds fewer than five closed phases"
    );
    let timed = changed(
        &record,
        ASKED_NONE,
        "\"fills\":[],\"fills_s\":120,\"spare_slots\":0,\"min_free_slots\":1",
    );
    let settings = "the record's full.settings state another end, other phases of fills, a fills_s above the seconds of a phase of fills, or other units than the workload and the composed file hold";
    assert_eq!(short.recorded(&timed), Err(settings.to_owned()));
    let whole = Files {
        samples: files().samples,
        composed: short.composed.clone(),
        workload: short.workload.clone(),
    };
    let phases = "the samples file holds other phases than the composed file's sampled phases";
    assert_eq!(
        whole.recorded(&short_record(&whole.samples)),
        Err(phases.to_owned()),
        "five sampled phases beside three phase lines"
    );
    let two: String = (short.composed.split_inclusive('\n').take(10)).collect();
    let two = Files {
        composed: two,
        ..self::short(&files())
    };
    assert_eq!(
        two.recorded(&record),
        Err("the composed file holds other closed phases than load, steady and saturation, alone or with the restart and the refill".to_owned())
    );

    let mut samples = short.samples.clone();
    for hit in [
        "[5523500,5524500,5540250,\"get\",4,200000,\"hit\"]",
        "[6023500,6025250,6026000,\"get\",0,4096,\"hit\"]",
    ] {
        samples = changed(&samples, hit, &hit.replace("hit", "mismatched"));
    }
    let mismatched = Files {
        composed: lined(
            &short.composed,
            10,
            "\"hit\":2,\"mismatched\":0,",
            "\"hit\":0,\"mismatched\":2,",
        ),
        samples,
        workload: short.workload.clone(),
    };
    assert_eq!(
        mismatched.recorded(&short_record(&mismatched.samples)),
        Err("2 gets ended mismatched".to_owned()),
        "both of steady's hits"
    );

    let twice = Files {
        samples: changed(
            &short.samples,
            "[5006000,5006000,5009500,\"fill\",1,200000,\"acked\"]",
            "[5006000,5006000,5009500,\"fill\",0,4096,\"acked\"]",
        ),
        ..self::short(&files())
    };
    assert_eq!(
        twice.recorded(&short_record(&twice.samples)),
        Err(departs(
            236,
            "line 4: gives a row of the tape a second time; line 3 gives it first"
        )),
        "the three phases are held to the tape: the load fills key 0 twice and key 1 never"
    );
}

/// A reader that takes a line of today's members alone refuses the run, and one that counts a wait as a refusal or a restart refuses its phase's counts.
#[test]
fn a_run_under_the_planned_turn_gives_the_record_of_the_same_run_with_no_wait_stated() {
    let both = with_both();
    let plain = both.recorded(RECORD).unwrap();
    let lines = both.composed.matches("\"writes_failed\":").count();
    assert_eq!(lines, 7, "five phases and two phases of fills");
    let waited = Files {
        composed: (both.composed).replace("\"writes_failed\":", "\"waits\":61,\"writes_failed\":"),
        ..spaced()
    };
    assert_eq!(waited.recorded(RECORD), Ok(plain));
    let other = Files {
        composed: (both.composed).replace("\"writes_failed\":", "\"waited\":61,\"writes_failed\":"),
        ..spaced()
    };
    assert_eq!(
        other.recorded(RECORD),
        Err("the composed file: line 2".to_owned())
    );
}

const FIVE_CAUSES: &str = "\"refused\":{\"reserve CleanReserve\":40,\"reserve ObjectSlotsFull\":2,\"reserve PayloadFull\":7,\"reserve RetiredPressure\":11,\"unrepeated\":5}";

#[test]
fn each_cause_of_a_phase_of_fills_stands_in_the_record_under_its_name_and_another_is_refused() {
    let both = with_both();
    for cause in [
        "reserve CleanReserve",
        "reserve PayloadFull",
        "reserve ObjectSlotsFull",
        "reserve RetiredPressure",
        "unrepeated",
        "run wait",
        "begin FillSlotsFull",
    ] {
        let one = format!("\"refused\":{{\"{cause}\":65}}");
        let caused = Files {
            composed: changed(&both.composed, FIVE_CAUSES, &one),
            ..spaced()
        };
        let line = caused.recorded(RECORD).unwrap();
        let (_, entries) = phase_entries(&line);
        let held = format!(
            "\"fills-load\",\"open\":0,\"evicted\":880,\"replaces\":0,\"removals\":0,{one},"
        );
        assert!(entries[1].starts_with(&held), "{cause}: {}", entries[1]);
    }
    let sixth = Files {
        composed: changed(
            &both.composed,
            "\"unrepeated\":5}",
            "\"unrepeated\":4,\"begin InProgress\":1}",
        ),
        ..spaced()
    };
    let refused = "the composed file names the cause \"begin InProgress\" in phase fills-load, and a phase of fills counts these causes alone: reserve CleanReserve, reserve PayloadFull, reserve ObjectSlotsFull, reserve RetiredPressure, unrepeated, run wait, begin FillSlotsFull";
    assert_eq!(sixth.recorded(RECORD), Err(refused.to_owned()));
    assert_eq!(sixth.refusal(), refused);

    let counted = "the composed file counts the issued fills or the refusals of phase fills-load otherwise than its ended fills: a closed phase of fills ends each fill it issued acknowledged or refused, and its refusals by cause sum to its refused fills and its restarted fills";
    for (from, to) in [
        ("\"unrepeated\":5}", "\"unrepeated\":6}"),
        ("\"restarted\":62", "\"restarted\":61"),
        ("\"issued\":{\"fill\":903,", "\"issued\":{\"fill\":904,"),
        ("{\"acked\":900,", "{\"acked\":899,"),
    ] {
        let other = Files {
            composed: changed(&both.composed, from, to),
            ..spaced()
        };
        assert_eq!(other.refusal(), counted, "{to}");
    }
    let bytes = |phase: &str, least: u64, most: u64| {
        format!(
            "the composed file states a fill_bytes for phase {phase} outside the {least} to {most} bytes that its acknowledged fills hold among the fills it issued, which take the classes of the tape's load rows in their order"
        )
    };
    let stating = |from: u64, to: u64| Files {
        composed: changed(
            &both.composed,
            &format!("\"fill_bytes\":{from},"),
            &format!("\"fill_bytes\":{to},"),
        ),
        ..spaced()
    };
    let (least, most) = (339 * 4_096 + 561 * 200_000, 336 * 4_096 + 564 * 200_000);
    assert_eq!(
        (least, most),
        (113_588_544, 114_176_256),
        "fills-load issued 903 fills over the tape's 8 load rows, of which keys 0, 2 and 6 hold 4,096 bytes and the other five 200,000: 339 small and 564 large starts, of which 900 were acknowledged"
    );
    for outside in [least - 1, most + 1, 61_430_400] {
        let refused = bytes("fills-load", least, most);
        assert_eq!(
            stating(113_784_448, outside).refusal(),
            refused,
            "{outside}"
        );
    }
    for edge in [least, most] {
        let judged = stating(113_784_448, edge).judged(None);
        assert!(judged.is_ok(), "{edge}: {judged:?}");
    }
    let exact = 94 * 4_096 + 156 * 200_000;
    assert_eq!(
        exact, 31_585_024,
        "fills-reads issued 250 fills and acknowledged each: 94 small and 156 large starts"
    );
    for outside in [exact - 1, exact + 1, 17_062_400] {
        let other = stating(exact, outside);
        let refused = bytes("fills-reads", exact, exact);
        assert_eq!(other.refusal(), refused, "{outside}");
        assert_eq!(other.recorded(RECORD), Err(refused), "{outside}");
    }
    let open = Files {
        composed: changed(
            &both.composed,
            "\"elapsed_us\":120001250",
            "\"elapsed_us\":null",
        ),
        ..spaced()
    };
    assert_eq!(
        open.refusal(),
        "the composed file holds the phase fills-reads left open"
    );
}

fn plain_record() -> String {
    let mut record = RECORD.to_owned();
    for (from, to) in [
        ("\"fills-load\":{\"reads\":0,\"writes\":1806},", ""),
        ("\"fills-reads\":{\"reads\":0,\"writes\":500},", ""),
        (ASKED_BOTH, ASKED_NONE),
        (SPACED_SAMPLES, GOLDEN_SAMPLES),
    ] {
        record = changed(&record, from, to);
    }
    record
}

#[test]
fn more_evictions_than_the_fills_and_replaces_started_since_the_zeroing_are_refused_by_both_words()
{
    let evicting = |whole: &Files, line: usize, from: u64, to: u64| Files {
        composed: lined(
            &whole.composed,
            line,
            &format!("\"evicted\":{from},"),
            &format!("\"evicted\":{to},"),
        ),
        samples: whole.samples.clone(),
        workload: whole.workload.clone(),
    };
    let refused = |phase: &str| {
        format!(
            "the composed file counts more evictions through phase {phase} than the fills and replaces that the run started since its volume was zeroed"
        )
    };
    let held =
        |whole: &Files, record: &str, (line, phase): (usize, &str), [stated, most]: [u64; 2]| {
            let at = evicting(whole, line, stated, most);
            assert!(at.judged(None).is_ok(), "{phase}: {most}");
            assert!(at.recorded(record).is_ok(), "{phase}: {most}");
            let over = evicting(whole, line, stated, most + 1);
            assert_eq!(over.refusal(), refused(phase), "{phase}: {}", most + 1);
            assert_eq!(over.recorded(record), Err(refused(phase)), "{phase}");
        };
    let (whole, record) = (files(), plain_record());
    held(&whole, &record, (2, "load"), [3, 8]);
    held(&whole, &record, (10, "steady"), [0, 12]);
    held(&whole, &record, (20, "restart"), [0, 23]);
    held(&whole, &record, (21, "refill"), [0, 8]);
    held(&with_both(), RECORD, (3, "fills-load"), [880, 970]);
}

#[test]
fn a_row_that_starts_at_or_behind_its_phase_s_cutoff_is_refused_by_both_words() {
    let cutoff = |phase: &str| {
        format!(
            "the files hold a row of phase {phase} that starts at or behind the phase's cutoff, saturation_s from the saturation's begin and restart_span_s from the restart's command"
        )
    };
    let whole = files();
    let saturating = |at: u64| Files {
        samples: changed(
            &whole.samples,
            "[7857750,7857750,7870250,\"get\",1,200000,\"hit\"]",
            &format!("[{at},{at},7870250,\"get\",1,200000,\"hit\"]"),
        ),
        ..files()
    };
    assert!(saturating(7_860_499).judged(None).is_ok());
    let at = saturating(7_860_500);
    assert_eq!(at.refusal(), cutoff("saturation"));
    assert_eq!(at.recorded(&plain_record()), Err(cutoff("saturation")));

    let two = two_seconds(&files());
    let restarting = |start: u64| {
        let composed = changed(
            &two.composed,
            "[9705083,9706000,9708250,\"replace\",2,4096,\"refused\"]",
            &format!("[9705083,{start},9871750,\"replace\",2,4096,\"refused\"]"),
        );
        Files {
            composed: lined(
                &composed,
                19,
                "\"elapsed_us\":1837000",
                "\"elapsed_us\":2000500",
            ),
            samples: changed(
                &two.samples,
                "{\"phase\":\"restart\",\"end_us\":9708250}",
                "{\"phase\":\"restart\",\"end_us\":9871750}",
            ),
            workload: two.workload.clone(),
        }
    };
    let ahead = restarting(9_871_749).judged(None);
    assert!(ahead.is_ok(), "{ahead:?}");
    let at = restarting(9_871_750);
    assert_eq!(at.refusal(), cutoff("restart"));
    assert_eq!(at.recorded(&plain_record()), Err(cutoff("restart")));
}

#[test]
fn a_phase_of_fills_is_held_to_one_second_and_to_the_span_between_its_neighbours_by_both_words() {
    let both = with_both();
    let lasting = |from: u64, to: u64| Files {
        composed: changed(
            &both.composed,
            &format!("\"elapsed_us\":{from},"),
            &format!("\"elapsed_us\":{to},"),
        ),
        ..spaced()
    };
    let refused = |phase: &str| {
        format!(
            "the composed file states an elapsed_us for phase {phase} below one second, or above the span that the samples file leaves between the end of the phase ahead of it and the begin of the phase behind it"
        )
    };
    let spans = [
        ("fills-load", 120_004_512, 125_028_012 - 5_023_250),
        ("fills-reads", 120_001_250, 247_877_012 - 127_874_762),
    ];
    for (phase, stated, room) in spans {
        let whole = lasting(stated, room);
        assert!(whole.judged(None).is_ok(), "{phase}: {room}");
        assert!(whole.recorded(RECORD).is_ok(), "{phase}: {room}");
        for outside in [room + 1, 999_999] {
            let other = lasting(stated, outside);
            assert_eq!(other.refusal(), refused(phase), "{outside}");
            assert_eq!(other.recorded(RECORD), Err(refused(phase)), "{outside}");
        }
    }
}

#[test]
fn the_record_s_fills_s_spare_slots_and_span_are_held_to_the_workload_and_the_files() {
    let both = with_both();
    let settings = "the record's full.settings state another end, other phases of fills, a fills_s above the seconds of a phase of fills, or other units than the workload and the composed file hold";
    for (from, to) in [
        ("\"fills_s\":120,", "\"fills_s\":121,"),
        (
            "\"spare_slots\":152,\"min_free_slots\":153",
            "\"spare_slots\":64,\"min_free_slots\":65",
        ),
    ] {
        let stated = both.recorded(&changed(RECORD, from, to));
        assert_eq!(stated, Err(settings.to_owned()), "{to}");
    }
    let spared = changed(
        &plain_record(),
        "\"spare_slots\":0,\"min_free_slots\":1",
        "\"spare_slots\":152,\"min_free_slots\":153",
    );
    assert_eq!(
        files().recorded(&spared),
        Err(settings.to_owned()),
        "spare slots beside no phase of fills"
    );
    let span = "the record's full.span_bytes states another span than the workload's sizes.volume_gib in bytes";
    for other in ["68719476736", "1073741823"] {
        let stated = format!("\"span_bytes\":{other}");
        let stated = both.recorded(&changed(RECORD, "\"span_bytes\":1073741824", &stated));
        assert_eq!(stated, Err(span.to_owned()), "{other}");
    }
}

#[test]
fn the_record_s_command_counts_are_held_to_what_each_phase_issued_and_acknowledged() {
    let both = with_both();
    let refused = |phase: &str| {
        format!(
            "the record's full.commands state read commands for phase {phase}, which issued no get, or no write command beside the fills and replaces that it acknowledged"
        )
    };
    for (phase, counts, [reads, writes]) in [
        ("load", [0, 16], [1, 16]),
        ("load", [0, 16], [0, 0]),
        ("fills-load", [0, 1806], [1, 1806]),
        ("fills-load", [0, 1806], [0, 0]),
        ("steady", [5, 14], [5, 0]),
        ("saturation", [212, 2], [212, 0]),
        ("fills-reads", [0, 500], [1, 500]),
        ("refill", [0, 16], [1, 16]),
    ] {
        let held = |[reads, writes]: [u64; 2]| {
            format!("\"{phase}\":{{\"reads\":{reads},\"writes\":{writes}}}")
        };
        let stated = changed(RECORD, &held(counts), &held([reads, writes]));
        assert_eq!(both.recorded(&stated), Err(refused(phase)), "{stated}");
    }
    let unwritten = "\"restart\":{\"reads\":10,\"writes\":0}";
    assert_eq!(RECORD.matches(unwritten).count(), 1);
    let unread = changed(RECORD, unwritten, "\"restart\":{\"reads\":0,\"writes\":0}");
    assert!(
        both.recorded(&unread).is_ok(),
        "the restart acknowledged no fill and no replace, and the record holds no hit to a read command"
    );
}

#[test]
fn a_record_of_another_run_digest_cut_or_phases_or_with_a_member_missing_or_twice_is_refused() {
    let both = with_both();
    let refused = |from: &str, to: &str| both.recorded(&changed(RECORD, from, to)).unwrap_err();
    let other = |member: &str| {
        format!("the record states another {member} than the composed file's run line")
    };
    let zeros = format!("\"workload_sha256\":\"{}\"", "0".repeat(64));
    let digest =
        "\"workload_sha256\":\"43f2316945b2f17f20273716113f2d5958a7134c95c52e551d77cc7ef42ff1a5\"";
    for (member, from, to) in [
        ("run", "\"run\":\"made-run-1\"", "\"run\":\"made-run-2\""),
        ("seed", "\"seed\":34", "\"seed\":35"),
        ("kind", "\"kind\":\"made-composed\"", "\"kind\":\"ebs\""),
        ("workload_sha256", digest, zeros.as_str()),
    ] {
        assert_eq!(refused(from, to), other(member));
    }
    let samples =
        "\"samples_sha256\":\"96082c38305d62fac2f0b38b8eb81652663297cb4811337db5faa63410a20199\"";
    let undigested = "the record states another samples_sha256 than the samples file's digest";
    for to in [
        "\"samples_sha256\":null",
        "\"samples_sha256\":\"ed15da487288adfe64b163dd60d37657746207c04cae7575fb2b9710b0c8cfbd\"",
    ] {
        assert_eq!(refused(samples, to), undigested, "{to}");
    }
    assert_eq!(
        refused("\"cut\":null", "\"cut\":\"generator\""),
        "the record states the cut \"generator\""
    );
    let phases = "the record's phases are other phases than the composed file's sampled phases";
    for to in ["\"saturation\"]", "\"saturation\",\"refill\",\"restart\"]"] {
        let from = "\"saturation\",\"restart\",\"refill\"]";
        assert_eq!(refused(from, to), phases, "{to}");
    }
    let commands =
        "the record's full.commands names other phases than the composed file's phase lines";
    let reads = "\"fills-reads\":{\"reads\":0,\"writes\":500},";
    for to in [
        "",
        "\"fills-reads\":{\"reads\":0,\"writes\":500},\"warm\":{\"reads\":0,\"writes\":0},",
        "\"fills\":{\"reads\":0,\"writes\":500},",
    ] {
        assert_eq!(refused(reads, to), commands, "{to}");
    }
    assert_eq!(
        files().recorded(&changed(RECORD, SPACED_SAMPLES, GOLDEN_SAMPLES)),
        Err(commands.to_owned()),
        "a composed file with no phase of fills beside commands of two"
    );
    let settings = "the record's full.settings state another end, other phases of fills, a fills_s above the seconds of a phase of fills, or other units than the workload and the composed file hold";
    for (from, to) in [
        ("\"ends\":\"refill\"", "\"ends\":\"saturation\""),
        (
            ASKED_BOTH,
            "\"fills\":[\"reads\",\"load\"],\"fills_s\":120,\"spare_slots\":152,\"min_free_slots\":153",
        ),
        (
            ASKED_BOTH,
            "\"fills\":[\"load\"],\"fills_s\":120,\"spare_slots\":152,\"min_free_slots\":153",
        ),
        (
            ASKED_BOTH,
            "\"fills\":[\"load\",\"reads\"],\"fills_s\":null,\"spare_slots\":152,\"min_free_slots\":153",
        ),
        (
            ASKED_BOTH,
            "\"fills\":[\"load\",\"reads\"],\"fills_s\":3601,\"spare_slots\":152,\"min_free_slots\":153",
        ),
        ("\"min_free_slots\":153", "\"min_free_slots\":152"),
        ("\"retired_units\":150", "\"retired_units\":151"),
        ("\"reserve_units\":1,", "\"reserve_units\":2,"),
        ("\"low_units\":249", "\"low_units\":250"),
        (
            "\"attach_budget_bytes\":268435456",
            "\"attach_budget_bytes\":268435457",
        ),
    ] {
        assert_eq!(refused(from, to), settings, "{to}");
    }
    let form =
        |member: &str| format!("the record: the member {member} is missing or of another form");
    for (member, from, to) in [
        ("clock", "\"clock\":\"shipped\",", ""),
        ("commit", "\"commit\":\"0123", "\"committed\":\"0123"),
        ("seed", "\"seed\":34", "\"seed\":\"34\""),
        ("cut", "\"cut\":null", "\"cut\":0"),
        ("cut", "\"cut\":null,", ""),
        (
            "shape",
            "\"shape\":{\"units\":64,\"ratio\":0.5}",
            "\"shape\":[]",
        ),
        ("phases", "\"saturation\",\"restart\"", "\"saturation\",3"),
        ("full", "\"span_bytes\":1073741824", "\"span_bytes\":\"64\""),
        ("full", "\"boot\":\"made-boot-1\",", ""),
        (
            "full",
            "\"boot\":\"made-boot-1\",",
            "\"boot\":\"made-boot-1\",\"more\":1,",
        ),
        ("full", "\"namespace\":\"1\"", "\"namespace\":1"),
        (
            "full",
            "\"fills\":[\"load\",\"reads\"]",
            "\"fills\":[\"load\",1]",
        ),
        ("full", "\"fills_s\":120", "\"fills_s\":\"120\""),
        ("full", "\"low_units\":249,", ""),
        ("full", "{\"reads\":212,\"writes\":2}", "{\"reads\":212}"),
        (
            "full",
            "{\"reads\":212,\"writes\":2}",
            "{\"reads\":212,\"writes\":2.5}",
        ),
    ] {
        assert_eq!(refused(from, to), form(member), "{to}");
    }
    let twice = refused("\"cut\":null,", "\"cut\":null,\"cut\":null,");
    assert_eq!(twice, "the record: byte 591: the key \"cut\" repeats");
    let nested = refused("\"reads\":212,", "\"reads\":212,\"reads\":212,");
    assert!(nested.ends_with(": the key \"reads\" repeats"), "{nested}");
    let half = both.recorded(&RECORD[..RECORD.len() / 2]).unwrap_err();
    assert!(half.starts_with("the record: byte "), "{half}");
    let array = both.recorded(&format!("[{RECORD}]")).unwrap_err();
    assert_eq!(array, "the record is no JSON object");
    let second = both.recorded(&format!("{RECORD}{RECORD}")).unwrap_err();
    assert!(second.ends_with(": bytes behind the value"), "{second}");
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
    let hit = "[8371750,8373500,8389250,\"get\",4,200000,\"hit\"]\n";
    let filled = format!(
        "{}[8371750,8389500,8391000,\"fill\",4,200000,\"acked\"]\n",
        hit.replace("hit", "miss")
    );
    let samples = changed(&whole.samples, hit, &filled);
    let mut composed = whole.composed.clone();
    for (from, to) in [
        ("\"fill\":{\"acked\":0,", "\"fill\":{\"acked\":1,"),
        (
            "\"hit\":8,\"mismatched\":0,\"miss\":2,",
            "\"hit\":7,\"mismatched\":0,\"miss\":3,",
        ),
        (
            "\"issued\":{\"fill\":2,\"get\":10,",
            "\"issued\":{\"fill\":3,\"get\":10,",
        ),
    ] {
        composed = lined(&composed, 20, from, to);
    }
    let fill_alone = Files {
        samples: samples.clone(),
        composed: composed.clone(),
        ..files()
    };
    let judged = fill_alone.judged(None).unwrap();
    assert!(
        judged.lines.contains(&recovered("1.002000")),
        "the restart's first get of key 4 misses and its fill is acknowledged at 8391000, so key 4's hit at 10221750 stands behind its fill and key 0's at 8873750 is the first: {}",
        judged.lines
    );
    let first = "[7871750,7875250,7877500,\"replace\",0,4096,\"refused\"]";
    let replaced = changed(&composed, first, &first.replace("refused", "acked"));
    let both = Files {
        samples,
        composed: tallied(&replaced, [5, 9], 1),
        ..files()
    };
    let judged = both.judged(None).unwrap();
    assert!(
        judged.lines.contains(&recovered("1.683250")),
        "key 4's hit stands behind its fill and key 0's behind its replace, which ends at 7877500, so key 5's at 9555000 is the first: {}",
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

    let unfilled = "the composed file holds a closed load that ended a fill unacknowledged, or a closed refill of another count of fills than the population";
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
        departs(
            259,
            "phase load: row 0 of the tape's load section, of key 0, is missing"
        ),
        "a load of seven fills for eight objects"
    );
}

#[test]
fn each_closed_phase_holds_the_rows_that_the_tape_of_the_workload_and_the_seed_gives_it() {
    let whole = files();
    let samples = |from: &str, to: &str| Files {
        samples: changed(&whole.samples, from, to),
        ..files()
    };
    let twice = samples(
        "[5006000,5006000,5009500,\"fill\",1,200000,\"acked\"]",
        "[5006000,5006000,5009500,\"fill\",0,4096,\"acked\"]",
    );
    assert_eq!(
        twice.refusal(),
        departs(
            260,
            "line 4: gives a row of the tape a second time; line 3 gives it first"
        ),
        "a load of eight acknowledged fills that fills key 0 twice and key 1 never"
    );
    let second = "[10715500,10715500,10719000,\"fill\",1,200000,\"acked\"]\n";
    let again = "[10715500,10715500,10719000,\"fill\",0,4096,\"acked\"]\n";
    assert_eq!(
        samples(second, again).refusal(),
        departs(
            260,
            "phase refill: row 1 of the tape's load section, of key 1, is missing"
        ),
        "a refill of eight fills that fills key 0 twice and key 1 never"
    );
    let counted = |composed: &str, line: usize, counts: &[(&str, &str)]| {
        let mut composed = composed.to_owned();
        for (from, to) in counts {
            composed = lined(&composed, line, from, to);
        }
        composed
    };
    let nine = Files {
        samples: changed(&whole.samples, second, &format!("{second}{second}")),
        composed: counted(
            &whole.composed,
            21,
            &[
                ("\"acked\":8,", "\"acked\":9,"),
                ("\"issued\":{\"fill\":8,", "\"issued\":{\"fill\":9,"),
            ],
        ),
        ..files()
    };
    assert_eq!(
        nine.refusal(),
        "the composed file holds a closed load that ended a fill unacknowledged, or a closed refill of another count of fills than the population",
        "a refill that fills key 1 twice in a row and every other key once"
    );

    let hit = "[5523500,5524500,5540250,\"get\",4,200000,\"hit\"]\n";
    let more = Files {
        samples: changed(&whole.samples, hit, &format!("{hit}{hit}")),
        composed: counted(
            &whole.composed,
            10,
            &[
                ("\"hit\":2,", "\"hit\":3,"),
                ("\"fill\":3,\"get\":5,", "\"fill\":3,\"get\":6,"),
            ],
        ),
        ..files()
    };
    assert_eq!(
        more.refusal(),
        departs(
            261,
            "line 16: gives a row of the tape a second time; line 15 gives it first"
        ),
        "a steady of thirteen rows: the get of key 4 at open row 3 stands twice"
    );
    let fewer = Files {
        samples: changed(
            &whole.samples,
            "[6023500,6025250,6026000,\"get\",0,4096,\"hit\"]\n",
            "",
        ),
        composed: counted(
            &whole.composed,
            10,
            &[
                ("\"hit\":2,", "\"hit\":1,"),
                ("\"fill\":3,\"get\":5,", "\"fill\":3,\"get\":4,"),
            ],
        ),
        ..files()
    };
    assert_eq!(
        fewer.refusal(),
        departs(
            259,
            "phase steady: row 6 of the tape's open section, of key 0, is missing"
        ),
        "a steady of eleven rows: open row 6, at 1000000 us, gets key 0"
    );

    let shorter = of_workload(&whole, "\"restart_span_s\": 3", "\"restart_span_s\": 2");
    assert_eq!(
        shorter.refusal(),
        untaped(243),
        "the restart's get of key 7 is intended at 9871750, 2 s behind the command at 7871750, where a span of 2 s cuts the replay"
    );
    let summed = of_workload(&whole, "\"replace_share\": 0.3", "\"replace_share\": 0.75");
    assert_eq!(
        summed.refusal(),
        untaped(15),
        "stream 5 reads 79 of 100 at open row 3, steady's get of key 4: under the shares 0.25 and 0.75 the tape replaces each loaded key that it does not invalidate"
    );
    let keyed = "[8705083,8706000,8709500,\"replace\",4,200000,\"refused\"]";
    let other = Files {
        composed: changed(
            &whole.composed,
            keyed,
            &keyed.replace("\"replace\",4,", "\"replace\",5,"),
        ),
        ..files()
    };
    assert_eq!(
        other.refusal(),
        untaped(275),
        "the composed file's line 15: the tape replaces key 4 at open row 5, and key 5 is of the same class"
    );

    for (phase, line, end_us, elapsed_us) in [
        ("load", 2, 5_023_250u64, 18_500u64),
        ("steady", 10, 6_860_250, 1_836_750),
        ("saturation", 11, 7_870_250, 1_009_750),
        ("restart", 20, 10_709_750, 2_838_500),
        ("refill", 21, 10_732_750, 19_000),
    ] {
        let ended = |end_us: u64| format!("{{\"phase\":\"{phase}\",\"end_us\":{end_us}}}");
        let elapsed = |elapsed_us: u64| format!("\"elapsed_us\":{elapsed_us}");
        let later = Files {
            samples: changed(&whole.samples, &ended(end_us), &ended(end_us + 1)),
            composed: lined(
                &whole.composed,
                line,
                &elapsed(elapsed_us),
                &elapsed(elapsed_us + 1),
            ),
            ..files()
        };
        assert_eq!(
            later.refusal(),
            misended(phase),
            "the last row of {phase} ends at {end_us}"
        );
    }
}

#[test]
fn a_refill_at_its_cap_a_saturation_short_of_its_span_and_other_opens_or_absent_counts_are_refused()
{
    let whole = files();
    let judged = whole.judged(None).unwrap();
    let last = "[10730000,10730000,10732750,\"fill\",7,200000,\"acked\"]";
    let ending = |end_us: u64| Files {
        samples: changed(
            &changed(
                &whole.samples,
                last,
                &last.replace("10732750", &end_us.to_string()),
            ),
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
    let inside = ending(cap - 1).judged(None).unwrap();
    assert!(
        inside
            .lines
            .contains("\"made-composed.refill-time\", \"value\": 59.999999,"),
        "a refill whose last fill ends one microsecond inside 60 s from its command at 10714250: {}",
        inside.lines
    );
    let capped = "the composed file holds a closed refill that ends at or behind refill_cap_s from its command, where the run is cut";
    assert_eq!(ending(cap).refusal(), capped);
    assert_eq!(ending(cap + 1).refusal(), capped);

    let longer = of_workload(&whole, "\"saturation_s\": 1", "\"saturation_s\": 2");
    assert_eq!(
        longer.refusal(),
        misended("saturation"),
        "the saturation's last row ends at 7870250, and 2 s from its begin at 6860500 end at 8860500"
    );
    let closing = |last_end_us: u64, end_us: u64| {
        let mut samples = whole.samples.clone();
        for (from, to) in [
            (
                "[7851250,7851250,7864250,",
                "[7851250,7851250,7860000,".to_owned(),
            ),
            (
                "[7857750,7857750,7870250,",
                format!("[7857750,7857750,{last_end_us},"),
            ),
            (
                "{\"phase\":\"saturation\",\"end_us\":7870250}",
                format!("{{\"phase\":\"saturation\",\"end_us\":{end_us}}}"),
            ),
        ] {
            samples = changed(&samples, from, &to);
        }
        Files {
            samples,
            composed: lined(
                &whole.composed,
                11,
                "\"elapsed_us\":1009750",
                &format!("\"elapsed_us\":{}", end_us - 6_860_500),
            ),
            ..files()
        }
    };
    assert!(
        closing(7_860_400, 7_860_500).judged(None).is_ok(),
        "a saturation whose last get ends at 7860400 closes at its cutoff, 1 s from its begin at 6860500"
    );
    for end_us in [7_860_400, 7_860_499, 7_860_501] {
        assert_eq!(
            closing(7_860_400, end_us).refusal(),
            misended("saturation"),
            "{end_us}"
        );
    }
    assert!(
        closing(7_860_501, 7_860_501).judged(None).is_ok(),
        "a last get that ends one microsecond behind the cutoff ends the saturation"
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
    let fill = "[6690166,6691750,6695000,\"fill\",5,200000,\"acked\"]";
    let unfilled = lined(
        &whole.composed,
        10,
        "\"fill\":{\"acked\":3,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":0}",
        "\"fill\":{\"acked\":2,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":1}",
    );
    let filled = Files {
        samples: changed(&whole.samples, fill, &fill.replace("acked", "refused")),
        composed: lined(
            &unfilled,
            10,
            "\"refused\":{}",
            "\"refused\":{\"revoked\":1}",
        ),
        ..files()
    };
    assert_eq!(
        filled.judged(None).map(|judged| judged.lines),
        Ok(judged.lines.clone()),
        "one refused fill of steady, revoked: the phase holds no refused replace"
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
fn a_row_of_a_word_with_a_share_of_zero_and_a_row_of_another_size_than_its_key_s_class_are_refused()
{
    let whole = files();
    let more_replaces = of_workload(&whole, "\"replace_share\": 0.3", "\"replace_share\": 0.55");
    for zero in ["0", "0.0", "0.000000000"] {
        let invalidates = of_workload(
            &more_replaces,
            "\"invalidate_share\": 0.25",
            &format!("\"invalidate_share\": {zero}"),
        );
        assert_eq!(
            invalidates.refusal(),
            untaped(264),
            "{zero}: stream 5 of seed 34 reads 38 of 100 at open row 0 and 17 at open row 1, so a replace share of 0.55 beside an invalidate share of 0 replaces at both rows, and steady's invalidate of row 1 is the composed file's line 4"
        );
        let replaces = of_workload(
            &whole,
            "\"replace_share\": 0.3",
            &format!("\"replace_share\": {zero}"),
        );
        assert_eq!(
            replaces.refusal(),
            untaped(263),
            "{zero}: steady's first row, the composed file's line 3, is a replace"
        );
    }
    let unweighted = of_workload(&whole, "\"weights\": [1, 3]", "\"weights\": [1, 0]");
    assert_eq!(
        unweighted.refusal(),
        missized("load"),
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
        missized("steady"),
        "4097 is none of sizes.object_bytes"
    );
    assert_eq!(
        sized(200_000).refusal(),
        missized("steady"),
        "the tape draws the first class, of 4096 bytes, for key 8"
    );
    let hit = "[5523500,5524500,5540250,\"get\",4,200000,\"hit\"]";
    let of_a_get = Files {
        samples: changed(&whole.samples, hit, &hit.replace("200000", "200001")),
        ..files()
    };
    assert_eq!(
        of_a_get.refusal(),
        missized("steady"),
        "a hit's bytes enter hit-throughput"
    );
}

const SHORT_REPLAY: &str = "the files hold a restart whose replay ends ahead of the last row that the tape holds for its span, and a refill that begins ahead of the restart's cutoff, restart_span_s from its command: a run leaves a row of the replay unstarted once its clock has reached that cutoff alone";

fn shifted(samples: &str, from: &str, by: u64) -> String {
    let at = samples.find(from).unwrap_or_else(|| panic!("{from}"));
    let later = |number: &str| (number.parse::<u64>().unwrap() + by).to_string();
    let moved = samples[at..].lines().map(|line| {
        if let Some(row) = line.strip_prefix('[') {
            let mut fields: Vec<String> = row.split(',').map(str::to_owned).collect();
            for field in &mut fields[..3] {
                *field = later(field);
            }
            return format!("[{}", fields.join(","));
        }
        let mut text = String::new();
        let mut digits = String::new();
        for symbol in line.chars().chain([' ']) {
            match symbol.is_ascii_digit() {
                true => digits.push(symbol),
                false => {
                    if !digits.is_empty() {
                        text.push_str(&later(&std::mem::take(&mut digits)));
                    }
                    text.push(symbol);
                }
            }
        }
        text.trim_end().to_owned()
    });
    let moved: Vec<String> = moved.collect();
    format!("{}{}\n", &samples[..at], moved.join("\n"))
}

#[test]
fn a_restart_whose_replay_ends_a_row_early_is_refused_where_the_refill_begins_ahead_of_the_restart_s_cutoff()
 {
    let whole = files();
    assert_eq!(whole.judged(None).err(), None, "the control");
    let last = "[10705083,10707000,10709750,\"replace\",1,200000,\"refused\"]\n";
    let mut composed = changed(&whole.composed, last, "");
    for (from, to) in [
        (
            "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":5}},\"evicted\":0,\"held\":0,\"history\":9",
            "\"replace\":{\"acked\":0,\"error\":0,\"hit\":0,\"mismatched\":0,\"miss\":0,\"refused\":4}},\"evicted\":0,\"held\":0,\"history\":8",
        ),
        (
            "\"issued\":{\"fill\":2,\"get\":10,\"invalidate\":3,\"replace\":5}",
            "\"issued\":{\"fill\":2,\"get\":10,\"invalidate\":3,\"replace\":4}",
        ),
        (
            "\"phase\":\"restart\",\"refused\":{},\"restarted\":0,\"rows\":8,",
            "\"phase\":\"restart\",\"refused\":{},\"restarted\":0,\"rows\":7,",
        ),
        (
            "{\"absent\":1,\"elapsed_us\":2838500,",
            "{\"absent\":1,\"elapsed_us\":2672250,",
        ),
    ] {
        composed = changed(&composed, from, to);
    }
    let ended = "{\"phase\":\"restart\",\"end_us\":10709750}";
    let samples = changed(
        &whole.samples,
        ended,
        "{\"phase\":\"restart\",\"end_us\":10543500}",
    );
    let short = Files {
        samples: samples.clone(),
        composed: composed.clone(),
        ..files()
    };
    assert_eq!(
        short.refusal(),
        SHORT_REPLAY,
        "the restart's command stands at 7,871,750 and its span is 3 seconds, so its cutoff is 10,871,750; the replace due at 10,705,083 is unstarted and the refill begins at 10,713,750"
    );

    let refill = "{\"phase\":\"refill\",\"begin_us\":10713750,\"command_us\":10714250}";
    let reached = Files {
        samples: shifted(&samples, refill, 158_000),
        composed,
        ..files()
    };
    assert!(
        reached
            .samples
            .contains("{\"phase\":\"refill\",\"begin_us\":10871750,\"command_us\":10872250}"),
        "{}",
        reached.samples
    );
    assert_eq!(
        reached.judged(None).err(),
        None,
        "the same short replay ahead of a refill that begins at the cutoff: the run's clock reached it"
    );
    let ahead = Files {
        samples: shifted(&samples, refill, 157_999),
        ..reached
    };
    assert_eq!(
        ahead.refusal(),
        SHORT_REPLAY,
        "one microsecond ahead of the cutoff"
    );
}
