use super::spells;

fn listed(runs: &[(usize, &str)]) -> String {
    let seconds: Vec<&str> = (runs.iter())
        .flat_map(|&(count, second)| std::iter::repeat_n(second, count))
        .collect();
    format!("[{}]", seconds.join(","))
}

fn record(phases: &[(&str, String)]) -> String {
    let phased: Vec<String> = (phases.iter())
        .map(|(phase, seconds)| format!("\"{phase}\":{seconds}"))
        .collect();
    format!(
        "{{\"form\":1,\"full\":{{\"drive\":{{\"serial\":\"vol0simulated\",\"namespace\":\"1\"}}}},\"drive_seconds\":{{{}}}}}",
        phased.join(",")
    )
}

fn read(phases: &[(&str, String)]) -> Result<String, String> {
    spells(record(phases).as_bytes())
}

fn second_line(at: usize, second: &str, word: &str) -> String {
    let members: Vec<&str> = second.trim_matches(['[', ']']).split(',').collect();
    format!(
        "SECOND phase=load second={at} written_bytes={} writes_out_least={} write_at_drive_us={} poll_gaps_us={} {word}\n",
        members[3], members[0], members[1], members[2]
    )
}

const NORMAL: &str = "[8,9984,0,3276800]";

#[test]
fn a_drive_at_twice_the_time_for_five_seconds_is_one_spell_and_shown() {
    let slow = "[8,19968,0,1638400]";
    let load = listed(&[
        (1, "[8,9984,0,3244032]"),
        (7, NORMAL),
        (5, slow),
        (7, NORMAL),
    ]);
    let expected = "SPELLS 1\n\
        SPELL serial=\"vol0simulated\" phase=load first=8 last=12 slow_seconds=5 median_second_bytes=3276800 median_write_us=9984 shown\n\
        SECOND phase=load second=8 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=9 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=10 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=11 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=12 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n";
    assert_eq!(read(&[("load", load)]), Ok(expected.to_owned()));
}

#[test]
fn the_same_bytes_under_one_write_out_are_a_spell_and_unshown() {
    let (normal, slow) = ("[1,4992,0,3276800]", "[1,9984,0,1638400]");
    let load = listed(&[
        (1, "[1,4992,0,3260416]"),
        (7, normal),
        (5, slow),
        (7, normal),
    ]);
    let mut expected = "SPELLS 1\nSPELL serial=\"vol0simulated\" phase=load first=8 last=12 slow_seconds=5 median_second_bytes=3276800 median_write_us=4992 unshown\n".to_owned();
    for at in 8..=12 {
        expected += &second_line(at, slow, "unshown writes_out_least");
    }
    assert_eq!(read(&[("load", load)]), Ok(expected));
}

#[test]
fn a_loop_held_up_for_a_fifth_of_each_second_is_a_spell_and_unshown() {
    let slow = "[8,19968,200000,1343488]";
    let load = listed(&[
        (1, "[8,9984,0,3244032]"),
        (7, NORMAL),
        (5, slow),
        (7, NORMAL),
    ]);
    let mut expected = "SPELLS 1\nSPELL serial=\"vol0simulated\" phase=load first=8 last=12 slow_seconds=5 median_second_bytes=3276800 median_write_us=9984 unshown\n".to_owned();
    for at in 8..=12 {
        expected += &second_line(at, slow, "unshown poll_gaps_us");
    }
    assert_eq!(read(&[("load", load)]), Ok(expected));
}

#[test]
fn two_slow_seconds_are_no_spell() {
    let load = listed(&[(8, NORMAL), (2, "[8,19968,0,1638400]"), (10, NORMAL)]);
    assert_eq!(read(&[("load", load)]), Ok("SPELLS 0\n".to_owned()));
}

#[test]
fn two_stretches_of_two_seconds_are_one_spell_up_to_thirty_seconds_apart() {
    let slow = "[8,19968,0,1638400]";
    let apart = |between: usize| {
        let runs = [
            (5, NORMAL),
            (2, slow),
            (between, NORMAL),
            (2, slow),
            (40, NORMAL),
        ];
        read(&[("load", listed(&runs))])
    };
    let one = |last: usize| {
        let mut expected = format!(
            "SPELLS 1\nSPELL serial=\"vol0simulated\" phase=load first=5 last={last} slow_seconds=4 median_second_bytes=3276800 median_write_us=9984 shown\n"
        );
        for at in [5, 6, last - 1, last] {
            expected += &second_line(at, slow, "shown");
        }
        expected
    };
    assert_eq!(apart(20), Ok(one(28)));
    assert_eq!(apart(30), Ok(one(38)));
    assert_eq!(apart(31), Ok("SPELLS 0\n".to_owned()));
}

