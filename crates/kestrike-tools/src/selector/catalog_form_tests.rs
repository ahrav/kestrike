use std::ffi::{OsStr, OsString};
use std::path::Path;

use super::{REWRITE, form_problem};
use crate::environ::Environ;
use crate::json;
use crate::paths::tests::Scratch;
use crate::selector::registry::MAX_REGISTRY_DEPTH;
use crate::selector::{CATALOG, Error};

const BASELINE: &str = "0123456789abcdef0123456789abcdef01234567";

/// Four records as the layout writes them. A record's members stand in the order it holds them:
/// `controls` follows `tests` in the first.
const FIRST: &str = r#"    {
      "id": "a-first",
      "property": "P-1",
      "tests": [
        "net::a_case"
      ],
      "controls": []
    }"#;
const SECOND: &str = r#"    {
      "id": "b-second",
      "invariant": "a caf\u00e9 keeps \u2019one\u2019 key",
      "tests": []
    }"#;
const THIRD: &str = r#"    {
      "id": "c-third",
      "tests": []
    }"#;
const FOURTH: &str = r#"    {
      "id": "d-fourth",
      "tests": []
    }"#;

/// A catalog of `records` in the layout, with its final line feed. The layout writes an empty
/// list as `[]` on its member's line.
fn catalog(records: &[&str]) -> String {
    let records = if records.is_empty() {
        "[]".to_owned()
    } else {
        format!("[\n{}\n  ]", records.join(",\n"))
    };
    format!("{{\n  \"baseline\": \"{BASELINE}\",\n  \"records\": {records}\n}}\n")
}

fn formed() -> String {
    catalog(&[FIRST, SECOND, THIRD, FOURTH])
}

/// The instruction that stands beside the line in every refusal that holds it.
const CLEAN_HOME: &str = "run this command with `HOME` set for this invocation to a directory \
                          containing no `.jq`; if you cannot ensure that, do not run it or \
                          install its output";

/// The words of a refusal of the order or of the layout behind what it found. `form_problem` is
/// given no tree, so they end with the text the line is run on.
fn cure() -> String {
    format!(
        "; {CATALOG} holds its records in the order of their ids, each member and each item on a \
         line of its own: write the output of `{REWRITE}` to a separate new file, never onto its \
         own input and with no option that sorts keys, and move that file into the catalog's \
         place once `jq` has exited 0; {CLEAN_HOME}; run the line on the text that was judged \
         and on no other"
    )
}

fn judged(text: &str) -> Option<String> {
    form_problem(text)
        .unwrap_or_else(|error| panic!("the text is judged: {error:?}"))
        .map(|problem| problem.to_string())
}

fn refusal(text: &str) -> String {
    judged(text).unwrap_or_else(|| panic!("the text is refused: {text}"))
}

#[test]
fn a_catalog_in_the_layout_with_its_records_in_the_order_of_their_ids_passes() {
    assert_eq!(judged(&formed()), None);
    assert_eq!(judged(&catalog(&[])), None);
}

/// A tracked path that the tree's attributes do not name.
const UNNAMED: &str = "verification/control-less.json";

