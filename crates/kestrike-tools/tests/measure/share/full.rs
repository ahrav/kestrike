use std::fs;

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::sha256;

use super::{COMMIT, Case, Made, SPAN, SPREAD, at, made, said, stated, states, swapped};

type SideEdit = fn(usize, String) -> Option<String>;
type TextEdit = fn(String) -> String;

const MEMBER: &str = ", \"composition\": {\"retired_units\": 531, \"invalidate_share\": 0.01, \
                      \"replace_share\": 0.01, \"attach_budget_bytes\": 536870912}}";
const LEFT_BEHIND_US: u64 = 180_000_000;

fn on_a_full_volume(name: &str, text: String) -> String {
    let state = name.starts_with("sweep-") || name.contains("state");
    match name {
        "series" => swapped(text, "\"condition\": \"fresh\"", "\"condition\": \"full\""),
        "workload" => {
            let plain = text.strip_suffix('}').expect("a workload object");
            format!("{plain}{MEMBER}")
        }
        _ if state => swapped(
            text,
            "{\"name\": \"fresh\"}",
            "{\"name\": \"preconditioned\"}",
        ),
        name if name.starts_with("cache-") => {
            swapped(text, "\"journal\": \"closed\"", "\"journal\": \"open\"")
        }
        _ => text,
    }
}

/// `left` stores a 1-based pair number and the left point's share of the ceiling. The left point trails that
/// pair's cache side.
struct Filled {
    made: Made,
    side: SideEdit,
    left: Option<(u64, f64)>,
    left_edit: TextEdit,
    series: TextEdit,
}

fn filled(load: &'static str) -> Filled {
    Filled {
        made: Made {
            edit: on_a_full_volume,
            ..made("mixed", load)
        },
        side: |_, text| Some(text),
        left: Some((1, 0.5)),
        left_edit: |text| text,
        series: |text| text,
    }
}

fn side(made: &Made, workload: &str, pair: usize, drive: u64) -> String {
    let phase = |name: &str| {
        format!(
            "{{\"phase\": \"{name}\", \"evicted\": 40, \"replaces\": 7, \"removals\": 5, \
             \"requests\": 100000, \"refused\": {{}}, \"failed\": 0, \"elapsed_us\": 30000000}}"
        )
    };
    let phases = ["load", "steady", "saturation"].map(phase).join(", ");
    format!(
        "{{\"form\": 1, \"kind\": \"nvme\", \"run\": \"made-{pair}\", \"seed\": 6, \
         \"workload_sha256\": \"{}\", \"commit\": \"{}\", \"executable_sha256\": \"{}\", \
         \"shape\": {{\"sha256\": \"{}\", \"read_ops\": 64}}, \"clock\": \"segment\", \
         \"journal\": \"open\", \"drive\": {{\"serial\": \"DRIVE{drive}\", \
         \"namespace\": \"nvme{drive}n1\"}}, \"boot\": \"boot-1\", \"span_bytes\": {SPAN}, \
         \"phases\": [{phases}]}}",
        sha256::hex(workload.as_bytes()),
        made.commit,
        sha256::hex(made.commit.as_bytes()),
        sha256::hex(b"shape")
    )
}

fn steady(text: String, from: &str, to: &str) -> String {
    let (open, close) = ("{\"phase\": \"steady\"", "{\"phase\": \"saturation\"");
    let (ahead, entry) = text.split_once(open).expect("an entry of steady");
    let (entry, behind) = entry.split_once(close).expect("an entry of saturation");
    let entry = swapped(entry.to_owned(), from, to);
    format!("{ahead}{open}{entry}{close}{behind}")
}

impl Filled {
    /// The made series conditions the side in the slot `slot` at 1,000,000 us and 200,000,000 us for each
    /// slot ahead of it, and its cache side ends 170,001,000 us behind that.
    fn left_began_us(&self, pair: u64) -> u64 {
        let at = pair as usize - 1;
        let slot = 2 * at + usize::from(self.made.point_share.is_some());
        let slot = slot + usize::from((self.made.raw_first)(at));
        1_000_000 + slot as u64 * 200_000_000 + LEFT_BEHIND_US
    }