#[test]
fn a_second_is_slow_under_four_fifths_of_the_median_second() {
    let spell = |bytes: u64| {
        let slow = format!("[8,3000,0,{bytes}]");
        let runs = [
            (5, "[8,1000,0,1000]"),
            (3, slow.as_str()),
            (5, "[8,1000,0,1000]"),
        ];
        read(&[("load", listed(&runs))]).map(|text| text.lines().next().map(str::to_owned))
    };
    assert_eq!(spell(800), Ok(Some("SPELLS 0".to_owned())));
    assert_eq!(spell(799), Ok(Some("SPELLS 1".to_owned())));
}

#[test]
fn each_member_shows_at_its_bound_and_fails_one_short_of_it() {
    let last_word = |slow: &str| {
        let runs = [(7, "[8,10000,0,1000]"), (3, slow), (7, "[8,10000,0,1000]")];
        let text = read(&[("steady", listed(&runs))]).unwrap();
        let spell = text.lines().nth(1).unwrap().to_owned();
        let second = text.lines().nth(2).unwrap().to_owned();
        let said = second.split_once(" poll_gaps_us=").unwrap().1;
        (
            spell.rsplit(' ').next().unwrap().to_owned(),
            said.split_once(' ').unwrap().1.to_owned(),
        )
    };
    let both = |spell: &str, second: &str| (spell.to_owned(), second.to_owned());
    assert_eq!(last_word("[4,15000,99999,500]"), both("shown", "shown"));
    assert_eq!(
        last_word("[3,15000,99999,500]"),
        both("unshown", "unshown writes_out_least")
    );
    assert_eq!(
        last_word("[4,14999,99999,500]"),
        both("unshown", "unshown write_at_drive_us")
    );
    assert_eq!(
        last_word("[4,15000,100000,500]"),
        both("unshown", "unshown poll_gaps_us")
    );
    assert_eq!(
        last_word("[null,null,null,500]"),
        both(
            "unshown",
            "unshown writes_out_least write_at_drive_us poll_gaps_us"
        )
    );
}

#[test]
fn a_spell_with_one_second_unshown_is_unshown() {
    let runs = [
        (7, "[8,10000,0,1000]"),
        (2, "[8,20000,0,500]"),
        (1, "[8,20000,150000,500]"),
        (7, "[8,10000,0,1000]"),
    ];
    let expected = "SPELLS 1\n\
        SPELL serial=\"vol0simulated\" phase=refill first=7 last=9 slow_seconds=3 median_second_bytes=1000 median_write_us=10000 unshown\n\
        SECOND phase=refill second=7 written_bytes=500 writes_out_least=8 write_at_drive_us=20000 poll_gaps_us=0 shown\n\
        SECOND phase=refill second=8 written_bytes=500 writes_out_least=8 write_at_drive_us=20000 poll_gaps_us=0 shown\n\
        SECOND phase=refill second=9 written_bytes=500 writes_out_least=8 write_at_drive_us=20000 poll_gaps_us=150000 unshown poll_gaps_us\n";
    assert_eq!(read(&[("refill", listed(&runs))]), Ok(expected.to_owned()));
}

#[test]
fn a_phase_with_no_write_states_an_empty_list_and_holds_no_spell() {
    let slow = listed(&[(5, NORMAL), (3, "[8,19968,0,1638400]"), (5, NORMAL)]);
    let phases = [("load", "[]".to_owned()), ("refill", slow)];
    let text = read(&phases).unwrap();
    assert_eq!(text.lines().next(), Some("SPELLS 1"));
    assert_eq!(text.matches("phase=refill").count(), 4);
    assert_eq!(
        read(&[("load", "[]".to_owned())]),
        Ok("SPELLS 0\n".to_owned())
    );
}

#[test]
fn a_record_without_the_member_or_with_a_second_of_another_form_is_refused() {
    let absent = "the record: the member drive_seconds is missing or of another form";
    for record in [
        "{\"form\":1}",
        "{\"drive_seconds\":[]}",
        "{\"drive_seconds\":null}",
    ] {
        assert_eq!(
            spells(record.as_bytes()),
            Err(absent.to_owned()),
            "{record}"
        );
    }
    assert_eq!(
        spells(b"{\"drive_seconds\":{\"load\":7}}"),
        Err("the record: drive_seconds.load is no list".to_owned())
    );
    for second in [
        "[8,9984,0]",
        "[8,9984,0,1,1]",
        "[8,9984,0,1,1,1,1,1]",
        "[8,9984,0,1,1,1,1,1,\"1\"]",
        "[8,9984,0,1,1,1,1,1,1,1]",
        "[8,9984,0,null]",
        "[8,9984,0,\"1\"]",
        "[8,9984,0.5,1]",
        "[-8,9984,0,1]",
        "{\"written_bytes\":1}",
        "8",
    ] {
        let listed = format!("[{NORMAL},{second}]");
        assert_eq!(
            read(&[("load", listed)]),
            Err("the record: drive_seconds.load: second 1 is of another form".to_owned()),
            "{second}"
        );
    }
    assert_eq!(
        spells(b"{\"drive_seconds\":{},\"drive_seconds\":{}}"),
        Err("the record: byte 20: the key \"drive_seconds\" repeats".to_owned())
    );
}