/// The rule judges the bytes of the catalog's file, so a checkout must hold the bytes of the
/// committed blob. A Git set to convert line endings writes a text file's lines with `\r\n`, which
/// the rule refuses at line 1 with a line of `jq` that cures nothing, since the blob stands in the
/// form. The tree's attributes take the catalog out of that conversion, leave its `diff` and
/// `merge` attributes as they were, and name no other path. Git answers here by the tree's rules
/// alone: it runs from the checkout's top with no inherited variable of its own, with the global
/// and system configuration read from `/dev/null`, with no system and no user attribute rules,
/// and with the directory of an empty scratch repository in the place of the clone's, whose
/// `info/attributes` would outrank the tree's file. That the tree's attributes name no other
/// path is held on the tree itself: its one attributes file is the one at the top, and that file
/// holds the one line for the catalog's literal path, so a change that adds a line or a second
/// attributes file changes this case in the same commit.
#[test]
fn git_converts_no_line_ending_of_the_catalog_s_file_and_names_no_other_path() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = Scratch::new("selector-catalog-attributes");
    let mut environ: Environ = std::env::vars_os()
        .filter(|(name, _)| !name.to_string_lossy().starts_with("GIT_"))
        .collect();
    for (name, value) in [
        ("GIT_CONFIG_GLOBAL", "/dev/null"),
        ("GIT_CONFIG_SYSTEM", "/dev/null"),
        ("GIT_ATTR_NOSYSTEM", "1"),
    ] {
        environ.push((name.into(), value.into()));
    }
    let git = |args: &[&OsStr]| crate::git::output(&environ, args).expect("git starts");
    let made = git(&["init".as_ref(), "--quiet".as_ref(), scratch.0.as_os_str()]);
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let mut directory = OsString::from("--git-dir=");
    directory.push(scratch.0.join(".git"));
    let mut tree = OsString::from("--work-tree=");
    tree.push(&top);
    let mut args: Vec<&OsStr> = vec!["-C".as_ref(), top.as_os_str(), &directory, &tree];
    args.extend(
        ["-c", "core.attributesFile=/dev/null", "check-attr"]
            .iter()
            .map(OsStr::new),
    );
    args.extend(
        ["text", "diff", "merge", "--", CATALOG, UNNAMED]
            .iter()
            .map(OsStr::new),
    );
    let asked = git(&args);
    let answer = String::from_utf8_lossy(&asked.stdout);
    assert_eq!(
        (
            asked.status.code(),
            String::from_utf8_lossy(&asked.stderr).as_ref()
        ),
        (Some(0), ""),
        "Git answers:\n{answer}"
    );
    for attribute in [
        format!("{CATALOG}: text: unset"),
        format!("{CATALOG}: diff: unspecified"),
        format!("{CATALOG}: merge: unspecified"),
        format!("{UNNAMED}: text: unspecified"),
    ] {
        assert!(
            answer.lines().any(|line| line == attribute),
            "Git does not answer `{attribute}`; it answers:\n{answer}"
        );
    }
    let held = std::fs::read_to_string(top.join(".gitattributes"))
        .expect("the tree's attributes file reads");
    assert_eq!(
        held,
        format!("{CATALOG} -text\n"),
        "the tree's attributes file holds the one line for the catalog and names no other path"
    );
    let listed = git(&[
        "-C".as_ref(),
        top.as_os_str(),
        "ls-files".as_ref(),
        "--".as_ref(),
        ":(glob)**/.gitattributes".as_ref(),
    ]);
    assert_eq!(
        (
            listed.status.code(),
            String::from_utf8_lossy(&listed.stdout).as_ref()
        ),
        (Some(0), ".gitattributes\n"),
        "the tree holds one attributes file, the one at its top"
    );
}

#[test]
fn the_line_of_the_cure_names_the_catalog_s_path() {
    assert_eq!(
        REWRITE,
        format!("LC_ALL=C jq --indent 2 -a '.records |= sort_by(.id)' {CATALOG}")
    );
}

/// The order's refusal names the record by its index, counted from 0 as the refusal of a record
/// with no text id counts, and shows its id and the id it stands behind.
#[test]
fn records_out_of_order_are_refused_at_the_first_one_out_of_place() {
    let behind = |index: usize, record: &str, before: &str| {
        format!(
            "the catalog's record {index}, '{record}', stands behind '{before}', whose id sorts \
             after its own{}",
            cure()
        )
    };
    assert_eq!(
        refusal(&catalog(&[FIRST, THIRD, SECOND, FOURTH])),
        behind(2, "b-second", "c-third")
    );
    assert_eq!(
        refusal(&catalog(&[SECOND, FIRST, FOURTH, THIRD])),
        behind(1, "a-first", "b-second")
    );
}

/// The order is that of the ids' bytes: an ASCII upper-case letter stands before every ASCII
/// lower-case one.
#[test]
fn the_order_of_the_ids_is_the_order_of_their_bytes() {
    let upper = THIRD.replace("c-third", "Z-upper");
    assert_eq!(judged(&catalog(&[&upper, FIRST, SECOND])), None);
    assert!(
        refusal(&catalog(&[FIRST, &upper, SECOND]))
            .starts_with("the catalog's record 1, 'Z-upper', stands behind 'a-first', "),
    );
}

/// An id is ordered as the text it stands for and not as its spelling in the file: U+00E9 sorts
/// behind `z`, where the backslash of its escape would sort before it.
#[test]
fn an_escaped_id_is_ordered_by_the_character_it_stands_for() {
    let plain = THIRD.replace("c-third", "svc-z");
    let escaped = THIRD.replace("c-third", "svc-\\u00e9");
    assert_eq!(judged(&catalog(&[&plain, &escaped])), None);
    assert!(
        refusal(&catalog(&[&escaped, &plain]))
            .starts_with("the catalog's record 1, 'svc-z', stands behind 'svc-\u{e9}', "),
    );
}