    fn case(&self) -> Case {
        let case = Case::new(std::slice::from_ref(&self.made));
        let dir = case.named[0].parent().expect("the series' directory");
        let read = |name: &str| fs::read_to_string(dir.join(name)).expect("a made file");
        let kept = |name: &str, text: &str| {
            fs::write(dir.join(name), text).expect("the record is written");
            let digest = sha256::hex(text.as_bytes());
            format!("{{\"file\": \"{name}\", \"sha256\": \"{digest}\"}}")
        };
        let (workload, sizes) = (read("workload"), read("sizes"));
        let closed = "\"]}";
        let series = read("series");
        let mut sides = series.split(closed);
        let mut text = sides.next().expect("a series").to_owned();
        for (pair, behind) in sides.enumerate() {
            let owners = (0..self.made.drives).map(|drive| {
                let record = side(&self.made, &workload, pair, drive);
                let record = (self.side)(pair, record);
                record.map_or("null".to_owned(), |record| {
                    kept(&format!("full-{pair}-{drive}"), &record)
                })
            });
            let owners = owners.collect::<Vec<_>>().join(", ");
            text += &format!("\"], \"full\": [{owners}]}}{behind}");
        }
        let left = self.left.map(|(pair, share)| {
            let paced = self.made.load != "saturation";
            let began = format!("\"fio_start_us\": {}, \"length\"", self.left_began_us(pair));
            let record = swapped(self.made.point(share, &sizes, paced), "\"length\"", &began);
            let record = kept("left", &(self.left_edit)(record));
            format!("{{\"record\": {record}, \"pair\": {pair}}}")
        });
        let left = format!(
            "\"left\": {}, \"pairs_set\"",
            left.unwrap_or("null".to_owned())
        );
        let text = swapped(text, "\"pairs_set\"", &left);
        fs::write(dir.join("series"), (self.series)(text)).expect("the series is written");
        case
    }

    fn judged(&self) -> Value {
        let (code, out, err, record) = self.case().run();
        assert_eq!((code, err.as_str()), (Some(0), ""), "{out}");
        record
    }

    fn refused(&self, word: &str, reasons: &[&str]) {
        let (code, out, err, record) = self.case().run();
        assert_eq!((code, out.as_str()), (Some(1), ""), "{err}");
        assert!(
            err.starts_with(&format!("measure-host: {word}: ")),
            "{word}: {err}"
        );
        for reason in reasons {
            assert!(err.contains(reason), "{reason}: {err}");
        }
        assert_eq!(said(&record, "refusal.word"), word);
    }
}

fn digits(record: &Value, path: &str) -> String {
    let value: f64 = said(record, path).parse().expect("a number");
    format!("{value:.4}")
}

/// The logarithms of the ten ratios have the mean -0.077141 and the sample deviation 0.024025, so with the
/// quantile 1.8331 of Student's t at nine degrees the lower bound stands 0.013927 below the mean: the ratio
/// is 0.9258 and its bound 0.9130. The left point gave half the ceiling, which doubles each ratio.
#[test]
fn ten_made_pairs_on_a_full_volume_give_the_ratio_and_the_bound_of_each_raw_state_worked_by_hand() {
    let series = Filled {
        made: Made {
            rates: SPREAD.to_vec(),
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    let record = series.judged();
    let row = "rows.0.builds.0";
    for (name, value) in [
        ("ratio", "0.9258"),
        ("bound", "0.9130"),
        ("left.ratio", "1.8515"),
        ("left.bound", "1.8259"),
    ] {
        assert_eq!(digits(&record, &format!("{row}.{name}")), value, "{name}");
    }
    assert_eq!(states(&record, 0, 0), ["met", "missed"]);
    stated(
        &record,
        &[
            ("rows.0.row", "mixed.saturation.rate"),
            ("rows.0.builds.0.pairs", "10"),
            ("rows.0.builds.0.left.sides", "10"),
            ("rows.0.builds.0.unjudged", "null"),
            ("rows.0.builds.0.journal", "open"),
            ("rows.0.builds.0.clock", "segment"),
            ("series.0.condition", "full"),
            ("series.0.left.pair", "1"),
            ("series.0.left.record", "left"),
            ("series.0.left.payload_bytes_per_s", "3276800000"),
            ("series.0.left.unread", "null"),
            ("series.0.in_order.least_bytes_per_s", "6553600000"),
            ("series.0.in_order.most_bytes_per_s", "6553600000"),
            ("series.0.pressure", "null"),
        ],
    );
}

fn no_raw_side(text: String) -> String {
    let mut sides = text.split("\"raw\": ");
    let mut held = sides.next().expect("a series").to_owned();
    for side in sides {
        let (_, behind) = side.split_once(", \"cache\": ").expect("a cache side");
        held += &format!("\"raw\": null, \"cache\": {behind}");
    }
    held
}

#[test]
fn a_series_with_the_left_state_alone_prints_its_share_and_gives_no_verdict() {
    let series = Filled {
        made: Made {
            rates: SPREAD.to_vec(),
            ..filled("saturation").made
        },
        series: no_raw_side,
        ..filled("saturation")
    };
    let record = series.judged();
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    assert_eq!(digits(&record, "rows.0.builds.0.left.ratio"), "1.8515");
    assert_eq!(digits(&record, "rows.0.builds.0.left.bound"), "1.8259");
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "0"),
            ("rows.0.builds.0.ratio", "null"),
            ("rows.0.builds.0.bound", "null"),
            (
                "rows.0.builds.0.unjudged",
                "0 whole pairs, under 10; pair 1 is void first, as absent: the raw side has no record",
            ),
            ("series.0.in_order", "null"),
            ("series.0.left.payload_bytes_per_s", "3276800000"),
        ],
    );
}

