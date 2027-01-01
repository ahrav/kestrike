//! The cases of `decide`. Each sentence is written by hand, and the digests are what `sha256sum`
//! prints. The two expected files are the committed examples, which the cases of the gate's reader
//! read as well.

use std::cell::Cell;
use std::fs;
use std::io;
use std::sync::LazyLock;

use super::*;
use crate::hit_gate::test_support::top;
use crate::host_stop::{Disk, Files};
use crate::paths::tests::{Scratch, names_in};
use crate::readiness::decide_support::{BACK, BUILD, FORTH, NOW, judged};

const START: &str = include_str!("../../../kestrike/src/failover/wave_decision_examples/start.txt");
const ROLLBACK: &str =
    include_str!("../../../kestrike/src/failover/wave_decision_examples/rollback.txt");
const START_SHA256: &str = "69a0f2da13049778fcdd18b64be8f6e40a4a35974c85a2c8f004f74ac253845f";
const ROLLBACK_SHA256: &str = "654b5f9db22ce1ee4ef8f9a344c780594dc2bdc1b8bf9135f3240eb555f9e47c";

/// What one judgment gives `decide`.
struct Made {
    record: Object,
    receipt: Object,
    text: String,
}

/// The judgment behind `steps`, which the judge takes.
fn made(steps: &str) -> Made {
    let (record, receipt) = judged(steps);
    shown(record, receipt.expect("the judge gives a receipt"))
}

fn shown(record: Object, receipt: Object) -> Made {
    let text = hit_gate::render(&Value::Object(receipt.clone())).expect("the receipt has a layout");
    Made {
        record,
        receipt,
        text,
    }
}

static PASSING: LazyLock<Made> = LazyLock::new(|| made("[]"));
static SCHEMA: LazyLock<Schema> =
    LazyLock::new(|| Schema::read(&top()).expect("the checkout declares a release"));

