use super::cell::inputs::Workload;
use super::cell::ops::Op;
use super::cell::phases::End;
use super::cell::tools::sha256_of;
use super::input::{Composed, MEMBER, Member, split};
use super::measure::tenured_to;
use super::tape::Taped;
use crate::storage::layout::ObjectGeometry;

pub(super) const WORKLOAD: &str = include_str!("fixtures/workload.json");
pub(super) const TAPE: &str = include_str!("fixtures/tape.jsonl");
const PLAIN: &str = include_str!("../../fixtures/workload.json");

const MEMBER_TEXT: &str = ",
  \"composition\": {
    \"retired_units\": 150,
    \"invalidate_share\": 0.25,
    \"replace_share\": 0.3,
    \"attach_budget_bytes\": 268435456
  }";

fn with_member(member: &str) -> String {
    assert!(WORKLOAD.contains(MEMBER_TEXT));
    WORKLOAD.replace(MEMBER_TEXT, member)
}

fn refusal(text: &str) -> String {
    match split(text.as_bytes()) {
        Ok(_) => panic!("split takes {text}"),
        Err(refused) => refused,
    }
}

#[test]
fn the_split_cuts_the_member_s_text_and_leaves_a_workload_file_the_cell_reads() {
    let read = split(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(read.plain, WORKLOAD.replace(MEMBER_TEXT, ""));
    assert_eq!(
        read.member,
        Member {
            retired_units: 150,
            invalidate_share: (25, 100),
            replace_share: (3, 10),
            attach_budget: 1 << 28,
            spare_slots: 0,
        }
    );
    assert!(Workload::parse(read.plain.as_bytes()).is_ok());
    let whole = Workload::parse(WORKLOAD.as_bytes()).unwrap_err();
    assert_eq!(whole, "composition: the key is unknown");
    let (head, tail) = WORKLOAD.split_once(MEMBER_TEXT).unwrap();
    let member = "\"composition\" :\t{\"retired_units\":150,\"invalidate_share\":0.25,\"replace_share\":0.3,\"attach_budget_bytes\":268435456}";
    let spaced = format!("{head} , {member}\r\n{tail}");
    let read = split(spaced.as_bytes()).unwrap();
    assert_eq!(read.plain, format!("{head} \r\n{tail}"));
}

#[test]
fn the_split_refuses_a_file_without_the_member_a_member_at_another_place_and_a_second_one() {
    assert_eq!(refusal(PLAIN), "composition: the key is missing");
    assert_eq!(refusal("[]"), "is not an object");
    let member = MEMBER_TEXT.strip_prefix(',').unwrap();
    let first = with_member("").replacen("\n  \"kind\"", &format!("{member},\n  \"kind\""), 1);
    assert_eq!(
        refusal(&first),
        "composition: the member is not the file's last"
    );
    let twice = with_member(&format!("{MEMBER_TEXT}{MEMBER_TEXT}"));
    assert!(refusal(&twice).contains("repeats"), "{}", refusal(&twice));
    let escaped = WORKLOAD.replace("\"composition\"", "\"compositio\\u006e\"");
    assert_eq!(
        refusal(&escaped),
        "composition: its text is not a plain last member"
    );
    assert!(refusal(&format!("{WORKLOAD}x")).starts_with("byte "));
}

#[test]
fn the_split_holds_the_member_to_its_four_keys_and_their_ranges() {
    let member = |retired: &str, invalidate: &str, replace: &str, budget: &str| {
        with_member(&format!(
            ",\n  \"{MEMBER}\": {{\"retired_units\": {retired}, \"invalidate_share\": {invalidate}, \"replace_share\": {replace}, \"attach_budget_bytes\": {budget}}}"
        ))
    };
    assert!(split(member("1", "0", "0", "268435456").as_bytes()).is_ok());
    assert!(split(member("4294967295", "0.5", "0.5", "4294967296").as_bytes()).is_ok());
    let cases = [
        (
            member("0", "0", "0", "268435456"),
            "composition.retired_units: is not an integer from 1 to 4294967295",
        ),
        (
            member("4294967296", "0", "0", "268435456"),
            "composition.retired_units: is not an integer from 1 to 4294967295",
        ),
        (
            member("1", "1", "0", "268435456"),
            "composition.invalidate_share: is not a decimal from 0 to below 1 in 0 to 9 digits",
        ),
        (
            member("1", "0", "0.1234567891", "268435456"),
            "composition.replace_share: is not a decimal from 0 to below 1 in 0 to 9 digits",
        ),
        (
            member("1", "0.5", "0.51", "268435456"),
            "composition.replace_share: sums with invalidate_share to more than 1",
        ),
        (
            member("1", "0", "0", "134217728"),
            "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296",
        ),
        (
            member("1", "0", "0", "268435457"),
            "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296",
        ),
        (
            member("1", "0", "0", "8589934592"),
            "composition.attach_budget_bytes: is not a power of two from 268435456 to 4294967296",
        ),
    ];
    for (text, refused) in cases {
        assert_eq!(refusal(&text), refused);
    }
    let fifth = with_member(&MEMBER_TEXT.replace(
        "\"retired_units\": 150,",
        "\"retired_units\": 150, \"more\": 1,",
    ));
    assert_eq!(refusal(&fifth), "composition.more: the key is unknown");
    let three = with_member(&MEMBER_TEXT.replace("\"retired_units\": 150,", ""));
    assert_eq!(
        refusal(&three),
        "composition.retired_units: the key is missing"
    );
}

#[test]
fn a_composed_file_names_its_own_digest_and_its_tape_s_new_keys_size_the_plan() {
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    assert_eq!(
        composed.sha256,
        "43f2316945b2f17f20273716113f2d5958a7134c95c52e551d77cc7ef42ff1a5"
    );
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    assert_eq!(tape.header().workload_sha256, composed.sha256);
    let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
    let sized = composed.sized(&plan, &tape).unwrap();
    assert_eq!((plan.shape.keys, sized.shape.keys), (8, 11));
    let tenured = |end: End, tape: &Taped| {
        let sized = tenured_to(&composed, &plan, tape, end);
        sized.map(|plan| plan.shape.keys)
    };
    assert_eq!(
        [End::Refill, End::Saturation].map(|end| tenured(end, &tape)),
        [Ok(11), Ok(10)],
        "the get of the third new key is open row 16, which the restart alone replays"
    );
    let late = TAPE.replacen(
        "[2833333,\"replace\",1,1,19]",
        "[2833333,\"replace\",1,1,20]",
        1,
    );
    assert_ne!(late, TAPE, "the last open row is a replace");
    let late = Taped::read(&late, Some(composed.workload.tape_rows())).unwrap();
    let refused = "the tape: open row 17 holds a replace at version 20, and the tape's writer gives that row's replace version 19";
    assert_eq!(
        tenured(End::Saturation, &late),
        Err(refused.to_owned()),
        "a run that ends behind its saturation holds the rows behind steady's to the tape's writer as well"
    );
    let moved = |from: &str, to: &str| {
        let text = TAPE.replacen(from, to, 1);
        assert_ne!(text, TAPE, "{from}");
        let tape = Taped::read(&text, None).unwrap();
        composed.sized(&plan, &tape).unwrap_err()
    };
    let unfilled = |at: usize, key: u64, class: usize| {
        format!(
            "the tape: open row {at} reads key {key} in class {class}, which is neither a filled key in its class nor a get of the next new key under a miss share in a class with a weight"
        )
    };
    let invalidated = moved(
        "[166666,\"invalidate\",5,1,1]",
        "[166666,\"invalidate\",8,0,1]",
    );
    assert_eq!(invalidated, unfilled(1, 8, 0), "the word's own row");
    let replaced = moved("[0,\"replace\",0,0,2]", "[0,\"replace\",0,1,2]");
    assert_eq!(replaced, unfilled(0, 0, 1));
    let skipped = moved("[333333,\"get\",8,0,1]", "[333333,\"get\",9,0,1]");
    assert_eq!(skipped, unfilled(2, 9, 0));
    assert!(moved("[null,\"get\",5,1,1]", "[null,\"get\",5,0,1]").contains("saturation row 0"));
}

#[test]
fn the_population_is_held_to_the_weighted_mean_charge_of_its_classes() {
    let composed = |population: u64| {
        let text = WORKLOAD.replace(
            "\"population_objects\": 8",
            &format!("\"population_objects\": {population}"),
        );
        Composed::parse(text.as_bytes()).unwrap()
    };
    let fits = |population: u64| {
        let composed = composed(population);
        let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
        let (_, config, _) = plan.shape.plan(false).unwrap();
        let offered = config.geometry().payload_units() - config.volume().reserve_units;
        let units = |bytes: u64| {
            ObjectGeometry::new(bytes, &config.record())
                .unwrap()
                .total_units()
        };
        let (small, large) = (units(4096 + 64), units(200_000 + 256));
        let fits =
            u128::from(population) * u128::from(small + 3 * large) <= u128::from(offered) * 4;
        (fits, composed.held(&plan), population * small <= offered)
    };
    let (mean, held, least) = fits(6_000);
    assert!(mean && least);
    assert_eq!(held, Ok(()));
    let (mean, held, least) = fits(8_000);
    assert!(!mean && least, "the smallest class alone would fit");
    let refused = held.unwrap_err();
    assert!(
        refused.starts_with(
            "KESTRIKE_CELL_WORKLOAD: sizes.population_objects: its 8000 objects charge "
        ),
        "{refused}"
    );
}

#[test]
fn the_tape_reads_both_words_in_the_open_section_alone_and_in_their_written_form() {
    let tape = Taped::read(TAPE, None).unwrap();
    let words: Vec<(Op, u64, u64)> = (tape.open().iter())
        .map(|row| (row.request.op, row.request.key, row.request.version))
        .collect();
    assert_eq!(words[0], (Op::Fill, 0, 2));
    assert_eq!(words[1], (Op::Invalidate, 5, 1));
    assert_eq!(words[2], (Op::Get, 8, 1));
    assert_eq!(words[17], (Op::Fill, 1, 19));
    assert_eq!(words.iter().filter(|(op, ..)| *op == Op::Fill).count(), 5);
    assert_eq!(
        words
            .iter()
            .filter(|(op, ..)| *op == Op::Invalidate)
            .count(),
        3
    );
    assert!(tape.got(2) && !tape.got(0) && !tape.got(1));
    assert_eq!(tape.open()[1].offset_us, Some(166_666));
    let refused = |from: &str, to: &str| {
        let text = TAPE.replacen(from, to, 1);
        assert_ne!(text, TAPE, "{from}");
        Taped::read(&text, None).unwrap_err()
    };
    for (from, to) in [
        ("[null,\"fill\",1,1,1]", "[null,\"invalidate\",1,1,1]"),
        ("[null,\"get\",5,1,1]", "[null,\"replace\",5,1,2]"),
        ("[0,\"replace\",0,0,2]", "[0,\"replace\",0,0,1]"),
        (
            "[166666,\"invalidate\",5,1,1]",
            "[166666,\"invalidate\",5,1,2]",
        ),
        (
            "[166666,\"invalidate\",5,1,1]",
            "[166666, \"invalidate\",5,1,1]",
        ),
        (
            "[166666,\"invalidate\",5,1,1]",
            "[166667,\"invalidate\",5,1,1]",
        ),
        ("[166666,\"invalidate\",5,1,1]", "[166666,\"remove\",5,1,1]"),
    ] {
        assert!(
            refused(from, to).ends_with(": a row"),
            "{to}: {}",
            refused(from, to)
        );
    }
    let counted = Taped::read(TAPE, Some([8, 17, 8])).unwrap_err();
    assert!(
        counted.contains("section open declares 18 rows"),
        "{counted}"
    );
}

#[test]
fn a_share_of_zero_admits_no_row_of_its_word_and_the_least_share_admits_the_tape() {
    let sized = |invalidate: &str, replace: &str| {
        let member = MEMBER_TEXT
            .replace("0.25", invalidate)
            .replace("0.3", replace);
        assert_ne!(member, MEMBER_TEXT);
        let composed = Composed::parse(with_member(&member).as_bytes()).unwrap();
        let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
        let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
        composed.sized(&plan, &tape).map(|plan| plan.shape.keys)
    };
    let refused = |at: usize| {
        Err(format!(
            "the tape: open row {at} holds an invalidate or a replace, and the member's share of that word is 0"
        ))
    };
    let taken = sized("0.250", "0.30");
    assert!(taken.is_ok(), "{taken:?}");
    assert_eq!(sized("0.000000001", "0.000000001"), taken);
    for zero in ["0", "0.0", "0.000000000"] {
        assert_eq!(sized(zero, "0.30"), refused(1), "the first invalidate");
        assert_eq!(sized("0.250", zero), refused(0), "the first replace");
    }
    assert_eq!(sized("0", "0"), refused(0));
    let none = Member {
        invalidate_share: (0, 1),
        replace_share: (0, 1),
        ..Composed::parse(WORKLOAD.as_bytes()).unwrap().member
    };
    assert!(
        none.admits(Op::Get, true)
            && !none.admits(Op::Invalidate, true)
            && !none.admits(Op::Fill, true)
    );
}

#[test]
fn a_get_of_a_loaded_key_is_refused_where_the_two_shares_sum_to_1() {
    let sized = |invalidate: &str, replace: &str| {
        let member = MEMBER_TEXT
            .replace("0.25", invalidate)
            .replace("0.3,", &format!("{replace},"));
        assert_ne!(member, MEMBER_TEXT);
        let composed = Composed::parse(with_member(&member).as_bytes()).unwrap();
        let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
        let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
        composed.sized(&plan, &tape).map(|plan| plan.shape.keys)
    };
    let refused = Err(
        "the tape: open row 3 gets a loaded key, and the member's two shares sum to 1, at which the tape's writer words each such row as an invalidate or a replace"
            .to_owned(),
    );
    assert_eq!(
        sized("0.5", "0.5"),
        refused,
        "row 2 gets the new key 8, and row 3 is the first get of a loaded key"
    );
    assert_eq!(sized("0.7", "0.30"), refused);
    assert_eq!(sized("0.999999999", "0.000000001"), refused);
    assert_eq!(
        sized("0.999999998", "0.000000001"),
        Ok(11),
        "one part in 10^9 below 1"
    );
    let whole = Member {
        invalidate_share: (1, 4),
        replace_share: (75, 100),
        ..Composed::parse(WORKLOAD.as_bytes()).unwrap().member
    };
    assert!(!whole.admits(Op::Get, true), "a get of a loaded key");
    assert!(whole.admits(Op::Get, false), "a get of a new key");
    assert!(whole.admits(Op::Invalidate, true) && whole.admits(Op::Fill, true));
}

#[test]
fn the_tape_s_invalidate_and_replace_rows_are_held_to_the_rows_the_composed_file_s_limit_holds() {
    use super::file::{FILE_LIMIT, rows_within};
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let tape = Taped::read(TAPE, Some(composed.workload.tape_rows())).unwrap();
    let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
    let (seal, lines, row) = (171, 6 * 65536, 133);
    assert_eq!(FILE_LIMIT, 1_073_741_824, "1 GiB");
    let held = ((1_073_741_824 - seal - lines) / row) as u64;
    assert_eq!((rows_within(FILE_LIMIT), held), (8_070_289, 8_070_289));
    assert_eq!(rows_within(seal + lines + row - 1), 0);
    let fifteen = seal + lines + 15 * row;
    let taken = composed.sized_within(&plan, &tape, fifteen);
    assert_eq!(
        taken.map(|plan| plan.shape.keys),
        Ok(11),
        "the golden run's file holds 7 rows in steady and 8 in the restart"
    );
    let refused = composed.sized_within(&plan, &tape, fifteen - 1);
    let over = "the tape: steady and the restart's span hold 15 invalidate and replace rows, which at 133 bytes a row pass the 395381 bytes of cell-composed";
    assert_eq!(refused.map(|plan| plan.shape.keys), Err(over.to_owned()));
    assert_eq!(
        composed.sized(&plan, &tape).map(|plan| plan.shape.keys),
        Ok(11)
    );
    let seven = seal + lines + 7 * row;
    let short = |limit: usize| {
        let sized = composed.sized_over(&plan, &tape, (limit, false));
        sized.map(|plan| plan.shape.keys)
    };
    assert_eq!(
        short(seven),
        Ok(10),
        "a run with no restart writes steady's 7 rows alone, and its plan holds the new keys 8 and 9 of steady's 12 rows: the get of key 10 is open row 16, which the restart alone replays"
    );
    let over_steady = "the tape: steady holds 7 invalidate and replace rows, which at 133 bytes a row pass the 394317 bytes of cell-composed";
    assert_eq!(short(seven - 1), Err(over_steady.to_owned()));
    let behind = TAPE.replacen(
        "[2000000,\"get\",7,1,1]",
        "[2000000,\"invalidate\",7,1,1]",
        1,
    );
    assert_ne!(behind, TAPE, "open row 12 is an invalidate");
    let tape = Taped::read(&behind, Some(composed.workload.tape_rows())).unwrap();
    let sixteen = fifteen + row;
    let over = over
        .replace("hold 15", "hold 16")
        .replace("395381", "395514");
    let taken = composed.sized_within(&plan, &tape, sixteen);
    assert_eq!(
        taken.map(|plan| plan.shape.keys),
        Ok(11),
        "steady's 12 rows end ahead of row 12 and hold 7 such rows, and the restart's span holds all 9"
    );
    let refused = composed.sized_within(&plan, &tape, sixteen - 1);
    assert_eq!(refused.map(|plan| plan.shape.keys), Err(over.clone()));

    let longer_steady = WORKLOAD
        .replacen("\"steady_s\": 2", "\"steady_s\": 3", 1)
        .replacen("\"restart_span_s\": 3", "\"restart_span_s\": 2", 1);
    let composed = Composed::parse(longer_steady.as_bytes()).unwrap();
    let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
    assert_eq!((plan.steady_s, plan.restart_span_s), (3, 2));
    assert_eq!(composed.workload.tape_rows(), [8, 18, 8]);
    let taken = composed.sized_within(&plan, &tape, sixteen);
    assert_eq!(
        taken.map(|plan| plan.shape.keys),
        Ok(11),
        "steady replays each of the tape's 9 such rows, and the restart's span of 12 rows ends ahead of row 12 and holds 7 of them"
    );
    let refused = composed.sized_within(&plan, &tape, sixteen - 1);
    assert_eq!(refused.map(|plan| plan.shape.keys), Err(over));
    let short = composed.sized_over(&plan, &tape, (sixteen, false));
    assert_eq!(
        short.map(|plan| plan.shape.keys),
        Ok(11),
        "a run with no restart whose steady replays all 18 open rows holds each of the tape's 3 new keys"
    );
}

#[test]
fn a_replace_row_carries_the_version_the_tape_s_writer_gives_its_open_row() {
    let composed = Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let sized = |tape: &str| {
        let tape = Taped::read(tape, Some(composed.workload.tape_rows())).unwrap();
        let plan = composed.workload.plan("run", 1 << 30, u64::MAX);
        composed.sized(&plan, &tape).map(|plan| plan.shape.keys)
    };
    assert!(sized(TAPE).is_ok());
    for (version, at) in [(5, 4), (7, 4), (2, 4)] {
        let other = TAPE.replace(
            "[666666,\"replace\",2,0,6]",
            &format!("[666666,\"replace\",2,0,{version}]"),
        );
        assert_ne!(other, TAPE);
        let refused = format!(
            "the tape: open row {at} holds a replace at version {version}, and the tape's writer gives that row's replace version 6"
        );
        assert_eq!(sized(&other), Err(refused));
    }
}

fn long_tape(rows: u64, unread: Option<u64>) -> String {
    let mut text = format!("{}\n", TAPE.lines().next().unwrap());
    text.push_str("{\"section\":\"load\",\"rows\":4}\n");
    for key in 0..4 {
        text.push_str(&format!("[null,\"fill\",{key},0,1]\n"));
    }
    text.push_str(&format!(
        "{{\"section\":\"open\",\"rows\":{rows},\"rate\":1000}}\n"
    ));
    for at in 0..rows {
        let (offset, key) = (at * 1000, at % 4);
        let row = match (Some(at) == unread, at % 3) {
            (true, _) => format!("[{offset},\"remove\",{key},0,1]\n"),
            (false, 0) => format!("[{offset},\"invalidate\",{key},0,1]\n"),
            (false, 1) => format!("[{offset},\"replace\",{key},0,{}]\n", at + 2),
            (false, _) => format!("[{offset},\"get\",{key},0,1]\n"),
        };
        text.push_str(&row);
    }
    text.push_str("{\"section\":\"saturation\",\"rows\":4}\n");
    for key in 0..4 {
        text.push_str(&format!("[null,\"get\",{key},0,1]\n"));
    }
    text
}

#[test]
fn the_tape_is_read_in_blocks_under_the_clock_and_a_late_reading_stands_ahead_of_a_later_row_s_refusal()
 {
    let rows = 12_000;
    let whole = long_tape(rows, None);
    assert!(
        whole.len() > 4 << 16,
        "the text spans more than four blocks"
    );
    let tape = Taped::timed(&whole, Some([4, rows, 4]), None).unwrap();
    let count = |op: Op| {
        tape.open()
            .iter()
            .filter(|row| row.request.op == op)
            .count()
    };
    assert_eq!(
        [count(Op::Invalidate), count(Op::Fill), count(Op::Get)],
        [4000, 4000, 4000]
    );
    assert_eq!(tape.open()[4].request.version, 6);

    let unread = long_tape(rows, Some(rows - 10));
    let refused = Taped::timed(&unread, Some([4, rows, 4]), None).unwrap_err();
    assert_eq!(refused, format!("line {}: a row", 8 + rows - 10));
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        Some(if readings < 3 { 99 } else { 100 })
    };
    let late = Taped::timed(&unread, Some([4, rows, 4]), Some((&mut clock, 100))).unwrap_err();
    assert_eq!(late, "cell-tape: its parse reached the limit");
    assert_eq!(
        readings, 3,
        "two blocks are read, and none behind the late reading"
    );
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        (readings < 2).then_some(0)
    };
    let late = Taped::timed(&whole, Some([4, rows, 4]), Some((&mut clock, 100))).unwrap_err();
    assert_eq!(late, "cell-tape: its parse reached the limit");
    assert_eq!(
        readings, 2,
        "a failed reading ends the read as a late one does"
    );

    let mut timely = || Some(0);
    let within = Taped::timed(&whole, Some([4, rows, 4]), Some((&mut timely, 100)));
    assert_eq!(within.as_ref(), Ok(&tape));

    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        Some(if readings < 5 { 99 } else { 100 })
    };
    let late = Taped::timed(&whole, Some([4, rows, 4]), Some((&mut clock, 100))).unwrap_err();
    assert_eq!(late, "cell-tape: its parse reached the limit");
    assert_eq!(
        readings, 5,
        "four blocks are read, and none behind the late reading"
    );

    let blocks = whole.len().div_ceil(1 << 16);
    let mut readings = 0;
    let mut counting = || {
        readings += 1;
        Some(0)
    };
    let counted = Taped::timed(&whole, Some([4, rows, 4]), Some((&mut counting, 100)));
    assert_eq!(counted.as_ref(), Ok(&tape));
    assert_eq!(
        readings,
        blocks + 2,
        "one reading ahead of each block, one ahead of the read that finds the text's end, and one behind the rows of the open section"
    );
    let last = readings;
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        Some(if readings < last { 99 } else { 100 })
    };
    let late = Taped::timed(&whole, Some([4, rows, 4]), Some((&mut clock, 100))).unwrap_err();
    assert_eq!(
        late, "cell-tape: its parse reached the limit",
        "the reading behind the rows of the open section"
    );
}

