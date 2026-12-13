//! Cases of the Git reads. A stand-in for Git is `sh -c` with a script that reads its standard
//! input to the end and then writes the reply the case states, so no case stands on a broken pipe.

use std::io::{self, Cursor, Read};
use std::process::{Child, Command, Stdio};

use super::{Mode, SNIFFED, entries, reply, texts};

/// An object ID of 40 digits.
const ID: &str = "0123456789abcdef0123456789abcdef01234567";

/// `git` starts `sh -c script` with Git's arguments as the script's parameters.
fn git(script: &str) -> impl Fn(&[&str], bool) -> io::Result<Child> + '_ {
    move |args, piped| {
        let input = if piped { Stdio::piped() } else { Stdio::null() };
        Command::new("sh")
            .args(["-c", script, "git"])
            .args(args)
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
    }
}

/// `read` runs `texts` over two requests of [`ID`] against `script` and returns each call.
fn read(script: &str) -> Result<Vec<(usize, Vec<u8>)>, String> {
    let script = format!("cat > /dev/null\nID={ID}\n{script}");
    let mut calls = Vec::new();
    texts(&git(&script), &[ID, ID], &mut |at, bytes| {
        calls.push((at, bytes.to_vec()));
    })?;
    Ok(calls)
}

const VALID: &str = r#"printf '%s blob 0\n\n%s blob 3\nabc\n' "$ID" "$ID""#;

#[test]
fn the_batch_hands_each_reply_over_in_order_and_passes_a_warning() {
    let whole = vec![(0, Vec::new()), (1, b"abc".to_vec())];
    assert_eq!(read(VALID), Ok(whole.clone()));
    let warned = format!("{VALID}\necho 'warning: a loose object' >&2");
    assert_eq!(read(&warned), Ok(whole));
}

#[test]
fn a_reply_of_another_form_or_a_failure_of_git_refuses_the_batch() {
    let refused = [
        (
            "a fourth header field",
            r#"printf '%s blob 0\n\n%s blob 3 x\nabc\n' "$ID" "$ID""#.to_owned(),
        ),
        (
            "a body shorter than its size",
            r#"printf '%s blob 0\n\n%s blob 5\nabc\n' "$ID" "$ID""#.to_owned(),
        ),
        (
            "a body with no line feed behind it",
            r#"printf '%s blob 0\n\n%s blob 3\nabcd' "$ID" "$ID""#.to_owned(),
        ),
        (
            "a missing object",
            r#"printf '%s blob 0\n\n%s missing\n' "$ID" "$ID""#.to_owned(),
        ),
        (
            "a header of another object",
            r#"printf '%s blob 0\n\n%s blob 3\nabc\n' "$ID" "${ID}0""#.to_owned(),
        ),
        ("a byte behind the last reply", format!("{VALID}\nprintf x")),
        (
            "an error line behind a success",
            format!("{VALID}\necho 'error: unable to read' >&2"),
        ),
        (
            "a fatal line behind a long line",
            format!(
                "{VALID}\nhead -c 70000 /dev/zero | tr '\\0' a >&2\necho >&2\necho 'fatal: late' >&2"
            ),
        ),
        ("a failure behind whole replies", format!("{VALID}\nexit 1")),
        (
            "a header with no line feed",
            "head -c 9000 /dev/zero | tr '\\0' a".to_owned(),
        ),
    ];
    for (case, script) in refused {
        let found = read(&script);
        let sentence = found.expect_err(case);
        assert!(
            sentence.starts_with("git cat-file --batch: "),
            "{case}: {sentence}"
        );
    }
}

/// `replied` reads one reply whose body is `body` and returns what `reply` gives and the bytes
/// the reader holds behind it.
fn replied(body: &[u8]) -> (Result<Option<Vec<u8>>, String>, Vec<u8>) {
    let mut stream = format!("{ID} blob {}\n", body.len()).into_bytes();
    stream.extend_from_slice(body);
    stream.extend_from_slice(b"\nnext");
    let mut replies = Cursor::new(stream);
    let found = reply(&mut replies, ID);
    let mut rest = Vec::new();
    replies.read_to_end(&mut rest).expect("a cursor reads");
    (found, rest)
}

#[test]
fn a_reply_is_read_whole_at_each_size_around_the_sniffed_prefix() {
    for size in [0, 1, SNIFFED - 1, SNIFFED, SNIFFED + 1, 3 * SNIFFED + 7] {
        let body = vec![b'a'; size];
        assert_eq!(replied(&body), (Ok(Some(body)), b"next".to_vec()), "{size}");
    }
}

#[test]
fn a_nul_in_the_sniffed_prefix_drops_the_object_and_a_later_one_keeps_it() {
    let mut body = vec![b'a'; 3 * SNIFFED];
    body[SNIFFED] = 0;
    assert_eq!(replied(&body), (Ok(Some(body.clone())), b"next".to_vec()));
    body[SNIFFED - 1] = 0;
    assert_eq!(replied(&body), (Ok(None), b"next".to_vec()));
    let short = [b"a\0".as_slice(), &vec![b'a'; 20]].concat();
    assert_eq!(replied(&short), (Ok(None), b"next".to_vec()));
}

/// `listed` runs `entries` over a commit against a stand-in whose `ls-tree` writes `listing`.
fn listed(listing: &str) -> Result<Vec<Vec<u8>>, String> {
    let script = format!("ID={ID}\n{listing}");
    let mode = Mode::Commit(ID.to_owned());
    entries(&git(&script), &mode).map(|listed| listed.into_iter().map(|e| e.path).collect())
}

#[test]
fn a_listing_holds_whole_records_of_the_forms_git_writes() {
    let whole = r#"printf '100644 blob %s\ta.txt\000120000 blob %s\tlink\000160000 commit %s\tsub\000100755 blob %s\tb\tc\000' "$ID" "$ID" "$ID" "$ID""#;
    assert_eq!(listed(whole), Ok(vec![b"a.txt".to_vec(), b"b\tc".to_vec()]));
    assert_eq!(listed("true"), Ok(Vec::new()));
    for (case, listing) in [
        (
            "a last record with no NUL",
            r#"printf '100644 blob %s\ta.txt\000100644 blob %s\tb.txt' "$ID" "$ID""#,
        ),
        (
            "an empty record",
            r#"printf '100644 blob %s\ta.txt\000\000' "$ID""#,
        ),
        (
            "a regular mode beside a commit",
            r#"printf '100644 commit %s\ta.txt\000' "$ID""#,
        ),
        (
            "a mode Git does not write",
            r#"printf '100600 blob %s\ta.txt\000' "$ID""#,
        ),
        (
            "an object ID of another form",
            r#"printf '100644 blob %s\ta.txt\000' "${ID}x""#,
        ),
        (
            "a record with no path",
            r#"printf '100644 blob %s\t\000' "$ID""#,
        ),
        (
            "a record with no tab",
            r#"printf '100644 blob %s a.txt\000' "$ID""#,
        ),
    ] {
        let sentence = listed(listing).expect_err(case);
        assert!(sentence.starts_with("git ls-tree "), "{case}: {sentence}");
    }
}
