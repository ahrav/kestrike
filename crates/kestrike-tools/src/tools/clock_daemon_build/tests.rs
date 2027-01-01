use std::path::Path;

use super::{AUDITED_SHA256, NAME, USAGE, build, verdict};
use crate::tools::json_field::document::Stop;

const EXECUTABLE: &str = "/work/target/aarch64-unknown-linux-musl/release/clockbound";

#[test]
fn the_table_s_digest_passes_with_both_lines_and_another_digest_is_refused_with_the_table_s_line_on_standard_error()
 {
    let table = "1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4b";
    assert_eq!(AUDITED_SHA256, table);
    let built = |built: &str| format!("built {built} {EXECUTABLE}\n");
    assert_eq!(
        verdict(table, Path::new(EXECUTABLE), &[]),
        Ok(format!("{}table {table}\n", built(table)))
    );

    let other = "1bfd26ab3d8e509336e78ceca26ac4d777a1183c36f4a05573a983e81795af4c";
    assert_eq!(
        verdict(other, Path::new(EXECUTABLE), &[]),
        Err(Stop {
            code: 1,
            stdout: built(other),
            stderr: format!(
                "table {table}\nclock-daemon-build: the executable's SHA-256 is no entry of the table: do not install it\n"
            ),
            named: false,
        })
    );
}

#[test]
fn another_count_of_operands_than_one_exits_2_with_the_usage_and_makes_no_directory() {
    let usage = Stop::exit(2, &format!("{NAME}: {USAGE}"));
    let top = Path::new("/nonexistent");
    assert_eq!(build(top, &[], &Vec::new()), Err(usage));
    let two = ["a".into(), "b".into()];
    let usage = Stop::exit(2, &format!("{NAME}: {USAGE}"));
    assert_eq!(build(top, &two, &Vec::new()), Err(usage));
}