#[test]
fn two_records_of_one_id_stand_in_order() {
    let twin = THIRD.replace(
        "\"tests\": []",
        "\"tests\": [],\n      \"module\": \"twin\"",
    );
    assert_eq!(judged(&catalog(&[FIRST, THIRD, &twin])), None);
    assert_eq!(judged(&catalog(&[FIRST, &twin, THIRD])), None);
}

#[test]
fn a_record_on_one_line_is_refused_at_the_first_line_that_differs() {
    let line = r#"    {"id": "c-third", "tests": []}"#;
    assert_eq!(
        refusal(&catalog(&[FIRST, SECOND, line, FOURTH])),
        format!(
            "the catalog's line 17 holds '\"id\": \"c-third\", \"tests\": []}},\\n' where its \
             layout writes '\\n', from character 6{}",
            cure()
        )
    );
}

/// A text that is out of order and off the layout is refused for its order.
#[test]
fn the_order_is_judged_ahead_of_the_layout() {
    let line = r#"    {"id": "c-third", "tests": []}"#;
    assert!(
        refusal(&catalog(&[FIRST, line, SECOND, FOURTH]))
            .starts_with("the catalog's record 2, 'b-second', stands behind 'c-third', "),
    );
}

#[test]
fn a_list_on_one_line_is_refused_at_its_line() {
    let listed = FIRST.replace(
        "\"tests\": [\n        \"net::a_case\"\n      ],",
        "\"tests\": [\"net::a_case\"],",
    );
    assert_ne!(listed, FIRST);
    assert_eq!(
        refusal(&catalog(&[&listed, SECOND, THIRD, FOURTH])),
        format!(
            "the catalog's line 7 holds '\"net::a_case\"],\\n' where its layout writes '\\n', \
             from character 17{}",
            cure()
        )
    );
}

