//! The plan's and the tape's readers refuse what the driver's loops cannot run: a plan outside its
//! bounds or its one text, a plan that names no workload digest or one out of its form, a tape
//! whose header names another workload digest than the plan's, a class whose buffer one allocation
//! of the target cannot take, a tape
//! with no fill, a tape whose sections do not fit each other, a key that names two classes, a new
//! key out of its order, a line out of its written form and a row out of the form of its section.
//! The driver takes a concurrency above 0, a saturation section with a row, one class a key and a
//! sum of a class's two sizes that overflows no `usize` on the reader's word alone.

use std::cell::Cell;

use super::support_tests::{POPULATION, WORKLOAD, tape_of, tape_text};
use super::{Plan, Tape};
use crate::measure::workload::Workload;

/// The plan of the cases' workload: its last line holds the SHA-256 of `support_tests::WORKLOAD`,
/// which the header of that workload's tape names.
pub(super) const PLAN: &str = "run case\nobject_bytes 64 123 1883 63\nmetadata_bytes 48 48 48 0\n\
                               concurrency 3\nsteady_s 2\nsaturation_s 1\n\
                               workload_sha256 \
                               fe016ab4e03c9b9fe95fda571ac40158c7cc7bd9c60b529ce54c24a8c73cd7c6\n";

/// The steady phase's requests at the rate of the cases' workload.
const STEADY: usize = 60;

fn plan() -> Plan {
    Plan::read(PLAN).expect("the plan reads")
}

/// The number, counted from 1, of the first line of `text` that is not the line `tape` holds
/// there. Where `text` is the writer's tape with one line changed or a line added, that is the
/// line a refusal of `text` names.
fn first_changed(tape: &str, text: &str) -> usize {
    let lines = tape.lines().zip(text.lines());
    lines
        .take_while(|(written, changed)| written == changed)
        .count()
        + 1
}

/// The tape with the first row of `section` that `pick` takes written again with the key and the
/// class `pick` gives for the row's own.
pub(super) fn edited(
    tape: &str,
    section: &str,
    pick: impl Fn(u64, u64) -> Option<(u64, u64)>,
) -> String {
    let opening = format!("{{\"section\":\"{section}\"");
    let (mut inside, mut done) = (false, false);
    let mut out = String::new();
    for line in tape.lines() {
        if line.starts_with('{') {
            inside = line.starts_with(&opening);
        }
        let mut values: Vec<String> = line.split(',').map(str::to_owned).collect();
        let row = inside && !done && line.starts_with('[');
        let number = |at: usize| -> u64 { values[at].parse().expect("a number of a row") };
        if let Some((key, class)) = row.then(|| pick(number(2), number(3))).flatten() {
            (values[2], values[3]) = (key.to_string(), class.to_string());
            done = true;
        }
        out.push_str(&values.join(","));
        out.push('\n');
    }
    assert!(done, "a row of section {section} is written again");
    out
}

#[test]
fn the_plan_s_reader_takes_the_one_text_of_a_plan_inside_its_bounds() {
    assert_eq!(
        Plan::read(PLAN).map(|plan| plan.text()),
        Ok(PLAN.to_owned())
    );
    let outside = |name: &str, bounds: &str| format!("{name} holds a value outside {bounds}");
    let other = "the text is not the seven lines of a plan as the tool writes them";
    let digest = PLAN.trim_end().rsplit(' ').next().expect("a digest");
    let line = format!("workload_sha256 {digest}\n");
    let unformed = "workload_sha256 is not 64 lowercase hexadecimal digits";
    for (from, to, refusal) in [
        (
            line.as_str(),
            "",
            "the line workload_sha256 is absent or out of its place".to_owned(),
        ),
        (digest, &digest[..63], unformed.to_owned()),
        (digest, &format!("{digest}0"), unformed.to_owned()),
        (digest, &digest.to_uppercase(), unformed.to_owned()),
        (digest, &digest.replacen('f', "g", 1), unformed.to_owned()),
        (line.as_str(), &format!("{line}{line}"), other.to_owned()),
        (
            "concurrency 3",
            "concurrency 0",
            outside("concurrency", "1 to 1024"),
        ),
        (
            "concurrency 3",
            "concurrency 1025",
            outside("concurrency", "1 to 1024"),
        ),
        (
            "steady_s 2",
            "steady_s 0",
            outside("steady_s", "1 to 86400"),
        ),
        (
            "saturation_s 1",
            "saturation_s 0",
            outside("saturation_s", "1 to 86400"),
        ),
        (
            "64 123",
            "0 123",
            outside("object_bytes", "1 to 4294967296"),
        ),
        ("concurrency 3", "concurrency 3 4", other.to_owned()),
        ("concurrency 3", "concurrency 03", other.to_owned()),
        ("steady_s 2\n", "steady_s 2\r\n", other.to_owned()),
        (
            "steady_s 2",
            "steady_s two",
            "steady_s holds a value that is no number".to_owned(),
        ),
        (
            "run case",
            "run Case",
            "run is not 1 to 64 bytes of lower-case letters, digits and hyphens".to_owned(),
        ),
        (
            "metadata_bytes 48 48 48 0",
            "metadata_bytes 48 48 48",
            "object_bytes and metadata_bytes do not hold one size each for 1 to 64 classes"
                .to_owned(),
        ),
        (
            "concurrency 3\nsteady_s 2\n",
            "steady_s 2\nconcurrency 3\n",
            "the line concurrency is absent or out of its place".to_owned(),
        ),
    ] {
        let text = PLAN.replacen(from, to, 1);
        assert_ne!(text, PLAN, "{from} stands in the plan");
        assert_eq!(Plan::read(&text), Err(refusal), "{to}");
    }
    let unended = PLAN.trim_end();
    assert_eq!(Plan::read(unended), Err(other.to_owned()));
    // A text out of its bounds in two lines is refused for the earlier one, in the order of the
    // plan's lines: a digest out of its form is named behind every value ahead of it.
    for (from, to, refusal) in [
        (
            "run case",
            "run Case",
            "run is not 1 to 64 bytes of lower-case letters, digits and hyphens".to_owned(),
        ),
        (
            "64 123",
            "0 123",
            outside("object_bytes", "1 to 4294967296"),
        ),
        (
            "saturation_s 1",
            "saturation_s 0",
            outside("saturation_s", "1 to 86400"),
        ),
    ] {
        let text = PLAN
            .replacen(from, to, 1)
            .replacen(digest, &digest[..63], 1);
        assert_eq!(Plan::read(&text), Err(refusal), "{to} and 63 digits");
    }
}

