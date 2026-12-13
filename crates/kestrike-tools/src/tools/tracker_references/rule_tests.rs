//! Cases of the rule. Each reference is built here from its pieces, so this file holds none.

use super::{exempt, found, known, listing};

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
    ];
    for text in whole {
        assert!(lines("src/a.rs", &text).is_empty(), "{text}");
    }
    let wrapped = format!("whose record\n{} admits the holder", hash(1));
    assert_eq!(lines("src/a.rs", &wrapped), [2]);
}

#[test]
fn the_paths_the_rule_leaves_unread_and_the_members_it_passes() {
    let frozen = [b"tools/frozen/".to_vec(), b"tools/pinned.rs".to_vec()];
    for path in [
        "chaos/loop/log.md",
        "crates/kestrike-tools/tests/chaos_recorded/ledger.json",
        "crates/kestrike-tools/tests/chaos_contract_streams/a.rs",
        "tools/frozen/run.rs",
        "tools/pinned.rs",
    ] {
        assert!(exempt(path.as_bytes(), &frozen), "{path}");
    }
    for path in ["tools/other.rs", "tools/pinned.rs.bak", "notes/chaos/a.md"] {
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
    let colours =
        format!("<rect fill=\"{long}\" stroke='{short}' style=\"fill:{short}; stroke: {short}\"/>");
    assert!(lines("docs/assets/logo.svg", &colours).is_empty());
    let prose = format!("<!-- see {long} -->");
    assert_eq!(lines("docs/assets/logo.svg", &prose), [1]);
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