#[test]
fn a_second_in_which_no_write_stood_out_and_none_ended_is_no_slow_second() {
    let (none, slow) = ("[0,null,0,0]", "[8,19968,0,1638400]");
    let paced = listed(&[(4, NORMAL), (3, none), (4, NORMAL), (1, none), (4, NORMAL)]);
    assert_eq!(read(&[("steady", paced)]), Ok("SPELLS 0\n".to_owned()));
    let unpolled = listed(&[(6, NORMAL), (3, "[null,null,null,0]"), (6, NORMAL)]);
    assert_eq!(read(&[("load", unpolled)]), Ok("SPELLS 0\n".to_owned()));
    let between = listed(&[(6, NORMAL), (1, slow), (1, none), (2, slow), (6, NORMAL)]);
    let expected = "SPELLS 1\n\
        SPELL serial=\"vol0simulated\" phase=load first=6 last=9 slow_seconds=3 median_second_bytes=3276800 median_write_us=9984 shown\n\
        SECOND phase=load second=6 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=8 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n\
        SECOND phase=load second=9 written_bytes=1638400 writes_out_least=8 write_at_drive_us=19968 poll_gaps_us=0 shown\n";
    assert_eq!(read(&[("load", between)]), Ok(expected.to_owned()));
    let failed = listed(&[(6, NORMAL), (3, "[8,19968,0,0]"), (6, NORMAL)]);
    let text = read(&[("load", failed)]).unwrap();
    assert_eq!(text.lines().next(), Some("SPELLS 1"));
}

#[test]
fn the_spell_names_the_drive_s_serial_null_for_a_record_that_states_none_and_a_full_of_another_form_is_refused()
 {
    let load = listed(&[(5, NORMAL), (3, "[8,19968,0,1638400]"), (5, NORMAL)]);
    let record = |full: &str| format!("{{{full}\"drive_seconds\":{{\"load\":{load}}}}}");
    let spell = |full: &str| {
        let text = spells(record(full).as_bytes())?;
        Ok::<_, String>(text.lines().nth(1).map(str::to_owned))
    };
    let line = |serial: &str| {
        format!(
            "SPELL serial={serial} phase=load first=5 last=7 slow_seconds=3 median_second_bytes=3276800 median_write_us=9984 shown"
        )
    };
    assert_eq!(spell(""), Ok(Some(line("null"))));
    let stated =
        "\"full\":{\"drive\":{\"serial\":\"a b\\\"c\",\"namespace\":\"1\"},\"boot\":\"b\"},";
    assert_eq!(spell(stated), Ok(Some(line("\"a b\\\"c\""))));
    let other = Err("the record: the member full is of another form".to_owned());
    for full in [
        "\"full\":null,",
        "\"full\":{},",
        "\"full\":{\"drive\":\"vol0\"},",
        "\"full\":{\"drive\":{\"namespace\":\"1\"}},",
        "\"full\":{\"drive\":{\"serial\":7}},",
    ] {
        assert_eq!(spell(full), other, "{full}");
    }
}

#[test]
fn a_second_that_ends_no_write_while_one_stands_out_is_slow_and_shows_nothing() {
    let runs = [(6, NORMAL), (3, "[8,null,0,0]"), (6, NORMAL)];
    let expected = "SPELLS 1\n\
        SPELL serial=\"vol0simulated\" phase=load first=6 last=8 slow_seconds=3 median_second_bytes=3276800 median_write_us=9984 unshown\n\
        SECOND phase=load second=6 written_bytes=0 writes_out_least=8 write_at_drive_us=null poll_gaps_us=0 unshown write_at_drive_us\n\
        SECOND phase=load second=7 written_bytes=0 writes_out_least=8 write_at_drive_us=null poll_gaps_us=0 unshown write_at_drive_us\n\
        SECOND phase=load second=8 written_bytes=0 writes_out_least=8 write_at_drive_us=null poll_gaps_us=0 unshown write_at_drive_us\n";
    assert_eq!(read(&[("load", listed(&runs))]), Ok(expected.to_owned()));
    let one = [(6, NORMAL), (3, "[1,null,0,0]"), (6, NORMAL)];
    let text = read(&[("load", listed(&one))]).unwrap();
    assert_eq!(text.lines().next(), Some("SPELLS 1"));
    let sparse = [(3, NORMAL), (3, "[1,null,0,0]"), (9, "[0,null,0,0]")];
    assert_eq!(
        read(&[("steady", listed(&sparse))]),
        Ok("SPELLS 0\n".to_owned())
    );
}