#[test]
fn the_left_state_closes_no_bar_and_a_series_that_names_none_or_a_cut_one_is_judged_in_order() {
    let unnamed = Filled {
        left: None,
        ..filled("saturation")
    };
    let record = unnamed.judged();
    assert_eq!(states(&record, 0, 0), ["met", "met"]);
    stated(
        &record,
        &[("rows.0.builds.0.left", "null"), ("series.0.left", "null")],
    );
    let cut = Filled {
        left_edit: |text| {
            let (whole, cut) = (
                "\"refusal\": null, \"exit\": 0",
                "\"refusal\": \"cut\", \"exit\": 1",
            );
            swapped(text, whole, cut)
        },
        ..filled("saturation")
    };
    let record = cut.judged();
    assert_eq!(states(&record, 0, 0), ["met", "met"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.left", "null"),
            ("series.0.left.payload_bytes_per_s", "null"),
            ("series.0.left.unread", "left ended with exit 1: cut"),
        ],
    );
    let slow = Filled {
        left: Some((1, 0.1)),
        ..filled("saturation")
    };
    let record = slow.judged();
    assert_eq!(
        states(&record, 0, 0),
        ["met", "met"],
        "a left state at a tenth of the ceiling"
    );
    assert_eq!(digits(&record, "rows.0.builds.0.left.ratio"), "10.0000");
}

fn pressed(pair: usize, text: String) -> Option<String> {
    let causes = "\"refused\": {\"reserve PayloadFull\": 150, \"reserve RetiredPressure\": 50}";
    Some(match pair {
        3 => steady(text, "\"refused\": {}", causes),
        _ => text,
    })
}

/// Pair 4's steady phase issued 100,000 requests. 200 of them are 2 in 1,000, 100 are 1 in 1,000 and 10 are
/// 1 in 10,000.
#[test]
fn two_in_a_thousand_refused_by_pressure_miss_the_latency_rows_and_void_nothing() {
    let record = Filled {
        side: pressed,
        ..filled("half")
    }
    .judged();
    let reason = "200 of 100000 requests of steady were refused by pressure, by the records of a \
                  full side beside cache-3";
    stated(
        &record,
        &[
            ("rows.0.row", "mixed.half.delivered"),
            ("rows.1.row", "mixed.half.hit-p99"),
            ("rows.2.row", "mixed.half.fill-p99"),
            ("rows.1.builds.0.pairs", "10"),
            ("rows.1.builds.0.voids", "0"),
            ("rows.1.builds.0.ratio", "1.000000"),
            ("rows.1.builds.0.unjudged", "null"),
            ("series.0.pressure", reason),
        ],
    );
    assert_eq!(states(&record, 0, 0), ["met", "met"], "delivered");
    assert_eq!(states(&record, 1, 0), ["missed, by pressure"]);
    assert_eq!(states(&record, 2, 0), ["missed, by pressure"]);
    let rate = Filled {
        made: Made {
            rates: SPREAD.to_vec(),
            ..filled("saturation").made
        },
        side: pressed,
        ..filled("saturation")
    };
    let record = rate.judged();
    assert_eq!(digits(&record, "rows.0.builds.0.ratio"), "0.9258");
    assert_eq!(states(&record, 0, 0), ["met", "missed"]);
    stated(&record, &[("rows.0.builds.0.voids", "0")]);
    let at_the_bar = Filled {
        side: |pair, text| {
            let causes = "\"refused\": {\"unrepeated\": 100}";
            Some(match pair {
                3 => steady(text, "\"refused\": {}", causes),
                _ => text,
            })
        },
        ..filled("half")
    };
    let record = at_the_bar.judged();
    assert_eq!(states(&record, 1, 0), ["met"], "1 in 1,000 by pressure");
    stated(&record, &[("series.0.pressure", "null")]);
}

#[test]
fn the_same_count_of_errors_voids_the_side_and_one_in_ten_thousand_does_not() {
    let failed = |side: SideEdit| {
        Filled {
            side,
            ..filled("half")
        }
        .judged()
    };
    let record = failed(|pair, text| {
        Some(match pair {
            3 => steady(text, "\"failed\": 0", "\"failed\": 200"),
            _ => text,
        })
    });
    let reason = "of 100000 requests of steady, 0 were refused for another cause than pressure \
                  and 200 failed";
    stated(
        &record,
        &[
            ("rows.1.builds.0.pairs", "9"),
            ("series.0.voids.0.pair", "4"),
            ("series.0.voids.0.word", "failed"),
            ("series.0.voids.0.cache", "true"),
            ("series.0.voids.0.reason", reason),
        ],
    );
    assert_eq!(states(&record, 1, 0), ["no verdict"]);
    let record = failed(|pair, text| {
        let causes = "\"refused\": {\"lookup Io\": 150, \"reserve Bootstrapping\": 50}";
        Some(match pair {
            3 => steady(text, "\"refused\": {}", causes),
            _ => text,
        })
    });
    let reason = "of 100000 requests of steady, 200 were refused for another cause than pressure \
                  and 0 failed";
    stated(&record, &[("series.0.voids.0.reason", reason)]);
    let record = failed(|pair, text| {
        Some(match pair {
            3 => steady(text, "\"failed\": 0", "\"failed\": 10"),
            _ => text,
        })
    });
    stated(&record, &[("rows.1.builds.0.pairs", "10")]);
    assert_eq!(states(&record, 1, 0), ["met"], "1 in 10,000 by error");
    let record = failed(|pair, text| {
        let text = steady(text, "\"failed\": 0", "\"failed\": 60");
        let causes = "\"refused\": {\"lookup Io\": 40, \"reserve CleanReserve\": 80}";
        Some(match pair {
            3 => steady(text, "\"refused\": {}", causes),
            _ => text,
        })
    });
    stated(&record, &[("rows.1.builds.0.pairs", "10")]);
    assert_eq!(
        states(&record, 1, 0),
        ["met"],
        "100 refused for another cause or failed and 80 refused by pressure are each at most 1 in 1,000"
    );
    let record = failed(|pair, text| {
        let text = steady(text, "\"failed\": 0", "\"failed\": 61");
        let causes = "\"refused\": {\"lookup Io\": 40}";
        Some(match pair {
            3 => steady(text, "\"refused\": {}", causes),
            _ => text,
        })
    });
    stated(&record, &[("series.0.voids.0.word", "failed")]);
}

