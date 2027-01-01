use serde_json::json;

use super::acts::{Kind, SPAN_US};
use super::director::Act;
use super::evidence::{
    Got, Record, Resume, Stated, Tenure, act_line, gets, kill_line, resume, start_line,
};
use super::owners_tests::OwnedDir;
use super::verdict::{Open, judged, lines};
use super::verdict_tests::{start, text, whole};

const AT_US: u64 = 50_000_000;

fn got(end_us: u64, latency_us: u64) -> Got {
    Got {
        end_us,
        latency_us,
        wrong: false,
    }
}

#[test]
fn the_reader_keeps_each_get_whose_body_was_compared_and_refuses_a_line_that_is_no_row() {
    let text = "{\"phase\":\"steady\"}\n\
        [100,110,150,\"get\",7,4096,\"hit\"]\n\
        [200,210,260,\"get\",8,4096,\"mismatched\"]\n\
        [300,310,360,\"get\",9,4096,\"miss\"]\n\
        [400,410,460,\"fill\",9,4096,\"acked\"]\n\
        [500,510,560,\"get\",9,4096,\"refused\"]\n";
    let read = gets(text).unwrap();
    let wrong = Got {
        wrong: true,
        ..got(260, 60)
    };
    assert_eq!(read, [got(150, 50), wrong]);
    for (row, at) in [
        ("[100,110,90,\"get\",7,4096,\"hit\"]", 1),
        ("[100,110,150,\"get\",7,4096,\"acked\"]", 1),
        ("[100,110,150,\"invalidate\",7,4096,\"acked\"]", 1),
        ("[100,110,150,\"get\",7,4096]", 1),
    ] {
        let refused = gets(row).unwrap_err();
        assert_eq!(refused, format!("samples: line {at} is no row"), "{row}");
    }
}

fn stop() -> Act {
    Act {
        kind: Kind::Stop,
        owner: 0,
        cut: None,
    }
}

#[test]
fn an_act_s_line_reads_each_span_by_the_end_of_its_gets_and_the_tail_by_nearest_rank() {
    let mut served: Vec<Got> = (1..=200).map(|n| got(AT_US - n, n)).collect();
    served.extend((0..100).map(|n| got(AT_US + n, 300 + n)));
    served.push(got(AT_US - SPAN_US - 1, 9_000));
    served.push(got(AT_US - SPAN_US, 1));
    served.push(got(AT_US + SPAN_US, 9_000));
    served.push(Got {
        wrong: true,
        ..got(AT_US + 5, 9_000)
    });
    let halted = [got(AT_US - 40, 7), got(AT_US - 3, 7), got(AT_US - 30, 7)];
    let stopped = Tenure {
        number: 4,
        open: Open::Warm,
        records: 9,
        window_end_us: Some(AT_US + 2),
        gets: &halted,
    };
    let next = [
        Got {
            wrong: true,
            ..got(AT_US + 1_100_000, 5)
        },
        got(AT_US + 1_200_000, 5),
        got(AT_US + 1_150_000, 5),
    ];
    let again = Tenure {
        number: 5,
        open: Open::Warm,
        records: 9,
        window_end_us: None,
        gets: &next,
    };
    let line = act_line(
        ("boot-a", 2),
        (stop(), AT_US),
        &stopped,
        (1, &served),
        Some(&again),
    );
    let expected = json!({
        "line": "act",
        "boot": "boot-a",
        "process": 2,
        "kind": "stop",
        "owner": 0,
        "at_us": AT_US,
        "stopped": { "tenure": 4, "hits": 3, "last_hit_us": AT_US - 3, "window_end_us": AT_US + 2 },
        "serving": {
            "owner": 1,
            "ahead": { "span_us": SPAN_US, "hits": 201, "p99_us": 198, "compared": 201, "wrong": 0 },
            "behind": { "span_us": SPAN_US, "hits": 100, "p99_us": 398, "compared": 101, "wrong": 1 },
        },
        "again": {
            "tenure": 5,
            "open": "warm",
            "records": 9,
            "compared": 3,
            "wrong": 1,
            "first_hit_us": AT_US + 1_150_000,
        },
    });
    assert_eq!(line, expected);
    let end = Act {
        kind: Kind::End,
        owner: 0,
        cut: Some(13),
    };
    let unserved = Tenure {
        gets: &[],
        window_end_us: None,
        ..stopped
    };
    let line = act_line(("boot-a", 2), (end, 4_000_000), &unserved, (1, &[]), None);
    assert_eq!(line["cut"], 13);
    assert_eq!(line["stopped"], json!({ "tenure": 4, "hits": 0 }));
    let empty = json!({ "span_us": 4_000_000, "hits": 0, "compared": 0, "wrong": 0 });
    assert_eq!(
        line["serving"]["ahead"], empty,
        "a span cut short by the clock's start says so"
    );
    assert_eq!(line.get("again"), None);
}