/// A refusal shows 48 code points of a line from the first that differs, and three dots behind
/// a line it cut.
#[test]
fn a_refusal_shows_a_long_line_cut() {
    let long = "x".repeat(60);
    let line = format!(r#"    {{"id": "c-third", "tests": [], "reference": "{long}"}}"#);
    let found = refusal(&catalog(&[FIRST, SECOND, &line, FOURTH]));
    let shown = format!(
        "the catalog's line 17 holds '\"id\": \"c-third\", \"tests\": [], \"reference\": \"{}'... \
         where its layout writes '\\n', from character 6; ",
        "x".repeat(4)
    );
    assert!(found.starts_with(&shown), "{found}");
}

#[test]
fn a_catalog_without_its_final_line_feed_or_with_two_is_refused() {
    let formed = formed();
    let bare = formed.strip_suffix('\n').expect("the final line feed");
    assert_eq!(
        refusal(bare),
        format!(
            "the catalog's line 26 holds '' where its layout writes '\\n', from character 2{}",
            cure()
        )
    );
    assert_eq!(
        refusal(&format!("{formed}\n")),
        format!(
            "the catalog's line 27 holds '\\n' where its layout writes '', from character 1{}",
            cure()
        )
    );
}

/// `jq` reads a file `.jq` of its user's home directory ahead of the line's program, and a
/// definition of `sort_by/1` there replaces the built-in while `jq` exits 0, so the line can drop
/// a record. A refusal that holds the line therefore holds, right behind the sentence of the line,
/// the instruction to run it under a home with no such file: the order's refusal and the layout's.
#[test]
fn a_refusal_that_holds_the_line_says_to_run_it_with_a_home_that_holds_no_jq_file() {
    let beside = format!(
        "`{REWRITE}` to a separate new file, never onto its own input and with no option that \
         sorts keys, and move that file into the catalog's place once `jq` has exited 0; run \
         this command with `HOME` set for this invocation to a directory containing no `.jq`; \
         if you cannot ensure that, do not run it or install its output; "
    );
    let line = r#"    {"id": "c-third", "tests": []}"#;
    for text in [
        catalog(&[FIRST, THIRD, SECOND, FOURTH]),
        catalog(&[FIRST, SECOND, line, FOURTH]),
    ] {
        let found = refusal(&text);
        assert!(found.contains(&beside), "{found}");
    }
}

/// The layout writes U+00E9 as its escape, so the character itself is a difference of its line.
#[test]
fn a_character_written_raw_where_the_layout_escapes_it_is_refused() {
    let raw = SECOND.replace("caf\\u00e9", "caf\u{e9}");
    assert_ne!(raw, SECOND);
    assert_eq!(
        refusal(&catalog(&[FIRST, &raw, THIRD, FOURTH])),
        format!(
            "the catalog's line 14 holds '\u{e9} keeps \\\\u2019one\\\\u2019 key\",\\n' where its \
             layout writes '\\\\u00e9 keeps \\\\u2019one\\\\u2019 key\",\\n', from character 26{}",
            cure()
        )
    );
}

#[test]
fn a_deeper_indentation_is_refused_at_the_first_member() {
    let four = formed().replace("\n  ", "\n    ");
    let found = refusal(&four);
    assert!(
        found.starts_with("the catalog's line 2 holds '  \"baseline\": ")
            && found.contains("'... where its layout writes '\"baseline\": ")
            && found.contains("'..., from character 3; "),
        "{found}"
    );
}

/// A line is held to the layout's line character by character. A tab in the place of the first
/// blank of line 2 leaves the line its length and its width in bytes, and the line is refused
/// from its first character: a rule that compared the lines' lengths would pass it.
#[test]
fn a_character_replaced_by_another_of_its_width_is_refused_at_its_line() {
    let formed = formed();
    let tabbed = formed.replacen("\n  \"baseline\"", "\n\t \"baseline\"", 1);
    assert_ne!(tabbed, formed);
    assert_eq!(
        (tabbed.len(), tabbed.chars().count()),
        (formed.len(), formed.chars().count())
    );
    let shown = &BASELINE[..33];
    assert_eq!(
        refusal(&tabbed),
        format!(
            "the catalog's line 2 holds '\\t \"baseline\": \"{shown}'... where its layout writes \
             '  \"baseline\": \"{shown}'..., from character 1{}",
            cure()
        )
    );
}

#[test]
fn a_text_with_no_records_to_order_is_refused_for_what_it_lacks() {
    assert_eq!(
        refusal("{\"records\": [}"),
        "the catalog is no JSON at byte 13: expected a value"
    );
    for text in ["[]\n", "{}\n", "{\n  \"records\": {}\n}\n"] {
        assert_eq!(refusal(text), "the catalog holds no list of records");
    }
    let nameless = THIRD.replace("\"id\": \"c-third\"", "\"id\": 3");
    for record in [nameless.as_str(), "    []"] {
        assert_eq!(
            refusal(&catalog(&[FIRST, record, FOURTH])),
            "the catalog's record 1 holds no text id to sort it by"
        );
    }
}

/// A record of the id `c-third`, in the layout, whose list `tests` holds `second` as its second
/// item, behind a test's name.
fn listed_second(second: &str) -> String {
    THIRD.replace(
        "\"tests\": []",
        &format!("\"tests\": [\n        \"net::one\",\n        {second}\n      ]"),
    )
}

/// The line of `jq` keeps a number as the file spells it, and the layout writes its shortest
/// spelling: a number is refused for itself, in the layout's spelling too, and the refusal holds
/// no line. The walk reaches every item of a list: a number that is a list's second item is
/// refused as one that a record holds as a member.
#[test]
fn a_number_is_refused_with_no_line_of_the_cure() {
    let number = "a number, which `jq` 1.8.1 keeps as the file spells it where the layout writes \
                  its shortest spelling: the form holds texts, lists, maps, true, false and null";
    for spelled in ["3", "1.000", "1E+2", "-0", "NaN", "Infinity"] {
        let counted = THIRD.replace(
            "\"tests\": []",
            &format!("\"tests\": [],\n      \"count\": {spelled}"),
        );
        assert_eq!(
            refusal(&catalog(&[FIRST, SECOND, &counted, FOURTH])),
            format!("the catalog's record 2 holds {number}"),
            "{spelled}"
        );
    }
    let found = refusal(&catalog(&[FIRST, SECOND, &listed_second("3"), FOURTH]));
    assert_eq!(found, format!("the catalog's record 2 holds {number}"));
    assert!(!found.contains(REWRITE), "{found}");
    let beside = formed().replace("  \"records\": [", "  \"revision\": 7,\n  \"records\": [");
    assert_eq!(
        refusal(&beside),
        format!("the catalog holds, beside its records, {number}")
    );
}

/// `jq` 1.8.1 refuses a file for a lone high surrogate that ends a text and writes U+FFFD in the
/// place of a lone low one, so the line would fail or change the value. A lone
/// surrogate that is a list's second item is refused as one in a member of a record.
#[test]
fn a_lone_surrogate_is_refused_with_no_line_of_the_cure() {
    let surrogate = "a lone surrogate in a text or in a member's name: `jq` 1.8.1 refuses the file \
                     for a lone high surrogate that ends a text, and writes U+FFFD in the place \
                     of a lone low one";
    for member in ["\"note\": \"\\ud800\"", "\"\\udfff\": \"note\""] {
        let noted = THIRD.replace("\"tests\": []", &format!("\"tests\": [],\n      {member}"));
        assert_eq!(
            refusal(&catalog(&[FIRST, SECOND, &noted, FOURTH])),
            format!("the catalog's record 2 holds {surrogate}"),
            "{member}"
        );
    }
    let found = refusal(&catalog(&[
        FIRST,
        SECOND,
        &listed_second("\"\\ud800\""),
        FOURTH,
    ]));
    assert_eq!(found, format!("the catalog's record 2 holds {surrogate}"));
    assert!(!found.contains(REWRITE), "{found}");
}

/// `jq` keeps the last of two members of one name and drops the others, so the line would lose
/// a value: the repeat is refused for itself, out of order and off the layout as it may be.
#[test]
fn a_repeated_member_is_refused_with_no_line_of_the_cure() {
    let twice = THIRD.replace(
        "\"tests\": []",
        "\"tests\": [\n        \"net::one\"\n      ],\n      \"tests\": [\n        \"net::other\"\n      ]",
    );
    let repeated = "the catalog repeats the member 'tests' of one object; keep one of them by \
                    hand, since `jq` keeps the last and drops the others";
    for records in [
        [FIRST, SECOND, twice.as_str(), FOURTH],
        [FIRST, twice.as_str(), SECOND, FOURTH],
    ] {
        assert_eq!(refusal(&catalog(&records)), repeated);
    }
}

/// A record of the id `c-third` whose member `deep` holds empty lists nested on one line, so that
/// the catalog that holds it nests `levels` deep: the document, its list of records and the
/// record are the first three levels. The catalog is off the layout at that member's line.
fn nested(levels: usize) -> String {
    let lists = levels - 3;
    format!(
        "    {{\n      \"id\": \"c-third\",\n      \"deep\": {}{}\n    }}",
        "[".repeat(lists),
        "]".repeat(lists)
    )
}

/// A text at the depth to which the check loads a catalog is one the line can cure: its refusal
/// of the layout holds the line.
#[test]
fn a_text_at_the_depth_the_check_loads_keeps_the_line_of_the_cure() {
    let found = refusal(&catalog(&[
        FIRST,
        SECOND,
        &nested(MAX_REGISTRY_DEPTH),
        FOURTH,
    ]));
    assert!(found.starts_with("the catalog's line 19 holds "), "{found}");
    assert!(found.ends_with(&cure()), "{found}");
}

/// A text one level deeper than the check loads can hold a value that a build of `jq` replaces by
/// a marker while it exits 0: a text at the 257th level, or a list nested one level deeper still.
/// This text's own innermost value is an empty list at that level, which such a build still
/// writes whole. The rule holds every text past the depth alike, so the same text gets a refusal
/// that names the depth and holds no line. Written in the layout it passes:
/// the depth is refused only where the line would be given.
#[test]
fn a_text_one_level_deeper_than_the_check_loads_gets_no_line_of_the_cure() {
    let deeper = catalog(&[FIRST, SECOND, &nested(MAX_REGISTRY_DEPTH + 1), FOURTH]);
    assert_eq!(
        refusal(&deeper),
        "the catalog nests past 256 levels of lists and maps, the depth `check` loads; bring it \
         within that depth by hand, since a build of `jq` writes a marker in the place of a \
         deeper value"
    );
    let document = json::parse(&deeper).expect("the text is JSON");
    let formed = format!("{}\n", json::indented_in_order(&document));
    assert_eq!(judged(&formed), None);
}

/// A list of short items nested 200 deep has a layout a hundred times its text. Under a limit
/// that the reading fits and the layout does not, the judgment is a fault that the check reports,
/// where a writer with no way to refuse would end the process.
#[test]
fn a_layout_that_finds_no_room_is_a_fault() {
    let items = vec!["\"x\""; 10_000].join(",");
    let text = format!(
        "{{\"records\":[],\"notes\":{}{items}{}}}",
        "[".repeat(200),
        "]".repeat(200)
    );
    let found = crate::heap::limited(1 << 20, || form_problem(&text));
    let Err(Error::Fault(words)) = found else {
        panic!("{found:?}");
    };
    // The reading of the same text fits the same limit, so the fault is the layout's.
    let read = crate::heap::limited(1 << 20, || {
        json::try_parse(&text).map(|document| document.is_ok())
    });
    assert_eq!(read, Ok(true));
    let words = words.to_string();
    assert!(
        words.starts_with("the catalog's form is not judged: ")
            && words.ends_with(" more bytes do not fit in memory"),
        "{words}"
    );
    assert!(refusal(&text).starts_with("the catalog's line 1 holds "));
}

/// What `limited` gives for a text the rule refuses.
fn refused_within(limit: usize, text: &str) -> String {
    let found = crate::heap::limited(limit, || form_problem(text));
    match found {
        Ok(Some(problem)) => problem.to_string(),
        other => panic!("the text is refused: {other:?}"),
    }
}

/// A refusal shows 48 code points of an id and of a member's name, and three dots behind one it
/// cut, so its text stays short whatever the catalog holds. Each text here holds 600,000
/// apostrophes and a quote, which `Text::repr` writes in 1,200,004 bytes: under a limit that the
/// readings and the layout fit and that text does not, a refusal that wrote the whole id or the
/// whole name through a request with no way to fail would end the process.
#[test]
fn a_refusal_shows_a_long_id_and_a_long_name_cut() {
    let long = format!("{}\\\"", "'".repeat(600_000));
    let shown = "'".repeat(47);
    let order = format!("{{\"records\":[{{\"id\":\"b{long}\"}},{{\"id\":\"a{long}\"}}]}}");
    assert_eq!(
        refused_within(1_500_000, &order),
        format!(
            "the catalog's record 1, \"a{shown}\"..., stands behind \"b{shown}\"..., whose id \
             sorts after its own{}",
            cure()
        )
    );
    let repeated = format!("{{\"records\":[],\"{long}\":\"one\",\"{long}\":\"other\"}}");
    assert_eq!(
        refused_within(1_500_000, &repeated),
        format!(
            "the catalog repeats the member \"{shown}'\"... of one object; keep one of them by \
             hand, since `jq` keeps the last and drops the others"
        )
    );
}

/// A repeated member is refused ahead of the order, so the order's refusal is written only where
/// it is given. Two records out of order hold ids of 40,000 characters and the second repeats a
/// member: under a limit that each reading fits and the text of two such ids does not, the short
/// refusal of the repeat comes back.
#[test]
fn the_order_s_refusal_is_not_written_where_a_repeated_member_is_refused() {
    let id = "x".repeat(40_000);
    let text = format!(
        "{{\"records\":[{{\"id\":\"b{id}\"}},{{\"id\":\"a{id}\",\"tests\":[],\"tests\":[]}}]}}"
    );
    assert_eq!(
        refused_within(50_000, &text),
        "the catalog repeats the member 'tests' of one object; keep one of them by hand, since \
         `jq` keeps the last and drops the others"
    );
}

/// The sentence of a fault is built by requests that the allocator may refuse as the judgment's
/// own was refused. Under a limit of 16 bytes the reading of the smallest catalog finds no room
/// and neither does the sentence: the fault comes back with the short text that fits, and under a
/// limit that fits nothing with the empty text, where a sentence built with no way to fail would
/// end the process.
#[test]
fn a_fault_whose_sentence_finds_no_room_is_still_a_fault() {
    for (limit, sentence) in [(16, "no memory"), (0, "")] {
        let found = crate::heap::limited(limit, || form_problem("{\"records\":[]}"));
        let Err(Error::Fault(words)) = found else {
            panic!("{limit}: {found:?}");
        };
        assert_eq!(words.to_string(), sentence, "{limit}");
    }
}

/// A document read from `text`, and the bytes of its file in the form: what the layout writes for
/// it and one line feed.
fn document_and_formed_bytes(text: &str) -> (json::Value, u64) {
    let document = json::parse(text).expect("the text is JSON");
    let formed = json::indented_in_order(&document).len() + 1;
    (document, formed as u64)
}

/// The measure counts what the writer writes: for each document it holds exactly at the bytes of
/// the writer's layout with its final line feed and fails one byte below. The documents hold each
/// escape the layout writes, an empty list and an empty map, nested lists and maps, `true`,
/// `false` and `null`, and the committed catalog is one of them.
#[test]
fn the_measure_of_a_formed_catalog_is_the_bytes_the_layout_writes() {
    let escapes = r#"{"records": [], "t\"\\\b\f\n\r\t\u0001\u007f\u00e9\u2028\ud83d\ude00 ~": [[], {}, [[true, false, null, {"a": {"b": ["c"]}}]], ""]}"#;
    let committed = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(CATALOG),
    )
    .expect("the catalog reads");
    for text in [
        formed().as_str(),
        catalog(&[]).as_str(),
        "{}",
        "[]",
        "\"\"",
        escapes,
        committed.as_str(),
    ] {
        let (document, bytes) = document_and_formed_bytes(text);
        assert!(super::formed_within(&document, bytes), "{bytes}: {text}");
        assert!(
            !super::formed_within(&document, bytes - 1),
            "{bytes}: {text}"
        );
        assert!(super::formed_within(&document, u64::MAX), "{text}");
    }
    let number = json::parse("{\"records\": [], \"count\": 1}").expect("JSON");
    assert!(!super::formed_within(&number, u64::MAX));
}

