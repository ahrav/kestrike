use std::fs;
use std::io;

use super::artifact_rows;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::qualified_envelope::UNPROTECTED_REFERENCE;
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
    let measured = listed.map_or_else(|| ROWS_SHA256.to_owned(), hexdigest);
    measured_as(reference, listed, &measured)
}

fn measured_as(reference: Option<&str>, listed: Option<&[u8]>, measured: &str) -> Answered {
    let scratch = Scratch::new("artifact-rows");
    let (artifact, rows) = (scratch.0.join("artifact.json"), scratch.0.join("rows.txt"));
    if let Some(reference) = reference {
        fs::write(&artifact, reference).expect("the reference is written");
    }
    if let Some(listed) = listed {
        fs::write(&rows, listed).expect("the rows are written");
    }
    Answered {
        answer: artifact_rows(artifact.as_os_str(), rows.as_os_str(), measured.as_ref()),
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
    Err(Stop::exit(1, "").after(format!("{reason}\n")))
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
fn a_reference_that_omits_archives_sha256_is_named_unprotected_over_the_measured_rows() {
    let line = "- artifact reference holds no archives_sha256: unprotected, an archive of its \
                install outside native-archives.txt can change under it\n";
    assert_eq!(format!("{UNPROTECTED_REFERENCE}\n"), line);
    for reference in ["{}", r#"{"archives": "4", "install": "/opt/spdk"}"#] {
        for rows in [ROWS, REBUILT] {
            let found = answered(Some(reference), Some(rows.as_bytes()));
            assert_eq!(found.answer, Ok(line.to_owned()), "{reference}: {rows:?}");
        }
        let absent = answered(Some(reference), None);
        let reason = format!(
            "unreadable archive rows {}: {}",
            absent.rows,
            io::Error::from_raw_os_error(libc::ENOENT)
        );
        assert_eq!(absent.answer, refused(reason), "{reference}");
    }
}

#[test]
fn rows_off_the_measured_digest_are_refused_ahead_of_the_read_of_the_reference() {
    let unprotected = r#"{"archives": "4", "install": "/opt/spdk"}"#;
    for reference in [Some(published()), Some(unprotected.to_owned()), None] {
        let found = measured_as(reference.as_deref(), Some(ROWS.as_bytes()), REBUILT_SHA256);
        let reason = format!(
            "the archive rows in {} have the SHA-256 {ROWS_SHA256}, and the run measured \
             {REBUILT_SHA256}",
            found.rows
        );
        assert_eq!(found.answer, refused(reason), "{reference:?}");
    }
    let upper = ROWS_SHA256.to_uppercase();
    for measured in ["", &ROWS_SHA256[1..], upper.as_str()] {
        let found = measured_as(Some(&published()), Some(ROWS.as_bytes()), measured);
        let reason =
            format!("the run measured the archive rows as {measured}, which is no SHA-256 digest");
        assert_eq!(found.answer, refused(reason), "{measured:?}");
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
    assert!(stop.stdout.starts_with(&opening), "{}", stop.stdout);
    assert_eq!((stop.code, stop.stderr.as_str()), (1, ""));
}

/// `sha256sum` gives [`REVERSED_SHA256`] for the rows of [`ROWS`] in reverse order.
const REVERSED_SHA256: &str = "a1ebad084e62891ddbd05fb8daa12abcab6fd92ed478fbbb67556e88605e4ba7";

#[test]
fn the_digest_follows_the_recorded_order_of_the_rows() {
    let reversed: String = ROWS.lines().rev().map(|row| format!("{row}\n")).collect();
    let sorted = answered(Some(&published()), Some(reversed.as_bytes()));
    let reason = format!(
        "the artifact's archives_sha256 {ROWS_SHA256} differs from {REVERSED_SHA256}, the SHA-256 \
         of the archive rows in {}",
        sorted.rows
    );
    assert_eq!(sorted.answer, refused(reason));
    let reference = holding(&format!("\"{REVERSED_SHA256}\""));
    let recorded = answered(Some(&reference), Some(reversed.as_bytes()));
    let line = format!(
        "- artifact reference archives_sha256 {REVERSED_SHA256}: the SHA-256 of its install's \
         archive rows\n"
    );
    assert_eq!(recorded.answer, Ok(line));
}

/// `artifact_rows` requires a regular file for each operand.
#[test]
fn an_operand_that_is_a_fifo_or_a_directory_is_refused_with_no_wait() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = Scratch::new("artifact-kinds");
    let (reference, rows) = (scratch.0.join("artifact.json"), scratch.0.join("rows.txt"));
    fs::write(&reference, published()).expect("the reference is written");
    fs::write(&rows, ROWS).expect("the rows are written");
    let fifo = scratch.0.join("fifo");
    let named = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `named` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    let measured = std::ffi::OsStr::new(ROWS_SHA256);
    for odd in [fifo.as_path(), scratch.0.as_path()] {
        let reason =
            |what: &str| format!("unreadable {what} {}: it is no regular file", odd.display());
        assert_eq!(
            artifact_rows(reference.as_os_str(), odd.as_os_str(), measured),
            refused(reason("archive rows"))
        );
        assert_eq!(
            artifact_rows(odd.as_os_str(), rows.as_os_str(), measured),
            refused(reason("artifact reference"))
        );
    }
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

fn apart(artifact: &std::path::Path, entries: &[&std::path::Path]) -> Result<String, Stop> {
    let entries: Vec<std::ffi::OsString> = entries.iter().map(|entry| entry.into()).collect();
    let what = std::ffi::OsStr::new("the artifact reference");
    super::provisioned_apart(what, artifact.as_os_str(), &entries)
}

fn taken(artifact: &std::path::Path, entry: &std::path::Path) -> Result<String, Stop> {
    refused(format!(
        "the artifact reference {} is at or below {}, which the lane removes at its start; \
         provision it elsewhere",
        artifact.display(),
        entry.display()
    ))
}

#[test]
fn a_reference_at_a_removed_entry_is_refused_under_each_spelling_of_its_directory() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("provisioned-apart");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the evidence directory is made");
    symlink(&evidence, scratch.0.join("linked")).expect("the directory link is made");
    fs::write(evidence.join("pins.txt"), published()).expect("the reference is written");
    let (exit, pins) = (evidence.join("exit.txt"), evidence.join("pins.txt"));
    for spelled in [
        "evidence/pins.txt",
        "evidence/./pins.txt",
        "linked/pins.txt",
    ] {
        let artifact = scratch.0.join(spelled);
        assert_eq!(
            apart(&artifact, &[&exit, &pins]),
            taken(&artifact, &pins),
            "{spelled}"
        );
    }
    let through = scratch.0.join("linked/pins.txt");
    assert_eq!(apart(&pins, &[&through]), taken(&pins, &through));
    let guest = evidence.join("guest");
    fs::create_dir(&guest).expect("the removed directory is made");
    let below = guest.join("reference.json");
    fs::write(&below, published()).expect("the reference is written");
    assert_eq!(apart(&below, &[&exit, &guest]), taken(&below, &guest));
}

#[test]
fn a_reference_that_a_removal_leaves_in_place_gives_an_empty_answer() {
    let scratch = Scratch::new("provisioned-apart");
    let (evidence, provisioned) = (scratch.0.join("evidence"), scratch.0.join("provisioned"));
    for directory in [&evidence, &provisioned] {
        fs::create_dir(directory).expect("the directory is made");
    }
    let (exit, pins) = (evidence.join("exit.txt"), evidence.join("pins.txt"));
    let outside = provisioned.join("pins.txt");
    let guest = evidence.join("guest");
    let beside = evidence.join("artifact-reference.json");
    let longer = evidence.join("guest-reference.json");
    for artifact in [&outside, &beside, &longer] {
        fs::write(artifact, published()).expect("the reference is written");
        assert_eq!(apart(artifact, &[&exit, &pins, &guest]), Ok(String::new()));
    }
    fs::hard_link(&outside, &pins).expect("the second name is made");
    assert_eq!(apart(&outside, &[&exit, &pins]), Ok(String::new()));
}

#[test]
fn a_link_into_a_removed_entry_and_a_removed_link_are_each_refused() {
    use std::os::unix::fs::symlink;
    let scratch = Scratch::new("provisioned-apart");
    let (evidence, provisioned) = (scratch.0.join("evidence"), scratch.0.join("provisioned"));
    for directory in [&evidence, &provisioned] {
        fs::create_dir(directory).expect("the directory is made");
    }
    let (pins, run) = (evidence.join("pins.txt"), evidence.join("run.txt"));
    fs::write(&pins, published()).expect("the reference is written");
    let link = provisioned.join("artifact.json");
    symlink(&pins, &link).expect("the link to the entry is made");
    assert_eq!(apart(&link, &[&run, &pins]), taken(&link, &pins));
    let outside = provisioned.join("outside.json");
    fs::write(&outside, published()).expect("the reference is written");
    symlink(&outside, &run).expect("the removed link is made");
    assert_eq!(apart(&run, &[&run, &pins]), taken(&run, &run));
    assert_eq!(apart(&outside, &[&run]), Ok(String::new()));
    let chained = provisioned.join("chained.json");
    symlink("../evidence/run.txt", &chained).expect("the link to the removed link is made");
    assert_eq!(apart(&chained, &[&pins, &run]), taken(&chained, &run));
    assert_eq!(apart(&chained, &[&pins]), Ok(String::new()));
    let (first, second) = (provisioned.join("first"), provisioned.join("second"));
    symlink(&second, &first).expect("the first link of the loop is made");
    symlink(&first, &second).expect("the second link of the loop is made");
    let Err(stop) = apart(&first, &[&pins]) else {
        panic!("a loop of links gives no answer");
    };
    let looped = io::Error::from_raw_os_error(libc::ELOOP);
    assert_eq!(
        (stop.code, stop.stderr),
        (3, format!("{}: {looped}", first.display()))
    );
}

#[test]
fn a_path_that_does_not_resolve_ends_with_the_unresolved_code_and_no_answer() {
    let scratch = Scratch::new("provisioned-apart");
    let reference = scratch.0.join("artifact.json");
    fs::write(&reference, published()).expect("the reference is written");
    let absent = scratch.0.join("absent/pins.txt");
    let missing = io::Error::from_raw_os_error(libc::ENOENT);
    for (artifact, entry, named) in [
        (&absent, &reference, &absent),
        (&reference, &absent, &absent),
        (
            &scratch.0.join("gone.json"),
            &reference,
            &scratch.0.join("gone.json"),
        ),
    ] {
        let Err(stop) = apart(artifact, &[entry]) else {
            panic!("an unresolved path gives no answer");
        };
        assert_eq!(
            (stop.code, stop.stdout.as_str(), stop.named),
            (3, "", true),
            "{stop:?}"
        );
        assert_eq!(stop.stderr, format!("{}: {missing}", named.display()));
    }
}

#[test]
fn measured_rows_gives_the_line_of_the_measured_digest_or_the_refusal_of_the_rows() {
    let scratch = Scratch::new("measured-rows");
    let rows = scratch.0.join("rows.txt");
    let measured = |listed: Option<&str>, digest: &str| {
        if rows.exists() {
            fs::remove_file(&rows).expect("the earlier rows are removed");
        }
        if let Some(listed) = listed {
            fs::write(&rows, listed).expect("the rows are written");
        }
        super::measured_rows(rows.as_os_str(), digest.as_ref())
    };
    assert_eq!(
        measured(Some(ROWS), ROWS_SHA256),
        Ok(format!(
            "- measured archives_sha256 {ROWS_SHA256}: the SHA-256 of the install's archive rows\n"
        ))
    );
    let shown = rows.display();
    assert_eq!(
        measured(Some(REBUILT), ROWS_SHA256),
        refused(format!(
            "the archive rows in {shown} have the SHA-256 {REBUILT_SHA256}, and the run measured \
             {ROWS_SHA256}"
        ))
    );
    let upper = ROWS_SHA256.to_uppercase();
    for digest in ["", &ROWS_SHA256[1..], upper.as_str()] {
        assert_eq!(
            measured(Some(ROWS), digest),
            refused(format!(
                "the run measured the archive rows as {digest}, which is no SHA-256 digest"
            )),
            "{digest:?}"
        );
    }
    let no_row = "no row\n";
    assert_eq!(
        measured(Some(no_row), &hexdigest(no_row.as_bytes())),
        refused(format!("line 1 of {shown} is no Archive row"))
    );
    assert_eq!(
        measured(None, ROWS_SHA256),
        refused(format!(
            "unreadable archive rows {shown}: {}",
            io::Error::from_raw_os_error(libc::ENOENT)
        ))
    );
}
