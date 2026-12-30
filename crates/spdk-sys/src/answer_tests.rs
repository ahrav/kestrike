//! Cases of the reader of `pkg-config`'s answers, the tools crate's
//! `src/tools/native_install/reader.rs`: each row of the table of an
//! answer over written answers, the list of the queries, and the start of the queries over the
//! install the crate was built against and over an empty metadata directory.
//!
//! A row's case gives [`checked`] a query, an exit status, what the process wrote to standard
//! error and the answer's bytes, and compares the words or the refusal, which names the query,
//! what the answer held and the row. The cases that run the compiled build script over a
//! stand-in `pkg-config` and over stand-in installs stand in `select_tests`.

use std::ffi::OsStr;
use std::string::{String, ToString};
use std::vec::Vec;

use crate::answer::{ANSWER_BYTES_MAX, BUILD, Holds, LANE, Query, asked, checked, listed};

/// The refusal of `query` for `what` under the row `row`, as the reader words it.
fn refusal(query: &Query, what: &str, row: &str) -> String {
    std::format!(
        "pkg-config {} {what} (row {row} of the table of an answer in \
         crates/kestrike-tools/src/tools/native_install/reader.rs)",
        query.words.join(" ")
    )
}

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
}

/// The flags query, whose answer is any count of words, and the prefix query, whose answer is one.
const FLAGS: &Query = &BUILD[3];
const PREFIX: &Query = &BUILD[2];

/// The lists hold the eight queries of the build in the order `metadata::answers` takes them and
/// the lane's two, with what each answer holds; [`listed`] finds a query by its whole arguments
/// and refuses every other by the arguments it was given.
#[test]
fn the_reader_lists_the_build_s_eight_queries_and_the_lane_s_two() {
    let build: [(&[&str], Holds); 8] = [
        (&["--variable=libdir", "libdpdk"], Holds::Directory),
        (&["--variable=includedir", "libdpdk"], Holds::Directory),
        (&["--variable=prefix", "libdpdk"], Holds::Word),
        (
            &["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk"],
            Holds::Words,
        ),
        (
            &[
                "--static",
                "--libs",
                "spdk_nvme",
                "spdk_env_dpdk",
                "spdk_syslibs",
            ],
            Holds::Words,
        ),
        (&["--static", "--libs", "libdpdk"], Holds::Words),
        (&["--libs-only-L", "spdk_nvme"], Holds::Words),
        (&["--libs-only-L", "spdk_env_dpdk"], Holds::Words),
    ];
    let lane: [(&[&str], Holds); 2] = [
        (&["--print-errors", "--exists", "libdpdk"], Holds::Status),
        (&["--modversion", "libdpdk"], Holds::Word),
    ];
    assert_eq!(BUILD.map(|query| (query.words, query.holds)), build);
    assert_eq!(LANE.map(|query| (query.words, query.holds)), lane);
    for query in BUILD.iter().chain(&LANE) {
        assert_eq!(listed(query.words), Ok(query));
    }
    for other in [
        &["--cflags", "libdpdk"][..],
        &["--cflags", "libdpdk", "spdk_nvme", "spdk_env_dpdk", "-x"],
        &["--variable=prefix", "spdk_nvme"],
        &["--exists", "libdpdk"],
    ] {
        let unlisted = std::format!(
            "pkg-config {} is no query of the reader (row A1 of the table of an answer in \
             crates/kestrike-tools/src/tools/native_install/reader.rs)",
            other.join(" ")
        );
        assert_eq!(listed(other), Err(unlisted));
    }
}