/// The line writes the catalog in its form, and `check` reads no file past its reader's bound, so
/// a catalog whose form is larger gets no line: the line's output would be refused unread. The
/// records out of order and the record on one line both hold the document of `formed`, whose
/// form is the measure here. At that bound each refusal holds the line; one byte below, each is
/// the refusal of the size. A text in the form passes at every bound.
#[test]
fn a_catalog_whose_form_passes_the_reader_s_bound_gets_no_line_of_the_cure() {
    let formed = formed();
    let bound = formed.len() as u64;
    let line = r#"    {"id": "c-third", "tests": []}"#;
    let judged = |text: &str, bound: u64| {
        let document = json::parse(text).expect("the text is JSON");
        super::judged_within(text, &document, None, bound)
            .unwrap_or_else(|error| panic!("the text is judged: {error:?}"))
            .map(|problem| problem.to_string())
    };
    for (text, found) in [
        (
            catalog(&[FIRST, THIRD, SECOND, FOURTH]),
            "the catalog's record 2, 'b-second', stands behind 'c-third', ",
        ),
        (
            catalog(&[FIRST, SECOND, line, FOURTH]),
            "the catalog's line 17 holds ",
        ),
    ] {
        let within = judged(&text, bound).expect("the text is refused");
        assert!(
            within.starts_with(found) && within.ends_with(&cure()),
            "{within}"
        );
        assert_eq!(
            judged(&text, bound - 1),
            Some(format!(
                "the catalog written in its form is too large: it holds more than {} bytes, the \
                 most `check` reads of one file; bring it within that size by hand, since the \
                 line of `jq` would write a file that `check` refuses",
                bound - 1
            )),
            "{found}"
        );
    }
    assert_eq!(judged(&formed, 0), None);
}