type Decisions = Vec<(&'static str, String)>;

/// What the command line of the examples asks for under the receipt of `made`, behind `edit`.
fn asked(made: &Made, edit: impl FnOnce(&mut Asked)) -> Asked {
    let release =
        |text: &str| Release::read(text.as_bytes(), "file", &SCHEMA).expect("the release reads");
    let mut asked = Asked {
        zone: 7,
        color: 2,
        launch_agent: "launch".to_owned(),
        change_author: "author".to_owned(),
        release: release(FORTH),
        build: BUILD.to_owned(),
        until: 1_799_056_800,
        rollback: Some((release(BACK), 1_799_658_000)),
        receipt: made.text.as_bytes().to_vec(),
    };
    edit(&mut asked);
    asked
}

/// The files that `made` gives at `now` for the wave of the examples behind `edit`, or the refusal.
fn files(made: &Made, now: u64, edit: impl FnOnce(&mut Asked)) -> Result<Decisions, String> {
    decided(
        &asked(made, edit),
        &made.record,
        &made.receipt,
        &made.text,
        now,
    )
    .map_err(|refusal| refusal.sentence().to_string())
}

fn whole() -> Decisions {
    vec![
        ("rollback.txt", ROLLBACK.to_owned()),
        ("start.txt", START.to_owned()),
    ]
}

/// The lines that [`laid`] gives for `files` in the directory at `path`, or its sentence.
fn put_at(steps: &impl RecordFiles, path: &Path, files: &Decisions) -> Result<String, String> {
    let laid = opened(steps, path).and_then(|held| laid(steps, &held, path, files));
    laid.map_err(|refusal| refusal.sentence().to_string())
}

#[test]
fn the_made_record_with_every_gate_lifted_gives_the_two_committed_examples() {
    let scratch = Scratch::new("readiness-decide");
    let files = files(&PASSING, NOW, |_| {}).expect("the made receipt gives a decision");
    let lines = put_at(&Disk, &scratch.0, &files).expect("the files are written");
    let at = scratch.0.display();
    let expected =
        format!("{ROLLBACK_SHA256}  {at}/rollback.txt\n{START_SHA256}  {at}/start.txt\n");
    assert_eq!(lines, expected);
    let read = |name: &str| fs::read_to_string(scratch.0.join(name)).expect("the file reads");
    assert_eq!(read("rollback.txt"), ROLLBACK);
    assert_eq!(read("start.txt"), START);
}

#[test]
fn a_release_with_no_way_back_gives_one_start_decision_that_reads_none() {
    let files = files(&PASSING, NOW, |asked| asked.rollback = None);
    let start = START.replace(ROLLBACK_SHA256, "none");
    assert_eq!(files, Ok(vec![("start.txt", start)]));
}

/// The day of the inputs is the UTC day 2027-01-04, from 1,799,020,800 to ahead of 1,799,107,200.
#[test]
fn inputs_of_another_day_than_today_are_refused() {
    let at = |now: u64| {
        let long = |asked: &mut Asked| asked.until = 1_799_200_000;
        files(&PASSING, now, long).map(|files| files.len())
    };
    let other = |today: &str| {
        Err(format!(
            "the inputs are of the day 2027-01-04, and today is {today}"
        ))
    };
    assert_eq!(at(1_799_020_799), other("2027-01-03"));
    assert_eq!(at(1_799_020_800), Ok(2));
    assert_eq!(at(1_799_107_199), Ok(2));
    assert_eq!(at(1_799_107_200), other("2027-01-05"));
}

/// Each row turns one place of the receipt that the command line gives.
#[test]
fn a_receipt_of_other_bytes_than_this_run_s_is_refused() {
    let empty = "4f53cda18c2baa0c0354bb5f9a3ecbe5ed12ab4d8e11ba873c2f11161202b945";
    let rows = [
        (
            "one word edited by hand",
            "\"ready\": true",
            "\"ready\": false",
        ),
        ("the register of another receipt", empty, &"e9".repeat(32)),
        ("a further line feed", "\n}\n", "\n}\n\n"),
    ];
    let refusal = "the receipt holds other bytes than the one that this run gives for the inputs";
    for (name, from, to) in rows {
        assert_eq!(PASSING.text.matches(from).count(), 1, "{name}");
        let other = PASSING.text.replace(from, to);
        let given = files(&PASSING, NOW, |asked| asked.receipt = other.into_bytes());
        assert_eq!(given, Err(refusal.to_owned()), "{name}");
    }
}

/// The evidence of the first two judgments is whole. In the third a gate's own item failed, and in
/// the fourth an item that no gate reads is 31 days old under an age of 30.
#[test]
fn an_open_gate_a_contradicted_one_and_a_stale_item_are_refused() {
    let open = |gate: &str| format!(r#"["set", ["record", "gates", "{gate}", "lifted"], false]"#);
    let several = [
        "end-contract",
        "models",
        "simulation",
        "deploy-gate",
        "budgets",
    ];
    let aged = |date: &str| format!(r#"[["set", ["inputs", "reviews", 0, "date"], "{date}"]]"#);
    let why = "the record does not lift it";
    let rows = [
        (
            format!("[{}]", open("deploy-gate")),
            format!("open gates, 1 in all: deploy-gate: {why}"),
        ),
        (
            format!("[{}]", several.map(open).join(", ")),
            format!("open gates, 5 in all: end-contract: {why}; models: {why}; simulation: {why}"),
        ),
        (
            r#"[["set", ["results", "gd-GD-9", "value", "record", "verdict"], "DISPROVEN"]]"#
                .into(),
            "gate gamedays is lifted while its items ['census-full-staging'] are unresolved".into(),
        ),
        (
            aged("2026-12-04"),
            "items ['support-model'] are unresolved and no accepted exception covers them".into(),
        ),
    ];
    for (steps, sentence) in rows {
        assert_eq!(files(&made(&steps), NOW, |_| {}), Err(sentence));
    }
    let oldest = files(&made(&aged("2026-12-05")), NOW, |_| {});
    assert_eq!(oldest.map(|files| files.len()), Ok(2), "30 days old");
}

/// An accepted exception covers a stale item off the floors. The receipt's `ready` is then false,
/// and the decision stands. Both files name the digest of that exception's register, which
/// `sha256sum` prints for the register's canonical text written by hand:
/// `[{"approver":"risk-authority","compensating_control":"a control","expiry":"2027-01-04",`
/// `"item":"support-model","reason":"a reason","risk_owner":"an-owner","state":"accepted"}]`,
/// in one line, and the digest of the receipt's own bytes.
#[test]
fn an_item_under_an_accepted_exception_refuses_no_decision() {
    let covered = made(
        r#"[["set", ["inputs", "reviews", 0, "date"], "2026-12-04"],
            ["set", ["inputs", "exceptions"], [{"item": "support-model", "reason": "a reason",
              "risk_owner": "an-owner", "approver": "risk-authority", "expiry": "2027-01-04",
              "compensating_control": "a control"}]]]"#,
    );
    assert_eq!(covered.receipt.get("ready"), Some(&Value::Bool(false)));
    let register = "d2b96470c51715f8856527ced163374c55cb8e1367573544479bf4cdb6864db7";
    let bound = format!(
        "\nreceipt-sha256={}\nregister-sha256={register}\n",
        hexdigest(covered.text.as_bytes())
    );
    let today = |asked: &mut Asked| asked.until = 1_799_107_200;
    for (name, text) in files(&covered, NOW, today).expect("the exception is accepted") {
        assert!(text.contains(&bound), "{name}: {text}");
    }
    let ending =
        |until: u64| files(&covered, NOW, |asked| asked.until = until).map(|files| files.len());
    let past = "the start decision ends at 1799107201, past the receipt's last day, 2027-01-04";
    assert_eq!(ending(1_799_107_200), Ok(2));
    assert_eq!(ending(1_799_107_201), Err(past.to_owned()));
}

/// The judge itself refuses each record, so no receipt reaches `decide`. Every gate is lifted but in
/// the fifth row, which shows that the gate `budgets` holds a null budget by itself.
#[test]
fn a_record_that_lacks_a_gate_a_role_a_budget_or_an_age_gives_no_receipt() {
    let null = |path: &str| format!(r#"[["set", {path}, null]]"#);
    let lifted = |gate: &str, why: &str| format!("gate {gate} is lifted while {why}");
    let budget = r#"["context.gamedays", "budgets", "origin-load", "value"]"#;
    let rows = [
        (
            r#"[["drop", ["record", "gates", "deploy-gate"]]]"#.to_owned(),
            "gates are not ['end-contract', 'store-qualification', 'real-path', ".to_owned(),
        ),
        (
            null(r#"["record", "authority", "launch"]"#),
            lifted("authority", "authority role launch is null"),
        ),
        (
            null(r#"["record", "authority", "risk"]"#),
            lifted("authority", "authority role risk is null"),
        ),
        (
            null(budget),
            lifted("gamedays", "GD-2 is blocked: budget origin-load is null"),
        ),
        (
            format!(
                r#"[["set", {budget}, null], ["set", ["record", "gates", "gamedays", "lifted"], false]]"#
            ),
            lifted("budgets", "budget origin-load is null"),
        ),
        (
            null(r#"["record", "items", 0, "max_age_days"]"#),
            lifted("evidence-age", "POLICY UNDEFINED: item support-model "),
        ),
        (
            r#"[["set", ["record", "authority", "risk"], "@Launch "]]"#.to_owned(),
            lifted(
                "authority",
                "authority roles launch and risk name one role, ",
            ),
        ),
    ];
    for (steps, sentence) in rows {
        let refusal = judged(&steps).1.expect_err("the judge refuses the record");
        let opening = format!("malformed readiness record: {sentence}");
        let said = refusal.sentence().to_string();
        assert!(said.starts_with(&opening), "{said}");
    }
}

/// Each row turns one answer of the command line under the made receipt.
#[test]
fn a_wave_that_the_receipt_does_not_carry_is_refused() {
    type Edit = fn(&mut Asked);
    let unnamed =
        "the build record is not one whole record of a build with the output kestrike-owner";
    let revision = "c".repeat(39);
    let target = "0123456789abcdef".repeat(4);
    let rows: [(Edit, &str); 21] = [
        (
            |asked| asked.launch_agent = "launcher".into(),
            "the launch agent launcher is not the record's launch role, launch",
        ),
        (
            |asked| asked.launch_agent = "risk-authority".into(),
            "the launch agent risk-authority is not the record's launch role, launch",
        ),
        (
            |asked| asked.change_author = "@LAUNCH".into(),
            "the change author @LAUNCH is the launch agent launch",
        ),
        (
            |asked| asked.build = BUILD.replace("=cccc", "=dccc"),
            &format!(
                "the release's target was built from d{revision} and the receipt judges c{revision}"
            ),
        ),
        (
            |asked| asked.build = BUILD.replace("sha256=0123", "sha256=1123"),
            &format!(
                "the release's target is {target} and the build record's kestrike-owner is 1{}",
                &target[1..]
            ),
        ),
        (
            |asked| asked.build = BUILD.replace("output=kestrike-owner", "output=kestrike-bind"),
            unnamed,
        ),
        (
            |asked| asked.build = BUILD.replace("inspect exec", "owner exec"),
            unnamed,
        ),
        (
            |asked| asked.build = BUILD.replace("record=1", "record=2"),
            unnamed,
        ),
        // One record ends behind its revision, and a whole one of another revision follows.
        (
            |asked| {
                let head = BUILD.split_inclusive('\n').take(2).collect::<String>();
                asked.build = head + &BUILD.replace("=cccc", "=dccc");
            },
            unnamed,
        ),
        // One record ends in its owner's line, and a whole one of another owner follows.
        (
            |asked| {
                let (cut, _) = BUILD.split_once(" because").unwrap();
                asked.build = format!("{cut}\n{}", BUILD.replace("=0123", "=1123"));
            },
            unnamed,
        ),
        (|asked| asked.build = BUILD.repeat(2), unnamed),
        (
            |asked| {
                asked.build =
                    BUILD.replace("source-revision=", "source-revision=d\nsource-revision=")
            },
            unnamed,
        ),
        // A print that no output line announces stands behind the last one.
        (
            |asked| asked.build = format!("{BUILD}{}", &BUILD[BUILD.find("format-set").unwrap()..]),
            unnamed,
        ),
        // The owner's line stands behind the print.
        (
            |asked| {
                let at = BUILD.find("output=kestrike-owner").unwrap();
                let end = BUILD.find("format-set").unwrap();
                asked.build = [&BUILD[..at], &BUILD[end..], &BUILD[at..end]].concat();
            },
            unnamed,
        ),
        (
            |asked| asked.rollback.as_mut().unwrap().0.id = 41,
            "the release of the way back has the start's release ID, 41",
        ),
        (
            |asked| asked.release.colors = vec![5],
            "release 41 orders no color 2",
        ),
        (
            |asked| asked.rollback.as_mut().unwrap().0.colors = vec![5],
            "release 40 orders no color 2",
        ),
        (
            |asked| asked.until = NOW,
            "the start decision ends at 1799053200, which is past",
        ),
        (
            |asked| asked.until = 1_801_612_801,
            "the start decision ends at 1801612801, past the receipt's last day, 2027-02-02",
        ),
        (
            |asked| asked.until = u64::MAX,
            "the start decision ends at 18446744073709551615, past the receipt's last day, \
             2027-02-02",
        ),
        (
            |asked| asked.rollback.as_mut().unwrap().1 = 1_799_056_799,
            "the rollback decision ends at 1799056799, ahead of the start decision's end at \
             1799056800",
        ),
    ];
    for (edit, sentence) in rows {
        assert_eq!(files(&PASSING, NOW, edit), Err(sentence.to_owned()));
    }
}

/// The last day counts whole, one second is life enough, the two ends may be one, and a second
/// spelling of the record's launch role is the same person.
#[test]
fn the_bounds_of_a_decision_s_answers_are_taken() {
    let accepted: [fn(&mut Asked); 3] = [
        |asked| {
            asked.until = 1_801_612_800;
            asked.rollback.as_mut().unwrap().1 = 1_801_612_800;
        },
        |asked| asked.until = NOW + 1,
        |asked| asked.launch_agent = "@Launch".into(),
    ];
    for (at, edit) in accepted.into_iter().enumerate() {
        let files = files(&PASSING, NOW, edit);
        assert_eq!(files.map(|files| files.len()), Ok(2), "row {at}");
    }
}

/// A receipt with no last day sets no end, and none is assumed.
#[test]
fn a_receipt_with_no_last_day_is_refused() {
    let mut receipt = PASSING.receipt.clone();
    receipt.insert("valid_until", Value::Null);
    let endless = shown(PASSING.record.clone(), receipt);
    let past = "the start decision ends at 1799056800, past the receipt's last day, None";
    assert_eq!(files(&endless, NOW, |_| {}), Err(past.to_owned()));
}

/// The system's steps, each of them told to `told` by its name ahead of it, which may fail it. A write
/// takes 100 bytes at most, so each file takes several.
struct Steps<'a> {
    told: &'a dyn Fn(&str) -> io::Result<()>,
}

impl Files for Steps<'_> {
    fn write(&self, file: &File, bytes: &[u8]) -> io::Result<usize> {
        (self.told)("write")?;
        Disk.write(file, &bytes[..bytes.len().min(100)])
    }

    fn fsync_directory(&self, directory: &File) -> io::Result<()> {
        (self.told)("directory")?;
        Disk.fsync_directory(directory)
    }

    fn unlink(&self, directory: &File, name: &OsStr) -> io::Result<()> {
        (self.told)(&format!("unlink {}", name.display()))?;
        Disk.unlink(directory, name)
    }
}

impl RecordFiles for Steps<'_> {
    fn link_name(&self, directory: &File, from: &OsStr, to: &OsStr) -> io::Result<()> {
        (self.told)(&format!("link {}", to.display()))?;
        Disk.link_name(directory, from, to)?;
        (self.told)(&format!("linked {}", to.display()))
    }

    fn hold(&self, file: &File) -> io::Result<File> {
        (self.told)("hold")?;
        Disk.hold(file)
    }
}

/// A second run over one directory changes no byte of it, and a start that finds another entry at its
/// name takes the rollback back.
#[test]
fn a_run_that_cannot_make_both_files_leaves_the_directory_as_it_was() {
    let scratch = Scratch::new("readiness-decide-taken");
    let taken = |name: &str| {
        let path = Text::from_os(scratch.0.join(name).as_os_str()).repr();
        Err(format!(
            "{path} is not written: another entry stands at its name"
        ))
    };
    let read = |name: &str| fs::read_to_string(scratch.0.join(name)).expect("the file reads");
    put_at(&Disk, &scratch.0, &whole()).expect("the first run writes both");
    assert_eq!(put_at(&Disk, &scratch.0, &whole()), taken("rollback.txt"));
    assert_eq!(names_in(&scratch.0), NAMES);
    assert_eq!(read("rollback.txt"), ROLLBACK);
    assert_eq!(read("start.txt"), START);
    fs::remove_file(scratch.0.join("rollback.txt")).expect("the file goes");
    fs::write(scratch.0.join("start.txt"), "kept\n").expect("another file takes the name");
    assert_eq!(put_at(&Disk, &scratch.0, &whole()), taken("start.txt"));
    assert_eq!(names_in(&scratch.0), ["start.txt"]);
    assert_eq!(read("start.txt"), "kept\n");
}

/// The third write of a file, which holds more than 200 bytes, finds a part of it in the directory
/// under a hidden name alone: a run that ends there leaves no decision.
#[test]
fn a_write_that_fails_in_the_middle_leaves_no_visible_name() {
    let scratch = Scratch::new("readiness-decide-write");
    let writes = Cell::new(0);
    let told = |step: &str| {
        writes.set(writes.get() + u32::from(step == "write"));
        if step != "write" || writes.get() < 3 {
            return Ok(());
        }
        let names = names_in(&scratch.0);
        assert!(names.len() == 1 && names[0].starts_with('.'), "{names:?}");
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let refused = put_at(&Steps { told: &told }, &scratch.0, &whole());
    let path = Text::from_os(scratch.0.join("rollback.txt").as_os_str()).repr();
    let expected = format!("{path} is not written: Input/output error");
    assert_eq!(refused, Err(expected));
    assert_eq!(names_in(&scratch.0), [""; 0]);
}

/// Between the two files the directory gives its name to another one, which holds a file of its own,
/// and the start's link then fails. The run takes its own rollback back where it put it.
#[test]
fn a_start_that_cannot_be_linked_takes_back_this_run_s_rollback_alone() {
    let scratch = Scratch::new("readiness-decide-turned");
    let at = |name: &str| scratch.0.join(name);
    for name in ["output", "another"] {
        fs::create_dir(at(name)).expect("the directory is made");
    }
    fs::write(at("another/rollback.txt"), "kept\n").expect("the file is written");
    let told = |step: &str| {
        if step != "link start.txt" {
            return Ok(());
        }
        assert_eq!(names_in(&at("output"))[1..], ["rollback.txt"]);
        fs::rename(at("output"), at("held"))?;
        fs::rename(at("another"), at("output"))?;
        Err(io::Error::from_raw_os_error(libc::EIO))
    };
    let refused = put_at(&Steps { told: &told }, &at("output"), &whole());
    let path = Text::from_os(at("output/start.txt").as_os_str()).repr();
    let expected = format!("{path} is not written: Input/output error");
    assert_eq!(refused, Err(expected));
    assert_eq!(names_in(&at("held")), [""; 0]);
    let kept = fs::read_to_string(at("output/rollback.txt")).expect("the other file stands");
    assert_eq!(kept, "kept\n");
}

/// Nothing is removed once the start stands or may stand, and the sentence names what stands. In the
/// second row the start's link is made and reports an error, and the file's identity cannot be read to
/// tell so. In the last one the start is not linked, and the rollback cannot be taken back.
#[test]
fn a_run_that_leaves_a_file_names_each_that_stands() {
    let stands = |failing: &[&str], names: &[&str]| {
        let scratch = Scratch::new("readiness-decide-stands");
        let linked = Cell::new(false);
        let told = |step: &str| {
            linked.set(linked.get() || step == "linked rollback.txt");
            match linked.get() && failing.contains(&step) {
                true => Err(io::Error::from_raw_os_error(libc::EIO)),
                false => Ok(()),
            }
        };
        let refused = put_at(&Steps { told: &told }, &scratch.0, &whole());
        assert_eq!(names_in(&scratch.0), names);
        let directory = format!("{}/", scratch.0.display());
        refused.map_err(|sentence| sentence.replace(&directory, ""))
    };
    let unsynced = "'rollback.txt' stands and 'start.txt' stands, and their directory is not \
                    synced: Input/output error";
    let unknown = "'start.txt' may stand: its link failed (Input/output error) and its name cannot \
                   be compared with the file this run wrote (Input/output error); 'rollback.txt' \
                   stands";
    let kept = "'start.txt' is not written: Input/output error; 'rollback.txt' is not removed: \
                Input/output error";
    let rows: [(&[&str], &[&str], &str); 3] = [
        (&["directory"], &NAMES, unsynced),
        (&["hold", "linked start.txt"], &NAMES, unknown),
        (
            &["link start.txt", "unlink rollback.txt"],
            &NAMES[..1],
            kept,
        ),
    ];
    for (failing, names, sentence) in rows {
        assert_eq!(stands(failing, names), Err(sentence.to_owned()));
    }
}

/// The clock is read where the decision is made. A judgment that ends at the asked end, or a clock
/// ahead of 1970, makes no file, and one second less makes both.
#[test]
fn a_decision_is_made_at_the_one_reading_of_the_clock() {
    let scratch = Scratch::new("readiness-decide-clock");
    let asked = asked(&PASSING, |_| {});
    let judged = (&PASSING.record, &PASSING.receipt, PASSING.text.as_str());
    let held = opened(&Disk, &scratch.0).expect("the directory opens");
    let readings = Cell::new(0);
    let made_at = |now: Option<u64>| {
        let clock = || {
            readings.set(readings.get() + 1);
            now
        };
        let made = issued(&Disk, (&held, &scratch.0), &asked, judged, &clock);
        let names = names_in(&scratch.0);
        (made.map_err(|why| why.sentence().to_string()).err(), names)
    };
    let none = |sentence: &str| (Some(sentence.to_owned()), Vec::new());
    let past = "the start decision ends at 1799056800, which is past";
    assert_eq!(made_at(Some(1_799_056_800)), none(past));
    let early = "the wall clock stands ahead of 1970";
    assert_eq!(made_at(None), none(early));
    assert_eq!(
        made_at(Some(1_799_056_799)),
        (None, NAMES.map(str::to_owned).to_vec())
    );
    assert_eq!(readings.get(), 3);
}

#[test]
fn an_output_directory_that_does_not_open_is_refused() {
    let scratch = Scratch::new("readiness-decide-shut");
    let file = scratch.0.join("file");
    fs::write(&file, "kept\n").expect("the file is written");
    for (directory, why) in [
        (scratch.0.join("absent"), "No such file or directory"),
        (file, "Not a directory"),
    ] {
        let path = Text::from_os(directory.as_os_str()).repr();
        let expected = format!("the directory {path} cannot be opened: {why}");
        assert_eq!(put_at(&Disk, &directory, &whole()), Err(expected));
    }
    assert_eq!(names_in(&scratch.0), ["file"]);
}
