//! Cases of the rule. Each reference is built here from its pieces, so this file holds none.

use super::{Tail, exempt, found, known, listing, read, stretches};
use crate::text::Text;

/// A `#` in front of `number`.
fn hash(number: u32) -> String {
    format!("{}{number}", '#')
}

/// The tracker word `head` and `tail` make, so the word stands whole in no line of this file.
fn word(head: &str, tail: &str) -> String {
    [head, tail].concat()
}

fn lines(path: &str, text: &str) -> Vec<usize> {
    found(path.as_bytes(), text.as_bytes())
        .into_iter()
        .map(|(line, _)| line)
        .collect()
}

fn reported(text: &str) -> bool {
    !lines("src/a.rs", text).is_empty()
}

#[test]
fn each_form_of_a_reference_is_reported() {
    let (issue, ticket) = (word("iss", "ue"), word("tic", "ket"));
    let request = word("pull req", "uest");
    let review = word("P", "R");
    let rows = [
        format!("// fixed in {}", hash(1193)),
        format!("  \"owner\": \"{}\",", hash(1193)),
        format!("the rows of M0-5 ({}) cite it", hash(1193)),
        format!("see {issue} 1193 for the cause"),
        format!("as {request} 2117 lists"),
        format!("merged with {review} 12"),
        format!("merged with {review}{}", hash(12)),
        format!("{issue}{}", hash(1193)),
        format!("the {ticket} 813 unit"),
        format!("blotter {issue} of the earlier tracker"),
        format!("owner/repository{} build 12", hash(1193)),
        format!("https://github.com/owner/repository/{issue}s/31"),
        format!(
            "https://github.com/owner/repository/{}/31",
            word("pu", "ll")
        ),
        format!("  \"{}\": 2327,", word("pull_req", "uest")),
        format!("  \"{issue}\": \"{}\",", hash(142)),
        format!("x, {} and y", hash(1193)),
        format!("fixed in v6, {}", hash(2652)),
        format!("see [the note], {}", hash(1193)),
        format!("closes {}, {} and {}", hash(12), hash(13), hash(14)),
        format!("{}; the rest", hash(1193)),
        format!("ends in {};", hash(12)),
        format!("the writer: {}c, which is on this base", hash(1446)),
        format!("belongs to\\n{} and no case", hash(123)),
        format!("{} some words follow", hash(12)),
        format!("Report {}", hash(1193)),
        format!("Report {}", hash(123)),
        format!("\"decode\": \"DMB {}\"", hash(123)),
        format!("PASS {}: a checker", hash(123)),
        format!("a label {}c of the work", hash(144)),
        format!("{};then rebuild", hash(1193)),
        format!("merged with {review}: 12"),
        format!("the log\\n{review} 12 follows"),
        format!("the log\\n{issue} 1193 follows"),
        format!("{review} 1446c lists it"),
        format!("owner/repository{}c build", hash(1446)),
        format!("kestrike{} holds it", hash(2652)),
        format!("as {} 2117 lists", word("merge req", "uest")),
        format!("the {issue}s 12 and 13"),
        format!("blotter {request} of the earlier tracker"),
        format!("blotter {review} of the earlier tracker"),
        format!("fixed in v5 and v6, {}", hash(31)),
        format!("H1 and H2, {}", hash(31)),
        format!("see [the note, {}] for details", hash(31)),
        format!("after svc {}.", hash(31)),
        format!("the hint {} holds", hash(31)),
        format!("{} fix_network", hash(31)),
        format!("{{{}}} in prose", hash(12)),
        format!("see [the plan]({}) for it", hash(1193)),
        format!("a heading {}-install in prose", hash(2)),
        format!("{} main /src/main.rs:5:10", hash(123)),
        format!("{} see (the note) at noon", hash(12)),
        format!("the {ticket}: 813 unit"),
        format!("the log\\tblotter {issue} follows"),
        format!("{review} 144c lists it"),
        format!("blotter{} holds it", hash(31)),
        format!(
            "[setup](kestrike{}-install) and kestrike{}",
            hash(2),
            hash(31)
        ),
        format!("  \"{issue}\": \"429 Too Many Requests\","),
    ];
    for row in rows {
        assert!(reported(&row), "{row}");
    }
}