#[test]
fn a_plan_holds_no_class_whose_buffer_one_allocation_of_the_target_cannot_take() {
    let on = |pointer_bits: u32, metadata: u64, body: u64| {
        Plan::classes(pointer_bits, &[64, body], &[48, metadata])
    };
    let refused = Err(
        "a class's metadata and body are more bytes than one allocation of the target takes"
            .to_owned(),
    );
    // One allocation of a target whose pointer has 32 bits takes up to 2^31 - 1 bytes, and a
    // class's buffer is the sum of its two sizes rounded up to a word of eight bytes.
    let top: u64 = 1 << 31;
    assert!(on(32, 8, top - 16).is_ok(), "a buffer of 2^31 - 8 bytes");
    assert_eq!(on(32, 8, top - 8), refused, "a sum of 2^31 bytes");
    assert_eq!(on(32, 4, top - 9), refused, "a sum that rounds up to 2^31");
    // A sum of 2^32 bytes, and one of 2^32 - 4 that rounds up to 2^32, are above that bound
    // too: a sum or a rounding computed in 32 bits wraps to 0 and takes each.
    assert_eq!(on(32, top, top), refused, "a sum of 2^32 bytes");
    assert_eq!(
        on(32, top - 4, top),
        refused,
        "a sum that rounds up to 2^32"
    );
    // A count of 0 reads as 1, a pointer whose one allocation takes no byte.
    assert_eq!(on(0, 0, 1), refused);
    // This build's target takes a plan's largest class where its pointer has 64 bits, and a
    // count above the build's own reads as the build's.
    #[cfg(target_pointer_width = "64")]
    {
        let digest = PLAN.trim_end().rsplit(' ').next().expect("a digest");
        let plan = Plan::new("case", &[64, 1 << 32], &[48, 1 << 32], 3, 2, 1, digest);
        assert_eq!(plan.map(|plan| plan.sizes(1)), Ok(Some((1 << 32, 1 << 32))));
        let both = Ok((vec![64, 1 << 32], vec![48, 1 << 32]));
        assert_eq!(on(u32::MAX, 1 << 32, 1 << 32), both);
    }
}