fn unevicted(pair: usize, text: String) -> Option<String> {
    Some(match pair {
        3 => text.replace("\"evicted\": 40", "\"evicted\": 0"),
        _ => text,
    })
}

#[test]
fn a_side_that_evicted_nothing_voids_its_pair_and_nine_whole_pairs_give_no_verdict() {
    let record = Filled {
        side: unevicted,
        ..filled("saturation")
    }
    .judged();
    let reason = "the owner of DRIVE0 namespace 1 evicted nothing in any phase of full-3-0";
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "9"),
            ("rows.0.builds.0.ratio", "null"),
            (
                "rows.0.builds.0.unjudged",
                &format!(
                    "9 whole pairs, under 10; pair 4 is void first, as evicted-nothing: {reason}"
                ),
            ),
            ("series.0.voids.0.pair", "4"),
            ("series.0.voids.0.word", "evicted-nothing"),
            ("series.0.voids.0.cache", "true"),
        ],
    );
    let twelve = Filled {
        made: Made {
            rates: vec![1.0; 12],
            latencies: vec![1.0; 12],
            ..filled("saturation").made
        },
        side: unevicted,
        ..filled("saturation")
    };
    let record = twelve.judged();
    assert_eq!(states(&record, 0, 0), ["met", "met"], "eleven whole pairs");
    stated(&record, &[("rows.0.builds.0.pairs", "11")]);
    let in_its_load = Filled {
        side: |_, text| Some(steady(text, "\"evicted\": 40", "\"evicted\": 0")),
        ..filled("saturation")
    };
    let record = in_its_load.judged();
    stated(&record, &[("rows.0.builds.0.pairs", "10")]);
}

#[test]
fn an_owner_with_no_record_of_a_full_side_voids_its_pair_by_its_drive() {
    let two = Made {
        drives: 2,
        point_share: Some(1.0),
        ..filled("saturation").made
    };
    let whole = Filled {
        made: two.clone(),
        left: None,
        ..filled("saturation")
    };
    let record = whole.judged();
    assert_eq!(states(&record, 0, 0), ["met", "met"]);
    let lacking = Filled {
        made: two.clone(),
        left: None,
        side: |pair, text| Some(text).filter(|text| pair != 3 || text.contains("DRIVE0")),
        ..filled("saturation")
    };
    let record = lacking.judged();
    let reason = "the owner of DRIVE1 namespace 1 has no record of a full side";
    stated(
        &record,
        &[
            ("series.0.voids.0.pair", "4"),
            ("series.0.voids.0.word", "absent"),
            ("series.0.voids.0.cache", "true"),
            ("series.0.voids.0.reason", reason),
        ],
    );
    let dry = Filled {
        made: two,
        left: None,
        side: |pair, text| {
            let dry = pair == 3 && text.contains("DRIVE1");
            Some(match dry {
                true => text.replace("\"evicted\": 40", "\"evicted\": 0"),
                false => text,
            })
        },
        ..filled("saturation")
    };
    let record = dry.judged();
    let reason = "the owner of DRIVE1 namespace 1 evicted nothing in any phase of full-3-1";
    stated(
        &record,
        &[
            ("series.0.voids.0.word", "evicted-nothing"),
            ("series.0.voids.0.reason", reason),
        ],
    );
}

fn journal_closed(name: &str, text: String) -> String {
    let text = on_a_full_volume(name, text);
    match name.starts_with("cache-") && !name.contains("state") {
        true => swapped(text, "\"journal\": \"open\"", "\"journal\": \"closed\""),
        false => text,
    }
}

fn clock_scripted(name: &str, text: String) -> String {
    let text = on_a_full_volume(name, text);
    match name.starts_with("cache-") && !name.contains("state") {
        true => swapped(text, "\"clock\": \"segment\"", "\"clock\": \"scripted\""),
        false => text,
    }
}