#[test]
fn a_number_sign_that_names_no_tracker_item_passes() {
    let rows = [
        "    \"ext v8.16b, v8.16b, v8.16b, #8\\n\",".to_owned(),
        "    \"add {pair}, {data}, #992\",".to_owned(),
        "    gather_a!(\"[{data}, #32]\", \"[{keys}, #64]\", \"\"),".to_owned(),
        "    \"orr v0.4s, #0x1, lsl #8\"".to_owned(),
        "    \"ccmp x4, #0, #0, al\"".to_owned(),
        "    \"lsr {len:w}, {len:w}, #3\",".to_owned(),
        "    \"ld1 {{v4.16b, v5.16b, v6.16b, v7.16b}}, [{data}], #64\",".to_owned(),
        "    \"movi v3.16b, #0\",".to_owned(),
        "    \"hlt #0\",".to_owned(),
        "    \"msr daifset, #2\",".to_owned(),
        "    \"LSL X0, X1, #3\",".to_owned(),
        "    \"cmeq v0.16b, v1.16b, #0\",".to_owned(),
        "    \"ld2 {v0.16b, v1.16b}, [x0], #32\",".to_owned(),
        "    \"add x0, x1, w2, uxtw #2\",".to_owned(),
        "    \"ubfm x0, x1, #8, #15\",".to_owned(),
        "    \"urshr v0.4s, v1.4s, #7\",".to_owned(),
        "    \"prfm #0, [x0]\",".to_owned(),
        "    \"hint #34\",".to_owned(),
        "    \"dmb #11\",".to_owned(),
        " 111a314:\tsub\tsp, sp, #32".to_owned(),
        "[ \"${#1}\" -gt 0 ] && echo \"${#12}\"".to_owned(),
        "[x](#2-install) and [y](agents/ci.md#3-results)".to_owned(),
        "[x](../ci.md#1-lanes) and [y](docs/DECISIONS.md#2026-12-10)".to_owned(),
        " #2 main /src/main.rs:5:10".to_owned(),
        " #1 pthread_mutex_lock <null> (libtsan.so.2+0x4f2ba)".to_owned(),
        " #3 start_thread nptl/pthread_create.c:447".to_owned(),
        "#1 main () at x.c:3".to_owned(),
        "Report #12 and PASS #12: both of two digits".to_owned(),
        "\"pr\": 7, \"pr\": 39".to_owned(),
        "Found an issue\\n6 states generated".to_owned(),
        "#0 main (argc=1, argv=0x7ffc) at main.c:10".to_owned(),
        "[setup](kestrike#2-install) and [x](blotter#2-install)".to_owned(),
        format!("{} 14c lists it", word("P", "R")),
        format!("{} 0144c lists it", word("P", "R")),
        format!("{} 1446C lists it", word("P", "R")),
        "kestrike#1446C and owner/repository#1446C and #1446C".to_owned(),
        "takes Report #1 and bumps; Reports #1 and #2 repeat the check".to_owned(),
        "the holder at Report #2;".to_owned(),
        "    \"#0 std::sync::poison::mutex::Mutex::lock\"".to_owned(),
        format!("    \"{} spdk_sys_rte_pktmbuf_free\".into(),", hash(0)),
        "    \"#1 0x55d0 in main\"".to_owned(),
        "    \"#2 NEW cov: 3\"".to_owned(),
        "the log \\n#2 NEW cov: 3 ends".to_owned(),
        "its Ed25519 key in PKCS #8".to_owned(),
        "Linux host 6.1 #1 SMP PREEMPT".to_owned(),
        "a sequence element #0 holds".to_owned(),
        "\"decode\": \"DMB #4\"".to_owned(),
        "\\nPASS #0: SanyParser".to_owned(),
        "<R>&amp;lt; &#38;amp; &amp;#65; &#x26;#x41;</R>".to_owned(),
        "| page | x | [#91;x |".to_owned(),
        "    \"#10.0.1.5/24\",".to_owned(),
        "path+file:///work/other#0.1.0".to_owned(),
        "path+file:///work/crates/kestrike#0.1.0".to_owned(),
        "the 12 issues below own the work, and 3 tickets wait".to_owned(),
        "let issues = 0;".to_owned(),
        "format!(\"{:#010x} {value:#06x}\")".to_owned(),
        "[\"#1a\", false], [\"#12a\", false]".to_owned(),
        "key shard#7 of the table".to_owned(),
        format!("\"{}\": \"store-qualification\",", word("iss", "ue")),
    ];
    for row in rows {
        assert!(!reported(&row), "{row}");
    }
}