#[test]
fn the_tape_s_reader_holds_a_key_to_one_class_and_a_new_key_to_its_order() {
    let tape = tape_text();
    let read = Tape::read(&tape, plan()).expect("the writer's tape reads");
    let rows = (
        read.load().len(),
        read.steady().len(),
        read.saturation().len(),
    );
    assert_eq!(rows, (POPULATION as usize, STEADY, POPULATION as usize));
    let other_class = |key: u64, class: u64| (key < POPULATION).then_some((key, (class + 1) % 4));
    let two_classes = "a class other than the class of its key's fill";
    let out_of_order = "a new key that is not the next key above the load's";
    // `Tape::read` requires each GET to match its key's fill class, even after the first
    // `STEADY` open rows. Setting `restart_span_s` above `steady_s` adds such rows to the tape.
    let spare = WORKLOAD.replacen("\"restart_span_s\": 2", "\"restart_span_s\": 3", 1);
    let spare = Workload::read(spare.as_bytes()).expect("the workload reads");
    let digest = PLAN.trim_end().rsplit(' ').next().expect("a digest");
    let spare_plan = Plan::read(&PLAN.replacen(digest, spare.sha256(), 1)).expect("a plan");
    let longer = tape_of(&spare);
    let kept = Tape::read(&longer, spare_plan.clone()).expect("the longer tape reads");
    assert_eq!(kept.steady(), read.steady(), "the first open rows are kept");
    let seen = Cell::new(0);
    let behind = |key: u64, class: u64| {
        seen.set(seen.get() + 1);
        other_class(key, class).filter(|_| seen.get() > STEADY)
    };
    let later = edited(&longer, "open", behind);
    let refused = Tape::read(&later, spare_plan).expect_err("a later GET");
    let whole = format!("line {}: {two_classes}", first_changed(&longer, &later));
    assert_eq!(refused, whole, "a later GET");
    for (what, text, refusal) in [
        (
            "a steady GET",
            edited(&tape, "open", other_class),
            two_classes,
        ),
        (
            "a saturation GET",
            edited(&tape, "saturation", other_class),
            two_classes,
        ),
        (
            "a skipped new key",
            edited(&tape, "open", |key, class| {
                (key >= POPULATION).then_some((key + 1, class))
            }),
            out_of_order,
        ),
        (
            "a repeated new key",
            edited(&tape, "open", |key, class| {
                (key == POPULATION + 1).then_some((POPULATION, class))
            }),
            out_of_order,
        ),
    ] {
        let refused = Tape::read(&text, plan()).expect_err(what);
        let whole = format!("line {}: {refusal}", first_changed(&tape, &text));
        assert_eq!(refused, whole, "{what}");
    }
}

#[test]
fn the_tape_s_reader_refuses_sections_the_driver_s_loops_cannot_run() {
    let tape = tape_text();
    let refusal = |text: &str, plan: Plan| Tape::read(text, plan).expect_err("a refused tape");
    assert_eq!(
        refusal(tape.trim_end(), plan()),
        "the tape ends with no line feed"
    );
    let fewer = tape.replacen(
        "\"saturation\",\"rows\":12}",
        "\"saturation\",\"rows\":11}",
        1,
    );
    assert_ne!(fewer, tape);
    let whole = format!(
        "line {}: no opening of section saturation",
        first_changed(&tape, &fewer)
    );
    assert_eq!(
        refusal(&fewer, plan()),
        whole,
        "a saturation of another count than the load's"
    );
    let longer = PLAN.replacen("steady_s 2", "steady_s 4", 1);
    assert_eq!(
        refusal(&tape, Plan::read(&longer).expect("the plan reads")),
        "the open section is shorter than its rate times steady_s"
    );
    // A tape with no fill: every open row is a new key, and the saturation holds no row to GET.
    let header = tape.lines().next().expect("a header");
    let mut empty = format!("{header}\n{{\"section\":\"load\",\"rows\":0}}\n");
    empty.push_str("{\"section\":\"open\",\"rows\":60,\"rate\":30}\n");
    for key in 0..60_u64 {
        empty.push_str(&format!("[{},\"get\",{key},0,1]\n", key * 1_000_000 / 30));
    }
    empty.push_str("{\"section\":\"saturation\",\"rows\":0}\n");
    assert_eq!(refusal(&empty, plan()), "the load section holds no row");
}

