//! The reader of a release's text takes the one form alone. Each row turns the text written here, and
//! its line is counted by hand.

use super::Release;

/// A release with the format sets of two builds.
const LISTED: &str = "\
wave-release=1
release=41
target=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
configuration=c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1c1
policy=3
colors=2,5
format-set=1
executable-sha256=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
family=ShardRecord reads=1-4 writes=2-3
family=Census reads=4-7 writes=5-5
format-set=1
executable-sha256=fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210
family=ShardRecord reads=0-4 writes=2-3
";

/// What `sha256sum` prints for [`LISTED`].
const SHA256: &str = "ca66a80e6447c2490aff5e761efa194b11a4c1a9f4bb6d4cec4a87a7b52a5829";

fn read(text: &str) -> Result<Release, String> {
    Release::read(text.as_bytes(), "release file").map_err(|why| why.sentence().to_string())
}

fn refused(part: &str) -> Result<Release, String> {
    Err(format!(
        "the release file is no text of a release: {part} is not in its one form and place"
    ))
}

#[test]
fn a_release_s_text_reads_with_its_format_sets_and_without() {
    let listed = Release {
        id: 41,
        target: "0123456789abcdef".repeat(4),
        colors: vec![2, 5],
        sha256: SHA256.to_owned(),
    };
    assert_eq!(read(LISTED), Ok(listed.clone()));
    let bare = Release {
        sha256: "abfe6a5e7bcd453e194011ef1d55c1e7e81a19af495b0ca38c8da7cdf05eb1a3".to_owned(),
        ..listed
    };
    let end = LISTED.find("format-set").expect("the text lists a set");
    assert_eq!(read(&LISTED[..end]), Ok(bare));
}

#[test]
fn a_release_s_text_in_another_form_is_refused_at_its_line() {
    let turned = |from: &str, to: &str| {
        assert!(LISTED.contains(from), "{from:?}");
        LISTED.replacen(from, to, 1)
    };
    let higher = "executable-sha256=fedc";
    let rows = [
        ("another form", turned("release=1", "release=2"), "line 1"),
        ("no text", String::new(), "line 1"),
        ("a leading zero", turned("=41", "=041"), "line 2"),
        ("a sign", turned("=41", "=+41"), "line 2"),
        (
            "an id past 64 bits",
            turned("=41", "=18446744073709551616"),
            "line 2",
        ),
        (
            "an uppercase digit",
            turned("=0123456789a", "=0123456789A"),
            "line 3",
        ),
        ("a short digest", turned("=c1", "="), "line 4"),
        (
            "a policy past 32 bits",
            turned("=3\n", "=4294967296\n"),
            "line 5",
        ),
        ("an absent line", turned("policy=3\n", ""), "line 5"),
        ("no color", turned("=2,5", "="), "line 6"),
        ("a color past 16 bits", turned("=2,5", "=2,65536"), "line 6"),
        ("a space between colors", turned("=2,5", "=2, 5"), "line 6"),
        ("a carriage return", turned("=2,5\n", "=2,5\r\n"), "line 6"),
        (
            "a further line",
            turned("format", "note=1\nformat"),
            "the format set at line 7",
        ),
        (
            "a set with no row",
            turned("family=ShardRecord reads=0-4 writes=2-3\n", ""),
            "the format set at line 11",
        ),
        (
            "a range from high to low",
            turned("4-7", "7-4"),
            "the format set at line 7",
        ),
        (
            "a family twice",
            turned("Census", "ShardRecord"),
            "the format set at line 7",
        ),
        (
            "sets out of order",
            turned(higher, "executable-sha256=0000"),
            "the format set at line 11",
        ),
        (
            "one build twice",
            LISTED.replace(&"fedcba9876543210".repeat(4), &"0123456789abcdef".repeat(4)),
            "the format set at line 11",
        ),
        (
            "no last line feed",
            LISTED.trim_end().to_owned(),
            "the format set at line 11",
        ),
    ];
    for (name, text, part) in rows {
        assert_eq!(read(&text), refused(part), "{name}");
    }
    let untext = |at: usize| {
        let mut bytes = LISTED.as_bytes().to_vec();
        bytes.insert(at, 0xFF);
        Release::read(&bytes, "release file").map_err(|why| why.sentence().to_string())
    };
    assert_eq!(untext(9), refused("line 1"), "a byte of no text");
    assert_eq!(untext(LISTED.len()), refused("line 14"), "it ends the file");
}