#[test]
fn a_reference_split_over_two_adjacent_lines_is_reported_at_the_second() {
    let (issue, ticket) = (word("iss", "ue"), word("tic", "ket"));
    let split = [
        "the body of pull \\\nrequest 12, which".to_owned(),
        format!("// see {issue}\n// 1193 for the cause"),
        format!("  \"{}\":\n    2327,", word("pull_req", "uest")),
        format!("  \"{issue}\":\n    142,"),
        format!("  \"{}\"\n    : 2327,", word("pull_req", "uest")),
        format!("// see {issue}\n// 1193. The cause"),
        format!("(see {issue}\n1193) for the cause"),
        format!("the {ticket}\n2117)"),
        "the body of pull\nrequest 31.".to_owned(),
        format!("> see {issue}\n> 1193 for the cause"),
        format!("\\* see {issue}\n\\* 1193 holds"),
        format!("Reports {}\n{} repeat", hash(1), hash(2)),
        format!("whose Report\n{} admits", hash(123)),
        format!("merged with {}:\n12, which", word("P", "R")),
        format!("merged with {}\n: 12, which", word("P", "R")),
        format!("the {ticket}:\n813 unit"),
        format!("the {issue}:\n12 rows"),
        format!("a row\\t{}:\n    2327,", word("pull_req", "uest")),
        format!("the {ticket}\n123. names the unit"),
        format!("the {ticket}\n2.names the unit"),
        format!("the {ticket}\n2. "),
        "the body of pull\nrequest 2. It names".to_owned(),
        format!(
            "Reports\n{} and {} and {} repeat",
            hash(1),
            hash(2),
            hash(3)
        ),
        format!("Reports\n{} and {} repeat", hash(1), hash(123)),
    ];
    for text in split {
        assert_eq!(lines("src/a.rs", &text), [2], "{text}");
    }
    let whole = [
        "as the pull request\n\n12 rows hold".to_owned(),
        "a wrapped pull\n12 rows hold".to_owned(),
        format!("the {ticket}\n2. names the unit"),
        format!("the {ticket}\n2) names the unit"),
        format!("the {issue}\n2026-12-11 is the date"),
        format!("  \"{issue}\":\n    \"store-qualification\","),
        format!("whose Report\n{} admits the holder", hash(1)),
        format!("/// rows at Report #1 and Report\n/// {}, refuses", hash(2)),
        format!("Reports {} and\n{} repeat", hash(1), hash(2)),
        format!("Reports {}\nand {} repeat", hash(1), hash(2)),
        format!("> whose Report\n> {} admits", hash(1)),
        format!("# whose Report\n# {} admits", hash(1)),
        format!("the {issue}\nrequests 2 approvals"),
        format!("  \"{issue}\"\n    : \"store-qualification\","),
        format!("Reports\n{} and {} repeat", hash(1), hash(2)),
        format!("/// the Reports\n/// {} or {} repeat", hash(1), hash(2)),
        format!("merged with {}:\n: 12, which", word("P", "R")),
        "  \"pr\":\n    7,".to_owned(),
    ];
    for text in whole {
        assert!(lines("src/a.rs", &text).is_empty(), "{text}");
    }
    let wrapped = format!("whose record\n{} admits the holder", hash(1));
    assert_eq!(lines("src/a.rs", &wrapped), [2]);
}