#[test]
fn the_tape_s_reader_refuses_a_line_out_of_its_written_form_and_a_row_out_of_its_section_s_form() {
    let tape = tape_text();
    let header = tape.lines().next().expect("a header");
    let digest = header.split('"').rev().nth(1).expect("a digest");
    assert_eq!(digest.len(), 64, "{header}");
    // The key behind the new keys the open section names: the next new key of the tape.
    let key_of = |line: &str| {
        line.split(',')
            .nth(2)
            .and_then(|key| key.parse::<u64>().ok())
    };
    let rows = tape.lines().filter(|line| line.starts_with('['));
    let fresh = rows
        .filter_map(key_of)
        .filter(|key| *key >= POPULATION)
        .count() as u64;
    assert!(fresh > 0, "the open section names new keys");
    // The class of the first new key, as the open section's row of it names the class.
    let class_of = |line: &str| line.split(',').nth(3).and_then(|class| class.parse().ok());
    let opened = tape.lines().find(|line| key_of(line) == Some(POPULATION));
    let opened: u64 = opened.and_then(class_of).expect("the first new key's row");
    let written = |from: &str, to: &str| tape.replacen(from, to, 1);
    let row = "a row outside the form of its section";
    let no_row = "no row of a tape";
    let no_header = "no header of a tape of form 1";
    // Another digest of the header's form: the header's own with its first digit changed.
    let first = if digest.starts_with('0') { "1" } else { "0" };
    let another = format!("{first}{}", &digest[1..]);
    let named =
        format!("the header names the workload digest {another}, and the plan names {digest}");
    // And one with its last digit changed: the two digests are compared whole.
    let last = if digest.ends_with('0') { "1" } else { "0" };
    let ending = format!("{}{last}", &digest[..63]);
    let named_ending =
        format!("the header names the workload digest {ending}, and the plan names {digest}");
    // The header's digest is held ahead of the sections: a tape of another workload that also
    // holds a load row out of its section's form is refused for its digest.
    let both = written(digest, &another).replacen("[null,\"fill\",1,", "[0,\"fill\",1,", 1);
    let load = "{\"section\":\"load\",\"rows\":12}";
    for (what, text, refusal) in [
        (
            "another workload digest than the plan's",
            written(digest, &another),
            named.as_str(),
        ),
        (
            "another workload digest in its last digit alone",
            written(digest, &ending),
            named_ending.as_str(),
        ),
        (
            "another workload digest and a load row with a number as its offset",
            both,
            named.as_str(),
        ),
        (
            "a row with a value behind its fifth",
            written("[null,\"fill\",1,1,1]", "[null,\"fill\",1,1,1,1]"),
            no_row,
        ),
        (
            "a byte behind the header's close",
            written(&format!("{digest}\"}}\n"), &format!("{digest}\"}} \n")),
            no_header,
        ),
        (
            "a load row with a number as its offset",
            written("[null,\"fill\",1,", "[0,\"fill\",1,"),
            row,
        ),
        (
            "a kind with an upper-case letter",
            written("\"kind\":\"io2-served\"", "\"kind\":\"Io2\""),
            no_header,
        ),
        (
            "a kind of 33 bytes",
            written(
                "\"kind\":\"io2-served\"",
                &format!("\"kind\":\"{}\"", "k".repeat(33)),
            ),
            no_header,
        ),
        (
            "a digest with an upper-case digit",
            written(digest, &digest.to_uppercase()),
            no_header,
        ),
        (
            "a space behind a section's opening line",
            written(&format!("{load}\n"), &format!("{load} \n")),
            "no opening of section load",
        ),
        (
            "an open row at another offset than its place gives",
            written("[33333,\"get\",", "[33334,\"get\","),
            row,
        ),
        (
            "a GET in the load",
            written("[null,\"fill\",0,", "[null,\"get\",0,"),
            row,
        ),
        (
            "a fill in the open section",
            written("[0,\"get\",", "[0,\"fill\","),
            row,
        ),
        (
            "a load row of another key than its place",
            edited(&tape, "load", |key, class| (key == 0).then_some((1, class))),
            row,
        ),
        (
            "a saturation GET of a key the open section alone names",
            edited(&tape, "saturation", |_, _| Some((POPULATION, opened))),
            row,
        ),
        (
            "a saturation GET of the next new key",
            edited(&tape, "saturation", |_, class| {
                Some((POPULATION + fresh, class))
            }),
            row,
        ),
        (
            "a line behind the last section",
            format!("{tape}[null,\"get\",0,2,1]\n"),
            "a line behind the last section",
        ),
        (
            "a key with a zero ahead of it",
            written("[null,\"fill\",1,", "[null,\"fill\",01,"),
            no_row,
        ),
        (
            "a row whose last value is not 1",
            written("[null,\"fill\",1,1,1]", "[null,\"fill\",1,1,2]"),
            no_row,
        ),
        (
            "a seed with a zero ahead of it",
            written("\"seed\":1,", "\"seed\":01,"),
            no_header,
        ),
        (
            "a digest one digit short",
            written(digest, &digest[..63]),
            no_header,
        ),
        (
            "an open section of the rate 0",
            written("\"rows\":60,\"rate\":30}", "\"rows\":60,\"rate\":0}"),
            "no opening of section open",
        ),
    ] {
        assert_ne!(text, tape, "{what} stands in the tape");
        let refused = Tape::read(&text, plan()).expect_err(what);
        let whole = format!("line {}: {refusal}", first_changed(&tape, &text));
        assert_eq!(refused, whole, "{what}");
    }
    // A kind of 32 bytes, the most a header names, is read as the header names it.
    let widest = format!("\"kind\":\"{}\"", "k".repeat(32));
    let widest = written("\"kind\":\"io2-served\"", &widest);
    assert_ne!(widest, tape, "a kind of 32 bytes stands in the tape");
    let read = Tape::read(&widest, plan()).expect("a kind of 32 bytes");
    assert_eq!(
        read.kind(),
        "k".repeat(32),
        "the kind the tape was read with"
    );
}