/// The places, in a guide's text with its white space read as single blanks, of the sentence
/// that has `check` run on the changed file first, of the line of `jq`, and of the sentence that
/// binds the line to the refusal of that same file. Each stands in the text once.
fn order_of_work(guide: &str) -> [usize; 3] {
    let words = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    [
        "run `check` on the changed file first.",
        REWRITE,
        "Run that line only where the refusal of that same file prints it",
    ]
    .map(|sentence| {
        let mut found = words.match_indices(sentence);
        let (at, _) = found
            .next()
            .unwrap_or_else(|| panic!("the guide holds `{sentence}`"));
        assert!(found.next().is_none(), "the guide holds `{sentence}` once");
        at
    })
}

/// The guide has a writer run `check` on the changed file first and run the line of `jq` only
/// where the refusal of that same file prints it: run ahead of any check, the line keeps the
/// last of two members of one name and leaves a file the rule passes. `AGENTS.md` holds the three
/// in that order of work: the sentence of the first check, the line, and behind it the sentence
/// that binds the line to the refusal. A passage with the binding sentence ahead of the line, and
/// one with the first check behind the line, are both out of that order.
#[test]
fn the_guide_has_check_run_first_and_the_line_only_behind_its_refusal() {
    let ordered = |guide: &str| order_of_work(guide).is_sorted();
    let guide =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../AGENTS.md"))
            .expect("the guide reads");
    assert!(ordered(&guide), "{:?}", order_of_work(&guide));
    let first = "After a change, run `check` on the changed file first.";
    let line = format!("Its refusal prints `{REWRITE}`.");
    let only = "Run that line only where the refusal of that same file prints it.";
    assert!(ordered(&[first, &line, only].join(" ")));
    assert!(!ordered(&[first, only, &line].join(" ")));
    assert!(!ordered(&[line.as_str(), only, first].join(" ")));
}