#[test]
fn the_paths_the_rule_leaves_unread_and_the_members_it_passes() {
    let frozen = [
        "tools/frozen/",
        "tools/pinned.rs",
        "tools/bare",
        "tools/slashes///",
        "/",
    ]
    .map(Text::from);
    for path in [
        "chaos/READINESS.md",
        "chaos/ledger.json",
        "chaos/receipts/fences/a.json",
        "chaos/runs/upload-live/run.json",
        "chaos/tests/README.md",
        "crates/kestrike-tools/tests/chaos_recorded/ledger.json",
        "crates/kestrike-tools/tests/chaos_contract_streams/a.rs",
        "tools/frozen/run.rs",
        "tools/pinned.rs",
        "tools/bare/run.rs",
        "tools/slashes/run.rs",
    ] {
        assert!(exempt(path.as_bytes(), &frozen), "{path}");
    }
    for path in [
        "tools/other.rs",
        "tools/pinned.rs.bak",
        "notes/chaos/runs/a.md",
        "notes/chaos/ledger.json",
        "chaos/loop/log.md",
        "chaos/interview.md",
        "chaos/survey.md",
        "chaos/project.yaml",
        "chaos/approval-policy.md",
        "chaos/ledger.json.bak",
        "chaos/ledger.json/notes.md",
        "chaos/READINESS.md/notes.md",
        "chaos/runs",
        "chaos/runs-old/run.json",
        "chaos/receipts.md",
        "crates/kestrike-tools/tests/agent_hooks.rs",
        "crates/kestrike-tools/tests/chaos_recorded.rs",
        "crates/kestrike-tools/tests/chaos_recorded_old/ledger.json",
        "crates/kestrike-tools/tests/chaos_contract_streams.rs",
        "crates/kestrike-tools/tests/chaos_contract_streams_old/a.rs",
        "tools/bare-old/run.rs",
    ] {
        assert!(!exempt(path.as_bytes(), &frozen), "{path}");
    }

    let row = format!("        {}: 225,", word("iss", "ue"));
    let supervisor = "crates/campaign-supervisor/src/campaign/known.rs";
    assert!(known(supervisor.as_bytes()));
    assert!(lines(supervisor, &row).is_empty());
    assert_eq!(lines("src/a.rs", &row), [1]);
    let member = format!("  \"{}\": 2327,", word("pull_req", "uest"));
    assert_eq!(lines(supervisor, &member), [1]);
    assert_eq!(lines(supervisor, &format!("// see {}", hash(12))), [1]);

    let listed = "crates/kestrike-tools/tests/scan_tag_compare/replay_recorded.json";
    let target = format!("a transfer at 0x10 to {}, which names", hash(0));
    assert!(listing(listed.as_bytes()));
    assert!(lines(listed, &target).is_empty());
    assert_eq!(lines("src/a.json", &target), [1]);
    let worded = format!("the {} 12 of the listing", word("iss", "ue"));
    assert_eq!(lines(listed, &worded), [1]);
}

#[test]
fn a_colour_of_an_svg_file_passes_and_the_same_token_in_its_prose_fails() {
    let (long, short) = (hash(514_243).replace('_', ""), hash(123));
    let colours = format!(
        "<rect fill=\"{long}\" stroke='{short}' style=\"fill:{short}; stop-color: {short}\"/>"
    );
    assert!(lines("docs/assets/logo.svg", &colours).is_empty());
    for prose in [
        format!("<!-- see {long} -->"),
        format!("<!-- see: {long} -->"),
        format!("<!-- fill: {short} -->"),
        format!("<!-- <rect fill=\"{short}\"/> -->"),
        format!("<text aria-label=\"{short}\"/>"),
        format!("<text aria-label=\"fill: {short}\"/>"),
        format!("<rect data-fill=\"{short}\"/>"),
        format!("<rect fill=\"{}\"/>", hash(12345)),
    ] {
        assert_eq!(lines("docs/assets/logo.svg", &prose), [1], "{prose}");
    }
    assert_eq!(lines("docs/assets/logo.md", &colours), [1]);
}

#[test]
fn a_file_with_an_early_nul_byte_is_unread_and_a_later_one_is_read() {
    let reference = format!("see {}\n", hash(7));
    let early = [b"\0 ".as_slice(), reference.as_bytes()].concat();
    assert!(found(b"a.bin", &early).is_empty());
    let mut late = vec![b'a'; 8000];
    late.extend_from_slice(b"\n\0\n");
    late.extend_from_slice(reference.as_bytes());
    assert_eq!(found(b"a.txt", &late).len(), 1);
}

#[test]
fn a_finding_names_its_line_and_its_fragments() {
    let text = format!("clean\nsee {} and {}\r\nclean\n", hash(12), hash(13));
    assert_eq!(
        found(b"a.md", text.as_bytes()),
        [(2, vec![hash(12), hash(13)])]
    );
}