/// Rows A3 to A6 over written answers of a status of 0. Spaces part an answer's words, several
/// as one and at either end, and an answer of its line feed alone holds no word. A query of one
/// value is refused with no word and with two. An answer that ends in no line feed, an empty one
/// among them, is refused. For every value of a byte between two letters, the answer gives one
/// word where the byte is 0x21 to 0x7E and no backslash, two words for the space, and for every
/// other value the refusal that names the byte and its offset: a second line feed among them,
/// also where it stands directly ahead of the last.
/// The first byte outside the form decides, as in the texts that join the sanitizer's library to
/// a word by a tab, a line feed, a no-break space or a carriage return, in a path with a byte
/// that is no UTF-8, in a flag with an escaped space and behind a NUL byte.
#[test]
fn an_answer_gives_its_words_inside_the_table_s_form_and_is_refused_outside_it_by_its_row() {
    let taken = |query: &Query, printed: &[u8]| checked(query, Some(0), b"", printed);
    let flags = b"-I/opt/spdk/include -include rte_config.h  -mcpu=neoverse-v2 \n";
    let four = [
        "-I/opt/spdk/include",
        "-include",
        "rte_config.h",
        "-mcpu=neoverse-v2",
    ];
    assert_eq!(taken(FLAGS, flags), Ok(words(&four)));
    for none in [&b"\n"[..], b"  \n"] {
        assert_eq!(taken(FLAGS, none), Ok(words(&[])));
    }
    for one in [&b"/opt/spdk\n"[..], b" /opt/spdk \n"] {
        assert_eq!(taken(PREFIX, one), Ok(words(&["/opt/spdk"])));
    }
    for (printed, count) in [(&b"\n"[..], 0), (b"/opt/sp dk\n", 2)] {
        let what = std::format!("answered {count} words where the query has one value");
        assert_eq!(taken(PREFIX, printed), Err(refusal(PREFIX, &what, "A6")));
    }
    for printed in [&b""[..], b"/opt/spdk", b"/opt/spdk\n "] {
        for query in [FLAGS, PREFIX] {
            let unended = refusal(query, "answered no line feed as its last byte", "A3");
            assert_eq!(taken(query, printed), Err(unended), "{printed:?}");
        }
    }
    let outside = |byte: &str, at: usize| {
        let what = std::format!(
            "answered the byte {byte} at offset {at}, which is neither a space nor a byte of a \
             word, 0x21 to 0x7e without the backslash"
        );
        Err(refusal(FLAGS, &what, "A4"))
    };
    for byte in 0..=u8::MAX {
        let printed = [b'a', byte, b'c', b'\n'];
        let expected = match byte {
            b' ' => Ok(words(&["a", "c"])),
            0x21..=0x5b | 0x5d..=0x7e => Ok(words(&[std::str::from_utf8(&printed[..3]).unwrap()])),
            _ => outside(&std::format!("0x{byte:02x}"), 1),
        };
        assert_eq!(taken(FLAGS, &printed), expected, "{byte:#04x}");
    }
    for (printed, byte, at) in [
        (&b"-lm\t-lasan\n"[..], "0x09", 3),
        (b"-lm\n-lasan\n", "0x0a", 3),
        (b"/opt/spdk\n\n", "0x0a", 9),
        ("-lm\u{a0}-lasan -lc\n".as_bytes(), "0xc2", 3),
        (b"-lasan\r\n", "0x0d", 6),
        (b"\t-lasan\n", "0x09", 0),
        (b"-L/opt/sp\xffdk/lib\n", "0xff", 9),
        (b"-DNOTE=a\\ b\n", "0x5c", 8),
        (b"-DX\0 -DY\n", "0x00", 3),
    ] {
        assert_eq!(taken(FLAGS, printed), outside(byte, at), "{printed:?}");
    }
}

/// Row A7 over written answers of a status of 0. The library directory and the include root are
/// each one word that opens with a slash, also between spaces. A word that opens with another
/// byte is a relative path, which the build, the lane and the digest script would each resolve
/// from a working directory of its own: it is refused by its query, the word and the row. Row A6
/// stands ahead of the row, so an answer of no word and one of two relative words are refused by
/// their count. The prefix and the DPDK release stay queries of one word of any first byte.
#[test]
fn a_directory_variable_answers_one_word_that_opens_with_a_slash() {
    let taken = |query: &Query, printed: &str| checked(query, Some(0), b"", printed.as_bytes());
    for (query, absolute) in [
        (&BUILD[0], "/opt/spdk/lib"),
        (&BUILD[1], "/opt/spdk/include"),
    ] {
        assert_eq!(
            taken(query, &std::format!(" {absolute} \n")),
            Ok(words(&[absolute]))
        );
        for relative in ["lib", "./lib", "../spdk/lib", "opt/spdk/lib", "~/lib"] {
            let what = std::format!(
                "answered the word `{relative}`, which opens with no slash where the query has a \
                 directory"
            );
            assert_eq!(
                taken(query, &std::format!("{relative}\n")),
                Err(refusal(query, &what, "A7"))
            );
        }
        for (printed, count) in [("\n", 0), ("lib include\n", 2)] {
            let what = std::format!("answered {count} words where the query has one value");
            assert_eq!(taken(query, printed), Err(refusal(query, &what, "A6")));
        }
    }
    for (query, word) in [(PREFIX, "opt/spdk"), (&LANE[1], "25.03.0")] {
        assert_eq!(taken(query, &std::format!("{word}\n")), Ok(words(&[word])));
    }
}

