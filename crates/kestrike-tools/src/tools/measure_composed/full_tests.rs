use std::path::Path;

use super::member::{Member, split};
use super::tape::write;
use crate::measure::sha256;
use crate::measure::tape::draw;
use crate::measure::workload::Workload;

const FULL: &str = "verification/measurement/targets/workload-ebs-full.json";

fn fields(row: &str) -> Vec<&str> {
    let row = row.strip_prefix('[').and_then(|row| row.strip_suffix(']'));
    row.unwrap_or_else(|| panic!("a row")).split(',').collect()
}

#[test]
fn the_full_volume_file_reads_with_its_member_and_seed_one_s_tape_holds_both_words_within_a_tenth_of_their_shares()
 {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(top.join(FULL)).unwrap_or_else(|error| panic!("{FULL}: {error}"));
    let split = split(&bytes).unwrap();
    let member = Member {
        retired_units: 531,
        invalidate_share: (1, 100),
        replace_share: (1, 100),
        attach_budget_bytes: 536_870_912,
    };
    assert_eq!(split.member, member);
    let workload = Workload::read(split.plain.as_bytes()).unwrap();
    let figures = (
        workload.kind(),
        workload.volume_gib(),
        workload.population_objects(),
    );
    assert_eq!(figures, ("ebs", 64, 978_469));
    assert_eq!(workload.seeds(), [1, 2, 3, 4, 5]);
    let mut tape = Vec::new();
    write(&bytes, 1, &mut tape).unwrap_or_else(|refused| panic!("{refused:?}"));
    let tape = String::from_utf8(tape).unwrap();
    let header = tape.lines().next().unwrap();
    assert!(header.ends_with(&format!(
        "\"workload_sha256\":\"{}\"}}",
        sha256::hex(&bytes)
    )));
    let open = tape
        .lines()
        .skip_while(|line| !line.starts_with("{\"section\":\"open\""));
    let rows = open.skip(1).take_while(|line| line.starts_with('['));
    let (mut loaded, mut invalidates, mut replaces, mut at) = (0u64, 0u64, 0u64, 0u64);
    for row in rows {
        let row = fields(row);
        let held = row[2].parse::<u64>().unwrap() < 978_469;
        loaded += u64::from(held);
        let version = row[4].parse::<u64>().unwrap();
        let point = draw(1, 5, at) % 100;
        let drawn = match (held, point) {
            (true, 0) => "\"invalidate\"",
            (true, 1) => "\"replace\"",
            _ => "\"get\"",
        };
        assert_eq!(
            row[1], drawn,
            "open row {at}: stream 5 of seed 1 reads {point} of 100, and each share is 1 of 100"
        );
        match row[1] {
            "\"invalidate\"" => {
                assert!(held && version == 1, "open row {at}: {row:?}");
                invalidates += 1;
            }
            "\"replace\"" => {
                assert!(held && version == at + 2, "open row {at}: {row:?}");
                replaces += 1;
            }
            _ => {}
        }
        at += 1;
    }
    assert_eq!(at, 1200 * 300);
    assert!(
        (338_400..=345_600).contains(&loaded),
        "{loaded} of {at} open rows read a loaded key, and the miss share of 0.05 gives 342,000"
    );
    let share = loaded / 100;
    for (word, count) in [("invalidate", invalidates), ("replace", replaces)] {
        assert!(
            count.abs_diff(share) * 10 <= share,
            "{word}: {count} of {loaded}"
        );
    }
}