/// The refusal of a text out of the form that nests past the depth the check loads.
const DEEP: &str = "the catalog nests past 256 levels of lists and maps, the depth `check` loads; \
                    bring it within that depth by hand, since a build of `jq` writes a marker in \
                    the place of a deeper value";

/// A record of the id `c-third` whose member `deep` holds, on one line, lists nested around one
/// text, so that the catalog that holds it nests `levels` deep. Each of its lists holds an item,
/// where the lists of `nested` end in an empty one.
fn nested_leaf(levels: usize) -> String {
    let lists = levels - 3;
    format!(
        "    {{\n      \"id\": \"c-third\",\n      \"deep\": {}\"leaf\"{}\n    }}",
        "[".repeat(lists),
        "]".repeat(lists)
    )
}

/// The depth is that of the text's lists and maps, whatever they hold. A leaf inside lists that
/// each hold an item keeps the line at the depth the check loads and gets the refusal of the
/// depth one level deeper.
#[test]
fn a_leaf_inside_lists_keeps_the_line_at_the_depth_the_check_loads_and_no_deeper() {
    let leaf = |levels: usize| refusal(&catalog(&[FIRST, SECOND, &nested_leaf(levels), FOURTH]));
    let found = leaf(MAX_REGISTRY_DEPTH);
    assert!(
        found.starts_with("the catalog's line 19 holds ") && found.ends_with(&cure()),
        "{found}"
    );
    assert_eq!(leaf(MAX_REGISTRY_DEPTH + 1), DEEP);
}

