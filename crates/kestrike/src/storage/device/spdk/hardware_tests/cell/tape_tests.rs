//! The golden tape reads whole, and each malformed copy of it is refused.

use super::phases_tests::TAPE;
use super::tape::Tape;

/// The golden tape reads with its 8 load rows and `rate * 3` open rows; a changed row, a short section, another form, a line behind the last section, a missing last line feed and an empty tape are each refused.
#[test]
fn a_malformed_tape_is_refused() {
    let rows = Tape::parse(TAPE).unwrap();
    assert_eq!(rows.load.len(), 8);
    assert_eq!(rows.open.len() as u64, rows.rate * 3);
    for changed in [
        TAPE.replacen("[null,\"fill\",0,1,1]", "[null,\"fill\",0,1,1 ]", 1),
        TAPE.replacen("[null,\"fill\",0,1,1]", "[0,\"fill\",0,1,1]", 1),
        TAPE.replacen("\"get\"", "\"put\"", 1),
        TAPE.replacen(
            "{\"section\":\"load\",\"rows\":8}",
            "{\"section\":\"load\",\"rows\":9}",
            1,
        ),
        TAPE.replacen("\"form\":1", "\"form\":2", 1),
        format!("{TAPE}[null,\"get\",0,1,1]\n"),
        TAPE.trim_end().to_owned(),
        String::new(),
    ] {
        assert!(Tape::parse(&changed).is_err(), "{changed}");
    }
}