#[test]
fn a_row_of_4096_bytes_is_read_as_a_row_and_one_byte_more_is_refused_for_its_length() {
    let long = |bytes: usize| {
        let row = "[166666,\"invalidate\",5,1,1]";
        let padded = format!(
            "[166666,\"invalidate\",5,1,{}]",
            "1".repeat(bytes - row.len() + 1)
        );
        assert_eq!(padded.len(), bytes);
        let text = TAPE.replacen(row, &padded, 1);
        assert_ne!(text, TAPE);
        Taped::read(&text, None).unwrap_err()
    };
    assert_eq!(long(4096), "line 13: a row");
    assert_eq!(long(4097), "the tape: line 13 holds more than 4096 bytes");
}

#[test]
fn the_split_takes_and_refuses_each_file_of_the_members_fixtures_as_their_list_states() {
    let members = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/members");
    let read = |name: &str| {
        std::fs::read(members.join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    };
    let list = String::from_utf8(read("expected.txt")).unwrap();
    let mut listed = Vec::new();
    for line in list.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        let lettered = |name: &str| {
            name.bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        };
        assert!(
            words[0].strip_suffix(".json").is_some_and(lettered),
            "{line}"
        );
        listed.push(words[0].to_owned());
        let split = split(&read(words[0]));
        match words[1..] {
            ["refused"] => assert!(split.is_err(), "{line}"),
            ["taken", digest, retired, invalidate, replace, budget] => {
                let split = split.unwrap_or_else(|refused| panic!("{line}: {refused}"));
                assert_eq!(sha256_of(split.plain.as_bytes()), digest, "{line}");
                let share = |share: (u64, u64)| format!("{}/{}", share.0, share.1);
                let member = split.member;
                let stated = [
                    member.retired_units.to_string(),
                    share(member.invalidate_share),
                    share(member.replace_share),
                    member.attach_budget.to_string(),
                ];
                assert_eq!(stated, [retired, invalidate, replace, budget], "{line}");
            }
            _ => panic!("{line}"),
        }
    }
    let mut files: Vec<String> = (std::fs::read_dir(&members).unwrap())
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".json"))
        .collect();
    files.sort();
    assert_eq!(listed, files, "the list names each file once, in order");
    assert!(listed.len() >= 16);
}