/// The order's refusal is held to the depth as the layout's is: records out of order keep the
/// line at the depth the check loads and get the refusal of the depth one level deeper.
#[test]
fn records_out_of_order_keep_the_line_at_the_depth_the_check_loads_and_no_deeper() {
    let unordered = |levels: usize| refusal(&catalog(&[FIRST, &nested(levels), SECOND, FOURTH]));
    let found = unordered(MAX_REGISTRY_DEPTH);
    assert!(
        found.starts_with("the catalog's record 2, 'b-second', stands behind 'c-third', ")
            && found.ends_with(&cure()),
        "{found}"
    );
    assert_eq!(unordered(MAX_REGISTRY_DEPTH + 1), DEEP);
}

/// The form holds `true`, `false` and `null` beside texts, lists and maps, and the line of `jq`
/// writes each as the layout does: a catalog in its form that holds them in a record, in a list
/// and beside its records passes.
#[test]
fn true_false_and_null_stand_in_the_form() {
    let held = THIRD.replace(
        "\"tests\": []",
        "\"tests\": [\n        true,\n        false,\n        null\n      ],\n      \"held\": true,\n      \
         \"open\": false,\n      \"owner\": null",
    );
    assert_ne!(held, THIRD);
    assert_eq!(judged(&catalog(&[FIRST, SECOND, &held, FOURTH])), None);
    let beside = formed().replace(
        "  \"records\": [",
        "  \"sealed\": true,\n  \"draft\": false,\n  \"note\": null,\n  \"records\": [",
    );
    assert_ne!(beside, formed());
    assert_eq!(judged(&beside), None);
}

/// The order's refusal is written behind the second reading and not ahead of it. Two records out
/// of order hold ids of 60 characters, of which a refusal shows 48, and the second record repeats
/// a member. All but the first character of each id is U+E000, which a refusal writes as six
/// characters, so the order's refusal with its two excerpts grows past 624 bytes and asks for
/// 1,248. Under a limit of 1,024 bytes a request, both readings and the short refusal of the
/// repeat fit and that text does not: a rule that wrote it ahead of the second reading would
/// end the process here, where the refusal of the repeat comes back.
#[test]
fn the_order_s_refusal_is_written_behind_the_second_reading() {
    let id = "\\ue000".repeat(59);
    let text = format!(
        "{{\"records\":[{{\"id\":\"b{id}\"}},{{\"id\":\"a{id}\",\"tests\":[],\"tests\":[]}}]}}"
    );
    assert_eq!(
        refused_within(1024, &text),
        "the catalog repeats the member 'tests' of one object; keep one of them by hand, since \
         `jq` keeps the last and drops the others"
    );
}