/// Rows A1 and A2 stand ahead of the answer's bytes. A query that exits with another status than
/// 0 is refused by that status whatever it answered, with what it wrote to standard error on the
/// refusal's one line, and with nothing behind the row where it wrote nothing; one that a signal
/// ended is refused as such. The lane's `--exists` query answers by its status alone: at status 0
/// it gives no word whatever the process printed, a text above the bound among it, and at another
/// status its refusal by that status. An answer
/// of the bound's bytes gives its word, and one of a byte more is refused by the bound, also
/// where the process did not exit 0, as a process ends that the closed pipe stopped. Standard
/// error has the same bound: a process that wrote a byte more to it and did not exit 0 is refused
/// by the bound and that stream's name in the place of its status, one that exits 0 gives its
/// answer, and at the bound's bytes the refusal is the status's.
#[test]
fn a_failed_query_and_an_answer_above_the_bound_are_refused_ahead_of_the_answer_s_bytes() {
    let said = b"Package libdpdk was not found in the pkg-config search path.\nPerhaps you \
                 should add\tit\n";
    let failed = refusal(FLAGS, "ended with status 1", "A1");
    let told = ": Package libdpdk was not found in the pkg-config search path. Perhaps you should \
                add it";
    assert_eq!(
        checked(FLAGS, Some(1), said, b"-I/opt/spdk/include \n"),
        Err(failed + told)
    );
    assert_eq!(
        checked(PREFIX, Some(1), b"", b""),
        Err(refusal(PREFIX, "ended with status 1", "A1"))
    );
    assert_eq!(
        checked(FLAGS, None, b"", b"-I/opt/spdk/include \n"),
        Err(refusal(FLAGS, "was ended by a signal", "A1"))
    );
    let exists = &LANE[0];
    for printed in [&b""[..], b"25.03.0\n", b"\xff"] {
        assert_eq!(checked(exists, Some(0), b"", printed), Ok(words(&[])));
    }
    assert_eq!(
        checked(exists, Some(1), b"gone\n", b""),
        Err(refusal(exists, "ended with status 1", "A1") + ": gone")
    );
    assert_eq!(ANSWER_BYTES_MAX, 65_536);
    let mut long = std::vec![b'a'; ANSWER_BYTES_MAX - 1];
    long.push(b'\n');
    let word = checked(FLAGS, Some(0), b"", &long).unwrap();
    assert_eq!(word, ["a".repeat(ANSWER_BYTES_MAX - 1)]);
    long.insert(0, b'a');
    let above = refusal(FLAGS, "answered more than 65536 bytes", "A2");
    assert_eq!(checked(FLAGS, Some(0), b"", &long), Err(above.clone()));
    assert_eq!(checked(FLAGS, None, b"", &long), Err(above));
    assert_eq!(checked(exists, Some(0), b"", &long), Ok(words(&[])));
    assert_eq!(
        checked(exists, Some(1), b"gone\n", &long),
        Err(refusal(exists, "ended with status 1", "A1") + ": gone")
    );
    let loud = std::vec![b'e'; ANSWER_BYTES_MAX + 1];
    let closed = refusal(
        PREFIX,
        "wrote more than 65536 bytes to standard error, which the reader closes at that bound, \
         and did not exit 0",
        "A2",
    );
    assert_eq!(checked(PREFIX, None, &loud, b""), Err(closed.clone()));
    assert_eq!(checked(PREFIX, Some(1), &loud, b"/opt/spdk\n"), Err(closed));
    assert_eq!(
        checked(PREFIX, Some(0), &loud, b"/opt/spdk\n"),
        Ok(words(&["/opt/spdk"]))
    );
    let signal = refusal(PREFIX, "was ended by a signal", "A1") + ": eee";
    let within = checked(PREFIX, None, &loud[1..], b"").unwrap_err();
    assert!(within.starts_with(&signal), "{:?}", within.get(..200));
}

/// The reader starts `pkg-config` over the metadata the crate was built against: each variable
/// of libdpdk is one word, an absolute path, the flags open with the include root, the lane's
/// `--exists` gives no word and its `--modversion` the pinned DPDK release. Over an empty
/// directory every query of both lists is refused by its own name and its exit status.
#[test]
fn the_reader_asks_the_install_s_metadata_and_refuses_each_query_over_an_empty_directory() {
    let metadata = crate::select_tests::install_metadata();
    let [libdir, includedir, prefix, cflags, ..] = asked(&metadata, &BUILD);
    let paths = [libdir, includedir, prefix].map(Result::unwrap);
    for path in &paths {
        assert!(path.len() == 1 && path[0].starts_with('/'), "{path:?}");
    }
    let root = std::format!("-I{}", paths[1][0]);
    assert_eq!(cflags.unwrap().first(), Some(&root));
    assert_eq!(
        asked(&metadata, &LANE),
        [Ok(words(&[])), Ok(words(&["25.03.0"]))]
    );
    let empty = crate::generators_tests::scratch("answer-empty");
    let refused = |query: &Query, answer: Result<Vec<String>, String>| {
        let named = refusal(query, "ended with status 1", "A1");
        assert!(
            answer.as_ref().is_err_and(|line| line.starts_with(&named)),
            "{answer:?}"
        );
    };
    let path: &OsStr = empty.as_os_str();
    for (query, answer) in BUILD.iter().zip(asked(path, &BUILD)) {
        refused(query, answer);
    }
    for (query, answer) in LANE.iter().zip(asked(path, &LANE)) {
        refused(query, answer);
    }
    std::fs::remove_dir_all(&empty).unwrap();
}
