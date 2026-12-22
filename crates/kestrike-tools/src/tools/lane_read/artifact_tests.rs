use std::fs;
use std::io;

use super::{UNPROTECTED, artifact_rows};
use crate::paths::tests::Scratch;
use crate::tools::json_field::document::Stop;

/// `sha256sum` gives [`ROWS_SHA256`] for the bytes of `ROWS`.
const ROWS: &str = concat!(
    "Archive: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const ROWS_SHA256: &str = "c29ef44cad096418b69678c7cf30e18e97d03939e56c7bcf22a35c02271349f1";
/// `sha256sum` gives [`REBUILT_SHA256`] for the bytes of `REBUILT`. Only the `libisal.a` digest
/// differs between `REBUILT` and [`ROWS`].
const REBUILT: &str = concat!(
    "Archive: dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd  libisal.a\n",
    "Archive: bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb  librte_eal.a\n",
    "Archive: cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc  libspdk_nvme.a\n",
);
const REBUILT_SHA256: &str = "8c87ed3101484b76bbf52a0f5843a4721a86349ae15b9f8cd5a1cab85e48e2ff";
/// `sha256sum` gives [`ESCAPED_SHA256`] for the bytes of `ESCAPED`, the row of an archive whose
/// name holds a backslash.
const ESCAPED: &str =
    "Archive: \\eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee  lib\\\\n.a\n";
const ESCAPED_SHA256: &str = "b4540d6e6ae7097c6d9eb8190802ddb3730050427cba059a3d03a95315a0e25d";

struct Answered {
    answer: Result<String, Stop>,
    artifact: String,
    rows: String,
}

fn answered(reference: Option<&str>, listed: Option<&[u8]>) -> Answered {
    let scratch = Scratch::new("artifact-rows");
    let (artifact, rows) = (scratch.0.join("artifact.json"), scratch.0.join("rows.txt"));
    if let Some(reference) = reference {
        fs::write(&artifact, reference).expect("the reference is written");
    }
    if let Some(listed) = listed {
        fs::write(&rows, listed).expect("the rows are written");
    }
    Answered {
        answer: artifact_rows(artifact.as_os_str(), rows.as_os_str()),
        artifact: artifact.display().to_string(),
        rows: rows.display().to_string(),
    }
}

fn holding(member: &str) -> String {
    format!(r#"{{"archives": "4", "archives_sha256": {member}, "install": "/opt/spdk"}}"#)
}

fn published() -> String {
    holding(&format!("\"{ROWS_SHA256}\""))
}

fn refused(reason: String) -> Result<String, Stop> {
    Err(Stop::refused(reason))
}

#[test]
fn a_reference_whose_archives_sha256_is_the_digest_of_the_rows_gives_the_line_of_that_digest() {
    for (rows, digest) in [(ROWS, ROWS_SHA256), (ESCAPED, ESCAPED_SHA256)] {
        let reference = holding(&format!("\"{digest}\""));
        let found = answered(Some(&reference), Some(rows.as_bytes()));
        let line = format!(
            "- artifact reference archives_sha256 {digest}: the SHA-256 of its install's archive \
             rows\n"
        );
        assert_eq!(found.answer, Ok(line));
    }
}

#[test]
fn a_rebuilt_isa_l_row_under_a_reference_that_holds_archives_sha256_is_refused() {
    let found = answered(Some(&published()), Some(REBUILT.as_bytes()));
    let reason = format!(
        "the artifact's archives_sha256 {ROWS_SHA256} differs from {REBUILT_SHA256}, the SHA-256 \
         of the archive rows in {}",
        found.rows
    );
    assert_eq!(found.answer, refused(reason));
}

#[test]
fn a_reference_that_omits_archives_sha256_is_named_unprotected_over_any_rows() {
    let line = "- artifact reference holds no archives_sha256: unprotected, an archive of its \
                install outside native-archives.txt can change under it\n";
    assert_eq!(UNPROTECTED, line);
    for reference in ["{}", r#"{"archives": "4", "install": "/opt/spdk"}"#] {
        for rows in [Some(ROWS), Some(REBUILT), Some("no row\n"), None] {
            let found = answered(Some(reference), rows.map(str::as_bytes));
            assert_eq!(found.answer, Ok(line.to_owned()), "{reference}: {rows:?}");
        }
    }
}

#[test]
fn an_archives_sha256_off_the_form_of_a_digest_and_an_unread_reference_are_refused() {
    let upper = format!("\"{}\"", ROWS_SHA256.to_uppercase());
    let short = format!("\"{}\"", &ROWS_SHA256[1..]);
    for member in ["null", "7", "\"\"", "[]", &short, &upper] {
        let found = answered(Some(&holding(member)), Some(ROWS.as_bytes()));
        let reason = format!(
            "the artifact reference {} holds an archives_sha256 that is no SHA-256 digest",
            found.artifact
        );
        assert_eq!(found.answer, refused(reason), "{member}");
    }
    let absent = answered(None, Some(ROWS.as_bytes()));
    let reason = format!(
        "unreadable artifact reference {}: {}",
        absent.artifact,
        io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(absent.answer, refused(reason));
    let listed = answered(Some("[]"), Some(ROWS.as_bytes()));
    let reason = format!(
        "the artifact reference {} holds list, where a record is required",
        listed.artifact
    );
    assert_eq!(listed.answer, refused(reason));
    let cut = answered(Some(&published()[..40]), Some(ROWS.as_bytes()));
    let opening = format!("unreadable artifact reference {}: ", cut.artifact);
    let Err(stop) = cut.answer else {
        panic!("a reference cut short is refused");
    };
    assert!(stop.stderr.starts_with(&opening), "{}", stop.stderr);
    assert_eq!((stop.code, stop.named), (1, true));
}

#[test]
fn archive_rows_off_the_form_of_a_row_are_refused() {
    let row = |digest: &str, name: &str| format!("Archive: {digest}  {name}\n");
    let (sum, upper) = ("a".repeat(64), "A".repeat(64));
    let no_row = "line 1 of <rows> is no Archive row";
    let cases: [(String, &str); 9] = [
        (String::new(), "<rows> holds no Archive row"),
        (
            ROWS.trim_end().to_owned(),
            "<rows> ends in a line without its line feed",
        ),
        (format!("{sum}  libspdk_nvme.a\n"), no_row),
        (format!("{ROWS}\n"), "line 4 of <rows> is no Archive row"),
        (row(&upper, "libisal.a"), no_row),
        (row(&sum[1..], "libisal.a"), no_row),
        (row(&sum, ""), no_row),
        (ROWS.replace('\n', "\r\n"), no_row),
        (
            format!("{ROWS}{}", row(&sum, "librte_eal.a")),
            "line 4 of <rows> names an archive that an earlier row names",
        ),
    ];
    for (rows, reason) in cases {
        let found = answered(Some(&published()), Some(rows.as_bytes()));
        let reason = reason.replace("<rows>", &found.rows);
        assert_eq!(found.answer, refused(reason), "{rows:?}");
    }
    let absent = answered(Some(&published()), None);
    let reason = format!(
        "unreadable archive rows {}: {}",
        absent.rows,
        io::Error::from_raw_os_error(libc::ENOENT)
    );
    assert_eq!(absent.answer, refused(reason));
}