fn stated(boot: &str, process: u64) -> Stated {
    Stated {
        run: "run-1".to_owned(),
        boot: boot.to_owned(),
        process,
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        binary_sha256: "ab12".to_owned(),
        serial: "S1".to_owned(),
        by_unit: true,
        pace: 250_000,
        of_rate: 500_000,
        pages_total: 64,
        pages_free: 27,
        an_end_keeps: 4,
    }
}

#[test]
fn the_judge_reads_the_lines_as_the_writer_forms_them() {
    let first = Tenure {
        number: 1,
        open: Open::First,
        records: 0,
        window_end_us: None,
        gets: &[],
    };
    let begun = start_line(&stated("boot-a", 1), &[first, first]);
    assert_eq!(
        begun["hugepages"]["ends_carried"], 6,
        "27 free pages over 4 an end"
    );
    assert_eq!(begun["owners"], 2);
    let served = [got(AT_US - 5, 5), got(AT_US + 5, 5)];
    let stopped = Tenure {
        gets: &served[..1],
        window_end_us: Some(AT_US),
        ..first
    };
    let again = Tenure {
        number: 2,
        open: Open::Warm,
        records: 8,
        gets: &served[1..],
        ..first
    };
    let act = act_line(
        ("boot-a", 1),
        (stop(), AT_US),
        &stopped,
        (1, &served),
        Some(&again),
    );
    let kill = kill_line(("boot-a", 1), AT_US + SPAN_US);
    let record = text(&[begun, act, kill]);
    assert_eq!(lines(&record).map(|lines| lines.len()), Ok(3));
    let judgement = judged(&record).unwrap();
    assert_eq!(judgement["boots"][0]["acts"]["stop"], 1, "{judgement}");
    assert_eq!(judgement["verdict"], "no evidence", "one act is no run");
    let none = Stated {
        an_end_keeps: 0,
        ..stated("boot-a", 1)
    };
    assert_eq!(none.carried(), 0);
}

#[test]
fn a_process_goes_on_behind_its_boot_s_acts_and_no_process_starts_behind_its_boot_s_kill() {
    let whole = whole();
    let at = |lines: usize, boot: &str| resume(&text(&whole[..lines]), boot);
    let play = |process: u64, acts: usize| Ok(Resume::Play { process, acts });
    assert_eq!(at(0, "boot-a"), play(1, 0));
    assert_eq!(at(16, "boot-a"), play(2, 15));
    assert_eq!(at(32, "boot-a"), play(3, 30));
    assert_eq!(at(33, "boot-a"), Ok(Resume::Killed));
    assert_eq!(at(33, "boot-b"), play(3, 0));
    assert_eq!(at(40, "boot-b"), play(4, 6));
    assert_eq!(at(66, "boot-b"), Ok(Resume::Killed));
    assert_eq!(at(66, "boot-c"), Ok(Resume::Over { process: 5 }));
    assert_eq!(at(67, "boot-c"), Ok(Resume::Over { process: 6 }));
    let mut torn = text(&whole[..16]);
    torn.pop();
    let refused = resume(&torn, "boot-a").unwrap_err();
    assert_eq!(refused, "the record's last line has no end");
}

#[test]
fn the_record_appends_each_line_whole_to_one_regular_file_under_its_own_name() {
    let scratch = OwnedDir::new();
    let dir = scratch.path();
    let lines = [start("boot-a", 1, "first"), json!({ "line": "kill" })];
    let mut record = Record::open(dir, "acts.jsonl").unwrap();
    record.append(&lines[0]).unwrap();
    drop(record);
    let mut record = Record::open(dir, "acts.jsonl").unwrap();
    record.append(&lines[1]).unwrap();
    let read = std::fs::read(dir.join("acts.jsonl")).unwrap();
    assert_eq!(read, text(&lines), "a second open appends behind the first");
    let mode =
        std::os::unix::fs::MetadataExt::mode(&std::fs::metadata(dir.join("acts.jsonl")).unwrap());
    assert_eq!(mode & 0o777, 0o600);
    std::os::unix::fs::symlink(dir.join("acts.jsonl"), dir.join("link")).unwrap();
    std::fs::create_dir(dir.join("dir")).unwrap();
    for name in ["link", "dir", "../acts.jsonl", "dir/acts.jsonl", ""] {
        assert!(Record::open(dir, name).is_err(), "{name:?}");
    }
    assert!(!dir.join("dir").join("acts.jsonl").exists());
}