#[test]
fn the_input_check_holds_the_dry_charge_with_the_invalidation_history_inside_the_budget() {
    use super::cell::shape::{Arena, charged};
    let parsed = || Composed::parse(WORKLOAD.as_bytes()).unwrap();
    let plan = parsed().workload.plan("run", 1 << 30, u64::MAX);
    assert_eq!(plan.population, 8);
    let dry = charged(&plan.shape, Arena::Cell).unwrap();
    let history = 2 * (8 + 8 * 48) + 65_535 * 9;
    assert_eq!(super::input::history(8), Some(history));
    let with = |attach_budget: usize| {
        let mut composed = parsed();
        composed.member.attach_budget = attach_budget;
        (composed.member.room(8), composed.held(&plan))
    };
    assert_eq!(with(dry + history), (Some(dry), Ok(())));
    let (room, held) = with(dry + history - 1);
    assert_eq!(room, Some(dry - 1));
    let refused = held.unwrap_err();
    assert!(refused.ends_with(": Envelope"), "{refused}");
    let short = "KESTRIKE_CELL_WORKLOAD: composition.attach_budget_bytes: the invalidation history of 8 keys, a coverage table of 590599 bytes, exceeds the budget of 590598 bytes";
    assert_eq!(with(history - 1), (None, Err(short.to_owned())));
    assert_eq!(parsed().member.room(u64::MAX), None);
    assert_eq!(parsed().member.room(1 << 61), None, "8 << 61 wraps to 0");
    assert_eq!(parsed().member.room(1 << 58), None, "392 << 56 wraps to 0");
}

#[test]
fn the_history_of_a_count_of_keys_is_a_power_of_two_of_groups_of_eight_slots_and_the_pages_of_a_shard()
 {
    use super::input::history;
    let paged = 65_535 * 9;
    let by_hand = [
        (0, 2),
        (1, 2),
        (13, 2),
        (14, 4),
        (15, 4),
        (27, 4),
        (28, 8),
        (3_443, 512),
        (978_469, 262_144),
    ];
    for (keys, groups) in by_hand {
        assert_eq!(history(keys), Some(groups * 392 + paged), "{keys}");
    }
    assert_eq!(history(1 << 58), None, "392 << 56 passes 64 bits");
    assert_eq!(history(u64::MAX), None);
}