#[test]
fn a_fragment_is_the_reference_alone() {
    let review = word("P", "R");
    let found = |text: &str| found(b"a.md", text.as_bytes());
    let coloned = format!("merged with {review}: 12");
    assert_eq!(found(&coloned), [(1, vec![format!("{review}: 12")])]);
    let escaped = format!("the log\\n{review} 12 follows");
    assert_eq!(found(&escaped), [(1, vec![format!("{review} 12")])]);
    let labelled = format!("{review} 1446c and {review} 1446C");
    assert_eq!(found(&labelled), [(1, vec![format!("{review} 1446c")])]);
    let link = format!(
        "[setup](kestrike{}-install) and kestrike{}",
        hash(2),
        hash(31)
    );
    assert_eq!(found(&link), [(1, vec![format!("kestrike{}", hash(31))])]);
}

/// The parts of a made unit: what stands in front of a tracker word, the word, what joins it to
/// a number, the number or the second word, and what stands behind. The parts hold each byte a
/// pattern reads between a word and its number and bytes that no pattern reads.
struct Parts {
    leads: Vec<String>,
    words: Vec<String>,
    joints: Vec<String>,
    numbers: Vec<String>,
    trails: Vec<String>,
}

fn parts() -> Parts {
    fn owned(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|&part| part.to_owned()).collect()
    }
    let mut words: Vec<String> = [
        ("iss", "ue"),
        ("Iss", "ues"),
        ("pull req", "uest"),
        ("pull-req", "uests"),
        ("pull_req", "uest"),
        ("P", "R"),
        ("pr", "s"),
        ("tic", "ket"),
        ("merge req", "uest"),
        ("blot", "ter"),
        ("kest", "rike"),
        ("github.com/owner/name/iss", "ues"),
        ("github.com/owner/name/pu", "ll"),
        ("i\u{17f}\u{17f}", "ue"),
        ("tic\u{212a}", "et"),
        ("Rep", "ort"),
        ("owner/na", "me"),
        ("a_b.c-d", "/e"),
    ]
    .iter()
    .map(|(head, tail)| word(head, tail))
    .collect();
    words.push(String::new());
    let mut numbers = owned(&["12", "1193", "1446c", "0", "7.5", "x"]);
    numbers.extend([12, 1193].map(hash));
    numbers.extend([word("iss", "ue"), word("P", "Rs")]);
    Parts {
        leads: owned(&[
            "", " ", "(", ",", "\"", "'", "\\n", "\\t", "x", "/", "see ", "- ", "\u{e9}", "[",
        ]),
        words,
        joints: owned(&[
            "", " ", "  ", "\t", "#", " #", "# ", ":", ": ", " : ", ":#", "=", " = ", "\":",
            "\": ", "\\\": ", "\": \"#", "-", "_", "/", ".", ",", ";", "(", "\u{a0}", "\u{2028}",
        ]),
        numbers,
        trails: owned(&[
            "", " ", ",", ")", ".", ";", "a", "_", "-", "/x", "\"", " and ", "\u{e9}", "]", "|",
        ]),
    }
}

/// Each fragment of a line stands inside one seeded stretch of the line: over made lines, the
/// patterns read over the line's stretches return the fragments they return read over the whole
/// line, in the same order. A stretch cut at a byte a pattern reads, such as `"`, `:` or `-`, a
/// seed that leaves out a word of a pattern, and a stretch dropped for a word written with a
/// letter outside ASCII, which a pattern that ignores case reads, each lose a fragment here.
#[test]
fn the_seeded_stretches_of_a_line_hold_each_fragment_of_the_line() {
    let parts = parts();
    let mut state: u64 = 7;
    let mut below = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).expect("31 bits") % bound
    };
    let (mut holding, mut cut) = (0, 0);
    for _ in 0..20_000 {
        let mut line = String::new();
        for _ in 0..1 + below(3) {
            for part in [
                &parts.leads,
                &parts.words,
                &parts.joints,
                &parts.numbers,
                &parts.trails,
            ] {
                line.push_str(&part[below(part.len())]);
            }
        }
        let whole = 0..line.len();
        let last = Tail::default();
        let expected = read(b"src/a.rs", &last, &line, &[whole]);
        let stretches = stretches(&line);
        assert_eq!(
            read(b"src/a.rs", &last, &line, &stretches),
            expected,
            "{line:?}"
        );
        holding += usize::from(!expected.is_empty());
        cut += usize::from(stretches.len() > 1);
    }
    assert!(
        holding > 5000 && cut > 2000,
        "{holding} lines hold a fragment, {cut} are cut"
    );
}