fn clock_untrusted(name: &str, text: String) -> String {
    let text = on_a_full_volume(name, text);
    match name.starts_with("cache-") && !name.contains("state") {
        true => swapped(
            text,
            "\"clock\": \"segment\"",
            "\"clock\": \"segment-untrusted\"",
        ),
        false => text,
    }
}

#[test]
fn a_closed_journal_or_a_scripted_clock_reads_characterization_with_both_words_and_no_verdict() {
    let closed = Filled {
        made: Made {
            edit: journal_closed,
            rates: SPREAD.to_vec(),
            ..filled("saturation").made
        },
        side: |_, text| {
            Some(swapped(
                text,
                "\"journal\": \"open\"",
                "\"journal\": \"closed\"",
            ))
        },
        ..filled("saturation")
    };
    let record = closed.judged();
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    assert_eq!(digits(&record, "rows.0.builds.0.ratio"), "0.9258");
    let reason = "characterization: the cache's side ran with the journal closed and the clock \
                  segment, and a row counts with the journal open and the running clock";
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "10"),
            ("rows.0.builds.0.journal", "closed"),
            ("rows.0.builds.0.clock", "segment"),
            ("rows.0.builds.0.unjudged", reason),
        ],
    );
    let scripted = Filled {
        made: Made {
            edit: clock_scripted,
            ..filled("half").made
        },
        side: |_, text| {
            Some(swapped(
                text,
                "\"clock\": \"segment\"",
                "\"clock\": \"scripted\"",
            ))
        },
        ..filled("half")
    };
    let record = scripted.judged();
    let reason = "characterization: the cache's side ran with the journal open and the clock \
                  scripted, and a row counts with the journal open and the running clock";
    for row in 0..3 {
        let states = states(&record, row, 0);
        assert!(
            states.iter().all(|state| state == "no verdict"),
            "{row}: {states:?}"
        );
        let unjudged = format!("rows.{row}.builds.0.unjudged");
        stated(&record, &[(&unjudged, reason)]);
    }
    stated(&record, &[("rows.1.builds.0.clock", "scripted")]);
    let untrusted = Filled {
        made: Made {
            edit: clock_untrusted,
            ..filled("saturation").made
        },
        side: |_, text| {
            Some(swapped(
                text,
                "\"clock\": \"segment\"",
                "\"clock\": \"segment-untrusted\"",
            ))
        },
        ..filled("saturation")
    };
    let record = untrusted.judged();
    let reason = "characterization: the cache's side ran with the journal open and the clock \
                  segment-untrusted, and a row counts with the journal open and the running clock";
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "10"),
            ("rows.0.builds.0.unjudged", reason),
        ],
    );
}

fn raw_four_faster(name: &str, text: String, rate: &str) -> String {
    let text = on_a_full_volume(name, text);
    match name {
        "raw-3" => text.replace("6553600000", rate),
        _ => text,
    }
}

/// The ceiling is 6,553,600,000 payload bytes a second: 1.03 of it is 6,750,208,000 and 1.031 of it
/// 6,756,761,600.
#[test]
fn raw_sides_in_order_that_differ_by_more_than_3_percent_give_no_verdict_and_both_are_printed() {
    let apart = Filled {
        made: Made {
            edit: |name, text| raw_four_faster(name, text, "6756761600"),
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    let record = apart.judged();
    assert_eq!(states(&record, 0, 0), ["no verdict", "no verdict"]);
    let reason = "the raw sides in order differ by more than 3 percent, so the state is not \
                  repeatable: the least gave 6553600000 payload bytes a second and the most \
                  6756761600";
    stated(
        &record,
        &[
            ("rows.0.builds.0.pairs", "10"),
            ("rows.0.builds.0.unjudged", reason),
            ("series.0.in_order.least_bytes_per_s", "6553600000"),
            ("series.0.in_order.most_bytes_per_s", "6756761600"),
        ],
    );
    let within = Filled {
        made: Made {
            edit: |name, text| raw_four_faster(name, text, "6750208000"),
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    let record = within.judged();
    assert_eq!(states(&record, 0, 0), ["met", "met"], "3 percent apart");
    stated(
        &record,
        &[("series.0.in_order.most_bytes_per_s", "6750208000")],
    );
}

/// The cache side of pair 1 is conditioned at 201,000,000 us and ends at 371,001,000, and the cache side of
/// pair 2, the next side, is conditioned at 401,000,000.
#[test]
fn the_left_state_is_read_once_behind_the_first_whole_run_and_ahead_of_the_next_writing_in_order() {
    let behind_the_second = Filled {
        left: Some((2, 0.5)),
        ..filled("saturation")
    };
    let reasons = ["left stands behind pair 2, and the cache's first whole run is pair 1's"];
    behind_the_second.refused("order", &reasons);
    let first_void = Filled {
        left: Some((2, 0.5)),
        side: |pair, text| {
            Some(match pair {
                0 => text.replace("\"evicted\": 40", "\"evicted\": 0"),
                _ => text,
            })
        },
        made: Made {
            rates: vec![1.0; 12],
            latencies: vec![1.0; 12],
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    let record = first_void.judged();
    stated(
        &record,
        &[
            ("series.0.left.pair", "2"),
            ("rows.0.builds.0.left.sides", "11"),
            ("series.0.voids.0.word", "evicted-nothing"),
        ],
    );
    let misplaced: [(TextEdit, &str); 2] = [
        (
            |text| swapped(text, "381000000", "371001000"),
            "left began at 371001000, where the cache side ahead of it ended at 371001000",
        ),
        (
            |text| swapped(text, "381000000", "401000000"),
            "the next writing of the span in order ended at 401000000",
        ),
    ];
    for (left_edit, why) in misplaced {
        let misplaced = Filled {
            left_edit,
            ..filled("saturation")
        };
        misplaced.refused("order", &[why]);
    }
    let edges = Filled {
        left_edit: |text| swapped(text, "381000000", "371001001"),
        ..filled("saturation")
    };
    assert_eq!(states(&edges.judged(), 0, 0), ["met", "met"]);
    let conditioned = Filled {
        left_edit: |text| {
            swapped(
                text,
                "{\"name\": \"as-found\"}",
                "{\"name\": \"preconditioned\"}",
            )
        },
        ..filled("saturation")
    };
    let reasons = ["left made the condition preconditioned itself"];
    conditioned.refused("unlike", &reasons);
    let twice = Filled {
        series: |text| {
            let (ahead, behind) = text
                .split_once("\"left\": {\"record\": ")
                .expect("a left state");
            let (_, behind) = behind.split_once(", \"pair\": ").expect("its pair");
            let (_, raw) = behind
                .split_once("\"raw\": {\"record\": ")
                .expect("a raw side");
            let (raw, _) = raw.split_once(", \"condition\": ").expect("its condition");
            format!("{ahead}\"left\": {{\"record\": {raw}, \"pair\": {behind}")
        },
        ..filled("saturation")
    };
    twice.refused("doubled", &["one record of two sides"]);
}

fn other_load(text: String) -> String {
    let (ahead, behind) = text.split_once("\"workload_sha256\": \"").expect("a load");
    format!(
        "{ahead}\"workload_sha256\": \"{}{}",
        "0".repeat(64),
        &behind[64..]
    )
}

fn seed_seven(name: &str, text: String) -> String {
    let text = on_a_full_volume(name, text);
    match name {
        "cache-3" => swapped(text, "\"seed\": 6", "\"seed\": 7"),
        _ => text,
    }
}

#[test]
fn a_side_of_another_build_shape_drive_boot_span_seed_or_load_than_its_host_s_record_is_refused() {
    let other: [(SideEdit, &str, &str); 11] = [
        (
            |_, text| Some(swapped(text, COMMIT, super::NEXT)),
            "unlike",
            "the settings differ in commit",
        ),
        (
            |_, text| {
                let built = sha256::hex(COMMIT.as_bytes());
                Some(swapped(text, &built, &sha256::hex(b"another")))
            },
            "unlike",
            "the settings differ in executable",
        ),
        (
            |_, text| Some(swapped(text, "\"read_ops\": 64", "\"read_ops\": 32")),
            "unlike",
            "the settings differ in shape",
        ),
        (
            |_, text| Some(swapped(text, "\"DRIVE0\"", "\"DRIVE9\"")),
            "unlike",
            "full-0-0 is of the drive DRIVE9 namespace 1, and cache-0 names DRIVE0 namespace 1",
        ),
        (
            |_, text| Some(swapped(text, "nvme0n1", "nvme0n2")),
            "unlike",
            "full-0-0 is of the drive DRIVE0 namespace 2",
        ),
        (
            |_, text| Some(swapped(text, "boot-1", "boot-2")),
            "unlike",
            "the settings differ in boot",
        ),
        (
            |_, text| Some(swapped(text, "68719476736", "68719476735")),
            "unlike",
            "the settings differ in span",
        ),
        (
            |_, text| Some(swapped(text, "\"seed\": 6", "\"seed\": 5")),
            "unlike",
            "the settings differ in seed",
        ),
        (
            |_, text| Some(other_load(text)),
            "unlike",
            "the settings differ in load",
        ),
        (
            |_, text| Some(swapped(text, "\"segment\"", "\"scripted\"")),
            "unlike",
            "the settings differ in clock",
        ),
        (
            |_, text| Some(swapped(text, "\"open\"", "\"closed\"")),
            "unlike",
            "the settings differ in journal",
        ),
    ];
    for (side, word, reason) in other {
        let series = Filled {
            side,
            ..filled("saturation")
        };
        series.refused(word, &[reason]);
    }
    let unlisted = Filled {
        made: Made {
            edit: seed_seven,
            ..filled("saturation").made
        },
        side: |pair, text| {
            Some(match pair {
                3 => swapped(text, "\"seed\": 6", "\"seed\": 7"),
                _ => text,
            })
        },
        ..filled("saturation")
    };
    let reasons =
        ["the cache side of pair 4 ran the seed 7, which the series' workload does not list"];
    unlisted.refused("unlike", &reasons);
}

fn no_load(text: String) -> String {
    let (ahead, behind) = text.split_once("\"workload_sha256\": \"").expect("a load");
    let behind = behind[64..].strip_prefix("\", ").expect("a further member");
    format!("{ahead}{behind}")
}

fn no_shape(name: &str, text: String) -> String {
    let text = on_a_full_volume(name, text);
    match name {
        "cache-0" => swapped(text, "\"shape\": {\"read_ops\": 64}", "\"shape\": null"),
        _ => text,
    }
}

#[test]
fn a_side_that_lacks_a_name_or_a_count_of_its_record_is_unread_by_that_member() {
    let lacking: [(SideEdit, &str); 24] = [
        (
            |_, text| Some(swapped(text, "\"seed\": 6, ", "")),
            "full-0-0 lacks the member seed",
        ),
        (
            |_, text| Some(swapped(text, "\"seed\": 6", "\"seed\": null")),
            "full-0-0 holds no whole number at seed",
        ),
        (
            |_, text| Some(swapped(text, "\"seed\": 6", "\"seed\": \"6\"")),
            "full-0-0 holds no whole number at seed",
        ),
        (
            |_, text| Some(swapped(text, &format!("\"commit\": \"{COMMIT}\", "), "")),
            "full-0-0 lacks the member commit",
        ),
        (
            |_, text| {
                let built = format!("\"{}\"", sha256::hex(COMMIT.as_bytes()));
                Some(swapped(text, &built, "null"))
            },
            "full-0-0 holds no text at executable_sha256",
        ),
        (
            |_, text| {
                let shape = format!(
                    "{{\"sha256\": \"{}\", \"read_ops\": 64}}",
                    sha256::hex(b"shape")
                );
                Some(swapped(text, &shape, "null"))
            },
            "full-0-0 states no shape",
        ),
        (
            |_, text| Some(swapped(text, "\"serial\": \"DRIVE0\", ", "")),
            "full-0-0 lacks the member drive.serial",
        ),
        (
            |_, text| Some(swapped(text, "nvme0n1", "sda")),
            "full-0-0 names the node sda",
        ),
        (
            |_, text| Some(swapped(text, "\"boot\": \"boot-1\", ", "")),
            "full-0-0 lacks the member boot",
        ),
        (
            |_, text| Some(swapped(text, &format!("\"span_bytes\": {SPAN}, "), "")),
            "full-0-0 lacks the member span_bytes",
        ),
        (
            |_, text| Some(no_load(text)),
            "full-0-0 lacks the member workload_sha256",
        ),
        (
            |_, text| Some(swapped(text, "\"clock\": \"segment\", ", "")),
            "full-0-0 lacks the member clock",
        ),
        (
            |_, text| Some(swapped(text, "\"journal\": \"open\", ", "")),
            "full-0-0 lacks the member journal",
        ),
        (
            |_, text| Some(steady(text, "\"requests\": 100000, ", "")),
            "full-0-0 lacks the member phases.1.requests",
        ),
        (
            |_, text| Some(steady(text, "\"requests\": 100000", "\"requests\": null")),
            "full-0-0 holds no whole number at phases.1.requests",
        ),
        (
            |_, text| {
                Some(steady(
                    text,
                    "\"requests\": 100000",
                    "\"requests\": \"100000\"",
                ))
            },
            "full-0-0 holds no whole number at phases.1.requests",
        ),
        (
            |_, text| Some(steady(text, "\"requests\": 100000", "\"requests\": 0")),
            "the records of a full side beside cache-0 count no request in steady",
        ),
        (
            |_, text| Some(steady(text, ", \"failed\": 0", "")),
            "full-0-0 lacks the member phases.1.failed",
        ),
        (
            |_, text| Some(steady(text, "\"evicted\": 40, ", "")),
            "full-0-0 lacks the member phases.1.evicted",
        ),
        (
            |_, text| Some(steady(text, "\"refused\": {}", "\"refused\": null")),
            "full-0-0 holds no object at phases.1.refused",
        ),
        (
            |_, text| {
                let counted = "\"refused\": {\"reserve PayloadFull\": \"2\"}";
                Some(steady(text, "\"refused\": {}", counted))
            },
            "full-0-0 counts no refusals under",
        ),
        (
            |_, text| {
                let (steady, restart) = ("{\"phase\": \"steady\"", "{\"phase\": \"restart\"");
                Some(swapped(text, steady, restart))
            },
            "full-0-0 holds 0 phases steady",
        ),
        (
            |_, text| Some(swapped(text, "\"form\": 1", "\"form\": 2")),
            "full-0-0 is of the unknown form 2",
        ),
        (
            |_, text| {
                Some(steady(
                    text,
                    "\"failed\": 0",
                    "\"failed\": 0, \"failed\": 200",
                ))
            },
            "the key \"failed\" repeats",
        ),
    ];
    for (side, reason) in lacking {
        let series = Filled {
            side,
            ..filled("half")
        };
        series.refused("unread", &[reason]);
    }
    let host = Filled {
        made: Made {
            edit: no_shape,
            ..filled("half").made
        },
        ..filled("half")
    };
    host.refused("unread", &["cache-0 states no shape"]);
}

fn sweeps_fresh(name: &str, text: String) -> String {
    match name.starts_with("sweep-") {
        true => text,
        false => on_a_full_volume(name, text),
    }
}

fn workload_plain(name: &str, text: String) -> String {
    match name {
        "workload" => text,
        _ => on_a_full_volume(name, text),
    }
}

#[test]
fn a_full_series_of_another_metric_form_or_drive_condition_is_refused_by_its_word() {
    let hits = Filled {
        made: Made {
            edit: on_a_full_volume,
            ..made("hit", "saturation")
        },
        ..filled("saturation")
    };
    let reasons =
        ["the condition full is read for the metric mixed alone, and the series is of hit"];
    hits.refused("condition", &reasons);
    let fresh = Filled {
        made: Made {
            edit: sweeps_fresh,
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    let reasons = [
        "the settings differ in condition",
        "condition: preconditioned",
        "condition: fresh",
    ];
    fresh.refused("unlike", &reasons);
    let plain = Filled {
        made: Made {
            edit: workload_plain,
            ..filled("saturation").made
        },
        ..filled("saturation")
    };
    plain.refused("unread", &["workload: composition: the key is missing"]);
    let forms: [(TextEdit, &str); 4] = [
        (
            |text| {
                let (ahead, behind) = text.split_once("\"left\": ").expect("a left state");
                let (_, behind) = behind.split_once(", \"pairs_set\"").expect("its end");
                format!("{ahead}\"pairs_set\"{behind}")
            },
            "the series lacks the member left",
        ),
        (
            |text| {
                let (ahead, behind) = text.split_once(", \"full\": [").expect("a full side");
                let (_, behind) = behind.split_once(']').expect("its end");
                format!("{ahead}{behind}")
            },
            "the series lacks the member pairs.0.cache.full",
        ),
        (
            |text| {
                let (ahead, behind) = text.split_once(", \"full\": [").expect("a full side");
                let (_, behind) = behind.split_once(']').expect("its end");
                format!("{ahead}, \"full\": []{behind}")
            },
            "the cache side of pair 1 names 0 records of a full side for 1 owners",
        ),
        (
            |text| swapped(text, "\"pair\": 1}", "\"pair\": 0}"),
            "left stands behind pair 0",
        ),
    ];
    for (series, reason) in forms {
        let word = match reason.starts_with("left") {
            true => "order",
            false => "unread",
        };
        let series = Filled {
            series,
            ..filled("saturation")
        };
        series.refused(word, &[reason]);
    }
    let other: [(TextEdit, &str); 2] = [
        (
            |text| {
                swapped(
                    text,
                    "\"condition\": \"full\"",
                    "\"condition\": \"preconditioned\"",
                )
            },
            "unknown member",
        ),
        (
            |text| {
                let text = swapped(
                    text,
                    "\"condition\": \"full\"",
                    "\"condition\": \"preconditioned\"",
                );
                let (ahead, behind) = text.split_once("\"left\": ").expect("a left state");
                let (_, behind) = behind.split_once(", \"pairs_set\"").expect("its end");
                format!("{ahead}\"pairs_set\"{behind}")
            },
            "unknown member",
        ),
    ];
    for (series, reason) in other {
        let series = Filled {
            made: Made {
                edit: workload_plain,
                ..filled("saturation").made
            },
            series,
            ..filled("saturation")
        };
        series.refused("unread", &[reason]);
    }
    let record = filled("saturation").judged();
    let Value::Object(series) = at(&record, "series.0") else {
        panic!("the series' entry is no object");
    };
    let last: Vec<&str> = series
        .iter()
        .rev()
        .take(3)
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(last, ["pressure", "in_order", "left"]);
}

const PRINTED: &str = include_str!("../../../src/tools/measure_composed/fixtures/recorded.json");

fn names(value: &Value) -> Vec<&str> {
    match value {
        Value::Object(held) => held.iter().map(|(name, _)| name.as_str()).collect(),
        other => panic!("{other:?} is no object"),
    }
}

#[test]
fn the_made_record_of_a_full_side_states_members_that_measure_composed_record_prints() {
    let printed = parse(PRINTED.as_bytes()).expect("the line of measure-composed record");
    let made = side(&made("mixed", "half"), "a workload", 0, 0);
    let made = parse(made.as_bytes()).expect("the made record");
    for place in ["", "drive", "phases.1"] {
        let [printed, made] = [&printed, &made].map(|record| match place {
            "" => names(record),
            place => names(at(record, place)),
        });
        for name in made {
            assert!(printed.contains(&name), "{place}: {name} of {printed:?}");
        }
    }
    assert_eq!(said(&printed, "phases.2.phase"), "steady");
    assert_eq!(said(&printed, "phases.2.requests"), "15");
}
